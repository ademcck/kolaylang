//! Reads JSON text. Placing it into types is in `runtime.rs`.

pub enum Json { Null, Bool(bool), Num(String), Str(String), List(Vec<Json>), Object(Vec<(String, Json)>) }

impl Json {
    pub fn describe(&self) -> &'static str {
        match self {
            Json::Null => "null",
            Json::Bool(_) => "bool",
            Json::Num(_) => "a number",
            Json::Str(_) => "a string",
            Json::List(_) => "a list",
            Json::Object(_) => "an object",
        }
    }
}

pub fn quote(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Very deeply nested data must not overflow the stack.
const DEPTH: usize = 500;

pub fn parse(text: &str) -> Result<Json, String> {
    let mut p = P { t: text, i: 0 };
    p.space();
    let v = p.value(0)?;
    p.space();
    if p.i < text.len() { return p.err("unexpected text after the end"); }
    Ok(v)
}

struct P<'a> { t: &'a str, i: usize }

impl P<'_> {
    fn err<T>(&self, m: &str) -> Result<T, String> {
        let line = self.t.as_bytes()[..self.i.min(self.t.len())].iter().filter(|b| **b == b'\n').count() + 1;
        Err(format!("json: line {line}: {m}"))
    }
    fn peek(&self) -> u8 { self.t.as_bytes().get(self.i).copied().unwrap_or(0) }
    fn space(&mut self) { while matches!(self.peek(), b' ' | b'\t' | b'\n' | b'\r') { self.i += 1; } }

    fn value(&mut self, depth: usize) -> Result<Json, String> {
        if depth > DEPTH { return self.err("the data is nested too deeply"); }
        for (w, v) in [("null", Json::Null), ("true", Json::Bool(true)), ("false", Json::Bool(false))] {
            if self.t.as_bytes()[self.i..].starts_with(w.as_bytes()) { self.i += w.len(); return Ok(v); }
        }
        match self.peek() {
            b'"' => Ok(Json::Str(self.string()?)),
            b'-' | b'0'..=b'9' => self.number(),
            b'[' => {
                self.i += 1;
                let mut v = vec![];
                self.space();
                if self.peek() == b']' { self.i += 1; return Ok(Json::List(v)); }
                loop {
                    self.space();
                    v.push(self.value(depth + 1)?);
                    self.space();
                    match self.peek() { b',' => self.i += 1, b']' => { self.i += 1; return Ok(Json::List(v)); } _ => return self.err("expected ',' or ']'") }
                }
            }
            b'{' => {
                self.i += 1;
                let mut v = vec![];
                self.space();
                if self.peek() == b'}' { self.i += 1; return Ok(Json::Object(v)); }
                loop {
                    self.space();
                    if self.peek() != b'"' { return self.err("expected a field name in quotes"); }
                    let k = self.string()?;
                    self.space();
                    if self.peek() != b':' { return self.err("expected ':'"); }
                    self.i += 1;
                    self.space();
                    v.push((k, self.value(depth + 1)?));
                    self.space();
                    match self.peek() { b',' => self.i += 1, b'}' => { self.i += 1; return Ok(Json::Object(v)); } _ => return self.err("expected ',' or '}'") }
                }
            }
            _ if self.i >= self.t.len() => self.err("the data ends too early"),
            _ => self.err("invalid value"),
        }
    }

    fn digits(&mut self) -> bool {
        let s = self.i;
        while self.peek().is_ascii_digit() { self.i += 1; }
        self.i > s
    }
    fn number(&mut self) -> Result<Json, String> {
        let s = self.i;
        if self.peek() == b'-' { self.i += 1; }
        let zero = self.peek() == b'0';
        let first = self.i;
        let mut good = self.digits() && !(zero && self.i - first > 1);
        if self.peek() == b'.' { self.i += 1; good &= self.digits(); }
        if matches!(self.peek(), b'e' | b'E') {
            self.i += 1;
            if matches!(self.peek(), b'+' | b'-') { self.i += 1; }
            good &= self.digits();
        }
        if good { Ok(Json::Num(self.t[s..self.i].to_string())) } else { self.err("invalid number") }
    }

    fn hex(&mut self) -> Result<u32, String> {
        let h = self.t.as_bytes().get(self.i..self.i + 4).filter(|h| h.iter().all(|c| c.is_ascii_hexdigit()));
        let Some(h) = h else { return self.err("invalid \\u escape") };
        let v = h.iter().fold(0, |a, c| a * 16 + (*c as char).to_digit(16).unwrap());
        self.i += 4;
        Ok(v)
    }
    fn string(&mut self) -> Result<String, String> {
        self.i += 1;
        let mut out = String::new();
        loop {
            let s = self.i;
            while !matches!(self.peek(), b'"' | b'\\' | 0..=0x1f) { self.i += 1; }
            out.push_str(&self.t[s..self.i]);
            match self.peek() {
                b'"' => { self.i += 1; return Ok(out); }
                b'\\' => {
                    self.i += 1;
                    let c = self.peek();
                    self.i += 1;
                    match c {
                        b'"' | b'\\' | b'/' => out.push(c as char),
                        b'n' => out.push('\n'),
                        b't' => out.push('\t'),
                        b'r' => out.push('\r'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'u' => {
                            let mut v = self.hex()?;
                            // Characters such as emoji are written in two parts.
                            if (0xd800..0xdc00).contains(&v) && self.t.as_bytes()[self.i..].starts_with(b"\\u") {
                                self.i += 2;
                                let low = self.hex()?;
                                if !(0xdc00..0xe000).contains(&low) { return self.err("invalid \\u escape"); }
                                v = 0x10000 + ((v - 0xd800) << 10) + (low - 0xdc00);
                            }
                            match char::from_u32(v) { Some(c) => out.push(c), None => return self.err("invalid \\u escape") }
                        }
                        _ => { self.i -= 1; return self.err("invalid escape"); }
                    }
                }
                _ if self.i >= self.t.len() => return self.err("unclosed string"),
                _ => return self.err("a string cannot contain a line break or a control character"),
            }
        }
    }
}
