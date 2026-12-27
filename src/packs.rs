//! Packages. A package has a `lib.kly` at its root and comes from a local folder (`./color`), from somebody's
//! GitHub repo (`alice/color`) or has a short name (`color`). Short names are looked up among the packages of
//! Kolay's own GitHub account first, then in the list of the package site. The site has no code, it only says
//! which repo a name stands for and which commits were approved.
//! What is wanted is in `kolay.toml`, the exact versions and content hashes are in `kolay.lock`.
//! Installing a package only downloads files, none of its code runs meanwhile.
use crate::diag::Span;
use crate::lexer::{self, StrTok, Tok, Token};
use crate::{lower, net};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use toml_edit::{value, DocumentMut, Item, Table};

type R<T> = Result<T, String>;

/// The folder of a project or package, and the packages its `import` names refer to
/// `repo` is filled for downloaded packages, `allow` is the permissions the project gave it.
pub struct Pack { pub label: Option<String>, repo: Option<String>, pub allow: Vec<String>, pub root: PathBuf, pub deps: HashMap<String, usize> }
impl Pack {
    fn is(&self, repo: &str) -> bool { self.repo.as_ref().is_some_and(|r| r.eq_ignore_ascii_case(repo)) }
    fn own(root: &Path) -> Pack { Pack { label: None, repo: None, allow: vec![], root: root.to_path_buf(), deps: HashMap::new() } }

    /// The first place that uses something powerful without permission. The project's own files and
    /// local folders are unlimited, downloaded packages can only use the permissions given to them.
    pub fn denied(&self, toks: &[Token]) -> Option<(Span, String)> {
        let repo = self.repo.as_ref()?;
        let (p, span) = needs(toks).into_iter().find(|(p, _)| !self.allow.iter().any(|a| a == p))?;
        Some((span, format!("package {repo} wants to {}, but it has no permission. If you trust it: kolay allow {repo} {p}", describe(p))))
    }

    /// The built-in modules the package cannot use
    pub fn locked(&self) -> Vec<&'static str> {
        if self.repo.is_none() { return vec![]; }
        crate::lower::STD.iter().map(|s| s.0).chain(["cli"]).filter(|m| needed_by(m).iter().any(|p| !self.allow.iter().any(|a| a == p))).collect()
    }

    /// A package without permission cannot get the same thing done through another package that has it.
    pub fn borrowed(&self, to: &Pack) -> Option<String> {
        let repo = self.repo.as_ref()?;
        let p = to.allow.iter().find(|p| !self.allow.contains(p))?;
        Some(format!("package {repo} wants to {1} through package {0}, but it has no permission. If you trust it: kolay allow {repo} {p}", to.repo.as_ref()?, describe(p)))
    }
}

// ---------------------------------------------------------------- permissions

/// What a package cannot do without permission
const POWERS: &[(&str, &str)] = &[
    ("files", "read and write files on this computer"),
    ("net", "connect to the internet and the network"),
    ("process", "run other programs (they can do anything on this computer)"),
    ("env", "read the program's arguments and environment settings"),
    ("c", "run C code (cannot be checked, it can do anything on this computer)"),
];
fn describe(p: &str) -> &'static str { POWERS.iter().find(|x| x.0 == p).map_or("do something unknown", |x| x.1) }

/// The permissions a library needs. Those that only work on values need none.
fn needed_by(module: &str) -> &'static [&'static str] {
    match module {
        "fs" | "sqlite" | "zip" => &["files"],
        "http" | "net" | "ws" => &["net"],
        "process" => &["process"],
        "env" | "cli" => &["env"],
        "browser" => &["process", "net", "files"],
        // Files can be added to a mail.
        "mail" => &["net", "files"],
        _ => &[],
    }
}

