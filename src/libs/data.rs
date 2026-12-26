//! `csv`, `toml` and `yaml`. All of them go through `Json`, so that types are filled and written in one place.
use crate::json::{Json, quote};
use crate::runtime::{Desc, Kind, Str, arg, build_value, put_res, write_json};
use std::collections::HashMap;

pub const CSV: i64 = 0;
pub const TOML: i64 = 1;
pub const YAML: i64 = 2;

pub extern "C" fn rt_data_parse(s0: usize, s1: usize, s2: usize, t0: usize, t1: usize, t2: usize, form: i64, d: *const Desc, out: *mut u64) {
    let (text, sep) = (arg(s0, s1, s2), arg(t0, t1, t2));
    crate::native::guard("parse", || unsafe {
        let name = ["csv", "toml", "yaml"][form as usize];
        let j = match form { CSV => read_csv(text.get(), sep.get(), &*d), TOML => read_toml(text.get()), _ => read_yaml(text.get()) };
        if let Err(e) = j.and_then(|j| build_value(&j, d, out)) { put_res(out, Err(format!("{name}: {e}")), (*d).slots); }
    })
}

pub extern "C" fn rt_data_text(p: *const u64, t0: usize, t1: usize, t2: usize, form: i64, d: *const Desc, out: *mut Str) {
    let sep = arg(t0, t1, t2);
    crate::native::guard("stringify", || unsafe {
        let mut s = String::new();
        write_json(&mut s, p, d, None);
        let j = crate::json::parse(&s).unwrap_or(Json::Null);
        *out = Str::new(match form {
            CSV => { let names = match &(*d).kind { Kind::List(e) => match &(**e).kind { Kind::Struct(_, fs, _) => fs.iter().map(|f| f.0.clone()).collect(), _ => vec![] }, _ => vec![] }; write_csv(&j, sep.get(), names) }
            TOML => match to_toml(&j) { Some(toml::Value::Table(t)) => toml::to_string_pretty(&t).unwrap_or_default(), _ => String::new() },
            _ => { let mut o = String::new(); write_yaml(&mut o, &j, 0, false); if !o.ends_with('\n') { o.push('\n'); } o }
        });
    })
}

// ---------------------------------------------------------------- csv

fn separator(t: &str) -> Result<u8, String> { match t.as_bytes() { [b] if b.is_ascii() => Ok(*b), _ => Err(format!("the separator must be one simple character, not {t:?}")) } }

/// What a cell becomes depends on the type it goes to. `None`: the cell is empty and the default counts.
unsafe fn cell(t: &str, d: &Desc) -> Result<Option<Json>, String> { unsafe {
    let trimmed = t.trim();
    let bad = |what: &str| Err(format!("expected {what}, found {t:?}"));
    Ok(Some(match &d.kind {
        Kind::Str => Json::Str(t.into()),
        Kind::Opt(_) if trimmed.is_empty() => Json::Null,
        Kind::Opt(e) => return cell(t, &**e),
        _ if trimmed.is_empty() => return Ok(None),
        Kind::Int => match trimmed.parse::<i64>() { Ok(n) => Json::Num(n.to_string()), Err(_) => return bad("int") },
        Kind::Byte => match trimmed.parse::<u8>() { Ok(n) => Json::Num(n.to_string()), Err(_) => return bad("byte") },
        Kind::Float => match trimmed.parse::<f64>() { Ok(n) if n.is_finite() => Json::Num(trimmed.into()), _ => return bad("float") },
        Kind::Bool => match &*trimmed.to_lowercase() { "true" | "yes" | "1" => Json::Bool(true), "false" | "no" | "0" => Json::Bool(false), _ => return bad("bool") },
        Kind::Enum(n, _) if n == crate::runtime::VALUE => guess(t),
        Kind::Enum(_, cs) if cs.iter().any(|c| c.name == trimmed) => Json::Str(trimmed.into()),
        // Lists and the like are written as json inside the cell.
        _ => match crate::json::parse(t) { Ok(j) => j, Err(_) => return bad("json") },
    }))
} }
fn guess(t: &str) -> Json {
    match t { "true" => Json::Bool(true), "false" => Json::Bool(false), "" => Json::Null, _ if t.parse::<i64>().is_ok() || t.parse::<f64>().is_ok_and(|x| x.is_finite()) => number(t), _ => Json::Str(t.into()) }
}
/// Numbers such as "007" are not json numbers and stay texts, they are usually codes.
fn number(t: &str) -> Json { match crate::json::parse(t) { Ok(n @ Json::Num(_)) => n, _ => Json::Str(t.into()) } }

