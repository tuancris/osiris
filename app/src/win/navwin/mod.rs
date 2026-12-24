//! The navigation tool windows: Find Usages, Find, Structure, Bookmarks, TODO and Hierarchy,
//! and their popups. They share the tree ([`tree`]), the button rail, the content tabs in the
//! header and the source preview ([`Side`]) defined here.

use super::app::{App, Focus, Hit};
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::menu::{Action, MenuItem};
use super::panel::Panel;
use super::search::{LineColors, Preview, code_line, fuzzy_text};
use super::tools::Tool;
use crate::icons::{self, Icon};
use std::cell::Cell;
use std::path::Path;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub mod bookmarks;
pub mod bookmark_popups;
pub mod find;
pub mod hierarchy;
pub mod structure;
#[cfg(test)]
mod tests;
pub mod todo;
pub mod todo_settings;
pub mod tree;
pub mod usages;
pub mod usages_popup;

pub const RAIL_MORE: u32 = 99;
pub const TREE_AREA: u32 = 100;
pub const TREE_BAR: u32 = 101;
pub const SPLIT: u32 = 102;
pub const PREVIEW: u32 = 103;
pub const PREVIEW_BAR: u32 = 104;
pub const TAB: u32 = 200;
pub const TAB_CLOSE: u32 = 300;
/// Menu actions common to the windows.
pub const JUMP: u32 = 1000;
pub const COPY: u32 = 1001;
pub const EXCLUDE: u32 = 1002;
pub const SHOW_PREVIEW: u32 = 1003;
pub const SINGLE_CLICK: u32 = 1004;
pub const AUTOSCROLL: u32 = 1005;
pub const CLOSE_TAB: u32 = 1010;
pub const CLOSE_ALL: u32 = 1011;
pub const CLOSE_OTHERS: u32 = 1012;
pub const PIN_TAB: u32 = 1013;
pub const ROWS: u32 = 10_000;

pub const RAIL_W: f32 = 34.0;

thread_local! {
    /// The window Next / Previous Occurrence walks through.
    static LAST: Cell<Option<Tool>> = const { Cell::new(None) };
}

pub fn create(t: Tool) -> Option<Box<dyn Panel>> {
    Some(match t {
        Tool::FindUsages => Box::new(usages::Usages::new()),
        Tool::Find => Box::new(find::Find::new()),
        Tool::Structure => Box::new(structure::Structure::new()),
        Tool::Bookmarks => Box::new(bookmarks::Bookmarks::new()),
        Tool::Todo => Box::new(todo::Todo::new()),
        Tool::Hierarchy => Box::new(hierarchy::Hierarchy::new()),
        _ => return None,
    })
}

/// The windows made here; they start over with another project.
pub fn owns(t: Tool) -> bool {
    matches!(t, Tool::FindUsages | Tool::Find | Tool::Structure | Tool::Bookmarks | Tool::Todo | Tool::Hierarchy)
}

/// A yes/no option of these windows kept in `state.ini`.
pub fn opt(key: &str, default: bool) -> bool {
    crate::state::get(key).map_or(default, |v| v == "1")
}
pub fn set_opt(key: &str, on: bool) {
    crate::state::set(key, if on { "1" } else { "0" });
}

pub fn use_tool(t: Tool) {
    LAST.with(|l| l.set(Some(t)));
}

// ------------------------------------------------------------------ commands

/// Occurrence steps reach the panels as these `Panel::action` ids.
pub const NEXT: u32 = 1;
pub const PREV: u32 = 2;

pub fn supports(a: &App, id: &str) -> Option<(bool, &'static str)> {
    let file = a.doc().is_some_and(|d| d.doc.path.is_some() && d.page.is_none());
    Some(match id {
        "find.usages" => (file, "Alt+F7"),
        "find.showUsages" => (file, "Ctrl+Alt+F7"),
        "navigate.typeHierarchy" => (file, "Ctrl+H"),
        "navigate.callHierarchy" => (file, "Ctrl+Alt+H"),
        "navigate.methodHierarchy" => (file, "Ctrl+Shift+H"),
        "navigate.nextOccurrence" => (LAST.get().is_some(), "Ctrl+Alt+Down"),
        "navigate.prevOccurrence" => (LAST.get().is_some(), "Ctrl+Alt+Up"),
        "navigate.toggleBookmark" => (file, "F11"),
        "navigate.toggleBookmarkWithMnemonic" => (file, "Ctrl+F11"),
        "navigate.showBookmarks" => (a.project.is_some(), "Shift+F11"),
        _ => return None,
    })
}
/// Runs `id` when it is one of the commands above.
pub fn execute(id: &str) -> bool {
    super::with_app(|a| {
        let Some((on, _)) = supports(a, id) else { return false };
        if on {
            run(a, id);
        }
        true
    })
    .unwrap_or(false)
}

