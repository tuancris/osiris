//! Project view file operations with undo: Move (F6), Copy (F5), rename, paste, drops from Explorer,
//! Delete to the Recycle Bin with usage search, and Git's "Add File" question.

use super::actions::gaps::{set_global, spawn};
use super::app::{App, Focus, Hit};
use super::dialogs::{ConfirmDialog, MessageIcon, ok_cancel};
use super::file_refs::{self, Moves};
use super::gfx::{Align, Font, R};
use super::input::{Command, Mods};
use super::menu::{Action, MenuItem};
use super::panel::Dialog;
use super::trash::{self, Trashed};
use super::ui::TextField;
use super::{local_history, sys, vcs};
use crate::icons;
use crate::model::lsp::FileEdits;
use std::any::Any;
use std::cell::Cell;
use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// What Ctrl+Z in the Project view takes back, latest last.
pub enum Undo {
    /// The moves done, and the files whose references changed: (path now, before, after).
    /// The last ones are files that were replaced.
    Moved(Moves, Vec<(PathBuf, Vec<u8>, Vec<u8>)>, Vec<Trashed>),
    /// New copies, and the files they replaced.
    Copied(Vec<PathBuf>, Vec<Trashed>),
    Deleted(Vec<Trashed>),
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

/// The message under a name field, or `None` for a good name. `taken` answers for the first segment.
pub fn name_error(name: &str, nested: bool, taken: impl Fn(&str) -> bool) -> Option<String> {
    let name = name.trim().replace('\\', "/");
    if name.is_empty() { return Some("Name cannot be empty".into()) }
    if name.starts_with('/') { return Some("Name cannot start with '/'".into()) }
    let segs: Vec<&str> = name.split('/').collect();
    if segs.len() > 1 && !nested { return Some("Name cannot contain '/'".into()) }
    for s in &segs {
        let stem = s.split('.').next().unwrap_or("").trim_end().to_lowercase();
        let device = matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && matches!(stem.as_bytes()[3], b'1'..=b'9'));
        if s.is_empty() { return Some("Name contains an empty path segment".into()) }
        if matches!(*s, "." | "..") { return Some(format!("'{s}' is not a valid name")) }
        if device || s.contains(['<', '>', ':', '"', '|', '?', '*']) || s.chars().any(char::is_control) { return Some(format!("'{s}' is not a valid file name")) }
        if s.ends_with(['.', ' ']) { return Some("Windows file and folder names cannot end with a period or space".into()) }
        if s.encode_utf16().count() > 255 { return Some("Name is too long".into()) }
    }
    taken(&name).then(|| format!("'{name}' already exists"))
}

/// `a.py` → `a_copy.py`, `a_copy2.py`… the first name that is free in `dir`.
fn copy_name(dir: &Path, src: &Path, taken: impl Fn(&Path) -> bool) -> String {
    let is_dir = src.is_dir();
    let stem = if is_dir { src.file_name() } else { src.file_stem() }.unwrap_or_default().to_string_lossy().into_owned();
    let ext = if is_dir { String::new() } else { src.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default() };
    (1..).map(|i| format!("{stem}_copy{}{ext}", if i == 1 { String::new() } else { i.to_string() })).find(|n| !taken(&dir.join(n))).unwrap()
}

fn there(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

/// Whether `p` is `dir` or in it, whatever the case of the names.
fn inside(p: &Path, dir: &Path) -> bool {
    // The end of `p` may not exist yet.
    let real = |p: &Path| p.ancestors().find_map(|d| Some(d.canonicalize().ok()?.join(p.strip_prefix(d).ok()?))).unwrap_or(p.into());
    let low = |p: &Path| PathBuf::from(real(p).to_string_lossy().to_lowercase());
    low(p).starts_with(low(dir))
}

fn copy_tree(src: &Path, dst: &Path) -> io::Result<()> {
    if src.symlink_metadata()?.is_dir() {
        std::fs::create_dir(dst)?;
        for e in std::fs::read_dir(src)? {
            let e = e?;
            copy_tree(&e.path(), &dst.join(e.file_name()))?;
        }
        return Ok(());
    }
    let mut from = std::fs::File::open(src)?;
    let mut to = std::fs::File::create_new(dst)?;
    io::copy(&mut from, &mut to).map(drop)
}

/// Renames, also when only the case of the name changes; copies when the drives differ.
fn move_path(a: &Path, b: &Path) -> io::Result<()> {
    if let Some(d) = b.parent() { std::fs::create_dir_all(d)? }
    match std::fs::rename(a, b) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            copy_tree(a, b)?;
            trash::erase(a)
        }
        r => r,
    }
}

fn since() -> SystemTime {
    SystemTime::now()
}

fn same(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// A line of text that ends in "…" when `r` is too narrow.
pub fn elided(app: &App, s: &str, r: R, f: Font, c: u32) {
    if app.gfx.measure(s, f) <= r.w { return app.gfx.text(s, r, f, c, Align::Left) }
    let chars: Vec<char> = s.chars().collect();
    let cut = |n: usize| chars[..n].iter().collect::<String>() + "…";
    let (mut lo, mut hi) = (0, chars.len());
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        if app.gfx.measure(&cut(mid), f) <= r.w { lo = mid } else { hi = mid }
    }
    app.gfx.text(&cut(lo), r, f, c, Align::Left);
}

fn paths_text(v: &[PathBuf]) -> String {
    v.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\n")
}

fn opt(key: &str, default: bool) -> bool {
    crate::state::get(key).map_or(default, |v| v == "1")
}
fn keep(key: &str, v: bool) {
    crate::state::set(key, if v { "1" } else { "0" });
}

// ------------------------------------------------------------------ transfer

#[derive(Clone, Copy, PartialEq, Debug)]
enum Choice {
    Overwrite,
    Skip,
    Copy,
}

/// Files on their way into a folder; name conflicts are asked one at a time.
struct Transfer {
    left: VecDeque<PathBuf>,
    target: PathBuf,
    /// The new name of a single item.
    name: Option<String>,
    cut: bool,
    open: bool,
    refs: bool,
    text: bool,
    all: Option<Choice>,
    /// (from, to, replace what is there)
    plan: Vec<(PathBuf, PathBuf, bool)>,
    errors: Vec<String>,
}

