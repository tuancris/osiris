//! `.csv` / `.tsv` files with Text and Data tabs under the editor. Data shows the text as a table;
//! editing a cell, adding or deleting rows and columns rewrites the text, one undo step each.

use super::BODY;
use crate::icons;
use crate::model::editor::Document;
use crate::win::app::{App, Focus, Hit};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::menu::{Action, MenuItem};
use crate::win::panels::database::grid::{Ev, Grid, Head, Rows, Step};
use crate::win::search::search_field;
use crate::win::ui::TextField;
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::Receiver;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{IDC_ARROW, IDC_IBEAM, IDC_SIZEWE};
use windows::core::PCWSTR;

const TABS_H: f32 = 29.0;
const BAR_H: f32 = 36.0;

// Ids of `Hit::View`.
const TEXT: u32 = 200;
const DATA: u32 = 201;
const ADD: u32 = 202;
const HEADER: u32 = 203;
const FIND: u32 = 210;
const FIND_CLEAR: u32 = 214;
const FIND_UP: u32 = 215;
const FIND_DOWN: u32 = 216;
const FIND_CLOSE: u32 = 217;

const NONE: (u32, u32) = (u32::MAX, 0);

/// The records of a text: byte ranges of the fields, quotes included; blank lines are skipped.
#[derive(Default)]
struct Table {
    text: String,
    delimiter: char,
    header: bool,
    heads: Vec<Head>,
    /// `cols` fields a record; `NONE` where a short record has no more.
    fields: Vec<(u32, u32)>,
    cols: usize,
    /// Where each record's line ends.
    ends: Vec<u32>,
    /// Values with doubled quotes, written out.
    escaped: HashMap<usize, String>,
    /// Records in the order shown; empty: as in the file.
    order: Vec<u32>,
}

fn numeric(s: &str) -> bool {
    let s = s.trim().trim_end_matches('%');
    s.contains(|c: char| c.is_ascii_digit()) && !s.contains(|c: char| c.is_ascii_alphabetic() && !matches!(c, 'e' | 'E')) && s.parse::<f64>().is_ok()
}

/// Calls `f` with each record's fields and the end of its line.
fn records(text: &str, delimiter: char, mut f: impl FnMut(&[(u32, u32)], u32) -> bool) {
    let (b, d) = (text.as_bytes(), delimiter as u8);
    let mut fields = Vec::new();
    let (mut start, mut quoted, mut i) = (0, false, 0);
    while i <= b.len() {
        let c = b.get(i).copied();
        if quoted && c.is_some() {
            if c == Some(b'"') {
                if b.get(i + 1) == Some(&b'"') { i += 1 } else { quoted = false }
            }
            i += 1;
            continue;
        }
        if c == Some(b'"') && i == start {
            quoted = true;
            i += 1;
            continue;
        }
        let end = matches!(c, None | Some(b'\n' | b'\r'));
        if c != Some(d) && !end {
            i += 1;
            continue;
        }
        fields.push((start as u32, (i - start) as u32));
        if end {
            if !(fields.len() == 1 && fields[0].1 == 0) && !f(&fields, i as u32) {
                return;
            }
            fields.clear();
        }
        i += 1;
        start = i;
    }
}

/// The candidate that splits the first lines into the most equal, widest rows.
fn detect(text: &str, tsv: bool) -> char {
    if tsv {
        return '\t';
    }
    let mut cut = text.len().min(64 * 1024);
    if cut < text.len() {
        cut = text.as_bytes()[..cut].iter().rposition(|b| *b == b'\n').map_or(cut, |i| i + 1);
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
    }
    let mut best = (',', 0.0);
    for d in [',', ';', '\t', '|'] {
        let mut counts: HashMap<usize, usize> = HashMap::new();
        records(&text[..cut], d, |f, _| {
            *counts.entry(f.len()).or_default() += 1;
            true
        });
        let all: usize = counts.values().sum();
        let Some((width, same)) = counts.into_iter().max_by_key(|(w, n)| (*n, *w)).filter(|(w, _)| *w > 1) else { continue };
        let score = same as f64 / all as f64 * 1000.0 + width as f64;
        if score > best.1 {
            best = (d, score);
        }
    }
    best.0
}

