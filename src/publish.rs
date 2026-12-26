//! `kolay login` and `kolay publish`: giving a package to the package site.
//! A published version stays as it is forever, so everything that can be checked is checked before it is sent.
use crate::{lexer, net, packs};
use packs::{describe, site, Dep};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

type R<T> = Result<T, String>;

/// The largest package the site takes, packed and unpacked. `site/archive.kly` of the site has the same numbers.
const MAX_PACKED: usize = 8 << 20;
const MAX_SIZE: usize = 40 << 20;
const MAX_FILES: usize = 2000;

pub struct Package { name: String, version: String, files: Vec<(String, Vec<u8>)>, needs: Vec<&'static str> }

/// Reads the package of this folder and finds what would make it unusable for others.
pub fn prepare() -> R<(PathBuf, Package)> {
    let dir = packs::needed()?;
    let doc = packs::manifest(&dir)?;
    let get = |k: &str| doc.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let (name, version, about) = (get("name"), get("version"), get("about"));
    if !packs::is_site_name(&name) { return Err(format!("the name in kolay.toml is \"{name}\", but a package name has 2 to 40 small letters, digits or _ and starts with a letter")); }
    packs::check_name(&name)?;
    if !is_version(&version) { return Err("kolay.toml needs a version with three numbers: version = \"0.1.0\"".into()); }
    if about.is_empty() { return Err("kolay.toml needs one sentence that tells what the package does: about = \"...\"".into()); }
    for (n, d) in packs::deps(&doc, &dir)? {
        if let Dep::Folder(p) = d { return Err(format!("the package uses '{n}' from the folder {p}, which others do not have. Publish it first and add it with: kolay add {n}")); }
    }
    let files = collect(&dir)?;
    if !files.iter().any(|f| f.0 == "lib.kly") { return Err("a package needs a file named lib.kly, what is 'pub' in it can be used by others".into()); }
    let size: usize = files.iter().map(|f| f.1.len()).sum();
    if files.len() > MAX_FILES || size > MAX_SIZE { return Err(format!("the package is too large: {} files with {} MB, the most is {MAX_FILES} files with {} MB", files.len(), size >> 20, MAX_SIZE >> 20)); }
    let needs = packs::pack_needs(&dir);
    Ok((dir, Package { name, version, files, needs }))
}

/// Three numbers and perhaps `-beta.1`. Shorter than what git tags may be, because it is part of an address.
fn is_version(v: &str) -> bool {
    v.len() <= 40 && !v.starts_with('v') && packs::version(v).is_some() && !v.ends_with(['-', '.']) && v.bytes().all(|c| c.is_ascii_alphanumeric() || b"-.".contains(&c))
        // 01 and 1 would be the same number with two names.
        && v.split('-').next().unwrap().split('.').all(|n| n.len() < 10 && (n == "0" || !n.starts_with('0')))
}

/// The files of the package. In a git repository, what git ignores stays at home. Hidden files, such as `.env`, always do.
fn collect(dir: &Path) -> R<Vec<(String, Vec<u8>)>> {
    fn walk(dir: &Path, base: &str, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = format!("{base}{}", e.file_name().to_string_lossy());
            if e.file_name().to_string_lossy().starts_with('.') || out.len() > MAX_FILES { continue; }
            match e.file_type() {
                Ok(t) if t.is_dir() => walk(&e.path(), &format!("{name}/"), out),
                Ok(t) if t.is_file() => out.push(name),
                _ => {}
            }
        }
    }
    let git = std::process::Command::new("git").arg("-C").arg(dir).args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"]).output();
    let mut names: Vec<String> = match git {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).split('\0').filter(|n| !n.is_empty()).map(|n| n.to_string()).collect(),
        _ => { let mut v = vec![]; walk(dir, "", &mut v); v }
    };
    // The lock file only counts in the project that is run.
    names.retain(|n| n != "kolay.lock" && !n.split('/').any(|p| p.starts_with('.')) && std::fs::symlink_metadata(dir.join(n)).is_ok_and(|m| m.is_file()));
    names.sort();
    names.dedup();
    names.into_iter().map(|n| {
        if n.contains(['\\', ':']) || n.chars().any(|c| c.is_control()) || n.len() > 200 || n.split('/').any(|p| p.ends_with(['.', ' '])) { return Err(format!("the file name '{n}' does not work on every system, rename it")); }
        let data = std::fs::read(dir.join(&n)).map_err(|e| format!("cannot read {n}: {e}"))?;
        Ok((n, data))
    }).collect()
}

fn pack(p: &Package) -> std::io::Result<Vec<u8>> {
    let mut t = tar::Builder::new(flate2::write::GzEncoder::new(vec![], flate2::Compression::best()));
    for (name, data) in &p.files {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        t.append_data(&mut h, format!("{}-{}/{name}", p.name, p.version), &data[..])?;
    }
    t.into_inner()?.finish()
}

