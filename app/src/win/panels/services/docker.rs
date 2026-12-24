//! Docker connections of the Services tree: listing, live events, actions and the detail tabs.
//! Everything that runs docker does so on its own thread; streams stop when the window is hidden.

use super::dash::{self, Section};
use super::*;
use crate::win::dialogs::{ConfirmDialog, InputDialog};
use crate::win::http::format::{blank, code};
use crate::win::panel::Dialog;
use crate::win::ui::TextField;
use ide_core::CancellationToken;
use ide_docker::{
    ComposeOp, ContainerOp, DockerConnection, DockerContainer, DockerContainerStatsSample as Sample, DockerEndpoint, DockerImage, DockerSettings, DockerSnapshot, PruneTarget,
};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Tab {
    Dashboard,
    Log,
    Processes,
    Inspect,
    Files,
    Layers,
}
pub(super) const TABS: [Tab; 6] = [Tab::Dashboard, Tab::Log, Tab::Processes, Tab::Inspect, Tab::Files, Tab::Layers];

impl Tab {
    fn label(self) -> &'static str {
        ["Dashboard", "Log", "Processes", "Inspect", "Files", "Layers"][self as usize]
    }
}

fn tabs(n: &Node, running: bool) -> &'static [Tab] {
    match n {
        Node::Object(_, DockerObject::Container, _) if running => &[Tab::Dashboard, Tab::Log, Tab::Processes, Tab::Files, Tab::Inspect],
        Node::Object(_, DockerObject::Container, _) => &[Tab::Dashboard, Tab::Log, Tab::Inspect],
        Node::Object(_, DockerObject::Image, _) => &[Tab::Dashboard, Tab::Layers, Tab::Inspect],
        Node::Object(..) => &[Tab::Dashboard, Tab::Inspect],
        _ => &[],
    }
}

pub(super) const PRUNES: [(PruneTarget, &str, &str); 6] = [
    (PruneTarget::Containers, "Stopped Containers", "Delete all stopped containers?"),
    (PruneTarget::Images, "Dangling Images", "Delete all untagged images that no container uses?"),
    (PruneTarget::AllImages, "All Unused Images", "Delete every image that no container uses?"),
    (PruneTarget::Volumes, "Unused Volumes", "Delete all volumes that no container uses? Their data is lost."),
    (PruneTarget::Networks, "Unused Networks", "Delete all networks that no container uses?"),
    (PruneTarget::System, "Everything Unused", "Delete stopped containers, unused networks, untagged images and the build cache?"),
];

struct Conn {
    c: DockerConnection,
    snap: Option<DockerSnapshot>,
    loading: bool,
    /// Something changed while a listing was running.
    again: bool,
    watch: Option<CancellationToken>,
}

pub(super) struct Op {
    pub title: String,
    pub line: String,
    cancel: CancellationToken,
}

#[derive(Clone, Debug)]
pub(super) struct Entry {
    name: String,
    dir: bool,
    size: String,
    date: String,
    mode: String,
}

enum State {
    Loading,
    Error(String),
    Dash(Vec<Section>),
    Text(ServiceLog),
    Files(Vec<Entry>),
}

/// What the right side shows: connection, object, tab, whether it was running, dark theme.
type Key = (String, DockerObject, String, Tab, bool, bool);

struct Detail {
    key: Key,
    generation: u64,
    cancel: CancellationToken,
    state: State,
    stats: Vec<Sample>,
    /// Folder shown in Files, and the file opened from it.
    path: String,
    file: Option<String>,
}

impl Drop for Detail {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

enum Msg {
    Listed(String, Box<DockerSnapshot>),
    Changed(String),
    WatchEnded(String),
    Done(Vec<String>, Result<(), String>),
    Detail(u64, Result<State, String>),
    Stats(u64, Sample),
    Progress(String),
    OpDone(Result<(), String>),
}

pub(super) struct Docker {
    conns: Vec<Conn>,
    settings: Option<DockerSettings>,
    awake: bool,
    detail: Option<Detail>,
    generation: u64,
    tab: Tab,
    pub timestamps: bool,
    pub op: Option<Op>,
    /// Ids an operation is running on, and its progress word.
    busy: HashMap<String, &'static str>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

impl Default for Docker {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self { conns: vec![], settings: None, awake: false, detail: None, generation: 0, tab: Tab::Dashboard, timestamps: false, op: None, busy: HashMap::new(), tx, rx }
    }
}

impl Drop for Docker {
    fn drop(&mut self) {
        self.suspend();
        if let Some(o) = &self.op {
            o.cancel.cancel();
        }
    }
}

fn data_dir() -> PathBuf {
    crate::state::data_dir().unwrap_or_else(std::env::temp_dir)
}

impl Docker {
    pub fn load(&mut self) {
        if self.settings.is_none() {
            let s = ide_docker::load_settings(&data_dir());
            self.conns = s.connections.iter().map(|c| Conn { c: c.clone(), snap: None, loading: false, again: false, watch: None }).collect();
            self.settings = Some(s);
        }
    }

    /// Whether some connection has not been listed yet.
    pub fn waiting(&self) -> bool {
        self.conns.iter().any(|c| !c.c.disconnected && c.snap.is_none())
    }

    fn save(&mut self) -> Result<(), String> {
        let mut s = self.settings.clone().unwrap_or_default();
        s.connections = self.conns.iter().map(|c| c.c.clone()).collect();
        ide_docker::save_settings(&data_dir(), &s).map_err(|e| e.message)?;
        self.settings = Some(s);
        Ok(())
    }

