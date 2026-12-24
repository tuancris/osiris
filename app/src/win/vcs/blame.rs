//! Annotate with Git Blame, after OpenIDEA's `blame.ts`, `BlamePopup.tsx` and `inlineBlame.ts`:
//! the date and author of every line left of the line numbers, a card with the commit on hover,
//! and the last change of the caret's line after its text.

use super::{git, log::LogView, ops, repo, revisions};
use crate::icons;
use crate::win::{
    actions::gaps::set_global,
    app::{App, Hit, OpenDoc, Tool},
    diff::{DiffRequest, DiffSet, DiffSide, Rev, open_over},
    gfx::{Align, Font, Gfx, R},
    hover::MouseHover,
    menu::{Action, MenuItem},
};
use ide_core::workflow_settings::GitAnnotateMovement as Movement;
use ide_vcs::BlameLine;
use ropey::Rope;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

/// Larger files are neither annotated nor blamed.
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_LINES: usize = 50_000;
const NONE: u32 = u32::MAX;
const LOCAL: &str = "You, now · Uncommitted changes";
/// `MouseHover::pos` of a commit card: no char of a document has it.
pub const CARD: usize = usize::MAX;
/// `--project-color-5, 7, 4, 8, 6, 1, 2, 9, 3`: oldest to newest commit.
const PALETTE: [(u32, u32); 9] = [
    (0x3574f0, 0x7a64f0),
    (0x955ae0, 0xa84de0),
    (0x3b92b8, 0x6183ec),
    (0x24a394, 0x279ccd),
    (0xc84d8f, 0xa956cf),
    (0xe08855, 0xe9806f),
    (0xb08b14, 0xbb7f19),
    (0x5fad65, 0x3d968b),
    (0xa1a359, 0x87aa59),
];

const DATE: usize = 1;
const COLUMNS: [&str; 3] = ["Revision", "Date", "Author"];
const NAMES: [&str; 4] = ["Initials", "Last Name", "First Name", "Full Name"];
const COLORS: [&str; 3] = ["Author", "Order", "Hide"];

// Ids of the annotations menu (`Action::Blame`).
pub const CLOSE: u32 = 0;
const SHOW_DIFF: u32 = 1;
const COPY: u32 = 2;
pub const IN_LOG: u32 = 3;
const IGNORE: u32 = 4;
const AT_REVISION: u32 = 5;
const REVISION: u32 = 6;
const PREVIOUS: u32 = 7;
const COLUMN: u32 = 10;
const COLOR: u32 = 20;
const NAME: u32 = 30;
const WHITESPACE: u32 = 40;
const MOVE_IN: u32 = 41;
const MOVE_ACROSS: u32 = 42;

thread_local! {
    /// Raised when the repository or the annotate options changed: every blame is stale then.
    static GEN: Cell<u64> = const { Cell::new(1) };
    static BUSY: Cell<bool> = const { Cell::new(false) };
    /// Files without a blame (not tracked, no repository) until the next change.
    static SKIP: RefCell<HashMap<PathBuf, u64>> = RefCell::new(HashMap::new());
    static CARDS: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
    /// The commit a context menu was opened on.
    static MENU: RefCell<Option<Commit>> = const { RefCell::new(None) };
}

#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub id: String,
    pub author: String,
    pub time_ms: f64,
    pub summary: String,
    /// The file as that commit knew it.
    pub file: PathBuf,
    /// The line there, 0-based.
    pub line: u32,
}

/// The blame of an open file.
pub struct Blame {
    /// The annotations are in the gutter; otherwise the data serves the inline blame.
    pub shown: bool,
    commits: Vec<Commit>,
    /// Commit and original line of each line, `NONE` for uncommitted ones.
    rows: Vec<(u32, u32)>,
    /// The text `rows` belongs to and the document versions it was mapped to and blamed at.
    text: Rope,
    version: u64,
    blamed: u64,
    generation: u64,
    current: Option<String>,
    look: Look,
}

/// What the gutter shows, for one theme and set of options.
#[derive(Default)]
struct Look {
    key: Option<(bool, u32, u32, u32)>,
    labels: Vec<[String; 3]>,
    tints: Vec<u32>,
    widths: [f32; 3],
}

impl Blame {
    fn new(lines: Vec<BlameLine>, path: &Path, text: Rope, version: u64) -> Self {
        let mut index: HashMap<(String, PathBuf), u32> = HashMap::new();
        let mut commits: Vec<Commit> = vec![];
        let rows = lines
            .into_iter()
            .map(|l| {
                if l.commit.bytes().all(|b| b == b'0') {
                    return (NONE, 0);
                }
                let file = l.origin_path.map_or_else(|| path.to_path_buf(), |p| p.0);
                let i = *index.entry((l.commit.clone(), file.clone())).or_insert_with(|| {
                    commits.push(Commit { id: l.commit, author: l.author, time_ms: l.time_ms, summary: l.summary, file, line: 0 });
                    commits.len() as u32 - 1
                });
                (i, l.origin_line.unwrap_or(0))
            })
            .collect();
        Self { shown: false, commits, rows, text, version, blamed: version, generation: 0, current: None, look: Look::default() }
    }

