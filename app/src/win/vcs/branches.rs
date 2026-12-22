//! The branches popup of the toolbar's VCS widget (OpenIDEA's BranchWidget): a search field,
//! the common Git actions, the project's repositories and collapsible groups of branches with
//! folders. With several repositories one opens a second column with its own branches.

use super::cmds::{self, Cmd};
use super::ic;
use super::repo::{self, Ref, RefKind, Repo, Stopped};
use crate::icons::{self, Icon};
use crate::win::{
    app::{App, Hit},
    gfx::{Align, Font, R},
    input::{Mods, mods},
    menu::{Action, MenuItem},
    panel::Dialog,
    ui::TextField,
};
use std::{any::Any, collections::BTreeMap, collections::HashSet, path::PathBuf, rc::Rc};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const FIELD: u32 = 1;
const FETCH: u32 = 2;
const GEAR: u32 = 3;
const BG: u32 = 4;
const ROW: u32 = 1000;
const STAR: u32 = 20_000;
/// Added to a hit id of the second column.
const SIDE: u32 = 50_000;
const CMD: u32 = 200_000;
const O_PREFIX: u32 = 300_000;
const O_RECENT: u32 = 300_001;
const O_TAGS: u32 = 300_002;
const ROW_H: f32 = 24.0;
const SEP_H: f32 = 9.0;
const HEAD_H: f32 = 41.0;
const MAX_LIST: f32 = 440.0;

#[derive(Clone, Debug)]
pub enum Row {
    Sep,
    Act { label: String, key: &'static str, icon: Icon, cmd: Cmd },
    Repo { root: PathBuf, name: String, head: String },
    Group { key: String, label: String },
    Folder { key: String, label: String, depth: usize },
    Ref { r: Ref, label: String, depth: usize },
    Note(String),
}

impl Row {
    fn h(&self) -> f32 {
        if matches!(self, Row::Sep) { SEP_H } else { ROW_H }
    }
    fn selectable(&self) -> bool {
        !matches!(self, Row::Sep | Row::Note(_))
    }
}

struct Pane {
    /// Repositories the refs of this column act on; the first gives current branch and tracking.
    roots: Vec<PathBuf>,
    /// The second column: branches of one repository without the project-wide actions.
    single: bool,
    field: TextField,
    rows: Vec<Row>,
    sel: Option<usize>,
    scroll: f32,
    r: R,
    list: R,
    field_r: R,
}

pub struct Branches {
    all: Vec<(PathBuf, String)>,
    main: Pane,
    side: Option<Pane>,
    in_side: bool,
    closed: HashSet<String>,
    opened: HashSet<String>,
    at: R,
    cmds: Vec<(Vec<PathBuf>, Cmd)>,
    done: bool,
}

fn flag(k: &str) -> bool {
    crate::state::get(k).as_deref() != Some("0")
}

pub fn open(a: &mut App) {
    let all = repo::roots(a);
    if all.is_empty() {
        a.notice("No Git repository", "Open a project under Git first.", 1, vec![]);
        return;
    }
    let sync = crate::state::options().vcs.git.sync_branch_operations && all.len() > 1;
    let roots: Vec<PathBuf> = if sync { all.iter().map(|r| r.0.clone()).collect() } else { vec![all[0].0.clone()] };
    let b = a.hit_rect(Hit::Branch);
    let w = if all.len() > 1 { 440.0 } else { 380.0 };
    let at = if b.w > 0.0 { R::new(b.x, b.b() + 2.0, w, 1.0) } else { R::new(((a.width - w) / 2.0).max(0.0), 44.0, w, 1.0) };
    let hint = if all.len() > 1 { "Search for branches, actions, repositories" } else { "Search branches and actions" };
    let mut d = Branches {
        main: Pane::new(roots, false, hint),
        all: all.clone(),
        side: None,
        in_side: false,
        closed: HashSet::new(),
        opened: HashSet::new(),
        at,
        cmds: vec![],
        done: false,
    };
    d.rebuild();
    a.open_dialog(Box::new(d));
    repo::fetch(a, all.into_iter().map(|r| r.0).collect(), |a| {
        a.with_dialog(|d, _| {
            if let Some(b) = d.as_any().downcast_mut::<Branches>() {
                b.rebuild();
            }
        });
    });
}

impl Pane {
    fn new(roots: Vec<PathBuf>, single: bool, hint: &str) -> Self {
        Self { roots, single, field: TextField::default().placeholder(hint), rows: vec![], sel: None, scroll: 0.0, r: R::default(), list: R::default(), field_r: R::default() }
    }
    fn content(&self) -> f32 {
        self.rows.iter().map(Row::h).sum::<f32>() + 12.0
    }
    fn row_y(&self, i: usize) -> f32 {
        self.rows[..i].iter().map(Row::h).sum::<f32>() + 6.0
    }
    fn step(&mut self, down: bool) {
        let n = self.rows.len();
        if n == 0 {
            return;
        }
        let mut i = self.sel.unwrap_or(if down { n - 1 } else { 0 });
        for _ in 0..n {
            i = if down { (i + 1) % n } else { (i + n - 1) % n };
            if self.rows[i].selectable() {
                break;
            }
        }
        self.sel = Some(i);
        self.reveal();
    }
    fn reveal(&mut self) {
        let Some(i) = self.sel.filter(|i| *i < self.rows.len()) else { return };
        let y = self.row_y(i);
        let h = self.list.h.max(ROW_H);
        self.scroll = self.scroll.min(y - 6.0).max(y + ROW_H + 6.0 - h).max(0.0);
    }
}

#[derive(Default)]
struct Dir {
    dirs: BTreeMap<String, Dir>,
    refs: Vec<(String, Ref)>,
}

impl Dir {
    fn add(&mut self, path: &str, r: Ref, group: bool) {
        match path.split_once('/').filter(|_| group) {
            Some((d, rest)) => self.dirs.entry(d.to_string()).or_default().add(rest, r, group),
            None => self.refs.push((path.to_string(), r)),
        }
    }
}

struct Build<'a> {
    q: String,
    closed: &'a HashSet<String>,
    opened: &'a HashSet<String>,
    rows: Vec<Row>,
}

