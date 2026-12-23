//! Breakpoint properties (condition, hit count, logging…), the Mute Breakpoints switch and the
//! exception filters of the debug adapters. Shared by every debug session and stored per project.

use super::dap::Breakpoints;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// What the Breakpoints dialog edits for one line breakpoint.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Props {
    pub enabled: bool,
    /// Off = a logpoint: the program is not stopped.
    pub suspend: bool,
    pub condition: String,
    pub hit: String,
    /// Print `Breakpoint reached: file:line` when hit.
    pub log_hit: bool,
    /// Expression printed to the console when hit.
    pub log: String,
    /// Remove once hit.
    pub temporary: bool,
}

impl Default for Props {
    fn default() -> Self {
        Props { enabled: true, suspend: true, condition: String::new(), hit: String::new(), log_hit: false, log: String::new(), temporary: false }
    }
}

static PROPS: Mutex<BTreeMap<(PathBuf, usize), Props>> = Mutex::new(BTreeMap::new());
static MUTED: AtomicBool = AtomicBool::new(false);

pub fn props(path: &Path, line: usize) -> Props {
    PROPS.lock().get(&(path.to_path_buf(), line)).cloned().unwrap_or_default()
}

/// Changes one breakpoint's properties; defaults are not kept.
pub fn update(path: &Path, line: usize, f: impl FnOnce(&mut Props)) {
    let mut all = PROPS.lock();
    let key = (path.to_path_buf(), line);
    let mut p = all.remove(&key).unwrap_or_default();
    f(&mut p);
    if p != Props::default() {
        all.insert(key, p);
    }
}

pub fn forget(path: &Path, line: usize) {
    PROPS.lock().remove(&(path.to_path_buf(), line));
}

/// Moves properties with their lines; `None` = the line was deleted.
pub fn remap(path: &Path, lines: &[(usize, Option<usize>)]) {
    let mut all = PROPS.lock();
    let taken: Vec<_> = lines.iter().map(|&(from, to)| (to, all.remove(&(path.to_path_buf(), from)))).collect();
    for (to, p) in taken {
        if let (Some(to), Some(p)) = (to, p) {
            all.insert((path.to_path_buf(), to), p);
        }
    }
}

pub fn muted() -> bool {
    MUTED.load(Ordering::Relaxed)
}
pub fn set_muted(on: bool) {
    MUTED.store(on, Ordering::Relaxed);
}

/// The lines an adapter should know about: none while muted, and no disabled ones.
/// A breakpoint that neither suspends nor logs does nothing, so it isn't sent either.
pub fn active(path: &Path, lines: &BTreeSet<usize>) -> BTreeSet<usize> {
    if muted() {
        return BTreeSet::new();
    }
    lines
        .iter()
        .copied()
        .filter(|&l| {
            let p = props(path, l);
            p.enabled && (p.suspend || p.log_hit || !p.log.trim().is_empty())
        })
        .collect()
}

pub fn reached(path: &Path, line: usize) -> String {
    format!("Breakpoint reached: {}:{}", path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(), line + 1)
}

/// One `setBreakpoints` entry. Adapters never stop at a `logMessage` breakpoint, so a suspending
/// one that also logs is printed by the client when it stops (see `Dap`).
pub fn args(path: &Path, line: usize) -> Value {
    let p = props(path, line);
    let mut v = json!({ "line": line + 1 });
    for (key, s) in [("condition", &p.condition), ("hitCondition", &p.hit)] {
        if !s.trim().is_empty() {
            v[key] = json!(s.trim());
        }
    }
    if !p.suspend {
        let mut parts = Vec::new();
        if p.log_hit {
            parts.push(reached(path, line));
        }
        if !p.log.trim().is_empty() {
            parts.push(format!("{{{}}}", p.log.trim()));
        }
        v["logMessage"] = json!(parts.join(" "));
    }
    v
}

