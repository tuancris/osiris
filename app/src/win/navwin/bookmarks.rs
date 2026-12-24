//! Bookmarks (Alt+2): bookmarked lines by file, with mnemonics, descriptions and a preview.
//! The lines live in `ide.bookmarks`, the mnemonics in `actions/gaps.rs`.

use super::super::actions::gaps;
use super::super::app::{App, Focus};
use super::super::dialogs::{ConfirmDialog, InputDialog};
use super::super::gfx::R;
use super::super::input::{Mods, mods};
use super::super::menu::{Action, MenuItem};
use super::super::panel::Panel;
use super::super::sys;
use super::super::tools::Tool;
use super::tree::{Ev, Node, Tree};
use super::*;
use std::any::Any;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::mpsc;

const T: Tool = Tool::Bookmarks;
const RENAME: u32 = 10;
const LOCATE: u32 = 11;
const EXPAND: u32 = 12;
const COLLAPSE: u32 = 13;
const PREVIEW_ON: u32 = 14;
const REMOVE_ALL: u32 = 15;
const REMOVE: u32 = 16;
const MNEMONIC: u32 = 17;

fn root_key(kind: &str, root: &Path) -> String {
    format!("bookmarks.{kind}{}", root.to_string_lossy().replace('%', "%25").replace('=', "%3D"))
}

/// Descriptions of bookmarked lines.
pub fn descriptions(a: &App) -> HashMap<(PathBuf, usize), String> {
    let Some(root) = &a.project else { return HashMap::new() };
    let v: Vec<(PathBuf, usize, String)> = crate::state::get(&root_key("desc.", root)).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    v.into_iter().map(|(p, l, d)| ((p, l), d)).collect()
}
fn save_descriptions(a: &App, map: &HashMap<(PathBuf, usize), String>) {
    let Some(root) = &a.project else { return };
    let mut v: Vec<(&PathBuf, usize, &String)> = map.iter().map(|((p, l), d)| (p, *l, d)).collect();
    v.sort();
    if let Ok(s) = serde_json::to_string(&v) {
        crate::state::set(&root_key("desc.", root), &s);
    }
}
pub fn describe(a: &mut App, path: &Path, line: usize, text: &str) {
    let mut map = descriptions(a);
    if text.trim().is_empty() {
        map.remove(&(path.to_path_buf(), line));
    } else {
        map.insert((path.to_path_buf(), line), text.trim().to_owned());
    }
    save_descriptions(a, &map);
    touch(a);
}

/// Gives a line the bookmark `ch` (taken from the line that had it) and a description.
pub fn assign(a: &mut App, path: &Path, line: usize, ch: Option<char>, text: &str) {
    let mut map = gaps::mnemonics(a);
    map.retain(|_, (q, l)| !(q == path && *l == line));
    if let Some(ch) = ch {
        map.insert(ch, (path.to_path_buf(), line));
    }
    gaps::save_mnemonics(a, &map);
    a.ide.bookmarks.entry(path.to_path_buf()).or_default().insert(line);
    gaps::persist_bookmarks(a);
    describe(a, path, line, text);
}

/// Removes bookmarks with their mnemonics and descriptions.
pub fn remove(a: &mut App, marks: &[(PathBuf, usize)]) {
    for (p, l) in marks {
        if let Some(s) = a.ide.bookmarks.get_mut(p) {
            s.remove(l);
        }
    }
    a.ide.bookmarks.retain(|_, s| !s.is_empty());
    let mut map = gaps::mnemonics(a);
    let before = map.len();
    map.retain(|_, (p, l)| !marks.iter().any(|m| m.0 == *p && m.1 == *l));
    if map.len() != before {
        gaps::save_mnemonics(a, &map);
    }
    let mut d = descriptions(a);
    let before = d.len();
    d.retain(|k, _| !marks.contains(k));
    if d.len() != before {
        save_descriptions(a, &d);
    }
    gaps::persist_bookmarks(a);
    touch(a);
}

