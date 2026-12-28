//! Recent Files (Ctrl+E), the Switcher (Ctrl+Tab) and Recent Locations (Ctrl+Shift+E).

use super::super::app::{App, Focus, Hit, Tool};
use super::super::gfx::{Align, Font, R};
use super::super::input::Mods;
use super::super::panel::Dialog;
use super::super::ui::TextField;
use super::{LineColors, List, Shell, code_line, ctrl_only, fuzzy_text, match_marks, no_mods};
use crate::icons;
use std::any::Any;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const MAX_FILES: usize = 50;
const MAX_PLACES: usize = 30;
/// A caret move of at least this many lines is a new place.
const FAR: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub path: PathBuf,
    pub line: usize,
    pub time: SystemTime,
    pub edited: bool,
}

/// Files and places visited in this project, newest first.
#[derive(Default)]
pub struct Recent {
    project: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    pub edited: Vec<PathBuf>,
    pub places: Vec<Place>,
    /// Active document, its version and caret line when last looked at.
    last: Option<(PathBuf, u64, usize)>,
}

fn to_front(list: &mut Vec<PathBuf>, p: &Path) {
    list.retain(|x| x != p);
    list.insert(0, p.to_path_buf());
    list.truncate(MAX_FILES);
}

impl Recent {
    fn visit(&mut self, path: &Path, line: usize, edited: bool) {
        let old = self.places.iter().position(|p| p.path == path && p.line.abs_diff(line) < FAR);
        let was = old.map(|i| self.places.remove(i)).is_some_and(|p| p.edited);
        self.places.insert(0, Place { path: path.to_path_buf(), line, time: SystemTime::now(), edited: edited || was });
        self.places.truncate(MAX_PLACES);
    }

    /// Looks at the active editor; cheap enough for every frame.
    fn note(&mut self, path: &Path, version: u64, line: usize) -> bool {
        match &mut self.last {
            Some((p, v, l)) if p == path => {
                if *v != version {
                    (*v, *l) = (version, line);
                    if self.edited.first().map(PathBuf::as_path) != Some(path) {
                        to_front(&mut self.edited, path);
                    }
                    match self.places.first_mut() {
                        Some(f) if f.path == path && f.line.abs_diff(line) < FAR => (f.line, f.edited) = (line, true),
                        _ => self.visit(path, line, true),
                    }
                } else if *l != line {
                    let far = l.abs_diff(line) >= FAR;
                    *l = line;
                    if far {
                        self.visit(path, line, false);
                    }
                }
                false
            }
            _ => {
                self.last = Some((path.to_path_buf(), version, line));
                self.visit(path, line, false);
                to_front(&mut self.files, path);
                true
            }
        }
    }
}

impl App {
    /// Keeps the recent lists up to date; called while painting.
    pub(crate) fn track_recent(&mut self) {
        if self.recent.project != self.project {
            let saved = |k: &str, p: &Path| crate::state::get(&format!("{k}.{}", p.display())).and_then(|s| serde_json::from_str::<Vec<PathBuf>>(&s).ok()).unwrap_or_default();
            self.recent = Recent {
                files: self.project.as_deref().map(|p| saved("recent.files", p)).unwrap_or_default(),
                edited: self.project.as_deref().map(|p| saved("recent.edited", p)).unwrap_or_default(),
                project: self.project.clone(),
                ..Default::default()
            };
        }
        let Some(d) = self.docs.get(self.active).filter(|d| d.page.is_none()) else { return };
        let Some(path) = d.doc.path.as_deref() else { return };
        let edits = self.recent.edited.first().cloned();
        let line = d.doc.rope.char_to_line(d.doc.caret.min(d.doc.rope.len_chars()));
        let moved = self.recent.note(path, d.doc.version, line);
        if (moved || edits != self.recent.edited.first().cloned())
            && let Some(p) = &self.project
        {
            for (k, v) in [("recent.files", &self.recent.files), ("recent.edited", &self.recent.edited)] {
                if let Ok(s) = serde_json::to_string(v) {
                    crate::state::set(&format!("{k}.{}", p.display()), &s);
                }
            }
        }
    }

    pub(crate) fn open_recent_files(&mut self, edited: bool) {
        self.track_recent();
        let d = RecentFiles::new(self, false, edited);
        self.open_dialog(Box::new(d));
    }

