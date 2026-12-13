//! Workbench state and the actions behind menus, shortcuts and clicks.

use super::gfx::{Gfx, R};
use crate::model::editor::Document;
use crate::model::highlight::{Highlights, languages};
use crate::model::run::{Runner, command_for};
use crate::model::tree::{Node, Row};
use crate::theme::Theme;
use ide_core::LanguageId;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SetWindowTextW, WM_APP};

pub const WM_RUN_OUTPUT: u32 = WM_APP + 1;
pub const WM_FILES_INDEXED: u32 = WM_APP + 2;

pub struct OpenDoc {
    pub doc: Document,
    pub lang: LanguageId,
    pub lang_name: String,
    pub comment: String,
    pub hl: Highlights,
}

pub use super::tools::{Anchor, Tool};
use super::menu::{Action, Menu};
use super::panel::{Dialog, Panel};
use std::collections::HashMap;

/// A balloon notification, kept in the Notifications tool window.
#[derive(Clone)]
pub struct Notice {
    pub title: String,
    pub body: String,
    /// 0 info, 1 warning, 2 error.
    pub kind: u8,
    pub time: String,
    pub actions: Vec<(String, Action)>,
    pub read: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Caption,
    MainMenu,
    ProjectWidget,
    Branch,
    RunConfig,
    Run,
    Debug,
    Stop,
    Search,
    Settings,
    Minimize,
    Maximize,
    Close,
    Stripe(Tool),
    PanelHeader(Tool),
    ProjLocate,
    ProjExpand,
    ProjCollapse,
    PanelHide(Tool),
    TreeRow(usize),
    TreeArea,
    Tab(usize),
    TabClose(usize),
    EditorText,
    EditorVScroll,
    BottomRerun,
    BottomStop,
    Console,
    ConsoleInput,
    SplitProject,
    SplitBottom,
    StatusCrumb(usize),
    StatusPos,
    StatusSep,
    StatusEnc,
    StatusIndent,
    PopupRow(usize),
    DebugFrame(usize),
    DebugVar(usize),
    Problem(usize),
    PopupInput,
    FindBar,
    FindClose,
    WelcomeOpen,
    Popup,
    /// The ⋯ "More tool windows" button of a stripe.
    More,
    SplitRight,
    PanelAction(Tool, u32),
    /// A clickable area registered by a tool window.
    Panel(Tool, u32),
    MenuItem(u8, u16),
    MenuArea(u8),
    Dialog(u32),
    DialogClose,
    DialogArea,
    BalloonAction(u16),
    BalloonClose,
    Balloon,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Focus {
    Tree,
    Editor,
    Console,
    Popup,
    Find,
    Panel(Tool),
    Dialog,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Drag {
    None,
    Select,
    SplitProject { x0: f32, w0: f32 },
    SplitBottom { y0: f32, h0: f32 },
    SplitRight { x0: f32, w0: f32 },
    Panel(Tool),
    Dialog,
    VThumb { y0: f32, s0: f32 },
}

/// Search Everywhere / Go to File popup.
pub struct Popup {
    pub query: String,
    pub selected: usize,
    pub scroll: usize,
    pub results: Vec<usize>,
}

pub struct App {
    pub hwnd: HWND,
    pub gfx: Gfx,
    pub theme: Theme,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
    pub active_window: bool,

    pub project: Option<PathBuf>,
    pub tree: Option<Node>,
    pub rows: Vec<Row>,
    pub tree_sel: usize,
    pub tree_scroll: f32,
    pub branch: Option<String>,

    pub docs: Vec<OpenDoc>,
    pub active: usize,
    pub tab_scroll: f32,

    pub focus: Focus,
    pub left_tool: Option<Tool>,
    pub right_tool: Option<Tool>,
    pub bottom_tool: Option<Tool>,
    pub project_w: f32,
    pub right_w: f32,
    pub bottom_h: f32,
    /// Tools opened from the ⋯ menu stay on their stripe.
    pub stripe_extra: Vec<Tool>,
    pub panels: HashMap<Tool, Box<dyn Panel>>,
    pub menu: Option<Menu>,
    pub dialog: Option<Box<dyn Dialog>>,
    pub focus_before_dialog: Option<Focus>,
    /// Run by the window procedure after the current event (may open system dialogs).
    pub pending_action: Option<Action>,
    pub notices: Vec<Notice>,
    pub balloon: Option<(usize, Instant)>,
    /// View modes: hide stripes/tool windows (zen, distraction free) and full screen.
    pub zen: bool,
    pub distraction_free: bool,
    pub full_screen: bool,
    pub last_ctrl: Option<Instant>,
    /// Project view Cut/Copy: (path, is_cut).
    pub tree_clipboard: Option<(PathBuf, bool)>,
    /// Folder chosen with "Find in Files" on a Project view row.
    pub find_scope: Option<PathBuf>,

    pub hits: Vec<(R, Hit)>,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
    pub drag: Drag,
    pub mouse: (f32, f32),

    pub runner: Runner,
    pub terminal: Runner,
    pub console_scroll: f32,
    pub console_follow: bool,
    pub term_input: String,
    pub term_history: Vec<String>,

    pub find: Option<String>,
    pub popup: Option<Popup>,
    pub files: Arc<parking_lot::Mutex<Vec<PathBuf>>>,
    pub files_ready: bool,

    pub caret_on: bool,
    pub last_click: (Instant, f32, f32, u32),
    pub last_shift: Option<Instant>,
    pub editor_rect: R,
    pub text_x: f32,
    pub status: Option<(String, Instant)>,
    pub ide: super::ide::Ide,
}

impl App {
    pub fn new(hwnd: HWND, gfx: Gfx, dark: bool) -> Self {
        Self {
            hwnd,
            gfx,
            theme: if dark { Theme::DARK } else { Theme::LIGHT },
            width: 1280.0,
            height: 800.0,
            maximized: false,
            active_window: true,
            project: None,
            tree: None,
            rows: Vec::new(),
            tree_sel: 0,
            tree_scroll: 0.0,
            branch: None,
            docs: Vec::new(),
            active: 0,
            tab_scroll: 0.0,
            focus: Focus::Tree,
            left_tool: Some(Tool::Project),
            right_tool: None,
            bottom_tool: None,
            project_w: 240.0,
            right_w: crate::state::get("right_w").and_then(|v| v.parse().ok()).unwrap_or(360.0),
            bottom_h: 280.0,
            stripe_extra: crate::state::get("stripe_extra").map(|v| v.split(',').filter_map(Tool::from_key).collect()).unwrap_or_default(),
            panels: HashMap::new(),
            menu: None,
            dialog: None,
            focus_before_dialog: None,
            pending_action: None,
            notices: Vec::new(),
            balloon: None,
            zen: false,
            distraction_free: false,
            full_screen: false,
            last_ctrl: None,
            tree_clipboard: None,
            find_scope: None,
            hits: Vec::new(),
            hover: None,
            pressed: None,
            drag: Drag::None,
            mouse: (0.0, 0.0),
            runner: Runner::new(),
            terminal: Runner::new(),
            console_scroll: 0.0,
            console_follow: true,
            term_input: String::new(),
            term_history: Vec::new(),
            find: None,
            popup: None,
            files: Arc::default(),
            files_ready: false,
            caret_on: true,
            last_click: (Instant::now(), -100.0, -100.0, 0),
            last_shift: None,
            editor_rect: R::default(),
            text_x: 0.0,
            status: None,
            ide: Default::default(),
        }
    }

    pub fn doc(&self) -> Option<&OpenDoc> {
        self.docs.get(self.active)
    }

    pub fn doc_mut(&mut self) -> Option<&mut OpenDoc> {
        self.docs.get_mut(self.active)
    }

    pub fn flash(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), Instant::now()));
    }

    /// Shows a balloon and keeps it in the Notifications tool window.
    pub fn notice(&mut self, title: impl Into<String>, body: impl Into<String>, kind: u8, actions: Vec<(String, Action)>) {
        let now = local_time();
        self.notices.push(Notice { title: title.into(), body: body.into(), kind, time: now, actions, read: false });
        if self.notices.len() > 200 {
            self.notices.remove(0);
        }
        self.balloon = Some((self.notices.len() - 1, Instant::now()));
    }

    pub fn unread_notices(&self) -> usize {
        self.notices.iter().filter(|n| !n.read).count()
    }

    fn update_title(&self) {
        let mut t = String::new();
        if let Some(p) = &self.project {
            t.push_str(&p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            if let Some(d) = self.doc() {
                t.push_str(" – ");
                t.push_str(&d.doc.title());
            }
            t.push_str(" – ");
        }
        t.push_str("Osiris");
        let w: Vec<u16> = t.encode_utf16().chain(Some(0)).collect();
        unsafe {
            let _ = SetWindowTextW(self.hwnd, windows::core::PCWSTR(w.as_ptr()));
        }
    }

    // ------------------------------------------------------------- project

    pub fn open_project(&mut self, dir: &Path) {
        self.save_all();
        let dir = dunce_canonical(dir);
        let mut root = Node::new(dir.clone(), true);
        root.toggle();
        self.tree = Some(root);
        self.project = Some(dir.clone());
        self.find_scope = None;
        for tool in [Tool::DatabaseOutput, Tool::PythonConsole, Tool::PythonPackages, Tool::UnitTests] {
            self.panels.remove(&tool);
        }
        self.ide.bookmarks.clear();
        self.ide.diags.clear();
        self.ide.lsp.clear();
        self.ide.lsp_failed.clear();
        self.ide.nav_events.clear();
        self.panels.retain(|_, p| !p.as_any().is::<super::panels::Nav>());
        self.tree_sel = 0;
        self.tree_scroll = 0.0;
        self.docs.clear();
        self.active = 0;
        self.branch = read_branch(&dir);
        self.left_tool = Some(Tool::Project);
        self.focus = Focus::Tree;
        self.refresh_rows();
        self.index_files();
        self.update_title();
        crate::state::remember_project(&dir);
    }

    pub fn refresh_rows(&mut self) {
        self.rows = self.tree.as_ref().map(|t| t.rows()).unwrap_or_default();
        if self.tree_sel >= self.rows.len() {
            self.tree_sel = self.rows.len().saturating_sub(1);
        }
    }

    pub fn toggle_row(&mut self, i: usize) {
        let Some(row) = self.rows.get(i) else { return };
        if !row.is_dir {
            let p = row.path.clone();
            self.open_file(&p);
            return;
        }
        let idx = row.index.clone();
        if let Some(n) = self.tree.as_mut().and_then(|t| t.at_mut(&idx)) {
            n.toggle();
        }
        self.refresh_rows();
    }

    pub fn set_expanded(&mut self, i: usize, open: bool) {
        let Some(row) = self.rows.get(i) else { return };
        if row.is_dir && row.expanded != open {
            self.toggle_row(i);
        }
    }

    pub fn collapse_all(&mut self) {
        fn walk(n: &mut Node, root: bool) {
            if !root {
                n.expanded = false;
            }
            if let Some(k) = n.children.as_mut() {
                for c in k {
                    walk(c, false);
                }
            }
        }
        if let Some(t) = self.tree.as_mut() {
            walk(t, true);
        }
        self.tree_sel = 0;
        self.refresh_rows();
    }

    pub fn expand_one_level(&mut self) {
        if let Some(t) = self.tree.as_mut() {
            t.load();
            if let Some(k) = t.children.as_mut() {
                for c in k.iter_mut().filter(|c| c.is_dir) {
                    c.expanded = true;
                    c.load();
                }
            }
        }
        self.refresh_rows();
    }

    pub fn locate_active(&mut self) {
        let Some(p) = self.doc().and_then(|d| d.doc.path.clone()) else { return };
        if let Some(t) = self.tree.as_mut() {
            t.reveal(&p);
        }
        self.refresh_rows();
        if let Some(i) = self.rows.iter().position(|r| r.path == p) {
            self.tree_sel = i;
            self.left_tool = Some(Tool::Project);
            self.scroll_tree_to_sel();
        }
    }

    pub fn scroll_tree_to_sel(&mut self) {
        let row_h = 24.0;
        let view_h = (self.height - 40.0 - 32.0 - 41.0 - 8.0 - if self.bottom_tool.is_some() { self.bottom_h + 6.0 } else { 0.0 }).max(row_h);
        let y = self.tree_sel as f32 * row_h;
        if y < self.tree_scroll {
            self.tree_scroll = y;
        } else if y + row_h > self.tree_scroll + view_h {
            self.tree_scroll = y + row_h - view_h;
        }
    }

    fn index_files(&mut self) {
        let Some(root) = self.project.clone() else { return };
        self.files_ready = false;
        let files = self.files.clone();
        files.lock().clear();
        let hwnd = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let mut stack = vec![root];
            const SKIP: &[&str] = &[".git", "node_modules", "__pycache__", ".venv", "venv", "target", ".idea", ".osiris", "dist", "build", ".mypy_cache", ".pytest_cache", ".tox"];
            while let Some(d) = stack.pop() {
                let Ok(rd) = std::fs::read_dir(&d) else { continue };
                for e in rd.flatten() {
                    let name = e.file_name();
                    let name = name.to_string_lossy();
                    let Ok(ft) = e.file_type() else { continue };
                    if ft.is_dir() {
                        if !SKIP.contains(&name.as_ref()) {
                            stack.push(e.path());
                        }
                    } else {
                        out.push(e.path());
                    }
                }
                if out.len() > 200_000 {
                    break;
                }
            }
            out.sort();
            *files.lock() = out;
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as _)), WM_FILES_INDEXED, WPARAM(0), LPARAM(0));
            }
        });
    }

    // ---------------------------------------------------------------- files

    pub fn open_file(&mut self, path: &Path) {
        if let Some(i) = self.docs.iter().position(|d| d.doc.path.as_deref() == Some(path)) {
            self.active = i;
        } else {
            if std::fs::metadata(path).map(|m| m.len() > 64 * 1024 * 1024).unwrap_or(false) {
                super::sys::warn(self.hwnd, "Osiris", "The file is larger than 64 MB and can't be opened in the editor.");
                return;
            }
            let doc = match Document::open(path) {
                Ok(d) => d,
                Err(e) => {
                    super::sys::warn(self.hwnd, "Osiris", &format!("Cannot open {}:\n{e}", path.display()));
                    return;
                }
            };
            let first = doc.line_text(0);
            let lang = languages().detect(path, Some(&first));
            let hl = Highlights::compute(&lang, &doc.rope, doc.version);
            let od = OpenDoc { lang_name: languages().name(&lang), comment: languages().line_comment(&lang), lang, doc, hl };
            // IDEA opens a new tab right after the current one.
            let at = if self.docs.is_empty() { 0 } else { self.active + 1 };
            self.docs.insert(at, od);
            self.active = at;
        }
        self.lsp_sync();
        self.focus = Focus::Editor;
        self.caret_on = true;
        self.update_title();
    }

    pub fn close_tab(&mut self, i: usize) {
        if i >= self.docs.len() {
            return;
        }
        if self.docs[i].doc.dirty() && self.docs[i].doc.path.is_some() {
            let _ = self.docs[i].doc.save();
        }
        self.docs.remove(i);
        if self.active >= self.docs.len() {
            self.active = self.docs.len().saturating_sub(1);
        } else if i < self.active {
            self.active -= 1;
        }
        if self.docs.is_empty() {
            self.focus = Focus::Tree;
        }
        self.update_title();
    }

    pub fn save_all(&mut self) {
        let mut failed = Vec::new();
        for d in &mut self.docs {
            if d.doc.dirty()
                && let Err(e) = d.doc.save()
            {
                failed.push(format!("{}: {e}", d.doc.title()));
            }
        }
        if !failed.is_empty() {
            super::sys::warn(self.hwnd, "Osiris", &format!("Could not save:\n{}", failed.join("\n")));
        }
        self.lsp_saved();
    }

    pub fn rehighlight(&mut self) {
        if let Some(d) = self.docs.get_mut(self.active)
            && d.hl.version != d.doc.version
        {
            d.hl = Highlights::compute(&d.lang, &d.doc.rope, d.doc.version);
        }
    }

    // ------------------------------------------------------------------ run

    pub fn notify(&self) -> crate::model::run::Notify {
        let hwnd = self.hwnd.0 as isize;
        Arc::new(move || unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as _)), WM_RUN_OUTPUT, WPARAM(0), LPARAM(0));
        })
    }

    pub fn run_current(&mut self) {
        self.save_all();
        let Some(project) = self.project.clone() else {
            self.flash("Open a project first");
            return;
        };
        let file = self.doc().and_then(|d| d.doc.path.clone()).or_else(|| {
            let odoo = project.join("odoo-bin");
            odoo.is_file().then_some(odoo)
        });
        let Some(file) = file else {
            self.flash("Nothing to run: open a file");
            return;
        };
        let Some((prog, args)) = command_for(&project, &file) else {
            self.flash(format!("Osiris doesn't know how to run {}", file.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()));
            return;
        };
        let title = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let cwd = if file.file_name().is_some_and(|n| n == "odoo-bin") { file.parent().unwrap_or(&project).to_path_buf() } else { project.clone() };
        self.runner.start(title, prog, args, &cwd, self.notify());
        self.bottom_tool = Some(Tool::Run);
        self.console_follow = true;
    }

    pub fn run_terminal_line(&mut self) {
        let line = std::mem::take(&mut self.term_input);
        if line.trim().is_empty() {
            return;
        }
        self.term_history.push(line.clone());
        self.console_follow = true;
        if self.terminal_cd(&line) {
            return;
        }
        let cwd = self.terminal_cwd();
        let (prog, args) = shell_command(&line);
        self.terminal.start(line, prog, args, &cwd, self.notify());
        self.console_follow = true;
    }

    pub fn run_title(&self) -> String {
        if let Some(d) = self.doc()
            && let Some(p) = &d.doc.path
            && let Some(proj) = &self.project
            && command_for(proj, p).is_some()
        {
            return d.doc.title();
        }
        if self.project.as_ref().is_some_and(|p| p.join("odoo-bin").is_file()) {
            return "odoo-bin".into();
        }
        "Current File".into()
    }

    // ---------------------------------------------------------------- popup

    pub fn open_popup(&mut self) {
        self.popup = Some(Popup { query: String::new(), selected: 0, scroll: 0, results: Vec::new() });
        self.focus = Focus::Popup;
        self.filter_popup();
    }

    pub fn filter_popup(&mut self) {
        let Some(p) = self.popup.as_mut() else { return };
        let files = self.files.lock();
        let q: Vec<char> = p.query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
        let mut scored: Vec<(i32, usize)> = Vec::new();
        if q.is_empty() {
            // Recently opened files first, like IDEA's Recent Files.
            p.results = self.docs.iter().filter_map(|d| d.doc.path.as_ref()).filter_map(|path| files.binary_search(path).ok()).collect();
            p.selected = 0;
            p.scroll = 0;
            return;
        }
        for (i, f) in files.iter().enumerate() {
            let name = f.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            if let Some(s) = fuzzy(&name, &q) {
                scored.push((s, i));
            }
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| files[a.1].as_os_str().len().cmp(&files[b.1].as_os_str().len())));
        scored.truncate(500);
        p.results = scored.into_iter().map(|(_, i)| i).collect();
        p.selected = 0;
        p.scroll = 0;
    }

    pub fn accept_popup(&mut self) {
        let path = self.popup.as_ref().and_then(|p| p.results.get(p.selected).copied()).and_then(|i| self.files.lock().get(i).cloned());
        self.popup = None;
        self.focus = if self.docs.is_empty() { Focus::Tree } else { Focus::Editor };
        if let Some(p) = path {
            self.open_file(&p);
        }
    }
}

