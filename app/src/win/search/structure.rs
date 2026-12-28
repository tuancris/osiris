//! File Structure (Ctrl+F12): the symbols of the active file, filtered as you type.

use super::super::app::{App, Focus, Hit};
use super::super::gfx::{Align, Font, R};
use super::super::input::Mods;
use super::super::panel::Dialog;
use super::super::ui::TextField;
use super::{List, Shell, fuzzy_text, match_marks, search_field_plain};
use crate::icons::{self, Icon};
use crate::model::{lsp::Symbol, outline};
use std::any::Any;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const HEADER: u32 = 1;
const FIELD: u32 = 2;
const CLEAR: u32 = 3;
const ROWS: u32 = 100;

/// The node icon of an LSP symbol kind.
pub fn icon(kind: u8) -> Icon {
    match kind {
        5 | 23 => icons::N_CLASS,
        6 => icons::N_METHOD,
        9 => icons::N_CONSTRUCTOR,
        7 | 20 => icons::N_PROPERTY,
        8 => icons::N_FIELD,
        10 | 22 => icons::N_ENUM,
        11 => icons::N_INTERFACE,
        12 => icons::N_FUNCTION,
        14 => icons::N_CONSTANT,
        2..=4 => icons::MODULE,
        26 => icons::N_TYPE,
        _ => icons::N_VARIABLE,
    }
}

struct Item {
    name: String,
    detail: String,
    kind: u8,
    line: u32,
    end: u32,
    depth: usize,
}

fn flat(out: &mut Vec<Item>, items: &[Symbol], depth: usize) {
    for s in items {
        out.push(Item { name: s.name.clone(), detail: s.detail.clone(), kind: s.kind, line: s.line, end: s.end_line, depth });
        flat(out, &s.children, depth + 1);
    }
}

pub struct FileStructure {
    shell: Shell,
    title: String,
    items: Vec<Item>,
    shown: Vec<usize>,
    query: TextField,
    field_r: R,
    list: List,
    closed: bool,
}

impl FileStructure {
    fn new(a: &App) -> Option<Self> {
        let d = a.doc().filter(|d| d.page.is_none())?;
        let path = d.doc.path.clone().unwrap_or_else(|| d.doc.title().into());
        let mut items = Vec::new();
        if d.doc.rope.len_bytes() <= 4 * 1024 * 1024 {
            flat(&mut items, &outline::symbols(&path, &d.doc.rope.to_string()), 0);
        }
        let line = d.doc.line_col(d.doc.caret).0 as u32;
        // The innermost symbol around the caret is selected, like IDEA.
        let at = items.iter().rposition(|i| i.line <= line && line <= i.end).unwrap_or(0);
        let shown: Vec<usize> = (0..items.len()).collect();
        let mut s = Self {
            shell: Shell::new(a, "structure.size", (540.0, 480.0), (320.0, 200.0), 92.0),
            title: d.doc.title(),
            items,
            shown,
            query: TextField::new("").placeholder("Type to filter symbols"),
            field_r: R::default(),
            list: List::default(),
            closed: false,
        };
        s.list.sel = at;
        Some(s)
    }

    /// Matches keep the classes around them.
    fn filter(&mut self) {
        let q = self.query.text.trim().to_owned();
        let hit: Vec<bool> = self.items.iter().map(|i| match_marks(&i.name, &q).is_some()).collect();
        let mut keep = hit.clone();
        for i in 0..self.items.len() {
            if hit[i] {
                let mut depth = self.items[i].depth;
                for j in (0..i).rev() {
                    if depth == 0 {
                        break;
                    }
                    if self.items[j].depth < depth {
                        keep[j] = true;
                        depth = self.items[j].depth;
                    }
                }
            }
        }
        self.shown = (0..self.items.len()).filter(|&i| keep[i]).collect();
        let first = self.shown.iter().position(|&i| hit[i]).unwrap_or(0);
        self.list.select(first, self.shown.len());
    }

    fn accept(&mut self, a: &mut App) {
        let Some(line) = self.shown.get(self.list.sel).map(|&i| self.items[i].line as usize) else { return };
        self.closed = true;
        a.nav_mark();
        if let Some(d) = a.doc_mut() {
            let line = line.min(d.doc.line_count().saturating_sub(1));
            let text = d.doc.rope.line(line).to_string();
            let col = text.chars().take_while(|c| c.is_whitespace()).count();
            let p = d.doc.pos(line, col.min(d.doc.line_len(line)));
            d.doc.extra.clear();
            (d.doc.caret, d.doc.anchor) = (p, p);
        }
        a.focus = Focus::Editor;
        a.ensure_caret_visible();
    }
}

