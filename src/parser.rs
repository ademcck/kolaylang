//! Builds the syntax tree from the tokens. After an error it goes on from the next line.
use crate::ast::*;
use crate::diag::{Diag, Span};
use crate::lexer::{StrTok, Tok, Token};

type R<T> = Result<T, Diag>;

pub struct Parser {
    toks: Vec<Token>,
    pos: usize,
    /// The number of open ( and [. If above zero, a line end does not end the statement.
    depth: usize,
    nesting: usize,
    /// The places of the `<` `>` that open and close type parameters and of split `!=` signs (for `kolay fmt`)
    pub angles: Vec<u32>,
    pub errors: Vec<Diag>,
}

pub fn parse(toks: Vec<Token>) -> (Program, Vec<Diag>) {
    let (prog, errors, _) = parse_with_angles(toks);
    (prog, errors)
}

pub fn parse_with_angles(toks: Vec<Token>) -> (Program, Vec<Diag>, Vec<u32>) {
    let mut p = Parser { toks, pos: 0, depth: 0, nesting: 0, angles: vec![], errors: vec![] };
    let prog = p.program();
    (prog, p.errors, p.angles)
}

impl Parser {
    fn tok(&self) -> &Tok { &self.toks[self.pos].tok }
    fn span(&self) -> Span { self.toks[self.pos].span }
    fn prev_span(&self) -> Span { self.toks[self.pos.saturating_sub(1)].span }
    fn next_tok(&self) -> &Tok { &self.toks[(self.pos + 1).min(self.toks.len() - 1)].tok }
    fn bump(&mut self) -> Token {
        let t = self.toks[self.pos].clone();
        if self.pos + 1 < self.toks.len() { self.pos += 1; }
        t
    }
    fn is(&self, s: &str) -> bool { matches!(self.tok(), Tok::Sym(x) | Tok::Key(x) if *x == s) }
    fn next_is(&self, s: &str) -> bool { matches!(self.next_tok(), Tok::Sym(x) | Tok::Key(x) if *x == s) }
    fn eat(&mut self, s: &str) -> bool {
        let y = self.is(s);
        if y { self.bump(); }
        y
    }
    fn describe(&self) -> String {
        match self.tok() {
            Tok::Name(n) => format!("'{n}'"),
            Tok::Key(k) | Tok::Sym(k) => format!("'{k}'"),
            Tok::Int(_) | Tok::Float(_) => "a number".into(),
            Tok::Str(_) => "a string".into(),
            Tok::Eof => "the end of the file".into(),
        }
    }
    fn unexpected(&self, want: &str) -> Diag {
        let d = Diag::new("E0100", self.span(), format!("expected {want}, found {}", self.describe()));
        match self.tok() {
            Tok::Name(n) if n == "and" => d.help("write '&&' to require both conditions").fix(self.span(), "&&"),
            _ => d,
        }
    }
    fn expect(&mut self, s: &str) -> R<Span> {
        if self.is(s) { Ok(self.bump().span) } else { Err(self.unexpected(&format!("'{s}'"))) }
    }
    fn name(&mut self, what: &str) -> R<(String, Span)> {
        match self.tok().clone() {
            Tok::Name(n) => Ok((n, self.bump().span)),
            Tok::Key(k) => Err(Diag::new("E0100", self.span(), format!("'{k}' is a keyword and cannot be used as {what}"))),
            _ => Err(self.unexpected(what)),
        }
    }
    /// Did the line end before this token?
    fn line_ended(&self) -> bool { self.depth == 0 && self.toks[self.pos].nl }

    fn end_of_stmt(&mut self) -> R<()> {
        if self.toks[self.pos].nl || self.is("}") || *self.tok() == Tok::Eof { return Ok(()); }
        let d = self.unexpected("a new line");
        Err(if self.is("=") { d } else { d.help("each statement goes on its own line") })
    }

    /// Skip the line with the error. Curly brackets are skipped in balance.
    fn recover(&mut self, start: usize) {
        self.depth = 0;
        if self.pos == start { self.bump(); }
        // Take into account the blocks opened in the skipped part.
        let mut open = 0i32;
        for t in &self.toks[start..self.pos] {
            match t.tok { Tok::Sym("{") => open += 1, Tok::Sym("}") => open -= 1, _ => {} }
        }
        while *self.tok() != Tok::Eof {
            if open <= 0 && (self.toks[self.pos].nl || self.is("}")) { return; }
            if self.is("{") { open += 1; }
            if self.is("}") { open -= 1; }
            self.bump();
        }
    }

    fn program(&mut self) -> Program {
        let mut p = Program::default();
        while *self.tok() != Tok::Eof {
            let start = self.pos;
            if let Err(d) = self.item(&mut p) {
                self.errors.push(d);
                self.recover(start);
                if self.is("}") { self.bump(); }
            }
        }
        p
    }

