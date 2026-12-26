//! `sqlite`. Rows go through `Json` into the types of the program, the type of the target decides how a value is read.
use crate::json::Json;
use crate::native::{Get, Args, New, Obj, native};
use crate::runtime::{Desc, Kind, List, VALUE, arg, build_value, put_res};
use rusqlite::types::{Assign, Value, ValueRef};
use rusqlite::{Connection, Statement};
use std::sync::{Mutex, MutexGuard};

type Db = Mutex<Connection>;
fn get<'a>(d: &'a Db) -> MutexGuard<'a, Connection> { d.lock().unwrap_or_else(|e| e.into_inner()) }
fn bad(e: rusqlite::Error) -> String { match e { rusqlite::Error::SqlInputError { msg, sql, offset, .. } => format!("sqlite: {msg} in: {}", sql.get(offset.max(0) as usize..).unwrap_or(&sql).lines().next().unwrap_or("")), rusqlite::Error::SqliteFailure(_, Some(m)) => format!("sqlite: {m}"), e => format!("sqlite: {e}") } }

/// A value comes as json. Bytes start with 'x', see `rt_json_text`.
struct Param(Value);
impl Param {
    fn new(t: &str) -> Param {
        if let Some(h) = t.strip_prefix('x') { return Param(Value::Blob((0..h.len() / 2).filter_map(|i| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).ok()).collect())); }
        Param(match crate::json::parse(t) { Ok(j) => value(j, t), Err(_) => Value::Null })
    }
}
/// Lists and structs are stored as their json text.
fn value(j: Json, t: &str) -> Value {
    match j {
        Json::Null => Value::Null, Json::Bool(b) => Value::Integer(b as i64), Json::Str(s) => Value::Text(s),
        Json::Num(n) => n.parse().map(Value::Integer).unwrap_or_else(|_| Value::Real(n.parse().unwrap_or(0.0))),
        Json::List(_) | Json::Object(_) => Value::Text(t.into()),
    }
}
impl rusqlite::ToSql for Param { fn to_sql(&self, a: Assign) -> rusqlite::Result<()> { self.0.to_sql(a) } }

fn number(x: f64) -> Json { if x.is_finite() { Json::Num(format!("{x:?}")) } else { Json::Null } }
fn hexed(b: &[u8]) -> Json { Json::List(b.iter().map(|b| Json::Num(b.to_string())).collect()) }
unsafe fn cell(v: ValueRef, d: &Desc) -> Json { unsafe {
    let any = |v: ValueRef| match v {
        ValueRef::Null => Json::Null, ValueRef::Integer(n) => Json::Num(n.to_string()), ValueRef::Real(x) => number(x),
        ValueRef::Text(t) => Json::Str(String::from_utf8_lossy(t).into_owned()), ValueRef::Blob(b) => hexed(b),
    };
    match (&d.kind, v) {
        (Kind::Opt(e), v) if !matches!(v, ValueRef::Null) => cell(v, &**e),
        (Kind::Bool, ValueRef::Integer(n)) => Json::Bool(n != 0),
        // The counts and sums of a database are often whole numbers written as 3.0.
        (Kind::Int, ValueRef::Real(x)) if x.fract() == 0.0 && x.abs() < 9e15 => Json::Num((x as i64).to_string()),
        (Kind::Enum(n, _), v) if n == VALUE => any(v),
        (Kind::List(_) | Kind::Map(..) | Kind::Struct(..) | Kind::Tuple(_) | Kind::Enum(..), ValueRef::Text(t)) => { let t = String::from_utf8_lossy(t).into_owned(); crate::json::parse(&t).unwrap_or(Json::Str(t)) }
        (_, v) => any(v),
    }
} }

unsafe fn row(names: &[String], r: &rusqlite::Row, d: &Desc) -> Result<Json, String> { unsafe {
    let at = |i: usize| r.get_ref(i).map_err(bad);
    Ok(match &d.kind {
        Kind::Struct(_, fs, _) => {
            let mut o = vec![];
            for (i, n) in names.iter().enumerate() { 
                let Some((_, f)) = fs.iter().find(|f| f.0 == *n) else { continue };
                // An empty column counts as missing, so that the default of the field is used.
                match cell(at(i)?, &**f) { Json::Null => {} j => o.push((n.clone(), j)) }
            }
            Json::Object(o)
        }
        Kind::Map(_, v, _) => Json::Object(names.iter().enumerate().map(|(i, n)| Ok((n.clone(), cell(at(i)?, &**v)))).collect::<Result<_, String>>()?),
        Kind::Tuple(ts) => {
            if ts.len() != names.len() { return Err(format!("sqlite: the query gives {} columns, but {} are expected", names.len(), ts.len())); }
            Json::List(ts.iter().enumerate().map(|(i, t)| Ok(cell(at(i)?, &**t))).collect::<Result<_, String>>()?)
        }
        _ => {
            if names.len() != 1 { return Err(format!("sqlite: the query gives {} columns, but the type holds one value; use a struct or a tuple", names.len())); }
            cell(at(0)?, d)
        }
    })
} }

