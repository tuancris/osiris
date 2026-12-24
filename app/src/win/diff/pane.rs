//! One text pane of the diff viewer, the merge editor and the change popup: a document with
//! syntax colours, change bands, folded unchanged fragments, a caret and a selection.

use super::algo::VRow;
use crate::model::{
    editor::{Document, EditKind},
    highlight::{Highlights, languages},
};
use crate::win::{
    app::{App, Hit},
    gfx::{Align, Font, R, wide},
    input::Mods,
    paint::hit_x,
    vcs::blame::{self, Blame},
};
use ide_core::LanguageId;
use std::{path::Path, rc::Rc};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// `--diff-*` of OpenIDEA's Islands Dark / Light: modified, inserted, deleted, conflict.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tint {
    Modified,
    Inserted,
    Deleted,
    Conflict,
}

impl Tint {
    pub fn color(self, dark: bool) -> u32 {
        match (self, dark) {
            (Tint::Modified, true) => 0x385570ff,
            (Tint::Inserted, true) => 0x294436ff,
            (Tint::Deleted, true) => 0x484a4aff,
            (Tint::Conflict, true) => 0x45302bff,
            (Tint::Modified, false) => 0xc2d8f2ff,
            (Tint::Inserted, false) => 0xbee6beff,
            (Tint::Deleted, false) => 0xd6d6d6ff,
            (Tint::Conflict, false) => 0xffd5ccff,
        }
    }
    /// The marks on the scrollbar.
    pub fn stripe(self, dark: bool) -> u32 {
        match (self, dark) {
            (Tint::Modified, true) => 0x43698dff,
            (Tint::Inserted, true) => 0x447152ff,
            (Tint::Deleted, true) => 0x656e76ff,
            (Tint::Conflict, true) => 0x8f5247ff,
            (Tint::Modified, false) => 0xb6d2f2ff,
            (Tint::Inserted, false) => 0xaadeaaff,
            (Tint::Deleted, false) => 0xc8c8c8ff,
            (Tint::Conflict, false) => 0xffc8bdff,
        }
    }
}

pub type Words = Rc<Vec<Vec<(u32, u32)>>>;

/// A changed stretch of lines `l0..l1`; an empty one is a line between two rows.
#[derive(Clone)]
pub struct Band {
    pub l0: usize,
    pub l1: usize,
    pub tint: Tint,
    /// Changed words per line of the stretch: its lines are then painted lighter than the words.
    pub words: Option<Words>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Ignored,
    Used,
    /// The text changed.
    Edited,
}

pub struct Pane {
    pub doc: Document,
    hl: Highlights,
    lang: LanguageId,
    pub rows: Vec<VRow>,
    row_of: Vec<u32>,
    /// First visible row and the horizontal offset in DIPs.
    pub top: f32,
    pub x: f32,
    pub editable: bool,
    /// No line numbers.
    bare: bool,
    /// Replaces the line numbers: old and new line of every line (unified viewer).
    pub numbers: Option<Vec<(Option<u32>, Option<u32>)>>,
    /// The text area (without the gutter) and the whole pane, as last painted.
    pub text_r: R,
    pub area: R,
    thumb: (f32, f32, f32),
    hthumb: (f32, f32, f32),
    /// Git annotations beside the line numbers; the hit of a line's is `blame_hit + line`.
    pub blame: Option<Box<Blame>>,
    pub blame_hit: u32,
}

/// Space beside the line numbers for the buttons of a change.
pub const OPS: f32 = 18.0;

impl Pane {
    pub fn new(path: &Path, text: &str, editable: bool) -> Self {
        let doc = Document::from_text(Some(path.to_path_buf()), text);
        let lang = languages().detect(path, text.lines().next());
        let mut p = Self {
            doc,
            hl: Highlights::default(),
            lang,
            rows: vec![],
            row_of: vec![],
            top: 0.0,
            x: 0.0,
            editable,
            bare: false,
            numbers: None,
            text_r: R::default(),
            area: R::default(),
            thumb: Default::default(),
            hthumb: Default::default(),
            blame: None,
            blame_hit: u32::MAX,
        };
        p.color();
        p.plain_rows();
        p
    }

    /// Recomputes the syntax colours after the text changed.
    pub fn color(&mut self) {
        self.hl = if self.doc.rope.len_bytes() > 2 * 1024 * 1024 {
            Highlights { version: self.doc.version, ..Default::default() }
        } else {
            Highlights::compute(&self.lang, &self.doc.rope, self.doc.version)
        };
    }

