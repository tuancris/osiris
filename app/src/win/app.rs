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
    pub pinned:bool,
    pub secondary:u64,
    pub snapshots:std::collections::VecDeque<(String,ropey::Rope)>,
    pub blame:Option<(u64,Vec<String>)>,
    pub doc: Document,
    pub lang: LanguageId,
    pub lang_name: String,
    pub comment: String,
    pub hl: Highlights,
    /// A page that isn't a file (`agent:home`, `agent:<task id>`), painted by its tool.
    pub page: Option<String>,
}

impl OpenDoc {
    /// The tab's title: the file name, or the page's own.
    pub fn tab_title(&self, app: &App) -> String {
        match &self.page {
            Some(p) if super::whatsnew::is_page(p) => super::whatsnew::tab_title(p),
            Some(p) => super::agents::tab_title(app, p),
            None => self.doc.title(),
        }
    }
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
    MenuTitle(usize),
    /// Search Everywhere's check box, Text toggles and links.
    SearchOpt(u8),
    ProjectWidget,
    Branch,
    RunConfig,
    Run,
    Debug,
    Stop,
    Search,
    Settings,
    NewTask,
    NewTaskMenu,
    Minimize,
    Maximize,
    Close,
    Stripe(Tool),
    PanelHeader(Tool),
    ProjLocate,
    ProjExpand,
    ProjCollapse,
    PanelHide(Tool),
    /// The ⋮ button and the empty part of a tool window's header.
    ToolOptions(Tool),
    ToolHeader(Tool),
    TreeRow(usize),
    TreeArea,
    /// The name field of a row being renamed.
    TreeEdit,
    OtherPane(usize),
    SearchTab(usize),
    /// The Debug window: `debug_view` ids of its toolbar, fields, scroll bars and splitter.
    Dbg(u8),
    /// A debug session's tab (`usize::MAX`: the shown session) and its close button.
    DebugSession(usize),DebugClose(usize),DebugConsole(bool),RunTab(usize),CloseRun(usize),RunTop,RunFollow,ClearRun,RunDebug,RunStep(bool),RunMore,RunBar(u8),RunWidgetMore,RunPage(usize),
    Tab(usize),
    TabClose(usize),
    EditorText,
    EditorHScroll(usize),
    EditorVScroll,
    ConsoleVScroll,
    /// The console find bar: 0 field, 1-3 options, 4 previous, 5 next, 6 close.
    ConsoleFind(u8),
    /// Folds or unfolds a long command line.
    ConsoleFold,
    /// The Project tree scrollbar track: dragging the thumb scrolls the tree.
    TreeVScroll,
    BottomRerun,
    BottomStop,
    Console,
    ConsoleInput,
    /// The mouse hover popup over the editor (documentation or a debug value).
    HoverPopup,
    /// The suggestion list and the links of the hover card (`assist.rs`).
    Assist(u16),
    SplitProject,
    SplitBottom,
    StatusCrumb(usize),
    StatusPos,
    StatusSep,
    StatusEnc,
    StatusIndent,
    /// Editor furniture (`chrome.rs`): tab-strip buttons, inspections, status items.
    Chrome(u32),
    Gutter,
    PopupRow(usize),
    DebugThread,DebugFrame(usize),
    DebugVar(usize),
    DebugVarArrow(usize),
    DebugVarShow(usize),
    Problem(usize),
    /// Problems: 0-1 tabs, 2-3 previous/next, 4-5 expand/collapse all, 6-8 severities.
    ProblemAct(u8),
    PopupInput,
    FindBar,
    FindClose,
    FindReplace,
    /// A file:line reference in a console (index into `console_links`).
    ConsoleLink(u16),
    WebLink(usize),
    /// 0 Match Case, 1 Words, 2 Regex, 3 toggle the replace row, 4 Preserve Case.
    FindOpt(u8),
    /// 0 previous, 1 next, 2 Replace, 3 Replace All, 4 Exclude, 5 clear.
    FindAct(u8),
    WelcomeOpen,
    StartPage(usize),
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
    /// Move (`FRAME_MOVE`) or resize edges (`FRAME_L|T|R|B`) of a framed dialog.
    DialogFrame(u8),
    BalloonAction(u16),
    BalloonClose,
    Balloon,
    /// A clickable area of a non-agent editor page (What's New).
    Page(u32),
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
    DialogFrame { edges: u8, x0: f32, y0: f32, r0: R },
    ConsoleThumb { grab: f32 },
    DebugThumb { vars: bool, grab: f32 },
    DebugSplit { x0: f32, w0: f32 },
    TreeThumb { grab: f32 },
    TreeMove { x0: f32, y0: f32 },
    ConsoleSelect,
    HThumb { index: usize, grab: f32 },
    VThumb { y0: f32, s0: f32 },
}

/// Search Everywhere / Go to File popup.
pub struct Popup {
    pub extra_title:Option<&'static str>,
    pub discovery:Option<std::sync::mpsc::Receiver<Vec<(String,PathBuf)>>>,
    pub tab:usize,
    pub extras:Vec<(String,String,Action,Option<(PathBuf,usize)>,bool)>,
    pub indexed:bool,
    pub scanned:bool,
    pub scan_cancel:ide_core::CancellationToken,
    semantic_start:Option<usize>,
    pub semantic_query:Option<String>,
    pub symbols:Option<std::sync::mpsc::Receiver<Vec<(String,PathBuf,usize,bool)>>>,
    pub query: String,
    /// What is typed, with its caret; `query` follows it.
    pub field: super::ui::TextField,
    pub input: R,
    /// Extras that cannot run now, listed with "Include disabled actions".
    pub off: std::collections::HashSet<usize>,
    pub disabled: bool,
    pub icons: HashMap<usize, crate::icons::Icon>,
    /// Text tab: Match Case, Words, Regex.
    pub options: [bool; 3],
    pub text: Option<crate::model::nav::search::Session>,
    pub text_error: Option<String>,
    pub text_rows: Vec<(PathBuf, String, crate::model::nav::search::LineHit)>,
    pub colors: super::search::LineColors,
    pub selected: usize,
    pub scroll: usize,
    pub results: Vec<usize>,
}

