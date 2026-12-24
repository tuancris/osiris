//! Find Usages (Alt+F7): one tab per search, a tree by usage type, folder and file, and a preview.

use super::super::app::{App, Focus, Hit};
use super::super::gfx::{Font, R};
use super::super::input::{Mods, mods};
use super::super::menu::{Action, MenuItem};
use super::super::panel::Panel;
use super::super::search::LineColors;
use super::super::sys;
use super::super::tools::Tool;
use super::tree::{Ev, Node, Tree, counts};
use super::*;
use crate::model::lsp::{Event, Loc, LocKind};
use crate::model::nav::search::{self, Session, is_test_path};
use crate::model::nav::usages::{self as model, Kind, Usage};
use std::any::Any;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;

const T: Tool = Tool::FindUsages;
const RERUN: u32 = 10;
const GROUP: u32 = 11;
const F_READ: u32 = 12;
const F_WRITE: u32 = 13;
const F_IMPORT: u32 = 14;
const EXPAND: u32 = 15;
const COLLAPSE: u32 = 16;
const PREVIEW_ON: u32 = 17;
const EXPORT: u32 = 18;
const SCOPE: u32 = 20;
const BY_TYPE: u32 = 30;
const BY_DIR: u32 = 31;
const BY_FILE: u32 = 32;
const NEW_TAB: u32 = 33;
const SCOPES: u32 = 40;
pub const SCOPE_NAMES: [&str; 3] = ["Project Files", "Project Production Files", "Project Test Files"];

/// Tokens of the requests of these windows (answers carry them back).
pub fn token() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1 << 32);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

enum Wait {
    /// The language server's answer.
    Server,
    /// The lines around it, read on another thread.
    Lines(mpsc::Receiver<Vec<Usage>>),
    /// No language server: the word in the project's files.
    Words(Box<Session>),
    Done,
}

/// One usage search, shown in a tab or in the popup.
pub struct Search {
    pub symbol: String,
    /// Where it started, to run it again.
    origin: Option<(PathBuf, usize, usize)>,
    token: u64,
    wait: Wait,
    pub usages: Vec<Usage>,
    pub error: Option<String>,
    pub note: Option<&'static str>,
}

impl Search {
    /// Searches the symbol at the caret.
    pub fn at_caret(a: &mut App) -> Option<Self> {
        let d = a.doc().filter(|d| d.page.is_none())?;
        let path = d.doc.path.clone()?;
        let (line, col) = d.doc.line_col(d.doc.caret);
        let text = d.doc.line_text(line);
        let (b, e) = model::word_at(&text, col)?;
        let symbol: String = text.chars().skip(b).take(e - b).collect();
        let mut s = Self { symbol, origin: Some((path, line, b)), token: 0, wait: Wait::Done, usages: Vec::new(), error: None, note: None };
        s.ask(a);
        Some(s)
    }

    /// Results that came from elsewhere (implementations, a type's subclasses).
    pub fn of_locations(a: &App, symbol: String, items: Vec<Loc>) -> Self {
        let mut s = Self { symbol, origin: None, token: 0, wait: Wait::Done, usages: Vec::new(), error: None, note: None };
        s.read_lines(a, items);
        s
    }

    fn ask(&mut self, a: &mut App) {
        self.token = token();
        self.error = None;
        self.note = None;
        if a.lsp_usages(self.token) {
            self.wait = Wait::Server;
        } else {
            self.words(a, "No language server for this file: text occurrences");
        }
    }

    fn words(&mut self, a: &App, note: &'static str) {
        let root = a.project.clone().or_else(|| self.origin.as_ref()?.0.parent().map(Path::to_path_buf)).unwrap_or_default();
        let q = search::Query { pattern: self.symbol.clone(), case_sensitive: true, whole_word: true, excluded: a.excluded_dirs(), ..Default::default() };
        match Session::start(&root, q, overlay(a), a.notify()) {
            Ok(s) => {
                self.note = Some(note);
                self.wait = Wait::Words(Box::new(s));
            }
            Err(e) => {
                self.error = Some(e);
                self.wait = Wait::Done;
            }
        }
    }

