//! There are no C libraries in a page, `wasm.rs` refuses to call them.
pub fn symbols() -> Vec<(&'static str, *const u8)> { vec![] }
