//! Diagrams › Show Diagram: the tables of a schema, or the selected ones with their neighbours, as
//! boxes linked by their foreign keys, in an editor tab or a popup. Tables drag, collapse to their
//! header and hide; the view pans and zooms; the arrangement is kept per set of tables. Reading
//! and laying out happen on worker threads, and only what is on screen is drawn.

use super::diagramlayout::{self as layout, P, Saved, SavedTable};
use super::engine::{Inbox, data_dir, engine, msg};
use super::explorer::{self, At};
use super::{dbicons as ic, output};
use crate::icons::{self, Icon};
use crate::win::app::{App, Hit, Tool};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::{self, Mods};
use crate::win::menu::{Action, MenuItem};
use crate::win::panel::Dialog;
use crate::win::search::match_marks;
use crate::win::sys;
use crate::win::viewers::image::{Place, clamp_zoom, step_zoom, zoom_at};
use ide_core::CancellationToken;
use ide_db::{DbManager, DbTableKind, TableDetails};
use std::any::Any;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use windows::Win32::Graphics::DirectWrite::IDWriteTextLayout;

const HEADER: f32 = 28.0;
const ROW: f32 = 22.0;
const PAD: f32 = 8.0;
const ICON: f32 = 16.0;
const GAP: f32 = 6.0;
/// Width of a `UK` / `IX` mark after a column's type.
const MARK: f32 = 22.0;
const MIN_W: f32 = 140.0;
/// Room between a column's name and its type.
const NAME_TYPE: f32 = 20.0;
/// Around the tables when the view fits them, and in a picture.
const MARGIN: f32 = 24.0;
const BAR: f32 = 32.0;
/// Below this zoom the columns are not legible: a box shows its name only, as big as it fits.
const ROWS_FROM: f32 = 0.5;
/// Texts kept laid out at most.
const TEXTS: usize = 12_000;
/// Tables referencing the selected ones that a diagram adds at most.
const REFERENCING: usize = 60;

/// Hit and menu ids, above those of the data views.
pub const IDS: u32 = 900;
const CANVAS: u32 = IDS;
const ZOOM_IN: u32 = IDS + 1;
const ZOOM_OUT: u32 = IDS + 2;
const ACTUAL: u32 = IDS + 3;
const FIT: u32 = IDS + 4;
const LAYOUT: u32 = IDS + 5;
const COLLAPSE: u32 = IDS + 6;
const SHOW_HIDDEN: u32 = IDS + 7;
const EXPORT: u32 = IDS + 8;
const JUMP: u32 = IDS + 9;
const DATA: u32 = IDS + 10;
const TOGGLE: u32 = IDS + 11;
const HIDE: u32 = IDS + 12;
const ONLY: u32 = IDS + 13;

pub fn tip(id: u32) -> Option<(&'static str, &'static str)> {
    Some(match id {
        ZOOM_IN => ("Zoom In", "Ctrl+="),
        ZOOM_OUT => ("Zoom Out", "Ctrl+-"),
        ACTUAL => ("Actual Size", "Ctrl+/"),
        FIT => ("Fit Content", ""),
        LAYOUT => ("Apply Layout", ""),
        COLLAPSE => ("Collapse or Expand All", ""),
        SHOW_HIDDEN => ("Show Hidden Tables", ""),
        EXPORT => ("Export to Image…", ""),
        _ => return None,
    })
}

/// Tables of one schema.
#[derive(Clone, PartialEq, Debug)]
pub struct Part {
    pub target: String,
    pub schema: String,
    /// These, or all of `kind`.
    pub names: Option<Vec<String>>,
    pub kind: DbTableKind,
}
#[derive(Clone, PartialEq, Debug)]
pub struct Want {
    pub title: String,
    pub parts: Vec<Part>,
    /// Add the tables linked to the named ones.
    pub neighbours: bool,
}

#[derive(Default)]
pub struct Column {
    name: String,
    kind: String,
    key: bool,
    foreign: bool,
    unique: bool,
    indexed: bool,
}
pub struct Table {
    at: At,
    kind: DbTableKind,
    label: String,
    columns: Vec<Column>,
}
#[derive(Debug, PartialEq)]
pub struct Edge {
    from: usize,
    to: usize,
    /// The rows it runs between.
    rows: (Option<usize>, Option<usize>),
    /// A referencing column is nullable: a row may reference nothing.
    optional: bool,
}
#[derive(Default)]
pub struct Model {
    tables: Vec<Table>,
    edges: Vec<Edge>,
    /// The tables the diagram was opened for.
    chosen: Vec<usize>,
    note: String,
}

type Found = (String, String, DbTableKind, TableDetails);

/// The diagram of `found` (target, schema, kind, details by name): columns with their marks and an
/// edge per foreign key between two of the tables.
fn model(found: Vec<(Found, String)>) -> Model {
    let several = found.iter().map(|((t, s, ..), _)| (t, s)).collect::<HashSet<_>>().len() > 1;
    let key = |t: &str, s: &str, n: &str| format!("{t}\0{s}\0{n}");
    let index: HashMap<String, usize> = found.iter().enumerate().map(|(i, ((t, s, ..), n))| (key(t, s, n), i)).collect();
    // SQLite (and MySQL on some file systems) keeps a referenced name as the DDL spells it.
    let folded: HashMap<String, usize> = index.iter().map(|(k, i)| (k.to_lowercase(), *i)).collect();
    let mut m = Model::default();
    for (i, ((target, schema, _, d), _)) in found.iter().enumerate() {
        for k in &d.foreign_keys {
            let to = key(target, &k.ref_schema, &k.ref_table);
            let Some(&to) = index.get(&to).or_else(|| folded.get(&to.to_lowercase())) else { continue };
            let row = |d: &TableDetails, c: Option<&String>| d.columns.iter().position(|x| Some(&x.name) == c);
            let optional = k.columns.iter().any(|c| d.columns.iter().find(|x| x.name == *c).is_none_or(|x| x.nullable));
            m.edges.push(Edge { from: i, to, rows: (row(d, k.columns.first()), row(&found[to].0.3, k.ref_columns.first())), optional });
        }
    }
    for ((target, schema, kind, d), name) in found {
        let primary: BTreeSet<&String> = d.columns.iter().filter(|c| c.primary_key).map(|c| &c.name).collect();
        // The primary key's own index adds nothing to its mark.
        let own = |c: &String, unique: bool| d.indexes.iter().any(|x| x.unique == unique && x.columns.contains(c) && !(x.unique && x.columns.iter().collect::<BTreeSet<_>>() == primary));
        let foreign: HashSet<&String> = d.foreign_keys.iter().flat_map(|k| &k.columns).collect();
        let columns = d.columns.iter().map(|c| Column { name: c.name.clone(), kind: c.data_type.clone(), key: c.primary_key, foreign: foreign.contains(&c.name), unique: own(&c.name, true), indexed: own(&c.name, false) }).collect();
        let label = if several { format!("{schema}.{name}") } else { name.clone() };
        m.tables.push(Table { at: At { target, schema, table: name }, kind, label, columns });
    }
    m
}

