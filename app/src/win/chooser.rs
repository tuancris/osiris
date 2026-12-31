//! A small list at the caret to pick one entry from: Surround With, intentions, postfix
//! expressions. Typing filters it (or presses an entry's mnemonic), and an entry can show what it
//! would change next to the list.

use super::app::{App, Focus, Hit};
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::panel::Dialog;
use crate::icons::Icon;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const ROW: f32 = 24.0;
const HEAD: f32 = 28.0;
const SECTION: f32 = 22.0;
const LINE: f32 = 9.0;
const MAX_H: f32 = 420.0;
const H_ROW: u32 = 100;
const H_PREVIEW: u32 = 1;

#[derive(Clone, Default)]
pub struct Item {
    pub label: String,
    /// Muted text at the right.
    pub detail: String,
    pub icon: Option<Icon>,
    pub bold: bool,
    /// Starts a group: a line above, and its heading unless empty.
    pub section: Option<String>,
    pub disabled: bool,
}

impl Item {
    pub fn new(label: impl Into<String>) -> Self {
        Self { label: label.into(), ..Default::default() }
    }
}

/// Lines of a preview: ' ' context, '-' removed, '+' added, '@' a note.
pub type Preview = Vec<(char, String)>;
type Pick = Box<dyn FnOnce(&mut App, usize)>;
type Show = Box<dyn FnMut(&mut App, usize) -> Preview>;

pub struct Chooser {
    title: String,
    pub items: Vec<Item>,
    /// 1-9, 0, A-Z pick an entry instead of filtering.
    mnemonics: bool,
    filter: String,
    pub shown: Vec<usize>,
    pub sel: usize,
    at: (f32, f32),
    size: (f32, f32),
    scroll: f32,
    mouse: Option<(f32, f32)>,
    show: Option<Show>,
    pub preview: Option<(usize, Preview)>,
    pick: Option<Pick>,
    done: bool,
}

impl Chooser {
    pub fn new(title: &str, items: Vec<Item>, pick: impl FnOnce(&mut App, usize) + 'static) -> Self {
        let mut c = Self { title: title.into(), items, mnemonics: false, filter: String::new(), shown: Vec::new(), sel: 0, at: (0.0, 0.0), size: (240.0, 100.0), scroll: 0.0, mouse: None, show: None, preview: None, pick: Some(Box::new(pick)), done: false };
        c.refilter();
        c
    }
    pub fn mnemonics(mut self) -> Self {
        self.mnemonics = true;
        self
    }
    pub fn preview(mut self, f: impl FnMut(&mut App, usize) -> Preview + 'static) -> Self {
        self.show = Some(Box::new(f));
        self
    }

    /// Opens it at a point of the window.
    pub fn open_at(mut self, app: &mut App, at: (f32, f32)) {
        self.at = at;
        app.open_dialog(Box::new(self));
    }
    /// Opens it under the caret of the editor.
    pub fn open(mut self, app: &mut App) {
        let e = app.editor_rect;
        let (x, y) = app.refactor.caret_xy.unwrap_or((e.x + 60.0, e.y + 20.0));
        self.at = (x, y + app.gfx.line_h + 2.0);
        app.ide.hover = None;
        app.mouse_hover = None;
        app.open_dialog(Box::new(self));
    }

    fn refilter(&mut self) {
        let q = self.filter.clone();
        self.shown = (0..self.items.len()).filter(|&i| super::search::match_marks(&self.items[i].label, &q).is_some()).collect();
        self.sel = self.shown.iter().position(|&i| !self.items[i].disabled).unwrap_or(0);
        self.scroll = 0.0;
    }