    fn item(&mut self, p: &mut Program) -> R<()> {
        let sp = self.span();
        let is_pub = self.eat("pub");
        if is_pub && !matches!(self.tok(), Tok::Key("fn" | "struct" | "enum" | "trait" | "const")) {
            return Err(Diag::new("E0100", sp, "'pub' can only come before fn, struct, enum, trait and const"));
        }
        match self.tok().clone() {
            Tok::Key("fn") => { let mut f = self.fn_decl()?; f.is_pub = is_pub; p.fns.push(f); }
            Tok::Key("struct" | "enum") => { let mut s = self.struct_decl()?; s.is_pub = is_pub; p.structs.push(s); }
            Tok::Key("import") => {
                self.bump();
                let (first, a) = self.name("a file name")?;
                let (mut path, mut span) = (vec![first], a);
                while self.eat(".") { let (n, b) = self.name("a file name")?; path.push(n); span = a.to(b); }
                p.imports.push(ImportDecl { path, span });
            }
            Tok::Key("test") => {
                self.bump();
                let span = self.span();
                let name = match self.tok().clone() {
                    Tok::Str(p) => match p.as_slice() {
                        [StrTok::Text(t)] => t.clone(),
                        _ => return Err(Diag::new("E0100", span, "a test name must be a plain string")),
                    },
                    _ => return Err(self.unexpected("a test name").help("for example: test \"doubles a number\" { ... }")),
                };
                self.bump();
                p.tests.push(TestDecl { name, span, body: self.block()? });
            }
            Tok::Key("const") => {
                self.bump();
                let (name, span) = self.name("a constant name")?;
                let ty = if self.eat(":") { Some(self.ty()?) } else { None };
                self.expect("=")?;
                let value = self.expr()?;
                p.consts.push(ConstDecl { is_pub, name, span, ty, value });
            }
            Tok::Key("trait") => { let mut t = self.trait_decl()?; t.is_pub = is_pub; p.traits.push(t); }
            Tok::Key("extern") => self.externs(p)?,
            Tok::Key("export") => return Err(Diag::new("E0101", sp, "'export' is a reserved word and has no meaning yet")),
            _ => { let s = self.stmt()?; p.script.push(s); }
        }
        self.end_of_stmt()
    }

    /// `extern "C" link "sqlite3" { fn name(x: int) -> int }`
    fn externs(&mut self, p: &mut Program) -> R<()> {
        self.expect("extern")?;
        let text = |p: &mut Self, what: &str| -> R<String> {
            let t = match p.tok() { Tok::Str(s) => match s.as_slice() { [StrTok::Text(t)] if !t.is_empty() => Some(t.clone()), _ => None }, _ => None };
            match t { Some(t) => { p.bump(); Ok(t) } None => Err(p.unexpected(what).help("for example: extern \"C\" link \"sqlite3\" { ... }")) }
        };
        let at = self.span();
        if text(self, "\"C\"")? != "C" { return Err(Diag::new("E0100", at, "only \"C\" functions can be linked")); }
        let lib = if matches!(self.tok(), Tok::Name(n) if n == "link") { self.bump(); text(self, "a library name")? } else { "c".into() };
        self.expect("{")?;
        while !self.is("}") {
            self.expect("fn")?;
            let (name, span) = self.name("a function name")?;
            self.expect("(")?;
            self.depth += 1;
            let mut params = vec![];
            while !self.is(")") {
                if self.is("..") || self.is("...") || self.is("..=") { return Err(Diag::new("E0100", self.span(), "C functions with a variable number of arguments cannot be linked")); }
                let x = self.param(true)?;
                if x.ty.is_none() || x.default.is_some() || x.mode == Mode::Take { return Err(Diag::new("E0100", x.span, "a C function parameter has the form 'name: type' or 'mut name: type'")); }
                params.push(x);
                if !self.eat(",") { break; }
            }
            self.expect(")")?;
            self.depth -= 1;
            let ret = if self.eat("->") { Some(self.ty()?) } else { None };
            p.externs.push(ExternFn { lib: lib.clone(), name, span, params, ret });
            if self.is("{") || self.is("=>") { return Err(self.unexpected("a new line").help("a C function is only declared here, without a body")); }
            if !self.eat(",") && !self.is("}") && !self.toks[self.pos].nl { return Err(self.unexpected("a new line")); }
        }
        self.expect("}")?;
        Ok(())
    }

    fn trait_decl(&mut self) -> R<TraitDecl> {
        self.expect("trait")?;
        let (name, span) = self.name("a trait name")?;
        if self.is("<") { return Err(Diag::new("E0100", self.span(), "a trait takes no type parameters").help("put the parameter on the method itself")); }
        self.expect("{")?;
        let mut methods = vec![];
        while !self.is("}") {
            if !self.is("fn") { return Err(self.unexpected("'fn'").help("a trait can only contain methods")); }
            let (decl, has_body) = self.fn_or_sig(true)?;
            methods.push(TraitFn { decl, has_body });
            if !self.eat(",") && !self.is("}") && !self.toks[self.pos].nl { return Err(self.unexpected("a new line")); }
        }
        self.expect("}")?;
        Ok(TraitDecl { is_pub: false, name, span, methods })
    }

    /// `<T, U: Named + Ord>`
    fn generics(&mut self) -> R<Vec<Generic>> {
        let mut out = vec![];
        if !self.is("<") { return Ok(out); }
        self.angles.push(self.span().start);
        self.bump();
        loop {
            let (name, span) = self.name("a type parameter")?;
            let bounds = if self.eat(":") { self.bounds()? } else { vec![] };
            out.push(Generic { name, span, bounds });
            if !self.eat(",") { break; }
        }
        self.angles.push(self.span().start);
        self.expect(">")?;
        Ok(out)
    }