async fn load(db: &DbManager, want: &Want, cancel: &CancellationToken, read: impl Fn(usize, usize)) -> Result<Model, String> {
    let mut parts = want.parts.clone();
    let mut left_out = 0;
    if want.neighbours {
        let mut near: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
        let mut referencing = 0;
        let mut asked = HashSet::new();
        for p in &want.parts {
            if !asked.insert(&p.target) {
                continue;
            }
            let own: HashSet<(&str, &str)> = want.parts.iter().filter(|q| q.target == p.target).flat_map(|q| q.names.iter().flatten().map(|n| (q.schema.as_str(), n.as_str()))).collect();
            for k in db.all_foreign_keys(&p.target).await.map_err(msg)? {
                let (from, to) = (own.contains(&(k.schema.as_str(), k.table.as_str())), own.contains(&(k.ref_schema.as_str(), k.ref_table.as_str())));
                if from && !to {
                    near.entry((p.target.clone(), k.ref_schema)).or_default().insert(k.ref_table);
                } else if to && !from {
                    let list = near.entry((p.target.clone(), k.schema)).or_default();
                    if list.contains(&k.table) {
                        continue;
                    }
                    if referencing < REFERENCING {
                        list.insert(k.table);
                        referencing += 1;
                    } else {
                        left_out += 1;
                    }
                }
            }
        }
        for ((target, schema), names) in near {
            match parts.iter_mut().find(|p| p.target == target && p.schema == schema) {
                Some(p) => {
                    let list = p.names.get_or_insert_default();
                    list.extend(names);
                }
                None => parts.push(Part { target, schema, names: Some(names.into_iter().collect()), kind: DbTableKind::Table }),
            }
        }
    }
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for p in &parts {
        for (t, d) in db.schema_details(&p.target, &p.schema, p.names.as_deref(), cancel, &read).await.map_err(msg)? {
            if (p.names.is_some() || t.kind == p.kind) && seen.insert((p.target.clone(), p.schema.clone(), t.name.clone())) {
                found.push(((p.target.clone(), p.schema.clone(), t.kind, d), t.name));
            }
        }
    }
    let mut m = model(found);
    if want.neighbours {
        let own = |a: &At| want.parts.iter().any(|p| p.target == a.target && p.schema == a.schema && p.names.as_ref().is_some_and(|n| n.contains(&a.table)));
        m.chosen = (0..m.tables.len()).filter(|&i| own(&m.tables[i].at)).collect();
    }
    if left_out > 0 {
        m.note = format!("{left_out} more tables reference the selected ones");
    }
    Ok(m)
}

enum Event {
    Read(usize, usize),
    Loaded(Result<Model, String>),
    /// The answer to layout request n.
    Placed(u32, Vec<P>),
}

enum Drag {
    Pan(f32, f32),
    Tables { x: f32, y: f32, from: Vec<(usize, P)>, moved: bool, only: Option<usize> },
}

pub struct Diagram {
    /// The number of its editor tab; `None` in a popup.
    pub page: Option<u32>,
    pub want: Want,
    data: Model,
    ready: bool,
    status: String,
    error: bool,
    sizes: Vec<P>,
    places: Vec<P>,
    hidden: Vec<bool>,
    collapsed: Vec<bool>,
    links: Vec<Vec<usize>>,
    /// Links of every table, to tell the hubs.
    selected: BTreeSet<usize>,
    lead: Option<usize>,
    view: Place,
    fit: bool,
    canvas: R,
    drag: Option<Drag>,
    changed: bool,
    speed: String,
    texts: RefCell<HashMap<(Font, u32), HashMap<String, (IDWriteTextLayout, f32)>>>,
    key: String,
    asked: u32,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    cancel: CancellationToken,
    done: bool,
}

impl Drop for Diagram {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.save();
    }
}

impl Diagram {
    pub fn new(a: &App, want: Want, page: Option<u32>) -> Self {
        let (tx, rx) = channel();
        let cancel = CancellationToken::new();
        let e = engine(a.notify());
        let (db, notify) = (e.db(a.project.as_deref()), a.notify());
        let (out, asked, stop) = (tx.clone(), want.clone(), cancel.clone());
        e.spawn(async move {
            let last = std::sync::Mutex::new(std::time::Instant::now());
            let read = |n, all| {
                let mut last = last.lock().unwrap();
                if last.elapsed().as_millis() > 200 {
                    *last = std::time::Instant::now();
                    let _ = out.send(Event::Read(n, all));
                    notify();
                }
            };
            let r = load(&db, &asked, &stop, read).await;
            if out.send(Event::Loaded(r)).is_ok() {
                notify();
            }
        });
        Self {
            page,
            want,
            data: Model::default(),
            ready: false,
            status: "Reading the tables…".into(),
            error: false,
            sizes: vec![],
            places: vec![],
            hidden: vec![],
            collapsed: vec![],
            links: vec![],
            selected: BTreeSet::new(),
            lead: None,
            view: Place { z: 1.0, x: MARGIN, y: MARGIN },
            fit: true,
            canvas: R::default(),
            drag: None,
            changed: false,
            speed: String::new(),
            texts: Default::default(),
            key: String::new(),
            asked: 0,
            tx,
            rx,
            cancel,
            done: false,
        }
    }

    fn hit(&self, id: u32) -> Hit {
        match self.page {
            Some(p) => Hit::Panel(Tool::DatabaseOutput, p * super::view::IDS + id),
            None => Hit::Dialog(id),
        }
    }
    fn command(&self, id: u32) -> Action {
        match self.page {
            Some(p) => Action::Panel(Tool::DatabaseOutput, p * super::view::IDS + id),
            None => Action::Dialog(id),
        }
    }

    // ------------------------------------------------------------- places