impl Transfer {
    fn new(paths: Vec<PathBuf>, target: PathBuf, cut: bool) -> Self {
        Self { left: paths.into(), target, name: None, cut, open: false, refs: true, text: true, all: None, plan: vec![], errors: vec![] }
    }

    fn taken(&self, to: &Path) -> bool {
        to.symlink_metadata().is_ok() || self.plan.iter().any(|p| same(&p.1, to))
    }

    fn step(mut self, app: &mut App) {
        while let Some(src) = self.left.front().cloned() {
            let name = self.name.clone().unwrap_or_else(|| name_of(&src));
            let to = self.target.join(&name);
            if src.is_dir() && inside(&self.target, &src) && !same(&self.target, src.parent().unwrap_or(&src)) {
                self.errors.push(format!("{name}: cannot {} a folder into itself", if self.cut { "move" } else { "copy" }));
            } else if same(&to, &src) {
                // Back into its own folder: a copy gets a new name, a move has nothing to do.
                if !self.cut { let to = self.target.join(copy_name(&self.target, &src, |p| self.taken(p))); self.plan.push((src, to, false)) }
            } else if self.taken(&to) {
                // Folders are never replaced, nor is another file of this same operation.
                let folder = to.is_dir() || src.is_dir() || !there(&to);
                match self.all {
                    None => return self.ask(app, name, folder, to.is_dir()),
                    Some(Choice::Skip) => {}
                    Some(Choice::Overwrite) if !folder => self.plan.push((src, to, true)),
                    _ => { let to = self.target.join(copy_name(&self.target, &src, |p| self.taken(p))); self.plan.push((src, to, false)) }
                }
            } else {
                self.plan.push((src, to, false));
            }
            self.left.pop_front();
        }
        if !self.errors.is_empty() {
            let title = if self.cut { "Some items could not be moved" } else { "Some items could not be copied" };
            app.notice(title, self.errors.join("\n"), 2, vec![]);
        }
        if self.plan.is_empty() { return }
        if self.cut { return self.run_move(app) }
        self.run_copy(app)
    }

    fn ask(self, app: &mut App, name: String, folder: bool, dir: bool) {
        let more = self.left.len() > 1;
        let folder_name = name_of(&self.target);
        let mut text = format!("{name} already exists in {folder_name}.");
        if !folder {
            text += if trash::available(&self.target) { "\nOverwriting moves the existing file to the Recycle Bin." } else { "\nThere is no Recycle Bin on this drive: overwriting cannot be undone." }
        }
        let me = Rc::new(Cell::new(Some(self)));
        let all = Rc::new(Cell::new(false));
        let pick = |c: Choice| {
            let (me, all) = (me.clone(), all.clone());
            move |a: &mut App| {
                let Some(mut t) = me.take() else { return };
                let before = t.all.replace(c);
                let rest = t.left.split_off(1);
                // Decide this one, then forget the choice unless it is for all.
                let src = t.left.pop_front().unwrap();
                match c {
                    Choice::Skip => {}
                    Choice::Overwrite => { let to = t.target.join(t.name.clone().unwrap_or_else(|| name_of(&src))); t.plan.push((src, to, true)) }
                    Choice::Copy => { let to = t.target.join(copy_name(&t.target, &src, |p| t.taken(p))); t.plan.push((src, to, false)) }
                }
                t.left = rest;
                if !all.get() { t.all = before }
                t.step(a);
            }
        };
        let mut d = ConfirmDialog::new(if dir { "Folder Already Exists" } else { "File Already Exists" }, &text, "Create Copy", pick(Choice::Copy))
            .icon(MessageIcon::Warning)
            .extra("Skip", pick(Choice::Skip));
        if !folder { d = d.extra("Overwrite", pick(Choice::Overwrite)) }
        if more { d = d.checkbox("Do this for the other conflicts", move |on| all.set(on)) }
        app.open_dialog(Box::new(d));
    }

    fn run_copy(self, app: &mut App) {
        let (plan, open) = (self.plan, self.open);
        app.flash("Copying…");
        spawn(app, move || {
            let (mut errors, mut made, mut binned) = (vec![], vec![], vec![]);
            for (a, b, replace) in plan {
                let old = if replace { trash::remove(&b) } else { Ok(None) };
                let r = old.and_then(|old| copy_tree(&a, &b).inspect_err(|_| {
                    // The replaced file comes back when its copy fails.
                    if let Some(t) = &old { let _ = trash::erase(&b); let _ = trash::restore(t); }
                }).map(|_| old));
                match r {
                    Ok(old) => { binned.extend(old); made.push(b) }
                    Err(e) => errors.push(format!("{}: {e}", name_of(&a))),
                }
            }
            Box::new(move |a: &mut App| {
                if !errors.is_empty() { a.notice("Some items could not be copied", errors.join("\n"), 2, vec![]) }
                a.refresh_tree_keep();
                a.reload_tree_files();
                let Some(first) = made.first() else { return };
                a.reveal_in_tree(first);
                a.flash(if made.len() == 1 { format!("Copied {}", name_of(first)) } else { format!("Copied {} items", made.len()) });
                if open && first.is_file() { a.open_file(first) }
                a.proj.undo.push(Undo::Copied(made.clone(), binned));
                a.ask_git_add(made);
            })
        });
    }

    fn run_move(self, app: &mut App) {
        let mut over: Vec<PathBuf> = vec![];
        let moves: Moves = self.plan.into_iter().map(|(a, b, r)| { if r { over.push(b.clone()) } (a, b) }).collect();
        app.refactor_move(moves, over, self.refs, self.text, self.open);
    }
}

// ------------------------------------------------------------------ Move and Copy dialogs

const FIELD_NAME: u32 = 3;
const FIELD_DIR: u32 = 4;
const BROWSE: u32 = 5;
const C_REFS: u32 = 6;
const C_TEXT: u32 = 7;
const C_OPEN: u32 = 8;

