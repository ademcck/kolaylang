//! The intermediate form (MIR). The meaning of the language is settled here, the back ends only read it.
//!
//! Every value is spread over 8-byte slots:
//!   int, bool, byte, float: 1 slot
//!   str: 3 slots (owner, address, length), if the owner is 0 the text is inside the program
//!   List: 1 slot (address of the header)
//!   T?: flag + T,  T!: flag + T + error text
//!   struct: its fields one after another
//!   enum: the index of the case, then the fields of all cases one after another (unused ones are zero)
//!   Map: 1 slot (address of the header)
//! A value with all slots zero owns no memory, and cleaning it up does nothing.
use crate::diag::Span;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Ty {
    Int, Float, Bool, Byte, Str, Void,
    List(Box<Ty>),
    Map(Box<Ty>, Box<Ty>),
    Tuple(Vec<Ty>),
    /// A short function, or a function given by name. One slot: the address of the header.
    /// Header: counter, code address, type description of the captures, then the captured values
    Fn(Vec<Ty>, Box<Ty>),
    Opt(Box<Ty>),
    /// Value and error type
    Res(Box<Ty>, Box<Ty>),
    /// A parameter whose type is not known yet, while checking generic code. Never reaches running code.
    Param(usize),
    /// Task, Shared, Channel or a value owned by the runtime. One slot: the address of the shared object, which starts with a counter
    Handle(Hk, Box<Ty>),
    /// An address from C that cannot be looked into
    Ptr,
    /// struct or enum
    Struct(usize),
    /// Only the type of a field: a value in memory of its own, so that a type can contain itself. One slot: the
    /// address, or 0 for a missing value. Programs never see it, reading the field gives the value inside.
    Box(Box<Ty>),
    /// A trait used as a type: a value of any type that has it. One slot: the address of a number that tells
    /// which type it is (its place in `Types::dyns` + 1), followed by the value.
    Dyn(usize),
    /// The type of an expression with an error. Silences the false errors that would follow.
    Bad,
}