    fn size(&self, i: usize, measure: &dyn Fn(&str, Font) -> f32) -> P {
        let t = &self.data.tables[i];
        let mut w = (PAD + ICON + GAP + measure(&t.label, Font::Ui13Bold) + GAP + ICON + PAD).max(MIN_W);
        for c in &t.columns {
            let marks = f32::from(u8::from(c.unique) + u8::from(c.indexed));
            w = w.max(PAD + ICON + GAP + measure(&c.name, Font::Ui12) + NAME_TYPE + measure(&c.kind, Font::Ui12) + marks * MARK + PAD);
        }
        (w.ceil(), HEADER + if self.collapsed[i] { 0.0 } else { t.columns.len() as f32 * ROW + 2.0 })
    }
    /// Text widths are added up from their characters: a layout for each of ten thousand names
    /// would hold up the window.
    fn measure(&mut self, a: &App) {
        let known: std::cell::RefCell<HashMap<(char, Font), f32>> = Default::default();
        let width = |s: &str, f: Font| s.chars().map(|c| *known.borrow_mut().entry((c, f)).or_insert_with(|| a.gfx.measure(c.encode_utf8(&mut [0; 4]), f))).sum::<f32>() + 1.0;
        self.sizes = (0..self.data.tables.len()).map(|i| self.size(i, &width)).collect();
    }
    fn shown(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.places.len()).filter(|&i| !self.hidden[i])
    }
    fn rect(&self, i: usize) -> R {
        R::new(self.places[i].0, self.places[i].1, self.sizes[i].0, self.sizes[i].1)
    }
    fn bounds(&self) -> Option<R> {
        let mut out: Option<R> = None;
        for i in self.shown() {
            let r = self.rect(i);
            out = Some(out.map_or(r, |o| {
                let (x, y) = (o.x.min(r.x), o.y.min(r.y));
                R::new(x, y, o.r().max(r.r()) - x, o.b().max(r.b()) - y)
            }));
        }
        out
    }
    /// Zooms out (never in past 100%) until all shown tables are in view.
    fn fit_view(&mut self) {
        let Some(b) = self.bounds() else { return };
        let c = self.canvas;
        let z = clamp_zoom(((c.w - 2.0 * MARGIN).max(1.0) / b.w).min((c.h - 2.0 * MARGIN).max(1.0) / b.h).min(1.0));
        self.view = Place { z, x: (c.w - b.w * z) / 2.0 - b.x * z, y: ((c.h - b.h * z) / 2.0).max(MARGIN) - b.y * z };
    }
    /// Scrolls a table to the middle, near enough to read it.
    fn centre(&mut self, i: usize) {
        self.fit = false;
        let r = self.rect(i);
        let z = self.view.z.max(0.8);
        self.view = Place { z, x: self.canvas.w / 2.0 - (r.x + r.w / 2.0) * z, y: (self.canvas.h / 2.0 - (r.y + r.h / 2.0) * z).max(MARGIN - r.y * z) };
    }
    /// The canvas position in the diagram's own units.
    fn world(&self, x: f32, y: f32) -> P {
        ((x - self.canvas.x - self.view.x) / self.view.z, (y - self.canvas.y - self.view.y) / self.view.z)
    }
    fn table_at(&self, x: f32, y: f32) -> Option<usize> {
        let (x, y) = self.world(x, y);
        self.shown().filter(|&i| self.rect(i).contains(x, y)).last()
    }

    fn saved_key(&self) -> String {
        let mut keys: Vec<String> = self.data.tables.iter().map(|t| format!("{}\0{}\0{}", t.at.target, t.at.schema, t.at.table)).collect();
        keys.sort_unstable();
        blake3::hash(keys.join("\n").as_bytes()).to_hex()[..24].to_owned()
    }
    /// Remembers the arrangement, off the UI thread.
    fn save(&mut self) {
        if !std::mem::take(&mut self.changed) || self.key.is_empty() {
            return;
        }
        let tables = self.data.tables.iter().enumerate().map(|(i, t)| SavedTable { key: format!("{}\0{}", t.at.schema, t.at.table), x: self.places[i].0, y: self.places[i].1, hidden: self.hidden[i], collapsed: self.collapsed[i] }).collect();
        let (key, dir) = (self.key.clone(), data_dir());
        std::thread::spawn(move || layout::save(&dir, &key, Saved { tables }));
    }
    /// The saved arrangement, when it places every table.
    fn restore(&mut self) -> bool {
        let Some(s) = layout::load(&data_dir(), &self.key) else { return false };
        let by: HashMap<&str, &SavedTable> = s.tables.iter().map(|t| (t.key.as_str(), t)).collect();
        let found: Option<Vec<&SavedTable>> = self.data.tables.iter().map(|t| by.get(format!("{}\0{}", t.at.schema, t.at.table).as_str()).copied()).collect();
        let Some(found) = found.filter(|f| f.iter().all(|t| t.x.is_finite() && t.y.is_finite())) else { return false };
        self.places = found.iter().map(|t| (t.x, t.y)).collect();
        self.hidden = found.iter().map(|t| t.hidden).collect();
        self.collapsed = found.iter().map(|t| t.collapsed).collect();
        true
    }
    /// Lays the shown tables out on a worker thread; hidden ones keep their place.
    fn arrange(&mut self, a: &App) {
        self.asked += 1;
        self.status = "Laying out the tables…".into();
        let shown: Vec<usize> = (0..self.data.tables.len()).filter(|&i| !self.hidden[i]).collect();
        let mut at = vec![usize::MAX; self.data.tables.len()];
        for (k, &i) in shown.iter().enumerate() {
            at[i] = k;
        }
        let sizes: Vec<P> = shown.iter().map(|&i| self.sizes[i]).collect();
        let links: Vec<(usize, usize)> = self.data.edges.iter().map(|e| (at[e.from], at[e.to])).filter(|e| e.0 != usize::MAX && e.1 != usize::MAX).collect();
        let mut places = self.places.clone();
        places.resize(at.len(), (0.0, 0.0));
        let (tx, notify, asked) = (self.tx.clone(), a.notify(), self.asked);
        std::thread::spawn(move || {
            for (p, &i) in layout::auto_layout(&sizes, &links).into_iter().zip(&shown) {
                places[i] = p;
            }
            if tx.send(Event::Placed(asked, places)).is_ok() {
                notify();
            }
        });
    }
    fn loaded(&mut self, a: &App, m: Model) {
        let n = m.tables.len();
        self.data = m;
        (self.hidden, self.collapsed) = (vec![false; n], vec![false; n]);
        self.links = vec![vec![]; n];
        for (i, e) in self.data.edges.iter().enumerate() {
            self.links[e.from].push(i);
            if e.to != e.from {
                self.links[e.to].push(i);
            }
        }
        if n == 0 {
            self.status = "There are no tables to show".into();
            return;
        }
        self.key = self.saved_key();
        self.selected = self.data.chosen.iter().copied().collect();
        self.lead = self.data.chosen.first().copied();
        let saved = self.restore();
        self.measure(a);
        if saved {
            self.ready = true;
        } else {
            self.arrange(a);
        }
    }

    pub fn poll(&mut self, a: &mut App) {
        while let Ok(e) = self.rx.try_recv() {
            match e {
                Event::Read(n, all) => self.status = format!("Reading the tables… {n} of {all}"),
                Event::Loaded(Ok(m)) => self.loaded(a, m),
                Event::Loaded(Err(e)) => {
                    self.status = e;
                    self.error = true;
                }
                Event::Placed(n, p) if n == self.asked => {
                    self.places = p;
                    self.changed = self.ready;
                    self.ready = true;
                    self.fit = true;
                    self.save();
                }
                Event::Placed(..) => {}
            }
        }
    }

    // -------------------------------------------------------------- paint

    /// Draws a text, laid out once: a screen of small tables holds a thousand of them.
    fn text(&self, a: &App, s: &str, r: R, f: Font, c: u32, align: Align) {
        let mut all = self.texts.borrow_mut();
        let known = all.entry((f, r.h as u32)).or_default();
        if known.len() > TEXTS {
            known.clear();
        }
        if !known.contains_key(s) {
            let Some(l) = a.gfx.layout(&s.encode_utf16().collect::<Vec<_>>(), f, r.h) else { return };
            known.insert(s.to_owned(), (l, a.gfx.measure(s, f)));
        }
        let (l, w) = &known[s];
        let x = match align {
            Align::Left => r.x,
            Align::Center => r.x + ((r.w - w) / 2.0).max(0.0),
            Align::Right => r.r() - w,
        };
        a.gfx.draw_layout(l, x, r.y, c);
    }
    fn row_y(&self, i: usize, row: Option<usize>) -> f32 {
        let top = self.places[i].1;
        match row.filter(|_| !self.collapsed[i]) {
            Some(r) => top + HEADER + r as f32 * ROW + ROW / 2.0,
            None => top + HEADER / 2.0,
        }
    }
    fn link(&self, i: usize) -> [P; 4] {
        let e = &self.data.edges[i];
        let lane = ((e.to * 7 + e.rows.0.unwrap_or(0)) % 9) as f32 / 4.0 - 1.0;
        layout::link(self.rect(e.from), self.row_y(e.from, e.rows.0), self.rect(e.to), self.row_y(e.to, e.rows.1), lane)
    }
    fn linked(&self, e: &Edge) -> bool {
        self.selected.contains(&e.from) || self.selected.contains(&e.to)
    }

    /// Draws the part of the diagram inside `seen`, in its own units; `z` decides how much.
    fn draw(&self, a: &App, seen: R, z: f32, marks: bool) {
        let t = a.theme;
        let g = &a.gfx;
        let selection = marks && !self.selected.is_empty();
        let line = (1.2f32).max(1.0 / z);
        for on_top in [false, true] {
            for (i, e) in self.data.edges.iter().enumerate() {
                let own = selection && self.linked(e);
                if own != on_top || self.hidden[e.from] || self.hidden[e.to] {
                    continue;
                }
                let p = self.link(i);
                let (x, y) = (p.iter().map(|p| p.0).fold(f32::MAX, f32::min), p.iter().map(|p| p.1).fold(f32::MAX, f32::min));
                let (x2, y2) = (p.iter().map(|p| p.0).fold(f32::MIN, f32::max), p.iter().map(|p| p.1).fold(f32::MIN, f32::max));
                if x > seen.r() || x2 < seen.x || y > seen.b() || y2 < seen.y {
                    continue;
                }
                // Links that only pass by are drawn thin, so that the ones of the tables in view stand out.
                let ends = [p[0], p[3]].iter().any(|p| seen.contains(p.0, p.1));
                let faint = selection && !own || !ends || z < 0.2;
                let c = if own { t.accent } else { t.fg_muted & 0xffffff00 | if faint { 0x38 } else { 0xb0 } };
                let width = if own { line * 1.5 } else { line };
                for s in p.windows(2) {
                    // Only the part in view: a dashed line across a big diagram is thousands of dashes.
                    if let Some(s) = clip(s[0], s[1], seen) {
                        g.polyline(&s, c, width, e.optional && ends && z >= ROWS_FROM);
                    }
                }
                if z >= 0.25 && seen.contains(p[3].0, p[3].1) {
                    let (tx, ty) = p[3];
                    let back = if p[2].0 < tx { -8.0 } else { 8.0 };
                    g.triangle([(tx, ty), (tx + back, ty - 4.0), (tx + back, ty + 4.0)], c);
                }
            }
        }
        let near: HashSet<usize> = if selection { self.selected.iter().flat_map(|&i| &self.links[i]).flat_map(|&e| [self.data.edges[e].from, self.data.edges[e].to]).collect() } else { HashSet::new() };
        for i in self.shown() {
            let r = self.rect(i);
            if r.x > seen.r() || r.r() < seen.x || r.y > seen.b() || r.b() < seen.y {
                continue;
            }
            self.draw_table(a, i, r, seen, z);
            if marks && self.selected.contains(&i) {
                let w = 2.0f32.max(2.0 / z);
                g.stroke_round(r.inset(-w, -w), 5.0, t.accent, w);
            } else if near.contains(&i) {
                g.stroke_round(r, 4.0, t.accent, 1.0f32.max(1.5 / z));
            } else if selection {
                g.fill_round(r, 4.0, t.island & 0xffffff00 | 0x90);
            }
        }
    }

    fn draw_table(&self, a: &App, i: usize, r: R, seen: R, z: f32) {
        let t = a.theme;
        let g = &a.gfx;
        let table = &self.data.tables[i];
        let edge = 1.0f32.max(1.0 / z);
        g.fill_round(r, 4.0, t.tab_selected_inactive | 0xff);
        if !self.collapsed[i] {
            g.fill(R::new(r.x + 1.0, r.y + HEADER, r.w - 2.0, r.h - HEADER - 2.0), t.popup);
        }
        g.stroke_round(r, 4.0, t.border_popup, edge);
        if z < ROWS_FROM {
            return;
        }
        g.icon_copy(if table.kind == DbTableKind::Table { ic::TABLE } else { ic::VIEW }, t.dark, r.x + PAD, r.y + (HEADER - ICON) / 2.0, ICON, z);
        let x = r.x + PAD + ICON + GAP;
        self.text(a, &table.label, R::new(x, r.y, r.r() - x - PAD - ICON, HEADER), Font::Ui13Bold, t.fg_strong, Align::Left);
        g.icon_copy(if self.collapsed[i] { icons::CHEVRON_RIGHT } else { icons::CHEVRON_DOWN }, t.dark, r.r() - PAD - ICON, r.y + (HEADER - ICON) / 2.0, ICON, z);
        if self.collapsed[i] {
            return;
        }
        let top = r.y + HEADER;
        let first = ((seen.y - top) / ROW).max(0.0) as usize;
        for (n, c) in table.columns.iter().enumerate().skip(first) {
            let y = top + n as f32 * ROW;
            if y > seen.b() {
                break;
            }
            g.icon_copy(if c.key { ic::COLUMN_KEY } else if c.foreign { ic::COLUMN_FK } else { ic::COLUMN }, t.dark, r.x + PAD, y + (ROW - ICON) / 2.0, ICON, z);
            self.text(a, &c.name, R::new(x, y, r.r() - x, ROW), Font::Ui12, t.fg_strong, Align::Left);
            let mut right = r.r() - PAD;
            for m in [c.unique.then_some("UK"), c.indexed.then_some("IX")].into_iter().flatten() {
                self.text(a, m, R::new(right - MARK, y, MARK, ROW), Font::Ui11, t.accent, Align::Right);
                right -= MARK;
            }
            self.text(a, &c.kind, R::new(x, y, right - x, ROW), Font::Ui12, t.fg_muted, Align::Right);
        }
    }

    /// Names over the boxes whose columns are too small to read.
    fn draw_names(&self, a: &App, z: f32, seen: R) {
        let (c, v) = (self.canvas, self.view);
        for i in self.shown() {
            let r = self.rect(i);
            if r.x > seen.r() || r.r() < seen.x || r.y > seen.b() || r.b() < seen.y {
                continue;
            }
            let (w, h) = (r.w * z - 4.0, r.h * z - 2.0);
            let scale = |lines: &[String]| {
                let longest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(1) as f32;
                (w / (longest * 7.4 + 4.0)).min(h / (16.0 * lines.len() as f32 + 2.0)).min(1.1)
            };
            // On one line, or on as many as make it bigger.
            let label = &self.data.tables[i].label;
            let mut lines = vec![label.clone()];
            for width in [16, 11, 7] {
                let more = wrap(label, width);
                if scale(&more) > scale(&lines) * 1.05 {
                    lines = more;
                }
            }
            let s = scale(&lines);
            if s < 0.38 {
                continue;
            }
            a.gfx.zoom(c.x + v.x + r.x * z + 2.0, c.y + v.y + r.y * z + 1.0, s);
            let top = (h / s - 16.0 * lines.len() as f32) / 2.0;
            for (n, l) in lines.iter().enumerate() {
                self.text(a, l, R::new(0.0, top + 16.0 * n as f32, w / s, 16.0), Font::Ui13Bold, a.theme.fg_strong, Align::Center);
            }
        }
        a.gfx.unzoom();
    }

    pub fn paint(&mut self, a: &mut App, body: R) {
        let t = a.theme;
        a.gfx.fill(body, t.island);
        self.paint_bar(a, R::new(body.x, body.y, body.w, BAR));
        let c = R::new(body.x, body.y + BAR, body.w, (body.h - BAR).max(0.0));
        let resized = (self.canvas.w, self.canvas.h) != (c.w, c.h);
        self.canvas = c;
        a.push_hit(c, self.hit(CANVAS));
        if !self.ready {
            let r = R::new(c.x + 20.0, c.y + c.h / 2.0 - 40.0, c.w - 40.0, 80.0);
            if self.error {
                a.gfx.text("Cannot show the diagram", R::new(r.x, r.y, r.w, 20.0), Font::Ui13, t.fg_muted, Align::Center);
                a.gfx.text(&self.status.replace('\n', " "), R::new(r.x, r.y + 24.0, r.w, 20.0), Font::Ui13, t.danger, Align::Center);
            } else {
                a.gfx.text(&self.status, r, Font::Ui13, t.fg_muted, Align::Center);
            }
            return;
        }
        if self.fit && (resized || self.drag.is_none()) {
            self.fit_view();
        }
        a.gfx.clip(c);
        let v = self.view;
        let (p, q) = (self.world(c.x, c.y), self.world(c.r(), c.b()));
        let seen = R::new(p.0, p.1, q.0 - p.0, q.1 - p.1);
        a.gfx.zoom(c.x + v.x, c.y + v.y, v.z);
        self.draw(a, seen, v.z, true);
        a.gfx.unzoom();
        if v.z < ROWS_FROM {
            self.draw_names(a, v.z, seen);
        }
        if !self.speed.is_empty() {
            let none = self.find(None).is_none();
            let r = R::new(c.x + 8.0, c.y + 8.0, a.gfx.measure(&self.speed, Font::Ui13) + 34.0, 26.0);
            a.gfx.fill_round(r, 5.0, t.popup);
            a.gfx.stroke_round(r, 5.0, t.border_popup, 1.0);
            a.gfx.icon(icons::SEARCH, t.dark, r.x + 7.0, r.y + 6.0, 14.0);
            a.gfx.text(&self.speed, R::new(r.x + 26.0, r.y, r.w - 26.0, r.h), Font::Ui13, if none { t.danger } else { t.fg_strong }, Align::Left);
        }
        a.gfx.unclip();
    }

    fn paint_bar(&self, a: &mut App, r: R) {
        let t = a.theme;
        let mut x = r.x + 6.0;
        let open = self.ready && self.shown().any(|i| !self.collapsed[i]);
        for (icon, id, on, rule) in [
            (ic::ZOOM_IN, ZOOM_IN, self.ready, false),
            (ic::ZOOM_OUT, ZOOM_OUT, self.ready, false),
            (ic::ACTUAL, ACTUAL, self.ready, false),
            (ic::FIT, FIT, self.ready, true),
            (icons::LAYOUT, LAYOUT, self.ready, false),
            (if open { icons::COLLAPSE_ALL } else { icons::EXPAND_ALL }, COLLAPSE, self.ready, false),
            (icons::SHOW, SHOW_HIDDEN, self.hidden.contains(&true), true),
            (ic::EXPORT, EXPORT, self.ready, false),
        ] {
            a.ui_icon_button(x, r.y + 4.0, icon, self.hit(id), on);
            x += 27.0;
            if rule {
                a.gfx.fill(R::new(x + 3.0, r.y + 8.0, 1.0, 16.0), t.border);
                x += 8.0;
            }
        }
        if self.ready {
            let zoom = format!("{}%", (self.view.z * 100.0).round());
            let mut text = format!("{} tables, {} links", self.shown().count(), self.data.edges.len());
            if !self.data.note.is_empty() {
                text = format!("{}  ·  {text}", self.data.note);
            }
            a.gfx.text(&zoom, R::new(r.r() - 60.0, r.y, 50.0, r.h), Font::Ui13, t.fg_secondary, Align::Right);
            a.gfx.text(&text, R::new(x + 8.0, r.y, (r.r() - 76.0 - x).max(0.0), r.h), Font::Ui12, t.fg_muted, Align::Right);
        }
        a.gfx.fill(R::new(r.x, r.b() - 1.0, r.w, 1.0), t.border);
    }

    // -------------------------------------------------------------- input

    fn zoom_to(&mut self, z: f32) {
        self.fit = false;
        self.view = zoom_at(self.view, z, self.canvas.w / 2.0, self.canvas.h / 2.0);
    }
    fn select(&mut self, i: usize) {
        self.selected = BTreeSet::from([i]);
        self.lead = Some(i);
    }
    /// Collapses or expands tables; the ones below do not move.
    fn collapse(&mut self, a: &App, tables: &[usize], on: bool) {
        for &i in tables {
            self.collapsed[i] = on;
        }
        self.measure(a);
        self.changed = true;
        self.save();
    }
    /// Has the Database tree show the lead table, or opens its rows.
    fn go(&mut self, a: &App, data: bool) {
        let Some(i) = self.lead else { return };
        let t = &self.data.tables[i];
        engine(a.notify()).post(Inbox::Explorer, explorer::Msg::Go(t.at.clone(), t.kind, if data { explorer::Go::Rows } else { explorer::Go::Tree }));
        self.done = true;
    }

    pub fn act(&mut self, a: &mut App, id: u32) {
        if !self.ready {
            return;
        }
        let selected: Vec<usize> = self.selected.iter().copied().collect();
        match id {
            ZOOM_IN => self.zoom_to(step_zoom(self.view.z, true)),
            ZOOM_OUT => self.zoom_to(step_zoom(self.view.z, false)),
            ACTUAL => self.zoom_to(1.0),
            FIT => self.fit = true,
            LAYOUT => self.arrange(a),
            COLLAPSE => {
                let all: Vec<usize> = self.shown().collect();
                let on = all.iter().any(|&i| !self.collapsed[i]);
                self.collapse(a, &all, on)
            }
            TOGGLE => {
                let on = selected.iter().any(|&i| !self.collapsed[i]);
                self.collapse(a, &selected, on)
            }
            HIDE | ONLY | SHOW_HIDDEN => {
                let near: HashSet<usize> = selected.iter().flat_map(|&i| &self.links[i]).flat_map(|&e| [self.data.edges[e].from, self.data.edges[e].to]).chain(selected.iter().copied()).collect();
                for i in 0..self.hidden.len() {
                    match id {
                        HIDE => self.hidden[i] |= self.selected.contains(&i),
                        ONLY => self.hidden[i] |= !near.contains(&i),
                        _ => self.hidden[i] = false,
                    }
                }
                if id == HIDE {
                    self.selected.clear();
                    self.lead = None;
                }
                self.changed = true;
                self.save();
                if id == ONLY {
                    self.arrange(a)
                }
            }
            EXPORT => {
                let name = format!("{}.png", super::sqltext::safe_name(&self.want.title));
                if let Some(p) = sys::save_path(a.hwnd, "Export to Image", &name) {
                    self.export(a, &p)
                }
            }
            JUMP => self.go(a, false),
            DATA => self.go(a, true),
            _ => {}
        }
    }

    pub fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        if id != CANVAS {
            return self.act(a, id);
        }
        self.speed.clear();
        self.drag = None;
        if !self.ready {
            return;
        }
        let m = input::mods();
        let more = m.ctrl || m.shift;
        let Some(i) = self.table_at(x, y) else {
            if !more {
                self.selected.clear();
                self.lead = None;
            }
            self.drag = Some(Drag::Pan(x, y));
            return;
        };
        let (r, w) = (self.rect(i), self.world(x, y));
        if self.view.z >= ROWS_FROM && w.1 < r.y + HEADER && w.0 > r.r() - PAD - ICON - 2.0 {
            return self.collapse(a, &[i], !self.collapsed[i]);
        }
        if clicks >= 2 && !more {
            self.select(i);
            return self.go(a, true);
        }
        let only = (!more && self.selected.contains(&i) && self.selected.len() > 1).then_some(i);
        if more && self.selected.remove(&i) {
            self.lead = self.selected.last().copied();
            return;
        }
        if !more && !self.selected.contains(&i) {
            self.selected.clear();
        }
        self.selected.insert(i);
        self.lead = Some(i);
        self.drag = Some(Drag::Tables { x, y, from: self.selected.iter().map(|&i| (i, self.places[i])).collect(), moved: false, only });
    }
    pub fn dragged(&mut self, x: f32, y: f32) {
        match &mut self.drag {
            Some(Drag::Pan(px, py)) => {
                self.view.x += x - *px;
                self.view.y += y - *py;
                if (*px, *py) != (x, y) {
                    self.fit = false;
                }
                (*px, *py) = (x, y);
            }
            Some(Drag::Tables { x: px, y: py, from, moved, .. }) => {
                let (dx, dy) = (x - *px, y - *py);
                if !*moved && dx.abs() + dy.abs() < 3.0 {
                    return;
                }
                *moved = true;
                self.fit = false;
                self.changed = true;
                for (i, p) in from {
                    self.places[*i] = ((p.0 + dx / self.view.z).round(), (p.1 + dy / self.view.z).round());
                }
            }
            None => {}
        }
    }
    pub fn release(&mut self) {
        // A click on a table of a larger selection selects only it, unless it dragged them.
        if let Some(Drag::Tables { moved: false, only: Some(i), .. }) = self.drag.take() {
            self.select(i)
        }
        self.save();
    }
    pub fn wheel(&mut self, x: f32, y: f32, lines: f32, horizontal: bool) {
        if !self.ready {
            return;
        }
        self.fit = false;
        let m = input::mods();
        if m.ctrl {
            let k = (-lines * 0.05f32).exp().clamp(2.0 / 3.0, 1.5);
            self.view = zoom_at(self.view, clamp_zoom(self.view.z * k), x - self.canvas.x, y - self.canvas.y);
        } else if horizontal || m.shift {
            self.view.x -= if horizontal { -lines } else { lines } * 33.0;
        } else {
            self.view.y -= lines * 33.0;
        }
    }
    pub fn context(&mut self, a: &mut App, x: f32, y: f32) {
        if !self.ready {
            return;
        }
        let at = self.table_at(x, y);
        if let Some(i) = at {
            if !self.selected.contains(&i) {
                self.select(i)
            }
            self.lead = Some(i);
        }
        let m = |l: &str, id| MenuItem::new(l, self.command(id));
        let items = if at.is_some() {
            let expand = self.selected.iter().all(|&i| self.collapsed[i]);
            vec![
                m("Jump to Source", JUMP).icon(icons::EDIT).key("F4"),
                m("Edit Data", DATA).icon(ic::TABLE).key("Enter"),
                MenuItem::sep(),
                m(if expand { "Expand" } else { "Collapse" }, TOGGLE),
                m("Hide", HIDE).icon(icons::HIDE),
                m("Show Only Related Tables", ONLY),
            ]
        } else {
            vec![
                m("Show Hidden Tables", SHOW_HIDDEN).icon(icons::SHOW).enabled(self.hidden.contains(&true)),
                m("Apply Layout", LAYOUT).icon(icons::LAYOUT),
                MenuItem::sep(),
                m("Export to Image…", EXPORT).icon(ic::EXPORT),
            ]
        };
        a.open_menu(items, x, y);
    }

    /// The next table whose name matches what was typed; the current one counts when `after` is `None`.
    fn find(&self, after: Option<bool>) -> Option<usize> {
        let mut found: Vec<usize> = self.shown().filter(|&i| match_marks(&self.data.tables[i].label, &self.speed).is_some()).collect();
        // The shortest name is the best match.
        found.sort_by_key(|&i| (self.data.tables[i].label.len(), &self.data.tables[i].label));
        let at = found.iter().position(|&i| Some(i) == self.lead);
        match (after, at) {
            (Some(forward), Some(k)) => found.get((k + if forward { 1 } else { found.len() - 1 }) % found.len()).copied(),
            _ => found.first().copied(),
        }
    }
    fn seek(&mut self, after: Option<bool>) {
        if let Some(i) = self.find(after) {
            self.select(i);
            self.centre(i);
        }
    }
    pub fn char(&mut self, ch: char) -> bool {
        if !self.ready || ch.is_control() || ch == ' ' && self.speed.is_empty() {
            return false;
        }
        self.speed.push(ch);
        self.seek(None);
        true
    }
    pub fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        if !self.ready {
            return false;
        }
        let key = VIRTUAL_KEY(vk);
        match key {
            VK_A if m.ctrl && !m.alt => self.selected = self.shown().collect(),
            VK_OEM_PLUS | VK_ADD if m.ctrl => self.act(a, ZOOM_IN),
            VK_OEM_MINUS | VK_SUBTRACT if m.ctrl => self.act(a, ZOOM_OUT),
            VK_OEM_2 | VK_DIVIDE if m.ctrl => self.act(a, ACTUAL),
            _ if m.ctrl || m.alt => return false,
            VK_ESCAPE if !self.speed.is_empty() => self.speed.clear(),
            VK_ESCAPE if !self.selected.is_empty() => {
                self.selected.clear();
                self.lead = None;
            }
            VK_BACK if !self.speed.is_empty() => {
                self.speed.pop();
                if !self.speed.is_empty() {
                    self.seek(None)
                }
            }
            VK_UP | VK_DOWN if !self.speed.is_empty() => self.seek(Some(key == VK_DOWN)),
            VK_RETURN if self.lead.is_some() => self.go(a, true),
            VK_F4 if self.lead.is_some() => self.go(a, false),
            VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT => {
                self.fit = false;
                match key {
                    VK_UP => self.view.y += 40.0,
                    VK_DOWN => self.view.y -= 40.0,
                    VK_LEFT => self.view.x += 40.0,
                    _ => self.view.x -= 40.0,
                }
            }
            _ => return false,
        }
        true
    }

    // ------------------------------------------------------------- export

    /// Writes all shown tables as PNG, or as SVG by the file's extension.
    pub fn export(&mut self, a: &mut App, path: &Path) {
        let Some(b) = self.bounds() else { return };
        let r = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) {
            std::fs::write(path, self.svg(a, b)).map_err(|e| e.to_string())
        } else {
            self.png(a, b, path)
        };
        match r {
            Ok(()) => a.flash(format!("Diagram saved to {}", path.display())),
            Err(e) => a.notice("Cannot save the diagram", e, 2, vec![]),
        }
    }
    fn png(&self, a: &mut App, b: R, path: &Path) -> Result<(), String> {
        let (w, h) = (b.w + 2.0 * MARGIN, b.h + 2.0 * MARGIN);
        // A picture nobody can open helps nobody: big diagrams are scaled down.
        let dots = a.gfx.dpi / 96.0;
        let z = (16000.0 / (w.max(h) * dots)).min((60e6 / (w * h * dots * dots)).sqrt()).min(1.0);
        let snap = a.gfx.begin_snapshot(w * z, h * z).map_err(|e| e.message())?;
        a.gfx.clear(a.theme.island);
        a.gfx.zoom((MARGIN - b.x) * z, (MARGIN - b.y) * z, z);
        self.draw(a, b, z.max(ROWS_FROM), false);
        a.gfx.unzoom();
        a.gfx.end_snapshot(snap, path).map_err(|e| e.message())
    }
    fn svg(&self, a: &App, b: R) -> String {
        use std::fmt::Write;
        let t = a.theme;
        let rgb = |c: u32| format!("#{:06x}", c >> 8);
        let text = |s: &str| s.chars().filter(|c| !c.is_control()).collect::<String>().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let (x, y, w, h) = (b.x - MARGIN, b.y - MARGIN, b.w + 2.0 * MARGIN, b.h + 2.0 * MARGIN);
        let mut o = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"{x} {y} {w} {h}\" font-family=\"Inter, Segoe UI, sans-serif\" font-size=\"12\">\n<rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" fill=\"{}\"/>\n", rgb(t.island));
        for (i, e) in self.data.edges.iter().enumerate().filter(|(_, e)| !self.hidden[e.from] && !self.hidden[e.to]) {
            let p = self.link(i);
            let back = if p[2].0 < p[3].0 { -8.0 } else { 8.0 };
            let _ = writeln!(o, "<path d=\"M{},{}H{}V{}H{}\" fill=\"none\" stroke=\"{c}\" stroke-width=\"1.2\"{}/><path d=\"M{},{}l{back},-4v8z\" fill=\"{c}\"/>", p[0].0, p[0].1, p[1].0, p[2].1, p[3].0, if e.optional { " stroke-dasharray=\"5 3\"" } else { "" }, p[3].0, p[3].1, c = rgb(t.fg_muted));
        }
        for i in self.shown() {
            let (r, n) = (self.rect(i), &self.data.tables[i]);
            let _ = writeln!(o, "<g transform=\"translate({} {})\"><rect width=\"{}\" height=\"{}\" rx=\"4\" fill=\"{}\" stroke=\"{}\"/><path d=\"M0,{HEADER}V4a4,4 0 0 1 4,-4H{}a4,4 0 0 1 4,4V{HEADER}Z\" fill=\"{}\"/>", r.x, r.y, r.w, r.h, rgb(t.popup), rgb(t.border_popup), r.w - 4.0, rgb(t.tab_selected_inactive));
            let _ = writeln!(o, "<text x=\"{PAD}\" y=\"18\" font-size=\"13\" font-weight=\"600\" fill=\"{}\">{}</text>", rgb(t.fg_strong), text(&n.label));
            for (k, c) in n.columns.iter().enumerate().filter(|_| !self.collapsed[i]) {
                let y = HEADER + k as f32 * ROW + 15.0;
                let mark = if c.key { "PK" } else if c.foreign { "FK" } else { "" };
                let more: String = [(c.unique, " UK"), (c.indexed, " IX")].iter().filter(|m| m.0).map(|m| m.1).collect();
                let _ = writeln!(o, "<text x=\"{PAD}\" y=\"{y}\" font-size=\"9\" fill=\"{accent}\">{mark}</text><text x=\"{}\" y=\"{y}\" fill=\"{}\">{}</text><text x=\"{}\" y=\"{y}\" text-anchor=\"end\" fill=\"{}\">{}<tspan font-size=\"10\" fill=\"{accent}\">{more}</tspan></text>", PAD + ICON + GAP, rgb(t.fg_strong), text(&c.name), r.w - PAD, rgb(t.fg_muted), text(&c.kind), accent = rgb(t.accent));
            }
            o.push_str("</g>\n");
        }
        o.push_str("</svg>\n");
        o
    }
}

