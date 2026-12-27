//! Generates WebAssembly from MIR. The counterpart of `src/codegen.rs`, with the same layout of values.
//!
//! In a function every slot is a variable of type i64 or f64, addresses too. What needs an address is written to a
//! stack in memory. Every function gets as its first parameter where the free part of that stack starts.
use crate::abi::{self, Num};
use crate::ast::Mode;
use crate::descs::{self, Descs};
use crate::diag::{Source, Span};
use crate::mir::*;
use crate::runtime::{self, Desc};
use std::collections::HashMap;

const I32: u8 = 0x7f;
const I64: u8 = 0x7e;
const F64: u8 = 0x7c;
const VOID: u8 = 0x40;

/// The instructions that are used
mod op {
    pub const UNREACHABLE: u8 = 0x00;
    pub const BLOCK: u8 = 0x02;
    pub const LOOP: u8 = 0x03;
    pub const IF: u8 = 0x04;
    pub const ELSE: u8 = 0x05;
    pub const END: u8 = 0x0b;
    pub const BR: u8 = 0x0c;
    pub const RETURN: u8 = 0x0f;
    pub const CALL: u8 = 0x10;
    pub const CALL_INDIRECT: u8 = 0x11;
    pub const DROP: u8 = 0x1a;
    pub const LOCAL_GET: u8 = 0x20;
    pub const LOCAL_SET: u8 = 0x21;
    pub const I64_LOAD: u8 = 0x29;
    pub const F64_LOAD: u8 = 0x2b;
    pub const I64_LOAD8_U: u8 = 0x31;
    pub const I64_LOAD32_U: u8 = 0x35;
    pub const I64_STORE: u8 = 0x37;
    pub const F64_STORE: u8 = 0x39;
    pub const I64_STORE8: u8 = 0x3c;
    pub const I64_STORE32: u8 = 0x3e;
    pub const I32_CONST: u8 = 0x41;
    pub const I64_CONST: u8 = 0x42;
    pub const F64_CONST: u8 = 0x44;
    pub const I32_EQZ: u8 = 0x45;
    pub const I64_EQZ: u8 = 0x50;
    pub const I64_EQ: u8 = 0x51;
    pub const I64_NE: u8 = 0x52;
    pub const I64_LT_S: u8 = 0x53;
    pub const I64_GT_S: u8 = 0x55;
    pub const I64_GT_U: u8 = 0x56;
    pub const I64_LE_S: u8 = 0x57;
    pub const I64_GE_S: u8 = 0x59;
    pub const I64_GE_U: u8 = 0x5a;
    pub const F64_EQ: u8 = 0x61;
    pub const I32_AND: u8 = 0x71;
    pub const I64_ADD: u8 = 0x7c;
    pub const I64_SUB: u8 = 0x7d;
    pub const I64_MUL: u8 = 0x7e;
    pub const I64_DIV_S: u8 = 0x7f;
    pub const I64_REM_S: u8 = 0x81;
    pub const I64_AND: u8 = 0x83;
    pub const I64_XOR: u8 = 0x85;
    pub const F64_NEG: u8 = 0x9a;
    pub const F64_ADD: u8 = 0xa0;
    pub const I32_WRAP_I64: u8 = 0xa7;
    pub const I64_EXTEND_I32_U: u8 = 0xad;
    pub const F64_CONVERT_I64_S: u8 = 0xb9;
    pub const I64_EXTEND32_S: u8 = 0xc4;
}

fn uint(out: &mut Vec<u8>, mut n: u64) {
    while n >= 0x80 { out.push(n as u8 | 0x80); n >>= 7; }
    out.push(n as u8);
}
fn sint(out: &mut Vec<u8>, mut n: i64) {
    loop {
        let b = n as u8 & 0x7f;
        n >>= 7;
        if n == 0 && b & 0x40 == 0 || n == -1 && b & 0x40 != 0 { out.push(b); return; }
        out.push(b | 0x80);
    }
}
/// A number that always takes five bytes, so that it can be written later
fn later(at: &mut [u8], n: u32) { for (i, b) in at[..5].iter_mut().enumerate() { *b = (n >> (7 * i)) as u8 & 0x7f | if i < 4 { 0x80 } else { 0 }; } }
fn blob(out: &mut Vec<u8>, b: &[u8]) { uint(out, b.len() as u64); out.extend_from_slice(b); }

struct Gen<'a> {
    types: &'a Types,
    src: &'a Source,
    bodies: &'a [Body],
    descs: Descs<'a>,
    /// Where the descriptions will be
    places: Vec<*mut Desc>,
    texts: HashMap<&'static str, usize>,
    /// The numbers of the runtime functions in the table
    known: HashMap<&'static str, u32>,
    /// The runtime functions used: number in the table and type
    rt: Vec<(u32, u32)>,
    rt_ids: HashMap<&'static str, u32>,
    /// The types of functions
    shapes: Vec<(Vec<u8>, Vec<u8>)>,
    shape_ids: HashMap<(Vec<u8>, Vec<u8>), u32>,
    /// The number the first generated function has in the table
    first: u32,
    /// The end of the stack in memory
    end: usize,
}

