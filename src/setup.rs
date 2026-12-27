//! `kolay setup`, `kolay upgrade` and `kolay uninstall`: the `kolay` command itself.
//!
//! An installed Kolay is one program in a folder of its own that is on the PATH, for one person and without
//! administrator rights: `%LOCALAPPDATA%\Programs\Kolay` on Windows, put there by `install/kolay.iss`, and
//! `~/.kolay/bin` elsewhere, put there by `install/install.sh`. Downloaded packages are somewhere else, see
//! `packs::store`, so a new version finds them again.

use crate::{net, packs};
use std::io::Read;
use std::path::{Path, PathBuf};

type R<T> = Result<T, String>;

const SOURCE: &str = "https://github.com/ademcck/kolaylang/releases";
/// The largest file of a release
const MAX: u64 = 200 << 20;

/// Where this program is
fn program() -> R<PathBuf> {
    let p = std::env::current_exe().and_then(|p| if cfg!(windows) { Ok(p) } else { p.canonicalize() });
    p.map_err(|e| format!("cannot find kolay: {e}"))
}

/// Puts the folder of this program on the PATH, or takes it off.
pub fn path(remove: bool) -> R<()> {
    let exe = program()?;
    let dir = exe.parent().unwrap();
    println!("{}", match (change(dir, remove)?, remove) {
        (true, false) => format!("added {} to the PATH\nopen a new terminal, then 'kolay' works in every folder", dir.display()),
        (false, false) => format!("{} is already on the PATH", dir.display()),
        (true, true) => format!("took {} off the PATH", dir.display()),
        (false, true) => format!("{} was not on the PATH", dir.display()),
    });
    Ok(())
}

/// The new setting, or `None` if it stays as it is. The folder comes first, so that another `kolay` further
/// behind does not win. An entry that already does its job is not moved.
#[cfg(any(windows, test))]
fn edited(old: &str, dir: &str, remove: bool, other: impl Fn(&str) -> bool) -> Option<String> {
    let plain = |p: &str| p.trim().trim_matches('"').trim_end_matches('\\').to_lowercase();
    let same = |p: &&str| plain(p) == plain(dir);
    let parts: Vec<&str> = old.split(';').collect();
    let at = parts.iter().position(|p| same(&p));
    if remove { at?; } else if at.is_some_and(|i| !parts[..i].iter().any(|p| other(p))) { return None; }
    let mut rest: Vec<&str> = parts.into_iter().filter(|p| !same(p)).collect();
    if !remove { rest.insert(0, dir); }
    if rest.last() == Some(&"") && rest.len() == 2 && !remove { rest.pop(); }
    Some(rest.join(";"))
}

#[cfg(windows)]
fn change(dir: &Path, remove: bool) -> R<bool> {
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
    let dir = dir.to_str().ok_or("the name of this folder has characters that cannot be on the PATH")?;
    if dir.contains(';') { return Err("a folder with ';' in its name cannot be on the PATH".into()); }
    unsafe {
        let mut key = 0;
        let e = RegOpenKeyExW(CURRENT_USER, wide("Environment").as_ptr(), 0, READ | WRITE, &mut key);
        if e != 0 { return Err(fail(e)); }
        let done = (|| {
            // Its kind (text, or text with %NAME% in it) is kept, and the other entries stay as they are.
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
            let old = String::from_utf16(&old).map_err(|_| "the PATH setting is damaged, nothing was changed")?;
            let Some(new) = edited(&old, dir, remove, |p| Path::new(p.trim_matches('"')).join("kolay.exe").is_file()) else { return Ok(false) };
            let new = wide(&new);
            let e = RegSetValueExW(key, name.as_ptr(), 0, kind, new.as_ptr() as *const u8, (new.len() * 2) as u32);
            if e != 0 { Err(fail(e)) } else { Ok(true) }
        })();
        RegCloseKey(key);
        if !done? { return Ok(false); }
        // So that the open Windows Explorer reads the new setting, otherwise it would not see it until the next sign-in.
        let mut out = 0;
        SendMessageTimeoutW(0xffff, 0x1a, 0, wide("Environment").as_ptr(), 2, 3000, &mut out);
    }
    Ok(true)
}

