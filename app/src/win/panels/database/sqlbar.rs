//! SQL files: the toolbar above the text, running statements with parameters, the question
//! before unsafe ones, transactions, the marks of what ran, and completion from the data source.

use super::dbicons as ic;
use super::engine::{self, Inbox, consoles_dir, engine};
use super::output::{Msg, Output};
use super::sql::{analyze, complete, lex, risk};
use super::sqldialogs::{HistoryDialog, ParamsDialog};
use super::sqltext::{duration, safe_name, stored_vendor, vendor_of};
use super::view::{Origin, Session};
use crate::icons::{self, Icon};
use crate::model::editor::Document;
use crate::model::lsp::{Completion, Diag, to_lsp};
use crate::win::app::{App, Hit, Tool};
use crate::win::dialogs::ConfirmDialog;
use crate::win::gfx::{Align, Font, R};
use crate::win::menu::{Action, MenuItem};
use ide_core::CancellationToken;
use ide_db::split::{split, statements_in};
use ide_db::{split_target, CompletionModel, ConsoleId, DataSource, DbDriver as D, DbManager, QueryResult};
use ropey::Rope;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

const T: Tool = Tool::DatabaseOutput;
/// Hit ids of the bar among the `Hit::View` ones.
const BAR: u32 = 0x50000;
const RUN: u32 = BAR;
const SCRIPT: u32 = BAR + 1;
const HISTORY: u32 = BAR + 2;
const PLAN: u32 = BAR + 3;
const TX: u32 = BAR + 4;
const COMMIT: u32 = BAR + 5;
const ROLLBACK: u32 = BAR + 6;
const STOP: u32 = BAR + 7;
const LIMIT: u32 = BAR + 8;
const SOURCE: u32 = BAR + 9;
const SCHEMA: u32 = BAR + 10;
const ASK_RUN: u32 = BAR + 11;
const ASK_SUPPRESS: u32 = BAR + 12;
const BANNER_CLOSE: u32 = BAR + 13;
const END: u32 = BAR + 14;

/// Menu ids, routed through the Database Output panel.
const TX_AUTO: u32 = 10;
const TX_MANUAL: u32 = 11;
const LIMITS: u32 = 20;
const SOURCES: u32 = 600;
const SCHEMAS: u32 = 800;
const NO_SCHEMA: u32 = 799;

const ROW_LIMITS: [u64; 5] = [100, 500, 1000, 5000, 50_000];
const BAR_H: f32 = 30.0;
/// Longer files are split only when they run, and are not completed.
const LIVE: usize = 512 * 1024;
const WINDOW: &str = "osiris";

type Span = (usize, usize);

#[derive(Default)]
struct State {
    files: HashMap<PathBuf, File>,
    /// Transactions by [`tx_key`].
    tx: HashMap<String, Tx>,
    sources: Option<(Option<PathBuf>, Rc<Vec<DataSource>>)>,
    models: HashMap<String, Model>,
    schemas: HashMap<String, Vec<String>>,
    /// The file whose schema menu opens once the list is there.
    want_schemas: Option<(String, PathBuf)>,
    /// Completion asked for before the model was there: file, start of the word, by Ctrl+Space.
    want: Option<(PathBuf, usize, bool)>,
    runs: u64,
    /// What goes on once a transaction is over.
    after: Option<(String, After)>,
}

thread_local! {
    static S: RefCell<State> = RefCell::default();
}
fn st<V>(f: impl FnOnce(&mut State) -> V) -> V {
    S.with(|s| f(&mut s.borrow_mut()))
}
fn file<V>(path: &Path, f: impl FnOnce(&mut File) -> V) -> V {
    st(|s| f(s.files.entry(path.to_owned()).or_default()))
}

enum Model {
    Loading,
    Ready(Arc<CompletionModel>),
    Failed,
}

#[derive(Clone, Copy, Default)]
struct Tx {
    manual: bool,
    pending: bool,
}

enum After {
    Close(PathBuf),
    Auto,
    Bind(PathBuf, String),
}

#[derive(Default)]
struct File {
    text: Option<(u64, Rope)>,
    driver: Option<D>,
    /// The statements, in chars.
    stmts: Vec<Span>,
    /// What the box was made for: caret, selection, run step.
    seen: Option<(Span, Option<usize>)>,
    boxes: Vec<Frame>,
    marks: Vec<Mark>,
    /// Line to mark, for the gutter; the line a statement ends on, for its time.
    gutter: HashMap<usize, usize>,
    tails: HashMap<usize, usize>,
    ask: Option<Ask>,
    error: Option<String>,
    run: Option<Run>,
    /// Unsafe statements of this file run without asking until the program ends.
    trusted: bool,
}

/// The border around a statement: its lines, and its columns in cells.
struct Frame {
    lines: Span,
    cells: Span,
}

struct Mark {
    from: usize,
    to: usize,
    result: Result<String, String>,
}

struct Ask {
    job: Job,
    message: &'static str,
    from: usize,
    to: usize,
}

struct Run {
    id: u64,
    cancel: CancellationToken,
    source: String,
    spans: Vec<Option<Span>>,
    step: usize,
    since: Instant,
    /// The console's former results made room already.
    cleared: bool,
}

#[derive(Clone)]
struct Stmt {
    from: usize,
    to: usize,
    raw: String,
    /// `raw` with its parameters filled in.
    sql: String,
}

pub struct Job {
    path: PathBuf,
    source: DataSource,
    stmts: Vec<Stmt>,
    plan: bool,
    params: Vec<Vec<lex::Param>>,
    values: HashMap<String, String>,
    /// The next statement to check.
    next: usize,
}

/// What background work reports; handled while the Output panel polls.
pub enum Event {
    Started(PathBuf, u64, usize),
    Ran { path: PathBuf, run: u64, index: usize, source: DataSource, origin: Origin, result: Result<QueryResult, String> },
    Done(PathBuf, u64),
    Model(String, Result<CompletionModel, String>),
    Schemas(String, Result<Vec<String>, String>),
    /// A transaction ended: its key, the data source's name, and what was asked.
    Finished(String, String, bool, Result<(), String>),
}

pub fn is_sql(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sql"))
}

/// The active editor's SQL file.
fn active(a: &App) -> Option<PathBuf> {
    a.doc().filter(|d| d.page.is_none())?.doc.path.clone().filter(|p| is_sql(p))
}

fn db(a: &App) -> Arc<DbManager> {
    engine(a.notify()).db(a.project.as_deref())
}

fn sources(a: &App) -> Rc<Vec<DataSource>> {
    if let Some(v) = st(|s| s.sources.as_ref().filter(|(p, _)| *p == a.project).map(|(_, v)| v.clone())) {
        return v;
    }
    let v = Rc::new(db(a).sources().unwrap_or_default());
    st(|s| s.sources = Some((a.project.clone(), v.clone())));
    v
}

/// The data sources changed, or may have: they are read again, and so are the models.
pub fn refresh() {
    st(|s| {
        s.sources = None;
        s.models.clear();
        s.schemas.clear();
    });
}

fn source_key(p: &Path) -> String {
    format!("sql.source:{}", p.to_string_lossy())
}
fn schema_key(p: &Path) -> String {
    format!("sql.schema:{}", p.to_string_lossy())
}

/// The data source of a file: the picked one, its console folder's, or the only one there is.
fn binding(a: &App, path: &Path) -> Option<DataSource> {
    let all = sources(a);
    let picked = crate::state::get(&source_key(path));
    let folder = || path.strip_prefix(consoles_dir()).ok()?.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned());
    if let Some(t) = &picked
        && let Some(s) = all.iter().find(|s| s.id == split_target(t).0)
    {
        return Some(on_target(s, t));
    }
    let found = folder().and_then(|f| all.iter().find(|s| safe_name(&s.id) == f));
    found.or(match &all[..] {
        [only] => Some(only),
        _ => None,
    }).cloned()
}

