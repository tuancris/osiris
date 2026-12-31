//! Two small popups of the data grid with a search field over a list: the columns of the view
//! (show, hide, reorder, go to) and the rows a foreign key can point to.

use super::data::Page;
use super::dbicons as ic;
use super::engine::{self, engine};
use super::output::Output;
use super::sqltext::{qualified, quote_ident};
use crate::icons::{self, Icon};
use crate::win::app::{App, Hit, Tool};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::panel::Dialog;
use crate::win::ui::TextField;
use ide_core::CancellationToken;
use ide_db::{DataSource, DbDriver, DbManager, ForeignKey};
use std::any::Any;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const SEARCH: u32 = 1;
pub const OK: u32 = 2;
pub const CANCEL: u32 = 3;
pub const UP: u32 = 4;
pub const DOWN: u32 = 5;
pub const SHOW_ALL: u32 = 6;
const LIST: u32 = 7;
pub const ROW: u32 = 100;
const ROW_H: f32 = 26.0;

/// The search field and the scrolled list both dialogs share.
struct List {
    field: TextField,
    field_r: R,
    rect: R,
    sel: usize,
    scroll: f32,
    reveal: bool,
}

struct Line {
    icon: Icon,
    text: String,
    note: String,
    /// `None`: no check mark.
    checked: Option<bool>,
}

impl List {
    fn new(placeholder: &str) -> Self {
        Self { field: TextField::default().placeholder(placeholder), field_r: R::default(), rect: R::default(), sel: 0, scroll: 0.0, reveal: false }
    }

    fn paint(&mut self, a: &mut App, b: R, n: usize, line: &dyn Fn(usize) -> Line, empty: &str) {
        let t = a.theme;
        self.field.search_icon = true;
        self.field_r = R::new(b.x, b.y, b.w, 28.0);
        a.ui_field(&mut self.field, self.field_r, true, Hit::Dialog(SEARCH));
        let r = R::new(b.x, b.y + 36.0, b.w, b.h - 36.0);
        self.rect = r;
        a.gfx.fill_round(r, 4.0, t.input_bg);
        a.push_hit(r, Hit::Dialog(LIST));
        self.sel = self.sel.min(n.saturating_sub(1));
        let y = self.sel as f32 * ROW_H;
        if std::mem::take(&mut self.reveal) {
            self.scroll = self.scroll.clamp((y + ROW_H - r.h).max(0.0), y);
        }
        self.scroll = self.scroll.clamp(0.0, (n as f32 * ROW_H - r.h).max(0.0));
        if n == 0 {
            a.gfx.text(empty, r, Font::Ui13, t.fg_muted, Align::Center);
        }
        a.gfx.clip(r.inset(1.0, 1.0));
        let first = (self.scroll / ROW_H) as usize;
        for i in first..n.min(first + (r.h / ROW_H) as usize + 2) {
            let l = line(i);
            let row = R::new(r.x + 1.0, r.y + i as f32 * ROW_H - self.scroll, r.w - 2.0, ROW_H);
            if i == self.sel {
                a.gfx.fill_round(row.inset(3.0, 0.0), 4.0, t.tree_selected);
            }
            let mut x = row.x + 10.0;
            let faint = l.checked == Some(false);
            if let Some(on) = l.checked {
                if on {
                    a.gfx.icon(icons::CHECKED, t.dark, x, row.y + 5.0, 16.0);
                }
                x += 22.0;
            }
            a.gfx.icon(l.icon, t.dark, x, row.y + 5.0, 16.0);
            x += 22.0;
            let w = a.gfx.measure(&l.text, Font::Ui13).min(row.r() - x - 10.0);
            a.gfx.text(&l.text, R::new(x, row.y, w + 2.0, ROW_H), Font::Ui13, if faint { t.fg_muted } else { t.fg_strong }, Align::Left);
            a.gfx.text(&l.note, R::new(x + w + 10.0, row.y, (row.r() - x - w - 24.0).max(0.0), ROW_H), Font::Ui12, t.fg_muted, Align::Left);
        }
        a.gfx.unclip();
        // Only what is visible takes the mouse.
        for i in first..n.min(first + (r.h / ROW_H) as usize + 1) {
            let y0 = (r.y + i as f32 * ROW_H - self.scroll).max(r.y);
            let y1 = (r.y + (i + 1) as f32 * ROW_H - self.scroll).min(r.b());
            if y1 > y0 {
                a.push_hit(R::new(r.x, y0, r.w - 12.0, y1 - y0), Hit::Dialog(ROW + i as u32));
            }
        }
        a.ui_vscroll(r, n as f32 * ROW_H, self.scroll, None);
        a.gfx.stroke_round(r, 4.0, t.border_popup, 1.0);
    }

