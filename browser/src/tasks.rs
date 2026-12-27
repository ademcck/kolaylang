//! `Task`, `Shared`, `Channel` and `parallel_map` for a page, where only one thing runs at a time.
//!
//! A task runs to its end at the moment it is started. That is one of the orders in which the computer could have
//! run it too, so a correct program gives a correct result. Only a task that waits for something its starter does
//! later cannot go on, and the program stops with a message.
use crate::runtime::*;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

/// `rc` must be the first field, the generated code increases it directly.
#[repr(C)]
pub struct Handle { rc: i64, kind: Obj }

enum Obj { Task(Words), Shared(Cell<bool>, Words), Channel(RefCell<VecDeque<Words>>, Cell<bool>, *const Desc), Native(Box<dyn Any + Send + Sync>) }

/// The slots of a value, which is cleaned up with them.
struct Words(Box<[u64]>, *const Desc);
impl Words {
    fn new(d: *const Desc) -> Words { Words(vec![0u64; unsafe { (*d).slots }].into_boxed_slice(), d) }
    unsafe fn of(v: *const u64, d: *const Desc) -> Words { Words(unsafe { std::slice::from_raw_parts(v, (*d).slots) }.into(), d) }
    fn ptr(&self) -> *mut u64 { self.0.as_ptr() as *mut u64 }
}
impl Drop for Words { fn drop(&mut self) { unsafe { drop_value(self.ptr(), self.1) } } }

fn handle(kind: Obj) -> *mut Handle { born(); Box::into_raw(Box::new(Handle { rc: 1, kind })) }
fn kind<'a>(h: *const Handle) -> &'a Obj { unsafe { &(*h).kind } }

pub fn new_native(v: Box<dyn Any + Send + Sync>) -> *mut Handle { handle(Obj::Native(v)) }
pub unsafe fn native<'a>(h: *const Handle) -> &'a (dyn Any + Send + Sync) {
    match unsafe { h.as_ref() } { Some(Handle { kind: Obj::Native(v), .. }) => &**v, _ => die("program stopped: this object is empty", 0) }
}

pub extern "C" fn rt_handle_release(h: *mut Handle) {
    unsafe {
        (*h).rc -= 1;
        if (*h).rc != 0 { return; }
        gone();
        drop(Box::from_raw(h));
    }
}

pub extern "C" fn rt_spawn(f: *mut u64, code: extern "C" fn(u64, u64, u64), d: *const Desc) -> *mut Handle {
    let v = Words::new(d);
    call_back(|limit| code(limit, f as u64, v.ptr() as u64));
    rt_fn_release(f);
    handle(Obj::Task(v))
}
pub extern "C" fn rt_task_wait(h: *const Handle, _line: i64) -> *mut u64 { match kind(h) { Obj::Task(v) => v.ptr(), _ => unreachable!() } }
pub extern "C" fn rt_task_done(_: *const Handle) -> i64 { 1 }
/// Adds an unnamed task to the list. `l` is zero for the first task.
pub extern "C" fn rt_group_add(l: *mut List, h: *mut Handle, d: *const Desc) -> *mut List {
    let l = if l.is_null() { rt_list_new(0) } else { l };
    // It has already ended, and nobody asks for its result.
    unsafe { while (*l).len > 0 { (*l).len -= 1; rt_handle_release(*at(l, (*l).len, d) as *mut Handle); } }
    rt_push(l, &(h as u64), d);
    l
}

/// Takes ownership of the value.
pub extern "C" fn rt_shared_new(v: *const u64, d: *const Desc) -> *mut Handle { handle(Obj::Shared(Cell::new(false), unsafe { Words::of(v, d) })) }
pub extern "C" fn rt_shared_open(h: *const Handle, line: i64) -> *mut u64 {
    let Obj::Shared(open, v) = kind(h) else { unreachable!() };
    if open.replace(true) { die("program stopped: this Shared is already open and cannot be used again from inside", line) }
    v.ptr()
}
pub extern "C" fn rt_shared_close(h: *const Handle) { if let Obj::Shared(open, _) = kind(h) { open.set(false) } }

pub extern "C" fn rt_channel_new(d: *const Desc) -> *mut Handle { handle(Obj::Channel(RefCell::default(), Cell::new(false), d)) }
/// Takes ownership of the value.
pub extern "C" fn rt_channel_send(h: *const Handle, v: *const u64, line: i64) {
    let Obj::Channel(q, closed, d) = kind(h) else { unreachable!() };
    if closed.get() { die("program stopped: a value was sent to a closed channel", line) }
    q.borrow_mut().push_back(unsafe { Words::of(v, *d) });
}
/// Gives `none` if the channel is closed and empty.
pub extern "C" fn rt_channel_receive(h: *const Handle, out: *mut u64) {
    let Obj::Channel(q, closed, d) = kind(h) else { unreachable!() };
    let v = q.borrow_mut().pop_front();
    if v.is_none() && !closed.get() { die("program stopped: nothing was sent to this channel yet. In a web page a task runs to its end before the next line, so start the one that sends first", 0) }
    unsafe {
        let n = (**d).slots;
        std::ptr::write_bytes(out, 0, 1 + n);
        if let Some(mut v) = v { *out = 1; std::ptr::copy_nonoverlapping(v.ptr(), out.add(1), n); v.0.fill(0); }
    }
}
pub extern "C" fn rt_channel_close(h: *const Handle) { if let Obj::Channel(_, closed, _) = kind(h) { closed.set(true) } }

pub extern "C" fn rt_parallel_map(list: *const List, f: *const u64, code: extern "C" fn(u64, u64, u64, u64, i64), d: *const Desc) -> *mut List {
    let out = rt_list_new(0);
    unsafe {
        let len = (*list).len;
        grow(out, d, len);
        std::ptr::write_bytes((*out).data as *mut u8, 0, len as usize * (*d).stride());
        (*out).len = len;
        for i in 0..len { call_back(|limit| code(limit, list as u64, f as u64, out as u64, i)); }
    }
    out
}

crate::table! { symbols:
    rt_handle_release rt_spawn rt_task_wait rt_task_done rt_group_add rt_shared_new rt_shared_open rt_shared_close
    rt_channel_new rt_channel_send rt_channel_receive rt_channel_close rt_parallel_map
}
