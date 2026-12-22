//! The Git tool window's Log tab: branches, commits and the files of the selected commit.

use super::git::{Res, git};
use crate::icons;
use crate::win::{
    app::{App, Focus, Hit},
    diff::*,
    gfx::{Align, Font, R},
    input::Mods,
    panel::Panel,
    tools::Tool,
};
use std::{any::Any, path::Path, sync::mpsc};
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
        path: path.into(),
        left: DiffSide { title: old, text: left },
        right: DiffSide { title: rev.chars().take(8).collect(), text: right },
        right_editable: false,
    })
}

enum Answer {
    Log(Vec<String>, Vec<String>),
    Files(String, Vec<File>),
    Diff(DiffRequest),
    Worktrees(Vec<String>),
}

#[derive(Default)]
pub struct LogView {
    tab: u32,
    root: Option<std::path::PathBuf>,
    worktrees: Vec<String>,
    offset: usize,
    files: Vec<File>,
    graph:Vec<Lane>,
    rows: Vec<String>,
    branches: Vec<String>,
    filter: String,
    rev: Option<String>,
    scroll: usize,
    filescroll: usize,
    split: f32,
    rx: Option<mpsc::Receiver<Res<Answer>>>,
    /// Commit the context menu was opened on.
    menu_rev: Option<(String, String)>,
}

const COPY_HASH: u32 = 10;
const NEW_BRANCH: u32 = 11;
const NEW_TAG: u32 = 12;
const RESET_HARD: u32 = 13;
const EDIT_MESSAGE: u32 = 14;
const REBASE_FROM: u32 = 15;