    /// Ctrl+Tab: the Switcher with the previous (Shift: the last) file selected.
    pub(crate) fn open_switcher(&mut self, back: bool) {
        self.track_recent();
        let mut d = RecentFiles::new(self, true, false);
        if back {
            d.step(self, false);
            d.step(self, false);
        }
        self.open_dialog(Box::new(d));
    }

    /// Ctrl was released: the Switcher opens its selection.
    pub(crate) fn switcher_released(&mut self) {
        let is = self.dialog.as_mut().is_some_and(|d| d.as_any().downcast_mut::<RecentFiles>().is_some_and(|d| d.switcher));
        if is {
            self.with_dialog(|d, a| {
                if let Some(d) = d.as_any().downcast_mut::<RecentFiles>() {
                    d.accept(a, false)
                }
            });
        }
    }

    pub(crate) fn open_recent_places(&mut self, edited: bool) {
        self.track_recent();
        let d = RecentPlaces::new(self, edited);
        self.open_dialog(Box::new(d));
    }
}

const HEADER: u32 = 1;
const EDITED: u32 = 2;
const PLACES: u32 = 3;
const FIELD: u32 = 4;
const FILES: u32 = 1000;
const TOOLS: u32 = 5000;

pub struct RecentFiles {
    shell: Shell,
    switcher: bool,
    all_tools: Vec<Tool>,
    tools: Vec<Tool>,
    files: Vec<PathBuf>,
    /// The keyboard is in the tool window column.
    in_tools: bool,
    file_list: List,
    tool_list: List,
    query: TextField,
    edited: bool,
    closed: bool,
}

impl RecentFiles {
    fn new(a: &App, switcher: bool, edited: bool) -> Self {
        let shown = |t: &Tool| t.default_on_stripe() || a.stripe_extra.contains(t) || !t.shortcut().is_empty();
        let shell = if switcher { Shell::new(a, "switcher.size", (560.0, 510.0), (420.0, 240.0), 195.0) } else { Shell::new(a, "recent.size", (720.0, 510.0), (480.0, 240.0), 195.0) };
        let mut d = Self {
            shell,
            switcher,
            all_tools: Tool::ALL.iter().copied().filter(|t| shown(t)).collect(),
            tools: Vec::new(),
            files: Vec::new(),
            in_tools: false,
            file_list: List::default(),
            tool_list: List::default(),
            query: TextField::new("").placeholder(""),
            edited,
            closed: false,
        };
        d.filter(a);
        d
    }

    fn filter(&mut self, a: &App) {
        let open = |p: &PathBuf| a.docs.iter().any(|d| d.page.is_none() && d.doc.path.as_ref() == Some(p));
        let q = self.query.text.trim().to_owned();
        let source: Vec<PathBuf> = if self.edited { a.recent.edited.clone() } else { a.recent.files.clone() };
        self.files = source
            .into_iter()
            .filter(|p| if self.switcher { open(p) } else { open(p) || p.is_file() })
            .filter(|p| match_marks(&p.file_name().unwrap_or_default().to_string_lossy(), &q).is_some())
            .collect();
        self.tools = self.all_tools.iter().copied().filter(|t| match_marks(t.title(), &q).is_some()).collect();
        // The previous file is one Enter away; while filtering, the first match.
        let current = a.doc().and_then(|d| d.doc.path.clone());
        let first = (q.is_empty() && self.files.len() > 1 && self.files.first() == current.as_ref()) as usize;
        self.file_list.select(first, self.files.len());
        self.tool_list.select(0, self.tools.len());
        self.in_tools = self.files.is_empty() && !self.tools.is_empty() && !(self.edited && q.is_empty());
    }

    /// Next/previous entry, running from the files into the tool windows (Switcher).
    fn step(&mut self, _a: &App, down: bool) {
        let (nf, nt) = (self.files.len(), self.tools.len());
        let n = nf + nt;
        if n == 0 {
            return;
        }
        let at = if self.in_tools { nf + self.tool_list.sel } else { self.file_list.sel };
        let to = (at + if down { 1 } else { n - 1 }) % n;
        self.in_tools = to >= nf;
        if self.in_tools { self.tool_list.select(to - nf, nt) } else { self.file_list.select(to, nf) }
    }

