//! The runtime functions called by the generated code.
//!
//! The `unsafe` code here trusts the compiler to give correct addresses. They are produced
//! only by `codegen.rs`.
use std::cell::Cell;
use std::hash::{BuildHasher, Hash, Hasher};
use std::io::{IsTerminal, Write};
use std::sync::atomic::{fence, AtomicBool, AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock};

// ---------------------------------------------------------------- type descriptions

/// Type information at run time. Lists use it to clean up, copy and print their elements.
pub struct Desc { pub slots: usize, pub heap: bool, pub kind: Kind }

impl Desc {
    /// The size of a list element in bytes. A `bool` or `byte` is one byte, every other slot is eight.
    pub fn stride(&self) -> usize { if let Kind::Bool | Kind::Byte = self.kind { 1 } else { self.slots * 8 } }
}

pub enum Kind {
    Int, Float, Bool, Byte, Str, Void,
    List(*const Desc),
    Opt(*const Desc),
    /// Value and error
    Res(*const Desc, *const Desc),
    /// Key, value, and the two together
    Map(*const Desc, *const Desc, *const Desc),
    Tuple(Vec<*const Desc>),
    /// The value of a field that is kept apart
    Box(*const Desc),
    /// The types a trait value can have, by number
    Dyn(Vec<*const Desc>),
    Fn,
    /// Task, Shared or Channel
    Handle(String),
    /// An address from C
    Ptr,
    Struct(String, Vec<(String, *const Desc)>, Defaults),
    Enum(String, Vec<Case>),
}

/// Which fields have a default, and the generated code that writes them (empty if none)
pub struct Defaults { pub has: Vec<bool>, pub code: *const u8 }

pub struct Case { pub name: String, pub offset: usize, pub fields: Vec<(String, *const Desc)> }

/// Three slots. In a browser addresses have 4 bytes, and the other half of the slot has to be zero.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Str { owner: *mut Owner, #[cfg(target_pointer_width = "32")] _a: u32, ptr: *const u8, #[cfg(target_pointer_width = "32")] _b: u32, len: usize, #[cfg(target_pointer_width = "32")] _c: u32 }

/// The counter. The bytes of a short text come right after it and `size` is their count. A long
/// text is not copied, `size` is zero and this is the start of a `Long` struct.
#[repr(C)]
pub struct Owner { rc: i64, size: usize }
#[repr(C)]
struct Long { head: Owner, text: String }
const LONG: usize = 1024;

#[repr(C)]
pub struct List { pub data: *mut u64, pub len: i64, pub cap: i64 }

static LIVE: AtomicI64 = AtomicI64::new(0);
/// Counted only in the `KOLAY_LEAK_CHECK` test, a shared counter would slow down the cores.
static COUNT: AtomicBool = AtomicBool::new(false);
pub fn count_live() { COUNT.store(true, Ordering::Relaxed) }
pub fn live() -> i64 { LIVE.load(Ordering::Relaxed) }

// ---------------------------------------------------------------- counters and the stack

/// Is the program doing several things at once? If not, counters grow like plain numbers,
/// if so, atomic instructions of the processor are used.
static THREADS: AtomicBool = AtomicBool::new(false);
pub fn set_threads(on: bool) { THREADS.store(on, Ordering::Relaxed) }

unsafe fn up(rc: *mut i64) { unsafe {
    if THREADS.load(Ordering::Relaxed) { AtomicI64::from_ptr(rc).fetch_add(1, Ordering::Relaxed); } else { *rc += 1 }
} }
/// `true` if the last owner let go
unsafe fn down(rc: *mut i64) -> bool { unsafe {
    if !THREADS.load(Ordering::Relaxed) { *rc -= 1; return *rc == 0; }
    if AtomicI64::from_ptr(rc).fetch_sub(1, Ordering::Release) != 1 { return false; }
    fence(Ordering::Acquire);
    true
} }
unsafe fn alone(rc: *mut i64) -> bool { unsafe { if THREADS.load(Ordering::Relaxed) { AtomicI64::from_ptr(rc).load(Ordering::Acquire) == 1 } else { *rc == 1 } } }
pub fn born() { if COUNT.load(Ordering::Relaxed) { LIVE.fetch_add(1, Ordering::Relaxed); } }
pub fn gone() { if COUNT.load(Ordering::Relaxed) { LIVE.fetch_sub(1, Ordering::Relaxed); } }

thread_local! {
    static LIMIT: Cell<usize> = const { Cell::new(0) };
    /// Code to call so that a program error on this thread ends only the thread
    /// and not the whole program (http requests)
    pub static ON_DIE: Cell<Option<fn()>> = const { Cell::new(None) };
    /// The number of `Shared` locks being held
    pub static LOCKS: Cell<u32> = const { Cell::new(0) };
}
/// The lowest stack address the generated code may reach. The remaining 1 MB is enough for runtime functions.
pub fn limit() -> usize { LIMIT.get() }
/// Runs generated code from here. In a browser the limit is where the free part of its stack starts, and the code
/// that runs moves it further.
pub fn call_back(f: impl FnOnce(u64)) { let at = LIMIT.get(); f(at as u64); LIMIT.set(at); }
#[cfg(target_family = "wasm")]
pub fn limit_cell() -> *mut usize { LIMIT.with(|l| l.as_ptr()) }
/// Called at the start of a thread whose stack is `size`.
/// Always inlined, so that `here` is in a frame above everything the thread will run.
#[inline(always)]
pub fn mark_stack(size: usize) {
    let here = 0u8;
    crate::trace::TOP.set(&here as *const u8 as usize);
    LIMIT.set(&here as *const u8 as usize - size + (1 << 20));
}

impl Str {
    fn of(owner: *mut Owner, ptr: *const u8, len: usize) -> Str {
        Str { owner, #[cfg(target_pointer_width = "32")] _a: 0, ptr, #[cfg(target_pointer_width = "32")] _b: 0, len, #[cfg(target_pointer_width = "32")] _c: 0 }
    }
    pub fn new(s: String) -> Str {
        if s.len() <= LONG { return Str::copy(&s); }
        born();
        // The bytes of the text are in separate memory, they do not move when the owner does.
        let (ptr, len) = (s.as_ptr(), s.len());
        Str::of(Box::into_raw(Box::new(Long { head: Owner { rc: 1, size: 0 }, text: s })) as *mut Owner, ptr, len)
    }
    /// The counter and the bytes are in a single piece of memory.
    pub fn copy(s: &str) -> Str {
        if s.is_empty() { return Str::of(std::ptr::null_mut(), std::ptr::dangling(), 0); }
        born();
        let layout = owner_layout(s.len());
        unsafe {
            let owner = std::alloc::alloc(layout) as *mut Owner;
            if owner.is_null() { std::alloc::handle_alloc_error(layout); }
            owner.write(Owner { rc: 1, size: s.len() });
            let ptr = owner.add(1) as *mut u8;
            std::ptr::copy_nonoverlapping(s.as_ptr(), ptr, s.len());
            Str::of(owner, ptr, s.len())
        }
    }
    pub fn get<'a>(&self) -> &'a str {
        if self.len == 0 { return ""; }
        unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(self.ptr, self.len)) }
    }
    fn retain(self) -> Str {
        if !self.owner.is_null() { unsafe { up(&raw mut (*self.owner).rc) } }
        self
    }
    /// `part` must be a part of this text.
    fn slice(&self, part: &str) -> Str { Str::of(self.owner, part.as_ptr(), part.len()) }
}

/// Texts cross the C boundary as three separate numbers. Passing structs follows different
/// rules on each operating system.
pub fn arg(owner: usize, ptr: usize, len: usize) -> Str { Str::of(owner as *mut Owner, ptr as *const u8, len) }

fn owner_layout(size: usize) -> std::alloc::Layout {
    std::alloc::Layout::from_size_align(std::mem::size_of::<Owner>() + size, std::mem::align_of::<Owner>()).unwrap()
}

pub extern "C" fn rt_str_release(o: *mut Owner) {
    unsafe {
        if !down(&raw mut (*o).rc) { return; }
        gone();
        match (*o).size { 0 => drop(Box::from_raw(o as *mut Long)), n => std::alloc::dealloc(o as *mut u8, owner_layout(n)) }
    }
}

// ---------------------------------------------------------------- function values

/// Sets up the header, the caller writes the captures.
pub extern "C" fn rt_fn_new(code: u64, env: *const Desc) -> *mut u64 {
    born();
    let mut v = vec![0u64; 3 + unsafe { (*env).slots }].into_boxed_slice();
    v[..3].copy_from_slice(&[1, code, env as u64]);
    Box::into_raw(v) as *mut u64
}
pub extern "C" fn rt_fn_release(f: *mut u64) {
    unsafe {
        if !down(f as *mut i64) { return; }
        let env = *f.add(2) as *const Desc;
        drop_value(f.add(3), env);
        gone();
        drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(f, 3 + (*env).slots)));
    }
}

pub unsafe fn drop_value(p: *mut u64, d: *const Desc) { unsafe {
    if !(*d).heap { return; }
    match &(*d).kind {
        Kind::Str => { let s = *(p as *const Str); if !s.owner.is_null() { rt_str_release(s.owner) } }
        Kind::List(e) => if *p != 0 { rt_list_drop(*p as *mut List, *e) },
        Kind::Box(t) => if *p != 0 { rt_box_drop(*p as *mut u64, *t) },
        Kind::Dyn(_) => if *p != 0 { rt_dyn_drop(*p as *mut u64, d) },
        Kind::Opt(t) => drop_value(p.add(1), *t),
        Kind::Res(t, e) => if *p != 0 { drop_value(p.add(1), *t) } else { drop_value(p.add(1 + (**t).slots), *e) },
        Kind::Struct(_, fs, _) => drop_fields(p, fs),
        Kind::Enum(_, cs) => { let c = &cs[*p as usize]; drop_fields(p.add(c.offset), &c.fields) }
        Kind::Map(..) => if *p != 0 { rt_map_drop(*p as *mut Map, d) },
        Kind::Tuple(ts) => { let mut o = 0; for t in ts { drop_value(p.add(o), *t); o += (**t).slots; } }
        Kind::Fn => if *p != 0 { rt_fn_release(*p as *mut u64) },
        Kind::Handle(_) => if *p != 0 { crate::tasks::rt_handle_release(*p as *mut crate::tasks::Handle) },
        _ => {}
    }
} }

