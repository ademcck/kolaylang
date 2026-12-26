#!/usr/bin/env python3
"""Runs all the test programs.
pass/x.kly: its output must equal x.txt and nothing may be left in memory.
errors/x.kly: every line marked `// E0123` must report that error, and no other line may.
stop/x.kly: the `// text` on the first line must appear in the error output, and the program must end with code 1.
blocks/x.kly: the output of `kolay test` must equal x.txt.
net/client.kly: with server.kly running, its output must equal client.txt.
editor/x.txt: in every section, `kolay lsp` must give the expected answer to the editor's question.
Some programs in pass are also built with `kolay build` and run.
packages/x.txt: the commands in the sections run in order and must give the same answers. The packages come from
repos/ and site/, through a fake GitHub and a fake package site on this computer.
process/x.kly: runs other programs and ends with code 7. browser/x.kly: the same with a
browser, only if KOLAY_BROWSER names one. format/x.kly: after `kolay fmt` it must equal x.txt.
The programs in pass are already formatted. docs/library.md must be what `kolay doc --markdown` prints, and docs/llm.md ends with its short form.
ACCEPT=1 writes the answers as the new expected ones, review the diff afterwards."""
import hashlib, http.server, io, json, os, pathlib, re, shutil, subprocess, sys, tarfile, tempfile, threading
from concurrent.futures import ThreadPoolExecutor

here = pathlib.Path(__file__).resolve().parent
sys.stdout.reconfigure(encoding="utf-8")

def find():
    """The given path, or the freshly built compiler, or the one in the project folder."""
    if sys.argv[1:]: return [str(pathlib.Path(sys.argv[1]).resolve()), *sys.argv[2:]]
    exe = "kolay.exe" if os.name == "nt" else "kolay"
    for p in (here.parent / "target/release" / exe, here.parent / exe):
        if p.is_file(): return [str(p)]
    sys.exit("No compiler found. Run 'cargo build --release' first, or give its path: python tests/run.py kolay.exe")

kolay = find()
print(f"Testing: {kolay[0]}")
env = dict(os.environ, KOLAY_LEAK_CHECK="1")

# Also tested with `kolay build`. Not all of them, because the built files are large.
BUILD = {"task", "json", "c", "error-types"}

def run(*a, cwd):
    p = subprocess.run([*kolay, *a], cwd=cwd, capture_output=True, env=env, timeout=60)
    return p.returncode, p.stdout.decode().replace("\r\n", "\n"), p.stderr.decode().replace("\r\n", "\n")

