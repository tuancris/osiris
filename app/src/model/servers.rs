//! What Settings › Language Servers lists: the languages Osiris serves, the servers and
//! debuggers of each, where they were found, and the background installs and removals.

use super::adapters::{self, Missing};
use super::lsp;
use super::run::Notify;
use ide_core::CancellationToken;
use ide_tools::{InstallEvent, ToolStatus, Tools};
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

pub struct Language {
    pub name: &'static str,
    /// A file name of the language, for its icon.
    pub sample: &'static str,
    /// Its LSP language ids; all of them share the servers of the first.
    pub ids: &'static [&'static str],
    pub debugger: Option<Missing>,
}

const fn lang(name: &'static str, sample: &'static str, ids: &'static [&'static str], debugger: Option<Missing>) -> Language {
    Language { name, sample, ids, debugger }
}

pub const LANGUAGES: &[Language] = &[
    lang("C / C++", "a.cpp", &["cpp", "c"], Some(adapters::CODELLDB)),
    lang("C#", "a.cs", &[], Some(adapters::NETCOREDBG)),
    lang("CSS", "a.css", &["css", "scss", "less"], None),
    lang("Dockerfile", "Dockerfile", &["dockerfile"], None),
    lang("Go", "a.go", &["go"], Some(adapters::DELVE)),
    lang("HTML", "a.html", &["html"], None),
    lang("Java", "a.java", &[], Some(adapters::JAVA_DEBUG)),
    lang("JavaScript / TypeScript", "a.ts", &["typescript", "typescriptreact", "javascript", "javascriptreact"], Some(adapters::JS_DEBUG)),
    lang("JSON", "a.json", &["json"], None),
    lang("Lua", "a.lua", &["lua"], None),
    lang("PHP", "a.php", &["php"], Some(adapters::PHP_DEBUG)),
    lang("Python", "a.py", &["python"], Some(adapters::DEBUGPY)),
    lang("Ruby", "a.rb", &["ruby"], None),
    lang("Rust", "a.rs", &["rust"], Some(adapters::CODELLDB)),
    lang("Shell Script", "a.sh", &["shellscript"], None),
    lang("TOML", "a.toml", &["toml"], None),
    lang("Vue", "a.vue", &["vue"], None),
    lang("XML", "a.xml", &["xml"], None),
    lang("YAML", "a.yaml", &["yaml"], None),
];

impl Language {
    /// (tool, executable) in the order they are tried.
    pub fn servers(&self) -> Vec<(&'static str, &'static str)> {
        self.ids.first().map(|id| lsp::servers(id)).unwrap_or_default()
    }
}

/// The language with this LSP id.
pub fn language(id: &str) -> Option<&'static Language> {
    LANGUAGES.iter().find(|l| l.ids.contains(&id))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Status {
    /// In Osiris's tools folder.
    Installed,
    OnPath,
    /// In the project's virtual environment.
    Project,
    #[default]
    Missing,
}

#[derive(Clone, Default, Debug)]
pub struct Info {
    pub display: String,
    pub status: Status,
    pub version: Option<String>,
    pub path: Option<PathBuf>,
    pub method: Option<String>,
    pub can_install: bool,
    pub can_uninstall: bool,
    /// Why it cannot be installed here (npm is missing, …).
    pub reason: Option<String>,
    pub homepage: Option<String>,
    /// A newer version, after "Check for Updates".
    pub update: Option<String>,
}

pub type Infos = HashMap<&'static str, Info>;

/// Every tool of [`LANGUAGES`] with the executable the project's own lookup finds.
/// Cheap; on the UI thread, where the interpreter settings live.
pub fn lookup(project: &Path) -> Vec<(&'static str, Option<PathBuf>)> {
    let mut out: Vec<(&'static str, Option<PathBuf>)> = vec![];
    for l in LANGUAGES {
        for (tool, command) in l.servers() {
            out.push((tool, lsp::which(project, command)));
        }
        if let Some(d) = l.debugger && !out.iter().any(|o| o.0 == d.tool) {
            out.push((d.tool, None));
        }
    }
    out
}

/// Status and version of each tool. Runs the tools' `--version`: off the UI thread.
pub fn load(found: Vec<(&'static str, Option<PathBuf>)>) -> Infos {
    let tools = Tools::new(&adapters::data_root());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out = Mutex::new(Infos::new());
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                while let Some((tool, found)) = found.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let i = info(&tools, tool, found.clone());
                    out.lock().insert(tool, i);
                }
            });
        }
    });
    out.into_inner()
}

