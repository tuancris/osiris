//! The Commit tool window (OpenIDEA's `CommitView.tsx`): the Commit tab with its toolbar,
//! the change tree with inclusion check boxes, the commit message and the Commit buttons,
//! and the Stash tab. Git runs on worker threads; results come back through `poll`.

use super::dialogs::{CommitOptionsDialog, RollbackDialog, StashDialog};
use super::git::{self, CommitEntry, CommitOptions, Res, Stash};
use super::tree::{self, Change, Check, Group, Kind, NodeKind, RepoInfo, Tree};
use super::{ic, pal};
use crate::icons::{self, Icon};
use crate::win::{
    app::{App, Focus, Hit},
    diff::{DiffRequest, DiffSet, DiffSide, Rev, open_diff},
    gfx::{Align, Font, R},
    input::Mods,
    menu::{Action, MenuItem},
    panel::Panel,
    sys,
    tools::Tool,
    ui::TextField,
};
use std::{
    any::Any,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::mpsc,
    time::Instant,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const T: Tool = Tool::Commit;

// Hit ids.
const TAB_COMMIT: u32 = 1;
const TAB_STASH: u32 = 2;
const TB_REFRESH: u32 = 10;
const TB_ROLLBACK: u32 = 11;
const TB_STASH: u32 = 12;
const TB_UPDATE: u32 = 13;
const TB_VIEW: u32 = 14;
const TB_PREVIEW: u32 = 15;
const TB_LOCATE: u32 = 16;
const TB_EXPAND: u32 = 17;
const TB_COLLAPSE: u32 = 18;
const AMEND: u32 = 30;
const HISTORY: u32 = 31;
const AGENT: u32 = 32;
const MSG: u32 = 34;
const COMMIT: u32 = 35;
const PUSH: u32 = 36;
const GEAR: u32 = 37;
const SPLIT: u32 = 38;
const TREE_BG: u32 = 39;
const ST_REFRESH: u32 = 40;
const ST_ADD: u32 = 41;
const ST_APPLY: u32 = 42;
const ST_POP: u32 = 43;
const ST_DROP: u32 = 44;
const ST_SPLIT: u32 = 45;
const ST_BG: u32 = 46;
const ROW: u32 = 1000;
const CHECK: u32 = 100_000;
const ST_ROW: u32 = 200_000;
const ST_FILE: u32 = 300_000;
const PREVIEW_BG: u32 = 400_000;

// Menu actions (`Panel::action`).
const A_MORE: u32 = 499;
const A_GROUP_DIR: u32 = 500;
const A_GROUP_REPO: u32 = 501;
const A_UNVERSIONED: u32 = 502;
const A_DBL_FOLLOW: u32 = 503;
const A_DBL_DIFF: u32 = 504;
const A_DBL_SOURCE: u32 = 505;
const A_COMMIT_FILE: u32 = 510;
const A_ROLLBACK: u32 = 511;
const A_SHOW_DIFF: u32 = 512;
const A_JUMP: u32 = 513;
const A_COPY_PATH: u32 = 514;
const A_COPY_NAME: u32 = 515;
const A_ADD_VCS: u32 = 516;
const A_DELETE: u32 = 517;
const A_IGNORE_SHARED: u32 = 518;
const A_IGNORE_LOCAL: u32 = 519;
const A_STAGE: u32 = 520;
const A_UNSTAGE: u32 = 521;
const A_COPY_PATCH: u32 = 522;
const A_STASH_SEL: u32 = 523;
const A_ST_APPLY: u32 = 530;
const A_ST_POP: u32 = 531;
const A_ST_DROP: u32 = 532;
const A_ST_CLEAR: u32 = 533;
const A_HISTORY: u32 = 600;

const ROW_H: f32 = 24.0;
const ST_ROW_H: f32 = 22.0;
const TOOLBAR_H: f32 = 32.0;
const INSET: f32 = 12.0;

#[derive(Clone)]
pub struct RepoState {
    pub root: PathBuf,
    pub info: RepoInfo,
    pub has_commit: bool,
}

pub struct Snapshot {
    repos: Vec<RepoState>,
    changes: Vec<Change>,
    stashes: Vec<Stash>,
}

enum Msg {
    Status(Res<Snapshot>),
    /// A finished operation: (title, result → success message, refresh afterwards).
    Done(String, Res<String>),
    Committed { files: usize, subject: String, push: bool, result: Res<()>, pushed: Option<Res<String>> },
    Diff(Res<DiffSet>),
    StashFiles(String, Res<Vec<(char, String)>>),
    LastMessage(Res<String>),
    Agent(Res<String>),
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Split,
    StashSplit,
    Msg,
}

pub struct CommitView {
    stash_tab: bool,
    project: Option<PathBuf>,
    /// Files a menu wants committed, or rolled back, once the status is known.
    wanted: Option<(bool, Vec<PathBuf>)>,
    pub repos: Vec<RepoState>,
    pub changes: Vec<Change>,
    loaded: bool,
    error: Option<String>,
    pub checks: HashMap<String, Check>,
    tree: Tree,
    rows: Vec<(usize, usize)>,
    collapsed: HashSet<String>,
    selected: HashSet<String>,
    lead: Option<String>,
    scroll: f32,
    split: f32,
    message: TextField,
    msg_focus: bool,
    wrap: Vec<(usize, usize)>,
    amend: bool,
    saved_message: Option<String>,
    amend_message: Option<String>,
    pub opts: CommitOptions,
    history: Vec<String>,
    by_dir: bool,
    by_repo: bool,
    unversioned_separately: bool,
    dbl_click: Option<bool>,
    preview: bool,
    preview_text: Option<(String, Vec<String>)>,
    preview_scroll: f32,
    empty_error: bool,
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
    refreshing: bool,
    /// Files changed while a refresh was running: its result may miss them.
    stale: bool,
    /// How long the last refresh took.
    cost: std::time::Duration,
    busy: Option<String>,
    generating: bool,
    last_refresh: Option<Instant>,
    was_active: bool,
    dirty_docs: usize,
    drag: Option<Drag>,
    tree_r: R,
    msg_r: R,
    commit_r: R,
    tip: Option<(u32, Instant)>,
    menu_files: Vec<usize>,
    // Stash tab.
    stashes: Vec<Stash>,
    stash_sel: Option<usize>,
    stash_files: Vec<(char, String)>,
    stash_files_for: Option<String>,
    stash_file_sel: Option<usize>,
    stash_scroll: f32,
    stash_files_scroll: f32,
    stash_split: f32,
    stash_list_r: R,
}

pub fn create() -> CommitView {
    let (tx, rx) = mpsc::channel();
    let get = |k: &str, d: bool| crate::state::get(k).map(|v| v == "1").unwrap_or(d);
    let history = crate::state::get("vcs.commit.history").map(|s| s.split('\u{1e}').filter(|s| !s.is_empty()).map(str::to_owned).collect()).unwrap_or_default();
    CommitView {
        stash_tab: false,
        project: None,
        repos: vec![],
        changes: vec![],
        loaded: false,
        wanted: None,
        error: None,
        checks: HashMap::new(),
        tree: Tree::default(),
        rows: vec![],
        collapsed: crate::state::get("vcs.commit.collapsed").map(|s| s.split('\u{1e}').filter(|s| !s.is_empty()).map(str::to_owned).collect()).unwrap_or_default(),
        selected: HashSet::new(),
        lead: None,
        scroll: 0.0,
        split: crate::state::get("vcs.commit.split").and_then(|s| s.parse().ok()).unwrap_or(0.38),
        message: TextField::new("").multiline().placeholder("Commit Message"),
        msg_focus: false,
        wrap: vec![],
        amend: false,
        saved_message: None,
        amend_message: None,
        opts: CommitOptions::default(),
        history,
        by_dir: get("vcs.groupByDir", true),
        by_repo: get("vcs.groupByRepo", true),
        unversioned_separately: get("vcs.showUnversionedSeparately", true),
        dbl_click: crate::state::get("vcs.commit.doubleClickOpensDiff").and_then(|v| match v.as_str() {
            "1" => Some(true),
            "0" => Some(false),
            _ => None,
        }),
        preview: get("vcs.commitDiffPreview", false),
        preview_text: None,
        preview_scroll: 0.0,
        empty_error: false,
        tx,
        rx,
        refreshing: false,
        stale: false,
        cost: std::time::Duration::ZERO,
        busy: None,
        generating: false,
        last_refresh: None,
        was_active: true,
        dirty_docs: 0,
        drag: None,
        tree_r: R::default(),
        msg_r: R::default(),
        commit_r: R::default(),
        tip: None,
        menu_files: vec![],
        stashes: vec![],
        stash_sel: None,
        stash_files: vec![],
        stash_files_for: None,
        stash_file_sel: None,
        stash_scroll: 0.0,
        stash_files_scroll: 0.0,
        stash_split: 0.45,
        stash_list_r: R::default(),
    }
}

fn save_bool(k: &str, v: bool) {
    crate::state::set(k, if v { "1" } else { "0" });
}

fn rel_label(project: &Path, root: &Path) -> (String, String) {
    let p = git::norm(project);
    let r = git::norm(root);
    let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| root.to_string_lossy().into_owned());
    if r == p {
        (name, String::new())
    } else if let Some(rest) = r.strip_prefix(&format!("{p}/")) {
        // Keep the folder names' own case.
        let full = root.to_string_lossy().replace('\\', "/");
        let rel = full[full.len() - rest.len()..].to_string();
        (rel.clone(), rel)
    } else {
        (name, String::new())
    }
}

fn load(project: &Path) -> Res<Snapshot> {
    let roots = git::discover(project);
    let mut repos = Vec::new();
    let mut changes = Vec::new();
    let mut stashes = Vec::new();
    for (i, root) in roots.iter().enumerate() {
        let (branch, has_commit) = git::head(root);
        let (label, prefix) = rel_label(project, root);
        changes.extend(git::status(i, root, &roots)?);
        stashes.extend(git::stashes(i, root).unwrap_or_default());
        repos.push(RepoState { root: root.clone(), info: RepoInfo { label, prefix, branch: branch.unwrap_or_default() }, has_commit });
    }
    Ok(Snapshot { repos, changes, stashes })
}

/// A file's diff against HEAD (`unsaved`: the editor's text of a modified open file).
pub(super) fn change_diff(root: &Path, c: &Change, unsaved: Option<String>) -> Res<DiffRequest> {
    let kind = c.kind();
    let left = if matches!(kind, Some(Kind::Untracked) | Some(Kind::Added)) { String::new() } else { git::show(root, "HEAD", &c.path) };
    let right = match unsaved {
        Some(t) => t,
        None => match std::fs::read(root.join(&c.path)) {
            Ok(b) => String::from_utf8(b).map_err(|_| format!("{}: binary file", c.path))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.to_string()),
        },
    };
    if left.contains('\0') || right.contains('\0') {
        return Err(format!("{}: binary file", c.path));
    }
    Ok(DiffRequest {
        path: root.join(&c.path),
        left: DiffSide { title: "HEAD".into(), text: left },
        right: DiffSide { title: "Your version".into(), text: right },
        right_editable: true,
        revs: [Rev::at("HEAD", &root.join(&c.path)), Rev::worktree(&root.join(&c.path))],
    })
}

/// Files or Git metadata of the project changed: file colours, the branch and the change list
/// follow, whether or not the tool window is open.
pub fn files_changed(a: &mut App) {
    a.panel::<CommitView, _>(T, |p, a| {
        if p.busy.is_none() {
            p.refresh_after(a, p.cost.min(std::time::Duration::from_millis(300)));
        }
    });
}

impl CommitView {
    fn spawn(&mut self, a: &App, f: impl FnOnce() -> Msg + Send + 'static) {
        let tx = self.tx.clone();
        let notify = a.notify();
        std::thread::spawn(move || {
            let _ = tx.send(f());
            notify()
        });
    }

    pub fn refresh(&mut self, a: &App) {
        self.refresh_after(a, std::time::Duration::ZERO)
    }

    fn refresh_after(&mut self, a: &App, wait: std::time::Duration) {
        if self.refreshing {
            self.stale = true;
            return;
        }
        let Some(project) = a.project.clone() else { return };
        self.refreshing = true;
        self.last_refresh = Some(Instant::now());
        self.stale = false;
        self.spawn(a, move || {
            std::thread::sleep(wait);
            Msg::Status(load(&project))
        });
    }

    /// Runs a Git operation off the UI thread, then reports it and refreshes.
    pub fn op(&mut self, a: &App, title: &str, f: impl FnOnce() -> Res<String> + Send + 'static) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(title.into());
        let title = title.to_string();
        self.spawn(a, move || Msg::Done(title, f()));
    }

