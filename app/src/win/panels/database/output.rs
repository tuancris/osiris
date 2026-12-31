//! The Database Output tool window (log and query results) and the table tabs of the editor area:
//! both hold [`DataView`]s, so one panel owns them all and gives each its own hit ids.

use super::engine::{self, Inbox, engine};
use super::diagram::{self, Diagram};
use super::view::{DataView, Goto, IDS, Origin, Reply, discard_dialog};
use super::{dbicons as ic, dumprun, exportdlg, importdlg, sqlbar};
use crate::icons::{self, Icon};
use crate::win::app::{App, Focus, Hit, OpenDoc, Tool};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::menu::{Action, MenuItem};
use crate::win::panel::Panel;
use crate::win::sys;
use ide_db::{DataSource, QueryResult};
use std::any::Any;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

const T: Tool = Tool::DatabaseOutput;
const CLEAR: u32 = 1;
const STOP: u32 = 2;
const LOG: u32 = 3;
pub const OPEN_EXPORT: u32 = 4;
const CLOSE_ALL: u32 = 5;
pub const TABS: u32 = 100;
const CLOSE: u32 = 200;
const CLOSE_OTHERS: u32 = 300;
const PIN: u32 = 400;
// Ids from 600 on are the SQL bar's.
const RENAME: u32 = 500;
const TABS_END: u32 = 600;
const CLOSE_UNPINNED: u32 = 6;
const NEXT_TAB: u32 = 7;
const PREVIOUS_TAB: u32 = 8;
/// At most this many result tabs; the oldest goes first.
const MAX_TABS: usize = 20;
const LOG_LINES: usize = 500;
const LINE_H: f32 = 18.0;

/// What background work reports to the panel.
pub enum Msg {
    View(u32, u64, Reply),
    /// News from the statements of SQL files.
    Sql(sqlbar::Event),
    Clip(String),
    Exported(PathBuf, Result<usize, String>),
    /// News from the client tools and script files.
    Tool(dumprun::Event),
    /// Auto-Refresh of a view: the round it was started in.
    Tick(u32, u32),
}

struct Line {
    text: String,
    error: bool,
}

#[derive(Default)]
pub struct Output {
    log: VecDeque<Line>,
    log_scroll: f32,
    follow: bool,
    /// Query results, tabs of the tool window.
    results: Vec<DataView>,
    /// 0 is the log.
    tab: usize,
    /// Tables, tabs of the editor area.
    pages: Vec<DataView>,
    /// Diagrams, tabs of the editor area too (`db:<id>#diagram|<title>`).
    diagrams: Vec<Diagram>,
    /// The keyboard is in the editor area's page, not in the tool window.
    in_page: Option<u32>,
    dragged: u32,
    next: u32,
    exported: Option<PathBuf>,
    /// Client tools and script files, each a tab.
    pub runs: dumprun::Runs,
}

/// Whether an editor tab page is a table's.
pub fn is_page(page: &str) -> bool {
    page.starts_with("db:")
}

fn page_id(page: &str) -> Option<u32> {
    page.strip_prefix("db:")?.split(['|', '#']).next()?.parse().ok()
}

pub fn page_title(page: &str) -> String {
    page.split_once('|').map_or(page, |(_, t)| t).to_owned()
}

pub fn page_icon(page: &str) -> Icon {
    if page.split('|').next().is_some_and(|p| p.ends_with("#diagram")) { ic::SCHEMA } else { ic::TABLE }
}

/// Paints a table's editor tab.
pub fn paint_page(a: &mut App, page: &str, body: R) {
    let Some(id) = page_id(page) else { return };
    a.panel::<Output, _>(T, |o, a| {
        if a.focus == Focus::Editor {
            a.focus = Focus::Panel(T);
            o.in_page = Some(id);
        }
        let focused = a.focus == Focus::Panel(T) && o.in_page == Some(id);
        a.editor_rect = R::default();
        a.gfx.fill(body, a.theme.island);
        if let Some(v) = o.pages.iter_mut().find(|v| v.id == id) {
            v.paint(a, body, focused);
        } else if let Some(d) = o.diagram(id) {
            d.paint(a, body);
        }
    });
}