/// Makes the module and writes the descriptions of the types to memory.
pub fn generate(src: &Source, low: &crate::lower::Lowered, entry: usize, first: u32, end: usize) -> Result<Vec<u8>, String> {
    if let Some((lib, _)) = low.externs.first() { return Err(format!("the C library '{lib}' cannot be used in a web page")); }
    let known = runtime::symbols().into_iter().map(|(n, at)| (n, at as u32)).collect();
    let mut g = Gen { types: &low.types, src, bodies: &low.bodies, descs: Descs::new(&low.types), places: vec![], texts: HashMap::new(), known, rt: vec![], rt_ids: HashMap::new(), shapes: vec![], shape_ids: HashMap::new(), first, end };
    let mut done = vec![];
    for i in 0..low.bodies.len() { done.push(g.function(i)?); }
    // The runtime functions have the first numbers, and only now it is known how many there are.
    let before = g.rt.len() as u32;
    let mut code = vec![];
    uint(&mut code, done.len() as u64);
    for f in &mut done {
        for at in &f.calls { let to = u32::from_le_bytes(f.code[*at..at + 4].try_into().unwrap()); later(&mut f.code[*at..], to + before); }
        let mut b = vec![];
        uint(&mut b, f.vars.len() as u64);
        for t in &f.vars { b.extend([1, *t]); }
        b.extend_from_slice(&f.code);
        blob(&mut code, &b);
    }
    let shapes: Vec<u32> = low.bodies.iter().map(|b| { let s = g.signature(b); g.shape(s) }).collect();
    let mut out = b"\0asm\x01\0\0\0".to_vec();
    let mut section = |id: u8, f: &dyn Fn(&mut Vec<u8>)| { let mut b = vec![]; f(&mut b); out.push(id); blob(&mut out, &b); };
    section(1, &|o| {
        uint(o, g.shapes.len() as u64);
        for (a, r) in &g.shapes { o.push(0x60); blob(o, a); blob(o, r); }
    });
    section(2, &|o| {
        uint(o, g.rt.len() as u64 + 2);
        blob(o, b"kolay"); blob(o, b"memory"); o.extend([2, 0, 0]);
        blob(o, b"kolay"); blob(o, b"table"); o.extend([1, 0x70, 0, 0]);
        for (at, shape) in &g.rt { blob(o, b"runtime"); blob(o, at.to_string().as_bytes()); o.push(0); uint(o, *shape as u64); }
    });
    section(3, &|o| { uint(o, shapes.len() as u64); for s in &shapes { uint(o, *s as u64); } });
    section(7, &|o| { o.push(1); blob(o, b"main"); o.push(0); uint(o, (before as usize + entry) as u64); });
    section(9, &|o| {
        o.extend([1, 0, op::I32_CONST]);
        sint(o, first as i64);
        o.push(op::END);
        uint(o, shapes.len() as u64);
        for i in 0..shapes.len() { uint(o, before as u64 + i as u64); }
    });
    section(10, &|o| o.extend_from_slice(&code));
    unsafe { descs::fill(g.descs.list, &g.places, |f| (first + f) as usize as *const u8); }
    Ok(out)
}

fn num(n: Num) -> u8 { match n { Num::I32 => I32, Num::I64 => I64, Num::F64 => F64 } }
fn slot(s: &Slot) -> u8 { if *s == Slot::F { F64 } else { I64 } }

impl Gen<'_> {
    fn shape(&mut self, s: (Vec<u8>, Vec<u8>)) -> u32 {
        let next = self.shapes.len() as u32;
        let id = *self.shape_ids.entry(s.clone()).or_insert(next);
        if id == next { self.shapes.push(s); }
        id
    }
    /// The returned slots: the result, then the final states of the `mut` parameters.
    fn returns(&self, b: &Body) -> Vec<Slot> {
        let mut out = self.types.slots(&b.locals[b.ret].ty);
        for (l, m) in &b.params { if *m == Mode::Mut { out.extend(self.types.slots(&b.locals[*l].ty)); } }
        out
    }
    /// A one-slot result is returned directly, a larger one is written to the address the caller gives.
    fn signature(&self, b: &Body) -> (Vec<u8>, Vec<u8>) {
        let args: Vec<Slot> = b.params.iter().flat_map(|(l, _)| self.types.slots(&b.locals[*l].ty)).collect();
        signature(&args, &self.returns(b))
    }

    fn function(&mut self, me: usize) -> Result<Done, String> {
        let b = &self.bodies[me];
        let args = self.signature(b).0;
        let many = self.returns(b).len() > 1;
        let mut f = Fun { b, code: vec![], calls: vec![], args: args.len(), vars: vec![], types: args, free: [vec![], vec![]], used: vec![], slots: vec![], ret_ptr: None, top: 0, frame: 0, at: b.span, moved: vec![], around: vec![], g: self };
        let mut next = 1;
        f.slots = vec![vec![]; b.locals.len()];
        for (l, _) in &b.params { let n = f.g.types.size(&b.locals[*l].ty); f.slots[*l] = (next..next + n as u32).collect(); next += n as u32; }
        if many { f.ret_ptr = Some(next); }
        for (l, d) in b.locals.iter().enumerate() {
            if b.params.iter().any(|(p, _)| *p == l) { continue; }
            f.slots[l] = f.g.types.slots(&d.ty).iter().map(|s| f.var(slot(s))).collect();
        }
        f.top = f.var(I64);
        // The size of the frame is known at the end.
        f.get(0);
        f.op(op::I64_CONST);
        let size = f.code.len();
        f.code.extend([0; 5]);
        f.op(op::I64_ADD);
        f.set(f.top);
        f.get(f.top);
        f.int(f.g.end as i64);
        f.op(op::I64_GT_U);
        f.trap_if(2, b.span);
        f.graph()?;
        f.code.extend([op::UNREACHABLE, op::END]);
        let bytes = (f.frame * 8) as u32;
        if bytes >= 1 << 30 { return Err(format!("{} is too large", b.name)); }
        later(&mut f.code[size..], bytes);
        Ok(Done { code: f.code, calls: f.calls, vars: f.vars })
    }
}

