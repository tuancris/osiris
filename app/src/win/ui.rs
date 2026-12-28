//! Reusable widgets for panels and dialogs: text fields, buttons, check
//! boxes, combo boxes, tabs, list/tree rows and a data grid. They paint in
//! the Islands style and register a `Hit` the caller chooses.

use super::app::{App, Hit};
use super::dialog_focus::Kind;
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::sys;
use crate::icons::{self, Icon};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const ROW_H: f32 = 24.0;

// ------------------------------------------------------------ text field

/// A single- or multi-line text input. Offsets are byte indices on char boundaries.
#[derive(Clone, Default, Debug)]
pub struct TextField {
    pub text: String,
    pub caret: usize,
    pub anchor: usize,
    pub password: bool,
    pub large: bool,
    /// Shown in the editor's font.
    pub code: bool,
    pub multiline: bool,
    pub placeholder: String,
    pub search_icon:bool,
    /// Painted without its own box (the caller drew one).
    pub bare: bool,
    pub scroll_x: f32,
    pub scroll_y: f32,
    /// Visual rows of a multi-line field: byte ranges, wrapped at the width it was last painted.
    pub(super) rows: Vec<(usize, usize)>,
    /// (text hash, width) `rows` was laid out for.
    pub(super) rows_for: (u64, f32),
    /// Caret and text length of the last paint; the view follows the caret only when they change.
    pub(super) shown_at: (usize, usize),
}

fn text_hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// Breaks `text` into rows no wider than `width`: at line ends, else after the last space that
/// fits, else inside a word too long for a row (a URL or path). Every row but the last of a line
/// ends where the next one starts.
pub fn wrap_rows(text: &str, width: f32, measure: &dyn Fn(&str) -> f32) -> Vec<(usize, usize)> {
    let mut rows = Vec::new();
    let mut at = 0;
    for line in text.split('\n') {
        let end = at + line.len();
        let mut start = at;
        while start < end && measure(&text[start..end]) > width {
            let ends: Vec<usize> = text[start..end].char_indices().skip(1).map(|(i, _)| start + i).take(4096).collect();
            let fit = ends.partition_point(|&e| measure(&text[start..e]) <= width);
            let hard = ends.get(fit.max(1) - 1).copied().unwrap_or(end);
            // Trailing spaces may hang over the edge.
            let hang = text[hard..end].len() - text[hard..end].trim_start_matches(' ').len();
            let cut = if hang > 0 {
                hard + hang
            } else {
                text[start..hard].rfind([' ', '\t']).map(|i| start + i + 1).unwrap_or_else(|| {
                    // Not between a letter and its combining accent.
                    let mut h = hard;
                    while text[h..].starts_with(|c| ('\u{300}'..='\u{36f}').contains(&c)) && h > start {
                        h = text[..h].char_indices().next_back().map_or(start, |(i, _)| i);
                    }
                    if h > start { h } else { hard }
                })
            };
            if cut >= end {
                break;
            }
            rows.push((start, cut));
            start = cut;
        }
        rows.push((start, end));
        at = end + 1;
    }
    rows
}

