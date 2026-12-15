//! Running plugin code: one wasmtime engine, created on first use (never at start-up
//! unless an enabled plugin asks to start then), and one thread per running plugin
//! owning its sandboxed `Runtime`. What the code asks of the IDE goes through
//! [`PluginApi`] (`ide_plugin::HostApi`); what it changes in the UI (notifications,
//! status bar items, edits, the clipboard) is queued as an [`Event`] for the UI thread,
//! which picks the events up after the `notify` wake-up.
//!
//! Supported: commands, activation, notifications (with command actions), status bar
//! items, the focused editor's text and selection (read) and versioned edits (write),
//! the clipboard (write), opening URLs and locations, plugin storage, the plugin's
//! own data directory, and files under the project that the sandbox grants. The rest
//! of the API (views, terminals, processes, network, VCS, databases, …) answers
//! "not available in Osiris".

use super::{Installed, Plugins, compat};
use ide_core::CancellationToken;
use ide_extension::Capability;
use ide_plugin::{
    CommitDraft, EventKind, HostError, HttpRequest, HttpResponse, HttpStreamHead, Invocation, NotificationLevel,
    PluginEngine, ProcessChunk, ProcessCommand, ProcessOutput, Prompt, RepositoryStatus, Runtime, RuntimeSetup,
    ServiceLog, SettingsTarget, StatusItem,
};
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// Something a plugin changed that the UI shows.
#[derive(Clone, Debug)]
pub enum Event {
    Notice {
        plugin: String,
        level: NotificationLevel,
        title: String,
        body: String,
        actions: Vec<(String, String)>,
    },
    Status {
        plugin: String,
        id: String,
        item: Option<StatusItem>,
    },
    Edits {
        path: PathBuf,
        version: u64,
        edits: Vec<ide_core::TextEdit>,
    },
    Clipboard(String),
    OpenUrl(String),
    OpenLocation {
        path: PathBuf,
        line: u32,
        column: u32,
    },
    /// A command finished (`Err`: the plugin failed or refused).
    Done {
        plugin: String,
        command: String,
        result: Result<Option<String>, String>,
    },
    /// The plugin's code could not start.
    Failed {
        plugin: String,
        error: String,
    },
}

/// The focused document when a command was run.
#[derive(Clone, Debug, Default)]
pub struct DocSnapshot {
    pub path: PathBuf,
    pub version: u64,
    pub text: String,
}

#[derive(Default)]
struct Shared {
    events: Mutex<Vec<Event>>,
    notify: Mutex<Option<Notify>>,
}

impl Shared {
    fn push(&self, e: Event) {
        self.events.lock().push(e);
        if let Some(n) = self.notify.lock().clone() {
            n();
        }
    }
}

type Job = Box<dyn FnOnce(&mut Runtime) + Send>;

struct Running {
    tx: mpsc::Sender<Job>,
    api: Arc<PluginApi>,
}

/// The plugin code host of one plugins directory.
pub struct Host {
    plugins: Plugins,
    shared: Arc<Shared>,
    engine: OnceLock<Result<PluginEngine, String>>,
    running: Mutex<HashMap<String, Running>>,
}

static HOST: OnceLock<Host> = OnceLock::new();

/// The host of the default plugins directory (cheap: no engine until code runs).
pub fn host() -> Option<&'static Host> {
    if let Some(h) = HOST.get() {
        return Some(h);
    }
    let dir = super::default_dir()?;
    Some(HOST.get_or_init(|| Host::new(Plugins::new(dir))))
}

/// Whether the engine exists (for tests and the memory report).
pub fn initialized() -> bool {
    HOST.get().is_some()
}
pub fn engine_started() -> bool {
    HOST.get().is_some_and(|h| h.engine.get().is_some())
}

impl Host {
    pub fn new(plugins: Plugins) -> Self {
        Self { plugins, shared: Arc::default(), engine: OnceLock::new(), running: Mutex::new(HashMap::new()) }
    }

    pub fn set_notify(&self, n: Notify) {
        *self.shared.notify.lock() = Some(n);
    }

    /// Events since the last call.
    pub fn take_events(&self) -> Vec<Event> {
        std::mem::take(&mut *self.shared.events.lock())
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.running.lock().contains_key(id)
    }

    fn engine(&self) -> Result<&PluginEngine, String> {
        self.engine.get_or_init(PluginEngine::new).as_ref().map_err(Clone::clone)
    }

