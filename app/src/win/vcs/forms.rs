//! The Git dialogs: New Branch, Rename, Merge, Rebase, Reset, Tag, Pull, Update Project,
//! Unstash, New Worktree, Clone Repository and Git Remotes.

use super::cmds::{self, integrate};
use super::form::{Ask, Check, Form, Kind, opt};
use super::git;
use super::ops::{self, exec};
use super::repo::{self, Ref, RefKind, Repo};
use crate::icons;
use crate::win::{
    app::{App, Hit},
    gfx::{Align, Font, R},
    input::Mods,
    panel::Dialog,
    ui::TextField,
};
use std::{
    any::Any,
    path::{Path, PathBuf},
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

fn field(s: &str) -> TextField {
    let mut f = TextField::new(s);
    f.anchor = 0;
    f
}

fn chk(key: &'static str, text: &str, on: bool) -> Check {
    Check { key, text: text.into(), on, enabled: true }
}

fn info(root: &Path) -> Repo {
    repo::cached(root).map(|r| (*r).clone()).unwrap_or_else(|| Repo { root: root.to_path_buf(), ..Default::default() })
}

/// Branches and tags offered by a revision field, without the current branch when asked.
pub fn suggestions(r: &Repo, skip_current: bool) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = Vec::new();
    v.extend(r.local.iter().filter(|b| !(skip_current && r.branch.as_deref() == Some(b.name.as_str()))).map(|b| (b.name.clone(), "local".into())));
    v.extend(r.remote.iter().map(|b| (b.name.clone(), "remote".into())));
    v.extend(r.tags.iter().map(|t| (t.clone(), "tag".into())));
    v
}

fn no_repo(a: &mut App) -> bool {
    if repo::roots(a).is_empty() {
        a.notice("No Git repository", "Open a project under Git first.", 1, vec![]);
        return true;
    }
    false
}

/// Adds the Repository row when the project has several, and loads all of them for `id`.
fn with_repos(mut f: Form, a: &mut App) -> Form {
    let all = repo::roots(a);
    f.roots = all.iter().map(|r| r.0.clone()).collect();
    if all.len() > 1 && !f.items.iter().any(|i| i.key == "repo") {
        f = f.row("repo", "Repository:", Kind::Combo(all.iter().map(|r| r.1.clone()).collect(), 0));
        f.label_w = f.label_w.max(100.0);
    }
    let (id, roots) = (f.id, f.roots.clone());
    repo::fetch(a, roots, move |a| {
        Form::with(a, id, |f, a| {
            if let Some(h) = f.changed.clone() {
                h(f, a);
            }
        });
    });
    f
}

/// git's rules for a branch or tag name that matter while typing one.
pub fn bad_name(n: &str) -> Option<&'static str> {
    let bad = n.starts_with(['-', '/', '.'])
        || n.ends_with(['/', '.'])
        || n.ends_with(".lock")
        || n.contains("..")
        || n.contains("//")
        || n.contains("/.")
        || n.contains("@{")
        || n == "@"
        || n.chars().any(|c| c.is_control() || " ~^:?*[\\".contains(c));
    bad.then_some("Invalid branch name")
}

/// Typing a space in a branch name gives a dash, as IDEA does.
fn dashes(f: &mut Form, key: &str) {
    if let Some(i) = f.item(key)
        && let Kind::Text(t) = &mut i.kind
        && t.text.contains(' ')
    {
        t.text = t.text.replace(' ', "-");
    }
}

// ------------------------------------------------------------------ branches

pub fn new_branch(a: &mut App, roots: Vec<PathBuf>, from: Option<Ref>) {
    if no_repo(a) {
        return;
    }
    let first = roots.first().cloned().unwrap_or_default();
    let known = info(&first);
    let suggested = match &from {
        Some(r) if r.kind == RefKind::Remote => known.split_remote(&r.name).1.to_string(),
        Some(r) if r.kind == RefKind::Local => r.name.clone(),
        Some(_) => String::new(),
        None => known.branch.clone().unwrap_or_default(),
    };
    let title = match &from {
        Some(r) => format!("Create New Branch from '{}'", if r.kind == RefKind::Rev { r.name.chars().take(8).collect() } else { r.name.clone() }),
        None => "Create New Branch".into(),
    };
    let all = repo::roots(a);
    let mut f = Form::new("new-branch", title, 480.0, "Create").labels(118.0);
    f.roots = roots.clone();
    if all.len() > 1 {
        let mut names = vec!["All repositories".to_string()];
        names.extend(all.iter().map(|r| r.1.clone()));
        let sel = if roots.len() > 1 { 0 } else { all.iter().position(|r| r.0 == first).map_or(0, |i| i + 1) };
        f = f.row("repo", "Repository:", Kind::Combo(names, sel));
    }
    let targets = move |f: &Form, a: &App| -> Vec<PathBuf> {
        let all: Vec<PathBuf> = repo::roots(a).into_iter().map(|r| r.0).collect();
        if all.len() < 2 {
            return f.roots.clone();
        }
        match f.sel("repo") {
            0 => all,
            n => all.get(n - 1).cloned().into_iter().collect(),
        }
    };
    let f = f
        .row("name", "New branch name:", Kind::Text(field(&suggested)))
        .row("", "", Kind::Checks(vec![chk("checkout", "Checkout branch", true), chk("force", "Overwrite existing branch", false)]))
        .on_change(move |f, a| {
            dashes(f, "name");
            let n = f.text("name");
            let exists = targets(f, a).iter().any(|r| info(r).local.iter().any(|b| b.name == n));
            f.blocked = n.is_empty();
            f.error = if n.is_empty() {
                String::new()
            } else if let Some(e) = bad_name(&n) {
                e.into()
            } else if exists && !f.on("force") {
                format!("Branch '{n}' already exists")
            } else {
                String::new()
            };
        })
        .on_ok(move |f, a| {
            let (n, force, checkout) = (f.text("name"), f.on("force"), f.on("checkout"));
            let roots = targets(f, a);
            let start = from.as_ref().map(Ref::full);
            let ok = if checkout { format!("Created and checked out {n}") } else { format!("Created branch {n}") };
            ops::op(a, "Create Branch", ok, move || {
                ops::each(&roots, |p| {
                    let mut args: Vec<&str> = if checkout { vec!["checkout", if force { "-B" } else { "-b" }] } else { vec!["branch"] };
                    if !checkout && force {
                        args.push("-f");
                    }
                    // A new branch from a remote one is a branch of its own: it tracks only
                    // when it keeps the remote branch's name.
                    if let Some(s) = &start {
                        if !(s.starts_with("refs/remotes/") && s.ends_with(&format!("/{n}"))) {
                            args.push("--no-track");
                        }
                    }
                    args.push(&n);
                    args.extend(start.as_deref());
                    exec(p, &args)
                })
            });
            true
        });
    repo::fetch(a, all.into_iter().map(|r| r.0).collect(), |a| {
        Form::with(a, "new-branch", |f, a| {
            if let Some(h) = f.changed.clone() {
                h(f, a);
            }
        })
    });
    f.open(a);
}

