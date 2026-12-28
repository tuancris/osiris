//! The Services window: the project's run configurations and Docker connections as one tree, with
//! the selected one's console or details on the right (OpenIDEA's ServicesTree and dashboard).

use crate::icons::{self, Icon};
use crate::model::run::{Console, Stream};
use crate::model::runconfig::{self, RunConfig};
use crate::model::runtypes::kind_label;
use crate::theme::Theme;
use crate::win::app::{App, Focus, Hit, Tool};
use crate::win::console_view::ServiceLog;
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::menu::{Action, MenuItem};
use crate::win::panel::Panel;
use crate::win::runchooser::key_of;
use crate::win::runconfigs::{config_icon, debuggable};
use ide_docker::{DockerAvailability, DockerObject};
use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Instant;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

mod dash;
mod docker;
#[cfg(test)]
mod tests;

use docker::{Docker, Tab, TABS};

const T: Tool = Tool::Services;
const ROW_H: f32 = 24.0;
const BAR_H: f32 = 31.0;

const ADD: u32 = 1;
const EXPAND: u32 = 2;
const COLLAPSE: u32 = 3;
const VIEW: u32 = 4;
const RUN: u32 = 10;
const DEBUG: u32 = 11;
const STOP: u32 = 12;
const EDIT: u32 = 13;
const HIDE: u32 = 14;
const D_REFRESH: u32 = 20;
const D_START: u32 = 21;
const D_STOP: u32 = 22;
const D_RESTART: u32 = 23;
const D_PAUSE: u32 = 24;
const D_UNPAUSE: u32 = 25;
const D_DELETE: u32 = 27;
const D_TERMINAL: u32 = 28;
const D_PULL: u32 = 29;
const COPY_ID: u32 = 35;
const COPY_NAME: u32 = 36;
const D_DISCONNECT: u32 = 38;
const D_CONNECT: u32 = 39;
const D_EDIT: u32 = 40;
const D_REMOVE_CONN: u32 = 41;
/// Followed by one id for each of [`docker::PRUNES`].
const D_PRUNE: u32 = 42;
const CANCEL_OP: u32 = 49;
/// Followed by one id for each view flag.
const V_FLAG: u32 = 50;
const ADD_DOCKER: u32 = 56;
const D_ROOT: u32 = 57;
const L_FIND: u32 = 60;
const L_FOLLOW: u32 = 61;
const L_WRAP: u32 = 62;
const L_CLEAR: u32 = 63;
const L_TIMES: u32 = 64;
const F_BACK: u32 = 65;
/// The splitter; the HTTP client uses the same id, for the cursor.
pub const SPLIT: u32 = 90;
const TREE: u32 = 91;
const BODY: u32 = 92;
const TAB: u32 = 100;
const ADD_TYPE: u32 = 1000;
const LINK: u32 = 2000;
const FILE: u32 = 5000;
const ROW: u32 = 10_000;
const ROW_RUN: u32 = 100_000;
const ROW_STOP: u32 = 200_000;

const F_TYPE: u8 = 1;
const F_STATUS: u8 = 2;
const F_FOLDER: u8 = 4;
const F_STOPPED: u8 = 8;
const F_UNTAGGED: u8 = 16;
const FLAGS: [(u8, &str); 5] = [(F_TYPE, "Group by Type"), (F_STATUS, "Group by Status"), (F_FOLDER, "Group by Folder"), (F_STOPPED, "Stopped Containers"), (F_UNTAGGED, "Untagged Images")];

