//! `hash`, `crypto`, `uuid`, `jwt`, `base64` and `bytes`. The mathematics is in reviewed crates, here are only the safe choices.
use crate::native::native;
use crate::runtime::die;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use hmac::{KeyInit, Mac};
use sha2::Digest;
use super::text::hex;

/// The hash functions share no usable common type, each one is a pair of closures here.
trait Hasher { fn add(&mut self, b: &[u8]); fn end(self: Box<Self>) -> Vec<u8>; }
impl<D: Digest> Hasher for D { fn add(&mut self, b: &[u8]) { self.update(b) } fn end(self: Box<Self>) -> Vec<u8> { self.finalize().to_vec() } }
struct Blake(blake3::Hasher);
impl Hasher for Blake { fn add(&mut self, b: &[u8]) { self.0.update(b); } fn end(self: Box<Self>) -> Vec<u8> { self.0.finalize().as_bytes().to_vec() } }

fn hasher(kind: &str) -> Box<dyn Hasher> {
    match kind {
        "sha256" => Box::new(sha2::Sha256::new()),
        "sha512" => Box::new(sha2::Sha512::new()),
        "sha3" => Box::new(sha3::Sha3_256::new()),
        "sha1" => Box::new(sha1::Sha1::new()),
        "md5" => Box::new(md5::Md5::new()),
        "blake3" => Box::new(Blake(blake3::Hasher::new())),
        k => die(&format!("program stopped: unknown hash {k:?}, use \"sha256\", \"sha512\", \"sha3\", \"blake3\", \"sha1\" or \"md5\""), 0),
    }
}
fn hash(kind: &str, b: &[u8]) -> Vec<u8> { let mut h = hasher(kind); h.add(b); h.end() }

fn hmac(kind: &str, key: &[u8], b: &[u8]) -> Vec<u8> {
    macro_rules! with { ($t:ty) => { { let mut m = <hmac::Hmac<$t>>::new_from_slice(key).expect("any key length is accepted"); m.update(b); m.finalize().into_bytes().to_vec() } } }
    match kind {
        "sha256" => with!(sha2::Sha256),
        "sha512" => with!(sha2::Sha512),
        "sha1" => with!(sha1::Sha1),
        k => die(&format!("program stopped: unknown hash {k:?} for hmac, use \"sha256\", \"sha512\" or \"sha1\""), 0),
    }
}

/// Without random numbers from the system no secret can be made, so the program cannot go on.
fn random(out: &mut [u8]) { if let Err(e) = getrandom::fill(out) { die(&format!("program stopped: the system gives no random numbers: {e}"), 0) } }
fn random_vec(n: i64) -> Vec<u8> {
    if !(0..=1 << 30).contains(&n) { die(&format!("program stopped: {n} random bytes cannot be made"), 0) }
    let mut v = vec![0; n as usize];
    random(&mut v);
    v
}

fn unbase(t: &str) -> Result<Vec<u8>, String> {
    let clean: String = t.chars().filter(|c| !c.is_whitespace()).map(|c| match c { '+' => '-', '/' => '_', c => c }).collect();
    URL_SAFE_NO_PAD.decode(clean.trim_end_matches('=')).map_err(|_| "this is not base64 text".into())
}

// ---------------------------------------------------------------- encryption

