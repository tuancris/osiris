//! The Git tool window: Log (branches, filters, commit graph, details), Console and Worktrees.

use super::cmds::{self, Cmd};
use super::git::{Res, git};
use super::repo::{self, Ref, RefKind};
use super::{ic, ops, pal};
use crate::icons::{self, Icon};
use crate::win::{
    app::{App, Focus, Hit},
    diff::*,
    gfx::{Align, Font, R},
    input::Mods,
    menu::{Action, MenuItem},
    panel::Panel,
    search::{Inline, inline_button, search_field},
    tools::Tool,
    ui::TextField,
};
use std::{
    any::Any,
    collections::HashSet,
    path::{Path, PathBuf},
    sync::mpsc,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone)]
struct File {
    path: String,
    status: String,
}

fn diff(p: &Path, c: &File, rev: &str) -> Res<DiffRequest> {
    let path = &c.path;
    let old = format!("{rev}^");
    let left = if c.status.starts_with('A') { String::new() } else { git(p, &["show", &format!("{old}:{path}")])? };
    let right = if c.status.starts_with('D') { String::new() } else { git(p, &["show", &format!("{rev}:{path}")])? };
    if left.contains('\0') || right.contains('\0') {
        return Err("Binary file".into());
    }
    Ok(DiffRequest {
        revs: [Rev::at(&old, &p.join(path)), Rev::at(rev, &p.join(path))],
        path: p.join(path),
        left: DiffSide { title: old, text: left },
        right: DiffSide { title: rev.chars().take(8).collect(), text: right },
        right_editable: false,
    })
}

#[derive(Clone, Default, Debug)]
struct Commit {
    hash: String,
    parents: String,
    subject: String,
    /// Branches and tags on the commit.
    refs: Vec<Ref>,
    author: String,
    time: i64,
}

const FORMAT: &str = "--format=%H%x1f%P%x1f%s%x1f%D%x1f%an%x1f%at";

fn commit(line: &str) -> Option<Commit> {
    let f: Vec<&str> = line.split('\u{1f}').collect();
    let [hash, parents, subject, refs, author, time] = f[..] else { return None };
    let refs = refs
        .split(", ")
        .filter_map(|r| {
            let r = r.strip_prefix("HEAD -> ").unwrap_or(r);
            if let Some(t) = r.strip_prefix("tag: refs/tags/") {
                return Some(Ref::tag(t));
            }
            r.strip_prefix("refs/heads/").map(Ref::local).or_else(|| r.strip_prefix("refs/remotes/").filter(|r| !r.ends_with("/HEAD")).map(Ref::remote))
        })
        .collect();
    Some(Commit { hash: hash.into(), parents: parents.into(), subject: subject.into(), refs, author: author.into(), time: time.trim().parse().unwrap_or(0) })
}

/// What the Log shows. An empty `branch` means all branches.
#[derive(Clone, Default, PartialEq, Debug)]
struct Filter {
    text: String,
    regex: bool,
    case: bool,
    branch: String,
    user: String,
    /// `--since` value and its label.
    since: Option<(&'static str, &'static str)>,
    path: String,
    /// `path` is a file: its history goes on before renames.
    follow: bool,
}

impl Filter {
    /// Rows no longer connect to their parents, so the graph shows only the commits.
    fn sparse(&self) -> bool {
        !self.text.is_empty() || !self.user.is_empty() || self.since.is_some() || !self.path.is_empty()
    }
    fn args(&self, limit: usize) -> Vec<String> {
        let mut v: Vec<String> = vec!["log".into(), format!("-{limit}"), "--decorate=full".into(), FORMAT.into()];
        if !self.text.is_empty() {
            v.push(format!("--grep={}", self.text));
        }
        if !self.user.is_empty() {
            v.push(format!("--author={}", self.user));
        }
        if self.sparse() {
            if !self.case {
                v.push("--regexp-ignore-case".into());
            }
            v.push(if self.regex { "--extended-regexp" } else { "--fixed-strings" }.into());
        }
        if let Some((s, _)) = self.since {
            v.push(format!("--since={s}"));
        }
        if self.follow {
            // Git follows renames from one commit only.
            v.extend(["--follow".into(), if self.branch.is_empty() { "HEAD".into() } else { self.branch.clone() }]);
        } else if self.branch.is_empty() {
            v.extend(["--branches", "--remotes", "--tags", "HEAD"].map(String::from));
        } else {
            v.push(self.branch.clone());
        }
        v.push("--".into());
        if !self.path.is_empty() {
            v.push(self.path.clone());
        }
        v
    }
}

