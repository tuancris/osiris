//! Commands on branches and tags, shared by the branches popup, the Git log's branch tree and
//! the commit menu: the context menu for a ref and what each entry runs.

use super::form::Ask;
use super::git::{self, Res};
use super::ops::{self, exec};
use super::repo::{self, Ref, RefKind, Repo, Stopped};
use super::{forms, ic};
use crate::icons;
use crate::win::{
    app::{App, Tool},
    diff::{DiffRequest, DiffSet, DiffSide, Rev, open_diff},
    menu::{Action, MenuItem},
};
use std::path::{Path, PathBuf};

#[derive(Clone, PartialEq, Debug)]
pub enum Cmd {
    Update,
    Commit,
    Push,
    Fetch,
    Incoming,
    NewWorktree(Option<Ref>),
    NewBranch(Option<Ref>),
    CheckoutRevision,
    Checkout(Ref),
    CheckoutUpdate(Ref),
    CheckoutRebase(Ref),
    Compare(Ref),
    DiffWorktree(Ref),
    History(Ref),
    Rebase(Ref),
    Merge(Ref),
    PullInto(Ref, bool),
    UpdateBranch(Ref),
    PushBranch(Ref),
    PushTag(Ref, String),
    Rename(Ref),
    Copy(Ref),
    Favorite(Ref),
    Delete(Ref),
    Continue(Stopped),
    Skip(Stopped),
    Abort(Stopped),
    Resolve,
}

