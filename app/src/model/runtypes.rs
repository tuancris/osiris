//! Run configuration types (IntelliJ's "Add New Configuration" list), ported from
//! the declarative types of the original workbench: each type lists its form
//! fields (stored in `RunConfig.extras.params`) and turns them into the command
//! line that is launched. That is what lets one dialog run any language: a type
//! only describes its form and its command line.

use ide_run::RunConfig;
use std::collections::BTreeMap;
use std::sync::OnceLock;

mod more;
pub use more::{CLASSPATH, TEST_CLASSPATH, debug_only, find_unreal_editor, junit_build_command, output, validate};
pub use more::{browser_url, host_of, port_of};

pub type Params = BTreeMap<String, String>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Browse {
    File,
    Dir,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Control {
    Text,
    /// A command line (arguments); same as text, quoted like a shell.
    Arguments,
    /// Several lines (script text).
    Textarea,
    /// `"true"` or absent.
    Checkbox,
    /// A fixed list of `(value, label)`.
    Select(&'static [(&'static str, &'static str)]),
    /// The Python interpreter chooser: Project default, detected interpreters, Custom command.
    Interpreter,
    /// Read-only text computed from the other values (`more::output(tag, params)`).
    Output(&'static str),
}

pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub control: Control,
    pub placeholder: &'static str,
    pub hint: &'static str,
    pub required: bool,
    pub browse: Option<Browse>,
    pub visible: fn(&Params) -> bool,
}

const fn always(_: &Params) -> bool {
    true
}

const fn f(key: &'static str, label: &'static str) -> Field {
    Field { key, label, control: Control::Text, placeholder: "", hint: "", required: false, browse: None, visible: always }
}

impl Field {
    const fn ph(mut self, p: &'static str) -> Self {
        self.placeholder = p;
        self
    }
    const fn hint(mut self, h: &'static str) -> Self {
        self.hint = h;
        self
    }
    const fn req(mut self) -> Self {
        self.required = true;
        self
    }
    const fn file(mut self) -> Self {
        self.browse = Some(Browse::File);
        self
    }
    const fn dir(mut self) -> Self {
        self.browse = Some(Browse::Dir);
        self
    }
    const fn args(mut self) -> Self {
        self.control = Control::Arguments;
        self
    }
    const fn check(mut self) -> Self {
        self.control = Control::Checkbox;
        self
    }
    const fn area(mut self) -> Self {
        self.control = Control::Textarea;
        self
    }
    const fn select(mut self, o: &'static [(&'static str, &'static str)]) -> Self {
        self.control = Control::Select(o);
        self
    }
    const fn when(mut self, v: fn(&Params) -> bool) -> Self {
        self.visible = v;
        self
    }
}

/// What a configuration launches.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub command: String,
    pub args: Vec<String>,
    /// `Some` when the type sets the working directory itself (`ownsWorkingDirectory`).
    pub cwd: Option<String>,
    /// Environment variables the params set (`None` removes one they set before).
    pub set_env: Vec<(&'static str, Option<String>)>,
}

pub struct RunType {
    pub id: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
    /// Parent node in "Add New Configuration" (`Docker`, `Servers`).
    pub group: Option<&'static str>,
    pub description: &'static str,
    pub defaults: fn() -> Params,
    pub fields: Vec<Field>,
    /// `None`: the type launches no process itself (Compound).
    pub command_line: fn(&Params) -> Option<Line>,
    /// Params reproducing a configuration made elsewhere (detection, older files).
    pub params_from: fn(&RunConfig) -> Option<Params>,
    pub owns_cwd: bool,
    pub debug_adapter: Option<&'static str>,
}

// ------------------------------------------------------------ command lines

/// Splits arguments like a shell: whitespace separates, quotes group. On Windows a
/// backslash is literal (paths) unless it escapes a quote.
pub fn parse_args(input: &str) -> Vec<String> {
    tokenize(input, cfg!(windows))
}

pub fn tokenize(input: &str, windows_paths: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut has = false;
    let mut quote: Option<char> = None;
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else if ch == '\\' && q == '"' && next.is_some_and(|n| if windows_paths { n == '"' } else { "\"\\$`".contains(n) }) {
                cur.push(next.unwrap_or_default());
                i += 1;
            } else {
                cur.push(ch);
            }
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
            has = true;
        } else if ch == '\\' && next.is_some() && (!windows_paths || next.is_some_and(|n| n == '"' || n == '\'')) {
            cur.push(next.unwrap_or_default());
            has = true;
            i += 1;
        } else if ch.is_whitespace() {
            if has || !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            has = false;
        } else {
            cur.push(ch);
        }
        i += 1;
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Joins arguments back into one line, quoting those that need it.
pub fn format_args(args: &[String]) -> String {
    args.iter()
        .map(|a| {
            if a.is_empty() {
                "\"\"".to_string()
            } else if a.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'') {
                format!("\"{}\"", a.replace('"', "\\\""))
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The executable's bare name: `C:\x\pytest.exe` → `pytest`.
pub fn command_name(cmd: &str) -> String {
    let base = cmd.rsplit(['/', '\\']).next().unwrap_or(cmd);
    let lower = base.to_ascii_lowercase();
    for ext in [".exe", ".cmd", ".bat", ".com"] {
        if let Some(s) = lower.strip_suffix(ext) {
            return base[..s.len()].to_string();
        }
    }
    base.to_string()
}

pub fn system_python() -> &'static str {
    if cfg!(windows) { "python" } else { "python3" }
}

fn p<'a>(p: &'a Params, k: &str) -> &'a str {
    p.get(k).map(|s| s.as_str()).unwrap_or("")
}
fn t<'a>(pp: &'a Params, k: &str) -> &'a str {
    p(pp, k).trim()
}
fn on(pp: &Params, k: &str) -> bool {
    p(pp, k) == "true"
}
fn params(kv: &[(&str, &str)]) -> Params {
    kv.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}
fn opt(v: &str, name: &str) -> Vec<String> {
    if v.trim().is_empty() { vec![] } else { vec![name.to_string(), v.trim().to_string()] }
}
fn dir_of(c: &RunConfig) -> String {
    c.cwd.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}
fn line(command: impl Into<String>, args: Vec<String>) -> Option<Line> {
    Some(Line { command: command.into(), args, ..Default::default() })
}
fn line_in(command: impl Into<String>, args: Vec<String>, cwd: &str) -> Option<Line> {
    Some(Line { command: command.into(), args, cwd: Some(cwd.trim().to_string()), ..Default::default() })
}
fn none_from(_: &RunConfig) -> Option<Params> {
    None
}
fn no_defaults() -> Params {
    Params::new()
}

// ------------------------------------------------------------ Python helpers

pub const CUSTOM_INTERPRETER: &str = "custom";

fn is_plain_python(cmd: &str) -> bool {
    let n = command_name(cmd).to_ascii_lowercase();
    n == "python" || n == "python3"
}

