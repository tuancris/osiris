//! The navigation and search popups: Find in Files, Recent Files, Switcher, Recent Locations,
//! File Structure and the parts they share (a movable/resizable shell, the search field with
//! its inline buttons, highlighted code rows and the file preview).

pub(super) mod recent;
pub(super) mod commands;
pub(super) mod files;
pub(super) mod everywhere;
pub(super) mod structure;
#[cfg(all(test, windows))]
pub(in crate::win) mod tests;
#[cfg(all(test, windows))]
mod flow_tests;

use super::app::{App, Hit};
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::ui::TextField;
use crate::icons::{self, Icon};
use crate::model::highlight::{Highlights, Span, languages};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// The gold used for matches in result lists (dark text on it in both themes).
pub const MATCH_BG: u32 = 0xba9752ff;
pub const MATCH_FG: u32 = 0x1e1f22ff;

/// Same id as the Run Configurations corner so the resize cursor applies.
pub const CORNER: u32 = super::runconfigs::CORNER;

/// Position and size of a popup the user can move by its header and resize by its corner.
/// The size is remembered under `key`.
pub struct Shell {
    pub r: R,
    key: &'static str,
    min: (f32, f32),
    grab: Option<(f32, f32, R, bool)>,
    changed: bool,
}

impl Shell {
    /// Centred horizontally, `top` below the window's top edge.
    pub fn new(a: &App, key: &'static str, size: (f32, f32), min: (f32, f32), top: f32) -> Self {
        let saved = crate::state::get(key).and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))
        });
        let (w, h) = saved.unwrap_or(size);
        let w = w.max(min.0).min(a.width - 40.0);
        let h = h.max(min.1).min(a.height - top - 20.0).min(a.height - 60.0);
        Self { r: R::new(((a.width - w) / 2.0).round().max(1.0), top.max(1.0), w, h), key, min, grab: None, changed: false }
    }
    pub fn press(&mut self, x: f32, y: f32, resize: bool) {
        self.grab = Some((x, y, self.r, resize));
    }
    pub fn release(&mut self) {
        self.grab = None;
    }
    /// True when the drag moved or resized the popup.
    pub fn drag(&mut self, a: &App, x: f32, y: f32) -> bool {
        let Some((gx, gy, r, resize)) = self.grab else { return false };
        let (dx, dy) = (x - gx, y - gy);
        if resize {
            self.r.w = (r.w + dx).clamp(self.min.0, (a.width - r.x - 4.0).max(self.min.0));
            self.r.h = (r.h + dy).clamp(self.min.1, (a.height - r.y - 4.0).max(self.min.1));
            self.changed = true;
        } else {
            self.r.x = (r.x + dx).clamp(1.0, (a.width - r.w).max(1.0));
            self.r.y = (r.y + dy).clamp(1.0, (a.height - r.h).max(1.0));
        }
        true
    }
    pub fn grip(&self, a: &mut App, r: R) {
        for k in [4.0f32, 8.0, 12.0] {
            a.gfx.segment(r.r() - 3.0 - k, r.b() - 3.0, r.r() - 3.0, r.b() - 3.0 - k, a.theme.fg_faint);
        }
        a.push_hit(R::new(r.r() - 16.0, r.b() - 16.0, 16.0, 16.0), Hit::Dialog(CORNER));
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        if self.changed {
            crate::state::set(self.key, &format!("{}x{}", self.r.w.round(), self.r.h.round()));
        }
    }
}

/// Selection and pixel scroll of a list of fixed-height rows.
#[derive(Default)]
pub struct List {
    pub sel: usize,
    pub scroll: f32,
    pub view: R,
    pub row_h: f32,
}