    /// Takes the colours of `line` from another pane (the unified viewer's lines come from both).
    pub fn color_from(&mut self, map: impl Iterator<Item = (usize, bool)>, l: &Pane, r: &Pane) {
        self.hl.lines = map.map(|(n, right)| if right { r } else { l }.hl.lines.get(n).cloned().unwrap_or_default()).collect();
    }

    pub fn plain_rows(&mut self) {
        self.set_rows((0..self.doc.line_count()).map(Ok).collect());
    }

    pub fn set_rows(&mut self, rows: Vec<VRow>) {
        self.row_of = vec![0; self.doc.line_count()];
        for (i, r) in rows.iter().enumerate() {
            let (a, n) = match *r {
                Ok(l) => (l, 1),
                Err((l, n)) => (l, n),
            };
            for l in a..(a + n).min(self.row_of.len()) {
                self.row_of[l] = i as u32;
            }
        }
        self.rows = rows;
    }

    /// The row where `line` starts; the end of the rows for the line after the last one.
    pub fn row(&self, line: usize) -> f32 {
        self.row_of.get(line).map_or(self.rows.len() as f32, |r| *r as f32)
    }

    pub fn view_rows(&self, app: &App) -> f32 {
        (self.area.h / app.gfx.line_h).max(1.0)
    }

    pub fn max_top(&self, view: f32) -> f32 {
        let n = self.rows.len() as f32;
        if n <= view { 0.0 } else { n - view + 2.0 }
    }

    fn y(&self, app: &App, row: f32) -> f32 {
        self.area.y + (row - self.top) * app.gfx.line_h
    }

    /// The top and bottom of lines `l0..l1` on screen.
    pub fn span_y(&self, app: &App, l0: usize, l1: usize) -> (f32, f32) {
        (self.y(app, self.row(l0)), self.y(app, self.row(l1)))
    }

    fn content_w(&mut self, app: &App) -> f32 {
        (self.doc.longest_line_cells(4) + 2) as f32 * app.gfx.char_w
    }

    pub fn max_x(&mut self, app: &App) -> f32 {
        (self.content_w(app) - self.text_r.w).max(0.0)
    }

    pub fn gutter_w(&self, app: &App, ops: bool) -> f32 {
        if self.bare {
            return 0.0;
        }
        let digits = self.doc.line_count().to_string().len().max(2) as f32 * app.gfx.char_w * 12.0 / 13.0 + 14.0;
        (if self.numbers.is_some() { 2.0 * digits } else { digits }) + if ops { OPS } else { 0.0 } + self.blame.as_ref().map_or(0.0, |b| b.width())
    }

