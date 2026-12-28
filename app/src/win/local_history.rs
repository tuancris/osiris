//! Local History, after OpenIDEA's `LocalHistory.tsx`: every saved revision of the project's
//! files, labels, deleted files, and the window that compares and restores them. The revisions
//! live in `ide-workspace`'s store, written by one background thread.

use super::{
    app::{App, Hit},
    dialogs::ConfirmDialog,
    diff::{self, DiffRequest, DiffSet, DiffSide, algo, view::Viewer},
    gfx::{Align, Font, R},
    input::{Mods, mods},
    panel::Dialog,
    vcs::blame::time,
};
use crate::{icons, model::editor::Document};
use ide_workspace::{HistoryEntry, HistoryKind, LocalHistory, Retention};
use ropey::Rope;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, OnceLock, mpsc},
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// Files larger than this are not recorded.
const MAX: usize = 2 * 1024 * 1024;
/// At most this many files of a deleted folder are kept.
const MAX_DELETED: usize = 500;
/// The store's label of a file's last content before it was deleted.
const DELETED: &str = "Deleted";
/// The store's label of a file's content from before its first edit.
const ORIGINAL: &str = "Original";

// ------------------------------------------------------------------ store

enum Msg {
    Text(PathBuf, Rope, &'static str),
    File(PathBuf, &'static str),
    External(PathBuf),
    Label(PathBuf, String),
    Sync(mpsc::Sender<()>),
}

/// The history of one project. Dropping it lets the thread finish what is queued.
#[derive(Clone)]
pub struct Store {
    tx: mpsc::Sender<Msg>,
    db: Arc<OnceLock<LocalHistory>>,
    /// Files whose first content is known to be recorded.
    seen: Arc<Mutex<HashSet<PathBuf>>>,
}

thread_local! {
    static STORE: RefCell<Option<Store>> = const { RefCell::new(None) };
}

/// Files whose content must not be copied anywhere.
fn secret(path: &Path) -> bool {
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()) else { return true };
    name.starts_with(".env") || name.ends_with(".pem") || name.ends_with(".key") || name.starts_with("id_")
}

fn data() -> Option<PathBuf> {
    // Tests stay out of the user's history.
    #[cfg(test)]
    return Some(std::env::temp_dir().join(format!("osiris-test-history-{}", std::process::id())));
    #[cfg(all(windows, not(test)))]
    let data = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Osiris");
    #[cfg(all(target_os = "macos", not(test)))]
    let data = crate::state::data_dir()?;
    #[cfg(not(test))]
    Some(data)
}

impl Store {
    fn new(root: PathBuf, keep: Retention) -> Self {
        let (tx, rx) = mpsc::channel::<Msg>();
        let db: Arc<OnceLock<LocalHistory>> = Arc::default();
        let cell = db.clone();
        std::thread::spawn(move || {
            // Opened on first use, or once the project has settled: the first save must not wait.
            let mut first = match rx.recv_timeout(std::time::Duration::from_secs(4)) {
                Ok(m) => Some(m),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(_) => return,
            };
            if let Some(h) = data().and_then(|d| LocalHistory::open(&d.join("history"), &root).ok()) {
                let _ = h.apply_retention(keep);
                let _ = cell.set(h);
            }
            loop {
                let msg = match first.take() {
                    Some(m) => m,
                    None => match rx.recv() {
                        Ok(m) => m,
                        Err(_) => return,
                    },
                };
                if let Some(h) = cell.get() {
                    // A revision that cannot be written must not stop the save it belongs to.
                    let _ = match &msg {
                        Msg::Text(p, text, label) => h.record(p, &text.to_string(), label),
                        Msg::File(p, label) => h.record_file(p, label, false).map(drop),
                        Msg::External(p) => h.record_external(p).map(drop),
                        Msg::Label(p, label) => h.put_label(p, label),
                        Msg::Sync(_) => Ok(()),
                    };
                }
                if let Msg::Sync(done) = &msg {
                    let _ = done.send(());
                }
            }
        });
        Self { tx, db, seen: Arc::default() }
    }

    fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
    }

    /// The store once everything queued is written.
    fn ready(&self) -> Option<&LocalHistory> {
        let (tx, rx) = mpsc::channel();
        self.send(Msg::Sync(tx));
        let _ = rx.recv_timeout(std::time::Duration::from_secs(10));
        self.db.get()
    }

