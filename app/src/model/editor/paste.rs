//! Paste: a line copied without a selection, indentation of a pasted block, and text pasted into a
//! string literal (Settings › Editor › General › Smart Keys).

use super::smart::{Inside, Lang, inside};
use super::{Document, EditKind};

/// Width of the leading blanks.
fn columns(s: &str, tab: usize) -> usize {
    let mut n = 0;
    for c in s.chars() {
        match c {
            ' ' => n += 1,
            '\t' => n += tab - n % tab,
            _ => break,
        }
    }
    n
}

fn pad(n: usize, unit: &str, tab: usize) -> String {
    if unit.starts_with('\t') { "\t".repeat(n / tab) + &" ".repeat(n % tab) } else { " ".repeat(n) }
}

/// Moves a block so that it starts at column `to`; its own structure stays.
fn shift(text: &str, to: usize, unit: &str, tab: usize) -> String {
    let step = if unit.starts_with('\t') { tab } else { unit.len().max(1) };
    let lines: Vec<&str> = text.split('\n').collect();
    let filled = |l: &&&str| !l.trim().is_empty();
    let first = lines[0];
    let indented = first.starts_with([' ', '\t']);
    let Some(mut base) = lines[1..].iter().filter(filled).map(|l| columns(l, tab)).min() else { return if indented && lines.len() > 1 { first.trim_start().to_owned() + "\n" } else { text.to_owned() } };
    if indented {
        base = base.min(columns(first, tab));
    } else if first.trim_end().ends_with([':', '{', '(', '[']) {
        // Copied from the middle of the line: a block opener stood one level above its body.
        base = base.saturating_sub(step);
    }
    let mut out = first.trim_start().to_owned();
    for l in &lines[1..] {
        out.push('\n');
        if !l.trim().is_empty() {
            out.push_str(&pad((columns(l, tab) + to).saturating_sub(base), unit, tab));
            out.push_str(l.trim_start());
        }
    }
    out
}

fn escape(text: &str, quote: char, rust: bool) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => out.extend(['\\', c]),
            c if (c as u32) < 32 => out.push_str(&if rust { format!("\\u{{{:x}}}", c as u32) } else { format!("\\u{:04x}", c as u32) }),
            c => out.push(c),
        }
    }
    out
}

const ESCAPING: &[&str] = &["python", "javascript", "javascriptreact", "typescript", "typescriptreact", "java", "kotlin", "scala", "c", "cpp", "csharp", "go", "rust", "json", "jsonc", "php", "dart", "swift"];

impl Document {
    /// The quote of the plain one-line string literal the caret is in.
    fn plain_string(&self, lang: &Lang) -> Option<char> {
        if !ESCAPING.contains(&lang.id.as_str()) { return None; }
        let (line, col) = self.line_col(self.selection().0);
        let before: Vec<char> = self.line_text(line).chars().take(col).collect();
        let Inside::Text(q, 1, at) = inside(&before, lang) else { return None };
        let raw = before[..at].iter().rev().take_while(|c| c.is_alphanumeric() || **c == '#').any(|c| matches!(c, 'r' | 'R'));
        (q != '`' && !raw).then_some(q)
    }

