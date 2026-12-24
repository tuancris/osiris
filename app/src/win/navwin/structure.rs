//! Structure (Alt+7): the symbols of the active file, parsed on another thread.

use super::super::app::{App, Focus};
use super::super::gfx::R;
use super::super::input::{Mods, mods};
use super::super::menu::{Action, MenuItem};
use super::super::panel::Panel;
use super::super::search::structure::icon;
use super::super::sys;
use super::super::tools::Tool;
use super::tree::{Ev, Node, Tree};
use super::*;
use crate::model::lsp::{Event, Symbol};
use crate::model::outline;
use std::any::Any;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;

const T: Tool = Tool::Structure;
const VIEW: u32 = 10;
const SORT: u32 = 11;
const FIELDS: u32 = 12;
const FOLLOW: u32 = 13;
const EXPAND: u32 = 14;
const COLLAPSE: u32 = 15;
const MAX: usize = 4 * 1024 * 1024;

pub struct Sym {
    pub kind: u8,
    detail: String,
    line: u32,
    /// UTF-16, as symbols carry it.
    col: u32,
    end: u32,
}

/// Fields and properties, and the variables of a class.
fn is_field(kind: u8, depth: usize) -> bool {
    matches!(kind, 7 | 8) || depth > 0 && matches!(kind, 13 | 14)
}
pub fn has_fields(items: &[Symbol], depth: usize) -> bool {
    items.iter().any(|s| is_field(s.kind, depth) || has_fields(&s.children, depth + 1))
}

/// The rows of the tree; keys are names, so they survive edits above a symbol.
pub fn build(items: &[Symbol], sort: bool, fields: bool) -> Vec<Node<Sym>> {
    fn walk(out: &mut Vec<Node<Sym>>, items: &[Symbol], parent: &str, depth: usize, sort: bool, fields: bool) {
        let mut seen: HashMap<&str, usize> = HashMap::new();
        let mut keyed: Vec<(String, &Symbol)> = items.iter().map(|s| {
            let n = seen.entry(&s.name).or_default();
            *n += 1;
            (format!("{parent}/{}#{n}", s.name), s)
        }).filter(|(_, s)| fields || !is_field(s.kind, depth)).collect();
        if sort {
            keyed.sort_by_key(|(_, s)| s.name.to_lowercase());
        }
        for (key, s) in keyed {
            let at = out.len();
            out.push(Node::new(key.clone(), depth, false, s.name.clone(), Sym { kind: s.kind, detail: s.detail.clone(), line: s.line, col: s.col, end: s.end_line }));
            walk(out, &s.children, &key, depth + 1, sort, fields);
            out[at].branch = out.len() > at + 1;
        }
    }
    let mut out = Vec::new();
    walk(&mut out, items, "", 0, sort, fields);
    out
}

pub struct Structure {
    pub tree: Tree<Sym>,
    items: Vec<Symbol>,
    path: Option<PathBuf>,
    /// Version of the document `items` belong to, and the one of the last frame.
    shown: Option<u64>,
    seen: u64,
    rx: Option<mpsc::Receiver<Vec<Symbol>>>,
    status: String,
    caret: Option<usize>,
}