    fn list(&mut self, a: &App, i: usize) {
        let Some(c) = self.conns.get_mut(i).filter(|c| !c.c.disconnected) else { return };
        if c.loading {
            c.again = true;
            return;
        }
        c.loading = true;
        let (tx, notify, id, ep) = (self.tx.clone(), a.notify(), c.c.id.clone(), c.c.endpoint.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Listed(id, Box::new(ide_docker::snapshot(&ep))));
            notify();
        });
    }

    /// Follows `docker events` of a connection that answers.
    fn watch(&mut self, a: &App, i: usize) {
        let Some(c) = self.conns.get_mut(i) else { return };
        if c.watch.is_some() || !c.snap.as_ref().is_some_and(|s| s.executable.is_some() && matches!(s.availability, DockerAvailability::Ready { .. })) {
            return;
        }
        let cancel = CancellationToken::new();
        c.watch = Some(cancel.clone());
        let (tx, notify, id, ep) = (self.tx.clone(), a.notify(), c.c.id.clone(), c.c.endpoint.clone());
        std::thread::spawn(move || {
            // One listing for a burst of events (compose up): the first event waits for the rest.
            let pending = Arc::new(Mutex::new(false));
            let _ = ide_docker::watch_events(&ep, &cancel, &|e| {
                if e.action.starts_with("exec_") || e.action == "top" || std::mem::replace(&mut *pending.lock(), true) {
                    return;
                }
                let (pending, tx, notify, id) = (pending.clone(), tx.clone(), notify.clone(), id.clone());
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(150));
                    *pending.lock() = false;
                    let _ = tx.send(Msg::Changed(id));
                    notify();
                });
            });
            if !cancel.is_cancelled() {
                let _ = tx.send(Msg::WatchEnded(id));
                notify();
            }
        });
    }

    /// The window is on screen: lists again what may have changed while it was not.
    pub fn resume(&mut self, a: &App) {
        if !std::mem::replace(&mut self.awake, true) {
            self.load();
            for i in 0..self.conns.len() {
                self.list(a, i);
            }
        }
    }

    /// The window left the screen: no process keeps running for it.
    pub fn suspend(&mut self) {
        if std::mem::replace(&mut self.awake, false) {
            self.detail = None;
            for c in &mut self.conns {
                if let Some(w) = c.watch.take() {
                    w.cancel();
                }
            }
        }
    }

    fn start_op(&mut self, a: &mut App, title: String, f: impl FnOnce(&CancellationToken, &dyn Fn(String)) -> ide_core::IdeResult<()> + Send + 'static) {
        if self.op.is_some() {
            return a.flash("Wait until the current Docker command ends");
        }
        let cancel = CancellationToken::new();
        self.op = Some(Op { title, line: String::new(), cancel: cancel.clone() });
        let (tx, notify) = (self.tx.clone(), a.notify());
        std::thread::spawn(move || {
            let r = f(&cancel, &|l| {
                let _ = tx.send(Msg::Progress(l));
                notify();
            });
            let _ = tx.send(Msg::OpDone(if cancel.is_cancelled() { Ok(()) } else { r.map_err(|e| e.message) }));
            notify();
        });
    }

    /// Runs a quick operation on `ids`, which show `word` until it is done.
    fn act(&mut self, a: &App, ids: Vec<String>, word: &'static str, f: impl FnOnce() -> ide_core::IdeResult<()> + Send + 'static) {
        for i in &ids {
            self.busy.insert(i.clone(), word);
        }
        let (tx, notify) = (self.tx.clone(), a.notify());
        std::thread::spawn(move || {
            let r = f().map_err(|e| e.message);
            let _ = tx.send(Msg::Done(ids, r));
            notify();
        });
    }

    fn container(&self, c: usize, id: &str) -> Option<&DockerContainer> {
        self.conns.get(c)?.snap.as_ref()?.containers.iter().find(|x| x.id == id)
    }

    fn containers<'a>(&'a self, c: usize, project: &'a str) -> impl Iterator<Item = &'a DockerContainer> {
        self.conns.get(c).and_then(|c| c.snap.as_ref()).into_iter().flat_map(|s| &s.containers).filter(move |x| x.compose_project.as_deref() == Some(project))
    }

    fn image(&self, c: usize, id: &str) -> Option<&DockerImage> {
        self.conns.get(c)?.snap.as_ref()?.images.iter().find(|x| x.id == id)
    }

    /// Double click opens; one click on a folder is enough, like the reference file list.
    pub fn open_file(&mut self, a: &App, i: usize, clicks: u32) {
        let Some(d) = &mut self.detail else { return };
        let State::Files(v) = &d.state else { return };
        let up = usize::from(d.path != "/");
        if i < up {
            d.path = parent(&d.path);
        } else {
            let Some(e) = v.get(i - up).filter(|e| e.dir || clicks == 2) else { return };
            let p = format!("{}/{}", d.path.trim_end_matches('/'), e.name);
            if e.dir { d.path = p } else { d.file = Some(p) }
        }
        self.load_files(a);
    }

    fn load_files(&mut self, a: &App) {
        let Some(d) = &mut self.detail else { return };
        self.generation += 1;
        d.generation = self.generation;
        d.state = State::Loading;
        let Some(ep) = self.conns.iter().find(|c| c.c.id == d.key.0).map(|c| c.c.endpoint.clone()) else { return };
        let (id, path, file, cancel) = (d.key.2.clone(), d.path.clone(), d.file.clone(), d.cancel.clone());
        let theme = a.theme;
        self.spawn(a, move || {
            let run = |v: &[&str]| {
                let v: Vec<String> = ["exec", &id].iter().chain(v).map(|s| s.to_string()).collect();
                ide_docker::cli(&ep, None, &v, Duration::from_secs(20), Some(&cancel)).map_err(|e| e.message)
            };
            match file {
                Some(f) => {
                    let text = run(&["head", "-c", "1048576", &f])?;
                    if text.contains('\0') { return Err("This is a binary file".into()) }
                    let ext = f.rsplit('/').next().and_then(|n| n.rsplit_once('.')).map_or("txt", |e| e.1).to_owned();
                    Ok(State::Text(ServiceLog::Live(code(&text, &ext, &theme))))
                }
                // The slash lists what a linked folder points to.
                None => run(&["ls", "-lA", &format!("{}/", path.trim_end_matches('/'))]).map(|t| State::Files(entries(&t))),
            }
        });
    }

    fn spawn(&self, a: &App, f: impl FnOnce() -> Result<State, String> + Send + 'static) {
        let (tx, notify, generation) = (self.tx.clone(), a.notify(), self.generation);
        std::thread::spawn(move || {
            let r = f();
            let _ = tx.send(Msg::Detail(generation, r));
            notify();
        });
    }

    /// Shows `key` on the right, starting what it needs.
    fn show(&mut self, a: &App, i: usize, key: Key) {
        if self.detail.as_ref().is_some_and(|d| d.key == key) {
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        let cancel = CancellationToken::new();
        let (conn, kind, id, tab, running, _) = key.clone();
        self.detail = Some(Detail { key, generation, cancel: cancel.clone(), state: State::Loading, stats: vec![], path: "/".into(), file: None });
        let ep = self.conns[i].c.endpoint.clone();
        let theme = a.theme;
        match tab {
            Tab::Dashboard => {
                let image = (kind == DockerObject::Image).then(|| self.image(i, &id).map(|x| x.reference())).flatten();
                let users: Vec<(String, String)> = self.conns[i].snap.iter().flat_map(|s| &s.containers).filter(|c| match kind {
                    DockerObject::Image => image.as_ref() == Some(&c.image) || ide_docker::short_id(&id) == c.image,
                    DockerObject::Volume => c.mounts.contains(&id),
                    _ => false,
                }).map(|c| (c.id.clone(), c.name.clone())).collect();
                if kind == DockerObject::Container && running {
                    let (tx, notify, ep, id) = (self.tx.clone(), a.notify(), ep.clone(), id.clone());
                    std::thread::spawn(move || {
                        let _ = ide_docker::stream_container_stats(&ep, &id, &cancel, &|s| {
                            let _ = tx.send(Msg::Stats(generation, s));
                            notify();
                        });
                    });
                }
                self.spawn(a, move || {
                    let t = ide_docker::inspect(&ep, kind, &id).map_err(|e| e.message)?;
                    let v: serde_json::Value = serde_json::from_str(&t).map_err(|e| e.to_string())?;
                    let v = match v { serde_json::Value::Array(mut l) if !l.is_empty() => l.swap_remove(0), v => v };
                    Ok(State::Dash(dash::inspect(&conn, kind, &v, &users)))
                });
            }
            Tab::Inspect => self.spawn(a, move || ide_docker::inspect(&ep, kind, &id).map(|t| State::Text(ServiceLog::Live(code(&t, "json", &theme)))).map_err(|e| e.message)),
            Tab::Processes => self.spawn(a, move || ide_docker::container_top(&ep, &id).map(|p| State::Dash(dash::processes(p))).map_err(|e| e.message)),
            Tab::Layers => self.spawn(a, move || ide_docker::image_history(&ep, &id).map(|l| State::Dash(dash::layers(l))).map_err(|e| e.message)),
            Tab::Files => self.load_files(a),
            Tab::Log => {
                let console = blank();
                self.detail.as_mut().unwrap().state = State::Text(ServiceLog::Live(console.clone()));
                let (notify, times) = (a.notify(), self.timestamps);
                std::thread::spawn(move || {
                    let add = |s, l| console.lock().push(s, l);
                    let r = ide_docker::logs(&ep, &id, 2000, running, times, &cancel, &|v| {
                        let mut c = console.lock();
                        for l in v {
                            c.push(if l.stderr { Stream::Err } else { Stream::Out }, l.text);
                        }
                        drop(c);
                        notify();
                    });
                    if cancel.is_cancelled() { return }
                    if let Err(e) = r {
                        add(Stream::System, e.message);
                    } else if console.lock().lines.is_empty() {
                        add(Stream::System, "The container has not written anything".into());
                    }
                    notify();
                });
            }
        }
    }
}

