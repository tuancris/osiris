//! A data view: the toolbar, the WHERE / ORDER BY bar, the grid with its pager and the value
//! panel. A table's view is an editor tab, a query result is a tab of Database Output.

use super::data::{Page, order_text, parse_order_by};
use super::dbicons as ic;
use super::engine::{self, Inbox, engine};
use super::export::{Format, Table, parse_tsv};
use super::grid::{self, Ev, Grid, Rows, Step};
use super::output::{Msg, Output};
use super::sqltext::{qualified, quote_ident, rows_label, sql_literal};
use super::value::{self, ValueEv, ValuePane};
use crate::icons::{self, Icon};
use crate::win::app::{App, Hit, Tool};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::menu::{Action, MenuItem};
use crate::win::sys;
use crate::win::ui::TextField;
use ide_core::CancellationToken;
use ide_db::{DataSource, DbDriver, DbManager, SortKey, TablePage};
use std::sync::Arc;
#[path = "viewplus.rs"]
mod plus;
pub use plus::Goto;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// Hit and menu ids of one view: `base + id`.
pub const IDS: u32 = 1000;
const REFRESH: u32 = 1;
const SEARCH: u32 = 2;
const ADD: u32 = 3;
const REMOVE: u32 = 4;
const REVERT: u32 = 5;
const SUBMIT: u32 = 6;
const FIRST: u32 = 7;
const PREVIOUS: u32 = 8;
const PAGE_SIZE: u32 = 9;
const NEXT: u32 = 10;
const EXTRACTOR: u32 = 11;
const EXPORT: u32 = 12;
const PANEL: u32 = 13;
const WHERE: u32 = 14;
const ORDER: u32 = 15;
const FIND: u32 = 16;
const FIND_PREVIOUS: u32 = 17;
const FIND_NEXT: u32 = 18;
const FIND_CLOSE: u32 = 19;
pub const GRID: u32 = 20;
const SPLIT: u32 = 21;
const ERROR_CLOSE: u32 = 22;
const STOP: u32 = 23;
/// The value panel's own ids follow.
const VALUE: u32 = 30;
const SIZES: u32 = 100;
const EXTRACTORS: u32 = 120;
const COPY_AS: u32 = 140;
const EXPORT_DIALOG: u32 = 160;
const COPY_TABLE: u32 = 161;
const EDIT: u32 = 180;
const SET_NULL: u32 = 181;
const SET_DEFAULT: u32 = 182;
const FILTER_BY: u32 = 183;
const COPY: u32 = 184;
const COPY_HEADER: u32 = 185;
const DELETE_SELECTED: u32 = 187;
const RESTORE: u32 = 188;
const REVERT_SELECTED: u32 = 189;
const SHOW_VALUE: u32 = 190;
const SHOW_AGGREGATES: u32 = 191;
const TRANSPOSE: u32 = 192;
pub const IMPORT: u32 = 200;
pub const AUTO: u32 = 201;
pub const PREVIEW: u32 = 202;
pub const COLUMNS: u32 = 203;
pub const COUNT: u32 = 204;
pub const CLONE: u32 = 205;
pub const PASTE_NEW: u32 = 206;
const SAVE_VALUE: u32 = 207;
const LOAD_VALUE: u32 = 208;
const HIDE_COLUMN: u32 = 209;
const GO_ROW: u32 = 210;
const HISTORY_WHERE: u32 = 211;
const HISTORY_ORDER: u32 = 212;
const PASTE: u32 = 213;
const AUTO_CUSTOM: u32 = 214;
const AUTO_PAUSE: u32 = 215;
/// Filter by ▸.
const FILTER_OPS: u32 = 220;
const AUTO_EVERY: u32 = 240;
const SUGGESTED: u32 = 250;
const HISTORY: u32 = 270;
/// Values of an enum or boolean cell; the last one is NULL.
pub const CHOICE: u32 = 300;
pub const RELATED: u32 = 600;

const PAGE_SIZES: [u64; 5] = [10, 100, 500, 1000, 5000];
const BAR_H: f32 = 32.0;
const PAGER_H: f32 = 30.0;

/// The tooltip of a view's control: name and shortcut.
pub fn tip(id: u32) -> Option<(&'static str, &'static str)> {
    Some(match id % IDS {
        REFRESH => ("Reload Page", "Ctrl+F5"),
        SEARCH => ("Search", "Ctrl+F"),
        ADD => ("Add Row", "Alt+Insert"),
        REMOVE => ("Delete Rows", "Ctrl+Y"),
        REVERT => ("Revert", "Ctrl+Alt+Z"),
        SUBMIT => ("Submit", "Ctrl+Enter"),
        STOP => ("Stop", ""),
        FIRST => ("First Page", ""),
        PREVIOUS => ("Previous Page", "Ctrl+Alt+Up"),
        NEXT => ("Next Page", "Ctrl+Alt+Down"),
        PAGE_SIZE => ("Page size", ""),
        EXTRACTOR => ("Data extractor", ""),
        EXPORT => ("Export Data", ""),
        PANEL => ("Show Value / Aggregates", ""),
        FIND_PREVIOUS => ("Previous Occurrence", "Shift+Enter"),
        FIND_NEXT => ("Next Occurrence", "Enter"),
        FIND_CLOSE => ("Close", "Escape"),
        IMPORT => ("Import Data from File…", ""),
        AUTO => ("Auto-Refresh", ""),
        PREVIEW => ("Preview Pending Changes", ""),
        COLUMNS => ("Columns", "Ctrl+F12"),
        COUNT => ("Count all rows", ""),
        HISTORY_WHERE => ("Filter History", "Down"),
        HISTORY_ORDER => ("Order by History", "Down"),
        _ => return None,
    })
}

#[derive(Clone, PartialEq, Debug)]
pub enum Origin {
    Table { schema: String, table: String },
    Query { sql: String, session: Session },
    /// How a statement would run.
    Plan { sql: String, session: Session },
}

impl Origin {
    pub fn sql(&self) -> &str {
        match self {
            Origin::Table { .. } => "",
            Origin::Query { sql, .. } | Origin::Plan { sql, .. } => sql,
        }
    }
}

/// Where a statement ran: its other pages come from there too.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Session {
    pub schema: Option<String>,
    /// The path of the SQL file.
    pub console: String,
}

/// A plan as rows: the operations as a tree, what they work on, and each property that occurs.
pub fn plan_table(nodes: Vec<ide_db::PlanNode>) -> ide_db::QueryResult {
    let column = |n: &str| ide_db::ResultColumn { name: n.into(), type_name: "TEXT".into() };
    let mut names: Vec<String> = Vec::new();
    for p in nodes.iter().flat_map(|n| &n.properties) {
        if !names.contains(&p.name) && names.len() < 16 {
            names.push(p.name.clone());
        }
    }
    let mut depth: Vec<usize> = Vec::new();
    let rows = nodes
        .iter()
        .map(|n| {
            let d = n.parent.and_then(|p| depth.get(p as usize)).map_or(0, |d| d + 1);
            depth.push(d);
            let mut row = vec![Some(format!("{}{}", "    ".repeat(d), n.operation)), Some(n.params.clone())];
            row.extend(names.iter().map(|w| n.properties.iter().find(|p| p.name == *w).map(|p| p.value.clone())));
            row
        })
        .collect();
    let columns = ["Operation", "Params"].into_iter().chain(names.iter().map(String::as_str)).map(column).collect();
    ide_db::QueryResult { statement: String::new(), columns, rows, affected: None, has_more: false, elapsed_ms: 0.0, execution_ms: 0.0, truncated: vec![] }
}

