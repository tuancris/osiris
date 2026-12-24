//! Background Git work shared by the branches popup, the dialogs and the Git tool window:
//! jobs whose result comes back on the UI thread, and the log shown on the Console tab.

use super::git::{self, Res};
use crate::win::app::{App, Tool};
use std::{
    cell::RefCell,
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Mutex, mpsc},
};

type Job = Box<dyn FnMut(&mut App) -> bool>;

thread_local! {
    static JOBS: RefCell<Vec<Job>> = const { RefCell::new(Vec::new()) };
    static BUSY: RefCell<Option<String>> = const { RefCell::new(None) };
    static PARENT: RefCell<Option<Box<dyn crate::win::panel::Dialog>>> = const { RefCell::new(None) };
}

// ------------------------------------------------------------------ jobs

/// Runs `work` on a thread and `done` with its result on the UI thread. The result of a
/// project that was closed meanwhile is dropped.
pub fn run<T: Send + 'static>(a: &App, work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(&mut App, T) + 'static) {
    let project = a.project.clone();
    run_always(a, work, move |a, v| {
        if a.project == project {
            done(a, v)
        }
    });
}

/// `run` whose `done` is called even when another project was opened meanwhile.
pub fn run_always<T: Send + 'static>(a: &App, work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(&mut App, T) + 'static) {
    let (tx, rx) = mpsc::channel();
    let notify = a.notify();
    std::thread::spawn(move || {
        let _ = tx.send(work());
        notify();
    });
    let mut done = Some(done);
    JOBS.with(|j| {
        j.borrow_mut().push(Box::new(move |a| match rx.try_recv() {
            Ok(v) => {
                if let Some(f) = done.take() {
                    f(a, v);
                }
                true
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => true,
        }))
    });
}

/// Runs `f` once the current event is over. A panel uses it for anything that may reach the
/// panel itself through the workbench.
pub fn later(a: &App, f: impl FnOnce(&mut App) + 'static) {
    let mut f = Some(f);
    JOBS.with(|j| {
        j.borrow_mut().push(Box::new(move |a| {
            if let Some(f) = f.take() {
                f(a);
            }
            true
        }))
    });
    a.notify()();
}

/// A dialog that comes back when the one opened over it (a diff) closes.
pub fn set_parent(d: Box<dyn crate::win::panel::Dialog>) {
    PARENT.with(|p| *p.borrow_mut() = Some(d));
}

/// The last dialog closed.
pub fn dialog_closed(a: &mut App) {
    if let Some(d) = PARENT.with(|p| p.borrow_mut().take()) {
        a.open_dialog(d);
    }
}

/// Delivers finished jobs (called on every wake-up of the window).
pub fn poll(a: &mut App) {
    let mut jobs = JOBS.with(|j| std::mem::take(&mut *j.borrow_mut()));
    jobs.retain_mut(|j| !j(a));
    JOBS.with(|j| {
        let mut all = j.borrow_mut();
        jobs.append(&mut all);
        *all = jobs;
    });
}

#[cfg(test)]
pub fn idle() -> bool {
    JOBS.with(|j| j.borrow().is_empty())
}

/// The Git operation that is running, shown by the Git tool window.
pub fn busy() -> Option<String> {
    BUSY.with(|b| b.borrow().clone())
}

/// Runs a Git operation that changes the repository: documents are saved first, only one runs
/// at a time, everything refreshes afterwards. `done` gets the result to report.
pub fn change(a: &mut App, title: &str, work: impl FnOnce() -> Res<String> + Send + 'static, done: impl FnOnce(&mut App, Res<String>) + 'static) {
    if let Some(b) = busy() {
        a.notice(format!("{title} was not started"), format!("Wait until '{b}' finishes."), 1, vec![]);
        return;
    }
    a.save_all();
    if let Some(p) = a.project.as_deref() {
        crate::win::local_history::label(p, &format!("Before Git: {title}"));
    }
    BUSY.with(|b| *b.borrow_mut() = Some(title.to_string()));
    a.flash(format!("{title}…"));
    let project = a.project.clone();
    let (tx, rx) = mpsc::channel();
    let notify = a.notify();
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err("Git worker stopped".into()));
        let _ = tx.send(r);
        notify();
    });
    let mut done = Some(done);
    JOBS.with(|j| {
        j.borrow_mut().push(Box::new(move |a| {
            let r = match rx.try_recv() {
                Ok(r) => r,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => Err("Git worker stopped".into()),
            };
            BUSY.with(|b| *b.borrow_mut() = None);
            if a.project == project {
                a.status = None;
                refresh(a);
                if let Some(f) = done.take() {
                    f(a, r);
                }
            }
            true
        }))
    });
}

/// `change` reporting success as a notification `ok` and failure as "`title` failed".
pub fn op(a: &mut App, title: &str, ok: impl Into<String>, work: impl FnOnce() -> Res<String> + Send + 'static) {
    let (t, ok) = (title.to_string(), ok.into());
    change(a, title, work, move |a, r| report(a, &t, &ok, r));
}

pub fn report(a: &mut App, title: &str, ok: &str, r: Res<String>) {
    match r {
        Ok(_) if ok.is_empty() => {}
        Ok(_) => a.notice(ok, "", 0, vec![]),
        Err(e) => failed(a, title, &e),
    }
}

pub fn failed(a: &mut App, title: &str, e: &str) {
    let conflicts = e.contains("CONFLICT") || e.contains("needs merge") || e.contains("unmerged") || e.contains("could not apply");
    let mut actions = vec![];
    if conflicts {
        actions.push(("Resolve Conflicts…".into(), crate::win::menu::Action::Cmd("edit.resolve")));
    }
    actions.push(("Show Console".into(), crate::win::menu::Action::Cmd("vcs.showConsole")));
    let shown: String = e.lines().filter(|l| !l.starts_with("hint:")).collect::<Vec<_>>().join("\n");
    a.notice(if conflicts { format!("{title} stopped with conflicts") } else { format!("{title} failed") }, shown, if conflicts { 1 } else { 2 }, actions);
}