fn run(a: &mut App, id: &str) {
    match id {
        "find.usages" => {
            a.find_usages();
        }
        "find.showUsages" => usages_popup::open(a),
        "navigate.typeHierarchy" => hierarchy::open(a, hierarchy::Mode::Type),
        "navigate.callHierarchy" => hierarchy::open(a, hierarchy::Mode::Call),
        "navigate.methodHierarchy" => hierarchy::open(a, hierarchy::Mode::Method),
        "navigate.nextOccurrence" | "navigate.prevOccurrence" => {
            if let Some(t) = LAST.get() {
                a.with_panel(t, |p, a| p.action(a, if id.ends_with("nextOccurrence") { NEXT } else { PREV }));
            }
        }
        "navigate.toggleBookmark" => bookmarks::toggle_at_caret(a),
        "navigate.toggleBookmarkWithMnemonic" => bookmark_popups::choose(a),
        "navigate.showBookmarks" => bookmark_popups::list(a),
        _ => {}
    }
}

/// The command of a key press, in the editor or one of these windows.
pub fn key(a: &App, vk: u16, m: &Mods) -> Option<&'static str> {
    let here = match a.focus {
        Focus::Editor => a.doc().is_some(),
        Focus::Panel(t) => owns(t),
        _ => false,
    };
    if !here || a.popup.is_some() || a.dialog.is_some() {
        return None;
    }
    let editor = a.focus == Focus::Editor;
    let id = match (m.ctrl, m.shift, m.alt, VIRTUAL_KEY(vk)) {
        (true, false, true, VK_DOWN) => "navigate.nextOccurrence",
        (true, false, true, VK_UP) => "navigate.prevOccurrence",
        (false, false, true, VK_F7) if editor => "find.usages",
        (true, false, true, VK_F7) if editor => "find.showUsages",
        (true, false, false, VK_H) if editor => "navigate.typeHierarchy",
        (true, false, true, VK_H) if editor => "navigate.callHierarchy",
        (true, true, false, VK_H) if editor => "navigate.methodHierarchy",
        (false, false, false, VK_F11) if editor => "navigate.toggleBookmark",
        (true, false, false, VK_F11) if editor => "navigate.toggleBookmarkWithMnemonic",
        (false, true, false, VK_F11) => "navigate.showBookmarks",
        _ => return None,
    };
    supports(a, id).filter(|s| s.0).map(|_| id)
}

// ---------------------------------------------------------------- navigation

/// Opens a place (char column). Without `focus` the keyboard stays in `tool`.
pub fn go(a: &mut App, tool: Tool, path: &Path, line: usize, col: usize, focus: bool) {
    if !a.docs.iter().any(|d| d.doc.path.as_deref() == Some(path)) && !path.is_file() {
        a.flash("File no longer exists");
        return;
    }
    a.goto(path, line, col);
    a.ensure_caret_visible();
    if !focus {
        a.focus = Focus::Panel(tool);
    }
}

/// Text of the open files, over what is on disk.
pub fn overlay(a: &App) -> std::collections::HashMap<std::path::PathBuf, String> {
    a.docs.iter().filter(|d| d.doc.dirty()).filter_map(|d| Some((d.doc.path.clone()?, d.doc.rope.to_string()))).collect()
}
pub fn rel(a: &App, p: &Path) -> String {
    crate::model::nav::search::rel_path(a.project.as_deref().unwrap_or(Path::new("")), p)
}
/// ("hr/models", "employee.py")
pub fn split_rel(rel: &str) -> (&str, &str) {
    rel.rsplit_once('/').unwrap_or(("", rel))
}
/// "1 usage", "3 usages".
pub fn plural(n: usize, one: &str) -> String {
    let es = one.ends_with("ch");
    format!("{n} {one}{}", if n == 1 { "" } else if es { "es" } else { "s" })
}

/// Asks where to save `text` (Export to Text File).
pub fn export(a: &mut App, name: &str, text: String) {
    let at = a.project.clone().unwrap_or_else(std::env::temp_dir).join(name);
    a.open_dialog(Box::new(super::dialogs::InputDialog::new("Export to Text File", "Export to file:", &at.display().to_string(), move |a, v| {
        let p = std::path::PathBuf::from(v.trim());
        match std::fs::write(&p, &text) {
            Ok(()) => a.flash(format!("Exported to {}", p.display())),
            Err(e) => a.notice("Cannot export", format!("{}: {e}", p.display()), 2, vec![]),
        }
    })));
}