impl Popup {
    fn empty()->Self { Popup {extra_title:None,discovery:None,tab:0,extras:Vec::new(),indexed:false,scanned:false,scan_cancel:ide_core::CancellationToken::new(),semantic_start:None,semantic_query:None,symbols:None,query: String::new(),field:Default::default(),input:R::default(),off:Default::default(),disabled:false,icons:Default::default(),options:[false;3],text:None,text_error:None,text_rows:Vec::new(),colors:Default::default(), selected: 0, scroll: 0, results: Vec::new() } }
    /// `query` may be set by code; the field then shows it.
    pub fn sync(&mut self){if self.field.text!=self.query{self.field.set(self.query.clone());}}
    // Only the tail belongs to the current language-server query.
    fn clear_semantic(&mut self) {
        if let Some(start) = self.semantic_start.take() {
            self.extras.truncate(start);
        }
    }

    pub fn merge_symbols(&mut self, items:Vec<(String,PathBuf,usize,bool)>, root:Option<&std::path::Path>, semantic:bool) {
        let split = self.semantic_start.unwrap_or(self.extras.len());
        let tail = if !semantic { self.extras.split_off(split) } else { Vec::new() };
        let mut seen = std::collections::HashSet::new();
        let mut added = Vec::with_capacity(items.len());
        for (name,_,_,dest,_) in &self.extras {
            if let Some((path,line))=dest { seen.insert((path,*line,name.as_str())); }
        }
        for (name,path,line,_) in &items {
            added.push(seen.insert((path,*line,name.as_str())));
        }
        if semantic { self.semantic_start.get_or_insert(split); }
        let keep:Vec<_> = tail.iter().map(|(name,_,_,dest,_)|dest.as_ref()
            .is_none_or(|(path,line)| !seen.contains(&(path,*line,name.as_str())))).collect();
        drop(seen);
        for ((name,path,line,class),unique) in items.into_iter().zip(added) {
            if unique {
                let rel=root.and_then(|r|path.strip_prefix(r).ok()).unwrap_or(&path);
                self.extras.push((name,format!("{}:{}",rel.display(),line+1),Action::None,Some((path,line)),class));
            }
        }
        if !semantic && self.semantic_start.is_some() {
            self.semantic_start=Some(self.extras.len());
            self.extras.extend(tail.into_iter().zip(keep).filter_map(|(row,keep)|keep.then_some(row)));
        }
    }
}

impl Drop for Popup{fn drop(&mut self){self.scan_cancel.cancel();}}

pub struct App {
    pub hwnd: HWND,
    pub clip_history:std::collections::VecDeque<String>,
    pub menu_history:super::actions::more::History,
    pub macros:super::macros::Recording,
    pub deploy: super::deploy::Jobs,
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
    pub tree_anchor: Option<usize>,
    pub tree_scroll: f32,
    pub branch: Option<String>,
    /// Repository the toolbar branch belongs to; Git actions run there (the project folder may
    /// only contain repositories). `None` = the project folder.
    pub vcs_root: Option<PathBuf>,
    pub git_colors:HashMap<PathBuf,u32>,

    pub docs: Vec<OpenDoc>,
    pub refactor: super::refactor::Refactor,
    pub annotation:Option<std::sync::mpsc::Receiver<(PathBuf,u64,Result<Vec<String>,String>)>>,
    pub selected_tabs:std::collections::HashMap<u64,PathBuf>,
    pub split: Option<std::collections::BTreeMap<u64,bool>>,
    pub other_rect:R,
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
    pub dlg: super::dialog_focus::State,
    /// Dialogs under `dialog`, with their geometry; `dialog_child` is one being opened.
    pub dialog_stack: Vec<(Box<dyn Dialog>, Option<R>)>,
    pub dialog_child: Option<Box<dyn Dialog>>,
    pub prelaunch: Option<super::beforelaunch::Pending>,
    pub focus_before_dialog: Option<Focus>,
    /// Where the user moved/resized the open dialog; `None` = centred at its preferred size.
    pub dialog_rect: Option<R>,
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
    pub tree_clipboard: Option<(Vec<PathBuf>, bool)>,
    pub project_menu_state: super::actions::ProjectMenuState,
    /// Folder chosen with "Find in Files" on a Project view row.
    pub find_scope: Option<Vec<PathBuf>>,

    pub hits: Vec<(R, Hit)>,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
    pub drag: Drag,
    pub mouse: (f32, f32),

    pub runner: Runner,
    pub debug_console:bool,
    pub run_tab:usize,
    pub run_page:usize,
    pub run_horizontal:f32,
    pub closed_history:std::collections::VecDeque<(PathBuf,std::collections::VecDeque<(String,ropey::Rope)>)>,
    pub sessions:Vec<Runner>,
    pub past_runs:Vec<(String,Arc<Vec<(crate::model::run::Stream,String)>>)> ,
    pub terminal: Runner,
    pub console_thumb: (f32, f32, f32), // top, height, maximum scroll
    pub editor_thumbs: std::collections::HashMap<usize,(f32,f32,f32)>,
    pub tree_thumb: (f32, f32, f32), // top, height, maximum scroll
    pub console_scroll: f32,
    pub con: super::console_view::ConsoleUi,
    pub dbg: super::debug_view::DebugUi,
    pub recent: super::search::recent::Recent,
    pub proj: super::project_view::ProjectUi,
    pub console_follow: bool,
    pub console_view: Option<super::console_sel::ConsoleView>,
    pub console_sel: Option<super::console_sel::ConsoleSel>,
    /// Line being typed into the running program's stdin from the Run console.
    pub run_input: String,
    pub mouse_hover: Option<super::hover::MouseHover>,

    pub term_history: Vec<String>,

    pub find: Option<super::find::FindBar>,
    pub problems: super::problems::Problems,
    pub nav: super::find::NavHistory,
    pub web_links: Vec<String>,
    pub pressed_url: Option<String>,
    pub console_links: Vec<(PathBuf, usize)>,
    pub popup: Option<Popup>,
    pub files: Arc<parking_lot::Mutex<Vec<PathBuf>>>,
    pub files_ready: bool,