pub fn rename(a: &mut App, roots: Vec<PathBuf>, r: Ref) {
    let old = r.name;
    let o2 = old.clone();
    let rs = roots.clone();
    Form::new("rename-branch", format!("Rename Branch {old}"), 460.0, "Rename")
        .labels(118.0)
        .row("name", "New branch name:", Kind::Text(field(&old)))
        .on_change(move |f, _| {
            dashes(f, "name");
            let n = f.text("name");
            f.blocked = n.is_empty() || n == o2;
            f.error = match bad_name(&n) {
                Some(e) if !n.is_empty() => e.into(),
                _ if n != o2 && rs.iter().any(|r| info(r).local.iter().any(|b| b.name == n)) => format!("Branch '{n}' already exists"),
                _ => String::new(),
            };
        })
        .on_ok(move |f, a| {
            let (n, old, roots) = (f.text("name"), old.clone(), roots.clone());
            ops::op(a, "Rename Branch", format!("Renamed {old} to {n}"), move || ops::each(&roots, |p| exec(p, &["branch", "-m", &old, &n])));
            true
        })
        .open(a);
}

fn tag_name_error(r: &Repo, n: &str, force: bool) -> String {
    if n.is_empty() {
        String::new()
    } else if bad_name(n).is_some() {
        "Invalid tag name".into()
    } else if !force && r.tags.iter().any(|t| t == n) {
        format!("Tag '{n}' already exists")
    } else {
        String::new()
    }
}

pub fn new_tag(a: &mut App, root: Option<PathBuf>, commit: &str) {
    if no_repo(a) {
        return;
    }
    let f = Form::new("tag", "Tag", 500.0, "Create Tag").labels(108.0);
    let mut f = with_repos(f, a);
    single_repo(&mut f, a, root);
    f = f
        .row("branch", "Current branch:", Kind::Info(String::new()))
        .row("name", "Tag name:", Kind::Text(TextField::default()))
        .row("", "", Kind::Checks(vec![chk("force", "Force", false)]))
        .row("commit", "Commit:", Kind::Pick(TextField::new(commit), vec![]))
        .row("message", "Message:", Kind::Area(TextField::default().multiline().placeholder("Optional; creates an annotated tag")))
        .on_change(|f, _| {
            let r = f.root().map(|r| info(&r)).unwrap_or_default();
            f.set_text("branch", &r.head_label());
            set_options(f, "commit", suggestions(&r, false));
            dashes(f, "name");
            let n = f.text("name");
            f.error = tag_name_error(&r, &n, f.on("force"));
            f.blocked = n.is_empty() || f.text("commit").is_empty();
        })
        .on_ok(|f, a| {
            let Some(root) = f.root() else { return true };
            let (n, force, commit, msg) = (f.text("name"), f.on("force"), f.text("commit"), f.text("message"));
            ops::op(a, "Create Tag", format!("Created tag {n}"), move || {
                let mut args = vec!["tag"];
                if force {
                    args.push("-f");
                }
                if !msg.is_empty() {
                    args.extend(["-a", "-m", &msg]);
                }
                args.extend([n.as_str(), commit.as_str()]);
                exec(&root, &args)
            });
            true
        });
    f.open(a);
}

/// The Repository row of Tag and Reset is also shown for a single repository, as plain text.
fn single_repo(f: &mut Form, a: &App, root: Option<PathBuf>) {
    if f.roots.len() < 2 {
        let n = f.roots.first().map(|r| repo::name_of(a, r)).unwrap_or_default();
        *f = std::mem::replace(f, Form::new("", "", 0.0, "")).row("reponame", "Repository:", Kind::Info(n));
    } else if let Some(i) = root.and_then(|r| f.roots.iter().position(|x| *x == r))
        && let Some(it) = f.item("repo")
        && let Kind::Combo(_, s) = &mut it.kind
    {
        *s = i;
    }
}

fn set_options(f: &mut Form, key: &str, o: Vec<(String, String)>) {
    if let Some(i) = f.item(key)
        && let Kind::Pick(_, v) = &mut i.kind
    {
        *v = o;
    }
}

// ------------------------------------------------------------------ merge, rebase, pull

const AUTOSTASH: &str = "Uncommitted changes are stashed before the {} and restored afterwards.";

pub fn merge(a: &mut App) {
    if no_repo(a) {
        return;
    }
    let mut f = Form::new("merge", "Merge", 640.0, "Merge").labels(78.0);
    f.opts = vec![
        opt("--no-ff", &["--ff-only", "--squash"]),
        opt("--ff-only", &["--no-ff", "--squash", "-m", "--no-commit"]),
        opt("--squash", &["--no-ff", "--ff-only", "-m", "--no-commit"]),
        opt("--no-commit", &["--ff-only", "--squash", "-m"]),
        super::form::Opt { value: Some(TextField::default()), label: "-m (commit message)", ..opt("-m", &["--ff-only", "--squash", "--no-commit"]) },
        opt("--no-verify", &[]),
        opt("--allow-unrelated-histories", &[]),
    ];
    let f = with_repos(f, a)
        .row("branch", "git merge", Kind::Pick(TextField::default().placeholder("Select branch"), vec![]))
        .on_change(|f, _| {
            let r = f.root().map(|r| info(&r)).unwrap_or_default();
            f.title = format!("Merge into {}", r.head_label());
            set_options(f, "branch", suggestions(&r, true));
            f.blocked = f.text("branch").is_empty();
        })
        .on_ok(|f, a| {
            let Some(root) = f.root() else { return true };
            let b = f.text("branch");
            let cur = info(&root).head_label();
            let mut args: Vec<String> = vec!["merge".into(), "--autostash".into()];
            for o in f.opts.iter().filter(|o| o.on && o.value.is_none()) {
                args.push(o.flag.into());
            }
            match f.opt_value("-m").filter(|m| !m.is_empty()) {
                Some(m) => args.extend(["-m".into(), m]),
                None => args.push("--no-edit".into()),
            }
            let squash = f.opt_on("--squash");
            args.push(b.clone());
            integrate(a, "Merge", if squash { format!("Changes of {b} are staged for one commit") } else { format!("Merged {b} into {cur}") }, vec![root], args);
            true
        });
    f.open(a);
}