/// The part of a level or upright line inside `r`, with a little to spare.
fn clip(a: P, b: P, r: R) -> Option<[P; 2]> {
    let r = r.inset(-8.0, -8.0);
    let (x, y) = (|v: f32| v.clamp(r.x, r.r()), |v: f32| v.clamp(r.y, r.b()));
    let out = a.0.max(b.0) < r.x || a.0.min(b.0) > r.r() || a.1.max(b.1) < r.y || a.1.min(b.1) > r.b();
    (!out).then(|| [(x(a.0), y(a.1)), (x(b.0), y(b.1))])
}

/// A name on several lines of about `width` characters, broken after `_` and `.`.
fn wrap(name: &str, width: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![String::new()];
    for part in name.split_inclusive(['_', '.']) {
        let last = out.last_mut().unwrap();
        if !last.is_empty() && last.chars().count() + part.chars().count() > width {
            out.push(part.to_owned())
        } else {
            last.push_str(part)
        }
    }
    out
}

/// Diagrams › Show Diagram: in an editor tab.
pub fn open(a: &mut App, want: Want) {
    output::open_diagram(a, want);
}

/// Diagrams › Show Diagram Popup.
pub fn popup(a: &mut App, want: Want) {
    let d = Diagram::new(a, want, None);
    a.open_dialog(Box::new(d));
}

