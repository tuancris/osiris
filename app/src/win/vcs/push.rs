//! The Push dialog: outgoing commits of every repository with an editable target, the files
//! they change, force / tags / upstream options, and what to do when the remote rejects.

use super::cmds::text_of;
use super::files::{FileTree, parse_status};
use super::form::{Ask, Check, check};
use super::git::{self, Res, git};
use super::ops::{self, exec};
use super::repo;
use crate::icons;
use crate::win::{
    app::{App, Hit},
    diff::{DiffRequest, DiffSet, DiffSide, Rev, open_diff},
    gfx::{Align, Font, R},
    input::{Mods, mods},
    menu::{Action, MenuItem},
    panel::Dialog,
    ui::TextField,
};
use std::{
    any::Any,
    path::{Path, PathBuf},
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const OK: u32 = 1;
const CANCEL: u32 = 2;
const FORCE: u32 = 3;
const HOOKS: u32 = 4;
const UPSTREAM: u32 = 5;
const TAGS: u32 = 6;
const TAGS_MODE: u32 = 7;
const BY_DIR: u32 = 8;
const SPLIT: u32 = 9;
const REMOTE: u32 = 100;
const TARGET: u32 = 400;
const CHECK: u32 = 700;
const ROW: u32 = 1000;
const FILE: u32 = 500_000;
const A_REMOTE: u32 = 1_000_000;
const A_TAGS: u32 = 2_000_000;
const ROW_H: f32 = 24.0;
const LIMIT: usize = 1000;

#[derive(Clone, Debug)]
pub struct Commit {
    pub hash: String,
    pub subject: String,
}

/// What a repository would push.
#[derive(Clone, Debug, Default)]
pub struct Outgoing {
    pub commits: Vec<Commit>,
    /// The target branch does not exist on the remote yet.
    pub new_branch: bool,
}

struct Entry {
    root: PathBuf,
    name: String,
    branch: String,
    remotes: Vec<String>,
    remote: usize,
    target: TextField,
    upstream: Option<String>,
    on: bool,
    open: bool,
    /// None while loading.
    out: Option<Res<Outgoing>>,
    /// Counts the requests: only the last answer is used.
    asked: u32,
    error: Option<String>,
}

impl Entry {
    fn remote(&self) -> &str {
        self.remotes.get(self.remote).map(String::as_str).unwrap_or("")
    }
    fn commits(&self) -> &[Commit] {
        match &self.out {
            Some(Ok(o)) => &o.commits,
            _ => &[],
        }
    }
    fn is_new(&self) -> bool {
        matches!(&self.out, Some(Ok(o)) if o.new_branch)
    }
    fn tracked(&self) -> bool {
        self.upstream.as_deref() == Some(format!("{}/{}", self.remote(), self.target.text.trim()).as_str())
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Row {
    Repo(usize),
    Commit(usize, usize),
    Note(usize),
}

pub struct Push {
    repos: Vec<Entry>,
    rows: Vec<Row>,
    sel: usize,
    scroll: f32,
    list: R,
    files: FileTree,
    files_for: String,
    /// The user chose a row: a commit then shows its own files instead of everything pushed.
    explicit: bool,
    files_error: Option<String>,
    files_focus: bool,
    /// The target field being edited.
    field: Option<usize>,
    field_rs: Vec<R>,
    force: bool,
    hooks: bool,
    has_hook: bool,
    set_upstream: bool,
    tags: bool,
    current_tags: bool,
    split: f32,
    body: R,
    dragging: bool,
    loading: bool,
    done: bool,
}

/// Commits of `branch` that `remote/target` does not have.
pub fn outgoing(root: &Path, branch: &str, remote: &str, target: &str) -> Res<Outgoing> {
    let there = format!("refs/remotes/{remote}/{target}");
    let new_branch = git(root, &["rev-parse", "--verify", "--quiet", &there]).is_err();
    let mut args: Vec<String> = vec!["log".into(), format!("-n{LIMIT}"), "--format=%H%x1f%s".into(), format!("refs/heads/{branch}")];
    if new_branch {
        args.extend(["--not".into(), format!("--remotes={remote}")]);
    } else {
        args.push(format!("^{there}"));
    }
    args.push("--".into());
    let s = git(root, &args.iter().map(String::as_str).collect::<Vec<_>>())?;
    let commits = s.lines().filter_map(|l| l.split_once('\u{1f}')).map(|(h, s)| Commit { hash: h.into(), subject: s.into() }).collect();
    Ok(Outgoing { commits, new_branch })
}

/// Files the commits change, each once with its overall status.
fn changed_files(root: &Path, commits: &[String]) -> Res<Vec<(char, String)>> {
    let input: String = commits.iter().map(|c| format!("{c}\n")).collect();
    let (ok, out, err) = git::git_raw(root, &["diff-tree", "--stdin", "-r", "--root", "-m", "--first-parent", "--no-commit-id", "--no-renames", "--name-status", "-z"], &[], Some(input.as_bytes()))?;
    if !ok {
        return Err(err);
    }
    let mut v: Vec<(char, String)> = Vec::new();
    // Newest first: the newest status wins, a file added on the way stays added.
    for (s, p) in parse_status(&String::from_utf8_lossy(&out)) {
        match v.iter_mut().find(|x| x.1 == p) {
            Some(x) if s == 'A' && x.0 == 'M' => x.0 = 'A',
            Some(_) => {}
            None => v.push((s, p)),
        }
    }
    v.sort_by_key(|x| x.1.to_lowercase());
    Ok(v)
}

/// Opens the dialog for all repositories, or for one repository and branch.
pub fn open(a: &mut App, root: Option<PathBuf>, branch: Option<String>) {
    let mut all = repo::roots(a);
    if all.is_empty() {
        a.notice("No Git repository", "Open a project under Git first.", 1, vec![]);
        return;
    }
    if let Some(r) = &root {
        all.retain(|x| x.0 == *r);
    }
    a.save_all();
    let d = Push {
        repos: vec![],
        rows: vec![],
        sel: 0,
        scroll: 0.0,
        list: R::default(),
        files: FileTree { by_dir: crate::state::get("vcs.push.groupByDir").as_deref() != Some("0"), ..Default::default() },
        files_for: String::new(),
        explicit: false,
        files_error: None,
        files_focus: false,
        field: None,
        field_rs: vec![],
        force: false,
        hooks: true,
        has_hook: false,
        set_upstream: false,
        tags: false,
        current_tags: false,
        split: 0.0,
        body: R::default(),
        dragging: false,
        loading: true,
        done: false,
    };
    let multi = all.len() > 1;
    a.open_dialog(Box::new(d));
    ops::run(
        a,
        move || {
            all.into_iter()
                .filter_map(|(root, name)| {
                    let r = repo::load(&root, false).ok()?;
                    let b = branch.clone().or(r.branch.clone());
                    let hook = git(&root, &["rev-parse", "--git-path", "hooks/pre-push"]).is_ok_and(|p| root.join(p.trim()).exists());
                    Some((root, name, b, r, hook))
                })
                .collect::<Vec<_>>()
        },
        move |a, v| {
            with(a, |d, a| {
                d.loading = false;
                for (root, name, branch, r, hook) in v {
                    d.has_hook |= hook;
                    let up = branch.as_ref().and_then(|b| r.local.iter().find(|x| &x.name == b)).and_then(|b| b.upstream.clone());
                    let remotes: Vec<String> = r.remotes.iter().map(|x| x.0.clone()).collect();
                    let (remote, target) = match &up {
                        Some(u) => {
                            let (x, b) = r.split_remote(u);
                            (x.to_string(), b.to_string())
                        }
                        None => (r.default_remote().unwrap_or_default().to_string(), branch.clone().unwrap_or_default()),
                    };
                    let error = if r.head_commit.is_none() {
                        Some("No commits yet".to_string())
                    } else if branch.is_none() {
                        Some("HEAD is detached: check out a branch to push".into())
                    } else if remotes.is_empty() {
                        Some("No remotes".into())
                    } else {
                        None
                    };
                    d.repos.push(Entry {
                        root,
                        name,
                        branch: branch.unwrap_or_default(),
                        remote: remotes.iter().position(|x| *x == remote).unwrap_or(0),
                        remotes,
                        target: TextField::new(target),
                        upstream: up,
                        on: error.is_none(),
                        open: !multi,
                        out: None,
                        asked: 0,
                        error,
                    });
                }
                d.field_rs = vec![R::default(); d.repos.len()];
                d.rebuild();
                for i in 0..d.repos.len() {
                    d.ask(a, i);
                }
            })
        },
    );
}

fn with(a: &mut App, f: impl FnOnce(&mut Push, &mut App)) {
    a.with_dialog(|d, a| {
        if let Some(p) = d.as_any().downcast_mut::<Push>() {
            f(p, a);
        }
    });
}

impl Push {
    fn multi(&self) -> bool {
        self.repos.len() > 1
    }
    fn rebuild(&mut self) {
        self.rows.clear();
        for (i, r) in self.repos.iter().enumerate() {
            if self.repos.len() > 1 {
                self.rows.push(Row::Repo(i));
                if !r.open {
                    continue;
                }
            }
            if r.commits().is_empty() || r.is_new() {
                self.rows.push(Row::Note(i));
            }
            self.rows.extend((0..r.commits().len()).map(|k| Row::Commit(i, k)));
        }
        self.sel = self.sel.min(self.rows.len().saturating_sub(1));
    }

    /// Reads the outgoing commits of repository `i` for its current target.
    fn ask(&mut self, a: &mut App, i: usize) {
        let Some(e) = self.repos.get_mut(i) else { return };
        if e.error.is_some() {
            return;
        }
        e.asked += 1;
        let (asked, root, branch, remote, target) = (e.asked, e.root.clone(), e.branch.clone(), e.remote().to_string(), e.target.text.trim().to_string());
        ops::run(a, move || outgoing(&root, &branch, &remote, &target), move |a, r| {
            with(a, |d, a| {
                let Some(e) = d.repos.get_mut(i).filter(|e| e.asked == asked) else { return };
                e.out = Some(r);
                // A repository with nothing to push is not part of the push.
                if d.repos.len() > 1 {
                    let e = &mut d.repos[i];
                    e.on = !e.commits().is_empty() || e.is_new();
                }
                d.rebuild();
                if d.repos.len() == 1 {
                    d.sel = 0;
                }
                d.load_files(a);
            })
        });
    }

    /// Repository and commits the selection stands for: one commit, or all of the repository.
    fn chosen(&self) -> Option<(usize, Vec<String>)> {
        match *self.rows.get(self.sel)? {
            Row::Commit(r, k) if self.explicit => Some((r, vec![self.repos[r].commits()[k].hash.clone()])),
            Row::Commit(r, _) | Row::Repo(r) | Row::Note(r) => Some((r, self.repos[r].commits().iter().map(|c| c.hash.clone()).collect())),
        }
    }

    fn load_files(&mut self, a: &mut App) {
        let Some((r, commits)) = self.chosen() else { return };
        let key = format!("{r}:{}:{}", commits.len(), commits.first().cloned().unwrap_or_default());
        if self.files_for == key {
            return;
        }
        self.files_for = key.clone();
        self.files_error = None;
        if commits.is_empty() {
            self.files.set(vec![]);
            return;
        }
        let root = self.repos[r].root.clone();
        ops::run(a, move || changed_files(&root, &commits), move |a, res| {
            with(a, |d, _| {
                if d.files_for == key {
                    match res {
                        Ok(f) => d.files.set(f),
                        Err(e) => d.files_error = Some(e),
                    }
                }
            })
        });
    }

    fn select(&mut self, a: &mut App, i: usize) {
        self.sel = i.min(self.rows.len().saturating_sub(1));
        self.explicit = true;
        let y = self.sel as f32 * ROW_H;
        self.scroll = self.scroll.min(y).max(y + ROW_H - self.list.h.max(ROW_H));
        self.load_files(a);
    }

    fn show_diff(&mut self, a: &mut App) {
        let Some((r, commits)) = self.chosen() else { return };
        let Some(at) = self.files.selected_file() else { return };
        let (Some(new), Some(old)) = (commits.first().cloned(), commits.last().cloned()) else { return };
        let root = self.repos[r].root.clone();
        let files = self.files.files.clone();
        let path = files[at].1.clone();
        ops::run(a, move || range_diff(&root, &format!("{old}^"), &new, &files), move |a, res| match res {
            Ok(v) if !v.is_empty() => {
                let selected = v.iter().position(|f| f.0 == path).unwrap_or(0);
                // The diff takes the dialog's place; closing it brings the Push dialog back.
                if let Some(d) = a.dialog.take_if(|d| d.as_any().is::<Push>()) {
                    ops::set_parent(d);
                }
                open_diff(a, DiffSet { title: "Push".into(), files: v.into_iter().map(|f| f.1).collect(), selected });
            }
            Ok(_) => a.flash("Binary files cannot be compared"),
            Err(e) => a.flash(e),
        });
    }

    fn protected(&self) -> bool {
        self.repos.iter().any(|r| r.on && repo::is_protected(r.target.text.trim()))
    }

    fn can_push(&self) -> bool {
        let mut any = false;
        for r in self.repos.iter().filter(|r| r.on) {
            if r.error.is_some() || r.target.text.trim().is_empty() || super::forms::bad_name(r.target.text.trim()).is_some() {
                return false;
            }
            let Some(Ok(o)) = &r.out else { return false };
            any |= !o.commits.is_empty() || o.new_branch || self.tags || self.force || self.set_upstream && !r.tracked();
        }
        any && ops::busy().is_none()
    }

    fn push(&mut self, a: &mut App) {
        if !self.can_push() {
            return;
        }
        let jobs: Vec<Job> = self
            .repos
            .iter()
            .filter(|r| r.on)
            .map(|r| {
                let mut args: Vec<String> = vec!["push".into(), "--porcelain".into()];
                if self.force && !self.protected() {
                    args.push("--force-with-lease".into());
                }
                if !self.hooks {
                    args.push("--no-verify".into());
                }
                if self.tags {
                    args.push(if self.current_tags { "--follow-tags" } else { "--tags" }.into());
                }
                if r.is_new() && r.upstream.is_none() || self.set_upstream {
                    args.push("--set-upstream".into());
                }
                let target = r.target.text.trim().to_string();
                args.extend(["--".into(), r.remote().to_string(), format!("refs/heads/{}:refs/heads/{target}", r.branch)]);
                Job { root: r.root.clone(), branch: r.branch.clone(), remote: r.remote().into(), target, commits: r.commits().len(), args }
            })
            .collect();
        self.done = true;
        run(a, jobs);
    }
}

/// `(path, diff)` of files between two revisions; binary ones are left out.
pub fn range_diff(root: &Path, old: &str, new: &str, files: &[(char, String)]) -> Res<Vec<(String, DiffRequest)>> {
    let files = &files[..files.len().min(super::cmds::MAX_DIFF)];
    let specs: Vec<String> = files.iter().flat_map(|(_, p)| [format!("{old}:{p}"), format!("{new}:{p}")]).collect();
    let short = |s: &str| if s.len() >= 40 { format!("{}{}", &s[..8], if s.ends_with('^') { "^" } else { "" }) } else { s.to_string() };
    let mut b = git::blobs(root, &specs)?.into_iter();
    let mut v = Vec::new();
    for (_, p) in files {
        let (l, r) = (b.next().flatten(), b.next().flatten());
        if let (Some(l), Some(r)) = (text_of(l), text_of(r)) {
            v.push((p.clone(), DiffRequest { path: root.join(p), left: DiffSide { title: short(old), text: l }, right: DiffSide { title: short(new), text: r }, right_editable: false, revs: [Rev::at(old, &root.join(p)), Rev::at(new, &root.join(p))] }));
        }
    }
    Ok(v)
}

// ------------------------------------------------------------------ pushing

#[derive(Clone)]
pub struct Job {
    pub root: PathBuf,
    pub branch: String,
    pub remote: String,
    pub target: String,
    pub commits: usize,
    pub args: Vec<String>,
}

/// Only a single non-fast-forward rejection of the requested branch is recoverable.
fn rejected(report: &str, branch: &str, target: &str) -> bool {
    let expected = format!("refs/heads/{branch}:refs/heads/{target}");
    let mut found = false;
    for line in report.lines() {
        let mut fields = line.splitn(3, '\t');
        let (Some(flag), Some(refs), Some(reason)) = (fields.next(), fields.next(), fields.next()) else { continue };
        if flag == "!" {
            if found || refs != expected || !matches!(reason, "[rejected] (non-fast-forward)" | "[rejected] (fetch first)") {
                return false;
            }
            found = true;
        } else if refs == expected && matches!(flag, " " | "+" | "*" | "-") {
            // A different push URL already accepted this branch.
            return false;
        }
    }
    found
}

fn tracks_target(j: &Job) -> bool {
    let source = format!("refs/heads/{}", j.branch);
    let expected = format!("*\t{}\trefs/heads/{}", j.remote, j.target);
    git(&j.root, &["for-each-ref", "--format=%(HEAD)%09%(upstream:remotename)%09%(upstream:remoteref)", &source])
        .is_ok_and(|s| s.trim_end() == expected)
}

/// Pushes every job; only rejected tracked branches can be updated and pushed again.
pub fn run(a: &mut App, jobs: Vec<Job>) {
    attempt(a, jobs, 1, None);
}

fn attempt(a: &mut App, jobs: Vec<Job>, number: usize, method: Option<bool>) {
    let work = jobs.clone();
    ops::change(
        a,
        "Push",
        move || {
            // Each repository reports for itself: one failure must not hide the others.
            let mut lines = Vec::new();
            for (i, j) in work.iter().enumerate() {
                let r = exec(&j.root, &j.args.iter().map(String::as_str).collect::<Vec<_>>());
                lines.push(match r {
                    Ok(_) => format!("{i}\u{1f}ok\u{1f}"),
                    Err(e) => format!("{i}\u{1f}{}\u{1f}{e}", if number < 10 && rejected(&e, &j.branch, &j.target) && tracks_target(j) { "rejected" } else { "failed" }),
                });
            }
            Ok(lines.join("\u{1e}"))
        },
        move |a, r| {
            let text = match r {
                Ok(t) => t,
                Err(e) => return ops::failed(a, "Push", &e),
            };
            let (mut ok, mut bad, mut again) = (Vec::new(), Vec::new(), Vec::new());
            for l in text.split('\u{1e}') {
                let mut f = l.splitn(3, '\u{1f}');
                let (Some(j), Some(state), Some(e)) = (f.next().and_then(|i| i.parse().ok()).and_then(|i: usize| jobs.get(i)), f.next(), f.next()) else { continue };
                match state {
                    "ok" => ok.push(j.clone()),
                    // Forcing already meant to overwrite: a stale lease is a failure to report.
                    "rejected" if !j.args.iter().any(|a| a.starts_with("--force")) => again.push(j.clone()),
                    _ => bad.push(format!("{}{e}", if jobs.len() > 1 { format!("{}: ", j.root.file_name().unwrap_or_default().to_string_lossy()) } else { String::new() })),
                }
            }
            if !ok.is_empty() {
                let what = |j: &Job| {
                    let n = match j.commits {
                        0 => j.branch.clone(),
                        1 => "1 commit".into(),
                        n => format!("{n} commits"),
                    };
                    format!("{n} to {}/{}", j.remote, j.target)
                };
                if ok.len() == 1 {
                    a.notice(format!("Pushed {}", what(&ok[0])), "", 0, vec![]);
                } else {
                    a.notice(format!("Pushed {} repositories", ok.len()), ok.iter().map(|j| format!("{}: {}", repo::name_of(a, &j.root), what(j))).collect::<Vec<_>>().join("\n"), 0, vec![]);
                }
            }
            if !bad.is_empty() {
                ops::failed(a, "Push", &bad.join("\n"));
            }
            if !again.is_empty() {
                if let Some(rebase) = method {
                    return update_and_push(a, again, rebase, number + 1);
                }
                let g = crate::state::options();
                if g.vcs.git.auto_update_on_push_rejected {
                    return update_and_push(a, again, g.vcs.git.update_method == "rebase", number + 1);
                }
                let names = again.iter().map(|j| format!("{}/{}", j.remote, j.target)).collect::<Vec<_>>().join(", ");
                let (x, y) = (again.clone(), again);
                Ask::new("Push Rejected", format!("{names} has commits you do not have locally. Remote changes need to be merged before pushing.\nUpdate the current branch and push again?"))
                    .button("Merge", move |a| update_and_push(a, x, false, number + 1))
                    .button("Rebase", move |a| update_and_push(a, y, true, number + 1))
                    .cancel("Cancel")
                    .open(a);
            }
        },
    );
}

fn update_and_push(a: &mut App, jobs: Vec<Job>, rebase: bool, number: usize) {
    let work = jobs.clone();
    ops::change(
        a,
        "Update before push",
        move || {
            for j in &work {
                if !tracks_target(j) {
                    return Err(format!("{} must be checked out and tracking {}/{} before updating.", j.branch, j.remote, j.target));
                }
                exec(&j.root, &["pull", if rebase { "--rebase" } else { "--no-rebase" }, "--no-edit", "--autostash", "--", &j.remote, &format!("refs/heads/{}", j.target)])?;
            }
            Ok(String::new())
        },
        move |a, r| match r {
            Ok(_) => attempt(a, jobs, number, Some(rebase)),
            Err(e) => ops::failed(a, "Update", &e),
        },
    );
}

// ------------------------------------------------------------------ dialog

impl Dialog for Push {
    fn title(&self) -> String {
        match self.repos.as_slice() {
            [r] if r.error.is_none() => format!("Push Commits to {}/{}", r.remote(), r.target.text.trim()),
            _ => "Push Commits".into(),
        }
    }
    fn size(&self) -> (f32, f32) {
        (if self.multi() { 1000.0 } else { 800.0 }, 500.0)
    }
    fn min_size(&self) -> (f32, f32) {
        (640.0, 320.0)
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        self.body = b;
        let x0 = b.x + 12.0;
        let mut top = b.y - 6.0;
        let foot = b.b() - 58.0;
        if self.loading || self.repos.is_empty() {
            a.ui_empty(R::new(b.x, b.y, b.w, foot - b.y), if self.loading { "Loading commits…" } else { "No repositories" }, &[]);
        }
        let multi = self.multi();
        if self.repos.len() == 1 {
            self.paint_target(a, 0, x0, top, 28.0);
            top += 36.0;
        }
        if self.split == 0.0 {
            self.split = if multi { 0.585 } else { 0.5 };
        }
        let mid = b.x + (b.w * self.split).clamp(200.0, b.w - 200.0);
        let left = R::new(x0, top, mid - x0 - 6.0, foot - top - 8.0);
        a.gfx.stroke_round(left, 4.0, t.border_popup, 1.0);
        let list = left.inset(6.0, 6.0);
        self.list = list;
        self.scroll = self.scroll.clamp(0.0, (self.rows.len() as f32 * ROW_H - list.h).max(0.0));
        a.gfx.clip(list);
        let first = (self.scroll / ROW_H) as usize;
        for i in first..(first + (list.h / ROW_H) as usize + 2).min(self.rows.len()) {
            let row = self.rows[i];
            let rr = R::new(list.x, list.y + i as f32 * ROW_H - self.scroll, list.w, ROW_H);
            let h = Hit::Dialog(ROW + i as u32);
            if self.sel == i {
                a.gfx.fill_round(rr, 4.0, if self.files_focus || self.field.is_some() { t.tree_selected_inactive } else { t.tree_selected });
            } else if a.hover_is(h) {
                a.gfx.fill_round(rr, 4.0, t.tree_hover);
            }
            a.push_hit(R::new(rr.x, rr.y.max(list.y), rr.w, rr.b().min(list.b()) - rr.y.max(list.y)), h);
            let indent = if multi { 48.0 } else { 8.0 };
            let line = |a: &App, s: &str, c: u32| a.gfx.text(s, R::new(rr.x + indent, rr.y, rr.w - indent - 6.0, ROW_H), Font::Ui13, c, Align::Left);
            match row {
                Row::Repo(r) => {
                    let e = &self.repos[r];
                    a.gfx.icon(if e.open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, rr.x + 4.0, rr.y + 4.0, 16.0);
                    let c = Check { key: "", text: String::new(), on: e.on, enabled: e.error.is_none() };
                    check(a, rr.x + 23.0, rr.y, &c, Hit::Dialog(CHECK + r as u32));
                    a.gfx.fill_round(R::new(rr.x + 46.0, rr.y + 6.0, 11.0, 11.0), 2.0, repo::color(&e.root));
                    let w = a.gfx.measure(&e.name, Font::Ui13);
                    a.gfx.text(&e.name, R::new(rr.x + 62.0, rr.y, w + 2.0, ROW_H), Font::Ui13, t.fg_strong, Align::Left);
                    self.paint_target(a, r, rr.x + 62.0 + w + 7.0, rr.y, ROW_H);
                }
                Row::Commit(r, k) => {
                    let s = self.repos[r].commits()[k].subject.clone();
                    line(a, &s, t.fg_strong);
                }
                Row::Note(r) => {
                    let e = &self.repos[r];
                    let (s, c) = match (&e.error, &e.out) {
                        (Some(x), _) => (x.clone(), t.warning),
                        (_, None) => ("Loading commits…".into(), t.fg_muted),
                        (_, Some(Err(x))) => (x.clone(), t.danger),
                        (_, Some(Ok(o))) if o.new_branch && e.upstream.is_none() => (format!("{} has no upstream: it will be pushed as a new branch and tracked", e.branch), t.fg_muted),
                        (_, Some(Ok(o))) if o.new_branch => ("New branch on the remote".into(), t.fg_muted),
                        _ => ("No commits to push".into(), t.fg_muted),
                    };
                    line(a, &s, c);
                }
            }
        }
        a.gfx.unclip();
        a.ui_vscroll(left, self.rows.len() as f32 * ROW_H + 12.0, self.scroll, None);
        // Changed files.
        a.gfx.fill(R::new(mid, top - 4.0, 1.0, foot - top), t.border_popup);
        a.push_hit(R::new(mid - 3.0, top, 7.0, foot - top - 8.0), Hit::Dialog(SPLIT));
        let right = R::new(mid + 8.0, top, b.r() - mid - 20.0, foot - top - 8.0);
        let n = self.chosen().map_or(0, |c| c.1.len());
        a.gfx.text(&format!("in {n} commit{}", if n == 1 { "" } else { "s" }), R::new(right.x + 6.0, right.y, right.w - 40.0, 24.0), Font::Ui13, t.fg_muted, Align::Left);
        let gr = R::new(right.r() - 24.0, right.y, 24.0, 24.0);
        if self.files.by_dir {
            a.gfx.fill_round(gr, 4.0, t.tree_selected);
        }
        a.ui_icon_button(gr.x, gr.y, icons::FOLDER, Hit::Dialog(BY_DIR), true);
        let fr = R::new(right.x, right.y + 28.0, right.w, right.h - 28.0);
        match &self.files_error {
            Some(e) => {
                a.gfx.paragraph(e, fr, Font::Ui13, t.danger);
            }
            None => {
                let ff = self.files_focus;
                self.files.paint(a, fr, ff, |i| Hit::Dialog(FILE + i))
            }
        }
        // Options and buttons.
        let y = b.b() - 44.0;
        let mut x = x0;
        let protected = self.protected();
        x += check(a, x, y + 2.0, &Check { key: "", text: "Force (with lease)".into(), on: self.force && !protected, enabled: !protected }, Hit::Dialog(FORCE)) + 8.0;
        if self.has_hook {
            x += check(a, x, y + 2.0, &Check { key: "", text: "Run Git hooks".into(), on: self.hooks, enabled: true }, Hit::Dialog(HOOKS)) + 8.0;
        }
        if !multi && self.repos.first().is_some_and(|r| !r.is_new() || r.upstream.is_some()) {
            x += check(a, x, y + 2.0, &Check { key: "", text: "Set upstream".into(), on: self.set_upstream, enabled: true }, Hit::Dialog(UPSTREAM)) + 8.0;
        }
        x += check(a, x, y + 2.0, &Check { key: "", text: "Push tags:".into(), on: self.tags, enabled: true }, Hit::Dialog(TAGS)) + 4.0;
        let mode = if self.current_tags { "Current Branch" } else { "All" };
        let w = a.gfx.measure(mode, Font::Ui13) + 38.0;
        if self.tags {
            a.ui_combo(R::new(x, y, w, 28.0), mode, Hit::Dialog(TAGS_MODE));
        } else {
            a.gfx.stroke_round(R::new(x, y, w, 28.0), 4.0, t.border_popup, 1.0);
            a.gfx.text(mode, R::new(x + 8.0, y, w - 30.0, 28.0), Font::Ui13, t.fg_faint, Align::Left);
        }
        let label = if self.force && !protected { "Force Push" } else { "Push" };
        let (cw, ow) = (a.button_w("Cancel"), a.button_w(label));
        a.ui_button(R::new(b.r() - 16.0 - cw - 10.0 - ow, y, ow, 28.0), label, true, self.can_push(), Hit::Dialog(OK));
        a.ui_button(R::new(b.r() - 16.0 - cw, y, cw, 28.0), "Cancel", false, true, Hit::Dialog(CANCEL));
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        if !(TARGET..CHECK).contains(&id) {
            self.end_edit(a);
        }
        self.dragging = id == SPLIT;
        match id {
            OK => self.push(a),
            CANCEL => self.done = true,
            FORCE => self.force = !self.force,
            HOOKS => self.hooks = !self.hooks,
            UPSTREAM => self.set_upstream = !self.set_upstream,
            TAGS => self.tags = !self.tags,
            TAGS_MODE => {
                let r = a.hit_rect(Hit::Dialog(TAGS_MODE));
                a.open_menu_below(vec![MenuItem::new("All", Action::Dialog(A_TAGS)).checked(!self.current_tags), MenuItem::new("Current Branch", Action::Dialog(A_TAGS + 1)).checked(self.current_tags)], r);
            }
            BY_DIR => {
                self.files.by_dir = !self.files.by_dir;
                crate::state::set("vcs.push.groupByDir", if self.files.by_dir { "1" } else { "0" });
                self.files.rebuild();
            }
            REMOTE..TARGET => {
                let i = id - REMOTE;
                let Some(e) = self.repos.get(i as usize) else { return };
                let items = e.remotes.iter().enumerate().map(|(k, n)| MenuItem::new(n, Action::Dialog(A_REMOTE + i * 1000 + k as u32)).checked(k == e.remote)).collect();
                let r = a.hit_rect(Hit::Dialog(id));
                a.open_menu_below(items, r);
            }
            TARGET..CHECK => {
                let i = (id - TARGET) as usize;
                if self.field != Some(i) {
                    self.end_edit(a);
                }
                self.field = Some(i);
                let r = self.field_rs[i];
                self.repos[i].target.click(a, r, x, y, mods().shift, n);
            }
            CHECK..ROW => {
                if let Some(e) = self.repos.get_mut((id - CHECK) as usize) {
                    e.on = !e.on;
                }
            }
            ROW..FILE => {
                self.files_focus = false;
                let i = (id - ROW) as usize;
                self.select(a, i);
                if let Some(Row::Repo(r)) = self.rows.get(i).copied()
                    && (n == 2 || x < self.list.x + 21.0)
                {
                    self.repos[r].open = !self.repos[r].open;
                    self.rebuild();
                }
            }
            FILE.. => {
                self.files_focus = true;
                if self.files.click((id - FILE) as usize, x, n) {
                    self.show_diff(a);
                }
            }
            _ => {}
        }
    }
    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            A_TAGS.. => self.current_tags = id > A_TAGS,
            A_REMOTE.. => {
                let (i, k) = (((id - A_REMOTE) / 1000) as usize, ((id - A_REMOTE) % 1000) as usize);
                self.repos[i].remote = k;
                self.ask(a, i);
            }
            _ => {}
        }
    }
    fn drag(&mut self, _a: &mut App, x: f32, _y: f32) {
        if self.dragging && self.body.w > 0.0 {
            self.split = ((x - self.body.x) / self.body.w).clamp(0.25, 0.75);
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        let key = VIRTUAL_KEY(vk);
        if let Some(i) = self.field {
            match key {
                VK_RETURN | VK_ESCAPE => {
                    self.end_edit(a);
                    return true;
                }
                _ => return self.repos[i].target.key(vk, m, a.hwnd),
            }
        }
        if key == VK_RETURN && m.ctrl {
            self.push(a);
            return true;
        }
        if self.files_focus {
            if key == VK_D && m.ctrl {
                self.show_diff(a);
                return true;
            }
            return match self.files.key(vk) {
                Some(diff) => {
                    if diff {
                        self.show_diff(a);
                    }
                    true
                }
                None => false,
            };
        }
        match key {
            VK_UP => self.select(a, self.sel.saturating_sub(1)),
            VK_DOWN => self.select(a, self.sel + 1),
            VK_LEFT | VK_RIGHT => {
                if let Some(Row::Repo(r)) = self.rows.get(self.sel).copied() {
                    self.repos[r].open = key == VK_RIGHT;
                    self.rebuild();
                }
            }
            VK_SPACE => {
                if let Some(Row::Repo(r)) = self.rows.get(self.sel).copied() {
                    self.repos[r].on = !self.repos[r].on && self.repos[r].error.is_none();
                }
            }
            _ => return false,
        }
        true
    }
    fn char(&mut self, _a: &mut App, c: char) -> bool {
        self.field.is_some_and(|i| self.repos[i].target.char(c))
    }
    fn wheel(&mut self, _a: &mut App, x: f32, _y: f32, l: f32) {
        if x < self.list.r() {
            self.scroll += l * ROW_H;
        } else {
            self.files.wheel(l);
        }
    }
    fn text_cursor(&self, id: u32) -> bool {
        (TARGET..CHECK).contains(&id)
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

impl Push {
    /// "main → origin ▾ / [main]"
    fn paint_target(&mut self, a: &mut App, i: usize, x: f32, y: f32, h: f32) {
        let t = a.theme;
        let single = self.repos.len() == 1;
        let e = &mut self.repos[i];
        let color = if single { t.fg_strong } else { t.fg_muted };
        let src = format!("{} →", e.branch);
        let mut x = x;
        let w = a.gfx.measure(&src, Font::Ui13);
        if let Some(err) = &e.error {
            if !single || e.branch.is_empty() || e.remotes.is_empty() {
                a.gfx.text(err, R::new(x, y, 300.0, h), Font::Ui13, t.warning, Align::Left);
                return;
            }
        }
        a.gfx.text(&src, R::new(x, y, w + 2.0, h), Font::Ui13, color, Align::Left);
        x += w + 8.0;
        let rw = a.gfx.measure(e.remote(), Font::Ui13);
        let r = R::new(x, y + 2.0, rw + 28.0, h - 4.0);
        let hit = Hit::Dialog(REMOTE + i as u32);
        if a.hover_is(hit) {
            a.gfx.fill_round(r, 4.0, t.toolbar_hover);
        }
        a.gfx.text(e.remote(), R::new(x + 6.0, y, rw + 2.0, h), Font::Ui13, t.fg_strong, Align::Left);
        a.gfx.icon(icons::CHEVRON_DOWN, t.dark, x + rw + 10.0, y + (h - 14.0) / 2.0, 14.0);
        a.push_hit(r, hit);
        x = r.r() + 3.0;
        a.gfx.text("/", R::new(x, y, 8.0, h), Font::Ui13, t.fg_muted, Align::Left);
        x += 9.0;
        let fw = if single { (self.body.r() - x - 16.0).min(330.0) } else { (a.gfx.measure(&e.target.text, Font::Ui13) + 24.0).clamp(84.0, (self.list.r() - x).max(84.0)) };
        let r = R::new(x, y + 1.0, fw, h - 2.0);
        if let Some(f) = self.field_rs.get_mut(i) {
            *f = r;
        }
        a.ui_field(&mut e.target, r, self.field == Some(i), Hit::Dialog(TARGET + i as u32));
        if super::forms::bad_name(e.target.text.trim()).is_some() {
            a.gfx.stroke_round(r, 4.0, t.danger, 2.0);
        }
    }
    /// The target was edited: its outgoing commits are different ones.
    fn end_edit(&mut self, a: &mut App) {
        if let Some(i) = self.field.take() {
            self.repos[i].out = None;
            self.ask(a, i);
            self.rebuild();
        }
    }
}

#[cfg(test)]
impl Push {
    pub fn subjects(&self) -> Vec<String> {
        self.repos.iter().flat_map(|r| r.commits()).map(|c| c.subject.clone()).collect()
    }
    pub fn paths(&self) -> Vec<String> {
        self.files.files.iter().map(|f| f.1.clone()).collect()
    }
    pub fn ready(&self) -> bool {
        self.can_push()
    }
}

#[test]
fn only_retry_single_branch_divergence() {
    let report = "!\trefs/heads/topic:refs/heads/review\t[rejected] (fetch first)";
    let retry = |s: &str| rejected(s, "topic", "review");
    assert!(retry(report));
    assert!(retry(&report.replace("fetch first", "non-fast-forward")));
    assert!(!retry(&report.replace("fetch first", "stale info")));
    assert!(!retry(&report.replace("review", "other")));
    assert!(!retry(&format!("{report}\n!\trefs/tags/v1:refs/tags/v1\t[rejected] (already exists)")));
    assert!(!retry(&format!("*\trefs/heads/topic:refs/heads/review\t[new branch]\n{report}")));
}
