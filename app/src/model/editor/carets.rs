//! Multiple carets: adding/removing carets, occurrence selection (Alt+J,
//! Shift+Alt+J, Ctrl+Alt+Shift+J), column selection, and running any
//! single-caret command at every caret as one undo step.

use super::{Caret, Document, EditKind};

impl Document {
    pub fn has_carets(&self) -> bool {
        !self.extra.is_empty()
    }

    /// All carets (primary first), as (caret, anchor).
    pub fn all_carets(&self) -> Vec<Caret> {
        let mut v = Vec::with_capacity(self.extra.len() + 1);
        v.push(Caret { caret: self.caret, anchor: self.anchor, goal: self.goal_col });
        v.extend(self.extra.iter().copied());
        v
    }

    /// Esc: back to the primary caret.
    pub fn collapse_carets(&mut self) -> bool {
        if self.extra.is_empty() {
            return false;
        }
        self.extra.clear();
        true
    }

    /// Alt+Shift+click: adds a caret at `pos`, or removes the caret already there.
    pub fn toggle_caret(&mut self, pos: usize) {
        if let Some(i) = self.extra.iter().position(|c| c.caret == pos || (c.range().0 <= pos && pos < c.range().1)) {
            self.extra.remove(i);
            return;
        }
        if self.caret == pos && !self.extra.is_empty() {
            // Removing the primary: the newest secondary caret takes over.
            let c = self.extra.pop().unwrap();
            self.caret = c.caret;
            self.anchor = c.anchor;
            self.goal_col = c.goal;
            return;
        }
        // The new caret becomes primary, the old one stays as a secondary caret.
        self.extra.push(Caret { caret: self.caret, anchor: self.anchor, goal: self.goal_col });
        self.caret = pos;
        self.anchor = pos;
        self.goal_col = None;
        self.normalize_carets();
    }

    /// Adds a secondary caret (or selection), keeping the primary.
    pub fn push_caret(&mut self, c: Caret) {
        self.extra.push(c);
        self.normalize_carets();
    }

    /// Sorts secondary carets and merges carets/selections that overlap.
    pub fn normalize_carets(&mut self) {
        if self.extra.is_empty() {
            return;
        }
        let n = self.rope.len_chars();
        let primary = Caret { caret: self.caret.min(n), anchor: self.anchor.min(n), goal: self.goal_col };
        let mut all: Vec<(Caret, bool)> = std::iter::once((primary, true))
            .chain(
                self.extra
                    .iter()
                    .map(|c| (Caret { caret: c.caret.min(n), anchor: c.anchor.min(n), goal: c.goal }, false)),
            )
            .collect();
        all.sort_by_key(|(c, _)| c.range());
        let mut out: Vec<(Caret, bool)> = Vec::with_capacity(all.len());
        for (c, p) in all {
            if let Some((last, lp)) = out.last_mut() {
                let (la, lb) = last.range();
                let (a, b) = c.range();
                let overlap = if a == b || la == lb { a < lb || (a == lb && (a == b && la == lb)) } else { a < lb };
                if overlap || (a == la && b == lb) {
                    let (na, nb) = (la.min(a), lb.max(b));
                    let fwd = last.caret >= last.anchor;
                    *last = if fwd {
                        Caret { caret: nb, anchor: na, goal: None }
                    } else {
                        Caret { caret: na, anchor: nb, goal: None }
                    };
                    *lp |= p;
                    continue;
                }
            }
            out.push((c, p));
        }
        let pi = out.iter().position(|(_, p)| *p).unwrap_or(0);
        let (pc, _) = out.remove(pi);
        self.caret = pc.caret;
        self.anchor = pc.anchor;
        self.goal_col = pc.goal;
        self.extra = out.into_iter().map(|(c, _)| c).collect();
    }

