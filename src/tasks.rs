//! Things that run at the same time: `Task`, `Shared`, `Channel` and `parallel_map`.
use crate::runtime::*;
use std::any::Any;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

/// The stack of a task. Only addresses are reserved, memory fills up as it is used.
pub const STACK: usize = 64 << 20;

/// `rc` must be the first field, the generated code increases it directly.
#[repr(C)]
pub struct Handle { rc: i64, kind: Obj }

enum Obj { Task(Arc<Task>), Shared(Shared), Channel(Channel), Native(Box<dyn Any + Send + Sync>) }

struct Task { done: Mutex<bool>, ready: Condvar, value: Words, desc: Shape, owner: AtomicU64 }
struct Shared { lock: Lock, value: Words, desc: Shape }
struct Channel { queue: Mutex<(VecDeque<Box<[u64]>>, bool)>, ready: Condvar, desc: Shape }

/// The slots of the value. The locks decide who owns them and when.
struct Words(*mut [u64]);
/// Type descriptions live as long as the program and do not change.
#[derive(Clone, Copy)]
struct Shape(*const Desc);
unsafe impl Send for Words {}
unsafe impl Sync for Words {}
unsafe impl Send for Shape {}
unsafe impl Sync for Shape {}

impl Words {
    fn new(d: *const Desc) -> Words { Words(Box::into_raw(vec![0u64; unsafe { (*d).slots }].into_boxed_slice())) }
    fn ptr(&self) -> *mut u64 { self.0 as *mut u64 }
}
impl Drop for Words { fn drop(&mut self) { unsafe { drop(Box::from_raw(self.0)) } } }
impl Drop for Task { fn drop(&mut self) { unsafe { drop_value(self.value.ptr(), self.desc.0) } } }
impl Drop for Shared { fn drop(&mut self) { unsafe { drop_value(self.value.ptr(), self.desc.0) } } }
impl Drop for Channel {
    fn drop(&mut self) {
        for v in &mut get(&self.queue).0 { unsafe { drop_value(v.as_mut_ptr(), self.desc.0) } }
    }
}

fn get<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

fn handle(kind: Obj) -> *mut Handle { born(); Box::into_raw(Box::new(Handle { rc: 1, kind })) }

pub fn new_native(v: Box<dyn Any + Send + Sync>) -> *mut Handle { handle(Obj::Native(v)) }
pub unsafe fn native<'a>(h: *const Handle) -> &'a (dyn Any + Send + Sync) {
    match unsafe { h.as_ref() } { Some(Handle { kind: Obj::Native(v), .. }) => &**v, _ => die("program stopped: this object is empty", 0) }
}

/// The non-zero number of this thread
fn me() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    thread_local! { static ID: u64 = NEXT.fetch_add(1, Ordering::Relaxed); }
    ID.with(|i| *i)
}

pub extern "C" fn rt_handle_release(h: *mut Handle) {
    unsafe {
        if AtomicI64::from_ptr(&raw mut (*h).rc).fetch_sub(1, Ordering::AcqRel) != 1 { return; }
        // A task nobody waited for is waited for here, no work is forgotten in the background.
        if let Obj::Task(t) = &(*h).kind {
            if t.owner.load(Ordering::Relaxed) != me() {
                finish(t);
                // The thread of the task may hold its last share for a moment longer, the result is not left to it.
                drop_value(t.value.ptr(), t.desc.0);
                std::ptr::write_bytes(t.value.ptr(), 0, (*t.desc.0).slots);
            }
        }
        gone();
        drop(Box::from_raw(h));
    }
}

// ---------------------------------------------------------------- Task

struct Raw(*mut u64);
unsafe impl Send for Raw {}