/// Terminals read the PATH from files in the home folder. Each shell has its own.
#[cfg(not(windows))]
fn change(dir: &Path, remove: bool) -> R<bool> {
    const MARK: &str = "# added by kolay setup";
    let dir = dir.to_str().ok_or("the name of this folder has characters that cannot be on the PATH")?;
    if dir.contains([':', '\n']) { return Err("a folder with ':' in its name cannot be on the PATH".into()); }
    let set = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = set("HOME").ok_or("HOME is not set, so the settings of the terminal cannot be found")?;
    let shell = std::env::var("SHELL").unwrap_or_default();
    let shell = shell.rsplit('/').next().unwrap();
    // Without a remove, nothing is written if the command already works.
    if !remove && std::env::var_os("PATH").iter().flat_map(std::env::split_paths).any(|p| p == Path::new(dir)) { return Ok(false); }

    let fish = set("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")).join("fish");
    // The file, and whether it is made when it is not there
    let files = [
        (home.join(".profile"), !matches!(shell, "zsh" | "fish")),
        (home.join(".bash_profile"), false),
        (home.join(".bash_login"), false),
        (home.join(".bashrc"), false),
        (set("ZDOTDIR").unwrap_or_else(|| home.clone()).join(".zshrc"), shell == "zsh"),
        (fish.join("config.fish"), shell == "fish"),
    ];
    let mut changed = false;
    for (file, make) in files {
        let bad = |e: std::io::Error| format!("cannot change {}: {e}", file.display());
        let old = match std::fs::read(&file) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => { if remove || !make { continue; } vec![] }
            Err(e) => return Err(bad(e)),
        };
        let own = |l: &&[u8]| l.trim_ascii_end().ends_with(MARK.as_bytes());
        let mut new: Vec<u8> = old.split_inclusive(|c| *c == b'\n').filter(|l| !own(l)).collect::<Vec<_>>().concat();
        if !remove {
            if new.last().is_some_and(|c| *c != b'\n') { new.push(b'\n'); }
            let line = if file.starts_with(&fish) { format!("set -gx PATH '{}' $PATH", dir.replace('\\', "\\\\").replace('\'', "\\'")) } else { format!("export PATH='{}':\"$PATH\"", dir.replace('\'', "'\\''")) };
            new.extend(format!("{line} {MARK}\n").bytes());
        }
        if new == old { continue; }
        std::fs::create_dir_all(file.parent().unwrap()).and_then(|_| std::fs::write(&file, new)).map_err(bad)?;
        changed = true;
    }
    Ok(changed)
}

// ---------------------------------------------------------------- a newer version

/// What the files of a release are called for this system
fn system() -> R<&'static str> {
    Ok(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows-x64",
        ("linux", "x86_64") => "linux-x64",
        ("linux", "aarch64") => "linux-arm64",
        ("macos", "aarch64") => "macos-arm64",
        _ => return Err(format!("there are no ready files for this system, build Kolay yourself: {}", SOURCE.trim_end_matches("/releases"))),
    })
}

/// The release page. Another one can be set for tests.
fn releases() -> String { std::env::var("KOLAY_RELEASES").ok().filter(|s| !s.is_empty()).unwrap_or(SOURCE.into()).trim_end_matches('/').to_string() }

/// Downloads a file of the release and compares it with the published checksum.
fn fetch(tag: &str, file: &str) -> R<Vec<u8>> {
    let get = |name: &str| match net::download(&format!("{}/download/{tag}/{name}", releases()), MAX) {
        Ok((200, d)) => Ok(d),
        Ok((s, _)) => Err(format!("cannot download {name}: the site answered with status {s}")),
        Err(e) => Err(format!("cannot download {name}: {e}")),
    };
    let sums = String::from_utf8(get("checksums.txt")?).map_err(|_| "checksums.txt cannot be read")?;
    let want = sums.lines().filter_map(|l| l.split_once(' ')).find(|l| l.1.trim_start_matches([' ', '*']) == file).ok_or_else(|| format!("{tag} has no {file}"))?.0.to_lowercase();
    println!("downloading {file}");
    let data = get(file)?;
    let got: String = ring::digest::digest(&ring::digest::SHA256, &data).as_ref().iter().map(|b| format!("{b:02x}")).collect();
    if got != want { return Err(format!("{file} is not what was published, so it was not used. Try again, the download may have been damaged")); }
    Ok(data)
}

pub fn upgrade() -> R<()> {
    let system = system()?;
    let page = net::last_address(&format!("{}/latest", releases())).map_err(|e| format!("cannot look for a new version: {e}"))?;
    let tag = page.rsplit('/').next().filter(|t| packs::newer(t, "v0.0.0")).ok_or("cannot find out the newest version")?;
    let (own, new) = (env!("CARGO_PKG_VERSION"), tag.trim_start_matches('v'));
    if !packs::newer(tag, own) { println!("kolay {own} is the newest version"); return Ok(()); }
    let exe = program()?;
    let dir = exe.parent().unwrap();
    // The installer also changes the version shown in the settings of Windows.
    if cfg!(windows) && dir.join("unins000.exe").is_file() {
        let data = fetch(tag, &format!("kolay-{system}-setup.exe"))?;
        let file = std::env::temp_dir().join(format!("kolay-{}-setup.exe", std::process::id()));
        std::fs::write(&file, data).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
        let run = std::process::Command::new(&file).args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]).arg(format!("/DIR={}", dir.display())).status();
        let _ = std::fs::remove_file(&file);
        let s = run.map_err(|e| format!("cannot start the installer: {e}"))?;
        if !s.success() { return Err(format!("the installer stopped with code {}, kolay {own} is still there", s.code().unwrap_or(-1))); }
    } else {
        let file = format!("kolay-{system}.{}", if cfg!(windows) { "zip" } else { "tar.gz" });
        let data = unpack(&fetch(tag, &file)?).map_err(|e| format!("cannot unpack {file}: {e}"))?;
        replace(&exe, &data)?;
    }
    println!("kolay {own} -> {new}\nwhat is new: https://kolaylang.com/changes");
    Ok(())
}