/// The permissions the code wants and where each first appears. It looks at tokens: writing these
/// names is the only way to reach these powers. The call itself is checked again in `lower.rs`.
/// A variable named `fs` needs permission too, so if it is wrong it asks too much, never too little.
/// The same rule is used while installing and compiling.
fn needs(toks: &[Token]) -> Vec<(&'static str, Span)> {
    let mut out: Vec<(&'static str, Span)> = vec![];
    let mut put = |p, s| if !out.iter().any(|x| x.0 == p) { out.push((p, s)) };
    for (i, t) in toks.iter().enumerate() {
        match &t.tok {
            Tok::Key("extern" | "unsafe") => put("c", t.span),
            Tok::Name(n) if lexer::before_dot(toks, i) => match n.as_str() {
                n => {
                    for p in needed_by(n) { put(p, t.span); }
                    // These also touch files.
                    if n == "http" && matches!(toks.get(i + 2).map(|t| &t.tok), Some(Tok::Name(f)) if f == "download" || f == "files") { put("files", t.span); }
                    if n == "hash" && matches!(toks.get(i + 2).map(|t| &t.tok), Some(Tok::Name(f)) if f == "file") { put("files", t.span); }
                    if n == "log" && matches!(toks.get(i + 2).map(|t| &t.tok), Some(Tok::Name(f)) if f == "file") { put("files", t.span); }
                }
            },
            // The {...} inside a text is code too.
            Tok::Str(ps) => for p in ps { if let StrTok::Expr(t) = p { for (p, s) in needs(t) { put(p, s); } } },
            _ => {}
        }
    }
    out
}

const EXTRA: &[&str] = &["tests", "test", "examples", "bench"];

/// The permissions wanted by all files in the package. Example and test folders do not count
/// unless the package itself imports them.
fn pack_needs(dir: &Path) -> Vec<&'static str> {
    fn walk(dir: &Path, depth: usize, all: bool, out: &mut Vec<&'static str>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let (p, name) = (e.path(), e.file_name());
            match e.file_type() {
                // Links are not followed, a folder pointing to itself would go on forever.
                Ok(t) if t.is_dir() => if depth < 16 && (all || !EXTRA.iter().any(|n| name == *n)) { walk(&p, depth + 1, all, out) },
                Ok(t) if t.is_file() && p.extension().is_some_and(|x| x == "kly") => {
                    let Ok(text) = crate::read(&p) else { continue };
                    if let Ok(t) = lexer::lex(&text, 0, text.len()) {
                        for (p, _) in needs(&t) { if !out.contains(&p) { out.push(p); } }
                        // If the package imports something from these folders, they count too.
                        let used = t.split(|t| t.nl).any(|l| l.first().is_some_and(|t| t.tok == Tok::Key("import")) && l.iter().any(|t| matches!(&t.tok, Tok::Name(n) if EXTRA.contains(&&**n))));
                        if used && !out.contains(&"") { out.push(""); }
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = vec![];
    walk(dir, 0, false, &mut out);
    if out.contains(&"") { walk(dir, 0, true, &mut out); }
    out.retain(|p| !p.is_empty());
    out.sort_by_key(|p| POWERS.iter().position(|x| x.0 == *p));
    out
}

impl Graph {
    /// For each package, its own wants and those that come from the packages it uses
    fn wants(&self) -> Vec<Vec<String>> {
        let mut all: Vec<Vec<String>> = self.packs.iter().map(|p| {
            let mut v = p.allow.clone();
            if p.repo.is_some() { v.extend(pack_needs(&p.root).iter().map(|s| s.to_string())); }
            v
        }).collect();
        loop {
            let mut grew = false;
            for (i, p) in self.packs.iter().enumerate().filter(|x| x.1.repo.is_some()) {
                // Permissions are given to the repo, so another version of the same repo gets them too.
                let twins = self.packs.iter().enumerate().filter(|(_, q)| q.is(p.repo.as_ref().unwrap())).map(|x| x.0);
                for j in p.deps.values().copied().chain(twins).collect::<Vec<_>>() {
                    for w in all[j].clone() { if !all[i].contains(&w) { all[i].push(w); grew = true; } }
                }
            }
            if !grew { return all; }
        }
    }
}

fn powers(list: &str) -> R<Vec<String>> {
    list.split(',').map(|p| p.trim()).filter(|p| !p.is_empty()).map(|p| if POWERS.iter().any(|x| x.0 == p) { Ok(p.to_string()) } else {
        Err(format!("there is no permission '{p}', the possible ones are: {}", POWERS.iter().map(|x| x.0).collect::<Vec<_>>().join(", ")))
    }).collect()
}

/// Permissions are read only from the `kolay.toml` of the project being compiled. The `[allow]`
/// section in the packages' own files is ignored.
fn allowed(doc: &DocumentMut, dir: &Path) -> R<Vec<(String, Vec<String>)>> {
    let bad = |e: String| format!("{}: in [allow], {e}", dir.join(MANIFEST).display());
    let Some(t) = doc.get("allow") else { return Ok(vec![]) };
    let t = t.as_table_like().ok_or_else(|| bad("syntax error".into()))?;
    t.iter().map(|(repo, v)| {
        let list = v.as_array().and_then(|a| a.iter().map(|x| x.as_str()).collect::<Option<Vec<_>>>()).ok_or_else(|| bad(format!("'{repo}' needs a list such as [\"net\"]")))?;
        Ok((repo.to_lowercase(), powers(&list.join(",")).map_err(bad)?))
    }).collect()
}

/// The packages seen by the project being compiled. The first one is the project itself.
pub struct Graph { pub packs: Vec<Pack> }
impl Graph {
    pub fn alone(root: &Path) -> Graph { Graph { packs: vec![Pack::own(root)] } }
}

#[derive(Clone, PartialEq)]
enum Dep { Folder(String), Repo { repo: String, version: String } }

/// `git` is the repo a listed name stands for, empty for all others.
#[derive(Clone, PartialEq)]
struct Locked { repo: String, git: String, version: String, commit: String, hash: String }

impl Locked {
    fn folder(&self) -> R<PathBuf> { Ok(store()?.join(if self.git.is_empty() { &self.repo } else { &self.git }.to_lowercase()).join(&self.commit)) }
}

const MANIFEST: &str = "kolay.toml";
const LOCK: &str = "kolay.lock";
/// The largest compressed and unpacked size of a package, and the largest number of files
const MAX_DOWNLOAD: u64 = 50 << 20;
const MAX_SIZE: u64 = 200 << 20;
const MAX_FILES: usize = 20_000;

// ---------------------------------------------------------------- kolay.toml and kolay.lock

/// The folder of the first `kolay.toml` found going up from `start`
pub fn project(start: &Path) -> Option<PathBuf> {
    // If only a file name was given, its folder is empty.
    let full = std::path::absolute(if start.as_os_str().is_empty() { Path::new(".") } else { start }).ok()?;
    full.ancestors().find(|d| d.join(MANIFEST).is_file()).map(|d| d.to_path_buf())
}

fn manifest(dir: &Path) -> R<DocumentMut> {
    let path = dir.join(MANIFEST);
    if !path.is_file() { return Ok(DocumentMut::new()); }
    parse_toml(&crate::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?, &path)
}
fn parse_toml(text: &str, path: &Path) -> R<DocumentMut> {
    text.parse().map_err(|e: toml_edit::TomlError| {
        let line = e.span().map_or(1, |s| text[..s.start.min(text.len())].matches('\n').count() + 1);
        format!("{}:{line}: syntax error", path.display())
    })
}

fn deps(doc: &DocumentMut, dir: &Path) -> R<Vec<(String, Dep)>> {
    let Some(t) = doc.get("packages") else { return Ok(vec![]) };
    let at = dir.join(MANIFEST);
    let t = t.as_table_like().ok_or_else(|| format!("{}: [packages] must be a section", at.display()))?;
    let mut out = vec![];
    for (name, v) in t.iter() {
        let bad = |e: String| format!("{}: '{name}': {e}", at.display());
        let s = v.as_str().ok_or_else(|| bad("write \"name@version\" or \"owner/repo@version\"".into()))?;
        check_name(name).map_err(bad)?;
        let d = parse_dep(s).map_err(bad)?;
        if matches!(&d, Dep::Repo { version, .. } if version.is_empty()) { return Err(bad(format!("no version given; to find it and fill it in: kolay add {s}"))); }
        out.push((name.to_string(), d));
    }
    Ok(out)
}

fn parse_dep(s: &str) -> R<Dep> {
    if s.starts_with('.') || s.contains('\\') || Path::new(s).is_absolute() { return Ok(Dep::Folder(s.replace('\\', "/"))); }
    let s = s.strip_prefix("https://github.com/").or(s.strip_prefix("github.com/")).unwrap_or(s);
    let s = s.strip_prefix("https://kolaylang.com/packages/").or(s.strip_prefix("kolaylang.com/packages/")).unwrap_or(s);
    let (repo, version) = s.split_once('@').unwrap_or((s, ""));
    let repo = repo.trim_end_matches('/');
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    if !is_site_name(repo) && !is_repo(repo) {
        return Err(format!("cannot understand \"{s}\", write a name such as \"color\", \"owner/repo\" for the package of somebody on GitHub, or \"./folder\""));
    }
    if !version.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.+/".contains(&c)) { return Err(format!("\"{version}\" is not a valid version name")); }
    Ok(Dep::Repo { repo: repo.into(), version: version.into() })
}

/// `owner/repo`
fn is_repo(s: &str) -> bool { s.split('/').count() == 2 && s.split('/').all(|p| !p.is_empty() && !p.starts_with('.') && p.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))) }