    fn rebuild(&mut self) {
        let infos: Vec<RepoInfo> = self.repos.iter().map(|r| r.info.clone()).collect();
        self.tree = Tree::build(&self.changes, &infos, self.by_dir, self.by_repo, self.unversioned_separately);
        self.rows = self.tree.rows(&self.collapsed);
        self.selected.retain(|k| self.tree.nodes.iter().any(|n| &n.key == k));
        if self.lead.as_ref().is_some_and(|k| !self.selected.contains(k)) {
            self.lead = None;
        }
    }

    fn reflow(&mut self) {
        self.rows = self.tree.rows(&self.collapsed);
        crate::state::set("vcs.commit.collapsed", &self.collapsed.iter().cloned().collect::<Vec<_>>().join("\u{1e}"));
    }

    fn included(&self) -> Vec<(usize, Check)> {
        tree::included(&self.changes, &self.checks)
    }

    fn can_amend(&self) -> bool {
        self.repos.get(self.primary()).is_some_and(|r| r.has_commit)
    }

    fn can_commit(&self) -> bool {
        !self.repos.is_empty() && self.busy.is_none() && (self.amend || !self.included().is_empty())
    }

    /// Changes under the selected nodes, in tree order.
    fn selected_files(&self) -> Vec<usize> {
        let mut out = Vec::new();
        for &(n, _) in &self.rows {
            if self.selected.contains(&self.tree.nodes[n].key) {
                for &f in &self.tree.nodes[n].files {
                    if !out.contains(&f) {
                        out.push(f);
                    }
                }
            }
        }
        out
    }

    fn root(&self, c: &Change) -> PathBuf {
        self.repos[c.repo].root.clone()
    }

    fn abs(&self, c: &Change) -> PathBuf {
        self.repos[c.repo].root.join(&c.path)
    }

    fn lead_row(&self) -> Option<usize> {
        let k = self.lead.as_ref()?;
        self.rows.iter().position(|&(n, _)| &self.tree.nodes[n].key == k)
    }

    fn select_row(&mut self, i: usize, extend: bool, toggle: bool) {
        let Some(&(n, _)) = self.rows.get(i) else { return };
        let key = self.tree.nodes[n].key.clone();
        if extend && let Some(l) = self.lead_row() {
            let (a0, b0) = if l < i { (l, i) } else { (i, l) };
            for k in a0..=b0 {
                self.selected.insert(self.tree.nodes[self.rows[k].0].key.clone());
            }
        } else if toggle {
            if !self.selected.remove(&key) {
                self.selected.insert(key.clone());
            }
        } else {
            self.selected.clear();
            self.selected.insert(key.clone());
        }
        self.lead = Some(key);
        self.scroll_to(i);
    }

    fn scroll_to(&mut self, i: usize) {
        let y = i as f32 * ROW_H;
        let h = self.tree_r.h.max(ROW_H);
        if y < self.scroll {
            self.scroll = y;
        } else if y + ROW_H > self.scroll + h {
            self.scroll = y + ROW_H - h;
        }
    }

    fn toggle_nodes(&mut self, nodes: &[usize]) {
        let mut files = Vec::new();
        for &n in nodes {
            for &f in &self.tree.nodes[n].files {
                if !files.contains(&f) {
                    files.push(f);
                }
            }
        }
        tree::toggle(&files, &self.changes, &mut self.checks);
    }

    // ------------------------------------------------------------ actions

    fn open_change(&mut self, a: &mut App, idx: usize, force_diff: bool) {
        let opens_diff = force_diff || self.dbl_click.unwrap_or(true);
        let c = self.changes[idx].clone();
        if !opens_diff {
            if c.kind() != Some(Kind::Deleted) {
                let p = self.abs(&c);
                a.open_file(&p);
            }
            return;
        }
        // The diff steps through the other files of the same group (F7), as IDEA's.
        let group: Vec<usize> = self.rows.iter().filter_map(|&(n, _)| match self.tree.nodes[n].kind {
            NodeKind::File(i) if self.changes[i].group() == c.group() => Some(i),
            _ => None,
        }).collect();
        let pos = group.iter().position(|&i| i == idx).unwrap_or(0);
        let lo = pos.saturating_sub(25);
        let set: Vec<usize> = group[lo..(lo + 50).min(group.len())].to_vec();
        let selected = set.iter().position(|&i| i == idx).unwrap_or(0);
        let jobs: Vec<(PathBuf, Change, Option<String>)> = set
            .iter()
            .map(|&i| {
                let ch = self.changes[i].clone();
                let abs = self.abs(&ch);
                let unsaved = a.docs.iter().find(|d| d.doc.dirty() && d.doc.path.as_ref().is_some_and(|p| git::norm(p) == git::norm(&abs))).map(|d| d.doc.rope.to_string());
                (self.root(&ch), ch, unsaved)
            })
            .collect();
        self.spawn(a, move || {
            let mut files = Vec::new();
            let mut sel = 0;
            for (k, (root, ch, unsaved)) in jobs.into_iter().enumerate() {
                match change_diff(&root, &ch, unsaved) {
                    Ok(d) => {
                        if k == selected {
                            sel = files.len();
                        }
                        files.push(d)
                    }
                    Err(e) if k == selected => return Msg::Diff(Err(e)),
                    Err(_) => {}
                }
            }
            Msg::Diff(Ok(DiffSet { title: "Commit".into(), files, selected: sel }))
        });
    }

    fn rollback(&mut self, a: &mut App, from_selection: bool) {
        let sel = if from_selection { self.selected_files() } else { vec![] };
        let pick = |v: &[usize]| -> Vec<usize> { v.iter().copied().filter(|&i| matches!(self.changes[i].group(), Some(Group::Changes | Group::Conflicts))).collect() };
        let mut files = pick(&sel);
        if files.is_empty() {
            files = pick(&self.included().iter().map(|x| x.0).collect::<Vec<_>>());
        }
        if files.is_empty() {
            a.notice("No changes to roll back", "", 0, vec![]);
            return;
        }
        let items: Vec<(Change, String)> = files.iter().map(|&i| (self.changes[i].clone(), self.repos[self.changes[i].repo].info.prefix.clone())).collect();
        a.open_dialog(Box::new(RollbackDialog::new(items)));
    }

    /// Commit File… and Rollback… of a file menu, for files and folders.
    pub fn for_files(&mut self, a: &mut App, rollback: bool, paths: Vec<PathBuf>) {
        a.save_all();
        self.wanted = Some((rollback, paths));
        self.refresh(a);
    }

    fn take_files(&mut self, a: &mut App, rollback: bool, paths: &[PathBuf]) {
        let own: Vec<usize> = (0..self.changes.len()).filter(|&i| paths.iter().any(|p| self.abs(&self.changes[i]).starts_with(p))).collect();
        if rollback {
            let files: Vec<(Change, String)> = own
                .iter()
                .map(|&i| &self.changes[i])
                .filter(|c| matches!(c.group(), Some(Group::Changes | Group::Conflicts)))
                .map(|c| (c.clone(), self.repos[c.repo].info.prefix.clone()))
                .collect();
            if files.is_empty() {
                return a.notice("No changes to roll back", "", 0, vec![]);
            }
            return a.open_dialog(Box::new(RollbackDialog::new(files)));
        }
        if own.is_empty() {
            return a.notice("No changes to commit", "The selected files have not changed.", 0, vec![]);
        }
        for i in 0..self.changes.len() {
            self.checks.insert(self.changes[i].id(), if own.contains(&i) { Check::All } else { Check::None });
        }
    }

    /// Called by the Rollback dialog.
    pub fn do_rollback(&mut self, a: &mut App, files: Vec<Change>, delete_added: bool) {
        a.save_all();
        let roots: Vec<PathBuf> = self.repos.iter().map(|r| r.root.clone()).collect();
        let n = files.len();
        self.op(a, "Rollback", move || {
            for (r, root) in roots.iter().enumerate() {
                let own: Vec<&Change> = files.iter().filter(|c| c.repo == r).collect();
                if !own.is_empty() {
                    git::rollback(root, &own, delete_added)?;
                }
            }
            Ok(if n == 1 { "Rolled back 1 file".into() } else { format!("Rolled back {n} files") })
        });
    }

    fn commit(&mut self, a: &mut App, push: bool) {
        if self.busy.is_some() {
            return;
        }
        if self.message.text.trim().is_empty() {
            self.empty_error = true;
            self.msg_focus = true;
            a.focus = Focus::Panel(T);
            return;
        }
        if !self.can_commit() {
            return;
        }
        a.save_all();
        let inc = self.included();
        let mut per_repo: Vec<(PathBuf, Vec<(String, Check)>)> = Vec::new();
        for (r, repo) in self.repos.iter().enumerate() {
            let own: Vec<(String, Check)> = inc.iter().filter(|(i, _)| self.changes[*i].repo == r).map(|(i, k)| (self.changes[*i].path.clone(), *k)).collect();
            if !own.is_empty() || (self.amend && inc.is_empty() && r == self.primary()) {
                per_repo.push((repo.root.clone(), own));
            }
        }
        let msg = self.message.text.clone();
        let amend = self.amend;
        let opts = self.opts.clone();
        let files = inc.len();
        let subject = msg.lines().next().unwrap_or_default().to_string();
        self.busy = Some(if push { "Committing and pushing…" } else { "Committing…" }.into());
        self.remember(&msg);
        self.spawn(a, move || {
            let mut result = Ok(());
            for (root, own) in &per_repo {
                let entries: Vec<CommitEntry> = own.iter().map(|(p, k)| CommitEntry { path: p, check: *k }).collect();
                if let Err(e) = git::commit(root, &msg, amend, &entries, &opts) {
                    result = Err(e);
                    break;
                }
            }
            let pushed = (push && result.is_ok()).then(|| {
                let mut out = Vec::new();
                for (root, _) in &per_repo {
                    out.push(git::push(root)?);
                }
                Ok(out.join("\n"))
            });
            Msg::Committed { files, subject, push, result, pushed }
        });
    }

    fn primary(&self) -> usize {
        self.repos.iter().position(|r| r.info.prefix.is_empty()).unwrap_or(0)
    }

    fn remember(&mut self, msg: &str) {
        let m = msg.trim_end().to_string();
        self.history.retain(|h| h != &m);
        self.history.insert(0, m);
        self.history.truncate(20);
        crate::state::set("vcs.commit.history", &self.history.join("\u{1e}"));
    }

    fn set_amend(&mut self, a: &mut App, on: bool) {
        self.amend = on;
        if on {
            self.saved_message = Some(self.message.text.clone());
            let Some(repo) = self.repos.get(self.primary()) else { return };
            let root = repo.root.clone();
            self.spawn(a, move || Msg::LastMessage(git::last_message(&root)));
        } else {
            if self.amend_message.as_deref() == Some(self.message.text.as_str())
                && let Some(s) = self.saved_message.take()
            {
                self.message.set(s);
            }
            self.amend_message = None;
        }
    }

    fn stash_silently(&mut self, a: &mut App) {
        let inc = self.included();
        if inc.is_empty() {
            a.notice("No changes to stash", "", 0, vec![]);
            return;
        }
        a.save_all();
        let roots: Vec<PathBuf> = self.repos.iter().map(|r| r.root.clone()).collect();
        let files: Vec<(usize, String, bool)> = inc.iter().map(|(i, _)| (self.changes[*i].repo, self.changes[*i].path.clone(), self.changes[*i].kind() == Some(Kind::Untracked))).collect();
        self.op(a, "Stash", move || {
            for (r, root) in roots.iter().enumerate() {
                let own: Vec<&str> = files.iter().filter(|f| f.0 == r).map(|f| f.1.as_str()).collect();
                if own.is_empty() {
                    continue;
                }
                let untracked = files.iter().any(|f| f.0 == r && f.2);
                git::stash_push(root, "", false, untracked, &own)?;
            }
            Ok("Changes stashed".into())
        });
    }

    fn update_project(&mut self, a: &mut App) {
        a.save_all();
        let roots: Vec<PathBuf> = self.repos.iter().map(|r| r.root.clone()).collect();
        self.op(a, "Update Project", move || {
            let mut updated = 0;
            for root in &roots {
                let out = git::update(root)?;
                if !out.is_empty() && !out.contains("Already up to date") {
                    updated += 1;
                }
            }
            Ok(if updated == 0 { "All files are up-to-date".into() } else { "Project updated".into() })
        });
    }