/// IDEA's Move and Copy dialogs, and Rename for folders and files outside the tree.
pub struct FileDialog {
    paths: Vec<PathBuf>,
    cut: bool,
    rename: bool,
    root: PathBuf,
    name: Option<TextField>,
    dir: TextField,
    in_name: bool,
    refs: bool,
    text: bool,
    open: bool,
    after: Option<Box<dyn FnOnce(&mut App)>>,
    rects: [R; 2],
    done: bool,
}

impl FileDialog {
    pub fn new(app: &App, paths: Vec<PathBuf>, target: &Path, cut: bool) -> Self {
        let root = app.project.clone().unwrap_or_default();
        let one = (paths.len() == 1).then(|| paths[0].clone());
        let name = one.filter(|_| !cut).map(|p| {
            let n = if target.join(name_of(&p)).symlink_metadata().is_ok() { copy_name(target, &p, there) } else { name_of(&p) };
            let mut f = TextField::new(n.clone());
            f.anchor = 0;
            f.caret = if p.is_dir() { n.len() } else { n.rfind('.').filter(|i| *i > 0).unwrap_or(n.len()) };
            f
        });
        let mut dir = TextField::new(target.display().to_string());
        if cut {
            // The last folder of the path is selected, ready to type another.
            dir.anchor = dir.text.rfind(['\\', '/']).map_or(0, |i| i + 1);
            dir.caret = dir.text.len();
        }
        let in_name = name.is_some();
        Self { paths, cut, rename: false, root, name, dir, in_name, refs: opt("move.references", true), text: opt("move.occurrences", true), open: opt(if cut { "move.open" } else { "copy.open" }, false), after: None, rects: Default::default(), done: false }
    }
    pub fn rename(app: &App, p: &Path) -> Self {
        let mut d = Self::new(app, vec![p.into()], p.parent().unwrap_or(p), false);
        let n = name_of(p);
        let mut f = TextField::new(n.clone());
        f.anchor = 0;
        f.caret = if p.is_dir() { n.len() } else { n.rfind('.').filter(|i| *i > 0).unwrap_or(n.len()) };
        d.name = Some(f);
        d.rename = true;
        d.refs = opt("rename.references", true);
        d.text = opt("rename.occurrences", true);
        d
    }
    pub fn after(mut self, f: impl FnOnce(&mut App) + 'static) -> Self {
        self.after = Some(Box::new(f));
        self
    }
    fn target(&self) -> PathBuf {
        let t = self.dir.text.trim().trim_end_matches(['\\', '/']).replace('/', std::path::MAIN_SEPARATOR_STR);
        let t = if t.ends_with(':') { t + "\\" } else { t };
        if t.is_empty() { self.root.clone() } else { self.root.join(t) }
    }
    fn error(&self) -> Option<String> {
        if self.rename {
            let p = &self.paths[0];
            return name_error(&self.name.as_ref()?.text, false, |n| { let to = p.with_file_name(n); there(&to) && !same(p, &to) });
        }
        let to = self.target();
        if to.is_file() { return Some("This is a file, not a directory".into()) }
        let verb = if self.cut { "move" } else { "copy" };
        if self.paths.iter().any(|p| p.is_dir() && inside(&to, p) && (self.cut || p.parent() != Some(&to))) {
            return Some(format!("Cannot {verb} a folder into itself"));
        }
        if self.cut {
            return self.paths.iter().all(|p| p.parent().is_some_and(|d| same(d, &to))).then(|| "Already in this directory".into());
        }
        name_error(&self.name.as_ref()?.text, false, |n| to.join(n).symlink_metadata().is_ok())
    }
    fn accept(&mut self, app: &mut App) {
        if self.error().is_some() { return }
        if self.rename {
            self.done = true;
            let p = self.paths[0].clone();
            let to = p.with_file_name(self.name.as_ref().map_or("", |f| f.text.trim()));
            if to == p { return }
            keep("rename.references", self.refs);
            keep("rename.occurrences", self.text);
            return app.refactor_move(vec![(p, to)], vec![], self.refs, self.text, false);
        }
        let to = self.target();
        if let Err(e) = std::fs::create_dir_all(&to) { return app.flash(format!("Cannot create {}: {e}", to.display())) }
        self.done = true;
        let mut t = Transfer::new(self.paths.clone(), to, self.cut);
        t.name = self.name.as_ref().map(|f| f.text.trim().to_owned());
        (t.refs, t.text, t.open) = (self.refs, self.text, self.open);
        if self.cut {
            keep("move.references", self.refs);
            keep("move.occurrences", self.text);
        }
        keep(if self.cut { "move.open" } else { "copy.open" }, self.open);
        if let Some(f) = self.after.take() { f(app) }
        t.step(app);
    }
}