pub fn page_wheel(a: &mut App, x: f32, y: f32, lines: f32, horizontal: bool) {
    let Some(id) = a.agent_page().as_deref().and_then(page_id) else { return };
    a.panel::<Output, _>(T, |o, _| {
        if let Some(v) = o.view_mut(id) {
            v.wheel(x, y, lines, horizontal);
        } else if let Some(d) = o.diagram(id) {
            d.wheel(x, y, lines, horizontal);
        }
    });
}

/// An editor tab is about to close: `false` while the user is asked about unsubmitted changes.
pub fn closing(a: &mut App, i: usize) -> bool {
    let Some(id) = a.docs.get(i).and_then(|d| d.page.as_deref()).and_then(page_id) else { return sqlbar::closing(a, i) };
    let dirty = a.panel::<Output, _>(T, |o, _| {
        let dirty = o.pages.iter().any(|v| v.id == id && v.dirty());
        if !dirty {
            o.pages.retain(|v| v.id != id);
            o.diagrams.retain(|d| d.page != Some(id));
            o.in_page = o.in_page.filter(|p| *p != id);
        }
        dirty
    });
    if dirty != Some(true) {
        return true;
    }
    discard_dialog(a, move |a| {
        a.panel::<Output, _>(T, |o, _| o.pages.retain(|v| v.id != id));
        if let Some(i) = a.docs.iter().position(|d| d.page.as_deref().and_then(page_id) == Some(id)) {
            a.close_tab(i);
        }
    });
    false
}

/// Quitting or switching the project: shows the first table with unsubmitted changes and asks
/// about them. `true` keeps everything open.
pub fn unsubmitted(a: &mut App) -> bool {
    if sqlbar::uncommitted(a) {
        return true;
    }
    if !a.panels.contains_key(&T) {
        return false;
    }
    let ids = a.panel::<Output, _>(T, |o, _| o.pages.iter().filter(|v| v.dirty()).map(|v| v.id).collect::<Vec<_>>()).unwrap_or_default();
    let Some(i) = a.docs.iter().position(|d| d.page.as_deref().and_then(page_id).is_some_and(|p| ids.contains(&p))) else { return false };
    a.active = i;
    !closing(a, i)
}

/// Opens a table in an editor tab, or shows the tab it is open in.
pub fn open_table(a: &mut App, source: DataSource, schema: String, table: String) {
    a.panel::<Output, _>(T, |o, a| o.open(a, source, Goto { schema, table, filter: None }));
}

impl Output {
    /// Shows a table in its tab, with only the rows of `filter` when there is one.
    fn open(&mut self, a: &mut App, source: DataSource, to: Goto) {
        let origin = Origin::Table { schema: to.schema, table: to.table };
        let old = self.pages.iter_mut().find(|v| v.origin == origin && v.source.id == source.id);
        let id = match old {
            Some(v) => {
                if let Some(f) = to.filter {
                    v.show_only(a, f);
                }
                v.id
            }
            None => {
                let id = self.new_id();
                let mut v = DataView::new(a, id, source, origin);
                match to.filter {
                    Some(f) => v.show_only(a, f),
                    None => v.reload(a),
                }
                self.pages.push(v);
                id
            }
        };
        let title = self.view_mut(id).map(|v| format!("{} [{}]", v.title, v.source.name)).unwrap_or_default();
        show_page(a, id, "", &title);
    }

    /// Other rows of a table came from elsewhere: views without own changes read them.
    pub fn table_changed(&mut self, a: &mut App, source: &str, schema: &str, table: &str) {
        let origin = Origin::Table { schema: schema.into(), table: table.into() };
        for v in self.pages.iter_mut().filter(|v| v.origin == origin && v.source.id == source && !v.dirty()) {
            v.recount();
            v.reload(a);
        }
    }

    /// What a view asked for and only its owner can do.
    fn follow(&mut self, a: &mut App, id: u32) {
        let Some(v) = self.view_mut(id) else { return };
        if let Some(to) = v.take_goto() {
            let source = v.source.clone();
            self.open(a, source, to);
        }
    }

