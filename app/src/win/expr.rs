//! Completion in the debugger's expression fields (OpenIDEA's `ExpressionCompletion.tsx`):
//! what the debug adapter offers for the selected frame, as an identifier or `.` is typed, or on
//! Ctrl+Space. Up / Down move, Enter or Tab inserts, Escape closes.

use super::app::{App, Hit};
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::ui::TextField;
use crate::model::dap::ExprItem;
use crate::model::lsp;
use std::collections::HashSet;
use std::path::Path;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const ROWS: usize = 12;
const ROW_H: f32 = 24.0;
const MAX_ITEMS: usize = 200;
/// The popup's rows in [`Hit::Dbg`] (panel) and [`Hit::Dialog`]; the one before is its frame.
pub const PANEL_ROW: u8 = 100;
pub const DIALOG_ROW: u32 = 9_000;

struct Asked {
    token: u64,
    owner: Hit,
    /// Byte offset of the identifier, and what was typed of it when asking.
    start: usize,
    prefix: String,
    answered: bool,
}

struct List {
    items: Vec<ExprItem>,
    shown: Vec<usize>,
    sel: usize,
    first: usize,
}

#[derive(Default)]
pub struct Expr {
    asked: Option<Asked>,
    list: Option<List>,
    /// The field's text and caret after its last change.
    text: String,
    caret: usize,
    next: u64,
}

/// Byte offset where the identifier before `caret` starts.
pub fn word_start(text: &str, caret: usize) -> usize {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    text[..caret].char_indices().rev().take_while(|(_, c)| word(*c)).last().map_or(caret, |(i, _)| i)
}

/// Items matching `prefix` by the adapter's order: exact case first, private names last unless
/// asked for, without repeats.
fn matching(items: &[ExprItem], prefix: &str) -> Vec<usize> {
    let p = prefix.to_lowercase();
    let text = |i: &ExprItem| i.text.clone().unwrap_or_else(|| i.label.clone());
    let mut seen = HashSet::new();
    let mut v: Vec<(u8, &str, usize)> = Vec::new();
    for (n, i) in items.iter().enumerate() {
        let t = text(i);
        if !(p.is_empty() || t.to_lowercase().starts_with(&p) || i.label.to_lowercase().starts_with(&p)) || !seen.insert((&i.label, &i.text)) {
            continue;
        }
        let hidden = if !p.starts_with('_') && i.label.starts_with('_') { 2 } else { 0 } + !t.starts_with(prefix) as u8;
        v.push((hidden, i.sort.as_deref().unwrap_or(&i.label), n));
    }
    v.sort();
    v.truncate(MAX_ITEMS);
    v.into_iter().map(|x| x.2).collect()
}

/// `text` with `expr` on a line of its own before 0-based `line`, indented like it, and the
/// position (line, UTF-16 column) after it.
fn splice(text: &str, line: usize, expr: &str) -> (String, usize, usize) {
    let mut lines: Vec<&str> = text.lines().collect();
    let at = line.min(lines.len());
    let old = lines.get(at).copied().unwrap_or_default();
    let new = format!("{}{expr}", &old[..old.len() - old.trim_start().len()]);
    lines.insert(at, &new);
    (lines.join("\n"), at, new.encode_utf16().count())
}

pub fn from_lsp(c: lsp::Completion) -> ExprItem {
    let kind = match c.kind {
        2 => "method",
        3 => "function",
        4 => "constructor",
        5 => "field",
        7 => "class",
        8 => "interface",
        9 => "module",
        10 => "property",
        13 => "enum",
        14 => "keyword",
        12 | 20 | 21 => "value",
        _ => "variable",
    };
    // A snippet's placeholders mean nothing in a one-line field: its name is inserted.
    let text = (!c.snippet && !c.insert.is_empty() && c.insert != c.label).then_some(c.insert);
    ExprItem { text, kind: kind.into(), detail: c.detail, sort: (!c.sort.is_empty()).then_some(c.sort), label: c.label }
}

fn kind(k: &str) -> u8 {
    match k {
        "method" => 2,
        "function" => 3,
        "constructor" => 4,
        "field" => 5,
        "class" => 7,
        "interface" => 8,
        "module" => 9,
        "property" => 10,
        "enum" => 13,
        "keyword" => 14,
        "value" | "unit" | "color" => 12,
        _ => 6,
    }
}

