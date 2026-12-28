//! CamelHumps words and Cycle Identifier Case.

use super::{Document, EditKind};

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    Upper,
    Lower,
    Digit,
    Under,
    Space,
    Other,
}

fn kind(c: char) -> Kind {
    match c {
        '_' | '$' => Kind::Under,
        _ if c.is_whitespace() => Kind::Space,
        _ if c.is_uppercase() => Kind::Upper,
        _ if c.is_numeric() => Kind::Digit,
        _ if c.is_alphabetic() => Kind::Lower,
        _ => Kind::Other,
    }
}

/// Whether a hump starts at `i`: `parse|HTML|Document`, `snake_|case`.
fn hump(at: &dyn Fn(usize) -> Option<char>, i: usize) -> bool {
    let (Some(a), Some(b)) = (i.checked_sub(1).and_then(at).map(kind), at(i).map(kind)) else { return true };
    let wordy = |k| matches!(k, Kind::Upper | Kind::Lower | Kind::Digit);
    match (a, b) {
        (_, Kind::Space) => false,
        (Kind::Upper, Kind::Lower) => false,
        (a, Kind::Under) if wordy(a) => false,
        (Kind::Upper, Kind::Upper) => at(i + 1).map(kind) == Some(Kind::Lower),
        (a, b) => a != b,
    }
}

impl Document {
    /// The next hump of the line, or the line's edge; past the edge, the next line.
    pub fn hump_from(&self, p: usize, right: bool) -> usize {
        let n = self.rope.len_chars();
        let at = |i: usize| (i < n).then(|| self.rope.char(i));
        if right {
            if p >= n || at(p) == Some('\n') { return (p + 1).min(n); }
            (p + 1..n).find(|&i| at(i) == Some('\n') || hump(&at, i)).unwrap_or(n)
        } else {
            if p == 0 || at(p - 1) == Some('\n') { return p.saturating_sub(1); }
            (0..p).rev().find(|&i| i == 0 || at(i - 1) == Some('\n') || hump(&at, i)).unwrap_or(0)
        }
    }

    /// Ctrl+Left and Ctrl+Right with CamelHumps words.
    pub fn move_hump(&mut self, right: bool, select: bool) {
        self.caret = self.hump_from(self.caret, right);
        if !select { self.anchor = self.caret; }
        self.goal_col = None;
    }

    /// Ctrl+Backspace and Ctrl+Delete with CamelHumps words.
    pub fn delete_hump(&mut self, right: bool) {
        if !self.has_selection() { self.anchor = self.hump_from(self.caret, right); }
        if self.has_selection() { self.insert("", EditKind::Other); }
    }

    /// Shift+Alt+U: the selection or the name at each caret in the next case style.
    pub fn cycle_case(&mut self) {
        let o = &crate::state::options().editor.smart_keys.cycle_case;
        let on = [o.snake, o.screaming, o.kebab, o.camel, o.pascal];
        self.for_each_caret(|d, _| {
            let (caret, sel) = (d.caret, d.has_selection());
            if !sel {
                let Some((mut a, mut b)) = super::search::word_at(&d.rope, d.caret) else { return };
                // A name in kebab-case is one name when the cycle can write it.
                if on[2] {
                    let c = |i: usize| (i < d.rope.len_chars()).then(|| d.rope.char(i));
                    let name = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
                    while a > 1 && c(a - 1) == Some('-') && name(c(a - 2)) {
                        a -= 1;
                        while a > 0 && name(c(a - 1)) { a -= 1; }
                    }
                    while c(b) == Some('-') && name(c(b + 1)) {
                        b += 1;
                        while name(c(b)) { b += 1; }
                    }
                }
                (d.anchor, d.caret) = (a, b);
            }
            let Some(new) = next_case(&d.selected_text(), on) else {
                if !sel { (d.anchor, d.caret) = (caret, caret); }
                return;
            };
            let a = d.selection().0;
            d.insert(&new, EditKind::Other);
            if sel { d.anchor = a; }
        });
    }
}

