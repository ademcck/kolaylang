//! C libraries: loading them and converting text.
use crate::runtime::{arg, die, Str};
use libloading::Library;
use std::ffi::{c_char, CStr, CString};
use std::path::{Path, PathBuf};

/// The addresses of the functions, in the requested order. If the name is short, like
/// `sqlite3`, it is searched for by the naming rules of the operating system.
pub fn load(fns: &[(String, String)], dir: &Path) -> Result<Vec<u64>, String> {
    let mut libs: Vec<(&str, Library)> = vec![];
    let mut out = vec![];
    for (lib, name) in fns {
        let k = match libs.iter().position(|l| l.0 == lib) {
            Some(k) => k,
            None => {
                let found = names(lib, dir).iter().find_map(|p| unsafe { Library::new(p) }.ok());
                libs.push((lib, found.ok_or_else(|| format!("C library '{lib}' was not found, you can put it in the program's folder"))?));
                libs.len() - 1
            }
        };
        let f = unsafe { libs[k].1.get::<*const u8>(name.as_bytes()) }.map_err(|_| format!("library '{lib}' has no function named '{name}'"))?;
        out.push(*f as u64);
    }
    // They stay loaded until the program ends.
    for (_, l) in libs { std::mem::forget(l); }
    Ok(out)
}

fn names(lib: &str, dir: &Path) -> Vec<PathBuf> {
    let base = matches!(lib, "c" | "m");
    let files: Vec<String> = if cfg!(windows) {
        // On Windows the standard functions of C and math are in a single file.
        if base { vec!["ucrtbase.dll".into()] } else if lib.ends_with(".dll") { vec![lib.into()] } else { vec![format!("{lib}.dll"), format!("lib{lib}.dll")] }
    } else if cfg!(target_os = "macos") {
        if base { vec!["libSystem.B.dylib".into()] } else { vec![format!("lib{lib}.dylib"), lib.into()] }
    } else if base { vec![format!("lib{lib}.so.6")] } else {
        // Without the developer package, only the file with a version number is there.
        std::iter::once(format!("lib{lib}.so")).chain((0..20).map(|n| format!("lib{lib}.so.{n}"))).chain([lib.to_string()]).collect()
    };
    let near = files.iter().filter(|_| !base).map(|f| std::path::absolute(dir.join(f)).unwrap_or_default()).filter(|p| p.is_file());
    near.chain(files.iter().map(PathBuf::from)).collect()
}

/// The zero-terminated copy C expects. It is freed with `rt_c_free` after the call.
pub extern "C" fn rt_c_text(s0: usize, s1: usize, s2: usize, line: i64) -> *mut c_char {
    match CString::new(arg(s0, s1, s2).get()) { Ok(c) => c.into_raw(), Err(_) => die("program stopped: a string passed to C contains a zero character", line) }
}
pub extern "C" fn rt_c_free(p: *mut c_char) { unsafe { drop(CString::from_raw(p)) } }
/// A copy of the text that came from C
pub extern "C" fn rt_c_str(p: *const c_char, line: i64, out: *mut Str) {
    if p.is_null() { die("program stopped: the C function returned no string (NULL); if that can happen, make the return type 'str?'", line) }
    unsafe { *out = Str::new(CStr::from_ptr(p).to_string_lossy().into_owned()) }
}
pub extern "C" fn rt_c_opt_str(p: *const c_char, out: *mut u64) {
    unsafe {
        std::ptr::write_bytes(out, 0, 4);
        if !p.is_null() { *out = 1; rt_c_str(p, 0, out.add(1) as *mut Str); }
    }
}
/// `bits`: the width of the C type, negative if unsigned
pub extern "C" fn rt_c_int(v: i64, bits: i64, line: i64) -> i64 {
    let (lo, hi) = if bits < 0 { (0, (1i64 << -bits) - 1) } else { (-(1i64 << (bits - 1)), (1i64 << (bits - 1)) - 1) };
    if v < lo || v > hi { die(&format!("program stopped: {v} does not fit the type C expects, it must be between {lo} and {hi}"), line) }
    v
}

crate::table! { symbols: rt_c_text rt_c_free rt_c_str rt_c_opt_str rt_c_int }