impl Dialog for FileDialog {
    fn title(&self) -> String {
        if self.rename { "Rename" } else if self.cut { "Move" } else { "Copy" }.into()
    }
    fn size(&self) -> (f32, f32) {
        if self.rename { return (460.0, 230.0) }
        (520.0, if self.cut { 296.0 } else if self.name.is_some() { 266.0 } else { 220.0 })
    }
    fn paint(&mut self, app: &mut App, b: R) {
        let t = app.theme;
        let (x, w) = (b.x + 16.0, b.w - 32.0);
        if self.rename {
            let p = &self.paths[0];
            let kind = if p.is_dir() { "directory" } else { "file" };
            elided(app, &format!("Rename {kind} '{}' and its usages to:", name_of(p)), R::new(x, b.y, w, 22.0), Font::Ui13, t.fg);
            self.rects[0] = R::new(x, b.y + 28.0, w, 28.0);
            if let Some(f) = &mut self.name { app.ui_field(f, self.rects[0], true, Hit::Dialog(FIELD_NAME)) }
            let error = self.error();
            if let Some(e) = &error { app.gfx.text(e, R::new(x, b.y + 58.0, w, 20.0), Font::Ui12, t.danger, Align::Left) }
            app.ui_checkbox(x, b.y + 82.0, "Search for references", self.refs, Hit::Dialog(C_REFS));
            app.ui_checkbox(x, b.y + 108.0, "Search in comments and strings", self.text, Hit::Dialog(C_TEXT));
            return ok_cancel(app, b, "Refactor", error.is_none());
        }
        let verb = if self.cut { "Move" } else { "Copy" };
        let subject = match self.paths.as_slice() {
            [p] => format!("{verb} {} '{}'", if p.is_dir() { "directory" } else { "file" }, name_of(p)),
            v => format!("{verb} {} items", v.len()),
        };
        elided(app, &subject, R::new(x, b.y, w, 22.0), Font::Ui13Bold, t.fg_strong);
        let mut y = b.y + 32.0;
        let fx = x + 96.0;
        let fw = b.r() - 16.0 - fx;
        if let Some(f) = &mut self.name {
            app.ui_label(R::new(x, y, 92.0, 28.0), "New name:");
            self.rects[0] = R::new(fx, y, fw, 28.0);
            app.ui_field(f, self.rects[0], self.in_name, Hit::Dialog(FIELD_NAME));
            y += 38.0;
        }
        app.ui_label(R::new(x, y, 92.0, 28.0), "To directory:");
        self.rects[1] = R::new(fx, y, fw - 34.0, 28.0);
        app.ui_field(&mut self.dir, self.rects[1], !self.in_name, Hit::Dialog(FIELD_DIR));
        app.ui_icon_button(b.r() - 16.0 - 26.0, y + 1.0, icons::FOLDER, Hit::Dialog(BROWSE), true);
        y += 31.0;
        let to = self.target();
        let error = self.error();
        let line = R::new(fx, y, fw, 20.0);
        match &error {
            Some(e) => app.gfx.text(e, line, Font::Ui12, t.danger, Align::Left),
            None => {
                let rel = to.strip_prefix(&self.root).ok().map(|r| if r.as_os_str().is_empty() { "Project root".into() } else { r.display().to_string() });
                elided(app, &rel.unwrap_or_else(|| format!("Outside the project: {}", to.display())), line, Font::Ui12, t.fg_muted);
            }
        }
        y += 28.0;
        if self.cut {
            for (l, on, id) in [("Search for references", self.refs, C_REFS), ("Search in comments and strings", self.text, C_TEXT), ("Open moved files in editor", self.open, C_OPEN)] {
                app.ui_checkbox(fx, y, l, on, Hit::Dialog(id));
                y += 26.0;
            }
        } else if self.name.is_some() && !self.paths[0].is_dir() {
            app.ui_checkbox(x, b.b() - 36.0, "Open copy in editor", self.open, Hit::Dialog(C_OPEN));
        }
        ok_cancel(app, b, if self.cut { "Refactor" } else { "OK" }, error.is_none());
    }
    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        let shift = super::input::mods().shift;
        match id {
            1 => self.accept(app),
            2 => self.done = true,
            FIELD_NAME => if let Some(f) = &mut self.name { self.in_name = true; f.click(app, self.rects[0], x, y, shift, clicks) },
            FIELD_DIR => { self.in_name = false; self.dir.click(app, self.rects[1], x, y, shift, clicks) }
            BROWSE => if let Some(p) = sys::pick(app.hwnd, true) { self.dir.set(p.display().to_string()) },
            C_REFS => self.refs = !self.refs,
            C_TEXT => self.text = !self.text,
            C_OPEN => self.open = !self.open,
            _ => {}
        }
    }
    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        if VIRTUAL_KEY(vk) == VK_RETURN { self.accept(app); return true }
        match &mut self.name {
            Some(f) if self.in_name => f.key(vk, m, app.hwnd),
            _ => self.dir.key(vk, m, app.hwnd),
        }
    }
    fn char(&mut self, _app: &mut App, ch: char) -> bool {
        match &mut self.name {
            Some(f) if self.in_name => f.char(ch),
            _ => self.dir.char(ch),
        }
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        (id == BROWSE).then(|| ("Browse for target directory".into(), ""))
    }
    fn text_cursor(&self, id: u32) -> bool { matches!(id, FIELD_NAME | FIELD_DIR) }
    fn done(&self) -> bool { self.done }
    fn as_any(&mut self) -> &mut dyn Any { self }
}

// ------------------------------------------------------------------ operations

/// Writes text edits (line and UTF-16 column) into a file's text.
fn apply(text: &str, edits: &[crate::model::lsp::TextEdit]) -> String {
    let rope = ropey::Rope::from_str(text);
    let mut v: Vec<(usize, usize, &str)> = edits.iter().map(|e| (crate::model::lsp::from_lsp(&rope, e.start.0, e.start.1), crate::model::lsp::from_lsp(&rope, e.end.0, e.end.1), e.text.as_str())).collect();
    v.sort_by_key(|e| std::cmp::Reverse(e.0));
    let mut out = rope;
    for (a, b, s) in v { out.remove(a..b); out.insert(a, s) }
    out.to_string()
}

impl App {
    fn source_roots(&self) -> Vec<PathBuf> {
        let Some(root) = &self.project else { return vec![] };
        self.rows.iter().filter(|r| r.is_dir).map(|r| r.path.clone()).chain([root.join("src")])
            .filter(|p| self.tree_mark(p).is_some_and(|m| m.ends_with("Sources Root")))
            .collect()
    }

    /// Selects `p` in the Project view, opening the folders above it.
    pub fn reveal_in_tree(&mut self, p: &Path) {
        if let Some(t) = self.tree.as_mut() { t.reveal(p); }
        self.refresh_rows();
        if let Some(i) = self.rows.iter().position(|r| r.path == p) { self.select_tree_row(i, false) }
    }

    /// Ctrl+C and Ctrl+X: the files go to the system clipboard as well, for other programs.
    pub fn copy_files(&mut self, paths: Vec<PathBuf>, cut: bool) {
        if paths.is_empty() { return }
        sys::clipboard_set_files(self.hwnd, &paths, &paths_text(&paths));
        self.tree_clipboard = Some((paths, cut));
    }

    /// Where a new item goes: the selected folder, or the open file's folder.
    pub fn new_item_dir(&self) -> Option<PathBuf> {
        let root = self.project.clone()?;
        let file = |p: &Path| if p.is_dir() { p.to_path_buf() } else { p.parent().unwrap_or(&root).to_path_buf() };
        if self.focus == Focus::Tree && let Some(r) = self.rows.get(self.tree_sel) { return Some(file(&r.path)) }
        Some(self.doc().and_then(|d| d.doc.path.as_deref()).map(file).unwrap_or(root))
    }