unsafe fn drop_fields(p: *mut u64, fs: &[(String, *const Desc)]) { unsafe {
    let mut o = 0;
    for (_, f) in fs { drop_value(p.add(o), *f); o += (**f).slots; }
} }

/// Duplicates the memory that copied slots point to.
unsafe fn clone_fields(p: *mut u64, fs: &[(String, *const Desc)]) { unsafe {
    let mut o = 0;
    for (_, f) in fs { clone_value(p.add(o), p.add(o), *f); o += (**f).slots; }
} }

unsafe fn eq_fields(a: *const u64, b: *const u64, fs: &[(String, *const Desc)]) -> bool { unsafe {
    let mut o = 0;
    fs.iter().all(|(_, f)| { let r = eq_value(a.add(o), b.add(o), *f); o += (**f).slots; r })
} }

unsafe fn show_fields(out: &mut String, p: *const u64, fs: &[(String, *const Desc)]) { unsafe {
    let mut o = 0;
    for (i, (name, f)) in fs.iter().enumerate() {
        if i > 0 { out.push_str(", "); }
        out.push_str(name);
        out.push_str(": ");
        show_value(out, p.add(o), *f, true);
        o += (**f).slots;
    }
} }

/// A `bool` or `byte` in memory is valid only in its first byte: in a list it is one byte, elsewhere
/// the other seven bytes of its slot are not looked at.
unsafe fn small(p: *const u64) -> i64 { unsafe { *(p as *const u8) as i64 } }
unsafe fn flag(p: *const u64) -> bool { unsafe { *(p as *const u8) != 0 } }

unsafe fn copy(src: *const u64, dst: *mut u64, n: usize, d: *const Desc) { unsafe { std::ptr::copy_nonoverlapping(src as *const u8, dst as *mut u8, n * (*d).stride()) } }

unsafe fn clone_value(src: *const u64, dst: *mut u64, d: *const Desc) { unsafe {
    if src != dst as *const u64 { copy(src, dst, 1, d); }
    if !(*d).heap { return; }
    match &(*d).kind {
        Kind::Str => { (*(dst as *const Str)).retain(); }
        Kind::List(e) => if *dst != 0 { *dst = rt_list_clone(*dst as *const List, *e) as u64 },
        Kind::Box(t) => if *dst != 0 { *dst = rt_box_clone(*dst as *const u64, *t) as u64 },
        Kind::Dyn(_) => if *dst != 0 { *dst = rt_dyn_clone(*dst as *const u64, d) as u64 },
        Kind::Opt(t) => clone_value(dst.add(1), dst.add(1), *t),
        Kind::Res(t, e) => { let (o, t) = if *dst != 0 { (1, *t) } else { (1 + (**t).slots, *e) }; clone_value(dst.add(o), dst.add(o), t) }
        Kind::Struct(_, fs, _) => clone_fields(dst, fs),
        Kind::Enum(_, cs) => { let c = &cs[*dst as usize]; clone_fields(dst.add(c.offset), &c.fields) }
        Kind::Map(..) => if *dst != 0 { *dst = rt_map_clone(*dst as *const Map, d) as u64 },
        Kind::Tuple(ts) => { let mut o = 0; for t in ts { clone_value(dst.add(o), dst.add(o), *t); o += (**t).slots; } }
        Kind::Fn | Kind::Handle(_) => if *dst != 0 { up(*dst as *mut i64) },
        _ => {}
    }
} }

unsafe fn eq_value(a: *const u64, b: *const u64, d: *const Desc) -> bool { unsafe {
    match &(*d).kind {
        Kind::Int | Kind::Ptr => *a == *b,
        Kind::Bool => flag(a) == flag(b),
        Kind::Byte => small(a) == small(b),
        Kind::Float => f64::from_bits(*a) == f64::from_bits(*b),
        Kind::Str => (*(a as *const Str)).get() == (*(b as *const Str)).get(),
        Kind::Void => true,
        Kind::List(e) => {
            let (a, b) = (&*(*a as *const List), &*(*b as *const List));
            a.len == b.len && (0..a.len).all(|i| eq_value(at(a, i, *e), at(b, i, *e), *e))
        }
        Kind::Box(t) => eq_value(inside(*a), inside(*b), *t),
        Kind::Dyn(_) => {
            let ((a, t), (b, u)) = (real(*a, d), real(*b, d));
            std::ptr::eq(t, u) && eq_value(a, b, t)
        }
        Kind::Opt(t) => *a == *b && (*a == 0 || eq_value(a.add(1), b.add(1), *t)),
        Kind::Res(t, e) => *a == *b && if *a != 0 { eq_value(a.add(1), b.add(1), *t) } else {
            let o = 1 + (**t).slots;
            eq_value(a.add(o), b.add(o), *e)
        },
        Kind::Struct(_, fs, _) => eq_fields(a, b, fs),
        Kind::Enum(_, cs) => *a == *b && { let c = &cs[*a as usize]; eq_fields(a.add(c.offset), b.add(c.offset), &c.fields) },
        // The order does not matter.
        Kind::Map(k, v, pair) => {
            let (a, b) = (&*(*a as *const Map), &*(*b as *const Map));
            a.live == b.live && a.entries(*pair).all(|e| {
                b.find(e, *k, *pair).is_some_and(|j| eq_value(e.add((**k).slots), at(&b.list, j as i64, *pair).add((**k).slots), *v))
            })
        }
        Kind::Tuple(ts) => { let mut o = 0; ts.iter().all(|t| { let r = eq_value(a.add(o), b.add(o), *t); o += (**t).slots; r }) }
        // Only the same value equals itself.
        Kind::Fn | Kind::Handle(_) => *a == *b,
    }
} }

fn float_text(v: f64) -> String {
    if v.is_nan() { "nan".into() } else if v.is_infinite() { if v > 0.0 { "inf".into() } else { "-inf".into() } } else { format!("{v:?}") }
}

unsafe fn show_value(out: &mut String, p: *const u64, d: *const Desc, nested: bool) { unsafe {
    match &(*d).kind {
        Kind::Int => push_int(out, *p as i64),
        Kind::Float => out.push_str(&float_text(f64::from_bits(*p))),
        Kind::Bool => out.push_str(if flag(p) { "true" } else { "false" }),
        Kind::Byte => push_int(out, small(p)),
        Kind::Str => { let s = (*(p as *const Str)).get(); if nested { out.push_str(&format!("{s:?}")) } else { out.push_str(s) } }
        Kind::Void => out.push_str("void"),
        Kind::List(e) => {
            let l = &*(*p as *const List);
            out.push('[');
            for i in 0..l.len {
                if i > 0 { out.push_str(", "); }
                show_value(out, at(l, i, *e), *e, true);
            }
            out.push(']');
        }
        Kind::Box(t) => show_value(out, inside(*p), *t, nested),
        Kind::Dyn(_) => { let (p, t) = real(*p, d); show_value(out, p, t, nested) }
        Kind::Opt(t) => if *p == 0 { out.push_str("none") } else { show_value(out, p.add(1), *t, nested) },
        Kind::Res(t, e) => if *p != 0 { show_value(out, p.add(1), *t, nested) } else {
            out.push_str("error: ");
            show_value(out, p.add(1 + (**t).slots), *e, false);
        },
        Kind::Struct(n, fs, _) => {
            out.push_str(n);
            out.push('(');
            show_fields(out, p, fs);
            out.push(')');
        }
        Kind::Enum(n, _) if n == VALUE => write_json(out, p, d, None),
        Kind::Enum(n, cs) => {
            let c = &cs[*p as usize];
            out.push_str(&format!("{n}.{}", c.name));
            if !c.fields.is_empty() {
                out.push('(');
                show_fields(out, p.add(c.offset), &c.fields);
                out.push(')');
            }
        }
        Kind::Map(k, v, pair) => {
            let m = &*(*p as *const Map);
            if matches!((**v).kind, Kind::Void) {
                out.push_str("Set([");
                for (i, e) in m.entries(*pair).enumerate() {
                    if i > 0 { out.push_str(", "); }
                    show_value(out, e, *k, true);
                }
                out.push_str("])");
                return;
            }
            if m.live == 0 { out.push_str("[:]"); return; }
            out.push('[');
            for (i, e) in m.entries(*pair).enumerate() {
                if i > 0 { out.push_str(", "); }
                show_value(out, e, *k, true);
                out.push_str(": ");
                show_value(out, e.add((**k).slots), *v, true);
            }
            out.push(']');
        }
        Kind::Tuple(ts) => {
            out.push('(');
            let mut o = 0;
            for (i, t) in ts.iter().enumerate() {
                if i > 0 { out.push_str(", "); }
                show_value(out, p.add(o), *t, true);
                o += (**t).slots;
            }
            out.push(')');
        }
        Kind::Fn => out.push_str("fn"),
        Kind::Handle(n) => out.push_str(n),
        Kind::Ptr => out.push_str(&format!("{:#x}", *p)),
    }
} }

// ---------------------------------------------------------------- output and stopping

/// What waits to be written to the screen. All threads write to the same queue.
static OUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static TTY: OnceLock<bool> = OnceLock::new();

fn write_out(buf: &mut Vec<u8>) {
    let mut std = std::io::stdout();
    // If the reading side has closed (as in `| head`), end quietly.
    if std.write_all(buf).and_then(|_| std.flush()).is_err() { std::process::exit(0); }
    buf.clear();
}
pub fn flush() { write_out(&mut OUT.lock().unwrap_or_else(|e| e.into_inner())) }

