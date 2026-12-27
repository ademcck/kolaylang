//! Type checking and MIR generation, both done in one pass.
//!
//! Ownership: every expression gives a `Val`, and its `Own` tells who owns it.
//! Temporaries and variables that own memory are registered in their scope and cleaned up
//! when it ends. The source of a moved value is zeroed, so a second cleanup does nothing.
use crate::ast::*;
use crate::diag::{Diag, Source, Span};
use crate::ide::{self, Ide, Note, CURSOR};
use crate::mir::*;
use crate::native::Native;
use std::collections::HashMap;

/// The error was reported and this expression is abandoned.
pub struct Reported;
type R<T> = Result<T, Reported>;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Own {
    /// Owns no memory, or is a constant stored in the program.
    Const,
    /// A temporary registered in the scope, can be moved.
    Temp,
    /// The whole of a named variable, which can be moved.
    Var(Local),
    /// Belongs to someone else, can only be read.
    Borrow,
}

#[derive(Clone, Debug)]
struct Val { op: Operand, ty: Ty, own: Own }

#[derive(Clone)]
struct Binding {
    place: Place,
    is_mut: bool,
    movable: bool,
    /// The actual variable looked at in the freeze check.
    root: Local,
    kind: BindKind,
    decl: Span,
}

#[derive(Clone, Copy, PartialEq)]
enum BindKind { Let, Match, Param, Loop, SelfParam, Lambda, Captured, With }

#[derive(Default)]
struct Scope { names: HashMap<String, Binding>, drops: Vec<Local> }

#[derive(Clone)]
struct LoopCtx { cont: BlockId, end: BlockId, cont_depth: usize, end_depth: usize, broke: bool }

/// The code of a branch
#[derive(Clone, Copy)]
enum Branch<'e> { Expr(&'e Expr), Block(&'e [Stmt]) }

/// Where the branches put their common value
struct Slot { result: Local, ty: Option<Ty>, want: Option<Ty> }

/// Does the pattern give a name to a part of the value?
fn names_part(p: &Pat) -> bool {
    match &p.kind {
        PatKind::Bind(_) => true,
        PatKind::Some(p) | PatKind::Ok(p) | PatKind::Err(p) => names_part(p),
        PatKind::Case(_, Some(ps)) | PatKind::Tuple(ps) | PatKind::Or(ps) => ps.iter().any(names_part),
        _ => false,
    }
}

#[derive(Clone, Default)]
enum RetCtx {
    #[default]
    Script,
    Fn(Ty),
    /// A short function that is inlined
    Lambda { result: Local, end: BlockId, depth: usize, ty: Option<Ty>, want: Option<Ty>, outer: Box<RetCtx> },
    /// A short function with its own body, whose return type is set by the first `return`
    Infer(Option<Ty>),
}

impl RetCtx {
    /// `?` and `fail` in an inlined function leave the function around it.
    fn around(&self) -> &RetCtx { match self { RetCtx::Lambda { outer, .. } => outer.around(), r => r } }
}

/// `lent`: a read parameter whose type is written directly as `fn(...)`. The short function
/// passed to it does not outlive the call, so it can change the variables around it.
#[derive(Clone)]
struct SigParam { name: String, mode: Mode, ty: Ty, default: Option<Expr>, lent: bool }

struct Sig { params: Vec<SigParam>, ret: Ty, has_self: bool }

#[derive(Clone, Copy, PartialEq)]
enum BoundKind { Trait(usize), Ord, Num, Key,
    /// The values an `http.serve` handler can send
    Reply }

/// Generic code is checked once with parameters of unknown type (`Template`), then
/// generated separately for each type it is used with (`Instance`).
#[derive(Clone, Copy, PartialEq)]
enum CodeMode { Normal, Template, Instance }

/// How does the short function use the variables around it?
#[derive(Clone, Copy, PartialEq)]
enum Cap {
    /// Lives during the call and works on the variables themselves.
    Lent,
    /// Like `Lent`, but runs on several threads at once and cannot change anything.
    Parallel,
    /// Can be stored, takes copies or ownership.
    Keep,
    /// Like `Keep`, but runs only once and can give away what it took (`spawn`).
    Once,
}

/// A bound C function
struct CFn { params: Vec<(CTy, Ty, bool)>, ret: (CTy, Ty) }

struct StructEntry<'a> {
    module: usize,
    decl: &'a StructDecl,
    args: Vec<Ty>,
    /// The index of the original definition
    template: usize,
    tmap: HashMap<String, Ty>,
    traits: Vec<usize>,
}

struct FnEntry<'a> {
    module: usize,
    owner: Option<Ty>,
    decl: &'a FnDecl,
    /// What the type names stand for (`T`, `Self`)
    tmap: HashMap<String, Ty>,
    /// The parameters to be found from the call
    open: Vec<usize>,
    template: bool,
    body: usize,
    queued: bool,
}

pub struct Lowered {
    pub types: Types,
    pub bodies: Vec<Body>,
    pub errors: Vec<Diag>,
    /// The index of the start code in `bodies`
    pub script: usize,
    pub tests: Vec<(String, usize)>,
    /// Does anything run at the same time?
    pub threads: bool,
    /// The C functions used: library and name
    pub externs: Vec<(String, String)>,
    pub ide: Option<Ide>,
}

/// A source file. The first one is the main file.
/// `std`: the language's own library
pub struct Module { pub prog: Program, pub imports: HashMap<String, usize>, pub std: bool, /** Built-in modules without permission */ pub denied: Vec<&'static str> }

/// A checked pattern whose type is known
enum P {
    Any,
    Bind(String, Span),
    Lit(String, Operand),
    /// Which case it is (0 for `none`, `err` and `false`) and the inner patterns
    Case(usize, Vec<P>),
    Or(Vec<P>),
}

/// The body being generated
#[derive(Default)]
struct Frame {
    locals: Vec<LocalDecl>,
    born: Vec<BlockId>,
    blocks: Vec<Block>,
    cur: BlockId,
    dead: bool,
    scopes: Vec<Scope>,
    loops: Vec<LoopCtx>,
    /// Variables that must not change. `true` if a loop is going over it, `false` if a
    /// `match` or `if let` is looking into it.
    frozen: Vec<(Local, bool)>,
    /// In `for mut x in list`, `x` is a part of the list: x -> (list, the number of freezes
    /// at that moment)
    owners: HashMap<Local, (Local, usize)>,
    /// Addresses into a `Ty::Box`, and the place that holds the outermost one
    inside: HashMap<Local, Place>,
    ret: RetCtx,
    ret_local: Local,
    /// The address of what a short function captured, and the places of those changed in its body
    env: Option<Local>,
    written: Vec<usize>,
    /// The places of function values lent by the caller, which cannot be stored
    lent: Vec<(Local, usize)>,
    /// Tasks started without a name. They are waited for when the body ends.
    group: Option<Local>,
    /// The expressions that gave an item without copying it, and the variable the item is in
    looked: HashMap<Span, Option<Local>>,
}

struct Lower<'a> {
    src: &'a Source,
    types: Types,
    errors: Vec<Diag>,
    move_errors: Vec<Diag>,
    /// The file and type names of the code being compiled
    module: usize,
    tmap: HashMap<String, Ty>,
    mode: CodeMode,
    modules: &'a [Module],
    bodies: Vec<Option<Body>>,
    // Global names are kept per file.
    struct_ids: HashMap<(usize, String), usize>,
    structs: Vec<StructEntry<'a>>,
    insts: HashMap<(usize, Vec<Ty>), usize>,
    trait_ids: HashMap<(usize, String), usize>,
    traits: Vec<(usize, &'a TraitDecl)>,
    /// The bounds of the type parameters, in the same order as `types.params`
    bounds: Vec<Vec<BoundKind>>,
    fn_ids: HashMap<(usize, String), usize>,
    method_ids: HashMap<(Ty, String), usize>,
    fns: Vec<FnEntry<'a>>,
    sigs: Vec<Sig>,
    fn_insts: HashMap<(usize, Vec<Ty>), usize>,
    /// Wrappers of the named functions used as values
    wrappers: HashMap<usize, usize>,
    /// Bodies needed by running code that are not generated yet
    queue: Vec<usize>,
    /// The methods called through a trait: the function, the trait, and for how many types it was generated
    choosers: Vec<(usize, usize, usize)>,
    filling: bool,
    overflow: bool,
    /// Map keys and Set items to check when the fields of all types are known
    late_keys: Option<Vec<(Ty, Span, usize)>>,
    const_ids: HashMap<(usize, String), usize>,
    consts: Vec<(usize, &'a ConstDecl)>,
    const_stack: Vec<usize>,
    in_script: bool,
    hidden: usize,
    /// The expression whose result is only looked at. An item found in a list then stays where it is.
    look: Option<Span>,
    script_names: Vec<String>,
    /// Is the last value looped over a Map entry?
    map_elem: bool,
    span: Span,
    in_unsafe: bool,
    threads: bool,
    c_ids: HashMap<(usize, String), usize>,
    c_fns: Vec<CFn>,
    externs: Vec<(String, String)>,
    /// The bodies that run a task, by result type
    task_bodies: HashMap<Ty, usize>,
    /// Filled only when an editor asks.
    ide: Option<Ide>,
    fr: Frame,
}

impl std::ops::Deref for Lower<'_> { type Target = Frame; fn deref(&self) -> &Frame { &self.fr } }
impl std::ops::DerefMut for Lower<'_> { fn deref_mut(&mut self) -> &mut Frame { &mut self.fr } }

pub fn lower(src: &Source, modules: &[Module], ide: bool) -> Lowered {
    let mut l = Lower {
        src, types: Types::default(), errors: vec![], move_errors: vec![], module: 0, tmap: HashMap::new(), mode: CodeMode::Normal, modules,
        bodies: vec![], struct_ids: HashMap::new(), structs: vec![], insts: HashMap::new(), trait_ids: HashMap::new(), traits: vec![], bounds: vec![],
        fn_ids: HashMap::new(), method_ids: HashMap::new(), fns: vec![], sigs: vec![], fn_insts: HashMap::new(), wrappers: HashMap::new(),
        queue: vec![], choosers: vec![], filling: false, overflow: false, late_keys: None, const_ids: HashMap::new(), consts: vec![], const_stack: vec![],
        in_script: false, hidden: 0, look: None, script_names: vec![], map_elem: false, span: Span::default(), in_unsafe: false, threads: false, c_ids: HashMap::new(), c_fns: vec![], externs: vec![], task_bodies: HashMap::new(), ide: ide.then(Ide::default), fr: Frame::default(),
    };
    let (script, tests) = l.program();
    // Generic code that is only checked has no body, an empty one takes its place.
    let empty = || Body {
        name: String::new(), span: Span::default(), params: vec![], ret: 0,
        locals: vec![LocalDecl { ty: Ty::Void, name: None, addr: false }], blocks: vec![Block { sts: vec![], term: Term::Return }],
    };
    let errors = if l.errors.is_empty() { l.move_errors } else { l.errors };
    Lowered { types: l.types, bodies: l.bodies.into_iter().map(|b| b.unwrap_or_else(empty)).collect(), errors, script, tests, threads: l.threads, externs: l.externs, ide: l.ide }
}

const MODULES: &[&str] = &["json", "cli", "csv", "toml", "yaml"];
/// Functions of `MODULES` whose result depends on the type it goes to
const TYPED: &[(&str, &[&str])] = &[("json", &["parse", "stringify", "pretty", "value", "schema", "$param"]), ("csv", &["parse", "stringify"]), ("toml", &["parse", "stringify"]), ("yaml", &["parse", "stringify"])];
/// Libraries written in the language itself
pub const STD: &[(&str, &str)] = &[
    ("http", include_str!("std/http.kly")), ("process", include_str!("std/process.kly")), ("url", include_str!("std/url.kly")), ("console", include_str!("std/console.kly")),
    ("fs", include_str!("std/fs.kly")), ("path", include_str!("std/path.kly")), ("env", include_str!("std/env.kly")),
    ("time", include_str!("std/time.kly")), ("date", include_str!("std/date.kly")),
    ("json", include_str!("std/json.kly")), ("html", include_str!("std/html.kly")), ("xml", include_str!("std/xml.kly")), ("hash", include_str!("std/hash.kly")), ("crypto", include_str!("std/crypto.kly")),
    ("jwt", include_str!("std/jwt.kly")), ("uuid", include_str!("std/uuid.kly")), ("base64", include_str!("std/base64.kly")), ("bytes", include_str!("std/bytes.kly")),
    ("sqlite", include_str!("std/sqlite.kly")), ("sql", include_str!("std/sql.kly")), ("gzip", include_str!("std/gzip.kly")), ("zip", include_str!("std/zip.kly")), ("stats", include_str!("std/stats.kly")),
    ("net", include_str!("std/net.kly")), ("ws", include_str!("std/ws.kly")), ("log", include_str!("std/log.kly")), ("mail", include_str!("std/mail.kly")), ("browser", include_str!("std/browser.kly")),
    ("re", include_str!("std/re.kly")), ("math", include_str!("std/math.kly")), ("random", include_str!("std/random.kly")),
];
/// Methods of the built-in types that are written in the language itself: the type and the file.
/// They are functions whose first parameter is the value.
pub const EXTRA: &[(&str, &str)] = &[
    ("str", include_str!("std/str.kly")), ("List", include_str!("std/list.kly")), ("Map", include_str!("std/map.kly")), ("Set", include_str!("std/set.kly")),
    ("int", include_str!("std/int.kly")), ("float", include_str!("std/float.kly")),
];
/// The type whose extra methods can be called on this value
fn extra_owner(t: &Ty) -> &'static str {
    match t { Ty::Str => "str", Ty::List(_) => "List", t if t.is_set() => "Set", Ty::Map(..) => "Map", Ty::Int => "int", Ty::Float => "float", _ => "" }
}
pub fn is_std(name: &str) -> bool { MODULES.contains(&name) || STD.iter().any(|s| s.0 == name) }
const BUILTIN_FNS: &[&str] = &["print", "int", "float", "byte", "stop", "assert", "input"];
/// If the user defines a type with the same name, theirs is used.
const HANDLES: &[&str] = &["Shared", "Channel", "Ptr"];
const LIST_MUT: &[&str] = &["push", "pop", "insert", "remove", "clear", "sort", "reverse", "swap"];
const LAZY: &[&str] = &["lines", "chars", "split", "map", "filter"];
const CONSUME: &[&str] = &["count", "sum", "any", "all", "find", "fold", "min", "max"];

/// `1..5`, and the same with `.step(2)` or `.reversed()`
fn is_range(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Range { .. } => true,
        ExprKind::Call(c, _) => matches!(&c.kind, ExprKind::Field(o, m) if matches!(&**m, "step" | "reversed") && is_range(o)),
        _ => false,
    }
}

/// A `T!` whose error is a text
fn res(t: Ty) -> Ty { Ty::Res(Box::new(t), Box::new(Ty::Str)) }

fn whole(local: Local, ty: Ty) -> Place { Place { local, deref: false, off: 0, ty } }

fn is_int_lit(e: &Expr) -> bool {
    match &e.kind { ExprKind::Int(_) => true, ExprKind::Neg(e) => is_int_lit(e), _ => false }
}

/// Walks all expressions in the tree.
fn walk<'e>(e: &'e Expr, f: &mut dyn FnMut(&'e Expr)) {
    f(e);
    match &e.kind {
        ExprKind::Str(ps) => for p in ps { if let StrPart::Expr(e) = p { walk(e, f) } },
        ExprKind::List(v) | ExprKind::Tuple(v) => for e in v { walk(e, f) },
        ExprKind::Map(v) => for (k, e) in v { walk(k, f); walk(e, f) },
        ExprKind::Match(t, arms) => {
            walk(t, f);
            for a in arms {
                if let Some(g) = &a.guard { walk(g, f) }
                match &a.body { FnBody::Block(b) => for s in b { walk_stmt(s, f) }, FnBody::Short(s) => walk_stmt(s, f) }
            }
        }
        ExprKind::Neg(a) | ExprKind::Not(a) | ExprKind::Field(a, _) | ExprKind::Try(a) | ExprKind::Spawn(a) | ExprKind::Unsafe(a) => walk(a, f),
        ExprKind::Bin(_, a, b) | ExprKind::Index(a, b) | ExprKind::Range { from: a, to: b, .. } => { walk(a, f); walk(b, f) }
        ExprKind::Call(c, args) => { walk(c, f); for a in args { walk(&a.value, f) } }
        ExprKind::OrElse(a, r) => { walk(a, f); match &**r { OrRhs::Expr(e) => walk(e, f), OrRhs::Jump(s) => walk_stmt(s, f) } }
        ExprKind::Lambda(l) => match &l.body { FnBody::Block(b) => for s in b { walk_stmt(s, f) }, FnBody::Short(s) => walk_stmt(s, f) },
        ExprKind::If(c, a, b) => { walk_cond(c, f); walk(a, f); walk(b, f) }
        ExprKind::Block(b) => for s in b { walk_stmt(s, f) },
        _ => {}
    }
}
/// Can this code start a task without a name?
fn spawns(body: &[Stmt]) -> bool {
    let mut yes = false;
    for s in body { walk_stmt(s, &mut |e| yes |= matches!(e.kind, ExprKind::Spawn(_))); }
    yes
}
fn walk_cond<'e>(c: &'e Cond, f: &mut dyn FnMut(&'e Expr)) {
    match c { Cond::Expr(e) | Cond::Let { value: e, .. } => walk(e, f), Cond::And(a, b) => { walk_cond(a, f); walk_cond(b, f) } }
}
/// The places that `let mut` in a condition opens for writing
fn opened<'e>(c: &'e Cond, f: &mut dyn FnMut(&'e Expr)) {
    match c { Cond::Let { is_mut: true, value, .. } => f(value), Cond::And(a, b) => { opened(a, f); opened(b, f) } _ => {} }
}
fn walk_stmt<'e>(s: &'e Stmt, f: &mut dyn FnMut(&'e Expr)) {
    match &s.kind {
        StmtKind::Let { value, .. } | StmtKind::LetTuple { value, .. } => walk(value, f),
        StmtKind::Assign { target, value, .. } => { walk(target, f); walk(value, f) }
        StmtKind::Expr(e) | StmtKind::Fail(e) | StmtKind::Return(Some(e)) => walk(e, f),
        StmtKind::If(c, a, b) => { walk_cond(c, f); for s in a.iter().chain(b) { walk_stmt(s, f) } }
        StmtKind::While(c, b) => { walk_cond(c, f); for s in b { walk_stmt(s, f) } }
        StmtKind::Unsafe(b) => for s in b { walk_stmt(s, f) },
        StmtKind::For { iter, body, .. } => { walk(iter, f); for s in body { walk_stmt(s, f) } }
        _ => {}
    }
}

fn root_name(e: &Expr) -> Option<&str> {
    match &e.kind {
        ExprKind::Name(n) => Some(n),
        ExprKind::Field(a, _) | ExprKind::Index(a, _) => root_name(a),
        _ => None,
    }
}

/// The names a short function uses from around it, and where each is first used
fn names_in(e: &Expr) -> Vec<(String, Span)> {
    let mut w = Free { bound: vec![], out: vec![] };
    w.expr(e);
    w.out
}
fn free_names(l: &Lambda) -> Vec<(String, Span)> {
    let mut w = Free { bound: vec![], out: vec![] };
    w.lambda(l);
    w.out
}

struct Free { bound: Vec<String>, out: Vec<(String, Span)> }

impl Free {
    fn lambda(&mut self, l: &Lambda) {
        let n = self.bound.len();
        self.bound.extend(l.params.iter().map(|p| p.name.clone()));
        self.body(&l.body);
        self.bound.truncate(n);
    }
    fn body(&mut self, b: &FnBody) { match b { FnBody::Block(b) => self.block(b), FnBody::Short(s) => { let n = self.bound.len(); self.stmt(s); self.bound.truncate(n) } } }
    fn block(&mut self, b: &[Stmt]) {
        let n = self.bound.len();
        for s in b { self.stmt(s); }
        self.bound.truncate(n);
    }
    /// The name given by the condition stays in the caller's scope.
    fn cond(&mut self, c: &Cond) {
        match c {
            Cond::Expr(e) => self.expr(e),
            Cond::Let { name, value, .. } => { self.expr(value); self.bound.push(name.clone()) }
            Cond::And(a, b) => { self.cond(a); self.cond(b) }
        }
    }
    fn stmt(&mut self, s: &Stmt) {
        let n = self.bound.len();
        match &s.kind {
            StmtKind::Let { name, value, .. } => { self.expr(value); self.bound.push(name.clone()) }
            StmtKind::LetTuple { names, value } => { self.expr(value); self.bound.extend(names.iter().map(|n| n.name.clone())) }
            StmtKind::Assign { target, value, .. } => { self.expr(target); self.expr(value) }
            StmtKind::Expr(e) | StmtKind::Fail(e) | StmtKind::Return(Some(e)) => self.expr(e),
            StmtKind::If(c, a, b) => { self.cond(c); self.block(a); self.bound.truncate(n); self.block(b) }
            StmtKind::While(c, b) => { self.cond(c); self.block(b); self.bound.truncate(n) }
            StmtKind::Unsafe(b) => self.block(b),
            StmtKind::For { first, parts, name, iter, body, .. } => {
                self.expr(iter);
                self.bound.extend(first.iter().map(|f| f.0.clone()).chain(parts.iter().map(|p| p.name.clone())).chain([name.clone()]));
                self.block(body);
                self.bound.truncate(n);
            }
            StmtKind::Return(None) | StmtKind::Break | StmtKind::Continue => {}
        }
    }
    fn pat(&mut self, p: &Pat) {
        match &p.kind {
            PatKind::Bind(n) => self.bound.push(n.clone()),
            PatKind::Some(p) | PatKind::Ok(p) | PatKind::Err(p) => self.pat(p),
            PatKind::Case(_, Some(ps)) | PatKind::Tuple(ps) | PatKind::Or(ps) => for p in ps { self.pat(p) },
            _ => {}
        }
    }
    fn expr(&mut self, e: &Expr) {
        let n = self.bound.len();
        match &e.kind {
            ExprKind::Name(x) => if !self.bound.contains(x) && !self.out.iter().any(|o| o.0 == *x) { self.out.push((x.clone(), e.span)) },
            ExprKind::Str(ps) => for p in ps { if let StrPart::Expr(e) = p { self.expr(e) } },
            ExprKind::List(v) | ExprKind::Tuple(v) => for e in v { self.expr(e) },
            ExprKind::Map(v) => for (k, e) in v { self.expr(k); self.expr(e) },
            ExprKind::Match(t, arms) => {
                self.expr(t);
                for a in arms {
                    self.pat(&a.pat);
                    if let Some(g) = &a.guard { self.expr(g) }
                    self.body(&a.body);
                    self.bound.truncate(n);
                }
            }
            ExprKind::Neg(a) | ExprKind::Not(a) | ExprKind::Field(a, _) | ExprKind::Try(a) | ExprKind::Spawn(a) | ExprKind::Unsafe(a) => self.expr(a),
            ExprKind::Bin(_, a, b) | ExprKind::Index(a, b) | ExprKind::Range { from: a, to: b, .. } => { self.expr(a); self.expr(b) }
            ExprKind::Call(c, args) => { self.expr(c); for a in args { self.expr(&a.value) } }
            ExprKind::OrElse(a, r) => { self.expr(a); match &**r { OrRhs::Expr(e) => self.expr(e), OrRhs::Jump(s) => self.stmt(s) } }
            ExprKind::Lambda(l) => self.lambda(l),
            ExprKind::If(c, a, b) => { self.cond(c); self.expr(a); self.bound.truncate(n); self.expr(b) }
            ExprKind::Block(b) => self.block(b),
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) | ExprKind::None => {}
        }
        self.bound.truncate(n);
    }
}

/// Spelling distance. Swapping two neighbouring letters counts as one difference.
pub fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut d = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            d[i][j] = if i == 0 || j == 0 { i + j } else {
                let mut v = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + (a[i - 1] != b[j - 1]) as usize);
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] { v = v.min(d[i - 2][j - 2] + 1); }
                v
            };
        }
    }
    d[a.len()][b.len()]
}

impl<'a> Lower<'a> {
    // ---------------------------------------------------------------- errors

    fn err<T>(&mut self, d: Diag) -> R<T> { self.errors.push(d); Err(Reported) }
    fn show(&self, t: &Ty) -> String { self.types.show(t) }

    fn mismatch<T>(&mut self, span: Span, want: &Ty, got: &Ty) -> R<T> {
        if *want == Ty::Bad || *got == Ty::Bad { return Err(Reported); }
        let text = self.src.text[span.start as usize..span.end as usize].to_string();
        let d = Diag::new("E0202", span, format!("expected {}, found {}", self.show(want), self.show(got)));
        let d = match (want, got) {
            (Ty::Float, Ty::Int) => d.help("write the conversion explicitly").fix(span, format!("float({text})")),
            (Ty::Int, Ty::Float) => d.help("to drop the decimal part, write the conversion explicitly").fix(span, format!("int({text})")),
            (Ty::Str, Ty::Int | Ty::Float | Ty::Bool) if !text.contains('"') => d.help("put the value inside a string").fix(span, format!("\"{{{text}}}\"")),
            (Ty::Int, Ty::Str) => d.help("use .to_int() to convert a string to a number, it can fail"),
            (w, Ty::Opt(g)) if **g == *w => d.help("the value may be missing: pass it to the caller with '?' or give a fallback with 'or'"),
            (w, Ty::Res(g, _)) if **g == *w => d.help("this can fail: pass the error to the caller with '?' or give a fallback with 'or'"),
            (Ty::Dyn(_), Ty::Struct(i)) => { let n = &self.structs[*i].decl.name; d.help(format!("add it to the type definition: {n}: {}", self.show(want))) }
            _ => d,
        };
        self.err(d)
    }

    fn suggest(&self, name: &str, options: impl Iterator<Item = String>) -> Option<String> {
        options.map(|o| (distance(name, &o), o)).filter(|(d, o)| *d <= 2 && *d < o.chars().count()).min().map(|(_, o)| o)
    }

    fn with_suggestion(&self, d: Diag, span: Span, name: &str, options: Vec<String>) -> Diag {
        match self.suggest(name, options.into_iter()) {
            Some(s) => d.help(format!("did you mean: {s}")).fix(span, s),
            None => d,
        }
    }

    // ---------------------------------------------------------------- editor

    /// Is this name the one to be completed?
    fn at_cursor(&self, name: &str) -> bool { self.ide.is_some() && name == CURSOR }
    fn note(&mut self, span: Span, name: &str, text: impl FnOnce(&Self) -> String, decl: Option<Span>) {
        if self.ide.is_none() || name.starts_with('$') || name == CURSOR { return; }
        let text = text(self);
        self.ide.as_mut().unwrap().notes.push(Note { span, name: name.into(), text, decl });
    }
    fn note_builtin(&mut self, owner: &str, name: &str, span: Span) {
        if self.ide.is_none() { return; }
        if let Some((o, sig, doc)) = ide::builtin(owner, name) {
            self.note(span, name, |_| format!("{o}{}{sig}\n{doc}", if o.is_empty() { "" } else { "." }), None);
        }
    }
    fn fn_text(&self, id: usize) -> String {
        let (f, s) = (&self.fns[id], &self.sigs[id]);
        let gs = f.decl.generics.iter().map(|g| match g.bounds.as_slice() {
            [] => g.name.clone(),
            b => format!("{}: {}", g.name, b.iter().map(|b| b.name.as_str()).collect::<Vec<_>>().join(" + ")),
        }).collect::<Vec<_>>().join(", ");
        let ps = s.params.iter().zip(&f.decl.params).map(|(p, d)| {
            let mode = match p.mode { Mode::Read => "", Mode::Mut => "mut ", Mode::Take => "take " };
            if p.name == "self" { return format!("{mode}self"); }
            let ty = if p.ty == Ty::Bad { "?".into() } else { self.show(&p.ty) };
            let default = d.default.as_ref().map(|e| format!(" = {}", &self.src.text[e.span.start as usize..e.span.end as usize])).unwrap_or_default();
            format!("{mode}{}: {ty}{default}", p.name)
        }).collect::<Vec<_>>().join(", ");
        let ret = match &s.ret { Ty::Void => String::new(), Ty::Bad => " -> ?".into(), t => format!(" -> {}", self.show(t)) };
        format!("fn {}{}({ps}){ret}", f.decl.name, if gs.is_empty() { gs } else { format!("<{gs}>") })
    }
    fn type_text(&self, id: usize) -> String {
        let s = &self.types.structs[id];
        let list = |fs: &[(String, Ty)]| fs.iter().map(|(n, t)| format!("{n}: {}", self.show(t))).collect::<Vec<_>>();
        let body = match &s.cases {
            Some(cs) => cs.iter().map(|c| if c.fields.is_empty() { c.name.clone() } else { format!("{}({})", c.name, list(&c.fields).join(", ")) }).collect(),
            None => list(&s.fields),
        };
        let head = format!("{} {}", if s.cases.is_some() { "enum" } else { "struct" }, self.show(&Ty::Struct(id)));
        if body.is_empty() { return head; }
        format!("{head} {{\n    {}\n}}", body.join("\n    "))
    }
    fn field_decl(&self, id: usize, f: &str) -> Option<Span> { self.structs[id].decl.fields.iter().find(|p| p.name == f).map(|p| p.span) }

    /// The cursor is after the dot of a value of type `t`.
    fn complete_value<T>(&mut self, t: &Ty) -> R<T> {
        let mut out = self.ide.take().unwrap_or_default();
        match t {
            Ty::Struct(i) => {
                if self.types.structs[*i].cases.is_none() {
                    for (n, t) in &self.types.structs[*i].fields { out.add(n, ide::Kind::Field, self.show(t), self.field_decl(*i, n), ""); }
                }
                self.complete_methods(t, true, &mut out);
                out.add("clone", ide::Kind::Method, "clone()".into(), None, "Returns a copy.");
            }
            Ty::Param(_) => { self.complete_methods(t, true, &mut out); out.add("clone", ide::Kind::Method, "clone()".into(), None, "Returns a copy."); }
            Ty::Tuple(ts) => for (i, t) in ts.iter().enumerate() { out.add(&i.to_string(), ide::Kind::Field, self.show(t), None, ""); },
            Ty::Str => out.add_builtins("str"),
            Ty::Float => out.add_builtins("float"),
            Ty::List(_) => out.add_builtins("List"),
            t if t.is_set() => out.add_builtins("Set"),
            Ty::Map(..) => out.add_builtins("Map"),
            Ty::Ptr => out.add_builtins("Ptr"),
            Ty::Handle(k, _) => out.add_builtins(match k { Hk::Task => "Task", Hk::Shared => "Shared", _ => "Channel" }),
            _ => {}
        }
        self.ide = Some(out);
        Err(Reported)
    }
    fn complete_methods(&mut self, t: &Ty, on_value: bool, out: &mut Ide) {
        for m in self.method_names(t) {
            let Some(i) = self.find_method(t, &m) else { continue };
            if self.sigs[i].has_self == on_value { out.add(&m, ide::Kind::Method, self.fn_text(i), Some(self.fns[i].decl.span), self.doc(self.fns[i].decl.span)); }
        }
    }
    /// The cursor is after `a.`.
    fn complete_member<T>(&mut self, a: &Expr) -> R<T> {
        if let Some(m) = self.module_of(a) {
            if let (true, Some(n), Some(o)) = (self.modules[m].std, root_name(a), &mut self.ide) { o.add_builtins(n); }
            return self.complete_module(m, false);
        }
        if let Some(s) = self.type_of_path(a) { return self.complete_type(s); }
        if let ExprKind::Name(m) = &a.kind {
            if self.lookup(m).is_none() && MODULES.contains(&&**m) {
                if let Some(o) = &mut self.ide { o.add_builtins(m); }
                return Err(Reported);
            }
        }
        // Ranges are not values on their own, but they have the list operations.
        let t = if is_range(a) { Ty::List(Box::new(Ty::Int)) } else { self.expr(a, None)?.ty };
        self.complete_value(&t)
    }
    fn complete_type<T>(&mut self, id: usize) -> R<T> {
        let mut out = self.ide.take().unwrap_or_default();
        let decl = self.structs[id].decl;
        for (c, d) in self.types.structs[id].cases.iter().flatten().zip(decl.cases.iter().flatten()) {
            let fs = c.fields.iter().map(|(n, t)| format!("{n}: {}", self.show(t))).collect::<Vec<_>>().join(", ");
            out.add(&c.name, ide::Kind::Case, if fs.is_empty() { c.name.clone() } else { format!("{}({fs})", c.name) }, Some(d.span), "");
        }
        self.complete_methods(&Ty::Struct(id), false, &mut out);
        self.ide = Some(out);
        Err(Reported)
    }
    fn complete_module<T>(&mut self, m: usize, only_types: bool) -> R<T> {
        let mut out = self.ide.take().unwrap_or_default();
        self.complete_globals(m, only_types, &mut out);
        self.ide = Some(out);
        Err(Reported)
    }
    /// The global names of file `m` that are visible from here
    fn complete_globals(&self, m: usize, only_types: bool, out: &mut Ide) {
        let here = m == self.module;
        for s in self.structs.iter().filter(|s| s.module == m && (here || s.decl.is_pub)) {
            out.add(&s.decl.name, ide::Kind::Type, if s.decl.cases.is_some() { "enum" } else { "struct" }.into(), Some(s.decl.span), "");
        }
        if only_types { return; }
        for ((k, n), i) in &self.fn_ids { let d = self.fns[*i].decl; if *k == m && (here || d.is_pub) { out.add(n, ide::Kind::Function, self.fn_text(*i), Some(d.span), self.doc(d.span)); } }
        for (k, c) in &self.consts { if *k == m && (here || c.is_pub) { out.add(&c.name, ide::Kind::Const, "const".into(), Some(c.span), ""); } }
    }
    /// The cursor is at the start of a new name: everything visible.
    fn complete_names(&mut self) {
        let mut out = self.ide.take().unwrap_or_default();
        for s in self.scopes.iter().rev() {
            for (n, b) in &s.names { out.add(n, ide::Kind::Variable, self.show(&b.place.ty), Some(b.decl), ""); }
        }
        self.complete_globals(self.module, false, &mut out);
        for (n, i) in &self.c_ids { if n.0 == self.module { let _ = i; out.add(&n.1, ide::Kind::Function, format!("{}() C function", n.1), None, "Called inside unsafe { }."); } }
        for m in MODULES.iter().copied().chain(STD.iter().map(|s| s.0)) { out.add(m, ide::Kind::Module, "built-in module".into(), None, ""); }
        for m in self.modules[self.module].imports.keys() { out.add(m, ide::Kind::Module, "file".into(), None, ""); }
        out.add_builtins("");
        self.ide = Some(out);
    }
    /// Parameter or field names for a cursor inside `f(`
    fn complete_params(&mut self, args: &[Arg], names: impl FnOnce(&Self) -> Vec<(String, String)>) {
        if self.ide.is_none() || !args.iter().any(|a| a.name.is_none() && matches!(&a.value.kind, ExprKind::Name(n) if n == CURSOR)) { return; }
        for (n, t) in names(self) {
            if n == "self" || args.iter().any(|a| a.name.as_ref() == Some(&n)) { continue; }
            self.ide.as_mut().unwrap().add(&format!("{n}:"), ide::Kind::Field, t, None, "");
        }
    }

    // ---------------------------------------------------------------- program

    fn struct_id(&self, n: &str) -> Option<usize> { self.struct_ids.get(&(self.module, n.to_string())).copied() }
    fn fn_id(&self, n: &str) -> Option<usize> { self.fn_ids.get(&(self.module, n.to_string())).copied() }
    fn const_id(&self, n: &str) -> Option<usize> { self.const_ids.get(&(self.module, n.to_string())).copied() }
    fn trait_id(&self, n: &str) -> Option<usize> { self.trait_ids.get(&(self.module, n.to_string())).copied() }

    /// Is `e` the name of an imported file?
    fn module_of(&self, e: &Expr) -> Option<usize> {
        match &e.kind {
            ExprKind::Name(n) if self.lookup(n).is_none() && self.const_id(n).is_none() => self.modules[self.module].imports.get(n).copied(),
            _ => None,
        }
    }
    /// `Type`, `Self` or `file.Type`
    fn type_of_path(&self, e: &Expr) -> Option<usize> {
        match &e.kind {
            ExprKind::Name(n) if n == "Self" => match self.tmap.get("Self") { Some(Ty::Struct(i)) => Some(*i), _ => None },
            ExprKind::Name(n) if self.lookup(n).is_none() => self.struct_id(n),
            ExprKind::Field(m, n) => self.struct_ids.get(&(self.module_of(m)?, n.clone())).copied(),
            _ => None,
        }
    }
    /// The parameters of the type to be found where it is used. For `Self` they are all known.
    fn open_params(&self, id: usize, path: &Expr) -> Vec<usize> {
        if matches!(&path.kind, ExprKind::Name(n) if n == "Self") || self.structs[id].template != id { return vec![]; }
        self.structs[id].args.iter().filter_map(|t| match t { Ty::Param(p) => Some(*p), _ => None }).collect()
    }
    /// Reports an error if a name in another file is not `pub`.
    fn check_pub(&mut self, module: usize, is_pub: bool, name: &str, decl: Span, at: Span) -> R<()> {
        if is_pub || module == self.module { return Ok(()); }
        // Goes in front of the keys inside `fn name`.
        let head = self.src.text[..decl.start as usize].trim_end();
        let pos = (head.len() - head.chars().rev().take_while(|c| c.is_alphanumeric()).map(|c| c.len_utf8()).sum::<usize>()) as u32;
        self.err(Diag::new("E0210", at, format!("'{name}' is private to its own file")).help(format!("to use it from outside, add 'pub' before its definition")).fix(Span { start: pos, end: pos }, "pub "))
    }
    fn check_type_pub(&mut self, id: usize, at: Span) -> R<()> {
        let (m, d) = (self.structs[id].module, self.structs[id].decl);
        self.check_pub(m, d.is_pub, &d.name, d.span, at)
    }

    /// Default values and constants cannot interrupt the flow around them.
    fn check_plain(&mut self, e: &Expr) {
        let mut bad = None;
        walk(e, &mut |e| match &e.kind {
            ExprKind::Try(_) => bad = Some(e.span),
            ExprKind::OrElse(_, r) if matches!(**r, OrRhs::Jump(_)) => bad = Some(e.span),
            _ => {}
        });
        if let Some(sp) = bad { self.errors.push(Diag::new("E0207", sp, "a constant or default value cannot pass on an error").help("give a fallback with 'or'")); }
    }

    /// Generates an expression only to check it. The same error is not reported twice.
    fn check_only(&mut self, f: impl FnOnce(&mut Self) -> R<Val>) {
        self.start_body(Ty::Void);
        self.ret = RetCtx::Fn(Ty::Void);
        self.scopes.push(Scope::default());
        let before = self.errors.len();
        let _ = f(self);
        let new = self.errors.split_off(before);
        for d in new { if !self.errors.iter().any(|o| o.span == d.span && o.message == d.message) { self.errors.push(d); } }
    }

    fn ctx(&mut self, module: usize, tmap: HashMap<String, Ty>) { self.module = module; self.tmap = tmap; }

    fn alloc(&mut self) -> usize { self.bodies.push(None); self.bodies.len() - 1 }

    fn program(&mut self) -> (usize, Vec<(String, usize)>) {
        let modules = self.modules;
        for (m, module) in modules.iter().enumerate() {
            self.module = m;
            for t in &module.prog.traits {
                if self.trait_id(&t.name).is_some() || module.imports.contains_key(&t.name) {
                    self.errors.push(Diag::new("E0206", t.span, format!("'{}' is already defined", t.name)));
                    continue;
                }
                self.trait_ids.insert((m, t.name.clone()), self.traits.len());
                self.traits.push((m, t));
                self.types.dyns.push(DynInfo { name: t.name.clone(), cases: vec![] });
            }
            for s in &module.prog.structs {
                if self.struct_id(&s.name).is_some() || self.trait_id(&s.name).is_some() || ["List", "Map", "Set", "int", "float", "bool", "byte", "str", "void", "Self"].contains(&&*s.name) || module.imports.contains_key(&s.name) {
                    self.errors.push(Diag::new("E0206", s.span, format!("'{}' is already defined", s.name)));
                    continue;
                }
                let id = self.structs.len();
                self.struct_ids.insert((m, s.name.clone()), id);
                self.new_struct(id, m, s, vec![]);
            }
        }
        // The types up to here are the original definitions, the rest are those filled with types such as int and str.
        let declared = self.structs.len();
        for i in 0..declared {
            let (m, d) = (self.structs[i].module, self.structs[i].decl);
            self.ctx(m, HashMap::new());
            let args = self.new_params(&d.generics);
            self.insts.insert((i, args.clone()), i);
            for (g, a) in d.generics.iter().zip(&args) { self.structs[i].tmap.insert(g.name.clone(), a.clone()); }
            self.types.structs[i].args = args.clone();
            self.structs[i].args = args;
            for b in &d.traits {
                match self.bound(b) {
                    Some(BoundKind::Trait(t)) => self.structs[i].traits.push(t),
                    Some(_) => self.errors.push(Diag::new("E0212", b.span, format!("'{}' is only for built-in types", b.name))),
                    None => {}
                }
            }
        }
        self.late_keys = Some(vec![]);
        for i in 0..declared { self.fill_struct(i); }
        for (t, span, module) in self.late_keys.take().unwrap() {
            self.ctx(module, HashMap::new());
            let _ = self.check_key(&t, span);
        }
        let mut known = vec![false; self.structs.len()];
        loop {
            let next: Vec<bool> = self.types.structs.iter().map(|s| {
                let all = |fs: &[(String, Ty)]| fs.iter().all(|(_, t)| self.can_exist(t, &known));
                match &s.cases { Some(cs) => cs.is_empty() || cs.iter().any(|c| all(&c.fields)), None => all(&s.fields) }
            }).collect();
            if next == known { break; }
            known = next;
        }
        for i in 0..self.structs.len() {
            if !known[i] {
                let s = self.structs[i].decl;
                if self.structs[i].template == i {
                    self.errors.push(Diag::new("E0202", s.span, format!("no '{}' can ever be made, because it needs another one first", s.name))
                        .help(if s.cases.is_some() { "add a case that does not need one".to_string() } else { format!("write the field as '{0}?' or 'List<{0}>'", s.name) }));
                }
                self.types.structs[i].fields.clear();
                for c in self.types.structs[i].cases.iter_mut().flatten() { c.fields.clear(); }
            }
        }
        let mut work: Vec<usize> = vec![];
        for (m, module) in modules.iter().enumerate() {
            for f in &module.prog.fns {
                self.ctx(m, HashMap::new());
                if self.fn_id(&f.name).is_some() || self.struct_id(&f.name).is_some() || !module.std && BUILTIN_FNS.contains(&&*f.name) || module.imports.contains_key(&f.name) {
                    self.errors.push(Diag::new("E0206", f.span, format!("'{}' is already defined", f.name)));
                    continue;
                }
                let id = self.add_fn(m, None, f, HashMap::new());
                self.fn_ids.insert((m, f.name.clone()), id);
                work.push(id);
            }
        }
        for (m, module) in modules.iter().enumerate() {
            self.ctx(m, HashMap::new());
            for f in &module.prog.externs {
                if self.fn_id(&f.name).is_some() || self.struct_id(&f.name).is_some() || self.c_ids.contains_key(&(m, f.name.clone())) || !module.std && BUILTIN_FNS.contains(&&*f.name) || module.imports.contains_key(&f.name) {
                    self.errors.push(Diag::new("E0206", f.span, format!("'{}' is already defined", f.name)));
                    continue;
                }
                let params = f.params.iter().map(|p| {
                    let (c, t) = self.c_type(p.ty.as_ref().unwrap(), false);
                    if p.mode == Mode::Mut && c == CTy::Str { self.errors.push(Diag::new("E0202", p.span, "a string passed to C cannot be changed, 'mut' is not allowed")); }
                    (c, t, p.mode == Mode::Mut)
                }).collect();
                let ret = f.ret.as_ref().map_or((CTy::Void, Ty::Void), |t| self.c_type(t, true));
                self.c_ids.insert((m, f.name.clone()), self.c_fns.len());
                self.c_fns.push(CFn { params, ret });
                self.externs.push((f.lib.clone(), f.name.clone()));
            }
        }
        for t in 0..self.traits.len() {
            let (m, d) = self.traits[t];
            let me = self.new_param("Self", vec![BoundKind::Trait(t)]);
            for (i, f) in d.methods.iter().enumerate() {
                let f = &f.decl;
                if d.methods[..i].iter().any(|o| o.decl.name == f.name) || f.name == "clone" {
                    self.errors.push(Diag::new("E0206", f.span, format!("'{}' is already defined", f.name)));
                    continue;
                }
                if f.params.first().is_none_or(|p| p.name != "self") {
                    self.errors.push(Diag::new("E0100", f.span, "the first parameter of a trait method must be 'self'"));
                    continue;
                }
                let id = self.add_fn(m, Some(me.clone()), f, HashMap::from([("Self".to_string(), me.clone())]));
                self.method_ids.insert((me.clone(), f.name.clone()), id);
                if d.methods[i].has_body { work.push(id); }
            }
        }
        for i in 0..declared {
            let s = self.structs[i].decl;
            let me = Ty::Struct(i);
            for f in &s.methods {
                let info = &self.types.structs[i];
                let taken = info.fields.iter().any(|(n, _)| *n == f.name) || info.cases.iter().flatten().any(|c| c.name == f.name);
                if self.method_ids.contains_key(&(me.clone(), f.name.clone())) || f.name == "clone" || taken {
                    self.errors.push(Diag::new("E0206", f.span, format!("'{}' is already defined", f.name)));
                    continue;
                }
                let id = self.find_method(&me, &f.name).unwrap();
                work.push(id);
            }
        }
        for i in 0..declared { self.check_traits(i); }
        for (m, module) in modules.iter().enumerate() {
            self.ctx(m, HashMap::new());
            for c in &module.prog.consts {
                if self.const_id(&c.name).is_some() || self.fn_id(&c.name).is_some() || self.struct_id(&c.name).is_some() {
                    self.errors.push(Diag::new("E0206", c.span, format!("'{}' is already defined", c.name)));
                    continue;
                }
                self.const_ids.insert((m, c.name.clone()), self.consts.len());
                self.consts.push((m, c));
                self.check_plain(&c.value);
            }
        }
        for s in &modules[0].prog.script {
            match &s.kind {
                StmtKind::Let { name, .. } => self.script_names.push(name.clone()),
                StmtKind::LetTuple { names, .. } => self.script_names.extend(names.iter().map(|n| n.name.clone())),
                _ => {}
            }
        }
        for id in &work { self.lower_fn(*id, false); }
        let mut tests = vec![];
        for (m, module) in modules.iter().enumerate() {
            self.ctx(m, HashMap::new());
            self.mode = CodeMode::Normal;
            for (i, t) in module.prog.tests.iter().enumerate() {
                if module.prog.tests[..i].iter().any(|o| o.name == t.name) {
                    self.errors.push(Diag::new("E0206", t.span, format!("there is already a test named \"{}\"", t.name)));
                }
                let id = self.script(&t.body);
                if m == 0 { tests.push((t.name.clone(), id)); }
            }
        }
        self.ctx(0, HashMap::new());
        self.in_script = true;
        let script = self.script(&modules[0].prog.script);
        self.in_script = false;
        // The habit of other languages: without a line that calls it, the program would do nothing and say nothing.
        let prog = &modules[0].prog;
        if let (true, true, Some(f)) = (prog.script.is_empty(), prog.tests.is_empty(), prog.fns.iter().find(|f| f.name == "main" && !f.is_pub)) {
            self.errors.push(Diag::new("E0218", f.span, "'main' is never called, so this program does nothing")
                .help("a program is the lines of its file, no function is needed around them; to keep this one, write main() on the last line"));
        }
        // Constants and default values are checked even if they are never used.
        for (m, c) in self.consts.clone() {
            self.ctx(m, HashMap::new());
            self.check_only(|l| l.name(&c.name, c.span, None));
        }
        for id in &work {
            let (m, f) = (self.fns[*id].module, self.fns[*id].decl);
            for (k, p) in f.params.iter().enumerate() {
                let Some(d) = &p.default else { continue };
                self.check_plain(d);
                let ty = self.sigs[*id].params[k].ty.clone();
                self.ctx(m, self.fns[*id].tmap.clone());
                self.mode = self.mode_of(*id);
                if ty != Ty::Bad { self.check_only(|l| l.expr_as(d, &ty)); }
            }
        }
        for i in 0..declared { if self.has_default(i) { self.defaults(i); } }
        // The versions of generic code that are really used. They passed the check above, so no
        // errors are expected here.
        let mut done = declared;
        while self.errors.is_empty() {
            if let Some(f) = self.queue.pop() {
                if let Some(Ty::Dyn(t)) = self.fns[f].owner { self.choosers.push((f, t, usize::MAX)); } else { self.lower_fn(f, true); }
                continue;
            }
            if done == self.structs.len() {
                // Code that is generated later can turn more types into the trait.
                let Some(c) = self.choosers.iter_mut().find(|c| c.2 != self.types.dyns[c.1].cases.len()) else { break };
                c.2 = self.types.dyns[c.1].cases.len();
                let (f, t, _) = *c;
                self.chooser(f, t);
                continue;
            }
            if self.has_default(done) && !self.has_param(&Ty::Struct(done)) { self.defaults(done); }
            done += 1;
        }
        (script, tests)
    }

    /// What a type in a C declaration is in C and in the language
    fn c_type(&mut self, t: &TypeExpr, ret: bool) -> (CTy, Ty) {
        if let (TypeKind::Opt(t), true) = (&t.kind, ret) {
            if matches!(&t.kind, TypeKind::Name(None, n, _) if n == "str") { return (CTy::OptStr, Ty::Opt(Box::new(Ty::Str))); }
        }
        if let TypeKind::Name(None, n, args) = &t.kind {
            if args.is_empty() {
                let int = |n| (CTy::Int(n), Ty::Int);
                return match n.as_str() {
                    "int" | "i64" => int(64), "i32" => int(32), "i16" => int(16), "i8" => int(8), "u32" => int(-32), "u16" => int(-16), "u8" => int(-8),
                    "float" => (CTy::F64, Ty::Float), "f32" => (CTy::F32, Ty::Float), "bool" => (CTy::Bool, Ty::Bool), "str" => (CTy::Str, Ty::Str), "Ptr" => (CTy::Ptr, Ty::Ptr),
                    _ => { self.errors.push(Diag::new("E0202", t.span, format!("'{n}' cannot be passed to C")).help("allowed types: int, i8, i16, i32, u8, u16, u32, float, f32, bool, str, Ptr")); (CTy::Void, Ty::Bad) }
                };
            }
        }
        self.errors.push(Diag::new("E0202", t.span, "this type cannot be passed to C").help("allowed types: int, i8, i16, i32, u8, u16, u32, float, f32, bool, str, Ptr"));
        (CTy::Void, Ty::Bad)
    }

    fn has_default(&self, id: usize) -> bool { self.types.structs[id].has_default.contains(&true) }

    // ---------------------------------------------------------------- generic types and traits

    fn new_param(&mut self, name: &str, bounds: Vec<BoundKind>) -> Ty {
        let copy = bounds.iter().any(|b| !matches!(b, BoundKind::Trait(_) | BoundKind::Reply));
        self.types.params.push(ParamInfo { name: name.to_string(), copy });
        self.bounds.push(bounds);
        Ty::Param(self.bounds.len() - 1)
    }
    fn new_params(&mut self, gs: &[Generic]) -> Vec<Ty> {
        let mut out = vec![];
        for (i, g) in gs.iter().enumerate() {
            if gs[..i].iter().any(|o| o.name == g.name) || self.struct_id(&g.name).is_some() || self.tmap.contains_key(&g.name) || ["int", "float", "bool", "byte", "str", "void", "List", "Map", "Set", "Self"].contains(&&*g.name) {
                self.errors.push(Diag::new("E0206", g.span, format!("'{}' is already the name of a type", g.name)));
            }
            let bounds = g.bounds.iter().filter_map(|b| self.bound(b)).collect();
            out.push(self.new_param(&g.name, bounds));
        }
        out
    }

    fn bound(&mut self, b: &Bound) -> Option<BoundKind> {
        let module = match &b.module {
            None => self.module,
            Some(m) => match self.modules[self.module].imports.get(m) {
                Some(i) => *i,
                None => { self.errors.push(Diag::new("E0200", b.span, format!("there is no imported file named '{m}'"))); return None; }
            },
        };
        if let Some(t) = self.trait_ids.get(&(module, b.name.clone())).copied() {
            let d = self.traits[t].1;
            return self.check_pub(module, d.is_pub, &d.name, d.span, b.span).ok().map(|_| BoundKind::Trait(t));
        }
        match (&b.module, b.name.as_str()) {
            (None, "Ord") => return Some(BoundKind::Ord),
            (None, "Num") => return Some(BoundKind::Num),
            (None, "Key") => return Some(BoundKind::Key),
            (None, "Reply") if self.modules[self.module].std => return Some(BoundKind::Reply),
            _ => {}
        }
        let d = Diag::new("E0200", b.span, format!("there is no trait named '{}'", b.name));
        let known = self.trait_ids.keys().filter(|k| k.0 == module).map(|k| k.1.clone()).chain(["Ord", "Num", "Key"].map(String::from)).collect::<Vec<_>>();
        let s = self.suggest(&b.name, known.into_iter());
        self.errors.push(match s { Some(s) => d.help(format!("did you mean: {s}")), None => d.help("built-in ones: Ord (can be sorted), Num (number), Key (can be in a Set or a Map key)") });
        None
    }

    /// Can this type be a Map key? If not, returns the type that is the problem. A decimal number
    /// cannot: two numbers that look the same can differ, and nan does not even equal itself. A list
    /// cannot either, so that code for any key can count on it being copied.
    fn key_problem(&self, t: &Ty, seen: &mut Vec<usize>) -> Option<Ty> {
        match t {
            Ty::Int | Ty::Str | Ty::Bool | Ty::Byte | Ty::Bad => None,
            Ty::Param(p) if self.bounds[*p].contains(&BoundKind::Key) => None,
            Ty::Tuple(ts) => ts.iter().find_map(|t| self.key_problem(t, seen)),
            Ty::Opt(t) => self.key_problem(t, seen),
            Ty::Struct(i) => {
                if seen.contains(i) { return None; }
                seen.push(*i);
                let s = &self.types.structs[*i];
                s.fields.iter().chain(s.cases.iter().flatten().flat_map(|c| &c.fields)).find_map(|(_, t)| self.key_problem(t, seen))
            }
            t => Some(t.seen().clone()),
        }
    }
    fn check_key(&mut self, t: &Ty, span: Span) -> R<()> {
        // While the types are being set up, their fields are not known yet.
        if let Some(late) = &mut self.late_keys { late.push((t.clone(), span, self.module)); return Ok(()); }
        let Some(p) = self.key_problem(t, &mut vec![]) else { return Ok(()) };
        let (s, p) = (self.show(t), if p == *t { None } else { Some(self.show(&p)) });
        let d = Diag::new("E0202", span, match p { Some(p) => format!("{s} cannot be a Map key or be in a Set, because it contains {p}"), None => format!("{s} cannot be a Map key or be in a Set") });
        self.err(if matches!(t, Ty::Param(_)) { d.help(format!("add a bound: <{s}: Key>")) } else { d.help("int, str, bool, byte, and the types made of them can") })
    }

    fn satisfies(&self, t: &Ty, b: BoundKind) -> bool {
        match (t, b) {
            (Ty::Bad, _) | (Ty::Int, BoundKind::Ord | BoundKind::Num) | (Ty::Float, BoundKind::Ord | BoundKind::Num) | (Ty::Byte, BoundKind::Ord) | (Ty::Str, BoundKind::Ord) => true,
            (t, BoundKind::Key) => self.key_problem(t, &mut vec![]).is_none(),
            (Ty::Param(p), _) => self.bounds[*p].iter().any(|have| *have == b || b == BoundKind::Ord && !matches!(have, BoundKind::Trait(_) | BoundKind::Reply)),
            (Ty::Str, BoundKind::Reply) => true,
            (Ty::Struct(i), BoundKind::Reply) => self.modules[self.structs[*i].module].std && self.structs[*i].decl.name == "Response",
            (Ty::Res(t, _), BoundKind::Reply) => !matches!(**t, Ty::Res(..)) && self.satisfies(t, b),
            (Ty::Struct(i), BoundKind::Trait(t)) => self.structs[*i].traits.contains(&t),
            (Ty::Dyn(i), BoundKind::Trait(t)) => *i == t,
            _ => false,
        }
    }
    fn is_num(&self, t: &Ty) -> bool { matches!(t, Ty::Int | Ty::Float) || matches!(t, Ty::Param(_)) && self.satisfies(t, BoundKind::Num) }

    /// Does `args` satisfy the limits in `bounds`?
    fn check_bounds(&mut self, params: &[usize], args: &[Ty], span: Span) -> R<()> {
        for (p, a) in params.iter().zip(args) {
            for b in self.bounds[*p].clone() {
                if self.satisfies(a, b) { continue; }
                if b == BoundKind::Reply {
                    let s = self.show(a);
                    return self.err(Diag::new("E0212", span, format!("{s} cannot be sent as a response to requests")).help("the function must return a string or http.Response, it may also fail (str!)"));
                }
                let (s, name) = (self.show(a), match b { BoundKind::Ord => "Ord".into(), BoundKind::Num => "Num".into(), BoundKind::Key | BoundKind::Reply => "Key".into(), BoundKind::Trait(t) => self.traits[t].1.name.clone() });
                let d = Diag::new("E0212", span, format!("{s} does not satisfy '{name}'"));
                return self.err(match (b, a) {
                    (BoundKind::Trait(_), Ty::Struct(i)) => d.help(format!("add it to the type definition: {}: {name}", self.structs[*i].decl.name)),
                    (_, Ty::Param(_)) => d.help(format!("add a bound: <{s}: {name}>")),
                    (BoundKind::Trait(_), _) => d.help("a trait can only be added to struct and enum types"),
                    (BoundKind::Ord, _) => d.help("types that can be sorted: int, float, str"),
                    (BoundKind::Num, _) => d.help("number types: int, float"),
                    _ => d.help("types that can be Map keys: int, str"),
                });
            }
        }
        Ok(())
    }

    fn has_param(&self, t: &Ty) -> bool {
        match t {
            Ty::Param(_) => true,
            Ty::List(t) | Ty::Opt(t) | Ty::Handle(_, t) => self.has_param(t),
            Ty::Map(a, b) | Ty::Res(a, b) => self.has_param(a) || self.has_param(b),
            Ty::Tuple(ts) => ts.iter().any(|t| self.has_param(t)),
            Ty::Fn(ps, r) => ps.iter().any(|t| self.has_param(t)) || self.has_param(r),
            Ty::Struct(i) => self.structs[*i].args.iter().any(|t| self.has_param(t)),
            _ => false,
        }
    }

    /// Is there a Task, Shared or Channel inside it?
    fn has_handle(&self, t: &Ty, seen: &mut Vec<usize>) -> bool {
        match t {
            // Any type can be in it.
            Ty::Handle(..) | Ty::Dyn(_) => true,
            Ty::List(t) | Ty::Opt(t) => self.has_handle(t, seen),
            Ty::Map(a, b) | Ty::Res(a, b) => self.has_handle(a, seen) || self.has_handle(b, seen),
            Ty::Tuple(ts) => ts.iter().any(|t| self.has_handle(t, seen)),
            Ty::Struct(i) if !seen.contains(i) => {
                seen.push(*i);
                let s = &self.types.structs[*i];
                s.fields.iter().chain(s.cases.iter().flatten().flat_map(|c| &c.fields)).any(|(_, t)| self.has_handle(t.seen(), seen))
            }
            _ => false,
        }
    }

    fn new_struct(&mut self, template: usize, module: usize, decl: &'a StructDecl, args: Vec<Ty>) -> usize {
        let id = self.structs.len();
        let mut tmap: HashMap<String, Ty> = decl.generics.iter().map(|g| g.name.clone()).zip(args.iter().cloned()).collect();
        tmap.insert("Self".into(), Ty::Struct(id));
        let has_default = decl.fields.iter().map(|f| f.default.is_some()).collect();
        let name = if self.modules[module].std && decl.name == "Value" { crate::runtime::VALUE.into() } else { decl.name.clone() };
        self.types.structs.push(StructInfo { name, args: args.clone(), fields: vec![], cases: decl.cases.as_ref().map(|_| vec![]), defaults: None, has_default });
        let traits = if id == template { vec![] } else { self.structs[template].traits.clone() };
        self.structs.push(StructEntry { module, decl, args, template, tmap, traits });
        id
    }

    fn fill_struct(&mut self, id: usize) {
        let e = &self.structs[id];
        let (module, decl, tmap) = (e.module, e.decl, e.tmap.clone());
        let before = self.errors.len();
        let (m, t) = (std::mem::replace(&mut self.module, module), std::mem::replace(&mut self.tmap, tmap));
        self.types.structs[id].fields = self.fields(&decl.fields);
        if let Some(cs) = &decl.cases {
            let mut out: Vec<CaseInfo> = vec![];
            for c in cs {
                if out.iter().any(|o| o.name == c.name) { self.errors.push(Diag::new("E0206", c.span, format!("case '{}' is written twice", c.name))); }
                out.push(CaseInfo { name: c.name.clone(), fields: self.fields(&c.fields) });
            }
            self.types.structs[id].cases = Some(out);
        }
        // A field that leads back to its own type is kept apart, otherwise the size would be infinite. In a circle
        // of several types, the one filled last breaks it.
        let mut info = std::mem::replace(&mut self.types.structs[id], StructInfo { name: String::new(), args: vec![], fields: vec![], cases: None, defaults: None, has_default: vec![] });
        for (_, t) in info.fields.iter_mut().chain(info.cases.iter_mut().flatten().flat_map(|c| &mut c.fields)) {
            if self.leads_to(t, id, &mut vec![]) { *t = Ty::Box(Box::new(t.clone())); }
        }
        self.types.structs[id] = info;
        self.ctx(m, t);
        // The errors were already reported in the original definition.
        if self.structs[id].template != id { self.errors.truncate(before); }
    }

    /// A generic type filled with the given types.
    fn instantiate(&mut self, template: usize, args: Vec<Ty>) -> Ty {
        if args.contains(&Ty::Bad) { return Ty::Bad; }
        if let Some(i) = self.insts.get(&(template, args.clone())) { return Ty::Struct(*i); }
        let (module, decl) = (self.structs[template].module, self.structs[template].decl);
        if self.too_many(&args, decl.span) { return Ty::Bad; }
        let id = self.new_struct(template, module, decl, args.clone());
        self.insts.insert((template, args), id);
        self.fill_struct(id);
        Ty::Struct(id)
    }

    /// How deeply a type is nested
    fn nest(&self, t: &Ty) -> usize {
        let all = |ts: &[Ty]| ts.iter().map(|t| self.nest(t)).max().unwrap_or(0);
        1 + match t {
            Ty::List(t) | Ty::Opt(t) | Ty::Handle(_, t) => self.nest(t),
            Ty::Map(a, b) | Ty::Res(a, b) => self.nest(a).max(self.nest(b)),
            Ty::Tuple(ts) => all(ts),
            Ty::Fn(ps, r) => all(ps).max(self.nest(r)),
            Ty::Struct(i) => all(&self.structs[*i].args),
            _ => 0,
        }
    }

    fn too_many(&mut self, args: &[Ty], span: Span) -> bool {
        if self.structs.len() + self.fns.len() < 20000 && args.iter().all(|t| self.nest(t) < 30) { return false; }
        if !self.overflow { self.errors.push(Diag::new("E0211", span, "this generic definition keeps using itself with new types and never ends")); }
        self.overflow = true;
        true
    }

    /// Is the type of this parameter written as a trait? The methods of a trait itself have one form for all types.
    fn trait_param(&mut self, owner: &Option<Ty>, f: &FnDecl, t: &TypeExpr) -> Option<usize> {
        let own = match owner {
            None => true,
            Some(Ty::Struct(i)) => !self.structs[*i].traits.iter().any(|t| self.traits[*t].1.methods.iter().any(|m| m.decl.name == f.name)),
            _ => false,
        };
        let (true, TypeKind::Name(None, n, ts)) = (own, &t.kind) else { return None };
        if !ts.is_empty() || self.tmap.contains_key(n) || self.struct_id(n).is_some() { return None; }
        let k = self.trait_id(n)?;
        let errors = self.errors.len();
        let ok = self.trait_type(k, t.span) != Ty::Bad;
        self.errors.truncate(errors);
        ok.then_some(k)
    }

    /// Adds the function to the table. `preset` holds the type parameters whose names are known from the start.
    fn add_fn(&mut self, module: usize, owner: Option<Ty>, decl: &'a FnDecl, preset: HashMap<String, Ty>) -> usize {
        let (m, t) = (std::mem::replace(&mut self.module, module), std::mem::replace(&mut self.tmap, preset));
        let mut open = vec![];
        for g in &decl.generics {
            // If given in advance, this is a filled version of a generic function.
            if self.tmap.contains_key(&g.name) && self.filling { continue; }
            let p = self.new_params(std::slice::from_ref(g)).pop().unwrap();
            let Ty::Param(k) = p else { unreachable!() };
            open.push(k);
            self.tmap.insert(g.name.clone(), p);
        }
        let mut params: Vec<SigParam> = vec![];
        for (i, p) in decl.params.iter().enumerate() {
            let ty = match (&p.ty, &owner) {
                (Some(t), _) => match self.trait_param(&owner, decl, t) {
                    Some(k) => {
                        // `s: Shape` takes any type with this trait, like `<T: Shape>(s: T)`.
                        let name = format!("{}({})", self.traits[k].1.name, p.name);
                        match self.tmap.get(&name) {
                            Some(t) => t.clone(),
                            None => {
                                let t = self.new_param(&name, vec![BoundKind::Trait(k)]);
                                if let Ty::Param(k) = t { open.push(k); }
                                self.tmap.insert(name, t.clone());
                                t
                            }
                        }
                    }
                    None => self.ty(t),
                },
                (None, Some(s)) if i == 0 => s.clone(),
                _ => { self.errors.push(Diag::new("E0100", p.span, "'self' can only be the first parameter of a function in a struct, enum or trait")); Ty::Bad }
            };
            if params.iter().any(|q| q.name == p.name) { self.errors.push(Diag::new("E0206", p.span, format!("parameter '{}' is written twice", p.name))); }
            if ty == Ty::Void { self.errors.push(Diag::new("E0202", p.span, "a parameter cannot have type 'void'")); }
            let lent = p.mode == Mode::Read && matches!(&p.ty, Some(TypeExpr { kind: TypeKind::Fn(..), .. }));
            params.push(SigParam { name: p.name.clone(), mode: p.mode, ty, default: p.default.clone(), lent });
        }
        let ret = decl.ret.as_ref().map_or(Ty::Void, |t| self.ty(t));
        let has_self = params.first().is_some_and(|p| p.name == "self");
        self.sigs.push(Sig { params, ret, has_self });
        let tmap = std::mem::replace(&mut self.tmap, t);
        self.module = m;
        let template = !open.is_empty() || tmap.values().any(|t| self.has_param(t));
        let body = self.alloc();
        self.fns.push(FnEntry { module, owner, decl, tmap, open, template, body, queued: false });
        self.fns.len() - 1
    }

    fn instantiate_fn(&mut self, id: usize, args: Vec<Ty>) -> usize {
        if let Some(i) = self.fn_insts.get(&(id, args.clone())) { return *i; }
        // If the limit is passed an error is reported, and the generic definition takes its place.
        if self.too_many(&args, self.fns[id].decl.span) { return id; }
        let e = &self.fns[id];
        let (module, owner, decl, mut tmap) = (e.module, e.owner.clone(), e.decl, e.tmap.clone());
        for (p, a) in e.open.iter().zip(&args) { tmap.insert(self.types.params[*p].name.clone(), a.clone()); }
        let before = self.errors.len();
        let old = std::mem::replace(&mut self.filling, true);
        let i = self.add_fn(module, owner, decl, tmap);
        self.filling = old;
        self.errors.truncate(before);
        self.fn_insts.insert((id, args), i);
        i
    }

    /// A method of the type: its own definition, a ready-made one from a trait, or a bound of the parameter.
    fn find_method(&mut self, t: &Ty, name: &str) -> Option<usize> {
        let key = (t.clone(), name.to_string());
        if let Some(i) = self.method_ids.get(&key) { return Some(*i); }
        let from = |l: &Self, ts: Vec<usize>, body: bool| ts.into_iter().find_map(|t| {
            let (m, d) = l.traits[t];
            d.methods.iter().find(|f| f.decl.name == name && (f.has_body || !body)).map(|f| (m, &f.decl))
        });
        let (module, decl, tmap) = match t {
            Ty::Struct(i) => {
                let s = &self.structs[*i];
                match s.decl.methods.iter().find(|f| f.name == name) {
                    Some(f) => (s.module, f, s.tmap.clone()),
                    None => { let (m, f) = from(self, s.traits.clone(), true)?; (m, f, HashMap::from([("Self".to_string(), t.clone())])) }
                }
            }
            Ty::Param(p) => {
                let ts = self.bounds[*p].iter().filter_map(|b| match b { BoundKind::Trait(t) => Some(*t), _ => None }).collect();
                let (m, f) = from(self, ts, false)?;
                (m, f, HashMap::from([("Self".to_string(), t.clone())]))
            }
            Ty::Dyn(k) => { let (m, f) = from(self, vec![*k], false)?; (m, f, HashMap::from([("Self".to_string(), t.clone())])) }
            _ => return None,
        };
        let before = self.errors.len();
        let id = self.add_fn(module, Some(t.clone()), decl, tmap);
        // The errors of a definition are reported once.
        if !matches!(t, Ty::Struct(i) if self.structs[*i].template == *i) { self.errors.truncate(before); }
        self.method_ids.insert(key, id);
        Some(id)
    }

    fn method_names(&self, t: &Ty) -> Vec<String> {
        let ts: Vec<usize> = match t {
            Ty::Struct(i) => self.structs[*i].traits.clone(),
            Ty::Dyn(t) => vec![*t],
            Ty::Param(p) => self.bounds[*p].iter().filter_map(|b| match b { BoundKind::Trait(t) => Some(*t), _ => None }).collect(),
            _ => vec![],
        };
        let own = match t { Ty::Struct(i) => self.structs[*i].decl.methods.iter().map(|f| f.name.clone()).collect(), _ => vec![] };
        ts.into_iter().flat_map(|t| self.traits[t].1.methods.iter().map(|f| f.decl.name.clone())).chain(own).collect()
    }

    /// Does the type have the methods required by the traits it lists?
    fn check_traits(&mut self, id: usize) {
        let me = Ty::Struct(id);
        let sname = self.structs[id].decl.name.clone();
        for (k, t) in self.structs[id].traits.clone().into_iter().enumerate() {
            let (module, d) = self.traits[t];
            let at = self.structs[id].decl.traits.get(k).map_or(self.structs[id].decl.span, |b| b.span);
            for f in &d.methods {
                let name = &f.decl.name;
                let Some(own) = self.structs[id].decl.methods.iter().find(|m| m.name == *name) else {
                    if !f.has_body {
                        let sp = f.decl.span.start as usize;
                        let text = self.src.text[sp..].lines().next().unwrap_or("").trim().to_string();
                        self.errors.push(Diag::new("E0212", at, format!("{sname} is missing method '{name}', which '{}' requires", d.name)).help(format!("add this inside the type: fn {text}")));
                    }
                    continue;
                };
                let Some(mine) = self.method_ids.get(&(me.clone(), name.clone())).copied() else { continue };
                // The signature in the trait is compared with `Self` replaced by this type.
                let mut map = HashMap::from([("Self".to_string(), me.clone())]);
                let gs = &f.decl.generics;
                let same_open = gs.len() == self.fns[mine].open.len();
                for (g, p) in gs.iter().zip(self.fns[mine].open.clone()) { map.insert(g.name.clone(), Ty::Param(p)); }
                let before = self.errors.len();
                let old = std::mem::replace(&mut self.filling, true);
                let want = self.add_fn(module, Some(me.clone()), &f.decl, map);
                let bounds_ok = same_open && {
                    let m = std::mem::replace(&mut self.module, module);
                    let ok = gs.iter().zip(self.fns[mine].open.clone()).all(|(g, p)| { let b: Vec<_> = g.bounds.iter().filter_map(|b| self.bound(b)).collect(); self.bounds[p] == b });
                    self.module = m;
                    ok
                };
                self.filling = old;
                self.errors.truncate(before);
                let sig = |i: usize| (self.sigs[i].params.iter().map(|p| (p.mode, p.ty.clone())).collect::<Vec<_>>(), self.sigs[i].ret.clone());
                if !bounds_ok || sig(want) != sig(mine) {
                    let ps = self.sigs[want].params.iter().map(|p| {
                        let m = match p.mode { Mode::Read => "", Mode::Mut => "mut ", Mode::Take => "take " };
                        if p.name == "self" { format!("{m}self") } else { format!("{m}{}: {}", p.name, self.show(&p.ty)) }
                    }).collect::<Vec<_>>().join(", ");
                    let r = match &self.sigs[want].ret { Ty::Void => String::new(), t => format!(" -> {}", self.show(t)) };
                    self.errors.push(Diag::new("E0212", own.span, format!("method '{name}' does not match its definition in '{}'", d.name)).help(format!("expected: fn {name}({ps}){r}")));
                }
            }
        }
    }

    /// Finds the open parameters in a pattern by looking at the given type.
    fn unify(&self, pat: &Ty, got: &Ty, open: &[usize], map: &mut HashMap<usize, Ty>) {
        match (pat, got) {
            (Ty::Param(p), _) if open.contains(p) => if !matches!(got, Ty::Bad | Ty::Void) { map.entry(*p).or_insert_with(|| got.clone()); },
            (Ty::List(a), Ty::List(b)) | (Ty::Opt(a), Ty::Opt(b)) => self.unify(a, b, open, map),
            (Ty::Handle(j, a), Ty::Handle(k, b)) if j == k => self.unify(a, b, open, map),
            (Ty::Opt(a), _) => self.unify(a, got, open, map),
            // A Set is not a Map for the caller.
            (Ty::Map(..), Ty::Map(..)) if pat.is_set() != got.is_set() => {}
            (Ty::Map(a, b), Ty::Map(c, d)) | (Ty::Res(a, b), Ty::Res(c, d)) => { self.unify(a, c, open, map); self.unify(b, d, open, map); }
            (Ty::Tuple(a), Ty::Tuple(b)) if a.len() == b.len() => for (a, b) in a.iter().zip(b) { self.unify(a, b, open, map); },
            (Ty::Fn(a, r), Ty::Fn(b, q)) if a.len() == b.len() => { for (a, b) in a.iter().zip(b) { self.unify(a, b, open, map); } self.unify(r, q, open, map); }
            (Ty::Struct(a), Ty::Struct(b)) if self.structs[*a].template == self.structs[*b].template => {
                for (a, b) in self.structs[*a].args.iter().zip(&self.structs[*b].args) { self.unify(a, b, open, map); }
            }
            _ => {}
        }
    }

    /// Fills in the known parameters. `None` if an unknown one remains.
    fn subst(&mut self, t: &Ty, open: &[usize], map: &HashMap<usize, Ty>) -> Option<Ty> {
        if open.is_empty() { return Some(t.clone()); }
        Some(match t {
            Ty::Param(p) if open.contains(p) => map.get(p)?.clone(),
            Ty::List(t) => Ty::List(Box::new(self.subst(t, open, map)?)),
            Ty::Opt(t) => Ty::Opt(Box::new(self.subst(t, open, map)?)),
            Ty::Handle(k, t) => Ty::Handle(*k, Box::new(self.subst(t, open, map)?)),
            Ty::Map(a, b) => Ty::Map(Box::new(self.subst(a, open, map)?), Box::new(self.subst(b, open, map)?)),
            Ty::Res(a, b) => Ty::Res(Box::new(self.subst(a, open, map)?), Box::new(self.subst(b, open, map)?)),
            Ty::Tuple(ts) => { let mut out = vec![]; for t in ts { out.push(self.subst(t, open, map)?); } Ty::Tuple(out) }
            Ty::Fn(ps, r) => { let mut out = vec![]; for t in ps { out.push(self.subst(t, open, map)?); } Ty::Fn(out, Box::new(self.subst(r, open, map)?)) }
            Ty::Struct(i) if !self.structs[*i].args.is_empty() => {
                let (template, args) = (self.structs[*i].template, self.structs[*i].args.clone());
                let mut out = vec![];
                for t in &args { out.push(self.subst(t, open, map)?); }
                self.instantiate(template, out)
            }
            t => t.clone(),
        })
    }

    /// The types found, in order. An error if one could not be found.
    fn solve(&mut self, open: &[usize], map: &HashMap<usize, Ty>, hint: &HashMap<usize, Ty>, span: Span) -> R<Vec<Ty>> {
        let mut out = vec![];
        for p in open {
            match map.get(p).or(hint.get(p)) {
                Some(t) => out.push(t.clone()),
                None => {
                    let n = self.types.params[*p].name.clone();
                    return self.err(Diag::new("E0202", span, format!("the type of '{n}' cannot be determined here")).help("write the type of the result, for example: let x: Type<int> = ..."));
                }
            }
        }
        self.check_bounds(open, &out, span)?;
        Ok(out)
    }

    /// A value given to a parameter or a field. Type parameters are found here.
    fn arg_value(&mut self, e: &Expr, pat: &Ty, open: &[usize], map: &mut HashMap<usize, Ty>, hint: &HashMap<usize, Ty>) -> R<Val> {
        if let Some(t) = self.subst(pat, open, map) { return self.expr_as(e, &t); }
        let v = match (pat, &e.kind) {
            (Ty::Fn(ps, r), ExprKind::Lambda(l)) => {
                let (ps, r) = self.lambda_types(ps, r, open, map, hint, e.span)?;
                self.closure(l, ps, r, Cap::Keep, e.span)?.0
            }
            _ => {
                let mut all = hint.clone();
                all.extend(map.iter().map(|(k, v)| (*k, v.clone())));
                let want = self.subst(pat, open, &all);
                self.expr(e, want.as_ref())?
            }
        };
        self.bind_params(v, pat, open, map, e.span)
    }

    fn lambda_types(&mut self, ps: &[Ty], r: &Ty, open: &[usize], map: &HashMap<usize, Ty>, hint: &HashMap<usize, Ty>, span: Span) -> R<(Vec<Ty>, Option<Ty>)> {
        let mut out = vec![];
        for p in ps {
            let t = match self.subst(p, open, map) { Some(t) => Some(t), None => self.subst(p, open, hint) };
            match t {
                Some(t) => out.push(t),
                None => return self.err(Diag::new("E0202", span, "the parameter type of this lambda cannot be determined here").help("name it with its type first: let f: fn(int) -> int = x => ...")),
            }
        }
        Ok((out, self.subst(r, open, map)))
    }

    fn bind_params(&mut self, v: Val, pat: &Ty, open: &[usize], map: &mut HashMap<usize, Ty>, span: Span) -> R<Val> {
        if v.ty == Ty::Bad { return Err(Reported); }
        if v.ty == Ty::Void { return self.err(Diag::new("E0202", span, "this operation does not produce a value")); }
        let vt = v.ty.clone();
        self.unify(pat, &vt, open, map);
        match self.subst(pat, open, map) {
            Some(t) => self.coerce(v, &t, span),
            None => { let (p, g) = (self.show(pat), self.show(&vt)); self.err(Diag::new("E0202", span, format!("expected a value of the form {p}, found {g}"))) }
        }
    }

    /// This body is needed by running code.
    fn use_fn(&mut self, id: usize) -> usize {
        let f = &mut self.fns[id];
        if !f.template && !f.queued { f.queued = true; self.queue.push(id); }
        f.body
    }
    fn mode_of(&self, id: usize) -> CodeMode { if self.fns[id].template { CodeMode::Template } else { CodeMode::Normal } }

    fn lower_fn(&mut self, id: usize, instance: bool) {
        // Code written directly may have been generated before.
        if self.bodies[self.fns[id].body].is_some() { return; }
        let f = &mut self.fns[id];
        f.queued = true;
        let (module, tmap, decl, body, owner) = (f.module, f.tmap.clone(), f.decl, f.body, f.owner.clone());
        self.ctx(module, tmap);
        self.mode = if instance { CodeMode::Instance } else { self.mode_of(id) };
        let before = self.errors.len();
        let name = match &owner { Some(s) => format!("{}.{}", self.show(s), decl.name), None => decl.name.clone() };
        let b = self.function(id, name, decl);
        if self.mode != CodeMode::Template { self.bodies[body] = Some(b); }
        if instance {
            let with: Vec<String> = decl.generics.iter().filter_map(|g| self.fns[id].tmap.get(&g.name).map(|t| format!("{} = {}", g.name, self.show(t)))).chain(owner.iter().map(|t| format!("Self = {}", self.show(t)))).collect();
            for d in &mut self.errors[before..] { d.message.push_str(&format!(" (when used with {})", with.join(", "))); }
        }
        self.mode = CodeMode::Normal;
    }

    fn fields(&mut self, fs: &[Param]) -> Vec<(String, Ty)> {
        let mut out: Vec<(String, Ty)> = vec![];
        for f in fs {
            if out.iter().any(|(n, _)| *n == f.name) {
                self.errors.push(Diag::new("E0206", f.span, format!("field '{}' is written twice", f.name)));
            }
            let t = self.ty(f.ty.as_ref().unwrap());
            if t == Ty::Void { self.errors.push(Diag::new("E0202", f.span, "a field cannot have type 'void'")); }
            out.push((f.name.clone(), t));
        }
        out
    }

    /// A body that fills the fields with defaults and leaves the others zero. Its form is `T!`,
    /// so the result always comes back through an address, and the json reader relies on that.
    fn defaults(&mut self, id: usize) {
        let (m, s) = (self.structs[id].module, self.structs[id].decl);
        self.ctx(m, self.structs[id].tmap.clone());
        self.mode = if self.has_param(&Ty::Struct(id)) { CodeMode::Template } else if self.structs[id].template == id { CodeMode::Normal } else { CodeMode::Instance };
        let ret = Ty::Res(Box::new(Ty::Struct(id)), Box::new(Ty::Str));
        self.start_body(ret);
        self.ret = RetCtx::Fn(Ty::Void);
        self.scopes.push(Scope::default());
        let fields = self.types.structs[id].fields.clone();
        let mut ops = vec![Operand::Int(1)];
        for (f, (_, ty)) in s.fields.iter().zip(&fields) {
            ops.push(match &f.default {
                None => Operand::Zero(ty.clone()),
                Some(d) => {
                    if self.mode != CodeMode::Instance { self.check_plain(d); }
                    match self.expr_as(d, ty.seen()).and_then(|v| self.own(v, d.span)) { Ok(op) => self.kept(op, ty), Err(_) => Operand::Zero(ty.clone()) }
                }
            });
        }
        ops.push(Operand::Zero(Ty::Str));
        self.set_local(self.ret_local, Rv::Pack(ops));
        self.emit_drops(0);
        self.term(Term::Return);
        let b = self.finish_body(format!("{}.default", s.name), s.span, vec![]);
        if self.mode != CodeMode::Template {
            let i = self.alloc();
            self.bodies[i] = Some(b);
            self.types.structs[id].defaults = Some(i);
        }
        self.mode = CodeMode::Normal;
    }

    /// Does a value of type `t` hold a `target` directly, without a list or the like between them?
    fn leads_to(&self, t: &Ty, target: usize, seen: &mut Vec<usize>) -> bool {
        match t {
            Ty::Struct(i) if *i == target => true,
            Ty::Struct(i) if !seen.contains(i) => {
                seen.push(*i);
                let s = &self.types.structs[*i];
                s.fields.iter().chain(s.cases.iter().flatten().flat_map(|c| &c.fields)).any(|(_, t)| self.leads_to(t, target, seen))
            }
            Ty::Opt(t) => self.leads_to(t, target, seen),
            Ty::Res(a, b) => self.leads_to(a, target, seen) || self.leads_to(b, target, seen),
            Ty::Tuple(ts) => ts.iter().any(|t| self.leads_to(t, target, seen)),
            _ => false,
        }
    }

    /// Can a value of this type ever be made, without having one already? `known`: the structs that can
    fn can_exist(&self, t: &Ty, known: &[bool]) -> bool {
        match t.seen() {
            Ty::Struct(i) => known[*i],
            Ty::Tuple(ts) => ts.iter().all(|t| self.can_exist(t, known)),
            Ty::Res(a, b) => self.can_exist(a, known) || self.can_exist(b, known),
            _ => true,
        }
    }

    fn ty(&mut self, t: &TypeExpr) -> Ty {
        let bad = |l: &mut Self, d: Diag| { l.errors.push(d); Ty::Bad };
        match &t.kind {
            TypeKind::Opt(t) => match self.ty(t) {
                Ty::Bad => Ty::Bad,
                Ty::Void => bad(self, Diag::new("E0202", t.span, "'void' cannot be an optional type")),
                t => Ty::Opt(Box::new(t)),
            },
            TypeKind::Res(v, e) => {
                let v = self.ty(v);
                let err = match e { Some(e) => self.ty(e), None => Ty::Str };
                if v == Ty::Bad || err == Ty::Bad { return Ty::Bad; }
                if err == Ty::Void { return bad(self, Diag::new("E0202", t.span, "the error type cannot be 'void'")); }
                Ty::Res(Box::new(v), Box::new(err))
            }
            TypeKind::Tuple(ts) => {
                let ts: Vec<Ty> = ts.iter().map(|t| self.ty(t)).collect();
                if ts.contains(&Ty::Bad) { return Ty::Bad; }
                if ts.contains(&Ty::Void) { return bad(self, Diag::new("E0202", t.span, "a tuple cannot contain 'void'")); }
                Ty::Tuple(ts)
            }
            TypeKind::Fn(ps, r) => {
                let ps: Vec<Ty> = ps.iter().map(|t| self.ty(t)).collect();
                let r = r.as_ref().map_or(Ty::Void, |t| self.ty(t));
                if ps.contains(&Ty::Bad) || r == Ty::Bad { return Ty::Bad; }
                if ps.contains(&Ty::Void) { return bad(self, Diag::new("E0202", t.span, "a parameter cannot have type 'void'")); }
                Ty::Fn(ps, Box::new(r))
            }
            TypeKind::Name(module, n, args) => {
                let targs: Vec<Ty> = args.iter().map(|a| self.ty(a)).collect();
                if self.at_cursor(n) { self.complete_types(module.as_deref()); return Ty::Bad; }
                if targs.contains(&Ty::Bad) { return Ty::Bad; }
                let id = match module {
                    Some(m) => {
                        let Some(k) = self.modules[self.module].imports.get(m).copied() else {
                            return bad(self, Diag::new("E0200", t.span, format!("there is no imported file named '{m}'")).help(format!("add 'import {m}' at the top of the file")));
                        };
                        if let (Some(i), true) = (self.trait_ids.get(&(k, n.clone())).copied(), targs.is_empty()) {
                            let d = self.traits[i].1;
                            if self.check_pub(k, d.is_pub, &d.name, d.span, t.span).is_err() { return Ty::Bad; }
                            return self.trait_type(i, t.span);
                        }
                        let Some(id) = self.struct_ids.get(&(k, n.clone())).copied() else {
                            return bad(self, Diag::new("E0200", t.span, format!("file '{m}' has no type named '{n}'")));
                        };
                        if self.check_type_pub(id, t.span).is_err() { return Ty::Bad; }
                        id
                    }
                    None => {
                        let simple = match n.as_str() {
                            "int" => Some(Ty::Int), "float" => Some(Ty::Float), "bool" => Some(Ty::Bool), "byte" => Some(Ty::Byte), "str" => Some(Ty::Str), "void" => Some(Ty::Void),
                            _ => self.tmap.get(n).cloned(),
                        };
                        if let Some(s) = simple {
                            if !args.is_empty() { return bad(self, Diag::new("E0202", t.span, format!("'{n}' takes no type parameters"))); }
                            return s;
                        }
                        match (n.as_str(), targs.as_slice()) {
                            ("List", [Ty::Void]) => return bad(self, Diag::new("E0202", t.span, "the item type of a list cannot be 'void'")),
                            ("List", [e]) => return Ty::List(Box::new(e.clone())),
                            ("Map", [k, v]) => {
                                if *v == Ty::Void { return bad(self, Diag::new("E0202", t.span, "the value of a Map cannot be void").help(format!("to keep only the keys: Set<{}>", self.show(k)))); }
                                if self.check_key(k, t.span).is_err() { return Ty::Bad; }
                                return Ty::Map(Box::new(k.clone()), Box::new(v.clone()));
                            }
                            ("Set", [k]) => {
                                if self.check_key(k, t.span).is_err() { return Ty::Bad; }
                                return Ty::set(k.clone());
                            }
                            _ => {}
                        }
                        if self.struct_id(n).is_none() {
                            let kind = match n.as_str() { "Task" => Some(Hk::Task), "Shared" => Some(Hk::Shared), "Channel" => Some(Hk::Channel), _ => None };
                            match (kind, targs.as_slice()) {
                                (Some(Hk::Shared | Hk::Channel), [Ty::Void]) => return bad(self, Diag::new("E0202", t.span, format!("'void' cannot be used with '{n}'"))),
                                (Some(k), [t]) => return Ty::Handle(k, Box::new(t.clone())),
                                (None, []) if n == "Ptr" => return Ty::Ptr,
                                (None, []) if n == "Native" && self.modules[self.module].std => return Ty::Handle(Hk::Native, Box::new(Ty::Void)),
                                _ => {}
                            }
                        }
                        if let (None, Some(i), true) = (self.struct_id(n), self.trait_id(n), targs.is_empty()) { return self.trait_type(i, t.span); }
                        match self.struct_id(n) { Some(i) => i, None => { let d = self.unknown_type(n, t); return bad(self, d) } }
                    }
                };
                self.note(t.span, n, |l| l.type_text(id), Some(self.structs[id].decl.span));
                let gs = &self.structs[id].decl.generics;
                if targs.len() != gs.len() {
                    let d = Diag::new("E0202", t.span, if gs.is_empty() { format!("'{n}' takes no type parameters") } else { format!("'{n}' needs {} type(s)", gs.len()) });
                    let d = if gs.is_empty() { d } else { d.help(format!("for example: {n}<{}>", vec!["int"; gs.len()].join(", "))) };
                    return bad(self, d);
                }
                if gs.is_empty() { return Ty::Struct(id); }
                if targs.contains(&Ty::Void) { return bad(self, Diag::new("E0202", t.span, "a type parameter cannot be 'void'")); }
                let ps: Vec<usize> = self.structs[id].args.iter().map(|t| match t { Ty::Param(p) => *p, _ => unreachable!() }).collect();
                if self.check_bounds(&ps, &targs, t.span).is_err() { return Ty::Bad; }
                self.instantiate(id, targs)
            }
        }
    }

    /// A trait as a type. Its methods are called without knowing the type of the value.
    fn trait_type(&mut self, id: usize, span: Span) -> Ty {
        fn names_self(t: &TypeExpr) -> bool {
            match &t.kind {
                TypeKind::Name(m, n, ts) => m.is_none() && n == "Self" || ts.iter().any(names_self),
                TypeKind::Opt(t) => names_self(t),
                TypeKind::Res(t, e) => names_self(t) || e.as_ref().is_some_and(|e| names_self(e)),
                TypeKind::Tuple(ts) => ts.iter().any(names_self),
                TypeKind::Fn(ts, r) => ts.iter().any(names_self) || r.as_ref().is_some_and(|r| names_self(r)),
            }
        }
        let d = self.traits[id].1;
        self.note(span, &d.name, |_| format!("trait {}", d.name), Some(d.span));
        for f in d.methods.iter().map(|f| &f.decl) {
            let why = if f.params.first().is_none_or(|p| p.name != "self") { "is not called on a value" }
                else if !f.generics.is_empty() { "has type parameters" }
                else if f.params.iter().filter_map(|p| p.ty.as_ref()).chain(&f.ret).any(names_self) { "uses 'Self'" }
                else { continue };
            self.errors.push(Diag::new("E0202", span, format!("'{}' cannot be used as a type, because its method '{}' {why}", d.name, f.name)).help(format!("make it a bound of a type parameter: fn f<T: {}>(x: T)", d.name)));
            return Ty::Bad;
        }
        Ty::Dyn(id)
    }

    fn complete_types(&mut self, module: Option<&str>) {
        let mut out = self.ide.take().unwrap_or_default();
        match module {
            Some(m) => if let Some(k) = self.modules[self.module].imports.get(m) { self.complete_globals(*k, true, &mut out); },
            None => {
                self.complete_globals(self.module, true, &mut out);
                for t in self.tmap.keys() { out.add(t, ide::Kind::Type, "a type parameter".into(), None, ""); }
                for t in ["int", "float", "bool", "byte", "str", "void", "List", "Map", "Set", "Shared", "Task", "Channel", "Ptr"] { out.add(t, ide::Kind::Type, "built-in type".into(), None, ""); }
                for m in self.modules[self.module].imports.keys() { out.add(m, ide::Kind::Module, "file".into(), None, ""); }
            }
        }
        self.ide = Some(out);
    }

    fn unknown_type(&self, n: &str, t: &TypeExpr) -> Diag {
        match n {
            "Set" => Diag::new("E0202", t.span, "Set needs the type of its items").help("for example: Set<int>"),
            "Map" => Diag::new("E0202", t.span, "Map needs a key type and a value type").help("for example: Map<str, int>"),
            "List" => Diag::new("E0202", t.span, "the item type of the list is missing").help("for example: List<int>"),
            "string" | "String" => Diag::new("E0200", t.span, format!("there is no type called '{n}'")).help("the string type is written 'str'").fix(t.span, "str"),
            "Shared" | "Task" | "Channel" => Diag::new("E0202", t.span, format!("the type inside '{n}' is missing")).help(format!("for example: {n}<int>")),
            "Ptr" => Diag::new("E0202", t.span, "'Ptr' takes no type parameters"),
            "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "f32" =>
                Diag::new("E0202", t.span, format!("'{n}' is only used in C declarations")).help(format!("write '{}' here", if n == "f32" { "float" } else { "int" })),
            "Weak" | "u64" =>
                Diag::new("E0101", t.span, format!("type '{n}' is not available in this version yet")),
            _ if ["Ord", "Num", "Key"].contains(&n) => Diag::new("E0202", t.span, format!("'{n}' is a trait and cannot be used as a type on its own")).help(format!("make it a bound of a type parameter: fn f<T: {n}>(x: T)")),
            _ => {
                let opts = ["int", "float", "bool", "byte", "str", "List", "Map", "Set"].iter().map(|s| s.to_string()).chain(self.own_names(&self.struct_ids)).chain(self.tmap.keys().cloned()).collect();
                self.with_suggestion(Diag::new("E0200", t.span, format!("there is no type named '{n}'")), t.span, n, opts)
            }
        }
    }

    fn own_names(&self, ids: &HashMap<(usize, String), usize>) -> Vec<String> {
        ids.keys().filter(|k| k.0 == self.module).map(|k| k.1.clone()).collect()
    }

    /// Replaces the body being generated with the one from `f`. The body of a short function is
    /// generated while the code around it is half done.
    fn swap_frame(&mut self, f: &mut Frame) { std::mem::swap(&mut self.fr, f); }

    fn start_body(&mut self, ret: Ty) {
        self.fr = Frame { blocks: vec![Block { sts: vec![], term: Term::None }], ..Frame::default() };
        self.ret_local = self.raw(ret);
    }

    fn finish_body(&mut self, name: String, span: Span, params: Vec<(Local, Mode)>) -> Body {
        let b = Body { name, span, params, ret: self.ret_local, locals: std::mem::take(&mut self.locals), blocks: std::mem::take(&mut self.blocks) };
        // Move errors are shown only if there are no others. Generic code is checked itself,
        // its filled versions are not checked again.
        if self.errors.is_empty() && self.mode != CodeMode::Instance {
            for d in crate::moves::check(&self.types, &b) {
                if !self.move_errors.iter().any(|o| o.span == d.span && o.message == d.message) { self.move_errors.push(d); }
            }
        }
        b
    }

    /// When a body reaches its end without giving a value: success for `void!`, `false` if a value is needed.
    fn end_without_value(&mut self, ret: &Ty) -> bool {
        match ret {
            Ty::Void | Ty::Bad => true,
            Ty::Res(t, e) if **t == Ty::Void => {
                self.set(whole(self.ret_local, ret.clone()), Rv::Pack(vec![Operand::Int(1), Operand::Zero((**e).clone())]));
                true
            }
            _ => false,
        }
    }

    fn function(&mut self, id: usize, name: String, f: &'a FnDecl) -> Body {
        let ret = self.sigs[id].ret.clone();
        let errors_before = self.errors.len();
        self.start_body(ret.clone());
        self.ret = RetCtx::Fn(ret.clone());
        self.span = f.span;
        self.scopes.push(Scope::default());
        let mut params = vec![];
        for (i, p) in f.params.iter().enumerate() {
            let ty = self.sigs[id].params[i].ty.clone();
            let l = self.raw(ty.clone());
            self.locals[l].name = Some(p.name.clone());
            params.push((l, p.mode));
            if p.mode == Mode::Take { self.scopes[0].drops.push(l); }
            if self.sigs[id].params[i].lent { self.lent.push((l, 0)); }
            let b = Binding {
                place: whole(l, ty), is_mut: p.mode == Mode::Mut, movable: p.mode == Mode::Take, root: l,
                kind: if p.name == "self" { BindKind::SelfParam } else { BindKind::Param }, decl: p.span,
            };
            self.scopes[0].names.insert(p.name.clone(), b);
        }
        self.open_group(&f.body);
        match &f.body {
            FnBody::Block(b) => self.stmts(b),
            FnBody::Short(s) => self.short_fn_body(s, &ret, f),
        }
        // If the body has an error, saying "does not return a value" would be misleading.
        if !self.dead && self.errors.len() == errors_before && !self.end_without_value(&ret) {
            let d = Diag::new("E0204", f.span, format!("'{}' must always return {}, but it can reach the end without a value", f.name, self.show(&ret)));
            self.errors.push(d.help("add 'return ...' at the end of the function"));
        }
        self.emit_drops(0);
        self.term(Term::Return);
        self.finish_body(name, f.span, params)
    }

    /// The body of a method called through a trait: looks at the type of the value and calls its own method.
    fn chooser(&mut self, id: usize, t: usize) {
        let f = self.fns[id].decl;
        let (ret, sig) = (self.sigs[id].ret.clone(), self.sigs[id].params.clone());
        self.ctx(self.fns[id].module, self.fns[id].tmap.clone());
        self.mode = CodeMode::Instance;
        self.start_body(ret.clone());
        self.ret = RetCtx::Fn(ret.clone());
        self.span = f.span;
        self.scopes.push(Scope::default());
        let mut params = vec![];
        for p in &sig {
            let l = self.raw(p.ty.clone());
            self.locals[l].name = Some(p.name.clone());
            params.push((l, p.mode));
            if p.mode == Mode::Take { self.scopes[0].drops.push(l); }
            if p.lent { self.lent.push((l, 0)); }
            self.scopes[0].names.insert(p.name.clone(), Binding { place: whole(l, p.ty.clone()), is_mut: p.mode == Mode::Mut, movable: p.mode == Mode::Take, root: l, kind: BindKind::Param, decl: f.span });
        }
        let me = params[0].0;
        let a = self.raw_addr();
        self.set(whole(a, Ty::Int), Rv::BoxAt(Operand::Copy(whole(me, Ty::Dyn(t)))));
        let number = Operand::Copy(Place { local: a, deref: true, off: 0, ty: Ty::Int });
        let args: Vec<Arg> = sig[1..].iter().map(|p| Arg { name: None, is_mut: p.mode == Mode::Mut, value: Expr { kind: ExprKind::Name(p.name.clone()), span: f.span } }).collect();
        for (k, ty) in self.types.dyns[t].cases.clone().into_iter().enumerate() {
            let (yes, next) = (self.block(), self.block());
            let c = self.emit(Ty::Bool, Rv::Bin(Op::Eq, number.clone(), Operand::Int(k as i64 + 1)));
            self.end(Term::If(c.op, yes, next));
            self.switch(yes);
            self.scopes.push(Scope::default());
            self.bind("$self", Binding { place: Place { local: a, deref: true, off: 1, ty: ty.clone() }, is_mut: sig[0].mode == Mode::Mut, movable: sig[0].mode == Mode::Take, root: me, kind: BindKind::SelfParam, decl: f.span });
            let _ = self.user_method(&ty, &Expr { kind: ExprKind::Name("$self".into()), span: f.span }, &f.name, &args, None, f.span).and_then(|v| {
                if ret == Ty::Void { self.emit_drops(0); self.term(Term::Return); return Ok(()); }
                let op = self.own(v, f.span)?;
                self.return_op(Rv::Use(op));
                Ok(())
            });
            self.scopes.truncate(1);
            self.dead = false;
            self.switch(next);
        }
        self.end(Term::Unreachable);
        let b = self.finish_body(format!("{}.{}", self.types.dyns[t].name, f.name), f.span, params);
        let at = self.fns[id].body;
        self.bodies[at] = Some(b);
        self.mode = CodeMode::Normal;
    }

    fn short_fn_body(&mut self, s: &Stmt, ret: &Ty, f: &FnDecl) {
        self.scopes.push(Scope::default());
        let _ = (|| -> R<()> {
            match &s.kind {
                StmtKind::Expr(e) if *ret != Ty::Void => {
                    self.return_value(Some(e), s.span)
                }
                StmtKind::Expr(e) => {
                    if let ExprKind::Match(t, arms) = &e.kind { return self.match_expr(t, arms, None, true, e.span).map(|_| ()); }
                    let v = self.expr(e, None)?;
                    if v.ty != Ty::Void && v.ty != Ty::Bad {
                        let d = Diag::new("E0204", f.span, format!("'{}' produces a value but has no return type", f.name));
                        let h = format!("add '-> {}' after the parameters", self.show(&v.ty));
                        return self.err(d.help(h));
                    }
                    Ok(())
                }
                _ => {
                    if *ret != Ty::Void && *ret != Ty::Bad {
                        return self.err(Diag::new("E0204", s.span, format!("it must return {}, but an assignment does not produce a value", self.show(ret))));
                    }
                    self.stmt_inner(s)
                }
            }
        })();
        self.pop_scope();
    }

    fn open_group(&mut self, b: &FnBody) { if match b { FnBody::Block(b) => spawns(b), FnBody::Short(s) => spawns(std::slice::from_ref(s)) } { self.new_group(); } }
    /// Registered in the outermost scope, so it is cleaned up on every exit of the body.
    fn new_group(&mut self) {
        let l = self.raw(Ty::List(Box::new(Ty::Handle(Hk::Task, Box::new(Ty::Void)))));
        self.scopes[0].drops.push(l);
        self.group = Some(l);
    }

    fn script(&mut self, stmts: &[Stmt]) -> usize {
        self.start_body(Ty::Void);
        self.ret = RetCtx::Script;
        self.scopes.push(Scope::default());
        if spawns(stmts) { self.new_group(); }
        self.stmts(stmts);
        self.emit_drops(0);
        self.term(Term::Return);
        let b = self.finish_body("program".into(), Span::default(), vec![]);
        let i = self.alloc();
        self.bodies[i] = Some(b);
        i
    }

    // ---------------------------------------------------------------- generation helpers

    fn raw(&mut self, ty: Ty) -> Local {
        let at = self.cur;
        self.locals.push(LocalDecl { ty, name: None, addr: false });
        self.born.push(at);
        self.locals.len() - 1
    }
    fn raw_addr(&mut self) -> Local {
        let l = self.raw(Ty::Int);
        self.locals[l].addr = true;
        l
    }
    /// A temporary place that is cleaned up at the end of the scope.
    fn temp(&mut self, ty: Ty) -> Local {
        let l = self.raw(ty);
        self.scopes.last_mut().unwrap().drops.push(l);
        l
    }
    fn block(&mut self) -> BlockId {
        self.blocks.push(Block { sts: vec![], term: Term::None });
        self.blocks.len() - 1
    }
    fn push(&mut self, s: St) { let (sp, at) = (self.span, self.cur); self.blocks[at].sts.push((s, sp)); }
    fn set(&mut self, p: Place, rv: Rv) { self.push(St::Set(p, rv)); }
    fn set_local(&mut self, l: Local, rv: Rv) { let t = self.locals[l].ty.clone(); self.set(whole(l, t), rv); }
    /// Ends the block. An empty one is opened for the code that follows.
    fn term(&mut self, t: Term) {
        self.end(t);
        self.cur = self.block();
    }
    fn end(&mut self, t: Term) { let at = self.cur; self.blocks[at].term = t; }
    fn goto(&mut self, b: BlockId) { self.end(Term::Goto(b)); }
    fn switch(&mut self, b: BlockId) { self.cur = b; }
    fn has_heap(&self, t: &Ty) -> bool { !self.types.heap(t).is_empty() }

    fn emit(&mut self, ty: Ty, rv: Rv) -> Val {
        let heap = self.has_heap(&ty);
        let l = if heap { self.temp(ty.clone()) } else { self.raw(ty.clone()) };
        self.set(whole(l, ty.clone()), rv);
        Val { op: Operand::Copy(whole(l, ty.clone())), ty, own: if heap { Own::Temp } else { Own::Const } }
    }
    fn rt(&mut self, ty: Ty, name: &'static str, args: Vec<RtArg>) -> Val { self.emit(ty, Rv::Rt(name, args)) }
    fn line(&self, s: Span) -> RtArg { RtArg::Val(Operand::Int(self.src.place(s))) }

    /// Writes cleanup code down to level `depth`, without closing the scopes.
    fn emit_drops(&mut self, depth: usize) {
        for i in (depth..self.scopes.len()).rev() {
            for l in self.scopes[i].drops.clone().into_iter().rev() {
                let t = self.locals[l].ty.clone();
                self.push(St::Drop(whole(l, t)));
            }
        }
    }
    fn pop_scope(&mut self) {
        self.emit_drops(self.scopes.len() - 1);
        self.scopes.pop();
    }

    /// Keeps the value in a place, making a temporary one for constants.
    fn place_of(&mut self, v: &Val) -> Place {
        match &v.op {
            Operand::Copy(p) => p.clone(),
            op => {
                let l = self.raw(v.ty.clone());
                self.set_local(l, Rv::Use(op.clone()));
                whole(l, v.ty.clone())
            }
        }
    }

    fn sub(&mut self, v: &Val, off: usize, ty: Ty) -> Val {
        let mut p = self.place_of(v);
        p.off += off;
        p.ty = ty.clone();
        let own = if v.own == Own::Temp { Own::Temp } else { Own::Borrow };
        if let Ty::Box(t) = ty {
            let from = if p.deref { self.inside.get(&p.local).cloned() } else { Some(p.clone()) };
            let a = self.raw_addr();
            self.set(whole(a, Ty::Int), Rv::BoxAt(Operand::Copy(p)));
            if let Some(from) = from { self.inside.insert(a, from); }
            return Val { op: Operand::Copy(Place { local: a, deref: true, off: 0, ty: (*t).clone() }), ty: *t, own };
        }
        Val { op: Operand::Copy(p), ty, own }
    }

    /// Takes ownership of the value. The result must be used right away.
    fn own(&mut self, v: Val, span: Span) -> R<Operand> {
        if v.ty == Ty::Bad { return Err(Reported); }
        if !self.has_heap(&v.ty) || v.own == Own::Const { return Ok(v.op); }
        let saved = std::mem::replace(&mut self.span, span);
        let r = self.own_inner(v, span);
        self.span = saved;
        r
    }
    fn own_inner(&mut self, v: Val, span: Span) -> R<Operand> {
        let Operand::Copy(p) = &v.op else { return Ok(v.op) };
        let p = p.clone();
        if matches!(v.ty, Ty::Fn(..)) && self.is_lent(&p) { return self.keeps_lent(span); }
        match v.own {
            Own::Temp => {
                // If it is created and moved in the same block, no cleanup is needed at the end of the scope.
                if !p.deref && p.off == 0 && p.ty == self.locals[p.local].ty && self.born[p.local] == self.cur {
                    for s in &mut self.scopes { s.drops.retain(|l| *l != p.local); }
                }
                Ok(Operand::Move(p))
            }
            _ if self.types.copyable(&v.ty) => {
                let l = self.raw(v.ty.clone());
                self.set_local(l, Rv::Clone(v.op));
                Ok(Operand::Move(whole(l, v.ty)))
            }
            Own::Var(l) => {
                if self.locked(l, &p) {
                    let n = self.locals[l].name.clone().unwrap_or_default();
                    return self.err(Diag::new("E0303", span, format!("'{n}' cannot be moved to another owner while a part of it is in use"))
                        .help(format!("pass a copy: {n}.clone()")));
                }
                let t = self.raw(v.ty.clone());
                let from = if p.deref { self.inside.get(&p.local).cloned() } else { None };
                self.set_local(t, Rv::Use(Operand::Move(p)));
                if let Some(from) = from { self.push(St::Gone(from)); }
                Ok(Operand::Move(whole(t, v.ty)))
            }
            _ => {
                let t = self.show(&v.ty);
                if self.looked.contains_key(&span) {
                    return self.err(Diag::new("E0302", span, format!("this {t} stays where it is and cannot be taken out without copying it"))
                        .help("if you need a copy, add .clone() before 'or': items.first().clone() or ..."));
                }
                self.err(Diag::new("E0302", span, format!("this {t} belongs to another owner and cannot be moved out of here"))
                    .help("if you need a copy, add .clone() at the end").fix(Span { start: span.end, end: span.end }, ".clone()"))
            }
        }
    }

    fn is_lent(&self, p: &Place) -> bool { self.lent.contains(&(p.local, p.off)) }
    fn keeps_lent<T>(&mut self, span: Span) -> R<T> {
        self.err(Diag::new("E0302", span, "this function is only borrowed for the call and cannot be stored").help("to store it, make the parameter 'take'"))
    }

    /// A variable being looped over cannot be moved. If a `match` is looking into it, the whole
    /// cannot be moved, but a part taken out of it can, and the variable can no longer be used.
    fn locked(&self, l: Local, p: &Place) -> bool {
        let part = p.deref || p.ty != self.locals[l].ty;
        self.frozen.iter().any(|f| f.0 == l && (f.1 || !part))
    }

    /// Reads the value now, so later changes do not affect it.
    fn snapshot(&mut self, v: Val, span: Span) -> R<Val> {
        if v.own == Own::Temp || !matches!(v.op, Operand::Copy(_)) { return Ok(v); }
        let ty = v.ty.clone();
        let op = self.own(v, span)?;
        Ok(self.emit(ty, Rv::Use(op)))
    }

    // ---------------------------------------------------------------- names

    fn lookup(&self, name: &str) -> Option<&Binding> { self.scopes.iter().rev().find_map(|s| s.names.get(name)) }

    fn bind(&mut self, name: &str, b: Binding) {
        // The definition of a captured name is outside, and it was recorded there.
        if b.kind != BindKind::Captured && b.place.ty != Ty::Bad {
            let t = b.place.ty.clone();
            let m = if b.is_mut { "mut " } else { "" };
            self.note(b.decl, name, |l| format!("{m}{name}: {}", l.show(&t)), Some(b.decl));
        }
        self.scopes.last_mut().unwrap().names.insert(name.to_string(), b);
    }

    /// Binds a value to a name without copying it.
    fn bind_val(&mut self, name: &str, span: Span, v: Val, root: Option<Local>, kind: BindKind) {
        let p = self.place_of(&v);
        let full = !p.deref && p.off == 0 && self.locals[p.local].ty == p.ty;
        let movable = v.own == Own::Temp && full;
        if movable { self.locals[p.local].name = Some(name.to_string()); }
        let root = root.unwrap_or(p.local);
        self.bind(name, Binding { place: p, is_mut: false, movable, root, kind, decl: span });
    }

    /// Computes the value and binds it to a name that cannot be written in source code.
    fn hide(&mut self, e: &Expr) -> R<Expr> {
        let v = self.expr(e, None)?;
        if v.ty == Ty::Bad { return Err(Reported); }
        if v.ty == Ty::Void { return self.err(Diag::new("E0202", e.span, "this operation does not produce a value")); }
        let root = self.root_of(e);
        Ok(self.hide_val(v, root, e.span))
    }
    fn hide_val(&mut self, v: Val, root: Option<Local>, span: Span) -> Expr {
        self.hidden += 1;
        let name = format!("${}", self.hidden);
        self.bind_val(&name, span, v, root, BindKind::Lambda);
        Expr { kind: ExprKind::Name(name), span }
    }

    /// A variable and the variables it is part of, from the inside out
    fn chain(&self, root: Local) -> Vec<Local> {
        let mut out = vec![root];
        while let Some((o, _)) = self.owners.get(out.last().unwrap()) { out.push(*o); }
        out
    }
    /// Was the variable, or the owner looped over with `for mut`, frozen later?
    fn is_frozen(&self, root: Local) -> bool {
        let (mut at, mut from) = (root, 0);
        loop {
            if self.frozen[from..].iter().any(|f| f.0 == at) { return true; }
            match self.owners.get(&at) { Some((o, n)) => { at = *o; from = *n; } None => return false }
        }
    }
    /// Does `e` read the variable named `n`, or the same memory?
    fn alias(&self, e: &Expr, n: &str) -> bool {
        let Some(own) = self.lookup(n).map(|b| self.chain(b.root)) else { return false };
        let mut hit = false;
        walk(e, &mut |e| if let ExprKind::Name(x) = &e.kind {
            hit |= x == n || self.lookup(x).is_some_and(|b| self.chain(b.root).iter().any(|r| own.contains(r)));
        });
        hit
    }
    /// If a captured variable changes, it must be written back after the call.
    fn mark(&mut self, p: &Place) {
        if self.env == Some(p.local) && !self.written.contains(&p.off) { self.written.push(p.off); }
    }

    fn unknown_name<T>(&mut self, name: &str, span: Span) -> R<T> {
        if self.at_cursor(name) { self.complete_names(); return Err(Reported); }
        if !self.in_script && self.module == 0 && self.script_names.iter().any(|n| n == name) {
            return self.err(Diag::new("E0200", span, format!("'{name}' is a variable of the main file and is not visible inside functions"))
                .help("pass it to the function as a parameter; if it never changes, make it 'const'"));
        }
        if self.tmap.contains_key(name) { return self.err(Diag::new("E0200", span, format!("'{name}' is a type, not a value"))); }
        if self.trait_id(name).is_some() { return self.err(Diag::new("E0200", span, format!("'{name}' is a trait, not a value"))); }
        let mut opts: Vec<String> = self.scopes.iter().flat_map(|s| s.names.keys().cloned()).filter(|n| !n.starts_with('$')).collect();
        for ids in [&self.fn_ids, &self.const_ids, &self.struct_ids] { opts.extend(self.own_names(ids)); }
        opts.extend(self.modules[self.module].imports.keys().cloned());
        opts.extend(BUILTIN_FNS.iter().chain(MODULES).map(|s| s.to_string()));
        opts.sort();
        let d = Diag::new("E0200", span, format!("'{name}' is not defined"));
        let d = self.with_suggestion(d, span, name, opts);
        self.err(d)
    }

    /// A function expression that should not be computed again for each element is computed before the loop.
    fn ready_fn(&mut self, e: &Expr) -> R<Expr> {
        if matches!(e.kind, ExprKind::Lambda(_) | ExprKind::Name(_) | ExprKind::Field(..)) { return Ok(e.clone()); }
        self.hide(e)
    }
    fn param_count(&mut self, f: &Expr) -> Option<usize> {
        if let ExprKind::Name(n) = &f.kind {
            if let (true, Some(i)) = (self.lookup(n).is_none(), self.fn_id(n)) { return Some(self.sigs[i].params.len()); }
        }
        match self.static_ty(f)? { Ty::Fn(ps, _) => Some(ps.len()), _ => None }
    }

    fn root_of(&self, e: &Expr) -> Option<Local> {
        match &e.kind {
            ExprKind::Name(n) => self.lookup(n).map(|b| b.root),
            ExprKind::Field(a, _) | ExprKind::Index(a, _) | ExprKind::Try(a) => self.root_of(a),
            _ => self.looked.get(&e.span).copied().flatten(),
        }
    }

    /// Computes a value that is only looked at.
    fn looking(&mut self, e: &Expr, want: Option<&Ty>) -> R<Val> {
        let old = self.look.replace(e.span);
        self.looked.remove(&e.span);
        let r = self.expr(e, want);
        self.look = old;
        r
    }
    /// The result of `find`, `first`, `last` or `get` when the item is not copied: a `T?` that holds its address.
    /// `has` tells if there is one, `at` computes the address.
    fn found(&mut self, has: Operand, t: Ty, root: Option<Local>, span: Span, at: impl FnOnce(&mut Self) -> Local) -> Val {
        let ty = Ty::Opt(Box::new(Ty::Box(Box::new(t))));
        let r = self.raw(ty.clone());
        self.set_local(r, Rv::Use(Operand::ZeroOf(r)));
        let (yes, end) = (self.block(), self.block());
        self.end(Term::If(has, yes, end));
        self.switch(yes);
        let a = at(self);
        self.set_local(r, Rv::Pack(vec![Operand::Int(1), Operand::Copy(whole(a, Ty::Int))]));
        self.goto(end);
        self.switch(end);
        self.looked.insert(span, root);
        Val { op: Operand::Copy(whole(r, ty.clone())), ty, own: Own::Borrow }
    }
    /// Does going over `e` give the items themselves, not values made from them?
    fn gives_items(e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Call(c, _) => match &c.kind {
                ExprKind::Field(o, m) if m == "filter" => Self::gives_items(o),
                ExprKind::Field(_, m) => !LAZY.contains(&&**m),
                _ => true,
            },
            _ => true,
        }
    }
    fn stays<T>(&mut self, t: &Ty, span: Span) -> R<T> {
        let s = self.show(t);
        self.err(Diag::new("E0302", span, format!("this {s} stays where it is and cannot be taken out without copying it"))
            .help("to look at it: if let x = ... { }, to copy it: add .clone() at the end").fix(Span { start: span.end, end: span.end }, ".clone()"))
    }

    /// Tries to find the type without generating code (simple expressions only).
    fn static_ty(&mut self, e: &Expr) -> Option<Ty> {
        // The result of a generic call is known only by looking at the given values.
        let ret = |l: &Self, i: usize| if l.fns[i].open.is_empty() { Some(l.sigs[i].ret.clone()) } else { None };
        match &e.kind {
            ExprKind::Name(n) => self.lookup(n).map(|b| b.place.ty.clone()),
            ExprKind::Field(a, f) => match self.static_ty(a)? {
                Ty::Struct(i) => self.types.structs[i].fields.iter().find(|(n, _)| n == f).map(|(_, t)| t.seen().clone()),
                Ty::Tuple(ts) => ts.get(f.parse::<usize>().ok()?).cloned(),
                _ => None,
            },
            ExprKind::Index(a, i) if is_range(i) => self.static_ty(a).filter(|t| matches!(t, Ty::List(_))),
            ExprKind::Index(a, _) => match self.static_ty(a)? { Ty::List(t) => Some(*t), Ty::Map(_, t) if *t != Ty::Void => Some(*t), _ => None },
            ExprKind::Try(a) => match self.static_ty(a)? { Ty::Opt(t) | Ty::Res(t, _) => Some(*t), _ => None },
            ExprKind::Call(c, _) => match &c.kind {
                ExprKind::Name(n) => {
                    if let Some(b) = self.lookup(n) { return match &b.place.ty { Ty::Fn(_, r) => Some((**r).clone()), _ => None }; }
                    if let Some(i) = self.fn_id(n) { return ret(self, i); }
                    let i = self.type_of_path(c)?;
                    self.open_params(i, c).is_empty().then_some(Ty::Struct(i))
                }
                ExprKind::Field(o, m) => {
                    if let Some(k) = self.module_of(o) {
                        let key = (k, m.clone());
                        if let Some(i) = self.fn_ids.get(&key) { return ret(self, *i); }
                        let i = *self.struct_ids.get(&key)?;
                        return self.open_params(i, c).is_empty().then_some(Ty::Struct(i));
                    }
                    if let Some(s) = self.type_of_path(o) {
                        if !self.open_params(s, o).is_empty() { return None; }
                        if self.case_index(s, m).is_some() { return Some(Ty::Struct(s)); }
                        let i = self.find_method(&Ty::Struct(s), m)?;
                        return ret(self, i);
                    }
                    let t = self.static_ty(o)?;
                    if m == "clone" { return Some(t); }
                    match &t {
                        Ty::Struct(_) | Ty::Param(_) | Ty::Dyn(_) => { let i = self.find_method(&t, m)?; ret(self, i) }
                        _ => None,
                    }
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn case_index(&self, s: usize, name: &str) -> Option<usize> {
        self.types.structs[s].cases.as_ref()?.iter().position(|c| c.name == name)
    }

    /// All method definitions with this name. When the type is not known, the worst case is assumed.
    fn method_decls<'s>(&'s self, m: &'s str) -> impl Iterator<Item = &'a FnDecl> + 's {
        let traits = self.traits.iter().flat_map(|t| &t.1.methods).map(|f| &f.decl);
        self.structs.iter().filter(|s| s.args.is_empty() || self.insts.get(&(s.template, s.args.clone())) == Some(&s.template))
            .flat_map(|s| &s.decl.methods).chain(traits).filter(move |f| f.name == m)
    }

    /// Which names may change or be moved when this expression runs?
    fn mutated(&self, e: &Expr) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        let mut add = |e: &Expr| if let Some(n) = root_name(e) { out.push(n.to_string()) };
        fn inner(s: &Stmt, add: &mut dyn FnMut(&Expr)) {
            match &s.kind {
                StmtKind::Assign { target, .. } => add(target),
                StmtKind::If(c, a, b) => { opened(c, add); for s in a.iter().chain(b) { inner(s, add) } }
                StmtKind::While(c, b) => { opened(c, add); for s in b { inner(s, add) } }
                StmtKind::Unsafe(b) => for s in b { inner(s, add) },
                StmtKind::For { iter, is_mut, body, .. } => { if *is_mut { add(iter) } for s in body { inner(s, add) } }
                // The named value may have been moved out of its owner.
                StmtKind::Let { value, .. } | StmtKind::LetTuple { value, .. } | StmtKind::Return(Some(value)) => add(value),
                _ => {}
            }
        }
        let assigns = |body: &FnBody, add: &mut dyn FnMut(&Expr)| {
            match body { FnBody::Block(b) => for s in b { inner(s, add) }, FnBody::Short(s) => inner(s, add) }
        };
        // A variable that is the value of a block is moved out of its place.
        let value = |e: &Expr| match &e.kind {
            ExprKind::Name(n) if self.lookup(n).is_some_and(|b| b.movable && !self.types.copyable(&b.place.ty)) => Some(n.clone()),
            _ => None,
        };
        let gives = |s: &Stmt| if let StmtKind::Expr(e) = &s.kind { value(e) } else { None };
        // Short functions that do not outlive the call do not move what they capture.
        let mut lent: Vec<*const Lambda> = vec![];
        let mut kept: Vec<String> = vec![];
        walk(e, &mut |e| match &e.kind {
            ExprKind::Call(c, args) => {
                for a in args { if a.is_mut { add(&a.value) } }
                let mut lend = |a: &Arg, yes: bool| if let (ExprKind::Lambda(l), true) = (&a.value.kind, yes) { lent.push(&**l) };
                match &c.kind {
                    ExprKind::Name(n) => if self.lookup(n).is_some() {} else if let Some(i) = self.fn_id(n) {
                        let ps = &self.sigs[i].params;
                        if ps.iter().any(|p| p.mode == Mode::Take) { for a in args { add(&a.value) } }
                        for (k, a) in args.iter().enumerate() {
                            let p = match &a.name { Some(n) => ps.iter().find(|p| p.name == *n), None => ps.get(k) };
                            lend(a, p.is_some_and(|p| p.lent));
                        }
                    } else if self.type_of_path(c).is_some() { for a in args { add(&a.value) } },
                    ExprKind::Field(o, m) => {
                        let user = self.method_decls(m).any(|f| f.params.iter().any(|p| p.mode != Mode::Read));
                        // A function of another file, or building a type, can take over the values.
                        let owns = self.module_of(o).is_some() || self.type_of_path(o).is_some();
                        if user || owns || LIST_MUT.contains(&&**m) || m == "add" { add(o); for a in args { add(&a.value) } }
                        for (k, a) in args.iter().enumerate() {
                            let safe = self.method_decls(m).all(|f| {
                                let p = match &a.name { Some(n) => f.params.iter().find(|p| p.name == *n), None => f.params.get(k + 1) };
                                p.is_some_and(|p| p.mode == Mode::Read && matches!(p.ty, Some(TypeExpr { kind: TypeKind::Fn(..), .. })))
                            });
                            lend(a, safe && !owns);
                        }
                    }
                    _ => {}
                }
            }
            ExprKind::Lambda(l) => {
                assigns(&l.body, &mut add);
                if !lent.contains(&(&**l as *const Lambda)) {
                    kept.extend(free_names(l).into_iter().map(|n| n.0).filter(|n| self.lookup(n).is_some_and(|b| b.movable && !self.types.copyable(&b.place.ty))));
                }
            }
            // A task owns what it uses.
            ExprKind::Spawn(e) => kept.extend(names_in(e).into_iter().map(|n| n.0).filter(|n| self.lookup(n).is_some_and(|b| b.movable && !self.types.copyable(&b.place.ty)))),
            ExprKind::Match(_, arms) => for a in arms {
                assigns(&a.body, &mut add);
                kept.extend(match &a.body { FnBody::Block(b) => b.last().and_then(gives), FnBody::Short(s) => gives(s) });
            },
            ExprKind::If(_, a, b) => kept.extend(value(a).into_iter().chain(value(b))),
            ExprKind::Block(b) => {
                for s in b { inner(s, &mut add) }
                kept.extend(b.last().and_then(gives));
            }
            ExprKind::OrElse(_, r) => if let OrRhs::Expr(e) = &**r { add(e) },
            ExprKind::Map(v) => for (k, e) in v { add(k); add(e) },
            ExprKind::List(v) | ExprKind::Tuple(v) => for e in v { add(e) },
            _ => {}
        });
        out.extend(kept);
        out
    }

    /// `later` runs after `e` is evaluated. If they conflict, set the value aside now.
    fn protect(&mut self, e: &Expr, v: Val, later: &[&Expr]) -> R<Val> {
        if v.own == Own::Temp || !matches!(v.op, Operand::Copy(_)) { return Ok(v); }
        let mut names = vec![];
        for l in later { names.extend(self.mutated(l)); }
        let Some(n) = names.into_iter().find(|n| self.alias(e, n)) else { return Ok(v) };
        if !self.types.copyable(&v.ty) {
            return self.conflict(e.span, &n);
        }
        self.snapshot(v, e.span)
    }
    fn conflict<T>(&mut self, span: Span, name: &str) -> R<T> {
        let d = Diag::new("E0303", span, if name.starts_with('$') { "this value is read and changed at the same time".into() } else { format!("'{name}' is read and changed at the same time") });
        self.err(d.help("do one of them on its own line with 'let' first"))
    }

    // ---------------------------------------------------------------- writable places

    fn place_mut(&mut self, e: &Expr) -> R<Place> {
        match &e.kind {
            ExprKind::Name(n) => {
                let Some(b) = self.lookup(n).cloned() else {
                    if self.const_id(n).is_some() { return self.err(Diag::new("E0201", e.span, format!("'{n}' is a constant and cannot be changed"))); }
                    return self.unknown_name(n, e.span);
                };
                self.note_use(n, e.span, &b);
                if !b.is_mut {
                    let d = Diag::new("E0201", e.span, format!("'{n}' cannot be changed"));
                    let d = match b.kind {
                        BindKind::Let => d.help("add 'mut' where it is defined").fix(b.decl, format!("mut {n}")),
                        BindKind::Param => d.help("make the parameter 'mut', the caller's value will change too").fix(Span { start: b.decl.start, end: b.decl.start }, "mut "),
                        BindKind::SelfParam => d.help("make the first parameter of the method 'mut self'").fix(b.decl, "mut self"),
                        BindKind::Loop => d.help(format!("write the loop as 'for mut {n} in ...'")).fix(b.decl, format!("mut {n}")),
                        BindKind::With => d.help(format!("add 'mut': .with(mut {n} => ...)")).fix(b.decl, format!("mut {n}")),
                        BindKind::Match => d.help("in 'if let' and 'while let' write 'let mut'; elsewhere use a new variable"),
                        BindKind::Lambda => d.help("use a new variable"),
                        BindKind::Captured => d.help("a stored function carries a copy of the outer value; if it needs to change it, write a named function with a 'mut' parameter"),
                    };
                    return self.err(d);
                }
                if self.is_frozen(b.root) {
                    return self.err(Diag::new("E0303", e.span, format!("'{n}' cannot be changed while it is being looped over or read"))
                        .help("collect the changes in a separate list or make them after the loop"));
                }
                self.mark(&b.place);
                Ok(b.place)
            }
            ExprKind::Field(a, f) => {
                let p = self.place_mut(a)?;
                self.touch(a);
                let (off, ty) = self.field(&p.ty, f, e.span)?;
                let p = Place { off: p.off + off, ty, ..p };
                let Ty::Box(t) = p.ty.clone() else { return Ok(p) };
                self.set(p.clone(), Rv::Rt("rt_box_open", vec![RtArg::Val(Operand::Copy(p.clone())), RtArg::Desc((*t).clone())]));
                let a = self.raw_addr();
                self.set(whole(a, Ty::Int), Rv::BoxAt(Operand::Copy(p)));
                Ok(Place { local: a, deref: true, off: 0, ty: *t })
            }
            ExprKind::Index(_, i) if is_range(i) => self.err(Diag::new("E0201", e.span, "a part of a list is a copy and cannot be changed").help("give it a name with 'let mut' first, or change the items one by one")),
            ExprKind::Index(a, i) => {
                let p = self.place_mut(a)?;
                self.touch(a);
                if p.ty.is_set() { return self.set_index(e.span); }
                if let Ty::Map(k, v) = p.ty.clone() {
                    if let Some(n) = self.mutated(i).into_iter().find(|n| self.alias(a, n)) { return self.conflict(i.span, &n); }
                    let key = self.expr_as(i, &k)?;
                    let mt = p.ty.clone();
                    return Ok(self.map_at(Operand::Copy(p), key.op, mt, *v, e.span));
                }
                let Ty::List(t) = p.ty.clone() else { let s = self.show(&p.ty); return self.err(Diag::new("E0202", a.span, format!("{s} does not support assignment with '[ ]'"))) };
                if let Some(n) = self.mutated(i).into_iter().find(|n| self.alias(a, n)) { return self.conflict(i.span, &n); }
                let idx = self.expr_as(i, &Ty::Int)?;
                Ok(self.elem(Operand::Copy(p), idx.op, *t, e.span))
            }
            _ => self.err(Diag::new("E0201", e.span, "this is not a place that can be changed").help("give the value a name with 'let mut' first")),
        }
    }
    fn touch(&mut self, e: &Expr) {
        if let ExprKind::Name(n) = &e.kind {
            if let Some(b) = self.lookup(n) {
                let p = b.place.clone();
                if !p.deref && self.locals[p.local].name.is_some() && !self.types.copyable(&self.locals[p.local].ty) {
                    let saved = std::mem::replace(&mut self.span, e.span);
                    self.push(St::Touch(p, n.clone()));
                    self.span = saved;
                }
            }
        }
    }
    fn elem(&mut self, list: Operand, index: Operand, ty: Ty, span: Span) -> Place {
        let a = self.raw_addr();
        let saved = std::mem::replace(&mut self.span, span);
        self.set(whole(a, Ty::Int), Rv::Elem { list, index, ty: ty.clone() });
        self.span = saved;
        Place { local: a, deref: true, off: 0, ty }
    }

    /// The address of a value in a Map. If the key is missing, the program stops.
    fn map_at(&mut self, map: Operand, key: Operand, map_ty: Ty, ty: Ty, span: Span) -> Place {
        let a = self.raw_addr();
        let line = self.line(span);
        self.set(whole(a, Ty::Int), Rv::Rt("rt_map_at", vec![RtArg::Val(map), RtArg::Ptr(key), RtArg::Desc(map_ty), line]));
        Place { local: a, deref: true, off: 0, ty }
    }

    fn field(&mut self, t: &Ty, f: &str, span: Span) -> R<(usize, Ty)> {
        let fsp = Span { start: span.end - f.len() as u32, end: span.end };
        if let Ty::Struct(i) = t {
            if let Some((_, ft)) = self.types.structs[*i].fields.iter().find(|x| x.0 == f).cloned() {
                let decl = self.field_decl(*i, f);
                self.note(fsp, f, |l| format!("{}.{f}: {}", l.show(t), l.show(&ft)), decl);
            }
        }
        match t {
            Ty::Tuple(ts) => match f.parse::<usize>().ok().filter(|i| *i < ts.len()) {
                Some(i) => Ok((self.types.tuple_offset(ts, i), ts[i].clone())),
                None => { let s = self.show(t); self.err(Diag::new("E0200", fsp, format!("tuple {s} has no '{f}'")).help(format!("the parts are .0 to .{}", ts.len() - 1))) }
            },
            Ty::Struct(_) | Ty::Param(_) | Ty::Dyn(_) if self.method_names(t).iter().any(|m| m == f) => {
                self.err(Diag::new("E0200", fsp, format!("'{f}' is a method, it needs parentheses to be called")).fix(fsp, format!("{f}()")))
            }
            Ty::Struct(i) if self.types.structs[*i].cases.is_some() => {
                let s = self.show(t);
                self.err(Diag::new("E0200", span, format!("{s} is an enum, its fields cannot be read directly")).help("use 'match' to see which case it is"))
            }
            Ty::Struct(i) => {
                if let Some(k) = self.types.structs[*i].fields.iter().position(|(n, _)| n == f) {
                    return Ok((self.types.field_offset(*i, k), self.types.structs[*i].fields[k].1.clone()));
                }
                let name = self.show(t);
                let opts = self.types.structs[*i].fields.iter().map(|(n, _)| n.clone()).collect();
                let d = self.with_suggestion(Diag::new("E0200", fsp, format!("{name} has no field '{f}'")), fsp, f, opts);
                self.err(d)
            }
            Ty::Bad => Err(Reported),
            Ty::Param(_) => { let s = self.show(t); self.err(Diag::new("E0200", fsp, format!("{s} can be any type, field '{f}' is unknown")).help("put a method that returns what you need in a trait and add it as a bound")) }
            Ty::Dyn(_) => { let s = self.show(t); self.err(Diag::new("E0200", fsp, format!("{s} can be any type with this trait, field '{f}' is unknown")).help("put a method that returns what you need in the trait")) }
            Ty::Opt(_) | Ty::Res(..) => {
                let s = self.show(t);
                self.err(Diag::new("E0202", span, format!("the inside of {s} cannot be read directly")).help("get the value out first with '?', 'or' or 'if let'"))
            }
            _ => { let s = self.show(t); self.err(Diag::new("E0200", span, format!("{s} has no field '{f}'"))) }
        }
    }

    // ---------------------------------------------------------------- statements

    fn stmts(&mut self, b: &[Stmt]) {
        for s in b {
            let (scopes, loops, frozen) = (self.scopes.len(), self.loops.len(), self.frozen.len());
            if self.stmt(s).is_err() {
                self.scopes.truncate(scopes);
                self.loops.truncate(loops);
                self.frozen.truncate(frozen);
                let names: Vec<(&String, Span)> = match &s.kind {
                    StmtKind::Let { name, name_span, .. } => vec![(name, *name_span)],
                    StmtKind::LetTuple { names, .. } => names.iter().map(|n| (&n.name, n.span)).collect(),
                    _ => vec![],
                };
                for (name, span) in names {
                    if self.scopes.last().unwrap().names.contains_key(name) { continue; }
                    let l = self.raw(Ty::Bad);
                    self.bind(name, Binding { place: whole(l, Ty::Bad), is_mut: true, movable: false, root: l, kind: BindKind::Let, decl: span });
                }
            }
        }
    }
    fn block_stmts(&mut self, b: &[Stmt]) {
        self.scopes.push(Scope::default());
        self.stmts(b);
        self.pop_scope();
    }
    fn stmt(&mut self, s: &Stmt) -> R<()> {
        self.span = s.span;
        if let StmtKind::Let { name, name_span, is_mut, ty, value } = &s.kind {
            if self.scopes.last().unwrap().names.contains_key(name) {
                self.errors.push(Diag::new("E0206", *name_span, format!("'{name}' is already defined in this block")).help("choose another name; to change its value, leave out 'let'"));
            }
            let want = ty.as_ref().map(|t| self.ty(t));
            self.scopes.push(Scope::default());
            let v = match &want { Some(t) => self.expr_as(value, t)?, None => self.expr(value, None)? };
            if v.ty == Ty::Void { return self.err(Diag::new("E0202", value.span, "this operation does not produce a value, so it cannot be stored")); }
            let t = v.ty.clone();
            let op = self.own(v, value.span)?;
            let l = self.raw(t.clone());
            self.locals[l].name = Some(name.clone());
            self.set_local(l, Rv::Use(op));
            self.pop_scope();
            self.scopes.last_mut().unwrap().drops.push(l);
            self.bind(name, Binding { place: whole(l, t), is_mut: *is_mut, movable: true, root: l, kind: BindKind::Let, decl: *name_span });
            return Ok(());
        }
        if let StmtKind::LetTuple { names, value } = &s.kind { return self.let_tuple(names, value); }
        self.scopes.push(Scope::default());
        self.stmt_inner(s)?;
        self.span = s.span;
        self.pop_scope();
        Ok(())
    }

    /// The parts of a tuple are moved into separate variables.
    fn let_tuple(&mut self, names: &[LParam], value: &Expr) -> R<()> {
        for (i, n) in names.iter().enumerate() {
            if n.name != "_" && (self.scopes.last().unwrap().names.contains_key(&n.name) || names[..i].iter().any(|o| o.name == n.name)) {
                self.errors.push(Diag::new("E0206", n.span, format!("'{}' is already defined in this block", n.name)).help("choose another name"));
            }
        }
        self.scopes.push(Scope::default());
        let v = self.expr(value, None)?;
        let ts = self.parts_of(&v.ty.clone(), names, value.span)?;
        let ty = v.ty.clone();
        let op = self.own(v, value.span)?;
        let whole_l = self.raw(ty.clone());
        self.set_local(whole_l, Rv::Use(op));
        let mut out = vec![];
        for (i, (n, t)) in names.iter().zip(&ts).enumerate() {
            let l = self.raw(t.clone());
            if n.name != "_" { self.locals[l].name = Some(n.name.clone()); }
            let off = self.types.tuple_offset(&ts, i);
            self.set_local(l, Rv::Use(Operand::Move(Place { local: whole_l, deref: false, off, ty: t.clone() })));
            out.push(l);
        }
        self.pop_scope();
        for ((n, t), l) in names.iter().zip(ts).zip(out) {
            self.scopes.last_mut().unwrap().drops.push(l);
            if n.name != "_" { self.bind(&n.name, Binding { place: whole(l, t), is_mut: n.is_mut, movable: true, root: l, kind: BindKind::Let, decl: n.span }); }
        }
        Ok(())
    }

    /// The types of the tuple to be spread over the names `(a, b)`
    fn parts_of(&mut self, t: &Ty, names: &[LParam], span: Span) -> R<Vec<Ty>> {
        match t {
            Ty::Bad => Err(Reported),
            Ty::Tuple(ts) if ts.len() == names.len() => Ok(ts.clone()),
            Ty::Tuple(ts) => self.err(Diag::new("E0202", span, format!("the tuple has {} values, but {} names are written", ts.len(), names.len())).help("write _ for a value you do not need")),
            Ty::Opt(_) | Ty::Res(..) => { let s = self.show(t); self.err(Diag::new("E0202", span, format!("{s} cannot be taken apart directly")).help("get the value out first with '?' or 'or'")) }
            t => { let s = self.show(t); self.err(Diag::new("E0202", span, format!("{s} is not a tuple and cannot be taken apart"))) }
        }
    }

    fn stmt_inner(&mut self, s: &Stmt) -> R<()> {
        match &s.kind {
            StmtKind::Let { .. } | StmtKind::LetTuple { .. } => unreachable!(),
            StmtKind::Expr(Expr { kind: ExprKind::Match(t, arms), span }) => self.match_expr(t, arms, None, true, *span).map(|_| ()),
            StmtKind::Expr(e) => self.discard(e),
            StmtKind::Assign { target, op, value } => self.assign(target, *op, value, s.span),
            StmtKind::Unsafe(b) => {
                let old = std::mem::replace(&mut self.in_unsafe, true);
                self.block_stmts(b);
                self.in_unsafe = old;
                Ok(())
            }
            StmtKind::If(c, a, b) => {
                let (then, other, join) = (self.block(), self.block(), self.block());
                let froze = self.cond(c, then, other)?;
                self.block_stmts(a);
                self.pop_scope();
                self.goto(join);
                let d1 = std::mem::replace(&mut self.dead, false);
                self.thaw(froze);
                self.switch(other);
                self.block_stmts(b);
                self.goto(join);
                self.dead &= d1;
                self.switch(join);
                Ok(())
            }
            StmtKind::While(c, b) => {
                let end_depth = self.scopes.len();
                let (head, body, out, end) = (self.block(), self.block(), self.block(), self.block());
                self.goto(head);
                self.switch(head);
                self.scopes.push(Scope::default());
                let forever = matches!(c, Cond::Expr(Expr { kind: ExprKind::Bool(true), .. }));
                let froze = self.cond(c, body, out)?;
                let cont = self.block();
                let cont_depth = self.scopes.len();
                self.loops.push(LoopCtx { cont, end, cont_depth, end_depth, broke: false });
                self.block_stmts(b);
                let ctx = self.loops.pop().unwrap();
                self.goto(cont);
                self.switch(cont);
                self.pop_scope();
                self.emit_drops(end_depth);
                self.goto(head);
                self.thaw(froze);
                self.switch(out);
                self.pop_scope();
                self.goto(end);
                self.dead = forever && !ctx.broke;
                self.switch(end);
                Ok(())
            }
            StmtKind::For { first, parts, name, is_mut, name_span, iter, body } => {
                let end = self.block();
                let end_depth = self.scopes.len();
                // The index counter for `for i, x in list`
                let count = self.raw(Ty::Int);
                self.set_local(count, Rv::Use(Operand::Int(0)));
                let step = |l: &mut Self| l.set_local(count, Rv::Bin(Op::Inc, Operand::Copy(whole(count, Ty::Int)), Operand::Int(1)));
                // The first name is the key for a Map and the index for others. Returns the remaining value.
                let split = |l: &mut Self, v: Val, root: Option<Local>| -> R<Val> {
                    let Some((n, sp)) = first else { return Ok(v) };
                    let (key, v, root) = match (l.map_elem, v.ty.clone()) {
                        (true, Ty::Tuple(ts)) => {
                            let off = l.types.size(&ts[0]);
                            (l.sub(&v, 0, ts[0].clone()), l.sub(&v, off, ts[1].clone()), root)
                        }
                        _ => (Self::constant(Operand::Copy(whole(count, Ty::Int)), Ty::Int), v, None),
                    };
                    l.bind_val(n, *sp, key, root, BindKind::Loop);
                    Ok(v)
                };
                if *is_mut {
                    let p = self.place_mut(iter)?;
                    self.touch(iter);
                    if !matches!(p.ty, Ty::List(_) | Ty::Map(..)) { let s = self.show(&p.ty); return self.err(Diag::new("E0202", iter.span, format!("'mut' can only loop over a List or a Map, this is {s}"))); }
                    if p.ty.is_set() { return self.err(Diag::new("E0202", *name_span, "the items of a Set cannot be changed in place").help("make a new Set, or remove the old item and add the new one")); }
                    if matches!(p.ty, Ty::Map(..)) && first.is_none() {
                        return self.err(Diag::new("E0202", *name_span, "the keys of a Map cannot be changed").help(format!("take the key under its own name: for key, mut {name} in ...")));
                    }
                    let root = self.root_of(iter);
                    let list = Val { ty: p.ty.clone(), op: Operand::Copy(p), own: Own::Borrow };
                    self.each_elem(list, root, &mut |l, v| {
                        l.scopes.push(Scope::default());
                        let v = split(l, v, root)?;
                        let Operand::Copy(p) = v.op else { unreachable!() };
                        if let Some(r) = root { let n = l.frozen.len(); l.owners.insert(p.local, (r, n)); }
                        let b = Binding { root: p.local, place: p, is_mut: true, movable: false, kind: BindKind::Loop, decl: *name_span };
                        l.for_body(end, end_depth, body, |l| { l.bind(name, b); Ok(()) })?;
                        l.pop_scope();
                        step(l);
                        Ok(())
                    })?;
                } else {
                    let root = self.iter_root(iter);
                    self.iterate(iter, &mut |l, v| {
                        l.scopes.push(Scope::default());
                        let v = split(l, v, root)?;
                        l.for_body(end, end_depth, body, |l| {
                            if parts.is_empty() { l.bind_val(name, *name_span, v, root, BindKind::Loop); return Ok(()); }
                            let ts = l.parts_of(&v.ty.clone(), parts, *name_span)?;
                            for (i, (p, t)) in parts.iter().zip(&ts).enumerate() {
                                if p.is_mut { return l.err(Diag::new("E0201", p.span, "a tuple taken apart in a loop cannot be changed, 'mut' is not allowed")); }
                                if p.name == "_" { continue; }
                                if parts[..i].iter().any(|o| o.name == p.name) { return l.err(Diag::new("E0206", p.span, format!("'{}' is written twice", p.name))); }
                                let off = l.types.tuple_offset(&ts, i);
                                let x = l.sub(&v, off, t.clone());
                                l.bind_val(&p.name, p.span, Val { own: Own::Borrow, ..x }, root, BindKind::Loop);
                            }
                            Ok(())
                        })?;
                        l.pop_scope();
                        step(l);
                        Ok(())
                    })?;
                }
                self.goto(end);
                self.switch(end);
                self.dead = false;
                Ok(())
            }
            StmtKind::Return(e) => self.return_value(e.as_ref(), s.span),
            StmtKind::Fail(e) => {
                match self.ret.around().clone() {
                    RetCtx::Script => {
                        let v = self.expr(e, None)?;
                        if v.ty == Ty::Void { return self.err(Diag::new("E0202", e.span, "this operation does not produce a value")); }
                        self.script_fail(v, s.span);
                        Ok(())
                    }
                    RetCtx::Fn(Ty::Res(t, et)) => {
                        let v = self.expr_as(e, &et)?;
                        let op = self.own(v, e.span)?;
                        self.return_op(Rv::Pack(vec![Operand::Int(0), Operand::Zero(*t), op]));
                        Ok(())
                    }
                    RetCtx::Fn(t) => {
                        let h = format!("make the return type '{}!'", self.show(&t));
                        self.err(Diag::new("E0207", s.span, "this function cannot return an error").help(h))
                    }
                    RetCtx::Infer(_) => self.untyped_closure(s.span, "fail"),
                    RetCtx::Lambda { .. } => unreachable!(),
                }
            }
            StmtKind::Break | StmtKind::Continue => {
                let brk = matches!(s.kind, StmtKind::Break);
                let Some(ctx) = self.loops.last_mut() else {
                    return self.err(Diag::new("E0100", s.span, "this can only be used inside a loop"));
                };
                ctx.broke |= brk;
                let ctx = ctx.clone();
                self.emit_drops(if brk { ctx.end_depth } else { ctx.cont_depth });
                self.term(Term::Goto(if brk { ctx.end } else { ctx.cont }));
                self.dead = true;
                Ok(())
            }
        }
    }

    /// An expression whose result is not used. A possible error cannot be hidden.
    fn discard(&mut self, e: &Expr) -> R<()> {
        let v = self.expr(e, None)?;
        if let (Ty::Handle(Hk::Task, t), Some(g), Own::Temp) = (&v.ty, self.group, v.own) {
            if let Ty::Res(..) = **t {
                return self.err(Diag::new("E0205", e.span, "this task can fail, its result cannot be ignored").help("name the task, then wait for it: let task = spawn ...  and  task.wait()?"));
            }
            let list = self.locals[g].ty.clone();
            let Ty::List(d) = list.clone() else { unreachable!() };
            let h = self.own(v, e.span)?;
            self.set_local(g, Rv::Rt("rt_group_add", vec![RtArg::Val(Operand::Copy(whole(g, list))), RtArg::Val(h), RtArg::Desc(*d)]));
            return Ok(());
        }
        if let Ty::Res(..) = v.ty {
            return self.err(Diag::new("E0205", e.span, "this operation can fail, its result cannot be ignored")
                .help("add '?' at the end to pass on the error").fix(Span { start: e.span.end, end: e.span.end }, "?"));
        }
        Ok(())
    }

    fn for_body(&mut self, end: BlockId, end_depth: usize, body: &[Stmt], bind: impl FnOnce(&mut Self) -> R<()>) -> R<()> {
        let (cont, cont_depth) = (self.block(), self.scopes.len());
        self.loops.push(LoopCtx { cont, end, cont_depth, end_depth, broke: false });
        self.scopes.push(Scope::default());
        bind(self)?;
        self.block_stmts(body);
        self.pop_scope();
        self.loops.pop();
        self.goto(cont);
        self.switch(cont);
        self.dead = false;
        Ok(())
    }
    /// Removes the last `n` freezes.
    fn thaw(&mut self, n: usize) { let left = self.frozen.len() - n; self.frozen.truncate(left); }

    /// Computes the condition, branches and moves to the `then` block. Opens a scope for the
    /// `if let` name (closed by the caller) and returns the number of frozen variables.
    fn cond(&mut self, c: &Cond, then: BlockId, other: BlockId) -> R<usize> {
        match c {
            Cond::Expr(e) => {
                self.scopes.push(Scope::default());
                let v = self.expr_as(e, &Ty::Bool)?;
                let b = self.raw(Ty::Bool);
                self.set_local(b, Rv::Use(v.op));
                self.pop_scope();
                self.end(Term::If(Operand::Copy(whole(b, Ty::Bool)), then, other));
                self.switch(then);
                self.scopes.push(Scope::default());
                Ok(0)
            }
            Cond::And(a, b) => {
                let (mid, fail) = (self.block(), self.block());
                let n = self.cond(a, mid, other)?;
                let m = self.cond(b, then, fail)?;
                // If the second one fails, only what the first one made is cleaned up.
                let last = self.scopes.pop().unwrap();
                self.switch(fail);
                self.emit_drops(self.scopes.len() - 1);
                self.goto(other);
                self.switch(then);
                let s = self.scopes.last_mut().unwrap();
                s.names.extend(last.names);
                s.drops.extend(last.drops);
                Ok(n + m)
            }
            Cond::Let { name, span, is_mut: true, value } => {
                let p = self.place_mut(value)?;
                self.touch(value);
                let Ty::Opt(t) = p.ty.clone() else {
                    if p.ty == Ty::Bad { return Err(Reported); }
                    let s = self.show(&p.ty);
                    return self.err(Diag::new("E0202", value.span, format!("'if let' needs an optional value, this is always {s}")));
                };
                self.end(Term::If(Operand::Copy(Place { ty: Ty::Bool, ..p.clone() }), then, other));
                self.switch(then);
                self.scopes.push(Scope::default());
                // While the inside is open for writing, the variable it belongs to is not used.
                let part = self.raw(Ty::Void);
                let root = self.root_of(value);
                if let Some(r) = root { self.frozen.push((r, false)); let n = self.frozen.len(); self.owners.insert(part, (r, n)); }
                self.bind(name, Binding { place: Place { off: p.off + 1, ty: *t, ..p }, is_mut: true, movable: false, root: part, kind: BindKind::Match, decl: *span });
                Ok(root.is_some() as usize)
            }
            Cond::Let { name, span: sp, value: e, .. } => {
                let (v, root) = self.scrutinee(e, true)?;
                let t = match &v.ty {
                    Ty::Opt(t) => (**t).clone(),
                    Ty::Bad => return Err(Reported),
                    Ty::Res(..) => return self.err(Diag::new("E0202", e.span, "'if let' is for optional (T?) values, but this operation can fail")
                        .help("pass on the error with '?', handle it with 'or' or use 'match'")),
                    t => { let s = self.show(t); return self.err(Diag::new("E0202", e.span, format!("'if let' needs an optional value, this is always {s}"))); }
                };
                let p = self.place_of(&v);
                let tag = Place { ty: Ty::Bool, ..p.clone() };
                self.end(Term::If(Operand::Copy(tag), then, other));
                self.switch(then);
                self.scopes.push(Scope::default());
                // What is not a part of the variable itself, such as an item of its list, is lost if any part of it moves.
                if let Some(r) = root { self.frozen.push((r, v.own == Own::Borrow)); }
                let v = self.part(&v, 1, t);
                self.bind_payload(name, *sp, v, root)?;
                Ok(root.is_some() as usize)
            }
        }
    }

    /// The value looked at by `match` and `if let`. A copyable variable is read in advance so the
    /// body can change it. Others are frozen, and the variable to freeze is returned as well.
    fn scrutinee(&mut self, e: &Expr, look: bool) -> R<(Val, Option<Local>)> {
        let v = if look { self.looking(e, None)? } else { self.expr(e, None)? };
        if v.ty == Ty::Bad { return Err(Reported); }
        if self.looked.contains_key(&e.span) { return Ok((v, self.root_of(e))); }
        if v.own != Own::Temp && self.types.copyable(&v.ty) { return Ok((self.snapshot(v, e.span)?, None)); }
        let root = if v.own == Own::Temp { None } else { self.root_of(e) };
        let own = match (v.own, &v.op) {
            (Own::Temp, _) => Own::Temp,
            (Own::Var(l), Operand::Copy(p)) if !self.frozen.contains(&(l, true)) || self.locals[l].ty != p.ty => Own::Var(l),
            _ => Own::Borrow,
        };
        Ok((Val { own, ..v }, root))
    }

    /// Binds the part taken out to the name. A part of a temporary belongs to the new name.
    fn bind_payload(&mut self, name: &str, span: Span, v: Val, root: Option<Local>) -> R<()> {
        if let (Own::Var(l), Operand::Copy(p)) = (v.own, &v.op) {
            // A part of an existing variable stays in place and is moved from there if needed.
            if p.deref { self.locals[p.local].name.get_or_insert(name.to_string()); }
            self.bind(name, Binding { place: p.clone(), is_mut: false, movable: true, root: l, kind: BindKind::Match, decl: span });
            return Ok(());
        }
        if v.own != Own::Temp || !self.has_heap(&v.ty) {
            self.bind_val(name, span, Val { own: Own::Borrow, ..v }, root, BindKind::Match);
            return Ok(());
        }
        let ty = v.ty.clone();
        let op = self.own(v, span)?;
        let l = self.temp(ty.clone());
        self.locals[l].name = Some(name.to_string());
        self.set_local(l, Rv::Use(op));
        self.bind(name, Binding { place: whole(l, ty), is_mut: false, movable: true, root: l, kind: BindKind::Match, decl: span });
        Ok(())
    }

    fn assign(&mut self, target: &Expr, op: Option<BinOp>, value: &Expr, span: Span) -> R<()> {
        // The target is checked first, so that the error points to the right place.
        let Some(ty) = self.static_ty(target) else {
            self.place_mut(target)?;
            return self.err(Diag::new("E0201", target.span, "this cannot be assigned to"));
        };
        if let (Some(_), Ty::Str) = (op, &ty) {
            return self.err(Diag::new("E0202", span, "strings are not joined with an operator").help("write \"{a}{b}\""));
        }
        if op.is_some() && ty != Ty::Bad && !self.is_num(&ty) {
            let s = self.show(&ty);
            return self.err(Diag::new("E0202", span, format!("{s} does not support this operation")));
        }
        if let (None, Ty::Str, ExprKind::Str(parts)) = (op, &ty, &value.kind) {
            // s = "{s}..." appends without copying the old text, so a long text can be built piece by piece.
            if let [StrPart::Expr(first), rest @ ..] = parts.as_slice() {
                let changed: Vec<String> = rest.iter().filter_map(|p| match p { StrPart::Expr(e) => Some(self.mutated(e)), _ => None }).flatten().collect();
                if !rest.is_empty() && same_name(target, first) && !changed.iter().any(|n| self.alias(target, n)) {
                    let (ops, tys) = self.parts(rest)?;
                    let p = self.place_mut(target)?;
                    self.touch(target);
                    self.span = span;
                    self.set(p.clone(), Rv::Append(Operand::Copy(p), ops, tys));
                    return Ok(());
                }
            }
        }
        let v = self.expr_as(value, &ty)?;
        let v = self.snapshot(v, value.span)?;
        if let (None, ExprKind::Index(m, key)) = (op, &target.kind) {
            // Writing to a Map adds the key if it is missing.
            if let Some(mt @ Ty::Map(..)) = self.static_ty(m).filter(|t| !t.is_set()) {
                let Ty::Map(kt, _) = &mt else { unreachable!() };
                let k = self.expr_as(key, kt)?;
                let k = self.snapshot(k, key.span)?;
                if let Some(n) = self.mutated(key).into_iter().find(|n| self.alias(m, n)) { return self.conflict(key.span, &n); }
                let p = self.place_mut(m)?;
                self.touch(m);
                let (k, v) = (self.own(k, key.span)?, self.own(v, value.span)?);
                self.rt(Ty::Void, "rt_map_set", vec![RtArg::Val(Operand::Copy(p)), RtArg::Ptr(k), RtArg::Ptr(v), RtArg::Desc(mt)]);
                return Ok(());
            }
        }
        let p = self.place_mut(target)?;
        self.span = span;
        match op {
            None => {
                let op = self.own(v, value.span)?;
                if self.has_heap(&ty) { self.push(St::Drop(p.clone())); }
                self.set(p, Rv::Use(op));
            }
            Some(op) => {
                let op = match op { BinOp::Add => Op::Add, BinOp::Sub => Op::Sub, BinOp::Mul => Op::Mul, _ => Op::Div };
                self.set(p.clone(), Rv::Bin(op, Operand::Copy(p), v.op));
            }
        }
        Ok(())
    }

    fn diverge(&mut self) {
        self.term(Term::Unreachable);
        self.dead = true;
    }

    fn return_op(&mut self, rv: Rv) {
        self.set_local(self.ret_local, rv);
        self.emit_drops(0);
        self.term(Term::Return);
        self.dead = true;
    }

    /// In the start code, an unhandled error ends the program.
    fn script_fail(&mut self, v: Val, span: Span) {
        let v = if v.ty == Ty::Str { v } else { self.emit(Ty::Str, Rv::Format(vec![v.op], vec![v.ty])) };
        let line = self.line(span);
        self.rt(Ty::Void, "rt_fail", vec![RtArg::Val(v.op), line]);
        self.diverge();
    }
    /// Did this value's code leave the block in every case (`return`, `fail`, `break`)?
    fn left(&self, v: &Val) -> bool { self.dead && v.ty == Ty::Void }
    fn expr_or_leave(&mut self, e: &Expr, t: &Ty) -> R<Val> {
        let v = self.expr(e, Some(t))?;
        if self.left(&v) { Ok(v) } else { self.coerce(v, t, e.span) }
    }

    /// The body of a `x => { ... }` function. Its last line is the result.
    fn lambda_body(&mut self, b: &[Stmt]) {
        let void = match &self.ret {
            RetCtx::Fn(Ty::Void) => true,
            RetCtx::Fn(Ty::Res(t, _)) => **t == Ty::Void,
            RetCtx::Lambda { want, .. } => *want == Some(Ty::Void),
            _ => false,
        };
        let (Some((last, before)), false) = (b.split_last(), void) else { return self.stmts(b) };
        self.stmts(before);
        let task = matches!(self.ret, RetCtx::Infer(_));
        match &last.kind {
            StmtKind::Expr(Expr { kind: ExprKind::Spawn(_), .. }) if task => self.stmts(std::slice::from_ref(last)),
            StmtKind::Expr(e) => self.stmts(&[Stmt { kind: StmtKind::Return(Some(e.clone())), span: last.span }]),
            StmtKind::If(_, _, b) if !b.is_empty() => {
                let (scopes, frozen) = (self.scopes.len(), self.frozen.len());
                self.scopes.push(Scope::default());
                let want = match &self.ret {
                    RetCtx::Fn(Ty::Res(t, _)) => Some((**t).clone()),
                    RetCtx::Fn(t) => Some(t.clone()),
                    RetCtx::Infer(t) => t.clone(),
                    RetCtx::Lambda { ty, want, .. } => ty.clone().or(want.clone()),
                    RetCtx::Script => None,
                };
                let r = self.branches(Branch::Block(std::slice::from_ref(last)), want.as_ref()).and_then(|v| {
                    if v.ty == Ty::Void { return Ok(()); }
                    let e = self.hide_val(v, None, last.span);
                    self.return_value(Some(&e), last.span)
                });
                if r.is_ok() { self.pop_scope(); } else { self.scopes.truncate(scopes); self.frozen.truncate(frozen); }
            }
            _ => self.stmts(std::slice::from_ref(last)),
        }
    }

    /// The value of code with several ways through it.
    fn branches(&mut self, b: Branch, want: Option<&Ty>) -> R<Val> {
        let result = self.temp(Ty::Bad);
        let mut to = Slot { result, ty: None, want: want.cloned() };
        self.scopes.push(Scope::default());
        self.value_into(b, &mut to)?;
        self.pop_scope();
        Ok(self.slot_value(to))
    }
    fn slot_value(&mut self, to: Slot) -> Val {
        // If every branch leaves the flow, the type of the value does not matter.
        let ty = to.ty.or(to.want.filter(|_| self.dead));
        let Some(ty) = ty.filter(|t| *t != Ty::Void) else { return Self::constant(Operand::Zero(Ty::Void), Ty::Void) };
        self.locals[to.result].ty = ty.clone();
        let own = if self.has_heap(&ty) { Own::Temp } else { Own::Const };
        Val { op: Operand::Copy(whole(to.result, ty.clone())), ty, own }
    }

    /// Computes the value of one branch and puts it into the common place.
    fn value_into(&mut self, b: Branch, to: &mut Slot) -> R<()> {
        let b = match b {
            Branch::Expr(Expr { kind: ExprKind::Block(b), .. }) => b,
            Branch::Expr(Expr { kind: ExprKind::If(c, x, y), .. }) => return self.either(c, Branch::Expr(x), Branch::Expr(y), to),
            Branch::Expr(e) => {
                let w = to.ty.clone().filter(|t| *t != Ty::Void).or(to.want.clone());
                let x = self.expr(e, w.as_ref())?;
                if self.dead { return Ok(()); }
                if x.ty == Ty::Void {
                    // The value of a statement that fails cannot be lost.
                    return self.arm_type(&mut to.ty, Ty::Void, e.span);
                }
                let x = match &w { Some(t) if *t != Ty::Void => self.coerce(x, t, e.span)?, _ => x };
                self.arm_type(&mut to.ty, x.ty.clone(), e.span)?;
                self.locals[to.result].ty = x.ty.clone();
                let op = self.own(x, e.span)?;
                self.set_local(to.result, Rv::Use(op));
                return Ok(());
            }
            Branch::Block(b) => b,
        };
        self.scopes.push(Scope::default());
        let errors_before = self.errors.len();
        let (last, before) = match b.split_last() { Some((l, b)) => (Some(l), b), None => (None, b) };
        self.stmts(before);
        match last.map(|l| (&l.kind, l)) {
            Some((StmtKind::Expr(e), l)) => {
                self.span = l.span;
                self.scopes.push(Scope::default());
                self.value_into(Branch::Expr(e), to)?;
                self.pop_scope();
            }
            Some((StmtKind::If(c, x, y), l)) if !y.is_empty() => { self.span = l.span; self.either(c, Branch::Block(x), Branch::Block(y), to)? }
            last => {
                if let Some((_, l)) = last { self.stmts(std::slice::from_ref(l)); }
                if !self.dead && self.errors.len() == errors_before { self.arm_type(&mut to.ty, Ty::Void, self.span)?; }
            }
        }
        if self.errors.len() > errors_before { return Err(Reported); }
        self.pop_scope();
        Ok(())
    }

    fn either(&mut self, c: &Cond, a: Branch, b: Branch, to: &mut Slot) -> R<()> {
        let (then, other, join) = (self.block(), self.block(), self.block());
        self.scopes.push(Scope::default());
        let froze = self.cond(c, then, other)?;
        let was_dead = self.dead;
        self.value_into(a, to)?;
        self.pop_scope();
        // What the condition made is cleaned up only after the value is copied.
        self.emit_drops(self.scopes.len() - 1);
        self.goto(join);
        let d1 = std::mem::replace(&mut self.dead, was_dead);
        self.thaw(froze);
        self.switch(other);
        self.value_into(b, to)?;
        self.pop_scope();
        self.goto(join);
        self.dead &= d1;
        self.switch(join);
        Ok(())
    }

    fn untyped_closure<T>(&mut self, span: Span, what: &str) -> R<T> {
        self.err(Diag::new("E0207", span, format!("'{what}' needs the return type of the lambda to be known")).help("name it with its type first, for example: let f: fn(str) -> int! = ..."))
    }

    fn return_value(&mut self, e: Option<&Expr>, span: Span) -> R<()> {
        match self.ret.clone() {
            RetCtx::Script => self.err(Diag::new("E0100", span, "'return' can only be used inside a function").help("to end the program, put the rest of the code in an 'if' or use 'fail'")),
            RetCtx::Fn(ret) => {
                let Some(e) = e else {
                    if !self.end_without_value(&ret) { let s = self.show(&ret); return self.err(Diag::new("E0204", span, format!("it must return {s}, but no value is written"))); }
                    self.emit_drops(0);
                    self.term(Term::Return);
                    self.dead = true;
                    return Ok(());
                };
                if ret == Ty::Void {
                    self.expr(e, None)?;
                    return self.err(Diag::new("E0204", e.span, "this function has no return type and cannot return a value").help("add '-> type' after the parameters"));
                }
                let inner = match &ret { Ty::Res(t, _) => (**t).clone(), t => t.clone() };
                let v = self.expr(e, Some(&inner))?;
                if self.left(&v) { return Ok(()); }
                if v.ty == ret {
                    let op = self.own(v, e.span)?;
                    self.return_op(Rv::Use(op));
                    return Ok(());
                }
                let v = self.coerce(v, &inner, e.span)?;
                let op = self.own(v, e.span)?;
                self.return_op(if let Ty::Res(_, et) = ret { Rv::Pack(vec![Operand::Int(1), op, Operand::Zero(*et)]) } else { Rv::Use(op) });
                Ok(())
            }
            RetCtx::Infer(ty) => {
                let v = match (e, &ty) {
                    (None, _) => Self::constant(Operand::Zero(Ty::Void), Ty::Void),
                    (Some(e), Some(t)) if *t != Ty::Void => self.expr_or_leave(e, t)?,
                    (Some(e), _) => self.expr(e, None)?,
                };
                if v.ty == Ty::Bad { return Err(Reported); }
                if e.is_some() && self.left(&v) { return Ok(()); }
                let got = v.ty.clone();
                if let Some(t) = &ty { if *t != got { return self.mismatch(span, t, &got); } }
                self.ret = RetCtx::Infer(Some(got.clone()));
                if got == Ty::Void {
                    self.emit_drops(0);
                    self.term(Term::Return);
                    self.dead = true;
                    return Ok(());
                }
                let op = self.own(v, span)?;
                let r = self.ret_local;
                self.locals[r].ty = got;
                self.return_op(Rv::Use(op));
                Ok(())
            }
            RetCtx::Lambda { result, end, depth, ty, want, .. } => {
                let got = match e {
                    None => Ty::Void,
                    Some(e) => {
                        let want = ty.clone().or(want);
                        let v = match &want { Some(t) => self.expr_or_leave(e, t)?, None => self.expr(e, None)? };
                        if self.left(&v) { return Ok(()); }
                        let t = v.ty.clone();
                        let op = self.own(v, e.span)?;
                        self.locals[result].ty = t.clone();
                        self.set_local(result, Rv::Use(op));
                        t
                    }
                };
                if let Some(t) = &ty { if *t != got { return self.mismatch(span, t, &got); } }
                if let RetCtx::Lambda { ty, .. } = &mut self.ret { *ty = Some(got); }
                self.emit_drops(depth);
                self.term(Term::Goto(end));
                self.dead = true;
                Ok(())
            }
        }
    }

    // ---------------------------------------------------------------- function values

    /// Generates the short function as a separate body and returns its value.
    ///
    /// With `Keep` the value can be stored: it owns what it took from around it and cannot
    /// change it. With `Lent` it lives for one call only and works on the variables around it
    /// directly; those that change are written back after the call (the returned `Vec`).
    fn closure(&mut self, l: &Lambda, ps: Vec<Ty>, ret: Option<Ty>, cap: Cap, span: Span) -> R<(Val, Vec<(Place, usize)>)> {
        let heap = matches!(cap, Cap::Keep | Cap::Once);
        if l.params.len() != ps.len() {
            return self.err(Diag::new("E0203", span, format!("this function must take {} parameter(s), but has {}", ps.len(), l.params.len())));
        }
        if let Some(p) = l.params.iter().find(|p| p.is_mut) { return self.err(Diag::new("E0201", p.span, "a lambda parameter cannot be changed, 'mut' is not allowed").help("to change it, write a named function with 'fn'")); }
        let mut caps: Vec<(String, Binding, usize)> = vec![];
        let (mut env, mut env_ty, mut off) = (vec![], vec![], 0);
        for (n, sp) in free_names(l) {
            let Some(b) = self.lookup(&n).cloned() else { continue };
            let v = self.name(&n, sp, None)?;
            let t = v.ty.clone();
            // A lent function may be changing a value outside.
            if let (Cap::Parallel, Operand::Copy(p)) = (cap, &v.op) { if self.is_lent(p) { return self.keeps_lent(sp); } }
            env.push(if !heap { v.op } else {
                if v.own == Own::Borrow && !self.types.copyable(&t) {
                    return self.err(Diag::new("E0302", sp, format!("'{n}' belongs to another owner and cannot be captured by a stored function")).help(format!("make a copy first: let copy = {n}.clone()")));
                }
                self.own(v, sp)?
            });
            caps.push((n, b, off));
            off += self.types.size(&t);
            env_ty.push(t);
        }
        // The original variables around it are represented by numbers in the new body.
        let mut roots: Vec<Local> = vec![];
        for (_, b, _) in &caps { for r in self.chain(b.root) { if !roots.contains(&r) { roots.push(r); } } }
        let errors_before = self.errors.len();
        let mut outer = Frame::default();
        self.swap_frame(&mut outer);
        self.start_body(ret.clone().unwrap_or(Ty::Void));
        let a = self.raw_addr();
        self.env = Some(a);
        if !heap {
            let new: Vec<Local> = roots.iter().map(|_| self.raw(Ty::Void)).collect();
            let at = |r: &Local| roots.iter().position(|x| x == r).map(|i| new[i]);
            self.frozen = outer.frozen.iter().filter_map(|(r, f)| Some((at(r)?, *f))).collect();
            for (c, (o, n)) in &outer.owners {
                if let (Some(c), Some(o)) = (at(c), at(o)) {
                    let n = outer.frozen[..*n].iter().filter(|f| at(&f.0).is_some()).count();
                    self.owners.insert(c, (o, n));
                }
            }
            for (_, b, off) in &mut caps {
                b.root = at(&b.root).unwrap();
                if outer.lent.contains(&(b.place.local, b.place.off)) { self.lent.push((a, 3 + *off)); }
            }
        }
        let mut names = HashMap::new();
        for ((n, b, off), t) in caps.iter().zip(&env_ty) {
            let place = Place { local: a, deref: true, off: 3 + off, ty: t.clone() };
            let b = if heap { Binding { place, is_mut: false, movable: false, root: a, kind: BindKind::Captured, decl: b.decl } } else { Binding { place, movable: false, ..b.clone() } };
            names.insert(n.clone(), b);
        }
        self.scopes = vec![Scope { names, drops: vec![] }, Scope::default()];
        self.span = span;
        if cap == Cap::Once {
            // It runs only once, so what it captures becomes the body's own variables.
            for (n, b, _) in &caps {
                let Some(Binding { place, .. }) = self.lookup(n).cloned() else { continue };
                let x = self.temp(place.ty.clone());
                if !n.starts_with('$') { self.locals[x].name = Some(n.clone()); }
                self.set_local(x, Rv::Use(Operand::Move(place.clone())));
                self.bind(n, Binding { place: whole(x, place.ty), is_mut: false, movable: true, root: x, kind: BindKind::Captured, decl: b.decl });
            }
        }
        self.open_group(&l.body);
        self.ret = match &ret { Some(t) => RetCtx::Fn(t.clone()), None => RetCtx::Infer(None) };
        self.span = span;
        let mut params = vec![(a, Mode::Read)];
        for (p, t) in l.params.iter().zip(&ps) {
            let x = self.raw(t.clone());
            if p.name != "_" { self.locals[x].name = Some(p.name.clone()); }
            params.push((x, Mode::Read));
            if matches!(t, Ty::Fn(..)) { self.lent.push((x, 0)); }
            self.bind(&p.name, Binding { place: whole(x, t.clone()), is_mut: false, movable: false, root: x, kind: BindKind::Lambda, decl: p.span });
        }
        match &l.body {
            FnBody::Block(b) => self.lambda_body(b),
            FnBody::Short(s) => {
                self.scopes.push(Scope::default());
                let _ = match (&s.kind, &ret) {
                    (StmtKind::Expr(Expr { kind: ExprKind::Match(t, arms), span }), Some(Ty::Void)) => self.match_expr(t, arms, None, true, *span).map(|_| ()),
                    (StmtKind::Expr(e), Some(Ty::Void)) => self.discard(e),
                    (StmtKind::Expr(e), _) => self.return_value(Some(e), s.span),
                    _ => self.stmt_inner(s),
                };
                if self.errors.len() == errors_before { self.pop_scope(); }
            }
        }
        let ret = match (&ret, &self.ret) { (Some(t), _) => t.clone(), (_, RetCtx::Infer(Some(t))) => t.clone(), _ => Ty::Void };
        if self.errors.len() == errors_before && !self.dead && !self.end_without_value(&ret) {
            let s = self.show(&ret);
            self.errors.push(Diag::new("E0204", span, format!("this function must always return {s}")));
        }
        if self.errors.len() > errors_before { self.swap_frame(&mut outer); return Err(Reported); }
        self.emit_drops(0);
        self.term(Term::Return);
        let body = self.finish_body("lambda".into(), span, params);
        let written = std::mem::take(&mut self.written);
        self.swap_frame(&mut outer);
        let func = self.alloc();
        if self.mode != CodeMode::Template { self.bodies[func] = Some(body); }
        if cap == Cap::Parallel && !written.is_empty() {
            let n = caps.iter().find(|c| written.contains(&(3 + c.2))).unwrap().0.clone();
            return self.err(Diag::new("E0303", span, format!("this function runs several times at once and cannot change the outer '{n}'"))
                .help(format!("return the result from the function or make '{n}' a Shared")));
        }
        let back = caps.iter().filter(|c| written.contains(&(3 + c.2))).map(|(n, _, off)| (self.lookup(n).unwrap().place.clone(), 3 + off)).collect();
        let ty = Ty::Fn(ps, Box::new(ret));
        self.span = span;
        let rv = Rv::Closure { func, env, env_ty: Ty::Tuple(env_ty), heap };
        if heap { return Ok((self.emit(ty, rv), back)); }
        let f = self.raw(ty.clone());
        self.set_local(f, rv);
        Ok((Val { op: Operand::Copy(whole(f, ty.clone())), ty, own: Own::Borrow }, back))
    }

    /// The value of a named function. If it is generic, its type is found from the expected type.
    fn fn_value(&mut self, id: usize, want: Option<&Ty>, span: Span) -> R<Val> {
        let name = self.fns[id].decl.name.clone();
        let open = self.fns[id].open.clone();
        let id = if open.is_empty() { id } else {
            let (ps, r) = (self.sigs[id].params.iter().map(|p| p.ty.clone()).collect(), Box::new(self.sigs[id].ret.clone()));
            let mut map = HashMap::new();
            if let Some(w) = want { self.unify(&Ty::Fn(ps, r), w, &open, &mut map); }
            let args = self.solve(&open, &map, &HashMap::new(), span)?;
            self.instantiate_fn(id, args)
        };
        let (ps, ret) = (self.sigs[id].params.clone(), self.sigs[id].ret.clone());
        if ps.iter().any(|p| p.ty == Ty::Bad) || ret == Ty::Bad { return Err(Reported); }
        if ps.iter().any(|p| p.mode != Mode::Read) {
            return self.err(Diag::new("E0202", span, format!("'{name}' cannot be used as a value, it has a 'mut' or 'take' parameter")).help("write a lambda that calls it"));
        }
        let tys: Vec<Ty> = ps.iter().map(|p| p.ty.clone()).collect();
        let func = match self.wrappers.get(&id) {
            Some(f) => *f,
            None => {
                let mut outer = Frame::default();
                self.swap_frame(&mut outer);
                self.start_body(ret.clone());
                let mut params = vec![(self.raw_addr(), Mode::Read)];
                for t in &tys { params.push((self.raw(t.clone()), Mode::Read)); }
                let args = params[1..].iter().zip(&tys).map(|((l, _), t)| Operand::Copy(whole(*l, t.clone()))).collect();
                let call = Rv::Call { func: self.use_fn(id), args, outs: vec![] };
                self.set_local(self.ret_local, call);
                self.term(Term::Return);
                let b = self.finish_body(name, span, params);
                self.swap_frame(&mut outer);
                let func = self.alloc();
                if !self.fns[id].template { self.bodies[func] = Some(b); }
                self.wrappers.insert(id, func);
                func
            }
        };
        Ok(self.emit(Ty::Fn(tys, Box::new(ret)), Rv::Closure { func, env: vec![], env_ty: Ty::Tuple(vec![]), heap: true }))
    }

    // ---------------------------------------------------------------- running at the same time

    fn unsafe_needed<T>(&mut self, n: &str, span: Span) -> R<T> {
        self.err(Diag::new("E0213", span, format!("'{n}' is a C function, the compiler cannot check that it is safe")).help(format!("mark the call: unsafe {{ {n}(...) }}")))
    }

    /// `spawn f(a, b)`: the values are computed now, the call is made in the new task.
    fn spawn(&mut self, e: &Expr, span: Span) -> R<Val> {
        self.threads = true;
        let mut call = e.clone();
        if let ExprKind::Call(c, args) = &mut call.kind {
            // If the parameter type is known, the value is computed for that type.
            let id = match &c.kind {
                ExprKind::Name(n) if self.lookup(n).is_none() => self.fn_id(n),
                ExprKind::Field(o, m) => self.module_of(o).and_then(|k| self.fn_ids.get(&(k, m.clone())).copied()),
                _ => None,
            };
            let params: Vec<(String, Ty)> = id.filter(|i| self.fns[*i].open.is_empty()).map_or(vec![], |i| self.sigs[i].params.iter().map(|p| (p.name.clone(), p.ty.clone())).collect());
            let later: Vec<Expr> = args.iter().map(|a| a.value.clone()).collect();
            if let ExprKind::Field(o, _) = &mut c.kind {
                if !matches!(o.kind, ExprKind::Name(_)) && self.module_of(o).is_none() && self.type_of_path(o).is_none() { **o = self.now(o, None, &later)?; }
            }
            for (i, a) in args.iter_mut().enumerate() {
                if a.is_mut {
                    return self.err(Diag::new("E0303", a.value.span, "another task cannot change this value at the same time, 'mut' is not allowed").help("return the result from the task or make the value a Shared"));
                }
                let want = match &a.name { Some(n) => params.iter().find(|p| p.0 == *n), None => params.get(i) }.map(|p| p.1.clone());
                a.value = self.now(&a.value, want.as_ref(), &later[i + 1..])?;
            }
        }
        let l = match call.kind {
            ExprKind::Lambda(l) => *l,
            kind => Lambda { params: vec![], body: FnBody::Short(Box::new(Stmt { kind: StmtKind::Expr(Expr { kind, span: e.span }), span: e.span })) },
        };
        let f = self.closure(&l, vec![], None, Cap::Once, e.span)?.0;
        let Ty::Fn(_, ret) = f.ty.clone() else { unreachable!() };
        let op = self.own(f, span)?;
        let code = self.task_body(&ret);
        self.span = span;
        Ok(self.rt(Ty::Handle(Hk::Task, ret.clone()), "rt_spawn", vec![RtArg::Val(op), RtArg::Code(code), RtArg::Desc(*ret)]))
    }

    /// Computes a value for the task now. Names, constants and short functions stay as they are,
    /// the task captures them itself.
    fn now(&mut self, e: &Expr, want: Option<&Ty>, later: &[Expr]) -> R<Expr> {
        let plain = match &e.kind {
            ExprKind::Name(n) => self.lookup(n).is_some() || self.fn_id(n).is_some() || self.const_id(n).is_some(),
            ExprKind::Lambda(_) => true,
            _ => names_in(e).is_empty(),
        };
        if plain { return Ok(e.clone()); }
        let v = match want { Some(t) => self.expr_as(e, t)?, None => self.expr(e, None)? };
        if v.ty == Ty::Void { return self.err(Diag::new("E0202", e.span, "this operation does not produce a value")); }
        let later: Vec<&Expr> = later.iter().collect();
        let v = self.protect(e, v, &later)?;
        let ty = v.ty.clone();
        let op = self.own(v, e.span)?;
        let v = self.emit(ty, Rv::Use(op));
        Ok(self.hide_val(v, None, e.span))
    }

    /// A small body made by the compiler, with no counterpart in the source code
    fn small_body(&mut self, params: &[Ty], keep: bool, f: impl FnOnce(&mut Self, &[Place])) -> usize {
        let mut outer = Frame::default();
        self.swap_frame(&mut outer);
        self.start_body(Ty::Void);
        let ps: Vec<Place> = params.iter().map(|t| { let l = self.raw(t.clone()); whole(l, t.clone()) }).collect();
        f(self, &ps);
        self.end(Term::Return);
        let b = self.finish_body("task".into(), self.span, ps.iter().map(|p| (p.local, Mode::Read)).collect());
        self.swap_frame(&mut outer);
        let id = self.alloc();
        if keep { self.bodies[id] = Some(b); }
        id
    }

    /// `(f, address)`: calls f and writes its result to the address.
    fn task_body(&mut self, ret: &Ty) -> usize {
        if let Some(b) = self.task_bodies.get(ret) { return *b; }
        let keep = !self.has_param(ret);
        let f = Ty::Fn(vec![], Box::new(ret.clone()));
        let b = self.small_body(&[f, Ty::Int], keep, |l, ps| {
            let to = Place { local: ps[1].local, deref: true, off: 0, ty: ret.clone() };
            l.set(to, Rv::CallPtr { f: Operand::Copy(ps[0].clone()), args: vec![], arg_tys: vec![] });
        });
        if keep { self.task_bodies.insert(ret.clone(), b); }
        b
    }

    fn parallel_map(&mut self, v: Val, t: Ty, args: &[Arg], span: Span) -> R<Val> {
        self.threads = true;
        self.no_names(args, "parallel_map", 1, span)?;
        let a = &args[0].value;
        let f = match &a.kind {
            ExprKind::Lambda(l) => self.closure(l, vec![t.clone()], None, Cap::Parallel, a.span)?.0,
            // The return type is not known, so only the parameter gives a hint.
            _ => self.expr(a, Some(&Ty::Fn(vec![t.clone()], Box::new(Ty::Void))))?,
        };
        if f.ty == Ty::Bad { return Err(Reported); }
        if let Operand::Copy(p) = &f.op { if self.is_lent(p) { return self.keeps_lent(a.span); } }
        let ret = match &f.ty {
            Ty::Fn(ps, r) if *ps == [t.clone()] => (**r).clone(),
            _ => { let (w, g) = (self.show(&t), self.show(&f.ty)); return self.err(Diag::new("E0202", a.span, format!("expected a function that takes {w}, found {g}"))); }
        };
        let (lt, out) = (v.ty.clone(), Ty::List(Box::new(ret.clone())));
        let keep = !self.has_param(&lt) && !self.has_param(&ret);
        let code = self.small_body(&[lt, f.ty.clone(), out.clone(), Ty::Int], keep, |l, ps| {
            let op = |i: usize| Operand::Copy(ps[i].clone());
            let (from, to) = (l.raw_addr(), l.raw_addr());
            l.set(whole(from, Ty::Int), Rv::ElemUnchecked { list: op(0), index: op(3), ty: t.clone() });
            let x = Operand::Copy(Place { local: from, deref: true, off: 0, ty: t.clone() });
            let r = l.raw(ret.clone());
            l.set_local(r, Rv::CallPtr { f: op(1), args: vec![x], arg_tys: vec![t.clone()] });
            l.set(whole(to, Ty::Int), Rv::ElemUnchecked { list: op(2), index: op(3), ty: ret.clone() });
            l.set(Place { local: to, deref: true, off: 0, ty: ret.clone() }, Rv::Use(Operand::Copy(whole(r, ret.clone()))));
        });
        self.span = span;
        let ops = vec![RtArg::Val(v.op), RtArg::Val(f.op), RtArg::Code(code), RtArg::Desc(ret.clone())];
        let r = self.rt(out, "rt_parallel_map", ops);
        Ok(if ret == Ty::Void { Self::constant(Operand::Zero(Ty::Void), Ty::Void) } else { r })
    }

    /// `Shared(x)`, `Channel()`, `Ptr()`
    fn new_handle(&mut self, n: &str, args: &[Arg], want: Option<&Ty>, span: Span) -> R<Val> {
        self.no_names(args, n, (n == "Shared") as usize, span)?;
        if n == "Ptr" { return Ok(Self::constant(Operand::Zero(Ty::Ptr), Ty::Ptr)); }
        let inner = match want { Some(Ty::Handle(k, t)) if k.name() == n => Some((**t).clone()), _ => None };
        if n == "Channel" {
            let Some(t) = inner else { return self.err(Diag::new("E0202", span, "the type sent through this channel is unknown").help("write its type: let ch: Channel<int> = Channel()")) };
            return Ok(self.rt(Ty::Handle(Hk::Channel, Box::new(t.clone())), "rt_channel_new", vec![RtArg::Desc(t)]));
        }
        let a = &args[0].value;
        let v = match &inner { Some(t) => self.expr_as(a, t)?, None => self.expr(a, None)? };
        if v.ty == Ty::Void { return self.err(Diag::new("E0202", a.span, "this operation does not produce a value")); }
        let t = v.ty.clone();
        let op = self.own(v, a.span)?;
        self.span = span;
        Ok(self.rt(Ty::Handle(Hk::Shared, Box::new(t.clone())), "rt_shared_new", vec![RtArg::Ptr(op), RtArg::Desc(t)]))
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_method(&mut self, v: Val, k: Hk, t: Ty, m: &str, args: &[Arg], want: Option<&Ty>, span: Span) -> R<Val> {
        let line = self.line(span);
        let known: &[&str] = match k { Hk::Task => &["wait", "is_done", "clone"], Hk::Shared => &["get", "set", "with", "clone"], Hk::Native => &["clone"], Hk::Channel => &["send", "receive", "close", "clone"], Hk::Guard => unreachable!("has no name") };
        if !known.contains(&m) { return self.no_method(&v.ty.clone(), m, span, known); }
        self.no_names(args, m, matches!(m, "set" | "with" | "send") as usize, span)?;
        // The object we hold must live even if another one is put into the variable meanwhile.
        let v = self.snapshot(v, span)?;
        let h = RtArg::Val(v.op);
        let at = |l: &mut Self, rt, h: &RtArg, line: &RtArg| {
            let a = l.raw_addr();
            l.set(whole(a, Ty::Int), Rv::Rt(rt, vec![h.clone(), line.clone()]));
            Place { local: a, deref: true, off: 0, ty: t.clone() }
        };
        match m {
            "wait" => {
                let p = at(self, "rt_task_wait", &h, &line);
                if t == Ty::Void { return Ok(Self::constant(Operand::Zero(Ty::Void), Ty::Void)); }
                Ok(self.emit(t.clone(), Rv::Clone(Operand::Copy(p))))
            }
            "is_done" => Ok(self.rt(Ty::Bool, "rt_task_done", vec![h])),
            "get" => {
                let p = at(self, "rt_shared_open", &h, &line);
                let r = self.emit(t.clone(), Rv::Clone(Operand::Copy(p)));
                self.rt(Ty::Void, "rt_shared_close", vec![h]);
                Ok(r)
            }
            "set" | "send" => {
                let a = &args[0].value;
                let x = self.expr_as(a, &t)?;
                let op = self.own(x, a.span)?;
                self.span = span;
                if m == "send" { return Ok(self.rt(Ty::Void, "rt_channel_send", vec![h, RtArg::Ptr(op), line])); }
                let p = at(self, "rt_shared_open", &h, &line);
                self.push(St::Drop(p.clone()));
                self.set(p, Rv::Use(op));
                Ok(self.rt(Ty::Void, "rt_shared_close", vec![h]))
            }
            "receive" => Ok(self.rt(Ty::Opt(Box::new(t.clone())), "rt_channel_receive", vec![h])),
            "close" => Ok(self.rt(Ty::Void, "rt_channel_close", vec![h])),
            _ => {
                let a = &args[0].value;
                let ExprKind::Lambda(l) = &a.kind else { return self.err(Diag::new("E0202", a.span, "'with' needs a lambda").help("for example: x.with(mut v => v += 1)")) };
                let [param] = l.params.as_slice() else { return self.err(Diag::new("E0203", a.span, "'with' needs a lambda with one parameter")) };
                let p = at(self, "rt_shared_open", &h, &line);
                self.hidden += 1;
                let name = format!("${}", self.hidden);
                self.scopes.push(Scope::default());
                // The lock is released however the block is left (`?`, `return`).
                let guard = self.temp(Ty::Handle(Hk::Guard, Box::new(Ty::Void)));
                let RtArg::Val(hv) = &h else { unreachable!() };
                self.set_local(guard, Rv::Use(hv.clone()));
                self.bind(&name, Binding { root: p.local, place: p, is_mut: param.is_mut, movable: false, kind: BindKind::With, decl: param.span });
                // The parameter name points directly to the value inside.
                let b = self.lookup(&name).cloned().unwrap();
                let body = Expr { kind: ExprKind::Lambda(Box::new(Lambda { params: vec![], body: l.body.clone() })), span: a.span };
                self.bind(&param.name, b);
                let r = self.inline(&body, vec![], want)?;
                let ty = r.ty.clone();
                // The result must be separated from the inside before the lock is released.
                let op = if ty == Ty::Void { None } else { Some(self.own(r, a.span)?) };
                let out = op.map(|op| {
                    let l = self.raw(ty.clone());
                    let d = self.scopes.len() - 2;
                    self.scopes[d].drops.push(l);
                    self.set_local(l, Rv::Use(op));
                    l
                });
                self.pop_scope();
                Ok(match out {
                    None => Self::constant(Operand::Zero(Ty::Void), Ty::Void),
                    Some(l) => { let own = if self.has_heap(&ty) { Own::Temp } else { Own::Const }; Val { op: Operand::Copy(whole(l, ty.clone())), ty, own } }
                })
            }
        }
    }

    // ---------------------------------------------------------------- C and http

    fn c_call(&mut self, id: usize, n: &str, args: &[Arg], span: Span) -> R<Val> {
        if !self.in_unsafe { return self.unsafe_needed(n, span); }
        let params: Vec<(CTy, Ty, bool)> = self.c_fns[id].params.clone();
        let (cret, ret) = self.c_fns[id].ret.clone();
        if ret == Ty::Bad || params.iter().any(|p| p.1 == Ty::Bad) { return Err(Reported); }
        if let Some(a) = args.iter().find(|a| a.name.is_some()) { return self.err(Diag::new("E0203", a.value.span, "arguments of a C function are given in order, without names")); }
        if args.len() != params.len() { return self.err(Diag::new("E0203", span, format!("'{n}' takes {} argument(s), but got {}", params.len(), args.len()))); }
        let (mut ops, mut outs, mut names) = (vec![], vec![], vec![]);
        for (i, (a, (c, t, by_ref))) in args.iter().zip(&params).enumerate() {
            let e = &a.value;
            if *by_ref != a.is_mut {
                let d = Diag::new("E0203", e.span, if *by_ref { format!("'{n}' changes this value, so the call needs 'mut' too") } else { format!("'{n}' does not change this value, 'mut' is not needed") });
                return self.err(d);
            }
            if *by_ref {
                let p = self.place_mut(e)?;
                self.touch(e);
                if p.ty != *t { return self.mismatch(e.span, t, &p.ty.clone()); }
                let r = root_name(e).unwrap_or("").to_string();
                if names.contains(&r) { return self.conflict(e.span, &r); }
                names.push(r);
                ops.push((Operand::Copy(p.clone()), *c, true));
                outs.push(p);
                continue;
            }
            let later: Vec<&Expr> = args[i + 1..].iter().map(|a| &a.value).collect();
            let v = self.expr_as(e, t)?;
            ops.push((self.protect(e, v, &later)?.op, *c, false));
        }
        self.span = span;
        Ok(self.emit(ret, Rv::C { func: id, args: ops, ret: cret, outs }))
    }

    /// Operations only the language's own library can see
    /// A type seen as its parts in memory. In the libraries, a tuple from Rust can be used as a struct with the same parts.
    fn flat_parts(&self, t: &Ty, out: &mut Vec<Ty>) {
        match t {
            Ty::Tuple(ts) => ts.iter().for_each(|t| self.flat_parts(t, out)),
            Ty::Struct(i) if self.types.structs[*i].cases.is_none() => self.types.structs[*i].fields.iter().for_each(|f| self.flat_parts(&f.1, out)),
            t => out.push(t.clone()),
        }
    }
    fn same_parts(&self, a: &Ty, b: &Ty) -> bool {
        let (mut x, mut y) = (vec![], vec![]);
        self.flat_parts(a, &mut x);
        self.flat_parts(b, &mut y);
        x.len() == y.len() && x.iter().zip(&y).all(|(a, b)| match (a, b) {
            (Ty::List(a), Ty::List(b)) | (Ty::Opt(a), Ty::Opt(b)) => self.same_parts(a, b),
            (Ty::Res(a, e), Ty::Res(b, f)) | (Ty::Map(e, a), Ty::Map(f, b)) => self.same_parts(a, b) && self.same_parts(e, f),
            (a, b) => a == b,
        })
    }

    /// Calls a function of `src/libs`.
    fn native(&mut self, n: &'static Native, args: &[&Expr], want: Option<&Ty>, span: Span) -> R<Val> {
        if args.len() != n.params.len() { return self.err(Diag::new("E0203", span, format!("'{}' takes {} argument(s)", n.name, n.params.len()))); }
        // (a, b) in the call only groups the arguments, its parts are borrowed like the others.
        fn flat<'e, 't>(e: &'e Expr, t: &'t Ty, out: &mut Vec<(&'e Expr, &'t Ty)>) {
            match (&e.kind, t) {
                (ExprKind::Tuple(es), Ty::Tuple(ts)) if es.len() == ts.len() => es.iter().zip(ts).for_each(|(e, t)| flat(e, t, out)),
                _ => out.push((e, t)),
            }
        }
        let mut parts = vec![];
        for (a, t) in args.iter().zip(&n.params) { flat(a, t, &mut parts); }
        let exprs: Vec<&Expr> = parts.iter().map(|p| p.0).collect();
        let mut ops = vec![];
        for (i, (a, t)) in parts.iter().enumerate() {
            let v = self.expr(a, Some(t))?;
            let v = if self.same_parts(&v.ty, t) { v } else { self.coerce(v, t, a.span)? };
            ops.push(self.protect(a, v, &exprs[i + 1..])?.op);
        }
        self.span = span;
        let ret = match (want, &n.ret) {
            (Some(w), r) if self.same_parts(w, r) => w.clone(),
            (Some(w), Ty::Res(t, e)) if self.same_parts(w, t) => Ty::Res(Box::new(w.clone()), e.clone()),
            (Some(w), Ty::Opt(t)) if self.same_parts(w, t) => Ty::Opt(Box::new(w.clone())),
            (_, r) => r.clone(),
        };
        let mut call = vec![];
        if !ops.is_empty() {
            // The arguments stay with their owners, this copy is only read.
            let l = self.raw(Ty::Tuple(n.params.clone()));
            self.set_local(l, Rv::Pack(ops));
            call.push(RtArg::Ptr(Operand::Copy(whole(l, Ty::Tuple(n.params.clone())))));
        } else { call.push(RtArg::Val(Operand::Int(0))); }
        if self.types.size(&ret) != 1 { return Ok(self.rt(ret, n.name, call)); }
        let v = self.rt(Ty::Opt(Box::new(ret.clone())), n.name, call);
        Ok(self.sub(&v, 1, ret))
    }

    fn intrinsic(&mut self, n: &str, args: &[Arg], want: Option<&Ty>, span: Span) -> R<Val> {
        let map = Ty::Map(Box::new(Ty::Str), Box::new(Ty::Str));
        let named = |l: &Self, n: &str| Ty::Struct(l.struct_id(n).unwrap());
        let exprs: Vec<&Expr> = args.iter().map(|a| &a.value).collect();
        if let Some(f) = crate::native::all().iter().find(|f| n[2..] == *f.name) { return self.native(f, &exprs, want, span); }
        match n {
            "__sqrt" => { let ops = self.simple_args(&exprs, &[Ty::Float])?; Ok(self.rt(Ty::Float, "rt_sqrt", ops)) }
            "__order" => {
                let v = self.expr(exprs[0], None)?;
                let Ty::List(t) = v.ty.clone() else { unreachable!() };
                let down = self.expr_as(exprs[1], &Ty::Bool)?;
                Ok(self.rt(Ty::List(Box::new(Ty::Int)), "rt_order", vec![RtArg::Val(v.op), RtArg::Val(down.op), RtArg::Desc(*t)]))
            }
            "__arrange" => {
                let order = self.expr(exprs[1], None)?;
                let p = self.place_mut(exprs[0])?;
                let Ty::List(t) = p.ty.clone() else { unreachable!() };
                Ok(self.rt(Ty::Void, "rt_arrange", vec![RtArg::Val(Operand::Copy(p)), RtArg::Val(order.op), RtArg::Desc(*t)]))
            }
            "__process_output" => {
                let ops = self.simple_args(&exprs, &[Ty::Str, Ty::List(Box::new(Ty::Str)), Ty::Str, Ty::Str, Ty::Float])?;
                let r = named(self, "Output");
                Ok(self.rt(res(r), "rt_process_output", ops))
            }
            "__process_show" => {
                let ops = self.simple_args(&exprs, &[Ty::Str, Ty::List(Box::new(Ty::Str)), Ty::Str])?;
                Ok(self.rt(res(Ty::Int), "rt_process_show", ops))
            }
            "__process_exit" => { let ops = self.simple_args(&exprs, &[Ty::Int])?; Ok(self.rt(Ty::Void, "rt_process_exit", ops)) }
            "__trim_end" => { let ops = self.simple_args(&exprs, &[Ty::Str])?; Ok(self.rt(Ty::Str, "rt_str_trim_end", ops)) }
            "__http_serve" => {
                self.threads = true;
                let ops = self.simple_args(&exprs, &[Ty::Str, Ty::Int, Ty::Str, Ty::Fn(vec![], Box::new(Ty::Void))])?;
                Ok(self.rt(res(Ty::Void), "rt_http_serve", ops))
            }
            "__http_request" => { let r = named(self, "Request"); Ok(self.rt(r, "rt_http_request", vec![RtArg::Desc(map)])) }
            "__http_answer" => {
                let t = named(self, "Response");
                let v = self.expr_as(exprs[0], &t)?;
                let part = |l: &mut Self, off, ty| RtArg::Val(l.sub(&v, off, ty).op);
                let ops = vec![part(self, 0, Ty::Str), part(self, 3, Ty::Int), part(self, 4, map), part(self, 5, Ty::List(Box::new(Ty::Byte)))];
                Ok(self.rt(Ty::Void, "rt_http_answer", ops))
            }
            // A text, a response, or either of them with a possible error
            _ => {
                let v = self.expr(exprs[0], None)?;
                let page = named(self, "Response");
                let err = |l: &mut Self, status: i64, text: Operand| -> Rv {
                    let h = l.rt(map.clone(), "rt_map_new", vec![]);
                    let h = l.own(h, span).unwrap_or(Operand::Zero(map.clone()));
                    {
                    let d = l.rt(Ty::List(Box::new(Ty::Byte)), "rt_list_new", vec![RtArg::Val(Operand::Int(0))]);
                    let d = l.own(d, span).unwrap_or(Operand::Int(0));
                    Rv::Pack(vec![text, Operand::Int(status), h, d, Self::text("").op])
                }
                };
                let (inner, fails) = match &v.ty { Ty::Res(t, _) => ((**t).clone(), true), t => (t.clone(), false) };
                if matches!(inner, Ty::Param(_)) { return Ok(self.emit(page.clone(), Rv::Use(Operand::Zero(page)))); }
                let out = self.temp(page.clone());
                let end = self.block();
                let good = if fails {
                    let (ok, bad) = (self.block(), self.block());
                    let Operand::Copy(p) = self.place_op(&v) else { unreachable!() };
                    self.end(Term::If(Operand::Copy(Place { ty: Ty::Bool, ..p }), ok, bad));
                    self.switch(bad);
                    // The detail is only written on the server's screen, it is not sent to the other side.
                    let Ty::Res(t, et) = v.ty.clone() else { unreachable!() };
                    let e = self.sub(&v, 1 + self.types.size(&t), (*et).clone());
                    let e = if *et == Ty::Str { e } else { self.emit(Ty::Str, Rv::Format(vec![e.op], vec![*et])) };
                    self.rt(Ty::Void, "rt_http_log", vec![RtArg::Val(e.op)]);
                    let r = err(self, 500, Self::text("server error").op);
                    self.set_local(out, r);
                    self.goto(end);
                    self.switch(ok);
                    self.sub(&v, 1, inner.clone())
                } else { v };
                let op = self.own(good, span)?;
                let r = if inner == Ty::Str { err(self, 200, op) } else { Rv::Use(op) };
                self.set_local(out, r);
                self.goto(end);
                self.switch(end);
                Ok(Val { op: Operand::Copy(whole(out, page.clone())), ty: page, own: Own::Temp })
            }
        }
    }
    fn place_op(&mut self, v: &Val) -> Operand { Operand::Copy(self.place_of(v)) }

    /// The order of the values given to a generic definition. Those with a known type come first,
    /// so that ones like `none` and `[]`, which take their type from around them, can look at them.
    fn turn(&self, e: &Expr, open: &[usize]) -> i32 {
        if matches!(e.kind, ExprKind::Lambda(_)) { return 3; }
        if open.is_empty() { return 0; }
        if is_int_lit(e) { return 1; }
        let mut vague = false;
        walk(e, &mut |e| vague |= match &e.kind {
            ExprKind::None => true,
            ExprKind::List(v) => v.is_empty(),
            ExprKind::Map(v) => v.is_empty(),
            ExprKind::Field(t, _) => self.type_of_path(t).is_some_and(|i| !self.open_params(i, t).is_empty()),
            _ => false,
        });
        2 * vague as i32
    }

    /// Calls a function value.
    fn call_value(&mut self, c: &Expr, f: Val, args: &[Arg], span: Span) -> R<Val> {
        let Ty::Fn(ps, ret) = f.ty.clone() else {
            if f.ty == Ty::Bad { return Err(Reported); }
            let s = self.show(&f.ty);
            return self.err(Diag::new("E0202", c.span, format!("this is a value of type {s}, not a function")));
        };
        let what = match &c.kind { ExprKind::Name(n) if !n.starts_with('$') => n.clone(), ExprKind::Field(_, n) => n.clone(), _ => "this function".into() };
        self.no_names(args, &what, ps.len(), span)?;
        let exprs: Vec<&Expr> = args.iter().map(|a| &a.value).collect();
        let f = self.protect(c, f, &exprs)?;
        let mut ops = vec![];
        for (i, (a, t)) in exprs.iter().zip(&ps).enumerate() {
            let v = self.expr_as(a, t)?;
            ops.push(self.protect(a, v, &exprs[i + 1..])?.op);
        }
        self.span = span;
        Ok(self.emit(*ret, Rv::CallPtr { f: f.op, args: ops, arg_tys: ps }))
    }

    // ---------------------------------------------------------------- expressions

    fn expr_as(&mut self, e: &Expr, ty: &Ty) -> R<Val> {
        if self.is_query(ty) { return self.query(e, ty); }
        let v = self.expr(e, Some(ty))?;
        self.coerce(v, ty, e.span)
    }

    fn coerce(&mut self, v: Val, ty: &Ty, span: Span) -> R<Val> {
        if v.ty == *ty { return Ok(v); }
        if let Ty::Opt(t) = ty {
            if **t == v.ty {
                let op = self.own(v, span)?;
                return Ok(self.emit(ty.clone(), Rv::Pack(vec![Operand::Int(1), op])));
            }
        }
        if let Ty::Dyn(t) = ty { if self.satisfies(&v.ty, BoundKind::Trait(*t)) && v.ty != Ty::Bad { return self.to_dyn(v, *t, span); } }
        if let Ty::Opt(t) = ty { if matches!(**t, Ty::Dyn(_)) && !matches!(v.ty, Ty::Opt(_)) { let v = self.coerce(v, t, span)?; return self.coerce(v, ty, span); } }
        self.mismatch(span, ty, &v.ty.clone())
    }
    /// Puts a value into the common form of the types with this trait.
    fn to_dyn(&mut self, v: Val, t: usize, span: Span) -> R<Val> {
        let ty = v.ty.clone();
        let op = self.own(v, span)?;
        if self.mode == CodeMode::Template || self.has_param(&ty) { return Ok(self.emit(Ty::Dyn(t), Rv::Use(Operand::Zero(Ty::Dyn(t))))); }
        let cases = &mut self.types.dyns[t].cases;
        let k = cases.iter().position(|c| *c == ty).unwrap_or_else(|| { cases.push(ty.clone()); cases.len() - 1 });
        Ok(self.rt(Ty::Dyn(t), "rt_dyn_new", vec![RtArg::Val(Operand::Int(k as i64 + 1)), RtArg::Ptr(op), RtArg::Desc(ty)]))
    }

    fn constant(op: Operand, ty: Ty) -> Val { Val { op, ty, own: Own::Const } }
    fn text(s: &str) -> Val { Self::constant(Operand::Str(Box::leak(s.to_string().into_boxed_str())), Ty::Str) }

    fn expr(&mut self, e: &Expr, want: Option<&Ty>) -> R<Val> {
        let want = match want { Some(Ty::Opt(t)) if !one_row(e) && !matches!(e.kind, ExprKind::None | ExprKind::If(..) | ExprKind::Match(..) | ExprKind::Name(_) | ExprKind::Unsafe(_)) => Some(&**t), w => w };
        match &e.kind {
            ExprKind::Int(v) => {
                if want == Some(&Ty::Float) { return Ok(Self::constant(Operand::Float(*v as f64), Ty::Float)); }
                if let Some(t @ Ty::Param(_)) = want { if self.is_num(t) { return Ok(Self::constant(Operand::Zero(t.clone()), t.clone())); } }
                if want == Some(&Ty::Byte) && *v < 256 { return Ok(Self::constant(Operand::Int(*v as i64), Ty::Byte)); }
                match i64::try_from(*v) {
                    Ok(v) => Ok(Self::constant(Operand::Int(v), Ty::Int)),
                    Err(_) => self.err(Diag::new("E0001", e.span, "this number does not fit in 'int'")),
                }
            }
            ExprKind::Neg(a) => {
                if let ExprKind::Int(v) = a.kind {
                    if !matches!(want, Some(Ty::Float | Ty::Param(_))) && v <= 1 << 63 { return Ok(Self::constant(Operand::Int((v as i64).wrapping_neg()), Ty::Int)); }
                }
                let v = self.expr(a, want)?;
                match v.ty {
                    Ty::Int => { self.span = e.span; Ok(self.emit(Ty::Int, Rv::Bin(Op::Sub, Operand::Int(0), v.op))) }
                    Ty::Float => Ok(self.emit(Ty::Float, Rv::NegF(v.op))),
                    t @ Ty::Param(_) if self.is_num(&t) => Ok(self.emit(t, Rv::NegF(v.op))),
                    Ty::Bad => Err(Reported),
                    t => { let s = self.show(&t); self.err(Diag::new("E0202", e.span, format!("{s} cannot be negated"))) }
                }
            }
            ExprKind::Not(a) => { let v = self.expr_as(a, &Ty::Bool)?; Ok(self.emit(Ty::Bool, Rv::Not(v.op))) }
            ExprKind::Float(v) => Ok(Self::constant(Operand::Float(*v), Ty::Float)),
            ExprKind::Bool(v) => Ok(Self::constant(Operand::Int(*v as i64), Ty::Bool)),
            ExprKind::None => match want {
                Some(t @ Ty::Opt(_)) => Ok(Self::constant(Operand::Zero(t.clone()), t.clone())),
                Some(Ty::Bad) => Err(Reported),
                Some(t @ Ty::Res(..)) => { let s = self.show(t); self.err(Diag::new("E0202", e.span, format!("expected {s}, 'none' is not allowed here")).help(format!("'{s}' is a value or an error, never 'none'. Handle the error with 'or', for example: x or continue, or look at it with 'match'"))) }
                Some(t) => { let s = self.show(t); self.err(Diag::new("E0202", e.span, format!("expected {s}, 'none' is not allowed here")).help(format!("if it can be missing, make the type '{s}?'"))) }
                None => self.err(Diag::new("E0202", e.span, "the type of 'none' is unknown").help("write the type, for example: let x: int? = none")),
            },
            ExprKind::Str(parts) => self.interpolate(parts),
            ExprKind::Name(n) => self.name(n, e.span, want),
            ExprKind::Tuple(items) => self.tuple(items, want),
            ExprKind::List(items) if want.is_some_and(|t| t.is_set()) => {
                let Some(Ty::Map(k, _)) = want else { unreachable!() };
                let list = self.expr(&Expr { kind: ExprKind::List(items.clone()), span: e.span }, Some(&Ty::List(k.clone())))?;
                self.to_set(list, e.span)
            }
            ExprKind::List(items) => {
                if want == Some(&Ty::Bad) && items.is_empty() { return Err(Reported); }
                let want_elem = match want { Some(Ty::List(t)) => Some((**t).clone()), _ => None };
                if items.is_empty() {
                    let Some(t) = want_elem else {
                        return self.err(Diag::new("E0202", e.span, "the item type of this empty list is unknown").help("write the type, for example: let mut x: List<int> = []"));
                    };
                    return Ok(self.rt(Ty::List(Box::new(t)), "rt_list_new", vec![RtArg::Val(Operand::Int(0))]));
                }
                let mut ty = want_elem;
                // The first element may be an integer constant and the rest decimal: [1, 2.5]
                if ty.is_none() && items.iter().any(|i| matches!(&i.kind, ExprKind::Float(_))) { ty = Some(Ty::Float); }
                let mut vals = vec![];
                for (i, it) in items.iter().enumerate() {
                    let v = match &ty { Some(t) => self.expr_as(it, t)?, None => self.expr(it, None)? };
                    if v.ty == Ty::Void { return self.err(Diag::new("E0202", it.span, "this operation does not produce a value")); }
                    ty.get_or_insert(v.ty.clone());
                    let later: Vec<&Expr> = items[i + 1..].iter().collect();
                    vals.push(self.protect(it, v, &later)?);
                }
                let t = ty.unwrap();
                let list = self.rt(Ty::List(Box::new(t.clone())), "rt_list_new", vec![RtArg::Val(Operand::Int(items.len() as i64))]);
                for (v, it) in vals.into_iter().zip(items) { self.push_elem(&list, v, it.span)?; }
                Ok(list)
            }
            ExprKind::Map(items) => self.map_literal(items, want, e.span),
            ExprKind::Match(t, arms) => self.match_expr(t, arms, want, false, e.span),
            ExprKind::Bin(op, a, b) => self.binary(*op, a, b, e.span, want),
            ExprKind::Range { .. } => self.err(Diag::new("E0100", e.span, "a range can only be used in 'for', in 'list[1..3]' or with operations such as map and filter").help("to get a list: (0..5).to_list()")),
            ExprKind::Call(c, args) => self.call(e, c, args, want),
            ExprKind::Field(a, f) => {
                if self.at_cursor(f) { return self.complete_member(a); }
                if let Some(m) = self.module_of(a) {
                    let key = (m, f.clone());
                    if let Some(c) = self.const_ids.get(&key).copied() {
                        let (_, d) = self.consts[c];
                        self.check_pub(m, d.is_pub, f, d.span, e.span)?;
                        return self.constant_at(c, e.span);
                    }
                    if let Some(i) = self.fn_ids.get(&key).copied() {
                        let d = self.fns[i].decl;
                        self.check_pub(m, d.is_pub, f, d.span, e.span)?;
                        return self.fn_value(i, want, e.span);
                    }
                    let what = if self.struct_ids.contains_key(&key) { "is a type, not a value" } else { "does not exist" };
                    return self.err(Diag::new("E0200", e.span, format!("'{f}' in this file {what}")));
                }
                if let Some(s) = self.type_of_path(a) {
                    self.check_type_pub(s, a.span)?;
                    return self.make_case(s, a, f, &[], false, want, e.span);
                }
                if let ExprKind::Name(m) = &a.kind {
                    if self.lookup(m).is_none() && MODULES.contains(&&**m) {
                        self.note_builtin(m, f, e.span);
                        return self.err(Diag::new("E0200", e.span, format!("'{m}.{f}' does not exist or is not available in this version yet")));
                    }
                }
                let v = self.expr(a, None)?;
                let (off, ty) = self.field(&v.ty.clone(), f, e.span)?;
                Ok(self.sub(&v, off, ty))
            }
            ExprKind::Index(a, i) if is_range(i) => {
                let ExprKind::Range { from, to, inclusive } = &i.kind else { return self.err(Diag::new("E0100", i.span, "only a plain range can be written here").help("for example: list[1..3]")) };
                let v = self.expr(a, None)?;
                match &v.ty {
                    Ty::List(_) => {}
                    Ty::Bad => return Err(Reported),
                    Ty::Str => return self.err(Diag::new("E0202", e.span, "'[ ]' cannot be used on a string, characters can differ in length").help("text.slice(0, 5) gives the first five characters")),
                    t => { let s = self.show(t); return self.err(Diag::new("E0202", e.span, format!("{s} does not support '[ ]' with a range"))); }
                }
                if let Some(n) = self.mutated(i).into_iter().find(|n| self.alias(a, n)) { return self.conflict(i.span, &n); }
                let from = self.expr_as(from, &Ty::Int)?;
                let from = self.snapshot(from, i.span)?;
                let mut to = if matches!(to.kind, ExprKind::None) { self.emit(Ty::Int, Rv::ListLen(v.op.clone())) } else { self.expr_as(to, &Ty::Int)? };
                if *inclusive { to = self.emit(Ty::Int, Rv::Bin(Op::Add, to.op, Operand::Int(1))); }
                let Ty::List(t) = v.ty.clone() else { unreachable!() };
                let line = self.line(e.span);
                Ok(self.rt(v.ty, "rt_part", vec![RtArg::Val(v.op), RtArg::Val(from.op), RtArg::Val(to.op), RtArg::Desc(*t), line]))
            }
            ExprKind::Index(a, i) => {
                let v = self.expr(a, None)?;
                if v.ty.is_set() { return self.set_index(e.span); }
                if let Ty::Map(k, t) = v.ty.clone() {
                    if let Some(n) = self.mutated(i).into_iter().find(|n| self.alias(a, n)) { return self.conflict(i.span, &n); }
                    let key = self.expr_as(i, &k)?;
                    let p = self.map_at(v.op, key.op, v.ty, (*t).clone(), e.span);
                    return Ok(Val { op: Operand::Copy(p), ty: *t, own: Own::Borrow });
                }
                let t = match &v.ty {
                    Ty::List(t) => (**t).clone(),
                    Ty::Bad => return Err(Reported),
                    Ty::Str => return self.err(Diag::new("E0202", e.span, "'[ ]' cannot be used on a string, characters can differ in length").help("use .chars() to get the characters")),
                    t => { let s = self.show(t); return self.err(Diag::new("E0202", e.span, format!("{s} does not support '[ ]'"))); }
                };
                if let Some(n) = self.mutated(i).into_iter().find(|n| self.alias(a, n)) { return self.conflict(i.span, &n); }
                let idx = self.expr_as(i, &Ty::Int)?;
                let p = self.elem(v.op, idx.op, t.clone(), e.span);
                Ok(Val { op: Operand::Copy(p), ty: t, own: Own::Borrow })
            }
            ExprKind::Try(a) => self.try_expr(a, want, e.span),
            ExprKind::Spawn(a) => self.spawn(a, e.span),
            ExprKind::Unsafe(a) => {
                let old = std::mem::replace(&mut self.in_unsafe, true);
                let r = self.expr(a, want);
                self.in_unsafe = old;
                r
            }
            ExprKind::OrElse(a, r) => self.or_else(a, r, want, e.span),
            ExprKind::Lambda(l) => {
                let Some(Ty::Fn(ps, r)) = want else {
                    if want == Some(&Ty::Bad) { return Err(Reported); }
                    if l.params.is_empty() { return Ok(self.closure(l, vec![], None, Cap::Keep, e.span)?.0); }
                    return self.err(match want {
                        Some(t) => { let s = self.show(t); Diag::new("E0202", e.span, format!("expected {s}, found a function")) }
                        None => Diag::new("E0202", e.span, "the parameter type of this lambda is unknown").help("write its type, for example: let f: fn(int) -> int = x => x * 2"),
                    });
                };
                Ok(self.closure(l, ps.clone(), Some((**r).clone()), Cap::Keep, e.span)?.0)
            }
            ExprKind::If(..) | ExprKind::Block(_) => {
                let v = self.branches(Branch::Expr(e), want)?;
                if v.ty == Ty::Void && !self.dead { return self.err(Diag::new("E0202", e.span, "this operation does not produce a value")); }
                Ok(v)
            }
        }
    }

    fn tuple(&mut self, items: &[Expr], want: Option<&Ty>) -> R<Val> {
        let wants: Option<&Vec<Ty>> = match want { Some(Ty::Tuple(ts)) if ts.len() == items.len() => Some(ts), _ => None };
        let mut vals = vec![];
        for (i, e) in items.iter().enumerate() {
            let v = match wants { Some(ts) => self.expr_as(e, &ts[i])?, None => self.expr(e, None)? };
            if v.ty == Ty::Bad { return Err(Reported); }
            if v.ty == Ty::Void { return self.err(Diag::new("E0202", e.span, "this operation does not produce a value")); }
            let later: Vec<&Expr> = items[i + 1..].iter().collect();
            vals.push(self.protect(e, v, &later)?);
        }
        let ty = Ty::Tuple(vals.iter().map(|v| v.ty.clone()).collect());
        let mut ops = vec![];
        for (v, e) in vals.into_iter().zip(items) { ops.push(self.own(v, e.span)?); }
        Ok(self.emit(ty, Rv::Pack(ops)))
    }

    fn name(&mut self, n: &str, span: Span, want: Option<&Ty>) -> R<Val> {
        if let Some(b) = self.lookup(n).cloned() {
            if b.place.ty == Ty::Bad { return Err(Reported); }
            self.note_use(n, span, &b);
            self.touch(&Expr { kind: ExprKind::Name(n.into()), span });
            // The address of a part is kept apart from the variable the part is in.
            let own = if b.movable { Own::Var(if b.place.deref { b.root } else { b.place.local }) } else { Own::Borrow };
            return Ok(Val { ty: b.place.ty.clone(), op: Operand::Copy(b.place), own });
        }
        if let Some(c) = self.const_id(n) { return self.constant_at(c, span); }
        if self.modules[self.module].imports.contains_key(n) {
            return self.err(Diag::new("E0200", span, format!("'{n}' is a file, not a value")).help(format!("access what is inside it as {n}.name")));
        }
        if let Some(i) = self.fn_id(n) {
            // If a value is expected, the parentheses were most likely forgotten.
            if !matches!(want, None | Some(Ty::Fn(..) | Ty::Param(_) | Ty::Bad)) {
                return self.err(Diag::new("E0200", span, format!("'{n}' is a function, it needs parentheses to be called")));
            }
            return self.fn_value(i, want, span);
        }
        if self.c_ids.contains_key(&(self.module, n.to_string())) {
            return self.err(Diag::new("E0200", span, format!("'{n}' is a C function and cannot be used as a value")).help("write a function that calls it"));
        }
        if BUILTIN_FNS.contains(&n) {
            return self.err(Diag::new("E0200", span, format!("'{n}' is a function, it needs parentheses to be called")).help(format!("to pass it as a value: x => {n}(x)")));
        }
        if self.struct_id(n).is_some() {
            return self.err(Diag::new("E0200", span, format!("'{n}' is a type, not a value")).help(format!("to create a new value: {n}(...)")));
        }
        self.unknown_name(n, span)
    }

    fn note_use(&mut self, n: &str, span: Span, b: &Binding) {
        self.note(span, n, |l| format!("{}{n}: {}", if b.is_mut { "mut " } else { "" }, l.show(&b.place.ty)), Some(b.decl));
    }

    fn constant_at(&mut self, c: usize, span: Span) -> R<Val> {
        let r = self.constant_value(c);
        let d = self.consts[c].1;
        if let Ok(v) = &r {
            let (t, value) = (v.ty.clone(), d.value.span);
            self.note(span, &d.name, |l| format!("const {}: {} = {}", d.name, l.show(&t), &l.src.text[value.start as usize..value.end as usize]), Some(d.span));
        }
        r
    }

    fn constant_value(&mut self, c: usize) -> R<Val> {
        let (m, d) = self.consts[c];
        if self.const_stack.contains(&c) { return self.err(Diag::new("E0200", d.span, format!("constant '{}' depends on itself", d.name))); }
        self.const_stack.push(c);
        let r = self.isolated(m, HashMap::new(), |l| match &d.ty {
            Some(t) => { let t = l.ty(t); if t == Ty::Bad { Err(Reported) } else { l.expr_as(&d.value, &t) } }
            None => l.expr(&d.value, None),
        });
        self.const_stack.pop();
        if let Ok(v) = &r {
            // A constant is built again everywhere it is used, it cannot be a shared object.
            if self.has_handle(&v.ty, &mut vec![]) {
                let s = self.show(&v.ty);
                return self.err(Diag::new("E0202", d.span, format!("{s} cannot be a constant")).help("create it with 'let' in the main code and pass it to functions as a parameter"));
            }
        }
        r
    }

    /// Generates an expression with the names of the file it is written in, without seeing the
    /// variables around it (constants and default values).
    fn isolated(&mut self, module: usize, tmap: HashMap<String, Ty>, f: impl FnOnce(&mut Self) -> R<Val>) -> R<Val> {
        let names: Vec<_> = self.scopes.iter_mut().map(|s| std::mem::take(&mut s.names)).collect();
        let (old, map) = (std::mem::replace(&mut self.module, module), std::mem::replace(&mut self.tmap, tmap));
        let r = f(self);
        self.ctx(old, map);
        for (s, n) in self.scopes.iter_mut().zip(names) { s.names = n; }
        r
    }

    fn interpolate(&mut self, parts: &[StrPart]) -> R<Val> {
        if let [StrPart::Text(t)] = parts { return Ok(Self::text(t)); }
        let (ops, tys) = self.parts(parts)?;
        Ok(self.emit(Ty::Str, Rv::Format(ops, tys)))
    }
    fn parts(&mut self, parts: &[StrPart]) -> R<(Vec<Operand>, Vec<Ty>)> {
        let (mut ops, mut tys) = (vec![], vec![]);
        for (i, p) in parts.iter().enumerate() {
            let v = match p {
                StrPart::Text(t) => Self::text(t),
                StrPart::Expr(e) => {
                    let v = self.looking(e, None)?;
                    if v.ty == Ty::Void { return self.err(Diag::new("E0202", e.span, "this operation does not produce a value, so it cannot be printed")); }
                    let later: Vec<&Expr> = parts[i + 1..].iter().filter_map(|p| match p { StrPart::Expr(e) => Some(e), _ => None }).collect();
                    self.protect(e, v, &later)?
                }
            };
            ops.push(v.op);
            tys.push(v.ty);
        }
        Ok((ops, tys))
    }

    fn binary(&mut self, op: BinOp, a: &Expr, b: &Expr, span: Span, want: Option<&Ty>) -> R<Val> {
        if matches!(op, BinOp::And | BinOp::Or) {
            let r = self.raw(Ty::Bool);
            let v = self.expr_as(a, &Ty::Bool)?;
            self.set_local(r, Rv::Use(v.op));
            let (more, end) = (self.block(), self.block());
            let c = Operand::Copy(whole(r, Ty::Bool));
            self.end(if op == BinOp::And { Term::If(c, more, end) } else { Term::If(c, end, more) });
            self.switch(more);
            let v = self.expr_as(b, &Ty::Bool)?;
            self.set_local(r, Rv::Use(v.op));
            self.goto(end);
            self.switch(end);
            return Ok(Self::constant(Operand::Copy(whole(r, Ty::Bool)), Ty::Bool));
        }
        let arith = matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem);
        let hint = if arith && want == Some(&Ty::Float) { Some(Ty::Float) } else { None };
        let (l, r) = if is_int_lit(a) && !is_int_lit(b) {
            let r = self.expr(b, hint.as_ref())?;
            (self.expr(a, Some(&r.ty))?, r)
        } else {
            let l = if matches!(b.kind, ExprKind::None) { self.looking(a, None)? } else { self.expr(a, hint.as_ref())? };
            let l = self.protect(a, l, &[b])?;
            let t = l.ty.clone();
            (l, self.expr(b, Some(&t))?)
        };
        if l.ty == Ty::Bad || r.ty == Ty::Bad { return Err(Reported); }
        if op == BinOp::Add && (l.ty == Ty::Str || r.ty == Ty::Str) {
            return self.err(Diag::new("E0202", span, "strings are not joined with '+'").help("put the values inside a string: \"{a}{b}\""));
        }
        let r = if l.ty != r.ty {
            match (&l.ty, &r.ty) {
                (Ty::Opt(t) | Ty::Res(t, _), _) if arith || matches!(l.ty, Ty::Res(..)) => { let t = (**t).clone(); return self.mismatch(a.span, &t, &l.ty.clone()); }
                (Ty::Int, Ty::Float) => return self.mismatch(a.span, &Ty::Float, &Ty::Int),
                (Ty::Float, Ty::Int) => return self.mismatch(b.span, &Ty::Float, &Ty::Int),
                (Ty::Opt(_), _) if !arith => self.coerce(r, &l.ty.clone(), b.span)?,
                _ => return self.mismatch(b.span, &l.ty.clone(), &r.ty.clone()),
            }
        } else { r };
        self.span = span;
        let o = match op {
            BinOp::Add => Op::Add, BinOp::Sub => Op::Sub, BinOp::Mul => Op::Mul, BinOp::Div => Op::Div, BinOp::Rem => Op::Rem,
            BinOp::Eq => Op::Eq, BinOp::Ne => Op::Ne, BinOp::Lt => Op::Lt, BinOp::Le => Op::Le, BinOp::Gt => Op::Gt, BinOp::Ge => Op::Ge,
            _ => unreachable!(),
        };
        let num = self.is_num(&l.ty);
        if let (Ty::Fn(..) | Ty::Handle(..), true) = (&l.ty, matches!(op, BinOp::Eq | BinOp::Ne)) {
            let s = if matches!(l.ty, Ty::Fn(..)) { "functions".to_string() } else { format!("{} values", self.show(&l.ty)) };
            return self.err(Diag::new("E0202", span, format!("{s} cannot be compared")));
        }
        if arith && num {
            let t = l.ty.clone();
            if op == BinOp::Rem && t == Ty::Float { return Ok(self.rt(Ty::Float, "rt_fmod", vec![RtArg::Val(l.op), RtArg::Val(r.op)])); }
            return Ok(self.emit(t, Rv::Bin(o, l.op, r.op)));
        }
        if matches!(op, BinOp::Eq | BinOp::Ne) {
            if num || matches!(l.ty, Ty::Bool | Ty::Byte) { return Ok(self.emit(Ty::Bool, Rv::Bin(o, l.op, r.op))); }
            let t = l.ty.clone();
            let v = self.emit(Ty::Bool, Rv::Eq(l.op, r.op, t));
            return Ok(if op == BinOp::Eq { v } else { self.emit(Ty::Bool, Rv::Not(v.op)) });
        }
        if !arith && num { return Ok(self.emit(Ty::Bool, Rv::Bin(o, l.op, r.op))); }
        if !arith && l.ty == Ty::Str {
            let c = self.rt(Ty::Int, "rt_str_cmp", vec![RtArg::Val(l.op), RtArg::Val(r.op)]);
            return Ok(self.emit(Ty::Bool, Rv::Bin(o, c.op, Operand::Int(0))));
        }
        if !arith && self.satisfies(&l.ty, BoundKind::Ord) { return Ok(self.emit(Ty::Bool, Rv::Bin(o, l.op, r.op))); }
        let s = self.show(&l.ty);
        let d = Diag::new("E0202", span, format!("{s} does not support this operation"));
        self.err(if !matches!(l.ty, Ty::Param(_)) { d } else if arith { d.help(format!("if only numbers will be used, add a bound: <{s}: Num>")) } else { d.help(format!("if only types that can be sorted will be used, add a bound: <{s}: Ord>")) })
    }

    fn try_expr(&mut self, a: &Expr, want: Option<&Ty>, span: Span) -> R<Val> {
        let v = self.expr_res(a, want)?;
        let (t, err) = match &v.ty {
            Ty::Opt(t) => ((**t).clone(), None),
            Ty::Res(t, e) => ((**t).clone(), Some((**e).clone())),
            Ty::Bad => return Err(Reported),
            t => { let s = self.show(t); return self.err(Diag::new("E0207", span, format!("'?' is not needed here, the value is always {s}")).fix(Span { start: span.end - 1, end: span.end }, "")); }
        };
        let v = self.unwrapable(v, a.span)?;
        let tag = self.sub(&v, 0, Ty::Bool);
        let (good, bad) = (self.block(), self.block());
        self.end(Term::If(tag.op, good, bad));
        self.switch(bad);
        let was_dead = self.dead;
        match (self.ret.around().clone(), err) {
            (RetCtx::Script, Some(et)) => {
                let e = self.sub(&v, 1 + self.types.size(&t), et);
                self.script_fail(e, span);
            }
            (RetCtx::Script, None) => self.script_fail(Self::text("the expected value is missing"), span),
            (RetCtx::Fn(Ty::Res(rt, re)), Some(et)) => {
                let e = self.sub(&v, 1 + self.types.size(&t), et.clone());
                let op = if et == *re { self.own(e, span)? } else if *re == Ty::Str {
                    // Any error can be passed to a function that wants text, it is converted to text.
                    let s = self.emit(Ty::Str, Rv::Format(vec![e.op], vec![et]));
                    self.own(s, span)?
                } else {
                    let (a, b) = (self.show(&et), self.show(&re));
                    return self.err(Diag::new("E0207", span, format!("this operation fails with {a}, but the function fails with {b}")).help("handle it with 'match' and turn it into your own error in the err(e) arm"));
                };
                self.return_op(Rv::Pack(vec![Operand::Int(0), Operand::Zero(*rt), op]));
            }
            (RetCtx::Fn(rt @ Ty::Opt(_)), None) => self.return_op(Rv::Use(Operand::Zero(rt))),
            (RetCtx::Fn(rt), err) => {
                let s = self.show(&rt);
                let d = Diag::new("E0207", span, if err.is_some() { "this error cannot be passed on, the function does not return errors" } else { "a missing value cannot be passed on, the function's return type is not 'T?'" });
                return self.err(match (err.is_some(), &rt) {
                    (true, Ty::Void) => d.help("make the return type 'void!' or give a fallback with 'or'"),
                    (true, _) => d.help(format!("make the return type '{s}!' or give a fallback with 'or'")),
                    (false, Ty::Res(..)) => d.help("turn the missing value into an error: ... or fail \"reason\""),
                    _ => d.help("give a fallback with 'or'"),
                });
            }
            (RetCtx::Infer(_), _) => return self.untyped_closure(span, "?"),
            (RetCtx::Lambda { .. }, _) => unreachable!(),
        }
        self.dead = was_dead;
        self.switch(good);
        Ok(self.sub(&v, 1, t))
    }

    /// If a value that cannot be copied will be taken out, the whole variable is moved.
    fn unwrapable(&mut self, v: Val, span: Span) -> R<Val> {
        if matches!(v.own, Own::Var(_)) && !self.types.copyable(&v.ty) {
            let ty = v.ty.clone();
            let op = self.own(v, span)?;
            return Ok(self.emit(ty, Rv::Use(op)));
        }
        Ok(v)
    }

    /// The expression under `?` and `or`. The expected type only helps calls such as json.parse.
    fn expr_res(&mut self, a: &Expr, want: Option<&Ty>) -> R<Val> {
        match (&a.kind, want) {
            (ExprKind::Call(..), Some(t)) => self.looking(a, Some(&res(t.clone()))),
            _ => self.looking(a, None),
        }
    }

    fn or_else(&mut self, a: &Expr, r: &OrRhs, want: Option<&Ty>, span: Span) -> R<Val> {
        let v = self.expr_res(a, want)?;
        let t = match &v.ty {
            Ty::Opt(t) | Ty::Res(t, _) => (**t).clone(),
            Ty::Bad => return Err(Reported),
            Ty::Bool => return self.err(Diag::new("E0202", span, "'or' is for values that can be missing or fail").help("use '||' for logical 'or'")),
            t => { let s = self.show(t); return self.err(Diag::new("E0202", span, format!("'or' is not needed here, the value is always {s}"))); }
        };
        if self.looked.contains_key(&a.span) {
            // The other side leaves, so the item can stay where it is.
            let tag = self.sub(&v, 0, Ty::Bool);
            let (good, bad) = (self.block(), self.block());
            self.end(Term::If(tag.op, good, bad));
            self.switch(bad);
            let was_dead = std::mem::replace(&mut self.dead, false);
            match r {
                OrRhs::Expr(e) => { self.branches(Branch::Expr(e), Some(t.seen()))?; if !self.dead { return self.stays(&t, a.span); } }
                OrRhs::Jump(s) => self.stmt_inner(s)?,
            }
            self.end(Term::Unreachable);
            self.dead = was_dead;
            self.switch(good);
            let root = self.root_of(a);
            self.looked.insert(span, root);
            return Ok(self.sub(&v, 1, t));
        }
        let v = self.unwrapable(v, a.span)?;
        let result = self.temp(t.clone());
        let tag = self.sub(&v, 0, Ty::Bool);
        let (good, bad, end) = (self.block(), self.block(), self.block());
        self.end(Term::If(tag.op, good, bad));
        self.switch(good);
        let inner = self.sub(&v, 1, t.clone());
        let op = self.own(inner, a.span)?;
        self.set_local(result, Rv::Use(op));
        self.goto(end);
        self.switch(bad);
        let was_dead = self.dead;
        match r {
            OrRhs::Expr(e) => {
                self.dead = false;
                let v = self.branches(Branch::Expr(e), Some(&t))?;
                // A block that leaves, or `stop`, gives no value.
                if !self.dead {
                    if v.ty == Ty::Void && t != Ty::Void {
                        let s = self.show(&t);
                        return self.err(Diag::new("E0202", e.span, format!("expected {s} after 'or', this gives no value"))
                            .help("in a block after 'or', the last line is the value, or it leaves with 'return', 'break', 'continue' or 'fail'"));
                    }
                    let v = self.coerce(v, &t, e.span)?;
                    let op = self.own(v, e.span)?;
                    self.set_local(result, Rv::Use(op));
                }
                self.goto(end);
            }
            OrRhs::Jump(s) => { self.stmt_inner(s)?; self.goto(end); }
        }
        self.dead = was_dead;
        self.switch(end);
        let own = if self.has_heap(&t) { Own::Temp } else { Own::Const };
        Ok(Val { op: Operand::Copy(whole(result, t.clone())), ty: t, own })
    }

    fn push_elem(&mut self, list: &Val, v: Val, span: Span) -> R<()> {
        let t = v.ty.clone();
        let op = self.own(v, span)?;
        self.rt(Ty::Void, "rt_push", vec![RtArg::Val(list.op.clone()), RtArg::Ptr(op), RtArg::Desc(t)]);
        Ok(())
    }

    // ---------------------------------------------------------------- calls

    fn no_names(&mut self, args: &[Arg], what: &str, n: usize, span: Span) -> R<()> {
        for a in args {
            if a.is_mut { return self.err(Diag::new("E0203", a.value.span, format!("'{what}' has no parameter that changes a value, 'mut' is not allowed"))); }
            if a.name.is_some() { return self.err(Diag::new("E0203", a.value.span, format!("'{what}' takes no named arguments"))); }
        }
        if args.len() != n { return self.err(Diag::new("E0203", span, format!("'{what}' takes {n} argument(s), but got {}", args.len()))); }
        Ok(())
    }

    fn call(&mut self, e: &Expr, c: &Expr, args: &[Arg], want: Option<&Ty>) -> R<Val> {
        match &c.kind {
            ExprKind::Name(n) => {
                if self.lookup(n).is_some() {
                    let f = self.name(n, c.span, None)?;
                    if !matches!(f.ty, Ty::Fn(..)) { return self.err(Diag::new("E0202", c.span, format!("'{n}' is not a function"))); }
                    return self.call_value(c, f, args, e.span);
                }
                if let Some(i) = self.fn_id(n) { return self.call_user(i, vec![], None, args, want, e.span, n); }
                if let Some(i) = self.type_of_path(c) { return self.construct(i, c, args, want, e.span); }
                if self.const_id(n).is_some() {
                    let f = self.name(n, c.span, None)?;
                    return self.call_value(c, f, args, e.span);
                }
                if let Some(i) = self.c_ids.get(&(self.module, n.clone())).copied() { return self.c_call(i, n, args, e.span); }
                if n == "Set" {
                    self.no_names(args, n, 1, e.span)?;
                    let list = match want { Some(Ty::Map(k, v)) if **v == Ty::Void => Some(Ty::List(k.clone())), _ => None };
                    let v = self.expr(&args[0].value, list.as_ref())?;
                    return self.to_set(v, args[0].value.span);
                }
                if HANDLES.contains(&&**n) { self.note_builtin("", n, c.span); return self.new_handle(n, args, want, e.span); }
                if n == "$param" { return self.data_call("json", n, args, want, e.span); }
                if n.starts_with("__") && self.modules[self.module].std { return self.intrinsic(n, args, want, e.span); }
                self.builtin(n, args, e.span, c.span)
            }
            ExprKind::Field(o, m) => {
                if self.at_cursor(m) { return self.complete_member(o); }
                if let ExprKind::Name(n) = &o.kind {
                    let own = self.lookup(n).is_none() && self.const_id(n).is_none() && self.module_of(o).is_none_or(|k| self.modules[k].std);
                    if own && TYPED.iter().any(|(t, fs)| t == n && fs.contains(&&**m)) { return self.module_call(n, m, args, want, e.span); }
                }
                if let Some(k) = self.module_of(o) {
                    let key = (k, m.clone());
                    if let Some(i) = self.fn_ids.get(&key).copied() {
                        let d = self.fns[i].decl;
                        self.check_pub(k, d.is_pub, m, d.span, c.span)?;
                        if self.modules[k].std {
                            let name = root_name(o).unwrap_or("");
                            if self.modules[self.module].denied.contains(&name) { return self.err(Diag::new("E0215", c.span, format!("this package has no permission to use '{name}'"))); }
                            // A pattern written in the code is checked while compiling.
                            if let ("re", Some(ExprKind::Str(ps))) = (name, args.first().map(|a| &a.value.kind)) {
                                if let (true, [StrPart::Text(t)]) = (m != "check" && m != "escape", ps.as_slice()) {
                                    if let Err(e) = crate::libs::re::compile(t) { return self.err(Diag::new("E0216", args[0].value.span, format!("invalid pattern: {e}")).help("patterns are easier to write as r\"...\", '\\' and '{' stay as they are in it")); }
                                }
                            }
                            if let Some(v) = self.direct(name, m, args, e.span) { self.note(c.span, m, |l| l.fn_text(i), Some(self.fns[i].decl.span)); return v; }
                        }
                        return self.call_user(i, vec![], None, args, want, e.span, m);
                    }
                    if let Some(i) = self.struct_ids.get(&key).copied() {
                        self.check_type_pub(i, c.span)?;
                        return self.construct(i, c, args, want, e.span);
                    }
                    let opts = self.fn_ids.keys().filter(|x| x.0 == k).map(|x| x.1.clone()).collect::<Vec<_>>();
                    let d = Diag::new("E0200", c.span, format!("'{}' has no function named '{m}'", root_name(o).unwrap_or("")));
                    let s = self.suggest(m, opts.into_iter());
                    return self.err(match s { Some(s) => d.help(format!("did you mean: {s}")), None => d });
                }
                if let Some(s) = self.type_of_path(o) {
                    self.check_type_pub(s, o.span)?;
                    let Some(i) = self.find_method(&Ty::Struct(s), m) else { return self.make_case(s, o, m, args, true, want, e.span) };
                    if self.sigs[i].has_self {
                        let n = self.types.structs[s].name.clone();
                        return self.err(Diag::new("E0203", e.span, format!("'{m}' is called on a value of type {n}")));
                    }
                    let open = self.open_params(s, o);
                    return self.call_user(i, open, None, args, want, e.span, m);
                }
                if let ExprKind::Name(n) = &o.kind {
                    if self.lookup(n).is_none() && MODULES.contains(&&**n) { return self.module_call(n, m, args, want, e.span); }
                }
                self.method(e, o, m, args, want)
            }
            _ => { let f = self.expr(c, None)?; self.call_value(c, f, args, e.span) }
        }
    }

    /// `sopen`: in a `Type.function(...)` call, the parameters of the type to be found.
    #[allow(clippy::too_many_arguments)]
    fn call_user(&mut self, id: usize, sopen: Vec<usize>, recv: Option<&Expr>, args: &[Arg], want: Option<&Ty>, span: Span, name: &str) -> R<Val> {
        let params = self.sigs[id].params.clone();
        let ret = self.sigs[id].ret.clone();
        self.note(span, name, |l| l.fn_text(id), Some(self.fns[id].decl.span));
        self.complete_params(args, |l| params.iter().map(|p| (p.name.clone(), l.show(&p.ty))).collect());
        // In source order (parameter, expression, is `mut` written)
        let mut given: Vec<(usize, &Expr, bool)> = vec![];
        if let Some(r) = recv { given.push((0, r, params[0].mode == Mode::Mut)); }
        let first = recv.is_some() as usize;
        for (i, a) in args.iter().enumerate() {
            let k = match &a.name {
                Some(n) => match params.iter().position(|p| p.name == *n) {
                    Some(k) => k,
                    None => {
                        let opts: Vec<String> = params[first..].iter().map(|p| p.name.clone()).collect();
                        let d = Diag::new("E0203", a.value.span, format!("function '{name}' has no parameter '{n}'"));
                        let s = self.suggest(n, opts.into_iter());
                        return self.err(match s { Some(s) => d.help(format!("did you mean: {s}")), None => d });
                    }
                },
                None if args[..i].iter().any(|a| a.name.is_some()) => return self.err(Diag::new("E0203", a.value.span, "arguments without names must come before named ones")),
                None => first + i,
            };
            if k >= params.len() {
                return self.err(Diag::new("E0203", a.value.span, format!("'{name}' takes {} argument(s), but got {}", params.len() - first, args.len())));
            }
            if given.iter().any(|g| g.0 == k) { return self.err(Diag::new("E0203", a.value.span, format!("'{}' is given twice", params[k].name))); }
            given.push((k, &a.value, a.is_mut));
        }
        for (k, p) in params.iter().enumerate() {
            if p.default.is_none() && !given.iter().any(|g| g.0 == k) {
                let s = self.show(&p.ty);
                return self.err(Diag::new("E0203", span, format!("'{name}' is missing '{}' ({s})", p.name)));
            }
        }
        if params.iter().any(|p| p.ty == Ty::Bad) || ret == Ty::Bad { return Err(Reported); }

        let open: Vec<usize> = sopen.iter().chain(&self.fns[id].open).copied().collect();
        let (mut map, mut hint) = (HashMap::new(), HashMap::new());
        if let Some(w) = want { self.unify(&ret, w, &open, &mut hint); }
        // Type parameters are set first by values of known type, and short functions are generated
        // last. Those that live during the call come after the other values are ready.
        let is_lent = |g: &(usize, &Expr, bool)| params[g.0].lent && matches!(g.1.kind, ExprKind::Lambda(_));
        let mut order = given.clone();
        order.sort_by_key(|g| if is_lent(g) { 4 } else { self.turn(g.1, &open) });

        enum Slot { V(Val, Span), M(Place) }
        let mut slots: Vec<Option<Slot>> = params.iter().map(|_| None).collect();
        let mut done: Vec<&Expr> = vec![];
        let muts: Vec<String> = given.iter().filter(|g| params[g.0].mode == Mode::Mut).filter_map(|g| root_name(g.1).map(String::from)).collect();
        // The variables this call takes over
        let taken: Vec<(usize, String)> = given.iter().filter(|g| params[g.0].mode == Mode::Take).filter_map(|g| {
            let ExprKind::Name(n) = &g.1.kind else { return None };
            self.lookup(n).is_some_and(|b| !self.types.copyable(&b.place.ty)).then(|| (g.0, n.clone()))
        }).collect();
        for (i, (k, e, is_mut)) in order.iter().enumerate() {
            let p = &params[*k];
            let others: Vec<&(usize, &Expr, bool)> = given.iter().filter(|g| g.0 != *k).collect();
            let later: Vec<&Expr> = order[i + 1..].iter().map(|g| g.1).collect();
            if p.mode == Mode::Mut {
                if !is_mut {
                    return self.err(Diag::new("E0203", e.span, format!("'{name}' changes this value, so the call needs 'mut' too"))
                        .fix(Span { start: e.span.start, end: e.span.start }, "mut "));
                }
                let place = self.place_mut(e)?;
                self.touch(e);
                self.unify(&p.ty, &place.ty, &open, &mut map);
                let t = self.subst(&p.ty, &open, &map).unwrap_or(p.ty.clone());
                if place.ty != t { return self.mismatch(e.span, &t, &place.ty.clone()); }
                if let Some(n) = root_name(e) {
                    let clash = done.iter().any(|d| self.alias(d, n))
                        || others.iter().any(|g| self.mutated(g.1).iter().any(|m| self.alias(e, m)) || is_lent(g) && self.alias(g.1, n));
                    if clash { let n = n.to_string(); return self.conflict(e.span, &n); }
                    done.push(e);
                }
                slots[*k] = Some(Slot::M(place));
                continue;
            }
            if *is_mut && recv.map(|r| !std::ptr::eq(r, *e)).unwrap_or(true) {
                return self.err(Diag::new("E0203", e.span, format!("'{name}' does not change this value, 'mut' is not needed")));
            }
            if is_lent(&order[i]) {
                // What one changes, the other cannot see.
                if let Some(n) = self.mutated(e).into_iter().find(|n| others.iter().any(|g| is_lent(g) && self.alias(g.1, n))) { return self.conflict(e.span, &n); }
                continue;
            }
            let v = self.arg_value(e, &p.ty, &open, &mut map, &hint)?;
            if let (Ty::Fn(..), Operand::Copy(at), false) = (&v.ty, &v.op, p.lent) { if self.is_lent(at) { return self.keeps_lent(e.span); } }
            let v = self.protect(e, v, &later)?;
            // If a variable changed in the same call is also read, copy it first.
            // The same goes for a value inside a variable that is taken over, the function may clean it up first.
            let inside = matches!(&v.op, Operand::Copy(p) if p.deref);
            let gone = taken.iter().filter(|t| inside && t.0 != *k).map(|t| &t.1);
            let v = match muts.iter().chain(gone).find(|n| self.alias(e, n)) {
                Some(n) if v.own != Own::Temp && self.has_heap(&v.ty) => {
                    if !self.types.copyable(&v.ty) { return self.conflict(e.span, n); }
                    self.snapshot(v, e.span)?
                }
                _ => v,
            };
            slots[*k] = Some(Slot::V(v, e.span));
        }
        let mut ops: Vec<Option<Operand>> = vec![];
        let mut outs = vec![];
        for (p, s) in params.iter().zip(slots) {
            ops.push(match s {
                Some(Slot::M(place)) => { outs.push(place.clone()); Some(Operand::Copy(place)) }
                Some(Slot::V(v, sp)) if p.mode == Mode::Take => Some(self.own(v, sp)?),
                Some(Slot::V(v, _)) => Some(v.op),
                None => None,
            });
        }
        let mut backs = vec![];
        for g in order.iter().filter(|g| is_lent(g)) {
            let (ExprKind::Lambda(l), Ty::Fn(ps, r)) = (&g.1.kind, &params[g.0].ty) else { unreachable!() };
            let (ps, r) = self.lambda_types(ps, r, &open, &map, &hint, g.1.span)?;
            let (v, back) = self.closure(l, ps, r, Cap::Lent, g.1.span)?;
            let v = self.bind_params(v, &params[g.0].ty, &open, &mut map, g.1.span)?;
            let Operand::Copy(f) = &v.op else { unreachable!() };
            backs.push((f.local, back));
            ops[g.0] = Some(v.op);
        }
        let target = if open.is_empty() { id } else {
            let found = self.solve(&open, &map, &hint, span)?;
            let (st, ft) = found.split_at(sopen.len());
            let mut t = id;
            if let (Some(Ty::Struct(s)), false) = (self.fns[id].owner.clone(), st.is_empty()) {
                let own = self.instantiate(self.structs[s].template, st.to_vec());
                let n = self.fns[id].decl.name.clone();
                match self.find_method(&own, &n) { Some(i) => t = i, None => return Err(Reported) }
            }
            if ft.is_empty() { t } else { self.instantiate_fn(t, ft.to_vec()) }
        };
        let mut all = vec![];
        for (k, (op, p)) in ops.into_iter().zip(&params).enumerate() {
            all.push(match op {
                Some(op) => op,
                None => {
                    let (d, t) = (p.default.clone().unwrap(), self.sigs[target].params[k].ty.clone());
                    let (module, tmap) = (self.fns[target].module, self.fns[target].tmap.clone());
                    let v = self.isolated(module, tmap, |l| l.expr_as(&d, &t))?;
                    if p.mode == Mode::Take { self.own(v, span)? } else { v.op }
                }
            });
        }
        let ret = self.sigs[target].ret.clone();
        if ret == Ty::Bad { return Err(Reported); }
        self.span = span;
        let func = self.use_fn(target);
        let r = self.emit(ret, Rv::Call { func, args: all, outs });
        for (f, back) in backs {
            for (place, off) in back {
                self.mark(&place);
                let from = Place { local: f, deref: true, off, ty: place.ty.clone() };
                self.set(place, Rv::Use(Operand::Copy(from)));
            }
        }
        Ok(r)
    }

    /// The value as it is stored in a field of type `t`
    fn kept(&mut self, op: Operand, t: &Ty) -> Operand {
        let Ty::Box(inner) = t else { return op };
        let l = self.raw(t.clone());
        self.set_local(l, Rv::Rt("rt_box_new", vec![RtArg::Ptr(op), RtArg::Desc((**inner).clone())]));
        Operand::Move(whole(l, t.clone()))
    }
    /// The fields with the types a program sees
    fn seen(fs: &[(String, Ty)]) -> Vec<(String, Ty)> { fs.iter().map(|(n, t)| (n.clone(), t.seen().clone())).collect() }

    fn construct(&mut self, id: usize, path: &Expr, args: &[Arg], want: Option<&Ty>, span: Span) -> R<Val> {
        let fields = Self::seen(&self.types.structs[id].fields);
        let sname = self.types.structs[id].name.clone();
        self.note(span, &sname, |l| l.type_text(id), Some(self.structs[id].decl.span));
        self.complete_params(args, |l| fields.iter().map(|(n, t)| (n.clone(), l.show(t))).collect());
        if let Some(cs) = &self.types.structs[id].cases {
            let h = format!("for example: {sname}.{}", cs[0].name);
            return self.err(Diag::new("E0203", span, format!("{sname} is an enum, the case must be written")).help(h));
        }
        let open = self.open_params(id, path);
        let (mut map, mut hint) = (HashMap::new(), HashMap::new());
        if let Some(w) = want { self.unify(&Ty::Struct(id), w, &open, &mut hint); }
        let mut at: Vec<(usize, &Expr)> = vec![];
        for (i, a) in args.iter().enumerate() {
            if a.is_mut { return self.err(Diag::new("E0203", a.value.span, "'mut' is not written when giving a field")); }
            let Some(n) = &a.name else {
                let d = Diag::new("E0203", a.value.span, "fields are given by name");
                return self.err(match fields.get(i) {
                    Some((f, _)) => d.fix(Span { start: a.value.span.start, end: a.value.span.start }, format!("{f}: ")).help(format!("for example: {sname}({f}: ...)")),
                    None => d,
                });
            };
            let Some(k) = fields.iter().position(|(f, _)| f == n) else {
                let s = self.suggest(n, fields.iter().map(|f| f.0.clone()));
                let d = Diag::new("E0200", a.value.span, format!("{sname} has no field '{n}'"));
                return self.err(match s { Some(s) => d.help(format!("did you mean: {s}")), None => d });
            };
            if at.iter().any(|a| a.0 == k) { return self.err(Diag::new("E0203", a.value.span, format!("'{n}' is given twice"))); }
            at.push((k, &a.value));
        }
        let vals = self.field_values(at, &fields, &open, &mut map, &hint)?;
        let decl = self.structs[id].decl;
        for (k, v) in vals.iter().enumerate() {
            if v.is_some() || decl.fields[k].default.is_some() { continue; }
            let t = self.show(&fields[k].1);
            return self.err(Diag::new("E0203", span, format!("{sname} is missing '{}' ({t})", fields[k].0)));
        }
        let id = self.filled(id, &open, &map, &hint, span)?;
        let (module, tmap, fields) = (self.structs[id].module, self.structs[id].tmap.clone(), self.types.structs[id].fields.clone());
        let mut ops = vec![];
        for (k, v) in vals.into_iter().enumerate() {
            let (v, sp) = match v {
                Some(v) => v,
                None => (self.isolated(module, tmap.clone(), |l| l.expr_as(decl.fields[k].default.as_ref().unwrap(), fields[k].1.seen()))?, span),
            };
            let op = self.own(v, sp)?;
            ops.push(self.kept(op, &fields[k].1));
        }
        self.span = span;
        Ok(self.emit(Ty::Struct(id), Rv::Pack(ops)))
    }

    /// The values given to the fields, in field order. `at`: (field, expression)
    #[allow(clippy::type_complexity)]
    fn field_values(&mut self, mut at: Vec<(usize, &Expr)>, fields: &[(String, Ty)], open: &[usize], map: &mut HashMap<usize, Ty>, hint: &HashMap<usize, Ty>) -> R<Vec<Option<(Val, Span)>>> {
        let mut vals: Vec<Option<(Val, Span)>> = fields.iter().map(|_| None).collect();
        at.sort_by_key(|a| self.turn(a.1, open));
        for (i, (k, e)) in at.iter().enumerate() {
            let v = self.arg_value(e, &fields[*k].1, open, map, hint)?;
            let later: Vec<&Expr> = at[i + 1..].iter().map(|a| a.1).collect();
            vals[*k] = Some((self.protect(e, v, &later)?, e.span));
        }
        Ok(vals)
    }

    /// The type with its parameters found
    fn filled(&mut self, id: usize, open: &[usize], map: &HashMap<usize, Ty>, hint: &HashMap<usize, Ty>, span: Span) -> R<usize> {
        if open.is_empty() { return Ok(id); }
        let args = self.solve(open, map, hint, span)?;
        match self.instantiate(id, args) { Ty::Struct(i) => Ok(i), _ => Err(Reported) }
    }

    fn builtin(&mut self, n: &str, args: &[Arg], span: Span, name_span: Span) -> R<Val> {
        if !BUILTIN_FNS.contains(&n) {
            return match n {
                "str" | "string" => self.err(Diag::new("E0200", name_span, format!("there is no conversion '{n}(...)'")).help("put the value inside a string: \"{x}\"")),
                "len" => self.err(Diag::new("E0200", name_span, "'len' is not a function").help("write x.len()")),
                "println" => self.err(Diag::new("E0200", name_span, "'println' is not defined").help("'print' ends the line itself").fix(name_span, "print")),
                _ => self.unknown_name(n, name_span),
            };
        }
        self.note_builtin("", n, name_span);
        if n == "print" && args.len() > 1 {
            return self.err(Diag::new("E0203", span, "'print' takes one value").help("put several values in a string: print(\"{a} {b}\")"));
        }
        if n == "input" {
            self.no_names(args, n, args.len().min(1), span)?;
            let none = Expr { kind: ExprKind::Str(vec![]), span };
            let f = crate::native::all().iter().find(|f| f.name == "console_ask").unwrap();
            return self.native(f, &[args.first().map_or(&none, |a| &a.value)], None, span);
        }
        self.no_names(args, n, 1, span)?;
        let a = &args[0].value;
        let line = self.line(span);
        match n {
            "print" => {
                let v = self.looking(a, None)?;
                if v.ty == Ty::Void { return self.err(Diag::new("E0202", a.span, "this operation does not produce a value, so it cannot be printed")); }
                let v = if v.ty == Ty::Str { v } else { self.emit(Ty::Str, Rv::Format(vec![v.op], vec![v.ty])) };
                Ok(self.rt(Ty::Void, "rt_print", vec![RtArg::Val(v.op)]))
            }
            "stop" => {
                let v = self.expr_as(a, &Ty::Str)?;
                let r = self.rt(Ty::Void, "rt_stop", vec![RtArg::Val(v.op), line]);
                self.diverge();
                Ok(r)
            }
            "assert" => {
                let v = self.expr_as(a, &Ty::Bool)?;
                Ok(self.rt(Ty::Void, "rt_assert", vec![RtArg::Val(v.op), line]))
            }
            _ => {
                let v = self.expr(a, None)?;
                match (n, &v.ty) {
                    (_, Ty::Bad) => Err(Reported),
                    ("int", Ty::Int) | ("float", Ty::Float) | ("byte", Ty::Byte) => Ok(v),
                    ("int", Ty::Byte) => Ok(self.emit(Ty::Int, Rv::Use(v.op))),
                    ("byte", Ty::Int) => Ok(self.rt(Ty::Byte, "rt_to_byte", vec![RtArg::Val(v.op), line])),
                    ("byte", Ty::Str) => self.err(Diag::new("E0202", span, "a string is not one byte").help("for the bytes of a string: text.to_bytes()")),
                    ("int", Ty::Float) => Ok(self.rt(Ty::Int, "rt_float_to_int", vec![RtArg::Val(v.op), line])),
                    ("int", t @ Ty::Param(_)) if self.is_num(t) => Ok(self.emit(Ty::Int, Rv::IntToFloat(v.op))),
                    ("float", t @ Ty::Param(_)) if self.is_num(t) => Ok(self.emit(Ty::Float, Rv::IntToFloat(v.op))),
                    ("float", Ty::Int) => Ok(self.emit(Ty::Float, Rv::IntToFloat(v.op))),
                    (_, Ty::Str) => self.err(Diag::new("E0202", span, format!("a string is not converted with '{n}(...)', because it can fail")).help(format!("use x.to_{n}()"))),
                    (_, t) => { let s = self.show(t); self.err(Diag::new("E0202", span, format!("{s} cannot be converted to a number"))) }
                }
            }
        }
    }

    fn module_call(&mut self, m: &str, f: &str, args: &[Arg], want: Option<&Ty>, span: Span) -> R<Val> {
        self.note_builtin(m, f, span);
        if self.modules[self.module].denied.contains(&m) { return self.err(Diag::new("E0215", span, format!("this package has no permission to use '{m}'"))); }
        if m == "cli" { return self.cli_call(f, args, want, span); }
        self.data_call(m, f, args, want, span)
    }

    /// Small functions of the libraries that are worth calling without a step in between
    fn direct(&mut self, m: &str, f: &str, args: &[Arg], span: Span) -> Option<R<Val>> {
        if args.iter().any(|a| a.name.is_some()) { return None; }
        let (rt, params, ret): (&'static str, &[Ty], Ty) = match (m, f, args.len()) {
            ("math", "sqrt", 1) => ("rt_sqrt", &[Ty::Float], Ty::Float),
            ("random", "int", 2) => ("rt_random_int", &[Ty::Int, Ty::Int], Ty::Int),
            _ => return None,
        };
        let exprs: Vec<&Expr> = args.iter().map(|a| &a.value).collect();
        let mut ops = match self.simple_args(&exprs, params) { Ok(o) => o, Err(e) => return Some(Err(e)) };
        if rt == "rt_random_int" { ops.push(self.line(span)); }
        self.span = span;
        Some(Ok(self.rt(ret, rt, ops)))
    }

    fn simple_args(&mut self, args: &[&Expr], tys: &[Ty]) -> R<Vec<RtArg>> {
        let mut out = vec![];
        for (i, (a, t)) in args.iter().zip(tys).enumerate() {
            let v = self.expr_as(a, t)?;
            out.push(RtArg::Val(self.protect(a, v, &args[i + 1..])?.op));
        }
        Ok(out)
    }

    // ---------------------------------------------------------------- methods

    fn method(&mut self, e: &Expr, o: &Expr, m: &str, args: &[Arg], want: Option<&Ty>) -> R<Val> {
        let span = e.span;
        let st = self.static_ty(o);
        if self.ide.is_some() && !matches!(st, Some(Ty::Struct(_) | Ty::Param(_) | Ty::Dyn(_))) {
            // For a value whose type is not known up front the name is enough, most are list operations.
            let owner = match &st {
                Some(Ty::Str) => "str", Some(Ty::Float) => "float", Some(t) if t.is_set() => "Set", Some(Ty::Map(..)) => "Map",
                Some(Ty::Handle(k, _)) => match k { Hk::Task => "Task", Hk::Shared => "Shared", _ => "Channel" },
                Some(Ty::List(_)) => "List",
                _ if LIST_MUT.contains(&m) || CONSUME.contains(&m) || matches!(m, "map" | "filter" | "parallel_map" | "sorted" | "join") => "List",
                _ => "",
            };
            self.note_builtin(owner, m, Span { start: o.span.end, end: span.end });
        }
        if let Some(t @ (Ty::Struct(_) | Ty::Param(_) | Ty::Dyn(_))) = &st {
            if m != "clone" { return self.user_method(t, o, m, args, want, span); }
        }
        if let Some(i) = st.as_ref().and_then(|t| self.extra(t, m)) { return self.call_user(i, vec![], Some(o), args, want, span, m); }
        let lazy = CONSUME.contains(&m) || LAZY.contains(&m);
        if lazy && st.is_none() && self.method_decls(m).next().is_some() {
            // Its type is known only after computing the value, it could also be the user's method.
            let o = self.hide(o)?;
            if matches!(self.static_ty(&o), Some(Ty::Struct(_) | Ty::Param(_) | Ty::Dyn(_))) { let t = self.static_ty(&o).unwrap(); return self.user_method(&t, &o, m, args, want, span); }
            if CONSUME.contains(&m) { return self.consume(&o, m, args, span); }
            let c = Expr { kind: ExprKind::Field(Box::new(o), m.to_string()), span };
            return self.collect(&Expr { kind: ExprKind::Call(Box::new(c), args.to_vec()), span });
        }
        if is_range(o) && matches!(m, "step" | "reversed" | "to_list") {
            if m != "to_list" { return self.collect(e); }
            self.no_names(args, m, 0, span)?;
            return self.collect(o);
        }
        if CONSUME.contains(&m) { return self.consume(o, m, args, span); }
        if LAZY.contains(&m) { return self.collect(e); }
        if matches!(m, "add" | "remove" | "clear") && st.as_ref().is_some_and(|t| t.is_set()) { return self.set_mut(o, m, args, span); }
        if matches!(m, "remove" | "clear") && matches!(st, Some(Ty::Map(..))) { return self.map_mut(o, m, args, span); }
        if LIST_MUT.contains(&m) && matches!(st, Some(Ty::List(_))) { return self.list_mut(o, m, args, span); }

        let v = if m == "clone" { self.looking(o, None)? } else { self.expr(o, None)? };
        if m == "clone" && self.looked.contains_key(&o.span) {
            if let Ty::Opt(t) = &v.ty {
                self.no_names(args, m, 0, span)?;
                let ty = Ty::Opt(Box::new(t.seen().clone()));
                let r = self.temp(ty.clone());
                self.set_local(r, Rv::Use(Operand::ZeroOf(r)));
                let (yes, end) = (self.block(), self.block());
                let tag = self.sub(&v, 0, Ty::Bool);
                self.end(Term::If(tag.op, yes, end));
                self.switch(yes);
                let x = self.sub(&v, 1, (**t).clone());
                let c = self.raw(x.ty.clone());
                self.set_local(c, Rv::Clone(x.op));
                self.set_local(r, Rv::Pack(vec![Operand::Int(1), Operand::Move(whole(c, x.ty))]));
                self.goto(end);
                self.switch(end);
                return Ok(Val { op: Operand::Copy(whole(r, ty.clone())), ty, own: Own::Temp });
            }
        }
        let arg_exprs: Vec<&Expr> = args.iter().map(|a| &a.value).collect();
        let v = self.protect(o, v, &arg_exprs)?;
        self.span = span;
        let ty = v.ty.clone();
        if m == "clone" {
            self.no_names(args, m, 0, span)?;
            if let (Ty::Fn(..), Operand::Copy(at)) = (&ty, &v.op) { if self.is_lent(at) { return self.keeps_lent(span); } }
            return Ok(self.emit(ty, Rv::Clone(v.op)));
        }
        if let Some(i) = self.extra(&ty, m) {
            if self.sigs[i].params[0].mode == Mode::Mut {
                return self.err(Diag::new("E0201", span, format!("'{m}' changes the value, but this is a temporary value")).help("name it with 'let mut' first"));
            }
            let root = self.root_of(o);
            let h = self.hide_val(v, root, o.span);
            return self.call_user(i, vec![], Some(&h), args, want, span, m);
        }
        match &ty {
            Ty::Bad => Err(Reported),
            // A temporary value is used under a hidden name.
            Ty::Struct(_) | Ty::Param(_) | Ty::Dyn(_) => {
                if self.method_decls(m).any(|f| f.params.first().is_some_and(|p| p.mode == Mode::Mut)) && self.find_method(&ty, m).is_some_and(|i| self.sigs[i].params[0].mode == Mode::Mut) {
                    return self.err(Diag::new("E0201", span, format!("'{m}' changes the value, but this is a temporary value")).help("name it with 'let mut' first"));
                }
                let root = self.root_of(o);
                let h = self.hide_val(v, root, o.span);
                self.user_method(&ty, &h, m, args, want, span)
            }
            Ty::Map(k, t) if **t == Ty::Void => { let k = (**k).clone(); self.set_read(o, v, k, m, args, span) }
            Ty::Map(k, t) => { let (k, t) = ((**k).clone(), (**t).clone()); self.map_read(o, v, k, t, m, args, span) }
            Ty::Str => {
                let (rt, params, ret): (&'static str, &[Ty], Ty) = match m {
                    "to_upper" if !args.is_empty() => ("rt_str_upper_in", &[Ty::Str], Ty::Str),
                    "to_lower" if !args.is_empty() => ("rt_str_lower_in", &[Ty::Str], Ty::Str),
                    "len" => ("rt_str_len", &[], Ty::Int),
                    "byte_len" => ("rt_str_byte_len", &[], Ty::Int),
                    "is_empty" => ("rt_str_is_empty", &[], Ty::Bool),
                    "contains" => ("rt_str_contains", &[Ty::Str], Ty::Bool),
                    "starts_with" => ("rt_str_starts_with", &[Ty::Str], Ty::Bool),
                    "ends_with" => ("rt_str_ends_with", &[Ty::Str], Ty::Bool),
                    "trim" => ("rt_str_trim", &[], Ty::Str),
                    "to_upper" => ("rt_str_upper", &[], Ty::Str),
                    "to_lower" => ("rt_str_lower", &[], Ty::Str),
                    "replace" => ("rt_str_replace", &[Ty::Str, Ty::Str], Ty::Str),
                    "to_int" => ("rt_str_to_int", &[], res(Ty::Int)),
                    "to_float" => ("rt_str_to_float", &[], res(Ty::Float)),
                    _ => return self.no_method(&ty, m, span, &["len", "byte_len", "is_empty", "contains", "starts_with", "ends_with", "trim", "to_upper", "to_lower", "replace", "to_int", "to_float", "lines", "chars", "split", "clone"]),
                };
                self.no_names(args, m, params.len(), span)?;
                let mut ops = vec![RtArg::Val(v.op)];
                ops.extend(self.simple_args(&arg_exprs, params)?);
                self.span = span;
                Ok(self.rt(ret, rt, ops))
            }
            Ty::List(t) if m == "parallel_map" => { let t = (**t).clone(); self.parallel_map(v, t, args, span) }
            Ty::List(t) => self.list_read(o, v, (**t).clone(), m, args, span),
            Ty::Handle(k, t) => { let (k, t) = (*k, (**t).clone()); self.handle_method(v, k, t, m, args, want, span) }
            Ty::Ptr if m == "is_null" => { self.no_names(args, m, 0, span)?; Ok(self.emit(Ty::Bool, Rv::Bin(Op::Eq, v.op, Operand::Int(0)))) }
            Ty::Opt(_) | Ty::Res(..) => {
                let s = self.show(&ty);
                self.err(Diag::new("E0202", o.span, format!("the value inside {s} cannot be used directly"))
                    .help("get the value out first with '?' or 'or'").fix(Span { start: o.span.end, end: o.span.end }, "?"))
            }
            Ty::Float if m == "round" => {
                self.no_names(args, m, args.len().min(1), span)?;
                let mut ops = vec![RtArg::Val(v.op)];
                if args.is_empty() { ops.push(RtArg::Val(Operand::Int(0))) } else { ops.extend(self.simple_args(&arg_exprs, &[Ty::Int])?) }
                self.span = span;
                Ok(self.rt(Ty::Float, "rt_round", ops))
            }
            Ty::Float => self.no_method(&ty, m, span, &["round", "clone"]),
            _ => self.no_method(&ty, m, span, &["clone"]),
        }
    }

    /// The function behind a method that is written in the language itself
    fn extra(&self, t: &Ty, m: &str) -> Option<usize> {
        let owner = extra_owner(t);
        if owner.is_empty() { return None; }
        let k = *self.modules[self.module].imports.get(&format!("${owner}"))?;
        self.fn_ids.get(&(k, m.to_string())).copied()
    }

    fn no_method<T>(&mut self, t: &Ty, m: &str, span: Span, known: &[&str]) -> R<T> {
        let s = self.show(t);
        let d = Diag::new("E0200", span, format!("{s} has no method '{m}'"));
        let d = match self.suggest(m, known.iter().map(|s| s.to_string()).chain(ide::extras(extra_owner(t)).iter().map(|x| ide::name_of(&x.0).to_string()))) {
            Some(s) => d.help(format!("did you mean: {s}")),
            None if m == "length" || m == "size" => d.help("use .len() for the length"),
            None if matches!(t, Ty::Handle(Hk::Shared, _)) => d.help(format!("the value inside is reached like this: x.with(mut v => v.{m}(...))")),
            None if matches!(t, Ty::Handle(Hk::Task, _)) => d.help("wait for the result first: task.wait()"),
            None if m == "append" => d.help("use .push(x) to add to the end"),
            None => d,
        };
        self.err(d)
    }

    fn user_method(&mut self, t: &Ty, o: &Expr, m: &str, args: &[Arg], want: Option<&Ty>, span: Span) -> R<Val> {
        if let (Ty::Struct(s), "run" | "query" | "one" | "raw") = (t, m) {
            if self.modules[self.structs[*s].module].std && self.types.structs[*s].name == "Db" { return self.sql_call(o, m, args, want, span); }
        }
        let Some(i) = self.find_method(t, m) else {
            if let Ty::Struct(s) = t {
                if self.types.structs[*s].fields.iter().any(|(n, t)| n == m && matches!(t, Ty::Fn(..))) {
                    // A function stored in a field is being called.
                    let end = o.span.end + 1 + m.len() as u32;
                    let c = Expr { kind: ExprKind::Field(Box::new(o.clone()), m.to_string()), span: Span { start: o.span.start, end } };
                    let f = self.expr(&c, None)?;
                    return self.call_value(&c, f, args, span);
                }
            }
            if matches!(t, Ty::Param(_)) && self.method_names(t).is_empty() {
                let s = self.show(t);
                return self.err(Diag::new("E0200", span, format!("{s} can be any type, it is not known to have method '{m}'")).help(format!("put the method in a trait and add it as a bound: <{s}: Trait>")));
            }
            let mut known = self.method_names(t);
            known.push("clone".into());
            return self.no_method(t, m, span, &known.iter().map(|s| &**s).collect::<Vec<_>>());
        };
        if !self.sigs[i].has_self {
            let n = self.show(t);
            return self.err(Diag::new("E0203", span, format!("'{m}' is not called on a value")).help(format!("write {n}.{m}(...)")));
        }
        self.call_user(i, vec![], Some(o), args, want, span, m)
    }

    fn list_mut(&mut self, o: &Expr, m: &str, args: &[Arg], span: Span) -> R<Val> {
        let Some(Ty::List(t)) = self.static_ty(o) else { unreachable!() };
        let t = *t;
        let tys: Vec<Ty> = match m {
            "push" => vec![t.clone()],
            "insert" => vec![Ty::Int, t.clone()],
            "remove" => vec![Ty::Int],
            "swap" => vec![Ty::Int, Ty::Int],
            _ => vec![],
        };
        self.no_names(args, m, tys.len(), span)?;
        // The values are computed before the list, so that x.push(x.len()) works.
        let mut vals = vec![];
        for (i, (a, t)) in args.iter().zip(&tys).enumerate() {
            let v = self.expr_as(&a.value, t)?;
            let later: Vec<&Expr> = args[i + 1..].iter().map(|a| &a.value).collect();
            let v = self.protect(&a.value, v, &later)?;
            vals.push(self.snapshot(v, a.value.span)?);
        }
        let p = self.place_mut(o)?;
        self.touch(o);
        self.span = span;
        let list = RtArg::Val(Operand::Copy(p));
        let line = self.line(span);
        let desc = RtArg::Desc(t.clone());
        let mut vals = vals.into_iter();
        let mut next = |l: &mut Self| -> R<Operand> { let v = vals.next().unwrap(); l.own(v, span) };
        Ok(match m {
            "push" => { let v = next(self)?; self.rt(Ty::Void, "rt_push", vec![list, RtArg::Ptr(v), desc]) }
            "pop" => self.rt(Ty::Opt(Box::new(t)), "rt_pop", vec![list, desc]),
            "insert" => { let i = next(self)?; let v = next(self)?; self.rt(Ty::Void, "rt_insert", vec![list, RtArg::Val(i), RtArg::Ptr(v), desc, line]) }
            "remove" => {
                let i = next(self)?;
                // Taken as T? so that one-slot types also come back through an address.
                let v = self.rt(Ty::Opt(Box::new(t.clone())), "rt_remove", vec![list, RtArg::Val(i), desc, line]);
                self.sub(&v, 1, t)
            }
            "swap" => { let i = next(self)?; let j = next(self)?; self.rt(Ty::Void, "rt_swap", vec![list, RtArg::Val(i), RtArg::Val(j), desc, line]) }
            "clear" => self.rt(Ty::Void, "rt_clear", vec![list, desc]),
            "reverse" => self.rt(Ty::Void, "rt_reverse", vec![list, desc]),
            _ => { self.sortable(&t, span)?; self.rt(Ty::Void, "rt_sort", vec![list, desc]) }
        })
    }

    fn sortable(&mut self, t: &Ty, span: Span) -> R<()> {
        if self.satisfies(t, BoundKind::Ord) { return Ok(()); }
        let s = self.show(t);
        if matches!(t, Ty::Param(_)) { return self.err(Diag::new("E0202", span, format!("{s} values cannot be sorted")).help(format!("if only types that can be sorted will be used, add a bound: <{s}: Ord>"))); }
        self.err(Diag::new("E0202", span, format!("{s} values cannot be sorted")).help("types that can be sorted: int, float, str"))
    }

    #[allow(clippy::too_many_arguments)]
    fn list_read(&mut self, o: &Expr, v: Val, t: Ty, m: &str, args: &[Arg], span: Span) -> R<Val> {
        let opt = Ty::Opt(Box::new(t.clone()));
        let n = matches!(m, "get" | "contains" | "join") as usize;
        const KNOWN: &[&str] = &["len", "is_empty", "get", "first", "last", "contains", "join", "sorted", "clone", "push", "pop", "insert", "remove", "clear", "sort", "reverse", "swap", "map", "parallel_map", "filter", "count", "sum", "any", "all", "find", "fold", "min", "max"];
        if LIST_MUT.contains(&m) {
            return self.err(Diag::new("E0201", span, format!("'{m}' changes the list, but this is a temporary value")).help("name the list with 'let mut' first"));
        }
        if !KNOWN.contains(&m) { return self.no_method(&v.ty.clone(), m, span, KNOWN); }
        self.no_names(args, m, n, span)?;
        if matches!(m, "get" | "first" | "last") && !self.types.copyable(&t) {
            if self.look != Some(span) { return self.stays(&t, span); }
            let len = self.emit(Ty::Int, Rv::ListLen(v.op.clone())).op;
            let (i, has) = match m {
                "first" => (Operand::Int(0), self.emit(Ty::Bool, Rv::Bin(Op::Lt, Operand::Int(0), len))),
                "last" => (self.emit(Ty::Int, Rv::Bin(Op::Sub, len.clone(), Operand::Int(1))).op, self.emit(Ty::Bool, Rv::Bin(Op::Lt, Operand::Int(0), len))),
                _ => {
                    let i = self.expr_as(&args[0].value, &Ty::Int)?;
                    let i = self.emit(Ty::Int, Rv::Use(i.op)).op;
                    let has = self.raw(Ty::Bool);
                    self.set_local(has, Rv::Bin(Op::Lt, i.clone(), len));
                    let (neg, end) = (self.block(), self.block());
                    let c = self.emit(Ty::Bool, Rv::Bin(Op::Lt, i.clone(), Operand::Int(0)));
                    self.end(Term::If(c.op, neg, end));
                    self.switch(neg);
                    self.set_local(has, Rv::Use(Operand::Int(0)));
                    self.goto(end);
                    self.switch(end);
                    (i, Self::constant(Operand::Copy(whole(has, Ty::Bool)), Ty::Bool))
                }
            };
            let root = self.iter_root(o);
            return Ok(self.found(has.op, t.clone(), root, span, |l| {
                let a = l.raw_addr();
                l.set(whole(a, Ty::Int), Rv::ElemUnchecked { list: v.op, index: i, ty: t });
                a
            }));
        }
        Ok(match m {
            "len" => self.emit(Ty::Int, Rv::ListLen(v.op)),
            "is_empty" => { let l = self.emit(Ty::Int, Rv::ListLen(v.op)); self.emit(Ty::Bool, Rv::Bin(Op::Eq, l.op, Operand::Int(0))) }
            "get" => { let i = self.expr_as(&args[0].value, &Ty::Int)?; self.rt(opt, "rt_get", vec![RtArg::Val(v.op), RtArg::Val(i.op), RtArg::Desc(t)]) }
            "first" => self.rt(opt, "rt_get", vec![RtArg::Val(v.op), RtArg::Val(Operand::Int(0)), RtArg::Desc(t)]),
            "last" => {
                let l = self.emit(Ty::Int, Rv::ListLen(v.op.clone()));
                let i = self.emit(Ty::Int, Rv::Bin(Op::Sub, l.op, Operand::Int(1)));
                self.rt(opt, "rt_get", vec![RtArg::Val(v.op), RtArg::Val(i.op), RtArg::Desc(t)])
            }
            "contains" => { let x = self.expr_as(&args[0].value, &t)?; self.rt(Ty::Bool, "rt_contains", vec![RtArg::Val(v.op), RtArg::Ptr(x.op), RtArg::Desc(t)]) }
            "join" => {
                if t != Ty::Str { let s = self.show(&t); return self.err(Diag::new("E0202", span, format!("'join' needs a list of strings, this is List<{s}>")).help("convert to strings first: .map(x => \"{x}\").join(\", \")")); }
                let x = self.expr_as(&args[0].value, &Ty::Str)?;
                self.rt(Ty::Str, "rt_join", vec![RtArg::Val(v.op), RtArg::Val(x.op)])
            }
            _ => {
                self.sortable(&t, span)?;
                let c = self.emit(v.ty.clone(), Rv::Clone(v.op));
                self.rt(Ty::Void, "rt_sort", vec![RtArg::Val(c.op.clone()), RtArg::Desc(t)]);
                c
            }
        })
    }

    // ---------------------------------------------------------------- looping (chains)

    /// The variable the chain is based on.
    fn iter_root(&mut self, e: &Expr) -> Option<Local> {
        if let ExprKind::Call(c, _) = &e.kind {
            if let ExprKind::Field(o, m) = &c.kind {
                if matches!(&**m, "lines" | "chars" | "split" | "filter") && !matches!(self.static_ty(o), Some(Ty::Struct(_) | Ty::Param(_) | Ty::Dyn(_))) { return self.iter_root(o); }
            }
        }
        self.root_of(e)
    }

    /// Generates the `body` code once for each element of `e`. Chains become a single loop,
    /// without building lists in between.
    /// The first number of a range with steps, how many numbers it has and the way from one to the next.
    fn steps(&mut self, e: &Expr) -> R<[Operand; 3]> {
        let keep = |l: &mut Self, op: Operand| { let x = l.raw(Ty::Int); l.set_local(x, Rv::Use(op)); Operand::Copy(whole(x, Ty::Int)) };
        let (o, m, args) = match &e.kind {
            ExprKind::Call(c, args) => { let ExprKind::Field(o, m) = &c.kind else { unreachable!() }; (o, m.as_str(), &args[..]) }
            _ => (&Box::new(e.clone()), "", &[][..]),
        };
        if m == "reversed" {
            self.no_names(args, m, 0, e.span)?;
            let [first, count, step] = self.steps(o)?;
            // first + (count - 1) * step. Without any number it does not matter.
            let far = self.rt(Ty::Int, "rt_range_last", vec![RtArg::Val(first), RtArg::Val(count.clone()), RtArg::Val(step.clone())]);
            let back = self.emit(Ty::Int, Rv::Bin(Op::Sub, Operand::Int(0), step));
            return Ok([far.op, count, back.op]);
        }
        if m == "step" {
            self.no_names(args, m, 1, e.span)?;
            let ExprKind::Range { .. } = &o.kind else { return self.err(Diag::new("E0100", e.span, "'step' comes right after the range").help("for example: (0..10).step(2).reversed()")) };
        }
        let ExprKind::Range { from, to, inclusive } = &o.kind else { unreachable!() };
        let a = self.expr_as(from, &Ty::Int)?;
        let a = keep(self, a.op);
        let b = self.expr_as(to, &Ty::Int)?;
        let b = keep(self, b.op);
        let s = match args { [s] => { let s = self.expr_as(&s.value, &Ty::Int)?; keep(self, s.op) } _ => Operand::Int(1) };
        let line = self.line(e.span);
        let n = self.rt(Ty::Int, "rt_range_count", vec![RtArg::Val(a.clone()), RtArg::Val(b), RtArg::Val(s.clone()), RtArg::Val(Operand::Int(*inclusive as i64)), line]);
        Ok([a, n.op, s])
    }

    fn iterate(&mut self, e: &Expr, body: &mut dyn FnMut(&mut Self, Val) -> R<()>) -> R<()> {
        if is_range(e) && !matches!(e.kind, ExprKind::Range { .. }) {
            let [first, count, step] = self.steps(e)?;
            let (i, left) = (self.raw(Ty::Int), self.raw(Ty::Int));
            self.set_local(i, Rv::Use(first));
            self.set_local(left, Rv::Use(count));
            let (iv, lv) = (Operand::Copy(whole(i, Ty::Int)), Operand::Copy(whole(left, Ty::Int)));
            let (head, inner, done) = (self.block(), self.block(), self.block());
            self.goto(head);
            self.switch(head);
            let c = self.emit(Ty::Bool, Rv::Bin(Op::Lt, Operand::Int(0), lv.clone()));
            self.end(Term::If(c.op, inner, done));
            self.switch(inner);
            self.scopes.push(Scope::default());
            self.map_elem = false;
            body(self, Self::constant(iv.clone(), Ty::Int))?;
            self.pop_scope();
            self.set_local(i, Rv::Bin(Op::Inc, iv, step));
            self.set_local(left, Rv::Bin(Op::Inc, lv, Operand::Int(-1)));
            self.goto(head);
            self.switch(done);
            return Ok(());
        }
        if let ExprKind::Range { from, to, inclusive } = &e.kind {
            let a = self.expr_as(from, &Ty::Int)?;
            let i = self.raw(Ty::Int);
            self.set_local(i, Rv::Use(a.op));
            let b = self.expr_as(to, &Ty::Int)?;
            let end = self.raw(Ty::Int);
            self.set_local(end, Rv::Use(b.op));
            let (iv, ev) = (Operand::Copy(whole(i, Ty::Int)), Operand::Copy(whole(end, Ty::Int)));
            let (head, inner, step, done) = (self.block(), self.block(), self.block(), self.block());
            self.goto(head);
            self.switch(head);
            let c = self.emit(Ty::Bool, Rv::Bin(if *inclusive { Op::Le } else { Op::Lt }, iv.clone(), ev.clone()));
            self.end(Term::If(c.op, inner, done));
            self.switch(inner);
            self.scopes.push(Scope::default());
            self.map_elem = false;
            body(self, Self::constant(iv.clone(), Ty::Int))?;
            self.pop_scope();
            if *inclusive {
                // If the upper limit is the largest number, ends without increasing.
                let c = self.emit(Ty::Bool, Rv::Bin(Op::Eq, iv.clone(), ev));
                self.end(Term::If(c.op, done, step));
            } else {
                self.goto(step);
            }
            self.switch(step);
            self.set_local(i, Rv::Bin(Op::Inc, iv, Operand::Int(1)));
            self.goto(head);
            self.switch(done);
            return Ok(());
        }
        if let ExprKind::Call(c, args) = &e.kind {
            if let ExprKind::Field(o, m) = &c.kind {
                if LAZY.contains(&&**m) && self.static_ty(o).is_none() && self.method_decls(m).next().is_some() {
                    let h = self.hide(o)?;
                    let c = Expr { kind: ExprKind::Field(Box::new(h), m.clone()), span: c.span };
                    return self.iterate(&Expr { kind: ExprKind::Call(Box::new(c), args.clone()), span: e.span }, body);
                }
                if LAZY.contains(&&**m) && !matches!(self.static_ty(o), Some(Ty::Struct(_) | Ty::Param(_) | Ty::Dyn(_))) {
                    return self.iterate_lazy(e, o, m, args, body);
                }
            }
        }
        let v = self.expr(e, None)?;
        match &v.ty {
            Ty::List(_) | Ty::Map(..) => {}
            Ty::Handle(Hk::Channel, t) => {
                // Goes on until the channel is closed and empty.
                let t = (**t).clone();
                let v = self.snapshot(v, e.span)?;
                let (head, inner, done) = (self.block(), self.block(), self.block());
                self.goto(head);
                self.switch(head);
                self.scopes.push(Scope::default());
                let x = self.rt(Ty::Opt(Box::new(t.clone())), "rt_channel_receive", vec![RtArg::Val(v.op)]);
                let Operand::Copy(p) = &x.op else { unreachable!() };
                self.end(Term::If(Operand::Copy(Place { ty: Ty::Bool, ..p.clone() }), inner, done));
                self.switch(inner);
                self.map_elem = false;
                let x = self.sub(&x, 1, t);
                body(self, x)?;
                self.pop_scope();
                self.goto(head);
                self.switch(done);
                return Ok(());
            }
            Ty::Bad => return Err(Reported),
            Ty::Str => return self.err(Diag::new("E0202", e.span, "a string cannot be looped over directly").help("add .lines() for lines or .chars() for characters")),
            Ty::Int => return self.err(Diag::new("E0202", e.span, "a number cannot be looped over").help("write 0..n for a range that starts at 0")),
            Ty::Opt(_) | Ty::Res(..) => { let s = self.show(&v.ty); return self.err(Diag::new("E0202", e.span, format!("{s} cannot be looped over directly")).help("get the list out first with '?' or 'or'")); }
            t => { let s = self.show(t); return self.err(Diag::new("E0202", e.span, format!("{s} cannot be looped over"))); }
        }
        let root = self.root_of(e);
        self.each_elem(v, root, body)
    }

    fn each_elem(&mut self, v: Val, root: Option<Local>, body: &mut dyn FnMut(&mut Self, Val) -> R<()>) -> R<()> {
        // The entries of a Map are stored one after another, like a list.
        let (is_map, is_set) = (matches!(v.ty, Ty::Map(..)), v.ty.is_set());
        let t = match v.ty.clone() { Ty::List(t) => t, Ty::Map(k, v) => Box::new(Ty::Tuple(vec![*k, *v])), _ => unreachable!() };
        // The list cannot change meanwhile, so reading its header once is enough.
        let list = self.raw(v.ty.clone());
        self.set_local(list, Rv::Use(v.op));
        let list = Operand::Copy(whole(list, v.ty));
        let i = self.raw(Ty::Int);
        self.set_local(i, Rv::Use(Operand::Int(0)));
        let iv = Operand::Copy(whole(i, Ty::Int));
        let len = if is_map { self.rt(Ty::Int, "rt_map_span", vec![RtArg::Val(list.clone())]) } else { self.emit(Ty::Int, Rv::ListLen(list.clone())) };
        let (head, inner, step, done) = (self.block(), self.block(), self.block(), self.block());
        self.goto(head);
        self.switch(head);
        let c = self.emit(Ty::Bool, Rv::Bin(Op::Lt, iv.clone(), len.op));
        self.end(Term::If(c.op, inner, done));
        self.switch(inner);
        if is_map {
            let hole = self.rt(Ty::Bool, "rt_map_hole", vec![RtArg::Val(list.clone()), RtArg::Val(iv.clone())]);
            let full = self.block();
            self.end(Term::If(hole.op, step, full));
            self.switch(full);
        }
        let a = self.raw_addr();
        self.set(whole(a, Ty::Int), Rv::ElemUnchecked { list, index: iv.clone(), ty: (*t).clone() });
        if let Some(r) = root { self.frozen.push((r, true)); }
        self.scopes.push(Scope::default());
        self.map_elem = is_map && !is_set;
        let mut x = Val { op: Operand::Copy(Place { local: a, deref: true, off: 0, ty: (*t).clone() }), ty: *t, own: Own::Borrow };
        if let (true, Ty::Tuple(ts)) = (is_set, &x.ty) { let k = ts[0].clone(); x = self.sub(&x, 0, k); }
        body(self, x)?;
        self.pop_scope();
        if root.is_some() { self.frozen.pop(); }
        self.goto(step);
        self.switch(step);
        self.set_local(i, Rv::Bin(Op::Inc, iv, Operand::Int(1)));
        self.goto(head);
        self.switch(done);
        Ok(())
    }

    fn iterate_lazy(&mut self, e: &Expr, o: &Expr, m: &str, args: &[Arg], body: &mut dyn FnMut(&mut Self, Val) -> R<()>) -> R<()> {
        match m {
            "map" | "filter" => {
                self.no_names(args, m, 1, e.span)?;
                let f = &self.ready_fn(&args[0].value)?;
                self.iterate(o, &mut |l, v| {
                    let is_map = l.map_elem;
                    if m == "map" {
                        let r = l.inline(f, vec![v], None)?;
                        l.map_elem = false;
                        if r.ty == Ty::Void { return l.err(Diag::new("E0202", f.span, "the function in 'map' must return a value").help("use 'for' if you only want to do something with each item")); }
                        return body(l, r);
                    }
                    let c = l.inline(f, vec![Val { own: if v.own == Own::Const { Own::Const } else { Own::Borrow }, ..v.clone() }], Some(&Ty::Bool))?;
                    let c = l.coerce(c, &Ty::Bool, f.span)?;
                    let (yes, next) = (l.block(), l.block());
                    l.end(Term::If(c.op, yes, next));
                    l.switch(yes);
                    l.map_elem = is_map;
                    body(l, v)?;
                    l.goto(next);
                    l.switch(next);
                    Ok(())
                })
            }
            _ => {
                self.no_names(args, m, (m == "split") as usize, e.span)?;
                let s = self.expr(o, None)?;
                match &s.ty {
                    Ty::Str => {}
                    Ty::Bad => return Err(Reported),
                    Ty::Opt(_) | Ty::Res(..) => {
                        let t = self.show(&s.ty);
                        return self.err(Diag::new("E0202", o.span, format!("the value inside {t} cannot be used directly"))
                            .help("get the value out first with '?' or 'or'").fix(Span { start: o.span.end, end: o.span.end }, "?"));
                    }
                    t => { let t = t.clone(); return self.no_method(&t, m, e.span, &[]); }
                }
                let mut ops = vec![RtArg::Val(s.op)];
                if m == "split" { let x = self.expr_as(&args[0].value, &Ty::Str)?; let x = self.snapshot(x, args[0].value.span)?; ops.push(RtArg::Val(x.op)); }
                let pos = self.raw(Ty::Int);
                self.set_local(pos, Rv::Use(Operand::Int(0)));
                ops.push(RtArg::Val(Operand::Copy(whole(pos, Ty::Int))));
                let rt = match m { "lines" => "rt_next_line", "chars" => "rt_next_char", _ => "rt_next_split" };
                // Result form: (found, new position, part). The part points into the original text and does not own it.
                let shape = res(Ty::Int);
                let r = self.raw(shape.clone());
                let (head, inner, done) = (self.block(), self.block(), self.block());
                self.goto(head);
                self.switch(head);
                self.set_local(r, Rv::Rt(rt, ops));
                self.end(Term::If(Operand::Copy(Place { ty: Ty::Bool, ..whole(r, shape.clone()) }), inner, done));
                self.switch(inner);
                self.set_local(pos, Rv::Use(Operand::Copy(Place { local: r, deref: false, off: 1, ty: Ty::Int })));
                let root = self.root_of(o);
                if let Some(r) = root { self.frozen.push((r, true)); }
                self.scopes.push(Scope::default());
                self.map_elem = false;
                body(self, Val { op: Operand::Copy(Place { local: r, deref: false, off: 2, ty: Ty::Str }), ty: Ty::Str, own: Own::Borrow })?;
                self.pop_scope();
                if root.is_some() { self.frozen.pop(); }
                self.goto(head);
                self.switch(done);
                Ok(())
            }
        }
    }

    /// Inlines the short function where it is called.
    fn inline(&mut self, f: &Expr, args: Vec<Val>, want: Option<&Ty>) -> R<Val> {
        let mut args = args;
        // If extra parameters are written, a tuple as the last value is spread into its parts. Map
        // entries go to two parameters this way too.
        let count = match &f.kind { ExprKind::Lambda(l) => Some(l.params.len()), _ => self.param_count(f) };
        if let (Some(n), Some(Ty::Tuple(ts))) = (count, args.last().map(|a| a.ty.clone())) {
            if n == args.len() - 1 + ts.len() {
                let v = args.pop().unwrap();
                for (i, t) in ts.iter().enumerate() {
                    let off = self.types.tuple_offset(&ts, i);
                    let x = self.sub(&v, off, t.clone());
                    args.push(x);
                }
            }
        }
        let ExprKind::Lambda(lam) = &f.kind else {
            // A named function, or a function in a variable: list.map(double)
            let given: Vec<Arg> = args.into_iter().map(|a| Arg { name: None, is_mut: false, value: self.hide_val(a, None, f.span) }).collect();
            if let ExprKind::Name(n) = &f.kind {
                if let (true, Some(i)) = (self.lookup(n).is_none(), self.fn_id(n)) { return self.call_user(i, vec![], None, &given, want, f.span, n); }
            }
            let v = self.expr(f, None)?;
            if !matches!(v.ty, Ty::Fn(..) | Ty::Bad) { return self.err(Diag::new("E0202", f.span, "expected a lambda here").help("for example: x => x * 2")); }
            return self.call_value(f, v, &given, f.span);
        };
        if lam.params.len() != args.len() {
            return self.err(Diag::new("E0203", f.span, format!("this function must take {} parameter(s), but has {}", args.len(), lam.params.len())));
        }
        self.scopes.push(Scope::default());
        for (p, v) in lam.params.iter().zip(args) {
            if p.is_mut { return self.err(Diag::new("E0201", p.span, "the value given here cannot be changed, 'mut' is not allowed")); }
            let root = match &v.op { Operand::Copy(p) => Some(p.local), _ => None };
            self.bind_val(&p.name, p.span, v, root, BindKind::Lambda);
        }
        let loops = std::mem::take(&mut self.loops);
        let result = match &lam.body {
            FnBody::Short(s) => match &s.kind {
                StmtKind::Expr(e) => self.expr(e, want)?,
                _ => { self.stmt_inner(s)?; Self::constant(Operand::Zero(Ty::Void), Ty::Void) }
            },
            FnBody::Block(b) => {
                let end = self.block();
                let result = self.raw(Ty::Bad);
                // Cleaned up in the parent scope.
                let d = self.scopes.len();
                self.scopes[d - 2].drops.push(result);
                let outer = Box::new(self.ret.clone());
                let saved = std::mem::replace(&mut self.ret, RetCtx::Lambda { result, end, depth: d, ty: None, want: want.cloned(), outer });
                let was_dead = std::mem::replace(&mut self.dead, false);
                let errors_before = self.errors.len();
                self.scopes.push(Scope::default());
                self.lambda_body(b);
                self.pop_scope();
                let RetCtx::Lambda { ty, .. } = std::mem::replace(&mut self.ret, saved) else { unreachable!() };
                let ty = ty.unwrap_or(Ty::Void);
                if self.errors.len() > errors_before {
                    self.loops = loops;
                    return Err(Reported);
                }
                if !self.dead && ty != Ty::Void { return self.err(Diag::new("E0204", f.span, "this function must always return a value")); }
                self.goto(end);
                self.switch(end);
                self.dead = was_dead;
                let own = if self.has_heap(&ty) { Own::Temp } else { Own::Const };
                Val { op: Operand::Copy(whole(result, ty.clone())), ty, own }
            }
        };
        self.loops = loops;
        // Temporaries may hold the result, so their cleanup is left to the parent scope.
        let s = self.scopes.pop().unwrap();
        self.scopes.last_mut().unwrap().drops.extend(s.drops);
        Ok(result)
    }

    fn collect(&mut self, e: &Expr) -> R<Val> {
        let list = self.temp(Ty::Bad);
        self.locals[list].ty = Ty::List(Box::new(Ty::Int));
        self.set_local(list, Rv::Rt("rt_list_new", vec![RtArg::Val(Operand::Int(0))]));
        let init = (self.cur, self.blocks[self.cur].sts.len() - 1);
        let mut elem = Ty::Bad;
        self.iterate(e, &mut |l, v| {
            elem = v.ty.clone();
            let lt = Ty::List(Box::new(elem.clone()));
            l.locals[list].ty = lt.clone();
            let lv = Val { op: Operand::Copy(whole(list, lt.clone())), ty: lt, own: Own::Borrow };
            l.push_elem(&lv, v, e.span)
        })?;
        let ty = Ty::List(Box::new(elem));
        if let St::Set(p, _) = &mut self.blocks[init.0].sts[init.1].0 { p.ty = ty.clone(); }
        Ok(Val { op: Operand::Copy(whole(list, ty.clone())), ty, own: Own::Temp })
    }

    fn consume(&mut self, o: &Expr, m: &str, args: &[Arg], span: Span) -> R<Val> {
        let n = match m { "count" => args.len().min(1), "sum" | "min" | "max" => 0, "fold" => 2, _ => 1 };
        self.no_names(args, m, n, span)?;
        let ready: Vec<Arg> = if matches!(m, "sum" | "min" | "max") { vec![] } else {
            let mut out = vec![];
            for (i, a) in args.iter().enumerate() { out.push(if m == "fold" && i == 0 { a.clone() } else { Arg { value: self.ready_fn(&a.value)?, ..a.clone() } }); }
            out
        };
        let args = &ready[..];
        let depth = self.scopes.len();
        let bool_of = |l: &mut Self, f: &Expr, v: Val| -> R<Operand> {
            let v = Val { own: if v.own == Own::Const { Own::Const } else { Own::Borrow }, ..v };
            let c = l.inline(f, vec![v], Some(&Ty::Bool))?;
            Ok(l.coerce(c, &Ty::Bool, f.span)?.op)
        };
        match m {
            "count" => {
                let r = self.raw(Ty::Int);
                self.set_local(r, Rv::Use(Operand::Int(0)));
                let rv = Operand::Copy(whole(r, Ty::Int));
                self.iterate(o, &mut |l, v| {
                    let next = l.block();
                    if let Some(a) = args.first() {
                        let c = bool_of(l, &a.value, v)?;
                        let yes = l.block();
                        l.end(Term::If(c, yes, next));
                        l.switch(yes);
                    }
                    l.set_local(r, Rv::Bin(Op::Inc, rv.clone(), Operand::Int(1)));
                    l.goto(next);
                    l.switch(next);
                    Ok(())
                })?;
                Ok(Self::constant(rv, Ty::Int))
            }
            "sum" => {
                let r = self.raw(Ty::Int);
                self.set_local(r, Rv::Use(Operand::ZeroOf(r)));
                let init = (self.cur, self.blocks[self.cur].sts.len() - 1);
                let mut ty = Ty::Int;
                self.iterate(o, &mut |l, v| {
                    if !l.is_num(&v.ty) { let s = l.show(&v.ty); return l.err(Diag::new("E0202", span, format!("{s} values cannot be added up"))); }
                    ty = v.ty.clone();
                    l.locals[r].ty = ty.clone();
                    l.span = span;
                    let rv = Operand::Copy(whole(r, ty.clone()));
                    l.set_local(r, Rv::Bin(Op::Add, rv, v.op));
                    Ok(())
                })?;
                if let St::Set(p, _) = &mut self.blocks[init.0].sts[init.1].0 { p.ty = ty.clone(); }
                Ok(Self::constant(Operand::Copy(whole(r, ty.clone())), ty))
            }
            "any" | "all" => {
                let r = self.raw(Ty::Bool);
                let any = m == "any";
                self.set_local(r, Rv::Use(Operand::Int(!any as i64)));
                let end = self.block();
                self.iterate(o, &mut |l, v| {
                    let c = bool_of(l, &args[0].value, v)?;
                    let (hit, next) = (l.block(), l.block());
                    l.end(if any { Term::If(c, hit, next) } else { Term::If(c, next, hit) });
                    l.switch(hit);
                    l.set_local(r, Rv::Use(Operand::Int(any as i64)));
                    l.emit_drops(depth);
                    l.goto(end);
                    l.switch(next);
                    Ok(())
                })?;
                self.goto(end);
                self.switch(end);
                Ok(Self::constant(Operand::Copy(whole(r, Ty::Bool)), Ty::Bool))
            }
            "find" => {
                let r = self.temp(Ty::Bad);
                self.set_local(r, Rv::Use(Operand::ZeroOf(r)));
                let init = (self.cur, self.blocks[self.cur].sts.len() - 1);
                let end = self.block();
                let mut ty = Ty::Bad;
                let look = self.look == Some(span) && Self::gives_items(o);
                let mut stays = false;
                self.iterate(o, &mut |l, v| {
                    let at = match &v.op { Operand::Copy(p) if look && v.own == Own::Borrow && p.deref && p.off == 0 && !l.types.copyable(&v.ty) => Some(p.local), _ => None };
                    stays = at.is_some();
                    ty = Ty::Opt(Box::new(if stays { Ty::Box(Box::new(v.ty.clone())) } else { v.ty.clone() }));
                    l.locals[r].ty = ty.clone();
                    let c = bool_of(l, &args[0].value, v.clone())?;
                    let (hit, next) = (l.block(), l.block());
                    l.end(Term::If(c, hit, next));
                    l.switch(hit);
                    let op = match at {
                        Some(a) => Operand::Copy(whole(a, Ty::Int)),
                        None if v.own == Own::Borrow && !l.types.copyable(&v.ty) => return l.stays(&v.ty, span),
                        None => l.own(v, span)?,
                    };
                    l.set_local(r, Rv::Pack(vec![Operand::Int(1), op]));
                    l.emit_drops(depth);
                    l.goto(end);
                    l.switch(next);
                    Ok(())
                })?;
                self.goto(end);
                self.switch(end);
                if let St::Set(p, _) = &mut self.blocks[init.0].sts[init.1].0 { p.ty = ty.clone(); }
                if stays {
                    // It holds only an address, there is nothing to clean up.
                    for s in &mut self.scopes { s.drops.retain(|l| *l != r); }
                    let root = self.iter_root(o);
                    self.looked.insert(span, root);
                    return Ok(Val { op: Operand::Copy(whole(r, ty.clone())), ty, own: Own::Borrow });
                }
                let own = if self.has_heap(&ty) { Own::Temp } else { Own::Const };
                Ok(Val { op: Operand::Copy(whole(r, ty.clone())), ty, own })
            }
            "min" | "max" => {
                let r = self.temp(Ty::Bad);
                self.set_local(r, Rv::Use(Operand::ZeroOf(r)));
                let init = (self.cur, self.blocks[self.cur].sts.len() - 1);
                let mut ty = Ty::Bad;
                self.iterate(o, &mut |l, v| {
                    l.sortable(&v.ty.clone(), span)?;
                    ty = Ty::Opt(Box::new(v.ty.clone()));
                    l.locals[r].ty = ty.clone();
                    let (cmp, set, next) = (l.block(), l.block(), l.block());
                    let has = Place { local: r, deref: false, off: 0, ty: Ty::Bool };
                    let old = Place { local: r, deref: false, off: 1, ty: v.ty.clone() };
                    l.end(Term::If(Operand::Copy(has), cmp, set));
                    l.switch(cmp);
                    let op = if m == "min" { Op::Lt } else { Op::Gt };
                    let c = if v.ty == Ty::Str {
                        let c = l.rt(Ty::Int, "rt_str_cmp", vec![RtArg::Val(v.op.clone()), RtArg::Val(Operand::Copy(old))]);
                        l.emit(Ty::Bool, Rv::Bin(op, c.op, Operand::Int(0)))
                    } else { l.emit(Ty::Bool, Rv::Bin(op, v.op.clone(), Operand::Copy(old))) };
                    l.end(Term::If(c.op, set, next));
                    l.switch(set);
                    let o = l.own(v, span)?;
                    l.push(St::Drop(whole(r, ty.clone())));
                    l.set_local(r, Rv::Pack(vec![Operand::Int(1), o]));
                    l.goto(next);
                    l.switch(next);
                    Ok(())
                })?;
                if let St::Set(p, _) = &mut self.blocks[init.0].sts[init.1].0 { p.ty = ty.clone(); }
                let own = if self.has_heap(&ty) { Own::Temp } else { Own::Const };
                Ok(Val { op: Operand::Copy(whole(r, ty.clone())), ty, own })
            }
            _ => {
                let init = self.expr(&args[0].value, None)?;
                let ty = init.ty.clone();
                let r = self.raw(ty.clone());
                let op = self.own(init, args[0].value.span)?;
                self.set_local(r, Rv::Use(op));
                self.scopes[depth - 1].drops.push(r);
                self.iterate(o, &mut |l, v| {
                    let own = if l.has_heap(&ty) { Own::Borrow } else { Own::Const };
                    let acc = Val { op: Operand::Copy(whole(r, ty.clone())), ty: ty.clone(), own };
                    let n = l.inline(&args[1].value, vec![acc, v], Some(&ty))?;
                    let n = l.coerce(n, &ty, args[1].value.span)?;
                    let n = l.snapshot(n, args[1].value.span)?;
                    let op = l.own(n, args[1].value.span)?;
                    l.push(St::Drop(whole(r, ty.clone())));
                    l.set_local(r, Rv::Use(op));
                    Ok(())
                })?;
                let own = if self.has_heap(&ty) { Own::Temp } else { Own::Const };
                Ok(Val { op: Operand::Copy(whole(r, ty.clone())), ty, own })
            }
        }
    }

    // ---------------------------------------------------------------- enum and match

    /// Builds a `Type.case(...)` value.
    #[allow(clippy::too_many_arguments)]
    /// `id`: the enum, `k`: which case. The type name is recorded too.
    fn note_case(&mut self, id: usize, k: usize, span: Span) {
        let d = self.structs[id].decl;
        let Some(c) = d.cases.iter().flatten().nth(k) else { return };
        self.note(span, &c.name, |l| {
            let fs = l.types.structs[id].cases.as_ref().unwrap()[k].fields.iter().map(|(n, t)| format!("{n}: {}", l.show(t))).collect::<Vec<_>>().join(", ");
            format!("{}.{}{}", d.name, c.name, if fs.is_empty() { fs } else { format!("({fs})") })
        }, Some(c.span));
        self.note(span, &d.name, |l| l.type_text(id), Some(d.span));
    }

    fn make_case(&mut self, id: usize, path: &Expr, name: &str, args: &[Arg], parens: bool, want: Option<&Ty>, span: Span) -> R<Val> {
        let tname = self.types.structs[id].name.clone();
        let Some(k) = self.case_index(id, name) else {
            let methods = self.method_names(&Ty::Struct(id));
            if methods.iter().any(|m| m == name) { return self.err(Diag::new("E0200", span, format!("'{name}' is a function, it needs parentheses to be called"))); }
            let opts: Vec<String> = self.types.structs[id].cases.iter().flatten().map(|c| c.name.clone()).chain(methods).collect();
            let what = if self.types.structs[id].cases.is_some() { "case or function" } else { "function" };
            let d = Diag::new("E0200", span, format!("{tname} has no {what} named '{name}'"));
            let s = self.suggest(name, opts.into_iter());
            return self.err(match s { Some(s) => d.help(format!("did you mean: {tname}.{s}")), None => d });
        };
        let cases = self.types.structs[id].cases.clone().unwrap();
        let fields = &Self::seen(&cases[k].fields);
        let list = fields.iter().map(|(n, t)| format!("{n}: {}", self.show(t))).collect::<Vec<_>>().join(", ");
        self.note_case(id, k, span);
        self.complete_params(args, |l| fields.iter().map(|(n, t)| (n.clone(), l.show(t))).collect());
        if fields.is_empty() && parens { return self.err(Diag::new("E0203", span, format!("'{tname}.{name}' carries no value")).help(format!("write it without parentheses: {tname}.{name}"))); }
        if !fields.is_empty() && !parens { return self.err(Diag::new("E0203", span, format!("'{tname}.{name}' is missing its values")).help(format!("expected: {tname}.{name}({list})"))); }
        let open = self.open_params(id, path);
        let (mut map, mut hint) = (HashMap::new(), HashMap::new());
        if let Some(w) = want { self.unify(&Ty::Struct(id), w, &open, &mut hint); }
        let mut given: Vec<(usize, &Expr)> = vec![];
        for (i, a) in args.iter().enumerate() {
            let sp = a.value.span;
            if a.is_mut { return self.err(Diag::new("E0203", sp, "'mut' is not written here")); }
            let at = match &a.name {
                Some(n) => fields.iter().position(|(f, _)| f == n),
                None if args[..i].iter().any(|a| a.name.is_some()) => return self.err(Diag::new("E0203", sp, "arguments without names must come before named ones")),
                None => Some(i).filter(|i| *i < fields.len()),
            };
            let Some(at) = at else { return self.err(Diag::new("E0203", sp, format!("'{tname}.{name}' does not take such a value")).help(format!("expected: {tname}.{name}({list})"))) };
            if given.iter().any(|g| g.0 == at) { return self.err(Diag::new("E0203", sp, format!("'{}' is given twice", fields[at].0))); }
            given.push((at, &a.value));
        }
        let vals = self.field_values(given, fields, &open, &mut map, &hint)?;
        let mut own = vec![];
        for (v, (f, t)) in vals.into_iter().zip(fields) {
            let Some((v, sp)) = v else {
                let t = self.show(t);
                return self.err(Diag::new("E0203", span, format!("'{tname}.{name}' is missing '{f}' ({t})")));
            };
            own.push(self.own(v, sp)?);
        }
        let id = self.filled(id, &open, &map, &hint, span)?;
        let cases = self.types.structs[id].cases.clone().unwrap();
        let mut ops = vec![Operand::Int(k as i64)];
        let mut own = own.into_iter();
        for (i, c) in cases.iter().enumerate() {
            for (_, t) in &c.fields { ops.push(if i == k { let op = own.next().unwrap(); self.kept(op, t) } else { Operand::Zero(t.clone()) }); }
        }
        self.span = span;
        Ok(self.emit(Ty::Struct(id), Rv::Pack(ops)))
    }

    /// How many cases does the type have? `None` for unlimited types such as numbers and text.
    fn case_count(&self, t: &Ty) -> Option<usize> {
        match t.seen() {
            Ty::Bool | Ty::Opt(_) | Ty::Res(..) => Some(2),
            Ty::Tuple(_) => Some(1),
            Ty::Struct(i) => self.types.structs[*i].cases.as_ref().map(|c| c.len()),
            _ => None,
        }
    }
    /// The places and types of the values a case carries
    fn case_fields(&self, t: &Ty, case: usize) -> Vec<(usize, Ty)> {
        match (t.seen(), case) {
            (Ty::Opt(t), 1) => vec![(1, (**t).clone())],
            (Ty::Res(t, _), 1) if **t != Ty::Void => vec![(1, (**t).clone())],
            (Ty::Res(t, e), 0) => vec![(1 + self.types.size(t), (**e).clone())],
            (Ty::Tuple(ts), _) => ts.iter().enumerate().map(|(i, t)| (self.types.tuple_offset(ts, i), t.clone())).collect(),
            (Ty::Struct(s), c) => self.types.structs[*s].cases.iter().flatten().nth(c).map_or(vec![], |i| {
                i.fields.iter().enumerate().map(|(f, (_, t))| (self.types.case_offset(*s, c, f), t.clone())).collect()
            }),
            _ => vec![],
        }
    }
    fn case_text(&self, t: &Ty, case: usize, subs: &[String]) -> String {
        let name = match t {
            Ty::Bool => return if case == 1 { "true" } else { "false" }.into(),
            Ty::Opt(_) if case == 0 => return "none".into(),
            Ty::Opt(_) => "some".into(),
            Ty::Res(t, _) => {
                if case == 1 && **t == Ty::Void { return "ok(_)".into(); }
                if case == 1 { "ok".into() } else { "err".to_string() }
            }
            Ty::Struct(s) => format!("{}.{}", self.types.structs[*s].name, self.types.structs[*s].cases.as_ref().unwrap()[case].name),
            Ty::Tuple(_) => String::new(),
            _ => return String::new(),
        };
        if subs.is_empty() { name } else { format!("{name}({})", subs.join(", ")) }
    }

    /// Checks the pattern against the type.
    fn complete_pattern<T>(&mut self, t: &Ty) -> R<T> {
        let mut out = self.ide.take().unwrap_or_default();
        match t {
            Ty::Struct(i) => for c in self.types.structs[*i].cases.iter().flatten() {
                let n = format!("{}.{}", self.types.structs[*i].name, c.name);
                out.add(&n, ide::Kind::Case, if c.fields.is_empty() { n.clone() } else { format!("{n}({})", c.fields.iter().map(|f| f.0.as_str()).collect::<Vec<_>>().join(", ")) }, None, "");
            },
            Ty::Opt(_) => { out.add("some", ide::Kind::Case, "some(x)".into(), None, "There is a value."); out.add("none", ide::Kind::Case, "none".into(), None, "There is no value."); }
            Ty::Res(..) => { out.add("ok", ide::Kind::Case, "ok(x)".into(), None, "The operation succeeded."); out.add("err", ide::Kind::Case, "err(e)".into(), None, "The operation failed."); }
            Ty::Bool => for b in ["true", "false"] { out.add(b, ide::Kind::Keyword, String::new(), None, ""); },
            _ => {}
        }
        self.ide = Some(out);
        Err(Reported)
    }

    fn pattern(&mut self, p: &Pat, t: &Ty, names: &mut Vec<String>, in_or: bool) -> R<P> {
        let t = t.seen();
        if *t == Ty::Bad { return Err(Reported); }
        // In a pattern, the type is written without its parameters.
        let ts = match t { Ty::Struct(i) => self.types.structs[*i].name.clone(), _ => self.show(t) };
        Ok(match &p.kind {
            PatKind::Any => P::Any,
            PatKind::Bind(n) if self.at_cursor(n) => return self.complete_pattern(t),
            PatKind::Bind(n) => {
                if let Ty::Struct(s) = t {
                    if self.case_index(*s, n).is_some() {
                        return self.err(Diag::new("E0200", p.span, format!("a case is written with its type name: {ts}.{n}")).fix(p.span, format!("{ts}.{n}")));
                    }
                }
                if self.const_id(n).is_some() {
                    return self.err(Diag::new("E0206", p.span, format!("'{n}' is the name of a constant and cannot be used as a new name here")).help(format!("to compare with the constant: x if x == {n} => ...")));
                }
                if in_or { return self.err(Diag::new("E0100", p.span, "patterns separated by '|' cannot introduce names").help("write _ if you do not need the value, otherwise separate the cases")); }
                if names.contains(n) { return self.err(Diag::new("E0206", p.span, format!("'{n}' is written twice in the same pattern"))); }
                names.push(n.clone());
                P::Bind(n.clone(), p.span)
            }
            PatKind::Lit(e) => {
                let (neg, inner) = match &e.kind { ExprKind::Neg(x) => (true, &**x), _ => (false, e) };
                match (&inner.kind, t) {
                    (ExprKind::Bool(b), Ty::Bool) => P::Case(*b as usize, vec![]),
                    (ExprKind::Int(v), Ty::Byte) if !neg && *v < 256 => P::Lit(v.to_string(), Operand::Int(*v as i64)),
                    (ExprKind::Int(v), Ty::Int) if i64::try_from(if neg { -(*v as i128) } else { *v as i128 }).is_ok() => {
                        let v = if neg { -(*v as i128) } else { *v as i128 } as i64;
                        P::Lit(v.to_string(), Operand::Int(v))
                    }
                    (ExprKind::Int(_) | ExprKind::Float(_), Ty::Float) => {
                        let v = match inner.kind { ExprKind::Int(v) => v as f64, ExprKind::Float(v) => v, _ => unreachable!() };
                        // Minus zero equals zero.
                        let v = if neg { -v } else { v } + 0.0;
                        P::Lit(format!("{v:?}"), Operand::Float(v))
                    }
                    (ExprKind::Str(parts), Ty::Str) => {
                        let text = match parts.as_slice() { [StrPart::Text(s)] => s.clone(), _ => String::new() };
                        P::Lit(format!("{text:?}"), Self::text(&text).op)
                    }
                    (_, Ty::Opt(_)) => { let got = self.src.text[p.span.start as usize..p.span.end as usize].to_string(); return self.err(Diag::new("E0202", p.span, format!("the matched value has type {ts}, it can be missing")).fix(p.span, format!("some({got})"))); }
                    _ => {
                        // A constant with the wrong type or size gives the usual error.
                        self.expr_as(e, t)?;
                        return self.err(Diag::new("E0202", p.span, format!("a value of type {ts} cannot be compared with this pattern")));
                    }
                }
            }
            PatKind::None if matches!(t, Ty::Opt(_)) => P::Case(0, vec![]),
            PatKind::Some(x) => match t {
                Ty::Opt(t) => P::Case(1, vec![self.pattern(x, t, names, in_or)?]),
                _ => return self.err(Diag::new("E0202", p.span, format!("'some' is for values that can be missing, this is {ts}"))),
            },
            PatKind::Ok(x) => match t {
                Ty::Res(t, _) if **t == Ty::Void => {
                    if !matches!(x.kind, PatKind::Any) { return self.err(Diag::new("E0202", x.span, "this operation has no value").help("write ok(_)")); }
                    P::Case(1, vec![])
                }
                Ty::Res(t, _) => P::Case(1, vec![self.pattern(x, t, names, in_or)?]),
                _ => return self.err(Diag::new("E0202", p.span, format!("'ok' is for operations that can fail, this is {ts}"))),
            },
            PatKind::Err(x) if matches!(t, Ty::Res(..)) => {
                let Ty::Res(_, e) = t else { unreachable!() };
                P::Case(0, vec![self.pattern(x, e, names, in_or)?])
            }
            PatKind::Tuple(ps) => {
                let Ty::Tuple(ts) = t else {
                    let d = Diag::new("E0202", p.span, format!("the matched value has type {ts}, it is not a tuple"));
                    return self.err(if matches!(t, Ty::Opt(_)) { d.help("wrap it in some(...) first") } else { d });
                };
                if ps.len() != ts.len() { return self.err(Diag::new("E0203", p.span, format!("the tuple has {} values, but {} are written", ts.len(), ps.len())).help("write _ for a value you do not need")); }
                let mut out = vec![];
                for (p, t) in ps.iter().zip(ts) { out.push(self.pattern(p, t, names, in_or)?); }
                P::Case(0, out)
            }
            PatKind::None | PatKind::Err(_) => return self.err(Diag::new("E0202", p.span, format!("a value of type {ts} cannot be in this case"))),
            PatKind::Case(path, subs) => {
                if let ([.., last], Ty::Struct(s)) = (path.as_slice(), t) {
                    if self.at_cursor(last) { return self.complete_type(*s); }
                    if let Some(k) = self.case_index(*s, last) { self.note_case(*s, k, p.span); }
                }
                let (name, ty_path) = path.split_last().unwrap();
                let Ty::Struct(want) = t else {
                    let d = Diag::new("E0202", p.span, format!("the matched value has type {ts}, it is not an enum"));
                    return self.err(if matches!(t, Ty::Opt(_)) { d.help("wrap it in some(...) first") } else { d });
                };
                if ty_path.is_empty() {
                    let d = Diag::new("E0200", p.span, format!("'{name}' cannot be used on its own here"));
                    return self.err(if self.case_index(*want, name).is_some() { d.help(format!("write it with its type name: {ts}.{name}(...)")) } else { d });
                }
                let mut e = Expr { kind: ExprKind::Name(ty_path[0].clone()), span: p.span };
                for n in &ty_path[1..] { e = Expr { kind: ExprKind::Field(Box::new(e), n.clone()), span: p.span }; }
                let Some(id) = self.type_of_path(&e) else { return self.err(Diag::new("E0200", p.span, format!("there is no type named '{}'", ty_path.join(".")))) };
                self.check_type_pub(id, p.span)?;
                if self.structs[id].template != self.structs[*want].template { return self.mismatch(p.span, t, &Ty::Struct(id)); }
                let id = *want;
                let Some(k) = self.case_index(id, name) else {
                    let opts: Vec<String> = self.types.structs[id].cases.iter().flatten().map(|c| c.name.clone()).collect();
                    let s = self.suggest(name, opts.into_iter());
                    let d = Diag::new("E0200", p.span, format!("{ts} has no case '{name}'"));
                    return self.err(match s { Some(s) => d.help(format!("did you mean: {ts}.{s}")), None => d });
                };
                let fields = self.case_fields(t, k);
                let Some(subs) = subs else { return Ok(P::Case(k, fields.iter().map(|_| P::Any).collect())) };
                if subs.len() != fields.len() {
                    return self.err(Diag::new("E0203", p.span, format!("'{ts}.{name}' carries {} value(s), but {} are written", fields.len(), subs.len())).help("write _ for a value you do not need"));
                }
                let mut out = vec![];
                for (s, (_, t)) in subs.iter().zip(&fields) { out.push(self.pattern(s, t.seen(), names, in_or)?); }
                P::Case(k, out)
            }
            PatKind::Or(ps) => {
                let mut out = vec![];
                for p in ps { out.push(self.pattern(p, t, names, true)?); }
                P::Or(out)
            }
        })
    }

    /// If `q` catches a value that none of `rows` does, returns an example of it.
    fn useful(&self, rows: &[Vec<&P>], q: &[&P], tys: &[Ty]) -> Option<Vec<String>> {
        let Some((head, rest)) = q.split_first() else { return rows.is_empty().then(Vec::new) };
        let mut flat: Vec<Vec<&P>> = vec![];
        fn expand<'p>(r: &[&'p P], out: &mut Vec<Vec<&'p P>>) {
            match r[0] { P::Or(ps) => for p in ps { expand(&[&[p], &r[1..]].concat(), out) }, _ => out.push(r.to_vec()) }
        }
        for r in rows { expand(r, &mut flat); }
        let t = &tys[0];
        const ANY: &P = &P::Any;
        let case = |k: usize, subs: &[&P]| -> Option<Vec<String>> {
            let ft: Vec<Ty> = self.case_fields(t, k).into_iter().map(|f| f.1.seen().clone()).collect();
            let n = ft.len();
            let spec: Vec<Vec<&P>> = flat.iter().filter_map(|r| match r[0] {
                P::Case(c, s) if *c == k => Some(s.iter().chain(r[1..].iter().copied()).collect()),
                P::Case(..) => None,
                _ => Some([vec![ANY; n], r[1..].to_vec()].concat()),
            }).collect();
            let w = self.useful(&spec, &[subs, rest].concat(), &[&ft, &tys[1..]].concat())?;
            Some([vec![self.case_text(t, k, &w[..n])], w[n..].to_vec()].concat())
        };
        match head {
            P::Or(ps) => ps.iter().find_map(|p| self.useful(&flat, &[&[p], rest].concat(), tys)),
            P::Case(k, subs) => case(*k, &subs.iter().collect::<Vec<_>>()),
            P::Lit(key, _) => {
                let spec: Vec<Vec<&P>> = flat.iter().filter(|r| match r[0] { P::Lit(k, _) => k == key, _ => true }).map(|r| r[1..].to_vec()).collect();
                let w = self.useful(&spec, rest, &tys[1..])?;
                Some([vec![key.clone()], w].concat())
            }
            P::Any | P::Bind(..) => {
                let seen: Vec<usize> = flat.iter().filter_map(|r| match r[0] { P::Case(k, _) => Some(*k), _ => None }).collect();
                if let Some(n) = self.case_count(t).filter(|_| !seen.is_empty()) {
                    return (0..n).find_map(|k| { let subs = vec![ANY; self.case_fields(t, k).len()]; case(k, &subs) });
                }
                let spec: Vec<Vec<&P>> = flat.iter().filter(|r| matches!(r[0], P::Any | P::Bind(..))).map(|r| r[1..].to_vec()).collect();
                let w = self.useful(&spec, rest, &tys[1..])?;
                Some([vec!["_".to_string()], w].concat())
            }
        }
    }

    /// The part of the value that fits the pattern. If the whole can be moved, so can its part.
    fn part(&mut self, v: &Val, off: usize, ty: Ty) -> Val {
        let p = self.sub(v, off, ty);
        Val { own: if matches!(v.own, Own::Var(_)) { v.own } else { p.own }, ..p }
    }

    /// Jumps to `other` if the value does not fit the pattern.
    fn test(&mut self, p: &P, v: &Val, other: BlockId) {
        if let (P::Case(k, subs), Ty::Tuple(_)) = (p, &v.ty) {
            for (s, (off, t)) in subs.iter().zip(self.case_fields(&v.ty, *k)) { let x = self.sub(v, off, t); self.test(s, &x, other); }
            return;
        }
        let c = match p {
            P::Any | P::Bind(..) => return,
            P::Lit(_, k) => match &v.ty {
                Ty::Str => self.emit(Ty::Bool, Rv::Eq(v.op.clone(), k.clone(), Ty::Str)),
                _ => self.emit(Ty::Bool, Rv::Bin(Op::Eq, v.op.clone(), k.clone())),
            },
            P::Case(k, _) => {
                let tag = self.sub(v, 0, Ty::Int);
                self.emit(Ty::Bool, Rv::Bin(Op::Eq, tag.op, Operand::Int(*k as i64)))
            }
            P::Or(ps) => {
                let yes = self.block();
                for p in ps {
                    let next = self.block();
                    self.test(p, v, next);
                    self.goto(yes);
                    self.switch(next);
                }
                self.goto(other);
                self.switch(yes);
                return;
            }
        };
        let yes = self.block();
        self.end(Term::If(c.op, yes, other));
        self.switch(yes);
        if let P::Case(k, subs) = p {
            for (s, (off, t)) in subs.iter().zip(self.case_fields(&v.ty, *k)) { let x = self.sub(v, off, t); self.test(s, &x, other); }
        }
    }

    fn bind_pattern(&mut self, p: &P, v: &Val, root: Option<Local>) -> R<()> {
        match p {
            P::Bind(n, sp) => self.bind_payload(n, *sp, v.clone(), root),
            P::Case(k, subs) => {
                for (s, (off, t)) in subs.iter().zip(self.case_fields(&v.ty, *k)) { let x = self.part(v, off, t); self.bind_pattern(s, &x, root)?; }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// With `stmt`, the values of the branches are not used.
    fn match_expr(&mut self, target: &Expr, arms: &[Arm], want: Option<&Ty>, stmt: bool, span: Span) -> R<Val> {
        let result = self.temp(Ty::Bad);
        self.scopes.push(Scope::default());
        // An arm that names the whole value needs it as it is.
        let whole_name = arms.iter().any(|a| matches!(a.pat.kind, PatKind::Bind(_)));
        let (v, root) = self.scrutinee(target, !whole_name)?;
        if v.ty == Ty::Void { return self.err(Diag::new("E0202", target.span, "this operation does not produce a value")); }
        let v = Val { op: Operand::Copy(self.place_of(&v)), ..v };
        let mut pats = vec![];
        for a in arms { pats.push(self.pattern(&a.pat, &v.ty, &mut vec![], false)); }
        if pats.iter().any(|p| p.is_err()) { return Err(Reported); }
        let pats: Vec<P> = pats.into_iter().filter_map(|p| p.ok()).collect();

        let tys = [v.ty.clone()];
        let mut rows: Vec<Vec<&P>> = vec![];
        let mut bad = false;
        for (a, p) in arms.iter().zip(&pats) {
            if self.useful(&rows, &[p], &tys).is_none() {
                self.errors.push(Diag::new("E0208", a.pat.span, "this arm can never be reached, the earlier ones already cover these values"));
                bad = true;
            }
            if a.guard.is_none() { rows.push(vec![p]); }
        }
        let missing: Vec<String> = match self.case_count(&v.ty) {
            Some(n) => (0..n).filter_map(|k| {
                let any = P::Case(k, self.case_fields(&v.ty, k).iter().map(|_| P::Any).collect());
                self.useful(&rows, &[&any], &tys).map(|mut w| w.remove(0))
            }).collect(),
            None => self.useful(&rows, &[&P::Any], &tys).into_iter().map(|mut w| w.remove(0)).collect(),
        };
        if !missing.is_empty() {
            let at = Span { start: span.start, end: span.start + 5 };
            let more = if missing.len() > 4 { format!(" and {} more", missing.len() - 4) } else { String::new() };
            let what = if missing == ["_"] { "the remaining values".to_string() } else { missing[..missing.len().min(4)].join(", ") + &more };
            self.errors.push(Diag::new("E0208", at, format!("'match' does not cover every case, missing: {what}")).help("add the missing cases or end with a '_ => ...' arm"));
            bad = true;
        }
        if bad { return Err(Reported); }

        let was_dead = self.dead;
        let mut all_dead = true;
        let mut to = Slot { result, ty: None, want: want.cloned() };
        let join = self.block();
        for (a, p) in arms.iter().zip(&pats) {
            self.dead = false;
            let next = self.block();
            self.test(p, &v, next);
            // An arm that names no part of the value can change it.
            let froze = root.filter(|_| names_part(&a.pat));
            if let Some(r) = froze { self.frozen.push((r, v.own == Own::Borrow)); }
            if let Some(g) = &a.guard {
                self.scopes.push(Scope::default());
                self.bind_pattern(p, &Val { own: Own::Borrow, ..v.clone() }, root)?;
                let c = self.expr_as(g, &Ty::Bool)?;
                let b = self.raw(Ty::Bool);
                self.set_local(b, Rv::Use(c.op));
                self.pop_scope();
                let yes = self.block();
                self.end(Term::If(Operand::Copy(whole(b, Ty::Bool)), yes, next));
                self.switch(yes);
            }
            self.scopes.push(Scope::default());
            self.bind_pattern(p, &v, root)?;
            match &a.body {
                FnBody::Block(b) if stmt => self.block_stmts(b),
                FnBody::Short(s) if stmt => self.stmt_inner(s)?,
                FnBody::Block(b) => self.value_into(Branch::Block(b), &mut to)?,
                FnBody::Short(s) => self.value_into(Branch::Block(std::slice::from_ref(s)), &mut to)?,
            }
            all_dead &= self.dead;
            self.pop_scope();
            if froze.is_some() { self.frozen.pop(); }
            self.goto(join);
            self.switch(next);
        }
        // All cases are covered, this place cannot be reached.
        self.end(Term::Unreachable);
        self.switch(join);
        self.pop_scope();
        self.dead = was_dead || all_dead;
        Ok(self.slot_value(to))
    }

    /// All branches must give the same type.
    fn arm_type(&mut self, ty: &mut Option<Ty>, got: Ty, span: Span) -> R<()> {
        match ty {
            None => *ty = Some(got),
            Some(t) if *t == got => {}
            Some(t) if *t == Ty::Void || got == Ty::Void => {
                return self.err(Diag::new("E0202", span, "some branches produce a value and some do not").help("the last line of a branch is its value"));
            }
            Some(t) => { let t = t.clone(); return self.mismatch(span, &t, &got); }
        }
        Ok(())
    }

    // ---------------------------------------------------------------- Map and json

    fn map_literal(&mut self, items: &[(Expr, Expr)], want: Option<&Ty>, span: Span) -> R<Val> {
        if want == Some(&Ty::Bad) { return Err(Reported); }
        let mut types = match want { Some(Ty::Map(k, v)) => Some(((**k).clone(), (**v).clone())), _ => None };
        if types.is_none() && items.is_empty() {
            return self.err(Diag::new("E0202", span, "the type of this empty Map is unknown").help("write its type: let mut x: Map<str, int> = [:]"));
        }
        let map = self.temp(Ty::Bad);
        // The first entry may set the type, but space is reserved now.
        self.locals[map].ty = Ty::Map(Box::new(Ty::Int), Box::new(Ty::Int));
        self.set_local(map, Rv::Rt("rt_map_new", vec![]));
        let init = (self.cur, self.blocks[self.cur].sts.len() - 1);
        let mut seen: Vec<String> = vec![];
        for (i, (k, e)) in items.iter().enumerate() {
            let key = match &k.kind { ExprKind::Str(p) => match p.as_slice() { [StrPart::Text(t)] => Some(t.clone()), _ => None }, ExprKind::Int(n) => Some(n.to_string()), _ => None };
            if let Some(key) = key {
                if seen.contains(&key) { return self.err(Diag::new("E0206", k.span, format!("key '{key}' is written twice"))); }
                seen.push(key);
            }
            let kv = match &types { Some((t, _)) => self.expr_as(k, &t.clone())?, None => self.expr(k, None)? };
            self.check_key(&kv.ty.clone(), k.span)?;
            let kv = self.protect(k, kv, &[e])?;
            let ev = match &types { Some((_, t)) => self.expr_as(e, &t.clone())?, None => self.expr(e, None)? };
            if ev.ty == Ty::Void { return self.err(Diag::new("E0202", e.span, "this operation does not produce a value")); }
            let (kt, et) = types.get_or_insert((kv.ty.clone(), ev.ty.clone())).clone();
            let mt = Ty::Map(Box::new(kt), Box::new(et));
            if i == 0 { self.locals[map].ty = mt.clone(); }
            let (kv, ev) = (self.own(kv, k.span)?, self.own(ev, e.span)?);
            self.rt(Ty::Void, "rt_map_set", vec![RtArg::Val(Operand::Copy(whole(map, mt.clone()))), RtArg::Ptr(kv), RtArg::Ptr(ev), RtArg::Desc(mt)]);
        }
        let (k, v) = types.unwrap();
        let ty = Ty::Map(Box::new(k), Box::new(v));
        self.locals[map].ty = ty.clone();
        if let St::Set(p, _) = &mut self.blocks[init.0].sts[init.1].0 { p.ty = ty.clone(); }
        Ok(Val { op: Operand::Copy(whole(map, ty.clone())), ty, own: Own::Temp })
    }

    #[allow(clippy::too_many_arguments)]
    fn map_read(&mut self, o: &Expr, v: Val, k: Ty, t: Ty, m: &str, args: &[Arg], span: Span) -> R<Val> {
        const KNOWN: &[&str] = &["len", "is_empty", "get", "contains", "keys", "values", "remove", "clear", "clone", "map", "filter", "count", "sum", "any", "all"];
        if matches!(m, "remove" | "clear") {
            return self.err(Diag::new("E0201", span, format!("'{m}' changes the Map, but this is a temporary value")).help("name it with 'let mut' first"));
        }
        if !KNOWN.contains(&m) {
            if m == "push" || m == "insert" { return self.err(Diag::new("E0200", span, format!("Map has no '{m}'")).help("to add an entry: m[key] = value")); }
            return self.no_method(&v.ty.clone(), m, span, KNOWN);
        }
        self.no_names(args, m, matches!(m, "get" | "contains") as usize, span)?;
        if m == "get" && !self.types.copyable(&t) {
            if self.look != Some(span) { return self.stays(&t, span); }
            let key = self.expr_as(&args[0].value, &k)?;
            let a = self.raw_addr();
            self.set(whole(a, Ty::Int), Rv::Rt("rt_map_look", vec![RtArg::Val(v.op), RtArg::Ptr(key.op), RtArg::Desc(v.ty)]));
            let has = self.emit(Ty::Bool, Rv::Bin(Op::Ne, Operand::Copy(whole(a, Ty::Int)), Operand::Int(0)));
            let root = self.iter_root(o);
            return Ok(self.found(has.op, t, root, span, |_| a));
        }
        let desc = RtArg::Desc(v.ty.clone());
        Ok(match m {
            "len" => self.emit(Ty::Int, Rv::ListLen(v.op)),
            "is_empty" => { let l = self.emit(Ty::Int, Rv::ListLen(v.op)); self.emit(Ty::Bool, Rv::Bin(Op::Eq, l.op, Operand::Int(0))) }
            "keys" => self.rt(Ty::List(Box::new(k)), "rt_map_column", vec![RtArg::Val(v.op), RtArg::Val(Operand::Int(0)), desc]),
            "values" => self.rt(Ty::List(Box::new(t)), "rt_map_column", vec![RtArg::Val(v.op), RtArg::Val(Operand::Int(1)), desc]),
            _ => {
                let key = self.expr_as(&args[0].value, &k)?;
                let (ty, rt) = if m == "get" { (Ty::Opt(Box::new(t)), "rt_map_get") } else { (Ty::Bool, "rt_map_has") };
                self.rt(ty, rt, vec![RtArg::Val(v.op), RtArg::Ptr(key.op), desc])
            }
        })
    }

    fn set_index<T>(&mut self, span: Span) -> R<T> { self.err(Diag::new("E0202", span, "a Set does not support '[ ]'").help("set.contains(x) tells if it is in, set.add(x) puts it in")) }

    fn to_set(&mut self, v: Val, span: Span) -> R<Val> {
        let Ty::List(k) = v.ty.clone() else {
            if v.ty == Ty::Bad { return Err(Reported); }
            let s = self.show(&v.ty);
            return self.err(Diag::new("E0202", span, format!("a Set is made from a List, this is {s}")).help("for example: Set([1, 2, 3])"));
        };
        self.check_key(&k, span)?;
        let ty = Ty::set(*k);
        Ok(self.rt(ty.clone(), "rt_set_new", vec![RtArg::Val(v.op), RtArg::Desc(ty)]))
    }

    fn set_read(&mut self, o: &Expr, v: Val, k: Ty, m: &str, args: &[Arg], span: Span) -> R<Val> {
        if matches!(m, "add" | "remove" | "clear") {
            return self.err(Diag::new("E0201", span, format!("'{m}' changes the Set, but this is a temporary value")).help("name it with 'let mut' first"));
        }
        if !matches!(m, "len" | "is_empty" | "contains" | "to_list") {
            if m == "push" || m == "insert" { return self.err(Diag::new("E0200", span, format!("Set has no '{m}'")).help("to put an item in: set.add(x)")); }
            return self.no_method(&v.ty.clone(), m, span, &["len", "is_empty", "contains", "to_list", "add", "remove", "clear", "clone", "map", "filter", "count", "sum", "min", "max", "any", "all"]);
        }
        if m != "to_list" { return self.map_read(o, v, k, Ty::Void, m, args, span); }
        self.no_names(args, m, 0, span)?;
        let desc = RtArg::Desc(v.ty.clone());
        Ok(self.rt(Ty::List(Box::new(k)), "rt_map_column", vec![RtArg::Val(v.op), RtArg::Val(Operand::Int(0)), desc]))
    }

    fn set_mut(&mut self, o: &Expr, m: &str, args: &[Arg], span: Span) -> R<Val> {
        if m == "clear" { return self.map_mut(o, m, args, span); }
        let Some(st @ Ty::Map(..)) = self.static_ty(o) else { unreachable!() };
        let Ty::Map(k, _) = &st else { unreachable!() };
        self.no_names(args, m, 1, span)?;
        let x = self.expr_as(&args[0].value, k)?;
        let x = self.snapshot(x, args[0].value.span)?;
        let p = self.place_mut(o)?;
        self.touch(o);
        self.span = span;
        let (rt, x) = if m == "add" { ("rt_set_add", self.own(x, args[0].value.span)?) } else { ("rt_set_remove", x.op) };
        Ok(self.rt(Ty::Bool, rt, vec![RtArg::Val(Operand::Copy(p)), RtArg::Ptr(x), RtArg::Desc(st)]))
    }

    fn map_mut(&mut self, o: &Expr, m: &str, args: &[Arg], span: Span) -> R<Val> {
        let Some(mt @ Ty::Map(..)) = self.static_ty(o) else { unreachable!() };
        let Ty::Map(k, t) = mt.clone() else { unreachable!() };
        self.no_names(args, m, (m == "remove") as usize, span)?;
        let key = match args.first() {
            Some(a) => { let v = self.expr_as(&a.value, &k)?; Some(self.snapshot(v, a.value.span)?) }
            None => None,
        };
        let p = self.place_mut(o)?;
        self.touch(o);
        self.span = span;
        let map = RtArg::Val(Operand::Copy(p));
        Ok(match key {
            Some(k) => self.rt(Ty::Opt(t), "rt_map_remove", vec![map, RtArg::Ptr(k.op), RtArg::Desc(mt)]),
            None => self.rt(Ty::Void, "rt_map_clear", vec![map, RtArg::Desc(mt)]),
        })
    }

    /// Can this type be read and written as json? If not, returns the type that is the problem.
    fn json_problem(&self, t: &Ty, seen: &mut Vec<usize>) -> Option<Ty> {
        match t {
            Ty::Int | Ty::Float | Ty::Bool | Ty::Byte | Ty::Str | Ty::Param(_) => None,
            Ty::Tuple(ts) => ts.iter().find_map(|t| self.json_problem(t, seen)),
            Ty::List(t) | Ty::Opt(t) | Ty::Box(t) => self.json_problem(t, seen),
            Ty::Map(k, v) if **v == Ty::Void => self.json_problem(k, seen),
            Ty::Map(k, v) if **k == Ty::Str => self.json_problem(v, seen),
            Ty::Struct(i) => {
                if seen.contains(i) { return None; }
                seen.push(*i);
                let s = &self.types.structs[*i];
                s.fields.iter().chain(s.cases.iter().flatten().flat_map(|c| &c.fields)).find_map(|(_, t)| self.json_problem(t, seen))
            }
            t => Some(t.clone()),
        }
    }

    /// `cli.parse()` and `cli.parse_from(list)`. The struct or enum that receives the arguments also describes them.
    fn cli_call(&mut self, f: &str, args: &[Arg], want: Option<&Ty>, span: Span) -> R<Val> {
        if !matches!(f, "parse" | "parse_from") { return self.err(Diag::new("E0200", span, format!("'cli.{f}' does not exist")).help("cli.parse() or cli.parse_from(list)")); }
        let own = f == "parse";
        self.no_names(args, &format!("cli.{f}"), !own as usize, span)?;
        let ty = match want { Some(Ty::Res(t, _)) => (**t).clone(), Some(t) => t.clone(), None => Ty::Void };
        if ty == Ty::Bad { return Err(Reported); }
        let Ty::Struct(id) = ty else { return self.err(Diag::new("E0202", span, "the type that receives the arguments is unknown").help("define a struct for them and write its name: let args: Args = cli.parse()")) };
        if let Some(p) = self.json_problem(&ty, &mut vec![]) { let p = self.show(&p); return self.err(Diag::new("E0202", span, format!("{p} cannot be given on the command line"))); }
        let mut spec = self.type_doc(self.structs[id].decl.span) + "\x1f";
        self.cli_spec(id, &mut spec, 0);
        let list = if own { RtArg::Val(Operand::Int(0)) } else { RtArg::Val(self.expr_as(&args[0].value, &Ty::List(Box::new(Ty::Str)))?.op) };
        self.span = span;
        let v = self.rt(res(ty.clone()), "rt_cli_parse", vec![RtArg::Val(Self::text(&spec).op), list, RtArg::Desc(ty.clone())]);
        Ok(if own { self.sub(&v, 1, ty) } else { v })
    }
    /// The description of the fields for `libs/cli.rs`
    fn cli_spec(&self, id: usize, out: &mut String, depth: usize) {
        let d = self.structs[id].decl;
        let item = |out: &mut String, name: &str, span: Span, default: Option<&Expr>, optional: bool| {
            let text = default.map_or("", |e| &self.src.text[e.span.start as usize..e.span.end as usize]);
            *out += &format!("+\x1f{name}\x1f{}\x1f{text}\x1f{}\x1f", self.doc(span), optional as u8);
        };
        let list = |out: &mut String, ps: &[Param], ts: &[(String, Ty)]| for (p, (_, t)) in ps.iter().zip(ts) {
            let t = t.seen();
            item(out, &p.name, p.span, p.default.as_ref(), p.default.is_some());
            *out += "\x1f";
            match t {
                Ty::Struct(i) if depth < 3 => self.cli_spec(*i, out, depth + 1),
                Ty::Opt(t) => if let Ty::Struct(i) = **t { if depth < 3 { self.cli_spec(i, out, depth + 1) } else { *out += ".\x1f"; } } else { *out += ".\x1f"; },
                _ => *out += ".\x1f",
            }
        };
        match (&d.cases, &self.types.structs[id].cases) {
            (Some(cs), Some(ts)) => for (c, t) in cs.iter().zip(ts) {
                item(out, &c.name, c.span, None, false);
                *out += "\x1f";
                list(out, &c.fields, &t.fields);
                *out += ".\x1f";
            },
            _ => list(out, &d.fields, &self.types.structs[id].fields),
        }
        *out += ".\x1f";
    }
    /// The span of a type is its name, the lines are above the word before it.
    fn type_doc(&self, at: Span) -> String {
        self.doc(Span { start: self.src.text[..at.start as usize].rfind('\n').map_or(0, |i| i + 1) as u32, end: at.end })
    }
    /// The `///` lines right above a definition that starts its line
    fn doc(&self, at: Span) -> String {
        let text = &self.src.text[..at.start as usize];
        let (above, line) = text.rsplit_once('\n').unwrap_or(("", text));
        if !matches!(line.trim(), "" | "pub") { return String::new(); }
        let mut docs: Vec<&str> = above.lines().rev().map(|l| l.trim()).take_while(|l| l.starts_with("///")).map(|l| l[3..].trim()).collect();
        docs.reverse();
        docs.join(" ")
    }

    /// A query of `sqlite`. Its values are sent beside the text, so they can never become a part of the command.
    fn sql_call(&mut self, o: &Expr, m: &str, args: &[Arg], want: Option<&Ty>, span: Span) -> R<Val> {
        if let (Some(i), true) = (self.static_ty(o).and_then(|t| self.find_method(&t, m)), self.ide.is_some()) { self.note(span, m, |l| l.fn_text(i), Some(self.fns[i].decl.span)); }
        self.no_names(args, m, 1, span)?;
        let a = &args[0].value;
        let mut values = vec![];
        let sql = match &a.kind {
            ExprKind::Str(ps) => {
                let (texts, given) = self.query_parts(ps)?;
                values = given;
                let mut sql = texts[0].clone();
                for (i, t) in texts[1..].iter().enumerate() { sql += &format!("?{}{t}", i + 1); }
                Self::text(&sql)
            }
            ExprKind::Name(n) if m != "raw" && !(self.lookup(n).is_none() && self.const_id(n).is_some()) => return self.not_sql(a.span),
            ExprKind::Name(_) => self.expr_as(a, &Ty::Str)?,
            _ if m == "raw" => self.expr_as(a, &Ty::Str)?,
            _ => return self.not_sql(a.span),
        };
        let part = |kind: ExprKind| Expr { kind, span };
        let list = part(ExprKind::List(values));
        let db = self.expr(&part(ExprKind::Field(Box::new(o.clone()), "db".into())), None)?;
        let list = self.expr_as(&list, &Ty::List(Box::new(Ty::Str)))?;
        self.span = span;
        if m == "run" {
            let l = self.raw(Ty::Tuple(vec![db.ty.clone(), Ty::Str, list.ty.clone()]));
            self.set_local(l, Rv::Pack(vec![db.op, sql.op, list.op]));
            return Ok(self.rt(res(Ty::Int), "sqlite_run", vec![RtArg::Ptr(Operand::Copy(whole(l, Ty::Tuple(vec![db.ty, Ty::Str, list.ty]))))]));
        }
        let ty = match want {
            Some(Ty::Res(t, _)) => (**t).clone(),
            Some(t) => t.clone(),
            None => {
                let any = Ty::Struct(self.types.structs.iter().position(|s| s.name == crate::runtime::VALUE).expect("the json library is loaded"));
                let row = Ty::Map(Box::new(Ty::Str), Box::new(any));
                if m == "one" { row } else { Ty::List(Box::new(row)) }
            }
        };
        if ty == Ty::Bad { return Err(Reported); }
        if let (true, false) = (m != "one", matches!(ty, Ty::List(_))) { let t = self.show(&ty); return self.err(Diag::new("E0202", span, format!("'{m}' gives a List of rows, not {t}")).help("for a single row or value use 'one'")); }
        if let Some(p) = self.json_problem(&ty, &mut vec![]) { let p = self.show(&p); return self.err(Diag::new("E0202", span, format!("{p} cannot be read from a database"))); }
        Ok(self.rt(res(ty.clone()), "rt_sqlite_read", vec![RtArg::Val(db.op), RtArg::Val(sql.op), RtArg::Val(list.op), RtArg::Val(Operand::Int((m == "one") as i64)), RtArg::Desc(ty)]))
    }
    /// The text of a query around its values, and the values, each turned into json while the program runs
    fn query_parts(&mut self, ps: &[StrPart]) -> R<(Vec<String>, Vec<Expr>)> {
        let (mut texts, mut values, mut quotes) = (vec![String::new()], vec![], 0);
        for p in ps {
            match p {
                StrPart::Text(t) => { quotes += t.matches('\'').count(); texts.last_mut().unwrap().push_str(t); }
                StrPart::Expr(e) => {
                    if quotes % 2 == 1 {
                        return self.err(Diag::new("E0217", e.span, "a value inside quotes would not be recognized").help("leave out the '' around it, the value is sent separately; for a part of a text: like {\"%{word}%\"}"));
                    }
                    let span = e.span;
                    values.push(Expr { kind: ExprKind::Call(Box::new(Expr { kind: ExprKind::Name("$param".into()), span }), vec![Arg { name: None, value: e.clone(), is_mut: false }]), span });
                    texts.push(String::new());
                }
            }
        }
        Ok((texts, values))
    }
    /// `sql.Query`, the type of a query for databases that come as a package
    fn is_query(&self, t: &Ty) -> bool { matches!(t, Ty::Struct(i) if self.types.structs[*i].name == "Query" && self.modules[self.structs[*i].module].std) }
    /// A text written here becomes a query with its values beside it. A text made elsewhere never does.
    fn query(&mut self, e: &Expr, ty: &Ty) -> R<Val> {
        let ps = match &e.kind {
            ExprKind::Str(ps) => ps.clone(),
            ExprKind::Name(n) if self.lookup(n).is_none() && let Some(i) = self.const_id(n) && let ExprKind::Str(ps) = &self.consts[i].1.value.kind && ps.iter().all(|p| matches!(p, StrPart::Text(_))) => ps.clone(),
            _ => {
                let v = self.expr(e, Some(ty))?;
                return if v.ty == Ty::Str { self.not_sql(e.span) } else { self.coerce(v, ty, e.span) };
            }
        };
        let (texts, values) = self.query_parts(&ps)?;
        let part = |kind: ExprKind| Expr { kind, span: e.span };
        let texts = part(ExprKind::List(texts.into_iter().map(|t| part(ExprKind::Str(vec![StrPart::Text(t)]))).collect()));
        let Ty::Struct(id) = *ty else { unreachable!() };
        let given = |n: &str, value| Arg { name: Some(n.into()), value, is_mut: false };
        self.construct(id, e, &[given("texts", texts), given("values", part(ExprKind::List(values)))], Some(ty), e.span)
    }
    fn not_sql<T>(&mut self, span: Span) -> R<T> {
        self.err(Diag::new("E0217", span, "the query must be written here as a text, so that values cannot change its meaning")
            .help("put values into it with {}: db.query(\"select * from users where name = {name}\"); for a query made elsewhere there is db.raw(sql)"))
    }

    /// `json.schema(User)`: the form of a type, known before the program runs
    fn schema_call(&mut self, a: &Expr, span: Span) -> R<Val> {
        let name = match &a.kind {
            ExprKind::Name(n) if self.lookup(n).is_none() => Some((None, n)),
            ExprKind::Field(o, n) if self.module_of(o).is_some() => root_name(o).map(|m| (Some(m.to_string()), n)),
            _ => None,
        };
        let Some((module, n)) = name else { return self.err(Diag::new("E0202", a.span, "the name of a type is expected here").help("for example: json.schema(User)")) };
        let ty = self.ty(&TypeExpr { kind: TypeKind::Name(module, n.clone(), vec![]), span: a.span });
        if ty == Ty::Bad { return Err(Reported); }
        if let Some(p) = self.json_problem(&ty, &mut vec![]) { let p = self.show(&p); return self.err(Diag::new("E0202", a.span, format!("{p} cannot be written as json"))); }
        let (mut used, mut done) = (vec![], vec![]);
        let mut text = self.schema(&ty, "", &mut used);
        // Types with a name are described once, so a type can contain itself.
        while let Some(id) = used.iter().copied().find(|i| !done.iter().any(|(d, _)| d == i)) {
            let s = self.schema_of(id, &mut used);
            done.push((id, s));
        }
        if !done.is_empty() {
            let defs: Vec<String> = done.iter().map(|(i, s)| format!("{}:{s}", quoted(&self.schema_name(*i, &used)))).collect();
            text.pop();
            text += &format!(",\"$defs\":{{{}}}}}", defs.join(","));
        }
        self.span = span;
        let value = Ty::Struct(self.types.structs.iter().position(|s| s.name == crate::runtime::VALUE).expect("the json library is loaded"));
        let v = self.rt(res(value.clone()), "rt_json_parse", vec![RtArg::Val(Self::text(&text).op), RtArg::Desc(value.clone())]);
        Ok(self.sub(&v, 1, value))
    }
    /// The name of a type in the schema. A number is added if two files have a type with the same name.
    fn schema_name(&self, id: usize, used: &[usize]) -> String {
        let name = self.show(&Ty::Struct(id));
        match used.iter().filter(|i| self.show(&Ty::Struct(**i)) == name).position(|i| *i == id) { Some(n) if n > 0 => format!("{name} {}", n + 1), _ => name }
    }
    /// `about`: the `///` lines of the field that has this type
    fn schema(&self, t: &Ty, about: &str, used: &mut Vec<usize>) -> String {
        let mut inner = |t: &Ty| self.schema(t, "", used);
        let s = match t {
            Ty::Int => "\"type\":\"integer\"".into(),
            Ty::Float => "\"type\":\"number\"".into(),
            Ty::Bool => "\"type\":\"boolean\"".into(),
            Ty::Str => "\"type\":\"string\"".into(),
            Ty::Byte => "\"type\":\"integer\",\"minimum\":0,\"maximum\":255".into(),
            Ty::Box(t) => return self.schema(t, about, used),
            Ty::Opt(t) => format!("\"anyOf\":[{},{{\"type\":\"null\"}}]", inner(t)),
            Ty::List(t) => format!("\"type\":\"array\",\"items\":{}", inner(t)),
            Ty::Tuple(ts) => format!("\"type\":\"array\",\"prefixItems\":[{}],\"items\":false,\"minItems\":{n},\"maxItems\":{n}", ts.iter().map(inner).collect::<Vec<_>>().join(","), n = ts.len()),
            Ty::Map(k, v) if **v == Ty::Void => format!("\"type\":\"array\",\"items\":{},\"uniqueItems\":true", inner(k)),
            Ty::Map(_, v) => format!("\"type\":\"object\",\"additionalProperties\":{}", inner(v)),
            Ty::Struct(i) if self.types.structs[*i].name == crate::runtime::VALUE => String::new(),
            Ty::Struct(i) => {
                if !used.contains(i) { used.push(*i); }
                format!("\"$ref\":{}", quoted(&format!("#/$defs/{}", self.schema_name(*i, used))))
            }
            _ => String::new(),
        };
        let about = if about.is_empty() { String::new() } else { format!("{}\"description\":{}", if s.is_empty() { "" } else { "," }, quoted(about)) };
        format!("{{{s}{about}}}")
    }
    fn schema_of(&self, id: usize, used: &mut Vec<usize>) -> String {
        let (d, t) = (self.structs[id].decl, &self.types.structs[id]);
        let object = |ps: &[Param], ts: &[(String, Ty)], used: &mut Vec<usize>| {
            let fields: Vec<String> = ps.iter().zip(ts).map(|(p, (n, t))| format!("{}:{}", quoted(n), self.schema(t, &self.doc(p.span), used))).collect();
            // A missing field takes its default, or `none`.
            let needed: Vec<String> = ps.iter().zip(ts).filter(|(p, (_, t))| p.default.is_none() && !matches!(t.seen(), Ty::Opt(_))).map(|(p, _)| quoted(&p.name)).collect();
            format!("\"type\":\"object\",\"properties\":{{{}}},\"required\":[{}],\"additionalProperties\":false", fields.join(","), needed.join(","))
        };
        let about = |at: Span| match self.type_doc(at) { a if a.is_empty() => a, a => format!(",\"description\":{}", quoted(&a)) };
        let s = match (&d.cases, &t.cases) {
            (Some(cs), Some(ts)) => format!("\"anyOf\":[{}]", cs.iter().zip(ts).map(|(c, t)| {
                let name = quoted(&c.name);
                if t.fields.is_empty() { return format!("{{\"const\":{name}{}}}", about(c.span)); }
                format!("{{\"type\":\"object\",\"properties\":{{{name}:{{{}}}}},\"required\":[{name}],\"additionalProperties\":false{}}}", object(&c.fields, &t.fields, used), about(c.span))
            }).collect::<Vec<_>>().join(",")),
            _ => object(&d.fields, &t.fields, used),
        };
        format!("{{{s}{}}}", about(d.span))
    }

    /// `json`, `csv`, `toml` and `yaml`: from text to a type and back
    fn data_call(&mut self, m: &str, f: &str, args: &[Arg], want: Option<&Ty>, span: Span) -> R<Val> {
        let known = TYPED.iter().find(|t| t.0 == m).map_or(&[][..], |t| t.1);
        if !known.contains(&f) {
            return self.err(Diag::new("E0200", span, format!("'{m}.{f}' does not exist")).help(format!("there is {}", known.iter().filter(|k| !k.starts_with('$')).map(|k| format!("{m}.{k}")).collect::<Vec<_>>().join(", "))));
        }
        // Only csv has a second argument, the character between the cells.
        let (args, sep) = match args { [a, s] if m == "csv" && !s.is_mut && s.name.as_ref().is_none_or(|n| n == "separator") => (std::slice::from_ref(a), Some(&s.value)), _ => (args, None) };
        self.no_names(args, &format!("{m}.{f}"), 1, span)?;
        let a = &args[0].value;
        if f == "schema" { return self.schema_call(a, span); }
        let v = if f == "parse" { self.expr_as(a, &Ty::Str)? } else { self.expr(a, None)? };
        let v = match sep { Some(s) => self.protect(a, v, &[s])?, None => v };
        let sep = match sep { Some(s) => self.expr_as(s, &Ty::Str)?.op, None => Self::text(",").op };
        let ty = match (f, want) {
            ("parse", Some(Ty::Res(t, _))) => (**t).clone(),
            ("parse", Some(t)) => t.clone(),
            ("parse", None) => return self.err(Diag::new("E0202", span, format!("the type to read from {m} is unknown")).help(match m {
                "csv" => "write the type: let users: List<User> = csv.parse(text)?".to_string(),
                m => format!("write the type: let user: User = {m}.parse(text)?"),
            })),
            _ => v.ty.clone(),
        };
        if ty == Ty::Bad { return Err(Reported); }
        if let Some(p) = self.json_problem(&ty, &mut vec![]) {
            let p = self.show(&p);
            return self.err(Diag::new("E0202", span, format!("{p} cannot be written as {m}")).help(format!("in {m}, a Map key can only be str")));
        }
        let object = |t: &Ty| match t { t if t.is_set() => false, Ty::Map(..) => true, Ty::Struct(i) => self.types.structs[*i].cases.is_none() || self.types.structs[*i].name == crate::runtime::VALUE, _ => false };
        let row = |t: &Ty| object(t) || matches!(t, Ty::List(_) | Ty::Tuple(_)) || t.is_set();
        let problem = match (m, &ty) {
            ("toml", t) if !object(t) => Some("is not a struct or a Map, and a toml file always has names at the top"),
            ("csv", Ty::List(t)) if row(t) => None,
            ("csv", _) => Some("does not fit csv, it needs a List of structs, maps, lists or tuples"),
            _ => None,
        };
        if let Some(p) = problem { let t = self.show(&ty); return self.err(Diag::new("E0202", span, format!("{t} {p}"))); }
        self.span = span;
        if m != "json" {
            let form = RtArg::Val(Operand::Int(match m { "csv" => crate::libs::data::CSV, "toml" => crate::libs::data::TOML, _ => crate::libs::data::YAML }));
            return Ok(if f == "parse" { self.rt(res(ty.clone()), "rt_data_parse", vec![RtArg::Val(v.op), RtArg::Val(sep), form, RtArg::Desc(ty)]) }
                else { self.rt(Ty::Str, "rt_data_text", vec![RtArg::Ptr(v.op), RtArg::Val(sep), form, RtArg::Desc(ty)]) });
        }
        if f == "parse" { return Ok(self.rt(res(ty.clone()), "rt_json_parse", vec![RtArg::Val(v.op), RtArg::Desc(ty)])); }
        let text = self.rt(Ty::Str, "rt_json_text", vec![RtArg::Ptr(v.op), RtArg::Desc(ty), RtArg::Val(Operand::Int(match f { "pretty" => 1, "$param" => 2, _ => 0 }))]);
        if f != "value" { return Ok(text); }
        // Any value that can be written can also be read as a json.Value, this never fails.
        let id = self.types.structs.iter().position(|s| s.name == crate::runtime::VALUE).expect("the json library is loaded");
        let v = self.rt(res(Ty::Struct(id)), "rt_json_parse", vec![RtArg::Val(text.op), RtArg::Desc(Ty::Struct(id))]);
        Ok(self.sub(&v, 1, Ty::Struct(id)))
    }
}

fn quoted(s: &str) -> String { let mut out = String::new(); crate::json::quote(&mut out, s); out }

/// `db.one(...)` of `sqlite` decides by the wanted type if a missing row is an error, so it has to see the whole type.
fn one_row(e: &Expr) -> bool {
    match &e.kind { ExprKind::Try(a) => one_row(a), ExprKind::Call(c, _) => matches!(&c.kind, ExprKind::Field(_, m) if m == "one"), _ => false }
}

/// Do both mean the same variable, or the same field of it?
fn same_name(a: &Expr, b: &Expr) -> bool {
    match (&a.kind, &b.kind) {
        (ExprKind::Name(a), ExprKind::Name(b)) => a == b,
        (ExprKind::Field(a, f), ExprKind::Field(b, g)) => f == g && same_name(a, b),
        _ => false,
    }
}