/// IDEA's commit context menu in the Log: everything runs `git` in the terminal stream.
fn commit_menu(hash: &str) -> Vec<crate::win::menu::MenuItem> {
    use crate::win::menu::{Action, MenuItem};
    let item = |label: &str, action: Action| MenuItem::new(label, action);
    let g = |args: &[&str]| Action::Git(args.iter().map(|s| s.to_string()).collect());
    let p = |id| Action::Panel(Tool::Git, id);
    vec![
        item("Copy Revision Number", p(COPY_HASH)),
        item("Edit Commit Message...", p(EDIT_MESSAGE)),
        item("Interactively Rebase from Here...", p(REBASE_FROM)),
        MenuItem::sep(),
        item("Checkout Revision", g(&["checkout", hash])),
        item("New Branch…", p(NEW_BRANCH)),
        item("New Tag…", p(NEW_TAG)),
        MenuItem::sep(),
        item("Cherry-Pick", g(&["cherry-pick", hash])),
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

struct Lane{node:usize,enter:bool,through:Vec<usize>,parents:Vec<usize>}
fn lanes(rows:&[String])->Vec<Lane>{
    let mut slots:Vec<&str>=Vec::new();
    let mut graph=Vec::new();
    for row in rows{
        let mut parts=row.split('\t');
        let hash=parts.next().unwrap_or_default();
        let existing=slots.iter().position(|s|*s==hash);
        let node=existing.or_else(||slots.iter().position(|s|s.is_empty())).unwrap_or(slots.len());
        if node==slots.len(){slots.push("");}
        slots[node]="";
        let through=slots.iter().enumerate().filter_map(|(i,s)|(!s.is_empty()).then_some(i)).collect();
        let mut parents=Vec::new();
        for parent in parts.next().unwrap_or_default().split_whitespace(){
            let j=slots.iter().position(|s|*s==parent).unwrap_or_else(||{
                if parents.is_empty(){node}else{slots.iter().position(|s|s.is_empty()).unwrap_or(slots.len())}
            });
            if j==slots.len(){slots.push(parent)}else{slots[j]=parent}
            parents.push(j);
        }
        graph.push(Lane{node,enter:existing.is_some(),through,parents});
    }
    graph
}
#[test]
fn commit_menu_runs_git_on_the_row() {
    use crate::win::menu::Action;
    let items = commit_menu("abc123");
    let flat: Vec<_> = items.iter().flat_map(|i| std::iter::once(i).chain(i.children.iter())).collect();
    assert!(flat.iter().any(|i| matches!(&i.action, Action::Git(a) if a == &["cherry-pick", "abc123"])));
    assert!(flat.iter().any(|i| matches!(&i.action, Action::Git(a) if a == &["revert", "--no-edit", "abc123"])));
    // Hard reset goes through a confirmation, never straight to git.
    assert!(!flat.iter().any(|i| matches!(&i.action, Action::Git(a) if a.iter().any(|s| s == "--hard"))));
}
#[test]fn merge_graph(){
    let g=lanes(&["m\ta b".into(),"a\tc".into(),"b\tc".into(),"c\t".into()]);
    assert_eq!(g[0].parents,[0,1]);assert_eq!(g[1].through,[1]);
    assert_eq!(g[2].parents,[0]);assert!(g[3].parents.is_empty());
}
impl LogView {
    fn request(&mut self, a: &App, f: impl FnOnce(&Path) -> Res<Answer> + Send + 'static) {
        let Some(p) = self.root.clone().or_else(|| a.vcs_root.clone()).or_else(|| a.project.clone()) else { return };
        let notify = a.notify();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(f(&p));
            notify()
        });
    }
    pub fn show_branch(&mut self, a: &App, root: &Path, branch: &str) {
        self.root = Some(root.to_path_buf());
        self.filter = branch.to_owned();
        self.set_tab(a, 0);
    }
    pub fn set_tab(&mut self, a: &App, tab: u32) {
        self.tab = tab;
        self.offset = 0;
        self.rx = None;
        self.refresh(a);
    }
    pub fn refresh(&mut self, a: &App) {
        if self.tab == 1 {
            self.offset = 0;
            return;
        }
        if self.tab == 2 {
            return self.request(a, |p| {
                let list = git(p, &["worktree", "list"])?;
                Ok(Answer::Worktrees(list.lines().map(str::to_owned).collect()))
            });
        }
        let filter = self.filter.clone();
        self.request(a, move |p| {
            let branches = git(p, &["branch", "--format=%(refname:short)"])?;
            let rows = git(p, &["log", "-300", "--date=short", "--topo-order","--format=%H%x09%P%x09%s%d%x09%an%x09%ad", if filter.is_empty() { "--all" } else { &filter }, "--"])?;
            Ok(Answer::Log(rows.lines().map(str::to_owned).collect(), branches.lines().map(str::to_owned).collect()))
        })
    }
}