impl Build<'_> {
    fn hit(&self, s: &str) -> bool {
        let s = s.to_lowercase();
        self.q.split_whitespace().all(|w| s.contains(w))
    }
    fn is_open(&self, key: &str, default: bool) -> bool {
        !self.q.is_empty() || if default { !self.closed.contains(key) } else { self.opened.contains(key) }
    }
    fn dir(&mut self, d: &Dir, key: &str, depth: usize) {
        // Branches and folders in one alphabetical list, folders first, as the reference does.
        for (n, sub) in &d.dirs {
            let k = format!("{key}/{n}");
            self.rows.push(Row::Folder { key: k.clone(), label: n.clone(), depth });
            // Folders of a remote (origin) start open, folders of branches closed.
            if self.is_open(&k, key == "remote") {
                self.dir(sub, &k, depth + 1);
            }
        }
        for (l, r) in &d.refs {
            self.rows.push(Row::Ref { r: r.clone(), label: l.clone(), depth });
        }
    }
    /// A group of refs, favourites and the current branch first. Nothing without a match.
    fn group(&mut self, key: &str, label: &str, refs: Vec<Ref>, open: bool, folders: bool, first: &dyn Fn(&Ref) -> u8) {
        let mut refs: Vec<Ref> = refs.into_iter().filter(|r| self.hit(&r.name)).collect();
        if refs.is_empty() {
            return;
        }
        self.rows.push(Row::Group { key: key.into(), label: label.into() });
        if !self.is_open(key, open) {
            return;
        }
        if folders && key != "recent" {
            refs.sort_by(|a, b| first(a).cmp(&first(b)).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        }
        let mut root = Dir::default();
        for r in refs {
            let name = r.name.clone();
            // The current branch and favourites of the local list stay outside the folders.
            if folders && first(&r) < 2 && r.kind == RefKind::Local {
                self.rows.push(Row::Ref { r, label: name, depth: 0 });
            } else {
                root.add(&name, r, folders);
            }
        }
        self.dir(&root, key, 0);
    }
}