    fn bounds(&mut self) -> R<Vec<Bound>> {
        let mut out = vec![];
        loop {
            let (mut name, mut span) = self.name("a trait name")?;
            let mut module = None;
            if self.eat(".") {
                let (n, s) = self.name("a trait name")?;
                module = Some(std::mem::replace(&mut name, n));
                span = span.to(s);
            }
            out.push(Bound { module, name, span });
            if !self.eat("+") { return Ok(out); }
        }
    }

    fn fn_decl(&mut self) -> R<FnDecl> { self.fn_or_sig(false).map(|f| f.0) }

    fn fn_or_sig(&mut self, in_trait: bool) -> R<(FnDecl, bool)> {
        self.expect("fn")?;
        let (name, span) = self.name("a function name")?;
        let generics = self.generics()?;
        self.expect("(")?;
        self.depth += 1;
        let mut params = vec![];
        while !self.is(")") {
            params.push(self.param(true)?);
            if !self.eat(",") { break; }
        }
        self.expect(")")?;
        self.depth -= 1;
        let ret = if self.eat("->") { Some(self.ty()?) } else { None };
        // Inside a trait, the body may be left out.
        if in_trait && !self.is("=>") && !self.is("{") {
            return Ok((FnDecl { is_pub: false, name, span, generics, params, ret, body: FnBody::Block(vec![]) }, false));
        }
        let body = if self.eat("=>") {
            FnBody::Short(Box::new(self.short_body()?))
        } else if self.is("{") {
            FnBody::Block(self.block()?)
        } else {
            return Err(self.unexpected("'{' or '=>'"));
        };
        Ok((FnDecl { is_pub: false, name, span, generics, params, ret, body }, true))
    }

    fn param(&mut self, allow_mode: bool) -> R<Param> {
        let start = self.span();
        let mode = if allow_mode && self.eat("mut") { Mode::Mut } else if allow_mode && self.eat("take") { Mode::Take } else { Mode::Read };
        let (name, sp) = self.name("a name")?;
        let span = start.to(sp);
        if name == "self" && allow_mode {
            return Ok(Param { name, mode, ty: None, default: None, span });
        }
        if !self.eat(":") {
            return Err(self.unexpected("':' and a type").help(format!("write the type, for example: {name}: int")));
        }
        let ty = Some(self.ty()?);
        let default = if self.eat("=") { Some(self.expr()?) } else { None };
        Ok(Param { name, mode, ty, default, span })
    }

    fn struct_decl(&mut self) -> R<StructDecl> {
        let is_enum = self.bump().tok == Tok::Key("enum");
        let (name, span) = self.name("a type name")?;
        let generics = self.generics()?;
        let traits = if self.eat(":") { self.bounds()? } else { vec![] };
        self.expect("{")?;
        let (mut fields, mut methods, mut cases) = (vec![], vec![], vec![]);
        while !self.is("}") {
            if self.is("pub") {
                return Err(Diag::new("E0100", self.span(), "'pub' is not written inside a type").help("when the type itself is 'pub', its members are visible too").fix(self.span(), ""));
            }
            if self.is("mut") {
                return Err(Diag::new("E0100", self.span(), "a field has no 'mut'").help("every field can be changed if the variable that holds the value is made with 'let mut'").fix(self.span(), ""));
            }
            if self.is("fn") { methods.push(self.fn_decl()?); } else if is_enum {
                let (name, span) = self.name("a case name")?;
                let mut fields = vec![];
                if self.eat("(") {
                    self.depth += 1;
                    while !self.is(")") {
                        let p = self.param(false)?;
                        if p.default.is_some() { return Err(Diag::new("E0100", p.span, "an enum case cannot have default values")); }
                        fields.push(p);
                        if !self.eat(",") { break; }
                    }
                    self.expect(")")?;
                    self.depth -= 1;
                }
                cases.push(CaseDecl { name, span, fields });
            } else { fields.push(self.param(false)?); }
            if !self.eat(",") && !self.is("}") && !self.toks[self.pos].nl {
                return Err(self.unexpected("a new line or ','"));
            }
        }
        self.expect("}")?;
        if is_enum && cases.is_empty() { return Err(Diag::new("E0100", span, "an enum needs at least one case")); }
        Ok(StructDecl { is_pub: false, name, span, generics, traits, fields, cases: is_enum.then_some(cases), methods })
    }

    fn ty(&mut self) -> R<TypeExpr> {
        self.enter()?;
        let r = self.ty_inner();
        self.nesting -= 1;
        r
    }

    fn ty_inner(&mut self) -> R<TypeExpr> {
        let start = self.span();
        let mut base = self.base_ty()?;
        if self.is("?") {
            let span = start.to(self.bump().span);
            base = TypeExpr { kind: TypeKind::Opt(Box::new(base)), span };
        }
        let span = base.span;
        if self.is("!=") {
            // In `int!=`, the `!=` comes as one token and is split here.
            self.angles.push(self.span().start);
            self.toks[self.pos].tok = Tok::Sym("=");
            self.toks[self.pos].span.start += 1;
            return Ok(TypeExpr { kind: TypeKind::Res(Box::new(base), None), span });
        }
        if self.is("!") {
            self.bump();
            let named = matches!(self.tok(), Tok::Name(_)) && !self.toks[self.pos].nl;
            let error = if named { Some(Box::new(self.base_ty()?)) } else { None };
            return Ok(TypeExpr { kind: TypeKind::Res(Box::new(base), error), span: start.to(self.prev_span()) });
        }
        Ok(base)
    }