    /// Ctrl+V. `line`: the text is a whole line that was copied without a selection.
    pub fn paste_text(&mut self, text: &str, line: bool, lang: &Lang) {
        let text = text.replace("\r\n", "\n");
        let options = crate::state::options();
        let keys = &options.editor.smart_keys;
        let carets = self.extra.len() + 1;
        if carets > 1 && !line && text.strip_suffix('\n').unwrap_or(&text).split('\n').count() == carets {
            return self.paste_all(&text);
        }
        if line && self.has_selection() {
            // Lines over selected lines.
            return self.for_each_caret(|d, _| d.insert(&text, EditKind::Other));
        }
        if line && self.all_carets().iter().all(|c| c.caret == c.anchor) {
            let mut done = usize::MAX;
            return self.for_each_caret(|d, _| {
                let (at, col) = d.line_col(d.caret);
                let len = d.line_text(at).chars().count();
                match keys.line_paste_mode.as_str() {
                    "caret" => d.insert(&text, EditKind::Other),
                    "trim" if col > 0 && col < len => d.insert(text.trim(), EditKind::Other),
                    _ => {
                        // Two carets of one line get it once.
                        if done == at { return; }
                        let caret = d.caret;
                        d.caret = d.rope.line_to_char(at);
                        d.anchor = d.caret;
                        let n = text.chars().count();
                        d.insert(&text, EditKind::Other);
                        d.caret = caret + n;
                        d.anchor = d.caret;
                        done = at + text.matches('\n').count();
                    }
                }
            });
        }
        let tab = options.editor.tab_size.clamp(1, 16) as usize;
        self.for_each_caret(|d, _| {
            if keys.escape_on_paste && let Some(q) = d.plain_string(lang) {
                return d.insert(&escape(&text, q, lang.id == "rust"), EditKind::Other);
            }
            if keys.reformat_on_paste == "none" || !text.contains('\n') || text.trim().is_empty() {
                return d.insert(&text, EditKind::Other);
            }
            let (at, col) = d.line_col(d.selection().0);
            let own = d.line_text(at);
            let before: String = own.chars().take(col).collect();
            if !before.trim().is_empty() {
                let to = columns(&own, tab);
                // The first line goes on where the caret is, so its blanks count.
                let kept = text.len() - text.trim_start_matches([' ', '\t']).len();
                let block = shift(&text[kept..], to, &d.indent, tab);
                return d.insert(&format!("{}{block}", &text[..kept]), EditKind::Other);
            }
            let mut to = columns(&before, tab);
            if lang.id == "python" {
                // Below a line that opens a block: into it.
                let above = (0..at).rev().take(200).map(|l| d.line_text(l)).find(|l| !l.trim().is_empty());
                if let Some(a) = above.filter(|a| a.split('#').next().unwrap_or(a).trim_end().ends_with(':')) && to <= columns(&a, tab) {
                    to = columns(&a, tab) + if d.indent.starts_with('\t') { tab } else { d.indent.len().max(1) };
                }
            }
            let end = d.selection().1;
            d.anchor = d.rope.line_to_char(at);
            d.caret = end;
            d.insert(&format!("{}{}", pad(to, &d.indent, tab), shift(&text, to, &d.indent, tab)), EditKind::Other);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ide_core::{LanguageId, settings::Settings};

    fn doc(text: &str) -> Document {
        let caret = text.chars().position(|c| c == '|').unwrap();
        let mut d = Document::from_text(None, &text.replace('|', ""));
        d.indent = "    ".into();
        (d.caret, d.anchor) = (caret, caret);
        d
    }
    fn shown(d: &Document) -> String {
        let mut s: Vec<char> = d.rope.chars().collect();
        s.insert(d.caret, '|');
        s.into_iter().collect()
    }
    fn paste(at: &str, text: &str, line: bool) -> String {
        let mut d = doc(at);
        d.paste_text(text, line, &Lang::new(&LanguageId::new("python")));
        let r = shown(&d);
        d.undo();
        assert_eq!(d.rope.to_string(), at.replace('|', ""), "one undo step");
        r
    }

    #[test]
    fn a_copied_line_goes_where_the_setting_says() {
        let mut s = Settings::default();
        crate::state::install_options(s.clone());
        assert_eq!(paste("a\nb|b\n", "x = 1\n", true), "a\nx = 1\nb|b\n");
        s.editor.smart_keys.line_paste_mode = "caret".into();
        crate::state::install_options(s.clone());
        assert_eq!(paste("a\nb|b\n", "x = 1\n", true), "a\nbx = 1\n|b\n");
        s.editor.smart_keys.line_paste_mode = "trim".into();
        crate::state::install_options(s);
        assert_eq!(paste("a\nb|b\n", "    x = 1\n", true), "a\nbx = 1|b\n");
        assert_eq!(paste("a\n|bb\n", "x = 1\n", true), "a\nx = 1\n|bb\n");
        crate::state::install_options(Settings::default());
    }

    #[test]
    fn a_block_takes_the_indentation_of_the_caret() {
        crate::state::install_options(Settings::default());
        assert_eq!(paste("def f():\n    |\n", "if x:\n    a()\nb()", false), "def f():\n    if x:\n        a()\n    b()|\n");
        // Copied with the indentation of a method, and from the middle of its first line.
        assert_eq!(paste("def f():\n    |\n", "        if x:\n            a()\n", false), "def f():\n    if x:\n        a()\n|\n");
        assert_eq!(paste("def f():\n    |\n", "if x:\n            a()", false), "def f():\n    if x:\n        a()|\n");
        assert_eq!(paste("def f():\n|\n", "a()\nb()", false), "def f():\n    a()\n    b()|\n");
        let mut s = Settings::default();
        s.editor.smart_keys.reformat_on_paste = "none".into();
        crate::state::install_options(s);
        assert_eq!(paste("def f():\n    |\n", "a()\nb()", false), "def f():\n    a()\nb()|\n");
        crate::state::install_options(Settings::default());
    }

    #[test]
    fn text_in_a_string_is_escaped() {
        crate::state::install_options(Settings::default());
        assert_eq!(paste("p = \"|\"", "C:\\new\t\"x\"\n", false), "p = \"C:\\\\new\\t\\\"x\\\"\\n|\"");
        assert_eq!(paste("p = r\"|\"", "C:\\new", false), "p = r\"C:\\new|\"");
        assert_eq!(paste("p = \"\"\"|", "C:\\new", false), "p = \"\"\"C:\\new|");
        let mut s = Settings::default();
        s.editor.smart_keys.escape_on_paste = false;
        crate::state::install_options(s);
        assert_eq!(paste("p = \"|\"", "a\\b", false), "p = \"a\\b|\"");
        crate::state::install_options(Settings::default());
    }
}
