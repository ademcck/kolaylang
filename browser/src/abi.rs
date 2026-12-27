//! The types of the runtime functions. `build.rs` reads them from the source.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Num { I32, I64, F64 }

include!(concat!(env!("OUT_DIR"), "/shapes.rs"));

/// The functions of the libraries all have the same type: where the arguments are, and where the result goes.
pub const NATIVE: (&[Num], Option<Num>) = (&[Num::I32, Num::I32], None);
