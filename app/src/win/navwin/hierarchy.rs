//! Hierarchy: types (Ctrl+H), calls (Ctrl+Alt+H) and methods (Ctrl+Shift+H). A level is asked
//! for when its node opens, from the language server or from the project's text.

use super::super::app::{App, Focus, Hit};
use super::super::gfx::{Align, Font, R};
use super::super::input::{Mods, mods};
use super::super::menu::{Action, MenuItem};
use super::super::panel::Panel;
use super::super::search::structure::icon;
use super::super::sys;
use super::super::tools::Tool;
use super::tree::{Ev, Node, Tree};
use super::usages::token;
use super::*;
use crate::model::lsp::{self, CallItem, Event};
use crate::model::nav::hierarchy::{Entry, Files, Index, mark_methods};
use crate::model::nav::{search::is_test_path, usages::word_at};
use std::any::Any;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

const T: Tool = Tool::Hierarchy;
const INCOMING: u32 = 10;
const OUTGOING: u32 = 11;
const SORT: u32 = 12;
const REFRESH: u32 = 13;
const EXPAND: u32 = 14;
const COLLAPSE: u32 = 15;
const SCOPE: u32 = 20;
const BASE_ON: u32 = 21;
const SCOPES: u32 = 30;
const SCOPE_NAMES: [&str; 5] = ["All", "Production", "Tests", "Project Files", "Current File"];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Type,
    Call,
    Method,
}

/// Opens the hierarchy of the symbol at the caret.
pub fn open(a: &mut App, mode: Mode) {
    let Some(mut t) = Tab::at_caret(a, mode) else {
        a.flash("Place the caret on a symbol first");
        return;
    };
    a.show_tool(T);
    a.focus = Focus::Panel(T);
    a.panel::<Hierarchy, _>(T, |h, a| {
        t.start(a);
        let reuse = h.tabs.get(h.active).is_some_and(|t| !t.pinned);
        if reuse {
            h.tabs[h.active] = t;
        } else {
            h.tabs.push(t);
            h.active = h.tabs.len() - 1;
        }
        use_tool(T);
    });
}

struct Level {
    entry: Entry,
    raw: Option<serde_json::Value>,
    parent: Option<usize>,
    /// `None`: not asked yet.
    children: Option<Vec<usize>>,
    waiting: bool,
    recursive: bool,
}

/// What a worker answers: the level of `node`, or the root with the class index.
enum Reply {
    Root(Option<Entry>, Arc<Index>),
    Level(usize, Vec<(Entry, Option<serde_json::Value>)>),
}

pub struct Row {
    node: Option<usize>,
}

