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
}

impl TaskView {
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
            AgentEvent::Providers => return true,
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
    scheduled:Mutex<std::collections::BTreeMap<usize,(String,tokio::task::AbortHandle)>>,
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

static HUB: Mutex<Option<Arc<Hub>>> = Mutex::new(None);

/// The hub of `root`, created on first use.
pub fn hub(root: &Path, notify: &Notify) -> IdeResult<Arc<Hub>> {
    let mut slot = HUB.lock();
    if let Some(h) = slot.as_ref()
        && h.root == root
    {
        return Ok(h.clone());
    }
    if let Some(old) = slot.take() {
        old.cancel.cancel();
        old.mgr.shutdown();
    }
    let h = Arc::new(Hub::new(root, notify.clone())?);
    *slot = Some(h.clone());
    Ok(h)
}

/// The hub if one is running (never creates one).
pub fn existing() -> Option<Arc<Hub>> {
    HUB.lock().clone()
}

/// Stops the agents' processes (app exit).
pub fn shutdown() {
    if let Some(h) = HUB.lock().take() {
        h.cancel.cancel();
        h.mgr.shutdown();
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
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
        let key = project_key(root);
        let secrets = Arc::new(ide_ssh::secrets::SecretFile::new(data.join("agent-secrets.json")));
        let paths = AgentPaths {
            project_root: root.to_path_buf(),
            store_dir: data.join("agents").join(&key),
            worktrees_dir: home.clone().unwrap_or_else(|| data.clone()).join(".osiris").join("worktrees").join(&key),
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
        let store: Arc<Mutex<Store>> = Arc::default();
        let version = Arc::new(AtomicU64::new(1));
        let hub = Self {
            scheduled:Default::default(),signing: Default::default(),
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

    /// Starts a task; the result lands in `Store::started[key]`.
    pub fn scheduled(&self)->Vec<(usize,String)>{
        self.scheduled.lock().iter().map(|(i,(s,_))|(*i,s.clone())).collect()
    }
    pub fn unschedule(&self,i:usize){
        if let Some((_,h))=self.scheduled.lock().remove(&i){h.abort();}
    }
    pub fn schedule(self:&Arc<Self>,minutes:u64,req:NewAgentTask){self.schedule_job(minutes,false,req)}
    pub fn schedule_job(self:&Arc<Self>,minutes:u64,repeat:bool,req:NewAgentTask){
        static NEXT:std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(1);
        let id=NEXT.fetch_add(1,Ordering::Relaxed);
        let label=format!("{} · {}",req.provider,req.prompt.text.chars().take(42).collect::<String>());
        let label=if repeat{format!("Every {minutes} min - {label}")}else{label};
        let weak=Arc::downgrade(self);
        let job=self.rt.spawn(async move{
            // A repeating job skips a tick while its previous run is still working, so a slow
            // run does not pile up CLI processes and worktrees.
            let mut last:Option<String>=None;
            loop{tokio::time::sleep(std::time::Duration::from_secs(minutes*60)).await;
            // Only the manager and store are held across the await, never the Hub itself.
            let Some((mgr,store,live))=weak.upgrade().map(|me|{
                let live=me.scheduled.lock().contains_key(&id)&&!me.cancel.is_cancelled();
                if live&&!repeat{me.scheduled.lock().remove(&id);}
                (me.mgr.clone(),me.store.clone(),live)
            }) else{return};
            if !live{return}
            let busy=last.as_deref().and_then(|t|mgr.task_snapshot(t)).is_some_and(|t|matches!(t.status,
                ide_agent::AgentStatus::Starting|ide_agent::AgentStatus::Running|ide_agent::AgentStatus::NeedsInput));
            if !busy{
                match mgr.create(req.clone()).await{
                    Ok(t)=>last=Some(t.id),
                    Err(e)=>store.lock().messages.push(e.to_string()),
                }
                if let Some(me)=weak.upgrade(){me.wake();}
            }
            if !repeat{return}}
        });
        self.scheduled.lock().insert(id,(label,job.abort_handle()));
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
        let me = self.clone();
        let id = id.to_string();
        self.rt.spawn(async move {
            let prompt =
                AgentPrompt { text, files: files.into_iter().map(ide_core::IpcPath).collect(), ..Default::default() };
            if let Err(e) = me.mgr.prompt(&id, prompt, false).await {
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
    use std::os::windows::process::CommandExt;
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
    if let Some(job) = ide_core::process::Job::for_child(&child) {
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
pub fn open_console(program: &Path, args: &[String], env: &BTreeMap<String, String>, cwd: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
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
        hub.schedule(5,NewAgentTask::default());
        let jobs=hub.scheduled();assert_eq!(jobs.len(),1);
        hub.unschedule(jobs[0].0);assert!(hub.scheduled().is_empty());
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
            hub.schedule(0,req.clone());wait(4);
            hub.start(3,NewAgentTask{swarm:true,..req});wait(5);
            assert_eq!(hub.mgr.swarms().len(),1);
        }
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