fn parent(p: &str) -> String {
    match p.trim_end_matches('/').rsplit_once('/') {
        Some((a, _)) if !a.is_empty() => a.into(),
        _ => "/".into(),
    }
}

/// `ls -lA` lines: folders first.
fn entries(t: &str) -> Vec<Entry> {
    let mut v: Vec<Entry> = t.lines().filter_map(|l| {
        let mode = l.split_whitespace().next().filter(|m| m.len() >= 10)?;
        // A device has "major, minor" in place of its size.
        let device = mode.starts_with(['c', 'b']);
        let mut rest = l;
        let mut f = vec![];
        for _ in 0..8 + usize::from(device) {
            rest = rest.trim_start();
            let (a, b) = rest.split_once(char::is_whitespace)?;
            f.push(a);
            rest = b;
        }
        let name = rest.split(" -> ").next()?;
        let n = f.len();
        // A linked folder opens like one; ls marks neither, so links to paths without a dot count.
        let link = mode.starts_with('l') && !rest.rsplit(" -> ").next().unwrap_or("").rsplit('/').next().unwrap_or("").contains('.');
        Some(Entry { name: name.into(), dir: mode.starts_with('d') || link, size: if mode.starts_with('-') { f[4].parse().map(dash::bytes).unwrap_or_default() } else { String::new() }, date: f[n - 3..].join(" "), mode: mode.into() })
    }).collect();
    v.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    v
}

// ------------------------------------------------------------------ tree

fn noun(k: DockerObject) -> &'static str {
    match k {
        DockerObject::Container => "container",
        DockerObject::Image => "image",
        DockerObject::Volume => "volume",
        DockerObject::Network => "network",
    }
}

/// Every heading a docker row can be under, outermost first.
pub(super) fn parents(key: &str) -> Vec<String> {
    let p: Vec<&str> = key.splitn(4, '/').collect();
    match p[..] {
        ["docker", c, kind, _] if kind != "compose" => vec![format!("docker/{c}"), format!("docker/{c}/{kind}")],
        ["docker", c, ..] => vec![format!("docker/{c}")],
        _ => vec![],
    }
}

fn container_tone(c: &DockerContainer) -> Tone {
    if c.status.contains("unhealthy") || c.state == "dead" { Tone::Bad }
    else if matches!(c.state.as_str(), "paused" | "restarting") || c.status.contains("health: starting") { Tone::Warn }
    else if c.running() { Tone::Good }
    else if c.status.starts_with("Exited (") && !c.status.starts_with("Exited (0)") && !c.status.starts_with("Exited (137)") && !c.status.starts_with("Exited (143)") { Tone::Bad }
    else { Tone::Muted }
}

fn availability(s: &DockerSnapshot) -> Option<(&'static str, String)> {
    match &s.availability {
        DockerAvailability::Ready { .. } => None,
        DockerAvailability::NotInstalled => Some(("Docker is not installed", "Install Docker Desktop or the docker command line, then try again.".into())),
        DockerAvailability::DaemonDown { message, .. } => Some(("Docker is not running", message.clone())),
    }
}

pub(super) fn rows(p: &Services, out: &mut Vec<Row>) {
    let d = &p.docker;
    for (i, c) in d.conns.iter().enumerate() {
        let root = format!("docker/{}", c.c.id);
        let live = c.snap.as_ref().filter(|s| !c.c.disconnected && matches!(s.availability, DockerAvailability::Ready { .. }));
        let (detail, tone) = if c.c.disconnected { ("Disconnected".into(), Tone::Muted) }
            else if let Some(s) = &c.snap { availability(s).map_or((String::new(), Tone::Muted), |a| (a.0.into(), Tone::Bad)) }
            else { ("Connecting\u{2026}".into(), Tone::Muted) };
        let open = live.is_some() && p.open(&root, true);
        out.push(Row { key: root.clone(), depth: 0, icon: Some(if live.is_some() { icons::docker::CONNECTED } else { icons::docker::DOCKER }), label: c.c.name.clone(), detail, tone, node: Node::Conn(i), kids: live.is_some(), open });
        let Some(s) = live.filter(|_| open) else { continue };
        let all = p.on(F_STOPPED);
        let container = |x: &DockerContainer, depth, label: String, out: &mut Vec<Row>| {
            let busy = d.busy.get(&x.id);
            out.push(Row {
                key: format!("{root}/container/{}", x.id), depth, label,
                icon: Some(if x.running() { icons::docker::RUNNING } else { icons::docker::STOPPED }),
                detail: busy.map_or_else(|| x.status.clone(), |b| b.to_string()), tone: if busy.is_some() { Tone::Warn } else { container_tone(x) },
                node: Node::Object(i, DockerObject::Container, x.id.clone()), kids: false, open: false,
            });
        };
        let mut projects: Vec<&str> = s.containers.iter().filter_map(|x| x.compose_project.as_deref()).collect();
        projects.sort_unstable();
        projects.dedup();
        for name in projects {
            let mut v: Vec<&DockerContainer> = s.containers.iter().filter(|x| x.compose_project.as_deref() == Some(name)).collect();
            v.sort_by(|a, b| a.name.cmp(&b.name));
            let up = v.iter().filter(|x| x.running()).count();
            if !all && up == 0 { continue }
            let key = format!("{root}/compose/{name}");
            let open = p.open(&key, true);
            let busy = d.busy.get(&key);
            out.push(Row { key, depth: 1, icon: Some(if up > 0 { icons::docker::COMPOSE_UP } else { icons::docker::COMPOSE_STOPPED }), label: format!("Docker-compose: {name}"), detail: busy.map_or_else(|| format!("{up}/{} running", v.len()), |b| b.to_string()), tone: if busy.is_some() { Tone::Warn } else if up > 0 { Tone::Good } else { Tone::Muted }, node: Node::Project(i, name.into()), kids: true, open });
            if open {
                for x in v.into_iter().filter(|x| all || x.running()) {
                    container(x, 2, x.compose_service.clone().unwrap_or_else(|| x.name.clone()), out);
                }
            }
        }
        let mut v: Vec<&DockerContainer> = s.containers.iter().filter(|x| x.compose_project.is_none() && (all || x.running())).collect();
        v.sort_by(|a, b| b.running().cmp(&a.running()).then_with(|| a.name.cmp(&b.name)));
        let leaf = |k: DockerObject, id: &str, label: String, detail: String, icon| {
            let key = format!("{root}/{}/{id}", noun(k));
            let busy = d.busy.get(id);
            Row { key, depth: 2, icon: Some(icon), label, detail: busy.map_or(detail, |b| b.to_string()), tone: if busy.is_some() { Tone::Warn } else { Tone::Muted }, node: Node::Object(i, k, id.into()), kids: false, open: false }
        };
        let head = |k: DockerObject, label: &str, icon, n: usize, out: &mut Vec<Row>| {
            let key = format!("{root}/{}", noun(k));
            let open = p.open(&key, k == DockerObject::Container) && n > 0;
            out.push(Row { key, depth: 1, icon: Some(icon), label: label.into(), detail: n.to_string(), tone: Tone::Muted, node: Node::Section(i, k), kids: n > 0, open });
            open
        };
        if head(DockerObject::Container, "Containers", icons::docker::CONTAINERS, v.len(), out) {
            for x in v {
                container(x, 2, x.name.clone(), out);
            }
        }
        let mut im: Vec<&DockerImage> = s.images.iter().filter(|x| p.on(F_UNTAGGED) || x.repository != "<none>").collect();
        im.sort_by_key(|x| x.reference().to_lowercase());
        if head(DockerObject::Image, "Images", icons::docker::IMAGES, im.len(), out) {
            out.extend(im.iter().map(|x| leaf(DockerObject::Image, &x.id, x.reference(), x.size.clone(), icons::docker::IMAGE)));
        }
        if head(DockerObject::Network, "Networks", icons::docker::NETWORK, s.networks.len(), out) {
            out.extend(s.networks.iter().map(|x| leaf(DockerObject::Network, &x.id, x.name.clone(), x.driver.clone(), icons::docker::NETWORK)));
        }
        if head(DockerObject::Volume, "Volumes", icons::docker::VOLUME, s.volumes.len(), out) {
            out.extend(s.volumes.iter().map(|x| leaf(DockerObject::Volume, &x.name, x.name.clone(), if x.driver == "local" { String::new() } else { x.driver.clone() }, icons::docker::VOLUME)));
        }
    }
}

