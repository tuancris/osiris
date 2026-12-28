//! The Terminal tool window: shells in tabs, side by side when split. `screen` interprets the
//! shell's output, `view` draws it, `keys` encodes input, `find` is the find bar and `layout`
//! the split tree.

use super::{
    app::{App, Drag, Focus, Hit},
    dialogs::ConfirmDialog,
    gfx::{Align, Font, R},
    input::{Mods, mods},
    menu::{Action, MenuItem},
    paint::HEADER_H as HEADER,
    panel::Panel,
    sys,
    tools::Tool,
    ui::TextField,
};
use crate::{icons, model::run::Notify, state::options};
use ide_core::TerminalId;
use ide_terminal::{TerminalInfo, TerminalManager, TerminalOptions};
use parking_lot::Mutex;
use std::{
    any::Any,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock, Weak,
        mpsc::{Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

mod find;
mod keys;
mod layout;
mod screen;
#[cfg(test)]
mod tests;
mod view;

use find::Find;
pub use keys::claims;
use layout::{Divider, Node};
use screen::Screen;
pub use view::ansi_color;
use view::{Paint, Target, View};

type Link = Arc<OnceLock<(Weak<TerminalManager>, TerminalId)>>;

/// A running shell. Each session owns its manager, so dropping it kills the shell.
struct Session {
    manager: Arc<TerminalManager>,
    info: TerminalInfo,
    screen: Arc<Mutex<Screen>>,
    view: View,
    since: Instant,
}
impl Session {
    fn write(&self, s: &str) -> bool {
        !s.is_empty() && self.manager.write(self.info.id, s).is_ok()
    }
}

/// What a new tab runs. A prepared spare is only handed out for the same key.
#[derive(Clone, PartialEq, Debug, Default)]
struct Key {
    args: Vec<String>,
    dir: PathBuf,
    shell: Option<String>,
    /// The project's virtual environment, activated in the shell.
    venv: Option<PathBuf>,
}

const DEFAULT_SIZE: (usize, usize) = (100, 20);

/// The virtual environment of the project's interpreter.
fn venv_of(project: &Path) -> Option<PathBuf> {
    let python = crate::model::run::python_for(project);
    let dir = python.parent()?.parent()?;
    dir.join("pyvenv.cfg").is_file().then(|| dir.to_path_buf())
}

/// Arguments and environment that start `shell` with `venv` active.
fn activate(shell: &str, venv: &Path) -> (Vec<String>, Option<PathBuf>) {
    let name = Path::new(shell).file_stem().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let bin = venv.join(if cfg!(windows) { "Scripts" } else { "bin" });
    let script = match name.as_str() {
        "cmd" => bin.join("activate.bat"),
        "powershell" | "pwsh" => bin.join("Activate.ps1"),
        "bash" | "zsh" => bin.join("activate"),
        _ => return (vec![], None),
    };
    if !script.is_file() {
        (vec![], None)
    } else if name == "cmd" {
        (vec!["/k".into(), script.to_string_lossy().into_owned()], None)
    } else {
        // MSYS shells read `C:/dir/file`; backslashes would be escapes to them.
        let path = if name == "bash" { script.to_string_lossy().replace('\\', "/").into() } else { script };
        (vec![], Some(path))
    }
}

/// Starts the shell. Runs off the UI thread (see [`start`]).
///
/// ConPTY asks for the cursor position (`ESC[6n`) before it lets the shell draw
/// anything. The reply is written from the output thread itself, so the shell
/// never waits for the UI thread to wake up.
fn spawn(key: &Key, (cols, rows): (usize, usize), env: std::collections::BTreeMap<String, String>, notify: Notify) -> Result<Session, String> {
    // A launcher can pass its ignore-Ctrl+C flag to the IDE and every shell it starts.
    // Reset that inherited flag before creating the first ConPTY child.
    #[cfg(windows)]
    {
        static RESET: std::sync::Once = std::sync::Once::new();
        RESET.call_once(|| {
            #[link(name = "kernel32")]
            unsafe extern "system" { fn SetConsoleCtrlHandler(handler: usize, ignore: i32) -> i32; }
            // SAFETY: a null handler with FALSE restores normal Ctrl+C processing.
            unsafe { SetConsoleCtrlHandler(0, 0); }
        });
    }
    let manager = Arc::new(TerminalManager::new());
    let screen = Arc::new(Mutex::new(Screen::new(cols, rows)));
    let link: Link = Default::default();
    let (end, done) = (screen.clone(), notify.clone());
    let on_output = output(screen.clone(), link.clone(), notify);
    let mut env = env;
    let mut args = key.args.clone();
    if let Some(venv) = key.venv.as_deref().filter(|_| args.is_empty()) {
        let (a, script) = activate(&key.shell.clone().unwrap_or_else(ide_terminal::default_shell_path), venv);
        args = a;
        if let Some(s) = script {
            env.insert("OSIRIS_ACTIVATE".into(), s.to_string_lossy().into_owned());
        }
    }
    let options = TerminalOptions {
        cwd: key.dir.clone().into(),
        shell: key.shell.clone(),
        // Like OpenIDEA: PowerShell gets `-ExecutionPolicy Bypass` (npm.ps1 and other
        // script shims run) and starts without the logo banner.
        shell_integration: args.is_empty(),
        args,
        env,
        cols: cols as u16,
        rows: rows as u16,
    };
    let info = manager
        .spawn(
            options,
            ("native".into(), "win".into()),
            Arc::new(|_| {}),
            on_output,
            Some(Arc::new(move |code| {
                let mut s = end.lock();
                (s.closed, s.exit) = (true, code);
                drop(s);
                done()
            })),
        )
        .map_err(|e| e.to_string())?;
    Ok(ready(manager, info, screen, link))
}

/// Applies output to the screen and answers the program's queries.
fn output(screen: Arc<Mutex<Screen>>, link: Link, notify: Notify) -> Box<dyn Fn(String) + Send> {
    let parser = std::cell::RefCell::new(vte::Parser::new());
    Box::new(move |s| {
        let reply = {
            let mut sc = screen.lock();
            sc.feed(&mut parser.borrow_mut(), s.as_bytes());
            // Until the id is known the reply stays queued; `ready` flushes it.
            if link.get().is_some() { std::mem::take(&mut sc.reply) } else { String::new() }
        };
        if !reply.is_empty()
            && let Some((m, id)) = link.get()
            && let Some(m) = m.upgrade()
        {
            let _ = m.write(*id, &reply);
        }
        notify()
    })
}

fn ready(manager: Arc<TerminalManager>, info: TerminalInfo, screen: Arc<Mutex<Screen>>, link: Link) -> Session {
    let _ = link.set((Arc::downgrade(&manager), info.id));
    let queued = std::mem::take(&mut screen.lock().reply);
    if !queued.is_empty() {
        let _ = manager.write(info.id, &queued);
    }
    Session { manager, info, screen, view: View::default(), since: Instant::now() }
}

enum State {
    /// A remembered tab that wasn't shown yet: its shell starts when it is.
    Asleep,
    Starting(Receiver<Result<Session, String>>),
    Ready(Session),
    Failed(String),
}

fn start(key: Key, size: (usize, usize), notify: Notify) -> State {
    let (tx, rx) = std::sync::mpsc::channel();
    let env = options().terminal.env.clone();
    let spawned = std::thread::Builder::new().name("osiris-term-start".into()).spawn(move || {
        let result = spawn(&key, size, env, notify.clone());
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
    id: u32,
    name: String,
    /// The name the user gave it.
    custom: Option<String>,
    group: u32,
    state: State,
    /// Keys typed before the shell was up.
    input: String,
    /// How to start it again; `None` for SSH sessions.
    key: Option<Key>,
    /// A command finished while the tab was out of sight.
    unseen: bool,
}
impl Tab {
    fn new(state: State, key: Option<Key>) -> Self {
        Tab { id: 0, name: String::new(), custom: None, group: 1, state, input: String::new(), key, unseen: false }
    }
    fn poll(&mut self) {
        let State::Starting(rx) = &self.state else { return };
        self.state = match rx.try_recv() {
            Ok(Ok(s)) => {
                if !self.input.is_empty() {
                    s.write(&std::mem::take(&mut self.input));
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
            State::Starting(_) | State::Asleep => true,
            State::Ready(s) => !s.screen.lock().closed,
            State::Failed(_) => false,
        }
    }
    fn starting(&self) -> bool {
        matches!(self.state, State::Starting(_))
    }
    fn session(&mut self) -> Option<&mut Session> {
        match &mut self.state {
            State::Ready(s) => Some(s),
            _ => None,
        }
    }
    /// The user's name for it, else the running program's title, else "Local".
    fn title(&self) -> String {
        if let Some(n) = &self.custom {
            return n.clone();
        }
        let mode = options().terminal.app_title_as_tab_name.clone();
        if let State::Ready(s) = &self.state && mode != "off" {
            let s = s.screen.lock();
            if let Some(t) = s.title.as_ref().filter(|_| !s.closed && (mode == "always" || s.running)) {
                let n = t.chars().count();
                if n <= 30 {
                    return t.clone();
                }
                return t.chars().take(14).chain(['…']).chain(t.chars().skip(n - 15)).collect();
            }
        }
        self.name.clone()
    }
    /// The directory the shell is in, as far as it can be told.
    fn dir(&self) -> Option<PathBuf> {
        if let State::Ready(s) = &self.state {
            let s = s.screen.lock();
            if let Some(d) = &s.cwd {
                return Some(PathBuf::from(d));
            }
            if !s.is_alt() && let Some(d) = view::prompt_dir(&s, s.cursor().0) {
                return Some(d);
            }
        }
        self.key.as_ref().map(|k| k.dir.clone())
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
/// Most tabs remembered for a project, and shown in the header.
const MAX_TABS: usize = 100;

const A_NEW: u32 = 1;
const H_SESSIONS: u32 = 4;
const A_OPTIONS: u32 = 5;
pub(super) const A_CLOSE: u32 = 6;
const A_CLOSE_ALL: u32 = 7;
const A_CLOSE_OTHERS: u32 = 8;
const A_RENAME: u32 = 20;
const A_SPLIT_RIGHT: u32 = 21;
const A_SPLIT_DOWN: u32 = 22;
const A_MOVE_RIGHT: u32 = 23;
const A_MOVE_DOWN: u32 = 24;
const A_UNSPLIT: u32 = 25;
const A_COPY: u32 = 26;
const A_PASTE: u32 = 27;
const A_SELECT_ALL: u32 = 28;
const A_CLEAR: u32 = 29;
const A_FIND: u32 = 30;
const A_RESTART: u32 = 31;
const A_COPY_DIR: u32 = 32;
const H_TAB: u32 = 100;
const H_CLOSE: u32 = 200;
const A_SHELL: u32 = 300;
/// New Tab and New Predefined Session in the header of the second and later tab groups.
const H_GROUP_NEW: u32 = 600;
const H_GROUP_SESSIONS: u32 = 700;
const H_BODY: u32 = 10_000;
const H_SCROLL: u32 = 11_000;
const H_DIVIDER: u32 = 12_000;
const H_LINK: u32 = 50_000;
const A_SSH: u32 = 90_000;
const H_RENAME: u32 = 800_020;

/// What the pressed mouse button is doing.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Press {
    #[default]
    None,
    /// Selecting text; a link pressed at this point opens unless the mouse moves.
    Select { x: f32, y: f32, link: Option<usize> },
    /// The program gets the mouse events.
    Program(u8),
    Scroll { grab: f32 },
    Divider(u32),
    Tab(u32),
    Field,
}

/// A tab group on screen: its number, place in the tab order, tab and text area.
#[derive(Clone, Copy)]
struct Pane {
    group: u32,
    tab: usize,
    area: R,
}

#[derive(Default)]
pub struct Terminal {
    find: Option<Find>,
    tabs: Vec<Tab>,
    active: usize,
    layout: Node,
    /// The tab each group shows.
    shown: HashMap<u32, u32>,
    next_id: u32,
    /// A shell started ahead of time so New Tab shows a prompt at once.
    spare: Option<(Key, Tab, Instant)>,
    want_spare: bool,
    size: (usize, usize),
    shells: Vec<String>,
    ssh_ids: Vec<String>,
    pub git: bool,
    watch: bool,
    /// Points added to the font size (Ctrl+wheel, Ctrl+= and Ctrl+-).
    zoom: f32,
    /// Shows the font size after a zoom, until the next key.
    zoomed: bool,
    renaming: Option<(u32, TextField)>,
    press: Press,
    panes: Vec<Pane>,
    dividers: Vec<Divider>,
    /// The project whose tabs these are.
    project: Option<PathBuf>,
    restored: bool,
    saved: String,
    had_focus: bool,
}
impl Terminal {
    fn size(&self) -> (usize, usize) {
        if self.size.0 == 0 { DEFAULT_SIZE } else { self.size }
    }
    fn configured_shell() -> Option<String> {
        crate::state::get("terminal.shell").filter(|s| !s.trim().is_empty())
    }
    fn default_key(a: &App) -> Key {
        let root = a.project.clone().unwrap_or_else(|| a.terminal_cwd());
        let opt = options();
        let path = opt.terminal.start_directory.trim();
        let dir = if path.is_empty() { root } else { root.join(path) };
        Self::key(a, dir, None)
    }
    fn key(a: &App, dir: PathBuf, shell: Option<String>) -> Key {
        Key { dir, args: vec![], shell: shell.or_else(Self::configured_shell), venv: a.project.as_deref().and_then(venv_of) }
    }
    fn prepare(&mut self, a: &App) {
        if self.spare.is_none() {
            let key = Self::default_key(a);
            let tab = Tab::new(start(key.clone(), self.size(), a.notify()), Some(key.clone()));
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

    // ---------------------------------------------------------------- tabs

    fn index(&self, id: u32) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }
    fn group(&self) -> u32 {
        self.tabs.get(self.active).map_or_else(|| self.layout.groups()[0], |t| t.group)
    }
    /// Adds a tab at the end of `group` and shows it.
    fn push(&mut self, a: &mut App, mut tab: Tab, group: u32) {
        self.next_id += 1;
        (tab.id, tab.group) = (self.next_id, group);
        self.tabs.push(tab);
        self.git = false;
        self.select(a, self.tabs.len() - 1);
    }
    fn select(&mut self, a: &mut App, i: usize) {
        let Some(tab) = self.tabs.get(i) else { return };
        if i != self.active {
            self.find = None;
        }
        self.renaming = None;
        self.shown.insert(tab.group, tab.id);
        self.active = i;
        self.wake(a);
        a.focus = Focus::Panel(Tool::Terminal);
    }
    /// Starts the shells of remembered tabs that are on screen now.
    fn wake(&mut self, a: &App) {
        let size = self.size();
        for t in &mut self.tabs {
            if matches!(t.state, State::Asleep) && self.shown.get(&t.group) == Some(&t.id) {
                t.state = start(t.key.clone().unwrap_or_default(), size, a.notify());
            }
        }
    }
    fn auto_name(&self, base: Option<&str>) -> String {
        let names: Vec<&str> = self.tabs.iter().map(|t| t.name.as_str()).collect();
        let opt = options();
        let name = opt.terminal.tab_name.trim();
        next_name(&names, base.unwrap_or(if name.is_empty() { "Local" } else { name }))
    }
    pub fn ssh_tab(&mut self, a: &mut App, id: String, cwd: Option<String>) {
        let Ok(c) = super::ssh::manager().config(&id) else { return };
        if super::ssh::manager().needs_secret(&c) {
            super::ssh::prompt_password(a, c, move |a| {
                a.panel::<Terminal, _>(Tool::Terminal, |p, a| p.ssh_tab(a, id, cwd));
            });
            return;
        }
        let name = if c.name.is_empty() { c.label() } else { c.name };
        let (cols, rows) = self.size();
        let wake = a.notify();
        let (tx, rx) = std::sync::mpsc::channel();
        super::ssh::runtime().spawn(async move {
            let screen = Arc::new(Mutex::new(Screen::new(cols, rows)));
            let (end, done) = (screen.clone(), wake.clone());
            let closed = Arc::new(move || {
                end.lock().closed = true;
                done()
            });
            let result = super::ssh::channel(&id, cwd.as_deref(), cols as u16, rows as u16, closed)
                .await
                .and_then(|(title, ch, feed)| {
                    let manager = Arc::new(TerminalManager::new());
                    let link: Link = Default::default();
                    let out = output(screen.clone(), link.clone(), wake.clone());
                    let info = manager.attach(title, (cols as u16, rows as u16), ch, feed, ("native".into(), "win".into()), Arc::new(|_| {}), out)?;
                    Ok(ready(manager, info, screen, link))
                })
                .map_err(|e| format!("{e} — Check SSH Configurations › Test Connection"));
            let _ = tx.send(result);
            wake()
        });
        let mut tab = Tab::new(State::Starting(rx), None);
        tab.name = name;
        let group = self.group();
        self.push(a, tab, group);
    }
    fn new_tab(&mut self, a: &mut App, shell: Option<String>, name: Option<String>) {
        let dir = a.ide.term_cwd.take().unwrap_or_else(|| Self::default_key(a).dir);
        let key = Self::key(a, dir, shell);
        let group = self.group();
        self.open_key(a, key, name, group)
    }
    pub fn container_tab(&mut self, a: &mut App, dir: PathBuf, up: ide_remote::devcontainer::Up) {
        let args = vec!["exec".into(), "-it".into(), "--user".into(), up.user, "--workdir".into(), up.folder, up.container, "/bin/sh".into(), "-l".into()];
        let group = self.group();
        self.open_key(a, Key { dir, args, shell: Some("docker".into()), venv: None }, Some("Dev Container".into()), group)
    }
    fn open_key(&mut self, a: &mut App, key: Key, name: Option<String>, group: u32) {
        let state = self.take_spare(&key).unwrap_or_else(|| start(key.clone(), self.size(), a.notify()));
        let mut tab = Tab::new(state, Some(key));
        tab.name = self.auto_name(name.as_deref());
        self.push(a, tab, group);
        self.want_spare = true;
        self.poll_spare(a);
        self.save(a);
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
        let busy = self.tabs.iter().any(|t| t.starting() || matches!(&t.state, State::Ready(s) if !s.screen.lock().started));
        if self.want_spare && !busy {
            self.want_spare = false;
            self.prepare(a);
        }
    }

    /// Closes tabs, asking first about each that runs a command.
    fn close(&mut self, a: &mut App, ids: Vec<u32>) {
        for (k, id) in ids.iter().enumerate() {
            let Some(i) = self.index(*id) else { continue };
            let busy = matches!(&self.tabs[i].state, State::Ready(s) if !s.screen.lock().closed && s.manager.is_busy(s.info.id).unwrap_or(false));
            if busy {
                let (id, rest, name) = (*id, ids[k + 1..].to_vec(), self.tabs[i].title());
                a.open_dialog(Box::new(ConfirmDialog::new(
                    &format!("Process '{name}' Is Running"),
                    &format!("Do you want to terminate the process '{name}'?"),
                    "Terminate",
                    move |a| {
                        a.panel::<Terminal, _>(Tool::Terminal, |p, a| {
                            p.remove(a, id);
                            p.close(a, rest)
                        });
                    },
                )));
                return;
            }
            self.remove(a, *id);
        }
        self.save(a);
    }
    fn remove(&mut self, a: &mut App, id: u32) {
        let Some(i) = self.index(id) else { return };
        let group = self.tabs.remove(i).group;
        let was_active = i == self.active;
        if i < self.active {
            self.active -= 1
        }
        if was_active {
            self.find = None;
        }
        if self.shown.get(&group) == Some(&id) {
            // Its right neighbour takes over, else the left one.
            let next = self.tabs[i.min(self.tabs.len())..].iter().chain(self.tabs[..i.min(self.tabs.len())].iter().rev()).find(|t| t.group == group).map(|t| t.id);
            match next {
                Some(n) => {
                    self.shown.insert(group, n);
                }
                None => {
                    self.shown.remove(&group);
                    let neighbour = self.layout.remove(group);
                    if was_active && let Some(i) = neighbour.and_then(|g| self.shown.get(&g)).and_then(|n| self.index(*n)) {
                        self.active = i
                    }
                }
            }
        }
        if was_active && let Some(i) = self.shown.get(&group).and_then(|n| self.index(*n)) {
            self.active = i
        }
        self.active = self.active.min(self.tabs.len().saturating_sub(1));
        self.wake(a);
        if self.tabs.is_empty() {
            self.layout = Node::default();
            self.release_spare();
            if !self.git {
                a.hide_tool(Tool::Terminal);
            }
        }
        self.save(a);
    }
    fn close_git(&mut self, a: &mut App) {
        a.terminal.stop();
        a.terminal.console.lock().title.clear();
        self.git = false;
        if self.tabs.is_empty() {
            a.hide_tool(Tool::Terminal);
        }
    }
    fn close_tab(&mut self, a: &mut App, i: usize) {
        match self.tabs.get(i).map(|t| t.id) {
            Some(id) => self.close(a, vec![id]),
            None => self.close_git(a),
        }
    }
    /// Ids of the tabs in the active tab's group, in order.
    fn neighbours(&self) -> Vec<u32> {
        let g = self.group();
        self.tabs.iter().filter(|t| t.group == g).map(|t| t.id).collect()
    }
    /// Splits the active group. `moving` takes the tab along, else a new shell opens in its directory.
    fn split(&mut self, a: &mut App, down: bool, moving: bool) {
        let Some(tab) = self.tabs.get(self.active) else { return };
        let (id, group) = (tab.id, tab.group);
        if moving && self.neighbours().len() < 2 {
            return;
        }
        self.next_id += 1;
        let new = self.next_id + 1000;
        let key = tab.key.clone().filter(|k| k.args.is_empty()).map(|k| Key { dir: tab.dir().unwrap_or(k.dir.clone()), ..k });
        if !self.layout.split(group, new, down) {
            return;
        }
        if moving {
            let next = self.neighbours().into_iter().rfind(|t| *t != id);
            if let Some(next) = next {
                self.shown.insert(group, next);
            }
            self.tabs[self.active].group = new;
            self.select(a, self.active);
        } else {
            self.open_key(a, key.unwrap_or_else(|| Self::default_key(a)), None, new);
        }
        self.save(a);
    }
    /// Joins the active group with its neighbour.
    fn unsplit(&mut self, a: &mut App) {
        let group = self.group();
        let Some(next) = self.layout.remove(group) else { return };
        self.shown.remove(&group);
        self.tabs.iter_mut().filter(|t| t.group == group).for_each(|t| t.group = next);
        self.select(a, self.active);
        self.save(a);
    }
    /// Moves tab `id` before `before` (or to the end) of `group`.
    fn move_tab(&mut self, a: &mut App, id: u32, group: u32, before: Option<u32>) {
        let Some(from) = self.index(id) else { return };
        let old = self.tabs[from].group;
        let mut tab = self.tabs.remove(from);
        tab.group = group;
        let at = before.and_then(|b| self.index(b)).unwrap_or(self.tabs.len());
        self.tabs.insert(at, tab);
        if old != group {
            match self.tabs.iter().find(|t| t.group == old).map(|t| t.id) {
                Some(next) if self.shown.get(&old) == Some(&id) => {
                    self.shown.insert(old, next);
                }
                Some(_) => {}
                None => {
                    self.shown.remove(&old);
                    self.layout.remove(old);
                }
            }
        }
        self.select(a, at);
        self.save(a);
    }
    fn rename(&mut self, id: u32) {
        if let Some(i) = self.index(id) {
            let mut f = TextField::new(self.tabs[i].title());
            f.anchor = 0;
            self.renaming = Some((id, f));
        }
    }
    fn finish_rename(&mut self, a: &App) {
        if let Some((id, f)) = self.renaming.take() && let Some(i) = self.index(id) {
            self.tabs[i].custom = Some(f.text.trim().to_owned()).filter(|n| !n.is_empty() && *n != self.tabs[i].name);
            self.save(a);
        }
    }
    fn restart(&mut self, a: &App) {
        let size = self.size();
        if let Some(t) = self.tabs.get_mut(self.active) && let Some(key) = t.key.clone() {
            let dir = t.dir().unwrap_or_default();
            t.state = start(if key.args.is_empty() { Key { dir, ..key } } else { key }, size, a.notify());
        }
    }

    // ---------------------------------------------------------------- remembering tabs

    /// Keeps the project's tabs: names, directories, shells and splits; never their output.
    fn save(&mut self, _: &App) {
        let Some(project) = &self.project else { return };
        if !self.restored {
            return;
        }
        let tabs: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| t.key.as_ref().is_some_and(|k| k.args.is_empty()))
            .take(MAX_TABS)
            .map(|t| {
                let k = t.key.as_ref().unwrap();
                serde_json::json!({"id": t.id, "name": t.name, "custom": t.custom, "group": t.group, "dir": t.dir().unwrap_or(k.dir.clone()), "shell": k.shell})
            })
            .collect();
        let v = serde_json::json!({"tabs": tabs, "layout": self.layout.to_json(), "active": self.tabs.get(self.active).map(|t| t.id), "shown": self.shown.values().collect::<std::collections::BTreeSet<_>>()});
        let s = if tabs.is_empty() { "{}".into() } else { v.to_string() };
        if s != self.saved {
            crate::state::set(&format!("terminal.tabs:{}", project.display()), &s);
            self.saved = s;
        }
    }
    fn restore(&mut self, a: &App) {
        if self.restored || a.project.is_none() {
            return;
        }
        self.restored = true;
        self.project = a.project.clone();
        let Some(v) = self.project.as_ref().and_then(|p| crate::state::get(&format!("terminal.tabs:{}", p.display()))).and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()) else { return };
        let layout = Node::from_json(&v["layout"]).unwrap_or_default();
        let groups = layout.groups();
        let mut tabs = Vec::new();
        for t in v["tabs"].as_array().into_iter().flatten().take(MAX_TABS) {
            let (Some(id), Some(name), Some(dir)) = (t["id"].as_u64(), t["name"].as_str(), t["dir"].as_str()) else { continue };
            let dir = Some(PathBuf::from(dir)).filter(|d| d.is_dir()).unwrap_or_else(|| Self::default_key(a).dir);
            let mut tab = Tab::new(State::Asleep, Some(Self::key(a, dir, t["shell"].as_str().map(str::to_owned))));
            tab.id = id as u32;
            tab.name = name.to_owned();
            tab.custom = t["custom"].as_str().map(str::to_owned);
            tab.group = t["group"].as_u64().map(|g| g as u32).filter(|g| groups.contains(g)).unwrap_or(groups[0]);
            tabs.push(tab);
        }
        if tabs.is_empty() || !self.tabs.is_empty() {
            return;
        }
        self.next_id = tabs.iter().map(|t| t.id).chain(groups.iter().copied()).max().unwrap_or(0);
        (self.tabs, self.layout) = (tabs, layout);
        for g in groups {
            let shown = v["shown"].as_array().into_iter().flatten().filter_map(|i| self.index(i.as_u64()? as u32)).find(|i| self.tabs[*i].group == g);
            match shown.or_else(|| self.tabs.iter().position(|t| t.group == g)) {
                Some(i) => {
                    self.shown.insert(g, self.tabs[i].id);
                }
                None => {
                    self.layout.remove(g);
                }
            }
        }
        self.active = v["active"].as_u64().and_then(|i| self.index(i as u32)).unwrap_or(0);
        let t = &self.tabs[self.active];
        self.shown.insert(t.group, t.id);
    }

    // ---------------------------------------------------------------- the active session

    fn session(&mut self) -> Option<&mut Session> {
        if self.git {
            return None;
        }
        self.tabs.get_mut(self.active)?.session()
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
                t.view.scrolled = None;
                t.view.selection = None;
                t.write(s)
            }
            State::Failed(_) | State::Asleep => false,
        }
    }
    fn selection(&mut self) -> Option<String> {
        let s = self.session()?;
        s.view.text(&s.screen.lock())
    }
    fn copy(&mut self, a: &App) -> bool {
        let text = self.selection();
        if let Some(t) = &text {
            sys::clipboard_set(a.hwnd, t);
        }
        text.is_some()
    }
    fn paste(&mut self, a: &App) -> bool {
        let bracketed = self.session().is_some_and(|s| s.screen.lock().bracketed_paste);
        match sys::clipboard_get(a.hwnd) {
            Some(t) if !t.is_empty() => self.send(&keys::paste(&t, bracketed)),
            _ => false,
        }
    }
    fn open_find(&mut self) {
        let seed = self.selection().filter(|s| !s.contains('\n')).map(|s| s.trim().to_owned());
        if self.session().is_none() {
            return;
        }
        match &mut self.find {
            Some(f) => {
                if let Some(s) = seed { f.field.set(s) }
                f.field.anchor = 0;
                f.field.caret = f.field.text.len();
                f.focused = true;
            }
            None => self.find = Some(Find::new(seed.unwrap_or_default())),
        }
        self.search(None);
    }
    /// Refreshes the matches; `step` goes to the next (true) or previous one.
    fn search(&mut self, step: Option<bool>) {
        let Some(mut f) = self.find.take() else { return };
        let id = self.tabs.get(self.active).map_or(0, |t| t.id);
        if let Some(s) = self.session() {
            let screen = s.screen.lock();
            let typed = f.refresh(&screen, id);
            let line = match step {
                Some(forward) => f.step(forward),
                None => f.at().filter(|_| typed),
            };
            if let Some(l) = line {
                s.view.reveal(&screen, l);
            }
        }
        self.find = Some(f);
    }
    fn set_zoom(&mut self, by: f32) {
        self.zoom = if by == 0.0 { 0.0 } else { (self.zoom + by).clamp(-20.0, 24.0) };
        self.zoomed = true;
    }
    pub fn git_output(&mut self) {
        self.git = true;
        self.watch = true
    }
    fn selected(&self) -> usize {
        if self.git { self.tabs.len() } else { self.active }
    }

    // ---------------------------------------------------------------- menus

    fn options_menu(&self, t: Tool) -> Vec<MenuItem> {
        let any = !self.tabs.is_empty();
        let m = |l: &str, id| MenuItem::new(l, Action::Panel(t, id));
        let mut v = vec![
            m("New Tab", A_NEW).icon(icons::ADD).key("Ctrl+Shift+T"),
            MenuItem::sep(),
            m("Rename Session…", A_RENAME).icon(icons::EDIT).enabled(any && !self.git),
            m("Close Tab", A_CLOSE).icon(icons::CLOSE).enabled(any || self.git),
            m("Close All Tabs", A_CLOSE_ALL).enabled(any),
            m("Close Other Tabs", A_CLOSE_OTHERS).enabled(self.neighbours().len() > 1),
            MenuItem::sep(),
        ];
        v.extend(self.split_items(t));
        v.extend([
            MenuItem::sep(),
            MenuItem::new("Settings", Action::Settings(Some("Terminal".into()))).icon(icons::SETTINGS16),
        ]);
        v
    }
    fn split_items(&self, t: Tool) -> Vec<MenuItem> {
        let m = |l: &str, id| MenuItem::new(l, Action::Panel(t, id)).enabled(!self.tabs.is_empty() && !self.git);
        let mut v = vec![m("Split Right", A_SPLIT_RIGHT).icon(icons::SPLIT_RIGHT), m("Split Down", A_SPLIT_DOWN).icon(icons::SPLIT_DOWN)];
        if self.neighbours().len() > 1 {
            v.insert(1, m("Split and Move Right", A_MOVE_RIGHT));
            v.push(m("Split and Move Down", A_MOVE_DOWN));
        }
        if self.layout.groups().len() > 1 {
            v.push(m("Unsplit", A_UNSPLIT));
        }
        v
    }
    fn pane_menu(&mut self, t: Tool) -> Vec<MenuItem> {
        let m = |l: &str, id| MenuItem::new(l, Action::Panel(t, id));
        let selected = self.selection().is_some();
        let tab = self.tabs.get(self.active);
        let mut v = vec![m("Find in Terminal", A_FIND).icon(icons::SEARCH).key("Ctrl+F"), m("New Terminal Tab", A_NEW).icon(icons::ADD).key("Ctrl+Shift+T")];
        if tab.is_some_and(|t| !t.alive() && t.key.is_some()) {
            v.push(m("Restart Session", A_RESTART).icon(icons::RERUN));
        }
        v.extend([
            m("Close Session", A_CLOSE).icon(icons::CLOSE),
            MenuItem::sep(),
            m("Copy", A_COPY).icon(icons::COPY).key("Ctrl+Shift+C").enabled(selected),
            m("Copy Working Directory", A_COPY_DIR).icon(icons::COPY).enabled(tab.is_some_and(|t| t.dir().is_some())),
            m("Paste", A_PASTE).key("Ctrl+Shift+V"),
            m("Select All", A_SELECT_ALL),
            MenuItem::sep(),
            m("Clear Buffer", A_CLEAR),
            MenuItem::sep(),
        ]);
        v.extend(self.split_items(t));
        v
    }
    fn sessions_menu(&mut self, t: Tool) -> Vec<MenuItem> {
        self.shells = ide_terminal::available_shells();
        let name = |s: &str| Path::new(s).file_stem().map_or_else(|| s.to_owned(), |n| n.to_string_lossy().into_owned());
        let mut items: Vec<MenuItem> = Vec::new();
        for (i, s) in self.shells.iter().enumerate() {
            let n = name(s);
            let twice = self.shells.iter().filter(|o| name(o) == n).count() > 1;
            items.push(MenuItem::new(if twice { format!("{n} ({s})") } else { n }, Action::Panel(t, A_SHELL + i as u32)).icon(icons::TERMINAL));
        }
        items.push(MenuItem::sep());
        self.ssh_ids.clear();
        let mut hosts = Vec::new();
        for c in super::ssh::manager().configs() {
            let label = if c.name.is_empty() { c.label() } else { format!("{} ({})", c.name, c.label()) };
            hosts.push(MenuItem::new(label, Action::Panel(t, A_SSH + self.ssh_ids.len() as u32)));
            self.ssh_ids.push(c.id);
        }
        hosts.push(MenuItem::new("SSH Configurations…", Action::Settings(Some("SSH Configurations".into()))));
        items.push(MenuItem::sub("SSH Session…", hosts));
        items.push(MenuItem::new("Browse SSH Host…", Action::Tool(Tool::RemoteHost)));
        items.push(MenuItem::new("Settings", Action::Settings(Some("Terminal".into()))).icon(icons::SETTINGS16));
        items
    }

    // ---------------------------------------------------------------- header

    /// One compact header tab, OpenIDEA's `Tabs variant="compact"`: 10px padding, the
    /// selected tab filled and outlined, its close button inside.
    #[allow(clippy::too_many_arguments)]
    fn header_tab(a: &mut App, t: Tool, x: f32, cy: f32, label: &str, max: f32, i: usize, selected: bool, active: bool, dot: Option<u32>) -> f32 {
        let th = a.theme;
        let lw = a.gfx.measure(label, Font::Ui13).min(max).ceil();
        let dw = if dot.is_some() { 12.0 } else { 0.0 };
        let w = 10.0 + lw + dw + if selected { 4.0 + 16.0 + 2.0 } else { 10.0 };
        let r = R::new(x, cy - 11.0, w, 22.0);
        let h = Hit::Panel(t, H_TAB + i as u32);
        if selected {
            let focused = active && a.focus == Focus::Panel(t);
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
        let color = if dot == Some(th.fg_muted) { th.fg_muted } else { th.fg_strong };
        a.gfx.text(label, R::new(r.x + 10.0, r.y, lw + 2.0, r.h), Font::Ui13, color, Align::Left);
        if let Some(c) = dot {
            a.gfx.ellipse(r.x + 10.0 + lw + 8.0, cy, 3.0, c);
        }
        a.push_hit(r, h);
        if selected {
            let c = R::new(r.x + 10.0 + lw + dw + 4.0, cy - 8.0, 16.0, 16.0);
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
    /// The tabs of group number `k`, then New Tab (+) and New Predefined Session (˅), between
    /// `x` and `right`.
    fn group_header(&self, a: &mut App, t: Tool, k: usize, group: u32, x: f32, right: f32, cy: f32) {
        if right <= x {
            return;
        }
        a.gfx.clip(R::new(x, cy - 12.0, right - x, 24.0));
        let mut tabs: Vec<(usize, String, Option<u32>)> = Vec::new();
        for (i, tab) in self.tabs.iter().enumerate().filter(|(_, t)| t.group == group).take(MAX_TABS) {
            let dot = if !tab.alive() { Some(if matches!(tab.state, State::Failed(_)) { a.theme.danger } else { a.theme.fg_muted }) } else { tab.unseen.then_some(a.theme.accent) };
            tabs.push((i, tab.title(), dot));
        }
        if k == 0 && (self.git || !a.terminal.console.lock().title.is_empty()) {
            tabs.push((self.tabs.len(), "Git".into(), None));
        }
        // Tabs keep their width while they fit, then the longest names shrink.
        let room = right - x - 52.0 - tabs.len() as f32 * 22.0 - 12.0;
        let widths: Vec<f32> = tabs.iter().map(|(_, n, _)| a.gfx.measure(n, Font::Ui13).ceil()).collect();
        let mut max = widths.iter().copied().fold(0.0, f32::max);
        while max > 24.0 && widths.iter().map(|w| w.min(max)).sum::<f32>() > room {
            max -= 4.0
        }
        let mut x = x;
        for (i, name, dot) in &tabs {
            let selected = if self.git { *i == self.tabs.len() || (k > 0 && self.shown.get(&group) == self.tabs.get(*i).map(|t| &t.id)) } else { self.shown.get(&group) == self.tabs.get(*i).map(|t| &t.id) && *i < self.tabs.len() };
            x += Self::header_tab(a, t, x, cy, name, max, *i, selected, *i == self.selected(), *dot) + 2.0;
        }
        x += 2.0;
        let (new, sessions) = if k == 0 { (A_NEW, H_SESSIONS) } else { (H_GROUP_NEW + k as u32, H_GROUP_SESSIONS + k as u32) };
        x += Self::header_button(a, t, x, cy, icons::ADD, new) + 2.0;
        Self::header_button(a, t, x, cy, icons::CHEVRON_DOWN, sessions);
        a.gfx.unclip();
    }
    /// The groups' places in the whole window, header row included.
    fn places(&self, full: R) -> (Vec<(u32, R)>, Vec<Divider>) {
        let (mut g, mut d) = (vec![], vec![]);
        self.layout.layout(full, &mut g, &mut d);
        (g, d)
    }

    fn paint_pane(&mut self, a: &mut App, t: Tool, k: usize, i: usize, b: R) {
        // OpenIDEA's `.output`: 6px top and 8px left padding.
        let r = R::new(b.x + 8., b.y + 6., (b.w - 16.).max(1.), (b.h - 8.).max(1.));
        let active = i == self.active && !self.git;
        let lh = view::line_height(a);
        let cw = a.gfx.term_w * options().terminal.column_width.clamp(1.0, 2.0);
        let size = ((r.w / cw).max(2.) as usize, (r.h / lh).max(1.) as usize);
        if active {
            self.size = size;
        }
        let resizing = matches!(a.drag, Drag::SplitBottom { .. } | Drag::SplitProject { .. } | Drag::SplitRight { .. }) || matches!(self.press, Press::Divider(_));
        let roots: Vec<PathBuf> = self.tabs[i].session().and_then(|s| s.screen.lock().cwd.clone()).map(PathBuf::from).into_iter().chain(self.tabs[i].key.as_ref().map(|k| k.dir.clone())).chain(a.project.clone()).collect();
        let focused = active && a.focus == Focus::Panel(t) && a.active_window;
        let typing = focused && self.renaming.is_none() && !self.find.as_ref().is_some_and(|f| f.focused);
        match &mut self.tabs[i].state {
            State::Ready(session) => {
                let screen = session.screen.clone();
                let mut s = screen.lock();
                s.theme = (a.theme.fg_editor, a.theme.island);
                if !resizing && s.started && (s.cols, s.rows) != size {
                    s.resize(size.0, size.1);
                    session.view.selection = None;
                    drop(s);
                    let _ = session.manager.resize(session.info.id, size.0 as u16, size.1 as u16);
                    s = screen.lock()
                }
                a.push_hit(b, Hit::Panel(t, H_BODY + k as u32));
                let find = self.find.as_ref().filter(|_| active);
                let place = session.view.paint(a, &s, r, Paint {
                    focused,
                    dragging: resizing,
                    cursor: typing && (a.caret_on || !options().terminal.cursor_blink),
                    roots: &roots,
                    matches: find.map_or(&[], |f| &f.matches),
                    current: find.map_or(0, |f| f.current),
                    link_hit: H_LINK + k as u32 * 5000,
                    scroll_hit: Hit::Panel(t, H_SCROLL + k as u32),
                });
                if typing && let Some((x, y)) = place {
                    ime_at(a, x, y, lh);
                }
                if s.closed {
                    let code = s.exit.map_or(String::new(), |c| format!(" with exit code {c}"));
                    a.gfx.text(&format!("Process finished{code}"), R::new(r.x, r.b() - 20.0, r.w - 8.0, 20.0), Font::Ui13, a.theme.fg_muted, Align::Right)
                }
            }
            State::Failed(e) => {
                let e = e.clone();
                a.push_hit(b, Hit::Panel(t, H_BODY + k as u32));
                a.ui_empty(r, &e, &[("Restart Session", Hit::Panel(t, A_RESTART))])
            }
            State::Starting(_) | State::Asleep => a.push_hit(b, Hit::Panel(t, H_BODY + k as u32)),
        }
    }

    // ---------------------------------------------------------------- mouse

    fn pane_at(&self, x: f32, y: f32) -> Option<Pane> {
        self.panes.iter().find(|p| p.area.contains(x, y)).copied()
    }
    /// Hands a mouse event to the program when it asked for them (Shift keeps it here).
    fn to_program(&mut self, button: u8, x: f32, y: f32, press: bool, moved: bool) -> bool {
        let m = mods();
        if m.shift || !options().terminal.mouse_reporting {
            return false;
        }
        let Some(s) = self.session() else { return false };
        let data = {
            let sc = s.screen.lock();
            if sc.mouse == 0 || s.view.scrolled.is_some() {
                return false;
            }
            let (row, col) = s.view.cell_at(&sc, x, y);
            keys::mouse(&sc, button, (col, row.saturating_sub(sc.base())), press, moved, &m)
        };
        if let Some(d) = data {
            s.write(&d);
        }
        true
    }
    fn open_link(&mut self, a: &mut App, id: usize) {
        let Some(pane) = self.panes.get(id / 5000).copied() else { return };
        let link = self.tabs.get_mut(pane.tab).and_then(Tab::session).and_then(|s| s.view.links.get(id % 5000)).map(|l| l.target.clone());
        match link {
            Some(Target::Url(u)) if u.starts_with("http://") || u.starts_with("https://") => super::update::open_url(&u),
            Some(Target::Url(u)) => {
                // `file:///C:/dir/x.py` opens here; other schemes don't.
                if let Some(p) = url::Url::parse(&u).ok().and_then(|u| u.to_file_path().ok()).filter(|p| p.is_file()) {
                    a.goto(&p, 0, 0);
                }
            }
            Some(Target::File(p, line)) => {
                a.goto(&p, line, 0);
                a.ensure_caret_visible();
            }
            None => {}
        }
    }
    fn press_body(&mut self, a: &mut App, x: f32, y: f32, clicks: u32, link: Option<usize>) {
        if link.is_none() && self.to_program(0, x, y, true, false) {
            self.press = Press::Program(0);
            return;
        }
        let shift = mods().shift;
        self.press = Press::Select { x, y, link: link.filter(|_| clicks == 1) };
        let Some(s) = self.session() else { return };
        let screen = s.screen.lock();
        let at = s.view.pos_at(&screen, x, y);
        s.view.clicks = clicks;
        if clicks >= 2 {
            let unit = View::unit(&screen, s.view.cell_at(&screen, x, y), clicks >= 3);
            s.view.anchor = Some(unit);
            s.view.selection = Some(unit);
        } else if shift && let Some((from, _)) = s.view.selection {
            s.view.anchor = Some((from, from));
            s.view.selection = Some((from, at));
        } else {
            s.view.anchor = Some((at, at));
            s.view.selection = None;
        }
        let _ = a;
    }
    fn drag_selection(&mut self, x: f32, y: f32) {
        let Some(s) = self.session() else { return };
        let screen = s.screen.lock();
        let Some((r, anchor)) = s.view.area.zip(s.view.anchor) else { return };
        // Past an edge the text scrolls along.
        if y < r.y || y > r.b() {
            s.view.scroll(&screen, if y < r.y { -1.0 - (r.y - y) / 20.0 } else { 1.0 + (y - r.b()) / 20.0 });
        }
        let to = if s.view.clicks >= 2 {
            View::unit(&screen, s.view.cell_at(&screen, x, y), s.view.clicks >= 3)
        } else {
            let p = s.view.pos_at(&screen, x, y);
            (p, p)
        };
        s.view.selection = Some(if to.0 < anchor.0 { (anchor.1, to.0) } else { (anchor.0, to.1.max(anchor.1)) });
    }
    /// The tab under the pointer, or the group whose header or body it is over.
    fn drag_tab(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        let over = (0..self.tabs.len()).find_map(|i| {
            let r = a.hit_rect(Hit::Panel(Tool::Terminal, H_TAB + i as u32));
            (r.w > 0.0 && r.contains(x, y)).then_some((i, r))
        });
        let Some(from) = self.index(id) else { return };
        match over {
            Some((i, r)) if i != from => {
                let right = x > r.x + r.w / 2.0;
                let same = self.tabs[i].group == self.tabs[from].group;
                // Past the middle of its neighbour, so that tabs of different widths don't flicker.
                if same && (right != (i > from)) {
                    return;
                }
                let (group, target) = (self.tabs[i].group, self.tabs[i].id);
                let before = if right { self.tabs[i + 1..].iter().find(|t| t.group == group && t.id != id).map(|t| t.id) } else { Some(target) };
                self.move_tab(a, id, group, before);
                self.press = Press::Tab(id);
            }
            Some(_) => {}
            None => {
                if let Some(p) = self.pane_at(x, y) && p.group != self.tabs[from].group {
                    self.move_tab(a, id, p.group, None);
                    self.press = Press::Tab(id);
                }
            }
        }
    }
    /// Commands of the Terminal in the keymap and Find Action.
    fn command(c: &str) -> Option<u32> {
        Some(match c {
            "terminal.new" => A_NEW,
            "terminal.find" => A_FIND,
            "terminal.clear" => A_CLEAR,
            "terminal.closeSession" => A_CLOSE,
            "terminal.splitRight" => A_SPLIT_RIGHT,
            "terminal.splitDown" => A_SPLIT_DOWN,
            "terminal.splitAndMoveRight" => A_MOVE_RIGHT,
            "terminal.splitAndMoveDown" => A_MOVE_DOWN,
            "terminal.unsplit" => A_UNSPLIT,
            _ => return None,
        })
    }
}

/// Whether [`run_command`] knows this action.
pub fn supports(c: &str) -> bool {
    Terminal::command(c).is_some()
}
pub fn run_command(a: &mut App, c: &str) {
    let Some(id) = Terminal::command(c) else { return };
    let empty = a.panel::<Terminal, _>(Tool::Terminal, |p, _| p.tabs.is_empty()).unwrap_or(true);
    a.show_tool(Tool::Terminal);
    // Showing the window opened a tab already.
    if id != A_NEW || !empty {
        a.with_panel(Tool::Terminal, |p, a| p.action(a, id));
    }
}

/// Tooltips of the header and find bar buttons.
pub fn tip(id: u32) -> Option<(String, &'static str)> {
    let (text, key) = match id {
        A_NEW | H_GROUP_NEW..H_GROUP_SESSIONS => ("New Tab", "Ctrl+Shift+T"),
        H_SESSIONS | H_GROUP_SESSIONS..800 => ("New Predefined Session", ""),
        find::PREVIOUS => ("Previous Occurrence", "Shift+Enter"),
        find::NEXT => ("Next Occurrence", "Enter"),
        find::CLOSE => ("Close", "Escape"),
        find::OPTIONS => ("Match Case", "Alt+C"),
        800_004 => ("Words", "Alt+W"),
        800_005 => ("Regex", "Alt+X"),
        _ => return None,
    };
    Some((text.into(), key))
}

/// Puts the input method's composition window at the cursor.
#[cfg(windows)]
fn ime_at(a: &App, x: f32, y: f32, h: f32) {
    use std::cell::Cell;
    #[repr(C)]
    struct Form {
        style: u32,
        at: [i32; 2],
        area: [i32; 4],
    }
    #[link(name = "imm32")]
    unsafe extern "system" {
        fn ImmGetContext(hwnd: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        fn ImmReleaseContext(hwnd: *mut std::ffi::c_void, context: *mut std::ffi::c_void) -> i32;
        fn ImmSetCompositionWindow(context: *mut std::ffi::c_void, form: *const Form) -> i32;
    }
    thread_local!(static LAST: Cell<[i32; 2]> = const { Cell::new([-1; 2]) });
    let k = a.gfx.dpi / 96.0;
    let at = [(x * k) as i32, ((y + h * 0.1) * k) as i32];
    if LAST.replace(at) == at {
        return;
    }
    unsafe {
        let context = ImmGetContext(a.hwnd.0 as _);
        if !context.is_null() {
            // CFS_POINT
            ImmSetCompositionWindow(context, &Form { style: 2, at, area: [0; 4] });
            ImmReleaseContext(a.hwnd.0 as _, context);
        }
    }
}
#[cfg(not(windows))]
fn ime_at(_: &App, _: f32, _: f32, _: f32) {}

impl Panel for Terminal {
    fn actions(&self, _: &App) -> Vec<(u32, icons::Icon, &'static str)> {
        vec![(A_OPTIONS, icons::MORE_V, "Options")]
    }
    /// OpenIDEA's Terminal header: the title, then the session tabs of every group that touches
    /// the top; lower groups have a header row of their own.
    fn header(&mut self, a: &mut App, t: Tool, r: R) -> bool {
        let cy = r.y + 8.5 + 12.0;
        let title = t.title();
        let tw = a.gfx.measure(title, Font::Ui13Bold);
        a.gfx.text(title, R::new(r.x + 12.0, r.y + 8.5, tw + 2.0, 24.0), Font::Ui13Bold, a.theme.fg_strong, Align::Left);
        let first = r.x + 12.0 + tw + 10.0;
        let last = r.r() - 8.0 - 2.0 * 28.0;
        let (groups, dividers) = self.places(R::new(r.x, r.y, r.w, 1000.0));
        for (k, (g, p)) in groups.iter().enumerate().filter(|(_, (_, p))| p.y == r.y) {
            self.group_header(a, t, k, *g, if k == 0 { first } else { p.x + 8.0 }, (p.r() - 4.0).min(last), cy);
        }
        for d in dividers.iter().filter(|d| !d.down && d.line.y == r.y) {
            a.gfx.fill(R::new(d.line.x, r.y, 1.0, r.h), a.theme.border);
        }
        true
    }
    fn action(&mut self, a: &mut App, id: u32) {
        let t = Tool::Terminal;
        let active = self.tabs.get(self.active).map(|t| t.id);
        match id {
            A_SSH.. => {
                if let Some(id) = self.ssh_ids.get((id - A_SSH) as usize).cloned() {
                    self.ssh_tab(a, id, None)
                }
            }
            A_NEW => self.new_tab(a, None, None),
            A_OPTIONS => {
                let items = self.options_menu(t);
                let r = a.hit_rect(Hit::PanelAction(t, A_OPTIONS));
                a.open_menu(items, r.x, r.b() + 2.0);
            }
            A_CLOSE => self.close_tab(a, self.selected()),
            A_CLOSE_ALL => self.close(a, self.neighbours()),
            A_CLOSE_OTHERS => self.close(a, self.neighbours().into_iter().filter(|i| Some(*i) != active).collect()),
            A_RENAME => active.into_iter().for_each(|i| self.rename(i)),
            A_SPLIT_RIGHT | A_SPLIT_DOWN => self.split(a, id == A_SPLIT_DOWN, false),
            A_MOVE_RIGHT | A_MOVE_DOWN => self.split(a, id == A_MOVE_DOWN, true),
            A_UNSPLIT => self.unsplit(a),
            A_COPY => {
                self.copy(a);
            }
            A_COPY_DIR => {
                if let Some(d) = self.tabs.get(self.active).and_then(Tab::dir) {
                    sys::clipboard_set(a.hwnd, &d.display().to_string());
                }
            }
            A_PASTE => {
                self.paste(a);
            }
            A_SELECT_ALL => {
                if let Some(s) = self.session() {
                    let sc = s.screen.lock();
                    s.view.selection = Some(((sc.dropped, 0), (sc.used() as u64 - 1 + sc.dropped, sc.cols)));
                }
            }
            A_CLEAR => {
                if let Some(s) = self.session() {
                    (s.view.selection, s.view.scrolled) = (None, None);
                    if cfg!(windows) {
                        // ConPTY keeps its own copy of the screen, which only the shell can clear;
                        // cmd has no key for it.
                        s.screen.lock().clear_scrollback();
                        if !s.info.title.eq_ignore_ascii_case("cmd") {
                            s.write("\x0c");
                        }
                    } else {
                        s.screen.lock().clear();
                    }
                }
            }
            A_FIND => self.open_find(),
            A_RESTART => self.restart(a),
            A_SHELL..H_GROUP_NEW => {
                if let Some(shell) = self.shells.get((id - A_SHELL) as usize).cloned() {
                    let name = Path::new(&shell).file_stem().map(|s| s.to_string_lossy().into_owned());
                    self.new_tab(a, Some(shell), name)
                }
            }
            _ => {}
        }
    }
    fn opened(&mut self, a: &mut App) {
        self.restore(a);
        if a.ide.term_cwd.is_some() || self.tabs.is_empty() {
            self.new_tab(a, None, None)
        } else {
            self.git = false;
            self.want_spare = true;
            self.wake(a);
            self.poll_spare(a);
        }
    }
    fn poll(&mut self, a: &mut App) {
        let visible = [a.left_tool, a.right_tool, a.bottom_tool].contains(&Some(Tool::Terminal));
        let mut ended = Vec::new();
        let mut done = Vec::new();
        for tab in &mut self.tabs {
            tab.poll();
            let shown = visible && a.active_window && self.shown.get(&tab.group) == Some(&tab.id);
            let State::Ready(session) = &tab.state else { continue };
            let mut s = session.screen.lock();
            let code = s.finished.take();
            if code.is_some() || shown {
                tab.unseen = !shown;
            }
            if let Some(code) = code.filter(|_| !shown) {
                done.extend(super::agents::alerts::command_done(&tab.name, code, s.took));
            }
            if std::mem::take(&mut s.bell) && options().terminal.audible_bell && shown && !cfg!(test) {
                beep();
            }
            if let Some(text) = s.clipboard.take() && options().terminal.osc52_clipboard {
                sys::clipboard_set(a.hwnd, &text);
            }
            // A shell that failed right away stays, with what it said.
            if s.closed && tab.key.as_ref().is_some_and(|k| k.args.is_empty()) && options().terminal.close_on_exit && session.since.elapsed() > Duration::from_secs(2) {
                ended.push(tab.id);
            }
        }
        for (title, body, kind) in done {
            a.notice(title, body, kind, vec![("Show".into(), Action::Tool(Tool::Terminal))]);
        }
        for id in ended {
            self.remove(a, id);
        }
        if self.find.is_some() {
            self.search(None);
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
        let th = a.theme;
        a.gfx.clip(b);
        let o = options();
        let (family, size) = if o.terminal.use_editor_font { (None, a.gfx.code_size) } else { (Some(o.terminal.font_family.as_str()), o.terminal.font_size) };
        let size = (size + self.zoom).clamp(8.0, 36.0);
        a.gfx.set_term_font(family, size);
        let focused = a.focus == Focus::Panel(t);
        // Programs that ask (vim, Claude Code) hear about focus changes.
        let has_focus = focused && a.active_window;
        if has_focus != std::mem::replace(&mut self.had_focus, has_focus)
            && let Some(s) = self.session()
            && s.screen.lock().focus_events
        {
            s.write(if has_focus { "\x1b[I" } else { "\x1b[O" });
        }
        let full = R::new(b.x, b.y - HEADER, b.w, b.h + HEADER);
        let (groups, dividers) = self.places(full);
        self.dividers = dividers;
        self.panes.clear();
        for (k, (g, p)) in groups.iter().enumerate() {
            let area = R::new(p.x, p.y + HEADER, p.w, (p.h - HEADER).max(0.0));
            if p.y > full.y {
                self.group_header(a, t, k, *g, p.x + 12.0, p.r() - 4.0, p.y + 20.5);
                a.gfx.fill(R::new(p.x, area.y - 1.0, p.w, 1.0), th.border);
            }
            let tab = self.shown.get(g).and_then(|id| self.index(*id));
            self.panes.push(Pane { group: *g, tab: tab.unwrap_or(usize::MAX), area });
            if self.git && k == 0 {
                let con = a.terminal.console.clone();
                let c = con.lock();
                a.paint_console(area, &c.lines, None, Some((&c.colors, c.line_id(0))));
            } else if let Some(i) = tab {
                self.paint_pane(a, t, k, i, area);
            } else {
                a.ui_empty(area, "No active sessions", &[("New Tab", Hit::Panel(t, A_NEW))]);
            }
        }
        for d in &self.dividers {
            a.gfx.fill(d.line, th.border);
            let hit = if d.down { R::new(d.line.x, d.line.y - 3.0, d.line.w, 6.0) } else { R::new(d.line.x - 3.0, d.line.y, 6.0, d.line.h) };
            a.push_hit(hit, Hit::Panel(t, H_DIVIDER + d.id));
        }
        // The find bar and popups float over the output so ConPTY keeps its size.
        let pane = self.panes.iter().find(|p| p.tab == self.active).copied();
        if let Some(mut f) = self.find.take_if(|_| !self.git) {
            if let Some(p) = pane {
                f.paint(a, p.area, focused);
            }
            self.find = Some(f);
        }
        if self.zoomed && let Some(p) = pane {
            let label = format!("Terminal font size: {}", (size * 10.0).round() / 10.0);
            let w = a.gfx.measure(&label, Font::Ui13) + 24.0;
            let r = R::new(p.area.x + (p.area.w - w) / 2.0, p.area.b() - 44.0, w, 28.0);
            a.gfx.fill_round(r, 6.0, th.popup);
            a.gfx.stroke_round(r, 6.0, th.border_popup, 1.0);
            a.gfx.text(&label, r, Font::Ui13, th.fg_strong, Align::Center);
        }
        if let Some((id, mut field)) = self.renaming.take() {
            let tab = self.index(id).map(|i| a.hit_rect(Hit::Panel(t, H_TAB + i as u32))).filter(|r| r.w > 0.0);
            if let Some(tab) = tab {
                let r = R::new(tab.x.min(b.r() - 224.0).max(b.x), (tab.b() + 6.0).max(b.y), 220.0, 38.0);
                a.gfx.fill_round(r, 6.0, th.popup);
                a.gfx.stroke_round(r, 6.0, th.border_popup, 1.0);
                a.ui_field(&mut field, R::new(r.x + 6.0, r.y + 6.0, r.w - 12.0, 26.0), focused, Hit::Panel(t, H_RENAME));
                self.renaming = Some((id, field));
            }
        }
        a.gfx.unclip()
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        let t = Tool::Terminal;
        let m = mods();
        self.press = Press::None;
        self.zoomed = false;
        if id != H_RENAME {
            self.finish_rename(a);
        }
        let hit = |a: &App| a.hit_rect(Hit::Panel(t, id));
        // A press in another group makes its tab the active one.
        let group = |id: u32| match id {
            H_GROUP_NEW..H_GROUP_SESSIONS => Some(id - H_GROUP_NEW),
            H_GROUP_SESSIONS..800 => Some(id - H_GROUP_SESSIONS),
            H_BODY..H_SCROLL => Some(id - H_BODY),
            H_SCROLL..H_DIVIDER => Some(id - H_SCROLL),
            H_LINK..A_SSH => Some((id - H_LINK) / 5000),
            A_NEW | H_SESSIONS => Some(0),
            _ => None,
        };
        if let Some(p) = group(id).and_then(|k| self.panes.get(k as usize)).copied() && !(self.git && p.group == self.layout.groups()[0]) && p.tab != self.active {
            self.git = false;
            self.select(a, p.tab);
        }
        if let Some(f) = &mut self.find {
            f.focused = (find::FIELD..=find::BAR).contains(&id);
        }
        match id {
            find::CLOSE => self.find = None,
            find::FIELD => {
                if let Some(mut f) = self.find.take() {
                    f.field.click(a, hit(a), x, y, m.shift, clicks);
                    self.find = Some(f);
                    self.press = Press::Field;
                }
            }
            find::PREVIOUS | find::NEXT => self.search(Some(id == find::NEXT)),
            find::OPTIONS..find::PREVIOUS => {
                if let Some(f) = &mut self.find {
                    f.on[(id - find::OPTIONS) as usize] ^= true;
                }
                self.search(None)
            }
            H_RENAME => {
                if let Some((i, mut f)) = self.renaming.take() {
                    f.click(a, hit(a), x, y, m.shift, clicks);
                    self.renaming = Some((i, f));
                    self.press = Press::Field;
                }
            }
            A_NEW | H_GROUP_NEW..H_GROUP_SESSIONS => self.new_tab(a, None, None),
            H_SESSIONS | H_GROUP_SESSIONS..800 => {
                let items = self.sessions_menu(t);
                let r = hit(a);
                a.open_menu(items, r.x, r.b() + 2.0);
            }
            A_RESTART => self.restart(a),
            H_TAB..H_CLOSE => {
                let i = (id - H_TAB) as usize;
                self.git = i == self.tabs.len();
                if let Some(tab) = self.tabs.get(i).map(|t| t.id) {
                    self.select(a, i);
                    if clicks == 2 {
                        self.rename(tab)
                    } else {
                        self.press = Press::Tab(tab)
                    }
                }
                self.save(a);
                a.focus = Focus::Panel(t);
            }
            H_CLOSE..A_SHELL => self.close_tab(a, (id - H_CLOSE) as usize),
            H_BODY..H_SCROLL => self.press_body(a, x, y, clicks, None),
            H_LINK..A_SSH => self.press_body(a, x, y, clicks, Some((id - H_LINK) as usize)),
            H_SCROLL..H_DIVIDER => {
                let grab = self.thumb().filter(|(_, len, at)| (*at..at + len).contains(&y)).map_or(0.5, |(_, len, at)| (y - at) / len);
                self.press = Press::Scroll { grab };
                self.drag(a, x, y);
            }
            H_DIVIDER..H_LINK => self.press = Press::Divider(id - H_DIVIDER),
            _ => {}
        }
    }
    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        let t = Tool::Terminal;
        self.finish_rename(a);
        match id {
            H_TAB..A_SHELL => {
                let i = ((id - H_TAB) % 100) as usize;
                let m = |l: &str, id| MenuItem::new(l, Action::Panel(t, id));
                if i >= self.tabs.len() {
                    self.git = true;
                    a.open_menu(vec![m("Close Tab", A_CLOSE).icon(icons::CLOSE)], x, y);
                    return;
                }
                self.git = false;
                self.select(a, i);
                let mut items = vec![
                    m("Rename Session…", A_RENAME).icon(icons::EDIT),
                    MenuItem::sep(),
                    m("Close Tab", A_CLOSE).icon(icons::CLOSE),
                    m("Close All Tabs", A_CLOSE_ALL),
                    m("Close Other Tabs", A_CLOSE_OTHERS).enabled(self.neighbours().len() > 1),
                    MenuItem::sep(),
                ];
                items.extend(self.split_items(t));
                a.open_menu(items, x, y);
            }
            H_BODY..H_SCROLL | H_LINK..A_SSH => {
                let k = if id < H_SCROLL { id - H_BODY } else { (id - H_LINK) / 5000 };
                if let Some(p) = self.panes.get(k as usize).copied() && p.tab != self.active {
                    self.select(a, p.tab);
                }
                let m = mods();
                if options().terminal.right_click_paste && !m.ctrl && !m.shift {
                    self.paste(a);
                } else {
                    let items = self.pane_menu(t);
                    a.open_menu(items, x, y);
                }
            }
            _ => {}
        }
    }
    fn middle(&mut self, a: &mut App, id: u32, _: f32, _: f32) -> bool {
        match id {
            H_TAB..A_SHELL => self.close_tab(a, ((id - H_TAB) % 100) as usize),
            H_BODY..H_SCROLL | H_LINK..A_SSH if options().terminal.paste_on_middle_click => {
                self.paste(a);
            }
            _ => return false,
        }
        true
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        match self.press {
            Press::None => {}
            Press::Select { x: x0, y: y0, link } => {
                if link.is_some() && (x - x0).hypot(y - y0) <= 4.0 {
                    return;
                }
                self.press = Press::Select { x: x0, y: y0, link: None };
                self.drag_selection(x, y)
            }
            Press::Program(b) => {
                self.to_program(b, x, y, true, true);
            }
            Press::Scroll { grab } => {
                if let Some((r, len, _)) = self.thumb() && let Some(s) = self.session() {
                    let screen = s.screen.lock();
                    let max = screen.lines().len().saturating_sub(s.view.fit) as f32;
                    let at = ((y - grab * len - r.y) / (r.h - len).max(1.0)).clamp(0.0, 1.0);
                    s.view.scroll_to(&screen, (at * max).round() as usize);
                }
            }
            Press::Divider(id) => {
                if let Some(d) = self.dividers.iter().find(|d| d.id == id).copied() {
                    let (at, size, min) = if d.down { (y - d.area.y, d.area.h, HEADER + 30.0) } else { (x - d.area.x, d.area.w, 120.0) };
                    let edge = (min / size).min(0.5);
                    self.layout.set_ratio(id, (at / size).clamp(edge, 1.0 - edge));
                }
            }
            Press::Tab(id) => self.drag_tab(a, id, x, y),
            Press::Field => {
                let field = self.renaming.as_mut().map(|(_, f)| (f, H_RENAME)).or(self.find.as_mut().map(|f| (&mut f.field, find::FIELD)));
                if let Some((f, id)) = field {
                    let r = a.hit_rect(Hit::Panel(Tool::Terminal, id));
                    f.click(a, r, x, y, true, 1);
                }
            }
        }
    }
    fn release(&mut self, a: &mut App, x: f32, y: f32) {
        match std::mem::take(&mut self.press) {
            Press::Select { link: Some(id), .. } => self.open_link(a, id),
            Press::Select { .. } => {
                if options().terminal.copy_on_selection {
                    self.copy(a);
                }
            }
            Press::Program(b) => {
                self.to_program(b, x, y, false, false);
            }
            Press::Divider(_) => self.save(a),
            _ => {}
        }
    }
    fn wheel(&mut self, a: &mut App, x: f32, y: f32, l: f32) {
        let Some(pane) = self.pane_at(x, y).or_else(|| self.panes.iter().find(|p| p.tab == self.active).copied()) else { return };
        if self.git && pane.group == self.layout.groups()[0] {
            // The Git output is a console like Run's.
            a.console_scroll = (a.console_scroll + l * 20.0).max(0.0);
            a.console_follow = false;
            return;
        }
        let m = mods();
        if m.ctrl {
            return self.set_zoom(if l < 0.0 { 1.0 } else { -1.0 });
        }
        let Some(s) = self.tabs.get_mut(pane.tab).and_then(Tab::session) else { return };
        let screen = s.screen.lock();
        if !m.shift && options().terminal.mouse_reporting && screen.mouse > 9 && s.view.scrolled.is_none() {
            let (row, col) = s.view.cell_at(&screen, x, y);
            let one = keys::mouse(&screen, if l < 0.0 { 64 } else { 65 }, (col, row.saturating_sub(screen.base())), true, false, &m);
            drop(screen);
            if let Some(d) = one {
                s.write(&d.repeat((l.abs() / 3.0).round().max(1.0) as usize));
            }
        } else if screen.is_alt() {
            // `less` and `man` scroll by the arrow keys.
            let key = keys::encode(if l < 0.0 { VK_UP.0 } else { VK_DOWN.0 }, &Mods { ctrl: false, shift: false, alt: false }, screen.app_cursor).unwrap_or_default();
            drop(screen);
            s.write(&key.repeat(l.abs().round().max(1.0) as usize));
        } else {
            s.view.scroll(&screen, l);
        }
    }
    fn key(&mut self, a: &mut App, v: u16, m: &Mods) -> bool {
        let key = VIRTUAL_KEY(v);
        if !matches!(key, VK_CONTROL | VK_SHIFT | VK_MENU) {
            self.zoomed = false;
        }
        if let Some((_, f)) = &mut self.renaming {
            match key {
                VK_ESCAPE => self.renaming = None,
                VK_RETURN => self.finish_rename(a),
                _ => return f.key(v, m, a.hwnd),
            }
            return true;
        }
        if self.git {
            return false;
        }
        if let Some(f) = self.find.as_mut().filter(|f| f.focused) {
            match key {
                VK_ESCAPE => self.find = None,
                VK_RETURN | VK_F3 => self.search(Some(!m.shift)),
                VK_G if m.ctrl => self.search(Some(!m.shift)),
                VK_UP | VK_DOWN => self.search(Some(key == VK_DOWN)),
                VK_F if m.ctrl => (f.field.anchor, f.field.caret) = (0, f.field.text.len()),
                VK_C | VK_W | VK_X if m.alt && !m.ctrl => {
                    let i = if key == VK_C { 0 } else if key == VK_W { 1 } else { 2 };
                    f.on[i] ^= true;
                    self.search(None)
                }
                _ => {
                    if !f.field.key(v, m, a.hwnd) {
                        return false;
                    }
                    self.search(None)
                }
            }
            return true;
        }
        let plain = !m.ctrl && !m.alt;
        match key {
            VK_F if m.ctrl && !m.alt && !m.shift => self.open_find(),
            VK_F3 if self.find.is_some() && plain => self.search(Some(!m.shift)),
            VK_T if m.ctrl && m.shift => self.new_tab(a, None, None),
            VK_C if m.ctrl && !m.alt && self.copy(a) => {
                // Again: interrupts the program.
                if let Some(s) = self.session() { s.view.selection = None }
            }
            // Nothing selected: a program with the mouse has its own selection to copy.
            VK_C if m.ctrl && m.shift && !self.session().is_some_and(|s| s.screen.lock().mouse > 0) => {}
            VK_INSERT if m.ctrl && plain_shift(m) => {
                self.copy(a);
            }
            VK_V if m.ctrl && !m.alt => {
                self.paste(a);
            }
            VK_INSERT if m.shift && !m.ctrl => {
                self.paste(a);
            }
            VK_OEM_PLUS | VK_ADD if m.ctrl && !m.alt => self.set_zoom(1.0),
            VK_OEM_MINUS | VK_SUBTRACT if m.ctrl && !m.alt => self.set_zoom(-1.0),
            VK_0 | VK_NUMPAD0 if m.ctrl && !m.alt && !m.shift => self.set_zoom(0.0),
            VK_PRIOR | VK_NEXT | VK_HOME | VK_END if m.shift && !m.ctrl && !m.alt && self.session().is_some_and(|s| !s.screen.lock().is_alt()) => {
                if let Some(s) = self.session() {
                    let screen = s.screen.lock();
                    let page = s.view.fit.saturating_sub(1).max(1) as f32;
                    s.view.scroll(&screen, match key { VK_PRIOR => -page, VK_NEXT => page, VK_HOME => -1e9, _ => 1e9 });
                }
            }
            VK_ESCAPE if plain && self.session().is_some_and(|s| s.view.selection.take().is_some()) => {}
            VK_ESCAPE if options().terminal.escape_to_editor => return false,
            #[cfg(target_os = "macos")]
            VK_V if m.ctrl => {
                self.paste(a);
            }
            _ => {
                let app = self.session().is_some_and(|s| s.screen.lock().app_cursor);
                return match keys::encode(v, m, app) {
                    Some(s) => self.send(&s),
                    None => false,
                };
            }
        }
        true
    }
    fn char(&mut self, _: &mut App, c: char) -> bool {
        if let Some((_, f)) = &mut self.renaming {
            return f.char(c);
        }
        if let Some(f) = self.find.as_mut().filter(|f| f.focused) {
            f.field.char(c);
            self.search(None);
            return true;
        }
        self.send(c.encode_utf8(&mut [0; 4]))
    }
    fn text_cursor(&self, id: u32) -> bool {
        matches!(id, H_BODY..H_SCROLL | find::FIELD | H_RENAME) && !(self.git && id == H_BODY)
    }
    fn link_cursor(&self, id: u32) -> bool {
        (H_LINK..A_SSH).contains(&id)
    }
    fn split_cursor(&self, id: u32) -> Option<bool> {
        self.dividers.iter().find(|d| H_DIVIDER + d.id == id).map(|d| d.down)
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

impl Terminal {
    /// Area, length and top of the active session's scrollbar thumb, as `ui_vscroll` draws it.
    fn thumb(&mut self) -> Option<(R, f32, f32)> {
        let s = self.session()?;
        let r = s.view.area?;
        let n = s.screen.lock().lines().len();
        let len = (r.h * s.view.fit as f32 / n as f32).max(24.0).min(r.h);
        let max = n.saturating_sub(s.view.fit).max(1) as f32;
        let at = s.view.scrolled.map_or(1.0, |_| s.view.start as f32 / max).clamp(0.0, 1.0);
        Some((r, len, r.y + (r.h - len) * at))
    }
}

fn plain_shift(m: &Mods) -> bool {
    !m.shift && !m.alt
}

#[cfg(windows)]
pub fn beep() {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBeep(kind: u32) -> i32;
    }
    unsafe { MessageBeep(0) };
}
#[cfg(not(windows))]
pub fn beep() {
    unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::MessageBeep(Default::default()); }
}
