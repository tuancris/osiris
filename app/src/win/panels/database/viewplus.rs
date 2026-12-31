//! More of the data view: related rows, editors by column type, column layout, filter completion
//! and history, Auto-Refresh, cloned and pasted rows, values in files.

use super::*;
use crate::win::dialogs::InputDialog;
use crate::win::panels::database::data::{enum_values, is_boolean};
use crate::win::panels::database::{editdlg, importdlg, listdlg, suggest};
use ide_db::ForeignKey;
use ide_db::grid::TableRelations;
use std::time::Duration;

/// Seconds between two refreshes, as the menu offers them; 0 is off.
const INTERVALS: [u32; 6] = [0, 5, 10, 30, 60, 300];

/// Another table to show.
#[derive(Clone, Debug, PartialEq)]
pub struct Goto {
    pub schema: String,
    pub table: String,
    pub filter: Option<String>,
}

#[derive(Default)]
pub(super) struct Plus {
    /// Known after the first page.
    pub relations: Option<TableRelations>,
    asked: bool,
    /// All rows the filter matches, once counted.
    pub total: Option<u64>,
    /// The result's columns in the order of the Columns dialog, hidden ones included.
    pub order: Vec<usize>,
    pub suggest: suggest::Suggest,
    suggest_r: R,
    /// Auto-Refresh in seconds, and the round of its timer.
    every: u32,
    pub paused: bool,
    round: u32,
    goto: Option<Goto>,
    /// What the items of the open Go to Related Rows menu show.
    related: Vec<Goto>,
    choices: Vec<String>,
    filters: Vec<String>,
}

pub(super) fn interval_label(s: u32) -> String {
    match s {
        0 => "Disabled".into(),
        1 => "1 second".into(),
        60 => "1 minute".into(),
        s if s % 60 == 0 => format!("{} minutes", s / 60),
        s => format!("{s} seconds"),
    }
}

/// Filter by ▸ has at most this many items.
const FILTERS: usize = 7;

impl DataView {
    pub fn take_goto(&mut self) -> Option<Goto> {
        self.plus.goto.take()
    }

    /// Shows the rows a filter matches, from the first page.
    pub fn show_only(&mut self, a: &mut App, filter: String) {
        self.pane = Pane::Grid;
        self.filter.set(filter.clone());
        self.go(a, Request { offset: 0, filter, ..self.now.clone() });
    }

    pub fn recount(&mut self) {
        self.plus.total = None;
    }

    pub(super) fn ask_relations(&mut self, a: &App) {
        let Origin::Table { schema, table } = self.origin.clone() else { return };
        if std::mem::replace(&mut self.plus.asked, true) {
            return;
        }
        let (id, db, source) = (self.id, self.db.clone(), self.source.id.clone());
        engine(a.notify()).run(Inbox::Output, async move {
            // Without the catalog the view only lacks these menus.
            let r = db.table_relations(&source, &schema, &table).await.unwrap_or_default();
            Msg::View(id, 0, Reply::Relations(r))
        });
    }

    // ------------------------------------------------------------- related rows

    /// The rows the keys of row `r` point to, then the tables whose rows point here.
    fn related(&self, r: usize) -> (Vec<(String, Option<Goto>)>, Vec<(String, Option<Goto>)>) {
        let (Some(p), Origin::Table { schema, table }) = (&self.page, &self.origin) else { return Default::default() };
        let driver = self.source.driver;
        let types = p.all_heads();
        let entry = |s: &str, t: &str, to: &[String], from: &[String]| {
            let label = format!("{t} ({})", to.join(", "));
            let mut parts = Vec::new();
            for (c, f) in to.iter().zip(from) {
                let v = p.named(r, f)?;
                let ty = types.iter().find(|h| h.name == *f).map_or("", |h| h.note.as_str());
                parts.push(v.map(|v| format!("{} = {}", quote_ident(c, driver), sql_literal(&Some(v.to_owned()), ty))));
            }
            // A key with NULL in it matches nothing.
            let filter = parts.into_iter().collect::<Option<Vec<_>>>().map(|p| p.join(" AND "));
            Some((label, filter.map(|f| Goto { schema: s.into(), table: t.into(), filter: Some(f) })))
        };
        let referenced = p.foreign_keys.iter().filter_map(|k| entry(&k.ref_schema, &k.ref_table, &k.ref_columns, &k.columns)).collect();
        let keys = p.key_names();
        let incoming = self.plus.relations.iter().flat_map(|r| &r.incoming).filter(|k| k.ref_schema == *schema && k.ref_table == *table);
        let referencing = incoming.filter_map(|k| entry(&k.schema, &k.table, &k.columns, if k.ref_columns.is_empty() { &keys } else { &k.ref_columns })).collect();
        (referenced, referencing)
    }