fn words(s: &str) -> Vec<String> {
    let c: Vec<char> = s.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut w = String::new();
    for (i, &x) in c.iter().enumerate() {
        if !x.is_alphanumeric() {
            if !w.is_empty() { out.push(std::mem::take(&mut w)); }
            continue;
        }
        let prev = w.chars().last();
        let next_low = c.get(i + 1).is_some_and(|c| c.is_lowercase());
        if x.is_uppercase() && prev.is_some_and(|p| p.is_lowercase() || p.is_numeric() || p.is_uppercase() && next_low) { out.push(std::mem::take(&mut w)); }
        w.push(x);
    }
    if !w.is_empty() { out.push(w); }
    out
}

fn first_upper(w: &str) -> String {
    let mut c = w.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// 0 snake, 1 screaming, 2 kebab, 3 camel, 4 pascal.
fn write(words: &[String], style: usize, acronyms: bool) -> String {
    let low: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    let spelled: Vec<String> = if acronyms { words.to_vec() } else { low.clone() };
    match style {
        0 => low.join("_"),
        1 => low.join("_").to_uppercase(),
        2 => low.join("-"),
        3 => low.iter().take(1).cloned().chain(spelled.iter().skip(1).map(|w| first_upper(w))).collect(),
        _ => spelled.iter().map(|w| first_upper(w)).collect(),
    }
}

/// `s` in the next style of the cycle that writes it differently; underscores around the name stay.
pub fn next_case(s: &str, on: [bool; 5]) -> Option<String> {
    let from = s.find(char::is_alphanumeric)?;
    let to = s.rfind(char::is_alphanumeric).map(|i| i + s[i..].chars().next().unwrap().len_utf8())?;
    let inner = &s[from..to];
    if !inner.chars().any(char::is_alphabetic) || inner.contains('\n') { return None; }
    let upper = !inner.chars().any(char::is_lowercase);
    let split = inner.chars().any(|c| !c.is_alphanumeric());
    let now = if inner.contains('_') { usize::from(upper) } else if split { 2 } else { 3 + usize::from(inner.starts_with(char::is_uppercase)) };
    let list = words(inner);
    // One word has three spellings: name, Name, NAME.
    let all: &[usize] = if list.len() == 1 && !split { &[3, 4, 1, 0] } else { &[0, 1, 2, 3, 4] };
    let order: Vec<usize> = all.iter().copied().filter(|&k| k == now || on[k]).collect();
    let start = order.iter().position(|&k| k == now).unwrap_or(0);
    (1..=order.len()).map(|k| write(&list, order[(start + k) % order.len()], !upper)).find(|n| n != inner).map(|n| format!("{}{n}{}", &s[..from], &s[to..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cycle(s: &str) -> Vec<String> {
        let mut out = vec![s.to_owned()];
        for _ in 0..5 { out.push(next_case(out.last().unwrap(), [true; 5]).unwrap()); }
        out
    }

    #[test]
    fn identifier_case_cycles() {
        assert_eq!(cycle("max_line_len"), ["max_line_len", "MAX_LINE_LEN", "max-line-len", "maxLineLen", "MaxLineLen", "max_line_len"]);
        assert_eq!(cycle("name")[..4], ["name", "Name", "NAME", "name"]);
        assert_eq!(next_case("parseHTTPBody", [true, false, false, false, false]).unwrap(), "parse_http_body");
        assert_eq!(next_case("__own_name__", [false, false, false, true, true]).unwrap(), "__ownName__");
        assert_eq!(next_case("42", [true; 5]), None);
    }

    #[test]
    fn humps() {
        let d = Document::from_text(None, "parseHTMLDocument snake_case_9x (a)\nnext");
        let stops = |right: bool, from: usize| {
            let mut v = vec![];
            let mut p = from;
            loop {
                let q = d.hump_from(p, right);
                if q == p || q > 35 { break }
                v.push(q);
                p = q;
                if p == 0 { break }
            }
            v
        };
        assert_eq!(stops(true, 0), [5, 9, 18, 24, 29, 30, 32, 33, 34, 35]);
        assert_eq!(stops(false, 34), [33, 32, 30, 29, 24, 18, 9, 5, 0]);
    }
}