fn load(root: &Path, f: &Filter, limit: usize) -> Res<Vec<Commit>> {
    // Typing a hash finds that commit, like IDEA's "Text or hash".
    if (4..=40).contains(&f.text.len()) && f.text.bytes().all(|b| b.is_ascii_hexdigit()) {
        let rev = format!("{}^{{commit}}", f.text);
        if let Ok(s) = git(root, &["log", "-1", "--decorate=full", FORMAT, &rev, "--"]) {
            let v: Vec<Commit> = s.lines().filter_map(commit).collect();
            if !v.is_empty() {
                return Ok(v);
            }
        }
    }
    if git(root, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_err() {
        return Ok(Vec::new());
    }
    let args = f.args(limit);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    Ok(children_first(git(root, &args)?.lines().filter_map(commit).collect()))
}

/// Git may list commits made in the same second (a rebase, a script) parent first. This keeps
/// its order otherwise, without the full history walk of `--topo-order`.
fn children_first(v: Vec<Commit>) -> Vec<Commit> {
    use std::{cmp::Reverse, collections::{BinaryHeap, HashMap}};
    let at: HashMap<&str, usize> = v.iter().enumerate().map(|(i, c)| (c.hash.as_str(), i)).collect();
    let parents: Vec<Vec<usize>> = v.iter().map(|c| c.parents.split(' ').filter_map(|p| at.get(p).copied()).collect()).collect();
    let mut children = vec![0; v.len()];
    for &p in parents.iter().flatten() {
        children[p] += 1;
    }
    let mut ready: BinaryHeap<Reverse<usize>> = (0..v.len()).filter(|&i| children[i] == 0).map(Reverse).collect();
    let mut rows: Vec<Option<Commit>> = v.into_iter().map(Some).collect();
    let mut out = Vec::with_capacity(rows.len());
    while let Some(Reverse(i)) = ready.pop() {
        out.extend(rows[i].take());
        for &p in &parents[i] {
            children[p] -= 1;
            if children[p] == 0 {
                ready.push(Reverse(p));
            }
        }
    }
    out
}

enum Detail {
    Files(String, Vec<File>, String),
    Diff(DiffRequest),
}

/// A row of the branches pane.
#[derive(Clone, PartialEq, Debug)]
enum Node {
    Head(String),
    Group { key: String, label: String, depth: usize, open: bool },
    Branch { r: Ref, label: String, depth: usize, current: bool, ahead: u32, behind: u32 },
}

/// Local and remote branches as a tree, `/` making folders when `group` is on.
fn nodes(info: &repo::Repo, q: &str, closed: &HashSet<String>, group: bool) -> Vec<Node> {
    let q = q.trim().to_lowercase();
    let mut out = Vec::new();
    if q.is_empty() {
        out.push(Node::Head(info.head_label()));
    }
    for (kind, title, list) in [(RefKind::Local, "Local", &info.local), (RefKind::Remote, "Remote", &info.remote)] {
        let mut names: Vec<&repo::Branch> = list.iter().filter(|b| b.name.to_lowercase().contains(&q)).collect();
        if names.is_empty() {
            continue;
        }
        // Folders first, then by name; the current branch leads its folder.
        let cur = |b: &repo::Branch| kind == RefKind::Local && info.branch.as_deref() == Some(b.name.as_str());
        names.sort_by_cached_key(|b| {
            let mut key: Vec<(bool, String)> = Vec::new();
            let parts: Vec<&str> = if group { b.name.split('/').collect() } else { vec![b.name.as_str()] };
            for (i, p) in parts.iter().enumerate() {
                key.push((i + 1 == parts.len(), p.to_lowercase()));
            }
            (!(cur(b) && parts.len() == 1), key)
        });
        let open = !q.is_empty() || !closed.contains(title);
        out.push(Node::Group { key: title.into(), label: title.into(), depth: 0, open });
        if !open {
            continue;
        }
        let mut path: Vec<&str> = Vec::new();
        let mut hidden: Option<usize> = None;
        for b in names {
            let parts: Vec<&str> = if group { b.name.split('/').collect() } else { vec![b.name.as_str()] };
            let dirs = &parts[..parts.len() - 1];
            let same = path.iter().zip(dirs).take_while(|(a, b)| a == b).count();
            path.truncate(same);
            if hidden.is_some_and(|h| h > same) {
                hidden = None;
            }
            for d in &dirs[same..] {
                path.push(d);
                if hidden.is_some() {
                    continue;
                }
                let key = format!("{title}/{}", path.join("/"));
                let open = !q.is_empty() || !closed.contains(&key);
                out.push(Node::Group { key, label: d.to_string(), depth: path.len(), open });
                if !open {
                    hidden = Some(path.len());
                }
            }
            if hidden.is_none() {
                out.push(Node::Branch { r: Ref { kind, name: b.name.clone() }, label: parts[parts.len() - 1].into(), depth: path.len() + 1, current: cur(b), ahead: b.ahead, behind: b.behind });
            }
        }
    }
    out
}

/// A row of the changed files.
enum FileRow {
    Total(usize),
    Dir(String, usize),
    File(usize),
}

fn file_rows(files: &[File]) -> Vec<FileRow> {
    let dir = |f: &File| f.path.rsplit_once('/').map(|p| p.0.to_owned()).unwrap_or_default();
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by_key(|&i| (dir(&files[i]).is_empty(), dir(&files[i]), files[i].path.clone()));
    let mut out = vec![FileRow::Total(files.len())];
    let mut last = String::new();
    for i in order {
        let d = dir(&files[i]);
        if d != last {
            if !d.is_empty() {
                out.push(FileRow::Dir(d.clone(), files.iter().filter(|f| dir(f) == d).count()));
            }
            last = d;
        }
        out.push(FileRow::File(i));
    }
    out
}

const PAGE: usize = 300;
const ROW: f32 = 24.0;
const BAR: f32 = 34.0;

const COPY_HASH: u32 = 10;
const NEW_BRANCH: u32 = 11;
const NEW_TAG: u32 = 12;
const RESET_HARD: u32 = 13;
const EDIT_MESSAGE: u32 = 14;
const REBASE_FROM: u32 = 15;
const TABS: u32 = 20;
// Left toolbar.
const PANE: u32 = 30;
const ADD_BRANCH: u32 = 31;
const DELETE_BRANCH: u32 = 32;
const FETCH: u32 = 33;
const GROUP: u32 = 34;
const EXPAND: u32 = 35;
const COLLAPSE: u32 = 36;
// Filter bar.
const BRANCH_FIELD: u32 = 40;
const TEXT_FIELD: u32 = 41;
const TEXT_REGEX: u32 = 42;
const TEXT_CASE: u32 = 43;
const TEXT_CLEAR: u32 = 44;
const BRANCH_CLEAR_TEXT: u32 = 45;
const CHIPS: u32 = 50; // Branch, User, Date, Paths
const CHIP_CLEAR: u32 = 55;
const REFRESH: u32 = 60;
const CHERRY: u32 = 61;
const DETAILS: u32 = 62;
const COPY_LINK: u32 = 63;
// Menu choices.
const M_DATE: u32 = 70;
const M_USER_PICK: u32 = 75;
const M_USER_ME: u32 = 76;
const M_PATH_PICK: u32 = 77;
const M_PATH_FILE: u32 = 78;
const M_USERS: u32 = 200;
const M_BRANCHES: u32 = 300;
const M_CMDS: u32 = 500;
const COMMITS: u32 = 1000;
const FILES: u32 = 10_000_000;
const NODES: u32 = 20_000_000;

const DATES: [(&str, &str); 4] = [("24 hours ago", "Last 24 hours"), ("7 days ago", "Last 7 days"), ("30 days ago", "Last 30 days"), ("1 year ago", "Last year")];

#[derive(Default, PartialEq, Clone, Copy)]
enum Field {
    #[default]
    None,
    Branch,
    Text,
}

#[derive(Default)]
pub struct LogView {
    /// A commit to select, with the file to select in it, once the log is read.
    want: Option<(String, Option<String>)>,
    /// The file to select in the commit being read.
    want_file: Option<String>,
    tab: u32,
    root: Option<PathBuf>,
    worktrees: Vec<String>,
    offset: usize,
    commits: Vec<Commit>,
    graph: Vec<Lane>,
    filter: Filter,
    limit: usize,
    more: bool,
    selected: Option<usize>,
    /// Commit whose files and message are shown.
    rev: Option<String>,
    files: Vec<File>,
    message: String,
    message_h: f32,
    message_scroll: f32,
    file_sel: Option<usize>,
    scroll: usize,
    visible: usize,
    filescroll: usize,
    nodes: Vec<Node>,
    node_scroll: usize,
    node_sel: Option<Ref>,
    closed: HashSet<String>,
    flat: bool,
    hide_pane: bool,
    hide_details: bool,
    branch_field: TextField,
    text_field: TextField,
    field: Field,
    field_r: [R; 2],
    /// x of the pane edges and y of the message, for the wheel.
    edges: (f32, f32, f32),
    log_rx: Option<mpsc::Receiver<Res<Vec<Commit>>>>,
    tree_rx: Option<mpsc::Receiver<Res<Vec<String>>>>,
    detail_rx: Option<mpsc::Receiver<Res<Detail>>>,
    menu_rev: Option<(String, String)>,
    menu_users: Vec<String>,
    menu_branches: Vec<String>,
    menu_cmds: Vec<Cmd>,
}

/// IDEA's commit context menu in the Log: everything runs `git` in the terminal stream.
fn commit_menu(hash: &str) -> Vec<MenuItem> {
    let item = |label: &str, action: Action| MenuItem::new(label, action);
    let g = |args: &[&str]| Action::Git(args.iter().map(|s| s.to_string()).collect());
    let p = |id| Action::Panel(Tool::Git, id);
    vec![
        item("Copy Revision Number", p(COPY_HASH)).icon(icons::COPY),
        item("Edit Commit Message...", p(EDIT_MESSAGE)),
        item("Interactively Rebase from Here...", p(REBASE_FROM)),
        MenuItem::sep(),
        item("Checkout Revision", g(&["checkout", hash])),
        item("New Branch…", p(NEW_BRANCH)).icon(icons::BRANCH),
        item("New Tag…", p(NEW_TAG)),
        MenuItem::sep(),
        item("Cherry-Pick", g(&["cherry-pick", hash])).icon(icons::CHERRY_PICK),
        item("Revert Commit", g(&["revert", "--no-edit", hash])),
        MenuItem::sub(
            "Reset Current Branch to Here",
            vec![
                item("Soft (keep changes staged)", g(&["reset", "--soft", hash])),
                item("Mixed (keep changes in working tree)", g(&["reset", "--mixed", hash])),
                item("Keep (keep local changes)", g(&["reset", "--keep", hash])),
                item("Hard (discard all changes)…", p(RESET_HARD)),
            ],
        ),
    ]
}

struct Lane {
    node: usize,
    enter: bool,
    through: Vec<usize>,
    parents: Vec<usize>,
}

/// Columns of the commit graph for `(hash, parents)` rows, newest first.
fn lanes<'a>(rows: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<Lane> {
    let mut slots: Vec<&str> = Vec::new();
    let mut graph = Vec::new();
    for (hash, parents_of) in rows {
        let existing = slots.iter().position(|s| *s == hash);
        let node = existing.or_else(|| slots.iter().position(|s| s.is_empty())).unwrap_or(slots.len());
        if node == slots.len() {
            slots.push("");
        }
        slots[node] = "";
        let through = slots.iter().enumerate().filter_map(|(i, s)| (!s.is_empty()).then_some(i)).collect();
        let mut parents = Vec::new();
        for parent in parents_of.split_whitespace() {
            let j = slots.iter().position(|s| *s == parent).unwrap_or_else(|| if parents.is_empty() { node } else { slots.iter().position(|s| s.is_empty()).unwrap_or(slots.len()) });
            if j == slots.len() { slots.push(parent) } else { slots[j] = parent }
            parents.push(j);
        }
        graph.push(Lane { node, enter: existing.is_some(), through, parents });
    }
    graph
}

