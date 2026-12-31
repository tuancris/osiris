//! Compare Structure: pick two schemas, read them, tick differences, get the migration script.
//! The script opens in the target's console; this dialog never runs it.

use super::compare::{self, GROUPS, Group, Pick, Side, State, TableDiff, Tables};
use super::dbdialog::{Fetch, Preview};
use super::engine::engine;
use super::{console, dbicons as ic, sqlbar};
use crate::icons;
use crate::win::app::{App, Hit};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::menu::{Action, MenuItem};
use crate::win::panel::Dialog;
use crate::win::ui::wrap_rows;
use ide_core::CancellationToken;
use ide_db::{DataSource, DbDriver as D, DbTableKind};
use std::any::Any;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const COMPARE: u32 = 1;
const CLOSE: u32 = 2;
pub const COPY: u32 = 3;
pub const CONSOLE: u32 = 4;
pub const SWAP: u32 = 5;
pub const ONLY: u32 = 6;
const SCRIPT_TAB: u32 = 7;
pub const DDL_TAB: u32 = 8;
const PREVIEW: u32 = 9;
const LIST: u32 = 10;
/// Data source and schema of the source, then of the target.
pub const COMBO: u32 = 20;
const OPTION: u32 = 1_000;
const TICK: u32 = 1_000_000;
const ROW: u32 = 2_000_000;
const H: f32 = 24.0;
const LINE: f32 = 18.0;

