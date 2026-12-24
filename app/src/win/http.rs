//! The HTTP client: runs requests of `.http` / `.rest` files and shows the responses with their
//! history (OpenIDEA's http-client).

use super::app::{App, Focus, Hit, Tool};
use super::console_view::ServiceLog;
use super::dialogs::ConfirmDialog;
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::menu::{Action, MenuItem};
use super::panel::Panel;
use super::panels::services::{SPLIT, console_in};
use crate::icons::{self, Icon};
use crate::theme::Theme;
use ide_core::CancellationToken;
use ide_http::{GlobalsDelta, History, HistoryEntry, HttpExchange, HttpRequestBlock, RunInput};
use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub mod format;
#[cfg(test)]
mod tests;

const T: Tool = Tool::HttpClient;
const RUN_ALL: u32 = 1;
const STOP: u32 = 2;
const ENV: u32 = 3;
const CURL: u32 = 4;
const RELOAD: u32 = 5;
const CLEAR: u32 = 6;
const RAW: u32 = 7;
const FIND: u32 = 8;
const WRAP: u32 = 9;
const COPY_BODY: u32 = 10;
const COPY_URL: u32 = 11;
const COPY_CURL: u32 = 12;
const OPEN_FILE: u32 = 13;
const NO_ENV: u32 = 14;
const PUBLIC: u32 = 15;
const PRIVATE: u32 = 16;
const LIST: u32 = 17;
const BODY: u32 = 18;
const OPEN_ENV: u32 = 19;
const TAB: u32 = 100;
const ENVS: u32 = 200;
const ROW: u32 = 10_000;
const ROW_H: f32 = 24.0;
const BAR_H: f32 = 30.0;

pub fn create(tool: Tool) -> Option<Box<dyn Panel>> {
    (tool == T).then(|| Box::new(HttpClient::default()) as Box<dyn Panel>)
}

pub fn is_http(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("http") || e.eq_ignore_ascii_case("rest"))
}

pub fn label(r: &HttpRequestBlock) -> String {
    r.name.clone().unwrap_or_else(|| format!("{} {}", r.method, r.url))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    Response,
    Headers,
    Request,
    Tests,
}
const TABS: [Tab; 4] = [Tab::Response, Tab::Headers, Tab::Request, Tab::Tests];

enum Msg {
    Started(String),
    Done(Result<Box<HttpExchange>, String>, GlobalsDelta),
    /// The run (all of its requests) is over.
    End,
    History(Vec<HistoryEntry>),
    Loaded(String, Result<Box<HttpExchange>, String>),
    Text(Key, ServiceLog),
}

/// What the console on the right was made from: exchange, tab, raw, dark theme.
type Key = (String, Tab, bool, bool);