/// The file names. The upper 32 bits of a position are the file, the lower 32 bits the line.
pub static FILES: OnceLock<Vec<String>> = OnceLock::new();
pub static ARGS: OnceLock<Vec<String>> = OnceLock::new();

pub fn die(msg: &str, line: i64) -> ! {
    flush();
    eprintln!("{msg}{}", crate::trace::text(line));
    if let (Some(f), 0) = (ON_DIE.get(), LOCKS.get()) {
        f();
        // We are in the middle of generated code and cannot go back. This thread stays here,
        // and the memory it holds is not given back.
        loop { std::thread::park(); }
    }
    std::process::exit(1)
}

pub extern "C" fn rt_print(s0: usize, s1: usize, s2: usize) { let s = arg(s0, s1, s2);
    let mut o = OUT.lock().unwrap_or_else(|e| e.into_inner());
    o.extend_from_slice(s.get().as_bytes());
    o.push(b'\n');
    if o.len() > 1 << 16 || *TTY.get_or_init(|| std::io::stdout().is_terminal()) { write_out(&mut o); }
}
/// Writes without ending the line.
pub fn print_part(t: &str) { let mut o = OUT.lock().unwrap_or_else(|e| e.into_inner()); o.extend_from_slice(t.as_bytes()); }
pub extern "C" fn rt_fail(s0: usize, s1: usize, s2: usize, line: i64) { let s = arg(s0, s1, s2); die(&format!("error: {}", s.get()), line) }
pub extern "C" fn rt_stop(s0: usize, s1: usize, s2: usize, line: i64) { let s = arg(s0, s1, s2); die(&format!("program stopped: {}", s.get()), line) }
pub extern "C" fn rt_assert(ok: i64, line: i64) { if ok == 0 { die("program stopped: an 'assert' condition was false", line) } }
pub extern "C" fn rt_trap(code: i64, line: i64) {
    die(match code {
        0 => "program stopped: a number went past the limit of 'int'",
        1 => "program stopped: division by zero",
        _ => "program stopped: functions are nested too deeply",
    }, line)
}
fn bad_index(i: i64, len: i64, line: i64) -> ! {
    die(&format!("program stopped: the list has no item {i}, {}", if len == 0 { "it is empty".into() } else { format!("the last one is {}", len - 1) }), line)
}
pub extern "C" fn rt_trap_index(i: i64, len: i64, line: i64) { bad_index(i, len, line) }

// ---------------------------------------------------------------- text

thread_local! {
    /// Text is built here and copied to a place of its size when done. No other text can be built
    /// meanwhile: the parts are values computed in advance.
    static TEXT: std::cell::UnsafeCell<String> = const { std::cell::UnsafeCell::new(String::new()) };
}
pub extern "C" fn rt_fmt_new() -> *mut String { TEXT.with(|t| { unsafe { (*t.get()).clear() }; t.get() }) }
pub extern "C" fn rt_fmt_str(b: *mut String, s0: usize, s1: usize, s2: usize) { let s = arg(s0, s1, s2); unsafe { (*b).push_str(s.get()) } }
pub extern "C" fn rt_fmt_int(b: *mut String, v: i64) { unsafe { push_int(&mut *b, v) } }
pub extern "C" fn rt_fmt_any(b: *mut String, p: *const u64, d: *const Desc) { unsafe {
    // A json text on its own is shown like any other text, without quotes.
    if let Kind::Enum(n, cs) = &(*d).kind && n == VALUE && *p == 4 { return show_value(&mut *b, p.add(cs[4].offset), cs[4].fields[0].1, false); }
    show_value(&mut *b, p, d, false)
} }
pub extern "C" fn rt_fmt_end(b: *mut String, out: *mut Str) { let b = unsafe { &mut *b }; unsafe { *out = if b.len() > LONG { Str::new(std::mem::take(b)) } else { Str::copy(b) } } }

/// Appends the built text to `s` and takes ownership of `s`. A long text with no other owner
/// grows in place.
pub extern "C" fn rt_fmt_add(b: *mut String, s0: usize, s1: usize, s2: usize, out: *mut Str) {
    let s = arg(s0, s1, s2);
    unsafe {
        let add = &*b;
        if !s.owner.is_null() && (*s.owner).size == 0 && alone(&raw mut (*s.owner).rc) {
            let text = &mut (*(s.owner as *mut Long)).text;
            if text.as_ptr() == s.ptr && text.len() == s.len {
                text.push_str(add);
                *out = Str::of(s.owner, text.as_ptr(), text.len());
                return;
            }
        }
        let mut t = String::with_capacity(s.len + add.len());
        t.push_str(s.get());
        t.push_str(add);
        *out = Str::new(t);
        if !s.owner.is_null() { rt_str_release(s.owner); }
    }
}

