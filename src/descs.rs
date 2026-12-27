//! Describes the types to the running program: first with numbers, then in memory with addresses.
use crate::mir::*;
use crate::runtime::{Case, Defaults, Desc, Kind};
use std::collections::HashMap;

/// Describes the same thing as `runtime::Kind`, but holds indexes instead of addresses.
#[derive(Debug)]
pub struct DescInfo { pub slots: u32, pub heap: bool, pub kind: u8, pub name: String, pub parts: Vec<(String, u32)>, pub cases: Vec<(String, u32, Vec<(String, u32)>)>, pub has: Vec<bool>, pub defaults: Option<u32> }

pub const LIST: u8 = 5;
pub const OPT: u8 = 6;
pub const RES: u8 = 7;
pub const MAP: u8 = 8;
pub const TUPLE: u8 = 9;
pub const FN: u8 = 10;
pub const STRUCT: u8 = 11;
pub const ENUM: u8 = 12;
pub const HANDLE: u8 = 13;
pub const PTR: u8 = 14;
pub const BYTE: u8 = 15;
pub const BOX: u8 = 16;
pub const DYN: u8 = 17;

/// The descriptions the generated code asked for
pub struct Descs<'a> { types: &'a Types, ids: HashMap<Ty, u32>, pub list: Vec<DescInfo> }

impl<'a> Descs<'a> {
    pub fn new(types: &'a Types) -> Descs<'a> { Descs { types, ids: HashMap::new(), list: vec![] } }

    /// The number of the description of this type
    pub fn id(&mut self, t: &Ty) -> u32 {
        if let Some(d) = self.ids.get(t) { return *d; }
        // For types that contain themselves through a list, space is reserved first and filled later.
        let id = self.list.len() as u32;
        self.ids.insert(t.clone(), id);
        let slots = self.types.size(t) as u32;
        let mut d = DescInfo { slots, heap: !self.types.heap(t).is_empty(), kind: 4, name: String::new(), parts: vec![], cases: vec![], has: vec![], defaults: None };
        self.list.push(DescInfo { slots, heap: false, kind: 4, name: String::new(), parts: vec![], cases: vec![], has: vec![], defaults: None });
        let mut part = |g: &mut Self, t: &Ty| { let i = g.id(t); d.parts.push((String::new(), i)); };
        d.kind = match t {
            Ty::Int => 0,
            Ty::Float => 1,
            Ty::Bool => 2,
            Ty::Str => 3,
            Ty::Void | Ty::Bad => 4,
            Ty::List(t) => { part(self, t); LIST }
            Ty::Box(t) => { part(self, t); BOX }
            Ty::Dyn(i) => { for t in self.types.dyns[*i].cases.clone() { part(self, &t); } DYN }
            Ty::Map(k, v) => { part(self, k); part(self, v); part(self, &Ty::Tuple(vec![(**k).clone(), (**v).clone()])); MAP }
            Ty::Tuple(ts) => { for t in ts { part(self, t); } TUPLE }
            Ty::Fn(..) => FN,
            Ty::Param(_) => unreachable!("generic code is never run"),
            Ty::Opt(t) => { part(self, t); OPT }
            Ty::Res(t, e) => { part(self, t); part(self, e); RES }
            Ty::Handle(k, _) => { d.name = k.name().into(); HANDLE }
            Ty::Ptr => PTR,
            Ty::Byte => BYTE,
            Ty::Struct(i) => {
                let s = self.types.structs[*i].clone();
                d.name = s.name;
                d.defaults = s.defaults.map(|f| f as u32);
                d.has = s.has_default;
                match s.cases {
                    None => { d.parts = s.fields.iter().map(|(n, t)| (n.clone(), self.id(t))).collect(); STRUCT }
                    Some(cs) => {
                        d.cases = cs.iter().enumerate().map(|(k, c)| (c.name.clone(), self.types.case_offset(*i, k, 0) as u32, c.fields.iter().map(|(n, t)| (n.clone(), self.id(t))).collect())).collect();
                        ENUM
                    }
                }
            }
        };
        self.list[id as usize] = d;
        id
    }
}

/// An address whose description comes later
pub fn reserve() -> *mut Desc { Box::into_raw(Box::new(Desc { slots: 0, heap: false, kind: Kind::Void })) }

/// Writes the descriptions to their addresses, where they stay until the program ends.
/// `func`: the address of a generated function
pub unsafe fn fill(list: Vec<DescInfo>, at: &[*mut Desc], func: impl Fn(u32) -> *const u8) {
    let desc = |i: u32| at[i as usize] as *const Desc;
    for (d, to) in list.into_iter().zip(at) {
        let named = |ps: Vec<(String, u32)>| -> Vec<(String, *const Desc)> { ps.into_iter().map(|(n, t)| (n, desc(t))).collect() };
        let part = |i: usize| desc(d.parts[i].1);
        let kind = match d.kind {
            0 => Kind::Int,
            1 => Kind::Float,
            2 => Kind::Bool,
            3 => Kind::Str,
            LIST => Kind::List(part(0)),
            OPT => Kind::Opt(part(0)),
            RES => Kind::Res(part(0), part(1)),
            MAP => Kind::Map(part(0), part(1), part(2)),
            TUPLE => Kind::Tuple(d.parts.iter().map(|p| desc(p.1)).collect()),
            FN => Kind::Fn,
            STRUCT => Kind::Struct(d.name, named(d.parts), Defaults { has: d.has, code: d.defaults.map_or(std::ptr::null(), |f| func(f)) }),
            ENUM => Kind::Enum(d.name, d.cases.into_iter().map(|(name, offset, fs)| Case { name, offset: offset as usize, fields: named(fs) }).collect()),
            HANDLE => Kind::Handle(d.name),
            PTR => Kind::Ptr,
            BYTE => Kind::Byte,
            BOX => Kind::Box(part(0)),
            DYN => Kind::Dyn(d.parts.iter().map(|p| desc(p.1)).collect()),
            _ => Kind::Void,
        };
        unsafe { **to = Desc { slots: d.slots as usize, heap: d.heap, kind }; }
    }
}
