//! `fs`, `path`: files, folders and paths.
use crate::native::native;
use crate::runtime::io_text;
use std::path::{Component, Path, PathBuf};

type R<T> = Result<T, String>;
fn fail(what: &'static str, path: &str) -> impl Fn(std::io::Error) -> String { move |e| format!("cannot {what} {path}: {}", io_text(&e)) }

fn read_text(path: &str) -> R<String> {
    let b = std::fs::read(path).map_err(fail("read", path))?;
    let s = String::from_utf8(b).map_err(|_| format!("cannot read {path}: the file is not UTF-8 text"))?;
    // The BOM mark added on Windows is not part of the text.
    Ok(match s.strip_prefix('\u{feff}') { Some(r) => r.to_string(), None => s })
}
/// On every system a path is shown with '/' if it was asked for with '/'.
fn inside(dir: &str, name: &str) -> String {
    if dir.is_empty() || dir == "." { return name.into(); }
    if dir.ends_with(std::path::is_separator) { return format!("{dir}{name}"); }
    format!("{dir}{}{name}", if dir.contains('/') || !dir.contains('\\') { '/' } else { '\\' })
}
fn names(dir: &str) -> R<Vec<(String, std::fs::FileType)>> {
    let err = fail("list", dir);
    let mut out = vec![];
    for e in std::fs::read_dir(if dir.is_empty() { "." } else { dir }).map_err(&err)? {
        let e = e.map_err(&err)?;
        out.push((e.file_name().to_string_lossy().into_owned(), e.file_type().map_err(&err)?));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}
/// Links to folders are not entered, a link that points above itself would never end.
fn walk(dir: &str, out: &mut Vec<String>) -> R<()> {
    for (n, t) in names(dir)? {
        let p = inside(dir, &n);
        if t.is_dir() { walk(&p, out)? } else { out.push(p) }
    }
    Ok(())
}
fn like(p: &[char], t: &[char]) -> bool {
    match p.first() {
        None => t.is_empty(),
        Some('*') => (0..=t.len()).any(|i| like(&p[1..], &t[i..])),
        Some('?') => !t.is_empty() && like(&p[1..], &t[1..]),
        Some(c) => t.first() == Some(c) && like(&p[1..], &t[1..]),
    }
}
fn glob(dir: &str, parts: &[&str], out: &mut Vec<String>) -> R<()> {
    let Some((first, rest)) = parts.split_first() else { return Ok(()) };
    let here = |out: &mut Vec<String>, p: String, is_dir: bool| if rest.is_empty() { out.push(p); Ok(()) } else if is_dir { glob(&p, rest, out) } else { Ok(()) };
    if *first == "**" {
        if rest.is_empty() { return walk(dir, out); }
        glob(dir, rest, out)?;
        for (n, t) in names(dir)? { if t.is_dir() { glob(&inside(dir, &n), parts, out)?; } }
        return Ok(());
    }
    if !first.contains(['*', '?']) {
        let p = inside(dir, first);
        let q = Path::new(&p);
        return if q.exists() { here(out, p.clone(), q.is_dir()) } else { Ok(()) };
    }
    let pat: Vec<char> = first.chars().collect();
    for (n, _) in names(dir)? {
        // As in a shell, hidden files are only found if the pattern starts with a dot.
        if n.starts_with('.') && !first.starts_with('.') || !like(&pat, &n.chars().collect::<Vec<_>>()) { continue; }
        let p = inside(dir, &n);
        let d = Path::new(&p).is_dir();
        here(out, p, d)?;
    }
    Ok(())
}
fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    if !from.is_dir() { return std::fs::copy(from, to).map(|_| ()); }
    // The list is read before the target is created, so that a folder copied into itself ends.
    let items = std::fs::read_dir(from)?.collect::<Result<Vec<_>, _>>()?;
    std::fs::create_dir_all(to)?;
    let me = to.canonicalize()?;
    for e in items { if e.path().canonicalize().ok().as_ref() != Some(&me) { copy(&e.path(), &to.join(e.file_name()))?; } }
    Ok(())
}
fn seconds(t: std::io::Result<std::time::SystemTime>) -> f64 { t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0.0, |d| d.as_secs_f64()) }
fn text(p: &Path) -> String { p.to_string_lossy().into_owned() }
fn part(p: Option<&std::ffi::OsStr>) -> String { p.map_or(String::new(), |p| p.to_string_lossy().into_owned()) }

fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => { out.pop(); }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => out.push(".."),
            },
            c => out.push(c),
        }
    }
    if out.as_os_str().is_empty() { ".".into() } else { out }
}

