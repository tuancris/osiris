//! Show Usages (Ctrl+Alt+F7, and Go to Declaration on the declaration itself): the usages in a
//! popup at the caret, filtered as you type.

use super::super::app::{App, Focus, Hit};
use super::super::gfx::{Align, Font, R};
use super::super::input::Mods;
use super::super::panel::Dialog;
use super::super::search::{CORNER, LineColors, List, Preview, Shell, code_line, match_marks};
use super::super::tools::Tool;
use super::usages::{Filter, SCOPE_NAMES, Search};
use super::{match_bg, opt, set_opt, split_rel};
use crate::icons;
use crate::model::lsp::Loc;
use crate::win::menu::{Action, MenuItem};
use std::any::Any;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const HEADER: u32 = 1;
const IN_WINDOW: u32 = 2;
const SHOW_PREVIEW: u32 = 3;
const PREVIEW: u32 = 4;
const SCOPE: u32 = 5;
const BAR: u32 = 6;
const PREVIEW_BAR: u32 = 7;
const SCOPES: u32 = 10;
const ROWS: u32 = 1000;
const HEAD: f32 = 34.0;

pub struct UsagesPopup {
    pub search: Search,
    shell: Shell,
    filter: Filter,
    pub speed: String,
    /// Usages the filters leave.
    pub rows: Vec<usize>,
    pub list: List,
    colors: LineColors,
    preview_on: bool,
    preview: Preview,
    /// Widths of the file and line columns.
    cols: (f32, f32),
    grab: Option<(bool, f32)>,
    /// A single usage opens right away (Go to Declaration on a declaration, as in IDEA).
    jump: bool,
    closed: bool,
}

pub fn open(a: &mut App) {
    show(a, false);
}

/// Go to Declaration landed on the symbol under the caret: its usages instead.
pub fn on_definition(a: &mut App, items: &[Loc]) -> bool {
    let Some(d) = a.doc().filter(|d| d.page.is_none()) else { return false };
    let (line, _) = d.doc.line_col(d.doc.caret);
    let here = |l: &Loc| {
        let col = crate::model::lsp::to_lsp(&d.doc.rope, d.doc.caret).1;
        d.doc.path.as_ref() == Some(&l.path) && l.line as usize == line && (l.col..=l.end_col.max(l.col)).contains(&col)
    };
    if items.is_empty() || !items.iter().any(here) {
        return false;
    }
    show(a, true)
}

fn show(a: &mut App, jump: bool) -> bool {
    let at = a.refactor.caret_xy;
    let lh = a.gfx.line_h;
    let Some(search) = Search::at_caret(a) else {
        a.flash("Place the caret on a symbol to find its usages");
        return false;
    };
    let mut shell = Shell::new(a, "usages.popup.size", (760.0, 330.0), (360.0, 140.0), 80.0);
    if let Some((x, y)) = at {
        shell.r.x = x.min(a.width - shell.r.w - 8.0).max(8.0).round();
        let below = y + lh + 4.0;
        shell.r.y = if below + shell.r.h < a.height - 8.0 { below } else { (y - shell.r.h - 4.0).max(8.0) }.round();
    }
    let mut p = UsagesPopup { search, shell, filter: Filter::load(), speed: String::new(), rows: Vec::new(), list: List::default(), colors: LineColors::default(), preview_on: opt("usages.popup.preview", false), preview: Preview::default(), cols: (0.0, 0.0), grab: None, jump, closed: false };
    p.search.poll(a);
    a.open_dialog(Box::new(p));
    true
}

