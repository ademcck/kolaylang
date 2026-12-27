#!/usr/bin/env python3
"""Runs the test programs of the compiler in WebAssembly, with Node in place of a page: python browser/test.py [kolay.wasm]
pass: the output must be the same as on a computer. stop and errors: the same message or the same errors.
pass/task.kly has two tasks that wait for each other, which a page cannot do: it has to stop with that explanation.
Programs that need another file, C, the disk or the network are left out, and named at the end."""
import json, os, pathlib, re, subprocess, sys
from concurrent.futures import ThreadPoolExecutor

here = pathlib.Path(__file__).resolve().parent
wasm = sys.argv[1] if sys.argv[1:] else str(here / "target/wasm32-wasip1/release/kolay-browser.wasm")
tests = here.parent / "tests"
AWAY = re.compile(r"^import |^extern |\b(http|net|ws|mail|process|browser|sqlite|fs|zip|env|cli)\.", re.M)

def run(f):
    p = subprocess.run(["node", str(here / "try.mjs"), wasm, str(f)], capture_output=True, timeout=60)
    return p.returncode, p.stdout.decode(), p.stderr.decode()

def test(f):
    code, out, err = run(f)
    text = f.read_text("utf-8")
    if (f.parent.name, f.name) == ("pass", "task.kly"):
        if code != 1 or "nothing was sent to this channel yet" not in err: return f"exit {code}\n{err[:600]}"
    elif f.parent.name == "pass":
        want = f.with_suffix(".txt").read_text("utf-8")
        if code or out != want:
            for a, b in zip(want.splitlines() + ["(end)"], out.splitlines() + ["(end)"]):
                if a != b: return f"exit {code}, expected {a!r}, got {b!r}\n{err[:600]}"
            return f"exit {code}\n{err[:600]}"
    elif f.parent.name == "stop":
        want = text.splitlines()[0][3:].replace(f.name, "main.kly")
        # Only the last place is known here.
        if "called from" in want: want = "-->"
        if code != 1 or want not in err: return f"exit {code}, expected {want!r}\n{out[:300]}{err[:600]}"
    else:
        got = sorted((x["line"], x["code"]) for x in json.loads(out or "[]"))
        want = sorted((i, c) for i, l in enumerate(text.splitlines(), 1) for c in re.findall(r"E\d{4}", l.partition("//")[2]))
        if got != want: return f"expected {want}\ngot      {got}\n{err[:600]}"

def safe(f):
    try: return test(f)
    except Exception as e: return f"{type(e).__name__}: {e}"

all_files = [f for k in ("pass", "stop", "errors") for f in sorted((tests / k).glob("*.kly")) if f.name != "helper.kly"]
files = [f for f in all_files if not AWAY.search(f.read_text("utf-8"))]
with ThreadPoolExecutor(os.cpu_count()) as ex: results = list(ex.map(safe, files))
for f, r in zip(files, results):
    if r: print(f"FAILED {f.parent.name}/{f.name}\n{r}\n")
print("left out:", " ".join(f"{f.parent.name}/{f.stem}" for f in all_files if f not in files))
bad = sum(bool(r) for r in results)
print(f"{len(files) - bad}/{len(files)} passed")
sys.exit(bool(bad))