fn push_int(out: &mut String, v: i64) {
    let mut b = [0u8; 20];
    let (mut n, mut i) = (v.unsigned_abs(), b.len());
    loop {
        i -= 1;
        b[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 { break; }
    }
    if v < 0 { i -= 1; b[i] = b'-'; }
    out.push_str(unsafe { std::str::from_utf8_unchecked(&b[i..]) });
}

pub extern "C" fn rt_str_cmp(a0: usize, a1: usize, a2: usize, b0: usize, b1: usize, b2: usize) -> i64 { let a = arg(a0, a1, a2); let b = arg(b0, b1, b2); a.get().cmp(b.get()) as i64 }
pub extern "C" fn rt_str_len(s0: usize, s1: usize, s2: usize) -> i64 { let s = arg(s0, s1, s2); s.get().chars().count() as i64 }
pub extern "C" fn rt_str_byte_len(s0: usize, s1: usize, s2: usize) -> i64 { let s = arg(s0, s1, s2); s.len as i64 }
pub extern "C" fn rt_str_is_empty(s0: usize, s1: usize, s2: usize) -> i64 { let s = arg(s0, s1, s2); (s.len == 0) as i64 }
pub extern "C" fn rt_str_contains(s0: usize, s1: usize, s2: usize, x0: usize, x1: usize, x2: usize) -> i64 { let s = arg(s0, s1, s2); let x = arg(x0, x1, x2); s.get().contains(x.get()) as i64 }
pub extern "C" fn rt_str_starts_with(s0: usize, s1: usize, s2: usize, x0: usize, x1: usize, x2: usize) -> i64 { let s = arg(s0, s1, s2); let x = arg(x0, x1, x2); s.get().starts_with(x.get()) as i64 }
pub extern "C" fn rt_str_ends_with(s0: usize, s1: usize, s2: usize, x0: usize, x1: usize, x2: usize) -> i64 { let s = arg(s0, s1, s2); let x = arg(x0, x1, x2); s.get().ends_with(x.get()) as i64 }
pub extern "C" fn rt_str_trim(s0: usize, s1: usize, s2: usize, out: *mut Str) { let s = arg(s0, s1, s2); unsafe { *out = s.slice(s.get().trim()).retain() } }
/// Removes only the line ends at the end
pub extern "C" fn rt_str_trim_end(s0: usize, s1: usize, s2: usize, out: *mut Str) { let s = arg(s0, s1, s2); unsafe { *out = s.slice(s.get().trim_end_matches(['\r', '\n'])).retain() } }
pub extern "C" fn rt_str_upper(s0: usize, s1: usize, s2: usize, out: *mut Str) { let s = arg(s0, s1, s2); unsafe { *out = Str::new(s.get().to_uppercase()) } }
pub extern "C" fn rt_str_lower(s0: usize, s1: usize, s2: usize, out: *mut Str) { let s = arg(s0, s1, s2); unsafe { *out = Str::new(s.get().to_lowercase()) } }
/// In Turkish and Azerbaijani, i-İ and ı-I are pairs.
pub extern "C" fn rt_str_upper_in(s0: usize, s1: usize, s2: usize, l0: usize, l1: usize, l2: usize, out: *mut Str) {
    let (s, l) = (arg(s0, s1, s2), arg(l0, l1, l2));
    let t = if dotted(l.get()) { s.get().replace('i', "İ").to_uppercase() } else { s.get().to_uppercase() };
    unsafe { *out = Str::new(t) }
}
pub extern "C" fn rt_str_lower_in(s0: usize, s1: usize, s2: usize, l0: usize, l1: usize, l2: usize, out: *mut Str) {
    let (s, l) = (arg(s0, s1, s2), arg(l0, l1, l2));
    let t = if dotted(l.get()) { s.get().replace('İ', "i").replace('I', "ı").to_lowercase() } else { s.get().to_lowercase() };
    unsafe { *out = Str::new(t) }
}
fn dotted(lang: &str) -> bool { matches!(lang, "tr" | "az") }
pub extern "C" fn rt_str_replace(s0: usize, s1: usize, s2: usize, a0: usize, a1: usize, a2: usize, b0: usize, b1: usize, b2: usize, out: *mut Str) { let s = arg(s0, s1, s2); let a = arg(a0, a1, a2); let b = arg(b0, b1, b2); unsafe { *out = Str::new(s.get().replace(a.get(), b.get())) } }

/// Writes a `T!` value to memory. If T is one slot, `value` is its bits.
pub unsafe fn put_res(out: *mut u64, r: Result<Option<u64>, String>, slots: usize) { unsafe {
    std::ptr::write_bytes(out, 0, 1 + slots + 3);
    match r {
        Ok(v) => { *out = 1; if let Some(v) = v { *out.add(1) = v; } }
        Err(e) => *(out.add(1 + slots) as *mut Str) = Str::new(e),
    }
} }
pub extern "C" fn rt_str_to_int(s0: usize, s1: usize, s2: usize, out: *mut u64) { let s = arg(s0, s1, s2);
    let r = s.get().trim().parse::<i64>().map(|v| Some(v as u64)).map_err(|_| format!("cannot convert \"{}\" to int", s.get()));
    unsafe { put_res(out, r, 1) }
}
pub extern "C" fn rt_str_to_float(s0: usize, s1: usize, s2: usize, out: *mut u64) { let s = arg(s0, s1, s2);
    let r = s.get().trim().parse::<f64>().map(|v| Some(v.to_bits())).map_err(|_| format!("cannot convert \"{}\" to float", s.get()));
    unsafe { put_res(out, r, 1) }
}

/// Loop results: (found, new position, part). The part does not increase the counter.
unsafe fn put_part(out: *mut u64, s: &Str, r: Option<(usize, &str)>) { unsafe {
    match r {
        None => *out = 0,
        Some((pos, part)) => { *out = 1; *out.add(1) = pos as u64; *(out.add(2) as *mut Str) = s.slice(part); }
    }
} }
pub extern "C" fn rt_next_line(s0: usize, s1: usize, s2: usize, pos: i64, out: *mut u64) { let s = arg(s0, s1, s2);
    let t = s.get();
    let pos = pos as usize;
    let r = (pos < t.len()).then(|| {
        let rest = &t[pos..];
        let (line, next) = match memchr(rest.as_bytes()) { Some(i) => (&rest[..i], pos + i + 1), None => (rest, t.len()) };
        (next, line.strip_suffix('\r').unwrap_or(line))
    });
    unsafe { put_part(out, &s, r) }
}
fn memchr(b: &[u8]) -> Option<usize> {
    // Checks eight bytes at a time, which is clearly faster on long lines.
    const LO: u64 = 0x0101010101010101;
    let mut i = 0;
    while i + 8 <= b.len() {
        let x = u64::from_le_bytes(b[i..i + 8].try_into().unwrap()) ^ (LO * b'\n' as u64);
        let hit = x.wrapping_sub(LO) & !x & (LO << 7);
        if hit != 0 { return Some(i + hit.trailing_zeros() as usize / 8); }
        i += 8;
    }
    b[i..].iter().position(|c| *c == b'\n').map(|k| i + k)
}
pub extern "C" fn rt_next_char(s0: usize, s1: usize, s2: usize, pos: i64, out: *mut u64) { let s = arg(s0, s1, s2);
    let rest = &s.get()[pos as usize..];
    let r = rest.chars().next().map(|c| (pos as usize + c.len_utf8(), &rest[..c.len_utf8()]));
    unsafe { put_part(out, &s, r) }
}
pub extern "C" fn rt_next_split(s0: usize, s1: usize, s2: usize, sep0: usize, sep1: usize, sep2: usize, pos: i64, out: *mut u64) { let s = arg(s0, s1, s2); let sep = arg(sep0, sep1, sep2);
    // At the end the position is larger than the length: "a," has two parts and the second is empty.
    let (t, sep, pos) = (s.get(), sep.get(), pos as usize);
    let r = (pos <= t.len()).then(|| {
        let rest = &t[pos..];
        match (!sep.is_empty()).then(|| rest.find(sep)).flatten() {
            Some(i) => (pos + i + sep.len(), &rest[..i]),
            None => (t.len() + 1, rest),
        }
    });
    unsafe { put_part(out, &s, r) }
}

// ---------------------------------------------------------------- list

pub extern "C" fn rt_list_new(_cap: i64) -> *mut List {
    born();
    Box::into_raw(Box::new(List { data: std::ptr::dangling_mut(), len: 0, cap: 0 }))
}
// ---------------------------------------------------------------- fields that are kept apart

/// What the address 0 stands for. It is only used for a `T?` without a value, all of its slots are zero.
/// Moving a value out of it writes zeros, which changes nothing.
static NONE: [AtomicI64; MOST] = [const { AtomicI64::new(0) }; MOST];
const MOST: usize = 4096;
fn inside(p: u64) -> *const u64 { if p == 0 { NONE.as_ptr() as *const u64 } else { p as *const u64 } }
pub extern "C" fn rt_box_none() -> *const u64 { inside(0) }

/// Takes over the value at `v`.
pub extern "C" fn rt_box_new(v: *const u64, d: *const Desc) -> *mut u64 {
    unsafe {
        if matches!((*d).kind, Kind::Opt(_)) && *v == 0 && (*d).slots <= MOST { return std::ptr::null_mut(); }
        born();
        let p = std::alloc::alloc(layout(1, d)) as *mut u64;
        if p.is_null() { std::alloc::handle_alloc_error(layout(1, d)); }
        copy(v, p, 1, d);
        p
    }
}
/// Before the value is changed in place, a missing one also needs memory of its own.
pub extern "C" fn rt_box_open(p: *mut u64, d: *const Desc) -> *mut u64 {
    if !p.is_null() { return p; }
    born();
    let p = unsafe { std::alloc::alloc_zeroed(layout(1, d)) } as *mut u64;
    if p.is_null() { std::alloc::handle_alloc_error(layout(1, d)); }
    p
}
pub extern "C" fn rt_box_clone(p: *const u64, d: *const Desc) -> *mut u64 {
    unsafe {
        born();
        let n = std::alloc::alloc(layout(1, d)) as *mut u64;
        if n.is_null() { std::alloc::handle_alloc_error(layout(1, d)); }
        clone_value(p, n, d);
        n
    }
}
thread_local! {
    /// Memory waiting to be cleaned up. A long chain would use up the stack if each part cleaned the next.
    static WAITING: std::cell::RefCell<(bool, Vec<Part>)> = const { std::cell::RefCell::new((false, vec![])) };
}
/// Memory with a value `d` at `value`
struct Part { memory: *mut u64, value: *mut u64, d: *const Desc, size: std::alloc::Layout }

fn clean(p: Part) {
    let mut next = Some(p);
    if WAITING.with_borrow_mut(|w| { if w.0 { w.1.extend(next.take()); } std::mem::replace(&mut w.0, true) }) { return; }
    while let Some(p) = next {
        unsafe {
            drop_value(p.value, p.d);
            gone();
            std::alloc::dealloc(p.memory as *mut u8, p.size);
        }
        next = WAITING.with_borrow_mut(|w| w.1.pop());
    }
    WAITING.with_borrow_mut(|w| w.0 = false);
}
pub extern "C" fn rt_box_drop(p: *mut u64, d: *const Desc) { clean(Part { memory: p, value: p, d, size: layout(1, d) }) }

// ---------------------------------------------------------------- values of a trait

/// The value itself and its type
unsafe fn real(p: u64, d: *const Desc) -> (*const u64, *const Desc) { unsafe {
    let (Kind::Dyn(ts), p) = (&(*d).kind, inside(p)) else { unreachable!() };
    struct Empty(Desc);
    unsafe impl Sync for Empty {}
    static EMPTY: Empty = Empty(Desc { slots: 0, heap: false, kind: Kind::Void });
    // Zero is a value that was moved away.
    if *p == 0 { (p, &EMPTY.0) } else { (p.add(1), ts[*p as usize - 1]) }
} }
fn dyn_layout(d: *const Desc) -> std::alloc::Layout { std::alloc::Layout::array::<u64>(1 + unsafe { (*d).slots }).unwrap() }

/// Takes over the value at `v`, whose type is `d`, the one with this number.
pub extern "C" fn rt_dyn_new(number: i64, v: *const u64, d: *const Desc) -> *mut u64 {
    unsafe {
        born();
        let p = std::alloc::alloc(dyn_layout(d)) as *mut u64;
        if p.is_null() { std::alloc::handle_alloc_error(dyn_layout(d)); }
        *p = number as u64;
        std::ptr::copy_nonoverlapping(v, p.add(1), (*d).slots);
        p
    }
}
pub extern "C" fn rt_dyn_clone(p: *const u64, d: *const Desc) -> *mut u64 {
    unsafe {
        let (v, t) = real(p as u64, d);
        let n = rt_dyn_new(*p as i64, v, t);
        clone_value(v, n.add(1), t);
        n
    }
}
pub extern "C" fn rt_dyn_drop(p: *mut u64, d: *const Desc) {
    let (v, t) = unsafe { real(p as u64, d) };
    clean(Part { memory: p, value: v as *mut u64, d: t, size: dyn_layout(t) })
}

fn layout(cap: i64, d: *const Desc) -> std::alloc::Layout {
    let size = (cap as usize).checked_mul(unsafe { (*d).stride() });
    size.and_then(|n| std::alloc::Layout::from_size_align(n, 8).ok()).unwrap_or_else(|| die("program stopped: the list does not fit in memory", 0))
}
unsafe fn free_data(l: *mut List, d: *const Desc) { unsafe {
    if (*l).cap > 0 && (*d).slots > 0 { std::alloc::dealloc((*l).data as *mut u8, layout((*l).cap, d)); }
} }
pub unsafe fn grow(l: *mut List, d: *const Desc, need: i64) { unsafe {
    if need <= (*l).cap || (*d).slots == 0 { return; }
    let cap = need.max((*l).cap * 2).max(if (*d).stride() == 1 { 32 } else { 4 });
    let new = layout(cap, d);
    let p = if (*l).cap == 0 { std::alloc::alloc(new) } else { std::alloc::realloc((*l).data as *mut u8, layout((*l).cap, d), new.size()) };
    if p.is_null() { std::alloc::handle_alloc_error(new); }
    (*l).data = p as *mut u64;
    (*l).cap = cap;
} }
pub unsafe fn at(l: *const List, i: i64, d: *const Desc) -> *mut u64 { unsafe { (*l).data.byte_add(i as usize * (*d).stride()) } }
/// Shifts elements that may overlap.
unsafe fn shift(l: *mut List, from: i64, to: i64, n: i64, d: *const Desc) { unsafe {
    std::ptr::copy(at(l, from, d) as *const u8, at(l, to, d) as *mut u8, n as usize * (*d).stride())
} }

pub extern "C" fn rt_list_drop(l: *mut List, d: *const Desc) {
    unsafe {
        rt_clear(l, d);
        free_data(l, d);
        gone();
        drop(Box::from_raw(l));
    }
}
pub extern "C" fn rt_list_clone(l: *const List, d: *const Desc) -> *mut List {
    unsafe {
        let n = rt_list_new(0);
        grow(n, d, (*l).len);
        if (*d).heap { for i in 0..(*l).len { clone_value(at(l, i, d), at(n, i, d), d); } } else { copy((*l).data, (*n).data, (*l).len as usize, d); }
        (*n).len = (*l).len;
        n
    }
}
pub extern "C" fn rt_push(l: *mut List, v: *const u64, d: *const Desc) {
    unsafe {
        grow(l, d, (*l).len + 1);
        copy(v, at(l, (*l).len, d), 1, d);
        (*l).len += 1;
    }
}
pub extern "C" fn rt_pop(l: *mut List, d: *const Desc, out: *mut u64) {
    unsafe {
        std::ptr::write_bytes(out, 0, 1 + (*d).slots);
        if (*l).len == 0 { return; }
        (*l).len -= 1;
        *out = 1;
        copy(at(l, (*l).len, d), out.add(1), 1, d);
    }
}
pub extern "C" fn rt_get(l: *const List, i: i64, d: *const Desc, out: *mut u64) {
    unsafe {
        std::ptr::write_bytes(out, 0, 1 + (*d).slots);
        if i < 0 || i >= (*l).len { return; }
        *out = 1;
        clone_value(at(l, i, d), out.add(1), d);
    }
}
/// `list[from..to]`, a copy of a part
pub extern "C" fn rt_part(l: *const List, from: i64, to: i64, d: *const Desc, line: i64) -> *mut List {
    unsafe {
        let len = (*l).len;
        if from < 0 || to > len || from > to { die(&format!("program stopped: the range {from}..{to} does not fit a list of {len}"), line) }
        let n = rt_list_new(0);
        grow(n, d, to - from);
        for i in from..to { clone_value(at(l, i, d), at(n, i - from, d), d); }
        (*n).len = to - from;
        n
    }
}
/// How many numbers are in (from..to).step(step)?
pub extern "C" fn rt_range_count(from: i64, to: i64, step: i64, inclusive: i64, line: i64) -> i64 {
    if step == 0 { die("program stopped: the step of a range cannot be 0", line) }
    let (way, step) = if step > 0 { (to as i128 - from as i128, step as i128) } else { (from as i128 - to as i128, -(step as i128)) };
    let way = way + (inclusive != 0) as i128;
    if way <= 0 { 0 } else { ((way + step - 1) / step).min(i64::MAX as i128) as i64 }
}
pub extern "C" fn rt_range_last(first: i64, count: i64, step: i64) -> i64 { first.wrapping_add((count - 1).wrapping_mul(step)) }
pub extern "C" fn rt_insert(l: *mut List, i: i64, v: *const u64, d: *const Desc, line: i64) {
    unsafe {
        let len = (*l).len;
        if i < 0 || i > len { bad_index(i, len, line) }
        grow(l, d, len + 1);
        shift(l, i, i + 1, len - i, d);
        copy(v, at(l, i, d), 1, d);
        (*l).len += 1;
    }
}
pub extern "C" fn rt_remove(l: *mut List, i: i64, d: *const Desc, line: i64, out: *mut u64) {
    unsafe {
        let len = (*l).len;
        if i < 0 || i >= len { bad_index(i, len, line) }
        *out = 1;
        copy(at(l, i, d), out.add(1), 1, d);
        shift(l, i + 1, i, len - i - 1, d);
        (*l).len -= 1;
    }
}
pub extern "C" fn rt_swap(l: *mut List, i: i64, j: i64, d: *const Desc, line: i64) {
    unsafe {
        for k in [i, j] { if k < 0 || k >= (*l).len { bad_index(k, (*l).len, line) } }
        if i != j { std::ptr::swap_nonoverlapping(at(l, i, d) as *mut u8, at(l, j, d) as *mut u8, (*d).stride()); }
    }
}
pub extern "C" fn rt_clear(l: *mut List, d: *const Desc) {
    unsafe {
        if (*d).heap { for i in 0..(*l).len { drop_value(at(l, i, d), d); } }
        (*l).len = 0;
    }
}
pub extern "C" fn rt_reverse(l: *mut List, d: *const Desc) {
    unsafe { for i in 0..(*l).len / 2 { std::ptr::swap_nonoverlapping(at(l, i, d) as *mut u8, at(l, (*l).len - 1 - i, d) as *mut u8, (*d).stride()); } }
}
pub extern "C" fn rt_sort(l: *mut List, d: *const Desc) {
    unsafe {
        let n = (*l).len as usize;
        let p = (*l).data;
        match (*d).kind {
            Kind::Int => std::slice::from_raw_parts_mut(p as *mut i64, n).sort_unstable(),
            Kind::Float => std::slice::from_raw_parts_mut(p as *mut f64, n).sort_unstable_by(f64::total_cmp),
            Kind::Byte => std::slice::from_raw_parts_mut(p as *mut u8, n).sort_unstable(),
            _ => std::slice::from_raw_parts_mut(p as *mut Str, n).sort_by(|a, b| a.get().cmp(b.get())),
        }
    }
}
/// The order that sorts the list: the index of the smallest item comes first. Equal items keep their order.
pub extern "C" fn rt_order(l: *const List, down: i64, d: *const Desc) -> *mut List {
    unsafe {
        let n = (*l).len;
        let mut order: Vec<i64> = (0..n).collect();
        let p = |i: i64| at(l, i, d);
        let cmp = |a: i64, b: i64| match (*d).kind {
            Kind::Float => f64::from_bits(*p(a)).total_cmp(&f64::from_bits(*p(b))),
            Kind::Byte => small(p(a)).cmp(&small(p(b))),
            Kind::Str => (*(p(a) as *const Str)).get().cmp((*(p(b) as *const Str)).get()),
            _ => (*p(a) as i64).cmp(&(*p(b) as i64)),
        };
        if down != 0 { order.sort_by(|a, b| cmp(*b, *a)) } else { order.sort_by(|a, b| cmp(*a, *b)) }
        crate::native::put_list(order)
    }
}
/// Puts the items in the given order. `order` holds every index once.
pub extern "C" fn rt_arrange(l: *mut List, order: *const List, d: *const Desc) {
    unsafe {
        let (n, size) = ((*l).len as usize, (*d).stride());
        let old = std::slice::from_raw_parts((*l).data as *const u8, n * size).to_vec();
        for i in 0..n {
            let from = *((*order).data as *const i64).add(i) as usize;
            std::ptr::copy_nonoverlapping(old.as_ptr().add(from * size), at(l, i as i64, d) as *mut u8, size);
        }
    }
}
pub extern "C" fn rt_contains(l: *const List, v: *const u64, d: *const Desc) -> i64 {
    unsafe { (0..(*l).len).any(|i| eq_value(at(l, i, d), v, d)) as i64 }
}
pub extern "C" fn rt_join(l: *const List, sep0: usize, sep1: usize, sep2: usize, out: *mut Str) { let sep = arg(sep0, sep1, sep2);
    unsafe {
        let items = std::slice::from_raw_parts((*l).data as *const Str, (*l).len as usize);
        *out = Str::new(items.iter().map(|s| s.get()).collect::<Vec<_>>().join(sep.get()));
    }
}
pub extern "C" fn rt_eq(a: *const u64, b: *const u64, d: *const Desc) -> i64 { unsafe { eq_value(a, b, d) as i64 } }

// ---------------------------------------------------------------- Map

/// Entries are stored in `list` in the order they were added (key, value). `index` finds them
/// by hash: if the lower 32 bits are 0 the place is empty, if n it is entry n-1. The upper 32
/// bits are the upper half of the hash, so wrong entries are not looked at. A removed entry leaves
/// a gap, and the list is compacted when there are too many gaps.
/// `list` and `live` must be the first fields, the generated code reads them directly.
#[repr(C)]
pub struct Map { list: List, live: i64, holes: i64, hashes: Vec<u64>, index: Vec<u64> }

/// The mark of a removed entry in `index`
const GONE: u32 = u32::MAX;
const HIGH: u64 = !0 << 32;

static SEED: OnceLock<ahash::RandomState> = OnceLock::new();

/// The hash of a gap is zero, a real hash is never zero.
unsafe fn hash_key(k: *const u64, d: *const Desc) -> u64 { unsafe {
    let seed = SEED.get_or_init(Default::default);
    (match (*d).kind {
        Kind::Str => seed.hash_one((*(k as *const Str)).get()),
        Kind::Int => seed.hash_one(*k),
        _ => { let mut h = seed.build_hasher(); hash_value(k, d, &mut h); h.finish() }
    }) | 1 << 63
} }

/// Values that are equal give the same hash.
unsafe fn hash_value(p: *const u64, d: *const Desc, h: &mut ahash::AHasher) { unsafe {
    let fields = |p: *const u64, fs: &[(String, *const Desc)], h: &mut ahash::AHasher| { let mut o = 0; for (_, f) in fs { hash_value(p.add(o), *f, h); o += (**f).slots; } };
    match &(*d).kind {
        Kind::Bool => h.write_u64(flag(p) as u64),
        Kind::Byte => h.write_u64(small(p) as u64),
        Kind::Str => (*(p as *const Str)).get().hash(h),
        Kind::Opt(t) => { h.write_u64(*p); if *p != 0 { hash_value(p.add(1), *t, h) } }
        Kind::Struct(_, fs, _) => fields(p, fs, h),
        Kind::Enum(_, cs) => { h.write_u64(*p); let c = &cs[*p as usize]; fields(p.add(c.offset), &c.fields, h) }
        Kind::Tuple(ts) => { let mut o = 0; for t in ts { hash_value(p.add(o), *t, h); o += (**t).slots; } }
        // Other types cannot be keys.
        _ => h.write_u64(*p),
    }
} }

impl Map {
    fn empty() -> Map { Map { list: List { data: std::ptr::dangling_mut(), len: 0, cap: 0 }, live: 0, holes: 0, hashes: vec![], index: vec![] } }

    /// The addresses of the entries, skipping gaps
    unsafe fn entries(&self, pair: *const Desc) -> impl Iterator<Item = *mut u64> { self.hashes.iter().enumerate().filter(|(_, h)| **h != 0).map(move |(i, _)| unsafe { at(&self.list, i as i64, pair) }) }

    unsafe fn find(&self, key: *const u64, kd: *const Desc, pair: *const Desc) -> Option<usize> { unsafe {
        if self.live == 0 { return None; }
        self.find_hash(key, hash_key(key, kd), kd, pair).map(|(_, e)| e)
    } }
    /// The place in `index` and the number of the entry
    unsafe fn find_hash(&self, key: *const u64, h: u64, kd: *const Desc, pair: *const Desc) -> Option<(usize, usize)> { unsafe {
        if self.index.is_empty() { return None; }
        let mask = self.index.len() - 1;
        let mut i = h as usize & mask;
        loop {
            let x = self.index[i];
            if x == 0 { return None; }
            if (x ^ h) & HIGH == 0 && x as u32 != GONE {
                let e = x as u32 as usize - 1;
                if eq_value(at(&self.list, e as i64, pair), key, kd) { return Some((i, e)); }
            }
            i = (i + 1) & mask;
        }
    } }
    fn link(index: &mut [u64], h: u64, entry: usize) {
        let mask = index.len() - 1;
        let mut i = h as usize & mask;
        while index[i] != 0 { i = (i + 1) & mask; }
        index[i] = h & HIGH | (entry as u64 + 1);
    }
    fn rebuild(&mut self, size: usize) {
        self.index.clear();
        self.index.resize(size, 0);
        for (e, h) in self.hashes.iter().enumerate() { Map::link(&mut self.index, *h, e); }
    }
    /// Closes the gaps. `rebuild` is needed afterwards.
    unsafe fn compact(&mut self, pair: *const Desc) { unsafe {
        let mut to = 0;
        for i in 0..self.hashes.len() {
            if self.hashes[i] == 0 { continue; }
            if i != to {
                copy(at(&self.list, i as i64, pair), at(&self.list, to as i64, pair), 1, pair);
                self.hashes[to] = self.hashes[i];
            }
            to += 1;
        }
        self.hashes.truncate(to);
        self.list.len = to as i64;
        self.holes = 0;
    } }
    /// Takes ownership of the key and the value.
    unsafe fn set(&mut self, k: *mut u64, v: *const u64, kd: *const Desc, vd: *const Desc, pair: *const Desc) { unsafe {
        let h = hash_key(k, kd);
        if let Some((_, e)) = self.find_hash(k, h, kd, pair) {
            let old = at(&self.list, e as i64, pair).add((*kd).slots);
            drop_value(old, vd);
            std::ptr::copy_nonoverlapping(v, old, (*vd).slots);
            drop_value(k, kd);
            return;
        }
        // At most three quarters full. Gaps also take up space in `index`.
        if (self.hashes.len() + 1) * 4 > self.index.len() * 3 {
            if self.holes > 0 { self.compact(pair); }
            self.rebuild(((self.hashes.len() + 1) * 2).next_power_of_two().max(8));
        }
        let n = self.hashes.len();
        if n >= GONE as usize - 1 { die("program stopped: the Map is too large", 0) }
        grow(&mut self.list, pair, n as i64 + 1);
        let e = at(&self.list, n as i64, pair);
        std::ptr::copy_nonoverlapping(k, e, (*kd).slots);
        std::ptr::copy_nonoverlapping(v, e.add((*kd).slots), (*vd).slots);
        self.list.len += 1;
        self.live += 1;
        self.hashes.push(h);
        Map::link(&mut self.index, h, n);
    } }
}

unsafe fn map_parts(d: *const Desc) -> (*const Desc, *const Desc, *const Desc) {
    match unsafe { &(*d).kind } { Kind::Map(k, v, p) => (*k, *v, *p), _ => unreachable!() }
}

pub extern "C" fn rt_map_new() -> *mut Map {
    born();
    Box::into_raw(Box::new(Map::empty()))
}
pub extern "C" fn rt_map_drop(m: *mut Map, d: *const Desc) {
    unsafe {
        let (_, _, p) = map_parts(d);
        rt_clear(&mut (*m).list, p);
        free_data(&mut (*m).list, p);
        gone();
        drop(Box::from_raw(m));
    }
}
pub extern "C" fn rt_map_clone(m: *const Map, d: *const Desc) -> *mut Map {
    unsafe {
        let (_, _, p) = map_parts(d);
        let (n, m) = (rt_map_new(), &*m);
        grow(&mut (*n).list, p, m.live);
        for (i, e) in m.entries(p).enumerate() { clone_value(e, at(&(*n).list, i as i64, p), p); }
        (*n).list.len = m.live;
        (*n).live = m.live;
        (*n).hashes = m.hashes.iter().copied().filter(|h| *h != 0).collect();
        if m.holes == 0 { (*n).index = m.index.clone(); } else { (*n).rebuild(m.index.len()); }
        n
    }
}
pub extern "C" fn rt_map_set(m: *mut Map, k: *mut u64, v: *const u64, d: *const Desc) {
    unsafe { let (kd, vd, p) = map_parts(d); (*m).set(k, v, kd, vd, p) }
}
/// The address of the value. If the key is missing, the program stops.
pub extern "C" fn rt_map_at(m: *const Map, k: *const u64, d: *const Desc, line: i64) -> *mut u64 {
    unsafe {
        let (kd, _, p) = map_parts(d);
        match (*m).find(k, kd, p) {
            Some(e) => at(&(*m).list, e as i64, p).add((*kd).slots),
            None => { let mut s = String::new(); show_value(&mut s, k, kd, true); die(&format!("program stopped: the Map has no key {s}"), line) }
        }
    }
}
/// The address of the value, or 0
pub extern "C" fn rt_map_look(m: *const Map, k: *const u64, d: *const Desc) -> *mut u64 {
    unsafe {
        let (kd, _, p) = map_parts(d);
        (*m).find(k, kd, p).map_or(std::ptr::null_mut(), |e| at(&(*m).list, e as i64, p).add((*kd).slots))
    }
}
pub extern "C" fn rt_map_get(m: *const Map, k: *const u64, d: *const Desc, out: *mut u64) {
    unsafe {
        let (kd, vd, p) = map_parts(d);
        std::ptr::write_bytes(out, 0, 1 + (*vd).slots);
        if let Some(e) = (*m).find(k, kd, p) { *out = 1; clone_value(at(&(*m).list, e as i64, p).add((*kd).slots), out.add(1), vd); }
    }
}
pub extern "C" fn rt_map_has(m: *const Map, k: *const u64, d: *const Desc) -> i64 {
    unsafe { let (kd, _, p) = map_parts(d); (*m).find(k, kd, p).is_some() as i64 }
}
pub extern "C" fn rt_map_remove(m: *mut Map, k: *const u64, d: *const Desc, out: *mut u64) {
    unsafe {
        let (kd, vd, p) = map_parts(d);
        std::ptr::write_bytes(out, 0, 1 + (*vd).slots);
        let m = &mut *m;
        let Some((slot, e)) = m.find_hash(k, hash_key(k, kd), kd, p) else { return };
        let entry = at(&m.list, e as i64, p);
        *out = 1;
        std::ptr::copy_nonoverlapping(entry.add((*kd).slots), out.add(1), (*vd).slots);
        drop_value(entry, kd);
        // Cleaning up a zeroed entry does nothing.
        std::ptr::write_bytes(entry, 0, (*p).slots);
        m.hashes[e] = 0;
        m.index[slot] = GONE as u64;
        m.live -= 1;
        m.holes += 1;
        if m.holes > m.live + 16 {
            m.compact(p);
            m.rebuild(((m.hashes.len() + 1) * 2).next_power_of_two().max(8));
        }
    }
}
/// Puts copies of the items of a list into a new Set.
pub extern "C" fn rt_set_new(l: *const List, d: *const Desc) -> *mut Map {
    unsafe {
        let (kd, vd, p) = map_parts(d);
        let m = rt_map_new();
        let mut key = vec![0u64; (*kd).slots.max(1)];
        for i in 0..(*l).len {
            clone_value(at(&*l, i, kd), key.as_mut_ptr(), kd);
            (*m).set(key.as_mut_ptr(), std::ptr::dangling(), kd, vd, p);
        }
        m
    }
}
/// Takes ownership of the item. Was it not there before?
pub extern "C" fn rt_set_add(m: *mut Map, k: *mut u64, d: *const Desc) -> i64 {
    unsafe {
        let ((kd, vd, p), before) = (map_parts(d), (*m).live);
        (*m).set(k, std::ptr::dangling(), kd, vd, p);
        ((*m).live > before) as i64
    }
}
/// Was it there?
pub extern "C" fn rt_set_remove(m: *mut Map, k: *const u64, d: *const Desc) -> i64 {
    let mut found = 0u64;
    rt_map_remove(m, k, d, &mut found);
    found as i64
}
/// The number of entries to loop over, including gaps
pub extern "C" fn rt_map_span(m: *const Map) -> i64 { unsafe { (*m).list.len } }
/// Is this number the place of a removed entry?
pub extern "C" fn rt_map_hole(m: *const Map, i: i64) -> i64 { unsafe { ((&(*m).hashes)[i as usize] == 0) as i64 } }
pub extern "C" fn rt_map_clear(m: *mut Map, d: *const Desc) {
    unsafe {
        let (_, _, p) = map_parts(d);
        rt_clear(&mut (*m).list, p);
        ((*m).live, (*m).holes) = (0, 0);
        (*m).hashes.clear();
        (*m).index.clear();
    }
}
/// A copy of the keys if `values` is 0, of the values if it is 1
pub extern "C" fn rt_map_column(m: *const Map, values: i64, d: *const Desc) -> *mut List {
    unsafe {
        let (kd, vd, p) = map_parts(d);
        let (cd, off) = if values != 0 { (vd, (*kd).slots) } else { (kd, 0) };
        let l = rt_list_new(0);
        grow(l, cd, (*m).live);
        for (i, e) in (*m).entries(p).enumerate() { clone_value(e.add(off), at(l, i as i64, cd), cd); }
        (*l).len = (*m).live;
        l
    }
}

/// The entries of a Map<str, str>
pub unsafe fn map_pairs<'a>(m: *const Map) -> Vec<(&'a str, &'a str)> { unsafe {
    let pair = Desc { slots: 6, heap: true, kind: Kind::Void };
    (*m).entries(&pair).map(|e| { let [k, v] = &*(e as *const [Str; 2]); (k.get(), v.get()) }).collect()
} }

