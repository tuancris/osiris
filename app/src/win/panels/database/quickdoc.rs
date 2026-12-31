//! Quick Documentation of the Database tree: what an object is, its columns and keys, how big it
//! is, its first rows and its definition, in a popup next to its row.

use super::dbdialog::{Fetch, Preview};
use super::engine::Inbox;
use super::explorer::{self, At, Go};
use super::{dbicons as ic, engine::engine};
use crate::icons::Icon;
use crate::win::app::{App, Hit};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::panel::Dialog;
use crate::win::ui::wrap_rows;
use ide_core::CancellationToken;
use ide_db::{DbDriver as D, DbKeyKind, DbObjectKind, DbTableKind, QueryResult, TableDetails, sql};
use std::any::Any;

const W: f32 = 640.0;
const LINE: f32 = 22.0;
const DATA: u32 = 1;
const PREVIEW: u32 = 2;
const BODY: u32 = 3;
const SAMPLE: u64 = 5;
/// Columns listed before "… more".
const COLUMNS: usize = 200;

/// What the tree knows of the object already.
pub struct About {
    pub icon: Option<Icon>,
    pub title: String,
    pub kind: String,
    pub driver: D,
    pub rows: Vec<(&'static str, String)>,
    /// SQL that says it all: of a column, key or index.
    pub definition: String,
    /// Its columns, size and first rows are read.
    pub table: Option<(At, DbTableKind)>,
    /// Its definition is read.
    pub object: Option<(At, DbObjectKind, String)>,
}

enum Line {
    Pair(String, String),
    Head(String),
    Column(Icon, String, String),
    Cells(Vec<(String, f32)>, bool),
    Text(String, bool),
}

pub struct QuickDoc {
    about: About,
    at: (f32, f32),
    details: Fetch<TableDetails>,
    /// Rows (and whether that is all) and bytes.
    size: Fetch<(String, Option<u64>)>,
    sample: Fetch<QueryResult>,
    ddl: Fetch<String>,
    cancel: CancellationToken,
    lines: Vec<Line>,
    stale: bool,
    preview: Preview,
    scroll: f32,
    split: f32,
    done: bool,
}
impl Drop for QuickDoc {
    fn drop(&mut self) {
        self.cancel.cancel()
    }
}

fn grouped(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',')
        }
        out.push(c)
    }
    out
}
/// The catalog's own estimate; only SQLite, which has none, counts, and not far.
fn size_sql(d: D, at: &At) -> Option<String> {
    let text = |s: &str| format!("'{}'", s.replace('\'', "''"));
    Some(match d {
        D::Postgres => format!(
            "SELECT c.reltuples::bigint, pg_total_relation_size(c.oid) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = {} AND c.relname = {}",
            text(&at.schema),
            text(&at.table)
        ),
        D::Mysql => format!(
            "SELECT table_rows, data_length + index_length FROM information_schema.tables WHERE table_schema = {} AND table_name = {}",
            text(&at.schema.replace('\\', "\\\\")),
            text(&at.table.replace('\\', "\\\\"))
        ),
        D::Sqlite => format!("SELECT count(*) FROM (SELECT 1 FROM {} LIMIT 100001)", sql::qualified(d, &at.schema, &at.table)),
        _ => return None,
    })
}

pub fn open(a: &mut App, about: About, at: (f32, f32)) {
    let mut q = QuickDoc { at, details: Fetch::default(), size: Fetch::default(), sample: Fetch::default(), ddl: Fetch::default(), cancel: CancellationToken::new(), lines: vec![], stale: true, preview: Preview::default(), scroll: 0.0, split: 0.0, done: false, about };
    q.preview.set(q.about.definition.clone());
    if let Some((t, kind)) = q.about.table.clone() {
        let d = q.about.driver;
        let k = t.clone();
        q.details.start(a, move |db| async move { db.table_details(&k.target, &k.schema, &k.table).await });
        let (k, cancel) = (t.clone(), q.cancel.clone());
        q.sample.start(a, move |db| async move { db.table_page(&k.target, &k.schema, &k.table, None, &[], 0, SAMPLE, &cancel).await.map(|p| p.result) });
        if let Some(s) = size_sql(d, &t).filter(|_| kind != DbTableKind::View) {
            let (k, cancel) = (t.clone(), q.cancel.clone());
            q.size.start(a, move |db| async move {
                let r = db.execute(&k.target, &s, 1, &cancel).await?;
                let cell = |i: usize| r.rows.first().and_then(|r| r.get(i)).and_then(|c| c.as_ref()).and_then(|c| c.parse::<i64>().ok());
                let rows = match cell(0) {
                    Some(n) if d == D::Sqlite && n > 100_000 => "more than 100,000".into(),
                    Some(n) if n >= 0 => format!("{}{}", if d == D::Sqlite { "" } else { "about " }, grouped(n as u64)),
                    _ => String::new(),
                };
                Ok((rows, cell(1).map(|n| n.max(0) as u64)))
            });
        }
        q.ddl.start(a, move |db| async move { db.ddl(&t.target, &t.schema, &t.table).await });
    } else if let Some((t, kind, name)) = q.about.object.clone() {
        q.ddl.start(a, move |db| async move { db.object_ddl(&t.target, &t.schema, kind, &name).await });
    }
    if q.ddl.loading() {
        q.preview.set("-- Loading…".into())
    }
    a.open_dialog(Box::new(q));
}

