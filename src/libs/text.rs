//! Texts, numbers and bytes.
use crate::native::native;
use crate::runtime::die;

/// The byte position of a character position. A negative one counts from the end.
fn place(t: &str, i: i64) -> usize {
    let i = if i < 0 { i + t.chars().count() as i64 } else { i };
    if i <= 0 { return 0; }
    if t.is_ascii() { return (i as usize).min(t.len()); }
    t.char_indices().nth(i as usize).map_or(t.len(), |c| c.0)
}
fn position(t: &str, byte: usize) -> i64 { t[..byte].chars().count() as i64 }

fn group(digits: &str, with: &str) -> String {
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 { out.push_str(with); }
        out.push(c);
    }
    out
}
fn upper_first(w: &str) -> String { let mut c = w.chars(); c.next().map_or(String::new(), |f| f.to_uppercase().chain(c.flat_map(char::to_lowercase)).collect()) }

native! { table:
    fn text_slice(t: &str, from: i64, to: Option<i64>) -> String {
        let (a, b) = (place(t, from), to.map_or(t.len(), |i| place(t, i)));
        if a < b { t[a..b].to_string() } else { String::new() }
    }
    fn text_index(t: &str, part: &str) -> Option<i64> { t.find(part).map(|i| position(t, i)) }
    fn text_last_index(t: &str, part: &str) -> Option<i64> { t.rfind(part).map(|i| position(t, i)) }
    fn text_count(t: &str, part: &str) -> i64 { if part.is_empty() { 0 } else { t.matches(part).count() as i64 } }
    fn text_repeat(t: &str, times: i64) -> String {
        if t.len().checked_mul(times.max(0) as usize).is_none_or(|n| n as u64 > 1 << 40) { die("program stopped: the repeated text does not fit in memory", 0) }
        t.repeat(times.max(0) as usize)
    }
    fn text_pad(t: &str, width: i64, with: &str, side: i64) -> String {
        let missing = (width - t.chars().count() as i64).max(0) as usize;
        let fill = |n: usize| with.chars().cycle().take(if with.is_empty() { 0 } else { n }).collect::<String>();
        let left = match side { 0 => missing, 1 => 0, _ => missing / 2 };
        format!("{}{t}{}", fill(left), fill(missing - left))
    }
    fn text_strip(t: &str, chars: &str, side: i64) -> String {
        let out = |c: char| if chars.is_empty() { c.is_whitespace() } else { chars.contains(c) };
        match side { 0 => t.trim_start_matches(out), 1 => t.trim_end_matches(out), _ => t.trim_matches(out) }.to_string()
    }
    fn text_capitalize(t: &str) -> String { upper_first(t) }
    fn text_title(t: &str) -> String { t.split_inclusive(char::is_whitespace).map(upper_first).collect() }
    fn text_words(t: &str) -> Vec<String> { t.split_whitespace().map(String::from).collect() }
    fn text_split_once(t: &str, by: &str) -> Option<(String, String)> { t.split_once(by).map(|(a, b)| (a.to_string(), b.to_string())) }
    fn text_replace_first(t: &str, old: &str, new: &str) -> String { t.replacen(old, new, 1) }
    fn text_reversed(t: &str) -> String { t.chars().rev().collect() }
    fn text_is(t: &str, what: i64) -> bool {
        if what == 2 { return t.trim().is_empty(); }
        !t.is_empty() && t.chars().all(|c| if what == 0 { c.is_ascii_digit() } else { c.is_alphabetic() })
    }
    fn text_code(t: &str) -> i64 { t.chars().next().map_or(0, |c| c as i64) }
    fn text_bytes(t: &str) -> Vec<u8> { t.as_bytes().to_vec() }

    fn bytes_text(b: &[u8]) -> Result<String, String> { std::str::from_utf8(b).map(String::from).map_err(|_| "the bytes are not UTF-8 text".into()) }
    fn bytes_hex(b: &[u8]) -> String { hex(b) }

    fn int_pow(n: i64, power: i64) -> i64 {
        u32::try_from(power).ok().and_then(|p| n.checked_pow(p)).unwrap_or_else(|| die(&format!("program stopped: {n}.pow({power}) does not fit in 'int'"), 0))
    }
    fn int_group(n: i64, with: &str) -> String { format!("{}{}", if n < 0 { "-" } else { "" }, group(&n.unsigned_abs().to_string(), with)) }
    fn int_base(n: i64, base: i64) -> String {
        if !(2..=36).contains(&base) { die(&format!("program stopped: to_base({base}): the base must be from 2 to 36"), 0) }
        let (mut out, mut x) = (vec![], n.unsigned_abs());
        loop {
            out.push(char::from_digit((x % base as u64) as u32, base as u32).unwrap());
            x /= base as u64;
            if x == 0 { break; }
        }
        if n < 0 { out.push('-'); }
        out.iter().rev().collect()
    }
    fn int_char(n: i64) -> Result<String, String> { u32::try_from(n).ok().and_then(char::from_u32).map(String::from).ok_or_else(|| format!("{n} is not the number of a character")) }

    fn float_floor(x: f64) -> f64 { x.floor() }
    fn float_ceil(x: f64) -> f64 { x.ceil() }
    fn float_pow(x: f64, power: f64) -> f64 { x.powf(power) }
    fn float_format(x: f64, digits: i64, with: &str, point: &str) -> String {
        let t = format!("{:.*}", digits.clamp(0, 300) as usize, x.abs());
        if !x.is_finite() { return format!("{x}"); }
        let (whole, rest) = t.split_once('.').map_or((&*t, None), |(a, b)| (a, Some(b)));
        // A small negative number that is rounded to zero has no sign.
        let sign = if x < 0.0 && t.bytes().any(|c| (b'1'..=b'9').contains(&c)) { "-" } else { "" };
        format!("{sign}{}{}", group(whole, with), rest.map_or(String::new(), |r| format!("{point}{r}")))
    }
}

pub fn hex(b: &[u8]) -> String { b.iter().map(|b| format!("{b:02x}")).collect() }
pub fn base64(b: &[u8]) -> String { base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b) }
