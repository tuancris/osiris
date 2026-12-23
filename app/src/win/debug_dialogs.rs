//! Evaluate (Alt+F8) and View as Table, as in OpenIDEA's `EvaluateDialogInner` and
//! `TableViewDialog.tsx`.

use super::app::{App, Hit};
use super::expr::DIALOG_ROW;
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::menu::{Action, MenuItem};
use super::panel::Dialog;
use super::ui::{Grid, TextField};
use crate::icons;
use crate::model::dap::{State, VarRow};
use crate::model::dftable::{self, COLUMN_PAGE, Page, ROW_PAGE};
use std::any::Any;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const CLOSE: u32 = 1;
const RUN: u32 = 2;
const FIELD: u32 = 3;
const HISTORY: u32 = 4;
const WATCH: u32 = 5;
const AREA: u32 = 6;
const PREV: u32 = 10;
const NEXT: u32 = 11;
const VBAR: u32 = 14;
const HBAR: u32 = 15;
const ROWS: u32 = 1_000_000;
const ARROWS: u32 = 2_000_000;
const SHOWS: u32 = 3_000_000;
const ROW_H: f32 = 24.0;

fn is_popup(id: u32) -> bool {
    (DIALOG_ROW - 1..DIALOG_ROW + 100).contains(&id)
}

// ----------------------------------------------------------------- evaluate

pub struct Evaluate {
    pub field: TextField,
    field_r: R,
    /// Position in the history while walking it with the arrows.
    recall: Option<usize>,
    /// Something was evaluated here; before that the result is empty.
    ran: bool,
    sel: Option<String>,
    scroll: f32,
    view: f32,
    keys: Vec<String>,
    done: bool,
}

impl Evaluate {
    pub fn new(initial: &str) -> Self {
        let mut field = TextField::new(initial).multiline();
        field.anchor = 0;
        Evaluate { field, field_r: R::default(), recall: None, ran: false, sel: None, scroll: 0.0, view: 0.0, keys: Vec::new(), done: false }
    }

    fn rows(&self, app: &mut App) -> Vec<VarRow> {
        if !self.ran { return Vec::new() }
        app.debug_rows().into_iter().take_while(|r| r.key.starts_with("#eval")).collect()
    }

    fn run(&mut self, app: &mut App) {
        let e = self.field.text.trim().to_owned();
        if e.is_empty() || !paused(app) { return }
        app.dbg.expr.close();
        app.debug_remember(&e);
        app.debug_cmd(|d| d.evaluate_in_dialog(&e));
        (self.ran, self.scroll, self.sel, self.recall) = (true, 0.0, Some("#eval".into()), None);
    }

    fn watch(&mut self, app: &mut App) {
        let e = self.field.text.trim().to_owned();
        if e.is_empty() { return }
        app.debug_remember(&e);
        app.debug_cmd(|d| d.add_watch(e));
    }

    /// Up on the first line and Down on the last one walk the history.
    fn walk(&mut self, app: &App, up: bool) -> bool {
        let (line, n) = (self.field.caret_line_col().0, app.dbg.history.len());
        if n == 0 || (if up { line > 0 } else { line < self.field.text.matches('\n').count() }) { return false }
        let at = self.recall.unwrap_or(n);
        let next = if up { at.saturating_sub(1) } else { (at + 1).min(n) };
        self.recall = Some(next);
        self.field.set(app.dbg.history.get(next).cloned().unwrap_or_default());
        true
    }

    fn popup_pick(&mut self, app: &mut App, id: u32) {
        if id >= DIALOG_ROW { app.dbg.expr.pick((id - DIALOG_ROW) as usize, &mut self.field) }
    }
}

fn paused(app: &App) -> bool {
    app.ide.dap.as_ref().is_some_and(|d| d.state == State::Stopped)
}

impl Dialog for Evaluate {
    fn title(&self) -> String { "Evaluate".into() }
    fn size(&self) -> (f32, f32) { (620.0, 440.0) }
    fn min_size(&self) -> (f32, f32) { (340.0, 240.0) }