impl Dialog for Diagram {
    fn title(&self) -> String {
        self.want.title.clone()
    }
    fn size(&self) -> (f32, f32) {
        (900.0, 600.0)
    }
    fn dismiss_outside(&self) -> bool {
        true
    }
    fn paint(&mut self, a: &mut App, body: R) {
        Diagram::paint(self, a, body)
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        Diagram::click(self, a, id, x, y, clicks)
    }
    fn action(&mut self, a: &mut App, id: u32) {
        self.act(a, id)
    }
    fn context(&mut self, a: &mut App, _: u32, x: f32, y: f32) {
        Diagram::context(self, a, x, y)
    }
    fn drag(&mut self, _: &mut App, x: f32, y: f32) {
        self.dragged(x, y)
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        Diagram::key(self, a, vk, m)
    }
    fn char(&mut self, _: &mut App, ch: char) -> bool {
        Diagram::char(self, ch)
    }
    fn wheel(&mut self, _: &mut App, x: f32, y: f32, lines: f32) {
        Diagram::wheel(self, x, y, lines, false)
    }
    fn poll(&mut self, a: &mut App) {
        Diagram::poll(self, a)
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        tip(id).map(|(n, k)| (n.to_owned(), k))
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
impl Diagram {
    pub fn ready(&self) -> bool {
        self.ready
    }
    pub fn labels(&self) -> Vec<String> {
        self.shown().map(|i| self.data.tables[i].label.clone()).collect()
    }
    pub fn edges(&self) -> usize {
        self.data.edges.len()
    }
    pub fn view(&self) -> Place {
        self.view
    }
    /// The middle of a table's header, on screen.
    pub fn header_of(&self, name: &str) -> P {
        let i = self.data.tables.iter().position(|t| t.label == name).unwrap();
        let r = self.rect(i);
        (self.canvas.x + self.view.x + (r.x + r.w / 2.0) * self.view.z, self.canvas.y + self.view.y + (r.y + HEADER / 2.0) * self.view.z)
    }
    pub fn place_of(&self, name: &str) -> P {
        self.places[self.data.tables.iter().position(|t| t.label == name).unwrap()]
    }
    pub fn picked(&self) -> Vec<String> {
        self.selected.iter().map(|&i| self.data.tables[i].label.clone()).collect()
    }
    pub fn set_zoom(&mut self, z: f32) {
        self.zoom_to(z)
    }
    pub fn status(&self) -> String {
        self.status.clone()
    }
}