/// Data source `s` working in the database of connection target `target`.
pub fn on_target(s: &DataSource, target: &str) -> DataSource {
    let mut s = s.clone();
    if let Some(d) = split_target(target).1 {
        s.name = format!("{}: {d}", s.name);
        s.id = target.to_owned();
    }
    s
}

/// Console `path` runs on connection target `target`.
pub fn attach(path: &Path, target: &str) {
    crate::state::set(&source_key(path), target);
}

/// The databases of a server, for the data source menu.
pub fn set_databases(id: &str, d: &ide_db::Databases) {
    let names: Vec<&str> = d.names.iter().filter(|n| **n != d.current).map(String::as_str).collect();
    crate::state::set(&format!("db.databases:{id}"), &names.join("\t"));
}

/// What a file can run on: the data sources, each followed by the other databases of its server.
pub fn targets(a: &App) -> Vec<DataSource> {
    let mut out = Vec::new();
    for s in sources(a).iter() {
        out.push(s.clone());
        if super::explorer::lists_databases(s) {
            let names = crate::state::get(&format!("db.databases:{}", s.id)).unwrap_or_default();
            out.extend(names.split('\t').filter(|n| !n.is_empty()).map(|n| on_target(s, &format!("{}:{n}", s.id))));
        }
    }
    out.truncate((NO_SCHEMA - SOURCES) as usize);
    out
}

/// Adds SQL at the end of the console that was just opened, and selects it.
pub fn append(a: &mut App, text: &str) {
    if active(a).is_none() {
        return;
    }
    let Some(d) = a.doc_mut() else { return };
    let end = d.doc.rope.len_chars();
    let last = d.doc.rope.len_lines().saturating_sub(1);
    let gap = if end == 0 {
        ""
    } else if d.doc.rope.line(last).len_chars() == 0 {
        "\n"
    } else {
        "\n\n"
    };
    (d.doc.caret, d.doc.anchor) = (end, end);
    paste(a, &format!("{gap}{text}"));
}

/// The schema statements of the file run in, when one was picked.
fn schema(path: &Path) -> Option<String> {
    crate::state::get(&schema_key(path)).filter(|s| !s.is_empty())
}
fn has_schemas(d: D) -> bool {
    matches!(d, D::Postgres | D::Mysql | D::SqlServer | D::Oracle | D::Snowflake)
}

fn limit() -> u64 {
    crate::state::get("db.max_rows").and_then(|s| s.parse().ok()).unwrap_or(500).clamp(1, 50_000)
}

fn thousands(n: u64) -> String {
    if n < 1000 { n.to_string() } else { format!("{},{:03}", n / 1000, n % 1000) }
}

// ---------------------------------------------------------------- transactions

fn transactional(d: D) -> bool {
    !matches!(d, D::Clickhouse | D::Jdbc)
}

/// PostgreSQL has a transaction per console, the others one per data source.
fn tx_key(s: &DataSource, path: &Path) -> String {
    if s.driver == D::Postgres { format!("{}\n{}", s.id, path.to_string_lossy()) } else { s.id.clone() }
}

fn tx(s: &DataSource, path: &Path) -> Tx {
    let manual = transactional(s.driver) && s.options.transaction == ide_db::DbTxMode::Manual;
    st(|x| x.tx.get(&tx_key(s, path)).copied()).unwrap_or(Tx { manual, pending: false })
}

/// Whether a statement leaves the transaction as it was.
fn reads(sql: &str) -> bool {
    let first = sql.trim_start().split(|c: char| !c.is_alphanumeric()).next().unwrap_or_default().to_lowercase();
    matches!(first.as_str(), "select" | "show" | "pragma" | "explain" | "describe" | "desc" | "values" | "table")
}

fn finish_tx(a: &App, s: &DataSource, path: &Path, commit: bool, after: Option<After>) {
    let (db, s, key) = (db(a), s.clone(), tx_key(s, path));
    st(|x| x.after = after.map(|f| (key.clone(), f)));
    let console = path.to_string_lossy().into_owned();
    engine(a.notify()).run(Inbox::Output, async move {
        let r = if s.driver == D::Postgres {
            db.finish_postgres_console_transaction(&s.id, ConsoleId::new(WINDOW, &console), commit).await
        } else {
            db.finish_transaction(&s.id, commit).await
        };
        Msg::Sql(Event::Finished(key, s.name, commit, r.map_err(engine::msg)))
    });
}

fn set_mode(a: &App, s: &DataSource, path: &Path, manual: bool) {
    st(|x| x.tx.insert(tx_key(s, path), Tx { manual, pending: false }));
    if !manual {
        // Manual mode starts with the next statement.
        let (db, s, console) = (db(a), s.clone(), path.to_string_lossy().into_owned());
        engine(a.notify()).spawn(async move {
            let _ = if s.driver == D::Postgres {
                db.set_postgres_console_manual(&s.id, ConsoleId::new(WINDOW, &console), false).await.map(|_| ())
            } else {
                db.set_manual_commit(&s.id, false).await
            };
        });
    }
}

/// Asks what becomes of uncommitted changes, then goes on with `after`.
fn ask_commit(a: &mut App, s: &DataSource, path: &Path, title: &str, before: &str, after: After) {
    let text = format!("{} has uncommitted changes. Commit or roll them back before {before}?", s.name);
    let after = Rc::new(RefCell::new(Some(after)));
    let go = |commit: bool| {
        let (s, path, after) = (s.clone(), path.to_owned(), after.clone());
        move |a: &mut App| finish_tx(a, &s, &path, commit, after.borrow_mut().take())
    };
    let d = ConfirmDialog::new(title, &text, "Commit", go(true)).extra("Roll Back", go(false));
    a.open_dialog(Box::new(d));
}

fn go_on(a: &mut App, after: After) {
    match after {
        After::Close(p) => {
            if let Some(i) = a.docs.iter().position(|d| d.page.is_none() && d.doc.path.as_ref() == Some(&p)) {
                a.close_tab(i);
            }
        }
        After::Auto => {
            if let Some(p) = active(a)
                && let Some(s) = binding(a, &p)
            {
                set_mode(a, &s, &p, false);
            }
        }
        After::Bind(p, id) => bind(a, &p, &id),
    }
}

/// Attaches a data source to a file.
fn bind(a: &App, path: &Path, id: &str) {
    release(a, path);
    crate::state::set(&source_key(path), id);
    crate::state::set(&schema_key(path), "");
    file(path, |f| (f.marks, f.ask, f.error, f.text, f.seen) = (vec![], None, None, None, None));
}

/// Gives the session of a console back.
fn release(a: &App, path: &Path) {
    let Some(e) = engine::running() else { return };
    let (db, console) = (db(a), path.to_string_lossy().into_owned());
    e.spawn(async move {
        let _ = db.release_target_console(ConsoleId::new(WINDOW, &console), None).await;
    });
}

/// A tab is about to close: `false` while the user is asked about uncommitted changes.
pub fn closing(a: &mut App, i: usize) -> bool {
    let Some(path) = a.docs.get(i).filter(|d| d.page.is_none()).and_then(|d| d.doc.path.clone()).filter(|p| is_sql(p)) else { return true };
    if !st(|s| s.files.contains_key(&path)) || a.docs.iter().filter(|d| d.doc.path.as_ref() == Some(&path)).count() > 1 {
        return true;
    }
    if let Some(s) = binding(a, &path).filter(|s| tx(s, &path).pending) {
        let key = tx_key(&s, &path);
        let others = a.docs.iter().enumerate().filter(|(k, d)| *k != i && d.page.is_none()).filter_map(|(_, d)| d.doc.path.clone()).filter(|p| is_sql(p));
        // Another console still shows the data source's transaction.
        if !others.into_iter().any(|p| binding(a, &p).is_some_and(|s| tx_key(&s, &p) == key)) {
            ask_commit(a, &s, &path, "Close Console", "closing the console", After::Close(path.clone()));
            return false;
        }
    }
    if let Some(f) = st(|s| s.files.remove(&path)) {
        if let Some(r) = f.run {
            r.cancel.cancel();
        }
    }
    a.ide.diags.remove(&path);
    release(a, &path);
    st(|s| {
        if s.files.is_empty() {
            s.models.clear();
            s.schemas.clear();
        }
    });
    true
}