struct HttpClient {
    history: Vec<HistoryEntry>,
    listed: bool,
    sel: Option<String>,
    shown: Option<Arc<HttpExchange>>,
    /// Failures without an exchange (a missing variable or file).
    error: Option<String>,
    tab: Tab,
    raw: bool,
    text: Option<(Key, Option<ServiceLog>)>,
    globals: HashMap<String, String>,
    cancel: Option<CancellationToken>,
    pending: Option<String>,
    loading: bool,
    scroll: f32,
    split: f32,
    list: R,
    area: R,
    envs: Vec<String>,
    dragging: bool,
    /// Left edge and width of the last painted body.
    drag_from: (f32, f32),
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

impl Default for HttpClient {
    fn default() -> Self {
        let (tx, rx) = channel();
        let split = crate::state::get("http.split").and_then(|s| s.parse().ok()).unwrap_or(0.32);
        Self { history: vec![], listed: false, sel: None, shown: None, error: None, tab: Tab::Response, raw: false, text: None, globals: HashMap::new(), cancel: None, pending: None, loading: false, scroll: 0.0, split, list: R::default(), area: R::default(), envs: vec![], dragging: false, drag_from: (0.0, 0.0), tx, rx }
    }
}

impl Drop for HttpClient {
    fn drop(&mut self) {
        if let Some(c) = &self.cancel {
            c.cancel();
        }
    }
}

/// Where a project's history is kept.
fn history(project: Option<&Path>) -> History {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    project.map(|p| p.to_string_lossy().to_lowercase()).hash(&mut h);
    History::new(crate::state::data_dir().unwrap_or_else(std::env::temp_dir).join("http").join(format!("{:016x}", h.finish())))
}

fn env_key(p: &Path) -> String {
    format!("http.env:{}", p.to_string_lossy())
}

/// The active `.http` file, its text and the line of the caret.
fn active(a: &App) -> Option<(PathBuf, String, u32)> {
    let d = &a.doc()?.doc;
    let p = d.path.clone().filter(|p| is_http(p))?;
    Some((p, d.rope.to_string(), d.rope.char_to_line(d.caret.min(d.rope.len_chars())) as u32))
}

/// The request the caret is in: its block starts at the `###` line above it.
fn request_at(text: &str, line: u32) -> Option<HttpRequestBlock> {
    ide_http::parse::requests(text).into_iter().rev().find(|r| r.start_line.saturating_sub(1) <= line && line <= r.end_line)
}

pub fn run_at_caret(a: &mut App) -> bool {
    let Some((_, text, line)) = active(a) else { return false };
    match request_at(&text, line) {
        Some(r) => run_index(a, r.index),
        None => a.flash("No HTTP request at the caret"),
    }
    true
}

pub fn run_index(a: &mut App, index: u32) {
    if let Some((path, text, _)) = active(a) {
        start(a, path, text, Some(index));
    }
}

fn start(a: &mut App, path: PathBuf, text: String, index: Option<u32>) {
    let focus = a.focus;
    let queue: Vec<HttpRequestBlock> = ide_http::parse::requests(&text).into_iter().filter(|r| index.is_none_or(|i| r.index == i)).collect();
    if queue.is_empty() {
        return a.flash("No HTTP requests in this file");
    }
    if a.panel::<HttpClient, _>(T, |p, _| p.cancel.is_some()) == Some(true) {
        return a.flash("A request is already running");
    }
    a.show_tool(T);
    // The response opens beside the file being edited.
    a.focus = focus;
    a.panel::<HttpClient, _>(T, |p, a| p.start(a, path, text, queue));
}

pub fn supports(a: &App, c: &str) -> Option<bool> {
    matches!(c, "http.runRequest" | "http.runAll" | "http.copyAsCurl" | "http.addPublicEnvironment" | "http.addPrivateEnvironment")
        .then(|| a.doc().and_then(|d| d.doc.path.as_deref()).is_some_and(is_http))
}

pub fn command(a: &mut App, c: &str) -> bool {
    if !c.starts_with("http.") || supports(a, c).is_none() {
        return false;
    }
    let Some((path, text, _)) = active(a) else {
        a.flash("Open an .http file first");
        return true;
    };
    match c {
        "http.runRequest" => { run_at_caret(a); }
        "http.runAll" => start(a, path, text, None),
        "http.copyAsCurl" => {
            let globals = a.panel::<HttpClient, _>(T, |p, _| p.globals.clone()).unwrap_or_default();
            copy_curl(a, &globals);
        }
        _ => add_environment(a, &path, c == "http.addPrivateEnvironment"),
    }
    true
}

fn copy_curl(a: &mut App, globals: &HashMap<String, String>) {
    let Some((path, text, line)) = active(a) else { return };
    let Some(r) = request_at(&text, line) else { return a.flash("No HTTP request at the caret") };
    let (root, env) = (a.project.clone(), crate::state::get(&env_key(&path)));
    match ide_http::curl(&RunInput { text: &text, index: r.index, file: Some(&path), root: root.as_deref(), env: env.as_deref() }, globals) {
        Ok(s) => {
            super::sys::clipboard_set(a.hwnd, &s);
            a.flash("cURL command copied");
        }
        Err(e) => a.notice("Cannot convert to cURL", e.message, 2, vec![]),
    }
}

fn add_environment(a: &mut App, path: &Path, private: bool) {
    match ide_http::env::environment_file(path, a.project.as_deref(), private) {
        Ok(p) => {
            a.reload_tree_files();
            a.refresh_tree_keep();
            a.open_file(&p);
        }
        Err(e) => a.notice("Cannot create the environment file", e.message, 2, vec![]),
    }
}

pub fn tip(id: u32) -> Option<(String, &'static str)> {
    let (l, k) = match id {
        RUN_ALL => ("Run All Requests in File", ""),
        STOP => ("Stop Request", ""),
        ENV => ("Environment the requests run in", ""),
        OPEN_ENV => ("Add Environment File", ""),
        CURL => ("Convert to cURL and Copy", ""),
        RELOAD => ("Reload History", ""),
        CLEAR => ("Clear History", ""),
        RAW => ("Show Raw / Formatted", ""),
        FIND => ("Find", "Ctrl+F"),
        WRAP => ("Soft-Wrap", ""),
        COPY_BODY => ("Copy Response Body", ""),
        _ => return None,
    };
    Some((l.into(), k))
}

/// The bar above an HTTP file. Returns the room left for the text.
pub fn toolbar(a: &mut App, body: R, secondary: bool) -> R {
    let Some(path) = a.doc().and_then(|d| d.doc.path.clone()).filter(|p| !secondary && is_http(p)) else { return body };
    if body.h < 120.0 || body.w < 160.0 {
        return body;
    }
    let t = a.theme;
    let running = a.panels.get_mut(&T).and_then(|p| p.as_any().downcast_mut::<HttpClient>()).is_some_and(|p| p.cancel.is_some());
    let y = body.y + 2.0;
    let hit = |id| Hit::Panel(T, id);
    let mut x = a.tool_button(body.x + 6.0, y, hit(RUN_ALL), icons::RUN_ALL, !running, false);
    x = a.tool_button(x, y, hit(STOP), icons::STOP, running, false);
    x = a.tool_rule(x, y);
    let label = "Run with:";
    let w = a.gfx.measure(label, Font::Ui13);
    if x + w + 170.0 < body.r() {
        a.gfx.text(label, R::new(x + 2.0, y, w + 4.0, 26.0), Font::Ui13, t.fg_secondary, Align::Left);
        x += w + 10.0;
    }
    let env = crate::state::get(&env_key(&path)).unwrap_or_else(|| "No Environment".into());
    let cw = (a.gfx.measure(&env, Font::Ui13) + 40.0).clamp(140.0, 260.0).min((body.r() - x - 8.0).max(60.0));
    a.ui_combo(R::new(x, y + 1.0, cw, 24.0), &env, hit(ENV));
    x += cw + 6.0;
    if x + 60.0 < body.r() {
        x = a.tool_button(x, y, hit(OPEN_ENV), icons::ADD, true, false);
        a.tool_button(x, y, hit(CURL), icons::COPY, true, false);
    }
    a.gfx.fill(R::new(body.x, body.y + BAR_H - 1.0, body.w, 1.0), t.border);
    let rest = R::new(body.x, body.y + BAR_H, body.w, body.h - BAR_H);
    a.editor_rect = rest;
    rest
}

/// The tool window left the screen: the response is read again from the history when it returns.
pub fn hidden(p: &mut dyn Panel) {
    if let Some(p) = p.as_any().downcast_mut::<HttpClient>() {
        p.shown = None;
        p.text = None;
    }
}

fn console(x: &HttpExchange, tab: Tab, raw: bool, theme: &Theme) -> ServiceLog {
    use format::{blank, code, colored};
    let headers = |c: &mut crate::model::run::Console, h: &[(String, String)]| {
        for (k, v) in h {
            colored(c, &format!("{k}: {v}"), k.len(), theme.syntax(ide_language::SyntaxHighlightKind::Property));
        }
    };
    ServiceLog::Live(match tab {
        Tab::Response => match x.response.as_ref() {
            Some(r) => match &r.body {
                Some(b) if !b.is_empty() => {
                    let (text, ext) = format::body(b, r.content_type.as_deref().unwrap_or(""), raw);
                    let c = code(&text, ext, theme);
                    if r.truncated {
                        c.lock().push(crate::model::run::Stream::System, "The response is longer; only its first part is shown.".into());
                    }
                    c
                }
                other => {
                    let c = blank();
                    let what = if other.is_none() && r.size > 0.0 { format!("Binary response, {}", format::size(r.size)) } else { "The response has no body".into() };
                    c.lock().push(crate::model::run::Stream::System, what);
                    c
                }
            },
            None => {
                let c = blank();
                for l in x.entry.error.as_deref().unwrap_or("No response").lines() {
                    c.lock().push(crate::model::run::Stream::Err, l.into());
                }
                c
            }
        },
        Tab::Headers => {
            let c = blank();
            headers(&mut c.lock(), x.response.as_ref().map_or(&[], |r| &r.headers));
            c
        }
        Tab::Request => {
            let q = &x.request;
            let text = q.body.as_ref().map(|b| b.display()).unwrap_or_default();
            let ct = q.headers.iter().find(|h| h.0.eq_ignore_ascii_case("content-type")).map_or("", |h| &h.1);
            let (text, ext) = format::body(&text, ct, raw);
            let c = blank();
            {
                let mut c = c.lock();
                colored(&mut c, &format!("{} {}", q.method, q.url), q.method.len(), theme.syntax(ide_language::SyntaxHighlightKind::Keyword));
                headers(&mut c, &q.headers);
                if !text.is_empty() {
                    colored(&mut c, "", 0, 0);
                    let b = code(&text, ext, theme);
                    let mut b = b.lock();
                    let first = b.line_id(0);
                    for (i, (s, l)) in std::mem::take(&mut b.lines).into_iter().enumerate() {
                        c.push(s, l);
                        if let Some(sp) = b.colors.remove(&(first + i)) {
                            let id = c.pushed - 1;
                            c.colors.insert(id, sp);
                        }
                    }
                }
            }
            c
        }
        Tab::Tests => {
            let c = blank();
            {
                let mut c = c.lock();
                if let Some(s) = &x.script {
                    for t in &s.tests {
                        let head = if t.passed { "Passed" } else { "Failed" };
                        colored(&mut c, &format!("{head}  {}", t.name), head.len(), if t.passed { theme.success } else { theme.danger });
                        for l in t.message.iter().flat_map(|m| m.lines()) {
                            c.push(crate::model::run::Stream::System, format!("        {l}"));
                        }
                    }
                    if let Some(e) = &s.error {
                        for l in e.lines() {
                            c.push(crate::model::run::Stream::Err, l.into());
                        }
                    }
                    if !s.logs.is_empty() && !c.lines.is_empty() {
                        c.push(crate::model::run::Stream::Out, String::new());
                    }
                    for l in s.logs.iter().flat_map(|l| l.lines()) {
                        c.push(crate::model::run::Stream::Out, l.into());
                    }
                }
                if c.lines.is_empty() {
                    c.push(crate::model::run::Stream::System, "The request has no response handler".into());
                }
            }
            c
        }
    })
}

impl HttpClient {
    fn start(&mut self, a: &mut App, path: PathBuf, text: String, queue: Vec<HttpRequestBlock>) {
        let cancel = CancellationToken::new();
        self.cancel = Some(cancel.clone());
        self.error = None;
        self.pending = Some(label(&queue[0]));
        let (tx, notify, root) = (self.tx.clone(), a.notify(), a.project.clone());
        let mut globals = self.globals.clone();
        let env = crate::state::get(&env_key(&path));
        let store = history(root.as_deref());
        std::thread::spawn(move || {
            let send = |m| {
                let _ = tx.send(m);
                notify();
            };
            match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Err(e) => send(Msg::Done(Err(e.to_string()), GlobalsDelta::default())),
                Ok(rt) => for r in &queue {
                    if cancel.is_cancelled() {
                        break;
                    }
                    send(Msg::Started(label(r)));
                    let input = RunInput { text: &text, index: r.index, file: Some(&path), root: root.as_deref(), env: env.as_deref() };
                    match rt.block_on(ide_http::run(input, &globals, &cancel)) {
                        Ok((x, delta)) => {
                            delta.apply(&mut globals);
                            let _ = store.add(&x);
                            send(Msg::Done(Ok(Box::new(x)), delta));
                        }
                        Err(e) => {
                            let stop = cancel.is_cancelled();
                            send(Msg::Done(Err(if stop { "Request stopped".into() } else { format!("{}: {}", label(r), e.message) }), GlobalsDelta::default()));
                        }
                    }
                },
            }
            send(Msg::End);
        });
    }