fn info(tools: &Tools, tool: &'static str, found: Option<PathBuf>) -> Info {
    if tool == adapters::JAVA_BRIDGE {
        let dir = adapters::tools_root().join(tool);
        let ready = adapters::java_bridge().is_ok();
        return Info {
            display: adapters::JAVA_DEBUG.display.into(),
            status: if ready { Status::Installed } else { Status::Missing },
            path: ready.then_some(dir),
            method: Some("Maven Central".into()),
            can_install: true,
            can_uninstall: ready,
            ..Info::default()
        };
    }
    let mut i = match tools.info(tool, &[]) {
        Ok(t) => Info {
            display: t.display_name,
            status: match t.status {
                ToolStatus::Installed => Status::Installed,
                ToolStatus::Missing => Status::Missing,
                _ => Status::OnPath,
            },
            version: t.version,
            path: t.path.map(PathBuf::from),
            method: t.install_method,
            can_install: t.can_install,
            can_uninstall: t.can_uninstall,
            reason: t.unavailable_reason,
            homepage: t.homepage,
            update: None,
        },
        Err(_) => Info { display: tool.into(), ..Info::default() },
    };
    // The project's own copy is the one that runs.
    if let Some(p) = found && !p.starts_with(adapters::data_root()) && i.path.as_ref() != Some(&p) {
        let on_path = std::env::var_os("PATH").is_some_and(|v| std::env::split_paths(&v).any(|d| p.parent() == Some(&d)));
        if i.status == Status::Missing || !on_path {
            i.version = i.version.filter(|_| i.status == Status::OnPath && on_path);
            i.status = if on_path { Status::OnPath } else { Status::Project };
            i.path = Some(p);
        }
    }
    i
}

/// Newer versions of the tools in Osiris's folder. Asks their download sites.
pub fn updates() -> Vec<(String, String)> {
    let found = Tools::new(&adapters::data_root()).updates(&CancellationToken::new());
    found.unwrap_or_default().into_iter().map(|u| (u.name, u.latest)).collect()
}

// ------------------------------------------------------------------ choice

/// Which of a language's interchangeable servers may run.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    /// The first one found.
    Auto,
    Only(&'static str),
    None,
}

pub fn choice(servers: &[&'static str], enabled: impl Fn(&'static str) -> bool) -> Choice {
    let on: Vec<_> = servers.iter().copied().filter(|s| enabled(s)).collect();
    match on.as_slice() {
        [] => Choice::None,
        [one] if servers.len() > 1 => Choice::Only(one),
        _ => Choice::Auto,
    }
}

impl Choice {
    pub fn allows(self, server: &str) -> bool {
        match self {
            Choice::Auto => true,
            Choice::Only(s) => s == server,
            Choice::None => false,
        }
    }
}

/// Settings › Language Servers left this server on.
pub fn enabled(server: &str) -> bool {
    crate::state::options().language_servers.get(server).is_none_or(|s| s.enabled)
}

/// The executable chosen in settings, while it exists.
pub fn custom(server: &str) -> Option<PathBuf> {
    let p = PathBuf::from(&crate::state::options().language_servers.get(server)?.command);
    p.is_file().then_some(p)
}

// -------------------------------------------------------------------- jobs

#[derive(Clone)]
pub struct Job {
    pub message: String,
    pub fraction: Option<f32>,
    pub removing: bool,
    cancel: CancellationToken,
}

pub struct Done {
    pub tool: &'static str,
    pub removed: bool,
    pub cancelled: bool,
    pub result: Result<(), String>,
}

static JOBS: Mutex<BTreeMap<&'static str, Job>> = Mutex::new(BTreeMap::new());
static DONE: Mutex<Vec<Done>> = Mutex::new(Vec::new());
/// Counts finished jobs, so an open page knows when to look again.
static CHANGES: AtomicU64 = AtomicU64::new(0);