fn is_absolute(path: &str) -> bool {
    let b = path.as_bytes();
    path.starts_with('/') || path.starts_with('\\') || (b.len() > 2 && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
}

fn is_python_executable(path: &str) -> bool {
    let n = command_name(path).to_ascii_lowercase();
    n == "python" || n == "python3" || (n.starts_with("python3.") && n[8..].chars().all(|c| c.is_ascii_digit()))
}

/// The Interpreter dropdown's value: `""` (Project default), an interpreter path, or `custom`.
pub fn interpreter_choice(pp: &Params) -> String {
    let command = t(pp, "command");
    let chosen = p(pp, "interpreter");
    if chosen == CUSTOM_INTERPRETER || (!chosen.is_empty() && chosen == command) {
        return chosen.to_string();
    }
    if command.is_empty() || is_plain_python(command) {
        return String::new();
    }
    if is_absolute(command) && is_python_executable(command) { command.to_string() } else { CUSTOM_INTERPRETER.to_string() }
}

/// `params` after choosing `choice` in the Interpreter dropdown.
pub fn choose_interpreter(choice: &str, pp: &Params) -> Params {
    let mut out = pp.clone();
    out.remove("interpreter");
    if choice == CUSTOM_INTERPRETER {
        out.insert("interpreter".into(), CUSTOM_INTERPRETER.into());
    } else if choice.is_empty() {
        out.insert("command".into(), system_python().into());
    } else {
        out.insert("interpreter".into(), choice.into());
        out.insert("command".into(), choice.into());
    }
    out
}

fn custom_command(pp: &Params) -> bool {
    interpreter_choice(pp) == CUSTOM_INTERPRETER
}

fn interpreter_fields() -> Vec<Field> {
    vec![
        Field { control: Control::Interpreter, ..f("interpreter", "Interpreter") },
        f("command", "Command").ph(system_python()).req().when(custom_command).hint("e.g. python3, .venv/bin/python, uv, poetry"),
        f("runnerArgs", "Runner arguments").ph("Leave empty for python.exe (uv/poetry: run python)").hint("Options before the script. Pass script options in Arguments."),
    ]
}

/// Index of `-m <module>` in `args`.
fn module_at(args: &[String], module: &str) -> Option<usize> {
    args.windows(2).position(|w| w[0] == "-m" && w[1] == module)
}

fn take_server_options(args: &[String], short: bool) -> (String, String, Vec<String>) {
    let (mut host, mut port, mut rest) = (String::new(), String::new(), Vec::new());
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let (name, val) = a.split_once('=').map(|(n, v)| (n, Some(v.to_string()))).unwrap_or((a.as_str(), None));
        let key = match name {
            "--host" => Some(0),
            "--port" => Some(1),
            "-h" if short => Some(0),
            "-p" if short => Some(1),
            _ => None,
        };
        match key {
            Some(k) if val.is_some() || i + 1 < args.len() => {
                let v = match val {
                    Some(v) => v,
                    None => {
                        i += 1;
                        args[i].clone()
                    }
                };
                if k == 0 { host = v } else { port = v }
            }
            _ => rest.push(a.clone()),
        }
        i += 1;
    }
    (host, port, rest)
}

// ------------------------------------------------------------ the types

static TYPES: OnceLock<Vec<RunType>> = OnceLock::new();

/// Every registered type, sorted by label (the Add New Configuration order).
pub fn all() -> &'static [RunType] {
    TYPES.get_or_init(|| {
        let mut v = builtin();
        v.sort_by_key(|t| t.label.to_lowercase());
        v
    })
}

pub fn by_id(id: &str) -> Option<&'static RunType> {
    all().iter().find(|t| t.id == id)
}

const SHELL_MODES: &[(&str, &str)] = &[("file", "Script file"), ("text", "Script text"), ("command", "Command line")];
const PY_MODES: &[(&str, &str)] = &[("script", "Script file"), ("module", "Module")];
const NPM_COMMANDS: &[(&str, &str)] = &[("run", "run"), ("test", "test"), ("start", "start"), ("install", "install"), ("ci", "ci"), ("publish", "publish"), ("pack", "pack")];
const PACKAGE_MANAGERS: &[(&str, &str)] = &[("npm", "npm"), ("pnpm", "pnpm"), ("yarn", "yarn"), ("bun", "bun")];
const BUN_COMMANDS: &[(&str, &str)] = &[("run", "run"), ("test", "test")];
const CELERY_MODES: &[(&str, &str)] = &[("worker", "Worker"), ("call", "Enqueue task")];
const GO_SCOPES: &[(&str, &str)] = &[("package", "Package"), ("file", "File"), ("directory", "Directory")];