    /// Keys that move in the list.
    fn key(&mut self, vk: u16, m: &Mods, n: usize) -> bool {
        let last = n.saturating_sub(1);
        self.sel = match VIRTUAL_KEY(vk) {
            VK_UP if !m.alt => self.sel.checked_sub(1).unwrap_or(last),
            VK_DOWN if !m.alt => if self.sel >= last { 0 } else { self.sel + 1 },
            VK_PRIOR => self.sel.saturating_sub(10),
            VK_NEXT => (self.sel + 10).min(last),
            _ => return false,
        };
        self.reveal = true;
        true
    }
}

fn buttons(a: &mut App, b: R, ok: &str, enabled: bool) {
    let (cw, ow, y) = (a.button_w("Cancel"), a.button_w(ok), b.b() - 40.0);
    a.ui_button(R::new(b.r() - 16.0 - cw, y, cw, 28.0), "Cancel", false, true, Hit::Dialog(CANCEL));
    a.ui_button(R::new(b.r() - 26.0 - cw - ow, y, ow, 28.0), ok, true, enabled, Hit::Dialog(OK));
}

// ---------------------------------------------------------------- columns

struct Column {
    /// Its place in the result.
    at: usize,
    name: String,
    note: String,
    icon: Icon,
    shown: bool,
}

pub struct ColumnsDialog {
    view: u32,
    title: String,
    /// In the order of the grid.
    items: Vec<Column>,
    list: List,
    done: bool,
}

/// The columns of a view: `cols` are the shown ones, `order` all of them in their last order.
pub fn columns(a: &mut App, view: u32, title: &str, page: &Page, order: &[usize]) {
    let heads = page.all_heads();
    let items = order
        .iter()
        .filter_map(|&at| {
            let h = heads.get(at)?;
            Some(Column { at, name: h.name.clone(), note: h.note.clone(), icon: h.icon.unwrap_or(ic::COLUMN), shown: page.arranged().contains(&at) })
        })
        .collect();
    a.open_dialog(Box::new(ColumnsDialog { view, title: format!("Columns of {title}"), items, list: List::new("Search columns"), done: false }));
}

impl ColumnsDialog {
    /// The items that fit the search; names that start with it first.
    fn found(&self) -> Vec<usize> {
        let q = self.list.field.text.trim().to_lowercase();
        let (mut a, mut b) = (vec![], vec![]);
        for (i, c) in self.items.iter().enumerate() {
            let n = c.name.to_lowercase();
            if n.starts_with(&q) { a.push(i) } else if n.contains(&q) { b.push(i) }
        }
        a.extend(b);
        a
    }

    fn apply(&mut self, a: &mut App, go: Option<usize>) {
        let shown: Vec<usize> = self.items.iter().filter(|c| c.shown).map(|c| c.at).collect();
        if shown.is_empty() {
            return;
        }
        let order: Vec<usize> = self.items.iter().map(|c| c.at).collect();
        let id = self.view;
        a.panel::<Output, _>(Tool::DatabaseOutput, |o, _| {
            if let Some(v) = o.view_mut(id) {
                v.arrange(order, shown, go);
            }
        });
        self.done = true;
    }

    fn shift(&mut self, by: isize) {
        // Moving among filtered columns would jump over hidden ones.
        if !self.list.field.text.trim().is_empty() {
            return;
        }
        let to = self.list.sel as isize + by;
        if to >= 0 && (to as usize) < self.items.len() {
            self.items.swap(self.list.sel, to as usize);
            self.list.sel = to as usize;
            self.list.reveal = true;
        }
    }

    fn toggle(&mut self, i: usize) {
        if let Some(&c) = self.found().get(i) {
            self.items[c].shown = !self.items[c].shown;
        }
    }
}