    /// Compiles the plugin's component (renamed for Osiris' runtime, cached on disk),
    /// instantiates and activates it. Runs on the plugin's own thread.
    fn start_runtime(&self, p: &Installed, granted: Vec<Capability>, api: Arc<PluginApi>) -> Result<Runtime, String> {
        let wasm = p.manifest.wasm.as_ref().ok_or("the plugin has no code")?;
        ide_extension::check_relative(wasm, "wasm")?;
        let hash = std::fs::read_to_string(p.dir.join(super::trust::HASH_FILE)).map_err(|e| e.to_string())?;
        if !super::trust::digest_candidates(&p.dir)
            .map_err(|e| e.to_string())?
            .iter()
            .any(|(digest, files)| digest == &hash && files.contains(wasm))
        {
            return Err("Plugin files changed after installation. Reinstall the package.".into());
        }
        let bytes = std::fs::read(p.dir.join(wasm)).map_err(|e| format!("{}: {e}", wasm.display()))?;
        let converted = compat::osiris_component(&bytes)?;
        let cache = self.plugins.dir.join(".cache");
        std::fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
        let src = cache.join(format!("{}.wasm", blake3::hash(&converted).to_hex()));
        if std::fs::read(&src).ok().as_deref() != Some(converted.as_slice()) {
            std::fs::write(&src, &converted).map_err(|e| e.to_string())?;
        }
        let engine = self.engine()?;
        let component = engine.compile_cached(&src, &cache)?;
        engine.check_component(&component)?;
        let setup = RuntimeSetup {
            plugin_id: p.manifest.id.clone(),
            version: p.manifest.version.clone(),
            granted,
            subject: ide_extension::ledger::Subject::Installed(p.manifest.id.clone()),
            host: api,
            limits: ide_plugin::Limits::default(),
        };
        let mut rt = Runtime::instantiate(engine, &component, setup)?;
        rt.activate().map_err(|e| format!("activation failed: {e}"))?;
        Ok(rt)
    }

    /// The plugin's job queue, starting its thread (and the engine) when needed.
    fn ensure(&'static self, p: &Installed) -> Result<(mpsc::Sender<Job>, Arc<PluginApi>), String> {
        let id = p.manifest.id.clone();
        let mut running = self.running.lock();
        if let Some(r) = running.get(&id) {
            return Ok((r.tx.clone(), r.api.clone()));
        }
        if !p.runnable() {
            return Err(format!(
                "{} is {}",
                p.manifest.name,
                if p.needs_consent { "waiting for your permission" } else { "disabled" }
            ));
        }
        let granted = self
            .plugins
            .granted(&p.manifest, &p.dir)
            .ok_or_else(|| format!("{} needs your permission", p.manifest.name))?;
        let api = Arc::new(PluginApi::new(p, &self.plugins.dir, granted.clone(), self.shared.clone()));
        let (tx, rx) = mpsc::channel::<Job>();
        let plugin = p.clone();
        let thread_api = api.clone();
        let instance = api.clone();
        std::thread::Builder::new()
            .name(format!("plugin:{id}"))
            .spawn(move || {
                let id = plugin.manifest.id.clone();
                let mut rt = match self.start_runtime(&plugin, granted, thread_api) {
                    Ok(rt) => rt,
                    Err(error) => {
                        self.running.lock().retain(|_, r| !Arc::ptr_eq(&r.api, &instance));
                        self.shared.push(Event::Failed { plugin: id, error });
                        return;
                    }
                };
                while let Ok(job) = rx.recv() {
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(&mut rt))).is_err() {
                        break;
                    }
                }
                rt.deactivate();
                self.running.lock().retain(|_, r| !Arc::ptr_eq(&r.api, &instance));
            })
            .map_err(|e| e.to_string())?;
        running.insert(id, Running { tx: tx.clone(), api: api.clone() });
        Ok((tx, api))
    }

    /// Starts a plugin's code (activation `on-startup-finished`).
    pub fn start(&'static self, p: &Installed) -> Result<(), String> {
        self.ensure(p).map(|_| ())
    }

    /// Runs `command` of plugin `p` on its thread; the outcome arrives as [`Event::Done`].
    pub fn run_command(
        &'static self,
        p: &Installed,
        command: &str,
        invocation: Invocation,
        doc: Option<DocSnapshot>,
    ) -> Result<(), String> {
        let (tx, api) = self.ensure(p)?;
        let (plugin, command) = (p.manifest.id.clone(), command.to_owned());
        let shared = self.shared.clone();
        let root = invocation.workspace_root.clone();
        let job: Job = Box::new(move |rt| {
            *api.ctx.lock() = Ctx { doc, root };
            let result = rt.run_command(&command, None, invocation).map_err(|e| e.to_string());
            shared.push(Event::Done { plugin, command, result });
        });
        tx.send(job).map_err(|_| "the plugin stopped".to_owned())
    }

    /// Stops a plugin's code (disabled, uninstalled, updated).
    pub fn stop(&self, id: &str) {
        // Dropping the sender ends the thread after its current job.
        self.running.lock().remove(id);
    }
}