impl Table {
    fn parse(text: String, tsv: bool, header: Option<bool>) -> Self {
        let delimiter = detect(&text, tsv);
        let mut t = Self { delimiter, ..Default::default() };
        records(&text, delimiter, |f, _| {
            t.cols = t.cols.max(f.len());
            true
        });
        records(&text, delimiter, |f, end| {
            for (c, r) in f.iter().enumerate() {
                let s = &text[r.0 as usize..(r.0 + r.1) as usize];
                if s.starts_with('"') && s.len() > 2 && s[1..].trim_end_matches('"').contains("\"\"") | s.ends_with("\"\"\"") {
                    t.escaped.insert(t.ends.len() * t.cols + c, s.strip_prefix('"').unwrap_or(s).strip_suffix('"').unwrap_or(s).replace("\"\"", "\""));
                }
            }
            t.fields.extend_from_slice(f);
            t.ends.push(end);
            t.fields.resize(t.ends.len() * t.cols, NONE);
            true
        });
        t.text = text;
        // The first row names the columns when none of its cells is empty or a number.
        t.header = header.unwrap_or_else(|| t.ends.len() > 1 && (0..t.cols).all(|c| t.at(0, c).is_some_and(|v| !v.trim().is_empty() && !numeric(v)))) && !t.ends.is_empty();
        let first = usize::from(t.header);
        let mut seen = std::collections::HashSet::new();
        t.heads = (0..t.cols)
            .map(|c| {
                let base = t.at(0, c).filter(|_| t.header).map(|s| s.trim().replace('\n', " ")).filter(|s| !s.is_empty()).unwrap_or_else(|| format!("C{}", c + 1));
                let mut name = base.clone();
                let mut n = 2;
                while !seen.insert(name.clone()) {
                    name = format!("{base}_{n}");
                    n += 1;
                }
                let mut values = (first..t.ends.len().min(first + 100)).filter_map(|r| t.at(r, c)).filter(|v| !v.is_empty()).peekable();
                Head { name, numeric: values.peek().is_some() && values.all(numeric), ..Default::default() }
            })
            .collect();
        t
    }

    /// The value in the file's record `r`.
    fn at(&self, r: usize, c: usize) -> Option<&str> {
        let i = r * self.cols + c;
        let &(a, n) = self.fields.get(i).filter(|f| **f != NONE)?;
        if let Some(s) = self.escaped.get(&i) {
            return Some(s);
        }
        let s = &self.text[a as usize..(a + n) as usize];
        Some(match s.strip_prefix('"') {
            Some(q) => q.strip_suffix('"').unwrap_or(q),
            None => s,
        })
    }

    /// The record shown in row `r`.
    fn record(&self, r: usize) -> usize {
        self.order.get(r).map_or(r + usize::from(self.header), |r| *r as usize)
    }

    fn sort(&mut self, keys: &[(usize, bool)]) {
        self.order.clear();
        if keys.is_empty() {
            return;
        }
        let mut order: Vec<u32> = (usize::from(self.header) as u32..self.ends.len() as u32).collect();
        for &(c, down) in keys.iter().rev() {
            let number = self.heads.get(c).is_some_and(|h| h.numeric);
            let mut k: Vec<(u32, f64, String)> = order
                .iter()
                .map(|&r| {
                    let v = self.at(r as usize, c).unwrap_or("");
                    if number { (r, v.trim().trim_end_matches('%').parse().unwrap_or(f64::NEG_INFINITY), String::new()) } else { (r, 0.0, v.to_lowercase()) }
                })
                .collect();
            k.sort_by(|a, b| {
                let o = a.1.total_cmp(&b.1).then_with(|| a.2.cmp(&b.2));
                if down { o.reverse() } else { o }
            });
            order = k.into_iter().map(|k| k.0).collect();
        }
        self.order = order;
    }
}