    fn reload(&mut self, a: &App) {
        self.listed = true;
        let (tx, notify, root) = (self.tx.clone(), a.notify(), a.project.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::History(history(root.as_deref()).list()));
            notify();
        });
    }

    fn select(&mut self, a: &App, id: String) {
        if self.sel.as_ref() == Some(&id) && self.shown.is_some() {
            return;
        }
        self.sel = Some(id);
        self.shown = None;
        self.error = None;
        self.load(a);
    }

    /// Reads the selected exchange from the history.
    fn load(&mut self, a: &App) {
        let Some(id) = self.sel.clone() else { return };
        self.loading = true;
        let (tx, notify, root) = (self.tx.clone(), a.notify(), a.project.clone());
        std::thread::spawn(move || {
            let r = history(root.as_deref()).get(&id).map(Box::new).map_err(|e| e.message);
            let _ = tx.send(Msg::Loaded(id, r));
            notify();
        });
    }

    fn entry(&self) -> Option<&HistoryEntry> {
        self.history.iter().find(|e| Some(&e.id) == self.sel.as_ref())
    }

    /// The text of the open tab, made in the background when it changed.
    fn log(&mut self, a: &App) -> Option<ServiceLog> {
        let x = self.shown.clone()?;
        let key = (x.entry.id.clone(), self.tab, self.raw, a.theme.dark);
        if self.text.as_ref().is_none_or(|t| t.0 != key) {
            self.text = Some((key.clone(), None));
            let (tx, notify, theme) = (self.tx.clone(), a.notify(), a.theme);
            std::thread::spawn(move || {
                let c = console(&x, key.1, key.2, &theme);
                let _ = tx.send(Msg::Text(key, c));
                notify();
            });
        }
        self.text.as_ref().and_then(|t| t.1.clone())
    }

    fn paint_list(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        self.list = r;
        a.push_hit(r, Hit::Panel(T, LIST));
        if self.history.is_empty() {
            a.ui_empty(r, "No requests yet", &[]);
            return;
        }
        let total = self.history.len() as f32 * ROW_H + 4.0;
        self.scroll = self.scroll.clamp(0.0, (total - r.h).max(0.0));
        a.gfx.clip(r);
        let first = (self.scroll / ROW_H) as usize;
        let focused = a.focus == Focus::Panel(T);
        for i in first..(first + (r.h / ROW_H) as usize + 2).min(self.history.len()) {
            let e = &self.history[i];
            let row = R::new(r.x + 4.0, r.y + 2.0 + i as f32 * ROW_H - self.scroll, r.w - 8.0, ROW_H);
            a.ui_row_bg(row, Some(&e.id) == self.sel.as_ref(), focused, Hit::Panel(T, ROW + i as u32));
            let (code, color) = match e.status {
                Some(s) => (s.to_string(), status_color(s, &t)),
                None => ("ERR".into(), t.danger),
            };
            a.gfx.text(&code, R::new(row.x + 8.0, row.y, 32.0, ROW_H), Font::Ui13, color, Align::Left);
            a.gfx.text(&e.method, R::new(row.x + 42.0, row.y, 56.0, ROW_H), Font::Ui13, t.fg_muted, Align::Left);
            let at = clock(e.time_ms);
            let w = a.gfx.measure(&at, Font::Ui12);
            let right = if row.w > 220.0 {
                a.gfx.text(&at, R::new(row.r() - w - 10.0, row.y, w + 2.0, ROW_H), Font::Ui12, t.fg_muted, Align::Left);
                row.r() - w - 16.0
            } else { row.r() - 6.0 };
            a.gfx.text(e.name.as_deref().unwrap_or(&e.url), R::new(row.x + 100.0, row.y, (right - row.x - 100.0).max(0.0), ROW_H), Font::Ui13, t.fg_strong, Align::Left);
        }
        a.gfx.unclip();
        a.ui_vscroll(r, total, self.scroll, None);
    }

    fn paint_response(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        let mut y = r.y;
        if let Some(p) = &self.pending {
            a.gfx.text(&format!("Sending {p}\u{2026}"), R::new(r.x + 12.0, y, (r.w - 130.0).max(0.0), 28.0), Font::Ui13, t.fg_muted, Align::Left);
            let w = a.button_w("Stop Request");
            a.ui_button(R::new(r.r() - w - 8.0, y + 2.0, w, 24.0), "Stop Request", false, true, Hit::Panel(T, STOP));
            y += 30.0;
        }
        if let Some(e) = &self.error {
            a.gfx.paragraph(e, R::new(r.x + 12.0, y + 6.0, r.w - 24.0, r.b() - y - 6.0), Font::Ui13, t.danger);
            return;
        }
        let rest = R::new(r.x, y, r.w, r.b() - y);
        let Some(x) = self.shown.clone() else {
            if self.sel.is_some() && !self.loading {
                self.load(a);
            }
            if self.sel.is_none() && self.pending.is_none() {
                a.ui_empty(rest, "No response selected", &[]);
            }
            return;
        };
        // Status line: status, version, time, size, request.
        let mut parts: Vec<(String, u32, Font)> = Vec::new();
        match &x.response {
            Some(s) => {
                parts.push((format!("{} {}", s.status, s.status_text).trim().to_owned(), status_color(s.status, &t), Font::Ui13Bold));
                parts.push((s.version.clone(), t.fg_muted, Font::Ui13));
                parts.push((format::time(s.total_ms), t.fg_secondary, Font::Ui13));
                parts.push((format::size(s.size), t.fg_secondary, Font::Ui13));
            }
            None => parts.push(("Request failed".into(), t.danger, Font::Ui13Bold)),
        }
        parts.push((format!("{} {}", x.request.method, x.request.url), t.fg_muted, Font::Ui13));
        let mut px = r.x + 12.0;
        for (s, c, f) in &parts {
            let w = a.gfx.measure(s, *f);
            let room = r.r() - 8.0 - px;
            if room < 20.0 { break }
            a.gfx.text(s, R::new(px, y, (w + 2.0).min(room), 28.0), *f, *c, Align::Left);
            px += w + 16.0;
        }
        y += 28.0;
        for h in x.response.iter().flat_map(|s| &s.redirects).take(3) {
            a.gfx.text(&format!("{} {} \u{2192} {}", h.status, h.status_text, h.location), R::new(r.x + 12.0, y, r.w - 20.0, 20.0), Font::Ui12, t.fg_muted, Align::Left);
            y += 20.0;
        }
        let tests = x.script.as_ref().map(|s| (s.tests.iter().filter(|t| t.passed).count(), s.tests.len())).filter(|t| t.1 > 0);
        let mut tx = r.x + 8.0;
        for (i, tab) in TABS.iter().enumerate() {
            let l = match tab {
                Tab::Response => "Response".to_owned(),
                Tab::Headers => format!("Headers ({})", x.response.as_ref().map_or(0, |r| r.headers.len())),
                Tab::Request => "Request".into(),
                Tab::Tests => tests.map_or("Tests".into(), |(p, n)| format!("Tests ({p}/{n})")),
            };
            let w = a.session_tab_w(&l, "", false, false);
            if tx + w > r.r() { break }
            a.session_tab(tx, y + 15.0, w, None, &l, "", *tab == self.tab, true, Hit::Panel(T, TAB + i as u32), None);
            tx += w + 4.0;
        }
        let pretty = matches!(self.tab, Tab::Response | Tab::Request);
        let mut bx = r.r() - 4.0 - 28.0 * if pretty { 4.0 } else { 2.0 };
        if bx > tx {
            let by = y + 2.0;
            let wrap = crate::state::options().console.soft_wrap;
            if pretty {
                bx = a.tool_button(bx, by, Hit::Panel(T, RAW), icons::SHOW, true, self.raw);
            }
            bx = a.tool_button(bx, by, Hit::Panel(T, FIND), icons::SEARCH, true, a.con.find.is_some());
            bx = a.tool_button(bx, by, Hit::Panel(T, WRAP), icons::NEW_LINE, true, wrap);
            if pretty {
                a.tool_button(bx, by, Hit::Panel(T, COPY_BODY), icons::COPY, true, false);
            }
        }
        y += 31.0;
        a.gfx.fill(R::new(r.x, y - 1.0, r.w, 1.0), t.border);
        let area = R::new(r.x, y, r.w, (r.b() - y).max(0.0));
        self.area = area;
        match self.log(a) {
            Some(log) if area.h > 24.0 => console_in(a, T, area, Some(&log), true),
            _ => {}
        }
    }

    fn body_text(&self) -> Option<String> {
        let x = self.shown.as_ref()?;
        if self.tab == Tab::Request { x.request.body.as_ref().map(|b| b.display()) } else { x.response.as_ref()?.body.clone() }
    }

    fn step(&mut self, a: &App, by: isize) {
        let n = self.history.len();
        if n == 0 { return }
        let i = self.history.iter().position(|e| Some(&e.id) == self.sel.as_ref()).map_or(0, |i| i.saturating_add_signed(by).min(n - 1));
        let y = i as f32 * ROW_H;
        self.scroll = self.scroll.clamp((y + ROW_H + 4.0 - self.list.h).max(0.0), y.max((y + ROW_H + 4.0 - self.list.h).max(0.0)));
        self.select(a, self.history[i].id.clone());
    }
}

