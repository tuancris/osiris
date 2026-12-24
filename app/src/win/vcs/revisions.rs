//! Choosing a revision of a file, after OpenIDEA's `FileRevisionChooser.tsx`, and comparing or
//! annotating the file as of a revision (`annotateRevision.ts`).

use super::blame;
use super::git::{self, Res};
use super::ops;
use crate::win::{
    app::{App, Hit},
    diff::{self, DiffRequest, DiffSet, DiffSide, Rev},
    gfx::{Align, Font, R},
    input::{Mods, mods},
    panel::Dialog,
    ui::TextField,
};
use std::{
    any::Any,
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const SEARCH: u32 = 1;
const ROW: u32 = 100;
const ROW_H: f32 = 24.0;

type Commits = Vec<ide_vcs::Commit>;

struct Chooser {
    path: PathBuf,
    annotate: bool,
    /// Filled in by the worker.
    slot: Rc<RefCell<Option<Res<Commits>>>>,
    commits: Option<Res<Commits>>,
    /// Commits the search leaves.
    shown: Vec<usize>,
    search: TextField,
    search_r: R,
    list: R,
    sel: usize,
    scroll: f32,
    done: bool,
}

/// Compare with Revision… or, with `annotate`, Annotate at Revision….
pub fn choose(a: &mut App, path: &Path, annotate: bool) {
    let slot: Rc<RefCell<Option<Res<Commits>>>> = Rc::default();
    let (file, to) = (path.to_path_buf(), slot.clone());
    let work = move || {
        let e = |e: ide_core::IdeError| e.to_string();
        let repo = ide_vcs::Repo::discover(file.parent().unwrap_or(&file)).map_err(e)?.ok_or("The file is not in a Git repository")?;
        repo.log(&ide_vcs::LogQuery { path: Some(ide_core::IpcPath(file)), follow: true, ..Default::default() }).map_err(e)
    };
    ops::run(a, work, move |_, r| *to.borrow_mut() = Some(r));
    let search = TextField { bare: true, search_icon: true, ..TextField::new("").placeholder("Search file revisions") };
    let d = Chooser { path: path.into(), annotate, slot, commits: None, shown: vec![], search, search_r: R::default(), list: R::default(), sel: 0, scroll: 0.0, done: false };
    diff::view::open_on_top(a, Box::new(d));
}

fn short(id: &str) -> String {
    id.chars().take(8).collect()
}

impl Chooser {
    fn commit(&self, i: usize) -> Option<&ide_vcs::Commit> {
        self.commits.as_ref()?.as_ref().ok()?.get(*self.shown.get(i)?)
    }

    fn filter(&mut self) {
        let q = self.search.text.trim().to_lowercase();
        let Some(Ok(c)) = &self.commits else { return };
        self.shown = (0..c.len()).filter(|&i| q.is_empty() || format!("{} {} {} {}", c[i].id, blame::time(c[i].time_ms), c[i].author, c[i].summary).to_lowercase().contains(&q)).collect();
        self.sel = 0;
        self.scroll = 0.0;
    }

    fn accept(&mut self, a: &mut App) {
        let Some(c) = self.commit(self.sel) else { return };
        let (id, name) = (c.id.clone(), c.history_path.clone());
        let old = match (name, blame::locate(a, &self.path)) {
            (Some(n), Some((root, _))) => root.join(n),
            _ => self.path.clone(),
        };
        self.done = true;
        with_worktree(a, &self.path, Rev { id: Some(id), path: old }, self.annotate, None);
    }

    fn select(&mut self, to: usize) {
        self.sel = to.min(self.shown.len().saturating_sub(1));
        let y = self.sel as f32 * ROW_H;
        self.scroll = self.scroll.min(y).max(y + ROW_H - self.list.h);
    }
}

impl Dialog for Chooser {
    fn title(&self) -> String {
        if self.annotate { "Annotate at Revision…" } else { "Compare with Revision…" }.into()
    }
    fn size(&self) -> (f32, f32) {
        (600.0, 452.0)
    }
    fn min_size(&self) -> (f32, f32) {
        (320.0, 280.0)
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let loaded = self.slot.borrow_mut().take();
        if let Some(r) = loaded {
            self.commits = Some(r);
            self.filter();
        }
        let t = a.theme;
        // The dialog leaves 12px above its content.
        let b = R::new(b.x + 1.0, b.y - 10.0, b.w - 2.0, b.h + 4.0);
        self.search_r = R::new(b.x + 8.0, b.y + 4.0, b.w - 16.0, 28.0);
        let r = self.search_r;
        a.ui_field(&mut self.search, r, true, Hit::Dialog(SEARCH));
        a.gfx.fill(R::new(b.x, r.b() + 4.0, b.w, 1.0), t.border_popup);
        let below = (b.h * 0.4).min(144.0);
        let top = r.b() + 9.0;
        self.list = R::new(b.x, top, b.w, (b.b() - below - 4.0 - top).max(ROW_H));
        let list = self.list;
        match &self.commits {
            None => a.ui_empty(list, "Loading…", &[]),
            Some(Err(e)) => a.gfx.text(e, R::new(list.x + 12.0, list.y, list.w - 24.0, 24.0), Font::Ui13, t.danger, Align::Left),
            Some(Ok(_)) if self.shown.is_empty() => a.ui_empty(list, "No commits", &[]),
            Some(Ok(commits)) => {
                let content = self.shown.len() as f32 * ROW_H;
                self.scroll = self.scroll.clamp(0.0, (content - list.h).max(0.0));
                a.gfx.clip(list);
                let date = (list.w * 0.45).min(170.0);
                for (i, &n) in self.shown.iter().enumerate().skip((self.scroll / ROW_H) as usize).take((list.h / ROW_H) as usize + 2) {
                    let c = &commits[n];
                    let r = R::new(list.x + 6.0, list.y + i as f32 * ROW_H - self.scroll, list.w - 12.0, ROW_H);
                    let h = Hit::Dialog(ROW + i as u32);
                    if i == self.sel {
                        a.gfx.fill_round(r, 4.0, t.tree_selected);
                    } else if a.hover_is(h) {
                        a.gfx.fill_round(r, 4.0, t.tree_hover);
                    }
                    let y = r.y.max(list.y);
                    a.push_hit(R::new(r.x, y, r.w, r.b().min(list.b()) - y), h);
                    a.gfx.text(&short(&c.id), R::new(r.x + 8.0, r.y, 72.0, ROW_H), Font::Code12, t.accent, Align::Left);
                    a.gfx.text(&blame::time(c.time_ms), R::new(r.x + 90.0, r.y, date, ROW_H), Font::Ui13, t.fg_muted, Align::Left);
                    a.gfx.text(&c.author, R::new(r.x + 102.0 + date, r.y, (r.w - 110.0 - date).max(0.0), ROW_H), Font::Ui13, t.fg_secondary, Align::Left);
                }
                a.gfx.unclip();
                a.ui_vscroll(list, content, self.scroll, None);
            }
        }
        let y = b.b() - below;
        a.gfx.fill(R::new(b.x, y, b.w, 1.0), t.border_popup);
        a.gfx.text("Commit message", R::new(b.x + 12.0, y + 6.0, b.w - 24.0, 20.0), Font::Ui13, t.fg_secondary, Align::Left);
        if let Some(c) = self.commit(self.sel) {
            let message = if c.message.trim().is_empty() { &c.summary } else { &c.message };
            let area = R::new(b.x, y + 30.0, b.w, below - 32.0);
            a.gfx.clip(area);
            for (i, l) in message.trim().lines().take((area.h / 19.0) as usize + 1).enumerate() {
                a.gfx.text(l, R::new(b.x + 12.0, area.y + i as f32 * 19.0, b.w - 24.0, 19.0), Font::Ui13, t.fg_strong, Align::Left);
            }
            a.gfx.unclip();
        }
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        match id {
            SEARCH => {
                let r = self.search_r;
                self.search.click(a, r, x, y, mods().shift, n)
            }
            ROW.. => {
                self.sel = (id - ROW) as usize;
                if n == 2 {
                    self.accept(a);
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        let (n, page) = (self.shown.len(), (self.list.h / ROW_H) as usize);
        match VIRTUAL_KEY(vk) {
            VK_RETURN => self.accept(a),
            VK_UP if n > 0 => self.select((self.sel + n - 1) % n),
            VK_DOWN if n > 0 => self.select((self.sel + 1) % n),
            VK_PRIOR => self.select(self.sel.saturating_sub(page)),
            VK_NEXT => self.select(self.sel + page),
            _ => {
                let before = self.search.text.clone();
                let used = self.search.key(vk, m, a.hwnd);
                if self.search.text != before {
                    self.filter();
                }
                return used;
            }
        }
        true
    }
    fn char(&mut self, _: &mut App, c: char) -> bool {
        let used = self.search.char(c);
        self.filter();
        used
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) {
        self.scroll += lines * ROW_H;
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == SEARCH
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

// ------------------------------------------------------------------ the comparisons

/// A text of a file at `rev` (`None`: it has no such file) and the part of the path in it.
fn text_at(root: &Path, specs: &[(&str, &Path)]) -> Res<Vec<Option<String>>> {
    let names: Vec<String> = specs.iter().map(|(rev, p)| format!("{rev}:{}", p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/"))).collect();
    git::blobs(root, &names)?
        .into_iter()
        .map(|b| match b {
            Some(b) => super::cmds::text_of(Some(b)).map(Some).ok_or_else(|| "The file is binary".to_string()),
            None => Ok(None),
        })
        .collect()
}

/// The file as of `old` against the working file, annotated on the left when asked, at a line of
/// that revision (else at the first difference).
pub fn with_worktree(a: &mut App, path: &Path, old: Rev, annotate: bool, line: Option<usize>) {
    let title = if annotate { "Cannot annotate" } else { "Cannot compare" };
    let Some((root, _)) = blame::locate(a, path) else { return a.notice(title, "The file is not in a Git repository", 2, vec![]) };
    let Some(now) = diff::current_text(a, path) else { return a.notice(title, "The file is binary or was deleted", 2, vec![]) };
    let (path, rev) = (path.to_path_buf(), old.id.clone().unwrap_or_default());
    let work = move || {
        let left = text_at(&root, &[(&rev, &old.path)])?.remove(0).ok_or_else(|| format!("{} does not have this file.", short(&rev)))?;
        let revs = [Some(old), Rev::worktree(&path)];
        Ok(DiffRequest { path, left: DiffSide { title: short(&rev), text: left }, right: DiffSide { title: "Your version".into(), text: now }, right_editable: true, revs })
    };
    ops::run(a, work, move |a, r: Res<DiffRequest>| match r {
        Ok(f) => diff::open_over(a, DiffSet { title: "Diff".into(), files: vec![f], selected: 0 }, line.map(|l| (0, l)), annotate),
        Err(e) => a.notice(title, e, 2, vec![]),
    });
}

/// Annotate Previous Revision: the file before `commit` against it, annotated on the left.
/// `path` is the file's name at the commit, `line` the line there.
pub fn previous(a: &mut App, path: &Path, commit: &str, line: usize) {
    let Some((root, rel)) = blame::locate(a, path) else { return };
    let (path, id) = (path.to_path_buf(), commit.to_string());
    let work = move || -> Res<Option<DiffRequest>> {
        let parent = git::git(&root, &["rev-list", "--parents", "-n", "1", &id])?.split_whitespace().nth(1).map(str::to_owned);
        let Some(parent) = parent else { return Ok(None) };
        // The commit may have renamed the file.
        let moved = git::git(&root, &["diff-tree", "-r", "-M", "-z", "--name-status", "--diff-filter=R", &parent, &id])?;
        let moved: Vec<&str> = moved.split_terminator('\0').collect();
        let before = moved.chunks_exact(3).find(|c| c[2] == rel).map_or_else(|| path.clone(), |c| root.join(c[1]));
        let mut t = text_at(&root, &[(&parent, &before), (&id, &path)])?.into_iter();
        let (Some(left), right) = (t.next().flatten(), t.next().flatten().unwrap_or_default()) else { return Ok(None) };
        let revs = [Rev::at(&parent, &before), Rev::at(&id, &path)];
        Ok(Some(DiffRequest { path, left: DiffSide { title: short(&parent), text: left }, right: DiffSide { title: short(&id), text: right }, right_editable: false, revs }))
    };
    let name = short(commit);
    ops::run(a, work, move |a, r| match r {
        Ok(Some(f)) => diff::open_over(a, DiffSet { title: "Diff".into(), files: vec![f], selected: 0 }, Some((1, line)), true),
        Ok(None) => a.notice("No Previous Revision", format!("{name} is the first commit of the file."), 0, vec![]),
        Err(e) => a.notice("Cannot annotate", e, 2, vec![]),
    });
}

/// Show Current Revision: the commit that last changed the caret's line, in the Git log.
pub fn current(a: &mut App, path: &Path) {
    if a.doc().is_none_or(|d| d.doc.path.as_deref() != Some(path)) {
        a.open_file(path);
    }
    let Some(d) = a.doc().filter(|d| d.doc.path.as_deref() == Some(path)) else { return };
    let line = d.doc.line_col(d.doc.caret).0;
    blame::load_rev(a, Rev { id: None, path: path.into() }, d.doc.rope.clone(), d.doc.version, move |a, r| match r {
        Err(e) => a.notice("Cannot show current revision", e, 2, vec![]),
        Ok(b) => match b.commit(line) {
            Some(c) => blame::show_commit(a, &c),
            None => a.notice("The current line has no committed revision", "", 0, vec![]),
        },
    });
}

/// Add to .gitignore, or to `.git/info/exclude`: opens the file with the new rule.
pub fn ignore(a: &mut App, paths: Vec<PathBuf>, local: bool) {
    use ide_vcs::IgnoreDestination as To;
    let work = move || ide_vcs::add_to_ignore(&paths, if local { To::LocalExclude } else { To::Gitignore }).map_err(|e| e.to_string());
    ops::run(a, work, move |a, r| match r {
        Err(e) => a.notice(if local { "Add to .git/info/exclude failed" } else { "Add to .gitignore failed" }, e, 2, vec![]),
        Ok(files) => {
            ops::refresh(a);
            a.refresh_tree_keep();
            match files.first() {
                Some(f) => {
                    a.reload_tree_files();
                    a.open_file(f)
                }
                None => a.notice("Already ignored", "", 0, vec![]),
            }
        }
    });
}
