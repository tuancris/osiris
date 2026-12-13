//! Run tool window backend: starts a process, streams stdout/stderr lines
//! into a shared console buffer and wakes the UI through `notify`.

use parking_lot::Mutex;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::io::Write;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Out,
    Err,
    System,
}

pub struct Console {
    pub lines: Vec<(Stream, String)>,
    pub running: bool,
    pub title: String,
    /// Bumped whenever lines are appended, so the view can auto-scroll.
    pub revision: u64,
}

const MAX_LINES: usize = 20_000;

impl Console {
    pub fn push(&mut self, s: Stream, line: String) {
        self.lines.push((s, line));
        if self.lines.len() > MAX_LINES {
            let drop = self.lines.len() - MAX_LINES;
            self.lines.drain(..drop);
        }
        self.revision += 1;
    }
}

pub struct Runner {
    pub console: Arc<Mutex<Console>>,
    child: Arc<Mutex<Option<Child>>>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
}

pub type Notify = Arc<dyn Fn() + Send + Sync>;

impl Runner {
    pub fn new() -> Self {
        Self {
            console: Arc::new(Mutex::new(Console { lines: Vec::new(), running: false, title: String::new(), revision: 0 })),
            child: Arc::new(Mutex::new(None)),
            stdin: Arc::new(Mutex::new(None)),
        }
    }

    pub fn is_running(&self) -> bool {
        self.console.lock().running
    }

    pub fn stop(&self) {
        if let Some(c) = self.child.lock().as_mut() {
            let _ = c.kill();
        }
    }

    pub fn start(&self, title: String, program: PathBuf, args: Vec<String>, cwd: &Path, notify: Notify) {
        self.start_opts(title, program, args, cwd, &[], false, notify);
    }

    pub fn start_env(&self, title: String, program: PathBuf, args: Vec<String>, cwd: &Path, env: &[(String, String)], notify: Notify) {
        self.start_opts(title, program, args, cwd, env, false, notify);
    }