pub fn rebase(a: &mut App) {
    if no_repo(a) {
        return;
    }
    let pick = |flag: &'static str, label: &'static str, ex: &'static [&'static str]| super::form::Opt { value: Some(TextField::default()), label, ..opt(flag, ex) };
    let mut f = Form::new("rebase", "Rebase", 640.0, "Rebase").labels(78.0);
    f.opts = vec![
        pick("switch", "Switch to branch", &[]),
        pick("--onto", "--onto", &[]),
        opt("--interactive", &[]),
        opt("--rebase-merges", &["--interactive"]),
        opt("--keep-empty", &[]),
        opt("--root", &["--interactive"]),
        opt("--update-refs", &["--interactive"]),
        opt("--autosquash", &["--no-autosquash", "--interactive"]),
        opt("--no-autosquash", &["--autosquash"]),
    ];
    let f = with_repos(f, a)
        .row("branch", "git rebase", Kind::Pick(TextField::default().placeholder("Select branch"), vec![]))
        .row("hint", "", Kind::Hint(AUTOSTASH.replace("{}", "rebase")))
        .on_change(|f, _| {
            let r = f.root().map(|r| info(&r)).unwrap_or_default();
            let who = f.opt_value("switch").filter(|s| !s.is_empty()).unwrap_or_else(|| r.head_label());
            f.title = format!("Rebase {who}");
            set_options(f, "branch", suggestions(&r, false));
            let root = f.opt_on("--root");
            f.hide("branch", root);
            f.blocked = !root && f.text("branch").is_empty() || f.opt_value("switch").is_some_and(|v| v.is_empty()) || f.opt_value("--onto").is_some_and(|v| v.is_empty());
        })
        .on_ok(|f, a| {
            let Some(root) = f.root() else { return true };
            let up = f.text("branch");
            let who = f.opt_value("switch").unwrap_or_else(|| info(&root).head_label());
            if f.opt_on("--interactive") {
                super::irebase::open_onto(a, root, up, f.opt_value("--onto"), f.opt_value("switch"));
                return false;
            }
            let mut args: Vec<String> = vec!["rebase".into(), "--autostash".into()];
            for o in f.opts.iter().filter(|o| o.on && o.value.is_none()) {
                args.push(o.flag.into());
            }
            if f.opt_on("--autosquash") {
                args.splice(0..0, ["-c".into(), "sequence.editor=true".into(), "-c".into(), "core.editor=true".into()]);
                args.push("--interactive".into());
            }
            if let Some(o) = f.opt_value("--onto") {
                args.extend(["--onto".into(), o]);
            }
            let to = if f.opt_on("--root") { "the root".to_string() } else { up.clone() };
            if !f.opt_on("--root") {
                args.push(up);
            }
            args.extend(f.opt_value("switch"));
            integrate(a, "Rebase", format!("Rebased {who} onto {to}"), vec![root], args);
            true
        });
    f.open(a);
}

pub fn pull(a: &mut App) {
    if no_repo(a) {
        return;
    }
    let mut f = Form::new("pull", "Pull", 640.0, "Pull").labels(78.0);
    f.opts = vec![
        opt("--rebase", &["--no-ff", "--ff-only", "--squash", "--no-commit"]),
        opt("--no-ff", &["--rebase", "--ff-only", "--squash"]),
        opt("--ff-only", &["--rebase", "--no-ff", "--squash", "--no-commit"]),
        opt("--squash", &["--rebase", "--no-ff", "--ff-only", "--no-commit"]),
        opt("--no-commit", &["--rebase", "--ff-only", "--squash"]),
        opt("--no-verify", &[]),
    ];
    let f = with_repos(f, a)
        .row("remote", "git pull", Kind::Combo(vec![], 0))
        .row("branch", "", Kind::Pick(TextField::default().placeholder("Select branch"), vec![]))
        .row("hint", "", Kind::Hint(AUTOSTASH.replace("{}", "pull")))
        .on_change(|f, _| {
            let r = f.root().map(|r| info(&r)).unwrap_or_default();
            f.title = format!("Pull to {}", r.head_label());
            let names: Vec<String> = r.remotes.iter().map(|x| x.0.clone()).collect();
            let up = r.current().and_then(|b| b.upstream.clone());
            let tracked = up.as_deref().map(|u| r.split_remote(u)).map(|(x, y)| (x.to_string(), y.to_string()));
            if let Some(i) = f.item("remote")
                && let Kind::Combo(o, s) = &mut i.kind
                && *o != names
            {
                *s = tracked.as_ref().and_then(|t| names.iter().position(|n| *n == t.0)).unwrap_or(0);
                *o = names.clone();
                if let Some(t) = &tracked {
                    f.set_text("branch", &t.1);
                } else if let Some(b) = &r.branch {
                    f.set_text("branch", b);
                }
            }
            let remote = f.text("remote");
            let own: Vec<(String, String)> = r.remote.iter().filter_map(|b| b.name.strip_prefix(&format!("{remote}/")).map(|n| (n.to_string(), "remote".to_string()))).collect();
            set_options(f, "branch", own);
            f.blocked = remote.is_empty() || f.text("branch").is_empty();
        })
        .on_ok(|f, a| {
            let Some(root) = f.root() else { return true };
            let (remote, b) = (f.text("remote"), f.text("branch"));
            let mut args: Vec<String> = vec!["pull".into(), "--no-edit".into(), "--autostash".into()];
            if !f.opt_on("--rebase") {
                args.push("--no-rebase".into());
            }
            for o in f.opts.iter().filter(|o| o.on) {
                args.push(o.flag.into());
            }
            args.extend([remote.clone(), b.clone()]);
            integrate(a, "Pull", format!("Pulled {remote}/{b}"), vec![root], args);
            true
        });
    f.open(a);
}

// ------------------------------------------------------------------ update project

