//! Platform-independent editor document: a rope buffer, a primary caret with a
//! selection anchor plus optional secondary carets, grouped undo/redo, folded
//! regions and the editing commands of IDEA's default keymap. Positions are
//! char indices into the rope.

pub mod carets;
pub mod paste;
pub mod tags;
pub mod words;

pub mod fold;

pub mod search;
pub mod smart;


use ropey::Rope;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub use fold::{Fold, FoldRegion};

/// A secondary caret (multiple carets): position, selection anchor and the column it keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Caret {
    pub caret: usize,
    pub anchor: usize,
    pub goal: Option<usize>,
}

impl Caret {
    pub fn at(p: usize) -> Self {
        Self { caret: p, anchor: p, goal: None }
    }
    pub fn range(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }
}

#[derive(Clone, Debug)]
struct Edit {
    at: usize,
    removed: String,
    inserted: String,
    caret_before: (usize, usize),
    caret_after: (usize, usize),
    /// Edits sharing a group are undone together (multi-caret edits, Replace All…).
    group: u64,
    extra_before: Vec<Caret>,
    extra_after: Vec<Caret>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditKind {
    Typing,
    Delete,
    Other,
}

pub struct Document {
    pub path: Option<PathBuf>,
    pub rope: Rope,
    /// Caret and selection anchor (equal when nothing is selected).
    pub caret: usize,
    pub anchor: usize,
    /// Column the caret wants to keep while moving vertically.
    pub goal_col: Option<usize>,
    pub scroll_line: f32,
    pub scroll_x: f32,
    // Tab size and a histogram of line widths. Only edited lines need rescanning.
    widths: (usize, std::collections::BTreeMap<usize, usize>),
    /// Bumped on every text change; the highlighter keys its cache on it.
    pub version: u64,
    saved_version: u64,
    bom: bool,
    pub disk_stamp: Option<(std::time::SystemTime,u64)>,
    changed_lines: Vec<bool>,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    last_kind: EditKind,
    last_time: Option<Instant>,
    pub crlf: bool,
    /// Classic Mac OS line separators (`\r`); `crlf` is then false.
    pub cr: bool,
    pub indent: String,
    /// Secondary carets (Alt+Shift+click, Alt+J, column selection); the primary one is `caret`/`anchor`.
    pub whole_words: bool,
    pub extra: Vec<Caret>,
    /// Collapsed regions, sorted by start line (may nest).
    pub folds: Vec<Fold>,
    /// Lines with a Code Vision row above them, sorted.
    pub lens_rows: Vec<usize>,
    /// Foldable regions last computed for `regions_version` (gutter markers).
    pub regions: Vec<FoldRegion>,
    pub regions_version: u64,
    group_seq: u64,
    open_group: Option<u64>,
    /// The file is shown by a viewer (image, hex): the text stays empty, is never edited or written.
    pub locked: bool,
}

impl Document {
    #[cfg(test)]
    pub fn empty() -> Self {
        Self::from_text(None, "")
    }

    pub fn open(path: &Path) -> std::io::Result<Self> {
        let stamp = Self::stamp(path);
        let bytes = std::fs::read(path)?;
        let text = match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        };
        let bom = text.starts_with('\u{feff}');
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned();
        let mut d = Self::from_text(Some(path.to_path_buf()), &text);
        d.bom = bom;
        d.disk_stamp = stamp;
        Ok(d)
    }

    pub fn from_text(path: Option<PathBuf>, text: &str) -> Self {
        let crlf = text.contains("\r\n");
        let cr = !crlf && text.contains('\r');
        let normalized = if crlf { text.replace("\r\n", "\n") } else if cr { text.replace('\r', "\n") } else { text.to_owned() };
        let indent = if crate::state::options().editor.code_style.detect_indents { detect_indent(&normalized) } else { crate::state::default_indent() };
        Self {
            path,
            rope: Rope::from_str(&normalized),
            caret: 0,
            anchor: 0,
            goal_col: None,
            scroll_line: 0.0,
            scroll_x: 0.0,
            widths: Default::default(),
            version: 1,
            saved_version: 1,
            bom: false, disk_stamp: None, changed_lines: Default::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            last_kind: EditKind::Other,
            last_time: None,
            crlf,
            cr,
            indent,
            whole_words:false, extra: Vec::new(),
            folds: Vec::new(),
            lens_rows: Vec::new(),
            regions: Vec::new(),
            regions_version: 0,
            group_seq: 0,
            open_group: None,
            locked: false,
        }
    }

    /// Stands for a file that is not text (see [`Self::locked`]).
    pub fn locked(path: &Path) -> std::io::Result<Self> {
        std::fs::metadata(path)?;
        let mut d = Self::from_text(Some(path.to_path_buf()), "");
        d.disk_stamp = Self::stamp(path);
        d.locked = true;
        Ok(d)
    }

