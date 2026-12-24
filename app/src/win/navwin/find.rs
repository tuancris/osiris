//! The Find window (Alt+3): results of Find in Files kept in tabs, with exclusions and replace.

use super::super::app::{App, Focus, Hit};
use super::super::diff::{DiffRequest, DiffSet, DiffSide, current_text, open_diff_at};
use super::super::dialogs::ConfirmDialog;
use super::super::gfx::R;
use super::super::input::{Mods, mods};
use super::super::menu::{Action, MenuItem};
use super::super::panel::Panel;
use super::super::search::{LineColors, files};
use super::super::tools::Tool;
use super::super::{local_history, sys};
use super::tree::{Ev, Node, Tree, counts};
use super::*;
use crate::model::nav::search::{self, FileHit, Query, Replacement, Session};
use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

const T: Tool = Tool::Find;
const RERUN: u32 = 10;
const EXPAND: u32 = 11;
const COLLAPSE: u32 = 12;
const PREVIEW_ON: u32 = 13;
const EXPORT: u32 = 14;
const BY_DIR: u32 = 15;
const OPEN_DIALOG: u32 = 16;
const EXCLUDE_BTN: u32 = 17;
const R_PREVIEW: u32 = 20;
const R_SELECTED: u32 = 21;
const R_ALL: u32 = 22;
const R_STOP: u32 = 23;
const NEW_TAB: u32 = 24;

/// Opens the results of `q` in a tab; with `replace`, its replace buttons too.
pub fn show(a: &mut App, q: Query, replace: Option<Replacement>) {
    a.panel::<Find, _>(T, |p, a| p.add(a, q, replace));
    a.show_tool(T);
}

pub enum Item {
    Dir,
    File(usize),
    Line(usize, usize),
}