/// Rows of a column. `repos` holds what is loaded of its repositories.
#[allow(clippy::too_many_arguments)]
fn build(pane_roots: &[PathBuf], single: bool, all: &[(PathBuf, String)], q: &str, closed: &HashSet<String>, opened: &HashSet<String>) -> Vec<Row> {
    let mut b = Build { q: q.trim().to_lowercase(), closed, opened, rows: vec![] };
    let repos: Vec<Rc<Repo>> = pane_roots.iter().filter_map(|r| repo::cached(r)).collect();
    let multi = all.len() > 1;
    let act = |label: &str, key: &'static str, icon: Icon, cmd: Cmd| Row::Act { label: label.into(), key, icon, cmd };
    let mut blocks: Vec<Vec<Row>> = Vec::new();
    if !single {
        let stopped = repos.iter().find_map(|r| r.stopped);
        if let Some(s) = stopped {
            let l = s.label();
            let mut v = vec![act("Resolve Conflicts…", "", ic::MERGE, Cmd::Resolve)];
            if s != Stopped::Merge {
                v.push(act(&format!("Continue {l}"), "", ic::CONTINUE, Cmd::Continue(s)));
            }
            if s == Stopped::Rebase || s == Stopped::CherryPick {
                v.push(act("Skip Commit", "", icons::REFRESH, Cmd::Skip(s)));
            }
            v.push(act(&format!("Abort {l}"), "", ic::ABORT, Cmd::Abort(s)));
            blocks.push(v);
        }
        blocks.push(vec![
            act("Update Project…", "Ctrl+T", ic::UPDATE, Cmd::Update),
            act("Commit…", "Ctrl+K", ic::COMMIT, Cmd::Commit),
            act("Push…", "Ctrl+Shift+K", ic::PUSH, Cmd::Push),
            act("Incoming and Outgoing Commits…", "", icons::HISTORY, Cmd::Incoming),
        ]);
    }
    let mut v = Vec::new();
    if single {
        v.push(act("New Branch…", "Ctrl+Alt+N", icons::ADD, Cmd::NewBranch(None)));
        v.push(act("New Worktree…", "", icons::FOLDER, Cmd::NewWorktree(None)));
    } else {
        v.push(act("New Worktree…", "", icons::FOLDER, Cmd::NewWorktree(None)));
        v.push(act("New Branch…", "Ctrl+Alt+N", icons::ADD, Cmd::NewBranch(None)));
    }
    v.push(act("Checkout Tag or Revision…", "", icons::BRANCH, Cmd::CheckoutRevision));
    blocks.push(v);
    if !single && multi {
        blocks.push(all.iter().map(|(root, name)| Row::Repo { root: root.clone(), name: name.clone(), head: repo::cached(root).map(|r| r.head_label()).unwrap_or_default() }).collect());
    }
    for bl in blocks {
        let own: Vec<Row> = bl
            .into_iter()
            .filter(|r| match r {
                Row::Act { label, .. } => b.hit(label),
                Row::Repo { name, .. } => b.hit(name),
                _ => true,
            })
            .collect();
        if own.is_empty() {
            continue;
        }
        if !b.rows.is_empty() {
            b.rows.push(Row::Sep);
        }
        b.rows.extend(own);
    }
    let Some(first) = repos.first().cloned() else {
        b.rows.push(Row::Sep);
        b.rows.push(Row::Note("Loading branches…".into()));
        return b.rows;
    };
    if !b.rows.is_empty() {
        b.rows.push(Row::Sep);
    }
    let sync = pane_roots.len() > 1;
    if sync && repos.windows(2).any(|w| w[0].head_label() != w[1].head_label()) {
        b.rows.push(Row::Note("Branches have diverged".into()));
    }
    let name = all.iter().find(|r| r.0 == pane_roots[0]).map(|r| r.1.clone()).unwrap_or_default();
    let title = |k: &str| match (multi && !single, sync) {
        (false, _) => k.to_string(),
        (true, true) if k == "Tags" => "Common Tags".into(),
        (true, true) => format!("Common {k} Branches"),
        (true, false) if k == "Tags" => format!("Tags in {name}"),
        (true, false) => format!("{k} Branches in {name}"),
    };
    // Several repositories acting together: only what all of them have.
    let common = |r: &Ref| repos.iter().all(|x| x.has(r));
    let by_prefix = flag("vcs.branches.groupByPrefix");
    let root = pane_roots[0].clone();
    let cur = first.branch.clone();
    let rank = move |r: &Ref| if r.kind == RefKind::Local && cur.as_deref() == Some(r.name.as_str()) { 0u8 } else if repo::is_favorite(&root, r) { 1 } else { 2 };
    let recent: Vec<Ref> = if flag("vcs.branches.showRecent") { first.recent.iter().map(|n| Ref::local(n)).filter(|r| common(r)).collect() } else { vec![] };

    b.group("recent", &title("Recent"), recent, true, false, &rank);
    b.group("local", &title("Local"), first.local.iter().map(|x| Ref::local(&x.name)).filter(|r| common(r)).collect(), true, by_prefix, &rank);
    b.group("remote", &title("Remote"), first.remote.iter().map(|x| Ref::remote(&x.name)).filter(|r| common(r)).collect(), false, by_prefix, &rank);
    if flag("vcs.branches.showTags") {
        b.group("tags", &title("Tags"), first.tags.iter().map(|t| Ref::tag(t)).filter(|r| common(r)).collect(), false, false, &rank);
    }
    while matches!(b.rows.last(), Some(Row::Sep)) {
        b.rows.pop();
    }
    if b.rows.is_empty() {
        b.rows.push(Row::Note("Nothing to show".into()));
    }
    b.rows
}

impl Branches {
    fn rebuild(&mut self) {
        for side in [false, true] {
            let Some(p) = (if side { self.side.as_mut() } else { Some(&mut self.main) }) else { continue };
            let old = p.sel.and_then(|i| p.rows.get(i)).map(|r| format!("{r:?}"));
            p.rows = build(&p.roots, p.single, &self.all, &p.field.text, &self.closed, &self.opened);
            p.sel = old.and_then(|o| p.rows.iter().position(|r| format!("{r:?}") == o));
            if p.sel.is_none() && !p.field.text.trim().is_empty() {
                // Typing selects the first branch found, before the actions that match too.
                p.sel = p.rows.iter().position(|r| matches!(r, Row::Ref { .. })).or_else(|| p.rows.iter().position(Row::selectable));
            }
        }
    }
    fn pane(&mut self) -> &mut Pane {
        if self.in_side && self.side.is_some() { self.side.as_mut().unwrap() } else { &mut self.main }
    }
    fn list_h(p: &Pane) -> f32 {
        p.content().min(MAX_LIST)
    }

    fn toggle(&mut self, key: &str, open: Option<bool>) {
        let default = matches!(key, "recent" | "local") || key.starts_with("remote/") && key.matches('/').count() == 1;
        let is = if default { !self.closed.contains(key) } else { self.opened.contains(key) };
        let want = open.unwrap_or(!is);
        let set = if default { &mut self.closed } else { &mut self.opened };
        if want == default { set.remove(key) } else { set.insert(key.to_string()) };
        self.rebuild();
    }

    fn open_side(&mut self, root: PathBuf) {
        let name = self.all.iter().find(|r| r.0 == root).map(|r| r.1.clone()).unwrap_or_default();
        let mut p = Pane::new(vec![root], true, &format!("Search branches of {name}"));
        p.sel = Some(0);
        self.side = Some(p);
        self.in_side = true;
        self.rebuild();
    }