/// Shows what will be public, asks, and sends it.
pub fn send(p: Package, yes: bool) -> R<()> {
    let key = key()?;
    let data = pack(&p).map_err(|e| format!("cannot pack the files: {e}"))?;
    if data.len() > MAX_PACKED { return Err(format!("the package is too large: {} MB packed, the most is {} MB", data.len() >> 20, MAX_PACKED >> 20)); }
    println!("{} {}, {} KB packed. Everybody will see these files:", p.name, p.version, data.len().div_ceil(1024));
    for (n, _) in &p.files { println!("  {n}"); }
    for n in &p.needs { println!("it will ask for the permission {n}: {}", describe(n)); }
    if !yes {
        if !std::io::stdin().is_terminal() { return Err("nothing was published. To publish without a question: kolay publish --yes".into()); }
        print!("A published version can never be changed or used again. Publish it on {}? (y/n) ", site());
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        if !["y", "yes"].contains(&line.trim().to_lowercase().as_str()) { return Err("nothing was published".into()); }
    }
    let (status, body) = net::with_key(&format!("{}/api/packages?needs={}", site(), p.needs.join(",")), &key, Some(&data)).map_err(|e| format!("cannot reach {}: {e}", site()))?;
    let v = answer(status, &body)?;
    // The site works the hash out on its own. If it is another one, something is wrong on the way or there.
    if v["hash"].as_str() != Some(&packs::sha256(&p.files)) { return Err(format!("{} has the package, but with a different content than it was sent. Tell the people of the site", site())); }
    println!("published {} {}\n  {}/packages/{}\n  kolay add {}", p.name, p.version, site(), p.name, p.name);
    Ok(())
}

pub fn answer(status: u16, body: &[u8]) -> R<serde_json::Value> {
    let v: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    if status == 200 || status == 201 { return Ok(v); }
    // What the site says is only shown as plain text, control characters could change the terminal.
    let said: String = v["detail"].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(500).collect();
    Err(if said.is_empty() { format!("{} answered with status {status}", site()) } else { said })
}

// ---------------------------------------------------------------- the key

/// Not next to the packages: that folder is a cache which people delete or share.
fn key_file() -> R<PathBuf> {
    let set = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) { set("APPDATA") } else { set("XDG_CONFIG_HOME").or_else(|| set("HOME").map(|h| h.join(".config"))) };
    Ok(base.ok_or("no folder found to remember the key, set it with KOLAY_KEY")?.join("kolay").join("keys.toml"))
}

fn keys(path: &Path) -> toml_edit::DocumentMut { std::fs::read_to_string(path).ok().and_then(|t| t.parse().ok()).unwrap_or_default() }

/// A key only travels encrypted, except to this computer.
fn safe_site() -> R<()> {
    let s = site();
    let host = s.strip_prefix("http://").map(|h| h.split(['/', ':']).next().unwrap_or(""));
    if s.starts_with("https://") || matches!(host, Some("localhost" | "127.0.0.1")) { return Ok(()); }
    Err(format!("{s} is not encrypted, so your key is not sent there. The address has to start with https://"))
}

fn key() -> R<String> {
    safe_site()?;
    if let Ok(k) = std::env::var("KOLAY_KEY") && !k.trim().is_empty() { return check_key(&k); }
    keys(&key_file()?).get(&site()).and_then(|v| v.as_str()).map(|s| s.to_string()).ok_or_else(|| format!("you are not signed in at {}. To do it: kolay login", site()))
}

fn check_key(k: &str) -> R<String> {
    let k = k.trim();
    if k.len() < 20 || !k.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)) { return Err("this is not a key of the package site, it starts with kolay_".into()); }
    Ok(k.into())
}

pub fn login() -> R<()> {
    safe_site()?;
    let typed = if std::io::stdin().is_terminal() { rpassword::prompt_password(format!("Your key for {}: ", site())).map_err(|e| format!("cannot read the key: {e}"))? }
        else { let mut s = String::new(); std::io::stdin().read_line(&mut s).map_err(|e| format!("cannot read the key: {e}"))?; s };
    let key = check_key(&typed)?;
    let (status, body) = net::with_key(&format!("{}/api/me", site()), &key, None).map_err(|e| format!("cannot reach {}: {e}", site()))?;
    let me = answer(status, &body)?["name"].as_str().filter(|n| lexer::lex(n, 0, n.len()).is_ok()).ok_or("the answer of the site could not be understood")?.to_string();
    let path = key_file()?;
    let mut doc = keys(&path);
    doc.insert(&site(), toml_edit::value(&key));
    keep(&path, &doc.to_string()).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    println!("signed in as {me}. To publish the package in a folder: kolay publish");
    Ok(())
}

/// Only the owner may read the file. On Windows the folder already belongs to the user alone.
fn keep(path: &Path, text: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension("new");
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    { use std::os::unix::fs::OpenOptionsExt; o.mode(0o600); }
    o.open(&tmp)?.write_all(text.as_bytes())?;
    std::fs::rename(&tmp, path)
}