/// The menu of a branch or tag. `make` turns a command into the action the owner understands.
pub fn ref_menu(repo: &Repo, r: &Ref, fav: bool, make: &mut dyn FnMut(Cmd) -> Action) -> Vec<MenuItem> {
    let cur = repo.head_label();
    let n = r.name.clone();
    let is_cur = r.kind == RefKind::Local && repo.branch.as_deref() == Some(n.as_str());
    let branch = repo.local.iter().find(|b| r.kind == RefKind::Local && b.name == n);
    let upstream = branch.and_then(|b| b.upstream.clone()).filter(|_| !branch.is_some_and(|b| b.gone));
    let mut v: Vec<MenuItem> = Vec::new();
    let mut item = |l: String, c: Cmd| MenuItem::new(l, make(c));
    let has_commit = repo.head_commit.is_some();
    if r.kind == RefKind::Tag {
        v.push(item("Checkout".into(), Cmd::Checkout(r.clone())));
        v.push(item(format!("New Branch from '{n}'…"), Cmd::NewBranch(Some(r.clone()))).icon(icons::BRANCH));
        v.push(item(format!("New Worktree from '{n}'…"), Cmd::NewWorktree(Some(r.clone()))).icon(icons::FOLDER));
        v.push(MenuItem::sep());
        v.push(item("Compare with Current".into(), Cmd::Compare(r.clone())).icon(ic::DIFF));
        v.push(item("Show Diff with Working Tree".into(), Cmd::DiffWorktree(r.clone())));
        v.push(item("Show History".into(), Cmd::History(r.clone())).icon(icons::HISTORY));
        v.push(item(format!("Merge '{n}' into Current"), Cmd::Merge(r.clone())));
        v.push(MenuItem::sep());
        v.push(item("Delete".into(), Cmd::Delete(r.clone())).icon(icons::DELETE));
        if !repo.remotes.is_empty() {
            v.push(MenuItem::sep());
            for (rem, _) in &repo.remotes {
                v.push(item(format!("Push to {rem}"), Cmd::PushTag(r.clone(), rem.clone())).icon(ic::PUSH));
            }
        }
        return v;
    }
    if !is_cur {
        v.push(item("Checkout".into(), Cmd::Checkout(r.clone())));
        if r.kind == RefKind::Local {
            v.push(item("Checkout and Update".into(), Cmd::CheckoutUpdate(r.clone())).enabled(upstream.is_some()));
        }
    }
    v.push(item(format!("New Branch from '{n}'…"), Cmd::NewBranch(Some(r.clone()))).icon(icons::BRANCH).enabled(has_commit));
    v.push(item(format!("New Worktree from '{n}'…"), Cmd::NewWorktree(Some(r.clone()))).icon(icons::FOLDER).enabled(has_commit));
    if !is_cur {
        v.push(item(format!("Checkout and Rebase onto '{cur}'"), Cmd::CheckoutRebase(r.clone())));
    }
    v.push(MenuItem::sep());
    if !is_cur {
        v.push(item(format!("Compare with '{cur}'"), Cmd::Compare(r.clone())).icon(ic::DIFF));
    }
    v.push(item("Show Diff with Working Tree".into(), Cmd::DiffWorktree(r.clone())).enabled(has_commit));
    v.push(item("Show History".into(), Cmd::History(r.clone())).icon(icons::HISTORY).enabled(has_commit));
    v.push(MenuItem::sep());
    if !is_cur {
        v.push(item(format!("Rebase '{cur}' onto '{n}'"), Cmd::Rebase(r.clone())));
        v.push(item(format!("Merge '{n}' into '{cur}'"), Cmd::Merge(r.clone())));
        if r.kind == RefKind::Remote {
            v.push(MenuItem::sep());
            v.push(item(format!("Pull into '{cur}' Using Rebase"), Cmd::PullInto(r.clone(), true)));
            v.push(item(format!("Pull into '{cur}' Using Merge"), Cmd::PullInto(r.clone(), false)));
        }
        v.push(MenuItem::sep());
    }
    if r.kind == RefKind::Local {
        v.push(item("Update".into(), Cmd::UpdateBranch(r.clone())).icon(ic::UPDATE).enabled(upstream.is_some()));
        v.push(item("Push…".into(), Cmd::PushBranch(r.clone())).icon(ic::PUSH).enabled(has_commit));
        if let Some(u) = &upstream {
            let t = Ref::remote(u);
            v.push(MenuItem::sub(
                format!("Tracked Branch '{u}'"),
                vec![
                    item("Checkout".into(), Cmd::Checkout(t.clone())),
                    item(format!("Compare with '{cur}'"), Cmd::Compare(t.clone())),
                    item("Show Diff with Working Tree".into(), Cmd::DiffWorktree(t.clone())),
                    MenuItem::sep(),
                    item(format!("Rebase '{cur}' onto '{u}'"), Cmd::Rebase(t.clone())),
                    item(format!("Merge '{u}' into '{cur}'"), Cmd::Merge(t.clone())),
                ],
            ));
        }
        v.push(MenuItem::sep());
        v.push(item("Rename…".into(), Cmd::Rename(r.clone())));
    }
    v.push(item("Copy Branch Name".into(), Cmd::Copy(r.clone())).icon(icons::COPY));
    v.push(item(if fav { "Remove from Favorites" } else { "Add to Favorites" }.into(), Cmd::Favorite(r.clone())).icon(if fav { ic::STAR_OFF } else { ic::STAR }));
    if !is_cur {
        v.push(item("Delete".into(), Cmd::Delete(r.clone())).icon(icons::DELETE));
    }
    v
}

fn known(root: &Path) -> Repo {
    repo::cached(root).map(|r| (*r).clone()).unwrap_or_else(|| Repo { root: root.to_path_buf(), ..Default::default() })
}

/// The branch a remote branch is checked out as.
fn local_name(root: &Path, r: &Ref) -> String {
    if r.kind != RefKind::Remote {
        return r.name.clone();
    }
    let remotes = git::git(root, &["remote"]).unwrap_or_default();
    remotes.lines().filter_map(|n| r.name.strip_prefix(n)?.strip_prefix('/')).min_by_key(|s| s.len()).map(str::to_owned).unwrap_or_else(|| r.name.split_once('/').map_or(r.name.clone(), |x| x.1.into()))
}