    pub caret_on: bool,
    pub last_input: Option<std::time::Instant>,
    manual_reload:bool,
    disk_updates: Option<std::sync::mpsc::Receiver<(u64,Option<(std::time::SystemTime,u64)>,Document)>>,
    pub last_click: (Instant, f32, f32, u32),
    pub alt_menu_pending: bool,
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
            tree_anchor: None,
            tree_scroll: 0.0,
            clip_history:Default::default(),menu_history:Default::default(),macros:Default::default(),deploy:Default::default(),branch: None, vcs_root: None, git_colors: HashMap::new(),
            docs: Vec::new(),
            refactor:Default::default(),annotation:None,selected_tabs:Default::default(),split:None,other_rect:R::default(),
            active: 0,
            tab_scroll: 0.0,
            focus: Focus::Tree,
            left_tool: Some(Tool::Project),
            right_tool: None,
            bottom_tool: None,
            project_w: 240.0,
            right_w: crate::state::get("right_w").and_then(|v| v.parse().ok()).unwrap_or(360.0),
            bottom_h: 280.0,
            stripe_extra: {super::tool_chrome::load_anchors();crate::state::get("stripe_extra").map(|v| v.split(',').filter_map(Tool::from_key).collect()).unwrap_or_default()},
            panels: HashMap::new(),
            menu: None,
            dialog: None,
            dlg: Default::default(),
            dialog_stack: vec![],
            dialog_child: None,
            prelaunch: None,
            focus_before_dialog: None,
            dialog_rect: None,
            pending_action: None,
            notices: Vec::new(),
            balloon: None,
            zen: false,
            distraction_free: false,
            full_screen: false,
            last_ctrl: None,
            tree_clipboard: None,
            project_menu_state: Default::default(),
            find_scope: None,
            hits: Vec::new(),
            hover: None,
            pressed: None,
            drag: Drag::None,
            mouse: (0.0, 0.0),
            debug_console:false,run_tab:0,run_page:0,run_horizontal:0.,closed_history:Default::default(),sessions:vec![],past_runs:Vec::new(),runner: Runner::new(),
            terminal: Runner::new(),
            console_thumb: (0., 0., 0.),
            editor_thumbs: Default::default(),
            tree_thumb: (0., 0., 0.),
            console_scroll: 0.0,
            con: Default::default(),
            dbg: Default::default(),
            recent: Default::default(),
            proj: Default::default(),
            console_follow: true,
            console_view: None,
            console_sel: None,
            run_input: String::new(),
            mouse_hover: None,

            term_history: Vec::new(),
            find: None,
            problems: Default::default(),
            nav: Default::default(),
            web_links: Vec::new(),
            pressed_url: None,
            console_links: Vec::new(),
            popup: None,
            files: Arc::default(),
            files_ready: false,
            caret_on: true, last_input: None, manual_reload:false, disk_updates: None,
            last_click: (Instant::now(), -100.0, -100.0, 0),
            alt_menu_pending:false,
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

    pub fn refresh_title(&self) {
        self.update_title();
    }

    pub fn project_label(&self)->String {
        let Some(p)=self.project.as_ref() else{return "Open Project".into()};
        crate::state::get(&format!("project.name.{}",p.display())).filter(|s|!s.is_empty()).unwrap_or_else(||p.file_name().unwrap_or_default().to_string_lossy().into_owned())
    }

