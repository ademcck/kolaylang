//! Shows how a program got to the place where it stopped.
//!
//! The generated code does no work for this. Every call in it leaves the address it returns to on the stack, and
//! `Image::calls` knows the line for each of these addresses. The functions written in Rust in between have no
//! such list, so their part of the stack is searched for the next known address.
use crate::image::Call;
use crate::runtime::FILES;
use std::cell::Cell;
use std::sync::OnceLock;

pub struct Code { pub base: usize, pub size: usize, pub names: Vec<String>, pub places: Vec<(u32, u64)>, pub calls: Vec<Call> }
pub static CODE: OnceLock<Code> = OnceLock::new();

thread_local! {
    /// The upper end of the stack that belongs to the generated code
    pub static TOP: Cell<usize> = const { Cell::new(0) };
}

impl Code {
    fn call(&self, back: usize) -> Option<&Call> {
        let at = back.checked_sub(self.base)? as u32;
        self.calls.binary_search_by_key(&at, |c| c.at).ok().map(|i| &self.calls[i])
    }
    fn inside(&self, a: usize) -> bool { a.wrapping_sub(self.base) < self.size }

    /// Follows the calls from the return address at `at`, the first of which must leave the generated code. Old
    /// addresses that are left on the stack do not pass this check. Returns the place where the calls began.
    unsafe fn follow<'c>(&'c self, mut at: usize, top: usize, out: &mut Vec<&'c Call>) -> Option<usize> { unsafe {
        let mut call = self.call(*(at as *const usize)).filter(|c| c.native)?;
        loop {
            out.push(call);
            // The frame holds the frame of the caller, and above it the address it returns to.
            // On ARM the functions written in Rust put both below their own values, so the chain of frames is followed.
            let next = if cfg!(target_arch = "aarch64") { *((at - 8) as *const usize) + 8 } else { at + 8 + call.frame as usize + 8 };
            if next <= at || next >= top || next % 8 != 0 { return None; }
            at = next;
            let back = *(at as *const usize);
            match self.call(back) {
                Some(c) if !c.native => call = c,
                None if !self.inside(back) => return Some(at),
                _ => return None,
            }
        }
    } }

    /// The calls on the stack of this thread, the last one first
    fn calls(&self) -> Vec<&Call> {
        let (mut out, top) = (vec![], TOP.get());
        let mut at = (&raw const out as usize + 7) & !7;
        while at + 8 < top {
            let mut some = vec![];
            match unsafe { self.follow(at, top, &mut some) } {
                Some(end) => { out.extend(some); at = end; }
                None => at += 8,
            }
        }
        out
    }
}

/// `line`: the place of the error, 0 if a library written in Rust reports it.
pub fn text(line: i64) -> String {
    let place = |l: u64| {
        let file = FILES.get().and_then(|f| f.get((l >> 32) as usize)).map_or("", |s| s);
        format!("{file}:{}", l & 0xffff_ffff)
    };
    const FIRST: usize = 9;
    const LAST: usize = 3;
    let show = |(name, l): (&str, u64)| if name == "program" { place(l) } else { format!("{} in {name}", place(l)) };
    let mut all: Vec<(&str, u64)> = vec![];
    if let Some(c) = CODE.get() {
        for p in c.calls().into_iter().flat_map(|k| k.places.iter().rev()) {
            let (f, l) = c.places[*p as usize];
            // The body that starts a task has nothing of its own.
            if c.names[f as usize] != "task" { all.push((&c.names[f as usize], l)); }
        }
    }
    match all.first_mut() { Some(f) if line != 0 => f.1 = line as u64, None if line != 0 => all.push(("program", line as u64)), _ => {} }
    let mut out = String::new();
    for (i, c) in all.iter().enumerate() {
        if i >= FIRST && i + LAST < all.len() {
            if i == FIRST { out += &format!("\n      ... {} more calls ...", all.len() - FIRST - LAST); }
            continue;
        }
        out += &if i == 0 { format!("\n  --> {}", show(*c)) } else { format!("\n      called from {}", show(*c)) };
    }
    out
}