fn signature(args: &[Slot], rets: &[Slot]) -> (Vec<u8>, Vec<u8>) {
    let mut a = vec![I64];
    a.extend(args.iter().map(slot));
    match rets { [] => (a, vec![]), [one] => (a, vec![slot(one)]), _ => { a.push(I64); (a, vec![]) } }
}

struct Done { code: Vec<u8>, calls: Vec<usize>, vars: Vec<u8> }

#[derive(Clone, Copy, Debug)]
enum Val { Int(i64), Float(f64), Var(u32) }

/// What is around the code being written, the innermost last. A jump counts them from the end.
#[derive(Clone, Copy, PartialEq)]
enum Around { Loop(BlockId), Block(BlockId), If }

struct Fun<'g, 'a> {
    g: &'g mut Gen<'a>,
    b: &'g Body,
    code: Vec<u8>,
    /// Where the number of a generated function has to be corrected
    calls: Vec<usize>,
    args: usize,
    /// The types of the variables after the parameters
    vars: Vec<u8>,
    /// The types of all variables, parameters included
    types: Vec<u8>,
    /// Helper variables that are free (int, float), and those the current statement uses
    free: [Vec<u32>; 2],
    used: Vec<u32>,
    /// The variables of every local
    slots: Vec<Vec<u32>>,
    ret_ptr: Option<u32>,
    /// The end of this function's part of the stack
    top: u32,
    /// The size of that part in slots
    frame: usize,
    at: Span,
    /// The locals the current statement moves from
    moved: Vec<Local>,
    around: Vec<Around>,
}

impl Fun<'_, '_> {
    fn op(&mut self, o: u8) { self.code.push(o) }
    fn var(&mut self, t: u8) -> u32 { self.vars.push(t); self.types.push(t); (self.args + self.vars.len() - 1) as u32 }
    /// A helper variable, free again after the statement
    fn temp(&mut self, t: u8) -> u32 {
        let v = match self.free[(t == F64) as usize].pop() { Some(v) => v, None => self.var(t) };
        self.used.push(v);
        v
    }
    fn get(&mut self, v: u32) { self.op(op::LOCAL_GET); uint(&mut self.code, v as u64); }
    fn set(&mut self, v: u32) { self.op(op::LOCAL_SET); uint(&mut self.code, v as u64); }
    fn int(&mut self, v: i64) { self.op(op::I64_CONST); sint(&mut self.code, v); }
    fn push(&mut self, v: Val) {
        match v { Val::Int(n) => self.int(n), Val::Var(v) => self.get(v), Val::Float(f) => { self.op(op::F64_CONST); self.code.extend(f.to_le_bytes()); } }
    }
    /// Puts what is on top of the stack of WebAssembly into a helper variable.
    fn keep(&mut self, t: u8) -> Val { let v = self.temp(t); self.set(v); Val::Var(v) }
    fn is_float(&self, v: Val) -> bool { match v { Val::Int(_) => false, Val::Float(_) => true, Val::Var(v) => self.types[v as usize] == F64 } }
    fn address(&mut self, v: Val) { if let Val::Int(n) = v { self.op(op::I32_CONST); sint(&mut self.code, n as i32 as i64); } else { self.push(v); self.op(op::I32_WRAP_I64); } }
    fn memory(&mut self, o: u8, off: usize) {
        self.op(o);
        // Only a hint about the alignment: a byte, 4 bytes or 8 bytes
        self.code.push(match o { op::I64_STORE8 | op::I64_LOAD8_U => 0, op::I64_LOAD32_U | op::I64_STORE32 => 2, _ => 3 });
        uint(&mut self.code, off as u64);
    }
    fn line(&self, s: Span) -> i64 { self.g.src.place(s) }
    fn begin_if(&mut self) { self.code.extend([op::IF, VOID]); }

    /// Stops the program if the number on the stack is not zero.
    fn trap_if(&mut self, code: i64, span: Span) {
        self.begin_if();
        let l = self.line(span);
        self.rt_call("rt_trap", &[Val::Int(code), Val::Int(l)], &[]);
        self.code.extend([op::UNREACHABLE, op::END]);
    }
    fn if_nonzero(&mut self, v: Val, f: impl FnOnce(&mut Self)) {
        self.push(v);
        self.int(0);
        self.op(op::I64_NE);
        self.begin_if();
        f(self);
        self.op(op::END);
    }

