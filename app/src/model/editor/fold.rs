//! Code folding: foldable regions (indentation for Python-like files, brackets
//! for C-like ones, or ranges from the language server), collapsed folds and the
//! mapping between document lines and visual rows.

use super::Document;
use ropey::Rope;

/// A foldable region: `start` is the header line that stays visible; lines
/// `start + 1 ..= end` are hidden when it is folded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoldRegion {
    pub start: usize,
    pub end: usize,
    /// Column in the header line where the placeholder begins (an opening bracket),
    /// `None` to put the placeholder after the header text (indentation regions).
    pub open_col: Option<usize>,
}

/// A collapsed region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fold {
    pub start: usize,
    pub end: usize,
    pub open_col: Option<usize>,
}

impl From<FoldRegion> for Fold {
    fn from(r: FoldRegion) -> Self {
        Fold { start: r.start, end: r.end, open_col: r.open_col }
    }
}

/// Languages whose blocks are delimited by indentation.
pub fn indent_based(path: Option<&std::path::Path>) -> bool {
    let ext = path.and_then(|p| p.extension()).map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "py" | "pyi" | "pyw" | "yaml" | "yml" | "coffee" | "nim" | "sass" | "pug" | "haml")
}

/// Regions of a whole document. Linear in the text size; run off the typing path.
pub fn compute_regions(rope: &Rope, indent: bool) -> Vec<FoldRegion> {
    let mut out = if indent { indent_regions(rope) } else { Vec::new() };
    // Brackets are folded in every language (Python dicts/lists, JSON, C-like blocks).
    let mut br = bracket_regions(rope, indent);
    out.append(&mut br);
    out.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
    out.dedup_by_key(|r| r.start);
    out
}

fn indent_of(line: &str) -> Option<usize> {
    let mut n = 0;
    for c in line.chars() {
        match c {
            ' ' => n += 1,
            '\t' => n += 4,
            '\n' | '\r' => return None,
            _ => return Some(n),
        }
    }
    None
}

fn indent_regions(rope: &Rope) -> Vec<FoldRegion> {
    let lines: Vec<Option<usize>> = rope
        .lines()
        .map(|l| {
            let s: String = l.chars().take(400).collect();
            indent_of(&s)
        })
        .collect();
    let mut out = Vec::new();
    // Stack of (line, indent) for open headers.
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut last_non_blank = 0usize;
    for (i, ind) in lines.iter().enumerate() {
        let Some(ind) = *ind else { continue };
        while let Some(&(h, hi)) = stack.last() {
            if ind <= hi {
                stack.pop();
                if last_non_blank > h {
                    out.push(FoldRegion { start: h, end: last_non_blank, open_col: None });
                }
            } else {
                break;
            }
        }
        stack.push((i, ind));
        last_non_blank = i;
    }
    while let Some((h, _)) = stack.pop() {
        if last_non_blank > h {
            out.push(FoldRegion { start: h, end: last_non_blank, open_col: None });
        }
    }
    out
}