/// Quitting: shows the first console with uncommitted changes and asks. `true` keeps it open.
pub fn uncommitted(a: &mut App) -> bool {
    let i = (0..a.docs.len()).find(|&i| {
        let Some(p) = a.docs[i].doc.path.clone().filter(|p| a.docs[i].page.is_none() && is_sql(p)) else { return false };
        st(|s| s.tx.values().any(|t| t.pending)) && binding(a, &p).is_some_and(|s| tx(&s, &p).pending)
    });
    let Some(i) = i else { return false };
    a.active = i;
    let Some((p, s)) = active(a).and_then(|p| binding(a, &p).map(|s| (p, s))) else { return false };
    ask_commit(a, &s, &p, "Close Console", "closing the console", After::Close(p.clone()));
    true
}

// ---------------------------------------------------------------- the text

/// UTF-16 offsets in rising order as char offsets.
fn chars_of(text: &str, at: &[u32]) -> Vec<usize> {
    let (mut out, mut u, mut n) = (Vec::with_capacity(at.len()), 0, 0);
    let mut it = text.chars();
    for &t in at {
        while u < t {
            let Some(c) = it.next() else { break };
            u += c.len_utf16() as u32;
            n += 1;
        }
        out.push(n);
    }
    out
}

fn spans(text: &str, d: D) -> Vec<Span> {
    let at: Vec<u32> = split(text, d).iter().flat_map(|s| [s.from, s.to]).collect();
    chars_of(text, &at).chunks_exact(2).map(|c| (c[0], c[1])).filter(|s| s.1 > s.0).collect()
}

/// The statement at the caret: around it, else just before it, else the next one.
fn at_caret(stmts: &[Span], rope: &Rope, caret: usize) -> Option<Span> {
    let i = stmts.partition_point(|s| s.1 < caret);
    if let Some(s) = stmts.get(i).filter(|s| s.0 <= caret) {
        return Some(*s);
    }
    let (prev, next) = (i.checked_sub(1).map(|i| stmts[i]), stmts.get(i).copied());
    match (prev, next) {
        (Some(p), Some(n)) => {
            let blank = rope.char_to_line(caret.min(rope.len_chars())) - rope.char_to_line(p.1.min(rope.len_chars()));
            Some(if blank <= 1 { p } else { n })
        }
        (p, n) => p.or(n),
    }
}

/// The statements of a selection, or the one at the caret when nothing is selected.
fn selected(rope: &Rope, (x, y): Span, d: D) -> Vec<Span> {
    let text = rope.to_string();
    if x == y {
        return at_caret(&spans(&text, d), rope, x).into_iter().collect();
    }
    let u = |p: usize| super::sqltext::utf16_of_char(&text, p);
    let at: Vec<u32> = statements_in(&text, u(x), u(y), d).iter().flat_map(|s| [s.from, s.to]).collect();
    chars_of(&text, &at).chunks_exact(2).map(|c| (c[0], c[1])).filter(|s| s.1 > s.0).collect()
}

/// The edit between two texts: where it starts, and its end in each.
fn changed(a: &Rope, b: &Rope) -> (usize, usize, usize) {
    let from = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    let room = a.len_chars().min(b.len_chars()) - from;
    let (x, y) = (a.chars_at(a.len_chars()).reversed(), b.chars_at(b.len_chars()).reversed());
    let tail = x.zip(y).take(room).take_while(|(x, y)| x == y).count();
    (from, a.len_chars() - tail, b.len_chars() - tail)
}

impl File {
    /// Follows an edit: what was edited loses its mark.
    fn follow(&mut self, old: &Rope, new: &Rope) {
        let running = self.run.as_ref().is_some_and(|r| r.spans.iter().any(Option::is_some));
        if self.marks.is_empty() && !running && self.ask.is_none() {
            return;
        }
        let (from, old_end, new_end) = changed(old, new);
        if from == old_end && from == new_end {
            return;
        }
        self.ask = None;
        // Pure insertions separated by whitespace or a semicolon leave the adjacent statement alone.
        let ins = from == old_end && new_end > from;
        let sep = |c: char| c.is_whitespace() || c == ';';
        let after_ok = ins && sep(new.char(from));
        let before_ok = ins && sep(new.char(new_end - 1));
        let shift = |(a, b): Span| {
            if b < from || after_ok && b == from {
                Some((a, b))
            } else if a > old_end || before_ok && a == from {
                Some((a + new_end - old_end, b + new_end - old_end))
            } else {
                None
            }
        };
        self.marks.retain_mut(|m| shift((m.from, m.to)).inspect(|s| (m.from, m.to) = *s).is_some());
        if let Some(r) = &mut self.run {
            for s in &mut r.spans {
                *s = s.and_then(shift);
            }
        }
        if !self.marks.iter().any(|m| m.result.is_err()) {
            self.error = None;
        }
    }

    fn place(&mut self, rope: &Rope) {
        let line = |p: usize| rope.char_to_line(p.min(rope.len_chars()));
        self.gutter = self.marks.iter().enumerate().map(|(i, m)| (line(m.from), i)).collect();
        self.tails = self.marks.iter().enumerate().map(|(i, m)| (line(m.to), i)).collect();
    }
}

/// Brings what is kept about the active file up to its text, caret and driver.
fn sync(a: &mut App, path: &Path, driver: D) {
    let Some(od) = a.doc() else { return };
    let d = &od.doc;
    let tab = crate::state::options().editor.tab_size.clamp(1, 16) as usize;
    let moved = file(path, |f| {
        let edited = f.text.as_ref().is_none_or(|t| t.0 != d.version);
        let mut moved = false;
        if edited || f.driver != Some(driver) {
            if edited && let Some((_, old)) = f.text.take() {
                f.follow(&old, &d.rope);
                moved = true;
            }
            f.text = Some((d.version, d.rope.clone()));
            f.driver = Some(driver);
            f.stmts = if d.rope.len_bytes() <= LIVE { spans(&d.rope.to_string(), driver) } else { Vec::new() };
            f.place(&d.rope);
            f.seen = None;
        }
        let seen = Some(((d.caret, d.anchor), f.run.as_ref().map(|r| r.step)));
        if f.seen != seen {
            f.seen = seen;
            let on: Vec<Span> = match (&f.run, d.selection()) {
                (Some(r), _) => r.spans.iter().flatten().copied().collect(),
                (None, (x, y)) if x == y => at_caret(&f.stmts, &d.rope, x).into_iter().collect(),
                (None, (x, y)) if y - x <= 64 * 1024 => spans(&d.rope.slice(x..y).to_string(), driver).into_iter().map(|s| (s.0 + x, s.1 + x)).collect(),
                _ => Vec::new(),
            };
            f.boxes = frames(d, &on, tab);
        }
        moved
    });
    if moved {
        publish(a, path);
    }
}

fn frames(d: &Document, on: &[Span], tab: usize) -> Vec<Frame> {
    let mut room = 2000usize;
    let mut out = Vec::new();
    for &(from, to) in on {
        let ((l0, c0), (l1, c1)) = (d.line_col(from), d.line_col(to));
        room = room.saturating_sub(l1 - l0 + 1);
        if room == 0 {
            break;
        }
        let (mut left, mut right) = (usize::MAX, 0);
        for l in l0..=l1 {
            let text = d.line_text(l);
            let lead = text.chars().take_while(|c| c.is_whitespace()).count();
            let end = if l == l1 { c1 } else { text.trim_end().chars().count() };
            if end <= lead {
                continue;
            }
            let cell = |c| crate::model::editor::carets::cells_for_col(&text, c, tab);
            left = left.min(cell(if l == l0 { c0 } else { lead }));
            right = right.max(cell(end));
        }
        if right > left {
            out.push(Frame { lines: (l0, l1), cells: (left, right) });
        }
    }
    out
}