    pub fn update_title(&self) {
        let mut t = String::new();
        if self.project.is_some() {
            t.push_str(&self.project_label());
            if let Some(d) = self.doc() {
                t.push_str(" – ");
                if crate::state::options().appearance.full_path_in_title && let Some(path)=&d.doc.path {
                    t.push_str(&path.to_string_lossy());
                } else { t.push_str(&d.tab_title(self)); }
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
        if !self.save_before_leaving() { return; }
        self.deploy=Default::default();
        self.menu_history=Default::default();
        self.nav=Default::default();
        let dir = dunce_canonical(dir);
        let mut root = Node::new(dir.clone(), true);
        root.toggle();
        self.tree = Some(root);
        if self.project.as_ref()!=Some(&dir) {
            self.panels.remove(&Tool::Agents);
            super::agents::hub::shutdown();
        }
        self.project = Some(dir.clone());
        self.tree_clipboard=None;self.proj=Default::default();self.con=Default::default();
        self.load_tree_marks();
        crate::state::load_options(Some(&dir));
        self.apply_editor_font();
        self.find_scope = None;
        for tool in super::panels::EXTRA { self.panels.remove(&tool); }
        for tool in [Tool::DatabaseOutput, Tool::PythonConsole, Tool::PythonPackages, Tool::UnitTests] {
            self.panels.remove(&tool);
        }
        self.ide.bookmarks.clear();
        self.ide.line_text.clear();
        self.ide.breakpoints = crate::model::bp::load(&dir);
        self.ide.diags.clear();
        self.ide.lsp.clear();
        self.ide.lsp_failed.clear();
        self.ide.nav_events.clear();
        self.panels.retain(|_, p| !p.as_any().is::<super::panels::Nav>());
        self.tree_anchor = None; self.tree_sel = 0;
        self.tree_scroll = 0.0;
        self.popup=None;self.closed_history.clear();self.stop_runs();self.stop_debug_sessions();self.sessions.clear();self.runner=Runner::new();self.past_runs.clear();self.debug_console=false;self.run_tab=0;self.annotation=None;self.split=None;
        self.docs.clear();
        self.active = 0;
        self.branch = read_branch(&dir);
        self.vcs_root = None;
        self.git_colors.clear();
        self.panels.remove(&Tool::Commit);
        self.panels.remove(&Tool::Git);
        // Always look for repositories in the background: the project folder itself may not be
        // one while folders below it are (e.g. an Odoo workspace holding several add-on repos).
        // The first status result sets `branch`, which puts Commit and Git on the stripes.
        self.with_panel(Tool::Commit,|p,a|p.opened(a));
        self.left_tool = Some(Tool::Project);
        self.focus = Focus::Tree;
        self.refresh_rows();
        self.index_files();
        self.update_title();
        crate::state::remember_project(&dir);
    }

    pub fn tree_range(&self) -> std::ops::RangeInclusive<usize> {
        let anchor = self.tree_anchor.unwrap_or(self.tree_sel);
        anchor.min(self.tree_sel)..=anchor.max(self.tree_sel)
    }

    pub fn select_tree_row(&mut self, i: usize, extend: bool) {
        self.tree_anchor = extend.then_some(self.tree_anchor.unwrap_or(self.tree_sel));
        self.tree_sel = i;
        self.scroll_tree_to_sel();
    }

    pub fn refresh_rows(&mut self) {
        self.tree_anchor = None;
        self.rows = self.tree.as_ref().map(|t| t.rows()).unwrap_or_default();
        self.filter_tree_rows();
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
        if row.nested {
            let idx=row.index.clone();
            if let Some(n)=self.tree.as_mut().and_then(|t|t.at_mut(&idx)){n.expanded=open;}
            self.refresh_rows();
        }else if row.is_dir && row.expanded != open {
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
        self.tree_anchor = None; self.tree_sel = 0;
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
            self.tree_anchor = None; self.tree_sel = i;
            self.left_tool = Some(Tool::Project);
            self.scroll_tree_to_sel();
        }
    }

    pub fn scroll_tree_to_sel(&mut self) {
        let row_h = self.project_row_height();
        let view_h = (self.height - self.layout().editor.y - 32.0 - 41.0 - 8.0 - if self.bottom_tool.is_some() { self.bottom_h + 6.0 } else { 0.0 }).max(row_h);
        let y = self.tree_sel as f32 * row_h;
        if y < self.tree_scroll {
            self.tree_scroll = y;
        } else if y + row_h > self.tree_scroll + view_h {
            self.tree_scroll = y + row_h - view_h;
        }
    }

    pub(super) fn index_files(&mut self) {
        let Some(root) = self.project.clone() else { return };
        self.files_ready = false;
        self.files=Arc::default();
        let files=self.files.clone();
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

    pub fn reset_saved_language(&mut self) {
        let Some(d)=self.doc_mut() else{return};
        let Some(p)=d.doc.path.as_ref() else{return};
        let lang=languages().detect(p,Some(&d.doc.line_text(0)));
        d.lang_name=languages().name(&lang);
        d.comment=languages().line_comment(&lang);
        d.hl=Highlights::compute(&lang,&d.doc.rope,d.doc.version);
        d.lang=lang;
        d.blame=None;
        d.snapshots.clear();
    }

    pub fn open_file(&mut self, path: &Path) {
        let origin = self.here().filter(|p| p.path != path);
        self.open_without_history(path);
        if self.doc().is_some_and(|d| d.doc.path.as_deref() == Some(path))
            && let Some(point) = origin
        {
            self.nav.push(point);
        }
    }

    pub(super) fn open_without_history(&mut self, path: &Path) {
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
            let mut snapshots=self.closed_history.iter().position(|(p,_)|Some(p)==doc.path.as_ref())
                .and_then(|i|self.closed_history.remove(i)).map(|(_,s)|s).unwrap_or_default();
            if doc.rope.len_bytes()<=512*1024{snapshots.push_front((local_time(),doc.rope.clone()));snapshots.truncate(8);}
            let od = OpenDoc { pinned:false,secondary:self.tab_group(),snapshots,blame:None,lang_name: languages().name(&lang), comment: languages().line_comment(&lang), lang, doc, hl, page: None };
            // IDEA opens a new tab right after the current one.
            let tabs = &crate::state::options().editor.tabs;
            let at = if tabs.sort_alphabetically {
                let key = od.doc.title().to_lowercase();
                self.docs.iter().position(|d| d.doc.title().to_lowercase()>key).unwrap_or(self.docs.len())
            } else if tabs.open_at_end || self.docs.is_empty() { self.docs.len() } else { self.active + 1 };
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
            if let Err(e)=self.docs[i].doc.save(){self.flash(format!("Could not save: {e}"));return}
            persist_previous(&self.docs[i]);
        }
        let d=self.docs.remove(i);
        if let Some(path)=d.doc.path{
            self.closed_history.push_front((path,d.snapshots));
            let mut bytes=0;
            self.closed_history.retain(|(_,s)|{bytes+=s.iter().map(|(_,r)|r.len_bytes()).sum::<usize>();bytes<=8*1024*1024});
            self.closed_history.truncate(64);
        }
        if self.active >= self.docs.len() {
            self.active = self.docs.len().saturating_sub(1);
        } else if i < self.active || (i==self.active && i>0 && crate::state::options().editor.tabs.activate_on_close=="left") {
            self.active -= 1;
        }
        if self.docs.is_empty() {
            self.focus = Focus::Tree;
        }
        self.update_title();
    }

    pub fn check_external_files(&mut self) {
        self.disk_updates = None;
        if !crate::state::options().files.sync_on_focus {return;}
        self.reload_tree_files();self.manual_reload=false;
    }
    pub fn reload_tree_files(&mut self){
        self.manual_reload=true; self.disk_updates=None;
        let files: Vec<_> = self.docs.iter().filter(|d| !d.doc.dirty()).filter_map(|d|
            Some((d.doc.path.clone()?,d.doc.version,d.doc.disk_stamp))
        ).collect();
        if files.is_empty(){return;}
        let notify = self.notify();
        let (tx,rx) = std::sync::mpsc::sync_channel(1);
        self.disk_updates = Some(rx);
        std::thread::spawn(move || {
            for (path,version,stamp) in files {
                if let Some(current) = Document::stamp(&path)
                    && Some(current) != stamp && current.1 <= 64*1024*1024
                    && let Ok(doc) = Document::open(&path)
                {
                    if tx.send((version,stamp,doc)).is_err(){return;}
                    notify();
                }
            }
        });
    }

    pub fn poll_disk(&mut self) {
        self.poll_project_job();
        while let Some((version,stamp,mut fresh)) = self.disk_updates.as_ref().and_then(|r|r.try_recv().ok()) {
            if !self.manual_reload && !crate::state::options().files.sync_on_focus {continue;}
            if let Some(d) = self.docs.iter_mut().find(|d| d.doc.path==fresh.path)
                && d.doc.version==version && d.doc.disk_stamp==stamp && !d.doc.dirty()
            {
                fresh.indent = d.doc.indent.clone();
                if d.doc.sync_disk(fresh) {
                    d.hl = Highlights::compute(&d.lang,&d.doc.rope,d.doc.version);
                    d.blame = None;
                    self.lsp_sync();
                }
            }
        }
    }

    pub(super) fn save_before_leaving(&mut self) -> bool {
        self.save_all();
        !self.docs.iter().any(|d| d.page.is_none() && d.doc.path.is_some() && d.doc.dirty())
    }

    pub fn save_all(&mut self) {
        self.with_dialog(|d, a| d.flush(a));
        let mut failed = Vec::new();
        for d in &mut self.docs {
            if !d.doc.dirty(){continue}
            if let Err(e)=d.doc.save(){failed.push(format!("{}: {e}",d.doc.title()));}
            else if d.doc.path.is_some() && d.doc.rope.len_bytes()<=512*1024{
                persist_previous(d);
                d.snapshots.push_front((local_time(),d.doc.rope.clone()));
                d.snapshots.truncate(8);
            }
        }
        if !failed.is_empty() {
            super::sys::warn(self.hwnd, "Osiris", &format!("Could not save:\n{}", failed.join("\n")));
        }
        self.rehighlight();
        if !self.ide.lsp.is_empty() {self.lsp_sync();}
        self.lsp_saved();
        if self.branch.is_some() && self.left_tool==Some(Tool::Commit){
            self.with_panel(Tool::Commit,|p,a|p.opened(a));
        }
    }

    pub fn rehighlight(&mut self) {
        self.save_moved_lines();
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
            ["odoo-bin", "odoo/odoo-bin"]
                .into_iter()
                .map(|path| project.join(path))
                .find(|path| path.is_file())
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
        self.archive_run();self.runner.start_opts(title, prog, args, &cwd, &[], true, self.notify());
        self.bottom_tool = Some(Tool::Run);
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
        if self.project.as_ref().is_some_and(|p| p.join("odoo-bin").is_file() || p.join("odoo/odoo-bin").is_file()) {
            return "odoo-bin".into();
        }
        "Current File".into()
    }

    // ---------------------------------------------------------------- popup

    /// Whether a run named `title` is live, in the foreground or in the background.
    pub fn run_live(&self,title:&str)->bool{
        std::iter::once(&self.runner).chain(&self.sessions).any(|r|r.is_running()&&r.console.lock().title==title)
    }
    /// Stops only the runs named `title`. With `discard` (Rerun) their tabs are dropped too,
    /// so the restarted run replaces them instead of running beside a dying copy.
    pub fn stop_run_named(&mut self,title:&str,discard:bool){
        let named=|r:&Runner|r.console.lock().title==title;
        for r in std::iter::once(&self.runner).chain(&self.sessions).filter(|r|named(r)){r.stop();}
        if discard{
            self.sessions.retain(|r|!named(r));
            if named(&self.runner){self.runner=Runner::new();}
            self.run_tab=0;
        }
    }
    pub fn stop_runs(&self){
        self.runner.stop();
        for s in &self.sessions{s.stop();}
    }
    pub fn close_run(&mut self, index: usize, confirmed: bool) {
        let live = self.sessions.len();
        if index > live + self.past_runs.len() { return; }
        if index <= live {
            let run = if index == 0 { &self.runner } else { &self.sessions[index-1] };
            if run.is_running() && !confirmed {
                let console = run.console.clone();
                let msg = format!("Stop '{}' and close its console?", console.lock().title);
                self.open_dialog(Box::new(super::dialogs::ConfirmDialog::new("Close Run", &msg, "Stop and Close", move |app| {
                    let pos = std::iter::once(&app.runner).chain(&app.sessions)
                        .position(|r| Arc::ptr_eq(&r.console, &console));
                    if let Some(i) = pos { app.close_run(i, true); }
                })));
                return;
            }
            run.stop();
            if index != 0 {
                self.sessions.remove(index-1);
            } else if live > 0 {
                self.runner = self.sessions.remove(0);
            } else {
                self.runner = Runner::new();
                if !self.past_runs.is_empty() {
                    let (title, lines) = self.past_runs.remove(0);
                    let mut c = self.runner.console.lock();
                    c.title = title;
                    c.lines = Arc::unwrap_or_clone(lines);
                }
            }
        } else {
            self.past_runs.remove(index-live-1);
        }
        if self.run_tab == index {
            self.run_tab = 0;
            self.run_horizontal = 0.;
            self.run_page = 0;
            self.console_follow = true;
        } else if self.run_tab > index {
            self.run_tab -= 1;
        }
        self.console_links.clear();
    }

    pub fn rerun_console(&mut self) { self.rerun_console_as(false) }

    /// Rerun the console's configuration, or (RunView's Debug button) start it again under the debugger.
    pub fn rerun_console_as(&mut self, debug: bool) {
        let title = if self.run_tab == 0 {
            self.runner.console.lock().title.clone()
        } else if let Some((name,_)) = self.past_runs.get(self.run_tab.saturating_sub(1+self.sessions.len())) {
            name.clone()
        } else { return };
        let Some(project) = self.project.as_ref() else { return };
        let name = title.strip_suffix(" (tail)").unwrap_or(&title);
        let configs = crate::model::runconfig::load(Some(project));
        let mut matches = configs.iter().enumerate().filter(|(_,c)|c.name==name);
        let config = matches.next().map(|(i,_)|i);
        if matches.next().is_some() || (config.is_none() && name != self.run_title()) {
            self.flash("Select the original run configuration first");
            return;
        }
        if self.run_live(name) && (self.run_tab != 0 || !self.runner.is_running()) {
            self.flash("Switch to the running console to restart it");
            return;
        }
        if self.run_tab == 0 && self.runner.is_running() {
            self.runner.stop();
            self.runner = Runner::new();
        }
        if let Some(i) = config { self.run_config(i,debug); } else if debug { self.run_selected(true); } else { self.run_current(); }
    }

    pub fn archive_run(&mut self){
        self.run_tab=0;self.run_page=0;self.run_horizontal=0.;self.console_follow=true;
        self.sessions.retain(|s|s.is_running());
        if self.runner.is_running(){
            self.sessions.push(std::mem::replace(&mut self.runner,Runner::new()));
            return
        }
        let c=self.runner.console.lock();
        if c.title.is_empty() || c.lines.is_empty() || c.running{return}
        let mut bytes=0;
        let mut tail:Vec<_>=c.lines.iter().rev().take(1500).take_while(|(_,s)|{bytes+=s.len();bytes<=256*1024}).cloned().collect();
        tail.reverse();
        if !tail.is_empty(){
            let title=if tail.len()<c.lines.len(){format!("{} (tail)",c.title)}else{c.title.clone()};
            let old=Arc::as_ptr(&self.runner.console) as *const u8 as usize;
            let tail=Arc::new(tail);let id=Arc::as_ptr(&tail) as *const u8 as usize;
            // The saved log takes the tab's place and pin; pinned logs are never dropped.
            for o in self.con.order.iter_mut().filter(|o|**o==old){*o=id;}
            if self.con.pinned.remove(&old){self.con.pinned.insert(id);}
            drop(c);
            self.past_runs.insert(0,(title,tail));
            let mut n=0;let pinned=&self.con.pinned;
            self.past_runs.retain(|(_,l)|pinned.contains(&(Arc::as_ptr(l) as *const u8 as usize))||{n+=1;n<=3});
        }
    }
    pub fn show_history(&mut self){
        use super::diff::{DiffRequest,DiffSide,DiffSet,open_diff};
        let Some(d)=self.doc() else{return};
        let Some(path)=d.doc.path.clone() else{return};
        let mut files=Vec::new();
        let mut history=d.snapshots.clone();
        if let Some(dir)=history_dir(&path){
            // Up to 8 saved revisions from disk on top of this session's in-memory ones.
            let mut from_disk=0;
            for file in history_files(&dir){
                if from_disk>=8{break}
                if file.symlink_metadata().is_ok_and(|m|m.is_file() && m.len()<=512*1024) && let Ok(text)=std::fs::read_to_string(&file) && text.len()<=512*1024{
                    let rope=ropey::Rope::from_str(&text);
                    if history.iter().any(|(_,v)|v==&rope){continue}
                    let stamp=history_label(&file).unwrap_or_else(||"Previous revision".into());
                    history.push_back((stamp,rope));
                    from_disk+=1;
                }
            }
        }
        for (i,(stamp,rope)) in history.iter().enumerate(){
            let right=if i==0{&d.doc.rope}else{&history[i-1].1};
            if right==rope || right.len_bytes()>512*1024{continue}
            files.push(DiffRequest{path:path.clone(),
                left:DiffSide{title:stamp.clone(),text:rope.to_string()},
                right:DiffSide{title:if i==0{"Current".into()}else{history[i-1].0.clone()},text:right.to_string()},right_editable:i==0});
        }
        if files.is_empty(){self.flash("No local changes (512 KB per snapshot)");return}
        open_diff(self,DiffSet{title:"Local History".into(),files,selected:0});
    }
    pub fn annotate(&mut self){
        let Some(d)=self.doc_mut() else{return};
        if d.blame.take().is_some_and(|(v,_)|v==d.doc.version){return}
        let Some(path)=d.doc.path.clone() else{return};
        if d.doc.rope.len_bytes()>2*1024*1024 || d.doc.line_count()>50000{self.flash("Annotation limit: 2 MB or 50,000 lines");return}
        let version=d.doc.version;
        let contents=d.doc.rope.clone();
        let (tx,rx)=std::sync::mpsc::channel();
        self.annotation=Some(rx);
        let notify=self.notify();
        std::thread::spawn(move||{
            let Some(dir)=path.parent() else{return};
            let name=path.file_name().unwrap_or_default().to_string_lossy();
            let data=super::vcs::git::git_with(dir,&["blame","--line-porcelain","--contents","-","--",&name],&[],Some(&contents.to_string()))
                .map(|text|parse_annotations(&text));
            let _=tx.send((path,version,data));notify();
        });
    }
    pub fn poll_annotation(&mut self){
        let Some(rx)=&self.annotation else{return};
        let Ok((path,version,data))=rx.try_recv() else{return};
        self.annotation=None;
        match data{
            Ok(lines)=>if let Some(d)=self.docs.iter_mut().find(|d|d.doc.path.as_ref()==Some(&path)&&d.doc.version==version){d.blame=Some((version,lines));},
            Err(e)=>self.flash(e)
        }
    }
    /// The group a new tab joins: the active tab's, or when that group has since been split,
    /// its first visible descendant. A tab in a split (non-leaf) group would have no tab row
    /// and be painted over every pane.
    pub fn tab_group(&self)->u64{
        let Some(tree)=&self.split else{return 1};
        let mut g=self.doc().map_or(1,|d|d.secondary);
        while tree.contains_key(&g)&&g<1<<40{g*=2;}
        g
    }
    pub fn split_editor(&mut self,down:bool){
        if self.doc().is_none_or(|d|d.doc.path.is_none()){return}
        if self.split.is_none(){self.selected_tabs.clear();for d in &mut self.docs{d.secondary=1;}}
        let group=self.docs[self.active].secondary;
        if group>=1<<30{return}
        let Some(next)=(0..self.docs.len()).rev().find(|&i|i!=self.active&&self.docs[i].secondary==group&&self.docs[i].doc.path.is_some()) else{self.flash("Open another file in this group first");return};
        self.split.get_or_insert_default().insert(group,down);
        for d in &mut self.docs{if d.secondary==group{d.secondary=group*2;}}
        self.docs[self.active].secondary+=1;
        self.active=next;
        self.focus=Focus::Editor;
        self.refresh_title();
    }
    pub fn open_popup(&mut self) {
        fn flatten(items:Vec<super::menu::MenuItem>,group:&str,p:&mut Popup){
            for m in items{
                if m.separator{continue}
                if !m.children.is_empty(){flatten(m.children,&m.label,p);}
                else{
                    if !m.enabled||m.action==Action::None{p.off.insert(p.extras.len());}
                    if let Some(i)=m.icon{p.icons.insert(p.extras.len(),i);}
p.extras.push((m.label,format!("{group}   {}",m.shortcut),m.action,None,false));}
            }
        }
        let mut popup=Popup::empty();
        flatten(self.main_menu(),"",&mut popup);
        self.popup=Some(popup);
        self.focus = Focus::Popup;
        self.filter_popup();
    }

    pub fn poll_catalog(&mut self){
        self.poll_text();
        let Some(p)=&mut self.popup else{return};
        if let Some(rx)=&p.symbols && let Ok(batch)=rx.try_recv(){
            p.symbols=None;
            p.merge_symbols(batch,self.project.as_deref(),false);
            self.refilter_popup_keeping_selection();
            return
        }
        if let Some(rx)=&p.discovery && let Ok(items)=rx.try_recv(){
            p.discovery=None;
            for (name,path) in items{
                let detail=path.parent().map(|d|d.display().to_string()).unwrap_or_default();
                p.extras.push((name,detail,Action::None,Some((path,0)),false));
            }
            self.filter_popup();
        }
    }
    /// Re-filters after late results arrive (disk scan, language servers) keeping the same
    /// item highlighted, not the same row number: Enter must open what the user picked.
    pub fn refilter_popup_keeping_selection(&mut self){
        fn key(p:&Popup,v:usize)->(String,Option<(PathBuf,usize)>,usize){
            match p.extras.get(usize::MAX-v){
                Some((label,_,_,dest,_)) if usize::MAX-v<p.extras.len()=>(label.clone(),dest.clone(),usize::MAX),
                _=>(String::new(),None,v),
            }
        }
        let Some(p)=&self.popup else{return};
        let old=p.results.get(p.selected).map(|&v|key(p,v));
        let scroll=p.scroll;
        self.filter_popup();
        let (Some(old),Some(p))=(old,&mut self.popup) else{return};
        if let Some(i)=p.results.iter().position(|&v|key(p,v)==old){
            p.selected=i;
            p.scroll=if (scroll..scroll+10).contains(&i){scroll}else{i.saturating_sub(2)};
        }
    }
    pub fn filter_popup(&mut self) {
        if self.popup.as_ref().is_some_and(|p|p.tab==super::search::everywhere::TEXT){return self.filter_text()}
        let notify=self.notify();
        let Some(p) = self.popup.as_mut() else { return };
        let files = self.files.lock();
        let q: Vec<char> = p.query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
        let mut scored: Vec<(i32, usize)> = Vec::new();
        if matches!(p.tab,1|3)&&p.extra_title.is_none()&&p.semantic_query.as_ref()!=Some(&p.query){
            p.clear_semantic();
            p.semantic_query=Some(p.query.clone());
            for server in self.ide.lsp.values_mut(){server.workspace_symbols(&p.query);}
        }
        if matches!(p.tab,1|3) && !p.indexed{
            p.indexed=true;
            let mut budget=30000;
            for d in self.docs.iter().rev(){
                let Some(path)=&d.doc.path else{continue};
                for (i,line) in d.doc.rope.lines().take(budget).enumerate(){
                    budget-=1;
                    if line.len_bytes()>2048{continue}
                    let s=line.to_string();
                    if let Some((name,class))=declaration(&s){
                        p.extras.push((name.into(),format!("{}:{}",d.doc.title(),i+1),Action::None,Some((path.clone(),i)),class));
                    }
                }
            }
        }
        if matches!(p.tab,1|3) && self.files_ready && p.symbols.is_none() && p.indexed && p.extra_title.is_none() && !files.is_empty() && !p.scanned{
            p.scanned=true;
            let paths=self.files.clone();
            let open=self.docs.iter().filter_map(|d|d.doc.path.clone()).collect::<std::collections::HashSet<_>>();
            let (tx,rx)=std::sync::mpsc::channel();
            p.symbols=Some(rx);let cancel=p.scan_cancel.clone();
            std::thread::spawn(move||{
                let mut batch=Vec::new();
                let paths=paths.lock().clone();
                for path in paths{
                    if cancel.is_cancelled(){return}
                    if open.contains(&path)|| !matches!(path.extension().and_then(|v|v.to_str()),Some("py"|"rs"|"ts"|"tsx"|"js"|"jsx"|"java"|"cs"|"go"|"rb"|"php"|"kt"|"cpp"|"hpp"|"h"|"c"|"swift"|"dart"|"scala")){continue}
                    if !path.symlink_metadata().is_ok_and(|m|m.is_file()&&m.len()<=2097152){continue}
                    let Ok(src)=std::fs::read_to_string(&path) else{continue};
                    for (i,line) in src.lines().enumerate(){
                        if line.len()<2048 && let Some((name,class))=declaration(line){
                            batch.push((name.to_owned(),path.clone(),i,class));
                            if batch.len()==50000{break}
                        }
                    }
                    if batch.len()==50000{break}
                }
                if tx.send(batch).is_ok(){notify();}
            });
        }
        for (i,(label,_,_,dest,class)) in p.extras.iter().enumerate(){
            if !p.disabled && p.off.contains(&i){continue}
            if match p.tab{0=>!q.is_empty() && dest.is_none(),1=>*class,3=>dest.is_some(),4=>dest.is_none(),_=>false}{
                if q.is_empty(){scored.push((0,usize::MAX-i));if scored.len()==500{break}}
                else if let Some(s)=fuzzy(&label.to_lowercase(),&q){scored.push((s,usize::MAX-i))}
            }
        }
        if !matches!(p.tab,0|2){
            if scored.len()>500 {
                scored.select_nth_unstable_by(500,|a,b|b.cmp(a));
                scored.truncate(500);
            }
            scored.sort_unstable_by(|a,b|b.cmp(a));
            p.results=scored.into_iter().take(500).map(|x|x.1).collect();
            p.selected=0;p.scroll=0;return;
        }
        if q.is_empty() {
            // Recently opened files first, like IDEA's Recent Files.
            let mut seen=std::collections::HashSet::new();
            p.results = self.recent.files.iter().chain(self.docs.iter().filter_map(|d| d.doc.path.as_ref()))
                .filter_map(|path| files.binary_search(path).ok()).filter(|i|seen.insert(*i)).collect();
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
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| files.get(a.1).map(|p|p.as_os_str().len()).cmp(&files.get(b.1).map(|p|p.as_os_str().len()))));
        scored.truncate(500);
        p.results = scored.into_iter().map(|(_, i)| i).collect();
        p.selected = 0;
        p.scroll = 0;
    }

    pub fn accept_popup(&mut self) { self.accept_popup_in(false) }
    /// Opens the selection, with `side` in the split to the right (Shift+Enter).
    pub fn accept_popup_in(&mut self, side: bool) {
        if let Some(p)=&self.popup && p.tab==super::search::everywhere::TEXT{
            let Some((path,_,l))=p.text_rows.get(p.selected).cloned() else{return};
            self.popup=None;self.focus=Focus::Editor;
            if side{self.open_side(&path);}
            self.goto(&path,l.line,l.col);
            // The match is selected, as Find in Files does.
            if let Some(d)=self.doc_mut().filter(|d|d.doc.path.as_ref()==Some(&path)){
                d.doc.caret=(d.doc.anchor+l.match_len).min(d.doc.rope.len_chars());
            }
            return;
        }
        if self.popup.as_ref().is_some_and(|p|p.results.get(p.selected).is_some_and(|&i|p.off.contains(&(usize::MAX-i)))){return}
        if let Some(p)=&self.popup && let Some(&i)=p.results.get(p.selected) && let Some((_,_,action,dest,_))=p.extras.get(usize::MAX-i).cloned(){
            self.popup=None;self.focus=Focus::Editor;
            if let Some((path,line))=dest{if side{self.open_side(&path);}self.goto(&path,line,0)}else{self.pending_action=Some(action)}
            return;
        }
        let path = self.popup.as_ref().and_then(|p| p.results.get(p.selected).copied()).and_then(|i| self.files.lock().get(i).cloned());
        self.popup = None;
        self.focus = if self.docs.is_empty() { Focus::Tree } else { Focus::Editor };
        if let Some(p) = path {
            if side { self.open_side(&p) } else { self.open_file(&p) }
        }
    }
}

fn parse_annotations(text:&str)->Vec<String>{
    let mut hash="";let mut author="";let mut rows=Vec::new();
    for line in text.lines(){
        if let Some(a)=line.strip_prefix("author "){author=a;}
        else if line.starts_with('\t'){rows.push(format!("{hash}  {author}"));}
        else if let Some(id)=line.split_once(' ').map(|v|v.0) && id.len()>=40 && id.bytes().all(|b|b.is_ascii_hexdigit()){
            hash=if id.bytes().all(|b|b==b'0'){"Local"}else{&id[..7]};
        }
    }
    rows
}
#[test]fn git_annotations(){
    assert_eq!(parse_annotations("1234567890123456789012345678901234567890 1 1\nauthor Nguyễn\n\tfoo"),["1234567  Nguyễn"]);
}
fn declaration(line:&str)->Option<(&str,bool)>{
    let mut words=line.split_whitespace();
    let kind=words.find(|k|!matches!(*k,"pub"|"pub(crate)"|"private"|"public"|"export"|"async"|"static"|"abstract"|"final"))?;
    let class=matches!(kind,"class"|"struct"|"enum"|"interface"|"trait"|"record");
    if !class && !matches!(kind,"fn"|"def"|"function"|"const"|"type"|"mod"|"func"|"fun"){return None}
    let name=words.next()?.split(|c:char|!c.is_alphanumeric() && c!='_').next()?;
    (!name.is_empty()).then_some((name,class))
}
#[test] fn search_declarations(){
    assert_eq!(declaration("  pub async fn chạy()"),Some(("chạy",false)));
    assert_eq!(declaration("class Demo(Base):"),Some(("Demo",true)));
    assert_eq!(declaration("// class example"),None);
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