/// F11: adds or removes the bookmark on the caret's line.
pub fn toggle_at_caret(a: &mut App) {
    load(a);
    let Some(d) = a.doc().filter(|d| d.page.is_none()) else { return };
    let Some(p) = d.doc.path.clone() else { return };
    let l = d.doc.line_col(d.doc.caret).0;
    if a.ide.bookmarks.get(&p).is_some_and(|s| s.contains(&l)) {
        remove(a, &[(p, l)]);
    } else {
        a.ide.bookmarks.entry(p).or_default().insert(l);
        gaps::persist_bookmarks(a);
    }
}

/// Text was edited: mnemonics and descriptions move with their lines (`None`: line deleted).
pub fn remap(a: &mut App, path: &Path, map: &[(usize, Option<usize>)]) {
    let to = |l: usize| map.iter().find(|m| m.0 == l).map_or(Some(l), |m| m.1);
    let m = gaps::mnemonics(a);
    if m.values().any(|(p, l)| p == path && to(*l) != Some(*l)) {
        let m = m.into_iter().filter_map(|(c, (p, l))| Some((c, if p == path { (p, to(l)?) } else { (p, l) }))).collect();
        gaps::save_mnemonics(a, &m);
    }
    let d = descriptions(a);
    if d.keys().any(|(p, l)| p == path && to(*l) != Some(*l)) {
        let d = d.into_iter().filter_map(|((p, l), t)| Some((if p == path { (p, to(l)?) } else { (p, l) }, t))).collect();
        save_descriptions(a, &d);
    }
}

/// Reads the project's bookmarks once.
pub fn load(a: &mut App) {
    a.panel::<Bookmarks, _>(T, |p, a| p.load(a));
}
/// Mnemonics or descriptions changed.
fn touch(a: &mut App) {
    // Inside the panel's own methods it is out of the map; it rebuilds itself there.
    if a.panels.contains_key(&T) {
        a.panel::<Bookmarks, _>(T, |p, _| p.stale = true);
    }
}

pub enum Item {
    File,
    Mark { line: usize, mnemonic: Option<char> },
}
pub struct Entry {
    pub path: PathBuf,
    pub item: Item,
    detail: String,
}

pub struct Bookmarks {
    pub tree: Tree<Entry>,
    loaded: bool,
    pub stale: bool,
    shown: HashMap<PathBuf, BTreeSet<usize>>,
    /// Lines of files that are not open.
    texts: HashMap<PathBuf, HashMap<usize, String>>,
    rx: Option<mpsc::Receiver<HashMap<PathBuf, HashMap<usize, String>>>>,
    side: Side,
}

/// Bookmarks as (path, line), files by path.
pub fn sorted(a: &App) -> Vec<(PathBuf, usize)> {
    let mut v: Vec<(PathBuf, usize)> = a.ide.bookmarks.iter().flat_map(|(p, s)| s.iter().map(move |l| (p.clone(), *l))).collect();
    v.sort();
    v
}

/// The text of bookmarked lines, read on another thread.
pub fn read_lines(a: &App, want: HashMap<PathBuf, BTreeSet<usize>>) -> mpsc::Receiver<HashMap<PathBuf, HashMap<usize, String>>> {
    let (tx, rx) = mpsc::channel();
    let notify = a.notify();
    std::thread::spawn(move || {
        let out = want.into_iter().map(|(p, lines)| {
            let text = if p.is_file() { crate::model::nav::search::read_text(&p).unwrap_or_default() } else { String::new() };
            let found = text.lines().enumerate().filter(|(i, _)| lines.contains(i)).map(|(i, l)| (i, l.trim().to_owned())).collect();
            (p, found)
        }).collect();
        let _ = tx.send(out);
        notify();
    });
    rx
}
/// The text of a line of an open file.
pub fn open_line(a: &App, p: &Path, line: usize) -> Option<String> {
    let d = a.docs.iter().find(|d| d.page.is_none() && d.doc.path.as_deref() == Some(p))?;
    Some(if line < d.doc.line_count() { d.doc.line_text(line).trim().to_owned() } else { String::new() })
}