    pub(super) fn related_items(&mut self) -> Option<MenuItem> {
        let (r, _) = self.grid.lead()?;
        let (referenced, referencing) = self.related(r);
        let mut items = Vec::new();
        self.plus.related.clear();
        for (title, list) in [("Referenced Rows", referenced), ("Referencing Rows", referencing)] {
            if list.is_empty() {
                continue;
            }
            if !items.is_empty() {
                items.push(MenuItem::sep());
            }
            items.push(MenuItem::new(title, Action::None).enabled(false));
            for (label, to) in list.into_iter().take(200) {
                let id = RELATED + self.plus.related.len() as u32;
                items.push(MenuItem::new(label, self.act(id)).icon(ic::TABLE).enabled(to.is_some()));
                self.plus.related.push(to.unwrap_or(Goto { schema: String::new(), table: String::new(), filter: None }));
            }
        }
        (!items.is_empty()).then(|| MenuItem::sub("Go to Related Rows", items))
    }

    // ------------------------------------------------------------- filters

    pub(super) fn filter_items(&mut self) -> Vec<MenuItem> {
        let (Some(p), Some((r, c))) = (&self.page, self.grid.lead()) else { return vec![] };
        let head = &p.heads()[c];
        let name = quote_ident(&head.name, self.source.driver);
        let v = p.cell(r, c).map(str::to_owned);
        let mut out = Vec::new();
        if let Some(text) = &v {
            let l = sql_literal(&v, &head.note);
            out.extend(["=", "<>", ">", "<"].map(|op| format!("{name} {op} {l}")));
            if !head.numeric && !text.contains(['\n', '%', '_']) {
                out.push(format!("{name} LIKE {}", sql_literal(&Some(format!("%{text}%")), "")));
            }
        }
        out.extend([format!("{name} IS NULL"), format!("{name} IS NOT NULL")]);
        debug_assert!(out.len() <= FILTERS);
        self.plus.filters = out;
        let short = |s: &String| if s.chars().count() > 60 { s.chars().take(60).chain(['…']).collect() } else { s.replace('\n', " ") };
        self.plus.filters.iter().enumerate().map(|(i, f)| MenuItem::new(short(f), self.act(FILTER_OPS + i as u32))).collect()
    }

    fn add_filter(&mut self, a: &mut App, one: String) {
        let filter = if self.now.filter.is_empty() { one } else { format!("({}) AND {one}", self.now.filter) };
        self.show_only(a, filter);
    }

    pub(super) fn history_key(&self) -> Option<String> {
        let Origin::Table { schema, table } = &self.origin else { return None };
        Some(suggest::table_key(&self.source.id, schema, table))
    }

    fn history_menu(&mut self, a: &mut App, order: bool) {
        let Some(key) = self.history_key() else { return };
        self.pane = if order { Pane::Order } else { Pane::Where };
        let list = suggest::history(&key, order);
        let at = if order { self.order_r } else { self.filter_r };
        let mut items: Vec<MenuItem> = list.iter().enumerate().map(|(i, t)| MenuItem::new(t.replace(['\r', '\n'], " "), self.act(HISTORY + i as u32))).collect();
        if items.is_empty() {
            items.push(MenuItem::new("No history", Action::None).enabled(false));
        } else {
            items.extend([MenuItem::sep(), MenuItem::new("Clear History", self.act(HISTORY + 29))]);
        }
        a.open_menu(items, at.x - 4.0, at.b() + 2.0);
    }

    fn history_chosen(&mut self, a: &mut App, i: usize) {
        let Some(key) = self.history_key() else { return };
        let order = self.pane == Pane::Order;
        if i == 29 {
            return suggest::forget(&key, order);
        }
        if let Some(t) = suggest::history(&key, order).into_iter().nth(i) {
            if order { &mut self.order } else { &mut self.filter }.set(t);
            self.apply_filter(a);
        }
    }

    // ------------------------------------------------------------- completion