impl Ty {
    /// `Set<T>` is a Map without values.
    pub fn set(t: Ty) -> Ty { Ty::Map(Box::new(t), Box::new(Ty::Void)) }
    pub fn is_set(&self) -> bool { matches!(self, Ty::Map(_, v) if **v == Ty::Void) }
    /// The type of a field as programs see it
    pub fn seen(&self) -> &Ty { if let Ty::Box(t) = self { t } else { self } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hk { Task, Shared, Channel,
    /// An object of the runtime, such as an open database. Only the language's own libraries can name it.
    Native,
    /// An opened `Shared`. The lock is released when it is cleaned up.
    Guard }
impl Hk { pub fn name(self) -> &'static str { match self { Hk::Task => "Task", Hk::Shared => "Shared", Hk::Channel => "Channel", Hk::Native => "Native", Hk::Guard => "Guard" } } }

/// The type as C sees it. In the language they are all used as `int`, `float`, `bool`, `str` or `Ptr`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CTy {
    /// The number of bits, negative if unsigned
    Int(i8),
    F32, F64, Bool, Str, OptStr, Ptr, Void,
}

#[derive(Clone, Debug)]
pub struct StructInfo {
    pub name: String,
    /// The type parameters, `[int]` for `Box<int>`
    pub args: Vec<Ty>,
    pub fields: Vec<(String, Ty)>,
    pub cases: Option<Vec<CaseInfo>>,
    /// The index of the body that fills the default fields (for json)
    pub defaults: Option<usize>,
    pub has_default: Vec<bool>,
}

#[derive(Clone, Debug)]
pub struct CaseInfo { pub name: String, pub fields: Vec<(String, Ty)> }

/// What does a slot that owns memory point to?
#[derive(Clone, Debug, PartialEq)]
pub enum Heap { Str, List(Ty), Map(Ty), Box(Ty), Dyn(Ty), Fn, Handle, Guard }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    I,
    F,
    /// `bool` and `byte`: a small integer in a register, only the first byte in memory
    B,
}

#[derive(Default, Clone, Debug)]
pub struct Types { pub structs: Vec<StructInfo>, pub params: Vec<ParamInfo>, pub dyns: Vec<DynInfo> }

/// A trait as a type, and the types that were turned into it somewhere
#[derive(Clone, Debug)]
pub struct DynInfo { pub name: String, pub cases: Vec<Ty> }

/// `copy`: because of its bound, only types that are copied can come.
#[derive(Clone, Debug)]
pub struct ParamInfo { pub name: String, pub copy: bool }

impl Types {
    pub fn slots(&self, t: &Ty) -> Vec<Slot> {
        match t {
            Ty::Bool | Ty::Byte => vec![Slot::B],
            Ty::Int | Ty::List(_) | Ty::Map(..) | Ty::Box(_) | Ty::Dyn(_) | Ty::Fn(..) | Ty::Param(_) | Ty::Handle(..) | Ty::Ptr => vec![Slot::I],
            Ty::Float => vec![Slot::F],
            Ty::Str => vec![Slot::I; 3],
            Ty::Void | Ty::Bad => vec![],
            Ty::Opt(t) => [vec![Slot::I], self.slots(t)].concat(),
            Ty::Res(t, e) => [vec![Slot::I], self.slots(t), self.slots(e)].concat(),
            Ty::Tuple(ts) => ts.iter().flat_map(|t| self.slots(t)).collect(),
            Ty::Struct(i) => match &self.structs[*i].cases {
                None => self.structs[*i].fields.iter().flat_map(|(_, t)| self.slots(t)).collect(),
                Some(cs) => std::iter::once(Slot::I).chain(cs.iter().flat_map(|c| &c.fields).flat_map(|(_, t)| self.slots(t))).collect(),
            },
        }
    }
    /// The size of a list element in bytes (same as `runtime::Desc::stride`)
    pub fn stride(&self, t: &Ty) -> usize { if matches!(t, Ty::Bool | Ty::Byte) { 1 } else { self.size(t) * 8 } }
    pub fn size(&self, t: &Ty) -> usize { self.slots(t).len() }

    pub fn field_offset(&self, s: usize, idx: usize) -> usize {
        self.structs[s].fields[..idx].iter().map(|(_, t)| self.size(t)).sum()
    }

    pub fn tuple_offset(&self, ts: &[Ty], idx: usize) -> usize { ts[..idx].iter().map(|t| self.size(t)).sum() }

    pub fn case_offset(&self, s: usize, case: usize, field: usize) -> usize {
        let cs = self.structs[s].cases.as_ref().unwrap();
        let before = cs[..case].iter().flat_map(|c| &c.fields).chain(&cs[case].fields[..field]);
        1 + before.map(|(_, t)| self.size(t)).sum::<usize>()
    }

    /// The slots that can own memory, and what they point to
    pub fn heap(&self, t: &Ty) -> Vec<(usize, Heap)> {
        let shift = |v: Vec<(usize, Heap)>, by: usize| v.into_iter().map(move |(o, k)| (o + by, k));
        match t {
            Ty::Str => vec![(0, Heap::Str)],
            Ty::List(e) => vec![(0, Heap::List((**e).clone()))],
            Ty::Map(..) => vec![(0, Heap::Map(t.clone()))],
            Ty::Box(t) => vec![(0, Heap::Box((**t).clone()))],
            Ty::Dyn(_) => vec![(0, Heap::Dyn(t.clone()))],
            Ty::Fn(..) => vec![(0, Heap::Fn)],
            Ty::Handle(Hk::Guard, _) => vec![(0, Heap::Guard)],
            Ty::Handle(..) => vec![(0, Heap::Handle)],
            Ty::Param(p) => if self.params[*p].copy { vec![] } else { vec![(0, Heap::List(Ty::Bad))] },
            Ty::Tuple(ts) => {
                let (mut out, mut off) = (vec![], 0);
                for t in ts { out.extend(shift(self.heap(t), off)); off += self.size(t); }
                out
            }
            Ty::Opt(t) => shift(self.heap(t), 1).collect(),
            Ty::Res(t, e) => shift(self.heap(t), 1).chain(shift(self.heap(e), 1 + self.size(t))).collect(),
            Ty::Struct(i) => {
                let s = &self.structs[*i];
                let (mut out, mut off) = (vec![], s.cases.is_some() as usize);
                for (_, t) in s.fields.iter().chain(s.cases.iter().flatten().flat_map(|c| &c.fields)) {
                    out.extend(shift(self.heap(t), off));
                    off += self.size(t);
                }
                out
            }
            _ => vec![],
        }
    }

