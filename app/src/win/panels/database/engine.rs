//! The database backend, created the first time the Database tool windows
//! are used: one small tokio runtime (two workers) and the `ide-db`
//! `DbManager` of the open project. Work runs on the runtime; results are
//! queued in an inbox and wake the UI with `App::notify`, where the panels
//! pick them up in `Panel::poll`.

use crate::model::run::Notify;
use ide_db::DbManager;
use parking_lot::Mutex;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

pub struct Engine {
    rt: tokio::runtime::Runtime,
    /// Project root → its manager (rebuilt when another project opens).
    db: Mutex<Option<(PathBuf, Arc<DbManager>)>>,
    notify: Notify,
    inbox: Mutex<Vec<(Inbox, Box<dyn std::any::Any + Send>)>>,
}

/// Who a result is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Inbox {
    Explorer,
    Output,
    Dialog,
}

static ENGINE: OnceLock<Engine> = OnceLock::new();

/// The app data directory (`%APPDATA%\Osiris`): global data sources, saved passwords, history.
pub fn data_dir() -> PathBuf {
    crate::state::data_dir().unwrap_or_else(std::env::temp_dir)
}

/// `<data>\consoles\db`: one folder of query consoles per data source (as OpenIDEA keeps them).
pub fn consoles_dir() -> PathBuf {
    data_dir().join("consoles").join("db")
}

/// The engine, starting it on first use.
pub fn engine(notify: Notify) -> &'static Engine {
    ENGINE.get_or_init(|| {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(4)
            .thread_name("osiris-db")
            .enable_all()
            .build()
            .expect("database runtime");
        Engine { rt, db: Mutex::new(None), notify, inbox: Mutex::new(Vec::new()) }
    })
}

/// The engine if it was started (never starts it).
pub fn running() -> Option<&'static Engine> {
    ENGINE.get()
}

impl Engine {
    /// The manager of the project at `root` (or the app's own folder when no project is open).
    pub fn db(&self, root: Option<&Path>) -> Arc<DbManager> {
        let root = root.map(Path::to_path_buf).unwrap_or_else(|| data_dir().join("no-project"));
        let mut g = self.db.lock();
        if let Some((r, db)) = g.as_ref()
            && *r == root
        {
            return db.clone();
        }
        let dir = data_dir();
        let _ = std::fs::create_dir_all(&dir);
        let ssh = Arc::new(ide_ssh::SshManager::new(dir.join("ssh-passwords.json")));
        let db = Arc::new(
            DbManager::new(root.clone(), dir.join("db-passwords.json"), dir.join("db-history.json"), ssh)
                .with_global_sources(dir.clone()),
        );
        if let Some((_, old)) = g.replace((root, db.clone())) {
            // Close the previous project's connections off the UI thread.
            self.rt.spawn(async move {
                for s in old.sources().unwrap_or_default() {
                    old.disconnect_source(&s.id).await;
                }
            });
        }
        db
    }

    /// Runs `f` on the runtime and posts its result to `to`.
    pub fn run<T: Send + 'static, F: Future<Output = T> + Send + 'static>(&'static self, to: Inbox, f: F) {
        self.rt.spawn(async move {
            let v = f.await;
            self.post(to, v);
        });
    }

    /// Runs `f` on the runtime without a result.
    pub fn spawn<F: Future<Output = ()> + Send + 'static>(&self, f: F) {
        self.rt.spawn(f);
    }

    pub fn post<T: Send + 'static>(&self, to: Inbox, v: T) {
        self.inbox.lock().push((to, Box::new(v)));
        (self.notify)();
    }

    /// Has the panels and the dialog look for results.
    pub fn wake(&self) {
        (self.notify)();
    }

    /// Takes the queued results for `to`.
    pub fn take(&self, to: Inbox) -> Vec<Box<dyn std::any::Any + Send>> {
        let mut g = self.inbox.lock();
        let mut out = Vec::new();
        let mut i = 0;
        while i < g.len() {
            if g[i].0 == to {
                out.push(g.remove(i).1);
            } else {
                i += 1;
            }
        }
        out
    }
}

/// An error message for the UI.
pub fn msg(e: ide_core::IdeError) -> String {
    e.message
}