    fn rt_call(&mut self, name: &'static str, args: &[Val], rets: &[u8]) -> Vec<Val> {
        let at = *self.g.known.get(name).unwrap_or_else(|| panic!("{name} is missing"));
        let (params, ret) = if name.starts_with("rt_") { abi::shape(name) } else { abi::NATIVE };
        // A library function without a result is not given a place for it.
        let args = &if params.len() > args.len() && !name.starts_with("rt_") { [args, &[Val::Int(0)]].concat() } else { args.to_vec() };
        assert_eq!(params.len(), args.len(), "{name}");
        let id = match self.g.rt_ids.get(name) {
            Some(i) => *i,
            None => {
                let shape = self.g.shape((params.iter().map(|p| num(*p)).collect(), ret.iter().map(|r| num(*r)).collect()));
                self.g.rt.push((at, shape));
                self.g.rt_ids.insert(name, self.g.rt.len() as u32 - 1);
                self.g.rt.len() as u32 - 1
            }
        };
        // A library may stop the program without knowing the place, or call generated code.
        if !name.starts_with("rt_") || matches!(name, "rt_spawn" | "rt_parallel_map" | "rt_json_parse" | "rt_json_text" | "rt_data_parse" | "rt_data_text" | "rt_cli_parse" | "rt_channel_receive") {
            let l = self.line(self.at);
            self.address(Val::Int(crate::trace::here() as i64));
            self.int(l);
            self.memory(op::I64_STORE, 0);
            self.address(Val::Int(runtime::limit_cell() as i64));
            self.get(self.top);
            self.memory(op::I64_STORE32, 0);
        }
        for (a, p) in args.iter().zip(params) { if *p == Num::I32 { self.address(*a) } else { self.push(*a) } }
        self.op(op::CALL);
        uint(&mut self.code, id as u64);
        match (ret, rets) {
            (None, _) => vec![],
            (Some(_), []) => { self.op(op::DROP); vec![] }
            (Some(r), [t, ..]) => { if r == Num::I32 { self.op(op::I64_EXTEND_I32_U); } vec![self.keep(*t)] }
        }
    }

    /// The address of a place in memory that belongs to this function
    fn stack(&mut self, slots: usize) -> Val {
        self.get(0);
        self.int(self.frame as i64 * 8);
        self.op(op::I64_ADD);
        self.frame += slots.max(1);
        self.keep(I64)
    }
    fn load(&mut self, addr: Val, off: usize, slots: &[Slot]) -> Vec<Val> {
        slots.iter().enumerate().map(|(i, s)| {
            self.address(addr);
            self.memory(match s { Slot::I => op::I64_LOAD, Slot::F => op::F64_LOAD, Slot::B => op::I64_LOAD8_U }, (off + i) * 8);
            self.keep(slot(s))
        }).collect()
    }
    /// Writes to a place of known type. A `bool` in a list is one byte, writing a full slot would damage its neighbour.
    fn store_as(&mut self, addr: Val, off: usize, vals: &[Val], ty: &Ty) {
        for ((i, v), s) in vals.iter().enumerate().zip(self.g.types.slots(ty)) {
            self.address(addr);
            self.push(*v);
            self.memory(match s { Slot::I => op::I64_STORE, Slot::F => op::F64_STORE, Slot::B => op::I64_STORE8 }, (off + i) * 8);
        }
    }
    fn store(&mut self, addr: Val, off: usize, vals: &[Val]) {
        for (i, v) in vals.iter().enumerate() {
            self.address(addr);
            self.push(*v);
            self.memory(if self.is_float(*v) { op::F64_STORE } else { op::I64_STORE }, (off + i) * 8);
        }
    }

    fn read(&mut self, p: &Place) -> Vec<Val> {
        let slots = self.g.types.slots(&p.ty);
        if p.deref { return self.load(Val::Var(self.slots[p.local][0]), p.off, &slots); }
        let vars: Vec<u32> = (0..slots.len()).map(|i| self.slots[p.local][p.off + i]).collect();
        // Moving writes zeros to the variable, what was read before must not change.
        if !self.moved.contains(&p.local) { return vars.into_iter().map(Val::Var).collect(); }
        vars.into_iter().map(|v| { self.get(v); self.keep(self.types[v as usize]) }).collect()
    }
    fn write(&mut self, p: &Place, vals: &[Val]) {
        if p.deref { return self.store_as(Val::Var(self.slots[p.local][0]), p.off, vals, &p.ty); }
        for v in vals { self.push(*v); }
        for i in (0..vals.len()).rev() { self.set(self.slots[p.local][p.off + i]); }
    }
    fn zeros(&self, t: &Ty) -> Vec<Val> { self.g.types.slots(t).iter().map(|s| if *s == Slot::F { Val::Float(0.0) } else { Val::Int(0) }).collect() }
    fn operand(&mut self, o: &Operand) -> Vec<Val> {
        match o {
            Operand::Int(v) => vec![Val::Int(*v)],
            Operand::Float(v) => vec![Val::Float(*v)],
            Operand::Str(s) => {
                let at = *self.g.texts.entry(s).or_insert_with(|| Box::leak(s.to_string().into_boxed_str()).as_ptr() as usize);
                vec![Val::Int(0), Val::Int(at as i64), Val::Int(s.len() as i64)]
            }
            Operand::Copy(p) => self.read(p),
            Operand::Move(p) => {
                let v = self.read(p);
                for (off, _) in self.g.types.heap(&p.ty) { self.write(&Place { off: p.off + off, ty: Ty::Int, ..p.clone() }, &[Val::Int(0)]); }
                v
            }
            Operand::Zero(t) => self.zeros(t),
            Operand::ZeroOf(l) => self.zeros(&self.b.locals[*l].ty),
        }
    }
    fn one(&mut self, o: &Operand) -> Val { self.operand(o)[0] }
    fn desc(&mut self, t: &Ty) -> Val {
        let i = self.g.descs.id(t) as usize;
        while self.g.places.len() < self.g.descs.list.len() { self.g.places.push(descs::reserve()); }
        Val::Int(self.g.places[i] as i64)
    }
    fn code_of(&self, f: usize) -> Val { Val::Int((self.g.first as usize + f) as i64) }
    /// Writes the value to memory and gives its address.
    fn spill(&mut self, o: &Operand) -> Val {
        let v = self.operand(o);
        let p = self.stack(v.len());
        self.store(p, 0, &v);
        p
    }

