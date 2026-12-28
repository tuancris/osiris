//! The bridge between the native UI and `ide-agent`'s `AgentManager`, which drives the coding
//! agents' own CLIs (Claude Code, Codex, Gemini CLI, Grok, Copilot, OpenCode… over their
//! native protocol or ACP). Nothing here exists until the user opens an agent page: the
//! manager, its two-thread tokio runtime and the CLIs it spawns are all created on first use.
//!
//! Events from the manager land in [`Store`] on the runtime's threads; the UI is woken once per
//! batch (not once per streamed token) and reads the store when it repaints.

use crate::model::run::Notify;
use ide_agent::{
    AgentEntry, AgentEvent, AgentManager, AgentPaths, AgentProbe, AgentPrompt, AgentProvider, AgentTask, EnvSecrets,
    NewAgentTask,
};
use ide_core::{IdeError, IdeResult};
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// One task as the UI shows it: its metadata and its conversation.
#[derive(Clone)]
pub struct TaskView {
    pub task: AgentTask,
    pub entries: Vec<Arc<AgentEntry>>,
    cursor: Option<(usize, u32)>,
    /// The conversation was read from disk (tasks of earlier runs load it when first shown).
    pub loaded: bool,
}

#[derive(Default)]
pub struct Store {
    /// Newest first.
    pub tasks: Vec<TaskView>,
    pub providers: Vec<AgentProvider>,
    pub login_status: HashMap<String, String>,
    pub probes: HashMap<String, AgentProbe>,
    /// Messages for the status bar (failed starts, sign-in launches…), taken by the UI.
    pub messages: Vec<String>,
    /// Ids of tasks whose start is in flight, by the key the page used.
    pub started: HashMap<u64, Result<String, String>>,
    /// A merge or pull request changed the project's files: the editor reloads them.
    pub integrated: bool,
    /// Usage limits by agent id, as the agents report them.
    pub limits: HashMap<String, Vec<ide_agent::AgentLimit>>,
    /// The message a conversation was rolled back to, for its composer.
    pub restored: Option<(String, AgentPrompt)>,
    /// Model list lookups by agent id: whether one is running and how the last one failed.
    pub models: HashMap<String, ModelsState>,
}

/// The state of an agent's model list lookup (the list itself arrives in the provider's config).
#[derive(Clone, Default)]
pub struct ModelsState {
    pub loading: bool,
    pub error: Option<String>,
}

impl TaskView {
    #[cfg(test)]
    pub fn for_test(task: AgentTask, entries: Vec<AgentEntry>) -> Self {
        Self { task, entries: entries.into_iter().map(Arc::new).collect(), cursor: None, loaded: true }
    }
    pub fn summary(&self) -> Self {
        Self { task: self.task.clone(), entries: Vec::new(), cursor: None, loaded: false }
    }
}

impl Store {
    pub fn task(&self, id: &str) -> Option<&TaskView> {
        self.tasks.iter().find(|t| t.task.id == id)
    }
    fn task_mut(&mut self, id: &str) -> Option<&mut TaskView> {
        self.tasks.iter_mut().find(|t| t.task.id == id)
    }
    pub fn provider(&self, id: &str) -> Option<&AgentProvider> {
        self.providers.iter().find(|p| p.id == id)
    }

    fn apply(&mut self, ev: AgentEvent) -> bool {
        match ev {
            AgentEvent::Task { task } => {
                let task = *task;
                match self.task_mut(&task.id) {
                    Some(v) => v.task = task,
                    None => {
                        self.tasks.push(TaskView { task, entries: Vec::new(), cursor: None, loaded: true });
                        self.tasks.sort_by(|a, b| b.task.created_ms.total_cmp(&a.task.created_ms));
                    }
                }
            }
            AgentEvent::Removed { id } => self.tasks.retain(|t| t.task.id != id),
            AgentEvent::Truncated { task, length } => {
                if let Some(v) = self.task_mut(&task) {
                    v.cursor = None;
                    v.entries.truncate(length as usize);
                }
            }
            AgentEvent::Entry { task, subagent: None, index, entry } => {
                if let Some(v) = self.task_mut(&task) {
                    v.cursor = None;
                    let i = index as usize;
                    if i < v.entries.len() {
                        v.entries[i] = Arc::new(entry);
                    } else {
                        // Entries arrive in order; a gap means we missed some (a task loaded mid-turn).
                        v.entries.push(Arc::new(entry));
                    }
                }
            }
            AgentEvent::Append { task, subagent: None, index, from, text } => {
                if let Some(v) = self.task_mut(&task)
                    && let Some(e) = v.entries.get_mut(index as usize).map(Arc::make_mut)
                {
                    match e {
                        AgentEntry::Agent { text: t } | AgentEntry::Thought { text: t, .. } => {
                            stream_append(&mut v.cursor, index as usize, t, from, &text)
                        }
                        _ => {}
                    }
                }
            }
            AgentEvent::ToolOutput { task, subagent: None, index, from, text } => {
                if let Some(v) = self.task_mut(&task)
                    && let Some(AgentEntry::Tool { output, .. }) = v.entries.get_mut(index as usize).map(Arc::make_mut)
                {
                    stream_append(&mut v.cursor, index as usize, output.get_or_insert_with(String::new), from, &text);
                }
            }
            AgentEvent::Limits { provider, limits } => drop(self.limits.insert(provider, limits)),
            AgentEvent::Providers => return true,
            // A model list arrived: the providers are listed again with their new config.
            AgentEvent::ModelCatalog { catalog } => {
                // `load_models` ends the lookup once the providers carry the new list.
                if !catalog.refreshing && let Some(st) = self.models.get_mut(&catalog.provider) && !st.loading {
                    st.error = catalog.error.clone();
                }
                return true;
            }
            _ => {}
        }
        false
    }
}

// The usual append only scans the new chunk. Replays can replace earlier text.
fn stream_append(cursor: &mut Option<(usize, u32)>, index: usize, s: &mut String, from: u32, text: &str) {
    let units = if *cursor == Some((index, from)) {
        s.push_str(text);
        from.saturating_add(text.encode_utf16().count() as u32)
    } else {
        append_at(s, from, text);
        s.encode_utf16().count() as u32
    };
    *cursor = Some((index, units));
}

/// Appends `text` to `s` after its first `from` UTF-16 units (the agent's view of the text).
pub fn append_at(s: &mut String, from: u32, text: &str) {
    let mut units = 0u32;
    let mut cut = s.len();
    for (i, c) in s.char_indices() {
        if units >= from {
            cut = i;
            break;
        }
        units += c.len_utf16() as u32;
    }
    if units < from {
        cut = s.len();
    }
    s.truncate(cut);
    s.push_str(text);
}

/// Environment values of agents (API keys) kept in the Windows Credential Manager; the agent
/// files keep only the variable names.
struct Secrets(Arc<ide_ssh::secrets::SecretFile>);

impl EnvSecrets for Secrets {
    fn get(&self, key: &str) -> Option<String> {
        self.0.get(key)
    }
    fn set(&self, key: &str, value: &str) -> IdeResult<()> {
        self.0.set(key, value)
    }
    fn delete(&self, key: &str) {
        self.0.delete(key)
    }
    fn keys(&self, prefix: &str) -> Vec<String> {
        self.0.keys().into_iter().filter(|k| k.starts_with(prefix)).collect()
    }
}

#[path = "login.rs"]
mod login;

pub struct Hub {
    /// Scheduled tasks of this project (see `automations.rs`).
    pub autos: Arc<super::automations::Automations>,
    /// Wakes the automation scheduler after an edit.
    auto_kick: Arc<tokio::sync::Notify>,
    signing: Mutex<std::collections::HashSet<String>>,
    cancel: ide_core::CancellationToken,
    pub root: PathBuf,
    /// Dropped by hand in `Drop`: the last `Arc<Hub>` can be released by one of the runtime's
    /// own tasks, where dropping a Runtime normally panics.
    pub rt: std::mem::ManuallyDrop<tokio::runtime::Runtime>,
    pub mgr: Arc<AgentManager>,
    pub store: Arc<Mutex<Store>>,
    /// Bumped on every change, so the page knows when to re-layout.
    pub version: Arc<AtomicU64>,
    notify: Notify,
    secrets: Arc<ide_ssh::secrets::SecretFile>,
}