    /// Paints the pane into `area`. `mirror`: the gutter is on the right, as on the left side of
    /// a diff. Its hits are `hit` (text) and `fold + row` (folded fragments).
    #[allow(clippy::too_many_arguments)]
    pub fn paint(&mut self, app: &mut App, area: R, mirror: bool, ops: bool, bands: &[Band], focused: bool, hit: u32, fold: u32) {
        let t = app.theme;
        let lh = app.gfx.line_h;
        self.area = area;
        if let Some(b) = &mut self.blame {
            b.follow(&self.doc.rope, self.doc.version);
            b.arrange(&app.gfx, t.dark);
        }
        let hot_commit = match app.hover {
            Some(Hit::Dialog(id)) if self.blame.is_some() && id >= self.blame_hit => self.blame.as_ref().and_then(|b| b.commit((id - self.blame_hit) as usize)).map(|c| c.id),
            _ => None,
        };
        let gw = self.gutter_w(app, ops);
        let gutter = R::new(if mirror { area.r() - gw } else { area.x }, area.y, gw, area.h);
        self.text_r = R::new(if mirror { area.x } else { area.x + gw }, area.y, (area.w - gw).max(1.0), area.h);
        let view = self.view_rows(app);
        self.top = self.top.clamp(0.0, self.max_top(view));
        self.x = self.x.clamp(0.0, self.max_x(app));
        app.gfx.fill(area, t.island);
        app.hit(area, Hit::Dialog(hit));
        app.gfx.clip(area);
        let (caret_line, caret_col) = self.doc.line_col(self.doc.caret);
        let caret_row = self.row(caret_line);
        if focused && !self.doc.has_selection() {
            app.gfx.fill(R::new(area.x, self.y(app, caret_row), area.w, lh), t.current_line);
        }
        let last = self.top + view + 1.0;
        for b in bands {
            let (r0, r1) = (self.row(b.l0), self.row(b.l1));
            if r1 < self.top - 1.0 || r0 > last {
                continue;
            }
            let c = b.tint.color(t.dark);
            let (y0, y1) = (self.y(app, r0), self.y(app, r1));
            if b.l0 == b.l1 {
                app.gfx.fill(R::new(area.x, y0 - 1.0, area.w, 2.0), c);
            } else {
                // `--diff-*` behind the words, a lighter shade of it behind the rest of the lines.
                let line = if b.words.is_some() { (c & 0xffffff00) | if t.dark { 0x80 } else { 0x73 } } else { c };
                app.gfx.fill(R::new(area.x, y0, area.w, y1 - y0), line);
            }
        }
        let (sel_a, sel_b) = self.doc.selection();
        let nx = if ops && mirror { gutter.x + OPS } else { gutter.x };
        let bw = self.blame.as_ref().map_or(0.0, |b| b.width());
        let bx = nx;
        let nx = nx + bw;
        let nw = gw - bw - if ops { OPS } else { 0.0 };
        let x0 = self.text_r.x + 6.0 - self.x;
        for row in self.top as usize..self.rows.len().min(last.ceil() as usize) {
            let y = self.y(app, row as f32);
            let line = match self.rows[row] {
                Ok(l) => l,
                Err((_, n)) => {
                    let r = R::new(area.x, y, area.w, lh);
                    let h = Hit::Dialog(fold + row as u32);
                    let hot = app.hover_is(h);
                    if hot {
                        app.gfx.fill(r, t.tree_hover);
                    }
                    let c = if hot { t.fg_secondary } else { t.fg_faint };
                    let m = y + lh / 2.0;
                    let mut x = area.x;
                    while x < area.r() {
                        app.gfx.segment(x, m + 2.0, x + 5.0, m - 2.0, c);
                        app.gfx.segment(x + 5.0, m - 2.0, x + 10.0, m + 2.0, c);
                        x += 10.0;
                    }
                    if hot {
                        let s = format!("{n} unchanged lines");
                        let w = app.gfx.measure(&s, Font::Ui12) + 16.0;
                        let p = R::new(self.text_r.x + 24.0, y + 1.0, w, lh - 2.0);
                        app.gfx.fill_round(p, 4.0, t.tooltip);
                        app.gfx.text(&s, p, Font::Ui12, t.fg, Align::Center);
                    }
                    app.hit(r, h);
                    continue;
                }
            };
            if let Some(b) = &self.blame {
                blame::paint_row(app, b, line, bx, y, hot_commit.as_deref());
                if b.commit(line).is_some() {
                    app.hit(R::new(bx, y, bw, lh), Hit::Dialog(self.blame_hit + line as u32));
                }
            }
            // The usual gray is lost on the color of a change.
            let banded = bands.iter().any(|b| b.l0 <= line && line < b.l1);
            let num = if banded || line == caret_line && focused { t.line_number_current } else { t.line_number };
            match &self.numbers {
                None if self.bare => {}
                None => app.gfx.text(&(line + 1).to_string(), R::new(nx, y, nw - 6.0, lh), Font::Code12, num, Align::Right),
                Some(v) => {
                    let (a, b) = v.get(line).copied().unwrap_or_default();
                    for (i, n) in [a, b].into_iter().enumerate() {
                        if let Some(n) = n {
                            app.gfx.text(&(n + 1).to_string(), R::new(nx + i as f32 * nw / 2.0, y, nw / 2.0 - 6.0, lh), Font::Code12, num, Align::Right);
                        }
                    }
                }
            }
            let text = self.doc.line_text(line);
            let Some(layout) = app.gfx.layout(&wide(&text), Font::Code, lh) else { continue };
            let to16 = |col: u32| -> u32 { text.chars().take(col as usize).map(|c| c.len_utf16() as u32).sum() };
            app.gfx.clip(self.text_r);
            for b in bands.iter().filter(|b| b.l0 <= line && line < b.l1) {
                for &(a, z) in b.words.iter().flat_map(|w| w.get(line - b.l0)).flatten() {
                    let (xa, xb) = (hit_x(&layout, to16(a)).0, hit_x(&layout, to16(z)).0);
                    app.gfx.fill(R::new(x0 + xa, y, (xb - xa).max(2.0), lh), b.tint.color(t.dark));
                }
            }
            for s in self.hl.lines.get(line).into_iter().flatten() {
                let (a, b) = (to16(s.start), to16(s.end));
                if b > a {
                    app.gfx.color_range(&layout, a, b - a, t.syntax(s.kind));
                }
            }
            let ls = self.doc.rope.line_to_char(line);
            let le = ls + text.chars().count();
            if sel_a != sel_b && sel_a <= le && sel_b >= ls {
                let xa = hit_x(&layout, to16((sel_a.max(ls) - ls) as u32)).0;
                let mut xb = hit_x(&layout, to16((sel_b.min(le) - ls) as u32)).0;
                if sel_b > le {
                    xb += app.gfx.char_w * 0.6;
                }
                app.gfx.fill(R::new(x0 + xa, y, (xb - xa).max(0.0), lh), if focused { t.selection } else { t.selection_inactive });
            }
            app.gfx.draw_layout(&layout, x0, y, t.fg_editor);
            if focused && line == caret_line && app.caret_on {
                let cx = x0 + hit_x(&layout, to16(caret_col as u32)).0;
                app.gfx.fill(R::new(cx.round(), y + 2.0, 2.0, lh - 4.0), t.caret);
            }
            app.gfx.unclip();
        }
        let edge = if mirror { gutter.x } else { gutter.r() - 1.0 };
        if !self.bare {
            app.gfx.fill(R::new(edge, area.y, 1.0, area.h), t.indent_guide);
        }
        app.gfx.unclip();
    }