pub fn create(tool: Tool) -> Option<Box<dyn Panel>> {
    (tool == T).then(|| Box::new(Services::default()) as Box<dyn Panel>)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Status {
    NotStarted,
    Running,
    Debugging,
    Suspended,
    Finished,
    Failed(i32),
    Stopped,
}

impl Status {
    fn live(self) -> bool {
        matches!(self, Status::Running | Status::Debugging | Status::Suspended)
    }

    fn text(self) -> String {
        match self {
            Status::NotStarted => "Not started".into(),
            Status::Running => "Running".into(),
            Status::Debugging => "Debugging".into(),
            Status::Suspended => "Suspended".into(),
            Status::Finished => "Finished".into(),
            Status::Failed(c) => format!("Failed (exit {c})"),
            Status::Stopped => "Stopped".into(),
        }
    }

    fn tone(self) -> Tone {
        match self {
            Status::Running | Status::Debugging => Tone::Good,
            Status::Suspended => Tone::Warn,
            Status::Failed(_) => Tone::Bad,
            _ => Tone::Muted,
        }
    }

    /// (order, label) of the status group it belongs to.
    fn group(self) -> (u8, &'static str) {
        match self {
            s if s.live() => (0, "Running"),
            Status::Failed(_) => (1, "Failed"),
            Status::NotStarted => (3, "Not Started"),
            _ => (2, "Finished"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Tone {
    Good,
    Warn,
    Bad,
    #[default]
    Muted,
}

impl Tone {
    fn color(self, t: &Theme) -> u32 {
        match self {
            Tone::Good => t.success,
            Tone::Warn => t.warning,
            Tone::Bad => t.danger,
            Tone::Muted => t.fg_muted,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Node {
    /// Configurations under one heading.
    Group(Vec<usize>),
    Config(usize),
    Conn(usize),
    Project(usize, String),
    /// Containers, Images, Networks or Volumes.
    Section(usize, DockerObject),
    Object(usize, DockerObject, String),
}

#[derive(Clone, Debug)]
pub(super) struct Row {
    key: String,
    depth: usize,
    icon: Option<Icon>,
    label: String,
    detail: String,
    tone: Tone,
    node: Node,
    kids: bool,
    open: bool,
}

type Stamp = [Option<std::time::SystemTime>; 2];

struct Services {
    rows: Vec<Row>,
    configs: Vec<RunConfig>,
    status: Vec<Status>,
    stamp: Option<Stamp>,
    dirty: bool,
    sel: Option<String>,
    /// Rows whose open state differs from their default.
    toggled: HashSet<String>,
    flags: u8,
    scroll: f32,
    detail_scroll: f32,
    detail_h: f32,
    split: f32,
    span: (f32, f32),
    dragging: bool,
    tree: R,
    area: R,
    search: Option<(String, Instant)>,
    /// A configuration started here is still in its before-launch steps: stay on this window.
    hold: bool,
    /// The console on the right, to reset the scroll when it changes.
    log_id: usize,
    links: Vec<dash::Link>,
    docker: Docker,
}

impl Default for Services {
    fn default() -> Self {
        let get = |k: &str| crate::state::get(k);
        Self {
            rows: vec![], configs: vec![], status: vec![], stamp: None, dirty: true, sel: None, toggled: HashSet::new(),
            flags: get("services.view").and_then(|v| v.parse().ok()).unwrap_or(F_TYPE | F_STATUS | F_STOPPED),
            scroll: 0.0, detail_scroll: 0.0, detail_h: 0.0,
            split: get("services.split").and_then(|v| v.parse().ok()).unwrap_or(0.3),
            span: (0.0, 0.0), dragging: false, tree: R::default(), area: R::default(), search: None, hold: false, log_id: 0, links: vec![], docker: Docker::default(),
        }
    }
}

// ------------------------------------------------------------------ shared with the HTTP client

/// Paints a console in a tool window's body. At the bottom it is the one the console keys, menu
/// and find bar act on; docked at a side it only scrolls.
pub fn console_in(a: &mut App, tool: Tool, area: R, log: &ServiceLog, plain: bool) {
    let bottom = a.bottom_tool == Some(tool);
    a.con.service = Some((tool, log.clone()));
    let saved = (a.bottom_tool, a.console_scroll, a.console_follow, a.console_view, a.console_sel, a.con.find.take());
    if bottom {
        a.con.find = saved.5;
        paint_log(a, area, log, plain);
        return;
    }
    a.bottom_tool = Some(tool);
    (a.console_scroll, a.console_follow, a.console_sel) = (a.con.side.0, a.con.side.1, None);
    let first = a.hits.len();
    paint_log(a, area, log, plain);
    a.con.side.0 = a.console_scroll;
    for h in &mut a.hits[first..] {
        if matches!(h.1, Hit::Console | Hit::ConsoleVScroll | Hit::ConsoleFold) {
            h.1 = Hit::Panel(tool, BODY);
        }
    }
    a.con.service = None;
    (a.bottom_tool, a.console_scroll, a.console_follow, a.console_view, a.console_sel, a.con.find) = saved;
}

fn paint_log(a: &mut App, area: R, log: &ServiceLog, plain: bool) {
    a.con.plain = plain;
    match log {
        ServiceLog::Live(c) => {
            let c = c.lock();
            a.paint_console(area, &c.lines, None, Some((&c.colors, c.line_id(0))));
        }
        ServiceLog::Saved(l) => a.paint_console(area, l, None, None),
    }
    a.con.plain = false;
}

pub fn console_wheel(a: &mut App, tool: Tool, lines: f32) {
    if a.bottom_tool != Some(tool) {
        a.con.side = ((a.con.side.0 + lines * 20.0).max(0.0), false);
    } else if crate::win::input::mods().shift {
        a.run_horizontal = (a.run_horizontal + lines * 24.0).max(0.0);
    } else {
        a.console_scroll = (a.console_scroll + lines * 20.0).max(0.0);
        a.console_follow = false;
    }
}

/// Another text came on screen.
pub fn console_reset(a: &mut App, tool: Tool, follow: bool) {
    a.con.side = (0.0, follow);
    if a.bottom_tool == Some(tool) {
        a.console_scroll = 0.0;
        a.console_follow = follow;
        a.console_sel = None;
        a.run_horizontal = 0.0;
    }
}

pub fn clear_console(a: &mut App, log: &ServiceLog) {
    match log {
        ServiceLog::Live(c) => {
            let mut c = c.lock();
            c.lines.clear();
            c.colors.clear();
            c.revision += 1;
        }
        ServiceLog::Saved(l) => a.past_runs.retain(|p| !std::sync::Arc::ptr_eq(&p.1, l)),
    }
}

/// Local time of a Unix time in milliseconds: the clock today, else the date too.
pub fn local_clock(ms: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let local = crate::win::app::local_time();
    let minutes = local.split_once(':').and_then(|(h, m)| Some(h.parse::<i64>().ok()? * 60 + m.parse::<i64>().ok()?)).unwrap_or(0);
    // The zone's offset from what the wall clock shows, to the quarter hour.
    let mut off = minutes - now.rem_euclid(86400) / 60;
    off = ((off + 7).div_euclid(15)) * 15;
    if off > 14 * 60 { off -= 1440 } else if off < -12 * 60 { off += 1440 }
    let t = (ms / 1000) as i64 + off * 60;
    let (day, s) = (t.div_euclid(86400), t.rem_euclid(86400));
    let clock = format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    if day == (now + off * 60).div_euclid(86400) {
        return clock;
    }
    // Civil date from days since 1970.
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{m:02}-{d:02} {}", yoe + era * 400 + (m <= 2) as i64, &clock[..5])
}

/// After every frame: windows that left the screen stop their streams.
pub fn painted(a: &mut App) {
    let drawn = std::mem::take(&mut a.con.drawn);
    if !drawn[0] && let Some(p) = a.panels.get_mut(&T).and_then(|p| p.as_any().downcast_mut::<Services>()) {
        p.docker.suspend();
    }
    if !drawn[1] && let Some(p) = a.panels.get_mut(&Tool::HttpClient) {
        crate::win::http::hidden(p.as_mut());
    }
    if !drawn[0] && !drawn[1] && a.con.service.is_some() {
        a.con.service = None;
    }
}

#[cfg(windows)]
fn iconic(a: &App) -> bool {
    unsafe { windows::Win32::UI::WindowsAndMessaging::IsIconic(a.hwnd).as_bool() }
}
#[cfg(not(windows))]
fn iconic(_: &App) -> bool {
    false
}

pub fn tip(id: u32) -> Option<(String, &'static str)> {
    let (l, k) = match id {
        ADD => ("Add Service", "Alt+Insert"),
        EXPAND => ("Expand All", ""),
        COLLAPSE => ("Collapse All", ""),
        VIEW => ("View Options", ""),
        RUN => ("Run", ""),
        DEBUG => ("Debug", ""),
        STOP | D_STOP => ("Stop", ""),
        EDIT => ("Edit Configuration\u{2026}", ""),
        D_REFRESH => ("Refresh", ""),
        D_START => ("Start", ""),
        D_RESTART => ("Restart", ""),
        D_DELETE => ("Delete\u{2026}", "Delete"),
        D_TERMINAL => ("Create Terminal", ""),
        D_PULL => ("Pull Image\u{2026}", ""),
        L_FIND => ("Find", "Ctrl+F"),
        L_FOLLOW => ("Scroll to End", ""),
        L_WRAP => ("Soft-Wrap", ""),
        L_CLEAR => ("Clear All", ""),
        L_TIMES => ("Show Timestamps", ""),
        i if (ROW_RUN..ROW_STOP).contains(&i) => ("Run", ""),
        i if i >= ROW_STOP => ("Stop", ""),
        _ => return None,
    };
    Some((l.into(), k))
}

/// Command ids and what they do in the window.
const COMMANDS: &[(&str, u32)] = &[
    ("services.addService", ADD),
    ("docker.connect", D_CONNECT),
    ("docker.disconnect", D_DISCONNECT),
    ("docker.execShell", D_TERMINAL),
    ("docker.execRootShell", D_ROOT),
    ("docker.prune", D_PRUNE),
    ("docker.pullImage", D_PULL),
    ("docker.refresh", D_REFRESH),
    ("docker.remove", D_DELETE),
    ("docker.restart", D_RESTART),
    ("docker.start", D_START),
    ("docker.stop", D_STOP),
    ("docker.showDashboard", TAB),
    ("docker.showLog", TAB + 1),
    ("docker.showProcesses", TAB + 2),
    ("docker.showLayers", TAB + 5),
    ("docker.inspect", TAB + 3),
    ("docker.toggleStoppedContainers", V_FLAG + 3),
    ("docker.toggleUntaggedImages", V_FLAG + 4),
];

pub fn supports(_: &App, c: &str) -> Option<bool> {
    (c == "services.show" || COMMANDS.iter().any(|x| x.0 == c)).then_some(true)
}

pub fn command(a: &mut App, c: &str) -> bool {
    if c == "services.show" {
        a.show_tool(T);
        return true;
    }
    let Some(&(_, id)) = COMMANDS.iter().find(|x| x.0 == c) else { return false };
    if *a.slot(T.anchor()) != Some(T) {
        a.show_tool(T);
        // The menu opens at the button, which the next frame places.
        if id == ADD { a.paint() }
    }
    a.panel::<Services, _>(T, |p, a| {
        p.refresh_rows(a);
        if (D_START..V_FLAG).contains(&id) || id == D_ROOT || (TAB..TAB + 9).contains(&id) {
            if !p.can(a, id) {
                return a.flash("Select a Docker object in Services first");
            }
        }
        p.action(a, id)
    });
    true
}

/// How the last run of `name` stands and its console.
fn state_of(a: &App, name: &str) -> (Status, Option<ServiceLog>) {
    let ended = |lines: &[(Stream, String)]| {
        lines.iter().rev().take(4).filter(|l| matches!(l.0, Stream::System)).find_map(|(_, t)| {
            if let Some((_, c)) = t.rsplit_once("Process finished with exit code ") {
                let c = c.trim().parse().unwrap_or(-1);
                Some(if c == 0 { Status::Finished } else { Status::Failed(c) })
            } else {
                t.contains("Process terminated").then_some(Status::Stopped)
            }
        }).unwrap_or(Status::Finished)
    };
    let dap = a.ide.dap.as_ref().filter(|d| d.title == name);
    if let Some(d) = dap.filter(|d| d.is_active()) {
        return (if d.state == crate::model::dap::State::Stopped { Status::Suspended } else { Status::Debugging }, Some(ServiceLog::Live(d.console.clone())));
    }
    let mut last = None;
    for r in std::iter::once(&a.runner).chain(&a.sessions) {
        let c = r.console.lock();
        if c.title != name {
            continue;
        }
        if c.running {
            return (Status::Running, Some(ServiceLog::Live(r.console.clone())));
        }
        if last.is_none() && !c.lines.is_empty() {
            last = Some((ended(&c.lines), Some(ServiceLog::Live(r.console.clone()))));
        }
    }
    last.or_else(|| {
        a.past_runs.iter().find(|p| p.0.strip_suffix(" (tail)").unwrap_or(&p.0) == name).map(|p| (ended(&p.1), Some(ServiceLog::Saved(p.1.clone()))))
    }).or_else(|| dap.map(|d| (ended(&d.console.lock().lines), Some(ServiceLog::Live(d.console.clone()))))).unwrap_or((Status::NotStarted, None))
}

fn list_key(what: &str, root: &Path) -> String {
    format!("services.{what}:{}", root.to_string_lossy())
}

/// A stored list; `None` when nothing was chosen yet.
fn stored(what: &str, root: Option<&Path>) -> Option<Vec<String>> {
    let v = crate::state::get(&list_key(what, root?))?;
    Some(v.split('\t').filter(|s| !s.is_empty() && *s != "-").map(str::to_owned).collect())
}

fn store(what: &str, root: Option<&Path>, v: &[String]) {
    if let Some(root) = root {
        crate::state::set(&list_key(what, root), &if v.is_empty() { "-".into() } else { v.join("\t") });
    }
}

impl Services {
    fn on(&self, f: u8) -> bool {
        self.flags & f != 0
    }

    /// Whether a row is open; types, statuses and containers start open, long lists closed.
    fn open(&self, key: &str, default: bool) -> bool {
        self.toggled.contains(key) != default
    }

    fn refresh_rows(&mut self, a: &App) {
        let root = a.project.as_deref();
        let stamp = root.map(|r| ["runConfigurations.json", "runConfigurations.local.json"].map(|f| std::fs::metadata(r.join(".osiris").join(f)).and_then(|m| m.modified()).ok()));
        if stamp != self.stamp || self.stamp.is_none() {
            self.stamp = stamp;
            self.configs = if root.is_some() { runconfig::load(root) } else { vec![] };
            self.dirty = true;
        }
        self.docker.load();
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        self.status = self.configs.iter().map(|c| state_of(a, &c.name).0).collect();
        let types = stored("types", root);
        let hidden = stored("hidden", root).unwrap_or_default();
        // (heading path, configuration), sorted so that equal paths are neighbours.
        let mut items: Vec<(Vec<(String, String, Option<Icon>)>, usize)> = vec![];
        for (i, c) in self.configs.iter().enumerate() {
            if types.as_ref().is_some_and(|t| !t.contains(&c.kind)) || hidden.contains(&key_of(c)) {
                continue;
            }
            let mut path = vec![];
            if self.on(F_TYPE) {
                let l = kind_label(&c.kind);
                path.push((l.to_lowercase(), l, Some(config_icon(c))));
            }
            if self.on(F_STATUS) {
                let (n, l) = self.status[i].group();
                path.push((n.to_string(), l.into(), Some([icons::RUN, icons::ERROR, icons::CHECKMARK, icons::LIST_FILES][n as usize])));
            }
            if self.on(F_FOLDER) && !c.folder.is_empty() {
                path.push((c.folder.to_lowercase(), c.folder.clone(), Some(icons::FOLDER16)));
            }
            items.push((path, i));
        }
        // Foldered ones first, then in the order of the configuration list.
        items.sort_by(|x, y| {
            let k = |p: &Vec<(String, String, Option<Icon>)>| p.iter().map(|s| s.0.clone()).chain(["\u{10ffff}".into()]).collect::<Vec<_>>();
            k(&x.0).cmp(&k(&y.0)).then(x.1.cmp(&y.1))
        });
        let mut rows = vec![];
        self.config_rows(&items, 0, "run", &mut rows);
        docker::rows(self, &mut rows);
        self.rows = rows;
        // A row that went away leaves its parent selected.
        if let Some(s) = &self.sel && !self.rows.iter().any(|r| &r.key == s) {
            // The same configuration may only have moved to another status.
            let moved = s.rsplit_once('\u{1}').and_then(|(_, id)| self.rows.iter().find(|r| r.key.rsplit_once('\u{1}').is_some_and(|x| x.1 == id)));
            if let Some(r) = moved {
                self.sel = Some(r.key.clone());
            } else if s.contains('\u{1}') || !self.docker.waiting() {
                self.sel = None;
            }
        }
    }

    fn config_rows(&self, items: &[(Vec<(String, String, Option<Icon>)>, usize)], depth: usize, parent: &str, out: &mut Vec<Row>) {
        let mut at = 0;
        while at < items.len() {
            let Some(head) = items[at].0.get(depth) else {
                let i = items[at].1;
                let c = &self.configs[i];
                let s = self.status[i];
                out.push(Row { key: format!("{parent}\u{1}{}", key_of(c)), depth, icon: Some(config_icon(c)), label: c.name.clone(), detail: s.text(), tone: s.tone(), node: Node::Config(i), kids: false, open: false });
                at += 1;
                continue;
            };
            let n = items[at..].iter().take_while(|x| x.0.get(depth).is_some_and(|h| h.0 == head.0)).count();
            let sub = &items[at..at + n];
            let key = format!("{parent}/{}", head.0);
            let live = sub.iter().filter(|x| self.status[x.1].live()).count();
            let open = self.open(&key, true);
            out.push(Row {
                key: key.clone(), depth, icon: head.2, label: head.1.clone(),
                detail: if live > 0 { format!("{live} running") } else { String::new() },
                tone: if live > 0 { Tone::Good } else { Tone::Muted },
                node: Node::Group(sub.iter().map(|x| x.1).collect()), kids: true, open,
            });
            if open {
                self.config_rows(sub, depth + 1, &key, out);
            }
            at += n;
        }
    }

    fn row(&self) -> Option<&Row> {
        let s = self.sel.as_ref()?;
        self.rows.iter().find(|r| &r.key == s)
    }

    fn node(&self) -> Option<Node> {
        self.row().map(|r| r.node.clone())
    }

    /// The configurations an action applies to.
    fn targets(&self) -> Vec<usize> {
        match self.row().map(|r| &r.node) {
            Some(Node::Config(i)) => vec![*i],
            Some(Node::Group(v)) => v.clone(),
            _ => vec![],
        }
    }

    fn select(&mut self, key: String) {
        if self.sel.as_ref() != Some(&key) {
            self.sel = Some(key);
            self.detail_scroll = 0.0;
        }
    }

    /// Opens everything above a row and selects it.
    fn reveal(&mut self, a: &App, key: &str) {
        for n in docker::parents(key) {
            if !self.rows.iter().any(|r| r.key == n && r.open) {
                if !self.toggled.remove(&n) { self.toggled.insert(n); }
                self.dirty = true;
                self.refresh_rows(a);
            }
        }
        self.select(key.to_owned());
        self.show_sel();
    }

    fn show_sel(&mut self) {
        if let Some(i) = self.sel.as_ref().and_then(|s| self.rows.iter().position(|r| &r.key == s)) {
            let y = i as f32 * ROW_H;
            self.scroll = self.scroll.min(y).max(y + ROW_H + 6.0 - self.tree.h).max(0.0);
        }
    }

    fn toggle(&mut self, i: usize) {
        if let Some(r) = self.rows.get(i).filter(|r| r.kids) {
            let k = r.key.clone();
            if !self.toggled.remove(&k) {
                self.toggled.insert(k);
            }
            self.dirty = true;
        }
    }

    fn run(&mut self, a: &mut App, i: usize, debug: bool) {
        let Some(name) = self.configs.get(i).map(|c| c.name.clone()) else { return };
        if a.run_live(&name) {
            return crate::win::runopts::confirm_rerun(a, &name.clone(), move |a| {
                a.stop_run_named(&name, true);
                a.panel::<Services, _>(T, |p, a| p.run(a, i, debug));
            });
        }
        let here = a.bottom_tool == Some(T);
        a.run_config(i, debug);
        // The output shows on the right; a debug session has its own window.
        if here && !debug {
            if a.bottom_tool == Some(Tool::Run) {
                a.bottom_tool = Some(T);
                a.console_follow = true;
            }
            self.hold = a.prelaunch.is_some();
        }
        self.dirty = true;
    }

    fn stop(&mut self, a: &mut App, i: usize) {
        let Some(name) = self.configs.get(i).map(|c| c.name.clone()) else { return };
        a.stop_run_named(&name, false);
        if let Some(d) = a.ide.dap.as_mut().filter(|d| d.title == name && d.is_active()) {
            d.stop();
        }
        self.dirty = true;
    }

    /// Whether the selection supports an action.
    fn can(&self, a: &App, id: u32) -> bool {
        let live = |v: &[usize]| v.iter().any(|&i| self.status[i].live());
        match (self.row().map(|r| &r.node), id) {
            (Some(Node::Config(_) | Node::Group(_)), RUN) => true,
            (Some(Node::Config(i)), DEBUG) => debuggable(&self.configs[*i]),
            (Some(Node::Config(_) | Node::Group(_)), STOP) => live(&self.targets()),
            (Some(Node::Config(_)), EDIT | HIDE) | (Some(Node::Group(_)), HIDE) => true,
            (Some(n), id) => docker::can(self, a, n, id),
            _ => id == D_PULL || id == D_REFRESH,
        }
    }

    /// The selection's toolbar buttons.
    fn tools(&self) -> Vec<(u32, Icon)> {
        match self.row().map(|r| &r.node) {
            Some(Node::Config(i)) => vec![(RUN, if self.status[*i].live() { icons::RERUN } else { icons::RUN }), (DEBUG, icons::DEBUG), (STOP, icons::STOP), (EDIT, icons::EDIT)],
            Some(Node::Group(_)) => vec![(RUN, icons::RUN_ALL), (STOP, icons::STOP)],
            Some(Node::Object(_, DockerObject::Container, _)) => vec![(D_START, icons::RUN), (D_STOP, icons::STOP), (D_RESTART, icons::RERUN), (D_TERMINAL, icons::TERMINAL), (D_DELETE, icons::DELETE), (D_REFRESH, icons::REFRESH)],
            Some(Node::Project(..)) => vec![(D_START, icons::RUN), (D_STOP, icons::STOP), (D_RESTART, icons::RERUN), (D_DELETE, icons::DELETE), (D_REFRESH, icons::REFRESH)],
            Some(Node::Object(_, DockerObject::Image, _)) => vec![(D_PULL, icons::docker::PULL), (D_DELETE, icons::DELETE), (D_REFRESH, icons::REFRESH)],
            Some(Node::Object(..)) => vec![(D_DELETE, icons::DELETE), (D_REFRESH, icons::REFRESH)],
            Some(Node::Conn(_) | Node::Section(..)) => vec![(D_PULL, icons::docker::PULL), (D_REFRESH, icons::REFRESH)],
            None => vec![],
        }
    }

    fn menu(&self, a: &App) -> Vec<MenuItem> {
        let m = |l: &str, id: u32| MenuItem::new(l, Action::Panel(T, id)).enabled(self.can(a, id));
        match self.row().map(|r| &r.node) {
            Some(Node::Config(i)) => {
                let live = self.status[*i].live();
                vec![
                    m(if live { "Rerun" } else { "Run" }, RUN).icon(if live { icons::RERUN } else { icons::RUN }),
                    m("Debug", DEBUG).icon(icons::DEBUG),
                    m("Stop", STOP).icon(icons::STOP),
                    MenuItem::sep(),
                    m("Edit Configuration\u{2026}", EDIT).icon(icons::EDIT),
                    m("Remove from Services", HIDE).icon(icons::CLOSE),
                ]
            }
            Some(Node::Group(_)) => vec![m("Run All", RUN).icon(icons::RUN_ALL), m("Stop All", STOP).icon(icons::STOP), MenuItem::sep(), m("Remove from Services", HIDE).icon(icons::CLOSE)],
            Some(n) => docker::menu(self, a, n),
            None => vec![MenuItem::sub("Add Service", self.add_menu(a))],
        }
    }

    /// Kinds of configurations that are not in the window, by label.
    fn addable(&self, a: &App) -> Vec<String> {
        let shown: HashSet<&str> = self.rows_configs().map(|i| self.configs[i].kind.as_str()).collect();
        let mut v: Vec<String> = self.configs.iter().map(|c| c.kind.clone()).filter(|k| !shown.contains(k.as_str())).collect();
        let hidden = stored("hidden", a.project.as_deref()).unwrap_or_default();
        v.extend(self.configs.iter().filter(|c| hidden.contains(&key_of(c))).map(|c| c.kind.clone()));
        v.sort_by_key(|k| kind_label(k).to_lowercase());
        v.dedup();
        v
    }

    fn rows_configs(&self) -> impl Iterator<Item = usize> + '_ {
        self.rows.iter().filter(|r| r.depth == 0).flat_map(|r| match &r.node {
            Node::Group(v) => v.clone(),
            Node::Config(i) => vec![*i],
            _ => vec![],
        })
    }

    fn add_menu(&self, a: &App) -> Vec<MenuItem> {
        let types = self.addable(a);
        let mut v = vec![];
        if !types.is_empty() {
            v.push(MenuItem::sub("Run Configuration Type", types.iter().enumerate().map(|(i, k)| {
                let c = self.configs.iter().find(|c| &c.kind == k);
                let m = MenuItem::new(kind_label(k), Action::Panel(T, ADD_TYPE + i as u32));
                match c { Some(c) => m.icon(config_icon(c)), None => m }
            }).collect()));
        }
        if a.project.is_some() {
            v.push(MenuItem::new("New Run Configuration\u{2026}", Action::Cmd("run.configs")).icon(icons::ADD));
        }
        v.push(MenuItem::new("Docker Connection\u{2026}", Action::Panel(T, ADD_DOCKER)).icon(icons::docker::DOCKER));
        v
    }

    fn hide(&mut self, a: &App) {
        let root = a.project.as_deref();
        match self.node() {
            Some(Node::Config(i)) => {
                let mut v = stored("hidden", root).unwrap_or_default();
                v.push(key_of(&self.configs[i]));
                store("hidden", root, &v);
            }
            Some(Node::Group(g)) => {
                // A type leaves as a whole; another group takes its configurations out.
                let typed = self.on(F_TYPE) && self.row().is_some_and(|r| r.depth == 0);
                if typed {
                    let gone = &self.configs[g[0]].kind;
                    let v: Vec<String> = stored("types", root).unwrap_or_else(|| {
                        let mut v: Vec<String> = self.configs.iter().map(|c| c.kind.clone()).collect();
                        v.sort();
                        v.dedup();
                        v
                    }).into_iter().filter(|k| k != gone).collect();
                    store("types", root, &v);
                } else {
                    let mut v = stored("hidden", root).unwrap_or_default();
                    v.extend(g.iter().map(|&i| key_of(&self.configs[i])));
                    store("hidden", root, &v);
                }
            }
            _ => return,
        }
        self.sel = None;
        self.dirty = true;
    }

    fn add_type(&mut self, a: &App, i: usize) {
        let Some(kind) = self.addable(a).get(i).cloned() else { return };
        let root = a.project.as_deref();
        if let Some(mut v) = stored("types", root) {
            if !v.contains(&kind) {
                v.push(kind.clone());
                store("types", root, &v);
            }
        }
        if let Some(mut v) = stored("hidden", root) {
            let back: HashSet<String> = self.configs.iter().filter(|c| c.kind == kind).map(key_of).collect();
            v.retain(|k| !back.contains(k));
            store("hidden", root, &v);
        }
        self.dirty = true;
    }

    // ------------------------------------------------------------------ painting

    fn paint_toolbar(&mut self, a: &mut App, r: R) {
        let y = r.y + 2.0;
        let hit = |id| Hit::Panel(T, id);
        let mut x = r.x + 6.0;
        for (id, ic, on) in [(ADD, icons::ADD, true), (EXPAND, icons::EXPAND_ALL, !self.rows.is_empty()), (COLLAPSE, icons::COLLAPSE_ALL, !self.rows.is_empty()), (VIEW, icons::SHOW, true)] {
            x = a.tool_button(x, y, hit(id), ic, on, false);
        }
        let tools = self.tools();
        if !tools.is_empty() {
            x = a.tool_rule(x, y);
        }
        for (id, ic) in tools {
            if x + 28.0 > r.r() { break }
            x = a.tool_button(x, y, hit(id), ic, self.can(a, id), false);
        }
        a.gfx.fill(R::new(r.x, r.b() - 1.0, r.w, 1.0), a.theme.border);
    }

    fn paint_tree(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        self.tree = r;
        a.push_hit(r, Hit::Panel(T, TREE));
        let total = self.rows.len() as f32 * ROW_H + 6.0;
        self.scroll = self.scroll.clamp(0.0, (total - r.h).max(0.0));
        a.gfx.clip(r);
        let focused = a.focus == Focus::Panel(T);
        let first = (self.scroll / ROW_H) as usize;
        for i in first..(first + (r.h / ROW_H) as usize + 2).min(self.rows.len()) {
            let n = &self.rows[i];
            let row = R::new(r.x + 4.0, r.y + 2.0 + i as f32 * ROW_H - self.scroll, r.w - 8.0, ROW_H);
            let hit = Hit::Panel(T, ROW + i as u32);
            let (run, stop) = (Hit::Panel(T, ROW_RUN + i as u32), Hit::Panel(T, ROW_STOP + i as u32));
            let hover = a.hover_is(hit) || a.hover_is(run) || a.hover_is(stop);
            let buttons = match &n.node { Node::Config(c) if hover && row.w > 150.0 => if self.status[*c].live() { 2.0 } else { 1.0 }, _ => 0.0 };
            a.ui_row_bg(row, Some(&n.key) == self.sel.as_ref(), focused, hit);
            if hover && Some(&n.key) != self.sel.as_ref() && !a.hover_is(hit) {
                a.gfx.fill_round(row, 4.0, t.tree_hover);
            }
            let mut x = row.x + 6.0 + n.depth as f32 * crate::win::shell::tree_step();
            if n.kids {
                a.gfx.icon(if n.open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, x, row.y + 4.0, 16.0);
            }
            x += 18.0;
            if let Some(ic) = n.icon {
                a.gfx.icon(ic, t.dark, x, row.y + 4.0, 16.0);
                x += 20.0;
            }
            let right = row.r() - 6.0 - buttons * 24.0;
            let w = a.gfx.measure(&n.label, Font::Ui13).min((right - x).max(0.0));
            a.gfx.text(&n.label, R::new(x, row.y, w + 1.0, ROW_H), Font::Ui13, if matches!(&n.node, Node::Object(_, DockerObject::Container, _)) && n.tone == Tone::Muted { t.fg_secondary } else { t.fg_strong }, Align::Left);
            x += w + 8.0;
            if !n.detail.is_empty() && x + 12.0 < right {
                a.gfx.text(&n.detail, R::new(x, row.y, right - x, ROW_H), Font::Ui13, n.tone.color(&t), Align::Left);
            }
            if buttons > 0.0 {
                let mut bx = row.r() - buttons * 24.0;
                for (h, ic) in [(run, if buttons > 1.0 { icons::RERUN } else { icons::RUN }), (stop, icons::STOP)].into_iter().take(buttons as usize) {
                    let b = R::new(bx, row.y + 1.0, 22.0, 22.0);
                    a.button_bg(b, h, 4.0);
                    a.gfx.icon(ic, t.dark, b.x + 3.0, b.y + 3.0, 16.0);
                    a.push_hit(b, h);
                    bx += 24.0;
                }
            }
        }
        a.gfx.unclip();
        a.ui_vscroll(r, total, self.scroll, None);
        if let Some((s, at)) = &self.search && at.elapsed().as_secs() < 3 {
            let w = a.gfx.measure(s, Font::Ui13) + 40.0;
            let b = R::new(r.x + 8.0, r.b() - 32.0, w.min(r.w - 16.0), 26.0);
            a.gfx.fill_round(b, 4.0, t.popup);
            a.gfx.stroke_round(b, 4.0, t.border, 1.0);
            a.gfx.icon(icons::SEARCH, t.dark, b.x + 6.0, b.y + 5.0, 16.0);
            a.gfx.text(s, R::new(b.x + 28.0, b.y, b.w - 32.0, b.h), Font::Ui13, t.fg_strong, Align::Left);
        }
    }

    /// Title row of the right side. Returns the room under it.
    fn paint_title(&self, a: &mut App, r: R, icon: Option<Icon>, title: &str, detail: &str, tone: Tone, log: bool) -> R {
        let t = a.theme;
        let mut x = r.x + 12.0;
        let right = if log { r.r() - 4.0 - 4.0 * 28.0 } else { r.r() - 8.0 };
        if let Some(ic) = icon {
            a.gfx.icon(ic, t.dark, x, r.y + 7.0, 16.0);
            x += 22.0;
        }
        let w = a.gfx.measure(title, Font::Ui13Bold).min((right - x).max(0.0));
        a.gfx.text(title, R::new(x, r.y, w + 2.0, 30.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        x += w + 12.0;
        if x < right {
            a.gfx.text(detail, R::new(x, r.y, right - x, 30.0), Font::Ui13, tone.color(&t), Align::Left);
        }
        if log {
            self.log_tools(a, right, r.y + 2.0, false);
        }
        a.gfx.fill(R::new(r.x, r.y + 30.0, r.w, 1.0), t.border);
        R::new(r.x, r.y + 31.0, r.w, (r.h - 31.0).max(0.0))
    }

    fn log_tools(&self, a: &mut App, mut x: f32, y: f32, times: bool) {
        let follow = if a.bottom_tool == Some(T) { a.console_follow } else { a.con.side.1 };
        let wrap = crate::state::options().console.soft_wrap;
        for (id, ic, on) in [(L_TIMES, icons::HISTORY, self.docker.timestamps), (L_FIND, icons::SEARCH, a.con.find.is_some() && a.bottom_tool == Some(T)), (L_FOLLOW, icons::SCROLL_TO_END, follow), (L_WRAP, icons::NEW_LINE, wrap), (L_CLEAR, icons::DELETE, false)] {
            if id != L_TIMES || times {
                x = a.tool_button(x, y, Hit::Panel(T, id), ic, true, on);
            }
        }
    }

    fn show_log(&mut self, a: &mut App, area: R, log: &ServiceLog, plain: bool) {
        self.area = area;
        if self.log_id != log.id() {
            self.log_id = log.id();
            console_reset(a, T, !plain);
        }
        if area.h > 24.0 {
            console_in(a, T, area, log, plain);
        }
    }

    fn paint_detail(&mut self, a: &mut App, r: R) {
        self.links.clear();
        self.area = r;
        a.push_hit(r, Hit::Panel(T, BODY));
        let Some(row) = self.row().cloned() else {
            self.log_id = 0;
            a.ui_empty(r, "Select service to view details", &[]);
            return;
        };
        match &row.node {
            Node::Config(i) => {
                let c = self.configs[*i].clone();
                let (_, log) = state_of(a, &c.name);
                let body = self.paint_title(a, r, row.icon, &row.label, &row.detail, row.tone, log.is_some());
                match log {
                    Some(log) => self.show_log(a, body, &log, false),
                    None => {
                        self.log_id = 0;
                        self.paint_config(a, body, &c);
                    }
                }
            }
            Node::Group(v) => {
                let body = self.paint_title(a, r, row.icon, &row.label, &row.detail, row.tone, false);
                let rows = v.iter().filter_map(|&i| {
                    let key = self.rows.iter().find(|r| r.node == Node::Config(i))?.key.clone();
                    Some(vec![dash::Cell::link(&self.configs[i].name, dash::Link::Select(key)), dash::Cell::tone(self.status[i].text(), self.status[i].tone())])
                }).collect();
                let s = vec![dash::Section::table("Configurations", &["Name", "Status"], rows)];
                self.paint_sections(a, body, &s, &[]);
            }
            _ => docker::paint(self, a, r, &row),
        }
    }

    fn paint_config(&mut self, a: &mut App, r: R, c: &RunConfig) {
        let t = a.theme;
        let mut y = r.y + 12.0;
        let mut props = vec![("Configuration", c.name.clone()), ("Type", kind_label(&c.kind))];
        if !c.script.is_empty() { props.push((if c.module { "Module" } else { "Script" }, c.script.clone())) }
        if let Some(root) = &a.project && let Ok((p, args, ..)) = c.launch(root) {
            let q = |s: &str| if s.is_empty() || s.contains(' ') { format!("\"{s}\"") } else { s.to_owned() };
            props.push(("Command", std::iter::once(q(&p.to_string_lossy())).chain(args.iter().map(|s| q(s))).collect::<Vec<_>>().join(" ")));
        }
        props.push(("Status", "Not started".into()));
        for (l, v) in props {
            if y + 22.0 > r.b() { return }
            a.gfx.text(l, R::new(r.x + 16.0, y, 110.0, 22.0), Font::Ui13, t.fg_muted, Align::Left);
            a.gfx.text(&v, R::new(r.x + 130.0, y, (r.w - 140.0).max(0.0), 22.0), Font::Ui13, t.fg_strong, Align::Left);
            y += 22.0;
        }
        y += 10.0;
        if y + 26.0 > r.b() { return }
        let w = a.button_w("Run");
        a.ui_button(R::new(r.x + 16.0, y, w, 26.0), "Run", true, true, Hit::Panel(T, RUN));
        if debuggable(c) {
            let d = a.button_w("Debug");
            a.ui_button(R::new(r.x + 24.0 + w, y, d, 26.0), "Debug", false, true, Hit::Panel(T, DEBUG));
        }
    }

    fn follow(&mut self, a: &mut App, link: dash::Link) {
        match link {
            dash::Link::Select(k) => self.reveal(a, &k),
            dash::Link::Url(u) => { crate::win::update::open_url(&u); }
            dash::Link::File(p) => if p.is_file() { a.open_file(&p) } else { a.flash("The file is not on this computer") },
            dash::Link::Copy(s) => {
                crate::win::sys::clipboard_set(a.hwnd, &s);
                a.flash("Copied");
            }
        }
    }

    fn find_typed(&mut self, ch: char) {
        let mut s = self.search.take().filter(|s| s.1.elapsed().as_secs() < 3).map(|s| s.0).unwrap_or_default();
        s.push(ch);
        let q = s.to_lowercase();
        let from = self.sel.as_ref().and_then(|k| self.rows.iter().position(|r| &r.key == k)).unwrap_or(0);
        let n = self.rows.len();
        if let Some(i) = (0..n).map(|i| (from + i) % n).find(|&i| self.rows[i].label.to_lowercase().contains(&q)) {
            self.select(self.rows[i].key.clone());
            self.show_sel();
        }
        self.search = Some((s, Instant::now()));
    }
}

impl Panel for Services {
    fn paint(&mut self, a: &mut App, _: Tool, body: R) {
        a.con.drawn[0] = true;
        a.con.service = None;
        self.docker.resume(a);
        self.refresh_rows(a);
        let bar = R::new(body.x, body.y, body.w, BAR_H);
        self.paint_toolbar(a, bar);
        let mut r = R::new(body.x, body.y + BAR_H, body.w, (body.h - BAR_H).max(0.0));
        if let Some(op) = &self.docker.op {
            // The running pull, prune or compose command.
            let t = a.theme;
            let s = R::new(r.x, r.b() - 30.0, r.w, 30.0);
            a.gfx.fill(R::new(s.x, s.y, s.w, 1.0), t.border);
            let w = a.button_w("Cancel");
            a.gfx.text(&format!("{}   {}", op.title, op.line), R::new(s.x + 12.0, s.y, (s.w - w - 32.0).max(0.0), 30.0), Font::Ui13, t.fg_secondary, Align::Left);
            a.ui_button(R::new(s.r() - w - 8.0, s.y + 3.0, w, 24.0), "Cancel", false, true, Hit::Panel(T, CANCEL_OP));
            r.h -= 30.0;
        }
        if self.rows.is_empty() {
            self.log_id = 0;
            a.ui_empty(r, "No services configured.", &[("Add service", Hit::Panel(T, ADD))]);
            return;
        }
        let t = a.theme;
        self.span = (r.x, r.w);
        if r.w < 380.0 {
            // Docked at a side: the tree above its details.
            let h = (r.h * 0.45).round();
            self.paint_tree(a, R::new(r.x, r.y, r.w, h));
            a.gfx.fill(R::new(r.x, r.y + h, r.w, 1.0), t.border);
            self.paint_detail(a, R::new(r.x, r.y + h + 1.0, r.w, (r.h - h - 1.0).max(0.0)));
            return;
        }
        let w = (r.w * self.split).clamp(140.0, r.w - 200.0).round();
        self.paint_tree(a, R::new(r.x, r.y, w, r.h));
        a.gfx.fill(R::new(r.x + w, r.y, 1.0, r.h), t.border);
        self.paint_detail(a, R::new(r.x + w + 1.0, r.y, r.w - w - 1.0, r.h));
        a.push_hit(R::new(r.x + w - 3.0, r.y, 7.0, r.h), Hit::Panel(T, SPLIT));
    }

    fn click(&mut self, a: &mut App, id: u32, x: f32, _y: f32, clicks: u32) {
        self.dragging = id == SPLIT;
        self.search = None;
        match id {
            SPLIT | TREE | BODY => {}
            i if i >= ROW_STOP => if let Some(Node::Config(c)) = self.rows.get((i - ROW_STOP) as usize).map(|r| r.node.clone()) { self.stop(a, c) },
            i if i >= ROW_RUN => if let Some(r) = self.rows.get((i - ROW_RUN) as usize).cloned() && let Node::Config(c) = r.node {
                self.select(r.key);
                self.run(a, c, false);
            },
            i if i >= ROW => {
                let i = (i - ROW) as usize;
                let Some(r) = self.rows.get(i) else { return };
                let (depth, kids, key) = (r.depth, r.kids, r.key.clone());
                let chevron = kids && App::tree_chevron_hit(R::new(self.tree.x + 4.0, 0.0, 0.0, 0.0), depth, x);
                if !chevron { self.select(key) }
                if kids && (chevron || clicks == 2) { self.toggle(i) }
            }
            i if (FILE..ROW).contains(&i) => self.docker.open_file(a, (i - FILE) as usize, clicks),
            i if (LINK..FILE).contains(&i) => if let Some(l) = self.links.get((i - LINK) as usize).cloned() { self.follow(a, l) },
            _ => self.action(a, id),
        }
    }

    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        if (ROW..ROW_RUN).contains(&id) {
            if let Some(r) = self.rows.get((id - ROW) as usize) {
                self.select(r.key.clone());
            }
        } else if (LINK..FILE).contains(&id) {
            if let Some(l) = self.links.get((id - LINK) as usize) {
                let s = match l { dash::Link::Url(s) | dash::Link::Copy(s) => s.clone(), dash::Link::File(p) => p.display().to_string(), dash::Link::Select(_) => return };
                crate::win::sys::clipboard_set(a.hwnd, &s);
                a.flash("Copied");
            }
            return;
        } else if id == TREE {
            self.sel = None;
        } else {
            return;
        }
        a.focus = Focus::Panel(T);
        let m = self.menu(a);
        a.open_menu(m, x, y);
    }

    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            ADD => {
                let r = a.hit_rect(Hit::Panel(T, ADD));
                let m = self.add_menu(a);
                a.open_menu_below(m, r);
            }
            EXPAND | COLLAPSE => {
                // Opening rows reveals more of them.
                loop {
                    let v: Vec<usize> = (0..self.rows.len()).filter(|&i| self.rows[i].kids && self.rows[i].open != (id == EXPAND)).collect();
                    if v.is_empty() { break }
                    for i in v { self.toggle(i) }
                    self.refresh_rows(a);
                }
                self.scroll = 0.0;
            }
            VIEW => {
                let r = a.hit_rect(Hit::Panel(T, VIEW));
                let mut m: Vec<MenuItem> = FLAGS.iter().enumerate().map(|(i, f)| MenuItem::new(f.1, Action::Panel(T, V_FLAG + i as u32)).checked(self.on(f.0))).collect();
                m.insert(3, MenuItem::sep());
                a.open_menu_below(m, r);
            }
            i if (V_FLAG..V_FLAG + 5).contains(&i) => {
                self.flags ^= FLAGS[(i - V_FLAG) as usize].0;
                crate::state::set("services.view", &self.flags.to_string());
                self.dirty = true;
            }
            RUN => for i in self.targets() {
                if self.targets().len() == 1 || !self.status[i].live() { self.run(a, i, false) }
            },
            DEBUG => if let Some(Node::Config(i)) = self.node() { self.run(a, i, true) },
            STOP => for i in self.targets() { self.stop(a, i) },
            EDIT => if let Some(Node::Config(i)) = self.node() { a.open_run_configs_at(&key_of(&self.configs[i])) },
            HIDE => self.hide(a),
            L_FIND => a.console_find_toggle(),
            L_FOLLOW => if a.bottom_tool == Some(T) { a.console_follow = !a.console_follow } else { a.con.side.1 = !a.con.side.1 },
            L_WRAP => a.console_soft_wrap(),
            L_CLEAR => if let Some((_, log)) = a.con.service.clone() { clear_console(a, &log) },
            i if (ADD_TYPE..LINK).contains(&i) => self.add_type(a, (i - ADD_TYPE) as usize),
            _ => docker::action(self, a, id),
        }
    }

    fn drag(&mut self, _: &mut App, x: f32, _: f32) {
        if self.dragging && self.span.1 > 0.0 {
            self.split = ((x - self.span.0) / self.span.1).clamp(0.12, 0.8);
            crate::state::set("services.split", &format!("{:.3}", self.split));
        }
    }

    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        let vk = VIRTUAL_KEY(vk);
        if vk == VK_INSERT && m.alt {
            self.action(a, ADD);
            return true;
        }
        if vk == VK_F && m.ctrl && a.con.service.is_some() {
            a.console_find_open();
            return true;
        }
        if m.ctrl || m.alt || self.rows.is_empty() {
            return false;
        }
        let at = self.sel.as_ref().and_then(|s| self.rows.iter().position(|r| &r.key == s));
        let n = self.rows.len();
        let page = ((self.tree.h / ROW_H) as usize).max(2) - 1;
        let to = match vk {
            VK_UP => at.map_or(0, |i| i.saturating_sub(1)),
            VK_DOWN => at.map_or(0, |i| (i + 1).min(n - 1)),
            VK_PRIOR => at.map_or(0, |i| i.saturating_sub(page)),
            VK_NEXT => at.map_or(0, |i| (i + page).min(n - 1)),
            VK_HOME => 0,
            VK_END => n - 1,
            VK_LEFT => {
                let Some(i) = at else { return true };
                if self.rows[i].open { self.toggle(i); return true }
                (0..i).rev().find(|&k| self.rows[k].depth < self.rows[i].depth).unwrap_or(i)
            }
            VK_RIGHT => {
                let Some(i) = at else { return true };
                if self.rows[i].kids && !self.rows[i].open { self.toggle(i); return true }
                if self.rows[i].open { (i + 1).min(n - 1) } else { i }
            }
            VK_RETURN => {
                if let Some(i) = at { self.toggle(i) }
                return true;
            }
            VK_DELETE => {
                let id = if matches!(self.node(), Some(Node::Config(_) | Node::Group(_))) { HIDE } else if matches!(self.node(), Some(Node::Conn(_))) { D_REMOVE_CONN } else { D_DELETE };
                if self.can(a, id) { self.action(a, id) }
                return true;
            }
            VK_ESCAPE if self.search.take().is_some() => return true,
            VK_BACK if self.search.is_some() => {
                if let Some(s) = &mut self.search { s.0.pop(); }
                return true;
            }
            _ => return false,
        };
        self.select(self.rows[to].key.clone());
        self.show_sel();
        true
    }

    fn char(&mut self, _: &mut App, ch: char) -> bool {
        if ch.is_control() || self.rows.is_empty() || ch == ' ' && self.search.is_none() {
            return false;
        }
        self.find_typed(ch);
        true
    }

    fn wheel(&mut self, a: &mut App, x: f32, y: f32, lines: f32) {
        if self.tree.contains(x, y) {
            self.scroll = (self.scroll + lines * ROW_H).max(0.0);
        } else if self.area.contains(x, y) {
            if a.con.service.is_some() || self.log_id != 0 {
                console_wheel(a, T, lines);
            } else {
                self.detail_scroll = (self.detail_scroll + lines * ROW_H).clamp(0.0, (self.detail_h - self.area.h).max(0.0));
            }
        }
    }

    fn poll(&mut self, a: &mut App) {
        self.dirty = true;
        if self.hold {
            if a.bottom_tool == Some(Tool::Run) {
                a.bottom_tool = Some(T);
            }
            self.hold = a.prelaunch.is_some();
        }
        docker::poll(self, a);
        if iconic(a) {
            self.docker.suspend();
        }
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}