impl QuickDoc {
    fn layout(&mut self, a: &App) {
        let measure = |s: &str| a.gfx.measure(s, Font::Ui13);
        let mut out = Vec::new();
        let pair = |out: &mut Vec<Line>, k: &str, v: &str| {
            for (i, (from, to)) in wrap_rows(v, W - 160.0, &measure).into_iter().take(8).enumerate() {
                out.push(Line::Pair(if i == 0 { format!("{k}:") } else { String::new() }, v[from..to].to_owned()))
            }
        };
        for (k, v) in self.about.rows.iter().filter(|r| !r.1.trim().is_empty()) {
            pair(&mut out, k, v)
        }
        if let Some((rows, bytes)) = self.size.ok() {
            if !rows.is_empty() {
                pair(&mut out, "Rows", rows)
            }
            if let Some(b) = bytes {
                pair(&mut out, "Size", &crate::win::viewers::size_text(*b))
            }
        }
        if let Some(t) = self.details.ok() {
            if let Some(c) = t.comment.as_deref().filter(|c| !c.trim().is_empty()) {
                pair(&mut out, "Comment", c)
            }
            out.push(Line::Head(format!("Columns ({})", t.columns.len())));
            for c in t.columns.iter().take(COLUMNS) {
                let foreign = t.foreign_keys.iter().find(|f| f.columns.contains(&c.name));
                let icon = if c.primary_key {
                    ic::COLUMN_KEY
                } else if foreign.is_some() {
                    ic::COLUMN_FK
                } else {
                    ic::COLUMN
                };
                let mut s = c.data_type.clone();
                if !c.nullable {
                    s.push_str(" not null")
                }
                if let Some(d) = &c.default {
                    s.push_str(&format!(" = {d}"))
                }
                if let Some(f) = foreign {
                    s.push_str(&format!(" → {}", f.ref_table))
                }
                if let Some(c) = c.comment.as_deref().filter(|c| !c.trim().is_empty()) {
                    s.push_str(&format!(" · {}", c.split_whitespace().collect::<Vec<_>>().join(" ")))
                }
                out.push(Line::Column(icon, c.name.clone(), s));
            }
            if t.columns.len() > COLUMNS {
                out.push(Line::Text(format!("{} more", t.columns.len() - COLUMNS), false))
            }
            let mut group = |title: &str, rows: Vec<(Icon, String, String)>| {
                if !rows.is_empty() {
                    out.push(Line::Head(format!("{title} ({})", rows.len())));
                    out.extend(rows.into_iter().map(|(i, n, s)| Line::Column(i, n, s)));
                }
            };
            group("Keys", t.indexes.iter().filter(|i| i.key.is_some()).map(|i| (ic::KEY, i.name.clone(), format!("{} ({})", if i.key == Some(DbKeyKind::Primary) { "primary" } else { "unique" }, i.columns.join(", ")))).collect());
            group("Foreign keys", t.foreign_keys.iter().map(|f| (ic::FOREIGN_KEY, f.name.clone().unwrap_or_else(|| f.columns.join(", ")), format!("({}) → {} ({})", f.columns.join(", "), f.ref_table, f.ref_columns.join(", ")))).collect());
            group("Indexes", t.indexes.iter().filter(|i| i.key.is_none()).map(|i| (ic::INDEX, i.name.clone(), format!("{}({})", if i.unique { "unique " } else { "" }, i.columns.join(", ")))).collect());
            group("Checks", t.checks.iter().map(|c| (ic::CHECK, c.name.clone(), c.expression.clone())).collect());
        } else if let Some(e) = self.details.error() {
            out.push(Line::Text(e.to_owned(), true))
        } else if self.details.loading() {
            out.push(Line::Text("Loading…".into(), false))
        }
        if let Some(r) = self.sample.ok() {
            out.push(Line::Head("First rows".into()));
            if r.rows.is_empty() {
                out.push(Line::Text("No rows".into(), false))
            } else {
                let short = |s: &str| s.chars().take(40).map(|c| if c.is_control() { ' ' } else { c }).collect::<String>();
                let cell = |c: &Option<String>| c.as_deref().map_or("<null>".into(), short);
                let mut left = W - 32.0;
                let mut widths = Vec::new();
                for (i, c) in r.columns.iter().enumerate() {
                    let w = r.rows.iter().filter_map(|r| r.get(i)).map(|c| measure(&cell(c))).fold(measure(&c.name), f32::max).min(150.0) + 14.0;
                    if w > left {
                        break;
                    }
                    left -= w;
                    widths.push(w);
                }
                out.push(Line::Cells(widths.iter().zip(&r.columns).map(|(w, c)| (c.name.clone(), *w)).collect(), true));
                for row in &r.rows {
                    out.push(Line::Cells(widths.iter().zip(row).map(|(w, c)| (cell(c), *w)).collect(), false))
                }
            }
        }
        self.lines = out;
    }
    fn body(&self) -> f32 {
        (self.lines.len() as f32 * LINE).clamp(LINE, 330.0)
    }
    fn has_sql(&self) -> bool {
        !self.preview.sql().is_empty()
    }
    fn sql_height(&self) -> f32 {
        if self.has_sql() { (self.preview.sql().lines().count() as f32 * 18.0 + 14.0).clamp(50.0, 170.0) } else { 0.0 }
    }
    fn data(&mut self, a: &mut App) {
        if let Some((t, kind)) = self.about.table.clone() {
            engine(a.notify()).post(Inbox::Explorer, explorer::Msg::Go(t, kind, Go::Rows));
            self.done = true;
        }
    }
    #[cfg(test)]
    pub fn text(&self) -> String {
        let mut s = format!("{} {}\n", self.about.kind, self.about.title);
        for l in &self.lines {
            match l {
                Line::Pair(k, v) => s.push_str(&format!("{k} {v}\n")),
                Line::Head(h) | Line::Text(h, _) => s.push_str(&format!("{h}\n")),
                Line::Column(_, n, d) => s.push_str(&format!("{n} {d}\n")),
                Line::Cells(c, _) => s.push_str(&format!("{}\n", c.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join("|"))),
            }
        }
        s + self.preview.sql()
    }
    #[cfg(test)]
    pub fn loading(&self) -> bool {
        self.details.loading() || self.size.loading() || self.sample.loading() || self.ddl.loading()
    }
}