/// A replacement running over closed files.
struct Job {
    rx: mpsc::Receiver<(usize, usize, Vec<String>)>,
    stop: Arc<AtomicBool>,
    done: (usize, usize),
    failed: Vec<String>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub struct Tab {
    pub query: Query,
    replace: Option<Replacement>,
    session: Option<Session>,
    error: Option<String>,
    pub tree: Tree<Item>,
    excluded: HashSet<(PathBuf, usize)>,
    counts: HashMap<usize, usize>,
    pinned: bool,
}
impl Tab {
    fn files(&self) -> &[FileHit] {
        self.session.as_ref().map_or(&[], |s| &s.files)
    }
    fn searching(&self) -> bool {
        self.session.as_ref().is_some_and(|s| !s.done)
    }
    fn lines_under(&self, i: usize) -> Vec<(usize, usize)> {
        let of = |n: &Node<Item>| if let Item::Line(f, l) = n.data { Some((f, l)) } else { None };
        match of(&self.tree.nodes[i]) {
            Some(x) => vec![x],
            None => self.tree.nodes[self.tree.below(i)].iter().filter_map(of).collect(),
        }
    }
    fn out(&self, (f, l): (usize, usize)) -> bool {
        let f = &self.files()[f];
        self.excluded.contains(&(f.path.clone(), f.lines[l].line))
    }
    fn struck(&self, i: usize) -> bool {
        !self.excluded.is_empty() && self.lines_under(i).into_iter().all(|x| self.out(x))
    }
    /// Lines of the selected nodes that are not excluded, by file.
    fn picked(&self) -> BTreeMap<PathBuf, BTreeSet<usize>> {
        self.targets(self.tree.sel.iter().flat_map(|&i| self.lines_under(i)))
    }
    fn targets(&self, lines: impl Iterator<Item = (usize, usize)>) -> BTreeMap<PathBuf, BTreeSet<usize>> {
        let mut out: BTreeMap<PathBuf, BTreeSet<usize>> = BTreeMap::new();
        for x in lines.filter(|&x| !self.out(x)) {
            let f = &self.files()[x.0];
            out.entry(f.path.clone()).or_default().insert(f.lines[x.1].line);
        }
        out
    }
    fn all(&self) -> BTreeMap<PathBuf, BTreeSet<usize>> {
        self.targets(self.files().iter().enumerate().flat_map(|(i, f)| (0..f.lines.len()).map(move |l| (i, l))))
    }
}

pub fn build(files: &[FileHit], by_dir: bool) -> Vec<Node<Item>> {
    let mut order: Vec<usize> = (0..files.len()).collect();
    if by_dir {
        order.sort_by_key(|&i| (files[i].dir().to_owned(), files[i].name().to_owned()));
    }
    let mut out = Vec::new();
    let mut dir = None;
    for i in order {
        let f = &files[i];
        let d = usize::from(by_dir);
        if by_dir && dir != Some(f.dir()) {
            dir = Some(f.dir());
            out.push(Node::new(format!("d{}", f.dir()), 0, true, if f.dir().is_empty() { "." } else { f.dir() }, Item::Dir));
        }
        out.push(Node::new(format!("f{}", f.rel), d, true, f.name(), Item::File(i)));
        out.extend(f.lines.iter().enumerate().map(|(l, h)| Node::new(format!("{}:{}", f.rel, h.line), d + 1, false, h.text.trim(), Item::Line(i, l))));
    }
    out
}

pub struct Find {
    pub tabs: Vec<Tab>,
    active: usize,
    menu_tab: usize,
    by_dir: bool,
    rail: Rail,
    side: Side,
    colors: LineColors,
    job: Option<Job>,
}

impl Find {
    pub fn new() -> Self {
        Self { tabs: Vec::new(), active: 0, menu_tab: 0, by_dir: opt("find.by_dir", false), rail: Rail::default(), side: Side::new("find", true), colors: LineColors::default(), job: None }
    }
    fn add(&mut self, a: &mut App, query: Query, replace: Option<Replacement>) {
        let mut tree = { let mut t = Tree::default(); t.multi = true; t };
        tree.open_branches = false;
        let tab = Tab { query, replace, session: None, error: None, tree, excluded: HashSet::new(), counts: HashMap::new(), pinned: false };
        use_tool(T);
        if !opt("find.new_tab", false) && self.tabs.get(self.active).is_some_and(|t| !t.pinned) {
            self.tabs[self.active] = tab;
        } else {
            self.tabs.push(tab);
            self.active = self.tabs.len() - 1;
        }
        self.run(a);
    }
    fn run(&mut self, a: &mut App) {
        let Some(t) = self.tabs.get_mut(self.active) else { return };
        t.error = None;
        match Session::start(&a.project.clone().unwrap_or_default(), t.query.clone(), overlay(a), a.notify()) {
            Ok(s) => t.session = Some(s),
            Err(e) => {
                t.session = None;
                t.error = Some(e);
            }
        }
        self.rebuild(self.active);
        self.side.preview.reload(a);
    }
    fn rebuild(&mut self, i: usize) {
        let by_dir = self.by_dir;
        let Some(t) = self.tabs.get_mut(i) else { return };
        let nodes = build(t.files(), by_dir);
        t.tree.set(nodes);
        t.counts = counts(&t.tree.nodes, |n| match n.data {
            Item::Line(f, l) => t.session.as_ref().map_or(0, |s| s.files[f].lines[l].ranges.len()),
            _ => 0,
        });
    }
    fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    fn open(&mut self, a: &mut App, focus: bool) {
        let Some(t) = self.tab() else { return };
        let Some(&(f, l)) = t.tree.lead.map(|i| t.lines_under(i)).as_ref().and_then(|v| v.first()) else { return };
        let f = &t.files()[f];
        let h = &f.lines[l];
        let (p, line, col, len) = (f.path.clone(), h.line, h.col, h.match_len);
        go(a, T, &p, line, col, focus);
        // The match is selected, as when it opens from the dialog.
        if let Some(d) = a.doc_mut().filter(|d| d.doc.path.as_ref() == Some(&p)) {
            d.doc.anchor = d.doc.caret;
            d.doc.caret = (d.doc.anchor + len).min(d.doc.rope.len_chars());
        }
    }
    fn react(&mut self, a: &mut App, e: Ev) {
        match e {
            Ev::Open => self.open(a, true),
            Ev::Select(mouse) => {
                let leaf = self.tab().and_then(|t| t.tree.lead_node()).is_some_and(|n| matches!(n.data, Item::Line(..)));
                if leaf && (opt("find.autoscroll", false) || mouse && opt("find.single_click", false)) {
                    self.open(a, false);
                }
            }
            Ev::None => {}
        }
    }
    fn step(&mut self, a: &mut App, forward: bool) {
        let focus = a.focus != Focus::Panel(T);
        let Some(t) = self.tabs.get_mut(self.active) else { return };
        let keep: HashSet<String> = t.tree.nodes.iter().filter(|n| matches!(n.data, Item::Line(f, l) if !t.out((f, l)))).map(|n| n.key.clone()).collect();
        if t.tree.step(forward, |n| keep.contains(&n.key)) {
            self.open(a, focus);
        }
    }
    fn exclude(&mut self) {
        let Some(t) = self.tabs.get_mut(self.active) else { return };
        let keys: Vec<(PathBuf, usize)> = t.tree.sel.iter().flat_map(|&i| t.lines_under(i)).map(|(f, l)| (t.files()[f].path.clone(), t.files()[f].lines[l].line)).collect();
        if keys.is_empty() {
            return;
        }
        if keys.iter().all(|k| t.excluded.contains(k)) {
            keys.iter().for_each(|k| {
                t.excluded.remove(k);
            });
            return;
        }
        t.excluded.extend(keys);
        let keep: HashSet<String> = t.tree.nodes.iter().filter(|n| matches!(n.data, Item::Line(f, l) if !t.out((f, l)))).map(|n| n.key.clone()).collect();
        if !keep.is_empty() {
            t.tree.step(true, |n| keep.contains(&n.key));
        }
    }

