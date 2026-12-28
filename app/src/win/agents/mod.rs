//! Coding agents, as in OpenIDEA: **New Task** in the main toolbar opens a *New Agent Task* editor
//! tab ("What should the agent do?"), starting a task turns that tab into the task's
//! conversation, and the **Agents** tool window lists the tasks. The work is done by the agents'
//! own CLIs (Claude Code, Codex, Gemini CLI, Grok, Copilot, Cursor, OpenCode, Qwen, Kimi…),
//! which `ide-agent` drives over their native protocol or ACP — nothing heavy runs in Osiris
//! itself, and nothing at all until an agent page is opened.

pub mod alerts;
mod ask;
pub mod automations;
mod board;
mod changes;
mod chat;
mod complete;
mod facts;
pub mod hub;
mod machines;
pub mod mcp;
pub mod md;
pub mod settings;
#[cfg(test)]
mod tests;

use super::app::{App, Focus, Hit, OpenDoc};
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::menu::{Action, MenuItem};
use super::panel::Panel;
use super::tools::Tool;
use super::ui::TextField;
use crate::icons::{self, Icon};
use hub::{Hub, TaskView};
use ide_agent::{AgentConfigChoice, AgentEntry, AgentStatus, AgentToolStatus, Isolation, NewAgentTask};
use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const HOME: &str = "agent:home";

macro_rules! agent_icon {
    ($p:literal) => {
        Icon {
            light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/agents/", $p, ".svg")),
            dark: None,
        }
    };
    ($p:literal, dark) => {
        Icon {
            light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/agents/", $p, ".svg")),
            dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/agents/", $p, "_dark.svg"))),
        }
    };
}

pub const TW_AGENTS: Icon = Icon {
    light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/toolwindows/agents@20x20.svg")),
    dark: None,
};
const AGENTS_16: Icon = Icon {
    light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/toolwindows/agents.svg")),
    dark: None,
};
const ERROR: Icon = Icon {
    light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/status/error.svg")),
    dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/status/error_dark.svg"))),
};
const SUCCESS: Icon = Icon {
    light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/status/success.svg")),
    dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/status/success_dark.svg"))),
};
const WARNING: Icon = Icon {
    light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/status/warning.svg")),
    dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/status/warning_dark.svg"))),
};
const PAPERCLIP: Icon = Icon {
    light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/general/paperclip.svg")),
    dark: None,
};

const UNDO: Icon = Icon {
    light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/general/undo.svg")),
    dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/general/undo_dark.svg"))),
};

/// Actions from here on open the n-th task a notification was about.
const NOTICED: u32 = 1_000_000;

/// The icon of an agent (by its id, or the built-in it is an instance of).
pub fn provider_icon(id: &str) -> Icon {
    match id.trim_end_matches("-acp") {
        "claude" => agent_icon!("claude"),
        "codex" => agent_icon!("codex", dark),
        "gemini" => agent_icon!("gemini"),
        "grok" | "grok-build" => agent_icon!("grok-build"),
        "copilot" => agent_icon!("copilot", dark),
        "cursor" => agent_icon!("cursor", dark),
        "opencode" => agent_icon!("opencode", dark),
        "qwen" => agent_icon!("qwen"),
        "qoder" | "qodercn" => agent_icon!("qoder", dark),
        "kimi" => agent_icon!("kimi", dark),
        "goose" => agent_icon!("goose", dark),
        "auggie" => agent_icon!("auggie", dark),
        "kiro" => agent_icon!("kiro"),
        "vibe" => agent_icon!("vibe"),
        "omp" => agent_icon!("omp"),
        "hermes" => agent_icon!("hermes"),
        "antigravity" => agent_icon!("antigravity-acp"),
        "codebuddy" => agent_icon!("codebuddy-code"),
        _ => AGENTS_16,
    }
}

/// What a click on one of the page's dynamic hits means.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    BoardToggle(String,bool),
    OpenPage(String),
    ShowArchived,
    Card(String),
    CardMenu(String),
    CardAct(String, board::Act),
    TaskMenu,
    Handoff(String),
    SwarmPick(String),
    SwarmPosts,
    SwarmInput,
    SwarmSend,
    Member(String, String),
    Machine(String, bool),
    MachineParallel(String, i32),
    OpenSsh,
    AutoNew,
    AutoImport,
    AutoToggle(String, bool),
    AutoRun(String),
    AutoEdit(String),
    AutoDelete(String),
    AutoExport(String),
    AutoLast(String),
    Changes,
    /// The changed files of a turn, or of the whole task.
    ChangesOf(Option<usize>),
    TurnChanges(usize),
    RollBackTo(u32),
    ChangeFile(std::path::PathBuf),
    OpenFile(std::path::PathBuf),
    /// Entry, question and option; the entry's other controls.
    Ask(usize, usize, usize),
    AskField(usize, usize),
    AskSubmit(usize),
    AskSkip(usize),
    ToAsk,
    /// Opens or folds the run of tool calls that starts at an entry.
    Run(usize),
    Resume,
    DismissInterrupted,
    HomeInput,
    Send,
    Stop,
    Plus,
    AgentPicker,
    Config(String),
    Isolation,
    OpenSettings,
    SignIn(String),

    SessionInput,
    RemoveImage(String,usize),
    Zoom(u64),
    Stream,
    CopyCode(String),
    ToLatest,
    QueueNow(String),
    QueueEdit(String),
    QueueDrop(String),
    Expand(usize),
    Permission(u32, Option<String>),
    Row(String),
    ListNew,
    Retry,
    LoadModels,
    Complete(usize),
    CompleteArea,
    Rollback(Option<String>),
}

/// Menu items the panel opened: `Action::Panel(Tool::Agents, MENU + i)`.
#[derive(Clone, Debug)]
enum Pick {
    Schedule(u64,bool),Board,Swarm,
    Page(&'static str),
    Rename(String),
    Fork(String),
    Archive(String, bool),
    Handoff(String, String),
    AllChanges(String),
    Apply(String),
    Integrate(String, bool),
    RemoveMember(String, String),
    MoveMember(String, String, Option<String>),Compare(String,Vec<AgentConfigChoice>),
    MemoryMode(ide_core::settings::AutoMemoryMode),
    SkillMode(String,ide_core::settings::AgentSkillMode),
    Catalog(bool),
    Provider(String),
    AddAgent,
    Config(String, String),
    RefreshModels(String),
    Isolation(Isolation),
    McpServers,
    CodingAgents,
    Attach,
    OpenTask(String),
    StopTask(String),
    DeleteTask(String),
    CopyMessage(String),
}

const DYN: u32 = 10_000;
/// Hits of the Agents tool window (painted in the same frame as a page).
const LIST: u32 = 30_000;
const MENU: u32 = 50_000;

/// Entry and place in its text.
type StreamPos = (usize, md::Pos);

#[derive(Default)]
struct Session {
    changes:Option<std::sync::mpsc::Receiver<Result<Vec<ide_agent::AgentChange>,String>>>,
    files:Option<Result<Vec<ide_agent::AgentChange>,String>>,
    file_scroll:f32,
    input: TextField,
    scroll: f32,
    follow: bool,
    content_h: f32,
    /// Laid-out entries: index → (text hash, width, dark, layout).
    layouts: HashMap<usize, (u64, f32, bool, md::Rendered)>,
    /// Further texts of an entry: a question's options.
    parts: HashMap<(usize, usize), (u64, f32, md::Rendered)>,
    // Arc::make_mut detaches weak references on streamed updates.
    heights: Vec<(std::sync::Weak<AgentEntry>, chat::Shape, f32)>,
    shapes: Vec<chat::Shape>,
    /// Width, dark theme and fonts of the layouts.
    geometry: Option<(f32, bool, u64)>,
    /// Entries the user opened or folded, and runs of tool calls that are open.
    expanded: HashMap<usize, bool>,
    runs: HashSet<usize>,
    /// Entries seen by the last paint, and how much of the streaming reply is shown.
    known: usize,
    reveal: Option<chat::Reveal>,
    cut: Option<(usize, usize)>,
    /// Answers being given to the agent's questions, by entry.
    answers: HashMap<usize, ask::Answers>,
    ask_field: Option<(usize, usize)>,
    ask_rects: HashMap<(usize, usize), R>,
    /// The turn whose changes are listed; `None` for the whole task's.
    scope: Option<usize>,
    /// Selected text of the conversation: where the mouse went down and where it is.
    sel: Option<(StreamPos, StreamPos)>,
    /// The texts painted last, with their place.
    origins: Vec<(usize, f32, f32)>,
    /// The conversation's box.
    stream_r: R,
    /// Entry rectangles of the last paint (for right-click copy and links).
    rects: Vec<(usize, R, f32)>,
    rollback: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
}

impl Session {
    /// Entry `i` is laid out again.
    fn dirty(&mut self, i: usize) {
        if let Some(h) = self.heights.get_mut(i) {
            h.0 = std::sync::Weak::new();
        }
    }
}

/// The open `@`/`/` completion list of the focused composer.
struct Comp {
    page: String,
    trig: char,
    start: usize,
    items: Vec<CompItem>,
    sel: usize,
    top: usize,
    loading: bool,
}

struct CompItem {
    label: String,
    detail: String,
    insert: String,
    path: Option<std::path::PathBuf>,
}

type CmdResult = (String, Result<Vec<ide_agent::AgentCommand>, String>);
type DiffResult = Result<super::diff::DiffRequest, String>;
type AllDiffs = Result<(String, Vec<super::diff::DiffRequest>), String>;

pub struct Agents {
    hub: Option<Arc<Hub>>,
    error: Option<String>,
    memory:ide_agent::AgentMemoryOverrides,
    skills:std::collections::BTreeMap<String,ide_core::settings::AgentSkillMode>,
    home: TextField,
    provider: String,
    config: Vec<AgentConfigChoice>,
    isolation: Isolation,
    pictures: std::collections::HashMap<String,Vec<ide_agent::AgentImage>>,
    zoom: Option<(String,u64)>,
    attachments: Vec<std::path::PathBuf>,
    starting: Option<u64>,
    next_key: u64,

    sessions: HashMap<String, Session>,
    list_scroll: f32,
    targets: Vec<Target>,
    list_targets: Vec<Target>,
    in_list: bool,
    picks: Vec<Pick>,
    /// The text field that has the caret: Home or a task id.
    field: Option<String>,
    field_r: R,
    /// The mouse selects text in the composer.
    selecting: bool,
    /// …or in the conversation.
    selecting_stream: bool,
    /// Where the agent page was last painted.
    page_r: R,
    seen: u64,
    comp: Option<Comp>,
    /// The composer box the completion list is attached to.
    comp_anchor: R,
    /// `@` mentions inserted: (relative path, file); sent when still in the text.
    mentions: Vec<(String, std::path::PathBuf)>,
    /// Slash commands by `provider\u{1}task`.
    commands: HashMap<String, Vec<ide_agent::AgentCommand>>,
    cmd_loading: HashSet<String>,
    cmd_chan: (std::sync::mpsc::Sender<CmdResult>, std::sync::mpsc::Receiver<CmdResult>),
    diff_chan: (std::sync::mpsc::Sender<DiffResult>, std::sync::mpsc::Receiver<DiffResult>),
    all_chan: (std::sync::mpsc::Sender<AllDiffs>, std::sync::mpsc::Receiver<AllDiffs>),
    /// Archived tasks are listed too.
    show_archived: bool,
    board_scroll: f32,
    auto_scroll: f32,
    /// A fork in flight (its key in `Store::started`).
    forking: Option<u64>,
    swarm_sel: Option<String>,
    swarm_input: TextField,
    swarm_input_r: R,
    swarm_scroll: f32,
    swarm_follow: bool,
    /// Last status seen per task, for the Windows notifications on changes.
    statuses: HashMap<String, AgentStatus>,
    /// The tasks of the notifications' Open links.
    noticed: Vec<String>,
    fonts: Option<chat::Fonts>,
    /// A repaint for the streaming text is on its way.
    frame: Arc<AtomicBool>,
}

impl Default for Agents {
    fn default() -> Self {
        Self {
            hub: None,
            error: None,
            memory:Default::default(),skills:Default::default(),home: TextField::default().multiline().placeholder("Describe a task. @ for files, / for commands"),
            provider: crate::state::get("agents.provider").unwrap_or_else(|| "claude".into()),
            config: Vec::new(),
            isolation: Isolation::Local,
            pictures:Default::default(),zoom:None,attachments: Vec::new(),
            starting: None,
            next_key: 1,

            sessions: HashMap::new(),
            list_scroll: 0.0,
            targets: Vec::new(),
            list_targets: Vec::new(),
            in_list: false,
            picks: Vec::new(),
            field: Some(HOME.into()),
            field_r: R::default(),
            selecting: false,
            selecting_stream: false,
            page_r: R::default(),
            seen: 0,
            comp: None,
            comp_anchor: R::default(),
            mentions: Vec::new(),
            commands: HashMap::new(),
            cmd_loading: HashSet::new(),
            cmd_chan: std::sync::mpsc::channel(),
            diff_chan: std::sync::mpsc::channel(),
            all_chan: std::sync::mpsc::channel(),
            show_archived: false,
            board_scroll: 0.0,
            auto_scroll: 0.0,
            forking: None,
            swarm_sel: None,
            swarm_input: TextField::default().multiline().placeholder("Post to the board. @name to address a member, @all for everyone"),
            swarm_input_r: R::default(),
            swarm_scroll: 0.0,
            swarm_follow: true,
            statuses: HashMap::new(),
            noticed: Vec::new(),
            fonts: None,
            frame: Default::default(),
        }
    }
}

fn hit(id: u32) -> Hit {
    Hit::Panel(Tool::Agents, id)
}

fn status_text(s: AgentStatus) -> &'static str {
    match s {
        AgentStatus::Starting => "Starting…",
        AgentStatus::Running => "Working…",
        AgentStatus::NeedsInput => "Waiting for your answer",
        AgentStatus::Ready => "Ready",
        AgentStatus::Failed => "Failed",
        AgentStatus::Limited => "Usage limit reached",
        AgentStatus::Archived => "Archived",
    }
}

