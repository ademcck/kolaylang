#!/usr/bin/env python3
"""Installs, updates and removes Kolay the way people do, from a fake release page on this computer.
    python tests/install.py kolay [kolay-windows-x64-setup.exe]
On Linux and macOS it uses a home folder of its own. On Windows it changes the settings of the person who runs it,
so there it only runs with CI=true."""
import hashlib, http.server, io, os, pathlib, platform, shutil, subprocess, sys, tarfile, tempfile, threading, time

here = pathlib.Path(__file__).resolve().parent
kolay = pathlib.Path(sys.argv[1]).resolve()
windows = os.name == "nt"
if windows and os.environ.get("CI") != "true": sys.exit("this changes the PATH and the installed Kolay of this computer, so it only runs with CI=true")
sys.stdout.reconfigure(encoding="utf-8")

if windows: name, data = "kolay-windows-x64-setup.exe", pathlib.Path(sys.argv[2]).read_bytes()
else:
    system = f"{'macos' if sys.platform == 'darwin' else 'linux'}-{'arm64' if platform.machine() in ('arm64', 'aarch64') else 'x64'}"
    name, out = f"kolay-{system}.tar.gz", io.BytesIO()
    with tarfile.open(fileobj=out, mode="w:gz", compresslevel=1) as t: t.add(kolay, f"kolay-{system}/kolay")
    data = out.getvalue()
damaged = False

class Releases(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        path, body = self.path.strip("/"), None
        if path == "latest":
            self.send_response(302); self.send_header("Location", "/tag/v99.0.0"); self.send_header("Content-Length", "0"); self.end_headers()
            return
        if path == "tag/v99.0.0": body = b"a page"
        if path.startswith(("latest/download/", "download/v99.0.0/")):
            file = path.split("/")[-1]
            if file == "checksums.txt": body = f"{'0' * 64}  other\n{hashlib.sha256(data).hexdigest()}  {name}\n".encode()
            if file == name: body = data[:-1] + b"x" if damaged else data
        self.send_response(200 if body else 404); self.send_header("Content-Length", str(len(body or b""))); self.end_headers()
        self.wfile.write(body or b"")

server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Releases)
threading.Thread(target=server.serve_forever, daemon=True).start()
version = subprocess.run([kolay, "--version"], capture_output=True, text=True, check=True).stdout.strip()
number = version.split()[1]

def check(what, ok, more=""):
    print(("✓ " if ok else "✗ ") + what, flush=True)
    if not ok: sys.exit(str(more))

def run(*a, env, ok=True, **k):
    p = subprocess.run([str(x) for x in a], env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=300, **k)
    out = p.stdout.decode("utf-8", "replace").replace("\r\n", "\n")
    if (p.returncode == 0) != ok: check(f"{a[0]} ends with {p.returncode}", False, out)
    return out

def on_unix(tmp):
    global damaged
    home = tmp / "it's me"; home.mkdir()
    before = "# mine\nexport A=1"
    (home / ".profile").write_text(before); (home / ".zshrc").write_text(before)
    env = dict(HOME=str(home), PATH="/usr/bin:/bin:/usr/sbin:/sbin", SHELL="/bin/bash", KOLAY_RELEASES=f"http://127.0.0.1:{server.server_port}")
    exe = home / ".kolay/bin/kolay"
    install = lambda ok=True: run("sh", here.parent / "install/install.sh", env=env, ok=ok)
    out = install()
    check("the command installs", f"installed {version}" in out and exe.is_file(), out)
    check("a new terminal knows kolay", run("sh", "-c", ". ~/.profile; cd /; kolay --version", env=env).strip() == version)
    if shutil.which("zsh"): check("so does zsh", run("zsh", "-ic", "kolay --version", env=env).strip().endswith(version))
    install()
    check("a second time adds nothing", (home / ".profile").read_text().count("kolay setup") == 1)

    old = exe.stat().st_ino
    out = run(exe, "upgrade", env=env)
    check("upgrade", f"kolay {number} -> 99.0.0" in out and exe.stat().st_ino != old, out)
    damaged = True
    old = exe.stat().st_ino
    out = run(exe, "upgrade", env=env, ok=False) + install(ok=False)
    check("a damaged download changes nothing", out.count("is not what was published") == 2 and exe.stat().st_ino == old and [p.name for p in exe.parent.iterdir()] == ["kolay"], out)

    copy = tmp / "kolay"; shutil.copy(kolay, copy)
    check("a loose program does not remove itself", "not put here by an installer" in run(copy, "uninstall", env=env, ok=False) and copy.is_file())
    run(exe, "uninstall", env=env)
    check("uninstall", not (home / ".kolay").exists() and (home / ".profile").read_text() == before + "\n" == (home / ".zshrc").read_text())