/// `git pull` in every repository whose branch tracks a remote one.
fn update_now(a: &mut App, rebase: bool) {
    let roots: Vec<PathBuf> = repo::roots(a).into_iter().map(|r| r.0).collect();
    ops::change(
        a,
        "Update Project",
        move || {
            let mut tracked = 0;
            let mut commits = 0u32;
            let mut warn = String::new();
            for p in &roots {
                if git::git(p, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"]).is_err() {
                    continue;
                }
                tracked += 1;
                let before = git::git(p, &["rev-parse", "HEAD"]).unwrap_or_default();
                let args: &[&str] = if rebase { &["pull", "--rebase", "--autostash"] } else { &["pull", "--no-rebase", "--ff", "--no-edit", "--autostash"] };
                let out = exec(p, args).map_err(|e| if roots.len() > 1 { format!("{}: {e}", p.file_name().unwrap_or_default().to_string_lossy()) } else { e })?;
                if out.contains("resulted in conflicts") {
                    warn = "resulted in conflicts".into();
                }
                let n = git::git(p, &["rev-list", "--count", &format!("{}..HEAD", before.trim())]).unwrap_or_default();
                commits += n.trim().parse::<u32>().unwrap_or(0);
            }
            if tracked == 0 {
                return Err("No current branch tracks a remote branch.".into());
            }
            Ok(format!("{commits}\n{warn}"))
        },
        |a, r| match r {
            Err(e) => ops::failed(a, "Update", &e),
            Ok(s) => {
                let n: u32 = s.lines().next().and_then(|l| l.parse().ok()).unwrap_or(0);
                if s.contains("conflicts") {
                    a.notice("Project updated", "Your local changes could not be restored cleanly. They are safe in the stash.", 1, vec![]);
                } else if n == 0 {
                    a.notice("All files are up-to-date", "", 0, vec![]);
                } else {
                    a.notice("Project updated", format!("{n} new {}", if n == 1 { "commit" } else { "commits" }), 0, vec![("View Commits".into(), crate::win::menu::Action::Cmd("vcs.showLog"))]);
                }
            }
        },
    );
}

pub fn update_project(a: &mut App) {
    if no_repo(a) {
        return;
    }
    let o = crate::state::options();
    let rebase = o.vcs.git.update_method == "rebase";
    if !o.vcs.confirmation.show_update_options {
        return update_now(a, rebase);
    }
    let roots: Vec<PathBuf> = repo::roots(a).into_iter().map(|r| r.0).collect();
    let single = roots.len() == 1;
    let mut f = Form::new("update", "Update Project", 540.0, "OK")
        .row("what", "", Kind::Hint(" ".into()))
        .row("", "", Kind::Section("Update type:".into()))
        .row(
            "type",
            "",
            Kind::Radios(
                vec![
                    ("Merge incoming changes into the current branch".into(), "git pull --no-rebase --ff".into(), true),
                    ("Rebase the current branch on top of incoming changes".into(), "git pull --rebase".into(), true),
                ],
                rebase as usize,
            ),
        )
        .row("hint", "", Kind::Hint(AUTOSTASH.replace("{}", "update")))
        .on_change(|f, _| {
            let mut v = Vec::new();
            for r in f.roots.iter().map(|r| info(r)) {
                match r.current().and_then(|b| b.upstream.as_ref().map(|u| (b, u))) {
                    Some((b, u)) => v.push(format!("Update {} from {u}{}", b.name, if b.behind > 0 { format!(" ({} incoming)", b.behind) } else { String::new() })),
                    None if r.head_commit.is_some() => v.push(format!("{} does not track a remote branch and is skipped", r.head_label())),
                    None => {}
                }
            }
            f.blocked = !v.is_empty() && v.iter().all(|l| l.ends_with("skipped"));
            let more = v.len().saturating_sub(8);
            v.truncate(8);
            if more > 0 {
                v.push(format!("… and {more} more"));
            }
            f.set_text("what", &v.join("\n"));
        })
        .on_ok(|f, a| {
            let rebase = f.sel("type") == 1;
            use crate::win::actions::gaps::set_global;
            if rebase != (crate::state::options().vcs.git.update_method == "rebase") {
                let m = if rebase { "rebase" } else { "merge" };
                set_global(a, "vcs.git.updateMethod", m.into(), |o| o.vcs.git.update_method = m.into());
            }
            if f.on("never") {
                set_global(a, "vcs.confirmation.showUpdateOptions", false.into(), |o| o.vcs.confirmation.show_update_options = false);
            }
            update_now(a, rebase);
            true
        });
    f.roots = roots.clone();
    f.extra_check = Some(chk("never", "Don't show again", false));
    if single {
        f.extra = Some("Reset to the Remote Branch".into());
        let root = roots[0].clone();
        f.on_extra = Some(std::rc::Rc::new(move |_, a| reset_to_remote(a, root.clone())));
    }
    repo::fetch(a, roots, |a| {
        Form::with(a, "update", |f, a| {
            if let Some(h) = f.changed.clone() {
                h(f, a);
            }
        })
    });
    f.open(a);
}

fn reset_to_remote(a: &mut App, root: PathBuf) {
    let r = info(&root);
    let Some((b, u)) = r.current().and_then(|b| b.upstream.clone().map(|u| (b.name.clone(), u))) else {
        a.flash("The current branch does not track a remote branch");
        return;
    };
    Ask::new("Reset to the Remote Branch", format!("Reset {b} to {u}?\nCommits that were not pushed and uncommitted changes in tracked files will be lost."))
        .button("Reset", move |a| {
            ops::op(a, "Reset", format!("{b} reset to {u}"), move || {
                exec(&root, &["fetch", "--all", "--prune"])?;
                exec(&root, &["reset", "--hard", &u])
            })
        })
        .cancel("Cancel")
        .open(a);
}

// ------------------------------------------------------------------ reset

const RESET: [(&str, &str, &str); 4] = [
    ("Soft", "--soft", "Files won't change, differences will be staged for commit."),
    ("Mixed", "--mixed", "Files won't change, differences won't be staged."),
    ("Hard", "--hard", "Files will be reverted to the state of the selected commit. Warning: any local changes will be lost."),
    ("Keep", "--keep", "Files will be reverted to the state of the selected commit, but local changes will be kept intact."),
];

fn do_reset(a: &mut App, root: PathBuf, mode: usize, commit: String, shown: String) {
    ops::op(a, "Reset", format!("Reset to {shown}"), move || exec(&root, &["reset", RESET[mode.min(3)].1, &commit, "--"]));
}

