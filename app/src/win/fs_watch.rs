//! Follows changes other programs (an AI agent, a terminal, a build) make in the project, as
//! they happen: file colours, the branch, the Commit list, the project tree, open editors and
//! the file index. Windows reports the changes; nothing is polled.

use super::app::{App, WM_RUN_OUTPUT};
use crate::model::tree::Node;
use std::{
    cell::RefCell,
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// What changed since the UI last looked.
#[derive(Default)]
struct Pending {
    /// Something `git status` may show differently.
    vcs: bool,
    modified: HashSet<PathBuf>,
    created: Vec<PathBuf>,
    removed: Vec<PathBuf>,
    /// Folders whose listing changed.
    dirs: HashSet<PathBuf>,
}

struct Watch {
    root: PathBuf,
    pending: Arc<Mutex<Pending>>,
    /// Set by the thread that starts the watcher.
    watcher: Arc<Mutex<Option<ide_vfs::Watcher>>>,
}

thread_local! {
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

/// Folders the file index leaves out (as `App::index_files`).
const SKIP: &[&str] = &[".git", "node_modules", "__pycache__", ".venv", "venv", "target", ".idea", ".osiris", "dist", "build", ".mypy_cache", ".pytest_cache", ".tox"];

fn indexed(root: &Path, p: &Path) -> bool {
    p.strip_prefix(root).is_ok_and(|r| !r.parent().is_some_and(|d| d.iter().any(|c| SKIP.contains(&c.to_string_lossy().as_ref()))))
}

/// The files of `p`, which is one itself or a folder that just appeared (moved in or copied).
fn files_of(p: PathBuf, out: &mut Vec<PathBuf>) {
    let mut stack = vec![p];
    while let Some(p) = stack.pop() {
        if out.len() > 50_000 {
            return;
        }
        if crate::model::hidden::is(&p) { continue }
        if !p.is_dir() {
            if p.is_file() {
                out.push(p);
            }
        } else if !p.file_name().is_some_and(|n| SKIP.contains(&n.to_string_lossy().as_ref())) {
            stack.extend(std::fs::read_dir(&p).into_iter().flatten().flatten().map(|e| e.path()));
        }
    }
}

/// Watches the open project instead of the previous one.
pub fn start(a: &App) {
    stop();
    let Some(root) = a.project.clone() else { return };
    let pending = Arc::new(Mutex::new(Pending::default()));
    let slot = Arc::new(Mutex::new(None));
    WATCH.with(|w| *w.borrow_mut() = Some(Watch { root: root.clone(), pending: pending.clone(), watcher: slot.clone() }));
    let notify = a.notify();
    std::thread::spawn(move || {
        let weak = Arc::downgrade(&pending);
        drop(pending);
        let base = root.clone();
        let on_change = Box::new(move |b: &ide_vfs::FsBatch| {
            let Some(pending) = weak.upgrade() else { return };
            // Read new folders before taking the lock the UI thread waits for.
            let mut created = Vec::new();
            for p in b.created.iter().chain(b.ignored.iter().filter(|p| p.exists())).filter(|p| indexed(&base, p)) {
                files_of(p.clone(), &mut created);
            }
            let gone = |p: &&PathBuf| !p.exists();
            let mut n = pending.lock().unwrap_or_else(|e| e.into_inner());
            n.vcs |= !(b.created.is_empty() && b.modified.is_empty() && b.removed.is_empty() && b.vcs.is_empty() && b.ignore_rules.is_empty());
            n.modified.extend(b.modified.iter().chain(&b.created).chain(&b.ignored).cloned());
            n.dirs.extend(b.created.iter().chain(&b.removed).chain(&b.ignored).filter_map(|p| p.parent()).map(Path::to_path_buf));
            n.dirs.extend(b.excluded_dirs.iter().cloned());
            n.created.extend(created);
            n.removed.extend(b.removed.iter().chain(b.ignored.iter().filter(gone)).cloned());
            drop(n);
            notify();
        });
        match ide_vfs::Watcher::start(&root, vec![], Arc::new(ide_core::event::NullSink), on_change) {
            // The project was closed meanwhile: `slot` is the last owner and drops it here.
            Ok(w) => *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(w),
            Err(e) => tracing::warn!("cannot watch {}: {e}", root.display()),
        }
    });
}

/// Stops watching. The watcher's thread may take a moment to end, so not on the UI thread.
pub fn stop() {
    if let Some(w) = WATCH.with(|w| w.borrow_mut().take()) {
        std::thread::spawn(move || drop(w));
    }
}

/// The tree shows (or has read) the folder `dir`.
fn listed(n: &Node, dir: &Path) -> bool {
    let Some(kids) = &n.children else { return false };
    n.path == dir || kids.iter().any(|k| k.is_dir && dir.starts_with(&k.path) && listed(k, dir))
}

/// Applies the changes reported since the last call (on every wake-up of the window).
pub fn poll(a: &mut App) {
    let Some(n) = WATCH.with(|w| {
        let w = w.borrow();
        let w = w.as_ref().filter(|w| Some(&w.root) == a.project.as_ref())?;
        let mut n = w.pending.lock().unwrap_or_else(|e| e.into_inner());
        Some(std::mem::take(&mut *n))
    }) else {
        return;
    };
    if n.vcs {
        super::vcs::commit::files_changed(a);
    }
    if !n.modified.is_empty() && a.docs.iter().any(|d| d.doc.path.as_ref().is_some_and(|p| n.modified.contains(p))) {
        a.check_external_files();
    }
    if !n.dirs.is_empty() && a.tree.as_ref().is_some_and(|t| n.dirs.iter().any(|d| listed(t, d))) {
        a.refresh_tree_keep();
    }
    // While the first index is being read it sees the new files itself.
    if a.files_ready && !(n.created.is_empty() && n.removed.is_empty()) {
        let files = a.files.clone();
        let hwnd = a.hwnd.0 as isize;
        std::thread::spawn(move || {
            update_index(&mut files.lock(), n.created, n.removed);
            unsafe {
                use windows::Win32::{Foundation::*, UI::WindowsAndMessaging::PostMessageW};
                let _ = PostMessageW(Some(HWND(hwnd as _)), WM_RUN_OUTPUT, WPARAM(0), LPARAM(0));
            }
        });
    }
}

fn update_index(files: &mut Vec<PathBuf>, mut created: Vec<PathBuf>, removed: Vec<PathBuf>) {
    let gone: HashSet<PathBuf> = removed.into_iter().filter(|p| !p.exists()).collect();
    if !gone.is_empty() {
        files.retain(|f| !f.ancestors().any(|d| gone.contains(d)));
    }
    created.retain(|p| p.is_file() && files.binary_search(p).is_err());
    if !created.is_empty() {
        files.append(&mut created);
        files.sort();
        files.dedup();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_follows_new_moved_and_deleted_files() {
        let d = tempfile::tempdir().unwrap();
        let p = |s: &str| d.path().join(s);
        std::fs::create_dir_all(p("new/node_modules")).unwrap();
        for f in ["a.py", "z.py", "new/b.py", "new/node_modules/x.js"] {
            std::fs::write(p(f), "").unwrap();
        }
        let mut files = vec![p("a.py"), p("old/c.py"), p("old/sub/d.py"), p("z.py")];
        let mut created = Vec::new();
        files_of(p("new"), &mut created);
        update_index(&mut files, created, vec![p("old"), p("a.py")]);
        // a.py was replaced, not deleted.
        assert_eq!(files, [p("a.py"), p("new/b.py"), p("z.py")]);
        assert!(indexed(d.path(), &p("new/b.py")));
        assert!(!indexed(d.path(), &p("new/node_modules/x.js")));
    }
}

#[cfg(test)]
pub fn ready() -> bool {
    WATCH.with(|w| w.borrow().as_ref().is_some_and(|w| w.watcher.lock().unwrap().is_some()))
}

#[cfg(test)]
pub fn pending() -> bool {
    WATCH.with(|w| w.borrow().as_ref().is_some_and(|w| w.pending.lock().unwrap().vcs))
}