    pub(super) fn suggest(&mut self, explicit: bool) {
        let order = self.pane == Pane::Order;
        let Some(p) = &self.page else { return };
        let columns: Vec<(String, String)> = p.all_heads().iter().map(|h| (h.name.clone(), h.note.clone())).collect();
        let f = if order { &self.order } else { &self.filter };
        self.plus.suggest.update(&f.text, f.caret, order, explicit, &columns, self.source.driver);
    }

    fn accept_suggestion(&mut self) {
        let s = &mut self.plus.suggest;
        let Some(item) = s.items.get(s.sel).cloned() else { return };
        let from = s.from;
        s.close();
        let f = if self.pane == Pane::Order { &mut self.order } else { &mut self.filter };
        // A name that was opened with a quote may have its closing one already.
        let rest = &f.text[f.caret..];
        let end = f.caret + usize::from(item.insert.ends_with(['"', '`', ']']) && rest.starts_with(['"', '`', ']']));
        f.text.replace_range(from..end, &item.insert);
        // Between the parentheses of a function.
        f.caret = from + item.insert.len() - usize::from(item.insert.ends_with("()"));
        f.anchor = f.caret;
    }

    /// Keys of the completion list and of the fields it belongs to.
    pub(super) fn suggest_key(&mut self, a: &mut App, key: VIRTUAL_KEY, m: &Mods) -> bool {
        if !matches!(self.pane, Pane::Where | Pane::Order) {
            self.plus.suggest.close();
            return false;
        }
        if m.ctrl && key == VK_SPACE {
            self.suggest(true);
            return true;
        }
        if self.plus.suggest.items.is_empty() {
            if key == VK_DOWN && !m.ctrl && !m.alt {
                self.history_menu(a, self.pane == Pane::Order);
                return true;
            }
            return false;
        }
        match key {
            VK_DOWN => self.plus.suggest.step(1),
            VK_UP => self.plus.suggest.step(-1),
            VK_TAB | VK_RETURN if !m.ctrl && !m.shift => self.accept_suggestion(),
            VK_ESCAPE => self.plus.suggest.close(),
            _ => {
                if matches!(key, VK_LEFT | VK_RIGHT | VK_HOME | VK_END) || m.ctrl {
                    self.plus.suggest.close();
                }
                return false;
            }
        }
        true
    }

    pub(super) fn paint_suggest(&mut self, a: &mut App) {
        let s = &self.plus.suggest;
        if s.items.is_empty() {
            return;
        }
        let t = a.theme;
        let (f, r) = if self.pane == Pane::Order { (&self.order, self.order_r) } else { (&self.filter, self.filter_r) };
        let x = r.x + a.gfx.measure(&f.text[..s.from.min(f.text.len())], Font::Ui13) - f.scroll_x;
        let n = s.items.len().min(suggest::ROWS);
        let w = 340.0;
        let x = x.clamp(self.rect.x, (self.rect.r() - w - 4.0).max(self.rect.x));
        let b = R::new(x, r.b() + 4.0, w, n as f32 * 24.0 + 8.0);
        a.gfx.fill_round(b, 6.0, t.popup);
        a.gfx.stroke_round(b, 6.0, t.border_popup, 1.0);
        for (k, i) in (s.top..s.top + n).enumerate() {
            let item = &s.items[i];
            let row = R::new(b.x + 4.0, b.y + 4.0 + k as f32 * 24.0, b.w - 8.0, 24.0);
            if i == s.sel {
                a.gfx.fill_round(row, 4.0, t.tree_selected);
            }
            if item.kind == suggest::Kind::Column {
                a.gfx.icon(ic::COLUMN, t.dark, row.x + 6.0, row.y + 4.0, 16.0);
            }
            let tw = a.gfx.measure(&item.label, Font::Ui13).min(row.w - 40.0);
            a.gfx.text(&item.label, R::new(row.x + 28.0, row.y, tw + 2.0, 24.0), Font::Ui13, t.fg_strong, Align::Left);
            a.gfx.text(&item.detail, R::new(row.x + 40.0 + tw, row.y, (row.w - 48.0 - tw).max(0.0), 24.0), Font::Ui12, t.fg_muted, Align::Right);
            let hit = self.hit(SUGGESTED + k as u32);
            a.push_hit(row, hit);
        }
        self.plus.suggest_r = b;
    }

    // ------------------------------------------------------------- cells