/// Checks out a branch (a remote one as a local branch that tracks it), a tag or a revision.
pub fn checkout(root: &Path, r: &Ref, extra: &[&str]) -> Res<String> {
    let mut args = vec!["checkout"];
    args.extend(extra);
    let local = local_name(root, r);
    let full = r.full();
    match r.kind {
        RefKind::Remote if git::git(root, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{local}")]).is_err() => args.extend(["-b", &local, "--track", &r.name]),
        RefKind::Remote | RefKind::Local => args.extend([local.as_str(), "--"]),
        RefKind::Tag => args.extend([full.as_str(), "--"]),
        RefKind::Rev => args.extend([r.name.as_str(), "--"]),
    }
    exec(root, &args)
}

fn overwritten(e: &str) -> bool {
    e.contains("would be overwritten by")
}

/// The files git names in "local changes … would be overwritten".
fn overwritten_files(e: &str) -> String {
    let v: Vec<&str> = e.lines().filter(|l| l.starts_with('\t')).map(str::trim).collect();
    let mut s = v.iter().take(8).copied().collect::<Vec<_>>().join("\n");
    if v.len() > 8 {
        s.push_str(&format!("\n… and {} more", v.len() - 8));
    }
    s
}

/// Checkout with IDEA's "Git Checkout Problem" question when local changes are in the way.
pub fn checkout_ui(a: &mut App, roots: Vec<PathBuf>, r: Ref, then: impl Fn(&Path) -> Res<String> + Send + Sync + 'static) {
    let then = std::sync::Arc::new(then);
    let label = r.name.clone();
    let (rs, rr, th) = (roots.clone(), r.clone(), then.clone());
    ops::change(
        a,
        &format!("Checkout {label}"),
        move || {
            ops::each(&rs, |p| {
                checkout(p, &rr, &[])?;
                th(p)
            })
        },
        move |a, res| match res {
            Err(e) if overwritten(&e) => {
                let run = move |mode: &'static str| {
                    let (roots, r, then) = (roots.clone(), r.clone(), then.clone());
                    move |a: &mut App| {
                        let ok = format!("Checked out {}", r.name);
                        ops::op(a, "Checkout", ok, move || {
                            ops::each(&roots, |p| {
                                if mode == "force" { checkout(p, &r, &["-f"])? } else { ops::with_stash(p, "checkout", || checkout(p, &r, &[]))? };
                                then(p)
                            })
                        })
                    }
                };
                Ask::new("Git Checkout Problem", format!("Your local changes to the following files would be overwritten by checkout:\n{}", overwritten_files(&e)))
                    .button("Smart Checkout", run("smart"))
                    .button("Force Checkout", run("force"))
                    .cancel("Don't Checkout")
                    .open(a);
            }
            res => ops::report(a, "Checkout", &format!("Checked out {label}"), res),
        },
    );
}

/// A merge, pull or rebase whose autostash git could not re-apply still succeeds: say so.
fn finish(a: &mut App, title: &str, ok: &str, r: Res<String>) {
    match r {
        Ok(s) if s.contains("resulted in conflicts") => a.notice(ok, "Your local changes could not be restored cleanly. They are safe in the stash.", 1, vec![("Show Stashes".into(), Action::Cmd("vcs.showStashes"))]),
        Ok(s) if s.contains("Already up to date") || s.contains("is up to date") => a.notice("Already up to date", "", 0, vec![]),
        r => ops::report(a, title, ok, r),
    }
}

pub fn integrate(a: &mut App, title: &str, ok: String, roots: Vec<PathBuf>, args: Vec<String>) {
    let t = title.to_string();
    ops::change(a, title, move || ops::each(&roots, |p| exec(p, &args.iter().map(String::as_str).collect::<Vec<_>>())), move |a, r| finish(a, &t, &ok, r));
}

/// Files changed between `rev` and the working tree, opened in the diff viewer.
fn diff_worktree(a: &mut App, root: PathBuf, r: Ref) {
    a.save_all();
    a.flash("Comparing…");
    let title = format!("{} — Working Tree", r.name);
    ops::run(a, move || worktree_diff(&root, &r.full(), &r.name, &[]), move |a, res: Res<Vec<DiffRequest>>| {
        a.status = None;
        match res {
            Err(e) => a.notice("Cannot compare", e, 2, vec![]),
            Ok(files) if files.is_empty() => a.notice("No differences", format!("The working tree is the same as in {title}."), 0, vec![]),
            Ok(files) => open_diff(a, DiffSet { title, files, selected: 0 }),
        }
    });
}