unsafe fn read_csv(text: &str, sep: &str, d: &Desc) -> Result<Json, String> { unsafe {
    let Kind::List(item) = &d.kind else { return Err("the target must be a list".into()) };
    let item = &**item;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let named = matches!(item.kind, Kind::Struct(..) | Kind::Map(..));
    let mut r = csv::ReaderBuilder::new().delimiter(separator(sep)?).has_headers(false).flexible(true).from_reader(text.as_bytes());
    let (mut out, mut head): (Vec<Json>, Option<Vec<String>>) = (vec![], None);
    for row in r.records() {
        let row = row.map_err(|e| e.to_string())?;
        let line = row.position().map_or(0, |p| p.line());
        if named && head.is_none() { head = Some(row.iter().map(|c| c.trim().to_string()).collect()); continue; }
        let at = |name: &str, e: String| format!("line {line}: {name}: {e}");
        out.push(match &item.kind {
            Kind::Struct(_, fs, _) => {
                let mut o = vec![];
                for (name, c) in head.as_ref().unwrap().iter().zip(row.iter()) {
                    let Some((_, f)) = fs.iter().find(|f| f.0 == *name) else { continue };
                    if let Some(j) = cell(c, &**f).map_err(|e| at(name, e))? { o.push((name.clone(), j)); }
                }
                Json::Object(o)
            }
            Kind::Map(_, v, _) => {
                let mut o = vec![];
                for (name, c) in head.as_ref().unwrap().iter().zip(row.iter()) { o.push((name.clone(), cell(c, &**v).map_err(|e| at(name, e))?.unwrap_or(Json::Null))); }
                Json::Object(o)
            }
            Kind::List(v) => Json::List(row.iter().enumerate().map(|(i, c)| cell(c, &**v).map(|j| j.unwrap_or(Json::Null)).map_err(|e| at(&format!("column {}", i + 1), e))).collect::<Result<_, _>>()?),
            Kind::Tuple(ts) => {
                if ts.len() != row.len() { return Err(format!("line {line}: expected {} columns, found {}", ts.len(), row.len())); }
                Json::List(row.iter().zip(ts).enumerate().map(|(i, (c, t))| cell(c, &**t).map(|j| j.unwrap_or(Json::Null)).map_err(|e| at(&format!("column {}", i + 1), e))).collect::<Result<_, _>>()?)
            }
            _ => return Err("the rows can be read into structs, maps, lists or tuples".into()),
        });
    }
    Ok(Json::List(out))
} }

fn write_csv(j: &Json, sep: &str, names: Vec<String>) -> String {
    let Json::List(rows) = j else { return String::new() };
    let sep = separator(sep).unwrap_or_else(|e| crate::runtime::die(&format!("program stopped: csv: {e}"), 0));
    let mut w = csv::WriterBuilder::new().delimiter(sep).flexible(true).from_writer(vec![]);
    let text = |j: Option<&Json>| match j { None | Some(Json::Null) => String::new(), Some(Json::Str(s)) => s.clone(), Some(j) => { let mut t = String::new(); json_text(&mut t, j); t } };
    let mut head = names;
    for r in rows { if let Json::Object(o) = r { for (k, _) in o { if !head.contains(k) { head.push(k.clone()); } } } }
    if !head.is_empty() { let _ = w.write_record(&head); }
    for r in rows {
        let _ = match r {
            Json::Object(o) => { let by: HashMap<&str, &Json> = o.iter().map(|(k, v)| (&**k, v)).collect(); w.write_record(head.iter().map(|h| text(by.get(&**h).copied()))) }
            Json::List(v) => w.write_record(v.iter().map(|c| text(Some(c)))),
            j => w.write_record([text(Some(j))]),
        };
    }
    String::from_utf8(w.into_inner().unwrap_or_default()).unwrap_or_default()
}
fn json_text(out: &mut String, j: &Json) {
    match j {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Num(n) => out.push_str(n),
        Json::Str(s) => quote(out, s),
        Json::List(v) => { out.push('['); for (i, j) in v.iter().enumerate() { if i > 0 { out.push(','); } json_text(out, j); } out.push(']'); }
        Json::Object(v) => { out.push('{'); for (i, (k, j)) in v.iter().enumerate() { if i > 0 { out.push(','); } quote(out, k); out.push(':'); json_text(out, j); } out.push('}'); }
    }
}