/// What a page shows.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Request {
    pub offset: u64,
    pub limit: u64,
    pub filter: String,
    pub sort: Vec<SortKey>,
}

pub enum Loaded {
    Table(TablePage),
    Query(ide_db::QueryResult),
}

pub enum Reply {
    Page(Request, Result<Loaded, String>),
    Applied(Result<u64, String>),
    /// Keys that point to the table and values of its enums.
    Relations(ide_db::grid::TableRelations),
    Count(Result<u64, String>),
    /// The statements Submit would run.
    Statements(Result<Vec<String>, String>),
}

/// Reads one page of a table or a query.
pub async fn read(db: &DbManager, source: &str, origin: &Origin, r: &Request, cancel: &CancellationToken) -> ide_core::IdeResult<Loaded> {
    match origin {
        Origin::Table { schema, table } => {
            let filter = Some(r.filter.as_str()).filter(|f| !f.is_empty());
            db.table_page(source, schema, table, filter, &r.sort, r.offset, r.limit, cancel).await.map(Loaded::Table)
        }
        Origin::Query { sql, session } => {
            let console = (!session.console.is_empty()).then(|| ide_db::ConsoleId::new("osiris", &session.console));
            db.execute_in_console(source, sql, r.offset as usize, r.limit as usize, cancel, session.schema.as_deref(), console).await.map(Loaded::Query)
        }
        Origin::Plan { sql, session } => {
            let console = (!session.console.is_empty()).then(|| ide_db::ConsoleId::new("osiris", &session.console));
            db.explain_in_console(source, sql, cancel, session.schema.as_deref(), console).await.map(|n| Loaded::Query(plan_table(n)))
        }
    }
}

/// Whether running the statement again only reads, so its other pages may be fetched.
fn repeatable(sql: &str) -> bool {
    let lower = sql.to_ascii_lowercase();
    let mut words = lower.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty());
    match words.next() {
        Some("select" | "values" | "table" | "show" | "describe" | "explain") => true,
        Some("with") => !words.any(|w| matches!(w, "insert" | "update" | "delete" | "merge")),
        _ => false,
    }
}

/// The CSV options chosen in Export Data.
fn csv_style() -> super::export::CsvStyle {
    super::export::CsvStyle::load(&crate::state::get("db.csv").unwrap_or_default())
}

/// The table a simple query reads, as written, for SQL Inserts and the export's file name.
fn query_table(sql: &str) -> Option<String> {
    let words: Vec<&str> = sql.split_whitespace().collect();
    let i = words.iter().position(|w| w.eq_ignore_ascii_case("from"))?;
    let name = words.get(i + 1)?.trim_end_matches([';', ',', ')']);
    (!name.is_empty() && !name.starts_with('(')).then(|| name.to_owned())
}

/// The keyboard focus inside the view.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Pane {
    #[default]
    Grid,
    Where,
    Order,
    Find,
    Value,
}

pub struct DataView {
    pub id: u32,
    pub title: String,
    pub source: DataSource,
    pub origin: Origin,
    /// The console file a query result belongs to.
    pub console: Option<std::path::PathBuf>,
    db: Arc<DbManager>,
    pub page: Option<Page>,
    pub grid: Grid,
    value: ValuePane,
    value_w: f32,
    now: Request,
    filter: TextField,
    order: TextField,
    find: Option<TextField>,
    not_found: bool,
    pane: Pane,
    extractor: Format,
    error: Option<String>,
    notice: String,
    /// The request being answered; an older answer is dropped.
    seq: u64,
    busy: bool,
    cancel: CancellationToken,
    rect: R,
    filter_r: R,
    order_r: R,
    find_r: R,
    split_r: R,
    pressed: u32,
    /// A result tab that stays when its file runs again.
    pub pinned: bool,
    plus: plus::Plus,
}

impl Drop for DataView {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl DataView {
    pub fn new(a: &App, id: u32, source: DataSource, origin: Origin) -> Self {
        let db = engine(a.notify()).db(a.project.as_deref());
        let title = match &origin {
            Origin::Table { table, .. } => table.clone(),
            Origin::Query { sql, .. } => query_table(sql).unwrap_or_else(|| "Result".into()),
            Origin::Plan { .. } => "Query Plan".into(),
        };
        let limit = crate::state::get("db.max_rows").and_then(|s| s.parse::<u64>().ok()).unwrap_or(500).clamp(1, 50_000);
        let extractor = crate::state::get("db.extractor").and_then(|s| Format::ALL.into_iter().find(|f| f.label() == s));
        let mut filter = TextField::default();
        filter.bare = true;
        let mut order = TextField::default();
        order.bare = true;
        Self {
            id,
            title,
            source,
            origin,
            console: None,
            db,
            page: None,
            grid: Grid::default(),
            value: ValuePane::default(),
            value_w: 300.0,
            now: Request { limit, ..Default::default() },
            filter,
            order,
            find: None,
            not_found: false,
            pane: Pane::Grid,
            extractor: extractor.unwrap_or(Format::Csv),
            error: None,
            notice: String::new(),
            seq: 0,
            busy: false,
            cancel: CancellationToken::new(),
            rect: R::default(),
            filter_r: R::default(),
            order_r: R::default(),
            find_r: R::default(),
            split_r: R::default(),
            pressed: 0,
            pinned: false,
            plus: plus::Plus::default(),
        }
    }

    pub fn limit(&self) -> u64 {
        self.now.limit
    }

    fn base(&self) -> u32 {
        self.id * IDS
    }

    fn hit(&self, id: u32) -> Hit {
        Hit::Panel(Tool::DatabaseOutput, self.base() + id)
    }

    fn act(&self, id: u32) -> Action {
        Action::Panel(Tool::DatabaseOutput, self.base() + id)
    }