    fn paint(&mut self, app: &mut App, r: R) {
        let t = app.theme;
        let paused = paused(app);
        let (x, w) = (r.x + 16.0, r.w - 32.0);
        app.gfx.text("Expression", R::new(x, r.y - 4.0, w, 20.0), Font::Ui13, t.fg_muted, Align::Left);
        let lines = (self.field.text.matches('\n').count() + 1).min(10) as f32;
        let f = R::new(x, r.y + 20.0, w - 30.0, (lines * 20.0 + 8.0).min((r.h - 150.0).max(28.0)));
        self.field_r = f;
        self.field.placeholder = if paused { "Expression to evaluate in the selected frame" } else { "Pause the program to evaluate" }.into();
        app.ui_field(&mut self.field, f, true, Hit::Dialog(FIELD));
        app.ui_icon_button(f.r() + 5.0, f.y + 2.0, icons::CHEVRON_DOWN, Hit::Dialog(HISTORY), !app.dbg.history.is_empty());
        app.gfx.text("Result", R::new(x, f.b() + 8.0, w, 20.0), Font::Ui13, t.fg_muted, Align::Left);
        let list = R::new(x, f.b() + 32.0, w, (r.b() - 52.0 - f.b() - 32.0).max(24.0));
        app.gfx.stroke_round(list, 4.0, t.border, 1.0);
        app.push_hit(list, Hit::Dialog(AREA));
        let rows = self.rows(app);
        self.keys = rows.iter().map(|r| r.key.clone()).collect();
        self.view = list.h - 8.0;
        let content = rows.len() as f32 * ROW_H;
        self.scroll = self.scroll.clamp(0.0, (content - self.view).max(0.0));
        if rows.is_empty() {
            let s = if paused { "Press Enter to evaluate" } else { "Evaluation is available while the program is suspended" };
            app.gfx.text(s, R::new(list.x + 10.0, list.y + 4.0, list.w - 20.0, 24.0), Font::Ui13, t.fg_muted, Align::Left);
        }
        app.gfx.clip(list.inset(1.0, 4.0));
        for (i, v) in rows.iter().enumerate() {
            let rr = R::new(list.x + 4.0, list.y + 4.0 + i as f32 * ROW_H - self.scroll, list.w - 8.0, ROW_H);
            if rr.y < list.y || rr.b() > list.b() + ROW_H { continue }
            let i = i as u32;
            app.paint_var(rr, v, self.sel.as_ref() == Some(&v.key), true, [Hit::Dialog(ROWS + i), Hit::Dialog(ARROWS + i), Hit::Dialog(SHOWS + i)]);
        }
        app.gfx.unclip();
        app.ui_vscroll(list.inset(1.0, 4.0), content, self.scroll, None);
        let y = r.b() - 40.0;
        let typed = !self.field.text.trim().is_empty();
        let (ww, cw, ew) = (app.button_w("Add to Watches"), app.button_w("Close"), app.button_w("Evaluate"));
        app.ui_button(R::new(x, y, ww, 28.0), "Add to Watches", false, typed, Hit::Dialog(WATCH));
        app.ui_button(R::new(r.r() - 16.0 - cw - 12.0 - ew, y, ew, 28.0), "Evaluate", true, typed && paused, Hit::Dialog(RUN));
        app.ui_button(R::new(r.r() - 16.0 - cw, y, cw, 28.0), "Close", false, true, Hit::Dialog(CLOSE));
        app.paint_expr(Hit::Dialog(FIELD), &self.field, f, Hit::Dialog(DIALOG_ROW - 1), |k| Hit::Dialog(DIALOG_ROW + k as u32));
    }

    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        if is_popup(id) { return self.popup_pick(app, id) }
        app.dbg.expr.close();
        match id {
            CLOSE => self.done = true,
            RUN => self.run(app),
            WATCH => {
                self.watch(app);
                self.done = true;
            }
            FIELD => self.field.click(app, self.field_r, x, y, super::input::mods().shift, clicks),
            HISTORY => {
                let items = app.dbg.history.iter().rev().take(20).map(|h| MenuItem::new(h.split_whitespace().collect::<Vec<_>>().join(" "), Action::DebugEval(h.clone()))).collect();
                app.open_menu_below(items, R::new(self.field_r.x, self.field_r.y, self.field_r.w, self.field_r.h));
            }
            i if i >= SHOWS => self.show(app, (i - SHOWS) as usize),
            i if i >= ROWS => {
                let arrow = i >= ARROWS;
                let Some(k) = self.keys.get((i - if arrow { ARROWS } else { ROWS }) as usize).cloned() else { return };
                if arrow || clicks == 2 { app.debug_cmd(|d| d.toggle(&k)) }
                self.sel = Some(k);
            }
            _ => {}
        }
    }

    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        let owner = Hit::Dialog(FIELD);
        if app.expr_key(owner, vk, m, &mut self.field) { return true }
        match VIRTUAL_KEY(vk) {
            VK_RETURN if m.ctrl && m.shift => {
                self.watch(app);
                return true;
            }
            VK_RETURN if !m.shift && !m.alt => {
                self.run(app);
                return true;
            }
            VK_UP | VK_DOWN if !m.shift && !m.alt && !m.ctrl && self.walk(app, vk == VK_UP.0) => {
                app.dbg.expr.close();
                return true;
            }
            _ => {}
        }
        let before = self.field.text.clone();
        let used = self.field.key(vk, m, app.hwnd);
        if used {
            app.expr_after(owner, &self.field, &before);
            if self.field.text != before { self.recall = None }
        }
        used
    }

    fn char(&mut self, app: &mut App, ch: char) -> bool {
        let used = self.field.char(ch);
        if used {
            self.recall = None;
            app.expr_changed(Hit::Dialog(FIELD), &self.field, false);
        }
        used
    }

    fn wheel(&mut self, app: &mut App, _: f32, _: f32, lines: f32) {
        if app.dbg.expr.open() { app.dbg.expr.wheel(lines) } else { self.scroll += lines * 20.0 }
    }
    fn text_cursor(&self, id: u32) -> bool { id == FIELD }
    fn done(&self) -> bool { self.done }
    fn as_any(&mut self) -> &mut dyn Any { self }
}