    fn accept(&mut self, a: &mut App, side: bool) {
        self.closed = true;
        if self.in_tools {
            if let Some(&t) = self.tools.get(self.tool_list.sel) {
                a.show_tool(t);
            }
        } else if let Some(p) = self.files.get(self.file_list.sel).cloned() {
            if side { a.open_side(&p) } else { a.open_file(&p) }
        }
    }

    /// Delete: close the file's tab (or hide the tool window) and forget it.
    fn remove(&mut self, a: &mut App) {
        if self.in_tools {
            if let Some(&t) = self.tools.get(self.tool_list.sel) {
                a.hide_tool(t);
            }
            return;
        }
        let Some(p) = self.files.get(self.file_list.sel).cloned() else { return };
        if let Some(i) = a.docs.iter().position(|d| d.page.is_none() && d.doc.path.as_ref() == Some(&p)) {
            a.close_tab(i);
        }
        let list = if self.edited { &mut a.recent.edited } else { &mut a.recent.files };
        list.retain(|x| x != &p);
        let sel = self.file_list.sel;
        self.filter(a);
        self.file_list.select(sel, self.files.len());
        a.focus = Focus::Dialog;
    }
}

impl Dialog for RecentFiles {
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
        "Recent Files".into()
    }
    fn size(&self) -> (f32, f32) {
        (self.shell.r.w, self.shell.r.h)
    }
    fn done(&self) -> bool {
        self.closed
    }
    fn paint(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        a.push_hit(R::new(r.x, r.y, r.w, 41.0), Hit::Dialog(HEADER));
        let title = if self.switcher { "Switcher" } else if self.edited { "Recently Edited Files" } else { "Recent Files" };
        a.gfx.text(title, R::new(r.x + 17.0, r.y, 200.0, 40.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        if !self.switcher {
            let hint = &crate::win::settings::shortcut_text("Ctrl+E");
            let hw = a.gfx.measure(hint, Font::Ui12);
            a.gfx.text(hint, R::new(r.r() - 14.0 - hw, r.y, hw + 2.0, 40.0), Font::Ui12, t.fg_faint, Align::Left);
            let lw = a.gfx.measure("Show edited only", Font::Ui13) + 26.0;
            let cx = r.r() - 22.0 - hw - lw;
            a.ui_checkbox(cx, r.y + 8.0, "Show edited only", self.edited, Hit::Dialog(EDITED));
            if !self.query.text.is_empty() {
                let x = r.x + 17.0 + a.gfx.measure(title, Font::Ui13Bold) + 14.0;
                self.query.search_icon = true;
                a.ui_field(&mut self.query, R::new(x, r.y + 7.0, (cx - x - 14.0).max(60.0), 26.0), true, Hit::Dialog(FIELD));
            }
        }
        a.gfx.fill(R::new(r.x, r.y + 40.0, r.w, 1.0), t.border_popup);
        let foot = R::new(r.x, r.b() - 31.0, r.w, 31.0);
        let left_w = if self.switcher { 179.0 } else { 230.0 };
        let body = R::new(r.x, r.y + 41.0, r.w, foot.y - r.y - 41.0);
        a.gfx.fill(R::new(r.x + left_w, body.y, 1.0, body.h), t.border_popup);
        // Tool windows.
        let q = self.query.text.trim().to_owned();
        let links = if self.switcher { 0.0 } else { 33.0 };
        let view = R::new(r.x + 7.0, body.y + 6.0, left_w - 13.0, body.h - 8.0 - links);
        a.gfx.clip(view);
        for (i, row) in self.tool_list.visible(view, 24.0, self.tools.len()) {
            let tool = self.tools[i];
            let hit = Hit::Dialog(TOOLS + i as u32);
            let sel = self.in_tools && i == self.tool_list.sel;
            if sel { a.gfx.fill_round(row, 4.0, t.tree_selected) } else if a.hover_is(hit) { a.gfx.fill_round(row, 4.0, t.tree_hover) }
            a.gfx.icon(tool.icon(), t.dark, row.x + 8.0, row.y + 4.0, 16.0);
            let key = super::super::settings::shortcut_label(tool.shortcut());
            let kw = a.gfx.measure(&key, Font::Ui12);
            a.gfx.text(&key, R::new(row.r() - 8.0 - kw, row.y, kw + 2.0, row.h), Font::Ui12, if sel { t.fg_secondary } else { t.fg_faint }, Align::Left);
            let marks = match_marks(tool.title(), &q).unwrap_or_default();
            fuzzy_text(a, tool.title(), &marks, R::new(row.x + 30.0, row.y, row.w - 44.0 - kw, row.h), Font::Ui13, t.fg_strong);
            a.push_hit(row, hit);
        }
        a.gfx.unclip();
        a.ui_vscroll(view, self.tools.len() as f32 * 24.0, self.tool_list.scroll, None);
        if !self.switcher {
            let row = R::new(r.x + 7.0, foot.y - 30.0, left_w - 13.0, 26.0);
            a.gfx.fill(R::new(r.x + 14.0, foot.y - 33.0, left_w - 24.0, 1.0), t.border_popup);
            if a.hover_is(Hit::Dialog(PLACES)) { a.gfx.fill_round(row, 4.0, t.tree_hover) }
            a.gfx.text("Recent Locations", R::new(row.x + 8.0, row.y, row.w, row.h), Font::Ui13, t.fg_strong, Align::Left);
            a.gfx.text(&crate::win::settings::shortcut_text("Ctrl+Shift+E"), R::new(row.x, row.y, row.w - 8.0, row.h), Font::Ui12, t.fg_faint, Align::Right);
            a.push_hit(row, Hit::Dialog(PLACES));
        }
        // Files.
        let view = R::new(r.x + left_w + 7.0, body.y + 6.0, r.w - left_w - 14.0, body.h - 8.0);
        if self.files.is_empty() {
            a.ui_empty(view, if !q.is_empty() { "No matching files" } else if self.edited { "No edited files" } else { "No recent files" }, &[]);
        }
        a.gfx.clip(view);
        let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        for (i, row) in self.file_list.visible(view, 24.0, self.files.len()) {
            let p = &self.files[i];
            let hit = Hit::Dialog(FILES + i as u32);
            let sel = !self.in_tools && i == self.file_list.sel;
            if sel { a.gfx.fill_round(row, 4.0, t.tree_selected) } else if a.hover_is(hit) { a.gfx.fill_round(row, 4.0, t.tree_hover) }
            let n = name(p);
            a.gfx.icon(icons::for_file(&n), t.dark, row.x + 8.0, row.y + 4.0, 16.0);
            let marks = match_marks(&n, &q).unwrap_or_default();
            let color = a.git_colors.get(p).copied().unwrap_or(t.fg_strong);
            let w = fuzzy_text(a, &n, &marks, R::new(row.x + 30.0, row.y, row.w - 36.0, row.h), Font::Ui13, color);
            // Files with the same name are told apart by their folder.
            if self.files.iter().filter(|o| o.file_name() == p.file_name()).count() > 1 {
                let dir = crate::model::nav::search::rel_path(a.project.as_deref().unwrap_or(Path::new("")), p.parent().unwrap_or(p));
                a.gfx.text(&dir, R::new(row.x + 38.0 + w, row.y, (row.w - w - 46.0).max(0.0), row.h), Font::Ui12, t.fg_faint, Align::Left);
            }
            a.push_hit(row, hit);
        }
        a.gfx.unclip();
        a.ui_vscroll(view, self.files.len() as f32 * 24.0, self.file_list.scroll, None);
        a.gfx.fill(R::new(foot.x, foot.y, foot.w, 1.0), t.border_popup);
        if !self.in_tools && let Some(p) = self.files.get(self.file_list.sel) {
            a.gfx.text(&p.to_string_lossy(), R::new(foot.x + 13.0, foot.y, foot.w - 40.0, foot.h), Font::Ui12, t.fg_muted, Align::Left);
        }
        self.shell.grip(a, r);
        a.dlg.controls.clear();
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, _clicks: u32) {
        self.shell.release();
        match id {
            HEADER => self.shell.press(x, y, false),
            super::CORNER => self.shell.press(x, y, true),
            EDITED => {
                self.edited ^= true;
                self.filter(a);
            }
            PLACES => {
                let edited = self.edited;
                a.open_recent_places(edited);
            }
            FILES..TOOLS => {
                self.in_tools = false;
                self.file_list.sel = (id - FILES) as usize;
                self.accept(a, false);
            }
            _ if id >= TOOLS => {
                self.in_tools = true;
                self.tool_list.sel = (id - TOOLS) as usize;
                self.accept(a, false);
            }
            _ => {}
        }
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        self.shell.drag(a, x, y);
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_TAB if self.switcher => self.step(a, !m.shift),
            VK_TAB => self.in_tools ^= true,
            VK_E if m.ctrl && m.shift => {
                let edited = self.edited;
                a.open_recent_places(edited);
            }
            VK_E if ctrl_only(m) => {
                self.edited ^= true;
                self.filter(a);
            }
            VK_LEFT if self.query.text.is_empty() && !self.tools.is_empty() => self.in_tools = true,
            VK_RIGHT if self.query.text.is_empty() && !self.files.is_empty() => self.in_tools = false,
            VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT => {
                if self.in_tools { self.tool_list.key(vk, self.tools.len()) } else { self.file_list.key(vk, self.files.len()) };
            }
            VK_RETURN => self.accept(a, m.shift),
            VK_DELETE => self.remove(a),
            VK_BACK if self.query.text.is_empty() || self.switcher => self.remove(a),
            VK_BACK if no_mods(m) || m.ctrl => {
                self.query.key(vk, m, a.hwnd);
                self.filter(a);
            }
            VK_ESCAPE if !self.query.text.is_empty() => {
                self.query.set("");
                self.filter(a);
            }
            _ => return false,
        }
        true
    }
    fn char(&mut self, a: &mut App, ch: char) -> bool {
        if !self.switcher && self.query.char(ch) {
            self.filter(a);
        }
        true
    }
    fn wheel(&mut self, _a: &mut App, x: f32, _y: f32, lines: f32) {
        if x < self.tool_list.view.r() { self.tool_list.wheel(lines, self.tools.len()) } else { self.file_list.wheel(lines, self.files.len()) }
    }
}

