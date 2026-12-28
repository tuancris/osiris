//! Tiny persisted UI state (`%APPDATA%\Osiris\state.ini` / `~/Library/Application Support/Osiris`):
//! `key=value` lines, read once and rewritten on change.

use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

fn dir() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("OSIRIS_DATA_DIR").filter(|path| !path.is_empty()) {
        return Some(path.into());
    }
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"));
    base.map(|b| b.join("Osiris"))
}

fn store() -> &'static Mutex<BTreeMap<String, String>> {
    static S: OnceLock<Mutex<BTreeMap<String, String>>> = OnceLock::new();
    S.get_or_init(|| {
        let mut m = BTreeMap::new();
        if let Some(text) = dir().and_then(|d| std::fs::read_to_string(d.join("state.ini")).ok()) {
            for line in text.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    m.insert(k.trim().to_owned(), v.trim().to_owned());
                }
            }
        }
        Mutex::new(m)
    })
}

pub fn get(key: &str) -> Option<String> {
    store().lock().get(key).cloned().filter(|v| !v.is_empty())
}

pub fn set(key: &str, value: &str) {
    let mut s = store().lock();
    if s.get(key).is_some_and(|old| old == value) {return;}
    s.insert(key.to_owned(), value.to_owned());
    if let Some(d) = dir() {
        let _ = std::fs::create_dir_all(&d);
        let text: String = s.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
        let _ = std::fs::write(d.join("state.ini"), text);
    }
}

pub fn remember_project(p: &Path) {
    set("project", &p.to_string_lossy());
    // Do not probe offline network shares on the startup thread.
    let mut recent: Vec<PathBuf> = get("recent").map(|v| v.split('|').filter(|p|!p.is_empty()).map(PathBuf::from).collect()).unwrap_or_default();
    recent.retain(|r| r != p);
    recent.insert(0, p.to_path_buf());
    recent.truncate(20);
    let v: Vec<String> = recent.iter().map(|r| r.to_string_lossy().into_owned()).collect();
    set("recent", &v.join("|"));
}

/// Recently opened projects, newest first (only those that still exist).
pub fn recent_projects() -> Vec<PathBuf> {
    get("recent").map(|v| v.split('|').map(PathBuf::from).filter(|p| p.is_dir()).collect()).unwrap_or_default()
}

/// `%APPDATA%\Osiris` (created on demand by callers).
pub fn data_dir() -> Option<PathBuf> {
    dir()
}

pub fn last_project() -> Option<PathBuf> {
    get("project").map(PathBuf::from).filter(|p| p.is_dir())
}

#[allow(dead_code)]
pub fn window_rect() -> Option<(i32, i32, i32, i32)> {
    let v: Vec<i32> = get("window")?.split_whitespace().filter_map(|s| s.parse().ok()).collect();
    (v.len() == 4 && v[2] >= 400 && v[3] >= 300).then(|| (v[0], v[1], v[2], v[3]))
}


// One immutable snapshot on the UI thread. No TOML parsing or locks in paint/input.
use ide_core::settings::Settings;
use std::{cell::RefCell, rc::Rc};
thread_local! {
    static OPTIONS: RefCell<Rc<Settings>> = RefCell::new(Rc::new(Settings::default()));
}
pub fn options() -> Rc<Settings> {
    OPTIONS.with(|v| Rc::clone(&v.borrow()))
}
#[cfg(target_os = "macos")]
pub fn swap_options(settings: Rc<Settings>) -> Rc<Settings> {
    OPTIONS.with(|v| v.replace(settings))
}

pub fn install_options(settings: Settings) {
    crate::model::hidden::set(&settings.files.ignored_names, &settings.files.exclude);
    OPTIONS.with(|v| *v.borrow_mut() = Rc::new(settings));
}
pub fn load_options(project: Option<&Path>) {
    if let Some(dir) = dir() {
        let store = ide_workspace::settings::SettingsStore::load(&dir, project);
        install_options(store.effective());
    }
}
pub fn default_indent() -> String {
    let e = &options().editor;
    if e.insert_spaces { " ".repeat(e.tab_size.clamp(1, 16) as usize) } else { "\t".into() }
}
