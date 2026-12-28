//! The Database Output tool window (log and query results) and the table tabs of the editor area:
//! both hold [`DataView`]s, so one panel owns them all and gives each its own hit ids.

use super::engine::{self, Inbox, engine};
use super::view::{DataView, IDS, Origin, Reply, discard_dialog};
use super::{console, dbicons as ic, exportdlg};
use crate::icons::{self, Icon};
use crate::win::app::{App, Focus, Hit, OpenDoc, Tool};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::menu::{Action, MenuItem};
use crate::win::panel::Panel;
use crate::win::sys;
use ide_core::CancellationToken;
use ide_db::{DataSource, QueryResult};
use std::any::Any;
use std::collections::VecDeque;
use std::path::PathBuf;

const T: Tool = Tool::DatabaseOutput;
const CLEAR: u32 = 1;
const STOP: u32 = 2;
const LOG: u32 = 3;
pub const OPEN_EXPORT: u32 = 4;
const CLOSE_ALL: u32 = 5;
const TABS: u32 = 100;
const CLOSE: u32 = 300;
const CLOSE_OTHERS: u32 = 500;
/// At most this many result tabs; the oldest goes first.
const MAX_TABS: usize = 20;
const LOG_LINES: usize = 500;
const LINE_H: f32 = 18.0;

/// What background work reports to the panel.
pub enum Msg {
    View(u32, u64, Reply),
    /// A console statement finished: (console run, source, console, statement, limit, result).
    Ran { run: u64, source: DataSource, console: PathBuf, sql: String, result: Result<QueryResult, String> },
    RunDone(u64),
    Clip(String),
    Exported(PathBuf, Result<usize, String>),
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
    /// The keyboard is in the editor area's page, not in the tool window.
    in_page: Option<u32>,
    dragged: u32,
    next: u32,
    run: Option<(u64, CancellationToken)>,
    runs: u64,
    exported: Option<PathBuf>,
}

/// Whether an editor tab page is a table's.
pub fn is_page(page: &str) -> bool {
    page.starts_with("db:")
}

fn page_id(page: &str) -> Option<u32> {
    page.strip_prefix("db:")?.split('|').next()?.parse().ok()
}

pub fn page_title(page: &str) -> String {
    page.split_once('|').map_or(page, |(_, t)| t).to_owned()
}

pub fn page_icon() -> Icon {
    ic::TABLE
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
        }
    });
}

pub fn page_wheel(a: &mut App, x: f32, y: f32, lines: f32, horizontal: bool) {
    let Some(id) = a.agent_page().as_deref().and_then(page_id) else { return };
    a.panel::<Output, _>(T, |o, _| {
        if let Some(v) = o.view_mut(id) {
            v.wheel(x, y, lines, horizontal);
        }
    });
}