    fn base_ty(&mut self) -> R<TypeExpr> {
        let start = self.span();
        if self.eat("(") {
            let mut items = vec![self.ty()?];
            while self.eat(",") { if self.is(")") { break; } items.push(self.ty()?); }
            self.expect(")")?;
            if items.len() == 1 { return Ok(items.pop().unwrap()); }
            return Ok(TypeExpr { kind: TypeKind::Tuple(items), span: start.to(self.prev_span()) });
        }
        if self.eat("fn") {
            self.expect("(")?;
            let mut params = vec![];
            while !self.is(")") {
                if self.is("mut") || self.is("take") { return Err(Diag::new("E0100", self.span(), "parameters in a function type are read-only, 'mut' and 'take' are not allowed")); }
                params.push(self.ty()?);
                if !self.eat(",") { break; }
            }
            self.expect(")")?;
            let ret = if self.eat("->") { Some(Box::new(self.ty()?)) } else { None };
            return Ok(TypeExpr { kind: TypeKind::Fn(params, ret), span: start.to(self.prev_span()) });
        }
        let (mut name, mut span) = self.name("a type name")?;
        let mut module = None;
        if self.is(".") && matches!(self.next_tok(), Tok::Name(_)) {
            self.bump();
            let (n, sp) = self.name("a type name")?;
            module = Some(std::mem::replace(&mut name, n));
            span = start.to(sp);
        }
        let mut args = vec![];
        if self.is("<") {
            self.angles.push(self.span().start);
            self.bump();
            loop {
                args.push(self.ty()?);
                if !self.eat(",") { break; }
            }
            self.angles.push(self.span().start);
            // In `List<int>=`, the `>=` comes as one token and is split here.
            if self.is(">=") {
                self.toks[self.pos].tok = Tok::Sym("=");
                self.toks[self.pos].span.start += 1;
            } else {
                self.expect(">")?;
            }
            span = start.to(self.prev_span());
        }
        Ok(TypeExpr { kind: TypeKind::Name(module, name, args), span })
    }

    fn block(&mut self) -> R<Vec<Stmt>> {
        let open = self.expect("{")?;
        let depth = std::mem::replace(&mut self.depth, 0);
        self.enter()?;
        let mut out = vec![];
        while !self.is("}") {
            if *self.tok() == Tok::Eof {
                return Err(Diag::new("E0100", open, "this '{' is never closed"));
            }
            let start = self.pos;
            match self.stmt().and_then(|s| self.end_of_stmt().map(|_| s)) {
                Ok(s) => out.push(s),
                Err(d) => { self.errors.push(d); self.recover(start); }
            }
        }
        self.bump();
        self.nesting -= 1;
        self.depth = depth;
        Ok(out)
    }

    fn enter(&mut self) -> R<()> {
        self.nesting += 1;
        if self.nesting > 200 { return Err(Diag::new("E0100", self.span(), "the code is nested too deeply")); }
        Ok(())
    }

    fn stmt(&mut self) -> R<Stmt> {
        let start = self.span();
        let kind = match self.tok().clone() {
            Tok::Key("let") => {
                self.bump();
                if self.is("(") {
                    let names = self.name_group()?;
                    self.expect("=")?;
                    let value = self.expr()?;
                    return Ok(Stmt { kind: StmtKind::LetTuple { names, value }, span: start.to(self.prev_span()) });
                }
                let is_mut = self.eat("mut");
                let (name, name_span) = self.name("a variable name")?;
                let ty = if self.eat(":") { Some(self.ty()?) } else { None };
                self.expect("=")?;
                let value = self.expr()?;
                StmtKind::Let { name, name_span, is_mut, ty, value }
            }
            Tok::Key("if") => return self.if_stmt(),
            Tok::Key("while") => {
                self.bump();
                let c = self.cond()?;
                StmtKind::While(c, self.block()?)
            }
            Tok::Key("for") => {
                self.bump();
                let mut is_mut = self.eat("mut");
                let mut parts = vec![];
                let mut first = None;
                let (mut name, mut name_span) = (String::new(), self.span());
                if self.is("(") && !is_mut { parts = self.name_group()?; } else { (name, name_span) = self.name("a variable name")?; }
                if self.is(",") && parts.is_empty() {
                    if is_mut { return Err(Diag::new("E0100", name_span, "the first name cannot be changed").help("'mut' can only come before the second name")); }
                    self.bump();
                    is_mut = self.eat("mut");
                    let (n, s) = if self.is("(") && !is_mut { let s = self.span(); parts = self.name_group()?; (String::new(), s) } else { self.name("a variable name")? };
                    first = Some((std::mem::replace(&mut name, n), std::mem::replace(&mut name_span, s)));
                }
                self.expect("in")?;
                let iter = self.expr()?;
                StmtKind::For { first, parts, name, is_mut, name_span, iter, body: self.block()? }
            }
            Tok::Key("return" | "fail" | "break" | "continue") => return self.jump(),
            Tok::Key(k @ ("fn" | "struct" | "enum" | "trait" | "const" | "import" | "test")) => {
                return Err(Diag::new("E0100", start, format!("'{k}' cannot be defined inside a block")).help("move it to the top level of the file"))
            }
            Tok::Key("unsafe") => { self.bump(); StmtKind::Unsafe(self.block()?) }
            _ => return self.simple_stmt(),
        };
        Ok(Stmt { kind, span: start.to(self.prev_span()) })
    }