    fn st(&mut self, s: &St, span: Span) {
        self.at = span;
        for v in std::mem::take(&mut self.used) { let f = self.types[v as usize] == F64; self.free[f as usize].push(v); }
        self.moved.clear();
        match s {
            St::Touch(..) | St::Gone(_) => {}
            St::Drop(p) => {
                for (off, kind) in self.g.types.heap(&p.ty) {
                    let place = Place { off: p.off + off, ty: Ty::Int, ..p.clone() };
                    let v = self.read(&place)[0];
                    self.if_nonzero(v, |f| {
                        let (name, t) = match &kind {
                            Heap::Str => ("rt_str_release", None),
                            Heap::Fn => ("rt_fn_release", None),
                            Heap::Handle => ("rt_handle_release", None),
                            Heap::Guard => ("rt_shared_close", None),
                            Heap::Map(t) => ("rt_map_drop", Some(t)),
                            Heap::List(t) => ("rt_list_drop", Some(t)),
                            Heap::Box(t) => ("rt_box_drop", Some(t)),
                            Heap::Dyn(t) => ("rt_dyn_drop", Some(t)),
                        };
                        let mut args = vec![v];
                        if let Some(t) = t { args.push(f.desc(t)); }
                        f.rt_call(name, &args, &[]);
                    });
                    self.write(&place, &[Val::Int(0)]);
                }
            }
            St::Set(p, rv) => {
                self.moved = Body::operands(rv).into_iter().filter_map(|o| if let Operand::Move(p) = o { (!p.deref).then_some(p.local) } else { None }).collect();
                let v = self.rvalue(rv, &p.ty, span);
                self.write(p, &v);
            }
        }
    }

    /// The number on the stack, a truth value, as a slot
    fn bool(&mut self) -> Val { self.op(op::I64_EXTEND_I32_U); self.keep(I64) }