pub(super) fn history_label(file: &std::path::Path) -> Option<String> {
    let ns = file.file_stem()?.to_str()?.parse::<i128>().ok()?;
    let time = jiff::Timestamp::from_nanosecond(ns).ok()?.to_zoned(jiff::tz::TimeZone::system());
    Some(time.strftime("%Y-%m-%d %H:%M:%S").to_string())
}

pub(super) fn history_dir(path:&std::path::Path)->Option<PathBuf>{
    let name=path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if name.starts_with(".env")||name.ends_with(".pem")||name.ends_with(".key")||name.starts_with("id_"){return None}
    let key=blake3::hash(path.as_os_str().as_encoded_bytes());
    #[cfg(windows)]
    let data = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Osiris");
    #[cfg(target_os = "macos")]
    let data = crate::state::data_dir()?;
    Some(data.join("LocalHistory").join(key.to_hex().as_str()))
}
pub(super) fn history_files(dir:&std::path::Path)->Vec<PathBuf>{
    let mut files:Vec<_>=std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e|e.path()).filter(|p|p.extension().is_some_and(|ext|ext=="rev")).collect();
    files.sort_unstable_by(|a,b|b.cmp(a));files
}
fn persist_previous(d:&OpenDoc){
    let Some(dir)=d.doc.path.as_deref().and_then(history_dir) else{return};
    let Some((_,rope))=d.snapshots.front() else{return};
    if rope==&d.doc.rope{return}
    // Disk I/O off the UI thread; ropes are cheap to clone.
    let rope=rope.clone();
    let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    std::thread::spawn(move||write_revision(&dir,&rope,now));
}
pub(super) fn write_revision(dir:&std::path::Path,rope:&ropey::Rope,now:std::time::Duration){
    if std::fs::create_dir_all(dir).is_err(){return}
    let path=dir.join(format!("{}.rev",now.as_nanos()));
    let tmp=path.with_extension(format!("{}.tmp",std::process::id()));
    if std::fs::write(&tmp,rope.to_string()).and_then(|_|std::fs::rename(&tmp,&path)).is_err(){
        let _=std::fs::remove_file(tmp);
    } else {
        for file in history_files(dir).into_iter().skip(8){let _=std::fs::remove_file(file);}
    }
}

#[test]
fn search_merges_delayed_results_in_either_order() {
    for first in [true,false] {
        let mut popup=Popup::empty();
        let row=|name:&str|(name.to_owned(),PathBuf::from("src/foo.py"),7,true);
        for semantic in [first,!first] {
            let mut rows=vec![row("Shared")];
            if semantic { rows.push(row("Other")); }
            popup.merge_symbols(rows,None,semantic);
        }
        assert_eq!(popup.extras.len(),2);
        popup.clear_semantic();
        assert_eq!(popup.extras.len(),1);
        assert_eq!(popup.extras[0].0,"Shared");
    }
    assert_eq!(fuzzy("a_b",&['a','b']),Some(1297));
}