impl Panel for LogView {
    fn actions(&self, _: &App) -> Vec<(u32, icons::Icon, &'static str)> {
        vec![(1, icons::REFRESH, "Refresh")]
    }
    fn action(&mut self, a: &mut App, id: u32) {
        use crate::win::dialogs::{ConfirmDialog, InputDialog};
        let Some((hash, subject)) = self.menu_rev.clone().filter(|_| (COPY_HASH..=REBASE_FROM).contains(&id)) else {
            return self.refresh(a);
        };
        let short: String = hash.chars().take(8).collect();
        match id {
            COPY_HASH => {
                crate::win::sys::clipboard_set(a.hwnd, &hash);
                a.flash(format!("Copied {short}"));
            }
            EDIT_MESSAGE | REBASE_FROM => {
                let Some(root) = self.root.clone().or_else(|| a.vcs_root.clone()).or_else(|| a.project.clone()) else { return };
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
    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        if !(1000..=9999).contains(&id) {
            return;
        }
        let Some(line) = self.rows.get((id - 1000) as usize) else { return };
        let mut it = line.split('\t');
        let hash = it.next().unwrap_or_default().to_owned();
        it.next();
        let subject = it.next().unwrap_or_default().to_owned();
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
    fn subtitle(&self, _: &App) -> String {
        if self.tab == 1 { "Console" } else if self.tab == 2 { "Worktrees" } else if self.rx.is_some() { "Loading…" } else { "Log" }.into()
    }
    fn poll(&mut self, a: &mut App) {
        let Some(rx) = &self.rx else { return };
        let ans = match rx.try_recv() {
            Ok(x) => x,
            Err(mpsc::TryRecvError::Empty) => return,
            _ => Err("Git worker exited".into()),
        };
        self.rx = None;
        match ans {
            Err(e) => a.flash(e),
            Ok(Answer::Worktrees(rows)) => self.worktrees = rows,
            Ok(Answer::Log(rows, branches)) => {
                self.graph=lanes(&rows);
                self.rows = rows;
                self.branches = branches;
                self.files.clear();
                self.rev = None;
                self.scroll = 0;
            }
            Ok(Answer::Files(rev, files)) => {
                self.rev = Some(rev);
                self.files = files;
                self.filescroll = 0
            }
            Ok(Answer::Diff(d)) => open_diff(a, DiffSet { title: "Diff".into(), files: vec![d], selected: 0 }),
        }
    }
    fn paint(&mut self, a: &mut App, t: Tool, b: R) {
        let hit = |id| Hit::Panel(t, id);
        let theme = a.theme;
        let focus = a.focus == Focus::Panel(t);
        a.gfx.clip(b);
        for (i, label) in ["Log", "Console", "Worktrees"].iter().enumerate() {
            let r = R::new(b.x + i as f32 * 88., b.y, 88., 24.);
            a.ui_row_bg(r, self.tab == i as u32, focus, hit(20 + i as u32));
            a.gfx.text(label, r, Font::Ui13, theme.fg_strong, Align::Center);
        }
        let b = R::new(b.x, b.y + 24., b.w, (b.h - 24.).max(0.));
        if self.tab != 0 {
            let visible = (b.h / 20.) as usize;
            let line = |i: usize| R::new(b.x + 6., b.y + i as f32 * 20., b.w - 12., 20.);
            if self.tab == 1 {
                let last = super::ops::console_len().saturating_sub(visible);
                self.offset = self.offset.min(last);
                for (i, l) in super::ops::console_lines(last - self.offset, visible).iter().enumerate() {
                    let color = match l.kind {
                        super::ops::Kind::Command => theme.accent,
                        super::ops::Kind::Error => super::pal(theme.dark).deleted,
                        super::ops::Kind::Output => theme.fg_strong,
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
        let w = (b.w * 0.19).min(212.);
        let end = b.x + b.w * 0.73;
        self.split = end;
        let list = R::new(end, b.y, b.r() - end, b.h);
        for (i, s) in std::iter::once("All Branches").chain(self.branches.iter().map(String::as_str)).take((b.h / 24.) as usize).enumerate() {
            let r = R::new(b.x, b.y + i as f32 * 24., w, 24.);
            let sel = if i == 0 { self.filter.is_empty() } else { self.filter == s };
            a.ui_tree_row(r, 0, false, false, Some(icons::BRANCH), s, "", sel, focus, hit(100 + i as u32))
        }
        for (i, line) in self.rows.iter().enumerate().skip(self.scroll).take((b.h / 24.) as usize) {
            let mut it = line.split('\t');
            let hash = it.next().unwrap_or_default();
            it.next();
            let subject = it.next().unwrap_or_default();
            let author = it.next().unwrap_or_default();
            let date = it.next().unwrap_or_default();
            let r = R::new(b.x + w, b.y + (i - self.scroll) as f32 * 24., end - b.x - w, 24.);
            a.ui_row_bg(r, self.rev.as_deref() == Some(hash), focus, hit(1000 + i as u32));
            let width=(r.w*0.25).min(96.);
            if let Some(l)=self.graph.get(i){
                let x=|j:usize|r.x+9.+j as f32*11.;
                let color=|j:usize|[theme.accent,0x65b576ff,0xdf9252ff,0xb086daff][j%4];
                a.gfx.clip(R::new(r.x,r.y,width,r.h));
                for &j in &l.through{a.gfx.segment(x(j),r.y,x(j),r.b(),color(j));}
                if l.enter{a.gfx.segment(x(l.node),r.y,x(l.node),r.y+12.,color(l.node));}
                for &j in &l.parents{a.gfx.segment(x(l.node),r.y+12.,x(j),r.b(),color(j));}
                a.gfx.ellipse(x(l.node),r.y+12.,4.,color(l.node));
                a.gfx.unclip();
            }
            a.gfx.text(subject, R::new(r.x+width, r.y, r.w * 0.62-width, r.h), Font::Ui13, theme.fg_strong, Align::Left);
            a.gfx.text(&format!("{author}   {date}  "), R::new(r.x + r.w * 0.62, r.y, r.w * 0.38, r.h), Font::Code12, theme.fg_muted, Align::Right)
        }
        for x in [end, b.x + w] {
            a.gfx.fill(R::new(x, b.y, 1., b.h), theme.border)
        }
        let visible = (list.h / 24.) as usize;
        self.filescroll = self.filescroll.min(self.files.len().saturating_sub(visible));
        for (i, c) in self.files.iter().enumerate().skip(self.filescroll).take(visible) {
            let y = list.y + (i - self.filescroll) as f32 * 24.;
            let x = list.x + 6.;
            let name = c.path.rsplit('/').next().unwrap_or_default();
            let r = R::new(x, y, list.r() - x, 24.);
            a.ui_row_bg(r, false, focus, hit(10000000 + i as u32));
            a.gfx.icon(icons::for_file(name), theme.dark, x, y + 4., 16.);
            let color = if c.status.starts_with('D') {
                theme.fg_muted
            } else if c.status.starts_with('A') {
                if theme.dark { 0x73bd79ff } else { 0x067d17ff }
            } else {
                theme.vcs_modified
            };
            a.gfx.text(&format!("{}  {}", name, c.path.rsplit_once('/').map(|p| p.0).unwrap_or("")), R::new(x + 22., y, r.w - 22., 24.), Font::Ui13, color, Align::Left)
        }
        a.gfx.unclip()
    }
    fn click(&mut self, a: &mut App, id: u32, _x: f32, _y: f32, _n: u32) {
        match id {
            20..=22 => self.set_tab(a, id - 20),
            100..=999 => {
                self.filter = if id == 100 { String::new() } else { self.branches[(id - 101) as usize].clone() };
                self.refresh(a)
            }
            1000..=9999 => {
                let Some(line) = self.rows.get((id - 1000) as usize) else { return };
                let hash = line.split('\t').next().unwrap_or_default().to_owned();
                self.request(a, move |p| {
                    let data = git(p, &["diff-tree", "--root", "--first-parent", "-m", "--no-commit-id", "--no-renames", "--name-status", "-r", "-z", &hash])?;
                    let files = data.split_terminator('\0').collect::<Vec<_>>().chunks_exact(2).map(|s| File { status: s[0].into(), path: s[1].into() }).collect();
                    Ok(Answer::Files(hash, files))
                })
            }
            10000000.. => {
                if let (Some(f), Some(rev)) = (self.files.get((id - 10000000) as usize).cloned(), self.rev.clone()) {
                    self.request(a, move |p| Ok(Answer::Diff(diff(p, &f, &rev)?)))
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, v: u16, _m: &Mods) -> bool {
        if VIRTUAL_KEY(v) == VK_F5 {
            self.refresh(a);
            return true;
        }
        false
    }
    fn wheel(&mut self, _: &mut App, x: f32, _: f32, l: f32) {
        if self.tab != 0 {
            self.offset = (self.offset as f32 + if self.tab == 1 { -l } else { l }).max(0.) as usize;
        } else if x < self.split {
            self.scroll = ((self.scroll as f32 + l).max(0.) as usize).min(self.rows.len().saturating_sub(1))
        } else {
            self.filescroll = (self.filescroll as f32 + l).max(0.) as usize
        }
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}