impl Evaluate {
    fn show(&mut self, app: &mut App, i: usize) {
        let Some(r) = self.rows(app).into_iter().nth(i) else { return };
        if let Some(d) = app.table_for(&r) {
            app.open_child_dialog(Box::new(d));
        } else {
            app.debug_show_row(&r, false);
        }
    }
}

// -------------------------------------------------------------------- table

pub struct Table {
    expr: String,
    field: TextField,
    field_r: R,
    at: (usize, usize),
    grid: Grid,
    page: Option<Result<Page, String>>,
    /// The debug session, its stop and frame, and the page shown or asked for.
    read_for: Option<(u64, u64, usize, usize)>,
    token: u64,
    /// Scroll range and thumb length of the bars (vertical, horizontal), and the one being dragged.
    bars: [(f32, f32); 2],
    grab: Option<(u32, f32)>,
    done: bool,
}

impl Table {
    pub fn new(expr: String) -> Self {
        Table { field: TextField::new(expr.clone()), expr, field_r: R::default(), at: (0, 0), grid: Grid::default(), page: None, read_for: None, token: 0, bars: [(0.0, 0.0); 2], grab: None, done: false }
    }

    /// Takes an answer, and asks again after a step, another frame or another page.
    fn sync(&mut self, app: &mut App) {
        if let Some((token, r)) = app.dbg.table.take_if(|t| t.0 == self.token) {
            let page = r.and_then(|s| dftable::parse(&super::debug_view::unquote(&s)));
            if token == self.token {
                if let Ok(p) = &page {
                    let fits = (dftable::clamp(self.at.0, p.rows, ROW_PAGE), dftable::clamp(self.at.1, p.columns, COLUMN_PAGE));
                    if fits != self.at {
                        self.at = fits;
                        self.read_for = None;
                    } else {
                        self.grid.labels = p.index.clone();
                        self.grid.notes = if p.kind == "frame" { p.dtypes.clone() } else { Vec::new() };
                        self.grid.col_w.clear();
                    }
                }
                self.page = Some(page);
            }
        }
        let Some(d) = app.ide.dap.as_mut().filter(|d| d.state == State::Stopped && !d.frames.is_empty()) else { return };
        let key = (d.id, d.view, self.at.0, self.at.1);
        if self.read_for == Some(key) { return }
        if self.read_for.is_none_or(|k| (k.0, k.1) != (key.0, key.1)) { self.page = None }
        app.dbg.table_token += 1;
        self.token = app.dbg.table_token;
        if d.table(self.token, &dftable::expression(&self.expr, self.at.0, self.at.1)) { self.read_for = Some(key) }
    }