    /// Height above row `k` for its line and heading.
    fn gap(&self, k: usize) -> f32 {
        match &self.items[self.shown[k]].section {
            Some(_) if !self.filter.is_empty() => 0.0,
            Some(s) => (if k > 0 { LINE } else { 0.0 }) + if s.is_empty() { 0.0 } else { SECTION },
            None => 0.0,
        }
    }
    fn top(&self, k: usize) -> f32 {
        (0..k).map(|i| self.gap(i) + ROW).sum::<f32>() + self.gap(k)
    }
    fn content(&self) -> f32 {
        (0..self.shown.len()).map(|i| self.gap(i) + ROW).sum::<f32>().max(ROW)
    }
    fn view(&self) -> f32 {
        self.size.1 - HEAD - 6.0
    }
    fn mnemonic(&self, k: usize) -> Option<char> {
        (self.mnemonics && k < 36).then(|| b"1234567890ABCDEFGHIJKLMNOPQRSTUVWXYZ"[k] as char)
    }

    fn step(&mut self, by: isize) {
        let n = self.shown.len() as isize;
        if n == 0 {
            return;
        }
        let mut k = self.sel as isize;
        for _ in 0..n {
            k = (k + by).rem_euclid(n);
            if !self.items[self.shown[k as usize]].disabled {
                break;
            }
        }
        self.sel = k as usize;
        self.reveal();
    }
    fn reveal(&mut self) {
        let (top, view) = (self.top(self.sel), self.view());
        self.scroll = self.scroll.clamp((top + ROW - view).max(0.0), top - self.gap(self.sel));
    }

    fn accept(&mut self, app: &mut App, k: usize) {
        let Some(&i) = self.shown.get(k) else { return };
        if self.items[i].disabled {
            return;
        }
        self.done = true;
        app.focus = Focus::Editor;
        if let Some(f) = self.pick.take() {
            f(app, i);
        }
    }

    fn paint_preview(&mut self, app: &mut App, r: R) {
        let (Some(f), Some(&i)) = (self.show.as_mut(), self.shown.get(self.sel)) else { return };
        if self.preview.as_ref().is_none_or(|p| p.0 != i) {
            self.preview = Some((i, f(app, i)));
        }
        let Some((_, lines)) = &self.preview else { return };
        if lines.is_empty() {
            return;
        }
        let t = app.theme;
        const LH: f32 = 18.0;
        let right = app.width - r.r() - 14.0;
        let widest = lines.iter().map(|l| app.gfx.measure(&l.1, if l.0 == '@' { Font::Ui12 } else { Font::Code12 })).fold(0.0, f32::max) + 36.0;
        let (room, left) = if right >= 260.0 || right >= r.x { (right, false) } else { (r.x - 14.0, true) };
        if room < 160.0 {
            return;
        }
        let w = widest.clamp(200.0, 620.0).min(room);
        let n = lines.len().min(24);
        let h = (n as f32 * LH + 14.0).min(app.height - 40.0);
        let p = R::new(if left { r.x - 6.0 - w } else { r.r() + 6.0 }, r.y.min(app.height - 30.0 - h).max(4.0), w, h);
        app.surface(p);
        app.hit(p, Hit::Dialog(H_PREVIEW));
        app.gfx.clip(R::new(p.x + 1.0, p.y + 1.0, p.w - 2.0, p.h - 2.0));
        for (k, (kind, text)) in lines.iter().take(n).enumerate() {
            let y = p.y + 7.0 + k as f32 * LH;
            let bg = match kind {
                '+' => Some(t.success & !0xff | 0x26),
                '-' => Some(t.danger & !0xff | 0x26),
                _ => None,
            };
            if let Some(c) = bg {
                app.gfx.fill(R::new(p.x + 1.0, y, p.w - 2.0, LH), c);
            }
            if *kind == '@' {
                app.gfx.text(text, R::new(p.x + 12.0, y, p.w - 24.0, LH), Font::Ui12, t.fg_muted, Align::Left);
                continue;
            }
            app.gfx.text(&kind.to_string(), R::new(p.x + 8.0, y, 12.0, LH), Font::Code12, t.fg_muted, Align::Left);
            app.gfx.text(text, R::new(p.x + 22.0, y, p.w - 30.0, LH), Font::Code12, t.fg_editor, Align::Left);
        }
        app.gfx.unclip();
    }
}

