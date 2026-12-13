//! Debug Adapter Protocol client for the Debug tool window. Python runs under
//! debugpy's adapter (`python -m debugpy.adapter`), as in the original.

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
        let mut expanded = HashSet::new();
        expanded.insert("Locals".to_owned());
        let mut d = Dap {
            wire,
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
                "clientID": "osiris", "clientName": "Osiris", "adapterID": "debugpy", "locale": "en",
                "linesStartAt1": true, "columnsStartAt1": true, "pathFormat": "path",
                "supportsVariableType": true, "supportsVariablePaging": false, "supportsRunInTerminalRequest": false,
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
        self.frames.clear();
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
    }

    pub fn select_frame(&mut self, i: usize) -> Option<(Option<PathBuf>, usize)> {
        let f = self.frames.get(i)?.clone();
        self.frame = i;
        self.scopes.clear();
        self.vars.clear();
        self.requested.clear();
        self.request("scopes", json!({ "frameId": f.id }), Req::Scopes);
        self.refresh_watches();
        Some((f.path, f.line.saturating_sub(1) as usize))
    }

    /// Sends a file's breakpoints (all of them, as DAP wants).
    pub fn set_breakpoints(&mut self, path: &Path, lines: &BTreeSet<usize>) {
        self.breakpoints.insert(path.to_path_buf(), lines.clone());
        if self.configured {
            self.send_breakpoints(path.to_path_buf(), lines.clone());
        }
    }

    fn send_breakpoints(&mut self, path: PathBuf, lines: BTreeSet<usize>) {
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
            self.watches.remove(i);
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
        for msg in self.wire.drain() {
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
                    // Reverse requests (runInTerminal, startDebugging) are declined.
                    let seq = msg.get("seq").and_then(Value::as_i64).unwrap_or(0);
                    let command = msg.get("command").and_then(Value::as_str).unwrap_or_default();
                    let s = self.seq;
                    self.seq += 1;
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
                self.request("launch", launch, Req::Launch);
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
                self.request("setExceptionBreakpoints", json!({ "filters": ["uncaught"] }), Req::Other);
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