    fn read_lines(&mut self, a: &App, items: Vec<Loc>) {
        let (root, open, notify) = (a.project.clone().unwrap_or_default(), overlay(a), a.notify());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(model::load(&root, items, &open));
            notify();
        });
        self.wait = Wait::Lines(rx);
    }

    /// Runs it again from the same place; false when that is not possible.
    pub fn rerun(&mut self, a: &mut App) -> bool {
        let Some((path, line, col)) = self.origin.clone() else { return false };
        let focus = a.focus;
        a.goto(&path, line, col);
        a.focus = focus;
        self.ask(a);
        true
    }
    pub fn can_rerun(&self) -> bool {
        self.origin.is_some()
    }
    pub fn loading(&self) -> bool {
        !matches!(self.wait, Wait::Done)
    }
    pub fn stop(&mut self) {
        self.wait = Wait::Done;
    }

    /// Takes what arrived; true when the search changed.
    pub fn poll(&mut self, a: &App) -> bool {
        match &mut self.wait {
            Wait::Done => false,
            Wait::Server => {
                for e in &a.ide.nav_events {
                    match e {
                        Event::Locations { kind: LocKind::Usages(t), items } if *t == self.token => {
                            let items = items.clone();
                            self.read_lines(a, items);
                            return true;
                        }
                        Event::NavError { token, message, .. } if *token == self.token => {
                            self.error = Some(message.clone());
                            self.wait = Wait::Done;
                            return true;
                        }
                        _ => {}
                    }
                }
                // The server died before it answered.
                let lang = self.origin.as_ref().and_then(|o| crate::model::lsp::language_id(&o.0));
                if lang.is_none_or(|l| !a.ide.lsp.contains_key(l)) {
                    self.words(a, "The language server stopped: text occurrences");
                    return true;
                }
                false
            }
            Wait::Lines(rx) => match rx.try_recv() {
                Ok(u) => {
                    self.usages = u;
                    self.wait = Wait::Done;
                    true
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.error = Some("Cannot read the results".into());
                    self.wait = Wait::Done;
                    true
                }
                _ => false,
            },
            Wait::Words(s) => {
                if !s.poll() {
                    return false;
                }
                if s.done {
                    self.usages = model::from_hits(&a.project.clone().unwrap_or_default(), &s.files);
                    if let Some((p, l, c)) = &self.origin {
                        self.usages.retain(|u| !(u.kind == Kind::Declaration && u.path == *p && u.line == *l && u.col == *c));
                    }
                    self.wait = Wait::Done;
                }
                true
            }
        }
    }
}

/// Alt+F7 and the menus.
pub fn start(a: &mut App) -> bool {
    let Some(s) = Search::at_caret(a) else {
        a.flash("Place the caret on a symbol to find its usages");
        return false;
    };
    show(a, s);
    true
}
pub fn show(a: &mut App, s: Search) {
    a.panel::<Usages, _>(T, |p, a| p.add(a, s));
    a.show_tool(T);
}
pub fn show_locations(a: &mut App, items: Vec<Loc>) {
    if items.is_empty() {
        a.flash("Nothing found");
        return;
    }
    let s = Search::of_locations(a, String::new(), items);
    show(a, s);
}

/// Which usages the filters leave.
#[derive(Clone, Copy, PartialEq)]
pub struct Filter {
    pub read: bool,
    pub write: bool,
    pub import: bool,
    /// Index into [`SCOPE_NAMES`].
    pub scope: u8,
}
impl Filter {
    pub fn load() -> Self {
        Self { read: opt("usages.read", true), write: opt("usages.write", true), import: opt("usages.import", true), scope: crate::state::get("usages.scope").and_then(|v| v.parse().ok()).unwrap_or(0).min(2) }
    }
    pub fn save(&self) {
        set_opt("usages.read", self.read);
        set_opt("usages.write", self.write);
        set_opt("usages.import", self.import);
        crate::state::set("usages.scope", &self.scope.to_string());
    }
    pub fn keeps(&self, u: &Usage) -> bool {
        (self.scope == 0 || is_test_path(&u.rel) == (self.scope == 2))
            && match u.kind {
                Kind::Read => self.read,
                Kind::Write => self.write,
                Kind::Import => self.import,
                _ => true,
            }
    }
}

