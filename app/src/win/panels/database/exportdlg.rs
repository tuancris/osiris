//! The Export Data dialog: format and options on the left, a live preview on the right; copies to
//! the clipboard or writes a file, page by page when all rows are wanted.

use super::dbicons as ic;
use super::engine::{self, Inbox, engine};
use super::export::{CsvStyle, Format, Table};
use super::output::Msg;
use super::view::{DataView, Loaded, Origin, Request, read};
use super::{data::Page, grid::Rows, sqltext::safe_name};
use crate::win::app::{App, Hit, Tool};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::menu::{Action, MenuItem};
use crate::win::panel::Dialog;
use crate::win::sys;
use crate::win::ui::TextField;
use ide_db::DbManager;
use std::any::Any;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const PREVIEW_ROWS: usize = 100;
const FORMAT: u32 = 1;
const HEADER: u32 = 2;
const FILE: u32 = 3;
const BROWSE: u32 = 4;
const COPY: u32 = 5;
const EXPORT: u32 = 6;
const CANCEL: u32 = 7;
const PREVIEW: u32 = 8;
const PAGE: u32 = 9;
const ALL: u32 = 10;
const SEPARATOR: u32 = 11;
const QUOTE_ALL: u32 = 12;
const EXCEL: u32 = 13;
const FORMATS: u32 = 20;
const SEPARATORS: u32 = 40;
const SEPARATOR_NAMES: [(char, &str); 3] = [(',', "Comma"), (';', "Semicolon"), ('|', "Pipe")];

type Everything = (Arc<DbManager>, String, Origin, Request);

pub struct ExportDialog {
    source: String,
    table: Arc<Table>,
    all: Option<Everything>,
    everything: bool,
    format: Format,
    header: bool,
    csv: CsvStyle,
    file: TextField,
    file_r: R,
    preview: Vec<String>,
    scroll: f32,
    done: bool,
}

/// Opens the dialog for the rows of a view, with the toolbar's extractor.
pub fn open(a: &mut App, v: &DataView) {
    let Some(table) = v.table() else { return };
    let format = v.extractor();
    let dir = crate::state::get("db.export_dir").map(PathBuf::from).filter(|p| p.is_dir());
    let dir = dir.or_else(|| std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)).unwrap_or_default();
    let name = safe_name(v.title.trim_matches(|c| matches!(c, '"' | '`' | '[' | ']')));
    let source = match &v.origin {
        Origin::Table { schema, table } if !schema.is_empty() => format!("{schema}.{table}"),
        Origin::Table { table, .. } => table.clone(),
        Origin::Query { sql, .. } | Origin::Plan { sql, .. } => sql.split_whitespace().collect::<Vec<_>>().join(" "),
    };
    let mut d = ExportDialog {
        source,
        csv: table.csv,
        table: Arc::new(table),
        all: v.all_rows(),
        everything: false,
        format,
        header: true,
        file: TextField::new(dir.join(format!("{name}.{}", format.extension())).to_string_lossy()),
        file_r: R::default(),
        preview: vec![],
        scroll: 0.0,
        done: false,
    };
    d.refresh();
    a.open_dialog(Box::new(d));
}

/// Writes rows as they are read; the file appears under its name only when it is complete.
struct FileWriter {
    out: std::io::BufWriter<std::fs::File>,
    part: PathBuf,
    path: PathBuf,
    format: Format,
    header: bool,
    rows: usize,
    first: bool,
}

impl FileWriter {
    fn create(path: &Path, format: Format, header: bool) -> std::io::Result<Self> {
        let mut name = path.file_name().unwrap_or_default().to_owned();
        name.push(".part");
        let part = path.with_file_name(name);
        let out = std::io::BufWriter::new(std::fs::File::create(&part)?);
        Ok(Self { out, part, path: path.into(), format, header, rows: 0, first: true })
    }