/// Compare with Branch…: the files (or those changed below the folders) against `rev`.
pub fn compare_paths(a: &mut App, root: PathBuf, rev: String, paths: Vec<PathBuf>) {
    a.save_all();
    a.flash("Comparing…");
    let name = rev.clone();
    ops::run(a, move || worktree_diff(&root, &rev, &rev, &paths), move |a, res: Res<Vec<DiffRequest>>| {
        a.status = None;
        match res {
            Err(e) => a.notice("Cannot compare", e, 2, vec![]),
            Ok(files) if files.is_empty() => a.notice("No differences", format!("The selected files are the same as in {name}."), 0, vec![]),
            Ok(files) => open_diff(a, DiffSet { title: format!("{name} — Working Tree"), files, selected: 0 }),
        }
    });
}

/// Show Diff: the files (or those changed below the folders) against HEAD, at `line` of the first.
pub fn diff_head(a: &mut App, paths: Vec<PathBuf>, line: Option<usize>) {
    a.save_all();
    let roots: Vec<PathBuf> = repo::roots(a).into_iter().map(|r| r.0).collect();
    a.flash("Comparing…");
    ops::run(
        a,
        move || {
            let mut files = vec![];
            // Nested repositories own the files below them.
            for root in &roots {
                let own: Vec<PathBuf> = paths.iter().filter(|p| roots.iter().filter(|r| p.starts_with(r)).max_by_key(|r| r.components().count()) == Some(root)).cloned().collect();
                if !own.is_empty() {
                    files.extend(worktree_diff(root, "HEAD", "HEAD", &own)?);
                }
            }
            Ok(files)
        },
        move |a, res: Res<Vec<DiffRequest>>| {
            a.status = None;
            match res {
                Err(e) => a.notice("Cannot compare", e, 2, vec![]),
                Ok(files) if files.is_empty() => a.notice("No differences", "The selected files are the same as in HEAD.", 0, vec![]),
                Ok(files) => crate::win::diff::open_diff_at(a, DiffSet { title: "Diff".into(), files, selected: 0 }, line),
            }
        },
    );
}

/// More files than this are not opened together.
pub const MAX_DIFF: usize = 300;

pub fn text_of(b: Option<Vec<u8>>) -> Option<String> {
    let b = b.unwrap_or_default();
    if b.contains(&0) || b.len() > 8 * 1024 * 1024 { None } else { Some(String::from_utf8_lossy(&b).into_owned()) }
}

fn worktree_diff(root: &Path, rev: &str, name: &str, paths: &[PathBuf]) -> Res<Vec<DiffRequest>> {
    let mut args: Vec<String> = ["--literal-pathspecs", "diff", "--name-status", "--no-renames", "-z", rev, "--"].map(String::from).into();
    args.extend(paths.iter().map(|p| p.to_string_lossy().into_owned()));
    let s = git::git(root, &args.iter().map(String::as_str).collect::<Vec<_>>())?;
    let parts: Vec<&str> = s.split_terminator('\0').collect();
    let files: Vec<&str> = parts.chunks_exact(2).map(|p| p[1]).take(MAX_DIFF).collect();
    let specs: Vec<String> = files.iter().map(|f| format!("{rev}:{f}")).collect();
    let old = git::blobs(root, &specs)?;
    Ok(files
        .iter()
        .zip(old)
        .filter_map(|(f, o)| {
            let right = text_of(std::fs::read(root.join(f)).ok())?;
            Some(DiffRequest { path: root.join(f), left: DiffSide { title: name.into(), text: text_of(o)? }, right: DiffSide { title: "Your version".into(), text: right }, right_editable: true, revs: [Rev::at(rev, &root.join(f)), Rev::worktree(&root.join(f))] })
        })
        .collect())
}

/// Shows the log of one branch, or of a range such as `main..feature`.
pub fn show_log(a: &mut App, root: &Path, branch: &str) {
    if a.bottom_tool != Some(Tool::Git) {
        a.show_tool(Tool::Git);
    }
    let (root, branch) = (root.to_path_buf(), branch.to_string());
    a.panel::<super::log::LogView, _>(Tool::Git, |v, a| v.show_branch(a, &root, &branch));
}