    pub fn dirty(&self) -> bool {
        self.page.as_ref().is_some_and(|p| !p.edits.is_empty())
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Rows can be changed: a table with a primary key of a writable data source.
    fn editable(&self) -> bool {
        self.notice.is_empty() && matches!(self.origin, Origin::Table { .. }) && self.page.is_some()
    }

    fn target(&self) -> String {
        match &self.origin {
            Origin::Table { schema, table } => qualified(schema, table, self.source.driver),
            Origin::Query { sql, .. } => query_table(sql).unwrap_or_default(),
            Origin::Plan { .. } => "query_plan".into(),
        }
    }

    // ------------------------------------------------------------- loading

    pub fn reload(&mut self, a: &mut App) {
        self.go(a, self.now.clone());
    }

    /// Shows other rows; asks first when that drops unsubmitted changes.
    fn go(&mut self, a: &mut App, r: Request) {
        self.commit_edit();
        if !self.dirty() {
            return self.fetch(a, r);
        }
        let id = self.id;
        discard_dialog(a, move |a| {
            a.panel::<Output, _>(Tool::DatabaseOutput, |o, a| {
                if let Some(v) = o.view_mut(id) {
                    v.fetch(a, r);
                }
            });
        });
    }

    fn fetch(&mut self, a: &App, r: Request) {
        self.cancel.cancel();
        self.cancel = CancellationToken::new();
        self.seq += 1;
        self.busy = true;
        self.error = None;
        let (id, seq, db, cancel) = (self.id, self.seq, self.db.clone(), self.cancel.clone());
        let (source, origin) = (self.source.id.clone(), self.origin.clone());
        engine(a.notify()).run(Inbox::Output, async move {
            let page = read(&db, &source, &origin, &r, &cancel).await.map_err(engine::msg);
            Msg::View(id, seq, Reply::Page(r, page))
        });
    }

    /// Shows the first page of a statement that has just run.
    pub fn show(&mut self, result: ide_db::QueryResult) {
        self.accept(self.now.clone(), Loaded::Query(result));
    }

    fn accept(&mut self, r: Request, loaded: Loaded) {
        let mut page = match loaded {
            Loaded::Table(p) => Page::table(p, r.offset),
            Loaded::Query(q) => Page::query(q, r.offset),
        };
        if self.source.driver == DbDriver::Postgres {
            page.name_booleans();
        }
        let same = self.page.as_ref().is_some_and(|p| p.names() == page.names());
        let moved = self.now.offset != r.offset || self.now.sort != r.sort || self.now.filter != r.filter;
        if !same {
            self.grid.reset();
            self.plus.order.clear();
        } else if let Some(old) = &self.page {
            page.arrange(old.arranged().to_vec());
        }
        if same && moved {
            self.grid.scroll.1 = 0.0;
        }
        self.grid.edit = None;
        self.grid.clamp(page.len(), page.heads().len());
        if self.grid.sel.is_none() && page.len() > 0 {
            self.grid.select(0, 0);
        }
        self.notice = match (&self.origin, self.source.driver) {
            (Origin::Query { .. } | Origin::Plan { .. }, _) => String::new(),
            (_, DbDriver::Jdbc) => "Use the query console to change JDBC data.".into(),
            (_, DbDriver::Clickhouse) => "Use the query console to change ClickHouse data.".into(),
            _ if self.source.read_only => "Read-only data source.".into(),
            _ if !page.has_key() => "Read-only: the table has no primary key to identify rows.".into(),
            _ => String::new(),
        };
        self.grid.sort = match self.origin {
            Origin::Table { .. } => r.sort.iter().filter_map(|k| Some((page.shown_at(&k.column)?, k.descending))).collect(),
            Origin::Query { .. } | Origin::Plan { .. } => vec![],
        };
        if self.now.filter != r.filter {
            self.plus.total = None;
        }
        // Text typed while the page was loading stays.
        if self.pane != Pane::Where || self.filter.text == self.now.filter || self.filter.text.trim() == r.filter {
            self.filter.set(r.filter.clone());
        }
        if self.pane != Pane::Order || moved {
            self.order.set(order_text(&r.sort));
        }
        self.now = r;
        self.page = Some(page);
    }

    pub fn reply(&mut self, a: &mut App, seq: u64, reply: Reply) {
        let reply = match reply {
            Reply::Relations(r) => return self.plus.relations = Some(r),
            Reply::Count(r) => return self.counted(r),
            r => r,
        };
        if seq != self.seq {
            return;
        }
        self.busy = false;
        match reply {
            Reply::Relations(_) | Reply::Count(_) => {}
            Reply::Statements(Ok(s)) => super::editdlg::preview(a, self.id, &self.title, s),
            Reply::Statements(Err(e)) => self.error = Some(e),
            Reply::Page(r, Ok(loaded)) => {
                self.accept(r, loaded);
                self.ask_relations(a);
                self.tick_later(a);
            }
            Reply::Page(_, Err(e)) => {
                // A failing refresh is not tried again and again.
                self.plus.paused = true;
                self.error = Some(e);
            }
            Reply::Applied(Ok(n)) => {
                a.flash(format!("{}: {n} row(s) changed", self.title));
                self.plus.total = None;
                self.fetch(a, self.now.clone());
            }
            Reply::Applied(Err(e)) => self.error = Some(e),
        }
    }

    /// Submit: rows are deleted only after a look at the statements.
    fn submit(&mut self, a: &App) {
        self.commit_edit();
        if self.page.as_ref().is_some_and(Page::deletes) { self.preview(a) } else { self.submit_now(a) }
    }

    pub fn submit_now(&mut self, a: &App) {
        let Origin::Table { schema, table } = self.origin.clone() else { return };
        if self.busy || !self.dirty() {
            return;
        }
        let edits = match self.page.as_ref().map(Page::row_edits) {
            Some(Ok(e)) => e,
            Some(Err(e)) => {
                self.error = Some(e);
                return;
            }
            None => return,
        };
        self.error = None;
        self.busy = true;
        self.seq += 1;
        let (id, seq, db, source) = (self.id, self.seq, self.db.clone(), self.source.id.clone());
        engine(a.notify()).run(Inbox::Output, async move {
            let r = db.apply_edits(&source, &schema, &table, &edits).await.map_err(engine::msg);
            Msg::View(id, seq, Reply::Applied(r))
        });
    }

    fn turn(&mut self, a: &mut App, id: u32) {
        let more = self.page.as_ref().is_some_and(|p| p.result.has_more) && self.can_page();
        let (offset, limit) = (self.now.offset, self.now.limit);
        let to = match id {
            FIRST if offset > 0 => 0,
            PREVIOUS if offset > 0 => offset.saturating_sub(limit),
            NEXT if more => offset + limit,
            _ => return,
        };
        if !self.busy {
            self.go(a, Request { offset: to, ..self.now.clone() });
        }
    }

    fn can_page(&self) -> bool {
        match &self.origin {
            Origin::Table { .. } => true,
            Origin::Query { sql, .. } => repeatable(sql),
            Origin::Plan { .. } => false,
        }
    }

    // ------------------------------------------------------------- editing

    fn can_edit_cell(&self, r: usize) -> bool {
        self.editable() && !self.busy && self.page.as_ref().is_some_and(|p| p.row_editable(r))
    }

    fn begin_edit(&mut self, r: usize, c: usize, typed: Option<char>) {
        let long = self.page.as_ref().and_then(|p| p.cell(r, c)).is_some_and(|v| v.contains('\n') || v.len() > 2000);
        if !self.can_edit_cell(r) || long && typed.is_none() {
            // Read-only and long values open in the value panel.
            if typed.is_none() && self.page.is_some() {
                self.value.show(false);
                if self.can_edit_cell(r) {
                    self.pane = Pane::Value;
                }
            }
            return;
        }
        match typed {
            Some(ch) => self.grid.begin_typing(r, c, ch),
            None => {
                let v = self.page.as_ref().and_then(|p| p.cell(r, c)).map(str::to_owned);
                self.grid.begin_edit(r, c, v.as_deref());
            }
        }
    }

    fn commit_edit(&mut self) {
        if let Ev::Commit(r, c, v, _) = self.grid.commit(Step::Stay) {
            self.put_typed(r, c, v);
        }
    }

    /// Sets the selected cells, to NULL or back to the column's default in new rows.
    fn set_selected(&mut self, default: bool) {
        let Some(s) = self.grid.sel else { return };
        if !self.editable() || self.busy {
            return;
        }
        let Some(p) = &mut self.page else { return };
        for r in s.rows() {
            for c in s.cols() {
                if default { p.set_default(r, c) } else { p.set(r, c, None) }
            }
        }
    }

    fn add_row(&mut self) {
        self.commit_edit();
        if !self.editable() || self.busy {
            return;
        }
        let Some(p) = &mut self.page else { return };
        let r = p.add_row();
        self.grid.clamp(p.len(), p.heads().len());
        self.grid.select(r, 0);
        self.pane = Pane::Grid;
    }

    fn rows_action(&mut self, id: u32) {
        self.commit_edit();
        let rows = self.grid.selected_rows();
        if !self.editable() || self.busy {
            return;
        }
        let Some(p) = &mut self.page else { return };
        match id {
            REMOVE => p.delete_rows(&rows),
            _ => p.revert_rows(&rows),
        }
        self.grid.clamp(p.len(), p.heads().len());
    }

    fn revert_all(&mut self) {
        self.grid.edit = None;
        self.error = None;
        let Some(p) = &mut self.page else { return };
        p.edits = Default::default();
        self.grid.clamp(p.len(), p.heads().len());
    }

    fn paste(&mut self, a: &App) {
        let (Some(s), Some(text)) = (self.grid.sel, sys::clipboard_get(a.hwnd)) else { return };
        if !self.editable() || self.busy || text.is_empty() {
            return;
        }
        let Some(p) = &mut self.page else { return };
        let (top, left) = (*s.rows().start(), *s.cols().start());
        let rows = parse_tsv(&text);
        // One value fills the whole selection.
        if let [row] = &rows[..]
            && let [v] = &row[..]
        {
            for r in s.rows() {
                for c in s.cols() {
                    p.set(r, c, Some(v.clone()));
                }
            }
            return;
        }
        let (mut bottom, mut right) = (top, left);
        // Rows past the last one become new rows.
        for _ in p.len()..top + rows.len() {
            p.add_row();
        }
        for (i, row) in rows.into_iter().enumerate() {
            for (j, v) in row.into_iter().enumerate() {
                let (r, c) = (top + i, left + j);
                if r < p.len() && c < p.heads().len() {
                    p.set(r, c, Some(v));
                    (bottom, right) = (bottom.max(r), right.max(c));
                }
            }
        }
        self.grid.clamp(p.len(), p.heads().len());
        self.grid.sel = Some(grid::Sel { r0: top, c0: left, r1: bottom, c1: right });
    }

    // ------------------------------------------------------------- copying

    /// The rows of this page.
    pub fn table(&self) -> Option<Table> {
        let p = self.page.as_ref()?;
        let mut t = p.extract_all(0..p.len(), self.target(), self.source.driver);
        t.csv = csv_style();
        Some(t)
    }

    fn copy(&self, a: &App, format: Option<Format>, header: bool) {
        let (Some(p), Some(s)) = (&self.page, self.grid.sel) else { return };
        if format.is_none()
            && !header
            && let (true, Some((r, c))) = (s.single(), self.grid.lead())
        {
            return sys::clipboard_set(a.hwnd, p.cell(r, c).unwrap_or_default());
        }
        let format = format.unwrap_or(if self.extractor == Format::Csv { Format::Csv } else { Format::Tsv });
        // SQL needs the key columns: it takes whole rows.
        let rows = s.rows().filter(|r| *r < p.len());
        let mut t = if matches!(format, Format::Inserts | Format::Updates | Format::Deletes) {
            p.extract_all(rows, self.target(), self.source.driver)
        } else {
            p.extract(rows, &s.cols().collect::<Vec<_>>(), self.target(), self.source.driver)
        };
        t.csv = csv_style();
        sys::clipboard_set(a.hwnd, &t.text(format, header));
    }

    // ------------------------------------------------------------- searching

    fn open_find(&mut self) {
        let f = self.find.get_or_insert_with(|| TextField::default().placeholder("Search"));
        (f.anchor, f.caret) = (0, f.text.len());
        self.pane = Pane::Find;
    }

    fn close_find(&mut self) {
        self.find = None;
        self.not_found = false;
        self.grid.find.clear();
        self.pane = Pane::Grid;
    }

    fn find_changed(&mut self) {
        self.grid.find = self.find.as_ref().map(|f| f.text.to_lowercase()).unwrap_or_default();
        self.not_found = false;
        let here = self.grid.lead().zip(self.page.as_ref()).and_then(|((r, c), p)| p.cell(r, c));
        if !self.grid.find.is_empty() && !here.is_some_and(|v| v.to_lowercase().contains(&self.grid.find)) {
            self.find_step(false);
        }
    }

    fn find_step(&mut self, back: bool) {
        if let Some(p) = &self.page {
            self.not_found = !self.grid.find_step(p, back) && !self.grid.find.is_empty();
        }
    }

    // ------------------------------------------------------------- painting

    fn icon(&self, a: &mut App, x: &mut f32, y: f32, icon: Icon, id: u32, enabled: bool, on: bool) {
        if on {
            a.gfx.fill_round(R::new(*x, y, 24.0, 24.0), 4.0, a.theme.stripe_selected);
        }
        a.ui_icon_button(*x, y, icon, self.hit(id), enabled);
        *x += 28.0;
    }

    /// A borderless drop-down ("CSV ▾"); returns its width.
    fn drop_down(&self, a: &mut App, x: f32, y: f32, h: f32, text: &str, id: u32, small: bool) -> f32 {
        let font = if small { Font::Ui12 } else { Font::Ui13 };
        let w = a.gfx.measure(text, font) + 30.0;
        let r = R::new(x, y, w, h);
        if a.is_hover(self.hit(id)) {
            a.gfx.fill_round(r, 4.0, a.theme.toolbar_hover);
        }
        a.gfx.text(text, R::new(x + 8.0, y, w - 26.0, h), font, if small { a.theme.fg_secondary } else { a.theme.fg_strong }, Align::Left);
        a.gfx.icon(icons::CHEVRON_DOWN, a.theme.dark, r.r() - 20.0, y + (h - 14.0) / 2.0, 14.0);
        a.push_hit(r, self.hit(id));
        w
    }

    fn message(&self, a: &mut App, b: &mut R, text: &str, error: bool) {
        let t = a.theme;
        let r = R::new(b.x, b.y, b.w, 28.0);
        a.gfx.fill(r, if error { (t.danger & 0xffffff00) | 0x26 } else { t.elev });
        let w = r.w - 20.0 - if error { 28.0 } else { 0.0 };
        a.gfx.text(&text.replace(['\r', '\n'], " "), R::new(r.x + 10.0, r.y, w, r.h), Font::Ui13, if error { t.danger } else { t.fg_secondary }, Align::Left);
        if error {
            a.ui_icon_button(r.r() - 28.0, r.y + 2.0, icons::CLOSE, self.hit(ERROR_CLOSE), true);
        }
        a.gfx.fill(R::new(r.x, r.b() - 1.0, r.w, 1.0), t.border);
        b.y += r.h;
        b.h -= r.h;
    }

    fn paint_toolbar(&mut self, a: &mut App, r: R) {
        let (y, mut x) = (r.y + 4.0, r.x + 6.0);
        let sep = |a: &mut App, x: &mut f32| {
            a.gfx.fill(R::new(*x + 2.0, y + 4.0, 1.0, 16.0), a.theme.border_popup);
            *x += 7.0;
        };
        if self.busy {
            self.icon(a, &mut x, y, icons::STOP, STOP, true, false);
        } else {
            self.icon(a, &mut x, y, icons::REFRESH, REFRESH, self.can_page(), false);
        }
        self.icon(a, &mut x, y, icons::SEARCH, SEARCH, self.page.is_some(), self.find.is_some());
        if self.editable() {
            sep(a, &mut x);
            let (idle, dirty) = (!self.busy, self.dirty());
            let deletable = self.page.as_ref().is_some_and(|p| p.can_delete(&self.grid.selected_rows()));
            self.icon(a, &mut x, y, icons::ADD, ADD, idle, false);
            self.icon(a, &mut x, y, icons::REMOVE, REMOVE, idle && deletable, false);
            self.icon(a, &mut x, y, ic::UNDO, REVERT, idle && dirty, false);
            self.icon(a, &mut x, y, icons::SHOW, PREVIEW, idle && dirty, false);
            self.icon(a, &mut x, y, icons::ARROW_UP, SUBMIT, idle && dirty, false);
        }
        if matches!(self.origin, Origin::Table { .. }) {
            sep(a, &mut x);
            self.paint_auto(a, &mut x, y);
        }
        if self.busy {
            a.gfx.text("Loading…", R::new(x + 6.0, y, 90.0, 24.0), Font::Ui12, a.theme.fg_muted, Align::Left);
        }
        let mut rx = r.r() - 34.0;
        self.icon(a, &mut rx, y, icons::PREVIEW_PANE, PANEL, self.page.is_some(), self.value.open);
        rx -= 56.0;
        self.icon(a, &mut rx, y, ic::COLUMNS, COLUMNS, self.page.is_some(), self.hides());
        rx -= 56.0;
        if matches!(self.origin, Origin::Table { .. }) {
            self.icon(a, &mut rx, y, ic::IMPORT, IMPORT, super::importdlg::supported(&self.source), false);
            rx -= 56.0;
        }
        self.icon(a, &mut rx, y, ic::EXPORT, EXPORT, self.page.is_some(), false);
        let w = a.gfx.measure(self.extractor.label(), Font::Ui13) + 30.0;
        self.drop_down(a, rx - 32.0 - w, y, 24.0, self.extractor.label(), EXTRACTOR, false);
        a.gfx.fill(R::new(r.x, r.b() - 1.0, r.w, 1.0), a.theme.border);
    }

    fn paint_filter(&mut self, a: &mut App, r: R, focused: bool) {
        let t = a.theme;
        let half = (r.w / 2.0).round();
        self.filter_r = R::new(r.x + 82.0, r.y + 2.0, half - 90.0, r.h - 4.0);
        self.order_r = R::new(r.x + half + 98.0, r.y + 2.0, r.w - half - 106.0, r.h - 4.0);
        let (wh, oh) = (self.hit(WHERE), self.hit(ORDER));
        a.push_hit(R::new(r.x, r.y, half, r.h), wh);
        a.push_hit(R::new(r.x + half, r.y, r.w - half, r.h), oh);
        for (x, icon, label, on, id) in [
            (r.x + 10.0, icons::FILTER, "WHERE", self.pane == Pane::Where, HISTORY_WHERE),
            (r.x + half + 10.0, ic::SORT, "ORDER BY", self.pane == Pane::Order, HISTORY_ORDER),
        ] {
            let button = R::new(x - 5.0, r.y + 2.0, 24.0, r.h - 5.0);
            if a.is_hover(self.hit(id)) {
                a.gfx.fill_round(button, 4.0, t.toolbar_hover);
            }
            a.push_hit(button, self.hit(id));
            a.gfx.icon(icon, t.dark, x, r.y + (r.h - 14.0) / 2.0, 14.0);
            a.gfx.text(label, R::new(x + 20.0, r.y, 64.0, r.h), Font::Ui12, if on && focused { t.link } else { t.fg_muted }, Align::Left);
        }
        a.ui_field(&mut self.filter, self.filter_r, focused && self.pane == Pane::Where, wh);
        a.ui_field(&mut self.order, self.order_r, focused && self.pane == Pane::Order, oh);
        if self.pane == Pane::Order && !self.order_valid() {
            a.gfx.fill(R::new(self.order_r.x, r.b() - 4.0, self.order_r.w, 1.0), t.danger);
        }
        a.gfx.fill(R::new(r.x + half, r.y, 1.0, r.h), t.border);
        a.gfx.fill(R::new(r.x, r.b() - 1.0, r.w, 1.0), t.border);
    }

    fn order_valid(&self) -> bool {
        self.page.as_ref().is_none_or(|p| parse_order_by(&self.order.text, &p.names()).is_some())
    }

    fn paint_find(&mut self, a: &mut App, r: R, focused: bool) {
        let Some(mut f) = self.find.take() else { return };
        f.search_icon = true;
        self.find_r = R::new(r.x + 8.0, r.y + 3.0, (r.w * 0.5).clamp(160.0, 420.0), 26.0);
        a.ui_field(&mut f, self.find_r, focused && self.pane == Pane::Find, self.hit(FIND));
        let mut x = self.find_r.r() + 8.0;
        let any = !f.text.is_empty();
        self.icon(a, &mut x, r.y + 4.0, icons::ARROW_UP, FIND_PREVIOUS, any, false);
        self.icon(a, &mut x, r.y + 4.0, icons::ARROW_DOWN, FIND_NEXT, any, false);
        if self.not_found {
            a.gfx.text("No results", R::new(x + 6.0, r.y, 120.0, r.h), Font::Ui13, a.theme.danger, Align::Left);
        }
        a.ui_icon_button(r.r() - 30.0, r.y + 4.0, icons::CLOSE, self.hit(FIND_CLOSE), true);
        a.gfx.fill(R::new(r.x, r.b() - 1.0, r.w, 1.0), a.theme.border);
        self.find = Some(f);
    }

    /// `|< < 1-500 of 501+ >` and the page size, centred under the grid.
    fn paint_pager(&mut self, a: &mut App, r: R) {
        let Some(p) = &self.page else { return };
        let t = a.theme;
        let (n, more, pages) = (p.loaded() as u64, p.result.has_more, self.can_page());
        let single = self.now.offset == 0 && !more;
        let range = if single || n == 0 {
            rows_label(n as usize)
        } else {
            let (first, last) = (self.now.offset + 1, self.now.offset + n);
            let total = match self.plus.total {
                Some(n) => n.to_string(),
                None if more => format!("{}+", last + 1),
                None => last.to_string(),
            };
            format!("{first}-{last} of {total}")
        };
        a.gfx.fill(R::new(r.x, r.y, r.w, 1.0), t.border);
        let tw = a.gfx.measure(&range, Font::Ui12);
        let size = self.now.limit.to_string();
        let sw = a.gfx.measure(&size, Font::Ui12) + 30.0;
        let turn = !single && pages;
        let w = tw + 16.0 + if turn { 84.0 } else { 0.0 } + if pages { sw } else { 0.0 };
        let mut x = r.x + ((r.w - w) / 2.0).max(4.0).round();
        let y = r.y + 3.0;
        if turn {
            let back = self.now.offset > 0 && !self.busy;
            a.gfx.fill(R::new(x + 6.0, y + 7.0, 1.0, 10.0), if back { t.fg_secondary } else { t.fg_faint });
            a.ui_icon_button(x, y, icons::CHEVRON_LEFT, self.hit(FIRST), back);
            a.ui_icon_button(x + 28.0, y, icons::CHEVRON_LEFT, self.hit(PREVIOUS), back);
            x += 56.0;
        }
        if more && self.plus.total.is_none() && pages {
            let r = R::new(x + 2.0, y, tw + 12.0, 24.0);
            if a.is_hover(self.hit(COUNT)) {
                a.gfx.fill_round(r, 4.0, t.toolbar_hover);
            }
            a.push_hit(r, self.hit(COUNT));
        }
        a.gfx.text(&range, R::new(x + 8.0, y, tw + 2.0, 24.0), Font::Ui12, t.fg_secondary, Align::Left);
        x += tw + 16.0;
        if turn {
            a.ui_icon_button(x, y, icons::CHEVRON_RIGHT, self.hit(NEXT), more && !self.busy);
            x += 28.0;
        }
        if pages {
            self.drop_down(a, x, y, 24.0, &size, PAGE_SIZE, true);
        }
    }

    pub fn paint(&mut self, a: &mut App, r: R, focused: bool) {
        self.rect = r;
        let mut b = r;
        let mut take = |h: f32| {
            let bar = R::new(b.x, b.y, b.w, h);
            b.y += h;
            b.h = (b.h - h).max(0.0);
            bar
        };
        let (bar, table) = (take(BAR_H), matches!(self.origin, Origin::Table { .. }));
        let filter = table.then(|| take(28.0));
        let find = self.find.is_some().then(|| take(BAR_H));
        self.paint_toolbar(a, bar);
        if let Some(r) = filter {
            self.paint_filter(a, r, focused);
        }
        if let Some(r) = find {
            self.paint_find(a, r, focused);
        }
        if let Some(e) = self.error.clone() {
            self.message(a, &mut b, &e, true);
        } else if !self.notice.is_empty() {
            self.message(a, &mut b, &self.notice, false);
        }
        self.split_r = R::default();
        let Some(page) = &self.page else {
            if self.error.is_none() {
                a.ui_empty(b, "Loading…", &[]);
            }
            return;
        };
        let mut g = b;
        if self.value.open {
            let w = self.value_w.clamp(180.0, (b.w * 0.7).max(180.0));
            g.w = (b.w - w).max(80.0);
            let v = R::new(g.r(), b.y, b.w - g.w, b.h);
            let base = self.id * IDS + VALUE;
            let editable = self.notice.is_empty()
                && table
                && !self.busy
                && self.grid.lead().is_some_and(|(r, _)| page.row_editable(r));
            self.value.paint(a, v, &self.grid, page, editable, focused && self.pane == Pane::Value, |i| {
                Hit::Panel(Tool::DatabaseOutput, base + i)
            });
        }
        let pager = R::new(g.x, g.b() - PAGER_H, g.w, PAGER_H);
        g.h = (g.h - PAGER_H).max(0.0);
        let grid_focus = focused && !matches!(self.pane, Pane::Where | Pane::Order | Pane::Find | Pane::Value);
        let hit = Hit::Panel(Tool::DatabaseOutput, self.id * IDS + GRID);
        self.grid.paint(a, g, page, grid_focus, hit);
        self.paint_pager(a, pager);
        if self.value.open {
            self.split_r = R::new(g.r() - 3.0, b.y, 6.0, b.h);
            a.push_hit(self.split_r, self.hit(SPLIT));
        }
        if table && focused {
            self.paint_suggest(a);
        }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.rect.contains(x, y)
    }

    pub fn resizing_at(&self, id: u32, x: f32, y: f32) -> bool {
        id % IDS == SPLIT || id % IDS == GRID && self.grid.resizing_at(x, y)
    }

    pub fn text_cursor(id: u32) -> bool {
        matches!(id % IDS, WHERE | ORDER | FIND) || id % IDS == VALUE + value::TEXT
    }

    // ------------------------------------------------------------- input

    fn event(&mut self, a: &mut App, ev: Ev) -> bool {
        match ev {
            Ev::Ignored => return false,
            Ev::Used => {}
            Ev::Edit(r, c) => self.edit_cell(a, r, c),
            Ev::Type(r, c, ch) => self.begin_edit(r, c, Some(ch)),
            Ev::Commit(r, c, v, step) => {
                self.put_typed(r, c, v);
                if step != Step::Stay {
                    self.grid.tab(step == Step::Previous);
                }
            }
            Ev::Sort(c, add) => self.sort(a, c, add),
            Ev::Copy => self.copy(a, None, false),
        }
        true
    }

    /// Ascending, descending, none; Shift adds the column to the other keys.
    fn sort(&mut self, a: &mut App, c: usize, add: bool) {
        let mut keys = self.grid.sort.clone();
        let at = keys.iter().position(|k| k.0 == c);
        let next = match at.map(|i| keys[i].1) {
            None => Some((c, false)),
            Some(false) => Some((c, true)),
            Some(true) => None,
        };
        if add {
            keys.retain(|k| k.0 != c);
        } else {
            keys.clear();
        }
        keys.extend(next);
        let Some(p) = &mut self.page else { return };
        if !matches!(self.origin, Origin::Table { .. }) {
            p.sort_local(&keys);
            self.grid.sort = keys;
            return;
        }
        let sort = keys.into_iter().map(|(c, descending)| SortKey { column: p.heads()[c].name.clone(), descending }).collect();
        self.go(a, Request { sort, ..self.now.clone() });
    }

    fn value_event(&mut self, ev: ValueEv) -> bool {
        match ev {
            ValueEv::Ignored => return false,
            ValueEv::Used => {}
            ValueEv::Apply(r, c, v) => {
                if self.can_edit_cell(r)
                    && let Some(p) = &mut self.page
                {
                    p.set(r, c, v);
                }
            }
        }
        true
    }

    pub fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        let id = id % IDS;
        self.pressed = id;
        if !(SUGGESTED..HISTORY).contains(&id) {
            self.plus.suggest.close();
        }
        if !(id == GRID && self.grid.editing_at(x, y)) && !matches!(id, REVERT | STOP) {
            self.commit_edit();
        }
        let shift = crate::win::input::mods().shift;
        match id {
            GRID => {
                self.pane = Pane::Grid;
                let ev = self.grid.click(a, x, y, clicks);
                self.event(a, ev);
            }
            WHERE => {
                self.pane = Pane::Where;
                self.filter.click(a, self.filter_r, x, y, shift, clicks);
            }
            ORDER => {
                self.pane = Pane::Order;
                self.order.click(a, self.order_r, x, y, shift, clicks);
            }
            FIND => {
                self.pane = Pane::Find;
                if let Some(f) = &mut self.find {
                    f.click(a, self.find_r, x, y, shift, clicks);
                }
            }
            SPLIT => {}
            VALUE..SIZES => {
                let ev = self.value.click(a, id - VALUE, x, y, clicks);
                self.value_event(ev);
                self.pane = if id == VALUE + value::TEXT { Pane::Value } else { Pane::Grid };
            }
            _ => self.action(a, id),
        }
    }