fn status_color(s: u16, t: &Theme) -> u32 {
    match s {
        200..=299 => t.success,
        300..=399 => t.link,
        400..=499 => t.warning,
        _ => t.danger,
    }
}

fn clock(ms: f64) -> String {
    super::panels::services::local_clock(ms as u64)
}

impl Panel for HttpClient {
    fn actions(&self, _: &App) -> Vec<(u32, Icon, &'static str)> {
        let mut v = vec![(RELOAD, icons::REFRESH, "Reload History"), (CLEAR, icons::DELETE, "Clear History")];
        if self.cancel.is_some() {
            v.insert(0, (STOP, icons::STOP, "Stop Request"));
        }
        v
    }

    fn paint(&mut self, a: &mut App, _: Tool, body: R) {
        if !self.listed {
            self.reload(a);
        }
        a.con.drawn[1] = true;
        a.con.service = None;
        let t = a.theme;
        let w = (body.w * self.split).clamp(120.0, (body.w - 160.0).max(120.0));
        let (list, right) = if body.w < 380.0 {
            let h = (body.h * 0.35).round();
            a.gfx.fill(R::new(body.x, body.y + h, body.w, 1.0), t.border);
            (R::new(body.x, body.y, body.w, h), R::new(body.x, body.y + h + 1.0, body.w, body.h - h - 1.0))
        } else {
            a.gfx.fill(R::new(body.x + w, body.y, 1.0, body.h), t.border);
            (R::new(body.x, body.y, w, body.h), R::new(body.x + w + 1.0, body.y, body.w - w - 1.0, body.h))
        };
        self.paint_list(a, list);
        self.paint_response(a, right);
        if body.w >= 380.0 {
            a.push_hit(R::new(body.x + w - 3.0, body.y, 7.0, body.h), Hit::Panel(T, SPLIT));
        }
        self.drag_from = (body.x, body.w);
    }