impl Dialog for ColumnsDialog {
    fn title(&self) -> String {
        self.title.clone()
    }
    fn size(&self) -> (f32, f32) {
        (460.0, 520.0)
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let found = self.found();
        let items = &self.items;
        let line = |i: usize| {
            let c = &items[found[i]];
            Line { icon: c.icon, text: c.name.clone(), note: c.note.clone(), checked: Some(c.shown) }
        };
        self.list.paint(a, R::new(b.x + 16.0, b.y + 12.0, b.w - 32.0, b.h - 100.0), found.len(), &line, "No matching columns");
        let free = self.list.field.text.trim().is_empty();
        let y = b.b() - 80.0;
        let on = self.items.iter().filter(|c| c.shown).count();
        a.ui_icon_button(b.x + 16.0, y, icons::ARROW_UP, Hit::Dialog(UP), free && self.list.sel > 0);
        a.ui_icon_button(b.x + 44.0, y, icons::ARROW_DOWN, Hit::Dialog(DOWN), free && self.list.sel + 1 < self.items.len());
        let label = if on < self.items.len() { "Show All" } else { "Hide All" };
        let w = a.button_w(label);
        a.ui_button(R::new(b.x + 80.0, y - 1.0, w, 26.0), label, false, true, Hit::Dialog(SHOW_ALL));
        a.gfx.text(&format!("{on} of {} shown", self.items.len()), R::new(b.x + 92.0 + w, y, 200.0, 24.0), Font::Ui12, a.theme.fg_muted, Align::Left);
        buttons(a, b, "OK", on > 0);
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            SEARCH => self.list.field.click(a, self.list.field_r, x, y, crate::win::input::mods().shift, clicks),
            OK => self.apply(a, None),
            CANCEL => self.done = true,
            UP => self.shift(-1),
            DOWN => self.shift(1),
            SHOW_ALL => {
                let on = self.items.iter().any(|c| !c.shown);
                self.items.iter_mut().for_each(|c| c.shown = on);
            }
            ROW.. => {
                self.list.sel = (id - ROW) as usize;
                // The check mark toggles, a double click goes to the column.
                if x < self.list.rect.x + 30.0 { self.toggle(self.list.sel) } else if clicks == 2 { self.go(a) }
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_UP if m.alt => self.shift(-1),
            VK_DOWN if m.alt => self.shift(1),
            VK_RETURN if !m.ctrl => self.go(a),
            VK_RETURN => self.apply(a, None),
            _ => {
                let n = self.found().len();
                return self.list.key(vk, m, n) || self.list.field.key(vk, m, a.hwnd);
            }
        }
        true
    }
    fn char(&mut self, _: &mut App, ch: char) -> bool {
        if ch == ' ' {
            self.toggle(self.list.sel);
            return true;
        }
        self.list.sel = 0;
        self.list.field.char(ch)
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) {
        self.list.scroll += lines * ROW_H;
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == SEARCH
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        match id {
            UP => Some(("Move Up".into(), "Alt+Up")),
            DOWN => Some(("Move Down".into(), "Alt+Down")),
            _ => None,
        }
    }
}

impl ColumnsDialog {
    /// Enter: selects the column in the grid, showing it when it was hidden.
    fn go(&mut self, a: &mut App) {
        if let Some(&i) = self.found().get(self.list.sel) {
            self.items[i].shown = true;
            let at = self.items[i].at;
            self.apply(a, Some(at));
        }
    }
}

// ---------------------------------------------------------------- foreign keys

type Rows = Result<Vec<(String, String)>, String>;

/// The rows a foreign key can point to: key and a name, searched on the server.
pub struct ReferenceDialog {
    view: u32,
    cell: (usize, usize),
    db: Arc<DbManager>,
    source: DataSource,
    key: ForeignKey,
    /// The column that names a row; `None` until the table is known.
    label: Option<Option<String>>,
    rows: Vec<(String, String)>,
    error: Option<String>,
    busy: bool,
    list: List,
    seq: u32,
    cancel: CancellationToken,
    tx: Sender<(u32, Option<String>, Rows)>,
    rx: Receiver<(u32, Option<String>, Rows)>,
    done: bool,
}

pub fn reference(a: &mut App, view: u32, cell: (usize, usize), db: Arc<DbManager>, source: DataSource, key: ForeignKey) {
    let (tx, rx) = channel();
    let list = List::new("Search");
    let mut d = ReferenceDialog { view, cell, db, source, key, label: None, rows: vec![], error: None, busy: false, list, seq: 0, cancel: CancellationToken::new(), tx, rx, done: false };
    d.search(a);
    a.open_dialog(Box::new(d));
}

