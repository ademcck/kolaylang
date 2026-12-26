//! `env`, `time`, `math`, `random`: small things around the program.
use crate::native::{Pairs, native};
use crate::runtime::{self, ARGS, flush};
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// Settings changed by the program. The real environment is not touched, changing it while
/// other threads read it is not safe.
static CHANGED: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
pub fn changed() -> MutexGuard<'static, BTreeMap<String, String>> { CHANGED.lock().unwrap_or_else(|e| e.into_inner()) }
pub fn setting(name: &str) -> Option<String> {
    if let Some(v) = changed().get(name) { return Some(v.clone()); }
    if name.is_empty() || name.contains(['=', '\0']) { return None; }
    std::env::var_os(name).map(|v| v.to_string_lossy().into_owned())
}

/// The value in a line of a .env file
fn value(v: &str) -> String {
    let v = v.trim();
    if let Some(t) = v.strip_prefix('"').and_then(|t| t.split_once('"')) { return t.0.replace("\\n", "\n"); }
    if let Some(t) = v.strip_prefix('\'').and_then(|t| t.split_once('\'')) { return t.0.into(); }
    v.split(" #").next().unwrap().trim_end().into()
}

fn start() -> Instant { static START: OnceLock<Instant> = OnceLock::new(); *START.get_or_init(Instant::now) }

native! { table:
    fn env_args() -> Vec<String> { ARGS.get().cloned().unwrap_or_default() }
    fn env_get(name: &str) -> Option<String> { setting(name) }
    fn env_set(name: &str, value: &str) {
        if name.is_empty() || name.contains(['=', '\0']) || value.contains('\0') { runtime::die(&format!("program stopped: env.set: {name:?} cannot be the name of a setting"), 0) }
        changed().insert(name.into(), value.into());
    }
    fn env_all() -> Pairs {
        let mut all: BTreeMap<String, String> = std::env::vars_os().map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned())).collect();
        all.extend(changed().clone());
        Pairs(all.into_iter().collect())
    }
    fn env_load() -> Result<i64, String> {
        let text = std::fs::read_to_string(".env").map_err(|e| format!("cannot read .env: {}", runtime::io_text(&e)))?;
        let mut n = 0;
        for l in text.trim_start_matches('\u{feff}').lines() {
            let l = l.trim();
            let Some((k, v)) = l.strip_prefix("export ").unwrap_or(l).split_once('=') else { continue };
            let k = k.trim();
            if l.starts_with('#') || k.is_empty() || setting(k).is_some() { continue; }
            changed().insert(k.into(), value(v));
            n += 1;
        }
        Ok(n)
    }
    fn env_os() -> &'static str { std::env::consts::OS }
    fn env_arch() -> &'static str { std::env::consts::ARCH }
    fn env_cores() -> i64 { std::thread::available_parallelism().map_or(1, |n| n.get() as i64) }
    fn env_home() -> Option<String> { std::env::home_dir().map(|p| p.to_string_lossy().into_owned()) }
    fn env_pid() -> i64 { std::process::id() as i64 }

    fn time_now() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()) }
    fn time_sleep(seconds: f64) {
        // What was printed should be visible while waiting.
        flush();
        if let Ok(d) = Duration::try_from_secs_f64(seconds) { std::thread::sleep(d); }
    }
    fn time_clock() -> f64 { let s = start(); s.elapsed().as_secs_f64() }

    fn math_one(x: f64, what: i64) -> f64 {
        match what { 0 => x.cbrt(), 1 => x.exp(), 2 => x.sin(), 3 => x.cos(), 4 => x.tan(), 5 => x.asin(), 6 => x.acos(), 7 => x.atan(), 8 => x.sinh(), 9 => x.cosh(), _ => x.tanh() }
    }
    fn math_two(a: f64, b: f64, what: i64) -> f64 { if what == 0 { a.atan2(b) } else { a.hypot(b) } }
    fn math_log(x: f64, base: Option<f64>) -> f64 { match base { None => x.ln(), Some(2.0) => x.log2(), Some(10.0) => x.log10(), Some(b) => x.log(b) } }

    fn random_int(from: i64, to: i64) -> i64 { runtime::rt_random_int(from, to, 0) }
    fn random_float() -> f64 { runtime::rt_random_float() }
    fn random_normal() -> f64 {
        let (a, b) = (1.0 - runtime::rt_random_float(), runtime::rt_random_float());
        (-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()
    }
    fn random_seed(n: i64) { runtime::seed(n) }
}