impl TextField {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let n = text.len();
        Self { text, caret: n, anchor: n, ..Default::default() }
    }
    pub fn placeholder(mut self, p: &str) -> Self {
        self.placeholder = p.into();
        self
    }
    pub fn password(mut self) -> Self {
        self.password = true;
        self
    }
    fn font(&self) -> Font {
        if self.code { Font::Code12 } else if self.large { Font::Ui14 } else { Font::Ui13 }
    }
    pub fn multiline(mut self) -> Self {
        self.multiline = true;
        self
    }
    pub fn set(&mut self, s: impl Into<String>) {
        self.text = s.into();
        self.caret = self.text.len();
        self.anchor = self.caret;
    }
    pub fn take(&mut self) -> String {
        let s = std::mem::take(&mut self.text);
        self.caret = 0;
        self.anchor = 0;
        s
    }
    pub fn selection(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }
    fn prev(&self, i: usize) -> usize {
        self.text[..i].char_indices().next_back().map(|(k, _)| k).unwrap_or(0)
    }
    fn next(&self, i: usize) -> usize {
        self.text[i..].chars().next().map(|c| i + c.len_utf8()).unwrap_or(i)
    }
    fn word_left(&self, mut i: usize) -> usize {
        while i > 0 && !self.text[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_') {
            i = self.prev(i);
        }
        while i > 0 && self.text[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_') {
            i = self.prev(i);
        }
        i
    }
    fn word_right(&self, mut i: usize) -> usize {
        let n = self.text.len();
        while i < n && !self.text[i..].chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_') {
            i = self.next(i);
        }
        while i < n && self.text[i..].chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_') {
            i = self.next(i);
        }
        i
    }
    fn line_start(&self, i: usize) -> usize {
        self.text[..i].rfind('\n').map(|k| k + 1).unwrap_or(0)
    }
    fn line_end(&self, i: usize) -> usize {
        self.text[i..].find('\n').map(|k| i + k).unwrap_or(self.text.len())
    }
    pub fn insert(&mut self, s: &str) {
        let (a, b) = self.selection();
        let s: String = if self.multiline { s.replace("\r\n", "\n") } else { s.replace(['\r', '\n'], " ") };
        self.text.replace_range(a..b, &s);
        self.caret = a + s.len();
        self.anchor = self.caret;
    }
    fn mv(&mut self, to: usize, shift: bool) {
        self.caret = to;
        if !shift {
            self.anchor = to;
        }
    }
    /// Lays the text out for `width` (multi-line fields) and returns the number of rows.
    pub fn layout(&mut self, app: &App, width: f32) -> usize {
        let key = (text_hash(&self.text), width);
        if self.rows_for != key || self.rows.is_empty() {
            let font = self.font();
            self.rows = wrap_rows(&self.text, width.max(20.0), &|s| app.gfx.measure(s, font));
            self.rows_for = key;
        }
        self.rows.len()
    }
    /// The rows of the last paint, when they still belong to the text.
    fn laid_out(&self) -> Option<&[(usize, usize)]> {
        (!self.rows.is_empty() && self.rows_for.0 == text_hash(&self.text)).then_some(&self.rows[..])
    }
    fn row_at(rows: &[(usize, usize)], i: usize) -> usize {
        rows.partition_point(|r| r.0 <= i).max(1) - 1
    }
    /// Start and end of the visual row holding offset `i`.
    pub(super) fn row_bounds(&self, i: usize) -> (usize, usize) {
        let Some(rows) = self.laid_out() else { return (self.line_start(i), self.line_end(i)) };
        let k = Self::row_at(rows, i);
        let (s, e) = rows[k];
        // The end of a wrapped row is where the next one starts: stay before its last character.
        let wrapped = rows.get(k + 1).is_some_and(|n| n.0 == e);
        (s, if wrapped { self.prev(e) } else { e })
    }
    /// Scrolls a multi-line field painted `h` high; false when everything is visible.
    pub fn wheel(&mut self, lines: f32, h: f32) -> bool {
        let max = (self.rows.len() as f32 * 20.0 + 8.0 - h).max(0.0);
        self.scroll_y = (self.scroll_y + lines * 20.0).clamp(0.0, max);
        max > 0.0
    }
    /// Caret row and column (chars) for multi-line painting.
    pub fn caret_line_col(&self) -> (usize, usize) {
        if let Some(rows) = self.laid_out() {
            let k = Self::row_at(rows, self.caret);
            return (k, self.text[rows[k].0..self.caret].chars().count());
        }
        let before = &self.text[..self.caret];
        let line = before.matches('\n').count();
        let col = before[self.line_start(self.caret)..].chars().count();
        (line, col)
    }
    fn vertical(&mut self, down: bool, shift: bool) -> bool {
        let logical;
        let rows = match self.laid_out() {
            Some(r) => r,
            None => {
                logical = wrap_rows(&self.text, f32::MAX, &|_| 0.0);
                &logical[..]
            }
        };
        let k = Self::row_at(rows, self.caret);
        let to = if down { k + 1 } else { k.wrapping_sub(1) };
        let Some(&(start, _)) = rows.get(to) else { return false };
        let col = self.text[rows[k].0..self.caret].chars().count();
        let end = self.row_bounds(start).1;
        let mut p = start;
        for _ in 0..col {
            if p >= end {
                break;
            }
            p = self.next(p);
        }
        self.mv(p, shift);
        true
    }

    /// Editing keys. Enter is only consumed by multi-line fields (without Ctrl).
    pub fn key(&mut self, vk: u16, m: &Mods, hwnd: HWND) -> bool {
        let key = VIRTUAL_KEY(vk);
        let s = m.shift;
        match key {
            VK_LEFT if m.ctrl => self.mv(self.word_left(self.caret), s),
            VK_RIGHT if m.ctrl => self.mv(self.word_right(self.caret), s),
            VK_LEFT => {
                let (a, _) = self.selection();
                let to = if !s && self.caret != self.anchor { a } else { self.prev(self.caret) };
                self.mv(to, s)
            }
            VK_RIGHT => {
                let (_, b) = self.selection();
                let to = if !s && self.caret != self.anchor { b } else { self.next(self.caret) };
                self.mv(to, s)
            }
            VK_HOME if m.ctrl || !self.multiline => self.mv(0, s),
            VK_END if m.ctrl || !self.multiline => self.mv(self.text.len(), s),
            VK_HOME => self.mv(self.row_bounds(self.caret).0, s),
            VK_END => self.mv(self.row_bounds(self.caret).1, s),
            VK_UP | VK_DOWN if self.multiline => return self.vertical(key == VK_DOWN, s),
            VK_BACK => {
                if self.caret == self.anchor {
                    self.anchor = if m.ctrl { self.word_left(self.caret) } else { self.prev(self.caret) };
                }
                self.insert("");
            }
            VK_DELETE => {
                if self.caret == self.anchor {
                    self.anchor = if m.ctrl { self.word_right(self.caret) } else { self.next(self.caret) };
                }
                self.insert("");
            }
            VK_A if m.ctrl => {
                self.anchor = 0;
                self.caret = self.text.len();
            }
            VK_C | VK_INSERT if m.ctrl => {
                let (a, b) = self.selection();
                if a != b && !self.password {
                    sys::clipboard_set(hwnd, &self.text[a..b]);
                }
            }
            VK_X if m.ctrl => {
                let (a, b) = self.selection();
                if a != b && !self.password {
                    sys::clipboard_set(hwnd, &self.text[a..b]);
                    self.insert("");
                }
            }
            VK_V if m.ctrl => {
                if let Some(t) = sys::clipboard_get(hwnd) {
                    self.insert(&t);
                }
            }
            VK_RETURN if self.multiline && !m.ctrl => self.insert("\n"),
            VK_TAB if self.multiline && !m.ctrl && !m.shift => self.insert("    "),
            _ => return false,
        }
        true
    }

    pub fn char(&mut self, ch: char) -> bool {
        if ch.is_control() {
            return false;
        }
        let mut b = [0u8; 4];
        self.insert(ch.encode_utf8(&mut b));
        true
    }

    fn shown(&self) -> String {
        if self.password { "•".repeat(self.text.chars().count()) } else { self.text.clone() }
    }

    /// Byte offset for a click at `x` (relative to the text start) on a line.
    fn offset_in(&self, app: &App, line_start: usize, line_end: usize, x: f32, font: Font) -> usize {
        // Prefix widths are monotone for ordinary input. Avoid measuring every
        // prefix on each mouse move when selecting a long path or argument list.
        if x<=0. {return line_start;}
        let width=|end:usize| {
            let prefix=&self.text[line_start..end];
            if self.password { app.gfx.measure(&"•".repeat(prefix.chars().count()),font) }
            else { app.gfx.measure(prefix,font) }
        };
        let (mut lo,mut hi)=(line_start,line_end);
        while lo<hi {
            let mut p=lo+(hi-lo)/2;
            while !self.text.is_char_boundary(p) { p-=1; }
            let n=self.next(p);
            if x<(width(p)+width(n))*0.5 {hi=p;} else {lo=n;}
        }
        lo
    }

    /// Places the caret for a click in a field painted at `r`.
    pub fn click(&mut self, app: &App, r: R, x: f32, y: f32, shift: bool, clicks: u32) {
        let font = self.font();
        let (ls, le) = if self.multiline {
            let line = (((y - r.y - 4.0 + self.scroll_y) / 20.0).max(0.0)) as usize;
            match self.laid_out() {
                Some(rows) => self.row_bounds(rows[line.min(rows.len() - 1)].0),
                None => (0, self.line_end(0)),
            }
        } else {
            (0, self.text.len())
        };
        let p = self.offset_in(app, ls, le, x - r.x - if self.search_icon{29.}else if self.bare{2.}else{8.} + self.scroll_x, font);
        if clicks >= 3 {
            self.anchor = ls;
            self.caret = le;
        } else if clicks == 2 {
            self.anchor = self.word_left(self.next(p).min(self.text.len()));
            self.caret = self.word_right(p);
        } else {
            self.mv(p, shift);
        }
    }
}