// ------------------------------------------------------------------- painting

/// Paints a label with its speed search marks; returns its width.
pub fn label(a: &App, text: &str, r: R, marks: &[usize], color: u32) -> f32 {
    if r.w <= 0.0 {
        return 0.0;
    }
    if !marks.is_empty() {
        return fuzzy_text(a, text, marks, r, Font::Ui13, color).min(r.w);
    }
    a.gfx.text(text, r, Font::Ui13, color, Align::Left);
    a.gfx.measure(text, Font::Ui13).min(r.w)
}

/// Icon, name, muted details and a faint count: a group or file row.
#[allow(clippy::too_many_arguments)]
pub fn group_row(a: &App, r: R, ic: Option<Icon>, name: &str, marks: &[usize], detail: &str, count: &str, struck: bool) {
    let t = a.theme;
    let mut x = r.x;
    if let Some(ic) = ic {
        a.gfx.icon(ic, t.dark, x, r.y + 4.0, 16.0);
        x += 21.0;
    }
    let w = label(a, name, R::new(x, r.y, r.r() - x, r.h), marks, if struck { t.fg_muted } else { t.fg_strong });
    if struck {
        a.gfx.fill(R::new(x, r.y + r.h / 2.0, w, 1.0), t.fg_muted);
    }
    x += w + 8.0;
    for (s, c) in [(detail, t.fg_muted), (count, t.fg_faint)] {
        if !s.is_empty() && x < r.r() - 12.0 {
            a.gfx.text(s, R::new(x, r.y, r.r() - x, r.h), Font::Ui13, c, Align::Left);
            x += a.gfx.measure(s, Font::Ui13) + 8.0;
        }
    }
}

/// A line number and the coloured line, `marks` are byte ranges of `text`.
#[allow(clippy::too_many_arguments)]
pub fn code_row(a: &App, colors: &mut LineColors, path: &Path, line: usize, text: &str, marks: &[(usize, usize)], r: R, struck: bool) {
    let t = a.theme;
    let num = (line + 1).to_string();
    let nw = a.gfx.measure(&num, Font::Ui12).max(24.0);
    a.gfx.text(&num, R::new(r.x, r.y, nw, r.h), Font::Ui12, t.fg_muted, Align::Right);
    let code = R::new(r.x + nw + 8.0, r.y, (r.w - nw - 8.0).max(0.0), r.h);
    a.gfx.clip(code);
    code_line(a, text, colors.get(path, text), marks, code.x, code, Font::Code12, match_bg(a), None);
    if struck {
        a.gfx.fill(R::new(code.x, r.y + r.h / 2.0, a.gfx.measure(text.trim_end(), Font::Code12).min(code.w), 1.0), t.fg_muted);
    }
    a.gfx.unclip();
}
pub fn match_bg(a: &App) -> u32 {
    if a.theme.dark { 0x2d543fff } else { 0xc6ebc6ff }
}

/// A button of the rail at the left edge.
#[derive(Clone)]
pub struct Btn {
    pub id: u32,
    pub icon: Icon,
    pub tip: &'static str,
    pub key: &'static str,
    pub enabled: bool,
    pub on: bool,
    /// A thin rule above it.
    pub rule: bool,
}
pub fn btn(id: u32, icon: Icon, tip: &'static str, key: &'static str) -> Btn {
    Btn { id, icon, tip, key, enabled: true, on: false, rule: false }
}
impl Btn {
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }
    pub fn rule(mut self) -> Self {
        self.rule = true;
        self
    }
}

