//! `kolay fmt`: tidies up spaces and indentation. It does not join or split lines, and does
//! not touch comments or the inside of texts.
use crate::diag::{Diag, Source};
use crate::lexer::{self, Tok, Token};
use crate::parser;

const TAB: &str = "    ";

pub fn format(src: &Source, start: usize, end: usize) -> Result<String, Vec<Diag>> {
    let text = &src.text[..end];
    let toks = lexer::lex(text, start, end).map_err(|d| vec![d])?;
    let (_, errors, angles) = parser::parse_with_angles(toks.clone());
    if !errors.is_empty() { return Err(errors); }
    let toks = split_angles(toks, &angles);
    let mut out = Out { text: String::new(), stack: vec![], level: 0 };
    let mut at = start;
    let mut prev: Option<(usize, Role)> = None;
    for i in 0..toks.len() {
        let t = &toks[i];
        let (s, e) = (t.span.start as usize, t.span.end as usize);
        let gap = &text[at..s];
        let mut lines = gap.split('\n');
        // The space before a comment at the end of a line is kept, so alignment is not broken.
        let first = lines.next().unwrap().trim_end();
        if first.contains("//") {
            if prev.is_some() && !first.starts_with(char::is_whitespace) { out.text.push(' '); }
            out.text.push_str(first);
        }
        for l in lines {
            let l = l.trim();
            // The last part is the line of the next token itself.
            if l.is_empty() { continue; }
            out.line(blank_before(&out.text, gap, l) && prev.is_some());
            out.indent(out.inner());
            out.text.push_str(l);
        }
        if t.tok == Tok::Eof { break; }
        let word = &text[s..e];
        let role = role(&t.tok, prev.map(|p| p.1), t.nl, angles.contains(&t.span.start) && word != "=");
        if t.nl || prev.is_none() {
            let empty = prev.is_some() && ends_blank(gap) && role != Role::Close && prev.unwrap().1 != Role::Open;
            if !out.text.is_empty() { out.line(empty); }
            let go_on = role == Role::Binary || role == Role::Dot || word == "or" || prev.is_some_and(|p| p.1 == Role::Binary);
            // Closing brackets at the start of a line align with the line where they were opened.
            let closers = toks[i..].iter().take_while(|x| x.span == t.span || !x.nl).take_while(|x| matches!(x.tok, Tok::Sym(")" | "]" | "}"))).count();
            out.level = if closers > 0 { out.stack.len().checked_sub(closers).map_or(0, |k| out.stack[k]) } else { out.inner() + go_on as usize };
            out.indent(out.level);
        } else if space(prev.unwrap(), (i, role), &toks) { out.text.push(' '); }
        out.text.push_str(word);
        match role {
            Role::Open => { let l = out.level; out.stack.push(l) }
            Role::Close => { out.stack.pop(); }
            _ => {}
        }
        prev = Some((i, role));
        at = e;
    }
    let mut done = out.text.trim_end().to_string();
    if !done.is_empty() { done.push('\n'); }
    // Safety net: if the tokens and line starts did not change, neither did the program.
    let shape = |t: &str, a: usize, b: usize| -> Option<String> { Some(lexer::lex(t, a, b).ok()?.iter().map(|k| format!("{}{}", if k.nl { "\n" } else { "" }, &t[k.span.start as usize..k.span.end as usize])).collect::<String>().trim_start().to_string()) };
    assert_eq!(shape(text, start, end), shape(&done, 0, done.len()), "formatting changed the program");
    Ok(if src.text[start..end].contains("\r\n") { done.replace("\r\n", "\n").replace('\n', "\r\n") } else { done })
}

struct Out {
    text: String,
    /// The indentation of the lines that hold the open brackets
    stack: Vec<usize>,
    level: usize,
}