    fn turn_tab(&mut self, back: bool) {
        let n = self.results.len() + 1;
        self.runs.selected = None;
        self.tab = (self.tab + if back { n - 1 } else { 1 }) % n;
    }
}

/// Rows of a file for a table: the file dropped at a point of the Database tree or a table's view.
pub fn drop_file(a: &mut App, paths: &[PathBuf], x: f32, y: f32) -> bool {
    let [path] = paths else { return false };
    let known = path.extension().and_then(|e| e.to_str()).is_some_and(|e| ["csv", "tsv", "txt"].iter().any(|k| e.eq_ignore_ascii_case(k)));
    if !known || a.dialog.is_some() {
        return false;
    }
    let to = match a.hit_at(x, y) {
        Some(Hit::Panel(Tool::Database, id)) => a.panel::<super::Explorer, _>(Tool::Database, |e, _| e.table_at(id)).flatten(),
        Some(Hit::Panel(T, id)) if id >= IDS => a.panel::<Output, _>(T, |o, _| {
            let v = o.pages.iter().find(|v| v.id == id / IDS)?;
            let Origin::Table { schema, table } = &v.origin else { return None };
            Some((v.source.clone(), schema.clone(), table.clone()))
        }).flatten(),
        _ => None,
    };
    let Some((s, schema, table)) = to.filter(|t| importdlg::supported(&t.0)) else { return false };
    importdlg::open(a, s, schema, table, Some(path));
    true
}

/// Opens a diagram in an editor tab, or shows the tab that has it.
pub fn open_diagram(a: &mut App, want: diagram::Want) {
    let title = want.title.clone();
    let id = a.panel::<Output, _>(T, |o, a| {
        if let Some(d) = o.diagrams.iter().find(|d| d.want == want) {
            return d.page;
        }
        let id = o.new_id();
        o.diagrams.push(Diagram::new(a, want, Some(id)));
        Some(id)
    });
    if let Some(Some(id)) = id {
        show_page(a, id, "#diagram", &title);
    }
}

/// Shows the editor tab of a page, adding it next to the active one.
fn show_page(a: &mut App, id: u32, kind: &str, title: &str) {
    if let Some(i) = a.docs.iter().position(|d| d.page.as_deref().and_then(page_id) == Some(id)) {
        a.active = i;
    } else {
        let doc = crate::model::editor::Document::from_text(None, "");
        let lang = crate::model::highlight::languages().detect(std::path::Path::new("table.txt"), None);
        let hl = crate::model::highlight::Highlights::compute(&lang, &doc.rope, doc.version);
        let page = Some(format!("db:{id}{kind}|{title}"));
        let od = OpenDoc { tab: Default::default(), view: None, pinned: false, secondary: a.tab_group(), blame: None, lang_name: String::new(), comment: String::new(), lang, doc, hl, page };
        let at = if a.docs.is_empty() { 0 } else { a.active + 1 };
        a.docs.insert(at, od);
        a.active = at;
    }
    // Painting the page takes the keyboard.
    a.focus = Focus::Editor;
    a.refresh_title();
}

/// Tooltips of the views and the tool window.
pub fn tip(id: u32) -> Option<(String, &'static str)> {
    if id < IDS {
        return if id == STOP { Some("Stop") } else { dumprun::tip(id) }.map(|t| (t.to_owned(), ""));
    }
    diagram::tip(id % IDS).or_else(|| super::view::tip(id)).map(|(name, key)| (name.to_owned(), key))
}

/// The resize cursor over a column edge or the value panel's edge.
pub fn resizing(a: &mut App, id: u32, x: f32, y: f32) -> bool {
    a.panel::<Output, _>(T, |o, _| o.view_mut(id / IDS).is_some_and(|v| v.resizing_at(id, x, y))).unwrap_or(false)
}

impl Output {
    fn new_id(&mut self) -> u32 {
        self.next += 1;
        self.next
    }