/// Runs `code(stack limit, f, address of the result)` on a new thread.
pub extern "C" fn rt_spawn(f: *mut u64, code: extern "C" fn(usize, *mut u64, *mut u64), d: *const Desc) -> *mut Handle {
    let t = Arc::new(Task { done: Mutex::new(false), ready: Condvar::new(), value: Words::new(d), desc: Shape(d), owner: AtomicU64::new(0) });
    let (mine, f) = (t.clone(), Raw(f));
    let run = move || {
        let f = f;
        mark_stack(STACK);
        mine.owner.store(me(), Ordering::Relaxed);
        code(limit(), f.0, mine.value.ptr());
        rt_fn_release(f.0);
        *get(&mine.done) = true;
        mine.ready.notify_all();
    };
    if let Err(e) = std::thread::Builder::new().stack_size(STACK).spawn(run) { die(&format!("program stopped: cannot start a new task, there may be too many ({e})"), 0) }
    handle(Obj::Task(t))
}
fn finish(t: &Task) {
    let mut done = get(&t.done);
    if !*done { drop(done); flush(); done = get(&t.done); }
    while !*done { done = t.ready.wait(done).unwrap_or_else(|e| e.into_inner()); }
}

/// Waits for the task and returns the address of its result.
pub extern "C" fn rt_task_wait(h: *const Handle, line: i64) -> *mut u64 {
    let Obj::Task(t) = (unsafe { &(*h).kind }) else { unreachable!() };
    if t.owner.load(Ordering::Relaxed) == me() { die("program stopped: a task cannot wait for itself", line) }
    finish(t);
    t.value.ptr()
}
/// Adds an unnamed task to the list. `l` is zero for the first task.
pub extern "C" fn rt_group_add(l: *mut List, h: *mut Handle, d: *const Desc) -> *mut List {
    unsafe {
        let l = if l.is_null() { rt_list_new(0) } else { l };
        // Finished tasks are dropped before the list grows, so a long-running loop does not fill the memory.
        if (*l).len == (*l).cap && (*l).len >= 64 {
            let mut kept = 0;
            for i in 0..(*l).len {
                let h = *at(l, i, d) as *mut Handle;
                if rt_task_done(h) != 0 { rt_handle_release(h); } else { *at(l, kept, d) = h as u64; kept += 1; }
            }
            (*l).len = kept;
        }
        let h = h as u64;
        rt_push(l, &h, d);
        l
    }
}
pub extern "C" fn rt_task_done(h: *const Handle) -> i64 {
    let Obj::Task(t) = (unsafe { &(*h).kind }) else { unreachable!() };
    *get(&t.done) as i64
}

// ---------------------------------------------------------------- Shared

/// A lock taken with one atomic step when free. It knows its owner, so it catches the
/// same thread taking it twice.
struct Lock { owner: AtomicU64, waiting: AtomicU32, m: Mutex<()>, c: Condvar }

impl Lock {
    fn try_take(&self) -> bool { self.owner.compare_exchange(0, me(), Ordering::SeqCst, Ordering::Relaxed).is_ok() }
    fn take(&self, line: i64) {
        if self.try_take() { return; }
        if self.owner.load(Ordering::Relaxed) == me() { die("program stopped: this Shared is already open and cannot be used again from inside", line) }
        for _ in 0..100 {
            std::hint::spin_loop();
            if self.try_take() { return; }
        }
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let mut g = get(&self.m);
        while !self.try_take() { g = self.c.wait(g).unwrap_or_else(|e| e.into_inner()); }
        self.waiting.fetch_sub(1, Ordering::SeqCst);
    }
    fn give(&self) {
        self.owner.store(0, Ordering::SeqCst);
        if self.waiting.load(Ordering::SeqCst) > 0 {
            let _g = get(&self.m);
            self.c.notify_one();
        }
    }
}

/// Takes ownership of the value.
pub extern "C" fn rt_shared_new(v: *const u64, d: *const Desc) -> *mut Handle {
    let value = Words::new(d);
    unsafe { std::ptr::copy_nonoverlapping(v, value.ptr(), (*d).slots); }
    handle(Obj::Shared(Shared { lock: Lock { owner: AtomicU64::new(0), waiting: AtomicU32::new(0), m: Mutex::new(()), c: Condvar::new() }, value, desc: Shape(d) }))
}
fn shared<'a>(h: *const Handle) -> &'a Shared { match unsafe { &(*h).kind } { Obj::Shared(s) => s, _ => unreachable!() } }