    // -------------------------------------------------------------- replace

    /// Replaces the matches on the given lines: open files in their editors, the rest on a thread.
    fn replace(&mut self, a: &mut App, targets: BTreeMap<PathBuf, BTreeSet<usize>>) {
        let Some(t) = self.tab().filter(|_| self.job.is_none()) else { return };
        let Some(r) = t.replace.clone() else { return };
        let q = &t.query;
        let Ok(re) = q.compile() else { return };
        let (mut done, mut failed, mut closed) = ((0, 0), Vec::new(), Vec::new());
        for (p, lines) in targets {
            if a.docs.iter().any(|d| d.page.is_none() && d.doc.path.as_ref() == Some(&p)) {
                match files::replace_file(a, &p, &re, &r, Some(&lines)) {
                    Ok(0) => failed.push(format!("{}: the file has changed", p.display())),
                    Ok(n) => done = (done.0 + n, done.1 + 1),
                    Err(e) => failed.push(format!("{}: {e}", p.display())),
                }
            } else {
                closed.push((p, lines));
            }
        }
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (cancel, notify, history) = (stop.clone(), a.notify(), local_history::store());
        std::thread::spawn(move || {
            let mut out = (0, 0, Vec::new());
            for (p, lines) in closed {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                match files::rewrite(&history, &p, &re, &r, Some(&lines)) {
                    Ok(0) => out.2.push(format!("{}: the file has changed", p.display())),
                    Ok(n) => {
                        out.0 += n;
                        out.1 += 1;
                    }
                    Err(e) => out.2.push(format!("{}: {e}", p.display())),
                }
            }
            let _ = tx.send(out);
            notify();
        });
        self.job = Some(Job { rx, stop, done, failed });
    }
    fn replace_all(&mut self, a: &mut App) {
        let Some(t) = self.tab() else { return };
        let all = t.all();
        let n: usize = t.files().iter().flat_map(|f| f.lines.iter().map(move |l| (f, l))).filter(|(f, l)| all.get(&f.path).is_some_and(|s| s.contains(&l.line))).map(|(_, l)| l.ranges.len()).sum();
        if n == 0 {
            return;
        }
        let with = t.replace.as_ref().map(|r| r.with.clone()).unwrap_or_default();
        let text = format!("Replace {} across {} with '{with}'?", plural(n, "occurrence"), plural(all.len(), "file"));
        a.open_dialog(Box::new(ConfirmDialog::new("Replace All", &text, "Replace", move |a| {
            a.panel::<Find, _>(T, |p, a| p.replace(a, all));
        })));
    }
    fn preview_replace(&mut self, a: &mut App) {
        let Some(t) = self.tab() else { return };
        let (Some(r), Ok(re)) = (&t.replace, t.query.compile()) else { return };
        let Some((path, lines)) = t.picked().into_iter().next() else { return };
        let Some(old) = current_text(a, &path) else {
            a.flash("Cannot read this file");
            return;
        };
        let new = search::apply_edits(&old, &search::replace_edits(&path, &old, &re, r, Some(&lines)));
        let file = DiffRequest { path: path.clone(), left: DiffSide { title: "Original".into(), text: old }, right: DiffSide { title: "After Replace".into(), text: new }, ..Default::default() };
        open_diff_at(a, DiffSet { title: "Replace Preview".into(), files: vec![file], selected: 0 }, lines.first().copied());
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
        let any = t.is_some_and(|t| !t.tree.nodes.is_empty());
        let searching = t.is_some_and(|t| t.searching());
        vec![
            if searching { btn(RERUN, icons::STOP, "Stop", "") } else { btn(RERUN, icons::REFRESH, "Rerun", "Ctrl+F5") },
            btn(PREV, icons::ARROW_UP, "Previous Occurrence", "Ctrl+Alt+Up").enabled(any).rule(),
            btn(NEXT, icons::ARROW_DOWN, "Next Occurrence", "Ctrl+Alt+Down").enabled(any),
            btn(BY_DIR, icons::GROUP_BY, "Group by Directory", "").on(self.by_dir).rule(),
            btn(EXPAND, icons::EXPAND_ALL, "Expand All", "Ctrl+Plus").enabled(any),
            btn(COLLAPSE, icons::COLLAPSE_ALL, "Collapse All", "Ctrl+Minus").enabled(any),
            btn(EXCLUDE_BTN, icons::REMOVE, "Exclude / Include", "Delete").enabled(t.is_some_and(|t| !t.tree.sel.is_empty())),
            btn(PREVIEW_ON, icons::PREVIEW_PANE, "Preview Source", "").on(self.side.on).rule(),
            btn(EXPORT, icons::EXPORT, "Export to Text File…", "").enabled(any && !searching),
        ]
    }
    fn report(&self) -> String {
        let Some(t) = self.tab() else { return String::new() };
        let mut out = format!("'{}'  ({})\n", t.query.pattern, t.session.as_ref().map(|s| s.summary()).unwrap_or_default());
        for (i, n) in t.tree.nodes.iter().enumerate().filter(|(i, _)| !t.struck(*i)) {
            let pad = "    ".repeat(n.depth + 1);
            match n.data {
                Item::Line(f, l) => out.push_str(&format!("{pad}{}  {}\n", t.files()[f].lines[l].line + 1, n.label)),
                Item::File(f) => out.push_str(&format!("{pad}{}  ({})\n", t.files()[f].rel, plural(t.counts.get(&i).copied().unwrap_or(0), "match"))),
                Item::Dir => out.push_str(&format!("{pad}{}\n", n.label)),
            }
        }
        out
    }
}

/// The hit's line without its indent, and its matches in it.
fn trimmed(h: &search::LineHit) -> (&str, Vec<(usize, usize)>) {
    let text = h.text.trim_start();
    let cut = h.text.len() - text.len();
    (text, h.ranges.iter().map(|&(b, e)| (b.saturating_sub(cut), e.saturating_sub(cut))).collect())
}

impl Panel for Find {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn header(&mut self, a: &mut App, tool: Tool, r: R) -> bool {
        let tabs: Vec<_> = self.tabs.iter().map(|t| (format!("'{}'", t.query.pattern.lines().next().unwrap_or("")), t.session.as_ref().filter(|s| s.matches > 0).map(|s| s.matches.to_string()).unwrap_or_default(), t.pinned)).collect();
        tabs_header(a, tool, r, &tabs, self.active, true);
        true
    }
    fn options(&self, _: &App) -> Vec<MenuItem> {
        let m = |l: &str, id, on| MenuItem::new(l, Action::Panel(T, id)).checked(on);
        vec![
            m("Group by Directory", BY_DIR, self.by_dir),
            m("Preview Source", PREVIEW_ON, self.side.on),
            m("Navigate with Single Click", SINGLE_CLICK, opt("find.single_click", false)),
            m("Autoscroll to Source", AUTOSCROLL, opt("find.autoscroll", false)),
            m("Open Results in New Tab", NEW_TAB, opt("find.new_tab", false)),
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
            if self.tabs[i].session.as_mut().is_some_and(|s| s.poll()) {
                self.rebuild(i);
            }
        }
        if let Some(out) = self.job.as_ref().and_then(|j| j.rx.try_recv().ok())
            && let Some(mut j) = self.job.take()
        {
            let mut failed = std::mem::take(&mut j.failed);
            failed.extend(out.2);
            let text = format!("{} replaced in {}", plural(out.0 + j.done.0, "occurrence"), plural(out.1 + j.done.1, "file"));
            if failed.is_empty() {
                a.flash(text);
            } else {
                a.notice(text, failed.iter().take(20).cloned().collect::<Vec<_>>().join("\n"), 1, vec![]);
            }
            a.refresh_tree_keep();
            // Replaced lines leave the list; exclusions stay.
            self.run(a);
        }
    }