impl List {
    pub fn page(&self) -> usize {
        ((self.view.h / self.row_h.max(1.0)) as usize).saturating_sub(1).max(1)
    }
    pub fn select(&mut self, i: usize, n: usize) {
        self.sel = i.min(n.saturating_sub(1));
        self.reveal();
    }
    pub fn reveal(&mut self) {
        let y = self.sel as f32 * self.row_h;
        if y < self.scroll {
            self.scroll = y;
        } else if y + self.row_h > self.scroll + self.view.h {
            self.scroll = y + self.row_h - self.view.h;
        }
    }
    /// Up/Down (wrapping), PageUp/PageDown. True when the key was one of them.
    pub fn key(&mut self, vk: u16, n: usize) -> bool {
        let to = match VIRTUAL_KEY(vk) {
            VK_UP if n > 0 => (self.sel + n - 1) % n,
            VK_DOWN if n > 0 => (self.sel + 1) % n,
            VK_PRIOR => self.sel.saturating_sub(self.page()),
            VK_NEXT => self.sel + self.page(),
            VK_UP | VK_DOWN => 0,
            _ => return false,
        };
        self.select(to, n);
        true
    }
    pub fn wheel(&mut self, lines: f32, n: usize) {
        self.scroll = (self.scroll + lines * self.row_h).clamp(0.0, self.max(n));
    }
    fn max(&self, n: usize) -> f32 {
        (n as f32 * self.row_h - self.view.h).max(0.0)
    }
    /// The rows to paint with their rectangles.
    pub fn visible(&mut self, view: R, row_h: f32, n: usize) -> Vec<(usize, R)> {
        let first = self.view.h == 0.0;
        self.view = view;
        self.row_h = row_h;
        if first {
            self.reveal();
        }
        self.scroll = self.scroll.clamp(0.0, self.max(n));
        let from = (self.scroll / row_h) as usize;
        let to = (from + (view.h / row_h) as usize + 2).min(n);
        (from..to).map(|i| (i, R::new(view.x, view.y + i as f32 * row_h - self.scroll, view.w, row_h))).collect()
    }
}

/// An inline toggle or button at the right end of a search field.
pub struct Inline {
    pub id: u32,
    pub icon: Icon,
    pub on: bool,
}

impl Inline {
    pub fn new(id: u32, icon: Icon, on: bool) -> Self {
        Self { id, icon, on }
    }
}

/// The search field of the popups: magnifier with a history arrow, the text, a clear button and
/// inline toggles. Returns the text rectangle to pass to [`TextField::click`].
#[allow(clippy::too_many_arguments)]
pub fn search_field(a: &mut App, f: &mut TextField, r: R, focused: bool, wrap: &dyn Fn(u32) -> Hit, id: u32, history: Option<u32>, clear: Option<u32>, buttons: &[Inline]) -> R {
    let t = a.theme;
    a.gfx.fill_round(r, 4.0, t.input_bg);
    a.gfx.stroke_round(r, 4.0, if focused { t.accent } else { t.tab_border_inactive }, if focused { 2.0 } else { 1.0 });
    search_field_plain(a, f, r, focused, wrap, id, history, clear, buttons)
}

/// [`search_field`] without the box around it.
#[allow(clippy::too_many_arguments)]
pub fn search_field_plain(a: &mut App, f: &mut TextField, r: R, focused: bool, wrap: &dyn Fn(u32) -> Hit, id: u32, history: Option<u32>, clear: Option<u32>, buttons: &[Inline]) -> R {
    let t = a.theme;
    let top = r.y + (r.h.min(32.0) - 24.0) / 2.0;
    let mut left = r.x + 5.0;
    if let Some(h) = history {
        let b = R::new(left, top + 1.0, 22.0, 22.0);
        if a.hover_is(wrap(h)) {
            a.gfx.fill_round(b, 4.0, t.toolbar_hover);
        }
        a.gfx.icon(icons::SEARCH_HISTORY, t.dark, left + 3.0, top + 4.0, 16.0);
        a.push_hit(b, wrap(h));
        left += 21.0;
    }
    let mut right = r.r() - 4.0;
    for b in buttons.iter().rev() {
        right -= 22.0;
        let br = R::new(right, top + 1.0, 22.0, 22.0);
        inline_button(a, br, b, wrap(b.id));
    }
    if !buttons.is_empty() {
        right -= 4.0;
    }
    if let Some(c) = clear.filter(|_| !f.text.is_empty()) {
        right -= 22.0;
        let br = R::new(right, top + 1.0, 22.0, 22.0);
        if a.hover_is(wrap(c)) {
            a.gfx.fill_round(br, 4.0, t.toolbar_hover);
        }
        a.gfx.icon(icons::CLOSE, t.dark, br.x + 5.0, br.y + 5.0, 12.0);
        a.push_hit(br, wrap(c));
    }
    f.bare = true;
    f.multiline = f.text.contains('\n');
    let text = if f.multiline { R::new(left, r.y + 2.0, right - left, r.h - 4.0) } else { R::new(left, r.y, right - left, r.h) };
    a.ui_field(f, text, focused, wrap(id));
    // The field reaches under the buttons it does not cover; keep the buttons on top.
    text
}

pub fn inline_button(a: &mut App, r: R, b: &Inline, hit: Hit) {
    let t = a.theme;
    if b.on {
        a.gfx.fill_round(r, 4.0, (t.accent & 0xffff_ff00) | 0x60);
    } else if a.hover_is(hit) {
        a.gfx.fill_round(r, 4.0, t.toolbar_hover);
    }
    a.gfx.icon(b.icon, t.dark, r.x + (r.w - 16.0) / 2.0, r.y + (r.h - 16.0) / 2.0, 16.0);
    a.push_hit(r, hit);
}