pub struct Tab {
    pub mode: Mode,
    /// Callers or supertypes; else callees or subtypes.
    pub incoming: bool,
    symbol: String,
    /// Where it was asked for.
    origin: (PathBuf, usize, usize),
    method: Option<String>,
    levels: Vec<Level>,
    pub tree: Tree<Row>,
    pub pinned: bool,
    /// Requests to the server: token → node (`None`: the root).
    asked: HashMap<u64, Option<usize>>,
    index: Option<Arc<Index>>,
    by_name: bool,
    rx: mpsc::Receiver<Reply>,
    tx: mpsc::Sender<Reply>,
    stop: Arc<AtomicBool>,
    status: String,
}
impl Drop for Tab {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn from_server(i: &CallItem) -> (Entry, Option<serde_json::Value>) {
    let e = Entry {
        name: i.name.clone(),
        detail: i.detail.clone(),
        kind: i.kind,
        path: i.path.clone(),
        line: i.line as usize,
        col: i.col as usize,
        calls: i.calls,
        site: i.call.map(|(l, c)| (l as usize, c as usize)),
        defines: None,
    };
    (e, Some(i.raw.clone()))
}

impl Tab {
    fn at_caret(a: &App, mode: Mode) -> Option<Self> {
        let d = a.doc().filter(|d| d.page.is_none())?;
        let path = d.doc.path.clone()?;
        let (line, col) = d.doc.line_col(d.doc.caret);
        let text = d.doc.line_text(line);
        let word = word_at(&text, col);
        let symbol = word.map(|(b, e)| text.chars().skip(b).take(e - b).collect::<String>());
        if mode == Mode::Call && symbol.is_none() {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        Some(Self {
            mode,
            incoming: mode == Mode::Call,
            symbol: symbol.unwrap_or_default(),
            origin: (path, line, word.map_or(col, |w| w.0)),
            method: None,
            levels: Vec::new(),
            tree: Tree::default(),
            pinned: false,
            asked: HashMap::new(),
            index: None,
            by_name: false,
            rx,
            tx,
            stop: Arc::default(),
            status: String::new(),
        })
    }

    fn title(&self) -> String {
        let name = match &self.method {
            Some(m) => m,
            None => self.levels.first().map_or(&self.symbol, |l| &l.entry.name),
        };
        match (self.mode, self.incoming) {
            (Mode::Call, true) => format!("Callers of {name}"),
            (Mode::Call, false) => format!("Callees of {name}"),
            (Mode::Method, _) => format!("Method Hierarchy of {name}"),
            (_, true) => format!("Supertypes of {name}"),
            (_, false) => format!("Subtypes of {name}"),
        }
    }

    fn work(&self, a: &App, f: impl FnOnce(&Path, Vec<PathBuf>, HashMap<PathBuf, String>, &AtomicBool) -> Reply + Send + 'static) {
        let root = a.project.clone().or_else(|| self.origin.0.parent().map(Path::to_path_buf)).unwrap_or_default();
        let (excluded, open, notify, tx, stop) = (a.excluded_dirs(), overlay(a), a.notify(), self.tx.clone(), self.stop.clone());
        std::thread::spawn(move || {
            let r = f(&root, excluded, open, &stop);
            if !stop.load(Ordering::Relaxed) {
                let _ = tx.send(r);
                notify();
            }
        });
    }

    /// Asks for the root, from the start.
    fn start(&mut self, a: &mut App) {
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::default();
        (self.tx, self.rx) = mpsc::channel();
        self.levels.clear();
        self.asked.clear();
        self.by_name = false;
        self.index = None;
        self.status = "Loading…".into();
        self.flatten(a);
        let (path, line, _) = self.origin.clone();
        // Python classes come from the project's text: servers leave out what they did not
        // open, and none knows Odoo's `_inherit`.
        if self.mode != Mode::Call && path.extension().is_some_and(|e| e == "py") {
            let (mode, word) = (self.mode, self.symbol.clone());
            self.work(a, move |root, excluded, open, stop| {
                let i = Index::load(root, excluded, &open, stop);
                let e = match mode {
                    Mode::Method => i.around(&path, line).map(|c| i.root(c, Some(&word))),
                    _ => i.at(&path, line, &word).map(|c| i.root(c, None)),
                };
                Reply::Root(e, Arc::new(i))
            });
            if self.mode == Mode::Method {
                self.method = Some(self.symbol.clone());
            }
            return;
        }
        let t = token();
        let sent = if self.mode == Mode::Method {
            self.method = Some(self.symbol.clone());
            self.prepare_class(a, t)
        } else {
            a.doc().is_some_and(|d| d.doc.path.as_ref() == Some(&path)) && a.lsp_prepare_hierarchy(self.mode == Mode::Type, t)
        };
        if sent {
            self.asked.insert(t, None);
        } else {
            self.without_server(a, None);
        }
    }

    /// Method hierarchy: asks for the type around the method.
    fn prepare_class(&self, a: &mut App, t: u64) -> bool {
        fn around(v: &[lsp::Symbol], line: usize) -> Option<&lsp::Symbol> {
            let s = v.iter().find(|s| (s.line as usize..=s.end_line as usize).contains(&line))?;
            around(&s.children, line).or_else(|| matches!(s.kind, 5 | 10 | 11 | 23).then_some(s))
        }
        let (path, line, _) = &self.origin;
        let Some(rope) = a.docs.iter().find(|d| d.doc.path.as_ref() == Some(path)).map(|d| d.doc.rope.clone()) else { return false };
        let symbols = crate::model::outline::symbols(path, &rope.to_string());
        let Some(c) = around(&symbols, *line) else { return false };
        let pos = lsp::from_lsp(&rope, c.line, c.col);
        let Some(l) = lsp::language_id(path).and_then(|lang| a.ide.lsp.get_mut(lang)) else { return false };
        if l.supports("typeHierarchyProvider") == Some(false) {
            return false;
        }
        l.prepare_hierarchy(true, path, &rope, pos, t);
        true
    }

    /// The server is missing or cannot do it: calls are found by name, types are not.
    fn without_server(&mut self, a: &App, why: Option<String>) {
        if self.mode != Mode::Call {
            self.status = why.unwrap_or_else(|| "The language server of this file has no type hierarchy".into());
            return;
        }
        self.by_name = true;
        let (path, line, col) = self.origin.clone();
        self.levels.clear();
        self.push(None, Entry { name: self.symbol.clone(), kind: 12, path, line, col, ..Default::default() }, None);
        self.status = "Found by name, without a language server".into();
        self.expand_root(a);
    }

    fn push(&mut self, parent: Option<usize>, entry: Entry, raw: Option<serde_json::Value>) -> usize {
        let mut up = parent;
        let mut recursive = false;
        while let Some(i) = up {
            let e = &self.levels[i].entry;
            recursive |= e.name == entry.name && e.path == entry.path && (e.line == entry.line || i == 0 && self.by_name);
            up = self.levels[i].parent;
        }
        // A type of another library has no source here.
        let leaf = recursive || entry.path.as_os_str().is_empty();
        self.levels.push(Level { entry, raw, parent, children: leaf.then(Vec::new), waiting: false, recursive });
        self.levels.len() - 1
    }

    fn expand_root(&mut self, a: &App) {
        self.flatten(a);
        self.tree.set_open(0, true);
        self.tree.select(0);
    }

    /// Asks for the levels of open nodes that have none yet.
    fn ensure(&mut self, a: &mut App) {
        let want: Vec<usize> = (0..self.tree.nodes.len()).filter(|&i| self.tree.nodes[i].branch && self.tree.is_open(i)).filter_map(|i| self.tree.nodes[i].data.node).filter(|&n| self.levels[n].children.is_none() && !self.levels[n].waiting).collect();
        for n in want {
            self.ask(a, n);
        }
    }

    fn ask(&mut self, a: &mut App, n: usize) {
        self.levels[n].waiting = true;
        let (e, up) = (self.levels[n].entry.clone(), self.incoming);
        if let Some(i) = self.index.clone() {
            let v = i.level(&e, up, self.method.as_deref()).into_iter().map(|e| (e, None)).collect();
            self.level(a, n, v);
            return;
        }
        if self.by_name {
            self.work(a, move |root, excluded, overlay, cancel| {
                let f = Files { root, path: &e.path, excluded, overlay: &overlay, cancel };
                let v = if up { f.callers(&e.name) } else { f.callees(&e.name, (&e.path, e.line)) };
                Reply::Level(n, v.into_iter().map(|e| (e, None)).collect())
            });
            return;
        }
        let method = match (self.mode, up) {
            (Mode::Call, true) => "callHierarchy/incomingCalls",
            (Mode::Call, false) => "callHierarchy/outgoingCalls",
            (_, true) => "typeHierarchy/supertypes",
            (_, false) => "typeHierarchy/subtypes",
        };
        let t = token();
        let raw = self.levels[n].raw.clone().unwrap_or_default();
        if a.lsp_hierarchy_level(&self.origin.0, method, raw, t) {
            self.asked.insert(t, Some(n));
        } else {
            self.status = "The language server stopped".into();
            self.level(a, n, Vec::new());
        }
    }

    fn level(&mut self, a: &App, n: usize, items: Vec<(Entry, Option<serde_json::Value>)>) {
        if n >= self.levels.len() {
            return;
        }
        let v = items.into_iter().map(|(e, raw)| self.push(Some(n), e, raw)).collect();
        self.levels[n].children = Some(v);
        self.levels[n].waiting = false;
        self.flatten(a);
    }

    fn poll(&mut self, a: &mut App) {
        let mut got = Vec::new();
        for e in &a.ide.nav_events {
            match e {
                Event::CallItems { token, items } => {
                    if let Some(n) = self.asked.remove(token) {
                        got.push((n, Ok(items.iter().map(from_server).collect::<Vec<_>>())));
                    }
                }
                Event::NavError { token, message, .. } => {
                    if let Some(n) = self.asked.remove(token) {
                        got.push((n, Err(message.clone())));
                    }
                }
                _ => {}
            }
        }
        for (n, r) in got {
            match (n, r) {
                (None, Ok(v)) if !v.is_empty() => {
                    let (e, raw) = v.into_iter().next().unwrap_or_default();
                    self.status.clear();
                    self.push(None, e, raw);
                    self.expand_root(a);
                }
                (None, Ok(_)) => self.without_server(a, Some(format!("No hierarchy for '{}'", self.symbol))),
                (None, Err(e)) => self.without_server(a, Some(e)),
                (Some(n), Ok(v)) => match self.method.clone() {
                    Some(m) => self.work(a, move |_, _, open, _| {
                        let (mut e, raw): (Vec<_>, Vec<_>) = v.into_iter().unzip();
                        mark_methods(&mut e, &m, &open);
                        Reply::Level(n, e.into_iter().zip(raw).collect())
                    }),
                    None => self.level(a, n, v),
                },
                (Some(n), Err(e)) => {
                    self.status = e;
                    self.level(a, n, Vec::new());
                }
            }
        }
        while let Ok(r) = self.rx.try_recv() {
            match r {
                Reply::Root(Some(e), i) => {
                    self.index = Some(i);
                    self.status.clear();
                    self.push(None, e, None);
                    self.expand_root(a);
                }
                Reply::Root(None, _) => self.status = "Place the caret in a class to see its hierarchy".into(),
                Reply::Level(n, v) => self.level(a, n, v),
            }
        }
        // The server went away with questions open.
        if !self.asked.is_empty() && lsp::language_id(&self.origin.0).is_none_or(|l| !a.ide.lsp.contains_key(l)) {
            self.asked.clear();
            self.levels.clear();
            self.without_server(a, Some("The language server stopped".into()));
        }
        self.ensure(a);
    }

    fn shown(&self, a: &App, e: &Entry) -> bool {
        let scope = scope();
        if scope == 0 || e.path.as_os_str().is_empty() {
            return scope == 0;
        }
        let inside = a.project.as_ref().is_none_or(|p| e.path.starts_with(p));
        match scope {
            1 => inside && !is_test_path(&rel(a, &e.path)),
            2 => inside && is_test_path(&rel(a, &e.path)),
            3 => inside,
            _ => e.path == self.origin.0,
        }
    }

    fn flatten(&mut self, a: &App) {
        fn walk(t: &Tab, a: &App, n: usize, depth: usize, key: &str, out: &mut Vec<Node<Row>>) {
            let l = &t.levels[n];
            let mut kids: Vec<usize> = l.children.iter().flatten().copied().filter(|&c| t.shown(a, &t.levels[c].entry)).collect();
            if opt("hierarchy.sort", false) {
                kids.sort_by_key(|&c| t.levels[c].entry.name.to_lowercase());
            }
            let key = format!("{key}/{}:{}:{}", l.entry.path.display(), l.entry.line, l.entry.name);
            out.push(Node::new(key.clone(), depth, l.children.is_none() || !kids.is_empty(), l.entry.name.clone(), Row { node: Some(n) }));
            if l.children.is_none() {
                out.push(Node::new(format!("{key}/…"), depth + 1, false, "Loading…", Row { node: None }));
            }
            for c in kids {
                walk(t, a, c, depth + 1, &key, out);
            }
        }
        let mut out = Vec::new();
        if !self.levels.is_empty() {
            walk(self, a, 0, 0, "", &mut out);
        }
        self.tree.set(out);
    }

    fn flip(&mut self, a: &App, incoming: bool) {
        self.incoming = incoming;
        let Some(root) = self.levels.first() else { return };
        let (e, raw) = (root.entry.clone(), root.raw.clone());
        // Answers of the other direction are dropped.
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::default();
        (self.tx, self.rx) = mpsc::channel();
        self.asked.clear();
        self.levels.clear();
        self.push(None, e, raw);
        self.expand_root(a);
    }
}

fn scope() -> u8 {
    crate::state::get("hierarchy.scope").and_then(|v| v.parse().ok()).unwrap_or(0u8).min(4)
}

pub struct Hierarchy {
    pub tabs: Vec<Tab>,
    pub active: usize,
    menu_tab: usize,
    rail: Rail,
}

impl Hierarchy {
    pub fn new() -> Self {
        Self { tabs: Vec::new(), active: 0, menu_tab: 0, rail: Rail::default() }
    }
    fn open(&mut self, a: &mut App, focus: bool) {
        let Some(t) = self.tabs.get(self.active) else { return };
        let Some(l) = t.tree.lead_node().and_then(|n| n.data.node).map(|n| &t.levels[n]) else { return };
        if l.entry.path.as_os_str().is_empty() {
            return;
        }
        let e = &l.entry;
        let (line, col) = e.site.unwrap_or((e.line, e.col));
        let utf16 = l.raw.is_some() && t.method.is_none();
        let p = e.path.clone();
        go(a, T, &p, line, if utf16 { 0 } else { col }, focus);
        // The server counts in UTF-16.
        if utf16 && let Some(d) = a.doc_mut().filter(|d| d.doc.path.as_ref() == Some(&p)) {
            let at = lsp::from_lsp(&d.doc.rope, line as u32, col as u32);
            (d.doc.caret, d.doc.anchor) = (at, at);
            a.ensure_caret_visible();
        }
    }
    fn react(&mut self, a: &mut App, e: Ev) {
        match e {
            Ev::Open => self.open(a, true),
            Ev::Select(mouse) if opt("hierarchy.autoscroll", false) || mouse && opt("hierarchy.single_click", false) => self.open(a, false),
            _ => {}
        }
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.ensure(a);
        }
    }
    fn close(&mut self, a: &mut App, i: usize) {
        if i < self.tabs.len() {
            self.tabs.remove(i);
            if self.active > i || self.active >= self.tabs.len() {
                self.active = self.active.saturating_sub(1);
            }
        }
        if self.tabs.is_empty() {
            a.hide_tool(T);
        }
    }
    fn buttons(&self) -> Vec<Btn> {
        let Some(t) = self.tabs.get(self.active) else { return Vec::new() };
        let any = !t.tree.nodes.is_empty();
        let (up, down) = if t.mode == Mode::Call { ("Callers Hierarchy", "Callees Hierarchy") } else { ("Supertypes Hierarchy", "Subtypes Hierarchy") };
        vec![
            btn(INCOMING, icons::ARROW_UP, up, "").on(t.incoming).enabled(any),
            btn(OUTGOING, icons::ARROW_DOWN, down, "").on(!t.incoming).enabled(any),
            btn(SORT, icons::SORT_ALPHA, "Sort Alphabetically", "").on(opt("hierarchy.sort", false)).rule(),
            btn(EXPAND, icons::EXPAND_ALL, "Expand All", "Ctrl+Plus").enabled(any),
            btn(COLLAPSE, icons::COLLAPSE_ALL, "Collapse All", "Ctrl+Minus").enabled(any),
            btn(REFRESH, icons::REFRESH, "Refresh", "Ctrl+F5").rule(),
            btn(AUTOSCROLL, icons::SCROLL_TO_SOURCE, "Autoscroll to Source", "").on(opt("hierarchy.autoscroll", false)),
        ]
    }
}

impl Panel for Hierarchy {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn header(&mut self, a: &mut App, tool: Tool, r: R) -> bool {
        let tabs: Vec<_> = self.tabs.iter().map(|t| (t.title(), String::new(), t.pinned)).collect();
        tabs_header(a, tool, r, &tabs, self.active, true);
        true
    }
    fn options(&self, _: &App) -> Vec<MenuItem> {
        let m = |l: &str, id, on| MenuItem::new(l, Action::Panel(T, id)).checked(on);
        vec![m("Navigate with Single Click", SINGLE_CLICK, opt("hierarchy.single_click", false)), m("Autoscroll to Source", AUTOSCROLL, opt("hierarchy.autoscroll", false))]
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        rail_tip(&self.buttons(), id)
    }
    fn poll(&mut self, a: &mut App) {
        for t in &mut self.tabs {
            t.poll(a);
        }
    }
    fn paint(&mut self, a: &mut App, tool: Tool, r: R) {
        if self.tabs.is_empty() {
            a.ui_empty(r, "Press Ctrl+H for the type hierarchy or Ctrl+Alt+H for the call hierarchy of a symbol", &[]);
            return;
        }
        let b = self.buttons();
        let r = self.rail.paint(a, tool, r, &b);
        let t = &mut self.tabs[self.active];
        let r = combo_bar(a, tool, r, "Scope", SCOPE_NAMES[scope() as usize], SCOPE, if t.levels.is_empty() { "" } else { &t.status }, false);
        if t.tree.nodes.is_empty() {
            a.ui_empty(r, &t.status, &[]);
            return;
        }
        let focused = a.focus == Focus::Panel(tool);
        let (levels, by_method) = (&t.levels, t.method.is_some());
        let empty = levels[0].children.as_ref().is_some_and(Vec::is_empty);
        let nothing = match (t.mode, t.incoming) {
            (Mode::Call, true) => "No callers",
            (Mode::Call, false) => "No callees",
            (_, true) => "No supertypes",
            _ => "No subtypes",
        };
        t.tree.paint(a, tool, r, focused, &mut |a, n, i, r, marks| {
            let th = a.theme;
            let Some(l) = n.data.node.map(|n| &levels[n]) else {
                a.gfx.text(&n.label, r, Font::Ui13, th.fg_muted, Align::Left);
                return;
            };
            let e = &l.entry;
            let mut x = r.x;
            if by_method {
                // Whether the class defines the method.
                let (s, c) = match e.defines {
                    Some(true) => ("+", th.success),
                    Some(false) => ("–", th.fg_faint),
                    None => ("", th.fg_faint),
                };
                a.gfx.text(s, R::new(x, r.y, 14.0, r.h), Font::Ui13Bold, c, Align::Center);
                x += 18.0;
            }
            a.gfx.icon(icon(e.kind), th.dark, x, r.y + 4.0, 16.0);
            x += 21.0;
            let bold = i == 0 && marks.is_empty();
            let w = if bold {
                a.gfx.text(&e.name, R::new(x, r.y, (r.r() - x).max(0.0), r.h), Font::Ui13Bold, th.fg_strong, Align::Left);
                a.gfx.measure(&e.name, Font::Ui13Bold)
            } else {
                label(a, &e.name, R::new(x, r.y, r.r() - x, r.h), marks, if e.defines == Some(false) || e.path.as_os_str().is_empty() { th.fg_muted } else { th.fg_strong })
            };
            x += w + 8.0;
            let file = e.path.file_name().unwrap_or_default().to_string_lossy();
            let place = if file.is_empty() { "library".to_owned() } else if e.kind == 1 { String::new() } else { format!("{file}:{}", e.site.map_or(e.line, |s| s.0) + 1) };
            let calls = if e.calls > 1 { plural(e.calls, "usage") } else { String::new() };
            for (s, c) in [(e.detail.as_str(), th.fg_muted), (place.as_str(), th.fg_faint), (calls.as_str(), th.fg_faint), (if l.recursive { "recursive" } else { "" }, th.warning), (if i == 0 && empty { nothing } else { "" }, th.fg_muted)] {
                if !s.is_empty() && x < r.r() - 12.0 {
                    a.gfx.text(s, R::new(x, r.y, r.r() - x, r.h), Font::Ui13, c, Align::Left);
                    x += a.gfx.measure(s, Font::Ui13) + 8.0;
                }
            }
        });
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        use_tool(T);
        match id {
            RAIL_MORE => self.rail.more(a, T, &self.buttons()),
            SCOPE => {
                let r = a.hit_rect(Hit::Panel(T, id));
                let now = scope();
                a.open_menu_below(SCOPE_NAMES.iter().enumerate().map(|(i, l)| MenuItem::new(*l, Action::Panel(T, SCOPES + i as u32)).checked(now == i as u8)).collect(), r);
            }
            TAB..TAB_CLOSE => self.active = ((id - TAB) as usize).min(self.tabs.len().saturating_sub(1)),
            TAB_CLOSE..JUMP => self.close(a, (id - TAB_CLOSE) as usize),
            TREE_BAR | ROWS.. => {
                let Some(t) = self.tabs.get_mut(self.active) else { return };
                let e = t.tree.click(a, T, id, x, y, n, &mods());
                self.react(a, e);
            }
            _ => self.action(a, id),
        }
    }
    fn drag(&mut self, _: &mut App, _: f32, y: f32) {
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.tree.drag(y);
        }
    }
    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        if (TAB..TAB_CLOSE + 100).contains(&id) {
            self.menu_tab = ((id - TAB) % 100) as usize;
            let pinned = self.tabs.get(self.menu_tab).is_some_and(|t| t.pinned);
            a.open_menu(tab_menu(T, self.tabs.len(), pinned), x, y);
            return;
        }
        let Some(t) = self.tabs.get_mut(self.active) else { return };
        let Some(i) = t.tree.context(id) else { return };
        let Some(n) = t.tree.nodes[i].data.node else { return };
        let source = !t.levels[n].entry.path.as_os_str().is_empty();
        let m = |l: &str, id| MenuItem::new(l, Action::Panel(T, id));
        let mut v = vec![m("Jump to Source", JUMP).icon(icons::EDIT_SOURCE).key("F4").enabled(source)];
        if n != 0 {
            v.push(m("Base on This Symbol", BASE_ON).enabled(source));
        }
        v.extend([MenuItem::sep(), m("Copy", COPY).icon(icons::COPY).key("Ctrl+C")]);
        a.open_menu(v, x, y);
    }
    fn action(&mut self, a: &mut App, id: u32) {
        let Some(t) = self.tabs.get_mut(self.active) else { return };
        match id {
            NEXT | PREV => {
                if t.tree.step(id == NEXT, |n| n.data.node.is_some_and(|n| n != 0)) {
                    let focus = a.focus != Focus::Panel(T);
                    self.open(a, focus);
                }
            }
            INCOMING | OUTGOING => {
                t.flip(a, id == INCOMING);
                t.ensure(a);
            }
            SORT => {
                set_opt("hierarchy.sort", !opt("hierarchy.sort", false));
                self.tabs.iter_mut().for_each(|t| t.flatten(a));
            }
            SCOPES..=34 => {
                crate::state::set("hierarchy.scope", &(id - SCOPES).to_string());
                self.tabs.iter_mut().for_each(|t| t.flatten(a));
            }
            EXPAND => {
                // What is loaded, and one level below it.
                t.tree.expand_all();
                t.ensure(a);
            }
            COLLAPSE => t.tree.collapse_all(1),
            REFRESH => {
                // Asked again where the caret was.
                let (p, l, c) = t.origin.clone();
                let focus = a.focus;
                a.goto(&p, l, c);
                a.focus = focus;
                t.start(a);
            }
            AUTOSCROLL => set_opt("hierarchy.autoscroll", !opt("hierarchy.autoscroll", false)),
            SINGLE_CLICK => set_opt("hierarchy.single_click", !opt("hierarchy.single_click", false)),
            JUMP => self.open(a, true),
            BASE_ON => {
                let Some(l) = t.tree.lead_node().and_then(|n| n.data.node).map(|n| &t.levels[n]) else { return };
                let (e, raw) = (l.entry.clone(), l.raw.clone());
                t.symbol.clone_from(&e.name);
                t.origin = (e.path.clone(), e.line, e.col);
                t.levels.truncate(1);
                t.levels[0].entry = Entry { site: None, calls: 0, ..e };
                t.levels[0].raw = raw;
                t.flip(a, t.incoming);
                t.ensure(a);
            }
            COPY => {
                if let Some(n) = t.tree.lead_node() {
                    sys::clipboard_set(a.hwnd, &n.label);
                }
            }
            CLOSE_TAB => self.close(a, self.menu_tab),
            CLOSE_ALL => {
                self.tabs.clear();
                self.active = 0;
                a.hide_tool(T);
            }
            CLOSE_OTHERS => {
                if self.menu_tab < self.tabs.len() {
                    let t = self.tabs.swap_remove(self.menu_tab);
                    self.tabs = vec![t];
                    self.active = 0;
                }
            }
            PIN_TAB => {
                if let Some(t) = self.tabs.get_mut(self.menu_tab) {
                    t.pinned = !t.pinned;
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        let Some(t) = self.tabs.get_mut(self.active) else { return false };
        match VIRTUAL_KEY(vk) {
            VK_F5 if m.ctrl && !m.alt && !m.shift => self.action(a, REFRESH),
            VK_C if m.ctrl && !m.alt && !m.shift => self.action(a, COPY),
            _ => {
                let Some(e) = t.tree.key(vk, m) else { return false };
                self.react(a, e);
            }
        }
        true
    }
    fn char(&mut self, a: &mut App, c: char) -> bool {
        let Some(t) = self.tabs.get_mut(self.active) else { return false };
        let e = t.tree.char(c);
        self.react(a, e);
        true
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) {
        if let Some(t) = self.tabs.get_mut(self.active) {
            t.tree.wheel(lines);
        }
    }
}
