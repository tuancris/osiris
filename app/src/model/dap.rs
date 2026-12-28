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
    /// The `variablesReference` holding this row (0: a scope, watch or evaluated expression).
    pub parent: i64,
    /// The value differs from the one at the previous stop.
    pub changed: bool,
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
    /// Smart Step Into: the calls on the current line (target id, label).
    StepTargets(Vec<(i64, String)>),
    /// A short status message.
    Info(String),
    /// What can be typed in an expression field, for the request with this number.
    Completions(u64, Vec<ExprItem>),
    /// A page of View as Table (see [`super::dftable`]) for the request with this number.
    Table(u64, Result<String, String>),
    /// The whole value of a variable, cut short in the tree: (name, text, copy it instead of showing it).
    FullValue(String, String, bool),
}

/// A completion the adapter offers for an expression.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExprItem {
    pub label: String,
    /// What to insert, when it differs from the label.
    pub text: Option<String>,
    /// DAP item type: `method`, `field`, `variable`, …
    pub kind: String,
    pub detail: String,
    pub sort: Option<String>,
}

enum Req {
    Completions(u64),
    Table(u64),
    Initialize,
    Launch,
    StackTrace,
    Scopes,
    Variables(i64),
    Evaluate(usize),
    Repl,
    Hover,
    Threads,
    Other,
    /// A request whose failure is reported by name.
    Named(&'static str),
    StepTargets,
    /// Field watchpoint lookup for this expression.
    DataInfo(String),
    /// `setBreakpoints` for a file's 0-based lines: keeps what the adapter verified.
    SetBreakpoints(PathBuf, Vec<usize>),
    /// Set Value of a variable: its container and name.
    SetVariable(i64, String),
    /// The evaluate field above the variables.
    Eval,
    /// "Evaluate and log" of a suspending breakpoint.
    Log,
    /// The whole value of a variable: its name, the short value, and whether to copy it.
    Full(String, String, bool),
}

pub type Breakpoints = BTreeMap<PathBuf, BTreeSet<usize>>;

/// Sets or clears (`None`/blank) the condition of a breakpoint.
pub fn set_condition(path: &Path, line: usize, condition: Option<&str>) {
    super::bp::update(path, line, |p| p.condition = condition.unwrap_or_default().trim().to_owned());
}

pub fn condition(path: &Path, line: usize) -> Option<String> {
    Some(super::bp::props(path, line).condition).filter(|c| !c.trim().is_empty())
}

static FUNCTION_BPS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
/// Method breakpoints (function names), shared by every debug session.
pub fn function_breakpoints() -> Vec<String> {
    FUNCTION_BPS.lock().map(|v| v.clone()).unwrap_or_default()
}
/// Adds `name`, or removes it when present. Returns whether it is now set.
pub fn toggle_function_breakpoint(name: &str) -> bool {
    let mut v = FUNCTION_BPS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = v.iter().position(|n| n == name) {
        v.remove(i);
        false
    } else {
        v.push(name.to_owned());
        true
    }
}

/// The `setBreakpoints` entries for a file's lines, with their properties.
pub fn breakpoint_args(path: &Path, lines: &BTreeSet<usize>) -> Vec<Value> {
    lines.iter().map(|&l| super::bp::args(path, l)).collect()
}

static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub struct Dap {
    /// Orders the session tabs of the Debug tool window.
    pub id: u64,
    /// The run configuration (or file) this session debugs: its tab, and what Rerun starts again.
    pub title: String,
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
    /// (real dir, the spelling the debuggee sees): Ruby on Windows mangles non-ASCII paths, so
    /// it runs from the 8.3 short name and breakpoints / frames are translated both ways.
    path_map: Option<(PathBuf, PathBuf)>,
    /// File given a one-shot breakpoint by Run to Cursor; its real set is sent again on the next stop.
    run_to: Option<PathBuf>,
    /// Mouse hover over an expression while paused: (expression, value once evaluated).
    pub hover_value: Option<(String, Option<Var>)>,
    /// The adapter's `initialize` capabilities.
    pub caps: Value,
    /// Breakpoints muted for a Force step / Force Run to Cursor; all are sent again on the next stop.
    muted: bool,
    /// Data breakpoints (field watchpoints) set this session.
    data_bps: Vec<Value>,
    /// Breakpoints the adapter answered for: verified, or why not.
    pub verified: HashMap<(PathBuf, usize), Result<(), String>>,
    /// The expression typed above the variables and its value.
    pub eval: Option<(String, Option<Result<Var, String>>)>,
    /// Loaded values by row key, of this stop and of the previous one.
    seen: HashMap<String, String>,
    before: HashMap<String, String>,
    /// The exception message of an exception stop.
    pub stop_text: String,
    /// Counts stops and frame changes: values read for an older number are stale.
    pub view: u64,
}

/// A Java project's build output for debugging a file inside it.
#[derive(Clone, Debug, Default)]
pub struct JavaProject {
    /// Dependencies and compiled classes (`;`-joined on Windows).
    pub classpath: Option<String>,
    pub source_roots: Vec<PathBuf>,
    pub main_class: Option<String>,
}

fn quiet(c: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c.stdin(std::process::Stdio::null())
}

#[cfg(windows)]
pub(crate) fn short_path(path: &Path) -> Option<String> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut buf = vec![0u16; 1024];
    let n = unsafe {
        windows::Win32::Storage::FileSystem::GetShortPathNameW(
            windows::core::PCWSTR(wide.as_ptr()),
            Some(&mut buf),
        )
    } as usize;
    (n > 0 && n < buf.len()).then(|| std::ffi::OsString::from_wide(&buf[..n]).to_string_lossy().into_owned()).filter(|s| s.is_ascii())
}
#[cfg(not(windows))]
pub(crate) fn short_path(_: &Path) -> Option<String> {
    None
}

/// php-debug only listens; without Xdebug loaded the script runs straight through.
fn check_php_xdebug(php: &Path, cwd: &Path, env: &[(String, String)]) -> std::io::Result<()> {
    let out = quiet(&mut std::process::Command::new(php))
        .current_dir(cwd)
        .envs(env.iter().map(|(key, value)| (key, value)))
        .arg("-m")
        .output()?;
    if out.status.success() && String::from_utf8_lossy(&out.stdout).lines().any(|line| line.eq_ignore_ascii_case("xdebug")) {
        return Ok(());
    }
    Err(std::io::Error::other(format!(
        "Xdebug is not enabled for {}. Add zend_extension=xdebug to php.ini (https://xdebug.org/wizard)",
        php.display()
    )))
}

