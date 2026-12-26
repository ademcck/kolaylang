//! `url`: web addresses.
use crate::native::{Fields, Pairs, native};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use url::Url;

/// The characters that never need encoding (RFC 3986)
const KEEP: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');
const PATH: &AsciiSet = &KEEP.remove(b'/').remove(b'!').remove(b'$').remove(b'&').remove(b'\'').remove(b'(').remove(b')').remove(b'*').remove(b'+').remove(b',').remove(b';').remove(b'=').remove(b':').remove(b'@');
pub fn encode(t: &str) -> String { utf8_percent_encode(t, KEEP).to_string() }
fn decode(t: &str) -> String { percent_decode_str(t).decode_utf8_lossy().into_owned() }
fn parse(t: &str) -> Result<Url, String> { Url::parse(t.trim()).map_err(|e| format!("\"{t}\" is not a full web address: {e}")) }
pub fn query(params: &[(&str, &str)]) -> String { url::form_urlencoded::Serializer::new(String::new()).extend_pairs(params).finish() }
/// Adds the parameters to an address that may already have some.
pub fn with_query(url: &str, params: &[(&str, &str)]) -> String {
    if params.is_empty() { return url.into(); }
    let (main, end) = url.split_once('#').map_or((url, String::new()), |(a, b)| (a, format!("#{b}")));
    let between = if !main.contains('?') { "?" } else if main.ends_with(['?', '&']) { "" } else { "&" };
    format!("{main}{between}{}{end}", query(params))
}

type Parts = ((String, String, Option<i64>, String), (Pairs, String, String, String));

native! { table:
    fn url_parse(t: &str) -> Result<Parts, String> {
        let u = parse(t)?;
        let query = Pairs(u.query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect());
        Ok(((u.scheme().into(), u.host_str().unwrap_or("").into(), u.port().map(|p| p as i64), decode(u.path())), (query, decode(u.fragment().unwrap_or("")), decode(u.username()), decode(u.password().unwrap_or("")))))
    }
    fn url_text(u: ((&str, &str, Option<i64>, &str), (Fields, &str, &str, &str))) -> String {
        let ((scheme, host, port, path), (params, fragment, user, password)) = u;
        let mut out = format!("{scheme}://");
        if !user.is_empty() || !password.is_empty() { out += &encode(user); if !password.is_empty() { out += &format!(":{}", encode(password)); } out.push('@'); }
        out += host;
        if let Some(p) = port { out += &format!(":{p}"); }
        if !path.starts_with('/') && !path.is_empty() { out.push('/'); }
        out += &utf8_percent_encode(path, PATH).to_string();
        if !params.0.is_empty() { out += &format!("?{}", query(&params.0)); }
        if !fragment.is_empty() { out += &format!("#{}", utf8_percent_encode(fragment, PATH)); }
        out
    }
    fn url_join(base: &str, link: &str) -> Result<String, String> { parse(base)?.join(link).map(String::from).map_err(|e| format!("\"{link}\" is not a valid link: {e}")) }
    fn url_encode(t: &str) -> String { encode(t) }
    fn url_decode(t: &str) -> Result<String, String> { percent_decode_str(t).decode_utf8().map(|t| t.into_owned()).map_err(|_| "the decoded address is not UTF-8 text".into()) }
    fn url_query(params: Fields) -> String { query(&params.0) }
}