impl Dialog for QuickDoc {
    fn chromeless(&self) -> bool {
        true
    }
    fn floating(&self) -> Option<R> {
        Some(R::new(self.at.0.max(1.0), self.at.1.max(1.0), W, 1.0))
    }
    fn title(&self) -> String {
        "Quick Documentation".into()
    }
    fn size(&self) -> (f32, f32) {
        let link = if self.about.table.is_some() { 32.0 } else { 0.0 };
        let sql = if self.has_sql() { self.sql_height() + 10.0 } else { 0.0 };
        (W, 40.0 + self.body() + 10.0 + sql + link)
    }
    fn prepare(&mut self, a: &mut App) {
        if std::mem::take(&mut self.stale) {
            self.layout(a)
        }
        // Not against the edge of the window.
        self.at.0 = self.at.0.min(a.width - W - 8.0);
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn poll(&mut self, _: &mut App) {
        self.stale |= self.details.poll() | self.size.poll() | self.sample.poll();
        if self.ddl.poll() {
            let sql = match (self.ddl.ok(), self.ddl.error()) {
                (Some(s), _) => s.trim_end().to_owned(),
                (_, e) => e.unwrap_or_default().lines().map(|l| format!("-- {l}")).collect::<Vec<_>>().join("\n"),
            };
            self.preview.set(sql);
        }
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let mut x = b.x + 16.0;
        if let Some(i) = self.about.icon {
            a.gfx.icon(i, t.dark, x, b.y + 12.0, 16.0);
            x += 22.0;
        }
        a.gfx.text(&self.about.title, R::new(x, b.y + 8.0, b.r() - x - 12.0, 24.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        x += a.gfx.measure(&self.about.title, Font::Ui13Bold) + 8.0;
        if x < b.r() - 40.0 {
            a.gfx.text(&self.about.kind, R::new(x, b.y + 8.0, b.r() - x - 12.0, 24.0), Font::Ui13, t.fg_muted, Align::Left);
        }
        let r = R::new(b.x, b.y + 38.0, b.w, self.body());
        self.split = r.b();
        let total = self.lines.len() as f32 * LINE;
        self.scroll = self.scroll.clamp(0.0, (total - r.h).max(0.0));
        a.push_hit(r, Hit::Dialog(BODY));
        a.gfx.clip(r);
        let w = r.w - 32.0;
        for (i, l) in self.lines.iter().enumerate().skip((self.scroll / LINE) as usize).take((r.h / LINE) as usize + 2) {
            let (x, y) = (r.x + 16.0, r.y + i as f32 * LINE - self.scroll);
            match l {
                Line::Pair(k, v) => {
                    a.gfx.text(k, R::new(x, y, 110.0, LINE), Font::Ui13, t.fg_muted, Align::Left);
                    a.gfx.text(v, R::new(x + 114.0, y, w - 114.0, LINE), Font::Ui13, t.fg_strong, Align::Left);
                }
                Line::Head(h) => {
                    a.gfx.text(h, R::new(x, y, w, LINE), Font::Ui12, t.fg_muted, Align::Left);
                    let from = x + a.gfx.measure(h, Font::Ui12) + 8.0;
                    a.gfx.fill(R::new(from, y + LINE / 2.0, (x + w - from).max(0.0), 1.0), t.border_popup);
                }
                Line::Column(icon, n, s) => {
                    a.gfx.icon(*icon, t.dark, x, y + 3.0, 16.0);
                    let nw = a.gfx.measure(n, Font::Ui13).min(w - 40.0);
                    a.gfx.text(n, R::new(x + 22.0, y, nw + 2.0, LINE), Font::Ui13, t.fg_strong, Align::Left);
                    let from = x + 22.0 + nw + 10.0;
                    a.gfx.text(s, R::new(from, y, (x + w - from).max(0.0), LINE), Font::Ui13, t.fg_muted, Align::Left);
                }
                Line::Cells(cells, head) => {
                    let mut cx = x;
                    if *head {
                        a.gfx.fill(R::new(x, y, w, LINE), t.input_bg);
                    }
                    for (c, cw) in cells {
                        let color = if *head { t.fg_muted } else if c == "<null>" { t.fg_faint } else { t.fg_strong };
                        a.gfx.text(c, R::new(cx + 4.0, y, cw - 8.0, LINE), Font::Ui13, color, Align::Left);
                        cx += cw;
                    }
                }
                Line::Text(s, error) => a.gfx.text(s, R::new(x, y, w, LINE), Font::Ui13, if *error { t.danger } else { t.fg_muted }, Align::Left),
            }
        }
        a.gfx.unclip();
        a.ui_vscroll(R::new(r.x, r.y, r.w - 3.0, r.h), total, self.scroll, None);
        let mut y = r.b() + 10.0;
        if self.has_sql() {
            let h = self.sql_height();
            self.preview.paint(a, R::new(b.x + 12.0, y, b.w - 24.0, h), Hit::Dialog(PREVIEW));
            y += h + 6.0;
        }
        if self.about.table.is_some() {
            let label = "Show table data";
            let r = R::new(b.x + 16.0, y, a.gfx.measure(label, Font::Ui13) + 4.0, 24.0);
            a.gfx.text(label, r, Font::Ui13, t.link, Align::Left);
            a.push_hit(r, Hit::Dialog(DATA));
            a.gfx.text("F4", R::new(r.r() + 6.0, y, 30.0, 24.0), Font::Ui12, t.fg_faint, Align::Left);
        }
    }
    fn click(&mut self, a: &mut App, id: u32, _: f32, _: f32, _: u32) {
        if id == DATA {
            self.data(a)
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        match VIRTUAL_KEY(vk) {
            VK_F4 => self.data(a),
            VK_C if m.ctrl => {
                crate::win::sys::clipboard_set(a.hwnd, self.preview.sql());
                a.flash("Definition copied");
            }
            VK_Q if m.ctrl => self.done = true,
            VK_DOWN => self.scroll += LINE,
            VK_UP => self.scroll -= LINE,
            VK_NEXT => self.scroll += self.body() - LINE,
            VK_PRIOR => self.scroll -= self.body() - LINE,
            _ => return false,
        }
        true
    }
    fn wheel(&mut self, _: &mut App, _: f32, y: f32, lines: f32) {
        if y > self.split { self.preview.wheel(lines) } else { self.scroll += lines * LINE }
    }
}