/// Short names are one word and names on GitHub have a `/`, so the two can never be mixed up.
/// Only small letters, digits and `_`: it can be used in a program as it is, and no two names differ only in case.
fn is_site_name(n: &str) -> bool { (2..=40).contains(&n.len()) && n.as_bytes()[0].is_ascii_lowercase() && n.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_') }

/// The address of the package site. Another one can be set for tests or for a site of your own.
fn site() -> String { std::env::var("KOLAY_SITE").ok().filter(|s| !s.is_empty()).unwrap_or("https://kolaylang.com".into()).trim_end_matches('/').to_string() }

fn github() -> Option<String> { std::env::var("KOLAY_GITHUB").ok() }

/// The package in messages
fn from(repo: &str) -> String { if repo.contains('/') { format!("github.com/{repo}") } else { format!("package '{repo}'") } }

/// It must be usable as a name in a program and must not clash with built-in modules.
fn check_name(n: &str) -> R<()> {
    let one = lexer::lex(n, 0, n.len()).is_ok_and(|t| matches!(&t[..], [a, ..] if matches!(&a.tok, Tok::Name(x) if x == n)));
    if !one { return Err(format!("'{n}' cannot be a package name, it must be a single word that starts with a letter")); }
    if lower::is_std(n) { return Err(format!("'{n}' is a built-in module of the language, give the package another name")); }
    Ok(())
}

fn read_lock(dir: &Path) -> R<Vec<Locked>> {
    let path = dir.join(LOCK);
    if !path.is_file() { return Ok(vec![]); }
    let doc = parse_toml(&crate::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?, &path)?;
    let mut out = vec![];
    for t in doc.get("package").and_then(|p| p.as_array_of_tables()).into_iter().flatten() {
        let get = |k: &str| t.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let l = Locked { repo: get("source"), git: get("repo"), version: get("version"), commit: get("commit"), hash: get("hash") };
        // This file may come from someone else, and what is in it becomes part of a folder path.
        if !is_commit(&l.commit) || !(l.git.is_empty() || is_repo(&l.git)) || !matches!(parse_dep(&l.repo), Ok(Dep::Repo { repo, .. }) if repo == l.repo) { return Err(format!("{} is damaged; delete it and it will be created again", path.display())); }
        // Before there was a list, some names led straight to GitHub. The list is asked for them again.
        if l.git.is_empty() && !l.repo.contains('/') { continue; }
        out.push(l);
    }
    Ok(out)
}

fn write_lock(dir: &Path, locks: &[Locked]) -> R<()> {
    let path = dir.join(LOCK);
    if locks.is_empty() { let _ = std::fs::remove_file(path); return Ok(()); }
    let mut s = String::from("# This file is written by 'kolay'. Keep it with the project and do not edit it.\n");
    for l in locks {
        let git = if l.git.is_empty() { String::new() } else { format!("repo = \"{}\"\n", l.git) };
        s.push_str(&format!("\n[[package]]\nsource = \"{}\"\n{git}version = \"{}\"\ncommit = \"{}\"\nhash = \"{}\"\n", l.repo, l.version, l.commit, l.hash));
    }
    save(&path, &s)
}

/// Writes without leaving a half-written file.
fn save(path: &Path, text: &str) -> R<()> {
    let tmp = path.with_extension("new");
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| { let _ = std::fs::remove_file(&tmp); format!("cannot write {}: {e}", path.display()) })
}

fn is_commit(s: &str) -> bool { matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) }

// ---------------------------------------------------------------- versions

/// `v1.2.3` or `1.2.3`. Pre-releases (`v2.0.0-beta`) are lower than the release with the same number.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Version([u64; 3], bool, String);

fn version(s: &str) -> Option<Version> {
    let s = s.strip_prefix('v').unwrap_or(s);
    let s = s.split('+').next()?;
    let (n, pre) = s.split_once('-').map_or((s, ""), |(a, b)| (a, b));
    let mut parts = n.split('.');
    let mut out = [0; 3];
    for o in &mut out { *o = parts.next()?.parse().ok()?; }
    if parts.next().is_some() { return None; }
    // Digits are padded with zeros so that they compare as numbers: beta.9 < beta.10
    let pre: Vec<String> = pre.split('.').map(|p| if p.bytes().all(|c| c.is_ascii_digit()) { format!("{p:0>20}") } else { p.into() }).collect();
    Some(Version(out, s.len() == n.len(), if s.len() == n.len() { String::new() } else { pre.join(".") }))
}

/// The shared name of versions that can replace each other. Different major versions can live side by side.
fn line(v: &str) -> String {
    match version(v) { Some(Version([0, b, _], ..)) => format!("0.{b}"), Some(Version([a, ..], ..)) => a.to_string(), None => v.to_string() }
}

/// What versions there are. The other fields are only filled for a name in the list of the site.
#[derive(Default)]
struct Refs {
    tags: Vec<(String, String)>,
    heads: Vec<(String, String)>,
    head: Option<String>,
    /// Versions that were taken back or blocked. Who already uses one keeps it, nobody gets it as the newest.
    old: Vec<String>,
    /// Why a version was blocked. It is not downloaded any more.
    blocked: HashMap<String, String>,
    repo: String,
    hashes: HashMap<String, String>,
}