    /// Moves the rows along with an edit until the text is blamed again.
    pub fn follow(&mut self, now: &Rope, version: u64) {
        if self.version == version {
            return;
        }
        let (a, b) = (self.text.len_lines(), now.len_lines());
        let most = a.min(b);
        let head = (0..most).take_while(|&i| self.text.line(i) == now.line(i)).count();
        let tail = (0..most - head).take_while(|&i| self.text.line(a - 1 - i) == now.line(b - 1 - i)).count();
        self.rows.resize(a, (NONE, 0));
        let mut rows = self.rows[..head].to_vec();
        rows.resize(b - tail, (NONE, 0));
        rows.extend(&self.rows[a - tail..]);
        (self.rows, self.text, self.version) = (rows, now.clone(), version);
    }

    pub fn commit(&self, line: usize) -> Option<Commit> {
        let &(i, origin) = self.rows.get(line)?;
        self.commits.get(i as usize).map(|c| Commit { line: origin, ..c.clone() })
    }

    /// The author of a committed line and when.
    pub fn author(&self, line: usize) -> Option<(&str, f64)> {
        self.commits.get(self.rows.get(line)?.0 as usize).map(|c| (c.author.as_str(), c.time_ms))
    }

    /// The document version and Git state this blame is of.
    pub fn stamp(&self) -> (u64, u64) {
        (self.blamed, self.generation)
    }

    pub fn arrange(&mut self, gfx: &Gfx, dark: bool) {
        let key = (dark, columns(), names(), colors());
        if self.look.key == Some(key) {
            return;
        }
        let labels: Vec<[String; 3]> = self.commits.iter().map(|c| [c.id.chars().take(8).collect(), day(c.time_ms), short_name(&c.author, names())]).collect();
        let mut widths = [0f32; 3];
        for (c, l) in self.commits.iter().zip(&labels) {
            let font = if Some(&c.id) == self.current.as_ref() { Font::Ui13Bold } else { Font::Ui13 };
            for (i, w) in widths.iter_mut().enumerate().filter(|(i, _)| columns() & 1 << i != 0) {
                *w = w.max(gfx.measure(&l[i], font).ceil() + 2.0);
            }
        }
        widths[2] = widths[2].min(180.0);
        self.look = Look { key: Some(key), labels, tints: tints(&self.commits, colors(), dark), widths };
    }

    pub fn width(&self) -> f32 {
        let shown = self.look.widths.iter().filter(|w| **w > 0.0);
        let n = shown.clone().count();
        if n == 0 { 12.0 } else { shown.sum::<f32>() + (n - 1) as f32 * 4.0 + 13.0 }
    }
}

fn option(key: &str, default: u32) -> u32 {
    crate::state::get(key).and_then(|v| v.parse().ok()).unwrap_or(default)
}
/// Bit per column: revision, date, author.
fn columns() -> u32 {
    let c = option("annotate.columns", 0b110) & 0b111;
    if c == 0 { 0b110 } else { c }
}
fn names() -> u32 {
    option("annotate.names", 1).min(3)
}
fn colors() -> u32 {
    option("annotate.colors", 1).min(2)
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| ((a >> s & 0xff) as f32 * (1.0 - t) + (b >> s & 0xff) as f32 * t).round() as u32;
    ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// Background of each commit as RGBA: by age (`Order`), by author, or none.
fn tints(commits: &[Commit], mode: u32, dark: bool) -> Vec<u32> {
    let hue = |i: usize| if dark { PALETTE[i % 9].0 } else { PALETTE[i % 9].1 };
    // 40% over the gutter.
    let rgba = |c: u32| c << 8 | 0x66;
    match mode {
        0 => {
            let mut authors: Vec<&str> = commits.iter().map(|c| c.author.as_str()).collect();
            authors.sort_unstable();
            authors.dedup();
            commits.iter().map(|c| rgba(hue(authors.binary_search(&c.author.as_str()).unwrap_or(0)))).collect()
        }
        1 => {
            let mut order: Vec<(f64, &str)> = commits.iter().map(|c| (c.time_ms, c.id.as_str())).collect();
            order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(b.1)));
            order.dedup();
            let last = order.len().saturating_sub(1);
            let of: HashMap<&str, u32> = order
                .iter()
                .enumerate()
                .map(|(i, (_, id))| {
                    let at = if last == 0 { 8.0 } else { i as f32 / last as f32 * 8.0 };
                    let k = at as usize;
                    (*id, rgba(if k >= 8 { hue(8) } else { mix(hue(k), hue(k + 1), at.fract()) }))
                })
                .collect();
            commits.iter().map(|c| of[c.id.as_str()]).collect()
        }
        _ => vec![0; commits.len()],
    }
}

/// The author as Annotate › Options › Names asks.
fn short_name(author: &str, mode: u32) -> String {
    let split = |c: char| c.is_whitespace() || ".,<>()\":_-".contains(c);
    let name = author.split_whitespace().collect::<Vec<_>>().join(" ");
    let (name, email) = match name.split_once('@') {
        Some((user, _)) if mode != 3 && !user.is_empty() && !name.contains(' ') => (user.replace(split, " "), true),
        _ => (name, false),
    };
    if mode == 3 || name.trim().is_empty() {
        return if name.trim().is_empty() { author.trim().into() } else { name };
    }
    let mut words = name.split_whitespace();
    let word = match mode {
        0 => return name.split(split).filter_map(|w| w.chars().next()).flat_map(char::to_uppercase).collect(),
        1 => words.next_back(),
        _ => words.next(),
    }
    .unwrap_or_default();
    let mut c = word.chars();
    match c.next().filter(|_| email) {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => word.into(),
    }
}