    fn turn(&mut self, columns: bool, forward: bool) {
        let (v, n) = if columns { (&mut self.at.1, COLUMN_PAGE) } else { (&mut self.at.0, ROW_PAGE) };
        *v = if forward { *v + n } else { v.saturating_sub(n) };
        if columns { self.grid.scroll_x = 0.0 } else { self.grid.scroll_y = 0.0 }
    }

    /// `‹ Rows 1–100 of 1000 ›`, right-aligned at `right`; returns its left edge.
    fn pager(&self, app: &mut App, right: f32, y: f32, columns: bool, total: usize) -> f32 {
        let (at, n, name) = if columns { (self.at.1, COLUMN_PAGE, "Columns") } else { (self.at.0, ROW_PAGE, "Rows") };
        if total <= n { return right }
        let s = format!("{name} {}–{} of {total}", at + 1, (at + n).min(total));
        let w = app.gfx.measure(&s, Font::Ui13) + 2.0;
        let id = if columns { 2 } else { 0 };
        app.ui_icon_button(right - 24.0, y, icons::CHEVRON_RIGHT, Hit::Dialog(NEXT + id), at + n < total);
        app.gfx.text(&s, R::new(right - 28.0 - w, y, w, 24.0), Font::Ui13, app.theme.fg_muted, Align::Left);
        app.ui_icon_button(right - 56.0 - w, y, icons::CHEVRON_LEFT, Hit::Dialog(PREV + id), at > 0);
        right - 56.0 - w - 12.0
    }

    fn scroll_bars(&mut self, app: &mut App, r: R, rows: usize) {
        let t = app.theme;
        // The same content size as `ui_grid`'s scroll range.
        let long = rows as f32 * super::ui::ROW_H + 26.0 + 12.0;
        let wide = self.grid.content_w() + 12.0;
        for (i, (content, view, id)) in [(long, r.h, VBAR), (wide, r.w, HBAR)].into_iter().enumerate() {
            let max = content - view;
            if max <= 0.0 {
                self.bars[i] = (0.0, 0.0);
                continue;
            }
            let track = if i == 0 { R::new(r.r() - 12.0, r.y + 26.0, 12.0, r.h - 38.0) } else { R::new(r.x, r.b() - 12.0, r.w - 12.0, 12.0) };
            let len = if i == 0 { track.h } else { track.w };
            let th = (len * view / content).clamp(24.0f32.min(len), len);
            let at = (len - th) * ((if i == 0 { self.grid.scroll_y } else { self.grid.scroll_x }) / max).clamp(0.0, 1.0);
            self.bars[i] = (max, th);
            let hot = app.hover_is(Hit::Dialog(id)) || self.grab.is_some_and(|g| g.0 == id);
            let k = if hot { 8.0 } else { 6.0 };
            let thumb = if i == 0 { R::new(track.r() - k - 2.0, track.y + at, k, th) } else { R::new(track.x + at, track.b() - k - 2.0, th, k) };
            app.gfx.fill_round(thumb, k / 2.0, if hot { t.scrollbar_thumb_hover } else { t.scrollbar_thumb });
            app.push_hit(track, Hit::Dialog(id));
        }
    }