/// An editor tab is about to close: `false` while the user is asked about unsubmitted changes.
pub fn closing(a: &mut App, i: usize) -> bool {
    let Some(id) = a.docs.get(i).and_then(|d| d.page.as_deref()).and_then(page_id) else { return true };
    let dirty = a.panel::<Output, _>(T, |o, _| {
        let dirty = o.pages.iter().any(|v| v.id == id && v.dirty());
        if !dirty {
            o.pages.retain(|v| v.id != id);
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
    let origin = Origin::Table { schema, table };
    let id = a.panel::<Output, _>(T, |o, a| {
        if let Some(v) = o.pages.iter().find(|v| v.origin == origin && v.source.id == source.id) {
            return v.id;
        }
        let id = o.new_id();
        let mut v = DataView::new(a, id, source, origin);
        v.reload(a);
        o.pages.push(v);
        id
    });
    let Some(id) = id else { return };
    if let Some(i) = a.docs.iter().position(|d| d.page.as_deref().and_then(page_id) == Some(id)) {
        a.active = i;
    } else {
        let title = a.panel::<Output, _>(T, |o, _| o.view_mut(id).map(|v| format!("{} [{}]", v.title, v.source.name))).flatten();
        let doc = crate::model::editor::Document::from_text(None, "");
        let lang = crate::model::highlight::languages().detect(std::path::Path::new("table.txt"), None);
        let hl = crate::model::highlight::Highlights::compute(&lang, &doc.rope, doc.version);
        let page = Some(format!("db:{id}|{}", title.unwrap_or_default()));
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
        return (id == STOP).then(|| ("Stop".to_owned(), ""));
    }
    super::view::tip(id).map(|(name, key)| (name.to_owned(), key))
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

    /// The view with the keyboard.
    fn current(&mut self) -> Option<&mut DataView> {
        match self.in_page {
            Some(id) => self.view_mut(id),
            None => self.tab.checked_sub(1).and_then(|i| self.results.get_mut(i)),
        }
    }

    fn line(&mut self, text: impl Into<String>, error: bool) {
        for l in text.into().lines() {
            self.log.push_back(Line { text: l.chars().take(2000).collect(), error });
        }
        while self.log.len() > LOG_LINES {
            self.log.pop_front();
        }
        self.follow = true;
    }

    /// Runs statements of a console one after the other, stopping at the first error.
    pub fn execute(&mut self, a: &App, source: DataSource, console: PathBuf, statements: Vec<String>) {
        if let Some((_, c)) = self.run.take() {
            c.cancel();
        }
        self.runs += 1;
        let (run, cancel) = (self.runs, CancellationToken::new());
        self.run = Some((run, cancel.clone()));
        // The console's former results make room for the new ones.
        self.results.retain(|v| v.console.as_ref() != Some(&console));
        self.tab = 0;
        self.in_page = None;
        let eng = engine(a.notify());
        let db = eng.db(a.project.as_deref());
        let limit = DataView::new(a, 0, source.clone(), Origin::Query { sql: String::new() }).limit() as usize;
        eng.run(Inbox::Output, async move {
            for sql in statements {
                let result = db.execute(&source.id, &sql, limit, &cancel).await.map_err(engine::msg);
                let failed = result.is_err();
                eng.post(Inbox::Output, Msg::Ran { run, source: source.clone(), console: console.clone(), sql, result });
                if failed {
                    break;
                }
            }
            Msg::RunDone(run)
        });
    }

    fn ran(&mut self, a: &App, source: DataSource, console: PathBuf, sql: String, result: Result<QueryResult, String>) {
        self.line(format!("{}> {}", source.name, sql.trim()), false);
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
        let mut v = DataView::new(a, id, source, Origin::Query { sql });
        v.console = Some(console);
        v.show(r);
        self.results.push(v);
        if self.results.len() > MAX_TABS {
            self.results.remove(0);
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
            if i == self.tab {
                a.gfx.fill_round(tr, 4.0, t.stripe_selected);
            } else if a.is_hover(hit) {
                a.gfx.fill_round(tr, 4.0, t.toolbar_hover);
            }
            a.gfx.icon(icon, t.dark, x + 8.0, tr.y + 5.0, 16.0);
            a.gfx.text(&label, R::new(x + 28.0, tr.y, tw + 2.0, 26.0), Font::Ui13, t.fg_strong, Align::Left);
            a.push_hit(tr, hit);
            if let Some(k) = result {
                let close = Hit::Panel(T, CLOSE + k as u32);
                let cr = R::new(tr.r() - 21.0, tr.y + 5.0, 16.0, 16.0);
                if a.is_hover(close) {
                    a.gfx.fill_round(cr, 3.0, t.toolbar_hover);
                }
                a.gfx.icon(icons::CLOSE, t.dark, cr.x + 1.0, cr.y + 1.0, 14.0);
                a.push_hit(cr, close);
            }
            x += tr.w + 4.0;
        }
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
        if self.run.is_some() {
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
        if self.log.is_empty() && self.results.is_empty() {
            let text = if self.run.is_some() { "Executing…" } else { "Execute a statement in a query console with Ctrl+Enter" };
            return a.ui_empty(b, text, &[]);
        }
        self.tab = self.tab.min(self.results.len());
        self.paint_tabs(a, R::new(b.x, b.y, b.w, 32.0));
        let r = R::new(b.x, b.y + 32.0, b.w, (b.h - 32.0).max(0.0));
        let focused = a.focus == Focus::Panel(T) && self.in_page.is_none();
        match self.tab.checked_sub(1).and_then(|i| self.results.get_mut(i)) {
            Some(v) => v.paint(a, r, focused),
            None => self.paint_log(a, r),
        }
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        self.dragged = id / IDS;
        if id >= IDS {
            self.in_page = self.pages.iter().any(|v| v.id == id / IDS).then_some(id / IDS);
            if let Some(v) = self.view_mut(id / IDS) {
                v.click(a, id, x, y, clicks);
            }
            return;
        }
        self.in_page = None;
        match id {
            CLOSE..CLOSE_OTHERS => self.close((id - CLOSE) as usize),
            TABS..CLOSE => self.tab = (id - TABS) as usize,
            _ => {}
        }
    }
    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            CLEAR => {
                self.log.clear();
                self.results.clear();
                self.tab = 0;
            }
            STOP => {
                if let Some((_, c)) = &self.run {
                    c.cancel();
                }
            }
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
            CLOSE_OTHERS..IDS => {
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
                }
            }
        }
    }
    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        if id >= IDS {
            self.in_page = self.pages.iter().any(|v| v.id == id / IDS).then_some(id / IDS);
            if let Some(v) = self.view_mut(id / IDS) {
                v.context(a, id, x, y);
            }
        } else if (TABS + 1..CLOSE_OTHERS).contains(&id) {
            let i = if id >= CLOSE { id - CLOSE } else { id - TABS - 1 };
            let item = |label: &str, id: u32| MenuItem::new(label, Action::Panel(T, id));
            a.open_menu(
                vec![
                    item("Close", CLOSE + i),
                    item("Close Others", CLOSE_OTHERS + i).enabled(self.results.len() > 1),
                    item("Close All", CLOSE_ALL),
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
        }
    }
    fn wheel(&mut self, _: &mut App, x: f32, y: f32, lines: f32) {
        match self.tab.checked_sub(1).and_then(|i| self.results.get_mut(i)) {
            Some(v) if v.contains(x, y) => v.wheel(x, y, lines, false),
            Some(_) => {}
            None => self.log_scroll = (self.log_scroll + lines * LINE_H).max(0.0),
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        // Alt+Right / Alt+Left: the next / previous result tab.
        if self.in_page.is_none() && m.alt && !m.ctrl && !m.shift && matches!(vk, 0x25 | 0x27) && !self.results.is_empty() {
            let n = self.results.len() + 1;
            self.tab = (self.tab + if vk == 0x27 { 1 } else { n - 1 }) % n;
            return true;
        }
        self.current().is_some_and(|v| v.key(a, vk, m))
    }
    fn char(&mut self, a: &mut App, ch: char) -> bool {
        self.current().is_some_and(|v| v.char(a, ch))
    }
    fn text_cursor(&self, id: u32) -> bool {
        id >= IDS && DataView::text_cursor(id)
    }
    fn poll(&mut self, a: &mut App) {
        let Some(e) = engine::running() else { return };
        for m in e.take(Inbox::Output) {
            let Ok(m) = m.downcast::<Msg>() else { continue };
            match *m {
                Msg::View(id, seq, r) => {
                    if let Some(v) = self.view_mut(id) {
                        v.reply(a, seq, r);
                    }
                }
                Msg::Ran { run, source, console, sql, result } => {
                    if self.run.as_ref().is_some_and(|(r, _)| *r == run) {
                        self.ran(a, source, console, sql, result);
                    }
                }
                Msg::RunDone(run) => {
                    if self.run.as_ref().is_some_and(|(r, _)| *r == run) {
                        self.run = None;
                    }
                }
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

/// Ctrl+Enter in a query console: runs the statement at the caret or the selected ones.
pub fn run_console(a: &mut App) -> bool {
    let Some((source, path, statements)) = console::to_run(a) else { return false };
    if statements.is_empty() {
        a.flash("Nothing to run: put the caret in a statement");
        return true;
    }
    let focus = a.focus;
    a.show_tool(T);
    a.focus = focus;
    a.panel::<Output, _>(T, |o, a| o.execute(a, source, path, statements));
    true
}

#[cfg(test)]
impl Output {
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
        self.run.is_some()
    }
}