fn builtin() -> Vec<RunType> {
    let mut v = vec![
        // ---------------------------------------------------------- generic
        RunType {
            id: "shell",
            label: "Shell Script",
            icon: "shell",
            group: None,
            description: "Run a script file, script text or command line",
            defaults: || params(&[("mode", "file")]),
            fields: vec![
                f("mode", "Execute").select(SHELL_MODES),
                f("path", "Script path").req().file().when(|p| p.get("mode").is_none_or(|m| m == "file")),
                f("options", "Script options").when(|p| p.get("mode").is_none_or(|m| m == "file")),
                f("interpreter", "Interpreter path").file().ph("Run the script directly").when(|p| p.get("mode").is_none_or(|m| m == "file")),
                f("interpreterOptions", "Interpreter options").when(|pp| p(pp, "mode") != "text" && p(pp, "mode") != "command" && !t(pp, "interpreter").is_empty()),
                f("script", "Script text").area().req().when(|pp| p(pp, "mode") == "text"),
                f("command", "Command").req().ph("e.g. ./gradlew or cargo").when(|pp| p(pp, "mode") == "command"),
                f("args", "Arguments").args().ph("Space separated; quote with ' or \"").when(|pp| p(pp, "mode") == "command"),
            ],
            command_line: |pp| match p(pp, "mode") {
                "text" => line(p(pp, "script"), vec![]),
                "command" => line(p(pp, "command"), parse_args(p(pp, "args"))),
                _ => {
                    let path = p(pp, "path").to_string();
                    if t(pp, "interpreter").is_empty() {
                        line(path, parse_args(p(pp, "options")))
                    } else {
                        let mut a = parse_args(p(pp, "interpreterOptions"));
                        a.push(path);
                        a.extend(parse_args(p(pp, "options")));
                        line(t(pp, "interpreter"), a)
                    }
                }
            },
            params_from: |c| Some(params(&[("mode", "command"), ("command", &c.command), ("args", &format_args(&c.args))])),
            owns_cwd: false,
            debug_adapter: None,
        },
        RunType {
            id: "program",
            label: "Program",
            icon: "binary",
            group: None,
            description: "Run an executable with arguments",
            defaults: no_defaults,
            fields: vec![f("program", "Executable").req().file().ph("Path or command on PATH"), f("arguments", "Program arguments").args()],
            command_line: |pp| line(p(pp, "program"), parse_args(p(pp, "arguments"))),
            params_from: |c| (!c.args.is_empty() || !c.command.contains(char::is_whitespace)).then(|| params(&[("program", &c.command), ("arguments", &format_args(&c.args))])),
            owns_cwd: false,
            debug_adapter: None,
        },
        RunType {
            id: "compound",
            label: "Compound",
            icon: "compound",
            group: None,
            description: "Run or debug several configurations together",
            defaults: no_defaults,
            fields: vec![],
            command_line: |_| None,
            params_from: |_| Some(Params::new()),
            owns_cwd: false,
            debug_adapter: None,
        },
        // ---------------------------------------------------------- Python
        RunType {
            id: "python",
            label: "Python",
            icon: "python",
            group: None,
            description: "Run a Python script or module",
            defaults: || params(&[("mode", "script"), ("command", system_python())]),
            fields: {
                let mut v = vec![
                    f("mode", "Execute").select(PY_MODES),
                    f("script", "Script path").req().file().ph("main.py").when(|pp| p(pp, "mode") != "module"),
                    f("module", "Module").req().ph("uvicorn").when(|pp| p(pp, "mode") == "module"),
                    f("args", "Arguments").args().ph("Space separated; quote with ' or \""),
                ];
                v.extend(interpreter_fields());
                v
            },
            command_line: |pp| {
                let module = p(pp, "mode") == "module";
                let target = t(pp, if module { "module" } else { "script" });
                let mut a = parse_args(p(pp, "runnerArgs"));
                if !target.is_empty() {
                    if module {
                        a.push("-m".into());
                    }
                    a.push(target.into());
                }
                a.extend(parse_args(p(pp, "args")));
                line(if t(pp, "command").is_empty() { system_python() } else { t(pp, "command") }, a)
            },
            params_from: |c| {
                if c.kind != "python" {
                    return None;
                }
                let at = c.args.iter().position(|a| a == "-m" || a.ends_with(".py") || a.ends_with(".pyw") || command_name(a) == "odoo-bin")?;
                let module = c.args[at] == "-m";
                let target = c.args.get(if module { at + 1 } else { at })?;
                let rest = format_args(&c.args[at + if module { 2 } else { 1 }..]);
                Some(params(&[
                    ("mode", if module { "module" } else { "script" }),
                    (if module { "module" } else { "script" }, target),
                    ("args", &rest),
                    ("command", &c.command),
                    ("runnerArgs", &format_args(&c.args[..at])),
                ]))
            },
            owns_cwd: false,
            debug_adapter: Some("debugpy"),
        },
        RunType {
            id: "pytest",
            label: "pytest",
            icon: "python",
            group: None,
            description: "Run pytest tests",
            defaults: || params(&[("command", "pytest")]),
            fields: vec![
                f("command", "Command").req().ph("pytest").hint("e.g. pytest, uv, poetry, .venv/bin/pytest, python"),
                f("runnerArgs", "Runner arguments").ph("run pytest").hint("e.g. `run pytest` for uv/poetry, `-m pytest` for python; empty calls the command itself"),
                f("target", "Target").ph("tests").hint("Directory, file or test id; empty runs the whole suite"),
                f("options", "pytest options").ph("e.g. -x -q --tb=short"),
            ],
            command_line: |pp| {
                let mut a = parse_args(p(pp, "runnerArgs"));
                a.extend(parse_args(t(pp, "target")));
                a.extend(parse_args(p(pp, "options")));
                line(if t(pp, "command").is_empty() { "pytest" } else { t(pp, "command") }, a)
            },
            params_from: |c| {
                if c.kind != "pytest" {
                    return None;
                }
                let runner = if c.args.first().is_some_and(|a| a == "run") && c.args.get(1).is_some_and(|a| a == "pytest") {
                    2
                } else if let Some(m) = module_at(&c.args, "pytest") {
                    m + 2
                } else if command_name(&c.command) == "pytest" {
                    0
                } else {
                    return None;
                };
                let rest = &c.args[runner..];
                let has_target = rest.first().is_some_and(|a| !a.starts_with('-'));
                Some(params(&[
                    ("command", &c.command),
                    ("runnerArgs", &format_args(&c.args[..runner])),
                    ("target", &if has_target { format_args(&rest[..1]) } else { String::new() }),
                    ("options", &format_args(if has_target { &rest[1..] } else { rest })),
                ]))
            },
            owns_cwd: false,
            debug_adapter: Some("debugpy"),
        },
        RunType {
            id: "unittest",
            label: "Python unittest",
            icon: "python",
            group: None,
            description: "Run Python tests with python -m unittest",
            defaults: || params(&[("command", system_python())]),
            fields: vec![
                f("target", "Target").ph("tests.test_models").hint("Modules, classes or tests (tests.test_models.ModelTests.test_save), a file, or discover -s <folder>; empty discovers every test"),
                f("options", "Options").ph("e.g. -f --locals"),
                f("command", "Command").req().ph(system_python()).hint("e.g. python3, .venv/bin/python, uv, poetry"),
                f("runnerArgs", "Runner arguments").ph("run python"),
            ],
            command_line: |pp| {
                let mut a = parse_args(p(pp, "runnerArgs"));
                a.extend(["-m".to_string(), "unittest".to_string()]);
                a.extend(parse_args(p(pp, "target")));
                a.extend(parse_args(p(pp, "options")));
                line(if t(pp, "command").is_empty() { system_python() } else { t(pp, "command") }, a)
            },
            params_from: |c| {
                if c.kind != "unittest" {
                    return None;
                }
                let at = module_at(&c.args, "unittest")?;
                let rest = &c.args[at + 2..];
                let n = if rest.first().is_some_and(|a| a == "discover") { rest.len() } else { rest.iter().position(|a| a.starts_with('-')).unwrap_or(rest.len()) };
                Some(params(&[("command", &c.command), ("runnerArgs", &format_args(&c.args[..at])), ("target", &format_args(&rest[..n])), ("options", &format_args(&rest[n..]))]))
            },
            owns_cwd: false,
            debug_adapter: Some("debugpy"),
        },
        RunType {
            id: "doctest",
            label: "Python doctest",
            icon: "python",
            group: None,
            description: "Run the examples in Python docstrings",
            defaults: || params(&[("command", system_python())]),
            fields: vec![
                f("target", "Target").req().ph("calc.py").hint("Files, or a class or function in one: calc.py::Stock.take"),
                f("options", "Options").ph("e.g. -o ELLIPSIS -o NORMALIZE_WHITESPACE"),
                f("command", "Command").req().ph(system_python()),
                f("runnerArgs", "Runner arguments").ph("run python"),
            ],
            command_line: |pp| {
                let mut a = parse_args(p(pp, "runnerArgs"));
                a.extend(["-m".to_string(), "doctest".to_string()]);
                a.extend(parse_args(p(pp, "options")));
                a.extend(parse_args(p(pp, "target")));
                line(if t(pp, "command").is_empty() { system_python() } else { t(pp, "command") }, a)
            },
            params_from: |c| {
                if c.kind != "doctest" {
                    return None;
                }
                let at = module_at(&c.args, "doctest")?;
                let rest = &c.args[at + 2..];
                let is_opt = |i: usize| rest[i].starts_with('-') || (i > 0 && rest[i - 1] == "-o");
                let targets: Vec<String> = (0..rest.len()).filter(|&i| !is_opt(i)).map(|i| rest[i].clone()).collect();
                let opts: Vec<String> = (0..rest.len()).filter(|&i| is_opt(i)).map(|i| rest[i].clone()).collect();
                Some(params(&[("command", &c.command), ("runnerArgs", &format_args(&c.args[..at])), ("target", &format_args(&targets)), ("options", &format_args(&opts))]))
            },
            owns_cwd: false,
            debug_adapter: Some("debugpy"),
        },
        RunType {
            id: "django-test",
            label: "Django tests",
            icon: "python",
            group: None,
            description: "Run Django tests with manage.py test",
            defaults: || params(&[("command", system_python())]),
            fields: {
                let mut v = interpreter_fields();
                v.extend([
                    f("target", "Target").ph("polls.tests").hint("Test labels: apps, modules, classes or methods; empty runs every test"),
                    f("settings", "Settings module").ph("mysite.settings_test"),
                    f("options", "Options").ph("e.g. --keepdb --parallel"),
                ]);
                v
            },
            command_line: |pp| {
                let mut a = parse_args(p(pp, "runnerArgs"));
                a.extend(["manage.py".to_string(), "test".to_string()]);
                a.extend(parse_args(p(pp, "target")));
                a.extend(opt(p(pp, "settings"), "--settings"));
                a.extend(parse_args(p(pp, "options")));
                line(if t(pp, "command").is_empty() { system_python() } else { t(pp, "command") }, a)
            },
            params_from: |c| {
                if c.kind != "django-test" {
                    return None;
                }
                let at = c.args.windows(2).position(|w| (w[0] == "manage.py" || w[0].ends_with("/manage.py") || w[0].ends_with("\\manage.py")) && w[1] == "test")?;
                let rest = &c.args[at + 2..];
                let n = rest.iter().position(|a| a.starts_with('-')).unwrap_or(rest.len());
                let mut options = rest[n..].to_vec();
                let mut settings = String::new();
                if options.first().is_some_and(|o| o == "--settings") && options.len() > 1 {
                    settings = options[1].clone();
                    options.drain(..2);
                }
                Some(params(&[("command", &c.command), ("runnerArgs", &format_args(&c.args[..at])), ("target", &format_args(&rest[..n])), ("settings", &settings), ("options", &format_args(&options))]))
            },
            owns_cwd: false,
            debug_adapter: Some("debugpy"),
        },
        RunType {
            id: "flask",
            label: "Flask server",
            icon: "python",
            group: None,
            description: "Run a Flask application with flask run",
            defaults: || params(&[("command", system_python()), ("debug", "true")]),
            fields: {
                let mut v = interpreter_fields();
                v.extend([
                    f("app", "Application").ph("app").hint("FLASK_APP: a module, a file or module:factory(); empty lets Flask find app.py or wsgi.py"),
                    f("debug", "Debug mode").check(),
                    f("host", "Host").ph("127.0.0.1"),
                    f("port", "Port").ph("5000"),
                    f("options", "Additional options").ph("e.g. --cert adhoc --extra-files config.toml"),
                ]);
                v
            },
            command_line: |pp| {
                let mut a = parse_args(p(pp, "runnerArgs"));
                a.extend(["-m", "flask", "run"].map(String::from));
                a.extend(opt(p(pp, "host"), "--host"));
                a.extend(opt(p(pp, "port"), "--port"));
                a.extend(parse_args(p(pp, "options")));
                let mut l = Line { command: if t(pp, "command").is_empty() { system_python() } else { t(pp, "command") }.into(), args: a, ..Default::default() };
                l.set_env = vec![("FLASK_APP", (!t(pp, "app").is_empty()).then(|| t(pp, "app").to_string())), ("FLASK_DEBUG", on(pp, "debug").then(|| "1".to_string()))];
                Some(l)
            },
            params_from: |c| {
                if c.kind != "flask" {
                    return None;
                }
                let at = module_at(&c.args, "flask")?;
                let rest = &c.args[at + 2..];
                if rest.first().is_none_or(|r| r != "run") {
                    return None;
                }
                let (host, port, rest) = take_server_options(&rest[1..], true);
                let debug = c.env.get("FLASK_DEBUG").is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"));
                Some(params(&[
                    ("command", &c.command),
                    ("runnerArgs", &format_args(&c.args[..at])),
                    ("app", c.env.get("FLASK_APP").map(|s| s.as_str()).unwrap_or("")),
                    ("debug", if debug { "true" } else { "" }),
                    ("host", &host),
                    ("port", &port),
                    ("options", &format_args(&rest)),
                ]))
            },
            owns_cwd: false,
            debug_adapter: Some("debugpy"),
        },
        RunType {
            id: "fastapi",
            label: "FastAPI",
            icon: "python",
            group: None,
            description: "Run a FastAPI application with uvicorn",
            defaults: || params(&[("command", system_python()), ("app", "main:app"), ("reload", "true")]),
            fields: {
                let mut v = interpreter_fields();
                v.extend([
                    f("app", "Application").req().ph("main:app").hint("module:attribute of the FastAPI instance"),
                    f("reload", "Reload on code changes").check(),
                    f("host", "Host").ph("127.0.0.1"),
                    f("port", "Port").ph("8000"),
                    f("options", "Additional options").ph("e.g. --reload-dir app --log-level debug"),
                ]);
                v
            },
            command_line: |pp| {
                let mut a = parse_args(p(pp, "runnerArgs"));
                a.extend(["-m", "uvicorn"].map(String::from));
                if !t(pp, "app").is_empty() {
                    a.push(t(pp, "app").into());
                }
                if on(pp, "reload") {
                    a.push("--reload".into());
                }
                a.extend(opt(p(pp, "host"), "--host"));
                a.extend(opt(p(pp, "port"), "--port"));
                a.extend(parse_args(p(pp, "options")));
                line(if t(pp, "command").is_empty() { system_python() } else { t(pp, "command") }, a)
            },
            params_from: |c| {
                if c.kind != "fastapi" {
                    return None;
                }
                let at = module_at(&c.args, "uvicorn")?;
                let rest = &c.args[at + 2..];
                let (app, after) = match rest.first() {
                    Some(a) if !a.starts_with('-') => (a.clone(), &rest[1..]),
                    _ => (String::new(), rest),
                };
                let reload = after.iter().any(|a| a == "--reload");
                let filtered: Vec<String> = after.iter().filter(|a| *a != "--reload").cloned().collect();
                let (host, port, rest) = take_server_options(&filtered, false);
                Some(params(&[
                    ("command", &c.command),
                    ("runnerArgs", &format_args(&c.args[..at])),
                    ("app", &app),
                    ("reload", if reload { "true" } else { "" }),
                    ("host", &host),
                    ("port", &port),
                    ("options", &format_args(&rest)),
                ]))
            },
            owns_cwd: false,
            debug_adapter: Some("debugpy"),
        },
        RunType {
            id: "celery",
            label: "Celery",
            icon: "python",
            group: None,
            description: "Run a Celery worker or send a task to it",
            defaults: || params(&[("mode", "worker"), ("command", system_python())]),
            fields: vec![
                f("mode", "Run").select(CELERY_MODES),
                f("app", "Celery app").ph("proj"),
                f("beat", "Run Beat scheduler").check().when(|pp| p(pp, "mode") != "call"),
                f("module", "Module").ph("proj.tasks").when(|pp| p(pp, "mode") == "call"),
                f("task", "Task").req().ph("add").when(|pp| p(pp, "mode") == "call"),
                f("taskArgs", "Task args").ph("[2, 3]").when(|pp| p(pp, "mode") == "call"),
                f("taskKwargs", "Task kwargs").ph("{\"x\": 1}").when(|pp| p(pp, "mode") == "call"),
                f("options", "Parameters").ph("e.g. --loglevel INFO"),
                f("command", "Command").req().ph(system_python()),
                f("runnerArgs", "Runner arguments").ph("run python"),
            ],
            command_line: |pp| {
                let mut a = parse_args(p(pp, "runnerArgs"));
                a.extend(["-m", "celery"].map(String::from));
                a.extend(opt(p(pp, "app"), "-A"));
                if p(pp, "mode") == "call" {
                    a.push("call".into());
                    let task = t(pp, "task");
                    let module = t(pp, "module");
                    a.push(if module.is_empty() || task.contains('.') { task.to_string() } else { format!("{module}.{task}") });
                    a.extend(opt(p(pp, "taskArgs"), "--args"));
                    a.extend(opt(p(pp, "taskKwargs"), "--kwargs"));
                } else {
                    a.push("worker".into());
                    if on(pp, "beat") {
                        a.push("-B".into());
                    }
                }
                a.extend(parse_args(p(pp, "options")));
                line(if t(pp, "command").is_empty() { system_python() } else { t(pp, "command") }, a)
            },
            params_from: none_from,
            owns_cwd: false,
            debug_adapter: Some("debugpy"),
        },
        // ---------------------------------------------------------- JavaScript
        RunType {
            id: "npm",
            label: "npm",
            icon: "npm",
            group: None,
            description: "Run a package.json script",
            defaults: || params(&[("packageManager", "npm"), ("command", "run")]),
            fields: vec![
                f("packageDir", "package.json directory").dir().ph("Project root"),
                f("command", "Command").select(NPM_COMMANDS),
                f("script", "Script").req().when(|pp| p(pp, "command").is_empty() || p(pp, "command") == "run"),
                f("arguments", "Arguments").args(),
                f("packageManager", "Package manager").select(PACKAGE_MANAGERS),
                f("nodeInterpreter", "Node interpreter").file().ph("Project default"),
            ],
            command_line: |pp| {
                let command = if p(pp, "command").is_empty() { "run" } else { p(pp, "command") };
                let mut a = vec![command.to_string()];
                if command == "run" {
                    a.push(p(pp, "script").to_string());
                }
                a.extend(parse_args(p(pp, "arguments")));
                let manager = if p(pp, "packageManager").is_empty() { "npm" } else { p(pp, "packageManager") };
                let exe = if !p(pp, "executable").is_empty() && command_name(p(pp, "executable")) == manager { p(pp, "executable") } else { manager };
                line_in(exe, a, p(pp, "packageDir"))
            },
            params_from: |c| {
                let name = command_name(&c.command);
                if !["npm", "pnpm", "yarn", "bun"].contains(&name.as_str()) {
                    return None;
                }
                let command = c.args.first()?;
                if !NPM_COMMANDS.iter().any(|(v, _)| v == command) {
                    return None;
                }
                let mut rest = c.args[1..].to_vec();
                let script = if command == "run" && !rest.is_empty() { rest.remove(0) } else { String::new() };
                let exe = if c.command != name { c.command.clone() } else { String::new() };
                Some(params(&[("packageManager", &name), ("command", command), ("script", &script), ("arguments", &format_args(&rest)), ("packageDir", &dir_of(c)), ("executable", &exe)]))
            },
            owns_cwd: true,
            debug_adapter: None,
        },
        RunType {
            id: "node",
            label: "Node.js",
            icon: "javascript",
            group: None,
            description: "Run a JavaScript or TypeScript file with Node.js",
            defaults: no_defaults,
            fields: vec![
                f("interpreter", "Node interpreter").file().ph("Project default").hint("The node executable, or a runner such as tsx"),
                f("nodeOptions", "Node options").ph("e.g. --env-file=.env --max-old-space-size=4096"),
                f("file", "JavaScript file").req().file(),
                f("arguments", "Application arguments").args(),
            ],
            command_line: |pp| {
                let mut a = parse_args(p(pp, "nodeOptions"));
                if !t(pp, "file").is_empty() {
                    a.push(t(pp, "file").into());
                }
                a.extend(parse_args(p(pp, "arguments")));
                line(if t(pp, "interpreter").is_empty() { "node" } else { t(pp, "interpreter") }, a)
            },
            params_from: |c| {
                if c.is_test || !["node", "tsx", "ts-node"].contains(&command_name(&c.command).as_str()) {
                    return None;
                }
                let at = c.args.iter().position(|a| !a.starts_with('-'))?;
                Some(params(&[
                    ("interpreter", if command_name(&c.command) != "node" || c.command != "node" { &c.command } else { "" }),
                    ("nodeOptions", &format_args(&c.args[..at])),
                    ("file", &c.args[at]),
                    ("arguments", &format_args(&c.args[at + 1..])),
                ]))
            },
            owns_cwd: false,
            debug_adapter: Some("js-debug"),
        },
        RunType {
            id: "bun",
            label: "Bun",
            icon: "bun",
            group: None,
            description: "Run a TypeScript or JavaScript file with Bun",
            defaults: || params(&[("packageManager", "bun"), ("command", "run")]),
            fields: vec![
                f("packageDir", "Working directory").dir().ph("Project root"),
                f("command", "Command").select(BUN_COMMANDS),
                f("script", "Script").req().when(|pp| p(pp, "command") != "test"),
                f("arguments", "Arguments").args(),
            ],
            command_line: |pp| {
                let command = if p(pp, "command").is_empty() { "run" } else { p(pp, "command") };
                let mut a = vec![command.to_string()];
                if command == "run" {
                    a.push(p(pp, "script").to_string());
                }
                a.extend(parse_args(p(pp, "arguments")));
                line_in("bun", a, p(pp, "packageDir"))
            },
            params_from: |c| {
                if command_name(&c.command) != "bun" {
                    return None;
                }
                let command = c.args.first()?;
                if command != "run" && command != "test" {
                    return None;
                }
                let mut rest = c.args[1..].to_vec();
                let script = if command == "run" && !rest.is_empty() { rest.remove(0) } else { String::new() };
                Some(params(&[("command", command), ("script", &script), ("arguments", &format_args(&rest)), ("packageDir", &dir_of(c))]))
            },
            owns_cwd: true,
            debug_adapter: None,
        },
        // ---------------------------------------------------------- JVM build tools
        RunType {
            id: "gradle",
            label: "Gradle",
            icon: "gradle",
            group: None,
            description: "Run Gradle tasks",
            defaults: || params(&[("wrapper", "true")]),
            fields: vec![
                f("projectDir", "Gradle project").dir().ph("Project root"),
                f("tasks", "Tasks").req(),
                f("arguments", "Arguments").args(),
                f("wrapper", "Use the Gradle wrapper").check(),
            ],
            command_line: |pp| {
                let mut a = parse_args(p(pp, "tasks"));
                a.extend(parse_args(p(pp, "arguments")));
                let cmd = if on(pp, "wrapper") { if cfg!(windows) { "gradlew.bat".to_string() } else { "./gradlew".to_string() } } else { "gradle".to_string() };
                let cmd = if !p(pp, "executable").is_empty() && command_name(p(pp, "executable")) == command_name(&cmd) { p(pp, "executable").to_string() } else { cmd };
                line_in(cmd, a, p(pp, "projectDir"))
            },
            params_from: |c| {
                let name = command_name(&c.command);
                if name != "gradlew" && name != "gradle" {
                    return None;
                }
                Some(params(&[("executable", &c.command), ("projectDir", &dir_of(c)), ("tasks", &format_args(&c.args)), ("wrapper", if name == "gradlew" { "true" } else { "" })]))
            },
            owns_cwd: true,
            debug_adapter: None,
        },
        RunType {
            id: "maven",
            label: "Maven",
            icon: "maven",
            group: None,
            description: "Run Maven goals",
            defaults: no_defaults,
            fields: vec![
                f("projectDir", "Maven project").dir().ph("Project root"),
                f("tasks", "Goals").req(),
                f("arguments", "Arguments").args(),
                f("wrapper", "Use the Maven wrapper").check(),
            ],
            command_line: |pp| {
                let mut a = parse_args(p(pp, "tasks"));
                a.extend(parse_args(p(pp, "arguments")));
                let cmd = if on(pp, "wrapper") { if cfg!(windows) { "mvnw.cmd".to_string() } else { "./mvnw".to_string() } } else { "mvn".to_string() };
                let cmd = if !p(pp, "executable").is_empty() && command_name(p(pp, "executable")) == command_name(&cmd) { p(pp, "executable").to_string() } else { cmd };
                line_in(cmd, a, p(pp, "projectDir"))
            },
            params_from: |c| {
                let name = command_name(&c.command);
                if name != "mvnw" && name != "mvn" {
                    return None;
                }
                Some(params(&[("executable", &c.command), ("projectDir", &dir_of(c)), ("tasks", &format_args(&c.args)), ("wrapper", if name == "mvnw" { "true" } else { "" })]))
            },
            owns_cwd: true,
            debug_adapter: None,
        },
        RunType {
            id: "jar-application",
            label: "JAR Application",
            icon: "java",
            group: None,
            description: "Run an executable JAR",
            defaults: no_defaults,
            fields: vec![
                f("jar", "Path to JAR").req().file(),
                f("vmOptions", "VM options").ph("e.g. -Xmx512m"),
                f("programArgs", "Program arguments").args(),
                f("jre", "JRE").file().ph("java on PATH"),
            ],
            command_line: |pp| {
                let mut a = parse_args(p(pp, "vmOptions"));
                a.extend(["-jar".to_string(), t(pp, "jar").to_string()]);
                a.extend(parse_args(p(pp, "programArgs")));
                line(if t(pp, "jre").is_empty() { "java" } else { t(pp, "jre") }, a)
            },
            params_from: |c| {
                if command_name(&c.command) != "java" {
                    return None;
                }
                let at = c.args.iter().position(|a| a == "-jar")?;
                Some(params(&[("vmOptions", &format_args(&c.args[..at])), ("jar", c.args.get(at + 1)?), ("programArgs", &format_args(&c.args[at + 2..])), ("jre", if c.command != "java" { &c.command } else { "" })]))
            },
            owns_cwd: false,
            debug_adapter: None,
        },
        // ---------------------------------------------------------- Go
        RunType {
            id: "go",
            label: "Go Build",
            icon: "go",
            group: None,
            description: "Build and run a Go package or file",
            defaults: || params(&[("scope", "package"), ("target", "."), ("runAfterBuild", "true")]),
            fields: vec![
                f("scope", "Run kind").select(GO_SCOPES),
                f("target", "Target").req().ph("."),
                f("runAfterBuild", "Run after build").check(),
                f("toolArgs", "Go tool arguments"),
                f("programArgs", "Program arguments").args(),
            ],
            command_line: |pp| {
                let run = on(pp, "runAfterBuild");
                let mut a = vec![if run { "run" } else { "build" }.to_string()];
                a.extend(parse_args(p(pp, "toolArgs")));
                a.push(if t(pp, "target").is_empty() { ".".into() } else { t(pp, "target").into() });
                if run {
                    a.extend(parse_args(p(pp, "programArgs")));
                }
                line("go", a)
            },
            params_from: |c| {
                if command_name(&c.command) != "go" {
                    return None;
                }
                let op = c.args.first()?;
                if op != "run" && op != "build" {
                    return None;
                }
                let rest = &c.args[1..];
                let at = rest.iter().position(|a| !a.starts_with('-')).unwrap_or(rest.len());
                Some(params(&[
                    ("scope", "package"),
                    ("runAfterBuild", if op == "run" { "true" } else { "" }),
                    ("toolArgs", &format_args(&rest[..at])),
                    ("target", rest.get(at).map(|s| s.as_str()).unwrap_or(".")),
                    ("programArgs", &format_args(rest.get(at + 1..).unwrap_or_default())),
                ]))
            },
            owns_cwd: false,
            debug_adapter: Some("dlv"),
        },
        RunType {
            id: "go-test",
            label: "Go Test",
            icon: "goTest",
            group: None,
            description: "Run Go tests",
            defaults: || params(&[("target", "./...")]),
            fields: vec![f("target", "Target").ph("./..."), f("pattern", "Pattern").ph("^TestName$"), f("toolArgs", "Go tool arguments").ph("e.g. -v -race")],
            command_line: |pp| {
                let mut a = vec!["test".to_string()];
                a.extend(parse_args(p(pp, "toolArgs")));
                a.push(if t(pp, "target").is_empty() { "./...".into() } else { t(pp, "target").into() });
                a.extend(opt(p(pp, "pattern"), "-run"));
                line("go", a)
            },
            params_from: |c| {
                if command_name(&c.command) != "go" || c.args.first().is_none_or(|a| a != "test") {
                    return None;
                }
                let rest = &c.args[1..];
                let at = rest.iter().position(|a| !a.starts_with('-')).unwrap_or(rest.len());
                let tail = rest.get(at + 1..).unwrap_or_default();
                let pattern = if tail.first().is_some_and(|a| a == "-run") { tail.get(1).cloned().unwrap_or_default() } else { String::new() };
                Some(params(&[("toolArgs", &format_args(&rest[..at])), ("target", rest.get(at).map(|s| s.as_str()).unwrap_or("./...")), ("pattern", &pattern)]))
            },
            owns_cwd: false,
            debug_adapter: Some("dlv"),
        },
        // ---------------------------------------------------------- Ruby / PHP / .NET
        RunType {
            id: "ruby",
            label: "Ruby",
            icon: "ruby",
            group: None,
            description: "Run a Ruby script",
            defaults: no_defaults,
            fields: vec![
                f("script", "Ruby script").req().file().ph("e.g. bin/rails or lib/app.rb"),
                f("scriptArgs", "Script arguments").args().ph("e.g. server -p 3000"),
                f("rubyArgs", "Ruby arguments").ph("e.g. -Ilib -w"),
                f("bundler", "Run with Bundler (bundle exec)").check(),
            ],
            command_line: |pp| {
                let mut a = Vec::new();
                let cmd = if on(pp, "bundler") {
                    a.extend(["exec".to_string(), "ruby".to_string()]);
                    "bundle"
                } else {
                    "ruby"
                };
                a.extend(parse_args(p(pp, "rubyArgs")));
                a.extend(parse_args(t(pp, "script")));
                a.extend(parse_args(p(pp, "scriptArgs")));
                line(cmd, a)
            },
            params_from: none_from,
            owns_cwd: false,
            debug_adapter: None,
        },
        RunType {
            id: "rake",
            label: "Rake",
            icon: "ruby",
            group: None,
            description: "Run a Rake task",
            defaults: || params(&[("bundler", "true")]),
            fields: vec![f("task", "Task").ph("default"), f("options", "Rake options").ph("e.g. --trace"), f("bundler", "Run with Bundler (bundle exec)").check()],
            command_line: |pp| {
                let (cmd, mut a) = if on(pp, "bundler") { ("bundle", vec!["exec".to_string(), "rake".to_string()]) } else { ("rake", vec![]) };
                a.extend(parse_args(p(pp, "options")));
                a.extend(parse_args(p(pp, "task")));
                line(cmd, a)
            },
            params_from: none_from,
            owns_cwd: false,
            debug_adapter: None,
        },
        RunType {
            id: "rspec",
            label: "RSpec",
            icon: "ruby",
            group: None,
            description: "Run RSpec examples",
            defaults: || params(&[("bundler", "true")]),
            fields: vec![f("target", "Target").ph("e.g. spec"), f("options", "RSpec options").ph("e.g. --format documentation --fail-fast"), f("bundler", "Run with Bundler (bundle exec)").check()],
            command_line: |pp| {
                let (cmd, mut a) = if on(pp, "bundler") { ("bundle", vec!["exec".to_string(), "rspec".to_string()]) } else { ("rspec", vec![]) };
                a.extend(parse_args(p(pp, "options")));
                a.extend(parse_args(p(pp, "target")));
                line(cmd, a)
            },
            params_from: none_from,
            owns_cwd: false,
            debug_adapter: None,
        },
        RunType {
            id: "phpunit",
            label: "PHPUnit",
            icon: "php",
            group: None,
            description: "Run PHPUnit tests",
            defaults: || params(&[("command", "vendor/bin/phpunit")]),
            fields: vec![
                f("command", "Command").req().ph("vendor/bin/phpunit"),
                f("target", "Target").ph("tests/Unit"),
                f("configuration", "Configuration file").file().ph("phpunit.xml"),
                f("filter", "Test filter").ph("CalculatorTest::testAdd"),
                f("options", "PHPUnit options").ph("e.g. --stop-on-failure --testsuite unit"),
            ],
            command_line: |pp| {
                let mut a = opt(p(pp, "configuration"), "--configuration");
                a.extend(opt(p(pp, "filter"), "--filter"));
                a.extend(parse_args(p(pp, "options")));
                a.extend(parse_args(t(pp, "target")));
                line(if t(pp, "command").is_empty() { "vendor/bin/phpunit" } else { t(pp, "command") }, a)
            },
            params_from: none_from,
            owns_cwd: false,
            debug_adapter: None,
        },
        RunType {
            id: "dotnet",
            label: ".NET Project",
            icon: "csharp",
            group: None,
            description: "Run a .NET project with dotnet run",
            defaults: no_defaults,
            fields: vec![
                f("project", ".NET project").file().ph("The project in the working directory"),
                f("framework", "Target framework").ph("e.g. net8.0"),
                f("launchProfile", "Launch profile").ph("Default"),
                f("programArgs", "Program arguments").args(),
                f("watch", "Run with dotnet watch").check(),
            ],
            command_line: |pp| {
                let mut a = if on(pp, "watch") { vec!["watch".to_string(), "run".to_string()] } else { vec!["run".to_string()] };
                a.extend(opt(p(pp, "project"), "--project"));
                a.extend(opt(p(pp, "framework"), "--framework"));
                a.extend(opt(p(pp, "launchProfile"), "--launch-profile"));
                let pa = parse_args(p(pp, "programArgs"));
                if !pa.is_empty() {
                    a.push("--".into());
                    a.extend(pa);
                }
                line("dotnet", a)
            },
            params_from: none_from,
            owns_cwd: false,
            debug_adapter: None,
        },
        RunType {
            id: "dotnet-test",
            label: "dotnet test",
            icon: "csharp",
            group: None,
            description: "Run .NET tests",
            defaults: no_defaults,
            fields: vec![f("project", "Project or solution").file(), f("filter", "Test filter").ph("FullyQualifiedName~Calculator"), f("options", "Options").ph("e.g. --no-build")],
            command_line: |pp| {
                let mut a = vec!["test".to_string()];
                if !t(pp, "project").is_empty() {
                    a.push(t(pp, "project").into());
                }
                a.extend(opt(p(pp, "filter"), "--filter"));
                a.extend(parse_args(p(pp, "options")));
                line("dotnet", a)
            },
            params_from: none_from,
            owns_cwd: false,
            debug_adapter: None,
        },
        // ---------------------------------------------------------- Docker
        RunType {
            id: "docker-image",
            label: "Docker Image",
            icon: "docker",
            group: Some("Docker"),
            description: "Run a container from an image",
            defaults: || params(&[("detach", "true")]),
            fields: vec![
                f("image", "Image ID or name").req().ph("e.g. postgres:16"),
                f("containerName", "Container name").ph("Derived from the image"),
                f("ports", "Bind ports").ph("8080:80, 5005:5005"),
                f("volumes", "Bind mounts").ph("./data:/data; cache:/root/.cache"),
                f("containerEnv", "Container environment").ph("KEY=value; OTHER=value"),
                f("runOptions", "Run options").ph("e.g. --rm --network host"),
                f("pull", "Pull the image before running").check(),
                f("command", "Command").ph("The image's default"),
            ],
            command_line: |pp| {
                let mut a = vec!["run".to_string()];
                if on(pp, "pull") {
                    a.extend(["--pull".to_string(), "always".to_string()]);
                }
                a.extend(opt(p(pp, "containerName"), "--name"));
                for port in p(pp, "ports").split([',', ';']).map(str::trim).filter(|s| !s.is_empty()) {
                    a.extend(["-p".to_string(), port.to_string()]);
                }
                for v in p(pp, "volumes").split(';').map(str::trim).filter(|s| !s.is_empty()) {
                    a.extend(["-v".to_string(), v.to_string()]);
                }
                for e in p(pp, "containerEnv").split(';').map(str::trim).filter(|s| !s.is_empty()) {
                    a.extend(["-e".to_string(), e.to_string()]);
                }
                a.extend(parse_args(p(pp, "runOptions")));
                a.push(t(pp, "image").into());
                a.extend(parse_args(p(pp, "command")));
                line("docker", a)
            },
            params_from: none_from,
            owns_cwd: false,
            debug_adapter: None,
        },
        RunType {
            id: "dockerfile",
            label: "Dockerfile",
            icon: "docker",
            group: Some("Docker"),
            description: "Build an image from a Dockerfile",
            defaults: || params(&[("dockerfile", "Dockerfile")]),
            fields: vec![
                f("dockerfile", "Dockerfile").req().file().ph("Relative to the project root"),
                f("context", "Context folder").dir().ph("The Dockerfile's folder"),
                f("tag", "Image tag").ph("Derived from the context folder"),
                f("target", "Build stage").ph("The last stage"),
                f("buildArgs", "Build args").ph("KEY=value; OTHER=value"),
                f("buildOptions", "Build options").ph("e.g. --no-cache --platform linux/amd64"),
            ],
            command_line: |pp| {
                let mut a = vec!["build".to_string(), "-f".to_string(), t(pp, "dockerfile").to_string()];
                a.extend(opt(p(pp, "tag"), "-t"));
                a.extend(opt(p(pp, "target"), "--target"));
                for b in p(pp, "buildArgs").split(';').map(str::trim).filter(|s| !s.is_empty()) {
                    a.extend(["--build-arg".to_string(), b.to_string()]);
                }
                a.extend(parse_args(p(pp, "buildOptions")));
                let ctx = t(pp, "context");
                let ctx = if !ctx.is_empty() {
                    ctx.to_string()
                } else {
                    let d = t(pp, "dockerfile");
                    d.rfind(['/', '\\']).map(|i| d[..i].to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| ".".into())
                };
                a.push(ctx);
                line("docker", a)
            },
            params_from: none_from,
            owns_cwd: false,
            debug_adapter: None,
        },
        RunType {
            id: "docker-compose",
            label: "Docker Compose",
            icon: "docker",
            group: Some("Docker"),
            description: "Start services with docker compose up",
            defaults: || params(&[("files", "docker-compose.yml")]),
            fields: vec![
                f("files", "Compose files").req().ph("docker-compose.yml; docker-compose.override.yml"),
                f("services", "Services").ph("All services"),
                f("project", "Project name").ph("The folder name"),
                f("build", "Build images before starting (--build)").check(),
                f("upOptions", "Up options").ph("e.g. --force-recreate --remove-orphans"),
            ],
            command_line: |pp| {
                let mut a = vec!["compose".to_string()];
                for file in p(pp, "files").split(';').map(str::trim).filter(|s| !s.is_empty()) {
                    a.extend(["-f".to_string(), file.to_string()]);
                }
                a.extend(opt(p(pp, "project"), "-p"));
                a.push("up".into());
                if on(pp, "build") {
                    a.push("--build".into());
                }
                a.extend(parse_args(p(pp, "upOptions")));
                a.extend(parse_args(p(pp, "services")));
                line("docker", a)
            },
            params_from: none_from,
            owns_cwd: false,
            debug_adapter: None,
        },
    ];
    v.extend(more::types());
    #[cfg(target_os = "macos")]
    v.push(RunType {
        id: "swiftpm",
        label: "Swift Package",
        icon: "swift",
        group: None,
        description: "Build and run an executable Swift package product",
        defaults: no_defaults,
        fields: vec![
            f("product", "Executable product").req(),
            f("packageDir", "Package directory").dir().ph("Working directory"),
            f("arguments", "Program arguments").args(),
        ],
        command_line: |pp| {
            let mut args = vec!["run".into(), "--".into(), t(pp, "product").into()];
            args.extend(parse_args(p(pp, "arguments")));
            let dir = t(pp, "packageDir");
            if dir.is_empty() { line("swift", args) } else { line_in("swift", args, dir) }
        },
        params_from: |c| {
            if c.args.first().is_none_or(|arg| arg != "run") {
                return None;
            }
            let at = if c.args.get(1).is_some_and(|arg| matches!(arg.as_str(), "--" | "--skip-build")) { 2 } else { 1 };
            Some(params(&[
                ("product", c.args.get(at)?),
                ("packageDir", &dir_of(c)),
                ("arguments", &format_args(&c.args[at + 1..])),
            ]))
        },
        owns_cwd: true,
        debug_adapter: Some("lldb-dap"),
    });
    v
}