    /// The values a cell can take: of a boolean or an enum.
    fn values_of(&self, c: usize) -> Vec<String> {
        let Some(p) = &self.page else { return vec![] };
        let h = &p.heads()[c];
        if is_boolean(&h.note) {
            let words = if matches!(self.source.driver, DbDriver::Sqlite | DbDriver::Mysql) { ["1", "0"] } else { ["true", "false"] };
            return words.map(String::from).to_vec();
        }
        let known = self.plus.relations.iter().flat_map(|r| &r.enums).find(|e| e.0 == h.name).map(|e| e.1.clone());
        known.unwrap_or_else(|| enum_values(&h.note))
    }

    fn reference_key(&self, c: usize) -> Option<ForeignKey> {
        let p = self.page.as_ref()?;
        let name = &p.heads()[c].name;
        p.foreign_keys.iter().find(|k| k.columns.len() == 1 && k.columns[0] == *name && k.ref_columns.len() == 1).cloned()
    }

    pub(super) fn reference_item(&self) -> Vec<MenuItem> {
        let Some((_, c)) = self.grid.lead().filter(|(r, _)| self.can_edit_cell(*r)) else { return vec![] };
        let choosable = self.reference_key(c).is_some() || self.is_date(c);
        let label = if self.is_date(c) { "Choose Date…" } else { "Choose Referenced Row…" };
        if choosable { vec![MenuItem::new(label, self.act(CHOICE + 299)).key("Ctrl+Space")] } else { vec![] }
    }

    fn is_date(&self, c: usize) -> bool {
        self.page.as_ref().is_some_and(|p| editdlg::is_date(&p.heads()[c].note))
    }

    /// Enter, F2 or a double click: a list for booleans and enums, else the text field.
    pub(super) fn edit_cell(&mut self, a: &mut App, r: usize, c: usize) {
        if self.can_edit_cell(r) && !self.values_of(c).is_empty() { self.choose_value(a, r, c) } else { self.begin_edit(r, c, None) }
    }

    /// Ctrl+Space: the list, the calendar or the referenced rows of a cell.
    pub(super) fn choose_value(&mut self, a: &mut App, r: usize, c: usize) {
        if !self.can_edit_cell(r) {
            return;
        }
        let values = self.values_of(c);
        let Some(p) = &self.page else { return };
        let now = p.cell(r, c).map(str::to_owned);
        if !values.is_empty() {
            let mut items: Vec<MenuItem> =
                values.iter().take(250).enumerate().map(|(i, v)| MenuItem::new(if v.is_empty() { "<empty>" } else { v }, self.act(CHOICE + i as u32)).checked(now.as_ref() == Some(v))).collect();
            if p.info(c).is_none_or(|i| i.nullable) {
                items.extend([MenuItem::sep(), MenuItem::new("NULL", self.act(SET_NULL)).checked(now.is_none())]);
            }
            self.plus.choices = values;
            let cell = self.grid.cell_rect(r, c);
            return a.open_menu_below(items, cell);
        }
        let head = p.heads()[c].clone();
        if let Some(key) = self.reference_key(c) {
            listdlg::reference(a, self.id, (r, c), self.db.clone(), self.source.clone(), key);
        } else if self.is_date(c) {
            editdlg::calendar(a, self.id, (r, c), &head.name, &head.note, now.as_deref());
        } else {
            self.begin_edit(r, c, None);
        }
    }

    /// A value from a dialog.
    pub fn put(&mut self, cell: (usize, usize), v: Option<String>) {
        if self.can_edit_cell(cell.0)
            && let Some(p) = &mut self.page
        {
            p.set(cell.0, cell.1, v);
        }
    }

    pub(super) fn put_typed(&mut self, r: usize, c: usize, v: String) {
        let Some(p) = &mut self.page else { return };
        let boolean = self.source.driver == DbDriver::Postgres && is_boolean(&p.heads()[c].note);
        let v = match v.trim().to_ascii_lowercase().as_str() {
            "t" | "1" | "true" if boolean => "true".into(),
            "f" | "0" | "false" if boolean => "false".into(),
            _ => v,
        };
        p.set(r, c, Some(v));
    }

    /// Space on a boolean cell.
    pub(super) fn toggle_boolean(&mut self) -> bool {
        let Some((r, c)) = self.grid.lead().filter(|(r, _)| self.can_edit_cell(*r)) else { return false };
        let boolean = self.page.as_ref().is_some_and(|p| is_boolean(&p.heads()[c].note));
        if !boolean {
            return false;
        }
        let words = self.values_of(c);
        let on = self.page.as_ref().and_then(|p| p.cell(r, c)).is_some_and(|v| v == words[0]);
        self.put((r, c), Some(words[usize::from(on)].clone()));
        true
    }