/// The approved versions of a name. `None` if the list does not have the name.
fn listed(name: &str) -> R<Option<Refs>> {
    let at = from(name);
    let (status, body) = net::download(&format!("{}/api/packages/{name}", site()), MAX_DOWNLOAD).map_err(|e| format!("{} could not be asked for {at}: {e}", site()))?;
    if status == 404 { return Ok(None); }
    if status != 200 { return Err(format!("{at}: the site answered with status {status}")); }
    let odd = || format!("{at}: the response could not be understood");
    let index: serde_json::Value = serde_json::from_slice(&body).map_err(|_| odd())?;
    // All of these become part of a folder path or an address.
    let mut out = Refs { repo: index["repo"].as_str().filter(|r| is_repo(r)).ok_or_else(odd)?.into(), ..Refs::default() };
    for e in index["versions"].as_array().ok_or_else(odd)? {
        let get = |k: &str| e[k].as_str().unwrap_or("").to_string();
        let (v, commit) = (get("version"), get("commit"));
        if version(&v).is_none() || !v.bytes().all(|c| c.is_ascii_alphanumeric() || b"-.".contains(&c)) || !is_commit(&commit) || !get("hash").starts_with("sha256:") { return Err(odd()); }
        // It is shown in the terminal, control characters could change it.
        if let Some(why) = e["blocked"].as_str() { out.blocked.insert(v.clone(), why.chars().filter(|c| !c.is_control()).take(500).collect()); }
        if e["withdrawn"] == true || e["blocked"].is_string() { out.old.push(v.clone()); }
        out.hashes.insert(v.clone(), get("hash"));
        out.tags.push((v, commit));
    }
    Ok(Some(out))
}

/// The tags and branches of the repo. This is git's own protocol, no GitHub account is needed.
fn refs(repo: &str) -> R<Refs> {
    let base = github().unwrap_or("https://github.com".into());
    let at = from(repo);
    let (status, body) = net::download(&format!("{base}/{repo}.git/info/refs?service=git-upload-pack"), MAX_DOWNLOAD).map_err(|e| format!("{at}: {e}"))?;
    if matches!(status, 401 | 403 | 404) { return Err(format!("{at} was not found. Check the name; private repositories are not supported yet")); }
    if status != 200 { return Err(format!("{at}: the site answered with status {status}")); }
    parse_refs(&body).ok_or_else(|| format!("{at}: the response could not be understood"))
}

fn parse_refs(mut b: &[u8]) -> Option<Refs> {
    let mut out = Refs::default();
    while !b.is_empty() {
        let n = usize::from_str_radix(std::str::from_utf8(b.get(..4)?).ok()?, 16).ok()?;
        if n == 0 { b = &b[4..]; continue; }
        let l = b.get(4..n)?;
        b = &b[n..];
        let l = String::from_utf8_lossy(l);
        let l = l.split('\0').next()?.trim_end();
        if l.starts_with('#') { continue; }
        let Some((commit, name)) = l.split_once(' ') else { continue };
        if !is_commit(commit) { continue; }
        let commit = commit.to_string();
        if name == "HEAD" { out.head = Some(commit); }
        else if let Some(h) = name.strip_prefix("refs/heads/") { out.heads.push((h.into(), commit)); }
        else if let Some(t) = name.strip_prefix("refs/tags/") {
            // `^{}` gives the commit an annotated tag points to.
            match t.strip_suffix("^{}") {
                Some(t) => if let Some(x) = out.tags.iter_mut().find(|x| x.0 == t) { x.1 = commit },
                None => out.tags.push((t.into(), commit)),
            }
        }
    }
    Some(out)
}

impl Refs {
    /// The newest release. Pre-releases are chosen only if there is nothing else.
    fn newest(&self, only: Option<&str>) -> Option<String> {
        let good = self.tags.iter().filter(|t| !self.old.contains(&t.0)).filter_map(|t| Some((version(&t.0)?, &t.0))).filter(|t| only.is_none_or(|l| line(t.1) == l));
        good.max_by_key(|t| (t.0.1, t.0.clone())).map(|t| t.1.clone())
    }
    /// The version as written: a tag, a tag with its `v` forgotten, or a branch. Branches move, so they are turned into a commit number.
    fn exact(&self, v: &str) -> Option<String> {
        let tag = |n: &str| self.tags.iter().find(|t| t.0 == n).map(|t| t.0.clone());
        tag(v).or_else(|| tag(&format!("v{v}"))).or_else(|| tag(v.strip_prefix('v')?)).or_else(|| self.heads.iter().find(|h| h.0 == v).map(|h| h.1.clone())).or_else(|| is_commit(v).then(|| v.into()))
    }
}

// ---------------------------------------------------------------- downloading

/// One folder for all projects, as an installed package never changes: `owner/repo/commit`, with the hash of the content
/// beside it. A project itself only holds `kolay.toml` and `kolay.lock`.
pub fn store() -> R<PathBuf> {
    let set = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(p) = set("KOLAY_PACKAGES") { return Ok(p); }
    let base = if cfg!(windows) { set("LOCALAPPDATA") } else { set("XDG_CACHE_HOME").or_else(|| set("HOME").map(|h| h.join(".cache"))) };
    Ok(base.ok_or("no folder found to store packages, set one with KOLAY_PACKAGES")?.join("kolay").join("packages"))
}