fn busy(s: AgentStatus) -> bool {
    matches!(s, AgentStatus::Starting | AgentStatus::Running | AgentStatus::NeedsInput)
}

fn hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

fn ago(ms: f64) -> String {
    let now =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(ms);
    let s = ((now - ms) / 1000.0).max(0.0) as u64;
    match s {
        0..60 => "now".into(),
        60..3600 => format!("{}m", s / 60),
        3600..86400 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86400),
    }
}

impl Agents {
    fn thumbnails(&mut self,app:&mut App,page:&str,images:&[ide_agent::AgentImage],area:R){
        use base64::Engine;
        use std::hash::{Hash,Hasher};
        let step=(area.w/images.len().max(1) as f32).min(80.);
        for (i,img) in images.iter().enumerate(){
            let mut hash=std::collections::hash_map::DefaultHasher::new();
            img.data.hash(&mut hash);
            let k=hash.finish();
            let r=R::new(area.x+i as f32*step,area.y,(step-3.).max(1.),area.h);
            let bytes=||base64::engine::general_purpose::STANDARD.decode(&img.data).ok();
            app.gfx.picture(k,&bytes,r,true);
            app.push_hit(r,self.target(Target::Zoom(k)));
            if !page.is_empty(){
                let close=R::new(r.r()-18.,r.y,18.,18.);
                app.gfx.fill_round(close,8.,0x333333ff);
                app.gfx.text("×",close,Font::Ui13,0xffffffff,Align::Center);
                app.push_hit(close,self.target(Target::RemoveImage(page.into(),i)));
            }
        }
    }

    fn target(&mut self, t: Target) -> Hit {
        if self.in_list {
            self.list_targets.push(t);
            return hit(LIST + self.list_targets.len() as u32 - 1);
        }
        self.targets.push(t);
        hit(DYN + self.targets.len() as u32 - 1)
    }

    fn target_of(&self, id: u32) -> Option<Target> {
        if id >= LIST {
            self.list_targets.get((id - LIST) as usize).cloned()
        } else if id >= DYN {
            self.targets.get((id - DYN) as usize).cloned()
        } else {
            None
        }
    }

    fn pick(&mut self, label: impl Into<String>, p: Pick) -> MenuItem {
        self.picks.push(p);
        MenuItem::new(label, Action::Panel(Tool::Agents, MENU + self.picks.len() as u32 - 1))
    }

    /// The hub, started on first use.
    fn hub(&mut self, app: &mut App) -> Option<Arc<Hub>> {
        if let Some(h) = &self.hub
            && Some(&h.root) == app.project.as_ref()
        {
            return Some(h.clone());
        }
        let root = app.project.clone()?;
        match hub::hub(&root, &app.notify()) {
            Ok(h) => {
                self.hub = Some(h.clone());
                Some(h)
            }
            Err(e) => {
                self.error = Some(e.to_string());
                None
            }
        }
    }

    fn session(&mut self, id: &str) -> &mut Session {
        self.sessions.entry(id.to_string()).or_insert_with(|| Session {
            input: TextField::default().multiline().placeholder("Ask for follow-up changes"),
            follow: true,
            ..Default::default()
        })
    }

    // ------------------------------------------------------------- home

