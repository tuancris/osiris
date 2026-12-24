//! Bookmark popups: the mnemonic chooser (Ctrl+F11) and the bookmark list (Shift+F11).

use super::super::actions::gaps;
use super::super::app::{App, Focus, Hit};
use super::super::gfx::{Align, Font, R};
use super::super::input::Mods;
use super::super::panel::Dialog;
use super::super::search::{CORNER, List, Preview, Shell, bar_grab, bar_scroll};
use super::super::tools::Tool;
use super::super::ui::TextField;
use super::bookmarks::{assign, badge, describe_dialog, descriptions, load, locate, open_line, read_lines, remove, sorted};
use super::{plural, rel, split_rel};
use crate::icons;
use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::mpsc;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const KEYS: u32 = 100;
const FIELD: u32 = 1;
const CELL: f32 = 30.0;
const W: f32 = 356.0;
const H: f32 = 232.0;

/// Ctrl+F11 on the caret's line.
pub fn choose(a: &mut App) {
    load(a);
    let Some(d) = a.doc().filter(|d| d.page.is_none()) else { return };
    let Some(p) = d.doc.path.clone() else { return };
    let line = d.doc.line_col(d.doc.caret).0;
    let at = a.refactor.caret_xy;
    choose_for(a, p, line, at);
}
pub fn choose_for(a: &mut App, path: PathBuf, line: usize, at: Option<(f32, f32)>) {
    let used = gaps::mnemonics(a);
    let current = used.iter().find(|(_, (p, l))| *p == path && *l == line).map(|(c, _)| *c);
    let marked = a.ide.bookmarks.get(&path).is_some_and(|s| s.contains(&line));
    let (x, y) = at.map_or(((a.width - W) / 2.0, a.height / 3.0), |(x, y)| (x, y + a.gfx.line_h + 4.0));
    let about = descriptions(a).remove(&(path.clone(), line)).unwrap_or_default();
    let c = Chooser {
        title: if !marked { "Add Mnemonic Bookmark" } else if current.is_some() { "Change Mnemonic" } else { "Assign Mnemonic" },
        r: R::new(x.min(a.width - W - 8.0).max(8.0).round(), y.min(a.height - H - 8.0).max(8.0).round(), W, H),
        path,
        line,
        current,
        used,
        marked,
        about: TextField::new(about).placeholder("Description"),
        typing: false,
        field_r: R::default(),
        closed: false,
    };
    a.open_dialog(Box::new(c));
}

pub struct Chooser {
    pub title: &'static str,
    r: R,
    path: PathBuf,
    line: usize,
    pub current: Option<char>,
    used: BTreeMap<char, (PathBuf, usize)>,
    marked: bool,
    about: TextField,
    /// The description has the keyboard; else a key picks a mnemonic.
    typing: bool,
    field_r: R,
    closed: bool,
}
impl Chooser {
    fn pick(&mut self, a: &mut App, ch: char) {
        self.closed = true;
        assign(a, &self.path, self.line, Some(ch), &self.about.text);
        a.flash(format!("Bookmark {ch} set"));
    }
}