    // ------------------------------------------------------------- rows

    /// Shows the new rows at the end.
    fn select_new(&mut self, n: usize) {
        let Some(p) = &self.page else { return };
        let (len, cols) = (p.len(), p.heads().len());
        self.grid.clamp(len, cols);
        if n > 0 {
            self.grid.select_rows(len - n, len - 1);
        }
        self.pane = Pane::Grid;
    }

    fn clone_rows(&mut self) {
        self.commit_edit();
        let rows = self.grid.selected_rows();
        if !self.editable() || self.busy || rows.is_empty() {
            return;
        }
        if let Some(p) = &mut self.page {
            p.clone_rows(&rows);
        }
        self.select_new(rows.len());
    }

    fn paste_new(&mut self, a: &App) {
        let Some(text) = sys::clipboard_get(a.hwnd).filter(|t| !t.is_empty()) else { return };
        if !self.editable() || self.busy {
            return;
        }
        let left = self.grid.sel.map_or(0, |s| *s.cols().start());
        let n = self.page.as_mut().map_or(0, |p| p.insert_rows(parse_tsv(&text), left));
        self.select_new(n);
    }

    pub(super) fn preview(&mut self, a: &App) {
        self.commit_edit();
        let Origin::Table { schema, table } = self.origin.clone() else { return };
        if self.busy || !self.dirty() {
            return;
        }
        let edits = match self.page.as_ref().map(Page::row_edits) {
            Some(Ok(e)) => e,
            Some(Err(e)) => return self.error = Some(e),
            None => return,
        };
        self.busy = true;
        self.seq += 1;
        let (id, seq, db, source) = (self.id, self.seq, self.db.clone(), self.source.id.clone());
        engine(a.notify()).run(Inbox::Output, async move {
            let r = db.edit_statements(&source, &schema, &table, &edits).await.map_err(engine::msg);
            Msg::View(id, seq, Reply::Statements(r))
        });
    }

    fn count(&mut self, a: &App) {
        let filter = if self.now.filter.is_empty() { String::new() } else { format!(" WHERE {}", self.now.filter) };
        let from = match &self.origin {
            Origin::Table { .. } => format!("{}{filter}", self.target()),
            // The line end closes a comment at the end of the statement.
            Origin::Query { sql, .. } => format!("({}\n) counted", sql.trim().trim_end_matches(';')),
            Origin::Plan { .. } => return,
        };
        let schema = match &self.origin {
            Origin::Query { session, .. } => session.schema.clone(),
            _ => None,
        };
        let (id, db, source, cancel) = (self.id, self.db.clone(), self.source.id.clone(), self.cancel.clone());
        engine(a.notify()).run(Inbox::Output, async move {
            let sql = format!("SELECT COUNT(*) FROM {from}");
            let r = async {
                let pool = db.pool(&source).await?;
                let mut held = ide_db::Held::acquire(&pool).await?;
                held.apply_context(schema.as_deref()).await?;
                let r = held.execute(&pool, &sql, 1, &cancel).await;
                if cancel.is_cancelled() {
                    held.discard().await;
                }
                r
            }
            .await;
            let n = r.map_err(engine::msg).and_then(|r| r.rows.first().and_then(|r| r.first()?.as_ref()?.parse().ok()).ok_or_else(|| "The server did not count the rows".into()));
            Msg::View(id, 0, Reply::Count(n))
        });
    }

    pub(super) fn counted(&mut self, r: Result<u64, String>) {
        match r {
            Ok(n) => self.plus.total = Some(n),
            Err(e) if e == "cancelled" => {}
            Err(e) => self.error = Some(e),
        }
    }

    // ------------------------------------------------------------- columns

    pub(super) fn hides(&self) -> bool {
        self.page.as_ref().is_some_and(|p| p.arranged().len() < p.all_heads().len())
    }

    /// From the Columns dialog: the order of all columns, the shown ones and one to select.
    pub fn arrange(&mut self, order: Vec<usize>, shown: Vec<usize>, go: Option<usize>) {
        self.commit_edit();
        let row = self.grid.lead().map_or(0, |l| l.0);
        let sort: Vec<(String, bool)> = self.page.iter().flat_map(|p| self.grid.sort.iter().map(|k| (p.heads()[k.0].name.clone(), k.1))).collect();
        let Some(p) = &mut self.page else { return };
        let from: Vec<Option<usize>> = shown.iter().map(|c| p.arranged().iter().position(|o| o == c)).collect();
        let at = go.and_then(|g| shown.iter().position(|c| *c == g));
        p.arrange(shown);
        self.grid.arrange(&from);
        self.grid.sort = sort.into_iter().filter_map(|(n, d)| Some((p.shown_at(&n)?, d))).collect();
        self.plus.order = order;
        if p.len() > 0 {
            self.grid.select(row.min(p.len() - 1), at.unwrap_or(0));
        }
        self.pane = Pane::Grid;
    }