    fn rvalue(&mut self, rv: &Rv, ty: &Ty, span: Span) -> Vec<Val> {
        match rv {
            Rv::Use(o) => self.operand(o),
            Rv::Pack(os) => os.iter().flat_map(|o| self.operand(o)).collect(),
            Rv::Clone(o) => {
                let mut v = self.operand(o);
                for (off, kind) in self.g.types.heap(ty) {
                    let old = v[off];
                    let (name, t) = match &kind {
                        Heap::Str | Heap::Fn | Heap::Handle => {
                            self.if_nonzero(old, |f| {
                                f.address(old);
                                f.address(old);
                                f.memory(op::I64_LOAD, 0);
                                f.int(1);
                                f.op(op::I64_ADD);
                                f.memory(op::I64_STORE, 0);
                            });
                            continue;
                        }
                        Heap::Guard => unreachable!("a guard is never copied"),
                        Heap::List(t) => ("rt_list_clone", t),
                        Heap::Map(t) => ("rt_map_clone", t),
                        Heap::Box(t) => ("rt_box_clone", t),
                        Heap::Dyn(t) => ("rt_dyn_clone", t),
                    };
                    // The list of a missing value is zero and is not copied.
                    self.push(old);
                    let r = self.temp(I64);
                    self.set(r);
                    self.if_nonzero(old, |f| { let d = f.desc(t); let n = f.rt_call(name, &[old, d], &[I64])[0]; f.push(n); f.set(r); });
                    v[off] = Val::Var(r);
                }
                v
            }
            Rv::Bin(op, a, b) => {
                let (x, y) = (self.one(a), self.one(b));
                vec![if self.is_float(x) { self.float_op(*op, x, y) } else { self.int_op(*op, x, y, span) }]
            }
            Rv::Not(a) => { let v = self.one(a); self.push(v); self.int(1); self.op(op::I64_XOR); vec![self.keep(I64)] }
            Rv::NegF(a) => { let v = self.one(a); self.push(v); self.op(op::F64_NEG); vec![self.keep(F64)] }
            Rv::IntToFloat(a) => { let v = self.one(a); self.push(v); self.op(op::F64_CONVERT_I64_S); vec![self.keep(F64)] }
            Rv::Eq(a, b, t) => { let (pa, pb, d) = (self.spill(a), self.spill(b), self.desc(t)); self.rt_call("rt_eq", &[pa, pb, d], &[I64]) }
            Rv::ListLen(l) => vec![self.length(l)],
            Rv::BoxAt(b) => {
                let b = self.one(b);
                self.push(b);
                let at = self.temp(I64);
                self.set(at);
                self.push(b);
                self.op(op::I64_EQZ);
                self.begin_if();
                let none = self.rt_call("rt_box_none", &[], &[I64])[0];
                self.push(none);
                self.set(at);
                self.op(op::END);
                vec![Val::Var(at)]
            }
            Rv::Elem { list, index, ty } => {
                let (i, len) = (self.one(index), self.length(list));
                self.push(i);
                self.push(len);
                self.op(op::I64_GE_U);
                self.begin_if();
                let l = self.line(span);
                self.rt_call("rt_trap_index", &[i, len, Val::Int(l)], &[]);
                self.code.extend([op::UNREACHABLE, op::END]);
                let l = self.one(list);
                vec![self.elem(l, i, ty)]
            }
            Rv::ElemUnchecked { list, index, ty } => { let (i, l) = (self.one(index), self.one(list)); vec![self.elem(l, i, ty)] }
            Rv::Format(ops, tys) | Rv::Append(_, ops, tys) => {
                let buf = self.rt_call("rt_fmt_new", &[], &[I64])[0];
                for (o, t) in ops.iter().zip(tys) {
                    match t {
                        Ty::Str => { let v = self.operand(o); self.rt_call("rt_fmt_str", &[buf, v[0], v[1], v[2]], &[]); }
                        Ty::Int => { let v = self.one(o); self.rt_call("rt_fmt_int", &[buf, v], &[]); }
                        _ => { let (p, d) = (self.spill(o), self.desc(t)); self.rt_call("rt_fmt_any", &[buf, p, d], &[]); }
                    }
                }
                let out = self.stack(3);
                if let Rv::Append(s, ..) = rv { let s = self.operand(s); self.rt_call("rt_fmt_add", &[buf, s[0], s[1], s[2], out], &[]); } else { self.rt_call("rt_fmt_end", &[buf, out], &[]); }
                self.load(out, 0, &[Slot::I; 3])
            }
            Rv::Call { func, args, outs } => {
                let mut vals = vec![Val::Var(self.top)];
                vals.extend(args.iter().flat_map(|a| self.operand(a)));
                let mut rets = self.g.types.slots(ty);
                for p in outs { rets.extend(self.g.types.slots(&p.ty)); }
                let mut res = self.call(&vals, &rets, |f| { f.op(op::CALL); f.calls.push(f.code.len()); f.code.extend((*func as u32).to_le_bytes()); f.code.push(0); });
                let mut rest = res.split_off(self.g.types.size(ty));
                for p in outs {
                    let tail = rest.split_off(self.g.types.size(&p.ty));
                    self.write(p, &rest);
                    rest = tail;
                }
                res
            }
            Rv::Closure { func, env, env_ty, heap } => {
                let vals: Vec<Val> = env.iter().flat_map(|o| self.operand(o)).collect();
                let (code, d) = (self.code_of(*func), self.desc(env_ty));
                let p = if *heap { self.rt_call("rt_fn_new", &[code, d], &[I64])[0] } else {
                    let p = self.stack(3 + vals.len());
                    self.store(p, 0, &[Val::Int(0), code, d]);
                    p
                };
                self.store(p, 3, &vals);
                vec![p]
            }
            Rv::CallPtr { f, args, arg_tys } => {
                let f = self.one(f);
                let mut vals = vec![Val::Var(self.top), f];
                for a in args { vals.extend(self.operand(a)); }
                let rets = self.g.types.slots(ty);
                let given: Vec<Slot> = std::iter::once(Slot::I).chain(arg_tys.iter().flat_map(|t| self.g.types.slots(t))).collect();
                let shape = self.g.shape(signature(&given, &rets));
                self.call(&vals, &rets, |g| {
                    g.address(f);
                    // The number of the function is in the second slot.
                    g.code.extend([0x28, 2, 8, op::CALL_INDIRECT]);
                    uint(&mut g.code, shape as u64);
                    g.code.push(0);
                })
            }
            Rv::C { .. } => unreachable!("programs that use C are refused before"),
            Rv::Rt("rt_push", args) if matches!(&args[2], RtArg::Desc(t) if self.g.types.size(t) > 0) => {
                let (RtArg::Val(l), RtArg::Ptr(v), RtArg::Desc(t)) = (&args[0], &args[1], &args[2]) else { unreachable!() };
                let (l, v) = (self.one(l), self.operand(v));
                let head = self.load(l, 1, &[Slot::I; 2]);
                self.push(head[0]);
                self.push(head[1]);
                self.op(op::I64_EQ);
                self.begin_if();
                let (p, d) = (self.stack(v.len()), self.desc(t));
                self.store(p, 0, &v);
                self.rt_call("rt_push", &[l, p, d], &[]);
                self.op(op::ELSE);
                let to = self.elem(l, head[0], t);
                self.store_as(to, 0, &v, t);
                self.address(l);
                self.push(head[0]);
                self.int(1);
                self.op(op::I64_ADD);
                self.memory(op::I64_STORE, 8);
                self.op(op::END);
                vec![]
            }
            Rv::Rt("rt_map_hole", args) => {
                let (RtArg::Val(m), RtArg::Val(i)) = (&args[0], &args[1]) else { unreachable!() };
                let (m, i) = (self.one(m), self.one(i));
                let holes = self.load(m, 4, &[Slot::I])[0];
                let Val::Var(r) = holes else { unreachable!() };
                self.if_nonzero(holes, |f| { let h = f.rt_call("rt_map_hole", &[m, i], &[I64])[0]; f.push(h); f.set(r); });
                vec![holes]
            }
            Rv::Rt(name, args) => {
                let mut vals = vec![];
                for a in args {
                    match a {
                        RtArg::Val(o) => vals.extend(self.operand(o)),
                        RtArg::Ptr(o) => { let p = self.spill(o); vals.push(p) }
                        RtArg::Desc(t) => { let d = self.desc(t); vals.push(d) }
                        RtArg::Code(f) => vals.push(self.code_of(*f)),
                    }
                }
                let slots = self.g.types.slots(ty);
                if slots.len() > 1 {
                    let out = self.stack(slots.len());
                    vals.push(out);
                    self.rt_call(name, &vals, &[]);
                    return self.load(out, 0, &slots);
                }
                let r: Vec<u8> = slots.iter().map(slot).collect();
                self.rt_call(name, &vals, &r)
            }
        }
    }

