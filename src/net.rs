//! `http`: sending requests, and a small server.
use crate::runtime::*;
use std::cell::RefCell;
use crate::libs::wire::{Listener, Wire};
use std::io::{Read, Write};
use std::net::Shutdown;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const MAX_HEAD: usize = 64 << 10;
const MAX_BODY: usize = 10 << 20;
const WAIT: Duration = Duration::from_secs(30);
const IDLE: Duration = Duration::from_secs(15);
const MAX_CLIENTS: usize = 1000;

// ---------------------------------------------------------------- sending requests

/// How long opening the connection may take
pub const CONNECT: Duration = Duration::from_secs(20);

pub fn new_agent() -> ureq::Agent { agent_with("", "", "").expect("the default settings are valid") }
/// `proxy`: an address, "none", or empty for the settings of the system. `trust` and `own` are PEM texts: whom to trust instead of the usual, and who we are.
pub fn agent_with(proxy: &str, trust: &str, own: &str) -> Result<ureq::Agent, String> {
    use ureq::tls::{ClientCert, PemItem, RootCerts, parse_pem};
    // The other provider needs a C compiler and CMake.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    // The operating system decides on the certificates.
    let mut tls = ureq::tls::TlsConfig::builder().root_certs(RootCerts::PlatformVerifier);
    let read = |t: &str| parse_pem(t.as_bytes()).collect::<Result<Vec<_>, _>>().map_err(|e| format!("invalid certificate: {e}"));
    if !trust.is_empty() {
        let certs: Vec<_> = read(trust)?.into_iter().filter_map(|i| match i { PemItem::Certificate(c) => Some(c), _ => None }).collect();
        if certs.is_empty() { return Err("'trust' holds no certificate, it must be the text of a PEM file".into()); }
        tls = tls.root_certs(RootCerts::new_with_certs(&certs));
    }
    if !own.is_empty() {
        let (mut certs, mut key) = (vec![], None);
        for i in read(own)? { match i { PemItem::Certificate(c) => certs.push(c), PemItem::PrivateKey(k) => key = Some(k), _ => {} } }
        let (false, Some(key)) = (certs.is_empty(), key) else { return Err("'certificate' must hold the certificate and its private key, as the text of a PEM file".into()) };
        tls = tls.client_cert(Some(ClientCert::new_with_certs(&certs, key)));
    }
    let mut config = ureq::Agent::config_builder();
    match proxy {
        "" => {}
        "none" => config = config.proxy(None),
        p => config = config.proxy(Some(ureq::Proxy::new(p).map_err(|_| format!("invalid proxy address {p:?}, it is written like \"http://host:8080\" or \"socks5://user:password@host:1080\""))?)),
    }
    Ok(config.http_status_as_error(false).timeout_global(Some(WAIT)).tls_config(tls.build()).user_agent(concat!("kolay/", env!("CARGO_PKG_VERSION"))).build().into())
}
fn agent() -> &'static ureq::Agent { static AGENT: OnceLock<ureq::Agent> = OnceLock::new(); AGENT.get_or_init(new_agent) }

/// Downloads a file, returns the status code and the bytes.
pub fn download(url: &str, limit: u64) -> Result<(u16, Vec<u8>), String> {
    let mut r = agent().get(url).call().map_err(|e| net_text(&e))?;
    let body = r.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| net_text(&e))?;
    Ok((r.status().as_u16(), body))
}

/// Asks the package site with the key of an account. Without `body` it only reads. The key is never sent on to another address.
pub fn with_key(url: &str, key: &str, body: Option<&[u8]>) -> Result<(u16, Vec<u8>), String> {
    let key = format!("Bearer {key}");
    let r = match body {
        None => agent().get(url).config().max_redirects(0).build().header("Authorization", &key).call(),
        Some(b) => agent().post(url).config().max_redirects(0).timeout_global(Some(Duration::from_secs(300))).build().header("Authorization", &key).content_type("application/gzip").send(b),
    };
    let mut r = r.map_err(|e| net_text(&e))?;
    let body = r.body_mut().with_config().limit(1 << 20).read_to_vec().map_err(|e| net_text(&e))?;
    Ok((r.status().as_u16(), body))
}