    /// Text without line numbers or a caret.
    pub fn paint_plain(&mut self, app: &mut App, area: R, hit: u32) {
        self.bare = true;
        self.paint(app, area, false, false, &[], false, hit, u32::MAX / 2);
    }

    /// The scrollbar at the right edge, with the changes marked on it.
    pub fn paint_vbar(&mut self, app: &mut App, bands: &[Band], hit: u32) {
        let t = app.theme;
        let (r, n) = (self.area, self.rows.len().max(1) as f32);
        let view = self.view_rows(app);
        let max = self.max_top(view);
        for b in bands {
            let (y0, y1) = (r.y + self.row(b.l0) / n * r.h, r.y + self.row(b.l1) / n * r.h);
            app.gfx.fill(R::new(r.r() - 5.0, y0.min(r.b() - 2.0), 5.0, (y1 - y0).max(2.0)), b.tint.stripe(t.dark));
        }
        self.thumb = (0.0, 0.0, max);
        if max <= 0.0 {
            return;
        }
        let th = (r.h * view / (n + 2.0)).clamp(24.0, r.h * 0.95);
        let y = r.y + (r.h - th) * (self.top / max);
        self.thumb = (y, th, max);
        let hot = app.hover_is(Hit::Dialog(hit));
        let w = if hot { 8.0 } else { 6.0 };
        app.gfx.fill_round(R::new(r.r() - w - 3.0, y, w, th), w / 2.0, if hot { t.scrollbar_thumb_hover } else { t.scrollbar_thumb });
        app.hit(R::new(r.r() - 12.0, r.y, 12.0, r.h), Hit::Dialog(hit));
    }

    pub fn paint_hbar(&mut self, app: &mut App, hit: u32) {
        let max = self.max_x(app);
        let r = self.text_r;
        self.hthumb = (0.0, 0.0, max);
        if max <= 0.0 || r.w < 40.0 {
            return;
        }
        let w = (r.w * r.w / (r.w + max)).clamp(24.0, r.w - 1.0);
        let x = r.x + self.x / max * (r.w - w);
        self.hthumb = (x, w, max);
        let t = app.theme;
        let track = R::new(r.x, r.b() - 11.0, r.w, 11.0);
        app.gfx.fill_round(R::new(x, r.b() - 9.0, w, 7.0), 3.5, if app.hover_is(Hit::Dialog(hit)) { t.scrollbar_thumb_hover } else { t.scrollbar_thumb });
        app.hit(track, Hit::Dialog(hit));
    }