    /// Is this a type that is copied (not moved) when assigned?
    pub fn copyable(&self, t: &Ty) -> bool { self.heap(t).iter().all(|(_, k)| matches!(k, Heap::Str | Heap::Fn | Heap::Handle)) }

    pub fn show_all(&self, ts: &[Ty]) -> String { ts.iter().map(|t| self.show(t)).collect::<Vec<_>>().join(", ") }
    /// A type that will take `?` or `!`, so that `(fn() -> int)?` is not confused with `fn() -> int?`.
    fn show_base(&self, t: &Ty) -> String {
        match t { Ty::Fn(..) | Ty::Opt(_) | Ty::Res(..) => format!("({})", self.show(t)), _ => self.show(t) }
    }

    pub fn show(&self, t: &Ty) -> String {
        match t {
            Ty::Int => "int".into(),
            Ty::Float => "float".into(),
            Ty::Bool => "bool".into(),
            Ty::Byte => "byte".into(),
            Ty::Str => "str".into(),
            Ty::Void => "void".into(),
            Ty::Bad => "?".into(),
            Ty::List(t) => format!("List<{}>", self.show(t)),
            t if t.is_set() => { let Ty::Map(k, _) = t else { unreachable!() }; format!("Set<{}>", self.show(k)) }
            Ty::Map(k, v) => format!("Map<{}, {}>", self.show(k), self.show(v)),
            Ty::Tuple(ts) => format!("({})", self.show_all(ts)),
            Ty::Fn(ps, r) if **r == Ty::Void => format!("fn({})", self.show_all(ps)),
            Ty::Fn(ps, r) => format!("fn({}) -> {}", self.show_all(ps), self.show(r)),
            // `fn draw(s: Shape)` makes the parameter `Shape(s)`.
            Ty::Param(p) => self.params[*p].name.split('(').next().unwrap().to_string(),
            Ty::Handle(k, t) => format!("{}<{}>", k.name(), self.show(t)),
            Ty::Ptr => "Ptr".into(),
            Ty::Box(t) => self.show(t),
            Ty::Dyn(t) => self.dyns[*t].name.clone(),
            Ty::Opt(t) => format!("{}?", self.show_base(t)),
            Ty::Res(t, e) if **e == Ty::Str => format!("{}!", self.show_base(t)),
            Ty::Res(t, e) => format!("{}!{}", self.show_base(t), self.show(e)),
            Ty::Struct(i) if self.structs[*i].args.is_empty() => self.structs[*i].name.clone(),
            Ty::Struct(i) => format!("{}<{}>", self.structs[*i].name, self.show_all(&self.structs[*i].args)),
        }
    }
}

pub type Local = usize;
pub type BlockId = usize;

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub local: Local,
    /// If true, `local` is an address and the value is in memory.
    pub deref: bool,
    pub off: usize,
    pub ty: Ty,
}

