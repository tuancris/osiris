//! TODO: the marked comments of the project, the current file or a scope. One scan serves the
//! three tabs; open files are scanned again from the editor's text.

use super::super::app::{App, Focus, Hit};
use super::super::gfx::{Font, R};
use super::super::input::{Mods, mods};
use super::super::menu::{Action, MenuItem};
use super::super::panel::Panel;
use super::super::settings::SettingsDialog;
use super::super::sys;
use super::super::tools::Tool;
use super::todo_settings::color;
use super::tree::{Ev, Node, Tree, counts};
use super::*;
use crate::model::nav::search::{is_test_path, read_text};
use crate::model::nav::todo::{Matcher, Scan, Settings, TodoItem};
use std::any::Any;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

const T: Tool = Tool::Todo;
const FILTER: u32 = 10;
const CASE: u32 = 11;
const REFRESH: u32 = 12;
const EXPAND: u32 = 13;
const COLLAPSE: u32 = 14;
const PREVIEW_ON: u32 = 15;
const BY_DIR: u32 = 16;
const EDIT: u32 = 17;
const COPY_AT: u32 = 18;
const SCOPE: u32 = 20;
const SCOPES: u32 = 30;
const FILTERS: u32 = 40;
const WORDS: u32 = 80;
const SCOPE_NAMES: [&str; 4] = ["Project Files", "Project Production Files", "Project Test Files", "Open Files"];

pub enum Item {
    Dir,
    File,
    Todo { file: usize, item: usize },
}

pub struct Todo {
    pub set: Settings,
    matcher: Option<Matcher>,
    scan: Option<Scan>,
    /// A newer scan; its results replace the old ones when it is done.
    next: Option<Scan>,
    /// Open files: version scanned, and the one of the last frame.
    live: HashMap<PathBuf, (u64, u64)>,
    pub tree: Tree<Item>,
    pub tab: usize,
    stale: bool,
    current: Option<PathBuf>,
    /// Words of the chosen filter; `None` shows all.
    words: Option<Vec<String>>,
    filter: String,
    counts: HashMap<usize, usize>,
    rail: Rail,
    side: Side,
}

fn scope() -> usize {
    crate::state::get("todo.scope").and_then(|v| v.parse().ok()).unwrap_or(0usize).min(3)
}

impl Todo {
    pub fn new() -> Self {
        let set = Settings::load();
        Self {
            matcher: set.matcher(),
            set,
            scan: None,
            next: None,
            live: HashMap::new(),
            tree: { let mut t = Tree::default(); t.open_branches = true; t },
            tab: crate::state::get("todo.tab").and_then(|v| v.parse().ok()).unwrap_or(0usize).min(2),
            stale: true,
            current: None,
            words: None,
            filter: String::new(),
            counts: HashMap::new(),
            rail: Rail::default(),
            side: Side::new("todo", false),
        }
    }
    fn refresh(&mut self, a: &App) {
        let (Some(root), Some(m)) = (&a.project, &self.matcher) else {
            self.scan = None;
            self.next = None;
            self.stale = true;
            return;
        };
        let s = Scan::start(root, a.excluded_dirs(), m.clone(), a.notify());
        if self.scan.is_some() { self.next = Some(s) } else { self.scan = Some(s) }
        self.live.clear();
        self.stale = true;
    }
    fn change(&mut self, a: &App, set: Settings) {
        self.set = set;
        self.matcher = self.set.matcher();
        self.refresh(a);
    }

    /// Scans open files whose text changed since, once it stood still for a frame.
    fn follow(&mut self, a: &App) {
        let (Some(root), Some(m), Some(s)) = (&a.project, &self.matcher, self.scan.as_mut().filter(|s| s.done)) else { return };
        let mut open = Vec::new();
        for d in &a.docs {
            let Some(p) = d.doc.path.as_ref().filter(|p| d.page.is_none() && p.starts_with(root)) else { continue };
            open.push(p.clone());
            let v = d.doc.version;
            let had = self.live.get(p).copied();
            if had.is_some_and(|h| h.0 == v) || had.is_none() && !d.doc.dirty() && self.tab != 1 {
                if had.is_none() {
                    self.live.insert(p.clone(), (v, v));
                }
                continue;
            }
            if had.is_none_or(|h| h.1 == v) && d.doc.rope.len_bytes() < 4 * 1024 * 1024 {
                s.update_file(root, p, &d.doc.rope.to_string(), m);
                self.live.insert(p.clone(), (v, v));
                self.stale = true;
            } else if let Some(h) = self.live.get_mut(p) {
                h.1 = v;
            }
        }
        // Closed, maybe without saving: what is on disk counts again.
        let closed: Vec<PathBuf> = self.live.keys().filter(|p| !open.contains(p)).cloned().collect();
        for p in closed {
            self.live.remove(&p);
            s.update_file(root, &p, &read_text(&p).unwrap_or_default(), m);
            self.stale = true;
        }
    }