/// Underlines failed statements and the one being asked about; the hover card tells why.
fn publish(a: &mut App, path: &Path) {
    let v: Vec<Diag> = st(|s| {
        let Some(f) = s.files.get(path) else { return vec![] };
        let Some((_, rope)) = &f.text else { return vec![] };
        let diag = |from, to, severity, message: &str| {
            let ((line, col), (end_line, end_col)) = (to_lsp(rope, from), to_lsp(rope, to));
            Diag { line, col, end_line, end_col, severity, message: message.into(), source: "SQL".into(), raw: Default::default() }
        };
        let failed = f.marks.iter().filter_map(|m| m.result.as_ref().err().map(|e| diag(m.from, m.to, 1, e)));
        failed.chain(f.ask.iter().map(|q| diag(q.from, q.to, 2, q.message))).collect()
    });
    if v.is_empty() {
        a.ide.diags.remove(path);
    } else {
        a.ide.diags.insert(path.to_owned(), v);
    }
}

// ---------------------------------------------------------------- running

/// Ctrl+Enter and Execute: the statement at the caret or the selected ones.
pub fn run_console(a: &mut App) -> bool {
    let Some(path) = active(a) else { return false };
    start(a, path, false, false);
    true
}

fn start(a: &mut App, path: PathBuf, script: bool, plan: bool) {
    // The files on disk have the last word.
    st(|s| s.sources = None);
    let Some(source) = binding(a, &path) else {
        return if sources(a).is_empty() {
            a.notice("No data sources", "Add one in the Database tool window.", 1, vec![]);
        } else {
            a.notice("Choose a data source for this console", "Pick one in the toolbar above the editor.", 1, vec![]);
        };
    };
    if file(&path, |f| f.run.is_some()) {
        return a.flash("A statement is still running in this console");
    }
    let Some(od) = a.doc() else { return };
    let (rope, (x, y)) = (od.doc.rope.clone(), od.doc.selection());
    let on = if script { spans(&rope.to_string(), source.driver) } else { selected(&rope, (x, y), source.driver) };
    let mut stmts: Vec<Stmt> = on
        .into_iter()
        .map(|(from, to)| {
            let raw = rope.slice(from..to).to_string();
            Stmt { from, to, sql: raw.clone(), raw }
        })
        .collect();
    if stmts.is_empty() {
        return a.flash("Nothing to run: put the caret in a statement");
    }
    if plan {
        stmts.truncate(1);
    }
    file(&path, |f| (f.ask, f.error) = (None, None));
    let mut params: Vec<Vec<lex::Param>> = Vec::new();
    let mut numbered = 0;
    for s in &stmts {
        let p = lex::params(&s.raw, source.driver, numbered);
        numbered += p.iter().filter(|p| p.positional).count();
        params.push(p);
    }
    let mut names: Vec<String> = Vec::new();
    for p in params.iter().flatten() {
        if !names.contains(&p.name) {
            names.push(p.name.clone());
        }
    }
    let job = Job { path, source, stmts, plan, params, values: HashMap::new(), next: 0 };
    if names.is_empty() {
        return check(a, job);
    }
    a.open_dialog(Box::new(ParamsDialog::new(names, move |a, values| {
        let mut job = job;
        for (s, p) in job.stmts.iter_mut().zip(&job.params) {
            s.sql = lex::bind(&s.raw, p, &values);
        }
        job.values = values;
        check(a, job);
    })));
}

/// Asks about the next unsafe statement; runs the job when there is none left.
fn check(a: &mut App, mut job: Job) {
    let path = job.path.clone();
    let asks = crate::state::get("db.confirm_dml").is_none_or(|v| v == "1");
    if !job.plan && asks && !file(&path, |f| f.trusted) {
        for i in job.next..job.stmts.len() {
            let s = &job.stmts[i];
            let Some(u) = risk::check(&s.sql, job.source.driver) else { continue };
            let (from, to) = lex::unbind(&job.params[i], &job.values, u.from, u.to).map_or((s.from, s.to), |(x, y)| (s.from + x, s.from + y));
            job.next = i + 1;
            file(&path, |f| f.ask = Some(Ask { job, message: u.message, from, to }));
            publish(a, &path);
            return;
        }
    }
    submit(a, job);
}

fn submit(a: &mut App, job: Job) {
    let Job { path, source, stmts, plan, .. } = job;
    let focus = a.focus;
    a.show_tool(T);
    // The results open beside the file being edited.
    a.focus = focus;
    let cancel = CancellationToken::new();
    let run = st(|s| {
        s.runs += 1;
        s.runs
    });
    file(&path, |f| {
        f.marks.retain(|m| !stmts.iter().any(|s| m.from < s.to && s.from < m.to));
        f.run = Some(Run { id: run, cancel: cancel.clone(), source: source.id.clone(), spans: stmts.iter().map(|s| Some((s.from, s.to))).collect(), step: 0, since: Instant::now(), cleared: false });
        if let Some((_, rope)) = f.text.clone() {
            f.place(&rope);
        }
    });
    publish(a, &path);
    let manual = tx(&source, &path).manual;
    let session = Session { schema: schema(&path).filter(|_| has_schemas(source.driver)), console: path.to_string_lossy().into_owned() };
    let (db, eng, max) = (db(a), engine(a.notify()), limit() as usize);
    let seconds: u64 = crate::state::get("db.timeout").and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    eng.run(Inbox::Output, async move {
        let console = ConsoleId::new(WINDOW, &session.console);
        let postgres = source.driver == D::Postgres;
        let mode = match (manual, postgres) {
            (true, true) => db.set_postgres_console_manual(&source.id, console, true).await.map(|_| ()),
            (true, false) => db.set_manual_commit(&source.id, true).await,
            _ => Ok(()),
        };
        let mut mode = mode.err();
        let console = console.expecting_manual(postgres.then_some(manual));
        for (index, s) in stmts.into_iter().enumerate() {
            eng.post(Inbox::Output, Msg::Sql(Event::Started(path.clone(), run, index)));
            let schema = session.schema.as_deref();
            let result = if let Some(e) = mode.take() {
                Err(e)
            } else if plan {
                db.explain_in_console(&source.id, &s.sql, &cancel, schema, Some(console)).await.map(super::view::plan_table)
            } else {
                // Its own token: a timeout ends the statement, not the user's cancel.
                let token = cancel.child_token();
                let timer = (seconds > 0).then(|| {
                    let token = token.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_secs(seconds)).await;
                        token.cancel();
                    })
                });
                let r = db.execute_in_console(&source.id, &s.sql, 0, max, &token, schema, Some(console)).await;
                if let Some(t) = timer {
                    t.abort();
                }
                r.map_err(|e| if token.is_cancelled() && !cancel.is_cancelled() { ide_core::IdeError::invalid(format!("Stopped after the query timeout of {seconds} s")) } else { e })
            };
            let failed = result.is_err();
            let origin = if plan { Origin::Plan { sql: s.sql, session: session.clone() } } else { Origin::Query { sql: s.sql, session: session.clone() } };
            eng.post(Inbox::Output, Msg::Sql(Event::Ran { path: path.clone(), run, index, source: source.clone(), origin, result: result.map_err(engine::msg) }));
            if failed || cancel.is_cancelled() {
                break;
            }
        }
        Msg::Sql(Event::Done(path, run))
    });
}

/// Whether a console is running something.
pub fn running() -> bool {
    st(|s| s.files.values().any(|f| f.run.is_some()))
}

pub fn cancel_all() {
    st(|s| s.files.values().filter_map(|f| f.run.as_ref()).for_each(|r| r.cancel.cancel()));
}

/// The tables and views of the models read for completion: target, schema, name and kind.
pub(super) fn known_tables() -> Vec<((String, String, String), ide_db::DbTableKind)> {
    st(|s| {
        let ready = s.models.iter().filter_map(|(id, m)| if let Model::Ready(m) = m { Some((id, m)) } else { None });
        ready.flat_map(|(id, m)| m.tables.iter().map(|t| ((id.clone(), t.schema.clone(), t.name.clone()), t.kind))).collect()
    })
}