/// Height of a search field for its text (it grows with line breaks, as in IDEA).
pub fn field_h(f: &TextField) -> f32 {
    30.0 + 20.0 * f.text.matches('\n').count().min(4) as f32
}

/// A label with one underlined mnemonic letter (`&` before it), e.g. `In &Project`.
pub fn mnemonic(a: &App, label: &str, x: f32, r: R, font: Font, color: u32) -> f32 {
    let (before, after) = label.split_once('&').unwrap_or((label, ""));
    let plain = format!("{before}{after}");
    let w = a.gfx.measure(&plain, font);
    a.gfx.text(&plain, R::new(x, r.y, w + 4.0, r.h), font, color, Align::Left);
    if let Some(c) = after.chars().next() {
        let bx = a.gfx.measure(before, font);
        let cw = a.gfx.measure(&c.to_string(), font);
        a.gfx.fill(R::new(x + bx, r.y + r.h / 2.0 + 7.0, cw, 1.0), color);
    }
    w
}

/// One line of highlighted code. `marks` are byte ranges of `text` drawn as search matches.
#[allow(clippy::too_many_arguments)]
pub fn code_line(a: &App, text: &str, spans: &[Span], marks: &[(usize, usize)], x: f32, r: R, font: Font, mark_bg: u32, mark_fg: Option<u32>) {
    let t = a.theme;
    let shown: String = text.trim_end().chars().take(600).map(|c| if c.is_control() && c != '\t' { ' ' } else { c }).collect();
    for &(s, e) in marks {
        let (s, e) = (floor(&shown, s), floor(&shown, e));
        if s < e {
            let (xa, xb) = (a.gfx.measure(&shown[..s], font), a.gfx.measure(&shown[..e], font));
            a.gfx.fill_round(R::new(x + xa - 1.0, r.y + 2.0, xb - xa + 2.0, r.h - 4.0), 3.0, mark_bg);
        }
    }
    let wide = super::gfx::wide(&shown);
    let Some(l) = a.gfx.layout(&wide, font, r.h) else { return };
    // Char column -> UTF-16 offset.
    let mut utf16 = Vec::with_capacity(shown.len() + 1);
    let mut n = 0u32;
    for c in shown.chars() {
        utf16.push(n);
        n += c.len_utf16() as u32;
    }
    utf16.push(n);
    let at = |i: u32| utf16[(i as usize).min(utf16.len() - 1)];
    for s in spans {
        let (b, e) = (at(s.start), at(s.end));
        if b < e {
            a.gfx.color_range(&l, b, e - b, t.syntax(s.kind));
        }
    }
    if let Some(fg) = mark_fg {
        for &(s, e) in marks {
            let (s, e) = (floor(&shown, s), floor(&shown, e));
            if s < e {
                let b = shown[..s].encode_utf16().count() as u32;
                a.gfx.color_range(&l, b, shown[s..e].encode_utf16().count() as u32, fg);
            }
        }
    }
    a.gfx.draw_layout(&l, x, r.y, t.fg_editor);
}