impl LogView {
    /// Selected commit and file, the path filter and the subjects.
    #[cfg(test)]
    pub fn state(&self) -> (Option<String>, Option<String>, String, Vec<String>) {
        let file = self.file_sel.and_then(|i| self.files.get(i)).map(|f| f.path.clone());
        (self.selected.map(|i| self.commits[i].hash.clone()), file, self.filter.path.clone(), self.commits.iter().map(|c| c.subject.clone()).collect())
    }
    fn root(&self, a: &App) -> Option<PathBuf> {
        self.root.clone().or_else(|| a.vcs_root.clone()).or_else(|| a.project.clone())
    }
    fn spawn<T: Send + 'static>(&self, a: &App, f: impl FnOnce(&Path) -> Res<T> + Send + 'static) -> Option<mpsc::Receiver<Res<T>>> {
        let root = self.root(a)?;
        let notify = a.notify();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f(&root));
            notify()
        });
        Some(rx)
    }
    pub fn show_branch(&mut self, a: &App, root: &Path, branch: &str) {
        self.root = Some(root.to_path_buf());
        self.filter = Filter { branch: branch.to_owned(), ..Default::default() };
        self.text_field.set("");
        self.set_tab(a, 0);
    }
    /// The log of one file or folder of a repository.
    pub fn show_path(&mut self, a: &App, root: &Path, path: String, file: bool) {
        self.root = Some(root.to_path_buf());
        self.filter = Filter { follow: file, path, ..Default::default() };
        self.text_field.set("");
        self.set_tab(a, 0);
    }
    /// Selects a commit, and `file` in it.
    pub fn show_commit(&mut self, a: &App, root: &Path, hash: &str, file: Option<String>) {
        self.want = Some((hash.to_owned(), file));
        if self.root(a).as_deref() == Some(root) && self.tab == 0 && self.reach(a) {
            return;
        }
        self.show_branch(a, root, "");
    }
    /// Selects the wanted commit when the log has it.
    fn reach(&mut self, a: &App) -> bool {
        let Some((hash, file)) = self.want.clone() else { return true };
        let Some(i) = self.commits.iter().position(|c| c.hash == hash) else { return false };
        self.want = None;
        self.want_file = file;
        self.select(a, i);
        true
    }
    pub fn set_tab(&mut self, a: &App, tab: u32) {
        self.tab = tab;
        self.offset = 0;
        self.field = Field::None;
        self.refresh(a);
    }
    pub fn refresh(&mut self, a: &App) {
        match self.tab {
            1 => self.offset = 0,
            2 => {
                self.tree_rx = self.spawn(a, |p| Ok(git(p, &["worktree", "list"])?.lines().map(str::to_owned).collect()));
            }
            _ => {
                self.limit = self.limit.max(PAGE);
                self.query(a);
                if let Some(root) = self.root(a) {
                    repo::fetch(a, vec![root], |a| {
                        a.panel::<LogView, _>(Tool::Git, |v, a| v.rebuild(a));
                    });
                }
            }
        }
    }
    fn query(&mut self, a: &App) {
        let (f, limit) = (self.filter.clone(), self.limit);
        self.log_rx = self.spawn(a, move |p| load(p, &f, limit));
    }
    /// The filter changed: start again from the newest commit.
    fn refilter(&mut self, a: &App) {
        self.limit = PAGE;
        self.scroll = 0;
        self.selected = None;
        self.rev = None;
        self.files.clear();
        self.message.clear();
        self.query(a);
    }
    fn rebuild(&mut self, a: &App) {
        let Some(info) = self.root(a).and_then(|r| repo::cached(&r)) else { return };
        self.nodes = nodes(&info, &self.branch_field.text, &self.closed, !self.flat);
    }
    fn select(&mut self, a: &App, i: usize) {
        let Some(hash) = self.commits.get(i).map(|c| c.hash.clone()) else { return };
        self.selected = Some(i);
        if i < self.scroll {
            self.scroll = i;
        } else if self.visible > 0 && i >= self.scroll + self.visible {
            self.scroll = i + 1 - self.visible;
        }
        self.detail_rx = self.spawn(a, move |p| {
            let data = git(p, &["diff-tree", "--root", "--first-parent", "-m", "--no-commit-id", "--no-renames", "--name-status", "-r", "-z", &hash])?;
            let files = data.split_terminator('\0').collect::<Vec<_>>().chunks_exact(2).map(|s| File { status: s[0].into(), path: s[1].into() }).collect();
            let message = git(p, &["show", "-s", "--date=format-local:%Y-%m-%d %H:%M:%S", "--format=%B%x1f%h %an <%ae> on %ad%x1f%p", &hash])?;
            let mut m = message.split('\u{1f}');
            let body = m.next().unwrap_or_default().trim_end();
            let by = m.next().unwrap_or_default().trim();
            let parents = m.next().unwrap_or_default().trim();
            let parents = if parents.is_empty() { String::new() } else { format!("\nParent {parents}") };
            Ok(Detail::Files(hash, files, format!("{body}\n\n{by}{parents}")))
        });
    }
    fn open_file(&mut self, a: &App, i: usize) {
        if let (Some(f), Some(rev)) = (self.files.get(i).cloned(), self.rev.clone()) {
            self.detail_rx = self.spawn(a, move |p| Ok(Detail::Diff(diff(p, &f, &rev)?)));
        }
    }
    fn selected_ref(&self) -> Option<Ref> {
        self.node_sel.clone()
    }
    fn chip_label(&self, i: u32) -> Option<String> {
        let f = &self.filter;
        match i {
            0 => (!f.branch.is_empty()).then(|| format!("Branch: {}", f.branch.trim_start_matches("refs/heads/").trim_start_matches("refs/remotes/"))),
            1 => (!f.user.is_empty()).then(|| format!("User: {}", f.user)),
            2 => f.since.map(|s| format!("Date: {}", s.1)),
            _ => (!f.path.is_empty()).then(|| format!("Path: {}", f.path.rsplit('/').next().unwrap_or(&f.path))),
        }
    }
    fn chip_menu(&mut self, a: &mut App, i: u32) {
        let p = |id| Action::Panel(Tool::Git, id);
        let items = match i {
            0 => {
                let info = self.root(a).and_then(|r| repo::cached(&r));
                let mut v = vec![MenuItem::new("HEAD (Current Branch)", p(M_BRANCHES)).icon(icons::COMMIT_NODE)];
                self.menu_branches = vec!["HEAD".into()];
                if let Some(info) = info {
                    let mut add = |list: &[repo::Branch], kind: RefKind| -> Vec<MenuItem> {
                        list.iter()
                            .take(90)
                            .map(|b| {
                                self.menu_branches.push(Ref { kind, name: b.name.clone() }.full());
                                MenuItem::new(b.name.clone(), p(M_BRANCHES + self.menu_branches.len() as u32 - 1)).icon(icons::BRANCH)
                            })
                            .collect()
                    };
                    let local = add(&info.local, RefKind::Local);
                    let remote = add(&info.remote, RefKind::Remote);
                    v.push(MenuItem::sep());
                    v.extend(local.into_iter().take(12));
                    if !remote.is_empty() {
                        v.push(MenuItem::sub("Remote", remote));
                    }
                }
                v
            }
            1 => {
                let mut users: Vec<String> = Vec::new();
                for c in &self.commits {
                    if !users.contains(&c.author) {
                        users.push(c.author.clone());
                    }
                    if users.len() == 15 {
                        break;
                    }
                }
                let mut v = vec![MenuItem::new("Select…", p(M_USER_PICK)), MenuItem::new("me", p(M_USER_ME)), MenuItem::sep()];
                v.extend(users.iter().enumerate().map(|(i, u)| MenuItem::new(u.clone(), p(M_USERS + i as u32))));
                self.menu_users = users;
                v
            }
            2 => DATES.iter().enumerate().map(|(i, d)| MenuItem::new(d.1, p(M_DATE + i as u32))).collect(),
            _ => vec![MenuItem::new("Select…", p(M_PATH_PICK)), MenuItem::new("Current File", p(M_PATH_FILE)).enabled(a.doc().is_some_and(|d| d.doc.path.is_some()))],
        };
        let r = a.hit_rect(Hit::Panel(Tool::Git, CHIPS + i));
        a.open_menu_below(items, r);
        if let Some(m) = a.menu.as_mut() {
            m.min_w = 160.0;
        }
    }
    fn commit_action(&mut self, a: &mut App, id: u32) {
        use crate::win::dialogs::{ConfirmDialog, InputDialog};
        let Some((hash, subject)) = self.menu_rev.clone() else { return };
        let short: String = hash.chars().take(8).collect();
        match id {
            COPY_HASH => {
                crate::win::sys::clipboard_set(a.hwnd, &hash);
                a.flash(format!("Copied {short}"));
            }
            EDIT_MESSAGE | REBASE_FROM => {
                let Some(root) = self.root(a) else { return };
                if id == EDIT_MESSAGE {
                    super::irebase::edit_message(a, root, hash);
                } else {
                    super::irebase::open_from(a, root, hash);
                }
            }
            NEW_BRANCH | NEW_TAG => {
                let (title, label) = if id == NEW_BRANCH { ("Create New Branch", "New branch name:") } else { ("Create New Tag", "Tag name:") };
                a.open_dialog(Box::new(InputDialog::new(title, &format!("{label} (at {short})"), "", move |app, name| {
                    let name = name.trim().to_owned();
                    if name.is_empty() {
                        return;
                    }
                    if id == NEW_BRANCH {
                        app.git_stream(&["checkout", "-b", &name, &hash]);
                    } else {
                        app.git_stream(&["tag", &name, &hash]);
                    }
                })));
            }
            _ => {
                a.open_dialog(Box::new(ConfirmDialog::new(
                    "Hard Reset",
                    &format!("Reset the current branch to {short} \"{subject}\"?\n\nUncommitted changes in tracked files will be lost."),
                    "Reset",
                    move |app| app.git_stream(&["reset", "--hard", &hash]),
                )));
            }
        }
    }
    /// Asks for a filter value and applies it to the Log.
    fn ask(&self, a: &mut App, title: &str, label: &str, set: fn(&mut Filter, String)) {
        a.open_dialog(Box::new(crate::win::dialogs::InputDialog::new(title, label, "", move |app, s| {
            app.panel::<LogView, _>(Tool::Git, |v, a| {
                set(&mut v.filter, s.trim().replace('\\', "/"));
                v.refilter(a);
            });
        })));
    }
    fn typed(&mut self, a: &App) {
        match self.field {
            Field::Branch => {
                self.node_scroll = 0;
                self.rebuild(a);
            }
            Field::Text if self.filter.text != self.text_field.text.trim() => {
                self.filter.text = self.text_field.text.trim().to_owned();
                self.refilter(a);
            }
            _ => {}
        }
    }

    // -------------------------------------------------------------- painting

    fn paint_toolbar(&mut self, a: &mut App, r: R, hit: &dyn Fn(u32) -> Hit) {
        let t = a.theme;
        let buttons: &[(u32, Icon, bool, bool)] = &[
            (PANE, if self.hide_pane { icons::CHEVRON_RIGHT } else { icons::CHEVRON_LEFT }, true, false),
            (ADD_BRANCH, icons::ADD, true, false),
            (DELETE_BRANCH, icons::DELETE, self.node_sel.is_some(), false),
            (FETCH, icons::FETCH, true, false),
            (GROUP, icons::FOLDER16, true, !self.flat),
            (EXPAND, icons::EXPAND_ALL, true, false),
            (COLLAPSE, icons::COLLAPSE_ALL, true, false),
        ];
        let mut y = r.y + 5.0;
        for &(id, ic, on, checked) in buttons.iter().take(if self.hide_pane { 1 } else { 7 }) {
            if y + 24.0 > r.b() {
                break;
            }
            let b = R::new(r.x + 6.0, y, 24.0, 24.0);
            if on {
                inline_button(a, b, &Inline::new(id, ic, checked), hit(id));
            } else {
                a.gfx.icon(ic, t.dark, b.x + 4.0, b.y + 4.0, 16.0);
                a.gfx.fill(b, (t.island & 0xffff_ff00) | 0x99);
            }
            y += 26.0;
        }
        a.gfx.fill(R::new(r.r() - 1.0, r.y, 1.0, r.h), t.border);
    }

    fn paint_branches(&mut self, a: &mut App, r: R, focus: bool, hit: &dyn Fn(u32) -> Hit) {
        let t = a.theme;
        let fr = R::new(r.x + 6.0, r.y + 3.0, r.w - 12.0, 28.0);
        a.gfx.fill_round(fr, 4.0, t.input_bg);
        self.branch_field.placeholder = "Branch or tag".into();
        a.gfx.icon(icons::SEARCH, t.dark, fr.x + 8.0, fr.y + 6.0, 16.0);
        let on = focus && self.field == Field::Branch;
        a.gfx.stroke_round(fr, 4.0, if on { t.accent } else { t.tab_border_inactive }, if on { 2.0 } else { 1.0 });
        let inner = R::new(fr.x + 22.0, fr.y, fr.w - 22.0, fr.h);
        self.field_r[0] = crate::win::search::search_field_plain(a, &mut self.branch_field, inner, on, hit, BRANCH_FIELD, None, Some(BRANCH_CLEAR_TEXT), &[]);
        let list = R::new(r.x, r.y + BAR, r.w, (r.h - BAR).max(0.0));
        let visible = (list.h / ROW).ceil() as usize;
        self.node_scroll = self.node_scroll.min((self.nodes.len() + 1).saturating_sub(visible.max(1)));
        a.gfx.clip(list);
        for (n, node) in self.nodes.iter().enumerate().skip(self.node_scroll).take(visible) {
            let row = R::new(list.x + 6.0, list.y + (n - self.node_scroll) as f32 * ROW, list.w - 12.0, ROW);
            let h = hit(NODES + n as u32);
            let selected = match node {
                Node::Head(_) => self.filter.branch == "HEAD",
                Node::Branch { r, .. } => self.node_sel.as_ref() == Some(r),
                _ => false,
            };
            if selected {
                a.gfx.fill_round(row, 4.0, if focus { t.tree_selected } else { t.tree_selected_inactive });
            } else if a.hover_is(h) {
                a.gfx.fill_round(row, 4.0, t.tree_hover);
            }
            a.push_hit(row, h);
            match node {
                Node::Head(name) => {
                    a.gfx.icon(icons::COMMIT_NODE, t.dark, row.x + 20.0, row.y + 4.0, 16.0);
                    let w = a.gfx.measure("HEAD (Current Branch)", Font::Ui13);
                    let label = if row.w > w + 44.0 { "HEAD (Current Branch)" } else { name };
                    a.gfx.text(label, R::new(row.x + 40.0, row.y, row.w - 42.0, ROW), Font::Ui13, t.fg_strong, Align::Left);
                }
                Node::Group { label, depth, open, .. } => {
                    let x = row.x + 2.0 + *depth as f32 * crate::win::shell::tree_step();
                    a.gfx.icon(if *open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, x, row.y + 5.0, 14.0);
                    a.gfx.icon(icons::FOLDER16, t.dark, x + 18.0, row.y + 4.0, 16.0);
                    a.gfx.text(label, R::new(x + 38.0, row.y, row.r() - x - 40.0, ROW), Font::Ui13, t.fg_strong, Align::Left);
                }
                Node::Branch { label, depth, current, ahead, behind, .. } => {
                    let x = row.x + 20.0 + *depth as f32 * crate::win::shell::tree_step();
                    a.gfx.icon(if *current { ic::CURRENT } else { icons::BRANCH }, t.dark, x, row.y + 4.0, 16.0);
                    let lw = a.gfx.measure(label, Font::Ui13).min(row.r() - x - 24.0);
                    a.gfx.text(label, R::new(x + 20.0, row.y, lw + 2.0, ROW), Font::Ui13, t.fg_strong, Align::Left);
                    if ahead + behind > 0 {
                        super::branches::arrows(a, x + 28.0 + lw, row.y, ROW, *behind, *ahead);
                    }
                }
            }
        }
        a.gfx.unclip();
        a.ui_vscroll(list, self.nodes.len() as f32 * ROW, self.node_scroll as f32 * ROW, None);
    }

    fn paint_filters(&mut self, a: &mut App, r: R, focus: bool, hit: &dyn Fn(u32) -> Hit) {
        let t = a.theme;
        let on = focus && self.field == Field::Text;
        let fw = (r.w * 0.32).clamp(150.0, 260.0);
        self.text_field.placeholder = "Text or hash".into();
        let fr = R::new(r.x + 8.0, r.y + 3.0, fw, 28.0);
        let inline = [Inline::new(TEXT_REGEX, icons::REGEX, self.filter.regex), Inline::new(TEXT_CASE, icons::MATCH_CASE, self.filter.case)];
        self.field_r[1] = search_field(a, &mut self.text_field, fr, on, hit, TEXT_FIELD, None, Some(TEXT_CLEAR), &inline);
        let mut x = fr.r() + 8.0;
        let right = r.r() - 4.0 * 26.0 - 8.0;
        for (i, name) in ["Branch", "User", "Date", "Paths"].iter().enumerate() {
            let i = i as u32;
            let active = self.chip_label(i);
            let label = active.clone().unwrap_or_else(|| name.to_string());
            let lw = a.gfx.measure(&label, Font::Ui13).min(180.0);
            let b = R::new(x, r.y + 5.0, lw + 32.0, 24.0);
            if b.r() > right {
                break;
            }
            let h = hit(CHIPS + i);
            if active.is_some() {
                a.gfx.fill_round(b, 4.0, t.tree_selected);
            } else if a.hover_is(h) {
                a.gfx.fill_round(b, 4.0, t.toolbar_hover);
            }
            a.gfx.text(&label, R::new(b.x + 8.0, b.y, lw + 2.0, b.h), Font::Ui13, t.fg_strong, Align::Left);
            a.push_hit(b, h);
            let c = R::new(b.r() - 21.0, b.y + 3.0, 18.0, 18.0);
            if active.is_some() {
                a.gfx.icon(icons::CLOSE, t.dark, c.x + 3.0, c.y + 3.0, 12.0);
                a.push_hit(c, hit(CHIP_CLEAR + i));
            } else {
                a.gfx.icon(icons::CHEVRON_DOWN, t.dark, c.x + 3.0, c.y + 3.0, 12.0);
            }
            x = b.r() + 4.0;
        }
        let mut x = r.r() - 8.0;
        for (id, ic, on) in [(DETAILS, icons::SHOW, !self.hide_details), (COPY_LINK, icons::COPY, false), (CHERRY, icons::CHERRY_PICK, false), (REFRESH, icons::REFRESH, false)] {
            x -= 26.0;
            inline_button(a, R::new(x, r.y + 5.0, 24.0, 24.0), &Inline::new(id, ic, on), hit(id));
        }
    }

    fn paint_commits(&mut self, a: &mut App, r: R, focus: bool, hit: &dyn Fn(u32) -> Hit) {
        let t = a.theme;
        self.visible = (r.h / ROW) as usize;
        self.scroll = self.scroll.min(self.commits.len().saturating_sub(self.visible.max(1)));
        if self.commits.is_empty() {
            a.ui_empty(r, if self.log_rx.is_some() { "Loading…" } else if self.filter == Filter::default() { "No commits yet" } else { "No commits matching filters" }, &[]);
            return;
        }
        let sparse = self.filter.sparse();
        let author_w = if r.w > 420.0 { 120.0 } else { 0.0 };
        let date_w = if r.w > 300.0 { 150.0 } else { 0.0 };
        let subject_r = r.r() - author_w - date_w - 8.0;
        a.gfx.clip(r);
        for (i, c) in self.commits.iter().enumerate().skip(self.scroll).take(self.visible + 1) {
            let row = R::new(r.x, r.y + (i - self.scroll) as f32 * ROW, r.w, ROW);
            let h = hit(COMMITS + i as u32);
            let selected = self.selected == Some(i);
            if selected {
                a.gfx.fill(row, if focus { t.tree_selected } else { t.tree_selected_inactive });
            } else if a.hover_is(h) {
                a.gfx.fill(row, t.tree_hover);
            }
            a.push_hit(row, h);
            // Graph.
            let color = |j: usize| [0x5a4fcfff, 0x5fad65ff, 0xdf9252ff, 0xb086daff, 0x3592c4ff, 0xc75450ff][j % 6];
            let x = |j: usize| row.x + 14.0 + j as f32 * 13.0;
            let mut tx = x(1);
            let max = r.w * 0.25;
            if let Some(l) = self.graph.get(i).filter(|_| !sparse) {
                let widest = l.through.iter().chain(&l.parents).chain([&l.node]).max().copied().unwrap_or(0);
                tx = x(widest + 1).min(row.x + max);
                a.gfx.clip(R::new(row.x, row.y, tx - row.x, ROW));
                for &j in &l.through {
                    a.gfx.segment(x(j), row.y, x(j), row.b(), color(j));
                }
                if l.enter {
                    a.gfx.segment(x(l.node), row.y, x(l.node), row.y + 12.0, color(l.node));
                }
                for &j in &l.parents {
                    a.gfx.segment(x(l.node), row.y + 12.0, x(j), row.b(), color(if j == l.node { l.node } else { j.max(l.node) }));
                }
                a.gfx.ellipse(x(l.node), row.y + 12.0, 4.0, color(l.node));
                a.gfx.unclip();
            } else {
                a.gfx.ellipse(x(0), row.y + 12.0, 4.0, color(0));
            }
            // Labels sit at the right end of the subject column.
            let mut right = subject_r - 8.0;
            let shown = c.refs.iter().take(3).collect::<Vec<_>>();
            for rf in shown.iter().rev() {
                let lw = a.gfx.measure(&rf.name, Font::Ui12).min(150.0);
                if right - lw - 20.0 < tx + 60.0 {
                    a.gfx.icon(ic::TAG, t.dark, right - 16.0, row.y + 4.0, 16.0);
                    right -= 20.0;
                    break;
                }
                a.gfx.text(&rf.name, R::new(right - lw, row.y, lw + 2.0, ROW), Font::Ui12, if selected { t.fg_strong } else { t.fg_muted }, Align::Left);
                a.gfx.icon(if rf.kind == RefKind::Tag { ic::TAG } else { icons::BRANCH_LABEL }, t.dark, right - lw - 19.0, row.y + 4.0, 16.0);
                right -= lw + 28.0;
            }
            // Merge commits are quieter, like the original.
            let merge = c.parents.contains(' ');
            let fg = if merge && !selected { t.fg_muted } else { t.fg_strong };
            a.gfx.text(&c.subject, R::new(tx, row.y, (right - tx).max(0.0), ROW), Font::Ui13, fg, Align::Left);
            if author_w > 0.0 {
                a.gfx.text(&c.author, R::new(subject_r + 4.0, row.y, author_w - 8.0, ROW), Font::Ui13, fg, Align::Left);
            }
            if date_w > 0.0 {
                a.gfx.text(&super::commit::pretty(c.time), R::new(subject_r + author_w + 4.0, row.y, date_w, ROW), Font::Ui13, fg, Align::Left);
            }
        }
        a.gfx.unclip();
        a.ui_vscroll(r, self.commits.len() as f32 * ROW, self.scroll as f32 * ROW, None);
    }

    fn paint_details(&mut self, a: &mut App, r: R, focus: bool, hit: &dyn Fn(u32) -> Hit) {
        let t = a.theme;
        if self.rev.is_none() {
            a.ui_empty(r, if self.detail_rx.is_some() { "Loading…" } else { "Select commit to view changes" }, &[]);
            self.edges.2 = r.b();
            return;
        }
        let split = r.y + (r.h * 0.55).round();
        self.edges.2 = split;
        let list = R::new(r.x, r.y + 4.0, r.w, split - r.y - 4.0);
        let rows = file_rows(&self.files);
        let visible = (list.h / ROW) as usize;
        self.filescroll = self.filescroll.min(rows.len().saturating_sub(visible.max(1)));
        let p = pal(t.dark);
        a.gfx.clip(list);
        for (n, fr) in rows.iter().enumerate().skip(self.filescroll).take(visible + 1) {
            let row = R::new(list.x + 6.0, list.y + (n - self.filescroll) as f32 * ROW, list.w - 12.0, ROW);
            match fr {
                FileRow::Total(n) => {
                    let s = format!("{n} file{}", if *n == 1 { "" } else { "s" });
                    a.gfx.icon(icons::CHEVRON_DOWN, t.dark, row.x + 2.0, row.y + 5.0, 14.0);
                    a.gfx.text(&s, R::new(row.x + 20.0, row.y, row.w - 20.0, ROW), Font::Ui13, t.fg_strong, Align::Left);
                }
                FileRow::Dir(d, n) => {
                    a.gfx.icon(icons::FOLDER16, t.dark, row.x + 20.0, row.y + 4.0, 16.0);
                    let w = a.gfx.measure(d, Font::Ui13).min(row.w - 44.0);
                    a.gfx.text(d, R::new(row.x + 42.0, row.y, w + 2.0, ROW), Font::Ui13, t.fg_strong, Align::Left);
                    a.gfx.text(&format!("{n} file{}", if *n == 1 { "" } else { "s" }), R::new(row.x + 50.0 + w, row.y, (row.w - 52.0 - w).max(0.0), ROW), Font::Ui13, t.fg_muted, Align::Left);
                }
                FileRow::File(i) => {
                    let f = &self.files[*i];
                    let h = hit(FILES + *i as u32);
                    if self.file_sel == Some(*i) {
                        a.gfx.fill_round(row, 4.0, if focus { t.tree_selected } else { t.tree_selected_inactive });
                    } else if a.hover_is(h) {
                        a.gfx.fill_round(row, 4.0, t.tree_hover);
                    }
                    let name = f.path.rsplit('/').next().unwrap_or_default();
                    let x = row.x + if f.path.contains('/') { 38.0 } else { 20.0 };
                    a.gfx.icon(icons::for_file(name), t.dark, x, row.y + 4.0, 16.0);
                    let color = match f.status.bytes().next() {
                        Some(b'D') => p.deleted,
                        Some(b'A') => p.added,
                        _ => p.modified,
                    };
                    a.gfx.text(name, R::new(x + 22.0, row.y, (row.r() - x - 22.0).max(0.0), ROW), Font::Ui13, color, Align::Left);
                    a.push_hit(row, h);
                }
            }
        }
        a.gfx.unclip();
        a.ui_vscroll(list, rows.len() as f32 * ROW, self.filescroll as f32 * ROW, None);
        a.gfx.fill(R::new(r.x, split, r.w, 1.0), t.border);
        let m = R::new(r.x + 12.0, split + 8.0, r.w - 22.0, r.b() - split - 10.0);
        self.message_scroll = self.message_scroll.clamp(0.0, (self.message_h - m.h).max(0.0));
        a.gfx.clip(m);
        let (subject, rest) = self.message.split_once('\n').unwrap_or((&self.message, ""));
        let y = m.y - self.message_scroll;
        let h = a.gfx.paragraph(subject, R::new(m.x, y, m.w, 2000.0), Font::Ui13Bold, t.fg_strong);
        let h2 = a.gfx.paragraph(rest.trim_start_matches('\n'), R::new(m.x, y + h + 6.0, m.w, 20000.0), Font::Ui13, t.fg);
        a.gfx.unclip();
        self.message_h = h + h2 + 10.0;
        a.ui_vscroll(R::new(r.x, split + 1.0, r.w, r.b() - split - 1.0), self.message_h, self.message_scroll, None);
    }
}