type Key = (PathBuf, usize, usize);
fn key(u: &Usage) -> Key {
    (u.path.clone(), u.line, u.col)
}

pub enum Item {
    Root,
    Type(Kind),
    Dir,
    /// The usage whose file this is.
    File(usize),
    Usage(usize),
}

pub struct Tab {
    pub search: Search,
    pub tree: Tree<Item>,
    excluded: HashSet<Key>,
    pinned: bool,
    /// Usages below each branch.
    counts: std::collections::HashMap<usize, usize>,
    fresh: bool,
}

/// How usages are grouped: by usage type, by folder, by file.
#[derive(Clone, Copy, PartialEq)]
pub struct Groups {
    pub kind: bool,
    pub dir: bool,
    pub file: bool,
}

/// The tree of `usages` (those `filter` keeps).
pub fn build(usages: &[Usage], g: Groups, filter: Filter) -> Vec<Node<Item>> {
    let mut order: Vec<usize> = (0..usages.len()).filter(|&i| filter.keeps(&usages[i])).collect();
    order.sort_by(|&x, &y| {
        let (x, y) = (&usages[x], &usages[y]);
        let k = |u: &Usage| if g.kind { u.kind as u8 } else { 0 };
        let d = |u: &'_ Usage| if g.dir { split_rel(&u.rel).0.to_owned() } else { String::new() };
        (k(x), d(x), &x.rel, x.line, x.col).cmp(&(k(y), d(y), &y.rel, y.line, y.col))
    });
    let mut out = Vec::with_capacity(order.len() + 16);
    if order.is_empty() {
        return out;
    }
    out.push(Node::new("root", 0, true, "Found usages", Item::Root));
    let mut open: Vec<String> = Vec::new();
    for i in order {
        let u = &usages[i];
        let (dir, name) = split_rel(&u.rel);
        let mut path = Vec::new();
        if g.kind {
            path.push((format!("k{}", u.kind as u8), u.kind.label().to_owned(), Item::Type(u.kind)));
        }
        if g.dir {
            path.push((format!("d{dir}"), if dir.is_empty() { "." } else { dir }.to_owned(), Item::Dir));
        }
        if g.file {
            path.push((format!("f{}", u.rel), name.to_owned(), Item::File(i)));
        }
        let mut prefix = String::new();
        for (depth, (k, label, item)) in path.into_iter().enumerate() {
            prefix.push('\u{1}');
            prefix.push_str(&k);
            if open.get(depth) != Some(&prefix) {
                open.truncate(depth);
                open.push(prefix.clone());
                out.push(Node::new(prefix.clone(), depth + 1, true, label, item));
            }
        }
        out.push(Node::new(format!("{prefix}\u{1}{}:{}:{}", u.rel, u.line, u.col), open.len() + 1, false, u.text.clone(), Item::Usage(i)));
    }
    out
}

pub struct Usages {
    pub tabs: Vec<Tab>,
    pub active: usize,
    menu_tab: usize,
    groups: Groups,
    filter: Filter,
    rail: Rail,
    side: Side,
    colors: LineColors,
}

impl Usages {
    pub fn new() -> Self {
        Self {
            tabs: Vec::new(),
            active: 0,
            menu_tab: 0,
            groups: Groups { kind: opt("usages.by_type", true), dir: opt("usages.by_dir", false), file: opt("usages.by_file", true) },
            filter: Filter::load(),
            rail: Rail::default(),
            side: Side::new("usages", true),
            colors: LineColors::default(),
        }
    }

    pub fn add(&mut self, _: &mut App, search: Search) {
        let mut tab = Tab { search, tree: Tree::default(), excluded: HashSet::new(), pinned: false, counts: Default::default(), fresh: true };
        tab.tree.open_branches = false;
        self.filter = Filter::load();
        use_tool(T);
        let reuse = !opt("usages.new_tab", false) && self.tabs.get(self.active).is_some_and(|t| !t.pinned);
        if reuse {
            self.tabs[self.active] = tab;
        } else {
            self.tabs.push(tab);
            self.active = self.tabs.len() - 1;
        }
        self.rebuild(self.active);
    }