// --------------------------------------------------------------- widgets

impl App {
    pub fn hover_is(&self, h: Hit) -> bool {
        self.hover == Some(h)
    }

    pub fn push_hit(&mut self, r: R, h: Hit) {
        self.hits.push((r, h));
    }

    /// A bordered text field. `focused` draws the accent border and the caret.
    pub fn ui_field(&mut self, f: &mut TextField, r: R, focused: bool, hit: Hit) {
        let t = self.theme;
        self.dialog_control(hit, r, if f.multiline { Kind::Multiline } else { Kind::Field });
        // While a button or check box of the dialog has the keyboard, no field shows a caret.
        let focused = focused && !(self.dlg.painting && self.dlg.focus.is_some());
        if focused && self.dlg.painting && let Hit::Dialog(id) = hit {
            self.dlg.field = Some(id);
        }
        if !f.bare {
            self.gfx.fill_round(r, 4.0, t.input_bg);
            self.gfx.stroke_round(r, 4.0, if focused { t.accent } else { t.tab_border_inactive }, if focused { 2.0 } else { 1.0 });
        }
        let font = f.font();
        let pad=if f.search_icon{
            self.gfx.icon(icons::SEARCH,t.dark,r.x+7.,r.y+(r.h-14.)/2.,14.);
            29.
        }else if f.bare{2.}else{8.};
        let inner = R::new(r.x + pad, r.y, r.w - pad-if f.bare{2.}else{8.}, r.h);
        self.gfx.clip(R::new(r.x + 2.0, r.y + 2.0, r.w - 4.0, r.h - 4.0));
        if f.text.is_empty() && !f.placeholder.is_empty() {
            self.gfx.text(&f.placeholder, if f.multiline { R::new(inner.x, r.y + 4.0, inner.w, 20.0) } else { inner }, font, t.fg_faint, Align::Left);
        }
        let shown = f.shown();
        let measure = |app: &App, s: &str| app.gfx.measure(s, font);
        if f.multiline {
            let lh = 20.0;
            // Room for the scroll bar, so that rows don't move when it appears.
            let count = f.layout(self, inner.w - 6.0);
            let (cl, _) = f.caret_line_col();
            let view = ((r.h - 8.0) / lh).floor().max(1.0);
            let at = (f.caret, f.text.len());
            if std::mem::replace(&mut f.shown_at, at) != at {
                if (cl as f32) * lh < f.scroll_y {
                    f.scroll_y = cl as f32 * lh;
                } else if (cl as f32 + 1.0) * lh > f.scroll_y + view * lh {
                    f.scroll_y = (cl as f32 + 1.0 - view) * lh;
                }
            }
            f.scroll_y = f.scroll_y.clamp(0.0, (count as f32 * lh + 8.0 - r.h).max(0.0));
            let (sa, sb) = f.selection();
            for (i, &(off, end)) in f.rows.iter().enumerate() {
                let line = &shown[off..end];
                let y = r.y + 4.0 + i as f32 * lh - f.scroll_y;
                if y > r.b() {
                    break;
                }
                if y + lh >= r.y {
                    if sa != sb && sa <= end && sb > off {
                        let a = sa.max(off) - off;
                        let b = sb.min(end) - off;
                        let xa = measure(self, &line[..a]);
                        let xb = measure(self, &line[..b]) + if sb > end { 4.0 } else { 0.0 };
                        self.gfx.fill(R::new(inner.x + xa, y + 1.0, xb - xa, lh - 2.0), t.selection);
                    }
                    self.gfx.text(line, R::new(inner.x, y, inner.w + 1000.0, lh), font, t.fg_strong, Align::Left);
                    if focused && self.caret_on && i == cl {
                        let cx = measure(self, &line[..f.caret - off]);
                        self.gfx.fill(R::new(inner.x + cx, y + 3.0, 1.0, lh - 6.0), t.caret);
                    }
                }
            }
            self.ui_vscroll(R::new(r.x, r.y + 2.0, r.w, r.h - 4.0), count as f32 * lh + 8.0 - 4.0, f.scroll_y, None);
        } else {
            let caret_x = measure(self, &shown[..shown_offset(f, f.caret)]);
            if caret_x - f.scroll_x > inner.w - 2.0 {
                f.scroll_x = caret_x - inner.w + 2.0;
            } else if caret_x < f.scroll_x {
                f.scroll_x = caret_x;
            }
            let x0 = inner.x - f.scroll_x;
            let (sa, sb) = f.selection();
            if sa != sb && focused {
                let xa = measure(self, &shown[..shown_offset(f, sa)]);
                let xb = measure(self, &shown[..shown_offset(f, sb)]);
                self.gfx.fill(R::new(x0 + xa, r.y + 5.0, xb - xa, r.h - 10.0), t.selection);
            }
            self.gfx.text(&shown, R::new(x0, r.y, inner.w + f.scroll_x + 2000.0, r.h), font, t.fg_strong, Align::Left);
            if focused && self.caret_on {
                self.gfx.fill(R::new(x0 + caret_x, r.y + 6.0, 1.0, r.h - 12.0), t.caret);
            }
        }
        self.gfx.unclip();
        self.push_hit(r, hit);
    }

