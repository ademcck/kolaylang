//! `console`: the keyboard and the screen.
use crate::native::native;
use crate::runtime::{flush, print_part};
#[cfg(target_family = "wasm")]
use crate::terminal::{rpassword, terminal_size};
use std::io::{BufRead, IsTerminal, Read, Write};

fn ask(question: &str) -> Option<String> {
    if !question.is_empty() { print_part(question); }
    flush();
    let mut line = vec![];
    match std::io::stdin().lock().read_until(b'\n', &mut line) { Ok(n) if n > 0 => {} _ => return None }
    let line = String::from_utf8_lossy(&line);
    Some(line.trim_start_matches('\u{feff}').trim_end_matches(['\n', '\r']).to_string())
}
/// Windows shows colors only after this is turned on.
fn colors() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) { return false; }
        if std::env::var_os("FORCE_COLOR").is_some_and(|v| !v.is_empty()) { return true; }
        std::io::stdout().is_terminal() && ready()
    })
}
#[cfg(not(windows))]
fn ready() -> bool { std::env::var_os("TERM").is_none_or(|t| t != "dumb") }
#[cfg(windows)]
fn ready() -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> *mut std::ffi::c_void;
        fn GetConsoleMode(h: *mut std::ffi::c_void, mode: *mut u32) -> i32;
        fn SetConsoleMode(h: *mut std::ffi::c_void, mode: u32) -> i32;
    }
    const OUTPUT: u32 = -11i32 as u32;
    const COLORS: u32 = 4;
    unsafe { let (h, mut m) = (GetStdHandle(OUTPUT), 0); GetConsoleMode(h, &mut m) != 0 && SetConsoleMode(h, m | COLORS) != 0 }
}
fn codes(style: &str) -> String {
    const COLORS: [&str; 8] = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
    let (mut out, mut back) = (vec![], false);
    for w in style.split_whitespace() {
        let color = COLORS.iter().position(|c| *c == w).map(|i| i as u32).or((w == "gray").then_some(60));
        match (w, color) {
            ("on", _) => { back = true; continue; }
            (_, Some(c)) => out.push(c + if back { 40 } else { 30 }),
            ("bold", _) => out.push(1), ("dim", _) => out.push(2), ("italic", _) => out.push(3), ("underline", _) => out.push(4),
            _ => crate::runtime::die(&format!("program stopped: console.style: there is no style {w:?}"), 0),
        }
        back = false;
    }
    out.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(";")
}
/// The width without color codes
fn wide(t: &str) -> usize {
    let (mut n, mut code) = (0, false);
    for c in t.chars() { if c == '\x1b' { code = true } else if code { code = c != 'm' } else { n += 1 } }
    n
}

native! { table:
    fn console_write(t: &str) { print_part(t); if std::io::stdout().is_terminal() { flush(); } }
    fn console_error(t: &str) { flush(); let _ = writeln!(std::io::stderr(), "{t}"); }
    fn console_ask(question: &str) -> Option<String> { ask(question) }
    fn console_password(question: &str) -> Option<String> {
        if !std::io::stdin().is_terminal() { return ask(question); }
        flush();
        rpassword::prompt_password(question).ok()
    }
    fn console_read_all() -> Result<String, String> {
        flush();
        let mut b = vec![];
        std::io::stdin().lock().read_to_end(&mut b).map_err(|e| format!("cannot read the input: {e}"))?;
        let t = String::from_utf8(b).map_err(|_| "cannot read the input: it is not UTF-8 text".to_string())?;
        Ok(t.trim_start_matches('\u{feff}').to_string())
    }
    fn console_style(t: &str, style: &str) -> String { let c = codes(style); if c.is_empty() || !colors() { t.into() } else { format!("\x1b[{c}m{t}\x1b[0m") } }
    fn console_table(rows: Vec<Vec<&str>>, header: Vec<&str>) -> String {
        let all: Vec<&Vec<&str>> = (!header.is_empty()).then_some(&header).into_iter().chain(&rows).collect();
        let n = all.iter().map(|r| r.len()).max().unwrap_or(0);
        let width: Vec<usize> = (0..n).map(|i| all.iter().filter_map(|r| r.get(i)).map(|t| wide(t)).max().unwrap_or(0)).collect();
        // Columns that only hold numbers are aligned to the right.
        let right: Vec<bool> = (0..n).map(|i| { let mut c = rows.iter().filter_map(|r| r.get(i)).filter(|t| !t.is_empty()).peekable(); c.peek().is_some() && c.all(|t| t.trim_end_matches('%').replace(',', "").parse::<f64>().is_ok()) }).collect();
        let line = |r: &Vec<&str>| (0..n).map(|i| {
            let t = r.get(i).copied().unwrap_or("");
            let gap = " ".repeat(width[i] - wide(t));
            if right[i] { format!("{gap}{t}") } else { format!("{t}{gap}") }
        }).collect::<Vec<_>>().join("  ").trim_end().to_string();
        let mut out = vec![];
        if !header.is_empty() { out.push(line(&header)); out.push(width.iter().map(|w| "-".repeat(*w)).collect::<Vec<_>>().join("  ")); }
        out.extend(rows.iter().map(line));
        out.join("\n")
    }
    fn console_is_screen() -> bool { std::io::stdout().is_terminal() }
    fn console_width() -> i64 { terminal_size::terminal_size().map_or(80, |s| s.0.0 as i64) }
    fn console_clear() { if std::io::stdout().is_terminal() && ready() { print_part("\x1b[2J\x1b[3J\x1b[H"); flush(); } }
}
