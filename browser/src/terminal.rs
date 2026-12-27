//! A page is no terminal: it has no width, and nobody can type a password.
pub mod terminal_size { pub fn terminal_size() -> Option<((u16,), ())> { None } }
pub mod rpassword { pub fn prompt_password(_: &str) -> Result<String, ()> { Err(()) } }