    /// Where the pointer holds the vertical thumb; a press beside it moves it there first.
    pub fn grab(&mut self, y: f32) -> f32 {
        let (ty, th, _) = self.thumb;
        if (ty..ty + th).contains(&y) { y - ty } else { th / 2.0 }
    }
    pub fn drag_vbar(&mut self, y: f32, grab: f32) {
        let (_, th, max) = self.thumb;
        self.top = ((y - grab - self.area.y) / (self.area.h - th).max(1.0) * max).clamp(0.0, max);
    }
    pub fn hgrab(&mut self, x: f32) -> f32 {
        let (tx, tw, _) = self.hthumb;
        if (tx..tx + tw).contains(&x) { x - tx } else { tw / 2.0 }
    }
    pub fn drag_hbar(&mut self, x: f32, grab: f32) {
        let (_, tw, max) = self.hthumb;
        self.x = ((x - grab - self.text_r.x) / (self.text_r.w - tw).max(1.0) * max).clamp(0.0, max);
    }

    /// The document position under a point.
    pub fn pos_at(&self, app: &App, x: f32, y: f32) -> usize {
        let lh = app.gfx.line_h;
        let row = ((y - self.area.y) / lh + self.top).max(0.0) as usize;
        let line = match self.rows.get(row) {
            Some(Ok(l)) => *l,
            Some(Err((l, _))) => return self.doc.pos(*l, 0),
            None => return self.doc.rope.len_chars(),
        };
        let text = self.doc.line_text(line);
        let Some(layout) = app.gfx.layout(&wide(&text), Font::Code, lh) else { return self.doc.pos(line, 0) };
        let want = x - (self.text_r.x + 6.0 - self.x);
        let (mut u, mut prev) = (0u32, 0.0f32);
        for (i, c) in text.chars().enumerate() {
            u += c.len_utf16() as u32;
            let next = hit_x(&layout, u).0;
            if want < (prev + next) / 2.0 {
                return self.doc.pos(line, i);
            }
            prev = next;
        }
        self.doc.pos(line, usize::MAX)
    }

    pub fn press(&mut self, app: &App, x: f32, y: f32, clicks: u32, extend: bool) {
        let p = self.pos_at(app, x, y);
        match clicks {
            2 => self.doc.select_word_at(p),
            3.. => self.doc.select_line_at(self.doc.rope.char_to_line(p)),
            _ => {
                self.doc.caret = p;
                if !extend {
                    self.doc.anchor = p;
                }
                self.doc.goal_col = None;
            }
        }
    }

    /// Extends the selection to the pointer, scrolling once it leaves the pane.
    pub fn drag(&mut self, app: &App, x: f32, y: f32) {
        if y < self.area.y {
            self.top -= 1.0;
        } else if y > self.area.b() {
            self.top += 1.0;
        }
        if x < self.text_r.x {
            self.x -= app.gfx.char_w * 2.0;
        } else if x > self.text_r.r() {
            self.x += app.gfx.char_w * 2.0;
        }
        self.top = self.top.clamp(0.0, self.max_top(self.view_rows(app)));
        self.x = self.x.max(0.0);
        self.doc.caret = self.pos_at(app, x.clamp(self.text_r.x, self.text_r.r()), y.clamp(self.area.y, self.area.b() - 1.0));
    }

    /// Puts the caret at the start of `line`.
    pub fn caret_to(&mut self, line: usize) {
        let p = self.doc.pos(line, 0);
        self.doc.caret = p;
        self.doc.anchor = p;
        self.doc.goal_col = None;
    }

    pub fn caret_line(&self) -> usize {
        self.doc.line_col(self.doc.caret).0
    }

    pub fn reveal_caret(&mut self, app: &App) {
        let view = self.view_rows(app);
        let (line, col) = self.doc.line_col(self.doc.caret);
        let row = self.row(line);
        self.top = self.top.max(row + 2.0 - view).min(row).max(0.0);
        let x = col as f32 * app.gfx.char_w;
        if x < self.x {
            self.x = (x - 40.0).max(0.0);
        } else if x > self.x + self.text_r.w - 40.0 {
            self.x = x - self.text_r.w + 60.0;
        }
    }