fn sha256(parts: &[(String, Vec<u8>)]) -> String {
    let mut c = ring::digest::Context::new(&ring::digest::SHA256);
    // The sizes are hashed too, so that the end of one file cannot be mixed with the start of the next.
    for (name, data) in parts {
        for x in [name.as_bytes(), data] { c.update(&(x.len() as u64).to_le_bytes()); c.update(x); }
    }
    format!("sha256:{}", c.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// Reads the compressed repo. Paths that lead outside are refused, links are skipped.
fn unpack(data: &[u8]) -> R<Vec<(String, Vec<u8>)>> {
    let bad = |e: std::io::Error| format!("cannot unpack the download: {e}");
    let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(data).take(MAX_SIZE));
    let (mut out, mut size): (Vec<(String, Vec<u8>)>, u64) = (vec![], 0);
    for e in ar.entries().map_err(bad)? {
        let mut e = e.map_err(bad)?;
        if !e.header().entry_type().is_file() { continue; }
        let path = e.path().map_err(bad)?.into_owned();
        let wrong = || format!("the package contains an invalid file path: {}", path.display());
        // The first folder is the "repo-number" name added by GitHub.
        let mut parts = vec![];
        for c in path.components().skip(1) {
            let Component::Normal(c) = c else { return Err(wrong()) };
            let c = c.to_str().ok_or_else(wrong)?;
            if c.contains(['\\', ':', '\0']) || c.ends_with(['.', ' ']) { return Err(wrong()); }
            parts.push(c);
        }
        if parts.is_empty() { continue; }
        size += e.size();
        if size > MAX_SIZE || out.len() >= MAX_FILES { return Err("the package is too large".into()); }
        let mut data = vec![];
        e.read_to_end(&mut data).map_err(bad)?;
        out.push((parts.join("/"), data));
    }
    out.sort();
    Ok(out)
}

struct Fetcher { locks: Vec<Locked>, online: bool, seen: HashMap<String, Refs> }

impl Fetcher {
    fn new(locks: Vec<Locked>, online: bool) -> Fetcher { Fetcher { locks, online, seen: HashMap::new() } }

    /// A name with a `/` is a repo on GitHub, every other name is in the list of the site.
    fn refs(&mut self, repo: &str) -> R<&Refs> {
        if !self.seen.contains_key(repo) {
            let used = self.locks.iter().any(|l| l.repo == repo);
            // A package that left the list goes on for those who use it.
            let r = if repo.contains('/') { refs(repo)? } else { listed(repo)?.or_else(|| used.then(Refs::default)).ok_or_else(|| format!("there is no approved package named '{repo}'. To use a repo from GitHub that is not in the list, write owner/repo"))? };
            self.seen.insert(repo.into(), r);
        }
        Ok(&self.seen[repo])
    }

    /// Downloads the package if needed and returns its folder.
    fn get(&mut self, repo: &str, version: &str) -> R<(Locked, PathBuf)> {
        let missing = || format!("package {repo} is not downloaded, run 'kolay install'");
        let blocked = |why: &str| format!("{repo} {version} is harmful and was blocked, so it was not downloaded: {why}");
        let known = self.locks.iter().find(|l| l.repo.eq_ignore_ascii_case(repo) && l.version == version).cloned();
        let locked = known.is_some();
        let mut l = match known {
            Some(l) => l,
            None if is_commit(version) && repo.contains('/') => Locked { repo: repo.into(), git: String::new(), version: version.into(), commit: version.into(), hash: String::new() },
            None if !self.online => return Err(missing()),
            None => {
                let r = self.refs(repo)?;
                let v = r.exact(version).filter(|v| r.tags.iter().any(|t| t.0 == *v)).ok_or_else(|| format!("{} has no version {version}", from(repo)))?;
                if let Some(why) = r.blocked.get(&v) { return Err(blocked(why)); }
                Locked { repo: repo.into(), git: r.repo.clone(), version: version.into(), commit: r.tags.iter().find(|t| t.0 == v).unwrap().1.clone(), hash: r.hashes.get(&v).cloned().unwrap_or_default() }
            }
        };
        let kept = |dir: &Path| std::fs::read_to_string(dir.with_extension("sum")).ok().filter(|_| dir.is_dir());
        let mut dir = l.folder()?;
        let hash = match kept(&dir) {
            Some(h) => h,
            None => {
                if !self.online { return Err(missing()); }
                // A version may have been blocked since, or its repo may have another name now. If the site cannot be
                // asked, the lock file is enough: the content is known by its hash.
                if locked && !l.git.is_empty() && let Ok(r) = self.refs(repo) && let Some(v) = r.exact(version) {
                    if let Some(why) = r.blocked.get(&v) { return Err(blocked(why)); }
                    l.git = r.repo.clone();
                    dir = l.folder()?;
                }
                eprintln!("downloading: {repo} {}", short(version));
                let git = if l.git.is_empty() { repo } else { &l.git };
                let (status, data) = net::download(&format!("{}/{git}/tar.gz/{}", github().unwrap_or("https://codeload.github.com".into()), l.commit), MAX_DOWNLOAD).map_err(|e| format!("cannot download {repo}: {e}"))?;
                if status == 404 && !l.git.is_empty() { return Err(format!("cannot download {repo}: github.com/{git} does not have it any more")); }
                if status != 200 { return Err(format!("cannot download {repo}: the site answered with status {status}")); }
                let files = unpack(&data).map_err(|e| format!("{repo}: {e}"))?;
                let hash = sha256(&files);
                // If the hash does not match, no file is written.
                matches(&l, &hash, locked)?;
                place(&dir, &dir.with_extension("sum"), &files, &hash).map_err(|e| format!("cannot write {repo}: {e}"))?;
                hash
            }
        };
        matches(&l, &hash, locked)?;
        l.hash = hash;
        if !dir.join("lib.kly").is_file() { return Err(format!("{} is not a package, it has no lib.kly file at its root", from(repo))); }
        Ok((l, dir))
    }
}

fn matches(l: &Locked, hash: &str, locked: bool) -> R<()> {
    if l.hash == hash || (!locked && l.hash.is_empty()) { return Ok(()); }
    if !locked { return Err(format!("the content of {} {} is not what was approved, so it was not used", l.repo, l.version)); }
    Err(format!("the content of package {} {} does not match kolay.lock, so it was not used. The package may have been changed after release", l.repo, short(&l.version)))
}

/// Written to a side folder first and renamed when done. Two `kolay` running at the same time do not disturb each other.
fn place(dir: &Path, sum: &Path, files: &[(String, Vec<u8>)], hash: &str) -> std::io::Result<()> {
    let tmp = dir.with_extension(format!("{}.tmp", std::process::id()));
    let write = || -> std::io::Result<()> {
        for (name, data) in files {
            let p = name.split('/').fold(tmp.clone(), |p, n| p.join(n));
            std::fs::create_dir_all(p.parent().unwrap())?;
            std::fs::write(p, data)?;
        }
        std::fs::create_dir_all(&tmp)?;
        // If there is an old unfinished install, the new one replaces it.
        if dir.is_dir() && !sum.is_file() { std::fs::remove_dir_all(dir)?; }
        if let Err(e) = std::fs::rename(&tmp, dir) && !dir.is_dir() { return Err(e); }
        let part = sum.with_extension(format!("{}.sum.tmp", std::process::id()));
        std::fs::write(&part, hash)?;
        std::fs::rename(&part, sum)
    };
    let r = write();
    let _ = std::fs::remove_dir_all(&tmp);
    r
}

/// The hash of what is in the folder now
fn content(dir: &Path) -> std::io::Result<String> {
    fn walk(dir: &Path, at: &str, out: &mut Vec<(String, Vec<u8>)>) -> std::io::Result<()> {
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let name = format!("{at}{}", e.file_name().to_string_lossy());
            if e.file_type()?.is_dir() { walk(&e.path(), &format!("{name}/"), out)?; } else { out.push((name, std::fs::read(e.path())?)); }
        }
        Ok(())
    }
    let mut files = vec![];
    walk(dir, "", &mut files)?;
    files.sort();
    Ok(sha256(&files))
}