// -------------------------------------------------------- Recent Locations

struct Shown {
    place: Place,
    /// First line of the snippet and its three lines.
    from: usize,
    lines: Vec<String>,
    crumb: String,
}

pub struct RecentPlaces {
    shell: Shell,
    all: Vec<Shown>,
    rows: Vec<usize>,
    list: List,
    query: TextField,
    field: R,
    edited: bool,
    colors: LineColors,
    closed: bool,
}

/// "Just now", "Today 08:37 AM", "Yesterday 08:37 AM", else the date.
fn ago(time: SystemTime) -> String {
    if time.elapsed().is_ok_and(|e| e.as_secs() < 60) {
        return "Just now".into();
    }
    let zone = jiff::tz::TimeZone::system();
    let Ok(t) = jiff::Timestamp::try_from(time) else { return String::new() };
    let (t, now) = (t.to_zoned(zone.clone()), jiff::Timestamp::now().to_zoned(zone));
    let clock = t.strftime("%I:%M %p").to_string();
    if t.date() == now.date() {
        format!("Today {clock}")
    } else if now.date().yesterday().is_ok_and(|d| d == t.date()) {
        format!("Yesterday {clock}")
    } else {
        format!("{} {clock}", t.strftime("%Y-%m-%d"))
    }
}

impl RecentPlaces {
    fn new(a: &App, edited: bool) -> Self {
        let mut texts: std::collections::HashMap<PathBuf, Option<ropey::Rope>> = Default::default();
        let root = a.project.clone().unwrap_or_default();
        let mut all = Vec::new();
        for place in &a.recent.places {
            let rope = texts.entry(place.path.clone()).or_insert_with(|| {
                a.docs.iter().find(|d| d.page.is_none() && d.doc.path.as_ref() == Some(&place.path)).map(|d| d.doc.rope.clone()).or_else(|| {
                    std::fs::metadata(&place.path).is_ok_and(|m| m.len() < 2 * 1024 * 1024).then(|| crate::model::nav::search::read_text(&place.path)).flatten().map(|t| ropey::Rope::from_str(&t))
                })
            });
            let Some(rope) = rope else { continue };
            let from = place.line.saturating_sub(1).min(rope.len_lines().saturating_sub(1));
            let lines = (from..(from + 3).min(rope.len_lines())).map(|l| rope.line(l).chars().take(200).filter(|c| !matches!(c, '\r' | '\n')).collect()).collect();
            let dir = place.path.parent().map(|p| crate::model::nav::search::rel_path(&root, p)).unwrap_or_default();
            all.push(Shown { place: place.clone(), from, lines, crumb: dir });
        }
        let mut d = Self {
            shell: Shell::new(a, "locations.size", (720.0, 482.0), (480.0, 240.0), 199.0),
            all,
            rows: Vec::new(),
            list: List::default(),
            query: TextField::new("").placeholder("Type to filter by file name or code"),
            field: R::default(),
            edited,
            colors: LineColors::default(),
            closed: false,
        };
        d.query.search_icon = true;
        d.filter();
        d
    }
    fn filter(&mut self) {
        let q = self.query.text.trim().to_lowercase();
        self.rows = (0..self.all.len())
            .filter(|&i| {
                let s = &self.all[i];
                (!self.edited || s.place.edited)
                    && (q.is_empty() || s.place.path.file_name().unwrap_or_default().to_string_lossy().to_lowercase().contains(&q) || s.lines.iter().any(|l| l.to_lowercase().contains(&q)))
            })
            .collect();
        self.list.select(0, self.rows.len());
    }
    fn accept(&mut self, a: &mut App) {
        self.closed = true;
        if let Some(s) = self.rows.get(self.list.sel).map(|&i| &self.all[i]) {
            a.goto(&s.place.path.clone(), s.place.line, 0);
            a.ensure_caret_visible();
        }
    }
}