    /// A push button; `primary` is the filled accent default button.
    pub fn ui_button(&mut self, r: R, label: &str, primary: bool, enabled: bool, hit: Hit) {
        let t = self.theme;
        let hot = enabled && self.hover_is(hit);
        if enabled {
            self.dialog_control(hit, r, if primary { Kind::Default } else { Kind::Button });
            self.dialog_ring(hit, r, 4.0);
        }
        if primary && enabled {
            self.gfx.fill_round(r, 4.0, if hot { (t.accent & 0xffffff00) | 0xe0 } else { t.accent });
            self.gfx.text(label, r, Font::Ui13, 0xffffffff, Align::Center);
        } else {
            if enabled {
                self.gfx.fill_round(r, 4.0, if hot { t.toolbar_hover } else { t.button_bg });
            }
            self.gfx.stroke_round(r, 4.0, if enabled { t.tab_border_inactive } else { t.border }, 1.0);
            self.gfx.text(label, r, Font::Ui13, if enabled { t.fg_strong } else { t.fg_faint }, Align::Center);
        }
        if enabled {
            self.push_hit(r, hit);
        }
    }

    /// Width a button needs for `label`.
    pub fn button_w(&self, label: &str) -> f32 {
        (self.gfx.measure(label, Font::Ui13) + 32.0).max(72.0)
    }