    /// Runs `f` at every caret (in text order) as one undo step. `f` sees a
    /// single-caret document and gets the caret's index in text order.
    pub fn for_each_caret(&mut self, mut f: impl FnMut(&mut Document, usize)) {
        if self.extra.is_empty() {
            f(self, 0);
            return;
        }
        let before = (self.caret, self.anchor);
        let extra_before = self.extra.clone();
        let mut all: Vec<(Caret, bool)> =
            std::iter::once((Caret { caret: self.caret, anchor: self.anchor, goal: self.goal_col }, true))
                .chain(self.extra.drain(..).map(|c| (c, false)))
                .collect();
        all.sort_by_key(|(c, _)| c.range().0);
        let mark = self.begin_group();
        let mut delta: isize = 0;
        let mut out = Vec::with_capacity(all.len());
        for (k, (c, primary)) in all.into_iter().enumerate() {
            let n = self.rope.len_chars() as isize;
            self.caret = (c.caret as isize + delta).clamp(0, n) as usize;
            self.anchor = (c.anchor as isize + delta).clamp(0, n) as usize;
            self.goal_col = c.goal;
            let len0 = self.rope.len_chars();
            f(self, k);
            delta += self.rope.len_chars() as isize - len0 as isize;
            out.push((Caret { caret: self.caret, anchor: self.anchor, goal: self.goal_col }, primary));
        }
        let pi = out.iter().position(|(_, p)| *p).unwrap_or(0);
        let (pc, _) = out.remove(pi);
        self.caret = pc.caret;
        self.anchor = pc.anchor;
        self.goal_col = pc.goal;
        self.extra = out.into_iter().map(|(c, _)| c).collect();
        self.normalize_carets();
        self.end_group(mark, before, extra_before);
    }

    /// Typing at every caret.
    pub fn type_char_all(&mut self, ch: char) {
        self.for_each_caret(|d, _| d.type_char(ch));
    }

    /// Paste: with as many clipboard lines as carets, each caret gets its line (IDEA does the same).
    pub fn paste_all(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n");
        let n = self.extra.len() + 1;
        if n > 1 {
            let t = text.strip_suffix('\n').unwrap_or(&text);
            let lines: Vec<&str> = t.split('\n').collect();
            if lines.len() == n {
                let lines: Vec<String> = lines.iter().map(|s| s.to_string()).collect();
                self.for_each_caret(|d, k| d.insert(&lines[k], EditKind::Other));
                return;
            }
        }
        self.for_each_caret(|d, _| d.insert(&text, EditKind::Other));
    }

    /// Text of every selection joined by newlines (Copy with several carets).
    pub fn selections_text(&self) -> String {
        let mut all = self.all_carets();
        all.sort_by_key(|c| c.range().0);
        all.iter().map(|c| self.rope.slice(c.range().0..c.range().1).to_string()).collect::<Vec<_>>().join("\n")
    }

    fn word_range(&self, pos: usize) -> Option<(usize, usize)> {
        let n = self.rope.len_chars();
        let is_w = |c: char| c.is_alphanumeric() || c == '_';
        let mut a = pos.min(n);
        let mut b = a;
        while a > 0 && is_w(self.rope.char(a - 1)) {
            a -= 1;
        }
        while b < n && is_w(self.rope.char(b)) {
            b += 1;
        }
        (b > a).then_some((a, b))
    }

    /// The most recently added caret (Alt+J continues from it).
    fn newest(&self) -> Caret {
        Caret { caret: self.caret, anchor: self.anchor, goal: self.goal_col }
    }

    /// Alt+J: selects the word at the caret, then adds the next occurrence of the selection.
    /// Returns false when there is no further occurrence.
    pub fn add_next_occurrence(&mut self) -> bool {
        if !self.has_selection() {
            if self.extra.is_empty() {
                let Some((a, b)) = self.word_range(self.caret) else { return false };
                self.anchor = a;
                self.caret = b;
                self.whole_words = true;
                return true;
            }
            return false;
        }
        let needle: Vec<char> = self.selected_text().chars().collect();
        if needle.is_empty() {
            return false;
        }
        let taken: Vec<(usize, usize)> = self.all_carets().iter().map(|c| c.range()).collect();
        let start = self.newest().range().1;
        let Some((a, b)) = self.next_match(&needle, start, &taken) else { return false };
        let old = self.newest();
        self.extra.push(old);
        self.anchor = a;
        self.caret = b;
        self.goal_col = None;
        self.normalize_carets();
        true
    }