// ------------------------------------------------------------ labels / icons

/// The label of a configuration kind, including kinds detection makes that have no form.
pub fn kind_label(kind: &str) -> String {
    if let Some(t) = by_id(kind) {
        return t.label.into();
    }
    let s = match kind {
        "deno" => "Deno",
        "cargo" => "Cargo",
        "composer" => "Composer",
        "make" => "Make",
        "cmake" => "CMake",
        "just" => "Just",
        "sbt" => "sbt Task",
        "application" => "Application",
        "spring-boot" => "Spring Boot",
        "java-file" => "Java Single File",
        "rustc" => "Rust Single File",
        "kotlinc" => "Kotlin Single File",
        "cc" => "C/C++ Single File",
        "native" => "Native Executable",
        "cmake-application" => "CMake Application",
        "php" => "PHP",
        "perl" => "Perl",
        "lua" => "Lua",
        "r" => "R",
        "swift" => "Swift",
        "dart" => "Dart",
        "elixir" => "Elixir",
        "scala-cli" => "Scala CLI",
        "kotlin" => "Kotlin Script",
        "zig" => "Zig",
        "tomcat" => "Tomcat Server",
        "" => "Other",
        k => {
            let mut c = k.chars();
            return c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
        }
    };
    s.into()
}

/// Icon name (see `win::runconfigs::icon_of`) of a configuration.
pub fn kind_icon(kind: &str, is_test: bool) -> &'static str {
    if is_test && !matches!(kind, "pytest" | "unittest" | "doctest" | "django-test") {
        return "test";
    }
    match kind {
        "compound" => "compound",
        "program" | "jar-application" | "native" => "binary",
        "spring-boot" => "springBoot",
        "tomcat" => "tomcat",
        "npm" => "npm",
        "bun" => "bun",
        "deno" => "typescript",
        "cargo" | "rustc" => "rust",
        "gradle" => "gradle",
        "maven" => "maven",
        "dotnet" | "dotnet-test" => "csharp",
        "go" => "go",
        "go-test" => "goTest",
        "node" => "javascript",
        "application" | "java-file" => "java",
        "cc" | "cmake-application" | "cmake" => "cpp",
        "make" | "just" => "makefile",
        "shell" => "shell",
        "ruby" | "rake" | "rspec" => "ruby",
        "php" | "phpunit" | "composer" => "php",
        "lua" => "lua",
        "r" => "r",
        "swift" => "swift",
        "dart" => "dart",
        "elixir" => "elixir",
        "kotlinc" | "kotlin" => "kotlin",
        "zig" => "zig",
        "python" | "pytest" | "unittest" | "doctest" | "django-test" | "flask" | "fastapi" | "celery" => "python",
        "docker-image" | "dockerfile" | "docker-compose" => "docker",
        "junit" => "test",
        k => by_id(k).map(|t| t.icon).unwrap_or("terminal"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(kind: &str, command: &str, args: &[&str]) -> RunConfig {
        RunConfig {
            id: "x".into(),
            name: "x".into(),
            kind: kind.into(),
            command: command.into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            cwd: None,
            env: Default::default(),
            detected: false,
            is_test: false,
            debug_adapter: None,
            allow_parallel: false,
            extras: Default::default(),
        }
    }

    #[test]
    fn tokenizes_like_the_workbench() {
        assert_eq!(tokenize(r#"-c odoo.conf -u "my module" -d db"#, true), vec!["-c", "odoo.conf", "-u", "my module", "-d", "db"]);
        assert_eq!(tokenize(r"C:\odoo\odoo-bin --x", true), vec![r"C:\odoo\odoo-bin", "--x"]);
        assert_eq!(tokenize(r"a\ b", false), vec!["a b"]);
        assert_eq!(tokenize(r#"--name="" x"#, true), vec!["--name=", "x"]);
        assert_eq!(format_args(&["a b".into(), "c".into(), "".into()]), "\"a b\" c \"\"");
        assert_eq!(command_name(r"C:\venv\Scripts\pytest.exe"), "pytest");
    }

    #[test]
    fn every_type_round_trips_its_defaults() {
        for t in all() {
            let d = (t.defaults)();
            if t.id == "compound" || debug_only(t.id) || t.id == "xcode" {
                assert!((t.command_line)(&d).is_none(), "{}", t.id);
                continue;
            }
            let l = (t.command_line)(&d).unwrap_or_else(|| panic!("{} has no command line", t.id));
            assert!(!l.command.is_empty() || t.id == "shell" || t.id == "program" || t.id == "jar-application" || t.id == "ruby" || t.id == "unreal", "{}", t.id);
        }
        let ids: std::collections::BTreeSet<_> = all().iter().map(|t| t.id).collect();
        assert_eq!(ids.len(), all().len(), "duplicate type ids");
    }

    #[test]
    fn python_script_and_module() {
        let t = by_id("python").unwrap();
        let mut pp = (t.defaults)();
        pp.insert("script".into(), "odoo-bin".into());
        pp.insert("args".into(), "-c odoo.conf -u sale -d db".into());
        let l = (t.command_line)(&pp).unwrap();
        assert_eq!(l.command, system_python());
        assert_eq!(l.args, vec!["odoo-bin", "-c", "odoo.conf", "-u", "sale", "-d", "db"]);
        let back = (t.params_from)(&cfg("python", &l.command, &l.args.iter().map(|s| s.as_str()).collect::<Vec<_>>())).unwrap();
        assert_eq!(back.get("script").unwrap(), "odoo-bin");
        assert_eq!(back.get("args").unwrap(), "-c odoo.conf -u sale -d db");
        pp.insert("mode".into(), "module".into());
        pp.insert("module".into(), "uvicorn".into());
        pp.insert("args".into(), "main:app".into());
        assert_eq!((t.command_line)(&pp).unwrap().args, vec!["-m", "uvicorn", "main:app"]);
    }

    #[test]
    fn interpreter_choice_follows_the_command() {
        let mut pp = Params::new();
        pp.insert("command".into(), "python".into());
        assert_eq!(interpreter_choice(&pp), "");
        let venv = if cfg!(windows) { r"C:\p\.venv\Scripts\python.exe" } else { "/p/.venv/bin/python" };
        pp = choose_interpreter(venv, &pp);
        assert_eq!(interpreter_choice(&pp), venv);
        assert_eq!(pp.get("command").unwrap(), venv);
        pp = choose_interpreter(CUSTOM_INTERPRETER, &pp);
        assert_eq!(interpreter_choice(&pp), CUSTOM_INTERPRETER);
        pp.insert("command".into(), "uv".into());
        pp.remove("interpreter");
        assert_eq!(interpreter_choice(&pp), CUSTOM_INTERPRETER);
    }

    #[test]
    fn pytest_npm_gradle_parse_detected_lines() {
        let pt = (by_id("pytest").unwrap().params_from)(&cfg("pytest", "python", &["-m", "pytest", "tests", "-x"])).unwrap();
        assert_eq!((pt.get("runnerArgs").unwrap().as_str(), pt.get("target").unwrap().as_str(), pt.get("options").unwrap().as_str()), ("-m pytest", "tests", "-x"));
        let np = (by_id("npm").unwrap().params_from)(&cfg("npm", "pnpm", &["run", "dev", "--port", "3000"])).unwrap();
        assert_eq!(np.get("packageManager").unwrap(), "pnpm");
        assert_eq!(np.get("script").unwrap(), "dev");
        let l = (by_id("npm").unwrap().command_line)(&np).unwrap();
        assert_eq!(l.command, "pnpm");
        assert_eq!(l.args, vec!["run", "dev", "--port", "3000"]);
        let gr = (by_id("gradle").unwrap().params_from)(&cfg("gradle", "./gradlew", &["build"])).unwrap();
        assert_eq!(gr.get("wrapper").unwrap(), "true");
    }

    #[test]
    fn flask_sets_its_environment() {
        let t = by_id("flask").unwrap();
        let mut pp = (t.defaults)();
        pp.insert("app".into(), "hello".into());
        pp.insert("port".into(), "5001".into());
        let l = (t.command_line)(&pp).unwrap();
        assert_eq!(l.args, vec!["-m", "flask", "run", "--port", "5001"]);
        assert!(l.set_env.contains(&("FLASK_APP", Some("hello".into()))));
        assert!(l.set_env.contains(&("FLASK_DEBUG", Some("1".into()))));
    }
}