#[derive(Clone, Debug)]
pub enum Operand {
    Int(i64),
    Float(f64),
    Str(&'static str),
    Copy(Place),
    /// Takes the bits and zeroes the source.
    Move(Place),
    Zero(Ty),
    /// The zero state of a local whose type becomes known later.
    ZeroOf(Local),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// `Inc` is for loop counters, which are known not to overflow.
pub enum Op { Inc, Add, Sub, Mul, Div, Rem, Eq, Ne, Lt, Le, Gt, Ge }

#[derive(Clone, Debug)]
pub enum RtArg {
    Val(Operand),
    /// The value is written to memory and its address is given.
    Ptr(Operand),
    Desc(Ty),
    /// The address of a generated body
    Code(usize),
}

#[derive(Clone, Debug)]
pub enum Rv {
    Use(Operand),
    /// Increases the counters of texts, copies lists deeply.
    Clone(Operand),
    Bin(Op, Operand, Operand),
    Not(Operand),
    NegF(Operand),
    Eq(Operand, Operand, Ty),
    IntToFloat(Operand),
    Pack(Vec<Operand>),
    /// The address of a list element. If it is out of bounds, the program stops.
    Elem { list: Operand, index: Operand, ty: Ty },
    /// An element whose bounds are already known from the loop.
    ElemUnchecked { list: Operand, index: Operand, ty: Ty },
    ListLen(Operand),
    /// The address of the value inside a `Ty::Box`
    BoxAt(Operand),
    Format(Vec<Operand>, Vec<Ty>),
    /// Appends the parts to the first text. Takes ownership of the old text, the result must be written in its place.
    Append(Operand, Vec<Operand>, Vec<Ty>),
    Call { func: usize, args: Vec<Operand>, outs: Vec<Place> },
    /// Makes a function value. If not `heap`, the captures stay on the stack and the value is
    /// valid only during the call right after it.
    Closure { func: usize, env: Vec<Operand>, env_ty: Ty, heap: bool },
    CallPtr { f: Operand, args: Vec<Operand>, arg_tys: Vec<Ty> },
    Rt(&'static str, Vec<RtArg>),
    /// A C call. `outs`: the new values of the parameters C writes through an address
    C { func: usize, args: Vec<(Operand, CTy, bool)>, ret: CTy, outs: Vec<Place> },
}

#[derive(Clone, Debug)]
pub enum St {
    Set(Place, Rv),
    Drop(Place),
    /// This variable is read here in the source code (for the move check).
    Touch(Place, String),
    /// Something inside this place was moved through an address (for the move check).
    Gone(Place),
}

#[derive(Clone, Debug)]
pub enum Term {
    None,
    Goto(BlockId),
    If(Operand, BlockId, BlockId),
    Return,
    Unreachable,
}

#[derive(Clone, Debug)]
pub struct Block { pub sts: Vec<(St, Span)>, pub term: Term }

#[derive(Clone, Debug)]
pub struct LocalDecl { pub ty: Ty, pub name: Option<String>, pub addr: bool }

#[derive(Clone, Debug)]
pub struct Body {
    pub name: String,
    pub span: Span,
    pub params: Vec<(Local, crate::ast::Mode)>,
    pub ret: Local,
    pub locals: Vec<LocalDecl>,
    pub blocks: Vec<Block>,
}

impl Body {
    /// The places a statement reads and moves.
    pub fn operands(rv: &Rv) -> Vec<&Operand> {
        match rv {
            Rv::Use(a) | Rv::Clone(a) | Rv::Not(a) | Rv::NegF(a) | Rv::IntToFloat(a) | Rv::ListLen(a) | Rv::BoxAt(a) => vec![a],
            Rv::Bin(_, a, b) | Rv::Eq(a, b, _) => vec![a, b],
            Rv::Elem { list, index, .. } | Rv::ElemUnchecked { list, index, .. } => vec![list, index],
            Rv::Pack(v) | Rv::Format(v, _) => v.iter().collect(),
            Rv::Append(s, v, _) => std::iter::once(s).chain(v).collect(),
            Rv::Call { args, .. } => args.iter().collect(),
            Rv::Closure { env, .. } => env.iter().collect(),
            Rv::C { args, .. } => args.iter().map(|a| &a.0).collect(),
            Rv::CallPtr { f, args, .. } => std::iter::once(f).chain(args).collect(),
            Rv::Rt(_, args) => args.iter().filter_map(|a| match a { RtArg::Val(o) | RtArg::Ptr(o) => Some(o), _ => None }).collect(),
        }
    }
}