/// Forgets the packages whose files were changed or deleted, so that they are downloaded again.
fn mend(locks: &[Locked]) -> R<()> {
    for l in locks {
        let dir = l.folder()?;
        let sum = dir.with_extension("sum");
        if !dir.is_dir() || !sum.is_file() || content(&dir).is_ok_and(|h| h == l.hash) { continue; }
        eprintln!("damaged: {} {}", l.repo, short(&l.version));
        std::fs::remove_file(&sum).map_err(|e| format!("cannot delete {}: {e}", sum.display()))?;
    }
    Ok(())
}

/// The first seven letters of long commit numbers
fn short(v: &str) -> &str { if is_commit(v) { &v[..7] } else { v } }

// ---------------------------------------------------------------- resolving

/// Finds all packages of the project, downloads them if needed and updates `kolay.lock`.
/// If not `online`, does not use the internet and writes nothing.
pub fn resolve(start: &Path, online: bool) -> R<Graph> {
    let Some(dir) = project(start) else { return Ok(Graph::alone(start)) };
    let doc = manifest(&dir)?;
    let (mut g, locks) = solve(&dir, &doc, online)?;
    if online && locks != read_lock(&dir)? { write_lock(&dir, &locks)?; }
    g.packs[0].root = start.to_path_buf();
    Ok(g)
}

/// If several want the same package with different lowest versions, the newest of those is chosen.
/// A newer version that nobody asked for does not come on its own.
fn solve(dir: &Path, doc: &DocumentMut, online: bool) -> R<(Graph, Vec<Locked>)> {
    let mut f = Fetcher::new(read_lock(dir)?, online);
    let allow = allowed(doc, dir)?;
    let mut chosen: HashMap<(String, String), String> = HashMap::new();
    loop {
        let mut again = false;
        let mut packs = vec![Pack::own(dir)];
        let mut ids: HashMap<PathBuf, usize> = HashMap::from([(real(dir), 0)]);
        let mut locks: Vec<Locked> = vec![];
        let mut next = 0;
        while next < packs.len() {
            let root = packs[next].root.clone();
            let remote = packs[next].label.is_some();
            let list = if next == 0 { deps(doc, dir)? } else { deps(&manifest(&root)?, &root)? };
            for (name, d) in list {
                let (label, repo, to) = match d {
                    Dep::Folder(p) => {
                        if remote { return Err(format!("package {} asks for a local folder ({p}), published packages cannot do that", packs[next].label.as_ref().unwrap())); }
                        let to = tidy(&root.join(&p));
                        if !to.join("lib.kly").is_file() { return Err(format!("package '{name}': there is no lib.kly in {}", to.display())); }
                        (None, None, to)
                    }
                    Dep::Repo { repo, version: v } => {
                        let best = chosen.entry((repo.to_lowercase(), line(&v))).or_insert_with(|| { again = true; v.clone() });
                        if version(&v) > version(best) { *best = v; again = true; }
                        let best = best.clone();
                        let (l, to) = f.get(&repo, &best)?;
                        let label = format!("{}@{}", l.repo, short(&best));
                        if !locks.contains(&l) { locks.push(l.clone()); }
                        (Some(label), Some(l.repo), to)
                    }
                };
                let id = *ids.entry(real(&to)).or_insert_with(|| { 
                    let given = repo.as_ref().and_then(|r| allow.iter().find(|a| a.0 == r.to_lowercase())).map(|a| a.1.clone()).unwrap_or_default();
                    packs.push(Pack { label, repo, allow: given, root: to, deps: HashMap::new() });
                    packs.len() - 1
                 });
                packs[next].deps.insert(name, id);
            }
            next += 1;
        }
        if again { continue; }
        locks.sort_by(|a, b| (&a.repo, &a.version).cmp(&(&b.repo, &b.version)));
        return Ok((Graph { packs }, locks));
    }
}

/// `b` instead of `a/../b`
fn tidy(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() { match c { Component::ParentDir => { out.pop(); } Component::CurDir => {} c => out.push(c) } }
    out
}
fn real(p: &Path) -> PathBuf { std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()) }

// ---------------------------------------------------------------- commands

/// Saves a change to `kolay.toml` if all packages can be found and the permissions they want are
/// given. `yes` is the permissions given with the command.
fn commit(dir: &Path, doc: &mut DocumentMut, yes: &[String]) -> R<Graph> {
    let (g, locks) = solve(dir, doc, true)?;
    let mut new: Vec<Request> = vec![];
    for (p, want) in g.packs.iter().zip(g.wants()) {
        let Some(repo) = &p.repo else { continue };
        if new.iter().any(|r| r.repo.eq_ignore_ascii_case(repo)) { continue; }
        let own: Vec<&str> = g.packs.iter().filter(|q| q.is(repo)).flat_map(|q| pack_needs(&q.root)).collect();
        let list: Vec<_> = POWERS.iter().map(|x| x.0).filter(|n| want.iter().any(|w| w == n) && !p.allow.iter().any(|a| a == n)).map(|n| (n, own.contains(&n))).collect();
        if !list.is_empty() { new.push(Request { repo: repo.clone(), list }); }
    }
    if new.iter().flat_map(|r| &r.list).any(|(p, _)| !yes.iter().any(|y| y == p)) { ask(&new)?; }
    for r in &new { allow_in(doc, &r.repo, r.list.iter().map(|x| x.0))?; }
    // The permission of an unused package does not stay, if it comes back under the same name it asks again.
    if let Some(t) = doc.get_mut("allow").and_then(|t| t.as_table_like_mut()) {
        let gone: Vec<String> = t.iter().map(|x| x.0.to_string()).filter(|r| !g.packs.iter().any(|p| p.is(r))).collect();
        for r in &gone { t.remove(r); }
        if t.is_empty() { doc.remove("allow"); }
    }
    save(&dir.join(MANIFEST), &doc.to_string())?;
    write_lock(dir, &locks)?;
    warn_harmful(dir)?;
    Ok(g)
}