    /// The Project view's file keys; Ctrl+Alt+Insert also works in the editor.
    pub fn tree_file_key(&mut self, key: VIRTUAL_KEY, m: &Mods) -> Option<(Command, bool)> {
        if self.popup.is_some() || self.project.is_none() { return None }
        let used = Some((Command::Repaint, true));
        if key == VK_INSERT && m.alt && !m.shift && (self.focus == Focus::Tree || m.ctrl && self.focus == Focus::Editor) {
            self.open_new_popup();
            return used;
        }
        if self.focus != Focus::Tree || m.alt { return None }
        let row = self.rows.get(self.tree_sel)?;
        let (path, dir) = (row.path.clone(), if row.is_dir { row.path.clone() } else { row.path.parent()?.to_path_buf() });
        let run = |c, p| Some((Command::Action(Action::PathCmd(c, p)), true));
        let c = match (key, m.ctrl, m.shift) {
            (VK_Z, true, false) => { self.undo_file_op(); return used }
            (VK_V, true, false) | (VK_INSERT, false, true) => return run("project.paste", dir),
            (VK_C | VK_INSERT, true, false) => "project.copy",
            (VK_X, true, false) | (VK_DELETE, false, true) => "project.cut",
            (VK_F5, false, false) => "project.duplicate",
            (VK_F6, false, false) => "project.move",
            (VK_F6, false, true) => "tree.rename",
            (VK_DELETE, false, false) => "",
            _ => return None,
        };
        let files = self.tree_files();
        if files.is_empty() { return used } // a class or function row
        match c {
            "" => self.delete_files(files, false),
            "tree.rename" if files.len() > 1 || self.project.as_ref() == Some(&path) => {}
            _ => return run(c, path),
        }
        used
    }

    pub fn copy_dialog(&mut self, paths: Vec<PathBuf>, target: &Path) {
        if paths.is_empty() { return }
        let d = FileDialog::new(self, paths, target, false);
        self.open_dialog(Box::new(d));
    }
    pub fn move_dialog(&mut self, paths: Vec<PathBuf>, target: &Path, after: impl FnOnce(&mut App) + 'static) {
        if paths.is_empty() { return }
        let d = FileDialog::new(self, paths, target, true).after(after);
        self.open_dialog(Box::new(d));
    }

    /// Files from outside the project: always copied, asking about names that are taken.
    pub fn import_files(&mut self, paths: Vec<PathBuf>, target: PathBuf) {
        Transfer::new(paths, target, false).step(self);
    }

    /// Files dropped on the window from Explorer. False when they aren't for the Project view.
    pub fn drop_on_tree(&mut self, paths: &[PathBuf], x: f32, y: f32) -> bool {
        if self.dialog.is_some() || self.project.is_none() { return false }
        let Some(target) = (match self.hit_at(x, y) {
            Some(Hit::TreeRow(i)) => self.rows.get(i).and_then(|r| if r.is_dir { Some(r.path.clone()) } else { r.path.parent().map(Path::to_path_buf) }),
            Some(Hit::TreeArea) => self.project.clone(),
            _ => None,
        }) else { return false };
        let root = self.project.clone().unwrap();
        let (inside, outside): (Vec<PathBuf>, Vec<PathBuf>) = paths.iter().cloned().partition(|p| p.starts_with(&root));
        self.focus = Focus::Tree;
        if !outside.is_empty() { self.import_files(outside, target) }
        else { self.move_dialog(inside, &target, |_| {}) }
        true
    }

    /// Paste (Ctrl+V): files cut here move, files copied here or in Explorer are copied, a picture
    /// becomes `img.png`. False when the clipboard has none of them.
    pub fn paste_files(&mut self, target: PathBuf) -> bool {
        let media = sys::clipboard_media(self.hwnd);
        // Anything copied elsewhere since then replaces the files copied here.
        if self.tree_clipboard.as_ref().is_some_and(|(v, _)| sys::clipboard_get(self.hwnd).as_deref() != Some(paths_text(v).as_str())) { self.tree_clipboard = None }
        let ours = self.tree_clipboard.clone();
        let key = |v: &[PathBuf]| { let mut k: Vec<String> = v.iter().map(|p| p.to_string_lossy().to_lowercase()).collect(); k.sort(); k };
        if let Some(sys::Clip::Files(f)) = &media && ours.as_ref().is_none_or(|(v, _)| key(v) != key(f)) {
            self.tree_clipboard = None;
            self.import_files(f.clone(), target);
            return true;
        }
        if let (Some(sys::Clip::Png(png)), None) = (&media, &ours) {
            let to = (0..).map(|i| target.join(if i == 0 { "img.png".into() } else { format!("img_{i}.png") })).find(|p| !p.exists()).unwrap();
            match std::fs::write(&to, png) {
                Ok(()) => { self.refresh_tree_keep(); self.reveal_in_tree(&to); self.ask_git_add(vec![to]) }
                Err(e) => self.notice("Cannot paste the image", e.to_string(), 2, vec![]),
            }
            return true;
        }
        let Some((paths, cut)) = ours else { return false };
        let paths: Vec<PathBuf> = paths.into_iter().filter(|p| p.symlink_metadata().is_ok()).collect();
        if paths.is_empty() { self.tree_clipboard = None; self.flash("The copied files are gone"); return true }
        if cut {
            let paths: Vec<PathBuf> = paths.into_iter().filter(|p| p.parent() != Some(target.as_path())).collect();
            if paths.is_empty() { self.flash("Already in this directory") }
            self.move_dialog(paths, &target, |a| a.tree_clipboard = None);
        } else {
            self.copy_dialog(paths, &target);
        }
        true
    }