    fn run(&mut self, a: &mut App, roots: Vec<PathBuf>, cmd: Cmd) {
        self.done = true;
        cmds::run(a, roots, cmd);
    }

    /// Enter, click or → on a row.
    fn activate(&mut self, a: &mut App, i: usize) {
        let side = self.in_side;
        let p = self.pane();
        let Some(row) = p.rows.get(i).cloned() else { return };
        p.sel = Some(i);
        let roots = p.roots.clone();
        match row {
            Row::Act { cmd, .. } => self.run(a, roots, cmd),
            Row::Group { key, .. } | Row::Folder { key, .. } => self.toggle(&key, None),
            Row::Repo { root, .. } => {
                if self.side.as_ref().is_some_and(|s| s.roots[0] == root) {
                    self.side = None;
                } else {
                    self.open_side(root);
                }
            }
            Row::Ref { r, .. } => {
                let Some(info) = repo::cached(&roots[0]) else { return };
                let fav = repo::is_favorite(&roots[0], &r);
                self.cmds.clear();
                let list = &mut self.cmds;
                let items = cmds::ref_menu(&info, &r, fav, &mut |c| {
                    list.push((roots.clone(), c));
                    Action::Dialog(CMD + list.len() as u32 - 1)
                });
                let p = if side { self.side.as_ref().unwrap_or(&self.main) } else { &self.main };
                let y = p.list.y + p.row_y(i) - p.scroll - 6.0;
                a.open_menu(items, p.r.r() - 4.0, y);
                if let Some(m) = a.menu.as_mut() {
                    m.sel = Some(0);
                }
            }
            _ => {}
        }
    }