    fn columns_dialog(&self, a: &mut App) {
        let Some(p) = &self.page else { return };
        let order = if self.plus.order.is_empty() { (0..p.all_heads().len()).collect() } else { self.plus.order.clone() };
        listdlg::columns(a, self.id, &self.title, p, &order);
    }

    pub(super) fn head_menu(&mut self, a: &mut App, c: usize, x: f32, y: f32) {
        let Some(p) = &self.page else { return };
        let (n, len) = (p.heads().len(), p.len());
        if len > 0 {
            self.grid.select(self.grid.lead().map_or(0, |l| l.0).min(len - 1), c);
        }
        let item = |label: &str, id: u32| MenuItem::new(label, self.act(id));
        let mut items = vec![item("Hide Column", HIDE_COLUMN).enabled(n > 1 && len > 0), item("Columns…", COLUMNS).key("Ctrl+F12")];
        if matches!(self.origin, Origin::Table { .. }) && len > 0 {
            items.extend([MenuItem::sep(), MenuItem::sub("Filter by", self.filter_items()).icon(icons::FILTER)]);
        }
        a.open_menu(items, x, y);
    }

    fn hide_column(&mut self) {
        let (Some(p), Some((_, c))) = (&self.page, self.grid.lead()) else { return };
        let mut shown = p.arranged().to_vec();
        if shown.len() > 1 {
            let gone = shown.remove(c);
            let mut order = if self.plus.order.is_empty() { (0..p.all_heads().len()).collect::<Vec<_>>() } else { self.plus.order.clone() };
            if !order.contains(&gone) {
                order.push(gone);
            }
            let next = shown.get(c).or(shown.last()).copied();
            self.arrange(order, shown, next);
        }
    }

    // ------------------------------------------------------------- Auto-Refresh

    pub(super) fn paint_auto(&self, a: &mut App, x: &mut f32, y: f32) {
        let on = self.plus.every > 0;
        self.icon(a, x, y, icons::HISTORY, AUTO, self.page.is_some(), on && !self.plus.paused);
        if on {
            let text = if self.plus.paused { "Paused".into() } else { interval_label(self.plus.every) };
            let w = a.gfx.measure(&text, Font::Ui12);
            a.gfx.text(&text, R::new(*x, y, w + 4.0, 24.0), Font::Ui12, if self.plus.paused { a.theme.warning } else { a.theme.success }, Align::Left);
            *x += w + 8.0;
        }
    }

    fn auto_menu(&self, a: &mut App) {
        let every = self.plus.every;
        let mut items = Vec::new();
        if every > 0 {
            items.push(MenuItem::new("Paused", self.act(AUTO_PAUSE)).checked(self.plus.paused));
        }
        items.extend(INTERVALS.iter().enumerate().map(|(i, s)| MenuItem::new(interval_label(*s), self.act(AUTO_EVERY + i as u32)).checked(*s == every)));
        if !INTERVALS.contains(&every) {
            items.push(MenuItem::new(interval_label(every), Action::None).checked(true));
        }
        items.extend([MenuItem::sep(), MenuItem::new("Custom…", self.act(AUTO_CUSTOM))]);
        let r = a.hit_rect(self.hit(AUTO));
        a.open_menu_below(items, r);
    }

    pub fn set_auto(&mut self, a: &App, seconds: u32) {
        (self.plus.every, self.plus.paused) = (seconds, false);
        self.tick_later(a);
    }