impl UsagesPopup {
    fn refilter(&mut self, a: &App) {
        self.rows = (0..self.search.usages.len()).filter(|&i| {
            let u = &self.search.usages[i];
            self.filter.keeps(u) && (self.speed.is_empty() || match_marks(&u.text, &self.speed).is_some() || u.rel.to_lowercase().contains(&self.speed.to_lowercase()))
        }).collect();
        self.list.select(0, self.rows.len());
        let mut w = (120.0f32, 24.0f32);
        for &i in self.rows.iter().take(300) {
            let u = &self.search.usages[i];
            let (dir, name) = split_rel(&u.rel);
            w.0 = w.0.max(26.0 + a.gfx.measure(name, Font::Ui13) + if dir.is_empty() { 0.0 } else { 8.0 + a.gfx.measure(dir, Font::Ui12) });
            w.1 = w.1.max(a.gfx.measure(&(u.line + 1).to_string(), Font::Ui12));
        }
        self.cols = w;
    }
    fn accept(&mut self, a: &mut App) {
        let Some(&i) = self.rows.get(self.list.sel) else { return };
        let u = &self.search.usages[i];
        self.closed = true;
        super::go(a, Tool::FindUsages, &u.path.clone(), u.line, u.col, true);
    }
    fn in_window(&mut self, a: &mut App) {
        self.closed = true;
        let empty = Search::of_locations(a, String::new(), Vec::new());
        super::usages::show(a, std::mem::replace(&mut self.search, empty));
    }
    fn content(&self) -> f32 {
        self.rows.len() as f32 * 24.0
    }
}

impl Dialog for UsagesPopup {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn chromeless(&self) -> bool {
        true
    }
    fn floating(&self) -> Option<R> {
        Some(self.shell.r)
    }
    fn title(&self) -> String {
        "Usages".into()
    }
    fn size(&self) -> (f32, f32) {
        (self.shell.r.w, self.shell.r.h)
    }
    fn done(&self) -> bool {
        self.closed
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        match id {
            IN_WINDOW => Some(("Open in Find Tool Window".into(), "Alt+F7")),
            SHOW_PREVIEW => Some(("Show Preview".into(), "")),
            _ => None,
        }
    }
    fn poll(&mut self, a: &mut App) {
        if self.search.poll(a) && !self.search.loading() {
            self.refilter(a);
            if self.jump && self.search.usages.len() == 1 && self.search.note.is_none() {
                self.accept(a);
            }
        }
    }