#[derive(Default)]
struct End {
    source: Option<DataSource>,
    schema: String,
    schemas: Fetch<Vec<String>>,
}
impl End {
    fn ready(&self) -> bool {
        self.source.is_some() && !self.schema.is_empty()
    }
    fn label(&self) -> String {
        format!("{} · {}", self.source.as_ref().map_or("", |s| &s.name), self.schema)
    }
    fn pick(&mut self, a: &App, s: DataSource, schema: String) {
        let id = s.id.clone();
        self.schema = if schema.is_empty() && s.driver == D::Sqlite { "main".into() } else { schema };
        self.source = Some(s);
        self.schemas.start(a, move |db| async move { db.schemas(&id).await });
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Row {
    Table(usize),
    Group(usize, Group),
    Item(usize, usize),
}
impl Row {
    fn table(self) -> usize {
        match self {
            Row::Table(t) | Row::Group(t, _) | Row::Item(t, _) => t,
        }
    }
}

type Aligned = Vec<(String, String, bool)>;

#[derive(Default)]
pub struct Compare {
    /// Source, target.
    ends: [End; 2],
    read: Fetch<[Tables; 2]>,
    progress: Arc<AtomicUsize>,
    cancel: CancellationToken,
    diffs: Option<Vec<TableDiff>>,
    picked: HashSet<Pick>,
    open: HashSet<usize>,
    everything: bool,
    rows: Vec<Row>,
    at: usize,
    scroll: f32,
    list: R,
    ddl_tab: bool,
    preview: Preview,
    /// The two definitions of a table, wrapped for a width.
    sides: Option<(usize, f32, Aligned)>,
    ddl_scroll: f32,
    split: R,
    done: bool,
}
impl Drop for Compare {
    fn drop(&mut self) {
        self.cancel.cancel()
    }
}

/// Opens with `source` as the source; the target starts on the same server.
pub fn open(a: &mut App, source: Option<(DataSource, String)>) {
    let mut d = Compare::default();
    if let Some((s, schema)) = source {
        d.ends[1].pick(a, s.clone(), if s.driver == D::Sqlite { "main".into() } else { String::new() });
        d.ends[0].pick(a, s, schema);
    }
    a.open_dialog(Box::new(d));
}

fn mark(s: State) -> (&'static str, &'static str) {
    match s {
        State::Added => ("+", "Only in source"),
        State::Removed => ("−", "Only in target"),
        State::Changed => ("≠", "Different"),
        State::Same => ("=", "Identical"),
    }
}

impl Compare {
    fn forget(&mut self) {
        self.cancel.cancel();
        self.read = Fetch::default();
        self.diffs = None;
        self.rows.clear();
        self.sides = None;
        self.preview.set(String::new());
    }
    fn start(&mut self, a: &App) {
        if !self.ends.iter().all(End::ready) {
            return;
        }
        self.forget();
        self.cancel = CancellationToken::new();
        self.progress = Arc::default();
        let [from, to] = [0, 1].map(|i| (self.ends[i].source.as_ref().map(|s| s.id.clone()).unwrap_or_default(), self.ends[i].schema.clone()));
        let (cancel, progress) = (self.cancel.clone(), self.progress.clone());
        let e = engine(a.notify());
        self.read.start(a, move |db| async move {
            let read = |n: usize, _: usize| {
                progress.fetch_add(1, Ordering::Relaxed);
                if n.is_multiple_of(50) {
                    e.wake()
                }
            };
            let (x, y) = futures::future::try_join(db.schema_details(&from.0, &from.1, None, &cancel, read), db.schema_details(&to.0, &to.1, None, &cancel, read)).await?;
            Ok([x, y].map(|v| v.into_iter().filter(|t| t.0.kind == DbTableKind::Table).collect()))
        });
    }
    fn side(&self, i: usize) -> Option<Side<'_>> {
        let e = &self.ends[i];
        Some(Side { driver: e.source.as_ref()?.driver, schema: &e.schema, tables: &self.read.ok()?[i] })
    }
    fn differ(&mut self) {
        let (Some(s), Some(t)) = (self.side(0), self.side(1)) else { return };
        let diffs = compare::diff(&s, &t);
        self.picked = compare::differences(&diffs);
        let changed: Vec<usize> = (0..diffs.len()).filter(|&i| diffs[i].state == State::Changed).collect();
        // A few changed tables show at once what differs.
        self.open = if changed.len() <= 20 { changed.into_iter().collect() } else { HashSet::new() };
        self.diffs = Some(diffs);
        (self.at, self.scroll, self.ddl_scroll) = (0, 0.0, 0.0);
        self.rebuild();
        self.script();
    }
    fn script(&mut self) {
        let (Some(d), Some(s), Some(t)) = (&self.diffs, self.side(0), self.side(1)) else { return };
        let sql = compare::migration(&s, &t, d, &self.picked);
        self.preview.set(sql);
    }
    fn rebuild(&mut self) {
        let keep = self.rows.get(self.at).copied();
        self.rows.clear();
        let Some(diffs) = &self.diffs else { return };
        let shown = |s: State| self.everything || s != State::Same;
        for (i, t) in diffs.iter().enumerate().filter(|(_, t)| shown(t.state)) {
            self.rows.push(Row::Table(i));
            if !self.open.contains(&i) {
                continue;
            }
            for (g, _) in GROUPS {
                let items: Vec<Row> = t.items.iter().enumerate().filter(|(_, x)| x.group == g && shown(x.state)).map(|(k, _)| Row::Item(i, k)).collect();
                if !items.is_empty() {
                    self.rows.push(Row::Group(i, g));
                    self.rows.extend(items);
                }
            }
        }
        self.at = keep.and_then(|k| self.rows.iter().position(|r| *r == k).or_else(|| self.rows.iter().position(|r| *r == Row::Table(k.table())))).unwrap_or(0);
    }
    /// The picks a check box stands for; none: it goes with its table.
    fn picks(&self, r: Row) -> Vec<Pick> {
        let Some(t) = self.diffs.as_ref().and_then(|d| d.get(r.table())) else { return vec![] };
        let n = r.table();
        if t.state != State::Changed {
            return if matches!(r, Row::Table(_)) && t.state != State::Same { vec![(n, None)] } else { vec![] };
        }
        t.items
            .iter()
            .enumerate()
            .filter(|(k, x)| {
                x.state != State::Same
                    && match r {
                        Row::Table(_) => true,
                        Row::Group(_, g) => x.group == g,
                        Row::Item(_, i) => *k == i,
                    }
            })
            .map(|(k, _)| (n, Some(k)))
            .collect()
    }
    fn tick(&mut self, r: Row) {
        let all = self.picks(r);
        if all.is_empty() {
            return;
        }
        if all.iter().all(|p| self.picked.contains(p)) {
            all.iter().for_each(|p| {
                self.picked.remove(p);
            })
        } else {
            self.picked.extend(all)
        }
        self.script();
    }
    fn toggle(&mut self, t: usize, open: Option<bool>) {
        let now = self.open.contains(&t);
        if open.unwrap_or(!now) {
            self.open.insert(t);
        } else {
            self.open.remove(&t);
        }
        self.rebuild();
    }
    fn select(&mut self, i: usize) {
        self.at = i.min(self.rows.len().saturating_sub(1));
        let y = self.at as f32 * H;
        self.scroll = self.scroll.min(y).max(y + H - self.list.h);
        self.ddl_scroll = 0.0;
    }
    fn count(&self) -> String {
        let Some(d) = &self.diffs else { return String::new() };
        format!("{} of {} tables differ", d.iter().filter(|t| t.state != State::Same).count(), d.len())
    }
    fn align(&mut self, a: &App, width: f32) {
        let Some(t) = self.rows.get(self.at).map(|r| r.table()) else {
            self.sides = None;
            return;
        };
        if self.sides.as_ref().is_some_and(|s| s.0 == t && s.1 == width) {
            return;
        }
        let Some(d) = self.diffs.as_ref().and_then(|d| d.get(t)) else { return };
        let text = |i: usize, table: Option<usize>| table.and_then(|n| Some(compare::ddl(&self.side(i)?, n))).unwrap_or_default();
        let (x, y) = (text(0, d.source), text(1, d.target));
        let mut out = Vec::new();
        for (l, r, differs) in compare::aligned(&x, &y) {
            let wrap = |s: &Option<String>| -> Vec<String> {
                let s = s.as_deref().unwrap_or_default();
                wrap_rows(s, width, &|s| a.gfx.measure(s, Font::Code12)).into_iter().map(|(f, t)| s[f..t].to_owned()).collect()
            };
            let (l, r) = (wrap(&l), wrap(&r));
            for k in 0..l.len().max(r.len()).max(1) {
                out.push((l.get(k).cloned().unwrap_or_default(), r.get(k).cloned().unwrap_or_default(), differs))
            }
        }
        self.sides = Some((t, width, out));
    }

    fn paint_list(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        a.gfx.fill_round(r, 4.0, t.input_bg);
        a.gfx.stroke_round(r, 4.0, t.border_popup, 1.0);
        a.push_hit(r, Hit::Dialog(LIST));
        let inner = r.inset(4.0, 4.0);
        self.list = inner;
        let say = |a: &mut App, s: &str, c| {
            a.gfx.paragraph(s, R::new(r.x + 16.0, r.y + 16.0, r.w - 32.0, r.h - 32.0), Font::Ui13, c);
        };
        if self.read.loading() {
            let n = self.progress.load(Ordering::Relaxed);
            return say(a, &if n == 0 { "Reading the schemas…".to_owned() } else { format!("Reading the schemas… {n} tables") }, t.fg_muted);
        }
        if let Some(e) = self.read.error() {
            return say(a, &format!("Cannot compare\n{e}"), t.danger);
        }
        let Some(diffs) = &self.diffs else {
            return say(a, "Pick a source and a target schema, then Compare", t.fg_muted);
        };
        if self.rows.is_empty() {
            return say(a, "The schemas have the same structure", t.fg_muted);
        }
        let total = self.rows.len() as f32 * H;
        self.scroll = self.scroll.clamp(0.0, (total - inner.h).max(0.0));
        a.gfx.clip(inner);
        let first = (self.scroll / H) as usize;
        for (i, &row) in self.rows.iter().enumerate().skip(first).take((inner.h / H) as usize + 2) {
            let y = inner.y + i as f32 * H - self.scroll;
            // Hits must stay inside of the list.
            let top = y.max(inner.y);
            let rr = R::new(inner.x, top, inner.w - 6.0, (y + H).min(inner.b()) - top);
            if rr.h <= 0.0 {
                continue;
            }
            a.ui_row_bg(rr, i == self.at, true, Hit::Dialog(ROW + i as u32));
            let d = &diffs[row.table()];
            let (depth, icon, name, state, detail) = match row {
                Row::Table(_) => (0.0, Some(ic::TABLE), d.name.as_str(), Some(d.state), String::new()),
                Row::Group(_, g) => (1.0, None, GROUPS.iter().find(|x| x.0 == g).map_or("", |x| x.1), None, String::new()),
                Row::Item(_, k) => {
                    let x = &d.items[k];
                    let icon = match x.group {
                        Group::Columns => ic::COLUMN,
                        Group::Keys => ic::KEY,
                        Group::Indexes => ic::INDEX,
                        Group::Foreign => ic::FOREIGN_KEY,
                        Group::Checks => ic::CHECK,
                    };
                    (2.0, Some(icon), x.name.as_str(), Some(x.state), x.detail.clone())
                }
            };
            let mut x = inner.x + 4.0 + depth * 18.0;
            if matches!(row, Row::Table(_)) {
                a.gfx.icon(if self.open.contains(&row.table()) { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, x, y + 4.0, 16.0);
            }
            x += 18.0;
            let picks = self.picks(row);
            if !picks.is_empty() {
                let on = picks.iter().filter(|p| self.picked.contains(p)).count();
                let b = R::new(x, y + 4.0, 16.0, 16.0);
                if on > 0 {
                    a.gfx.fill_round(b, 3.0, t.accent);
                    if on == picks.len() {
                        a.gfx.polyline(&[(b.x + 4.0, b.y + 8.0), (b.x + 7.0, b.y + 11.0), (b.x + 12.0, b.y + 5.0)], 0xffffffff, 1.6, false);
                    } else {
                        a.gfx.fill(R::new(b.x + 4.0, b.y + 7.0, 8.0, 2.0), 0xffffffff);
                    }
                } else {
                    a.gfx.stroke_round(b, 3.0, t.fg_faint, 1.0);
                }
                if y >= inner.y - 8.0 && y + H <= inner.b() + 8.0 {
                    a.push_hit(R::new(x - 2.0, top, 20.0, rr.h), Hit::Dialog(TICK + i as u32));
                }
            }
            x += 22.0;
            if let Some(s) = state {
                let c = match s {
                    State::Added => t.success,
                    State::Removed => t.danger,
                    State::Changed => t.accent,
                    State::Same => t.fg_faint,
                };
                a.gfx.text(mark(s).0, R::new(x, y, 14.0, H), Font::Ui13, c, Align::Center);
                x += 18.0;
            }
            if let Some(ic) = icon {
                a.gfx.icon(ic, t.dark, x, y + 4.0, 16.0);
                x += 20.0;
            }
            a.gfx.text(name, R::new(x, y, rr.r() - x, H), Font::Ui13, if icon.is_none() { t.fg_muted } else { t.fg_strong }, Align::Left);
            x += a.gfx.measure(name, Font::Ui13) + 8.0;
            if !detail.is_empty() && x < rr.r() - 12.0 {
                a.gfx.text(&detail, R::new(x, y, rr.r() - x, H), Font::Ui12, t.fg_muted, Align::Left);
            }
        }
        a.gfx.unclip();
        a.ui_vscroll(R::new(r.x, inner.y, r.w, inner.h), total, self.scroll, None);
    }

    fn paint_ddl(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        self.split = r;
        let w = (r.w - 8.0) / 2.0;
        let boxes = [R::new(r.x, r.y + 24.0, w, r.h - 24.0), R::new(r.x + w + 8.0, r.y + 24.0, w, r.h - 24.0)];
        self.align(a, w - 22.0);
        for (i, b) in boxes.iter().enumerate() {
            a.gfx.text(&self.ends[i].label(), R::new(b.x + 2.0, r.y, w - 4.0, 22.0), Font::Ui12, t.fg_muted, Align::Left);
            a.gfx.fill_round(*b, 4.0, t.input_bg);
            a.gfx.stroke_round(*b, 4.0, t.border_popup, 1.0);
            a.push_hit(*b, Hit::Dialog(PREVIEW));
        }
        let Some((_, _, lines)) = &self.sides else { return };
        let inner = R::new(r.x, r.y + 30.0, r.w, r.h - 36.0);
        let total = lines.len() as f32 * LINE;
        self.ddl_scroll = self.ddl_scroll.clamp(0.0, (total - inner.h).max(0.0));
        a.gfx.clip(inner);
        for (i, (l, rt, differs)) in lines.iter().enumerate().skip((self.ddl_scroll / LINE) as usize).take((inner.h / LINE) as usize + 2) {
            let y = inner.y + i as f32 * LINE - self.ddl_scroll;
            for (b, text, c) in [(boxes[0], l, t.success), (boxes[1], rt, t.danger)] {
                if *differs {
                    // An empty place next to a line of the other side.
                    a.gfx.fill(R::new(b.x + 1.0, y, b.w - 2.0, LINE), if text.is_empty() { (t.fg_faint & 0xffffff00) | 0x14 } else { (c & 0xffffff00) | 0x2c });
                }
                a.gfx.text(text, R::new(b.x + 8.0, y, b.w - 14.0, LINE), Font::Code12, t.fg_editor, Align::Left);
            }
        }
        a.gfx.unclip();
        a.ui_vscroll(R::new(r.x, inner.y, r.w, inner.h), total, self.ddl_scroll, None);
    }

    #[cfg(test)]
    pub fn sql(&self) -> &str {
        self.preview.sql()
    }
    #[cfg(test)]
    pub fn state(&self) -> (bool, String, String) {
        (self.diffs.is_some(), self.count(), self.read.error().unwrap_or_default().to_owned())
    }
    #[cfg(test)]
    pub fn schemas(&self, i: usize) -> Vec<String> {
        self.ends[i].schemas.ok().cloned().unwrap_or_default()
    }
    /// The hit of a row or of its check box.
    #[cfg(test)]
    pub fn hit_of(&self, name: &str, tick: bool) -> Hit {
        let d = self.diffs.as_ref().unwrap();
        let i = self
            .rows
            .iter()
            .position(|r| match r {
                Row::Table(t) => d[*t].name == name,
                Row::Group(..) => false,
                Row::Item(t, k) => d[*t].items[*k].name == name,
            })
            .unwrap_or_else(|| panic!("no row {name}"));
        Hit::Dialog(if tick { TICK } else { ROW } + i as u32)
    }
}

impl Dialog for Compare {
    fn title(&self) -> String {
        "Compare Structure".into()
    }
    fn size(&self) -> (f32, f32) {
        (1160.0, 740.0)
    }
    fn min_size(&self) -> (f32, f32) {
        (760.0, 420.0)
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn poll(&mut self, _: &mut App) {
        for e in &mut self.ends {
            if e.schemas.poll()
                && let Some(v) = e.schemas.ok()
                && !v.contains(&e.schema)
            {
                // The usual schema when there is one.
                e.schema = ["public", "dbo", "main"].iter().find(|n| v.iter().any(|s| s == *n)).map(|s| s.to_string()).or_else(|| (v.len() == 1).then(|| v[0].clone())).unwrap_or_default();
            }
        }
        if self.read.poll() {
            self.differ()
        }
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let (x, w) = (b.x + 16.0, b.w - 32.0);
        let half = (w - 44.0) / 2.0;
        let y = b.y + 12.0;
        let mut trouble = String::new();
        for (i, e) in self.ends.iter().enumerate() {
            let x = x + i as f32 * (half + 44.0);
            a.ui_label(R::new(x, y, 54.0, 28.0), ["Source:", "Target:"][i]);
            let c = (half - 62.0) / 2.0;
            let id = COMBO + i as u32 * 2;
            a.ui_combo(R::new(x + 56.0, y, c, 28.0), e.source.as_ref().map_or("Data source", |s| &s.name), Hit::Dialog(id));
            let schema = if e.schemas.loading() && e.schema.is_empty() {
                "Loading…"
            } else if e.schema.is_empty() {
                "Schema"
            } else {
                &e.schema
            };
            a.ui_combo(R::new(x + 62.0 + c, y, c, 28.0), schema, Hit::Dialog(id + 1));
            if let Some(m) = e.schemas.error() {
                trouble = m.to_owned();
            }
        }
        a.ui_icon_button(x + half + 10.0, y + 2.0, ic::SWAP, Hit::Dialog(SWAP), true);
        let y = y + 38.0;
        let can = self.ends.iter().all(End::ready) && !self.read.loading();
        let bw = a.button_w("Compare");
        a.ui_button(R::new(x, y, bw, 28.0), "Compare", self.diffs.is_none(), can, Hit::Dialog(COMPARE));
        let used = a.ui_checkbox(x + bw + 16.0, y + 2.0, "Show only differences", !self.everything, Hit::Dialog(ONLY));
        let cx = x + bw + 16.0 + used + 16.0;
        let (note, c) = if trouble.is_empty() { (self.count(), t.fg_muted) } else { (trouble, t.danger) };
        a.gfx.text(&note, R::new(cx, y, b.r() - 16.0 - cx, 28.0), Font::Ui13, c, Align::Left);

        let top = y + 38.0;
        let foot = b.b() - 52.0;
        let lw = (w * 0.44).round();
        self.paint_list(a, R::new(x, top, lw, foot - top));
        let (rx, rw) = (x + lw + 12.0, w - lw - 12.0);
        a.ui_tabs(rx, top, &["Migration Script".into(), "Definitions".into()], usize::from(self.ddl_tab), |i| Hit::Dialog(SCRIPT_TAB + i as u32));
        let r = R::new(rx, top + 32.0, rw, foot - top - 32.0);
        if self.ddl_tab { self.paint_ddl(a, r) } else { self.preview.paint(a, r, Hit::Dialog(PREVIEW)) }

        let sql = !self.preview.sql().trim().is_empty();
        let y = b.b() - 40.0;
        let mut right = b.r() - 16.0;
        for (label, id, primary, on) in [("Open in Console", CONSOLE, sql, sql), ("Copy", COPY, false, sql), ("Close", CLOSE, false, true)] {
            let w = a.button_w(label);
            a.ui_button(R::new(right - w, y, w, 28.0), label, primary, on, Hit::Dialog(id));
            right -= w + 12.0;
        }
        if self.diffs.is_some() {
            a.gfx.text(&format!("Migrates {} to match {}", self.ends[1].label(), self.ends[0].label()), R::new(x, y, right - x, 28.0), Font::Ui12, t.fg_muted, Align::Left);
        }
    }
    fn click(&mut self, a: &mut App, id: u32, _: f32, _: f32, clicks: u32) {
        match id {
            COMPARE => self.start(a),
            CLOSE => self.done = true,
            COPY => {
                crate::win::sys::clipboard_set(a.hwnd, self.preview.sql());
                a.flash("Migration script copied");
            }
            CONSOLE => {
                if let Some(s) = self.ends[1].source.clone() {
                    self.done = true;
                    console::open(a, &s);
                    sqlbar::append(a, self.preview.sql());
                }
            }
            SWAP => {
                self.ends.swap(0, 1);
                if let Some(Ok(v)) = &mut self.read.value {
                    v.swap(0, 1);
                    self.sides = None;
                    self.differ();
                } else if self.read.loading() {
                    self.start(a)
                }
            }
            ONLY => {
                self.everything = !self.everything;
                self.rebuild();
            }
            SCRIPT_TAB | DDL_TAB => self.ddl_tab = id == DDL_TAB,
            COMBO..=23 => {
                let k = id - COMBO;
                let e = &self.ends[(k / 2) as usize];
                let option = |i: usize| Action::Dialog(OPTION + k * 10_000 + i as u32);
                let items: Vec<MenuItem> = if k.is_multiple_of(2) {
                    let now = e.source.as_ref().map(|s| s.id.as_str());
                    sqlbar::targets(a).into_iter().enumerate().filter(|(_, s)| s.driver != D::Jdbc).map(|(i, s)| MenuItem::new(&s.name, option(i)).icon(ic::vendor(s.driver, &s.vendor)).checked(now == Some(&s.id))).collect()
                } else {
                    e.schemas.ok().into_iter().flatten().take(9_999).enumerate().map(|(i, n)| MenuItem::new(n.clone(), option(i)).checked(*n == e.schema)).collect()
                };
                if !items.is_empty() {
                    a.open_menu_below(items, a.hit_rect(Hit::Dialog(id)))
                }
            }
            TICK..ROW => {
                if let Some(&r) = self.rows.get((id - TICK) as usize) {
                    self.at = (id - TICK) as usize;
                    self.tick(r)
                }
            }
            ROW.. => {
                let i = (id - ROW) as usize;
                let Some(&r) = self.rows.get(i) else { return };
                self.select(i);
                let chevron = matches!(r, Row::Table(_)) && a.mouse.0 < self.list.x + 22.0;
                if chevron || clicks == 2 && matches!(r, Row::Table(_)) {
                    self.toggle(r.table(), None)
                }
            }
            _ => {}
        }
    }
    fn action(&mut self, a: &mut App, id: u32) {
        let Some(n) = id.checked_sub(OPTION) else { return };
        let (k, i) = (n / 10_000, (n % 10_000) as usize);
        let Some(e) = self.ends.get_mut((k / 2) as usize) else { return };
        if k.is_multiple_of(2) {
            let Some(s) = sqlbar::targets(a).into_iter().nth(i) else { return };
            e.pick(a, s, String::new());
        } else {
            let Some(s) = e.schemas.ok().and_then(|v| v.get(i)).cloned() else { return };
            e.schema = s;
        }
        self.forget();
    }
    fn key(&mut self, _: &mut App, vk: u16, m: &Mods) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        if m.ctrl || m.alt || self.rows.is_empty() {
            return false;
        }
        let page = (self.list.h / H) as usize;
        let row = self.rows[self.at.min(self.rows.len() - 1)];
        match VIRTUAL_KEY(vk) {
            VK_DOWN => self.select(self.at + 1),
            VK_UP => self.select(self.at.saturating_sub(1)),
            VK_NEXT => self.select(self.at + page),
            VK_PRIOR => self.select(self.at.saturating_sub(page)),
            VK_HOME => self.select(0),
            VK_END => self.select(usize::MAX),
            VK_RIGHT => self.toggle(row.table(), Some(true)),
            VK_LEFT => self.toggle(row.table(), Some(false)),
            _ => return false,
        }
        true
    }
    fn char(&mut self, _: &mut App, ch: char) -> bool {
        if ch != ' ' || self.rows.is_empty() {
            return false;
        }
        self.tick(self.rows[self.at]);
        true
    }
    fn wheel(&mut self, a: &mut App, x: f32, _: f32, lines: f32) {
        let _ = &a;
        if x < self.list.r() {
            self.scroll += lines * H
        } else if self.ddl_tab {
            self.ddl_scroll += lines * LINE
        } else {
            self.preview.wheel(lines)
        }
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        if id == SWAP {
            return Some(("Swap source and target".into(), ""));
        }
        let r = *self.rows.get(id.checked_sub(ROW)? as usize)?;
        let d = &self.diffs.as_ref()?[r.table()];
        let text = match r {
            Row::Table(_) => Some(format!("{}: {}", d.name, mark(d.state).1)),
            Row::Group(..) => None,
            Row::Item(_, k) => {
                let x = &d.items[k];
                Some(format!("{}: {}{}{}", x.name, mark(x.state).1, if x.detail.is_empty() { "" } else { "\n" }, x.detail))
            }
        };
        text.map(|t| (t, ""))
    }
}