// ------------------------------------------------------------------ actions

fn conn_of(n: &Node) -> Option<usize> {
    match n {
        Node::Conn(i) | Node::Project(i, _) | Node::Section(i, _) | Node::Object(i, ..) => Some(*i),
        _ => None,
    }
}

const BUILTIN_NETS: [&str; 3] = ["bridge", "host", "none"];

pub(super) fn can(p: &Services, _: &App, n: &Node, id: u32) -> bool {
    let d = &p.docker;
    let Some(i) = conn_of(n) else { return matches!(id, D_PULL | D_REFRESH) };
    let Some(c) = d.conns.get(i) else { return false };
    let ready = !c.c.disconnected && c.snap.as_ref().is_some_and(|s| matches!(s.availability, DockerAvailability::Ready { .. }));
    match id {
        D_CONNECT => return c.c.disconnected,
        D_DISCONNECT => return !c.c.disconnected,
        D_REFRESH => return !c.c.disconnected,
        D_EDIT | D_REMOVE_CONN => return matches!(n, Node::Conn(_)),
        i if (D_PRUNE..D_PRUNE + 6).contains(&i) => return ready && d.op.is_none(),
        D_PULL => return ready && d.op.is_none(),
        _ if !ready => return false,
        _ => {}
    }
    match n {
        Node::Object(_, DockerObject::Container, cid) => {
            let Some(x) = d.container(i, cid) else { return false };
            let (busy, paused) = (d.busy.contains_key(cid), x.state == "paused");
            match id {
                D_START => !busy && !x.running(),
                D_STOP | D_RESTART => !busy && x.running(),
                D_PAUSE => !busy && x.running() && !paused,
                D_UNPAUSE => !busy && paused,
                D_DELETE => !busy,
                D_TERMINAL | D_ROOT => x.running() && !paused && c.c.endpoint == DockerEndpoint::Default,
                COPY_ID | COPY_NAME => true,
                t if (TAB..TAB + 6).contains(&t) => tabs(n, x.running()).contains(&TABS[(t - TAB) as usize]),
                _ => false,
            }
        }
        Node::Project(_, name) => {
            let busy = d.op.is_some() || d.busy.contains_key(&format!("docker/{}/compose/{name}", c.c.id));
            match id {
                D_START => !busy && d.containers(i, name).any(|x| !x.running()),
                D_STOP | D_RESTART => !busy && d.containers(i, name).any(|x| x.running()),
                D_DELETE => !busy,
                COPY_NAME => true,
                _ => false,
            }
        }
        Node::Object(_, k, oid) => match id {
            D_DELETE => !d.busy.contains_key(oid) && !(*k == DockerObject::Network && c.snap.iter().flat_map(|s| &s.networks).any(|x| &x.id == oid && BUILTIN_NETS.contains(&x.name.as_str()))),
            COPY_ID => *k != DockerObject::Volume,
            COPY_NAME => true,
            t if (TAB..TAB + 6).contains(&t) => tabs(n, false).contains(&TABS[(t - TAB) as usize]),
            _ => false,
        },
        _ => false,
    }
}

pub(super) fn menu(p: &Services, a: &App, n: &Node) -> Vec<MenuItem> {
    let m = |l: &str, id: u32| MenuItem::new(l, Action::Panel(T, id)).enabled(p.can(a, id));
    let prune = || MenuItem::sub("Prune", PRUNES.iter().enumerate().map(|(i, x)| m(x.1, D_PRUNE + i as u32)).collect());
    let mut v = match n {
        Node::Conn(i) => {
            let off = p.docker.conns[*i].c.disconnected;
            vec![
                if off { m("Connect", D_CONNECT) } else { m("Disconnect", D_DISCONNECT) },
                m("Refresh", D_REFRESH).icon(icons::REFRESH),
                MenuItem::sep(),
                m("Pull Image\u{2026}", D_PULL).icon(icons::docker::PULL),
                prune(),
                MenuItem::sep(),
                m("Edit Connection\u{2026}", D_EDIT).icon(icons::EDIT),
                m("Remove Connection\u{2026}", D_REMOVE_CONN).icon(icons::DELETE).key("Delete"),
            ]
        }
        Node::Section(_, k) => {
            let mut v = vec![m("Refresh", D_REFRESH).icon(icons::REFRESH)];
            if *k == DockerObject::Image { v.push(m("Pull Image\u{2026}", D_PULL).icon(icons::docker::PULL)) }
            let which: &[u32] = match k { DockerObject::Container => &[0], DockerObject::Image => &[1, 2], DockerObject::Volume => &[3], DockerObject::Network => &[4] };
            v.push(MenuItem::sep());
            v.extend(which.iter().map(|&i| m(&format!("Delete {}\u{2026}", PRUNES[i as usize].1), D_PRUNE + i).icon(icons::DELETE)));
            v
        }
        Node::Project(..) => vec![
            m("Start", D_START).icon(icons::RUN),
            m("Stop", D_STOP).icon(icons::STOP),
            m("Restart", D_RESTART).icon(icons::RERUN),
            MenuItem::sep(),
            m("Compose Down\u{2026}", D_DELETE).icon(icons::DELETE).key("Delete"),
            m("Copy Name", COPY_NAME).icon(icons::COPY),
        ],
        Node::Object(i, DockerObject::Container, id) => {
            let paused = p.docker.container(*i, id).is_some_and(|c| c.state == "paused");
            vec![
                m("Start", D_START).icon(icons::RUN),
                m("Stop", D_STOP).icon(icons::STOP),
                m("Restart", D_RESTART).icon(icons::RERUN),
                if paused { m("Unpause", D_UNPAUSE) } else { m("Pause", D_PAUSE) },
                MenuItem::sep(),
                m("Create Terminal", D_TERMINAL).icon(icons::TERMINAL),
                m("Create Terminal as Root", D_ROOT),
                MenuItem::sep(),
                m("Show Log", TAB + 1),
                m("Show Processes", TAB + 2),
                m("Browse Files", TAB + 4),
                m("Inspect", TAB + 3).icon(icons::INFO),
                MenuItem::sep(),
                m("Copy Container ID", COPY_ID).icon(icons::COPY),
                m("Copy Name", COPY_NAME),
                MenuItem::sep(),
                m("Delete\u{2026}", D_DELETE).icon(icons::DELETE).key("Delete"),
            ]
        }
        Node::Object(_, k, _) => {
            let mut v = vec![];
            if *k == DockerObject::Image { v.push(m("Show Layers", TAB + 5)) }
            v.push(m("Inspect", TAB + 3).icon(icons::INFO));
            v.push(MenuItem::sep());
            if *k != DockerObject::Volume { v.push(m(if *k == DockerObject::Image { "Copy Image ID" } else { "Copy Network ID" }, COPY_ID).icon(icons::COPY)) }
            v.push(m("Copy Name", COPY_NAME));
            v.push(MenuItem::sep());
            v.push(m("Delete\u{2026}", D_DELETE).icon(icons::DELETE).key("Delete"));
            v
        }
        _ => vec![],
    };
    if matches!(n, Node::Project(..) | Node::Object(..)) {
        v.push(m("Refresh", D_REFRESH).icon(icons::REFRESH));
    }
    v
}

