//! `kolay doc`: the description of the libraries and of the built-in types, taken from their `///` lines.
use crate::{ide, lower};

/// One line of the listing: how far it is indented, the signature and its description
struct Entry { inside: bool, text: String, doc: String }

fn entries(source: &str) -> Vec<Entry> {
    let (mut out, mut doc, mut shown): (Vec<Entry>, Vec<&str>, bool) = (vec![], vec![], false);
    for l in source.lines() {
        let t = l.trim();
        if let Some(d) = t.strip_prefix("///") { doc.push(d.trim()); continue; }
        let inside = l.starts_with("    ") && !l.starts_with("     ");
        let is_type = l.starts_with("pub struct ") || l.starts_with("pub enum ");
        if is_type { shown = true; } else if l == "}" { shown = false; }
        let member = inside && shown && (t.starts_with("fn ") || t.split_once(": ").is_some_and(|(n, _)| n.chars().all(|c| c.is_alphanumeric() || c == '_')));
        if l.starts_with("pub ") || member {
            // The body is left out, of a constant too.
            let text = t.trim_start_matches("pub ").split(" => ").next().unwrap();
            let text = if text.starts_with("const ") { text.split(" = ").next().unwrap().to_string() } else { text.trim_end_matches(" {").to_string() };
            if !(member && (text.ends_with("Native") || text.contains(": Native"))) { out.push(Entry { inside: member, text, doc: doc.join(" ") }); }
        }
        doc.clear();
    }
    out
}
/// The second comment line of a file and the ones after it are for the reader of the code.
fn about(source: &str) -> String {
    let head: Vec<&str> = source.lines().take_while(|l| l.starts_with("//") && !l.starts_with("///")).map(|l| l[2..].trim()).collect();
    let first = head.first().copied().unwrap_or("");
    let first = first.split_once("library: ").or(first.split_once("library, ")).map_or("", |x| x.1).replace(" It needs no import.", "");
    let mut c = first.chars();
    let first = c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect());
    [vec![first.as_str()], head[1.min(head.len())..].to_vec()].concat().into_iter().filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
}

const TYPES: &[&str] = &["str", "int", "float", "List", "Map", "Set", "Task", "Shared", "Channel", "Ptr"];

/// Name, description and contents. The empty name holds what can be called anywhere.
fn sections() -> Vec<(String, String, Vec<Entry>)> {
    let built = |owner: &str| ide::members(owner).into_iter().map(|(text, doc)| Entry { inside: false, text, doc: doc.into() }).collect::<Vec<_>>();
    let mut out = vec![("".to_string(), "Can be called anywhere.".to_string(), built(""))];
    for t in TYPES { out.push((t.to_string(), format!("What can be done with a value of type {t}, written as value.name(...)."), built(t))); }
    let mut libs: Vec<_> = lower::STD.iter().map(|(n, s)| (n.to_string(), about(s), entries(s))).collect();
    libs.push(("cli".into(), "Reads the program's arguments. The names, types and defaults of a struct's fields become the options, and the /// lines above them the help text.".into(), built("cli")));
    for (n, about) in [
        ("csv", "Reads and writes tables such as those of Excel. Files are read with fs.read first."),
        ("toml", "Reads and writes settings files into your own types."),
        ("yaml", "Reads and writes yaml, such as the settings of Docker and GitHub Actions."),
    ] { libs.push((n.into(), about.into(), built(n))); }
    match libs.iter_mut().find(|l| l.0 == "json") { Some(l) => l.2.splice(0..0, built("json")).for_each(drop), None => libs.push(("json".into(), "Reads and writes json.".into(), built("json"))) }
    libs.sort_by(|a, b| a.0.cmp(&b.0));
    out.extend(libs);
    out
}

/// The whole text, for the `docs` folder and for language models
fn markdown() -> String {
    let mut out = String::from("# The standard library\n\nThis file is written by `kolay doc --markdown`. None of the libraries need an `import`. `T!` can fail, `T?` can be missing, and values with `=` can be left out or given by name.\n");
    for (name, about, items) in sections() {
        out += &format!("\n## {}\n\n{about}\n\n```\n", if name.is_empty() { "Everywhere".into() } else { format!("`{name}`") });
        for e in items {
            let pad = if e.inside { "    " } else { "" };
            if !e.doc.is_empty() { out += &format!("{pad}// {}\n", e.doc); }
            let lib = !e.inside && !name.is_empty() && !TYPES.contains(&&*name);
            let (kind, rest) = e.text.split_once(' ').filter(|k| matches!(k.0, "fn" | "struct" | "enum" | "const")).unwrap_or(("", &e.text));
            out += &format!("{pad}{}{}{}{rest}\n", if e.inside || kind == "fn" { if e.inside && kind == "fn" { "." } else { "" } } else { kind }, if kind.is_empty() || kind == "fn" { "" } else if e.inside { "" } else { " " }, if lib { format!("{name}.") } else { String::new() });
        }
        out += "```\n";
    }
    out
}

pub fn run(args: &[String]) -> Result<(), String> {
    let mut out = String::new();
    let r = listing(args, &mut out);
    // The reading side may close early, as in `| head`.
    let _ = std::io::Write::write_all(&mut std::io::stdout(), out.as_bytes());
    r
}
fn listing(args: &[String], out: &mut String) -> Result<(), String> {
    macro_rules! say { ($($t:tt)*) => { { *out += &format!($($t)*); out.push('\n'); } } }
    if args.iter().any(|a| a == "--markdown") { *out = markdown(); return Ok(()); }
    let all = sections();
    let Some(want) = args.first() else {
        say!("Libraries, for details: kolay doc name");
        let w = all.iter().map(|s| s.0.len()).max().unwrap_or(0);
        for (n, a, _) in all.iter().filter(|s| !s.0.is_empty() && !TYPES.contains(&&*s.0)) { say!("  {n:w$}  {}", a.split(". ").next().unwrap().trim_end_matches('.')); }
        say!("Built-in types: {}", TYPES.join(", "));
        return Ok(());
    };
    // http, http.get or List.sort_by
    let (name, member) = want.split_once('.').map_or((want.as_str(), None), |(a, b)| (a, Some(b)));
    let Some((_, about, items)) = all.iter().find(|s| s.0 == name) else { return Err(format!("there is no library or built-in type named '{name}', 'kolay doc' lists them")) };
    let named = |e: &Entry| member.is_none_or(|m| e.text.split(' ').find(|w| !matches!(*w, "fn" | "struct" | "enum" | "const")).is_some_and(|w| ide::name_of(w) == m));
    if member.is_none() { say!("{name}: {about}"); }
    let mut found = false;
    for e in items.iter().filter(|e| named(e)) {
        found = true;
        let pad = if e.inside { "    " } else { "" };
        say!("\n{pad}{}", e.text);
        if !e.doc.is_empty() { say!("{pad}    {}", e.doc); }
    }
    if found { Ok(()) } else { Err(format!("'{name}' has nothing named '{}'", member.unwrap_or(""))) }
}