impl Structure {
    pub fn new() -> Self {
        Self { tree: { let mut t = Tree::default(); t.open_branches = true; t }, items: Vec::new(), path: None, shown: None, seen: 0, rx: None, status: String::new(), caret: None }
    }
    fn load(&mut self, a: &mut App) {
        self.rx = None;
        let Some(d) = a.doc().filter(|d| d.page.is_none()) else {
            self.path = None;
            self.items.clear();
            self.rebuild();
            self.status = "No structure to show".into();
            return;
        };
        let path = d.doc.path.clone().unwrap_or_else(|| d.doc.title().into());
        if self.path.as_ref() != Some(&path) {
            self.items.clear();
            self.tree = { let mut t = Tree::default(); t.open_branches = true; t };
            self.status = "Loading…".into();
            self.caret = None;
        }
        self.shown = Some(d.doc.version);
        self.path = Some(path.clone());
        if d.doc.rope.len_bytes() > MAX {
            self.status = "The file is too large to show its structure".into();
            return;
        }
        let (rope, notify) = (d.doc.rope.clone(), a.notify());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(outline::symbols(&path, &rope.to_string()));
            notify();
        });
        self.rx = Some(rx);
    }
    fn rebuild(&mut self) {
        self.tree.set(build(&self.items, opt("structure.sort", false), opt("structure.fields", true)));
        self.caret = None;
    }
    fn open(&mut self, a: &mut App, focus: bool) {
        let (Some(n), Some(p)) = (self.tree.lead_node(), self.path.clone()) else { return };
        let (line, col) = (n.data.line, n.data.col);
        let Some(d) = a.doc().filter(|d| d.doc.path.as_ref().is_none_or(|q| *q == p)) else { return };
        let at = crate::model::lsp::from_lsp(&d.doc.rope, line, col);
        let (l, c) = d.doc.line_col(at);
        if d.doc.path.is_some() {
            go(a, T, &p, l, c, focus);
        } else if let Some(d) = a.doc_mut() {
            (d.doc.caret, d.doc.anchor) = (at, at);
            a.focus = if focus { Focus::Editor } else { Focus::Panel(T) };
            a.ensure_caret_visible();
        }
        self.caret = Some(l);
    }
    fn react(&mut self, a: &mut App, e: Ev) {
        match e {
            Ev::Open => self.open(a, true),
            Ev::Select(mouse) if opt("structure.autoscroll", false) || mouse && opt("structure.single_click", true) => self.open(a, false),
            _ => {}
        }
    }
    /// The innermost symbol around `line`.
    pub fn at_line(&self, line: usize) -> Option<usize> {
        self.tree.nodes.iter().enumerate().filter(|(_, n)| (n.data.line as usize..=n.data.end as usize).contains(&line)).max_by_key(|(_, n)| (n.depth, n.data.line)).map(|(i, _)| i)
    }
    fn view_items(&self) -> Vec<MenuItem> {
        let m = |l: &str, id, on| MenuItem::new(l, Action::Panel(T, id)).checked(on);
        let mut v = vec![m("Sort Alphabetically", SORT, opt("structure.sort", false)), MenuItem::sep()];
        if has_fields(&self.items, 0) {
            v.push(m("Show Fields", FIELDS, opt("structure.fields", true)));
            v.push(MenuItem::sep());
        }
        v.extend([
            m("Navigate with Single Click", SINGLE_CLICK, opt("structure.single_click", true)),
            m("Autoscroll to Source", AUTOSCROLL, opt("structure.autoscroll", false)),
            m("Always Select Opened Element", FOLLOW, opt("structure.follow", true)),
        ]);
        v
    }
}