/// The query of the chooser. The key matches from its start, the name anywhere.
pub fn reference_sql(key: &ForeignKey, label: Option<&str>, text: &str, driver: DbDriver) -> String {
    let table = qualified(&key.ref_schema, &key.ref_table, driver);
    let id = quote_ident(&key.ref_columns[0], driver);
    let name = label.map_or("NULL".into(), |l| quote_ident(l, driver));
    let as_text = |c: &str| match driver {
        DbDriver::Mysql => format!("CAST({c} AS CHAR)"),
        DbDriver::Oracle => format!("TO_CHAR({c})"),
        DbDriver::SqlServer => format!("CAST({c} AS NVARCHAR(4000))"),
        _ => format!("CAST({c} AS TEXT)"),
    };
    let mut sql = format!("SELECT {}{id}, {name} FROM {table}", if driver == DbDriver::SqlServer { "TOP 200 " } else { "" });
    let text = text.trim().to_lowercase();
    if !text.is_empty() {
        // `!` as the escape: a backslash means different things in different databases.
        let t: String = text.chars().flat_map(|c| if matches!(c, '!' | '%' | '_') { vec!['!', c] } else { vec![c] }).collect();
        let t = ide_db::sql::quote_literal(driver, &t);
        let t = &t[1..t.len() - 1];
        sql.push_str(&format!(" WHERE LOWER({}) LIKE '{t}%' ESCAPE '!'", as_text(&id)));
        if label.is_some() {
            sql.push_str(&format!(" OR LOWER({}) LIKE '%{t}%' ESCAPE '!'", as_text(&name)));
        }
    }
    sql.push_str(&format!(" ORDER BY {}", if label.is_some() { "2, 1" } else { "1" }));
    match driver {
        DbDriver::SqlServer => {}
        DbDriver::Oracle => sql.push_str(" FETCH FIRST 200 ROWS ONLY"),
        _ => sql.push_str(" LIMIT 200"),
    }
    sql
}

impl Drop for ReferenceDialog {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl ReferenceDialog {
    fn search(&mut self, a: &App) {
        self.cancel.cancel();
        self.cancel = CancellationToken::new();
        self.seq += 1;
        self.busy = true;
        let (seq, cancel, db, tx, notify) = (self.seq, self.cancel.clone(), self.db.clone(), self.tx.clone(), a.notify());
        let (id, driver, key, known, text) = (self.source.id.clone(), self.source.driver, self.key.clone(), self.label.clone(), self.list.field.text.clone());
        engine(a.notify()).spawn(async move {
            // Typing goes on: only the last text is searched.
            if known.is_some() {
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            }
            if cancel.is_cancelled() {
                return;
            }
            let mut label = known.flatten();
            let r = async {
                if seq == 1 {
                    let d = db.table_details(&id, &key.ref_schema, &key.ref_table).await?;
                    label = naming_column(d.columns.iter().map(|c| (c.name.as_str(), c.data_type.as_str())), &key.ref_columns[0]);
                }
                let sql = reference_sql(&key, label.as_deref(), &text, driver);
                // Not `execute`: a search does not belong in the query history.
                db.pool(&id).await?.execute(&sql, 200, &cancel).await
            }
            .await;
            let rows = r.map_err(engine::msg).map(|r| {
                r.rows.into_iter().filter_map(|r| { let mut r = r.into_iter(); Some((r.next()??, r.next().flatten().unwrap_or_default())) }).collect()
            });
            let _ = tx.send((seq, label, rows));
            notify();
        });
    }

    fn choose(&mut self, a: &mut App) {
        let Some((id, _)) = self.rows.get(self.list.sel).cloned() else { return };
        let (view, cell) = (self.view, self.cell);
        a.panel::<Output, _>(Tool::DatabaseOutput, |o, _| {
            if let Some(v) = o.view_mut(view) {
                v.put(cell, Some(id));
            }
        });
        self.done = true;
    }
}

/// The column that names a row for people, as Odoo and most schemas call it, else the first text.
pub fn naming_column<'a>(columns: impl Iterator<Item = (&'a str, &'a str)>, key: &str) -> Option<String> {
    let columns: Vec<_> = columns.filter(|(n, _)| *n != key).collect();
    let text = |t: &str| { let t = t.to_ascii_lowercase(); !t.ends_with("[]") && ["char", "text", "json", "clob"].iter().any(|k| t.contains(k)) };
    ["complete_name", "display_name", "name", "title", "label", "login", "email", "code"]
        .iter()
        .find_map(|w| columns.iter().find(|(n, _)| n.eq_ignore_ascii_case(w)))
        .or_else(|| columns.iter().find(|(_, t)| text(t)))
        .map(|(n, _)| n.to_string())
}