/// Completion reads the names of data source `id` again.
pub fn forget_models(id: &str) {
    st(|s| s.models.retain(|k, _| ide_db::split_target(k).0 != id));
}

/// Statements after which names of the model may be others.
fn defines(sql: &str) -> bool {
    let first = sql.trim_start().split(|c: char| !c.is_alphanumeric()).next().unwrap_or_default().to_lowercase();
    matches!(first.as_str(), "create" | "alter" | "drop" | "rename" | "attach" | "detach" | "comment" | "undrop")
}

pub fn event(a: &mut App, o: &mut Output, e: Event) {
    match e {
        Event::Started(path, run, index) => st(|s| {
            if let Some(r) = s.files.get_mut(&path).and_then(|f| f.run.as_mut()).filter(|r| r.id == run) {
                (r.step, r.since) = (index, Instant::now());
            }
        }),
        Event::Ran { path, run, index, source, origin, result } => {
            let sql = origin.sql().to_owned();
            // The former results make room for the first new one.
            let clear = st(|s| {
                let Some(f) = s.files.get_mut(&path) else { return Some(false) };
                let r = f.run.as_mut().filter(|r| r.id == run)?;
                if let Some((from, to)) = r.spans.get(index).copied().flatten() {
                    let result = result.as_ref().map(|r| duration(r.elapsed_ms)).map_err(Clone::clone);
                    f.marks.push(Mark { from, to, result });
                }
                if let Err(e) = &result {
                    f.error = Some(format!("[{}] {e}", source.name));
                }
                let cancelled = r.cancel.is_cancelled();
                let clear = result.as_ref().is_ok_and(|q| !q.columns.is_empty()) && !std::mem::replace(&mut r.cleared, true);
                if let Some((_, rope)) = f.text.clone() {
                    f.place(&rope);
                }
                f.seen = None;
                let key = tx_key(&source, &path);
                let manual = transactional(source.driver) && source.options.transaction == ide_db::DbTxMode::Manual;
                let t = s.tx.entry(key).or_insert(Tx { manual, pending: false });
                let word = sql.trim().trim_end_matches(';').split_whitespace().next().unwrap_or_default().to_lowercase();
                if t.manual && matches!(origin, Origin::Query { .. }) {
                    if cancelled || matches!(word.as_str(), "commit" | "rollback" | "end" | "abort") && !sql.to_lowercase().contains(" to ") {
                        t.pending = cancelled && result.is_ok();
                    } else {
                        t.pending |= !reads(&sql);
                    }
                }
                if result.is_ok() && defines(&sql) {
                    s.models.remove(&source.id);
                }
                Some(clear)
            });
            if let Some(clear) = clear {
                if clear {
                    o.clear_console(&path);
                }
                o.ran(a, source, path.clone(), origin, result);
                publish(a, &path);
            }
        }
        Event::Done(path, run) => st(|s| {
            if let Some(f) = s.files.get_mut(&path).filter(|f| f.run.as_ref().is_some_and(|r| r.id == run)) {
                f.run = None;
                f.seen = None;
            }
        }),
        Event::Model(id, r) => {
            st(|s| s.models.insert(id, r.map_or(Model::Failed, |m| Model::Ready(Arc::new(m)))));
            if let Some((path, start, explicit)) = st(|s| s.want.take())
                && active(a).as_ref() == Some(&path)
                && a.ident_start() == start
            {
                a.complete(None, explicit);
            }
        }
        Event::Schemas(id, r) => {
            let want = st(|s| s.want_schemas.take_if(|w| w.0 == id));
            match r {
                Ok(v) => {
                    st(|s| s.schemas.insert(id, v));
                    if let Some((_, p)) = want.filter(|(_, p)| active(a).as_ref() == Some(p)) {
                        schema_menu(a, &p);
                    }
                }
                Err(e) => a.notice("Cannot read the schemas", e, 2, vec![]),
            }
        }
        Event::Finished(key, name, commit, r) => {
            let after = st(|s| s.after.take_if(|x| x.0 == key)).map(|x| x.1);
            let word = if commit { "COMMIT" } else { "ROLLBACK" };
            match r {
                Ok(()) => {
                    st(|s| s.tx.entry(key).or_default().pending = false);
                    o.line(format!("{name}> {word}"), false);
                    a.flash(if commit { "Transaction committed" } else { "Transaction rolled back" });
                    if let Some(f) = after {
                        go_on(a, f);
                    }
                }
                Err(e) => {
                    o.line(format!("{name}> {word}"), false);
                    o.line(e.as_str(), true);
                    a.notice(if commit { "Cannot commit" } else { "Cannot roll back" }, e, 2, vec![]);
                }
            }
        }
    }
}

// ---------------------------------------------------------------- the bar

pub fn tip(id: u32) -> Option<(String, &'static str)> {
    let (l, k) = match id {
        RUN => ("Execute", "Ctrl+Enter"),
        SCRIPT => ("Execute Script", ""),
        HISTORY => ("Browse Query History", ""),
        PLAN => ("Explain Plan", ""),
        TX => ("Transaction Mode", ""),
        COMMIT => ("Commit", ""),
        ROLLBACK => ("Roll Back", ""),
        STOP => ("Cancel Running Statement", ""),
        LIMIT => ("Result set page size", ""),
        SOURCE => ("Data source this file runs on", ""),
        SCHEMA => ("Schema of unqualified names", ""),
        BANNER_CLOSE => ("Close", ""),
        _ => return None,
    };
    Some((l.into(), k))
}

/// A word with an arrow. Returns the next x.
fn drop_down(a: &mut App, x: f32, y: f32, text: &str, id: u32) -> f32 {
    let w = a.gfx.measure(text, Font::Ui13) + 30.0;
    let (r, h, t) = (R::new(x, y, w, 26.0), Hit::View(id), a.theme);
    if a.is_hover(h) {
        a.gfx.fill_round(r, 6.0, t.toolbar_hover);
    }
    a.gfx.text(text, R::new(x + 8.0, y, w - 24.0, 26.0), Font::Ui13, t.fg_strong, Align::Left);
    a.gfx.icon(icons::CHEVRON_DOWN, t.dark, x + w - 20.0, y + 5.0, 16.0);
    a.push_hit(r, h);
    x + w + 2.0
}

/// A combo with an icon, ending at `right`. Returns its left edge.
fn chooser(a: &mut App, right: f32, y: f32, icon: Icon, text: &str, id: Option<u32>) -> f32 {
    let arrow = if id.is_some() { 20.0 } else { 0.0 };
    let w = (a.gfx.measure(text, Font::Ui13) + 34.0 + arrow).min(200.0);
    let (r, t) = (R::new(right - w, y, w, 26.0), a.theme);
    if let Some(id) = id {
        if a.is_hover(Hit::View(id)) {
            a.gfx.fill_round(r, 6.0, t.toolbar_hover);
        }
        a.gfx.icon(icons::CHEVRON_DOWN, t.dark, r.r() - 20.0, y + 5.0, 16.0);
        a.push_hit(r, Hit::View(id));
    }
    a.gfx.icon(icon, t.dark, r.x + 6.0, y + 5.0, 16.0);
    a.gfx.text(text, R::new(r.x + 27.0, y, w - 31.0 - arrow, 26.0), Font::Ui13, t.fg_strong, Align::Left);
    r.x
}

fn vendor_icon(s: &DataSource) -> Icon {
    ic::vendor(s.driver, &s.vendor)
}

