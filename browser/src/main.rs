//! Kolay in a web page. The compiler and the runtime are one WebAssembly file, `browser/kolay.js` starts it in a worker.
//!
//! The program to run comes from the standard input. It is compiled to a second WebAssembly module (`wasm.rs`), which
//! uses the memory and the runtime functions of this one. Neither can reach anything the page does not hand over, and
//! that is only a clock, random numbers and a place to write text. So a program cannot see files or the internet.
//! The rest of the compiler is the same code that `kolay` is made from. What needs an operating system is replaced
//! by the files here with the same names.
mod abi;
#[path = "../../src/ast.rs"] mod ast;
#[path = "../../src/descs.rs"] mod descs;
#[path = "../../src/diag.rs"] #[allow(dead_code)] mod diag;
mod ffi;
#[path = "../../src/ide.rs"] #[allow(dead_code)] mod ide;
#[path = "../../src/json.rs"] mod json;
#[path = "../../src/lexer.rs"] mod lexer;
mod libs;
#[path = "../../src/load.rs"] mod load;
#[path = "../../src/lower.rs"] #[allow(dead_code)] mod lower;
#[path = "../../src/mir.rs"] mod mir;
#[path = "../../src/moves.rs"] mod moves;
#[path = "../../src/native.rs"] #[allow(dead_code)] mod native;
mod net;
mod packs;
#[path = "../../src/parser.rs"] mod parser;
mod process;
#[path = "../../src/runtime.rs"] #[allow(dead_code)] mod runtime;
mod tasks;
mod terminal;
mod trace;
mod wasm;

use diag::{Diag, Source, Span};
use std::io::Read;
use std::path::Path;

/// What the page gives
mod page {
    #[link(wasm_import_module = "kolay")]
    unsafe extern "C" {
        /// The errors in the program, as JSON
        pub fn problems(text: *const u8, len: usize);
        /// Makes room for this many functions in the table, and returns the number of the first one.
        pub fn room(functions: u32) -> u32;
        /// Runs the module. `stack`: where the stack of the generated code starts
        pub fn start(module: *const u8, len: usize, stack: usize);
    }
}

/// The libraries that need more than a page can give, and what they need
const AWAY: &[(&str, &str)] = &[("http", "the internet"), ("net", "the internet"), ("ws", "the internet"), ("mail", "the internet"),
    ("process", "other programs"), ("browser", "a browser it can start"), ("sqlite", "a database file")];

/// The stack of the generated code, for values that do not fit in the variables of WebAssembly
const STACK: usize = 16 << 20;

fn main() {
    let mut text = String::new();
    if std::io::stdin().read_to_string(&mut text).is_err() { return eprintln!("the program is not UTF-8 text"); }
    let mut src = Source::default();
    let low = match compile(text, &mut src) {
        Ok(l) => l,
        Err(d) => { let t = src.json(&d); return unsafe { page::problems(t.as_ptr(), t.len()) }; }
    };
    let _ = runtime::ARGS.set(vec![]);
    let _ = runtime::FILES.set(src.files.iter().map(|f| f.path.clone()).collect());
    let stack = Box::leak(vec![0u64; STACK / 8].into_boxed_slice()).as_ptr() as usize;
    let first = unsafe { page::room(low.bodies.len() as u32) };
    match wasm::generate(&src, &low, low.script, first, stack + STACK) {
        Ok(m) => {
            unsafe { *runtime::limit_cell() = stack; page::start(m.as_ptr(), m.len(), stack); }
            runtime::flush();
        }
        Err(e) => { eprintln!("cannot start the program: {e}"); std::process::exit(1) }
    }
}

fn compile(text: String, src: &mut Source) -> Result<lower::Lowered, Vec<Diag>> {
    const NAME: &str = "main.kly";
    let mut look = Source::default();
    let (start, end) = look.add(NAME.into(), &text);
    let toks = lexer::lex(&look.text, start, end).unwrap_or_default();
    let away = |span: Span, what: String| Diag::new("E0217", span, what).help("install Kolay to use it, everything else works here");
    let found: Vec<Diag> = AWAY.iter().filter_map(|(name, need)| Some(away(place(&toks, name)?, format!("'{name}' needs {need}, which a program in a web page cannot reach")))).collect();
    let root = Path::new("");
    let read = |_: &Path| Err("a program in a web page has only one file".to_string());
    let p = load::load(NAME, text, Ok(packs::Graph::alone(root)), root, &read, src);
    if !p.errors.is_empty() { return Err(load::sorted(p.errors)); }
    if !found.is_empty() { return Err(load::sorted(found)); }
    let mut low = lower::lower(src, &p.modules, false);
    let errors = std::mem::take(&mut low.errors);
    if errors.is_empty() { Ok(low) } else { Err(load::sorted(errors)) }
}

/// The first place where a program uses this library
fn place(toks: &[lexer::Token], name: &str) -> Option<Span> {
    use lexer::{StrTok, Tok};
    toks.iter().enumerate().find_map(|(i, t)| match &t.tok {
        Tok::Name(n) if n == name && lexer::before_dot(toks, i) => Some(t.span),
        Tok::Str(ps) => ps.iter().find_map(|p| if let StrTok::Expr(t) = p { place(t, name) } else { None }),
        _ => None,
    })
}