impl App {
    pub(crate) fn open_file_structure(&mut self) {
        match FileStructure::new(self) {
            Some(d) => self.open_dialog(Box::new(d)),
            None => self.flash("Open a file to see its structure"),
        }
    }
}

impl Dialog for FileStructure {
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
        "File Structure".into()
    }
    fn size(&self) -> (f32, f32) {
        (self.shell.r.w, self.shell.r.h)
    }
    fn done(&self) -> bool {
        self.closed
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == FIELD
    }
    fn paint(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        a.push_hit(R::new(r.x, r.y, r.w, 32.0), Hit::Dialog(HEADER));
        a.gfx.text(&self.title, R::new(r.x + 14.0, r.y, r.w - 100.0, 32.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        a.gfx.text(&crate::win::settings::shortcut_text("Ctrl+F12"), R::new(r.x, r.y, r.w - 14.0, 32.0), Font::Ui12, t.fg_faint, Align::Right);
        a.gfx.fill(R::new(r.x, r.y + 32.0, r.w, 1.0), t.border_popup);
        a.gfx.icon(icons::SEARCH, t.dark, r.x + 13.0, r.y + 41.0, 14.0);
        self.field_r = search_field_plain(a, &mut self.query, R::new(r.x + 26.0, r.y + 33.0, r.w - 32.0, 30.0), true, &Hit::Dialog, FIELD, None, Some(CLEAR), &[]);
        a.gfx.fill(R::new(r.x, r.y + 63.0, r.w, 1.0), t.border_popup);
        let view = R::new(r.x + 6.0, r.y + 68.0, r.w - 12.0, r.h - 76.0);
        if self.shown.is_empty() {
            a.ui_empty(view, if self.items.is_empty() { "No symbols" } else { "Nothing found" }, &[]);
        }
        let q = self.query.text.trim().to_owned();
        a.gfx.clip(view);
        for (n, row) in self.list.visible(view, 24.0, self.shown.len()) {
            let i = &self.items[self.shown[n]];
            let hit = Hit::Dialog(ROWS + n as u32);
            if n == self.list.sel {
                a.gfx.fill_round(row, 4.0, t.tree_selected)
            } else if a.hover_is(hit) {
                a.gfx.fill_round(row, 4.0, t.tree_hover)
            }
            let x = row.x + 8.0 + i.depth as f32 * crate::win::shell::tree_step();
            a.gfx.icon(icon(i.kind), t.dark, x, row.y + 4.0, 16.0);
            let marks = match_marks(&i.name, &q).unwrap_or_default();
            let w = fuzzy_text(a, &i.name, &marks, R::new(x + 22.0, row.y, (row.r() - x - 26.0).max(0.0), row.h), Font::Ui13, t.fg_strong);
            let dx = x + 28.0 + w;
            if dx < row.r() - 20.0 {
                a.gfx.text(&i.detail, R::new(dx, row.y, row.r() - dx - 6.0, row.h), Font::Ui13, t.fg_muted, Align::Left);
            }
            a.push_hit(row, hit);
        }
        a.gfx.unclip();
        a.ui_vscroll(view, self.shown.len() as f32 * 24.0, self.list.scroll, None);
        self.shell.grip(a, r);
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            HEADER => self.shell.press(x, y, false),
            super::CORNER => self.shell.press(x, y, true),
            FIELD => self.query.click(a, self.field_r, x, y, false, clicks),
            CLEAR => {
                self.query.set("");
                self.filter();
            }
            ROWS.. => {
                self.list.select((id - ROWS) as usize, self.shown.len());
                if clicks == 2 {
                    self.accept(a);
                }
            }
            _ => {}
        }
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        self.shell.drag(a, x, y);
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) {
        self.list.wheel(lines, self.shown.len());
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE => {
                self.closed = true;
                a.focus = Focus::Editor;
                true
            }
            VK_RETURN => {
                self.accept(a);
                true
            }
            _ if self.list.key(vk, self.shown.len()) => true,
            _ => {
                let before = self.query.text.clone();
                let used = self.query.key(vk, m, a.hwnd);
                if before != self.query.text {
                    self.filter();
                }
                used
            }
        }
    }
    fn char(&mut self, _: &mut App, ch: char) -> bool {
        let used = self.query.char(ch);
        if used {
            self.filter();
        }
        used
    }
}
