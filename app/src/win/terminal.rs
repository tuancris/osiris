use super::{
    app::{App, Focus, Hit},
    gfx::{Align, Font, R},
    input::Mods,
    menu::{Action, MenuItem},
    paint::HEADER_H as HEADER,
    panel::Panel,
    tools::Tool,
};
use crate::{icons, model::run::Notify};
use ide_core::TerminalId;
use ide_terminal::{TerminalInfo, TerminalManager, TerminalOptions};
use parking_lot::Mutex;
use std::{
    any::Any,
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, OnceLock, Weak,
        mpsc::{Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
#[derive(Default)]
struct Screen {
    lines: VecDeque<Vec<char>>,
    x: usize,
    y: usize,
    cols: usize,
    rows: usize,
    closed: bool,
    reply: String,
}
impl Screen {
    fn base(&self) -> usize {
        self.lines.len().saturating_sub(self.rows)
    }
    fn ensure(&mut self) {
        while self.lines.len() <= self.y {
            self.lines.push_back(vec![])
        }
        while self.lines.len() > 3000 {
            self.lines.pop_front();
            self.y = self.y.saturating_sub(1)
        }
    }
}
impl vte::Perform for Screen {
    fn print(&mut self, c: char) {
        if self.x >= self.cols {
            self.x = 0;
            self.y += 1
        }
        self.ensure();
        let line = &mut self.lines[self.y];
        if line.len() <= self.x {
            line.resize(self.x + 1, ' ')
        }
        line[self.x] = c;
        self.x += 1
    }
    fn execute(&mut self, b: u8) {
        match b {
            13 => self.x = 0,
            10 => {
                self.y += 1;
                self.ensure()
            }
            8 => self.x = self.x.saturating_sub(1),
            9 => self.x = ((self.x / 8 + 1) * 8).min(self.cols),
            _ => {}
        }
    }
    fn csi_dispatch(&mut self, params: &vte::Params, inter: &[u8], ignore: bool, c: char) {
        if ignore || !inter.is_empty() {
            return;
        }
        let mut it = params.iter().map(|p| p.first().copied().unwrap_or(0) as usize);
        let k = it.next().unwrap_or(0);
        let n = k.max(1);
        let base = self.base();
        self.ensure();
        match c {
            'n' if k == 6 => {
                use std::fmt::Write;
                let _ = write!(
                    self.reply,
                    "\x1b[{};{}R",
                    self.y.saturating_sub(base).min(self.rows - 1) + 1,
                    self.x.min(self.cols - 1) + 1
                );
            }
            'c' if k == 0 => self.reply.push_str("\x1b[?1;2c"),
            'H' | 'f' => {
                self.y = base + n.min(self.rows) - 1;
                self.x = it.next().unwrap_or(1).clamp(1, self.cols) - 1
            }
            'A' => self.y = self.y.saturating_sub(n).max(base),
            'B' => self.y = (self.y + n).min(base + self.rows - 1),
            'C' => self.x = (self.x + n).min(self.cols - 1),
            'D' => self.x = self.x.saturating_sub(n),
            'G' => self.x = n.min(self.cols) - 1,
            'K' => match k {
                0 => self.lines[self.y].truncate(self.x),
                2 => self.lines[self.y].clear(),
                _ => {}
            },
            'J' if k == 2 || k == 3 => {
                self.lines.clear();
                self.x = 0;
                self.y = 0
            }
            'J' if k == 0 => {
                self.lines.truncate(self.y + 1);
                self.lines[self.y].truncate(self.x)
            }
            'X' => {
                for ch in self.lines[self.y].iter_mut().skip(self.x).take(n) {
                    *ch = ' '
                }
            }
            _ => {}
        }
    }
}
type Link = Arc<OnceLock<(Weak<TerminalManager>, TerminalId)>>;

/// A running shell. Each session owns its manager, so dropping it kills the shell.
struct Session {
    manager: Arc<TerminalManager>,
    info: TerminalInfo,
    screen: Arc<Mutex<Screen>>,
    scroll: usize,
}

/// What a new tab runs. A prepared spare is only handed out for the same key.
#[derive(Clone, PartialEq, Debug)]
struct Key {
    dir: PathBuf,
    shell: Option<String>,
}

const DEFAULT_SIZE: (usize, usize) = (100, 20);

/// Starts the shell. Runs off the UI thread (see [`start`]).
///
/// ConPTY asks for the cursor position (`ESC[6n`) before it lets the shell draw
/// anything. The reply is written from the output thread itself, so the shell
/// never waits for the UI thread to wake up.
fn spawn(key: &Key, (cols, rows): (usize, usize), notify: Notify) -> Result<Session, String> {
    let manager = Arc::new(TerminalManager::new());
    let screen = Arc::new(Mutex::new(Screen { cols, rows, ..Default::default() }));
    let link: Link = Default::default();
    let (dst, end, done, answer) = (screen.clone(), screen.clone(), notify.clone(), link.clone());
    let parser = std::cell::RefCell::new(vte::Parser::new());
    let options = TerminalOptions {
        cwd: key.dir.clone().into(),
        shell: key.shell.clone(),
        args: vec![],
        env: Default::default(),
        cols: cols as u16,
        rows: rows as u16,
        // Like OpenIDEA: PowerShell gets `-ExecutionPolicy Bypass` (npm.ps1 and other
        // script shims run) and starts without the logo banner.
        shell_integration: true,
    };
    let info = manager
        .spawn(
            options,
            ("native".into(), "win".into()),
            Arc::new(|_| {}),
            Box::new(move |s| {
                let reply = {
                    let mut sc = dst.lock();
                    parser.borrow_mut().advance(&mut *sc, s.as_bytes());
                    // Until the id is known the reply stays queued; `spawn` flushes it.
                    if answer.get().is_some() { std::mem::take(&mut sc.reply) } else { String::new() }
                };
                if !reply.is_empty()
                    && let Some((m, id)) = answer.get()
                    && let Some(m) = m.upgrade()
                {
                    let _ = m.write(*id, &reply);
                }
                notify()
            }),
            Some(Arc::new(move |_| {
                end.lock().closed = true;
                done()
            })),
        )
        .map_err(|e| e.to_string())?;
    let _ = link.set((Arc::downgrade(&manager), info.id));
    let queued = std::mem::take(&mut screen.lock().reply);
    if !queued.is_empty() {
        let _ = manager.write(info.id, &queued);
    }
    Ok(Session { manager, info, screen, scroll: 0 })
}

enum State {
    Starting(Receiver<Result<Session, String>>),
    Ready(Session),
    Failed(String),
}

fn start(key: Key, size: (usize, usize), notify: Notify) -> State {
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new().name("osiris-term-start".into()).spawn(move || {
        let result = spawn(&key, size, notify.clone());
        if tx.send(result).is_ok() {
            notify()
        }
    });
    match spawned {
        Ok(_) => State::Starting(rx),
        Err(e) => State::Failed(e.to_string()),
    }
}

struct Tab {
    name: String,
    state: State,
    /// Keys typed before the shell was up.
    input: String,
}
impl Tab {
    fn poll(&mut self) {
        let State::Starting(rx) = &self.state else { return };
        self.state = match rx.try_recv() {
            Ok(Ok(s)) => {
                if !self.input.is_empty() {
                    let _ = s.manager.write(s.info.id, &std::mem::take(&mut self.input));
                }
                State::Ready(s)
            }
            Ok(Err(e)) => State::Failed(e),
            Err(TryRecvError::Disconnected) => State::Failed("Terminal startup interrupted".into()),
            Err(TryRecvError::Empty) => return,
        };
    }
    fn alive(&self) -> bool {
        match &self.state {
            State::Starting(_) => true,
            State::Ready(s) => !s.screen.lock().closed,
            State::Failed(_) => false,
        }
    }
    fn starting(&self) -> bool {
        matches!(self.state, State::Starting(_))
    }
}

/// "Local", "Local (2)", … like OpenIDEA's `nextTabName`.
fn next_name(existing: &[&str], base: &str) -> String {
    if !existing.contains(&base) {
        return base.into();
    }
    (2..).map(|i| format!("{base} ({i})")).find(|n| !existing.contains(&n.as_str())).unwrap_or_default()
}

/// A spare shell older than this is dropped while the Terminal is hidden.
const SPARE_TTL: Duration = Duration::from_secs(30);

const A_NEW: u32 = 1;
const H_BODY: u32 = 3;
const H_SESSIONS: u32 = 4;
const A_OPTIONS: u32 = 5;
const A_CLOSE: u32 = 6;
const A_CLOSE_ALL: u32 = 7;
const A_CLOSE_OTHERS: u32 = 8;
const H_TAB: u32 = 100;
const H_CLOSE: u32 = 200;
const A_SHELL: u32 = 300;
const A_TAB_CLOSE: u32 = 400;
const A_TAB_OTHERS: u32 = 500;

#[derive(Default)]
pub struct Terminal {
    tabs: Vec<Tab>,
    active: usize,
    /// A shell started ahead of time so New Tab shows a prompt at once.
    spare: Option<(Key, Tab, Instant)>,
    want_spare: bool,
    size: (usize, usize),
    shells: Vec<String>,
    pub git: bool,
    watch: bool,
}
impl Terminal {
    fn size(&self) -> (usize, usize) {
        if self.size.0 == 0 { DEFAULT_SIZE } else { self.size }
    }
    fn configured_shell() -> Option<String> {
        crate::state::get("terminal.shell").filter(|s| !s.trim().is_empty())
    }
    fn default_key(a: &App) -> Key {
        Key { dir: a.project.clone().unwrap_or_else(|| a.terminal_cwd()), shell: Self::configured_shell() }
    }
    fn prepare(&mut self, a: &App) {
        if self.spare.is_none() {
            let key = Self::default_key(a);
            let tab = Tab { name: String::new(), state: start(key.clone(), self.size(), a.notify()), input: String::new() };
            self.spare = Some((key, tab, Instant::now()));
        }
    }
    /// The pointer is on the Terminal stripe button: start the first shell before the click.
    pub fn prewarm(&mut self, a: &App) {
        if self.tabs.is_empty() {
            self.prepare(a)
        }
    }
    fn take_spare(&mut self, key: &Key) -> Option<State> {
        let (k, mut tab, _) = self.spare.take()?;
        tab.poll();
        (k == *key && tab.alive()).then_some(tab.state)
    }
    pub fn release_spare(&mut self) {
        self.want_spare = false;
        self.spare = None;
    }
    /// Called periodically while the Terminal tool window is hidden.
    pub fn hidden_tick(&mut self) {
        if self.spare.as_ref().is_some_and(|(_, _, at)| at.elapsed() > SPARE_TTL) {
            self.spare = None;
        }
    }
    fn new_tab(&mut self, a: &mut App, shell: Option<String>, name: Option<String>) {
        let dir = a.ide.term_cwd.take().or_else(|| a.project.clone()).unwrap_or_else(|| a.terminal_cwd());
        let key = Key { dir, shell: shell.or_else(Self::configured_shell) };
        let state = self.take_spare(&key).unwrap_or_else(|| start(key, self.size(), a.notify()));
        let name = name.unwrap_or_else(|| {
            let names: Vec<&str> = self.tabs.iter().map(|t| t.name.as_str()).collect();
            next_name(&names, "Local")
        });
        self.tabs.push(Tab { name, state, input: String::new() });
        self.active = self.tabs.len() - 1;
        self.want_spare = true;
        self.git = false;
        a.focus = Focus::Panel(Tool::Terminal);
        self.poll_spare(a);
    }
    /// Keeps one spare shell ready once the first tab has its prompt, so the
    /// spare never slows that tab down.
    fn poll_spare(&mut self, a: &App) {
        if let Some((_, tab, _)) = &mut self.spare {
            tab.poll();
            if !tab.alive() {
                self.spare = None;
            }
        }
        if !self.tabs.iter().any(Tab::alive) && !self.git {
            self.spare = None;
            return;
        }
        let busy = self.tabs.iter().any(|t| {
            t.starting() || matches!(&t.state, State::Ready(s) if s.screen.lock().lines.is_empty())
        });
        if self.want_spare && !busy {
            self.want_spare = false;
            self.prepare(a);
        }
    }
    fn close(&mut self, a: &mut App, keep: impl Fn(usize) -> bool) {
        let mut i = 0;
        self.tabs.retain(|_| {
            i += 1;
            keep(i - 1)
        });
        self.active = self.active.min(self.tabs.len().saturating_sub(1));
        if self.tabs.is_empty() {
            self.release_spare();
            if !self.git {
                a.hide_tool(Tool::Terminal);
            }
        }
    }
    fn close_tab(&mut self, a: &mut App, i: usize) {
        if i == self.tabs.len() {
            a.terminal.stop();
            a.terminal.console.lock().title.clear();
            self.git = false;
            if self.tabs.is_empty() {
                a.hide_tool(Tool::Terminal);
            }
        } else {
            self.close(a, |j| j != i)
        }
    }
    fn send(&mut self, s: &str) -> bool {
        if self.git {
            return false;
        }
        let Some(tab) = self.tabs.get_mut(self.active) else { return false };
        match &mut tab.state {
            State::Starting(_) => {
                tab.input.push_str(s);
                true
            }
            State::Ready(t) => {
                t.scroll = 0;
                t.manager.write(t.info.id, s).is_ok()
            }
            State::Failed(_) => false,
        }
    }
    pub fn git_output(&mut self) {
        self.git = true;
        self.watch = true
    }
    fn names(&self, a: &App) -> Vec<String> {
        let mut names: Vec<String> = self.tabs.iter().map(|t| t.name.clone()).collect();
        if self.git || !a.terminal.console.lock().title.is_empty() {
            names.push("Git".into())
        }
        names
    }
    fn selected(&self) -> usize {
        if self.git { self.tabs.len() } else { self.active }
    }
    fn options_menu(&self, t: Tool) -> Vec<MenuItem> {
        let any = !self.tabs.is_empty();
        vec![
            MenuItem::new("New Tab", Action::Panel(t, A_NEW)).icon(icons::ADD).key("Ctrl+Shift+T"),
            MenuItem::sep(),
            MenuItem::new("Close Tab", Action::Panel(t, A_CLOSE)).icon(icons::CLOSE).enabled(any || self.git),
            MenuItem::new("Close All Tabs", Action::Panel(t, A_CLOSE_ALL)).enabled(any),
            MenuItem::new("Close Other Tabs", Action::Panel(t, A_CLOSE_OTHERS)).enabled(self.tabs.len() > 1),
            MenuItem::sep(),
            MenuItem::new("Settings", Action::Settings(Some("Terminal".into()))).icon(icons::SETTINGS16),
        ]
    }
    /// One compact header tab, OpenIDEA's `Tabs variant="compact"`: 10px padding, the
    /// selected tab filled and outlined, its close button inside.
    fn header_tab(a: &mut App, t: Tool, x: f32, cy: f32, label: &str, i: usize, selected: bool) -> f32 {
        let th = a.theme;
        let lw = a.gfx.measure(label, Font::Ui13);
        let w = if selected { 10.0 + lw + 4.0 + 16.0 + 2.0 } else { 10.0 + lw + 10.0 };
        let r = R::new(x, cy - 11.0, w, 22.0);
        let h = Hit::Panel(t, H_TAB + i as u32);
        if selected {
            let focused = a.focus == Focus::Panel(t);
            let (bg, border) = match (th.dark, focused) {
                (true, true) => (0x233558ff, 0x2e4d89ff),
                (true, false) => (0x26282cff, 0x40434aff),
                (false, true) => (0xe3ebfeff, 0xa7c5ffff),
                (false, false) => (0xe9eaeeff, 0xd1d3d9ff),
            };
            a.gfx.fill_round(r, 6.0, bg);
            a.gfx.stroke_round(r, 6.0, border, 1.0);
        } else if a.hover_is(h) {
            a.gfx.fill_round(r, 6.0, th.toolbar_hover);
        }
        a.gfx.text(label, R::new(r.x + 10.0, r.y, lw + 2.0, r.h), Font::Ui13, th.fg_strong, Align::Left);
        a.push_hit(r, h);
        if selected {
            let c = R::new(r.x + 10.0 + lw + 4.0, cy - 8.0, 16.0, 16.0);
            let ch = Hit::Panel(t, H_CLOSE + i as u32);
            if a.hover_is(ch) {
                a.gfx.fill_round(c, 3.0, th.toolbar_hover);
            }
            a.gfx.icon(icons::CLOSE, th.dark, c.x + 2.0, c.y + 2.0, 12.0);
            a.push_hit(c, ch);
        }
        w
    }
    fn header_button(a: &mut App, t: Tool, x: f32, cy: f32, ic: icons::Icon, id: u32) -> f32 {
        let r = R::new(x, cy - 11.0, 22.0, 22.0);
        let h = Hit::Panel(t, id);
        a.button_bg(r, h, 4.0);
        a.gfx.icon(ic, a.theme.dark, r.x + 3.0, r.y + 3.0, 16.0);
        a.push_hit(r, h);
        r.w
    }
}
impl Panel for Terminal {
    fn actions(&self, _: &App) -> Vec<(u32, icons::Icon, &'static str)> {
        vec![(A_OPTIONS, icons::MORE_V, "Options")]
    }
    /// OpenIDEA's Terminal header: the title, the session tabs, then New Tab (+)
    /// and New Predefined Session (˅) right after the last tab.
    fn header(&mut self, a: &mut App, t: Tool, r: R) -> bool {
        let cy = r.y + 8.5 + 12.0;
        let title = t.title();
        let tw = a.gfx.measure(title, Font::Ui13Bold);
        a.gfx.text(title, R::new(r.x + 12.0, r.y + 8.5, tw + 2.0, 24.0), Font::Ui13Bold, a.theme.fg_strong, Align::Left);
        let mut x = r.x + 12.0 + tw + 10.0;
        let right = r.r() - 8.0 - 2.0 * 28.0;
        a.gfx.clip(R::new(r.x, r.y, (right - r.x).max(0.0), HEADER));
        let names = self.names(a);
        let selected = self.selected();
        for (i, name) in names.iter().enumerate() {
            x += Self::header_tab(a, t, x, cy, name, i, i == selected) + 2.0;
        }
        x += 2.0;
        x += Self::header_button(a, t, x, cy, icons::ADD, A_NEW) + 2.0;
        Self::header_button(a, t, x, cy, icons::CHEVRON_DOWN, H_SESSIONS);
        a.gfx.unclip();
        true
    }
    fn action(&mut self, a: &mut App, id: u32) {
        let t = Tool::Terminal;
        match id {
            A_NEW => self.new_tab(a, None, None),
            A_OPTIONS => {
                let items = self.options_menu(t);
                let r = a.hit_rect(Hit::PanelAction(t, A_OPTIONS));
                a.open_menu(items, r.x, r.b() + 2.0);
            }
            A_CLOSE => {
                let i = self.selected();
                self.close_tab(a, i)
            }
            A_CLOSE_ALL => self.close(a, |_| false),
            A_CLOSE_OTHERS => {
                let keep = self.active;
                self.close(a, |j| j == keep)
            }
            A_TAB_CLOSE..A_TAB_OTHERS => self.close_tab(a, (id - A_TAB_CLOSE) as usize),
            A_TAB_OTHERS..600 => {
                let keep = (id - A_TAB_OTHERS) as usize;
                self.active = keep;
                self.close(a, |j| j == keep)
            }
            A_SHELL..A_TAB_CLOSE => {
                if let Some(shell) = self.shells.get((id - A_SHELL) as usize).cloned() {
                    let name = std::path::Path::new(&shell).file_stem().map(|s| s.to_string_lossy().into_owned());
                    self.new_tab(a, Some(shell), name)
                }
            }
            _ => {}
        }
    }
    fn opened(&mut self, a: &mut App) {
        if a.ide.term_cwd.is_some() || self.tabs.is_empty() {
            self.new_tab(a, None, None)
        } else {
            self.git = false;
            self.want_spare = true;
            self.poll_spare(a);
        }
    }
    fn poll(&mut self, a: &mut App) {
        for tab in &mut self.tabs {
            tab.poll();
        }
        self.poll_spare(a);
        if self.watch && !a.terminal.is_running() {
            self.watch = false;
            for tool in [Tool::Commit, Tool::Git] {
                a.with_panel(tool, |p, a| p.opened(a));
            }
        }
    }
    fn paint(&mut self, a: &mut App, t: Tool, b: R) {
        a.gfx.clip(b);
        // OpenIDEA's `.output`: 6px top and 8px left padding.
        let r = R::new(b.x + 8., b.y + 6., (b.w - 16.).max(1.), (b.h - 8.).max(1.));
        let lh = a.gfx.line_h.max(12.);
        let cw = a.gfx.char_w.max(4.);
        let rows = (r.h / lh).max(1.) as usize;
        let cols = (r.w / cw).max(2.) as usize;
        self.size = (cols, rows);
        if self.git {
            let con = a.terminal.console.clone();
            a.paint_console(r, &con.lock().lines, None)
        } else if let Some(tab) = self.tabs.get_mut(self.active) {
            match &mut tab.state {
                State::Ready(tab) => {
                    let mut s = tab.screen.lock();
                    if !s.lines.is_empty() && (s.cols, s.rows) != (cols, rows) {
                        s.cols = cols;
                        s.rows = rows;
                        drop(s);
                        let _ = tab.manager.resize(tab.info.id, cols as u16, rows as u16);
                        s = tab.screen.lock()
                    }
                    tab.scroll = tab.scroll.min(s.base());
                    let start = s.base() - tab.scroll;
                    for (i, line) in s.lines.iter().skip(start).take(rows).enumerate() {
                        a.gfx.text(
                            &line.iter().collect::<String>(),
                            R::new(r.x, r.y + i as f32 * lh, r.w, lh),
                            Font::Code,
                            a.theme.fg_strong,
                            Align::Left,
                        )
                    }
                    if s.closed {
                        a.gfx.text(
                            "Process finished",
                            R::new(r.x, r.b() - lh, r.w, lh),
                            Font::Ui13,
                            a.theme.fg_muted,
                            Align::Right,
                        )
                    } else if a.caret_on && a.focus == Focus::Panel(t) && s.y >= start && s.y < start + rows {
                        a.gfx.fill(R::new(r.x + s.x as f32 * cw, r.y + (s.y - start) as f32 * lh, 2., lh), a.theme.caret)
                    }
                }
                State::Failed(e) => {
                    let e = e.clone();
                    a.ui_empty(r, &e, &[])
                }
                State::Starting(_) => {}
            }
            a.push_hit(r, Hit::Panel(t, H_BODY))
        } else {
            a.ui_empty(r, "No active sessions", &[])
        }
        a.gfx.unclip()
    }
    fn click(&mut self, a: &mut App, id: u32, _: f32, _: f32, _: u32) {
        let t = Tool::Terminal;
        match id {
            A_NEW => self.new_tab(a, None, None),
            H_SESSIONS => {
                self.shells = ide_terminal::available_shells();
                let mut items: Vec<MenuItem> = self
                    .shells
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let name = std::path::Path::new(s).file_stem().map(|n| n.to_string_lossy().into_owned());
                        MenuItem::new(name.unwrap_or_else(|| s.clone()), Action::Panel(t, A_SHELL + i as u32))
                            .icon(icons::TERMINAL)
                    })
                    .collect();
                items.push(MenuItem::sep());
                items.push(MenuItem::new("Settings", Action::Settings(Some("Terminal".into()))).icon(icons::SETTINGS16));
                let r = a.hit_rect(Hit::Panel(t, H_SESSIONS));
                a.open_menu(items, r.x, r.b() + 2.0);
            }
            H_TAB..H_CLOSE => {
                let i = (id - H_TAB) as usize;
                self.git = i == self.tabs.len();
                if i < self.tabs.len() {
                    self.active = i
                }
                a.focus = Focus::Panel(t);
            }
            H_CLOSE..A_SHELL => self.close_tab(a, (id - H_CLOSE) as usize),
            _ => {}
        }
    }
    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        let t = Tool::Terminal;
        if let H_TAB..H_CLOSE = id {
            let i = id - H_TAB;
            let items = vec![
                MenuItem::new("Close Tab", Action::Panel(t, A_TAB_CLOSE + i)).icon(icons::CLOSE),
                MenuItem::new("Close All Tabs", Action::Panel(t, A_CLOSE_ALL)),
                MenuItem::new("Close Other Tabs", Action::Panel(t, A_TAB_OTHERS + i))
                    .enabled(self.tabs.len() > 1 && (i as usize) < self.tabs.len()),
            ];
            a.open_menu(items, x, y);
        }
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, l: f32) {
        if let Some(Tab { state: State::Ready(s), .. }) = self.tabs.get_mut(self.active) {
            s.scroll = (s.scroll as f32 - l).max(0.) as usize
        }
    }
    fn key(&mut self, a: &mut App, v: u16, m: &Mods) -> bool {
        if self.git {
            return false;
        }
        let data = match VIRTUAL_KEY(v) {
            VK_T if m.ctrl && m.shift => {
                self.new_tab(a, None, None);
                return true;
            }
            VK_C if m.ctrl => "\x03",
            VK_D if m.ctrl => "\x04",
            VK_L if m.ctrl => "\x0c",
            VK_V if m.ctrl => {
                return super::sys::clipboard_get(a.hwnd)
                    .is_some_and(|s| self.send(&s.replace("\r\n", "\r").replace('\n', "\r")));
            }
            VK_RETURN => "\r",
            VK_BACK => "\x7f",
            VK_TAB => "\t",
            VK_UP => "\x1b[A",
            VK_DOWN => "\x1b[B",
            VK_RIGHT => "\x1b[C",
            VK_LEFT => "\x1b[D",
            VK_HOME => "\x1b[H",
            VK_END => "\x1b[F",
            VK_DELETE => "\x1b[3~",
            _ => return false,
        };
        self.send(data)
    }
    fn char(&mut self, _: &mut App, c: char) -> bool {
        self.send(&c.to_string())
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &Session) -> String {
        s.screen.lock().lines.iter().map(|l| l.iter().collect::<String>()).collect::<Vec<_>>().join("\n")
    }
    fn wait(s: &Session, needle: &str, since: Instant) -> Duration {
        loop {
            if text(s).contains(needle) {
                return since.elapsed();
            }
            assert!(since.elapsed() < Duration::from_secs(15), "no {needle:?} in:\n{}", text(s));
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn key(shell: &str) -> Key {
        Key { dir: std::env::temp_dir(), shell: Some(shell.into()) }
    }

    #[test]
    fn shell_persists() {
        let t = spawn(&key("cmd.exe"), DEFAULT_SIZE, Arc::new(|| {})).unwrap();
        t.manager.write(t.info.id, "set OSIRIS_QA=works\r").unwrap();
        t.manager.write(t.info.id, "echo result-%OSIRIS_QA%\r").unwrap();
        wait(&t, "result-works", Instant::now());
    }

    /// The cursor-position reply goes out from the output thread: nobody polls
    /// the session here, yet PowerShell reaches its prompt and runs a command.
    #[test]
    fn powershell_ready_without_ui_thread() {
        let since = Instant::now();
        let t = spawn(&key("powershell.exe"), DEFAULT_SIZE, Arc::new(|| {})).unwrap();
        let prompt = wait(&t, "PS ", since);
        t.manager.write(t.info.id, "Write-Output ('osiris-' + (40+2))\r").unwrap();
        let ran = wait(&t, "osiris-42", since);
        eprintln!("powershell prompt {prompt:?}, first command {ran:?}");
        assert!(!text(&t).contains("Copyright"), "banner shown:\n{}", text(&t));
        assert!(prompt < Duration::from_secs(3), "prompt took {prompt:?}");
    }

    #[test]
    fn conpty_handshake() {
        let mut screen = Screen { cols: 100, rows: 20, ..Default::default() };
        let mut parser = vte::Parser::new();
        parser.advance(&mut screen, b"\x1b[1t\x1b[6");
        parser.advance(&mut screen, b"n\x1b[c\x1b[3;5H\x1b[6n");
        assert_eq!(screen.reply, "\x1b[1;1R\x1b[?1;2c\x1b[3;5R");
    }

    #[test]
    fn input_while_starting() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut term = Terminal::default();
        term.tabs.push(Tab { name: "Local".into(), state: State::Starting(rx), input: String::new() });
        assert!(term.send("set /a 1324+4321\r"));
        tx.send(spawn(&key("cmd.exe"), DEFAULT_SIZE, Arc::new(|| {}))).unwrap();
        term.tabs[0].poll();
        let State::Ready(s) = &term.tabs[0].state else { panic!("not ready") };
        wait(s, "5645", Instant::now());
    }

    #[test]
    fn spare_is_reused_only_for_the_same_shell_and_dir() {
        let k = key("cmd.exe");
        let mut term = Terminal::default();
        let spare = |k: &Key| Tab { name: String::new(), state: start(k.clone(), DEFAULT_SIZE, Arc::new(|| {})), input: String::new() };
        term.spare = Some((k.clone(), spare(&k), Instant::now()));
        // Still starting is fine: it is further along than a new shell.
        assert!(term.take_spare(&k).is_some());
        assert!(term.spare.is_none());
        term.spare = Some((k.clone(), spare(&k), Instant::now()));
        assert!(term.take_spare(&Key { dir: k.dir.join("other"), ..k.clone() }).is_none());
        term.spare = Some((k.clone(), spare(&k), Instant::now()));
        assert!(term.take_spare(&key("powershell.exe")).is_none());
        let mut dead = spare(&k);
        while dead.starting() {
            dead.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        if let State::Ready(s) = &dead.state {
            s.screen.lock().closed = true;
        }
        term.spare = Some((k.clone(), dead, Instant::now()));
        assert!(term.take_spare(&k).is_none());
    }

    /// A tab taken from a warm spare already shows its prompt.
    #[test]
    fn new_tab_from_spare_is_instant() {
        let k = key("powershell.exe");
        let mut term = Terminal::default();
        let mut tab = Tab { name: String::new(), state: start(k.clone(), DEFAULT_SIZE, Arc::new(|| {})), input: String::new() };
        let since = Instant::now();
        loop {
            tab.poll();
            if let State::Ready(s) = &tab.state
                && text(s).contains("PS ")
            {
                break;
            }
            assert!(since.elapsed() < Duration::from_secs(15));
            std::thread::sleep(Duration::from_millis(5));
        }
        term.spare = Some((k.clone(), tab, Instant::now()));
        let click = Instant::now();
        let State::Ready(s) = term.take_spare(&k).unwrap() else { panic!("not ready") };
        assert!(text(&s).contains("PS "));
        assert!(click.elapsed() < Duration::from_millis(50), "{:?}", click.elapsed());
    }

    #[test]
    fn tab_names_follow_openidea() {
        assert_eq!(next_name(&[], "Local"), "Local");
        assert_eq!(next_name(&["Local"], "Local"), "Local (2)");
        assert_eq!(next_name(&["Local", "Local (2)"], "Local"), "Local (3)");
        assert_eq!(next_name(&["Local (2)"], "Local"), "Local");
    }
}