    /// `(a, mut b)`
    fn name_group(&mut self) -> R<Vec<LParam>> {
        let start = self.expect("(")?;
        let mut out = vec![];
        while !self.is(")") {
            let is_mut = self.eat("mut");
            let (name, span) = self.name("a name")?;
            out.push(LParam { name, is_mut, span });
            if !self.eat(",") { break; }
        }
        self.expect(")")?;
        if out.len() < 2 { return Err(Diag::new("E0100", start.to(self.prev_span()), "a tuple needs at least two names").help("do not use parentheses for a single name")); }
        Ok(out)
    }

    fn if_stmt(&mut self) -> R<Stmt> {
        let start = self.expect("if")?;
        let c = self.cond()?;
        let then = self.block()?;
        let other = if self.eat("else") {
            if self.is("if") { vec![self.if_stmt()?] } else { self.block()? }
        } else { vec![] };
        Ok(Stmt { kind: StmtKind::If(c, then, other), span: start.to(self.prev_span()) })
    }

    fn cond(&mut self) -> R<Cond> {
        let mut all: Option<Cond> = None;
        let mut add = |c: Cond| all = Some(match all.take() { Some(a) => Cond::And(Box::new(a), Box::new(c)), None => c });
        loop {
            if self.eat("let") {
                let is_mut = self.eat("mut");
                let (name, span) = self.name("a variable name")?;
                self.expect("=")?;
                // In `let x = a && b`, what follows `&&` is another condition.
                let mut value = self.expr()?;
                let mut rest = vec![];
                while let ExprKind::Bin(BinOp::And, a, b) = value.kind { rest.push(*b); value = *a; }
                add(Cond::Let { name, span, is_mut, value });
                for e in rest.into_iter().rev() { add(Cond::Expr(e)); }
            } else {
                let e = self.expr()?;
                if self.is("=") {
                    return Err(Diag::new("E0100", self.span(), "a condition cannot contain an assignment").help("use '==' to compare").fix(self.span(), "=="));
                }
                if let (ExprKind::Bin(BinOp::Or, a, _), true) = (&e.kind, self.is("&&")) {
                    if a.span.start == e.span.start { return Err(Diag::new("E0100", e.span, "'||' next to 'let' needs parentheses").help("write (a || b) && let x = ...")); }
                }
                add(Cond::Expr(e));
            }
            if !self.and_let() { return Ok(all.unwrap()); }
            self.bump();
        }
    }
    /// `&& let` joins two conditions, it is not a part of the value before it.
    fn and_let(&self) -> bool { self.is("&&") && self.next_is("let") }

    fn jump(&mut self) -> R<Stmt> {
        let t = self.bump();
        let ended = self.toks[self.pos].nl || matches!(self.tok(), Tok::Eof | Tok::Sym("}" | ")" | "," | "]"));
        let kind = match t.tok {
            Tok::Key("return") => StmtKind::Return(if ended { None } else { Some(self.expr()?) }),
            Tok::Key("fail") => {
                if ended { return Err(self.unexpected("an error message").help("for example: fail \"the file is empty\"")); }
                StmtKind::Fail(self.expr()?)
            }
            Tok::Key("break") => StmtKind::Break,
            _ => StmtKind::Continue,
        };
        Ok(Stmt { kind, span: t.span.to(self.prev_span()) })
    }

    /// An expression or an assignment.
    fn simple_stmt(&mut self) -> R<Stmt> {
        let e = self.expr()?;
        let op = match self.tok() {
            Tok::Sym("=") => None,
            Tok::Sym("+=") => Some(BinOp::Add),
            Tok::Sym("-=") => Some(BinOp::Sub),
            Tok::Sym("*=") => Some(BinOp::Mul),
            Tok::Sym("/=") => Some(BinOp::Div),
            _ => { let span = e.span; return Ok(Stmt { kind: StmtKind::Expr(e), span }); }
        };
        if self.line_ended() { return Err(self.unexpected("a statement")); }
        self.bump();
        let value = self.expr()?;
        let span = e.span.to(value.span);
        Ok(Stmt { kind: StmtKind::Assign { target: e, op, value }, span })
    }

    fn short_body(&mut self) -> R<Stmt> {
        if self.is("return") {
            let sp = self.span();
            return Err(Diag::new("E0100", sp, "'return' is not written after '=>'").help("write the value directly").fix(sp, ""));
        }
        self.simple_stmt()
    }

    pub fn expr(&mut self) -> R<Expr> {
        self.enter()?;
        let r = self.expr_inner();
        self.nesting -= 1;
        r
    }

    fn expr_inner(&mut self) -> R<Expr> {
        if self.at_lambda() { return self.lambda(); }
        let left = self.binary(0)?;
        if self.is("or") && !self.line_ended() {
            self.bump();
            let rhs = if matches!(self.tok(), Tok::Key("return" | "fail" | "break" | "continue")) {
                OrRhs::Jump(self.jump()?)
            } else if self.is("{") {
                OrRhs::Expr(self.braced()?)
            } else {
                OrRhs::Expr(self.expr()?)
            };
            let span = left.span.to(self.prev_span());
            return Ok(Expr { kind: ExprKind::OrElse(Box::new(left), Box::new(rhs)), span });
        }
        Ok(left)
    }

