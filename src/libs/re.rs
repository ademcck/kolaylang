//! `re`: regular expressions. The time of a search grows only with the length of the text, whatever the pattern is.
use crate::native::{Pairs, native};
use crate::runtime::die;
use regex::{Captures, Regex};
use std::cell::RefCell;
use std::collections::HashMap;

pub fn compile(p: &str) -> Result<Regex, String> {
    Regex::new(p).map_err(|e| match e {
        regex::Error::CompiledTooBig(_) => "the pattern is too large".into(),
        // The last line tells the problem, those above draw the pattern.
        e => e.to_string().lines().last().unwrap_or("").trim_start_matches("error: ").to_string(),
    })
}
fn get(p: &str) -> Regex {
    thread_local! { static SEEN: RefCell<HashMap<String, Regex>> = RefCell::new(HashMap::new()); }
    SEEN.with_borrow_mut(|s| {
        if let Some(r) = s.get(p) { return r.clone(); }
        let r = compile(p).unwrap_or_else(|e| die(&format!("program stopped: invalid pattern {p:?}: {e}"), 0));
        // Patterns made while running could otherwise fill the memory.
        if s.len() >= 200 { s.clear(); }
        s.insert(p.into(), r.clone());
        r
    })
}

type Found = (String, i64, i64, Vec<String>, Pairs);
/// `seen`: the last byte position and its character position
fn found(r: &Regex, t: &str, c: &Captures, seen: &mut (usize, usize)) -> Found {
    let m = c.get(0).unwrap();
    let start = seen.1 + t[seen.0..m.start()].chars().count();
    let end = start + m.as_str().chars().count();
    *seen = (m.end(), end);
    let text = |m: Option<regex::Match>| m.map_or(String::new(), |m| m.as_str().to_string());
    (m.as_str().into(), start as i64, end as i64, c.iter().skip(1).map(text).collect(), Pairs(r.capture_names().flatten().map(|n| (n.to_string(), text(c.name(n)))).collect()))
}

native! { table:
    fn re_find(p: &str, t: &str) -> Option<Found> { let r = get(p); r.captures(t).map(|c| found(&r, t, &c, &mut (0, 0))) }
    fn re_find_all(p: &str, t: &str) -> Vec<Found> { let (r, mut seen) = (get(p), (0, 0)); r.captures_iter(t).map(|c| found(&r, t, &c, &mut seen)).collect() }
    fn re_matches(p: &str, t: &str) -> bool { get(p).is_match(t) }
    fn re_replace(p: &str, t: &str, with: &str) -> String { get(p).replace_all(t, with).into_owned() }
    fn re_split(p: &str, t: &str) -> Vec<String> { get(p).split(t).map(String::from).collect() }
    fn re_escape(t: &str) -> String { regex::escape(t) }
    fn re_check(p: &str) -> Result<(), String> { compile(p).map(|_| ()) }
}
