//! The Rust side of the libraries. The side that the program sees is in `src/std`.
mod archive;
mod browser;
pub mod cli;
mod console;
mod crypto;
pub mod data;
mod date;
mod files;
mod http;
mod log;
mod mail;
mod page;
pub mod re;
pub mod sqlite;
pub mod system;
mod text;
mod url;
pub mod wire;

pub fn natives() -> Vec<crate::native::Native> { [text::table(), files::table(), system::table(), re::table(), date::table(), console::table(), url::table(), http::table(), crypto::table(), archive::table(), page::table(), sqlite::table(), wire::table(), log::table(), mail::table(), browser::table()].into_iter().flatten().collect() }