impl Dialog for ReferenceDialog {
    fn title(&self) -> String {
        format!("{} → {}", self.key.columns.first().map_or("", String::as_str), self.key.ref_table)
    }
    fn size(&self) -> (f32, f32) {
        (520.0, 460.0)
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn poll(&mut self, _: &mut App) {
        while let Ok((seq, label, r)) = self.rx.try_recv() {
            if seq != self.seq {
                continue;
            }
            self.busy = false;
            self.label = Some(label);
            (self.rows, self.error) = match r {
                Ok(v) => (v, None),
                Err(e) => (vec![], Some(e)),
            };
            (self.list.sel, self.list.scroll) = (0, 0.0);
        }
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let rows = &self.rows;
        let line = |i: usize| {
            let (id, name) = &rows[i];
            let clean = |s: &str| s.chars().take(200).map(|c| if c.is_control() { ' ' } else { c }).collect::<String>();
            if name.is_empty() { Line { icon: ic::KEY, text: clean(id), note: String::new(), checked: None } } else { Line { icon: ic::KEY, text: clean(name), note: clean(id), checked: None } }
        };
        let empty = if self.error.is_some() { "" } else if self.busy { "Loading…" } else { "No rows" };
        self.list.paint(a, R::new(b.x + 16.0, b.y + 12.0, b.w - 32.0, b.h - 66.0), rows.len(), &line, empty);
        if let Some(e) = &self.error {
            let r = self.list.rect.inset(12.0, 10.0);
            a.gfx.paragraph(e, r, Font::Ui13, a.theme.danger);
        }
        buttons(a, b, "OK", !self.rows.is_empty());
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            SEARCH => self.list.field.click(a, self.list.field_r, x, y, crate::win::input::mods().shift, clicks),
            OK => self.choose(a),
            CANCEL => self.done = true,
            ROW.. => {
                self.list.sel = (id - ROW) as usize;
                if clicks == 2 {
                    self.choose(a)
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        if VIRTUAL_KEY(vk) == VK_RETURN {
            self.choose(a);
            return true;
        }
        if self.list.key(vk, m, self.rows.len()) {
            return true;
        }
        let before = self.list.field.text.clone();
        let used = self.list.field.key(vk, m, a.hwnd);
        if before != self.list.field.text {
            self.search(a);
        }
        used
    }
    fn char(&mut self, a: &mut App, ch: char) -> bool {
        let used = self.list.field.char(ch);
        if used {
            self.search(a);
        }
        used
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) {
        self.list.scroll += lines * ROW_H;
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == SEARCH
    }
}

#[cfg(test)]
impl ReferenceDialog {
    pub fn rows(&self) -> &[(String, String)] {
        if self.busy { &[] } else { &self.rows }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooser_query() {
        let key = ForeignKey { schema: "public".into(), table: "sale".into(), columns: vec!["partner_id".into()], ref_schema: "public".into(), ref_table: "res_partner".into(), ref_columns: vec!["id".into()], name: None, on_delete: None, on_update: None };
        assert_eq!(reference_sql(&key, Some("name"), "", DbDriver::Postgres), "SELECT id, name FROM public.res_partner ORDER BY 2, 1 LIMIT 200");
        assert_eq!(
            reference_sql(&key, Some("name"), "O'N_", DbDriver::Postgres),
            "SELECT id, name FROM public.res_partner WHERE LOWER(CAST(id AS TEXT)) LIKE 'o''n!_%' ESCAPE '!' OR LOWER(CAST(name AS TEXT)) LIKE '%o''n!_%' ESCAPE '!' ORDER BY 2, 1 LIMIT 200"
        );
        assert_eq!(reference_sql(&key, None, "7", DbDriver::SqlServer), "SELECT TOP 200 id, NULL FROM public.res_partner WHERE LOWER(CAST(id AS NVARCHAR(4000))) LIKE '7%' ESCAPE '!' ORDER BY 1");
        assert_eq!(naming_column([("id", "integer"), ("ref", "text"), ("name", "jsonb")].into_iter(), "id"), Some("name".into()));
        assert_eq!(naming_column([("id", "integer"), ("n", "integer")].into_iter(), "id"), None);
    }
}
