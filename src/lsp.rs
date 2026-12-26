//! The part that talks to editors, over standard input and output with the Language Server
//! Protocol (LSP). It checks files as they are in the editor, even before they are saved.
use crate::ast::FnDecl;
use crate::diag::{Diag, Source, Span};
use crate::ide::{Ide, Kind, CURSOR};
use crate::lexer::{self, StrTok, Tok, Token};
use crate::{fmt, load, lower, sorted, Loaded};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Read, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

struct Doc { path: String, text: String, seen: Option<Rc<Seen>> }

/// The checked state of a file. The file itself comes first in `src`, so `Span` values are
/// direct positions in its text.
struct Seen { src: Source, errors: Vec<Diag>, loaded: Loaded, ide: Ide }

#[derive(Default)]
struct Server { docs: HashMap<String, Doc>, stopping: bool }

pub fn serve() {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut input = std::io::stdin().lock();
        while let Some(m) = read_message(&mut input) { if tx.send(m).is_err() { return; } }
    });
    let mut s = Server::default();
    let mut dirty = false;
    loop {
        // While typing fast, checks at a pause and not at every letter.
        let m = if dirty {
            match rx.recv_timeout(Duration::from_millis(120)) {
                Ok(m) => m,
                Err(mpsc::RecvTimeoutError::Timeout) => { s.publish(); dirty = false; continue }
                Err(_) => return,
            }
        } else { match rx.recv() { Ok(m) => m, Err(_) => return } };
        let method = m["method"].as_str().unwrap_or("").to_string();
        if method == "exit" { std::process::exit(!s.stopping as i32); }
        if m["id"].is_null() { dirty |= s.notice(&method, &m["params"]); continue; }
        if method.is_empty() { continue; }
        // A failure of the compiler itself must not break the connection to the editor.
        let reply = match catch_unwind(AssertUnwindSafe(|| s.request(&method, &m["params"]))) {
            Ok(Some(r)) => json!({"jsonrpc": "2.0", "id": m["id"], "result": r}),
            Ok(None) => json!({"jsonrpc": "2.0", "id": m["id"], "error": {"code": -32601, "message": format!("'{method}' is not supported")}}),
            Err(_) => json!({"jsonrpc": "2.0", "id": m["id"], "result": null}),
        };
        send(&reply);
    }
}

fn read_message(r: &mut impl BufRead) -> Option<Value> {
    loop {
        let mut len = 0;
        loop {
            let mut line = String::new();
            if r.read_line(&mut line).ok()? == 0 { return None; }
            let line = line.trim_end();
            if line.is_empty() { break; }
            if let Some((k, v)) = line.split_once(':') { if k.eq_ignore_ascii_case("content-length") { len = v.trim().parse().ok()?; } }
        }
        let mut body = vec![];
        r.take(len).read_to_end(&mut body).ok()?;
        if let Ok(v) = serde_json::from_slice(&body) { return Some(v); }
    }
}

fn send(v: &Value) {
    let s = v.to_string();
    let mut out = std::io::stdout().lock();
    // If the editor is closed, there is nothing left to do.
    if write!(out, "Content-Length: {}\r\n\r\n{s}", s.len()).and_then(|_| out.flush()).is_err() { std::process::exit(0); }
}