/// VCS › Git › Reset HEAD…
pub fn reset(a: &mut App) {
    if no_repo(a) {
        return;
    }
    let mut f = with_repos(Form::new("reset", "Git Reset", 520.0, "Reset").labels(108.0), a);
    single_repo(&mut f, a, None);
    let f = f
        .row("branch", "Current branch:", Kind::Info(String::new()))
        .row("type", "Reset type:", Kind::Combo(RESET.iter().map(|r| r.0.to_string()).collect(), 1))
        .row("hint", "", Kind::Hint(String::new()))
        .row("commit", "To commit:", Kind::Pick(field("HEAD"), vec![]))
        .on_change(|f, _| {
            let r = f.root().map(|r| info(&r)).unwrap_or_default();
            f.set_text("branch", &r.head_label());
            set_options(f, "commit", suggestions(&r, false));
            let hint = RESET[f.sel("type").min(3)].2;
            f.set_text("hint", hint);
            f.blocked = f.text("commit").is_empty();
        })
        .on_ok(|f, a| {
            let Some(root) = f.root() else { return true };
            let c = f.text("commit");
            do_reset(a, root, f.sel("type"), c.clone(), c);
            true
        });
    f.open(a);
}

/// Reset Current Branch to Here… of a commit in the log.
pub fn reset_to(a: &mut App, root: PathBuf, hash: String, subject: &str, author: &str) {
    let cur = info(&root).head_label();
    let short: String = hash.chars().take(8).collect();
    Form::new("reset-to", "Git Reset", 480.0, "Reset")
        .row("", "", Kind::Info(format!("{cur}  →  {short} {} · {author}", subject.chars().take(42).collect::<String>())))
        .row("", "", Kind::Hint("This will reset the current branch head to the selected commit, and update the working tree and the index according to the selected mode:".into()))
        .row("type", "", Kind::Radios(RESET.iter().map(|r| (r.0.into(), r.2.into(), false)).collect(), 1))
        .on_ok(move |f, a| {
            do_reset(a, root.clone(), f.sel("type"), hash.clone(), short.clone());
            true
        })
        .open(a);
}

// ------------------------------------------------------------------ stashes

