//! Run tool window backend: starts a process, streams stdout/stderr lines
//! into a shared console buffer and wakes the UI through `notify`.

use parking_lot::Mutex;
use std::io::Write;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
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
    pub(super) generation: u64,
    pub(super) pending: usize,
    pub title: String,
    /// Bumped whenever lines are appended, so the view can auto-scroll.
    pub revision: u64,
    /// Lines ever pushed; with `lines.len()` it gives each line a stable id across trimming and clears.
    pub pushed: usize,
    /// Size of `lines`, and the cycle buffer it is kept in (0: only the number of lines counts).
    pub chars: usize,
    pub max_chars: usize,
    /// ANSI colour runs of lines that had escape codes, by line id (see `line_id`).
    pub colors: std::collections::HashMap<usize, Vec<Span>>,
    /// The results of a run of tests.
    pub tests: Option<Box<super::tests::TestRun>>,
}

/// A colour from an SGR escape: one of the 256 xterm palette entries or 24-bit RGB (RGBA).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnsiColor {
    Index(u8),
    Rgb(u32),
}

/// Byte range of a line's text drawn in a colour.
pub type Span = (usize, usize, AnsiColor);

/// Removes escape sequences (CSI, OSC, two-byte) from `s`, returning the text and its SGR colour runs.
pub fn strip_ansi(s: &str) -> (String, Vec<Span>) {
    let mut out = String::with_capacity(s.len());
    let mut spans: Vec<Span> = Vec::new();
    let mut fg: Option<AnsiColor> = None;
    let mut bold = false;
    let mut start = 0;
    let b = s.as_bytes();
    let mut i = 0;
    let close = |spans: &mut Vec<Span>, fg: Option<AnsiColor>, start: usize, end: usize| {
        if let Some(c) = fg
            && end > start
        {
            spans.push((start, end, c));
        }
    };
    while i < b.len() {
        if b[i] != 0x1b {
            let next = s[i..].find('\x1b').map_or(s.len(), |k| i + k);
            out.push_str(&s[i..next]);
            i = next;
            continue;
        }
        match b.get(i + 1) {
            Some(b'[') => {
                let mut j = i + 2;
                while j < b.len() && !(0x40..=0x7e).contains(&b[j]) {
                    j += 1;
                }
                if j < b.len() && b[j] == b'm' {
                    close(&mut spans, fg, start, out.len());
                    start = out.len();
                    let ps: Vec<u32> = s[i + 2..j].split([';', ':']).map(|p| p.parse().unwrap_or(0)).collect();
                    let mut k = 0;
                    while k < ps.len() {
                        match ps[k] {
                            0 => {
                                fg = None;
                                bold = false;
                            }
                            1 => {
                                bold = true;
                                if let Some(AnsiColor::Index(n)) = fg
                                    && n < 8
                                {
                                    fg = Some(AnsiColor::Index(n + 8));
                                }
                            }
                            22 => bold = false,
                            n @ 30..=37 => fg = Some(AnsiColor::Index((n - 30) as u8 + if bold { 8 } else { 0 })),
                            n @ 90..=97 => fg = Some(AnsiColor::Index((n - 90) as u8 + 8)),
                            39 => fg = None,
                            38 if ps.get(k + 1) == Some(&5) => {
                                fg = ps.get(k + 2).map(|&n| AnsiColor::Index(n.min(255) as u8));
                                k += 2;
                            }
                            38 if ps.get(k + 1) == Some(&2) => {
                                let c = |o: usize| ps.get(k + o).copied().unwrap_or(0).min(255);
                                fg = Some(AnsiColor::Rgb(c(2) << 24 | c(3) << 16 | c(4) << 8 | 0xff));
                                k += 4;
                            }
                            48 if matches!(ps.get(k + 1), Some(&5)) => k += 2,
                            48 if matches!(ps.get(k + 1), Some(&2)) => k += 4,
                            _ => {}
                        }
                        k += 1;
                    }
                }
                i = (j + 1).min(b.len());
            }
            Some(b']') => {
                // OSC (titles, hyperlinks): ends at BEL or ESC \.
                let mut j = i + 2;
                while j < b.len() && b[j] != 0x07 && !(b[j] == 0x1b && b.get(j + 1) == Some(&b'\\')) {
                    j += 1;
                }
                i = if j < b.len() && b[j] == 0x07 { j + 1 } else { (j + 2).min(b.len()) };
            }
            Some(_) => i = (i + 2).min(b.len()),
            None => i += 1,
        }
        // Escape sequences are ASCII; `i` stays on a char boundary.
    }
    close(&mut spans, fg, start, out.len());
    (out, spans)
}