    /// A check box with its label; returns the total width.
    pub fn ui_checkbox(&mut self, x: f32, y: f32, label: &str, checked: bool, hit: Hit) -> f32 {
        let t = self.theme;
        let b = R::new(x, y + 4.0, 16.0, 16.0);
        self.dialog_control(hit, b, Kind::Check);
        self.dialog_ring(hit, b, 3.0);
        if checked {
            self.gfx.fill_round(b, 3.0, t.accent);
            // A tick drawn with two strokes of small squares.
            for i in 0..4 {
                self.gfx.fill(R::new(b.x + 3.0 + i as f32, b.y + 7.0 + i as f32, 2.0, 2.0), 0xffffffff);
            }
            for i in 0..6 {
                self.gfx.fill(R::new(b.x + 6.0 + i as f32, b.y + 9.0 - i as f32, 2.0, 2.0), 0xffffffff);
            }
        } else {
            self.gfx.fill_round(b, 3.0, t.input_bg);
            self.gfx.stroke_round(b, 3.0, if self.hover_is(hit) { t.accent } else { t.fg_faint }, 1.0);
        }
        let lw = self.gfx.measure(label, Font::Ui13);
        self.gfx.text(label, R::new(x + 22.0, y, lw + 2.0, 24.0), Font::Ui13, t.fg_strong, Align::Left);
        let w = 22.0 + lw + 4.0;
        self.push_hit(R::new(x, y, w, 24.0), hit);
        w
    }

    /// A combo box face (open a menu on click with `open_menu_below`).
    pub fn ui_combo(&mut self, r: R, text: &str, hit: Hit) {
        let t = self.theme;
        self.dialog_control(hit, r, Kind::Combo);
        self.gfx.fill_round(r, 4.0, if self.hover_is(hit) { t.toolbar_hover } else { t.button_bg });
        let ring = self.dlg.ringed(hit);
        self.gfx.stroke_round(r, 4.0, if ring { t.accent } else { t.tab_border_inactive }, if ring { 2.0 } else { 1.0 });
        self.gfx.text(text, R::new(r.x + 8.0, r.y, r.w - 30.0, r.h), Font::Ui13, t.fg_strong, Align::Left);
        self.gfx.icon(icons::CHEVRON_DOWN, t.dark, r.r() - 22.0, r.y + (r.h - 16.0) / 2.0, 16.0);
        self.push_hit(r, hit);
    }

    /// A 24px toolbar icon button.
    pub fn ui_icon_button(&mut self, x: f32, y: f32, ic: Icon, hit: Hit, enabled: bool) {
        let t = self.theme;
        let r = R::new(x, y, 24.0, 24.0);
        if enabled && self.hover_is(hit) {
            self.gfx.fill_round(r, 4.0, if self.pressed == Some(hit) { t.toolbar_pressed } else { t.toolbar_hover });
        }
        self.gfx.icon(ic, t.dark, x + 4.0, y + 4.0, 16.0);
        if !enabled {
            // Dim a disabled icon by veiling it with the island colour.
            self.gfx.fill(r.inset(3.0, 3.0), (t.island & 0xffffff00) | 0x99);
        } else {
            self.push_hit(r, hit);
        }
    }

    /// Text tabs (like the Run/Terminal session tabs). Returns the strip's used width.
    pub fn ui_tabs(&mut self, x: f32, y: f32, labels: &[String], active: usize, hit: impl Fn(usize) -> Hit) -> f32 {
        let t = self.theme;
        let mut xx = x;
        for (i, l) in labels.iter().enumerate() {
            let w = self.gfx.measure(l, Font::Ui13) + 20.0;
            let r = R::new(xx, y, w, 26.0);
            if i == active {
                self.gfx.fill_round(r, 4.0, t.stripe_selected);
            } else if self.hover_is(hit(i)) {
                self.gfx.fill_round(r, 4.0, t.toolbar_hover);
            }
            self.gfx.text(l, r, Font::Ui13, t.fg_strong, Align::Center);
            self.push_hit(r, hit(i));
            xx += w + 4.0;
        }
        xx - x
    }