/// A new Map<str, str>. If a key comes twice, the last one stays.
pub unsafe fn new_map(items: Vec<(String, String)>) -> *mut Map { unsafe {
    let word = || Desc { slots: 3, heap: true, kind: Kind::Str };
    let (k, v) = (word(), word());
    let pair = Desc { slots: 6, heap: true, kind: Kind::Tuple(vec![&k, &v]) };
    let m = rt_map_new();
    for (a, b) in items {
        let (mut a, b) = (Str::new(a), Str::new(b));
        (*m).set(&raw mut a as *mut u64, &raw const b as *const u64, &k, &v, &pair);
    }
    m
} }

// ---------------------------------------------------------------- json

pub extern "C" fn rt_json_parse(s0: usize, s1: usize, s2: usize, d: *const Desc, out: *mut u64) {
    let s = arg(s0, s1, s2);
    unsafe {
        if let Err(e) = crate::json::parse(s.get()).and_then(|j| build_value(&j, d, out).map_err(|e| format!("json: {e}"))) { put_res(out, Err(e), (*d).slots); }
    }
}
/// Writes the value in the form `T!`. If it does not fit the type, nothing is left in memory and the caller writes the error.
pub unsafe fn build_value(j: &crate::json::Json, d: *const Desc, out: *mut u64) -> Result<(), String> { unsafe {
    std::ptr::write_bytes(out, 0, 1 + (*d).slots + 3);
    let mut path = String::new();
    let r = build(j, d, out.add(1), &mut path);
    if r.is_ok() { *out = 1; } else { drop_value(out.add(1), d); }
    r.map_err(|e| if path.is_empty() { e } else { format!("{}: {e}", path.trim_start_matches('.')) })
} }