    fn next_match(&self, needle: &[char], from: usize, taken: &[(usize, usize)]) -> Option<(usize, usize)> {
        let n = self.rope.len_chars();
        let m = needle.len();
        if m == 0 || m > n {
            return None;
        }
        let is_w = |c: char| c.is_alphanumeric() || c == '_';
        let matches_at = |p: usize| -> bool {
            if p + m > n {
                return false;
            }
            for (k, &c) in needle.iter().enumerate() {
                if self.rope.char(p + k) != c {
                    return false;
                }
            }
            if self.whole_words {
                if p > 0 && is_w(self.rope.char(p - 1)) {
                    return false;
                }
                if p + m < n && is_w(self.rope.char(p + m)) {
                    return false;
                }
            }
            true
        };
        let first = needle[0];
        // Scan forward from `from`, then wrap around.
        for range in [(from, n), (0, from)] {
            let mut p = range.0;
            let mut chars = self.rope.chars_at(p);
            while p < range.1 {
                let c = chars.next()?;
                if c == first && matches_at(p) && !taken.iter().any(|&(a, b)| a == p && b == p + m) {
                    return Some((p, p + m));
                }
                p += 1;
            }
        }
        None
    }

    /// Shift+Alt+J: removes the most recently added occurrence.
    pub fn unselect_occurrence(&mut self) -> bool {
        let Some(c) = self.extra.pop() else {
            if self.has_selection() {
                self.anchor = self.caret;
                return true;
            }
            return false;
        };
        self.caret = c.caret;
        self.anchor = c.anchor;
        self.goal_col = c.goal;
        true
    }

    /// Ctrl+Alt+Shift+J: selects every occurrence of the selection (or of the word at the caret).
    pub fn select_all_occurrences(&mut self) -> usize {
        if !self.has_selection() {
            let Some((a, b)) = self.word_range(self.caret) else { return 0 };
            self.anchor = a;
            self.caret = b;
            self.whole_words = true;
        }
        let needle: Vec<char> = self.selected_text().chars().collect();
        let primary = self.selection();
        let mut found = Vec::new();
        let mut from = 0;
        let n = self.rope.len_chars();
        while from < n {
            match self.next_match(&needle, from, &[]) {
                Some((a, b)) if a >= from => {
                    found.push((a, b));
                    from = b.max(a + 1);
                }
                _ => break,
            }
            if found.len() > 50_000 {
                break;
            }
        }
        self.extra = found
            .into_iter()
            .filter(|r| *r != primary)
            .map(|(a, b)| Caret { caret: b, anchor: a, goal: None })
            .collect();
        self.normalize_carets();
        self.extra.len() + 1
    }

    /// Alt+drag: one caret per line from (`l0`,`c0`) to (`l1`,`c1`), selecting the columns between.
    /// Columns are visual (tabs count as `tab` cells).
    pub fn column_select(&mut self, l0: usize, c0: usize, l1: usize, c1: usize, tab: usize) {
        let (la, lb) = (l0.min(l1), l0.max(l1));
        let mut carets = Vec::new();
        for line in la..=lb {
            if self.hidden(line) {
                continue;
            }
            let text = self.line_text(line);
            let a = col_for_cells(&text, c0, tab);
            let b = col_for_cells(&text, c1, tab);
            let base = self.rope.line_to_char(line);
            carets.push(Caret { caret: base + b, anchor: base + a, goal: None });
        }
        if carets.is_empty() {
            return;
        }
        // The caret on the line where the drag is now is primary.
        let pi = if l1 >= l0 { carets.len() - 1 } else { 0 };
        let p = carets.remove(pi);
        self.caret = p.caret;
        self.anchor = p.anchor;
        self.goal_col = None;
        self.extra = carets;
    }
}

/// Char column of the visual cell `cells` (clamped to the line end).
pub fn col_for_cells(text: &str, cells: usize, tab: usize) -> usize {
    let mut w = 0;
    for (i, c) in text.chars().enumerate() {
        if w >= cells {
            return i;
        }
        w += if c == '\t' { tab - (w % tab) } else { 1 };
    }
    text.chars().count()
}

