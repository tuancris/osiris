//! What the branch widgets know about a repository: branches with their tracking state, tags,
//! remotes, recently checked out branches and an operation git stopped in the middle of.

use super::git::{Res, git};
use super::ops;
use crate::win::app::App;
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum RefKind {
    #[default]
    Local,
    Remote,
    Tag,
    /// A commit hash or any other revision.
    Rev,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct Ref {
    pub kind: RefKind,
    pub name: String,
}

impl Ref {
    pub fn local(n: &str) -> Self {
        Self { kind: RefKind::Local, name: n.into() }
    }
    pub fn remote(n: &str) -> Self {
        Self { kind: RefKind::Remote, name: n.into() }
    }
    pub fn tag(n: &str) -> Self {
        Self { kind: RefKind::Tag, name: n.into() }
    }
    pub fn rev(n: &str) -> Self {
        Self { kind: RefKind::Rev, name: n.into() }
    }
    /// The unambiguous name git resolves even when a tag and a branch share a name.
    pub fn full(&self) -> String {
        match self.kind {
            RefKind::Local => format!("refs/heads/{}", self.name),
            RefKind::Remote => format!("refs/remotes/{}", self.name),
            RefKind::Tag => format!("refs/tags/{}", self.name),
            RefKind::Rev => self.name.clone(),
        }
    }
}

#[derive(Clone, Default, Debug)]
pub struct Branch {
    pub name: String,
    pub upstream: Option<String>,
    /// The upstream was configured but is no longer on the remote.
    pub gone: bool,
    pub ahead: u32,
    pub behind: u32,
    pub commit: String,
    pub time: i64,
    pub worktree: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stopped {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

impl Stopped {
    pub fn label(self) -> &'static str {
        match self {
            Stopped::Merge => "Merge",
            Stopped::Rebase => "Rebase",
            Stopped::CherryPick => "Cherry-Pick",
            Stopped::Revert => "Revert",
        }
    }
    pub fn command(self) -> &'static str {
        match self {
            Stopped::Merge => "merge",
            Stopped::Rebase => "rebase",
            Stopped::CherryPick => "cherry-pick",
            Stopped::Revert => "revert",
        }
    }
}

#[derive(Clone, Default, Debug)]
pub struct Repo {
    pub root: PathBuf,
    /// Current branch; None when HEAD is detached.
    pub branch: Option<String>,
    pub head_commit: Option<String>,
    pub local: Vec<Branch>,
    pub remote: Vec<Branch>,
    pub tags: Vec<String>,
    pub remotes: Vec<(String, String)>,
    pub recent: Vec<String>,
    pub stopped: Option<Stopped>,
}

impl Repo {
    pub fn current(&self) -> Option<&Branch> {
        let b = self.branch.as_deref()?;
        self.local.iter().find(|x| x.name == b)
    }
    /// The current branch, or the short commit of a detached HEAD.
    pub fn head_label(&self) -> String {
        self.branch.clone().unwrap_or_else(|| self.head_commit.as_deref().map(|c| c.chars().take(8).collect()).unwrap_or_default())
    }
    /// The remote and branch parts of `origin/feature/x`.
    pub fn split_remote<'a>(&self, name: &'a str) -> (&'a str, &'a str) {
        self.remotes
            .iter()
            .filter_map(|(r, _)| name.strip_prefix(r.as_str()).and_then(|rest| rest.strip_prefix('/')).map(|b| (&name[..r.len()], b)))
            .max_by_key(|(r, _)| r.len())
            .or_else(|| name.split_once('/'))
            .unwrap_or(("origin", name))
    }
    pub fn default_remote(&self) -> Option<&str> {
        self.remotes.iter().find(|r| r.0 == "origin").or(self.remotes.first()).map(|r| r.0.as_str())
    }
    pub fn has(&self, r: &Ref) -> bool {
        match r.kind {
            RefKind::Local => self.local.iter().any(|b| b.name == r.name),
            RefKind::Remote => self.remote.iter().any(|b| b.name == r.name),
            RefKind::Tag => self.tags.contains(&r.name),
            RefKind::Rev => true,
        }
    }
}

fn git_dir(root: &Path) -> Option<PathBuf> {
    let dot = root.join(".git");
    if dot.is_dir() {
        return Some(dot);
    }
    // A worktree or submodule: `.git` is a file naming the real folder.
    let text = std::fs::read_to_string(&dot).ok()?;
    let p = PathBuf::from(text.strip_prefix("gitdir:")?.trim());
    Some(if p.is_absolute() { p } else { root.join(p) })
}