    fn paint(&mut self, a: &mut App, tool: Tool, body: R) {
        if self.tabs.is_empty() {
            a.ui_empty(body, "Use Find in Files (Ctrl+Shift+F) and choose “Open in Find Window”", &[("Find in Files…", Hit::Panel(tool, OPEN_DIALOG))]);
            return;
        }
        let b = self.buttons();
        let mut r = self.rail.paint(a, tool, body, &b);
        let focused = a.focus == Focus::Panel(tool);
        let busy = self.job.is_some();
        let Self { tabs, active, side, colors, .. } = self;
        let t = &mut tabs[*active];
        let status = match (&t.error, busy) {
            (Some(e), _) => e.clone(),
            (_, true) => "Replacing…".into(),
            _ => {
                let mut s = t.session.as_ref().map(|s| if s.done || s.matches > 0 { s.summary() } else { "Searching…".into() }).unwrap_or_default();
                if !t.excluded.is_empty() {
                    s.push_str(&format!(" · {} excluded", t.excluded.len()));
                }
                s
            }
        };
        a.gfx.text(&status, R::new(r.x + 10.0, r.y + 1.0, r.w - 20.0, 24.0), Font::Ui13, if t.error.is_some() { a.theme.danger } else { a.theme.fg_muted }, Align::Left);
        r.y += 25.0;
        r.h = (r.h - 25.0).max(0.0);
        if t.replace.is_some() {
            r.h = (r.h - 36.0).max(0.0);
            a.gfx.fill(R::new(r.x, r.b(), r.w, 1.0), a.theme.border);
            let (picked, any) = (!t.picked().is_empty() && !busy, !t.files().is_empty() && !busy && !t.searching());
            let mut x = r.x + 10.0;
            let mut buttons = vec![("Preview", R_PREVIEW, picked), ("Replace Selected", R_SELECTED, picked), ("Replace All", R_ALL, any)];
            if busy {
                buttons.insert(0, ("Stop", R_STOP, true));
            }
            for (l, id, on) in buttons {
                let w = a.button_w(l);
                a.ui_button(R::new(x, r.b() + 6.0, w, 24.0), l, false, on, Hit::Panel(tool, id));
                x += w + 8.0;
            }
        }
        let (left, right) = side.split(r);
        if t.tree.nodes.is_empty() {
            if t.error.is_none() && !t.searching() {
                a.ui_empty(left, "No matches", &[]);
            }
        } else {
            let struck: HashSet<usize> = if t.excluded.is_empty() { HashSet::new() } else { (0..t.tree.nodes.len()).filter(|&i| t.struck(i)).collect() };
            let files: &[FileHit] = t.session.as_ref().map_or(&[], |s| &s.files);
            let counts = &t.counts;
            t.tree.paint(a, tool, left, focused, &mut |a, n, i, r, marks| {
                let out = struck.contains(&i);
                let count = plural(counts.get(&i).copied().unwrap_or(0), "match");
                match n.data {
                    Item::Dir => group_row(a, r, Some(icons::FOLDER16), &n.label, marks, "", &count, out),
                    Item::File(f) => group_row(a, r, Some(icons::for_file(&n.label)), &n.label, marks, if n.depth == 0 { files[f].dir() } else { "" }, &count, out),
                    Item::Line(f, l) => {
                        let h = &files[f].lines[l];
                        let (text, m) = trimmed(h);
                        code_row(a, colors, &files[f].path, h.line, text, &m, r, out);
                    }
                }
            });
        }
        if let Some(pr) = right {
            let at = t.tree.lead.and_then(|i| t.lines_under(i).first().copied()).map(|(f, l)| (&t.files()[f], l));
            side.paint(a, tool, pr, at.map(|(f, l)| (f.path.as_path(), f.lines[l].line)), &|line| {
                // The exact columns come from the list: context filters may leave matches out.
                let Some((f, _)) = at else { return Vec::new() };
                f.lines.iter().filter(|h| h.line == line).flat_map(|h| {
                    let first = h.ranges.first().map_or(0, |r| h.text[..r.0].chars().count());
                    h.ranges.iter().map(move |r| {
                        let b = h.col + h.text[..r.0].chars().count() - first;
                        (b, b + h.text[r.0..r.1].chars().count())
                    })
                }).collect()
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
            TAB..TAB_CLOSE => {
                self.active = (id - TAB) as usize;
                self.side.preview.clear();
            }
            TAB_CLOSE..JUMP => self.close(a, (id - TAB_CLOSE) as usize),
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
        let busy = self.job.is_some();
        let Some(t) = self.tabs.get_mut(self.active) else { return };
        if t.tree.context(id).is_none() {
            return;
        }
        let out = t.tree.sel.iter().all(|&i| t.struck(i));
        let picked = !t.picked().is_empty() && !busy;
        let m = |l: &str, id| MenuItem::new(l, Action::Panel(T, id));
        let mut v = vec![m("Jump to Source", JUMP).icon(icons::EDIT_SOURCE).key("F4"), m("Copy", COPY).icon(icons::COPY).key("Ctrl+C"), MenuItem::sep(), m(if out { "Include" } else { "Exclude" }, EXCLUDE).key("Delete")];
        if t.replace.is_some() {
            v.push(m("Replace Selected", R_SELECTED).enabled(picked));
            v.push(m("Preview Replacement", R_PREVIEW).enabled(picked));
        }
        v.push(MenuItem::sep());
        v.push(m("Export to Text File…", EXPORT).icon(icons::EXPORT));
        a.open_menu(v, x, y);
    }
    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            NEXT | PREV => self.step(a, id == NEXT),
            OPEN_DIALOG => a.open_find_in_files(false),
            RERUN => {
                if self.tab().is_some_and(|t| t.searching()) {
                    let t = &mut self.tabs[self.active];
                    if let Some(s) = &mut t.session {
                        s.cancel();
                        s.done = true;
                    }
                } else {
                    self.run(a)
                }
            }
            EXPAND | COLLAPSE => {
                if let Some(t) = self.tabs.get_mut(self.active) {
                    if id == EXPAND { t.tree.expand_all() } else { t.tree.collapse_all(0) }
                }
            }
            BY_DIR => {
                self.by_dir = !self.by_dir;
                set_opt("find.by_dir", self.by_dir);
                for i in 0..self.tabs.len() {
                    self.rebuild(i);
                }
            }
            PREVIEW_ON => self.side.toggle(),
            SINGLE_CLICK => set_opt("find.single_click", !opt("find.single_click", false)),
            AUTOSCROLL => set_opt("find.autoscroll", !opt("find.autoscroll", false)),
            NEW_TAB => set_opt("find.new_tab", !opt("find.new_tab", false)),
            EXPORT => export(a, "find-results.txt", self.report()),
            JUMP => self.open(a, true),
            EXCLUDE | EXCLUDE_BTN => self.exclude(),
            COPY => {
                if let Some(t) = self.tab() {
                    let v: Vec<&str> = t.tree.sel.iter().map(|&i| t.tree.nodes[i].label.as_str()).collect();
                    sys::clipboard_set(a.hwnd, &v.join("\n"));
                }
            }
            R_SELECTED => {
                if let Some(p) = self.tab().map(|t| t.picked()).filter(|p| !p.is_empty()) {
                    self.replace(a, p);
                }
            }
            R_ALL => self.replace_all(a),
            R_PREVIEW => self.preview_replace(a),
            R_STOP => {
                if let Some(j) = &self.job {
                    j.stop.store(true, Ordering::Relaxed);
                }
            }
            CLOSE_TAB => self.close(a, self.menu_tab),
            CLOSE_ALL => {
                self.tabs.clear();
                self.active = 0;
                a.hide_tool(T);
            }
            CLOSE_OTHERS if self.menu_tab < self.tabs.len() => {
                let t = self.tabs.swap_remove(self.menu_tab);
                self.tabs = vec![t];
                self.active = 0;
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