    fn rebuild(&mut self, i: usize) {
        let (g, f) = (self.groups, self.filter);
        let Some(t) = self.tabs.get_mut(i) else { return };
        t.tree.set(build(&t.search.usages, g, f));
        t.counts = counts(&t.tree.nodes, |n| usize::from(matches!(n.data, Item::Usage(_))));
        if t.tree.lead.is_none() && !t.tree.nodes.is_empty() {
            // The first usage is ready to open, as in IDEA.
            if t.fresh {
                t.tree.step(true, |n| matches!(n.data, Item::Usage(_)));
                t.tree.list.scroll = 0.0;
            }
            t.fresh = false;
        }
    }
    fn rebuild_all(&mut self) {
        for i in 0..self.tabs.len() {
            self.rebuild(i);
        }
    }

    pub fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }
    fn title(s: &Search) -> String {
        if s.symbol.is_empty() { "Usages".into() } else { format!("Usages of '{}'", s.symbol) }
    }

    /// The usages at or below node `i`.
    fn under(t: &Tab, i: usize) -> Vec<usize> {
        let of = |n: &Node<Item>| if let Item::Usage(u) = n.data { Some(u) } else { None };
        match of(&t.tree.nodes[i]) {
            Some(u) => vec![u],
            None => t.tree.nodes[t.tree.below(i)].iter().filter_map(of).collect(),
        }
    }
    fn struck(t: &Tab, i: usize) -> bool {
        !t.excluded.is_empty() && Self::under(t, i).iter().all(|&u| t.excluded.contains(&key(&t.search.usages[u])))
    }

    fn open(&mut self, a: &mut App, focus: bool) {
        let Some(t) = self.tabs.get(self.active) else { return };
        let Some(i) = t.tree.lead else { return };
        let all = Self::under(t, i);
        let Some(&u) = all.iter().find(|&&u| !t.excluded.contains(&key(&t.search.usages[u]))).or(all.first()) else { return };
        let u = &t.search.usages[u];
        let (p, l, c) = (u.path.clone(), u.line, u.col);
        go(a, T, &p, l, c, focus);
    }
    fn react(&mut self, a: &mut App, e: Ev) {
        match e {
            Ev::Open => self.open(a, true),
            Ev::Select(mouse) => {
                let leaf = self.tab().and_then(|t| t.tree.lead_node()).is_some_and(|n| matches!(n.data, Item::Usage(_)));
                if leaf && (opt("usages.autoscroll", false) || mouse && opt("usages.single_click", true)) {
                    self.open(a, false);
                }
            }
            Ev::None => {}
        }
    }
    fn step(&mut self, a: &mut App, forward: bool) {
        let focus = a.focus != Focus::Panel(T);
        let Some(t) = self.tabs.get_mut(self.active) else { return };
        let (excluded, usages) = (&t.excluded, &t.search.usages);
        if t.tree.step(forward, |n| matches!(n.data, Item::Usage(u) if !excluded.contains(&key(&usages[u])))) {
            self.open(a, focus);
        }
    }
    fn exclude(&mut self) {
        let Some(t) = self.tabs.get_mut(self.active) else { return };
        let Some(i) = t.tree.lead else { return };
        let keys: Vec<Key> = Self::under(t, i).into_iter().map(|u| key(&t.search.usages[u])).collect();
        if keys.iter().all(|k| t.excluded.contains(k)) {
            keys.iter().for_each(|k| {
                t.excluded.remove(k);
            });
            return;
        }
        t.excluded.extend(keys);
        // On to the next usage, as in IDEA.
        let (excluded, usages) = (&t.excluded, &t.search.usages);
        if t.tree.nodes.iter().any(|n| matches!(n.data, Item::Usage(u) if !excluded.contains(&key(&usages[u])))) {
            t.tree.step(true, |n| matches!(n.data, Item::Usage(u) if !excluded.contains(&key(&usages[u]))));
        }
    }

    fn close(&mut self, a: &mut App, i: usize) {
        if i < self.tabs.len() {
            self.tabs.remove(i);
            if self.active > i || self.active >= self.tabs.len() {
                self.active = self.active.saturating_sub(1);
            }
            self.side.preview.clear();
        }
        if self.tabs.is_empty() {
            a.hide_tool(T);
        }
    }

    fn buttons(&self) -> Vec<Btn> {
        let t = self.tab();
        let has = |k: Kind| t.is_some_and(|t| t.search.usages.iter().any(|u| u.kind == k));
        let any = t.is_some_and(|t| !t.tree.nodes.is_empty());
        let loading = t.is_some_and(|t| t.search.loading());
        let mut v = vec![
            if loading { btn(RERUN, icons::STOP, "Stop", "") } else { btn(RERUN, icons::REFRESH, "Rerun Find Usages", "Ctrl+F5").enabled(t.is_some_and(|t| t.search.can_rerun())) },
            btn(PREV, icons::ARROW_UP, "Previous Occurrence", "Ctrl+Alt+Up").enabled(any).rule(),
            btn(NEXT, icons::ARROW_DOWN, "Next Occurrence", "Ctrl+Alt+Down").enabled(any),
            btn(GROUP, icons::GROUP_BY, "Group By", "").rule(),
        ];
        if has(Kind::Read) || has(Kind::Write) {
            v.push(btn(F_READ, icons::READ_ACCESS, "Show Read Accesses", "").on(self.filter.read));
            v.push(btn(F_WRITE, icons::WRITE_ACCESS, "Show Write Accesses", "").on(self.filter.write));
        }
        if has(Kind::Import) {
            v.push(btn(F_IMPORT, icons::IMPORT_USAGES, "Show Import Statements", "").on(self.filter.import));
        }
        v.push(btn(EXPAND, icons::EXPAND_ALL, "Expand All", "Ctrl+Plus").enabled(any));
        v.push(btn(COLLAPSE, icons::COLLAPSE_ALL, "Collapse All", "Ctrl+Minus").enabled(any));
        v.push(btn(PREVIEW_ON, icons::PREVIEW_PANE, "Preview Source", "").on(self.side.on).rule());
        v.push(btn(EXPORT, icons::EXPORT, "Export to Text File…", "").enabled(any && !loading));
        v
    }

    fn group_items(&self) -> Vec<MenuItem> {
        let g = self.groups;
        [(BY_TYPE, "Usage Type", g.kind), (BY_DIR, "Directory", g.dir), (BY_FILE, "File", g.file)].into_iter().map(|(id, l, on)| MenuItem::new(l, Action::Panel(T, id)).checked(on)).collect()
    }

    /// The tree as text, without excluded usages.
    pub fn report(&self) -> String {
        let Some(t) = self.tab() else { return String::new() };
        let mut out = format!("{}\n", Self::title(&t.search));
        for (i, n) in t.tree.nodes.iter().enumerate() {
            if Self::struck(t, i) {
                continue;
            }
            let pad = "    ".repeat(n.depth);
            match n.data {
                Item::Usage(u) => out.push_str(&format!("{pad}{}  {}\n", t.search.usages[u].line + 1, t.search.usages[u].text)),
                Item::File(u) => {
                    let dir = split_rel(&t.search.usages[u].rel).0;
                    out.push_str(&format!("{pad}{}{}  ({})\n", n.label, if dir.is_empty() { String::new() } else { format!("  {dir}") }, plural(t.counts.get(&i).copied().unwrap_or(0), "usage")));
                }
                _ => out.push_str(&format!("{pad}{}  ({})\n", n.label, plural(t.counts.get(&i).copied().unwrap_or(0), "usage"))),
            }
        }
        out
    }
}