    /// A list/tree row background (selected rows use the focused colour when `focused`).
    pub fn ui_row_bg(&mut self, r: R, selected: bool, focused: bool, hit: Hit) {
        let t = self.theme;
        if selected {
            self.gfx.fill_round(r, 4.0, if focused && self.active_window { t.tree_selected } else { t.tree_selected_inactive });
        } else if self.hover_is(hit) {
            self.gfx.fill_round(r, 4.0, t.tree_hover);
        }
        self.push_hit(r, hit);
    }

    /// A tree row: chevron (if `expandable`), icon, label and a muted suffix.
    #[allow(clippy::too_many_arguments)]
    pub fn ui_tree_row(&mut self, r: R, depth: usize, expandable: bool, expanded: bool, ic: Option<Icon>, label: &str, suffix: &str, selected: bool, focused: bool, hit: Hit) {
        let t = self.theme;
        self.ui_row_bg(r, selected, focused, hit);
        let mut x = r.x + 6.0 + depth as f32 * crate::win::shell::tree_step();
        if expandable {
            self.gfx.icon(if expanded { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, x, r.y + (r.h - 16.0) / 2.0, 16.0);
        }
        x += 18.0;
        if let Some(ic) = ic {
            self.gfx.icon(ic, t.dark, x, r.y + (r.h - 16.0) / 2.0, 16.0);
            x += 20.0;
        }
        let lw = self.gfx.measure(label, Font::Ui13);
        self.gfx.text(label, R::new(x, r.y, (r.r() - x - 4.0).max(0.0), r.h), Font::Ui13, t.fg_strong, Align::Left);
        if !suffix.is_empty() {
            let sx = x + lw + 8.0;
            if sx < r.r() - 8.0 {
                self.gfx.text(suffix, R::new(sx, r.y, r.r() - sx - 4.0, r.h), Font::Ui13, t.fg_muted, Align::Left);
            }
        }
    }

    /// The chevron's x range for a tree row painted with `ui_tree_row`.
    pub fn tree_chevron_hit(r: R, depth: usize, x: f32) -> bool {
        let cx = r.x + 6.0 + depth as f32 * crate::win::shell::tree_step();
        x >= cx - 2.0 && x < cx + 18.0
    }

    /// Centered muted text, optionally with link-styled actions below it.
    pub fn ui_empty(&mut self, r: R, text: &str, links: &[(&str, Hit)]) {
        let t = self.theme;
        let cy = r.y + r.h / 2.0 - if links.is_empty() { 10.0 } else { 22.0 };
        let text = &super::settings::shortcut_text(text);
        self.gfx.text(text, R::new(r.x + 8.0, cy, r.w - 16.0, 20.0), Font::Ui13, t.fg_muted, Align::Center);
        if links.is_empty() {
            return;
        }
        let gap = 16.0;
        let links: Vec<_> = links.iter().map(|(l, h)| (super::settings::shortcut_text(l), *h)).collect();
        let widths: Vec<f32> = links.iter().map(|(l, _)| self.gfx.measure(l, Font::Ui13)).collect();
        let total: f32 = widths.iter().sum::<f32>() + gap * (links.len() as f32 - 1.0);
        let mut x = r.x + (r.w - total) / 2.0;
        for ((l, h), w) in links.iter().zip(widths) {
            let lr = R::new(x, cy + 24.0, w, 20.0);
            self.gfx.text(l, lr, Font::Ui13, t.link, Align::Left);
            if self.hover_is(*h) {
                self.gfx.fill(R::new(lr.x, lr.b() - 3.0, w, 1.0), t.link);
            }
            self.push_hit(lr, *h);
            x += w + gap;
        }
    }

    /// A label in a form (left column).
    pub fn ui_label(&mut self, r: R, text: &str) {
        self.gfx.text(text, r, Font::Ui13, self.theme.fg_strong, Align::Left);
    }

    /// A thin vertical scrollbar thumb; returns nothing, purely visual unless `hit` is given.
    pub fn ui_vscroll(&mut self, r: R, content: f32, scroll: f32, hit: Option<Hit>) {
        if content <= r.h {
            return;
        }
        let th = (r.h * r.h / content).max(24.0);
        let ty = r.y + (r.h - th) * (scroll / (content - r.h)).clamp(0.0, 1.0);
        let hot = hit.is_some_and(|h| self.hover_is(h));
        let w = if hot { 8.0 } else { 6.0 };
        self.gfx.fill_round(R::new(r.r() - w - 3.0, ty, w, th), w / 2.0, if hot { self.theme.scrollbar_thumb_hover } else { self.theme.scrollbar_thumb });
        if let Some(h) = hit {
            self.push_hit(R::new(r.r() - 12.0, r.y, 12.0, r.h), h);
        }
    }

    /// Paints a data grid. `cell(row, col)` returns the text (None = NULL).
    pub fn ui_grid(&mut self, r: R, g: &mut Grid, headers: &[String], rows: usize, cell: &dyn Fn(usize, usize) -> Option<String>, hit: Hit) {
        let t = self.theme;
        g.body = r;
        while g.col_w.len() < headers.len() {
            let i = g.col_w.len();
            let mut w = self.gfx.measure(&headers[i], Font::Ui13Bold) + 28.0;
            if let Some(n) = g.notes.get(i) { w += self.gfx.measure(n, Font::Ui12) + 6.0; }
            for row in 0..rows.min(50) {
                if let Some(s) = cell(row, i) {
                    w = w.max(self.gfx.measure(&s.chars().take(60).collect::<String>(), Font::Code12) + 16.0);
                }
            }
            g.col_w.push(w.clamp(60.0, 360.0));
        }
        let num_w = if g.labels.is_empty() { self.gfx.measure(&rows.max(1).to_string(), Font::Code12) } else { g.labels.iter().map(|l| self.gfx.measure(l, Font::Code12)).fold(0.0, f32::max).min(220.0) };
        let num_w = (num_w + 16.0).max(36.0);
        g.num_w = num_w;
        let head_h = 26.0;
        let rh = ROW_H;
        let content_w: f32 = g.col_w.iter().take(headers.len()).sum::<f32>() + num_w;
        let content_h = rows as f32 * rh + head_h;
        g.scroll_x = g.scroll_x.clamp(0.0, (content_w - r.w + 12.0).max(0.0));
        g.scroll_y = g.scroll_y.clamp(0.0, (content_h - r.h + 12.0).max(0.0));
        self.gfx.clip(r);
        // Header.
        self.gfx.fill(R::new(r.x, r.y, r.w, head_h), t.elev);
        let first = (g.scroll_y / rh) as usize;
        let visible = (r.h / rh) as usize + 2;
        // Scrolled cells must not run over the row labels, nor rows over the header.
        self.gfx.clip(R::new(r.x + num_w, r.y, (r.w - num_w).max(0.0), r.h));
        let mut x = r.x + num_w - g.scroll_x;
        for (c, h) in headers.iter().enumerate() {
            let w = g.col_w[c];
            if x + w > r.x && x < r.r() {
                self.gfx.text(h, R::new(x + 8.0, r.y, w - 12.0, head_h), Font::Ui13Bold, t.fg_strong, Align::Left);
                if let Some(n) = g.notes.get(c) {
                    let hw = self.gfx.measure(h, Font::Ui13Bold) + 6.0;
                    self.gfx.text(n, R::new(x + 8.0 + hw, r.y, (w - 12.0 - hw).max(0.0), head_h), Font::Ui12, t.fg_faint, Align::Left);
                }
                self.gfx.fill(R::new(x + w - 1.0, r.y + 4.0, 1.0, head_h - 8.0), t.border);
            }
            x += w;
        }
        self.gfx.unclip();
        self.gfx.fill(R::new(r.x, r.y + head_h - 1.0, r.w, 1.0), t.border);
        self.gfx.clip(R::new(r.x, r.y + head_h, r.w, (r.h - head_h).max(0.0)));
        // Rows.
        for row in first..(first + visible).min(rows) {
            let y = r.y + head_h + row as f32 * rh - g.scroll_y;
            if g.sel_row == Some(row) {
                self.gfx.fill(R::new(r.x, y, r.w, rh), t.tree_selected_inactive);
            } else if row % 2 == 1 {
                self.gfx.fill(R::new(r.x, y, r.w, rh), if t.dark { 0xffffff06 } else { 0x0000000a });
            }
            match g.labels.get(row) {
                Some(l) => self.gfx.text(l, R::new(r.x + 8.0, y, num_w - 12.0, rh), Font::Code12, t.fg_muted, Align::Left),
                None => self.gfx.text(&(row + 1).to_string(), R::new(r.x, y, num_w - 8.0, rh), Font::Code12, t.line_number, Align::Right),
            }
            self.gfx.clip(R::new(r.x + num_w, r.y, (r.w - num_w).max(0.0), r.h));
            let mut x = r.x + num_w - g.scroll_x;
            for c in 0..headers.len() {
                let w = g.col_w[c];
                if x + w > r.x + num_w && x < r.r() {
                    if g.sel_row == Some(row) && g.sel_col == Some(c) {
                        self.gfx.stroke_round(R::new(x, y, w, rh), 2.0, t.accent, 1.5);
                    }
                    match cell(row, c) {
                        Some(s) => {
                            let s: String = s.chars().take(500).map(|c| if c == '\n' || c == '\r' { '↵' } else { c }).collect();
                            self.gfx.text(&s, R::new(x + 8.0, y, w - 12.0, rh), Font::Code12, t.fg_editor, Align::Left);
                        }
                        None => self.gfx.text("<null>", R::new(x + 8.0, y, w - 12.0, rh), Font::Code12, t.fg_faint, Align::Left),
                    }
                }
                x += w;
            }
            self.gfx.unclip();
        }
        self.gfx.unclip();
        self.gfx.unclip();
        self.gfx.fill(R::new(r.x + num_w - 1.0, r.y, 1.0, r.h.min(content_h)), t.border);
        self.ui_vscroll(R::new(r.x, r.y + head_h, r.w, r.h - head_h), content_h - head_h, g.scroll_y, None);
        self.push_hit(r, hit);
    }
}

fn shown_offset(f: &TextField, byte: usize) -> usize {
    if f.password { "•".len() * f.text[..byte].chars().count() } else { byte }
}

/// Scroll and selection state of a [`App::ui_grid`].
#[derive(Default, Clone, Debug)]
pub struct Grid {
    pub col_w: Vec<f32>,
    pub scroll_x: f32,
    pub scroll_y: f32,
    pub sel_row: Option<usize>,
    pub sel_col: Option<usize>,
    pub body: R,
    /// Row labels instead of row numbers.
    pub labels: Vec<String>,
    /// A small note after each header (a column's type).
    pub notes: Vec<String>,
    num_w: f32,
}

impl Grid {
    /// (row, col) under a point, from the last paint.
    pub fn cell_at(&self, _app: &App, rows: usize, x: f32, y: f32) -> Option<(usize, usize)> {
        let (r, num_w) = (self.body, self.num_w);
        if y < r.y + 26.0 {
            return None;
        }
        let row = ((y - r.y - 26.0 + self.scroll_y) / ROW_H) as usize;
        if row >= rows {
            return None;
        }
        let mut cx = r.x + num_w - self.scroll_x;
        for (c, w) in self.col_w.iter().enumerate() {
            if x >= cx && x < cx + w {
                return Some((row, c));
            }
            cx += w;
        }
        Some((row, usize::MAX))
    }