    fn paint_home(&mut self, app: &mut App, body: R) {
        let t = app.theme;
        let Some(hub) = self.hub(app) else {
            app.ui_empty(body, self.error.as_deref().unwrap_or("Open a project to start an agent task"), &[]);
            return;
        };
        let (provider, probe) = {
            let s = hub.store.lock();
            let p = s
                .provider(&self.provider)
                .or_else(|| s.providers.iter().find(|p| p.installed))
                .or_else(|| s.providers.first());
            if let Some(p) = p
                && p.id != self.provider
            {
                self.provider.clone_from(&p.id);
            }
            (p.cloned(), s.probes.get(&self.provider).cloned())
        };
        let w = (body.w - 80.0).clamp(320.0, 720.0);
        let x = body.x + (body.w - w) / 2.0;
        // The box grows with its text, then scrolls.
        let field_h = composer_h(app, &mut self.home, w, 68.0, (body.h * 0.45).min(560.0));
        let box_h = field_h + 44.0;
        let y = body.y + ((body.h - 112.0) / 2.0 - 40.0).min(body.h - box_h - 90.0).max(60.0);
        app.gfx.text(
            "What should the agent do?",
            R::new(body.x, y - 52.0, body.w, 30.0),
            Font::Ui15,
            t.fg_strong,
            Align::Center,
        );
        // The composer box.
        let focused = self.field.as_deref() == Some(HOME) && app.focus == Focus::Panel(Tool::Agents);
        let bx = R::new(x, y, w, box_h);
        self.comp_anchor = bx;
        app.gfx.fill_round(bx, 10.0, t.island);
        app.gfx.stroke_round(
            bx,
            10.0,
            if focused { t.accent } else { t.border_popup },
            if focused { 2.0 } else { 1.0 },
        );
        let input_r = R::new(bx.x + 2.0, bx.y + 4.0, bx.w - 4.0, bx.h - 44.0);
        self.field_r = input_r;
        paint_field(app, &mut self.home, input_r, focused);
        let h = self.target(Target::HomeInput);
        app.push_hit(input_r, h);
        // Toolbar: + (attach, MCP…), agent picker, its settings, Start.
        let ty = bx.b() - 36.0;
        let mut tx = bx.x + 8.0;
        let plus = self.target(Target::Plus);
        app.ui_icon_button(tx, ty + 4.0, icons::ADD, plus, true);
        tx += 30.0;
        let ap = self.target(Target::AgentPicker);
        let name = provider.as_ref().map(|p| p.name.clone()).unwrap_or_else(|| "Agent".into());
        tx += self.chip(app, tx, ty + 4.0, Some(provider_icon(&self.provider)), &name, ap) + 4.0;
        // The model chip: until the agent's CLI has listed its models, a chip loads them (by
        // itself the first time the page shows that agent) and says how the lookup is going.
        if let Some(p) = provider.as_ref().filter(|p| {
            p.installed && !p.config.iter().any(|o| o.category.as_deref() == Some("model"))
        }) {
            let st = hub.store.lock().models.get(&p.id).cloned();
            if st.is_none() {
                hub.load_models(&p.id, false);
            }
            let st = st.unwrap_or(hub::ModelsState { loading: true, error: None });
            let label = if st.loading {
                "Loading models…"
            } else if st.error.is_some() {
                "Models unavailable · Retry"
            } else {
                "Load models"
            };
            let h = self.target(Target::LoadModels);
            tx += self.chip(app, tx, ty + 4.0, None, label, h) + 4.0;
        }
        for opt in provider
            .iter()
            .flat_map(|p| p.config.iter())
            .filter(|o| matches!(o.category.as_deref(), Some("model" | "thought_level" | "mode")))
        {
            let model = opt.category.as_deref() == Some("model");
            let lookup = model.then(|| hub.store.lock().models.get(&self.provider).cloned()).flatten();
            if !opt.values.is_empty() && lookup.as_ref().is_some_and(|m| !m.loading && m.error.is_none()) {
                self.config.retain(|c| c.id != opt.id || opt.values.iter().any(|v| v.value == c.value));
            }
            let cur = self
                .config
                .iter()
                .find(|c| c.id == opt.id)
                .map(|c| c.value.clone())
                .or_else(|| opt.current.clone())
                .unwrap_or_default();
            let label = opt.values.iter().find(|v| v.value == cur).map(|v| v.name.clone()).unwrap_or(cur);
            let label = match lookup {
                Some(m) if m.loading => "Refreshing models…".to_owned(),
                Some(m) if m.error.is_some() => format!("{label} · Retry"),
                _ if model && label.is_empty() => "Select model".to_owned(),
                _ => label,
            };
            if label.is_empty() || tx > bx.r() - 160.0 {
                continue;
            }
            let h = self.target(Target::Config(opt.id.clone()));
            tx += self.chip(app, tx, ty + 4.0, None, &label, h) + 4.0;
        }
        let can = provider.as_ref().is_some_and(|p| p.installed)
            && (!self.home.text.trim().is_empty()||self.pictures.get(HOME).is_some_and(|v|!v.is_empty()))
            && self.starting.is_none();
        let send = self.target(Target::Send);
        self.send_button(app, R::new(bx.r() - 36.0, ty + 3.0, 28.0, 28.0), can, false, send);
        if !self.attachments.is_empty() {
            let names: Vec<String> = self
                .attachments
                .iter()
                .map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned())
                .collect();
            app.gfx.icon(PAPERCLIP, t.dark, bx.x + 12.0, bx.b() + 8.0, 14.0);
            app.gfx.text(
                &names.join(", "),
                R::new(bx.x + 30.0, bx.b() + 4.0, bx.w - 40.0, 22.0),
                Font::Ui12,
                t.fg_muted,
                Align::Left,
            );
        }
        // Under the box: where the agent works.
        let imgs=self.pictures.remove(HOME).unwrap_or_default();
        let extra=if imgs.is_empty(){0.}else{58.};
        self.thumbnails(app,HOME,&imgs,R::new(bx.x,bx.b()+if self.attachments.is_empty(){4.}else{26.},bx.w,extra));
        self.pictures.insert(HOME.into(),imgs);
        let wy = bx.b()+extra + if self.attachments.is_empty() { 6.0 } else { 28.0 };
        let proj = app
            .project
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        app.gfx.icon(icons::FOLDER, t.dark, bx.x + 10.0, wy + 5.0, 14.0);
        let pw = app.gfx.measure(&proj, Font::Ui12);
        app.gfx.text(&proj, R::new(bx.x + 28.0, wy, pw + 4.0, 24.0), Font::Ui12, t.fg_muted, Align::Left);
        if app.branch.is_some() {
            let iso = self.target(Target::Isolation);
            let label = if self.isolation == Isolation::Worktree { "Worktree" } else { "Local" };
            self.chip(app, bx.x + 40.0 + pw, wy, Some(icons::BRANCH), label, iso);
        }
        // Notes.
        let mut ny = wy + 30.0;
        let note = |app: &mut App, ny: &mut f32, text: &str, warn: bool| {
            app.gfx.text(
                text,
                R::new(bx.x + 4.0, *ny, bx.w, 20.0),
                Font::Ui12,
                if warn { t.danger } else { t.fg_muted },
                Align::Left,
            );
            *ny += 20.0;
        };
        if let Some(e) = &self.error.clone() {
            note(app, &mut ny, e, true);
        }
        if let Some(p) = &provider {
            if !p.installed {
                note(
                    app,
                    &mut ny,
                    &format!("{} was not found on PATH", p.command.split_whitespace().next().unwrap_or(&p.command)),
                    true,
                );
                let mut lx = bx.x + 4.0;
                if p.cli_install_command.is_some() {
                    let h = self.target(Target::SignIn(p.id.clone()));
                    lx += self.link(app, lx, ny, "Install & Sign In", h) + 16.0;
                }
                let h = self.target(Target::OpenSettings);
                self.link(app, lx, ny, "Configure in Settings…", h);
                ny += 22.0;
            } else if let Some(err) = probe.as_ref().and_then(|p| p.error.clone()) {
                note(app, &mut ny, &format!("{} didn't start: {}", p.name, first_line(&err)), true);
                let mut lx = bx.x + 4.0;
                let h = self.target(Target::SignIn(p.id.clone()));
                lx += self.link(app, lx, ny, "Sign In…", h) + 16.0;
                let h = self.target(Target::OpenSettings);
                lx += self.link(app, lx, ny, "Use an API Key…", h) + 16.0;
                let h = self.target(Target::Retry);
                self.link(app, lx, ny, "Retry", h);
                ny += 22.0;
            }
        } else {
            note(app, &mut ny, "Looking for installed agents…", false);
        }
        let _ = ny;
        // Recent tasks under the box, like the session list of the Agents window.
        let tasks: Vec<TaskView> = hub.store.lock().tasks.iter().take(5).map(TaskView::summary).collect();
        if !tasks.is_empty() && body.b() - (wy + 110.0) > 60.0 {
            let mut ry = (wy + 100.0).max(ny + 20.0);
            app.gfx.text("Recent tasks", R::new(bx.x + 4.0, ry, 200.0, 20.0), Font::Ui12, t.fg_muted, Align::Left);
            ry += 24.0;
            for tv in tasks {
                if ry + 26.0 > body.b() {
                    break;
                }
                let h = self.target(Target::Row(tv.task.id.clone()));
                self.task_row(app, R::new(bx.x, ry, bx.w, 26.0), &tv, h, false);
                ry += 26.0;
            }
        }
        self.paint_comp(app);
    }

    fn chip(&mut self, app: &mut App, x: f32, y: f32, ic: Option<Icon>, label: &str, h: Hit) -> f32 {
        let t = app.theme;
        let tw = app.gfx.measure(label, Font::Ui12).min(200.0);
        let w = 6.0 + ic.map(|_| 18.0).unwrap_or(0.0) + tw + 4.0 + 14.0 + 4.0;
        let r = R::new(x, y, w, 24.0);
        if app.hover_is(h) {
            app.gfx.fill_round(r, 5.0, t.toolbar_hover);
        }
        let mut cx = x + 6.0;
        if let Some(i) = ic {
            app.gfx.icon(i, t.dark, cx, y + 4.0, 16.0);
            cx += 18.0;
        }
        app.gfx.text(label, R::new(cx, y, tw + 2.0, 24.0), Font::Ui12, t.fg, Align::Left);
        app.gfx.icon(icons::CHEVRON_DOWN, t.dark, cx + tw + 2.0, y + 5.0, 14.0);
        app.push_hit(r, h);
        w
    }

    fn link(&mut self, app: &mut App, x: f32, y: f32, label: &str, h: Hit) -> f32 {
        let t = app.theme;
        let w = app.gfx.measure(label, Font::Ui12);
        let r = R::new(x, y, w, 20.0);
        // A little slack: text measured to its exact width is sometimes trimmed with "…".
        app.gfx.text(label, R::new(x, y, w + 8.0, 20.0), Font::Ui12, t.link, Align::Left);
        if app.hover_is(h) {
            app.gfx.fill(R::new(x, y + 16.0, w, 1.0), t.link);
        }
        app.push_hit(r, h);
        w
    }

    fn send_button(&mut self, app: &mut App, r: R, enabled: bool, stop: bool, h: Hit) {
        let t = app.theme;
        let bg = if stop {
            t.danger
        } else if enabled {
            t.accent
        } else {
            t.toolbar_hover
        };
        app.gfx.fill_round(r, 7.0, bg);
        if stop {
            app.gfx.fill_round(R::new(r.x + 9.0, r.y + 9.0, 10.0, 10.0), 2.0, 0xffffffff);
        } else {
            let c = if enabled { 0xffffffff } else { t.fg_faint };
            app.gfx.text("↑", r, Font::Ui15, c, Align::Center);
        }
        if enabled || stop {
            app.push_hit(r, h);
        }
    }

    fn task_row(&mut self, app: &mut App, r: R, tv: &TaskView, h: Hit, selected: bool) {
        let t = app.theme;
        if selected {
            app.gfx.fill_round(r, 4.0, t.tree_selected);
        } else if app.hover_is(h) {
            app.gfx.fill_round(r, 4.0, t.tree_hover);
        }
        let s = tv.task.status;
        let dot = match s {
            AgentStatus::Failed | AgentStatus::Limited => t.danger,
            AgentStatus::NeedsInput => t.warning,
            AgentStatus::Running | AgentStatus::Starting => t.accent,
            _ => t.success,
        };
        app.gfx.icon(provider_icon(&tv.task.provider), t.dark, r.x + 8.0, r.y + (r.h - 16.0) / 2.0, 16.0);
        app.gfx.ellipse(r.x + 22.0, r.y + r.h / 2.0 + 5.0, 3.0, dot);
        let when = ago(tv.task.updated_ms);
        let ww = app.gfx.measure(&when, Font::Ui12);
        app.gfx.text(
            &tv.task.title,
            R::new(r.x + 32.0, r.y, r.w - 52.0 - ww, r.h),
            Font::Ui13,
            t.fg_strong,
            Align::Left,
        );
        app.gfx.text(&when, R::new(r.r() - 8.0 - ww, r.y, ww + 8.0, r.h), Font::Ui12, t.fg_muted, Align::Left);
        app.push_hit(r, h);
    }

    // ---------------------------------------------------------- session

    fn paint_session(&mut self, app: &mut App, id: &str, body: R) {
        let t = app.theme;
        let Some(hub) = self.hub(app) else { return };
        // Retain drafts and scroll positions, drop inactive DirectWrite layouts.
        for (other, s) in &mut self.sessions {
            if other != id && s.geometry.take().is_some() {
                s.layouts = Default::default();
                s.parts = Default::default();
                s.heights = Vec::new();
                s.known = 0;
            }
        }
        hub.ensure_loaded(id);
        let Some(tv) = hub.store.lock().task(id).cloned() else {
            app.ui_empty(body, "This task was deleted", &[]);
            return;
        };
        let provider_name = hub
            .store
            .lock()
            .provider(&tv.task.provider)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| tv.task.provider.clone());
        let dark = t.dark;
        let options = crate::state::options();
        let o = &options.agents;
        let w = (body.w - 48.0).clamp(280.0, if o.fit_window_width { f32::MAX } else { 760.0 });
        let x = body.x + (body.w - w) / 2.0;
        let head = self.paint_header(app, &tv, &provider_name, body, x, w);
        // Composer docked at the bottom.
        let page=format!("agent:{id}");
        let imgs=self.pictures.remove(&page).unwrap_or_default();
        let extra=if imgs.is_empty(){0.}else{58.};
        self.session(id);
        let field_h = composer_h(app, &mut self.sessions.get_mut(id).unwrap().input, w, 56.0, (body.h * 0.4).min(280.0));
        let comp_h = field_h + 40.0 + extra;
        let comp = R::new(x, body.b() - comp_h - 12.0, w, comp_h);
        // Out of quota (or failed): offer the other agents, which continue the conversation.
        let others: Vec<(String, String)> = if matches!(tv.task.status, AgentStatus::Limited | AgentStatus::Failed) {
            hub.store.lock().providers.iter().filter(|p| p.installed && p.id != tv.task.provider).map(|p| (p.id.clone(), p.name.clone())).take(4).collect()
        } else {
            Vec::new()
        };
        let queue_h = self.paint_queue(app, &tv, comp.y - 4.0, x, w);
        let banner_h = if others.is_empty() { 0.0 } else { 34.0 };
        if banner_h > 0.0 {
            let br = R::new(x, comp.y - queue_h - banner_h - 4.0, w, banner_h - 4.0);
            app.gfx.fill_round(br, 6.0, t.elev);
            app.gfx.stroke_round(br, 6.0, t.warning, 1.0);
            let msg = if tv.task.status == AgentStatus::Limited { "Usage limit reached. Continue with:" } else { "Continue with another agent:" };
            let mw = app.gfx.measure(msg, Font::Ui12);
            app.gfx.text(msg, R::new(br.x + 10.0, br.y, mw + 4.0, br.h), Font::Ui12, t.fg, Align::Left);
            let mut lx = br.x + 20.0 + mw;
            for (pid, name) in others {
                app.gfx.icon(provider_icon(&pid), t.dark, lx, br.y + (br.h - 16.0) / 2.0, 16.0);
                let h = self.target(Target::Handoff(pid));
                lx += 20.0 + self.link(app, lx + 20.0, br.y + (br.h - 20.0) / 2.0, &name, h) + 14.0;
            }
        }
        let interrupted = tv.task.interrupted.as_ref().filter(|_| !busy(tv.task.status) && o.resume_interrupted != ide_core::settings::ResumeInterruptedPolicy::Off);
        let banner_h = if let Some(intr) = interrupted {
            let br = R::new(x, comp.y - queue_h - banner_h - 34.0, w, 30.0);
            app.gfx.fill_round(br, 6.0, t.elev);
            app.gfx.stroke_round(br, 6.0, t.warning, 1.0);
            app.gfx.icon(WARNING, dark, br.x + 8.0, br.y + 7.0, 16.0);
            app.gfx.text(interruption(intr), R::new(br.x + 30.0, br.y, br.w - 170.0, br.h), Font::Ui12, t.fg, Align::Left);
            let dismiss = self.target(Target::DismissInterrupted);
            let resume = self.target(Target::Resume);
            let dw = app.gfx.measure("Dismiss", Font::Ui12);
            let rw = app.gfx.measure("Resume", Font::Ui12);
            self.link(app, br.r() - 12.0 - dw, br.y + 5.0, "Dismiss", dismiss);
            self.link(app, br.r() - 28.0 - dw - rw, br.y + 5.0, "Resume", resume);
            banner_h + 34.0
        } else {
            banner_h
        };
        let stream = R::new(body.x, head.b(), body.w, comp.y - 8.0 - banner_h - queue_h - head.b());
        self.session(id);
        let s = self.sessions.get_mut(id).unwrap();
        if let Some(rx) = &s.changes {
            match rx.try_recv() {
                Ok(data) => (s.files, s.changes) = (Some(data), None),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => s.changes = None,
                _ => {}
            }
        }
        if s.changes.is_some() || s.files.is_some() {
            self.paint_changes(app, &tv, stream, x, w);
        } else {
            self.paint_stream(app, &tv, stream, x, w);
        }
        let focused = self.field.as_deref() == Some(id) && app.focus == Focus::Panel(Tool::Agents) && self.sessions[id].ask_field.is_none();
        self.comp_anchor = comp;
        app.gfx.fill_round(comp, 10.0, t.island);
        app.gfx.stroke_round(
            comp,
            10.0,
            if focused { t.accent } else { t.border_popup },
            if focused { 2.0 } else { 1.0 },
        );
        self.thumbnails(app,&page,&imgs,R::new(comp.x+5.,comp.y+4.,comp.w-10.,extra));
        let has_images=!imgs.is_empty();
        self.pictures.insert(page,imgs);
        let input_r = R::new(comp.x + 2.0, comp.y + 4.0+extra, comp.w - 4.0, comp.h - 40.0-extra);
        self.field_r = input_r;
        let s = self.session(id);
        let mut input = std::mem::take(&mut s.input);
        paint_field(app, &mut input, input_r, focused);
        let can_send = has_images|| !input.text.trim().is_empty();
        self.session(id).input = input;
        let h = self.target(Target::SessionInput);
        app.push_hit(input_r, h);
        let ty = comp.b() - 32.0;
        let plus = self.target(Target::Plus);
        app.ui_icon_button(comp.x + 8.0, ty + 2.0, icons::ADD, plus, true);
        let mut tx = comp.x + 38.0;
        for opt in
            tv.task.config.iter().filter(|o| matches!(o.category.as_deref(), Some("model" | "thought_level" | "mode")))
        {
            let cur = opt.current.clone().unwrap_or_default();
            let label = opt.values.iter().find(|v| v.value == cur).map(|v| v.name.clone()).unwrap_or(cur);
            if label.is_empty() || tx > comp.r() - 160.0 {
                continue;
            }
            let h = self.target(Target::Config(opt.id.clone()));
            tx += self.chip(app, tx, ty + 2.0, None, &label, h) + 4.0;
        }
        let running = busy(tv.task.status);
        if running && !can_send {
            let h = self.target(Target::Stop);
            self.send_button(app, R::new(comp.r() - 36.0, ty + 1.0, 28.0, 28.0), true, true, h);
        } else {
            let h = self.target(Target::Send);
            self.send_button(app, R::new(comp.r() - 36.0, ty + 1.0, 28.0, 28.0), can_send, false, h);
        }
        self.paint_comp(app);
    }

    /// Title, agent and what Settings › Agents › General shows of the session's use.
    fn paint_header(&mut self, app: &mut App, tv: &TaskView, provider: &str, body: R, x: f32, w: f32) -> R {
        let t = app.theme;
        let options = crate::state::options();
        let o = &options.agents;
        let id = tv.task.id.as_str();
        let head = R::new(body.x, body.y, body.w, 36.0);
        app.gfx.fill(R::new(body.x, head.b() - 1.0, body.w, 1.0), t.border);
        app.gfx.icon(provider_icon(&tv.task.provider), t.dark, x, head.y + 10.0, 16.0);
        let toggle = self.target(Target::Changes);
        let cr = R::new(x + w - 78.0, head.y + 5.0, 78.0, 26.0);
        let s = self.session(id);
        if s.files.is_some() || s.changes.is_some() {
            app.gfx.fill_round(cr, 4.0, t.toolbar_pressed);
        }
        app.button_bg(cr, toggle, 4.0);
        app.gfx.text("Changes", cr, Font::Ui13, t.accent, Align::Center);
        app.hit(cr, toggle);
        let more = self.target(Target::TaskMenu);
        app.ui_icon_button(x + w - 108.0, head.y + 6.0, icons::MORE_V, more, true);
        // From the right: cost, usage limits, context, model and agent, as far as they fit.
        let mut right = x + w - 116.0;
        let left = x + 24.0 + app.gfx.measure(&tv.task.title, Font::Ui13Bold).min(w * 0.4) + 16.0;
        let mut facts: Vec<(String, u32, Option<f32>)> = Vec::new();
        let usage = tv.task.usage.as_ref();
        if o.show_cost && let Some(c) = usage.and_then(|u| u.cost.as_ref()) {
            facts.push((facts::cost(c), t.fg_muted, None));
        }
        if o.show_usage_limits {
            let limits = self.hub.as_ref().and_then(|h| h.store.lock().limits.get(&tv.task.provider).cloned()).unwrap_or_default();
            let now = automations::now_ms();
            let current: Vec<_> = limits.iter().filter(|l| l.resets_ms.is_none_or(|r| r > now)).take(2).collect();
            for l in current.into_iter().rev() {
                facts.push((facts::limit(l), if l.used_percent >= 90.0 { t.danger } else if l.used_percent >= 75.0 { t.warning } else { t.fg_muted }, None));
            }
        }
        if o.show_context_usage && let Some(u) = usage.filter(|u| u.size > 0) {
            let ratio = (u.used as f32 / u.size as f32).clamp(0.0, 1.0);
            facts.push((format!("{:.0}% context", ratio * 100.0), t.fg_muted, Some(ratio)));
        }
        // The composer's model chip already names the model when it can be changed.
        if let Some(m) = tv.task.model.as_ref().filter(|_| !tv.task.config.iter().any(|c| c.category.as_deref() == Some("model"))) {
            facts.push((m.clone(), t.fg_muted, None));
        }
        facts.push((provider.to_string(), t.fg_muted, None));
        for (text, color, ratio) in facts {
            let tw = app.gfx.measure(&text, Font::Ui12);
            if right - tw < left {
                continue;
            }
            app.gfx.text(&text, R::new(right - tw, head.y, tw + 4.0, 36.0), Font::Ui12, color, Align::Left);
            if let Some(ratio) = ratio {
                let meter = R::new(right - tw, head.b() - 8.0, tw, 3.0);
                app.gfx.fill_round(meter, 1.5, t.border_popup);
                app.gfx.fill_round(R::new(meter.x, meter.y, (meter.w * ratio).max(3.0), 3.0), 1.5, if ratio > 0.9 { t.warning } else { t.accent });
            }
            right -= tw + 14.0;
        }
        app.gfx.text(&tv.task.title, R::new(x + 24.0, head.y, (right - x - 24.0).max(60.0), 36.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        head
    }

    /// The selection within entry `i`, first position first.
    fn selected_in(&self, id: &str, i: usize) -> Option<(md::Pos, md::Pos)> {
        let s = self.sessions.get(id)?;
        let (a, b) = s.sel?;
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        if a == b || i < a.0 || i > b.0 {
            return None;
        }
        let rd = &s.layouts.get(&i)?.3;
        Some((if i == a.0 { a.1 } else { (0, 0) }, if i == b.0 { b.1 } else { md::end(rd) }))
    }

    /// The selected text of a conversation.
    fn selected_text(&self, id: &str) -> Option<String> {
        let s = self.sessions.get(id)?;
        let (a, b) = s.sel?;
        let parts: Vec<String> = (a.0.min(b.0)..=a.0.max(b.0))
            .filter_map(|i| self.selected_in(id, i).map(|(f, t)| md::text_between(&s.layouts[&i].3, f, t)))
            .filter(|t| !t.is_empty())
            .collect();
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }

    /// The text position nearest to the mouse among what is painted.
    fn stream_pos(&self, id: &str, x: f32, y: f32) -> Option<StreamPos> {
        let s = self.sessions.get(id)?;
        let at = |&(i, ox, oy): &(usize, f32, f32)| s.layouts.get(&i).map(|l| (i, md::position_at(&l.3, ox, oy, x, y)));
        // The last text that starts above the mouse, else the first one.
        s.origins.iter().rev().find(|o| o.2 <= y).or(s.origins.first()).and_then(at)
    }

    /// Messages sent while the agent works wait above the composer. Returns their height.
    fn paint_queue(&mut self, app: &mut App, tv: &TaskView, bottom: f32, x: f32, w: f32) -> f32 {
        const ROW: f32 = 28.0;
        let t = app.theme;
        let n = tv.task.queue.len().min(4);
        let top = bottom - n as f32 * ROW;
        for (k, q) in tv.task.queue.iter().take(n).enumerate() {
            let r = R::new(x, top + k as f32 * ROW, w, ROW - 4.0);
            app.gfx.fill_round(r, 6.0, t.elev);
            let label = if k == 0 && tv.task.queue.len() > n { format!("Queued ({})", tv.task.queue.len()) } else { "Queued".into() };
            let lw = app.gfx.measure(&label, Font::Ui12);
            app.gfx.text(&label, R::new(r.x + 10.0, r.y, lw + 6.0, r.h), Font::Ui12, t.fg_muted, Align::Left);
            let mut rx = r.r() - 26.0;
            for (ic, tg) in [
                (icons::CLOSE, Target::QueueDrop(q.id.clone())),
                (icons::EDIT, Target::QueueEdit(q.id.clone())),
            ] {
                let h = self.target(tg);
                app.ui_icon_button(rx, r.y, ic, h, true);
                rx -= 26.0;
            }
            let nw = app.gfx.measure("Send Now", Font::Ui12);
            let h = self.target(Target::QueueNow(q.id.clone()));
            self.link(app, rx + 18.0 - nw, r.y + 2.0, "Send Now", h);
            let tx = r.x + 20.0 + lw;
            let text = if q.prompt.text.trim().is_empty() { "Images" } else { first_line(&q.prompt.text) };
            app.gfx.text(text, R::new(tx, r.y, (rx + 8.0 - nw - tx).max(0.0), r.h), Font::Ui12, t.fg, Align::Left);
        }
        if n > 0 { n as f32 * ROW + 4.0 } else { 0.0 }
    }

    fn paint_list(&mut self, app: &mut App, body: R) {
        let Some(hub) = self.hub(app) else {
            app.ui_empty(body, "Open a project to use agents", &[]);
            return;
        };
        let all: Vec<TaskView> = hub.store.lock().tasks.iter().map(TaskView::summary).collect();
        let archived = all.iter().filter(|v| v.task.status == AgentStatus::Archived).count();
        let tasks: Vec<TaskView> =
            all.into_iter().filter(|v| self.show_archived || v.task.status != AgentStatus::Archived).collect();
        if tasks.is_empty() && archived == 0 {
            let h = self.target(Target::ListNew);
            app.ui_empty(body, "No agent tasks yet", &[("New Agent Task", h)]);
            return;
        }
        let active = app.agent_page();
        app.gfx.clip(body);
        let content = tasks.len() as f32 * 28.0 + 8.0 + if archived > 0 { 28.0 } else { 0.0 };
        self.list_scroll = self.list_scroll.clamp(0.0, (content - body.h).max(0.0));
        let mut y = body.y + 4.0 - self.list_scroll;
        for tv in &tasks {
            if y + 28.0 >= body.y && y <= body.b() {
                let h = self.target(Target::Row(tv.task.id.clone()));
                let sel = active.as_deref() == Some(&format!("agent:{}", tv.task.id));
                self.task_row(app, R::new(body.x + 6.0, y, body.w - 12.0, 28.0), tv, h, sel);
            }
            y += 28.0;
        }
        if archived > 0 {
            let label = if self.show_archived { "Hide archived".to_string() } else { format!("Show archived ({archived})") };
            let h = self.target(Target::ShowArchived);
            self.link(app, body.x + 14.0, y + 4.0, &label, h);
        }
        app.gfx.unclip();
        app.ui_vscroll(body, content, self.list_scroll, None);
    }

    // ------------------------------------------------------------ actions

    fn start(&mut self, app: &mut App) {self.launch(app,false,None)}
    fn launch(&mut self,app:&mut App,swarm:bool,compare:Option<(String,Vec<AgentConfigChoice>)>){
        let text = self.home.text.trim().to_string();
        if (text.is_empty() && self.pictures.get(HOME).is_none_or(Vec::is_empty)) || self.starting.is_some() {
            return;
        }
        let Some(hub) = self.hub(app) else { return };
        let key = self.next_key;
        self.next_key += 1;
        self.starting = Some(key);
        self.error = None;
        crate::state::set("agents.provider", &self.provider);
        let req = NewAgentTask {
            prompt: ide_agent::AgentPrompt {
                images:self.pictures.remove(HOME).unwrap_or_default(),files: self.take_files(&text).into_iter().map(ide_core::IpcPath).collect(),
                text,
                ..Default::default()
            },
            provider: self.provider.clone(),
            config: self.config.clone(),
            isolation: self.isolation,swarm,
            memory_overrides:Some(self.memory.clone()),skill_overrides:self.skills.clone(),
            ..Default::default()
        };
        if let Some((other,config))=compare{hub.compare(key,req,other,config)}else{hub.start(key, req);}
    }

    /// `other`: the choice Settings › Agents › While the agent works doesn't make.
    fn send(&mut self, app: &mut App, id: &str, other: bool) {
        let Some(hub) = self.hub(app) else { return };
        let text = self.session(id).input.take();
        let text = text.trim().to_string();
        let images=self.pictures.remove(&format!("agent:{id}")).unwrap_or_default();if text.is_empty() && images.is_empty(){return;}
        let files = self.take_files(&text);
        self.comp = None;
        self.session(id).follow = true;
        let steer = crate::state::options().agents.while_running == ide_core::settings::WhileRunning::Steer;
        hub.prompt_media(id, text, files, images, steer != other);
    }

    fn open_picker(&mut self, app: &mut App, x: f32, y: f32) {
        let Some(hub) = self.hub(app) else { return };
        let providers = hub.store.lock().providers.clone();
        let mut items = Vec::new();
        let (installed, missing): (Vec<_>, Vec<_>) = providers.iter().partition(|p| p.installed);
        for p in installed {
            items.push(
                self.pick(p.name.clone(), Pick::Provider(p.id.clone()))
                    .icon(provider_icon(&p.id))
                    .checked(p.id == self.provider),
            );
        }
        if !missing.is_empty() {
            items.push(MenuItem::sep());
            let mut more = Vec::new();
            for p in missing {
                more.push(
                    self.pick(format!("{} (not installed)", p.name), Pick::Provider(p.id.clone()))
                        .icon(provider_icon(&p.id)),
                );
            }
            items.push(MenuItem::sub("More Agents", more));
        }
        items.push(MenuItem::sep());
        items.push(self.pick("Add Agent…", Pick::AddAgent).icon(icons::ADD));
        app.open_menu(items, x, y);
    }

    fn open_config(&mut self, app: &mut App, opt_id: &str, task: Option<String>, x: f32, y: f32) {
        let Some(hub) = self.hub(app) else { return };
        let opt = {
            let s = hub.store.lock();
            match &task {
                Some(id) => s.task(id).and_then(|t| t.task.config.iter().find(|o| o.id == opt_id).cloned()),
                None => s.provider(&self.provider).and_then(|p| p.config.iter().find(|o| o.id == opt_id).cloned()),
            }
        };
        let Some(opt) = opt else { return };
        let cur = match &task {
            Some(_) => opt.current.clone(),
            None => self.config.iter().find(|c| c.id == opt.id).map(|c| c.value.clone()).or(opt.current.clone()),
        };
        let mut items = Vec::new();
        for v in &opt.values {
            let label = match &v.description {
                Some(d) if !d.is_empty() && d.len() < 60 => format!("{}   {d}", v.name),
                _ => v.name.clone(),
            };
            items.push(
                self.pick(label, Pick::Config(task.clone().unwrap_or_default() + "\u{1}" + &opt.id, v.value.clone()))
                    .checked(cur.as_deref() == Some(v.value.as_str())),
            );
        }
        if task.is_none() && opt.category.as_deref() == Some("model") {
            let state = hub.store.lock().models.get(&self.provider).cloned();
            let label = match state {
                Some(m) if m.loading => "Refreshing models…",
                Some(m) if m.error.is_some() => "Refresh failed · Retry",
                _ => "Refresh models",
            };
            if !items.is_empty() {
                items.push(MenuItem::sep());
            }
            items.push(self.pick(label, Pick::RefreshModels(self.provider.clone())).icon(icons::REFRESH));
        }
        app.open_menu(items, x, y);
    }

    fn open_plus(&mut self, app: &mut App, x: f32, y: f32) {
        let mut items = vec![
            self.pick("Attach File…", Pick::Attach).icon(PAPERCLIP),
            MenuItem::sep(),
            self.pick("Skills…",Pick::Catalog(true)),
            self.pick("Memory…",Pick::Catalog(false)),
            self.pick("MCP Servers…", Pick::McpServers),
            self.pick("Coding Agents…", Pick::CodingAgents),
        ];
        if app.agent_page().as_deref()==Some(HOME){
            use ide_core::settings::AutoMemoryMode::*;
            let memory=[("Default",Inherit),("Read only",ReadOnly),("Read and write",ReadWrite),("Off",Off)].into_iter()
                .map(|(name,m)|self.pick(name,Pick::MemoryMode(m)).checked(self.memory.auto_memory.unwrap_or_default()==m)).collect();
            items.push(MenuItem::sub("Auto Memory",memory));
            if let Some(root)=app.project.as_ref(){
                let mut skills=vec![];
                for name in skill_names(root){
                    use ide_core::settings::AgentSkillMode::*;
                    let options=[("Automatic",Auto),("Slash only",SlashOnly),("Off",Off)].into_iter()
                        .map(|(label,m)|self.pick(label,Pick::SkillMode(name.clone(),m)).checked(self.skills.get(&name).copied().unwrap_or_default()==m)).collect();
                    skills.push(MenuItem::sub(name,options));
                }
                if !skills.is_empty(){items.push(MenuItem::sub("Skill policies",skills));}
            }
            if let Some(hub)=self.hub(app){
                let providers=hub.store.lock().providers.clone();
                let mut targets=vec![];
                for p in providers.into_iter().filter(|p|p.installed){
                    if p.id!=self.provider{targets.push(self.pick(p.name,Pick::Compare(p.id,vec![])));continue}
                    for opt in p.config.iter().filter(|o|o.id.contains("model")){
                        for v in &opt.values{
                            let mut cfg=self.config.clone();cfg.retain(|c|c.id!=opt.id);
                            cfg.push(AgentConfigChoice{id:opt.id.clone(),value:v.value.clone()});
                            targets.push(self.pick(v.name.clone(),Pick::Compare(p.id.clone(),cfg)));
                        }
                    }
                }
                if !targets.is_empty(){items.push(MenuItem::sub("Compare Models · send to two worktrees",targets));}
                items.push(self.pick("Send as Swarm…",Pick::Swarm));
                items.push(self.pick("Swarm Board",Pick::Board));
                let mut menu=vec![self.pick("New Automation from This Task…",Pick::Page("new-automation")),MenuItem::sep()];
                for minutes in [5,15,30,60,120]{
                    menu.push(self.pick(format!("Run once in {minutes} min"),Pick::Schedule(minutes,false)));
                }
                menu.push(MenuItem::sep());
                for minutes in [15,30,60,120]{
                    menu.push(self.pick(format!("Repeat every {minutes} min"),Pick::Schedule(minutes,true)));
                }
                menu.push(MenuItem::sep());
                menu.push(self.pick("Manage Automations…",Pick::Page(board::AUTOS)));
                items.push(MenuItem::sub("Automations",menu));
                items.push(self.pick("Agent Tasks Overview",Pick::Page(board::MANAGER)));
            }
        }
        app.open_menu(items, x, y);
    }

    fn poll_hub(&mut self, app: &mut App) {
        let Some(hub) = self.hub.clone() else { return };
        for m in hub.take_messages() {
            app.notice("Agents", m, 1, vec![]);
        }
        if let Some((id, prompt)) = { hub.store.lock().restored.take() } {
            let s = self.session(&id);
            s.input.set(prompt.text);
            s.answers.clear();
            s.expanded.clear();
            s.runs.clear();
            s.follow = true;
            if !prompt.images.is_empty() {
                self.pictures.insert(format!("agent:{id}"), prompt.images);
            }
            self.field = Some(id);
        }
        if std::mem::take(&mut hub.store.lock().integrated) {
            app.reload_all();
        }
        if let Some(key) = self.forking
            && let Some(r) = { hub.store.lock().started.remove(&key) }
        {
            self.forking = None;
            match r {
                Ok(id) => open_page(app, format!("agent:{id}")),
                Err(e) => app.notice("Fork", e, 2, vec![]),
            }
        }
        self.notify_changes(app, &hub);
        if let Some(key) = self.starting
            && let Some(r) = { hub.store.lock().started.remove(&key) }
        {
            self.starting = None;
            match r {
                Ok(id) => {
                    self.home.take();
                    self.config.clear();
                    // The New Agent Task tab becomes the task's conversation.
                    let page = format!("agent:{id}");
                    if let Some(i) = app.docs.iter().position(|d| d.page.as_deref() == Some(HOME)) {
                        app.docs[i].page = Some(page);
                        app.active = i;
                    } else {
                        open_page(app, page);
                    }
                    self.field = Some(id);
                }
                Err(e) => self.error = Some(e),
            }
        }
    }
}

// ------------------------------------------------- @ mentions, / commands, agent changes

impl Agents {
    fn task_of(app: &App) -> Option<String> {
        app.agent_page().filter(|p| p != HOME && p.starts_with("agent:")).map(|p| p.trim_start_matches("agent:").to_string())
    }

    fn field_mut(&mut self, task: &Option<String>) -> &mut TextField {
        match task {
            Some(t) => &mut self.session(t).input,
            None => &mut self.home,
        }
    }

    /// Opens, filters or closes the completion list for the caret's token.
    fn update_comp(&mut self, app: &mut App) {
        let Some(page) = app.agent_page() else {
            self.comp = None;
            return;
        };
        let task = Self::task_of(app);
        let (text, caret) = {
            let f = self.field_mut(&task);
            (f.text.clone(), f.caret)
        };
        let Some((trig, start)) = complete::token_at(&text, caret) else {
            self.comp = None;
            return;
        };
        let query = &text[start + trig.len_utf8()..caret];
        let mut loading = false;
        let items: Vec<CompItem> = if trig == '@' {
            let Some(root) = app.project.clone() else {
                self.comp = None;
                return;
            };
            loading = !app.files_ready;
            let files = app.files.lock();
            complete::match_files(&files, &root, query, 60)
                .into_iter()
                .map(|(rel, path)| {
                    let (dir, name) = rel.rsplit_once('/').map(|(d, n)| (d.to_string(), n.to_string())).unwrap_or((String::new(), rel.clone()));
                    CompItem { label: name, detail: dir, insert: format!("@{rel} "), path: Some(path) }
                })
                .collect()
        } else {
            let provider = match &task {
                Some(t) => self.hub.as_ref().and_then(|h| h.store.lock().task(t).map(|v| v.task.provider.clone())),
                None => Some(self.provider.clone()),
            }
            .unwrap_or_default();
            let key = format!("{provider}\u{1}{}", task.clone().unwrap_or_default());
            match self.commands.get(&key) {
                Some(cmds) => complete::match_commands(cmds, query)
                    .into_iter()
                    .take(60)
                    .map(|c| CompItem {
                        label: format!("/{}", c.name),
                        detail: c.hint.clone().filter(|h| !h.is_empty()).map(|h| format!("{h}   {}", c.description)).unwrap_or(c.description.clone()),
                        insert: format!("/{} ", c.name),
                        path: None,
                    })
                    .collect(),
                None => {
                    loading = true;
                    self.fetch_commands(app, provider, task.clone(), key);
                    Vec::new()
                }
            }
        };
        let (sel, top) = match &self.comp {
            Some(c) if c.page == page && c.trig == trig && c.start == start => (c.sel, c.top),
            _ => (0, 0),
        };
        let sel = sel.min(items.len().saturating_sub(1));
        self.comp = Some(Comp { page, trig, start, items, sel, top, loading });
    }

    fn fetch_commands(&mut self, app: &mut App, provider: String, task: Option<String>, key: String) {
        if !self.cmd_loading.insert(key.clone()) {
            return;
        }
        let Some(hub) = self.hub(app) else { return };
        let tx = self.cmd_chan.0.clone();
        let notify = app.notify();
        let mgr = hub.mgr.clone();
        hub.rt.spawn(async move {
            let r = mgr.commands(&provider, task.as_deref()).await.map_err(|e| e.to_string());
            let _ = tx.send((key, r));
            notify();
        });
    }

    fn accept_comp(&mut self, app: &mut App, i: usize) {
        let Some(c) = self.comp.take() else { return };
        let Some(it) = c.items.into_iter().nth(i) else { return };
        let task = Self::task_of(app);
        let f = self.field_mut(&task);
        f.caret = complete::apply(&mut f.text, f.caret, c.start, it.insert.trim_end());
        f.anchor = f.caret;
        if let Some(path) = it.path {
            let rel = it.insert.trim_start_matches('@').trim_end().to_string();
            if !self.mentions.iter().any(|(r, _)| *r == rel) {
                self.mentions.push((rel, path));
            }
        }
    }

    /// Attachments plus the `@` files still mentioned in `text`, without duplicates.
    fn files_for(&self, text: &str) -> Vec<std::path::PathBuf> {
        let mut v: Vec<std::path::PathBuf> = self.attachments.clone();
        for (rel, p) in &self.mentions {
            if complete::mentioned(text, rel) && !v.contains(p) {
                v.push(p.clone());
            }
        }
        v
    }

    fn take_files(&mut self, text: &str) -> Vec<std::path::PathBuf> {
        let v = self.files_for(text);
        self.attachments.clear();
        self.mentions.clear();
        v
    }

    fn paint_comp(&mut self, app: &mut App) {
        let page = app.agent_page();
        let Some(c) = self.comp.as_mut() else { return };
        if page.as_deref() != Some(c.page.as_str()) || app.focus != Focus::Panel(Tool::Agents) {
            return;
        }
        let t = app.theme;
        let anchor = self.comp_anchor;
        let row_h = 26.0;
        let visible = c.items.len().clamp(1, 8);
        let h = visible as f32 * row_h + 8.0;
        let above = anchor.y - h - 4.0 >= self.page_r.y;
        let r = R::new(anchor.x, if above { anchor.y - h - 4.0 } else { anchor.b() + 4.0 }, anchor.w, h);
        if c.sel < c.top {
            c.top = c.sel;
        } else if c.sel >= c.top + visible {
            c.top = c.sel + 1 - visible;
        }
        c.top = c.top.min(c.items.len().saturating_sub(visible));
        let (top, sel, trig, loading) = (c.top, c.sel, c.trig, c.loading);
        let rows: Vec<(String, String, bool)> =
            c.items.iter().skip(top).take(visible).map(|i| (i.label.clone(), i.detail.clone(), i.path.is_some())).collect();
        app.gfx.fill_round(r, 8.0, t.elev);
        app.gfx.stroke_round(r, 8.0, t.border_popup, 1.0);
        let area = self.target(Target::CompleteArea);
        app.push_hit(r, area);
        if rows.is_empty() {
            let msg = match (trig, loading) {
                ('@', true) => "Indexing project files…",
                ('@', false) => "No matching files",
                (_, true) => "Loading commands…",
                _ => "No matching commands",
            };
            app.gfx.text(msg, R::new(r.x + 12.0, r.y + 4.0, r.w - 24.0, row_h), Font::Ui13, t.fg_muted, Align::Left);
            return;
        }
        for (k, (label, detail, file)) in rows.into_iter().enumerate() {
            let i = top + k;
            let row = R::new(r.x + 4.0, r.y + 4.0 + k as f32 * row_h, r.w - 8.0, row_h);
            let h = self.target(Target::Complete(i));
            if i == sel {
                app.gfx.fill_round(row, 4.0, t.tree_selected);
            } else if app.hover_is(h) {
                app.gfx.fill_round(row, 4.0, t.tree_hover);
            }
            let mut x = row.x + 8.0;
            if file {
                app.gfx.icon(icons::for_file(&label), t.dark, x, row.y + 5.0, 16.0);
                x += 22.0;
            }
            let font = if file { Font::Ui13 } else { Font::Code12 };
            let lw = app.gfx.measure(&label, font).min(row.w * 0.5);
            app.gfx.text(&label, R::new(x, row.y, lw + 2.0, row_h), font, t.fg_strong, Align::Left);
            app.gfx.text(&detail, R::new(x + lw + 12.0, row.y, row.r() - x - lw - 20.0, row_h), Font::Ui12, t.fg_muted, Align::Left);
            app.push_hit(row, h);
        }
    }

    /// Lists the files the task changed (the Changes view).
    /// Results of background work that needs the app: commands, diffs, rollbacks.
    fn drain(&mut self, app: &mut App) {
        let mut refresh = false;
        while let Ok((key, r)) = self.cmd_chan.1.try_recv() {
            self.cmd_loading.remove(&key);
            match r {
                Ok(c) => {
                    self.commands.insert(key, c);
                }
                Err(e) => {
                    self.commands.insert(key, Vec::new());
                    app.flash(format!("Commands unavailable: {}", first_line(&e)));
                }
            }
            refresh = true;
        }
        if refresh && self.comp.as_ref().is_some_and(|c| c.trig == '/') {
            self.update_comp(app);
        }
        while let Ok(r) = self.diff_chan.1.try_recv() {
            self.diff_ready(app, r);
        }
        let done: Vec<(String, Result<(), String>)> = self
            .sessions
            .iter_mut()
            .filter_map(|(id, s)| match s.rollback.as_ref().map(|rx| rx.try_recv()) {
                Some(Ok(r)) => {
                    s.rollback = None;
                    Some((id.clone(), r))
                }
                Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                    s.rollback = None;
                    None
                }
                _ => None,
            })
            .collect();
        while let Ok(r) = self.all_chan.1.try_recv() {
            match r {
                Ok((_, files)) if files.is_empty() => app.flash("This task changed no files"),
                Ok((title, files)) => super::diff::open_diff(
                    app,
                    super::diff::DiffSet { title: format!("Agent changes · {title}"), files, selected: 0 },
                ),
                Err(e) => app.notice("Changes", e, 2, vec![]),
            }
        }
        for (id, r) in done {
            match r {
                Ok(()) => {
                    app.reload_all();
                    app.flash("Agent changes rolled back");
                    if self.sessions.get(&id).is_some_and(|s| s.files.is_some()) {
                        self.load_changes(app, &id);
                    }
                }
                Err(e) => app.notice("Rollback", e, 2, vec![]),
            }
        }
    }
}