impl Panel for Usages {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn header(&mut self, a: &mut App, tool: Tool, r: R) -> bool {
        let tabs: Vec<_> = self.tabs.iter().map(|t| (Self::title(&t.search), if t.search.usages.is_empty() { String::new() } else { t.search.usages.len().to_string() }, t.pinned)).collect();
        tabs_header(a, tool, r, &tabs, self.active, true);
        true
    }
    fn options(&self, _: &App) -> Vec<MenuItem> {
        let m = |l: &str, id, on| MenuItem::new(l, Action::Panel(T, id)).checked(on);
        vec![
            MenuItem::sub("Group By", self.group_items()),
            m("Preview Source", PREVIEW_ON, self.side.on),
            m("Navigate with Single Click", SINGLE_CLICK, opt("usages.single_click", true)),
            m("Autoscroll to Source", AUTOSCROLL, opt("usages.autoscroll", false)),
            m("Open Results in New Tab", NEW_TAB, opt("usages.new_tab", false)),
        ]
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        rail_tip(&self.buttons(), id)
    }
    fn split_cursor(&self, id: u32) -> Option<bool> {
        self.side.cursor(id)
    }

    fn poll(&mut self, a: &mut App) {
        for i in 0..self.tabs.len() {
            if self.tabs[i].search.poll(a) && !self.tabs[i].search.loading() {
                self.rebuild(i);
            }
        }
    }