const NONCE: usize = 24;
const SALT: usize = 16;
fn seal(key: &[u8; 32], data: &[u8], mut out: Vec<u8>) -> String {
    use chacha20poly1305::{XChaCha20Poly1305, aead::Aead};
    let mut nonce = [0; NONCE];
    random(&mut nonce);
    let secret = XChaCha20Poly1305::new(&(*key).into()).encrypt(&nonce.into(), data).unwrap_or_else(|_| die("program stopped: the data is too large to encrypt", 0));
    out.extend(nonce);
    out.extend(secret);
    URL_SAFE_NO_PAD.encode(out)
}
fn open(key: &[u8; 32], secret: &[u8], wrong: &str) -> Result<Vec<u8>, String> {
    use chacha20poly1305::{XChaCha20Poly1305, aead::Aead};
    let Some((nonce, data)) = secret.split_first_chunk::<NONCE>() else { return Err("the encrypted text is not complete".into()) };
    XChaCha20Poly1305::new(&(*key).into()).decrypt(&(*nonce).into(), data).map_err(|_| wrong.into())
}
fn key(t: &str) -> Result<[u8; 32], String> { unbase(t).ok().and_then(|k| k.try_into().ok()).ok_or_else(|| "this is not a key, make one with crypto.new_key()".into()) }
/// A key from a password. The numbers are the ones of `hash_password`: 19 MB of memory and two rounds.
fn stretch(password: &str, salt: &[u8]) -> [u8; 32] {
    let mut k = [0; 32];
    if let Err(e) = argon2::Argon2::default().hash_password_into(password.as_bytes(), salt, &mut k) { die(&format!("program stopped: {e}"), 0) }
    k
}

// ---------------------------------------------------------------- tokens

fn now() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) }
fn signed(claims: &str, secret: &str, seconds: i64) -> Result<String, String> {
    let mut v: serde_json::Value = serde_json::from_str(claims).map_err(|e| format!("jwt: the claims are not json: {e}"))?;
    let Some(o) = v.as_object_mut() else { return Err("jwt: the claims must be a json object".into()) };
    if secret.len() < 16 { return Err("jwt: the secret is too short to be safe, use at least 16 characters, for example from crypto.token()".into()); }
    if seconds > 0 { o.insert("exp".into(), (now() + seconds).into()); }
    o.entry("iat").or_insert(now().into());
    let text = format!("{}.{}", URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256","typ":"JWT"}"#), URL_SAFE_NO_PAD.encode(v.to_string()));
    let sign = URL_SAFE_NO_PAD.encode(hmac("sha256", secret.as_bytes(), text.as_bytes()));
    Ok(format!("{text}.{sign}"))
}
fn checked(token: &str, secret: &str) -> Result<String, String> {
    let bad = || "jwt: this is not a token".to_string();
    let (text, sign) = token.rsplit_once('.').ok_or_else(bad)?;
    let (head, body) = text.split_once('.').ok_or_else(bad)?;
    let read = |t: &str| URL_SAFE_NO_PAD.decode(t).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).ok_or_else(bad);
    // The token itself does not choose how it is checked, that has been used in attacks.
    if read(head)?["alg"] != "HS256" { return Err("jwt: only tokens signed with HS256 are accepted".into()); }
    let sign = URL_SAFE_NO_PAD.decode(sign).map_err(|_| bad())?;
    if !same(&hmac("sha256", secret.as_bytes(), text.as_bytes()), &sign) { return Err("jwt: the signature is wrong".into()); }
    let claims = read(body)?;
    if !claims.is_object() { return Err(bad()); }
    let time = |k: &str| match &claims[k] { serde_json::Value::Null => Ok(None), v => v.as_f64().map(|t| Some(t as i64)).ok_or_else(bad) };
    if time("exp")?.is_some_and(|t| t <= now()) { return Err("jwt: the token has expired".into()); }
    if time("nbf")?.is_some_and(|t| t > now()) { return Err("jwt: the token is not valid yet".into()); }
    Ok(claims.to_string())
}
fn same(a: &[u8], b: &[u8]) -> bool { subtle::ConstantTimeEq::ct_eq(a, b).into() }

// ---------------------------------------------------------------- numbers in bytes