    pub fn drag(&mut self, a: &App, x: f32, y: f32) {
        match self.pressed {
            GRID => self.grid.drag(x, y),
            WHERE => self.filter.click(a, self.filter_r, x, y, true, 1),
            ORDER => self.order.click(a, self.order_r, x, y, true, 1),
            FIND => {
                if let Some(f) = &mut self.find {
                    f.click(a, self.find_r, x, y, true, 1);
                }
            }
            SPLIT => self.value_w = (self.rect.r() - x).clamp(180.0, (self.rect.w * 0.7).max(180.0)),
            id if id == VALUE + value::TEXT => self.value.drag(a, x, y),
            _ => {}
        }
    }

    pub fn wheel(&mut self, x: f32, y: f32, lines: f32, horizontal: bool) {
        if self.value.over(x, y) {
            self.value.wheel(lines);
        } else {
            // A wheel tilted to the right reports negative lines.
            self.grid.wheel(if horizontal { -lines } else { lines }, horizontal || crate::win::input::mods().shift);
        }
    }

    pub fn action(&mut self, a: &mut App, id: u32) {
        let id = id % IDS;
        let below = |a: &App, id: u32| a.hit_rect(self.hit(id));
        match id {
            REFRESH => {
                if !self.busy && self.can_page() {
                    self.reload(a)
                }
            }
            STOP => self.cancel.cancel(),
            SEARCH => if self.find.is_some() { self.close_find() } else { self.open_find() },
            FIND_CLOSE => self.close_find(),
            FIND_PREVIOUS | FIND_NEXT => self.find_step(id == FIND_PREVIOUS),
            ADD => self.add_row(),
            REMOVE | DELETE_SELECTED => self.rows_action(REMOVE),
            RESTORE | REVERT_SELECTED => self.rows_action(id),
            REVERT => self.revert_all(),
            SUBMIT => self.submit(a),
            FIRST | PREVIOUS | NEXT => self.turn(a, id),
            ERROR_CLOSE => self.error = None,
            IMPORT..=AUTO_PAUSE | FILTER_BY | FILTER_OPS..IDS => self.act_plus(a, id),
            PANEL => {
                if self.value.open {
                    self.value.open = false;
                    self.pane = Pane::Grid;
                } else {
                    self.value.show(false);
                }
            }
            SHOW_VALUE | SHOW_AGGREGATES => self.value.show(id == SHOW_AGGREGATES),
            PAGE_SIZE => {
                let r = below(a, id);
                let items = PAGE_SIZES
                    .iter()
                    .enumerate()
                    .map(|(i, n)| MenuItem::new(n.to_string(), self.act(SIZES + i as u32)).checked(*n == self.now.limit))
                    .collect();
                a.open_menu_below(items, r);
            }
            EXTRACTOR => {
                let r = below(a, id);
                a.open_menu_below(self.extractors(), r);
            }
            EXPORT => {
                let r = below(a, id);
                let mut items = vec![MenuItem::new("Export Data…", self.act(EXPORT_DIALOG)).icon(ic::EXPORT), MenuItem::sep()];
                items.extend(Format::ALL.iter().enumerate().map(|(i, f)| {
                    MenuItem::new(format!("Copy as {}", f.label()), self.act(COPY_TABLE + i as u32)).icon(icons::COPY)
                }));
                a.open_menu(items, r.x, r.b() + 2.0);
            }
            EXPORT_DIALOG => super::exportdlg::open(a, self),
            EDIT => {
                if let Some((r, c)) = self.grid.lead() {
                    self.edit_cell(a, r, c);
                }
            }
            SET_NULL | SET_DEFAULT => self.set_selected(id == SET_DEFAULT),
            COPY => self.copy(a, None, false),
            COPY_HEADER => self.copy(a, None, true),
            TRANSPOSE => {
                self.grid.transposed = !self.grid.transposed;
                self.grid.scroll = (0.0, 0.0);
                if let Some((r, c)) = self.grid.lead() {
                    self.grid.select(r, c);
                }
            }
            _ => {
                let pick = |from: u32| Format::ALL.get(id.wrapping_sub(from) as usize).copied();
                if let Some(&limit) = PAGE_SIZES.get(id.wrapping_sub(SIZES) as usize) {
                    if limit != self.now.limit && !self.busy {
                        self.go(a, Request { offset: 0, limit, ..self.now.clone() });
                    }
                } else if let Some(f) = pick(EXTRACTORS) {
                    self.extractor = f;
                    crate::state::set("db.extractor", f.label());
                } else if let Some(f) = pick(COPY_AS) {
                    self.copy(a, Some(f), matches!(f, Format::Json | Format::Markdown));
                } else if let (Some(f), Some(t)) = (pick(COPY_TABLE), self.table()) {
                    // A page can hold 5000 wide rows: write the text away from the UI thread.
                    engine(a.notify()).run(Inbox::Output, async move { Msg::Clip(t.text(f, true)) });
                }
            }
        }
    }

