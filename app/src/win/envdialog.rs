//! The "Environment Variables" editor of a run configuration.

use super::app::{App, Hit};
use super::dialogs::ok_cancel;
use super::gfx::{Align, Font, R};
use super::input::{Mods, mods};
use super::panel::Dialog;
use super::ui::TextField;
use crate::icons;
use std::any::Any;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const OK: u32 = 1;
const CANCEL: u32 = 2;
const ADD: u32 = 3;
const REMOVE: u32 = 4;
const COPY: u32 = 5;
const PASTE: u32 = 6;
const INCLUDE: u32 = 7;
const COPY_SYSTEM: u32 = 8;
/// Name of row i is `CELL + 2i`, its value `CELL + 2i + 1`.
pub const CELL: u32 = 100;
const ROW_H: f32 = 26.;

type OnEnv = Box<dyn FnOnce(&mut App, String, bool)>;

pub struct EnvDialog {
    rows: Vec<[TextField; 2]>,
    sel: Option<usize>,
    col: usize,
    include: bool,
    system: Vec<(String, String)>,
    scroll: [usize; 2],
    split: f32,
    reveal: bool,
    cells: Vec<(u32, R)>,
    dragging: Option<u32>,
    done: bool,
    on_ok: Option<OnEnv>,
}

/// `A=1;B=2` (or one per line) as rows, keeping values with `=`.
fn parse(s: &str) -> Vec<(String, String)> {
    crate::model::runconfig::parse_env(s)
}

fn cell(s: &str) -> TextField {
    TextField { bare: true, ..TextField::new(s) }
}

impl EnvDialog {
    pub fn new(env: &str, include: bool, on_ok: impl FnOnce(&mut App, String, bool) + 'static) -> Self {
        let mut system: Vec<_> = std::env::vars_os()
            .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
            .filter(|(k, _)| !k.is_empty() && !k.starts_with('='))
            .collect();
        system.sort_by_key(|v| v.0.to_lowercase());
        Self {
            rows: parse(env).iter().map(|(k, v)| [cell(k), cell(v)]).collect(),
            sel: None,
            col: 0,
            include,
            system,
            scroll: [0; 2],
            split: 0.,
            reveal: false,
            cells: vec![],
            dragging: None,
            done: false,
            on_ok: Some(Box::new(on_ok)),
        }
    }
    fn text(&self) -> String {
        self.rows.iter().filter(|r| !r[0].text.trim().is_empty()).map(|r| format!("{}={}", r[0].text.trim(), r[1].text)).collect::<Vec<_>>().join(";")
    }
    fn error(&self) -> Option<String> {
        for (i, r) in self.rows.iter().enumerate() {
            let k = r[0].text.trim();
            if k.is_empty() && !r[1].text.is_empty() {
                return Some("A variable name is empty".into());
            }
            if k.contains(['=', ';']) {
                return Some(format!("Invalid variable name '{k}'"));
            }
            if r[1].text.contains(';') {
                return Some(format!("The value of '{k}' contains a semicolon, which separates variables"));
            }
            if !k.is_empty() && self.rows[..i].iter().any(|o| o[0].text.trim() == k) {
                return Some(format!("Duplicate variable '{k}'"));
            }
        }
        None
    }
    fn field(&mut self) -> Option<&mut TextField> {
        let col = self.col;
        self.rows.get_mut(self.sel?).map(|r| &mut r[col])
    }
    fn header(app: &mut App, r: R, split: f32) {
        let t = app.theme;
        app.gfx.text("Name", R::new(r.x + 8., r.y, split - 12., 24.), Font::Ui12, t.fg_muted, Align::Left);
        app.gfx.text("Value", R::new(r.x + split + 8., r.y, r.w - split - 12., 24.), Font::Ui12, t.fg_muted, Align::Left);
        app.gfx.fill(R::new(r.x, r.y + 24., r.w, 1.), t.border);
        app.gfx.fill(R::new(r.x + split, r.y, 1., r.h), t.border);
    }
}