#[cfg(windows)]
static HUB: Mutex<Option<Arc<Hub>>> = Mutex::new(None);

#[cfg(target_os = "macos")]
thread_local! {
    static HUBS: std::cell::RefCell<std::collections::HashMap<usize, Arc<Hub>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

#[cfg(target_os = "macos")]
fn hub_key() -> usize {
    crate::win::workspaces::current().0 as usize
}

/// The hub of `root`, created on first use.
pub fn hub(root: &Path, notify: &Notify) -> IdeResult<Arc<Hub>> {
    if let Some(hub) = existing().filter(|hub| hub.root == root) {
        return Ok(hub);
    }
    shutdown();
    let hub = Arc::new(Hub::new(root, notify.clone())?);
    #[cfg(windows)]
    { *HUB.lock() = Some(hub.clone()); }
    #[cfg(target_os = "macos")]
    HUBS.with(|hubs| hubs.borrow_mut().insert(hub_key(), hub.clone()));
    Ok(hub)
}

/// The hub if one is running (never creates one).
pub fn existing() -> Option<Arc<Hub>> {
    #[cfg(windows)]
    return HUB.lock().clone();
    #[cfg(target_os = "macos")]
    HUBS.with(|hubs| hubs.borrow().get(&hub_key()).cloned())
}

/// Stops the agents' processes for this workbench.
pub fn shutdown() {
    #[cfg(windows)]
    let hub = HUB.lock().take();
    #[cfg(target_os = "macos")]
    let hub = HUBS.with(|hubs| hubs.borrow_mut().remove(&hub_key()));
    if let Some(hub) = hub {
        hub.cancel.cancel();
        hub.mgr.shutdown();
    }
}

pub fn data_dir() -> PathBuf {
    // Tests keep their tasks and secrets out of the user's data.
    if let Some(d) = std::env::var_os("OSIRIS_AGENT_DATA") {
        return PathBuf::from(d);
    }
    crate::state::data_dir().unwrap_or_else(std::env::temp_dir)
}

fn project_key(root: &Path) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in root.to_string_lossy().as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

impl Drop for Hub {
    fn drop(&mut self) {
        // SAFETY: `rt` is not used again; this is the only place it is taken.
        let rt = unsafe { std::mem::ManuallyDrop::take(&mut self.rt) };
        rt.shutdown_background();
    }
}

impl Hub {
    fn new(root: &Path, notify: Notify) -> IdeResult<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("osiris-agent")
            .enable_all()
            .build()
            .map_err(|e| IdeError::unavailable(e.to_string()))?;
        let data = data_dir();
        let home = crate::compat::home();
        // Tasks remember their checkout, so macOS keeps worktrees in the data folder as before.
        let checkouts = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| data.clone());
        let key = project_key(root);
        let secrets = Arc::new(ide_ssh::secrets::SecretFile::new(data.join("agent-secrets.json")));
        let paths = AgentPaths {
            project_root: root.to_path_buf(),
            store_dir: data.join("agents").join(&key),
            worktrees_dir: checkouts.join(".osiris").join("worktrees").join(&key),
            models_file: data.join("agents").join("models.json"),
            cli_dir: data.join("agents").join("cli"),
            catalogs: Arc::new(ide_agent::AgentCatalogs::default()),
            custom_agents_dir: Some(data.join("agents").join("custom")),
            home_dir: home,
            env_secrets: Some(Arc::new(Secrets(secrets.clone()))),
        };
        let mgr = {
            let _guard = rt.enter();
            Arc::new(AgentManager::new_with_live_tasks(paths, rt.handle().clone(), &Default::default()))
        };
        {
            let secrets = secrets.clone();
            mgr.set_mcp_servers_hook(Box::new(move || super::mcp::session_servers(&secrets)));
        }
        {
            // Swarm members on other machines: the SSH configurations of Tools › SSH, enabled in
            // the Swarm Board's Machines list (Settings › Agents › Swarm).
            let root = root.to_path_buf();
            let ssh = Arc::new(ide_ssh::SshManager::new(data.join("ssh-passwords.json")));
            mgr.set_machines(Arc::new(super::machines::SshMachines::new(
                ssh,
                Box::new(move || {
                    let s = ide_workspace::settings::SettingsStore::load(
                        &crate::win::settings::form::config_dir(),
                        Some(&root),
                    )
                    .effective();
                    (s.ssh.configs, s.agents.swarm)
                }),
            )));
        }
        // The user's own choices, read when they matter so that a change applies at once; a
        // project can't turn approvals off.
        let mine = || ide_workspace::settings::SettingsStore::load(&crate::win::settings::form::config_dir(), None).effective();
        mgr.set_new_task_approvals_hook(Arc::new(move || mine().agents.new_task_approvals));
        mgr.set_security_hook(Arc::new(move || mine().agent_security));
        mgr.set_recovery_settings_hook(Arc::new(move || {
            let a = mine().agents;
            (a.network_retry_window, a.resume_interrupted)
        }));
        let autos = Arc::new(super::automations::Automations::load(&data.join("agents").join(&key)));
        let store: Arc<Mutex<Store>> = Arc::default();
        let version = Arc::new(AtomicU64::new(1));
        let hub = Self {
            autos,
            auto_kick: Default::default(),
            signing: Default::default(),
            cancel: ide_core::CancellationToken::new(),
            root: root.to_path_buf(),
            rt: std::mem::ManuallyDrop::new(rt),
            mgr,
            store,
            version,
            notify,
            secrets,
        };
        hub.subscribe();
        hub.refresh_providers();
        hub.start_scheduler();
        // Tasks cut off by the last exit go on, or wait to be resumed, as the settings say.
        {
            let _guard = hub.rt.enter();
            hub.mgr.reconcile_interrupted();
        }
        Ok(hub)
    }

    fn wake(&self) {
        self.version.fetch_add(1, Ordering::Relaxed);
        (self.notify)();
    }

    fn subscribe(&self) {
        let store = self.store.clone();
        let version = self.version.clone();
        let notify = self.notify.clone();
        let mgr = Arc::downgrade(&self.mgr);
        // Streamed tokens arrive far faster than the screen refreshes: one wake-up per batch.
        let pending = Arc::new(AtomicBool::new(false));
        let handle = self.rt.handle().clone();
        let sink: ide_agent::AgentSink = Arc::new(move |ev| {
            let providers = store.lock().apply(ev);
            if providers && let Some(mgr) = mgr.upgrade() {
                let list = mgr.providers();
                store.lock().providers = list;
            }
            version.fetch_add(1, Ordering::Relaxed);
            if !pending.swap(true, Ordering::AcqRel) {
                let pending = pending.clone();
                let notify = notify.clone();
                handle.spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(16)).await;
                    pending.store(false, Ordering::Release);
                    notify();
                });
            }
        });
        let tasks = self.mgr.subscribe_as("osiris", sink);
        let mut s = self.store.lock();
        for task in tasks {
            if s.task(&task.id).is_none() {
                s.tasks.push(TaskView { task, entries: Vec::new(), cursor: None, loaded: false });
            }
        }
        s.tasks.sort_by(|a, b| b.task.created_ms.total_cmp(&a.task.created_ms));
    }

    /// Reloads the agent list (which CLIs are installed) off the UI thread.
    pub fn refresh_providers(&self) {
        let mgr = self.mgr.clone();
        let store = self.store.clone();
        let version = self.version.clone();
        let notify = self.notify.clone();
        std::thread::spawn(move || {
            mgr.reload_providers();
            let list = mgr.providers();
            store.lock().providers = list;
            version.fetch_add(1, Ordering::Relaxed);
            notify();
        });
    }

    /// Loads the conversation of a task from an earlier run.
    pub fn ensure_loaded(&self, id: &str) {
        let needs = self.store.lock().task(id).is_some_and(|t| !t.loaded);
        if !needs {
            return;
        }
        if let Some(t) = self.store.lock().task_mut(id) {
            t.loaded = true;
        }
        let entries = self.mgr.entries(id, None).unwrap_or_default();
        if let Some(t) = self.store.lock().task_mut(id) {
            t.cursor = None;
            t.entries = entries.into_iter().map(Arc::new).collect();
        }
        let _ = self.mgr.mark_read(id);
        self.wake();
    }

    /// Checks that `provider`'s CLI starts and what it offers (models, sign-in methods).
    pub fn probe(self: &Arc<Self>, provider: &str, refresh: bool) {
        let me = self.clone();
        let provider = provider.to_string();
        self.rt.spawn(async move {
            let probe = match me.mgr.probe(&provider, refresh).await {
                Ok(p) => p,
                Err(e) => AgentProbe {
                    provider: provider.clone(),
                    name: None,
                    version: None,
                    protocol: String::new(),
                    capabilities: Default::default(),
                    auth_methods: Vec::new(),
                    error: Some(e.to_string()),
                },
            };
            let list = me.mgr.providers();
            {
                let mut s = me.store.lock();
                s.probes.insert(provider, probe);
                s.providers = list;
            }
            me.wake();
        });
    }

    /// Asks `provider`'s CLI for the models it offers (the choices behind the model chip).
    /// `force` asks again even when a recent list is cached. The lookup runs on the runtime;
    /// the list lands in the provider's config and the UI is woken when it is done.
    pub fn load_models(self: &Arc<Self>, provider: &str, force: bool) {
        {
            let mut s = self.store.lock();
            let st = s.models.entry(provider.to_string()).or_default();
            if st.loading {
                return;
            }
            st.loading = true;
            st.error = None;
        }
        self.wake();
        let me = self.clone();
        let provider = provider.to_string();
        self.rt.spawn(async move {
            let mut force = force;
            let mut result: Result<ide_agent::AgentModelCatalog, String>;
            // Discovery starts the CLI and opens a session: allow it up to two minutes.
            let mut tries = 0;
            loop {
                result = me.mgr.refresh_models(&provider, force, None).map_err(|e| e.to_string());
                force = false;
                tries += 1;
                match &result {
                    Ok(c) if c.refreshing && tries < 240 => {
                        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                    }
                    _ => break,
                }
            }
            // A listing already in flight may predate the new catalog: list again until it shows.
            let offered = matches!(&result, Ok(c) if c.config.iter().any(|o| o.category.as_deref() == Some("model")));
            let has_model = |list: &[AgentProvider]| {
                list.iter()
                    .find(|p| p.id == provider)
                    .is_some_and(|p| p.config.iter().any(|o| o.category.as_deref() == Some("model")))
            };
            let mut list = me.mgr.providers();
            for _ in 0..20 {
                if !offered || has_model(&list) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                list = me.mgr.providers();
            }
            {
                let mut s = me.store.lock();
                let has = has_model(&list);
                s.providers = list;
                let st = s.models.entry(provider.clone()).or_default();
                st.loading = false;
                st.error = match result {
                    Err(e) => Some(e),
                    Ok(c) if c.refreshing => Some("Timed out loading models".into()),
                    Ok(c) => c.error.or_else(|| (!has).then(|| "The agent offered no models".into())),
                };
            }
            me.wake();
        });
    }

    pub fn compare(self:&Arc<Self>,key:u64,req:NewAgentTask,provider:String,config:Vec<ide_agent::AgentConfigChoice>){
        let me=self.clone();
        self.rt.spawn(async move{
            let first=ide_agent::NewAgentBatchTarget{provider:req.provider,config:req.config,skill_overrides:req.skill_overrides,memory_overrides:req.memory_overrides,..Default::default()};
            let second=ide_agent::NewAgentBatchTarget{provider,config,..first.clone()};
            let batch=ide_agent::NewAgentBatch{prompt:req.prompt,isolation:ide_agent::Isolation::Worktree,targets:vec![first,second],..Default::default()};
            let res=me.mgr.create_batch(batch).await;
            let mut s=me.store.lock();
            let r=match res{
                Ok(b)=>{
                    for fail in b.failures{s.messages.push(format!("{}: {}",fail.provider,fail.error));}
                    b.tasks.first().map(|t|t.id.clone()).ok_or_else(||"No comparison task started".to_string())
                }
                Err(e)=>Err(e.to_string()),
            };
            s.started.insert(key,r);drop(s);me.wake();
        });
    }
    pub fn start(self: &Arc<Self>, key: u64, req: NewAgentTask) {
        let me = self.clone();
        self.rt.spawn(async move {
            if req.swarm{me.mgr.start_swarms();}
            let r = me.mgr.create(req).await.map(|t| t.id).map_err(|e| e.to_string());
            me.store.lock().started.insert(key, r);
            me.wake();
        });
    }

    pub fn prompt(self: &Arc<Self>, id: &str, text: String, files: Vec<PathBuf>) {
        self.prompt_media(id, text, files, vec![], false)
    }
    pub fn prompt_media(self: &Arc<Self>, id:&str,text:String,files:Vec<PathBuf>,images:Vec<ide_agent::AgentImage>,now:bool){
        let me = self.clone();
        let id = id.to_string();
        self.rt.spawn(async move {
            let prompt =
                AgentPrompt { text, images, files: files.into_iter().map(ide_core::IpcPath).collect(), ..Default::default() };
            if let Err(e) = me.mgr.prompt(&id, prompt, now).await {
                me.store.lock().messages.push(e.to_string());
                me.wake();
            }
        });
    }

    pub fn set_config(self: &Arc<Self>, id: &str, option: &str, value: String) {
        let me = self.clone();
        let (id, option) = (id.to_string(), option.to_string());
        self.rt.spawn(async move {
            if let Err(e) = me.mgr.set_config(&id, &option, value).await {
                me.store.lock().messages.push(e.to_string());
                me.wake();
            }
        });
    }

    /// Takes a waiting message out of the queue.
    pub fn unqueue(&self, id: &str, queued: &str) -> Option<ide_agent::AgentPrompt> {
        self.mgr.unqueue(id, queued).ok().map(|q| q.prompt)
    }

    /// Sends a waiting message into the running turn.
    pub fn send_now(self: &Arc<Self>, id: &str, queued: &str) {
        let me = self.clone();
        let (id, queued) = (id.to_string(), queued.to_string());
        self.rt.spawn(async move {
            if let Err(e) = me.mgr.send_queued_now(&id, &queued).await {
                me.store.lock().messages.push(e.to_string());
                me.wake();
            }
        });
    }

    pub fn cancel(&self, id: &str) {
        if let Err(e) = self.mgr.cancel(id, None) {
            self.store.lock().messages.push(e.to_string());
        }
    }

    pub fn respond(&self, id: &str, permission: u32, option: Option<String>) {
        if let Err(e) = self.mgr.respond(id, permission, option) {
            self.store.lock().messages.push(e.to_string());
        }
    }

    /// Answers a question the agent asked without stopping; `None` skips it.
    pub fn answer(self: &Arc<Self>, id: &str, question: &str, answer: Option<String>) {
        let me = self.clone();
        let (id, question) = (id.to_string(), question.to_string());
        self.rt.spawn(async move {
            if let Err(e) = me.mgr.answer_question(&id, &question, answer).await {
                me.store.lock().messages.push(e.to_string());
                me.wake();
            }
        });
    }

    /// Continues an interrupted task, or forgets that it was interrupted.
    pub fn resume(&self, id: &str, resume: bool) {
        let _guard = self.rt.enter();
        if let Err(e) = if resume { self.mgr.resume(id) } else { self.mgr.dismiss_interrupted(id) } {
            self.store.lock().messages.push(e.to_string());
        }
        self.wake();
    }

    /// Drops turn `turn` and the ones after it, with what they changed on disk.
    pub fn roll_back_to(self: &Arc<Self>, id: &str, turn: u32) {
        let me = self.clone();
        let id = id.to_string();
        self.rt.spawn(async move {
            let r = me.mgr.rollback(&id, turn, true).await;
            {
                let mut s = me.store.lock();
                match r {
                    Ok(prompt) => {
                        s.restored = prompt.map(|p| (id, p));
                        s.integrated = true;
                    }
                    Err(e) => s.messages.push(e.to_string()),
                }
            }
            me.wake();
        });
    }

    /// Repaints without anything new to read.
    pub fn repaint(&self) {
        (self.notify)();
    }

    pub fn delete(self: &Arc<Self>, id: &str) {
        let me = self.clone();
        let id = id.to_string();
        self.rt.spawn(async move {
            if let Err(e) = me.mgr.delete(&id, true, false).await {
                me.store.lock().messages.push(e.to_string());
            }
            me.wake();
        });
    }

    pub fn rename(&self, id: &str, title: &str) {
        let _ = self.mgr.rename(id, title);
    }

    // ---------------------------------------------------- task management

    /// Sends `text` to `target`, which takes the conversation over (handoff): the next turn
    /// starts a session of that agent with the conversation so far, in the same checkout.
    pub fn handoff(self: &Arc<Self>, id: &str, target: &str, text: String) {
        let me = self.clone();
        let (id, target) = (id.to_string(), target.to_string());
        self.rt.spawn(async move {
            let text = if text.trim().is_empty() {
                "Continue the task from where the previous agent stopped.".to_string()
            } else {
                text
            };
            let prompt = AgentPrompt { text, target_provider: Some(target), ..Default::default() };
            if let Err(e) = me.mgr.prompt(&id, prompt, false).await {
                me.store.lock().messages.push(e.to_string());
                me.wake();
            }
        });
    }

    /// Copies the task into a new one (the conversation so far); its id lands in `started[key]`.
    pub fn fork(self: &Arc<Self>, key: u64, id: &str) {
        let me = self.clone();
        let id = id.to_string();
        self.rt.spawn(async move {
            let r = me.mgr.fork(&id, None).await.map(|t| t.id).map_err(|e| e.to_string());
            me.store.lock().started.insert(key, r);
            me.wake();
        });
    }

    pub fn archive(&self, id: &str, archived: bool) {
        let r = if archived { self.mgr.archive(id) } else { self.mgr.unarchive(id) };
        if let Err(e) = r {
            self.store.lock().messages.push(e.to_string());
        }
        self.wake();
    }

    /// Runs automation `id` now, outside its schedule.
    pub fn run_automation(self: &Arc<Self>, id: &str) {
        let Some(a) = self.autos.count_run(id) else { return };
        let me = self.clone();
        self.rt.spawn(async move {
            let msg = match super::automations::fire(&me.mgr, &a, true).await {
                Ok(Some(task)) => {
                    me.autos.set_last_task(&a.id, &task);
                    format!("Automation \"{}\" started", a.name)
                }
                Ok(None) => format!("\"{}\" is still running its previous task", a.name),
                Err(e) => format!("Automation \"{}\": {e}", a.name),
            };
            me.store.lock().messages.push(msg);
            me.wake();
        });
    }

    /// Wakes the scheduler after automations were edited.
    pub fn automations_changed(&self) {
        self.auto_kick.notify_one();
        self.wake();
    }

    fn start_scheduler(&self) {
        let mgr = Arc::downgrade(&self.mgr);
        let autos = self.autos.clone();
        let kick = self.auto_kick.clone();
        let store = self.store.clone();
        let version = self.version.clone();
        let notify = self.notify.clone();
        let cancel = self.cancel.clone();
        self.rt.spawn(async move {
            loop {
                let now = super::automations::now_ms();
                let wait = autos.next_due().map(|t| (t - now).max(0.0)).unwrap_or(30_000.0).min(30_000.0);
                tokio::select! {
                    _ = tokio::time::sleep(std::time::Duration::from_millis(wait as u64 + 50)) => {}
                    _ = kick.notified() => {}
                    _ = cancel.cancelled() => return,
                }
                let Some(mgr) = mgr.upgrade() else { return };
                let due = autos.take_due(super::automations::now_ms());
                for a in due {
                    let msg = match super::automations::fire(&mgr, &a, false).await {
                        Ok(Some(task)) => {
                            autos.set_last_task(&a.id, &task);
                            format!("Automation \"{}\" started ({})", a.name, a.trigger.summary())
                        }
                        Ok(None) => format!("Automation \"{}\" skipped: its previous run is still working", a.name),
                        Err(e) => format!("Automation \"{}\" didn't start: {e}", a.name),
                    };
                    store.lock().messages.push(msg);
                    version.fetch_add(1, Ordering::Relaxed);
                    notify();
                }
            }
        });
    }

    /// Every file the task changed, before the task ↔ now, for one diff window.
    pub fn all_changes(
        self: &Arc<Self>,
        id: &str,
        tx: std::sync::mpsc::Sender<Result<(String, Vec<super::super::diff::DiffRequest>), String>>,
    ) {
        let me = self.clone();
        let id = id.to_string();
        let notify = self.notify.clone();
        self.rt.spawn(async move {
            let r = async {
                let title = me.mgr.task_snapshot(&id).map(|t| t.title).unwrap_or_default();
                let changes = me.mgr.changes(&id).await.map_err(|e| e.to_string())?;
                let mut files = Vec::new();
                for c in changes {
                    let path = c.path.0.clone();
                    let before = me
                        .mgr
                        .base_text(&id, path.clone(), ide_agent::AgentChangesView::SinceStart)
                        .await
                        .map_err(|e| e.to_string())?;
                    let now =
                        std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
                    files.push(super::super::diff::DiffRequest {
                        right_editable: path.is_file(),
                        revs: [None, super::super::diff::Rev::worktree(&path)],
                        path,
                        left: super::super::diff::DiffSide { title: "Before the task".into(), text: before.unwrap_or_default() },
                        right: super::super::diff::DiffSide { title: "Now".into(), text: now },
                    });
                }
                Ok((title, files))
            }
            .await;
            let _ = tx.send(r);
            notify();
        });
    }

    /// Merges a worktree task into the project's current branch (after committing what the
    /// agent left uncommitted), or pushes its branch and opens a pull request.
    pub fn integrate(self: &Arc<Self>, id: &str, pr: bool) {
        let Some(task) = self.mgr.task_snapshot(id) else { return };
        let me = self.clone();
        let root = self.root.clone();
        std::thread::spawn(move || {
            let r = if pr { create_pr(&task, &root) } else { merge_task(&task, &root) };
            let msg = match r {
                Ok(m) => m,
                Err(e) => format!("{}: {e}", if pr { "Pull request" } else { "Merge" }),
            };
            me.store.lock().messages.push(msg);
            me.store.lock().integrated = true;
            me.wake();
        });
    }

    pub fn take_messages(&self) -> Vec<String> {
        std::mem::take(&mut self.store.lock().messages)
    }

    // ------------------------------------------------------------ accounts

    /// The API key saved for `id` (by its environment variable), if any.
    pub fn api_key(&self, id: &str) -> Option<String> {
        let var = api_key_var(id)?;
        self.store.lock().provider(id).and_then(|p| p.env.get(var).cloned()).filter(|v| !v.is_empty())
    }

    /// Saves (or with an empty `key`, removes) the API key an agent starts with. Codex keeps its
    /// own credentials, so its key goes through `codex login --with-api-key`.
    pub fn set_api_key(self: &Arc<Self>, id: &str, key: &str) -> Result<(), String> {
        let Some(var) = api_key_var(id) else { return Err(format!("{id} has no API key setting")) };
        let mut env: BTreeMap<String, String> =
            self.store.lock().provider(id).map(|p| p.env.clone()).unwrap_or_default();
        let key = key.trim();
        if key.is_empty() {
            env.remove(var);
        } else {
            env.insert(var.to_string(), key.to_string());
        }
        self.mgr.set_builtin_env(id, env).map_err(|e| e.to_string())?;
        if id == "codex" && !key.is_empty() {
            let me = self.clone();
            let key = key.to_string();
            std::thread::spawn(move || {
                let msg = match codex_login_with_key(&me, &key) {
                    Ok(()) => "Codex: signed in with the API key".to_string(),
                    Err(e) => format!("Codex: {e}"),
                };
                me.store.lock().messages.push(msg);
                me.wake();
            });
        }
        self.refresh_providers();
        Ok(())
    }

    pub fn set_command(&self, id: &str, command: Option<String>) -> Result<(), String> {
        let r = self.mgr.set_builtin_command(id, command.filter(|c| !c.trim().is_empty())).map_err(|e| e.to_string());
        self.refresh_providers();
        r
    }

    pub fn secrets(&self) -> &Arc<ide_ssh::secrets::SecretFile> {
        &self.secrets
    }
}