    pub fn view_mut(&mut self, id: u32) -> Option<&mut DataView> {
        self.pages.iter_mut().chain(&mut self.results).find(|v| v.id == id)
    }

    fn diagram(&mut self, id: u32) -> Option<&mut Diagram> {
        self.diagrams.iter_mut().find(|d| d.page == Some(id))
    }

    /// The view with the keyboard.
    fn current(&mut self) -> Option<&mut DataView> {
        match self.in_page {
            Some(id) => self.view_mut(id),
            None if self.runs.selected.is_some() => None,
            None => self.tab.checked_sub(1).and_then(|i| self.results.get_mut(i)),
        }
    }

    pub fn line(&mut self, text: impl Into<String>, error: bool) {
        for l in text.into().lines() {
            self.log.push_back(Line { text: l.chars().take(2000).collect(), error });
        }
        while self.log.len() > LOG_LINES {
            self.log.pop_front();
        }
        self.follow = true;
    }

    /// The former results of a console make room for new ones.
    pub fn clear_console(&mut self, console: &Path) {
        self.results.retain(|v| v.pinned || v.console.as_deref() != Some(console));
        self.runs.selected = None;
        self.tab = 0;
        self.in_page = None;
    }

    pub fn ran(&mut self, a: &App, source: DataSource, console: PathBuf, origin: Origin, result: Result<QueryResult, String>) {
        let plan = if matches!(origin, Origin::Plan { .. }) { "EXPLAIN " } else { "" };
        self.line(format!("{}> {plan}{}", source.name, origin.sql().trim()), false);
        self.runs.selected = None;
        let r = match result {
            Ok(r) => r,
            Err(e) => {
                self.line(e, true);
                self.tab = 0;
                return;
            }
        };
        let took = super::sqltext::duration(r.elapsed_ms);
        if r.columns.is_empty() {
            self.line(
                match r.affected {
                    Some(n) => format!("{} affected in {took}", super::sqltext::rows_label(n as usize)),
                    None => format!("completed in {took}"),
                },
                false,
            );
            return;
        }
        let n = if r.has_more { format!("{}+ rows", r.rows.len()) } else { super::sqltext::rows_label(r.rows.len()) };
        self.line(format!("{n} retrieved in {took}"), false);
        let id = self.new_id();
        let mut v = DataView::new(a, id, source, origin);
        v.console = Some(console);
        v.show(r);
        self.results.push(v);
        if self.results.len() > MAX_TABS
            && let Some(i) = self.results[..self.results.len() - 1].iter().position(|v| !v.pinned).or((self.results.len() >= 100).then_some(0))
        {
            self.results.remove(i);
        }
        self.tab = self.results.len();
    }

    fn close(&mut self, i: usize) {
        if i < self.results.len() {
            self.results.remove(i);
            if self.tab > i {
                self.tab -= 1;
            }
        }
    }

    fn paint_tabs(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        let mut x = r.x + 6.0;
        a.gfx.clip(r);
        for i in 0..=self.results.len() {
            let result = i.checked_sub(1);
            let (icon, label) = match result {
                None => (ic::CONSOLE, "Output".to_owned()),
                Some(k) => (ic::TABLE, self.results[k].title.clone()),
            };
            let tw = a.gfx.measure(&label, Font::Ui13).min(200.0);
            let tr = R::new(x, r.y + 3.0, tw + 36.0 + if result.is_some() { 20.0 } else { 0.0 }, 26.0);
            let hit = Hit::Panel(T, TABS + i as u32);
            if i == self.tab && self.runs.selected.is_none() {
                a.gfx.fill_round(tr, 4.0, t.stripe_selected);
            } else if a.is_hover(hit) {
                a.gfx.fill_round(tr, 4.0, t.toolbar_hover);
            }
            a.gfx.icon(icon, t.dark, x + 8.0, tr.y + 5.0, 16.0);
            a.gfx.text(&label, R::new(x + 28.0, tr.y, tw + 2.0, 26.0), Font::Ui13, t.fg_strong, Align::Left);
            a.push_hit(tr, hit);
            if let Some(k) = result {
                let pinned = self.results[k].pinned;
                let close = Hit::Panel(T, if pinned { PIN } else { CLOSE } + k as u32);
                let cr = R::new(tr.r() - 21.0, tr.y + 5.0, 16.0, 16.0);
                if a.is_hover(close) {
                    a.gfx.fill_round(cr, 3.0, t.toolbar_hover);
                }
                a.gfx.icon(if pinned { icons::PIN } else { icons::CLOSE }, t.dark, cr.x + 1.0, cr.y + 1.0, 14.0);
                a.push_hit(cr, close);
            }
            x += tr.w + 4.0;
        }
        dumprun::paint_tabs(&self.runs, a, r, x);
        a.gfx.unclip();
        a.gfx.fill(R::new(r.x, r.b() - 1.0, r.w, 1.0), t.border);
    }