/// Visual cells before char column `col`.
pub fn cells_for_col(text: &str, col: usize, tab: usize) -> usize {
    let mut w = 0;
    for c in text.chars().take(col) {
        w += if c == '\t' { tab - (w % tab) } else { 1 };
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(t: &str) -> Document {
        Document::from_text(None, t)
    }

    #[test]
    fn typing_at_several_carets_is_one_undo() {
        let mut d = doc("ab\ncd\nef");
        d.caret = 1;
        d.anchor = 1;
        d.toggle_caret(4);
        d.toggle_caret(7);
        assert_eq!(d.extra.len(), 2);
        d.type_char_all('X');
        assert_eq!(d.rope.to_string(), "aXb\ncXd\neXf");
        d.type_char_all('Y');
        assert_eq!(d.rope.to_string(), "aXYb\ncXYd\neXYf");
        d.for_each_caret(|d, _| d.backspace());
        assert_eq!(d.rope.to_string(), "aXb\ncXd\neXf");
        d.undo();
        assert_eq!(d.rope.to_string(), "aXYb\ncXYd\neXYf");
        d.undo();
        d.undo();
        assert_eq!(d.rope.to_string(), "ab\ncd\nef");
        assert_eq!(d.extra.len(), 2);
        d.redo();
        assert_eq!(d.rope.to_string(), "aXb\ncXd\neXf");
    }

    #[test]
    fn alt_j_selects_word_then_next_occurrences() {
        let mut d = doc("foo bar foo_x foo\nfoo");
        d.caret = 1;
        d.anchor = 1;
        assert!(d.add_next_occurrence());
        assert_eq!(d.selected_text(), "foo");
        assert!(d.add_next_occurrence());
        assert_eq!(d.selection(), (14, 17)); // whole words: foo_x is skipped
        assert!(d.add_next_occurrence());
        assert_eq!(d.selection(), (18, 21));
        assert!(!d.add_next_occurrence());
        assert_eq!(d.extra.len(), 2);
        d.type_char_all('Z');
        assert_eq!(d.rope.to_string(), "Z bar foo_x Z\nZ");
        d.undo();
        assert!(d.unselect_occurrence());
        assert_eq!(d.extra.len(), 1);
    }

    #[test]
    fn select_all_occurrences_and_paste_lines() {
        let mut d = doc("x = 1\nx = 2\ny = x\n");
        d.caret = 0;
        d.anchor = 0;
        assert_eq!(d.select_all_occurrences(), 3);
        d.paste_all("a\nb\nc\n");
        assert_eq!(d.rope.to_string(), "a = 1\nb = 2\ny = c\n");
    }

    #[test]
    fn column_selection_and_typing() {
        let mut d = doc("abcd\nab\nabcdef");
        d.column_select(0, 1, 2, 3, 4);
        assert_eq!(d.extra.len(), 2);
        assert_eq!(d.selections_text(), "bc\nb\nbc");
        d.for_each_caret(|d, _| d.insert("", EditKind::Delete));
        assert_eq!(d.rope.to_string(), "ad\na\nadef");
    }

    #[test]
    fn multi_caret_newline_and_non_ascii() {
        let mut d = doc("é1\né2");
        d.caret = 1;
        d.anchor = 1;
        d.toggle_caret(4);
        d.for_each_caret(|d, _| d.newline());
        assert_eq!(d.rope.to_string(), "é\n1\né\n2");
        d.for_each_caret(|d, _| d.move_horizontal(-1, false));
        d.type_char_all('→');
        assert_eq!(d.rope.to_string(), "é→\n1\né→\n2");
    }

    #[test]
    fn overlapping_carets_merge() {
        let mut d = doc("abc");
        d.caret = 1;
        d.anchor = 1;
        d.toggle_caret(2);
        d.for_each_caret(|d, _| d.move_horizontal(-1, false));
        d.for_each_caret(|d, _| d.move_horizontal(-1, false));
        assert_eq!(d.caret, 0);
        assert!(d.extra.is_empty());
    }

    #[test]
    fn cells_and_cols_with_tabs() {
        assert_eq!(col_for_cells("\tab", 4, 4), 1);
        assert_eq!(col_for_cells("\tab", 5, 4), 2);
        assert_eq!(cells_for_col("\tab", 2, 4), 5);
        assert_eq!(col_for_cells("ab", 9, 4), 2);
    }
}