    fn paint_pane(p: &mut Pane, a: &mut App, r: R, base: u32, focused: bool, extra: bool, closed: &dyn Fn(&str) -> bool) {
        let t = a.theme;
        p.r = r;
        // Search row.
        let tools = if extra { 58.0 } else { 0.0 };
        a.gfx.icon(icons::SEARCH, t.dark, r.x + 12.0, r.y + 12.0, 16.0);
        p.field_r = R::new(r.x + 28.0, r.y + 6.0, r.w - 34.0 - tools, 28.0);
        plain_field(a, &mut p.field, p.field_r, focused, Hit::Dialog(base + FIELD));
        if extra {
            a.ui_icon_button(r.r() - 62.0, r.y + 8.0, ic::FETCH, Hit::Dialog(FETCH), super::ops::busy().is_none());
            a.ui_icon_button(r.r() - 35.0, r.y + 8.0, icons::SETTINGS16, Hit::Dialog(GEAR), true);
        }
        a.gfx.fill(R::new(r.x, r.y + HEAD_H - 1.0, r.w, 1.0), t.border_popup);
        let list = R::new(r.x, r.y + HEAD_H, r.w, r.h - HEAD_H - 2.0);
        p.list = list;
        p.scroll = p.scroll.clamp(0.0, (p.content() - list.h).max(0.0));
        a.gfx.clip(list);
        let info = repo::cached(&p.roots[0]);
        let infos: Vec<Rc<Repo>> = p.roots.iter().filter_map(|r| repo::cached(r)).collect();
        let mut y = list.y + 6.0 - p.scroll;
        for (i, row) in p.rows.iter().enumerate() {
            let h = row.h();
            let rr = R::new(r.x + 7.0, y, r.w - 14.0, h);
            y += h;
            if rr.b() < list.y || rr.y > list.b() {
                continue;
            }
            if let Row::Sep = row {
                a.gfx.fill(R::new(r.x + 20.0, rr.y + 4.0, r.w - 38.0, 1.0), t.border_popup);
                continue;
            }
            let hit = Hit::Dialog(base + ROW + i as u32);
            let hot = a.hover_is(hit);
            if p.sel == Some(i) {
                a.gfx.fill_round(rr, 4.0, if focused { t.tree_selected } else { t.tree_selected_inactive });
            } else if hot && row.selectable() {
                a.gfx.fill_round(rr, 4.0, t.tree_hover);
            }
            if row.selectable() {
                a.push_hit(R::new(rr.x, rr.y.max(list.y), rr.w, rr.b().min(list.b()) - rr.y.max(list.y)), hit);
            }
            let text = |a: &App, s: &str, x: f32, c: u32| a.gfx.text(s, R::new(x, rr.y, (rr.r() - x - 24.0).max(0.0), h), Font::Ui13, c, Align::Left);
            let right = |a: &App, s: &str, off: f32| a.gfx.text(s, R::new(rr.r() - 160.0 - off, rr.y, 160.0, h), Font::Ui12, t.fg_faint, Align::Right);
            match row {
                Row::Sep => {}
                Row::Act { label, key, icon, .. } => {
                    a.gfx.icon(*icon, t.dark, rr.x + 7.0, rr.y + 4.0, 16.0);
                    text(a, label, rr.x + 30.0, t.fg_strong);
                    if !key.is_empty() {
                        right(a, &crate::win::settings::shortcut_label(key), 8.0);
                    }
                }
                Row::Repo { root, name, head } => {
                    a.gfx.fill_round(R::new(rr.x + 9.0, rr.y + 6.0, 11.0, 11.0), 2.0, repo::color(root));
                    text(a, name, rr.x + 30.0, t.fg_strong);
                    a.gfx.text(head, R::new(rr.r() - 200.0, rr.y, 176.0, h), Font::Ui13, t.fg_muted, Align::Right);
                    a.gfx.icon(icons::CHEVRON_RIGHT, t.dark, rr.r() - 21.0, rr.y + 5.0, 14.0);
                }
                Row::Group { key, label } => {
                    a.gfx.icon(if closed(key) { icons::CHEVRON_RIGHT } else { icons::CHEVRON_DOWN }, t.dark, rr.x + 6.0, rr.y + 4.0, 16.0);
                    text(a, label, rr.x + 28.0, t.fg_muted);
                }
                Row::Folder { key, label, depth } => {
                    let x = rr.x + 6.0 + *depth as f32 * 16.0;
                    a.gfx.icon(if closed(key) { icons::CHEVRON_RIGHT } else { icons::CHEVRON_DOWN }, t.dark, x, rr.y + 4.0, 16.0);
                    a.gfx.icon(icons::FOLDER, t.dark, x + 18.0, rr.y + 4.0, 16.0);
                    text(a, label, x + 42.0, t.fg_strong);
                }
                Row::Ref { r: rf, label, depth } => {
                    let x = rr.x + 24.0 + *depth as f32 * 16.0;
                    let cur = rf.kind == RefKind::Local && info.as_ref().is_some_and(|i| i.branch.as_deref() == Some(rf.name.as_str()));
                    let fav = repo::is_favorite(&p.roots[0], rf);
                    let star = Hit::Dialog(base + STAR + i as u32);
                    let over = hot || a.hover_is(star);
                    let icon = if rf.kind == RefKind::Tag {
                        ic::TAG
                    } else if cur && !(over && !fav) {
                        ic::CURRENT
                    } else if fav {
                        ic::STAR
                    } else if over {
                        ic::STAR_OFF
                    } else {
                        icons::BRANCH
                    };
                    a.gfx.icon(icon, t.dark, x, rr.y + 4.0, 16.0);
                    if rf.kind != RefKind::Tag {
                        a.push_hit(R::new(x - 2.0, rr.y, 20.0, h), star);
                    }
                    let tx = x + 24.0;
                    let mut tw = a.gfx.measure(label, Font::Ui13);
                    let sum = |f: &dyn Fn(&repo::Branch) -> u32| infos.iter().filter_map(|i| i.local.iter().find(|b| b.name == rf.name)).map(f).sum::<u32>();
                    let b = info.as_ref().filter(|_| rf.kind == RefKind::Local).and_then(|i| i.local.iter().find(|b| b.name == rf.name));
                    let mut tail = if cur { 60.0 } else { 0.0 };
                    let (behind, ahead) = if b.is_some() { (sum(&|b| b.behind), sum(&|b| b.ahead)) } else { (0, 0) };
                    for n in [behind, ahead] {
                        if n > 0 {
                            tail += 18.0 + a.gfx.measure(&n.to_string(), Font::Ui13);
                        }
                    }
                    let avail = rr.r() - tx - 26.0 - tail;
                    tw = tw.min(avail);
                    a.gfx.text(label, R::new(tx, rr.y, tw + 1.0, h), Font::Ui13, t.fg_strong, Align::Left);
                    let mut xx = tx + tw + 8.0;
                    if cur {
                        let c = R::new(xx, rr.y + 4.0, 47.0, 16.0);
                        a.gfx.fill_round(c, 4.0, (t.accent & 0xffffff00) | 0x40);
                        a.gfx.text("current", c, Font::Ui12, t.link, Align::Center);
                        xx = c.r() + 8.0;
                    }
                    xx = arrows(a, xx, rr.y, h, behind, ahead);
                    if let Some(u) = b.and_then(|b| b.upstream.as_deref()).filter(|_| p.roots.len() == 1) {
                        let gone = b.is_some_and(|b| b.gone);
                        let u = if gone { format!("{u} (deleted)") } else { u.to_string() };
                        let room = rr.r() - 24.0 - xx - 8.0;
                        if room > 40.0 {
                            a.gfx.text(&u, R::new(xx + 8.0, rr.y, room, h), Font::Ui13, t.fg_muted, Align::Right);
                        }
                    }
                    a.gfx.icon(icons::CHEVRON_RIGHT, t.dark, rr.r() - 21.0, rr.y + 5.0, 14.0);
                }
                Row::Note(s) => text(a, s, rr.x + 28.0, t.fg_muted),
            }
        }
        a.gfx.unclip();
        a.ui_vscroll(list, p.content(), p.scroll, None);
    }
}

/// ↙behind ↗ahead; returns where the text after them may start.
pub fn arrows(a: &App, mut x: f32, y: f32, h: f32, behind: u32, ahead: u32) -> f32 {
    let t = a.theme;
    let green = if t.dark { 0x73bd79ff } else { 0x208a3cff };
    for (n, icon, c) in [(behind, ic::INCOMING, t.link), (ahead, ic::OUTGOING, green)] {
        if n > 0 {
            let s = n.to_string();
            let w = a.gfx.measure(&s, Font::Ui13);
            a.gfx.icon(icon, t.dark, x, y + (h - 12.0) / 2.0, 12.0);
            a.gfx.text(&s, R::new(x + 13.0, y, w + 2.0, h), Font::Ui13, c, Align::Left);
            x += 13.0 + w + 5.0;
        }
    }
    x
}

