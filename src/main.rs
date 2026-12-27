//! kolay: the compiler and runner of the language.
mod ast;
mod codegen;
mod descs;
mod diag;
mod docs;
mod ffi;
mod fmt;
mod ide;
mod image;
mod json;
mod lexer;
mod libs;
mod load;
mod loops;
mod lower;
mod lsp;
mod mir;
mod moves;
mod native;
mod net;
mod packs;
mod parser;
mod process;
mod runtime;
mod setup;
mod tasks;
mod trace;

use diag::{Diag, Source};
use load::{Loaded, load, sorted};
use std::path::{Path, PathBuf};
use std::process::exit;

const HELP: &str = concat!("kolay ", env!("CARGO_PKG_VERSION"), ", early version

Usage:
  kolay run file.kly [args]         compiles and runs the program
  kolay test file.kly               runs the 'test' blocks in the file
  kolay build file.kly [-o name]    builds a standalone program file
  kolay check file.kly [--json]     checks the code without running it
  kolay fmt file.kly [--check]      tidies up spacing and indentation
  kolay new name                    creates a project folder; inside it, 'kolay run' is enough
  kolay add name[@version]          adds a package, '--name x' gives it another name
  kolay add owner/repo[@version]    adds a package from GitHub that nobody has checked
  kolay remove name                 removes the package
  kolay update [name]               moves packages to the newest compatible version
  kolay allow name permission       gives a package permission: files, net, process, env, c
  kolay install                     downloads the packages in kolay.toml, and again those that are damaged
  kolay inspect owner/repo[@version]  shows what a package on GitHub is and asks for, as JSON
  kolay list                        shows the packages of the project and where they are
  kolay doc [name]                  shows what the libraries can do, for example: kolay doc http
  kolay lsp                         talks to editors, used by the VS Code extension
  kolay licenses                    shows the licenses of what kolay is made with
  kolay setup [--remove]            makes 'kolay' work in every folder, or undoes that
  kolay upgrade                     gets the newest version of Kolay itself
  kolay uninstall                   removes Kolay from this computer
  kolay --version                   prints the version");

fn main() {
    // A large stack for deeply nested code. The main stack on Windows is only 1 MB.
    // `kolay doc | head` stops reading early, that is not an error.
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        if p.payload().downcast_ref::<String>().is_some_and(|m| m.starts_with("failed printing to")) { exit(1) }
        usual(p)
    }));
    let t = std::thread::Builder::new().stack_size(256 << 20).spawn(start).expect("cannot start a thread");
    if t.join().is_err() {
        eprintln!("this is a bug in the compiler, not in your code");
        exit(2);
    }
}