    /// Before `path` is written for the first time: what it holds now.
    pub fn before_write(&self, path: &Path) {
        if !secret(path) && !self.seen.lock().unwrap().contains(path) && let Some(h) = self.ready() {
            let _ = h.record_original(path);
            self.seen.lock().unwrap().insert(path.into());
        }
    }

    /// `path` was written.
    pub fn written(&self, path: &Path, label: &'static str) {
        if !secret(path) {
            self.send(Msg::File(path.into(), label));
        }
    }
}

/// Another project (or none) was opened.
pub fn open_store(project: Option<&Path>) {
    let f = &crate::state::options().files;
    let keep = Retention { working_days: f.local_history_days, max_bytes: u64::from(f.local_history_max_mb) * 1024 * 1024 };
    let store = Store::new(project.map_or_else(|| "no-project".into(), Path::to_path_buf), keep);
    STORE.with(|s| *s.borrow_mut() = Some(store));
}

pub fn store() -> Store {
    if STORE.with(|s| s.borrow().is_none()) {
        open_store(None);
    }
    STORE.with(|s| s.borrow().clone()).expect("just opened")
}

/// Everything recorded so far is on disk (before the program exits).
pub fn finish() {
    if let Some(s) = STORE.with(|s| s.borrow().clone()) {
        s.ready();
    }
}

/// The document's text was saved.
pub fn saved(d: &Document) {
    record(d, "Saved");
}

fn record(d: &Document, label: &'static str) {
    if let Some(p) = d.path.as_ref().filter(|p| !secret(p) && d.rope.len_bytes() <= MAX) {
        store().send(Msg::Text(p.clone(), d.rope.clone(), label));
    }
}

/// `path` changed outside the editor; `old` is what the open document held.
pub fn external(old: &Document) {
    record(old, ORIGINAL);
    if let Some(p) = old.path.as_ref().filter(|p| !secret(p)) {
        store().send(Msg::External(p.clone()));
    }
}

/// Before a file or folder is deleted.
pub fn deleting(path: &Path) {
    if !secret(path) && let Some(h) = store().ready() {
        h.record_deletion(path, MAX_DELETED);
    }
}

pub fn label(scope: &Path, text: &str) {
    store().send(Msg::Label(scope.into(), text.into()));
}

/// Local History › Put Label…
pub fn put_label(a: &mut App) {
    let Some(root) = a.project.clone() else { return a.flash("Open a project first") };
    a.open_dialog(Box::new(super::dialogs::InputDialog::new("Put Label", "Label name:", "", move |a, name| {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        a.save_all();
        label(&root, name);
        a.flash(format!("Label '{name}' added to Local History"));
    })));
}

// ------------------------------------------------------------------ revisions

#[derive(Clone, Debug)]
enum Source {
    Label,
    /// A text of the store.
    Stored(String),
    /// A revision kept by Osiris before 0.2.18.
    Old(PathBuf),
}

#[derive(Clone, Debug)]
struct Rev {
    path: PathBuf,
    ms: f64,
    label: String,
    size: u64,
    source: Source,
}

impl Rev {
    fn text(&self) -> Option<String> {
        match &self.source {
            Source::Label => None,
            Source::Stored(id) => store().db.get()?.content(id).ok(),
            Source::Old(p) => std::fs::read_to_string(p).ok().map(|s| diff::normal(&s)),
        }
    }
    fn is_label(&self) -> bool {
        matches!(self.source, Source::Label)
    }
    fn title(&self) -> String {
        format!("{} · {}", time(self.ms), self.label)
    }
}

impl From<HistoryEntry> for Rev {
    fn from(e: HistoryEntry) -> Self {
        let source = if e.kind == HistoryKind::Label { Source::Label } else { Source::Stored(e.id) };
        Self { path: e.path.0, ms: e.timestamp_ms, label: e.label, size: e.size, source }
    }
}

/// Revisions of earlier versions of Osiris: `LocalHistory/<hash of the path>/<time>.rev`.
fn old_revisions(path: &Path) -> Vec<Rev> {
    let Some(dir) = data().filter(|_| !secret(path)).map(|d| d.join("LocalHistory").join(blake3::hash(path.as_os_str().as_encoded_bytes()).to_hex().as_str())) else { return vec![] };
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    files
        .filter(|p| p.extension().is_some_and(|e| e == "rev"))
        .filter_map(|p| {
            let ns: f64 = p.file_stem()?.to_str()?.parse().ok()?;
            let size = p.metadata().ok().filter(|m| m.is_file() && m.len() <= MAX as u64)?.len();
            Some(Rev { path: path.into(), ms: ns / 1e6, label: "Saved".into(), size, source: Source::Old(p) })
        })
        .collect()
}

