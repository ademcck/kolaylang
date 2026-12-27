//! The place where the program stopped. The stack of WebAssembly cannot be read, so only the last place is known.
use crate::runtime::FILES;
use std::cell::Cell;

thread_local! {
    pub static TOP: Cell<usize> = const { Cell::new(0) };
    /// The generated code writes the place here before it calls a library.
    static HERE: Cell<i64> = const { Cell::new(0) };
}
pub fn here() -> *mut i64 { HERE.with(|h| h.as_ptr()) }

pub fn text(line: i64) -> String {
    let l = if line == 0 { HERE.get() } else { line };
    if l == 0 { return String::new(); }
    let file = FILES.get().and_then(|f| f.get((l >> 32) as usize)).map_or("", |s| s);
    format!("\n  --> {file}:{}", l & 0xffff_ffff)
}