    /// Writes a line to the process's stdin (only for processes started `interactive`).
    pub fn write_line(&self, line: &str) -> bool {
        let mut g = self.stdin.lock();
        match g.as_mut() {
            Some(w) => {
                let ok = w.write_all(line.as_bytes()).and_then(|_| w.write_all(b"
")).and_then(|_| w.flush()).is_ok();
                if !ok {
                    *g = None;
                }
                ok
            }
            None => false,
        }
    }

    /// Echoes a line into the console as if typed.
    pub fn echo(&self, s: Stream, line: String) {
        self.console.lock().push(s, line);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_opts(&self, title: String, program: PathBuf, args: Vec<String>, cwd: &Path, env: &[(String, String)], interactive: bool, notify: Notify) {
        self.stop();
        *self.stdin.lock() = None;
        {
            let mut c = self.console.lock();
            c.lines.clear();
            c.title = title;
            c.running = true;
            let cmd = std::iter::once(program.to_string_lossy().into_owned()).chain(args.iter().cloned()).collect::<Vec<_>>().join(" ");
            c.push(Stream::System, cmd);
        }
        let mut cmd = Command::new(&program);
        cmd.args(&args).current_dir(cwd).stdin(if interactive { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
        cmd.env("PYTHONUNBUFFERED", "1").env("PYTHONIOENCODING", "utf-8");
        for (k, v) in env {
            cmd.env(k, v);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        match cmd.spawn() {
            Err(e) => {
                let mut c = self.console.lock();
                c.push(Stream::Err, format!("Cannot start {}: {e}", program.display()));
                c.running = false;
                drop(c);
                notify();
            }
            Ok(mut child) => {
                *self.stdin.lock() = child.stdin.take();
                let out = child.stdout.take();
                let err = child.stderr.take();
                *self.child.lock() = Some(child);
                let pump = |r: Option<Box<dyn Read + Send>>, s: Stream| {
                    let console = self.console.clone();
                    let notify = notify.clone();
                    std::thread::spawn(move || {
                        let Some(r) = r else { return };
                        let mut reader = BufReader::new(r);
                        let mut buf = Vec::new();
                        while reader.read_until(b'\n', &mut buf).map(|n| n > 0).unwrap_or(false) {
                            let line = String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_owned();
                            console.lock().push(s, line);
                            notify();
                            buf.clear();
                        }
                    })
                };
                let t1 = pump(out.map(|o| Box::new(o) as Box<dyn Read + Send>), Stream::Out);
                let t2 = pump(err.map(|e| Box::new(e) as Box<dyn Read + Send>), Stream::Err);
                let console = self.console.clone();
                let child = self.child.clone();
                std::thread::spawn(move || {
                    let _ = t1.join();
                    let _ = t2.join();
                    // Poll instead of wait(): stop() must be able to take the lock to kill.
                    let code = loop {
                        let mut guard = child.lock();
                        match guard.as_mut().map(|c| c.try_wait()) {
                            Some(Ok(Some(status))) => {
                                *guard = None;
                                break status.code();
                            }
                            Some(Ok(None)) => {}
                            _ => {
                                *guard = None;
                                break None;
                            }
                        }
                        drop(guard);
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    };
                    let mut c = console.lock();
                    c.push(Stream::System, String::new());
                    c.push(Stream::System, match code {
                        Some(code) => format!("Process finished with exit code {code}"),
                        None => "Process terminated".into(),
                    });
                    c.running = false;
                    drop(c);
                    notify();
                });
            }
        }
    }
}

/// Picks the interpreter IDEA would: the project's virtualenv, else `python` on PATH.
pub fn python_for(project: &Path) -> PathBuf {
    // Settings > Python Interpreter (per project, then global).
    for key in [format!("python.interpreter:{}", project.display()), "python.interpreter".to_string()] {
        if let Some(p) = crate::state::get(&key).map(PathBuf::from).filter(|p| p.is_file()) {
            return p;
        }
    }
    for venv in [".venv", "venv", "env", ".env"] {
        let win = project.join(venv).join("Scripts").join("python.exe");
        if win.is_file() {
            return win;
        }
        let unix = project.join(venv).join("bin").join("python");
        if unix.is_file() {
            return unix;
        }
    }
    PathBuf::from(if cfg!(windows) { "python" } else { "python3" })
}

/// The command that runs `file` in `project`: Python scripts and Odoo's `odoo-bin`,
/// Cargo projects, Node scripts; `None` when Osiris doesn't know how.
pub fn command_for(project: &Path, file: &Path) -> Option<(PathBuf, Vec<String>)> {
    let ext = file.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let name = file.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let f = file.to_string_lossy().into_owned();
    if ext == "py" || name == "odoo-bin" {
        let mut args = vec![f];
        if name == "odoo-bin" {
            for conf in ["odoo.conf", "debian/odoo.conf", "../odoo.conf"] {
                if project.join(conf).is_file() {
                    args.push("-c".into());
                    args.push(project.join(conf).to_string_lossy().into_owned());
                    break;
                }
            }
        }
        return Some((python_for(project), args));
    }
    match ext.as_str() {
        "rs" if project.join("Cargo.toml").is_file() => Some(("cargo".into(), vec!["run".into()])),
        "js" | "mjs" | "cjs" => Some(("node".into(), vec![f])),
        "ps1" => Some(("powershell".into(), vec!["-NoProfile".into(), "-File".into(), f])),
        "bat" | "cmd" => Some(("cmd".into(), vec!["/C".into(), f])),
        "sh" => Some(("bash".into(), vec![f])),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_python_and_reports_exit_code() {
        let dir = std::env::temp_dir().join("osiris-run-test");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("hello.py");
        std::fs::write(&file, "import sys\nprint('xin chao')\nprint('oops', file=sys.stderr)\nsys.exit(3)\n").unwrap();
        let (prog, args) = command_for(&dir, &file).unwrap();
        let r = Runner::new();
        r.start("hello.py".into(), prog, args, &dir, Arc::new(|| {}));
        for _ in 0..200 {
            if !r.is_running() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let c = r.console.lock();
        let text: Vec<&str> = c.lines.iter().map(|(_, l)| l.as_str()).collect();
        assert!(text.contains(&"xin chao"), "{text:?}");
        assert!(c.lines.iter().any(|(s, l)| *s == Stream::Err && l == "oops"), "{text:?}");
        assert!(text.contains(&"Process finished with exit code 3"), "{text:?}");
    }

    #[test]
    fn odoo_bin_gets_its_config() {
        let dir = std::env::temp_dir().join("osiris-odoo-test");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("odoo.conf"), "[options]\n").unwrap();
        let (_, args) = command_for(&dir, &dir.join("odoo-bin")).unwrap();
        assert_eq!(args[1], "-c");
        assert!(args[2].ends_with("odoo.conf"));
    }
}