fn floor(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Syntax colours of single lines, cached by text. Only visible rows ask for them.
#[derive(Default)]
pub struct LineColors(HashMap<(PathBuf, String), Vec<Span>>);

impl LineColors {
    pub fn get(&mut self, path: &Path, text: &str) -> &[Span] {
        if self.0.len() > 2000 {
            self.0.clear();
        }
        self.0.entry((path.to_path_buf(), text.to_owned())).or_insert_with(|| {
            let lang = languages().detect(path, None);
            Highlights::compute(&lang, &ropey::Rope::from_str(text), 0).lines.into_iter().next().unwrap_or_default()
        })
    }
}

struct Loaded {
    path: PathBuf,
    rope: ropey::Rope,
    hl: Highlights,
}

/// A read-only view of a file, loaded and coloured on a background thread.
#[derive(Default)]
pub struct Preview {
    want: Option<PathBuf>,
    shown: Option<Loaded>,
    failed: bool,
    rx: Option<std::sync::mpsc::Receiver<Option<Loaded>>>,
    pub line: usize,
    reveal: bool,
    scroll: f32,
    view: R,
    grab: f32,
}

impl Preview {
    pub fn show(&mut self, a: &App, path: &Path, line: usize) {
        if self.want.as_deref() == Some(path) {
            if self.line != line {
                self.line = line;
                self.reveal = true;
            }
            return;
        }
        self.want = Some(path.to_path_buf());
        self.line = line;
        self.reveal = true;
        self.failed = false;
        let open = a.docs.iter().find(|d| d.doc.path.as_deref() == Some(path) && d.page.is_none()).map(|d| d.doc.rope.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        let (path, notify) = (path.to_path_buf(), a.notify());
        std::thread::spawn(move || {
            let small = std::fs::metadata(&path).map(|m| m.len() < 8 * 1024 * 1024).unwrap_or(false);
            let rope = open.or_else(|| small.then(|| crate::model::nav::search::read_text(&path)).flatten().map(|t| ropey::Rope::from_str(&t)));
            let loaded = rope.map(|rope| {
                let hl = if rope.len_bytes() < 1024 * 1024 {
                    let first = rope.line(0).to_string();
                    Highlights::compute(&languages().detect(&path, Some(&first)), &rope, 0)
                } else {
                    Highlights::default()
                };
                Loaded { path, rope, hl }
            });
            let _ = tx.send(loaded);
            notify();
        });
        self.rx = Some(rx);
    }
    /// Reloads the file (its text changed on disk or in the editor).
    pub fn reload(&mut self, a: &App) {
        if let Some(p) = self.want.take() {
            let line = self.line;
            let scroll = self.scroll;
            self.show(a, &p, line);
            self.reveal = false;
            self.scroll = scroll;
        }
    }
    pub fn poll(&mut self) {
        if let Some(r) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.failed = r.is_none();
            self.shown = r;
            self.rx = None;
        }
    }
    pub fn clear(&mut self) {
        *self = Self { view: self.view, ..Default::default() };
    }
    pub fn text(&self) -> Option<&ropey::Rope> {
        self.shown.as_ref().map(|l| &l.rope)
    }
    pub fn wheel(&mut self, a: &App, lines: f32) {
        self.reveal = false;
        self.scroll += lines * a.gfx.line_h;
    }
    pub fn line_at(&self, a: &App, y: f32) -> usize {
        ((y - self.view.y + self.scroll) / a.gfx.line_h).max(0.0) as usize
    }
    fn content_h(&self, lh: f32) -> f32 {
        self.text().map_or(0.0, |t| t.len_lines() as f32 * lh)
    }
    /// Mouse down on the scrollbar: takes the thumb, or brings it under the pointer.
    pub fn bar_press(&mut self, a: &App, y: f32) {
        let (h, c) = (self.view.h, self.content_h(a.gfx.line_h));
        self.grab = bar_grab(self.view, c, self.scroll, y);
        if c > h {
            self.bar_drag(a, y);
        }
    }
    pub fn bar_drag(&mut self, a: &App, y: f32) {
        self.reveal = false;
        self.scroll = bar_scroll(self.view, self.content_h(a.gfx.line_h), y, self.grab);
    }
    /// Paints the file; `re` marks matches in green.
    pub fn paint(&mut self, a: &mut App, r: R, re: Option<&regex::Regex>, hit: Hit) {
        self.paint_marked(a, r, &|_, text| re.map(|re| re.find_iter(text).filter(|m| m.start() < m.end()).map(|m| (m.start(), m.end())).collect()).unwrap_or_default(), hit, None);
    }
    /// Paints the file with the byte ranges `marks(line, text)` in green; `bar` makes the scrollbar draggable.
    pub fn paint_marked(&mut self, a: &mut App, r: R, marks: &dyn Fn(usize, &str) -> Vec<(usize, usize)>, hit: Hit, bar: Option<Hit>) {
        self.poll();
        let t = a.theme;
        self.view = r;
        a.gfx.fill(r, t.island);
        a.push_hit(r, hit);
        let Some(l) = &self.shown else {
            if self.failed {
                a.ui_empty(r, "Cannot preview this file", &[]);
            }
            return;
        };
        let lh = a.gfx.line_h;
        let n = l.rope.len_lines();
        if std::mem::take(&mut self.reveal) {
            let y = self.line as f32 * lh;
            if y < self.scroll || y + 2.0 * lh > self.scroll + r.h || self.want.as_ref() != Some(&l.path) || self.scroll == 0.0 {
                self.scroll = y - (r.h / 2.0 - lh);
            }
            self.reveal = self.rx.is_some();
        }
        self.scroll = self.scroll.clamp(0.0, (n as f32 * lh - r.h + lh).max(0.0));
        a.gfx.clip(r);
        let num_w = a.gfx.measure(&n.max(10).to_string(), Font::Code12) + 10.0;
        let from = (self.scroll / lh) as usize;
        for i in from..(from + (r.h / lh) as usize + 2).min(n) {
            let row = R::new(r.x, r.y + i as f32 * lh - self.scroll, r.w, lh);
            if i == self.line {
                a.gfx.fill(row, t.current_line);
            }
            a.gfx.text(&(i + 1).to_string(), R::new(r.x, row.y, num_w - 4.0, lh), Font::Code12, if i == self.line { t.line_number_current } else { t.line_number }, Align::Right);
            let line = l.rope.line(i);
            let text: String = line.chars().take(600).filter(|c| !matches!(c, '\r' | '\n')).collect();
            let marks = marks(i, &text);
            code_line(a, &text, l.hl.lines.get(i).map(Vec::as_slice).unwrap_or(&[]), &marks, r.x + num_w + 4.0, row, Font::Code, if t.dark { 0x2d543fff } else { 0xc6ebc6ff }, None);
        }
        a.gfx.fill(R::new(r.x + num_w, r.y, 1.0, r.h), t.border);
        a.gfx.unclip();
        a.ui_vscroll(r, n as f32 * lh, self.scroll, bar);
    }
}

/// Where in a [`App::ui_vscroll`] thumb (from its top) the pointer took it; its middle when it was outside.
pub fn bar_grab(r: R, content: f32, scroll: f32, y: f32) -> f32 {
    let th = (r.h * r.h / content.max(1.0)).max(24.0);
    let top = r.y + (r.h - th) * (scroll / (content - r.h).max(1.0)).clamp(0.0, 1.0);
    if (top..=top + th).contains(&y) { y - top } else { th / 2.0 }
}
/// The scroll offset that puts the thumb under the pointer.
pub fn bar_scroll(r: R, content: f32, y: f32, grab: f32) -> f32 {
    let th = (r.h * r.h / content.max(1.0)).max(24.0);
    let max = (content - r.h).max(0.0);
    (max * (y - grab - r.y) / (r.h - th).max(1.0)).clamp(0.0, max)
}

/// Paints `text` with the characters at `marks` (char indices) highlighted; returns its width.
pub fn fuzzy_text(a: &App, text: &str, marks: &[usize], r: R, font: Font, color: u32) -> f32 {
    let width = a.gfx.measure(text, font);
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0;
    a.gfx.clip(r);
    while i < marks.len() {
        let from = marks[i];
        let mut to = from;
        while i + 1 < marks.len() && marks[i + 1] == to + 1 {
            i += 1;
            to += 1;
        }
        i += 1;
        let Some(&(b, _)) = chars.get(from) else { break };
        let e = chars.get(to + 1).map(|c| c.0).unwrap_or(text.len());
        let (xa, xb) = (a.gfx.measure(&text[..b], font), a.gfx.measure(&text[..e], font));
        a.gfx.fill_round(R::new(r.x + xa, r.y + r.h / 2.0 - 9.0, xb - xa, 18.0), 2.0, MATCH_BG);
    }
    let wide = super::gfx::wide(text);
    if let Some(l) = a.gfx.layout(&wide, font, r.h) {
        for &m in marks {
            if let Some(&(b, c)) = chars.get(m) {
                a.gfx.color_range(&l, text[..b].encode_utf16().count() as u32, c.len_utf16() as u32, MATCH_FG);
            }
        }
        a.gfx.draw_layout(&l, r.x, r.y, color);
    }
    a.gfx.unclip();
    width
}

/// Contiguous match first (IDEA highlights the word you typed), else the fuzzy one.
pub fn match_marks(text: &str, query: &str) -> Option<Vec<usize>> {
    if query.is_empty() {
        return Some(Vec::new());
    }
    let low: Vec<char> = text.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
    let q: Vec<char> = query.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
    if let Some(at) = low.windows(q.len()).position(|w| w == q) {
        return Some((at..at + q.len()).collect());
    }
    super::runchooser::fuzzy_match(text, query)
}

/// Remembered searches, newest first (Alt+Down / the arrow beside the magnifier).
pub fn history(key: &str) -> Vec<String> {
    crate::state::get(key).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn remember(key: &str, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    let mut all = history(key);
    all.retain(|t| t != text);
    all.insert(0, text.to_owned());
    all.truncate(30);
    if let Ok(s) = serde_json::to_string(&all) {
        crate::state::set(key, &s);
    }
}

pub fn no_mods(m: &Mods) -> bool {
    !m.ctrl && !m.alt && !m.shift
}
pub fn alt_only(m: &Mods) -> bool {
    m.alt && !m.ctrl && !m.shift
}
pub fn ctrl_only(m: &Mods) -> bool {
    m.ctrl && !m.alt && !m.shift
}