    pub fn title(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "untitled".into())
    }

    /// Nothing to save any more (its file was deleted).
    pub fn mark_saved(&mut self) {
        self.saved_version = self.version;
    }

    pub fn dirty(&self) -> bool {
        self.version != self.saved_version
    }

    pub fn stamp(path:&Path) -> Option<(std::time::SystemTime,u64)> {
        let m = std::fs::metadata(path).ok()?;
        Some((m.modified().ok()?,m.len()))
    }

    pub fn sync_disk(&mut self, mut fresh: Self) -> bool {
        if self.dirty() || self.path != fresh.path { return false; }
        self.disk_stamp = fresh.disk_stamp;
        self.bom = fresh.bom;
        self.crlf = fresh.crlf;
        self.cr = fresh.cr;
        if self.rope == fresh.rope { return false; }
        fresh.caret = self.caret.min(fresh.rope.len_chars());
        fresh.anchor = self.anchor.min(fresh.rope.len_chars());
        fresh.scroll_line = self.scroll_line.min((fresh.line_count()-1) as f32);
        fresh.version = self.version + 1;
        fresh.saved_version = fresh.version;
        *self = fresh;
        true
    }

    fn clean_on_save(&mut self) {
        let opt = crate::state::options();
        let g = &opt.editor.general;
        let mut edits = Vec::new();
        let n = self.rope.len_chars();
        let mut end = n;
        if g.remove_trailing_blank_lines {
            let mut i = n;
            while i > 0 && matches!(self.rope.char(i-1), ' ' | '\t' | '\n') {
                i -= 1;
                if self.rope.char(i) == '\n' { end = i+1; }
            }
            if i == 0 { end = 0; }
        }
        if opt.files.trim_trailing_whitespace {
            let caret = self.rope.char_to_line(self.caret);
            let trim = |line| {
                if g.keep_trailing_on_caret_line && (line == caret || self.extra.iter().any(|c| self.rope.char_to_line(c.caret)==line)) {return;}
                let start = self.rope.line_to_char(line);
                if start >= end {return;}
                let last = start+self.line_len(line);
                let mut first = last;
                for c in self.rope.slice(start..last).chars_at(last-start).reversed() {
                    if !matches!(c,' '|'\t') {break;}
                    first -= 1;
                }
                if first < last { edits.push((first,last,String::new())); }
            };
            if g.strip_trailing_scope == "all" { (0..self.line_count()).for_each(trim); }
            else { self.changed_lines.iter().enumerate().filter_map(|(i,v)|v.then_some(i)).for_each(trim); }
        }
        if end < n { edits.push((end,n,String::new())); }
        else if opt.files.ensure_final_newline && n>0 && self.rope.char(n-1)!='\n' {
            edits.push((n,n,"\n".into()));
        }
        let before = (self.caret,self.anchor);
        self.replace_ranges(&edits);
        if edits.last().is_some_and(|e| e.2=="\n") {
            if before.0==n { self.caret=self.rope.len_chars()-1; }
            if before.1==n { self.anchor=self.rope.len_chars()-1; }
        }
    }

    pub fn reorder_lines(&mut self,reverse:bool) {
        let (start,end)=if self.has_selection(){self.selected_lines()}else{(0,self.line_count()-1)};
        let mut lines:Vec<_>=(start..=end).map(|i|self.line_text(i)).collect();
        if end+1==self.line_count() && lines.last().is_some_and(String::is_empty){lines.pop();}
        if lines.len()<2{return}
        let last=start+lines.len()-1;
        if reverse{lines.reverse()}else{lines.sort()}
        self.replace_ranges(&[(self.pos(start,0),self.pos(last,self.line_len(last)),lines.join("\n"))]);
    }
    pub fn write_copy(&self,path:&Path)->std::io::Result<()> {
        if self.locked { return match &self.path { Some(p) if p != path => std::fs::copy(p, path).map(|_| ()), _ => Ok(()) }; }
        let mut text=self.rope.to_string();
        if self.bom{text.insert(0,'\u{feff}');}
        if self.crlf{text=text.replace('\n',"\r\n");}else if self.cr{text=text.replace('\n',"\r");}
        std::fs::write(path,text)
    }
    pub fn save(&mut self) -> std::io::Result<()> {
        if self.locked { return Ok(()); }
        let Some(path) = self.path.clone() else { return Ok(()) };
        self.clean_on_save();
        self.write_copy(&path)?;
        self.disk_stamp = Self::stamp(&path);
        self.changed_lines.clear();
        self.saved_version = self.version;
        Ok(())
    }

    // ---------------------------------------------------------------- queries

    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    /// Text of `line` without its line break.
    pub fn line_text(&self, line: usize) -> String {
        if line >= self.rope.len_lines() {
            return String::new();
        }
        let mut s: String = self.rope.line(line).chars().collect();
        while s.ends_with('\n') || s.ends_with('\r') {
            s.pop();
        }
        s
    }

    pub fn line_len(&self, line: usize) -> usize {
        let l = self.rope.line(line);
        let mut n = l.len_chars();
        if n > 0 && l.char(n - 1) == '\n' {
            n -= 1;
        }
        n
    }

    pub fn line_col(&self, pos: usize) -> (usize, usize) {
        let pos = pos.min(self.rope.len_chars());
        let line = self.rope.char_to_line(pos);
        (line, pos - self.rope.line_to_char(line))
    }

    pub fn pos(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.rope.len_lines().saturating_sub(1));
        self.rope.line_to_char(line) + col.min(self.line_len(line))
    }

    pub fn selection(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    pub fn selected_text(&self) -> String {
        let (a, b) = self.selection();
        self.rope.slice(a..b).to_string()
    }

    // ---------------------------------------------------------------- editing

    /// Replaces `remove_len` chars at `at` with `insert` in the rope, keeping folds and
    /// secondary carets in place. Returns the removed text.
    fn raw_replace(&mut self, at: usize, remove_len: usize, insert: &str) -> String {
        let removed = self.rope.slice(at..at + remove_len).to_string();
        let first_line = self.rope.char_to_line(at);
        let last_line = self.rope.char_to_line(at + remove_len);
        let added = insert.matches('\n').count();
        if self.changed_lines.len() <= last_line { self.changed_lines.resize(last_line+1,false); }
        if added == 0 && first_line==last_line {
            self.changed_lines[first_line]=true;
        } else {
            self.changed_lines.splice(first_line..=last_line,std::iter::repeat_n(true,added+1));
        }
        let tab = self.widths.0;
        if tab != 0 {
            for line in first_line..=last_line {
                let width = Self::line_cells(self.rope.line(line), tab);
                if let Some(n) = self.widths.1.get_mut(&width) {
                    *n -= 1;
                    if *n == 0 { self.widths.1.remove(&width); }
                }
            }
        }
        self.rope.remove(at..at + remove_len);
        self.rope.insert(at, insert);
        if tab != 0 {
            for line in first_line..=first_line+added {
                let width = Self::line_cells(self.rope.line(line), tab);
                *self.widths.1.entry(width).or_default() += 1;
            }
        }
        let ins = insert.chars().count();
        if !self.lens_rows.is_empty() && insert.contains('\n') | removed.contains('\n') {
            let start = at == self.rope.line_to_char(first_line);
            let delta = insert.matches('\n').count() as isize - removed.matches('\n').count() as isize;
            self.lens_rows.retain_mut(|l| {
                if *l > last_line || start && *l == last_line {
                    *l = l.saturating_add_signed(delta);
                } else if *l > first_line {
                    return false;
                }
                true
            });
        }
        if !self.folds.is_empty() {
            let col = at - self.rope.line_to_char(first_line);
            let lines_delta = insert.matches('\n').count() as isize - removed.matches('\n').count() as isize;
            fold::shift(&mut self.folds, first_line, last_line, col, lines_delta, ins as isize - remove_len as isize);
        }
        if !self.extra.is_empty() {
            let end = at + remove_len;
            let mv = |p: usize| if p >= end { p + ins - remove_len } else if p > at { at + ins } else { p };
            for c in &mut self.extra {
                c.caret = mv(c.caret);
                c.anchor = mv(c.anchor);
            }
        }
        self.version += 1;
        removed
    }

    fn apply(&mut self, at: usize, remove_len: usize, insert: &str, kind: EditKind) {
        if self.locked { return; }
        let caret_before = (self.caret, self.anchor);
        let removed = self.raw_replace(at, remove_len, insert);
        let end = at + insert.chars().count();
        self.caret = end;
        self.anchor = end;
        self.goal_col = None;
        self.redo.clear();
        let now = Instant::now();
        let merge = self.open_group.is_none()
            && kind != EditKind::Other
            && kind == self.last_kind
            && self.last_time.is_some_and(|t| now.duration_since(t).as_millis() < 1000)
            && !insert.contains('\n');
        if merge && let Some(prev) = self.undo.last_mut() {
            let prev_end = prev.at + prev.inserted.chars().count();
            if kind == EditKind::Typing && remove_len == 0 && prev.removed.is_empty() && prev_end == at {
                prev.inserted.push_str(insert);
                prev.caret_after = (self.caret, self.anchor);
                self.last_time = Some(now);
                return;
            }
            if kind == EditKind::Delete && insert.is_empty() && prev.inserted.is_empty() && at + remove_len == prev.at {
                prev.removed.insert_str(0, &removed);
                prev.at = at;
                prev.caret_after = (self.caret, self.anchor);
                self.last_time = Some(now);
                return;
            }
        }
        let group = match self.open_group {
            Some(g) => g,
            None => {
                self.group_seq += 1;
                self.group_seq
            }
        };
        self.undo.push(Edit { at, removed, inserted: insert.to_owned(), caret_before, caret_after: (self.caret, self.anchor), group, extra_before: Vec::new(), extra_after: Vec::new() });
        self.last_kind = kind;
        self.last_time = Some(now);
    }

    /// Starts an undo group: every edit until [`Self::end_group`] is undone in one step.
    pub fn begin_group(&mut self) -> usize {
        self.group_seq += 1;
        self.open_group = Some(self.group_seq);
        self.last_kind = EditKind::Other;
        self.undo.len()
    }

    /// Closes the group opened by [`Self::begin_group`] (`mark` is its return value),
    /// recording the carets before and after for undo/redo.
    pub fn end_group(&mut self, mark: usize, before: (usize, usize), extra_before: Vec<Caret>) {
        self.open_group = None;
        if self.undo.len() > mark {
            let after = (self.caret, self.anchor);
            let extra_after = self.extra.clone();
            let first = &mut self.undo[mark];
            first.caret_before = before;
            first.extra_before = extra_before;
            let last = self.undo.last_mut().unwrap();
            last.caret_after = after;
            last.extra_after = extra_after;
        }
    }

    /// Replaces several char ranges (sorted, non-overlapping) as one undo step.
    pub fn replace_ranges(&mut self, edits: &[(usize, usize, String)]) {
        if edits.is_empty() {
            return;
        }
        let before = (self.caret, self.anchor);
        let extra_before = self.extra.clone();
        let mark = self.begin_group();
        let (c, a) = (self.caret, self.anchor);
        let mut shift: isize = 0;
        let mv = |p: usize, edits: &[(usize, usize, String)]| -> usize {
            let mut d: isize = 0;
            for (s, e, t) in edits {
                if *e <= p {
                    d += t.chars().count() as isize - (*e - *s) as isize;
                } else if *s < p {
                    return (*s as isize + d) as usize;
                }
            }
            (p as isize + d) as usize
        };
        let (nc, na) = (mv(c, edits), mv(a, edits));
        for (s, e, t) in edits {
            let s2 = (*s as isize + shift) as usize;
            let e2 = (*e as isize + shift) as usize;
            self.apply(s2, e2 - s2, t, EditKind::Other);
            shift += t.chars().count() as isize - (*e - *s) as isize;
        }
        let n = self.rope.len_chars();
        self.caret = nc.min(n);
        self.anchor = na.min(n);
        self.end_group(mark, before, extra_before);
    }

    /// Replaces the selection (or inserts at the caret) with `text`.
    pub fn insert(&mut self, text: &str, kind: EditKind) {
        let (a, b) = self.selection();
        self.apply(a, b - a, text, kind);
    }

    pub fn type_char(&mut self, ch: char) {
        let keys = &crate::state::options().editor.smart_keys;
        let enabled = match ch {
            '"'|'\'' => keys.pair_quotes,
            '('|')'|'['|']'|'{'|'}' => keys.pair_brackets,
            _ => true,
        };
        if !enabled || (self.has_selection() && !keys.surround_selection) {
            self.insert(&ch.to_string(), EditKind::Typing);
            return;
        }
        let pairs = [('(', ')'), ('[', ']'), ('{', '}'), ('"', '"'), ('\'', '\'')];
        // Typing a closing char right before the same auto-inserted char steps over it.
        if !self.has_selection() && matches!(ch, ')' | ']' | '}' | '"' | '\'') {
            if self.caret < self.rope.len_chars() && self.rope.char(self.caret) == ch {
                self.caret += 1;
                self.anchor = self.caret;
                return;
            }
        }
        if let Some(&(_, close)) = pairs.iter().find(|(o, _)| *o == ch) {
            let next = (self.caret < self.rope.len_chars()).then(|| self.rope.char(self.caret));
            let quote = ch == '"' || ch == '\'';
            let prev = (self.caret > 0).then(|| self.rope.char(self.caret - 1));
            let ok_next = next.is_none_or(|c| c.is_whitespace() || ")]},:;".contains(c));
            let ok_prev = !quote || prev.is_none_or(|c| !c.is_alphanumeric());
            if self.has_selection() {
                let sel = self.selected_text();
                let wrapped = format!("{ch}{sel}{close}");
                self.insert(&wrapped, EditKind::Other);
                return;
            }
            if ok_next && ok_prev {
                self.insert(&format!("{ch}{close}"), EditKind::Typing);
                self.caret -= 1;
                self.anchor = self.caret;
                return;
            }
        }
        let mut buf = [0u8; 4];
        self.insert(ch.encode_utf8(&mut buf), EditKind::Typing);
    }

    pub fn newline(&mut self) {
        if !crate::state::options().editor.smart_keys.smart_indent {self.insert("\n",EditKind::Other);return;}
        let (line, col) = self.line_col(self.selection().0);
        let text = self.line_text(line);
        let indent: String = text.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        let before: String = text.chars().take(col).collect();
        let trimmed = before.trim_end();
        let mut ins = format!("\n{indent}");
        if trimmed.ends_with(':') || trimmed.ends_with('{') || trimmed.ends_with('(') || trimmed.ends_with('[') {
            ins.push_str(&self.indent);
        }
        let next = (self.caret < self.rope.len_chars()).then(|| self.rope.char(self.caret));
        let opener = trimmed.chars().last();
        let closes = matches!((opener, next), (Some('{'), Some('}')) | (Some('('), Some(')')) | (Some('['), Some(']')));
        if closes && !self.has_selection() {
            let tail = format!("\n{indent}");
            self.insert(&format!("{ins}{tail}"), EditKind::Other);
            self.caret -= tail.chars().count();
            self.anchor = self.caret;
        } else {
            self.insert(&ins, EditKind::Other);
        }
    }

    pub fn backspace(&mut self) {
        if self.has_selection() {
            self.insert("", EditKind::Delete);
            return;
        }
        if self.caret == 0 {
            return;
        }
        let (line, col) = self.line_col(self.caret);
        let text = self.line_text(line);
        let before: String = text.chars().take(col).collect();
        // In leading whitespace, remove back to the previous indent stop.
        let unit = self.indent.chars().count().max(1);
        let mut n = 1;
        let keys = &crate::state::options().editor.smart_keys;
        if keys.backspace_unindent != "none" && col > 0 && before.chars().all(|c| c == ' ') && !self.indent.starts_with('\t') {
            n = ((col - 1) % unit) + 1;
        }
        let prev = self.rope.char(self.caret - 1);
        let next = (self.caret < self.rope.len_chars()).then(|| self.rope.char(self.caret));
        let pair = matches!((prev, next), ('(', Some(')')) | ('[', Some(']')) | ('{', Some('}')) | ('"', Some('"')) | ('\'', Some('\'')));
        if pair && (if matches!(prev,'"'|'\'') {keys.pair_quotes} else {keys.pair_brackets}) {
            self.apply(self.caret - 1, 2, "", EditKind::Delete);
        } else {
            self.apply(self.caret - n, n, "", EditKind::Delete);
        }
    }

    pub fn delete(&mut self) {
        if self.has_selection() {
            self.insert("", EditKind::Delete);
        } else if self.caret < self.rope.len_chars() {
            let at = self.caret;
            self.apply(at, 1, "", EditKind::Delete);
            self.caret = at;
            self.anchor = at;
        }
    }

    pub fn delete_word_left(&mut self) {
        if !self.has_selection() {
            self.anchor = self.caret;
            self.caret = self.word_left(self.caret);
        }
        self.insert("", EditKind::Other);
    }

    pub fn delete_word_right(&mut self) {
        if !self.has_selection() {
            self.anchor = self.caret;
            self.caret = self.word_right(self.caret);
        }
        self.insert("", EditKind::Other);
    }

    fn selected_lines(&self) -> (usize, usize) {
        let (a, b) = self.selection();
        let first = self.rope.char_to_line(a);
        let mut last = self.rope.char_to_line(b);
        if last > first && b == self.rope.line_to_char(last) {
            last -= 1;
        }
        (first, last)
    }

    /// Rewrites whole lines `first..=last` with `f`, as one undo step, keeping a line selection.
    fn edit_lines(&mut self, f: impl Fn(&str) -> String) {
        let (first, last) = self.selected_lines();
        let start = self.rope.line_to_char(first);
        let end = self.rope.line_to_char(last) + self.line_len(last);
        let old: Vec<String> = (first..=last).map(|l| self.line_text(l)).collect();
        let new: Vec<String> = old.iter().map(|l| f(l)).collect();
        let joined = new.join("\n");
        let had_sel = self.has_selection();
        let caret_line_col = self.line_col(self.caret);
        if new == old { return; }
        let remap = |(line,col): (usize,usize)| {
            if line > last { return (line,col); }
            let i = line-first;
            let delta = new[i].chars().count() as isize - old[i].chars().count() as isize;
            (line,col.saturating_add_signed(delta))
        };
        let (al,ac) = remap(self.line_col(self.anchor));
        let (cl,cc) = remap(caret_line_col);
        self.apply(start, end - start, &joined, EditKind::Other);
        self.caret = self.pos(cl,cc);
        self.anchor = if had_sel { self.pos(al,ac) } else { self.caret };
    }

    pub fn indent_or_tab(&mut self) {
        if !self.has_selection() && crate::state::options().editor.smart_keys.tab_out_of_pair &&
            self.caret>0 && self.caret<self.rope.len_chars() &&
            matches!((self.rope.char(self.caret-1),self.rope.char(self.caret)),('(',')')|('[',']')|('{','}')|('"','"')|('\'','\'')) {
            self.move_horizontal(1,false);
            return;
        }
        if self.has_selection() {
            let unit = self.indent.clone();
            self.edit_lines(|l| if l.is_empty() { String::new() } else { format!("{unit}{l}") });
        } else {
            let unit = self.indent.chars().count();
            if self.indent.starts_with('\t') {
                self.insert("\t", EditKind::Typing);
            } else {
                let col = self.line_col(self.selection().0).1;
                let n = unit - (col % unit);
                self.insert(&" ".repeat(n), EditKind::Typing);
            }
        }
    }

    fn line_cells(line: ropey::RopeSlice<'_>, tab: usize) -> usize {
        line.chars().fold(0, |w,c| w + match c {
            '\t' => tab - w % tab,
            '\r' | '\n' => 0,
            _ => 1,
        })
    }

    pub fn longest_line_cells(&mut self, tab: usize) -> usize {
        if self.widths.0 != tab {
            self.widths = (tab, Default::default());
            for line in self.rope.lines() {
                *self.widths.1.entry(Self::line_cells(line, tab)).or_default() += 1;
            }
        }
        self.widths.1.last_key_value().map_or(0, |(&w,_)| w)
    }

    pub fn slide_selection(&mut self, right: bool) {
        let (a,b) = self.selection();
        if a == b || (if right { b == self.rope.len_chars() } else { a == 0 }) { return; }
        let neighbor = self.rope.char(if right { b } else { a-1 });
        if matches!(neighbor, '\r' | '\n') { return; }
        let text = self.selected_text();
        let (anchor,caret) = (self.anchor,self.caret);
        let (start, replacement) = if right { (a,format!("{neighbor}{text}")) }
            else { (a-1,format!("{text}{neighbor}")) };
        self.apply(start,b-a+1,&replacement,EditKind::Other);
        let shift = if right { 1 } else { -1 };
        self.anchor = anchor.saturating_add_signed(shift);
        self.caret = caret.saturating_add_signed(shift);
    }

    pub fn unindent(&mut self) {
        let unit = self.indent.chars().count().max(1);
        self.edit_lines(|l| {
            if let Some(rest) = l.strip_prefix('\t') {
                return rest.to_owned();
            }
            let n = l.chars().take(unit).take_while(|c| *c == ' ').count();
            l.chars().skip(n).collect()
        });
    }

    pub fn toggle_comment(&mut self, prefix: &str) {
        if prefix.is_empty() {
            return;
        }
        let (first, last) = self.selected_lines();
        let lines: Vec<String> = (first..=last).map(|l| self.line_text(l)).collect();
        let all = lines.iter().filter(|l| !l.trim().is_empty()).all(|l| l.trim_start().starts_with(prefix));
        let p = prefix.to_owned();
        if all {
            self.edit_lines(move |l| {
                let ws = l.len() - l.trim_start().len();
                let rest = &l[ws..];
                let rest = rest.strip_prefix(&p).unwrap_or(rest);
                let rest = rest.strip_prefix(' ').unwrap_or(rest);
                format!("{}{}", &l[..ws], rest)
            });
        } else {
            let col = lines
                .iter()
                .filter(|l| !l.trim().is_empty())
                .map(|l| l.len() - l.trim_start().len())
                .min()
                .unwrap_or(0);
            self.edit_lines(move |l| if l.trim().is_empty() { l.to_owned() } else { format!("{}{} {}", &l[..col], p, &l[col..]) });
        }
        if first == last {
            self.move_vertical(1, false);
        }
    }

    pub fn duplicate(&mut self) {
        if self.has_selection() {
            let (_, b) = self.selection();
            let text = self.selected_text();
            let n = text.chars().count();
            self.apply(b, 0, &text, EditKind::Other);
            self.anchor = b;
            self.caret = b + n;
        } else {
            let (line, col) = self.line_col(self.caret);
            let text = self.line_text(line);
            let end = self.rope.line_to_char(line) + self.line_len(line);
            self.apply(end, 0, &format!("\n{text}"), EditKind::Other);
            self.caret = self.pos(line + 1, col);
            self.anchor = self.caret;
        }
    }

    pub fn delete_line(&mut self) {
        let (first, last) = self.selected_lines();
        let col = self.line_col(self.caret).1;
        let start = self.rope.line_to_char(first);
        let end = if last + 1 < self.rope.len_lines() { self.rope.line_to_char(last + 1) } else { self.rope.len_chars() };
        let (start, end) = if end == self.rope.len_chars() && start > 0 && last + 1 >= self.rope.len_lines() { (start - 1, end) } else { (start, end) };
        self.apply(start, end - start, "", EditKind::Other);
        let line = first.min(self.rope.len_lines().saturating_sub(1));
        self.caret = self.pos(line, col);
        self.anchor = self.caret;
    }

    pub fn move_lines(&mut self, down: bool) {
        let (first, last) = self.selected_lines();
        if (!down && first == 0) || (down && last + 1 >= self.rope.len_lines()) {
            return;
        }
        let (cl, cc) = self.line_col(self.caret);
        let (al, ac) = self.line_col(self.anchor);
        let (a, b) = if down { (first, last + 1) } else { (first - 1, last) };
        let mut lines: Vec<String> = (a..=b).map(|l| self.line_text(l)).collect();
        if down {
            let x = lines.pop().unwrap();
            lines.insert(0, x);
        } else {
            let x = lines.remove(0);
            lines.push(x);
        }
        let start = self.rope.line_to_char(a);
        let end = self.rope.line_to_char(b) + self.line_len(b);
        self.apply(start, end - start, &lines.join("\n"), EditKind::Other);
        let d: isize = if down { 1 } else { -1 };
        self.caret = self.pos((cl as isize + d) as usize, cc);
        self.anchor = self.pos((al as isize + d) as usize, ac);
    }

    pub fn undo(&mut self) {
        let Some(group) = self.undo.last().map(|e| e.group) else { return };
        let mut restore = None;
        while self.undo.last().is_some_and(|e| e.group == group) {
            let mut e = self.undo.pop().unwrap();
            let n = e.inserted.chars().count();
            let removed = std::mem::take(&mut e.removed);
            self.raw_replace(e.at, n, &removed);
            e.removed = removed;
            restore = Some((e.caret_before, e.extra_before.clone()));
            self.redo.push(e);
        }
        if let Some(((c, a), extra)) = restore {
            (self.caret, self.anchor) = (c, a);
            self.extra = extra;
        }
        self.goal_col = None;
        self.last_kind = EditKind::Other;
    }

    pub fn redo(&mut self) {
        let Some(group) = self.redo.last().map(|e| e.group) else { return };
        let mut restore = None;
        while self.redo.last().is_some_and(|e| e.group == group) {
            let mut e = self.redo.pop().unwrap();
            let n = e.removed.chars().count();
            let inserted = std::mem::take(&mut e.inserted);
            self.raw_replace(e.at, n, &inserted);
            e.inserted = inserted;
            restore = Some((e.caret_after, e.extra_after.clone()));
            self.undo.push(e);
        }
        if let Some(((c, a), extra)) = restore {
            (self.caret, self.anchor) = (c, a);
            self.extra = extra;
        }
        self.goal_col = None;
        self.last_kind = EditKind::Other;
    }

    // --------------------------------------------------------------- movement

    fn set_caret(&mut self, pos: usize, extend: bool) {
        self.caret = pos.min(self.rope.len_chars());
        if !extend {
            self.anchor = self.caret;
        }
    }

    pub fn move_horizontal(&mut self, delta: isize, extend: bool) {
        self.goal_col = None;
        if self.has_selection() && !extend {
            let (a, b) = self.selection();
            self.set_caret(if delta < 0 { a } else { b }, false);
            return;
        }
        let p = (self.caret as isize + delta).clamp(0, self.rope.len_chars() as isize) as usize;
        self.set_caret(p, extend);
    }

    pub fn move_vertical(&mut self, delta: isize, extend: bool) {
        let (line, col) = self.line_col(self.caret);
        let goal = *self.goal_col.get_or_insert(col);
        let target = if self.folds.is_empty() { line as isize + delta } else { self.step_visible(line, delta) };
        if target < 0 {
            self.set_caret(0, extend);
        } else if target as usize >= self.rope.len_lines() {
            self.set_caret(self.rope.len_chars(), extend);
        } else {
            let p = self.pos(target as usize, goal);
            self.set_caret(p, extend);
        }
        self.goal_col = Some(goal);
    }

    /// IDEA smart Home: first non-blank, then column 0.
    pub fn home(&mut self, extend: bool) {
        let (line, col) = self.line_col(self.caret);
        let text = self.line_text(line);
        let first = text.chars().take_while(|c| c.is_whitespace()).count();
        let target = if !crate::state::options().editor.smart_keys.smart_home || col == first { 0 } else { first };
        self.goal_col = None;
        self.set_caret(self.pos(line, target), extend);
    }

    pub fn end(&mut self, extend: bool) {
        let line = self.line_col(self.caret).0;
        self.goal_col = None;
        self.set_caret(self.pos(line, usize::MAX), extend);
    }

    pub fn doc_start(&mut self, extend: bool) {
        self.set_caret(0, extend);
    }

    pub fn doc_end(&mut self, extend: bool) {
        self.set_caret(self.rope.len_chars(), extend);
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.rope.len_chars();
    }

    fn class(c: char) -> u8 {
        if c.is_alphanumeric() || c == '_' {
            2
        } else if c.is_whitespace() {
            0
        } else {
            1
        }
    }

    pub fn word_left(&self, mut p: usize) -> usize {
        if p == 0 {
            return 0;
        }
        if self.rope.char(p - 1) == '\n' {
            return p - 1;
        }
        while p > 0 && Self::class(self.rope.char(p - 1)) == 0 && self.rope.char(p - 1) != '\n' {
            p -= 1;
        }
        if p == 0 {
            return 0;
        }
        let k = Self::class(self.rope.char(p - 1));
        while p > 0 && Self::class(self.rope.char(p - 1)) == k && self.rope.char(p - 1) != '\n' {
            p -= 1;
        }
        p
    }

    pub fn word_right(&self, mut p: usize) -> usize {
        let n = self.rope.len_chars();
        if p >= n {
            return n;
        }
        if self.rope.char(p) == '\n' {
            return p + 1;
        }
        let k = Self::class(self.rope.char(p));
        while p < n && Self::class(self.rope.char(p)) == k && self.rope.char(p) != '\n' {
            p += 1;
        }
        while p < n && Self::class(self.rope.char(p)) == 0 && self.rope.char(p) != '\n' {
            p += 1;
        }
        p
    }

    pub fn move_word(&mut self, right: bool, extend: bool) {
        self.goal_col = None;
        let p = if right { self.word_right(self.caret) } else { self.word_left(self.caret) };
        self.set_caret(p, extend);
    }

    pub fn select_word_at(&mut self, pos: usize) {
        let n = self.rope.len_chars();
        let pos = pos.min(n);
        let k = if pos < n { Self::class(self.rope.char(pos)) } else { 0 };
        let mut a = pos;
        let mut b = pos;
        while a > 0 && Self::class(self.rope.char(a - 1)) == k && self.rope.char(a - 1) != '\n' {
            a -= 1;
        }
        while b < n && Self::class(self.rope.char(b)) == k && self.rope.char(b) != '\n' {
            b += 1;
        }
        self.anchor = a;
        self.caret = b;
    }

    pub fn select_line_at(&mut self, line: usize) {
        self.anchor = self.rope.line_to_char(line);
        self.caret = if line + 1 < self.rope.len_lines() { self.rope.line_to_char(line + 1) } else { self.rope.len_chars() };
    }

    /// Finds `needle` (case-insensitive) after (or before) the caret, wrapping around.
    pub fn find(&mut self, needle: &str, forward: bool) -> bool {
        if needle.is_empty() {
            return false;
        }
        let hay = self.rope.to_string().to_lowercase();
        let n = needle.to_lowercase();
        let caret_byte = self.rope.char_to_byte(if forward { self.selection().1 } else { self.selection().0 });
        let hit = if forward {
            hay.get(caret_byte..).and_then(|s| s.find(&n)).map(|i| i + caret_byte).or_else(|| hay.find(&n))
        } else {
            hay.get(..caret_byte).and_then(|s| s.rfind(&n)).or_else(|| hay.rfind(&n))
        };
        match hit {
            Some(b) if b <= self.rope.len_bytes() => {
                let a = self.rope.byte_to_char(b);
                self.anchor = a;
                self.caret = a + needle.chars().count();
                true
            }
            _ => false,
        }
    }
}

