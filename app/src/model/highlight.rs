//! Syntax colouring through the backend's own tree-sitter grammars and
//! highlight queries (`ide-language`), converted to per-line char spans.

use ide_core::LanguageId;
use ide_language::{LanguageRegistry, Syntax, SyntaxHighlightKind};
use ropey::Rope;
use std::path::Path;
use std::sync::OnceLock;

pub struct Languages {
    registry: LanguageRegistry,
    pub(crate) syntax: Syntax,
}

pub fn languages() -> &'static Languages {
    static L: OnceLock<Languages> = OnceLock::new();
    L.get_or_init(|| Languages {
        registry: LanguageRegistry::load(None).unwrap_or_else(|_| LanguageRegistry::from_configs(Vec::new())),
        syntax: Syntax::new(),
    })
}

impl Languages {
    pub fn detect(&self, path: &Path, first_line: Option<&str>) -> LanguageId {
        self.registry.detect(path, first_line)
    }

    pub fn name(&self, id: &LanguageId) -> String {
        self.registry.get(id).map(|c| c.name).unwrap_or_else(|| "Plain text".into())
    }

    pub fn block_comment(&self, id: &LanguageId) -> Option<(String, String)> {
        self.registry.get(id).and_then(|c| c.block_comment)
    }

    pub fn line_comment(&self, id: &LanguageId) -> String {
        self.registry.get(id).and_then(|c| c.line_comment).unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Span {
    pub start: u32,
    pub end: u32,
    pub kind: SyntaxHighlightKind,
}

/// Colours of a short text as (UTF-16 start, length, kind), for text layouts.
pub fn utf16_spans(lang: &LanguageId, text: &str) -> Vec<(u32, u32, SyntaxHighlightKind)> {
    let rope = Rope::from_str(text);
    let mut out = Vec::new();
    for (i, spans) in Highlights::compute(lang, &rope, 0).lines.iter().enumerate() {
        let base = rope.line_to_char(i);
        for s in spans {
            let (a, z) = (rope.char_to_utf16_cu(base + s.start as usize), rope.char_to_utf16_cu(base + s.end as usize));
            out.push((a as u32, (z - a) as u32, s.kind));
        }
    }
    out
}

/// Highlight spans of a whole document, bucketed by line (char columns).
#[derive(Default)]
pub struct Highlights {
    pub version: u64,
    pub lines: Vec<Vec<Span>>,
    /// Markdown only: bold, italic… text as (line, start, end, flags), by line, and fenced code
    /// that gets its colours when it is on screen (`viewers::markdown::source`).
    pub fonts: Vec<(u32, u32, u32, u8)>,
    pub fences: Vec<crate::win::viewers::markdown::source::Fence>,
}

impl Highlights {
    pub fn compute(lang: &LanguageId, rope: &Rope, version: u64) -> Self {
        if lang.0 == "markdown" {
            return crate::win::viewers::markdown::source::highlight(rope, version);
        }
        let text = rope.to_string();
        if lang.0 == "http" {
            return Self { version, lines: super::httplang::spans(&text), fences: Vec::new(), fonts: Default::default() };
        }
        let mut lines: Vec<Vec<Span>> = vec![Vec::new(); rope.len_lines()];
        if let Some(h) = languages().syntax.highlights(lang, &text) {
            let total16 = rope.len_utf16_cu();
            for t in h.data.chunks_exact(3) {
                let (from16, to16) = (t[0] as usize, t[1] as usize);
                if from16 >= to16 || to16 > total16 {
                    continue;
                }
                let Some(&kind) = h.kinds.get(t[2] as usize) else { continue };
                let a = rope.utf16_cu_to_char(from16);
                let b = rope.utf16_cu_to_char(to16);
                // Split multi-line tokens (docstrings, block comments) per line.
                let mut pos = a;
                while pos < b {
                    let line = rope.char_to_line(pos);
                    let ls = rope.line_to_char(line);
                    let le = if line + 1 < rope.len_lines() { rope.line_to_char(line + 1) } else { rope.len_chars() };
                    let end = b.min(le);
                    if end > pos {
                        lines[line].push(Span { start: (pos - ls) as u32, end: (end - ls) as u32, kind });
                    }
                    pos = end.max(pos + 1);
                }
            }
        }
        Self { version, lines, ..Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_gets_colours() {
        let path = Path::new("x.py");
        let lang = languages().detect(path, None);
        let rope = Rope::from_str("def f(x):\n    return \"s\" + 1  # c\n");
        let h = Highlights::compute(&lang, &rope, 1);
        let n: usize = h.lines.iter().map(|l| l.len()).sum();
        assert!(n >= 3, "lang={lang:?} spans={n}");
    }

    #[test]
    fn common_languages_get_colours() {
        let samples = [
            ("a.rs", "fn main() { let x = \"s\"; } // c"),
            ("a.js", "function f(x) { return \"s\" + 1; } // c"),
            ("a.ts", "function f(x: number): string { return \"s\"; } // c"),
            ("a.json", "{\"a\": 1, \"b\": true}"),
            ("a.xml", "<record id=\"x\"><field name=\"n\">v</field></record>"),
            ("a.html", "<div class=\"x\">hi</div>"),
            ("a.css", ".a { color: red; }"),
            ("a.yaml", "a: 1
b: \"s\""),
            ("a.toml", "[a]
b = \"s\""),
            ("a.go", "package main
func main() { x := \"s\" }"),
            ("a.java", "class A { void f() { String s = \"s\"; } }"),
            ("a.c", "int main() { return 0; } // c"),
            ("a.sh", "echo \"hi\" # c"),
            ("a.sql", "SELECT 1 FROM t -- c"),
            ("a.php", "<?php function f() { return \"s\"; }"),
            ("a.rb", "def f
  \"s\"
end"),
        ];
        let mut bad = Vec::new();
        for (name, text) in samples {
            let lang = languages().detect(Path::new(name), None);
            let h = Highlights::compute(&lang, &Rope::from_str(text), 1);
            if h.lines.iter().map(|l| l.len()).sum::<usize>() == 0 {
                bad.push(name);
            }
        }
        assert!(bad.is_empty(), "no colours for {bad:?}");
    }

    /// XML as OpenIDEA paints it: brackets and names in the tag colour, attribute names in
    /// `--syn-attribute` (the Macro slot), values with their quotes as strings, text plain.
    #[test]
    fn xml_matches_openidea_colours() {
        use SyntaxHighlightKind as K;
        let text = "<?xml version=\"1.0\"?>\n<!-- c -->\n<field name=\"numbercall\">-1 &amp;<br/></field>";
        let rope = Rope::from_str(text);
        let lang = languages().detect(Path::new("cron.xml"), None);
        let h = Highlights::compute(&lang, &rope, 1);
        let at = |line: usize, col: usize| h.lines[line].iter().find(|s| s.start as usize <= col && col < s.end as usize).map(|s| s.kind);
        let line2: Vec<char> = text.lines().nth(2).unwrap().chars().collect();
        let col = |needle: &str| line2.iter().collect::<String>().find(needle).unwrap();
        assert_eq!(at(0, 0), Some(K::Keyword), "prolog");
        assert_eq!(at(0, 15), Some(K::Keyword), "prolog value");
        assert_eq!(at(1, 5), Some(K::Comment));
        assert_eq!(at(2, 0), Some(K::Tag), "<");
        assert_eq!(at(2, 1), Some(K::Tag), "field");
        assert_eq!(at(2, col("name")), Some(K::Macro), "attribute name");
        assert_eq!(at(2, col("=")), None, "=");
        assert_eq!(at(2, col("\"")), Some(K::String), "opening quote");
        assert_eq!(at(2, col("numbercall")), Some(K::String));
        assert_eq!(at(2, col(">-1")), Some(K::Tag), ">");
        assert_eq!(at(2, col("-1")), None, "text");
        assert_eq!(at(2, col("</")), Some(K::Tag), "</");
        assert_eq!(at(2, col("/>")), Some(K::Tag), "/>");
        assert_eq!(at(2, col("&amp;")), Some(K::String), "entity");
    }

    /// Colours of every `OSIRIS_HL_DIR/sample.*` as `line, start, end, rrggbb` rows, for a diff
    /// against OpenIDEA's rendered tokens (`app/tools/hl_diff.py`).
    #[test]
    #[ignore = "writes OSIRIS_HL_DIR/../osiris-hl.json"]
    fn dump_colours() {
        let dir = std::path::PathBuf::from(std::env::var_os("OSIRIS_HL_DIR").expect("OSIRIS_HL_DIR"));
        let mut out = serde_json::Map::new();
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let text = std::fs::read_to_string(e.path()).unwrap();
            let h = Highlights::compute(&languages().detect(&e.path(), text.lines().next()), &Rope::from_str(&text), 1);
            let rows: Vec<_> = h.lines.iter().enumerate().flat_map(|(l, v)| v.iter().map(move |s| {
                serde_json::json!([l, s.start, s.end, format!("{:06x}", crate::theme::Theme::DARK.syntax(s.kind) >> 8), format!("{:?}", s.kind)])
            })).collect();
            out.insert(e.file_name().to_string_lossy().into_owned(), rows.into());
        }
        std::fs::write(dir.join("../osiris-hl.json"), serde_json::Value::Object(out).to_string()).unwrap();
    }
}
