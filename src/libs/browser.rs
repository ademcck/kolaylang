//! `browser`: drives an installed Chrome, Edge or Chromium through its own remote control, the Chrome DevTools Protocol.
use super::wire::{Message, Ws};
use crate::native::{New, Obj, Pairs, native};
use crate::runtime::{flush, io_text};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

type R<T> = Result<T, String>;
pub struct Browser { state: Mutex<State> }
struct State { run: Arc<Running>, ws: Option<Ws>, next: i64 }

/// The started program and its folder. They are also ended when the program stops with an error or with process.exit.
struct Running { child: Mutex<Child>, temp: Option<PathBuf> }
static OPEN: Mutex<Vec<Arc<Running>>> = Mutex::new(vec![]);
impl Running {
    fn ended(&self) -> Option<std::process::ExitStatus> { lock(&self.child).try_wait().ok().flatten() }
    fn end(&self) {
        let mut c = lock(&self.child);
        let _ = c.kill();
        let _ = c.wait();
        // Its files can be in use for a moment longer.
        if let Some(t) = &self.temp { for _ in 0..40 { if std::fs::remove_dir_all(t).is_ok() || !t.exists() { break; } std::thread::sleep(Duration::from_millis(50)); } }
    }
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
unsafe extern "C" { fn atexit(f: extern "C" fn()) -> i32; }
extern "C" fn end_all() { for r in std::mem::take(&mut *lock(&OPEN)) { r.end(); } }

/// How long an action waits for its element, and a page for its end
const ACTION: f64 = 10.0;
const LOAD: f64 = 30.0;

impl Drop for State {
    fn drop(&mut self) {
        // The browser is asked first, so that it can save its profile.
        let asked = self.call("", "Browser.close", json!({})).is_ok();
        for _ in 0..if asked { 100 } else { 0 } { if self.run.ended().is_some() { break; } std::thread::sleep(Duration::from_millis(20)); }
        self.run.end();
        lock(&OPEN).retain(|r| !Arc::ptr_eq(r, &self.run));
    }
}

impl State {
    fn call(&mut self, page: &str, method: &str, params: Value) -> R<Value> {
        self.next += 1;
        let id = self.next;
        let mut m = json!({"id": id, "method": method, "params": params});
        if !page.is_empty() { m["sessionId"] = page.into(); }
        let ws = self.ws.as_ref().ok_or("the browser is closed")?;
        ws.send(1, m.to_string().as_bytes()).map_err(|_| "the browser was closed".to_string())?;
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            let left = end.saturating_duration_since(Instant::now()).as_secs_f64();
            if left == 0.0 { return Err("the browser does not answer".into()); }
            let Some(Message::Text(t)) = ws.receive(left).map_err(|e| format!("the browser does not answer: {e}"))? else { return Err("the browser was closed".into()) };
            let v: Value = serde_json::from_str(&t).map_err(|e| e.to_string())?;
            // A message box of the page would stop everything, it is answered with "OK".
            if v["method"] == "Page.javascriptDialogOpening" {
                self.next += 1;
                let m = json!({"id": self.next, "sessionId": v["sessionId"], "method": "Page.handleJavaScriptDialog", "params": {"accept": true}});
                let _ = ws.send(1, m.to_string().as_bytes());
            }
            if v["id"] != id { continue; }
            if let Some(e) = v["error"]["message"].as_str() { return Err(e.to_string()); }
            return Ok(v["result"].clone());
        }
    }
    fn run(&mut self, page: &str, js: &str) -> R<Value> {
        let r = self.call(page, "Runtime.evaluate", json!({"expression": js, "returnByValue": true, "awaitPromise": true, "userGesture": true}))?;
        if let Some(e) = r.get("exceptionDetails") {
            let text = e["exception"]["description"].as_str().or(e["exception"]["value"].as_str()).or(e["text"].as_str()).unwrap_or("error");
            return Err(format!("in the page: {}", text.lines().next().unwrap_or("")));
        }
        Ok(r["result"].get("value").cloned().unwrap_or(Value::Null))
    }
    /// Runs `body` with the element `e`. While the element is missing or not ready the code gives null, and is tried again.
    fn with(&mut self, page: &str, element: &str, body: &str, seconds: f64) -> R<Value> {
        let js = format!("(() => {{ {FIND} const e = find({})[0]; if (!e) return null; {body} }})()", quoted(element));
        let end = Instant::now() + Duration::from_secs_f64(seconds);
        loop {
            match self.run(page, &js) {
                Ok(Value::Null) => {}
                // The page is being replaced by the next one.
                Err(e) if e.contains("context") || e.contains("navigated") => {}
                r => return r,
            }
            if Instant::now() > end { return Err(format!("{element:?} did not appear in {seconds} seconds")); }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    fn loaded(&mut self, page: &str) -> R<()> {
        let end = Instant::now() + Duration::from_secs_f64(LOAD);
        loop {
            if self.run(page, "document.readyState").is_ok_and(|v| v == "complete") { return Ok(()); }
            if Instant::now() > end { return Err(format!("the page did not finish loading in {LOAD} seconds")); }
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    fn tab(&mut self) -> R<String> {
        let t = self.call("", "Target.createTarget", json!({"url": "about:blank"}))?;
        self.attach(t["targetId"].as_str().unwrap_or(""))
    }
    fn attach(&mut self, target: &str) -> R<String> {
        let s = self.call("", "Target.attachToTarget", json!({"targetId": target, "flatten": true}))?;
        let s = s["sessionId"].as_str().unwrap_or("").to_string();
        self.call(&s, "Page.enable", json!({}))?;
        Ok(s)
    }
}

/// `find` gives all elements for a selector or for "text=...", of which the innermost ones count.
const FIND: &str = r#"
const find = s => {
    if (!s.startsWith("text=")) return [...document.querySelectorAll(s)];
    const want = s.slice(5).trim().toLowerCase(), clean = e => (e.innerText ?? e.value ?? "").trim().replace(/\s+/g, " ").toLowerCase();
    const all = [...document.querySelectorAll("body *")].filter(e => !["SCRIPT", "STYLE"].includes(e.tagName) && (clean(e) || (e.type === "submit" || e.type === "button" ? (e.value || "").toLowerCase() : "")).includes(want));
    const inner = all.filter(e => !all.some(o => o !== e && e.contains(o)));
    const text = e => clean(e) || (e.value || "").toLowerCase();
    return [...inner.filter(e => text(e) === want), ...inner.filter(e => text(e) !== want)];
};
const seen = e => { const r = e.getBoundingClientRect(), s = getComputedStyle(e); return r.width > 0 && r.height > 0 && s.visibility !== "hidden" && s.display !== "none"; };
"#;
fn quoted(t: &str) -> String { Value::from(t).to_string() }

fn get(b: &Browser) -> MutexGuard<'_, State> { flush(); lock(&b.state) }

fn installed() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("KOLAY_BROWSER") { return Some(p.into()); }
    let mut places: Vec<PathBuf> = vec![];
    if cfg!(windows) {
        for root in ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"] {
            if let Some(r) = std::env::var_os(root) { for p in ["Google/Chrome/Application/chrome.exe", "Microsoft/Edge/Application/msedge.exe", "Chromium/Application/chrome.exe", "BraveSoftware/Brave-Browser/Application/brave.exe"] { places.push(Path::new(&r).join(p)); } }
        }
    } else if cfg!(target_os = "macos") {
        for p in ["Google Chrome", "Microsoft Edge", "Chromium", "Brave Browser"] { places.push(format!("/Applications/{p}.app/Contents/MacOS/{p}").into()); }
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    for n in ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "microsoft-edge", "brave-browser"] { for d in std::env::split_paths(&path) { places.push(d.join(n)); } }
    places.into_iter().find(|p| p.is_file())
}

fn start(visible: bool, profile: &str, path: &str, options: &[&str]) -> R<(Browser, String)> {
    let exe = if path.is_empty() { installed().ok_or("browser: no Chrome, Edge or Chromium was found; install one of them or give its place with 'path'")? } else { path.into() };
    let temp = profile.is_empty().then(|| { let mut n = [0; 8]; let _ = getrandom::fill(&mut n); std::env::temp_dir().join(format!("kolay-browser-{}", super::text::hex(&n))) });
    let folder = temp.clone().unwrap_or_else(|| std::path::absolute(profile).unwrap_or_else(|_| profile.into()));
    let bad = |e: std::io::Error| format!("browser: {}: {}", folder.display(), io_text(&e));
    std::fs::create_dir_all(&folder).map_err(bad)?;
    let told = folder.join("DevToolsActivePort");
    let _ = std::fs::remove_file(&told);
    let mut c = Command::new(&exe);
    c.arg(format!("--user-data-dir={}", folder.display())).args(["--remote-debugging-port=0", "--no-first-run", "--no-default-browser-check", "--disable-background-timer-throttling", "--disable-renderer-backgrounding", "--window-size=1280,900"]);
    if !visible { c.arg("--headless=new"); }
    let child = c.args(options).arg("about:blank").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("browser: {} could not be started: {}", exe.display(), io_text(&e)))?;
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe { atexit(end_all); });
    let run = Arc::new(Running { child: Mutex::new(child), temp });
    lock(&OPEN).push(run.clone());
    let mut s = State { run, ws: None, next: 0 };
    let end = Instant::now() + Duration::from_secs(30);
    let address = loop {
        if let Ok(t) = std::fs::read_to_string(&told) { if let Some((port, path)) = t.trim().split_once('\n') { break format!("ws://127.0.0.1:{}{}", port.trim(), path.trim()); } }
        if let Some(code) = s.run.ended() { return Err(format!("browser: {} ended right away ({code}){}", exe.display(), if cfg!(unix) { "; as root or in a container it needs options: [\"--no-sandbox\"]" } else { "; is it already open with this profile?" })); }
        if Instant::now() > end { return Err("browser: it did not start in 30 seconds".into()); }
        std::thread::sleep(Duration::from_millis(20));
    };
    s.ws = Some(Ws::connect(&address, &[], "", 10.0)?);
    let all = s.call("", "Target.getTargets", json!({}))?;
    let first = all["targetInfos"].as_array().and_then(|t| t.iter().find(|t| t["type"] == "page")).and_then(|t| t["targetId"].as_str()).map(String::from);
    let page = match first { Some(t) => s.attach(&t)?, None => s.tab()? };
    Ok((Browser { state: Mutex::new(s) }, page))
}