/// Bracket pairs spanning lines, skipping strings and `//`, `#` (when `hash_comments`) and `/* */` comments.
fn bracket_regions(rope: &Rope, hash_comments: bool) -> Vec<FoldRegion> {
    let mut out = Vec::new();
    let mut stack: Vec<(char, usize, usize)> = Vec::new();
    let mut in_str: Option<char> = None;
    let mut triple = false;
    let mut block_comment = false;
    for (li, line) in rope.lines().enumerate() {
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            let next = chars.get(i + 1).copied();
            if block_comment {
                if c == '*' && next == Some('/') {
                    block_comment = false;
                    i += 1;
                }
                i += 1;
                continue;
            }
            if let Some(q) = in_str {
                if c == '\\' {
                    i += 2;
                    continue;
                }
                if c == q {
                    if triple {
                        if chars.get(i + 1) == Some(&q) && chars.get(i + 2) == Some(&q) {
                            in_str = None;
                            i += 3;
                            continue;
                        }
                    } else {
                        in_str = None;
                    }
                }
                if c == '\n' && !triple && q != '`' {
                    in_str = None;
                }
                i += 1;
                continue;
            }
            match c {
                '"' | '\'' | '`' => {
                    if chars.get(i + 1) == Some(&c) && chars.get(i + 2) == Some(&c) {
                        triple = true;
                        i += 3;
                    } else {
                        triple = false;
                        i += 1;
                    }
                    in_str = Some(c);
                    continue;
                }
                '/' if next == Some('/') => break,
                '/' if next == Some('*') => {
                    block_comment = true;
                    i += 2;
                    continue;
                }
                '#' if hash_comments => break,
                '{' | '[' | '(' => stack.push((c, li, i)),
                '}' | ']' | ')' => {
                    let open = match c {
                        '}' => '{',
                        ']' => '[',
                        _ => '(',
                    };
                    if let Some(k) = stack.iter().rposition(|(o, _, _)| *o == open) {
                        let (_, ol, oc) = stack[k];
                        stack.truncate(k);
                        if li > ol {
                            out.push(FoldRegion { start: ol, end: li, open_col: Some(oc) });
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
    // Keep the outermost region per header line (e.g. `foo({` folds at `(`).
    out.sort_by_key(|r| (r.start, r.open_col));
    out.dedup_by_key(|r| r.start);
    out
}

/// Keeps collapsed folds attached to their lines after an edit at (`first_line`, `col`)
/// that spanned to `last_line` and changed the line count by `lines_delta` and the char count by `chars_delta`.
pub fn shift(
    folds: &mut Vec<Fold>,
    first_line: usize,
    last_line: usize,
    col: usize,
    lines_delta: isize,
    chars_delta: isize,
) {
    folds.retain_mut(|f| {
        if f.end < first_line {
            return true;
        }
        if f.start > last_line {
            f.start = (f.start as isize + lines_delta) as usize;
            f.end = (f.end as isize + lines_delta) as usize;
            return true;
        }
        // Typing on the header before the placeholder keeps the fold.
        if first_line == f.start && last_line == f.start && lines_delta == 0 {
            match f.open_col {
                Some(oc) if col <= oc => {
                    f.open_col = Some((oc as isize + chars_delta).max(0) as usize);
                    return true;
                }
                None => return true,
                _ => {}
            }
        }
        false
    });
}

impl Document {
    /// Whether `line` is inside a collapsed fold (not counting the header lines).
    pub fn hidden(&self, line: usize) -> bool {
        self.folds.iter().any(|f| line > f.start && line <= f.end)
    }

    /// The outermost collapsed fold whose header is `line` (if the line is visible).
    pub fn fold_at(&self, line: usize) -> Option<Fold> {
        self.folds.iter().filter(|f| f.start == line).max_by_key(|f| f.end).copied()
    }

    /// The last line covered by the fold starting at `line` (the line itself when not folded).
    pub fn fold_end(&self, line: usize) -> usize {
        self.fold_at(line).map(|f| f.end).unwrap_or(line)
    }

    /// The next visible line after `line`.
    pub fn next_visible(&self, line: usize) -> usize {
        let mut l = self.fold_end(line) + 1;
        while l < self.rope.len_lines() && self.hidden(l) {
            l += 1;
        }
        l
    }

    fn prev_visible(&self, line: usize) -> Option<usize> {
        let mut l = line.checked_sub(1)?;
        while l > 0 && self.hidden(l) {
            l -= 1;
        }
        Some(l)
    }

    /// Moves `delta` visible lines from `line` (may return < 0 or >= line count).
    pub fn step_visible(&self, line: usize, delta: isize) -> isize {
        let mut l = line;
        if delta > 0 {
            for _ in 0..delta {
                let n = self.next_visible(l);
                if n >= self.rope.len_lines() {
                    return self.rope.len_lines() as isize;
                }
                l = n;
            }
        } else {
            for _ in 0..(-delta) {
                match self.prev_visible(l) {
                    Some(p) => l = p,
                    None => return -1,
                }
            }
        }
        l as isize
    }

    /// Number of hidden lines before `line`.
    fn hidden_before(&self, line: usize) -> usize {
        let mut n = 0;
        let mut covered_to = 0usize; // first line not yet counted
        for f in &self.folds {
            let a = (f.start + 1).max(covered_to);
            let b = (f.end + 1).min(line);
            if b > a {
                n += b - a;
            }
            covered_to = covered_to.max(f.end + 1);
        }
        n
    }

    /// Visual row of a (visible) line, below its Code Vision row.
    pub fn line_to_row(&self, line: usize) -> usize {
        let above = if self.folds.is_empty() {
            self.lens_rows.partition_point(|&l| l <= line)
        } else {
            self.lens_rows.iter().take_while(|&&l| l <= line).filter(|&&l| !self.hidden(l)).count()
        };
        self.fold_row(line) + above
    }

    /// Whether a Code Vision row stands above `line`.
    pub fn lens_above(&self, line: usize) -> bool {
        self.lens_rows.binary_search(&line).is_ok()
    }

    fn fold_row(&self, line: usize) -> usize {
        if self.folds.is_empty() { line } else { line - self.hidden_before(line) }
    }

    /// Document line shown at visual row `row`; for a Code Vision row, the line below it.
    pub fn row_to_line(&self, row: usize) -> usize {
        self.row_at(row).0
    }

    /// The line of a visual row and whether the row is its Code Vision row.
    pub fn row_at(&self, row: usize) -> (usize, bool) {
        let mut above = 0;
        if self.folds.is_empty() {
            // Row of the i-th Code Vision row: its line plus those before it.
            let (mut a, mut b) = (0, self.lens_rows.len());
            while a < b {
                let m = (a + b) / 2;
                if self.lens_rows[m] + m < row { a = m + 1 } else { b = m }
            }
            above = a;
            if self.lens_rows.get(a).is_some_and(|l| l + a == row) {
                return (self.lens_rows[a], true);
            }
        } else {
            for &l in self.lens_rows.iter().filter(|&&l| !self.hidden(l)) {
                let r = self.fold_row(l) + above;
                if r == row {
                    return (l, true);
                }
                if r > row {
                    break;
                }
                above += 1;
            }
        }
        (self.fold_line(row - above), false)
    }

    fn fold_line(&self, row: usize) -> usize {
        if self.folds.is_empty() {
            return row.min(self.rope.len_lines().saturating_sub(1));
        }
        // Sorted folds. A nested range contributes only its uncovered tail.
        let mut line = row;
        let mut end = 0;
        for f in &self.folds {
            if f.start >= line {
                break;
            }
            line = line.saturating_add(f.end.saturating_sub(f.start.max(end)));
            end = end.max(f.end);
        }
        line.min(self.rope.len_lines().saturating_sub(1))
    }

    pub fn row_count(&self) -> usize {
        let n = self.rope.len_lines();
        let lenses = if self.folds.is_empty() { self.lens_rows.len() } else { self.lens_rows.iter().filter(|&&l| !self.hidden(l)).count() };
        lenses + if self.folds.is_empty() { n } else { n - self.hidden_before(n) }
    }

    /// Region (computed or collapsed) whose header is `line`.
    pub fn region_at(&self, line: usize) -> Option<FoldRegion> {
        if let Some(f) = self.fold_at(line) {
            return Some(FoldRegion { start: f.start, end: f.end, open_col: f.open_col });
        }
        let i = self.regions.partition_point(|r| r.start < line);
        self.regions.get(i).filter(|r| r.start == line).copied()
    }

    /// The innermost region containing `line` (header included).
    pub fn region_around(&self, line: usize) -> Option<FoldRegion> {
        self.regions.iter().filter(|r| r.start <= line && line <= r.end).min_by_key(|r| r.end - r.start).copied()
    }

    pub fn toggle_fold(&mut self, line: usize) {
        if let Some(i) = self.folds.iter().position(|f| f.start == line) {
            self.folds.remove(i);
        } else if let Some(r) = self.region_at(line) {
            self.fold(r);
        }
    }

    pub fn fold(&mut self, r: FoldRegion) {
        if self.folds.iter().any(|f| f.start == r.start) {
            return;
        }
        let at = self.folds.partition_point(|f| f.start < r.start);
        self.folds.insert(at, r.into());
        // Carets inside the fold move to the header line.
        let line_end = self.rope.line_to_char(r.start) + self.line_len(r.start);
        let inside = |p: usize, d: &Document| {
            let l = d.rope.char_to_line(p);
            l > r.start && l <= r.end
        };
        if inside(self.caret, self) || inside(self.anchor, self) {
            self.caret = line_end;
            self.anchor = line_end;
        }
        let mut extra = std::mem::take(&mut self.extra);
        extra.retain(|c| !inside(c.caret, self));
        self.extra = extra;
    }

    /// Ctrl+-: folds the innermost unfolded region around the caret.
    pub fn collapse_at_caret(&mut self) {
        let line = self.rope.char_to_line(self.caret);
        let mut cands: Vec<FoldRegion> = self
            .regions
            .iter()
            .filter(|r| r.start <= line && line <= r.end && !self.folds.iter().any(|f| f.start == r.start))
            .copied()
            .collect();
        cands.sort_by_key(|r| r.end - r.start);
        if let Some(r) = cands.first().copied() {
            self.fold(r);
        }
    }

    /// Ctrl+=: unfolds the fold at the caret line (or the one containing it).
    pub fn expand_at_caret(&mut self) {
        let line = self.rope.char_to_line(self.caret);
        if let Some(i) = self.folds.iter().position(|f| f.start == line) {
            self.folds.remove(i);
        } else if let Some(i) = self.folds.iter().rposition(|f| f.start <= line && line <= f.end) {
            self.folds.remove(i);
        }
    }

    /// Ctrl+Shift+-: folds every region except the outermost top-level ones' headers stay visible.
    pub fn collapse_all(&mut self) {
        let regions = self.regions.clone();
        for r in regions {
            if !self.folds.iter().any(|f| f.start == r.start) {
                self.folds.push(r.into());
            }
        }
        self.folds.sort_by_key(|f| f.start);
        let line = self.rope.char_to_line(self.caret);
        if self.hidden(line) {
            // Move the caret to the visible header that hides it.
            let mut l = line;
            while l > 0 && self.hidden(l) {
                l -= 1;
            }
            let p = self.rope.line_to_char(l) + self.line_len(l);
            self.caret = p;
            self.anchor = p;
        }
        self.extra.clear();
    }

    pub fn expand_all(&mut self) {
        self.folds.clear();
    }

    /// The innermost region whose last line is `line`.
    pub fn region_ending(&self, line: usize) -> Option<FoldRegion> {
        self.regions.iter().filter(|r| r.end == line && r.start < line).next_back().copied()
    }
    pub fn region_ends(&self, line: usize) -> bool { self.region_ending(line).is_some() }

    /// The comment at the top of the file, and its block of imports.
    pub fn top_regions(&self) -> (Option<FoldRegion>, Option<FoldRegion>) {
        let ext = self.path.as_deref().and_then(|p| p.extension()).map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let n = self.rope.len_lines();
        let line = |i: usize| self.line_text(i);
        let mut at = 0;
        while at < n && (line(at).trim().is_empty() || line(at).starts_with("#!") || line(at).starts_with("<?")) { at += 1; }
        if at >= n { return (None, None); }
        let first = line(at);
        let mut after = at;
        if let Some((_, end)) = [("/*", "*/"), ("<!--", "-->")].into_iter().find(|b| first.starts_with(b.0)) {
            while after < n && !line(after).contains(end) { after += 1; }
            after = (after + 1).min(n);
        } else {
            let mark = match ext.as_str() {
                "py" | "pyi" | "sh" | "yml" | "yaml" | "toml" | "rb" => "#",
                "sql" | "lua" => "--",
                "md" | "txt" | "" => return (None, None),
                _ => "//",
            };
            while after < n && line(after).starts_with(mark) { after += 1; }
        }
        let header = (after > at + 1).then_some(FoldRegion { start: at, end: after - 1, open_col: None });
        let starts = |s: &str| match ext.as_str() {
            "py" | "pyi" => s.starts_with("import ") || s.starts_with("from ") && s.contains(" import"),
            "rs" => s.starts_with("use ") || s.starts_with("pub use "),
            "js" | "jsx" | "ts" | "tsx" | "mjs" | "java" | "kt" | "go" | "scala" | "dart" | "swift" => s.starts_with("import ") || s.starts_with("import{"),
            "cs" => s.starts_with("using "),
            "c" | "h" | "cpp" | "hpp" | "cc" => s.starts_with("#include"),
            "php" => s.starts_with("use "),
            _ => false,
        };
        let Some(start) = (after..n.min(after + 400)).find(|&i| starts(&line(i))) else { return (header, None) };
        let (mut end, mut i) = (start, start);
        while i < n {
            let s = line(i);
            if starts(&s) {
                // An import over several lines goes to its closing bracket.
                if s.matches(['(', '{']).count() > s.matches([')', '}']).count() {
                    while i + 1 < n && !line(i).trim_start().starts_with([')', '}']) { i += 1; }
                }
                end = i;
            } else if !s.trim().is_empty() {
                break;
            }
            i += 1;
        }
        (header, (end > start).then_some(FoldRegion { start, end, open_col: None }))
    }

    /// Unfolds whatever hides `pos` (the caret moved into a fold by search, Go to Line…).
    pub fn reveal(&mut self, pos: usize) {
        let line = self.rope.char_to_line(pos.min(self.rope.len_chars()));
        self.folds.retain(|f| !(line > f.start && line <= f.end));
    }

    /// Recomputes the foldable regions when the text changed.
    pub fn refresh_regions(&mut self) {
        if self.regions_version != self.version {
            self.regions = compute_regions(&self.rope, indent_based(self.path.as_deref()));
            let (header, imports) = self.top_regions();
            for r in header.into_iter().chain(imports) {
                let at = self.regions.partition_point(|x| x.start < r.start);
                if self.regions.get(at).is_none_or(|x| x.start != r.start) { self.regions.insert(at, r); } else { self.regions[at] = r; }
            }
            self.regions_version = self.version;
        }
    }

    /// Replaces computed regions with ranges from the language server (`foldingRange`).
    pub fn set_regions(&mut self, mut r: Vec<FoldRegion>, version: u64) {
        if version != self.version {
            return;
        }
        r.retain(|r| r.end > r.start && r.end < self.rope.len_lines());
        r.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
        r.dedup_by_key(|r| r.start);
        self.regions = r;
        self.regions_version = version;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_indent_regions() {
        let text = "class A:\n    def f(self):\n        x = 1\n\n        return x\n\n    def g(self):\n        pass\nprint(1)\n";
        let r = compute_regions(&Rope::from_str(text), true);
        assert!(r.contains(&FoldRegion { start: 0, end: 7, open_col: None }), "{r:?}");
        assert!(r.contains(&FoldRegion { start: 1, end: 4, open_col: None }), "{r:?}");
        assert!(r.contains(&FoldRegion { start: 6, end: 7, open_col: None }), "{r:?}");
    }

    #[test]
    fn bracket_regions_skip_strings_and_comments() {
        let text = "fn main() {\n    let s = \"{\";\n    // {\n    if x {\n        y();\n    }\n}\n";
        let r = compute_regions(&Rope::from_str(text), false);
        assert_eq!(
            r,
            vec![
                FoldRegion { start: 0, end: 6, open_col: Some(10) },
                FoldRegion { start: 3, end: 5, open_col: Some(9) }
            ]
        );
    }

    #[test]
    fn python_dict_brackets_and_triple_quotes() {
        let text = "d = {\n    'a': 1,\n}\ns = \"\"\"\n{\n\"\"\"\n";
        let r = compute_regions(&Rope::from_str(text), true);
        assert_eq!(r, vec![FoldRegion { start: 0, end: 2, open_col: Some(4) }]);
    }

    #[test]
    fn code_vision_rows_take_part_in_the_mapping() {
        let mut d = Document::from_text(None, "a {\n b\n}\nc {\n d\n}\ne\n");
        d.lens_rows = vec![0, 3, 6];
        d.refresh_regions();
        let check = |d: &Document| {
            let mut rows = 0;
            for l in (0..d.line_count()).filter(|&l| !d.hidden(l)) {
                let r = d.line_to_row(l);
                assert_eq!(d.row_at(r), (l, false));
                if d.lens_above(l) {
                    assert_eq!(d.row_at(r - 1), (l, true));
                    rows += 1;
                }
                rows += 1;
            }
            assert_eq!(d.row_count(), rows);
        };
        check(&d);
        assert_eq!(d.line_to_row(3), 5);
        d.toggle_fold(0);
        check(&d);
        d.expand_all();
        // A new line in front of a declaration moves its row along.
        let p = d.pos(3, 0);
        (d.caret, d.anchor) = (p, p);
        d.insert("\n", super::super::EditKind::Other);
        assert_eq!(d.lens_rows, [0, 4, 7]);
        check(&d);
    }

    #[test]
    fn rows_skip_folded_lines() {
        let mut d = Document::from_text(None, "a {\n b\n c\n}\nz\n");
        d.refresh_regions();
        d.toggle_fold(0);
        assert!(d.hidden(1) && d.hidden(3) && !d.hidden(4));
        assert_eq!(d.row_count(), 3);
        assert_eq!(d.row_to_line(1), 4);
        assert_eq!(d.line_to_row(4), 1);
        // Caret down from the header skips the fold.
        d.caret = 0;
        d.anchor = 0;
        d.move_vertical(1, false);
        assert_eq!(d.line_col(d.caret).0, 4);
    }

    #[test]
    fn folds_follow_edits() {
        let mut d = Document::from_text(None, "x\na {\n b\n}\n");
        d.refresh_regions();
        d.toggle_fold(1);
        // Insert a line above: the fold moves down.
        d.caret = 0;
        d.anchor = 0;
        d.insert("new\n", super::super::EditKind::Other);
        assert_eq!(d.folds, vec![Fold { start: 2, end: 4, open_col: Some(2) }]);
        // Typing on the header before the bracket keeps it.
        d.caret = d.pos(2, 0);
        d.anchor = d.caret;
        d.type_char('b');
        assert_eq!(d.folds, vec![Fold { start: 2, end: 4, open_col: Some(3) }]);
        // Editing a hidden line unfolds it.
        let p = d.pos(3, 1);
        d.caret = p;
        d.anchor = p;
        d.type_char('q');
        assert!(d.folds.is_empty());
        d.undo();
        assert_eq!(d.line_text(3), " b");
    }

    #[test]
    fn nested_folds_count_once() {
        let mut d = Document::from_text(None, "a {\n b {\n  c\n }\n}\nz");
        d.refresh_regions();
        d.toggle_fold(1);
        d.toggle_fold(0);
        assert_eq!(d.row_count(), 2);
        assert_eq!(d.row_to_line(1), 5);
        d.expand_all();
        assert_eq!(d.row_count(), 6);
    }

    #[test]
    fn collapse_and_expand_at_caret() {
        let mut d = Document::from_text(None, "def f():\n    if x:\n        y\n    z\n");
        d.path = Some("a.py".into());
        d.refresh_regions();
        d.caret = d.pos(2, 4);
        d.anchor = d.caret;
        d.collapse_at_caret();
        assert_eq!(d.folds.len(), 1);
        assert_eq!(d.folds[0].start, 1);
        assert_eq!(d.line_col(d.caret).0, 1);
        d.expand_at_caret();
        assert!(d.folds.is_empty());
        d.collapse_all();
        assert_eq!(d.row_count(), 2);
    }
}