fn delete(a: &mut App, roots: Vec<PathBuf>, r: Ref) {
    let n = r.name.clone();
    match r.kind {
        RefKind::Remote => {
            let text = format!("Delete branch '{n}' from the remote repository?\nThis cannot be undone from Osiris.");
            Ask::new("Delete Remote Branch", text)
                .button("Delete", move |a| {
                    let ok = format!("Deleted remote branch: {n}");
                    ops::op(a, "Delete Remote Branch", ok, move || {
                        ops::each(&roots, |p| {
                            let info = repo::load(p, false)?;
                            let (remote, b) = info.split_remote(&n);
                            exec(p, &["push", remote, "--delete", &format!("refs/heads/{b}")])
                        })
                    })
                })
                .cancel("Cancel")
                .open(a);
        }
        RefKind::Tag => ops::op(a, "Delete Tag", format!("Deleted tag: {n}"), move || ops::each(&roots, |p| exec(p, &["tag", "-d", &n]))),
        _ => {
            let (rs, nn) = (roots.clone(), n.clone());
            ops::change(
                a,
                "Delete Branch",
                move || ops::each(&rs, |p| exec(p, &["branch", "-d", &nn])),
                move |a, res| match res {
                    Err(e) if e.contains("not fully merged") => {
                        let nn = n.clone();
                        Ask::new("Delete Branch", format!("Branch '{n}' has commits that are not merged. They will be lost if you delete it."))
                            .button("Delete", move |a| {
                                let ok = format!("Deleted branch: {nn}");
                                ops::op(a, "Delete Branch", ok, move || {
                                    ops::each(&roots, |p| {
                                        if git::git(p, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{nn}")]).is_err() {
                                            return Ok(String::new());
                                        }
                                        exec(p, &["branch", "-D", &nn])
                                    })
                                })
                            })
                            .cancel("Cancel")
                            .open(a);
                    }
                    res => ops::report(a, "Delete Branch", &format!("Deleted branch: {n}"), res),
                },
            );
        }
    }
}

/// Fetches every remote of the repositories.
pub fn fetch(a: &mut App, roots: Vec<PathBuf>) {
    ops::op(a, "Fetch", "Fetch completed", move || ops::each(&roots, |p| exec(p, &["fetch", "--all", "--prune"])));
}