fn save(path: &str, v: &Value) -> R<()> {
    let data = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, v["data"].as_str().unwrap_or("")).map_err(|e| e.to_string())?;
    std::fs::write(path, data).map_err(|e| format!("cannot write {path}: {}", io_text(&e)))
}

/// The name of a key, the number older pages look at, and the text it writes
fn key(k: &str) -> Option<(String, i64, String)> {
    let named = [("Enter", 13, "\r"), ("Tab", 9, ""), ("Escape", 27, ""), ("Backspace", 8, ""), ("Delete", 46, ""), ("Space", 32, " "), ("ArrowLeft", 37, ""), ("ArrowUp", 38, ""), ("ArrowRight", 39, ""), ("ArrowDown", 40, ""), ("Home", 36, ""), ("End", 35, ""), ("PageUp", 33, ""), ("PageDown", 34, "")];
    if let Some((n, c, t)) = named.iter().find(|x| x.0 == k) { return Some((if *n == "Space" { " ".into() } else { n.to_string() }, *c, t.to_string())); }
    if let Some(n) = k.strip_prefix('F').and_then(|n| n.parse::<i64>().ok()).filter(|n| (1..=12).contains(n)) { return Some((k.into(), 111 + n, String::new())); }
    let mut c = k.chars();
    match (c.next(), c.next()) { (Some(c), None) => Some((k.into(), c.to_ascii_uppercase() as i64, k.into())), _ => None }
}

