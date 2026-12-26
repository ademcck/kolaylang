//! `log`: messages with time and level on the error output.
use crate::native::native;
use crate::runtime::{die, flush, io_text};
use std::io::{IsTerminal, Write};
use std::sync::Mutex;

struct State { level: i64, json: bool, file: Option<std::fs::File> }
static STATE: Mutex<Option<State>> = Mutex::new(None);
const NAMES: [&str; 5] = ["debug", "info", "warn", "error", "off"];

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    f(STATE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(|| {
        let level = std::env::var("KOLAY_LOG").ok().and_then(|v| NAMES.iter().position(|n| v.eq_ignore_ascii_case(n))).unwrap_or(1);
        State { level: level as i64, json: false, file: None }
    }))
}

native! { table:
    fn log_write(level: i64, text: &str) {
        with(|s| {
            if level < s.level { return; }
            // What was printed before the message also has to appear before it.
            flush();
            let (name, now) = (NAMES[level as usize], jiff::ZonedDateTime::now());
            let plain = if s.json {
                let mut t = String::new();
                crate::json::quote(&mut t, text);
                format!("{{\"time\":\"{}\",\"level\":\"{name}\",\"text\":{t}}}\n", now.strftime("%Y-%m-%dT%H:%M:%S%.3f%:z"))
            } else {
                // A text from outside must not be able to look like another message.
                format!("{} {:<5} {}\n", now.strftime("%Y-%m-%d %H:%M:%S"), name.to_uppercase(), text.replace('\r', "").replace('\n', "\n    "))
            };
            if let Some(f) = &mut s.file { let _ = f.write_all(plain.as_bytes()); }
            let e = std::io::stderr();
            let color = ["2", "36", "33", "31"][level as usize];
            let shown = if !s.json && e.is_terminal() && std::env::var_os("NO_COLOR").is_none() { plain.replacen(&name.to_uppercase(), &format!("\x1b[{color}m{}\x1b[0m", name.to_uppercase()), 1) } else { plain };
            let _ = e.lock().write_all(shown.as_bytes());
        })
    }
    fn log_level(name: &str) {
        let Some(l) = NAMES.iter().position(|n| *n == name) else { die(&format!("program stopped: unknown log level {name:?}, use \"debug\", \"info\", \"warn\", \"error\" or \"off\""), 0) };
        with(|s| s.level = l as i64)
    }
    fn log_file(path: &str) -> Result<(), String> {
        let f = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| format!("cannot open {path}: {}", io_text(&e)))?;
        with(|s| s.file = Some(f));
        Ok(())
    }
    fn log_json(on: bool) { with(|s| s.json = on) }
}