/// Runs `cmd` in `roots` (several when branch operations act on all repositories).
pub fn run(a: &mut App, roots: Vec<PathBuf>, cmd: Cmd) {
    let Some(first) = roots.first().cloned() else {
        a.flash("No Git repository in this project");
        return;
    };
    let info = known(&first);
    let cur = info.head_label();
    match cmd {
        Cmd::Update => forms::update_project(a),
        Cmd::Commit => {
            if a.left_tool != Some(Tool::Commit) {
                a.show_tool(Tool::Commit);
            }
        }
        Cmd::Push => super::push::open(a, None, None),
        Cmd::PushBranch(r) => super::push::open(a, Some(first), Some(r.name)),
        Cmd::Fetch => fetch(a, roots),
        Cmd::Incoming => match info.current().and_then(|b| b.upstream.clone()) {
            Some(u) => show_log(a, &first, &format!("{cur}...{u}")),
            None => a.notice("No tracked branch", format!("'{cur}' does not track a remote branch."), 1, vec![]),
        },
        Cmd::NewWorktree(r) => forms::new_worktree(a, first, r),
        Cmd::NewBranch(r) => forms::new_branch(a, roots, r),
        Cmd::CheckoutRevision => super::branches::revision_popup(a, first),
        Cmd::Checkout(r) => checkout_ui(a, roots, r, |_| Ok(String::new())),
        Cmd::CheckoutUpdate(r) => checkout_ui(a, roots, r, |p| exec(p, &["pull", "--no-edit", "--ff"])),
        Cmd::CheckoutRebase(r) => {
            let ok = format!("Rebased {} onto {cur}", r.name);
            let t = "Rebase";
            ops::change(
                a,
                t,
                move || {
                    ops::each(&roots, |p| {
                        let onto = git::git(p, &["rev-parse", "HEAD"])?;
                        if r.kind == RefKind::Remote {
                            // Only the new local branch is rebased, never the remote one.
                            ops::with_stash(p, "checkout", || checkout(p, &r, &[]))?;
                            return exec(p, &["rebase", "--autostash", onto.trim()]);
                        }
                        exec(p, &["rebase", "--autostash", onto.trim(), &r.name])
                    })
                },
                move |a, r| finish(a, t, &ok, r),
            );
        }
        Cmd::Compare(r) => show_log(a, &first, &format!("{cur}..{}", r.name)),
        Cmd::DiffWorktree(r) => diff_worktree(a, first, r),
        Cmd::History(r) => show_log(a, &first, &r.name),
        Cmd::Rebase(r) => integrate(a, "Rebase", format!("Rebased {cur} onto {}", r.name), roots, vec!["rebase".into(), "--autostash".into(), r.full()]),
        Cmd::Merge(r) => integrate(a, "Merge", format!("Merged {} into {cur}", r.name), roots, vec!["merge".into(), "--no-edit".into(), "--autostash".into(), r.name]),
        Cmd::PullInto(r, rebase) => {
            let ok = format!("Pulled {} into {cur}", r.name);
            ops::change(
                a,
                "Pull",
                move || {
                    ops::each(&roots, |p| {
                        let i = repo::load(p, false)?;
                        let (remote, b) = i.split_remote(&r.name);
                        exec(p, &["pull", if rebase { "--rebase" } else { "--no-rebase" }, "--no-edit", "--autostash", remote, b])
                    })
                },
                move |a, r| finish(a, "Pull", &ok, r),
            );
        }
        Cmd::UpdateBranch(r) => {
            if info.branch.as_deref() == Some(r.name.as_str()) {
                return forms::update_project(a);
            }
            let ok = format!("Updated {}", r.name);
            ops::op(a, "Update Branch", ok, move || {
                ops::each(&roots, |p| {
                    let i = repo::load(p, false)?;
                    let Some(u) = i.local.iter().find(|b| b.name == r.name).and_then(|b| b.upstream.clone()) else { return Ok(String::new()) };
                    let (remote, b) = i.split_remote(&u);
                    exec(p, &["fetch", remote, &format!("refs/heads/{b}:refs/heads/{}", r.name)])
                })
            });
        }
        Cmd::PushTag(r, remote) => ops::op(a, "Push Tag", format!("Pushed tag {} to {remote}", r.name), move || ops::each(&roots, |p| exec(p, &["push", &remote, &r.full()]))),
        Cmd::Rename(r) => forms::rename(a, roots, r),
        Cmd::Copy(r) => {
            crate::win::sys::clipboard_set(a.hwnd, &r.name);
            a.flash(format!("Copied {}", r.name));
        }
        Cmd::Favorite(r) => {
            for p in &roots {
                repo::set_favorite(p, &r, !repo::is_favorite(&first, &r));
            }
        }
        Cmd::Delete(r) => delete(a, roots, r),
        Cmd::Continue(s) => ops::op(a, s.label(), format!("{} finished", s.label()), move || exec(&first, &["-c", "core.editor=true", s.command(), "--continue"])),
        Cmd::Skip(s) => ops::op(a, s.label(), "Commit skipped", move || exec(&first, &["-c", "core.editor=true", s.command(), "--skip"])),
        Cmd::Abort(s) => {
            let l = s.label();
            Ask::new(format!("Abort {l}"), format!("Abort the {} in {} and go back to the state before it?", l.to_lowercase(), repo::name_of(a, &first)))
                .button("Abort", move |a| ops::op(a, l, format!("{l} aborted"), move || exec(&first, &[s.command(), "--abort"])))
                .cancel("Cancel")
                .open(a);
        }
        Cmd::Resolve => a.pending_action = Some(Action::Cmd("edit.resolve")),
    }
}