// ---------------------------------------------------------------- toml

fn read_toml(text: &str) -> Result<Json, String> {
    fn json(v: toml::Value) -> Json {
        use toml::Value::*;
        match v {
            String(s) => Json::Str(s), Integer(n) => Json::Num(n.to_string()), Float(x) => Json::Num(x.to_string()), Boolean(b) => Json::Bool(b), Datetime(d) => Json::Str(d.to_string()),
            Array(v) => Json::List(v.into_iter().map(json).collect()), Table(t) => Json::Object(t.into_iter().map(|(k, v)| (k, json(v))).collect()),
        }
    }
    let t: toml::Table = text.parse().map_err(|e: toml::de::Error| {
        let line = e.span().map_or(1, |s| text[..s.start.min(text.len())].matches('\n').count() + 1);
        format!("line {line}: {}", e.message().replace('\n', ", "))
    })?;
    Ok(json(toml::Value::Table(t)))
}
/// TOML has no null, such values are left out.
fn to_toml(j: &Json) -> Option<toml::Value> {
    use toml::Value;
    Some(match j {
        Json::Null => return None,
        Json::Bool(b) => Value::Boolean(*b),
        Json::Num(n) => n.parse().map(Value::Integer).unwrap_or_else(|_| Value::Float(n.parse().unwrap_or(0.0))),
        Json::Str(s) => Value::String(s.clone()),
        Json::List(v) => Value::Array(v.iter().filter_map(to_toml).collect()),
        Json::Object(v) => Value::Table(v.iter().filter_map(|(k, j)| Some((k.clone(), to_toml(j)?))).collect()),
    })
}

// ---------------------------------------------------------------- yaml

fn size(j: &Json) -> usize { match j { Json::List(v) => 1 + v.iter().map(size).sum::<usize>(), Json::Object(v) => 1 + v.iter().map(|x| 1 + size(&x.1)).sum::<usize>(), _ => 1 } }
fn copy(j: &Json) -> Json {
    match j { Json::Null => Json::Null, Json::Bool(b) => Json::Bool(*b), Json::Num(n) => Json::Num(n.clone()), Json::Str(s) => Json::Str(s.clone()), Json::List(v) => Json::List(v.iter().map(copy).collect()), Json::Object(v) => Json::Object(v.iter().map(|(k, j)| (k.clone(), copy(j))).collect()) }
}
fn plain(t: &str) -> Json {
    match t {
        "" | "~" | "null" | "Null" | "NULL" => Json::Null,
        "true" | "True" | "TRUE" => Json::Bool(true),
        "false" | "False" | "FALSE" => Json::Bool(false),
        _ => {
            for (p, base) in [("0x", 16), ("0o", 8)] { if let Some(n) = t.strip_prefix(p).and_then(|h| i64::from_str_radix(h, base).ok()) { return Json::Num(n.to_string()); } }
            number(t.strip_prefix('+').unwrap_or(t))
        }
    }
}