    fn paint(&mut self, a: &mut App, tool: Tool, body: R) {
        if self.tabs.is_empty() {
            a.ui_empty(body, "Use Find Usages (Alt+F7) on a symbol to see its usages here", &[]);
            return;
        }
        let b = self.buttons();
        let r = self.rail.paint(a, tool, body, &b);
        let focused = a.focus == Focus::Panel(tool);
        let Self { tabs, active, side, colors, filter, .. } = self;
        let t = &mut tabs[*active];
        let s = &t.search;
        let status = match (&s.error, s.loading()) {
            (Some(e), _) => e.clone(),
            (_, true) => format!("Searching for usages of '{}'…", s.symbol),
            _ => s.note.unwrap_or_default().to_owned(),
        };
        let r = combo_bar(a, tool, r, "Scope", SCOPE_NAMES[filter.scope as usize], SCOPE, &status, s.error.is_some());
        let (left, right) = side.split(r);
        if t.tree.nodes.is_empty() {
            if !s.loading() && s.error.is_none() {
                a.ui_empty(left, if s.usages.is_empty() { "No usages found" } else { "No usages match the filters" }, &[]);
            }
        } else {
            let total = s.usages.len();
            let (counts, usages, excluded) = (&t.counts, &t.search.usages, &t.excluded);
            // A branch is struck out when everything below it is.
            let mut struck = HashSet::new();
            if !excluded.is_empty() {
                struck = (0..t.tree.nodes.len()).filter(|&i| match t.tree.nodes[i].data {
                    Item::Usage(u) => excluded.contains(&key(&usages[u])),
                    _ => t.tree.nodes[t.tree.below(i)].iter().all(|n| !matches!(n.data, Item::Usage(u) if !excluded.contains(&key(&usages[u])))),
                }).collect();
            }
            t.tree.paint(a, tool, left, focused, &mut |a, n, i, r, marks| {
                let out = struck.contains(&i);
                let count = counts.get(&i).copied().unwrap_or(0);
                match n.data {
                    Item::Root => {
                        let c = if count == total { plural(total, "result") } else { format!("{count} / {}", plural(total, "result")) };
                        let w = label(a, &n.label, r, marks, a.theme.fg_strong);
                        a.gfx.text(&c, R::new(r.x + w + 8.0, r.y, (r.w - w - 8.0).max(0.0), r.h), Font::Ui13, a.theme.fg_muted, Align::Left);
                    }
                    Item::Type(_) => group_row(a, r, None, &n.label, marks, "", &plural(count, "usage"), out),
                    Item::Dir => group_row(a, r, Some(icons::FOLDER16), &n.label, marks, "", &plural(count, "usage"), out),
                    Item::File(u) => {
                        let u: &Usage = &usages[u];
                        let dir = if n.key.contains("\u{1}d") { "" } else { split_rel(&u.rel).0 };
                        group_row(a, r, Some(icons::for_file(&n.label)), &n.label, marks, dir, &plural(count, "usage"), out);
                    }
                    Item::Usage(u) => {
                        let u = &usages[u];
                        code_row(a, colors, &u.path, u.line, &u.text, &[u.mark()], r, out);
                    }
                }
            });
        }
        if let Some(pr) = right {
            let u = t.tree.lead.and_then(|i| Usages::under(t, i).first().map(|&u| &t.search.usages[u]));
            let all = &t.search.usages;
            side.paint(a, tool, pr, u.map(|u| (u.path.as_path(), u.line)), &|l| {
                let Some(u) = u else { return Vec::new() };
                all.iter().filter(|x| x.line == l && x.path == u.path).map(|x| (x.col, x.end)).collect()
            });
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
            GROUP => {
                let r = a.hit_rect(Hit::Panel(T, id));
                a.open_menu(self.group_items(), r.r() + 2.0, r.y);
            }
            SCOPE => {
                let r = a.hit_rect(Hit::Panel(T, id));
                let items = SCOPE_NAMES.iter().enumerate().map(|(i, l)| MenuItem::new(*l, Action::Panel(T, SCOPES + i as u32)).checked(self.filter.scope == i as u8)).collect();
                a.open_menu_below(items, r);
            }
            TAB..TAB_CLOSE => {
                self.active = (id - TAB) as usize;
                self.side.preview.clear();
            }
            TAB_CLOSE..ROWS if id < JUMP => self.close(a, (id - TAB_CLOSE) as usize),
            TREE_BAR | ROWS.. => {
                let Some(t) = self.tabs.get_mut(self.active) else { return };
                let e = t.tree.click(a, T, id, x, y, n, &mods());
                self.react(a, e);
            }
            TREE_AREA => {}
            _ => self.action(a, id),
        }
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        self.side.drag(a, x, y);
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
        let out = Self::struck(t, i);
        let m = |l: &str, id| MenuItem::new(l, Action::Panel(T, id));
        a.open_menu(vec![m("Jump to Source", JUMP).icon(icons::EDIT_SOURCE).key("F4"), MenuItem::sep(), m(if out { "Include" } else { "Exclude" }, EXCLUDE).key("Delete"), m("Copy", COPY).icon(icons::COPY).key("Ctrl+C")], x, y);
    }

    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            NEXT | PREV => self.step(a, id == NEXT),
            RERUN => {
                if let Some(t) = self.tabs.get_mut(self.active) {
                    if t.search.loading() { t.search.stop() } else { t.search.rerun(a); }
                }
            }
            F_READ | F_WRITE | F_IMPORT => {
                let f = &mut self.filter;
                let v = match id { F_READ => &mut f.read, F_WRITE => &mut f.write, _ => &mut f.import };
                *v = !*v;
                f.save();
                self.rebuild_all();
            }
            SCOPES..=42 => {
                self.filter.scope = (id - SCOPES) as u8;
                self.filter.save();
                self.rebuild_all();
            }
            BY_TYPE | BY_DIR | BY_FILE => {
                let g = &mut self.groups;
                let (v, k) = match id { BY_TYPE => (&mut g.kind, "usages.by_type"), BY_DIR => (&mut g.dir, "usages.by_dir"), _ => (&mut g.file, "usages.by_file") };
                *v = !*v;
                set_opt(k, *v);
                self.rebuild_all();
            }
            EXPAND | COLLAPSE => {
                if let Some(t) = self.tabs.get_mut(self.active) {
                    if id == EXPAND { t.tree.expand_all() } else { t.tree.collapse_all(1) }
                }
            }
            PREVIEW_ON => self.side.toggle(),
            SINGLE_CLICK => set_opt("usages.single_click", !opt("usages.single_click", true)),
            AUTOSCROLL => set_opt("usages.autoscroll", !opt("usages.autoscroll", false)),
            NEW_TAB => set_opt("usages.new_tab", !opt("usages.new_tab", false)),
            EXPORT => export(a, "usages.txt", self.report()),
            JUMP => self.open(a, true),
            EXCLUDE => self.exclude(),
            COPY => {
                if let Some(n) = self.tab().and_then(|t| t.tree.lead_node()) {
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
        let k = VIRTUAL_KEY(vk);
        let Some(t) = self.tabs.get_mut(self.active) else { return false };
        match k {
            VK_F5 if m.ctrl && !m.alt && !m.shift => self.action(a, RERUN),
            VK_C if m.ctrl && !m.alt && !m.shift => self.action(a, COPY),
            VK_DELETE | VK_BACK if t.tree.speed.is_empty() && !m.ctrl && !m.alt => self.exclude(),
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
    fn wheel(&mut self, a: &mut App, x: f32, y: f32, lines: f32) {
        if self.side.over(a, T, x, y) {
            self.side.preview.wheel(a, lines);
        } else if let Some(t) = self.tabs.get_mut(self.active) {
            t.tree.wheel(lines);
        }
    }
}