/// Revisions of a file, or of everything below a folder, newest first, and the deleted files.
fn revisions(path: &Path) -> (Vec<Rev>, HashSet<PathBuf>) {
    let s = store();
    let (mut v, mut gone) = (vec![], HashSet::new());
    if let Some(h) = s.ready().and_then(|h| h.list_dir(path).ok()) {
        v.extend(h.entries.into_iter().map(Rev::from));
        gone.extend(h.deleted.into_iter().map(|p| p.0));
    }
    v.extend(old_revisions(path));
    v.sort_by(|a, b| b.ms.total_cmp(&a.ms));
    (v, gone)
}

/// The project's latest events: label or path, time, and what opens. Repeated saves of one
/// file count once.
pub fn recent(root: &Path, limit: usize) -> Vec<(String, String, PathBuf, bool)> {
    let mut out: Vec<Rev> = vec![];
    for r in revisions(root).0 {
        let same = |p: &Rev| !p.is_label() && !r.is_label() && p.path == r.path && p.label == r.label;
        if out.last().is_some_and(same) {
            continue;
        }
        if out.len() == limit {
            break;
        }
        out.push(r);
    }
    out.into_iter()
        .map(|r| {
            let when = time(r.ms);
            if r.is_label() {
                return (r.label, when, root.to_path_buf(), true);
            }
            (format!("{} — {}", relative(root, &r.path), r.label), when, r.path, false)
        })
        .collect()
}

fn relative(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).display().to_string()
}

fn size_text(n: u64) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..1_048_576 => format!("{:.1} KB", n as f64 / 1024.0),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.0),
    }
}

