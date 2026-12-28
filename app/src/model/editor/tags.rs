//! Simultaneous `<tag></tag>` editing: the other tag of a pair changes with the one being typed.

use super::{Caret, Document};

/// How far the partner of a tag is looked for.
const REACH: usize = 200_000;
/// HTML elements without an end tag.
const VOID: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"];

fn name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.')
}

pub fn has_tags(lang: &str) -> bool {
    matches!(lang, "xml" | "html" | "vue" | "svelte" | "javascriptreact" | "typescriptreact" | "xsl" | "svg" | "jinja" | "django-html")
}

struct Tag {
    close: bool,
    /// Char range of the name.
    name: (usize, usize),
    empty: bool,
}

/// The tag that starts at the `<` of `s[i]`, and where to go on.
fn tag_at(s: &[char], i: usize) -> (Option<Tag>, usize) {
    if s[i..].starts_with(&['<', '!', '-', '-']) {
        let end = (i + 4..s.len()).find(|&k| s[k..].starts_with(&['-', '-', '>'])).map_or(s.len(), |k| k + 3);
        return (None, end);
    }
    let close = s.get(i + 1) == Some(&'/');
    let a = i + 1 + usize::from(close);
    let mut b = a;
    while b < s.len() && name_char(s[b]) { b += 1; }
    if a == b && s.get(b) != Some(&'>') { return (None, i + 1); }
    let mut quote = None;
    let mut k = b;
    while k < s.len() {
        match (quote, s[k]) {
            (Some(q), c) if c == q => quote = None,
            (None, c @ ('"' | '\'')) => quote = Some(c),
            (None, '>') => return (Some(Tag { close, name: (a, b), empty: s[k - 1] == '/' }), k + 1),
            // Not finished: the next tag begins.
            (None, '<') => break,
            _ => {}
        }
        k += 1;
    }
    (None, k)
}

impl Document {
    /// The name around the caret and the name of the tag's partner, when both are the same.
    fn tag_pair(&self, html: bool) -> Option<((usize, usize), (usize, usize))> {
        let n = self.rope.len_chars();
        let mut a = self.caret;
        while a > 0 && name_char(self.rope.char(a - 1)) && self.caret - a < 100 { a -= 1; }
        let before = |k: usize| a.checked_sub(k).map(|p| self.rope.char(p));
        if before(1) != Some('<') && !(before(1) == Some('/') && before(2) == Some('<')) { return None; }
        let from = a.saturating_sub(REACH);
        let s: Vec<char> = self.rope.slice(from..(a + REACH).min(n)).chars().collect();
        let mut open: Vec<Tag> = Vec::new();
        let mut i = 0;
        let own = a - from;
        while i < s.len() {
            if s[i] != '<' {
                i += 1;
                continue;
            }
            let (tag, next) = tag_at(&s, i);
            i = next;
            let Some(tag) = tag else { continue };
            let text = |t: &Tag| s[t.name.0..t.name.1].iter().collect::<String>();
            if !tag.close {
                if !tag.empty && !(html && VOID.contains(&text(&tag).to_lowercase().as_str())) { open.push(tag); }
                continue;
            }
            let Some(at) = open.iter().rposition(|o| text(o) == text(&tag)) else {
                if tag.name.0 == own { return None; }
                continue;
            };
            let start = open.swap_remove(at);
            open.truncate(at);
            let (x, y) = ((start.name.0 + from, start.name.1 + from), (tag.name.0 + from, tag.name.1 + from));
            if start.name.0 == own { return Some((x, y)); }
            if tag.name.0 == own { return Some((y, x)); }
        }
        None
    }

    /// Runs `edit` at the caret and at the same place of the partner tag's name, as one undo step.
    /// `false`: the caret is not in the name of a paired tag, nothing was done.
    pub fn edit_tags(&mut self, lang: &str, edit: impl FnMut(&mut Document, usize)) -> bool {
        if !has_tags(lang) || self.has_selection() || self.has_carets() { return false; }
        let Some((own, other)) = self.tag_pair(lang != "xml") else { return false };
        let at = other.0 + (self.caret - own.0);
        let mark = self.undo.len();
        self.extra = vec![Caret { caret: at, anchor: at, goal: None }];
        self.for_each_caret(edit);
        self.extra.clear();
        for e in self.undo.iter_mut().skip(mark) {
            e.extra_before.clear();
            e.extra_after.clear();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::editor::EditKind;

    fn typed(text: &str, ch: &str) -> Option<String> {
        let caret = text.chars().position(|c| c == '|').unwrap();
        let mut d = Document::from_text(None, &text.replace('|', ""));
        (d.caret, d.anchor) = (caret, caret);
        let done = d.edit_tags("xml", |d, _| if ch.is_empty() { d.backspace() } else { d.insert(ch, EditKind::Typing) });
        assert!(!d.has_carets());
        let out = d.rope.to_string();
        d.undo();
        assert!(!done || d.rope.to_string() == text.replace('|', "") && !d.has_carets());
        done.then_some(out)
    }

    #[test]
    fn both_tags_of_a_pair_change() {
        assert_eq!(typed("<a><field|><field/></field></a>", "s").unwrap(), "<a><fields><field/></fields></a>");
        assert_eq!(typed("<div>\n <div class=\"a>b\">x</div|>\n</div>", "").unwrap(), "<div>\n <di class=\"a>b\">x</di>\n</div>");
        assert_eq!(typed("<|div><!-- </div> --></div>", "x").unwrap(), "<xdiv><!-- </div> --></xdiv>");
        assert_eq!(typed("<field| name=\"a\"/><field>x</field>", "s"), None);
        assert_eq!(typed("<div| class=\"x\">", "s"), None);
        assert_eq!(typed("<div cla|ss=\"x\"></div>", "s"), None);
    }
}