impl Rows for Table {
    fn heads(&self) -> &[Head] {
        &self.heads
    }
    fn len(&self) -> usize {
        self.ends.len() - usize::from(self.header)
    }
    fn cell(&self, row: usize, col: usize) -> Option<&str> {
        Some(self.at(self.record(row), col).unwrap_or(""))
    }
    fn label(&self, row: usize) -> String {
        (self.record(row) + 1 - usize::from(self.header)).to_string()
    }
}

/// A value as a field: quoted when it has to be.
fn field(v: &str, d: char, only: bool) -> String {
    if (only && v.is_empty()) || v.contains([d, '"', '\n', '\r']) { format!("\"{}\"", v.replace('"', "\"\"")) } else { v.to_string() }
}

pub struct Csv {
    pub data: bool,
    grid: Grid,
    table: Table,
    header: Option<bool>,
    /// The text version of `table`, and one being read.
    version: Option<u64>,
    rx: Option<(u64, Receiver<Table>)>,
    find: Option<(TextField, R, bool)>,
    body: R,
    /// Shown next, once the table is read again.
    then: Option<(usize, usize)>,
}

impl Csv {
    pub fn new() -> Self {
        let data = crate::state::get("viewers.csv.mode").as_deref() == Some("data");
        Self { data, grid: Grid::default(), table: Table::default(), header: None, version: None, rx: None, find: None, body: R::default(), then: None }
    }

    #[cfg(test)]
    pub fn ready(&self, version: u64) -> bool {
        self.version == Some(version)
    }