#[derive(Default)]
struct Ctx {
    doc: Option<DocSnapshot>,
    root: Option<PathBuf>,
}

/// What one plugin's code may ask of Osiris.
pub struct PluginApi {
    plugin: String,
    commands: Vec<String>,
    install_dir: PathBuf,
    data_dir: PathBuf,
    shared: Arc<Shared>,
    ctx: Mutex<Ctx>,
    storage: Mutex<Option<BTreeMap<String, String>>>,
    tasks: Mutex<HashMap<u64, CancellationToken>>,
    next_task: std::sync::atomic::AtomicU64,
}

fn unsupported(what: &str) -> HostError {
    HostError::Failed(format!("{} is not available in Osiris", what.replace('_', " ")))
}

impl PluginApi {
    fn new(p: &Installed, plugins: &Path, _granted: Vec<Capability>, shared: Arc<Shared>) -> Self {
        Self {
            plugin: p.manifest.id.clone(),
            commands: super::commands_of(&p.manifest).into_iter().map(|c| c.id).collect(),
            install_dir: p.dir.clone(),
            data_dir: plugins.join(".data").join(&p.manifest.id),
            shared,
            ctx: Mutex::default(),
            storage: Mutex::new(None),
            tasks: Mutex::default(),
            next_task: std::sync::atomic::AtomicU64::new(1),
        }
    }

    fn storage_file(&self) -> PathBuf {
        self.data_dir.join("storage.json")
    }

    fn with_storage<T>(&self, f: impl FnOnce(&mut BTreeMap<String, String>) -> T) -> T {
        let mut s = self.storage.lock();
        let map = s.get_or_insert_with(|| {
            std::fs::read_to_string(self.storage_file())
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default()
        });
        f(map)
    }

    fn snapshot(&self, path: &Path) -> Option<DocSnapshot> {
        self.ctx.lock().doc.clone().filter(|d| d.path == path)
    }
}