    fn locate(&mut self, a: &mut App) {
        let Some(path) = a.doc().and_then(|d| d.doc.path.clone()) else { return };
        let target = git::norm(&path);
        let Some(idx) = self.changes.iter().position(|c| git::norm(&self.abs(c)) == target) else { return };
        let Some(n) = self.tree.nodes.iter().position(|n| n.kind == NodeKind::File(idx)) else { return };
        // Expand the ancestors.
        let mut parents: HashMap<usize, usize> = HashMap::new();
        for (p, node) in self.tree.nodes.iter().enumerate() {
            for &c in &node.children {
                parents.insert(c, p);
            }
        }
        let mut cur = n;
        while let Some(&p) = parents.get(&cur) {
            self.collapsed.remove(&self.tree.nodes[p].key);
            cur = p;
        }
        self.reflow();
        if let Some(i) = self.rows.iter().position(|&(k, _)| k == n) {
            self.select_row(i, false, false);
        }
    }

    fn paths_of(&self, files: &[usize]) -> Vec<(PathBuf, Vec<String>)> {
        let mut out: Vec<(PathBuf, Vec<String>)> = Vec::new();
        for &i in files {
            let c = &self.changes[i];
            let root = self.root(c);
            match out.iter_mut().find(|(r, _)| *r == root) {
                Some((_, v)) => v.push(c.path.clone()),
                None => out.push((root, vec![c.path.clone()])),
            }
        }
        out
    }

    fn generate_message(&mut self, a: &mut App) {
        if self.generating {
            return;
        }
        let inc = self.included();
        let files: Vec<usize> = if inc.is_empty() { (0..self.changes.len()).collect() } else { inc.iter().map(|x| x.0).collect() };
        let groups = self.paths_of(&files);
        let recent_root = self.repos.get(self.primary()).map(|r| r.root.clone());
        self.generating = true;
        self.spawn(a, move || {
            let mut patch = String::new();
            for (root, paths) in &groups {
                let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
                patch.push_str(&git::patch_of(root, &refs));
            }
            let recent = recent_root.and_then(|r| git::git(&r, &["log", "-5", "--format=%s"]).ok()).unwrap_or_default();
            Msg::Agent(super::agent::commit_message(&patch, &recent))
        });
    }

    // ------------------------------------------------------------ menus

    fn view_menu(&self) -> Vec<MenuItem> {
        let p = |id| Action::Panel(T, id);
        let mut v = vec![MenuItem::new("Group By", Action::None).enabled(false), MenuItem::new("Directory", p(A_GROUP_DIR)).checked(self.by_dir)];
        if self.repos.len() > 1 {
            v.push(MenuItem::new("Repository", p(A_GROUP_REPO)).checked(self.by_repo));
        }
        v.push(MenuItem::sep());
        v.push(MenuItem::new("Show Unversioned Files Separately", p(A_UNVERSIONED)).checked(self.unversioned_separately));
        v.push(MenuItem::sep());
        v.push(MenuItem::sub(
            "Show on Double-Click",
            vec![
                MenuItem::new("Follow the Interface", p(A_DBL_FOLLOW)).checked(self.dbl_click.is_none()),
                MenuItem::sep(),
                MenuItem::new("Diff", p(A_DBL_DIFF)).checked(self.dbl_click == Some(true)),
                MenuItem::new("Source", p(A_DBL_SOURCE)).checked(self.dbl_click == Some(false)),
            ],
        ));
        v
    }

    fn node_menu(&mut self, files: Vec<usize>, group_node: bool) -> Vec<MenuItem> {
        let p = |id| Action::Panel(T, id);
        let changes: Vec<&Change> = files.iter().map(|&i| &self.changes[i]).collect();
        let rollbackable = changes.iter().any(|c| matches!(c.group(), Some(Group::Changes | Group::Conflicts)));
        let untracked = changes.iter().any(|c| c.kind() == Some(Kind::Untracked));
        let unstaged = changes.iter().any(|c| c.y != ' ');
        let staged = changes.iter().any(|c| c.x != ' ' && c.x != '?');
        let deletable = !changes.is_empty() && changes.iter().all(|c| c.kind() != Some(Kind::Deleted));
        let single = files.len() == 1 && !group_node;
        let any = !files.is_empty();
        let mut v = Vec::new();
        if group_node {
            v.push(MenuItem::new("Commit…", p(A_COMMIT_FILE)).enabled(any));
            v.push(MenuItem::sep());
        } else {
            v.push(MenuItem::new("Commit File…", p(A_COMMIT_FILE)).icon(ic::COMMIT).enabled(changes.iter().any(|c| c.group() == Some(Group::Changes))));
        }
        if rollbackable {
            v.push(MenuItem::new("Rollback…", p(A_ROLLBACK)).icon(ic::UNDO).key("Ctrl+Alt+Z"));
        }
        v.push(MenuItem::sep());
        if !group_node {
            v.push(MenuItem::new("Show Diff", p(A_SHOW_DIFF)).icon(ic::DIFF).key("Ctrl+D").enabled(any));
            v.push(MenuItem::new("Jump to Source", p(A_JUMP)).icon(ic::EXTERNAL).key("F4").enabled(single && changes[0].kind() != Some(Kind::Deleted)));
            v.push(MenuItem::new("Copy Path", p(A_COPY_PATH)).icon(icons::COPY).key("Ctrl+Shift+C"));
            v.push(MenuItem::new("Copy File Name", p(A_COPY_NAME)).icon(icons::COPY).key("Ctrl+C"));
            v.push(MenuItem::sep());
            if untracked {
                v.push(MenuItem::new("Add to VCS", p(A_ADD_VCS)).icon(icons::ADD).key("Ctrl+Alt+A"));
            }
            if deletable {
                v.push(MenuItem::new("Delete…", p(A_DELETE)).icon(icons::DELETE).key("Delete"));
            }
            if untracked {
                v.push(MenuItem::sub("Add to .gitignore", vec![MenuItem::new(".gitignore", p(A_IGNORE_SHARED)), MenuItem::new(".git/info/exclude", p(A_IGNORE_LOCAL))]));
            }
        }
        v.push(MenuItem::new("Stage", p(A_STAGE)).icon(icons::ADD).enabled(unstaged));
        v.push(MenuItem::new("Unstage", p(A_UNSTAGE)).icon(icons::REMOVE).enabled(staged));
        v.push(MenuItem::sep());
        v.push(MenuItem::new("Copy as Patch", p(A_COPY_PATCH)).icon(ic::PATCH).enabled(any));
        v.push(MenuItem::new("Stash Selected Files…", p(A_STASH_SEL)).icon(ic::STASH).enabled(any));
        self.menu_files = files;
        v
    }

    fn stash_menu(&self) -> Vec<MenuItem> {
        let p = |id| Action::Panel(T, id);
        vec![
            MenuItem::new("Apply Stash", p(A_ST_APPLY)).icon(icons::CHECKED),
            MenuItem::new("Pop Stash", p(A_ST_POP)).icon(ic::UNDO),
            MenuItem::sep(),
            MenuItem::new("Drop Stash", p(A_ST_DROP)).icon(icons::DELETE),
            MenuItem::new("Clear Stashes", p(A_ST_CLEAR)),
        ]
    }

