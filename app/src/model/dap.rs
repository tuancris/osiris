//! Debug Adapter Protocol client. Adapters are launched on demand only.

use super::run::{Console, Notify, Stream};
use super::wire::Wire;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Starting,
    Running,
    Stopped,
    Ended,
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub id: i64,
    pub name: String,
    pub path: Option<PathBuf>,
    /// 1-based, as the adapter reports it.
    pub line: u32,
}

#[derive(Clone, Debug)]
pub struct Var {
    pub name: String,
    pub value: String,
    pub ty: String,
    pub reference: i64,
}

pub struct VarRow {
    pub depth: usize,
    pub key: String,
    pub name: String,
    pub value: String,
    pub ty: String,
    pub has_children: bool,
    pub expanded: bool,
    pub scope: bool,
}

#[derive(Debug, PartialEq)]
pub enum Event {
    /// Execution stopped here (0-based line).
    Stopped {
        path: Option<PathBuf>,
        line: usize,
    },
    Continued,
    Ended,
    Error(String),
}

enum Req {
    Initialize,
    Launch,
    StackTrace,
    Scopes,
    Variables(i64),
    Evaluate(usize),
    Repl,
    Threads,
    Other,
}

pub type Breakpoints = BTreeMap<PathBuf, BTreeSet<usize>>;

pub struct Dap {
    wire: Wire,
    parent: Option<Wire>,
    seq: i64,
    pending: HashMap<i64, Req>,
    pub state: State,
    pub console: Arc<Mutex<Console>>,
    launch: Value,
    configured: bool,
    breakpoints: Breakpoints,
    pub thread: Option<i64>,
    pub threads: Vec<(i64, String)>,
    pub frames: Vec<Frame>,
    pub frame: usize,
    pub stop_reason: String,
    pub scopes: Vec<(String, i64)>,
    vars: HashMap<i64, Vec<Var>>,
    requested: HashSet<i64>,
    /// Expanded nodes by name path ("Locals/self/env"), kept across steps.
    pub expanded: HashSet<String>,
    pub watches: Vec<(String, Option<Var>)>,
    partial: String,
    started_ok: bool,
    pub adapter_python: PathBuf,
}