/// Everything that shows repository state: Commit, Git, the open files and the project tree.
pub fn refresh(a: &mut App) {
    super::blame::stale();
    a.with_panel(Tool::Commit, |p, a| {
        if let Some(v) = p.as_any().downcast_mut::<super::commit::CommitView>() {
            v.refresh(a);
        }
    });
    if a.panels.contains_key(&Tool::Git) {
        a.with_panel(Tool::Git, |p, a| {
            if let Some(v) = p.as_any().downcast_mut::<super::log::LogView>() {
                v.refresh(a);
            }
        });
    }
    a.reload_tree_files();
    a.refresh_tree_keep();
}

// ------------------------------------------------------------------ console

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Command,
    Output,
    Error,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub time: String,
    pub text: String,
    pub kind: Kind,
}

static CONSOLE: Mutex<VecDeque<Line>> = Mutex::new(VecDeque::new());
const CONSOLE_MAX: usize = 5000;

fn console_push(text: &str, kind: Kind) {
    let time = {
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
    };
    let mut c = CONSOLE.lock().unwrap_or_else(|e| e.into_inner());
    // A progress meter rewrites its line with \r: keep what it ended with.
    for l in text.lines().map(|l| l.rsplit('\r').find(|p| !p.is_empty()).unwrap_or("")).filter(|l| !l.trim().is_empty()) {
        c.push_back(Line { time: time.clone(), text: l.to_string(), kind });
    }
    let extra = c.len().saturating_sub(CONSOLE_MAX);
    c.drain(..extra);
}

pub fn console_len() -> usize {
    CONSOLE.lock().unwrap_or_else(|e| e.into_inner()).len()
}

pub fn console_lines(from: usize, n: usize) -> Vec<Line> {
    CONSOLE.lock().unwrap_or_else(|e| e.into_inner()).iter().skip(from).take(n).cloned().collect()
}

pub fn console_clear() {
    CONSOLE.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// The address without a password, for the console and messages.
fn shown_arg(s: &str) -> String {
    let s = match (s.find("://"), s.find('@')) {
        (Some(p), Some(q)) if p < q && s[p + 3..q].contains(':') => format!("{}***{}", &s[..p + 3], &s[q..]),
        _ => s.to_string(),
    };
    if s.is_empty() || s.contains([' ', '"', '\n']) { format!("\"{}\"", s.replace('\n', " ")) } else { s }
}

/// Runs `git` and logs it with everything it prints on the Console tab. Returns standard
/// output and error together: many commands report on the latter.
pub fn exec(root: &Path, args: &[&str]) -> Res<String> {
    exec_with(root, args, &[], None)
}

pub fn exec_with(root: &Path, args: &[&str], env: &[(&str, &str)], input: Option<&str>) -> Res<String> {
    let dir = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    console_push(&format!("[{dir}] git {}", args.iter().map(|a| shown_arg(a)).collect::<Vec<_>>().join(" ")), Kind::Command);
    let r = git::git_raw(root, args, env, input.map(str::as_bytes));
    let (ok, out, err) = match r {
        Ok(v) => v,
        Err(e) => {
            console_push(&e, Kind::Error);
            return Err(e);
        }
    };
    let out = String::from_utf8_lossy(&out).trim_end().to_string();
    console_push(&out, Kind::Output);
    console_push(&err, if ok { Kind::Output } else { Kind::Error });
    // Failures of merge, rebase and pull tell half of it on standard output (CONFLICT lines).
    let all = [out.as_str(), err.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
    if ok { Ok(all) } else { Err(if all.is_empty() { format!("git {} failed", args.first().unwrap_or(&"")) } else { all }) }
}

/// `f` in every repository; a failure stops there and names the repository when there are several.
pub fn each(roots: &[PathBuf], mut f: impl FnMut(&Path) -> Res<String>) -> Res<String> {
    let mut out = Vec::new();
    for r in roots {
        match f(r) {
            Ok(s) => out.push(s),
            Err(e) if roots.len() > 1 => return Err(format!("{}: {e}", r.file_name().unwrap_or_default().to_string_lossy())),
            Err(e) => return Err(e),
        }
    }
    Ok(out.join("\n"))
}

/// Keeps local changes in a stash while `f` runs and puts them back afterwards, as IDEA's
/// "Save uncommitted changes" does. They stay in the stash when `f` stops half way.
pub fn with_stash(root: &Path, what: &str, f: impl FnOnce() -> Res<String>) -> Res<String> {
    let dirty = !git::git(root, &["status", "--porcelain", "--untracked-files=no", "--ignore-submodules"])?.trim().is_empty();
    if !dirty {
        return f();
    }
    let has_head = git::git(root, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_ok();
    if !has_head {
        return f();
    }
    exec(root, &["stash", "push", "-m", &format!("Uncommitted changes before {what}")])?;
    let r = f();
    if super::repo::stopped(root).is_some() {
        return r.map_err(|e| format!("{e}\nYour local changes are kept in a stash; unstash them after finishing the operation."));
    }
    // --index brings back what was staged; without it when that no longer applies.
    let back = exec(root, &["stash", "pop", "--index"]).or_else(|_| exec(root, &["stash", "pop"]));
    match (r, back) {
        (r, Ok(_)) => r,
        (Ok(_), Err(e)) => Err(format!("Local changes could not be restored cleanly; they are kept in the stash.\n{e}")),
        (Err(e), Err(_)) => Err(format!("{e}\nLocal changes are kept in the stash.")),
    }
}
