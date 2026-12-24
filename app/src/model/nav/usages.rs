//! Usages of a symbol: where a language server (or a word search) found it, how it is used
//! there, and the line around it.

use super::super::lsp::Loc;
use super::search::{read_text, rel_path};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The groups of Group By › Usage Type, in the order the window shows them.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub enum Kind {
    Declaration,
    Import,
    Superclass,
    Call,
    Write,
    Read,
    Str,
    Comment,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Declaration => "Declaration",
            Kind::Import => "Usage in import statement",
            Kind::Superclass => "Usage in superclass list",
            Kind::Call => "Function call",
            Kind::Write => "Value write",
            Kind::Read => "Value read",
            Kind::Str => "Usage in string literal",
            Kind::Comment => "Usage in comment",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    pub path: PathBuf,
    /// `/`-separated path relative to the project.
    pub rel: String,
    pub line: usize,
    /// Char columns in the file's line.
    pub col: usize,
    pub end: usize,
    /// The line without its indent; `indent` chars were cut.
    pub text: String,
    pub indent: usize,
    pub kind: Kind,
}

impl Usage {
    /// The usage as a byte range of `text`.
    pub fn mark(&self) -> (usize, usize) {
        let at = |c: usize| self.text.char_indices().nth(c.saturating_sub(self.indent)).map_or(self.text.len(), |x| x.0);
        (at(self.col), at(self.end))
    }
}

/// How the chars `col..end` of `line` are used.
pub fn classify(ext: &str, line: &str, col: usize, end: usize) -> Kind {
    let chars: Vec<char> = line.chars().collect();
    let (col, end) = (col.min(chars.len()), end.min(chars.len()));
    let python = matches!(ext, "py" | "pyi" | "pyw");
    let hash = python || matches!(ext, "sh" | "bash" | "yaml" | "yml" | "toml" | "rb" | "");
    let mut quote: Option<char> = None;
    let mut depth = 0i32;
    let mut i = 0;
    while i < col {
        let c = chars[i];
        match quote {
            Some(_) if c == '\\' => i += 1,
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None => match c {
                '"' | '\'' | '`' => quote = Some(c),
                '#' if hash => return Kind::Comment,
                '/' if !hash && chars.get(i + 1) == Some(&'/') => return Kind::Comment,
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                _ => {}
            },
        }
        i += 1;
    }
    let before: String = chars[..col].iter().collect();
    let after: String = chars[end..].iter().collect();
    let (head, after) = (line.trim_start(), after.trim_start());
    if quote.is_some() {
        return Kind::Str;
    }
    if ["import ", "from ", "use ", "#include", "export * from", "require("].iter().any(|p| head.starts_with(p)) && !(head.starts_with("from ") && !head.contains("import")) {
        return Kind::Import;
    }
    let last = before.split_whitespace().last().unwrap_or_default();
    let glued = before.ends_with(|c: char| !c.is_whitespace());
    if !glued && matches!(last, "def" | "class" | "fn" | "func" | "function" | "struct" | "interface" | "enum" | "trait" | "type" | "const" | "let" | "var" | "val") {
        return Kind::Declaration;
    }
    if head.starts_with("class ") && (depth > 0 || before.contains(" extends ") || before.contains(" implements ")) {
        return Kind::Superclass;
    }
    if after.starts_with('(') {
        return Kind::Call;
    }
    let loop_var = (before.trim_start().starts_with("for ") || before.contains(" for ")) && !before.contains(" in ") && !before.contains(" of ") && (after.starts_with("in ") || after.starts_with("of ") || after.starts_with(','));
    if loop_var || last == "as" && !glued && python || depth <= 0 && assigns(after) || depth <= 0 && after.starts_with(':') && after.contains(" = ") && !before.contains('=') {
        return Kind::Write;
    }
    Kind::Read
}

fn assigns(after: &str) -> bool {
    if ["=>", "==", "=~"].iter().any(|p| after.starts_with(p)) {
        return false;
    }
    ["=", ":=", "+=", "-=", "*=", "/=", "//=", "%=", "**=", "|=", "&=", "^=", "<<=", ">>=", "@=", "++", "--"].iter().any(|p| after.starts_with(p))
}

fn char_col(line: &str, utf16: u32) -> usize {
    let mut n = 0;
    for (i, c) in line.chars().enumerate() {
        if n >= utf16 {
            return i;
        }
        n += c.len_utf16() as u32;
    }
    line.chars().count()
}

fn usage(root: &Path, path: &Path, line: usize, text: &str, col: usize, end: usize) -> Usage {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let cut = text.trim_start();
    Usage {
        path: path.to_path_buf(),
        rel: rel_path(root, path),
        line,
        col,
        end,
        text: cut.trim_end().chars().take(400).collect(),
        indent: text.chars().count() - cut.chars().count(),
        kind: classify(&ext, text, col, end),
    }
}