impl Dap {
    /// Starts debugpy's adapter with `python` and launches `program args` in `cwd`.
    pub fn start_python(
        python: &Path,
        program: &Path,
        args: &[String],
        cwd: &Path,
        breakpoints: Breakpoints,
        notify: Notify,
    ) -> std::io::Result<Dap> {
        Self::configured(python, program, args, cwd, breakpoints, notify, &[], false, true, None)
    }
    pub fn configured(
        python: &Path,
        program: &Path,
        args: &[String],
        cwd: &Path,
        breakpoints: Breakpoints,
        notify: Notify,
        env: &[(String, String)],
        module: bool,
        just_my_code: bool,
        adapter: Option<&Path>,
    ) -> std::io::Result<Dap> {
        let wire = Wire::spawn(
            adapter.unwrap_or(python),
            &["-m".into(), "debugpy.adapter".into()],
            cwd,
            &[("PYTHONIOENCODING", "utf-8".into())],
            notify,
        )?;
        let title = program.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let console = Arc::new(Mutex::new(Console {
            lines: Vec::new(),
            running: true,
            generation: 0,
            pending: 0,
            title,
            revision: 0,
        }));
        console
            .lock()
            .push(Stream::System, format!("{} -m debugpy {} {}", python.display(), program.display(), args.join(" ")));
        let mut launch = json!({
            "name": "Osiris",
            "type": "python",
            "request": "launch",
            "program": program.to_string_lossy(),
            "args": args,
            "cwd": cwd.to_string_lossy(),
            "python": [python.to_string_lossy()],
            "console": "internalConsole",
            "justMyCode": just_my_code,
            "redirectOutput": true,
            "showReturnValue": true,
            "env": { "PYTHONUNBUFFERED": "1", "PYTHONIOENCODING": "utf-8" }
        });
        if module {
            launch.as_object_mut().unwrap().remove("program");
            launch["module"] = json!(program.to_string_lossy());
        }
        for (k, v) in env {
            launch["env"][k.as_str()] = json!(v);
        }
        Self::begin(wire, launch, breakpoints, console, python, "debugpy")
    }
    pub fn compiled(
        program: &Path,
        args: &[String],
        env: &[(String, String)],
        cwd: &Path,
        breakpoints: Breakpoints,
        notify: Notify,
    ) -> std::io::Result<Dap> {
        let ext = program.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        let (id, exe) = match ext.as_str() {
            "go" => ("go", "dlv.exe"),
            "dll" => ("coreclr", "netcoredbg.exe"),
            "rb" => ("rdbg", "ruby.exe"),
            "php" => ("php", "node.exe"),
            "java" => ("java", "java.exe"),
            "exe" => ("lldb", "codelldb.exe"),
            "js" | "mjs" | "cjs" | "ts" | "mts" | "cts" => ("pwa-node", "node.exe"),
            _ => return Err(std::io::Error::other("Unsupported debug target")),
        };
        let mut classes = None;
        let wire = match id {
            "rdbg" => {
                let mut argv = vec!["-rdebug/open".into(), "--".into(), program.display().to_string()];
                argv.extend_from_slice(args);
                Wire::spawn(
                    Path::new(exe),
                    &argv,
                    cwd,
                    &[("RUBY_DEBUG_HOST", "127.0.0.1".into()), ("RUBY_DEBUG_PORT", "0".into())],
                    notify,
                )
            }
            "php" => {
                let adapter = std::env::var_os("OSIRIS_PHP_DEBUG")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute() && p.is_file())
                    .ok_or_else(|| std::io::Error::other("Set OSIRIS_PHP_DEBUG to the full path of out/phpDebug.js"))?;
                Wire::spawn(Path::new(exe), &[adapter.display().to_string()], cwd, &[], notify)
            }
            "java" => {
                let home = std::env::var_os("OSIRIS_JAVA_DEBUG")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute() && p.join("OsirisJava.class").is_file())
                    .ok_or_else(|| {
                        std::io::Error::other("Set OSIRIS_JAVA_DEBUG to the compiled OsirisJava adapter directory")
                    })?;
                let out = std::env::temp_dir().join(format!("osiris-java-{}", super::runconfig::fresh_id()));
                let cp = std::env::join_paths([home.clone(), home.join("*")]).map_err(std::io::Error::other)?;
                classes = Some(out.clone());
                Wire::spawn(
                    Path::new(exe),
                    &["-cp".into(), cp.to_string_lossy().into_owned(), "OsirisJava".into()],
                    cwd,
                    // The JDK 21 Windows launcher converts argv through the system code page.
                    &[
                        ("OSIRIS_JAVA_SOURCE", program.display().to_string()),
                        ("OSIRIS_JAVA_CLASSES", out.display().to_string()),
                    ],
                    notify,
                )
            }
            "go" => Wire::delve(cwd, notify),
            "lldb" => Wire::native(cwd, notify),
            "pwa-node" => {
                let server = std::env::var_os("OSIRIS_JS_DEBUG")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute() && p.is_file())
                    .or_else(|| {
                        std::env::split_paths(&std::env::var_os("PATH")?)
                            .filter(|p| p.is_absolute())
                            .map(|p| p.join("dapDebugServer.js"))
                            .find(|p| p.is_file())
                    })
                    .ok_or_else(|| {
                        std::io::Error::other("Set OSIRIS_JS_DEBUG to the full path of js-debug/src/dapDebugServer.js")
                    })?;
                Wire::spawn(
                    Path::new(exe),
                    &[server.display().to_string(), "0".into(), "127.0.0.1".into()],
                    cwd,
                    &[],
                    notify,
                )
            }
            _ => Wire::spawn(Path::new(exe), &["--interpreter=vscode".into()], cwd, &[], notify),
        }
        .map_err(|e| std::io::Error::new(e.kind(), format!("{exe}: {e}")))?;
        let mut launch = json!({"name":"Osiris","type":id,"request":"launch","program":program,"args":args,"cwd":cwd,"stopAtEntry":false});
        let mut breakpoints = breakpoints;
        if let Some(out) = classes {
            breakpoints.retain(|p, _| p == program);
            breakpoints.entry(program.to_owned()).or_default();
            launch = json!({"name":"Osiris","type":"java","request":"launch","mainClass":program.file_stem().unwrap().to_string_lossy(),"cwd":cwd,"classPaths":[out],"sourcePaths":[program.parent()],"console":"internalConsole","stopOnEntry":false});
        }
        if id == "php" {
            launch["port"] = json!(0);
            launch["hostname"] = json!("127.0.0.1");
            launch["runtimeArgs"] = json!(["-dxdebug.start_with_request=yes", "-dxdebug.client_host=127.0.0.1"]);
            launch["env"] = json!({"XDEBUG_MODE":"debug","XDEBUG_CONFIG":"client_port=${port}"});
        }
        if id == "lldb" {
            launch["terminal"] = json!("console");
        }
        if id == "pwa-node" {
            launch["console"] = json!("internalConsole");
            launch["autoAttachChildProcesses"] = json!(false);
            if matches!(ext.as_str(), "ts" | "mts" | "cts") {
                launch["runtimeArgs"] = json!(["--experimental-strip-types"]);
            }
        }
        if id == "go" {
            launch["mode"] = json!("debug");
            launch["outputMode"] = json!("remote");
        }
        for (k, v) in env {
            launch["env"][k] = json!(v);
        }
        let console = Arc::new(Mutex::new(Console {
            lines: Vec::new(),
            running: true,
            generation: 0,
            pending: 0,
            title: program.display().to_string(),
            revision: 0,
        }));
        console.lock().push(Stream::System, format!("{exe} {}", program.display()));
        Self::begin(wire, launch, breakpoints, console, Path::new(exe), id)
    }
    fn begin(
        wire: Wire,
        launch: Value,
        breakpoints: Breakpoints,
        console: Arc<Mutex<Console>>,
        python: &Path,
        id: &str,
    ) -> std::io::Result<Dap> {
        let mut expanded = HashSet::new();
        expanded.insert("Locals".to_owned());
        let mut d = Dap {
            wire,
            parent: None,
            seq: 1,
            pending: HashMap::new(),
            state: State::Starting,
            console,
            launch,
            configured: false,
            breakpoints,
            thread: None,
            threads: Vec::new(),
            frames: Vec::new(),
            frame: 0,
            stop_reason: String::new(),
            scopes: Vec::new(),
            vars: HashMap::new(),
            requested: HashSet::new(),
            expanded,
            watches: Vec::new(),
            partial: String::new(),
            started_ok: false,
            adapter_python: python.to_path_buf(),
        };
        d.request(
            "initialize",
            json!({
                "clientID": "osiris", "clientName": "Osiris", "adapterID": id, "locale": "en",
                "linesStartAt1": true, "columnsStartAt1": true, "pathFormat": "path",
                "supportsStartDebuggingRequest": id=="pwa-node", "supportsVariableType": true, "supportsVariablePaging": false, "supportsRunInTerminalRequest": false,
                "supportsProgressReporting": false, "supportsInvalidatedEvent": false
            }),
            Req::Initialize,
        );
        Ok(d)
    }

    fn request(&mut self, command: &str, arguments: Value, req: Req) -> i64 {
        let seq = self.seq;
        self.seq += 1;
        self.pending.insert(seq, req);
        self.wire.send(&json!({ "seq": seq, "type": "request", "command": command, "arguments": arguments }));
        seq
    }

    pub fn is_active(&self) -> bool {
        self.state != State::Ended
    }

    fn sys(&self, s: impl Into<String>) {
        self.console.lock().push(Stream::System, s.into());
    }

    // ------------------------------------------------------------- controls

    pub fn resume(&mut self) {
        if let Some(t) = self.thread.filter(|_| self.state == State::Stopped) {
            self.request("continue", json!({ "threadId": t }), Req::Other);
            self.running();
        }
    }

    fn step(&mut self, cmd: &str) {
        if let Some(t) = self.thread.filter(|_| self.state == State::Stopped) {
            self.request(cmd, json!({ "threadId": t }), Req::Other);
            self.running();
        }
    }

    pub fn step_over(&mut self) {
        self.step("next");
    }
    pub fn step_into(&mut self) {
        self.step("stepIn");
    }
    pub fn step_out(&mut self) {
        self.step("stepOut");
    }

    pub fn pause(&mut self) {
        if self.state == State::Running {
            let t = self.thread.or_else(|| self.threads.first().map(|t| t.0)).unwrap_or(0);
            self.request("pause", json!({ "threadId": t }), Req::Other);
        }
    }

    pub fn stop(&mut self) {
        if self.state != State::Ended {
            // The adapter ends the debuggee; Wire::shutdown kills the adapter if it lingers.
            self.request("disconnect", json!({ "terminateDebuggee": true, "restart": false }), Req::Other);
            self.finish("Process terminated".into());
        }
    }

    fn running(&mut self) {
        self.state = State::Running;
        self.pending
            .retain(|_, req| !matches!(req, Req::StackTrace | Req::Scopes | Req::Variables(_) | Req::Evaluate(_)));
        self.frames.clear();
        for (_, value) in &mut self.watches {
            *value = None;
        }
        self.scopes.clear();
        self.vars.clear();
        self.requested.clear();
    }

    fn finish(&mut self, msg: String) {
        if self.state == State::Ended {
            return;
        }
        self.state = State::Ended;
        self.frames.clear();
        for (_, value) in &mut self.watches {
            *value = None;
        }
        self.scopes.clear();
        self.vars.clear();
        {
            let mut c = self.console.lock();
            if !self.partial.is_empty() {
                let p = std::mem::take(&mut self.partial);
                c.push(Stream::Out, p);
            }
            c.push(Stream::System, String::new());
            c.push(Stream::System, msg);
            c.running = false;
        }
        self.wire.shutdown();
        if let Some(p) = self.parent.take() {
            p.shutdown();
        }
    }

    pub fn select_frame(&mut self, i: usize) -> Option<(Option<PathBuf>, usize)> {
        let f = self.frames.get(i)?.clone();
        self.frame = i;
        self.pending.retain(|_, r| !matches!(r, Req::Scopes | Req::Variables(_) | Req::Evaluate(_)));
        for (_, value) in &mut self.watches {
            *value = None;
        }
        self.scopes.clear();
        self.vars.clear();
        self.requested.clear();
        self.request("scopes", json!({ "frameId": f.id }), Req::Scopes);
        self.refresh_watches();
        Some((f.path, f.line.saturating_sub(1) as usize))
    }

    /// Sends a file's breakpoints (all of them, as DAP wants).
    pub fn set_breakpoints(&mut self, path: &Path, lines: &BTreeSet<usize>) {
        if self.launch["type"] == "java" && !self.breakpoints.contains_key(path) {
            return;
        }
        self.breakpoints.insert(path.to_path_buf(), lines.clone());
        if self.configured {
            self.send_breakpoints(path.to_path_buf(), lines.clone());
        }
    }

    fn send_breakpoints(&mut self, path: PathBuf, lines: BTreeSet<usize>) {
        // netcoredbg on Windows compares against the PDB path. Mixed separators
        // can give a successful launch with a silently unbound breakpoint.
        #[cfg(windows)]
        let native;
        #[cfg(windows)]
        let path = if self.launch["type"] == "coreclr" {
            native = PathBuf::from(path.to_string_lossy().replace('/', "\\"));
            native
        } else {
            path
        };
        let bps: Vec<Value> = lines.iter().map(|l| json!({ "line": l + 1 })).collect();
        self.request("setBreakpoints", json!({ "source": { "path": path.to_string_lossy(), "name": path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }, "breakpoints": bps, "sourceModified": false }), Req::Other);
    }

    pub fn add_watch(&mut self, expr: String) {
        if expr.trim().is_empty() {
            return;
        }
        self.watches.push((expr, None));
        self.refresh_watches();
    }

    pub fn remove_watch(&mut self, i: usize) {
        if i < self.watches.len() {
            self.pending.retain(|_, r| !matches!(r, Req::Evaluate(_)));
            self.watches.remove(i);
            self.refresh_watches();
        }
    }

    fn refresh_watches(&mut self) {
        let Some(frame) = self.frames.get(self.frame).map(|f| f.id) else { return };
        for i in 0..self.watches.len() {
            let e = self.watches[i].0.clone();
            self.request(
                "evaluate",
                json!({ "expression": e, "frameId": frame, "context": "watch" }),
                Req::Evaluate(i),
            );
        }
    }

    /// A line typed into the Debug console: evaluated in the selected frame.
    pub fn repl(&mut self, expr: &str) {
        self.console.lock().push(Stream::System, format!(">>> {expr}"));
        let frame = self.frames.get(self.frame).map(|f| f.id);
        let mut args = json!({ "expression": expr, "context": "repl" });
        if let Some(f) = frame {
            args["frameId"] = json!(f);
        }
        self.request("evaluate", args, Req::Repl);
    }

    // ------------------------------------------------------------ variables

    pub fn toggle(&mut self, key: &str) {
        if !self.expanded.remove(key) {
            self.expanded.insert(key.to_owned());
        }
    }

    /// The Variables tree as rows. Expanded nodes whose children are missing are
    /// requested here, so expansion survives stepping.
    pub fn rows(&mut self) -> Vec<VarRow> {
        let mut out = Vec::new();
        let mut want: Vec<i64> = Vec::new();
        for (wi, (expr, v)) in self.watches.iter().enumerate() {
            let key = format!("#watch{wi}");
            let expanded = self.expanded.contains(&key);
            let (value, ty, reference) = match v {
                Some(v) => (v.value.clone(), v.ty.clone(), v.reference),
                None => {
                    (if self.state == State::Stopped { "…".into() } else { "Not available".into() }, String::new(), 0)
                }
            };
            out.push(VarRow {
                depth: 0,
                key: key.clone(),
                name: expr.clone(),
                value,
                ty,
                has_children: reference > 0,
                expanded,
                scope: false,
            });
            if expanded && reference > 0 {
                self.walk(reference, &key, 1, &mut out, &mut want);
            }
        }
        for (name, reference) in self.scopes.clone() {
            let expanded = self.expanded.contains(&name);
            out.push(VarRow {
                depth: 0,
                key: name.clone(),
                name: name.clone(),
                value: String::new(),
                ty: String::new(),
                has_children: true,
                expanded,
                scope: true,
            });
            if expanded {
                self.walk(reference, &name, 1, &mut out, &mut want);
            }
        }
        for r in want {
            if self.requested.insert(r) {
                self.request("variables", json!({ "variablesReference": r }), Req::Variables(r));
            }
        }
        out
    }

    fn walk(&self, reference: i64, prefix: &str, depth: usize, out: &mut Vec<VarRow>, want: &mut Vec<i64>) {
        let Some(list) = self.vars.get(&reference) else {
            want.push(reference);
            return;
        };
        for v in list {
            let key = format!("{prefix}/{}", v.name);
            let expanded = self.expanded.contains(&key);
            out.push(VarRow {
                depth,
                key: key.clone(),
                name: v.name.clone(),
                value: v.value.clone(),
                ty: v.ty.clone(),
                has_children: v.reference > 0,
                expanded,
                scope: false,
            });
            if expanded && v.reference > 0 && depth < 12 {
                self.walk(v.reference, &key, depth + 1, out, want);
            }
        }
    }

    // --------------------------------------------------------------- events

    pub fn poll(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        let mut messages = self.wire.drain();
        if let Some(p) = &self.parent {
            messages.extend(p.drain().into_iter().filter(|v| v["event"] == "output"));
        }
        for msg in messages {
            match msg.get("type").and_then(Value::as_str) {
                Some("response") => {
                    let Some(req) =
                        msg.get("request_seq").and_then(Value::as_i64).and_then(|s| self.pending.remove(&s))
                    else {
                        continue;
                    };
                    let ok = msg.get("success").and_then(Value::as_bool).unwrap_or(false);
                    let body = msg.get("body").cloned().unwrap_or(Value::Null);
                    if !ok {
                        let m = msg
                            .get("message")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .or_else(|| body.pointer("/error/format").and_then(Value::as_str).map(str::to_owned))
                            .unwrap_or_else(|| "request failed".into());
                        match req {
                            Req::Launch | Req::Initialize => {
                                self.sys(format!("Cannot start the debugger: {m}"));
                                out.push(Event::Error(m.clone()));
                                self.finish("Debugger failed to start".into());
                            }
                            Req::Evaluate(i) => {
                                if let Some(w) = self.watches.get_mut(i) {
                                    w.1 = Some(Var { name: w.0.clone(), value: m, ty: String::new(), reference: 0 });
                                }
                            }
                            Req::Repl => self.console.lock().push(Stream::Err, m),
                            Req::Variables(r) => {
                                self.vars.insert(r, Vec::new());
                            }
                            _ => {}
                        }
                        continue;
                    }
                    self.response(req, body, &mut out);
                }
                Some("event") => {
                    let ev = msg.get("event").and_then(Value::as_str).unwrap_or_default().to_owned();
                    let body = msg.get("body").cloned().unwrap_or(Value::Null);
                    self.event(&ev, body, &mut out);
                }
                Some("request") => {
                    // Only js-debug may start its pending Node target on the same local server.
                    let seq = msg.get("seq").and_then(Value::as_i64).unwrap_or(0);
                    let command = msg.get("command").and_then(Value::as_str).unwrap_or_default();
                    let s = self.seq;
                    self.seq += 1;
                    if command == "startDebugging"
                        && self.launch["type"] == "pwa-node"
                        && self.parent.is_none()
                        && msg["arguments"]["configuration"]["__pendingTargetId"].is_string()
                    {
                        if let Ok(child) = self.wire.js_child() {
                            let parent = std::mem::replace(&mut self.wire, child);
                            parent.send(
                                &json!({"seq":s,"type":"response","request_seq":seq,"command":command,"success":true}),
                            );
                            self.parent = Some(parent);
                            self.pending.clear();
                            self.launch = msg["arguments"]["configuration"].clone();
                            self.launch["request"] = msg["arguments"]["request"].clone();
                            self.configured = false;
                            self.request("initialize",json!({"clientID":"osiris","adapterID":"pwa-node","linesStartAt1":true,"columnsStartAt1":true,"pathFormat":"path","supportsStartDebuggingRequest":true}),Req::Initialize);
                            continue;
                        }
                    }
                    self.wire.send(&json!({ "seq": s, "type": "response", "request_seq": seq, "command": command, "success": false, "message": "not supported" }));
                }
                _ => {}
            }
        }
        if self.state != State::Ended && !self.wire.alive() {
            let err = self.wire.last_stderr();
            if !self.started_ok {
                let m = if err.contains("No module named debugpy") || err.contains("No module named 'debugpy'") {
                    format!("debugpy is not installed for {}", self.adapter_python.display())
                } else if err.is_empty() {
                    "The debug adapter exited".to_owned()
                } else {
                    err
                };
                self.sys(m.clone());
                out.push(Event::Error(m));
            }
            self.finish("Process finished".into());
            out.push(Event::Ended);
        }
        out
    }

    fn response(&mut self, req: Req, body: Value, out: &mut Vec<Event>) {
        match req {
            Req::Initialize => {
                let launch = self.launch.clone();
                self.request(if self.launch["request"] == "attach" { "attach" } else { "launch" }, launch, Req::Launch);
            }
            Req::Launch => {
                self.started_ok = true;
                if self.state == State::Starting {
                    self.state = State::Running;
                }
            }
            Req::Threads => {
                self.threads = body
                    .get("threads")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .map(|t| {
                                (
                                    t.get("id").and_then(Value::as_i64).unwrap_or(0),
                                    t.get("name").and_then(Value::as_str).unwrap_or_default().to_owned(),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();
            }
            Req::StackTrace => {
                self.frames = body
                    .get("stackFrames")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .map(|f| Frame {
                                id: f.get("id").and_then(Value::as_i64).unwrap_or(0),
                                name: f.get("name").and_then(Value::as_str).unwrap_or_default().to_owned(),
                                path: f.pointer("/source/path").and_then(Value::as_str).map(PathBuf::from),
                                line: f.get("line").and_then(Value::as_u64).unwrap_or(0) as u32,
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                // The topmost frame with source, like IDEA's "show execution point".
                let top = self.frames.iter().position(|f| f.path.as_ref().is_some_and(|p| p.is_file())).unwrap_or(0);
                if let Some((path, line)) = self.select_frame(top) {
                    out.push(Event::Stopped { path, line });
                }
            }
            Req::Scopes => {
                self.scopes = body
                    .get("scopes")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .map(|s| {
                                (
                                    s.get("name").and_then(Value::as_str).unwrap_or_default().to_owned(),
                                    s.get("variablesReference").and_then(Value::as_i64).unwrap_or(0),
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let _ = self.rows();
            }
            Req::Variables(r) => {
                let list = body
                    .get("variables")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(parse_var).collect())
                    .unwrap_or_default();
                self.vars.insert(r, list);
            }
            Req::Evaluate(i) => {
                if let Some(w) = self.watches.get_mut(i) {
                    w.1 = Some(Var {
                        name: w.0.clone(),
                        value: body.get("result").and_then(Value::as_str).unwrap_or_default().to_owned(),
                        ty: body.get("type").and_then(Value::as_str).unwrap_or_default().to_owned(),
                        reference: body.get("variablesReference").and_then(Value::as_i64).unwrap_or(0),
                    });
                }
            }
            Req::Repl => {
                let r = body.get("result").and_then(Value::as_str).unwrap_or_default().to_owned();
                let mut c = self.console.lock();
                for l in r.lines() {
                    c.push(Stream::Out, l.to_owned());
                }
            }
            Req::Other => {}
        }
    }

    fn event(&mut self, ev: &str, body: Value, out: &mut Vec<Event>) {
        match ev {
            "initialized" => {
                for (p, l) in self.breakpoints.clone() {
                    self.send_breakpoints(p, l);
                }
                if self.launch["type"] == "python" {
                    self.request("setExceptionBreakpoints", json!({ "filters": ["uncaught"] }), Req::Other);
                }
                self.request("configurationDone", json!({}), Req::Other);
                self.configured = true;
            }
            "output" => {
                let cat = body.get("category").and_then(Value::as_str).unwrap_or("console");
                if cat == "telemetry" {
                    return;
                }
                let text = body.get("output").and_then(Value::as_str).unwrap_or_default();
                let stream = match cat {
                    "stderr" => Stream::Err,
                    "stdout" => Stream::Out,
                    _ => Stream::System,
                };
                let mut c = self.console.lock();
                let mut s = std::mem::take(&mut self.partial);
                s.push_str(text);
                let mut rest = s.as_str();
                while let Some(i) = rest.find('\n') {
                    c.push(stream, rest[..i].trim_end_matches('\r').to_owned());
                    rest = &rest[i + 1..];
                }
                self.partial = rest.to_owned();
            }
            "stopped" => {
                self.state = State::Stopped;
                self.stop_reason = body.get("reason").and_then(Value::as_str).unwrap_or_default().to_owned();
                if let Some(t) = body.get("threadId").and_then(Value::as_i64) {
                    self.thread = Some(t);
                }
                if self.stop_reason == "exception"
                    && let Some(t) = body.get("text").or_else(|| body.get("description")).and_then(Value::as_str)
                {
                    self.console.lock().push(Stream::Err, t.to_owned());
                }
                self.request("threads", json!({}), Req::Threads);
                let t = self.thread.unwrap_or(0);
                self.request("stackTrace", json!({ "threadId": t, "startFrame": 0, "levels": 100 }), Req::StackTrace);
            }
            "continued" => {
                if self.state == State::Stopped {
                    self.running();
                    out.push(Event::Continued);
                }
            }
            "exited" => {
                let code = body.get("exitCode").and_then(Value::as_i64).unwrap_or(0);
                self.finish(format!("Process finished with exit code {code}"));
                out.push(Event::Ended);
            }
            "terminated" => {
                if self.state != State::Ended {
                    self.request("disconnect", json!({ "terminateDebuggee": true }), Req::Other);
                    self.finish("Process finished".into());
                    out.push(Event::Ended);
                }
            }
            _ => {}
        }
    }
}

fn parse_var(v: &Value) -> Var {
    Var {
        name: v.get("name").and_then(Value::as_str).unwrap_or_default().to_owned(),
        value: v.get("value").and_then(Value::as_str).unwrap_or_default().to_owned(),
        ty: v.get("type").and_then(Value::as_str).unwrap_or_default().to_owned(),
        reference: v.get("variablesReference").and_then(Value::as_i64).unwrap_or(0),
    }
}

impl Drop for Dap {
    fn drop(&mut self) {
        if self.state != State::Ended {
            self.stop();
        }
    }
}

#[test]
#[ignore = "requires OSIRIS_TEST_PYTHON with debugpy installed"]
fn debugpy_module_breakpoint() {
    let py = PathBuf::from(std::env::var_os("OSIRIS_TEST_PYTHON").unwrap());
    let root = std::env::temp_dir().join(super::runconfig::fresh_id());
    std::fs::create_dir_all(&root).unwrap();
    let file = root.join("qa_module.py");
    std::fs::write(&file, "import os\nassert os.environ['QA_ENV']=='ok'\nprint('done')\n").unwrap();
    let mut d = Dap::configured(
        &py,
        Path::new("qa_module"),
        &[],
        &root,
        BTreeMap::from([(file, BTreeSet::from([2]))]),
        Arc::new(|| {}),
        &[("QA_ENV".into(), "ok".into())],
        true,
        true,
        Some(&py),
    )
    .unwrap();
    let mut stopped = false;
    for _ in 0..500 {
        d.poll();
        if d.state == State::Stopped && !stopped {
            stopped = true;
            d.resume()
        }
        if !d.is_active() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    let ended = !d.is_active();
    d.stop();
    let _ = std::fs::remove_dir_all(root);
    assert!(stopped && ended, "stopped={stopped}, ended={ended}");
}

#[test]
#[ignore = "requires Delve and netcoredbg with compiled fixtures"]
fn compiled_breakpoints() {
    let root = PathBuf::from(std::env::var_os("OSIRIS_DAP_FIXTURES").unwrap());
    for (file, program, line) in [("main.go", "main.go", 4), ("Program.cs", "bin/Debug/net8.0/probe.dll", 1)] {
        probe(&root, file, program, line);
        #[cfg(windows)]
        if file == "Program.cs" {
            let mixed = PathBuf::from(root.to_string_lossy().replace('\\', "/"));
            probe(&mixed, file, program, line);
        }
    }
}
#[cfg(test)]
#[test]
#[ignore = "requires compiled C/C++/Rust fixtures and CodeLLDB"]
fn native_breakpoints() {
    let root = PathBuf::from(std::env::var_os("OSIRIS_DAP_FIXTURES").unwrap());
    for (file, program, line) in
        [("ctest.c", "ctest.exe", 3), ("cpptest.cpp", "cpptest.exe", 3), ("probe.rs", "probe.exe", 2)]
    {
        probe(&root, file, program, line);
    }
}
#[cfg(test)]
#[test]
#[ignore = "requires Node and js-debug"]
fn node_breakpoints() {
    let root = PathBuf::from(std::env::var_os("OSIRIS_DAP_FIXTURES").unwrap());
    for file in ["test.js", "test.ts"] {
        probe(&root, file, file, 1);
    }
}
#[cfg(test)]
fn probe(root: &Path, file: &str, program: &str, line: usize) {
    let mut d = Dap::compiled(
        &root.join(program),
        &[],
        &[],
        &root,
        BTreeMap::from([(root.join(file), BTreeSet::from([line]))]),
        Arc::new(|| {}),
    )
    .unwrap();
    d.add_watch(if file.ends_with(".php") { "$answer" } else { "answer" }.into());
    let mut stops = 0;
    for _ in 0..2000 {
        for e in d.poll() {
            eprintln!("{file}: {e:?}");
        }
        if d.state == State::Stopped && d.watches[0].1.is_some() {
            assert_eq!(d.frames[d.frame].line as usize, line + 1 + stops);
            assert_eq!(d.watches[0].1.as_ref().unwrap().value, if stops == 0 { "41" } else { "42" });
            stops += 1;
            if stops == 1 { d.step_over() } else { d.resume() }
        }
        if !d.is_active() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(stops == 2 && !d.is_active(), "{file}: stops={stops} {:?}", d.wire.last_stderr());
}

#[test]
#[ignore = "requires JDK 21 and OsirisJava"]
fn java_breakpoint() {
    let root = PathBuf::from(std::env::var_os("OSIRIS_DAP_FIXTURES").unwrap());
    probe(&root, "Probe.java", "Probe.java", 3);
}

#[test]
#[ignore = "requires PHP CLI, Xdebug 3 and php-debug"]
fn php_breakpoint() {
    let root = PathBuf::from(std::env::var_os("OSIRIS_DAP_FIXTURES").unwrap());
    probe(&root, "probe.php", "probe.php", 2);
}

#[test]
#[ignore = "requires Ruby with the debug gem"]
fn ruby_breakpoint() {
    let root = PathBuf::from(std::env::var_os("OSIRIS_DAP_FIXTURES").unwrap());
    probe(&root, "probe.rb", "probe.rb", 1);
}