/// Makes the names lower case and joins those with the same name with commas.
pub fn merge<'a>(hs: impl Iterator<Item = (&'a str, String)>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for (k, v) in hs {
        let k = k.to_ascii_lowercase();
        match out.iter_mut().find(|o| o.0 == k) { Some(o) => { o.1.push_str(", "); o.1.push_str(&v) } None => out.push((k, v)) }
    }
    out
}

pub fn net_text(e: &ureq::Error) -> String {
    match e {
        ureq::Error::HostNotFound => "no site was found at this address".into(),
        ureq::Error::ConnectionFailed => "could not connect".into(),
        ureq::Error::Timeout(_) => "no response, timed out".into(),
        ureq::Error::TooManyRedirects => "the site keeps redirecting".into(),
        ureq::Error::BodyExceedsLimit(_) => "the response is too large".into(),
        ureq::Error::BadUri(_) => "invalid address".into(),
        ureq::Error::Io(e) => conn_text(e),
        e => e.to_string(),
    }
}
pub fn conn_text(e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    // An unknown host has no kind of its own, and Windows describes it in the language of the system.
    if matches!(e.raw_os_error(), Some(11001..=11004) if cfg!(windows)) || e.to_string().starts_with("failed to lookup address") { return "no site was found at this address".into(); }
    match e.kind() {
        ConnectionRefused => "the connection was refused".into(),
        ConnectionReset | ConnectionAborted | UnexpectedEof => "the connection was cut off".into(),
        TimedOut | WouldBlock => "no response, timed out".into(),
        AddrInUse => "this port is in use by another program".into(),
        PermissionDenied => "no permission to use this port".into(),
        _ => e.to_string(),
    }
}

/// `map`: the description of Map<str, str>
unsafe fn put_map(items: &[(String, String)], map: *const Desc) -> u64 {
    let m = rt_map_new();
    for (k, v) in items {
        let (mut k, v) = (Str::new(k.clone()), Str::new(v.clone()));
        rt_map_set(m, &raw mut k as *mut u64, &raw const v as *const u64, map);
    }
    m as u64
}

// ---------------------------------------------------------------- server

struct Req { method: String, path: String, params: Vec<(String, String)>, headers: Vec<(String, String)>, body: Vec<u8> }
struct Resp { status: i64, headers: Vec<(String, String)>, body: Vec<u8> }

thread_local! {
    static REQ: RefCell<Option<Req>> = const { RefCell::new(None) };
    static RESP: RefCell<Option<Resp>> = const { RefCell::new(None) };
    static CONN: RefCell<Option<Arc<Wire>>> = const { RefCell::new(None) };
}
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static CRASHED: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy)]
struct Handler(*const u64);
// Stored functions do not change what they captured, so they can be called at the same time.
unsafe impl Send for Handler {}

/// Returns only if the port could not be opened.
pub extern "C" fn rt_http_serve(h0: usize, h1: usize, h2: usize, port: i64, c0: usize, c1: usize, c2: usize, f: *const u64, out: *mut u64) {
    let (host, certificate) = (arg(h0, h1, h2), arg(c0, c1, c2));
    flush();
    let e = match Listener::open(host.get(), port, certificate.get()) { Ok(l) => serve(l, Handler(f)), Err(e) => e };
    unsafe { put_res(out, Err(e), 0) }
}