    fn paint(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        a.push_hit(R::new(r.x, r.y, r.w, HEAD), Hit::Dialog(HEADER));
        let title = format!("Usages of {}", self.search.symbol);
        a.gfx.text(&title, R::new(r.x + 12.0, r.y, r.w * 0.5, HEAD), Font::Ui13Bold, t.fg_strong, Align::Left);
        let total = self.search.usages.len();
        let count = if self.search.loading() { "Searching…".into() } else if self.rows.len() != total { format!("{} of {total} found", self.rows.len()) } else { format!("{total} found") };
        let tx = r.x + 20.0 + a.gfx.measure(&title, Font::Ui13Bold).min(r.w * 0.5);
        a.gfx.text(&count, R::new(tx, r.y, 160.0, HEAD), Font::Ui13, t.fg_muted, Align::Left);
        let mut x = r.r() - 34.0;
        a.tool_button(x, r.y + 4.0, Hit::Dialog(IN_WINDOW), icons::OPEN_IN_TOOL, true, false);
        x -= 28.0;
        a.tool_button(x, r.y + 4.0, Hit::Dialog(SHOW_PREVIEW), icons::PREVIEW_PANE, true, self.preview_on);
        let scope = SCOPE_NAMES[self.filter.scope as usize];
        let sw = a.gfx.measure(scope, Font::Ui13) + 26.0;
        x -= sw + 6.0;
        let count_r = tx + a.gfx.measure(&count, Font::Ui13);
        if x > count_r + 10.0 {
            let sr = R::new(x, r.y + 5.0, sw, 24.0);
            a.button_bg(sr, Hit::Dialog(SCOPE), 4.0);
            a.gfx.text(scope, R::new(sr.x + 6.0, sr.y, sw, sr.h), Font::Ui13, t.fg_strong, Align::Left);
            a.gfx.icon(icons::CHEVRON_DOWN, t.dark, sr.r() - 18.0, sr.y + 6.0, 12.0);
            a.push_hit(sr, Hit::Dialog(SCOPE));
        }
        if !self.speed.is_empty() {
            let w = a.gfx.measure(&self.speed, Font::Ui13) + 28.0;
            let b = R::new((x - w - 8.0).max(count_r + 8.0), r.y + 6.0, w, 22.0);
            a.gfx.fill_round(b, 5.0, t.input_bg);
            a.gfx.stroke_round(b, 5.0, t.border_popup, 1.0);
            a.gfx.icon(icons::SEARCH, t.dark, b.x + 5.0, b.y + 4.0, 14.0);
            a.gfx.text(&self.speed, R::new(b.x + 22.0, b.y, b.w - 24.0, b.h), Font::Ui13, if self.rows.is_empty() { t.danger } else { t.fg_strong }, Align::Left);
        }
        a.gfx.fill(R::new(r.x, r.y + HEAD, r.w, 1.0), t.border_popup);
        let mut top = r.y + HEAD + 4.0;
        if let Some(n) = self.search.note.map(str::to_owned).or_else(|| self.search.error.clone()) {
            a.gfx.text(&n, R::new(r.x + 12.0, top, r.w - 24.0, 20.0), Font::Ui12, if self.search.error.is_some() { t.danger } else { t.fg_muted }, Align::Left);
            top += 22.0;
        }
        let body = R::new(r.x + 5.0, top, r.w - 10.0, (r.b() - top - 6.0).max(0.0));
        let (view, prev) = if self.preview_on && body.h > 120.0 {
            let h = (body.h * 0.55).round();
            (R::new(body.x, body.y, body.w, h), Some(R::new(body.x, body.y + h + 5.0, body.w, body.h - h - 5.0)))
        } else {
            (body, None)
        };
        if self.rows.is_empty() {
            let s = match () {
                _ if self.search.loading() => "Searching for usages…",
                _ if total == 0 => "No usages found",
                _ if !self.speed.is_empty() => "Nothing found",
                _ => "No usages match the filters",
            };
            a.ui_empty(view, s, &[]);
        }
        a.gfx.clip(view);
        for (n, row) in self.list.visible(view, 24.0, self.rows.len()) {
            let u = &self.search.usages[self.rows[n]];
            let hit = Hit::Dialog(ROWS + n as u32);
            if n == self.list.sel {
                a.gfx.fill_round(row, 4.0, t.tree_selected)
            } else if a.hover_is(hit) {
                a.gfx.fill_round(row, 4.0, t.tree_hover)
            }
            let y = row.y.max(view.y);
            a.push_hit(R::new(row.x, y, row.w, (row.b().min(view.b()) - y).max(0.0)), hit);
            let (dir, name) = split_rel(&u.rel);
            let file = R::new(row.x + 6.0, row.y, self.cols.0.min(row.w * 0.45), row.h);
            a.gfx.clip(file);
            a.gfx.icon(icons::for_file(name), t.dark, file.x, row.y + 4.0, 16.0);
            a.gfx.text(name, R::new(file.x + 21.0, row.y, file.w - 21.0, row.h), Font::Ui13, t.fg_strong, Align::Left);
            let nw = a.gfx.measure(name, Font::Ui13) + 29.0;
            if nw < file.w {
                a.gfx.text(dir, R::new(file.x + nw, row.y, file.w - nw, row.h), Font::Ui12, t.fg_muted, Align::Left);
            }
            a.gfx.unclip();
            a.gfx.text(&(u.line + 1).to_string(), R::new(file.r() + 8.0, row.y, self.cols.1, row.h), Font::Ui12, t.fg_muted, Align::Right);
            let x = file.r() + self.cols.1 + 18.0;
            let code = R::new(x, row.y, (row.r() - x - 6.0).max(0.0), row.h);
            a.gfx.clip(code);
            code_line(a, &u.text, self.colors.get(&u.path, &u.text), &[u.mark()], x, code, Font::Code12, match_bg(a), None);
            a.gfx.unclip();
        }
        a.gfx.unclip();
        a.ui_vscroll(view, self.content(), self.list.scroll, (self.content() > view.h).then_some(Hit::Dialog(BAR)));
        if let Some(pr) = prev {
            a.gfx.fill(R::new(r.x, pr.y - 3.0, r.w, 1.0), t.border_popup);
            if let Some(&i) = self.rows.get(self.list.sel) {
                let u = &self.search.usages[i];
                self.preview.show(a, &u.path, u.line);
                let bytes = |l: usize, text: &str| {
                    let at = |c: usize| text.char_indices().nth(c).map_or(text.len(), |x| x.0);
                    if l == u.line { vec![(at(u.col), at(u.end))] } else { Vec::new() }
                };
                self.preview.paint_marked(a, pr, &bytes, Hit::Dialog(PREVIEW), Some(Hit::Dialog(PREVIEW_BAR)));
            }
        }
        self.shell.grip(a, r);
    }

    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        self.shell.release();
        self.grab = None;
        match id {
            HEADER => self.shell.press(x, y, false),
            CORNER => self.shell.press(x, y, true),
            IN_WINDOW => self.in_window(a),
            SHOW_PREVIEW => {
                self.preview_on = !self.preview_on;
                set_opt("usages.popup.preview", self.preview_on);
            }
            SCOPE => {
                let r = a.hit_rect(Hit::Dialog(SCOPE));
                a.open_menu_below(SCOPE_NAMES.iter().enumerate().map(|(i, l)| MenuItem::new(*l, Action::Dialog(SCOPES + i as u32)).checked(self.filter.scope == i as u8)).collect(), r);
            }
            BAR => {
                self.grab = Some((true, super::super::search::bar_grab(self.list.view, self.content(), self.list.scroll, y)));
                self.drag(a, x, y);
            }
            PREVIEW_BAR => {
                self.grab = Some((false, 0.0));
                self.preview.bar_press(a, y);
            }
            PREVIEW if n == 2 => self.accept(a),
            ROWS.. => {
                self.list.select((id - ROWS) as usize, self.rows.len());
                // With the preview a click only selects, so the pointer can reach it.
                if !self.preview_on || n == 2 {
                    self.accept(a);
                }
            }
            _ => {}
        }
    }
    fn action(&mut self, a: &mut App, id: u32) {
        if (SCOPES..SCOPES + 3).contains(&id) {
            self.filter.scope = (id - SCOPES) as u8;
            self.filter.save();
            self.refilter(a);
        }
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        match self.grab {
            Some((true, g)) => self.list.scroll = super::super::search::bar_scroll(self.list.view, self.content(), y, g),
            Some(_) => self.preview.bar_drag(a, y),
            None => {
                self.shell.drag(a, x, y);
            }
        }
    }
    fn wheel(&mut self, a: &mut App, x: f32, y: f32, lines: f32) {
        if self.preview_on && a.hit_rect(Hit::Dialog(PREVIEW)).contains(x, y) {
            self.preview.wheel(a, lines);
        } else {
            self.list.wheel(lines, self.rows.len());
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE if !self.speed.is_empty() => {
                self.speed.clear();
                self.refilter(a);
            }
            VK_ESCAPE => {
                self.closed = true;
                a.focus = Focus::Editor;
            }
            VK_BACK => {
                self.speed.pop();
                self.refilter(a);
            }
            VK_F7 if m.alt => self.in_window(a),
            VK_RETURN | VK_F4 => self.accept(a),
            _ => return self.list.key(vk, self.rows.len()),
        }
        true
    }
    fn char(&mut self, a: &mut App, ch: char) -> bool {
        if ch.is_control() || ch == ' ' && self.speed.is_empty() {
            return false;
        }
        self.speed.push(ch);
        self.refilter(a);
        true
    }
}