// ------------------------------------------------------------ merge, pull requests

fn run_tool(program: &str, cwd: &Path, args: &[&str]) -> Result<String, String> {
    use crate::compat::CommandExt;
    let out = std::process::Command::new(program)
        .args(args)
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| format!("could not start {program}: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() {
        Ok(stdout)
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let msg = err.lines().chain(stdout.lines()).map(str::trim).find(|l| !l.is_empty()).unwrap_or("failed");
        Err(msg.to_string())
    }
}

fn git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    run_tool("git", cwd, args)
}

/// The worktree task's branch, with what the agent left uncommitted committed on it.
fn commit_task(task: &AgentTask) -> Result<String, String> {
    if task.isolation != ide_agent::Isolation::Worktree {
        return Err("only tasks that work in their own worktree have a branch to merge".into());
    }
    let branch = task.branch.clone().ok_or("the task has no branch")?;
    let wt = &task.cwd.0;
    if !wt.is_dir() {
        return Err(format!("the task's worktree {} is gone", wt.display()));
    }
    if !git(wt, &["status", "--porcelain"])?.is_empty() {
        git(wt, &["add", "-A"])?;
        let msg = format!("{}\n\nAgent task {} ({})", task.title, task.id, task.provider);
        git(wt, &["commit", "-q", "-m", &msg])?;
    }
    Ok(branch)
}