pub(super) fn action(p: &mut Services, a: &mut App, id: u32) {
    let node = p.node();
    let conn = node.as_ref().and_then(conn_of);
    match id {
        ADD_DOCKER => return a.open_dialog(Box::new(ConnectionDialog::new(None))),
        CANCEL_OP => {
            if let Some(o) = &p.docker.op { o.cancel.cancel() }
            return;
        }
        L_TIMES => {
            p.docker.timestamps ^= true;
            p.docker.detail = None;
            return;
        }
        F_BACK => {
            if let Some(d) = &mut p.docker.detail { d.file = None }
            return p.docker.load_files(a);
        }
        D_REFRESH => {
            p.docker.detail = None;
            for i in 0..p.docker.conns.len() {
                if conn.is_none_or(|c| c == i) { p.docker.list(a, i) }
            }
            return;
        }
        i if (TAB..TAB + 6).contains(&i) => {
            p.docker.tab = TABS[(i - TAB) as usize];
            p.detail_scroll = 0.0;
            return;
        }
        _ => {}
    }
    // Without a selection the first connection answers.
    let Some(i) = conn.or((!p.docker.conns.is_empty()).then_some(0)) else { return a.flash("Add a Docker connection first") };
    let c = p.docker.conns[i].c.clone();
    let ep = c.endpoint.clone();
    match id {
        D_CONNECT | D_DISCONNECT => {
            let x = &mut p.docker.conns[i];
            x.c.disconnected = id == D_DISCONNECT;
            x.snap = None;
            if let Some(w) = x.watch.take() { w.cancel() }
            p.docker.detail = None;
            if let Err(e) = p.docker.save() { a.notice("Cannot save the Docker connections", e, 2, vec![]) }
            p.docker.list(a, i);
            p.dirty = true;
        }
        D_EDIT => a.open_dialog(Box::new(ConnectionDialog::new(Some(c)))),
        D_REMOVE_CONN => a.open_dialog(Box::new(ConfirmDialog::new("Remove Docker Connection", &format!("Remove the connection '{}' from Services? Nothing on the daemon changes.", c.name), "Remove", move |a| {
            a.panel::<Services, _>(T, |p, a| {
                p.docker.conns.retain(|x| { if x.c.id == c.id && let Some(w) = &x.watch { w.cancel() } x.c.id != c.id });
                p.docker.detail = None;
                p.sel = None;
                p.dirty = true;
                if let Err(e) = p.docker.save() { a.notice("Cannot save the Docker connections", e, 2, vec![]) }
            });
        }))),
        D_PULL => {
            let at = match &node { Some(Node::Object(_, DockerObject::Image, id)) => p.docker.image(i, id).map(|x| x.reference()).unwrap_or_default(), _ => String::new() };
            a.open_dialog(Box::new(InputDialog::new("Pull Image", "Image reference (repository:tag):", &at, move |a, s| {
                let s = s.trim().to_owned();
                a.panel::<Services, _>(T, |p, a| p.docker.start_op(a, format!("Pulling {s}"), move |c, out| ide_docker::pull(&ep, &s, ide_docker::auth_for(&data_dir(), &s).as_ref(), c, out)));
            })));
        }
        x if (D_PRUNE..D_PRUNE + 6).contains(&x) => {
            let (what, label, ask) = PRUNES[(x - D_PRUNE) as usize];
            a.open_dialog(Box::new(ConfirmDialog::new(&format!("Prune {label}"), ask, "Prune", move |a| {
                a.panel::<Services, _>(T, |p, a| p.docker.start_op(a, format!("Pruning {}", label.to_lowercase()), move |c, out| ide_docker::prune(&ep, what, c, out)));
            })));
        }
        COPY_ID | COPY_NAME => {
            let s = match &node {
                Some(Node::Object(_, _, oid)) if id == COPY_ID => oid.clone(),
                Some(Node::Object(_, DockerObject::Container, oid)) => p.docker.container(i, oid).map(|c| c.name.clone()).unwrap_or_default(),
                Some(Node::Project(_, n)) => n.clone(),
                _ => p.row().map(|r| r.label.clone()).unwrap_or_default(),
            };
            crate::win::sys::clipboard_set(a.hwnd, &s);
            a.flash("Copied");
        }
        _ => match node {
            Some(Node::Project(_, name)) => compose(p, a, i, name, id),
            Some(Node::Object(_, DockerObject::Container, cid)) => container(p, a, i, cid, id),
            Some(Node::Object(_, k, oid)) if id == D_DELETE => {
                let name = p.row().map(|r| r.label.clone()).unwrap_or_default();
                let what = match k { DockerObject::Image => "Image", DockerObject::Volume => "Volume", _ => "Network" };
                let text = format!("Delete {} '{name}'?{}", what.to_lowercase(), if k == DockerObject::Volume { " Its data is lost." } else { "" });
                let force = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let f = force.clone();
                let mut d = ConfirmDialog::new(&format!("Delete {what}"), &text, "Delete", move |a| {
                    let force = f.load(std::sync::atomic::Ordering::Relaxed);
                    a.panel::<Services, _>(T, |p, a| p.docker.act(a, vec![oid.clone()], "deleting\u{2026}", move || ide_docker::remove(&ep, k, &[oid], force)));
                });
                if k == DockerObject::Image {
                    d = d.checkbox("Force (also untag / remove when used by stopped containers)", move |on| force.store(on, std::sync::atomic::Ordering::Relaxed));
                }
                a.open_dialog(Box::new(d));
            }
            _ => {}
        },
    }
}

