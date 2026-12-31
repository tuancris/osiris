//! A data grid for query results and table data: it paints only the visible rows and columns and
//! knows nothing of databases. Features: cell / row / column / range selection with the mouse and
//! the keyboard, header sorting, column resizing, in-place editing, pending-change colours and a
//! transposed view. The owner implements [`Rows`] and acts on the returned [`Ev`]s.

use crate::icons::{self, Icon};
use crate::win::app::{App, Hit};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::ui::TextField;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const ROW_H: f32 = 24.0;
pub const HEAD_H: f32 = 26.0;
/// Column width bounds of the first layout; the user may drag a column wider or down to `MIN_W`.
const MIN_W: f32 = 40.0;
const MAX_W: f32 = 360.0;
const TRANSPOSED_W: f32 = 220.0;

#[derive(Clone, Default, Debug)]
pub struct Head {
    pub name: String,
    /// The column's type, shown after the name in the transposed view and in the header's tooltip.
    pub note: String,
    pub icon: Option<Icon>,
    /// Right-aligned values.
    pub numeric: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RowState {
    #[default]
    Plain,
    Inserted,
    Deleted,
}

pub trait Rows {
    fn heads(&self) -> &[Head];
    fn len(&self) -> usize;
    /// `None` is NULL.
    fn cell(&self, row: usize, col: usize) -> Option<&str>;
    /// A cell of a new row that keeps the column's default.
    fn is_default(&self, _row: usize, _col: usize) -> bool {
        false
    }
    fn label(&self, row: usize) -> String {
        (row + 1).to_string()
    }
    fn state(&self, _row: usize) -> RowState {
        RowState::Plain
    }
    fn changed(&self, _row: usize, _col: usize) -> bool {
        false
    }
}

/// A rectangle of cells: the anchor and the lead (current) cell, in data coordinates.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Sel {
    pub r0: usize,
    pub c0: usize,
    pub r1: usize,
    pub c1: usize,
}

impl Sel {
    pub fn cell(r: usize, c: usize) -> Self {
        Self { r0: r, c0: c, r1: r, c1: c }
    }
    pub fn rows(&self) -> std::ops::RangeInclusive<usize> {
        self.r0.min(self.r1)..=self.r0.max(self.r1)
    }
    pub fn cols(&self) -> std::ops::RangeInclusive<usize> {
        self.c0.min(self.c1)..=self.c0.max(self.c1)
    }
    pub fn has(&self, r: usize, c: usize) -> bool {
        self.rows().contains(&r) && self.cols().contains(&c)
    }
    pub fn single(&self) -> bool {
        self.r0 == self.r1 && self.c0 == self.c1
    }
}

pub struct CellEdit {
    pub row: usize,
    pub col: usize,
    pub field: TextField,
    /// The value was NULL (or a default) and nothing was typed yet.
    untouched: Option<String>,
    rect: R,
}