impl Dialog for Chooser {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn chromeless(&self) -> bool {
        true
    }
    fn floating(&self) -> Option<R> {
        Some(self.r)
    }
    fn title(&self) -> String {
        self.title.into()
    }
    fn size(&self) -> (f32, f32) {
        (W, H)
    }
    fn done(&self) -> bool {
        self.closed
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == FIELD
    }
    fn paint(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        a.gfx.text(self.title, R::new(r.x + 14.0, r.y + 4.0, r.w - 28.0, 28.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        let mut key = |a: &mut App, ch: char, x: f32, y: f32| {
            let b = R::new(x, y, CELL - 4.0, CELL - 4.0);
            let hit = Hit::Dialog(KEYS + ch as u32);
            let taken = self.used.contains_key(&ch) && self.current != Some(ch);
            if self.current == Some(ch) {
                a.gfx.fill_round(b, 4.0, t.accent);
            } else if a.hover_is(hit) {
                a.gfx.fill_round(b, 4.0, t.tree_hover);
            } else if taken {
                a.gfx.fill_round(b, 4.0, if t.dark { 0x5e4d33ff } else { 0xfaeccfff });
            }
            a.gfx.stroke_round(b, 4.0, if taken { t.warning } else { t.border_popup }, 1.0);
            a.gfx.text(&ch.to_string(), b, Font::Ui13, if self.current == Some(ch) { 0xffffffff } else { t.fg_strong }, Align::Center);
            a.push_hit(b, hit);
        };
        let top = r.y + 36.0;
        for (i, c) in "1234567890".chars().enumerate() {
            key(a, c, r.x + 14.0 + (i % 3) as f32 * CELL, top + (i / 3) as f32 * CELL);
        }
        for (i, c) in ('A'..='Z').enumerate() {
            key(a, c, r.x + 128.0 + (i % 7) as f32 * CELL, top + (i / 7) as f32 * CELL);
        }
        let y = top + 4.0 * CELL + 6.0;
        self.field_r = R::new(r.x + 14.0, y, r.w - 28.0, 28.0);
        a.ui_field(&mut self.about, self.field_r, self.typing, Hit::Dialog(FIELD));
        let y = y + 38.0;
        let mut x = r.x + 14.0;
        for (s, c) in [("Assigned bookmark", t.warning), ("Current bookmark", t.accent)] {
            a.gfx.ellipse(x + 4.0, y + 8.0, 4.0, c);
            a.gfx.text(s, R::new(x + 14.0, y - 1.0, 140.0, 18.0), Font::Ui12, t.fg_muted, Align::Left);
            x += a.gfx.measure(s, Font::Ui12) + 34.0;
        }
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        self.typing = id == FIELD;
        if id == FIELD {
            self.about.click(a, self.field_r, x, y, false, n);
        } else if let Some(c) = id.checked_sub(KEYS).and_then(char::from_u32).filter(char::is_ascii_alphanumeric) {
            self.pick(a, c);
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE => {
                self.closed = true;
                true
            }
            VK_TAB => {
                self.typing = !self.typing;
                true
            }
            VK_RETURN => {
                // Without a mnemonic: a plain bookmark with this description.
                if self.typing || self.marked {
                    self.closed = true;
                    assign(a, &self.path, self.line, self.current, &self.about.text);
                }
                true
            }
            _ if self.typing => self.about.key(vk, m, a.hwnd),
            _ => false,
        }
    }
    fn char(&mut self, a: &mut App, ch: char) -> bool {
        if self.typing {
            return self.about.char(ch);
        }
        let c = ch.to_ascii_uppercase();
        if c.is_ascii_alphanumeric() {
            self.pick(a, c);
            return true;
        }
        false
    }
}

// ----------------------------------------------------------------- the list

const HEADER: u32 = 2;
const SPLIT: u32 = 3;
const BAR: u32 = 4;
const PREVIEW: u32 = 5;
const PREVIEW_BAR: u32 = 6;
const ROWS: u32 = 1000;

pub struct Row {
    pub path: PathBuf,
    /// `None`: the file above its lines (or a folder).
    pub line: Option<usize>,
    pub mnemonic: Option<char>,
    text: String,
    dir: bool,
}

pub struct Marks {
    shell: Shell,
    pub rows: Vec<Row>,
    pub list: List,
    preview: Preview,
    texts: HashMap<PathBuf, HashMap<usize, String>>,
    rx: Option<mpsc::Receiver<HashMap<PathBuf, HashMap<usize, String>>>>,
    split: f32,
    drag: u32,
    grab: f32,
    area: R,
    closed: bool,
}

/// Shift+F11.
pub fn list(a: &mut App) {
    load(a);
    let mut m = Marks {
        shell: Shell::new(a, "bookmarks.popup.size", (820.0, 440.0), (340.0, 260.0), 90.0),
        rows: Vec::new(),
        list: List::default(),
        preview: Preview::default(),
        texts: HashMap::new(),
        rx: None,
        split: crate::state::get("bookmarks.popup.split").and_then(|v| v.parse().ok()).unwrap_or(0.38f32).clamp(0.2, 0.8),
        drag: 0,
        grab: 0.0,
        area: R::default(),
        closed: false,
    };
    m.fill(a);
    m.list.sel = m.rows.iter().position(|r| r.line.is_some()).unwrap_or(0);
    let missing: HashMap<PathBuf, BTreeSet<usize>> = a.ide.bookmarks.iter().filter(|(p, _)| open_line(a, p, 0).is_none()).map(|(p, s)| (p.clone(), s.clone())).collect();
    if !missing.is_empty() {
        m.rx = Some(read_lines(a, missing));
    }
    a.open_dialog(Box::new(m));
}

impl Marks {
    fn fill(&mut self, a: &App) {
        let (names, about) = (gaps::mnemonics(a), descriptions(a));
        self.rows.clear();
        for (p, line) in sorted(a) {
            let dir = line == 0 && p.is_dir();
            if self.rows.last().is_none_or(|r| r.path != p) {
                self.rows.push(Row { text: rel(a, &p), path: p.clone(), line: None, mnemonic: None, dir });
            }
            if !dir {
                let text = about.get(&(p.clone(), line)).cloned().or_else(|| open_line(a, &p, line)).or_else(|| self.texts.get(&p)?.get(&line).cloned()).unwrap_or_default();
                let mnemonic = names.iter().find(|(_, (q, l))| *q == p && *l == line).map(|(c, _)| *c);
                self.rows.push(Row { path: p, line: Some(line), mnemonic, text, dir });
            }
        }
        self.list.sel = self.list.sel.min(self.rows.len().saturating_sub(1));
    }
    fn accept(&mut self, a: &mut App) {
        let Some(r) = self.rows.get(self.list.sel) else { return };
        self.closed = true;
        match r.line {
            Some(l) => super::go(a, Tool::Bookmarks, &r.path.clone(), l, 0, true),
            None if r.dir => locate(a, &r.path.clone()),
            None => {
                a.open_file(&r.path.clone());
                a.focus = Focus::Editor;
            }
        }
    }
    fn content(&self) -> f32 {
        self.rows.len() as f32 * 24.0
    }
}

impl Dialog for Marks {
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
        "Bookmarks".into()
    }
    fn size(&self) -> (f32, f32) {
        (self.shell.r.w, self.shell.r.h)
    }
    fn done(&self) -> bool {
        self.closed
    }
    fn split_cursor(&self, id: u32) -> bool {
        id == SPLIT
    }
    fn poll(&mut self, a: &mut App) {
        if let Some(t) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.rx = None;
            self.texts = t;
            self.fill(a);
        }
    }
    fn paint(&mut self, a: &mut App, r: R) {
        // A description may have been edited in a dialog above.
        if self.rows.iter().filter(|r| r.line.is_some() || r.dir).count() != a.ide.bookmarks.values().map(|s| s.len()).sum::<usize>() || self.drag == u32::MAX {
            self.fill(a);
            self.drag = 0;
        }
        let t = a.theme;
        a.push_hit(R::new(r.x, r.y, r.w, 32.0), Hit::Dialog(HEADER));
        a.gfx.text("Bookmarks", R::new(r.x + 14.0, r.y, r.w - 120.0, 32.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        let n = self.rows.iter().filter(|r| r.line.is_some() || r.dir).count();
        a.gfx.text(&plural(n, "bookmark"), R::new(r.x, r.y, r.w - 14.0, 32.0), Font::Ui12, t.fg_faint, Align::Right);
        a.gfx.fill(R::new(r.x, r.y + 32.0, r.w, 1.0), t.border_popup);
        let body = R::new(r.x, r.y + 33.0, r.w, r.h - 39.0);
        self.area = body;
        if self.rows.is_empty() {
            a.ui_empty(body, "No bookmarks", &[]);
            self.shell.grip(a, r);
            return;
        }
        let w = (body.w * self.split).round();
        let view = R::new(body.x + 5.0, body.y + 4.0, w - 10.0, body.h - 4.0);
        a.gfx.clip(view);
        for (n, row) in self.list.visible(view, 24.0, self.rows.len()) {
            let e = &self.rows[n];
            let hit = Hit::Dialog(ROWS + n as u32);
            if n == self.list.sel {
                a.gfx.fill_round(row, 4.0, t.tree_selected)
            } else if a.hover_is(hit) {
                a.gfx.fill_round(row, 4.0, t.tree_hover)
            }
            let y = row.y.max(view.y);
            a.push_hit(R::new(row.x, y, row.w, (row.b().min(view.b()) - y).max(0.0)), hit);
            let mut x = row.x + 6.0;
            match e.line {
                None => {
                    let (dir, name) = split_rel(&e.text);
                    a.gfx.icon(if e.dir { icons::FOLDER16 } else { icons::for_file(name) }, t.dark, x, row.y + 4.0, 16.0);
                    x += 21.0;
                    a.gfx.text(name, R::new(x, row.y, (row.r() - x).max(0.0), row.h), Font::Ui13, t.fg_strong, Align::Left);
                    x += a.gfx.measure(name, Font::Ui13) + 8.0;
                    if x < row.r() - 10.0 {
                        a.gfx.text(dir, R::new(x, row.y, row.r() - x - 4.0, row.h), Font::Ui12, t.fg_muted, Align::Left);
                    }
                }
                Some(l) => {
                    x += 16.0;
                    badge(a, x, row.y + 4.0, e.mnemonic);
                    let num = (l + 1).to_string();
                    let nw = a.gfx.measure(&num, Font::Ui12) + 10.0;
                    let text = if e.text.is_empty() { "(empty line)" } else { &e.text };
                    a.gfx.text(text, R::new(x + 21.0, row.y, (row.r() - x - 25.0 - nw).max(0.0), row.h), Font::Ui13, t.fg_strong, Align::Left);
                    a.gfx.text(&num, R::new(row.r() - nw - 8.0, row.y, nw, row.h), Font::Ui12, t.fg_muted, Align::Right);
                }
            }
        }
        a.gfx.unclip();
        a.ui_vscroll(view, self.content(), self.list.scroll, (self.content() > view.h).then_some(Hit::Dialog(BAR)));
        let pr = R::new(body.x + w + 1.0, body.y, (body.w - w - 2.0).max(0.0), body.h);
        a.gfx.fill(R::new(pr.x - 1.0, pr.y, 1.0, pr.h), t.border_popup);
        match self.rows.get(self.list.sel).filter(|e| !e.dir) {
            Some(e) => {
                self.preview.show(a, &e.path, e.line.unwrap_or(0));
                self.preview.paint_marked(a, pr, &|_, _| Vec::new(), Hit::Dialog(PREVIEW), Some(Hit::Dialog(PREVIEW_BAR)));
            }
            None => self.preview.clear(),
        }
        a.push_hit(R::new(pr.x - 4.0, pr.y, 7.0, pr.h), Hit::Dialog(SPLIT));
        self.shell.grip(a, r);
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        self.shell.release();
        self.drag = id;
        match id {
            HEADER => self.shell.press(x, y, false),
            CORNER => self.shell.press(x, y, true),
            BAR => {
                self.grab = bar_grab(self.list.view, self.content(), self.list.scroll, y);
                self.drag(a, x, y);
            }
            PREVIEW_BAR => self.preview.bar_press(a, y),
            PREVIEW if n == 2 => self.accept(a),
            ROWS.. => {
                self.list.select((id - ROWS) as usize, self.rows.len());
                if n == 2 {
                    self.accept(a);
                }
            }
            _ => {}
        }
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        match self.drag {
            HEADER | CORNER => {
                self.shell.drag(a, x, y);
            }
            BAR => self.list.scroll = bar_scroll(self.list.view, self.content(), y, self.grab),
            PREVIEW_BAR => self.preview.bar_drag(a, y),
            SPLIT => {
                self.split = ((x - self.area.x) / self.area.w.max(1.0)).clamp(0.2, 0.8);
                crate::state::set("bookmarks.popup.split", &format!("{:.2}", self.split));
            }
            _ => {}
        }
    }
    fn wheel(&mut self, a: &mut App, x: f32, y: f32, lines: f32) {
        if a.hit_rect(Hit::Dialog(PREVIEW)).contains(x, y) { self.preview.wheel(a, lines) } else { self.list.wheel(lines, self.rows.len()) }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE => self.closed = true,
            VK_RETURN | VK_F4 => self.accept(a),
            VK_DELETE | VK_BACK if !m.ctrl && !m.alt => {
                let Some(r) = self.rows.get(self.list.sel) else { return true };
                let marks: Vec<(PathBuf, usize)> = match r.line {
                    Some(l) => vec![(r.path.clone(), l)],
                    None => a.ide.bookmarks.get(&r.path).into_iter().flatten().map(|l| (r.path.clone(), *l)).collect(),
                };
                remove(a, &marks);
                self.fill(a);
            }
            VK_F2 => {
                if let Some((p, l)) = self.rows.get(self.list.sel).and_then(|r| Some((r.path.clone(), r.line?))) {
                    let d = describe_dialog(a, p, l);
                    // Filled again when the dialog above closes.
                    self.drag = u32::MAX;
                    a.open_child_dialog(Box::new(d));
                }
            }
            _ => return self.list.key(vk, self.rows.len()),
        }
        true
    }
    /// A mnemonic jumps to its bookmark, as in IDEA.
    fn char(&mut self, a: &mut App, ch: char) -> bool {
        let c = ch.to_ascii_uppercase();
        if gaps::mnemonics(a).contains_key(&c) {
            self.closed = true;
            gaps::jump_mnemonic(a, c);
            return true;
        }
        false
    }
}