    fn sync(&mut self, app: &App) {
        if let Some((v, rx)) = &self.rx {
            match rx.try_recv() {
                Ok(t) => {
                    let v = *v;
                    self.rx = None;
                    self.take(t, v);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.rx = None,
                Err(_) => {}
            }
        }
        let Some(d) = app.doc().map(|d| &d.doc) else { return };
        if self.rx.is_some() || self.version == Some(d.version) {
            return;
        }
        let (rope, version, notify, header) = (d.rope.clone(), d.version, app.notify(), self.header);
        let tsv = d.path.as_deref().is_some_and(|p| super::ext(p) == "tsv");
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            if tx.send(Table::parse(rope.to_string(), tsv, header)).is_ok() {
                notify();
            }
        });
        match rx.recv_timeout(std::time::Duration::from_millis(4)) {
            Ok(t) => self.take(t, version),
            Err(_) => self.rx = Some((version, rx)),
        }
    }

    fn take(&mut self, mut t: Table, version: u64) {
        if t.cols != self.table.cols {
            let find = std::mem::take(&mut self.grid.find);
            self.grid.reset();
            self.grid.find = find;
        }
        t.sort(&self.grid.sort);
        self.grid.clamp(t.len(), t.cols);
        self.table = t;
        self.version = Some(version);
        if let Some((r, c)) = self.then.take()
            && self.table.len() > 0
        {
            self.grid.select(r.min(self.table.len() - 1), c.min(self.table.cols.saturating_sub(1)));
        }
    }

    pub fn paint(&mut self, app: &mut App, body: R) -> Option<R> {
        let t = app.theme;
        let bar = R::new(body.x, body.b() - TABS_H, body.w, TABS_H);
        app.gfx.fill(R::new(bar.x, bar.y, bar.w, 1.0), t.border);
        let mut x = bar.x + 8.0;
        for (id, label, on) in [(TEXT, "Text", !self.data), (DATA, "Data", self.data)] {
            let w = app.gfx.measure(label, Font::Ui13) + 20.0;
            let r = R::new(x, bar.y + 1.0, w, TABS_H - 1.0);
            app.button_bg(R::new(r.x, r.y + 2.0, r.w, r.h - 4.0), Hit::View(id), 4.0);
            app.gfx.text(label, r, Font::Ui13, if on { t.fg_strong } else { t.fg_secondary }, Align::Center);
            if on {
                app.gfx.fill_round(R::new(r.x + 6.0, r.b() - 3.0, r.w - 12.0, 3.0), 1.5, t.accent);
            }
            app.hit(r, Hit::View(id));
            x += w + 2.0;
        }
        let rest = R::new(body.x, body.y, body.w, (body.h - TABS_H).max(0.0));
        if !self.data {
            return Some(rest);
        }
        self.sync(app);
        self.body = rest;
        app.hit(rest, Hit::View(BODY + 300));
        if self.version.is_none() {
            return None;
        }
        // Toolbar.
        app.gfx.fill(R::new(rest.x, rest.y + BAR_H - 1.0, rest.w, 1.0), t.border);
        app.ui_icon_button(rest.x + 8.0, rest.y + 6.0, icons::ADD, Hit::View(ADD), true);
        app.ui_checkbox(rest.x + 44.0, rest.y + 9.0, "First row is header", self.table.header, Hit::View(HEADER));
        let name = match self.table.delimiter { ';' => "Semicolon", '\t' => "Tab", '|' => "Pipe", _ => "Comma" };
        let info = format!("Delimiter: {name} · {} rows", self.table.len());
        let w = app.gfx.measure(&info, Font::Ui12) + 2.0;
        if rest.w > w + 230.0 {
            app.gfx.text(&info, R::new(rest.r() - w - 12.0, rest.y, w, BAR_H), Font::Ui12, t.fg_muted, Align::Left);
        }
        let mut top = rest.y + BAR_H;
        let on = app.focus == Focus::Editor;
        if let Some((f, rect, focus)) = &mut self.find {
            app.gfx.fill(R::new(rest.x, top, rest.w, BAR_H), t.elev);
            app.gfx.fill(R::new(rest.x, top + BAR_H - 1.0, rest.w, 1.0), t.border);
            let r = R::new(rest.x + 8.0, top + 4.0, (rest.w - 110.0).clamp(120.0, 362.0), 28.0);
            *rect = search_field(app, f, r, on && *focus, &|id| Hit::View(FIND + id), 0, None, Some(4), &[]);
            app.ui_icon_button(r.r() + 6.0, top + 6.0, icons::ARROW_UP, Hit::View(FIND_UP), true);
            app.ui_icon_button(r.r() + 32.0, top + 6.0, icons::ARROW_DOWN, Hit::View(FIND_DOWN), true);
            app.ui_icon_button(rest.r() - 30.0, top + 6.0, icons::CLOSE, Hit::View(FIND_CLOSE), true);
            top += BAR_H;
        }
        let area = R::new(rest.x, top, rest.w, (rest.b() - top).max(0.0));
        if self.table.cols == 0 {
            app.ui_empty(area, "The file is empty", &[]);
        } else {
            let focus = on && self.find.as_ref().is_none_or(|f| !f.2);
            self.grid.paint(app, area, &self.table, focus, Hit::View(BODY));
        }
        None
    }

    fn select(&mut self, data: bool) {
        self.data = data;
        crate::state::set("viewers.csv.mode", if data { "data" } else { "text" });
        if !data {
            // The text is what is kept; the table goes.
            *self = Self { data, header: self.header, ..Self::new() };
        }
    }

    /// The document at the version the table was read from.
    fn doc<'a>(&self, app: &'a mut App) -> Option<&'a mut Document> {
        let v = self.version;
        app.doc_mut().map(|d| &mut d.doc).filter(|d| Some(d.version) == v && !d.locked)
    }

    /// Replaces byte ranges of the text in one step.
    fn change(&mut self, app: &mut App, mut edits: Vec<(usize, usize, String)>) {
        let Some(d) = self.doc(app) else { return };
        edits.sort_by_key(|e| e.0);
        let edits: Vec<_> = edits.into_iter().map(|(a, b, s)| (d.rope.byte_to_char(a), d.rope.byte_to_char(b), s)).collect();
        d.replace_ranges(&edits);
        app.mark_edit();
        app.rehighlight();
        app.after_edit();
    }

    fn event(&mut self, app: &mut App, e: Ev) -> bool {
        match e {
            Ev::Ignored => return false,
            Ev::Used => {}
            Ev::Edit(r, c) => {
                let v = self.table.cell(r, c).unwrap_or("").to_string();
                self.grid.begin_edit(r, c, Some(&v));
            }
            Ev::Type(r, c, ch) => self.grid.begin_typing(r, c, ch),
            Ev::Commit(r, c, value, step) => {
                self.set(app, r, c, &value);
                if step != Step::Stay {
                    self.grid.tab(step == Step::Previous);
                }
                self.then = self.grid.lead();
            }
            Ev::Sort(c, add) => {
                let s = &mut self.grid.sort;
                let old = s.iter().position(|k| k.0 == c);
                let next = match old.map(|i| s[i].1) { None => Some(false), Some(false) => Some(true), Some(true) => None };
                if !add {
                    s.clear();
                } else if let Some(i) = old {
                    s.remove(i);
                }
                s.extend(next.map(|d| (c, d)));
                let keys = s.clone();
                self.table.sort(&keys);
            }
            Ev::Copy => self.copy(app),
        }
        true
    }

    fn copy(&self, app: &App) {
        let Some(s) = self.grid.sel else { return };
        let one = s.single();
        let out = s.rows().map(|r| s.cols().map(|c| self.table.cell(r, c).unwrap_or("")).map(|v| if one { v.to_string() } else { field(v, '\t', false) }).collect::<Vec<_>>().join("\t")).collect::<Vec<_>>().join("\n");
        crate::win::sys::clipboard_set(app.hwnd, &out);
    }

    fn set(&mut self, app: &mut App, row: usize, col: usize, value: &str) {
        let t = &self.table;
        let rec = t.record(row);
        let cells = &t.fields[rec * t.cols..(rec + 1) * t.cols];
        let have = cells.iter().filter(|f| **f != NONE).count();
        let text = field(value, t.delimiter, have == 1 && col == 0);
        let edit = match cells[col] {
            NONE => {
                let end = t.ends[rec] as usize;
                (end, end, t.delimiter.to_string().repeat(col + 1 - have) + &text)
            }
            (a, n) => (a as usize, (a + n) as usize, text),
        };
        self.change(app, vec![edit]);
    }

    /// An empty record after row `after`, or at the end.
    fn add_row(&mut self, app: &mut App, after: Option<usize>) {
        let t = &self.table;
        let row = if t.cols > 1 { t.delimiter.to_string().repeat(t.cols - 1) } else { "\"\"".into() };
        let rec = after.map(|r| t.record(r)).filter(|r| r + 1 < t.ends.len());
        let edit = match rec {
            Some(r) => {
                let at = t.ends[r] as usize;
                (at, at, format!("\n{row}"))
            }
            None => {
                let n = t.text.len();
                (n, n, format!("{}{row}\n", if n > 0 && !t.text.ends_with('\n') { "\n" } else { "" }))
            }
        };
        let shown = match (rec, after) { (Some(_), Some(a)) if t.order.is_empty() => a + 1, _ => t.len() };
        self.change(app, vec![edit]);
        self.then = Some((shown, 0));
    }

    pub fn command(&mut self, app: &mut App, c: &str) {
        let Some(s) = self.grid.sel else { return };
        let t = &self.table;
        match c {
            "csv.copy" => self.copy(app),
            "csv.addRow" => self.add_row(app, Some(*s.rows().end())),
            "csv.deleteRows" => {
                let edits = s
                    .rows()
                    .filter(|r| *r < t.len())
                    .map(|r| {
                        let rec = t.record(r);
                        let a = t.fields[rec * t.cols].0 as usize;
                        let b = t.fields.get((rec + 1) * t.cols).map_or(t.text.len(), |f| f.0 as usize);
                        (a, b, String::new())
                    })
                    .collect();
                self.then = Some((*s.rows().start(), s.c1));
                self.change(app, edits);
            }
            "csv.addColumn" => {
                let after = *s.cols().end();
                let mut n = t.cols + 1;
                while t.heads.iter().any(|h| h.name == format!("C{n}")) {
                    n += 1;
                }
                let edits = (0..t.ends.len())
                    .filter_map(|r| Some((r, *t.fields.get(r * t.cols + after).filter(|f| **f != NONE)?)))
                    .map(|(r, (a, l))| { let at = (a + l) as usize; (at, at, if r == 0 && t.header { format!("{}C{n}", t.delimiter) } else { t.delimiter.to_string() }) })
                    .collect();
                self.grid.sort.clear();
                self.change(app, edits);
            }
            "csv.deleteColumns" => {
                let cols = s.cols();
                if cols.clone().count() >= t.cols {
                    return;
                }
                let mut edits = Vec::new();
                for r in 0..t.ends.len() {
                    let f = &t.fields[r * t.cols..(r + 1) * t.cols];
                    let have = f.iter().filter(|f| **f != NONE).count();
                    let (a, b) = (*cols.start(), (*cols.end() + 1).min(have));
                    if a >= b {
                        continue;
                    }
                    let end = |c: usize| (f[c].0 + f[c].1) as usize;
                    edits.push(match (a, b == have) {
                        (0, true) => (f[0].0 as usize, end(b - 1), "\"\"".to_string()),
                        (0, false) => (f[0].0 as usize, f[b].0 as usize, String::new()),
                        _ => (end(a - 1), end(b - 1), String::new()),
                    });
                }
                self.grid.sort.clear();
                self.change(app, edits);
            }
            _ => {}
        }
    }

    pub fn press(&mut self, app: &mut App, id: u32, x: f32, y: f32) -> bool {
        if let Some(f) = &mut self.find {
            f.2 = (FIND..=FIND_CLEAR).contains(&id);
            if id == FIND {
                let (rect, clicks) = (f.1, app.last_click.3);
                f.0.click(app, rect, x, y, crate::win::input::mods().shift, clicks);
                return false;
            }
        }
        if !self.grid.editing_at(x, y) && self.grid.edit.is_some() {
            let e = self.grid.commit(Step::Stay);
            self.event(app, e);
            return false;
        }
        if id != BODY {
            return false;
        }
        let e = self.grid.click(app, x, y, app.last_click.3);
        self.event(app, e);
        true
    }

    pub fn drag(&mut self, x: f32, y: f32) {
        self.grid.drag(x, y);
    }

    pub fn click(&mut self, app: &mut App, id: u32) {
        match id {
            TEXT | DATA => self.select(id == DATA),
            ADD => self.add_row(app, None),
            HEADER => {
                self.header = Some(!self.table.header);
                self.version = None;
                self.rx = None;
                self.grid.sort.clear();
            }
            FIND_UP | FIND_DOWN => {
                self.grid.find_step(&self.table, id == FIND_UP);
            }
            FIND_CLEAR => {
                if let Some(f) = &mut self.find {
                    f.0.set("");
                }
                self.grid.find.clear();
            }
            FIND_CLOSE => self.close_find(),
            _ => {}
        }
    }

    pub fn open_find(&mut self) {
        let f = self.find.get_or_insert_with(|| (TextField::new(""), R::default(), true));
        f.2 = true;
        f.0.anchor = 0;
        f.0.caret = f.0.text.len();
    }

    fn close_find(&mut self) {
        self.find = None;
        self.grid.find.clear();
    }

    fn typed(&mut self) {
        let Some(f) = &self.find else { return };
        self.grid.find = f.0.text.to_lowercase();
        let here = self.grid.lead().is_some_and(|(r, c)| self.table.cell(r, c).is_some_and(|v| v.to_lowercase().contains(&self.grid.find)));
        if !here {
            self.grid.find_step(&self.table, false);
        }
    }

    pub fn wheel(&mut self, x: f32, y: f32, lines: f32, sideways: bool) -> bool {
        let used = self.data && self.body.contains(x, y);
        if used {
            self.grid.wheel(lines, sideways);
        }
        used
    }

    pub fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        let key = VIRTUAL_KEY(vk);
        if m.ctrl && !m.alt && !m.shift && key == VK_F {
            self.open_find();
            return true;
        }
        if let Some(f) = &mut self.find {
            match key {
                VK_ESCAPE if self.grid.edit.is_none() => {
                    self.close_find();
                    return true;
                }
                VK_F3 => {
                    self.grid.find_step(&self.table, m.shift);
                    return true;
                }
                VK_RETURN if f.2 => {
                    self.grid.find_step(&self.table, m.shift);
                    return true;
                }
                _ if f.2 => {
                    let old = f.0.text.clone();
                    let used = f.0.key(vk, m, app.hwnd);
                    if old != f.0.text {
                        self.typed();
                    }
                    return used || !m.ctrl;
                }
                _ => {}
            }
        }
        let e = self.grid.key(app, vk, m);
        if e == Ev::Ignored && key == VK_DELETE && !m.ctrl && self.grid.edit.is_none() {
            // Delete empties the selected cell.
            if let Some((r, c)) = self.grid.lead() {
                self.set(app, r, c, "");
                self.then = Some((r, c));
            }
            return true;
        }
        self.event(app, e)
    }

    pub fn char(&mut self, app: &mut App, ch: char) {
        if let Some(f) = self.find.as_mut().filter(|f| f.2) {
            f.0.char(ch);
            return self.typed();
        }
        let e = self.grid.char(ch);
        self.event(app, e);
    }

    pub fn menu(&mut self, x: f32, y: f32) -> Vec<MenuItem> {
        if !self.data || !self.grid.context(x, y) {
            return Vec::new();
        }
        let all = self.grid.sel.is_some_and(|s| s.cols().count() >= self.table.cols);
        vec![
            MenuItem::new("Copy", Action::Cmd("csv.copy")).icon(icons::COPY).key("Ctrl+C"),
            MenuItem::sep(),
            MenuItem::new("Add Row", Action::Cmd("csv.addRow")).icon(icons::ADD),
            MenuItem::new("Delete Rows", Action::Cmd("csv.deleteRows")).icon(icons::DELETE),
            MenuItem::sep(),
            MenuItem::new("Add Column", Action::Cmd("csv.addColumn")),
            MenuItem::new("Delete Columns", Action::Cmd("csv.deleteColumns")).enabled(!all),
        ]
    }

    pub fn cursor(&self, id: u32, x: f32, y: f32) -> PCWSTR {
        match id {
            BODY if self.grid.resizing_at(x, y) => IDC_SIZEWE,
            BODY if self.grid.editing_at(x, y) => IDC_IBEAM,
            FIND => IDC_IBEAM,
            _ => IDC_ARROW,
        }
    }
}