/// Where the lead cell goes after an edit is committed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    Stay,
    Next,
    Previous,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Ev {
    /// The event is not the grid's.
    Ignored,
    Used,
    /// Double click, Enter or F2 on a cell.
    Edit(usize, usize),
    /// A character typed on a cell: it replaces the value.
    Type(usize, usize, char),
    /// An edit ended with a new value.
    Commit(usize, usize, String, Step),
    /// A click on a column header; `true` with Shift: adds to the sort keys.
    Sort(usize, bool),
    Copy,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Zone {
    Outside,
    Corner,
    /// Column header (row header in the transposed view).
    Head(usize),
    /// The right edge of a header.
    Edge(usize),
    Row(usize),
    Cell(usize, usize),
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Drag {
    #[default]
    None,
    Cells,
    Rows,
    Cols,
    Resize {
        col: usize,
        x0: f32,
        w0: f32,
    },
    Scroll {
        vertical: bool,
        grab: f32,
    },
}

#[derive(Default)]
pub struct Grid {
    pub sel: Option<Sel>,
    pub transposed: bool,
    /// Sorted columns in key order: (column, descending).
    pub sort: Vec<(usize, bool)>,
    pub edit: Option<CellEdit>,
    /// Text to mark in the cells (lower case); empty for none.
    pub find: String,
    pub scroll: (f32, f32),
    widths: Vec<f32>,
    transposed_w: f32,
    body: R,
    label_w: f32,
    content: (f32, f32),
    drag: Drag,
    /// Scroll the lead cell into view on the next paint, when sizes are known.
    reveal: bool,
    rows: usize,
    cols: usize,
}

fn one_line(s: &str) -> String {
    s.chars().take(300).map(|c| if c == '\n' { '↵' } else if c.is_control() { ' ' } else { c }).collect()
}

impl Grid {
    /// Other columns: forget the widths, the scroll position and the selection.
    pub fn reset(&mut self) {
        let transposed = self.transposed;
        *self = Self { transposed, ..Default::default() };
    }

    pub fn lead(&self) -> Option<(usize, usize)> {
        self.sel.map(|s| (s.r1, s.c1))
    }

    pub fn selected_rows(&self) -> Vec<usize> {
        self.sel.map(|s| s.rows().filter(|r| *r < self.rows).collect()).unwrap_or_default()
    }

    /// The columns were shown, hidden or moved: `from[i]` is the former place of column `i`.
    /// They keep their widths; new ones get theirs on the next paint.
    pub fn arrange(&mut self, from: &[Option<usize>]) {
        self.widths = from.iter().map(|f| f.and_then(|c| self.widths.get(c)).copied().unwrap_or(0.0)).collect();
        self.sel = None;
        self.edit = None;
    }

    pub fn select(&mut self, r: usize, c: usize) {
        self.sel = Some(Sel::cell(r, c));
        self.reveal = true;
    }

    pub fn select_rows(&mut self, from: usize, to: usize) {
        self.sel = Some(Sel { r0: from, c0: 0, r1: to, c1: self.cols.saturating_sub(1) });
        self.reveal = true;
    }

    /// Keeps the selection inside a grid that lost rows.
    pub fn clamp(&mut self, rows: usize, cols: usize) {
        (self.rows, self.cols) = (rows, cols);
        self.sel = self.sel.filter(|_| rows > 0 && cols > 0).map(|s| Sel {
            r0: s.r0.min(rows - 1),
            r1: s.r1.min(rows - 1),
            c0: s.c0.min(cols - 1),
            c1: s.c1.min(cols - 1),
        });
    }

    pub fn begin_edit(&mut self, r: usize, c: usize, value: Option<&str>) {
        let mut field = TextField::new(value.unwrap_or_default());
        field.anchor = 0;
        field.bare = true;
        self.sel = Some(Sel::cell(r, c));
        self.reveal = true;
        self.edit = Some(CellEdit { row: r, col: c, untouched: Some(field.text.clone()), field, rect: R::default() });
    }

    /// Starts an edit whose first character is `ch`.
    pub fn begin_typing(&mut self, r: usize, c: usize, ch: char) {
        self.begin_edit(r, c, None);
        if let Some(e) = &mut self.edit {
            e.untouched = None;
            e.field.char(ch);
        }
    }

    /// Ends the edit; the new text when it changed.
    pub fn commit(&mut self, step: Step) -> Ev {
        let Some(e) = self.edit.take() else { return Ev::Ignored };
        if e.untouched.as_deref() == Some(e.field.text.as_str()) {
            if step != Step::Stay {
                self.tab(step == Step::Previous);
            }
            return Ev::Used;
        }
        Ev::Commit(e.row, e.col, e.field.text, step)
    }

    fn width(&self, view_col: usize) -> f32 {
        if self.transposed { self.transposed_w } else { self.widths.get(view_col).copied().unwrap_or(100.0) }
    }

    /// Rows and columns as they are painted.
    fn view(&self) -> (usize, usize) {
        if self.transposed { (self.cols, self.rows) } else { (self.rows, self.cols) }
    }

    fn zone(&self, x: f32, y: f32) -> Zone {
        let b = self.body;
        if !b.contains(x, y) {
            return Zone::Outside;
        }
        let (vrows, vcols) = self.view();
        let col = || {
            let mut cx = b.x + self.label_w - self.scroll.0;
            let mut before = None;
            for c in 0..vcols {
                let w = self.width(c);
                if x < cx + w {
                    // The resize handle covers 3px on both sides of the edge.
                    if x < cx + 3.0 && before.is_some() {
                        return (before, true);
                    }
                    return (Some(c), x > cx + w - 4.0);
                }
                cx += w;
                before = Some(c);
            }
            (before.filter(|_| x < cx + 3.0), true)
        };
        let row = {
            let r = ((y - b.y - HEAD_H + self.scroll.1) / ROW_H).floor();
            (y >= b.y + HEAD_H && r >= 0.0 && (r as usize) < vrows).then_some(r as usize)
        };
        if y < b.y + HEAD_H {
            if x < b.x + self.label_w {
                return Zone::Corner;
            }
            return match col() {
                (Some(c), true) => Zone::Edge(c),
                (Some(c), false) => Zone::Head(c),
                _ => Zone::Outside,
            };
        }
        let Some(r) = row else { return Zone::Outside };
        if x < b.x + self.label_w {
            return Zone::Row(r);
        }
        // A click right on a column's edge belongs to the cell under it.
        let mut cx = b.x + self.label_w - self.scroll.0;
        for c in 0..vcols {
            cx += self.width(c);
            if x < cx {
                return if self.transposed { Zone::Cell(c, r) } else { Zone::Cell(r, c) };
            }
        }
        Zone::Outside
    }

    /// Whether the pointer is on a column's resize handle.
    pub fn resizing_at(&self, x: f32, y: f32) -> bool {
        matches!(self.drag, Drag::Resize { .. }) || matches!(self.zone(x, y), Zone::Edge(_))
    }

    /// Name and type of the header under the pointer, when they do not fit.
    pub fn head_at(&self, x: f32, y: f32) -> Option<usize> {
        match self.zone(x, y) {
            Zone::Head(c) if !self.transposed => Some(c),
            Zone::Row(c) if self.transposed => Some(c),
            _ => None,
        }
    }

    pub fn cell_at(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        match self.zone(x, y) {
            Zone::Cell(r, c) => Some((r, c)),
            _ => None,
        }
    }

    /// The painted rectangle of a cell (for popups anchored to it).
    pub fn cell_rect(&self, r: usize, c: usize) -> R {
        let (vr, vc) = if self.transposed { (c, r) } else { (r, c) };
        let x = self.body.x + self.label_w - self.scroll.0 + (0..vc).map(|c| self.width(c)).sum::<f32>();
        R::new(x, self.body.y + HEAD_H + vr as f32 * ROW_H - self.scroll.1, self.width(vc), ROW_H)
    }

    fn layout(&mut self, app: &App, data: &dyn Rows) {
        let heads = data.heads();
        (self.rows, self.cols) = (data.len(), heads.len());
        if self.transposed_w == 0.0 {
            self.transposed_w = TRANSPOSED_W;
        }
        if self.widths.len() != heads.len() {
            // Cells use a fixed-width font: count characters instead of measuring every value.
            let cw = app.gfx.measure("0", Font::Code12);
            self.widths = heads
                .iter()
                .enumerate()
                .map(|(c, h)| {
                    let head = app.gfx.measure(&h.name, Font::Ui13) + if h.icon.is_some() { 20.0 } else { 0.0 } + 28.0;
                    let chars = (0..data.len().min(50))
                        .map(|r| data.cell(r, c).map_or(6, |s| s.chars().take(60).count()))
                        .max()
                        .unwrap_or(0);
                    head.max(chars as f32 * cw + 16.0).clamp(60.0, MAX_W.max(head))
                })
                .collect();
        }
        if self.widths.contains(&0.0) {
            self.fit(app, data);
        }
        self.label_w = if self.transposed {
            heads
                .iter()
                .map(|h| {
                    app.gfx.measure(&h.name, Font::Ui13)
                        + if h.note.is_empty() { 0.0 } else { app.gfx.measure(&h.note, Font::Ui12) + 8.0 }
                })
                .fold(60.0, f32::max)
                .min(320.0)
                + 36.0
        } else {
            let last = data.len().saturating_sub(1);
            (app.gfx.measure(&data.label(last), Font::Code12).max(app.gfx.measure("000", Font::Code12)) + 14.0).round()
        };
        let (vrows, vcols) = self.view();
        let w = if self.transposed { vcols as f32 * self.transposed_w } else { self.widths.iter().sum() };
        self.content = (w, vrows as f32 * ROW_H);
    }

    fn viewport(&self) -> (f32, f32) {
        ((self.body.w - self.label_w).max(1.0), (self.body.h - HEAD_H).max(1.0))
    }

    fn clamp_scroll(&mut self) {
        let (vw, vh) = self.viewport();
        self.scroll.0 = self.scroll.0.clamp(0.0, (self.content.0 - vw + 14.0).max(0.0));
        self.scroll.1 = self.scroll.1.clamp(0.0, (self.content.1 - vh + 14.0).max(0.0));
    }

    fn reveal_lead(&mut self) {
        let Some((r, c)) = self.lead() else { return };
        let (vr, vc) = if self.transposed { (c, r) } else { (r, c) };
        let (vw, vh) = self.viewport();
        let x = (0..vc).map(|c| self.width(c)).sum::<f32>();
        let y = vr as f32 * ROW_H;
        if x < self.scroll.0 {
            self.scroll.0 = x;
        } else if x + self.width(vc) > self.scroll.0 + vw {
            self.scroll.0 = (x + self.width(vc) - vw).min(x);
        }
        if y < self.scroll.1 {
            self.scroll.1 = y;
        } else if y + ROW_H > self.scroll.1 + vh - 12.0 {
            self.scroll.1 = y + ROW_H - vh + 12.0;
        }
    }

    fn bars(&self) -> [Option<(R, R)>; 2] {
        let (vw, vh) = self.viewport();
        let b = self.body;
        let vertical = (self.content.1 > vh).then(|| {
            let track = R::new(b.r() - 11.0, b.y + HEAD_H, 11.0, vh);
            let len = (vh * vh / self.content.1).max(24.0).min(vh);
            let y = track.y + (vh - len) * (self.scroll.1 / (self.content.1 - vh + 14.0)).clamp(0.0, 1.0);
            (track, R::new(b.r() - 9.0, y, 6.0, len))
        });
        let horizontal = (self.content.0 > vw).then(|| {
            let track = R::new(b.x + self.label_w, b.b() - 11.0, vw, 11.0);
            let len = (vw * vw / self.content.0).max(24.0).min(vw);
            let x = track.x + (vw - len) * (self.scroll.0 / (self.content.0 - vw + 14.0)).clamp(0.0, 1.0);
            (track, R::new(x, b.b() - 9.0, len, 6.0))
        });
        [vertical, horizontal]
    }

    pub fn paint(&mut self, app: &mut App, r: R, data: &dyn Rows, focused: bool, hit: Hit) {
        self.body = r;
        self.layout(app, data);
        if std::mem::take(&mut self.reveal) {
            self.clamp_scroll();
            self.reveal_lead();
        }
        self.clamp_scroll();
        let t = app.theme;
        let heads = data.heads();
        let (vrows, vcols) = self.view();
        let fills = if t.dark { [0x385570ff, 0x294436ff, 0x484a4aff] } else { [0xc2d8f2ff, 0xbee6beff, 0xd6d6d6ff] };
        app.push_hit(r, hit);
        app.gfx.clip(r);
        // The columns in view: (view column, x, width).
        let mut cols = Vec::new();
        let mut x = r.x + self.label_w - self.scroll.0;
        for c in 0..vcols {
            let w = self.width(c);
            if x >= r.r() {
                break;
            }
            if x + w > r.x + self.label_w {
                cols.push((c, x, w));
            }
            x += w;
        }
        let right = cols.last().map_or(r.x + self.label_w, |(_, x, w)| x + w).min(r.r());
        let first = (self.scroll.1 / ROW_H) as usize;
        let last = (first + (r.h / ROW_H) as usize + 2).min(vrows);
        // Cells.
        app.gfx.clip(R::new(r.x + self.label_w, r.y + HEAD_H, (r.w - self.label_w).max(0.0), (r.h - HEAD_H).max(0.0)));
        for vr in first..last {
            let y = r.y + HEAD_H + vr as f32 * ROW_H - self.scroll.1;
            if self.sel.is_some_and(|s| if self.transposed { s.cols().contains(&vr) } else { s.rows().contains(&vr) }) {
                app.gfx.fill(R::new(r.x + self.label_w, y, right - r.x - self.label_w, ROW_H), t.current_line);
            }
            for &(vc, x, w) in &cols {
                let (row, col) = if self.transposed { (vc, vr) } else { (vr, vc) };
                let cr = R::new(x, y, w, ROW_H);
                let state = data.state(row);
                let changed = data.changed(row, col);
                let fill = match state {
                    RowState::Deleted => Some(fills[2]),
                    RowState::Inserted => Some(fills[1]),
                    RowState::Plain => changed.then_some(fills[0]),
                };
                if let Some(c) = fill {
                    app.gfx.fill(cr, c);
                }
                let value = data.cell(row, col);
                if !self.find.is_empty() && value.is_some_and(|v| v.to_lowercase().contains(&self.find)) {
                    app.gfx.fill(cr, t.search_result);
                }
                let selected = self.sel.is_some_and(|s| s.has(row, col));
                if selected {
                    app.gfx.fill(cr, if focused && app.active_window { t.selection } else { t.selection_inactive });
                }
                let muted = if fill.is_some() { t.fg_editor } else { t.fg_muted };
                let text = R::new(x + 6.0, y, w - 12.0, ROW_H);
                app.gfx.clip(R::new(x, y, w - 1.0, ROW_H));
                if data.is_default(row, col) {
                    app.gfx.text("<default>", text, Font::Code12, muted, Align::Left);
                } else {
                    match value {
                        None => app.gfx.text("<null>", text, Font::Code12, muted, Align::Left),
                        Some(v) => {
                            let v = one_line(v);
                            let right = heads[col].numeric && !self.transposed;
                            app.gfx.text(&v, text, Font::Code12, t.fg_editor, if right { Align::Right } else { Align::Left });
                            if state == RowState::Deleted {
                                let tw = app.gfx.measure(&v, Font::Code12).min(text.w);
                                let tx = if right { text.r() - tw } else { text.x };
                                app.gfx.fill(R::new(tx, y + ROW_H / 2.0, tw, 1.0), t.fg_editor);
                            }
                        }
                    }
                }
                app.gfx.unclip();
                app.gfx.fill(R::new(x + w - 1.0, y, 1.0, ROW_H), t.border);
                if focused && self.lead() == Some((row, col)) && self.sel.is_some_and(|s| !s.single()) {
                    app.gfx.stroke_round(cr.inset(0.5, 0.5), 0.0, t.accent, 1.0);
                }
            }
            app.gfx.fill(R::new(r.x + self.label_w, y + ROW_H - 1.0, right - r.x - self.label_w, 1.0), t.border);
        }
        app.gfx.unclip();
        // Row labels.
        app.gfx.clip(R::new(r.x, r.y + HEAD_H, self.label_w, (r.h - HEAD_H).max(0.0)));
        for vr in first..last {
            let y = r.y + HEAD_H + vr as f32 * ROW_H - self.scroll.1;
            let lr = R::new(r.x, y, self.label_w, ROW_H);
            let on = self.sel.is_some_and(|s| if self.transposed { s.cols().contains(&vr) } else { s.rows().contains(&vr) });
            app.gfx.fill(lr, if on { t.current_line } else { t.island });
            if self.transposed {
                self.paint_head(app, &heads[vr], lr, vr, true);
            } else {
                match data.state(vr) {
                    RowState::Inserted => app.gfx.fill(lr, fills[1]),
                    RowState::Deleted => app.gfx.fill(lr, fills[2]),
                    RowState::Plain => {}
                }
                let c = if on { t.line_number_current } else { t.line_number };
                app.gfx.text(&data.label(vr), R::new(r.x, y, self.label_w - 5.0, ROW_H), Font::Code12, c, Align::Right);
            }
            app.gfx.fill(R::new(r.x, y + ROW_H - 1.0, self.label_w, 1.0), t.border);
        }
        app.gfx.fill(R::new(r.x + self.label_w - 1.0, r.y + HEAD_H, 1.0, self.content.1.min(r.h)), t.border);
        app.gfx.unclip();
        // Header.
        app.gfx.fill(R::new(r.x, r.y, r.w, HEAD_H), t.elev);
        app.gfx.clip(R::new(r.x + self.label_w, r.y, (r.w - self.label_w).max(0.0), HEAD_H));
        let mouse = self.zone(app.mouse.0, app.mouse.1);
        for &(vc, x, w) in &cols {
            let hr = R::new(x, r.y, w, HEAD_H);
            let on = self.sel.is_some_and(|s| if self.transposed { s.rows().contains(&vc) } else { s.cols().contains(&vc) });
            if app.is_hover(hit) && mouse == Zone::Head(vc) {
                app.gfx.fill(hr, t.toolbar_hover);
            } else if on {
                app.gfx.fill(hr, t.tree_hover);
            }
            app.gfx.clip(R::new(x, r.y, w - 1.0, HEAD_H));
            if self.transposed {
                app.gfx.text(&data.label(vc), hr.inset(6.0, 0.0), Font::Code12, t.line_number, Align::Left);
            } else {
                self.paint_head(app, &heads[vc], hr, vc, false);
            }
            app.gfx.unclip();
            app.gfx.fill(R::new(x + w - 1.0, r.y, 1.0, HEAD_H), t.border);
        }
        app.gfx.unclip();
        app.gfx.fill(R::new(r.x, r.y + HEAD_H - 1.0, r.w, 1.0), t.border);
        for (_, thumb) in self.bars().into_iter().flatten() {
            app.gfx.fill_round(thumb, 3.0, t.scrollbar_thumb);
        }
        if let Some(at) = self.edit.as_ref().map(|e| (e.row, e.col)) {
            let cr = self.cell_rect(at.0, at.1);
            let x = cr.x.max(r.x + self.label_w);
            let er = R::new(x, cr.y, cr.w.max(160.0).min(r.r() - x), ROW_H);
            app.gfx.clip(R::new(r.x + self.label_w, r.y + HEAD_H, r.w - self.label_w, r.h - HEAD_H));
            app.gfx.fill(er, t.input_bg);
            app.gfx.stroke_round(er.inset(0.5, 0.5), 0.0, t.accent, 1.5);
            if let Some(e) = &mut self.edit {
                e.rect = R::new(er.x + 3.0, er.y, er.w - 6.0, er.h);
                app.ui_field(&mut e.field, e.rect, focused, hit);
            }
            app.gfx.unclip();
        }
        app.gfx.unclip();
    }

    fn paint_head(&self, app: &mut App, h: &Head, r: R, col: usize, note: bool) {
        let t = app.theme;
        let mut x = r.x + 6.0;
        if let Some(i) = h.icon {
            app.gfx.icon(i, t.dark, x, r.y + (r.h - 16.0) / 2.0, 16.0);
            x += 20.0;
        }
        let key = self.sort.iter().position(|(c, _)| *c == col);
        let end = r.r() - if key.is_some() { 24.0 } else { 6.0 };
        let w = app.gfx.measure(&h.name, Font::Ui13).min((end - x).max(0.0));
        app.gfx.clip(R::new(x, r.y, (end - x).max(0.0), r.h));
        app.gfx.text(&h.name, R::new(x, r.y, w + 2.0, r.h), Font::Ui13, t.fg_strong, Align::Left);
        if note && !h.note.is_empty() {
            app.gfx.text(&h.note, R::new(x + w + 8.0, r.y, (end - x - w - 8.0).max(0.0), r.h), Font::Ui12, t.fg_muted, Align::Left);
        }
        app.gfx.unclip();
        if let Some(k) = key {
            let icon = if self.sort[k].1 { icons::CHEVRON_DOWN } else { icons::CHEVRON_UP };
            app.gfx.icon(icon, t.dark, r.r() - 16.0, r.y + (r.h - 12.0) / 2.0, 12.0);
            if self.sort.len() > 1 {
                app.gfx.text(&(k + 1).to_string(), R::new(r.r() - 26.0, r.y, 10.0, r.h), Font::Ui12, t.fg_muted, Align::Right);
            }
        }
    }

    pub fn click(&mut self, app: &App, x: f32, y: f32, clicks: u32) -> Ev {
        let m = crate::win::input::mods();
        if let Some(e) = &mut self.edit
            && e.rect.contains(x, y)
        {
            e.field.click(app, e.rect, x, y, m.shift, clicks);
            return Ev::Used;
        }
        for (i, bar) in self.bars().into_iter().enumerate() {
            if let Some((track, thumb)) = bar
                && track.contains(x, y)
            {
                let vertical = i == 0;
                let (p, start, len) = if vertical { (y, thumb.y, thumb.h) } else { (x, thumb.x, thumb.w) };
                self.drag = Drag::Scroll { vertical, grab: if (start..=start + len).contains(&p) { p - start } else { len / 2.0 } };
                self.drag(x, y);
                return Ev::Used;
            }
        }
        self.drag = Drag::None;
        let zone = self.zone(x, y);
        let (lr, lc) = (self.rows.saturating_sub(1), self.cols.saturating_sub(1));
        let extend = |s: Option<Sel>, whole: Sel, rows: bool| match s {
            Some(s) if m.shift && rows => Sel { r0: s.r0, ..whole },
            Some(s) if m.shift => Sel { c0: s.c0, ..whole },
            _ => whole,
        };
        match zone {
            Zone::Cell(r, c) => {
                self.sel = Some(match self.sel {
                    Some(s) if m.shift => Sel { r1: r, c1: c, ..s },
                    _ => Sel::cell(r, c),
                });
                self.drag = Drag::Cells;
                if clicks == 2 && !m.shift { Ev::Edit(r, c) } else { Ev::Used }
            }
            Zone::Row(v) | Zone::Head(v) if self.rows > 0 && matches!(zone, Zone::Row(_)) != self.transposed => {
                self.sel = Some(extend(self.sel, Sel { r0: v, c0: 0, r1: v, c1: lc }, true));
                self.drag = Drag::Rows;
                Ev::Used
            }
            Zone::Head(c) | Zone::Row(c) => {
                // A plain click sorts; with Ctrl it selects the column, as does the transposed label.
                if m.ctrl || self.transposed {
                    if self.rows > 0 {
                        self.sel = Some(extend(self.sel, Sel { r0: 0, c0: c, r1: lr, c1: c }, false));
                        self.drag = Drag::Cols;
                    }
                    Ev::Used
                } else {
                    Ev::Sort(c, m.shift)
                }
            }
            Zone::Edge(c) => {
                if clicks == 2 && !self.transposed {
                    self.widths[c] = 0.0;
                    return Ev::Used;
                }
                self.drag = Drag::Resize { col: c, x0: x, w0: self.width(c) };
                Ev::Used
            }
            Zone::Corner if self.rows > 0 && self.cols > 0 => {
                self.sel = Some(Sel { r0: 0, c0: 0, r1: lr, c1: lc });
                Ev::Used
            }
            Zone::Corner | Zone::Outside => Ev::Used,
        }
    }

    /// Fits a column (set to width 0 by a double click on its edge) to its values.
    fn fit(&mut self, app: &App, data: &dyn Rows) {
        let cw = app.gfx.measure("0", Font::Code12);
        for (c, w) in self.widths.iter_mut().enumerate().filter(|(_, w)| **w == 0.0) {
            let Some(h) = data.heads().get(c) else { continue };
            let chars = (0..data.len()).map(|r| data.cell(r, c).map_or(6, |s| s.chars().take(200).count())).max().unwrap_or(0);
            let head = app.gfx.measure(&h.name, Font::Ui13) + if h.icon.is_some() { 20.0 } else { 0.0 } + 28.0;
            *w = head.max(chars as f32 * cw + 16.0).min(900.0);
        }
    }

    pub fn drag(&mut self, x: f32, y: f32) {
        match self.drag {
            Drag::None => {}
            Drag::Resize { col, x0, w0 } => {
                let w = (w0 + x - x0).max(MIN_W);
                if self.transposed { self.transposed_w = w } else { self.widths[col] = w }
            }
            Drag::Scroll { vertical, grab } => {
                let (vw, vh) = self.viewport();
                if let Some((track, thumb)) = self.bars()[usize::from(!vertical)] {
                    if vertical {
                        let k = ((y - grab - track.y) / (track.h - thumb.h).max(1.0)).clamp(0.0, 1.0);
                        self.scroll.1 = k * (self.content.1 - vh + 14.0);
                    } else {
                        let k = ((x - grab - track.x) / (track.w - thumb.w).max(1.0)).clamp(0.0, 1.0);
                        self.scroll.0 = k * (self.content.0 - vw + 14.0);
                    }
                }
            }
            Drag::Cells | Drag::Rows | Drag::Cols => {
                let b = self.body;
                // Dragging past an edge scrolls.
                if y > b.b() { self.scroll.1 += ROW_H } else if y < b.y + HEAD_H { self.scroll.1 -= ROW_H }
                if self.drag != Drag::Rows || self.transposed {
                    if x > b.r() { self.scroll.0 += 30.0 } else if x < b.x + self.label_w { self.scroll.0 -= 30.0 }
                }
                self.clamp_scroll();
                let px = x.clamp(b.x + self.label_w + 1.0, (b.r() - 1.0).max(b.x + self.label_w + 1.0));
                let py = y.clamp(b.y + HEAD_H + 1.0, (b.b() - 1.0).max(b.y + HEAD_H + 1.0));
                if let (Zone::Cell(r, c), Some(s)) = (self.zone(px, py), &mut self.sel) {
                    match self.drag {
                        Drag::Cells => (s.r1, s.c1) = (r, c),
                        Drag::Rows => s.r1 = r,
                        _ => s.c1 = c,
                    }
                }
            }
        }
    }

    /// Selects the cell under a right click unless it is selected already; whether there is one.
    pub fn context(&mut self, x: f32, y: f32) -> bool {
        match self.zone(x, y) {
            Zone::Cell(r, c) => {
                if !self.sel.is_some_and(|s| s.has(r, c)) {
                    self.sel = Some(Sel::cell(r, c));
                }
                true
            }
            Zone::Row(r) if !self.transposed => {
                if !self.sel.is_some_and(|s| s.rows().contains(&r)) {
                    self.sel = Some(Sel { r0: r, c0: 0, r1: r, c1: self.cols.saturating_sub(1) });
                }
                true
            }
            _ => false,
        }
    }

    pub fn wheel(&mut self, lines: f32, horizontal: bool) {
        if horizontal { self.scroll.0 += lines * 40.0 } else { self.scroll.1 += lines * ROW_H }
        self.clamp_scroll();
    }

    /// Moves the lead cell to the next (previous) one, row by row.
    pub fn tab(&mut self, back: bool) -> bool {
        let Some((r, c)) = self.lead() else { return false };
        let n = self.rows * self.cols;
        let i = r * self.cols + c;
        let to = if back { i.checked_sub(1) } else { Some(i + 1).filter(|i| *i < n) };
        if let Some(i) = to {
            self.select(i / self.cols, i % self.cols);
        }
        to.is_some()
    }

    pub fn key(&mut self, app: &App, vk: u16, m: &Mods) -> Ev {
        let key = VIRTUAL_KEY(vk);
        if let Some(e) = &mut self.edit {
            return match key {
                VK_ESCAPE => {
                    self.edit = None;
                    Ev::Used
                }
                VK_RETURN if !m.ctrl => self.commit(Step::Stay),
                VK_TAB if !m.ctrl => self.commit(if m.shift { Step::Previous } else { Step::Next }),
                // Submit takes the open edit along.
                VK_RETURN => Ev::Ignored,
                _ => {
                    let before = e.field.text.clone();
                    let used = e.field.key(vk, m, app.hwnd);
                    if before != e.field.text {
                        e.untouched = None;
                    }
                    if used { Ev::Used } else { Ev::Ignored }
                }
            };
        }
        if self.rows == 0 || self.cols == 0 || m.alt {
            return Ev::Ignored;
        }
        if m.ctrl && key == VK_A {
            self.sel = Some(Sel { r0: 0, c0: 0, r1: self.rows - 1, c1: self.cols - 1 });
            return Ev::Used;
        }
        if m.ctrl && matches!(key, VK_C | VK_INSERT) {
            return if self.sel.is_some() { Ev::Copy } else { Ev::Used };
        }
        let Some(s) = self.sel else {
            if matches!(key, VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_HOME | VK_TAB) && !m.ctrl {
                self.select(0, 0);
                return Ev::Used;
            }
            return Ev::Ignored;
        };
        let (lr, lc) = (self.rows - 1, self.cols - 1);
        let page = ((self.viewport().1 / ROW_H) as usize).max(2) - 1;
        let (r, c) = (s.r1, s.c1);
        // Up / Down follow what is painted: columns in the transposed view.
        let (up, down, left, right) = ((r.saturating_sub(1), c), ((r + 1).min(lr), c), (r, c.saturating_sub(1)), (r, (c + 1).min(lc)));
        let (up, down, left, right) = if self.transposed { (left, right, up, down) } else { (up, down, left, right) };
        let to = match key {
            VK_RETURN | VK_F2 if !m.ctrl => return Ev::Edit(r, c),
            VK_TAB if !m.ctrl => return if self.tab(m.shift) { Ev::Used } else { Ev::Ignored },
            VK_UP if m.ctrl && self.transposed => (r, 0),
            VK_DOWN if m.ctrl && self.transposed => (r, lc),
            VK_UP if m.ctrl => (0, c),
            VK_DOWN if m.ctrl => (lr, c),
            VK_UP => up,
            VK_DOWN => down,
            VK_LEFT if m.ctrl => (r, 0),
            VK_RIGHT if m.ctrl => (r, lc),
            VK_LEFT => left,
            VK_RIGHT => right,
            VK_HOME if m.ctrl => (0, 0),
            VK_END if m.ctrl => (lr, lc),
            VK_HOME => (r, 0),
            VK_END => (r, lc),
            VK_PRIOR if self.transposed => (r, c.saturating_sub(page)),
            VK_NEXT if self.transposed => (r, (c + page).min(lc)),
            VK_PRIOR => (r.saturating_sub(page), c),
            VK_NEXT => ((r + page).min(lr), c),
            _ => return Ev::Ignored,
        };
        self.sel = Some(if m.shift { Sel { r1: to.0, c1: to.1, ..s } } else { Sel::cell(to.0, to.1) });
        self.reveal = true;
        Ev::Used
    }

    /// Whether the pointer is in the open cell editor.
    pub fn editing_at(&self, x: f32, y: f32) -> bool {
        self.edit.as_ref().is_some_and(|e| e.rect.contains(x, y))
    }

    pub fn char(&mut self, ch: char) -> Ev {
        // Enter opened or closed the editor already; its character must not count as typing.
        if ch.is_control() {
            return Ev::Used;
        }
        if let Some(e) = &mut self.edit {
            e.untouched = None;
            return if e.field.char(ch) { Ev::Used } else { Ev::Ignored };
        }
        match self.lead() {
            Some((r, c)) => Ev::Type(r, c, ch),
            _ => Ev::Ignored,
        }
    }

    /// Selects the next (previous) cell holding the searched text; `false` when none does.
    pub fn find_step(&mut self, data: &dyn Rows, back: bool) -> bool {
        let n = data.len() * self.cols;
        if n == 0 || self.find.is_empty() {
            return false;
        }
        let at = self.lead().map_or(if back { 0 } else { n - 1 }, |(r, c)| r * self.cols + c);
        for k in 1..=n {
            let i = if back { (at + n - k) % n } else { (at + k) % n };
            if data.cell(i / self.cols, i % self.cols).is_some_and(|v| v.to_lowercase().contains(&self.find)) {
                self.select(i / self.cols, i % self.cols);
                return true;
            }
        }
        false
    }
}

/// Whether values of a column of this type are numbers (right-aligned, unquoted in SQL).
pub fn numeric_type(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    ["int", "numeric", "decimal", "float", "double", "real", "serial", "number", "money"].iter().any(|k| t.contains(k))
        && !["interval", "point", "range", "[]"].iter().any(|k| t.contains(k))
        && !t.starts_with('_')
}