// ------------------------------------------------------------------ dates

fn zoned(ms: f64) -> Option<jiff::Zoned> {
    Some(jiff::Timestamp::from_millisecond(ms as i64).ok()?.to_zoned(jiff::tz::TimeZone::system()))
}

fn date(t: &jiff::Zoned) -> String {
    let o = &crate::state::options().general.date_format;
    if !o.override_system {
        return t.strftime("%Y-%m-%d").to_string();
    }
    let (mut out, mut rest) = (String::new(), o.pattern.as_str());
    while let Some(c) = rest.chars().next() {
        let tokens = [("yyyy", "%Y"), ("yy", "%y"), ("MMMM", "%B"), ("MMM", "%b"), ("MM", "%m"), ("M", "%-m"), ("dd", "%d"), ("d", "%-d")];
        if let Some((k, f)) = tokens.iter().find(|(k, _)| rest.starts_with(k)) {
            out.push_str(&t.strftime(*f).to_string());
            rest = &rest[k.len()..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// "Today" and "Yesterday" when Settings asks for pretty dates.
fn relative(t: &jiff::Zoned) -> Option<&'static str> {
    if !crate::state::options().general.date_format.pretty {
        return None;
    }
    let today = jiff::Zoned::now().date();
    if t.date() == today {
        Some("Today")
    } else {
        (today.yesterday().ok() == Some(t.date())).then_some("Yesterday")
    }
}

/// The day of a time, for the annotations.
pub fn day(ms: f64) -> String {
    zoned(ms).map(|t| relative(&t).map_or_else(|| date(&t), str::to_owned)).unwrap_or_default()
}

/// A time for lists: "5 min ago", "Today 10:42", else date and time.
pub fn time(ms: f64) -> String {
    let Some(t) = zoned(ms) else { return String::new() };
    let o = &crate::state::options().general.date_format;
    let minutes = (jiff::Timestamp::now().as_millisecond() - ms as i64).div_euclid(60_000);
    if o.pretty && (0..60).contains(&minutes) {
        return if minutes == 0 { "Moments ago".into() } else { format!("{minutes} min ago") };
    }
    let clock = t.strftime(if o.override_system && !o.use24_hour { "%-I:%M %p" } else { "%H:%M" });
    format!("{} {clock}", relative(&t).map_or_else(|| date(&t), str::to_owned))
}

fn ago(ms: f64) -> String {
    let s = (jiff::Timestamp::now().as_millisecond() as f64 - ms).max(0.0) / 1000.0;
    for (name, size) in [("year", 365.0 * 86400.0), ("month", 30.0 * 86400.0), ("day", 86400.0), ("hour", 3600.0), ("minute", 60.0)] {
        if s >= size {
            let n = (s / size) as u32;
            return format!("{n} {name}{} ago", if n == 1 { "" } else { "s" });
        }
    }
    "now".into()
}

// ------------------------------------------------------------------ loading

/// The repository changed (commit, checkout, pull…) or how it is annotated.
pub fn stale() {
    GEN.with(|g| g.set(g.get() + 1));
}

/// Changes whenever loaded blames are out of date.
pub fn generation() -> u64 {
    GEN.with(Cell::get)
}

/// The blame of `text`, the file at `rev` (or the working copy), and its last commit there.
fn blame_now(path: &Path, text: &str, rev: Option<&str>) -> Result<(Vec<BlameLine>, Option<String>), String> {
    let e = |e: ide_core::IdeError| e.to_string();
    // The folder of an old name may be gone.
    let dir = path.ancestors().skip(1).find(|d| d.is_dir()).ok_or("No folder")?;
    let repo = ide_vcs::Repo::discover(dir).map_err(e)?.ok_or("The file is not in a Git repository")?;
    let lines = repo.blame_with_options(path, Some(text), rev, encoding_rs::UTF_8.into(), OPTIONS.lock().unwrap().0).map_err(e)?;
    let name = path.strip_prefix(dir).unwrap_or(path).to_string_lossy().replace('\\', "/");
    let current = git::git(dir, &["log", "-1", "--format=%H", rev.unwrap_or("HEAD"), "--", &format!("./{name}")]).ok().map(|s| s.trim().to_owned());
    Ok((lines, current.filter(|s| !s.is_empty())))
}

/// The annotate options for the worker: settings live on the UI thread.
static OPTIONS: std::sync::Mutex<Snapshot> = std::sync::Mutex::new(Snapshot(ide_core::workflow_settings::GitAnnotateSettings { ignore_whitespace: true, movement: Movement::None }));
struct Snapshot(ide_core::workflow_settings::GitAnnotateSettings);

fn fits(d: &OpenDoc) -> bool {
    d.page.is_none() && d.doc.rope.len_bytes() <= MAX_BYTES && d.doc.line_count() <= MAX_LINES
}

/// Before the editor paints: keeps the active file's blame up to date, off the UI thread.
pub fn sync(a: &mut App) {
    let dark = a.theme.dark;
    let generation = GEN.with(Cell::get);
    let inline = a.branch.is_some() && crate::state::options().vcs.git.inline_blame;
    let vision = a.branch.is_some();
    let Some(d) = a.docs.get_mut(a.active) else { return };
    let inline = inline || vision && crate::win::code_vision::wants_blame(d.doc.path.as_deref());
    let (version, big) = (d.doc.version, !fits(d));
    let mut wanted = inline;
    let mut fresh = false;
    if let Some(b) = &mut d.blame {
        if big {
            d.blame = None;
            return;
        }
        wanted |= b.shown;
        fresh = b.blamed == version && b.generation == generation;
        b.follow(&d.doc.rope, version);
        if b.shown {
            b.arrange(&a.gfx, dark);
        }
        if !wanted {
            d.blame = None;
        }
    }
    let Some(path) = d.doc.path.clone().filter(|_| wanted && !fresh && !big && !BUSY.with(Cell::get)) else { return };
    if SKIP.with(|s| s.borrow().get(&path) == Some(&generation)) {
        return;
    }
    BUSY.with(|b| b.set(true));
    // Once typing (or moving through files) pauses.
    let wait = if cfg!(test) { 1 } else if d.blame.is_some() { 800 } else { 300 };
    ops::run(a, move || std::thread::sleep(Duration::from_millis(wait)), move |a, _| {
        BUSY.with(|b| b.set(false));
        if a.doc().is_some_and(|d| d.doc.path.as_ref() == Some(&path) && d.doc.version == version) {
            load(a, path, false);
        }
    });
}

fn load(a: &mut App, path: PathBuf, show: bool) {
    let Some(d) = a.docs.iter().find(|d| d.doc.path.as_ref() == Some(&path)) else { return };
    let (text, version, generation) = (d.doc.rope.clone(), d.doc.version, GEN.with(Cell::get));
    OPTIONS.lock().unwrap().0 = crate::state::options().vcs.git.annotate;
    BUSY.with(|b| b.set(true));
    let (p, t) = (path.clone(), text.clone());
    // Freed even when the project closes before the answer.
    let project = a.project.clone();
    ops::run_always(a, move || blame_now(&p, &t.to_string(), None), move |a, r| {
        BUSY.with(|b| b.set(false));
        if a.project != project {
            return;
        }
        let Some(i) = a.docs.iter().position(|d| d.doc.path.as_ref() == Some(&path)) else { return };
        if show {
            // "Annotating…"
            a.status = None;
        }
        let skip = || SKIP.with(|s| s.borrow_mut().insert(path.clone(), generation));
        match r {
            Err(e) => {
                skip();
                if show {
                    a.notice("Cannot annotate", e, 2, vec![]);
                }
            }
            Ok((lines, _)) if lines.iter().all(|l| l.commit.bytes().all(|b| b == b'0')) => {
                skip();
                let d = &mut a.docs[i];
                if d.blame.as_ref().is_some_and(|b| !b.shown) {
                    d.blame = None;
                }
                if show {
                    a.notice("Nothing to annotate", "The file has no committed history in Git.", 0, vec![]);
                }
            }
            Ok((lines, current)) => {
                let mut b = Blame::new(lines, &path, text, version);
                let d = &mut a.docs[i];
                b.shown = show || d.blame.as_ref().is_some_and(|b| b.shown);
                (b.generation, b.current) = (generation, current);
                b.follow(&d.doc.rope, d.doc.version);
                b.arrange(&a.gfx, a.theme.dark);
                d.blame = Some(Box::new(b));
            }
        }
    });
}

/// The blame of `text`, which is `rev`, for a diff or a lookup.
pub fn load_rev(a: &App, rev: Rev, text: Rope, version: u64, done: impl FnOnce(&mut App, Result<Blame, String>) + 'static) {
    OPTIONS.lock().unwrap().0 = crate::state::options().vcs.git.annotate;
    let (p, t) = (rev.path.clone(), text.clone());
    ops::run(a, move || blame_now(&p, &t.to_string(), rev.id.as_deref()), move |a, r| {
        let r = match r {
            Ok((lines, _)) if lines.iter().all(|l| l.commit.bytes().all(|b| b == b'0')) => Err("The file has no committed history in Git.".into()),
            Ok((lines, current)) => {
                let mut b = Blame::new(lines, &rev.path, text, version);
                (b.shown, b.current) = (true, current);
                Ok(b)
            }
            Err(e) => Err(e),
        };
        done(a, r)
    });
}

/// Annotate with Git Blame: on, or off again.
pub fn toggle(a: &mut App) {
    let Some(d) = a.doc_mut() else { return };
    if let Some(b) = d.blame.as_mut().filter(|b| b.shown) {
        b.shown = false;
        a.mouse_hover = None;
        return;
    }
    let ok = fits(d);
    let Some(path) = d.doc.path.clone() else { return };
    if !ok {
        return a.flash("Annotations are limited to files of 2 MB and 50,000 lines");
    }
    let (version, generation) = (d.doc.version, GEN.with(Cell::get));
    if let Some(b) = d.blame.as_mut().filter(|b| b.blamed == version && b.generation == generation) {
        b.shown = true;
        return;
    }
    a.flash("Annotating…");
    load(a, path, true);
}

/// Annotate from the project tree: opens the file with its annotations.
pub fn annotate_file(a: &mut App, path: &Path) {
    a.open_file(path);
    if a.doc().is_some_and(|d| d.doc.path.as_deref() == Some(path) && !d.blame.as_ref().is_some_and(|b| b.shown)) {
        toggle(a);
    }
}

// ------------------------------------------------------------------ gutter

/// Width of the annotations left of the line numbers.
pub fn width(d: &OpenDoc) -> f32 {
    d.blame.as_ref().filter(|b| b.shown).map_or(0.0, |b| b.width())
}

/// The annotation of `line` in the row at (`x`, `y`). `hot` is the commit under the pointer.
pub fn paint_row(a: &App, b: &Blame, line: usize, x: f32, y: f32, hot: Option<&str>) {
    let (w, h, t) = (b.width() - 1.0, a.gfx.line_h, a.theme);
    let Some(c) = b.rows.get(line).and_then(|r| b.commits.get(r.0 as usize)) else { return };
    let i = b.rows[line].0 as usize;
    let (Some(labels), Some(&tint)) = (b.look.labels.get(i), b.look.tints.get(i)) else { return };
    let r = R::new(x, y, w, h);
    if tint != 0 {
        a.gfx.fill(r, tint);
    }
    let same = hot == Some(c.id.as_str());
    if same {
        a.gfx.fill(r, (t.fg_strong & 0xffff_ff00) | 0x1a);
    }
    let last = b.current.as_deref() == Some(c.id.as_str());
    let (font, color) = (if last { Font::Ui13Bold } else { Font::Ui13 }, if same || last { t.fg_strong } else { t.fg_secondary });
    let mut x = x + 4.0;
    for (label, w) in labels.iter().zip(b.look.widths).filter(|(_, w)| *w > 0.0) {
        a.gfx.text(label, R::new(x, y, w, h), font, color, Align::Left);
        x += w + 4.0;
    }
}

/// The line under a point of the annotations.
fn line_at(a: &App, x: f32, y: f32) -> Option<usize> {
    let d = a.doc()?;
    let r = a.editor_rect;
    if a.hit_at(x, y) != Some(Hit::Gutter) || x >= r.x + width(d) || y < r.y {
        return None;
    }
    let row = ((y - r.y) / a.gfx.line_h + d.doc.scroll_line).max(0.0) as usize;
    // Below the last line there is nothing to point at.
    if row >= d.doc.row_count() { None } else { a.pos_at(a.text_x, y).map(|p| d.doc.rope.char_to_line(p)) }
}

/// The commit to highlight: the one under the pointer.
pub fn hot(a: &App) -> Option<String> {
    let line = line_at(a, a.mouse.0, a.mouse.1)?;
    a.doc()?.blame.as_ref()?.commit(line).map(|c| c.id)
}

/// A press on the annotations opens the commit in the log.
pub fn press(a: &mut App, x: f32, y: f32) -> bool {
    let Some(line) = line_at(a, x, y) else { return false };
    if let Some(c) = a.doc().and_then(|d| d.blame.as_ref()?.commit(line)) {
        show_commit(a, &c);
    }
    true
}

pub fn context(a: &mut App, x: f32, y: f32) -> bool {
    let Some(line) = line_at(a, x, y) else { return false };
    let c = a.doc().and_then(|d| d.blame.as_ref()?.commit(line));
    let v = menu(c.is_some(), Action::Blame);
    MENU.with(|s| *s.borrow_mut() = c);
    a.mouse_hover = None;
    a.open_menu(v, x, y);
    true
}

/// The menu of the annotations, on a committed line or beside them.
pub fn menu(commit: bool, make: impl Fn(u32) -> Action) -> Vec<MenuItem> {
    let m = |label: &str, id: u32| MenuItem::new(label, make(id));
    let mut v = vec![m("Close Annotations", CLOSE)];
    if commit {
        v.extend([
            m("Show Diff", SHOW_DIFF).icon(icons::DIFF),
            m("Copy Revision Number", COPY).icon(icons::COPY),
            MenuItem::sep(),
            m("Annotate at Revision…", AT_REVISION),
            m("Annotate Revision", REVISION),
            m("Annotate Previous Revision", PREVIOUS),
            m("Show Commit in Git Log", IN_LOG),
            m("Ignore This Commit", IGNORE),
        ]);
    }
    let bits = columns();
    let pick = |labels: &[&str], base: u32, now: u32| labels.iter().enumerate().map(|(i, l)| m(l, base + i as u32).checked(i as u32 == now)).collect::<Vec<_>>();
    // Date first, as in IDEA; the last visible column stays.
    let mut options: Vec<MenuItem> = [DATE, 2, 0].iter().map(|&i| m(COLUMNS[i], COLUMN + i as u32).checked(bits & 1 << i != 0).enabled(bits != 1 << i)).collect();
    let g = crate::state::options().vcs.git.annotate;
    options.extend([
        MenuItem::sub("Colors", pick(&COLORS, COLOR, colors())),
        MenuItem::sub("Names", pick(&NAMES, NAME, names())),
        MenuItem::sep(),
        m("Ignore Whitespaces", WHITESPACE).checked(g.ignore_whitespace),
        m("Detect Movements Within File", MOVE_IN).checked(g.movement != Movement::None),
        m("Detect Movements Across Files", MOVE_ACROSS).checked(g.movement == Movement::AcrossFiles),
    ]);
    v.push(MenuItem::sub("Options", options));
    v
}

pub fn action(a: &mut App, id: u32) {
    if id == CLOSE {
        if let Some(b) = a.doc_mut().and_then(|d| d.blame.as_mut()) {
            b.shown = false;
        }
        return;
    }
    let c = MENU.with(|s| s.borrow().clone());
    if let Some(path) = a.doc().and_then(|d| d.doc.path.clone()) {
        run(a, id, c, &path);
    }
}

/// Runs a menu entry for a line of `path` that `c` changed.
pub fn run(a: &mut App, id: u32, c: Option<Commit>, path: &Path) {
    let set = |k: &str, v: u32| crate::state::set(k, &v.to_string());
    match id {
        AT_REVISION => revisions::choose(a, path, true),
        REVISION => {
            if let Some(c) = c {
                revisions::with_worktree(a, path, Rev { id: Some(c.id), path: c.file }, true, Some(c.line as usize));
            }
        }
        PREVIOUS => {
            if let Some(c) = c {
                revisions::previous(a, &c.file, &c.id, c.line as usize);
            }
        }
        SHOW_DIFF => {
            if let Some(c) = c {
                show_diff(a, c);
            }
        }
        COPY => {
            if let Some(c) = c {
                crate::win::sys::clipboard_set(a.hwnd, &c.id);
                a.flash("Revision number copied");
            }
        }
        IN_LOG => {
            if let Some(c) = c {
                show_commit(a, &c);
            }
        }
        IGNORE => {
            let Some((c, dir)) = c.zip(path.ancestors().skip(1).find(|d| d.is_dir()).map(Path::to_path_buf)) else { return };
            let work = move || {
                let repo = ide_vcs::Repo::discover(&dir).map_err(|e| e.to_string())?.ok_or("No Git repository")?;
                repo.ignore_blame_revision(&c.id).map_err(|e| e.to_string())
            };
            ops::run(a, work, |a, r: Result<(), String>| match r {
                Ok(()) => stale(),
                Err(e) => a.notice("Cannot ignore the commit", e, 2, vec![]),
            });
        }
        i if (COLUMN..COLUMN + 3).contains(&i) => {
            let bits = columns() ^ 1 << (i - COLUMN);
            if bits != 0 {
                set("annotate.columns", bits);
            }
        }
        i if (COLOR..COLOR + 3).contains(&i) => set("annotate.colors", i - COLOR),
        i if (NAME..NAME + 4).contains(&i) => set("annotate.names", i - NAME),
        WHITESPACE => {
            let on = !crate::state::options().vcs.git.annotate.ignore_whitespace;
            set_global(a, "vcs.git.annotate.ignoreWhitespace", on.into(), |o| o.vcs.git.annotate.ignore_whitespace = on);
            stale();
        }
        MOVE_IN | MOVE_ACROSS => {
            let now = crate::state::options().vcs.git.annotate.movement;
            let (next, name) = match (id, now) {
                (MOVE_IN, Movement::None) | (MOVE_ACROSS, Movement::AcrossFiles) => (Movement::WithinFile, "withinFile"),
                (MOVE_IN, _) => (Movement::None, "none"),
                _ => (Movement::AcrossFiles, "acrossFiles"),
            };
            set_global(a, "vcs.git.annotate.movement", name.into(), |o| o.vcs.git.annotate.movement = next);
            stale();
        }
        _ => {}
    }
}

/// The repository holding `path` and the path inside it, with `/`.
pub fn locate(a: &App, path: &Path) -> Option<(PathBuf, String)> {
    let known = repo::roots(a).into_iter().map(|r| r.0).filter(|r| path.starts_with(r)).max_by_key(|r| r.components().count());
    let root = known.or_else(|| path.ancestors().skip(1).find(|d| d.join(".git").exists()).map(Path::to_path_buf))?;
    let rel = path.strip_prefix(&root).ok()?.to_string_lossy().replace('\\', "/");
    Some((root, rel))
}

pub fn show_commit(a: &mut App, c: &Commit) {
    a.mouse_hover = None;
    let Some((root, rel)) = locate(a, &c.file) else { return a.flash("The file is not in a Git repository") };
    let id = c.id.clone();
    open_log(a, move |v, a| v.show_commit(a, &root, &id, Some(rel)));
}

fn open_log(a: &mut App, f: impl FnOnce(&mut LogView, &mut App)) {
    if a.bottom_tool != Some(Tool::Git) {
        a.show_tool(Tool::Git);
    }
    a.panel::<LogView, _>(Tool::Git, f);
}

/// Git › Show History: the log of one file or folder.
pub fn show_history(a: &mut App, path: &Path) {
    let Some((root, rel)) = locate(a, path) else { return a.flash("The file is not in a Git repository") };
    let file = !path.is_dir();
    open_log(a, move |v, a| v.show_path(a, &root, rel, file));
}

fn show_diff(a: &mut App, c: Commit) {
    let Some((root, rel)) = locate(a, &c.file) else { return };
    let line = c.line as usize;
    let work = move || {
        let mut b = git::blobs(&root, &[format!("{}^:{rel}", c.id), format!("{}:{rel}", c.id)])?.into_iter();
        let mut side = || super::cmds::text_of(b.next().flatten()).ok_or_else(|| "The file is binary".to_string());
        let short: String = c.id.chars().take(8).collect();
        let (left, right) = (DiffSide { title: format!("{short}^"), text: side()? }, DiffSide { title: short, text: side()? });
        let revs = [Rev::at(&format!("{}^", c.id), &c.file), Rev::at(&c.id, &c.file)];
        Ok(DiffRequest { path: c.file, left, right, right_editable: false, revs })
    };
    ops::run(a, work, move |a, r: git::Res<DiffRequest>| match r {
        Ok(f) => open_over(a, DiffSet { title: "Diff".into(), files: vec![f], selected: 0 }, Some((1, line)), false),
        Err(e) => a.notice("Cannot compare", e, 2, vec![]),
    });
}

// ------------------------------------------------------------------ commit card

/// The commit under the pointer as a hover target: its annotation or the inline blame.
pub fn target(a: &App, x: f32, y: f32) -> Option<MouseHover> {
    if a.menu.is_some() || a.dialog.is_some() || a.popup.is_some() {
        return None;
    }
    let line = if a.hit_at(x, y) == Some(Hit::InlineBlame) { a.doc().map(|d| d.doc.line_col(d.doc.caret).0)? } else { line_at(a, x, y)? };
    let d = a.doc()?;
    let c = d.blame.as_ref()?.commit(line)?;
    // Beside the annotations, as their popup opens.
    let left = if x < a.text_x { a.editor_rect.x + width(d) + 20.0 } else { x };
    Some(MouseHover { path: d.doc.path.clone()?, range: (line, CARD), pos: CARD, expr: c.id, at: (left, y), md: None, diags: vec![], fixes: vec![], sent: false, card: None })
}

/// Text as Markdown shows it unchanged: no list or heading marks, line breaks kept.
fn verbatim(s: &str) -> String {
    s.lines().map(|l| if l.trim().is_empty() { "\n".into() } else { format!("\u{200b}{}  \n", l.trim_end()) }).collect()
}

fn card(id: &str, show: &str) -> String {
    let mut p = show.splitn(4, '\u{1f}');
    let mut next = || p.next().unwrap_or_default().trim();
    let (author, email, ms, message) = (next(), next(), next().parse::<f64>().unwrap_or(0.0) * 1000.0, next());
    let (subject, body) = message.split_once('\n').unwrap_or((message, ""));
    let mail = if email.is_empty() { String::new() } else { format!(" <{email}>") };
    let subject = if subject.is_empty() { String::new() } else { format!("**{}**\n\n", subject.replace("**", "*")) };
    format!("commit [{id}](commit:{id})  \nAuthor: {author}{mail}  \nDate: {}\n\n{subject}{}", time(ms), verbatim(body.trim()))
}

/// The pointer rested on a commit: fill the card in.
pub fn fire(a: &mut App) {
    let Some(h) = a.mouse_hover.as_mut() else { return };
    let (id, path) = (h.expr.clone(), h.path.clone());
    if let Some(md) = CARDS.with(|c| c.borrow().get(&id).cloned()) {
        h.md = Some(md);
        return;
    }
    let Some(dir) = path.parent().map(Path::to_path_buf) else { return };
    let rev = id.clone();
    ops::run(a, move || git::git(&dir, &["show", "-s", "--format=%an%x1f%ae%x1f%at%x1f%B", &rev]), move |a, r| {
        let Ok(s) = r else { return };
        let md = card(&id, &s);
        CARDS.with(|c| {
            let mut c = c.borrow_mut();
            if c.len() > 200 {
                c.clear();
            }
            c.insert(id.clone(), md.clone());
        });
        if let Some(h) = a.mouse_hover.as_mut().filter(|h| h.pos == CARD && h.expr == id) {
            h.md = Some(md);
        }
    });
}

/// `commit:<id>` in the card.
pub fn follow_link(a: &mut App, url: &str) -> bool {
    let Some(id) = url.strip_prefix("commit:") else { return false };
    let c = a.doc().and_then(|d| d.blame.as_ref()?.commits.iter().find(|c| c.id == id).cloned());
    if let Some(c) = c {
        show_commit(a, &c);
    }
    true
}

// ------------------------------------------------------------------ inline blame

/// The text after the caret's line: who changed it last, when and why.
pub fn inline(d: &OpenDoc) -> Option<String> {
    let o = crate::state::options();
    let b = d.blame.as_ref().filter(|_| o.vcs.git.inline_blame)?;
    let (a, z) = d.doc.selection();
    let line = d.doc.rope.char_to_line(a);
    // While typing the line belongs to nobody yet: wait for the next blame.
    if line != d.doc.rope.char_to_line(z) || b.blamed != d.doc.version {
        return None;
    }
    if line + 1 == d.doc.line_count() && d.doc.line_text(line).is_empty() {
        return None;
    }
    Some(match b.commit(line) {
        Some(c) => format!("{}, {} · {}", c.author, ago(c.time_ms), c.summary.split_whitespace().collect::<Vec<_>>().join(" ")),
        None => LOCAL.into(),
    })
}

/// A click on the inline blame opens the commit, unless Settings turned that off.
pub fn inline_clickable(d: &OpenDoc) -> bool {
    crate::state::options().vcs.git.inline_blame_clickable && d.blame.as_ref().is_some_and(|b| b.commit(d.doc.line_col(d.doc.caret).0).is_some())
}

pub fn press_inline(a: &mut App) {
    if let Some(c) = a.doc().and_then(|d| d.blame.as_ref()?.commit(d.doc.line_col(d.doc.caret).0)) {
        show_commit(a, &c);
    }
}

/// Git › Show History for Selection.
pub fn selection_history(a: &mut App) {
    let Some(d) = a.doc().map(|d| &d.doc) else { return };
    let Some(path) = d.path.clone() else { return a.flash("Select a tracked file") };
    let lines = crate::win::local_history::selected_lines(d);
    let text: Arc<str> = d.rope.to_string().into();
    a.flash("Reading history…");
    let (p, t) = (path.clone(), text.clone());
    let work = move || {
        let e = |e: ide_core::IdeError| e.to_string();
        let repo = ide_vcs::Repo::discover(p.parent().unwrap_or(&p)).map_err(e)?.ok_or("The file is not in a Git repository")?;
        repo.block_history(&p, Some(&t), (lines.0 as u32, lines.1 as u32), encoding_rs::UTF_8, &Default::default()).map_err(e)
    };
    ops::run(a, work, move |a, r: Result<ide_vcs::BlockHistory, String>| {
        a.status = None;
        match r {
            Ok(h) => crate::win::local_history::open_git_selection(a, &path, &text, lines, h),
            Err(e) => a.notice("Cannot show the history", e, 2, vec![]),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(commit: &str, author: &str, day: f64) -> BlameLine {
        BlameLine { commit: commit.repeat(40), author: author.into(), time_ms: day * 86_400_000.0, summary: "s".into(), origin_path: None, origin_line: Some(0) }
    }

    #[test]
    fn rows_follow_edits() {
        let text = Rope::from_str("a\nb\nc\n");
        let lines = vec![line("1", "An", 1.0), line("2", "Bo", 2.0), line("1", "An", 1.0)];
        let mut b = Blame::new(lines, Path::new("x.py"), text, 1);
        let ids = |b: &Blame| b.rows.iter().map(|r| r.0).collect::<Vec<_>>();
        assert_eq!((ids(&b), b.commits.len()), (vec![0, 1, 0], 2));
        // A line inserted, then one changed, then two removed.
        b.follow(&Rope::from_str("a\nnew\nb\nc\n"), 2);
        assert_eq!(ids(&b)[..4], [0, NONE, 1, 0]);
        b.follow(&Rope::from_str("a\nnew\nB\nc\n"), 3);
        assert_eq!(ids(&b)[..4], [0, NONE, NONE, 0]);
        b.follow(&Rope::from_str("a\nc\n"), 4);
        assert_eq!(ids(&b)[..2], [0, 0]);
        b.follow(&Rope::from_str(""), 5);
        assert_eq!(ids(&b).len(), 1);
    }

    #[test]
    fn authors_and_colors() {
        assert_eq!(short_name("Nguyễn Văn An", 0), "NVA");
        assert_eq!(short_name("Nguyễn Văn An", 1), "An");
        assert_eq!(short_name("Nguyễn Văn An", 2), "Nguyễn");
        assert_eq!(short_name("Nguyễn  Văn An", 3), "Nguyễn Văn An");
        assert_eq!(short_name("tuan.cris@example.com", 1), "Cris");
        assert_eq!(short_name("", 1), "");
        let c = |id: &str, who: &str, t: f64| Commit { id: id.into(), author: who.into(), time_ms: t, summary: String::new(), file: PathBuf::new(), line: 0 };
        let v = [c("a", "x", 3.0), c("b", "y", 1.0), c("c", "x", 2.0)];
        // Oldest is the first hue, newest the last.
        let t = tints(&v, 1, true);
        assert_eq!((t[1], t[0]), (0x3574f066, 0xa1a35966));
        let t = tints(&v, 0, true);
        assert!(t[0] == t[2] && t[0] != t[1]);
        assert_eq!(tints(&v, 2, true), [0, 0, 0]);
    }

    #[test]
    fn card_keeps_the_message_as_written() {
        let c = card("abc", "An\u{1f}an@x.vn\u{1f}0\u{1f}Fix stock\n\n- one\n# two\n");
        assert!(c.starts_with("commit [abc](commit:abc)  \nAuthor: An <an@x.vn>  \n"), "{c}");
        assert!(c.contains("**Fix stock**") && c.contains("\u{200b}- one  \n\u{200b}# two"), "{c}");
        assert_eq!(ago(jiff::Timestamp::now().as_millisecond() as f64 - 3.0 * 86_400_000.0), "3 days ago");
    }
}