/// The bar above an SQL file. Returns the room left for the text.
pub fn toolbar(a: &mut App, body: R, secondary: bool) -> R {
    let Some(path) = active(a).filter(|_| !secondary) else { return body };
    if !a.panels.contains_key(&T) {
        // It receives what the background work has to say.
        a.panel::<Output, _>(T, |_, _| ());
    }
    let source = binding(a, &path);
    sync(a, &path, source.as_ref().map_or(D::Sqlite, |s| s.driver));
    if body.h < 120.0 || body.w < 160.0 {
        return body;
    }
    let y = body.y + 2.0;
    let running = file(&path, |f| f.run.is_some());
    // At the right: where it runs.
    let mut right = body.r() - 6.0;
    match &source {
        Some(s) if has_schemas(s.driver) => {
            let text = schema(&path).unwrap_or_else(|| "<schema>".into());
            right = chooser(a, right, y, ic::SCHEMA, &text, Some(SCHEMA)) - 2.0;
        }
        Some(s) if s.driver == D::Sqlite => right = chooser(a, right, y, ic::SCHEMA, "main", None) - 2.0,
        _ => {}
    }
    let (icon, text) = source.as_ref().map_or((ic::DATABASE, "<data source>".into()), |s| (vendor_icon(s), s.name.clone()));
    right = chooser(a, right, y, icon, &text, Some(SOURCE));
    // At the left: what to do. Buttons that would run into the choosers are left out.
    let mut x = body.x + 6.0;
    let button = |a: &mut App, x: &mut f32, id: u32, icon: Icon, on: bool| {
        if *x + 28.0 < right {
            *x = a.tool_button(*x, y, Hit::View(id), icon, on, false);
        }
    };
    let rule = |a: &mut App, x: &mut f32| {
        if *x + 10.0 < right {
            *x = a.tool_rule(*x, y);
        }
    };
    button(a, &mut x, RUN, icons::RUN, !running);
    button(a, &mut x, SCRIPT, icons::RUN_ALL, !running);
    rule(a, &mut x);
    button(a, &mut x, HISTORY, icons::HISTORY, source.is_some());
    if source.as_ref().is_none_or(|s| s.driver != D::Jdbc) {
        button(a, &mut x, PLAN, ic::PLAN, source.is_some() && !running);
    }
    rule(a, &mut x);
    if let Some(s) = source.as_ref().filter(|s| transactional(s.driver)) {
        let t = tx(s, &path);
        let label = if t.manual { "Tx: Manual" } else { "Tx: Auto" };
        if x + 110.0 < right {
            x = drop_down(a, x, y, label, TX);
        }
        if t.manual {
            button(a, &mut x, COMMIT, ic::COMMIT, t.pending && !running);
            button(a, &mut x, ROLLBACK, ic::ROLLBACK, t.pending && !running);
        }
        rule(a, &mut x);
    }
    button(a, &mut x, STOP, icons::STOP, running);
    if x + 130.0 < right {
        rule(a, &mut x);
        drop_down(a, x, y, &format!("{} rows", thousands(limit())), LIMIT);
    }
    let t = a.theme;
    a.gfx.fill(R::new(body.x, body.y + BAR_H - 1.0, body.w, 1.0), t.border);
    let mut rest = R::new(body.x, body.y + BAR_H, body.w, body.h - BAR_H);
    rest.h -= banner(a, &path, rest);
    a.editor_rect = rest;
    rest
}

/// The question or the error under the text. Returns its height.
fn banner(a: &mut App, path: &Path, b: R) -> f32 {
    let Some((ask, text)) = file(path, |f| match &f.ask {
        Some(q) => Some((true, q.message.to_owned())),
        None => f.error.clone().map(|e| (false, e)),
    }) else {
        return 0.0;
    };
    let t = a.theme;
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).take(4).collect();
    let h = 14.0 + 18.0 * lines.len().max(1) as f32;
    let r = R::new(b.x, b.b() - h, b.w, h);
    let color = if ask { t.warning } else { t.danger };
    a.gfx.fill(r, t.island);
    a.gfx.fill(r, (color & 0xffff_ff00) | 0x26);
    a.gfx.fill(R::new(r.x, r.y, r.w, 1.0), t.border);
    // Clicks do not go through to the text.
    a.push_hit(r, Hit::View(END));
    a.gfx.icon(if ask { icons::WARNING } else { icons::ERROR }, t.dark, r.x + 10.0, r.y + 8.0, 16.0);
    let mut x = r.r() - 30.0;
    a.ui_icon_button(x, r.y + 4.0, icons::CLOSE, Hit::View(BANNER_CLOSE), true);
    if ask {
        for (label, id) in [("Execute and Suppress", ASK_SUPPRESS), ("Execute", ASK_RUN)] {
            let w = a.gfx.measure(label, Font::Ui13);
            x -= w + 16.0;
            let l = R::new(x, r.y + 6.0, w, 20.0);
            a.gfx.text(label, R::new(x, l.y, w + 2.0, 20.0), Font::Ui13, t.link, Align::Left);
            if a.is_hover(Hit::View(id)) {
                a.gfx.fill(R::new(x, l.b() - 2.0, w, 1.0), t.link);
            }
            a.push_hit(l, Hit::View(id));
        }
    }
    for (i, l) in lines.iter().enumerate() {
        a.gfx.text(l, R::new(r.x + 34.0, r.y + 7.0 + 18.0 * i as f32, (x - r.x - 44.0).max(20.0), 18.0), Font::Ui13, t.fg_strong, Align::Left);
    }
    h
}

/// What a line shows beside its text: the border of what runs next, how long a statement took.
/// Returns the width taken after the text.
pub fn line(a: &App, d: &Document, line: usize, offset: usize, x0: f32, y: f32) -> f32 {
    let Some(path) = d.path.as_deref().filter(|p| is_sql(p)) else { return 0.0 };
    S.with_borrow(|s| {
        let Some(f) = s.files.get(path).filter(|_| offset == 0) else { return 0.0 };
        let (t, cw, lh) = (a.theme, a.gfx.char_w, a.gfx.line_h);
        for b in f.boxes.iter().filter(|b| (b.lines.0..=b.lines.1).contains(&line)) {
            let r = R::new(x0 + b.cells.0 as f32 * cw - 3.0, y, (b.cells.1 - b.cells.0) as f32 * cw + 6.0, lh);
            a.gfx.fill(r, (t.accent & 0xffff_ff00) | 0x14);
            let edge = (t.accent & 0xffff_ff00) | 0x90;
            a.gfx.fill(R::new(r.x, y, 1.0, lh), edge);
            a.gfx.fill(R::new(r.r() - 1.0, y, 1.0, lh), edge);
            if line == b.lines.0 {
                a.gfx.fill(R::new(r.x, y, r.w, 1.0), edge);
            }
            if line == b.lines.1 {
                a.gfx.fill(R::new(r.x, y + lh - 1.0, r.w, 1.0), edge);
            }
        }
        let active = f.run.as_ref().and_then(|r| Some((r.spans.get(r.step).copied().flatten()?, r.since)));
        let text = match active.filter(|(s, _)| d.rope.char_to_line(s.1.min(d.rope.len_chars())) == line) {
            Some((_, since)) => format!("Executing… {}", duration(since.elapsed().as_millis() as f64)),
            None => match f.tails.get(&line).and_then(|i| f.marks.get(*i)).and_then(|m| m.result.as_ref().ok()) {
                Some(ms) => ms.clone(),
                None => return 0.0,
            },
        };
        let tab = crate::state::options().editor.tab_size.clamp(1, 16) as usize;
        let end = crate::model::editor::carets::cells_for_col(&d.line_text(line), usize::MAX, tab) as f32 * cw;
        let w = a.gfx.measure(&text, Font::Code12);
        a.gfx.text(&text, R::new(x0 + end + cw * 2.0, y, w + 4.0, lh), Font::Code12, t.fg_muted, Align::Left);
        w + cw * 2.0
    })
}