/// A text field without its own frame, for popups whose whole top row is the field.
pub fn plain_field(a: &mut App, f: &mut TextField, r: R, focused: bool, hit: Hit) {
    let t = a.theme;
    let old = (a.theme.input_bg, a.theme.accent, a.theme.tab_border_inactive);
    let bg = t.popup;
    a.theme.input_bg = bg;
    a.theme.accent = bg;
    a.theme.tab_border_inactive = bg;
    a.ui_field(f, r, focused, hit);
    (a.theme.input_bg, a.theme.accent, a.theme.tab_border_inactive) = old;
}

impl Dialog for Branches {
    fn title(&self) -> String {
        String::new()
    }
    fn chromeless(&self) -> bool {
        true
    }
    fn floating(&self) -> Option<R> {
        Some(self.at)
    }
    fn size(&self) -> (f32, f32) {
        (self.at.w, HEAD_H + Self::list_h(&self.main) + 2.0)
    }
    fn paint(&mut self, a: &mut App, r: R) {
        let (cl, op) = (self.closed.clone(), self.opened.clone());
        let shut = |q: bool, k: &str| {
            let default = matches!(k, "recent" | "local") || k.starts_with("remote/") && k.matches('/').count() == 1;
            !q && if default { cl.contains(k) } else { !op.contains(k) }
        };
        let q = !self.main.field.text.trim().is_empty();
        Self::paint_pane(&mut self.main, a, r, 0, !self.in_side, true, &|k| shut(q, k));
        if let Some(s) = self.side.as_mut() {
            let q = !s.field.text.trim().is_empty();
            let (w, h) = (380.0, HEAD_H + s.content().min(MAX_LIST) + 2.0);
            let anchor = self.main.rows.iter().position(|x| matches!(x, Row::Repo { root, .. } if *root == s.roots[0]));
            let y = anchor.map_or(r.y, |i| self.main.list.y + self.main.row_y(i) - self.main.scroll - 6.0);
            let x = if r.r() + w - 4.0 > a.width { (r.x - w + 4.0).max(0.0) } else { r.r() - 4.0 };
            let sr = R::new(x, y.min(a.height - h - 6.0).max(4.0), w, h);
            let t = a.theme;
            for i in 1..=4 {
                let s = i as f32 * 2.0;
                a.gfx.fill_round(R::new(sr.x - s / 2.0, sr.y - s / 4.0 + 2.0, sr.w + s, sr.h + s), 10.0 + s / 2.0, 0x00000010);
            }
            a.gfx.fill_round(sr, 10.0, t.popup);
            a.gfx.stroke_round(sr, 10.0, t.border_popup, 1.0);
            a.push_hit(sr, Hit::Dialog(SIDE + BG));
            Self::paint_pane(s, a, sr, SIDE, self.in_side, false, &|k| shut(q, k));
        }
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        let (side, id) = if id >= SIDE && id < CMD { (true, id - SIDE) } else { (false, id) };
        self.in_side = side;
        match id {
            FIELD => {
                let p = self.pane();
                let r = p.field_r;
                p.field.click(a, r, x, y, mods().shift, n);
            }
            FETCH => {
                // Stays open: the counts refresh when the fetch ends.
                let all: Vec<PathBuf> = self.all.iter().map(|r| r.0.clone()).collect();
                let again = all.clone();
                super::ops::change(
                    a,
                    "Fetch",
                    move || super::ops::each(&all, |p| super::ops::exec(p, &["fetch", "--all", "--prune"])),
                    move |a, r| {
                        super::ops::report(a, "Fetch", "Fetch completed", r);
                        repo::fetch(a, again.clone(), |a| {
                            a.with_dialog(|d, _| {
                                if let Some(b) = d.as_any().downcast_mut::<Branches>() {
                                    b.rebuild();
                                }
                            });
                        });
                    },
                );
            }
            GEAR => {
                let r = a.hit_rect(Hit::Dialog(GEAR));
                a.open_menu_below(
                    vec![
                        MenuItem::new("Group by Prefix", Action::Dialog(O_PREFIX)).checked(flag("vcs.branches.groupByPrefix")),
                        MenuItem::new("Show Recent Branches", Action::Dialog(O_RECENT)).checked(flag("vcs.branches.showRecent")),
                        MenuItem::new("Show Tags", Action::Dialog(O_TAGS)).checked(flag("vcs.branches.showTags")),
                    ],
                    r,
                );
            }
            ROW..STAR => self.activate(a, (id - ROW) as usize),
            STAR.. => {
                let p = self.pane();
                if let Some(Row::Ref { r, .. }) = p.rows.get((id - STAR) as usize) {
                    let on = !repo::is_favorite(&p.roots[0], r);
                    for root in &p.roots {
                        repo::set_favorite(root, r, on);
                    }
                }
                self.rebuild();
            }
            _ => {}
        }
    }
    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            O_PREFIX | O_RECENT | O_TAGS => {
                let k = ["vcs.branches.groupByPrefix", "vcs.branches.showRecent", "vcs.branches.showTags"][(id - O_PREFIX) as usize];
                crate::state::set(k, if flag(k) { "0" } else { "1" });
                self.rebuild();
            }
            CMD.. => {
                if let Some((roots, c)) = self.cmds.get((id - CMD) as usize).cloned() {
                    if matches!(c, Cmd::Favorite(_)) {
                        cmds::run(a, roots, c);
                        self.rebuild();
                    } else {
                        self.run(a, roots, c);
                    }
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        let hwnd = a.hwnd;
        match VIRTUAL_KEY(vk) {
            VK_UP => self.pane().step(false),
            VK_DOWN => self.pane().step(true),
            VK_NEXT | VK_PRIOR => {
                for _ in 0..12 {
                    self.pane().step(VIRTUAL_KEY(vk) == VK_NEXT);
                }
            }
            VK_RETURN => {
                let p = self.pane();
                if let Some(i) = p.sel.or_else(|| p.rows.iter().position(Row::selectable)) {
                    self.activate(a, i);
                }
            }
            VK_RIGHT if self.pane().field.caret == self.pane().field.text.len() => {
                let p = self.pane();
                match p.sel.and_then(|i| p.rows.get(i).map(|r| (i, r.clone()))) {
                    Some((_, Row::Group { key, .. } | Row::Folder { key, .. })) => self.toggle(&key, Some(true)),
                    Some((i, Row::Ref { .. } | Row::Repo { .. })) => self.activate(a, i),
                    _ => {}
                }
            }
            VK_LEFT if self.pane().field.text.is_empty() => {
                let in_side = self.in_side;
                let p = self.pane();
                match p.sel.and_then(|i| p.rows.get(i).cloned()) {
                    Some(Row::Group { key, .. } | Row::Folder { key, .. }) => self.toggle(&key, Some(false)),
                    _ if in_side => {
                        self.side = None;
                        self.in_side = false;
                    }
                    Some(Row::Ref { .. }) => {
                        // To the group or folder the branch is in.
                        let i = p.sel.unwrap_or(0);
                        p.sel = p.rows[..i].iter().rposition(|r| matches!(r, Row::Group { .. } | Row::Folder { .. })).or(p.sel);
                        p.reveal();
                    }
                    _ => {}
                }
            }
            VK_ESCAPE => {
                if self.in_side && self.side.is_some() {
                    self.side = None;
                    self.in_side = false;
                } else if !self.main.field.text.is_empty() {
                    self.main.field.take();
                    self.rebuild();
                } else {
                    return false;
                }
            }
            _ => {
                let p = self.pane();
                let before = p.field.text.clone();
                let used = p.field.key(vk, m, hwnd);
                if p.field.text != before {
                    p.sel = None;
                    self.rebuild();
                }
                return used;
            }
        }
        true
    }
    fn char(&mut self, _a: &mut App, c: char) -> bool {
        let p = self.pane();
        let used = p.field.char(c);
        p.sel = None;
        p.scroll = 0.0;
        self.rebuild();
        used
    }
    fn wheel(&mut self, _a: &mut App, x: f32, y: f32, l: f32) {
        let p = match self.side.as_mut() {
            Some(s) if s.r.contains(x, y) => s,
            _ => &mut self.main,
        };
        p.scroll = (p.scroll + l * ROW_H).max(0.0);
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == FIELD || id == SIDE + FIELD
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

// ------------------------------------------------------------------ Checkout Tag or Revision

type Chosen = Rc<dyn Fn(&mut App, Ref)>;

/// A search field over the branches and tags of a repository; any revision may be typed.
pub struct Chooser {
    id: &'static str,
    root: PathBuf,
    field: TextField,
    all: Vec<(Ref, &'static str)>,
    shown: Vec<usize>,
    sel: usize,
    scroll: f32,
    field_r: R,
    list: R,
    chosen: Chosen,
    done: bool,
}

pub fn revision_popup(a: &mut App, root: PathBuf) {
    let r2 = root.clone();
    choose(a, "revision", root, move |a, r| cmds::run(a, vec![r2.clone()], Cmd::Checkout(r)));
}

pub fn choose(a: &mut App, id: &'static str, root: PathBuf, chosen: impl Fn(&mut App, Ref) + 'static) {
    let mut c = Chooser {
        id,
        root: root.clone(),
        field: TextField::default().placeholder("Branch, tag or commit hash"),
        all: vec![],
        shown: vec![],
        sel: 0,
        scroll: 0.0,
        field_r: R::default(),
        list: R::default(),
        chosen: Rc::new(chosen),
        done: false,
    };
    c.fill();
    a.open_dialog(Box::new(c));
    repo::fetch(a, vec![root], move |a| {
        a.with_dialog(|d, _| {
            if let Some(c) = d.as_any().downcast_mut::<Chooser>().filter(|c| c.id == id) {
                c.fill();
            }
        });
    });
}

impl Chooser {
    fn fill(&mut self) {
        let Some(r) = repo::cached(&self.root) else { return };
        self.all = vec![(Ref::rev("HEAD"), "Last commit")];
        let cur = r.branch.as_deref();
        let mut local: Vec<&repo::Branch> = r.local.iter().collect();
        local.sort_by_key(|b| cur != Some(b.name.as_str()));
        self.all.extend(local.iter().map(|b| (Ref::local(&b.name), if cur == Some(b.name.as_str()) { "current branch" } else { "local" })));
        self.all.extend(r.remote.iter().map(|b| (Ref::remote(&b.name), "remote")));
        self.all.extend(r.tags.iter().map(|t| (Ref::tag(t), "tag")));
        self.filter();
    }
    fn filter(&mut self) {
        let q = self.field.text.trim().to_lowercase();
        self.shown = (0..self.all.len()).filter(|i| q.is_empty() || self.all[*i].0.name.to_lowercase().contains(&q)).collect();
        self.sel = 0;
        self.scroll = 0.0;
    }
    fn accept(&mut self, a: &mut App) {
        let typed = self.field.text.trim().to_string();
        let r = match self.shown.get(self.sel) {
            Some(i) => self.all[*i].0.clone(),
            None if !typed.is_empty() && !typed.starts_with('-') => Ref::rev(&typed),
            None => return,
        };
        self.done = true;
        let f = self.chosen.clone();
        f(a, r);
    }
}

impl Dialog for Chooser {
    fn title(&self) -> String {
        String::new()
    }
    fn chromeless(&self) -> bool {
        true
    }
    fn floating(&self) -> Option<R> {
        Some(R::new(0.0, 160.0, 0.0, 1.0))
    }
    fn size(&self) -> (f32, f32) {
        (460.0, HEAD_H + 288.0)
    }
    fn paint(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        a.gfx.icon(icons::SEARCH, t.dark, r.x + 14.0, r.y + 12.0, 16.0);
        self.field_r = R::new(r.x + 32.0, r.y + 6.0, r.w - 44.0, 28.0);
        let fr = self.field_r;
        plain_field(a, &mut self.field, fr, true, Hit::Dialog(FIELD));
        a.gfx.fill(R::new(r.x, r.y + HEAD_H - 1.0, r.w, 1.0), t.border_popup);
        let list = R::new(r.x + 6.0, r.y + HEAD_H + 5.0, r.w - 12.0, r.h - HEAD_H - 10.0);
        self.list = list;
        self.scroll = self.scroll.clamp(0.0, (self.shown.len() as f32 * ROW_H - list.h).max(0.0));
        a.gfx.clip(list);
        if self.shown.is_empty() {
            let s = if self.field.text.trim().is_empty() { "Loading…".to_string() } else { format!("Press Enter to use '{}'", self.field.text.trim()) };
            a.gfx.text(&s, R::new(list.x + 10.0, list.y, list.w, ROW_H), Font::Ui13, t.fg_muted, Align::Left);
        }
        for (n, i) in self.shown.iter().enumerate() {
            let row = R::new(list.x, list.y + n as f32 * ROW_H - self.scroll, list.w, ROW_H);
            if row.b() < list.y || row.y > list.b() {
                continue;
            }
            let h = Hit::Dialog(ROW + n as u32);
            if n == self.sel {
                a.gfx.fill_round(row, 4.0, t.tree_selected);
            } else if a.hover_is(h) {
                a.gfx.fill_round(row, 4.0, t.tree_hover);
            }
            let (rf, kind) = &self.all[*i];
            a.gfx.icon(if rf.kind == RefKind::Tag { ic::TAG } else { icons::BRANCH }, t.dark, row.x + 8.0, row.y + 4.0, 16.0);
            let w = a.gfx.measure(&rf.name, Font::Code12).min(row.w - 130.0);
            a.gfx.text(&rf.name, R::new(row.x + 28.0, row.y, w + 2.0, ROW_H), Font::Code12, t.fg_strong, Align::Left);
            a.gfx.text(kind, R::new(row.x + 36.0 + w, row.y, 100.0, ROW_H), Font::Ui12, t.fg_faint, Align::Left);
            a.push_hit(row, h);
        }
        a.gfx.unclip();
        a.ui_vscroll(list, self.shown.len() as f32 * ROW_H, self.scroll, None);
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        match id {
            FIELD => {
                let r = self.field_r;
                self.field.click(a, r, x, y, mods().shift, n)
            }
            ROW.. => {
                self.sel = (id - ROW) as usize;
                self.accept(a);
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_UP => self.sel = self.sel.saturating_sub(1),
            VK_DOWN => self.sel = (self.sel + 1).min(self.shown.len().saturating_sub(1)),
            VK_RETURN => {
                self.accept(a);
                return true;
            }
            _ => {
                let before = self.field.text.clone();
                let used = self.field.key(vk, m, a.hwnd);
                if self.field.text != before {
                    self.filter();
                }
                return used;
            }
        }
        let y = self.sel as f32 * ROW_H;
        self.scroll = self.scroll.min(y).max(y + ROW_H - self.list.h);
        true
    }
    fn char(&mut self, _a: &mut App, c: char) -> bool {
        let used = self.field.char(c);
        self.filter();
        used
    }
    fn wheel(&mut self, _a: &mut App, _x: f32, _y: f32, l: f32) {
        self.scroll += l * ROW_H;
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == FIELD
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
impl Branches {
    pub fn labels(&self, side: bool) -> Vec<String> {
        let p = if side { self.side.as_ref().unwrap() } else { &self.main };
        p.rows
            .iter()
            .map(|r| match r {
                Row::Sep => "-".into(),
                Row::Act { label, .. } | Row::Group { label, .. } | Row::Folder { label, .. } | Row::Ref { label, .. } => label.clone(),
                Row::Repo { name, .. } => name.clone(),
                Row::Note(s) => s.clone(),
            })
            .collect()
    }
}