impl Agents {
    /// A Windows notification when a task needs the user, finished or stopped, while Osiris
    /// is in the background (the Agents list shows it otherwise).
    fn notify_changes(&mut self, app: &mut App, hub: &Arc<Hub>) {
        let now: Vec<(String, String, AgentStatus)> =
            hub.store.lock().tasks.iter().map(|v| (v.task.id.clone(), v.task.title.clone(), v.task.status)).collect();
        let first = self.statuses.is_empty();
        for (id, title, status) in now {
            let task = id.clone();
            let before = self.statuses.insert(id, status);
            if first || before.is_none() || before == Some(status) {
                continue;
            }
            let was_busy = before.is_some_and(busy);
            let msg = match status {
                AgentStatus::NeedsInput => Some("needs your answer"),
                AgentStatus::Ready if was_busy => Some("is done"),
                AgentStatus::Failed if was_busy => Some("failed"),
                AgentStatus::Limited => Some("reached its usage limit"),
                _ => None,
            };
            // Not for the conversation the user is looking at.
            let seen = app.active_window && Self::task_of(app).as_deref() == Some(task.as_str());
            if let Some(m) = msg.filter(|_| !seen) {
                self.noticed.push(task);
                let open = Action::Panel(Tool::Agents, NOTICED + self.noticed.len() as u32 - 1);
                app.notice(title, format!("The agent {m}."), u8::from(status != AgentStatus::Ready), vec![("Open".into(), open)]);
            }
        }
    }
}