pub fn unstash(a: &mut App) {
    if no_repo(a) {
        return;
    }
    thread_local! {
        static LIST: std::cell::RefCell<Vec<(PathBuf, Vec<git::Stash>)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    LIST.with(|l| l.borrow_mut().clear());
    fn list(root: &Path) -> Vec<git::Stash> {
        LIST.with(|l| l.borrow().iter().find(|x| x.0 == root).map(|x| x.1.clone()).unwrap_or_default())
    }
    let mut f = with_repos(Form::new("unstash", "Unstash Changes", 560.0, "Apply Stash").labels(108.0), a);
    single_repo(&mut f, a, None);
    let mut f = f
        .row("branch", "Current branch:", Kind::Info(String::new()))
        .row("stash", "Stash:", Kind::Radios(vec![], 0))
        .row("none", "", Kind::Hint("Loading stashes…".into()))
        .row("", "", Kind::Checks(vec![chk("pop", "Pop stash", true), chk("index", "Reinstate index", false)]))
        .row("as", "As new branch:", Kind::Text(TextField::default()))
        .on_change(|f, _| {
            let root = f.root().unwrap_or_default();
            let r = info(&root);
            f.set_text("branch", &r.head_label());
            let v = list(&root);
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
            let rows: Vec<(String, String, bool)> = v
                .iter()
                .take(12)
                .map(|s| {
                    let (b, m) = git::stash_label(&s.message);
                    let when = super::commit::format_time(s.time, now);
                    (m, format!("stash@{{{}}}{} · {when}", s.index, b.map(|b| format!(" on {b}")).unwrap_or_default()), false)
                })
                .collect();
            let none = rows.is_empty();
            f.hide("none", !none);
            f.hide("stash", none);
            if let Some(i) = f.item("stash")
                && let Kind::Radios(o, s) = &mut i.kind
            {
                *s = (*s).min(rows.len().saturating_sub(1));
                *o = rows;
            }
            let n = f.text("as");
            // `git stash branch` always restores the index and drops the stash.
            for k in ["pop", "index"] {
                if let Some(c) = f.check(k) {
                    c.enabled = n.is_empty();
                }
            }
            dashes(f, "as");
            f.ok = if n.is_empty() { if f.on("pop") { "Pop Stash" } else { "Apply Stash" } } else { "Branch" }.into();
            f.error = if n.is_empty() {
                String::new()
            } else if r.local.iter().any(|b| b.name == n) {
                format!("Branch '{n}' already exists")
            } else {
                bad_name(&n).unwrap_or_default().into()
            };
            f.blocked = none;
        })
        .on_ok(|f, a| {
            let Some(root) = f.root() else { return true };
            let Some(s) = list(&root).get(f.sel("stash")).cloned() else { return true };
            let (pop, index, branch) = (f.on("pop"), f.on("index"), f.text("as"));
            ops::op(a, "Unstash", "Stash applied", move || {
                let id = stash_ref(&root, &s)?;
                if !branch.is_empty() {
                    return exec(&root, &["stash", "branch", &branch, &id]);
                }
                let mut args = vec!["stash", if pop { "pop" } else { "apply" }];
                if index {
                    args.push("--index");
                }
                args.push(&id);
                exec(&root, &args)
            });
            true
        });
    f.extra = Some("Drop".into());
    f.on_extra = Some(std::rc::Rc::new(|f, a| {
        let Some(root) = f.root() else { return };
        let Some(s) = list(&root).get(f.sel("stash")).cloned() else { return };
        let text = format!("Drop '{}'? Its changes will be lost.", git::stash_label(&s.message).1);
        Ask::new("Drop Stash", text).button("Drop", move |a| ops::op(a, "Drop Stash", "Stash dropped", move || exec(&root, &["stash", "drop", &stash_ref(&root, &s)?]))).cancel("Cancel").open(a);
    }));
    let roots = f.roots.clone();
    ops::run(
        a,
        move || roots.into_iter().map(|r| (r.clone(), git::stashes(0, &r).unwrap_or_default())).collect::<Vec<_>>(),
        |a, v| {
            LIST.with(|l| *l.borrow_mut() = v);
            Form::with(a, "unstash", |f, a| {
                f.set_text("none", "No stashes in this repository.");
                if let Some(h) = f.changed.clone() {
                    h(f, a);
                }
            });
        },
    );
    f.open(a);
}

/// The stash's current position: another program may have pushed one since the list was read.
fn stash_ref(root: &Path, s: &git::Stash) -> git::Res<String> {
    git::stashes(0, root)?.iter().find(|x| x.id == s.id).map(|x| format!("stash@{{{}}}", x.index)).ok_or_else(|| "This stash no longer exists".into())
}

// ------------------------------------------------------------------ worktrees

pub fn new_worktree(a: &mut App, root: PathBuf, from: Option<Ref>) {
    if no_repo(a) {
        return;
    }
    let mut f = with_repos(Form::new("worktree", "New Worktree", 560.0, "Create").labels(108.0), a);
    single_repo(&mut f, a, Some(root));
    let start = from.map(|r| r.name).unwrap_or_default();
    let f = f
        .row("from", "Check out:", Kind::Pick(field(&start), vec![]))
        .row("", "", Kind::Checks(vec![chk("new", "Create a new branch", true)]))
        .row("name", "Name:", Kind::Text(TextField::default()))
        .row("location", "Location:", Kind::Folder(TextField::default()))
        .row("", "", Kind::Checks(vec![chk("open", "Open the worktree when it is created", false)]))
        .on_change(|f, _| {
            let root = f.root().unwrap_or_default();
            let r = info(&root);
            set_options(f, "from", suggestions(&r, false));
            if f.text("from").is_empty()
                && let Some(b) = &r.branch
            {
                f.set_text("from", b);
            }
            dashes(f, "name");
            let new = f.on("new");
            f.hide("name", !new);
            let n = if new { f.text("name") } else { f.text("from") };
            // The suggested folder follows the name until the user changes it.
            let suggest = |n: &str| root.parent().unwrap_or(&root).join(format!("{}-{}", root.file_name().unwrap_or_default().to_string_lossy(), n.replace(['/', '\\'], "-"))).to_string_lossy().into_owned();
            let loc = f.text("location");
            let next = if n.is_empty() { String::new() } else { suggest(&n) };
            let follow = loc.is_empty() || loc == f.memo;
            if follow {
                f.set_text("location", &next);
                f.memo = next;
            }
            let loc = f.text("location");
            f.error = String::new();
            f.blocked = loc.is_empty() || f.text("from").is_empty() || new && n.is_empty();
            if new && !n.is_empty() {
                if let Some(e) = bad_name(&n) {
                    f.error = e.into();
                } else if r.local.iter().any(|b| b.name == n) {
                    f.error = format!("Branch '{n}' already exists");
                }
            } else if !new && r.local.iter().any(|b| b.name == n && b.worktree.is_some()) {
                f.error = format!("'{n}' is already checked out in another worktree");
            }
            if f.error.is_empty() && Path::new(&loc).read_dir().is_ok_and(|mut d| d.next().is_some()) {
                f.error = "The location is not empty".into();
            }
        })
        .on_ok(|f, a| {
            let Some(root) = f.root() else { return true };
            let (from, new, n, loc, open) = (f.text("from"), f.on("new"), f.text("name"), f.text("location"), f.on("open"));
            let path = PathBuf::from(&loc);
            ops::change(
                a,
                "New Worktree",
                move || {
                    if new { exec(&root, &["worktree", "add", "-b", &n, &loc, &from]) } else { exec(&root, &["worktree", "add", &loc, &from]) }
                },
                move |a, r| match r {
                    Ok(_) if open => a.open_project(&path),
                    r => ops::report(a, "New Worktree", &format!("Worktree created: {}", path.display()), r),
                },
            );
            true
        });
    f.open(a);
}

// ------------------------------------------------------------------ clone

/// The folder name git gives a clone of `url`.
fn repo_name(url: &str) -> String {
    let u = url.trim().trim_end_matches('/');
    u.rsplit(['/', ':', '\\']).next().unwrap_or_default().trim_end_matches(".git").to_string()
}

pub fn clone(a: &mut App) {
    let parent = crate::state::get("vcs.clone.parent")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(|| a.project.as_ref().and_then(|p| p.parent().map(Path::to_path_buf)))
        .or_else(|| std::env::var_os("USERPROFILE").or(std::env::var_os("HOME")).map(PathBuf::from))
        .unwrap_or_default();
    let recent: Vec<(String, String)> = crate::state::get("vcs.clone.recent").unwrap_or_default().split('\u{1e}').filter(|s| !s.is_empty()).map(|s| (s.to_string(), String::new())).collect();
    let mut f = Form::new("clone", "Clone Repository", 920.0, "Clone")
        .labels(124.0)
        .row("vcs", "Version control:", Kind::Combo(vec!["Git".into()], 0))
        .row("url", "URL:", Kind::Pick(TextField::default().placeholder("https://github.com/user/repository.git"), recent))
        .row("folder", "Directory:", Kind::Folder(TextField::new(parent.to_string_lossy())))
        .row("depth", "", Kind::Limit(chk("shallow", "Shallow clone with a history truncated to", false), TextField::new("1"), "commits".into()))
        .on_change(move |f, _| {
            let url = f.text("url");
            let name = repo_name(&url);
            // The directory follows the repository's name until the user edits its last part.
            let dir = PathBuf::from(f.text("folder"));
            let last = f.memo.clone();
            let base = if last.is_empty() { dir.clone() } else { dir.parent().unwrap_or(&dir).to_path_buf() };
            let follows = last.is_empty() || dir.file_name().is_some_and(|n| n.to_string_lossy() == last.as_str());
            if follows && name != last {
                let next = if name.is_empty() { base } else { base.join(&name) };
                f.set_text("folder", &next.to_string_lossy());
                f.memo = name;
            }
            let dir = PathBuf::from(f.text("folder"));
            f.error = if url.starts_with('-') { "Invalid repository URL".into() } else { String::new() };
            let depth_ok = !f.on("shallow") || f.text("depth").parse::<u32>().is_ok_and(|n| n > 0);
            f.blocked = url.is_empty() || !dir.is_absolute() || !depth_ok;
            if f.error.is_empty() && !url.is_empty() && dir.read_dir().is_ok_and(|mut d| d.next().is_some()) {
                f.error = format!("{} already exists and is not empty", dir.display());
            }
        })
        .on_ok(|f, a| {
            let (url, dir) = (f.text("url"), PathBuf::from(f.text("folder")));
            let depth = f.on("shallow").then(|| f.text("depth"));
            start_clone(a, url, dir, depth);
            true
        });
    f.sidebar = Some((vec![("Repository URL", icons::BRANCH)], 640.0));
    f.open(a);
}

fn start_clone(a: &mut App, url: String, dir: PathBuf, depth: Option<String>) {
    let mut recent: Vec<String> = crate::state::get("vcs.clone.recent").unwrap_or_default().split('\u{1e}').filter(|s| !s.is_empty() && *s != url).map(str::to_owned).collect();
    // An address with a password in it is not remembered.
    if !url.split_once("://").is_some_and(|(_, r)| r.split('/').next().is_some_and(|h| h.contains('@') && h.contains(':'))) {
        recent.insert(0, url.clone());
    }
    recent.truncate(10);
    crate::state::set("vcs.clone.recent", &recent.join("\u{1e}"));
    let Some(parent) = dir.parent().map(Path::to_path_buf) else { return };
    crate::state::set("vcs.clone.parent", &parent.to_string_lossy());
    a.notice(format!("Cloning {}…", repo_name(&url)), dir.to_string_lossy(), 0, vec![]);
    let target = dir.clone();
    let submodules = crate::state::options().vcs.git.clone_submodules;
    ops::change(
        a,
        "Clone",
        move || {
            std::fs::create_dir_all(&parent).map_err(|e| e.to_string())?;
            let d = dir.to_string_lossy().into_owned();
            let mut args = vec!["clone"];
            if submodules {
                args.push("--recurse-submodules");
            }
            if let Some(n) = &depth {
                args.extend(["--depth", n]);
            }
            args.extend(["--", &url, &d]);
            exec(&parent, &args)
        },
        move |a, r| match r {
            Err(e) => ops::failed(a, "Clone", &e),
            Ok(_) => {
                let t = target.clone();
                Ask::new("Open Project", format!("The repository was cloned to {}.\nDo you want to open it?", target.display())).button("Open", move |a| a.open_project(&t)).cancel("Not Now").open(a);
            }
        },
    );
}

// ------------------------------------------------------------------ remotes

pub struct Remotes {
    rows: Vec<(PathBuf, String, String)>,
    sel: usize,
    scroll: f32,
    list: R,
    loading: bool,
    done: bool,
}

const ADD: u32 = 10;
const REMOVE: u32 = 11;
const EDIT: u32 = 12;
const ROW: u32 = 100;

pub fn remotes(a: &mut App) {
    if no_repo(a) {
        return;
    }
    a.open_dialog(Box::new(Remotes { rows: vec![], sel: 0, scroll: 0.0, list: R::default(), loading: true, done: false }));
    load_remotes(a);
}

fn load_remotes(a: &mut App) {
    let roots: Vec<PathBuf> = repo::roots(a).into_iter().map(|r| r.0).collect();
    ops::run(
        a,
        move || {
            let mut v = Vec::new();
            for r in &roots {
                for l in git::git(r, &["remote", "-v"]).unwrap_or_default().lines() {
                    if let Some((n, u)) = l.strip_suffix(" (fetch)").and_then(|l| l.split_once('\t')) {
                        v.push((r.clone(), n.to_string(), u.to_string()));
                    }
                }
            }
            v
        },
        |a, v| {
            a.with_dialog(|d, _| {
                if let Some(d) = d.as_any().downcast_mut::<Remotes>() {
                    d.sel = d.sel.min(v.len().saturating_sub(1));
                    d.rows = v;
                    d.loading = false;
                }
            });
        },
    );
}

/// "Define Remote" / "Edit Remote"; both return to the list.
fn edit_remote(a: &mut App, old: Option<(PathBuf, String, String)>) {
    let (n, u) = old.as_ref().map(|o| (o.1.clone(), o.2.clone())).unwrap_or_default();
    let mut f = Form::new("remote", if old.is_some() { "Edit Remote" } else { "Define Remote" }, 520.0, "OK").labels(90.0);
    if old.is_none() {
        f = with_repos(f, a);
        if repo::cached(&f.roots[0]).is_none_or(|r| r.remotes.is_empty()) {
            f = f.row("name", "Name:", Kind::Text(field("origin")));
        }
    }
    if !f.items.iter().any(|i| i.key == "name") {
        f = f.row("name", "Name:", Kind::Text(field(&n)));
    }
    let f = f
        .row("url", "URL:", Kind::Text(TextField::new(u)))
        .on_change(|f, _| {
            let (n, u) = (f.text("name"), f.text("url"));
            f.error = if !n.is_empty() && bad_name(&n).is_some() { "Invalid remote name".into() } else { String::new() };
            f.blocked = n.is_empty() || u.is_empty() || u.starts_with('-');
        })
        .on_ok(move |f, a| {
            let (n, u) = (f.text("name"), f.text("url"));
            let old = old.clone();
            let root = old.as_ref().map(|o| o.0.clone()).or(f.root()).unwrap_or_default();
            remotes(a);
            ops::change(
                a,
                "Remote",
                move || match old {
                    None => exec(&root, &["remote", "add", &n, &u]),
                    Some((_, o, _)) => {
                        if o != n {
                            exec(&root, &["remote", "rename", &o, &n])?;
                        }
                        exec(&root, &["remote", "set-url", &n, &u])
                    }
                },
                |a, r| {
                    ops::report(a, "Remote", "", r);
                    load_remotes(a);
                },
            );
            false
        });
    f.open(a);
}

impl Remotes {
    fn table_h(&self) -> f32 {
        260.0
    }
    fn remove(&mut self, a: &mut App) {
        let Some((root, n, _)) = self.rows.get(self.sel).cloned() else { return };
        Ask::new("Remove Remote", format!("Remove remote '{n}'?\nIts remote-tracking branches are deleted."))
            .button("Remove", move |a| {
                remotes(a);
                ops::change(a, "Remove Remote", move || exec(&root, &["remote", "remove", &n]), |a, r| {
                    ops::report(a, "Remove Remote", "", r);
                    load_remotes(a);
                });
            })
            .cancel("Cancel")
            .open(a);
    }
}

impl Dialog for Remotes {
    fn title(&self) -> String {
        "Git Remotes".into()
    }
    fn size(&self) -> (f32, f32) {
        (600.0, 44.0 + self.table_h() + 60.0)
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let r = R::new(b.x + 16.0, b.y, b.w - 32.0, b.h - 60.0);
        a.gfx.stroke_round(r, 4.0, t.border_popup, 1.0);
        let any = self.rows.get(self.sel).is_some();
        for (i, (ic, id, on)) in [(icons::ADD, ADD, true), (icons::REMOVE, REMOVE, any), (icons::EDIT, EDIT, any)].into_iter().enumerate() {
            a.ui_icon_button(r.x + 5.0 + i as f32 * 25.0, r.y + 3.0, ic, Hit::Dialog(id), on);
        }
        let head = R::new(r.x + 1.0, r.y + 30.0, r.w - 2.0, 24.0);
        a.gfx.fill(head, t.popup);
        let c2 = head.x + 175.0;
        a.gfx.text("Name", R::new(head.x + 8.0, head.y, 150.0, 24.0), Font::Ui13, t.fg_muted, Align::Left);
        a.gfx.text("URL", R::new(c2, head.y, 150.0, 24.0), Font::Ui13, t.fg_muted, Align::Left);
        let list = R::new(head.x, head.b(), head.w, r.b() - head.b() - 1.0);
        self.list = list;
        let multi = repo::roots(a).len() > 1;
        self.scroll = self.scroll.clamp(0.0, (self.rows.len() as f32 * 24.0 - list.h).max(0.0));
        a.gfx.clip(list);
        for (i, (root, n, u)) in self.rows.iter().enumerate() {
            let row = R::new(list.x, list.y + i as f32 * 24.0 - self.scroll, list.w, 24.0);
            if row.b() < list.y || row.y > list.b() {
                continue;
            }
            if i == self.sel {
                a.gfx.fill(row, t.tree_selected);
            }
            let mut x = row.x + 8.0;
            if multi {
                a.gfx.fill_round(R::new(x, row.y + 7.0, 10.0, 10.0), 2.0, repo::color(root));
                x += 16.0;
            }
            a.gfx.text(n, R::new(x, row.y, c2 - x - 6.0, 24.0), Font::Ui13, t.fg_strong, Align::Left);
            let u = if multi { format!("{u}   ({})", repo::name_of(a, root)) } else { u.clone() };
            a.gfx.text(&u, R::new(c2, row.y, row.r() - c2 - 8.0, 24.0), Font::Ui13, t.fg_strong, Align::Left);
            a.push_hit(row, Hit::Dialog(ROW + i as u32));
        }
        a.gfx.unclip();
        if self.rows.is_empty() {
            a.ui_empty(list, if self.loading { "Loading…" } else { "No remotes defined" }, &[]);
        }
        let w = a.button_w("OK");
        a.ui_button(R::new(b.r() - 16.0 - w, b.b() - 44.0, w, 28.0), "OK", true, true, Hit::Dialog(1));
    }
    fn click(&mut self, a: &mut App, id: u32, _x: f32, _y: f32, n: u32) {
        match id {
            1 => self.done = true,
            ADD => edit_remote(a, None),
            EDIT => edit_remote(a, self.rows.get(self.sel).cloned()),
            REMOVE => self.remove(a),
            ROW.. => {
                self.sel = (id - ROW) as usize;
                if n == 2 {
                    edit_remote(a, self.rows.get(self.sel).cloned());
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_UP => self.sel = self.sel.saturating_sub(1),
            VK_DOWN => self.sel = (self.sel + 1).min(self.rows.len().saturating_sub(1)),
            VK_INSERT => edit_remote(a, None),
            VK_N if m.alt => edit_remote(a, None),
            VK_DELETE => self.remove(a),
            VK_F2 if !self.rows.is_empty() => edit_remote(a, self.rows.get(self.sel).cloned()),
            _ => return false,
        }
        let y = self.sel as f32 * 24.0;
        self.scroll = self.scroll.min(y).max(y + 24.0 - self.list.h);
        true
    }
    fn wheel(&mut self, _a: &mut App, _x: f32, _y: f32, l: f32) {
        self.scroll += l * 24.0;
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

/// Compare with Branch or Tag…: a revision, then its difference with the working tree.
pub fn compare_with(a: &mut App, paths: Vec<PathBuf>) {
    if no_repo(a) {
        return;
    }
    // Selected files name their repository themselves.
    let own = paths.first().and_then(|p| super::blame::locate(a, p)).map(|l| l.0);
    let known = own.clone();
    let form = Form::new("compare", "Compare with Branch or Revision", 520.0, "Compare").labels(108.0);
    let f = if own.is_some() { form } else { with_repos(form, a) }
        .row("rev", "Compare with:", Kind::Pick(TextField::default().placeholder("Branch, tag or commit hash"), vec![]))
        .on_change(move |f, _| {
            let r = known.clone().or_else(|| f.root()).map(|r| info(&r)).unwrap_or_default();
            set_options(f, "rev", suggestions(&r, false));
            f.blocked = f.text("rev").is_empty();
        })
        .on_ok(move |f, a| {
            let rev = f.text("rev");
            if let Some(root) = own.clone() {
                cmds::compare_paths(a, root, rev, paths.clone());
            } else if let Some(root) = f.root() {
                cmds::run(a, vec![root], cmds::Cmd::DiffWorktree(Ref::rev(&rev)));
            }
            true
        });
    f.open(a);
}

/// Menu commands with a dialog of their own. False when `c` is not one.
pub fn command(a: &mut App, c: &str) -> bool {
    let root = repo::roots(a).into_iter().next().map(|r| r.0);
    match c {
        "vcs.merge" => merge(a),
        "vcs.rebase" => rebase(a),
        "vcs.newTag" => new_tag(a, None, "HEAD"),
        "vcs.resetHead" => reset(a),
        "vcs.compareWithBranch" => compare_with(a, vec![]),
        "vcs.newWorktree" => {
            if let Some(r) = root {
                new_worktree(a, r, None)
            } else {
                no_repo(a);
            }
        }
        "vcs.unstash" => unstash(a),
        "vcs.clone" | "vcs.cloneProject" => clone(a),
        "vcs.manageRemotes" => remotes(a),
        "vcs.pull" => pull(a),
        "vcs.update" => update_project(a),
        "vcs.push" => super::push::open(a, None, None),
        "vcs.checkoutRevision" => match root {
            Some(r) => super::branches::revision_popup(a, r),
            None => {
                no_repo(a);
            }
        },
        "git.newbranch" => {
            let roots = repo::roots(a).into_iter().map(|r| r.0).take(1).collect();
            new_branch(a, roots, None)
        }
        "git.branches" => super::branches::open(a),
        "vcs.fetch" => {
            let roots: Vec<PathBuf> = repo::roots(a).into_iter().map(|r| r.0).collect();
            if roots.is_empty() {
                no_repo(a);
            } else {
                cmds::fetch(a, roots)
            }
        }
        "vcs.showConsole" | "vcs.worktrees" => {
            if a.bottom_tool != Some(crate::win::app::Tool::Git) {
                a.show_tool(crate::win::app::Tool::Git);
            }
            let tab = if c == "vcs.showConsole" { 1 } else { 2 };
            a.panel::<super::log::LogView, _>(crate::win::app::Tool::Git, |v, a| v.set_tab(a, tab));
        }
        _ => return false,
    }
    true
}