fn serve(l: Listener, f: Handler) -> ! {
    loop {
        let Ok(c) = l.accept() else { std::thread::sleep(Duration::from_millis(10)); continue };
        while ACTIVE.load(Ordering::Relaxed) >= MAX_CLIENTS { std::thread::sleep(Duration::from_millis(2)); }
        ACTIVE.fetch_add(1, Ordering::Relaxed);
        let run = move || {
            let f = f;
            mark_stack(crate::tasks::STACK);
            ON_DIE.set(Some(crashed));
            client(c, f);
            ACTIVE.fetch_sub(1, Ordering::Relaxed);
        };
        if std::thread::Builder::new().stack_size(crate::tasks::STACK).spawn(run).is_err() { ACTIVE.fetch_sub(1, Ordering::Relaxed); }
    }
}

/// The code handling this request stopped. The browser is told, other requests go on.
fn crashed() {
    CONN.with(|c| if let Some(c) = &*c.borrow() {
        let _ = (&**c).write_all(&plain(500, "server error", true, false));
        c.close();
    });
    ACTIVE.fetch_sub(1, Ordering::Relaxed);
    if CRASHED.fetch_add(1, Ordering::Relaxed) > 1000 { eprintln!("program stopped: more than 1000 requests ended with an error"); std::process::exit(1) }
}

fn client(c: Wire, f: Handler) {
    c.wait_send(WAIT);
    let own = Arc::new(c);
    CONN.set(Some(own.clone()));
    let mut c = &*own;
    let mut buf = vec![];
    loop {
        let (req, keep) = match read_request(c, &mut buf) {
            Ok(Some(r)) => r,
            Ok(None) => return,
            Err((status, text)) => {
                let _ = c.write_all(&plain(status, text, true, false));
                // Closing while there is unread data can cause the response to be lost.
                c.end(Shutdown::Write);
                c.wait(0.5);
                let mut waste = [0; 4096];
                for _ in 0..64 { if !matches!(c.read(&mut waste), Ok(n) if n > 0) { break; } }
                return;
            }
        };
        // HEAD is a GET whose body is not sent, the program does not have to tell them apart.
        let head = req.method == "HEAD";
        let req = if head { Req { method: "GET".into(), ..req } } else { req };
        REQ.set(Some(req));
        let code = unsafe { std::mem::transmute::<u64, extern "C" fn(usize, *const u64)>(*f.0.add(1)) };
        code(limit(), f.0);
        flush();
        let bytes = match RESP.take() { Some(r) => answer(r, !keep, head), None => plain(500, "no response", !keep, head) };
        if c.write_all(&bytes).is_err() || !keep { return; }
    }
}