// ------------------------------------------------------ exception filters

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Filter {
    pub filter: String,
    pub label: String,
    #[serde(default)]
    pub default: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Exceptions {
    /// Adapter → the filters it offered last time.
    known: BTreeMap<String, Vec<Filter>>,
    /// `adapter:filter` → the user's choice; others use the adapter's default.
    choices: HashMap<String, bool>,
}

static EXCEPTIONS: Mutex<Option<Exceptions>> = Mutex::new(None);

fn seeds() -> Vec<(&'static str, Vec<Filter>)> {
    let f = |filter: &str, label: &str, default| Filter { filter: filter.into(), label: label.into(), default };
    vec![
        ("debugpy", vec![f("raised", "Raised Exceptions", false), f("uncaught", "Uncaught Exceptions", true), f("userUnhandled", "User Uncaught Exceptions", false)]),
        ("js-debug", vec![f("all", "Caught Exceptions", false), f("uncaught", "Uncaught Exceptions", false)]),
    ]
}

fn with_exceptions<T>(f: impl FnOnce(&mut Exceptions) -> T) -> T {
    let mut g = EXCEPTIONS.lock();
    let e = g.get_or_insert_with(|| crate::state::get("debug.exceptions").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default());
    f(e)
}

/// `launch.type` as the adapter name OpenIDEA groups filters under.
pub fn adapter_name(launch_type: &str) -> &str {
    match launch_type {
        "python" => "debugpy",
        "pwa-node" | "pwa-chrome" | "pwa-msedge" => "js-debug",
        "java" => "java-debug",
        "php" => "php-debug",
        "coreclr" => "netcoredbg",
        other => other,
    }
}

/// Every adapter's filters with whether each is on.
pub fn exception_groups() -> Vec<(String, Vec<(Filter, bool)>)> {
    with_exceptions(|e| {
        let mut all: BTreeMap<String, Vec<Filter>> = seeds().into_iter().map(|(a, f)| (a.to_owned(), f)).collect();
        all.extend(e.known.clone());
        all.into_iter()
            .map(|(a, list)| {
                let list = list.into_iter().map(|f| { let on = e.choices.get(&format!("{a}:{}", f.filter)).copied().unwrap_or(f.default); (f, on) }).collect();
                (a, list)
            })
            .collect()
    })
}

pub fn set_exception(adapter: &str, filter: &str, on: bool) {
    let json = with_exceptions(|e| {
        e.choices.insert(format!("{adapter}:{filter}"), on);
        serde_json::to_string(e).unwrap_or_default()
    });
    crate::state::set("debug.exceptions", &json);
}

/// Remembers the filters an adapter reported and returns the enabled ones.
pub fn negotiate(adapter: &str, caps: &Value) -> Vec<String> {
    let offered: Vec<Filter> = caps["exceptionBreakpointFilters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| Some(Filter { filter: f["filter"].as_str()?.to_owned(), label: f["label"].as_str()?.to_owned(), default: f["default"].as_bool().unwrap_or(false) }))
        .collect();
    let json = with_exceptions(|e| {
        if offered.is_empty() || e.known.get(adapter) == Some(&offered) {
            return None;
        }
        e.known.insert(adapter.to_owned(), offered);
        serde_json::to_string(e).ok()
    });
    if let Some(json) = json {
        crate::state::set("debug.exceptions", &json);
    }
    exception_groups().into_iter().find(|(a, _)| a == adapter).map(|(_, l)| l.into_iter().filter(|(_, on)| *on).map(|(f, _)| f.filter).collect()).unwrap_or_default()
}

// ------------------------------------------------------------ persistence

#[derive(Serialize, Deserialize)]
struct Saved {
    path: PathBuf,
    line: usize,
    #[serde(default)]
    props: Props,
}

type File = BTreeMap<String, Vec<Saved>>;

fn file() -> Option<PathBuf> {
    crate::state::data_dir().map(|d| d.join("breakpoints.json"))
}
fn read() -> File {
    file().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(project: &Path, bps: &Breakpoints) {
    let Some(f) = file() else { return };
    let mut all = read();
    let list: Vec<Saved> = bps.iter().flat_map(|(p, set)| set.iter().map(move |&line| Saved { path: p.clone(), line, props: props(p, line) })).collect();
    let key = project.to_string_lossy().into_owned();
    if list.is_empty() {
        if all.remove(&key).is_none() {
            return;
        }
    } else {
        all.insert(key, list);
    }
    if let Ok(b) = serde_json::to_vec_pretty(&all) {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let tmp = f.with_extension("json.tmp");
        if std::fs::write(&tmp, b).is_ok() {
            let _ = std::fs::rename(&tmp, &f);
        }
    }
}

/// The project's saved breakpoints (their properties are installed too).
pub fn load(project: &Path) -> Breakpoints {
    let mut out = Breakpoints::new();
    for s in read().remove(project.to_string_lossy().as_ref()).unwrap_or_default() {
        if s.path.is_file() {
            update(&s.path, s.line, |p| *p = s.props.clone());
            out.entry(s.path).or_default().insert(s.line);
        }
    }
    out
}

#[cfg(test)]
#[test]
fn properties_reach_the_adapter() {
    let p = std::env::temp_dir().join("osiris-bp-props.py");
    let lines = BTreeSet::from([1, 4, 7]);
    update(&p, 1, |b| b.enabled = false);
    update(&p, 4, |b| { b.hit = ">= 3".into(); b.condition = " x ".into() });
    update(&p, 7, |b| { b.suspend = false; b.log = "total".into() });
    assert_eq!(active(&p, &lines), BTreeSet::from([4, 7]));
    assert_eq!(args(&p, 4), json!({ "line": 5, "condition": "x", "hitCondition": ">= 3" }));
    assert_eq!(args(&p, 7), json!({ "line": 8, "logMessage": "{total}" }));
    // Neither suspends nor logs: nothing to send.
    update(&p, 7, |b| b.log.clear());
    assert_eq!(active(&p, &lines), BTreeSet::from([4]));
    for l in lines { forget(&p, l) }
    assert_eq!(props(&p, 4), Props::default());
}