const MAX_LINES: usize = 20_000;

impl Console {
    pub fn push(&mut self, s: Stream, line: String) {
        let (line, spans) = if line.contains('\x1b') { strip_ansi(&line) } else { (line, Vec::new()) };
        self.pushed += 1;
        self.chars = if self.lines.is_empty() { 0 } else { self.chars } + line.len();
        if !spans.is_empty() {
            self.colors.insert(self.pushed - 1, spans);
        }
        self.lines.push((s, line));
        // A larger buffer holds more lines too.
        let most = MAX_LINES.max(self.max_chars / 50);
        // Amortize shifting the contiguous log during sustained output.
        let mut drop = if self.lines.len() > most { (self.lines.len() - most).max(256) } else { 0 };
        if self.max_chars > 0 && self.chars > self.max_chars {
            let keep = self.max_chars - self.max_chars / 16;
            let (mut n, mut left) = (0, self.chars);
            while left > keep && n + 1 < self.lines.len() {
                left = left.saturating_sub(self.lines[n].1.len());
                n += 1;
            }
            drop = drop.max(n);
        }
        if drop > 0 {
            let gone: usize = self.lines.drain(..drop).map(|l| l.1.len()).sum();
            self.chars = self.chars.saturating_sub(gone);
            let first = self.line_id(0);
            self.colors.retain(|k, _| *k >= first);
        }
        self.revision += 1;
    }

    /// Stable id of `lines[i]`, the key of `colors`.
    pub fn line_id(&self, i: usize) -> usize {
        self.pushed.saturating_sub(self.lines.len()) + i
    }
}

pub type Launch = (PathBuf, Vec<String>, PathBuf, Vec<(String, String)>);
pub struct Runner {
    pub console: Arc<Mutex<Console>>,
    children: Mutex<Vec<Arc<Mutex<Option<Child>>>>>,
    /// One kernel job per launch: Stop ends the whole tree (the java under mvnw.cmd, the
    /// program under `cargo run` or npm.cmd), not just the direct child.
    #[cfg(windows)]
    jobs: Mutex<Vec<ide_core::process::Job>>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
}

pub type Notify = Arc<dyn Fn() + Send + Sync>;

impl Runner {
    pub fn new() -> Self {
        Self {
            console: Arc::new(Mutex::new(Console {
                lines: Vec::new(),
                running: false,
                generation: 0,
                pending: 0,
                title: String::new(),
                revision: 0,
                pushed: 0,
                chars: 0,
                max_chars: 0,
                colors: Default::default(),
                tests: None,
            })),
            children: Mutex::new(Vec::new()),
            #[cfg(windows)]
            jobs: Mutex::new(Vec::new()),
            stdin: Arc::new(Mutex::new(None)),
        }
    }

    pub fn is_running(&self) -> bool {
        self.console.lock().running
    }

    pub fn stop(&self) {
        #[cfg(windows)]
        for job in self.jobs.lock().iter() {
            job.terminate();
        }
        for handle in self.children.lock().iter() {
            if let Some(c) = handle.lock().as_mut() {
                #[cfg(target_os = "macos")]
                if let Ok(group) = i32::try_from(c.id()) {
                    // The child was started as leader of its own process group.
                    unsafe { libc::kill(-group, libc::SIGKILL) };
                }
                let _ = c.kill();
            }
        }
    }

    pub fn start(&self, title: String, program: PathBuf, args: Vec<String>, cwd: &Path, notify: Notify) {
        self.start_opts(title, program, args, cwd, &[], false, notify);
    }

    pub fn start_env(
        &self,
        title: String,
        program: PathBuf,
        args: Vec<String>,
        cwd: &Path,
        env: &[(String, String)],
        notify: Notify,
    ) {
        self.start_opts(title, program, args, cwd, env, false, notify);
    }