    /// Calls generated code with `how`. More than one result comes back through memory.
    fn call(&mut self, args: &[Val], rets: &[Slot], how: impl FnOnce(&mut Self)) -> Vec<Val> {
        let ptr = (rets.len() > 1).then(|| self.stack(rets.len()));
        for a in args.iter().chain(&ptr) { self.push(*a); }
        how(self);
        match (ptr, rets) { (Some(p), _) => self.load(p, 0, rets), (None, [r]) => vec![self.keep(slot(r))], _ => vec![] }
    }

    fn length(&mut self, list: &Operand) -> Val {
        // The entry count of a Map comes right after its list (`runtime::Map::live`).
        let at = if let Operand::Copy(Place { ty: Ty::Map(..), .. }) = list { 3 } else { 1 };
        let l = self.one(list);
        self.load(l, at, &[Slot::I])[0]
    }
    fn elem(&mut self, list: Val, i: Val, ty: &Ty) -> Val {
        self.address(list);
        self.memory(op::I64_LOAD32_U, 0);
        self.push(i);
        self.int(self.g.types.stride(ty) as i64);
        self.op(op::I64_MUL);
        self.op(op::I64_ADD);
        self.keep(I64)
    }

    fn float_op(&mut self, o: Op, x: Val, y: Val) -> Val {
        self.push(x);
        self.push(y);
        let k = match o {
            Op::Add | Op::Inc => 0, Op::Sub => 1, Op::Mul => 2, Op::Div => 3,
            Op::Rem => unreachable!("float remainder uses rt_fmod"),
            // In the order of the instructions
            Op::Eq => 10, Op::Ne => 11, Op::Lt => 12, Op::Gt => 13, Op::Le => 14, Op::Ge => 15,
        };
        if k < 10 { self.op(op::F64_ADD + k); return self.keep(F64); }
        self.op(op::F64_EQ + k - 10);
        self.bool()
    }

    fn int_op(&mut self, o: Op, x: Val, y: Val, span: Span) -> Val {
        let two = |f: &mut Self, o: u8| { f.push(x); f.push(y); f.op(o); };
        let compare = match o {
            Op::Inc => { two(self, op::I64_ADD); return self.keep(I64); }
            Op::Add | Op::Sub => {
                two(self, if o == Op::Add { op::I64_ADD } else { op::I64_SUB });
                let r = self.keep(I64);
                // It overflowed if the sign of the result cannot come from these two numbers.
                self.push(x);
                self.push(if o == Op::Add { r } else { y });
                self.op(op::I64_XOR);
                self.push(if o == Op::Add { y } else { x });
                self.push(r);
                self.op(op::I64_XOR);
                self.op(op::I64_AND);
                self.int(0);
                self.op(op::I64_LT_S);
                self.trap_if(0, span);
                return r;
            }
            Op::Mul => {
                two(self, op::I64_MUL);
                let r = self.keep(I64);
                // Two numbers of 32 bits always fit. Others are checked by dividing.
                let fits = |f: &mut Self, v: Val| { f.push(v); f.op(op::I64_EXTEND32_S); f.push(v); f.op(op::I64_EQ); };
                fits(self, x);
                fits(self, y);
                self.op(op::I32_AND);
                self.op(op::I32_EQZ);
                self.begin_if();
                self.if_nonzero(x, |f| {
                    f.is_least(x, y);
                    f.trap_if(0, span);
                    f.push(r);
                    f.push(x);
                    f.op(op::I64_DIV_S);
                    f.push(y);
                    f.op(op::I64_NE);
                    f.trap_if(0, span);
                });
                self.op(op::END);
                return r;
            }
            Op::Div | Op::Rem => {
                self.push(y);
                self.op(op::I64_EQZ);
                self.trap_if(1, span);
                self.is_least(y, x);
                self.trap_if(0, span);
                two(self, if o == Op::Div { op::I64_DIV_S } else { op::I64_REM_S });
                return self.keep(I64);
            }
            Op::Eq => op::I64_EQ, Op::Ne => op::I64_NE, Op::Lt => op::I64_LT_S, Op::Le => op::I64_LE_S, Op::Gt => op::I64_GT_S, Op::Ge => op::I64_GE_S,
        };
        two(self, compare);
        self.bool()
    }
    /// Is this -1 and the smallest number? Their product and quotient do not fit.
    fn is_least(&mut self, one: Val, least: Val) {
        self.push(one);
        self.int(-1);
        self.op(op::I64_EQ);
        self.push(least);
        self.int(i64::MIN);
        self.op(op::I64_EQ);
        self.op(op::I32_AND);
    }