    /// Width of all columns with the labels, from the last paint.
    pub fn content_w(&self) -> f32 {
        self.num_w + self.col_w.iter().sum::<f32>()
    }

    pub fn reset(&mut self) {
        *self = Grid::default();
    }

    pub fn wheel(&mut self, lines: f32, horizontal: bool) {
        if horizontal {
            self.scroll_x = (self.scroll_x + lines * 40.0).max(0.0);
        } else {
            self.scroll_y = (self.scroll_y + lines * ROW_H).max(0.0);
        }
    }
}


#[cfg(test)]
mod wrap_tests {
    use super::*;

    /// Every character is 10 wide.
    fn rows(s: &str, chars: usize) -> Vec<&str> {
        let r = wrap_rows(s, chars as f32 * 10.0, &|t| t.chars().count() as f32 * 10.0);
        r.into_iter().map(|(a, b)| &s[a..b]).collect()
    }

    #[test]
    fn wraps_words_long_words_and_keeps_every_character() {
        assert_eq!(rows("", 5), [""]);
        assert_eq!(rows("ab cd ef", 5), ["ab cd ", "ef"]);
        assert_eq!(rows("sửa lỗi giao diện", 8), ["sửa lỗi ", "giao ", "diện"]);
        assert_eq!(rows("abcdefghijkl", 5), ["abcde", "fghij", "kl"]);
        assert_eq!(rows("a\n\nb c", 1), ["a", "", "b ", "c"]);
        assert_eq!(rows("ab    ", 3), ["ab    "]);
        // A combining accent stays with its letter.
        assert_eq!(rows("abe\u{301}d", 3), ["ab", "e\u{301}d"]);
        let long = "x".repeat(10_000);
        assert_eq!(rows(&long, 50).concat(), long);
    }

    #[test]
    fn caret_moves_by_visual_rows() {
        let mut f = TextField::new("ab cd ef").multiline();
        f.rows = wrap_rows(&f.text, 50.0, &|t| t.len() as f32 * 10.0);
        f.rows_for = (text_hash(&f.text), 50.0);
        assert_eq!(f.caret_line_col(), (1, 2));
        assert!(f.vertical(false, false));
        assert_eq!(f.caret, 2);
        let (none, m) = (HWND::default(), Mods { ctrl: false, shift: false, alt: false });
        assert!(f.key(VK_END.0, &m, none));
        assert_eq!(f.caret, 5);
        assert!(!f.vertical(false, false));
        assert!(f.vertical(true, false));
        assert_eq!(f.caret, 8);
        assert!(f.key(VK_HOME.0, &m, none));
        assert_eq!(f.caret, 6);
    }
}