/// The program inside the file of a release
fn unpack(data: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut out = vec![];
    if cfg!(windows) {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(std::io::Error::other)?;
        for i in 0..z.len() {
            let f = z.by_index(i).map_err(std::io::Error::other)?;
            if f.name().is_ok_and(|n| n.ends_with("/kolay.exe")) { f.take(MAX).read_to_end(&mut out)?; return Ok(out); }
        }
    } else {
        for f in tar::Archive::new(flate2::read::GzDecoder::new(data)).entries()? {
            let f = f?;
            if f.header().entry_type().is_file() && f.path()?.ends_with("kolay") { f.take(MAX).read_to_end(&mut out)?; return Ok(out); }
        }
    }
    Err(std::io::Error::other("there is no kolay in it"))
}

/// Puts a new program in the place of this one, which is running. The new one has to start first.
fn replace(exe: &Path, data: &[u8]) -> R<()> {
    let side = |n: &str| exe.with_file_name(format!("kolay-{n}{}", std::env::consts::EXE_SUFFIX));
    let (new, old) = (side("new"), side("old"));
    let bad = |e: std::io::Error| format!("cannot write into {}: {e}", exe.parent().unwrap().display());
    let done = (|| {
        std::fs::write(&new, data).map_err(bad)?;
        #[cfg(unix)]
        std::fs::set_permissions(&new, std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(bad)?;
        let run = std::process::Command::new(&new).arg("--version").output();
        if !run.as_ref().is_ok_and(|o| o.status.success()) {
            let why = run.map_or_else(|e| e.to_string(), |o| String::from_utf8_lossy(&o.stderr).trim().to_string());
            return Err(format!("the new version does not run on this computer, nothing was changed: {why}"));
        }
        // Windows does not let a running program be overwritten, but it can get another name.
        if cfg!(windows) {
            let _ = std::fs::remove_file(&old);
            std::fs::rename(exe, &old).map_err(bad)?;
        }
        std::fs::rename(&new, exe).map_err(|e| { if cfg!(windows) { let _ = std::fs::rename(&old, exe); } bad(e) })
    })();
    if done.is_err() { let _ = std::fs::remove_file(&new); }
    done
}

// ---------------------------------------------------------------- removing

pub fn uninstall() -> R<()> {
    let exe = program()?;
    let dir = exe.parent().unwrap();
    let alone = || format!("this kolay was not put here by an installer. To remove it, run 'kolay setup --remove' and delete {}", exe.display());
    if cfg!(windows) {
        let tool = dir.join("unins000.exe");
        if !tool.is_file() { return Err(alone()); }
        // It asks before it does anything. This program has to end meanwhile, so that its file can be deleted.
        std::process::Command::new(&tool).spawn().map_err(|e| format!("cannot start {}: {e}", tool.display()))?;
        println!("answer the question in the window that opens");
        return Ok(());
    }
    if !dir.ends_with(".kolay/bin") { return Err(alone()); }
    change(dir, true)?;
    std::fs::remove_file(&exe).map_err(|e| format!("cannot delete {}: {e}", exe.display()))?;
    // Only if nothing else is in them
    let _ = std::fs::remove_dir(dir).and_then(|_| std::fs::remove_dir(dir.parent().unwrap()));
    println!("kolay was removed");
    if let Ok(p) = packs::store() && p.is_dir() { println!("downloaded packages are still in {}, you can delete that folder", p.display()); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::edited;

    #[test]
    fn the_windows_path() {
        let dir = r"C:\K";
        let other = |p: &str| p == r"D:\old";
        let add = |old: &str| edited(old, dir, false, other);
        let take = |old: &str| edited(old, dir, true, other);
        assert_eq!(add("").as_deref(), Some(r"C:\K"));
        assert_eq!(add(r"%A%\x;B;").as_deref(), Some(r"C:\K;%A%\x;B;"));
        assert_eq!(add(r"A;c:\k\;B"), None);
        // Another kolay came first.
        assert_eq!(add(r"D:\old;C:\K").as_deref(), Some(r"C:\K;D:\old"));
        assert_eq!(add(r"C:\K;D:\old"), None);
        assert_eq!(take(r"A;C:\K;B").as_deref(), Some("A;B"));
        assert_eq!(take(r"C:\K").as_deref(), Some(""));
        assert_eq!(take("A;B"), None);
    }
}