fn start() {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    // A file made with `kolay build`: no command is read, the program inside it runs.
    if let Some(p) = image::Image::attached() {
        let _ = runtime::ARGS.set(args);
        let dir = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_path_buf())).unwrap_or_default();
        return start_program(p, &dir);
    }
    let done = |r: Result<(), String>| if let Err(e) = r { eprintln!("{e}"); exit(1) };
    let mut args: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    // In a project folder, no file name is needed.
    let main;
    if let ["run" | "build" | "test" | "check"] = args[..] {
        main = packs::main_file().unwrap_or_else(|e| { eprintln!("{e}"); exit(2) });
        args.push(&main);
    }
    match args.as_slice() {
        ["new", name] => done(packs::new(name)),
        ["add", rest @ ..] if let Some((&[what], name, allow)) = options(rest).as_ref().map(|(a, n, y)| (a.as_slice(), *n, y.unwrap_or(""))) => done(packs::add(what, name, allow)),
        ["remove", name] => done(packs::remove(name)),
        ["update", rest @ ..] if let Some((a, None, allow)) = options(rest) && a.len() < 2 => done(packs::update(a.first().copied(), allow.unwrap_or(""))),
        ["allow", what, list] => done(packs::allow(what, list)),
        ["setup"] => done(setup::path(false)),
        ["setup", "--remove"] => done(setup::path(true)),
        ["upgrade"] => done(setup::upgrade()),
        ["uninstall"] => done(setup::uninstall()),
        ["list"] => done(packs::list()),
        ["inspect", what] => done(packs::inspect(what)),
        ["install"] => done(packs::install()),
        ["run", path, rest @ ..] => {
            // `kolay run file.kly -- args` is the same, many other tools need the `--`.
            let rest = rest.strip_prefix(&["--"]).unwrap_or(rest);
            let _ = runtime::ARGS.set(rest.iter().map(|s| s.to_string()).collect());
            let p = build(path);
            execute(&p, p.low.script, path);
        }
        ["build", path] => make(path, None),
        ["build", path, "-o", out] | ["build", "-o", out, path] => make(path, Some(out)),
        ["test", path] => test(path),
        // `kolay test` runs each test like this, in a separate process.
        ["test-one", path, n] => {
            let _ = runtime::ARGS.set(vec![]);
            let p = build(path);
            let Some(t) = n.parse::<usize>().ok().and_then(|n| p.low.tests.get(n)) else { exit(2) };
            execute(&p, t.1, path);
        }
        ["check", path] => { build(path); println!("no problems found") }
        ["check", path, "--json"] | ["check", "--json", path] => {
            let mut src = Source::default();
            let d = compile(path, &mut src).err().unwrap_or_default();
            println!("{}", src.json(&d));
            exit(!d.is_empty() as i32)
        }
        ["fmt", rest @ ..] => {
            let check = rest.contains(&"--check");
            let files: Vec<&str> = rest.iter().copied().filter(|a| *a != "--check").collect();
            if files.is_empty() { eprintln!("no file to format was given: kolay fmt file.kly"); exit(2) }
            // An error in one file does not stop the others from being formatted.
            exit(files.iter().map(|f| format(f, check)).max().unwrap())
        }
        ["doc", rest @ ..] => done(docs::run(&rest.iter().map(|s| s.to_string()).collect::<Vec<_>>())),
        ["lsp"] => lsp::serve(),
        ["licenses"] => print!("{}", include_str!("../THIRD-PARTY.txt")),
        ["--version"] | ["version"] => println!("kolay {}", env!("CARGO_PKG_VERSION")),
        [] | ["help"] | ["--help"] => println!("{HELP}"),
        _ => { eprintln!("unknown command\n\n{HELP}"); exit(2) }
    }
}

/// Many short-lived memory requests are served several times faster than by the operating
/// system's own allocator, especially on Windows.
/// Not in the debug build, because memory checkers watch the system allocator.
#[cfg(not(debug_assertions))]
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;
#[cfg(debug_assertions)]
use mimalloc as _;

/// The values of the command, `--name` and `--allow`. `None` if there is an unknown option.
type Options<'a> = (Vec<&'a str>, Option<&'a str>, Option<&'a str>);
fn options<'a>(args: &[&'a str]) -> Option<Options<'a>> {
    let mut out: Options = (vec![], None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match *a {
            "--name" => out.1 = Some(it.next()?),
            "--allow" => out.2 = Some(it.next()?),
            a if a.starts_with("--") => return None,
            a => out.0.push(a),
        }
    }
    Some(out)
}

struct Built { src: Source, low: lower::Lowered }

/// Compiles. If there are errors, prints them and exits.
fn build(path: &str) -> Built {
    let mut src = Source::default();
    match compile(path, &mut src) {
        Ok(low) => Built { src, low },
        Err(d) => {
            for d in &d { eprintln!("{}", src.render(d)); }
            eprintln!("{} error{} found, the program was not run", d.len(), if d.len() == 1 { "" } else { "s" });
            exit(1)
        }
    }
}

/// Reports something the compiler or the runner could not do.
fn trouble(e: String) -> ! { eprintln!("cannot start the program: {e}"); exit(1) }

fn execute(p: &Built, entry: usize, path: &str) {
    let dir = Path::new(path).parent().unwrap_or(Path::new("")).to_path_buf();
    start_program(codegen::generate(&p.src, &p.low, entry, false), &dir);
}