impl ide_plugin::HostApi for PluginApi {
    fn notify(
        &self,
        _client: Option<&str>,
        level: NotificationLevel,
        title: String,
        body: String,
        actions: Vec<ide_plugin::NotificationAction>,
    ) -> Result<(), HostError> {
        let actions =
            actions.into_iter().filter(|a| self.commands.contains(&a.command)).map(|a| (a.label, a.command)).collect();
        self.shared.push(Event::Notice { plugin: self.plugin.clone(), level, title, body, actions });
        Ok(())
    }
    fn notify_project(
        &self,
        _root: &Path,
        level: NotificationLevel,
        title: String,
        body: String,
        actions: Vec<ide_plugin::NotificationAction>,
    ) -> Result<(), HostError> {
        self.notify(None, level, title, body, actions)
    }
    fn copy_to_clipboard(&self, _client: Option<&str>, text: String) -> Result<(), HostError> {
        self.shared.push(Event::Clipboard(text));
        Ok(())
    }
    fn open_url(&self, _client: Option<&str>, url: String) -> Result<(), HostError> {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err(HostError::Invalid("only http(s) URLs can be opened".into()));
        }
        self.shared.push(Event::OpenUrl(url));
        Ok(())
    }
    fn open_location(&self, _client: Option<&str>, path: &Path, line: u32, column: u32) -> Result<(), HostError> {
        self.shared.push(Event::OpenLocation { path: path.to_path_buf(), line, column });
        Ok(())
    }
    fn owns_command(&self, id: &str) -> bool {
        self.commands.iter().any(|c| c == id)
    }
    fn output_write(&self, _channel: &str, _text: Option<&str>) -> Result<(), HostError> {
        Ok(())
    }
    fn output_reveal(&self, _client: &str, _channel: &str) -> Result<(), HostError> {
        Ok(())
    }
    fn require_api(&self, _what: &str, _minor: u64) -> Result<(), HostError> {
        Ok(())
    }
    fn status_item(&self, id: &str, item: Option<StatusItem>) {
        self.shared.push(Event::Status { plugin: self.plugin.clone(), id: id.to_owned(), item });
    }
    fn check_status_menu(&self, menu: &[ide_plugin::StatusMenuEntry]) -> Result<(), HostError> {
        let _ = menu;
        Ok(())
    }
    fn window_status_item(&self, _client: &str, id: &str, item: Option<StatusItem>) -> Result<(), HostError> {
        self.status_item(id, item);
        Ok(())
    }
    fn console_rules(&self, _rules: Vec<ide_plugin::ConsoleRule>) -> Result<(), HostError> {
        Ok(())
    }
    fn set_context(&self, _client: Option<&str>, _key: &str, _value: Option<String>) -> Result<(), HostError> {
        Ok(())
    }
    fn projects(&self) -> Vec<PathBuf> {
        self.ctx.lock().root.clone().into_iter().collect()
    }
    fn member_roots(&self, _root: &Path) -> Vec<PathBuf> {
        Vec::new()
    }
    fn buffer_text(&self, path: &Path) -> Option<String> {
        self.snapshot(path).map(|d| d.text)
    }
    fn document(&self, path: &Path) -> Option<(u64, String)> {
        self.snapshot(path).map(|d| (d.version, d.text))
    }
    fn apply_edits(
        &self,
        _client: Option<&str>,
        path: &Path,
        version: u64,
        edits: Vec<ide_core::TextEdit>,
    ) -> Result<u64, HostError> {
        let mut ctx = self.ctx.lock();
        let Some(doc) = ctx.doc.as_mut().filter(|d| d.path == path) else {
            return Err(HostError::NotFound(format!("{} is not the focused editor", path.display())));
        };
        if doc.version != version {
            return Err(HostError::Stale);
        }
        doc.text = apply_to_text(&doc.text, &edits);
        doc.version += 1;
        self.shared.push(Event::Edits { path: path.to_path_buf(), version, edits });
        Ok(doc.version)
    }
    fn storage_get(&self, key: &str) -> Result<Option<String>, HostError> {
        Ok(self.with_storage(|s| s.get(key).cloned()))
    }
    fn storage_set(&self, key: &str, value: Option<String>) -> Result<(), HostError> {
        let json = self.with_storage(|s| {
            match value {
                Some(v) => s.insert(key.to_owned(), v),
                None => s.remove(key),
            };
            serde_json::to_vec(s)
        });
        let json = json.map_err(|e| HostError::Failed(e.to_string()))?;
        std::fs::create_dir_all(&self.data_dir).map_err(|e| HostError::Failed(e.to_string()))?;
        std::fs::write(self.storage_file(), json).map_err(|e| HostError::Failed(e.to_string()))
    }
    fn storage_keys(&self, prefix: &str) -> Result<Vec<String>, HostError> {
        Ok(self.with_storage(|s| s.keys().filter(|k| k.starts_with(prefix)).cloned().collect()))
    }
    fn net_ask(
        &self,
        _subject: &ide_extension::ledger::Subject,
        _client: Option<&str>,
        _host: &str,
        _cancel: &CancellationToken,
    ) -> Result<Option<bool>, HostError> {
        Ok(Some(false))
    }
    fn secret_is_set(&self, _name: &str) -> bool {
        false
    }
    fn subscribe(&self, _kind: EventKind) {}
    fn subscribe_paths_with_options(
        &self,
        _kind: &str,
        _globs: Vec<String>,
        _debounce_ms: Option<u32>,
    ) -> Result<(), HostError> {
        Ok(())
    }
    fn unsubscribe(&self, _kind: &str) {}
    fn task_begin(&self, _client: Option<&str>, _title: String, _cancellable: bool, cancel: CancellationToken) -> u64 {
        let id = self.next_task.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.tasks.lock().insert(id, cancel);
        id
    }
    fn task_report(&self, _id: u64, _done: u32, _total: Option<u32>, _message: Option<String>) {}
    fn task_cancelled(&self, id: u64) -> bool {
        self.tasks.lock().get(&id).is_some_and(|c| c.is_cancelled())
    }
    fn task_end(&self, id: u64) {
        self.tasks.lock().remove(&id);
    }
    fn refresh_view(&self, _view: &str) {}
    fn extension_contributions(&self, _point: &str) -> Result<Vec<(String, String)>, HostError> {
        Ok(Vec::new())
    }
    fn mcp_stdio_command(&self, _client: &str) -> Option<Vec<String>> {
        None
    }
    fn open_editors(&self, _client: &str) -> Result<Vec<ide_plugin::OpenEditor>, HostError> {
        Ok(self
            .ctx
            .lock()
            .doc
            .iter()
            .map(|d| ide_plugin::OpenEditor {
                path: d.path.to_string_lossy().into_owned(),
                language: String::new(),
                dirty: false,
                active: true,
            })
            .collect())
    }
    fn editor_open(
        &self,
        _client: &str,
        path: &Path,
        selection: Option<ide_core::Range>,
        _as_text: bool,
    ) -> Result<(), HostError> {
        let (line, column) = selection.map(|r| (r.start.line, r.start.col)).unwrap_or((0, 0));
        self.open_location(None, path, line, column)
    }
    fn locale(&self) -> String {
        "en".into()
    }
    fn setting(&self, _root: Option<&Path>, _key: &str) -> Option<String> {
        None
    }
    fn read_text_file(&self, real: &Path, max: usize) -> Result<String, HostError> {
        let meta = std::fs::metadata(real).map_err(|e| HostError::NotFound(e.to_string()))?;
        if meta.len() as usize > max {
            return Err(HostError::Invalid(format!("larger than {max} bytes")));
        }
        std::fs::read_to_string(real).map_err(|e| HostError::Failed(e.to_string()))
    }
    fn plugin_dir(&self) -> Result<PathBuf, HostError> {
        std::fs::create_dir_all(&self.data_dir).map_err(|e| HostError::Failed(e.to_string()))?;
        Ok(self.data_dir.clone())
    }
    fn install_dir(&self) -> Result<PathBuf, HostError> {
        Ok(self.install_dir.clone())
    }
    fn write_text_file(&self, real: &Path, text: &str) -> Result<(), HostError> {
        std::fs::write(real, text).map_err(|e| HostError::Failed(e.to_string()))
    }
    fn write_bytes_file(&self, real: &Path, bytes: &[u8]) -> Result<(), HostError> {
        std::fs::write(real, bytes).map_err(|e| HostError::Failed(e.to_string()))
    }

    // Not available in Osiris.
    fn database_upsert(&self, _root: &Path, _source: ide_plugin::PluginDataSource) -> Result<(), HostError> {
        Err(unsupported("database_upsert"))
    }
    fn database_remove(&self, _root: &Path, _id: &str) -> Result<(), HostError> {
        Err(unsupported("database_remove"))
    }
    fn database_sources(&self, _root: &Path) -> Result<Vec<String>, HostError> {
        Err(unsupported("database_sources"))
    }
    fn database_credential(&self, _root: &Path, _id: &str, _password: String) -> Result<(), HostError> {
        Err(unsupported("database_credential"))
    }
    fn database_connect(
        &self,
        _root: &Path,
        _client: &str,
        _id: &str,
        _cancel: &CancellationToken,
        _timeout: Duration,
    ) -> Result<(), HostError> {
        Err(unsupported("database_connect"))
    }
    fn lsp_request(
        &self,
        _root: &Path,
        _server: &str,
        _method: &str,
        _params: Option<String>,
        _notify: bool,
        _cancel: &CancellationToken,
        _timeout: Duration,
    ) -> Result<String, HostError> {
        Err(unsupported("lsp_request"))
    }
    fn build_dependencies(
        &self,
        _root: &Path,
        _module: Option<&str>,
    ) -> Result<Vec<ide_plugin::DependencyNode>, HostError> {
        Err(unsupported("build_dependencies"))
    }
    fn build_sdks(&self, _root: &Path, _kind: Option<&str>) -> Result<Vec<ide_plugin::SdkInfo>, HostError> {
        Err(unsupported("build_sdks"))
    }
    fn build_artifacts(&self, _root: &Path) -> Result<Vec<ide_plugin::ArtifactInfo>, HostError> {
        Err(unsupported("build_artifacts"))
    }
    fn register_run_target(
        &self,
        _root: &Path,
        _target: ide_plugin::PluginRunTarget,
        _generation: Option<u64>,
    ) -> Result<(), HostError> {
        Err(unsupported("register_run_target"))
    }
    fn unregister_run_target(&self, _root: &Path, _id: &str) {}
    fn start_run(
        &self,
        _client: &str,
        _config: &str,
        _args: Vec<String>,
        _options: ide_plugin::PluginRunStartOptions,
        _cancel: &CancellationToken,
        _timeout: Duration,
    ) -> Result<String, HostError> {
        Err(unsupported("start_run"))
    }
    fn open_terminal_session(
        &self,
        _client: &str,
        _key: String,
        _title: String,
        _cmd: ProcessCommand,
        _cwd: Option<String>,
        _cancel: &CancellationToken,
        _timeout: Duration,
    ) -> Result<String, HostError> {
        Err(unsupported("open_terminal_session"))
    }
    fn write_terminal(
        &self,
        _client: &str,
        _key: &str,
        _text: String,
        _cancel: &CancellationToken,
        _timeout: Duration,
    ) -> Result<(), HostError> {
        Err(unsupported("write_terminal"))
    }
    fn open_content_tab(
        &self,
        _client: &str,
        _tab: ide_plugin::ContentTab,
        _cancel: &CancellationToken,
        _timeout: Duration,
    ) -> Result<(), HostError> {
        Err(unsupported("open_content_tab"))
    }
    fn open_diff(
        &self,
        _client: &str,
        _diff: ide_plugin::FileDiff,
        _file_name: Option<String>,
    ) -> Result<(), HostError> {
        Err(unsupported("open_diff"))
    }
    fn reply_content_tab(
        &self,
        _client: &str,
        _request: &str,
        _reply: ide_plugin::ContentTabReply,
    ) -> Result<(), HostError> {
        Err(unsupported("reply_content_tab"))
    }
    fn editor_ranges(
        &self,
        _client: &str,
        _path: &Path,
        _ranges: Vec<ide_core::Range>,
        _reveal: bool,
    ) -> Result<(), HostError> {
        Err(unsupported("editor_ranges"))
    }
    fn search_text(
        &self,
        _client: Option<&str>,
        _root: &Path,
        _query: ide_plugin::TextQuery,
        _limit: u32,
        _cancel: &CancellationToken,
        _deadline: Instant,
    ) -> Result<ide_plugin::TextSearch, HostError> {
        Err(unsupported("search_text"))
    }
    fn problems(&self, _client: &str, _path: Option<&Path>) -> Result<Vec<ide_plugin::FileProblems>, HostError> {
        Err(unsupported("problems"))
    }
    fn decorations(
        &self,
        _path: Option<&Path>,
        _set: &str,
        _items: Vec<ide_plugin::Decoration>,
    ) -> Result<(), HostError> {
        Err(unsupported("decorations"))
    }
    fn file_decorations(
        &self,
        _path: Option<&Path>,
        _set: &str,
        _item: Option<ide_plugin::FileDecoration>,
    ) -> Result<(), HostError> {
        Err(unsupported("file_decorations"))
    }
    fn file_icon_decorations(&self, _set: &str, _items: Vec<(PathBuf, String)>) -> Result<(), HostError> {
        Err(unsupported("file_icon_decorations"))
    }
    fn fork_agent_session(
        &self,
        _client: &str,
        _agent: &str,
        _session_id: &str,
        _cwd: &Path,
    ) -> Result<String, HostError> {
        Err(unsupported("fork_agent_session"))
    }
    fn start_agent_task(
        &self,
        _client: &str,
        _provider: &str,
        _prompt: &str,
        _fork: Option<(&str, &Path)>,
    ) -> Result<String, HostError> {
        Err(unsupported("start_agent_task"))
    }
    fn vcs_log(
        &self,
        _root: &Path,
        _path: Option<&str>,
        _limit: u32,
        _cancel: &CancellationToken,
    ) -> Result<Vec<ide_plugin::CommitInfo>, HostError> {
        Err(unsupported("vcs_log"))
    }
    fn vcs_blame(
        &self,
        _client: Option<&str>,
        _root: &Path,
        _path: &str,
    ) -> Result<Vec<ide_plugin::BlameLine>, HostError> {
        Err(unsupported("vcs_blame"))
    }
    fn vcs_diff(
        &self,
        _root: &Path,
        _path: Option<&str>,
        _against: Option<&str>,
        _cancel: &CancellationToken,
    ) -> Result<Option<String>, HostError> {
        Err(unsupported("vcs_diff"))
    }
    fn read_clipboard(
        &self,
        _client: &str,
        _cancel: &CancellationToken,
    ) -> Result<ide_plugin::ClipboardContent, HostError> {
        Err(unsupported("read_clipboard"))
    }
    fn open_project(&self, _client: Option<&str>, _path: String, _new_window: bool) -> Result<(), HostError> {
        Err(unsupported("open_project"))
    }
    fn ask(
        &self,
        _client: Option<&str>,
        _prompt: Prompt,
        _cancel: &CancellationToken,
    ) -> Result<Option<Vec<String>>, HostError> {
        Err(unsupported("ask"))
    }
    fn reveal_view(&self, _client: Option<&str>, _view: &str, _allow_dialogs: bool) -> Result<(), HostError> {
        Err(unsupported("reveal_view"))
    }
    fn set_view_badge(&self, _client: Option<&str>, _view: &str, _badge: Option<String>) -> Result<(), HostError> {
        Err(unsupported("set_view_badge"))
    }
    fn open_settings(&self, _client: Option<&str>, _target: SettingsTarget) -> Result<(), HostError> {
        Err(unsupported("open_settings"))
    }
    fn execute_command(
        &self,
        _invocation: &Invocation,
        _id: &str,
        _arg: Option<String>,
        _cancel: &CancellationToken,
        _timeout: Duration,
    ) -> Result<Option<String>, HostError> {
        Err(unsupported("execute_command"))
    }
    fn symbols(
        &self,
        _root: &Path,
        _query: &str,
        _limit: usize,
        _cancel: &CancellationToken,
        _deadline: Instant,
    ) -> Result<Vec<ide_plugin::SymbolInfo>, HostError> {
        Err(unsupported("symbols"))
    }
    fn vcs_status(&self, _root: &Path) -> Result<Option<RepositoryStatus>, HostError> {
        Err(unsupported("vcs_status"))
    }
    fn vcs_remotes(&self, _root: &Path) -> Result<Vec<(String, String)>, HostError> {
        Err(unsupported("vcs_remotes"))
    }
    fn vcs_roots(&self, _root: &Path) -> Result<Vec<String>, HostError> {
        Err(unsupported("vcs_roots"))
    }
    fn vcs_repository_at(&self, _root: &Path, _path: &str) -> Result<Option<ide_plugin::RepositoryInfo>, HostError> {
        Err(unsupported("vcs_repository_at"))
    }
    fn vcs_fetch(&self, _root: &Path, _cancel: &CancellationToken) -> Result<(), HostError> {
        Err(unsupported("vcs_fetch"))
    }
    fn pending_commit(
        &self,
        _client: Option<&str>,
        _cancel: &CancellationToken,
    ) -> Result<Option<CommitDraft>, HostError> {
        Err(unsupported("pending_commit"))
    }
    fn set_commit_message(&self, _client: Option<&str>, _revision: u64, _message: String) -> Result<(), HostError> {
        Err(unsupported("set_commit_message"))
    }
    fn find_files(
        &self,
        _root: &Path,
        _glob: &str,
        _limit: usize,
        _cancel: &CancellationToken,
        _deadline: Instant,
    ) -> Result<Vec<String>, HostError> {
        Err(unsupported("find_files"))
    }
    fn publish_diagnostics(&self, _path: &Path, _items: Vec<ide_core::Diagnostic>) -> Result<(), HostError> {
        Err(unsupported("publish_diagnostics"))
    }
    fn fetch(&self, _request: HttpRequest, _cancel: &CancellationToken) -> Result<HttpResponse, HostError> {
        Err(unsupported("fetch"))
    }
    fn fetch_stream(&self, _request: HttpRequest, _cancel: &CancellationToken) -> Result<HttpStreamHead, HostError> {
        Err(unsupported("fetch_stream"))
    }
    fn http_stream_read(
        &self,
        _id: u64,
        _max: usize,
        _timeout: Duration,
        _cancel: &CancellationToken,
    ) -> Result<(Vec<u8>, bool), HostError> {
        Err(unsupported("http_stream_read"))
    }
    fn http_stream_close(&self, _id: u64) {}
    fn websocket_connect(
        &self,
        _root: &Path,
        _request: ide_plugin::WebSocketRequest,
        _timeout: Duration,
    ) -> Result<u64, HostError> {
        Err(unsupported("websocket_connect"))
    }
    fn websocket_send(&self, _connection: u64, _bytes: Vec<u8>) -> Result<(), HostError> {
        Err(unsupported("websocket_send"))
    }
    fn websocket_drain(&self, _connection: u64, _limit: usize) -> Result<ide_plugin::WebSocketBatch, HostError> {
        Err(unsupported("websocket_drain"))
    }
    fn websocket_close(&self, _connection: u64) {}
    fn secret_set(&self, _name: &str, _value: Option<&str>) -> Result<(), HostError> {
        Err(unsupported("secret_set"))
    }
    fn begin_loopback(&self, _client: &str, _path: &str) -> Result<(u64, String), HostError> {
        Err(unsupported("begin_loopback"))
    }
    fn begin_loopback_port(&self, _client: &str, _path: &str, _port: u16) -> Result<(u64, String), HostError> {
        Err(unsupported("begin_loopback_port"))
    }
    fn wait_loopback(
        &self,
        _client: &str,
        _id: u64,
        _timeout: Duration,
        _cancel: &CancellationToken,
    ) -> Result<Option<String>, HostError> {
        Err(unsupported("wait_loopback"))
    }
    fn close_loopback(&self, _id: u64) {}
    fn ipc_connect(&self, _name: &str, _cancel: &CancellationToken, _timeout: Duration) -> Result<u64, HostError> {
        Err(unsupported("ipc_connect"))
    }
    fn ipc_write(
        &self,
        _id: u64,
        _bytes: Vec<u8>,
        _cancel: &CancellationToken,
        _timeout: Duration,
    ) -> Result<(), HostError> {
        Err(unsupported("ipc_write"))
    }
    fn ipc_read(
        &self,
        _id: u64,
        _max: usize,
        _timeout: Duration,
        _cancel: &CancellationToken,
    ) -> Result<Vec<u8>, HostError> {
        Err(unsupported("ipc_read"))
    }
    fn ipc_close(&self, _id: u64) {}
    fn run_process(
        &self,
        _cmd: ProcessCommand,
        _cwd: Option<&Path>,
        _stdin: Option<String>,
        _cancel: &CancellationToken,
        _timeout: Duration,
    ) -> Result<ProcessOutput, HostError> {
        Err(unsupported("run_process"))
    }
    fn run_process_with_options(
        &self,
        _cmd: ProcessCommand,
        _cwd: Option<&Path>,
        _stdin: Option<String>,
        _cancel: &CancellationToken,
        _timeout: Duration,
        _options: Option<ide_plugin::ProcessOptions>,
    ) -> Result<ProcessOutput, HostError> {
        Err(unsupported("run_process_with_options"))
    }
    fn project_generation(&self, _root: &Path) -> Result<u64, HostError> {
        Err(unsupported("project_generation"))
    }
    fn start_process(
        &self,
        _cmd: ProcessCommand,
        _cwd: Option<&Path>,
        _client: Option<&str>,
    ) -> Result<u64, HostError> {
        Err(unsupported("start_process"))
    }
    fn start_process_stream(
        &self,
        _cmd: ProcessCommand,
        _cwd: Option<&Path>,
        _client: Option<&str>,
        _options: Option<ide_plugin::ProcessOptions>,
    ) -> Result<u64, HostError> {
        Err(unsupported("start_process_stream"))
    }
    fn poll_process(&self, _id: u64, _max: usize) -> Result<ProcessChunk, HostError> {
        Err(unsupported("poll_process"))
    }
    fn write_process(
        &self,
        _id: u64,
        _text: &str,
        _cancel: &CancellationToken,
        _timeout: Duration,
    ) -> Result<(), HostError> {
        Err(unsupported("write_process"))
    }
    fn close_process_stdin(&self, _id: u64) -> Result<(), HostError> {
        Err(unsupported("close_process_stdin"))
    }
    fn kill_process(&self, _id: u64) -> Result<(), HostError> {
        Err(unsupported("kill_process"))
    }
    fn release_process(&self, _id: u64) {}
    fn wait_process(
        &self,
        _id: u64,
        _max: usize,
        _timeout: Duration,
        _cancel: &CancellationToken,
    ) -> Result<ProcessChunk, HostError> {
        Err(unsupported("wait_process"))
    }
    fn refresh_project_view(
        &self,
        _client: Option<&str>,
        _root: Option<&Path>,
        _view: &str,
        _directory: Option<String>,
    ) -> Result<(), HostError> {
        Err(unsupported("refresh_project_view"))
    }
    fn select_in_project_view(&self, _client: &str, _view: &str, _path: String, _focus: bool) -> Result<(), HostError> {
        Err(unsupported("select_in_project_view"))
    }
    fn post_view_message(&self, _client: Option<&str>, _view: &str, _message: String) -> Result<(), HostError> {
        Err(unsupported("post_view_message"))
    }
    fn open_terminal(
        &self,
        _client: Option<&str>,
        _title: String,
        _program: &str,
        _args: Vec<String>,
        _cwd: Option<&Path>,
    ) -> Result<(), HostError> {
        Err(unsupported("open_terminal"))
    }
    fn open_log_tab(&self, _client: &str, _key: String, _title: String, _log: ServiceLog) -> Result<(), HostError> {
        Err(unsupported("open_log_tab"))
    }
    fn open_web_tab(&self, _client: &str, _tab: ide_plugin::WebTab) -> Result<(), HostError> {
        Err(unsupported("open_web_tab"))
    }
    fn update_web_tab(
        &self,
        _client: Option<&str>,
        _tab_id: &str,
        _key: &str,
        _patch: ide_plugin::WebTabPatch,
    ) -> Result<(), HostError> {
        Err(unsupported("update_web_tab"))
    }
    fn close_web_tab(&self, _client: &str, _tab_id: &str, _key: &str) -> Result<(), HostError> {
        Err(unsupported("close_web_tab"))
    }
    fn post_tab_message(
        &self,
        _client: Option<&str>,
        _tab_id: &str,
        _key: &str,
        _message: String,
    ) -> Result<(), HostError> {
        Err(unsupported("post_tab_message"))
    }
}

/// `edits` (line / UTF-16 column ranges into `text`) applied to `text`.
pub fn apply_to_text(text: &str, edits: &[ide_core::TextEdit]) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let offset = |p: ide_core::Pos| -> usize {
        let l = (p.line as usize).min(lines.len().saturating_sub(1));
        let start: usize = lines[..l].iter().map(|s| s.chars().count() + 1).sum();
        start + super::col16_to_char(lines[l], p.col)
    };
    let mut ranges: Vec<(usize, usize, &str)> =
        edits.iter().map(|e| (offset(e.range.start), offset(e.range.end), e.new_text.as_str())).collect();
    ranges.sort_by_key(|r| std::cmp::Reverse(r.0));
    let mut chars: Vec<char> = text.chars().collect();
    for (s, e, t) in ranges {
        let (s, e) = (s.min(chars.len()), e.min(chars.len()).max(s.min(chars.len())));
        chars.splice(s..e, t.chars());
    }
    chars.into_iter().collect()
}