pub fn tip(id: u32) -> Option<(&'static str, &'static str)> {
    Some(match id {
        ADD => ("Add Row", ""),
        FIND_UP => ("Previous Occurrence", "Shift+F3"),
        FIND_DOWN => ("Next Occurrence", "F3"),
        FIND_CLOSE => ("Close", "Escape"),
        _ => return None,
    })
}

pub fn is_csv(p: &Path) -> bool {
    matches!(super::ext(p).as_str(), "csv" | "tsv")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_quotes_short_rows_and_delimiters() {
        let t = Table::parse("name;note;n\n\nđá;\"a;\"\"b\"\"\n2\";1\nx\n".into(), false, None);
        assert_eq!((t.delimiter, t.header, t.cols, t.len()), (';', true, 3, 2));
        assert_eq!(t.cell(0, 1), Some("a;\"b\"\n2"));
        assert_eq!((t.cell(1, 0), t.cell(1, 2)), (Some("x"), Some("")));
        assert!(t.heads[2].numeric && !t.heads[0].numeric);
        let t = Table::parse("1,2\n3,4".into(), false, None);
        assert!(!t.header);
        assert_eq!(t.heads[1].name, "C2");
        assert_eq!(Table::parse("a,a\n1,2".into(), false, None).heads[1].name, "a_2");
        assert_eq!(Table::parse("a,b\tc\n".into(), true, None).cols, 2);
        assert_eq!(Table::parse(String::new(), false, None).len(), 0);
        assert_eq!(Table::parse("\"\"\"\"\n\"open".into(), false, Some(false)).cell(0, 0), Some("\""));
        assert_eq!((field("a,b", ',', false), field("", ',', true)), ("\"a,b\"".into(), "\"\"".into()));
    }

    #[test]
    fn sorts_numbers_as_numbers() {
        let mut t = Table::parse("k,v\na,10\nb,9\nc,100\n".into(), false, None);
        t.sort(&[(1, false)]);
        assert_eq!((0..3).map(|r| t.cell(r, 0).unwrap()).collect::<String>(), "bac");
        t.sort(&[(1, true)]);
        assert_eq!(t.cell(0, 0), Some("c"));
    }
}
