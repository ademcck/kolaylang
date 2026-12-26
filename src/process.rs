//! `process`: runs other programs. No shell is involved, values are passed to the program as
//! they are, so a `;` or `&` inside a value cannot start a new command.

use crate::runtime::{List, Str, arg, flush, put_res};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn command(name: &str, args: *const List, dir: &str) -> Result<Command, String> {
    if name.trim().is_empty() { return Err("the program name is empty".into()); }
    if !dir.is_empty() && !Path::new(dir).is_dir() { return Err(format!("cannot run {name}: folder {dir} does not exist")); }
    let mut c = Command::new(find(name));
    c.envs(crate::libs::system::changed().iter());
    c.args(unsafe { std::slice::from_raw_parts(if (*args).len == 0 { std::ptr::dangling() } else { (*args).data as *const Str }, (*args).len as usize) }.iter().map(|s| s.get()));
    if !dir.is_empty() { c.current_dir(dir); }
    Ok(c)
}

/// If a folder is written, the path is relative to this program's own folder, `dir` does not change that.
/// On Windows, `.cmd` files such as `npm` are found too, while the operating system only looks for `.exe`.
fn find(name: &str) -> PathBuf {
    let p = Path::new(name);
    if p.components().count() > 1 { return std::path::absolute(p).unwrap_or(p.into()); }
    if !cfg!(windows) || p.extension().is_some() { return p.into(); }
    let exts = ["exe", "com", "cmd", "bat"];
    std::env::var_os("PATH").iter().flat_map(std::env::split_paths).filter(|d| d.is_absolute())
        .find_map(|d| exts.iter().map(|e| d.join(format!("{name}.{e}"))).find(|f| f.is_file())).unwrap_or(p.into())
}

fn start(name: &str, c: &mut Command) -> Result<Child, String> {
    c.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("cannot run {name}: program not found"),
        _ => format!("cannot run {name}: {}", crate::runtime::io_text(&e)),
    })
}

struct Done { text: String, errors: String, code: i64 }