pub fn stopped(root: &Path) -> Option<Stopped> {
    let d = git_dir(root)?;
    if d.join("rebase-merge").exists() || d.join("rebase-apply").exists() {
        return Some(Stopped::Rebase);
    }
    [("MERGE_HEAD", Stopped::Merge), ("CHERRY_PICK_HEAD", Stopped::CherryPick), ("REVERT_HEAD", Stopped::Revert)].into_iter().find(|(f, _)| d.join(f).exists()).map(|x| x.1)
}

/// Reads the repository. `track` also counts the commits ahead of and behind the upstreams,
/// which takes long with many diverged branches.
pub fn load(root: &Path, track: bool) -> Res<Repo> {
    let mut r = Repo { root: root.to_path_buf(), ..Default::default() };
    r.branch = git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"]).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    r.head_commit = git(root, &["rev-parse", "--verify", "--quiet", "HEAD"]).ok().map(|s| s.trim().to_string());
    r.stopped = stopped(root);
    let track_f = if track { "%(upstream:track,nobracket)" } else { "" };
    let format = format!("--format=%(refname)%1f%(symref)%1f%(objectname)%1f%(upstream)%1f{track_f}%1f%(committerdate:unix)%1f%(worktreepath)");
    for l in git(root, &["for-each-ref", &format, "refs/heads", "refs/remotes"])?.lines() {
        let f: Vec<&str> = l.split('\u{1f}').collect();
        if f.len() < 7 || !f[1].is_empty() {
            continue;
        }
        let count = |word: &str| f[4].split(", ").find_map(|p| p.strip_prefix(word)).and_then(|n| n.trim().parse().ok()).unwrap_or(0);
        let mut b = Branch {
            name: String::new(),
            upstream: f[3].strip_prefix("refs/remotes/").or(f[3].strip_prefix("refs/heads/")).map(str::to_owned),
            gone: f[4] == "gone",
            ahead: count("ahead "),
            behind: count("behind "),
            commit: f[2].into(),
            time: f[5].trim().parse().unwrap_or(0),
            worktree: Some(f[6].to_string()).filter(|s| !s.is_empty()),
        };
        if let Some(n) = f[0].strip_prefix("refs/heads/") {
            b.name = n.into();
            r.local.push(b);
        } else if let Some(n) = f[0].strip_prefix("refs/remotes/") {
            b.name = n.into();
            r.remote.push(b);
        }
    }
    // An empty repository: the unborn branch is still the current one.
    if let Some(b) = r.branch.clone().filter(|b| !r.local.iter().any(|x| &x.name == b)) {
        r.local.insert(0, Branch { name: b, ..Default::default() });
    }
    r.tags = git(root, &["for-each-ref", "--sort=-creatordate", "--count=3000", "--format=%(refname:strip=2)", "refs/tags"])?.lines().map(str::to_owned).collect();
    for l in git(root, &["remote", "-v"]).unwrap_or_default().lines() {
        if let Some((name, url)) = l.strip_suffix(" (fetch)").and_then(|l| l.split_once('\t')) {
            r.remotes.push((name.into(), url.into()));
        }
    }
    let log = git(root, &["log", "-g", "-n", "300", "--format=%gs", "HEAD", "--"]).unwrap_or_default();
    for l in log.lines() {
        let Some((from, to)) = l.strip_prefix("checkout: moving from ").and_then(|l| l.split_once(" to ")) else { continue };
        for n in [to, from] {
            if r.branch.as_deref() != Some(n) && !r.recent.iter().any(|x| x == n) && r.local.iter().any(|b| b.name == n) {
                r.recent.push(n.into());
            }
        }
    }
    r.recent.truncate(5);
    Ok(r)
}

// ------------------------------------------------------------------ repositories of the project

thread_local! {
    static ROOTS: RefCell<(Option<PathBuf>, Vec<(PathBuf, String)>)> = const { RefCell::new((None, Vec::new())) };
    static CACHE: RefCell<HashMap<PathBuf, Rc<Repo>>> = RefCell::new(HashMap::new());
}

/// The Commit tool window found the project's repositories.
pub fn set_roots(project: Option<PathBuf>, roots: Vec<(PathBuf, String)>) {
    ROOTS.with(|r| *r.borrow_mut() = (project, roots));
}

