//! Reads the main file and what it imports, and tells which libraries they need.
use crate::diag::{Diag, Source};
use crate::{ast, ide, lexer, lower, packs, parser};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub fn sorted(mut e: Vec<Diag>) -> Vec<Diag> {
    e.sort_by_key(|d| d.span.start);
    e.dedup_by(|a, b| a.span.start == b.span.start && a.message == b.message);
    e
}

pub struct Loaded { pub modules: Vec<lower::Module>, pub errors: Vec<Diag> }

/// Reads and parses the files. `root` is the folder where imported files are searched.
/// If the packages could not be prepared, this becomes the error of the first `import` line.
pub fn load(path: &str, text: String, graph: Result<packs::Graph, String>, root: &Path, read: &dyn Fn(&Path) -> Result<String, String>, src: &mut Source) -> Loaded {
    let mut errors = vec![];
    let mut modules: Vec<lower::Module> = vec![];
    // A file is loaded once, even if it is imported from several places.
    let mut ids: HashMap<PathBuf, usize> = HashMap::from([(PathBuf::from(path), 0)]);
    let (graph, mut trouble) = match graph { Ok(g) => (g, None), Err(e) => (packs::Graph::alone(root), Some(e)) };
    let broken = trouble.is_some();
    // The name to show, the text, which package it is in, and its real place if the name differs
    let mut queue: Vec<(String, String, usize, Option<PathBuf>)> = vec![(path.to_string(), text, 0, None)];
    let mut next = 0;
    while next < queue.len() {
        let (name, text, pack, disk) = queue[next].clone();
        let std = lower::STD.iter().chain(lower::EXTRA).any(|s| name == std_path(s.0));
        let name_std = name.trim_matches(['<', '>']).to_string();
        let (start, end) = src.add(name, &text);
        src.files.last_mut().unwrap().disk = disk;
        let toks = lexer::lex(&src.text, start, end);
        // Work without permission stops here: whatever the rest of the package does, no program is made.
        if let Some((span, e)) = toks.as_ref().ok().filter(|_| !std).and_then(|t| graph.packs[pack].denied(t)) { errors.push(Diag::new("E0215", span, e)); }
        let used: Vec<&(&str, &str)> = lower::STD.iter().filter(|s| toks.as_ref().is_ok_and(|t| mentions(t, s.0))).collect();
        let methods: Vec<&(&str, &str)> = lower::EXTRA.iter().filter(|s| toks.as_ref().is_ok_and(|t| calls(t, s.0))).collect();
        let (prog, errs) = match toks { Ok(t) => parser::parse(t), Err(d) => (ast::Program::default(), vec![d]) };
        errors.extend(errs);
        if next > 0 {
            if let Some(s) = prog.script.first() {
                errors.push(Diag::new("E0209", s.span, "an imported file can only contain definitions").help("put this code in a function or move it to the main file"));
            }
        }
        let mut imports = HashMap::new();
        for i in &prog.imports {
            let name = i.path.last().unwrap().clone();
            if lower::is_std(&name) {
                errors.push(Diag::new("E0206", i.span, format!("'{name}' is a built-in module of the language")).help("built-in modules need no 'import'; if this is your own file, rename it"));
                continue;
            }
            if let Some(e) = trouble.take() { errors.push(Diag::new("E0214", i.span, e)); }
            let own = |base: &Path, parts: &[String]| parts.iter().fold(base.to_path_buf(), |p, n| p.join(n)).with_extension("kly");
            let (mut file, mut target, mut shown) = (own(&graph.packs[pack].root, &i.path), pack, i.path.clone());
            if let Some(to) = graph.packs[pack].deps.get(&i.path[0]) {
                if i.path.len() == 1 && file.is_file() {
                    errors.push(Diag::new("E0206", i.span, format!("'{name}' is both a package and a file in this folder")).help(format!("rename the file {name}.kly, or add the package under another name with '--name'")));
                    continue;
                }
                shown = if i.path.len() == 1 { vec!["lib".into()] } else { i.path[1..].to_vec() };
                (file, target) = (own(&graph.packs[*to].root, &shown), *to);
                if let Some(e) = graph.packs[pack].borrowed(&graph.packs[*to]) { errors.push(Diag::new("E0215", i.span, e)); }
            }
            let id = match ids.get(&file) {
                Some(id) => *id,
                None => match read(&file) {
                    Ok(t) => {
                        let id = queue.len();
                        // The generated program must not contain the path of a folder on this computer.
                        match &graph.packs[target].label {
                            Some(l) => queue.push((format!("{l}/{}.kly", shown.join("/")), t, target, Some(file.clone()))),
                            None => queue.push((file.to_string_lossy().into_owned(), t, target, None)),
                        }
                        ids.insert(file, id);
                        id
                    }
                    Err(_) => {
                        if broken { continue; }
                        if target != pack { errors.push(Diag::new("E0200", i.span, format!("package '{}' has no file '{}.kly'", i.path[0], shown.join("/")))); continue; }
                        errors.push(Diag::new("E0200", i.span, format!("'{}' was not found or cannot be read", file.display())).help(if i.path.len() == 1 { "for your own file, write the path relative to the main file's folder; for a package, add it first: kolay add name" } else { "the path is relative to the main file's folder" }));
                        continue;
                    }
                },
            };
            if imports.insert(name.clone(), id).is_some() { errors.push(Diag::new("E0206", i.span, format!("'{name}' is already imported"))); }
        }
        // The libraries written in the language are added only if their names appear.
        for (name, text) in used {
            let file = std_path(name);
            let id = *ids.entry(PathBuf::from(&file)).or_insert_with(|| { queue.push((file, text.to_string(), 0, None)); queue.len() - 1 });
            if name_std != *name { imports.insert(name.to_string(), id); }
        }
        for (owner, text) in methods {
            let file = std_path(owner);
            let id = *ids.entry(PathBuf::from(&file)).or_insert_with(|| { queue.push((file, text.to_string(), 0, None)); queue.len() - 1 });
            imports.insert(format!("${owner}"), id);
        }
        let denied = if std { vec![] } else { graph.packs[pack].locked() };
        modules.push(lower::Module { prog, imports, std, denied });
        next += 1;
    }
    Loaded { modules, errors }
}

fn std_path(name: &str) -> String { format!("<{name}>") }

/// Does `name.` appear among these tokens? Also looks into the expressions inside texts.
pub fn mentions(toks: &[lexer::Token], name: &str) -> bool {
    use lexer::{StrTok, Tok};
    toks.iter().enumerate().any(|(i, t)| match &t.tok {
        Tok::Name(n) => n == name && lexer::before_dot(toks, i),
        Tok::Str(ps) => ps.iter().any(|p| matches!(p, StrTok::Expr(t) if mentions(t, name))),
        _ => false,
    })
}

/// Is one of the extra methods of this type called among these tokens? The type of the value is not known here.
fn calls(toks: &[lexer::Token], owner: &str) -> bool {
    use lexer::{StrTok, Tok};
    toks.iter().enumerate().any(|(i, t)| match &t.tok {
        Tok::Name(n) => i > 0 && toks[i - 1].tok == Tok::Sym(".") && (n == ide::CURSOR || ide::extras(owner).iter().any(|x| ide::name_of(&x.0) == n)),
        Tok::Str(ps) => ps.iter().any(|p| matches!(p, StrTok::Expr(t) if calls(t, owner))),
        _ => false,
    })
}