    /// Moves files after updating what refers to them; `over` are targets the user chose to replace.
    pub fn refactor_move(&mut self, moves: Moves, over: Vec<PathBuf>, refs: bool, text: bool, open: bool) {
        self.save_all();
        let Some(root) = self.project.clone().filter(|_| refs || text) else { return self.finish_move(moves, over, vec![], since(), open) };
        self.flash("Looking for references…");
        let sources = self.source_roots();
        let at = since();
        spawn(self, move || {
            let edits = file_refs::collect(&root, &sources, &moves, refs, text);
            Box::new(move |a: &mut App| {
                if a.project.as_ref() != Some(&root) { return }
                let others: Vec<&FileEdits> = edits.iter().filter(|e| !moves.iter().any(|m| e.path.starts_with(&m.0))).collect();
                if others.is_empty() { return a.finish_move(moves, over, edits, at, open) }
                let mut list: Vec<String> = others.iter().take(12).map(|e| format!("{}  ({})", e.path.strip_prefix(&root).unwrap_or(&e.path).display(), e.edits.len())).collect();
                if others.len() > 12 { list.push(format!("… and {} more", others.len() - 12)) }
                let n = others.len();
                let what = if n == 1 { "1 file refers to it and will be updated:".into() } else { format!("{n} files refer to it and will be updated:") };
                let both = Rc::new(Cell::new(Some((moves, over, edits))));
                let other = both.clone();
                a.open_dialog(Box::new(ConfirmDialog::new("Refactoring Preview", &format!("{what}\n{}", list.join("\n")), "Do Refactor", move |a| {
                    if let Some((m, o, e)) = both.take() { a.finish_move(m, o, e, at, open) }
                }).extra("Move Only", move |a| {
                    if let Some((m, o, _)) = other.take() { a.finish_move(m, o, vec![], at, open) }
                })));
            })
        });
    }

    /// `at`: when the references were looked up; files written later keep their text.
    fn finish_move(&mut self, moves: Moves, over: Vec<PathBuf>, edits: Vec<FileEdits>, at: SystemTime, open: bool) {
        let (mut done, mut binned): (Moves, Vec<Trashed>) = (vec![], vec![]);
        let mut work = || -> io::Result<()> {
            for (a, b) in &moves {
                let fail = |e: io::Error| io::Error::other(format!("{}: {e}", a.display()));
                if over.contains(b) {
                    local_history::deleting(b);
                    binned.extend(trash::remove(b).map_err(fail)?);
                }
                if there(b) && !same(a, b) { return Err(fail(io::Error::other("the name is taken"))) }
                move_path(a, b).map_err(fail)?;
                done.push((a.clone(), b.clone()));
            }
            Ok(())
        };
        if let Err(e) = work() {
            // All or nothing: what already moved goes back.
            for (a, b) in done.iter().rev() { let _ = move_path(b, a); }
            for t in &binned { let _ = trash::restore(t); }
            self.refresh_tree_keep();
            return self.notice("Cannot move", e.to_string(), 2, vec![]);
        }
        self.follow_moves(&done);
        let to = |p: &Path| done.iter().find_map(|(a, b)| p.strip_prefix(a).ok().map(|r| if r.as_os_str().is_empty() { b.clone() } else { b.join(r) })).unwrap_or_else(|| p.into());
        let (mut changed, mut late) = (vec![], vec![]);
        for e in edits {
            let p = to(&e.path);
            if p.metadata().and_then(|m| m.modified()).is_ok_and(|m| m > at) { late.push(name_of(&p)); continue }
            let Ok(before) = std::fs::read(&p) else { continue };
            let Ok(text) = String::from_utf8(before.clone()) else { continue };
            let after = apply(&text, &e.edits).into_bytes();
            let history = local_history::store();
            history.before_write(&p);
            if std::fs::write(&p, &after).is_ok() { history.written(&p, "Refactoring"); changed.push((p, before, after)) }
        }
        self.reload_tree_files();
        self.refresh_tree_keep();
        if let Some((_, b)) = done.first() { self.reveal_in_tree(&b.clone()) }
        if open { for (_, b) in done.iter().filter(|m| m.1.is_file()) { self.open_file(b) } }
        let title = match done.as_slice() {
            [(a, b)] if a.parent() == b.parent() => format!("Renamed '{}' to '{}'", name_of(a), name_of(b)),
            [(a, b)] => format!("Moved '{}' to '{}'", name_of(a), name_of(b.parent().unwrap_or(b))),
            v => format!("Moved {} items", v.len()),
        };
        match changed.len() {
            0 => self.flash(title),
            n => self.notice(title, if n == 1 { "Updated references in 1 file".into() } else { format!("Updated references in {n} files") }, 0, vec![("Undo".into(), Action::Cmd("project.undoFileOp"))]),
        }
        if !late.is_empty() { self.notice("References not updated", format!("Changed in the meantime: {}", late.join(", ")), 1, vec![]) }
        self.proj.undo.push(Undo::Moved(done, changed, binned));
    }

    /// Open editors follow moved files.
    fn follow_moves(&mut self, moves: &Moves) {
        for d in &mut self.docs {
            let Some(p) = d.doc.path.clone() else { continue };
            if let Some((r, b)) = moves.iter().find_map(|(a, b)| p.strip_prefix(a).ok().map(|r| (r.to_path_buf(), b))) {
                d.doc.path = Some(if r.as_os_str().is_empty() { b.clone() } else { b.join(r) });
            }
        }
        self.update_title();
    }

    /// Shift+F6: the Rename dialog.
    pub fn rename_file_dialog(&mut self, p: &Path) {
        if self.project.as_deref() == Some(p) || !there(p) { return }
        let d = FileDialog::rename(self, p);
        self.open_dialog(Box::new(d));
    }

    // ---------------------------------------------------------------- delete