/// The gutter: a statement runs, ran, failed or waits for an answer.
pub fn gutter(a: &App, d: &Document, line: usize, x: f32, y: f32) {
    let Some(path) = d.path.as_deref().filter(|p| is_sql(p)) else { return };
    S.with_borrow(|s| {
        let Some(f) = s.files.get(path) else { return };
        let here = |p: usize| d.rope.char_to_line(p.min(d.rope.len_chars())) == line;
        let icon = if f.run.as_ref().is_some_and(|r| r.spans.get(r.step).copied().flatten().is_some_and(|s| here(s.0))) {
            icons::HISTORY
        } else if f.ask.as_ref().is_some_and(|q| here(q.from)) {
            icons::WARNING
        } else {
            match f.gutter.get(&line).and_then(|i| f.marks.get(*i)) {
                Some(Mark { result: Ok(_), .. }) => icons::CHECKMARK,
                Some(_) => icons::ERROR,
                None => return,
            }
        };
        a.gfx.icon(icon, a.theme.dark, x, y + (a.gfx.line_h - 14.0) / 2.0, 14.0);
    });
}

/// A click on the bar; `false` when `id` is not one of its.
pub fn click(a: &mut App, id: u32) -> bool {
    if !(BAR..=END).contains(&id) {
        return false;
    }
    let Some(path) = active(a) else { return true };
    let below = a.hit_rect(Hit::View(id));
    let source = binding(a, &path);
    match id {
        RUN => start(a, path, false, false),
        SCRIPT => start(a, path, true, false),
        PLAN => start(a, path, false, true),
        STOP => file(&path, |f| if let Some(r) = &f.run { r.cancel.cancel() }),
        HISTORY => {
            if let Some(s) = source {
                HistoryDialog::open(a, &s);
            }
        }
        TX => {
            let Some(s) = source else { return true };
            let manual = tx(&s, &path).manual;
            let item = |l: &str, id, on| MenuItem::new(l, Action::Panel(T, id)).checked(on);
            a.open_menu_below(vec![item("Auto", TX_AUTO, !manual), item("Manual", TX_MANUAL, manual)], below);
        }
        COMMIT | ROLLBACK => {
            if let Some(s) = source {
                finish_tx(a, &s, &path, id == COMMIT, None);
            }
        }
        LIMIT => {
            let now = limit();
            let items = ROW_LIMITS.iter().enumerate().map(|(i, n)| MenuItem::new(format!("{} rows", thousands(*n)), Action::Panel(T, LIMITS + i as u32)).checked(*n == now)).collect();
            a.open_menu_below(items, below);
        }
        SOURCE => {
            st(|s| s.sources = None);
            let all = targets(a);
            let mut items: Vec<MenuItem> = all
                .iter()
                .take((NO_SCHEMA - SOURCES) as usize)
                .enumerate()
                .map(|(i, s)| {
                    let v = &super::sqltext::VENDORS[vendor_of(s.driver, &s.vendor)];
                    let label = if stored_vendor(v) == s.vendor { v.label } else { "JDBC" };
                    MenuItem::new(s.name.clone(), Action::Panel(T, SOURCES + i as u32)).icon(vendor_icon(s)).key(label).checked(source.as_ref().is_some_and(|x| x.id == s.id))
                })
                .collect();
            if items.is_empty() {
                items.push(MenuItem::new("None configured", Action::None).enabled(false));
            }
            a.open_menu_below(items, below);
        }
        SCHEMA => {
            let Some(s) = source else { return true };
            if st(|x| x.schemas.contains_key(&s.id)) {
                schema_menu(a, &path);
            } else {
                st(|x| x.want_schemas = Some((s.id.clone(), path)));
                a.flash("Reading the schemas…");
                let db = db(a);
                engine(a.notify()).run(Inbox::Output, async move {
                    let r = db.schemas(&s.id).await.map_err(engine::msg);
                    Msg::Sql(Event::Schemas(s.id, r))
                });
            }
        }
        ASK_RUN | ASK_SUPPRESS => {
            let job = file(&path, |f| {
                f.trusted |= id == ASK_SUPPRESS;
                f.ask.take().map(|q| q.job)
            });
            if let Some(job) = job {
                publish(a, &path);
                check(a, job);
            }
        }
        BANNER_CLOSE => {
            file(&path, |f| if f.ask.take().is_none() { f.error = None });
            publish(a, &path);
        }
        _ => {}
    }
    true
}

fn schema_menu(a: &mut App, path: &Path) {
    let Some(s) = binding(a, path) else { return };
    let names = st(|x| x.schemas.get(&s.id).cloned()).unwrap_or_default();
    let now = schema(path);
    let mut items = vec![MenuItem::new("<schema>", Action::Panel(T, NO_SCHEMA)).checked(now.is_none())];
    items.extend(names.iter().take((super::view::IDS - SCHEMAS) as usize).enumerate().map(|(i, n)| MenuItem::new(n.clone(), Action::Panel(T, SCHEMAS + i as u32)).icon(ic::SCHEMA).checked(now.as_ref() == Some(n))));
    let r = a.hit_rect(Hit::View(SCHEMA));
    a.open_menu_below(items, r);
}

/// A menu item of the bar; `false` when `id` is not one of its. Runs inside the Output panel.
pub fn chosen(a: &mut App, id: u32) -> bool {
    let limit = (id.wrapping_sub(LIMITS) as usize) < ROW_LIMITS.len();
    if !limit && !matches!(id, TX_AUTO | TX_MANUAL | SOURCES..super::view::IDS) {
        return false;
    }
    if limit {
        crate::state::set("db.max_rows", &ROW_LIMITS[(id - LIMITS) as usize].to_string());
        return true;
    }
    let Some(path) = active(a) else { return true };
    let source = binding(a, &path);
    match id {
        TX_AUTO | TX_MANUAL => {
            let Some(s) = source else { return true };
            let t = tx(&s, &path);
            if t.manual == (id == TX_MANUAL) {
                return true;
            }
            if t.pending {
                ask_commit(a, &s, &path, "Switch to Auto-Commit", "switching to auto-commit", After::Auto);
            } else {
                set_mode(a, &s, &path, !t.manual);
            }
        }
        NO_SCHEMA.. => {
            let name = source.and_then(|s| st(|x| x.schemas.get(&s.id).and_then(|v| v.get(id.checked_sub(SCHEMAS)? as usize).cloned())));
            crate::state::set(&schema_key(&path), &name.unwrap_or_default());
        }
        _ => {
            let Some(to) = targets(a).get((id - SOURCES) as usize).map(|s| s.id.clone()) else { return true };
            if source.as_ref().is_some_and(|s| s.id == to) {
                // It may have been the only one; from now on it is the picked one.
                crate::state::set(&source_key(&path), &to);
                return true;
            }
            if file(&path, |f| f.run.is_some()) {
                a.flash("Wait for the running statement, or cancel it");
                return true;
            }
            match source.filter(|s| tx(s, &path).pending) {
                Some(s) => ask_commit(a, &s, &path, "Switch Data Source", "switching data sources", After::Bind(path.clone(), to)),
                None => bind(a, &path, &to),
            }
        }
    }
    true
}

pub fn supports(a: &App, c: &str) -> Option<bool> {
    (c == "db.execute").then(|| active(a).is_some())
}
pub fn command(a: &mut App, c: &str) -> bool {
    c == "db.execute" && run_console(a)
}

/// Pastes a statement of the history over the selection.
pub fn paste(a: &mut App, text: &str) {
    if active(a).is_none() {
        return;
    }
    if let Some(d) = a.doc_mut() {
        d.doc.insert(text, crate::model::editor::EditKind::Other);
    }
    a.focus = crate::win::app::Focus::Editor;
    a.rehighlight();
    a.ensure_caret_visible();
}

// ---------------------------------------------------------------- completion

const TABLE: u8 = 100;
const VIEW: u8 = 101;
const COLUMN: u8 = 102;
const PRIMARY: u8 = 103;
const FOREIGN: u8 = 104;
const COLUMNS: u8 = 105;
pub const SCHEMA_KIND: u8 = 106;
const JOIN: u8 = 107;

/// The icons of the kinds LSP does not have.
pub fn kind_icon(kind: u8) -> Option<Icon> {
    Some(match kind {
        TABLE | JOIN => ic::TABLE,
        VIEW => ic::VIEW,
        COLUMN => ic::COLUMN,
        PRIMARY => ic::COLUMN_KEY,
        FOREIGN => ic::COLUMN_FK,
        COLUMNS => ic::COLUMNS,
        SCHEMA_KIND => ic::SCHEMA,
        _ => return None,
    })
}

