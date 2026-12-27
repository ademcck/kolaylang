//! The libraries that work in a page. The others are refused before a program is compiled.
#[path = "../../src/libs/archive.rs"] mod archive;
#[path = "../../src/libs/cli.rs"] pub mod cli;
#[path = "../../src/libs/console.rs"] mod console;
#[path = "../../src/libs/crypto.rs"] mod crypto;
#[path = "../../src/libs/data.rs"] pub mod data;
#[path = "../../src/libs/date.rs"] mod date;
#[path = "../../src/libs/files.rs"] mod files;
#[path = "../../src/libs/log.rs"] mod log;
#[path = "../../src/libs/page.rs"] mod page;
#[path = "../../src/libs/re.rs"] pub mod re;
#[path = "../../src/libs/system.rs"] pub mod system;
#[path = "../../src/libs/text.rs"] mod text;
#[path = "../../src/libs/url.rs"] mod url;
pub mod sqlite { pub fn symbols() -> Vec<(&'static str, *const u8)> { vec![] } }

pub fn natives() -> Vec<crate::native::Native> { [text::table(), files::table(), system::table(), re::table(), date::table(), console::table(), url::table(), crypto::table(), archive::table(), page::table(), log::table()].into_iter().flatten().collect() }
