#!/usr/bin/env python3
"""Writes THIRD-PARTY.txt: the licenses of the Rust packages that are a part of kolay.
Run it again after a change of the packages in Cargo.toml: python licenses.py [--check]"""
import collections, json, pathlib, re, subprocess, sys

here = pathlib.Path(__file__).resolve().parent
targets = ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc", "x86_64-pc-windows-gnu", "aarch64-apple-darwin"]
packages = {}
for t in targets:
    m = json.loads(subprocess.run(["cargo", "metadata", "--format-version=1", "--locked", "--filter-platform", t], cwd=here, capture_output=True, check=True).stdout)
    nodes, todo, seen = {n["id"]: n for n in m["resolve"]["nodes"]}, [m["resolve"]["root"]], set()
    while todo:
        i = todo.pop()
        if i in seen: continue
        seen.add(i)
        # What only helps to build is not a part of the program.
        todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    macros = {p["id"] for p in m["packages"] if any("proc-macro" in x["kind"] for x in p["targets"])}
    packages |= {p["id"]: p for p in m["packages"] if p["id"] in seen - macros and p["source"]}

texts, missing = collections.defaultdict(list), []
for p in sorted(packages.values(), key=lambda p: (p["name"], p["version"])):
    name = f"{p['name']} {p['version']}"
    d = pathlib.Path(p["manifest_path"]).parent
    files = sorted(f for f in d.rglob("*") if f.is_file() and not {"test", "tests", "benches", "examples"} & set(f.relative_to(d).parts) and re.match(r"(?i)(licen[cs]e|copying|notice|unlicense)", f.name))
    # With a choice, the shortest that is allowed is enough.
    if "MIT" in (p["license"] or "") and " AND " not in p["license"]: files = [f for f in files if "mit" in f.name.lower() or f.parent != d] or files
    if not files: missing.append((name, p["license"], [a.split(" <")[0] for a in p["authors"]], p["repository"]))
    for f in files:
        text = "\n".join(l.rstrip() for l in f.read_text("utf-8", "replace").replace("\f", "").strip().splitlines())
        texts[text].append(name)

out = ["kolay is made with the packages below. Programs made with `kolay build` contain them too.",
       "It also contains SQLite (public domain) and the standard library of Rust (MIT OR Apache-2.0, The Rust Project Contributors).", ""]
if missing:
    out += ["These name a license but bring no text of their own. The texts of these licenses are further below:", ""]
    out += [f"  {n}: {l}, {', '.join(a) or 'its authors'}, {r or ''}".rstrip(" ,") for n, l, a, r in missing] + [""]
for text, names in sorted(texts.items(), key=lambda x: x[1]): out += ["=" * 80, ", ".join(dict.fromkeys(names)), "=" * 80, "", text, ""]
new, file = "\n".join(out), here / "THIRD-PARTY.txt"
if "--check" in sys.argv:
    if file.read_text("utf-8") != new: sys.exit("THIRD-PARTY.txt is old, write it again: python licenses.py")
else: file.write_text(new, "utf-8", newline="\n")