    fn files_action(&mut self, a: &mut App, id: u32) {
        let files = std::mem::take(&mut self.menu_files);
        let groups = self.paths_of(&files);
        match id {
            A_COMMIT_FILE => {
                for (i, c) in self.changes.iter().enumerate() {
                    self.checks.insert(c.id(), if files.contains(&i) { Check::All } else { Check::None });
                }
                self.msg_focus = true;
                a.focus = Focus::Panel(T);
            }
            A_ROLLBACK => self.rollback(a, true),
            A_SHOW_DIFF => {
                if let Some(&f) = files.first() {
                    self.open_change(a, f, true)
                }
            }
            A_JUMP => {
                if let Some(&f) = files.first() {
                    let p = self.abs(&self.changes[f]);
                    a.open_file(&p)
                }
            }
            A_COPY_PATH | A_COPY_NAME => {
                let text: Vec<String> = files.iter().map(|&i| if id == A_COPY_NAME { self.changes[i].name().to_string() } else { self.abs(&self.changes[i]).to_string_lossy().into_owned() }).collect();
                sys::clipboard_set(a.hwnd, &text.join("\n"));
            }
            A_ADD_VCS | A_STAGE => self.op(a, if id == A_STAGE { "Stage" } else { "Add to VCS" }, move || {
                for (root, paths) in &groups {
                    let mut args = vec!["add", "-A", "--"];
                    args.extend(paths.iter().map(String::as_str));
                    git::git(root, &args)?;
                }
                Ok(String::new())
            }),
            A_UNSTAGE => self.op(a, "Unstage", move || {
                for (root, paths) in &groups {
                    let head = git::git(root, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_ok();
                    let mut args = if head { vec!["reset", "-q", "HEAD", "--"] } else { vec!["rm", "--cached", "-q", "-r", "--"] };
                    args.extend(paths.iter().map(String::as_str));
                    git::git(root, &args)?;
                }
                Ok(String::new())
            }),
            A_DELETE => {
                let abs: Vec<PathBuf> = files.iter().map(|&i| self.abs(&self.changes[i])).collect();
                let text = if abs.len() == 1 { format!("Delete \"{}\"?", abs[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()) } else { format!("Delete {} files?", abs.len()) };
                a.open_dialog(Box::new(crate::win::dialogs::ConfirmDialog::new("Delete", &text, "Delete", move |a| {
                    for p in &abs {
                        let _ = std::fs::remove_file(p);
                    }
                    a.with_panel(T, |p, a| {
                        if let Some(v) = p.as_any().downcast_mut::<CommitView>() {
                            v.refresh(a)
                        }
                    });
                })));
            }
            A_IGNORE_SHARED | A_IGNORE_LOCAL => self.op(a, "Ignore", move || {
                for (root, paths) in &groups {
                    let file = if id == A_IGNORE_SHARED {
                        root.join(".gitignore")
                    } else {
                        let p = git::git(root, &["rev-parse", "--git-path", "info/exclude"])?;
                        let p = PathBuf::from(p.trim());
                        if p.is_absolute() { p } else { root.join(p) }
                    };
                    let mut text = std::fs::read_to_string(&file).unwrap_or_default();
                    if !text.is_empty() && !text.ends_with('\n') {
                        text.push('\n');
                    }
                    for p in paths {
                        text.push_str(&format!("/{p}\n"));
                    }
                    if let Some(d) = file.parent() {
                        let _ = std::fs::create_dir_all(d);
                    }
                    std::fs::write(&file, text).map_err(|e| e.to_string())?;
                }
                Ok(String::new())
            }),
            A_COPY_PATCH => {
                let mut patch = String::new();
                for (root, paths) in &groups {
                    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
                    patch.push_str(&git::patch_of(root, &refs));
                }
                sys::clipboard_set(a.hwnd, &patch);
                a.flash("Patch copied to the clipboard");
            }
            A_STASH_SEL => {
                let repo = files.first().map(|&i| self.changes[i].repo).unwrap_or(0);
                let paths: Vec<String> = files.iter().filter(|&&i| self.changes[i].repo == repo).map(|&i| self.changes[i].path.clone()).collect();
                self.open_stash_dialog(a, repo, paths);
            }
            _ => {}
        }
    }

    fn open_stash_dialog(&mut self, a: &mut App, repo: usize, paths: Vec<String>) {
        let Some(r) = self.repos.get(repo) else { return };
        a.open_dialog(Box::new(StashDialog::new(repo, r.info.branch.clone(), paths)));
    }

    /// Called by the Stash dialog.
    pub fn do_stash(&mut self, a: &mut App, repo: usize, message: String, keep_index: bool, untracked: bool, paths: Vec<String>) {
        let Some(root) = self.repos.get(repo).map(|r| r.root.clone()) else { return };
        a.save_all();
        self.op(a, "Stash changes", move || {
            let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
            git::stash_push(&root, &message, keep_index, untracked, &refs)?;
            Ok("Changes stashed".into())
        });
    }

    fn current_stash(&self) -> Option<Stash> {
        self.stash_sel.and_then(|i| self.stashes.get(i)).cloned()
    }

    fn apply_stash(&mut self, a: &mut App, pop: bool) {
        let Some(s) = self.current_stash() else { return };
        let root = self.repos[s.repo].root.clone();
        a.save_all();
        let r = format!("stash@{{{}}}", s.index);
        self.op(a, if pop { "Pop Stash" } else { "Apply Stash" }, move || {
            git::stash_apply(&root, s.index, pop)?;
            Ok(if pop { format!("Unstashed {r}") } else { format!("Applied {r}") })
        });
    }

    fn drop_stash(&mut self, a: &mut App) {
        let Some(s) = self.current_stash() else { return };
        let r = format!("stash@{{{}}}", s.index);
        let text = if s.message.is_empty() { format!("Drop {r}? This cannot be undone.") } else { format!("Drop {r} “{}”?\nThis cannot be undone.", s.message) };
        a.open_dialog(Box::new(crate::win::dialogs::ConfirmDialog::new("Drop Stash", &text, "Drop", move |a| {
            a.with_panel(T, |p, a| {
                if let Some(v) = p.as_any().downcast_mut::<CommitView>()
                    && let Some(root) = v.repos.get(s.repo).map(|r| r.root.clone())
                {
                    v.op(a, "Drop Stash", move || {
                        git::stash_drop(&root, s.index)?;
                        Ok(format!("Dropped {r}"))
                    });
                }
            });
        })));
    }

    fn clear_stashes(&mut self, a: &mut App) {
        let repo = self.current_stash().map(|s| s.repo).unwrap_or(self.primary());
        let Some(r) = self.repos.get(repo) else { return };
        let root = r.root.clone();
        let text = if self.repos.len() > 1 { format!("Clear all stashes in {}? This cannot be undone.", r.info.label) } else { "Clear all stashes in this repository? This cannot be undone.".into() };
        a.open_dialog(Box::new(crate::win::dialogs::ConfirmDialog::new("Clear Stashes", &text, "Clear", move |a| {
            a.with_panel(T, |p, a| {
                if let Some(v) = p.as_any().downcast_mut::<CommitView>() {
                    v.op(a, "Clear Stashes", move || {
                        git::git(&root, &["stash", "clear"])?;
                        Ok("Stashes cleared".into())
                    });
                }
            });
        })));
    }

    fn select_stash(&mut self, a: &mut App, i: usize) {
        self.stash_sel = Some(i);
        let Some(s) = self.stashes.get(i).cloned() else { return };
        if self.stash_files_for.as_deref() == Some(s.id.as_str()) {
            return;
        }
        self.stash_files_for = Some(s.id.clone());
        self.stash_files.clear();
        self.stash_file_sel = None;
        let root = self.repos[s.repo].root.clone();
        self.spawn(a, move || Msg::StashFiles(s.id.clone(), git::stash_files(&root, &s)));
    }

    fn open_stash_file(&mut self, a: &mut App, i: usize) {
        let (Some(s), Some((st, path))) = (self.current_stash(), self.stash_files.get(i).cloned()) else { return };
        let root = self.repos[s.repo].root.clone();
        self.spawn(a, move || {
            let base = format!("{}^1", s.id);
            let left = if st == '?' || st == 'A' { String::new() } else { git::show(&root, &base, &path) };
            let rev = if st == '?' { format!("{}^3", s.id) } else { s.id.clone() };
            let right = if st == 'D' { String::new() } else { git::show(&root, &rev, &path) };
            Msg::Diff(Ok(DiffSet {
                title: format!("stash@{{{}}}", s.index),
                files: vec![DiffRequest {
                    path: root.join(&path),
                    left: DiffSide { title: "Base".into(), text: left },
                    right: DiffSide { title: format!("stash@{{{}}}", s.index), text: right },
                    right_editable: false, revs: Default::default(),
                }],
                selected: 0,
            }))
        });
    }

    fn load_preview(&mut self, a: &mut App) {
        if !self.preview {
            return;
        }
        let files = self.selected_files();
        let Some(&f) = files.first().filter(|_| files.len() == 1) else {
            self.preview_text = None;
            return;
        };
        let c = self.changes[f].clone();
        let key = c.id();
        if self.preview_text.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let root = self.root(&c);
        self.preview_text = Some((key.clone(), vec!["Loading…".into()]));
        self.preview_scroll = 0.0;
        self.spawn(a, move || {
            let patch = git::patch_of(&root, &[c.path.as_str()]);
            Msg::Done(format!("\u{1}preview\u{1}{key}"), Ok(patch))
        });
    }
}

// ------------------------------------------------------------------ painting

impl CommitView {
    fn icon_button(&mut self, a: &mut App, x: f32, y: f32, icon: Icon, id: u32, enabled: bool, pressed: bool) {
        let t = a.theme;
        let r = R::new(x, y, 20.0, 20.0);
        let h = Hit::Panel(T, id);
        if pressed {
            a.gfx.fill_round(r, 4.0, if t.dark { 0x2e4d89ff } else { 0xd0dffeff });
        } else if enabled && a.hover_is(h) {
            a.gfx.fill_round(r, 4.0, if a.pressed == Some(h) { t.toolbar_pressed } else { t.toolbar_hover });
        }
        a.gfx.icon(icon, t.dark, x + 2.0, y + 2.0, 16.0);
        if !enabled {
            a.gfx.fill(r.inset(1.0, 1.0), (t.island & 0xffffff00) | 0x99);
        }
        // Disabled buttons still own their rectangle so their tooltip shows.
        a.push_hit(r, h);
    }

    fn checkbox(a: &mut App, x: f32, y: f32, on: bool, mixed: bool, size: f32) {
        let t = a.theme;
        let p = pal(t.dark);
        let r = R::new(x, y, size, size);
        if on || mixed {
            a.gfx.fill_round(r, 3.0, t.accent);
            let ic = if mixed { ic::MINUS_WHITE } else { ic::CHECK_WHITE };
            let s = if size >= 16.0 { 12.0 } else { 10.0 };
            a.gfx.icon(ic, false, x + (size - s) / 2.0, y + (size - s) / 2.0, s);
        } else {
            a.gfx.fill_round(r, 3.0, p.checkbox_bg);
            a.gfx.stroke_round(r, 3.0, p.control_off, 1.0);
        }
    }

    fn header_tab(a: &mut App, x: f32, cy: f32, label: &str, count: usize, selected: bool, focused: bool, id: u32) -> f32 {
        let t = a.theme;
        let p = pal(t.dark);
        let lw = a.gfx.measure(label, Font::Ui13);
        let cs = if count > 0 { count.to_string() } else { String::new() };
        let cw = if count > 0 { a.gfx.measure(&cs, Font::Ui11) + 6.0 } else { 0.0 };
        let r = R::new(x, cy - 11.0, lw + cw + 20.0, 22.0);
        let h = Hit::Panel(T, id);
        if selected {
            let (bg, border) = match (t.dark, focused) {
                (true, true) => (0x233558ff, 0x2e4d89ff),
                (true, false) => (0x26282cff, 0x40434aff),
                (false, true) => (0xe3ebfeff, 0xa7c5ffff),
                (false, false) => (0xe9eaeeff, 0xd1d3d9ff),
            };
            a.gfx.fill_round(r, 6.0, bg);
            a.gfx.stroke_round(r, 6.0, border, 1.0);
        } else if a.hover_is(h) {
            a.gfx.fill_round(r, 6.0, t.toolbar_hover);
        }
        a.gfx.text(label, R::new(r.x + 10.0, r.y, lw + 2.0, r.h), Font::Ui13, t.fg_strong, Align::Left);
        if count > 0 {
            a.gfx.text(&cs, R::new(r.x + 10.0 + lw + 6.0, r.y, cw, r.h), Font::Ui11, p.subtle, Align::Left);
        }
        a.push_hit(r, h);
        r.w
    }

    fn tooltip(&mut self, a: &mut App, b: R) {
        let Some(Hit::Panel(Tool::Commit, id)) = a.hover else {
            self.tip = None;
            return;
        };
        let label = match id {
            TB_REFRESH | ST_REFRESH => "Refresh",
            TB_ROLLBACK => "Rollback…  Ctrl+Alt+Z",
            TB_STASH => "Stash Silently",
            TB_UPDATE => "Update Project…  Ctrl+T",
            TB_VIEW => "View Options",
            TB_PREVIEW => "Preview Diff",
            TB_LOCATE => "Select Opened File",
            TB_EXPAND => "Expand All  Ctrl+NumPad +",
            TB_COLLAPSE => "Collapse All  Ctrl+NumPad -",
            HISTORY => "Commit Message History  Ctrl+M",
            AGENT => "Generate Commit Message with Agent",
            GEAR => "Commit Options",
            COMMIT => "Ctrl+Enter",
            PUSH => "Ctrl+Alt+Enter",
            ST_ADD => "Stash Changes…",
            ST_APPLY => "Apply Stash",
            ST_POP => "Pop Stash (Apply and Drop)",
            ST_DROP => "Drop Stash",
            ROW..CHECK => match self.rows.get((id - ROW) as usize).map(|r| &self.tree.nodes[r.0].kind) {
                Some(NodeKind::File(f)) => self.changes[*f].kind().map(Kind::label).unwrap_or(""),
                _ => "",
            },
            _ => "",
        };
        let label = &*crate::win::settings::shortcut_text(label);
        if label.is_empty() {
            self.tip = None;
            return;
        }
        match self.tip {
            Some((k, _)) if k == id => {}
            _ => {
                self.tip = Some((id, Instant::now()));
                return;
            }
        }
        if self.tip.is_some_and(|(_, at)| at.elapsed().as_millis() < 600) {
            return;
        }
        let mut r0 = a.hit_rect(Hit::Panel(T, id));
        if (ROW..CHECK).contains(&id) {
            // Under the pointer, as a label tooltip.
            r0 = R::new(a.mouse.0, r0.y, 0.0, r0.h);
        }
        let t = a.theme;
        let w = a.gfx.measure(label, Font::Ui12) + 16.0;
        let x = r0.x.min(b.r() - w - 4.0).max(b.x + 2.0);
        let y = if r0.b() + 30.0 > b.b() { r0.y - 30.0 } else { r0.b() + 4.0 };
        let r = R::new(x, y, w, 26.0);
        a.gfx.fill_round(r, 6.0, t.tooltip);
        a.gfx.stroke_round(r, 6.0, t.border_popup, 1.0);
        a.gfx.text(label, R::new(r.x + 8.0, r.y, r.w - 12.0, r.h), Font::Ui12, t.fg_strong, Align::Left);
    }

    fn paint_commit(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let p = pal(t.dark);
        let focused = a.focus == Focus::Panel(T);
        // Toolbar.
        let y = b.y + 6.0;
        let mut x = b.x + 6.0;
        let busy = self.busy.is_some();
        let sel_rollback = !self.changes.is_empty() && !busy;
        let buttons: [(Icon, u32, bool, bool); 6] = [
            (icons::REFRESH, TB_REFRESH, true, false),
            (ic::UNDO, TB_ROLLBACK, sel_rollback, false),
            (ic::STASH, TB_STASH, !busy && !self.included().is_empty(), false),
            (ic::UPDATE, TB_UPDATE, !busy && !self.repos.is_empty(), false),
            (ic::EYE, TB_VIEW, true, false),
            (ic::PREVIEW, TB_PREVIEW, true, self.preview),
        ];
        for (icon, id, en, pressed) in buttons {
            self.icon_button(a, x, y, icon, id, en, pressed);
            x += 22.0;
        }
        x += 6.0;
        for (icon, id) in [(icons::LOCATE, TB_LOCATE), (icons::EXPAND_ALL, TB_EXPAND), (icons::COLLAPSE_ALL, TB_COLLAPSE)] {
            self.icon_button(a, x, y, icon, id, true, false);
            x += 22.0;
        }
        // Split between the changes and the commit message.
        let avail = (b.h - TOOLBAR_H).max(0.0);
        let commit_h = (avail * self.split).clamp(120.0f32.min(avail), (avail - 48.0).max(120.0f32.min(avail)));
        let mut tree_r = R::new(b.x, b.y + TOOLBAR_H, b.w, avail - commit_h);
        let commit_r = R::new(b.x, tree_r.b(), b.w, commit_h);
        let mut preview_r = None;
        if self.preview {
            let w = (b.w * 0.38).max(120.0);
            preview_r = Some(R::new(b.r() - w, b.y + TOOLBAR_H, w, avail));
            tree_r.w -= w;
        }
        self.tree_r = tree_r;
        self.commit_r = commit_r;
        self.paint_tree(a, tree_r, focused && !self.msg_focus);
        self.paint_commit_area(a, R::new(commit_r.x, commit_r.y, tree_r.w, commit_r.h), focused);
        a.push_hit(R::new(commit_r.x, commit_r.y - 3.0, tree_r.w, 6.0), Hit::Panel(T, SPLIT));
        if let Some(pr) = preview_r {
            a.gfx.fill(R::new(pr.x, pr.y, 1.0, pr.h), t.border);
            self.paint_preview(a, R::new(pr.x + 1.0, pr.y, pr.w - 1.0, pr.h));
        }
        let _ = p;
    }

    fn paint_tree(&mut self, a: &mut App, r: R, focused: bool) {
        let t = a.theme;
        let p = pal(t.dark);
        a.push_hit(r, Hit::Panel(T, TREE_BG));
        if self.rows.is_empty() {
            let text = if let Some(e) = &self.error {
                e.lines().next().unwrap_or("").to_string()
            } else if !self.loaded {
                "Loading…".into()
            } else if self.repos.is_empty() {
                "Version control is not configured".into()
            } else {
                "No local changes".into()
            };
            a.gfx.text(&text, R::new(r.x + 8.0, r.y + r.h / 2.0 - 12.0, r.w - 16.0, 24.0), Font::Ui13, p.subtle, Align::Center);
            return;
        }
        let content = self.rows.len() as f32 * ROW_H;
        self.scroll = self.scroll.clamp(0.0, (content - r.h).max(0.0));
        a.gfx.clip(r);
        let first = (self.scroll / ROW_H) as usize;
        let n = (r.h / ROW_H) as usize + 2;
        let scrollbar = content > r.h;
        let right = r.r() - if scrollbar { 8.0 } else { INSET };
        let mut prev_sel = false;
        for i in first..(first + n).min(self.rows.len()) {
            let (ni, depth) = self.rows[i];
            let node = &self.tree.nodes[ni];
            let y = r.y + i as f32 * ROW_H - self.scroll;
            let row = R::new(r.x + INSET, y, right - r.x - INSET, ROW_H);
            let hit = Hit::Panel(T, ROW + i as u32);
            let sel = self.selected.contains(&node.key);
            if sel {
                let c = if focused && a.active_window { t.tree_selected } else { t.tree_selected_inactive };
                a.gfx.fill_round(row, 4.0, c);
                if prev_sel {
                    a.gfx.fill(R::new(row.x, row.y - 4.0, row.w, 8.0), c);
                }
            } else if a.hover_is(hit) || a.hover_is(Hit::Panel(T, CHECK + i as u32)) {
                a.gfx.fill_round(row, 4.0, t.tree_hover);
            }
            prev_sel = sel;
            a.push_hit(row, hit);
            let x0 = row.x + depth as f32 * crate::win::shell::tree_step();
            let expandable = !node.children.is_empty();
            let expanded = !self.collapsed.contains(&node.key);
            if expandable {
                a.gfx.icon(if expanded { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, x0, y + 4.0, 16.0);
            }
            let mut x = x0 + 20.0;
            let (on, mixed) = tree::aggregate(&node.files, &self.changes, &self.checks);
            Self::checkbox(a, x, y + 5.0, on, mixed, 14.0);
            a.push_hit(R::new(x - 3.0, y, 20.0, ROW_H), Hit::Panel(T, CHECK + i as u32));
            x += 14.0 + 2.0 + 4.0;
            let (icon, color) = match &node.kind {
                NodeKind::Group(_) => (None, t.fg_strong),
                NodeKind::Repo(_) | NodeKind::Dir => (Some(icons::FOLDER), t.fg_strong),
                NodeKind::File(f) => {
                    let c = &self.changes[*f];
                    (Some(icons::for_file(c.name())), p.kind(c.kind()))
                }
            };
            if let Some(ic) = icon {
                a.gfx.icon(ic, t.dark, x, y + 4.0, 16.0);
                x += 16.0 + 4.0;
            }
            let lw = a.gfx.measure(&node.label, Font::Ui13);
            let avail = (right - x - 2.0).max(0.0);
            a.gfx.text(&node.label, R::new(x, y, avail, ROW_H), Font::Ui13, color, Align::Left);
            x += lw.min(avail) + 4.0;
            let mut extras: Vec<(String, u32, Option<Icon>)> = Vec::new();
            match &node.kind {
                NodeKind::File(f) => {
                    if self.changes[*f].commits_staged_part() {
                        // Badge: drawn below.
                        extras.push(("\u{1}partial".into(), p.modified, None));
                    }
                    if !node.detail.is_empty() {
                        extras.push((node.detail.clone(), p.subtle, None));
                    }
                }
                _ => {
                    extras.push((tree::file_count(node.files.len()), p.subtle, None));
                    if !node.detail.is_empty() {
                        extras.push((node.detail.clone(), p.subtle, Some(icons::BRANCH)));
                    }
                }
            }
            for (text, c, icon) in extras {
                if x >= right - 8.0 {
                    break;
                }
                if let Some(text) = text.strip_prefix('\u{1}') {
                    let w = a.gfx.measure(text, Font::Ui11) + 8.0;
                    let br = R::new(x, y + 5.0, w, 14.0);
                    a.gfx.fill_round(br, 4.0, (c & 0xffffff00) | 0x29);
                    a.gfx.text(text, br, Font::Ui11, c, Align::Center);
                    x += w + 4.0;
                    continue;
                }
                if let Some(icon) = icon {
                    a.gfx.icon(icon, t.dark, x, y + 5.0, 14.0);
                    x += 14.0 + 4.0;
                }
                let w = a.gfx.measure(&text, Font::Ui13);
                a.gfx.text(&text, R::new(x, y, (right - x - 2.0).max(0.0), ROW_H), Font::Ui13, c, Align::Left);
                x += w + 4.0;
            }
        }
        a.gfx.unclip();
        a.ui_vscroll(r, content, self.scroll, None);
    }

    fn paint_commit_area(&mut self, a: &mut App, r: R, focused: bool) {
        let t = a.theme;
        let p = pal(t.dark);
        a.gfx.fill(R::new(r.x, r.y, r.w, 1.0), t.border);
        // Amend, history, agent … legend.
        let bar = R::new(r.x, r.y + 1.0, r.w, 32.0);
        let cy = bar.y + bar.h / 2.0;
        let mut x = bar.x + 12.0;
        {
            let h = Hit::Panel(T, AMEND);
            let enabled = self.amend || self.can_amend();
            Self::checkbox(a, x, cy - 8.0, self.amend, false, 16.0);
            if !self.amend && a.hover_is(h) {
                a.gfx.stroke_round(R::new(x, cy - 8.0, 16.0, 16.0), 3.0, t.accent, 1.0);
            }
            let lw = a.gfx.measure("Amend", Font::Ui13);
            a.gfx.text("Amend", R::new(x + 24.0, cy - 12.0, lw + 2.0, 24.0), Font::Ui13, if enabled { t.fg_strong } else { t.fg_faint }, Align::Left);
            a.push_hit(R::new(x, cy - 12.0, 24.0 + lw + 2.0, 24.0), h);
            x += 24.0 + lw + 4.0;
        }
        self.icon_button(a, x, cy - 10.0, icons::HISTORY, HISTORY, !self.history.is_empty(), false);
        x += 24.0;
        self.icon_button(a, x, cy - 10.0, ic::AGENT, AGENT, !self.generating && !self.changes.is_empty(), self.generating);
        // Legend at the right.
        let legend = tree::legend(&self.changes, &self.included());
        let mut lx = bar.r() - 6.0;
        let full: f32 = legend.iter().map(|(_, s)| a.gfx.measure(s, Font::Ui12)).sum::<f32>() + 12.0 * legend.len().saturating_sub(1) as f32;
        let compact = lx - full < x + 30.0;
        for (k, s) in legend.iter().rev() {
            let s = if compact {
                let n = s.split(' ').next().unwrap_or("");
                match k {
                    Kind::Added => format!("+{n}"),
                    Kind::Deleted => format!("-{n}"),
                    _ => format!("*{n}"),
                }
            } else {
                s.clone()
            };
            let w = a.gfx.measure(&s, Font::Ui12);
            lx -= w;
            a.gfx.text(&s, R::new(lx, bar.y, w + 2.0, bar.h), Font::Ui12, p.kind(Some(*k)), Align::Left);
            lx -= if compact { 8.0 } else { 12.0 };
        }
        // Commit, Commit and Push… (its label wraps when the row is narrow, as IDEA's), gear.
        let label = if self.amend { "Amend Commit" } else { "Commit" };
        let w1 = (a.gfx.measure(label, Font::Ui13) + 32.0).max(72.0);
        let label2 = if self.amend { "Amend and Push…" } else { "Commit and Push…" };
        let x2 = r.x + 10.0 + w1 + 8.0;
        let gear_x = r.r() - 6.0 - 20.0;
        let room = (gear_x - 8.0 - x2).max(48.0);
        let natural = (a.gfx.measure(label2, Font::Ui13) + 32.0).max(72.0);
        let lines: Vec<String> = if natural <= room {
            vec![label2.to_string()]
        } else {
            let words: Vec<&str> = label2.split(' ').collect();
            let mut best = vec![label2.to_string()];
            for k in (1..words.len()).rev() {
                let (l1, l2) = (words[..k].join(" "), words[k..].join(" "));
                if a.gfx.measure(&l1, Font::Ui13).max(a.gfx.measure(&l2, Font::Ui13)) + 24.0 <= room {
                    best = vec![l1, l2];
                    break;
                }
                best = vec![l1, l2];
            }
            best
        };
        let w2 = if lines.len() == 1 { natural.min(room) } else { (lines.iter().map(|l| a.gfx.measure(l, Font::Ui13)).fold(0.0, f32::max) + 24.0).min(room) };
        let bh = if lines.len() == 1 { 28.0 } else { 42.0 };
        let actions_h = 8.0 + bh + 10.0;
        // Message.
        let error = if self.empty_error { Some("Specify commit message") } else { None };
        let inspect_h = if error.is_some() { 20.0 } else { 0.0 };
        let mr = R::new(r.x, bar.b(), r.w, (r.b() - actions_h - inspect_h - bar.b()).max(40.0));
        self.msg_r = mr;
        self.paint_message(a, mr, focused && self.msg_focus);
        if let Some(e) = error {
            a.gfx.text(e, R::new(r.x + 10.0, mr.b() + 2.0, r.w - 20.0, 18.0), Font::Ui12, t.danger, Align::Left);
        }
        let by = r.b() - 10.0 - bh;
        let can = self.can_commit();
        self.button(a, R::new(r.x + 10.0, by + (bh - 28.0) / 2.0, w1, 28.0), &[label.to_string()], true, can, COMMIT);
        self.button(a, R::new(x2, by, w2, bh), &lines, false, can, PUSH);
        self.icon_button(a, gear_x, by + (bh - 20.0) / 2.0, icons::SETTINGS16, GEAR, true, false);
        if let Some(b) = &self.busy {
            let bw = a.gfx.measure(b, Font::Ui12);
            let bx = x2 + w2 + 8.0;
            if bx + bw < gear_x - 4.0 {
                a.gfx.text(b, R::new(bx, by, bw + 2.0, bh), Font::Ui12, t.fg_muted, Align::Left);
            }
        }
    }

    fn button(&mut self, a: &mut App, r: R, lines: &[String], primary: bool, enabled: bool, id: u32) {
        let t = a.theme;
        let p = pal(t.dark);
        let h = Hit::Panel(T, id);
        let hot = enabled && a.hover_is(h);
        let fg = if !enabled {
            a.gfx.stroke_round(r, 4.0, t.border_popup, 1.0);
            t.fg_faint
        } else if primary {
            a.gfx.fill_round(r, 4.0, if hot { p.accent_hover } else { t.accent });
            0xffffffff
        } else {
            if hot {
                a.gfx.fill_round(r, 4.0, t.toolbar_hover);
            } else if !t.dark {
                a.gfx.fill_round(r, 4.0, 0xffffffff);
            }
            a.gfx.stroke_round(r, 4.0, p.border_button, 1.0);
            t.fg_strong
        };
        let lh = 17.0;
        let top = r.y + (r.h - lh * lines.len() as f32) / 2.0;
        for (i, l) in lines.iter().enumerate() {
            a.gfx.text(l, R::new(r.x + 6.0, top + i as f32 * lh, r.w - 12.0, lh), Font::Ui13, fg, Align::Center);
        }
        if enabled {
            a.push_hit(r, h);
        }
    }

    /// Soft-wrapped lines of the message as byte ranges.
    fn layout_message(&mut self, a: &App, width: f32) {
        let text = &self.message.text;
        let mut out = Vec::new();
        let mut start = 0;
        for line in text.split('\n') {
            let end = start + line.len();
            let mut s = start;
            loop {
                let seg = &text[s..end];
                if seg.is_empty() || a.gfx.measure(seg, Font::Code) <= width {
                    out.push((s, end));
                    break;
                }
                // Longest prefix that fits, broken after a space when there is one.
                let mut fit = s;
                let mut last_space = None;
                for (k, ch) in seg.char_indices() {
                    let next = s + k + ch.len_utf8();
                    if a.gfx.measure(&text[s..next], Font::Code) > width {
                        break;
                    }
                    fit = next;
                    if ch == ' ' {
                        last_space = Some(next);
                    }
                }
                if fit == s {
                    fit = s + seg.chars().next().map(|c| c.len_utf8()).unwrap_or(1);
                }
                let cut = last_space.filter(|&p| p > s && p < end).unwrap_or(fit);
                out.push((s, cut));
                s = cut;
            }
            start = end + 1;
        }
        self.wrap = out;
    }

    fn caret_line(&self) -> usize {
        let c = self.message.caret;
        for (i, &(s, e)) in self.wrap.iter().enumerate() {
            let next_starts_here = self.wrap.get(i + 1).is_some_and(|&(ns, _)| ns == e);
            if c >= s && (c < e || (c == e && !next_starts_here)) {
                return i;
            }
        }
        self.wrap.len().saturating_sub(1)
    }

    fn paint_message(&mut self, a: &mut App, r: R, focused: bool) {
        let t = a.theme;
        let line_h = a.gfx.line_h.max(18.0);
        a.gfx.fill(r, t.island);
        let border = if self.empty_error { t.danger } else if focused { t.accent } else { t.border };
        a.gfx.fill(R::new(r.x, r.y, r.w, 1.0), border);
        a.gfx.fill(R::new(r.x, r.b() - 1.0, r.w, 1.0), border);
        let inner = R::new(r.x + 8.0, r.y + 6.0, (r.w - 16.0).max(10.0), (r.h - 12.0).max(0.0));
        // Right margin guide at the subject length limit (72).
        let guide = inner.x + a.gfx.char_w * 72.0;
        if guide < r.r() - 2.0 {
            a.gfx.fill(R::new(guide, r.y + 1.0, 1.0, r.h - 2.0), t.border);
        }
        self.layout_message(a, inner.w);
        a.gfx.clip(R::new(r.x, r.y + 1.0, r.w, r.h - 2.0));
        if self.message.text.is_empty() {
            a.gfx.text(&self.message.placeholder, R::new(inner.x, inner.y, inner.w, line_h), Font::Code, t.fg_faint, Align::Left);
        }
        let cl = self.caret_line();
        let view = inner.h.max(line_h);
        let sy = &mut self.message.scroll_y;
        if (cl as f32) * line_h < *sy {
            *sy = cl as f32 * line_h;
        } else if (cl as f32 + 1.0) * line_h > *sy + view {
            *sy = (cl as f32 + 1.0) * line_h - view;
        }
        let max_scroll = (self.wrap.len() as f32 * line_h - view).max(0.0);
        if *sy > max_scroll && cl as f32 * line_h <= max_scroll {
            *sy = max_scroll;
        }
        let scroll = *sy;
        let (sa, sb) = self.message.selection();
        let text = self.message.text.clone();
        for (i, &(s, e)) in self.wrap.iter().enumerate() {
            let y = inner.y + i as f32 * line_h - scroll;
            if y > r.b() {
                break;
            }
            if y + line_h < r.y {
                continue;
            }
            let seg = &text[s..e];
            if sa != sb && sa <= e && sb >= s {
                let x0 = a.gfx.measure(&text[s..sa.max(s)], Font::Code);
                let x1 = a.gfx.measure(&text[s..sb.min(e)], Font::Code) + if sb > e { 4.0 } else { 0.0 };
                a.gfx.fill(R::new(inner.x + x0, y, x1 - x0, line_h), if focused { t.selection } else { t.selection_inactive });
            }
            a.gfx.text(seg, R::new(inner.x, y, inner.w + 200.0, line_h), Font::Code, t.fg_editor, Align::Left);
            if focused && a.caret_on && i == cl {
                let cx = a.gfx.measure(&text[s..self.message.caret.clamp(s, e)], Font::Code);
                a.gfx.fill(R::new(inner.x + cx, y + 2.0, 2.0, line_h - 4.0), t.caret);
            }
        }
        a.gfx.unclip();
        a.push_hit(r, Hit::Panel(T, MSG));
    }

    fn message_offset(&self, a: &App, x: f32, y: f32) -> usize {
        let r = self.msg_r;
        let line_h = a.gfx.line_h.max(18.0);
        let i = ((y - r.y - 6.0 + self.message.scroll_y) / line_h).max(0.0) as usize;
        let Some(&(s, e)) = self.wrap.get(i.min(self.wrap.len().saturating_sub(1))) else { return 0 };
        let text = &self.message.text;
        let rx = x - r.x - 8.0;
        let mut best = s;
        let mut prev_w = 0.0;
        for (k, ch) in text[s..e].char_indices() {
            let next = s + k + ch.len_utf8();
            let w = a.gfx.measure(&text[s..next], Font::Code);
            if rx < (w + prev_w) / 2.0 {
                return s + k;
            }
            prev_w = w;
            best = next;
        }
        best
    }

    fn paint_preview(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        let p = pal(t.dark);
        a.push_hit(r, Hit::Panel(T, PREVIEW_BG));
        let Some((_, lines)) = &self.preview_text else {
            let text = if self.changes.is_empty() { "No changes to preview" } else { "Select a file to preview its changes" };
            a.gfx.text(text, R::new(r.x + 8.0, r.y + r.h / 2.0 - 12.0, r.w - 16.0, 24.0), Font::Ui13, p.subtle, Align::Center);
            return;
        };
        let lh = 18.0;
        let content = lines.len() as f32 * lh + 8.0;
        self.preview_scroll = self.preview_scroll.clamp(0.0, (content - r.h).max(0.0));
        a.gfx.clip(r);
        let first = (self.preview_scroll / lh) as usize;
        for (i, l) in lines.iter().enumerate().skip(first).take((r.h / lh) as usize + 2) {
            let y = r.y + 4.0 + i as f32 * lh - self.preview_scroll;
            let (bg, fg) = if l.starts_with("+++") || l.starts_with("---") || l.starts_with("diff ") || l.starts_with("index ") {
                (0, t.fg_muted)
            } else if l.starts_with('+') {
                (if t.dark { 0x2c4f3a80 } else { 0xd7f2dcff }, t.fg_editor)
            } else if l.starts_with('-') {
                (if t.dark { 0x5c2b2b80 } else { 0xfbe0e0ff }, t.fg_editor)
            } else if l.starts_with("@@") {
                (0, p.modified)
            } else {
                (0, t.fg_editor)
            };
            if bg != 0 {
                a.gfx.fill(R::new(r.x, y, r.w, lh), bg);
            }
            a.gfx.text(l, R::new(r.x + 6.0, y, r.w + 400.0, lh), Font::Code12, fg, Align::Left);
        }
        a.gfx.unclip();
        a.ui_vscroll(r, content, self.preview_scroll, None);
    }

    fn paint_stash(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let p = pal(t.dark);
        let focused = a.focus == Focus::Panel(T);
        let y = b.y + 6.0;
        let mut x = b.x + 6.0;
        let has = self.current_stash().is_some() && self.busy.is_none();
        self.icon_button(a, x, y, icons::REFRESH, ST_REFRESH, true, false);
        x += 22.0;
        self.icon_button(a, x, y, icons::ADD, ST_ADD, self.busy.is_none() && !self.repos.is_empty(), false);
        x += 22.0 + 4.0;
        a.gfx.fill(R::new(x, y + 2.0, 1.0, 16.0), t.border_popup);
        x += 1.0 + 4.0 + 2.0;
        for (icon, id) in [(icons::CHECKED, ST_APPLY), (ic::UNDO, ST_POP), (icons::DELETE, ST_DROP)] {
            self.icon_button(a, x, y, icon, id, has, false);
            x += 22.0;
        }
        let area = R::new(b.x, b.y + TOOLBAR_H, b.w, (b.h - TOOLBAR_H).max(0.0));
        a.push_hit(area, Hit::Panel(T, ST_BG));
        if self.stashes.is_empty() {
            let text = if !self.loaded { "Loading…" } else { "No stashes" };
            a.gfx.text(text, R::new(area.x + 8.0, area.y + area.h / 2.0 - 12.0, area.w - 16.0, 24.0), Font::Ui13, p.subtle, Align::Center);
            return;
        }
        let list_h = (area.h * self.stash_split).clamp(ST_ROW_H * 2.0, (area.h - 60.0).max(ST_ROW_H * 2.0));
        let list = R::new(area.x, area.y, area.w, list_h);
        let files = R::new(area.x, list.b() + 1.0, area.w, (area.b() - list.b() - 1.0).max(0.0));
        self.stash_list_r = list;
        // Stash list.
        let content = self.stashes.len() as f32 * ST_ROW_H;
        self.stash_scroll = self.stash_scroll.clamp(0.0, (content - list.h).max(0.0));
        a.gfx.clip(list);
        let right = list.r() - INSET;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        for (i, s) in self.stashes.iter().enumerate() {
            let yy = list.y + i as f32 * ST_ROW_H - self.stash_scroll;
            if yy + ST_ROW_H < list.y || yy > list.b() {
                continue;
            }
            let row = R::new(list.x + INSET, yy, right - list.x - INSET, ST_ROW_H);
            let h = Hit::Panel(T, ST_ROW + i as u32);
            if self.stash_sel == Some(i) {
                a.gfx.fill_round(row, 4.0, if focused && a.active_window { t.tree_selected } else { t.tree_selected_inactive });
            } else if a.hover_is(h) {
                a.gfx.fill_round(row, 4.0, t.tree_hover);
            }
            a.push_hit(row, h);
            let (branch, text) = git::stash_label(&s.message);
            let time = format_time(s.time, now);
            let mut x = row.x + 20.0;
            let bw = branch.as_ref().map(|b| a.gfx.measure(b, Font::Ui13).min(row.w * 0.3)).unwrap_or(0.0);
            let limit = row.r() - bw - 8.0;
            let tw = a.gfx.measure(&text, Font::Ui13).min((limit - x).max(0.0));
            a.gfx.text(&text, R::new(x, yy, tw.max(0.0) + 1.0, ST_ROW_H), Font::Ui13, t.fg_strong, Align::Left);
            x += tw + 6.0;
            if x < limit {
                a.gfx.text(&time, R::new(x, yy, (limit - x).max(0.0), ST_ROW_H), Font::Ui13, t.fg_secondary, Align::Left);
            }
            if let Some(b) = branch {
                a.gfx.text(&b, R::new(row.r() - bw - 2.0, yy, bw, ST_ROW_H), Font::Ui13, p.subtle, Align::Right);
            }
        }
        a.gfx.unclip();
        a.ui_vscroll(list, content, self.stash_scroll, None);
        // Splitter and the selected stash's files.
        a.gfx.fill(R::new(area.x, list.b(), area.w, 1.0), t.border);
        a.push_hit(R::new(area.x, list.b() - 3.0, area.w, 6.0), Hit::Panel(T, ST_SPLIT));
        if self.current_stash().is_none() {
            a.gfx.text("Select a stash to view its changes.", R::new(files.x + 8.0, files.y + 8.0, files.w - 16.0, 24.0), Font::Ui13, p.subtle, Align::Left);
            return;
        }
        let content = self.stash_files.len() as f32 * ST_ROW_H;
        self.stash_files_scroll = self.stash_files_scroll.clamp(0.0, (content - files.h).max(0.0));
        a.gfx.clip(files);
        for (i, (st, path)) in self.stash_files.iter().enumerate() {
            let yy = files.y + 4.0 + i as f32 * ST_ROW_H - self.stash_files_scroll;
            if yy + ST_ROW_H < files.y || yy > files.b() {
                continue;
            }
            let row = R::new(files.x + INSET, yy, files.w - 2.0 * INSET, ST_ROW_H);
            let h = Hit::Panel(T, ST_FILE + i as u32);
            if self.stash_file_sel == Some(i) {
                a.gfx.fill_round(row, 4.0, if focused { t.tree_selected } else { t.tree_selected_inactive });
            } else if a.hover_is(h) {
                a.gfx.fill_round(row, 4.0, t.tree_hover);
            }
            a.push_hit(row, h);
            let name = path.rsplit('/').next().unwrap_or(path);
            let dir = path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            let kind = match st {
                'A' | '?' => Some(Kind::Added),
                'D' => Some(Kind::Deleted),
                _ => Some(Kind::Modified),
            };
            let x = row.x + 20.0;
            a.gfx.icon(icons::for_file(name), t.dark, x, yy + 3.0, 16.0);
            let nw = a.gfx.measure(name, Font::Ui13);
            a.gfx.text(name, R::new(x + 20.0, yy, row.r() - x - 20.0, ST_ROW_H), Font::Ui13, p.kind(kind), Align::Left);
            if !dir.is_empty() {
                let dx = x + 20.0 + nw + 6.0;
                a.gfx.text(dir, R::new(dx, yy, (row.r() - dx).max(0.0), ST_ROW_H), Font::Ui13, p.subtle, Align::Left);
            }
        }
        a.gfx.unclip();
        a.ui_vscroll(files, content + 8.0, self.stash_files_scroll, None);
    }
}

/// [`format_time`] relative to the current time.
pub fn pretty(secs: i64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    format_time(secs, now)
}

/// IDEA's pretty date: "Moments ago", "5 min ago", "Today 10:42", "Yesterday 18:03", else the date.
pub fn format_time(secs: i64, now: i64) -> String {
    if secs <= 0 {
        return String::new();
    }
    let diff = now - secs;
    if (0..60).contains(&diff) {
        return "Moments ago".into();
    }
    if (0..3600).contains(&diff) {
        return format!("{} min ago", diff / 60);
    }
    let offset = local_offset();
    let day = |s: i64| (s + offset).div_euclid(86400);
    let clock = |s: i64| {
        let m = (s + offset).rem_euclid(86400) / 60;
        format!("{:02}:{:02}", m / 60, m % 60)
    };
    if day(secs) == day(now) {
        return format!("Today {}", clock(secs));
    }
    if day(secs) == day(now) - 1 {
        return format!("Yesterday {}", clock(secs));
    }
    let (y, mo, d) = civil(day(secs));
    format!("{d}/{mo}/{:02}, {}", y % 100, clock(secs))
}

fn local_offset() -> i64 {
    use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
    let (l, u) = unsafe { (GetLocalTime(), GetSystemTime()) };
    let mins = |s: &windows::Win32::Foundation::SYSTEMTIME| days(s.wYear as i64, s.wMonth as i64, s.wDay as i64) * 1440 + s.wHour as i64 * 60 + s.wMinute as i64;
    (mins(&l) - mins(&u)) * 60
}

/// (year, month, day) to days since 1970-01-01.
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Days since 1970-01-01 to (year, month, day).
fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + (m <= 2) as i64, m, d)
}

// ------------------------------------------------------------------ Panel

impl Panel for CommitView {
    fn actions(&self, _: &App) -> Vec<(u32, Icon, &'static str)> {
        vec![(A_MORE, icons::MORE_V, "Options")]
    }