fn start_program(p: Result<image::Image, String>, dir: &Path) {
    const STACK: usize = 256 << 20;
    let leaks = std::env::var_os("KOLAY_LEAK_CHECK").is_some();
    if leaks { runtime::count_live(); }
    let f = p.and_then(|p| p.load(dir)).unwrap_or_else(|e| trouble(e));
    // The generated code runs on its own large stack.
    let t = std::thread::Builder::new().stack_size(STACK).spawn(move || { runtime::mark_stack(STACK); f(runtime::limit()); runtime::flush(); });
    if t.unwrap_or_else(|e| trouble(e.to_string())).join().is_err() { exit(2) }
    if leaks { eprintln!("left in memory: {}", runtime::live()); }
}

fn make(path: &str, out: Option<&str>) {
    let p = build(path);
    let out = match out { Some(o) => PathBuf::from(o), None => Path::new(path).with_extension("") };
    let out = if cfg!(windows) && out.extension().is_none_or(|e| !e.eq_ignore_ascii_case("exe")) { PathBuf::from(format!("{}.exe", out.display())) } else { out };
    if out == Path::new(path) { eprintln!("the output cannot overwrite the source file"); exit(2) }
    if let Err(e) = codegen::generate(&p.src, &p.low, p.low.script, true).and_then(|i| i.write_exe(&out)) { eprintln!("{e}"); exit(2) }
    println!("{} is ready", out.display());
}

fn test(path: &str) {
    let p = build(path);
    let tests = &p.low.tests;
    if tests.is_empty() { println!("{path} has no 'test' blocks"); return; }
    let exe = std::env::current_exe().unwrap_or_else(|e| { eprintln!("cannot find kolay: {e}"); exit(2) });
    let mut failed = 0;
    for (i, (name, _)) in tests.iter().enumerate() {
        let out = std::process::Command::new(&exe).args(["test-one", path, &i.to_string()]).output();
        let out = out.unwrap_or_else(|e| { eprintln!("cannot start the test: {e}"); exit(2) });
        if out.status.success() { println!("✓ {name}"); continue; }
        failed += 1;
        println!("✗ {name}");
        for part in [&out.stdout, &out.stderr] {
            for l in String::from_utf8_lossy(part).lines() { println!("    {l}"); }
        }
    }
    println!("\n{}/{} passed", tests.len() - failed, tests.len());
    if failed > 0 { exit(1) }
}

/// Formats the file and returns the exit code. With `check`, only tells whether it is formatted.
fn format(path: &str, check: bool) -> i32 {
    let text = read(Path::new(path)).unwrap_or_else(|e| { eprintln!("cannot read {path}: {e}"); exit(2) });
    let mut src = Source::default();
    let (start, end) = src.add(path.to_string(), &text);
    match fmt::format(&src, start, end) {
        Ok(new) if new == text => 0,
        Ok(_) if check => { println!("{path} is not formatted"); 1 }
        Ok(new) => {
            if let Err(e) = std::fs::write(path, new) { eprintln!("cannot write {path}: {e}"); return 2; }
            println!("{path} formatted");
            0
        }
        Err(d) => { for d in &d { eprintln!("{}", src.render(d)); } 1 }
    }
}

fn read(path: &Path) -> Result<String, String> {
    let b = std::fs::read(path).map_err(|e| e.to_string())?;
    // Windows editors may put an invisible mark at the start of the file.
    let t = String::from_utf8(b).map_err(|_| "the file is not UTF-8 text".to_string())?;
    Ok(t.strip_prefix('\u{feff}').map(String::from).unwrap_or(t))
}

/// Reads and compiles the main file and what it imports.
fn compile(path: &str, src: &mut Source) -> Result<lower::Lowered, Vec<Diag>> {
    let text = read(Path::new(path)).unwrap_or_else(|e| { eprintln!("cannot read {path}: {e}"); exit(2) });
    let root = Path::new(path).parent().unwrap_or(Path::new("")).to_path_buf();
    // A package is used only through `import`, so without one there is no need for the internet.
    let graph = if text.contains("import") { packs::resolve(&root, true) } else { Ok(packs::Graph::alone(&root)) };
    let mut p = load(path, text, graph, &root, &read, src);
    if !p.errors.is_empty() { return Err(sorted(p.errors)); }
    let mut low = lower::lower(src, &p.modules, false);
    p.errors = std::mem::take(&mut low.errors);
    // The move check would be misleading on code that is only half checked.
    if p.errors.is_empty() { Ok(low) } else { Err(sorted(p.errors)) }
}