impl Expr {
    pub fn open(&self) -> bool {
        self.list.is_some()
    }

    pub fn close(&mut self) {
        self.asked = None;
        self.list = None;
    }

    fn filter(&mut self) {
        let Some(a) = &self.asked else { return };
        let prefix = &self.text[a.start..self.caret];
        if let Some(l) = &mut self.list {
            l.shown = matching(&l.items, prefix);
            (l.sel, l.first) = (0, 0);
            // Nothing left, or only what is typed already.
            if l.shown.is_empty() || matches!(l.shown[..], [i] if l.items[i].text.as_ref().unwrap_or(&l.items[i].label) == prefix) {
                self.list = None;
            }
        }
    }

    pub fn answer(&mut self, token: u64, items: Vec<ExprItem>) {
        let Some(a) = self.asked.as_mut().filter(|a| a.token == token) else { return };
        a.answered = true;
        self.list = Some(List { items, shown: Vec::new(), sel: 0, first: 0 });
        self.filter();
    }

    pub fn wheel(&mut self, lines: f32) {
        if let Some(l) = &mut self.list {
            l.first = (l.first as f32 + lines).clamp(0.0, l.shown.len().saturating_sub(ROWS) as f32) as usize;
        }
    }

    /// Row `i` of the popup was clicked.
    pub fn pick(&mut self, i: usize, f: &mut TextField) {
        if let Some(l) = &mut self.list {
            l.sel = (l.first + i).min(l.shown.len().saturating_sub(1));
            self.accept(f);
        }
    }

    fn accept(&mut self, f: &mut TextField) {
        let (Some(a), Some(l)) = (self.asked.take(), self.list.take()) else { return };
        let Some(item) = l.shown.get(l.sel).map(|&i| &l.items[i]) else { return };
        if f.text != self.text || a.start > f.caret {
            return;
        }
        f.anchor = a.start;
        f.insert(item.text.as_ref().unwrap_or(&item.label));
    }

    /// Keys of the open popup. `true` when used.
    pub fn key(&mut self, key: VIRTUAL_KEY, m: &Mods, f: &mut TextField) -> bool {
        let Some(l) = self.list.as_mut().filter(|_| !m.ctrl && !m.alt && !m.shift) else { return false };
        let n = l.shown.len();
        l.sel = match key {
            VK_DOWN => (l.sel + 1) % n,
            VK_UP => (l.sel + n - 1) % n,
            VK_NEXT => (l.sel + ROWS - 1).min(n - 1),
            VK_PRIOR => l.sel.saturating_sub(ROWS - 1),
            VK_RETURN | VK_TAB => {
                self.accept(f);
                return true;
            }
            VK_ESCAPE => {
                self.close();
                return true;
            }
            _ => return false,
        };
        l.first = l.first.clamp(l.sel.saturating_sub(ROWS - 1), l.sel);
        true
    }
}

impl App {
    /// The text of field `owner` changed (or Ctrl+Space, `explicit`).
    pub fn expr_changed(&mut self, owner: Hit, f: &TextField, explicit: bool) {
        self.expr_ask(owner, f, explicit, None);
    }

    /// `at` completes with the language server before a line of a file (a breakpoint's condition),
    /// which needs no paused program.
    pub fn expr_ask(&mut self, owner: Hit, f: &TextField, explicit: bool, at: Option<(&Path, usize)>) {
        let e = &mut self.dbg.expr;
        let start = word_start(&f.text, f.caret);
        let prefix = &f.text[start..f.caret];
        let head = &f.text[..start];
        if f.caret != f.anchor || (!explicit && (prefix.starts_with(|c: char| c.is_ascii_digit()) || (prefix.is_empty() && !head.ends_with('.')))) {
            return e.close();
        }
        let same = e.asked.as_ref().is_some_and(|a| a.owner == owner && a.start == start && prefix.starts_with(&a.prefix)) && e.text.get(..start) == Some(head);
        (e.text, e.caret) = (f.text.clone(), f.caret);
        // Typing on narrows the answer; only a new word, or a shorter one, asks again.
        if same && !(explicit && e.list.is_none() && e.asked.as_ref().is_some_and(|a| a.answered)) {
            return if e.asked.as_ref().is_some_and(|a| a.answered) && e.list.is_some() { e.filter() } else { };
        }
        if e.asked.as_ref().is_none_or(|a| a.start != start) {
            e.list = None;
        }
        e.next += 1;
        let token = e.next;
        let before = &f.text[..f.caret];
        let line = before.matches('\n').count();
        let column = before.rsplit('\n').next().unwrap_or_default().encode_utf16().count();
        let asked = Asked { token, owner, start, prefix: prefix.to_owned(), answered: false };
        let sent = match at {
            Some((path, line)) => self.ask_at_line(token, path, line, before),
            None => self.ide.dap.as_mut().is_some_and(|d| d.completions(token, &f.text, line, column)),
        };
        if sent {
            self.dbg.expr.asked = Some(asked);
            self.dbg.expr.filter();
        } else {
            self.dbg.expr.close();
        }
    }