impl Dialog for Chooser {
    fn chromeless(&self) -> bool {
        true
    }
    fn floating(&self) -> Option<R> {
        Some(R::new(self.at.0.max(1.0), self.at.1.max(1.0), self.size.0, self.size.1))
    }
    fn title(&self) -> String {
        self.title.clone()
    }
    fn size(&self) -> (f32, f32) {
        self.size
    }
    fn prepare(&mut self, app: &mut App) {
        let mut w = app.gfx.measure(&self.title, Font::Ui13Bold) + 40.0 + app.gfx.measure(&self.filter, Font::Ui13);
        for i in &self.items {
            let d = if i.detail.is_empty() { 0.0 } else { app.gfx.measure(&i.detail, Font::Ui12).min(260.0) + 24.0 };
            w = w.max(app.gfx.measure(&i.label, if i.bold { Font::Ui13Bold } else { Font::Ui13 }) + 40.0 + d + if self.mnemonics { 18.0 } else { 0.0 } + if i.icon.is_some() { 24.0 } else { 0.0 });
        }
        let room = app.height - self.at.1 - 12.0;
        let h = (self.content() + HEAD + 6.0).min(MAX_H).min(app.height - 80.0);
        // Above the caret's line when there is no room under it.
        if h > room && self.at.1 > h + app.gfx.line_h + 8.0 && self.mouse.is_none() {
            self.at.1 -= h + app.gfx.line_h + 4.0;
        }
        self.size = (w.clamp(220.0, 560.0), h);
        self.scroll = self.scroll.min((self.content() - self.view()).max(0.0));
    }

