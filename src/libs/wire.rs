//! `net` and `ws`, and the connections under them. One thread can read while another one writes.
use crate::native::{Fields, New, Obj, native};
use crate::net::conn_text;
use crate::runtime::flush;
use std::io::{self, BufRead, BufReader, Read, Write};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use std::net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

type R<T> = Result<T, String>;
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

/// A connection to another computer, or to a program on this one through a file (Unix)
enum Sock { Tcp(TcpStream), #[cfg(unix)] Unix(UnixStream) }
/// Does the same with both kinds of socket.
macro_rules! both { ($s:expr, $x:ident => $e:expr) => { match $s { Sock::Tcp($x) => $e, #[cfg(unix)] Sock::Unix($x) => $e } } }
impl Read for &Sock { fn read(&mut self, b: &mut [u8]) -> io::Result<usize> { both!(self, s => { let mut s = s; s.read(b) }) } }
impl Write for &Sock {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> { both!(self, s => { let mut s = s; s.write(b) }) }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

/// The encryption of a connection. `at` is locked only for a moment, never while waiting for the other side.
/// `rest` was received but not decrypted yet, because the program first has to read what came before it.
struct Tls { at: Mutex<rustls::Connection>, rest: Mutex<Vec<u8>>, greeting: Mutex<()>, greeted: AtomicBool, sending: Mutex<()> }
/// A connection, encrypted or not
pub struct Wire { sock: Sock, tls: OnceLock<Tls>, wait: Mutex<Option<Duration>>, peer: Option<std::net::SocketAddr> }

/// The certificates in a PEM text
fn certificates(pem: &str) -> R<Vec<CertificateDer<'static>>> { CertificateDer::pem_slice_iter(pem.as_bytes()).collect::<Result<_, _>>().map_err(|e| format!("invalid certificate: {e}")) }
#[allow(deprecated)]
fn ring() -> Arc<rustls::crypto::CryptoProvider> { Arc::new(rustls::crypto::ring::default_provider()) }

/// `trust` replaces the certificates that the system knows.
fn client_config(trust: &str) -> R<Arc<rustls::ClientConfig>> {
    use rustls_platform_verifier::BuilderVerifierExt;
    static USUAL: OnceLock<R<Arc<rustls::ClientConfig>>> = OnceLock::new();
    let start = || rustls::ClientConfig::builder_with_provider(ring()).with_safe_default_protocol_versions().map_err(|e| e.to_string());
    if trust.is_empty() { return USUAL.get_or_init(|| Ok(Arc::new(start()?.with_platform_verifier().map_err(|e| e.to_string())?.with_no_client_auth()))).clone(); }
    let mut known = rustls::RootCertStore::empty();
    for c in certificates(trust)? { known.add(c).map_err(|e| format!("invalid certificate: {e}"))?; }
    if known.is_empty() { return Err("'trust' holds no certificate, it must be the text of a PEM file".into()); }
    Ok(Arc::new(start()?.with_root_certificates(known).with_no_client_auth()))
}
/// `certificate` holds the certificate and its private key.
fn server_config(certificate: &str) -> R<Arc<rustls::ServerConfig>> {
    let (certs, key) = (certificates(certificate)?, PrivateKeyDer::from_pem_slice(certificate.as_bytes()));
    let (false, Ok(key)) = (certs.is_empty(), key) else { return Err("'certificate' must hold the certificate and its private key, as the text of a PEM file".into()) };
    let start = rustls::ServerConfig::builder_with_provider(ring()).with_safe_default_protocol_versions().map_err(|e| e.to_string())?;
    start.with_no_client_auth().with_single_cert(certs, key).map(Arc::new).map_err(|e| format!("invalid certificate: {e}"))
}

impl Wire {
    #[allow(irrefutable_let_patterns)]
    fn new(sock: Sock, tls: Option<rustls::Connection>) -> Wire {
        if let Sock::Tcp(s) = &sock { let _ = s.set_nodelay(true); }
        let peer = match &sock { Sock::Tcp(s) => s.peer_addr().ok(), #[cfg(unix)] Sock::Unix(_) => None };
        let w = Wire { sock, peer, tls: OnceLock::new(), wait: Mutex::new(None) };
        if let Some(c) = tls { w.secure(c); }
        w
    }
    fn secure(&self, c: rustls::Connection) -> bool { self.tls.set(Tls { at: Mutex::new(c), rest: Mutex::new(vec![]), greeting: Mutex::new(()), greeted: AtomicBool::new(false), sending: Mutex::new(()) }).is_ok() }
    pub fn connect(host: &str, port: i64, tls: bool, trust: &str, timeout: f64) -> R<Wire> {
        let bad = |e: String| format!("{host}:{port}: {e}");
        let wait = Duration::from_secs_f64(timeout.clamp(0.001, 1e6));
        let p = u16::try_from(port).map_err(|_| bad("the port must be between 0 and 65535".into()))?;
        let config = if tls || !trust.is_empty() { Some(client_config(trust).map_err(bad)?) } else { None };
        let mut last = "the address was not found".to_string();
        for a in (host, p).to_socket_addrs().map_err(|_| bad(last.clone()))? {
            match TcpStream::connect_timeout(&a, wait) {
                Err(e) => last = conn_text(&e),
                Ok(sock) => {
                    let Some(config) = &config else { return Ok(Wire::new(Sock::Tcp(sock), None)) };
                    let w = Wire::new(Sock::Tcp(sock), None);
                    w.wait(timeout.max(0.001));
                    w.encrypt(host, config.clone()).map_err(bad)?;
                    w.wait(0.0);
                    return Ok(w);
                }
            }
        }
        Err(bad(last))
    }
    /// From here on everything is encrypted, and the other side has shown that it is `host`.
    fn encrypt(&self, host: &str, config: Arc<rustls::ClientConfig>) -> R<()> {
        let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|_| "this is not a valid name for an encrypted connection")?;
        let c = rustls::ClientConnection::new(config, name).map_err(|e| e.to_string())?;
        if !self.secure(c.into()) { return Err("the connection is already encrypted".into()); }
        self.greet().map_err(|e| conn_text(&e))
    }
    #[cfg(unix)]
    fn connect_file(path: &str) -> R<Wire> { UnixStream::connect(path).map(|s| Wire::new(Sock::Unix(s), None)).map_err(|e| format!("{path}: {}", conn_text(&e))) }
    #[cfg(not(unix))]
    fn connect_file(path: &str) -> R<Wire> { Err(format!("{path}: {NO_FILES}")) }

    /// How long reading may wait, 0 is without end.
    pub fn wait(&self, seconds: f64) {
        let t = (seconds > 0.0).then(|| Duration::from_secs_f64(seconds.clamp(0.001, 1e6)));
        *lock(&self.wait) = t;
        both!(&self.sock, s => { let _ = s.set_read_timeout(t); });
    }
    /// How long sending may wait for a side that does not read
    pub fn wait_send(&self, t: Duration) { both!(&self.sock, s => { let _ = s.set_write_timeout(Some(t)); }) }
    pub fn end(&self, how: Shutdown) {
        if let Some(t) = self.tls.get() && let Ok(_turn) = t.sending.try_lock() { lock(&t.at).send_close_notify(); let _ = self.pass_on(t); }
        both!(&self.sock, s => { let _ = s.shutdown(how); });
    }
    pub fn close(&self) { self.end(Shutdown::Both) }
    /// The other side. It is asked for when the connection opens, because the system forgets it when the other side is gone.
    fn peer(&self) -> Option<std::net::SocketAddr> { self.peer }

    /// Sends what the encryption has ready. The caller holds `sending`, so the pieces keep their order.
    fn pass_on(&self, t: &Tls) -> io::Result<()> {
        let mut out = vec![];
        { let mut c = lock(&t.at); while c.wants_write() { c.write_tls(&mut out)?; } }
        if out.is_empty() { Ok(()) } else { (&self.sock).write_all(&out) }
    }
    /// Waits for data and decrypts it. Gives false at the end of the connection.
    fn take_in(&self, t: &Tls) -> io::Result<bool> {
        let mut raw = std::mem::take(&mut *lock(&t.rest));
        if raw.is_empty() {
            raw.resize(16 << 10, 0);
            let n = (&self.sock).read(&mut raw)?;
            raw.truncate(n);
        }
        let mut rest = &raw[..];
        let mut c = lock(&t.at);
        loop {
            c.read_tls(&mut rest)?;
            let ready = match c.process_new_packets() {
                Ok(s) => s.plaintext_bytes_to_read() > 0,
                Err(e) => {
                    // The other side is told why.
                    drop(c);
                    if let Ok(_turn) = t.sending.try_lock() { let _ = self.pass_on(t); }
                    return Err(io::Error::other(e));
                }
            };
            if rest.is_empty() { return Ok(!raw.is_empty()); }
            if ready { *lock(&t.rest) = rest.to_vec(); return Ok(true); }
        }
    }
    /// Agrees on the encryption. A server does this at the first use, so that a slow visitor does not hold up the others.
    fn greet(&self) -> io::Result<()> {
        let Some(t) = self.tls.get() else { return Ok(()) };
        if t.greeted.load(Ordering::Acquire) { return Ok(()); }
        let _turn = lock(&t.greeting);
        let own = *lock(&self.wait);
        if own.is_none() { self.wait(30.0); }
        let done = loop {
            { let _turn = lock(&t.sending); if let Err(e) = self.pass_on(t) { break Err(e); } }
            if !lock(&t.at).is_handshaking() { break Ok(()); }
            match self.take_in(t) { Ok(true) => {} Ok(false) => break Err(io::ErrorKind::UnexpectedEof.into()), Err(e) => break Err(e) }
        };
        if own.is_none() { self.wait(0.0); }
        if done.is_ok() { t.greeted.store(true, Ordering::Release); }
        done
    }
}
impl Read for &Wire {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Some(t) = self.tls.get() else { return (&self.sock).read(buf) };
        self.greet()?;
        loop {
            match lock(&t.at).reader().read(buf) { Err(e) if e.kind() == io::ErrorKind::WouldBlock => {} r => return r }
            self.take_in(t)?;
            // If another task is sending right now, it takes this along.
            if let Ok(_turn) = t.sending.try_lock() { self.pass_on(t)?; }
        }
    }
}
impl Write for &Wire {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let Some(t) = self.tls.get() else { return (&self.sock).write(buf) };
        self.greet()?;
        let _turn = lock(&t.sending);
        let n = lock(&t.at).writer().write(buf)?;
        self.pass_on(t)?;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

/// Waits for connections, encrypted ones if it has a certificate
pub struct Listener { on: On, tls: Option<Arc<rustls::ServerConfig>> }
enum On { Tcp(TcpListener), #[cfg(unix)] Unix(UnixListener, String) }
#[cfg(not(unix))]
const NO_FILES: &str = "connections through a file only exist on Linux and Mac, use a port on 127.0.0.1 instead";

impl Listener {
    pub fn open(host: &str, port: i64, certificate: &str) -> R<Listener> {
        let bad = |e: String| format!("cannot listen on {host}:{port}: {e}");
        let p = u16::try_from(port).map_err(|_| bad("the port must be between 0 and 65535".into()))?;
        let tls = if certificate.is_empty() { None } else { Some(server_config(certificate).map_err(bad)?) };
        Ok(Listener { on: On::Tcp(TcpListener::bind((host, p)).map_err(|e| bad(conn_text(&e)))?), tls })
    }
    #[cfg(unix)]
    fn open_file(path: &str) -> R<Listener> {
        use std::os::unix::fs::FileTypeExt;
        // A program that ended suddenly leaves its file behind. If nobody answers there, it can go.
        let left = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket()) && UnixStream::connect(path).is_err_and(|e| e.kind() == io::ErrorKind::ConnectionRefused);
        if left { let _ = std::fs::remove_file(path); }
        let l = UnixListener::bind(path).map_err(|e| format!("cannot listen on {path}: {}", match e.kind() { io::ErrorKind::AddrInUse => "it already exists".into(), io::ErrorKind::PermissionDenied => "no permission".into(), _ => e.to_string() }))?;
        Ok(Listener { on: On::Unix(l, path.into()), tls: None })
    }
    #[cfg(not(unix))]
    fn open_file(path: &str) -> R<Listener> { Err(format!("cannot listen on {path}: {NO_FILES}")) }
    pub fn accept(&self) -> io::Result<Wire> {
        let sock = match &self.on { On::Tcp(l) => Sock::Tcp(l.accept()?.0), #[cfg(unix)] On::Unix(l, _) => Sock::Unix(l.accept()?.0) };
        let tls = self.tls.clone().map(rustls::ServerConnection::new).transpose().map_err(io::Error::other)?;
        Ok(Wire::new(sock, tls.map(Into::into)))
    }
    fn port(&self) -> i64 { match &self.on { On::Tcp(l) => l.local_addr().map_or(0, |a| a.port() as i64), #[cfg(unix)] On::Unix(..) => 0 } }
}
#[cfg(unix)]
impl Drop for Listener { fn drop(&mut self) { if let On::Unix(_, path) = &self.on { let _ = std::fs::remove_file(path); } } }

/// A connection as the program holds it, with what was received but not read yet
struct Link { wire: Arc<Wire>, from: Mutex<BufReader<Own>> }
struct Own(Arc<Wire>);
impl Read for Own { fn read(&mut self, b: &mut [u8]) -> io::Result<usize> { (&*self.0).read(b) } }
impl Link { fn new(w: Wire) -> Link { let wire = Arc::new(w); Link { from: Mutex::new(BufReader::new(Own(wire.clone()))), wire } } }
impl Drop for Link { fn drop(&mut self) { self.wire.close(); } }

/// A line longer than this is not a line of text, it would only fill the memory.
const LINE: u64 = 64 << 20;
fn bad(e: io::Error) -> String { if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) { "nothing came in time".into() } else { conn_text(&e) } }

// ---------------------------------------------------------------- websocket

/// A websocket, on the side of the client or of the server
pub struct Ws { wire: Arc<Wire>, from: Mutex<BufReader<Own>>, send: Mutex<bool>, client: bool, pub path: String }
pub enum Message { Text(String), Bytes(Vec<u8>) }
const MESSAGE: usize = 256 << 20;

fn accept_key(key: &str) -> String { use sha1::Digest; super::text::base64(&sha1::Sha1::digest(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11"))) }
/// The first line of the answer or question, and the headers with small letters
fn head(from: &mut impl BufRead) -> R<(String, Vec<(String, String)>)> {
    let mut lines = vec![];
    let mut from = from.take(64 << 10);
    loop {
        let mut l = String::new();
        if from.read_line(&mut l).map_err(bad)? == 0 { return Err("the connection was closed".into()); }
        let l = l.trim_end();
        if l.is_empty() { break; }
        lines.push(l.to_string());
    }
    let first = if lines.is_empty() { String::new() } else { lines.remove(0) };
    Ok((first, lines.iter().filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect()))
}
fn find<'a>(hs: &'a [(String, String)], name: &str) -> &'a str { hs.iter().find(|h| h.0 == name).map_or("", |h| &h.1) }

impl Ws {
    pub fn connect(address: &str, headers: &[(&str, &str)], trust: &str, timeout: f64) -> R<Ws> {
        let fail = |e: String| format!("{address}: {e}");
        let u = url::Url::parse(address).ok().filter(|u| matches!(u.scheme(), "ws" | "wss")).ok_or_else(|| fail("the address must start with ws:// or wss://".into()))?;
        let (host, tls) = (u.host_str().unwrap_or("").trim_matches(['[', ']']).to_string(), u.scheme() == "wss");
        let port = u.port().unwrap_or(if tls { 443 } else { 80 }) as i64;
        let wire = Arc::new(Wire::connect(&host, port, tls, if tls { trust } else { "" }, timeout)?);
        let mut key = [0; 16];
        getrandom::fill(&mut key).map_err(|e| e.to_string())?;
        let key = super::text::base64(&key);
        let path = match u.query() { Some(q) => format!("{}?{q}", u.path()), None => u.path().to_string() };
        let place = match u.port() { Some(p) => format!("{}:{p}", u.host_str().unwrap_or("")), None => u.host_str().unwrap_or("").into() };
        let mut ask = format!("GET {path} HTTP/1.1\r\nHost: {place}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n");
        for (k, v) in headers {
            if k.contains(['\r', '\n', ':']) || v.contains(['\r', '\n']) { return Err(fail(format!("invalid header '{k}'"))); }
            ask += &format!("{k}: {v}\r\n");
        }
        (&*wire).write_all(format!("{ask}\r\n").as_bytes()).map_err(|e| fail(bad(e)))?;
        wire.wait(timeout);
        let mut from = BufReader::new(Own(wire.clone()));
        let (first, hs) = head(&mut from).map_err(fail)?;
        if first.split(' ').nth(1) != Some("101") || find(&hs, "sec-websocket-accept") != accept_key(&key) { return Err(fail(format!("the server does not speak websocket here, it answered: {first}"))); }
        wire.wait(0.0);
        Ok(Ws { wire, from: Mutex::new(from), send: Mutex::new(true), client: true, path })
    }
    /// `allow`: the names of other sites whose pages may connect
    fn accept(wire: Wire, allow: &[&str]) -> R<Ws> {
        let wire = Arc::new(wire);
        wire.wait(10.0);
        let mut from = BufReader::new(Own(wire.clone()));
        let (first, hs) = head(&mut from)?;
        let key = find(&hs, "sec-websocket-key");
        if key.is_empty() || !find(&hs, "upgrade").eq_ignore_ascii_case("websocket") {
            let _ = (&*wire).write_all(b"HTTP/1.1 426 Upgrade Required\r\nUpgrade: websocket\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return Err("this was not a websocket request".into());
        }
        // A page of another site must not talk to this server with the visitor's rights.
        let (origin, host) = (find(&hs, "origin"), find(&hs, "host"));
        let name = |t: &str| t.split("://").last().unwrap_or("").split(':').next().unwrap_or("").to_ascii_lowercase();
        if !origin.is_empty() && name(origin) != name(host) && !allow.iter().any(|a| *a == "*" || name(a) == name(origin)) {
            let _ = (&*wire).write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return Err("another site asked for the connection".into());
        }
        (&*wire).write_all(format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n", accept_key(key)).as_bytes()).map_err(bad)?;
        wire.wait(0.0);
        Ok(Ws { wire, from: Mutex::new(from), send: Mutex::new(true), client: false, path: first.split(' ').nth(1).unwrap_or("/").into() })
    }

    pub fn send(&self, kind: u8, data: &[u8]) -> R<()> {
        let mut out = vec![0x80 | kind];
        let mask = if self.client { 0x80 } else { 0 };
        match data.len() {
            n if n < 126 => out.push(mask | n as u8),
            n if n < 1 << 16 => { out.push(mask | 126); out.extend((n as u16).to_be_bytes()); }
            n => { out.push(mask | 127); out.extend((n as u64).to_be_bytes()); }
        }
        if self.client {
            let mut key = [0; 4];
            getrandom::fill(&mut key).map_err(|e| e.to_string())?;
            out.extend(key);
            out.extend(data.iter().enumerate().map(|(i, b)| b ^ key[i % 4]));
        } else { out.extend(data); }
        let mut open = lock(&self.send);
        if !*open { return if kind == 8 { Ok(()) } else { Err("the connection is closed".into()) }; }
        if kind == 8 { *open = false; }
        (&*self.wire).write_all(&out).map_err(bad)
    }
    /// The next message, or `None` when the other side closed the connection
    pub fn receive(&self, seconds: f64) -> R<Option<Message>> {
        let mut from = lock(&self.from);
        self.wire.wait(seconds);
        let (mut data, mut kind) = (vec![], 0);
        loop {
            let mut h = [0; 2];
            if let Err(e) = from.read_exact(&mut h) {
                let ended = !*lock(&self.send) || matches!(e.kind(), io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset);
                return if ended { Ok(None) } else { Err(bad(e)) };
            }
            // From here on a part of the message was read, stopping would mix up all later ones.
            self.wire.wait(0.0);
            let (last, op, mut size) = (h[0] & 0x80 != 0, h[0] & 15, (h[1] & 127) as usize);
            if size == 126 { let mut n = [0; 2]; from.read_exact(&mut n).map_err(bad)?; size = u16::from_be_bytes(n) as usize; }
            else if size == 127 { let mut n = [0; 8]; from.read_exact(&mut n).map_err(bad)?; size = u64::from_be_bytes(n).min(usize::MAX as u64) as usize; }
            // A server only accepts masked messages and a client only plain ones, the rules demand it.
            if h[0] & 0x70 != 0 || (h[1] & 0x80 != 0) == self.client || (op >= 8 && (size > 125 || !last)) { self.close(1002); return Err("the other side does not follow the websocket rules".into()); }
            if size.saturating_add(data.len()) > MESSAGE { self.close(1009); return Err("the message is too large".into()); }
            let mut key = [0; 4];
            if h[1] & 0x80 != 0 { from.read_exact(&mut key).map_err(bad)?; }
            let mut part = vec![];
            // The memory grows with what really arrives, not with what was announced.
            if from.by_ref().take(size as u64).read_to_end(&mut part).map_err(bad)? < size { return Ok(None); }
            for (i, b) in part.iter_mut().enumerate() { *b ^= key[i % 4]; }
            match op {
                8 => { let _ = self.send(8, &part[..part.len().min(2)]); self.wire.close(); return Ok(None); }
                9 => { let _ = self.send(10, &part); self.wire.wait(seconds); continue; }
                10 => { self.wire.wait(seconds); continue; }
                0 if kind != 0 => {}
                1 | 2 if kind == 0 => kind = op,
                _ => { self.close(1002); return Err("the other side does not follow the websocket rules".into()); }
            }
            data.append(&mut part);
            if !last { continue; }
            if kind == 2 { return Ok(Some(Message::Bytes(data))); }
            return match String::from_utf8(data) { Ok(t) => Ok(Some(Message::Text(t))), Err(_) => { self.close(1007); Err("the text is not UTF-8".into()) } };
        }
    }
    pub fn close(&self, code: u16) { let _ = self.send(8, &code.to_be_bytes()); }
}
impl Drop for Ws { fn drop(&mut self) { self.close(1000); self.wire.close(); } }

native! { table:
    fn net_connect(host: &str, port: i64, tls: bool, trust: &str, timeout: f64) -> R<New<Link>> { flush(); Wire::connect(host, port, tls, trust, timeout).map(|w| New(Link::new(w))) }
    fn net_encrypt(l: Obj<Link>, host: &str, trust: &str) -> R<()> {
        flush();
        let from = lock(&l.from);
        // What is already here came unencrypted, so anyone on the way could have written it. Later it would look like a part of the safe connection.
        let early = if from.buffer().is_empty() { Ok(()) } else { Err("something was received before the encryption that was not read".into()) };
        let done = early.and_then(|_| client_config(trust)).and_then(|c| l.wire.encrypt(host, c));
        // Nothing may go out unencrypted after this failed.
        if done.is_err() { l.wire.close(); }
        done.map_err(|e| format!("{host}: {e}"))
    }
    fn net_connect_file(path: &str) -> R<New<Link>> { flush(); Wire::connect_file(path).map(|w| New(Link::new(w))) }
    fn net_listen(host: &str, port: i64, certificate: &str) -> R<New<Listener>> { flush(); Listener::open(host, port, certificate).map(New) }
    fn net_listen_file(path: &str) -> R<New<Listener>> { flush(); Listener::open_file(path).map(New) }
    fn net_port(l: Obj<Listener>) -> i64 { l.port() }
    fn net_accept(l: Obj<Listener>) -> R<New<Link>> { flush(); l.accept().map(|w| New(Link::new(w))).map_err(bad) }
    fn net_send(l: Obj<Link>, data: &[u8]) -> R<()> { (&*l.wire).write_all(data).map_err(bad) }
    fn net_line(l: Obj<Link>) -> R<Option<String>> {
        flush();
        let mut line = vec![];
        let n = lock(&l.from).by_ref().take(LINE).read_until(b'\n', &mut line).map_err(bad)?;
        Ok((n > 0).then(|| String::from_utf8_lossy(&line).trim_end_matches(['\n', '\r']).to_string()))
    }
    fn net_read(l: Obj<Link>, most: i64) -> R<Vec<u8>> {
        flush();
        let mut b = vec![0; most.clamp(0, 1 << 24) as usize];
        let n = lock(&l.from).read(&mut b).map_err(bad)?;
        b.truncate(n);
        Ok(b)
    }
    fn net_exact(l: Obj<Link>, size: i64) -> R<Vec<u8>> {
        flush();
        let mut b = vec![];
        let n = lock(&l.from).by_ref().take(size.max(0) as u64).read_to_end(&mut b).map_err(bad)?;
        if (n as i64) < size { Err(format!("the connection ended after {n} of {size} bytes")) } else { Ok(b) }
    }
    fn net_all(l: Obj<Link>) -> R<Vec<u8>> { flush(); let mut b = vec![]; lock(&l.from).read_to_end(&mut b).map_err(bad)?; Ok(b) }
    fn net_wait(l: Obj<Link>, seconds: f64) { l.wire.wait(seconds) }
    fn net_close(l: Obj<Link>) { l.wire.close() }
    fn net_address(l: Obj<Link>) -> String { l.wire.peer().map_or(String::new(), |a| a.to_string()) }
    fn net_host(l: Obj<Link>) -> String { l.wire.peer().map_or(String::new(), |a| a.ip().to_string()) }
    fn net_lookup(host: &str) -> R<Vec<String>> {
        let mut v: Vec<String> = (host, 0u16).to_socket_addrs().map_err(|_| format!("{host}: the address was not found"))?.map(|a| a.ip().to_string()).collect();
        v.dedup();
        Ok(v)
    }
    fn net_udp(host: &str, port: i64) -> R<New<UdpSocket>> {
        let p = u16::try_from(port).map_err(|_| "the port must be between 0 and 65535".to_string())?;
        let s = UdpSocket::bind((host, p)).map_err(|e| format!("cannot listen on {host}:{port}: {}", conn_text(&e)))?;
        let _ = s.set_broadcast(true);
        Ok(New(s))
    }
    fn net_udp_port(s: Obj<UdpSocket>) -> i64 { s.local_addr().map_or(0, |a| a.port() as i64) }
    fn net_udp_send(s: Obj<UdpSocket>, host: &str, port: i64, data: &[u8]) -> R<()> { s.send_to(data, (host, u16::try_from(port).map_err(|_| "the port must be between 0 and 65535".to_string())?)).map(|_| ()).map_err(bad) }
    fn net_udp_receive(s: Obj<UdpSocket>, seconds: f64) -> R<(Vec<u8>, String, i64)> {
        flush();
        let _ = s.set_read_timeout((seconds > 0.0).then(|| Duration::from_secs_f64(seconds.clamp(0.001, 1e6))));
        let mut b = vec![0; 1 << 16];
        let (n, a) = s.recv_from(&mut b).map_err(bad)?;
        b.truncate(n);
        Ok((b, a.ip().to_string(), a.port() as i64))
    }

    fn ws_connect(address: &str, headers: Fields, trust: &str, timeout: f64) -> R<New<Ws>> { flush(); Ws::connect(address, &headers.0, trust, timeout).map(New) }
    fn ws_accept(l: Obj<Listener>) -> R<New<Mutex<Option<Wire>>>> { flush(); l.accept().map(|w| New(Mutex::new(Some(w)))).map_err(bad) }
    fn ws_greet(s: Obj<Mutex<Option<Wire>>>, allow: Vec<&str>) -> R<New<Ws>> { let w = lock(&s).take().ok_or("the connection was closed")?; Ws::accept(w, &allow).map(New) }
    fn ws_send(w: Obj<Ws>, t: &str) -> R<()> { w.send(1, t.as_bytes()) }
    fn ws_send_bytes(w: Obj<Ws>, b: &[u8]) -> R<()> { w.send(2, b) }
    fn ws_receive(w: Obj<Ws>, seconds: f64) -> R<Option<String>> {
        flush();
        Ok(match w.receive(seconds)? { None => None, Some(Message::Text(t)) => Some(t), Some(Message::Bytes(b)) => Some(String::from_utf8(b).map_err(|_| "this message is not text, use receive_bytes")?) })
    }
    fn ws_receive_bytes(w: Obj<Ws>, seconds: f64) -> R<Option<Vec<u8>>> { flush(); Ok(w.receive(seconds)?.map(|m| match m { Message::Text(t) => t.into_bytes(), Message::Bytes(b) => b })) }
    fn ws_close(w: Obj<Ws>) { w.close(1000); }
    fn ws_path(w: Obj<Ws>) -> String { w.path.clone() }
}