    fn ask_at_line(&mut self, token: u64, path: &Path, line: usize, before: &str) -> bool {
        let open = self.docs.iter().find(|d| d.doc.path.as_deref() == Some(path)).map(|d| d.doc.rope.to_string());
        let Some(text) = open.or_else(|| std::fs::read_to_string(path).ok()) else { return false };
        let (text, line, column) = splice(&text, line, before);
        let Some(l) = lsp::language_id(path).and_then(|l| self.ide.lsp.get_mut(l)) else { return false };
        l.snapshot_completion(token, path, &text, line, column)
    }

    /// A key for an expression field: the popup first, then Ctrl+Space, then the field itself
    /// through `field`, which returns whether it used the key.
    pub fn expr_key(&mut self, owner: Hit, vk: u16, m: &Mods, f: &mut TextField) -> bool {
        let key = VIRTUAL_KEY(vk);
        if self.dbg.expr.key(key, m, f) {
            return true;
        }
        if key == VK_SPACE && m.ctrl && !m.alt && !m.shift {
            self.expr_changed(owner, f, true);
            return true;
        }
        false
    }

    /// After the field handled a key itself: an edit completes, moving the caret closes.
    pub fn expr_after(&mut self, owner: Hit, f: &TextField, before: &str) {
        if f.text != before {
            self.expr_changed(owner, f, false);
        } else if f.caret != self.dbg.expr.caret {
            self.dbg.expr.close();
        }
    }