fn first_line(s: &str) -> &str {
    s.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim()
}

/// Program output without its terminal colours and cursor codes.
fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                Some('[') => drop(chars.find(|c| ('@'..='~').contains(c))),
                Some(']') => drop(chars.find(|c| *c == '\x07')),
                _ => {}
            },
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

fn interruption(i: &ide_agent::AgentInterrupted) -> &'static str {
    use ide_agent::InterruptionReason::*;
    if i.was_waiting_for_input {
        return "Interrupted while waiting for your approval.";
    }
    match i.reason {
        WindowClose => "Interrupted when the project window closed.",
        Quit => "Interrupted when Osiris quit.",
        Restart | BackendUpgrade | BackendStop => "Interrupted when Osiris restarted.",
        UnexpectedExit => "Interrupted when Osiris exited unexpectedly.",
        CursorCapacity => "Cursor requests kept failing. Automatic retries have stopped.",
        NetworkTimeout => "Paused after the network retry window expired.",
    }
}

/// Tasks still at work, for the question asked before the window closes (Settings › Agents ›
/// General › Confirm before closing window with running agent tasks).
pub fn running_question() -> Option<String> {
    if !crate::state::options().agents.confirm_terminate_on_close {
        return None;
    }
    let hub = hub::existing()?;
    let titles: Vec<String> = hub.store.lock().tasks.iter().filter(|t| busy(t.task.status)).map(|t| format!("• {}", t.task.title)).collect();
    let more = titles.len().saturating_sub(5);
    let list = titles.iter().take(5).cloned().chain((more > 0).then(|| format!("…and {more} more"))).collect::<Vec<_>>().join("\n");
    (!titles.is_empty()).then(|| format!("Agent tasks are still running and will be interrupted:\n\n{list}\n\nClose anyway?"))
}