impl Dialog for RecentPlaces {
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
        "Recent Locations".into()
    }
    fn size(&self) -> (f32, f32) {
        (self.shell.r.w, self.shell.r.h)
    }
    fn done(&self) -> bool {
        self.closed
    }
    fn paint(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        a.push_hit(R::new(r.x, r.y, r.w, 41.0), Hit::Dialog(HEADER));
        a.gfx.text(if self.edited { "Recently Changed Locations" } else { "Recent Locations" }, R::new(r.x + 17.0, r.y, 210.0, 40.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        let hint = &crate::win::settings::shortcut_text("Ctrl+Shift+E");
        let hw = a.gfx.measure(hint, Font::Ui12);
        a.gfx.text(hint, R::new(r.r() - 14.0 - hw, r.y, hw + 2.0, 40.0), Font::Ui12, t.fg_faint, Align::Left);
        let lw = a.gfx.measure("Show changed only", Font::Ui13) + 26.0;
        let cx = r.r() - 22.0 - hw - lw;
        a.ui_checkbox(cx, r.y + 8.0, "Show changed only", self.edited, Hit::Dialog(EDITED));
        self.field = R::new((r.x + 233.0).min(cx - 120.0), r.y + 9.0, 0.0, 22.0);
        self.field.w = cx - 12.0 - self.field.x;
        a.ui_field(&mut self.query, self.field, true, Hit::Dialog(FIELD));
        a.gfx.fill(R::new(r.x, r.y + 40.0, r.w, 1.0), t.border_popup);
        let view = R::new(r.x + 7.0, r.y + 45.0, r.w - 14.0, r.h - 52.0);
        if self.rows.is_empty() {
            a.ui_empty(view, if self.query.text.is_empty() { "No recent locations" } else { "No matching locations" }, &[]);
        }
        a.gfx.clip(view);
        let q = self.query.text.trim().to_lowercase();
        let mut colors = std::mem::take(&mut self.colors);
        for (i, row) in self.list.visible(view, 96.0, self.rows.len()) {
            let s = &self.all[self.rows[i]];
            let hit = Hit::Dialog(FILES + i as u32);
            if i == self.list.sel {
                a.gfx.fill_round(row, 4.0, t.tree_selected);
            } else {
                if a.hover_is(hit) { a.gfx.fill_round(row, 4.0, t.tree_hover) }
                a.gfx.fill(R::new(row.x + 8.0, row.b() - 1.0, row.w - 16.0, 1.0), t.border_popup);
            }
            let name = s.place.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            a.gfx.icon(icons::for_file(&name), t.dark, row.x + 8.0, row.y + 15.0, 14.0);
            let head = R::new(row.x + 30.0, row.y + 10.0, row.w - 180.0, 24.0);
            a.gfx.text(&name, head, Font::Ui13Bold, t.fg_strong, Align::Left);
            let nw = a.gfx.measure(&name, Font::Ui13Bold);
            a.gfx.text(&s.crumb, R::new(head.x + nw + 8.0, head.y, (head.w - nw - 8.0).max(0.0), 24.0), Font::Ui12, t.fg_faint, Align::Left);
            a.gfx.text(&ago(s.place.time), R::new(row.x, row.y + 10.0, row.w - 16.0, 24.0), Font::Ui12, t.fg_faint, Align::Right);
            for (k, l) in s.lines.iter().enumerate() {
                let line = R::new(row.x, row.y + 34.0 + k as f32 * 19.0, row.w, 19.0);
                a.gfx.text(&(s.from + k + 1).to_string(), R::new(row.x, line.y, 44.0, 19.0), Font::Code12, t.line_number, Align::Right);
                let marks: Vec<(usize, usize)> = (!q.is_empty()).then(|| l.to_lowercase().find(&q)).flatten().filter(|_| l.is_ascii()).map(|p| vec![(p, p + q.len())]).unwrap_or_default();
                code_line(a, l, colors.get(&s.place.path, l), &marks, row.x + 54.0, line, Font::Code, super::MATCH_BG, Some(super::MATCH_FG));
            }
            a.push_hit(row, hit);
        }
        self.colors = colors;
        a.gfx.unclip();
        a.ui_vscroll(view, self.rows.len() as f32 * 96.0, self.list.scroll, None);
        self.shell.grip(a, r);
        a.dlg.controls.clear();
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        self.shell.release();
        match id {
            HEADER => self.shell.press(x, y, false),
            super::CORNER => self.shell.press(x, y, true),
            EDITED => {
                self.edited ^= true;
                self.filter();
            }
            FIELD => self.query.click(a, self.field, x, y, false, clicks),
            _ if id >= FILES => {
                self.list.sel = (id - FILES) as usize;
                self.accept(a);
            }
            _ => {}
        }
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        self.shell.drag(a, x, y);
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_E if m.ctrl && m.shift => {
                self.edited ^= true;
                self.filter();
            }
            VK_RETURN => self.accept(a),
            VK_ESCAPE if !self.query.text.is_empty() => {
                self.query.set("");
                self.filter();
            }
            VK_ESCAPE => return false,
            VK_DELETE if self.query.text.is_empty() => {
                if self.list.sel < self.rows.len() {
                    let s = self.all.remove(self.rows[self.list.sel]);
                    a.recent.places.retain(|p| *p != s.place);
                    let sel = self.list.sel;
                    self.filter();
                    self.list.select(sel, self.rows.len());
                }
            }
            _ => {
                if !self.list.key(vk, self.rows.len()) {
                    let before = self.query.text.clone();
                    self.query.key(vk, m, a.hwnd);
                    if before != self.query.text {
                        self.filter();
                    }
                }
            }
        }
        true
    }
    fn char(&mut self, _a: &mut App, ch: char) -> bool {
        if self.query.char(ch) {
            self.filter();
        }
        true
    }
    fn wheel(&mut self, _a: &mut App, _x: f32, _y: f32, lines: f32) {
        self.list.wheel(lines, self.rows.len());
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == FIELD
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_files_edits_and_places() {
        let mut r = Recent::default();
        let (a, b) = (Path::new("a.py"), Path::new("b.py"));
        r.note(a, 1, 0);
        r.note(b, 1, 0);
        r.note(b, 1, 3); // close by: the same place
        r.note(b, 1, 40);
        r.note(b, 2, 41);
        r.note(a, 1, 0);
        assert_eq!(r.files, [a, b]);
        assert_eq!(r.edited, [b]);
        let p: Vec<_> = r.places.iter().map(|p| (p.path.as_path(), p.line, p.edited)).collect();
        assert_eq!(p, [(a, 0, false), (b, 41, true), (b, 0, false)]);
    }
}
