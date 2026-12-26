//! The client side of `http`, and what the server needs besides answering: forms, cookies and files.
use crate::native::{Fields, New, Obj, Pairs, native};
use crate::net::{CONNECT, conn_text, merge, net_text, new_agent, reason};
use crate::runtime::{flush, io_text};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Component, Path};
use std::sync::Mutex;
use std::time::Duration;
use ureq::http::Request;
use ureq::{Agent, ResponseExt};

/// The largest size of a page that is kept in memory
const MAX_PAGE: u64 = 1 << 30;
type R<T> = Result<T, String>;

/// Connections are used again, but nothing else is shared: the cookies are deleted after every request.
struct Lent(Option<Agent>);
static FREE: Mutex<Vec<Agent>> = Mutex::new(Vec::new());
fn free() -> std::sync::MutexGuard<'static, Vec<Agent>> { FREE.lock().unwrap_or_else(|e| e.into_inner()) }
impl Lent { fn new() -> Lent { let a = free().pop(); Lent(Some(a.unwrap_or_else(new_agent))) } }
impl Drop for Lent { fn drop(&mut self) { if let Some(a) = self.0.take() { a.cookie_jar_lock().clear(); let mut f = free(); if f.len() < 32 { f.push(a); } } } }

pub fn kind_of(name: &str) -> &'static str {
    let ext = Path::new(name).extension().map_or(String::new(), |e| e.to_string_lossy().to_lowercase());
    match &*ext {
        "html" | "htm" => "text/html; charset=utf-8", "css" => "text/css; charset=utf-8", "js" | "mjs" => "text/javascript; charset=utf-8",
        "txt" | "md" | "log" => "text/plain; charset=utf-8", "csv" => "text/csv; charset=utf-8", "xml" => "application/xml", "json" | "map" => "application/json",
        "png" => "image/png", "jpg" | "jpeg" => "image/jpeg", "gif" => "image/gif", "webp" => "image/webp", "avif" => "image/avif", "svg" => "image/svg+xml", "ico" => "image/x-icon",
        "mp3" => "audio/mpeg", "wav" => "audio/wav", "ogg" => "audio/ogg", "mp4" => "video/mp4", "webm" => "video/webm",
        "pdf" => "application/pdf", "zip" => "application/zip", "gz" => "application/gzip", "wasm" => "application/wasm",
        "woff" => "font/woff", "woff2" => "font/woff2", "ttf" => "font/ttf", "otf" => "font/otf",
        _ => "application/octet-stream",
    }
}