fn container(p: &mut Services, a: &mut App, i: usize, cid: String, id: u32) {
    let ep = p.docker.conns[i].c.endpoint.clone();
    let Some(c) = p.docker.container(i, &cid).cloned() else { return };
    let op = match id {
        D_START => (ContainerOp::Start, "starting\u{2026}"),
        D_STOP => (ContainerOp::Stop, "stopping\u{2026}"),
        D_RESTART => (ContainerOp::Restart, "restarting\u{2026}"),
        D_PAUSE => (ContainerOp::Pause, "pausing\u{2026}"),
        D_UNPAUSE => (ContainerOp::Unpause, "resuming\u{2026}"),
        D_DELETE => {
            let text = format!("Delete container '{}'?{}", c.name, if c.running() { " It is running and will be stopped." } else { "" });
            return a.open_dialog(Box::new(ConfirmDialog::new("Delete Container", &text, "Delete", move |a| {
                a.panel::<Services, _>(T, |p, a| p.docker.act(a, vec![cid.clone()], "deleting\u{2026}", move || ide_docker::remove(&ep, DockerObject::Container, &[cid], c.running())));
            })));
        }
        D_TERMINAL | D_ROOT => {
            // Empty values are docker's own defaults: the image's user and working directory.
            let up = ide_remote::devcontainer::Up { container: cid, user: if id == D_ROOT { "root".into() } else { String::new() }, folder: String::new() };
            let dir = a.project.clone().unwrap_or_else(std::env::temp_dir);
            a.show_tool(Tool::Terminal);
            a.panel::<crate::win::terminal::Terminal, _>(Tool::Terminal, |t, a| t.container_tab(a, dir, up));
            return;
        }
        _ => return,
    };
    p.docker.act(a, vec![cid.clone()], op.1, move || ide_docker::container_op(&ep, &[cid], op.0));
    p.dirty = true;
}

fn compose(p: &mut Services, a: &mut App, i: usize, name: String, id: u32) {
    let c = &p.docker.conns[i].c;
    let (ep, key) = (c.endpoint.clone(), format!("docker/{}/compose/{name}", c.id));
    let (files, dir) = p.docker.containers(i, &name).next().map(|c| (c.compose_files.clone(), c.compose_working_dir.clone())).unwrap_or_default();
    let (op, title) = match id {
        D_START => (ComposeOp::Start, format!("Starting {name}")),
        D_STOP => (ComposeOp::Stop, format!("Stopping {name}")),
        D_RESTART => (ComposeOp::Restart, format!("Restarting {name}")),
        D_DELETE => (ComposeOp::Down, format!("Removing {name}")),
        _ => return,
    };
    let run = move |p: &mut Services, a: &mut App| {
        if p.docker.op.is_none() {
            p.docker.busy.insert(key, "working\u{2026}");
            p.dirty = true;
        }
        p.docker.start_op(a, title, move |c, out| ide_docker::compose_op(&ep, &name, &files, dir.as_deref(), op, c, out));
    };
    if op != ComposeOp::Down {
        return run(p, a);
    }
    let text = format!("Stop and remove the containers and networks of '{}'?", p.row().map(|r| r.label.trim_start_matches("Docker-compose: ").to_owned()).unwrap_or_default());
    a.open_dialog(Box::new(ConfirmDialog::new("Compose Down", &text, "Down", move |a| {
        a.panel::<Services, _>(T, run);
    })));
}

pub(super) fn poll(p: &mut Services, a: &mut App) {
    let mut relist = false;
    while let Ok(m) = p.docker.rx.try_recv() {
        let d = &mut p.docker;
        match m {
            Msg::Listed(id, snap) => {
                let Some(i) = d.conns.iter().position(|c| c.c.id == id) else { continue };
                let c = &mut d.conns[i];
                c.loading = false;
                if c.c.disconnected { continue }
                c.snap = Some(*snap);
                if std::mem::take(&mut c.again) {
                    d.list(a, i);
                } else if d.awake {
                    d.watch(a, i);
                }
            }
            Msg::Changed(id) => if let Some(i) = d.conns.iter().position(|c| c.c.id == id) && d.awake { d.list(a, i) },
            Msg::WatchEnded(id) => if let Some(i) = d.conns.iter().position(|c| c.c.id == id) {
                // The daemon went away: the next listing says so and Try Again watches anew.
                d.conns[i].watch = None;
                if d.awake { d.list(a, i) }
            },
            Msg::Done(ids, r) => {
                for i in &ids { d.busy.remove(i); }
                if let Err(e) = r { a.notice("Docker", e, 2, vec![]) }
                relist = true;
            }
            Msg::Detail(g, r) => if let Some(x) = d.detail.as_mut().filter(|x| x.generation == g) {
                x.state = r.unwrap_or_else(State::Error);
            },
            Msg::Stats(g, s) => if let Some(x) = d.detail.as_mut().filter(|x| x.generation == g) {
                x.stats.push(s);
                if x.stats.len() > 90 { x.stats.drain(..30); }
            },
            Msg::Progress(l) => if let Some(o) = &mut d.op && !l.trim().is_empty() { o.line = l },
            Msg::OpDone(r) => {
                d.busy.retain(|k, _| !k.contains("/compose/"));
                if let Some(o) = d.op.take() {
                    match r {
                        Ok(()) if o.cancel.is_cancelled() => a.flash("Cancelled"),
                        Ok(()) => a.flash(format!("{}: done", o.title)),
                        Err(e) => a.notice(o.title, e, 2, vec![]),
                    }
                }
                relist = true;
            }
        }
        p.dirty = true;
    }
    if relist && p.docker.awake {
        for i in 0..p.docker.conns.len() { p.docker.list(a, i) }
    }
}

// ------------------------------------------------------------------ painting

pub(super) fn paint(p: &mut Services, a: &mut App, r: R, row: &Row) {
    let n = &row.node;
    let i = conn_of(n).unwrap_or(0);
    let conn = p.docker.conns[i].c.clone();
    let Node::Object(_, kind, id) = n else {
        p.docker.detail = None;
        p.log_id = 0;
        let body = p.paint_title(a, r, row.icon, &row.label, &row.detail, row.tone, false);
        return overview(p, a, body, row, i);
    };
    let c = p.docker.container(i, id).cloned();
    let running = c.as_ref().is_some_and(|c| c.running());
    let tabs = tabs(n, running);
    let tab = if tabs.contains(&p.docker.tab) { p.docker.tab } else { Tab::Dashboard };
    p.docker.show(a, i, (conn.id, *kind, id.clone(), tab, running, a.theme.dark));
    let detail = c.map_or(row.detail.clone(), |c| if p.docker.busy.contains_key(id) { row.detail.clone() } else if c.compose_service.is_some() { format!("{} \u{b7} {}", c.status, c.name) } else { format!("{} \u{b7} {}", c.status, c.image) });
    let body = p.paint_title(a, r, row.icon, &row.label, &detail, row.tone, false);
    let mut x = r.x + 8.0;
    for t in tabs {
        let w = a.session_tab_w(t.label(), "", false, false);
        if x + w > r.r() { break }
        a.session_tab(x, body.y + 15.0, w, None, t.label(), "", *t == tab, true, Hit::Panel(T, TAB + *t as u32), None);
        x += w + 4.0;
    }
    let d = p.docker.detail.take().unwrap();
    let text = matches!(d.state, State::Text(_));
    if text {
        let n = if tab == Tab::Log { 5.0 } else { 4.0 };
        let bx = body.r() - 4.0 - n * 28.0;
        if bx > x { p.log_tools(a, bx, body.y + 2.0, tab == Tab::Log) }
    }
    a.gfx.fill(R::new(body.x, body.y + 30.0, body.w, 1.0), a.theme.border);
    let mut area = R::new(body.x, body.y + 31.0, body.w, (body.h - 31.0).max(0.0));
    if tab == Tab::Files && area.h > 60.0 {
        let t = a.theme;
        let mut tx = area.x + 12.0;
        if d.file.is_some() {
            let w = a.button_w("Back");
            a.ui_button(R::new(area.x + 8.0, area.y + 3.0, w, 22.0), "Back", false, true, Hit::Panel(T, F_BACK));
            tx += w + 6.0;
        }
        a.gfx.text(d.file.as_deref().unwrap_or(&d.path), R::new(tx, area.y, area.r() - tx - 8.0, 28.0), Font::Ui13, t.fg_secondary, Align::Left);
        area = R::new(area.x, area.y + 28.0, area.w, area.h - 28.0);
    }
    match &d.state {
        State::Text(log) => p.show_log(a, area, log, tab != Tab::Log),
        other => {
            p.log_id = 0;
            p.area = area;
            match other {
                State::Loading => a.ui_empty(area, "Loading\u{2026}", &[]),
                State::Error(e) => { a.gfx.paragraph(e, R::new(area.x + 16.0, area.y + 12.0, area.w - 32.0, area.h - 12.0), Font::Ui13, a.theme.danger); }
                State::Dash(s) => p.paint_sections(a, area, s, &d.stats),
                State::Files(v) => files(p, a, area, v, d.path != "/"),
                State::Text(_) => {}
            }
        }
    }
    p.docker.detail = Some(d);
}