    /// Delete: asks, looks for usages when wanted, then sends the files to the Recycle Bin.
    pub fn delete_files(&mut self, targets: Vec<PathBuf>, safe: bool) {
        let Some(root) = self.project.clone() else { return };
        if targets.is_empty() || targets.iter().any(|p| *p == root || !p.starts_with(&root)) {
            return self.flash("Cannot delete the project root");
        }
        let folders = targets.iter().any(|p| p.is_dir());
        let mut text = match (targets.as_slice(), folders) {
            ([p], true) => format!("Delete '{}' and its contents?", name_of(p)),
            ([p], false) => format!("Delete '{}'?", name_of(p)),
            (v, true) => format!("Delete {} items (including folder contents)?", v.len()),
            (v, false) => format!("Delete {} items?", v.len()),
        };
        // Behind a link or junction the files themselves are somewhere else.
        let real = root.canonicalize().unwrap_or(root.clone());
        if let Some(d) = targets.iter().filter_map(|p| p.parent()?.canonicalize().ok()).find(|d| !d.starts_with(&real)) {
            text += &format!("\nThis is outside the project: {}", d.to_string_lossy().trim_start_matches(r"\\?\"));
        }
        let bin = targets.iter().all(|p| trash::available(p));
        if !bin { text += "\nThere is no Recycle Bin on this drive: this cannot be undone." }
        let on = Rc::new(Cell::new(safe || opt("delete.safe", true)));
        let mut d = ConfirmDialog::new("Delete", &text, "Delete", {
            let on = on.clone();
            move |a| {
                if a.project.as_ref() != Some(&root) { return }
                if on.get() { a.delete_checked(targets, bin) } else { a.delete_now(targets, bin) }
            }
        });
        if !safe {
            let first = on.get();
            d = d.checkbox("Safe delete (with usage search)", move |v| { keep("delete.safe", v); on.set(v) }).checked(first);
        }
        self.open_dialog(Box::new(d));
    }

    fn delete_checked(&mut self, targets: Vec<PathBuf>, bin: bool) {
        let Some(root) = self.project.clone() else { return };
        self.save_all();
        self.flash("Looking for usages…");
        let sources = self.source_roots();
        spawn(self, move || {
            let found = file_refs::usages(&root, &sources, &targets);
            Box::new(move |a: &mut App| {
                if a.project.as_ref() != Some(&root) { return }
                if found.is_empty() { return a.delete_now(targets, bin) }
                let subject = match targets.as_slice() { [p] => format!("'{}' is", name_of(p)), v => format!("The {} items are", v.len()) };
                let mut list: Vec<String> = found.iter().take(8).map(|(p, l, s)| format!("{}:{}  {}", p.strip_prefix(&root).unwrap_or(p).display(), l + 1, s.chars().take(60).collect::<String>())).collect();
                if found.len() > 8 { list.push(format!("… and {} more", found.len() - 8)) }
                let times = if found.len() == 1 { "1 usage".into() } else { format!("{} usages", found.len()) };
                let (p, line, _) = found[0].clone();
                a.open_dialog(Box::new(ConfirmDialog::new("Usages Detected", &format!("{subject} still used ({times}):\n{}", list.join("\n")), "View Usage", move |a| a.goto(&p, line, 0))
                    .icon(MessageIcon::Warning)
                    .extra("Delete Anyway", move |a| a.delete_now(targets, bin))));
            })
        });
    }

    fn close_deleted(&mut self, p: &Path) {
        for i in (0..self.docs.len()).rev() {
            if self.docs[i].doc.path.as_ref().is_some_and(|d| d.starts_with(p)) {
                // Its text went with the file: closing must not ask to save it.
                self.docs[i].doc.mark_saved();
                self.close_tab(i);
            }
        }
    }

    pub fn delete_now(&mut self, targets: Vec<PathBuf>, bin: bool) {
        // The next row that stays is selected afterwards, as in IDEA.
        let stays = |r: &&crate::model::tree::Row| !targets.iter().any(|t| r.path.starts_with(t));
        let next = self.rows.iter().skip(self.tree_sel).find(stays).or_else(|| self.rows.iter().take(self.tree_sel).rev().find(stays)).map(|r| r.path.clone());
        for p in &targets { local_history::deleting(p) }
        self.flash("Deleting…");
        spawn(self, move || {
            let (mut gone, mut errors) = (vec![], vec![]);
            for p in targets {
                let r = if bin { trash::remove(&p) } else { trash::erase(&p).map(|_| None) };
                match r {
                    Ok(t) => gone.push((p, t)),
                    Err(e) => errors.push(format!("{}: {e}", name_of(&p))),
                }
            }
            Box::new(move |a: &mut App| {
                for (p, _) in &gone { a.close_deleted(p) }
                a.refresh_tree_keep();
                if !errors.is_empty() { a.notice("Some items could not be deleted", errors.join("\n"), 2, vec![]) }
                if gone.is_empty() { return }
                if let Some(i) = a.rows.iter().position(|r| Some(&r.path) == next.as_ref()) { a.select_tree_row(i, false) }
                a.flash(match gone.as_slice() { [(p, _)] => format!("Deleted {}", name_of(p)), v => format!("Deleted {} items", v.len()) });
                let paths = gone.iter().map(|g| g.0.clone()).collect();
                let binned: Vec<Trashed> = gone.into_iter().filter_map(|g| g.1).collect();
                if !binned.is_empty() { a.proj.undo.push(Undo::Deleted(binned)) }
                a.ask_git_remove(paths);
            })
        });
    }

    /// Ctrl+Z in the Project view: the last delete, move or rename.
    pub fn undo_file_op(&mut self) {
        match self.proj.undo.pop() {
            None => self.flash("Nothing to undo"),
            Some(Undo::Deleted(items)) => {
                spawn(self, move || {
                    let mut errors = vec![];
                    for t in &items {
                        if let Err(e) = trash::restore(t) { errors.push(format!("{}: {e}", t.path.display())) }
                    }
                    Box::new(move |a: &mut App| {
                        a.refresh_tree_keep();
                        a.reveal_in_tree(&items[0].path);
                        if errors.is_empty() { a.flash(if items.len() == 1 { format!("Restored {}", name_of(&items[0].path)) } else { format!("Restored {} items", items.len()) }) }
                        else { a.notice("Some items could not be restored", format!("Check the Recycle Bin for these items.\n{}", errors.join("\n")), 1, vec![]) }
                    })
                });
            }
            Some(Undo::Copied(made, replaced)) => {
                let made: Vec<PathBuf> = made.into_iter().filter(|p| there(p)).collect();
                for p in &made { self.close_deleted(p); local_history::deleting(p) }
                spawn(self, move || {
                    let mut errors = vec![];
                    for p in &made { if let Err(e) = trash::remove(p) { errors.push(format!("{}: {e}", name_of(p))) } }
                    for t in &replaced { if let Err(e) = trash::restore(t) { errors.push(format!("{}: {e}", name_of(&t.path))) } }
                    Box::new(move |a: &mut App| {
                        a.refresh_tree_keep();
                        if errors.is_empty() { a.flash("Copy undone") } else { a.notice("Cannot undo everything", errors.join("\n"), 1, vec![]) }
                    })
                });
            }
            Some(Undo::Moved(moves, edits, replaced)) => {
                self.save_all();
                let mut kept = vec![];
                for (p, before, after) in &edits {
                    // Only files that nobody changed since.
                    if std::fs::read(p).is_ok_and(|now| now == *after) { let _ = std::fs::write(p, before); } else { kept.push(name_of(p)) }
                }
                let back: Moves = moves.iter().rev().map(|(a, b)| (b.clone(), a.clone())).collect();
                for (a, b) in &back {
                    let r = if b.symlink_metadata().is_ok() && !same(a, b) { Err(io::Error::other("the old name is taken")) } else { move_path(a, b) };
                    if let Err(e) = r { self.refresh_tree_keep(); return self.notice("Cannot undo", format!("{}: {e}", a.display()), 2, vec![]) }
                    self.follow_moves(&vec![(a.clone(), b.clone())]);
                }
                for t in &replaced { if trash::restore(t).is_err() { kept.push(name_of(&t.path)) } }
                self.reload_tree_files();
                self.refresh_tree_keep();
                if let Some((_, b)) = back.first() { self.reveal_in_tree(&b.clone()) }
                if kept.is_empty() { self.flash("Refactoring undone") }
                else { self.notice("Refactoring undone", format!("Not reverted: {}", kept.join(", ")), 1, vec![]) }
            }
        }
    }

    // ---------------------------------------------------------------- Git questions

    /// "Do you want to add the following file to Git?" for files made here (Settings › Confirmation).
    pub fn ask_git_add(&mut self, paths: Vec<PathBuf>) { self.ask_git(paths, true) }
    fn ask_git_remove(&mut self, paths: Vec<PathBuf>) { self.ask_git(paths, false) }

    fn ask_git(&mut self, paths: Vec<PathBuf>, add: bool) {
        let conf = crate::state::options().vcs.confirmation.clone();
        let mode = if add { conf.on_create } else { conf.on_delete };
        let Some((root, _)) = paths.first().and_then(|p| vcs::blame::locate(self, p)) else { return };
        if mode == "never" { return }
        spawn(self, move || {
            // Untracked and not ignored, or tracked and gone. Read-only, without taking the index lock.
            let mut args: Vec<String> = ["--no-optional-locks", "-c", "core.quotepath=off", "ls-files", "-z"].map(String::from).to_vec();
            args.extend(if add { vec!["--others".into(), "--exclude-standard".into()] } else { vec!["--deleted".into()] });
            args.push("--".into());
            args.extend(paths.iter().map(|p| p.to_string_lossy().into_owned()));
            let out = vcs::git::git_raw(&root, &args.iter().map(String::as_str).collect::<Vec<_>>(), &[], None).ok().filter(|r| r.0).map(|r| r.1).unwrap_or_default();
            let files: Vec<String> = String::from_utf8_lossy(&out).split('\0').filter(|s| !s.is_empty()).map(String::from).collect();
            Box::new(move |a: &mut App| {
                if files.is_empty() { return }
                if mode == "silently" { return git_update(a, root, files, add) }
                let n = files.len();
                let (verb, rel) = if add { ("add", "to") } else { ("remove", "from") };
                let mut text = if n == 1 { format!("Do you want to {verb} the following file {rel} Git?") } else { format!("Do you want to {verb} the following {n} files {rel} Git?") };
                for f in files.iter().take(10) { text += &format!("\n{f}") }
                if n > 10 { text += "\n…" }
                let remember = Rc::new(Cell::new(false));
                let (yes, no) = (remember.clone(), remember.clone());
                let save = move |a: &mut App, v: &'static str| {
                    let key = if add { "vcs.confirmation.onCreate" } else { "vcs.confirmation.onDelete" };
                    set_global(a, key, v.into(), move |o| if add { o.vcs.confirmation.on_create = v.into() } else { o.vcs.confirmation.on_delete = v.into() });
                };
                let d = ConfirmDialog::new(if add { "Add File to Git" } else { "Remove File from Git" }, &text, if add { "Add" } else { "Remove" }, move |a| {
                    if yes.get() { save(a, "silently") }
                    git_update(a, root, files, add);
                })
                .checkbox("Don't ask again", move |on| remember.set(on))
                .on_cancel(move |a| if no.get() { save(a, "never") });
                let focus = a.focus;
                if a.dialog.is_none() {
                    a.open_dialog(Box::new(d));
                    a.focus_before_dialog = Some(focus);
                }
            })
        });
    }
}

fn git_update(a: &mut App, root: PathBuf, files: Vec<String>, add: bool) {
    let work = move || {
        let mut args: Vec<&str> = if add { vec!["add", "--"] } else { vec!["rm", "-q", "--cached", "--ignore-unmatch", "--"] };
        args.extend(files.iter().map(String::as_str));
        vcs::ops::exec(&root, &args)
    };
    let title = if add { "Add" } else { "Remove" };
    vcs::ops::change(a, title, work, move |a, r| match r {
        Ok(_) => a.flash(if add { "Added to Git" } else { "Removed from Git" }),
        Err(e) => vcs::ops::failed(a, title, &e),
    });
}

/// Refactor › Move… and Copy… for the files of the menu they were chosen in.
pub fn refactor_items(paths: &[PathBuf], item: impl Fn(&str, &'static str) -> MenuItem) -> Vec<MenuItem> {
    let kind = match paths { [p] if p.is_dir() => " Directory…", [_] => " File…", _ => "…" };
    vec![item(&format!("Move{kind}"), "project.move").key("F6"), item(&format!("Copy{kind}"), "project.duplicate").key("F5")]
}

#[cfg(test)]
#[path = "file_ops_tests.rs"]
pub mod tests;