    pub fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> Outcome {
        let d = &mut self.doc;
        let page = (self.area.h / app.gfx.line_h) as isize - 1;
        let before = d.version;
        match (m.ctrl, m.alt, VIRTUAL_KEY(vk)) {
            (false, false, VK_LEFT) => d.move_horizontal(-1, m.shift),
            (false, false, VK_RIGHT) => d.move_horizontal(1, m.shift),
            (true, false, VK_LEFT) => d.move_word(false, m.shift),
            (true, false, VK_RIGHT) => d.move_word(true, m.shift),
            (false, false, VK_UP) => d.move_vertical(-1, m.shift),
            (false, false, VK_DOWN) => d.move_vertical(1, m.shift),
            (false, false, VK_PRIOR) => d.move_vertical(-page, m.shift),
            (false, false, VK_NEXT) => d.move_vertical(page, m.shift),
            (false, false, VK_HOME) => d.home(m.shift),
            (false, false, VK_END) => d.end(m.shift),
            (true, false, VK_HOME) => d.doc_start(m.shift),
            (true, false, VK_END) => d.doc_end(m.shift),
            (true, false, VK_A) => d.select_all(),
            (true, false, VK_C | VK_INSERT) | (true, false, VK_X) if !d.has_selection() && !self.editable => return Outcome::Used,
            (true, false, VK_C | VK_INSERT) => {
                let s = if d.has_selection() { d.selected_text() } else { format!("{}\n", d.line_text(d.line_col(d.caret).0)) };
                crate::win::sys::clipboard_set(app.hwnd, &s);
                return Outcome::Used;
            }
            _ if !self.editable => return Outcome::Ignored,
            (true, false, VK_X) => {
                if d.has_selection() {
                    crate::win::sys::clipboard_set(app.hwnd, &d.selected_text());
                    d.delete();
                } else {
                    crate::win::sys::clipboard_set(app.hwnd, &format!("{}\n", d.line_text(d.line_col(d.caret).0)));
                    d.delete_line();
                }
            }
            (true, false, VK_V) | (false, false, VK_INSERT) if m.ctrl || m.shift => {
                if let Some(s) = crate::win::sys::clipboard_get(app.hwnd) {
                    d.insert(&s.replace("\r\n", "\n"), EditKind::Other);
                }
            }
            (true, false, VK_Z) if m.shift => d.redo(),
            (true, false, VK_Z) => d.undo(),
            (true, false, VK_Y) => d.delete_line(),
            (true, false, VK_D) => d.duplicate(),
            (true, false, VK_BACK) => d.delete_word_left(),
            (true, false, VK_DELETE) => d.delete_word_right(),
            (false, false, VK_BACK) => d.backspace(),
            (false, false, VK_DELETE) => d.delete(),
            (false, false, VK_RETURN) => d.newline(),
            (false, false, VK_TAB) if m.shift => d.unindent(),
            (false, false, VK_TAB) => d.indent_or_tab(),
            _ => return Outcome::Ignored,
        }
        if self.doc.version != before {
            self.plain_rows();
            Outcome::Edited
        } else {
            self.unfold_caret();
            self.reveal_caret(app);
            Outcome::Used
        }
    }

    pub fn char(&mut self, ch: char) -> bool {
        if !self.editable || ch.is_control() {
            return false;
        }
        self.doc.type_char(ch);
        self.plain_rows();
        true
    }

    /// The caret skips over a folded fragment instead of hiding in it.
    fn unfold_caret(&mut self) {
        let line = self.caret_line();
        if let Some(Err((a, n))) = self.rows.get(self.row(line) as usize).copied() {
            // Which way the caret came from: the nearer edge is the one it passed.
            let to = if line - a < n / 2 { a + n } else { a.saturating_sub(1) };
            let col = self.doc.goal_col.unwrap_or(0);
            let p = self.doc.pos(to, col);
            if !self.doc.has_selection() {
                self.doc.anchor = p;
            }
            self.doc.caret = p;
        }
    }
}

/// The band between two panes joining `l` (y range at its left edge) to `r`, as IDEA curves it.
pub fn ribbon(app: &App, x: f32, w: f32, l: (f32, f32), r: (f32, f32), color: u32) {
    let n = w.round() as i32;
    for i in 0..n {
        let u = (i as f32 + 0.5) / n as f32;
        let s = u * u * (3.0 - 2.0 * u);
        let (y0, y1) = (l.0 + (r.0 - l.0) * s, l.1 + (r.1 - l.1) * s);
        let (y0, y1) = if y1 - y0 < 2.0 { ((y0 + y1) / 2.0 - 1.0, (y0 + y1) / 2.0 + 1.0) } else { (y0, y1) };
        app.gfx.fill(R::new(x + i as f32, y0, 1.0, y1 - y0), color);
    }
}

/// Scroll positions of a pair: the row at a third of the view stays level on both sides.
pub fn follow(chunks: &[super::algo::Chunk], top: f32, view: f32, left_to_right: bool) -> f32 {
    let anchor = top.min(view / 3.0);
    super::algo::map_line(chunks, top + anchor, left_to_right) - anchor
}