    fn drag_to(&mut self, app: &App, x: f32, y: f32) {
        let Some((id, grab)) = self.grab else { return };
        let track = app.hit_rect(Hit::Dialog(id));
        let v = id == VBAR;
        let (max, th) = self.bars[!v as usize];
        let (p, len) = if v { (y - track.y, track.h) } else { (x - track.x, track.w) };
        if len > th {
            let s = max * ((p - grab) / (len - th)).clamp(0.0, 1.0);
            if v { self.grid.scroll_y = s } else { self.grid.scroll_x = s }
        }
    }

    fn copy(&self, app: &App) {
        if let (Some(Ok(p)), Some(r)) = (&self.page, self.grid.sel_row) && let Some(row) = p.cells.get(r) {
            let s = self.grid.sel_col.and_then(|c| row.get(c)).cloned().unwrap_or_else(|| row.join("\t"));
            super::sys::clipboard_set(app.hwnd, &s);
        }
    }
}

impl Dialog for Table {
    fn title(&self) -> String { self.expr.clone() }
    fn size(&self) -> (f32, f32) { (760.0, 500.0) }
    fn min_size(&self) -> (f32, f32) { (420.0, 260.0) }

    fn paint(&mut self, app: &mut App, r: R) {
        self.sync(app);
        let t = app.theme;
        let paused = paused(app);
        let (x, w) = (r.x + 16.0, r.w - 32.0);
        let error = if !paused { Some("Values are available while the program is paused".to_owned()) } else { self.page.as_ref().and_then(|p| p.as_ref().err().cloned()) };
        let field = R::new(x, r.b() - 84.0, w, 28.0);
        let mut body = R::new(x, r.y + 24.0, w, (field.y - 10.0 - r.y - 24.0).max(40.0));
        if let Some(e) = &error { body.h = (body.h - 44.0).max(20.0); app.gfx.clip(R::new(x, body.b() + 4.0, w, 44.0)); app.gfx.paragraph(e, R::new(x, body.b() + 4.0, w, 44.0), Font::Ui13, t.danger); app.gfx.unclip(); }
        let page = self.page.take();
        match page.as_ref().filter(|_| paused) {
            Some(Ok(p)) => {
                let shape = p.shape.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", ");
                let mut s = format!("Shape ({shape})");
                if p.kind != "frame" && let Some(d) = p.dtypes.first() { s = format!("{s} · {d}") }
                let left = self.pager(app, r.r() - 16.0, r.y - 6.0, true, p.columns);
                let left = self.pager(app, left, r.y - 6.0, false, p.rows);
                app.gfx.text(&s, R::new(x, r.y - 6.0, (left - x).max(0.0), 24.0), Font::Ui13, t.fg_muted, Align::Left);
                let n = p.cells.len();
                app.ui_grid(body, &mut self.grid, &p.headers, n, &|i, j| p.cells[i].get(j).cloned(), Hit::Dialog(AREA));
                app.gfx.stroke_round(body, 4.0, t.border, 1.0);
                self.scroll_bars(app, body, n);
            }
            None if error.is_none() => app.gfx.text("Loading…", R::new(x, body.y, w, 24.0), Font::Ui13, t.fg_muted, Align::Left),
            _ => {}
        }
        self.page = page;
        self.field_r = field;
        app.ui_field(&mut self.field, field, true, Hit::Dialog(FIELD));
        let cw = app.button_w("Close");
        app.ui_button(R::new(r.r() - 16.0 - cw, r.b() - 40.0, cw, 28.0), "Close", false, true, Hit::Dialog(CLOSE));
        app.paint_expr(Hit::Dialog(FIELD), &self.field, field, Hit::Dialog(DIALOG_ROW - 1), |k| Hit::Dialog(DIALOG_ROW + k as u32));
    }

    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        self.grab = None;
        if is_popup(id) {
            if id >= DIALOG_ROW { app.dbg.expr.pick((id - DIALOG_ROW) as usize, &mut self.field) }
            return;
        }
        app.dbg.expr.close();
        match id {
            CLOSE => self.done = true,
            FIELD => self.field.click(app, self.field_r, x, y, super::input::mods().shift, clicks),
            PREV..=13 => self.turn(id >= PREV + 2, (id - PREV) % 2 == 1),
            AREA => {
                let n = self.page.as_ref().and_then(|p| p.as_ref().ok()).map_or(0, |p| p.cells.len());
                let at = self.grid.cell_at(app, n, x, y);
                (self.grid.sel_row, self.grid.sel_col) = (at.map(|a| a.0), at.map(|a| a.1));
            }
            VBAR | HBAR => {
                let v = id == VBAR;
                let track = app.hit_rect(Hit::Dialog(id));
                let (max, th) = self.bars[!v as usize];
                let (p, len, s) = if v { (y - track.y, track.h, self.grid.scroll_y) } else { (x - track.x, track.w, self.grid.scroll_x) };
                let top = (len - th) * (s / max.max(1.0)).clamp(0.0, 1.0);
                self.grab = Some((id, if (top..=top + th).contains(&p) { p - top } else { th / 2.0 }));
                self.drag_to(app, x, y);
            }
            _ => {}
        }
    }
    fn drag(&mut self, app: &mut App, x: f32, y: f32) { self.drag_to(app, x, y) }

    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        let owner = Hit::Dialog(FIELD);
        if app.expr_key(owner, vk, m, &mut self.field) { return true }
        match VIRTUAL_KEY(vk) {
            VK_RETURN => {
                let e = self.field.text.trim().to_owned();
                if !e.is_empty() {
                    app.dbg.expr.close();
                    (self.expr, self.at, self.page, self.read_for, self.grid) = (e, (0, 0), None, None, Grid::default());
                }
                return true;
            }
            // The table stays open while stepping.
            VK_F8 if !m.ctrl && !m.alt => {
                app.debug_cmd(|d| if m.shift { d.step_out() } else { d.step_over() });
                return true;
            }
            VK_C if m.ctrl && self.field.selection().0 == self.field.selection().1 => {
                self.copy(app);
                return true;
            }
            VK_UP | VK_DOWN | VK_NEXT | VK_PRIOR if !m.ctrl && !m.alt => {
                let page = (self.grid.body.h / super::ui::ROW_H - 2.0).max(1.0);
                self.grid.wheel(match VIRTUAL_KEY(vk) { VK_UP => -1.0, VK_DOWN => 1.0, VK_NEXT => page, _ => -page }, false);
                return true;
            }
            _ => {}
        }
        let before = self.field.text.clone();
        let used = self.field.key(vk, m, app.hwnd);
        if used { app.expr_after(owner, &self.field, &before) }
        used
    }
    fn char(&mut self, app: &mut App, ch: char) -> bool {
        let used = self.field.char(ch);
        if used { app.expr_changed(Hit::Dialog(FIELD), &self.field, false) }
        used
    }
    fn wheel(&mut self, app: &mut App, _: f32, _: f32, lines: f32) {
        if app.dbg.expr.open() { app.dbg.expr.wheel(lines) } else { self.grid.wheel(lines, super::input::mods().shift) }
    }
    fn text_cursor(&self, id: u32) -> bool { id == FIELD }
    fn done(&self) -> bool { self.done }
    fn as_any(&mut self) -> &mut dyn Any { self }
}

impl App {
    /// The table for a row holding a DataFrame, Series or ndarray.
    pub fn table_for(&self, r: &VarRow) -> Option<Table> {
        dftable::table_name(&r.ty)?;
        let d = self.ide.dap.as_ref().filter(|d| d.has_tables())?;
        let e = if r.key == "#eval" { d.eval.as_ref()?.0.clone() } else { d.expr_for_key(&r.key)? };
        Some(Table::new(e))
    }
}

#[cfg(test)]
#[path = "debug_dialogs_tests.rs"]
mod tests;