pub use crate::model::fuzzy_score as fuzzy;

/// The configured shell (Settings > Tools > Terminal) running one command line.
pub fn shell_command(line: &str) -> (PathBuf, Vec<String>) {
    let shell = crate::state::get("terminal.shell").unwrap_or_default();
    let lower = shell.to_lowercase();
    if lower.contains("powershell") || lower.contains("pwsh") {
        (PathBuf::from(shell), vec!["-NoProfile".into(), "-NoLogo".into(), "-Command".into(), line.to_string()])
    } else if lower.contains("bash") || lower.ends_with("sh") || lower.ends_with("sh.exe") {
        (PathBuf::from(shell), vec!["-lc".into(), line.to_string()])
    } else if cfg!(windows) {
        (PathBuf::from(if shell.is_empty() { "cmd".to_string() } else { shell }), vec!["/C".into(), line.to_string()])
    } else {
        (PathBuf::from("sh"), vec!["-c".into(), line.to_string()])
    }
}

/// "YYYY-MM-DD" local date.
pub fn local_date() -> String {
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay)
}

/// "HH:MM" local time for notifications.
pub fn local_time() -> String {
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:02}:{:02}", st.wHour, st.wMinute)
}

fn read_branch(dir: &Path) -> Option<String> {
    let head = std::fs::read_to_string(dir.join(".git").join("HEAD")).ok()?;
    let head = head.trim();
    Some(head.strip_prefix("ref: refs/heads/").map(str::to_owned).unwrap_or_else(|| head.chars().take(8).collect()))
}

pub fn dunce_canonical(p: &Path) -> PathBuf {
    match std::fs::canonicalize(p) {
        Ok(c) => {
            let s = c.to_string_lossy();
            match s.strip_prefix(r"\\?\") {
                Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
                _ => c,
            }
        }
        Err(_) => p.to_path_buf(),
    }
}