impl Panel for LogView {
    fn header(&mut self, a: &mut App, tool: Tool, r: R) -> bool {
        let mut x = a.tool_title(r, tool);
        let focus = a.focus == Focus::Panel(tool);
        for (i, label) in ["Log", "Console", "Worktrees"].iter().enumerate() {
            let w = a.session_tab_w(label, "", false, false);
            a.session_tab(x, r.y + 20.5, w, None, label, "", self.tab == i as u32, focus, Hit::Panel(tool, TABS + i as u32), None);
            x += w + 2.0;
        }
        true
    }
    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            COPY_HASH..=REBASE_FROM => return self.commit_action(a, id),
            M_DATE..=73 => self.filter.since = Some(DATES[(id - M_DATE) as usize]),
            M_USER_PICK => return self.ask(a, "Filter by User", "Name or email:", |f, s| f.user = s),
            M_USER_ME => {
                let Some(me) = self.root(a).and_then(|r| git(&r, &["config", "user.email"]).ok()).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) else {
                    return a.flash("Set user.email in Git first");
                };
                self.filter.user = me;
            }
            M_PATH_PICK => return self.ask(a, "Filter by Path", "File or folder in the repository:", |f, s| (f.path, f.follow) = (s, false)),
            M_PATH_FILE => {
                let (Some(root), Some(p)) = (self.root(a), a.doc().and_then(|d| d.doc.path.clone())) else { return };
                let Ok(rel) = p.strip_prefix(&root) else { return a.flash("The file is outside this repository") };
                self.filter.path = rel.to_string_lossy().replace('\\', "/");
                self.filter.follow = true;
            }
            M_USERS..M_BRANCHES => {
                let Some(u) = self.menu_users.get((id - M_USERS) as usize) else { return };
                self.filter.user.clone_from(u);
            }
            M_BRANCHES..M_CMDS => {
                let Some(b) = self.menu_branches.get((id - M_BRANCHES) as usize) else { return };
                self.filter.branch.clone_from(b);
            }
            M_CMDS..COMMITS => {
                if let (Some(c), Some(root)) = (self.menu_cmds.get((id - M_CMDS) as usize).cloned(), self.root(a)) {
                    ops::later(a, move |a| cmds::run(a, vec![root.clone()], c.clone()));
                }
                return;
            }
            _ => return self.refresh(a),
        }
        self.refilter(a);
    }
    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        if id >= NODES {
            let Some(Node::Branch { r, .. }) = self.nodes.get((id - NODES) as usize).cloned() else { return };
            let Some(root) = self.root(a) else { return };
            let Some(info) = repo::cached(&root) else { return };
            self.node_sel = Some(r.clone());
            let mut list = Vec::new();
            let items = cmds::ref_menu(&info, &r, repo::is_favorite(&root, &r), &mut |c| {
                list.push(c);
                Action::Panel(Tool::Git, M_CMDS + list.len() as u32 - 1)
            });
            self.menu_cmds = list;
            a.open_menu(items, x, y);
            return;
        }
        if !(COMMITS..FILES).contains(&id) {
            return;
        }
        let i = (id - COMMITS) as usize;
        let Some((hash, subject)) = self.commits.get(i).map(|c| (c.hash.clone(), c.subject.clone())) else { return };
        if self.selected != Some(i) {
            self.select(a, i);
        }
        let mut items = commit_menu(&hash);
        // The terminal stream targets only the project's default repository.
        if self.root.as_ref().is_some_and(|r| Some(r) != a.vcs_root.as_ref().or(a.project.as_ref())) {
            items.truncate(3);
        }
        self.menu_rev = Some((hash, subject));
        a.open_menu(items, x, y);
    }
    fn opened(&mut self, a: &mut App) {
        self.refresh(a)
    }
    fn poll(&mut self, a: &mut App) {
        fn take<T>(rx: &mut Option<mpsc::Receiver<Res<T>>>) -> Option<Res<T>> {
            let r = match rx.as_ref()?.try_recv() {
                Ok(x) => x,
                Err(mpsc::TryRecvError::Empty) => return None,
                _ => Err("Git worker exited".into()),
            };
            *rx = None;
            Some(r)
        }
        match take(&mut self.tree_rx) {
            Some(Ok(rows)) => self.worktrees = rows,
            Some(Err(e)) => a.flash(e),
            None => {}
        }
        match take(&mut self.log_rx) {
            Some(Ok(rows)) => {
                let keep = self.selected.and_then(|i| self.commits.get(i)).map(|c| c.hash.clone());
                self.more = rows.len() >= self.limit;
                self.graph = lanes(rows.iter().map(|c| (c.hash.as_str(), c.parents.as_str())));
                self.commits = rows;
                self.selected = keep.and_then(|h| self.commits.iter().position(|c| c.hash == h));
                if self.selected.is_none() {
                    (self.rev, self.message) = (None, String::new());
                    self.files.clear();
                }
                if !self.reach(a) {
                    // Older than what was read: the filter finds it by its hash.
                    let hash = self.want.as_ref().map(|w| w.0.clone()).unwrap_or_default();
                    if self.filter.text == hash {
                        self.want = None;
                        a.flash("The commit is not in this repository");
                    } else {
                        self.filter = Filter { text: hash.clone(), ..Default::default() };
                        self.text_field.set(&hash);
                        self.query(a);
                    }
                }
            }
            Some(Err(e)) => {
                self.commits.clear();
                self.graph.clear();
                a.flash(e.lines().next().unwrap_or("Git log failed").to_string());
            }
            None => {}
        }
        match take(&mut self.detail_rx) {
            Some(Ok(Detail::Files(rev, files, message))) => {
                (self.rev, self.files, self.message) = (Some(rev), files, message);
                (self.filescroll, self.message_scroll, self.file_sel) = (0, 0.0, None);
                if let Some(f) = self.want_file.take() {
                    self.file_sel = self.files.iter().position(|x| x.path == f);
                    let at = file_rows(&self.files).iter().position(|r| matches!(r, FileRow::File(i) if Some(*i) == self.file_sel));
                    self.filescroll = at.unwrap_or(0).saturating_sub(4);
                }
            }
            Some(Ok(Detail::Diff(d))) => open_diff(a, DiffSet { title: "Diff".into(), files: vec![d], selected: 0 }),
            Some(Err(e)) => a.flash(e),
            None => {}
        }
    }
    fn paint(&mut self, a: &mut App, t: Tool, b: R) {
        let hit = move |id| Hit::Panel(t, id);
        let theme = a.theme;
        let focus = a.focus == Focus::Panel(t);
        a.gfx.clip(b);
        if self.tab != 0 {
            let visible = (b.h / 20.) as usize;
            let line = |i: usize| R::new(b.x + 12., b.y + 4. + i as f32 * 20., b.w - 24., 20.);
            if self.tab == 1 {
                let last = ops::console_len().saturating_sub(visible);
                self.offset = self.offset.min(last);
                for (i, l) in ops::console_lines(last - self.offset, visible).iter().enumerate() {
                    let color = match l.kind {
                        ops::Kind::Command => theme.accent,
                        ops::Kind::Error => theme.danger,
                        ops::Kind::Output => theme.fg_strong,
                    };
                    a.gfx.text(&format!("{}  {}", l.time, l.text), line(i), Font::Code12, color, Align::Left);
                }
            } else {
                self.offset = self.offset.min(self.worktrees.len().saturating_sub(visible));
                for (i, text) in self.worktrees.iter().skip(self.offset).take(visible).enumerate() {
                    a.gfx.text(text, line(i), Font::Code12, theme.fg_strong, Align::Left);
                }
            }
            a.gfx.unclip();
            return;
        }
        let bar = R::new(b.x, b.y, 36.0, b.h);
        self.paint_toolbar(a, bar, &hit);
        let mut x = bar.r();
        if !self.hide_pane {
            let w = (b.w * 0.17).clamp(130.0, 260.0);
            self.paint_branches(a, R::new(x, b.y, w, b.h), focus, &hit);
            a.gfx.fill(R::new(x + w, b.y, 1.0, b.h), theme.border);
            x += w + 1.0;
        }
        self.edges.0 = x;
        let end = if self.hide_details { b.r() } else { b.r() - (b.w * 0.28).clamp(180.0, 420.0) };
        self.edges.1 = end;
        self.paint_filters(a, R::new(x, b.y, end - x, BAR), focus, &hit);
        self.paint_commits(a, R::new(x, b.y + BAR, end - x, b.h - BAR), focus, &hit);
        if !self.hide_details {
            a.gfx.fill(R::new(end, b.y, 1.0, b.h), theme.border);
            self.paint_details(a, R::new(end + 1.0, b.y, b.r() - end - 1.0, b.h), focus, &hit);
        }
        a.gfx.unclip()
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        let shift = crate::win::input::mods().shift;
        self.field = match id {
            BRANCH_FIELD | BRANCH_CLEAR_TEXT => Field::Branch,
            TEXT_FIELD..=TEXT_CLEAR => Field::Text,
            _ => Field::None,
        };
        match id {
            TABS..=22 => self.set_tab(a, id - TABS),
            PANE => self.hide_pane = !self.hide_pane,
            ADD_BRANCH | DELETE_BRANCH | FETCH => {
                let Some(root) = self.root(a) else { return };
                let c = match id {
                    ADD_BRANCH => Cmd::NewBranch(self.selected_ref()),
                    FETCH => Cmd::Fetch,
                    _ => match self.selected_ref() {
                        Some(r) => Cmd::Delete(r),
                        None => return,
                    },
                };
                ops::later(a, move |a| cmds::run(a, vec![root.clone()], c.clone()));
            }
            GROUP => {
                self.flat = !self.flat;
                self.rebuild(a);
            }
            EXPAND => {
                self.closed.clear();
                self.rebuild(a);
            }
            COLLAPSE => {
                self.closed = self.nodes.iter().filter_map(|n| if let Node::Group { key, .. } = n { Some(key.clone()) } else { None }).collect();
                self.rebuild(a);
            }
            BRANCH_FIELD => {
                let r = self.field_r[0];
                self.branch_field.click(a, r, x, y, shift, n)
            }
            TEXT_FIELD => {
                let r = self.field_r[1];
                self.text_field.click(a, r, x, y, shift, n)
            }
            BRANCH_CLEAR_TEXT => {
                self.branch_field.set("");
                self.typed(a);
            }
            TEXT_CLEAR => {
                self.text_field.set("");
                self.typed(a);
            }
            TEXT_REGEX | TEXT_CASE => {
                if id == TEXT_REGEX { self.filter.regex ^= true } else { self.filter.case ^= true }
                if self.filter.sparse() {
                    self.refilter(a);
                }
            }
            CHIPS..=53 => self.chip_menu(a, id - CHIPS),
            CHIP_CLEAR..=58 => {
                match id - CHIP_CLEAR {
                    0 => {
                        self.filter.branch.clear();
                        self.node_sel = None;
                    }
                    1 => self.filter.user.clear(),
                    2 => self.filter.since = None,
                    _ => {
                        self.filter.path.clear();
                        self.filter.follow = false;
                    }
                }
                self.refilter(a);
            }
            REFRESH => self.refresh(a),
            DETAILS => self.hide_details = !self.hide_details,
            CHERRY | COPY_LINK => {
                let Some(c) = self.selected.and_then(|i| self.commits.get(i)) else { return a.flash("Select a commit first") };
                if id == CHERRY {
                    let (hash, Some(root)) = (c.hash.clone(), self.root(a)) else { return };
                    ops::op(a, "Cherry-Pick", format!("Cherry-picked {}", &hash[..8.min(hash.len())]), move || ops::exec(&root, &["cherry-pick", &hash]));
                } else {
                    self.menu_rev = Some((c.hash.clone(), c.subject.clone()));
                    self.commit_action(a, COPY_HASH);
                }
            }
            NODES.. => {
                let Some(node) = self.nodes.get((id - NODES) as usize).cloned() else { return };
                match node {
                    Node::Group { key, open, .. } => {
                        if open {
                            self.closed.insert(key);
                        } else {
                            self.closed.remove(&key);
                        }
                        self.rebuild(a);
                    }
                    Node::Head(_) | Node::Branch { .. } => {
                        let (branch, r) = if let Node::Branch { r, .. } = node { (r.full(), Some(r)) } else { ("HEAD".to_owned(), None) };
                        self.node_sel = r;
                        if self.filter.branch != branch {
                            self.filter.branch = branch;
                            self.refilter(a);
                        }
                    }
                }
            }
            FILES.. => {
                let i = (id - FILES) as usize;
                self.file_sel = Some(i);
                if n == 2 {
                    self.open_file(a, i);
                }
            }
            COMMITS.. => {
                let i = (id - COMMITS) as usize;
                if self.selected != Some(i) || self.rev.is_none() {
                    self.select(a, i);
                }
            }
            _ => {}
        }
    }
    fn text_cursor(&self, id: u32) -> bool {
        matches!(id, BRANCH_FIELD | TEXT_FIELD)
    }
    fn key(&mut self, a: &mut App, v: u16, m: &Mods) -> bool {
        let key = VIRTUAL_KEY(v);
        if key == VK_F5 {
            self.refresh(a);
            return true;
        }
        if self.tab != 0 {
            return false;
        }
        if m.ctrl && !m.alt && !m.shift && key == VK_F {
            self.field = Field::Text;
            return true;
        }
        if self.field != Field::None {
            match key {
                VK_ESCAPE | VK_RETURN | VK_DOWN => {
                    self.field = Field::None;
                    if key != VK_ESCAPE && !self.commits.is_empty() {
                        self.select(a, self.selected.unwrap_or(0));
                    }
                    return true;
                }
                _ => {}
            }
            let hwnd = a.hwnd;
            let f = if self.field == Field::Branch { &mut self.branch_field } else { &mut self.text_field };
            let used = f.key(v, m, hwnd);
            self.typed(a);
            return used;
        }
        let at = self.selected;
        let last = self.commits.len().saturating_sub(1);
        let to = match key {
            _ if self.commits.is_empty() => return false,
            VK_DOWN => at.map_or(0, |i| (i + 1).min(last)),
            VK_UP => at.map_or(0, |i| i.saturating_sub(1)),
            VK_NEXT => (at.unwrap_or(0) + self.visible.max(1)).min(last),
            VK_PRIOR => at.unwrap_or(0).saturating_sub(self.visible.max(1)),
            VK_HOME => 0,
            VK_END => last,
            VK_RETURN if self.file_sel.is_some() => {
                self.open_file(a, self.file_sel.unwrap());
                return true;
            }
            _ => return false,
        };
        if at != Some(to) {
            self.select(a, to);
        }
        true
    }
    fn char(&mut self, a: &mut App, ch: char) -> bool {
        let used = match self.field {
            Field::Branch => self.branch_field.char(ch),
            Field::Text => self.text_field.char(ch),
            Field::None => return false,
        };
        self.typed(a);
        used
    }
    fn wheel(&mut self, a: &mut App, x: f32, y: f32, l: f32) {
        let step = |v: usize| (v as f32 + l).max(0.) as usize;
        if self.tab != 0 {
            self.offset = (self.offset as f32 + if self.tab == 1 { -l } else { l }).max(0.) as usize;
        } else if x < self.edges.0 {
            self.node_scroll = step(self.node_scroll)
        } else if x < self.edges.1 {
            self.scroll = step(self.scroll).min(self.commits.len().saturating_sub(self.visible.max(1)));
            // The next page loads as the end comes near.
            if l > 0.0 && self.more && self.log_rx.is_none() && self.scroll + self.visible + 20 > self.commits.len() {
                self.limit += PAGE;
                self.query(a);
            }
        } else if y > self.edges.2 {
            self.message_scroll = (self.message_scroll + l * 20.0).max(0.0)
        } else {
            self.filescroll = step(self.filescroll)
        }
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_menu_runs_git_on_the_row() {
        let items = commit_menu("abc123");
        let flat: Vec<_> = items.iter().flat_map(|i| std::iter::once(i).chain(i.children.iter())).collect();
        assert!(flat.iter().any(|i| matches!(&i.action, Action::Git(a) if a == &["cherry-pick", "abc123"])));
        assert!(flat.iter().any(|i| matches!(&i.action, Action::Git(a) if a == &["revert", "--no-edit", "abc123"])));
        // Hard reset goes through a confirmation, never straight to git.
        assert!(!flat.iter().any(|i| matches!(&i.action, Action::Git(a) if a.iter().any(|s| s == "--hard"))));
    }

    #[test]
    fn merge_graph() {
        let g = lanes([("m", "a b"), ("a", "c"), ("b", "c"), ("c", "")].into_iter());
        assert_eq!(g[0].parents, [0, 1]);
        assert_eq!(g[1].through, [1]);
        assert_eq!(g[2].parents, [0]);
        assert!(g[3].parents.is_empty());
    }

    #[test]
    fn a_parent_never_comes_before_its_child() {
        let c = |hash: &str, parents: &str| Commit { hash: hash.into(), parents: parents.into(), ..Default::default() };
        let order = |v| children_first(v).into_iter().map(|c| c.hash).collect::<String>();
        assert_eq!(order(vec![c("b", "a"), c("d", "c"), c("c", "b"), c("a", "")]), "dcba");
        // Unrelated commits and merges stay where git put them.
        assert_eq!(order(vec![c("m", "x y"), c("y", "r"), c("x", "r"), c("z", "gone"), c("r", "")]), "myxzr");
    }

    #[test]
    fn branch_folders_open_close_and_filter() {
        let b = |n: &str| repo::Branch { name: n.into(), ..Default::default() };
        let info = repo::Repo { branch: Some("main".into()), local: vec![b("feature/login"), b("feature/ui/tabs"), b("main"), b("dev")], remote: vec![b("origin/main")], ..Default::default() };
        let label = |v: &[Node]| v.iter().map(|n| match n { Node::Head(_) => "HEAD".into(), Node::Group { label, .. } => format!("[{label}]"), Node::Branch { label, .. } => label.clone() }).collect::<Vec<_>>();
        let all = nodes(&info, "", &HashSet::new(), true);
        assert_eq!(label(&all), ["HEAD", "[Local]", "main", "[feature]", "[ui]", "tabs", "login", "dev", "[Remote]", "[origin]", "main"]);
        let closed = HashSet::from(["Local/feature".to_string(), "Remote".into()]);
        assert_eq!(label(&nodes(&info, "", &closed, true)), ["HEAD", "[Local]", "main", "[feature]", "dev", "[Remote]"]);
        // A search looks inside closed folders.
        assert_eq!(label(&nodes(&info, "login", &closed, true)), ["[Local]", "[feature]", "login"]);
        assert_eq!(label(&nodes(&info, "ui", &closed, false)), ["[Local]", "feature/ui/tabs"]);
    }

    #[test]
    fn filters_find_commits_in_a_real_repository() {
        let d = tempfile::tempdir().unwrap();
        let g = |args: &[&str]| git(d.path(), args).unwrap();
        g(&["init", "-b", "main"]);
        for (who, file, msg) in [("An", "a.txt", "Fix totals [x]"), ("Binh", "b.txt", "Add login"), ("An", "a.txt", "fix typo")] {
            std::fs::write(d.path().join(file), msg).unwrap();
            g(&["add", "."]);
            g(&["-c", &format!("user.name={who}"), "-c", "user.email=t@example.com", "commit", "-m", msg]);
        }
        g(&["tag", "v1"]);
        let find = |f: Filter| load(d.path(), &f, 10).unwrap().into_iter().map(|c| c.subject).collect::<Vec<_>>();
        assert_eq!(find(Filter::default()), ["fix typo", "Add login", "Fix totals [x]"]);
        assert_eq!(find(Filter { text: "FIX".into(), ..Default::default() }).len(), 2);
        assert_eq!(find(Filter { text: "Fix".into(), case: true, ..Default::default() }), ["Fix totals [x]"]);
        assert_eq!(find(Filter { text: "totals [x]".into(), ..Default::default() }), ["Fix totals [x]"]);
        assert_eq!(find(Filter { text: "^(add|fix t)".into(), regex: true, ..Default::default() }).len(), 3);
        assert_eq!(find(Filter { user: "binh".into(), ..Default::default() }), ["Add login"]);
        assert_eq!(find(Filter { path: "b.txt".into(), ..Default::default() }), ["Add login"]);
        assert_eq!(find(Filter { branch: "refs/heads/main".into(), since: Some(DATES[0]), ..Default::default() }).len(), 3);
        let head = load(d.path(), &Filter::default(), 1).unwrap().remove(0);
        assert_eq!(head.refs, [Ref::local("main"), Ref::tag("v1")]);
        assert_eq!(find(Filter { text: head.hash[..9].into(), ..Default::default() }), ["fix typo"]);
    }

    /// The tool window on a real repository: list, details, branch filter, search and paging.
    #[cfg(windows)]
    #[test]
    fn log_window_filters_and_shows_details() {
        use crate::win::search::tests::{Bench, bench};
        let d = tempfile::tempdir().unwrap();
        let g = |args: &[&str]| git(d.path(), args).unwrap();
        g(&["init", "-b", "main"]);
        g(&["config", "user.name", "An"]);
        g(&["config", "user.email", "an@example.com"]);
        g(&["config", "commit.gpgsign", "false"]);
        for i in 0..4 {
            std::fs::create_dir_all(d.path().join("src")).unwrap();
            std::fs::write(d.path().join("src/a.txt"), format!("{i}\n")).unwrap();
            g(&["add", "."]);
            g(&["commit", "-m", &format!("change {i}\n\nBody {i}")]);
        }
        g(&["branch", "feature/old", "HEAD~2"]);
        let mut b = bench(d.path());
        b.until(|a| a.vcs_root.is_some());
        b.a.show_tool(Tool::Git);
        fn wait(b: &mut Bench, what: &str, f: impl Fn(&LogView) -> bool) {
            for _ in 0..4000 {
                b.poll();
                if b.a.panel(Tool::Git, |v: &mut LogView, _| v.log_rx.is_none() && v.detail_rx.is_none() && f(v)).unwrap() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let state = b.a.panel(Tool::Git, |v: &mut LogView, _| format!("{} commits, {:?} selected, {} files, {:?}, waiting {} {}", v.commits.len(), v.selected, v.files.len(), v.message, v.log_rx.is_some(), v.detail_rx.is_some()));
            panic!("timed out: {what}: {state:?} {:?}", b.a.status.as_ref().map(|s| &s.0));
        }
        let p = |id| Hit::Panel(Tool::Git, id);
        wait(&mut b, "log", |v| v.commits.len() == 4 && v.nodes.len() == 5);
        b.click(p(COMMITS + 1));
        wait(&mut b, "details", |v| v.files.len() == 1 && v.message.starts_with("change 2\n\nBody 2"));
        b.paint();
        // A click on a branch shows only its commits; the chip's cross removes the filter.
        let old = b.a.panel(Tool::Git, |v: &mut LogView, _| v.nodes.iter().position(|n| matches!(n, Node::Branch { label, .. } if label == "old"))).unwrap().unwrap();
        b.click(p(NODES + old as u32));
        wait(&mut b, "branch", |v| v.commits.len() == 2);
        b.click(p(CHIP_CLEAR));
        wait(&mut b, "all", |v| v.commits.len() == 4);
        // Search text, then its clear button.
        b.click(p(TEXT_FIELD));
        b.typed("change 3");
        wait(&mut b, "text", |v| v.commits.len() == 1);
        b.click(p(TEXT_CLEAR));
        wait(&mut b, "cleared", |v| v.commits.len() == 4);
        // Date and user menus apply their choice.
        b.click(p(CHIPS + 1));
        assert!(b.a.menu.is_some());
        b.a.menu = None;
        b.a.with_panel(Tool::Git, |v, a| v.action(a, M_USERS));
        wait(&mut b, "user", |v| v.filter.user == "An" && v.commits.len() == 4);
        // Folding, the pane and the details toggles.
        b.click(p(COLLAPSE));
        wait(&mut b, "collapsed", |v| v.nodes.len() == 2);
        b.click(p(PANE));
        b.click(p(DETAILS));
        b.paint();
        assert!(!b.a.hits.iter().any(|(_, h)| matches!(h, Hit::Panel(Tool::Git, id) if *id >= FILES)));
        b.key("down");
        b.key("down");
        wait(&mut b, "keys", |v| v.selected == Some(1));
        // The page grows near its end.
        b.a.panel(Tool::Git, |v: &mut LogView, a| {
            (v.limit, v.more) = (2, true);
            v.wheel(a, v.edges.0 + 5.0, 100.0, 3.0);
            assert_eq!(v.limit, 2 + PAGE);
        });
        for t in [1, 2, 0] {
            b.click(p(TABS + t));
            b.paint();
        }
    }
}
