"""Compares Kolay with other languages: python run.py [path of kolay] [--charts]
Every program runs as a separate process, so startup is included. The best time is printed, and on Linux
the most memory it used. Languages that are not installed are left out. --charts draws the pictures in docs/images."""
import os, pathlib, shutil, subprocess, sys, tempfile, time
here = pathlib.Path(__file__).resolve().parent
sys.stdout.reconfigure(encoding="utf-8")
exe = ".exe" if os.name == "nt" else ""
args = [a for a in sys.argv[1:] if a != "--charts"]
kolay = next((p for p in [*args, here.parent / f"target/release/kolay{exe}", here.parent / f"kolay{exe}"] if pathlib.Path(p).is_file()), None) or sys.exit("kolay was not found")
NAMES = {"calls": "Function calls", "loops": "Loops and math", "lists": "Lists", "matrix": "Decimal math", "words": "Text and Map", "sorting": "Sorting", "parallel": "All cores", "startup": "Startup"}
LANGS = ["Kolay", "Rust", "Go", "JavaScript", "Python"]
tmp = pathlib.Path(tempfile.mkdtemp())

def command(lang, n):
    """Builds the program if needed and gives the command that runs it, or None."""
    out = str(tmp / f"{n}-{lang}{exe}")
    build = lambda *cmd: subprocess.run(cmd, cwd=here, capture_output=True).returncode == 0
    if lang == "Kolay": return [out] if build(str(kolay), "build", f"{n}.kly", "-o", out) else sys.exit(f"{n}.kly could not be built")
    if lang == "Python": return [sys.executable, f"{n}.py"]
    if lang == "JavaScript": return ["node", f"{n}.js"] if shutil.which("node") else None
    if lang == "Go": return [out] if shutil.which("go") and build("go", "build", "-o", out, f"{n}.go") else None
    # On Windows rustc also needs Microsoft's linker. Without it, programs built in advance are used if they are there.
    if shutil.which("rustc") and build("rustc", "-O", f"{n}.rs", "-o", out): return [out]
    ready = here / "rust-built" / f"{n}.exe"
    return [str(ready)] if os.name == "nt" and ready.is_file() else None

def once(cmd):
    t = time.perf_counter(); p = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", cwd=here); t = time.perf_counter() - t
    if p.returncode: sys.exit(f"{cmd}: {p.stderr}")
    return t, p.stdout.strip()

def memory(cmd):
    """The most memory the program used, in MB."""
    if not pathlib.Path("/usr/bin/time").is_file(): return None
    p = subprocess.run(["/usr/bin/time", "-f", "%M", *cmd], capture_output=True, text=True, cwd=here)
    return int(p.stderr.split()[-1]) / 1024

def measure(n):
    row, answers = {}, set()
    for lang in LANGS:
        if not (cmd := command(lang, n)): continue
        first, answer = once(cmd); answers.add(answer)
        # Slow programs run twice, the others seven times.
        times = [first] + [once(cmd)[0] for _ in range(1 if first > 2 else 6 if n != "startup" else 20)]
        row[lang] = min(times), memory(cmd)
    return row if len(answers) == 1 else sys.exit(f"{n}: different results: {answers}")

def chart(title, note, panels, unit, dark):
    """Small charts side by side, one per program. Each has its own scale and starts at zero."""
    back, ink, soft, line, accent, other = ("#0d1117", "#f0f6fc", "#9198a1", "#3d444d", "#338ced", "#59616b") if dark else ("#ffffff", "#1f2328", "#59636e", "#d1d9e0", "#257de0", "#b4bcc5")
    cols, wide, high, bar = 2, 420, 28 + 24 * len(LANGS) + 24, 14
    rows = -(-len(panels) // cols)
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {cols * wide + 40} {rows * high + 84}" font-family="-apple-system, Segoe UI, Helvetica, Arial, sans-serif" font-size="13" role="img" aria-label="{title}">',
           f'<rect width="100%" height="100%" rx="8" fill="{back}"/>',
           f'<text x="24" y="34" font-size="17" font-weight="600" fill="{ink}">{title}</text><text x="24" y="56" fill="{soft}">{note}</text>']
    for i, (name, row) in enumerate(panels):
        x, y = 24 + i % cols * wide, 78 + i // cols * high
        out.append(f'<text x="{x}" y="{y + 12}" font-weight="600" fill="{ink}">{name}</text>')
        most, start = max(row.values()), x + 84
        for k, (lang, v) in enumerate(row.items()):
            top, w = y + 26 + k * 24, max(v / most * (wide - 84 - 90), 2)
            r = min(4, w / 2)
            mine = lang == "Kolay"
            out.append(f'<text x="{start - 8}" y="{top + 12}" text-anchor="end" fill="{ink if mine else soft}"{" font-weight=\"600\"" if mine else ""}>{lang}</text>'
                       f'<path d="M{start} {top}h{w - r:.1f}q{r:.1f} 0 {r:.1f} {r:.1f}v{bar - 2 * r:.1f}q0 {r:.1f} -{r:.1f} {r:.1f}h-{w - r:.1f}z" fill="{accent if mine else other}"/>'
                       f'<text x="{start + w + 7:.1f}" y="{top + 12}" fill="{ink if mine else soft}"{" font-weight=\"600\"" if mine else ""}>{unit(v)}</text>')
        out.append(f'<path d="M{start - .5} {y + 22}v{24 * len(row)}" stroke="{line}"/>')
    return "\n".join(out + ["</svg>", ""])

seconds = lambda v: f"{v:.2f} s" if v >= 1 else f"{v * 1000:.0f} ms" if v >= .01 else f"{v * 1000:.1f} ms"
megabytes = lambda v: f"{v:.0f} MB" if v >= 10 else f"{v:.1f} MB"

try:
    results = {}
    print(f"{'':16}" + "".join(f"{l:>20}" for l in LANGS))
    for n, title in NAMES.items():
        results[title] = row = measure(n)
        cell = lambda l: "-" if l not in row else seconds(row[l][0]) + (f" {megabytes(row[l][1]):>7}" if row[l][1] else "")
        print(f"{title:16}" + "".join(f"{cell(l):>20}" for l in LANGS), flush=True)
    if "--charts" in sys.argv:
        images = here.parent / "docs/images"; images.mkdir(exist_ok=True)
        speed = [(t, {l: v[0] for l, v in r.items()}) for t, r in results.items()]
        space = [(t, {l: v[1] for l, v in r.items() if v[1]}) for t, r in results.items() if t in ("Lists", "Text and Map", "Sorting", "Startup")]
        for mode in "light", "dark":
            (images / f"speed-{mode}.svg").write_text(chart("Time to finish", "Shorter is better. Each program has its own scale.", speed, seconds, mode == "dark"), encoding="utf-8", newline="\n")
            if all(r for _, r in space): (images / f"memory-{mode}.svg").write_text(chart("Most memory used", "Shorter is better. Each program has its own scale.", space, megabytes, mode == "dark"), encoding="utf-8", newline="\n")
finally: shutil.rmtree(tmp, ignore_errors=True)