/// The parts of a list or map that is not finished: for a map, the name whose value comes next.
struct Open { json: Json, name: Option<String>, anchor: usize }
fn read_yaml(text: &str) -> Result<Json, String> {
    use yaml_rust2::{Event, parser::Parser, scanner::TScalarStyle};
    let mut p = Parser::new_from_str(text);
    let (mut open, mut anchors): (Vec<Open>, HashMap<usize, Json>) = (vec![], HashMap::new());
    let mut result = None;
    // An alias can repeat a repetition, a few lines would become gigabytes.
    let mut left = 10_000_000usize;
    loop {
        let (e, at) = p.next_token().map_err(|e| format!("line {}: {}", e.marker().line(), e.info()))?;
        let fail = |m: &str| Err(format!("line {}: {m}", at.line()));
        let repeated = matches!(e, Event::Alias(_));
        let (mut done, anchor) = match e {
            Event::StreamEnd => break,
            Event::DocumentStart if result.is_some() => return fail("a second document, only one is expected"),
            Event::SequenceStart(a, _) | Event::MappingStart(a, _) => {
                if open.len() > 200 { return fail("the data is nested too deeply"); }
                open.push(Open { json: if matches!(e, Event::SequenceStart(..)) { Json::List(vec![]) } else { Json::Object(vec![]) }, name: None, anchor: a });
                continue;
            }
            Event::SequenceEnd | Event::MappingEnd => { let o = open.pop().unwrap(); (o.json, o.anchor) }
            Event::Scalar(t, style, a, tag) => {
                let text = style != TScalarStyle::Plain || tag.is_some_and(|t| t.suffix == "str");
                (if text { Json::Str(t) } else { plain(&t) }, a)
            }
            Event::Alias(a) => match anchors.get(&a) { Some(j) => (copy(j), 0), None => return fail("this name is not known yet") },
            _ => continue,
        };
        if repeated || anchor > 0 {
            let s = size(&done);
            if s > left { return fail("the data becomes too large"); }
            left -= s;
        }
        if anchor > 0 { anchors.insert(anchor, copy(&done)); }
        match open.last_mut() {
            None => result = Some(done),
            Some(Open { json: Json::List(v), .. }) => v.push(done),
            Some(Open { json: Json::Object(v), name, .. }) => match name.take() {
                None => *name = Some(match done { Json::Str(s) | Json::Num(s) => s, Json::Bool(b) => b.to_string(), Json::Null => "null".into(), _ => return fail("the name of a value must be a text") }),
                // "<<" takes over the values of another map, those written here win.
                Some(k) if k == "<<" => {
                    let from = match &mut done { Json::List(l) => std::mem::take(l), _ => vec![done] };
                    for j in from { if let Json::Object(o) = j { for (k, j) in o { if !v.iter().any(|x| x.0 == k) { v.push((k, j)); } } } }
                }
                Some(k) => { if let Some(old) = v.iter_mut().find(|x| x.0 == k) { old.1 = done } else { v.push((k, done)) } }
            },
            _ => unreachable!("only lists and maps are open"),
        }
    }
    Ok(result.unwrap_or(Json::Null))
}

fn yaml_str(out: &mut String, s: &str) {
    let simple = s.chars().next().is_some_and(|c| c.is_alphabetic() || c == '/' || c == '_') && !s.ends_with([' ', ':']) && !s.contains(": ") && !s.contains(" #") && !s.chars().any(char::is_control)
        && matches!(plain(s), Json::Str(_)) && !matches!(&*s.to_lowercase(), "yes" | "no" | "on" | "off" | "y" | "n");
    if simple { out.push_str(s) } else { quote(out, s) }
}
/// `inline`: the text before it ends with "- ", so the first line needs no indent.
fn write_yaml(out: &mut String, j: &Json, depth: usize, inline: bool) {
    let pad = "  ".repeat(depth);
    let item = |out: &mut String, i: usize| if i > 0 || !inline { out.push_str(&pad) };
    match j {
        Json::Object(v) if !v.is_empty() => for (i, (k, j)) in v.iter().enumerate() {
            item(out, i);
            yaml_str(out, k);
            out.push(':');
            match j {
                Json::Object(x) if !x.is_empty() => { out.push('\n'); write_yaml(out, j, depth + 1, false); }
                Json::List(x) if !x.is_empty() => { out.push('\n'); write_yaml(out, j, depth + 1, false); }
                _ => { out.push(' '); write_yaml(out, j, 0, true); out.push('\n'); }
            }
        },
        Json::List(v) if !v.is_empty() => for (i, j) in v.iter().enumerate() {
            item(out, i);
            out.push_str("- ");
            write_yaml(out, j, depth + 1, true);
            if !out.ends_with('\n') { out.push('\n'); }
        },
        Json::Object(_) => out.push_str("{}"),
        Json::List(_) => out.push_str("[]"),
        Json::Str(s) => yaml_str(out, s),
        j => json_text(out, j),
    }
}
crate::table! { symbols: rt_data_parse rt_data_text }
pub fn text(j: &Json) -> String { let mut out = String::new(); json_text(&mut out, j); out }