    fn write(&mut self, t: &Table) -> std::io::Result<()> {
        if t.rows.is_empty() && !self.first {
            return Ok(());
        }
        let text = t.text(self.format, self.header && self.first);
        let (body, separator) = match self.format {
            Format::Json => (text.trim_start_matches("[\n").trim_end_matches("\n]").trim_start_matches("[]"), ",\n"),
            Format::Csv => (text.as_str(), "\r\n"),
            // Header and rule only once.
            Format::Markdown if !self.first => (text.splitn(3, '\n').nth(2).unwrap_or_default(), "\n"),
            _ => (text.as_str(), "\n"),
        };
        if self.first && self.format == Format::Csv && t.csv.bom {
            self.out.write_all(b"\xEF\xBB\xBF")?;
        }
        if self.first && self.format == Format::Json {
            self.out.write_all(b"[\n")?;
        } else if !self.first {
            self.out.write_all(separator.as_bytes())?;
        }
        self.out.write_all(body.as_bytes())?;
        self.first = false;
        self.rows += t.rows.len();
        Ok(())
    }

    fn finish(mut self) -> std::io::Result<usize> {
        let end = match self.format {
            Format::Json => "\n]\n",
            Format::Csv => "\r\n",
            _ => "\n",
        };
        self.out.write_all(end.as_bytes())?;
        self.out.flush()?;
        std::fs::rename(&self.part, &self.path)?;
        Ok(self.rows)
    }
}

/// Writes `table`, or all rows of `all`, to `path`; the number of rows written.
async fn export(table: Arc<Table>, all: Option<Everything>, format: Format, header: bool, path: &Path) -> Result<usize, String> {
    let io = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut w = FileWriter::create(path, format, header).map_err(io)?;
    let part = w.part.clone();
    let result = async {
        let Some((db, source, origin, mut r)) = all else {
            w.write(&table).map_err(io)?;
            return w.finish().map_err(io);
        };
        let cancel = ide_core::CancellationToken::new();
        loop {
            let mut page = match read(&db, &source, &origin, &r, &cancel).await.map_err(engine::msg)? {
                Loaded::Table(p) => Page::table(p, r.offset),
                Loaded::Query(q) => Page::query(q, r.offset),
            };
            if table.driver == ide_db::DbDriver::Postgres {
                page.name_booleans();
            }
            let mut rows = page.extract_all(0..page.len(), table.target.clone(), table.driver);
            rows.csv = table.csv;
            w.write(&rows).map_err(io)?;
            if !page.result.has_more || page.loaded() == 0 {
                return w.finish().map_err(io);
            }
            r.offset += page.loaded() as u64;
        }
    }
    .await;
    if result.is_err() {
        let _ = std::fs::remove_file(part);
    }
    result
}

impl ExportDialog {
    fn refresh(&mut self) {
        let rows = self.table.rows.iter().take(PREVIEW_ROWS);
        // Long values are cut: the preview shows the shape, not the data.
        let cut = |v: &Option<String>| v.as_ref().map(|v| if v.len() > 200 { v.chars().take(200).chain(['…']).collect() } else { v.clone() });
        let sample = Table { rows: rows.map(|r| r.iter().map(cut).collect()).collect(), columns: self.table.columns.clone(), target: self.table.target.clone(), driver: self.table.driver, csv: self.csv };
        self.preview = sample.text(self.format, self.header).lines().map(|l| l.replace('\t', "    ")).collect();
        let more = self.table.rows.len().saturating_sub(PREVIEW_ROWS);
        if more > 0 {
            self.preview.push(format!("… {more} more rows"));
        }
        self.scroll = 0.0;
    }

    /// The rows with the chosen CSV style, which is kept for the next time.
    fn styled(&self) -> Arc<Table> {
        crate::state::set("db.csv", &self.csv.store());
        if self.table.csv == self.csv { self.table.clone() } else { Arc::new(Table { csv: self.csv, ..(*self.table).clone() }) }
    }

    fn header_applies(&self) -> bool {
        matches!(self.format, Format::Csv | Format::Tsv)
    }