fn name_of(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// First and last selected line; a selection ending at a line's start does not include it.
pub fn selected_lines(d: &Document) -> (usize, usize) {
    let (s, e) = d.selection();
    let (from, (to, col)) = (d.line_col(s).0, d.line_col(e));
    (from, if to > from && col == 0 { to - 1 } else { to })
}

/// Lines `from..=to` of `text`, each ending with a line break.
fn block_of(text: &str, (from, to): (usize, usize)) -> String {
    algo::lines(text).iter().skip(from).take(to + 1 - from).map(|l| format!("{l}\n")).collect()
}

/// Where lines `from..=to` of `newer` were in `older`: a changed line at either end takes its
/// whole change along. `None` when they were all added since.
fn lines_before(older: &str, newer: &str, (from, to): (usize, usize)) -> Option<(usize, usize)> {
    let edits = algo::diff_lines(&algo::lines(older), &algo::lines(newer), algo::Ignore::None);
    let map = |n: usize, end: bool| {
        let mut shift = 0isize;
        for e in &edits {
            if (e.r0..e.r1).contains(&n) {
                return if end { e.l1 as isize - 1 } else { e.l0 as isize };
            }
            if e.r1 > n {
                break;
            }
            shift += (e.l1 - e.l0) as isize - (e.r1 - e.r0) as isize;
        }
        n as isize + shift
    };
    let (a, b) = (map(from, false), map(to, true));
    (b >= a && a >= 0).then_some((a as usize, b as usize))
}

/// The earlier versions of the block, newest first, from file texts given newest first.
fn block_history<T>(current: &str, lines: (usize, usize), older: impl Iterator<Item = (T, String)>) -> Vec<(T, String)> {
    let (mut newer, mut range, mut block) = (current.to_string(), lines, block_of(current, lines));
    let mut out = vec![];
    for (rev, text) in older {
        let before = lines_before(&text, &newer, range);
        let now = before.map_or_else(String::new, |r| block_of(&text, r));
        if now != block {
            out.push((rev, now.clone()));
        }
        let Some(r) = before else { break };
        (newer, range, block) = (text, r, now);
    }
    out
}

// ------------------------------------------------------------------ window

enum Kind {
    /// The history of a file or folder.
    Files { path: PathBuf, deleted: HashSet<PathBuf>, folder: bool, revs: Vec<Rev> },
    /// Earlier versions of the selected lines, from Local History.
    Block,
    /// The commits that changed the selected lines.
    Commits,
}

struct Row {
    icon: bool,
    title: String,
    path: Option<(String, bool)>,
    meta: String,
    /// Revision, date, author and message of a commit.
    cells: [String; 4],
    /// The comparison, when it is known already.
    sides: Option<(DiffSide, DiffSide)>,
}

const ROW: u32 = 1_000_000_000;
const REVERT: u32 = 900_000_001;
const SPLIT: u32 = 900_000_002;
const BAR: u32 = 900_000_003;
const HEAD: f32 = 36.0;

pub(super) struct History {
    kind: Kind,
    title: String,
    /// The compared file, for its name and colours.
    file: PathBuf,
    rows: Vec<Row>,
    active: usize,
    extra: BTreeSet<usize>,
    anchor: usize,
    scroll: f32,
    list: R,
    split: f32,
    area: R,
    viewer: Option<Viewer>,
    message: String,
    /// The list has the keys, not the comparison.
    keys: bool,
    grab: Option<f32>,
    reload: Rc<Cell<bool>>,
    done: bool,
}

/// Local History › Show History for a file or folder.
pub fn open(a: &mut App, path: &Path) {
    let mut h = History::new(Kind::Files { path: path.into(), deleted: HashSet::new(), folder: false, revs: vec![] }, format!("Local History — {}", name_of(path)), path);
    h.load(a);
    a.open_dialog(Box::new(h));
}

/// Local History › Show History for Selection.
pub fn open_selection(a: &mut App) {
    let Some(d) = a.doc().map(|d| &d.doc) else { return };
    let Some(path) = d.path.clone() else { return };
    let (lines, text) = (selected_lines(d), d.rope.to_string());
    let revs = revisions(&path).0.into_iter().filter_map(|r| r.text().map(|t| (r, t)));
    let now = DiffSide { title: "Current".into(), text: block_of(&text, lines) };
    let rows = block_history(&text, lines, revs)
        .into_iter()
        .map(|(r, t)| Row { icon: false, title: r.label.clone(), path: None, meta: time(r.ms), cells: Default::default(), sides: Some((DiffSide { title: r.title(), text: t }, now.clone())) })
        .collect();
    show_block(a, Kind::Block, "Local History", &path, lines, rows);
}

/// Git › Show History for Selection: `h` as read from the repository.
pub fn open_git_selection(a: &mut App, path: &Path, text: &str, lines: (usize, usize), h: ide_vcs::BlockHistory) {
    let now = block_of(text, lines);
    let side = |title: &str, text: String| DiffSide { title: title.into(), text };
    let mut rows = vec![];
    if let Some(head) = h.head.or_else(|| h.revisions.first().map(|r| r.after.clone())).filter(|t| *t != now) {
        rows.push(Row { icon: false, title: String::new(), path: None, meta: String::new(), cells: [String::new(), String::new(), String::new(), "Local Changes".into()], sides: Some((side("HEAD", head), side("Local Changes", now))) });
    }
    rows.extend(h.revisions.into_iter().map(|r| Row {
        icon: false,
        title: String::new(),
        path: None,
        meta: String::new(),
        sides: Some((side(&format!("{}^", r.short_id), r.before), side(&r.short_id, r.after))),
        cells: [r.short_id, time(r.time_ms), r.author, r.summary],
    }));
    if rows.is_empty() {
        return a.notice("No history", if h.head_lines.is_some() { "No commits changed these lines." } else { "These lines are not committed yet." }, 0, vec![]);
    }
    show_block(a, Kind::Commits, "History for Selection", path, lines, rows);
}

fn show_block(a: &mut App, kind: Kind, title: &str, path: &Path, (from, to): (usize, usize), rows: Vec<Row>) {
    let mut h = History::new(kind, format!("{title} — {}:{}-{}", name_of(path), from + 1, to + 1), path);
    h.rows = rows;
    h.show(a);
    a.open_dialog(Box::new(h));
}

/// Writes revisions back, recreating deleted files.
fn restore(a: &mut App, targets: Vec<Rev>) {
    let s = store();
    let (mut n, mut failed) = (0, vec![]);
    let mut last = String::new();
    for r in targets {
        let done = if r.path.exists() {
            s.before_write(&r.path);
            r.text().ok_or_else(|| "the revision is gone".to_string()).and_then(|t| diff::write_text(a, &r.path, &t))
        } else {
            let _ = r.path.parent().map(std::fs::create_dir_all);
            let exact = match (&r.source, s.db.get()) {
                (Source::Stored(id), Some(h)) => h.restore_deleted(&r.path, id).unwrap_or(false),
                _ => false,
            };
            if exact { Ok(()) } else { r.text().ok_or_else(|| "the revision is gone".to_string()).and_then(|t| std::fs::write(&r.path, t).map_err(|e| e.to_string())) }
        };
        match done {
            Ok(()) => {
                n += 1;
                last = name_of(&r.path);
                s.written(&r.path, "Reverted");
            }
            Err(e) => failed.push(format!("{}: {e}", r.path.display())),
        }
    }
    // The files are read in the background: saving now could truncate one while it is recorded.
    s.ready();
    a.save_all();
    a.refresh_tree_keep();
    if !failed.is_empty() {
        a.notice("Cannot revert", failed.join("\n"), 2, vec![]);
    } else {
        a.flash(if n == 1 { format!("{last} reverted") } else { format!("{n} files reverted") });
    }
}

impl History {
    fn new(kind: Kind, title: String, file: &Path) -> Self {
        let split = crate::state::get("history.split").and_then(|v| v.parse().ok()).unwrap_or(0.28f32).clamp(0.15, 0.6);
        Self {
            split: if matches!(kind, Kind::Commits) { 0.6 } else { split },
            kind,
            title,
            file: file.into(),
            rows: vec![],
            active: 0,
            extra: BTreeSet::new(),
            anchor: 0,
            scroll: 0.0,
            list: R::default(),
            area: R::default(),
            viewer: None,
            message: String::new(),
            keys: true,
            grab: None,
            reload: Rc::default(),
            done: false,
        }
    }

    fn load(&mut self, a: &mut App) {
        let root = a.project.clone().unwrap_or_default();
        if let Kind::Files { path, deleted, folder, revs } = &mut self.kind {
            (*revs, *deleted) = revisions(path);
            *folder = revs.iter().any(|r| !r.is_label() && r.path != *path) || path.is_dir();
            self.rows = revs
                .iter()
                .map(|r| Row {
                    icon: r.is_label(),
                    title: r.label.clone(),
                    path: (*folder && !r.is_label()).then(|| (relative(&root, &r.path), deleted.contains(&r.path))),
                    meta: if r.is_label() { time(r.ms) } else { format!("{} · {}", time(r.ms), size_text(r.size)) },
                    cells: Default::default(),
                    sides: None,
                })
                .collect();
        }
        self.active = self.active.min(self.rows.len().saturating_sub(1));
        self.extra.clear();
        self.show(a);
    }

    /// Per file, its newest revision before the label at `at`.
    fn before(revs: &[Rev], at: f64) -> Vec<&Rev> {
        let mut seen: HashMap<&Path, &Rev> = HashMap::new();
        for r in revs.iter().filter(|r| !r.is_label() && r.ms < at) {
            let e = seen.entry(&r.path).or_insert(r);
            if e.ms < r.ms {
                *e = r;
            }
        }
        let mut v: Vec<&Rev> = seen.into_values().collect();
        v.sort_by(|a, b| a.path.cmp(&b.path));
        v
    }

    /// Compares the selected revision with the current text, or two selected ones.
    fn show(&mut self, a: &mut App) {
        if let Some(mut v) = self.viewer.take() {
            v.flush(a);
        }
        self.message.clear();
        let Some(row) = self.rows.get(self.active) else {
            self.message = match &self.kind {
                Kind::Files { folder: true, .. } => "No local history for this folder yet",
                Kind::Files { .. } => "No local history for this path yet",
                _ => "No local history for these lines yet",
            }
            .into();
            return;
        };
        let mut editable = false;
        let mut file = self.file.clone();
        let sides = match &self.kind {
            Kind::Files { path, deleted, folder, revs } => {
                let one = |r: &Rev| DiffSide { title: r.title(), text: r.text().unwrap_or_default() };
                let r = &revs[self.active];
                let picked: Vec<&Rev> = self.extra.iter().chain([&self.active]).copied().collect::<BTreeSet<_>>().into_iter().map(|i| &revs[i]).filter(|r| !r.is_label()).collect();
                if !self.extra.is_empty() {
                    match picked[..] {
                        [new, .., old] if picked.iter().all(|r| r.path == new.path) => {
                            file = new.path.clone();
                            Some((one(old), one(new)))
                        }
                        _ => {
                            self.message = "Select revisions of one file to compare them".into();
                            None
                        }
                    }
                } else {
                    let at = if r.is_label() { Self::before(revs, r.ms) } else { vec![r] };
                    match at[..] {
                        [r] if !*folder || !revs[self.active].is_label() => {
                            file = r.path.clone();
                            let gone = deleted.contains(&r.path);
                            editable = !gone;
                            let now = if gone { DiffSide { title: "Deleted".into(), text: String::new() } } else { DiffSide { title: "Current".into(), text: diff::current_text(a, &r.path).unwrap_or_default() } };
                            Some((one(r), now))
                        }
                        _ => {
                            let n = at.len();
                            self.message = format!("Label '{}'", r.label);
                            if *folder && n > 0 {
                                self.message += &format!(" · {n} file{} recorded before it", if n == 1 { "" } else { "s" });
                            } else if !*folder {
                                self.message += &format!(" · nothing recorded for {} before it", name_of(path));
                            }
                            None
                        }
                    }
                }
            }
            _ => row.sides.clone(),
        };
        self.viewer = sides.and_then(|(left, right)| {
            let f = DiffRequest { path: file, left, right, right_editable: editable, revs: Default::default() };
            Viewer::new(a, DiffSet { title: String::new(), files: vec![f], selected: 0 }, false)
        });
    }

    fn revert(&mut self, a: &mut App) {
        let Kind::Files { path, folder, revs, .. } = &self.kind else { return };
        let Some(r) = revs.get(self.active) else { return };
        let (targets, question) = if r.is_label() {
            let all = Self::before(revs, r.ms);
            if !*folder && all.first().is_some_and(|r| r.label == DELETED) {
                return a.flash(format!("{} did not exist at label '{}'", name_of(path), r.label));
            }
            let v: Vec<Rev> = all.into_iter().filter(|r| r.label != DELETED).cloned().collect();
            if v.is_empty() {
                return a.flash("Nothing recorded before this label");
            }
            let q = if *folder { format!("Revert {} files under {} to label '{}'?", v.len(), name_of(path), r.label) } else { format!("Revert {} to label '{}'?", name_of(path), r.label) };
            (v, q)
        } else {
            (vec![r.clone()], format!("Revert {} to the revision from {} ({})?", name_of(&r.path), time(r.ms), r.label))
        };
        if let Some(v) = self.viewer.as_mut() {
            v.flush(a);
        }
        let reload = self.reload.clone();
        a.open_child_dialog(Box::new(ConfirmDialog::new("Revert", &question, "Revert", move |a| {
            restore(a, targets);
            reload.set(true);
        })));
    }

    fn row_h(&self) -> f32 {
        match &self.kind {
            Kind::Files { folder: true, .. } => 58.0,
            Kind::Commits => 24.0,
            _ => 44.0,
        }
    }

    fn select(&mut self, a: &mut App, i: usize, m: &Mods) {
        let several = matches!(self.kind, Kind::Files { .. });
        if several && m.shift {
            let (lo, hi) = (self.anchor.min(i), self.anchor.max(i));
            self.extra = (lo..=hi).filter(|&k| k != i).collect();
        } else if several && m.ctrl {
            self.anchor = i;
            if !self.extra.remove(&i) && self.active != i {
                self.extra.insert(self.active);
            }
        } else {
            self.anchor = i;
            self.extra.clear();
        }
        self.active = i;
        let (y, h) = (i as f32 * self.row_h(), self.row_h());
        self.scroll = self.scroll.clamp((y + h - self.list.h).max(0.0), y.max(0.0));
        self.show(a);
    }

    fn max_scroll(&self) -> f32 {
        (self.rows.len() as f32 * self.row_h() - self.list.h).max(0.0)
    }

    fn thumb(&self) -> f32 {
        (self.list.h * self.list.h / (self.rows.len() as f32 * self.row_h()).max(1.0)).max(24.0)
    }

    fn paint_list(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        a.gfx.fill(r, t.elev);
        let commits = matches!(self.kind, Kind::Commits);
        // Commit table: revision, date, author, message.
        let cols = [0.0, 90.0, 230.0, 400.0];
        let cell = |a: &App, i: usize, s: &str, y: f32, h: f32, c: u32| {
            let end = cols.get(i + 1).map_or(r.w - 24.0, |c| *c);
            a.gfx.text(s, R::new(r.x + 14.0 + cols[i], y, (end - cols[i] - 8.0).max(0.0), h), Font::Ui13, c, Align::Left);
        };
        if commits {
            for (i, s) in ["Revision", "Date", "Author", "Message"].iter().enumerate() {
                cell(a, i, s, r.y, HEAD, t.fg_muted);
            }
        } else {
            let head = if matches!(self.kind, Kind::Files { .. }) { "Revisions" } else { "Local History" };
            a.gfx.text(head, R::new(r.x + 12.0, r.y, r.w - 24.0, HEAD), Font::Ui13Bold, t.fg_strong, Align::Left);
            if let Kind::Files { deleted, revs, .. } = &self.kind {
                let now = revs.get(self.active);
                let gone = now.is_some_and(|r| !r.is_label() && deleted.contains(&r.path));
                a.ui_button(R::new(r.r() - 82.0, r.y + 5.0, 74.0, 26.0), if gone { "Restore" } else { "Revert" }, false, now.is_some() && self.extra.is_empty(), Hit::Dialog(REVERT));
            }
        }
        a.gfx.fill(R::new(r.x, r.y + HEAD - 1.0, r.w, 1.0), t.border_popup);
        self.list = R::new(r.x, r.y + HEAD, r.w, (r.h - HEAD).max(1.0));
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
        let (l, h) = (self.list, self.row_h());
        a.gfx.clip(l);
        let first = (self.scroll / h) as usize;
        for (i, row) in self.rows.iter().enumerate().skip(first).take((l.h / h) as usize + 2) {
            let y = l.y + i as f32 * h - self.scroll;
            let b = R::new(l.x + 4.0, y + 1.0, l.w - 16.0, h - 2.0);
            a.ui_row_bg(b, i == self.active || self.extra.contains(&i), self.keys, Hit::Dialog(ROW + i as u32));
            if commits {
                for (k, s) in row.cells.iter().enumerate() {
                    cell(a, k, s, y, h, if k == 3 { t.fg_strong } else { t.fg_secondary });
                }
                continue;
            }
            let mut x = b.x + 8.0;
            if row.icon {
                a.gfx.icon(icons::BOOKMARK, t.dark, x, y + 6.0, 14.0);
                x += 18.0;
            }
            a.gfx.text(&row.title, R::new(x, y + 4.0, b.r() - x - 6.0, 18.0), Font::Ui13, t.fg_strong, Align::Left);
            let mut y = y + 22.0;
            if let Some((p, gone)) = &row.path {
                let pr = R::new(b.x + 8.0, y, b.w - 14.0, 16.0);
                a.gfx.text(p, pr, Font::Ui12, t.fg_muted, Align::Left);
                if *gone {
                    a.gfx.fill(R::new(pr.x, y + 8.0, a.gfx.measure(p, Font::Ui12).min(pr.w), 1.0), t.fg_muted);
                }
                y += 16.0;
            }
            a.gfx.text(&row.meta, R::new(b.x + 8.0, y, b.w - 14.0, 16.0), Font::Ui12, t.fg_muted, Align::Left);
        }
        a.gfx.unclip();
        a.ui_vscroll(l, self.rows.len() as f32 * h, self.scroll, Some(Hit::Dialog(BAR)));
    }
}

impl Dialog for History {
    fn title(&self) -> String {
        self.title.clone()
    }
    fn size(&self) -> (f32, f32) {
        (1480.0, 920.0)
    }
    fn min_size(&self) -> (f32, f32) {
        (720.0, 360.0)
    }
    fn takes_tab(&self) -> bool {
        !self.keys && self.viewer.as_ref().is_some_and(|v| v.takes_tab())
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        self.viewer.as_ref()?.tip(id)
    }
    fn paint(&mut self, a: &mut App, b: R) {
        if self.reload.take() {
            self.load(a);
        }
        self.area = b;
        let below = matches!(self.kind, Kind::Commits);
        // The dialog leaves 12px above its content.
        let all = R::new(b.x + 1.0, b.y - 10.0, b.w - 2.0, b.h + 4.0);
        let (list, view, bar) = if below {
            let h = (all.h * self.split).round();
            (R::new(all.x, all.y + h + 1.0, all.w, all.h - h - 1.0), R::new(all.x, all.y, all.w, h), R::new(all.x, all.y + h, all.w, 1.0))
        } else {
            let w = (all.w * self.split).round().max(180.0);
            (R::new(all.x, all.y, w, all.h), R::new(all.x + w + 1.0, all.y, all.w - w - 1.0, all.h), R::new(all.x + w, all.y, 1.0, all.h))
        };
        self.paint_list(a, list);
        match self.viewer.as_mut() {
            // Its own margins are taken off again inside.
            Some(v) => v.paint(a, R::new(view.x - 1.0, view.y + 10.0, view.w + 2.0, view.h - 4.0)),
            None => a.ui_empty(view, &self.message, &[]),
        }
        a.gfx.fill(bar, a.theme.border_popup);
        a.push_hit(if below { R::new(bar.x, bar.y - 3.0, bar.w, 7.0) } else { R::new(bar.x - 3.0, bar.y, 7.0, bar.h) }, Hit::Dialog(SPLIT));
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        self.grab = None;
        match id {
            REVERT => self.revert(a),
            SPLIT => {}
            BAR => {
                let l = self.list;
                let thumb = self.thumb();
                let top = l.y + (l.h - thumb) * self.scroll / self.max_scroll().max(1.0);
                self.grab = Some(if (top..top + thumb).contains(&y) { y - top } else { thumb / 2.0 });
                self.drag(a, x, y);
            }
            i if i >= ROW => {
                self.keys = true;
                self.select(a, (i - ROW) as usize, &mods());
            }
            _ => {
                self.keys = false;
                if let Some(v) = self.viewer.as_mut() {
                    v.click(a, id, x, y, clicks);
                }
            }
        }
    }
    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        if id < REVERT && let Some(v) = self.viewer.as_mut() {
            v.context(a, id, x, y);
        }
    }
    fn action(&mut self, a: &mut App, id: u32) {
        if let Some(v) = self.viewer.as_mut() {
            v.action(a, id);
        }
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        if a.pressed == Some(Hit::Dialog(SPLIT)) {
            let b = self.area;
            if matches!(self.kind, Kind::Commits) {
                self.split = ((y - b.y) / b.h.max(1.0)).clamp(0.2, 0.8);
            } else {
                self.split = ((x - b.x) / b.w.max(1.0)).clamp(0.15, 0.6);
                crate::state::set("history.split", &format!("{:.3}", self.split));
            }
        } else if let Some(g) = self.grab {
            let l = self.list;
            self.scroll = ((y - g - l.y) / (l.h - self.thumb()).max(1.0)).clamp(0.0, 1.0) * self.max_scroll();
        } else if !self.keys && let Some(v) = self.viewer.as_mut() {
            v.drag(a, x, y);
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        let last = self.rows.len().saturating_sub(1);
        let page = (self.list.h / self.row_h()) as usize;
        if self.keys && !m.ctrl && !m.alt && !self.rows.is_empty() {
            let to = match VIRTUAL_KEY(vk) {
                VK_UP => self.active.saturating_sub(1),
                VK_DOWN => (self.active + 1).min(last),
                VK_PRIOR => self.active.saturating_sub(page),
                VK_NEXT => (self.active + page).min(last),
                VK_HOME => 0,
                VK_END => last,
                _ => return self.viewer.as_mut().is_some_and(|v| v.key(a, vk, m)),
            };
            self.select(a, to, m);
            return true;
        }
        self.viewer.as_mut().is_some_and(|v| v.key(a, vk, m))
    }
    fn char(&mut self, a: &mut App, ch: char) -> bool {
        !self.keys && self.viewer.as_mut().is_some_and(|v| v.char(a, ch))
    }
    fn wheel(&mut self, a: &mut App, x: f32, y: f32, lines: f32) {
        if self.list.contains(x, y) {
            self.scroll = (self.scroll + lines * 24.0).clamp(0.0, self.max_scroll());
        } else if let Some(v) = self.viewer.as_mut() {
            v.wheel(a, x, y, lines);
        }
    }
    fn split_cursor(&self, id: u32) -> bool {
        id == SPLIT && !matches!(self.kind, Kind::Commits) || self.viewer.as_ref().is_some_and(|v| v.split_cursor(id))
    }
    fn text_cursor(&self, id: u32) -> bool {
        self.viewer.as_ref().is_some_and(|v| v.text_cursor(id))
    }
    fn flush(&mut self, a: &mut App) {
        if let Some(v) = self.viewer.as_mut() {
            v.flush(a);
        }
    }
    fn done(&self) -> bool {
        self.done || self.viewer.as_ref().is_some_and(|v| v.done())
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[cfg(test)]
#[path = "local_history_tests.rs"]
mod tests;