/// Reads the lines of `locs`; `overlay` holds the unsaved text of open files.
pub fn load(root: &Path, mut locs: Vec<Loc>, overlay: &HashMap<PathBuf, String>) -> Vec<Usage> {
    locs.sort_by(|a, b| (&a.path, a.line, a.col).cmp(&(&b.path, b.line, b.col)));
    locs.dedup_by(|a, b| (&a.path, a.line, a.col) == (&b.path, b.line, b.col));
    let mut out = Vec::with_capacity(locs.len());
    for file in locs.chunk_by(|a, b| a.path == b.path) {
        let text = overlay.get(&file[0].path).cloned().or_else(|| read_text(&file[0].path)).unwrap_or_default();
        let mut lines = text.lines().enumerate();
        let mut cur = (usize::MAX, "");
        for l in file {
            while cur.0 == usize::MAX || cur.0 < l.line as usize {
                match lines.next() {
                    Some(n) => cur = n,
                    None => break,
                }
            }
            let line = if cur.0 == l.line as usize { cur.1 } else { "" };
            let col = char_col(line, l.col);
            let end = if l.end_col > l.col { char_col(line, l.end_col) } else { line.chars().count() };
            out.push(usage(root, &l.path, l.line as usize, line, col, end));
        }
    }
    out
}

/// The hits of a word search as usages.
pub fn from_hits(root: &Path, files: &[super::search::FileHit]) -> Vec<Usage> {
    let mut out = Vec::new();
    for f in files {
        for l in &f.lines {
            let first = l.ranges.first().map_or(0, |r| l.text[..r.0].chars().count());
            for r in &l.ranges {
                let col = l.col + l.text[..r.0].chars().count() - first;
                let len = l.text[r.0..r.1].chars().count();
                let mut u = usage(root, &f.path, l.line, &l.text, 0, 0);
                // `text` may be a clipped part of the line: columns count from the real one.
                let shift = l.col - first.min(l.col);
                u.kind = classify(f.path.extension().and_then(|e| e.to_str()).unwrap_or_default(), &l.text, col - shift, col - shift + len);
                u.indent += shift;
                (u.col, u.end) = (col, col + len);
                out.push(u);
            }
        }
    }
    out
}

/// The identifier around a char column: (start, end).
pub fn word_at(line: &str, col: usize) -> Option<(usize, usize)> {
    let c: Vec<char> = line.chars().collect();
    let id = |i: usize| c.get(i).is_some_and(|c| c.is_alphanumeric() || *c == '_' || *c == '$');
    let at = if id(col) { col } else if col > 0 && id(col - 1) { col - 1 } else { return None };
    let s = (0..=at).rev().take_while(|&i| id(i)).last()?;
    let e = (at..c.len()).take_while(|&i| id(i)).last()? + 1;
    Some((s, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(line: &str, word: &str) -> Kind {
        let b = line.rfind(word).unwrap();
        let col = line[..b].chars().count();
        classify("py", line, col, col + word.chars().count())
    }

    #[test]
    fn usage_types() {
        use Kind::*;
        for (line, word, want) in [
            ("from hr.models import Employee", "Employee", Import),
            ("class Boss(Employee):", "Employee", Superclass),
            ("class Boss(Employee):", "Boss", Declaration),
            ("    def compute(self):", "compute", Declaration),
            ("    x = self.compute()", "compute", Call),
            ("    self.total = 3", "total", Write),
            ("    self.total += 3", "total", Write),
            ("    total: int = 3", "total", Write),
            ("    if self.total == 3:", "total", Read),
            ("    f(total=3)", "total", Read),
            ("    for item in lines:", "item", Write),
            ("    name = 'total'", "total", Str),
            ("    pass  # total", "total", Comment),
        ] {
            assert_eq!(kind(line, word), want, "{line} / {word}");
        }
    }

    #[test]
    fn loads_lines_with_utf16_columns() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.py");
        std::fs::write(&p, "x = 1\n    s = '😀'; x = 2\n").unwrap();
        let locs = vec![Loc { path: p.clone(), line: 1, col: 14, end_col: 15 }, Loc { path: p.clone(), line: 0, col: 0, end_col: 1 }];
        let u = load(d.path(), locs, &HashMap::new());
        assert_eq!((u[0].line, u[0].kind), (0, Kind::Write));
        assert_eq!((u[1].line, u[1].col, u[1].indent), (1, 13, 4));
        assert_eq!(&u[1].text[u[1].mark().0..u[1].mark().1], "x");
        assert_eq!(u[1].rel, "a.py");
    }

    #[test]
    fn word_under_the_caret() {
        assert_eq!(word_at("a.compute()", 5), Some((2, 9)));
        assert_eq!(word_at("a.compute()", 9), Some((2, 9)));
        assert_eq!(word_at("a + b", 2), None);
    }
}
