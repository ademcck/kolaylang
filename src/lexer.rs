//! Splits the text into tokens. Line ends are carried by the `nl` flag.
use crate::diag::{Diag, Span};

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Name(String),
    Key(&'static str),
    Int(u64),
    Float(f64),
    /// The parts of a text: plain text, or the tokens of an expression in `{...}`.
    Str(Vec<StrTok>),
    Sym(&'static str),
    Eof,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StrTok {
    Text(String),
    Expr(Vec<Token>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
    /// Is there a line end before this token?
    pub nl: bool,
}

/// Does name number `i` start a `name.`? Parentheses around it are ignored: `(name).`
pub fn before_dot(toks: &[Token], i: usize) -> bool {
    let first = i == 0 || toks[i - 1].tok != Tok::Sym(".");
    first && toks[i + 1..].iter().find(|t| t.tok != Tok::Sym(")")).is_some_and(|t| t.tok == Tok::Sym("."))
}

const KEYWORDS: &[&str] = &[
    "fn", "let", "mut", "take", "struct", "if", "else", "for", "in", "while", "return", "fail", "break",
    "continue", "true", "false", "none", "or", "const",
    // Part of the language but not in this version yet. They cannot be used as names.
    "enum", "trait", "match", "spawn", "import", "extern", "export", "unsafe", "pub", "test", "some", "ok", "err",
];

// The longer ones come first.
const SYMBOLS: &[&str] = &[
    "..=", "->", "=>", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=", "/=", "..", "+", "-", "*", "/", "%",
    "=", "<", ">", "|", "!", "?", ":", ",", ".", "(", ")", "[", "]", "{", "}",
];

/// Reads the range [start, end) of `text`.
pub fn lex(text: &str, start: usize, end: usize) -> Result<Vec<Token>, Diag> {
    let bom = if text[start..end].starts_with('\u{feff}') { 3 } else { 0 };
    Lexer { text, pos: start + bom, end, nest: 0 }.run()
}

struct Lexer<'a> {
    text: &'a str,
    pos: usize,
    end: usize,
    /// How many levels of nested text are being read
    nest: u8,
}

impl Lexer<'_> {
    fn peek(&self) -> Option<char> {
        self.text[self.pos..self.end].chars().next()
    }
    fn rest(&self) -> &str {
        &self.text[self.pos..self.end]
    }
    fn span(&self, start: usize) -> Span {
        Span { start: start as u32, end: self.pos as u32 }
    }

    fn run(&mut self) -> Result<Vec<Token>, Diag> {
        let mut out = Vec::new();
        let mut nl = false;
        while let Some(c) = self.peek() {
            let start = self.pos;
            if c == '\n' {
                nl = true;
                self.pos += 1;
                continue;
            }
            if c.is_whitespace() {
                self.pos += c.len_utf8();
                continue;
            }
            if self.rest().starts_with("//") {
                self.pos += self.rest().find('\n').unwrap_or(self.end - self.pos);
                continue;
            }
            let tok = if c == '"' {
                self.string()?
            } else if self.rest().starts_with("r\"") {
                self.raw_string()?
            } else if c.is_ascii_digit() {
                // In `pair.0.1`, `0.1` is not a decimal number.
                if matches!(out.last(), Some(Token { tok: Tok::Sym("."), .. })) {
                    while self.peek().is_some_and(|c| c.is_ascii_digit()) { self.pos += 1; }
                    Tok::Int(self.text[start..self.pos].parse().unwrap_or(u64::MAX))
                } else { self.number()? }
            } else if c.is_alphabetic() || c == '_' {
                while self.peek().is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    self.pos += self.peek().unwrap().len_utf8();
                }
                let word = &self.text[start..self.pos];
                match KEYWORDS.iter().find(|k| **k == word) {
                    // After a dot only a name can come: x.take(3), re.match(...). The same goes for the name in 'fn take'.
                    Some(k) if !matches!(out.last(), Some(Token { tok: Tok::Sym("."), .. })) && !(*k == "take" && matches!(out.last(), Some(Token { tok: Tok::Key("fn"), .. }))) => Tok::Key(k),
                    _ => Tok::Name(word.to_string()),
                }
            } else if let Some(s) = SYMBOLS.iter().find(|s| self.rest().starts_with(**s)) {
                // In `int!=> x`, the `!` belongs to the type.
                let s = if self.rest().starts_with("!=>") { "!" } else { *s };
                self.pos += s.len();
                Tok::Sym(s)
            } else {
                self.pos += c.len_utf8();
                let d = Diag::new("E0001", self.span(start), format!("unexpected character: '{c}'"));
                return Err(match c {
                    ';' => d.help("a new line is enough, ';' is not needed").fix(self.span(start), ""),
                    '\'' => d.help("strings are written with double quotes: \"...\""),
                    '&' => d.help("the logical operators are '&&' and '||'"),
                    _ => d,
                });
            };
            out.push(Token { tok, span: self.span(start), nl });
            nl = false;
        }
        let end = self.end;
        out.push(Token { tok: Tok::Eof, span: self.span(end), nl: true });
        Ok(out)
    }

    fn number(&mut self) -> Result<Tok, Diag> {
        let start = self.pos;
        let digits = |l: &mut Self| {
            while l.peek().is_some_and(|c| c.is_ascii_digit() || c == '_') {
                l.pos += 1;
            }
        };
        if self.rest().starts_with("0x") {
            self.pos += 2;
            while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
                self.pos += 1;
            }
            let hex = self.text[start + 2..self.pos].replace('_', "");
            return u64::from_str_radix(&hex, 16)
                .map(Tok::Int)
                .map_err(|_| Diag::new("E0001", self.span(start), "invalid number"));
        }
        digits(self);
        let mut float = false;
        let b = self.rest().as_bytes();
        if b.len() > 1 && b[0] == b'.' && b[1].is_ascii_digit() {
            float = true;
            self.pos += 1;
            digits(self);
        }
        let b = self.rest().as_bytes();
        if !b.is_empty() && (b[0] == b'e' || b[0] == b'E') {
            let sign = (b.len() > 1 && (b[1] == b'-' || b[1] == b'+')) as usize;
            if b.len() > 1 + sign && b[1 + sign].is_ascii_digit() {
                float = true;
                self.pos += 1 + sign;
                digits(self);
            }
        }
        if self.peek().is_some_and(|c| c.is_alphanumeric()) {
            self.pos += self.peek().unwrap().len_utf8();
            return Err(Diag::new("E0001", self.span(start), "invalid number").help("names cannot start with a digit"));
        }
        let s = self.text[start..self.pos].replace('_', "");
        if float {
            Ok(Tok::Float(s.parse().map_err(|_| Diag::new("E0001", self.span(start), "invalid number"))?))
        } else {
            Ok(Tok::Int(s.parse().map_err(|_| Diag::new("E0001", self.span(start), "this number does not fit in 64 bits"))?))
        }
    }

    /// r"...": every character stays as it is. It ends at the first quote.
    fn raw_string(&mut self) -> Result<Tok, Diag> {
        let start = self.pos;
        self.pos += 1;
        let quote = if self.rest().starts_with("\"\"\"") { "\"\"\"" } else { "\"" };
        self.pos += quote.len();
        if quote.len() == 3 { self.pos += ["\r\n", "\n"].iter().find(|n| self.rest().starts_with(**n)).map_or(0, |n| n.len()); }
        let end = self.rest().find(quote).filter(|i| quote.len() == 3 || !self.rest()[..*i].contains('\n'));
        let Some(end) = end else { return Err(Diag::new("E0001", self.span(start), "unclosed string").help("add a quote at the end")) };
        let text = self.rest()[..end].replace("\r\n", "\n");
        self.pos += end + quote.len();
        Ok(Tok::Str(vec![StrTok::Text(text)]))
    }

    fn string(&mut self) -> Result<Tok, Diag> {
        let start = self.pos;
        let multi = self.rest().starts_with("\"\"\"");
        let quote = if multi { "\"\"\"" } else { "\"" };
        self.pos += quote.len();
        if multi {
            // A line end right after the opening quotes is not part of the text.
            for nl in ["\r\n", "\n"] {
                if self.rest().starts_with(nl) {
                    self.pos += nl.len();
                    break;
                }
            }
        }
        let mut parts = Vec::new();
        let mut text = String::new();
        loop {
            if self.rest().starts_with(quote) {
                self.pos += quote.len();
                break;
            }
            let at = self.pos;
            let c = match self.peek() {
                Some(c) if c != '\n' || multi => c,
                _ => return Err(Diag::new("E0001", self.span(start), "unclosed string").help("add a quote at the end")),
            };
            self.pos += c.len_utf8();
            match c {
                '\\' => {
                    let e = self.peek().unwrap_or(' ');
                    self.pos += if e == '\n' { 0 } else { self.peek().map_or(0, |c| c.len_utf8()) };
                    text.push(match e {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        '0' => '\0',
                        '"' | '\\' | '{' | '}' => e,
                        _ => {
                            return Err(Diag::new("E0001", self.span(at), "unknown escape")
                                .help("valid escapes: \\n \\t \\r \\0 \\\" \\\\ \\{ \\}"))
                        }
                    });
                }
                '{' => {
                    let inner = self.pos;
                    // There is nothing to put in, so it can only be meant as text, such as empty json.
                    if self.peek() == Some('}') {
                        self.pos += 1;
                        text.push_str("{}");
                        continue;
                    }
                    let mut depth = 1;
                    while depth > 0 {
                        match self.peek() {
                            Some('{') => depth += 1,
                            Some('}') => depth -= 1,
                            Some('"') => {
                                // The inner text is only skipped here, it is really read below. Every nested level
                                // doubles the reading, so the depth is limited.
                                if self.nest == 3 {
                                    return Err(Diag::new("E0001", self.span(at), "strings are nested too deeply").help("give the inner value a name with 'let' first"));
                                }
                                self.nest += 1;
                                let raw = self.text[inner..self.pos].strip_suffix('r').is_some_and(|t| !t.ends_with(|c: char| c.is_alphanumeric() || c == '_'));
                                if raw { self.pos -= 1; }
                                let r = if raw { self.raw_string() } else { self.string() };
                                self.nest -= 1;
                                r.map_err(|d| d.help("write \\{ for a literal brace"))?;
                                continue;
                            }
                            None | Some('\n') => {
                                return Err(Diag::new("E0001", self.span(at), "unclosed '{' in this string")
                                    .help("write \\{ for a literal brace"))
                            }
                            _ => {}
                        }
                        self.pos += self.peek().unwrap().len_utf8();
                    }
                    let toks = Lexer { text: self.text, pos: inner, end: self.pos - 1, nest: self.nest + 1 }.run()?;
                    if toks.len() == 1 {
                        return Err(Diag::new("E0001", self.span(at), "'{}' is empty")
                            .help("put a value inside or write \\{"));
                    }
                    if !text.is_empty() {
                        parts.push(StrTok::Text(std::mem::take(&mut text)));
                    }
                    parts.push(StrTok::Expr(toks));
                }
                '\r' if self.rest().starts_with('\n') => {}
                c => text.push(c),
            }
        }
        if !text.is_empty() || parts.is_empty() {
            parts.push(StrTok::Text(text));
        }
        Ok(Tok::Str(parts))
    }
}
