//! `cli`: turns the program's arguments into the fields of a struct. The compiler writes the
//! names, descriptions and defaults of the fields into a text, the types come from the description
//! of the struct.
use crate::json::Json;
use crate::runtime::{ARGS, Desc, FILES, Kind, Str, List, arg, build_value, flush, put_res};

/// One field or one command: name, description, default as written in the code, does it have a default
#[derive(Clone)]
struct Item { name: String, help: String, default: String, optional: bool }
/// A struct, or an enum whose cases are commands. Commands hold their own fields.
#[derive(Clone)]
struct Spec { about: String, items: Vec<(Item, Spec)> }

/// Reads what `Lower::cli_spec` wrote: every part ends with \x1f, groups are between { and }.
fn read(t: &mut std::str::Split<char>) -> Spec {
    let mut next = || t.next().unwrap_or("").to_string();
    let about = next();
    let mut s = Spec { about, items: vec![] };
    while t.next() == Some("+") {
        let mut next = || t.next().unwrap_or("").to_string();
        let i = Item { name: next(), help: next(), default: next(), optional: next() == "1" };
        s.items.push((i, read(t)));
    }
    s
}

#[derive(PartialEq, Clone, Copy)]
enum Role { Flag, Option, Repeat, Place, Rest, Command }
fn role(i: &Item, d: &Desc) -> Role { unsafe {
    match &d.kind {
        Kind::Enum(_, cs) if cs.iter().any(|c| !c.fields.is_empty()) => Role::Command,
        Kind::Bool => Role::Flag,
        Kind::List(_) if i.optional => Role::Repeat,
        Kind::List(_) => Role::Rest,
        Kind::Opt(t) if matches!((**t).kind, Kind::Enum(_, ref cs) if cs.iter().any(|c| !c.fields.is_empty())) => Role::Command,
        Kind::Opt(_) => Role::Option,
        _ if i.optional => Role::Option,
        _ => Role::Place,
    }
} }

fn kind_name(d: &Desc) -> String { unsafe {
    match &d.kind {
        Kind::Int => "int".into(), Kind::Float => "number".into(), Kind::Byte => "0-255".into(), Kind::Str => "text".into(),
        Kind::Opt(t) | Kind::List(t) => kind_name(&**t),
        Kind::Enum(_, cs) => cs.iter().map(|c| dash(&c.name)).collect::<Vec<_>>().join("|"),
        _ => "value".into(),
    }
} }
fn dash(n: &str) -> String { n.replace('_', "-") }

fn value(d: &Desc, t: &str, name: &str) -> Result<Json, String> { unsafe {
    let bad = |want: String| Err(format!("{name} must be {want}, got \"{t}\""));
    match &d.kind {
        Kind::Str => Ok(Json::Str(t.into())),
        Kind::Int => t.parse::<i64>().map(|n| Json::Num(n.to_string())).or_else(|_| bad("a whole number".into())),
        Kind::Byte => t.parse::<u8>().map(|n| Json::Num(n.to_string())).or_else(|_| bad("a number from 0 to 255".into())),
        Kind::Float => match t.parse::<f64>() { Ok(v) if v.is_finite() => Ok(Json::Num(format!("{v}"))), _ => bad("a number".into()) },
        Kind::Bool => match t { "true" | "yes" | "1" => Ok(Json::Bool(true)), "false" | "no" | "0" => Ok(Json::Bool(false)), _ => bad("true or false".into()) },
        Kind::Opt(t2) | Kind::List(t2) => value(&**t2, t, name),
        Kind::Enum(_, cs) => match cs.iter().find(|c| dash(&c.name) == dash(t)) { Some(c) => Ok(Json::Str(c.name.clone())), None => bad(format!("one of: {}", cs.iter().map(|c| dash(&c.name)).collect::<Vec<_>>().join(", "))) },
        _ => Err(format!("{name} cannot be given on the command line")),
    }
} }

enum Stop { Help(String), Bad(String, String) }