    pub fn extractor(&self) -> Format {
        self.extractor
    }

    /// What Export Data reads for all rows; `None` when the page holds them all.
    pub fn all_rows(&self) -> Option<(Arc<DbManager>, String, Origin, Request)> {
        let p = self.page.as_ref()?;
        let more = p.result.has_more || self.now.offset > 0;
        (more && self.can_page()).then(|| {
            let mut r = Request { offset: 0, limit: 2000, ..self.now.clone() };
            if r.sort.is_empty() && matches!(self.origin, Origin::Table { .. }) {
                // Without an order the server may repeat or skip rows between pages.
                r.sort = p.key_names().into_iter().map(|column| SortKey { column, descending: false }).collect();
            }
            (self.db.clone(), self.source.id.clone(), self.origin.clone(), r)
        })
    }

    fn extractors(&self) -> Vec<MenuItem> {
        Format::ALL
            .iter()
            .enumerate()
            .map(|(i, f)| MenuItem::new(f.label(), self.act(EXTRACTORS + i as u32)).checked(*f == self.extractor))
            .collect()
    }

    pub fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        if id % IDS != GRID {
            return;
        }
        self.commit_edit();
        self.pane = Pane::Grid;
        if let Some(c) = self.grid.head_at(x, y) {
            return self.head_menu(a, c, x, y);
        }
        if !self.grid.context(x, y) {
            return;
        }
        let (filters, related) = if matches!(self.origin, Origin::Table { .. }) { (self.filter_items(), self.related_items()) } else { (vec![], None) };
        let item = |label: &str, id: u32| MenuItem::new(label, self.act(id));
        let copies = Format::ALL.iter().enumerate().map(|(i, f)| item(f.label(), COPY_AS + i as u32)).collect();
        let mut items = vec![
            item("Copy", COPY).icon(icons::COPY).key("Ctrl+C"),
            MenuItem::sub("Copy as", copies),
            item("Copy with Header", COPY_HEADER),
        ];
        let rows = self.grid.selected_rows();
        let table = matches!(self.origin, Origin::Table { .. });
        if self.editable()
            && !self.busy
            && let (Some(p), Some((r, _))) = (&self.page, self.grid.lead())
        {
            let live = p.row_editable(r);
            items.push(item("Paste", PASTE).key("Ctrl+V").enabled(live));
            items.push(item("Paste as New Rows", PASTE_NEW));
            items.extend([
                MenuItem::sep(),
                item("Edit Cell", EDIT).key("F2").enabled(live),
                item("Set NULL", SET_NULL).key("Ctrl+Backspace").enabled(live),
                item("Set DEFAULT", SET_DEFAULT).key("Ctrl+Shift+Backspace").enabled(r >= p.loaded()),
            ]);
        }
        items.extend(self.reference_item());
        items.extend([MenuItem::sep(), item("Save Value to File…", SAVE_VALUE)]);
        if self.grid.lead().is_some_and(|(r, _)| self.can_edit_cell(r)) {
            items.push(item("Load Value from File…", LOAD_VALUE));
        }
        if table {
            items.extend([MenuItem::sep(), MenuItem::sub("Filter by", filters).icon(icons::FILTER).enabled(!self.busy)]);
            items.extend(related);
        }
        if self.editable()
            && !self.busy
            && let Some(p) = &self.page
        {
            items.extend([
                MenuItem::sep(),
                item("Clone Row", CLONE).icon(icons::COPY).key("Ctrl+D"),
                item("Delete Rows", DELETE_SELECTED).icon(icons::REMOVE).key("Ctrl+Y").enabled(p.can_delete(&rows)),
                item("Restore Rows", RESTORE).enabled(rows.iter().any(|r| p.state(*r) == grid::RowState::Deleted)),
                item("Revert Selected", REVERT_SELECTED).icon(ic::UNDO).key("Ctrl+Alt+Z").enabled(p.has_edits(&rows)),
            ]);
        }
        items.extend([
            MenuItem::sep(),
            item("Open in Value Editor", SHOW_VALUE),
            item("Show Aggregate View", SHOW_AGGREGATES),
            item("Transpose", TRANSPOSE).checked(self.grid.transposed),
            item("Columns…", COLUMNS).key("Ctrl+F12"),
            item("Go to Row…", GO_ROW).key("Ctrl+G"),
            MenuItem::sep(),
            MenuItem::sub("Data Extractor", self.extractors()),
            item("Export Data…", EXPORT_DIALOG).icon(ic::EXPORT),
        ]);
        a.open_menu(items, x, y);
    }

