//! Language Server Protocol client: completion, hover, go to definition, find usages
//! and diagnostics. The servers are the ones the original configures in
//! `languages/*.toml` (basedpyright first for Python), found in the project's
//! virtualenv or on PATH.

use super::run::Notify;
use super::wire::Wire;
use ropey::Rope;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

// ------------------------------------------------------------------ servers

pub struct ServerSpec {
    pub name: &'static str,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub init_options: Value,
    pub settings: Value,
}

/// The LSP language id of a file, or `None` when no server handles it.
pub fn language_id(path: &Path) -> Option<&'static str> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    Some(match ext.as_str() {
        "py" | "pyi" | "pyw" => "python",
        _ if name == "odoo-bin" => "python",
        "rs" => "rust",
        "go" => "go",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => "cpp",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "typescriptreact",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "javascriptreact",
        "xml" | "xsd" | "xsl" | "xslt" | "svg" => "xml",
        "php" => "php",
        "css" => "css",
        "scss" => "scss",
        "less" => "less",
        "html" | "htm" => "html",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "vue" => "vue",
        "sh" | "bash" => "shellscript",
        "lua" => "lua",
        "toml" => "toml",
        "rb" => "ruby",
        _ if name == "Dockerfile" => "dockerfile",
        _ => return None,
    })
}

struct Candidate {
    /// Also its name in the managed tools registry (`ide-tools`).
    name: &'static str,
    command: &'static str,
    args: &'static [&'static str],
}

const fn cand(name: &'static str, command: &'static str, args: &'static [&'static str]) -> Candidate {
    Candidate { name, command, args }
}

fn candidates(lang: &str) -> &'static [Candidate] {
    const STDIO: &[&str] = &["--stdio"];
    // `ty` comes after the servers a user may have picked themselves, but is the one Osiris
    // installs: on a 17.0 Odoo tree it answers in 65 ms with 270 MB, basedpyright 1.5 s / 580 MB.
    const PY: &[Candidate] = &[
        cand("basedpyright", "basedpyright-langserver", STDIO),
        cand("pyright", "pyright-langserver", STDIO),
        cand("ty", "ty", &["server"]),
        cand("pylsp", "pylsp", &[]),
        cand("jedi", "jedi-language-server", &[]),
    ];
    const RS: &[Candidate] = &[cand("rust-analyzer", "rust-analyzer", &[])];
    const GO: &[Candidate] = &[cand("gopls", "gopls", &[])];
    const C: &[Candidate] = &[cand("clangd", "clangd", &["--background-index", "--header-insertion=never"])];
    const TS: &[Candidate] = &[cand("vtsls", "vtsls", STDIO), cand("typescript-language-server", "typescript-language-server", STDIO)];
    match lang {
        "python" => PY,
        "rust" => RS,
        "go" => GO,
        "c" | "cpp" => C,
        "typescript" | "typescriptreact" | "javascript" | "javascriptreact" => TS,
        "xml" => const { &[cand("lemminx", "lemminx", &[])] },
        "php" => const { &[cand("intelephense", "intelephense", STDIO), cand("phpactor", "phpactor", &["language-server"])] },
        "css" | "scss" | "less" => const { &[cand("vscode-css-language-server", "vscode-css-language-server", STDIO)] },
        "html" => const { &[cand("vscode-html-language-server", "vscode-html-language-server", STDIO)] },
        "json" => const { &[cand("vscode-json-language-server", "vscode-json-language-server", STDIO)] },
        "yaml" => const { &[cand("yaml-language-server", "yaml-language-server", STDIO)] },
        "vue" => const { &[cand("vue-language-server", "vue-language-server", STDIO)] },
        "shellscript" => const { &[cand("bash-language-server", "bash-language-server", &["start"])] },
        "lua" => const { &[cand("lua-language-server", "lua-language-server", &[])] },
        "toml" => const { &[cand("taplo", "taplo", &["lsp", "stdio"])] },
        "ruby" => const { &[cand("ruby-lsp", "ruby-lsp", &[])] },
        "dockerfile" => const { &[cand("dockerfile-language-server", "docker-langserver", STDIO)] },
        _ => &[],
    }
}

/// (tool, executable) of the servers for `lang`, in the order they are tried.
pub fn servers(lang: &str) -> Vec<(&'static str, &'static str)> {
    candidates(lang).iter().map(|c| (c.name, c.command)).collect()
}

/// The server Osiris offers to install for `lang`: (tool name, what to call it).
pub fn installable(lang: &str) -> Option<(&'static str, &'static str)> {
    Some(match lang {
        "python" => ("ty", "Python"),
        "rust" => ("rust-analyzer", "Rust"),
        "go" => ("gopls", "Go"),
        "c" | "cpp" => ("clangd", "C/C++"),
        "typescript" | "typescriptreact" | "javascript" | "javascriptreact" => ("vtsls", "JavaScript and TypeScript"),
        "xml" => ("lemminx", "XML"),
        "php" => ("intelephense", "PHP"),
        "css" | "scss" | "less" => ("vscode-css-language-server", "CSS"),
        "html" => ("vscode-html-language-server", "HTML"),
        "json" => ("vscode-json-language-server", "JSON"),
        "yaml" => ("yaml-language-server", "YAML"),
        "shellscript" => ("bash-language-server", "Shell"),
        "lua" => ("lua-language-server", "Lua"),
        "toml" => ("taplo", "TOML"),
        "ruby" => ("ruby-lsp", "Ruby"),
        "dockerfile" => ("dockerfile-language-server", "Dockerfile"),
        _ => return None,
    })
}

/// Directories holding the `odoo` package of a source checkout in or next to the project's own
/// modules (`odoo17/odoo/odoo/__init__.py`): without them `fields.` and `self.env` stay unknown.
pub fn odoo_paths(project: &Path) -> Vec<PathBuf> {
    let checkout = |d: &Path| d.join("odoo").join("__init__.py").is_file() && (d.join("odoo-bin").is_file() || d.join("odoo").join("addons").is_dir());
    if checkout(project) {
        return Vec::new(); // The project root is an import root already.
    }
    let mut found: Vec<PathBuf> = std::fs::read_dir(project).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| checkout(p)).collect();
    if found.is_empty() && let Some(parent) = project.parent() {
        found = std::iter::once(parent.to_path_buf()).chain(std::fs::read_dir(parent).into_iter().flatten().flatten().map(|e| e.path())).filter(|p| checkout(p)).collect();
    }
    // One version only: `odoo` before `odoo15`.
    found.sort_by_key(|p| p.file_name().map(|n| n.len()));
    found.truncate(1);
    found
}

/// A folder of Odoo modules, a single module, or an Odoo checkout.
pub fn odoo_project(project: &Path) -> bool {
    let module = |d: &Path| d.join("__manifest__.py").is_file();
    project.join("odoo-bin").is_file()
        || module(project)
        || std::fs::read_dir(project).into_iter().flatten().flatten().any(|e| module(&e.path()))
        || !odoo_paths(project).is_empty()
}

/// Finds an executable: the project's virtualenv first (as the original does for
/// Python tools), then PATH with PATHEXT.
pub fn which(project: &Path, command: &str) -> Option<PathBuf> {
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT".into()).split(';').map(|e| e.to_ascii_lowercase()).collect()
    } else {
        vec![String::new()]
    };
    let mut dirs: Vec<PathBuf> = Vec::new();
    let selected = match command {
        "rust-analyzer" => super::run::sdk_path(project, "cargo"),
        "gopls" => super::run::sdk_path(project, "go"),
        "typescript-language-server" | "vtsls" => super::run::sdk_path(project, "node"),
        "basedpyright-langserver" | "pyright-langserver" | "ty" | "pylsp" | "jedi-language-server" =>
            Some(super::run::python_for(project)),
        _ => None,
    };
    if let Some(dir) = selected.as_deref().and_then(Path::parent).filter(|p| p.is_absolute()) {
        dirs.push(dir.to_owned());
    }
    for venv in [".venv", "venv", "env", ".env"] {
        dirs.push(project.join(venv).join(if cfg!(windows) { "Scripts" } else { "bin" }));
    }
    dirs.extend(ide_tools::tools_bin_dirs(&super::adapters::data_root()));
    if let Some(p) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&p));
    }
    for d in dirs {
        for e in &exts {
            let f = d.join(format!("{command}{e}"));
            if f.is_file() {
                return Some(f);
            }
        }
    }
    None
}

/// The server for `lang`, or the install hint of the preferred one.
pub fn find_server(lang: &str, project: &Path) -> Result<ServerSpec, String> {
    let list = candidates(lang);
    for c in list {
        // Off in Settings, or being replaced right now.
        if !super::servers::enabled(c.name) || super::servers::busy(c.name) {
            continue;
        }
        if let Some(program) = super::servers::custom(c.name).or_else(|| which(project, c.command)) {
            let (init_options, settings) = match c.name {
                "basedpyright" | "pyright" => {
                    let analysis = json!({ "typeCheckingMode": "standard", "autoSearchPaths": true, "diagnosticMode": "openFilesOnly", "extraPaths": odoo_paths(project) });
                    (
                        json!({}),
                        json!({
                            "python": { "pythonPath": which_python(&super::run::python_for(project)), "analysis": analysis },
                            "basedpyright": { "analysis": analysis },
                            "python.analysis": analysis
                        }),
                    )
                }
                "ty" => {
                    let mut env = json!({ "extra-paths": odoo_paths(project) });
                    let python = super::run::python_for(project);
                    if python.is_absolute() {
                        env["python"] = json!(python);
                    }
                    let mut config = json!({ "environment": env });
                    if odoo_project(project) {
                        // `_inherit` adds methods and fields at run time (`self.with_delay()`): on a
                        // real 40-module project half of all reported errors were this one, all wrong.
                        config["rules"] = json!({ "missing-attribute": "ignore" });
                    }
                    let options = json!({ "configuration": config, "completions": { "autoImport": true } });
                    (options.clone(), json!({ "ty": options }))
                }
                "vscode-css-language-server" | "vscode-html-language-server" | "vscode-json-language-server" => (json!({ "provideFormatter": true }), json!({})),
                "vtsls" => {
                    let types = crate::state::options().editor.inlay.js_ts_types;
                    let hints = json!({ "inlayHints": { "parameterNames": { "enabled": "all", "suppressWhenArgumentMatchesName": true }, "variableTypes": { "enabled": types, "suppressWhenTypeMatchesName": true }, "propertyDeclarationTypes": { "enabled": types }, "enumMemberValues": { "enabled": true } } });
                    let all = json!({ "typescript": hints, "javascript": hints });
                    (all.clone(), all)
                }
                "typescript-language-server" => {
                    let types = crate::state::options().editor.inlay.js_ts_types;
                    let hints = json!({ "includeInlayParameterNameHints": "all", "includeInlayParameterNameHintsWhenArgumentMatchesName": false, "includeInlayVariableTypeHints": types, "includeInlayVariableTypeHintsWhenTypeMatchesName": false, "includeInlayPropertyDeclarationTypeHints": types, "includeInlayEnumMemberValueHints": true });
                    (json!({ "preferences": hints }), json!({ "typescript": { "inlayHints": hints }, "javascript": { "inlayHints": hints } }))
                }
                "gopls" => (json!({ "hints": { "constantValues": true } }), json!({})),
                _ => (json!({}), json!({})),
            };
            return Ok(ServerSpec { name: c.name, program, args: c.args.iter().map(|s| s.to_string()).collect(), init_options, settings });
        }
    }
    Err(format!("No language server for {lang}"))
}