    /// One timer at a time, and only while the refresh is on: a newer round replaces it.
    pub(super) fn tick_later(&mut self, a: &App) {
        self.plus.round += 1;
        let (id, round, every) = (self.id, self.plus.round, self.plus.every);
        if every == 0 || self.plus.paused {
            return;
        }
        let cancel = self.cancel.clone();
        let e = engine(a.notify());
        e.spawn(async move {
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(every.into())) => e.post(Inbox::Output, Msg::Tick(id, round)),
                // The view closed or loads something else.
                () = cancel.cancelled() => {}
            }
        });
    }

    pub fn tick(&mut self, a: &mut App, round: u32, free: bool) {
        if round != self.plus.round || self.plus.every == 0 || self.plus.paused {
            return;
        }
        // Rows being edited stay as they are.
        if free && !self.busy && !self.dirty() && self.grid.edit.is_none() && matches!(self.pane, Pane::Grid) {
            let r = self.now.clone();
            self.fetch(a, r);
        } else {
            self.tick_later(a);
        }
    }

    // ------------------------------------------------------------- values in files

    fn save_value(&mut self, a: &mut App) {
        let (Some(p), Some((r, c))) = (&self.page, self.grid.lead()) else { return };
        let Some(v) = p.cell(r, c) else { return a.flash("The value is NULL") };
        let head = &p.heads()[c];
        let bytes = binary(v, &head.note);
        let name = format!("{}.{}", super::super::sqltext::safe_name(&head.name), extension(&bytes));
        if let Some(path) = sys::save_path(a.hwnd, "Save Value to File", &name) {
            match std::fs::write(&path, &bytes) {
                Ok(()) => a.flash(format!("Saved to {}", path.display())),
                Err(e) => self.error = Some(format!("Cannot save the value: {e}")),
            }
        }
    }

    fn load_value(&mut self, a: &mut App) {
        if let Some(path) = sys::pick(a.hwnd, false) {
            self.load_value_from(&path);
        }
    }

    pub fn load_value_from(&mut self, path: &std::path::Path) {
        let (Some(p), Some((r, c))) = (&self.page, self.grid.lead()) else { return };
        let note = p.heads()[c].note.clone();
        let v = std::fs::read(path).map_err(|e| format!("Cannot read the file: {e}")).and_then(|b| {
            if is_binary(&note) {
                let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
                return Ok(format!("{}{hex}", if self.source.driver == DbDriver::Postgres { "\\x" } else { "0x" }));
            }
            String::from_utf8(b).map(|s| s.strip_prefix('\u{feff}').map(str::to_owned).unwrap_or(s)).map_err(|_| "The file is not UTF-8 text".into())
        });
        match v {
            Ok(v) => self.put((r, c), Some(v)),
            Err(e) => self.error = Some(e),
        }
    }

    // ------------------------------------------------------------- actions

    pub(super) fn act_plus(&mut self, a: &mut App, id: u32) {
        let view = self.id;
        let with = move |a: &mut App, f: &mut dyn FnMut(&mut DataView, &mut App)| {
            a.panel::<Output, _>(Tool::DatabaseOutput, |o, a| {
                if let Some(v) = o.view_mut(view) {
                    f(v, a);
                }
            });
        };
        match id {
            IMPORT => {
                if let Origin::Table { schema, table } = &self.origin {
                    importdlg::open(a, self.source.clone(), schema.clone(), table.clone(), None);
                }
            }
            AUTO => self.auto_menu(a),
            AUTO_PAUSE => {
                self.plus.paused = !self.plus.paused;
                self.tick_later(a);
            }
            AUTO_CUSTOM => {
                let now = if self.plus.every > 0 { self.plus.every.to_string() } else { String::new() };
                let set = move |a: &mut App, text: String| match text.trim().parse::<u32>() {
                    Ok(n) if (1..=86_400).contains(&n) => with(a, &mut |v, a| v.set_auto(a, n)),
                    _ => a.flash("Enter a whole number of seconds from 1 to 86400"),
                };
                a.open_dialog(Box::new(InputDialog::new("Custom Update Interval", "Update interval in seconds", &now, set)));
            }
            PREVIEW => self.preview(a),
            COLUMNS => self.columns_dialog(a),
            COUNT => self.count(a),
            CLONE => self.clone_rows(),
            PASTE => self.paste(a),
            PASTE_NEW => self.paste_new(a),
            SAVE_VALUE => self.save_value(a),
            LOAD_VALUE => self.load_value(a),
            HIDE_COLUMN => self.hide_column(),
            GO_ROW => {
                let now = self.grid.lead().map_or(String::new(), |(r, _)| (self.now.offset as usize + r + 1).to_string());
                let go = move |a: &mut App, text: String| {
                    let n = text.trim().parse::<u64>().unwrap_or(0);
                    with(a, &mut |v, a| v.go_row(a, n));
                };
                a.open_dialog(Box::new(InputDialog::new("Go to Row", "Row number:", &now, go)));
            }
            HISTORY_WHERE | HISTORY_ORDER => self.history_menu(a, id == HISTORY_ORDER),
            FILTER_BY => {
                self.filter_items();
                if let Some(f) = self.plus.filters.first().cloned() {
                    self.add_filter(a, f);
                }
            }
            FILTER_OPS..AUTO_EVERY => {
                if let Some(f) = self.plus.filters.get((id - FILTER_OPS) as usize).cloned() {
                    self.add_filter(a, f);
                }
            }
            AUTO_EVERY..SUGGESTED => {
                if let Some(&s) = INTERVALS.get((id - AUTO_EVERY) as usize) {
                    self.set_auto(a, s);
                }
            }
            SUGGESTED..HISTORY => {
                self.plus.suggest.sel = self.plus.suggest.top + (id - SUGGESTED) as usize;
                self.accept_suggestion();
            }
            HISTORY..CHOICE => self.history_chosen(a, (id - HISTORY) as usize),
            CHOICE..RELATED => {
                let i = (id - CHOICE) as usize;
                if i == 299 {
                    if let Some((r, c)) = self.grid.lead() {
                        self.choose_value(a, r, c);
                    }
                } else if let (Some(v), Some(s)) = (self.plus.choices.get(i).cloned(), self.grid.sel) {
                    // Like Set NULL: every selected cell.
                    for r in s.rows() {
                        for c in s.cols() {
                            self.put((r, c), Some(v.clone()));
                        }
                    }
                }
            }
            RELATED.. => self.plus.goto = self.plus.related.get((id - RELATED) as usize).filter(|g| g.filter.is_some()).cloned(),
            _ => {}
        }
    }

    /// Row `n` of all rows, on its page.
    fn go_row(&mut self, a: &mut App, n: u64) {
        let Some(p) = &self.page else { return };
        if n == 0 {
            return;
        }
        let i = n - 1;
        let col = self.grid.lead().map_or(0, |l| l.1);
        if (self.now.offset..self.now.offset + p.len() as u64).contains(&i) {
            self.grid.select((i - self.now.offset) as usize, col);
        } else if self.can_page() && !self.busy {
            let limit = self.now.limit;
            self.grid.select((i % limit) as usize, col);
            self.go(a, Request { offset: i - i % limit, ..self.now.clone() });
        }
        self.pane = Pane::Grid;
    }

    #[cfg(test)]
    pub fn plus_state(&self) -> (Option<u64>, bool, Vec<String>) {
        (self.plus.total, self.plus.relations.is_some(), self.plus.suggest.items.iter().map(|i| i.label.clone()).collect())
    }
}