/// The new permissions a package wants. The second value tells whether it wants them for its own code.
struct Request { repo: String, list: Vec<(&'static str, bool)> }

fn ask(new: &[Request]) -> R<()> {
    use std::io::IsTerminal;
    for r in new {
        println!("{} asks for these permissions:", r.repo);
        for (p, own) in &r.list { println!("  {p}: {}{}", describe(p), if *own { "" } else { ", through another package it uses" }); }
    }
    if !std::io::stdin().is_terminal() {
        let mut all: Vec<&str> = new.iter().flat_map(|r| r.list.iter().map(|x| x.0)).collect();
        all.sort();
        all.dedup();
        return Err(format!("permission was not given, so nothing was changed. To give it, add this to the command: --allow {}", all.join(",")));
    }
    if yes("Do you trust the package and allow this? (y/n) ") { Ok(()) } else { Err("permission was not given, nothing was changed".into()) }
}

fn yes(question: &str) -> bool {
    use std::io::Write;
    print!("{question}");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    ["y", "yes"].contains(&line.trim().to_lowercase().as_str())
}

fn allow_in<'a>(doc: &mut DocumentMut, repo: &str, list: impl Iterator<Item = &'a str>) -> R<()> {
    let t = table(doc, "allow")?;
    let key = t.iter().map(|x| x.0.to_string()).find(|k| k.eq_ignore_ascii_case(repo)).unwrap_or(repo.into());
    let mut a = t.get(&key).and_then(|v| v.as_array()).cloned().unwrap_or_default();
    for p in list { if !a.iter().any(|x| x.as_str() == Some(p)) { a.push(p); } }
    t.insert(&key, value(a));
    Ok(())
}

/// Gives a permission to an installed package.
pub fn allow(what: &str, list: &str) -> R<()> {
    let dir = needed()?;
    let mut doc = manifest(&dir)?;
    let g = solve(&dir, &doc, true)?.0;
    let named = g.packs[0].deps.get(what).and_then(|i| g.packs[*i].repo.clone());
    let repo = named.or_else(|| g.packs.iter().filter_map(|p| p.repo.clone()).find(|r| r.eq_ignore_ascii_case(what))).ok_or_else(|| format!("this project has no downloaded package named '{what}'"))?;
    let list = powers(list)?;
    allow_in(&mut doc, &repo, list.iter().map(|s| s.as_str()))?;
    save(&dir.join(MANIFEST), &doc.to_string())?;
    println!("{repo} can now: {}", list.iter().map(|p| describe(p)).collect::<Vec<_>>().join(", "));
    Ok(())
}

fn here() -> R<PathBuf> { std::env::current_dir().map_err(|e| format!("cannot read this folder: {e}")) }

fn table<'a>(doc: &'a mut DocumentMut, name: &str) -> R<&'a mut dyn toml_edit::TableLike> {
    if doc.get(name).is_none() { doc.insert(name, Item::Table(Table::new())); }
    doc[name].as_table_like_mut().ok_or_else(|| format!("[{name}] in kolay.toml must be a section"))
}

pub fn add(what: &str, name: Option<&str>, allow: &str) -> R<()> {
    let dir = match project(&here()?) { Some(d) => d, None => here()? };
    let mut dep = parse_dep(what)?;
    let yes = powers(allow)?;
    let mut f = Fetcher::new(read_lock(&dir)?, true);
    let base = match &mut dep {
        Dep::Folder(p) => {
            // The path is typed relative to the current folder and written relative to the project folder.
            let full = here()?.join(&*p);
            if !full.is_dir() { return Err(format!("folder {} does not exist", full.display())); }
            if here()? != dir && !Path::new(&*p).is_absolute() { *p = real(&full).to_string_lossy().replace('\\', "/").trim_start_matches("//?/").to_string(); }
            real(&full).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        }
        Dep::Repo { repo, version } => {
            let r = f.refs(repo)?;
            *version = if version.is_empty() { r.newest(None).or(r.head.clone()).ok_or_else(|| if repo.contains('/') { format!("github.com/{repo} is an empty repository") } else { format!("{} has no version that can be used, all were taken back", from(repo)) })? }
                else { r.exact(version).ok_or_else(|| format!("{} has no version{} named '{version}'", from(repo), if is_site_name(repo) { "" } else { " or branch" }))? };
            repo.split('/').next_back().unwrap().to_string()
        }
    };
    let name = match name {
        Some(n) => { check_name(n)?; n.to_string() }
        None => {
            let n = base.to_lowercase();
            let n = n.strip_prefix("kolay-").unwrap_or(&n);
            let n = n.strip_suffix(".kly").or(n.strip_suffix("-kolay")).unwrap_or(n).replace(['-', '.'], "_");
            check_name(&n).map_err(|e| format!("{e}. For example: kolay add {what} --name other_name"))?;
            n
        }
    };
    let text = match &dep { Dep::Folder(p) => p.clone(), Dep::Repo { repo, version } => format!("{repo}@{version}") };
    let mut doc = manifest(&dir)?;
    let same = deps(&doc, &dir)?.into_iter().find(|d| d.0 == name);
    if let Some((_, old)) = &same {
        let other = match (old, &dep) { (Dep::Repo { repo: a, .. }, Dep::Repo { repo: b, .. }) => !a.eq_ignore_ascii_case(b), (a, b) => a != b };
        if other { return Err(format!("there is already another package named '{name}'. If you need both: kolay add {what} --name other_name")); }
    }
    if let Dep::Repo { repo, .. } = &dep && same.is_none() && repo.contains('/') { unchecked(repo)?; }
    table(&mut doc, "packages")?.insert(&name, value(&text));
    let g = commit(&dir, &mut doc, &yes)?;
    let p = &g.packs[g.packs[0].deps[&name]];
    let shown = match &dep { Dep::Folder(p) => p.clone(), Dep::Repo { repo, version } => format!("{repo} {}", short(version)) };
    println!("added {name}: {shown}\nto use it, write this at the top of your file: import {name}");
    if p.repo.is_some() {
        if g.wants()[g.packs[0].deps[&name]].is_empty() { println!("it asks for no permissions: it cannot reach your files, the internet or other programs"); }
    }
    Ok(())
}

/// Says which of the used packages turned out to be harmful. Without an answer from the site nothing is said: this
/// is asked while packages are added, updated or installed, and a program that only runs needs no internet.
fn warn_harmful(dir: &Path) -> R<()> {
    let mut f = Fetcher::new(read_lock(dir)?, true);
    for l in f.locks.clone().iter().filter(|l| !l.git.is_empty()) {
        if let Ok(r) = f.refs(&l.repo) && let Some(why) = r.exact(&l.version).and_then(|v| r.blocked.get(&v)) {
            eprintln!("warning: {} {} is harmful, stop using it: {why}", l.repo, l.version);
        }
    }
    Ok(())
}