fn files(p: &mut Services, a: &mut App, r: R, v: &[Entry], up: bool) {
    let t = a.theme;
    let up = usize::from(up);
    let n = v.len() + up;
    p.detail_h = n as f32 * ROW_H + 6.0;
    p.detail_scroll = p.detail_scroll.min((p.detail_h - r.h).max(0.0));
    if n == 0 {
        return a.ui_empty(r, "The folder is empty", &[]);
    }
    a.gfx.clip(r);
    let first = (p.detail_scroll / ROW_H) as usize;
    for i in first..(first + (r.h / ROW_H) as usize + 2).min(n) {
        let row = R::new(r.x + 4.0, r.y + 2.0 + i as f32 * ROW_H - p.detail_scroll, r.w - 8.0, ROW_H);
        a.ui_row_bg(row, false, false, Hit::Panel(T, FILE + i as u32));
        let e = i.checked_sub(up).map(|k| &v[k]);
        let (name, dir) = e.map_or(("..", true), |e| (e.name.as_str(), e.dir));
        a.gfx.icon(if dir { icons::FOLDER16 } else { icons::for_file(name) }, t.dark, row.x + 8.0, row.y + 4.0, 16.0);
        let wide = row.w > 420.0;
        a.gfx.text(name, R::new(row.x + 30.0, row.y, (row.w - if wide { 330.0 } else { 36.0 }).max(0.0), ROW_H), Font::Ui13, t.fg_strong, Align::Left);
        if let Some(e) = e.filter(|_| wide) {
            for (s, dx, w) in [(&e.size, 296.0, 70.0), (&e.date, 214.0, 100.0), (&e.mode, 104.0, 98.0)] {
                a.gfx.text(s, R::new(row.r() - dx, row.y, w, ROW_H), Font::Ui12, t.fg_muted, Align::Left);
            }
        }
    }
    a.gfx.unclip();
    a.ui_vscroll(r, p.detail_h, p.detail_scroll, None);
}