    fn to_file(&mut self, a: &mut App) {
        let text = self.file.text.trim();
        if text.is_empty() {
            return;
        }
        let path = PathBuf::from(text);
        if !path.is_absolute() {
            return a.flash("Enter the full path of the output file");
        }
        let all = self.all.take().filter(|_| self.everything && self.format != Format::Where);
        let (table, format, header) = (self.styled(), self.format, self.header);
        if let Some(dir) = path.parent() {
            crate::state::set("db.export_dir", &dir.to_string_lossy());
        }
        engine(a.notify()).run(Inbox::Output, async move {
            let r = export(table, all, format, header, &path).await;
            Msg::Exported(path, r)
        });
        self.done = true;
    }
}

impl Dialog for ExportDialog {
    fn title(&self) -> String {
        "Export Data".into()
    }
    fn size(&self) -> (f32, f32) {
        (860.0, 520.0)
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let (x, w) = (b.x + 16.0, 330.0);
        let label = |a: &App, y: f32, s: &str| a.gfx.text(s, R::new(x, y, w, 20.0), Font::Ui13, t.fg_strong, Align::Left);
        let mut y = b.y + 12.0;
        label(a, y, "Source:");
        a.gfx.text(&self.source, R::new(x, y + 22.0, w, 22.0), Font::Ui13, t.fg_muted, Align::Left);
        y += 54.0;
        label(a, y, "Extractor:");
        a.ui_combo(R::new(x, y + 24.0, w, 28.0), self.format.label(), Hit::Dialog(FORMAT));
        y += 64.0;
        if self.header_applies() {
            a.ui_checkbox(x, y, "Add column header", self.header, Hit::Dialog(HEADER));
            y += 32.0;
        }
        if self.format == Format::Csv {
            a.ui_checkbox(x, y, "Quote all values", self.csv.quote_all, Hit::Dialog(QUOTE_ALL));
            a.ui_checkbox(x + 150.0, y, "BOM (for Excel)", self.csv.bom, Hit::Dialog(EXCEL));
            y += 32.0;
            label(a, y, "Separator:");
            let name = SEPARATOR_NAMES.iter().find(|s| s.0 == self.csv.separator).map_or("", |s| s.1);
            a.ui_combo(R::new(x, y + 24.0, w, 28.0), name, Hit::Dialog(SEPARATOR));
            y += 64.0;
        }
        if self.all.is_some() && self.format != Format::Where {
            label(a, y, "Rows:");
            let page = format!("This page ({})", self.table.rows.len());
            let pw = a.button_w(&page) + 8.0;
            a.ui_button(R::new(x, y + 24.0, pw, 28.0), &page, false, true, Hit::Dialog(PAGE));
            a.ui_button(R::new(x + pw + 8.0, y + 24.0, 90.0, 28.0), "All rows", false, true, Hit::Dialog(ALL));
            let on = if self.everything { R::new(x + pw + 8.0, y + 24.0, 90.0, 28.0) } else { R::new(x, y + 24.0, pw, 28.0) };
            a.gfx.stroke_round(on, 4.0, t.accent, 2.0);
            y += 64.0;
        }
        label(a, y, "Output file:");
        self.file_r = R::new(x, y + 24.0, w - 34.0, 28.0);
        a.ui_field(&mut self.file, self.file_r, true, Hit::Dialog(FILE));
        a.ui_icon_button(x + w - 28.0, y + 26.0, ic::FOLDER, Hit::Dialog(BROWSE), true);
        // Preview.
        let px = x + w + 20.0;
        let p = R::new(px, b.y + 36.0, b.r() - 16.0 - px, b.h - 36.0 - 56.0);
        a.gfx.text("Export preview:", R::new(px, b.y + 12.0, 200.0, 20.0), Font::Ui13, t.fg_strong, Align::Left);
        a.gfx.fill_round(p, 4.0, t.input_bg);
        a.gfx.stroke_round(p, 4.0, t.border_popup, 1.0);
        a.push_hit(p, Hit::Dialog(PREVIEW));
        let inner = p.inset(8.0, 6.0);
        a.gfx.clip(inner);
        let total = self.preview.len() as f32 * 18.0;
        self.scroll = self.scroll.clamp(0.0, (total - inner.h).max(0.0));
        let first = (self.scroll / 18.0) as usize;
        for (i, line) in self.preview.iter().enumerate().skip(first).take((inner.h / 18.0) as usize + 2) {
            let r = R::new(inner.x, inner.y + i as f32 * 18.0 - self.scroll, inner.w, 18.0);
            a.gfx.text(line, r, Font::Code12, t.fg_editor, Align::Left);
        }
        a.gfx.unclip();
        a.ui_vscroll(R::new(p.x, inner.y, p.w, inner.h), total, self.scroll, None);
        let y = b.b() - 40.0;
        let mut right = b.r() - 16.0;
        let buttons = [("Cancel", CANCEL, false), ("Copy to Clipboard", COPY, false), ("Export to File", EXPORT, true)];
        for (text, id, primary) in buttons {
            let w = a.button_w(text);
            right -= w;
            a.ui_button(R::new(right, y, w, 28.0), text, primary, !primary || !self.file.text.trim().is_empty(), Hit::Dialog(id));
            right -= 10.0;
        }
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            FORMAT => {
                let r = a.hit_rect(Hit::Dialog(FORMAT));
                let items = Format::ALL
                    .iter()
                    .enumerate()
                    .map(|(i, f)| MenuItem::new(f.label(), Action::Dialog(FORMATS + i as u32)).checked(*f == self.format))
                    .collect();
                a.open_menu_below(items, r);
            }
            HEADER => {
                self.header = !self.header;
                self.refresh();
            }
            QUOTE_ALL | EXCEL => {
                if id == EXCEL { self.csv.bom = !self.csv.bom } else { self.csv.quote_all = !self.csv.quote_all }
                self.refresh();
            }
            SEPARATOR => {
                let r = a.hit_rect(Hit::Dialog(SEPARATOR));
                let items = SEPARATOR_NAMES.iter().enumerate();
                let items = items.map(|(i, s)| MenuItem::new(s.1, Action::Dialog(SEPARATORS + i as u32)).checked(s.0 == self.csv.separator)).collect();
                a.open_menu_below(items, r);
            }
            FILE => self.file.click(a, self.file_r, x, y, crate::win::input::mods().shift, clicks),
            BROWSE => {
                let name = Path::new(self.file.text.trim()).file_name().unwrap_or_default().to_string_lossy().into_owned();
                if let Some(p) = sys::save_path(a.hwnd, "Export Data", &name) {
                    self.file.set(p.to_string_lossy());
                }
            }
            PAGE | ALL => self.everything = id == ALL,
            COPY => {
                let (table, format, header) = (self.styled(), self.format, self.header);
                engine(a.notify()).run(Inbox::Output, async move { Msg::Clip(table.text(format, header)) });
                self.done = true;
            }
            EXPORT => self.to_file(a),
            CANCEL => self.done = true,
            _ => {}
        }
    }
    fn action(&mut self, _: &mut App, id: u32) {
        if let Some(s) = SEPARATOR_NAMES.get(id.wrapping_sub(SEPARATORS) as usize) {
            self.csv.separator = s.0;
            return self.refresh();
        }
        if let Some(&f) = Format::ALL.get(id.wrapping_sub(FORMATS) as usize) {
            self.format = f;
            // The file follows the format's extension.
            let path = Path::new(self.file.text.trim()).with_extension(f.extension());
            self.file.set(path.to_string_lossy());
            self.refresh();
        }
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        if a.pressed == Some(Hit::Dialog(FILE)) {
            self.file.click(a, self.file_r, x, y, true, 1);
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        self.file.key(vk, m, a.hwnd)
    }
    fn char(&mut self, _: &mut App, ch: char) -> bool {
        self.file.char(ch)
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) {
        self.scroll = (self.scroll + lines * 18.0).max(0.0);
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == FILE
    }
}

/// Export finished: a notification with the file, or the error.
pub fn finished(a: &mut App, path: &Path, r: Result<usize, String>) {
    match r {
        Ok(n) => {
            let title = format!("{} exported", super::sqltext::rows_label(n));
            a.notice(title, path.to_string_lossy(), 0, vec![("Open File".into(), Action::Panel(Tool::DatabaseOutput, super::output::OPEN_EXPORT))]);
        }
        Err(e) => a.notice("Cannot export data", e, 2, vec![]),
    }
}