pub fn merge_task(task: &AgentTask, root: &Path) -> Result<String, String> {
    let branch = commit_task(task)?;
    let current = git(root, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    if current == branch {
        return Err("the project is on the task's own branch".into());
    }
    let ahead = git(root, &["rev-list", "--count", &format!("HEAD..{branch}")])?;
    if ahead.trim() == "0" {
        return Ok(format!("Nothing to merge: {current} already has everything on {branch}"));
    }
    let msg = format!("Merge agent task \"{}\" ({branch})", task.title);
    match git(root, &["merge", "--no-ff", "-m", &msg, &branch]) {
        Ok(_) => Ok(format!("Merged {branch} into {current} ({ahead} commits)")),
        Err(e) => {
            let conflicts = git(root, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
            let _ = git(root, &["merge", "--abort"]);
            if conflicts.is_empty() {
                Err(e)
            } else {
                Err(format!(
                    "conflicts in {}; nothing was changed. Merge {branch} by hand (Git › Merge) to resolve them.",
                    conflicts.lines().collect::<Vec<_>>().join(", ")
                ))
            }
        }
    }
}

/// `https://host/owner/repo` of a Git remote URL (`git@host:owner/repo.git` or `https://…`).
pub fn web_url(remote: &str) -> Option<String> {
    let r = remote.trim().trim_end_matches('/').trim_end_matches(".git");
    if let Some(rest) = r.strip_prefix("git@") {
        let (host, path) = rest.split_once(':')?;
        return Some(format!("https://{host}/{path}"));
    }
    if let Some(rest) = r.strip_prefix("ssh://") {
        let rest = rest.split_once('@').map(|(_, h)| h).unwrap_or(rest);
        let (host, path) = rest.split_once('/')?;
        let host = host.split(':').next().unwrap_or(host);
        return Some(format!("https://{host}/{path}"));
    }
    if r.starts_with("https://") || r.starts_with("http://") {
        let (scheme, rest) = r.split_once("://")?;
        let rest = rest.split_once('@').map(|(_, h)| h).unwrap_or(rest);
        return Some(format!("{scheme}://{rest}"));
    }
    None
}

/// The page that opens a pull (merge) request of `branch` into `base`.
pub fn compare_url(web: &str, base: &str, branch: &str) -> String {
    if web.contains("gitlab") {
        format!("{web}/-/merge_requests/new?merge_request[source_branch]={branch}&merge_request[target_branch]={base}")
    } else if web.contains("bitbucket") {
        format!("{web}/pull-requests/new?source={branch}&dest={base}")
    } else {
        format!("{web}/compare/{base}...{branch}?expand=1")
    }
}

fn create_pr(task: &AgentTask, root: &Path) -> Result<String, String> {
    let branch = commit_task(task)?;
    let wt = task.cwd.0.clone();
    let remote = git(root, &["remote"])?.lines().next().map(str::to_string).ok_or("the repository has no remote")?;
    let base = task
        .base
        .clone()
        .filter(|b| !b.is_empty() && !b.chars().all(|c| c.is_ascii_hexdigit()))
        .or_else(|| git(root, &["rev-parse", "--abbrev-ref", "HEAD"]).ok())
        .unwrap_or_else(|| "main".into());
    git(&wt, &["push", "-u", &remote, &branch])?;
    // GitHub CLI when it is there and signed in; else the host's "new pull request" page.
    let title = task.title.clone();
    let body = format!("Created by agent task \"{}\" ({}) in Osiris.", task.title, task.provider);
    if let Ok(url) = run_tool("gh", &wt, &["pr", "create", "--head", &branch, "--base", &base, "--title", &title, "--body", &body])
        && let Some(u) = url.lines().rev().find(|l| l.starts_with("http"))
    {
        super::super::update::open_url(u);
        return Ok(format!("Pull request created: {u}"));
    }
    let url = git(root, &["remote", "get-url", &remote])?;
    let web = web_url(&url).ok_or_else(|| format!("pushed {branch}, but {url} is not a web host"))?;
    let page = compare_url(&web, &base, &branch);
    super::super::update::open_url(&page);
    Ok(format!("Pushed {branch} to {remote}; opened the pull request page"))
}

/// The environment variable each well-known agent reads its API key from.
pub fn api_key_var(id: &str) -> Option<&'static str> {
    Some(match id {
        "claude" | "claude-acp" => "ANTHROPIC_API_KEY",
        "codex" | "codex-acp" => "OPENAI_API_KEY",
        "gemini" => "GEMINI_API_KEY",
        "grok" => "XAI_API_KEY",
        "qwen" => "DASHSCOPE_API_KEY",
        "kimi" => "MOONSHOT_API_KEY",
        "vibe" => "MISTRAL_API_KEY",
        "cursor" => "CURSOR_API_KEY",
        _ => return None,
    })
}

/// Where each well-known agent's API keys are created.
pub fn api_key_url(id: &str) -> Option<&'static str> {
    Some(match id {
        "claude" | "claude-acp" => "https://console.anthropic.com/settings/keys",
        "codex" | "codex-acp" => "https://platform.openai.com/api-keys",
        "gemini" => "https://aistudio.google.com/apikey",
        "grok" => "https://console.x.ai",
        _ => return None,
    })
}