/// Height of a composer's text field: its wrapped rows, between `min` and `max`.
fn composer_h(app: &App, f: &mut TextField, box_w: f32, min: f32, max: f32) -> f32 {
    // The width `paint_field` wraps at: box insets, field padding and the scroll bar.
    let rows = f.layout(app, box_w - 26.0) as f32;
    (rows * 20.0 + 8.0).min(max).max(min)
}

/// A multi-line text field without its own border (the composer draws the box).
fn paint_field(app: &mut App, f: &mut TextField, r: R, focused: bool) {
    let saved = app.theme;
    // ui_field draws a border; paint it in the box colour so only the text shows.
    let mut t = saved;
    t.border_popup = saved.island;
    t.accent = saved.island;
    t.tab_border_inactive = saved.island;
    t.input_bg = saved.island;
    app.theme = t;
    app.ui_field(f, r, focused, Hit::Panel(Tool::Agents, 0));
    app.theme = saved;
    app.hits.pop();
}

/// Opens (or shows) an agent page tab.
pub fn open_page(app: &mut App, page: String) {
    if let Some(i) = app.docs.iter().position(|d| d.page.as_deref() == Some(page.as_str())) {
        app.active = i;
    } else {
        let doc = crate::model::editor::Document::from_text(None, "");
        let lang = crate::model::highlight::languages().detect(std::path::Path::new("agent.txt"), None);
        let hl = crate::model::highlight::Highlights::compute(&lang, &doc.rope, doc.version);
        let od = OpenDoc { tab: Default::default(), pinned: false,secondary:app.tab_group(),blame:None,lang_name: String::new(), comment: String::new(), lang, doc, hl, page: Some(page), view: None };
        let at = if app.docs.is_empty() { 0 } else { app.active + 1 };
        app.docs.insert(at, od);
        app.active = at;
    }
    app.focus = Focus::Panel(Tool::Agents);
    app.caret_on = true;
    app.refresh_title();
}

/// New Agent Task (toolbar, Ctrl+Shift+A… and the Agents window's +).
/// Skill names for the "+" menu, from a cache refreshed on a worker thread: discovery walks
/// the workspace and home folders, too slow for the UI thread on large or network drives.
fn skill_names(root: &std::path::Path) -> Vec<String> {
    static CACHE: parking_lot::Mutex<Option<(std::path::PathBuf, Vec<String>, std::time::Instant)>> =
        parking_lot::Mutex::new(None);
    static BUSY: AtomicBool = AtomicBool::new(false);
    let cached = CACHE.lock().as_ref().filter(|(r, _, _)| r == root).map(|(_, v, t)| (v.clone(), t.elapsed().as_secs() > 30));
    if cached.as_ref().is_none_or(|(_, stale)| *stale) && !BUSY.swap(true, Ordering::AcqRel) {
        let root = root.to_path_buf();
        std::thread::spawn(move || {
            let home = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from);
            let names = ide_agent::skills::discover_skills(&root, home.as_deref()).into_iter().map(|s| s.name).collect();
            *CACHE.lock() = Some((root, names, std::time::Instant::now()));
            BUSY.store(false, Ordering::Release);
        });
    }
    cached.map(|(v, _)| v).unwrap_or_default()
}

pub fn attach_project(app:&mut App, paths:Vec<std::path::PathBuf>){
    new_task(app);
    app.panel::<Agents,_>(Tool::Agents,|p,_| {
        for path in paths {
            if path.is_dir() {
                p.home.text.push_str(&format!(" @{} ",path.display()));
            } else if !p.attachments.contains(&path) { p.attachments.push(path); }
        }
    });
}
pub fn new_task(app: &mut App) {
    if app.project.is_none() {
        app.flash("Open a project to start an agent task");
        return;
    }
    if let Some(root) = &app.project {
        let _ = skill_names(root); // warm the cache before the "+" menu opens
    }
    app.panel::<Agents, _>(Tool::Agents, |p, _| p.field = Some(HOME.into()));
    open_page(app, HOME.into());
}

/// Opens the New Automation dialog (tests and snapshots).
#[cfg(test)]
pub fn new_automation_dialog(app: &mut App) {
    app.panel::<Agents, _>(Tool::Agents, |p, app| p.edit_automation(app, None));
}

/// The ▾ next to New Task: choose the agent, then open the page.
pub fn choose_agent_menu(app: &mut App, x: f32, y: f32) {
    if app.project.is_none() {
        app.flash("Open a project to start an agent task");
        return;
    }
    app.panel::<Agents, _>(Tool::Agents, |p, app| p.open_picker(app, x, y));
}

/// The title of an agent page tab.
pub fn tab_title(app: &App, page: &str) -> String {
    match page {
        board::SWARM => return "Swarm Board".into(),
        board::MANAGER => return "Agent Tasks".into(),
        board::AUTOS => return "Automations".into(),
        _ => {}
    }
    if page == HOME {
        return "New Agent Task".into();
    }
    let id = page.trim_start_matches("agent:");
    hub::existing().and_then(|h| h.store.lock().task(id).map(|t| t.task.title.clone())).unwrap_or_else(|| {
        let _ = app;
        "Agent Task".into()
    })
}

pub fn tab_icon(page: &str) -> Icon {
    if page == board::AUTOS {
        return icons::HISTORY;
    }
    if page == board::MANAGER {
        return icons::LAYOUT;
    }
    if page == HOME || page == board::SWARM {
        return AGENTS_16;
    }
    let id = page.trim_start_matches("agent:");
    hub::existing().and_then(|h| h.store.lock().task(id).map(|t| provider_icon(&t.task.provider))).unwrap_or(AGENTS_16)
}

/// The agent shown on the New Task button.
pub fn selected_provider() -> String {
    crate::state::get("agents.provider").unwrap_or_else(|| "claude".into())
}

/// Paints an agent page in the editor area.
pub fn paint_page(app: &mut App, page: &str, body: R) {
    let page = page.to_string();
    app.panel::<Agents, _>(Tool::Agents, |p, app| {
        p.targets.clear();
        p.page_r = body;
        if page == board::SWARM {
            p.paint_swarm(app, body);
        } else if page == board::MANAGER {
            p.paint_manager(app, body);
        } else if page == board::AUTOS {
            p.paint_autos(app, body);
        } else if page == HOME {
            p.paint_home(app, body);
        } else {
            let id = page.trim_start_matches("agent:").to_string();
            if p.field.is_none() {
                p.field = Some(id.clone());
            }
            p.paint_session(app, &id, body);
        }
        if p.zoom.as_ref().is_some_and(|(owner,_)|owner!=&page){p.zoom=None;}
        if let Some((_,k))=&p.zoom{
            app.gfx.fill(body,0x111111ee);
            app.gfx.picture(*k,&||None,body,false);
            app.push_hit(body,p.target(Target::Zoom(0)));
        }
    });
}

impl App {
    /// The agent page of the active tab, if it is one.
    pub fn agent_page(&self) -> Option<String> {
        self.doc().and_then(|d| d.page.clone())
    }
    /// A frame counter for small animations (advances with the caret blink).
    pub fn caret_frame(&self) -> usize {
        (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) / 400)
            as usize
    }
}

impl Panel for Agents {
    fn actions(&self, _app: &App) -> Vec<(u32, Icon, &'static str)> {
        vec![(1, icons::ADD, "New Agent Task"), (2, icons::LAYOUT, "Agent Tasks Overview"), (3, icons::HISTORY, "Automations")]
    }