/// The fields of a struct or of a command
fn fields(s: &Spec, ds: &[(&Item, &Desc)], prog: &str, args: &mut std::collections::VecDeque<String>) -> Result<Json, Stop> {
    let roles: Vec<Role> = ds.iter().map(|(i, d)| role(i, d)).collect();
    let short = shorts(ds, &roles);
    let bad = |e: String| Stop::Bad(e, usage(ds, &roles, prog));
    let mut got: Vec<Vec<Json>> = ds.iter().map(|_| vec![]).collect();
    let (mut raw, mut command) = (false, None);
    while let Some(a) = args.pop_front() {
        if !raw && a == "--" { raw = true; continue; }
        let number = a.len() > 1 && a[1..].starts_with(|c: char| c.is_ascii_digit() || c == '.');
        if raw || !a.starts_with('-') || a == "-" || number {
            let free = (0..ds.len()).find(|k| roles[*k] == Role::Rest || roles[*k] == Role::Place && got[*k].is_empty());
            if let Some(k) = free { got[k].push(value(ds[k].1, &a, &ds[k].0.name.to_uppercase()).map_err(bad)?); continue; }
            if let Some(k) = roles.iter().position(|r| *r == Role::Command) {
                args.push_front(a);
                command = Some((k, enumeration(&item_spec(s, ds[k].0).1, ds[k].1, prog, args)?));
                break;
            }
            return Err(bad(format!("\"{a}\" is one argument too many")));
        }
        if a == "--help" || a == "-h" { return Err(Stop::Help(help(s, ds, &roles, &short, prog))); }
        let (name, mut given) = match a.split_once('=') { Some((n, v)) => (n.to_string(), Some(v.to_string())), None => (a.clone(), None) };
        let find = |n: &str| ds.iter().zip(&roles).position(|((i, _), r)| matches!(r, Role::Flag | Role::Option | Role::Repeat) && dash(&i.name) == dash(n));
        let (k, on) = if let Some(n) = name.strip_prefix("--") {
            match (find(n), n.strip_prefix("no-").and_then(find)) {
                (Some(k), _) => (k, true),
                (None, Some(k)) if roles[k] == Role::Flag => (k, false),
                _ => return Err(bad(unknown(&name, ds, &roles))),
            }
        } else {
            let c = name[1..].chars().next().unwrap();
            let Some(k) = short.iter().position(|s| *s == Some(c)) else { return Err(bad(unknown(&format!("-{c}"), ds, &roles))) };
            let rest = &a[1 + c.len_utf8()..];
            given = None;
            if roles[k] == Role::Flag {
                // -abc is the same as -a -b -c.
                if !rest.is_empty() && !rest.starts_with('=') { args.push_front(format!("-{rest}")); } else if let Some(v) = rest.strip_prefix('=') { given = Some(v.into()); }
            } else if !rest.is_empty() { given = Some(rest.strip_prefix('=').unwrap_or(rest).into()); }
            (k, true)
        };
        let shown = format!("--{}", dash(&ds[k].0.name));
        let v = match (roles[k], given) {
            (Role::Flag, None) => Json::Bool(on),
            (_, Some(v)) => value(ds[k].1, &v, &shown).map_err(bad)?,
            (_, None) => { let v = args.pop_front().ok_or_else(|| bad(format!("{shown} needs a value")))?; value(ds[k].1, &v, &shown).map_err(bad)? }
        };
        if roles[k] != Role::Repeat { got[k].clear(); }
        got[k].push(v);
    }
    let mut out = vec![];
    for (k, (i, d)) in ds.iter().enumerate() {
        let vs = std::mem::take(&mut got[k]);
        let v = match roles[k] {
            Role::Rest | Role::Repeat if !vs.is_empty() => Json::List(vs),
            Role::Rest => return Err(bad(format!("{} is missing", i.name.to_uppercase()))),
            Role::Command => match command.take() {
                Some((c, v)) if c == k => v,
                _ if i.optional || matches!(d.kind, Kind::Opt(_)) => continue,
                _ => return Err(Stop::Help(help(s, ds, &roles, &short, prog))),
            },
            Role::Place if vs.is_empty() => return Err(bad(format!("{} is missing", i.name.to_uppercase()))),
            Role::Flag if vs.is_empty() && !i.optional => Json::Bool(false),
            // What was not written takes the default in the struct.
            _ => match vs.into_iter().next() { Some(v) => v, None => continue },
        };
        out.push((i.name.clone(), v));
    }
    Ok(Json::Object(out))
}
fn item_spec<'a>(s: &'a Spec, i: &Item) -> &'a (Item, Spec) { s.items.iter().find(|x| x.0.name == i.name).unwrap() }