    /// The popup under (or above) the field `f` painted at `r`; `hit` names its rows.
    pub fn paint_expr(&mut self, owner: Hit, f: &TextField, r: R, frame: Hit, hit: impl Fn(usize) -> Hit) {
        if !self.dbg.expr.asked.as_ref().is_some_and(|a| a.owner == owner) || self.dbg.expr.text != f.text { return }
        let Some(start) = self.dbg.expr.asked.as_ref().map(|a| a.start) else { return };
        let Some(l) = self.dbg.expr.list.take() else { return };
        let t = self.theme;
        let n = l.shown.len().min(ROWS);
        let rows: Vec<&ExprItem> = l.shown[l.first..(l.first + n).min(l.shown.len())].iter().map(|&i| &l.items[i]).collect();
        let mut w: f32 = 240.0;
        for i in &rows {
            let d = if i.detail.is_empty() { 0.0 } else { self.gfx.measure(&i.detail, Font::Code12) + 16.0 };
            w = w.max(self.gfx.measure(&i.label, Font::Code12) + d + 56.0);
        }
        let w = w.min(520.0).min(self.width - 8.0);
        let h = n as f32 * ROW_H + 12.0;
        let line_start = if f.multiline { f.row_bounds(start).0 } else { 0 };
        let pad = if f.bare { 2.0 } else { 8.0 };
        let x = r.x + pad - f.scroll_x + self.gfx.measure(&f.text[line_start..start], Font::Ui13) - 34.0;
        let x = x.min(self.width - w - 4.0).max(4.0);
        let line_y = if f.multiline { r.y + 4.0 + f.caret_line_col().0 as f32 * 20.0 - f.scroll_y } else { r.y };
        let bottom = if f.multiline { line_y + 22.0 } else { r.b() };
        let y = if bottom + 2.0 + h > self.height - 4.0 && line_y - h - 2.0 > 0.0 { line_y - h - 2.0 } else { bottom + 2.0 };
        let p = R::new(x, y, w, h);
        self.surface(p);
        self.push_hit(p, frame);
        let typed = &f.text[start..f.caret.max(start)];
        for (k, i) in rows.iter().enumerate() {
            let rr = R::new(p.x + 6.0, p.y + 6.0 + k as f32 * ROW_H, w - 12.0, ROW_H);
            let hk = hit(k);
            if l.first + k == l.sel {
                self.gfx.fill_round(rr, 5.0, t.tree_selected);
            } else if self.hover_is(hk) {
                self.gfx.fill_round(rr, 5.0, t.tree_hover);
            }
            if let Some(ic) = super::assist::icon(kind(&i.kind)) {
                self.gfx.icon(ic, t.dark, rr.x + 6.0, rr.y + 4.0, 16.0);
            }
            let left = rr.x + 28.0;
            let dw = if i.detail.is_empty() { 0.0 } else { self.gfx.measure(&i.detail, Font::Code12).min(rr.w * 0.5) };
            let room = (rr.r() - 8.0 - left - if dw > 0.0 { dw + 16.0 } else { 0.0 }).max(20.0);
            self.gfx.text(&i.label, R::new(left, rr.y, room, ROW_H), Font::Code12, t.fg_strong, Align::Left);
            // The typed part, as in the editor's list.
            if let Some(m) = i.label.get(..typed.len()).filter(|m| !m.is_empty() && m.eq_ignore_ascii_case(typed)) {
                self.gfx.text(m, R::new(left, rr.y, room, ROW_H), Font::Code12, t.link, Align::Left);
            }
            if dw > 0.0 {
                self.gfx.text(&i.detail, R::new(rr.r() - 8.0 - dw, rr.y, dw + 1.0, ROW_H), Font::Code12, t.fg_muted, Align::Left);
            }
            self.push_hit(rr, hk);
        }
        self.ui_vscroll(R::new(p.x, p.y + 6.0, p.w - 1.0, h - 12.0), l.shown.len() as f32 * ROW_H, l.first as f32 * ROW_H, None);
        self.dbg.expr.list = Some(l);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str, sort: &str) -> ExprItem {
        ExprItem { label: label.into(), sort: (!sort.is_empty()).then(|| sort.into()), ..Default::default() }
    }

    #[test]
    fn words_and_matches() {
        assert_eq!(word_start("order.đơn", "order.đơn".len()), 6);
        assert_eq!(word_start("a + ", 4), 4);
        let items = [item("_name", ""), item("name", ""), item("Named", ""), item("lines", ""), item("name", "")];
        let l = |p: &str| matching(&items, p).into_iter().map(|i| items[i].label.as_str()).collect::<Vec<_>>();
        assert_eq!(l("na"), ["name", "Named"]);
        assert_eq!(l("_"), ["_name"]);
        assert_eq!(l(""), ["Named", "lines", "name", "_name"]);
        let sorted = [item("b", "1"), item("a", "2")];
        assert_eq!(matching(&sorted, ""), [0, 1]);
    }

    #[test]
    fn a_condition_is_completed_before_its_line() {
        let (t, line, col) = splice("def f(a):\r\n    return a\n", 1, "a.đ");
        assert_eq!((t.as_str(), line, col), ("def f(a):\n    a.đ\n    return a", 1, 7));
        assert_eq!(splice("x", 9, "y").1, 1);
    }

    #[test]
    fn late_answers_filter_by_what_is_typed_now() {
        let mut e = Expr { text: "order.lin".into(), caret: 9, ..Default::default() };
        e.asked = Some(Asked { token: 4, owner: Hit::Dbg(1), start: 6, prefix: "l".into(), answered: false });
        e.answer(3, vec![item("lines", "")]);
        assert!(!e.open());
        e.answer(4, vec![item("lines", ""), item("load", "")]);
        assert_eq!(e.list.as_ref().unwrap().shown, [0]);
        let mut f = TextField::new("order.lin");
        let none = Mods { ctrl: false, shift: false, alt: false };
        assert!(e.key(VK_TAB, &none, &mut f));
        assert_eq!((f.text.as_str(), f.caret, e.open()), ("order.lines", 11, false));
    }
}