/// Locks, and returns the address of the value inside.
pub extern "C" fn rt_shared_open(h: *const Handle, line: i64) -> *mut u64 {
    let s = shared(h);
    s.lock.take(line);
    LOCKS.set(LOCKS.get() + 1);
    s.value.ptr()
}
pub extern "C" fn rt_shared_close(h: *const Handle) {
    shared(h).lock.give();
    LOCKS.set(LOCKS.get() - 1);
}

// ---------------------------------------------------------------- Channel

pub extern "C" fn rt_channel_new(d: *const Desc) -> *mut Handle {
    handle(Obj::Channel(Channel { queue: Mutex::new((VecDeque::new(), false)), ready: Condvar::new(), desc: Shape(d) }))
}
fn channel<'a>(h: *const Handle) -> &'a Channel { match unsafe { &(*h).kind } { Obj::Channel(c) => c, _ => unreachable!() } }

/// Takes ownership of the value.
pub extern "C" fn rt_channel_send(h: *const Handle, v: *const u64, line: i64) {
    let c = channel(h);
    let v: Box<[u64]> = unsafe { std::slice::from_raw_parts(v, (*c.desc.0).slots) }.into();
    let mut q = get(&c.queue);
    if q.1 { drop(q); die("program stopped: a value was sent to a closed channel", line) }
    q.0.push_back(v);
    drop(q);
    c.ready.notify_one();
}
/// Waits until a value comes. Gives `none` if the channel is closed and empty.
pub extern "C" fn rt_channel_receive(h: *const Handle, out: *mut u64) {
    let c = channel(h);
    let n = unsafe { (*c.desc.0).slots };
    let mut q = get(&c.queue);
    if q.0.is_empty() && !q.1 { drop(q); flush(); q = get(&c.queue); }
    while q.0.is_empty() && !q.1 { q = c.ready.wait(q).unwrap_or_else(|e| e.into_inner()); }
    unsafe {
        std::ptr::write_bytes(out, 0, 1 + n);
        if let Some(v) = q.0.pop_front() { *out = 1; std::ptr::copy_nonoverlapping(v.as_ptr(), out.add(1), n); }
    }
}
pub extern "C" fn rt_channel_close(h: *const Handle) {
    let c = channel(h);
    get(&c.queue).1 = true;
    c.ready.notify_all();
}

// ---------------------------------------------------------------- parallel_map

/// Does not return until all elements are done, so the given addresses stay valid.
struct Job { list: *const List, f: *const u64, out: *mut List, code: extern "C" fn(usize, *const List, *const u64, *mut List, i64), next: AtomicUsize, len: usize }
unsafe impl Sync for Job {}

pub extern "C" fn rt_parallel_map(list: *const List, f: *const u64, code: extern "C" fn(usize, *const List, *const u64, *mut List, i64), d: *const Desc) -> *mut List {
    let out = rt_list_new(0);
    let len = unsafe { (*list).len };
    unsafe {
        grow(out, d, len);
        std::ptr::write_bytes((*out).data as *mut u8, 0, len as usize * (*d).stride());
        (*out).len = len;
    }
    let job = Job { list, f, out, code, next: AtomicUsize::new(0), len: len as usize };
    // For work that waits (such as downloading pages), more threads than cores are started.
    let workers = job.len.min(16.max(2 * std::thread::available_parallelism().map_or(4, |n| n.get())));
    let work = |job: &Job| loop {
        let i = job.next.fetch_add(1, Ordering::Relaxed);
        if i >= job.len { return; }
        (job.code)(limit(), job.list, job.f, job.out, i as i64);
    };
    if workers <= 1 { work(&job); return out; }
    std::thread::scope(|s| for _ in 0..workers {
        let job = &job;
        let r = std::thread::Builder::new().stack_size(STACK).spawn_scoped(s, move || { mark_stack(STACK); work(job) });
        if let Err(e) = r { die(&format!("program stopped: cannot start a new task ({e})"), 0) }
    });
    out
}

crate::table! { symbols:
    rt_handle_release rt_spawn rt_task_wait rt_task_done rt_group_add rt_shared_new rt_shared_open rt_shared_close
    rt_channel_new rt_channel_send rt_channel_receive rt_channel_close rt_parallel_map
}
