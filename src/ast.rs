//! The syntax tree.
use crate::diag::Span;

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp { Add, Sub, Mul, Div, Rem, Eq, Ne, Lt, Le, Gt, Ge, And, Or }

#[derive(Clone, Debug)]
pub enum ExprKind {
    Int(u64),
    Float(f64),
    Bool(bool),
    None,
    Str(Vec<StrPart>),
    Name(String),
    List(Vec<Expr>),
    Map(Vec<(Expr, Expr)>),
    Tuple(Vec<Expr>),
    Match(Box<Expr>, Vec<Arm>),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    /// In `list[2..]` the end is `None`.
    Range { from: Box<Expr>, to: Box<Expr>, inclusive: bool },
    Call(Box<Expr>, Vec<Arg>),
    Field(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Try(Box<Expr>),
    OrElse(Box<Expr>, Box<OrRhs>),
    Lambda(Box<Lambda>),
    If(Box<Cond>, Box<Expr>, Box<Expr>),
    /// `{ ... }` as a branch: the last line gives the value
    Block(Vec<Stmt>),
    /// `spawn f(x)` or `spawn { ... }` (a short function without parameters)
    Spawn(Box<Expr>),
    Unsafe(Box<Expr>),
}

#[derive(Clone, Debug)]
pub struct Arm { pub pat: Pat, pub guard: Option<Expr>, pub body: FnBody }

#[derive(Clone, Debug)]
pub struct Pat { pub kind: PatKind, pub span: Span }

#[derive(Clone, Debug)]
pub enum PatKind {
    Any,
    Bind(String),
    /// A number, text or bool literal
    Lit(Expr),
    None,
    Some(Box<Pat>),
    Ok(Box<Pat>),
    Err(Box<Pat>),
    /// `Type.case(...)`: the parts of the name and the inner patterns
    Case(Vec<String>, Option<Vec<Pat>>),
    Tuple(Vec<Pat>),
    Or(Vec<Pat>),
}

#[derive(Clone, Debug)]
pub enum StrPart { Text(String), Expr(Expr) }

#[derive(Clone, Debug)]
pub enum OrRhs { Expr(Expr), Jump(Stmt) }

#[derive(Clone, Debug)]
pub struct Arg {
    pub name: Option<String>,
    pub is_mut: bool,
    pub value: Expr,
}

#[derive(Clone, Debug)]
pub struct Lambda { pub params: Vec<LParam>, pub body: FnBody }

#[derive(Clone, Debug)]
pub struct LParam { pub name: String, pub is_mut: bool, pub span: Span }

#[derive(Clone, Debug)]
pub enum FnBody {
    Block(Vec<Stmt>),
    /// `=> expression` or `=> target = value`
    Short(Box<Stmt>),
}

#[derive(Clone, Debug)]
pub enum Cond {
    Expr(Expr),
    /// `let x = value` or `let mut x = value`
    Let { name: String, span: Span, is_mut: bool, value: Expr },
    /// `let x = value && ...`
    And(Box<Cond>, Box<Cond>),
}

#[derive(Clone, Debug)]
pub struct Stmt { pub kind: StmtKind, pub span: Span }

#[derive(Clone, Debug)]
pub enum StmtKind {
    Let { name: String, name_span: Span, is_mut: bool, ty: Option<TypeExpr>, value: Expr },
    /// `let (a, mut b) = ...`
    LetTuple { names: Vec<LParam>, value: Expr },
    Assign { target: Expr, op: Option<BinOp>, value: Expr },
    Expr(Expr),
    If(Cond, Vec<Stmt>, Vec<Stmt>),
    While(Cond, Vec<Stmt>),
    /// `for x in`, `for i, x in` or `for key, value in`. `is_mut` belongs to the last name.
    /// For `for (a, b) in`, `parts` is filled and `name` is empty.
    For { first: Option<(String, Span)>, parts: Vec<LParam>, name: String, is_mut: bool, name_span: Span, iter: Expr, body: Vec<Stmt> },
    Return(Option<Expr>),
    Fail(Expr),
    Break,
    Continue,
    Unsafe(Vec<Stmt>),
}

#[derive(Clone, Debug)]
pub struct TypeExpr { pub kind: TypeKind, pub span: Span }

#[derive(Clone, Debug)]
pub enum TypeKind { /// `utils.User` also carries the module name.
    Name(Option<String>, String, Vec<TypeExpr>), Opt(Box<TypeExpr>),
    /// `T!` or `T!E`
    Res(Box<TypeExpr>, Option<Box<TypeExpr>>),
    Tuple(Vec<TypeExpr>), Fn(Vec<TypeExpr>, Option<Box<TypeExpr>>) }

/// One parameter inside `<T: Named + Ord>`
#[derive(Clone, Debug)]
pub struct Generic { pub name: String, pub span: Span, pub bounds: Vec<Bound> }

/// The trait name, with the file name if there is one
#[derive(Clone, Debug)]
pub struct Bound { pub module: Option<String>, pub name: String, pub span: Span }

#[derive(Clone, Debug)]
pub struct TraitDecl { pub is_pub: bool, pub name: String, pub span: Span, pub methods: Vec<TraitFn> }

/// A method with a body is ready-made for the types that do not write it.
#[derive(Clone, Debug)]
pub struct TraitFn { pub decl: FnDecl, pub has_body: bool }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode { Read, Mut, Take }

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub mode: Mode,
    /// Empty for `self`.
    pub ty: Option<TypeExpr>,
    pub default: Option<Expr>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct FnDecl {
    pub is_pub: bool,
    pub name: String,
    pub span: Span,
    pub generics: Vec<Generic>,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    pub body: FnBody,
}

#[derive(Clone, Debug)]
pub struct StructDecl {
    pub is_pub: bool,
    pub name: String,
    pub span: Span,
    pub generics: Vec<Generic>,
    pub traits: Vec<Bound>,
    pub fields: Vec<Param>,
    /// Only for `enum`
    pub cases: Option<Vec<CaseDecl>>,
    pub methods: Vec<FnDecl>,
}

#[derive(Clone, Debug)]
pub struct CaseDecl { pub name: String, pub span: Span, pub fields: Vec<Param> }

#[derive(Clone, Debug)]
pub struct ImportDecl { pub path: Vec<String>, pub span: Span }

#[derive(Clone, Debug)]
pub struct TestDecl { pub name: String, pub span: Span, pub body: Vec<Stmt> }

#[derive(Clone, Debug)]
pub struct ConstDecl { pub is_pub: bool, pub name: String, pub span: Span, pub ty: Option<TypeExpr>, pub value: Expr }

/// `extern "C" link "m" { fn cos(x: float) -> float }`
#[derive(Clone, Debug)]
pub struct ExternFn { pub lib: String, pub name: String, pub span: Span, pub params: Vec<Param>, pub ret: Option<TypeExpr> }

#[derive(Clone, Debug, Default)]
/// The contents of one file
pub struct Program {
    pub imports: Vec<ImportDecl>,
    pub tests: Vec<TestDecl>,
    pub fns: Vec<FnDecl>,
    pub structs: Vec<StructDecl>,
    pub traits: Vec<TraitDecl>,
    pub consts: Vec<ConstDecl>,
    pub externs: Vec<ExternFn>,
    pub script: Vec<Stmt>,
}
