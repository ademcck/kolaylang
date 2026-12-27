//! Error reports: text for people, JSON for tools and LLMs.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub fn to(self, other: Span) -> Span {
        Span { start: self.start.min(other.start), end: self.end.max(other.end) }
    }
}

#[derive(Clone, Debug)]
pub struct Fix {
    pub span: Span,
    pub with: String,
}

#[derive(Clone, Debug)]
pub struct Diag {
    pub code: &'static str,
    pub span: Span,
    pub message: String,
    pub help: Option<String>,
    pub fix: Option<Fix>,
}

impl Diag {
    pub fn new(code: &'static str, span: Span, message: impl Into<String>) -> Diag {
        Diag { code, span, message: message.into(), help: None, fix: None }
    }
    pub fn help(mut self, text: impl Into<String>) -> Diag {
        self.help = Some(text.into());
        self
    }
    pub fn fix(mut self, span: Span, with: impl Into<String>) -> Diag {
        self.fix = Some(Fix { span, with: with.into() });
        self
    }
}

/// `disk`: the real place of the file when `path` is only the name to show
pub struct File { pub path: String, pub disk: Option<std::path::PathBuf>, start: usize, line_starts: Vec<usize> }

/// All files of the program. Their texts are stored one after another, so a position also
/// tells which file it is in.
#[derive(Default)]
pub struct Source { pub text: String, pub files: Vec<File> }

impl Source {
    /// Adds the file and returns the range its text covers.
    pub fn add(&mut self, path: String, text: &str) -> (usize, usize) {
        let start = self.text.len();
        let mut line_starts = vec![start];
        line_starts.extend(text.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| start + i + 1));
        self.text.push_str(text);
        let end = self.text.len();
        self.text.push('\n');
        self.files.push(File { path, disk: None, start, line_starts });
        (start, end)
    }

    pub fn file(&self, pos: u32) -> usize { self.files.partition_point(|f| f.start <= pos as usize) - 1 }

    /// Where the file starts in the whole text, and its own text
    pub fn file_text(&self, i: usize) -> (usize, &str) {
        let start = self.files[i].start;
        let end = self.files.get(i + 1).map_or(self.text.len(), |f| f.start) - 1;
        (start, &self.text[start..end])
    }

    /// Line and column (counted in characters), starting from 1.
    pub fn line_col(&self, pos: u32) -> (usize, usize) {
        let f = &self.files[self.file(pos)];
        let pos = (pos as usize).min(self.text.len());
        let line = f.line_starts.partition_point(|s| *s <= pos) - 1;
        (line + 1, self.text[f.line_starts[line]..pos].chars().count() + 1)
    }

    /// The position given to a running program: file index and line in one number.
    pub fn place(&self, s: Span) -> i64 { ((self.file(s.start) as i64) << 32) | self.line_col(s.start).0 as i64 }

    pub fn render(&self, d: &Diag) -> String {
        let (line, col) = self.line_col(d.span.start);
        let f = &self.files[self.file(d.span.start)];
        let text = self.text[f.line_starts[line - 1]..].lines().next().unwrap_or("");
        let (end_line, end_col) = self.line_col(d.span.end);
        let width = if end_line == line { end_col.saturating_sub(col) } else { (text.chars().count() + 1).saturating_sub(col) };
        let num = line.to_string();
        let pad = " ".repeat(num.len());
        let lead: String = text.chars().take(col - 1).map(|c| if c == '\t' { '\t' } else { ' ' }).collect();
        let mut out = format!(
            "error[{}]: {}\n{pad}--> {}:{line}:{col}\n{pad} |\n{num} | {text}\n{pad} | {lead}{}\n",
            d.code, d.message, f.path, "^".repeat(width.max(1))
        );
        if let Some(h) = &d.help {
            out.push_str(&format!("{pad} = help: {h}\n"));
        }
        out
    }

    pub fn json(&self, diags: &[Diag]) -> String {
        let items: Vec<String> = diags
            .iter()
            .map(|d| {
                let (line, column) = self.line_col(d.span.start);
                let mut s = format!(
                    "  {{\"code\": {}, \"file\": {}, \"line\": {line}, \"column\": {column}, \"message\": {}",
                    quote(d.code), quote(&self.files[self.file(d.span.start)].path), quote(&d.message)
                );
                if let Some(h) = &d.help {
                    s.push_str(&format!(", \"help\": {}", quote(h)));
                }
                if let Some(f) = &d.fix {
                    let (line, column) = self.line_col(f.span.start);
                    let old = &self.text[f.span.start as usize..f.span.end as usize];
                    s.push_str(&format!(
                        ", \"fix\": {{\"line\": {line}, \"column\": {column}, \"replace\": {}, \"with\": {}}}",
                        quote(old), quote(&f.with)
                    ));
                }
                s.push('}');
                s
            })
            .collect();
        if items.is_empty() { "[]".into() } else { format!("[\n{}\n]", items.join(",\n")) }
    }
}

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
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
    out
}