def on_windows(tmp):
    global damaged
    import winreg
    def setting(new=None):
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, "Environment", 0, winreg.KEY_ALL_ACCESS) as k:
            if new is not None: winreg.SetValueEx(k, "Path", 0, winreg.REG_EXPAND_SZ, new)
            try: return winreg.QueryValueEx(k, "Path")
            except FileNotFoundError: return "", winreg.REG_EXPAND_SZ
    def entry():
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{7C0B1D0E-5B0C-4C59-9C0E-3F6B8A2D41E7}_is1") as k: return winreg.QueryValueEx(k, "DisplayVersion")[0]
        except FileNotFoundError: return None
    # Somebody who already has a loose kolay on the PATH, and an entry with a name in it
    loose = tmp / "loose"; loose.mkdir(); shutil.copy(kolay, loose / "kolay.exe")
    before = f"{loose};%USERPROFILE%\\ç tools;"
    setting(before)
    env = dict(os.environ, KOLAY_RELEASES=f"http://127.0.0.1:{server.server_port}")
    dir = pathlib.Path(os.environ["LOCALAPPDATA"]) / "Programs/Kolay"
    exe = dir / "kolay.exe"
    script = here.parent / "install/install.ps1"
    for shell in ("powershell", "pwsh"):
        out = run(shell, "-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", f"Get-Content -Raw '{script}' | iex; cd \\; (Get-Command kolay).Source", env=env)
        check(f"the command installs in {shell} and works at once", f"installed {version}" in out and out.strip().lower().endswith(str(exe).lower()), out)
    check("it is first on the PATH, the rest is unchanged", setting() == (f"{dir};{before}", winreg.REG_EXPAND_SZ), setting())
    check("it is in the settings of Windows", entry() == number, entry())
    new = dict(env, PATH=os.path.expandvars(setting()[0]) + ";" + os.environ["PATH"])
    check("a new terminal knows kolay", run("cmd", "/c", "where kolay && kolay --version", env=new, cwd=tmp).splitlines()[0].lower() == str(exe).lower())

    (tmp / "long.kly").write_text("time.sleep(60.0)\n")
    busy = subprocess.Popen([str(exe), "run", str(tmp / "long.kly")])
    time.sleep(2)
    check("a program is running", busy.poll() is None)
    old = exe.stat().st_ino
    out = run(exe, "upgrade", env=env)
    check("upgrade while a program runs", f"kolay {number} -> 99.0.0" in out and exe.stat().st_ino != old and busy.poll() is None, out)
    busy.kill(); busy.wait()
    damaged = True
    out = run(exe, "upgrade", env=env, ok=False)
    check("a damaged download changes nothing", "is not what was published" in out and run(exe, "--version", env=env).strip() == version, out)
    damaged = False

    check("a loose program does not remove itself", "not put here by an installer" in run(loose / "kolay.exe", "uninstall", env=env, ok=False))
    run(dir / "unins000.exe", "/VERYSILENT", "/SUPPRESSMSGBOXES", env=env)
    # The uninstaller goes on in a copy of itself.
    for _ in range(60):
        if not dir.exists() and entry() is None: break
        time.sleep(0.5)
    check("uninstall", not dir.exists() and entry() is None, list(dir.iterdir()) if dir.exists() else entry())
    check("the PATH is as before", setting()[0] == before, setting())

with tempfile.TemporaryDirectory() as tmp: (on_windows if windows else on_unix)(pathlib.Path(tmp).resolve())
print("installing works")