    fn at_lambda(&self) -> bool {
        if matches!(self.tok(), Tok::Name(_)) { return self.next_is("=>"); }
        if self.is("mut") { return true; }
        if !self.is("(") { return false; }
        let mut i = self.pos + 1;
        while matches!(self.toks[i].tok, Tok::Name(_) | Tok::Sym(",") | Tok::Key("mut")) { i += 1; }
        self.toks[i].tok == Tok::Sym(")") && self.toks[(i + 1).min(self.toks.len() - 1)].tok == Tok::Sym("=>")
    }

    fn lambda(&mut self) -> R<Expr> {
        let start = self.span();
        let mut params = vec![];
        let one = |p: &mut Self| -> R<LParam> {
            let is_mut = p.eat("mut");
            let (name, span) = p.name("a parameter name")?;
            Ok(LParam { name, is_mut, span })
        };
        if self.eat("(") {
            while !self.is(")") {
                params.push(one(self)?);
                if !self.eat(",") { break; }
            }
            self.expect(")")?;
        } else {
            params.push(one(self)?);
        }
        self.expect("=>")?;
        let body = if self.is("{") { FnBody::Block(self.block()?) } else { FnBody::Short(Box::new(self.short_body()?)) };
        let span = start.to(self.prev_span());
        Ok(Expr { kind: ExprKind::Lambda(Box::new(Lambda { params, body })), span })
    }

    fn binary(&mut self, min: u8) -> R<Expr> {
        let mut left = self.unary()?;
        loop {
            if self.line_ended() || self.and_let() { return Ok(left); }
            let Tok::Sym(s) = *self.tok() else { return Ok(left) };
            let (prec, op) = match s {
                "|" => return Err(Diag::new("E0100", self.span(), "'|' is only used in 'match' patterns").help("use '||' for logical 'or'")),
                "||" => (1, Some(BinOp::Or)),
                "&&" => (2, Some(BinOp::And)),
                "==" => (3, Some(BinOp::Eq)),
                "!=" => (3, Some(BinOp::Ne)),
                "<" => (3, Some(BinOp::Lt)),
                "<=" => (3, Some(BinOp::Le)),
                ">" => (3, Some(BinOp::Gt)),
                ">=" => (3, Some(BinOp::Ge)),
                ".." | "..=" => (4, None),
                "+" => (5, Some(BinOp::Add)),
                "-" => (5, Some(BinOp::Sub)),
                "*" => (6, Some(BinOp::Mul)),
                "/" => (6, Some(BinOp::Div)),
                "%" => (6, Some(BinOp::Rem)),
                _ => return Ok(left),
            };
            if prec < min { return Ok(left); }
            let op_span = self.bump().span;
            let right = if s == ".." { self.range_end(prec + 1)? } else { self.binary(prec + 1)? };
            let span = left.span.to(right.span);
            let kind = match op {
                Some(op) => ExprKind::Bin(op, Box::new(left), Box::new(right)),
                None => ExprKind::Range { from: Box::new(left), to: Box::new(right), inclusive: s == "..=" },
            };
            left = Expr { kind, span };
            if prec == 3 || prec == 4 {
                if let Tok::Sym("==" | "!=" | "<" | "<=" | ">" | ">=") = self.tok() {
                    if prec == 3 && !self.line_ended() {
                        return Err(Diag::new("E0100", op_span.to(self.span()), "comparisons cannot be chained").help("write 'a < b && b < c'"));
                    }
                }
            }
        }
    }

    /// What is between the brackets: `[i]`, `[1..3]`, `[2..]` or `[..3]`
    fn index(&mut self) -> R<Expr> {
        if !self.is("..") && !self.is("..=") { return self.expr(); }
        let at = Span { end: self.span().start, ..self.span() };
        let inclusive = self.bump().tok == Tok::Sym("..=");
        let to = self.range_end(5)?;
        Ok(Expr { span: at.to(to.span), kind: ExprKind::Range { from: Box::new(Expr { kind: ExprKind::Int(0), span: at }), to: Box::new(to), inclusive } })
    }
    fn range_end(&mut self, min: u8) -> R<Expr> {
        if self.is("]") { return Ok(Expr { kind: ExprKind::None, span: self.prev_span() }); }
        self.binary(min)
    }

    fn unary(&mut self) -> R<Expr> {
        let start = self.span();
        let neg = self.is("-");
        if neg || self.is("!") {
            self.enter()?;
            self.bump();
            let e = self.unary()?;
            self.nesting -= 1;
            let span = start.to(e.span);
            let kind = if neg { ExprKind::Neg(Box::new(e)) } else { ExprKind::Not(Box::new(e)) };
            return Ok(Expr { kind, span });
        }
        if self.eat("spawn") {
            self.enter()?;
            let e = if self.is("{") {
                let at = self.span();
                let body = FnBody::Block(self.block()?);
                Expr { kind: ExprKind::Lambda(Box::new(Lambda { params: vec![], body })), span: at.to(self.prev_span()) }
            } else { self.postfix()? };
            self.nesting -= 1;
            let span = start.to(e.span);
            if !matches!(e.kind, ExprKind::Lambda(_) | ExprKind::Call(..)) {
                return Err(Diag::new("E0100", e.span, "'spawn' needs a function call or a block").help("for example: spawn work(x) or spawn { ... }"));
            }
            return Ok(Expr { kind: ExprKind::Spawn(Box::new(e)), span });
        }
        self.postfix()
    }