/// The vertical toolbar. Buttons that do not fit go behind a ⋯ button.
#[derive(Default)]
pub struct Rail {
    fits: usize,
}
impl Rail {
    /// Paints the buttons and returns the rest of `r`.
    pub fn paint(&mut self, a: &mut App, tool: Tool, r: R, buttons: &[Btn]) -> R {
        let need = |b: &[Btn]| b.iter().map(|b| 28.0 + if b.rule { 7.0 } else { 0.0 }).sum::<f32>();
        self.fits = buttons.len();
        while self.fits > 0 && need(&buttons[..self.fits]) + if self.fits < buttons.len() { 28.0 } else { 0.0 } > r.h - 4.0 {
            self.fits -= 1;
        }
        let mut y = r.y + 3.0;
        for b in &buttons[..self.fits] {
            if b.rule {
                a.gfx.fill(R::new(r.x + 9.0, y + 2.0, 16.0, 1.0), a.theme.border);
                y += 7.0;
            }
            a.tool_button(r.x + 4.0, y, Hit::Panel(tool, b.id), b.icon, b.enabled, b.on);
            y += 28.0;
        }
        if self.fits < buttons.len() {
            a.tool_button(r.x + 4.0, y, Hit::Panel(tool, RAIL_MORE), icons::MORE_H, true, false);
        }
        a.gfx.fill(R::new(r.x + RAIL_W, r.y, 1.0, r.h), a.theme.border);
        R::new(r.x + RAIL_W + 1.0, r.y, (r.w - RAIL_W - 1.0).max(0.0), r.h)
    }
    /// The menu of the buttons that did not fit.
    pub fn more(&self, a: &mut App, tool: Tool, buttons: &[Btn]) {
        let mut items = Vec::new();
        for b in buttons.iter().skip(self.fits) {
            if b.rule && !items.is_empty() {
                items.push(MenuItem::sep());
            }
            items.push(MenuItem::new(b.tip, Action::Panel(tool, b.id)).icon(b.icon).key(b.key).enabled(b.enabled).checked(b.on));
        }
        let r = a.hit_rect(Hit::Panel(tool, RAIL_MORE));
        a.open_menu(items, r.r() + 2.0, r.y);
    }
}
pub fn rail_tip(buttons: &[Btn], id: u32) -> Option<(String, &'static str)> {
    if id == RAIL_MORE {
        return Some(("More".into(), ""));
    }
    buttons.iter().find(|b| b.id == id).map(|b| (b.tip.to_owned(), b.key))
}

/// The window's title followed by its content tabs: (label, count, pinned). Tabs before the
/// active one scroll away when they do not fit.
pub fn tabs_header(a: &mut App, tool: Tool, r: R, tabs: &[(String, String, bool)], active: usize, closable: bool) {
    let mut x = a.tool_title(r, tool);
    let right = r.r() - 8.0 - 26.0 * 2.0;
    let focused = a.focus == Focus::Panel(tool);
    let widths: Vec<f32> = tabs.iter().map(|(l, s, p)| a.session_tab_w(l, s, *p, closable).min(280.0)).collect();
    let mut from = 0;
    while from < active && widths[from..=active].iter().map(|w| w + 2.0).sum::<f32>() > right - x {
        from += 1;
    }
    for i in from..tabs.len() {
        let w = widths[i].min(right - x);
        if w < 40.0 {
            break;
        }
        let (l, s, pinned) = &tabs[i];
        let id = i as u32;
        a.session_tab(x, r.y + 20.5, w, pinned.then_some(icons::PIN), l, s, i == active, focused, Hit::Panel(tool, TAB + id), closable.then_some(Hit::Panel(tool, TAB_CLOSE + id)));
        x += w + 2.0;
    }
}
/// IDEA's content tab menu.
pub fn tab_menu(tool: Tool, count: usize, pinned: bool) -> Vec<MenuItem> {
    let m = |l: &str, id| MenuItem::new(l, Action::Panel(tool, id));
    vec![m("Close Tab", CLOSE_TAB), m("Close All Tabs", CLOSE_ALL), m("Close Other Tabs", CLOSE_OTHERS).enabled(count > 1), MenuItem::sep(), m(if pinned { "Unpin Tab" } else { "Pin Tab" }, PIN_TAB)]
}

// -------------------------------------------------------------------- preview

/// The source preview beside a tree (below it in a narrow window), behind a splitter.
pub struct Side {
    key: &'static str,
    pub on: bool,
    ratio: f32,
    pub preview: Preview,
    area: R,
    stacked: bool,
    drag: u32,
}