impl Dialog for EnvDialog {
    fn title(&self) -> String {
        "Environment Variables".into()
    }
    fn size(&self) -> (f32, f32) {
        (560., 560.)
    }
    fn min_size(&self) -> (f32, f32) {
        (360., 340.)
    }
    fn paint(&mut self, app: &mut App, body: R) {
        let t = app.theme;
        let (x, w) = (body.x + 16., body.w - 32.);
        app.ui_label(R::new(x, body.y - 6., w, 24.), "User environment variables:");
        let error = self.error();
        let spare = body.h - 24. - 34. - 56. - if error.is_some() { 22. } else { 0. };
        let h = (spare / 2.).floor();
        self.split = (w * 0.4).floor();
        self.cells.clear();
        let mut y = body.y + 20.;
        for grid in 0..2 {
            let r = R::new(x, y, w, h - 4.);
            app.gfx.stroke_round(r, 4., t.tab_border_inactive, 1.);
            let tools: &[_] = if grid == 0 {
                &[(icons::ADD, ADD), (icons::REMOVE, REMOVE), (icons::COPY, COPY), (icons::DB_PASTE, PASTE)]
            } else {
                &[(icons::COPY, COPY_SYSTEM)]
            };
            for (i, (ic, id)) in tools.iter().enumerate() {
                let on = match *id {
                    REMOVE => self.sel.is_some(),
                    COPY => !self.rows.is_empty(),
                    _ => true,
                };
                app.ui_icon_button(r.x + 4. + 26. * i as f32, r.y + 3., *ic, Hit::Dialog(*id), on);
            }
            app.gfx.fill(R::new(r.x, r.y + 30., r.w, 1.), t.border);
            let table = R::new(r.x, r.y + 31., r.w, r.h - 31.);
            Self::header(app, table, self.split);
            let visible = ((table.h - 26.) / ROW_H).floor().max(1.) as usize;
            let n = if grid == 0 { self.rows.len() } else { self.system.len() };
            if grid == 0 && self.reveal && let Some(s) = self.sel {
                self.scroll[0] = self.scroll[0].clamp((s + 1).saturating_sub(visible), s);
                self.reveal = false;
            }
            self.scroll[grid] = self.scroll[grid].min(n.saturating_sub(visible));
            for (j, i) in (self.scroll[grid]..n).take(visible).enumerate() {
                let row = R::new(table.x + 1., table.y + 26. + j as f32 * ROW_H, table.w - 2., ROW_H);
                let split = self.split;
                if grid == 0 {
                    if self.sel == Some(i) {
                        app.gfx.fill(row, t.toolbar_hover);
                    }
                    for col in 0..2 {
                        let c = if col == 0 { R::new(row.x + 5., row.y, split - 8., ROW_H) } else { R::new(row.x + split + 5., row.y, row.w - split - 8., ROW_H) };
                        let id = CELL + 2 * i as u32 + col as u32;
                        self.cells.push((id, c));
                        let focused = self.sel == Some(i) && self.col == col;
                        app.ui_field(&mut self.rows[i][col], c, focused, Hit::Dialog(id));
                    }
                    app.gfx.fill(R::new(table.x + split, row.y, 1., ROW_H), t.border);
                } else {
                    let (k, v) = &self.system[i];
                    let replaced = self.rows.iter().any(|r| if cfg!(windows) { r[0].text.trim().eq_ignore_ascii_case(k) } else { r[0].text.trim() == k });
                    let color = if replaced || !self.include { t.fg_faint } else { t.fg };
                    for (s, a, cw) in [(k, 8., split - 12.), (v, split + 8., row.w - split - 12.)] {
                        let c = R::new(row.x + a, row.y, cw, ROW_H);
                        app.gfx.clip(c);
                        app.gfx.text(s, R { w: cw + 4000., ..c }, Font::Ui13, color, Align::Left);
                        app.gfx.unclip();
                        if replaced {
                            app.gfx.fill(R::new(c.x, c.y + 13., app.gfx.measure(s, Font::Ui13).min(cw), 1.), t.fg_faint);
                        }
                    }
                }
            }
            app.ui_vscroll(R::new(table.x, table.y + 26., table.w, table.h - 28.), n as f32 * ROW_H, self.scroll[grid] as f32 * ROW_H, None);
            if grid == 0 && n == 0 {
                app.gfx.text("No variables", R::new(table.x, table.y + 26., table.w, table.h - 26.), Font::Ui13, t.fg_faint, Align::Center);
            }
            y += h;
            if grid == 0 {
                if let Some(e) = &error {
                    app.gfx.text(e, R::new(x, y - 2., w, 22.), Font::Ui12, t.danger, Align::Left);
                    y += 22.;
                }
                app.ui_checkbox(x, y + 2., "Include system environment variables", self.include, Hit::Dialog(INCLUDE));
                y += 34.;
            }
        }
        ok_cancel(app, body, "OK", error.is_none());
    }
    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        self.dragging = None;
        match id {
            OK if self.error().is_none() => {
                self.done = true;
                let (text, include) = (self.text(), self.include);
                if let Some(f) = self.on_ok.take() {
                    f(app, text, include)
                }
            }
            CANCEL => self.done = true,
            ADD => {
                self.rows.push([cell(""), cell("")]);
                self.sel = Some(self.rows.len() - 1);
                self.col = 0;
                self.reveal = true;
            }
            REMOVE => {
                if let Some(i) = self.sel.take() {
                    self.rows.remove(i);
                    self.sel = (!self.rows.is_empty()).then(|| i.min(self.rows.len() - 1));
                }
            }
            COPY => {
                let rows = match self.sel {
                    Some(i) => &self.rows[i..=i],
                    None => &self.rows[..],
                };
                let text: Vec<_> = rows.iter().map(|r| format!("{}={}", r[0].text, r[1].text)).collect();
                super::sys::clipboard_set(app.hwnd, &text.join("\n"));
            }
            PASTE => {
                for (k, v) in parse(&super::sys::clipboard_get(app.hwnd).unwrap_or_default()) {
                    match self.rows.iter().position(|r| r[0].text.trim() == k) {
                        Some(i) => self.rows[i][1].set(v),
                        None => self.rows.push([cell(&k), cell(&v)]),
                    }
                }
            }
            INCLUDE => self.include = !self.include,
            COPY_SYSTEM => {
                let text: Vec<_> = self.system.iter().map(|(k, v)| format!("{k}={v}")).collect();
                super::sys::clipboard_set(app.hwnd, &text.join("\n"));
            }
            i if i >= CELL && ((i - CELL) / 2) < self.rows.len() as u32 => {
                self.sel = Some(((i - CELL) / 2) as usize);
                self.col = ((i - CELL) % 2) as usize;
                if let Some(r) = self.cells.iter().find(|c| c.0 == i).map(|c| c.1) {
                    self.dragging = (clicks == 1).then_some(i);
                    self.field().unwrap().click(app, r, x, y, mods().shift, clicks);
                }
            }
            _ => {}
        }
    }
    fn drag(&mut self, app: &mut App, x: f32, y: f32) {
        let Some(r) = self.dragging.and_then(|i| self.cells.iter().find(|c| c.0 == i)).map(|c| c.1) else { return };
        if let Some(f) = self.field() {
            f.click(app, r, x, y, true, 1);
        }
    }
    fn wheel(&mut self, app: &mut App, _: f32, y: f32, lines: f32) {
        let below = y > app.hit_rect(Hit::Dialog(INCLUDE)).y;
        let s = &mut self.scroll[below as usize];
        *s = s.saturating_add_signed(lines as isize);
    }
    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_INSERT if m.alt => {
                self.click(app, ADD, 0., 0., 1);
                return true;
            }
            VK_UP | VK_DOWN if !m.shift && !m.ctrl => {
                if let Some(s) = self.sel {
                    self.sel = Some(if VIRTUAL_KEY(vk) == VK_UP { s.saturating_sub(1) } else { (s + 1).min(self.rows.len() - 1) });
                    self.reveal = true;
                }
                return true;
            }
            VK_RETURN | VK_ESCAPE | VK_TAB => return false,
            _ => {}
        }
        let hwnd = app.hwnd;
        self.field().is_some_and(|f| f.key(vk, m, hwnd))
    }
    fn char(&mut self, _: &mut App, ch: char) -> bool {
        self.field().is_some_and(|f| f.char(ch))
    }
    fn text_cursor(&self, id: u32) -> bool {
        id >= CELL
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}