fn bind(s: &mut Statement, params: &[&str]) -> Result<(), String> {
    if s.parameter_count() != params.len() { return Err("sqlite: write values as {value} in the query, not as '?'".into()); }
    for (i, p) in params.iter().enumerate() { s.raw_bind_parameter(i + 1, Param::new(p)).map_err(bad)?; }
    Ok(())
}
unsafe fn read(db: &Db, sql: &str, params: &[&str], d: &Desc, one: bool) -> Result<Json, String> { unsafe {
    let db = get(db);
    let mut s = db.prepare_cached(sql).map_err(bad)?;
    let names: Vec<String> = s.column_names().into_iter().map(String::from).collect();
    bind(&mut s, params)?;
    let mut rows = s.raw_query();
    let item = match &d.kind { Kind::List(e) if !one => &**e, Kind::Opt(e) => &**e, _ => d };
    let mut out = vec![];
    while let Some(r) = rows.next().map_err(bad)? {
        let j = row(&names, r, item)?;
        if one { return Ok(j); }
        out.push(j);
    }
    if !one { return Ok(Json::List(out)); }
    if matches!(d.kind, Kind::Opt(_)) { Ok(Json::Null) } else { Err("sqlite: no row was found".into()) }
} }

pub extern "C" fn rt_sqlite_read(db: *const u64, s0: usize, s1: usize, s2: usize, params: *const List, one: i64, d: *const Desc, out: *mut u64) {
    let sql = arg(s0, s1, s2);
    crate::native::guard("sqlite", || unsafe {
        let (db, params) = (db as u64, params as u64);
        let (db, params) = (Obj::<Db>::get(&mut Args(&db)), Vec::<&str>::get(&mut Args(&params)));
        if let Err(e) = read(&db, sql.get(), &params, &*d, one != 0).and_then(|j| build_value(&j, d, out).map_err(|e| format!("sqlite: {e}"))) { put_res(out, Err(e), (*d).slots); }
    })
}

fn quoted(name: &str) -> String { format!("\"{}\"", name.replace('"', "\"\"")) }

native! { table:
    fn sqlite_open(path: &str) -> Result<New<Db>, String> {
        let db = Connection::open(path).map_err(bad)?;
        // Several programs can read while one writes, and wait for each other instead of failing.
        db.busy_timeout(std::time::Duration::from_secs(5)).map_err(bad)?;
        db.execute_batch("pragma journal_mode = wal; pragma synchronous = normal; pragma foreign_keys = on").map_err(bad)?;
        db.set_prepared_statement_cache_capacity(100);
        Ok(New(Mutex::new(db)))
    }
    fn sqlite_run(db: Obj<Db>, sql: &str, params: Vec<&str>) -> Result<i64, String> {
        let db = get(&db);
        let mut s = db.prepare_cached(sql).map_err(bad)?;
        bind(&mut s, &params)?;
        // A command that gives rows, such as "pragma", is run to its end.
        if s.column_count() > 0 { let mut r = s.raw_query(); while r.next().map_err(bad)?.is_some() {} return Ok(db.changes() as i64); }
        s.raw_execute().map(|n| n as i64).map_err(bad)
    }
    fn sqlite_batch(db: Obj<Db>, sql: &str) -> Result<(), String> { get(&db).execute_batch(sql).map_err(bad) }
    fn sqlite_insert(db: Obj<Db>, table: &str, row: &str) -> Result<i64, String> {
        let Ok(Json::Object(fields)) = crate::json::parse(row) else { return Err("sqlite: only a struct or a map can be inserted".into()) };
        let (mut names, mut values) = (vec![], vec![]);
        for (k, j) in fields {
            if matches!(j, Json::Null) { continue; }
            let text = if matches!(j, Json::List(_) | Json::Object(_)) { super::data::text(&j) } else { String::new() };
            names.push(quoted(&k));
            values.push(Param(value(j, &text)));
        }
        let marks = (1..=names.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(", ");
        let sql = if names.is_empty() { format!("insert into {} default values", quoted(table)) } else { format!("insert into {} ({}) values ({marks})", quoted(table), names.join(", ")) };
        let db = get(&db);
        db.prepare_cached(&sql).and_then(|mut s| s.execute(rusqlite::params_from_iter(values))).map_err(bad)?;
        Ok(db.last_insert_rowid())
    }
    fn sqlite_tables(db: Obj<Db>) -> Result<Vec<String>, String> {
        let db = get(&db);
        let mut s = db.prepare("select name from sqlite_schema where type = 'table' and name not like 'sqlite_%' order by name").map_err(bad)?;
        s.query_map([], |r| r.get(0)).and_then(|r| r.collect()).map_err(bad)
    }
}
crate::table! { symbols: rt_sqlite_read }