    fn postfix(&mut self) -> R<Expr> {
        let mut e = self.primary()?;
        loop {
            // If the new line starts with '.', the chain goes on.
            if self.line_ended() && !self.is(".") { return Ok(e); }
            let start = e.span;
            if self.eat(".") {
                if let Tok::Int(n) = *self.tok() {
                    let sp = self.bump().span;
                    e = Expr { kind: ExprKind::Field(Box::new(e), n.to_string()), span: start.to(sp) };
                    continue;
                }
                let (name, sp) = self.name("a field or method name")?;
                e = Expr { kind: ExprKind::Field(Box::new(e), name), span: start.to(sp) };
            } else if self.eat("(") {
                self.depth += 1;
                let mut args = vec![];
                while !self.is(")") {
                    let name = match (self.tok().clone(), self.next_is(":")) {
                        (Tok::Name(n), true) => { self.bump(); self.bump(); Some(n) }
                        _ => None,
                    };
                    let is_mut = self.is("mut") && !matches!(self.toks.get(self.pos + 2).map(|t| &t.tok), Some(Tok::Sym("=>")));
                    if is_mut { self.bump(); }
                    args.push(Arg { name, is_mut, value: self.expr()? });
                    if !self.eat(",") { break; }
                }
                self.expect(")")?;
                self.depth -= 1;
                e = Expr { kind: ExprKind::Call(Box::new(e), args), span: start.to(self.prev_span()) };
            } else if self.eat("[") {
                self.depth += 1;
                let i = self.index()?;
                self.expect("]")?;
                self.depth -= 1;
                e = Expr { kind: ExprKind::Index(Box::new(e), Box::new(i)), span: start.to(self.prev_span()) };
            } else if self.eat("?") {
                e = Expr { kind: ExprKind::Try(Box::new(e)), span: start.to(self.prev_span()) };
            } else {
                return Ok(e);
            }
        }
    }

    fn primary(&mut self) -> R<Expr> {
        let span = self.span();
        let kind = match self.tok().clone() {
            Tok::Int(v) => { self.bump(); ExprKind::Int(v) }
            Tok::Float(v) => { self.bump(); ExprKind::Float(v) }
            Tok::Key("true") => { self.bump(); ExprKind::Bool(true) }
            Tok::Key("false") => { self.bump(); ExprKind::Bool(false) }
            Tok::Key("none") => { self.bump(); ExprKind::None }
            Tok::Name(n) => { self.bump(); ExprKind::Name(n) }
            Tok::Str(parts) => {
                self.bump();
                let mut out = vec![];
                for p in parts {
                    out.push(match p {
                        StrTok::Text(t) => StrPart::Text(t),
                        StrTok::Expr(toks) => {
                            let mut sub = Parser { toks, pos: 0, depth: 1, nesting: self.nesting, angles: vec![], errors: vec![] };
                            let e = sub.expr()?;
                            if *sub.tok() != Tok::Eof { return Err(sub.unexpected("'}'").help("write \\{ for a literal brace")); }
                            self.errors.append(&mut sub.errors);
                            StrPart::Expr(e)
                        }
                    });
                }
                ExprKind::Str(out)
            }
            Tok::Sym("(") => {
                self.bump();
                self.depth += 1;
                let e = self.expr()?;
                if self.is(",") {
                    let mut items = vec![e];
                    while self.eat(",") { if self.is(")") { break; } items.push(self.expr()?); }
                    self.expect(")")?;
                    self.depth -= 1;
                    if items.len() == 1 { return Err(Diag::new("E0100", span.to(self.prev_span()), "a tuple needs at least two values")); }
                    return Ok(Expr { kind: ExprKind::Tuple(items), span: span.to(self.prev_span()) });
                }
                self.expect(")")?;
                self.depth -= 1;
                return Ok(Expr { kind: e.kind, span: span.to(self.prev_span()) });
            }
            Tok::Sym("[") => {
                self.bump();
                self.depth += 1;
                let mut items = vec![];
                let mut pairs = vec![];
                let empty_map = self.eat(":");
                while !empty_map && !self.is("]") {
                    let e = self.expr()?;
                    if pairs.is_empty() && !self.is(":") || !items.is_empty() {
                        items.push(e);
                    } else {
                        self.expect(":")?;
                        pairs.push((e, self.expr()?));
                    }
                    if !self.eat(",") { break; }
                }
                self.expect("]").map_err(|d| d.help("items are separated by commas, even on separate lines"))?;
                self.depth -= 1;
                if empty_map || !pairs.is_empty() { ExprKind::Map(pairs) } else { ExprKind::List(items) }
            }
            Tok::Key("if") => {
                self.bump();
                let c = self.cond()?;
                let a = self.braced()?;
                if !self.is("else") {
                    return Err(self.unexpected("'else'").help("an 'if' used as a value needs both branches"));
                }
                self.bump();
                let b = if self.is("if") { self.primary()? } else { self.braced()? };
                ExprKind::If(Box::new(c), Box::new(a), Box::new(b))
            }
            Tok::Key("match") => self.match_expr()?,
            Tok::Key("unsafe") => { self.bump(); ExprKind::Unsafe(Box::new(self.braced()?)) }
            Tok::Key(k @ ("some" | "ok" | "err")) => {
                return Err(Diag::new("E0100", span, format!("'{k}' is only used in a 'match' pattern")).help("write the value directly, it does not need wrapping"))
            }
            _ => return Err(self.unexpected("a value")),
        };
        Ok(Expr { kind, span: span.to(self.prev_span()) })
    }