fn is_binary(type_name: &str) -> bool {
    let t = type_name.to_ascii_lowercase();
    !t.ends_with("[]") && ["bytea", "blob", "binary", "image"].iter().any(|k| t.contains(k))
}

/// The bytes of a value: a binary column shows them as `\x…` or `0x…`.
fn binary(v: &str, type_name: &str) -> Vec<u8> {
    let hex = v.strip_prefix("\\x").or_else(|| v.strip_prefix("0x")).filter(|h| is_binary(type_name) && h.len() % 2 == 0);
    let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    hex.and_then(|h| h.as_bytes().chunks(2).map(|c| Some(digit(c[0])? << 4 | digit(c[1])?)).collect()).unwrap_or_else(|| v.as_bytes().to_vec())
}

/// The file extension of well-known contents.
fn extension(b: &[u8]) -> &'static str {
    match b {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [0xFF, 0xD8, 0xFF, ..] => "jpg",
        [b'%', b'P', b'D', b'F', ..] => "pdf",
        [b'P', b'K', 3, 4, ..] => "zip",
        [b'{' | b'[', ..] => "json",
        [b'<', ..] => "xml",
        _ if std::str::from_utf8(b).is_ok() => "txt",
        _ => "bin",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_and_files() {
        assert_eq!(binary("\\x89504e47", "bytea"), [0x89, b'P', b'N', b'G']);
        assert_eq!(binary("\\x8950", "text"), b"\\x8950");
        assert_eq!((extension(&binary("0x89504E47", "BLOB")), extension(b"xin ch\xC3\xA0o"), extension(b"{}")), ("png", "txt", "json"));
        assert_eq!([0, 1, 5, 60, 90, 300].map(interval_label), ["Disabled", "1 second", "5 seconds", "1 minute", "90 seconds", "5 minutes"]);
    }
}