    fn paint(&mut self, app: &mut App, r: R) {
        let t = app.theme;
        // The pointer selects only once it moves: the list may open right under it.
        let moved = self.mouse.is_some_and(|m| m != app.mouse);
        self.mouse = Some(app.mouse);
        if let (true, Some(Hit::Dialog(id))) = (moved, app.hover)
            && id >= H_ROW
            && let Some(&i) = self.shown.get((id - H_ROW) as usize)
            && !self.items[i].disabled
        {
            self.sel = (id - H_ROW) as usize;
        }
        app.gfx.text(&self.title, R::new(r.x + 12.0, r.y + 2.0, r.w - 24.0, HEAD - 2.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        if !self.filter.is_empty() {
            let x = r.x + 12.0 + app.gfx.measure(&self.title, Font::Ui13Bold) + 10.0;
            app.gfx.text(&self.filter, R::new(x, r.y + 2.0, r.r() - x - 8.0, HEAD - 2.0), Font::Ui13, t.link, Align::Left);
        }
        let list = R::new(r.x + 1.0, r.y + HEAD, r.w - 2.0, self.view());
        app.gfx.clip(list);
        if self.shown.is_empty() {
            app.gfx.text("Nothing matches", R::new(r.x + 12.0, list.y, r.w - 24.0, ROW), Font::Ui13, t.fg_muted, Align::Left);
        }
        let mut y = list.y - self.scroll;
        for k in 0..self.shown.len() {
            let gap = self.gap(k);
            let row = R::new(r.x + 5.0, y + gap, r.w - 10.0, ROW);
            let head = y;
            y += gap + ROW;
            if row.b() < list.y || head > list.b() {
                continue;
            }
            let it = &self.items[self.shown[k]];
            if gap > 0.0 {
                let mut hy = head;
                if k > 0 {
                    app.gfx.fill(R::new(r.x + 8.0, head + 4.0, r.w - 16.0, 1.0), t.border_popup);
                    hy += LINE;
                }
                if let Some(s) = it.section.as_ref().filter(|s| !s.is_empty()) {
                    app.gfx.text(s, R::new(r.x + 12.0, hy, r.w - 24.0, SECTION), Font::Ui12, t.fg_muted, Align::Left);
                }
            }
            if k == self.sel && !it.disabled {
                app.gfx.fill_round(row, 4.0, t.tree_selected);
            }
            let mut x = row.x + 7.0;
            if let Some(ic) = it.icon {
                app.gfx.icon(ic, t.dark, x, row.y + 4.0, 16.0);
                x += 24.0;
            }
            if let Some(m) = self.mnemonic(k) {
                app.gfx.text(&m.to_string(), R::new(x, row.y, 14.0, ROW), Font::Ui13, t.fg_muted, Align::Left);
                x += 18.0;
            }
            let dw = if it.detail.is_empty() { 0.0 } else { app.gfx.measure(&it.detail, Font::Ui12).min(260.0) + 2.0 };
            let color = if it.disabled { t.fg_faint } else { t.fg_strong };
            app.gfx.text(&it.label, R::new(x, row.y, (row.r() - 8.0 - dw - x).max(20.0), ROW), if it.bold { Font::Ui13Bold } else { Font::Ui13 }, color, Align::Left);
            if dw > 0.0 {
                app.gfx.text(&it.detail, R::new(row.r() - 8.0 - dw, row.y, dw, ROW), Font::Ui12, t.fg_muted, Align::Left);
            }
            let seen = R::new(row.x, row.y.max(list.y), row.w, row.b().min(list.b()) - row.y.max(list.y));
            app.hit(seen, Hit::Dialog(H_ROW + k as u32));
        }
        app.gfx.unclip();
        app.ui_vscroll(list, self.content(), self.scroll, None);
        self.paint_preview(app, r);
    }

    fn click(&mut self, app: &mut App, id: u32, _x: f32, _y: f32, _clicks: u32) {
        if id >= H_ROW {
            self.accept(app, (id - H_ROW) as usize);
        }
    }

    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        let page = ((self.view() / ROW) as usize).max(2) - 1;
        let last = self.shown.len().saturating_sub(1);
        match VIRTUAL_KEY(vk) {
            VK_DOWN => self.step(1),
            VK_UP => self.step(-1),
            VK_NEXT | VK_PRIOR => {
                self.sel = if VIRTUAL_KEY(vk) == VK_NEXT { (self.sel + page).min(last) } else { self.sel.saturating_sub(page) };
                if self.shown.get(self.sel).is_some_and(|&i| self.items[i].disabled) {
                    self.step(if VIRTUAL_KEY(vk) == VK_NEXT { -1 } else { 1 });
                }
                self.reveal();
            }
            VK_HOME => {
                self.sel = last;
                self.step(1);
            }
            VK_END => {
                self.sel = 0;
                self.step(-1);
            }
            VK_RETURN | VK_TAB => self.accept(app, self.sel),
            VK_ESCAPE if !self.filter.is_empty() => {
                self.filter.clear();
                self.refilter();
            }
            VK_ESCAPE => {
                self.done = true;
                app.focus = Focus::Editor;
            }
            VK_BACK if !m.ctrl => {
                self.filter.pop();
                self.refilter();
            }
            _ => return false,
        }
        true
    }

    fn char(&mut self, app: &mut App, ch: char) -> bool {
        if self.mnemonics {
            let up = ch.to_ascii_uppercase();
            if let Some(k) = (0..self.shown.len()).find(|&k| self.mnemonic(k) == Some(up)) {
                self.accept(app, k);
            }
            return true;
        }
        if ch != ' ' || !self.filter.is_empty() {
            self.filter.push(ch);
            self.refilter();
        }
        true
    }

    fn wheel(&mut self, _app: &mut App, _x: f32, _y: f32, lines: f32) {
        self.scroll = (self.scroll + lines * 20.0).clamp(0.0, (self.content() - self.view()).max(0.0));
    }
    fn takes_tab(&self) -> bool {
        true
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}