fn size(size: i64) -> usize { if !(1..=8).contains(&size) { die(&format!("program stopped: a number cannot have {size} bytes, only 1 to 8"), 0) } size as usize }
/// The bytes at a position, the smallest part first
fn part(b: &[u8], at: i64, size: usize, big: bool) -> Result<[u8; 8], String> {
    let p = usize::try_from(at).ok().and_then(|a| b.get(a..a.checked_add(size)?)).ok_or_else(|| format!("there are no {size} bytes at position {at}, the data has {}", b.len()))?;
    let mut out = [0; 8];
    out[..size].copy_from_slice(p);
    if big { out[..size].reverse(); }
    Ok(out)
}
fn ordered(mut v: Vec<u8>, big: bool) -> Vec<u8> { if big { v.reverse(); } v }

native! { table:
    fn hash_of(b: &[u8], kind: &str) -> String { hex(&hash(kind, b)) }
    fn hash_crc32(b: &[u8]) -> i64 { crc32fast::hash(b) as i64 }
    fn hash_hmac(key: &[u8], b: &[u8], kind: &str) -> String { hex(&hmac(kind, key, b)) }
    fn hash_file(path: &str, kind: &str) -> Result<String, String> {
        let bad = |e: std::io::Error| format!("{path}: {}", crate::runtime::io_text(&e));
        let (mut f, mut h, mut buf) = (std::fs::File::open(path).map_err(bad)?, hasher(kind), vec![0; 1 << 16]);
        loop {
            let n = std::io::Read::read(&mut f, &mut buf).map_err(bad)?;
            if n == 0 { return Ok(hex(&h.end())); }
            h.add(&buf[..n]);
        }
    }

    fn crypto_hash_password(p: &str) -> String {
        use argon2::password_hash::PasswordHasher;
        argon2::Argon2::default().hash_password(p.as_bytes()).unwrap_or_else(|e| die(&format!("program stopped: {e}"), 0)).to_string()
    }
    fn crypto_check_password(p: &str, stored: &str) -> bool {
        use argon2::password_hash::{PasswordVerifier, phc::PasswordHash};
        PasswordHash::new(stored).is_ok_and(|h| argon2::Argon2::default().verify_password(p.as_bytes(), &h).is_ok())
    }
    fn crypto_token(n: i64) -> String { URL_SAFE_NO_PAD.encode(random_vec(n)) }
    fn crypto_code(digits: i64) -> String {
        // Bytes from 250 on are skipped, otherwise some digits would come more often.
        std::iter::repeat_with(|| random_vec(32)).flatten().filter(|b| *b < 250).take(digits.max(0) as usize).map(|b| (b'0' + b % 10) as char).collect()
    }
    fn crypto_random(n: i64) -> Vec<u8> { random_vec(n) }
    fn crypto_encrypt(b: &[u8], k: &str) -> Result<String, String> { Ok(seal(&key(k)?, b, vec![])) }
    fn crypto_decrypt(t: &str, k: &str) -> Result<Vec<u8>, String> { open(&key(k)?, &unbase(t)?, "the key is wrong or the text was changed") }
    fn crypto_lock(b: &[u8], password: &str) -> String { let salt = random_vec(SALT as i64); seal(&stretch(password, &salt), b, salt) }
    fn crypto_unlock(t: &str, password: &str) -> Result<Vec<u8>, String> {
        let t = unbase(t)?;
        let Some((salt, rest)) = t.split_first_chunk::<SALT>() else { return Err("the encrypted text is not complete".into()) };
        open(&stretch(password, salt), rest, "the password is wrong or the text was changed")
    }
    fn crypto_new_keys() -> (String, String) {
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let mut seed = [0; 32];
        random(&mut seed);
        let k = Ed25519KeyPair::from_seed_unchecked(&seed).expect("a seed has 32 bytes");
        (URL_SAFE_NO_PAD.encode(seed), URL_SAFE_NO_PAD.encode(k.public_key()))
    }
    fn crypto_sign(t: &str, private: &str) -> Result<String, String> {
        let k = unbase(private).ok().and_then(|s| ring::signature::Ed25519KeyPair::from_seed_unchecked(&s).ok()).ok_or("this is not a private key, make one with crypto.new_keys()")?;
        Ok(URL_SAFE_NO_PAD.encode(k.sign(t.as_bytes())))
    }
    fn crypto_verify(t: &str, sign: &str, public: &str) -> bool {
        let (Ok(s), Ok(p)) = (unbase(sign), unbase(public)) else { return false };
        ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, p).verify(t.as_bytes(), &s).is_ok()
    }
    fn crypto_equals(a: &str, b: &str) -> bool { same(a.as_bytes(), b.as_bytes()) }

    fn uuid_new(version: i64) -> String { if version == 4 { uuid::Uuid::new_v4() } else { uuid::Uuid::now_v7() }.to_string() }
    fn uuid_valid(t: &str) -> bool { t.len() == 36 && uuid::Uuid::try_parse(t).is_ok() }

    fn jwt_sign(claims: &str, secret: &str, seconds: i64) -> Result<String, String> { signed(claims, secret, seconds) }
    fn jwt_verify(token: &str, secret: &str) -> Result<String, String> { checked(token, secret) }

    fn base64_encode(b: &[u8], url: bool) -> String { if url { URL_SAFE_NO_PAD.encode(b) } else { STANDARD.encode(b) } }
    fn base64_decode(t: &str) -> Result<Vec<u8>, String> { unbase(t) }

    fn bytes_from_hex(t: &str) -> Result<Vec<u8>, String> {
        let d: Option<Vec<u8>> = t.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_digit(16).map(|d| d as u8)).collect();
        d.filter(|d| d.len() % 2 == 0).map(|d| d.chunks(2).map(|c| c[0] * 16 + c[1]).collect()).ok_or_else(|| "this is not a hex text, it needs two characters from 0-9 and a-f for each byte".into())
    }
    fn bytes_from_int(n: i64, bytes: i64, big: bool) -> Vec<u8> {
        let s = size(bytes);
        // Both a negative number and one that needs the top bit are accepted.
        if s < 8 && !(-(1i64 << (s * 8 - 1))..1i64 << (s * 8)).contains(&n) { die(&format!("program stopped: {n} does not fit in {s} byte(s)"), 0) }
        ordered(n.to_le_bytes()[..s].to_vec(), big)
    }
    fn bytes_to_int(b: &[u8], at: i64, bytes: i64, big: bool, signed: bool) -> Result<i64, String> {
        let s = size(bytes);
        let n = u64::from_le_bytes(part(b, at, s, big)?);
        if signed { let shift = 64 - s as u32 * 8; return Ok((n << shift) as i64 >> shift); }
        i64::try_from(n).map_err(|_| format!("{n} does not fit in 'int'"))
    }
    fn bytes_from_float(x: f64, size: i64, big: bool) -> Vec<u8> {
        match size { 8 => ordered(x.to_le_bytes().to_vec(), big), 4 => ordered((x as f32).to_le_bytes().to_vec(), big), n => die(&format!("program stopped: a float has 8 or 4 bytes, not {n}"), 0) }
    }
    fn bytes_to_float(b: &[u8], at: i64, size: i64, big: bool) -> Result<f64, String> {
        match size {
            8 => Ok(f64::from_le_bytes(part(b, at, 8, big)?)),
            4 => Ok(f32::from_le_bytes(part(b, at, 4, big)?[..4].try_into().unwrap()) as f64),
            n => die(&format!("program stopped: a float has 8 or 4 bytes, not {n}"), 0),
        }
    }
    fn int_bits(a: i64, b: i64, what: i64) -> i64 {
        if (3..5).contains(&what) && b < 0 { die(&format!("program stopped: a shift by {b} bits is not possible"), 0) }
        match what {
            0 => a & b, 1 => a | b, 2 => a ^ b,
            3 => if b > 63 { 0 } else { a << b },
            4 => a >> b.min(63),
            _ => a.count_ones() as i64,
        }
    }
}