type Refuse = (u16, &'static str);

/// `None` if the connection is closed. `buf` may hold the start of the next request.
fn read_request(c: &Wire, buf: &mut Vec<u8>) -> Result<Option<(Req, bool)>, Refuse> {
    let mut until = Instant::now() + if buf.is_empty() { IDLE } else { WAIT };
    let more = |buf: &mut Vec<u8>, until: Instant| -> Result<bool, Refuse> {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() { return Err((408, "the request is too slow")); }
        c.wait(left.as_secs_f64());
        let mut part = [0; 8192];
        match { c }.read(&mut part) { Ok(0) | Err(_) => Ok(false), Ok(n) => { buf.extend_from_slice(&part[..n]); Ok(true) } }
    };
    let (size, version, method, target, raw) = loop {
        let mut hs = [httparse::EMPTY_HEADER; 100];
        let mut r = httparse::Request::new(&mut hs);
        match r.parse(buf) {
            Ok(httparse::Status::Complete(n)) => {
                let raw: Vec<(String, String)> = r.headers.iter().map(|h| (h.name.to_ascii_lowercase(), String::from_utf8_lossy(h.value).into_owned())).collect();
                break (n, r.version.unwrap(), r.method.unwrap().to_string(), r.path.unwrap().to_string(), raw);
            }
            Ok(_) if buf.len() > MAX_HEAD => return Err((431, "the request headers are too long")),
            Err(httparse::Error::TooManyHeaders) => return Err((431, "the request headers are too long")),
            Err(_) => return Err((400, "the request could not be understood")),
            Ok(_) => {}
        }
        let first = buf.is_empty();
        if !more(buf, until)? { return Ok(None); }
        if first { until = Instant::now() + WAIT; }
    };
    buf.drain(..size);
    let all = |n: &str| raw.iter().filter(|h| h.0 == n).map(|h| h.1.trim()).collect::<Vec<_>>();
    let (lens, codings) = (all("content-length"), all("transfer-encoding"));
    // If it is unclear where the body ends, the request is refused.
    if lens.len() > 1 || codings.len() > 1 || !lens.is_empty() && !codings.is_empty() { return Err((400, "the body length is ambiguous")); }
    if version == 1 && all("host").len() != 1 { return Err((400, "the Host header is missing")); }
    let until = Instant::now() + WAIT;
    if all("expect").iter().any(|v| v.eq_ignore_ascii_case("100-continue")) { let _ = { c }.write_all(b"HTTP/1.1 100 Continue\r\n\r\n"); }
    const CUT: Refuse = (400, "the request ended too early");
    let mut body = vec![];
    if let Some(l) = lens.first() {
        let n = l.bytes().all(|b| b.is_ascii_digit()).then(|| l.parse::<usize>().ok()).flatten().ok_or((400, "invalid body length"))?;
        if n > MAX_BODY { return Err((413, "the body is too large")); }
        while buf.len() < n { if !more(buf, until)? { return Err(CUT); } }
        body = buf.drain(..n).collect();
    } else if let Some(t) = codings.first() {
        if !t.eq_ignore_ascii_case("chunked") { return Err((501, "this transfer encoding is not supported")); }
        loop {
            let (at, n) = match httparse::parse_chunk_size(buf) {
                Ok(httparse::Status::Complete(x)) => x,
                Ok(_) if buf.len() < 1024 => { if !more(buf, until)? { return Err(CUT); } continue; }
                _ => return Err((400, "the body could not be understood")),
            };
            if n > (MAX_BODY - body.len()) as u64 { return Err((413, "the body is too large")); }
            let end = at + n as usize;
            // After the last chunk there may be extra headers up to an empty line.
            while buf.len() < end + 2 { if !more(buf, until)? { return Err(CUT); } }
            if n == 0 {
                buf.drain(..at);
                loop {
                    if buf.starts_with(b"\r\n") { buf.drain(..2); break; }
                    match buf.windows(2).position(|w| w == b"\r\n") {
                        Some(p) => { buf.drain(..p + 2); }
                        None if buf.len() > MAX_HEAD => return Err((431, "the request headers are too long")),
                        None => if !more(buf, until)? { return Err(CUT); },
                    }
                }
                break;
            }
            if &buf[end..end + 2] != b"\r\n" { return Err((400, "the body could not be understood")); }
            body.extend_from_slice(&buf[at..end]);
            buf.drain(..end + 2);
        }
    }
    let connection = all("connection").join(",").to_ascii_lowercase();
    let keep = if version == 1 { !connection.contains("close") } else { connection.contains("keep-alive") };
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let mut params: Vec<(String, String)> = vec![];
    for p in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = p.split_once('=').unwrap_or((p, ""));
        params.push((decode(k, true), decode(v, true)));
    }
    let path = decode(path, false);
    let headers = merge(raw.iter().map(|(k, v)| (k.as_str(), v.clone())));
    Ok(Some((Req { method, path, params, headers, body }, keep)))
}