fn which_python(p: &Path) -> String {
    if p.is_absolute() {
        return p.to_string_lossy().into_owned();
    }
    which(Path::new("."), &p.to_string_lossy()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().into_owned())
}

// --------------------------------------------------------------- positions

/// Char offset → LSP position (line, UTF-16 column).
pub fn to_lsp(rope: &Rope, pos: usize) -> (u32, u32) {
    let pos = pos.min(rope.len_chars());
    let line = rope.char_to_line(pos);
    let ls = rope.line_to_char(line);
    let col = rope.char_to_utf16_cu(pos) - rope.char_to_utf16_cu(ls);
    (line as u32, col as u32)
}

/// LSP position → char offset, clamped into the line.
pub fn from_lsp(rope: &Rope, line: u32, col16: u32) -> usize {
    let lines = rope.len_lines();
    if line as usize >= lines {
        return rope.len_chars();
    }
    let ls = rope.line_to_char(line as usize);
    let le = if line as usize + 1 < lines { rope.line_to_char(line as usize + 1).saturating_sub(1) } else { rope.len_chars() };
    let base16 = rope.char_to_utf16_cu(ls);
    let end16 = rope.char_to_utf16_cu(le);
    rope.utf16_cu_to_char((base16 + col16 as usize).min(end16))
}

pub fn path_to_uri(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let mut out = String::from(if s.starts_with('/') { "file://" } else { "file:///" });
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' | b':' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"), 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    let mut s = String::from_utf8_lossy(&out).into_owned();
    if cfg!(windows) {
        // "/c:/x" → "C:\x"
        if s.len() >= 3 && s.as_bytes()[0] == b'/' && s.as_bytes()[2] == b':' {
            s.remove(0);
        }
        if s.len() >= 2 && s.as_bytes()[1] == b':' {
            let d = s[..1].to_ascii_uppercase();
            s.replace_range(..1, &d);
        }
        s = s.replace('/', "\\");
    }
    Some(PathBuf::from(s))
}

// ------------------------------------------------------------------- types

#[derive(Clone, Debug)]
pub struct Diag {
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub end_col: u32,
    /// 1 error, 2 warning, 3 information, 4 hint.
    pub severity: u8,
    pub message: String,
    pub source: String,
    /// The diagnostic as sent: servers match quick fixes on its `code` and `data`.
    pub raw: Value,
}