fn codex_login_with_key(hub: &Hub, key: &str) -> Result<(), String> {
    use std::io::Write;
    use crate::compat::CommandExt;
    let program = hub
        .store
        .lock()
        .provider("codex")
        .map(|p| p.program.clone())
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| "codex".into());
    let program = ide_jsonrpc::resolve_spawn_program(&program, &[]);
    let mut child = std::process::Command::new(program)
        .args(["login", "--with-api-key"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .creation_flags(0x0800_0000)
        .spawn()
        .map_err(|e| format!("could not start codex: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "{key}");
    }
    // If the CLI waits for more input, end it after a minute instead of hanging this thread
    // and leaving a hidden process behind.
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    if let Some(job) = crate::compat::Job::for_child(&child) {
        let done = done.clone();
        std::thread::spawn(move || {
            for _ in 0..600 {
                if done.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            job.terminate();
        });
    }
    let out = child.wait_with_output();
    done.store(true, Ordering::Relaxed);
    let out = out.map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err.lines().last().unwrap_or("login failed").to_string())
    }
}

/// Runs `program args` in a new console window.
#[cfg(windows)]
pub fn open_console(program: &Path, args: &[String], env: &BTreeMap<String, String>, cwd: &Path) -> Result<(), String> {
    use crate::compat::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x10;
    let mut cmd = std::process::Command::new(program);
    cmd.args(args).envs(env).current_dir(cwd).creation_flags(CREATE_NEW_CONSOLE);
    // `.cmd`/`.ps1` shims need a shell.
    let ext = program.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ext == "cmd" || ext == "bat" {
        cmd = std::process::Command::new("cmd.exe");
        cmd.arg("/k").arg(program).args(args).envs(env).current_dir(cwd).creation_flags(CREATE_NEW_CONSOLE);
    }
    cmd.spawn().map(|_| ()).map_err(|e| format!("could not start {}: {e}", program.display()))
}

/// Runs `program args` in a new Terminal window (a `.command` script Terminal opens).
#[cfg(not(windows))]
pub fn open_console(program: &Path, args: &[String], env: &BTreeMap<String, String>, cwd: &Path) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    fn quote(s: &str) -> String {
        format!("'{}'", s.replace('\'', "'\\''"))
    }

    let directory = tempfile::Builder::new().prefix("osiris-console-").tempdir().map_err(|e| e.to_string())?;
    let path = directory.path().join("Agent Sign In.command");
    let mut script = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o700)
        .open(&path)
        .map_err(|e| e.to_string())?;
    (|| -> std::io::Result<()> {
        writeln!(script, "#!/bin/zsh -l")?;
        writeln!(script, "trap '/bin/rm -f -- \"$0\"; /bin/rmdir -- \"${{0:h}}\"' EXIT")?;
        writeln!(script, "cd -- {} || exit", quote(&cwd.to_string_lossy()))?;
        for (key, value) in env {
            writeln!(script, "export -- {} || exit", quote(&format!("{key}={value}")))?;
        }
        write!(script, "{}", quote(&program.to_string_lossy()))?;
        for arg in args {
            write!(script, " {}", quote(arg))?;
        }
        writeln!(script)
    })().map_err(|e| e.to_string())?;
    drop(script);
    let status = std::process::Command::new("/usr/bin/open")
        .args(["-a", "Terminal"])
        .arg(&path)
        .status()
        .map_err(|e| format!("could not open Terminal: {e}"))?;
    if !status.success() {
        return Err(format!("could not open Terminal: {status}"));
    }
    let _ = directory.keep();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamed_replay_and_detached_layout() {
        let mut entry = Arc::new(AgentEntry::Agent { text: String::new() });
        let snapshot = entry.clone();
        let mut cursor = None;
        for (offset, chunk) in [(0, "a\u{1f600}"), (3, "abc"), (3, "new"), (6, "!")] {
            let layout = Arc::downgrade(&entry);
            let AgentEntry::Agent { text } = Arc::make_mut(&mut entry) else { unreachable!() };
            stream_append(&mut cursor, 0, text, offset, chunk);
            assert_ne!(layout.as_ptr(), Arc::as_ptr(&entry));
        }
        assert!(matches!(snapshot.as_ref(),AgentEntry::Agent{text} if text.is_empty()));
        assert!(matches!(entry.as_ref(),AgentEntry::Agent{text} if text=="a\u{1f600}new!"));
    }

    #[test]
    fn append_at_respects_utf16_offsets() {
        let mut s = String::from("Xin chào");
        append_at(&mut s, 8, " bạn");
        assert_eq!(s, "Xin chào bạn");
        // A resend from an earlier offset replaces the tail.
        append_at(&mut s, 3, "!");
        assert_eq!(s, "Xin!");
        // Astral characters count two units.
        let mut s = String::from("a😀");
        append_at(&mut s, 3, "b");
        assert_eq!(s, "a😀b");
        let mut s = String::new();
        append_at(&mut s, 0, "hello");
        assert_eq!(s, "hello");
    }

    /// Runs a real agent CLI end to end: `OSIRIS_AGENT_E2E=claude` (or `codex`, `gemini`, `grok`…)
    /// `cargo test --release -p osiris agent_e2e -- --ignored --nocapture`.
    /// Run with OSIRIS_AGENT_E2E=local-test to verify exact PNG bytes on both ACP turns.
    #[test]
    #[ignore = "starts a real agent CLI"]
    fn agent_image_e2e() {
        let provider = std::env::var("OSIRIS_AGENT_E2E").unwrap_or_else(|_| "local-test".into());
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().to_path_buf();
        std::fs::create_dir_all(dir.join(".data")).unwrap();
        // SAFETY: set before any thread of this test reads the environment.
        unsafe { std::env::set_var("OSIRIS_AGENT_DATA", dir.join(".data")) };
        if provider=="local-test"{
            let custom=dir.join(".data/agents/custom");
            std::fs::create_dir_all(&custom).unwrap();
            std::fs::write(custom.join("local-test.toml"),"name='Image Test'\ncommand='python'\nargs=['-u','fixture.py']\n").unwrap();
            std::fs::write(dir.join("fixture.py"),include_str!("fixture.py")).unwrap();
            std::fs::write(dir.join("expected.png"),include_bytes!("../../../../assets/osiris.png")).unwrap();
        }
        let notify: Notify = Arc::new(|| {});
        let hub = Arc::new(Hub::new(&dir, notify).unwrap());
        let t0 = std::time::Instant::now();
        while hub.store.lock().provider(&provider).is_none() && t0.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let p = hub.store.lock().provider(&provider).cloned().expect("provider listed");
        assert!(p.installed, "{provider} CLI not found");
        use base64::Engine;
        let image=ide_agent::AgentImage{
            data:base64::engine::general_purpose::STANDARD.encode(include_bytes!("../../../../assets/osiris.png")),
            mime_type:"image/png".into(),name:Some("sample.png".into()),inline_number:None
        };
        let local=provider=="local-test";
        hub.start(1,NewAgentTask{
            provider,
            prompt:AgentPrompt{
                text:"What is the dominant background color of this icon? Reply with one English word only. No tools.".into(),
                images:vec![image.clone()],..Default::default()
            },..Default::default()
        });
        let start=std::time::Instant::now();
        let id=loop{
            if let Some(r)=hub.store.lock().started.remove(&1){break r.expect("task started");}
            assert!(start.elapsed().as_secs()<60);
            std::thread::sleep(std::time::Duration::from_millis(100));
        };
        loop{
            std::thread::sleep(std::time::Duration::from_millis(150));
            let store=hub.store.lock();
            let task=store.task(&id).unwrap();
            assert!(start.elapsed().as_secs()<120,"timeout: {:?}",task.task.status);
            assert!(!matches!(task.task.status,ide_agent::AgentStatus::Failed|ide_agent::AgentStatus::Limited),"{:?}",task.task.error);
            if task.task.status==ide_agent::AgentStatus::Ready{
                let reply:String=task.entries.iter().filter_map(|e|if let AgentEntry::Agent{text}=e.as_ref(){Some(text.as_str())}else{None}).collect();
                eprintln!("Image reply: {reply}");
                if local{
                    assert_eq!(reply,"bytes-ok");
                    drop(store);
                    hub.prompt_media(&id,String::new(),vec![],vec![image.clone(),image],false);
                    loop{
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        assert!(start.elapsed().as_secs()<60);
                        let s=hub.store.lock();
                        let t=s.task(&id).unwrap();
                        if t.entries.iter().any(|e|matches!(e.as_ref(),AgentEntry::Agent{text} if text.contains("BYTES-OK"))){return}
                    }
                }
                assert!(["purple","violet","indigo"].iter().any(|color| reply.to_lowercase().contains(color)));
                break;
            }
        }
    }

    #[test]
    #[ignore = "starts a real agent CLI"]
    fn agent_models_e2e() {
        let provider = std::env::var("OSIRIS_AGENT_E2E").unwrap_or_else(|_| "claude".into());
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().to_path_buf();
        std::fs::create_dir_all(dir.join(".data")).unwrap();
        // SAFETY: set before any thread of this test reads the environment.
        unsafe { std::env::set_var("OSIRIS_AGENT_DATA", dir.join(".data")) };
        let notify: Notify = Arc::new(|| {});
        let hub = Arc::new(Hub::new(&dir, notify).unwrap());
        let t0 = std::time::Instant::now();
        while hub.store.lock().provider(&provider).is_none() && t0.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let p = hub.store.lock().provider(&provider).cloned().expect("provider listed");
        assert!(p.installed, "{provider} CLI not found");
        // Repeat with a warm catalog to exercise manual refresh.
        for _ in 0..2 {
            hub.load_models(&provider, true);
            assert!(hub.store.lock().models[&provider].loading);
            let t0 = std::time::Instant::now();
            while hub.store.lock().models[&provider].loading && t0.elapsed().as_secs() < 150 {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            let s = hub.store.lock();
            let st = &s.models[&provider];
            assert!(!st.loading && st.error.is_none(), "model lookup failed: {:?}", st.error);
            let p = s.provider(&provider).unwrap();
            let model = p.config.iter().find(|o| o.category.as_deref() == Some("model")).expect("a model option");
            let names: Vec<&str> = model.values.iter().map(|v| v.name.as_str()).collect();
            eprintln!("{} models: {names:?} (current {:?})", p.name, model.current);
            assert!(!names.is_empty());
        }
    }

    #[test]
    #[ignore]
    fn agent_e2e() {
        let provider = std::env::var("OSIRIS_AGENT_E2E").unwrap_or_else(|_| "local-test".into());
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().to_path_buf();
        std::fs::create_dir_all(dir.join(".data")).unwrap();
        // SAFETY: set before any thread of this test reads the environment.
        unsafe { std::env::set_var("OSIRIS_AGENT_DATA", dir.join(".data")) };
        std::fs::write(dir.join("notes.txt"), "the secret word is mango\n").unwrap();
        if provider == "local-test" {
            unsafe {std::env::set_var("USERPROFILE",dir.join(".data/home"));}
            let custom = dir.join(".data/agents/custom");
            std::fs::create_dir_all(&custom).unwrap();
            std::fs::write(
                custom.join("local-test.toml"),
                "name='Local Test'\ncommand='python'\nargs=['-u','fixture.py']\n",
            )
            .unwrap();
            std::fs::write(dir.join("fixture.py"), include_str!("fixture.py")).unwrap();
        }
        let notify: Notify = Arc::new(|| {});
        let hub = Arc::new(Hub::new(&dir, notify).unwrap());
        // Providers load in the background.
        let t0 = std::time::Instant::now();
        while hub.store.lock().providers.is_empty() && t0.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        hub.mgr.start_swarms();assert!(hub.mgr.swarm_available());
        let p = hub.store.lock().provider(&provider).cloned().expect("provider listed");
        eprintln!("{} installed={} program={} args={:?}", p.name, p.installed, p.program, p.args);
        assert!(p.installed, "{provider} CLI not found");
        let started = std::time::Instant::now();
        hub.start(
            1,
            NewAgentTask {
                prompt: AgentPrompt {
                    text: "Read notes.txt and answer with only the secret word, lowercase, nothing else.".into(),
                    ..Default::default()
                },
                provider: provider.clone(),
                ..Default::default()
            },
        );
        let id = loop {
            if let Some(r) = hub.store.lock().started.remove(&1) {
                break r.expect("task started");
            }
            assert!(started.elapsed().as_secs() < 60, "start timed out");
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        // Answer permission requests with their first (allow) option, like a user clicking Allow.
        let mut answered = std::collections::HashSet::new();
        loop {
            let (status, perms, err) = {
                let s = hub.store.lock();
                let t = s.task(&id).unwrap();
                let perms: Vec<(u32, String)> = t
                    .entries
                    .iter()
                    .filter_map(|e| match e.as_ref() {
                        AgentEntry::Permission { id, options, chosen: None, .. } => {
                            options.first().map(|o| (*id, o.id.clone()))
                        }
                        _ => None,
                    })
                    .collect();
                (t.task.status, perms, t.task.error.clone())
            };
            for (pid, opt) in perms {
                if answered.insert(pid) {
                    hub.respond(&id, pid, Some(opt));
                }
            }
            if matches!(
                status,
                ide_agent::AgentStatus::Ready | ide_agent::AgentStatus::Failed | ide_agent::AgentStatus::Limited
            ) {
                assert!(status == ide_agent::AgentStatus::Ready, "task ended {status:?}: {err:?}");
                break;
            }
            assert!(started.elapsed().as_secs() < 240, "agent timed out ({status:?})");
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let entries = hub.store.lock().task(&id).unwrap().entries.clone();
        let reply: String = entries
            .iter()
            .filter_map(|e| if let AgentEntry::Agent { text } = e.as_ref() { Some(text.as_str()) } else { None })
            .collect();
        eprintln!("reply after {:?}: {reply:?} ({} entries)", started.elapsed(), entries.len());
        for e in &entries {
            if let AgentEntry::Tool { title, status, .. } = e.as_ref() {
                eprintln!("  tool: {title} {status:?}");
            }
        }
        assert!(reply.to_lowercase().contains("mango"), "{reply}");
        // A follow-up turn in the same session.
        hub.prompt(&id, "Now answer with the same word in UPPERCASE only.".into(), Vec::new());
        let t1 = std::time::Instant::now();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let s = hub.store.lock();
            let t = s.task(&id).unwrap();
            let replies: Vec<&str> = t
                .entries
                .iter()
                .filter_map(|e| if let AgentEntry::Agent { text } = e.as_ref() { Some(text.as_str()) } else { None })
                .collect();
            if t.task.status == ide_agent::AgentStatus::Ready && replies.iter().any(|r| r.contains("MANGO")) {
                break;
            }
            assert!(t1.elapsed().as_secs() < 180, "follow-up timed out: {:?}", t.task.status);
        }
        eprintln!("follow-up in {:?}", t1.elapsed());
        if provider=="local-test"{
            for args in [vec!["init","-q"],vec!["add","notes.txt","fixture.py"],vec!["-c","user.name=Test","-c","user.email=test@example.org","commit","-qm","Initial"]]{
                assert!(std::process::Command::new("git").current_dir(&dir).args(args).status().unwrap().success());
            }
            let req=NewAgentTask{provider:provider.clone(),prompt:AgentPrompt{text:"Read notes.txt".into(),..Default::default()},..Default::default()};
            hub.compare(2,req.clone(),provider.clone(),vec![]);
            let start=std::time::Instant::now();
            loop{
                if let Some(r)=hub.store.lock().started.remove(&2){r.expect("batch");break;}
                assert!(start.elapsed().as_secs()<45);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            let wait=|n:usize|{
                let start=std::time::Instant::now();
                loop{
                    let ready=hub.store.lock().tasks.iter().filter(|t|t.task.status==ide_agent::AgentStatus::Ready).count();
                    if ready>=n{break}
                    assert!(start.elapsed().as_secs()<45,"expected {n} ready, got {ready}");
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            };
            wait(3);
            let mut auto=super::super::automations::blank(&dir,&provider);
            auto.name="Read notes".into();auto.prompt=req.prompt.clone();auto.trigger=ide_agent::AutomationTrigger::Manual;
            let auto=hub.autos.upsert(auto).unwrap();
            hub.run_automation(&auto.id);wait(4);
            hub.start(3,NewAgentTask{swarm:true,..req});wait(5);
            assert_eq!(hub.mgr.swarms().len(),1);
        }
        hub.mgr.shutdown();
        drop(hub);
    }

    #[test]
    fn pull_request_urls() {
        assert_eq!(web_url("git@github.com:acme/odoo.git").as_deref(), Some("https://github.com/acme/odoo"));
        assert_eq!(web_url("https://user@gitlab.com/acme/odoo.git").as_deref(), Some("https://gitlab.com/acme/odoo"));
        assert_eq!(web_url("ssh://git@git.example.org:2222/team/app.git").as_deref(), Some("https://git.example.org/team/app"));
        assert_eq!(web_url("C:/repos/local"), None);
        assert_eq!(compare_url("https://github.com/a/b", "main", "osiris/x"), "https://github.com/a/b/compare/main...osiris/x?expand=1");
        assert!(compare_url("https://gitlab.com/a/b", "main", "x").contains("/-/merge_requests/new?merge_request[source_branch]=x"));
    }

    /// Task management against a real ACP agent (a Python fixture): worktree task → Archive and
    /// Unarchive → Fork → Handoff to another agent → Merge into the project's branch (with the
    /// uncommitted edit committed) → an automation run → a swarm with a post from the user.
    /// `python app/tools/hidden_tests.py <test exe> agent_management_e2e --ignored`
    #[test]
    #[ignore = "starts Python agent processes and git"]
    fn agent_management_e2e() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("projet đa năng");
        std::fs::create_dir_all(dir.join(".data/agents/custom")).unwrap();
        // SAFETY: set before any thread of this test reads the environment.
        unsafe {
            std::env::set_var("OSIRIS_AGENT_DATA", dir.join(".data"));
            std::env::set_var("USERPROFILE", dir.join(".data/home"));
        }
        for name in ["local-test", "local-two"] {
            std::fs::write(
                dir.join(format!(".data/agents/custom/{name}.toml")),
                format!("name='{name}'\ncommand='python'\nargs=['-u','fixture.py']\n"),
            )
            .unwrap();
        }
        std::fs::write(dir.join("fixture.py"), include_str!("fixture.py")).unwrap();
        std::fs::write(dir.join("notes.txt"), "the secret word is mango\n").unwrap();
        std::fs::write(dir.join(".gitignore"), ".data/\n").unwrap();
        let git = |args: &[&str]| assert!(std::process::Command::new("git").current_dir(&dir).args(args).status().unwrap().success(), "{args:?}");
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "."]);
        git(&["-c", "user.name=T", "-c", "user.email=t@example.org", "commit", "-qm", "init"]);
        git(&["config", "user.name", "T"]);
        git(&["config", "user.email", "t@example.org"]);
        let hub = Arc::new(Hub::new(&dir, Arc::new(|| {})).unwrap());
        let t0 = std::time::Instant::now();
        while hub.store.lock().provider("local-two").is_none() && t0.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let status = |id: &str| hub.store.lock().task(id).map(|t| t.task.status);
        let wait_ready = |id: &str, what: &str| {
            let t = std::time::Instant::now();
            loop {
                let s = hub.store.lock().task(id).map(|t| (t.task.status, t.task.error.clone()));
                match s {
                    Some((ide_agent::AgentStatus::Ready, _)) => break,
                    Some((ide_agent::AgentStatus::Failed, e)) => panic!("{what} failed: {e:?}"),
                    _ => {}
                }
                assert!(t.elapsed().as_secs() < 60, "{what}: {s:?}");
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        };
        let started = |key: u64| {
            let t = std::time::Instant::now();
            loop {
                if let Some(r) = hub.store.lock().started.remove(&key) {
                    break r.expect("started");
                }
                assert!(t.elapsed().as_secs() < 60, "start {key} timed out");
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        };
        hub.start(
            1,
            NewAgentTask {
                prompt: AgentPrompt { text: "Read notes.txt".into(), ..Default::default() },
                provider: "local-test".into(),
                isolation: ide_agent::Isolation::Worktree,
                ..Default::default()
            },
        );
        let id = started(1);
        wait_ready(&id, "first turn");
        let task = hub.mgr.task_snapshot(&id).unwrap();
        assert_eq!(task.isolation, ide_agent::Isolation::Worktree);
        let branch = task.branch.clone().expect("worktree branch");
        // The "agent" leaves an uncommitted edit in its worktree.
        std::fs::write(task.cwd.0.join("result.txt"), "mango\n").unwrap();
        // Archive and back.
        hub.archive(&id, true);
        assert_eq!(status(&id), Some(ide_agent::AgentStatus::Archived));
        hub.archive(&id, false);
        assert_eq!(status(&id), Some(ide_agent::AgentStatus::Ready));
        // Fork: a new task with the conversation so far.
        hub.fork(2, &id);
        let fork = started(2);
        assert_ne!(fork, id);
        assert!(hub.mgr.task_snapshot(&fork).is_some());
        // Handoff: the next turn runs on the other agent, in the same task.
        hub.handoff(&id, "local-two", String::new());
        let t = std::time::Instant::now();
        while hub.mgr.task_snapshot(&id).unwrap().provider != "local-two" {
            assert!(t.elapsed().as_secs() < 30, "handoff didn't switch the agent");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        wait_ready(&id, "handoff turn");
        assert_eq!(hub.mgr.task_snapshot(&id).unwrap().previous_agents.len(), 1);
        // All changes, for one diff window.
        let (tx, rx) = std::sync::mpsc::channel();
        hub.all_changes(&id, tx);
        let (_, files) = rx.recv_timeout(std::time::Duration::from_secs(30)).unwrap().unwrap();
        assert!(files.iter().any(|f| f.path.ends_with("result.txt")), "{:?}", files.iter().map(|f| &f.path).collect::<Vec<_>>());
        // Merge: commits the edit on the branch, merges it into main.
        let msg = merge_task(&hub.mgr.task_snapshot(&id).unwrap(), &dir).unwrap();
        assert!(msg.starts_with("Merged"), "{msg}");
        assert_eq!(std::fs::read_to_string(dir.join("result.txt")).unwrap().trim_end(), "mango");
        assert!(merge_task(&hub.mgr.task_snapshot(&id).unwrap(), &dir).unwrap().starts_with("Nothing to merge"));
        let log = std::process::Command::new("git").current_dir(&dir).args(["log", "--oneline", "-3"]).output().unwrap();
        assert!(String::from_utf8_lossy(&log.stdout).contains(&branch), "merge commit names the branch");
        // A local task has no branch to merge.
        assert!(merge_task(&hub.mgr.task_snapshot(&fork).unwrap(), &dir).is_err() || hub.mgr.task_snapshot(&fork).unwrap().isolation == ide_agent::Isolation::Worktree);
        // Automations: Run Now starts a task linked to the automation.
        let mut auto = super::super::automations::blank(&dir, "local-test");
        auto.name = "Đọc ghi chú".into();
        auto.prompt.text = "Read notes.txt".into();
        auto.trigger = ide_agent::AutomationTrigger::Manual;
        let auto = hub.autos.upsert(auto).unwrap();
        hub.run_automation(&auto.id);
        let t = std::time::Instant::now();
        let run = loop {
            if let Some(task) = hub.autos.get(&auto.id).and_then(|a| a.last_task_id) {
                break task;
            }
            assert!(t.elapsed().as_secs() < 30, "automation didn't start");
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        wait_ready(&run, "automation run");
        let meta = hub.mgr.task_snapshot(&run).unwrap().automation.expect("automation provenance");
        assert_eq!(meta.automation_id, auto.id);
        // A scheduled one fires by itself (one-shot two seconds from now).
        let mut once = super::super::automations::blank(&dir, "local-test");
        once.name = "Once".into();
        once.prompt.text = "Read notes.txt".into();
        once.trigger = ide_agent::AutomationTrigger::OneShot { run_at_ms: super::super::automations::now_ms() + 2000.0 };
        let once = hub.autos.upsert(once).unwrap();
        hub.automations_changed();
        let t = std::time::Instant::now();
        while hub.autos.get(&once.id).and_then(|a| a.last_task_id).is_none() {
            assert!(t.elapsed().as_secs() < 30, "scheduled run didn't fire");
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(!hub.autos.get(&once.id).unwrap().enabled, "a one-shot ends after its run");
        // Swarm: the user posts on the board.
        hub.start(3, NewAgentTask { swarm: true, provider: "local-test".into(), prompt: AgentPrompt { text: "Read notes.txt".into(), ..Default::default() }, ..Default::default() });
        started(3);
        let swarm = hub.mgr.swarms().first().expect("swarm").id.clone();
        let seq = hub.mgr.swarm_user_post(&swarm, "Ưu tiên module HR trước nhé").unwrap();
        let board = hub.mgr.swarm(&swarm).unwrap();
        let post = board.posts.iter().find(|p| p.seq == seq).unwrap();
        assert_eq!(post.author, "you");
        assert!(post.text.starts_with("@coordinator "), "{}", post.text);
        assert!(hub.mgr.swarm_user_post(&swarm, "   ").is_err());
        hub.mgr.shutdown();
        drop(hub);
    }

    #[test]
    fn api_key_vars_cover_the_main_agents() {
        for id in ["claude", "codex", "gemini", "grok"] {
            assert!(api_key_var(id).is_some(), "{id}");
            assert!(api_key_url(id).is_some(), "{id}");
        }
        assert!(api_key_var("unknown").is_none());
    }
}