    /// Writes a line to the process's stdin (only for processes started `interactive`).
    pub fn write_line(&self, line: &str) -> bool {
        let mut g = self.stdin.lock();
        match g.as_mut() {
            Some(w) => {
                let ok = w
                    .write_all(line.as_bytes())
                    .and_then(|_| {
                        w.write_all(
                            b"
",
                        )
                    })
                    .and_then(|_| w.flush())
                    .is_ok();
                if !ok {
                    *g = None;
                }
                ok
            }
            None => false,
        }
    }

    /// True while the running process has an open stdin the console can type into.
    pub fn accepts_input(&self) -> bool {
        self.stdin.lock().is_some() && self.is_running()
    }

    /// Send EOF (Ctrl+D in OpenIDEA's console): closes the process's stdin.
    pub fn close_stdin(&self) {
        *self.stdin.lock() = None;
    }

    /// Echoes a line into the console as if typed.
    pub fn echo(&self, s: Stream, line: String) {
        self.console.lock().push(s, line);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_opts(
        &self,
        title: String,
        program: PathBuf,
        args: Vec<String>,
        cwd: &Path,
        env: &[(String, String)],
        interactive: bool,
        notify: Notify,
    ) {
        self.launch(title, vec![(String::new(), (program, args, cwd.into(), env.to_vec()))], interactive, notify)
    }

    pub fn launch(&self, title: String, jobs: Vec<(String, Launch)>, interactive: bool, notify: Notify) {
        self.configured(title, jobs, interactive, notify, &[], Path::new("."))
    }
    pub fn configured(
        &self,
        title: String,
        jobs: Vec<(String, Launch)>,
        interactive: bool,
        notify: Notify,
        configs: &[super::runconfig::RunConfig],
        root: &Path,
    ) {
        self.stop();
        self.children.lock().clear();
        let generation;
        *self.stdin.lock() = None;
        {
            let mut c = self.console.lock();
            c.lines.clear();
            c.colors.clear();
            c.tests = None;
            c.title = title;
            c.generation += 1;
            generation = c.generation;
            c.pending = jobs.len();
            c.running = c.pending > 0;
        }
        let single = jobs.len() == 1;
        for (name, (program, args, cwd, env)) in jobs {
            let config = configs.iter().find(|c| c.name == name);
            let path = |k: &str| {
                config.and_then(|c| c.values.get(k)).filter(|s| !s.trim().is_empty()).map(|s| root.join(s.trim()))
            };
            let files = (|| -> std::io::Result<_> {
                let input = path("$stdin").map(std::fs::File::open).transpose()?;
                let output = path("$output")
                    .map(|p| std::fs::OpenOptions::new().create(true).append(true).open(p))
                    .transpose()?;
                Ok((input, output.map(|f| Arc::new(Mutex::new(f)))))
            })();
            let (input, output) = match files {
                Ok(f) => f,
                Err(e) => {
                    let mut c = self.console.lock();
                    c.push(Stream::Err, format!("{name}: {e}"));
                    c.pending -= 1;
                    c.running = c.pending > 0;
                    drop(c);
                    notify();
                    continue;
                }
            };
            let sdk_root = if root.is_absolute() { root } else { &cwd };
            let program = sdk_program(sdk_root, program);
            let prefix = if name.is_empty() || configs.len() == 1 { String::new() } else { format!("[{name}] ") };
            let notify = notify.clone();
            {
                let mut c = self.console.lock();
                let cmd = std::iter::once(program.to_string_lossy().into_owned())
                    .chain(args.iter().cloned())
                    .collect::<Vec<_>>()
                    .join(" ");
                c.push(Stream::System, format!("{prefix}{cmd}"));
            }
            let mut launch = (program, args, cwd.clone(), env);
            if single && let Some(tests) = super::tests::prepare(&mut launch) {
                self.console.lock().tests = Some(Box::new(tests));
            }
            let (program, args, _, env) = launch;
            // CreateProcess does not search PATHEXT for Windows package-manager shims.
            #[cfg(windows)]
            let program = match program.to_str() {
                Some(name @ ("npm" | "pnpm" | "yarn" | "mvn" | "gradle" | "composer"))
                    if std::env::var_os("PATH").is_some_and(|paths| {
                        std::env::split_paths(&paths).any(|dir| dir.join(format!("{name}.cmd")).is_file())
                    }) =>
                {
                    PathBuf::from(format!("{name}.cmd"))
                }
                _ => program,
            };
            let mut cmd = Command::new(&program);
            if config.is_some_and(|c| c.values.contains_key("$noSystemEnv")) {
                // Without the system variables, except those Windows itself needs to start a process.
                cmd.env_clear();
                for k in ["SystemRoot", "SystemDrive", "windir"] {
                    if let Some(v) = std::env::var_os(k) {
                        cmd.env(k, v);
                    }
                }
            }
            sdk_env(&mut cmd, sdk_root);
            cmd.args(&args)
                .current_dir(&cwd)
                .stdin(if let Some(f) = input {
                    Stdio::from(f)
                } else if interactive {
                    Stdio::piped()
                } else {
                    Stdio::null()
                })
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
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
            #[cfg(target_os = "macos")]
            {
                use std::os::unix::process::CommandExt;
                cmd.process_group(0);
            }
            match cmd.spawn() {
                Err(e) => {
                    let mut c = self.console.lock();
                    c.tests = None;
                    c.push(Stream::Err, format!("{prefix}Cannot start {}: {e}", program.display()));
                    c.pending -= 1;
                    c.running = c.pending > 0;
                    drop(c);
                    notify();
                }
                Ok(mut child) => {
                    *self.stdin.lock() = child.stdin.take();
                    let out = child.stdout.take();
                    let err = child.stderr.take();
                    #[cfg(windows)]
                    if let Some(job) = ide_core::process::Job::for_child(&child) {
                        self.jobs.lock().push(job);
                    }
                    let child = Arc::new(Mutex::new(Some(child)));
                    self.children.lock().push(child.clone());
                    let pump = |r: Option<Box<dyn Read + Send>>, s: Stream| {
                        let console = self.console.clone();
                        let prefix = prefix.clone();
                        let mut output = output.clone();
                        let notify = notify.clone();
                        std::thread::spawn(move || {
                            let Some(r) = r else { return };
                            let mut reader = BufReader::new(r);
                            let mut buf = Vec::new();
                            while reader.read_until(b'\n', &mut buf).map(|n| n > 0).unwrap_or(false) {
                                if let Some(e) = output.as_ref().and_then(|f| f.lock().write_all(&buf).err()) {
                                    console.lock().push(Stream::Err, format!("Log: {e}"));
                                    output = None;
                                }
                                let line = String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_owned();
                                {
                                    let mut c = console.lock();
                                    if c.generation != generation {
                                        break;
                                    }
                                    let line = match c.tests.as_mut() {
                                        Some(t) => t.feed(s, line),
                                        None => Some(line),
                                    };
                                    if let Some(line) = line {
                                        c.push(s, format!("{prefix}{line}"));
                                    }
                                }
                                notify();
                                buf.clear();
                            }
                        })
                    };
                    let t1 = pump(out.map(|o| Box::new(o) as Box<dyn Read + Send>), Stream::Out);
                    let t2 = pump(err.map(|e| Box::new(e) as Box<dyn Read + Send>), Stream::Err);
                    let console = self.console.clone();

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
                        if c.generation != generation {
                            return;
                        }
                        for (s, line) in c.tests.as_mut().map(|t| t.finish(code)).unwrap_or_default() {
                            c.push(s, line);
                        }
                        c.push(Stream::System, String::new());
                        c.push(
                            Stream::System,
                            match code {
                                Some(code) => format!("{prefix}Process finished with exit code {code}"),
                                None => format!("{prefix}Process terminated"),
                            },
                        );
                        c.pending -= 1;
                        c.running = c.pending > 0;
                        drop(c);
                        notify();
                    });
                }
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
            let script_dir = file.parent().unwrap_or(project);
            for conf in [
                project.join("odoo.conf"),
                project.join("conf/odoo.conf"),
                script_dir.join("odoo.conf"),
                script_dir.join("../conf/odoo.conf"),
                script_dir.join("../odoo.conf"),
                script_dir.join("debian/odoo.conf"),
            ] {
                if conf.is_file() {
                    args.push("-c".into());
                    args.push(conf.to_string_lossy().into_owned());
                    break;
                }
            }
        }
        return Some((python_for(project), args));
    }
    let sdk = |name: &str| sdk_path(project, name).unwrap_or_else(|| name.into());
    match ext.as_str() {
        "rs" if project.join("Cargo.toml").is_file() => Some((sdk("cargo"), vec!["run".into()])),
        "js" | "mjs" | "cjs" => Some((sdk("node"), vec![f])),
        "java" => Some((sdk("java"), vec![f])),
        "jar" => Some((sdk("java"), vec!["-jar".into(), f])),
        "php" => Some(("php".into(), vec![f])),
        "rb" => Some(("ruby".into(), vec![f])),
        "go" => Some((sdk("go"), vec!["run".into(), f])),
        "lua" => Some(("lua".into(), vec![f])),
        "pl" => Some(("perl".into(), vec![f])),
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
    fn ansi_is_stripped_into_colour_runs() {
        // Odoo / pytest style: level in colour, reset, then Vietnamese text.
        let (txt, spans) = strip_ansi("2026 \x1b[1;32mINFO\x1b[0m hrm: Đã tải \x1b[38;5;196mlỗi\x1b[39m xong\x1b]0;title\x07!");
        assert_eq!(txt, "2026 INFO hrm: Đã tải lỗi xong!");
        assert_eq!(spans.len(), 2);
        assert_eq!(&txt[spans[0].0..spans[0].1], "INFO");
        assert_eq!(spans[0].2, AnsiColor::Index(10));
        assert_eq!(&txt[spans[1].0..spans[1].1], "lỗi");
        assert_eq!(spans[1].2, AnsiColor::Index(196));
        let (txt, spans) = strip_ansi("\x1b[38;2;1;2;3mT\x1b[K\x1b[");
        assert_eq!(txt, "T");
        assert_eq!(spans, vec![(0, 1, AnsiColor::Rgb(0x010203ff))]);
        let mut c = Console { lines: vec![], running: false, generation: 0, pending: 0, title: String::new(), revision: 0, pushed: 0, chars: 0, max_chars: 0, colors: Default::default(), tests: None };
        c.push(Stream::Out, "plain".into());
        c.push(Stream::Err, "\x1b[31mE\x1b[0m".into());
        assert_eq!(c.lines[1].1, "E");
        assert!(c.colors.contains_key(&c.line_id(1)) && !c.colors.contains_key(&c.line_id(0)));
        // A clear from outside keeps ids unique: the next line has no stale colour.
        c.lines.clear();
        c.push(Stream::Out, "after".into());
        assert!(!c.colors.contains_key(&c.line_id(0)));
    }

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

#[test]
fn compound_stop_restart_and_failed_spawn() {
    let r = Runner::new();
    let dir = std::env::temp_dir();
    let job = |name: &str, script: &str| {
        (name.to_owned(), (python_for(&dir), vec!["-c".into(), script.into()], dir.clone(), vec![]))
    };
    let notify: Notify = Arc::new(|| {});
    let wait = |pred: &dyn Fn() -> bool| {
        for _ in 0..250 {
            if pred() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        r.stop();
        panic!("timeout");
    };
    let slow = "import time; print('ready',flush=True);time.sleep(10)";
    r.launch("group".into(), vec![job("a", slow), job("b", slow)], false, notify.clone());
    wait(&|| r.console.lock().lines.iter().filter(|(_, l)| l.ends_with("] ready")).count() == 2);
    r.stop();
    wait(&|| !r.is_running());
    r.launch("old".into(), vec![job("old", slow)], false, notify.clone());
    let mut bad = job("bad", "");
    bad.1.0 = dir.join("osiris-missing-command-12345.exe");
    r.launch("new".into(), vec![bad, job("ok", "print(123)")], false, notify);
    wait(&|| !r.is_running());
    let c = r.console.lock();
    assert!(c.lines.iter().any(|(_, l)| l == "[ok] 123"));
    assert!(c.lines.iter().any(|(_, l)| l.starts_with("[bad] Cannot start")));
    assert!(!c.lines.iter().any(|(_, l)| l.starts_with("[old]")));
}

#[test]
#[ignore = "requires JDK 11+, PHP, Node, npm, Ruby, Go, .NET 8 SDK and Cargo on PATH"]
fn polyglot_live() {
    let tmp = tempfile::Builder::new().prefix("osiris live ").tempdir().unwrap();
    let dir = tmp.path();
    let selected = std::env::var("OSIRIS_SMOKE_LANGUAGES").ok();
    let includes = |language: &str| selected.as_deref().is_none_or(|list| list.split(',').any(|item| item.trim() == language));
    let mut exercised = 0;
    let run = |prog: PathBuf, args: Vec<String>| {
        let r = Runner::new();
        r.start("smoke".into(), prog.clone(), args, &dir, Arc::new(|| {}));
        for _ in 0..1200 {
            if !r.is_running() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        if r.is_running() {
            r.stop();
            panic!("timeout {prog:?}")
        }
        let c = r.console.lock();
        for expected in ["probe42", "Process finished with exit code 0"] {
            assert!(
                c.lines.iter().any(|(_, l)| l.trim() == expected),
                "{prog:?}: {:?}",
                c.lines.iter().map(|x| &x.1).collect::<Vec<_>>()
            );
        }
    };
    for (name, src) in [
        ("Main.java", r#"class Main { public static void main(String[] a){System.out.println("probe42");} }"#),
        ("test script.php", r#"<?php echo "probe42\n";"#),
        ("test script.js", "console.log('probe42')"),
        ("test script.rb", "puts 'probe42'"),
        ("test.mjs", "console.log('probe42')"),
        ("test.cjs", "console.log('probe42')"),
        ("test.py", "print('probe42')"),
        ("main.go", "package main\nimport \"fmt\"\nfunc main(){fmt.Println(\"probe42\")}"),
        ("main.rs", "fn main(){println!(\"probe42\");}"),
    ] {
        if !includes(name.rsplit_once('.').unwrap().1) {
            continue;
        }
        eprintln!("Run fixture {name}");
        exercised += 1;
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname='probe'\nversion='0.1.0'\n[[bin]]\nname='probe'\npath='main.rs'\n",
        )
        .unwrap();
        let file = dir.join(name);
        std::fs::write(&file, src).unwrap();
        let (exe, args) = command_for(&dir, &file).unwrap();
        run(exe, args);
    }
    if includes("npm") {
        exercised += 1;
        std::fs::write(dir.join("package.json"), r#"{"scripts":{"build":"node test.cjs"}}"#).unwrap();
        run("npm".into(), vec!["run".into(), "build".into()]);
    }
    if includes("dotnet") {
        exercised += 1;
        std::fs::write(
            dir.join("probe.csproj"),
            r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><OutputType>Exe</OutputType><TargetFramework>net8.0</TargetFramework><NuGetAudit>false</NuGetAudit></PropertyGroup></Project>"#,
        ).unwrap();
        std::fs::write(dir.join("Program.cs"), r#"System.Console.WriteLine("probe" + (41 + 1));"#).unwrap();
        run("dotnet".into(), vec!["run".into(), "--disable-build-servers".into(), "--project".into(), "probe.csproj".into()]);
    }
    assert!(exercised > 0, "no smoke fixtures selected");
}

#[test]
fn bounded_console_preserves_tail() {
    let r = Runner::new();
    let mut c = r.console.lock();
    for i in 0..100_000 {
        c.push(Stream::Out, i.to_string());
    }
    assert!((MAX_LINES - 255..=MAX_LINES).contains(&c.lines.len()));
    assert_eq!(c.revision, 100_000);
    assert_eq!(c.lines.last().unwrap().1, "99999");
}

pub fn sdk_path(cwd:&Path,name:&str)->Option<PathBuf>{
    // Explorer's "Copy as path" adds quotes; an uninstalled SDK falls back to PATH instead of
    // breaking every Run and Debug.
    cwd.ancestors().find_map(|root|crate::state::get(&format!("sdk.{name}:{}",root.display())))
        .map(|v|PathBuf::from(v.trim().trim_matches('"')))
        .filter(|p|p.is_absolute()&&p.is_file())
}
pub fn sdk_env(cmd:&mut std::process::Command,cwd:&Path){
    let mut dirs=vec![];
    for name in ["java","go","node","cargo"]{
        if let Some(path)=sdk_path(cwd,name) && let Some(bin)=path.parent() && bin.is_absolute(){
            // Only a real JDK/JRE layout is a JAVA_HOME (not the Oracle javapath shim folder).
            if name=="java" && let Some(home)=bin.parent() && (home.join("release").is_file()||home.join("lib").is_dir()){cmd.env("JAVA_HOME",home);}
            if name=="cargo"{cmd.env("CARGO",&path);}
            dirs.push(bin.to_owned());
        }
    }
    if !dirs.is_empty(){
        dirs.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
        if let Ok(paths)=std::env::join_paths(dirs){cmd.env("PATH",paths);}
    }
}

fn sdk_program(root: &Path, program: PathBuf) -> PathBuf {
    let Some(name) = program.to_str() else { return program };
    let name = name.strip_suffix(".exe").unwrap_or(name);
    let selected = match name {
        "java" | "go" | "node" | "cargo" => sdk_path(root, name),
        "rustc" => sdk_sibling(root, "cargo", "rustc"),
        "javac" => sdk_sibling(root, "java", "javac"),
        #[cfg(windows)]
        "npm" | "npx" => sdk_path(root, "node")
            .map(|p| p.with_file_name(format!("{name}.cmd"))).filter(|p| p.is_file()),
        _ => None,
    };
    selected.unwrap_or(program)
}

pub fn sdk_sibling(root: &Path, sdk: &str, name: &str) -> Option<PathBuf> {
    sdk_path(root, sdk)
        .map(|path| path.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
        .filter(|p| p.is_file())
}

#[test]
fn sdk_inheritance_and_explicit_override() {
    let root = std::env::temp_dir().join(format!("osiris-sdk-{}", std::process::id()));
    let nested = root.join("module");
    let java = root.join("jdk 21/bin/java.exe");
    std::fs::create_dir_all(java.parent().unwrap()).unwrap();
    std::fs::write(&java, b"").unwrap();
    std::fs::write(root.join("jdk 21/release"), b"").unwrap();
    let key = format!("sdk.java:{}", root.display());
    crate::state::set(&key, &java.to_string_lossy());
    let selected = sdk_program(&nested, "java".into());
    let explicit = sdk_program(&nested, root.join("other/java.exe"));
    let mut cmd = Command::new("test");
    sdk_env(&mut cmd, &nested);
    crate::state::set(&key, "");
    assert_eq!(selected, java);
    assert_eq!(explicit, root.join("other/java.exe"));
    assert!(cmd.get_envs().any(|(k,v)| k == "JAVA_HOME" && v == Some(root.join("jdk 21").as_os_str())));
    assert_eq!(sdk_program(&nested, "java".into()), PathBuf::from("java"));
    // A quoted path is accepted; a path to a removed SDK falls back to PATH.
    crate::state::set(&key, &format!("\"{}\"", java.display()));
    assert_eq!(sdk_program(&nested, "java".into()), java);
    crate::state::set(&key, &root.join("gone/java.exe").to_string_lossy());
    assert_eq!(sdk_program(&nested, "java".into()), PathBuf::from("java"));
    crate::state::set(&key, "");
    let _ = std::fs::remove_dir_all(&root);
}
#[cfg(windows)]
#[test]
fn stop_ends_the_whole_process_tree() {
    // cmd.exe is the direct child; ping is its child and holds the output pipes, as java does
    // under mvnw.cmd. Killing only cmd.exe left the run "running" until ping finished (30 s).
    let runner = Runner::new();
    let dir = std::env::temp_dir();
    runner.start("tree".into(), "cmd.exe".into(), vec!["/c".into(), "ping -n 30 127.0.0.1".into()], &dir, Arc::new(|| {}));
    let wait = |want: bool| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while runner.is_running() != want && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        runner.is_running() == want
    };
    assert!(wait(true));
    std::thread::sleep(std::time::Duration::from_millis(500));
    let stopped = std::time::Instant::now();
    runner.stop();
    assert!(wait(false), "the run kept going after Stop");
    assert!(stopped.elapsed() < std::time::Duration::from_secs(5));
}