fn collect(name: &str, args: *const List, input: &str, dir: &str, timeout: f64) -> Result<Done, String> {
    let mut c = command(name, args, dir)?;
    c.stdin(if input.is_empty() { Stdio::null() } else { Stdio::piped() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let limit = if timeout > 0.0 { Duration::try_from_secs_f64(timeout).ok().and_then(|d| Instant::now().checked_add(d)) } else { None };
    // Runs in its own group, so that the programs it started can also be stopped when time runs out.
    #[cfg(unix)]
    if limit.is_some() { std::os::unix::process::CommandExt::process_group(&mut c, 0); }
    let mut child = start(name, &mut c)?;
    // All three directions are handled at the same time, or both sides would wait forever once one filled up.
    if let Some(mut to) = child.stdin.take() {
        let input = input.to_string();
        std::thread::spawn(move || { let _ = to.write_all(input.as_bytes()); });
    }
    let (tx, rx) = mpsc::channel();
    let (o, e) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    for (i, mut from) in [(0, Box::new(o) as Box<dyn Read + Send>), (1, Box::new(e))] {
        let tx = tx.clone();
        std::thread::spawn(move || { let mut b = vec![]; let r = from.read_to_end(&mut b); let _ = tx.send((i, r.map(|_| b))); });
    }
    let mut parts = [vec![], vec![]];
    let late = |child: &mut Child| { stop(child); Err(format!("{name} did not finish in {timeout} seconds and was stopped")) };
    for _ in 0..2 {
        let got = match limit {
            None => rx.recv().ok(),
            Some(t) => match rx.recv_timeout(t.saturating_duration_since(Instant::now())) { Ok(x) => Some(x), Err(_) => return late(&mut child) },
        };
        if let Some((i, b)) = got { parts[i] = b.map_err(|e| format!("cannot read the output of {name}: {e}"))?; }
    }
    // The time limit also covers a program that closed its output but keeps running.
    let status = loop {
        if limit.is_none() { break child.wait(); }
        match child.try_wait() {
            Ok(Some(s)) => break Ok(s),
            Err(e) => break Err(e),
            Ok(None) if limit.is_some_and(|t| Instant::now() >= t) => return late(&mut child),
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
        }
    }.map_err(|e| format!("cannot wait for {name}: {e}"))?;
    let [o, e] = parts;
    Ok(Done { text: decode(o), errors: decode(e), code: code(status) })
}

fn code(s: std::process::ExitStatus) -> i64 {
    #[cfg(unix)]
    if let Some(n) = std::os::unix::process::ExitStatusExt::signal(&s) { return 128 + n as i64; }
    s.code().unwrap_or(-1) as i64
}

#[cfg(unix)]
fn stop(child: &mut Child) {
    unsafe extern "C" { fn kill(pid: i32, signal: i32) -> i32; }
    unsafe { kill(-(child.id() as i32), 9) };
    let _ = child.wait();
}
#[cfg(windows)]
fn stop(child: &mut Child) {
    let _ = Command::new("taskkill").args(["/T", "/F", "/PID", &child.id().to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    let _ = child.kill();
    let _ = child.wait();
}

/// Windows' own programs do not print UTF-8 but the old character table of the console.
fn decode(b: Vec<u8>) -> String {
    match String::from_utf8(b) { Ok(s) => s, Err(e) => old_text(e.as_bytes()) }
}
#[cfg(not(windows))]
fn old_text(b: &[u8]) -> String { String::from_utf8_lossy(b).into_owned() }
#[cfg(windows)]
fn old_text(b: &[u8]) -> String {
    #[link(name = "kernel32")]
    unsafe extern "system" { fn MultiByteToWideChar(page: u32, flags: u32, from: *const u8, len: i32, to: *mut u16, size: i32) -> i32; }
    const OEM: u32 = 1;
    let Ok(len) = i32::try_from(b.len()) else { return String::from_utf8_lossy(b).into_owned() };
    unsafe {
        let n = MultiByteToWideChar(OEM, 0, b.as_ptr(), len, std::ptr::null_mut(), 0);
        let mut w = vec![0u16; n.max(0) as usize];
        MultiByteToWideChar(OEM, 0, b.as_ptr(), len, w.as_mut_ptr(), n);
        if n > 0 { String::from_utf16_lossy(&w) } else { String::from_utf8_lossy(b).into_owned() }
    }
}

/// The result has the form `Output!`: flag, output, error output, code, error
#[allow(clippy::too_many_arguments)]
pub extern "C" fn rt_process_output(n0: usize, n1: usize, n2: usize, args: *const List, i0: usize, i1: usize, i2: usize, d0: usize, d1: usize, d2: usize, timeout: f64, out: *mut u64) {
    let (name, input, dir) = (arg(n0, n1, n2), arg(i0, i1, i2), arg(d0, d1, d2));
    flush();
    unsafe {
        match collect(name.get(), args, input.get(), dir.get(), timeout) {
            Ok(d) => {
                put_res(out, Ok(None), 7);
                *(out.add(1) as *mut Str) = Str::new(d.text);
                *(out.add(4) as *mut Str) = Str::new(d.errors);
                *out.add(7) = d.code as u64;
            }
            Err(e) => put_res(out, Err(e), 7),
        }
    }
}

/// Leaves the screen and keyboard to the program and returns its code when it ends.
pub extern "C" fn rt_process_show(n0: usize, n1: usize, n2: usize, args: *const List, d0: usize, d1: usize, d2: usize, out: *mut u64) {
    let (name, dir) = (arg(n0, n1, n2), arg(d0, d1, d2));
    flush();
    let r = command(name.get(), args, dir.get()).and_then(|mut c| start(name.get(), &mut c))
        .and_then(|mut c| c.wait().map_err(|e| format!("cannot wait for {}: {e}", name.get())));
    unsafe { put_res(out, r.map(|s| Some(code(s) as u64)), 1) }
}

pub extern "C" fn rt_process_exit(code: i64) { flush(); std::process::exit(code as i32) }

crate::table! { symbols: rt_process_output rt_process_show rt_process_exit }