impl Side {
    /// `key` names the options `<key>.preview` and `<key>.split`.
    pub fn new(key: &'static str, on: bool) -> Self {
        let ratio = crate::state::get(&format!("{key}.split")).and_then(|v| v.parse().ok()).unwrap_or(0.5f32).clamp(0.15, 0.85);
        Self { key, on: opt(&format!("{key}.preview"), on), ratio, preview: Preview::default(), area: R::default(), stacked: false, drag: 0 }
    }
    pub fn toggle(&mut self) {
        self.on = !self.on;
        set_opt(&format!("{}.preview", self.key), self.on);
        if !self.on {
            self.preview.clear();
        }
    }
    /// Splits `r` into the tree's part and the preview's.
    pub fn split(&mut self, r: R) -> (R, Option<R>) {
        self.area = r;
        if !self.on || r.w < 120.0 {
            return (r, None);
        }
        self.stacked = r.w < 580.0;
        if self.stacked {
            let h = (r.h * self.ratio).round();
            (R::new(r.x, r.y, r.w, h), Some(R::new(r.x, r.y + h + 1.0, r.w, (r.h - h - 1.0).max(0.0))))
        } else {
            let w = (r.w * self.ratio).round();
            (R::new(r.x, r.y, w, r.h), Some(R::new(r.x + w + 1.0, r.y, (r.w - w - 1.0).max(0.0), r.h)))
        }
    }
    /// Paints the preview of `target` with the char ranges `marks(line)` marked.
    pub fn paint(&mut self, a: &mut App, tool: Tool, r: R, target: Option<(&Path, usize)>, marks: &dyn Fn(usize) -> Vec<(usize, usize)>) {
        let line = if self.stacked { R::new(r.x, r.y - 1.0, r.w, 1.0) } else { R::new(r.x - 1.0, r.y, 1.0, r.h) };
        match target {
            Some((p, l)) => {
                self.preview.show(a, p, l);
                let bytes = |l: usize, text: &str| {
                    let at = |c: usize| text.char_indices().nth(c).map_or(text.len(), |x| x.0);
                    marks(l).into_iter().map(|(b, e)| (at(b), at(e))).collect()
                };
                self.preview.paint_marked(a, r, &bytes, Hit::Panel(tool, PREVIEW), Some(Hit::Panel(tool, PREVIEW_BAR)));
            }
            None => {
                self.preview.clear();
                a.ui_empty(r, "Select an item to preview", &[]);
            }
        }
        a.gfx.fill(line, if a.is_hover(Hit::Panel(tool, SPLIT)) || self.drag == SPLIT && a.pressed.is_some() { a.theme.accent } else { a.theme.border });
        let grip = if self.stacked { R::new(r.x, r.y - 4.0, r.w, 7.0) } else { R::new(r.x - 4.0, r.y, 7.0, r.h) };
        a.push_hit(grip, Hit::Panel(tool, SPLIT));
    }
    /// Mouse down; true when it was on the splitter or the preview.
    pub fn click(&mut self, a: &App, id: u32, y: f32) -> bool {
        self.drag = id;
        match id {
            SPLIT | PREVIEW => {}
            PREVIEW_BAR => self.preview.bar_press(a, y),
            _ => return false,
        }
        true
    }
    pub fn drag(&mut self, a: &App, x: f32, y: f32) {
        match self.drag {
            SPLIT => {
                let r = self.area;
                self.ratio = if self.stacked { (y - r.y) / r.h.max(1.0) } else { (x - r.x) / r.w.max(1.0) }.clamp(0.15, 0.85);
                crate::state::set(&format!("{}.split", self.key), &format!("{:.2}", self.ratio));
            }
            PREVIEW_BAR => self.preview.bar_drag(a, y),
            _ => {}
        }
    }
    pub fn over(&self, a: &App, tool: Tool, x: f32, y: f32) -> bool {
        self.on && a.hit_rect(Hit::Panel(tool, PREVIEW)).contains(x, y)
    }
    pub fn cursor(&self, id: u32) -> Option<bool> {
        (id == SPLIT).then_some(self.stacked)
    }
}

/// A bar with a caption and a combo box ("Scope: Project Files"), and a status text after it.
#[allow(clippy::too_many_arguments)]
pub fn combo_bar(a: &mut App, tool: Tool, r: R, caption: &str, value: &str, id: u32, status: &str, error: bool) -> R {
    let t = a.theme;
    let cw = a.gfx.measure(caption, Font::Ui13) + 8.0;
    a.gfx.text(caption, R::new(r.x + 10.0, r.y + 2.0, cw, 26.0), Font::Ui13, t.fg_muted, Align::Left);
    let w = (a.gfx.measure(value, Font::Ui13) + 40.0).min(r.w - cw - 20.0).max(60.0);
    a.ui_combo(R::new(r.x + 10.0 + cw, r.y + 3.0, w, 24.0), value, Hit::Panel(tool, id));
    let x = r.x + 10.0 + cw + w + 12.0;
    if x < r.r() - 20.0 {
        a.gfx.text(status, R::new(x, r.y + 2.0, r.r() - x - 6.0, 26.0), Font::Ui13, if error { t.danger } else { t.fg_muted }, Align::Left);
    }
    R::new(r.x, r.y + 30.0, r.w, (r.h - 30.0).max(0.0))
}