    fn paint_log(&mut self, a: &mut App, r: R) {
        let r = R::new(r.x + 10.0, r.y + 4.0, r.w - 12.0, (r.h - 6.0).max(0.0));
        let total = self.log.len() as f32 * LINE_H;
        let max = (total - r.h).max(0.0);
        self.log_scroll = if std::mem::take(&mut self.follow) { max } else { self.log_scroll.clamp(0.0, max) };
        a.push_hit(r, Hit::Panel(T, LOG));
        a.gfx.clip(r);
        let first = (self.log_scroll / LINE_H) as usize;
        for (i, l) in self.log.iter().enumerate().skip(first).take((r.h / LINE_H) as usize + 2) {
            let y = r.y + i as f32 * LINE_H - self.log_scroll;
            let c = if l.error { a.theme.danger } else { a.theme.fg_editor };
            a.gfx.text(&l.text, R::new(r.x, y, r.w - 12.0, LINE_H), Font::Code12, c, Align::Left);
        }
        a.gfx.unclip();
        a.ui_vscroll(r, total, self.log_scroll, None);
    }
}

impl Panel for Output {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn actions(&self, _: &App) -> Vec<(u32, Icon, &'static str)> {
        let mut v = vec![(CLEAR, icons::DELETE, "Clear All")];
        if sqlbar::running() || self.runs.running() {
            v.insert(0, (STOP, icons::STOP, "Stop"));
        }
        v
    }
    fn paint(&mut self, a: &mut App, _: Tool, b: R) {
        // Another tab in the editor area: the keyboard is in the tool window again.
        let page = a.agent_page().as_deref().and_then(page_id);
        if self.in_page.is_some() && self.in_page != page {
            self.in_page = None;
        }
        if self.log.is_empty() && self.results.is_empty() && self.runs.is_empty() {
            let text = if sqlbar::running() { "Executing…" } else { "Execute a statement of an SQL file with Ctrl+Enter" };
            return a.ui_empty(b, text, &[]);
        }
        self.tab = self.tab.min(self.results.len());
        self.paint_tabs(a, R::new(b.x, b.y, b.w, 32.0));
        let r = R::new(b.x, b.y + 32.0, b.w, (b.h - 32.0).max(0.0));
        if self.runs.selected.is_some() {
            return dumprun::paint(&mut self.runs, a, r);
        }
        let focused = a.focus == Focus::Panel(T) && self.in_page.is_none();
        match self.tab.checked_sub(1).and_then(|i| self.results.get_mut(i)) {
            Some(v) => v.paint(a, r, focused),
            None => self.paint_log(a, r),
        }
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        self.dragged = id / IDS;
        if id >= IDS {
            self.in_page = (self.pages.iter().any(|v| v.id == id / IDS) || self.diagram(id / IDS).is_some()).then_some(id / IDS);
            if let Some(v) = self.view_mut(id / IDS) {
                v.click(a, id, x, y, clicks);
            } else if let Some(d) = self.diagram(id / IDS) {
                d.click(a, id % IDS, x, y, clicks);
            }
            self.follow(a, id / IDS);
            return;
        }
        self.in_page = None;
        match id {
            _ if dumprun::IDS.contains(&id) => dumprun::act(self, a, id),
            CLOSE..CLOSE_OTHERS => self.close((id - CLOSE) as usize),
            TABS..CLOSE => (self.tab, self.runs.selected) = ((id - TABS) as usize, None),
            PIN..RENAME => self.action(a, id),
            _ => {}
        }
    }
    fn action(&mut self, a: &mut App, id: u32) {
        if sqlbar::chosen(a, id) {
            return;
        }
        match id {
            CLEAR => {
                self.log.clear();
                self.results.clear();
                self.runs.clear();
                self.tab = 0;
            }
            STOP => {
                sqlbar::cancel_all();
                self.runs.stop_all();
            }
            _ if dumprun::IDS.contains(&id) => dumprun::act(self, a, id),
            CLOSE_ALL => {
                self.results.clear();
                self.tab = 0;
            }
            OPEN_EXPORT => {
                if let Some(p) = self.exported.clone() {
                    // Opened after this call: the file may take the focus from this panel.
                    a.open_file(&p);
                }
            }
            CLOSE..CLOSE_OTHERS => self.close((id - CLOSE) as usize),
            CLOSE_UNPINNED => {
                self.results.retain(|v| v.pinned);
                self.tab = self.tab.min(self.results.len());
            }
            NEXT_TAB | PREVIOUS_TAB => self.turn_tab(id == PREVIOUS_TAB),
            PIN..RENAME => {
                if let Some(v) = self.results.get_mut((id - PIN) as usize) {
                    v.pinned = !v.pinned;
                }
            }
            RENAME..TABS_END => {
                let Some(v) = self.results.get((id - RENAME) as usize) else { return };
                let view = v.id;
                let rename = move |a: &mut App, name: String| {
                    a.panel::<Output, _>(T, |o, _| {
                        if let Some(v) = o.view_mut(view) {
                            v.title = name;
                        }
                    });
                };
                a.open_dialog(Box::new(crate::win::dialogs::InputDialog::new("Rename Tab", "Tab name:", &v.title, rename)));
            }
            CLOSE_OTHERS..PIN => {
                let i = (id - CLOSE_OTHERS) as usize;
                if i < self.results.len() {
                    let v = self.results.swap_remove(i);
                    self.results = vec![v];
                    self.tab = 1;
                }
            }
            _ => {
                if let Some(v) = self.view_mut(id / IDS) {
                    v.action(a, id);
                } else if let Some(d) = self.diagram(id / IDS) {
                    d.act(a, id % IDS);
                }
                self.follow(a, id / IDS);
            }
        }
    }
    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        if id >= IDS {
            self.in_page = (self.pages.iter().any(|v| v.id == id / IDS) || self.diagram(id / IDS).is_some()).then_some(id / IDS);
            if let Some(v) = self.view_mut(id / IDS) {
                v.context(a, id, x, y);
            } else if let Some(d) = self.diagram(id / IDS) {
                d.context(a, x, y);
            }
        } else if dumprun::IDS.contains(&id) {
            dumprun::context(self, a, id, x, y);
        } else if (TABS + 1..CLOSE_OTHERS).contains(&id) || (PIN..RENAME).contains(&id) {
            let i = if id >= PIN { id - PIN } else if id >= CLOSE { id - CLOSE } else { id - TABS - 1 };
            let pinned = |v: &DataView| v.pinned;
            let (some, all) = (self.results.iter().any(pinned), self.results.iter().all(pinned));
            let this = self.results.get(i as usize).is_some_and(pinned);
            let item = |label: &str, id: u32| MenuItem::new(label, Action::Panel(T, id));
            a.open_menu(
                vec![
                    item("Close", CLOSE + i),
                    item("Close Others", CLOSE_OTHERS + i).enabled(self.results.len() > 1),
                    item("Close All", CLOSE_ALL),
                    item("Close All but Pinned", CLOSE_UNPINNED).enabled(some && !all),
                    MenuItem::sep(),
                    item(if this { "Unpin Tab" } else { "Pin Tab" }, PIN + i).icon(icons::PIN),
                    item("Rename Tab…", RENAME + i),
                    MenuItem::sep(),
                    item("Select Next Tab", NEXT_TAB).key("Alt+Right"),
                    item("Select Previous Tab", PREVIOUS_TAB).key("Alt+Left"),
                ],
                x,
                y,
            );
        }
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        let id = self.dragged;
        if let Some(v) = self.view_mut(id) {
            v.drag(a, x, y);
        } else if let Some(d) = self.diagram(id) {
            d.dragged(x, y);
        }
    }
    fn release(&mut self, _: &mut App, _: f32, _: f32) {
        let id = self.dragged;
        if let Some(d) = self.diagram(id) {
            d.release();
        }
    }
    fn wheel(&mut self, _: &mut App, x: f32, y: f32, lines: f32) {
        if self.runs.selected.is_some() && self.in_page.is_none() {
            return dumprun::wheel(&mut self.runs, lines);
        }
        match self.tab.checked_sub(1).and_then(|i| self.results.get_mut(i)) {
            Some(v) if v.contains(x, y) => v.wheel(x, y, lines, false),
            Some(_) => {}
            None => self.log_scroll = (self.log_scroll + lines * LINE_H).max(0.0),
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        // Alt+Right / Alt+Left: the next / previous result tab.
        if self.in_page.is_none() && m.alt && !m.ctrl && !m.shift && matches!(vk, 0x25 | 0x27) && !self.results.is_empty() {
            self.turn_tab(vk == 0x25);
            return true;
        }
        if let Some(d) = self.in_page.and_then(|id| self.diagram(id)) {
            return d.key(a, vk, m);
        }
        self.current().is_some_and(|v| v.key(a, vk, m))
    }
    fn char(&mut self, a: &mut App, ch: char) -> bool {
        if let Some(d) = self.in_page.and_then(|id| self.diagram(id)) {
            return d.char(ch);
        }
        self.current().is_some_and(|v| v.char(a, ch))
    }
    fn text_cursor(&self, id: u32) -> bool {
        id >= IDS && DataView::text_cursor(id)
    }
    fn poll(&mut self, a: &mut App) {
        for d in &mut self.diagrams {
            d.poll(a);
        }
        let Some(e) = engine::running() else { return };
        for m in e.take(Inbox::Output) {
            let Ok(m) = m.downcast::<Msg>() else { continue };
            match *m {
                Msg::View(id, seq, r) => {
                    if let Some(v) = self.view_mut(id) {
                        v.reply(a, seq, r);
                    }
                }
                Msg::Tick(id, round) => {
                    // Only what is on the screen refreshes; `paint_page` starts the others again.
                    let shown = self.in_page == Some(id) || a.agent_page().as_deref().and_then(page_id) == Some(id);
                    let free = a.menu.is_none() && a.dialog.is_none();
                    if let Some(v) = self.view_mut(id) {
                        v.tick(a, round, shown && free);
                    }
                }
                Msg::Sql(e) => sqlbar::event(a, self, e),
                Msg::Tool(e) => dumprun::event(self, a, e),
                Msg::Clip(text) => {
                    sys::clipboard_set(a.hwnd, &text);
                    a.flash("Copied to the clipboard");
                }
                Msg::Exported(path, r) => {
                    if r.is_ok() {
                        self.exported = Some(path.clone());
                    }
                    exportdlg::finished(a, &path, r);
                }
            }
        }
    }
}

#[cfg(test)]
impl Output {
    pub fn shown_diagram(&mut self) -> &mut Diagram {
        self.diagrams.last_mut().expect("a diagram")
    }
    pub fn page_ids(&self) -> Vec<u32> {
        self.pages.iter().map(|v| v.id).collect()
    }
    pub fn result_ids(&self) -> Vec<u32> {
        self.results.iter().map(|v| v.id).collect()
    }
    pub fn log_text(&self) -> String {
        self.log.iter().map(|l| format!("{}{}\n", if l.error { "! " } else { "" }, l.text)).collect()
    }
    pub fn running(&self) -> bool {
        sqlbar::running()
    }
}