/// Converts forms such as `%C3%A7` to letters.
fn decode(s: &str, plus: bool) -> String {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    let hex = |c: Option<&u8>| c.and_then(|c| (*c as char).to_digit(16));
    while i < b.len() {
        match (b[i], hex(b.get(i + 1)), hex(b.get(i + 2))) {
            (b'%', Some(h), Some(l)) => { out.push((h * 16 + l) as u8); i += 2; }
            (b'+', ..) if plus => out.push(b' '),
            (c, ..) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn plain(status: u16, text: &str, close: bool, head: bool) -> Vec<u8> { answer(Resp { status: status as i64, headers: vec![], body: text.as_bytes().to_vec() }, close, head) }

fn answer(r: Resp, close: bool, head: bool) -> Vec<u8> {
    let token = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
    // A header with a line end could sneak other headers into the response.
    let bad = r.headers.iter().find(|(k, v)| !token(k) || v.chars().any(|c| c.is_control() && c != '\t' && !(c == '\n' && k.eq_ignore_ascii_case("set-cookie"))));
    if bad.is_some() || !(200..=599).contains(&r.status) {
        match bad { Some((k, _)) => eprintln!("http: header '{}' is invalid, sent 500 instead", k.escape_debug()), None => eprintln!("http: {} is not a valid status code, sent 500 instead", r.status) }
        return plain(500, "server error", close, head);
    }
    let mut out = format!("HTTP/1.1 {} {}\r\n", r.status, reason(r.status)).into_bytes();
    let mut put = |k: &str, v: &str| out.extend_from_slice(format!("{k}: {v}\r\n").as_bytes());
    let has = |n: &str| r.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(n));
    if !has("content-type") { put("Content-Type", "text/plain; charset=utf-8"); }
    if !has("x-content-type-options") { put("X-Content-Type-Options", "nosniff"); }
    for (k, v) in &r.headers {
        if ["content-length", "transfer-encoding", "connection"].iter().any(|n| k.eq_ignore_ascii_case(n)) { continue; }
        // Several cookies are written as several headers.
        for v in v.split('\n') { put(k, v); }
    }
    let empty = matches!(r.status, 204 | 304);
    if !empty { put("Content-Length", &r.body.len().to_string()); }
    if close { put("Connection", "close"); }
    out.extend_from_slice(b"\r\n");
    if !head && !empty { out.extend_from_slice(&r.body); }
    out
}

pub fn reason(s: i64) -> &'static str {
    match s {
        200 => "OK", 201 => "Created", 202 => "Accepted", 204 => "No Content", 301 => "Moved Permanently", 302 => "Found", 303 => "See Other", 304 => "Not Modified",
        400 => "Bad Request", 401 => "Unauthorized", 403 => "Forbidden", 404 => "Not Found", 405 => "Method Not Allowed", 408 => "Request Timeout", 409 => "Conflict",
        413 => "Content Too Large", 422 => "Unprocessable Content", 429 => "Too Many Requests", 431 => "Request Header Fields Too Large", 500 => "Internal Server Error", 501 => "Not Implemented", 503 => "Service Unavailable",
        _ => "Status",
    }
}

/// The request of this thread: method, path, query, headers, body as text or else as bytes
pub extern "C" fn rt_http_request(map: *const Desc, out: *mut u64) {
    let r = REQ.take().expect("no request");
    unsafe {
        *(out as *mut Str) = Str::new(r.method);
        *(out.add(3) as *mut Str) = Str::new(r.path);
        *out.add(6) = put_map(&r.params, map);
        *out.add(7) = put_map(&r.headers, map);
        let (text, data) = match String::from_utf8(r.body) { Ok(t) => (t, vec![]), Err(e) => (String::new(), e.into_bytes()) };
        *(out.add(8) as *mut Str) = Str::new(text);
        *out.add(11) = crate::native::put_list(data) as u64;
    }
}
pub extern "C" fn rt_http_answer(b0: usize, b1: usize, b2: usize, status: i64, headers: *const Map, data: *const List) {
    let headers = unsafe { map_pairs(headers) }.into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let data = unsafe { std::slice::from_raw_parts((*data).data as *const u8, (*data).len as usize) };
    RESP.set(Some(Resp { status, headers, body: if data.is_empty() { arg(b0, b1, b2).get().as_bytes() } else { data }.to_vec() }));
}
pub extern "C" fn rt_http_log(s0: usize, s1: usize, s2: usize) { eprintln!("http: {}", arg(s0, s1, s2).get()) }

crate::table! { symbols: rt_http_serve rt_http_request rt_http_answer rt_http_log }