    fn match_expr(&mut self) -> R<ExprKind> {
        self.expect("match")?;
        let target = self.expr()?;
        let open = self.expect("{")?;
        let depth = std::mem::replace(&mut self.depth, 0);
        let mut arms = vec![];
        while !self.is("}") {
            if *self.tok() == Tok::Eof { return Err(Diag::new("E0100", open, "this '{' is never closed")); }
            let pat = self.pattern()?;
            // In `x if ready => ...`, `ready =>` must not be taken for a short function.
            let guard = if self.eat("if") { Some(self.binary(0)?) } else { None };
            self.expect("=>")?;
            let body = if self.is("{") {
                FnBody::Block(self.block()?)
            } else if matches!(self.tok(), Tok::Key("return" | "fail" | "break" | "continue")) {
                FnBody::Short(Box::new(self.jump()?))
            } else {
                FnBody::Short(Box::new(self.simple_stmt()?))
            };
            arms.push(Arm { pat, guard, body });
            // After a branch that ends with a block, no separator is needed.
            let block = matches!(arms.last(), Some(Arm { body: FnBody::Block(_), .. }));
            if !self.eat(",") && !block { self.end_of_stmt()?; }
        }
        self.bump();
        self.depth = depth;
        if arms.is_empty() { return Err(Diag::new("E0100", open, "'match' needs at least one arm")); }
        Ok(ExprKind::Match(Box::new(target), arms))
    }

    fn pattern(&mut self) -> R<Pat> {
        self.enter()?;
        let first = self.one_pattern()?;
        let start = first.span;
        let mut all = vec![first];
        while self.eat("|") { all.push(self.one_pattern()?); }
        self.nesting -= 1;
        if all.len() == 1 { return Ok(all.pop().unwrap()); }
        Ok(Pat { kind: PatKind::Or(all), span: start.to(self.prev_span()) })
    }

    fn one_pattern(&mut self) -> R<Pat> {
        let start = self.span();
        let kind = match self.tok().clone() {
            Tok::Name(n) if n == "_" => { self.bump(); PatKind::Any }
            Tok::Name(_) => {
                let mut path = vec![self.name("a name")?.0];
                while self.eat(".") { path.push(self.name("a case name")?.0); }
                if self.eat("(") {
                    let mut subs = vec![];
                    while !self.is(")") {
                        subs.push(self.pattern()?);
                        if !self.eat(",") { break; }
                    }
                    self.expect(")")?;
                    PatKind::Case(path, Some(subs))
                } else if path.len() == 1 { PatKind::Bind(path.pop().unwrap()) } else { PatKind::Case(path, None) }
            }
            Tok::Key("none") => { self.bump(); PatKind::None }
            Tok::Sym("(") => {
                self.bump();
                let mut items = vec![self.pattern()?];
                while self.eat(",") { if self.is(")") { break; } items.push(self.pattern()?); }
                self.expect(")")?;
                if items.len() == 1 { return Ok(items.pop().unwrap()); }
                PatKind::Tuple(items)
            }
            Tok::Key(k @ ("some" | "ok" | "err")) => {
                self.bump();
                if k == "ok" && !self.is("(") {
                    return Err(self.unexpected("'('").help("for an operation without a value: ok(_)"));
                }
                self.expect("(")?;
                let p = Box::new(self.pattern()?);
                self.expect(")")?;
                match k { "some" => PatKind::Some(p), "ok" => PatKind::Ok(p), _ => PatKind::Err(p) }
            }
            Tok::Int(_) | Tok::Float(_) | Tok::Str(_) | Tok::Key("true" | "false") | Tok::Sym("-") => {
                let e = self.unary()?;
                let plain = match &e.kind {
                    ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) => true,
                    ExprKind::Neg(x) => matches!(x.kind, ExprKind::Int(_) | ExprKind::Float(_)),
                    ExprKind::Str(p) => matches!(p.as_slice(), [StrPart::Text(_)]),
                    _ => false,
                };
                if !plain { return Err(Diag::new("E0100", e.span, "a pattern can only contain constant values").help("to test a condition: x if x == ... => ...")); }
                PatKind::Lit(e)
            }
            _ => return Err(self.unexpected("a pattern").help("for example: 200, \"yes\", some(x), Type.case(x) or _")),
        };
        Ok(Pat { kind, span: start.to(self.prev_span()) })
    }

    /// The branch of an `if`, or the block after `or`, that gives a value. Its last line is the value.
    fn braced(&mut self) -> R<Expr> {
        let start = self.span();
        let mut b = self.block()?;
        let span = start.to(self.prev_span());
        if let [Stmt { kind: StmtKind::Expr(_), .. }] = b.as_slice() {
            let Some(Stmt { kind: StmtKind::Expr(e), .. }) = b.pop() else { unreachable!() };
            return Ok(e);
        }
        Ok(Expr { kind: ExprKind::Block(b), span })
    }
}