/// Ruby 3.1+ ships the `debug` gem; older ones need `gem install debug`.
fn check_ruby_debug(ruby: &Path) -> std::io::Result<()> {
    let ok = quiet(&mut std::process::Command::new(ruby))
        .args(["-e", "gem 'debug'; require 'debug/session'"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        return Ok(());
    }
    Err(std::io::Error::other("Ruby's debug gem is missing. Run: gem install debug"))
}

/// Whether a Run configuration can launch this absolute path with a native debugger.
pub fn is_native_program(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    if cfg!(windows) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        return !name.eq_ignore_ascii_case("dotnet.exe") && name.to_ascii_lowercase().ends_with(".exe");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if !path.metadata().is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0) {
            return false;
        }
    }
    use std::io::Read;
    let mut magic = [0_u8; 4];
    std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut magic)).is_ok()
        && matches!(u32::from_be_bytes(magic), 0xfeedface | 0xcefaedfe | 0xfeedfacf | 0xcffaedfe | 0xcafebabe | 0xbebafeca | 0xcafebabf | 0xbfbafeca)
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
        Self::configured(python, program, args, cwd, breakpoints, notify, &[], false, crate::state::options().debugger.skip_library_code, None)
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
        let adapter_python = adapter.unwrap_or(python);
        let mut adapter_env = vec![("PYTHONIOENCODING", "utf-8".to_owned())];
        if let Some(lib) = super::adapters::debugpy_path(adapter_python)? {
            let mut paths = vec![lib];
            paths.extend(std::env::var_os("PYTHONPATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default());
            let joined = std::env::join_paths(paths).map_err(std::io::Error::other)?;
            adapter_env.push(("PYTHONPATH", joined.to_string_lossy().into_owned()));
        }
        let wire = Wire::spawn(adapter_python, &["-m".into(), "debugpy.adapter".into()], cwd, &adapter_env, notify)?;
        let title = program.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let console = Arc::new(Mutex::new(Console {
            lines: Vec::new(),
            running: true,
            generation: 0,
            pending: 0,
            title,
            revision: 0,
            pushed: 0,
            chars: 0,
            max_chars: 0,
            colors: Default::default(),
            tests: None,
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
            "subProcess": crate::state::options().debugger.python.attach_subprocess,
            "gevent": crate::state::options().debugger.python.gevent,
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
        Self::compiled_with(program, args, env, cwd, breakpoints, notify, &JavaProject::default())
    }
    /// [`Self::compiled`] with a Java project's classpath and source roots (Maven/Gradle).
    pub fn compiled_with(
        program: &Path,
        args: &[String],
        env: &[(String, String)],
        cwd: &Path,
        breakpoints: Breakpoints,
        notify: Notify,
        java: &JavaProject,
    ) -> std::io::Result<Dap> {
        use super::adapters as ad;
        let ext = program.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        let (id, exe): (&str, PathBuf) = match ext.as_str() {
            "go" => ("go", ad::dlv()?),
            "dll" => ("coreclr", ad::netcoredbg()?),
            "rb" => ("rdbg", ad::ruby()?),
            "php" => {
                ad::php_debug()?;
                ("php", ad::node()?)
            }
            "java" => {
                ad::java_bridge()?;
                ("java", bridge_java(cwd).map_or_else(||ad::java("java"),Ok)?)
            }
            "exe" if cfg!(windows) => match ad::lldb_dap_setting() {
                Some(exe) => ("lldb-dap", exe),
                None => ("lldb", ad::codelldb()?),
            },
            "js" | "mjs" | "cjs" | "ts" | "mts" | "cts" => {
                ad::js_debug()?;
                ("pwa-node", super::run::sdk_path(cwd,"node").map_or_else(ad::node,Ok)?)
            }
            #[cfg(target_os = "macos")]
            _ if is_native_program(program) => match ad::lldb_dap() {
                Some(exe) => ("lldb-dap", exe),
                None => ("lldb", ad::codelldb()?),
            },
            _ => return Err(std::io::Error::other("Unsupported debug target")),
        };
        let php = if id == "php" {
            let php = ad::php()?;
            check_php_xdebug(&php, cwd, env)?;
            Some(php)
        } else {
            None
        };
        if id == "rdbg" {
            check_ruby_debug(&exe)?;
        }
        let mut classes = None;
        let mut path_map = None;
        let wire = match id {
            "rdbg" => {
                // ruby.exe reads argv and `__FILE__` in the ANSI code page: a Vietnamese folder
                // name arrives as `?`. Run it from the short 8.3 name and translate paths.
                let shown = match program.parent().filter(|_| !program.to_string_lossy().is_ascii()) {
                    Some(dir) => match short_path(dir) {
                        Some(short) => {
                            path_map = Some((dir.to_path_buf(), PathBuf::from(&short)));
                            Path::new(&short).join(program.file_name().unwrap_or_default()).display().to_string()
                        }
                        None => program.display().to_string(),
                    },
                    None => program.display().to_string(),
                };
                let mut argv = vec!["-rdebug/open".into(), "--".into(), shown];
                argv.extend_from_slice(args);
                Wire::spawn(
                    &exe,
                    &argv,
                    cwd,
                    &[("RUBY_DEBUG_HOST", "127.0.0.1".into()), ("RUBY_DEBUG_PORT", "0".into())],
                    notify,
                )
            }
            "php" => Wire::spawn(&exe, &[ad::php_debug()?.display().to_string()], cwd, &[], notify),
            "java" => {
                let home = ad::java_bridge()?;
                let out = std::env::temp_dir().join(format!("osiris-java-{}", super::runconfig::fresh_id()));
                let cp = std::env::join_paths([home.clone(), home.join("*")]).map_err(std::io::Error::other)?;
                classes = Some(out.clone());
                let mut jenv = vec![
                    // The JDK 21 Windows launcher converts argv through the system code page.
                    ("OSIRIS_JAVA_SOURCE", program.display().to_string()),
                    ("OSIRIS_JAVA_CLASSES", out.display().to_string()),
                ];
                if let Some(cp) = &java.classpath {
                    jenv.push(("OSIRIS_JAVA_CLASSPATH", cp.clone()));
                }
                if !java.source_roots.is_empty() {
                    let sp = std::env::join_paths(&java.source_roots).map_err(std::io::Error::other)?;
                    jenv.push(("OSIRIS_JAVA_SOURCEPATH", sp.to_string_lossy().into_owned()));
                }
                Wire::spawn(
                    &exe,
                    &["-cp".into(), cp.to_string_lossy().into_owned(), "OsirisJava".into()],
                    cwd,
                    &jenv,
                    notify,
                )
            }
            "go" => Wire::delve(&exe, cwd, notify),
            "lldb" => Wire::native(&exe, cwd, notify),
            "lldb-dap" => Wire::spawn(&exe, &[], cwd, &[], notify),
            "pwa-node" => Wire::spawn(
                &exe,
                &[ad::js_debug()?.display().to_string(), "0".into(), "127.0.0.1".into()],
                cwd,
                &[],
                notify,
            ),
            _ => Wire::spawn(&exe, &["--interpreter=vscode".into()], cwd, &[], notify),
        }
        .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", exe.display())))?;
        let exe = exe.as_path();
        let mut launch = json!({"name":"Osiris","type":id,"request":"launch","program":program,"args":args,"cwd":cwd,"stopAtEntry":false});
        let mut breakpoints = breakpoints;
        if let Some(out) = classes {
            let roots = &java.source_roots;
            breakpoints.retain(|p, _| p == program || (p.extension().is_some_and(|e| e == "java") && roots.iter().any(|r| p.starts_with(r))));
            breakpoints.entry(program.to_owned()).or_default();
            let mut class_paths = vec![out.display().to_string()];
            if let Some(cp) = &java.classpath {
                class_paths.extend(std::env::split_paths(cp).map(|p| p.display().to_string()));
            }
            let main = java.main_class.clone().unwrap_or_else(|| super::adapters::java_main_class(program));
            // java-debug takes program arguments as one command-line string, not an array.
            let line = args.iter().map(|a| if a.is_empty() || a.contains([' ', '"']) { format!("\"{}\"", a.replace('"', "\\\"")) } else { a.clone() }).collect::<Vec<_>>().join(" ");
            launch = json!({"name":"Osiris","type":"java","request":"launch","mainClass":main,"args":line,"cwd":cwd,"classPaths":class_paths,"console":"internalConsole","stopOnEntry":false});
        }
        if let Some(php) = php {
            launch["runtimeExecutable"] = json!(php);
            launch["port"] = json!(0);
            launch["hostname"] = json!("127.0.0.1");
            launch["runtimeArgs"] = json!(["-dxdebug.start_with_request=yes", "-dxdebug.client_host=127.0.0.1"]);
            launch["env"] = json!({"XDEBUG_MODE":"debug","XDEBUG_CONFIG":"client_port=${port}"});
        }
        if id == "lldb" {
            launch["terminal"] = json!("console");
        }
        if id == "pwa-node" {
            if let Some(node)=super::run::sdk_path(cwd,"node"){launch["runtimeExecutable"]=json!(node);}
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
            pushed: 0,
            chars: 0,
            max_chars: 0,
            colors: Default::default(),
            tests: None,
        }));
        console.lock().push(Stream::System, format!("{} {}", exe.display(), program.display()));
        let mut d = Self::begin(wire, launch, breakpoints, console, exe, id)?;
        d.path_map = path_map;
        Ok(d)
    }
    /// A debug-only configuration (OpenIDEA's `remoteAttachConfig` / `browserLaunchConfig`):
    /// attach to a process listening for a debugger, or listen for one that connects.
    pub fn attach(
        kind: &str,
        pp: &super::runtypes::Params,
        root: &Path,
        python: &Path,
        just_my_code: bool,
        breakpoints: Breakpoints,
        notify: Notify,
    ) -> std::io::Result<Dap> {
        use super::adapters as ad;
        use super::runtypes::{browser_url, host_of, port_of};
        let get = |k: &str| pp.get(k).map(|s| s.trim().to_owned()).unwrap_or_default();
        let join = |p: String| -> PathBuf {
            let p = p.trim_start_matches("./").to_owned();
            if p.is_empty() || p == "." { root.to_path_buf() } else { root.join(p) }
        };
        // Local root ↔ remote root when the paths differ on the two machines.
        let map = (!get("remoteRoot").is_empty()).then(|| (join(get("localRoot")), get("remoteRoot")));
        let host = host_of(pp);
        let title;
        let (wire, launch, id, exe): (Wire, Value, &str, PathBuf) = match kind {
            "python-remote" => {
                let port = port_of(pp, 5678);
                title = format!("{host}:{port}");
                let mut l = json!({"name":"Osiris","type":"python","request":"attach","justMyCode":just_my_code,"redirectOutput":true});
                if let Some((local, remote)) = &map {
                    l["pathMappings"] = json!([{"localRoot": local, "remoteRoot": remote}]);
                }
                (Wire::connect(&host, port, notify)?, l, "debugpy", python.to_path_buf())
            }
            "python-debug-server" => {
                let port = port_of(pp, 5678);
                let loopback = matches!(host.as_str(), "localhost" | "::1" | "[::1]") || host.starts_with("127.");
                let listen = if loopback { if host.starts_with("127.") { host.clone() } else { "127.0.0.1".into() } } else { "0.0.0.0".into() };
                title = format!("{listen}:{port}");
                let mut env = vec![("PYTHONIOENCODING", "utf-8".to_owned())];
                if let Some(lib) = ad::debugpy_path(python)? {
                    env.push(("PYTHONPATH", lib.to_string_lossy().into_owned()));
                }
                let wire = Wire::spawn(python, &["-m".into(), "debugpy.adapter".into()], root, &env, notify)?;
                let mut l = json!({"name":"Osiris","type":"python","request":"attach","listen":{"host":listen,"port":port},"redirectOutput":true,"justMyCode":just_my_code});
                if let Some((local, remote)) = &map {
                    l["pathMappings"] = json!([{"localRoot": local, "remoteRoot": remote}]);
                }
                (wire, l, "debugpy", python.to_path_buf())
            }
            "go-remote" => {
                let port = port_of(pp, 2345);
                title = format!("{host}:{port}");
                let mut l = json!({"name":"Osiris","type":"go","request":"attach","mode":"remote"});
                if let Some((local, remote)) = &map {
                    l["substitutePath"] = json!([{"from": local, "to": remote}]);
                }
                (Wire::connect(&host, port, notify)?, l, "go", PathBuf::from("dlv"))
            }
            "godot-attach" => {
                let port = port_of(pp, 6006);
                title = format!("Godot {host}:{port}");
                let l = json!({"name":"Osiris","type":"godot","request":"attach","project":root});
                (Wire::connect(&host, port, notify)?, l, "godot", PathBuf::from("godot"))
            }
            "node-remote" | "js-browser" => {
                let server = ad::js_debug()?;
                let node = super::run::sdk_path(root,"node").map_or_else(ad::node,Ok)?;
                let wire = Wire::spawn(&node, &[server.display().to_string(), "0".into(), "127.0.0.1".into()], root, &[], notify)?;
                let l = if kind == "node-remote" {
                    let port = port_of(pp, 9229);
                    title = format!("Node.js {host}:{port}");
                    let mut l = json!({"name":"Osiris","type":"pwa-node","request":"attach","address":host,"port":port,"continueOnAttach":true,
                        "skipFiles": if just_my_code { json!(["<node_internals>/**", "**/node_modules/**"]) } else { json!([]) }});
                    if let Some((local, remote)) = &map {
                        l["localRoot"] = json!(local);
                        l["remoteRoot"] = json!(remote);
                        l["autoAttachChildProcesses"] = json!(false);
                    }
                    if pp.get("restart").is_some_and(|v| v == "true") {
                        l["restart"] = json!(true);
                    }
                    l
                } else {
                    let url = browser_url(&get("url")).ok_or_else(|| std::io::Error::other("Enter an http, https or file URL"))?;
                    title = url.clone();
                    let web_root = join(get("webRoot"));
                    let ty = if get("browser") == "edge" { "pwa-msedge" } else { "pwa-chrome" };
                    let mut l = json!({"name":"Osiris","type":ty,"request":"launch","url":url,"webRoot":web_root,
                        "skipFiles": if just_my_code { json!(["**/node_modules/**"]) } else { json!([]) }});
                    // Tests run the browser headless (`$runtimeArgs` is not a form field).
                    if let Some(a) = pp.get("$runtimeArgs") {
                        l["runtimeArgs"] = json!(super::runtypes::parse_args(a));
                    }
                    l
                };
                let id = if kind == "node-remote" { "pwa-node" } else { "pwa-chrome" };
                (wire, l, id, node)
            }
            "php-remote" => {
                let server = ad::php_debug()?;
                let node = super::run::sdk_path(root,"node").map_or_else(ad::node,Ok)?;
                let port = port_of(pp, 9003);
                title = format!("Xdebug :{port}");
                let wire = Wire::spawn(&node, &[server.display().to_string()], root, &[], notify)?;
                let mut l = json!({"name":"Osiris","type":"php","request":"launch","port":port});
                if let Some((local, remote)) = &map {
                    l["pathMappings"] = json!({ remote.clone(): local });
                }
                (wire, l, "php", node)
            }
            "remote-jvm" => {
                if pp.get("mode").is_some_and(|m| m == "listen") {
                    return Err(std::io::Error::other("Listen to remote JVM is not available yet; start the JVM with server=y and use Attach"));
                }
                let home = ad::java_bridge()?;
                let java = bridge_java(root).map_or_else(||ad::java("java"),Ok)?;
                let port = port_of(pp, 5005);
                title = format!("JVM {host}:{port}");
                let module = join(get("module"));
                let roots: Vec<PathBuf> = ["src/main/java", "src/test/java", "src/main/kotlin", "src"]
                    .iter()
                    .map(|r| module.join(r))
                    .filter(|r| r.is_dir())
                    .take(3)
                    .collect();
                let roots = if roots.is_empty() { vec![module.clone()] } else { roots };
                let cp = std::env::join_paths([home.clone(), home.join("*")]).map_err(std::io::Error::other)?;
                let sp = std::env::join_paths(&roots).map_err(std::io::Error::other)?;
                let wire = Wire::spawn(
                    &java,
                    &["-cp".into(), cp.to_string_lossy().into_owned(), "OsirisJava".into()],
                    root,
                    &[("OSIRIS_JAVA_SOURCEPATH", sp.to_string_lossy().into_owned())],
                    notify,
                )?;
                let l = json!({"name":"Osiris","type":"java","request":"attach","hostName":host,"port":port,"projectName":"","sourcePaths":roots,"timeout":10000});
                (wire, l, "java", java)
            }
            "unity-editor" => return Err(std::io::Error::other("Debugger is not available")),
            _ => return Err(std::io::Error::other("Unsupported debug configuration")),
        };
        let console = Arc::new(Mutex::new(Console {
            lines: Vec::new(),
            running: true,
            generation: 0,
            pending: 0,
            title: title.clone(),
            revision: 0,
            pushed: 0,
            chars: 0,
            max_chars: 0,
            colors: Default::default(),
            tests: None,
        }));
        console.lock().push(
            Stream::System,
            match kind {
                "python-debug-server" => format!("Waiting for process connection on {title}…"),
                "php-remote" => format!("Listening for Xdebug on port {}", port_of(pp, 9003)),
                _ => format!("Connecting to {title}"),
            },
        );
        Self::begin(wire, launch, breakpoints, console, &exe, id)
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
            id: NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            wire,
            parent: None,
            seq: 1,
            pending: HashMap::new(),
            title: String::new(),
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
            run_to: None,
            hover_value: None,
            caps: Value::Null,
            muted: false,
            data_bps: Vec::new(),
            verified: HashMap::new(),
            eval: None,
            seen: HashMap::new(),
            before: HashMap::new(),
            view: 0,
            stop_text: String::new(),
            partial: String::new(),
            started_ok: false,
            adapter_python: python.to_path_buf(),
            path_map: None,
        };
        d.request(
            "initialize",
            json!({
                "clientID": "osiris", "clientName": "Osiris", "adapterID": id, "locale": "en",
                "linesStartAt1": true, "columnsStartAt1": true, "pathFormat": "path",
                "supportsStartDebuggingRequest": matches!(id, "pwa-node" | "pwa-chrome"), "supportsVariableType": true, "supportsVariablePaging": false, "supportsRunInTerminalRequest": false,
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

    pub fn cap(&self, name: &str) -> bool {
        self.caps.get(name).and_then(Value::as_bool).unwrap_or(false)
    }
    fn frame_id(&self) -> Option<i64> {
        (self.state == State::Stopped).then(|| self.frames.get(self.frame).map(|f| f.id)).flatten()
    }
    /// Sends every breakpoint file an empty set until the next stop (Force Step / Force Run to Cursor).
    fn mute(&mut self) {
        if !self.configured {
            return;
        }
        for p in self.breakpoints.keys().cloned().collect::<Vec<_>>() {
            self.send_breakpoints(p, BTreeSet::new());
        }
        self.muted = true;
    }
    /// Force Step Over / Into: the step ignores breakpoints in calls it passes.
    pub fn force_step(&mut self, into: bool) {
        if self.state != State::Stopped {
            return;
        }
        self.mute();
        self.step(if into { "stepIn" } else { "next" });
    }
    /// Force Run to Cursor: continue to `line`, ignoring breakpoints on the way.
    pub fn force_run_to_line(&mut self, path: &Path, line: usize) {
        if self.state != State::Stopped || !self.configured {
            return;
        }
        self.mute();
        self.send_breakpoints(path.to_path_buf(), BTreeSet::from([line]));
        self.resume();
    }
    /// Reset Frame: drop the selected frame and re-enter it (DAP `restartFrame`).
    pub fn restart_frame(&mut self) -> Result<(), &'static str> {
        if !self.cap("supportsRestartFrame") {
            return Err("This debugger can't reset frames");
        }
        let id = self.frame_id().ok_or("Pause the debugger first")?;
        self.request("restartFrame", json!({ "frameId": id }), Req::Named("Reset Frame"));
        self.running();
        Ok(())
    }
    /// Smart Step Into: asks for the calls on the current line (answered by [`Event::StepTargets`]).
    pub fn step_in_targets(&mut self) -> Result<(), &'static str> {
        let id = self.frame_id().ok_or("Pause the debugger first")?;
        if !self.cap("supportsStepInTargetsRequest") {
            return Err("This debugger has no Smart Step Into; use Step Into");
        }
        self.request("stepInTargets", json!({ "frameId": id }), Req::StepTargets);
        Ok(())
    }
    pub fn step_into_target(&mut self, target: i64) {
        if let Some(t) = self.thread.filter(|_| self.state == State::Stopped) {
            self.request("stepIn", json!({ "threadId": t, "targetId": target }), Req::Named("Smart Step Into"));
            self.running();
        }
    }
    /// Reload Changed Classes (HotSwap): the Java adapter's `redefineClasses`.
    pub fn is_java(&self) -> bool {
        self.launch["type"] == "java"
    }
    pub fn redefine_classes(&mut self) -> Result<(), &'static str> {
        if self.launch["type"] != "java" {
            return Err("Reload Changed Classes applies to JVM debug sessions");
        }
        self.request("redefineClasses", json!({}), Req::Named("Reload Changed Classes"));
        Ok(())
    }
    /// Sends the method breakpoints from [`function_breakpoints`] when the adapter takes them.
    pub fn send_function_breakpoints(&mut self) {
        if self.cap("supportsFunctionBreakpoints") {
            let bps: Vec<Value> = function_breakpoints().into_iter().map(|n| json!({ "name": n })).collect();
            self.request("setFunctionBreakpoints", json!({ "breakpoints": bps }), Req::Named("Method breakpoint"));
        }
    }
    /// Field watchpoint on `expr` in the selected frame (DAP data breakpoints).
    pub fn watch_field(&mut self, expr: &str) -> Result<(), &'static str> {
        if !self.cap("supportsDataBreakpoints") {
            return Err("This debugger has no field watchpoints; use a conditional breakpoint instead");
        }
        let id = self.frame_id().ok_or("Pause the debugger first")?;
        self.request("dataBreakpointInfo", json!({ "name": expr, "frameId": id }), Req::DataInfo(expr.to_owned()));
        Ok(())
    }

    /// Run to Cursor: a one-shot breakpoint at `line` (0-based), then continue. Any stop removes it.
    pub fn run_to_line(&mut self, path: &Path, line: usize) {
        if self.state != State::Stopped {
            return;
        }
        let mut set = super::bp::active(path, &self.breakpoints.get(path).cloned().unwrap_or_default());
        if set.insert(line) && self.configured {
            self.send_breakpoints(path.to_path_buf(), set);
            self.run_to = Some(path.to_path_buf());
        }
        self.resume();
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
        self.hover_value = None;
        self.eval = None;
        self.stop_text.clear();
        if !self.seen.is_empty() {
            self.before = std::mem::take(&mut self.seen);
        }
        self.pending
            .retain(|_, req| !matches!(req, Req::StackTrace | Req::Scopes | Req::Variables(_) | Req::Evaluate(_) | Req::Eval | Req::Full(..) | Req::SetVariable(..)));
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

    pub fn select_thread(&mut self,id:i64){
        if self.state!=State::Stopped || !self.threads.iter().any(|t|t.0==id){return}
        self.running();
        self.state=State::Stopped;
        self.thread=Some(id);
        self.request("stackTrace",json!({"threadId":id,"startFrame":0,"levels":100}),Req::StackTrace);
    }

    pub fn select_frame(&mut self, i: usize) -> Option<(Option<PathBuf>, usize)> {
        let f = self.frames.get(i)?.clone();
        self.frame = i;
        self.view += 1;
        self.pending.retain(|_, r| !matches!(r, Req::Scopes | Req::Variables(_) | Req::Evaluate(_) | Req::Eval | Req::Full(..) | Req::SetVariable(..)));
        self.eval = None;
        self.seen.clear();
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
            self.send_breakpoints(path.to_path_buf(), super::bp::active(path, lines));
        }
    }

    /// Sends every breakpoint and exception filter again (Mute Breakpoints, the Breakpoints dialog).
    pub fn resend_breakpoints(&mut self, all: &Breakpoints) {
        if !self.configured {
            self.breakpoints = all.clone();
            return;
        }
        let gone: Vec<PathBuf> = self.breakpoints.keys().filter(|p| !all.contains_key(*p)).cloned().collect();
        for p in gone {
            self.set_breakpoints(&p, &BTreeSet::new());
        }
        for (p, l) in all {
            self.set_breakpoints(p, l);
        }
        self.send_exception_filters();
        self.send_function_breakpoints();
    }

    fn send_exception_filters(&mut self) {
        let name = super::bp::adapter_name(self.launch["type"].as_str().unwrap_or_default()).to_owned();
        let filters = super::bp::negotiate(&name, &self.caps);
        if name == "debugpy" || self.caps["exceptionBreakpointFilters"].is_array() {
            self.request("setExceptionBreakpoints", json!({ "filters": filters }), Req::Other);
        }
    }

    /// The file this session launched, to start it again.
    pub fn program(&self) -> Option<PathBuf> {
        self.launch["program"].as_str().map(PathBuf::from)
    }

    /// Set Value: `setVariable` in the row's container.
    pub fn set_variable(&mut self, parent: i64, name: &str, value: &str) -> Result<(), &'static str> {
        if !self.cap("supportsSetVariable") {
            return Err("This debugger can't change values");
        }
        if self.state != State::Stopped {
            return Err("Pause the debugger first");
        }
        self.request("setVariable", json!({ "variablesReference": parent, "name": name, "value": value }), Req::SetVariable(parent, name.to_owned()));
        Ok(())
    }

    /// Evaluates the expression typed above the variables in the selected frame.
    pub fn evaluate_field(&mut self, expr: &str) {
        self.evaluate_as(expr, "watch");
    }

    /// The Evaluate dialog: statements such as `x = 5` run too.
    pub fn evaluate_in_dialog(&mut self, expr: &str) {
        self.evaluate_as(expr, if self.launch["type"] == "gdb" { "watch" } else { "repl" });
    }

    /// Asks what can follow `text` up to `line` / `column` (0-based, UTF-16): [`Event::Completions`].
    pub fn completions(&mut self, token: u64, text: &str, line: usize, column: usize) -> bool {
        let Some(frame) = self.frame_id().filter(|_| self.cap("supportsCompletionsRequest")) else { return false };
        self.request("completions", json!({ "text": text, "line": line + 1, "column": column + 1, "frameId": frame }), Req::Completions(token));
        true
    }

    /// Only debugpy can page through a DataFrame or an array.
    pub fn has_tables(&self) -> bool {
        self.launch["type"] == "python"
    }

    /// Reads one page of a DataFrame, Series or ndarray: [`Event::Table`].
    pub fn table(&mut self, token: u64, expr: &str) -> bool {
        let Some(frame) = self.frame_id() else { return false };
        self.request("evaluate", json!({ "expression": expr, "frameId": frame, "context": "clipboard" }), Req::Table(token));
        true
    }

    fn evaluate_as(&mut self, expr: &str, context: &str) {
        let Some(frame) = self.frames.get(self.frame).map(|f| f.id) else { return };
        self.pending.retain(|_, r| !matches!(r, Req::Eval));
        self.expanded.remove("#eval");
        self.eval = Some((expr.to_owned(), None));
        self.request("evaluate", json!({ "expression": expr, "frameId": frame, "context": context }), Req::Eval);
    }

    fn to_debuggee(&self, path: &Path) -> PathBuf {
        match &self.path_map {
            Some((real, seen)) => path.strip_prefix(real).map(|rel| seen.join(rel)).unwrap_or_else(|_| path.to_path_buf()),
            None if self.launch["type"] == "lldb-dap" => path.canonicalize().unwrap_or_else(|_| path.to_path_buf()),
            None => path.to_path_buf(),
        }
    }

    fn from_debuggee(&self, path: &str) -> PathBuf {
        if let Some((real, seen)) = &self.path_map {
            let norm = |s: &str| s.replace('/', "\\").to_ascii_lowercase();
            let (p, prefix) = (norm(path), norm(&seen.to_string_lossy()));
            if let Some(rest) = p.strip_prefix(&prefix) {
                // Keep the debuggee's own spelling of the remainder (file names are ASCII here).
                let rest = &path.replace('/', "\\")[path.len() - rest.len()..];
                return real.join(rest.trim_start_matches('\\'));
            }
        }
        PathBuf::from(path)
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
        let bps = breakpoint_args(&path, &lines);
        let req = Req::SetBreakpoints(path.clone(), lines.iter().copied().collect());
        let path = self.to_debuggee(&path);
        self.request("setBreakpoints", json!({ "source": { "path": path.to_string_lossy(), "name": path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }, "breakpoints": bps, "sourceModified": false }), req);
    }

    pub fn add_watch(&mut self, expr: String) {
        if expr.trim().is_empty() {
            return;
        }
        self.watches.push((expr, None));
        self.refresh_watches();
    }

    /// Asks for the whole value of a row (adapters cut long ones short): [`Event::FullValue`].
    pub fn full_value(&mut self, key: &str, name: &str, short: &str, copy: bool) -> Option<Event> {
        let frame = self.frame_id();
        let expr = if key == "#eval" { self.eval.as_ref().map(|e| e.0.clone()) } else { self.expr_for_key(key) };
        let (Some(frame), Some(expr)) = (frame, expr) else { return Some(Event::FullValue(name.into(), short.into(), copy)) };
        self.request("evaluate", json!({ "expression": expr, "frameId": frame, "context": "clipboard" }), Req::Full(name.into(), short.into(), copy));
        None
    }

    /// Moves a watch up or down; its value moves with it.
    pub fn move_watch(&mut self, i: usize, down: bool) -> bool {
        let j = if down { i + 1 } else { i.wrapping_sub(1) };
        if i >= self.watches.len() || j >= self.watches.len() {
            return false;
        }
        self.pending.retain(|_, r| !matches!(r, Req::Evaluate(_)));
        self.watches.swap(i, j);
        let (a, b) = (format!("#watch{i}"), format!("#watch{j}"));
        let moved = |k: &String| {
            let (h, rest) = k.split_at(k.find('/').unwrap_or(k.len()));
            if h == a { format!("{b}{rest}") } else if h == b { format!("{a}{rest}") } else { k.clone() }
        };
        self.expanded = self.expanded.iter().map(moved).collect();
        self.refresh_watches();
        true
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

    /// An evaluated expression may have changed anything: loaded variables are read again.
    fn reread(&mut self) {
        if self.state != State::Stopped { return }
        for r in self.vars.keys().copied().collect::<Vec<_>>() {
            self.request("variables", json!({ "variablesReference": r }), Req::Variables(r));
        }
        self.refresh_watches();
    }

    /// Value tooltip: evaluates `expr` in the selected frame with the "hover" context.
    pub fn hover_eval(&mut self, expr: &str) {
        let Some(frame) = self.frames.get(self.frame).map(|f| f.id).filter(|_| self.state == State::Stopped) else { return };
        self.hover_value = Some((expr.to_owned(), None));
        self.request("evaluate", json!({ "expression": expr, "frameId": frame, "context": "hover" }), Req::Hover);
    }

    /// Variables of the selected frame's first scope (Locals), when loaded.
    pub fn locals(&self) -> &[Var] {
        self.scopes.first().and_then(|(_, r)| self.vars.get(r)).map(|v| v.as_slice()).unwrap_or(&[])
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

    /// A Python expression for a Variables row key (`Locals/self/env` → `self.env`,
    /// `Locals/lines/0` → `lines[0]`, a watch's children start from its expression).
    pub fn expr_for_key(&self, key: &str) -> Option<String> {
        match key.strip_prefix("#eval") {
            // Rows of the evaluated expression start from it, as a watch's do.
            Some(rest) => key_expr(&format!("#watch0{rest}"), &[(self.eval.as_ref()?.0.clone(), None)]),
            None => key_expr(key, &self.watches),
        }
    }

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
        if let Some((expr, v)) = &self.eval {
            let expanded = self.expanded.contains("#eval");
            let (value, ty, reference) = match v {
                Some(Ok(v)) => (v.value.clone(), v.ty.clone(), v.reference),
                Some(Err(e)) => (e.clone(), "error".into(), 0),
                None => ("…".into(), String::new(), 0),
            };
            out.push(VarRow { depth: 0, key: "#eval".into(), name: expr.clone(), value, ty, has_children: reference > 0, expanded, scope: false, parent: 0, changed: false });
            if expanded && reference > 0 {
                self.walk(reference, "#eval", 1, &mut out, &mut want);
            }
        }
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
                parent: 0,
                changed: false,
            });
            if expanded && reference > 0 {
                self.walk(reference, &key, 1, &mut out, &mut want);
            }
        }
        for (i, (name, reference)) in self.scopes.clone().into_iter().enumerate() {
            // The first scope (Locals) shows its variables at the top level, like IDEA.
            if i == 0 {
                self.walk(reference, &name, 0, &mut out, &mut want);
                continue;
            }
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
                parent: 0,
                changed: false,
            });
            if expanded {
                self.walk(reference, &name, 1, &mut out, &mut want);
            }
        }
        for r in &out {
            if r.parent != 0 && self.seen.get(&r.key) != Some(&r.value) {
                self.seen.insert(r.key.clone(), r.value.clone());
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
                parent: reference,
                changed: self.before.get(&key).is_some_and(|b| *b != v.value),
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
                        // `error.format` carries the reason ("Failed to launch: build failed: …");
                        // `message` is often just the request's short summary.
                        let m = body
                            .pointer("/error/format")
                            .and_then(Value::as_str)
                            .map(|f| {
                                let mut f = f.to_owned();
                                if let Some(vars) = body.pointer("/error/variables").and_then(Value::as_object) {
                                    for (k, v) in vars {
                                        f = f.replace(&format!("{{{k}}}"), v.as_str().unwrap_or(&v.to_string()));
                                    }
                                }
                                f
                            })
                            .filter(|f| !f.trim().is_empty())
                            .or_else(|| msg.get("message").and_then(Value::as_str).map(str::to_owned))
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
                            Req::Repl | Req::Log => self.console.lock().push(Stream::Err, m),
                            Req::Eval => {
                                if let Some(e) = &mut self.eval {
                                    e.1 = Some(Err(m));
                                }
                            }
                            Req::SetVariable(..) => out.push(Event::Error(format!("Set Value: {m}"))),
                            Req::Hover => self.hover_value = None,
                            Req::Full(name, short, copy) => out.push(Event::FullValue(name, short, copy)),
                            Req::Completions(t) => out.push(Event::Completions(t, Vec::new())),
                            Req::Table(t) => out.push(Event::Table(t, Err(m))),
                            Req::Variables(r) => {
                                self.vars.insert(r, Vec::new());
                            }
                            Req::Named(n) => out.push(Event::Error(format!("{n}: {m}"))),
                            Req::StepTargets | Req::DataInfo(_) => out.push(Event::Error(m.clone())),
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
                        && matches!(self.launch["type"].as_str(), Some("pwa-node" | "pwa-chrome" | "pwa-msedge"))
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
                            let adapter = self.launch["type"].as_str().unwrap_or("pwa-node").to_owned();
                            self.request("initialize",json!({"clientID":"osiris","adapterID":adapter,"linesStartAt1":true,"columnsStartAt1":true,"pathFormat":"path","supportsStartDebuggingRequest":true}),Req::Initialize);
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
                self.caps = body.clone();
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
                                path: f.pointer("/source/path").and_then(Value::as_str).map(|p| self.from_debuggee(p)),
                                line: f.get("line").and_then(Value::as_u64).unwrap_or(0) as u32,
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                // The topmost frame with source, like IDEA's "show execution point".
                let top = self.frames.iter().position(|f| f.path.as_ref().is_some_and(|p| p.is_file())).unwrap_or(0);
                if let Some((path, line)) = self.select_frame(top) {
                    if self.stop_reason == "breakpoint" && let Some(p) = &path {
                        self.log_breakpoint(&p.clone(), line);
                    }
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
                let mut list:Vec<Var> = list;
                if crate::state::options().debugger.sort_values {list.sort_by(|a,b|a.name.cmp(&b.name));}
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
            Req::Hover => {
                if let Some((expr, v)) = &mut self.hover_value {
                    *v = Some(Var {
                        name: expr.clone(),
                        value: body.get("result").and_then(Value::as_str).unwrap_or_default().to_owned(),
                        ty: body.get("type").and_then(Value::as_str).unwrap_or_default().to_owned(),
                        reference: body.get("variablesReference").and_then(Value::as_i64).unwrap_or(0),
                    });
                }
            }
            Req::Eval => {
                if let Some((expr, v)) = &mut self.eval {
                    let mut var = parse_var(&body);
                    var.name = expr.clone();
                    var.value = body.get("result").and_then(Value::as_str).unwrap_or_default().to_owned();
                    *v = Some(Ok(var));
                }
                self.reread();
            }
            Req::Completions(token) => {
                let text = |v: &Value, k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
                let items = body["targets"].as_array().into_iter().flatten().filter_map(|t| {
                    Some(ExprItem { label: text(t, "label")?, text: text(t, "text"), kind: text(t, "type").unwrap_or_default(), detail: text(t, "detail").unwrap_or_default(), sort: text(t, "sortText") })
                });
                out.push(Event::Completions(token, items.collect()));
            }
            Req::Table(token) => out.push(Event::Table(token, Ok(body["result"].as_str().unwrap_or_default().to_owned()))),
            Req::Full(name, short, copy) => {
                let v = body.get("result").and_then(Value::as_str).filter(|v| !v.is_empty()).map_or(short, str::to_owned);
                out.push(Event::FullValue(name, v, copy));
            }
            Req::SetVariable(parent, name) => {
                if let Some(v) = self.vars.get_mut(&parent).and_then(|l| l.iter_mut().find(|v| v.name == name)) {
                    let new = parse_var(&body);
                    v.value = new.value;
                    v.reference = new.reference;
                    if !new.ty.is_empty() {
                        v.ty = new.ty;
                    }
                }
                self.refresh_watches();
            }
            Req::SetBreakpoints(path, lines) => {
                self.verified.retain(|(p, _), _| *p != path);
                for (i, line) in lines.into_iter().enumerate() {
                    let b = &body["breakpoints"][i];
                    let state = if b["verified"].as_bool().unwrap_or(false) { Ok(()) } else { Err(b["message"].as_str().unwrap_or("Not verified").to_owned()) };
                    self.verified.insert((path.clone(), line), state);
                }
            }
            Req::Repl | Req::Log => {
                self.reread();
                let r = body.get("result").and_then(Value::as_str).unwrap_or_default().to_owned();
                let mut c = self.console.lock();
                for l in r.lines() {
                    c.push(Stream::Out, l.to_owned());
                }
            }
            Req::Other | Req::Named(_) => {}
            Req::StepTargets => {
                let t: Vec<(i64, String)> = body["targets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|t| Some((t["id"].as_i64()?, t["label"].as_str()?.to_owned())))
                    .collect();
                out.push(if t.is_empty() { Event::Info("No calls to step into on this line".into()) } else { Event::StepTargets(t) });
            }
            Req::DataInfo(expr) => match body["dataId"].as_str() {
                Some(id) => {
                    self.data_bps.retain(|b| b["dataId"] != id);
                    self.data_bps.push(json!({ "dataId": id, "accessType": "write" }));
                    let bps = Value::Array(self.data_bps.clone());
                    self.request("setDataBreakpoints", json!({ "breakpoints": bps }), Req::Named("Field watchpoint"));
                    out.push(Event::Info(format!("Watchpoint on {expr}")));
                }
                None => out.push(Event::Info(body["description"].as_str().unwrap_or("This value can't be watched").to_owned())),
            },
        }
    }

    /// Actions of a suspending breakpoint: its "Breakpoint hit" message and "Evaluate and log".
    fn log_breakpoint(&mut self, path: &Path, line: usize) {
        if !self.breakpoints.get(path).is_some_and(|s| s.contains(&line)) {
            return;
        }
        let p = super::bp::props(path, line);
        if p.log_hit {
            self.sys(super::bp::reached(path, line));
        }
        if !p.log.trim().is_empty() && let Some(id) = self.frames.get(self.frame).map(|f| f.id) {
            self.request("evaluate", json!({ "expression": p.log.trim(), "frameId": id, "context": "repl" }), Req::Log);
        }
    }

    fn event(&mut self, ev: &str, body: Value, out: &mut Vec<Event>) {
        match ev {
            "initialized" => {
                for (p, l) in self.breakpoints.clone() {
                    let l = super::bp::active(&p, &l);
                    self.send_breakpoints(p, l);
                }
                self.send_exception_filters();
                self.send_function_breakpoints();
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
                if std::mem::take(&mut self.muted) {
                    for (p, l) in self.breakpoints.clone() {
                        let l = super::bp::active(&p, &l);
                        self.send_breakpoints(p, l);
                    }
                    self.run_to = None;
                }
                if let Some(p) = self.run_to.take() {
                    let set = super::bp::active(&p, &self.breakpoints.get(&p).cloned().unwrap_or_default());
                    self.send_breakpoints(p, set);
                }
                self.state = State::Stopped;
                self.stop_reason = body.get("reason").and_then(Value::as_str).unwrap_or_default().to_owned();
                if let Some(t) = body.get("threadId").and_then(Value::as_i64) {
                    self.thread = Some(t);
                }
                if self.stop_reason == "exception"
                    && let Some(t) = body.get("text").or_else(|| body.get("description")).and_then(Value::as_str)
                {
                    self.stop_text = t.to_owned();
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
    std::fs::write(&file, "import os, threading, time\nready=threading.Event()\nstop=threading.Event()\ndef worker():\n    ready.set()\n    while not stop.is_set():\n        time.sleep(0.01)\nthreading.Thread(target=worker,daemon=True,name='OsirisWorker').start()\nready.wait()\nassert os.environ['QA_ENV']=='ok'\nstop.set()\nprint('done')\n").unwrap();
    let mut d = Dap::configured(
        &py,
        Path::new("qa_module"),
        &[],
        &root,
        BTreeMap::from([(file, BTreeSet::from([10]))]),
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
        if d.state==State::Stopped && !stopped && !d.frames.is_empty() && d.threads.len()>1{
            let main=d.thread.unwrap();
            let worker=d.threads.iter().find(|(id,_)|*id!=main).unwrap().0;
            for id in [worker,main]{
                d.select_thread(id);
                for _ in 0..200{
                    d.poll();if !d.frames.is_empty(){break}
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                assert_eq!(d.thread,Some(id));assert!(!d.frames.is_empty(),"thread {id}, main {main}, {:?}",d.threads);
                if id==worker{assert!(d.frames.iter().any(|f|f.name.contains("worker")));}
            }
            stopped=true;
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
#[ignore = "requires compiled C/C++/Rust fixtures and LLDB DAP or CodeLLDB"]
fn native_breakpoints() {
    let root = PathBuf::from(std::env::var_os("OSIRIS_DAP_FIXTURES").unwrap());
    for (file, program, line) in [("ctest.c", "ctest", 3), ("cpptest.cpp", "cpptest", 3), ("probe.rs", "probe", 2)] {
        probe(&root, file, &format!("{program}{}", std::env::consts::EXE_SUFFIX), line);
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
    probe_with(root, file, program, line, &JavaProject::default())
}
#[cfg(test)]
fn probe_with(root: &Path, file: &str, program: &str, line: usize, java: &JavaProject) {
    let d = Dap::compiled_with(
        &root.join(program),
        &[],
        &[],
        &root,
        BTreeMap::from([(root.join(file), BTreeSet::from([line]))]),
        Arc::new(|| {}),
        java,
    )
    .unwrap();
    drive(d, file, line);
}
#[cfg(test)]
fn drive(mut d: Dap, file: &str, line: usize) {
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

/// Installs each adapter through the same code the Install button runs (into `OSIRIS_DATA`),
/// builds what needs building and debugs every language: breakpoint, watch 41, step, watch 42,
/// run to the end. Runtimes (node, go, dotnet, ruby, php + Xdebug, clang, JDK, Python) on PATH.
#[cfg(windows)]
#[test]
#[ignore = "end-to-end: downloads adapters into OSIRIS_DATA; needs every runtime on PATH"]
fn e2e_install_and_debug_every_language() {
    use crate::win::debugtools::BuildJob;
    assert!(std::env::var_os("OSIRIS_DATA").is_some(), "set OSIRIS_DATA to a scratch folder");
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("fixtures").join("osiris-dap");
    // A Vietnamese folder name: paths must survive every adapter's argv/URI handling.
    let leaf = if std::env::var_os("OSIRIS_E2E_ASCII").is_some_and(|v| !v.is_empty()) { "project" } else { "dự án thử" };
    let root = std::env::temp_dir().join(format!("osiris-e2e-{}", std::process::id())).join(leaf);
    copy_dir(&src, &root);
    let only = std::env::var("OSIRIS_E2E_ONLY").unwrap_or_default();
    let wanted = |k: &str| only.is_empty() || only.split(',').any(|o| o == k);
    let tools = ["js-debug", "codelldb", "netcoredbg", "php-debug", "osiris-java-debug", "delve", "debugpy"];
    for t in tools {
        let need = match t {
            "js-debug" => wanted("js") || wanted("ts"),
            "codelldb" => wanted("rust") || wanted("c") || wanted("cpp"),
            "netcoredbg" => wanted("csharp"),
            "php-debug" => wanted("php"),
            "osiris-java-debug" => wanted("java") || wanted("javapkg"),
            "delve" => wanted("go"),
            _ => wanted("python"),
        };
        if need && std::env::var_os("OSIRIS_E2E_REUSE").is_none() {
            let t0 = std::time::Instant::now();
            super::adapters::install(t, &|l| eprintln!("[install {t}] {l}")).unwrap_or_else(|e| panic!("install {t}: {e}"));
            eprintln!("[install {t}] done in {:?}", t0.elapsed());
        }
    }
    let mut failed = Vec::new();
    let mut check = |name: &str, f: &dyn Fn()| {
        if !wanted(name) {
            return;
        }
        let t0 = std::time::Instant::now();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
        eprintln!("=== {name}: {} in {:?}", if r.is_ok() { "PASS" } else { "FAIL" }, t0.elapsed());
        if r.is_err() {
            failed.push(name.to_owned());
        }
    };
    check("js", &|| probe(&root, "test.js", "test.js", 1));
    check("ts", &|| probe(&root, "test.ts", "test.ts", 1));
    check("go", &|| probe(&root, "main.go", "main.go", 4));
    check("java", &|| probe(&root, "Probe.java", "Probe.java", 3));
    check("javapkg", &|| {
        let pkg = root.join("javapkg");
        probe(&pkg, "com/acme/App.java", "com/acme/App.java", 5)
    });
    for kind in ["maven", "gradle"] {
        check(kind, &|| {
            // A real build with a dependency: the classpath must reach both javac and the JVM.
            let proj = root.join(kind);
            let pkg = proj.join("src").join("main").join("java").join("com").join("acme");
            std::fs::create_dir_all(&pkg).unwrap();
            if kind == "maven" {
                std::fs::write(proj.join("pom.xml"), r#"<project xmlns="http://maven.apache.org/POM/4.0.0"><modelVersion>4.0.0</modelVersion>
<groupId>com.acme</groupId><artifactId>probe</artifactId><version>1</version>
<properties><maven.compiler.release>17</maven.compiler.release><project.build.sourceEncoding>UTF-8</project.build.sourceEncoding></properties>
<dependencies><dependency><groupId>org.apache.commons</groupId><artifactId>commons-lang3</artifactId><version>3.14.0</version></dependency></dependencies>
</project>"#).unwrap();
            } else {
                std::fs::write(proj.join("build.gradle"), "plugins { id 'java' }\nrepositories { mavenCentral() }\ndependencies { implementation 'org.apache.commons:commons-lang3:3.14.0' }\n").unwrap();
                std::fs::write(proj.join("settings.gradle"), "rootProject.name = 'probe'\n").unwrap();
            }
            std::fs::write(pkg.join("Main.java"), "package com.acme;\n\nimport org.apache.commons.lang3.StringUtils;\n\npublic class Main {\n    public static void main(String[] args) {\n        int answer = StringUtils.length(\"abc\") + 38;\n        answer++;\n        System.out.println(answer);\n    }\n}\n").unwrap();
            let file = pkg.join("Main.java");
            let job = crate::win::debugtools::build_job(&file, &root).unwrap();
            let l = job.run(&|line| eprintln!("[{kind}] {line}")).unwrap_or_else(|e| panic!("{kind} build: {e}"));
            assert!(l.java.classpath.as_deref().is_some_and(|c| c.contains("commons-lang3")), "{:?}", l.java.classpath);
            let rel = file.strip_prefix(&proj).unwrap().to_string_lossy().into_owned();
            probe_with(&proj, &rel, &rel, 7, &l.java)
        });
    }
    check("php", &|| probe(&root, "probe.php", "probe.php", 2));
    check("ruby", &|| probe(&root, "probe.rb", "probe.rb", 1));
    check("csharp", &|| {
        let out = std::process::Command::new("dotnet")
            .args(["build", "-c", "Debug", "-nologo", "-v", "q"])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
        probe(&root, "Program.cs", "bin/Debug/net8.0/probe.dll", 1)
    });
    for (name, file, line) in [("rust", "probe.rs", 2), ("c", "ctest.c", 3), ("cpp", "cpptest.cpp", 3)] {
        check(name, &|| {
            let job = crate::win::debugtools::build_job(&root.join(file), &root).unwrap();
            assert!(matches!(job, BuildJob::Rustc { .. } | BuildJob::Cc { .. }));
            let l = job.run(&|_| {}).unwrap_or_else(|e| panic!("build {file}: {e}"));
            probe(&root, file, &l.program.to_string_lossy(), line)
        });
    }
    check("python", &|| {
        // A fresh venv has no debugpy: the managed copy must be picked up.
        let venv = root.join("venv");
        let py = std::env::var_os("OSIRIS_E2E_PYTHON").map(PathBuf::from).unwrap_or_else(|| "python".into());
        let out = quiet(&mut std::process::Command::new(&py))
            .args(["-m", "venv", "--without-pip"]).arg(&venv).output().unwrap();
        assert!(out.status.success(), "venv: {}",String::from_utf8_lossy(&out.stderr));
        let vpy = venv.join("Scripts").join("python.exe");
        assert!(super::adapters::debugpy_path(&vpy).unwrap().is_some(), "venv unexpectedly has debugpy");
        let file = root.join("probe.py");
        let d = Dap::start_python(&vpy, &file, &[], &root, BTreeMap::from([(file.clone(), BTreeSet::from([1]))]), Arc::new(|| {}))
            .unwrap();
        drive(d, "probe.py", 1)
    });
    let _ = std::fs::remove_dir_all(root.parent().unwrap());
    assert!(failed.is_empty(), "failed: {failed:?}");
}

#[cfg(test)]
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

#[cfg(test)]
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// [`drive`] for attach sessions: the debuggee is a separate process, and a listening
/// session (Xdebug, debugpy listen) outlives it, so the session is stopped once it exits.
#[cfg(test)]
fn drive_attached(mut d: Dap, file: &str, line: usize, child: &mut std::process::Child) {
    d.add_watch(if file.ends_with(".php") { "$answer" } else { "answer" }.into());
    let mut stops = 0;
    let mut exited = None;
    for _ in 0..3000 {
        for e in d.poll() {
            eprintln!("{file}: {e:?}");
        }
        if d.state == State::Stopped && d.watches[0].1.is_some() {
            eprintln!("{file}: stopped ({}) at {}", d.stop_reason, d.frames[d.frame].line);
            assert_eq!(d.frames[d.frame].line as usize, line + 1 + stops, "{file}");
            assert_eq!(d.watches[0].1.as_ref().unwrap().value, if stops == 0 { "41" } else { "42" }, "{file}");
            stops += 1;
            if stops == 1 { d.step_over() } else { d.resume() }
        }
        if exited.is_none() {
            exited = child.try_wait().unwrap();
        }
        if stops == 2 && exited.is_some() {
            d.stop();
            break;
        }
        if !d.is_active() && stops < 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let _ = child.kill();
    assert!(stops == 2, "{file}: stops={stops} {:?}", d.wire.last_stderr());
    assert!(exited.is_some_and(|s| s.success()), "{file}: debuggee {exited:?}");
}

#[test]
#[ignore = "end-to-end: needs OSIRIS_DATA with the adapters and python/go/node/php/java on PATH"]
fn e2e_attach_every_kind() {
    use std::process::{Command, Stdio};
    assert!(std::env::var_os("OSIRIS_DATA").is_some(), "set OSIRIS_DATA");
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("fixtures").join("osiris-dap");
    let root = std::env::temp_dir().join(format!("osiris-attach-{}", std::process::id())).join("dự án thử");
    copy_dir(&src, &root);
    // Delve publishes the real source path, including macOS's /private prefix.
    let root = root.canonicalize().unwrap();
    let only = std::env::var("OSIRIS_E2E_ONLY").unwrap_or_default();
    let wanted = |k: &str| only.is_empty() || only.split(',').any(|o| o == k);
    let python = PathBuf::from(std::env::var("OSIRIS_E2E_PYTHON").unwrap_or_else(|_| "python".into()));
    let pp = |kv: &[(&str, String)]| -> super::runtypes::Params { kv.iter().map(|(k, v)| (k.to_string(), v.clone())).collect() };
    let bps = |f: &str, l: usize| BTreeMap::from([(root.join(f), BTreeSet::from([l]))]);
    let wait_port = |port: u16| {
        for _ in 0..300 {
            // Bind instead of connect: debugpy and Xdebug clients take the first connection.
            if std::net::TcpListener::bind(("127.0.0.1", port)).is_err() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("nothing listens on {port}");
    };
    let mut failed = Vec::new();
    let mut check = |name: &str, f: &dyn Fn()| {
        if !wanted(name) {
            return;
        }
        let t0 = std::time::Instant::now();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
        eprintln!("=== {name}: {} in {:?}", if r.is_ok() { "PASS" } else { "FAIL" }, t0.elapsed());
        if r.is_err() {
            failed.push(name.to_owned());
        }
    };
    let debugpy_env = || super::adapters::debugpy_path(&python).unwrap().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    check("python-remote", &|| {
        let port = free_port();
        let mut child = Command::new(&python)
            .args(["-m", "debugpy", "--listen", &format!("127.0.0.1:{port}"), "--wait-for-client", "probe.py"])
            .env("PYTHONPATH", debugpy_env())
            .current_dir(&root)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        wait_port(port);
        let d = Dap::attach("python-remote", &pp(&[("host", "127.0.0.1".into()), ("port", port.to_string())]), &root, &python, true, bps("probe.py", 1), Arc::new(|| {}))
            .unwrap();
        drive_attached(d, "probe.py", 1, &mut child);
    });
    check("python-debug-server", &|| {
        let port = free_port();
        std::fs::write(
            root.join("connect.py"),
            format!("import debugpy; debugpy.connect(('127.0.0.1', {port})); debugpy.wait_for_client()\nanswer = 41\nanswer += 1\nprint(answer)\n"),
        )
        .unwrap();
        let d = Dap::attach("python-debug-server", &pp(&[("host", "localhost".into()), ("port", port.to_string())]), &root, &python, true, bps("connect.py", 2), Arc::new(|| {}))
            .unwrap();
        let mut d = d;
        // The adapter listens once it has the attach request.
        for _ in 0..200 {
            d.poll();
            if std::net::TcpListener::bind(("127.0.0.1", port)).is_err() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let mut child = Command::new(&python).arg("connect.py").env("PYTHONPATH", debugpy_env()).current_dir(&root).stdout(Stdio::null()).spawn().unwrap();
        drive_attached(d, "connect.py", 2, &mut child);
    });
    check("go-remote", &|| {
        let port = free_port();
        let dlv = super::adapters::dlv().unwrap();
        let mut child = Command::new(dlv)
            .args(["debug", "--headless", &format!("--listen=127.0.0.1:{port}"), "--api-version=2", "--accept-multiclient", "main.go"])
            .current_dir(&root)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        wait_port(port);
        let d = Dap::attach("go-remote", &pp(&[("host", "127.0.0.1".into()), ("port", port.to_string())]), &root, &python, true, bps("main.go", 4), Arc::new(|| {}))
            .unwrap();
        drive_go(d, &mut child);
    });
    check("node-remote", &|| {
        let port = free_port();
        let node = super::adapters::node().unwrap();
        let mut child = Command::new(node).arg(format!("--inspect-brk=127.0.0.1:{port}")).arg("test.js").current_dir(&root).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        wait_port(port);
        let d = Dap::attach("node-remote", &pp(&[("host", "127.0.0.1".into()), ("port", port.to_string())]), &root, &python, true, bps("test.js", 1), Arc::new(|| {}))
            .unwrap();
        drive_attached(d, "test.js", 1, &mut child);
    });
    check("php-remote", &|| {
        let port = free_port();
        let mut d = Dap::attach("php-remote", &pp(&[("port", port.to_string())]), &root, &python, true, bps("probe.php", 2), Arc::new(|| {})).unwrap();
        for _ in 0..200 {
            d.poll();
            if std::net::TcpListener::bind(("127.0.0.1", port)).is_err() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let php = super::adapters::php().unwrap();
        let mut child = Command::new(php)
            .args(["-dxdebug.mode=debug", "-dxdebug.start_with_request=yes", "-dxdebug.client_host=127.0.0.1", &format!("-dxdebug.client_port={port}"), "probe.php"])
            .current_dir(&root)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        drive_attached(d, "probe.php", 2, &mut child);
    });
    check("remote-jvm", &|| {
        let port = free_port();
        let javac = super::adapters::java("javac").unwrap();
        assert!(Command::new(javac).args(["-g", "-d", "jvm-out", "Probe.java"]).current_dir(&root).status().unwrap().success());
        let java = super::adapters::java("java").unwrap();
        let mut child = Command::new(java)
            .arg(format!("-agentlib:jdwp=transport=dt_socket,server=y,suspend=y,address=127.0.0.1:{port}"))
            .args(["-cp", "jvm-out", "Probe"])
            .current_dir(&root)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(800));
        let d = Dap::attach("remote-jvm", &pp(&[("host", "127.0.0.1".into()), ("port", port.to_string()), ("mode", "attach".into())]), &root, &python, true, bps("Probe.java", 3), Arc::new(|| {}))
            .unwrap();
        drive_attached(d, "Probe.java", 3, &mut child);
    });
    let _ = std::fs::remove_dir_all(root.parent().unwrap());
    assert!(failed.is_empty(), "failed: {failed:?}");
}

/// Go Remote: Delve's headless server ends with the program, so the session ends with it.
#[cfg(test)]
fn drive_go(d: Dap, child: &mut std::process::Child) {
    drive(d, "main.go", 4);
    for _ in 0..100 {
        if child.try_wait().unwrap().is_some() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let _ = child.kill();
}

#[test]
#[ignore = "end-to-end: needs OSIRIS_DATA with js-debug, node on PATH and Edge or Chrome"]
fn e2e_browser_debug() {
    let root = std::env::temp_dir().join(format!("osiris-web-{}", std::process::id())).join("dự án thử");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("app.js"), "let answer = 41;\nanswer += 1;\nconsole.log(answer);\n").unwrap();
    std::fs::write(root.join("index.html"), "<!doctype html><script src=\"app.js\"></script>\n").unwrap();
    let url = format!("file:///{}", root.join("index.html").to_string_lossy().replace('\\', "/"));
    let browser = std::env::var("OSIRIS_E2E_BROWSER").unwrap_or_else(|_| "edge".into());
    let pp: super::runtypes::Params = [("url", url), ("browser", browser), ("$runtimeArgs", "--headless=new".into())]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    let bps = BTreeMap::from([(root.join("app.js"), BTreeSet::from([1]))]);
    let mut d = Dap::attach("js-browser", &pp, &root, Path::new("python"), true, bps, Arc::new(|| {})).unwrap();
    d.add_watch("answer".into());
    let mut stops = 0;
    for _ in 0..3000 {
        for e in d.poll() {
            eprintln!("web: {e:?}");
        }
        if d.state == State::Stopped && d.watches[0].1.is_some() {
            assert_eq!(d.frames[d.frame].line, 2 + stops);
            assert_eq!(d.watches[0].1.as_ref().unwrap().value, if stops == 0 { "41" } else { "42" });
            stops += 1;
            if stops == 1 { d.step_over() } else { d.resume() }
        }
        if stops == 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    d.stop();
    let _ = std::fs::remove_dir_all(root.parent().unwrap());
    assert_eq!(stops, 2, "{:?}", d.wire.last_stderr());
}

#[cfg(windows)]
#[test]
#[ignore = "end-to-end: needs javac/java, and mvn on PATH for the Maven module"]
fn e2e_java_application_build_run_debug() {
    let root = std::env::temp_dir().join(format!("osiris-app-{}", std::process::id())).join("dự án thử");
    let pkg = root.join("src").join("com").join("acme");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(pkg.join("Helper.java"), "package com.acme;\n\npublic class Helper {\n    static int base() { return 41; }\n}\n").unwrap();
    std::fs::write(
        pkg.join("Main.java"),
        "package com.acme;\n\npublic class Main {\n    public static void main(String[] args) {\n        int answer = Helper.base();\n        answer++;\n        System.out.println(answer + \" \" + args.length);\n    }\n}\n",
    )
    .unwrap();
    let run = crate::win::debugtools::java_build(&root, &root, false, "com.acme.Main", &|l| eprintln!("[build] {l}")).unwrap();
    assert!(run.main_source.as_ref().is_some_and(|p| p.ends_with("Main.java")), "{run:?}");
    // Run: the configuration's command line with the classpath resolved.
    let c = super::runconfig::RunConfig {
        kind: "application".into(),
        values: [("mainClass", "com.acme.Main"), ("programArgs", "a b"), ("classpath", super::runtypes::CLASSPATH)]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        ..Default::default()
    };
    let (exe, mut args, cwd, _) = c.launch(&root).unwrap();
    for a in &mut args {
        if a == super::runtypes::CLASSPATH {
            *a = run.classpath.clone();
        }
    }
    let java = if exe == Path::new("java") { super::adapters::java("java").unwrap() } else { exe };
    let out = std::process::Command::new(java).args(&args).current_dir(cwd).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "42 2", "{}", String::from_utf8_lossy(&out.stderr));
    // Debug: the main class's source with the module's classpath and roots.
    let src = run.main_source.clone().unwrap();
    let java = JavaProject { classpath: Some(run.classpath.clone()), source_roots: run.roots.clone(), main_class: Some("com.acme.Main".into()) };
    let bps = BTreeMap::from([(src.clone(), BTreeSet::from([5]))]);
    let d = Dap::compiled_with(&src, &[], &[], &root, bps, Arc::new(|| {}), &java).unwrap();
    drive(d, "Main.java", 5);
    let _ = std::fs::remove_dir_all(root.parent().unwrap());
}

/// The project JDK when it can run the Java debug bridge (17+, per its `release` file);
/// an older project JDK would fail with UnsupportedClassVersionError, so the bridge then
/// uses the JDK Osiris found itself.
fn bridge_java(root: &Path) -> Option<PathBuf> {
    let java = super::run::sdk_path(root, "java")?;
    let release = std::fs::read_to_string(java.parent()?.parent()?.join("release")).ok()?;
    let version = release.lines().find_map(|l| l.strip_prefix("JAVA_VERSION="))?.trim_matches('"').to_owned();
    let major = version.strip_prefix("1.").unwrap_or(&version).split(['.', '-', '+']).next()?.parse::<u32>().ok()?;
    (major >= 17).then_some(java)
}

#[cfg(windows)]
#[test]
fn bridge_java_needs_jdk_17() {
    let dir = tempfile::tempdir().unwrap();
    let java = dir.path().join("jdk/bin/java.exe");
    std::fs::create_dir_all(java.parent().unwrap()).unwrap();
    std::fs::write(&java, b"").unwrap();
    let key = format!("sdk.java:{}", dir.path().display());
    crate::state::set(&key, &java.to_string_lossy());
    std::fs::write(dir.path().join("jdk/release"), "JAVA_VERSION=\"1.8.0_392\"\n").unwrap();
    assert_eq!(bridge_java(dir.path()), None);
    std::fs::write(dir.path().join("jdk/release"), "JAVA_VERSION=\"21.0.5\"\n").unwrap();
    assert_eq!(bridge_java(dir.path()), Some(java));
    crate::state::set(&key, "");
}

#[cfg(test)]
#[test]
fn breakpoint_conditions_are_sent_and_cleared() {
    let path = std::env::temp_dir().join("osiris-cond-test.py");
    let lines: BTreeSet<usize> = [2, 9].into_iter().collect();
    set_condition(&path, 9, Some("  x > 3 "));
    let args = breakpoint_args(&path, &lines);
    assert_eq!(args[0], json!({ "line": 3 }));
    assert_eq!(args[1], json!({ "line": 10, "condition": "x > 3" }));
    set_condition(&path, 9, Some("   "));
    assert_eq!(condition(&path, 9), None);
    assert_eq!(breakpoint_args(&path, &lines)[1], json!({ "line": 10 }));
}

/// See `Dap::expr_for_key`.
pub fn key_expr(key: &str, watches: &[(String, Option<Var>)]) -> Option<String> {
    let mut parts = key.split('/');
    let head = parts.next()?;
    let mut out = match head.strip_prefix("#watch") {
        Some(n) => watches.get(n.parse::<usize>().ok()?)?.0.clone(),
        None => String::new(),
    };
    // `a + b` needs parentheses before `.x` or `[0]`.
    if key.contains('/') && out.contains([' ', '+', '-', '*', '/', '%', '<', '>', '=', '&', '|', '^', '~']) {
        out = format!("({out})");
    }
    for p in parts {
        // debugpy groups ("special variables", "function variables") are not attributes.
        if p.contains(' ') && !p.starts_with(['\'', '"']) {
            continue;
        }
        if out.is_empty() {
            out = p.to_owned();
        } else if p.parse::<i64>().is_ok() || p.starts_with(['\'', '"']) {
            out = format!("{out}[{p}]");
        } else {
            out = format!("{out}.{p}");
        }
    }
    (!out.is_empty()).then_some(out)
}

#[test]
fn variable_keys_become_expressions() {
    let w = vec![("self.env".to_string(), None)];
    assert_eq!(key_expr("Locals/self/partner_id", &w).as_deref(), Some("self.partner_id"));
    assert_eq!(key_expr("Locals/lines/0/name", &w).as_deref(), Some("lines[0].name"));
    assert_eq!(key_expr("Locals/vals/'đơn_giá'", &w).as_deref(), Some("vals['đơn_giá']"));
    assert_eq!(key_expr("Locals/self/special variables/__class__", &w).as_deref(), Some("self.__class__"));
    assert_eq!(key_expr("#watch0/user", &w).as_deref(), Some("self.env.user"));
    let sum = vec![("a + b".to_string(), None)];
    assert_eq!(key_expr("#watch0/x", &sum).as_deref(), Some("(a + b).x"));
    assert_eq!(key_expr("#watch0", &sum).as_deref(), Some("a + b"));
    assert_eq!(key_expr("Locals", &w), None);
    assert_eq!(key_expr("#watch5/x", &w), None);
}