    fn keeps(&self, i: &TodoItem) -> bool {
        self.words.as_ref().is_none_or(|w| self.set.patterns.get(i.keyword).is_some_and(|p| w.contains(&p.word)))
    }

    fn rebuild(&mut self, a: &App) {
        self.stale = false;
        self.current = a.doc().filter(|d| d.page.is_none()).and_then(|d| d.doc.path.clone());
        let by_dir = opt("todo.by_dir", false);
        let mut dirs: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let files = self.scan.as_ref().map_or(&[][..], |s| &s.files);
        for (i, f) in files.iter().enumerate() {
            let shown = match (self.tab, scope()) {
                (1, _) => self.current.as_ref() == Some(&f.path),
                (2, 1) => !is_test_path(&f.rel),
                (2, 2) => is_test_path(&f.rel),
                (2, 3) => a.docs.iter().any(|d| d.doc.path.as_ref() == Some(&f.path)),
                _ => true,
            };
            if shown && f.items.iter().any(|i| self.keeps(i)) {
                dirs.entry(if by_dir && self.tab != 1 { split_rel(&f.rel).0.into() } else { String::new() }).or_default().push(i);
            }
        }
        let mut nodes = Vec::new();
        for (dir, list) in dirs {
            let mut depth = 0;
            if by_dir && self.tab != 1 {
                let name = if dir.is_empty() { a.project.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { dir.clone() };
                nodes.push(Node::new(format!("d{dir}"), 0, true, name, Item::Dir));
                depth = 1;
            }
            for i in list {
                let f = &files[i];
                nodes.push(Node::new(f.rel.clone(), depth, true, split_rel(&f.rel).1, Item::File));
                for (k, t) in f.items.iter().enumerate().filter(|(_, t)| self.keeps(t)) {
                    nodes.push(Node::new(format!("{}\u{1}{}\u{1}{}", f.rel, t.line, t.text), depth + 1, false, t.text.clone(), Item::Todo { file: i, item: k }));
                }
            }
        }
        self.tree.set(nodes);
        self.counts = counts(&self.tree.nodes, |n| usize::from(matches!(n.data, Item::Todo { .. })));
    }

    fn item(&self, i: usize) -> Option<(&PathBuf, &TodoItem)> {
        let Item::Todo { file, item } = self.tree.nodes.get(i)?.data else { return None };
        let f = self.scan.as_ref()?.files.get(file)?;
        Some((&f.path, f.items.get(item)?))
    }
    /// The selected item, or the first one below the selected group.
    fn target(&self) -> Option<(PathBuf, usize, usize)> {
        let i = self.tree.lead?;
        let (p, t) = self.item(i).or_else(|| self.tree.below(i).find_map(|i| self.item(i)))?;
        Some((p.clone(), t.line, t.col))
    }
    fn open(&mut self, a: &mut App, focus: bool) {
        if let Some((p, l, c)) = self.target() {
            go(a, T, &p, l, c, focus);
        }
    }
    fn react(&mut self, a: &mut App, e: Ev) {
        match e {
            Ev::Open => self.open(a, true),
            Ev::Select(mouse) => {
                let leaf = self.tree.lead.is_some_and(|i| self.item(i).is_some());
                if leaf && (opt("todo.autoscroll", false) || mouse && opt("todo.single_click", false)) {
                    self.open(a, false);
                }
            }
            Ev::None => {}
        }
    }
    fn total(&self) -> usize {
        self.scan.as_ref().map_or(0, |s| s.files.iter().flat_map(|f| &f.items).filter(|i| self.keeps(i)).count())
    }
    fn loading(&self) -> bool {
        self.next.is_some() || self.scan.as_ref().is_some_and(|s| !s.done)
    }
    fn buttons(&self) -> Vec<Btn> {
        let any = !self.tree.nodes.is_empty();
        vec![
            btn(PREV, icons::ARROW_UP, "Previous TODO", "Ctrl+Alt+Up").enabled(any),
            btn(NEXT, icons::ARROW_DOWN, "Next TODO", "Ctrl+Alt+Down").enabled(any),
            btn(EXPAND, icons::EXPAND_ALL, "Expand All", "Ctrl+Plus").enabled(any).rule(),
            btn(COLLAPSE, icons::COLLAPSE_ALL, "Collapse All", "Ctrl+Minus").enabled(any),
            btn(FILTER, icons::FILTER, "Filter TODO Items", "").on(self.words.is_some()).rule(),
            btn(CASE, icons::MATCH_CASE, "Match Case", "").on(self.set.case),
            if self.loading() { btn(REFRESH, icons::STOP, "Stop", "") } else { btn(REFRESH, icons::REFRESH, "Refresh", "Ctrl+F5").enabled(a_scan(self)) },
            btn(PREVIEW_ON, icons::PREVIEW_PANE, "Show Preview", "").on(self.side.on).rule(),
        ]
    }
    fn filter_items(&self) -> Vec<MenuItem> {
        let m = |l: &str, id, on| MenuItem::new(l, Action::Panel(T, id)).checked(on);
        let mut v = vec![m("Show All", FILTERS, self.words.is_none())];
        for (i, f) in self.set.filters.iter().take(30).enumerate() {
            v.push(m(&f.name, FILTERS + 1 + i as u32, self.filter == f.name));
        }
        v.push(MenuItem::sep());
        for (i, p) in self.set.patterns.iter().enumerate().filter(|(_, p)| p.on) {
            v.push(m(&p.word, WORDS + i as u32, self.filter.is_empty() && self.words.as_ref().is_some_and(|w| w.contains(&p.word))));
        }
        v.extend([MenuItem::sep(), MenuItem::new("Edit Filters…", Action::Panel(T, EDIT))]);
        v
    }
}
fn a_scan(t: &Todo) -> bool {
    t.matcher.is_some()
}

impl Panel for Todo {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn header(&mut self, a: &mut App, tool: Tool, r: R) -> bool {
        let n = self.total();
        let file = a.doc().filter(|d| d.page.is_none()).and_then(|d| d.doc.path.as_ref()?.file_name().map(|n| n.to_string_lossy().into_owned()));
        let tabs = [
            ("Project".into(), if n > 0 { n.to_string() } else { String::new() }, false),
            (file.unwrap_or_else(|| "Current File".into()), String::new(), false),
            ("Scope Based".into(), String::new(), false),
        ];
        tabs_header(a, tool, r, &tabs, self.tab, false);
        true
    }
    fn options(&self, _: &App) -> Vec<MenuItem> {
        let m = |l: &str, id, on| MenuItem::new(l, Action::Panel(T, id)).checked(on);
        vec![
            m("Group By Directory", BY_DIR, opt("todo.by_dir", false)),
            m("Show Preview", PREVIEW_ON, self.side.on),
            m("Navigate with Single Click", SINGLE_CLICK, opt("todo.single_click", false)),
            m("Autoscroll to Source", AUTOSCROLL, opt("todo.autoscroll", false)),
            MenuItem::sep(),
            MenuItem::new("TODO Settings…", Action::Panel(T, EDIT)),
        ]
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        rail_tip(&self.buttons(), id)
    }
    fn split_cursor(&self, id: u32) -> Option<bool> {
        self.side.cursor(id)
    }
    fn opened(&mut self, a: &mut App) {
        // Files may have changed outside since the last scan; the old rows stay meanwhile.
        if !self.loading() {
            self.refresh(a);
        }
    }
    fn poll(&mut self, _: &mut App) {
        if let Some(n) = &mut self.next {
            n.poll();
            if n.done {
                self.scan = self.next.take();
                self.stale = true;
            }
        } else if let Some(s) = &mut self.scan {
            self.stale |= s.poll();
        }
    }
    fn paint(&mut self, a: &mut App, tool: Tool, r: R) {
        // Changed on the settings page.
        let set = Settings::load();
        if set != self.set {
            self.change(a, set);
        }
        self.follow(a);
        if self.stale || self.current != a.doc().filter(|d| d.page.is_none()).and_then(|d| d.doc.path.clone()) {
            self.rebuild(a);
        }
        let b = self.buttons();
        let mut r = self.rail.paint(a, tool, r, &b);
        if self.tab == 2 {
            r = combo_bar(a, tool, r, "Scope", SCOPE_NAMES[scope()], SCOPE, "", false);
        }
        if self.tree.nodes.is_empty() {
            let text = if a.project.is_none() {
                "Open a project"
            } else if self.matcher.is_none() {
                "No TODO pattern is enabled in Settings"
            } else if self.loading() {
                "Searching…"
            } else if self.tab == 1 && self.current.is_none() {
                "No file is open"
            } else {
                ["No TODO items found", "No TODO items in this file", "No TODO items found in this scope"][self.tab]
            };
            a.ui_empty(r, text, &[]);
            return;
        }
        let (left, right) = self.side.split(r);
        let focused = a.focus == Focus::Panel(tool);
        let at = self.target();
        let Self { tree, counts, scan, set, side, .. } = self;
        let files = scan.as_ref().map_or(&[][..], |s| &s.files);
        tree.paint(a, tool, left, focused, &mut |a, n, i, r, marks| {
            let count = plural(counts.get(&i).copied().unwrap_or(0), "item");
            match n.data {
                Item::Dir => group_row(a, r, Some(icons::FOLDER16), &n.label, marks, "", &count, false),
                Item::File => group_row(a, r, Some(icons::for_file(&n.label)), &n.label, marks, if n.depth == 0 { split_rel(&n.key).0 } else { "" }, &count, false),
                Item::Todo { file, item } => {
                    let Some(t) = files.get(file).and_then(|f| f.items.get(item)) else { return };
                    let num = (t.line + 1).to_string();
                    let nw = a.gfx.measure(&num, Font::Ui12).max(24.0);
                    a.gfx.text(&num, R::new(r.x, r.y, nw, r.h), Font::Ui12, a.theme.fg_muted, Align::Right);
                    let x = r.x + nw + 8.0;
                    let area = R::new(x, r.y, (r.r() - x).max(0.0), r.h);
                    let w = label(a, &n.label, area, marks, a.theme.fg_strong);
                    // The word itself in its colour.
                    if marks.is_empty() && w > 0.0 && let Some(p) = set.patterns.get(t.keyword) {
                        let head: String = n.label.chars().take(p.word.chars().count()).collect();
                        let hw = a.gfx.measure(&head, Font::Ui13);
                        let c = color(a, p.color);
                        a.gfx.fill_round(R::new(x - 2.0, r.y + 3.0, (hw + 4.0).min(area.w), r.h - 6.0), 3.0, c & 0xffffff00 | 0x30);
                    }
                }
            }
        });
        if let Some(pr) = right {
            let marks: Vec<(usize, usize, usize)> = at.as_ref().and_then(|t| files.iter().find(|f| f.path == t.0)).map(|f| f.items.iter().map(|i| (i.line, i.col, i.col + i.text.chars().count())).collect()).unwrap_or_default();
            side.paint(a, tool, pr, at.as_ref().map(|t| (t.0.as_path(), t.1)), &|l| marks.iter().filter(|m| m.0 == l).map(|m| (m.1, m.2)).collect());
        }
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        use_tool(T);
        if self.side.click(a, id, y) {
            if id == PREVIEW && n == 2 {
                self.open(a, true);
            }
            return;
        }
        match id {
            RAIL_MORE => self.rail.more(a, T, &self.buttons()),
            FILTER => {
                let r = a.hit_rect(Hit::Panel(T, id));
                a.open_menu(self.filter_items(), r.r() + 2.0, r.y);
            }
            SCOPE => {
                let r = a.hit_rect(Hit::Panel(T, id));
                a.open_menu_below(SCOPE_NAMES.iter().enumerate().map(|(i, l)| MenuItem::new(*l, Action::Panel(T, SCOPES + i as u32)).checked(scope() == i)).collect(), r);
            }
            TAB..TAB_CLOSE => {
                self.tab = ((id - TAB) as usize).min(2);
                crate::state::set("todo.tab", &self.tab.to_string());
                // The current file may be one the scan does not cover.
                self.live.clear();
                self.stale = true;
            }
            TREE_BAR | ROWS.. => {
                let e = self.tree.click(a, T, id, x, y, n, &mods());
                self.react(a, e);
            }
            _ => self.action(a, id),
        }
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        self.side.drag(a, x, y);
        self.tree.drag(y);
    }
    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        let Some(i) = self.tree.context(id) else { return };
        let m = |l: &str, id| MenuItem::new(l, Action::Panel(T, id));
        let mut v = vec![m("Jump to Source", JUMP).icon(icons::EDIT_SOURCE).key("F4"), MenuItem::sep(), m("Copy", COPY).icon(icons::COPY).key("Ctrl+C")];
        if self.item(i).is_some() {
            v.push(m("Copy Location", COPY_AT));
        }
        a.open_menu(v, x, y);
    }
    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            NEXT | PREV => {
                let focus = a.focus != Focus::Panel(T);
                if self.tree.step(id == NEXT, |n| matches!(n.data, Item::Todo { .. })) {
                    self.open(a, focus);
                }
            }
            CASE => {
                let mut s = self.set.clone();
                s.case = !s.case;
                s.save();
                self.change(a, s);
            }
            REFRESH => {
                if self.next.is_some() {
                    self.next = None;
                } else if let Some(s) = self.scan.as_mut().filter(|s| !s.done) {
                    s.stop();
                } else {
                    self.refresh(a);
                }
            }
            EXPAND => self.tree.expand_all(),
            COLLAPSE => self.tree.collapse_all(0),
            PREVIEW_ON => self.side.toggle(),
            BY_DIR => {
                set_opt("todo.by_dir", !opt("todo.by_dir", false));
                self.stale = true;
            }
            SINGLE_CLICK => set_opt("todo.single_click", !opt("todo.single_click", false)),
            AUTOSCROLL => set_opt("todo.autoscroll", !opt("todo.autoscroll", false)),
            EDIT => {
                let d = SettingsDialog::new(Some("TODO".into()), a.project.clone());
                a.open_dialog(Box::new(d));
            }
            SCOPES..=33 => {
                crate::state::set("todo.scope", &(id - SCOPES).to_string());
                self.stale = true;
            }
            FILTERS => {
                self.words = None;
                self.filter.clear();
                self.stale = true;
            }
            41..WORDS => {
                if let Some(f) = self.set.filters.get((id - FILTERS - 1) as usize) {
                    self.words = Some(f.words.clone());
                    self.filter.clone_from(&f.name);
                    self.stale = true;
                }
            }
            WORDS..=110 => {
                let Some(p) = self.set.patterns.get((id - WORDS) as usize) else { return };
                let mut w = if self.filter.is_empty() { self.words.take().unwrap_or_default() } else { Vec::new() };
                self.filter.clear();
                match w.iter().position(|x| *x == p.word) {
                    Some(i) => {
                        w.remove(i);
                    }
                    None => w.push(p.word.clone()),
                }
                self.words = (!w.is_empty()).then_some(w);
                self.stale = true;
            }
            JUMP => self.open(a, true),
            COPY => {
                if let Some(n) = self.tree.lead_node() {
                    sys::clipboard_set(a.hwnd, &n.label);
                }
            }
            COPY_AT => {
                if let Some((p, t)) = self.tree.lead.and_then(|i| self.item(i)) {
                    sys::clipboard_set(a.hwnd, &format!("{}:{}", rel(a, p), t.line + 1));
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_F5 if m.ctrl && !m.alt && !m.shift => self.action(a, REFRESH),
            VK_C if m.ctrl && !m.alt && !m.shift => self.action(a, COPY),
            _ => {
                let Some(e) = self.tree.key(vk, m) else { return false };
                self.react(a, e);
            }
        }
        true
    }
    fn char(&mut self, a: &mut App, c: char) -> bool {
        let e = self.tree.char(c);
        self.react(a, e);
        true
    }
    fn wheel(&mut self, a: &mut App, x: f32, y: f32, lines: f32) {
        if self.side.over(a, T, x, y) { self.side.preview.wheel(a, lines) } else { self.tree.wheel(lines) }
    }
}