type Upload<'a> = (&'a str, (&'a str, &'a [u8], &'a str));

fn multipart(form: &[(&str, &str)], files: &[Upload]) -> (String, Vec<u8>) {
    let mark = format!("kolay-{:016x}{:016x}", crate::runtime::random(), crate::runtime::random());
    let safe = |t: &str| t.replace('"', "%22").replace(['\r', '\n'], " ");
    let mut out = vec![];
    for (k, v) in form { out.extend_from_slice(format!("--{mark}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{v}\r\n", safe(k)).as_bytes()); }
    for (k, (name, data, kind)) in files {
        let kind = if kind.is_empty() { kind_of(name) } else { kind };
        out.extend_from_slice(format!("--{mark}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n", safe(k), safe(name), safe(kind)).as_bytes());
        out.extend_from_slice(data);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{mark}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={mark}"), out)
}

/// What a request is made of. The first part of the body that is filled is sent.
struct Ask<'a> { method: &'a str, url: String, headers: &'a [(&'a str, &'a str)], kind: String, body: Vec<u8>, timeout: f64, redirects: i64 }
type Answer = ureq::http::Response<ureq::Body>;

fn run(agent: &Agent, a: &Ask) -> Result<Answer, ureq::Error> {
    let method = a.method.to_uppercase();
    let mut r = Request::builder().method(&*method).uri(&*a.url);
    let has = |n: &str| a.headers.iter().any(|h| h.0.eq_ignore_ascii_case(n));
    if !a.kind.is_empty() && !has("content-type") { r = r.header("Content-Type", &*a.kind); }
    for (i, (k, v)) in a.headers.iter().enumerate() {
        // Big and small letters do not matter in these names. The request comes after the session and wins.
        if !a.headers[i + 1..].iter().any(|h| h.0.eq_ignore_ascii_case(k)) { r = r.header(*k, *v); }
    }
    let time = if a.timeout > 0.0 { Duration::try_from_secs_f64(a.timeout).ok() } else { None };
    // The options are the same for both kinds of requests, but their types are not.
    macro_rules! go { ($r:expr) => { agent.run(agent.configure_request($r).timeout_global(time).timeout_connect(Some(time.map_or(CONNECT, |t| t.min(CONNECT))))
        .max_redirects(a.redirects.clamp(0, 100) as u32).max_redirects_will_error(a.redirects > 0).allow_non_standard_methods(true).build()) } }
    if a.body.is_empty() && !matches!(&*method, "POST" | "PUT" | "PATCH") { go!(r.body(())?) } else { go!(r.body(&a.body[..])?) }
}
fn checked(url: &str) -> R<()> { if url.starts_with("http://") || url.starts_with("https://") { Ok(()) } else { Err(format!("{url}: the address must start with http:// or https://")) } }
fn headers(r: &Answer) -> Vec<(String, String)> { merge(r.headers().iter().map(|(k, v)| (k.as_str(), String::from_utf8_lossy(v.as_bytes()).into_owned()))) }
fn json_kind(json: &str) -> String { if json.is_empty() { "text/plain; charset=utf-8" } else { "application/json" }.into() }

/// Text goes to `body` and anything else to `data`.
fn text_or_data(b: Vec<u8>, kind: &str) -> (String, Vec<u8>) {
    let kind = kind.to_ascii_lowercase();
    let mut set = kind.split(';').filter_map(|p| p.trim().strip_prefix("charset=")).map(|c| c.trim_matches(['"', '\'']).to_string()).next();
    // Old pages tell their letters only inside the page.
    if set.is_none() && kind.contains("html") {
        let head = String::from_utf8_lossy(&b[..b.len().min(2048)]).to_ascii_lowercase();
        set = head.split_once("charset=").map(|(_, r)| r.trim_start_matches(['"', '\'']).split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_').next().unwrap_or("").to_string());
    }
    let is_text = kind.starts_with("text/") || set.is_some();
    if let Some(e) = set.and_then(|c| encoding_rs::Encoding::for_label(c.as_bytes())) { return (e.decode(&b).0.into_owned(), vec![]); }
    match String::from_utf8(b) {
        Ok(t) => (t, vec![]),
        Err(e) if is_text => (encoding_rs::WINDOWS_1252.decode(e.as_bytes()).0.into_owned(), vec![]),
        Err(e) => (String::new(), e.into_bytes()),
    }
}

type Page = (String, i64, Pairs, Vec<u8>, String);
fn page(mut r: Answer) -> Result<Page, ureq::Error> {
    let b = r.body_mut().with_config().limit(MAX_PAGE).read_to_vec()?;
    let hs = headers(&r);
    let kind = hs.iter().find(|h| h.0 == "content-type").map_or("", |h| &h.1);
    let (body, data) = text_or_data(b, kind);
    Ok((body, r.status().as_u16() as i64, Pairs(hs), data, r.get_uri().to_string()))
}

/// A form with files, or a form with text fields only
fn parts(kind: &str, body: &[u8]) -> (Vec<(String, String)>, Vec<(String, (String, Vec<u8>, String))>) {
    let (mut fields, mut files) = (vec![], vec![]);
    let low = kind.to_ascii_lowercase();
    if low.starts_with("application/x-www-form-urlencoded") { return (url::form_urlencoded::parse(body).into_owned().collect(), files); }
    let Some(mark) = low.starts_with("multipart/form-data").then(|| kind.split(';').find_map(|p| p.trim().strip_prefix("boundary="))).flatten() else { return (fields, files) };
    let mark = format!("--{}", mark.trim_matches('"')).into_bytes();
    let find = |from: usize, what: &[u8]| body[from..].windows(what.len()).position(|w| w == what).map(|i| from + i);
    let Some(mut at) = find(0, &mark) else { return (fields, files) };
    loop {
        at += mark.len();
        if body[at..].starts_with(b"--") { break; }
        let Some(head) = find(at, b"\r\n\r\n") else { break };
        let end = [b"\r\n", &mark[..]].concat();
        let Some(stop) = find(head + 2, &end) else { break };
        let info = String::from_utf8_lossy(&body[at..head]).into_owned();
        let data = body[(head + 4).min(stop)..stop].to_vec();
        let line = |n: &str| info.lines().find(|l| l.to_ascii_lowercase().starts_with(n)).unwrap_or("").to_string();
        let place = line("content-disposition:");
        let value = |n: &str| place.split(';').find_map(|p| p.trim().strip_prefix(n)).map(|v| v.trim_matches('"').replace("%22", "\""));
        if let Some(name) = value("name=") {
            match value("filename=") {
                // Only the last part of the name is used, a browser could send a whole path.
                Some(f) => files.push((name, (f.rsplit(['/', '\\']).next().unwrap().to_string(), data, line("content-type:").split_once(':').map_or(String::new(), |l| l.1.trim().into())))),
                None => fields.push((name, String::from_utf8_lossy(&data).into_owned())),
            }
        }
        at = stop + 2;
    }
    (fields, files)
}

struct Lines { from: BufReader<Box<dyn Read + Send + Sync>>, url: String }

native! { table:
    fn http_agent(proxy: &str, trust: &str, own: &str) -> New<Agent> { New(crate::net::agent_with(proxy, trust, own).unwrap_or_else(|e| crate::runtime::die(&format!("program stopped: http.session: {e}"), 0))) }
    fn http_jar(a: Obj<Agent>) -> Pairs { Pairs(a.cookie_jar_lock().iter().map(|c| (c.name().to_string(), percent_encoding::percent_decode_str(c.value()).decode_utf8_lossy().into_owned())).collect()) }
    fn http_send(agent: Option<Obj<Agent>>, what: (&str, &str, Fields, Fields), body: (&str, &str, Fields, &[u8], Vec<Upload>), how: (f64, i64, i64)) -> R<Page> {
        let ((method, url, headers, params), (text, json, form, data, files), (timeout, redirects, retries)) = (what, body, how);
        checked(url)?;
        flush();
        let (kind, body) = if !files.is_empty() { multipart(&form.0, &files) }
            else if !form.0.is_empty() { ("application/x-www-form-urlencoded".into(), super::url::query(&form.0).into_bytes()) }
            else if !json.is_empty() { (json_kind(json), json.into()) }
            else if !data.is_empty() { ("application/octet-stream".into(), data.to_vec()) }
            else { (if text.is_empty() { String::new() } else { json_kind("") }, text.into()) };
        let ask = Ask { method, url: super::url::with_query(url, &params.0), headers: &headers.0, kind, body, timeout, redirects };
        let lent = agent.is_none().then(Lent::new);
        let agent = agent.as_ref().map_or_else(|| lent.as_ref().unwrap().0.as_ref().unwrap(), |a| a.0);
        let mut wait = 0.5;
        for left in (0..=retries.max(0)).rev() {
            let r = run(agent, &ask);
            let busy = match &r {
                Ok(r) => matches!(r.status().as_u16(), 408 | 429 | 500 | 502 | 503 | 504),
                Err(e) => matches!(e, ureq::Error::Io(_) | ureq::Error::Timeout(_) | ureq::Error::ConnectionFailed | ureq::Error::HostNotFound),
            };
            if left == 0 || !busy { return r.and_then(page).map_err(|e| format!("{url}: {}", net_text(&e))); }
            // The site may tell how long to wait.
            let asked = r.ok().and_then(|r| r.headers().get("retry-after")?.to_str().ok()?.trim().parse::<f64>().ok());
            std::thread::sleep(Duration::from_secs_f64(asked.unwrap_or(wait).clamp(0.0, 60.0)));
            wait *= 2.0;
        }
        unreachable!()
    }
    fn http_download(url: &str, path: &str, headers: Fields, timeout: f64) -> R<i64> {
        checked(url)?;
        flush();
        let lent = Lent::new();
        let ask = Ask { method: "GET", url: url.into(), headers: &headers.0, kind: String::new(), body: vec![], timeout, redirects: 10 };
        let r = run(lent.0.as_ref().unwrap(), &ask).map_err(|e| format!("{url}: {}", net_text(&e)))?;
        let status = r.status().as_u16() as i64;
        if status >= 400 { return Err(format!("{url}: the site answered {status} {}", reason(status))); }
        // An unfinished download never takes the place of the file.
        let part = format!("{path}.part");
        let bad = |e: std::io::Error| format!("cannot write {path}: {}", io_text(&e));
        let mut out = std::io::BufWriter::new(std::fs::File::create(&part).map_err(bad)?);
        let (mut from, mut buf, mut size) = (r.into_body().into_reader(), vec![0; 64 << 10], 0);
        let done = loop {
            match from.read(&mut buf) {
                Ok(0) => break out.flush().map_err(bad),
                Ok(n) => { if let Err(e) = out.write_all(&buf[..n]) { break Err(bad(e)); } size += n as i64; }
                Err(e) => break Err(format!("{url}: {}", conn_text(&e))),
            }
        };
        drop(out);
        let done = done.and_then(|_| std::fs::rename(&part, path).map_err(bad));
        if done.is_err() { let _ = std::fs::remove_file(&part); }
        done.map(|_| size)
    }
    fn http_open(what: (&str, &str, Fields), body: &str, json: &str, timeout: f64) -> R<(New<Mutex<Lines>>, Page)> {
        let (method, url, hs) = what;
        checked(url)?;
        flush();
        let text = if json.is_empty() { body } else { json };
        let ask = Ask { method, url: url.into(), headers: &hs.0, kind: if text.is_empty() { String::new() } else { json_kind(json) }, body: text.into(), timeout, redirects: 10 };
        let r = run(&new_agent(), &ask).map_err(|e| format!("{url}: {}", net_text(&e)))?;
        let page = (String::new(), r.status().as_u16() as i64, Pairs(headers(&r)), vec![], r.get_uri().to_string());
        Ok((New(Mutex::new(Lines { from: BufReader::new(Box::new(r.into_body().into_reader())), url: url.into() })), page))
    }
    fn http_line(r: Obj<Mutex<Lines>>) -> R<Option<String>> {
        let mut r = r.lock().unwrap_or_else(|e| e.into_inner());
        flush();
        let mut line = vec![];
        let n = r.from.read_until(b'\n', &mut line).map_err(|e| format!("{}: {}", r.url, conn_text(&e)))?;
        Ok((n > 0).then(|| String::from_utf8_lossy(&line).trim_end_matches(['\n', '\r']).to_string()))
    }
    fn http_reason(status: i64) -> &'static str { reason(status) }
    fn http_basic(user: &str, password: &str) -> String { format!("Basic {}", super::text::base64(format!("{user}:{password}").as_bytes())) }

    fn http_form(kind: &str, body: &[u8]) -> Pairs { Pairs(parts(kind, body).0) }
    fn http_form_files(kind: &str, body: &[u8]) -> Vec<(String, (String, Vec<u8>, String))> { parts(kind, body).1 }
    fn http_cookies(header: &str) -> Pairs { Pairs(header.split("; ").filter_map(|c| c.trim().split_once('=')).map(|(k, v)| (k.to_string(), percent_encoding::percent_decode_str(v).decode_utf8_lossy().into_owned())).collect()) }
    fn http_cookie(name: &str, value: &str, days: i64, secure: bool) -> String {
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)) { crate::runtime::die(&format!("program stopped: {name:?} cannot be the name of a cookie"), 0) }
        let age = if days > 0 { format!("; Max-Age={}", days.saturating_mul(86400)) } else { String::new() };
        // Scripts in the page cannot read it, and other sites cannot send it.
        format!("{name}={}; Path=/; HttpOnly; SameSite=Lax{age}{}", super::url::encode(value), if secure { "; Secure" } else { "" })
    }
    fn http_static(dir: &str, path: &str) -> Page {
        let missing = || ("not found".to_string(), 404, Pairs(vec![]), vec![], String::new());
        let want = Path::new(path.trim_start_matches('/'));
        // Only plain names are accepted: no '..', no other disk, and no hidden file such as .env.
        if path.contains(['\\', ':', '\0']) || !want.components().all(|c| matches!(c, Component::Normal(n) if !n.to_string_lossy().starts_with('.'))) { return missing(); }
        let mut file = Path::new(dir).join(want);
        if file.is_dir() { file.push("index.html"); }
        // A link inside the folder may point outside.
        let inside = match (file.canonicalize(), Path::new(dir).canonicalize()) { (Ok(f), Ok(d)) => f.starts_with(d), _ => false };
        let Some(data) = (inside && file.is_file()).then(|| std::fs::read(&file).ok()).flatten() else { return missing() };
        let kind = kind_of(&file.to_string_lossy()).to_string();
        let empty = data.is_empty();
        (String::new(), 200, Pairs(vec![("Content-Type".into(), kind)]), if empty { vec![] } else { data }, String::new())
    }
}