    // ------------------------------------------------------------ jumps

    /// WebAssembly has no jumps, only blocks that can be left and loops that can be repeated. The blocks are nested
    /// by who dominates whom ("Beyond Relooper", Ramsey 2022).
    fn graph(&mut self) -> Result<(), String> {
        let g = Graph::new(self.b);
        self.tree(&g, 0)
    }
    fn tree(&mut self, g: &Graph, x: BlockId) -> Result<(), String> {
        let again = g.head[x];
        if again { self.code.extend([op::LOOP, VOID]); self.around.push(Around::Loop(x)); }
        self.within(g, x, &g.after[x])?;
        if again { self.around.pop(); self.op(op::END); }
        Ok(())
    }
    /// The block `x`, inside a block for each of the places several paths lead to
    fn within(&mut self, g: &Graph, x: BlockId, after: &[BlockId]) -> Result<(), String> {
        for y in after.iter().rev() { self.code.extend([op::BLOCK, VOID]); self.around.push(Around::Block(*y)); }
        let b = self.b;
        for (s, span) in &b.blocks[x].sts { self.st(s, *span); }
        self.end(g, x, &b.blocks[x].term)?;
        for y in after {
            self.around.pop();
            self.op(op::END);
            self.tree(g, *y)?;
        }
        Ok(())
    }
    fn go(&mut self, g: &Graph, from: BlockId, to: BlockId) -> Result<(), String> {
        let back = g.order[to] <= g.order[from];
        if !back && !g.merge[to] { return self.tree(g, to); }
        let want = if back { Around::Loop(to) } else { Around::Block(to) };
        let depth = self.around.iter().rev().position(|a| *a == want).ok_or("this program has a jump that WebAssembly does not know")?;
        self.op(op::BR);
        uint(&mut self.code, depth as u64);
        Ok(())
    }
    fn end(&mut self, g: &Graph, x: BlockId, t: &Term) -> Result<(), String> {
        match t {
            Term::Goto(t) => self.go(g, x, *t)?,
            Term::If(c, a, b) => {
                let c = self.one(c);
                self.push(c);
                self.int(0);
                self.op(op::I64_NE);
                self.begin_if();
                self.around.push(Around::If);
                self.go(g, x, *a)?;
                self.op(op::ELSE);
                self.go(g, x, *b)?;
                self.around.pop();
                self.op(op::END);
            }
            Term::Return => {
                let b = self.b;
                let mut vals: Vec<Val> = self.slots[b.ret].iter().map(|v| Val::Var(*v)).collect();
                for (l, m) in &b.params { if *m == Mode::Mut { vals.extend(self.slots[*l].iter().map(|v| Val::Var(*v))); } }
                match self.ret_ptr { Some(p) => self.store(Val::Var(p), 0, &vals), None => for v in vals { self.push(v); } }
                self.op(op::RETURN);
            }
            // Blocks that are never reached
            Term::None | Term::Unreachable => self.op(op::UNREACHABLE),
        }
        Ok(())
    }
}

/// How the blocks of a function lead to each other
struct Graph {
    /// The place of each block when every block comes before those it leads to (loops aside)
    order: Vec<usize>,
    /// Does something later jump back to this block?
    head: Vec<bool>,
    /// Do several earlier blocks lead to this one?
    merge: Vec<bool>,
    /// The merging blocks that come right after a block, the first one first
    after: Vec<Vec<BlockId>>,
}
impl Graph {
    fn new(b: &Body) -> Graph {
        let n = b.blocks.len();
        let next = |x: usize| match &b.blocks[x].term { Term::Goto(t) => vec![*t], Term::If(_, x, y) => vec![*x, *y], _ => vec![] };
        let (mut seen, mut list, mut todo) = (vec![false; n], vec![], vec![(0, 0)]);
        seen[0] = true;
        while let Some((x, k)) = todo.pop() {
            match next(x).get(k) {
                Some(y) => { todo.push((x, k + 1)); if !std::mem::replace(&mut seen[*y], true) { todo.push((*y, 0)); } }
                None => list.push(x),
            }
        }
        list.reverse();
        let mut order = vec![usize::MAX; n];
        for (i, x) in list.iter().enumerate() { order[*x] = i; }
        let mut before = vec![vec![]; n];
        for x in &list { for y in next(*x) { before[y].push(*x); } }
        // The closest block that every path to a block goes through (Cooper, Harvey and Kennedy)
        let mut over = vec![usize::MAX; n];
        over[0] = 0;
        loop {
            let mut same = true;
            for x in &list[1..] {
                let mut to = usize::MAX;
                for p in &before[*x] {
                    if over[*p] == usize::MAX { continue; }
                    if to == usize::MAX { to = *p; continue; }
                    let mut p = *p;
                    while p != to { if order[p] > order[to] { p = over[p]; } else { to = over[to]; } }
                }
                if over[*x] != to { over[*x] = to; same = false; }
            }
            if same { break; }
        }
        let mut g = Graph { head: vec![false; n], merge: vec![false; n], after: vec![vec![]; n], order };
        for x in &list {
            g.head[*x] = before[*x].iter().any(|p| g.order[*p] >= g.order[*x]);
            g.merge[*x] = before[*x].iter().filter(|p| g.order[**p] < g.order[*x]).count() > 1;
            if g.merge[*x] { g.after[over[*x]].push(*x); }
        }
        g
    }
}
