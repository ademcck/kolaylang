//! `kolay setup`: makes the `kolay` command available in every folder.

use std::path::Path;

#[cfg(windows)]
pub fn run(dir: &Path) -> Result<String, String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(key: isize, sub: *const u16, options: u32, access: u32, out: *mut isize) -> i32;
        fn RegQueryValueExW(key: isize, name: *const u16, reserved: *mut u32, kind: *mut u32, data: *mut u8, size: *mut u32) -> i32;
        fn RegSetValueExW(key: isize, name: *const u16, reserved: u32, kind: u32, data: *const u8, size: u32) -> i32;
        fn RegCloseKey(key: isize) -> i32;
    }
    #[link(name = "user32")]
    unsafe extern "system" { fn SendMessageTimeoutW(to: isize, msg: u32, w: usize, l: *const u16, flags: u32, ms: u32, out: *mut usize) -> isize; }
    const CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
    const READ: u32 = 1;
    const WRITE: u32 = 2;
    const MISSING: i32 = 2;
    const EXPAND: u32 = 2;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let fail = |e: i32| format!("cannot change the PATH setting: {}", std::io::Error::from_raw_os_error(e));
    let name = wide("Path");
    unsafe {
        let mut key = 0;
        let e = RegOpenKeyExW(CURRENT_USER, wide("Environment").as_ptr(), 0, READ | WRITE, &mut key);
        if e != 0 { return Err(fail(e)); }
        let done = (|| {
            // Its kind (text, or text with %NAME% in it) is kept, and the existing text stays as it is.
            let (mut kind, mut size) = (EXPAND, 0u32);
            let e = RegQueryValueExW(key, name.as_ptr(), std::ptr::null_mut(), &mut kind, std::ptr::null_mut(), &mut size);
            if e != 0 && e != MISSING { return Err(fail(e)); }
            let mut old = vec![0u16; (size as usize).div_ceil(2)];
            if e == 0 && size > 0 {
                let e = RegQueryValueExW(key, name.as_ptr(), std::ptr::null_mut(), &mut kind, old.as_mut_ptr() as *mut u8, &mut size);
                if e != 0 { return Err(fail(e)); }
                if kind != 1 && kind != EXPAND { return Err("the PATH setting has an unexpected type, nothing was changed".into()); }
            }
            while old.last() == Some(&0) { old.pop(); }
            let add: Vec<u16> = dir.as_os_str().encode_wide().collect();
            let same = |p: &[u16]| String::from_utf16_lossy(p).trim_end_matches('\\').to_lowercase() == dir.to_string_lossy().trim_end_matches('\\').to_lowercase();
            if old.split(|c| *c == b';' as u16).any(same) { return Ok(false); }
            if !old.is_empty() && old.last() != Some(&(b';' as u16)) { old.push(b';' as u16); }
            old.extend(add);
            old.push(0);
            let e = RegSetValueExW(key, name.as_ptr(), 0, kind, old.as_ptr() as *const u8, (old.len() * 2) as u32);
            if e != 0 { Err(fail(e)) } else { Ok(true) }
        })();
        RegCloseKey(key);
        if !done? { return Ok(format!("{} is already on the PATH", dir.display())); }
        // So that the open Windows Explorer reads the new setting, otherwise it would not see it until the next sign-in.
        let mut out = 0;
        SendMessageTimeoutW(0xffff, 0x1a, 0, wide("Environment").as_ptr(), 2, 3000, &mut out);
    }
    Ok(format!("added {} to the PATH\nopen a new terminal, then 'kolay' works in every folder", dir.display()))
}

#[cfg(not(windows))]
pub fn run(dir: &Path) -> Result<String, String> {
    if std::env::var_os("PATH").iter().flat_map(std::env::split_paths).any(|p| p == dir) { return Ok(format!("{} is already on the PATH", dir.display())); }
    Ok(format!("to use 'kolay' in every folder, add this line to ~/.profile and open a new terminal:\n  export PATH=\"$PATH:{}\"", dir.display()))
}