impl Bookmarks {
    pub fn new() -> Self {
        Self { tree: { let mut t = Tree::default(); t.multi = true; t }, loaded: false, stale: true, shown: HashMap::new(), texts: HashMap::new(), rx: None, side: Side::new("bookmarks", false) }
    }
    fn load(&mut self, a: &mut App) {
        if self.loaded {
            return;
        }
        let Some(root) = &a.project else { return };
        let saved: HashMap<PathBuf, BTreeSet<usize>> = crate::state::get(&root_key("", root)).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        for (p, l) in saved {
            a.ide.bookmarks.entry(p).or_default().extend(l);
        }
        self.loaded = true;
    }
    fn rebuild(&mut self, a: &App) {
        self.stale = false;
        self.shown = a.ide.bookmarks.clone();
        let (names, about) = (gaps::mnemonics(a), descriptions(a));
        let mut missing: HashMap<PathBuf, BTreeSet<usize>> = HashMap::new();
        let mut nodes: Vec<Node<Entry>> = Vec::new();
        let mut last = None;
        for (p, line) in sorted(a) {
            let r = rel(a, &p);
            let (dir, name) = split_rel(&r);
            // The first line stands for a folder or a file bookmarked in the Project view.
            let folder = line == 0 && p.is_dir();
            if last.as_ref() != Some(&p) {
                last = Some(p.clone());
                nodes.push(Node::new(format!("f{r}"), 0, !folder, name, Entry { path: p.clone(), item: Item::File, detail: dir.into() }));
            }
            if folder {
                continue;
            }
            let text = about.get(&(p.clone(), line)).cloned().or_else(|| open_line(a, &p, line)).or_else(|| self.texts.get(&p)?.get(&line).cloned());
            if text.is_none() && !self.texts.contains_key(&p) {
                missing.entry(p.clone()).or_default().insert(line);
            }
            let text = text.unwrap_or_default();
            let mnemonic = names.iter().find(|(_, (q, l))| *q == p && *l == line).map(|(c, _)| *c);
            nodes.push(Node::new(format!("{r}:{line}"), 1, false, if text.is_empty() { "(empty line)".into() } else { text }, Entry { path: p.clone(), item: Item::Mark { line, mnemonic }, detail: String::new() }));
        }
        self.tree.set(nodes);
        if !missing.is_empty() && self.rx.is_none() {
            self.rx = Some(read_lines(a, missing));
        }
    }
    fn target(&self) -> Option<(PathBuf, Option<usize>)> {
        let n = self.tree.lead_node()?;
        Some((n.data.path.clone(), if let Item::Mark { line, .. } = n.data.item { Some(line) } else { None }))
    }
    fn open(&mut self, a: &mut App, focus: bool) {
        let Some((p, line)) = self.target() else { return };
        if p.is_dir() {
            if focus {
                locate(a, &p);
            }
        } else if let Some(l) = line {
            go(a, T, &p, l, 0, focus);
        } else if focus {
            a.open_file(&p);
            a.focus = Focus::Editor;
        }
    }
    fn react(&mut self, a: &mut App, e: Ev) {
        match e {
            Ev::Open => self.open(a, true),
            Ev::Select(mouse) if opt("bookmarks.autoscroll", false) || mouse && opt("bookmarks.single_click", false) => self.open(a, false),
            _ => {}
        }
    }
    fn picked(&self) -> Vec<(PathBuf, usize)> {
        let mut out = Vec::new();
        for &i in &self.tree.sel {
            let n = &self.tree.nodes[i];
            match n.data.item {
                Item::Mark { line, .. } => out.push((n.data.path.clone(), line)),
                Item::File => out.extend(self.shown.get(&n.data.path).into_iter().flatten().map(|l| (n.data.path.clone(), *l))),
            }
        }
        out.sort();
        out.dedup();
        out
    }
}

/// Selects a file or folder in the Project window.
pub fn locate(a: &mut App, p: &Path) {
    if let Some(t) = a.tree.as_mut() {
        t.reveal(p);
    }
    a.refresh_rows();
    if let Some(i) = a.rows.iter().position(|r| r.path == p) {
        a.select_tree_row(i, false);
        a.show_tool(Tool::Project);
        a.scroll_tree_to_sel();
    }
}