/// The first letter is the short name, if no other option starts with it.
fn shorts(ds: &[(&Item, &Desc)], roles: &[Role]) -> Vec<Option<char>> {
    let mut out: Vec<Option<char>> = vec![];
    for ((i, _), r) in ds.iter().zip(roles) {
        let c = i.name.chars().next().filter(|c| matches!(r, Role::Flag | Role::Option | Role::Repeat) && *c != 'h' && !out.contains(&Some(*c)));
        out.push(c);
    }
    out
}
fn unknown(name: &str, ds: &[(&Item, &Desc)], roles: &[Role]) -> String {
    let near = ds.iter().zip(roles).filter(|(_, r)| matches!(r, Role::Flag | Role::Option | Role::Repeat)).map(|((i, _), _)| format!("--{}", dash(&i.name)))
        .map(|n| (crate::lower::distance(name, &n), n)).filter(|x| x.0 <= 2).min();
    format!("there is no option {name}{}", near.map_or(String::new(), |n| format!(", did you mean {}?", n.1)))
}

fn commands(d: &Desc) -> &[crate::runtime::Case] { match &d.kind { Kind::Enum(_, cs) => cs, Kind::Opt(t) => commands(unsafe { &**t }), _ => &[] } }
fn enumeration(s: &Spec, d: &Desc, prog: &str, args: &mut std::collections::VecDeque<String>) -> Result<Json, Stop> {
    let cs = commands(d);
    let list = || {
        let rows = s.items.iter().map(|(i, _)| (dash(&i.name), i.help.clone())).collect::<Vec<_>>();
        format!("{}Usage: {prog} COMMAND [options]\n\nCommands:\n{}\nHelp for one command: {prog} COMMAND --help", about(s), table(&rows))
    };
    let Some(name) = args.pop_front() else { return Err(Stop::Help(list())) };
    if name == "--help" || name == "-h" || name == "help" { return Err(Stop::Help(list())); }
    let Some(k) = cs.iter().position(|c| dash(&c.name) == dash(&name)) else {
        let near = cs.iter().map(|c| (crate::lower::distance(&name, &dash(&c.name)), dash(&c.name))).filter(|x| x.0 <= 2).min();
        return Err(Stop::Bad(format!("there is no command {name}{}", near.map_or(String::new(), |n| format!(", did you mean {}?", n.1))), format!("Usage: {prog} {}", cs.iter().map(|c| dash(&c.name)).collect::<Vec<_>>().join("|"))));
    };
    let (item, inner) = &s.items[k];
    // add(args: Add): the options of the command are the fields of the struct `Add`.
    let packed = match &cs[k].fields[..] { [(n, t)] => match unsafe { &(**t).kind } { Kind::Struct(_, fs, _) => Some((n, fs)), _ => None }, _ => None };
    if let Some((n, fs)) = packed {
        let inner = &inner.items[0].1;
        let ds: Vec<_> = inner.items.iter().zip(fs).map(|(i, f)| (&i.0, unsafe { &*f.1 })).collect();
        let got = fields_of(&item.help, inner, &ds, &format!("{prog} {}", dash(&item.name)), args)?;
        return Ok(Json::Object(vec![(cs[k].name.clone(), Json::Object(vec![(n.clone(), got)]))]));
    }
    let ds: Vec<_> = inner.items.iter().zip(&cs[k].fields).map(|(i, f)| (&i.0, unsafe { &*f.1 })).collect();
    let got = fields_of(&item.help, inner, &ds, &format!("{prog} {}", dash(&item.name)), args)?;
    Ok(if cs[k].fields.is_empty() { Json::Str(cs[k].name.clone()) } else { Json::Object(vec![(cs[k].name.clone(), got)]) })
}
/// The description above the command is shown for it, not the one above its struct.
fn fields_of(about: &str, inner: &Spec, ds: &[(&Item, &Desc)], prog: &str, args: &mut std::collections::VecDeque<String>) -> Result<Json, Stop> {
    fields(&Spec { about: about.into(), ..inner.clone() }, ds, prog, args)
}