    fn header(&mut self, a: &mut App, _tool: Tool, r: R) -> bool {
        let focused = a.focus == Focus::Panel(T);
        let cy = r.y + 8.5 + 12.0;
        let mut x = r.x + 8.0;
        x += Self::header_tab(a, x, cy, "Commit", 0, !self.stash_tab, focused, TAB_COMMIT) + 2.0;
        if !self.repos.is_empty() || !self.loaded {
            Self::header_tab(a, x, cy, "Stash", self.stashes.len(), self.stash_tab, focused, TAB_STASH);
        }
        true
    }

    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            9001 => {
                if let Some(i)=self.repos.iter().position(|r|Some(&r.root)==a.vcs_root.as_ref()){
                    self.open_stash_dialog(a,i,vec![]);
                }else{a.flash("Wait for Commit to load the active repository and retry");self.refresh(a)}
            }
            9002 => {self.stash_tab=true;self.refresh(a)}
            9003 => self.rollback(a,true),
            A_MORE => {
                let items = self.view_menu();
                let (x, y) = a.mouse;
                a.open_menu(items, x - 8.0, y + 12.0);
            }
            A_GROUP_DIR => {
                self.by_dir = !self.by_dir;
                save_bool("vcs.groupByDir", self.by_dir);
                self.rebuild();
            }
            A_GROUP_REPO => {
                self.by_repo = !self.by_repo;
                save_bool("vcs.groupByRepo", self.by_repo);
                self.rebuild();
            }
            A_UNVERSIONED => {
                self.unversioned_separately = !self.unversioned_separately;
                save_bool("vcs.showUnversionedSeparately", self.unversioned_separately);
                self.rebuild();
            }
            A_DBL_FOLLOW | A_DBL_DIFF | A_DBL_SOURCE => {
                self.dbl_click = match id {
                    A_DBL_DIFF => Some(true),
                    A_DBL_SOURCE => Some(false),
                    _ => None,
                };
                crate::state::set("vcs.commit.doubleClickOpensDiff", match self.dbl_click {
                    Some(true) => "1",
                    Some(false) => "0",
                    None => "",
                });
            }
            A_ST_APPLY => self.apply_stash(a, false),
            A_ST_POP => self.apply_stash(a, true),
            A_ST_DROP => self.drop_stash(a),
            A_ST_CLEAR => self.clear_stashes(a),
            A_HISTORY..=699 => {
                if let Some(m) = self.history.get((id - A_HISTORY) as usize).cloned() {
                    self.message.set(m);
                    self.msg_focus = true;
                    self.empty_error = false;
                    a.focus = Focus::Panel(T);
                }
            }
            510..=529 => self.files_action(a, id),
            _ => {}
        }
    }

    fn opened(&mut self, a: &mut App) {
        self.refresh(a)
    }

    fn subtitle(&self, _: &App) -> String {
        String::new()
    }

    fn poll(&mut self, a: &mut App) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Status(r) => {
                    self.refreshing = false;
                    self.loaded = true;
                    self.cost = self.last_refresh.map(|t| t.elapsed()).unwrap_or_default();
                    if self.stale {
                        // Leave Git as much rest as it took: an agent may be writing files all along.
                        let rest = self.cost.min(std::time::Duration::from_secs(3));
                        self.refresh_after(a, rest);
                    }
                    match r {
                        Err(e) => self.error = Some(e),
                        Ok(s) => {
                            self.error = None;
                            self.project = a.project.clone();
                            let live: HashSet<String> = s.changes.iter().map(Change::id).collect();
                            self.checks.retain(|k, _| live.contains(k));
                            self.repos = s.repos;
                            self.changes = s.changes;
                            let sel_id = self.current_stash().map(|x| x.id);
                            self.stashes = s.stashes;
                            self.stash_sel = sel_id.and_then(|id| self.stashes.iter().position(|x| x.id == id)).or(if self.stashes.is_empty() { None } else { Some(0) });
                            if let Some(i) = self.stash_sel
                                && self.stash_tab
                            {
                                self.select_stash(a, i);
                            }
                            if self.stash_sel.is_none() {
                                self.stash_files.clear();
                                self.stash_files_for = None;
                            }
                            self.rebuild();
                            super::repo::set_roots(a.project.clone(), self.repos.iter().map(|r| (r.root.clone(), r.root.file_name().unwrap_or_default().to_string_lossy().into_owned())).collect());
                            // The toolbar shows the branch of the active file's repository (as IDEA
                            // does with several roots), else the project's own repository.
                            let active = a.docs.get(a.active).and_then(|d| d.doc.path.as_ref()).map(|p| git::norm(p));
                            let owner = active.and_then(|f| {
                                self.repos.iter().filter(|r| f.starts_with(&format!("{}/", git::norm(&r.root)))).max_by_key(|r| r.root.as_os_str().len())
                            });
                            match owner.or_else(|| self.repos.get(self.primary())) {
                                Some(r) if !r.info.branch.is_empty() => {
                                    a.branch = Some(r.info.branch.clone());
                                    a.vcs_root = Some(r.root.clone());
                                }
                                Some(_) => {}
                                None => {
                                    a.branch = None;
                                    a.vcs_root = None;
                                }
                            }
                            a.git_colors.clear();
                            let p = pal(a.theme.dark);
                            for c in &self.changes {
                                let col = match c.kind() {
                                    Some(Kind::Untracked) => p.untracked,
                                    Some(Kind::Added) => p.added,
                                    Some(Kind::Conflicted) => p.conflict,
                                    Some(Kind::Deleted) => continue,
                                    _ => p.modified,
                                };
                                let abs = self.abs(c);
                                a.git_colors.insert(abs, col);
                            }
                            if a.proj.view == 2 {
                                a.refresh_tree_keep();
                            }
                            self.preview_text = None;
                            self.load_preview(a);
                            if let Some((rollback, paths)) = self.wanted.take() {
                                self.take_files(a, rollback, &paths);
                            }
                        }
                    }
                }
                Msg::Done(title, r) => {
                    if let Some(key) = title.strip_prefix("\u{1}preview\u{1}") {
                        if self.preview_text.as_ref().is_some_and(|(k, _)| k == key) {
                            let text = r.unwrap_or_else(|e| e);
                            let lines: Vec<String> = if text.trim().is_empty() { vec!["No differences".into()] } else { text.lines().map(str::to_owned).collect() };
                            self.preview_text = Some((key.to_string(), lines));
                        }
                        continue;
                    }
                    self.busy = None;
                    match r {
                        Ok(msg) if !msg.is_empty() => a.notice(msg, "", 0, vec![]),
                        Ok(_) => {}
                        Err(e) => a.notice(format!("{title} failed"), e, 2, vec![]),
                    }
                    self.refresh(a);
                }
                Msg::Committed { files, subject, push, result, pushed } => {
                    self.busy = None;
                    match result {
                        Err(e) => a.notice("Commit failed", e, 2, vec![]),
                        Ok(()) => {
                            let what = if self.amend { "amended" } else { "committed" };
                            let head = if files == 0 { format!("Commit {what}") } else { format!("{} {what}", tree::file_count(files)) };
                            if !push {
                                a.notice(format!("{head}: {subject}"), "", 0, vec![]);
                            }
                            self.message.set("");
                            self.checks.clear();
                            self.amend = false;
                            self.amend_message = None;
                            self.saved_message = None;
                            self.empty_error = false;
                        }
                    }
                    match pushed {
                        Some(Ok(_)) => a.notice("Pushed", format!("{} committed and pushed: {subject}", tree::file_count(files)), 0, vec![]),
                        Some(Err(e)) => a.notice("Push failed", format!("The commit was made, but pushing failed:\n{e}"), 2, vec![]),
                        None => {}
                    }
                    self.refresh(a);
                    if a.panels.contains_key(&Tool::Git) {
                        a.with_panel(Tool::Git, |p, a| p.opened(a));
                    }
                }
                Msg::Diff(r) => match r {
                    Ok(set) => open_diff(a, set),
                    Err(e) => a.flash(e),
                },
                Msg::StashFiles(id, r) => {
                    if self.stash_files_for.as_deref() == Some(id.as_str()) {
                        match r {
                            Ok(f) => self.stash_files = f,
                            Err(e) => a.flash(e),
                        }
                    }
                }
                Msg::LastMessage(r) => {
                    if self.amend
                        && let Ok(m) = r
                    {
                        if self.message.text.trim().is_empty() || self.saved_message.as_deref() == Some(self.message.text.as_str()) {
                            self.message.set(m.clone());
                        }
                        self.amend_message = Some(m);
                    }
                }
                Msg::Agent(r) => {
                    self.generating = false;
                    match r {
                        Ok(m) => {
                            self.message.set(m);
                            self.empty_error = false;
                        }
                        Err(e) => a.notice("Cannot generate commit message", e, 1, vec![]),
                    }
                }
            }
        }
    }

    fn paint(&mut self, a: &mut App, _t: Tool, b: R) {
        // Pick up changes made outside: on window activation, after saving, and every 15 s.
        let dirty = a.docs.iter().filter(|d| d.doc.dirty()).count();
        let saved = dirty < self.dirty_docs;
        self.dirty_docs = dirty;
        let activated = a.active_window && !self.was_active;
        self.was_active = a.active_window;
        if self.busy.is_none() && (activated || saved || self.last_refresh.is_some_and(|t| t.elapsed().as_secs() >= 15) && a.active_window) {
            self.refresh(a);
        }
        if self.project != a.project && self.loaded && !self.refreshing {
            self.checks.clear();
            self.refresh(a);
        }
        a.gfx.clip(b);
        if self.stash_tab {
            self.paint_stash(a, b);
        } else {
            self.paint_commit(a, b);
        }
        a.gfx.unclip();
        self.tooltip(a, b);
    }

    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        let m = crate::win::input::mods();
        self.drag = None;
        if id != MSG {
            self.msg_focus = false;
        }
        match id {
            TAB_COMMIT => self.stash_tab = false,
            TAB_STASH => {
                self.stash_tab = true;
                if let Some(i) = self.stash_sel {
                    self.select_stash(a, i)
                }
            }
            TB_REFRESH | ST_REFRESH => self.refresh(a),
            TB_ROLLBACK => {
                if !self.changes.is_empty() {
                    self.rollback(a, true)
                }
            }
            TB_STASH => {
                if self.busy.is_none() && !self.included().is_empty() {
                    self.stash_silently(a)
                }
            }
            TB_UPDATE => {
                if self.busy.is_none() && !self.repos.is_empty() {
                    self.update_project(a)
                }
            }
            TB_VIEW => {
                let r = a.hit_rect(Hit::Panel(T, TB_VIEW));
                let items = self.view_menu();
                a.open_menu(items, r.x, r.b() + 2.0);
            }
            TB_PREVIEW => {
                self.preview = !self.preview;
                save_bool("vcs.commitDiffPreview", self.preview);
                self.preview_text = None;
                self.load_preview(a);
            }
            TB_LOCATE => self.locate(a),
            TB_EXPAND => {
                self.collapsed.clear();
                self.reflow();
            }
            TB_COLLAPSE => {
                self.collapsed = self.tree.nodes.iter().filter(|n| !n.children.is_empty()).map(|n| n.key.clone()).collect();
                self.reflow();
            }
            AMEND if self.amend || self.can_amend() => {
                let on = !self.amend;
                self.set_amend(a, on)
            }
            HISTORY => {
                if !self.history.is_empty() {
                    let r = a.hit_rect(Hit::Panel(T, HISTORY));
                    let items: Vec<MenuItem> = self.history.iter().enumerate().map(|(i, h)| {
                        let label: String = h.replace("\r\n", "\n").replace('\n', " ⏎ ").chars().take(90).collect();
                        MenuItem::new(label, Action::Panel(T, A_HISTORY + i as u32))
                    }).collect();
                    let rows = items.len() as f32 * 26.0 + 12.0;
                    a.open_menu(items, r.x, (r.y - rows - 3.0).max(4.0));
                }
            }
            AGENT => self.generate_message(a),
            MSG => {
                self.msg_focus = true;
                let off = self.message_offset(a, x, y);
                if n >= 3 {
                    let ls = self.message.text[..off].rfind('\n').map(|k| k + 1).unwrap_or(0);
                    let le = self.message.text[off..].find('\n').map(|k| off + k).unwrap_or(self.message.text.len());
                    self.message.anchor = ls;
                    self.message.caret = le;
                } else if n == 2 {
                    let t = &self.message.text;
                    let is_w = |c: char| c.is_alphanumeric() || c == '_';
                    let mut s = off;
                    while s > 0 && t[..s].chars().next_back().is_some_and(is_w) {
                        s -= t[..s].chars().next_back().unwrap().len_utf8();
                    }
                    let mut e = off;
                    while e < t.len() && t[e..].chars().next().is_some_and(is_w) {
                        e += t[e..].chars().next().unwrap().len_utf8();
                    }
                    self.message.anchor = s;
                    self.message.caret = e;
                } else {
                    self.message.caret = off;
                    if !m.shift {
                        self.message.anchor = off;
                    }
                    self.drag = Some(Drag::Msg);
                }
            }
            COMMIT => self.commit(a, false),
            PUSH => self.commit(a, true),
            GEAR => {
                let r = a.hit_rect(Hit::Panel(T, GEAR));
                a.open_dialog(Box::new(CommitOptionsDialog::new(self.opts.clone(), R::new(r.x.max(1.0), (r.y - 254.0).max(1.0), 1.0, 1.0))));
            }
            SPLIT => self.drag = Some(Drag::Split),
            ST_SPLIT => self.drag = Some(Drag::StashSplit),
            TREE_BG => {
                if !m.ctrl {
                    self.selected.clear();
                    self.lead = None;
                }
            }
            ST_ADD => {
                if self.busy.is_none() && !self.repos.is_empty() {
                    let repo = self.primary();
                    self.open_stash_dialog(a, repo, vec![]);
                }
            }
            ST_APPLY => self.apply_stash(a, false),
            ST_POP => self.apply_stash(a, true),
            ST_DROP => self.drop_stash(a),
            ROW..CHECK => {
                let i = (id - ROW) as usize;
                let Some(&(ni, depth)) = self.rows.get(i) else { return };
                let node = self.tree.nodes[ni].clone();
                let row_x = self.tree_r.x + INSET + depth as f32 * crate::win::shell::tree_step();
                let on_chevron = !node.children.is_empty() && x >= row_x - 2.0 && x < row_x + 18.0;
                if on_chevron {
                    if !self.collapsed.remove(&node.key) {
                        self.collapsed.insert(node.key.clone());
                    }
                    self.reflow();
                    return;
                }
                if n >= 2 {
                    match node.kind {
                        NodeKind::File(f) => self.open_change(a, f, false),
                        _ => {
                            if !self.collapsed.remove(&node.key) {
                                self.collapsed.insert(node.key.clone());
                            }
                            self.reflow();
                        }
                    }
                    return;
                }
                self.select_row(i, m.shift, m.ctrl);
                self.load_preview(a);
            }
            CHECK..ST_ROW => {
                let i = (id - CHECK) as usize;
                let Some(&(ni, _)) = self.rows.get(i) else { return };
                let key = self.tree.nodes[ni].key.clone();
                // With several rows selected, the check box acts on all of them.
                let nodes: Vec<usize> = if self.selected.contains(&key) && self.selected.len() > 1 {
                    self.rows.iter().map(|r| r.0).filter(|&k| self.selected.contains(&self.tree.nodes[k].key)).collect()
                } else {
                    vec![ni]
                };
                self.toggle_nodes(&nodes);
            }
            ST_ROW..ST_FILE => {
                let i = (id - ST_ROW) as usize;
                self.select_stash(a, i);
            }
            ST_FILE..PREVIEW_BG => {
                let i = (id - ST_FILE) as usize;
                self.stash_file_sel = Some(i);
                if n >= 2 {
                    self.open_stash_file(a, i);
                }
            }
            _ => {}
        }
    }

    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        self.msg_focus = false;
        match id {
            ROW..ST_ROW => {
                let i = (if id >= CHECK { id - CHECK } else { id - ROW }) as usize;
                let Some(&(ni, _)) = self.rows.get(i) else { return };
                let key = self.tree.nodes[ni].key.clone();
                if !self.selected.contains(&key) {
                    self.select_row(i, false, false);
                }
                let group = matches!(self.tree.nodes[ni].kind, NodeKind::Group(_));
                let files = if group { self.tree.nodes[ni].files.clone() } else { self.selected_files() };
                let items = self.node_menu(files, group);
                a.open_menu(items, x, y);
            }
            ST_ROW..ST_FILE => {
                self.select_stash(a, (id - ST_ROW) as usize);
                let items = self.stash_menu();
                a.open_menu(items, x, y);
            }
            _ => {}
        }
    }

    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        match self.drag {
            Some(Drag::Split) => {
                let top = self.tree_r.y;
                let avail = self.tree_r.h + self.commit_r.h;
                if avail > 0.0 {
                    self.split = ((top + avail - y) / avail).clamp(0.1, 0.9);
                    crate::state::set("vcs.commit.split", &format!("{:.3}", self.split));
                }
            }
            Some(Drag::StashSplit) => {
                let r = self.stash_list_r;
                let total = a.hit_rect(Hit::Panel(T, ST_BG)).h;
                if total > 0.0 {
                    self.stash_split = ((y - r.y) / total).clamp(0.1, 0.9);
                }
            }
            Some(Drag::Msg) => {
                self.message.caret = self.message_offset(a, x, y);
            }
            None => {}
        }
    }

    fn key(&mut self, a: &mut App, v: u16, m: &Mods) -> bool {
        let k = VIRTUAL_KEY(v);
        if k == VK_F5 {
            self.refresh(a);
            return true;
        }
        if m.ctrl && m.alt && k == VK_Z {
            self.rollback(a, !self.msg_focus);
            return true;
        }
        if m.ctrl && k == VK_T {
            if self.busy.is_none() && !self.repos.is_empty() {
                self.update_project(a);
            }
            return true;
        }
        if m.ctrl && k == VK_RETURN {
            self.commit(a, m.alt);
            return true;
        }
        if m.ctrl && k == VK_M {
            self.click(a, HISTORY, 0.0, 0.0, 1);
            return true;
        }
        if m.ctrl && k == VK_K {
            self.stash_tab = false;
            self.msg_focus = true;
            return true;
        }
        if self.stash_tab {
            let n = self.stashes.len();
            match k {
                VK_UP | VK_DOWN if n > 0 => {
                    let cur = self.stash_sel.unwrap_or(0);
                    let next = if k == VK_UP { cur.saturating_sub(1) } else { (cur + 1).min(n - 1) };
                    self.select_stash(a, next);
                    return true;
                }
                VK_DELETE => {
                    self.drop_stash(a);
                    return true;
                }
                _ => return false,
            }
        }
        if self.msg_focus {
            if k == VK_ESCAPE {
                self.msg_focus = false;
                return true;
            }
            self.empty_error = false;
            return self.message.key(v, m, a.hwnd);
        }
        // The change tree.
        let lead = self.lead_row();
        match k {
            VK_UP | VK_DOWN => {
                let n = self.rows.len();
                if n == 0 {
                    return true;
                }
                let i = match lead {
                    None => 0,
                    Some(l) if k == VK_UP => l.saturating_sub(1),
                    Some(l) => (l + 1).min(n - 1),
                };
                self.select_row(i, m.shift, false);
                self.load_preview(a);
            }
            VK_HOME | VK_END if !self.rows.is_empty() => {
                let i = if k == VK_HOME { 0 } else { self.rows.len() - 1 };
                self.select_row(i, m.shift, false);
            }
            VK_LEFT | VK_RIGHT => {
                let Some(l) = lead else { return true };
                let (ni, depth) = self.rows[l];
                let key = self.tree.nodes[ni].key.clone();
                let expandable = !self.tree.nodes[ni].children.is_empty();
                if k == VK_RIGHT {
                    if expandable && self.collapsed.remove(&key) {
                        self.reflow();
                    } else if expandable && l + 1 < self.rows.len() {
                        self.select_row(l + 1, false, false);
                    }
                } else if expandable && !self.collapsed.contains(&key) {
                    self.collapsed.insert(key);
                    self.reflow();
                } else if let Some(p) = (0..l).rev().find(|&j| self.rows[j].1 < depth) {
                    self.select_row(p, false, false);
                }
            }
            VK_SPACE => {
                let nodes: Vec<usize> = self.rows.iter().map(|r| r.0).filter(|&k| self.selected.contains(&self.tree.nodes[k].key)).collect();
                if !nodes.is_empty() {
                    self.toggle_nodes(&nodes);
                }
            }
            VK_RETURN | VK_F4 => {
                if let Some(l) = lead {
                    let ni = self.rows[l].0;
                    match self.tree.nodes[ni].kind {
                        NodeKind::File(f) if k == VK_F4 => {
                            let p = self.abs(&self.changes[f]);
                            a.open_file(&p)
                        }
                        NodeKind::File(f) => self.open_change(a, f, false),
                        _ => {
                            let key = self.tree.nodes[ni].key.clone();
                            if !self.collapsed.remove(&key) {
                                self.collapsed.insert(key);
                            }
                            self.reflow();
                        }
                    }
                }
            }
            VK_D if m.ctrl => {
                if let Some(&f) = self.selected_files().first() {
                    self.open_change(a, f, true)
                }
            }
            VK_A if m.ctrl => {
                self.selected = self.rows.iter().map(|r| self.tree.nodes[r.0].key.clone()).collect();
            }
            VK_C if m.ctrl => {
                self.menu_files = self.selected_files();
                self.files_action(a, if m.shift { A_COPY_PATH } else { A_COPY_NAME });
            }
            VK_DELETE => {
                let files = self.selected_files();
                if !files.is_empty() && files.iter().all(|&i| self.changes[i].kind() == Some(Kind::Untracked)) {
                    self.menu_files = files;
                    self.files_action(a, A_DELETE);
                }
            }
            VK_ADD | VK_OEM_PLUS if m.ctrl => {
                self.collapsed.clear();
                self.reflow();
            }
            VK_SUBTRACT | VK_OEM_MINUS if m.ctrl => {
                self.click(a, TB_COLLAPSE, 0.0, 0.0, 1);
            }
            _ => return false,
        }
        true
    }

    fn char(&mut self, _: &mut App, c: char) -> bool {
        if self.stash_tab || !self.msg_focus {
            return false;
        }
        self.empty_error = false;
        self.message.char(c)
    }

    fn wheel(&mut self, _: &mut App, x: f32, y: f32, l: f32) {
        if self.stash_tab {
            if self.stash_list_r.contains(x, y) {
                self.stash_scroll = (self.stash_scroll + l * ST_ROW_H).max(0.0);
            } else {
                self.stash_files_scroll = (self.stash_files_scroll + l * ST_ROW_H).max(0.0);
            }
        } else if self.msg_r.contains(x, y) {
            self.message.scroll_y = (self.message.scroll_y + l * 20.0).max(0.0);
        } else if self.preview && x > self.tree_r.r() {
            self.preview_scroll = (self.preview_scroll + l * 18.0 * 3.0).max(0.0);
        } else {
            self.scroll = (self.scroll + l * ROW_H).max(0.0);
        }
    }

    fn text_cursor(&self, id: u32) -> bool {
        id == MSG
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn pretty_time() {
        let now = 1_700_000_000;
        assert_eq!(super::format_time(now - 10, now), "Moments ago");
        assert_eq!(super::format_time(now - 600, now), "10 min ago");
        assert_eq!(super::civil(0), (1970, 1, 1));
        assert_eq!(super::civil(19723), (2024, 1, 1));
        assert_eq!(super::days(2024, 1, 1), 19723);
    }
}