impl Out {
    fn line(&mut self, blank: bool) { if !self.text.is_empty() { self.text.push_str(if blank { "\n\n" } else { "\n" }); } }
    fn indent(&mut self, n: usize) { for _ in 0..n { self.text.push_str(TAB); } }
    fn inner(&self) -> usize { self.stack.last().map_or(0, |l| l + 1) }
}

/// Is there an empty line right before the next token?
fn ends_blank(gap: &str) -> bool { gap.split('\n').rev().skip(1).take(1).any(|l| l.trim().is_empty()) && gap.matches('\n').count() > 1 }

/// Is there an empty line before the line of `comment`?
fn blank_before(done: &str, gap: &str, comment: &str) -> bool {
    let lines: Vec<&str> = gap.split('\n').map(str::trim).collect();
    let at = lines.iter().position(|l| *l == comment).unwrap_or(0);
    at > 1 && lines[at - 1].is_empty() && !done.ends_with(['{', '(', '['])
}

/// The `>=` in `List<int>= x` and the `!=` in `int!= x` are two separate tokens.
fn split_angles(toks: Vec<Token>, angles: &[u32]) -> Vec<Token> {
    let mut out = vec![];
    for t in toks {
        let first = match t.tok { Tok::Sym(">=") => ">", Tok::Sym("!=") => "!", _ => "" };
        if !first.is_empty() && angles.contains(&t.span.start) {
            let (mut a, mut b) = (t.clone(), t);
            (a.tok, a.span.end) = (Tok::Sym(first), a.span.start + 1);
            (b.tok, b.span.start, b.nl) = (Tok::Sym("="), a.span.end, false);
            out.extend([a, b]);
        } else { out.push(t) }
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    /// Name, number, text
    Word,
    Key,
    Open,
    Close,
    /// `,` and `:`
    Comma,
    Dot,
    Range,
    /// Opens and closes a type parameter
    Less,
    Greater,
    /// `-` and `!` written in front
    Prefix,
    /// `?` and `!` written at the end
    Postfix,
    Binary,
}

/// Does this token end a value, so that an operator can follow it?
fn ends_value(r: Role) -> bool { matches!(r, Role::Word | Role::Close | Role::Greater | Role::Postfix) }

fn role(t: &Tok, prev: Option<Role>, nl: bool, angle: bool) -> Role {
    let after_value = prev.is_some_and(ends_value) && !nl;
    match t {
        Tok::Key("true" | "false" | "none") => Role::Word,
        Tok::Key(_) => Role::Key,
        Tok::Sym(s) => match *s {
            "<" if angle => Role::Less,
            ">" if angle => Role::Greater,
            "(" | "[" | "{" => Role::Open,
            ")" | "]" | "}" => Role::Close,
            "," | ":" => Role::Comma,
            "." => Role::Dot,
            ".." | "..=" => Role::Range,
            "?" => Role::Postfix,
            "!" => if after_value { Role::Postfix } else { Role::Prefix },
            "-" if !after_value => Role::Prefix,
            _ => Role::Binary,
        },
        _ => Role::Word,
    }
}

fn space((i, a): (usize, Role), (j, b): (usize, Role), toks: &[Token]) -> bool {
    let sym = |k: usize| match &toks[k].tok { Tok::Sym(s) => *s, _ => "" };
    if matches!(a, Role::Dot | Role::Range | Role::Less | Role::Prefix) || matches!(b, Role::Comma | Role::Dot | Role::Range | Role::Less | Role::Greater | Role::Postfix) { return false; }
    match (sym(i), sym(j)) {
        ("(" | "[", _) | (_, ")" | "]") | ("{", "}") => false,
        ("{", _) | (_, "}" | "{") => true,
        // Error type: int!ReadError
        ("!", "(") => false,
        ("!", _) if b == Role::Word => false,
        ("}", "(" | "[") => true,
        (_, "(") => !(ends_value(a) || matches!(toks[i].tok, Tok::Key("fn" | "some" | "ok" | "err"))),
        (_, "[") => !ends_value(a),
        _ => true,
    }
}
