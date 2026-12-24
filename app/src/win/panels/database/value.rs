//! The value panel beside a grid: the current cell as wrapped, editable text (JSON opens
//! pretty-printed) and the aggregates of the selected cells.

use super::export::aggregates;
use super::grid::{Grid, Rows};
use crate::win::app::{App, Hit};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::ui::TextField;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const LINE_H: f32 = 18.0;
/// Values above this stay as stored: formatting and wrapping them would take too long on the UI thread.
const PRETTY_LIMIT: usize = 512 * 1024;

pub const TAB_VALUE: u32 = 0;
pub const TAB_AGGREGATES: u32 = 1;
pub const CLOSE: u32 = 2;
pub const APPLY: u32 = 3;
pub const SET_NULL: u32 = 4;
pub const TEXT: u32 = 5;
pub const HITS: u32 = 6;

#[derive(Default)]
pub struct ValuePane {
    pub open: bool,
    aggregates: bool,
    /// The shown cell and its value when it was loaded.
    of: Option<(usize, usize, Option<String>)>,
    pub field: TextField,
    initial: String,
    scroll: f32,
    rect: R,
    /// Wrapped lines (byte ranges of the text) for a width in characters.
    lines: Vec<(usize, usize)>,
    wrapped: Option<(usize, u64)>,
    follow: bool,
    char_w: f32,
    edits: u64,
}

pub enum ValueEv {
    Ignored,
    Used,
    Apply(usize, usize, Option<String>),
}

