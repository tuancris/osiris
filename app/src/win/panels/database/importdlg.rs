//! Import Data from File: a CSV / TSV file inserted into a table in one transaction. A preview
//! with the table's column above each file column, then batches in the background with progress.

use super::dbicons as ic;
use super::engine::{self, engine};
use super::importcsv::{self, Options, Preview, QUOTES, SEPARATORS, map_columns};
use super::sqltext::rows_label;
use crate::icons;
use crate::win::app::{App, Hit, Tool};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::menu::{Action, MenuItem};
use crate::win::panel::Dialog;
use crate::win::sys;
use crate::win::ui::TextField;
use ide_core::CancellationToken;
use ide_db::import::ImportError;
use ide_db::{ColumnInfo, DataSource, DbDriver, DbManager};
use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

pub const FILE: u32 = 1;
const BROWSE: u32 = 2;
const SEPARATOR: u32 = 3;
const QUOTE: u32 = 4;
pub const HEADER: u32 = 5;
const EMPTY: u32 = 6;
pub const IMPORT: u32 = 7;
pub const CANCEL: u32 = 8;
const GRID: u32 = 9;
const BAR: u32 = 10;
const SEPARATOR_AT: u32 = 20;
const QUOTE_AT: u32 = 30;
/// The table column of a file column.
pub const COLUMN: u32 = 100;
pub const SKIP: u32 = 5000;
const PREVIEW_ROWS: usize = 100;
const ROW: f32 = 24.0;
const HEAD: f32 = 58.0;

enum Msg {
    Columns(Result<Vec<ColumnInfo>, String>),
    Preview(u32, Result<Preview, String>),
    Done(Result<u64, ImportError>),
}

struct Job {
    cancel: CancellationToken,
    rows: Arc<AtomicU64>,
    bytes: Arc<AtomicU64>,
    started: Instant,
}

pub struct ImportDialog {
    source: DataSource,
    schema: String,
    table: String,
    db: Arc<DbManager>,
    columns: Vec<ColumnInfo>,
    file: TextField,
    file_r: R,
    /// The file of the preview.
    path: PathBuf,
    options: Options,
    preview: Option<Preview>,
    /// The table column of each file column.
    map: Vec<Option<usize>>,
    /// The file column whose menu is open.
    picking: usize,
    widths: Vec<f32>,
    grid: R,
    scroll: (f32, f32),
    grab: f32,
    error: Option<String>,
    seq: u32,
    job: Option<Job>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    done: bool,
}

impl Drop for ImportDialog {
    fn drop(&mut self) {
        if let Some(j) = &self.job {
            j.cancel.cancel();
        }
    }
}

/// Whether rows can be imported into tables of this data source.
pub fn supported(s: &DataSource) -> bool {
    !s.read_only && !matches!(s.driver, DbDriver::Clickhouse | DbDriver::Jdbc | DbDriver::Snowflake)
}

pub fn open(a: &mut App, source: DataSource, schema: String, table: String, file: Option<&Path>) {
    let (tx, rx) = channel();
    let e = engine(a.notify());
    let db = e.db(a.project.as_deref());
    let mut d = ImportDialog {
        db: db.clone(),
        columns: vec![],
        file: TextField::default().placeholder("Choose a CSV or TSV file"),
        file_r: R::default(),
        path: PathBuf::new(),
        options: Options { separator: ',', quote: Some('"'), header: true, empty_null: true },
        preview: None,
        map: vec![],
        picking: 0,
        widths: vec![],
        grid: R::default(),
        scroll: (0.0, 0.0),
        grab: 0.0,
        error: None,
        seq: 0,
        job: None,
        tx: tx.clone(),
        rx,
        done: false,
        source,
        schema,
        table,
    };
    let (id, schema, table, notify) = (d.source.id.clone(), d.schema.clone(), d.table.clone(), a.notify());
    e.spawn(async move {
        let r = db.table_details(&id, &schema, &table).await.map(|t| t.columns).map_err(engine::msg);
        let _ = tx.send(Msg::Columns(r));
        notify();
    });
    if let Some(p) = file {
        d.file.set(p.to_string_lossy());
        d.load(a, true);
    }
    a.open_dialog(Box::new(d));
}