impl Panel for Structure {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn actions(&self, _: &App) -> Vec<(u32, Icon, &'static str)> {
        if self.tree.nodes.is_empty() {
            return Vec::new();
        }
        vec![(EXPAND, icons::EXPAND_ALL, "Expand All"), (COLLAPSE, icons::COLLAPSE_ALL, "Collapse All"), (VIEW, icons::GROUP_BY, "View Options")]
    }
    fn options(&self, _: &App) -> Vec<MenuItem> {
        self.view_items()
    }
    fn opened(&mut self, a: &mut App) {
        self.load(a);
    }
    fn poll(&mut self, a: &mut App) {
        if let Some(items) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.rx = None;
            // A server only fills in for languages without a grammar.
            let ask = items.is_empty() && a.doc().is_some_and(|d| d.doc.path == self.path) && a.lsp_document_symbols().is_some();
            if !ask {
                self.status = "No symbols".into();
            }
            if !ask || self.items.is_empty() {
                self.items = items;
                self.rebuild();
            }
        }
        for e in &a.ide.nav_events {
            match e {
                Event::Symbols { path, items } if self.path.as_ref() == Some(path) && self.rx.is_none() => {
                    self.items = items.clone();
                    self.status = "No symbols".into();
                    self.rebuild();
                }
                Event::NavError { what: "textDocument/documentSymbol", message, .. } => self.status = message.clone(),
                _ => {}
            }
        }
    }
    fn paint(&mut self, a: &mut App, tool: Tool, r: R) {
        let now = a.doc().filter(|d| d.page.is_none()).map(|d| (d.doc.path.clone().unwrap_or_else(|| d.doc.title().into()), d.doc.version, d.doc.line_col(d.doc.caret).0));
        match &now {
            None if self.path.is_some() || self.status.is_empty() => self.load(a),
            Some((p, v, _)) => {
                // After an edit the outline follows once the text stood still for a frame.
                if self.path.as_ref() != Some(p) || self.shown != Some(*v) && self.seen == *v {
                    self.load(a);
                }
                self.seen = *v;
            }
            _ => {}
        }
        if let Some((_, _, line)) = now
            && self.caret != Some(line)
            && !self.tree.nodes.is_empty()
        {
            self.caret = Some(line);
            if opt("structure.follow", true) && let Some(i) = self.at_line(line) {
                self.tree.select(i);
            }
        }
        if self.tree.nodes.is_empty() {
            a.ui_empty(r, &self.status, &[]);
            return;
        }
        let focused = a.focus == Focus::Panel(tool);
        self.tree.paint(a, tool, r, focused, &mut |a, n, _, r, marks| {
            a.gfx.icon(icon(n.data.kind), a.theme.dark, r.x, r.y + 4.0, 16.0);
            let x = r.x + 21.0;
            let w = label(a, &n.label, R::new(x, r.y, r.r() - x, r.h), marks, a.theme.fg_strong);
            let x = x + w + 8.0;
            if x < r.r() - 16.0 {
                a.gfx.text(&n.data.detail, R::new(x, r.y, r.r() - x, r.h), Font::Ui13, a.theme.fg_muted, Align::Left);
            }
        });
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        let e = self.tree.click(a, T, id, x, y, n, &mods());
        self.react(a, e);
    }
    fn drag(&mut self, _: &mut App, _: f32, y: f32) {
        self.tree.drag(y);
    }
    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        if self.tree.context(id).is_none() {
            return;
        }
        let m = |l: &str, id| MenuItem::new(l, Action::Panel(T, id));
        a.open_menu(vec![m("Jump to Source", JUMP).icon(icons::EDIT_SOURCE).key("F4"), m("Find Usages", VIEW + 20).key("Alt+F7"), MenuItem::sep(), m("Copy", COPY).icon(icons::COPY).key("Ctrl+C")], x, y);
    }
    fn action(&mut self, a: &mut App, id: u32) {
        let flip = |k: &str, d: bool| set_opt(k, !opt(k, d));
        match id {
            VIEW => {
                let r = a.hit_rect(super::super::app::Hit::PanelAction(T, VIEW));
                a.open_menu_below(self.view_items(), r);
            }
            SORT => {
                flip("structure.sort", false);
                self.rebuild();
            }
            FIELDS => {
                flip("structure.fields", true);
                self.rebuild();
            }
            FOLLOW => {
                flip("structure.follow", true);
                self.caret = None;
            }
            SINGLE_CLICK => flip("structure.single_click", true),
            AUTOSCROLL => flip("structure.autoscroll", false),
            EXPAND => self.tree.expand_all(),
            COLLAPSE => {
                self.tree.collapse_all(0);
                // Not reopened by the caret until it moves.
                self.caret = a.doc().map(|d| d.doc.line_col(d.doc.caret).0);
            }
            JUMP => self.open(a, true),
            30 => {
                self.open(a, true);
                super::usages::start(a);
            }
            COPY => {
                if let Some(n) = self.tree.lead_node() {
                    sys::clipboard_set(a.hwnd, &n.label);
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_C if m.ctrl && !m.alt && !m.shift => self.action(a, COPY),
            VK_F7 if m.alt && !m.ctrl => self.action(a, 30),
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
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) {
        self.tree.wheel(lines);
    }
}