/// `text` re-indented when it is a JSON object or array: key order and number digits stay.
pub fn pretty_json(text: &str) -> Option<String> {
    let t = text.trim();
    if !t.starts_with(['{', '[']) || t.len() > PRETTY_LIMIT || serde_json::from_str::<serde::de::IgnoredAny>(t).is_err() {
        return None;
    }
    let mut out = String::with_capacity(t.len() * 2);
    let mut depth = 0usize;
    let mut chars = t.chars().peekable();
    let newline = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                out.push(c);
                while let Some(c) = chars.next() {
                    out.push(c);
                    match c {
                        '\\' => out.extend(chars.next()),
                        '"' => break,
                        _ => {}
                    }
                }
            }
            '{' | '[' => {
                out.push(c);
                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                    chars.next();
                }
                if matches!(chars.peek(), Some('}' | ']')) {
                    out.extend(chars.next());
                } else {
                    depth += 1;
                    newline(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                newline(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                newline(&mut out, depth);
            }
            ':' => out.push_str(": "),
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    Some(out)
}

/// Byte ranges of the lines of `text` wrapped at `cols` characters, at spaces where possible.
pub fn wrap(text: &str, cols: usize) -> Vec<(usize, usize)> {
    let cols = cols.max(8);
    let mut out = Vec::new();
    let mut start = 0;
    for line in text.split('\n') {
        let end = start + line.len();
        let (mut from, mut n, mut space) = (start, 0, None);
        for (i, c) in line.char_indices() {
            let at = start + i;
            if n == cols {
                let cut = space.filter(|s| *s > from).unwrap_or(at);
                out.push((from, cut));
                from = cut;
                n = text[from..at].chars().count();
                space = None;
            }
            n += 1;
            if c == ' ' {
                space = Some(at + 1);
            }
        }
        out.push((from, end));
        start = end + 1;
    }
    out
}

impl ValuePane {
    pub fn dirty(&self) -> bool {
        self.of.is_some() && self.field.text != self.initial
    }

    pub fn show(&mut self, aggregates: bool) {
        self.open = true;
        self.aggregates = aggregates;
    }

    /// Follows the grid's current cell; an edit in the field is dropped when another cell is chosen.
    fn sync(&mut self, grid: &Grid, data: &dyn Rows) {
        let at = grid.lead().filter(|(r, c)| *r < data.len() && *c < data.heads().len());
        let Some((r, c)) = at else {
            self.of = None;
            return;
        };
        let value = data.cell(r, c);
        if self.of.as_ref().is_some_and(|(a, b, v)| (*a, *b) == (r, c) && v.as_deref() == value) {
            return;
        }
        let text = value.unwrap_or_default().replace("\r\n", "\n");
        let text = pretty_json(&text).unwrap_or(text);
        self.of = Some((r, c, value.map(str::to_owned)));
        self.field = TextField::new(text.clone()).multiline();
        (self.field.caret, self.field.anchor, self.scroll) = (0, 0, 0.0);
        self.initial = text;
        self.edits += 1;
    }

    fn layout(&mut self, w: f32) {
        let cols = (w / self.char_w.max(1.0)) as usize;
        if self.wrapped != Some((cols, self.edits)) {
            self.lines = wrap(&self.field.text, cols);
            self.wrapped = Some((cols, self.edits));
        }
    }

    fn line_of(&self, at: usize) -> usize {
        // The end of a wrapped line is the start of the next one: the caret shows on the next.
        self.lines.iter().rposition(|(a, _)| *a <= at).unwrap_or(0)
    }

    pub fn paint(&mut self, app: &mut App, r: R, grid: &Grid, data: &dyn Rows, editable: bool, focused: bool, hit: impl Fn(u32) -> Hit) {
        let t = app.theme;
        self.sync(grid, data);
        self.char_w = app.gfx.measure("0000000000", Font::Code12) / 10.0;
        app.gfx.fill(R::new(r.x, r.y, 1.0, r.h), t.border);
        let labels = ["Value".to_owned(), "Aggregates".to_owned()];
        app.ui_tabs(r.x + 8.0, r.y + 3.0, &labels, usize::from(self.aggregates), |i| hit(i as u32));
        app.ui_icon_button(r.r() - 30.0, r.y + 4.0, crate::icons::CLOSE, hit(CLOSE), true);
        let body = R::new(r.x + 1.0, r.y + 32.0, r.w - 1.0, (r.h - 32.0).max(0.0));
        app.gfx.fill(R::new(body.x, body.y, body.w, 1.0), t.border);
        self.rect = R::default();
        if self.aggregates {
            let cells = grid.sel.iter().flat_map(|s| {
                let cols = s.cols();
                s.rows().filter(|r| *r < data.len()).flat_map(move |r| cols.clone().map(move |c| (r, c)))
            });
            let list = aggregates(cells.map(|(r, c)| data.cell(r, c)));
            if grid.sel.is_none() {
                return app.ui_empty(body, "Select a cell", &[]);
            }
            for (i, (name, value)) in list.iter().enumerate() {
                let y = body.y + 6.0 + i as f32 * 24.0;
                app.gfx.text(name, R::new(body.x + 12.0, y, 90.0, 24.0), Font::Ui13, t.fg_muted, Align::Left);
                app.gfx.text(value, R::new(body.x + 104.0, y, (body.w - 116.0).max(0.0), 24.0), Font::Code12, t.fg_strong, Align::Left);
            }
            return;
        }
        let Some((_, _, value)) = &self.of else {
            return app.ui_empty(body, "Select a cell", &[]);
        };
        let null = value.is_none();
        let foot = if editable { 40.0 } else { 0.0 };
        self.rect = R::new(body.x + 10.0, body.y + 6.0, (body.w - 22.0).max(20.0), (body.h - 10.0 - foot).max(LINE_H));
        let fr = self.rect;
        self.layout(fr.w);
        let total = self.lines.len() as f32 * LINE_H;
        if std::mem::take(&mut self.follow) {
            let y = self.line_of(self.field.caret) as f32 * LINE_H;
            self.scroll = self.scroll.clamp((y + LINE_H - fr.h).max(0.0), y);
        }
        self.scroll = self.scroll.clamp(0.0, (total - fr.h).max(0.0));
        app.push_hit(R::new(body.x, body.y, body.w, fr.h + 10.0), hit(TEXT));
        app.gfx.clip(R::new(fr.x - 2.0, fr.y, fr.w + 14.0, fr.h));
        if null && self.field.text.is_empty() {
            app.gfx.text("<null>", R::new(fr.x, fr.y, fr.w, LINE_H), Font::Code12, t.fg_muted, Align::Left);
        }
        let (sa, sb) = self.field.selection();
        let first = (self.scroll / LINE_H) as usize;
        let caret_line = self.line_of(self.field.caret);
        for (i, &(a, b)) in self.lines.iter().enumerate().skip(first).take((fr.h / LINE_H) as usize + 2) {
            let y = fr.y + i as f32 * LINE_H - self.scroll;
            let line = &self.field.text[a..b];
            let x_at = |p: usize| fr.x + app.gfx.measure(&self.field.text[a..p.clamp(a, b)], Font::Code12);
            if sa != sb && sa <= b && sb > a {
                let (x0, x1) = (x_at(sa), x_at(sb) + if sb > b { 4.0 } else { 0.0 });
                app.gfx.fill(R::new(x0, y, (x1 - x0).max(1.0), LINE_H), t.selection);
            }
            app.gfx.text(&line.replace('\t', "    "), R::new(fr.x, y, fr.w + 40.0, LINE_H), Font::Code12, t.fg_editor, Align::Left);
            if focused && editable && app.caret_on && i == caret_line {
                app.gfx.fill(R::new(x_at(self.field.caret), y + 1.0, 1.0, LINE_H - 2.0), t.caret);
            }
        }
        app.gfx.unclip();
        app.ui_vscroll(R::new(body.x, fr.y, body.w, fr.h), total, self.scroll, None);
        if editable {
            let y = r.b() - 34.0;
            let dirty = self.dirty();
            app.ui_button(R::new(body.x + 10.0, y, 76.0, 26.0), "Apply", dirty, dirty, hit(APPLY));
            app.ui_button(R::new(body.x + 94.0, y, 86.0, 26.0), "Set NULL", false, !null, hit(SET_NULL));
        }
    }

    pub fn click(&mut self, app: &App, id: u32, x: f32, y: f32, clicks: u32) -> ValueEv {
        match id {
            TAB_VALUE | TAB_AGGREGATES => self.aggregates = id == TAB_AGGREGATES,
            CLOSE => self.open = false,
            APPLY => return self.apply(),
            SET_NULL => {
                if let Some((r, c, _)) = self.of.take() {
                    return ValueEv::Apply(r, c, None);
                }
            }
            TEXT => {
                let at = self.offset_at(app, x, y);
                let f = &mut self.field;
                match clicks {
                    2 => {
                        let word = |c: char| c.is_alphanumeric() || c == '_';
                        f.anchor = f.text[..at].char_indices().rev().take_while(|(_, c)| word(*c)).last().map_or(at, |(i, _)| i);
                        f.caret = at + f.text[at..].chars().take_while(|c| word(*c)).map(char::len_utf8).sum::<usize>();
                    }
                    3 => {
                        f.anchor = f.text[..at].rfind('\n').map_or(0, |i| i + 1);
                        f.caret = f.text[at..].find('\n').map_or(f.text.len(), |i| at + i);
                    }
                    _ => {
                        f.caret = at;
                        if !crate::win::input::mods().shift {
                            f.anchor = at;
                        }
                    }
                }
            }
            _ => return ValueEv::Ignored,
        }
        ValueEv::Used
    }

    fn apply(&mut self) -> ValueEv {
        if !self.dirty() {
            return ValueEv::Used;
        }
        let text = self.field.text.clone();
        match self.of.take() {
            Some((r, c, _)) => ValueEv::Apply(r, c, Some(text)),
            None => ValueEv::Used,
        }
    }

    fn offset_at(&self, app: &App, x: f32, y: f32) -> usize {
        let line = ((y - self.rect.y + self.scroll) / LINE_H).max(0.0) as usize;
        let Some(&(a, b)) = self.lines.get(line).or(self.lines.last()) else { return 0 };
        let mut best = a;
        for (i, c) in self.field.text[a..b].char_indices() {
            let left = app.gfx.measure(&self.field.text[a..a + i], Font::Code12);
            let w = if c.is_ascii() { self.char_w } else { app.gfx.measure(&c.to_string(), Font::Code12) };
            if x < self.rect.x + left + w / 2.0 {
                return a + i;
            }
            best = a + i + c.len_utf8();
        }
        best
    }

    pub fn drag(&mut self, app: &App, x: f32, y: f32) {
        self.field.caret = self.offset_at(app, x, y);
        self.follow = true;
    }

    pub fn wheel(&mut self, lines: f32) {
        self.scroll = (self.scroll + lines * LINE_H).max(0.0);
    }

    pub fn over(&self, x: f32, y: f32) -> bool {
        self.open && self.rect.contains(x, y)
    }

    pub fn key(&mut self, app: &App, vk: u16, m: &Mods, editable: bool) -> ValueEv {
        let key = VIRTUAL_KEY(vk);
        if self.aggregates {
            return ValueEv::Ignored;
        }
        if key == VK_RETURN && m.ctrl {
            return self.apply();
        }
        self.follow = true;
        if matches!(key, VK_UP | VK_DOWN) && !m.ctrl {
            let line = self.line_of(self.field.caret);
            let col = self.field.text[self.lines.get(line).map_or(0, |l| l.0)..self.field.caret].chars().count();
            let to = if key == VK_UP { line.checked_sub(1) } else { Some(line + 1).filter(|l| *l < self.lines.len()) };
            if let Some(&(a, b)) = to.and_then(|l| self.lines.get(l)) {
                self.field.caret = self.field.text[a..b].char_indices().nth(col).map_or(b, |(i, _)| a + i);
                if !m.shift {
                    self.field.anchor = self.field.caret;
                }
            }
            return ValueEv::Used;
        }
        let edits = matches!(key, VK_BACK | VK_DELETE | VK_RETURN | VK_TAB) || m.ctrl && matches!(key, VK_X | VK_V);
        if edits && !editable {
            return ValueEv::Used;
        }
        let used = self.field.key(vk, m, app.hwnd);
        self.edits += u64::from(edits);
        if used { ValueEv::Used } else { ValueEv::Ignored }
    }

    pub fn char(&mut self, ch: char, editable: bool) -> bool {
        if self.aggregates || !editable {
            return false;
        }
        self.edits += 1;
        self.follow = true;
        self.field.char(ch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_keeps_order_and_digits() {
        let s = r#"{"b":[1, 2.50],"a":{},"t":"x:{,\"y","n":12345678901234567890}"#;
        assert_eq!(pretty_json(s).unwrap(), "{\n  \"b\": [\n    1,\n    2.50\n  ],\n  \"a\": {},\n  \"t\": \"x:{,\\\"y\",\n  \"n\": 12345678901234567890\n}");
        assert!(pretty_json("{broken").is_none() && pretty_json("42").is_none());
    }

    #[test]
    fn wrapping() {
        let text = "hello brave world\n\nabcdefghijkl";
        let parts: Vec<&str> = wrap(text, 8).into_iter().map(|(a, b)| &text[a..b]).collect();
        assert_eq!(parts, ["hello ", "brave ", "world", "", "abcdefgh", "ijkl"]);
        // Never inside a character.
        let vi = "ửữựừứ ửữựừứửữựừứ";
        assert_eq!(wrap(vi, 8).into_iter().map(|(a, b)| &vi[a..b]).collect::<String>(), vi);
    }
}