/// `out` must be zeroed. Even after an error, `out` can still be cleaned up.
unsafe fn build(j: &crate::json::Json, d: *const Desc, out: *mut u64, path: &mut String) -> Result<(), String> { unsafe {
    use crate::json::Json;
    let wrong = |want: &str| Err(format!("expected {want}, found {}", j.describe()));
    match (&(*d).kind, j) {
        (Kind::Int, Json::Num(n)) => *out = n.parse::<i64>().map_err(|_| format!("expected int, found {n}"))? as u64,
        (Kind::Int, _) => return wrong("int"),
        (Kind::Float, Json::Num(n)) => *out = n.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("{n} does not fit in float"))?.to_bits(),
        (Kind::Float, _) => return wrong("float"),
        (Kind::Bool, Json::Bool(b)) => *(out as *mut u8) = *b as u8,
        (Kind::Bool, _) => return wrong("bool"),
        (Kind::Byte, Json::Num(n)) => *(out as *mut u8) = n.parse::<u8>().map_err(|_| format!("expected a number from 0 to 255, found {n}"))?,
        (Kind::Byte, _) => return wrong("byte"),
        (Kind::Str, Json::Str(s)) => *(out as *mut Str) = Str::copy(s),
        (Kind::Str, _) => return wrong("str"),
        (Kind::Box(t), _) => {
            *out = rt_box_open(std::ptr::null_mut(), *t) as u64;
            build(j, *t, *out as *mut u64, path)?;
        }
        (Kind::Opt(_), Json::Null) => {}
        (Kind::Opt(t), _) => { *out = 1; build(j, *t, out.add(1), path)?; }
        (Kind::List(e), Json::List(items)) => {
            let l = rt_list_new(0);
            *out = l as u64;
            grow(l, *e, items.len() as i64);
            for (i, x) in items.iter().enumerate() {
                let len = path.len();
                path.push_str(&format!("[{i}]"));
                let p = at(l, i as i64, *e);
                std::ptr::write_bytes(p as *mut u8, 0, (**e).stride());
                (*l).len += 1;
                build(x, *e, p, path)?;
                path.truncate(len);
            }
        }
        (Kind::List(_), _) => return wrong("a list"),
        (Kind::Tuple(ts), Json::List(items)) if ts.len() == items.len() => {
            let mut o = 0;
            for (i, (x, t)) in items.iter().zip(ts).enumerate() {
                let len = path.len();
                path.push_str(&format!("[{i}]"));
                build(x, *t, out.add(o), path)?;
                path.truncate(len);
                o += (**t).slots;
            }
        }
        (Kind::Tuple(ts), _) => return wrong(&format!("a list of {} items", ts.len())),
        (Kind::Map(k, v, p), Json::List(items)) if matches!((**v).kind, Kind::Void) => {
            let m = rt_map_new();
            *out = m as u64;
            let mut key = vec![0u64; (**k).slots.max(1)];
            for (i, x) in items.iter().enumerate() {
                let len = path.len();
                path.push_str(&format!("[{i}]"));
                key.fill(0);
                if let Err(e) = build(x, *k, key.as_mut_ptr(), path) { drop_value(key.as_mut_ptr(), *k); return Err(e); }
                (*m).set(key.as_mut_ptr(), std::ptr::dangling(), *k, *v, *p);
                path.truncate(len);
            }
        }
        (Kind::Map(_, v, _), _) if matches!((**v).kind, Kind::Void) => return wrong("a list"),
        (Kind::Map(k, v, p), Json::Object(items)) => {
            let m = rt_map_new();
            *out = m as u64;
            let mut val = vec![0u64; (**v).slots.max(1)];
            for (name, x) in items {
                let len = path.len();
                path.push_str(&format!(".{name}"));
                val.fill(0);
                if let Err(e) = build(x, *v, val.as_mut_ptr(), path) { drop_value(val.as_mut_ptr(), *v); return Err(e); }
                let mut key = Str::copy(name);
                (*m).set(&mut key as *mut Str as *mut u64, val.as_ptr(), *k, *v, *p);
                path.truncate(len);
            }
        }
        (Kind::Struct(_, fs, defaults), Json::Object(items)) => {
            // The defaults are first made in a separate place, they come back through an address because of the form `T!`.
            let n = (*d).slots;
            let mut def = vec![0u64; n + 4];
            if !defaults.code.is_null() {
                let f: extern "C" fn(u64, u64) = std::mem::transmute(defaults.code);
                call_back(|limit| f(limit, def.as_mut_ptr() as u64));
            }
            let mut r = Ok(());
            let mut o = 0;
            for (i, (name, f)) in fs.iter().enumerate() {
                let (size, len) = ((**f).slots, path.len());
                let optional = matches!((**f).kind, Kind::Opt(_));
                // If the same name is written twice, the last one counts.
                match items.iter().rev().find(|(k, _)| k == name) {
                    Some((_, x)) => {
                        path.push_str(&format!(".{name}"));
                        r = build(x, *f, out.add(o), path);
                    }
                    None if defaults.has[i] => {
                        std::ptr::copy_nonoverlapping(def.as_ptr().add(1 + o), out.add(o), size);
                        def[1 + o..1 + o + size].fill(0);
                    }
                    None if optional => {}
                    None => r = Err(format!("'{name}' is missing")),
                }
                if r.is_err() { break; }
                path.truncate(len);
                o += size;
            }
            drop_value(def.as_mut_ptr().add(1), d);
            return r;
        }
        (Kind::Struct(..), _) => return wrong("an object"),
        (Kind::Enum(n, cs), _) if n == VALUE => {
            let k = match j {
                Json::Null => 0, Json::Bool(_) => 1, Json::Str(_) => 4, Json::List(_) => 5, Json::Object(_) => 6,
                Json::Num(n) => if n.parse::<i64>().is_ok() { 2 } else { 3 },
            };
            *out = k as u64;
            if let Some((_, f)) = cs[k].fields.first() { build(j, *f, out.add(cs[k].offset), path)?; }
        }
        (Kind::Enum(_, cs), _) => {
            // A case without fields is "name", one with fields is {"name": {...}}.
            let empty = vec![];
            let (name, items) = match j {
                Json::Str(s) => (s, &empty),
                Json::Object(v) if v.len() == 1 => match &v[0] { (n, Json::Object(items)) => (n, items), _ => return wrong("an enum case") },
                _ => return wrong("an enum case"),
            };
            let Some(k) = cs.iter().position(|c| c.name == *name) else {
                return Err(format!("unknown \"{name}\", possible values: {}", cs.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ")));
            };
            *out = k as u64;
            let mut o = cs[k].offset;
            for (name, f) in &cs[k].fields {
                let len = path.len();
                match items.iter().rev().find(|(k, _)| k == name) {
                    Some((_, x)) => { path.push_str(&format!(".{name}")); build(x, *f, out.add(o), path)?; }
                    None if matches!((**f).kind, Kind::Opt(_)) => {}
                    None => return Err(format!("'{name}' is missing")),
                }
                path.truncate(len);
                o += (**f).slots;
            }
        }
        (Kind::Map(..), _) => return wrong("an object"),
        _ => return Err("this type cannot be read from json".into()),
    }
    Ok(())
} }

pub extern "C" fn rt_json_text(p: *const u64, d: *const Desc, pretty: i64, out: *mut Str) {
    unsafe {
        let mut s = String::new();
        // A value for a database. Bytes would become a list of numbers in json.
        if let (2, Kind::List(e)) = (pretty, &(*d).kind) && matches!((**e).kind, Kind::Byte) {
            let l = *p as *const List;
            s.push('x');
            if !l.is_null() { for i in 0..(*l).len { s.push_str(&format!("{:02x}", *(at(l, i, *e) as *const u8))); } }
            *out = Str::new(s);
            return;
        }
        write_json(&mut s, p, d, if pretty == 1 { Some(0) } else { None });
        *out = Str::new(s);
    }
}

/// The name of the enum that holds any json value. No type of a program can have a '.' in its name.
pub const VALUE: &str = "json.Value";

pub unsafe fn write_json(out: &mut String, p: *const u64, d: *const Desc, indent: Option<usize>) { unsafe {
    let inner = indent.map(|n| n + 1);
    let line = |out: &mut String, n: Option<usize>| if let Some(n) = n { out.push('\n'); out.push_str(&"  ".repeat(n)); };
    let fields = |out: &mut String, p: *const u64, fs: &[(String, *const Desc)], n: Option<usize>| {
        out.push('{');
        let mut o = 0;
        for (i, (name, f)) in fs.iter().enumerate() {
            if i > 0 { out.push(','); }
            line(out, n.map(|n| n + 1));
            crate::json::quote(out, name);
            out.push_str(if n.is_some() { ": " } else { ":" });
            write_json(out, p.add(o), *f, n.map(|n| n + 1));
            o += (**f).slots;
        }
        if !fs.is_empty() { line(out, n); }
        out.push('}');
    };
    match &(*d).kind {
        Kind::Int => push_int(out, *p as i64),
        // JSON has no nan or infinity, null is written.
        Kind::Float => { let v = f64::from_bits(*p); if v.is_finite() { out.push_str(&float_text(v)) } else { out.push_str("null") } }
        Kind::Bool => out.push_str(if flag(p) { "true" } else { "false" }),
        Kind::Byte => push_int(out, small(p)),
        Kind::Str => crate::json::quote(out, (*(p as *const Str)).get()),
        Kind::Box(t) => write_json(out, inside(*p), *t, indent),
        Kind::Dyn(_) => { let (p, t) = real(*p, d); write_json(out, p, t, indent) }
        Kind::Opt(t) => if *p == 0 { out.push_str("null") } else { write_json(out, p.add(1), *t, indent) },
        Kind::List(e) => {
            let l = &*(*p as *const List);
            out.push('[');
            for i in 0..l.len {
                if i > 0 { out.push(','); }
                line(out, inner);
                write_json(out, at(l, i, *e), *e, inner);
            }
            if l.len > 0 { line(out, indent); }
            out.push(']');
        }
        Kind::Tuple(ts) => {
            out.push('[');
            let mut o = 0;
            for (i, t) in ts.iter().enumerate() {
                if i > 0 { out.push(','); }
                line(out, inner);
                write_json(out, p.add(o), *t, inner);
                o += (**t).slots;
            }
            line(out, indent);
            out.push(']');
        }
        Kind::Map(k, v, pair) => {
            let m = &*(*p as *const Map);
            if matches!((**v).kind, Kind::Void) {
                out.push('[');
                for (i, e) in m.entries(*pair).enumerate() {
                    if i > 0 { out.push(','); }
                    line(out, inner);
                    write_json(out, e, *k, inner);
                }
                if m.live > 0 { line(out, indent); }
                out.push(']');
                return;
            }
            out.push('{');
            for (i, e) in m.entries(*pair).enumerate() {
                if i > 0 { out.push(','); }
                line(out, inner);
                crate::json::quote(out, (*(e as *const Str)).get());
                out.push_str(if indent.is_some() { ": " } else { ":" });
                write_json(out, e.add((**k).slots), *v, inner);
            }
            if m.live > 0 { line(out, indent); }
            out.push('}');
        }
        Kind::Struct(_, fs, _) => fields(out, p, fs, indent),
        Kind::Enum(n, cs) if n == VALUE => {
            let c = &cs[*p as usize];
            match c.fields.first() { Some((_, f)) => write_json(out, p.add(c.offset), *f, indent), None => out.push_str("null") }
        }
        Kind::Enum(_, cs) => {
            let c = &cs[*p as usize];
            if c.fields.is_empty() { return crate::json::quote(out, &c.name); }
            out.push('{');
            line(out, inner);
            crate::json::quote(out, &c.name);
            out.push_str(if indent.is_some() { ": " } else { ":" });
            fields(out, p.add(c.offset), &c.fields, inner);
            line(out, indent);
            out.push('}');
        }
        Kind::Void | Kind::Res(..) | Kind::Fn | Kind::Handle(_) | Kind::Ptr => unreachable!("rejected by the compiler"),
    }
} }

// ---------------------------------------------------------------- numbers, files, environment

pub extern "C" fn rt_fmod(a: f64, b: f64) -> f64 { a % b }
pub extern "C" fn rt_sqrt(a: f64) -> f64 { a.sqrt() }
/// Rounds to the given number of decimals, halves go away from zero.
pub extern "C" fn rt_round(a: f64, digits: i64) -> f64 {
    let m = 10f64.powi(digits.clamp(-400, 400) as i32);
    let big = a * m;
    // At this size there are no digits left to round.
    if !big.is_finite() || (digits > 0 && big.abs() >= 4503599627370496.0) { return a }
    if m == 0.0 { return 0.0 }
    big.round() / m
}
pub extern "C" fn rt_to_byte(v: i64, line: i64) -> i64 {
    if !(0..=255).contains(&v) { die(&format!("program stopped: {v} does not fit in 'byte' (0 to 255)"), line) }
    v
}
pub extern "C" fn rt_float_to_int(v: f64, line: i64) -> i64 {
    if !(v > -9223372036854777856.0 && v < 9223372036854775808.0) { die(&format!("program stopped: {} does not fit in 'int'", float_text(v)), line) }
    v as i64
}

pub fn io_text(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "file not found".into(),
        std::io::ErrorKind::PermissionDenied => "permission denied".into(),
        std::io::ErrorKind::IsADirectory => "this is a folder".into(),
        _ => e.to_string(),
    }
}
thread_local! { static STATE: Cell<u64> = Cell::new(std::hash::BuildHasher::hash_one(&std::hash::RandomState::new(), 1u8) | 1); }
/// Neighbouring seeds must not give similar numbers, so the bits are mixed first (splitmix64).
pub fn seed(n: i64) {
    let mut z = (n as u64).wrapping_add(0x9E3779B97F4A7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
    STATE.set((z ^ (z >> 31)) | 1);
}
/// For games and experiments, not for making passwords (xorshift64*).
pub fn random() -> u64 {
    let mut x = STATE.get();
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    STATE.set(x);
    x.wrapping_mul(0x2545F4914F6CDD1D)
}
/// Both ends included
pub extern "C" fn rt_random_int(from: i64, to: i64, line: i64) -> i64 {
    if from > to { die(&format!("program stopped: random.int({from}, {to}): the first number is larger"), line) }
    let n = (to as i128 - from as i128 + 1) as u128;
    // Two 64-bit numbers make the bias too small to measure.
    let r = ((random() as u128) << 64 | random() as u128) % n;
    (from as i128 + r as i128) as i64
}
pub extern "C" fn rt_random_float() -> f64 { (random() >> 11) as f64 / (1u64 << 53) as f64 }

/// All functions the generated code can use.
#[macro_export]
macro_rules! table { ($name:ident: $($n:ident)*) => { pub fn $name() -> Vec<(&'static str, *const u8)> { vec![$((stringify!($n), $n as *const u8)),*] } } }
pub fn symbols() -> Vec<(&'static str, *const u8)> { [own(), crate::tasks::symbols(), crate::ffi::symbols(), crate::net::symbols(), crate::process::symbols(), crate::native::symbols(), crate::libs::cli::symbols(), crate::libs::data::symbols(), crate::libs::sqlite::symbols()].concat() }
table! { own:
    rt_str_release rt_fn_new rt_fn_release rt_print rt_fail rt_stop rt_assert rt_trap rt_trap_index
    rt_fmt_new rt_fmt_str rt_fmt_int rt_fmt_any rt_fmt_end rt_fmt_add
    rt_str_cmp rt_str_len rt_str_byte_len rt_str_is_empty rt_str_contains rt_str_starts_with rt_str_ends_with
    rt_str_trim rt_str_trim_end rt_str_upper rt_str_lower rt_str_upper_in rt_str_lower_in rt_str_replace rt_str_to_int rt_str_to_float
    rt_next_line rt_next_char rt_next_split
    rt_box_none rt_box_new rt_box_open rt_box_clone rt_box_drop rt_dyn_new rt_dyn_clone rt_dyn_drop
    rt_list_new rt_list_drop rt_list_clone rt_push rt_pop rt_get rt_part rt_range_count rt_range_last rt_insert rt_remove rt_swap rt_clear rt_reverse
    rt_sort rt_order rt_arrange rt_contains rt_join rt_eq
    rt_map_new rt_map_drop rt_map_clone rt_map_set rt_map_at rt_map_look rt_map_get rt_map_has rt_map_remove rt_map_clear rt_map_column rt_map_span rt_map_hole rt_set_new rt_set_add rt_set_remove
    rt_json_parse rt_json_text
    rt_fmod rt_sqrt rt_round rt_float_to_int rt_to_byte rt_random_int
}