pub fn job(tool: &str) -> Option<Job> {
    JOBS.lock().get(tool).cloned()
}
pub fn busy(tool: &str) -> bool {
    JOBS.lock().contains_key(tool)
}
pub fn changes() -> u64 {
    CHANGES.load(Ordering::Relaxed)
}
pub fn cancel(tool: &str) {
    if let Some(j) = JOBS.lock().get(tool) {
        j.cancel.cancel();
    }
}
pub fn take_done() -> Vec<Done> {
    std::mem::take(&mut *DONE.lock())
}

/// Installs or removes `tool` in the background; `false` while it already has a job. The
/// servers using it must have been told to stop, as Windows cannot replace a running program;
/// `stopped` when one was, to give it the time to exit.
pub fn start(tool: &'static str, removing: bool, stopped: bool, notify: Notify) -> bool {
    let cancel = CancellationToken::new();
    {
        let mut jobs = JOBS.lock();
        if jobs.contains_key(tool) {
            return false;
        }
        let message = if removing { "Uninstalling…" } else { "Starting…" }.to_owned();
        jobs.insert(tool, Job { message, fraction: None, removing, cancel: cancel.clone() });
    }
    std::thread::spawn(move || {
        let progress = |message: String, fraction: Option<f32>| {
            let message: String = message.trim().chars().take(140).collect();
            if let Some(j) = JOBS.lock().get_mut(tool).filter(|_| !message.is_empty()) {
                (j.message, j.fraction) = (message, fraction);
            }
            notify();
        };
        let result = if removing {
            retry_locked(|| adapters::uninstall(tool))
        } else {
            if stopped {
                std::thread::sleep(Duration::from_millis(3300));
            }
            adapters::install_with(tool, &cancel, &|e| match e {
                InstallEvent::Line { text } => progress(text, None),
                InstallEvent::Progress { message, fraction } => progress(message, fraction.map(|f| f as f32)),
            })
        };
        JOBS.lock().remove(tool);
        DONE.lock().push(Done { tool, removed: removing, cancelled: cancel.is_cancelled(), result });
        CHANGES.fetch_add(1, Ordering::Relaxed);
        notify();
    });
    true
}

/// A server that was just stopped keeps its files locked for a moment (3 s at most, then it is
/// killed): try again until it lets go.
fn retry_locked(f: impl Fn() -> Result<(), String>) -> Result<(), String> {
    let mut r = f();
    for _ in 0..20 {
        match &r {
            Err(e) if e.contains("os error 5)") || e.contains("os error 32)") || e.contains("os error 145)") => {}
            _ => return r,
        }
        std::thread::sleep(Duration::from_millis(300));
        r = f();
    }
    r.map_err(|e| format!("{e}. Another program is still using it; close other Osiris windows and try again."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_id_is_listed_once() {
        for name in ["a.py", "a.rs", "a.go", "a.c", "a.cpp", "a.ts", "a.tsx", "a.js", "a.jsx", "a.xml", "a.php", "a.css", "a.scss", "a.less", "a.html", "a.json", "a.yaml", "a.vue", "a.sh", "a.lua", "a.toml", "a.rb", "Dockerfile"] {
            let id = lsp::language_id(Path::new(name)).unwrap();
            assert_eq!(LANGUAGES.iter().filter(|l| l.ids.contains(&id)).count(), 1, "{id}");
            // Ids listed together really share their servers.
            assert_eq!(lsp::servers(id), language(id).unwrap().servers(), "{id}");
        }
        assert!(LANGUAGES.iter().all(|l| !l.servers().is_empty() || l.debugger.is_some()));
    }

    #[test]
    fn choices_round_trip() {
        let all = ["pyright", "ty"];
        for c in [Choice::Auto, Choice::Only("ty"), Choice::None] {
            assert_eq!(choice(&all, |s| c.allows(s)), c);
        }
        assert_eq!(choice(&["gopls"], |_| true), Choice::Auto);
    }

    #[test]
    fn a_locked_file_is_retried_and_other_errors_are_not() {
        let n = std::cell::Cell::new(0);
        assert!(retry_locked(|| { n.set(n.get() + 1); if n.get() < 3 { Err("Access is denied. (os error 5)".into()) } else { Ok(()) } }).is_ok());
        assert_eq!(n.replace(0), 3);
        assert!(retry_locked(|| { n.set(n.get() + 1); Err("npm not found".into()) }).is_err());
        assert_eq!(n.get(), 1);
    }
}