/// A repo that is not in the list may be used, but not without knowing it.
fn unchecked(repo: &str) -> R<()> {
    use std::io::IsTerminal;
    eprintln!("warning: github.com/{repo} is used straight from GitHub, nobody has checked it. Only add it if you trust its owner");
    if !std::io::stdin().is_terminal() || yes("Add it? (y/n) ") { Ok(()) } else { Err("nothing was changed".into()) }
}

/// What a repo on GitHub has to offer, as JSON. The package site uses it to look at what it is asked to approve.
pub fn inspect(what: &str) -> R<()> {
    let Dep::Repo { repo, version: v } = parse_dep(what)? else { return Err("write owner/repo or owner/repo@version".into()) };
    if !repo.contains('/') { return Err("write owner/repo or owner/repo@version".into()); }
    let mut f = Fetcher::new(vec![], true);
    let r = f.refs(&repo)?;
    if v.is_empty() {
        let tags: Vec<_> = r.tags.iter().filter(|t| version(&t.0).is_some()).map(|t| serde_json::json!({ "version": t.0, "commit": t.1 })).collect();
        println!("{}", serde_json::json!({ "repo": repo, "tags": tags }));
        return Ok(());
    }
    let v = r.exact(&v).ok_or_else(|| format!("{} has no version or branch named '{v}'", from(&repo)))?;
    let (l, dir) = f.get(&repo, &v)?;
    let doc = manifest(&dir)?;
    let mut uses = vec![];
    for (_, d) in deps(&doc, &dir)? {
        match d { Dep::Repo { repo, version } => uses.push(format!("{repo}@{version}")), Dep::Folder(p) => return Err(format!("the package asks for a local folder ({p}), published packages cannot do that")) }
    }
    let about = doc.get("about").and_then(|v| v.as_str()).unwrap_or("");
    println!("{}", serde_json::json!({ "repo": repo, "version": l.version, "commit": l.commit, "hash": l.hash, "needs": pack_needs(&dir), "uses": uses, "about": about, "folder": dir }));
    Ok(())
}

pub fn remove(name: &str) -> R<()> {
    let dir = needed()?;
    let mut doc = manifest(&dir)?;
    if table(&mut doc, "packages")?.remove(name).is_none() { return Err(format!("kolay.toml has no package named '{name}'")); }
    commit(&dir, &mut doc, &[])?;
    println!("removed {name}");
    Ok(())
}

pub fn install() -> R<()> {
    mend(&read_lock(&needed()?)?)?;
    let g = resolve(&needed()?, true)?;
    warn_harmful(&needed()?)?;
    println!("{} package(s) ready", g.packs.len() - 1);
    Ok(())
}

pub fn update(only: Option<&str>, allow: &str) -> R<()> {
    let yes = powers(allow)?;
    let dir = needed()?;
    let mut doc = manifest(&dir)?;
    let list = deps(&doc, &dir)?;
    if let Some(n) = only && !list.iter().any(|d| d.0 == n) { return Err(format!("kolay.toml has no package named '{n}'")); }
    let mut f = Fetcher::new(read_lock(&dir)?, true);
    let mut said = vec![];
    for (name, d) in list {
        let Dep::Repo { repo, version: old } = d else { continue };
        if only.is_some_and(|n| n != name) { continue; }
        let r = f.refs(&repo)?;
        let top = r.newest(None);
        // A new major version may break old code, so it is only announced.
        let new = if version(&old).is_some() { r.newest(Some(&line(&old))) } else { top.clone().or(r.head.clone()) };
        if let Some(new) = new.filter(|n| *n != old && (version(&old).is_none() || version(n) > version(&old))) {
            table(&mut doc, "packages")?.insert(&name, value(format!("{repo}@{new}")));
            said.push(format!("{name}: {} -> {}", short(&old), short(&new)));
        }
        if let Some(t) = top.filter(|t| version(&old).is_some_and(|o| version(t).unwrap() > o) && line(t) != line(&old)) {
            said.push(format!("{name}: {t} is out, it may not be compatible with your code. To switch: kolay add {repo}@{t}"));
        }
    }
    commit(&dir, &mut doc, &yes)?;
    println!("{}", if said.is_empty() { "all packages are up to date".into() } else { said.join("\n") });
    Ok(())
}

fn needed() -> R<PathBuf> { project(&here()?).ok_or_else(|| "there is no kolay.toml here. For a new project: kolay new name, to add a package: kolay add name".into()) }

/// Prepares an empty project folder.
pub fn new(name: &str) -> R<()> {
    let dir = Path::new(name);
    let title = dir.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or("invalid folder name")?;
    if dir.exists() { return Err(format!("{name} already exists")); }
    let mut doc = DocumentMut::new();
    doc.insert("name", value(&title));
    let bad = |e: std::io::Error| format!("cannot create {name}: {e}");
    std::fs::create_dir_all(dir).map_err(bad)?;
    std::fs::write(dir.join(MANIFEST), doc.to_string()).map_err(bad)?;
    std::fs::write(dir.join("main.kly"), "print(\"Hello\")\n").map_err(bad)?;
    println!("{name} is ready. To run it:\n  cd {name}\n  kolay run");
    Ok(())
}

/// The packages of the project, also those that came with others, what they may do and where they are
pub fn list() -> R<()> {
    let dir = needed()?;
    let g = solve(&dir, &manifest(&dir)?, true)?.0;
    if g.packs.len() == 1 { println!("this project uses no packages"); }
    for p in &g.packs[1..] {
        let may = if p.repo.is_none() { "a folder on this computer, not limited".into() } else if p.allow.is_empty() { "no permissions".into() } else { p.allow.join(", ") };
        let name = p.label.clone().or_else(|| p.root.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
        println!("{name}: {may}\n  {}", p.root.display());
    }
    Ok(())
}

/// Is the version `a` newer than `b`?
pub fn newer(a: &str, b: &str) -> bool { matches!((version(a), version(b)), (Some(a), Some(b)) if a > b) }

/// The file to run when no file name is given
pub fn main_file() -> R<String> {
    let dir = needed()?;
    let p = if here()? == dir { PathBuf::from("main.kly") } else { dir.join("main.kly") };
    if p.is_file() { Ok(p.to_string_lossy().into_owned()) } else { Err(format!("there is no {}, give the file name: kolay run file.kly", p.display())) }
}