fn detect_indent(text: &str) -> String {
    let mut tabs = 0;
    let mut widths = [0usize; 9];
    for line in text.lines().take(2000) {
        if line.starts_with('\t') {
            tabs += 1;
        } else {
            let n = line.chars().take_while(|c| *c == ' ').count();
            if n > 0 && n <= 8 && line.len() > n {
                widths[n] += 1;
            }
        }
    }
    let spaces: usize = widths.iter().sum();
    if tabs == 0 && spaces == 0 {
        return if cfg!(test) { "    ".into() } else { crate::state::default_indent() };
    }
    if tabs > spaces {
        return "\t".into();
    }
    // Smallest common step: prefer 4, then 2.
    if widths[2] > widths[4] && widths[2] > 0 && widths[4] * 2 < widths[2] {
        "  ".into()
    } else {
        "    ".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_options_round_trip_unicode_and_undo() {
        let dir=tempfile::tempdir().unwrap();
        let p=dir.path().join("example.py");
        std::fs::write(&p,"\u{feff}keep  \r\n\u{1ec7}  \r\nlast").unwrap();
        let mut d=Document::open(&p).unwrap();
        d.caret=d.pos(1,1);
        d.anchor=d.caret;
        d.type_char('x');
        d.doc_end(false);
        d.save().unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(),"\u{feff}keep  \r\n\u{1ec7}x\r\nlast\r\n");
        assert!(!d.dirty());
        d.undo();
        assert_eq!(d.rope.to_string(),"keep  \n\u{1ec7}x  \nlast");
        assert!(d.dirty());
        assert!(!d.sync_disk(Document::open(&p).unwrap()));
    }

    #[test]
    fn save_all_lines_and_no_final_newline() {
        let mut s=ide_core::settings::Settings::default();
        s.editor.general.strip_trailing_scope="all".into();
        s.editor.general.keep_trailing_on_caret_line=false;
        s.editor.general.remove_trailing_blank_lines=true;
        s.files.ensure_final_newline=false;
        crate::state::install_options(s);
        let mut d=Document::from_text(None,"a   \nb \t\n \n\n");
        d.clean_on_save();
        assert_eq!(d.rope.to_string(),"a\nb\n");
        let mut d=Document::from_text(None,"a ");
        d.clean_on_save();
        assert_eq!(d.rope.to_string(),"a");
    }

    #[test]
    fn typing_groups_into_one_undo() {
        let mut d = Document::empty();
        for c in "hello".chars() {
            d.type_char(c);
        }
        assert_eq!(d.rope.to_string(), "hello");
        d.undo();
        assert_eq!(d.rope.to_string(), "");
        d.redo();
        assert_eq!(d.rope.to_string(), "hello");
    }

    #[test]
    fn auto_pairs_and_step_over() {
        let mut d = Document::empty();
        d.type_char('(');
        assert_eq!(d.rope.to_string(), "()");
        d.type_char(')');
        assert_eq!(d.rope.to_string(), "()");
        assert_eq!(d.caret, 2);
    }

    #[test]
    fn python_newline_indents_after_colon() {
        let mut d = Document::from_text(None, "def f():");
        d.doc_end(false);
        d.newline();
        assert_eq!(d.rope.to_string(), "def f():\n    ");
    }

    #[test]
    fn comment_toggle_round_trip() {
        let mut d = Document::from_text(None, "    a = 1\n    b = 2\n");
        d.anchor = 0;
        d.caret = d.pos(1, 3);
        d.toggle_comment("#");
        assert_eq!(d.rope.to_string(), "    # a = 1\n    # b = 2\n");
        d.anchor = 0;
        d.caret = d.pos(1, 3);
        d.toggle_comment("#");
        assert_eq!(d.rope.to_string(), "    a = 1\n    b = 2\n");
    }

    #[test]
    fn move_line_down_and_back() {
        let mut d = Document::from_text(None, "a\nb\nc");
        d.move_lines(true);
        assert_eq!(d.rope.to_string(), "b\na\nc");
        d.move_lines(false);
        assert_eq!(d.rope.to_string(), "a\nb\nc");
    }

    #[test]
    fn crlf_round_trips() {
        let d = Document::from_text(None, "a\r\nb\r\n");
        assert!(d.crlf);
        assert_eq!(d.rope.to_string(), "a\nb\n");
    }

    #[test]
    fn backspace_removes_indent_stop() {
        let mut d = Document::from_text(None, "        x");
        d.caret = 8;
        d.anchor = 8;
        d.backspace();
        assert_eq!(d.line_text(0), "    x");
    }
}

#[test]
fn selection_moves_and_line_boundary_indent() {
    let mut d=Document::from_text(None,"    abc\nxyz");
    d.indent="    ".into();
    d.anchor=0; d.caret=8;
    d.unindent();
    assert_eq!(d.selected_text(),"abc\n");
    d.indent_or_tab();
    assert_eq!(d.rope.to_string(),"    abc\nxyz");
    d.anchor=7; d.caret=5;
    d.slide_selection(false);
    assert_eq!(d.rope.to_string(),"    bca\nxyz");
    assert_eq!(d.selected_text(),"bc");
    d.slide_selection(true);
    assert_eq!((d.anchor,d.caret),(7,5));
}