/// `1234567` as `1,234,567`.
fn grouped(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl ImportDialog {
    /// Reads the start of the file again; `fresh` for another file, whose separator is guessed.
    fn load(&mut self, a: &App, fresh: bool) {
        let path = PathBuf::from(self.file.text.trim().trim_matches('"'));
        if fresh && path == self.path {
            return;
        }
        if !path.is_file() {
            (self.path, self.preview, self.error) = (PathBuf::new(), None, None);
            self.map.clear();
            return;
        }
        self.path = path.clone();
        self.seq += 1;
        let (seq, options, tx, notify) = (self.seq, self.options, self.tx.clone(), a.notify());
        let separator = (!fresh).then_some(options.separator);
        engine(a.notify()).spawn(async move {
            let r = tokio::task::spawn_blocking(move || importcsv::preview(&path, &options, separator, PREVIEW_ROWS + 1)).await;
            let _ = tx.send(Msg::Preview(seq, r.unwrap_or_else(|e| Err(e.to_string()))));
            notify();
        });
    }

    fn remap(&mut self) {
        let Some(first) = self.preview.as_ref().and_then(|p| p.records.first()) else { return self.map.clear() };
        let names: Vec<String> = self.columns.iter().map(|c| c.name.clone()).collect();
        self.map = map_columns(&first.cells, self.options.header, &names);
        self.widths.clear();
        self.scroll = (0.0, 0.0);
    }

    fn mapped(&self) -> usize {
        self.map.iter().flatten().count()
    }

    /// Columns the server will ask for.
    fn missing(&self) -> Vec<&str> {
        let used = |i: usize| self.map.contains(&Some(i));
        // SQLite fills an integer key by itself.
        let own = |c: &ColumnInfo| self.source.driver == DbDriver::Sqlite && c.primary_key;
        self.columns.iter().enumerate().filter(|(i, c)| !c.nullable && c.default.is_none() && !own(c) && !used(*i)).map(|(_, c)| c.name.as_str()).collect()
    }

    fn data_rows(&self) -> usize {
        self.preview.as_ref().map_or(0, |p| p.records.len().saturating_sub(usize::from(self.options.header)).min(PREVIEW_ROWS))
    }

    fn ready(&self) -> bool {
        self.job.is_none() && self.mapped() > 0 && self.data_rows() > 0
    }

    fn start(&mut self, a: &App) {
        if !self.ready() {
            return;
        }
        self.error = None;
        let (map, columns): (Vec<usize>, Vec<String>) = self.map.iter().enumerate().filter_map(|(i, c)| Some((i, self.columns.get((*c)?)?.name.clone()))).unzip();
        let job = Job { cancel: CancellationToken::new(), rows: Arc::default(), bytes: Arc::default(), started: Instant::now() };
        let (cancel, rows, bytes) = (job.cancel.clone(), job.rows.clone(), job.bytes.clone());
        self.job = Some(job);
        let (db, id, schema, table) = (self.db.clone(), self.source.id.clone(), self.schema.clone(), self.table.clone());
        let (path, options, tx, notify) = (self.path.clone(), self.options, self.tx.clone(), a.notify());
        engine(a.notify()).spawn(async move {
            let (batches, receiver) = tokio::sync::mpsc::channel(2);
            tokio::task::spawn_blocking(move || importcsv::feed(&path, &options, &map, &bytes, |b| batches.blocking_send(b).is_ok()));
            // Ten repaints a second are enough for the progress.
            let (start, last) = (Instant::now(), AtomicU64::new(0));
            let progress = || {
                let now = start.elapsed().as_millis() as u64;
                if now >= last.load(Ordering::Relaxed) + 100 {
                    last.store(now, Ordering::Relaxed);
                    notify();
                }
            };
            let r = db.import_rows(&id, &schema, &table, columns, receiver, &rows, &progress, &cancel).await;
            let _ = tx.send(Msg::Done(r));
            notify();
        });
    }

    fn finished(&mut self, a: &mut App, r: Result<u64, ImportError>) {
        let Some(job) = self.job.take() else { return };
        match r {
            Ok(n) => {
                let took = super::sqltext::duration(job.started.elapsed().as_secs_f64() * 1000.0);
                a.notice(format!("{} row{} imported into {}", grouped(n), if n == 1 { "" } else { "s" }, self.table), format!("In {took}, from {}", self.path.display()), 0, vec![]);
                let (id, schema, table) = (self.source.id.clone(), self.schema.clone(), self.table.clone());
                a.panel::<super::output::Output, _>(Tool::DatabaseOutput, |o, a| o.table_changed(a, &id, &schema, &table));
                self.done = true;
            }
            Err(e) if e.cancelled => self.error = Some("Cancelled. Nothing was imported.".into()),
            Err(e) => self.error = Some(format!("Nothing was imported. {e}")),
        }
    }

    fn layout(&mut self, a: &App) {
        let Some(p) = &self.preview else { return };
        let n = p.records.iter().map(|r| r.cells.len()).max().unwrap_or(0);
        if self.widths.len() == n {
            return;
        }
        let cw = a.gfx.measure("0", Font::Code12);
        self.widths = (0..n)
            .map(|c| {
                let chars = p.records.iter().take(30).filter_map(|r| r.cells.get(c)).map(|v| v.chars().take(40).count()).max().unwrap_or(0);
                let name = self.map.get(c).copied().flatten().and_then(|i| self.columns.get(i)).map_or(0.0, |c| a.gfx.measure(&c.name, Font::Ui13));
                (chars as f32 * cw + 16.0).max(name + 46.0).clamp(110.0, 280.0)
            })
            .collect();
    }

    fn clamp(&mut self) {
        let w: f32 = self.widths.iter().sum();
        let h = self.data_rows() as f32 * ROW;
        self.scroll.0 = self.scroll.0.clamp(0.0, (w - self.grid.w).max(0.0));
        self.scroll.1 = self.scroll.1.clamp(0.0, (h - (self.grid.h - HEAD - 12.0)).max(0.0));
    }

    /// Track and thumb of the horizontal scroll bar.
    fn bar(&self) -> Option<(R, R)> {
        let w: f32 = self.widths.iter().sum();
        let track = R::new(self.grid.x, self.grid.b() - 10.0, self.grid.w, 8.0);
        let k = track.w / w;
        (w > track.w).then(|| (track, R::new(track.x + self.scroll.0 * k, track.y, (track.w * k).max(30.0), 6.0)))
    }

    fn paint_preview(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        self.grid = r;
        a.gfx.fill_round(r, 4.0, t.input_bg);
        self.layout(a);
        self.clamp();
        a.push_hit(r, Hit::Dialog(GRID));
        let rows = self.data_rows();
        let Some(p) = self.preview.take().filter(|p| !p.records.is_empty()) else {
            let text = if self.path.as_os_str().is_empty() { "Choose a file to see its first rows" } else if self.error.is_some() { "" } else { "The file has no rows" };
            a.gfx.text(text, r, Font::Ui13, t.fg_muted, Align::Center);
            return a.gfx.stroke_round(r, 4.0, t.border_popup, 1.0);
        };
        let header = usize::from(self.options.header);
        a.gfx.clip(r.inset(1.0, 1.0));
        a.gfx.fill(R::new(r.x, r.y, r.w, HEAD), t.elev);
        let mut x = r.x - self.scroll.0;
        for (c, w) in self.widths.iter().copied().enumerate() {
            if x + w > r.x && x < r.r() {
                let name = if header == 1 { p.records[0].cells.get(c).cloned().unwrap_or_default() } else { format!("Column {}", c + 1) };
                let to = self.map.get(c).copied().flatten().and_then(|i| self.columns.get(i));
                a.gfx.text(&name.replace(['\r', '\n'], " "), R::new(x + 8.0, r.y + 3.0, w - 14.0, 22.0), Font::Ui13, if to.is_some() { t.fg_strong } else { t.fg_muted }, Align::Left);
                a.ui_combo(R::new(x + 4.0, r.y + 27.0, w - 9.0, 26.0), to.map_or("<skip>", |c| c.name.as_str()), Hit::Dialog(COLUMN + c as u32));
                let body = R::new(r.x, r.y + HEAD, r.w, r.h - HEAD);
                a.gfx.clip(body);
                let first = (self.scroll.1 / ROW) as usize;
                for i in first..rows.min(first + (body.h / ROW) as usize + 2) {
                    let cell = R::new(x + 8.0, body.y + i as f32 * ROW - self.scroll.1, w - 14.0, ROW);
                    let (text, muted) = match p.records[i + header].cells.get(c).map(String::as_str) {
                        Some("") | None if self.options.empty_null => ("<null>".into(), true),
                        v => (v.unwrap_or_default().chars().take(80).map(|c| if c.is_control() { ' ' } else { c }).collect::<String>(), to.is_none()),
                    };
                    a.gfx.text(&text, cell, Font::Code12, if muted { t.fg_faint } else { t.fg_editor }, Align::Left);
                    a.gfx.fill(R::new(x, cell.b() - 1.0, w, 1.0), t.border);
                }
                a.gfx.unclip();
                a.gfx.fill(R::new(x + w - 1.0, r.y, 1.0, (HEAD + rows as f32 * ROW).min(r.h)), t.border);
            }
            x += w;
        }
        a.gfx.fill(R::new(r.x, r.y + HEAD - 1.0, r.w, 1.0), t.border);
        self.preview = Some(p);
        if let Some((track, thumb)) = self.bar() {
            a.gfx.fill_round(thumb, 3.0, t.scrollbar_thumb);
            a.push_hit(track, Hit::Dialog(BAR));
        }
        a.gfx.unclip();
        a.ui_vscroll(R::new(r.x, r.y + HEAD, r.w, r.h - HEAD), rows as f32 * ROW, self.scroll.1, None);
        a.gfx.stroke_round(r, 4.0, t.border_popup, 1.0);
    }

    fn paint_status(&self, a: &mut App, r: R) {
        let t = a.theme;
        if let Some(j) = &self.job {
            let (rows, bytes) = (j.rows.load(Ordering::Relaxed), j.bytes.load(Ordering::Relaxed));
            let size = self.preview.as_ref().map_or(0, |p| p.size).max(1);
            let k = (bytes as f64 / size as f64).min(1.0) as f32;
            let text = if j.cancel.is_cancelled() {
                "Rolling back…".to_owned()
            } else {
                format!("{} rows sent, {}% of the file read", grouped(rows), (k * 100.0) as u32)
            };
            a.gfx.text(&text, R::new(r.x, r.y, r.w, 22.0), Font::Ui13, t.fg_strong, Align::Left);
            let bar = R::new(r.x, r.y + 28.0, r.w, 4.0);
            a.gfx.fill_round(bar, 2.0, t.border_popup);
            a.gfx.fill_round(R::new(bar.x, bar.y, (bar.w * k).max(4.0), bar.h), 2.0, t.accent);
        } else if let Some(e) = &self.error {
            a.gfx.icon(icons::ERROR, t.dark, r.x, r.y + 2.0, 16.0);
            a.gfx.clip(r);
            a.gfx.paragraph(e, R::new(r.x + 24.0, r.y, r.w - 24.0, r.h), Font::Ui13, t.danger);
            a.gfx.unclip();
        } else if self.preview.is_some() && !self.columns.is_empty() {
            let missing = self.missing();
            let text = if self.mapped() == 0 { "No column of the file matches the table: choose the columns above.".into() } else { format!("{} of {} file columns go into the table; {} table columns keep their default.", self.mapped(), self.map.len(), self.columns.len() - self.mapped()) };
            a.gfx.text(&text, R::new(r.x, r.y, r.w, 20.0), Font::Ui13, t.fg_muted, Align::Left);
            if !missing.is_empty() && self.mapped() > 0 {
                a.gfx.icon(icons::WARNING, t.dark, r.x, r.y + 24.0, 16.0);
                a.gfx.text(&format!("Required, but not in the file: {}", missing.join(", ")), R::new(r.x + 22.0, r.y + 22.0, r.w - 22.0, 20.0), Font::Ui13, t.warning, Align::Left);
            }
        }
    }
}

impl Dialog for ImportDialog {
    fn title(&self) -> String {
        let name = if self.schema.is_empty() { self.table.clone() } else { format!("{}.{}", self.schema, self.table) };
        format!("Import Data into {name}")
    }
    fn size(&self) -> (f32, f32) {
        (860.0, 560.0)
    }
    fn min_size(&self) -> (f32, f32) {
        (560.0, 420.0)
    }
    fn done(&self) -> bool {
        self.done
    }
    fn closing(&mut self, _: &mut App) -> bool {
        // The server is rolling back until the answer comes.
        if let Some(j) = &self.job {
            j.cancel.cancel();
        }
        self.job.is_none()
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn poll(&mut self, a: &mut App) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Columns(Ok(c)) => {
                    self.columns = c;
                    self.remap();
                }
                Msg::Columns(Err(e)) => self.error = Some(e),
                Msg::Preview(seq, r) if seq == self.seq => match r {
                    Ok(p) => {
                        self.options.separator = p.separator.unwrap_or(self.options.separator);
                        self.preview = Some(p);
                        self.error = None;
                        self.remap();
                    }
                    Err(e) => {
                        (self.preview, self.error) = (None, Some(e));
                        self.map.clear();
                    }
                },
                Msg::Preview(..) => {}
                Msg::Done(r) => self.finished(a, r),
            }
        }
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let (x, w) = (b.x + 16.0, b.w - 32.0);
        let label = |a: &App, x: f32, y: f32, s: &str| a.gfx.text(s, R::new(x, y, 80.0, 28.0), Font::Ui13, t.fg_strong, Align::Left);
        let mut y = b.y + 12.0;
        label(a, x, y, "File:");
        self.file_r = R::new(x + 80.0, y, w - 112.0, 28.0);
        a.ui_field(&mut self.file, self.file_r, self.job.is_none(), Hit::Dialog(FILE));
        a.ui_icon_button(b.r() - 40.0, y + 2.0, ic::FOLDER, Hit::Dialog(BROWSE), self.job.is_none());
        y += 38.0;
        label(a, x, y, "Separator:");
        let name = SEPARATORS.iter().find(|s| s.0 == self.options.separator).map_or("Comma", |s| s.1);
        a.ui_combo(R::new(x + 80.0, y, 130.0, 28.0), name, Hit::Dialog(SEPARATOR));
        label(a, x + 234.0, y, "Quote:");
        let name = QUOTES.iter().find(|q| q.0 == self.options.quote).map_or("None", |q| q.1);
        a.ui_combo(R::new(x + 284.0, y, 140.0, 28.0), name, Hit::Dialog(QUOTE));
        if let Some(e) = self.preview.as_ref().and_then(|p| p.encoding) {
            a.gfx.text(&format!("Encoding: {}", e.label()), R::new(x + 448.0, y, w - 448.0, 28.0), Font::Ui13, t.fg_muted, Align::Left);
        }
        y += 36.0;
        a.ui_checkbox(x + 80.0, y, "First row is header (columns matched by name)", self.options.header, Hit::Dialog(HEADER));
        a.ui_checkbox(x + 420.0, y, "Treat empty values as NULL", self.options.empty_null, Hit::Dialog(EMPTY));
        y += 32.0;
        let foot = b.b() - 40.0;
        let status = R::new(x, foot - 70.0, w, 62.0);
        self.paint_preview(a, R::new(x, y, w, status.y - 10.0 - y));
        self.paint_status(a, status);
        let cw = a.button_w("Cancel");
        a.ui_button(R::new(b.r() - 16.0 - cw, foot, cw, 28.0), "Cancel", false, self.job.as_ref().is_none_or(|j| !j.cancel.is_cancelled()), Hit::Dialog(CANCEL));
        let iw = a.button_w("Import");
        a.ui_button(R::new(b.r() - 26.0 - cw - iw, foot, iw, 28.0), "Import", true, self.ready(), Hit::Dialog(IMPORT));
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        if self.job.is_some() {
            if id == CANCEL {
                self.closing(a);
            }
            return;
        }
        let item = |label: &str, id: u32| MenuItem::new(label, Action::Dialog(id));
        let below = a.hit_rect(Hit::Dialog(id));
        match id {
            FILE => self.file.click(a, self.file_r, x, y, crate::win::input::mods().shift, clicks),
            BROWSE => {
                if let Some(p) = sys::pick(a.hwnd, false) {
                    self.file.set(p.to_string_lossy());
                    self.load(a, true);
                }
            }
            SEPARATOR => {
                let items = SEPARATORS.iter().enumerate().map(|(i, s)| item(s.1, SEPARATOR_AT + i as u32).checked(s.0 == self.options.separator)).collect();
                a.open_menu_below(items, below);
            }
            QUOTE => {
                let items = QUOTES.iter().enumerate().map(|(i, q)| item(q.1, QUOTE_AT + i as u32).checked(q.0 == self.options.quote)).collect();
                a.open_menu_below(items, below);
            }
            HEADER => {
                self.options.header = !self.options.header;
                self.remap();
            }
            EMPTY => self.options.empty_null = !self.options.empty_null,
            IMPORT => self.start(a),
            CANCEL => self.done = true,
            BAR => {
                if let Some((track, thumb)) = self.bar() {
                    self.grab = if thumb.contains(x, thumb.y) { x - thumb.x } else { thumb.w / 2.0 };
                    self.scroll.0 = (x - self.grab - track.x) * self.widths.iter().sum::<f32>() / track.w;
                }
            }
            COLUMN..SKIP => {
                self.picking = (id - COLUMN) as usize;
                let now = self.map.get(self.picking).copied().flatten();
                let mut items = vec![item("<skip>", SKIP).checked(now.is_none()), MenuItem::sep()];
                items.extend(self.columns.iter().enumerate().map(|(i, c)| {
                    let mut m = item(&c.name, SKIP + 1 + i as u32).checked(now == Some(i));
                    m.shortcut = c.data_type.clone();
                    m
                }));
                a.open_menu_below(items, below);
            }
            _ => {}
        }
    }
    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            SEPARATOR_AT..QUOTE_AT => {
                if let Some(s) = SEPARATORS.get((id - SEPARATOR_AT) as usize) {
                    self.options.separator = s.0;
                    self.load(a, false);
                }
            }
            QUOTE_AT..COLUMN => {
                if let Some(q) = QUOTES.get((id - QUOTE_AT) as usize) {
                    self.options.quote = q.0;
                    self.load(a, false);
                }
            }
            SKIP.. => {
                let to = (id - SKIP).checked_sub(1).map(|i| i as usize);
                // A table column takes one file column.
                self.map.iter_mut().filter(|m| to.is_some() && **m == to).for_each(|m| *m = None);
                if let Some(m) = self.map.get_mut(self.picking) {
                    *m = to;
                }
            }
            _ => {}
        }
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        match a.pressed {
            Some(Hit::Dialog(FILE)) => self.file.click(a, self.file_r, x, y, true, 1),
            Some(Hit::Dialog(BAR)) => {
                if let Some((track, _)) = self.bar() {
                    self.scroll.0 = (x - self.grab - track.x) * self.widths.iter().sum::<f32>() / track.w;
                }
            }
            _ => {}
        }
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) {
        if crate::win::input::mods().shift { self.scroll.0 += lines * 40.0 } else { self.scroll.1 += lines * ROW }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        if self.job.is_some() {
            // Escape: `closing` cancels and keeps the dialog.
            if vk == 0x1B {
                self.closing(a);
            }
            return true;
        }
        let used = self.file.key(vk, m, a.hwnd);
        if used {
            self.load(a, true);
        }
        used
    }
    fn char(&mut self, a: &mut App, ch: char) -> bool {
        let used = self.job.is_none() && self.file.char(ch);
        if used {
            self.load(a, true);
        }
        used
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == FILE
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        (id == BROWSE).then(|| ("Choose File…".into(), ""))
    }
}

#[cfg(test)]
impl ImportDialog {
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub fn mapping(&self) -> Vec<Option<&str>> {
        self.map.iter().map(|m| m.map(|i| self.columns[i].name.as_str())).collect()
    }
    pub fn running(&self) -> bool {
        self.job.is_some()
    }
    pub fn sent(&self) -> u64 {
        self.job.as_ref().map_or(0, |j| j.rows.load(Ordering::Relaxed))
    }
    pub fn is_ready(&self) -> bool {
        self.ready()
    }
}