    fn paint(&mut self, app: &mut App, _tool: Tool, body: R) {
        // The Agents tool window: the task list.
        self.list_targets.clear();
        self.in_list = true;
        self.paint_list(app, body);
        self.in_list = false;
    }

    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        let Some(tg) = self.target_of(id) else { return };
        app.focus = Focus::Panel(Tool::Agents);
        if let Some(s) = Self::task_of(app).and_then(|t| self.sessions.get_mut(&t)) {
            s.ask_field = None;
        }
        self.selecting_stream = false;
        self.selecting = clicks == 1 && matches!(tg, Target::HomeInput | Target::SessionInput);
        if !matches!(tg, Target::Complete(_) | Target::CompleteArea) {
            self.comp = None;
        }
        let page = app.agent_page();
        let task = page.as_deref().filter(|p| *p != HOME).map(|p| p.trim_start_matches("agent:").to_string());
        match tg {
            Target::Changes => {
                if let Some(id) = task {
                    let s = self.session(&id);
                    if s.files.take().is_some() | s.changes.take().is_some() {
                        return;
                    }
                    self.show_changes(app, &id, None);
                }
            }
            Target::ChangesOf(turn) => {
                if let Some(id) = task {
                    self.show_changes(app, &id, turn);
                }
            }
            Target::TurnChanges(turn) => {
                if let Some(id) = task {
                    self.show_changes(app, &id, Some(turn));
                }
            }
            Target::RollBackTo(turn) => {
                if let Some(id) = task {
                    self.roll_back_to(app, &id, turn);
                }
            }
            Target::OpenFile(path) => {
                if path.is_file() {
                    app.open_file(&path);
                } else {
                    app.flash(format!("{} doesn't exist any more", path.display()));
                }
            }
            Target::Ask(i, q, k) => {
                if let Some(t) = task {
                    self.ask_pick(&t, i, q, k);
                }
            }
            Target::AskField(i, q) => {
                if let Some(s) = task.and_then(|t| self.sessions.get_mut(&t)) {
                    s.ask_field = Some((i, q));
                    if let (Some(r), Some(f)) = (s.ask_rects.get(&(i, q)).copied(), s.answers.get_mut(&i).and_then(|a| a.field(q))) {
                        f.click(app, r, x, y, super::input::mods().shift, clicks);
                    }
                }
            }
            Target::AskSubmit(i) | Target::AskSkip(i) => {
                if let Some(t) = task {
                    self.ask_send(&t, i, matches!(tg, Target::AskSkip(_)));
                }
            }
            Target::ToAsk => {
                if let Some(t) = task {
                    self.show_ask(&t);
                }
            }
            Target::Run(a) => {
                if let Some(t) = task {
                    let s = self.session(&t);
                    if !s.runs.remove(&a) {
                        s.runs.insert(a);
                    }
                    s.follow = false;
                }
            }
            Target::Resume | Target::DismissInterrupted => {
                if let (Some(t), Some(h)) = (task, self.hub.clone()) {
                    h.resume(&t, tg == Target::Resume);
                }
            }
            Target::ChangeFile(path) => {
                if let Some(id) = task {
                    if clicks >= 2 && path.is_file() {
                        app.open_file(&path);
                    } else {
                        self.open_change_diff(app, &id, path);
                    }
                }
            }
            Target::Rollback(rel)=>if let Some(id)=task{self.rollback(app,&id,rel)},
            Target::Complete(i)=>{self.accept_comp(app,i);return}
            Target::CompleteArea=>return,
            Target::HomeInput => {
                self.field = Some(HOME.into());
                let r = self.field_r;
                self.home.click(app, r, x, y, super::input::mods().shift, clicks);
                self.update_comp(app);
            }
            Target::RemoveImage(p,i)=>{if let Some(v)=self.pictures.get_mut(&p) && i<v.len(){v.remove(i);} self.zoom=None;}
            Target::Zoom(k)=>self.zoom=if self.zoom.is_some(){None}else{page.map(|owner|(owner,k))},
            Target::SessionInput => {
                if let Some(t) = task {
                    self.field = Some(t.clone());
                    let r = self.field_r;
                    let mut f = std::mem::take(&mut self.session(&t).input);
                    f.click(app, r, x, y, super::input::mods().shift, clicks);
                    self.session(&t).input = f;
                    self.update_comp(app);
                }
            }
            Target::Send => match task {
                Some(t) => self.send(app, &t, false),
                None => self.start(app),
            },
            Target::Stop => {
                if let (Some(t), Some(h)) = (task, self.hub.clone()) {
                    h.cancel(&t);
                }
            }
            Target::Plus => self.open_plus(app, x, y + 12.0),
            Target::AgentPicker => self.open_picker(app, x, y + 12.0),
            Target::Config(opt) => self.open_config(app, &opt, task, x, y + 12.0),
            Target::Isolation => {
                let items = vec![
                    self.pick("Local checkout — edits your files directly", Pick::Isolation(Isolation::Local))
                        .icon(icons::FOLDER)
                        .checked(self.isolation == Isolation::Local),
                    self.pick("New worktree — away from your changes", Pick::Isolation(Isolation::Worktree))
                        .icon(icons::BRANCH)
                        .checked(self.isolation == Isolation::Worktree),
                ];
                app.open_menu(items, x, y + 12.0);
            }
            Target::BoardToggle(id,stop)=>if let Some(h)=self.hub.clone(){
                let result=if stop{h.mgr.swarm_stop(&id)}else{h.mgr.swarm_resume(&id)};
                if let Err(e)=result{app.flash(e.to_string());}
            },
            Target::OpenSettings => app.pending_action = Some(Action::Settings(Some("Coding Agents".into()))),
            Target::SignIn(p) => {
                if let Some(h) = self.hub.clone() {
                    match h.sign_in(&p) {
                        Ok(()) => app.flash("Starting sign-in..."),
                        Err(e) => app.notice("Sign In", e, 2, vec![]),
                    }
                }
            }
            Target::LoadModels => {
                if let Some(h) = self.hub.clone() {
                    let loading = h.store.lock().models.get(&self.provider).is_some_and(|m| m.loading);
                    if loading {
                        app.flash("Still loading the agent's models…");
                    } else {
                        h.load_models(&self.provider, true);
                    }
                }
            }
            Target::Retry => {
                if let Some(h) = self.hub.clone() {
                    h.refresh_providers();
                    h.probe(&self.provider, true);
                }
            }
            Target::Expand(i) => {
                if let Some(t) = task {
                    self.toggle(&t, i);
                }
            }
            Target::Permission(pid, opt) => {
                if let (Some(t), Some(h)) = (task, self.hub.clone()) {
                    h.respond(&t, pid, opt);
                }
            }
            Target::Stream => {
                // Links in replies.
                if let Some(t) = task
                    && let Some(s) = self.sessions.get(&t)
                {
                    for (i, ox, oy) in &s.origins {
                        if let Some((_, _, _, rd)) = s.layouts.get(i)
                            && let Some(url) = md::link_at(rd, *ox, *oy, x, y)
                        {
                            super::update::open_url(&url);
                            return;
                        }
                    }
                    // Text is selected as in an editor: drag, double click for a word, triple
                    // for a paragraph, Shift to extend.
                    let p = self.stream_pos(&t, x, y);
                    let extend = super::input::mods().shift;
                    let s = self.session(&t);
                    s.sel = match (p, s.sel) {
                        (Some(p), Some((from, _))) if extend => Some((from, p)),
                        (Some(p), _) if clicks >= 2 => s.layouts.get(&p.0).map(|l| md::expand(&l.3, p.1, clicks >= 3)).map(|(a, b)| ((p.0, a), (p.0, b))),
                        (p, _) => p.map(|p| (p, p)),
                    };
                    self.selecting_stream = clicks == 1;
                }
            }
            Target::CopyCode(text) => {
                super::sys::clipboard_set(app.hwnd, &text);
                app.flash("Copied");
            }
            Target::ToLatest => {
                if let Some(t) = task {
                    self.session(&t).follow = true;
                }
            }
            Target::QueueNow(q) => {
                if let (Some(t), Some(h)) = (task, self.hub(app)) {
                    h.send_now(&t, &q);
                }
            }
            Target::QueueDrop(q) => {
                if let (Some(t), Some(h)) = (task, self.hub(app)) {
                    h.unqueue(&t, &q);
                }
            }
            Target::QueueEdit(q) => {
                if let (Some(t), Some(h)) = (task, self.hub(app))
                    && let Some(p) = h.unqueue(&t, &q)
                {
                    // Back into the composer, before what is being written.
                    let images = self.pictures.entry(format!("agent:{t}")).or_default();
                    images.splice(0..0, p.images);
                    self.attachments.extend(p.files.into_iter().map(|f| f.0));
                    let f = &mut self.session(&t).input;
                    let draft = std::mem::take(&mut f.text);
                    f.set(if draft.trim().is_empty() { p.text } else { format!("{}\n{draft}", p.text) });
                    self.field = Some(t);
                }
            }
            Target::Row(t) => open_page(app, format!("agent:{t}")),
            Target::ListNew => new_task(app),
            Target::OpenPage(p) => open_page(app, p),
            Target::ShowArchived => self.show_archived = !self.show_archived,
            Target::Card(t) => open_page(app, format!("agent:{t}")),
            Target::CardMenu(t) => self.task_menu(app, &t, x, y + 12.0),
            Target::CardAct(t, act) => self.card_act(app, &t, act),
            Target::TaskMenu => {
                if let Some(t) = task {
                    self.task_menu(app, &t, x, y + 12.0);
                }
            }
            Target::Handoff(pid) => {
                if let (Some(t), Some(h)) = (task, self.hub.clone()) {
                    let text = self.session(&t).input.take();
                    self.session(&t).follow = true;
                    h.handoff(&t, &pid, text);
                }
            }
            Target::SwarmPick(id) => {
                self.swarm_sel = Some(id);
                self.swarm_follow = true;
            }
            Target::SwarmPosts => {}
            Target::SwarmInput => {
                self.field = Some(board::SWARM.into());
                let r = self.swarm_input_r;
                let mut f = std::mem::take(&mut self.swarm_input);
                f.click(app, r, x, y, super::input::mods().shift, clicks);
                self.swarm_input = f;
            }
            Target::SwarmSend => self.swarm_post(app),
            Target::Member(swarm, name) => self.member_menu(app, &swarm, &name, x, y + 12.0),
            Target::Machine(id, on) => self.machine_setting(app, &id, Some(on), 0),
            Target::MachineParallel(id, d) => self.machine_setting(app, &id, None, d),
            Target::OpenSsh => app.pending_action = Some(Action::Settings(Some("SSH Configurations".into()))),
            Target::AutoNew => self.edit_automation(app, None),
            Target::AutoEdit(id) => self.edit_automation(app, Some(id)),
            Target::AutoImport => self.import_automation(app),
            Target::AutoExport(id) => self.export_automation(app, &id),
            Target::AutoToggle(id, on) => {
                if let Some(h) = self.hub.clone() {
                    h.autos.set_enabled(&id, on);
                    h.automations_changed();
                }
            }
            Target::AutoRun(id) => {
                if let Some(h) = self.hub.clone() {
                    h.run_automation(&id);
                }
            }
            Target::AutoLast(id) => {
                if let Some(t) = self.hub.as_ref().and_then(|h| h.autos.get(&id)).and_then(|a| a.last_task_id) {
                    open_page(app, format!("agent:{t}"));
                }
            }
            Target::AutoDelete(id) => {
                let Some(h) = self.hub.clone() else { return };
                let name = h.autos.get(&id).map(|a| a.name).unwrap_or_default();
                app.open_dialog(Box::new(super::dialogs::ConfirmDialog::new(
                    "Delete Automation",
                    &format!("Delete the automation \"{name}\"?\n\nTasks it already started stay."),
                    "Delete",
                    move |_app| {
                        h.autos.remove(&id);
                        h.automations_changed();
                    },
                )));
            }
        }
    }

    fn context(&mut self, app: &mut App, id: u32, x: f32, y: f32) {
        let Some(tg) = self.target_of(id) else { return };
        match tg {
            Target::Row(t) | Target::Card(t) | Target::CardMenu(t) => self.task_menu(app, &t, x, y),
            Target::Member(swarm, name) => self.member_menu(app, &swarm, &name, x, y),
            Target::Stream => {
                let Some(t) = app.agent_page().map(|p| p.trim_start_matches("agent:").to_string()) else { return };
                let hit_entry = self
                    .sessions
                    .get(&t)
                    .and_then(|s| s.rects.iter().find(|(_, r, _)| r.contains(x, y)).map(|(i, ..)| *i));
                let text = hit_entry.and_then(|i| {
                    self.hub.as_ref().and_then(|h| {
                        h.store.lock().task(&t).and_then(|v| match v.entries.get(i).map(|e| e.as_ref()) {
                            Some(
                                AgentEntry::Agent { text }
                                | AgentEntry::User { text, .. }
                                | AgentEntry::Thought { text, .. }
                                | AgentEntry::Message { text, .. },
                            ) => Some(text.clone()),
                            Some(AgentEntry::Tool { output, command, title, .. }) => Some(format!(
                                "{}\n{}",
                                command.clone().unwrap_or(title.clone()),
                                output.clone().unwrap_or_default()
                            )),
                            Some(AgentEntry::Error { message }) => Some(message.clone()),
                            Some(AgentEntry::Notice { title, description, .. }) => Some(format!("{title}\n{description}")),
                            Some(AgentEntry::Plan { items }) => Some(items.iter().map(|i| format!("- {}", i.content)).collect::<Vec<_>>().join("\n")),
                            _ => None,
                        })
                    })
                });
                let selected = self.selected_text(&t);
                if let Some(text) = text {
                    let mut items = Vec::new();
                    if let Some(s) = selected {
                        items.push(self.pick("Copy", Pick::CopyMessage(s)).icon(icons::COPY).key("Ctrl+C"));
                    }
                    items.push(self.pick("Copy Message", Pick::CopyMessage(text)));
                    app.open_menu(items, x, y);
                }
            }
            _ => {}
        }
    }

    fn action(&mut self, app: &mut App, id: u32) {
        match id {
            1 => return new_task(app),
            2 => return open_page(app, board::MANAGER.into()),
            3 => return open_page(app, board::AUTOS.into()),
            _ => {}
        }
        if let Some(t) = id.checked_sub(NOTICED) {
            if let Some(t) = self.noticed.get(t as usize) {
                open_page(app, format!("agent:{t}"));
            }
            return;
        }
        let Some(p) = id.checked_sub(MENU).and_then(|i| self.picks.get(i as usize)).cloned() else { return };
        self.picks.clear();
        match p {
            Pick::MemoryMode(m)=>self.memory.auto_memory=Some(m),
            Pick::SkillMode(name,m)=>{self.skills.insert(name,m);}
            Pick::Board=>open_page(app,board::SWARM.into()),
            Pick::Page("new-automation")=>self.edit_automation(app,None),
            Pick::Page(p)=>open_page(app,p.into()),
            Pick::Schedule(minutes,repeat)=>{
                if self.home.text.trim().is_empty(){app.flash("Enter a task first");return}
                let (Some(h),Some(root))=(self.hub(app),app.project.clone()) else{return};
                let text=self.home.text.trim().to_string();
                let mut a=automations::blank(&root,&self.provider);
                a.name=format!("{}{}",if repeat{"Every "}else{"Once: "},text.chars().take(40).collect::<String>());
                if repeat{a.name=format!("Every {minutes} min: {}",text.chars().take(40).collect::<String>());}
                a.prompt=ide_agent::AgentPrompt{text,files:self.files_for(&self.home.text).into_iter().map(ide_core::IpcPath).collect(),..Default::default()};
                a.config=self.config.clone();
                automations::set_isolation(&mut a,&root,self.isolation);
                a.skill_overrides=self.skills.clone();a.memory_overrides=Some(self.memory.clone());
                a.trigger=if repeat{automations::every_minutes(minutes)}else{ide_agent::AutomationTrigger::OneShot{run_at_ms:automations::now_ms()+minutes as f64*60_000.0}};
                match h.autos.upsert(a){
                    Ok(a)=>{
                        h.automations_changed();
                        self.home.take();
                        let when=a.next_run_ms.map(automations::format_local).unwrap_or_default();
                        app.flash(format!("Scheduled \"{}\" · next run {when} · see Automations",a.name));
                    }
                    Err(e)=>app.flash(e),
                }
            }
            Pick::Rename(t)=>{
                let Some(h)=self.hub.clone() else{return};
                let cur=h.store.lock().task(&t).map(|v|v.task.title.clone()).unwrap_or_default();
                app.open_dialog(Box::new(super::dialogs::InputDialog::new("Rename Task","New name:",&cur,move|app,name|{h.rename(&t,&name);app.refresh_title();})));
            }
            Pick::Fork(t)=>self.card_act(app,&t,board::Act::Fork),
            Pick::Archive(t,a)=>self.card_act(app,&t,board::Act::Archive(a)),
            Pick::AllChanges(t)=>self.card_act(app,&t,board::Act::Changes),
            Pick::Integrate(t,pr)=>self.confirm_integrate(app,&t,pr),
            Pick::Handoff(t,pid)=>{
                if let Some(h)=self.hub.clone(){
                    let text=self.session(&t).input.take();
                    self.session(&t).follow=true;
                    h.handoff(&t,&pid,text);
                    open_page(app,format!("agent:{t}"));
                }
            }
            Pick::Apply(t)=>{
                let Some(h)=self.hub.clone() else{return};
                let notify=app.notify();
                let mgr=h.mgr.clone();let store=h.store.clone();
                h.rt.spawn(async move{
                    let msg=match mgr.accept_changes(&t,None).await{
                        Ok(o) if o.skipped.is_empty()=>format!("Applied {} files to the project (uncommitted)",o.accepted.len()),
                        Ok(o)=>format!("Applied {} files; left {} with your own edits alone: {}",o.accepted.len(),o.skipped.len(),
                            o.skipped.iter().map(|s|s.path.as_str()).collect::<Vec<_>>().join(", ")),
                        Err(e)=>e.to_string(),
                    };
                    let mut s=store.lock();s.messages.push(msg);s.integrated=true;drop(s);
                    notify();
                });
            }
            Pick::RemoveMember(sw,name)=>{
                let Some(h)=self.hub.clone() else{return};
                app.open_dialog(Box::new(super::dialogs::ConfirmDialog::new("Remove Member",
                    &format!("Take {name} (and the helpers it added) off the swarm and stop its turn?\n\nIts task and branch stay."),"Remove",
                    move|app|{if let Err(e)=h.mgr.swarm_remove_member(&sw,&name){app.flash(e.to_string());}})));
            }
            Pick::MoveMember(sw,name,machine)=>{
                let Some(h)=self.hub.clone() else{return};
                let store=h.store.clone();let notify=app.notify();let mgr=h.mgr.clone();
                h.rt.spawn(async move{
                    let msg=match mgr.swarm_move_member(&sw,&name,machine.as_deref()).await{
                        Ok(())=>format!("{name} moves when its turn ends"),
                        Err(e)=>e.to_string(),
                    };
                    store.lock().messages.push(msg);notify();
                });
            }
            Pick::Swarm|Pick::Compare(_,_) if self.home.text.trim().is_empty()=>app.flash("Enter a task first"),
            Pick::Swarm=>self.launch(app,true,None),
            Pick::Compare(pid,cfg)=>self.launch(app,false,Some((pid,cfg))),
            Pick::RefreshModels(pid) => {
                if let Some(hub) = &self.hub {
                    hub.load_models(&pid, true);
                }
            }
            Pick::Provider(pid) => {
                self.provider = pid.clone();
                self.config.clear();
                crate::state::set("agents.provider", &pid);

                if app.agent_page().as_deref() != Some(HOME) {
                    new_task(app);
                }
            }
            Pick::AddAgent => app.pending_action = Some(Action::Settings(Some("Coding Agents".into()))),
            Pick::CodingAgents => app.pending_action = Some(Action::Settings(Some("Coding Agents".into()))),
            Pick::Catalog(skills)=>{
                let Some(root)=app.project.clone() else{app.flash("Open a project first");return};
                let (tx,rx)=std::sync::mpsc::channel();
                let notify=app.notify();
                app.open_popup();
                if let Some(p)=&mut app.popup{
                    p.extra_title=Some(if skills{"Skills"}else{"Memory"});
                    p.extras.clear();p.results.clear();p.tab=3;p.indexed=true;p.discovery=Some(rx);
                }
                std::thread::spawn(move||{
                    let home=std::env::var_os("USERPROFILE").map(std::path::PathBuf::from);
                    let items=if skills{
                        ide_agent::skills::discover_skills(&root,home.as_deref()).into_iter()
                            .map(|s|(s.name,s.path.0.join("SKILL.md"))).collect()
                    }else{
                        ide_agent::memory::discover_memories(&[root],home.as_deref()).into_iter()
                            .map(|m|(m.title,m.path.0)).collect()
                    };
                    let _=tx.send(items);notify();
                });
            }
            Pick::McpServers => app.pending_action = Some(Action::Settings(Some("MCP Servers".into()))),
            Pick::Config(key, value) => {
                let (task, opt) = key.split_once('\u{1}').unwrap_or(("", &key));
                if task.is_empty() {
                    self.config.retain(|c| c.id != opt);
                    self.config.push(AgentConfigChoice { id: opt.to_string(), value });
                } else if let Some(h) = self.hub.clone() {
                    h.set_config(task, opt, value);
                }
            }
            Pick::Isolation(i) => self.isolation = i,
            Pick::Attach => {
                if let Some(path) = super::sys::pick(app.hwnd, false) {
                    self.attachments.push(path);
                }
            }
            Pick::OpenTask(t) => open_page(app, format!("agent:{t}")),
            Pick::StopTask(t) => {
                if let Some(h) = &self.hub {
                    h.cancel(&t);
                }
            }
            Pick::DeleteTask(t) => {
                if let Some(h) = self.hub.clone() {
                    h.delete(&t);
                }
                if let Some(i) = app.docs.iter().position(|d| d.page.as_deref() == Some(&format!("agent:{t}"))) {
                    app.close_tab(i);
                }
                self.sessions.remove(&t);
            }
            Pick::CopyMessage(text) => super::sys::clipboard_set(app.hwnd, &text),
        }
    }

    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        let page = app.agent_page();
        let Some(page) = page else { return false };
        let key = VIRTUAL_KEY(vk);
        if self.zoom.is_some(){if key==VK_ESCAPE{self.zoom=None;}return true}
        if page == board::SWARM {
            if key == VK_RETURN && !m.shift && !m.ctrl && !m.alt {
                self.swarm_post(app);
                return true;
            }
            let hwnd = app.hwnd;
            return self.swarm_input.key(vk, m, hwnd);
        }
        if page == board::MANAGER || page == board::AUTOS {
            return false;
        }
        if m.ctrl && !m.alt && key==VK_V && let Some(clip)=super::sys::clipboard_media(app.hwnd){
            use base64::Engine;
            use super::sys::Clip;
            let mut add=|bytes:Vec<u8>,name:String|{
                let mime=if bytes.starts_with(b"\x89PNG"){ "image/png" }else if bytes.starts_with(&[255,216,255]){"image/jpeg"}else if bytes.starts_with(b"GIF8"){"image/gif"}else if bytes.get(8..12)==Some(b"WEBP"){"image/webp"}else{return false};
                self.pictures.entry(page.clone()).or_default().push(ide_agent::AgentImage{data:base64::engine::general_purpose::STANDARD.encode(bytes),name:Some(name),mime_type:mime.into(),inline_number:None});true
            };
            let mut added=false;
            match clip{
                Clip::Png(b)=>added=add(b,"Screenshot.png".into()),
                Clip::Files(paths)=>for p in paths{if p.metadata().is_ok_and(|m|m.is_file()&&m.len()<32*1024*1024)&&let Ok(b)=std::fs::read(&p){added|=add(b,p.file_name().unwrap_or_default().to_string_lossy().into_owned())}}
            }
            if added{self.comp=None;return true}
        }
        let task = (page != HOME).then(|| page.trim_start_matches("agent:").to_string());
        if let Some(c) = self.comp.as_mut().filter(|c| c.page == page) {
            let n = c.items.len();
            match key {
                VK_UP if n > 0 => {
                    c.sel = (c.sel + n - 1) % n;
                    return true;
                }
                VK_DOWN if n > 0 => {
                    c.sel = (c.sel + 1) % n;
                    return true;
                }
                VK_PRIOR if n > 0 => {
                    c.sel = c.sel.saturating_sub(8);
                    return true;
                }
                VK_NEXT if n > 0 => {
                    c.sel = (c.sel + 8).min(n - 1);
                    return true;
                }
                VK_RETURN | VK_TAB if n > 0 && !m.ctrl && !m.alt => {
                    let i = c.sel;
                    self.accept_comp(app, i);
                    return true;
                }
                VK_ESCAPE => {
                    self.comp = None;
                    return true;
                }
                _ => {}
            }
        }
        if m.ctrl && !m.alt && (key == VK_C || key == VK_INSERT)
            && let Some(t) = &task
            && { let f = self.field_mut(&task); f.caret == f.anchor }
            && let Some(text) = self.selected_text(t)
        {
            super::sys::clipboard_set(app.hwnd, &text);
            return true;
        }
        if let Some(t) = &task
            && self.ask_key(app, t, vk, m)
        {
            return true;
        }
        // The most recently queued message comes back for editing.
        if key == VK_UP && m.alt && !m.ctrl
            && let Some(t) = &task
            && self.session(t).input.caret == 0
            && let Some(q) = self.hub.as_ref().and_then(|h| h.store.lock().task(t).and_then(|v| v.task.queue.last().map(|q| q.id.clone())))
        {
            self.targets.push(Target::QueueEdit(q));
            let i = DYN + self.targets.len() as u32 - 1;
            self.click(app, i, 0.0, 0.0, 1);
            return true;
        }
        if key == VK_RETURN && !m.alt {
            let options = crate::state::options();
            let steer = options.agents.while_running == ide_core::settings::WhileRunning::Steer;
            match (facts::send_key(m.shift, m.ctrl, options.agents.send_with, options.agents.while_running), &task) {
                (Some(now), Some(t)) => self.send(app, t, now != steer),
                (Some(_), None) => self.start(app),
                (None, _) => {
                    self.field_mut(&task).insert("\n");
                    self.update_comp(app);
                }
            }
            return true;
        }
        if key == VK_ESCAPE
            && let (Some(t), Some(h)) = (&task, self.hub.clone())
            && h.store.lock().task(t).is_some_and(|v| busy(v.task.status))
        {
            h.cancel(t);
            return true;
        }
        if matches!(key, VK_PRIOR | VK_NEXT)
            && let Some(t) = &task
        {
            let s = self.session(t);
            s.follow = false;
            s.scroll += if key == VK_NEXT { 300.0 } else { -300.0 };
            return true;
        }
        let hwnd = app.hwnd;
        let used = match &task {
            Some(t) => {
                let s = self.session(t);
                s.input.key(vk, m, hwnd)
            }
            None => self.home.key(vk, m, hwnd),
        };
        if used {
            self.update_comp(app);
        }
        used
    }

    fn char(&mut self, app: &mut App, ch: char) -> bool {
        let Some(page) = app.agent_page() else { return false };
        if ch == '\r' || ch == '\n' {
            return true;
        }
        if page == board::SWARM {
            return self.swarm_input.char(ch);
        }
        if page == board::MANAGER || page == board::AUTOS {
            return false;
        }
        let used = if page == HOME {
            self.home.char(ch)
        } else {
            let t = page.trim_start_matches("agent:").to_string();
            if self.ask_char(&t, ch) {
                return true;
            }
            self.session(&t).input.char(ch)
        };
        if used {
            self.update_comp(app);
        }
        used
    }

    fn drag(&mut self, app: &mut App, x: f32, y: f32) {
        if self.selecting_stream && let Some(t) = Self::task_of(app) {
            let p = self.stream_pos(&t, x, y);
            let s = self.session(&t);
            // Past the edge the conversation scrolls along.
            let (top, bottom) = (s.stream_r.y, s.stream_r.b());
            if y < top || y > bottom {
                s.follow = false;
                s.scroll += if y < top { (y - top).max(-60.0) } else { (y - bottom).min(60.0) };
            }
            if let (Some(p), Some(sel)) = (p, s.sel.as_mut()) {
                sel.1 = p;
            }
            return;
        }
        if !self.selecting || app.agent_page().is_none() {
            return;
        }
        let task = Self::task_of(app);
        let r = self.field_r;
        let mut f = std::mem::take(self.field_mut(&task));
        f.click(app, r, x, y, true, 1);
        *self.field_mut(&task) = f;
    }

    fn wheel(&mut self, app: &mut App, _x: f32, _y: f32, lines: f32) {
        if self.field_r.contains(_x, _y)
            && app.agent_page().is_some_and(|p| ![board::MANAGER, board::AUTOS, board::SWARM].contains(&p.as_str()))
        {
            let (task, h) = (Self::task_of(app), self.field_r.h);
            if self.field_mut(&task).wheel(lines, h) {
                return;
            }
        }
        match app.agent_page().filter(|p| p != HOME) {
            Some(p) if p == board::MANAGER && self.page_r.contains(_x, _y) => self.board_scroll += lines * 40.0,
            Some(p) if p == board::AUTOS && self.page_r.contains(_x, _y) => self.auto_scroll += lines * 40.0,
            Some(p) if p == board::SWARM && self.page_r.contains(_x, _y) => {
                self.swarm_scroll += lines * 40.0;
                self.swarm_follow = false;
            }
            Some(p) if self.page_r.contains(_x, _y) => {
                let t = p.trim_start_matches("agent:").to_string();
                let s = self.session(&t);
                if s.files.is_some(){s.file_scroll+=lines;return}
                s.scroll += lines * 40.0;
                let max = (s.content_h - 200.0).max(0.0);
                s.follow = lines > 0.0 && s.scroll >= max;
            }
            _ => self.list_scroll += lines * 28.0,
        }
    }

    fn poll(&mut self, app: &mut App) {
        self.drain(app);
        let Some(h) = self.hub.clone() else { return };
        let v = h.version.load(Ordering::Relaxed);
        if v != self.seen {
            self.seen = v;
            self.poll_hub(app);
        }
    }

    fn opened(&mut self, app: &mut App) {
        let _ = self.hub(app);
    }

    fn text_cursor(&self, id: u32) -> bool {
        matches!(self.target_of(id), Some(Target::Stream | Target::AskField(..) | Target::HomeInput | Target::SessionInput | Target::SwarmInput))
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(all(test,target_os="windows"))]
pub fn verify_paste(app:&mut App,out:&std::path::Path){
    let png=include_bytes!("../../../../assets/osiris.png");
    super::sys::set_test_media(Some(super::sys::Clip::Png(png.to_vec())));
    app.panel::<Agents,_>(Tool::Agents, |a,app|{
        for _ in 0..2{
            assert!(a.key(app,VK_V.0,&Mods{ctrl:true,shift:false,alt:false}));
        }
        assert_eq!(a.pictures[HOME].len(),2);
    });
    super::sys::set_test_media(None);
    app.paint();
    app.snapshot(&out.join("agent-paste.png")).unwrap();
    for _ in 0..2{
        app.panel::<Agents,_>(Tool::Agents,|a,app|{
            let idx=a.targets.iter().rposition(|t|matches!(t,Target::Zoom(_))).unwrap();
            a.click(app,DYN+idx as u32,0.,0.,1);
        });
        app.paint();
    }
    for _ in 0..2{
        app.panel::<Agents,_>(Tool::Agents,|a,app|{
            let idx=a.targets.iter().position(|t|matches!(t,Target::RemoveImage(_,0))).unwrap();
            a.click(app,DYN+idx as u32,0.,0.,1);
        });
        app.paint();
    }
    app.panel::<Agents,_>(Tool::Agents,|a,_|assert!(a.pictures[HOME].is_empty()));
}