/// The element is moved into view. Its place counts only when it stands still and nothing lies over it.
const PLACE: &str = r#"
if (!seen(e) || e.disabled) return null;
e.scrollIntoView({block: "center", inline: "center", behavior: "instant"});
const r = e.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2, top = document.elementFromPoint(x, y);
if (!top || !(e.contains(top) || top.contains(e) || (top.closest("label") && top.closest("label").control === e))) return null;
const last = e.__kolay; e.__kolay = x + "," + y;
return last === e.__kolay ? [x, y] : null;
"#;

native! { table:
    fn browser_open(visible: bool, profile: &str, path: &str, options: Vec<&str>) -> R<(New<Browser>, String)> { flush(); start(visible, profile, path, &options).map(|(b, p)| (New(b), p)) }
    fn browser_tab(b: Obj<Browser>) -> R<String> { get(&b).tab() }
    fn browser_close(b: Obj<Browser>, p: &str) -> R<()> { get(&b).call(p, "Page.close", json!({})).map(|_| ()) }
    fn browser_go(b: Obj<Browser>, p: &str, url: &str) -> R<()> {
        let mut s = get(&b);
        let r = s.call(p, "Page.navigate", json!({"url": url})).map_err(|e| format!("{url}: {e}"))?;
        if let Some(e) = r["errorText"].as_str().filter(|e| !e.is_empty()) { return Err(format!("{url}: the page could not be opened ({e})")); }
        s.loaded(p).map_err(|e| format!("{url}: {e}"))
    }
    fn browser_move(b: Obj<Browser>, p: &str, js: &str) -> R<()> {
        let mut s = get(&b);
        s.run(p, "window.__kolay_old = true")?;
        let _ = s.run(p, js);
        // The mark is gone as soon as another page is there. A page can also handle the step itself.
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end && !s.run(p, "window.__kolay_old === true").is_ok_and(|v| v == false) { std::thread::sleep(Duration::from_millis(20)); }
        s.loaded(p)
    }
    fn browser_click(b: Obj<Browser>, p: &str, element: &str, times: i64) -> R<()> {
        let mut s = get(&b);
        let at = s.with(p, element, PLACE, ACTION).map_err(|e| format!("{e}, or it cannot be clicked"))?;
        let (x, y) = (&at[0], &at[1]);
        s.call(p, "Input.dispatchMouseEvent", json!({"type": "mouseMoved", "x": x, "y": y}))?;
        for n in 1..=times { for t in ["mousePressed", "mouseReleased"] { s.call(p, "Input.dispatchMouseEvent", json!({"type": t, "x": x, "y": y, "button": "left", "clickCount": n}))?; } }
        Ok(())
    }
    fn browser_fill(b: Obj<Browser>, p: &str, element: &str, text: &str) -> R<()> {
        let mut s = get(&b);
        // Fields such as dates and colors do not take typed text, they get their value directly.
        let typed = s.with(p, element, &format!(r#"
            if (!seen(e) || e.disabled || e.readOnly) return null;
            e.focus();
            if (e.tagName === "INPUT" && ["date", "time", "datetime-local", "month", "week", "color", "range"].includes(e.type)) {{
                Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(e, {0});
                e.dispatchEvent(new Event("input", {{bubbles: true}})); e.dispatchEvent(new Event("change", {{bubbles: true}}));
                return false;
            }}
            if (e.select) e.select(); else if (e.isContentEditable) getSelection().selectAllChildren(e); else throw new Error("this element is not an input field");
            return true;"#, quoted(text)), ACTION)?;
        if typed == false { return Ok(()); }
        if text.is_empty() {
            for t in ["rawKeyDown", "keyUp"] { s.call(p, "Input.dispatchKeyEvent", json!({"type": t, "key": "Backspace", "code": "Backspace", "windowsVirtualKeyCode": 8}))?; }
            return Ok(());
        }
        s.call(p, "Input.insertText", json!({"text": text})).map(|_| ())
    }
    fn browser_press(b: Obj<Browser>, p: &str, name: &str) -> R<()> {
        let (k, code, text) = key(name).ok_or_else(|| format!("unknown key {name:?}, use a character or a name such as \"Enter\", \"Tab\", \"Escape\" or \"ArrowDown\""))?;
        let mut s = get(&b);
        let mut m = json!({"type": if text.is_empty() { "rawKeyDown" } else { "keyDown" }, "key": k, "code": name, "windowsVirtualKeyCode": code});
        if !text.is_empty() { m["text"] = text.into(); }
        s.call(p, "Input.dispatchKeyEvent", m)?;
        s.call(p, "Input.dispatchKeyEvent", json!({"type": "keyUp", "key": k, "code": name, "windowsVirtualKeyCode": code})).map(|_| ())
    }
    fn browser_choose(b: Obj<Browser>, p: &str, element: &str, option: &str) -> R<()> {
        get(&b).with(p, element, &format!(r#"
            const o = [...(e.options || [])].find(o => o.text.trim() === {0} || o.value === {0});
            if (!o) return null;
            e.value = o.value;
            e.dispatchEvent(new Event("input", {{bubbles: true}})); e.dispatchEvent(new Event("change", {{bubbles: true}}));
            return true;"#, quoted(option)), ACTION).map(|_| ()).map_err(|e| format!("{e}, or it has no option {option:?}"))
    }
    fn browser_upload(b: Obj<Browser>, p: &str, element: &str, files: Vec<&str>) -> R<()> {
        let mut s = get(&b);
        let files: Vec<String> = files.iter().map(|f| std::fs::canonicalize(f).map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_string()).map_err(|e| format!("cannot read {f}: {}", io_text(&e)))).collect::<R<_>>()?;
        s.with(p, element, "return true;", ACTION)?;
        let js = format!("(() => {{ {FIND} return find({})[0]; }})()", quoted(element));
        let e = s.call(p, "Runtime.evaluate", json!({"expression": js}))?;
        s.call(p, "DOM.setFileInputFiles", json!({"files": files, "objectId": e["result"]["objectId"]})).map(|_| ())
    }
    fn browser_get(b: Obj<Browser>, p: &str, element: &str, what: &str) -> R<String> {
        get(&b).with(p, element, &format!("return String({what});"), ACTION).map(|v| v.as_str().unwrap_or("").to_string())
    }
    fn browser_texts(b: Obj<Browser>, p: &str, element: &str) -> R<Vec<String>> {
        let v = get(&b).run(p, &format!("(() => {{ {FIND} return find({}).map(e => (e.innerText ?? e.textContent).trim()); }})()", quoted(element)))?;
        Ok(v.as_array().map_or(vec![], |v| v.iter().map(|t| t.as_str().unwrap_or("").to_string()).collect()))
    }
    fn browser_has(b: Obj<Browser>, p: &str, element: &str) -> R<bool> { get(&b).run(p, &format!("(() => {{ {FIND} return find({}).length > 0; }})()", quoted(element))).map(|v| v == true) }
    fn browser_wait(b: Obj<Browser>, p: &str, element: &str, seconds: f64, there: bool) -> R<()> {
        let mut s = get(&b);
        if there { return s.with(p, element, "return seen(e) ? true : null;", seconds).map(|_| ()); }
        let end = Instant::now() + Duration::from_secs_f64(seconds.max(0.0));
        loop {
            if s.run(p, &format!("(() => {{ {FIND} return find({}).some(seen); }})()", quoted(element))).is_ok_and(|v| v == false) { return Ok(()); }
            if Instant::now() > end { return Err(format!("{element:?} is still there after {seconds} seconds")); }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    fn browser_run(b: Obj<Browser>, p: &str, js: &str) -> R<String> { get(&b).run(p, js).map(|v| v.to_string()) }
    fn browser_shot(b: Obj<Browser>, p: &str, path: &str, full: bool) -> R<()> { let v = get(&b).call(p, "Page.captureScreenshot", json!({"format": "png", "captureBeyondViewport": full}))?; save(path, &v) }
    fn browser_pdf(b: Obj<Browser>, p: &str, path: &str) -> R<()> { let v = get(&b).call(p, "Page.printToPDF", json!({"printBackground": true, "preferCSSPageSize": true}))?; save(path, &v) }
    fn browser_size(b: Obj<Browser>, p: &str, w: i64, h: i64) -> R<()> { get(&b).call(p, "Emulation.setDeviceMetricsOverride", json!({"width": w, "height": h, "deviceScaleFactor": 1, "mobile": w < 600})).map(|_| ()) }
    fn browser_cookies(b: Obj<Browser>, p: &str) -> R<Pairs> {
        let v = get(&b).call(p, "Network.getCookies", json!({}))?;
        Ok(Pairs(v["cookies"].as_array().map_or(vec![], |c| c.iter().map(|c| (c["name"].as_str().unwrap_or("").to_string(), c["value"].as_str().unwrap_or("").to_string())).collect())))
    }
}