/// (root, name) of every repository of the project, the active one first.
pub fn roots(a: &App) -> Vec<(PathBuf, String)> {
    let mut v = ROOTS.with(|r| {
        let r = r.borrow();
        if r.0 == a.project { r.1.clone() } else { vec![] }
    });
    if v.is_empty()
        && let Some(r) = a.vcs_root.clone()
    {
        let n = r.file_name().unwrap_or_default().to_string_lossy().into_owned();
        v.push((r, n));
    }
    if let Some(i) = v.iter().position(|r| Some(&r.0) == a.vcs_root.as_ref()) {
        let cur = v.remove(i);
        v.insert(0, cur);
    }
    v
}

pub fn name_of(a: &App, root: &Path) -> String {
    roots(a).into_iter().find(|r| r.0 == root).map(|r| r.1).unwrap_or_else(|| root.file_name().unwrap_or_default().to_string_lossy().into_owned())
}

/// The position of a repository in the project gives it its colour (log stripe, popup square).
pub fn color(root: &Path) -> u32 {
    const COLORS: [u32; 10] = [0x865762ff, 0x436946ff, 0x5b53afff, 0x825845ff, 0x389895ff, 0x826a41ff, 0x88458aff, 0x947259ff, 0x178e63ff, 0x583d7aff];
    let i = ROOTS.with(|r| r.borrow().1.iter().position(|x| x.0 == root)).unwrap_or(0);
    COLORS[i % COLORS.len()]
}

pub fn cached(root: &Path) -> Option<Rc<Repo>> {
    CACHE.with(|c| c.borrow().get(root).cloned())
}

/// Loads the repositories off the UI thread; `done` runs twice, first without tracking counts.
pub fn fetch(a: &App, roots: Vec<PathBuf>, done: impl Fn(&mut App) + 'static) {
    let done = Rc::new(done);
    for track in [false, true] {
        let (roots, done) = (roots.clone(), done.clone());
        ops::run(
            a,
            move || roots.iter().filter_map(|r| load(r, track).ok()).collect::<Vec<_>>(),
            move |a, repos| {
                CACHE.with(|c| {
                    let mut c = c.borrow_mut();
                    for r in repos {
                        // The quick pass must not blank the counts it has not read.
                        if !track && let Some(old) = c.get(&r.root) {
                            let mut r = r;
                            for b in &mut r.local {
                                if let Some(o) = old.local.iter().find(|o| o.name == b.name && o.commit == b.commit && o.upstream == b.upstream) {
                                    (b.ahead, b.behind, b.gone) = (o.ahead, o.behind, o.gone);
                                }
                            }
                            c.insert(r.root.clone(), Rc::new(r));
                        } else {
                            c.insert(r.root.clone(), Rc::new(r));
                        }
                    }
                });
                done(a);
            },
        );
    }
}

// ------------------------------------------------------------------ favourites

fn fav_key(root: &Path) -> String {
    format!("vcs.favorites.{}", super::git::norm(root).replace('=', "%3d"))
}

fn fav_id(r: &Ref) -> String {
    r.full()
}

fn default_favorite(r: &Ref) -> bool {
    match r.kind {
        RefKind::Local => matches!(r.name.as_str(), "main" | "master"),
        RefKind::Remote => matches!(r.name.as_str(), "origin/main" | "origin/master"),
        _ => false,
    }
}

pub fn is_favorite(root: &Path, r: &Ref) -> bool {
    let id = fav_id(r);
    let s = crate::state::get(&fav_key(root)).unwrap_or_default();
    s.split('\u{1e}').find_map(|l| (l.get(1..) == Some(id.as_str())).then(|| l.starts_with('+'))).unwrap_or_else(|| default_favorite(r))
}

pub fn set_favorite(root: &Path, r: &Ref, on: bool) {
    let id = fav_id(r);
    let s = crate::state::get(&fav_key(root)).unwrap_or_default();
    let mut v: Vec<String> = s.split('\u{1e}').filter(|l| !l.is_empty() && l.get(1..) != Some(id.as_str())).map(str::to_owned).collect();
    if on != default_favorite(r) {
        v.push(format!("{}{id}", if on { '+' } else { '-' }));
    }
    crate::state::set(&fav_key(root), &v.join("\u{1e}"));
}

/// Branch globs of Settings › Version Control › Git › Protected branches.
pub fn is_protected(branch: &str) -> bool {
    fn glob(p: &[u8], s: &[u8]) -> bool {
        match p.first() {
            None => s.is_empty(),
            Some(b'*') => (0..=s.len()).any(|i| glob(&p[1..], &s[i..])),
            Some(c) => s.first() == Some(c) && glob(&p[1..], &s[1..]),
        }
    }
    crate::state::options().vcs.git.protected_branches.split([';', ',']).map(str::trim).filter(|p| !p.is_empty()).any(|p| glob(p.as_bytes(), branch.as_bytes()))
}