def editor(f):
    """Sections that start with `=== question`. In the code, § marks the cursor. The expected answer comes after `---`."""
    p = subprocess.Popen([*kolay, "lsp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    number = 0
    def send(**m):
        b = json.dumps({"jsonrpc": "2.0", **m}).encode()
        p.stdin.write(b"Content-Length: %d\r\n\r\n%s" % (len(b), b)); p.stdin.flush()
    def wait(ok):
        while True:
            size = 0
            while (line := p.stdout.readline().strip()):
                if line.lower().startswith(b"content-length:"): size = int(line[15:])
            if not size: raise EOFError(p.stderr.read().decode())
            m = json.loads(p.stdout.read(size))
            if ok(m): return m
    def ask(method, **params):
        nonlocal number
        number += 1
        send(id=number, method=method, params=params)
        return wait(lambda m: m.get("id") == number)["result"]
    def place(r): return f"{r['start']['line'] + 1}:{r['start']['character'] + 1}-{r['end']['line'] + 1}:{r['end']['character'] + 1}"
    bad, new = [], []
    watchdog = threading.Timer(60, p.kill); watchdog.start()
    try:
        ask("initialize", capabilities={}); send(method="initialized", params={})
        for i, part in enumerate(re.split(r"^=== ", f.read_text("utf-8"), flags=re.M)[1:]):
            what, _, rest = part.partition("\n")
            code, _, want = rest.partition("\n---\n")
            at = max(code.find("§"), 0)
            before, code = code[:at], code.replace("§", "")
            uri = (f.parent / f"part{i}.kly").as_uri()
            doc = {"uri": uri}
            pos = {"line": before.count("\n"), "character": len(before.rpartition("\n")[2].encode("utf-16-le")) // 2}
            send(method="textDocument/didOpen", params={"textDocument": {**doc, "languageId": "kolay", "version": 1, "text": code}})
            if what == "errors":
                m = wait(lambda m: m.get("method") == "textDocument/publishDiagnostics" and m["params"]["uri"] == uri)
                got = "\n".join(f"{place(d['range'])} {d['code']} {d['message']}" for d in m["params"]["diagnostics"])
            elif what == "complete":
                got = " ".join(x["label"] for x in sorted(ask("textDocument/completion", textDocument=doc, position=pos), key=lambda x: x["sortText"]) if not x["sortText"].startswith("4"))
            elif what == "hover": got = ((ask("textDocument/hover", textDocument=doc, position=pos) or {}).get("contents") or {}).get("value", "missing").strip()
            elif what == "definition":
                x = ask("textDocument/definition", textDocument=doc, position=pos)
                got = f"{x['uri'].rpartition('/')[2].replace(uri.rpartition('/')[2], '')} {place(x['range'])}".strip() if x else "missing"
            elif what == "references": got = " ".join(place(x["range"]) for x in ask("textDocument/references", textDocument=doc, position=pos, context={}) or [])
            elif what == "signature":
                x = ask("textDocument/signatureHelp", textDocument=doc, position=pos)
                got = f"{x['signatures'][0]['label']} [{x['activeParameter']}/{len(x['signatures'][0]['parameters'])}]" if x else "missing"
            elif what == "fix":
                got = "\n".join(f"{x['title']} {place(e['range'])}" for x in ask("textDocument/codeAction", textDocument=doc, range={"start": pos, "end": pos}, context={}) for e in x["edit"]["changes"][uri])
            elif what == "format": got = (ask("textDocument/formatting", textDocument=doc, options={}) or [{"newText": "unchanged"}])[0]["newText"]
            elif what == "symbols": got = " ".join(f"{x['name']}({' '.join(y['name'] for y in x['children'])})" for x in ask("textDocument/documentSymbol", textDocument=doc))
            else: got = f"unknown question: {what}"
            send(method="textDocument/didClose", params={"textDocument": doc})
            new.append(f"=== {what}\n{rest.partition(chr(10) + '---' + chr(10))[0]}\n---\n{got.strip()}\n")
            if got.strip() != want.strip(): bad.append(f"=== {what}\n{code}\n--- expected\n{want.strip()}\n--- got\n{got.strip()}")
        ask("shutdown"); send(method="exit")
        p.wait(10)
        if os.environ.get("ACCEPT"): f.write_text("".join(new), "utf-8")
    except (EOFError, OSError, ValueError) as e: bad.append(f"the connection was lost: {e}")
    finally: watchdog.cancel(); p.kill()
    return "\n".join(bad)

def shop(site, path, broken):
    """The answers of the package site. A folder is a version, and one named 1.0.0-withdrawn is withdrawn."""
    dir = site / path[0]
    if not dir.is_dir(): return 404, None
    files = lambda v: [(x.relative_to(v).as_posix(), x.read_bytes().replace(b"\r\n", b"\n")) for x in sorted(v.rglob("*")) if x.is_file()]
    if len(path) == 1:
        long = lambda b: len(b).to_bytes(8, "little") + b
        mark = lambda v: "sha256:" + hashlib.sha256(b"".join(long(n.encode()) + long(b) for n, b in files(v))).hexdigest()
        return 200, json.dumps({"name": path[0], "versions": [{"version": v.name.removesuffix("-withdrawn"), "hash": mark(v), "withdrawn": v.name.endswith("-withdrawn")} for v in sorted(dir.iterdir())]}).encode()
    version = path[1].removesuffix(".tar.gz")
    if f"{path[0]}/{version}/down" in broken: return 410, json.dumps({"detail": f"{path[0]} {version} was taken down. It steals passwords"}).encode()
    v = next((v for v in dir.iterdir() if v.name.removesuffix("-withdrawn") == version), None)
    if not v: return 404, None
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w:gz") as t:
        for n, b in files(v):
            if f"{path[0]}/{version}" in broken: b += b"// changed\n"
            info = tarfile.TarInfo(f"{path[0]}-{version}/{n}"); info.size = len(b)
            t.addfile(info, io.BytesIO(b))
    return 200, out.getvalue()

def github(repos, broken):
    """A server that gives git tag lists and repo archives like GitHub does. The tags are the folder names."""
    commit = lambda v: hashlib.sha1(v.relative_to(repos).as_posix().encode()).hexdigest()
    line = lambda t: b"%04x" % (len(t.encode()) + 4) + t.encode()
    class Site(http.server.BaseHTTPRequestHandler):
        def log_message(self, *a): pass
        def do_GET(self):
            path = self.path.partition("?")[0].strip("/").split("/")
            repo = repos / "/".join(path[:2]).removesuffix(".git")
            data, status = None, 200
            if path[:2] == ["api", "packages"]: status, data = shop(repos.parent / "site", path[2:], broken)
            elif path[2:] == ["raw", "HEAD", "lib.kly"]:
                data = b"x" if repo.is_dir() and (sorted(repo.iterdir())[-1] / "lib.kly").is_file() else None
                if "/".join(path[:2]) in broken: status, data = 503, b"x"
            elif repo.is_dir() and path[2:] == ["info", "refs"]:
                tags = sorted(repo.iterdir())
                data = line("# service=git-upload-pack\n") + b"0000" + line(f"{commit(tags[-1])} HEAD\0ofs-delta symref=HEAD:refs/heads/main\n")
                data += b"".join(line(f"{commit(t)} refs/{'heads' if t.name == 'main' else 'tags'}/{t.name}\n") for t in tags) + b"0000"
            elif repo.is_dir() and path[2] == "tar.gz":
                v = next(v for v in repo.iterdir() if commit(v) == path[3])
                out = io.BytesIO()
                with tarfile.open(fileobj=out, mode="w:gz") as t:
                    for x in sorted(v.rglob("*")):
                        if not x.is_file(): continue
                        b = x.read_bytes().replace(b"\r\n", b"\n") + (b"// changed\n" if v.relative_to(repos).as_posix() in broken else b"")
                        info = tarfile.TarInfo(f"{path[1]}-x/{'../../' if path[1] == 'traversal' else ''}{x.relative_to(v).as_posix()}"); info.size = len(b)
                        t.addfile(info, io.BytesIO(b))
                data = out.getvalue()
            self.send_response(status if data else 404); self.send_header("Content-Length", str(len(data or b""))); self.end_headers()
            self.wfile.write(data or b"")
    return Site

def packages(f):
    """`=== kolay ...` runs a command, and the expected answer comes after `---`. Other sections write or read files, or stop the server."""
    broken, got = set(), []
    make = lambda port=0: http.server.ThreadingHTTPServer(("127.0.0.1", port), github(f.parent / "repos", broken))
    server = make(); port = server.server_port
    threading.Thread(target=server.serve_forever, daemon=True).start()
    text = f.read_text("utf-8")
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp).resolve(); cwd = tmp / "work"; cwd.mkdir()
        e = dict(env, KOLAY_GITHUB=f"http://127.0.0.1:{port}", KOLAY_SITE=f"http://127.0.0.1:{port}", XDG_CONFIG_HOME=str(tmp / "settings"), APPDATA=str(tmp / "settings"), KOLAY_PACKAGES=str(tmp / "cache")); e.pop("KOLAY_LEAK_CHECK")
        for part in re.split(r"^=== ", text, flags=re.M)[1:]:
            what, _, body = part.partition("\n")
            body = body.partition("---\n")[0] if body.startswith("---\n") or "\n---\n" in body else body
            verb, *a = what.split(); out = ""
            if verb == "kolay":
                p = subprocess.run([*kolay, *a], cwd=cwd, stdin=subprocess.DEVNULL, capture_output=True, env=e, timeout=60)
                out = re.sub(r"^kolay [\d.]+,", "kolay VERSION,", (p.stderr + p.stdout).decode(), flags=re.M).replace("\r\n", "\n").replace("\\", "/").replace(tmp.as_posix(), "TMP").replace(f"127.0.0.1:{port}", "SITE") + (f"exit {p.returncode}\n" if p.returncode else "")
            elif verb == "folder": cwd = cwd / a[0]
            elif verb == "write": (cwd / a[0]).parent.mkdir(exist_ok=True); (cwd / a[0]).write_text(body, "utf-8")
            elif verb == "read": out = (cwd / a[0]).read_text("utf-8") if (cwd / a[0]).exists() else "missing\n"
            elif verb == "damage": broken.add("/".join(a))
            elif verb == "repair": broken.discard("/".join(a))
            elif verb == "remove": (cwd / a[0]).unlink()
            elif what == "clear cache": shutil.rmtree(tmp / "cache")
            elif what == "server off": server.shutdown(); server.server_close()
            elif what == "server on": server = make(port); threading.Thread(target=server.serve_forever, daemon=True).start()
            else: return f"unknown section: {what}"
            got.append(f"=== {what}\n" + (body if verb == "write" else f"---\n{out}" if out else ""))
    server.shutdown(); server.server_close()
    got = "".join(got)
    if os.environ.get("ACCEPT"): f.write_text(got, "utf-8")
    return "" if got == text else f"--- expected\n{text}--- got\n{got}"

def expected(f, got):
    """With ACCEPT=1, the answer becomes the expected one from now on."""
    if os.environ.get("ACCEPT"): f.with_suffix(".txt").write_text(got, "utf-8")
    return f.with_suffix(".txt").read_text("utf-8")

def test(f):
    kind, d = f.parent.name, f.parent
    if kind == "editor": return editor(f)
    if kind == "packages": return packages(f)
    if kind == "pass":
        code, out, err = run("run", f.name, cwd=d)
        want = expected(f, out)
        if code or out != want: return f"different output (exit {code})\n--- expected\n{want}--- got\n{out}{err}"
        if "left in memory: 0" not in err: return err
        code, out, err = run("fmt", "--check", f.name, cwd=d)
        if code: return out + err
        if f.stem in BUILD:
            with tempfile.TemporaryDirectory() as tmp:
                exe = pathlib.Path(tmp) / "program.exe"
                code, out, err = run("build", f.name, "-o", str(exe), cwd=d)
                if code: return out + err
                p = subprocess.run([str(exe)], cwd=d, capture_output=True, env=env, timeout=60)
                got = p.stdout.decode().replace("\r\n", "\n")
                if p.returncode or got != want: return f"the built file gave different output (exit {p.returncode})\n{got}{p.stderr.decode()}"
    elif kind in ("process", "browser"):
        # The program runs the Python given to it, which behaves the same on every system. As root, a browser needs an option.
        code, out, err = run("run", f.name, *([sys.executable] if kind == "process" else ["--no-sandbox"] if os.name != "nt" and os.geteuid() == 0 else []), cwd=d)
        out = out.replace(sys.executable, "PYTHON")
        want = expected(f, out)
        if code != 7 or out != want: return f"exit {code}\n--- expected\n{want}--- got\n{out}{err}"
    elif kind == "net":
        server = subprocess.Popen([*kolay, "run", "server.kly"], cwd=d, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try: code, out, err = run("run", f.name, cwd=d)
        finally: server.kill(); server.wait()
        want = expected(f, out)
        if code or out != want: return f"exit {code}\n--- expected\n{want}--- got\n{out}{err}"
        if "left in memory: 0" not in err: return err
    elif kind == "errors":
        code, out, err = run("check", f.name, "--json", cwd=d)
        got = sorted((x["line"], x["code"]) for x in json.loads(out))
        want = sorted((i, c) for i, l in enumerate(f.read_text("utf-8").splitlines(), 1) for c in re.findall(r"E\d{4}", l.partition("//")[2]))
        if got != want or not want: return f"expected {want}\ngot      {got}\n{out}{err}"
    elif kind == "blocks":
        code, out, err = run("test", f.name, cwd=d)
        out = re.sub(r"\n *left in memory: \d+", "", out)
        want = expected(f, out)
        if code != ("✗" in want) or out != want: return f"exit {code}\n--- expected\n{want}--- got\n{out}{err}"
    elif kind == "format":
        with tempfile.TemporaryDirectory() as tmp:
            new = pathlib.Path(tmp) / f.name
            shutil.copy(f, new)
            code, out, err = run("fmt", f.name, cwd=tmp)
            got, want = new.read_bytes().decode().replace("\r\n", "\n"), f.with_suffix(".txt").read_text("utf-8")
            if code or got != want: return f"exit {code}\n--- expected\n{want}--- got\n{got}{err}"
            if run("fmt", "--check", f.name, cwd=tmp)[0]: return "formatting a second time changes something"
    else:
        code, out, err = run("run", f.name, cwd=d)
        want = f.read_text("utf-8").splitlines()[0][3:]
        if code != 1 or want not in err: return f"exit {code}, expected: {want}\n{out}{err}"

def safe(f):
    try: return test(f)
    except subprocess.TimeoutExpired: return "out of time"

files = sorted((here / "editor").glob("*.txt")) + sorted((here / "packages").glob("*.txt")) + sorted(p for k in ("pass", "errors", "stop", "blocks", "format", "net", "process", *(["browser"] if os.environ.get("KOLAY_BROWSER") else [])) for p in (here / k).glob("*.kly")
               if p.name not in ("helper.kly", "server.kly"))
with ThreadPoolExecutor() as ex: results = list(ex.map(safe, files))
bad = 0
for f, r in zip(files, results):
    if r: bad += 1; print(f"FAILED {f.parent.name}/{f.name}\n{r}\n")
# The description of the libraries is written by the compiler, it must not be older than the libraries.
doc = here.parent / "docs/library.md"
if (new := run("doc", "--markdown", cwd=here)[1]) != doc.read_text("utf-8"):
    if os.environ.get("ACCEPT"): doc.write_text(new, "utf-8")
    else: bad += 1; print("FAILED docs/library.md is old, write it again with ACCEPT=1\n")
# The end of docs/llm.md is the same list without the explanations.
llm, mark = here.parent / "docs/llm.md", "<!-- written by tests/run.py -->\n"
short = "".join(f"\n### {name}\n\n```\n" + "".join(l + "\n" for c in re.findall(r"^```\n(.*?)^```", body, re.S | re.M) for l in c.splitlines() if l.strip() and not l.strip().startswith("//")) + "```\n"
                for name, body in re.findall(r"^## (.*?)\n(.*?)(?=^## |\Z)", new, re.S | re.M))
text = llm.read_text("utf-8")
if (want := text.partition(mark)[0] + mark + short) != text:
    if os.environ.get("ACCEPT"): llm.write_text(want, "utf-8")
    else: bad += 1; print("FAILED the list in docs/llm.md is old, write it again with ACCEPT=1\n")
# The examples in the documents have to compile. If they say what they print after "->", they are run too.
def example(at):
    name, line, code = at
    with tempfile.TemporaryDirectory() as d:
        f = pathlib.Path(d) / "main.kly"; f.write_text(code, "utf-8")
        want = re.findall(r"// -> (.*)", code)
        r = run("run" if want else "check", "main.kly", cwd=d)
    if r[0] == 0 and (not want or r[1].splitlines() == want): return None
    return f"{name}:{line}\n--- expected\n" + "\n".join(want) + f"\n--- got\n{r[1]}{r[2]}"
shown = [(n, t[:m.start()].count("\n") + 1, m[1]) for n in ("README.md", "docs/guide.md", "docs/llm.md") for t in [(here.parent / n).read_text("utf-8")] for m in re.finditer(r"^```rust\n(.*?)^```", t, re.S | re.M)]
with ThreadPoolExecutor() as ex:
    for r in ex.map(example, shown):
        if r: bad += 1; print(f"FAILED {r}\n")
count = len(files) + 1 + len(shown)
print(f"{count - bad}/{count} passed")
sys.exit(bool(bad))