impl Server {
    /// Messages that expect no answer. Returns `true` if a file changed.
    fn notice(&mut self, method: &str, p: &Value) -> bool {
        let uri = p["textDocument"]["uri"].as_str().unwrap_or("").to_string();
        match method {
            "textDocument/didOpen" => {
                let text = p["textDocument"]["text"].as_str().unwrap_or("").to_string();
                self.docs.insert(uri.clone(), Doc { path: path_of(&uri), text, seen: None });
            }
            "textDocument/didChange" => {
                let Some(d) = self.docs.get_mut(&uri) else { return false };
                if let Some(t) = p["contentChanges"].as_array().and_then(|c| c.last()).and_then(|c| c["text"].as_str()) { d.text = t.to_string(); }
            }
            "textDocument/didClose" => {
                self.docs.remove(&uri);
                send(&json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": uri, "diagnostics": []}}));
            }
            "textDocument/didSave" | "workspace/didChangeWatchedFiles" => {}
            _ => return false,
        }
        // A file can import another, so all of them are checked again.
        for d in self.docs.values_mut() { d.seen = None; }
        true
    }

    fn publish(&mut self) {
        let uris: Vec<String> = self.docs.keys().cloned().collect();
        for uri in uris {
            let Some(s) = self.seen(&uri) else { continue };
            let text = &self.docs[&uri].text;
            let mut out: Vec<Value> = vec![];
            for d in &s.errors {
                let file = s.src.file(d.span.start);
                let (span, message) = if file == 0 {
                    (d.span, match &d.help { Some(h) => format!("{}\nhelp: {h}", d.message), None => d.message.clone() })
                } else {
                    // If the error is in an imported file, it is shown on the `import` line.
                    let name = Path::new(&s.src.files[file].path).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let main = &s.loaded.modules[0];
                    let at = main.prog.imports.iter().find(|i| i.path.last().is_some_and(|n| main.imports.get(n) == Some(&file))).map(|i| i.span).unwrap_or_default();
                    (at, format!("'{name}.kly' has an error on line {}: {}", s.src.line_col(d.span.start).0, d.message))
                };
                out.push(json!({"range": range(text, span), "severity": 1, "code": d.code, "source": "kolay", "message": message}));
            }
            send(&json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": uri, "diagnostics": out}}));
        }
    }

    fn seen(&mut self, uri: &str) -> Option<Rc<Seen>> {
        let d = self.docs.get(uri)?;
        if let Some(s) = &d.seen { return Some(s.clone()); }
        let s = Rc::new(self.look(&d.path, d.text.clone()));
        self.docs.get_mut(uri).unwrap().seen = Some(s.clone());
        Some(s)
    }

    /// Checks `text` together with the other files open in the editor.
    fn look(&self, path: &str, text: String) -> Seen {
        let read = |p: &Path| {
            let key = same(p);
            match self.docs.values().find(|d| same(Path::new(&d.path)) == key) { Some(d) => Ok(d.text.clone()), None => crate::read(p) }
        };
        let own = Path::new(path).parent().unwrap_or(Path::new(""));
        // No internet access while typing. A missing package is reported on the `import` line.
        let mut graph = crate::packs::resolve(own, false);
        let packs = graph.as_ref().map(|g| g.packs[0].deps.keys().cloned().collect()).unwrap_or_default();
        let root = if graph.is_err() { own.to_path_buf() } else { root_of(path, &text, &packs, &|p| read(p).is_ok()) };
        if let Ok(g) = &mut graph { g.packs[0].root = root.clone(); }
        let mut src = Source::default();
        let mut loaded = load(path, text, graph, &root, &read, &mut src);
        // Lines with broken syntax are skipped and the rest is still checked, so the editor can help.
        // Extra errors caused by the unfinished code are not shown.
        let low = catch_unwind(AssertUnwindSafe(|| lower::lower(&src, &loaded.modules, true))).ok();
        let mut errors = std::mem::take(&mut loaded.errors);
        let mut ide = Ide::default();
        if let Some(l) = low {
            if errors.is_empty() { errors = l.errors; }
            ide = l.ide.unwrap_or_default();
        }
        Seen { errors: sorted(errors), src, loaded, ide }
    }

    fn request(&mut self, method: &str, p: &Value) -> Option<Value> {
        let uri = p["textDocument"]["uri"].as_str().unwrap_or("").to_string();
        let at = |s: &Self| s.docs.get(&uri).map(|d| offset(&d.text, &p["position"]));
        Some(match method {
            "initialize" => json!({
                "serverInfo": {"name": "kolay", "version": env!("CARGO_PKG_VERSION")},
                "capabilities": {
                    "textDocumentSync": {"openClose": true, "change": 1, "save": true},
                    "hoverProvider": true, "definitionProvider": true, "referencesProvider": true, "documentSymbolProvider": true,
                    "documentFormattingProvider": true, "codeActionProvider": {"codeActionKinds": ["quickfix"]},
                    "completionProvider": {"triggerCharacters": ["."]},
                    "signatureHelpProvider": {"triggerCharacters": ["(", ","]},
                }}),
            "shutdown" => { self.stopping = true; Value::Null }
            "textDocument/hover" => at(self).and_then(|at| {
                let s = self.seen(&uri)?;
                let (name, span) = word(&s.src.text, at)?;
                let (text, _) = find(&s, name, span)?;
                let (code, doc) = match text.1 { Some(d) => (text.0, d), None => match text.0.split_once('\n') { Some((c, d)) if !c.ends_with('{') => (c.to_string(), d.to_string()), _ => (text.0, String::new()) } };
                Some(json!({"contents": {"kind": "markdown", "value": format!("```kolay\n{code}\n```\n{doc}")}, "range": range(&s.src.text, span)}))
            }).unwrap_or_default(),
            "textDocument/definition" => at(self).and_then(|at| {
                let s = self.seen(&uri)?;
                let (name, span) = word(&s.src.text, at)?;
                self.location(&uri, &s, find(&s, name, span)?.1?)
            }).unwrap_or_default(),
            "textDocument/references" => at(self).and_then(|at| {
                let s = self.seen(&uri)?;
                let (name, span) = word(&s.src.text, at)?;
                let decl = find(&s, name, span)?.1?;
                let mut spots: Vec<Span> = s.ide.notes.iter().filter(|n| n.decl == Some(decl) && n.name == name).flat_map(|n| exact(&s, n.span, name)).collect();
                spots.push(decl);
                spots.sort_by_key(|s| s.start);
                spots.dedup();
                Some(Value::Array(spots.into_iter().filter_map(|sp| self.location(&uri, &s, sp)).collect()))
            }).unwrap_or_default(),
            "textDocument/documentSymbol" => self.seen(&uri).map(|s| symbols(&s)).unwrap_or_default(),
            "textDocument/formatting" => self.docs.get(&uri).and_then(|d| {
                let mut src = Source::default();
                let (a, b) = src.add(d.path.clone(), &d.text);
                let new = fmt::format(&src, a, b).ok()?;
                if new == d.text { return Some(json!([])); }
                Some(json!([{"range": range(&d.text, Span { start: 0, end: d.text.len() as u32 }), "newText": new}]))
            }).unwrap_or_default(),
            "textDocument/codeAction" => {
                let Some(s) = self.seen(&uri) else { return Some(json!([])) };
                let text = &s.src.text;
                let (a, b) = (offset(text, &p["range"]["start"]) as u32, offset(text, &p["range"]["end"]) as u32);
                let hits = s.errors.iter().filter(|d| s.src.file(d.span.start) == 0 && d.span.start <= b && a <= d.span.end);
                Value::Array(hits.filter_map(|d| {
                    let f = d.fix.as_ref()?;
                    // Some fixes, such as adding `pub`, are in another file.
                    let file = self.location(&uri, &s, f.span)?;
                    let title = match (f.with.trim(), &text[f.span.start as usize..f.span.end as usize]) {
                        ("", old) => format!("Sil: {old}"),
                        (new, "") => format!("Ekle: {new}"),
                        (new, old) => format!("Replace {old} with {new}"),
                    };
                    let target = file["uri"].as_str()?.to_string();
                    Some(json!({"title": title, "kind": "quickfix", "isPreferred": true,
                        "diagnostics": [{"range": range(text, d.span), "severity": 1, "code": d.code, "source": "kolay", "message": d.message}],
                        "edit": {"changes": {target: [{"range": file["range"], "newText": f.with}]}}}))
                }).collect())
            }
            "textDocument/completion" => at(self).map(|at| self.complete(&uri, at)).unwrap_or_default(),
            "textDocument/signatureHelp" => at(self).and_then(|at| {
                let s = self.seen(&uri)?;
                let (name, span, n) = open_call(&s.src.text, at)?;
                // If the parenthesis is not closed yet, the line cannot be checked, so the closed form is tried too.
                let text = match find(&s, name, span) {
                    Some(f) => f.0,
                    None => { let t = &s.src.text; find(&self.look(&self.docs[&uri].path, format!("{})\n{}", &t[..at], t[at..].split_once('\n').map_or("", |x| x.1))), name, span)?.0 }
                };
                let sig = text.0.lines().next()?.to_string();
                // Struct fields are always written with their names, so no order is shown.
                let (a, b) = (sig.find('(')?, closing(&sig)?);
                let params: Vec<Value> = split(&sig[a + 1..b]).into_iter().filter(|p| !p.ends_with("self")).map(|p| json!({"label": p})).collect();
                Some(json!({"signatures": [{"label": sig, "documentation": text.1.or_else(|| text.0.split_once('\n').map(|t| t.1.to_string())), "parameters": params}], "activeSignature": 0, "activeParameter": n}))
            }).unwrap_or_default(),
            _ => return None,
        })
    }

    /// The language's own libraries have no file that can be opened.
    fn location(&self, uri: &str, s: &Seen, span: Span) -> Option<Value> {
        let i = s.src.file(span.start);
        if i == 0 { return Some(json!({"uri": uri, "range": range(&s.src.text, span)})); }
        let file = &s.src.files[i];
        let path = &file.disk.as_ref().map_or(file.path.clone(), |d| d.to_string_lossy().into_owned());
        if path.starts_with('<') { return None; }
        let (base, text) = s.src.file_text(i);
        let span = Span { start: span.start - base as u32, end: span.end - base as u32 };
        let key = same(Path::new(path));
        let open = self.docs.iter().find(|(_, d)| same(Path::new(&d.path)) == key).map(|(u, _)| u.clone());
        Some(json!({"uri": open.unwrap_or_else(|| uri_of(path)), "range": range(text, span)}))
    }

    /// Puts a special name at the cursor and checks. When the compiler reaches it, it tells what can be written there.
    fn complete(&self, uri: &str, at: usize) -> Value {
        let d = &self.docs[uri];
        let (a, b) = match word(&d.text, at) { Some((_, s)) => (s.start as usize, s.end as usize), None => (at, at) };
        if in_text(&d.text, a) { return json!([]); }
        let member = d.text[..a].ends_with('.');
        let after = d.text[b..].chars().next();
        let mut items = vec![];
        // For a half-written line the missing part is tried as well: `if x.` and `for a in x.` for example.
        for tail in ["", " {}", " => {}"] {
            let text = format!("{}{CURSOR}{tail}{}", &d.text[..a], &d.text[b..]);
            items = self.look(&d.path, text).ide.items;
            if !items.is_empty() { break; }
        }
        let mut out: Vec<Value> = items.iter().map(|i| {
            let call = matches!(i.kind, Kind::Method | Kind::Function) && after != Some('(');
            let empty = i.detail.contains("()") || i.detail.contains("(self)") || i.detail.contains("(mut self)") || i.detail.contains("(take self)");
            let insert = if i.label.ends_with(':') { format!("{} $0", i.label) } else if call && empty { format!("{}()$0", i.label) } else if call { format!("{}($1)$0", i.label) }
                else if i.label == "some" || i.label == "ok" || i.label == "err" { format!("{}($1)", i.label) } else { i.label.clone() };
            // First your own names, then the built-in ones.
            let order = match (i.kind, i.decl.is_some()) { (Kind::Field | Kind::Case, _) => 0, (Kind::Variable, _) => 1, (_, true) => 2, _ => 3 };
            json!({"label": i.label, "kind": i.kind as u8, "detail": i.detail, "documentation": i.doc, "insertText": insert, "insertTextFormat": 2, "sortText": format!("{order}{}", i.label)})
        }).collect();
        if !member {
            let start = d.text[..a].rsplit(['\n', '{', '}']).next().unwrap_or("").trim().is_empty();
            for (k, s) in SNIPPETS { if start { out.push(json!({"label": k, "kind": 14, "insertText": s, "insertTextFormat": 2, "sortText": format!("4{k}")})); } }
            if !start && !items.is_empty() { for k in ["true", "false", "none", "or", "if", "match", "spawn", "mut"] { if !items.iter().any(|i| i.label == k) { out.push(json!({"label": k, "kind": 14, "sortText": format!("4{k}")})); } } }
        }
        Value::Array(out)
    }
}

const SNIPPETS: &[(&str, &str)] = &[
    ("let", "let ${1:ad} = $0"), ("let mut", "let mut ${1:name} = $0"), ("fn", "fn ${1:name}($2) {\n    $0\n}"),
    ("if", "if $1 {\n    $0\n}"), ("else", "else {\n    $0\n}"), ("for", "for ${1:x} in $2 {\n    $0\n}"), ("while", "while $1 {\n    $0\n}"),
    ("match", "match $1 {\n    $0\n}"), ("struct", "struct ${1:Name} {\n    $0\n}"), ("enum", "enum ${1:Name} {\n    $0\n}"),
    ("trait", "trait ${1:Name} {\n    $0\n}"), ("test", "test \"$1\" {\n    $0\n}"), ("spawn", "spawn $0"), ("import", "import $0"),
    ("const", "const ${1:NAME} = $0"), ("return", "return $0"), ("fail", "fail $0"), ("break", "break"), ("continue", "continue"), ("pub", "pub $0"), ("unsafe", "unsafe {\n    $0\n}"),
    ("extern", "extern \"C\" link \"${1:m}\" {\n    fn $0\n}"),
];

// ---------------------------------------------------------------- names

type Text = (String, Option<String>);

/// What is known about the name at `span`: its description and where it is defined.
fn find(s: &Seen, name: &str, span: Span) -> Option<(Text, Option<Span>)> {
    let n = s.ide.notes.iter().filter(|n| n.name == name && n.span.start <= span.start && span.end <= n.span.end).min_by_key(|n| n.span.end - n.span.start);
    if let Some(n) = n { return Some(((n.text.clone(), n.decl.and_then(|d| comment(&s.src, d))), n.decl)); }
    // The cursor may be on the definition itself.
    let n = s.ide.notes.iter().find(|n| n.decl == Some(span) && n.name == name);
    if let Some(n) = n { return Some(((n.text.clone(), comment(&s.src, span)), Some(span))); }
    // A definition that is never used: its text in the source is enough.
    let is_fn = |f: &&FnDecl| f.span == span;
    let p = &s.loaded.modules[0].prog;
    let known = p.fns.iter().chain(p.structs.iter().flat_map(|s| &s.methods)).chain(p.traits.iter().flat_map(|t| t.methods.iter().map(|m| &m.decl))).find(is_fn).map(|f| f.span)
        .or_else(|| p.structs.iter().find(|x| x.span == span).map(|x| x.span)).or_else(|| p.traits.iter().find(|x| x.span == span).map(|x| x.span))?;
    let line = s.src.text[..known.start as usize].rfind('\n').map_or(0, |i| i + 1);
    let text = s.src.text[line..].lines().next().unwrap_or("").trim().trim_end_matches('{').trim_end().to_string();
    Some(((text, comment(&s.src, known)), Some(known)))
}

/// The name itself within the noted expression. In calls, the name comes before the values.
fn exact(s: &Seen, span: Span, name: &str) -> Option<Span> {
    let text = &s.src.text[span.start as usize..span.end as usize];
    let toks = lexer::lex(&s.src.text, span.start as usize, span.start as usize + text.len()).ok()?;
    let hit = |t: &&Token| matches!(&t.tok, Tok::Name(n) if n == name);
    // For `a.f(x)`, looks for the name right before the parenthesis.
    let call = toks.windows(2).find(|w| hit(&&w[0]) && w[1].tok == Tok::Sym("(")).map(|w| w[0].span);
    call.or_else(|| toks.iter().find(hit).map(|t| t.span))
}

/// The `///` lines right above the definition
fn comment(src: &Source, decl: Span) -> Option<String> {
    let head = &src.text[..decl.start as usize];
    let head = &head[..head.rfind('\n')?];
    let mut lines: Vec<&str> = head.lines().rev().map_while(|l| l.trim().strip_prefix("///")).map(|l| l.trim()).collect();
    lines.reverse();
    if lines.is_empty() { None } else { Some(lines.join("\n")) }
}

/// The name at the given place. The cursor may also be right after the name.
fn word(text: &str, at: usize) -> Option<(&str, Span)> {
    let part = |c: char| c.is_alphanumeric() || c == '_';
    let a = at - text[..at].chars().rev().take_while(|c| part(*c)).map(|c| c.len_utf8()).sum::<usize>();
    let b = at + text[at..].chars().take_while(|c| part(*c)).map(|c| c.len_utf8()).sum::<usize>();
    if a == b { return None; }
    Some((&text[a..b], Span { start: a as u32, end: b as u32 }))
}

/// Is the cursor inside a comment or a text (outside the `{...}` that holds a value)?
fn in_text(text: &str, at: usize) -> bool {
    let line = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let (mut quote, mut depth, mut esc) = (false, vec![], false);
    let mut chars = text[line..at].chars().peekable();
    while let Some(c) = chars.next() {
        if esc { esc = false; continue; }
        match c {
            '\\' if quote => esc = true,
            '"' => quote = !quote,
            '{' if quote => { depth.push(0); quote = false; }
            '{' if !depth.is_empty() => *depth.last_mut().unwrap() += 1,
            '}' if !quote && !depth.is_empty() => if *depth.last().unwrap() == 0 { depth.pop(); quote = true; } else { *depth.last_mut().unwrap() -= 1; },
            '/' if !quote && chars.peek() == Some(&'/') => return true,
            _ => {}
        }
    }
    quote
}

/// The call the cursor is in: its name and which value it is at
fn open_call(text: &str, at: usize) -> Option<(&str, Span, usize)> {
    let toks = flat(&lexer::lex(text, 0, text.len()).ok()?);
    let mut stack: Vec<(Option<usize>, usize)> = vec![];
    for (i, t) in toks.iter().enumerate() {
        if t.span.end as usize > at { break; }
        match t.tok {
            Tok::Sym("(") => stack.push((i.checked_sub(1).filter(|j| matches!(toks[*j].tok, Tok::Name(_))), 0)),
            Tok::Sym("[" | "{") => stack.push((None, 0)),
            Tok::Sym(")" | "]" | "}") => { stack.pop(); }
            Tok::Sym(",") => if let Some(s) = stack.last_mut() { s.1 += 1; },
            _ => {}
        }
    }
    let (i, n) = stack.pop()?;
    let span = toks[i?].span;
    Some((&text[span.start as usize..span.end as usize], span, n))
}

/// Adds the tokens of the expressions inside texts as well.
fn flat(toks: &[Token]) -> Vec<Token> {
    toks.iter().flat_map(|t| match &t.tok {
        Tok::Str(ps) => ps.iter().flat_map(|p| match p { StrTok::Expr(e) => flat(e), _ => vec![] }).filter(|t| t.tok != Tok::Eof).collect(),
        _ => vec![t.clone()],
    }).collect()
}

fn closing(sig: &str) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in sig.char_indices() {
        match c { '(' => depth += 1, ')' => { depth -= 1; if depth == 0 { return Some(i); } } _ => {} }
    }
    None
}
fn split(s: &str) -> Vec<&str> {
    let (mut depth, mut from, mut out) = (0, 0, vec![]);
    for (i, c) in s.char_indices() {
        match c { '(' | '<' | '[' => depth += 1, ')' | ']' => depth -= 1, '>' if !s[..i].ends_with(['-', '=']) => depth -= 1, ',' if depth == 0 => { out.push(s[from..i].trim()); from = i + 1; } _ => {} }
    }
    out.push(s[from..].trim());
    out.retain(|p| !p.is_empty());
    out
}

fn symbols(s: &Seen) -> Value {
    let p = &s.loaded.modules[0].prog;
    let text = &s.src.text;
    let item = |name: &str, kind: u8, span: Span, kids: Vec<Value>| json!({"name": name, "kind": kind, "range": range(text, span), "selectionRange": range(text, span), "children": kids});
    let fun = |f: &FnDecl, kind| item(&f.name, kind, f.span, vec![]);
    let mut out: Vec<(u32, Value)> = vec![];
    for f in &p.fns { out.push((f.span.start, fun(f, 12))); }
    for t in &p.structs {
        let cases = t.cases.iter().flatten().map(|c| item(&c.name, 22, c.span, vec![]));
        let kids = t.fields.iter().map(|f| item(&f.name, 8, f.span, vec![])).chain(cases).chain(t.methods.iter().map(|f| fun(f, 6))).collect();
        out.push((t.span.start, item(&t.name, if t.cases.is_some() { 10 } else { 23 }, t.span, kids)));
    }
    for t in &p.traits { out.push((t.span.start, item(&t.name, 11, t.span, t.methods.iter().map(|m| fun(&m.decl, 6)).collect()))); }
    for c in &p.consts { out.push((c.span.start, item(&c.name, 14, c.span, vec![]))); }
    for t in &p.tests { out.push((t.span.start, item(&format!("test {}", t.name), 24, t.span, vec![]))); }
    out.sort_by_key(|o| o.0);
    Value::Array(out.into_iter().map(|o| o.1).collect())
}

// ---------------------------------------------------------------- positions and paths

/// LSP counts columns in UTF-16 units.
fn position(text: &str, at: usize) -> Value {
    let at = at.min(text.len());
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    json!({"line": text[..start].bytes().filter(|b| *b == b'\n').count(), "character": text[start..at].encode_utf16().count()})
}
fn range(text: &str, s: Span) -> Value { json!({"start": position(text, s.start as usize), "end": position(text, s.end as usize)}) }

fn offset(text: &str, p: &Value) -> usize {
    let (line, col) = (p["line"].as_u64().unwrap_or(0) as usize, p["character"].as_u64().unwrap_or(0) as usize);
    let start = if line == 0 { 0 } else { match text.bytes().enumerate().filter(|b| b.1 == b'\n').nth(line - 1) { Some((i, _)) => i + 1, None => return text.len() } };
    let mut n = 0;
    for (i, c) in text[start..].char_indices() {
        if n >= col || c == '\n' { return start + i; }
        n += c.len_utf16();
    }
    text.len()
}

/// If the file is in a subfolder, its imports may be written relative to one of the parent folders.
fn root_of(path: &str, text: &str, packs: &Vec<String>, exists: &dyn Fn(&Path) -> bool) -> PathBuf {
    let own = Path::new(path).parent().unwrap_or(Path::new("")).to_path_buf();
    let names: Vec<Vec<&str>> = text.lines().filter_map(|l| l.trim().strip_prefix("import ")).map(|l| l.split("//").next().unwrap().trim().split('.').collect()).filter(|n: &Vec<&str>| !packs.iter().any(|p| p == n[0])).collect();
    let has = |dir: &Path| names.iter().all(|n| exists(&n.iter().fold(dir.to_path_buf(), |p, n| p.join(n)).with_extension("kly")));
    let found = own.ancestors().take(6).find(|d| has(d)).map(|d| d.to_path_buf());
    found.unwrap_or(own)
}

fn same(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    if cfg!(windows) { s.to_lowercase() } else { s }
}

fn path_of(uri: &str) -> String {
    let Some(rest) = uri.strip_prefix("file://") else { return uri.to_string() };
    let mut out = vec![];
    let b = rest.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match (b[i], rest.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(v)) => { out.push(v); i += 3; }
            (c, _) => { out.push(c); i += 1; }
        }
    }
    let p = String::from_utf8_lossy(&out).into_owned();
    if !cfg!(windows) { return p; }
    // `/c:/folder` is a local path, `server/folder` is a network path.
    match p.strip_prefix('/') { Some(l) if l.chars().nth(1) == Some(':') => l.replace('/', "\\"), Some(_) => p, None => format!("\\\\{}", p.replace('/', "\\")) }
}

fn uri_of(path: &str) -> String {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.into()).to_string_lossy().replace('\\', "/");
    let mut out = String::from(if full.starts_with("//") { "file:" } else if full.starts_with('/') { "file://" } else { "file:///" });
    for b in full.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { out.push(b as char); } else { out.push_str(&format!("%{b:02X}")); }
    }
    out
}