native! { table:
    fn fs_read(path: &str) -> R<String> { read_text(path) }
    fn fs_write(path: &str, t: &str) -> R<()> { std::fs::write(path, t).map_err(fail("write", path)) }
    fn fs_append(path: &str, t: &str) -> R<()> {
        let mut f = std::fs::OpenOptions::new().append(true).create(true).open(path).map_err(fail("write", path))?;
        std::io::Write::write_all(&mut f, t.as_bytes()).map_err(fail("write", path))
    }
    fn fs_read_bytes(path: &str) -> R<Vec<u8>> { std::fs::read(path).map_err(fail("read", path)) }
    fn fs_write_bytes(path: &str, data: &[u8]) -> R<()> { std::fs::write(path, data).map_err(fail("write", path)) }
    fn fs_exists(path: &str) -> bool { Path::new(path).exists() }
    fn fs_is_file(path: &str) -> bool { Path::new(path).is_file() }
    fn fs_is_dir(path: &str) -> bool { Path::new(path).is_dir() }
    fn fs_info(path: &str) -> R<(String, i64, bool, bool, f64, bool)> {
        let m = std::fs::metadata(path).map_err(fail("read", path))?;
        let link = std::fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink());
        Ok((path.to_string(), m.len() as i64, m.is_dir(), link, seconds(m.modified()), m.permissions().readonly()))
    }
    fn fs_list(path: &str) -> R<Vec<String>> { Ok(names(path)?.into_iter().map(|n| inside(path, &n.0)).collect()) }
    fn fs_walk(path: &str) -> R<Vec<String>> { let mut out = vec![]; walk(path, &mut out)?; Ok(out) }
    fn fs_glob(pattern: &str) -> R<Vec<String>> {
        let mut out = vec![];
        let p = if cfg!(windows) { pattern.replace('\\', "/") } else { pattern.to_string() };
        let parts: Vec<&str> = p.split('/').filter(|x| !x.is_empty() && *x != ".").collect();
        let (root, parts) = match parts.first() {
            Some(d) if cfg!(windows) && d.ends_with(':') => (format!("{d}/"), &parts[1..]),
            _ => (if p.starts_with('/') { "/".to_string() } else { String::new() }, &parts[..]),
        };
        glob(&root, parts, &mut out)?;
        out.sort();
        out.dedup();
        Ok(out)
    }
    fn fs_make_dir(path: &str) -> R<()> { std::fs::create_dir_all(path).map_err(fail("create the folder", path)) }
    fn fs_remove(path: &str) -> R<()> {
        let dir = std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir());
        if dir && std::fs::read_dir(path).is_ok_and(|mut d| d.next().is_some()) { return Err(format!("cannot delete {path}: the folder is not empty, use fs.remove_all")); }
        if dir { std::fs::remove_dir(path) } else { std::fs::remove_file(path) }.map_err(fail("delete", path))
    }
    fn fs_remove_all(path: &str) -> R<()> {
        // An empty path or the root of the disk is always a mistake.
        let full = std::path::absolute(path).map(|p| normalize(&p)).map_err(fail("delete", path))?;
        if path.trim().is_empty() || full.parent().is_none() { return Err(format!("cannot delete \"{path}\": this would delete the whole disk")); }
        if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) }.map_err(fail("delete", path))
    }
    fn fs_copy(from: &str, to: &str) -> R<()> { copy(Path::new(from), Path::new(to)).map_err(|e| format!("cannot copy {from} to {to}: {}", io_text(&e))) }
    fn fs_move(from: &str, to: &str) -> R<()> {
        let err = |e: std::io::Error| format!("cannot move {from} to {to}: {}", io_text(&e));
        match std::fs::rename(from, to) {
            // Another disk: copied first, and the original goes only after that succeeds.
            Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
                let p = Path::new(from);
                copy(p, Path::new(to)).map_err(err)?;
                if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) }.map_err(err)
            }
            r => r.map_err(err),
        }
    }
    fn fs_current_dir() -> R<String> { std::env::current_dir().map(|p| text(&p)).map_err(|e| format!("cannot find the current folder: {}", io_text(&e))) }
    fn fs_absolute(path: &str) -> R<String> { std::path::absolute(path).map(|p| text(&normalize(&p))).map_err(fail("find", path)) }
    fn fs_temp_dir() -> R<String> {
        // A web page has no such folder, and asking for it there ends the program.
        if cfg!(target_family = "wasm") { return Err("cannot create a temporary folder: a web page has no files".into()); }
        let base = std::env::temp_dir();
        for _ in 0..100 {
            let p = base.join(format!("kolay-{:016x}", crate::runtime::random()));
            #[cfg_attr(not(unix), allow(unused_mut))] let mut b = std::fs::DirBuilder::new();
            // Other users of the computer cannot look inside.
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
            match b.create(&p) {
                Ok(()) => return Ok(text(&p)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(fail("create a folder in", &text(&base))(e)),
            }
        }
        Err("cannot create a temporary folder".into())
    }

    fn path_join(parts: Vec<&str>) -> String { let mut p = PathBuf::new(); for x in parts { if !x.is_empty() { p.push(x); } } text(&p) }
    fn path_name(p: &str) -> String { part(Path::new(p).file_name()) }
    fn path_stem(p: &str) -> String { part(Path::new(p).file_stem()) }
    fn path_extension(p: &str) -> String { part(Path::new(p).extension()) }
    fn path_parent(p: &str) -> String { Path::new(p).parent().map_or(String::new(), text) }
    fn path_with_extension(p: &str, e: &str) -> String { text(&Path::new(p).with_extension(e.trim_start_matches('.'))) }
    fn path_parts(p: &str) -> Vec<String> { Path::new(p).components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect() }
    fn path_is_absolute(p: &str) -> bool { Path::new(p).is_absolute() }
    fn path_normalize(p: &str) -> String { text(&normalize(Path::new(p))) }
    fn path_relative(p: &str, from: &str) -> String {
        let (p, from) = (normalize(Path::new(p)), normalize(Path::new(from)));
        let list = |p: &Path| p.components().filter(|c| *c != Component::CurDir).map(|c| c.as_os_str().to_owned()).collect::<Vec<_>>();
        let (a, b) = (list(&p), list(&from));
        let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        let out: PathBuf = b[same..].iter().map(|_| "..".into()).chain(a[same..].iter().cloned()).collect();
        if out.as_os_str().is_empty() { ".".into() } else { text(&out) }
    }
}