impl Diag {
    /// "ruff(F401)", as shown under the message.
    pub fn origin(&self) -> String {
        let code = match &self.raw["code"] {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        match (self.source.is_empty(), code.is_empty()) {
            (_, true) => self.source.clone(),
            (true, false) => code,
            _ => format!("{}({code})", self.source),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Loc {
    pub path: PathBuf,
    pub line: u32,
    pub col: u32,
    pub end_col: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Completion {
    pub label: String,
    /// LSP CompletionItemKind.
    pub kind: u8,
    /// Shown right after the name: `(self, vals)`.
    pub params: String,
    /// The right-hand column: a type or the module an auto-import comes from.
    pub detail: String,
    /// Text to insert; an LSP snippet when `snippet`.
    pub insert: String,
    pub snippet: bool,
    pub filter: String,
    pub sort: String,
    /// Start of the range the server wants replaced (line, UTF-16 col).
    pub edit_start: Option<(u32, u32)>,
    /// Edits elsewhere in the file: the `import` line of an auto-import.
    pub additional: Vec<TextEdit>,
    /// Markdown for the documentation panel.
    pub doc: String,
    pub deprecated: bool,
    pub preselect: bool,
    /// The item as sent, for `completionItem/resolve`; `Null` once resolved.
    pub raw: Value,
    /// A live (`live:id`) or postfix (`postfix:id`) template instead of text.
    pub template: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LocKind {
    Definition,
    References,
    /// Find Usages: the answer goes to the search holding this token.
    Usages(u64),
}

/// A `textDocument/documentSymbol` entry (flat SymbolInformation results have no children).
#[derive(Clone, Debug, PartialEq)]
pub struct Symbol {
    pub name: String,
    pub detail: String,
    /// LSP SymbolKind (5 class, 6 method, 12 function, 13 variable…).
    pub kind: u8,
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub children: Vec<Symbol>,
}

/// A call hierarchy item; for incoming calls `call` is the first call site in the caller.
#[derive(Clone, Debug)]
pub struct CallItem {
    pub name: String,
    pub detail: String,
    pub kind: u8,
    pub path: PathBuf,
    pub line: u32,
    pub col: u32,
    pub call: Option<(u32, u32)>,
    pub calls: usize,
    /// The item as the server sent it (sent back for `callHierarchy/incomingCalls`).
    pub raw: Value,
}

#[derive(Debug)]
pub enum Event {
    /// `textDocument/documentHighlight`: ranges as (line, UTF-16 column) and whether each is a write.
    /// How many references the declaration on `line` has; `None` when the request failed.
    Count { path: PathBuf, version: u64, line: u32, n: Option<usize> },
    /// Inlay hints of part of a file; `None` when the request failed.
    Inlays { path: PathBuf, version: u64, items: Option<Vec<crate::win::inlays::Raw>> },
    /// Hints given before may have changed.
    InlayRefresh,
    Highlights { path: PathBuf, version: u64, items: Vec<([(u32, u32); 2], bool)> },
    Workspace(String,Vec<(String,PathBuf,usize,bool)>),
    Diagnostics { path: PathBuf, items: Vec<Diag> },
    Completion { path: PathBuf, items: Vec<Completion>, incomplete: bool },
    /// Completions in a copy of a file: [`Lsp::snapshot_completion`].
    Snapshot(u64, Vec<Completion>),
    /// `completionItem/resolve` of the item labelled `label`.
    Resolved { label: String, item: Box<Completion> },
    /// Hover as Markdown; empty when the server has nothing to say.
    Hover { path: PathBuf, pos: usize, md: String },
    /// Quick fixes for the problem under the mouse.
    HoverActions { path: PathBuf, pos: usize, items: Vec<CodeAction> },
    Locations { kind: LocKind, items: Vec<Loc> },
    /// Outline of a document (Structure tool window).
    Symbols { path: PathBuf, items: Vec<Symbol> },
    /// Hover requested by the Documentation tool window (empty when there's nothing).
    HoverDoc { path: PathBuf, pos: usize, lines: Vec<(bool, String)> },
    /// Call hierarchy: `token` 0 answers `prepareCallHierarchy`, others `incomingCalls` of that node.
    CallItems { token: u64, items: Vec<CallItem> },
    /// A tool-window request failed (`what` is the LSP method).
    NavError { what: &'static str, token: u64, message: String },
    /// A WorkspaceEdit to apply (rename, formatting, server `workspace/applyEdit`).
    Edits { label: String, files: Vec<FileEdits> },
    /// Edits of one file for a step of Actions on Save or Reformat Code.
    Step { id: u64, edits: Result<Vec<TextEdit>, String> },
    /// Quick fixes and refactorings offered at a position (Alt+Enter).
    CodeActions(Vec<CodeAction>),
    /// Whether there are any, for the bulb.
    Bulb { path: PathBuf, version: u64, pos: usize, items: Vec<CodeAction> },
    /// Parameter info at a position; `None` when the caret is not inside a call.
    Signature { path: PathBuf, sig: Option<Signature> },
    Message(String),
    Progress(Option<String>),
    Exited(String),
}

/// Name prefix of the copies [`Lsp::snapshot_completion`] shows to a server.
const SNAPSHOT: &str = ".osiris-completion-";

enum Req {
    Workspace(String),
    Initialize,
    Completion { path: PathBuf },
    Snapshot(u64, PathBuf),
    Resolve(String),
    HoverActions { path: PathBuf, pos: usize },
    Hover { path: PathBuf, pos: usize },
    Locations(LocKind),
    Subtypes,
    Symbols { path: PathBuf },
    HoverDoc { path: PathBuf, pos: usize },
    Calls { token: u64, prepare: bool },
    Edits { label: String },
    /// A step of `win::on_save`; `filter` is empty for formatting.
    Step { id: u64, path: PathBuf, filter: &'static str },
    CodeActions(&'static str),
    Bulb { path: PathBuf, version: u64, pos: usize },
    Signature { path: PathBuf },
    Highlights { path: PathBuf, version: u64 },
    Count { path: PathBuf, version: u64, line: u32 },
    Inlays { path: PathBuf, version: u64 },
    Ignore,
}

#[derive(Clone, Debug)]
#[derive(Default)]
pub struct CodeAction {
    pub title: String,
    /// `quickfix`, `refactor.extract`, `source.organizeImports`…, or empty.
    pub kind: String,
    pub preferred: bool,
    pub edits: Vec<FileEdits>,
    /// `Command` to run with `workspace/executeCommand` (after the edits, if both are set).
    pub command: Option<Value>,
}

fn action_filter(id:&str)->(&'static str,&'static [&'static str]){
    match id{
        "refactor.extractVariable"=>("refactor.extract",&["variable","local","let binding"]),
        "refactor.extractConstant"=>("refactor.extract",&["constant","const "]),
        "refactor.extractField"=>("refactor.extract",&["field","attribute"]),
        "refactor.extractMethod"=>("refactor.extract",&["method","function"]),
        "refactor.extractParameter"=>("refactor.extract",&["parameter"]),
        "refactor.extractInterface"=>("refactor.extract",&["interface","trait"]),
        "refactor.extractTypeAlias"=>("refactor.extract",&["type alias","typealias","typedef"]),
        "refactor.inline"=>("refactor.inline",&["inline"]),
        "refactor.changeSignature"=>("refactor.rewrite",&["change signature"]),
        "refactor.pullMembersUp"=>("refactor",&["pull up","pull members up"]),
        "refactor.pushMembersDown"=>("refactor",&["push down","push members down"]),
        "code.optimizeImports"=>("source.organizeImports",&["organize imports","sort imports"]),
        "code.cleanup"=>("source.fixAll",&["fix all"]),
        "code.implementMethods"=>("refactor",&["implement"]),
        "code.overrideMethods"=>("refactor",&["override"]),
        _=>("",&[])
    }
}
fn menu_actions(v:&Value,id:&str)->Vec<CodeAction>{
    if id.is_empty(){return parse_code_actions(v)}
    let (kind,words)=action_filter(id);
    let matches=v.as_array().into_iter().flatten().filter(|item|{
        let k=item["kind"].as_str().unwrap_or_default();
        let title=item["title"].as_str().unwrap_or_default().to_lowercase();
        (kind.starts_with("source.") && (k==kind || k.strip_prefix(kind).is_some_and(|s|s.starts_with('.'))))
        || ((k.is_empty()||k.starts_with(kind)) && words.iter().any(|w|title.contains(w)||k.to_lowercase().contains(w)))
    }).cloned().collect();
    parse_code_actions(&Value::Array(matches))
}
#[test]
fn menu_actions_keep_requested_refactoring(){
    let v=json!([{"kind":"refactor.extract","title":"Extract variable","command":"v"},{"kind":"refactor.extract","title":"Extract method","command":"m"},{"kind":"source.fixAll.ruff","title":"Ruff","command":"r"}]);
    assert_eq!(menu_actions(&v,"refactor.extractMethod")[0].title,"Extract method");
    assert_eq!(menu_actions(&v,"refactor.extractVariable").len(),1);
    assert!(menu_actions(&v,"refactor.inline").is_empty());
    assert_eq!(menu_actions(&v,"code.cleanup").len(),1);
    assert_eq!(menu_actions(&v,"").len(),3);
}
/// `(Command | CodeAction)[]`; disabled actions are dropped, preferred quick fixes come first.
pub fn parse_code_actions(v: &Value) -> Vec<CodeAction> {
    let mut out: Vec<CodeAction> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| a.get("disabled").is_none())
        .filter_map(|a| {
            let title = a.get("title")?.as_str()?.to_owned();
            // A bare Command has a string `command`; a CodeAction nests a Command object.
            let command = match a.get("command") {
                Some(Value::String(_)) => Some(a.clone()),
                Some(c @ Value::Object(_)) => Some(c.clone()),
                _ => None,
            };
            let edits = a.get("edit").map(parse_workspace_edit).unwrap_or_default();
            if edits.is_empty() && command.is_none() {
                return None;
            }
            let kind = a.get("kind").and_then(Value::as_str).unwrap_or_default().to_owned();
            Some(CodeAction { title, kind, preferred: a.get("isPreferred").and_then(Value::as_bool).unwrap_or(false), edits, command })
        })
        .collect();
    out.sort_by_key(|a| !a.preferred);
    out
}

/// One LSP TextEdit, positions in (line, UTF-16 column).
#[derive(Clone, Debug, PartialEq)]
pub struct TextEdit {
    pub start: (u32, u32),
    pub end: (u32, u32),
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileEdits {
    pub path: PathBuf,
    pub edits: Vec<TextEdit>,
}

fn parse_text_edit(v: &Value) -> Option<TextEdit> {
    let r = v.get("range")?;
    Some(TextEdit { start: pos_of(r.get("start")?), end: pos_of(r.get("end")?), text: v.get("newText")?.as_str()?.to_owned() })
}

/// `WorkspaceEdit` with `changes` or `documentChanges` (resource operations are skipped).
pub fn parse_workspace_edit(v: &Value) -> Vec<FileEdits> {
    let mut out: Vec<FileEdits> = Vec::new();
    let mut push = |uri: &str, edits: &Value| {
        let Some(path) = uri_to_path(uri) else { return };
        let edits: Vec<TextEdit> = edits.as_array().into_iter().flatten().filter_map(parse_text_edit).collect();
        if edits.is_empty() { return }
        match out.iter_mut().find(|f| f.path == path) {
            Some(f) => f.edits.extend(edits),
            None => out.push(FileEdits { path, edits }),
        }
    };
    if let Some(dc) = v.get("documentChanges").and_then(Value::as_array) {
        for d in dc {
            if let (Some(uri), Some(e)) = (d.pointer("/textDocument/uri").and_then(Value::as_str), d.get("edits")) {
                push(uri, e);
            }
        }
    } else if let Some(ch) = v.get("changes").and_then(Value::as_object) {
        for (uri, e) in ch {
            push(uri, e);
        }
    }
    out
}

/// Applies edits to a rope back to front; returns false when a range is out of order or overlaps.
pub fn apply_text_edits(rope: &mut Rope, edits: &[TextEdit]) -> bool {
    let mut v: Vec<(usize, usize, &str)> = edits.iter().map(|e| (from_lsp(rope, e.start.0, e.start.1), from_lsp(rope, e.end.0, e.end.1), e.text.as_str())).collect();
    v.sort_by_key(|e| (e.0, e.1));
    if v.iter().any(|e| e.1 < e.0) || v.windows(2).any(|w| w[0].1 > w[1].0) {
        return false;
    }
    for (a, b, t) in v.into_iter().rev() {
        rope.remove(a..b);
        rope.insert(a, t);
    }
    true
}

// ------------------------------------------------------------------ client

pub struct Lsp {
    pub name: &'static str,
    wire: Wire,
    next_id: i64,
    pending: HashMap<i64, Req>,
    initialized: bool,
    queue: Vec<Value>,
    /// Open documents: path → (synced editor version, LSP version).
    opened: HashMap<PathBuf, (u64, i32)>,
    pub triggers: Vec<char>,
    settings: Value,
    root: PathBuf,
    pub dead: Option<String>,
    progress: HashMap<String, String>,
    /// Server capabilities from the `initialize` response.
    pub caps: Value,
    /// Server-initiated edits collected while answering requests.
    applied: Vec<Event>,
}

impl Lsp {
    pub fn start(spec: ServerSpec, root: &Path, notify: Notify) -> std::io::Result<Lsp> {
        let wire = Wire::spawn(&spec.program, &spec.args, root, &[], notify)?;
        let mut l = Lsp {
            name: spec.name,
            wire,
            next_id: 1,
            pending: HashMap::new(),
            initialized: false,
            queue: Vec::new(),
            opened: HashMap::new(),
            triggers: Vec::new(),
            settings: spec.settings,
            root: root.to_path_buf(),
            dead: None,
            progress: HashMap::new(),
            caps: Value::Null,
            applied: Vec::new(),
        };
        let root_uri = path_to_uri(root);
        let folder_name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let params = json!({
            "processId": std::process::id(),
            "clientInfo": { "name": "Osiris", "version": env!("CARGO_PKG_VERSION") },
            "rootUri": root_uri,
            "rootPath": root.to_string_lossy(),
            "workspaceFolders": [{ "uri": root_uri, "name": folder_name }],
            "initializationOptions": spec.init_options,
            "capabilities": {
                "general": { "positionEncodings": ["utf-16"] },
                "workspace": { "applyEdit": true, "workspaceEdit": { "documentChanges": true }, "configuration": true, "workspaceFolders": true, "didChangeConfiguration": { "dynamicRegistration": true }, "inlayHint": { "refreshSupport": true } },
                "window": { "workDoneProgress": true, "showMessage": {} },
                "textDocument": {
                    "synchronization": { "didSave": true, "dynamicRegistration": false },
                    "completion": {
                        "completionItem": { "snippetSupport": true, "documentationFormat": ["markdown", "plaintext"], "labelDetailsSupport": true, "deprecatedSupport": true, "preselectSupport": true, "insertReplaceSupport": true, "tagSupport": { "valueSet": [1] }, "resolveSupport": { "properties": ["documentation", "detail", "additionalTextEdits"] } },
                        "contextSupport": true
                    },
                    "hover": { "contentFormat": ["markdown", "plaintext"] },
                    "documentHighlight": {},
                    "signatureHelp": { "signatureInformation": { "documentationFormat": ["plaintext", "markdown"], "parameterInformation": { "labelOffsetSupport": true }, "activeParameterSupport": true }, "contextSupport": true },
                    "definition": { "linkSupport": true },
                    "references": {},
                    "inlayHint": { "dynamicRegistration": false },
                    "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
                    "callHierarchy": { "dynamicRegistration": false },
                    "typeHierarchy": { "dynamicRegistration": false },
                    "rename": { "prepareSupport": false },
                    "formatting": {},
                    "codeAction": { "isPreferredSupport": true, "disabledSupport": true, "codeActionLiteralSupport": { "codeActionKind": { "valueSet": ["", "quickfix", "refactor", "refactor.extract", "refactor.inline", "refactor.rewrite", "source", "source.organizeImports", "source.fixAll"] } } },
                    "publishDiagnostics": { "relatedInformation": false, "versionSupport": false }
                }
            }
        });
        l.request_raw("initialize", params, Req::Initialize, true);
        Ok(l)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn alive(&self) -> bool {
        self.dead.is_none() && self.wire.alive()
    }

    fn send(&mut self, msg: Value, now: bool) {
        if self.initialized || now {
            self.wire.send(&msg);
        } else {
            self.queue.push(msg);
        }
    }

    fn request_raw(&mut self, method: &str, params: Value, req: Req, now: bool) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        self.pending.insert(id, req);
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }), now);
        id
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }), false);
    }

    pub fn is_open(&self, path: &Path) -> bool {
        self.opened.contains_key(path)
    }

    pub fn did_open(&mut self, path: &Path, lang: &str, rope: &Rope, version: u64) {
        if self.opened.contains_key(path) {
            return self.sync(path, rope, version);
        }
        self.opened.insert(path.to_path_buf(), (version, 1));
        self.notify("textDocument/didOpen", json!({ "textDocument": { "uri": path_to_uri(path), "languageId": lang, "version": 1, "text": rope.to_string() } }));
    }

    /// Sends the full text when the editor's version moved on since the last sync.
    pub fn sync(&mut self, path: &Path, rope: &Rope, version: u64) {
        let Some(e) = self.opened.get_mut(path) else { return };
        if e.0 == version {
            return;
        }
        e.0 = version;
        e.1 += 1;
        let v = e.1;
        self.notify("textDocument/didChange", json!({ "textDocument": { "uri": path_to_uri(path), "version": v }, "contentChanges": [{ "text": rope.to_string() }] }));
    }

    pub fn did_save(&mut self, path: &Path) {
        if self.opened.contains_key(path) {
            self.notify("textDocument/didSave", json!({ "textDocument": { "uri": path_to_uri(path) } }));
        }
    }

    pub fn did_close(&mut self, path: &Path) {
        if self.opened.remove(path).is_some() {
            self.notify("textDocument/didClose", json!({ "textDocument": { "uri": path_to_uri(path) } }));
        }
    }

    fn pos_params(path: &Path, rope: &Rope, pos: usize) -> Value {
        let (line, character) = to_lsp(rope, pos);
        json!({ "textDocument": { "uri": path_to_uri(path) }, "position": { "line": line, "character": character } })
    }

    /// Drops the requests `stale` picks: the answers would be thrown away anyway.
    fn cancel(&mut self, stale: impl Fn(&Req) -> bool) {
        let ids: Vec<i64> = self.pending.iter().filter(|(_, r)| stale(r)).map(|(&id, _)| id).collect();
        for id in ids {
            self.pending.remove(&id);
            if self.initialized {
                self.notify("$/cancelRequest", json!({ "id": id }));
            } else {
                self.queue.retain(|m| m["id"].as_i64() != Some(id));
            }
        }
    }

    pub fn completing(&self) -> bool {
        self.pending.values().any(|r| matches!(r, Req::Completion { .. }))
    }

    pub fn completion(&mut self, path: &Path, rope: &Rope, pos: usize, trigger: Option<char>) {
        self.cancel(|r| matches!(r, Req::Completion { .. }));
        let mut p = Self::pos_params(path, rope, pos);
        p["context"] = match trigger {
            Some(c) => json!({ "triggerKind": 2, "triggerCharacter": c.to_string() }),
            None => json!({ "triggerKind": 1 }),
        };
        self.request_raw("textDocument/completion", p, Req::Completion { path: path.to_path_buf() }, false);
    }

    /// Completes at `line` / `column` (UTF-16) of `text`, a changed copy of `path` the server sees
    /// under a name of its own: the open document and its problems stay as they are.
    pub fn snapshot_completion(&mut self, token: u64, path: &Path, text: &str, line: usize, column: usize) -> bool {
        let (Some(lang), Some(name)) = (language_id(path), path.file_name()) else { return false };
        if self.supports("completionProvider") == Some(false) { return false }
        let old: Vec<PathBuf> = self.pending.values().filter_map(|r| if let Req::Snapshot(_, p) = r { Some(p.clone()) } else { None }).collect();
        self.cancel(|r| matches!(r, Req::Snapshot(..)));
        for p in old { self.close_snapshot(&p) }
        let copy = path.with_file_name(format!("{SNAPSHOT}{token}-{}", name.to_string_lossy()));
        let uri = path_to_uri(&copy);
        self.notify("textDocument/didOpen", json!({ "textDocument": { "uri": uri, "languageId": lang, "version": 1, "text": text } }));
        self.request_raw("textDocument/completion", json!({ "textDocument": { "uri": uri }, "position": { "line": line, "character": column }, "context": { "triggerKind": 1 } }), Req::Snapshot(token, copy), false);
        true
    }

    fn close_snapshot(&mut self, copy: &Path) {
        self.notify("textDocument/didClose", json!({ "textDocument": { "uri": path_to_uri(copy) } }));
    }

    /// Documentation and late edits (auto-imports) of a list item.
    pub fn resolve(&mut self, item: &Completion) {
        if item.raw.is_null() || self.caps.pointer("/capabilities/completionProvider/resolveProvider") != Some(&Value::Bool(true)) {
            return;
        }
        self.cancel(|r| matches!(r, Req::Resolve(_)));
        self.request_raw("completionItem/resolve", item.raw.clone(), Req::Resolve(item.label.clone()), false);
    }

    pub fn hover(&mut self, path: &Path, rope: &Rope, pos: usize) {
        let p = Self::pos_params(path, rope, pos);
        self.request_raw("textDocument/hover", p, Req::Hover { path: path.to_path_buf(), pos }, false);
    }

    /// Parameter Info (Ctrl+P, or typing `(` / `,`).
    pub fn signature_help(&mut self, path: &Path, rope: &Rope, pos: usize, trigger: Option<char>) {
        let mut p = Self::pos_params(path, rope, pos);
        p["context"] = match trigger {
            Some(c) => json!({ "triggerKind": 2, "triggerCharacter": c.to_string(), "isRetrigger": false }),
            None => json!({ "triggerKind": 1, "isRetrigger": false }),
        };
        self.request_raw("textDocument/signatureHelp", p, Req::Signature { path: path.to_path_buf() }, false);
    }

    pub fn hierarchy(&mut self,path:&Path,rope:&Rope,pos:usize,c:&str){
        let p=Self::pos_params(path,rope,pos);
        match c {
            "navigate.methodHierarchy"=>self.request_raw("textDocument/implementation",p,Req::Locations(LocKind::References),false),
            "navigate.superMethod"=>self.request_raw("textDocument/declaration",p,Req::Locations(LocKind::Definition),false),
            _=>self.request_raw("textDocument/prepareTypeHierarchy",p,Req::Subtypes,false)
        };
    }
    pub fn navigate(&mut self,path:&Path,rope:&Rope,pos:usize,implementation:bool){
        let method=if implementation{"textDocument/implementation"}else{"textDocument/typeDefinition"};
        self.request_raw(method, Self::pos_params(path,rope,pos), Req::Locations(LocKind::Definition),false);
    }
    pub fn definition(&mut self, path: &Path, rope: &Rope, pos: usize) {
        let p = Self::pos_params(path, rope, pos);
        self.request_raw("textDocument/definition", p, Req::Locations(LocKind::Definition), false);
    }

    pub fn references(&mut self, path: &Path, rope: &Rope, pos: usize) {
        let mut p = Self::pos_params(path, rope, pos);
        p["context"] = json!({ "includeDeclaration": true });
        self.request_raw("textDocument/references", p, Req::Locations(LocKind::References), false);
    }

    /// Counts the references to the symbol at `pos`, its declaration left out.
    pub fn count_references(&mut self, path: &Path, rope: &Rope, pos: usize, version: u64, line: u32) {
        let mut p = Self::pos_params(path, rope, pos);
        p["context"] = json!({ "includeDeclaration": false });
        self.request_raw("textDocument/references", p, Req::Count { path: path.to_path_buf(), version, line }, false);
    }
    /// References of the symbol at `pos` for the usage search `token` (its declaration left out).
    pub fn usages(&mut self, path: &Path, rope: &Rope, pos: usize, token: u64) {
        let mut p = Self::pos_params(path, rope, pos);
        p["context"] = json!({ "includeDeclaration": false });
        self.request_raw("textDocument/references", p, Req::Locations(LocKind::Usages(token)), false);
    }

    /// `textDocument/prepareCallHierarchy` or `prepareTypeHierarchy`, answered as `CallItems` of `token`.
    pub fn prepare_hierarchy(&mut self, types: bool, path: &Path, rope: &Rope, pos: usize, token: u64) {
        let method = if types { "textDocument/prepareTypeHierarchy" } else { "textDocument/prepareCallHierarchy" };
        self.request_raw(method, Self::pos_params(path, rope, pos), Req::Calls { token, prepare: true }, false);
    }
    /// One level of a hierarchy: `method` is `callHierarchy/…Calls` or `typeHierarchy/…types`.
    pub fn hierarchy_level(&mut self, method: &'static str, item: Value, token: u64) {
        self.request_raw(method, json!({ "item": item }), Req::Calls { token, prepare: false }, false);
    }

    pub fn workspace_symbols(&mut self,query:&str){
        // Superseded searches can otherwise hold up completions on a large workspace.
        let stale: Vec<_> = self.pending.iter().filter_map(|(&id, req)|
            matches!(req, Req::Workspace(_)).then_some(id)).collect();
        for id in stale {
            self.pending.remove(&id);
            if self.initialized {
                self.notify("$/cancelRequest", json!({"id":id}));
            } else {
                self.queue.retain(|msg| msg["id"].as_i64() != Some(id));
            }
        }
        if query.trim().is_empty() || self.supports("workspaceSymbolProvider")==Some(false) { return }
        self.request_raw("workspace/symbol",serde_json::json!({"query":query}),Req::Workspace(query.to_owned()),false);
    }
    pub fn document_symbols(&mut self, path: &Path) {
        let p = json!({ "textDocument": { "uri": path_to_uri(path) } });
        self.request_raw("textDocument/documentSymbol", p, Req::Symbols { path: path.to_path_buf() }, false);
    }

    pub fn hover_doc(&mut self, path: &Path, rope: &Rope, pos: usize) {
        let p = Self::pos_params(path, rope, pos);
        self.request_raw("textDocument/hover", p, Req::HoverDoc { path: path.to_path_buf(), pos }, false);
    }

    /// Hints inside lines `first..=last`.
    pub fn inlay_hints(&mut self, path: &Path, rope: &Rope, first: usize, last: usize, version: u64) {
        self.cancel(|r| matches!(r, Req::Inlays { .. }));
        let end = if last + 1 < rope.len_lines() { json!({ "line": last + 1, "character": 0 }) } else { let (line, character) = to_lsp(rope, rope.len_chars()); json!({ "line": line, "character": character }) };
        let p = json!({ "textDocument": { "uri": path_to_uri(path) }, "range": { "start": { "line": first, "character": 0 }, "end": end } });
        self.request_raw("textDocument/inlayHint", p, Req::Inlays { path: path.to_path_buf(), version }, false);
    }

    /// Usages of the symbol at `pos` in the same file.
    pub fn document_highlights(&mut self, path: &Path, rope: &Rope, pos: usize, version: u64) {
        self.cancel(|r| matches!(r, Req::Highlights { .. }));
        let p = Self::pos_params(path, rope, pos);
        self.request_raw("textDocument/documentHighlight", p, Req::Highlights { path: path.to_path_buf(), version }, false);
    }

    /// Whether the server advertised a capability (e.g. "callHierarchyProvider"); `None` before `initialize` answered.
    pub fn supports(&self, cap: &str) -> Option<bool> {
        if !self.initialized {
            return None;
        }
        Some(self.caps.get("capabilities").and_then(|c| c.get(cap)).is_some_and(|v| !v.is_null() && v != &Value::Bool(false)))
    }

    pub fn prepare_call_hierarchy(&mut self, path: &Path, rope: &Rope, pos: usize) {
        let p = Self::pos_params(path, rope, pos);
        self.request_raw("textDocument/prepareCallHierarchy", p, Req::Calls { token: 0, prepare: true }, false);
    }

    pub fn rename(&mut self, path: &Path, rope: &Rope, pos: usize, new_name: &str) {
        let mut p = Self::pos_params(path, rope, pos);
        p["newName"] = json!(new_name);
        self.request_raw("textDocument/rename", p, Req::Edits { label: format!("Rename to '{new_name}'") }, false);
    }

    pub fn format(&mut self, path: &Path, tab_size: u32, spaces: bool, step: u64) {
        let p = json!({ "textDocument": { "uri": path_to_uri(path) }, "options": { "tabSize": tab_size, "insertSpaces": spaces, "trimTrailingWhitespace": true, "insertFinalNewline": true } });
        self.request_raw("textDocument/formatting", p, Req::Step { id: step, path: path.to_path_buf(), filter: "" }, false);
    }

    /// A `source.…` action for the whole file; its edits answer [`Event::Step`].
    pub fn source_action(&mut self, path: &Path, rope: &Rope, filter: &'static str, step: u64) {
        let mut p = Self::action_params(path, rope, 0, rope.len_chars(), &[], 1);
        p["context"]["only"] = json!([action_filter(filter).0]);
        self.request_raw("textDocument/codeAction", p, Req::Step { id: step, path: path.to_path_buf(), filter }, false);
    }

    /// `textDocument/codeAction` for the range, with the diagnostics that overlap it.
    pub fn code_actions(&mut self, path: &Path, rope: &Rope, a: usize, b: usize, diags: &[Diag]) {
        self.actions_for(path,rope,a,b,diags,"")
    }
    pub fn actions_for(&mut self,path:&Path,rope:&Rope,a:usize,b:usize,diags:&[Diag],filter:&'static str){
        let mut p=Self::action_params(path,rope,a,b,diags,1);
        if !filter.is_empty(){p["context"]["only"]=json!([action_filter(filter).0]);}
        self.request_raw("textDocument/codeAction", p, Req::CodeActions(filter), false);
    }

    /// Asks quietly whether the caret's place has actions.
    #[allow(clippy::too_many_arguments)]
    pub fn bulb_actions(&mut self, path: &Path, rope: &Rope, a: usize, b: usize, diags: &[Diag], version: u64, pos: usize) {
        self.cancel(|r| matches!(r, Req::Bulb { .. }));
        let p = Self::action_params(path, rope, a, b, diags, 2);
        self.request_raw("textDocument/codeAction", p, Req::Bulb { path: path.to_path_buf(), version, pos }, false);
    }

    fn action_params(path: &Path, rope: &Rope, a: usize, b: usize, diags: &[Diag], trigger: u8) -> Value {
        let (sl, sc) = to_lsp(rope, a);
        let (el, ec) = to_lsp(rope, b);
        let pos = |l: u32, c: u32| json!({ "line": l, "character": c });
        let diags: Vec<Value> = diags
            .iter()
            .filter(|d| (d.line, d.col) <= (el, ec) && (d.end_line, d.end_col) >= (sl, sc))
            .map(|d| if d.raw.is_null() { json!({ "range": { "start": pos(d.line, d.col), "end": pos(d.end_line, d.end_col) }, "severity": d.severity, "message": d.message, "source": d.source }) } else { d.raw.clone() })
            .collect();
        json!({ "textDocument": { "uri": path_to_uri(path) }, "range": { "start": pos(sl, sc), "end": pos(el, ec) }, "context": { "diagnostics": diags, "triggerKind": trigger } })
    }

    /// Quick fixes for `diags` (the problems under the mouse at `pos`).
    pub fn hover_actions(&mut self, path: &Path, pos: usize, diags: &[Diag]) {
        let Some(d) = diags.first() else { return };
        if self.supports("codeActionProvider") != Some(true) {
            return;
        }
        let at = |l: u32, c: u32| json!({ "line": l, "character": c });
        let p = json!({ "textDocument": { "uri": path_to_uri(path) }, "range": { "start": at(d.line, d.col), "end": at(d.end_line, d.end_col) },
            "context": { "diagnostics": diags.iter().map(|d| d.raw.clone()).collect::<Vec<_>>(), "only": ["quickfix"], "triggerKind": 2 } });
        self.request_raw("textDocument/codeAction", p, Req::HoverActions { path: path.to_path_buf(), pos }, false);
    }

    pub fn execute_command(&mut self, command: &Value) {
        let p = json!({ "command": command.get("command").cloned().unwrap_or(Value::Null), "arguments": command.get("arguments").cloned().unwrap_or(json!([])) });
        self.request_raw("workspace/executeCommand", p, Req::Ignore, false);
    }

    pub fn incoming_calls(&mut self, item: Value, token: u64) {
        self.request_raw("callHierarchy/incomingCalls", json!({ "item": item }), Req::Calls { token, prepare: false }, false);
    }

    pub fn stop(&mut self) {
        if self.wire.alive() {
            let id = self.next_id;
            self.next_id += 1;
            self.wire.send(&json!({ "jsonrpc": "2.0", "id": id, "method": "shutdown", "params": null }));
            self.wire.send(&json!({ "jsonrpc": "2.0", "method": "exit", "params": null }));
        }
        self.wire.shutdown();
        self.dead = Some("stopped".into());
    }

    fn config_for(&self, section: &str) -> Value {
        if let Some(v) = self.settings.get(section) {
            return v.clone();
        }
        let mut cur = &self.settings;
        for part in section.split('.') {
            match cur.get(part) {
                Some(v) => cur = v,
                None => return Value::Null,
            }
        }
        cur.clone()
    }

    /// Handles everything the server sent since the last call.
    pub fn poll(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        for msg in self.wire.drain() {
            let method = msg.get("method").and_then(Value::as_str).map(str::to_owned);
            let id = msg.get("id").cloned();
            match (method, id) {
                (Some(m), Some(id)) => {
                    let result = self.server_request(&m, msg.get("params").unwrap_or(&Value::Null));
                    let reply = match result {
                        Some(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
                        None => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Method not found" } }),
                    };
                    self.wire.send(&reply);
                }
                (Some(m), None) => self.server_notification(&m, msg.get("params").unwrap_or(&Value::Null), &mut out),
                (None, Some(id)) => {
                    let Some(req) = id.as_i64().and_then(|i| self.pending.remove(&i)) else { continue };
                    let result = msg.get("result").cloned().unwrap_or(Value::Null);
                    if let Some(err) = msg.get("error") {
                        if matches!(req, Req::Initialize) {
                            let m = err.get("message").and_then(Value::as_str).unwrap_or("initialize failed").to_owned();
                            self.dead = Some(m.clone());
                            out.push(Event::Exited(m));
                        }
                        let message = err.get("message").and_then(Value::as_str).unwrap_or("request failed").to_owned();
                        match req {
                            Req::Workspace(_)=>{},
                            Req::Snapshot(token, copy) => {
                                self.close_snapshot(&copy);
                                out.push(Event::Snapshot(token, Vec::new()));
                            }
                            Req::Locations(LocKind::Usages(token)) => out.push(Event::NavError { what: "textDocument/references", token, message }),
                            Req::Symbols { .. } => out.push(Event::NavError { what: "textDocument/documentSymbol", token: 0, message }),
                            Req::HoverDoc { path, pos } => out.push(Event::HoverDoc { path, pos, lines: Vec::new() }),
                            Req::Step { id, .. } => out.push(Event::Step { id, edits: Err(message) }),
                            Req::Edits { label } => out.push(Event::Message(format!("{label}: {message}"))),
                            Req::CodeActions(_) => out.push(Event::CodeActions(Vec::new())),
                            Req::Signature { path } => out.push(Event::Signature { path, sig: None }),
                            Req::Inlays { path, version } => out.push(Event::Inlays { path, version, items: None }),
                            Req::Calls { token, prepare } => out.push(Event::NavError { what: if prepare { "textDocument/prepareCallHierarchy" } else { "callHierarchy/incomingCalls" }, token, message }),
                            _ => {}
                        }
                        continue;
                    }
                    self.response(req, result, &mut out);
                }
                _ => {}
            }
        }
        out.append(&mut self.applied);
        if self.dead.is_none() && !self.wire.alive() {
            let err = self.wire.last_stderr();
            let m = if err.is_empty() { format!("{} exited", self.name) } else { format!("{} exited:\n{err}", self.name) };
            self.dead = Some(m.clone());
            out.push(Event::Exited(m));
        }
        out
    }

    fn server_request(&mut self, method: &str, params: &Value) -> Option<Value> {
        Some(match method {
            "workspace/configuration" => {
                let items = params.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
                Value::Array(items.iter().map(|i| i.get("section").and_then(Value::as_str).map(|s| self.config_for(s)).unwrap_or_else(|| self.settings.clone())).collect())
            }
            "workspace/workspaceFolders" => {
                json!([{ "uri": path_to_uri(&self.root), "name": self.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }])
            }
            "client/registerCapability" | "client/unregisterCapability" | "window/workDoneProgress/create" | "window/showMessageRequest" | "workspace/diagnostic/refresh" | "workspace/semanticTokens/refresh" | "workspace/codeLens/refresh" => Value::Null,
            "workspace/inlayHint/refresh" => {
                self.applied.push(Event::InlayRefresh);
                Value::Null
            }
            "window/showDocument" => json!({ "success": false }),
            "workspace/applyEdit" => {
                let files = parse_workspace_edit(params.get("edit").unwrap_or(&Value::Null));
                if files.is_empty() {
                    return Some(json!({ "applied": false }));
                }
                let label = params.get("label").and_then(Value::as_str).unwrap_or("Apply edit").to_owned();
                self.applied.push(Event::Edits { label, files });
                json!({ "applied": true })
            }
            _ => return None,
        })
    }

    fn server_notification(&mut self, method: &str, p: &Value, out: &mut Vec<Event>) {
        match method {
            "textDocument/publishDiagnostics" => {
                let Some(path) = p.get("uri").and_then(Value::as_str).and_then(uri_to_path) else { return };
                if path.file_name().is_some_and(|n| n.to_string_lossy().starts_with(SNAPSHOT)) { return }
                let items = p.get("diagnostics").and_then(Value::as_array).map(|a| a.iter().filter_map(parse_diag).collect()).unwrap_or_default();
                out.push(Event::Diagnostics { path, items });
            }
            "window/showMessage" => {
                let ty = p.get("type").and_then(Value::as_i64).unwrap_or(4);
                if ty <= 2
                    && let Some(m) = p.get("message").and_then(Value::as_str)
                {
                    out.push(Event::Message(format!("{}: {m}", self.name)));
                }
            }
            "$/progress" => {
                let token = p.get("token").map(|t| t.to_string()).unwrap_or_default();
                let v = p.get("value").unwrap_or(&Value::Null);
                match v.get("kind").and_then(Value::as_str) {
                    Some("begin") => {
                        let t = v.get("title").and_then(Value::as_str).unwrap_or("Working").to_owned();
                        self.progress.insert(token, t);
                    }
                    Some("report") => {
                        if let Some(m) = v.get("message").and_then(Value::as_str) {
                            let title = self.progress.get(&token).cloned().unwrap_or_default();
                            let t = if title.is_empty() { m.to_owned() } else { format!("{title}: {m}") };
                            out.push(Event::Progress(Some(format!("{}: {t}", self.name))));
                            return;
                        }
                    }
                    Some("end") => {
                        self.progress.remove(&token);
                    }
                    _ => {}
                }
                out.push(Event::Progress(self.progress.values().next().map(|t| format!("{}: {t}…", self.name))));
            }
            _ => {}
        }
    }

    fn response(&mut self, req: Req, r: Value, out: &mut Vec<Event>) {
        match req {
            Req::Initialize => {
                self.initialized = true;
                self.caps = r.clone();
                if let Some(t) = r.pointer("/capabilities/completionProvider/triggerCharacters").and_then(Value::as_array) {
                    self.triggers = t.iter().filter_map(Value::as_str).filter_map(|s| s.chars().next()).collect();
                }
                self.wire.send(&json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }));
                let settings = self.settings.clone();
                self.wire.send(&json!({ "jsonrpc": "2.0", "method": "workspace/didChangeConfiguration", "params": { "settings": settings } }));
                for m in std::mem::take(&mut self.queue) {
                    self.wire.send(&m);
                }
            }
            Req::Snapshot(token, copy) => {
                self.close_snapshot(&copy);
                let list = r.as_array().or_else(|| r["items"].as_array());
                out.push(Event::Snapshot(token, list.into_iter().flatten().map(parse_completion).filter(|i| !i.label.is_empty()).collect()));
            }
            Req::Completion { path } => {
                let (items, incomplete) = match &r {
                    Value::Array(a) => (a.clone(), false),
                    Value::Object(o) => (o.get("items").and_then(Value::as_array).cloned().unwrap_or_default(), o.get("isIncomplete").and_then(Value::as_bool).unwrap_or(false)),
                    _ => (Vec::new(), false),
                };
                let mut seen = std::collections::HashSet::new();
                let mut items: Vec<Completion> = items.iter().map(parse_completion).filter(|i| !i.label.is_empty()).collect();
                items.retain(|i| seen.insert((i.label.clone(), i.params.clone(), i.detail.clone(), i.insert.clone(), i.additional.first().map(|e| e.text.clone()))));
                out.push(Event::Completion { path, items, incomplete });
            }
            Req::Resolve(label) => out.push(Event::Resolved { label, item: Box::new(Completion { raw: Value::Null, ..parse_completion(&r) }) }),
            Req::HoverActions { path, pos } => out.push(Event::HoverActions { path, pos, items: parse_code_actions(&r) }),
            Req::Hover { path, pos } => out.push(Event::Hover { path, pos, md: hover_md(r.get("contents").unwrap_or(&Value::Null)) }),
            Req::Subtypes=>{
                if let Some(item)=r.get(0){
                    self.request_raw("typeHierarchy/subtypes",json!({"item":item}),Req::Locations(LocKind::References),false);
                }else{out.push(Event::Locations{kind:LocKind::References,items:vec![]})}
            }
            Req::Locations(kind) => {
                let arr = match r {
                    Value::Array(a) => a,
                    Value::Null => Vec::new(),
                    v => vec![v],
                };
                let items = arr.iter().filter_map(parse_location).collect();
                out.push(Event::Locations { kind, items });
            }
            Req::Workspace(query)=>{
                let items=r.as_array().into_iter().flatten().take(5000).filter_map(|v|{
                    let path=uri_to_path(v["location"]["uri"].as_str()?)?;
                    if !path.starts_with(&self.root){return None}
                    Some((v["name"].as_str()?.to_owned(),path,v["location"]["range"]["start"]["line"].as_u64()? as usize,matches!(v["kind"].as_u64()?,5|10|11|23)))
                }).collect();
                out.push(Event::Workspace(query,items));
            }
            Req::Symbols { path } => out.push(Event::Symbols { path, items: parse_symbols(&r) }),
            Req::Signature { path } => out.push(Event::Signature { path, sig: parse_signature(&r) }),
            Req::Inlays { path, version } => out.push(Event::Inlays { path, version, items: Some(r.as_array().into_iter().flatten().filter_map(parse_inlay).collect()) }),
            Req::Count { path, version, line } => out.push(Event::Count { path, version, line, n: r.as_array().map(Vec::len) }),
            Req::Highlights { path, version } => {
                let items = r.as_array().into_iter().flatten().map(|h| ([pos_of(&h["range"]["start"]), pos_of(&h["range"]["end"])], h["kind"] == 3)).collect();
                out.push(Event::Highlights { path, version, items });
            }
            Req::HoverDoc { path, pos } => {
                let lines = hover_lines(r.get("contents").unwrap_or(&Value::Null));
                out.push(Event::HoverDoc { path, pos, lines });
            }
            Req::Calls { token, prepare } => {
                let arr = r.as_array().cloned().unwrap_or_default();
                let items = if prepare { arr.iter().filter_map(parse_call_item).collect() } else { arr.iter().filter_map(parse_incoming_call).collect() };
                out.push(Event::CallItems { token, items });
            }
            Req::Edits { label } => out.push(Event::Edits { label, files: parse_workspace_edit(&r) }),
            Req::Step { id, path, filter } => {
                let edits = if filter.is_empty() {
                    r.as_array().into_iter().flatten().filter_map(parse_text_edit).collect()
                } else {
                    menu_actions(&r, filter).into_iter().take(1).flat_map(|a| a.edits).filter(|f| f.path == path).flat_map(|f| f.edits).collect()
                };
                out.push(Event::Step { id, edits: Ok(edits) });
            }
            Req::Bulb { path, version, pos } => out.push(Event::Bulb { path, version, pos, items: parse_code_actions(&r) }),
            Req::CodeActions(filter) => out.push(Event::CodeActions(menu_actions(&r,filter))),
            Req::Ignore => {}
        }
    }
}

impl Drop for Lsp {
    fn drop(&mut self) {
        if self.dead.is_none() {
            self.stop();
        }
    }
}

fn parse_inlay(h: &Value) -> Option<crate::win::inlays::Raw> {
    use crate::win::inlays::{Kind, Raw};
    let (line, col) = pos_of(h.get("position")?);
    let label = match &h["label"] {
        Value::String(s) => s.clone(),
        parts => parts.as_array()?.iter().filter_map(|p| p["value"].as_str()).collect(),
    };
    let kind = match h["kind"].as_u64() {
        Some(1) => Kind::Type,
        Some(2) => Kind::Parameter,
        _ => Kind::Other,
    };
    // Code made at run time (Odoo's `self.env[...]`) would show ": Unknown" on every other line.
    let vague = kind == Kind::Type && (label.contains("Unknown") || label.contains("@Todo") || label.trim_matches([':', ' ', '-', '>']) == "Any");
    (!vague).then(|| Raw { line, col, label: label.trim().to_owned(), kind })
}

fn pos_of(v: &Value) -> (u32, u32) {
    (v.get("line").and_then(Value::as_u64).unwrap_or(0) as u32, v.get("character").and_then(Value::as_u64).unwrap_or(0) as u32)
}

fn parse_diag(d: &Value) -> Option<Diag> {
    let range = d.get("range")?;
    let (line, col) = pos_of(range.get("start")?);
    let (end_line, end_col) = pos_of(range.get("end")?);
    Some(Diag {
        line,
        col,
        end_line,
        end_col,
        severity: d.get("severity").and_then(Value::as_u64).unwrap_or(1) as u8,
        message: d.get("message").and_then(Value::as_str).unwrap_or_default().to_owned(),
        source: d.get("source").and_then(Value::as_str).unwrap_or_default().to_owned(),
        raw: d.clone(),
    })
}

fn parse_location(v: &Value) -> Option<Loc> {
    // Location or LocationLink.
    let uri = v.get("uri").or_else(|| v.get("targetUri"))?.as_str()?;
    let range = v.get("targetSelectionRange").or_else(|| v.get("range")).or_else(|| v.get("targetRange"))?;
    let (line, col) = pos_of(range.get("start")?);
    let (_, end_col) = pos_of(range.get("end")?);
    Some(Loc { path: uri_to_path(uri)?, line, col, end_col })
}

/// `DocumentSymbol[]` (hierarchical) or `SymbolInformation[]` (flat).
pub fn parse_symbols(v: &Value) -> Vec<Symbol> {
    fn one(v: &Value) -> Option<Symbol> {
        let name = v.get("name")?.as_str()?.to_owned();
        let kind = v.get("kind").and_then(Value::as_u64).unwrap_or(13) as u8;
        let detail = v.get("detail").and_then(Value::as_str).or_else(|| v.get("containerName").and_then(Value::as_str)).unwrap_or_default().to_owned();
        // DocumentSymbol: selectionRange/range; SymbolInformation: location.range.
        let range = v.get("range").or_else(|| v.pointer("/location/range"))?;
        let sel = v.get("selectionRange").unwrap_or(range);
        let (line, col) = pos_of(sel.get("start")?);
        let (end_line, _) = pos_of(range.get("end")?);
        let children = v.get("children").and_then(Value::as_array).map(|a| a.iter().filter_map(one).collect()).unwrap_or_default();
        Some(Symbol { name, detail, kind, line, col, end_line, children })
    }
    fn sort(v: &mut [Symbol]) {
        v.sort_by_key(|s| (s.line, s.col));
        for s in v {
            sort(&mut s.children);
        }
    }
    let mut out: Vec<Symbol> = v.as_array().map(|a| a.iter().filter_map(one).collect()).unwrap_or_default();
    sort(&mut out);
    out
}

fn parse_call_item(v: &Value) -> Option<CallItem> {
    let name = v.get("name")?.as_str()?.to_owned();
    let path = uri_to_path(v.get("uri")?.as_str()?)?;
    let range = v.get("selectionRange").or_else(|| v.get("range"))?;
    let (line, col) = pos_of(range.get("start")?);
    Some(CallItem {
        name,
        detail: v.get("detail").and_then(Value::as_str).unwrap_or_default().to_owned(),
        kind: v.get("kind").and_then(Value::as_u64).unwrap_or(12) as u8,
        path,
        line,
        col,
        call: None,
        calls: 0,
        raw: v.clone(),
    })
}

/// `CallHierarchyIncomingCall`: the caller (`from`) and where it calls (`fromRanges`).
fn parse_incoming_call(v: &Value) -> Option<CallItem> {
    // Outgoing calls have `to`; type hierarchy levels are plain items.
    let mut item = parse_call_item(v.get("from").or_else(|| v.get("to")).unwrap_or(v))?;
    let ranges = v.get("fromRanges").and_then(Value::as_array).cloned().unwrap_or_default();
    item.calls = ranges.len();
    // `fromRanges` lie in the caller: for outgoing calls that is not this item.
    item.call = ranges.first().filter(|_| v.get("from").is_some()).and_then(|r| r.get("start")).map(pos_of);
    Some(item)
}

fn markup(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.get("value").and_then(Value::as_str).unwrap_or_default().to_owned(),
        None => String::new(),
    }
}

/// The module an auto-import edit names: servers often put it nowhere else.
fn import_source(edits: &[TextEdit]) -> Option<String> {
    static RE: std::sync::OnceLock<Vec<regex::Regex>> = std::sync::OnceLock::new();
    let res = RE.get_or_init(|| {
        [r"(?m)^\s*from\s+([\w.]+)\s+import\b", r"(?m)^\s*import\s+(?:static\s+)?([\w.]+?)\.\w+;?\s*$", r"(?m)^\s*use\s+([\w:]+)::", r#"\bfrom\s+["']([^"']+)["']"#]
            .iter()
            .filter_map(|p| regex::Regex::new(p).ok())
            .collect()
    });
    edits.iter().find_map(|e| res.iter().find_map(|r| Some(r.captures(&e.text)?[1].to_owned())))
}

/// `bound method Order.confirm(date: str) -> bool` → `(date: str)` and `bool`.
fn split_signature(detail: &str, name: &str) -> Option<(String, String)> {
    let open = detail.match_indices(&format!("{name}(")).find(|(i, _)| !detail[..*i].ends_with(|c: char| c.is_alphanumeric() || c == '_'))?.0 + name.len();
    let mut depth = 0;
    let end = detail[open..].char_indices().find_map(|(i, c)| {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        (depth == 0).then_some(open + i + 1)
    })?;
    let rest = detail[end..].trim();
    let ret = rest.strip_prefix("->").or_else(|| rest.strip_prefix(':')).unwrap_or(rest).trim();
    Some((detail[open..end].to_owned(), ret.to_owned()))
}

#[test]
fn whole_signatures_are_split() {
    let c = parse_completion(&json!({"label":"confirm","kind":2,"detail":"bound method Order.confirm(date: str, f: tuple[int, ...] = ()) -> bool"}));
    assert_eq!((c.params.as_str(), c.detail.as_str()), ("(date: str, f: tuple[int, ...] = ())", "bool"));
    assert!(c.doc.contains("bound method Order.confirm"));
    let c = parse_completion(&json!({"label":"confirm","kind":2,"detail":"Overload[(a: int) -> int]"}));
    assert_eq!((c.params.as_str(), c.detail.as_str()), ("", "Overload[(a: int) -> int]"));
}

pub fn parse_completion(v: &Value) -> Completion {
    let str = |k: &str| v.get(k).and_then(Value::as_str);
    let label = str("label").unwrap_or_default().trim().to_owned();
    let kind = v.get("kind").and_then(Value::as_u64).unwrap_or(1) as u8;
    let snippet = v.get("insertTextFormat").and_then(Value::as_u64) == Some(2);
    let (insert, edit_start) = match v.get("textEdit") {
        Some(e) => {
            let range = e.get("range").or_else(|| e.get("insert"));
            (e.get("newText").and_then(Value::as_str).unwrap_or(&label).to_owned(), range.and_then(|r| r.get("start")).map(pos_of))
        }
        None => (str("insertText").unwrap_or(&label).to_owned(), None),
    };
    let additional: Vec<TextEdit> = v.get("additionalTextEdits").and_then(Value::as_array).into_iter().flatten().filter_map(parse_text_edit).collect();
    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let extra = v.pointer("/labelDetails/detail").and_then(Value::as_str).unwrap_or_default();
    // Only a parameter list belongs beside the name; anything else is type information.
    let is_params = matches!(kind, 1..=4) && extra.trim_start().starts_with('(');
    let mut detail = v.pointer("/labelDetails/description").and_then(Value::as_str).filter(|s| !s.trim().is_empty())
        .or_else(|| Some(extra).filter(|s| !is_params && !s.trim().is_empty()))
        .or_else(|| str("detail"))
        .map(one_line)
        .unwrap_or_default();
    let mut params = if is_params { one_line(extra) } else { String::new() };
    // Some servers (ty) give the whole signature as the detail: only the result belongs at the right.
    if params.is_empty() && matches!(kind, 1..=4) && let Some((p, ret)) = split_signature(&detail, &label) {
        params = p;
        detail = ret;
    }
    if let Some(m) = import_source(&additional).filter(|m| !detail.contains(m.as_str())) {
        detail = if detail.is_empty() || detail.to_lowercase().replace('-', " ").starts_with("auto import") { m } else { format!("{detail} ({m})") };
    }
    let mut doc = markup(v.get("documentation"));
    if let Some(d) = str("detail").filter(|d| !d.trim().is_empty() && !doc.contains(d.trim())) {
        doc = format!("```\n{}\n```\n{doc}", d.trim());
    }
    Completion {
        filter: str("filterText").unwrap_or(&label).to_owned(),
        sort: str("sortText").unwrap_or(&label).to_owned(),
        kind,
        params,
        detail,
        label,
        insert,
        snippet,
        edit_start,
        additional,
        doc,
        deprecated: v.get("deprecated") == Some(&Value::Bool(true)) || v.get("tags").and_then(Value::as_array).is_some_and(|t| t.contains(&json!(1))),
        preselect: v.get("preselect") == Some(&Value::Bool(true)),
        raw: v.clone(),
        template: String::new(),
    }
}

/// Hover contents as one Markdown text.
pub fn hover_md(c: &Value) -> String {
    match c {
        Value::String(s) => s.trim().to_owned(),
        Value::Object(o) => {
            let v = o.get("value").and_then(Value::as_str).unwrap_or_default().trim();
            let plain = o.get("kind").and_then(Value::as_str) == Some("plaintext");
            if v.is_empty() { String::new() } else if o.contains_key("language") || plain { format!("```\n{v}\n```") } else { v.to_owned() }
        }
        Value::Array(a) => a.iter().map(hover_md).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n\n---\n\n"),
        _ => String::new(),
    }
}

/// Hover contents (MarkupContent, MarkedString or an array of them) as display
/// lines; `true` marks code.
/// One signature of a Parameter Info answer: its label, the byte range of each parameter in it,
/// the active parameter and the first paragraph of its documentation.
#[derive(Clone, Debug, PartialEq)]
pub struct Signature {
    pub label: String,
    pub params: Vec<(usize, usize)>,
    pub active: Option<usize>,
    pub doc: String,
    /// "1/3" when the server offers overloads.
    pub overloads: (usize, usize),
}

/// The active signature of a `SignatureHelp` result.
pub fn parse_signature(v: &Value) -> Option<Signature> {
    let sigs = v.get("signatures")?.as_array()?;
    if sigs.is_empty() {
        return None;
    }
    let k = v.get("activeSignature").and_then(Value::as_u64).unwrap_or(0) as usize;
    let k = k.min(sigs.len() - 1);
    let s = &sigs[k];
    let label = s.get("label")?.as_str()?.to_owned();
    let utf16_to_byte = |u: u64| -> usize {
        let mut n = 0u64;
        for (i, c) in label.char_indices() {
            if n >= u {
                return i;
            }
            n += c.len_utf16() as u64;
        }
        label.len()
    };
    let mut from = 0;
    let params = s
        .get("parameters")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| match p.get("label")? {
            Value::String(t) => {
                // A string label is a substring of the signature label; search left to right.
                let at = label[from..].find(t.as_str()).map(|i| from + i)?;
                from = at + t.len();
                Some((at, at + t.len()))
            }
            Value::Array(a) => {
                let (x, y) = (a.first()?.as_u64()?, a.get(1)?.as_u64()?);
                Some((utf16_to_byte(x), utf16_to_byte(y)))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let active = s.get("activeParameter").or_else(|| v.get("activeParameter")).and_then(Value::as_u64).map(|a| a as usize).filter(|a| *a < params.len());
    let doc = s
        .get("documentation")
        .map(|d| match d {
            Value::String(t) => t.clone(),
            d => d.get("value").and_then(Value::as_str).unwrap_or_default().to_owned(),
        })
        .unwrap_or_default();
    let doc = doc.split("\n\n").next().unwrap_or_default().trim().chars().take(300).collect();
    Some(Signature { label, params, active, doc, overloads: (k + 1, sigs.len()) })
}

pub fn hover_lines(c: &Value) -> Vec<(bool, String)> {
    let mut out: Vec<(bool, String)> = Vec::new();
    let mut push_md = |text: &str, out: &mut Vec<(bool, String)>| {
        let mut code = false;
        for line in text.lines() {
            let t = line.trim_end();
            if t.trim_start().starts_with("```") {
                code = !code;
                continue;
            }
            if !code && (t == "---" || t == "***" || t == "___") {
                if out.last().is_some_and(|l| !l.1.is_empty()) {
                    out.push((false, String::new()));
                }
                continue;
            }
            let s = if code { t.to_owned() } else { unescape_md(t) };
            if s.is_empty() && out.last().is_some_and(|l| l.1.is_empty()) {
                continue;
            }
            out.push((code, s));
        }
    };
    match c {
        Value::String(s) => push_md(s, &mut out),
        Value::Object(o) => {
            if let Some(v) = o.get("value").and_then(Value::as_str) {
                if o.get("language").is_some() {
                    out.extend(v.lines().map(|l| (true, l.to_owned())));
                } else {
                    push_md(v, &mut out);
                }
            }
        }
        Value::Array(a) => {
            for item in a {
                let mut sub = hover_lines(item);
                if !out.is_empty() && !sub.is_empty() {
                    out.push((false, String::new()));
                }
                out.append(&mut sub);
            }
        }
        _ => {}
    }
    while out.last().is_some_and(|l| l.1.is_empty()) {
        out.pop();
    }
    while out.first().is_some_and(|l| l.1.is_empty()) {
        out.remove(0);
    }
    out
}

fn unescape_md(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' && it.peek().is_some_and(|n| n.is_ascii_punctuation()) {
            out.push(it.next().unwrap());
        } else if c == '`' || (c == '*' && it.peek() == Some(&'*')) {
            if c == '*' {
                it.next();
            }
        } else {
            out.push(c);
        }
    }
    out.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// Completion candidates for what's typed, IDEA-style: prefix matches first,
/// then camel/underscore-hump and subsequence matches.
pub fn filter_completions(items: &[Completion], prefix: &str) -> Vec<usize> {
    let opt = &crate::state::options().editor.completion;
    let lower = prefix.to_lowercase();
    let p: Vec<char> = lower.chars().collect();
    let mut scored: Vec<(i32, usize)> = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let name = it.filter.to_lowercase();
        if p.is_empty() {
            scored.push((it.preselect as i32, i));
            continue;
        }
        if opt.match_case {
            let mut chars = it.filter.chars();
            if opt.case_sensitivity == "first" {
                if !chars.any(|x| Some(x) == prefix.chars().next()) { continue; }
            } else if !prefix.chars().all(|c| chars.any(|x| x == c)) { continue; }
        }
        if name.starts_with(&lower) {
            let exact_case = it.filter.starts_with(prefix) as i32;
            let whole = (name.len() == lower.len()) as i32;
            scored.push((100_000 + exact_case * 1000 + whole * 500 - it.deprecated as i32 * 100, i));
        } else if let Some(s) = crate::model::fuzzy_score(&name, &p) {
            scored.push((s, i));
        }
    }
    if opt.sort_alphabetically {
        scored.sort_by(|a,b| items[a.1].label.cmp(&items[b.1].label));
    } else { scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| items[a.1].sort.cmp(&items[b.1].sort)).then_with(|| items[a.1].label.len().cmp(&items[b.1].label.len()))); }
    scored.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inlay_labels() {
        let hint = |label: Value, kind: u64| parse_inlay(&json!({ "position": { "line": 4, "character": 5 }, "label": label, "kind": kind })).map(|h| h.label);
        assert_eq!(hint(json!([{ "value": ": " }, { "value": "int" }]), 1).as_deref(), Some(": int"));
        assert_eq!(hint(json!("Unknown="), 2).as_deref(), Some("Unknown="));
        assert_eq!(hint(json!(": list[Unknown]"), 1), None);
        assert_eq!(hint(json!(": Any"), 1), None);
    }

    #[test]
    fn utf16_positions_round_trip() {
        let rope = Rope::from_str("a = 1\nđặt 𝔸 = \"x\"\n");
        let pos = rope.line_to_char(1) + 6; // after the astral char's following space
        let (l, c) = to_lsp(&rope, pos);
        assert_eq!(l, 1);
        assert_eq!(c, 7); // 𝔸 is two UTF-16 units
        assert_eq!(from_lsp(&rope, l, c), pos);
        assert_eq!(from_lsp(&rope, 0, 99), 5); // clamped to the line end
        assert_eq!(from_lsp(&rope, 9, 0), rope.len_chars());
    }

    #[test]
    fn uris() {
        if cfg!(windows) {
            let p = PathBuf::from(r"C:\Users\x\my project\a.py");
            let u = path_to_uri(&p);
            assert_eq!(u, "file:///C:/Users/x/my%20project/a.py");
            assert_eq!(uri_to_path(&u).unwrap(), p);
            assert_eq!(uri_to_path("file:///c%3A/Users/x/my%20project/a.py").unwrap(), p);
        }
    }

    #[test]
    fn completion_items() {
        let c = parse_completion(&json!({ "label": "OrderedDict", "kind": 7, "detail": "Auto-import", "tags": [1],
            "textEdit": { "range": { "start": { "line": 3, "character": 4 }, "end": { "line": 3, "character": 7 } }, "newText": "OrderedDict" },
            "additionalTextEdits": [{ "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } }, "newText": "from collections import OrderedDict\n" }] }));
        assert_eq!((c.detail.as_str(), c.edit_start, c.deprecated, c.additional.len()), ("collections", Some((3, 4)), true, 1));
        let c = parse_completion(&json!({ "label": "write", "kind": 2, "labelDetails": { "detail": "(self,  vals)", "description": "bool" }, "documentation": { "kind": "markdown", "value": "Ghi." } }));
        assert_eq!((c.params.as_str(), c.detail.as_str(), c.doc.as_str()), ("(self, vals)", "bool", "Ghi."));
        assert_eq!(hover_md(&json!([{ "language": "python", "value": "x: int" }, "Số lượng"])), "```\nx: int\n```\n\n---\n\nSố lượng");
    }

    #[test]
    fn odoo_checkout_beside_the_modules() {
        let t = tempfile::tempdir().unwrap();
        for d in ["odoo/odoo/addons", "odoo15/odoo/addons", "my-addons/sale_x"] {
            std::fs::create_dir_all(t.path().join(d)).unwrap();
        }
        for d in ["odoo", "odoo15"] {
            std::fs::write(t.path().join(d).join("odoo/__init__.py"), "").unwrap();
        }
        assert_eq!(odoo_paths(t.path()), vec![t.path().join("odoo")]);
        assert_eq!(odoo_paths(&t.path().join("my-addons")), vec![t.path().join("odoo")]);
        assert!(odoo_paths(&t.path().join("odoo")).is_empty());
    }

    #[test]
    fn signature_help_offsets_and_strings() {
        let v = json!({ "activeSignature": 0, "activeParameter": 1, "signatures": [{
            "label": "create(self, vals_list: list[dict], đơn: int = 0) -> Self",
            "documentation": { "kind": "markdown", "value": "Create records.\n\nMore text" },
            "parameters": [{ "label": "self" }, { "label": [13, 34] }, { "label": "đơn: int = 0" }]
        }]});
        let s = parse_signature(&v).unwrap();
        assert_eq!(&s.label[s.params[0].0..s.params[0].1], "self");
        assert_eq!(&s.label[s.params[1].0..s.params[1].1], "vals_list: list[dict]");
        assert_eq!(&s.label[s.params[2].0..s.params[2].1], "đơn: int = 0");
        assert_eq!(s.active, Some(1));
        assert_eq!(s.doc, "Create records.");
        assert_eq!(s.overloads, (1, 1));
        assert_eq!(parse_signature(&json!({ "signatures": [] })), None);
        assert_eq!(parse_signature(&Value::Null), None);
    }

    #[test]
    fn markdown_hover() {
        let v = json!({ "kind": "markdown", "value": "```python\ndef f(x: int) -> str\n```\n---\nDoes \\_things\\_ with `x`." });
        let l = hover_lines(&v);
        assert_eq!(l[0], (true, "def f(x: int) -> str".to_owned()));
        assert_eq!(l.last().unwrap(), &(false, "Does _things_ with x.".to_owned()));
    }

    #[test]
    fn document_symbols_both_shapes() {
        let hier = json!([{ "name": "Foo", "kind": 5, "range": { "start": { "line": 3, "character": 0 }, "end": { "line": 9, "character": 0 } },
            "selectionRange": { "start": { "line": 3, "character": 6 }, "end": { "line": 3, "character": 9 } },
            "children": [{ "name": "bar", "kind": 6, "detail": "(self)", "range": { "start": { "line": 5, "character": 4 }, "end": { "line": 6, "character": 0 } },
                "selectionRange": { "start": { "line": 5, "character": 8 }, "end": { "line": 5, "character": 11 } } }] },
            { "name": "x", "kind": 13, "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 5 } }, "selectionRange": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } } }]);
        let s = parse_symbols(&hier);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].name, "x");
        assert_eq!((s[1].line, s[1].col, s[1].end_line), (3, 6, 9));
        assert_eq!(s[1].children[0].name, "bar");
        assert_eq!(s[1].children[0].detail, "(self)");
        let flat = json!([{ "name": "f", "kind": 12, "containerName": "m", "location": { "uri": "file:///C:/a.py", "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 2, "character": 0 } } } }]);
        let s = parse_symbols(&flat);
        assert_eq!((s[0].name.as_str(), s[0].kind, s[0].line, s[0].detail.as_str()), ("f", 12, 1, "m"));
    }

    #[test]
    fn incoming_calls() {
        let v = json!({ "from": { "name": "caller", "kind": 12, "uri": "file:///C:/p/a.py", "range": { "start": { "line": 10, "character": 0 }, "end": { "line": 20, "character": 0 } },
            "selectionRange": { "start": { "line": 10, "character": 4 }, "end": { "line": 10, "character": 10 } } },
            "fromRanges": [{ "start": { "line": 12, "character": 8 }, "end": { "line": 12, "character": 12 } }, { "start": { "line": 15, "character": 8 }, "end": { "line": 15, "character": 12 } }] });
        let c = parse_incoming_call(&v).unwrap();
        assert_eq!(c.name, "caller");
        assert_eq!((c.line, c.col, c.call, c.calls), (10, 4, Some((12, 8)), 2));
    }

    #[test]
    fn completion_filtering_prefers_prefixes() {
        let mk = |s: &str| Completion { label: s.into(), insert: s.into(), filter: s.into(), sort: s.into(), ..Default::default() };
        let items = vec![mk("search_read"), mk("read"), mk("_read_group"), mk("write")];
        let r = filter_completions(&items, "read");
        assert_eq!(items[r[0]].label, "read");
        assert!(r.iter().any(|&i| items[i].label == "search_read"));
        assert!(!r.iter().any(|&i| items[i].label == "write"));
    }
}