/// A connection, a compose project or a list: made from the listing alone.
fn overview(p: &mut Services, a: &mut App, r: R, row: &Row, i: usize) {
    use dash::{Cell, Link};
    let c = &p.docker.conns[i];
    let id = c.c.id.clone();
    if c.c.disconnected {
        return a.ui_empty(r, "Disconnected", &[("Connect", Hit::Panel(T, D_CONNECT))]);
    }
    let Some(s) = &c.snap else { return a.ui_empty(r, "Connecting\u{2026}", &[]) };
    if let Some((title, more)) = availability(s) {
        let t = a.theme;
        a.gfx.text(title, R::new(r.x + 16.0, r.y + 12.0, r.w - 32.0, 22.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        let h = a.gfx.paragraph(&more, R::new(r.x + 16.0, r.y + 38.0, r.w - 32.0, (r.h - 80.0).max(20.0)), Font::Ui13, t.fg_muted);
        let w = a.button_w("Try Again");
        a.ui_button(R::new(r.x + 16.0, r.y + 48.0 + h, w, 26.0), "Try Again", false, !c.loading, Hit::Panel(T, D_REFRESH));
        return;
    }
    let link = |x: &DockerContainer| Cell::link(&x.name, Link::Select(format!("docker/{id}/container/{}", x.id)));
    let table = |title: &str, v: Vec<&DockerContainer>| Section::table(title, &["Name", "Status", "Image", "Ports"], v.into_iter().map(|x| vec![link(x), Cell::tone(x.status.clone(), container_tone(x)), x.image.clone().into(), x.ports.clone().into()]).collect());
    let mut out = vec![];
    match &row.node {
        Node::Project(_, name) => {
            let v: Vec<&DockerContainer> = s.containers.iter().filter(|x| x.compose_project.as_deref() == Some(name)).collect();
            let up = v.iter().filter(|x| x.running()).count();
            let dir = v.iter().find_map(|x| x.compose_working_dir.clone()).unwrap_or_default();
            let mut props = vec![("Project", name.as_str().into()), ("Status", Cell::tone(format!("{up}/{} running", v.len()), if up > 0 { Tone::Good } else { Tone::Muted })), ("Working directory", Cell::link(&dir, Link::Copy(dir.clone())))];
            for f in v.iter().find(|x| !x.compose_files.is_empty()).into_iter().flat_map(|x| &x.compose_files) {
                props.push(("Compose file", Cell::link(f, Link::File(Path::new(&dir).join(f)))));
            }
            out.push(Section::props("Compose Project", props));
            out.push(table("Services", v));
            let vols = s.volumes.iter().filter(|x| x.compose_project.as_deref() == Some(name)).map(|x| vec![Cell::link(&x.name, Link::Select(format!("docker/{id}/volume/{}", x.name)))]).collect();
            out.push(Section::table("Volumes", &["Name"], vols));
        }
        Node::Section(_, DockerObject::Container) => out.push(table("Containers", s.containers.iter().filter(|x| x.compose_project.is_none()).collect())),
        Node::Section(_, DockerObject::Image) => out.push(Section::table("Images", &["Image", "Size", "Created"], s.images.iter().map(|x| vec![Cell::link(&x.reference(), Link::Select(format!("docker/{id}/image/{}", x.id))), x.size.clone().into(), x.created_since.clone().into()]).collect())),
        Node::Section(_, DockerObject::Network) => out.push(Section::table("Networks", &["Network", "Driver", "Scope"], s.networks.iter().map(|x| vec![Cell::link(&x.name, Link::Select(format!("docker/{id}/network/{}", x.id))), x.driver.clone().into(), x.scope.clone().into()]).collect())),
        Node::Section(_, DockerObject::Volume) => out.push(Section::table("Volumes", &["Volume", "Driver"], s.volumes.iter().map(|x| vec![Cell::link(&x.name, Link::Select(format!("docker/{id}/volume/{}", x.name))), x.driver.clone().into()]).collect())),
        _ => {
            let DockerAvailability::Ready { client_version, server_version, context } = &s.availability else { return };
            out.push(Section::props("Docker Connection", vec![
                ("Name", c.c.name.as_str().into()),
                ("Status", Cell::tone("Connected", Tone::Good)),
                ("Server version", server_version.as_str().into()),
                ("Client version", client_version.as_str().into()),
                ("Context", context.clone().unwrap_or_default().into()),
                ("Containers", format!("{} running, {} in all", s.containers.iter().filter(|x| x.running()).count(), s.containers.len()).into()),
                ("Images", s.images.len().to_string().into()),
                ("Networks", s.networks.len().to_string().into()),
                ("Volumes", s.volumes.len().to_string().into()),
            ]));
            if !s.errors.is_empty() {
                out.push(Section::table("Problems", &["Message"], s.errors.iter().map(|e| vec![Cell::tone(e.clone(), Tone::Bad)]).collect()));
            }
        }
    }
    p.paint_sections(a, r, &out, &[]);
}

// ------------------------------------------------------------------ connection dialog

const KINDS: [(&str, &str); 4] = [
    ("Docker CLI default (DOCKER_HOST / current context)", ""),
    ("Named pipe or Unix socket", "Socket path or Engine API URL:"),
    ("TCP / SSH host", "Engine API URL:"),
    ("Docker context", "Context name:"),
];
const C_OK: u32 = 1;
const C_CANCEL: u32 = 2;
const C_KIND: u32 = 20;
const C_NAME: u32 = 21;
const C_TLS: u32 = 23;
const C_PICK: u32 = 30;

pub(super) struct ConnectionDialog {
    old: Option<DockerConnection>,
    kind: usize,
    /// Name, address, certificates folder.
    fields: [TextField; 3],
    focus: usize,
    error: String,
    done: bool,
}

impl ConnectionDialog {
    fn new(old: Option<DockerConnection>) -> Self {
        let (kind, at, tls) = match old.as_ref().map(|o| &o.endpoint) {
            Some(DockerEndpoint::Socket { path }) => (1, path.clone(), String::new()),
            Some(DockerEndpoint::Tcp { host, tls_cert_dir }) => (2, host.clone(), tls_cert_dir.clone().unwrap_or_default()),
            Some(DockerEndpoint::Context { name }) => (3, name.clone(), String::new()),
            _ => (0, String::new(), String::new()),
        };
        let name = old.as_ref().map_or("Docker".into(), |o| o.name.clone());
        Self { old, kind, fields: [TextField::new(name), TextField::new(at), TextField::new(tls).placeholder("contains ca.pem, cert.pem and key.pem")], focus: 0, error: String::new(), done: false }
    }

    fn endpoint(&self) -> Option<DockerEndpoint> {
        let v = self.fields[1].text.trim().to_owned();
        match self.kind {
            0 => return Some(DockerEndpoint::Default),
            _ if v.is_empty() || v.starts_with('-') => return None,
            1 => Some(DockerEndpoint::Socket { path: v }),
            2 => Some(DockerEndpoint::Tcp { host: v, tls_cert_dir: Some(self.fields[2].text.trim().to_owned()).filter(|t| !t.is_empty()) }),
            _ => Some(DockerEndpoint::Context { name: v }),
        }
    }

    fn ok(&self) -> bool {
        self.endpoint().is_some() && !self.fields[0].text.trim().is_empty()
    }

    fn save(&mut self, a: &mut App) {
        let Some(endpoint) = self.endpoint().filter(|_| self.ok()) else { return };
        let id = self.old.as_ref().map_or_else(|| format!("c{}", runconfig::fresh_id()), |o| o.id.clone());
        let new = DockerConnection { id: id.clone(), name: self.fields[0].text.trim().to_owned(), endpoint, disconnected: false };
        let r = a.panel::<Services, _>(T, |p, a| {
            p.docker.load();
            let d = &mut p.docker;
            let before = d.conns.iter().map(|c| c.c.clone()).collect::<Vec<_>>();
            let i = d.conns.iter().position(|c| c.c.id == id).unwrap_or_else(|| {
                d.conns.push(Conn { c: new.clone(), snap: None, loading: false, again: false, watch: None });
                d.conns.len() - 1
            });
            d.conns[i].c = new;
            if let Err(e) = d.save() {
                d.conns.truncate(before.len());
                for (c, b) in d.conns.iter_mut().zip(before) { c.c = b }
                return Err(e);
            }
            d.detail = None;
            d.conns[i].snap = None;
            if let Some(w) = d.conns[i].watch.take() { w.cancel() }
            d.list(a, i);
            p.sel = Some(format!("docker/{id}"));
            p.dirty = true;
            Ok(())
        });
        match r {
            Some(Err(e)) => self.error = e,
            _ => self.done = true,
        }
    }

    /// Fields the kind has.
    fn count(&self) -> usize {
        [1, 2, 3, 2][self.kind]
    }
}

impl Dialog for ConnectionDialog {
    fn title(&self) -> String {
        if self.old.is_some() { "Edit Docker Connection" } else { "New Docker Connection" }.into()
    }
    fn size(&self) -> (f32, f32) {
        (480.0, 340.0)
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let mut y = b.y + 8.0;
        let mut label = |a: &mut App, s: &str, y: &mut f32| {
            a.gfx.text(s, R::new(b.x + 16.0, *y, b.w - 32.0, 20.0), Font::Ui13, a.theme.fg_secondary, Align::Left);
            *y += 22.0;
        };
        label(a, "Name:", &mut y);
        a.ui_field(&mut self.fields[0], R::new(b.x + 16.0, y, b.w - 32.0, 28.0), self.focus == 0, Hit::Dialog(C_NAME));
        y += 36.0;
        label(a, "Connect to Docker daemon with:", &mut y);
        a.ui_combo(R::new(b.x + 16.0, y, b.w - 32.0, 28.0), KINDS[self.kind].0, Hit::Dialog(C_KIND));
        y += 36.0;
        for i in 1..self.count() {
            label(a, if i == 1 { KINDS[self.kind].1 } else { "Certificates folder (TLS, optional):" }, &mut y);
            if i == 1 {
                self.fields[1].placeholder = ["", if cfg!(windows) { "npipe:////./pipe/docker_engine" } else { "/var/run/docker.sock" }, "tcp://build-host:2376 or ssh://me@build-host", "desktop-linux"][self.kind].into();
            }
            a.ui_field(&mut self.fields[i], R::new(b.x + 16.0, y, b.w - 32.0, 28.0), self.focus == i, Hit::Dialog(C_NAME + i as u32));
            y += 36.0;
        }
        if !self.error.is_empty() {
            a.gfx.text(&self.error, R::new(b.x + 16.0, y, b.w - 32.0, 20.0), Font::Ui13, a.theme.danger, Align::Left);
        }
        let ok = self.ok();
        crate::win::dialogs::ok_cancel(a, b, "OK", ok);
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            C_KIND => {
                let r = a.hit_rect(Hit::Dialog(C_KIND));
                a.open_menu_below(KINDS.iter().enumerate().map(|(i, k)| MenuItem::new(k.0, Action::Dialog(C_PICK + i as u32)).checked(i == self.kind)).collect(), r);
            }
            C_NAME..=C_TLS => {
                self.focus = (id - C_NAME) as usize;
                let r = a.hit_rect(Hit::Dialog(id));
                let f = self.focus;
                self.fields[f].click(a, r, x, y, crate::win::input::mods().shift, clicks);
            }
            _ => self.action(a, id),
        }
    }
    fn action(&mut self, a: &mut App, id: u32) {
        match id {
            i if (C_PICK..C_PICK + 4).contains(&i) => {
                self.kind = (i - C_PICK) as usize;
                self.focus = self.focus.min(self.count() - 1);
                self.error.clear();
            }
            C_OK => self.save(a),
            C_CANCEL => self.done = true,
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE => self.done = true,
            VK_RETURN => self.save(a),
            VK_TAB => self.focus = (self.focus + if m.shift { self.count() - 1 } else { 1 }) % self.count(),
            _ => return self.fields[self.focus].key(vk, m, a.hwnd),
        }
        true
    }
    fn char(&mut self, _: &mut App, ch: char) -> bool {
        self.fields[self.focus].char(ch)
    }
    fn text_cursor(&self, id: u32) -> bool {
        (C_NAME..=C_TLS).contains(&id)
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}