/// Whether the active file is completed from a data source.
pub fn completes(a: &App) -> bool {
    active(a).is_some_and(|p| binding(a, &p).is_some())
}

/// Suggestions at the caret; `None` leaves the file to the words in it. Until the model is read
/// the list is empty, and asked for again afterwards.
pub fn completions(a: &App, start: usize, trigger: Option<char>, explicit: bool) -> Option<Vec<Completion>> {
    let path = active(a)?;
    let source = binding(a, &path)?;
    let d = &a.doc()?.doc;
    if d.rope.len_bytes() > LIVE || trigger.is_some_and(|c| c != '.') {
        return None;
    }
    // Only the statements around the caret count.
    let lead = st(|s| s.files.get(&path).filter(|f| f.text.as_ref().is_some_and(|t| t.0 == d.version)).and_then(|f| f.stmts.iter().rfind(|s| s.1 < start).map(|s| s.1))).unwrap_or(0);
    let text: Vec<char> = d.rope.slice(lead..).chars().collect();
    let lexed = lex::lex(&text, source.driver);
    let an = analyze::analyze(&text, d.caret - lead, source.driver, &lexed);
    if an.context == analyze::Context::None {
        return Some(vec![]);
    }
    let known = st(|s| match s.models.get(&source.id) {
        Some(Model::Ready(m)) => Some(Ok(m.clone())),
        Some(Model::Failed) => Some(Err(false)),
        Some(Model::Loading) => Some(Err(true)),
        None => None,
    });
    let model = match known {
        Some(Ok(m)) => m,
        // Without a connection the keywords are still right.
        Some(Err(false)) => Arc::new(CompletionModel { default_schema: String::new(), tables: vec![], foreign_keys: vec![] }),
        loading => {
            st(|s| s.want = Some((path, start, explicit)));
            if loading.is_none() {
                st(|s| s.models.insert(source.id.clone(), Model::Loading));
                let db = db(a);
                engine(a.notify()).run(Inbox::Output, async move {
                    let r = db.completion(&source.id).await.map_err(engine::msg);
                    Msg::Sql(Event::Model(source.id, r))
                });
            }
            return Some(vec![]);
        }
    };
    let at_end = an.from_insert == Some(d.caret - lead);
    let from = if an.lower || an.prefix.chars().any(char::is_lowercase) { "from" } else { "FROM" };
    let schema = schema(&path);
    let mut seen = HashSet::new();
    let list = complete::candidates(&model, schema.as_deref(), &an, source.driver);
    let items = list.into_iter().enumerate().filter_map(|(i, c)| {
        let mut insert = c.insert.unwrap_or_else(|| c.label.clone());
        let mut snippet = c.snippet;
        if let Some(t) = c.add_from.filter(|_| at_end) {
            let plain = |s: &str| s.replace('\\', "\\\\").replace('$', "\\$").replace('}', "\\}");
            insert = format!("{}$0 {from} {}", plain(&insert), plain(&t));
            snippet = true;
        }
        if !seen.insert((c.label.clone(), insert.clone(), c.tail.clone())) {
            return None;
        }
        use complete::Kind as K;
        let kind = match c.kind {
            K::Table => TABLE,
            K::View => VIEW,
            K::Column => COLUMN,
            K::PrimaryKey => PRIMARY,
            K::ForeignKey => FOREIGN,
            K::Columns => COLUMNS,
            K::Schema => SCHEMA_KIND,
            K::Join => JOIN,
            K::Alias => 6,
            K::Function => 3,
            K::Keyword => 14,
        };
        let doc = if c.doc.is_empty() { String::new() } else { format!("```sql\n{}\n```", c.doc) };
        let space = if c.tail.is_empty() || c.kind == K::Function { "" } else { " " };
        Some(Completion { kind, params: format!("{space}{}", c.tail), detail: c.ty, insert, snippet, filter: c.label.clone(), sort: format!("{:04}{i:06}", 500 - c.boost), label: c.label, doc, ..Default::default() })
    });
    Some(items.collect())
}

#[cfg(test)]
pub mod probe {
    use super::*;

    /// The marks of a file as (line of the statement, failed).
    pub fn marks(path: &Path) -> Vec<(usize, bool)> {
        file(path, |f| {
            let mut v: Vec<_> = f.gutter.iter().map(|(l, i)| (*l, f.marks[*i].result.is_err())).collect();
            v.sort();
            v
        })
    }
    pub fn boxed(path: &Path) -> Vec<Span> {
        file(path, |f| f.boxes.iter().map(|b| b.lines).collect())
    }
    pub fn banner(path: &Path) -> Option<String> {
        file(path, |f| f.ask.as_ref().map(|q| q.message.to_owned()).or(f.error.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, caret: usize, sel: Option<Span>, d: D) -> Vec<String> {
        let rope = Rope::from_str(text);
        selected(&rope, sel.unwrap_or((caret, caret)), d).into_iter().map(|(a, b)| rope.slice(a..b).to_string()).collect()
    }

    #[test]
    fn statement_under_caret() {
        let text = "select 1;\nselect 'a;b' -- x;\n;\nselect 3";
        // Caret inside the second statement (in its string literal).
        let caret = text.find("a;b").unwrap() + 1;
        assert_eq!(run(text, caret, None, D::Postgres), vec!["select 'a;b' -- x;".to_string()]);
        // Caret at the very start.
        assert_eq!(run(text, 0, None, D::Postgres), vec!["select 1".to_string()]);
        // Caret at the end: the last statement.
        assert_eq!(run(text, text.chars().count(), None, D::Postgres), vec!["select 3".to_string()]);
    }

    #[test]
    fn statement_after_semicolon_is_previous() {
        let text = "select 1;   \n\n\nselect 2;";
        assert_eq!(run(text, 9, None, D::Sqlite), vec!["select 1".to_string()]);
    }

    #[test]
    fn selection_splits() {
        let text = "select 1; select 2; select 3";
        let a = text.find("select 2").unwrap();
        let sel = Some((a, text.chars().count()));
        assert_eq!(run(text, 0, sel, D::Mysql), vec!["select 2".to_string(), "select 3".to_string()]);
    }

    #[test]
    fn non_ascii_offsets() {
        let text = "select 'é😀';\nselect 2";
        let caret = text.chars().count();
        assert_eq!(run(text, caret, None, D::Postgres), vec!["select 2".to_string()]);
        assert_eq!(run(text, 3, None, D::Postgres), vec!["select 'é😀'".to_string()]);
    }

    #[test]
    fn dollar_quoted_bodies_stay_whole() {
        let body = "create function f() returns int as $$\nbegin\n  perform 1;\n  return 2;\nend;\n$$ language plpgsql";
        let text = format!("{body};\nselect f()");
        let inside = text.find("perform").unwrap();
        assert_eq!(run(&text, inside, None, D::Postgres), [body]);
        assert_eq!(run(&text, 0, Some((0, text.len())), D::Postgres), [body, "select f()"]);
    }

    #[test]
    fn marks_follow_edits_around_them() {
        let old = Rope::from_str("select 1;\nselect 2;\n");
        let mark = |from, to| Mark { from, to, result: Ok("1 ms".into()) };
        let after = |new: &str| {
            let mut f = File { marks: vec![mark(0, 8), mark(10, 18)], ..Default::default() };
            f.follow(&old, &Rope::from_str(new));
            f.marks.iter().map(|m| (m.from, m.to)).collect::<Vec<_>>()
        };
        assert_eq!(after("select 1;\nselect 2;\n\n"), [(0, 8), (10, 18)]);
        assert_eq!(after("-- x\nselect 1;\nselect 2;\n"), [(5, 13), (15, 23)]);
        assert_eq!(after("select 11;\nselect 2;\n"), [(11, 19)]);
        assert_eq!(after("select 1;\nselect 1;\n"), [(0, 8)]);
    }
}