    fn click(&mut self, a: &mut App, id: u32, _x: f32, _y: f32, clicks: u32) {
        self.dragging = id == SPLIT;
        match id {
            // The bar above the file keeps the editor focused.
            RUN_ALL | STOP | ENV | CURL | OPEN_ENV => {
                if a.docs.get(a.active).is_some() { a.focus = Focus::Editor }
                self.action(a, id)
            }
            i if (ROW..ROW + 1000).contains(&i) => {
                if let Some(e) = self.history.get((i - ROW) as usize).map(|e| e.id.clone()) {
                    self.select(a, e);
                }
                if clicks == 2 { self.action(a, OPEN_FILE) }
            }
            i if (TAB..TAB + 4).contains(&i) => self.tab = TABS[(i - TAB) as usize],
            _ => self.action(a, id),
        }
    }

    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        if !(ROW..ROW + 1000).contains(&id) { return }
        self.click(a, id, x, y, 1);
        let m = |l: &str, id| MenuItem::new(l, Action::Panel(T, id));
        let file = self.entry().is_some_and(|e| e.file.is_some());
        a.open_menu(vec![
            m("Open Request File", OPEN_FILE).enabled(file),
            MenuItem::sep(),
            m("Copy URL", COPY_URL).icon(icons::COPY),
            m("Copy as cURL", COPY_CURL),
            m("Copy Response Body", COPY_BODY),
            MenuItem::sep(),
            m("Clear History", CLEAR).icon(icons::DELETE),
        ], x, y);
    }

    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            RUN_ALL => if let Some((path, text, _)) = active(a) {
                let queue = ide_http::parse::requests(&text);
                if queue.is_empty() { return a.flash("No HTTP requests in this file") }
                if self.cancel.is_some() { return a.flash("A request is already running") }
                let focus = a.focus;
                a.show_tool(T);
                // Showing the window made a second panel while this one is in use.
                a.panels.remove(&T);
                a.focus = focus;
                self.start(a, path, text, queue);
            },
            CURL => copy_curl(a, &self.globals),
            STOP => if let Some(c) = &self.cancel { c.cancel() },
            ENV => {
                let Some((path, ..)) = active(a) else { return };
                let cur = crate::state::get(&env_key(&path));
                let m = |l: &str, id| MenuItem::new(l, Action::Panel(T, id));
                self.envs = match ide_http::environments(Some(&path), a.project.as_deref()) {
                    Ok(v) => v,
                    Err(e) => {
                        a.notice("Cannot read the environment file", e.message, 2, vec![]);
                        vec![]
                    }
                };
                let mut v = vec![m("No Environment", NO_ENV).checked(cur.is_none())];
                v.extend(self.envs.iter().enumerate().map(|(i, e)| m(e, ENVS + i as u32).checked(cur.as_ref() == Some(e))));
                v.extend([MenuItem::sep(), m("Add Environment to Public File", PUBLIC), m("Add Environment to Private File", PRIVATE)]);
                let r = a.hit_rect(Hit::Panel(T, ENV));
                a.open_menu_below(v, r);
            }
            OPEN_ENV => {
                let m = |l: &str, id| MenuItem::new(l, Action::Panel(T, id));
                let r = a.hit_rect(Hit::Panel(T, OPEN_ENV));
                a.open_menu_below(vec![m("Add Environment to Public File", PUBLIC), m("Add Environment to Private File", PRIVATE)], r);
            }
            PUBLIC | PRIVATE => if let Some((p, ..)) = active(a) { add_environment(a, &p, id == PRIVATE) },
            NO_ENV => if let Some((p, ..)) = active(a) { crate::state::set(&env_key(&p), "") },
            i if (ENVS..ENVS + 1000).contains(&i) => {
                if let (Some((p, ..)), Some(e)) = (active(a), self.envs.get((i - ENVS) as usize)) {
                    crate::state::set(&env_key(&p), e);
                }
            }
            RELOAD => self.reload(a),
            CLEAR => a.open_dialog(Box::new(ConfirmDialog::new("Clear History", "Delete the saved requests and responses of this project?", "Clear", |a| {
                let root = a.project.clone();
                if let Err(e) = history(root.as_deref()).clear() {
                    a.notice("Cannot clear the history", e.message, 2, vec![]);
                }
                a.panel::<HttpClient, _>(T, |p, _| {
                    p.history.clear();
                    p.sel = None;
                    p.shown = None;
                    p.text = None;
                });
            }))),
            RAW => self.raw = !self.raw,
            FIND => a.console_find_toggle(),
            WRAP => a.console_soft_wrap(),
            COPY_BODY => match self.body_text() {
                Some(b) => {
                    super::sys::clipboard_set(a.hwnd, &b);
                    a.flash("Body copied");
                }
                None => a.flash("There is no text body"),
            },
            COPY_URL => if let Some(e) = self.entry() { super::sys::clipboard_set(a.hwnd, &e.url) },
            COPY_CURL => if let Some(id) = self.sel.clone() {
                let x = match &self.shown {
                    Some(x) => Ok((**x).clone()),
                    None => history(a.project.as_deref()).get(&id),
                };
                match x {
                    Ok(x) => super::sys::clipboard_set(a.hwnd, &ide_http::curl::to_curl(&x.request)),
                    Err(e) => a.flash(e.message),
                }
            },
            OPEN_FILE => {
                let Some(e) = self.entry().cloned() else { return };
                let Some(p) = e.file.map(|f| f.into_path_buf()).filter(|p| p.is_file()) else { return a.flash("The request file is gone") };
                a.open_file(&p);
                // The request with the same name, else the first with the same method.
                if let Some((_, text, _)) = active(a)
                    && let Some(r) = ide_http::parse::requests(&text).into_iter().find(|r| match &e.name { Some(n) => r.name.as_ref() == Some(n), None => r.method == e.method && (r.url == e.url || r.url.contains("{{")) })
                {
                    a.goto(&p, r.line as usize, 0);
                }
            }
            _ => {}
        }
    }

    fn drag(&mut self, _: &mut App, x: f32, _: f32) {
        if self.dragging && self.drag_from.1 > 0.0 {
            self.split = ((x - self.drag_from.0) / self.drag_from.1).clamp(0.15, 0.7);
            crate::state::set("http.split", &format!("{:.3}", self.split));
        }
    }

    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_UP => self.step(a, -1),
            VK_DOWN => self.step(a, 1),
            VK_HOME => self.step(a, isize::MIN / 2),
            VK_END => self.step(a, isize::MAX / 2),
            VK_RETURN => self.action(a, OPEN_FILE),
            VK_F if m.ctrl => a.console_find_open(),
            _ => return false,
        }
        true
    }

    fn wheel(&mut self, a: &mut App, x: f32, y: f32, lines: f32) {
        if self.list.contains(x, y) {
            self.scroll = (self.scroll + lines * ROW_H).max(0.0);
        } else if self.area.contains(x, y) {
            super::panels::services::console_wheel(a, T, lines);
        }
    }

    fn poll(&mut self, a: &mut App) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Started(l) => self.pending = Some(l),
                Msg::Done(r, delta) => {
                    delta.apply(&mut self.globals);
                    match r {
                        Ok(x) => {
                            self.error = None;
                            self.history.insert(0, x.entry.clone());
                            self.history.truncate(ide_http::history::MAX_ENTRIES);
                            self.sel = Some(x.entry.id.clone());
                            self.shown = Some(Arc::new(*x));
                            self.loading = false;
                            self.scroll = 0.0;
                        }
                        Err(e) => {
                            self.error = Some(e);
                            self.sel = None;
                            self.shown = None;
                        }
                    }
                }
                Msg::End => {
                    self.pending = None;
                    self.cancel = None;
                }
                Msg::History(h) => {
                    // A request that finished while the list was read is in both.
                    let have: HashSet<&String> = h.iter().map(|e| &e.id).collect();
                    let mut v: Vec<HistoryEntry> = if self.cancel.is_some() { self.history.iter().filter(|e| !have.contains(&e.id)).cloned().collect() } else { vec![] };
                    v.extend(h);
                    self.history = v;
                }
                Msg::Loaded(id, r) => {
                    self.loading = false;
                    if self.sel.as_ref() == Some(&id) {
                        match r {
                            Ok(x) => self.shown = Some(Arc::new(*x)),
                            Err(e) => self.error = Some(e),
                        }
                    } else if self.shown.is_none() && self.sel.is_some() {
                        self.load(a);
                    }
                }
                Msg::Text(k, log) => {
                    if let Some(t) = self.text.as_mut().filter(|t| t.0 == k) {
                        t.1 = Some(log);
                        super::panels::services::console_reset(a, T, false);
                    }
                }
            }
        }
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}