fn about(s: &Spec) -> String { if s.about.is_empty() { String::new() } else { format!("{}\n\n", s.about) } }
fn usage(ds: &[(&Item, &Desc)], roles: &[Role], prog: &str) -> String {
    let mut out = format!("Usage: {prog}");
    for ((i, _), r) in ds.iter().zip(roles) { match r { Role::Place => out += &format!(" {}", i.name.to_uppercase()), Role::Rest => out += &format!(" {}...", i.name.to_uppercase()), _ => {} } }
    if roles.iter().any(|r| matches!(r, Role::Flag | Role::Option | Role::Repeat)) { out += " [options]"; }
    if roles.contains(&Role::Command) { out += " COMMAND"; }
    out
}
fn table(rows: &[(String, String)]) -> String {
    let w = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(0);
    rows.iter().map(|(a, b)| format!("  {a}{}  {b}", " ".repeat(w - a.chars().count())).trim_end().to_string() + "\n").collect()
}
fn help(s: &Spec, ds: &[(&Item, &Desc)], roles: &[Role], short: &[Option<char>], prog: &str) -> String {
    let mut out = format!("{}{}\n", about(s), usage(ds, roles, prog));
    let (mut places, mut options, mut cmds) = (vec![], vec![], vec![]);
    for (((i, d), r), c) in ds.iter().zip(roles).zip(short) {
        match r {
            Role::Place | Role::Rest => places.push((i.name.to_uppercase(), i.help.clone())),
            Role::Command => cmds.extend(item_spec(s, i).1.items.iter().map(|(i, _)| (dash(&i.name), i.help.clone()))),
            _ => {
                let kind = if *r == Role::Flag { String::new() } else { format!(" {}", kind_name(d)) };
                let default = if i.default.is_empty() || matches!(&*i.default, "false" | "none" | "[]" | "\"\"") { String::new() } else {
                    let shown = if matches!(d.kind, Kind::Enum(..)) { dash(i.default.rsplit('.').next().unwrap()) } else { i.default.trim_matches('"').to_string() };
                    format!("(default: {shown})")
                };
                let no = if *r == Role::Flag && i.default == "true" { "no-" } else { "" };
                let text = [i.help.as_str(), &if no.is_empty() { default } else { String::new() }].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join(" ");
                options.push((format!("{}--{no}{}{kind}", c.filter(|_| no.is_empty()).map_or("    ".to_string(), |c| format!("-{c}, ")), dash(&i.name)), text));
            }
        }
    }
    options.push(("-h, --help".into(), "Shows this text".into()));
    for (title, rows) in [("Arguments", places), ("Commands", cmds), ("Options", options)] { if !rows.is_empty() { out += &format!("\n{title}:\n{}", table(&rows)); } }
    out.trim_end().to_string()
}

fn parse(spec: &str, d: &Desc, args: Vec<String>) -> Result<Json, Stop> {
    let s = read(&mut spec.split('\x1f'));
    let prog = FILES.get().and_then(|f| f.first()).map(std::path::Path::new).and_then(|p| p.file_stem()).map_or("program".into(), |n| n.to_string_lossy().into_owned());
    let mut args = args.into();
    match &d.kind {
        Kind::Struct(_, fs, _) => fields(&s, &s.items.iter().zip(fs).map(|(i, f)| (&i.0, unsafe { &*f.1 })).collect::<Vec<_>>(), &prog, &mut args),
        _ => enumeration(&s, d, &prog, &mut args),
    }
}

/// `args` is null for the program's own arguments. Then mistakes and --help end the program.
pub extern "C" fn rt_cli_parse(s0: usize, s1: usize, s2: usize, args: *const List, d: *const Desc, out: *mut u64) {
    let own = args.is_null();
    let given = if own { ARGS.get().cloned().unwrap_or_default() } else { unsafe { std::slice::from_raw_parts((*args).data as *const Str, (*args).len as usize).iter().map(|s| s.get().to_string()).collect() } };
    let made = parse(arg(s0, s1, s2).get(), unsafe { &*d }, given);
    let slots = unsafe { (*d).slots };
    let text = match made {
        Ok(j) => match unsafe { build_value(&j, d, out) } { Ok(()) => return, Err(e) => Stop::Bad(e, String::new()) },
        Err(s) => s,
    };
    if !own { return unsafe { put_res(out, Err(match text { Stop::Help(t) => t, Stop::Bad(e, _) => e }), slots) }; }
    flush();
    match text {
        Stop::Help(t) => { println!("{t}"); std::process::exit(0) }
        Stop::Bad(e, usage) => { eprintln!("{e}\n{usage}\nFor help: --help"); std::process::exit(2) }
    }
}
crate::table! { symbols: rt_cli_parse }