    fn apply_filter(&mut self, a: &mut App) {
        let names = self.page.as_ref().map(Page::names);
        // Before the first page nothing tells the columns: keep the applied order.
        let sort = match &names {
            Some(n) => parse_order_by(&self.order.text, n),
            None => Some(self.now.sort.clone()),
        };
        if let Some(sort) = sort {
            let filter = self.filter.text.trim().to_owned();
            if let Some(key) = self.history_key() {
                super::suggest::remember(&key, false, &filter);
                super::suggest::remember(&key, true, &order_text(&sort));
            }
            self.go(a, Request { offset: 0, filter, sort, ..self.now.clone() });
        }
    }

    pub fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        let key = VIRTUAL_KEY(vk);
        if self.suggest_key(a, key, m) {
            return true;
        }
        // Shortcuts of the whole view.
        match (m.ctrl, m.shift, m.alt, key) {
            (true, false, false, VK_RETURN) if self.pane != Pane::Value => {
                self.submit(a);
                return true;
            }
            (true, false, true, VK_Z) => {
                let rows = self.grid.selected_rows();
                if !self.busy {
                    if self.page.as_ref().is_some_and(|p| p.has_edits(&rows)) && self.grid.edit.is_none() {
                        self.rows_action(REVERT_SELECTED);
                    } else {
                        self.revert_all();
                    }
                }
                return true;
            }
            (true, false, false, VK_F5) => {
                self.action(a, REFRESH);
                return true;
            }
            (true, false, true, VK_UP) => {
                self.turn(a, PREVIOUS);
                return true;
            }
            (true, false, true, VK_DOWN) => {
                self.turn(a, NEXT);
                return true;
            }
            (false, false, true, VK_INSERT) => {
                self.add_row();
                return true;
            }
            (true, false, false, VK_F) => {
                self.open_find();
                return true;
            }
            (true, false, false, VK_F12) => {
                self.action(a, COLUMNS);
                return true;
            }
            (true, false, false, VK_G) => {
                self.action(a, GO_ROW);
                return true;
            }
            (true, false, false, VK_F2) if self.busy => {
                self.cancel.cancel();
                return true;
            }
            (false, _, false, VK_F3) if self.find.is_some() => {
                self.find_step(m.shift);
                return true;
            }
            _ => {}
        }
        match self.pane {
            Pane::Find => {
                match key {
                    VK_ESCAPE => self.close_find(),
                    VK_RETURN => self.find_step(m.shift),
                    VK_TAB => self.pane = Pane::Grid,
                    _ => {
                        let Some(f) = &mut self.find else { return false };
                        let before = f.text.clone();
                        let used = f.key(vk, m, a.hwnd);
                        if f.text != before {
                            self.find_changed();
                        }
                        return used;
                    }
                }
                true
            }
            Pane::Where | Pane::Order => {
                let order = self.pane == Pane::Order;
                match key {
                    VK_ESCAPE => {
                        self.filter.set(self.now.filter.clone());
                        self.order.set(order_text(&self.now.sort));
                        self.pane = Pane::Grid;
                    }
                    VK_RETURN => self.apply_filter(a),
                    VK_TAB => {
                        self.pane = match (order, m.shift) {
                            (false, false) => Pane::Order,
                            (true, true) => Pane::Where,
                            _ => Pane::Grid,
                        }
                    }
                    _ => {
                        let f = if order { &mut self.order } else { &mut self.filter };
                        let before = f.text.clone();
                        let used = f.key(vk, m, a.hwnd);
                        if f.text != before {
                            self.suggest(false);
                        }
                        return used;
                    }
                }
                true
            }
            Pane::Value => {
                if key == VK_ESCAPE {
                    self.pane = Pane::Grid;
                    return true;
                }
                let editable = self.grid.lead().is_some_and(|(r, _)| self.can_edit_cell(r));
                let ev = self.value.key(a, vk, m, editable);
                self.value_event(ev)
            }
            Pane::Grid => {
                if self.grid.edit.is_none() {
                    match (m.ctrl, m.shift, m.alt, key) {
                        (true, false, false, VK_Y) | (false, false, true, VK_DELETE) => {
                            self.rows_action(REMOVE);
                            return true;
                        }
                        (true, _, false, VK_BACK) => {
                            self.set_selected(m.shift);
                            return true;
                        }
                        (true, false, false, VK_D) => {
                            self.act_plus(a, CLONE);
                            return true;
                        }
                        (true, false, false, VK_SPACE) => {
                            if let Some((r, c)) = self.grid.lead() {
                                self.choose_value(a, r, c);
                            }
                            return true;
                        }
                        (true, false, false, VK_V) | (false, true, false, VK_INSERT) => {
                            self.paste(a);
                            return true;
                        }
                        (false, false, false, VK_ESCAPE) if self.find.is_some() => {
                            self.close_find();
                            return true;
                        }
                        _ => {}
                    }
                }
                let ev = self.grid.key(a, vk, m);
                self.event(a, ev)
            }
        }
    }

    pub fn char(&mut self, a: &mut App, ch: char) -> bool {
        match self.pane {
            Pane::Where | Pane::Order => {
                let used = if self.pane == Pane::Where { &mut self.filter } else { &mut self.order }.char(ch);
                if used {
                    self.suggest(false);
                }
                used
            }
            Pane::Find => {
                let used = self.find.as_mut().is_some_and(|f| f.char(ch));
                if used {
                    self.find_changed();
                }
                used
            }
            Pane::Value => {
                let editable = self.grid.lead().is_some_and(|(r, _)| self.can_edit_cell(r));
                self.value.char(ch, editable)
            }
            Pane::Grid => {
                if ch == ' ' && self.grid.edit.is_none() && self.toggle_boolean() {
                    return true;
                }
                let ev = self.grid.char(ch);
                self.event(a, ev)
            }
        }
    }
}

/// Asks before rows with unsubmitted changes go away.
pub fn discard_dialog(a: &mut App, then: impl FnOnce(&mut App) + 'static) {
    use crate::win::dialogs::{ConfirmDialog, MessageIcon};
    let text = "Changes are not submitted. Data will be lost. Continue?";
    a.open_dialog(Box::new(ConfirmDialog::new("Ignore Unsubmitted Changes", text, "Continue", then).icon(MessageIcon::Warning)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statements() {
        assert!(repeatable("  SELECT 1") && repeatable("with x as (select 1) select * from x"));
        assert!(!repeatable("with x as (delete from t returning *) select * from x") && !repeatable("INSERT INTO t VALUES (1) RETURNING id"));
        assert_eq!(query_table("select a\nfrom public.t;").as_deref(), Some("public.t"));
        assert_eq!(query_table("select * from (select 1) x"), None);
    }
}