/// Edit Description… (F2).
pub fn describe_dialog(a: &App, p: PathBuf, line: usize) -> InputDialog {
    let now = descriptions(a).remove(&(p.clone(), line)).unwrap_or_default();
    InputDialog::new("Edit Bookmark Description", "Description:", &now, move |a, v| describe(a, &p, line, &v)).optional()
}

impl Panel for Bookmarks {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn actions(&self, _: &App) -> Vec<(u32, Icon, &'static str)> {
        let mut v = Vec::new();
        if matches!(self.target(), Some((_, Some(_)))) {
            v.push((RENAME, icons::EDIT, "Edit Description… (F2)"));
        }
        if self.tree.lead.is_some() {
            v.push((LOCATE, icons::LOCATE, "Select in Project View"));
        }
        if !self.tree.nodes.is_empty() {
            v.extend([(EXPAND, icons::EXPAND_ALL, "Expand All"), (COLLAPSE, icons::COLLAPSE_ALL, "Collapse All"), (REMOVE_ALL, icons::DELETE, "Remove All Bookmarks")]);
        }
        v
    }
    fn options(&self, _: &App) -> Vec<MenuItem> {
        let m = |l: &str, id, on| MenuItem::new(l, Action::Panel(T, id)).checked(on);
        vec![MenuItem::sep(), m("Editor Preview", PREVIEW_ON, self.side.on), m("Navigate with Single Click", SINGLE_CLICK, opt("bookmarks.single_click", false)), m("Autoscroll to Source", AUTOSCROLL, opt("bookmarks.autoscroll", false))]
    }
    fn split_cursor(&self, id: u32) -> Option<bool> {
        self.side.cursor(id)
    }
    fn opened(&mut self, a: &mut App) {
        self.load(a);
        // Files may have changed since the lines were read.
        self.texts.clear();
        self.rebuild(a);
    }
    fn poll(&mut self, a: &mut App) {
        self.load(a);
        if let Some(t) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.rx = None;
            self.texts.extend(t);
            self.rebuild(a);
        }
    }
    fn paint(&mut self, a: &mut App, tool: Tool, r: R) {
        if self.stale || self.shown != a.ide.bookmarks {
            self.rebuild(a);
        }
        if self.tree.nodes.is_empty() {
            a.ui_empty(r, "No bookmarks yet. Toggle a line bookmark with F11", &[]);
            return;
        }
        let (left, right) = self.side.split(r);
        let focused = a.focus == Focus::Panel(tool);
        self.tree.paint(a, tool, left, focused, &mut |a, n, _, r, marks| match &n.data.item {
            Item::File => group_row(a, r, Some(if n.branch { icons::for_file(&n.label) } else { icons::FOLDER16 }), &n.label, marks, &n.data.detail, "", false),
            Item::Mark { line, mnemonic } => {
                let t = a.theme;
                badge(a, r.x, r.y + 4.0, *mnemonic);
                let num = format!("{}:", line + 1);
                a.gfx.text(&num, R::new(r.x + 21.0, r.y, 60.0, r.h), Font::Ui13, t.fg_muted, Align::Left);
                let x = r.x + 27.0 + a.gfx.measure(&num, Font::Ui13);
                label(a, &n.label, R::new(x, r.y, (r.r() - x).max(0.0), r.h), marks, t.fg_strong);
            }
        });
        if let Some(pr) = right {
            let at = self.target().filter(|t| t.0.is_file());
            self.side.paint(a, tool, pr, at.as_ref().map(|(p, l)| (p.as_path(), l.unwrap_or(0))), &|_| Vec::new());
        }
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        if self.side.click(a, id, y) {
            if id == PREVIEW && n == 2 {
                self.open(a, true);
            }
            return;
        }
        let e = self.tree.click(a, T, id, x, y, n, &mods());
        self.react(a, e);
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        self.side.drag(a, x, y);
        self.tree.drag(y);
    }
    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        if self.tree.context(id).is_none() {
            return;
        }
        let one = self.tree.sel.len() == 1 && matches!(self.target(), Some((_, Some(_))));
        let n = self.picked().len();
        let m = |l: &str, id| MenuItem::new(l, Action::Panel(T, id));
        let mut v = vec![m("Jump to Source", JUMP).icon(icons::EDIT_SOURCE).key("F4")];
        if one {
            v.push(m("Edit Description…", RENAME).key("F2"));
            v.push(m("Assign Mnemonic…", MNEMONIC).key("Ctrl+F11"));
        }
        v.push(m("Select in Project View", LOCATE).icon(icons::LOCATE));
        v.push(m("Copy", COPY).icon(icons::COPY).key("Ctrl+C"));
        v.push(MenuItem::sep());
        v.push(m(&if n > 1 { format!("Delete {n} Bookmarks") } else { "Delete Bookmark".into() }, REMOVE).key("Delete"));
        a.open_menu(v, x, y);
    }
    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            NEXT | PREV => {
                if self.tree.step(id == NEXT, |n| !n.branch) {
                    self.open(a, true);
                }
            }
            JUMP => self.open(a, true),
            RENAME => {
                if let Some((p, Some(l))) = self.target() {
                    let d = describe_dialog(a, p, l);
                    a.open_dialog(Box::new(d));
                }
            }
            MNEMONIC => {
                if let Some((p, Some(l))) = self.target() {
                    super::bookmark_popups::choose_for(a, p, l, None);
                }
            }
            LOCATE => {
                if let Some((p, _)) = self.target() {
                    locate(a, &p);
                }
            }
            EXPAND => self.tree.expand_all(),
            COLLAPSE => self.tree.collapse_all(0),
            PREVIEW_ON => self.side.toggle(),
            SINGLE_CLICK => set_opt("bookmarks.single_click", !opt("bookmarks.single_click", false)),
            AUTOSCROLL => set_opt("bookmarks.autoscroll", !opt("bookmarks.autoscroll", false)),
            COPY => {
                let v: Vec<&str> = self.tree.sel.iter().map(|&i| self.tree.nodes[i].label.as_str()).collect();
                sys::clipboard_set(a.hwnd, &v.join("\n"));
            }
            REMOVE => {
                let v = self.picked();
                if !v.is_empty() {
                    // The row after the removed ones is next.
                    let next = self.tree.sel.last().map(|&i| self.tree.below(i).end).and_then(|i| self.tree.nodes.get(i)).map(|n| n.key.clone());
                    remove(a, &v);
                    self.rebuild(a);
                    if let Some(k) = next {
                        self.tree.select_key(&k);
                    }
                }
            }
            REMOVE_ALL => a.open_dialog(Box::new(ConfirmDialog::new("Remove All Bookmarks", "All bookmarks will be removed. This cannot be undone.", "Remove", |a| {
                let all = sorted(a);
                remove(a, &all);
            }))),
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_C if m.ctrl && !m.alt && !m.shift => self.action(a, COPY),
            VK_F2 if !m.ctrl && !m.alt => self.action(a, RENAME),
            VK_F11 if m.ctrl => self.action(a, MNEMONIC),
            VK_DELETE | VK_BACK if self.tree.speed.is_empty() && !m.ctrl && !m.alt => self.action(a, REMOVE),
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

/// The bookmark icon, or its mnemonic in a small box.
pub fn badge(a: &App, x: f32, y: f32, ch: Option<char>) {
    match ch {
        Some(c) => {
            let r = R::new(x, y, 16.0, 16.0);
            a.gfx.fill_round(r, 3.0, if a.theme.dark { 0x5e4d33ff } else { 0xfaeccfff });
            a.gfx.stroke_round(r, 3.0, a.theme.warning, 1.0);
            a.gfx.text(&c.to_string(), r, Font::Ui12, a.theme.fg_strong, Align::Center);
        }
        None => a.gfx.icon(icons::BOOKMARK, a.theme.dark, x, y, 16.0),
    }
}
