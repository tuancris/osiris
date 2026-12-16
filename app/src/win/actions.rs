//! Menus of the title bar, stripes and context menus, and the code that runs
//! a menu [`Action`]. Menu contents follow the original workbench.

use super::app::{App, Focus, Hit, Tool};
use super::dialogs::{ConfirmDialog, InputDialog, RunAnythingDialog};
use super::menu::{Action, MenuItem};
use crate::icons;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::HWND;

/// Main menu command ids handled by `win::on_menu`.
pub mod id {
    pub const OPEN_PROJECT: usize = 100;
    pub const OPEN_FILE: usize = 101;
    pub const SAVE_ALL: usize = 102;
    pub const CLOSE_TAB: usize = 103;
    pub const CLOSE_PROJECT: usize = 104;
    pub const EXIT: usize = 105;
    pub const UNDO: usize = 200;
    pub const REDO: usize = 201;
    pub const CUT: usize = 202;
    pub const COPY: usize = 203;
    pub const PASTE: usize = 204;
    pub const SELECT_ALL: usize = 205;
    pub const FIND: usize = 206;
    pub const DUPLICATE: usize = 207;
    pub const COMMENT: usize = 208;
    pub const THEME: usize = 303;
    pub const GOTO_FILE: usize = 400;
    pub const LOCATE: usize = 401;
    pub const RUN: usize = 500;
    pub const STOP: usize = 501;
    pub const ABOUT: usize = 900;
}

fn m(label: &str, a: Action) -> MenuItem {
    MenuItem::new(label, a)
}

impl App {
    /// The ⚙ menu of the title bar.
    pub fn settings_menu(&self) -> Vec<MenuItem> {
        let dark = self.theme.dark;
        let tb = |k: &str| crate::state::get(&format!("toolbar.{k}")).as_deref() != Some("0");
        vec![
            m("Run Anything…", Action::RunAnything).icon(icons::RUN_ANYTHING).key("Ctrl, Ctrl"),
            m("Project Structure…", Action::ProjectStructure).icon(icons::PROJECT_STRUCTURE).key("Ctrl+Alt+Shift+S"),
            m("Settings…", Action::Settings(None)).icon(icons::SETTINGS16).key("Ctrl+Alt+S"),
            m("Plugins…", Action::Plugins).icon(icons::EXTERNAL_TOOLS),
            MenuItem::sep(),
            MenuItem::sub(
                "Theme",
                vec![
                    m("Islands Light", Action::Theme("light".into())).checked(!dark),
                    m("Islands Dark", Action::Theme("dark".into())).checked(dark),
                    MenuItem::sep(),
                    m("Sync with OS", Action::Theme("system".into())).checked(crate::state::get("theme").as_deref() == Some("system")),
                ],
            ),
            MenuItem::sub(
                "Keymap",
                vec![m("Windows", Action::None).checked(true), MenuItem::sep(), m("Configure Keymap…", Action::Settings(Some("Keymap".into())))],
            ),
            MenuItem::sub(
                "View Mode",
                vec![
                    m("Zen Mode", Action::ViewMode("zen".into())).checked(self.zen),
                    m("Distraction Free Mode", Action::ViewMode("distraction".into())).checked(self.distraction_free),
                    m("Full Screen", Action::ViewMode("fullscreen".into())).checked(self.full_screen),
                ],
            ),
            MenuItem::sep(),
            MenuItem::sub(
                "Customize Main Toolbar",
                vec![
                    m("Show Run Widget", Action::Toolbar("run".into())).checked(tb("run")),
                    m("Show Search Everywhere", Action::Toolbar("search".into())).checked(tb("search")),
                    m("Show VCS Widget", Action::Toolbar("vcs".into())).checked(tb("vcs")),
                ],
            ),
            MenuItem::sep(),
            m("Check for Updates…", Action::CheckUpdates),
        ]
    }

    /// The ☰ main menu.
    pub fn main_menu(&self) -> Vec<MenuItem> {
        use id::*;
        let recent: Vec<MenuItem> = crate::state::recent_projects().into_iter().map(|p| {
            let l = p.to_string_lossy().into_owned();
            m(&l, Action::OpenRecent(p))
        }).collect();
        let has_doc = self.doc().is_some();
        let tools: Vec<MenuItem> = {
            let mut v: Vec<Tool> = Tool::ALL.to_vec();
            v.sort_by_key(|t| t.title());
            v.into_iter().map(|t| m(t.title(), Action::Tool(t)).icon(t.icon()).key(t.shortcut())).collect()
        };
        vec![
            MenuItem::sub(
                "File",
                vec![
                    m("New File…", Action::Cmd("file.new")),
                    m("New Scratch File", Action::Cmd("file.scratch")).key("Ctrl+Alt+Shift+Insert"),
                    MenuItem::sep(),
                    m("Open…", Action::Menu(OPEN_PROJECT)).key("Ctrl+Shift+O"),
                    m("Open File…", Action::Menu(OPEN_FILE)).key("Ctrl+O"),
                    MenuItem::sub("Recent Projects", if recent.is_empty() { vec![m("No recent projects", Action::None).enabled(false)] } else { recent }),
                    m("Close Project", Action::Menu(CLOSE_PROJECT)).enabled(self.project.is_some()),
                    MenuItem::sep(),
                    m("Settings…", Action::Settings(None)).key("Ctrl+Alt+S"),
                    m("Project Structure…", Action::ProjectStructure).key("Ctrl+Alt+Shift+S"),
                    MenuItem::sep(),
                    m("Save All", Action::Menu(SAVE_ALL)).key("Ctrl+S"),
                    m("Reload All from Disk", Action::Cmd("file.reload")).key("Ctrl+Alt+Y"),
                    MenuItem::sep(),
                    m("Exit", Action::Menu(EXIT)),
                ],
            ),
            MenuItem::sub(
                "Edit",
                vec![
                    m("Undo", Action::Menu(UNDO)).key("Ctrl+Z").enabled(has_doc),
                    m("Redo", Action::Menu(REDO)).key("Ctrl+Shift+Z").enabled(has_doc),
                    MenuItem::sep(),
                    m("Cut", Action::Menu(CUT)).key("Ctrl+X").enabled(has_doc),
                    m("Copy", Action::Menu(COPY)).key("Ctrl+C").enabled(has_doc),
                    m("Copy Path", Action::Cmd("edit.copypath")).key("Ctrl+Shift+C").enabled(has_doc),
                    m("Paste", Action::Menu(PASTE)).key("Ctrl+V").enabled(has_doc),
                    MenuItem::sep(),
                    m("Find…", Action::Menu(FIND)).key("Ctrl+F").enabled(has_doc),
                    m("Replace…", Action::Cmd("edit.replace")).key("Ctrl+R").enabled(has_doc),
                    m("Find in Files…", Action::Tool(Tool::Find)).key("Ctrl+Shift+F"),
                    MenuItem::sep(),
                    m("Select All", Action::Menu(SELECT_ALL)).key("Ctrl+A").enabled(has_doc),
                    m("Duplicate Line or Selection", Action::Menu(DUPLICATE)).key("Ctrl+D").enabled(has_doc),
                ],
            ),
            MenuItem::sub(
                "View",
                vec![
                    MenuItem::sub("Tool Windows", tools),
                    MenuItem::sub(
                        "Appearance",
                        vec![
                            m("Zen Mode", Action::ViewMode("zen".into())).checked(self.zen),
                            m("Distraction Free Mode", Action::ViewMode("distraction".into())).checked(self.distraction_free),
                            m("Full Screen", Action::ViewMode("fullscreen".into())).checked(self.full_screen),
                        ],
                    ),
                    MenuItem::sep(),
                    m("Recent Files", Action::Menu(GOTO_FILE)).key("Ctrl+E"),
                    m("Quick Documentation", Action::Cmd("code.quickdoc")).key("Ctrl+Q").enabled(has_doc),
                    MenuItem::sep(),
                    m("Switch Theme (Islands Light / Dark)", Action::Menu(THEME)),
                ],
            ),
            MenuItem::sub(
                "Navigate",
                vec![
                    m("Search Everywhere", Action::Cmd("search.everywhere")).key("Double Shift"),
                    m("File…", Action::Menu(GOTO_FILE)).key("Ctrl+Shift+N"),
                    m("Line:Column…", Action::Cmd("goto.line")).key("Ctrl+G").enabled(has_doc),
                    m("Back", Action::Cmd("nav.back")).key("Ctrl+Alt+Left").enabled(self.nav.can(true)),
                    m("Forward", Action::Cmd("nav.forward")).key("Ctrl+Alt+Right").enabled(self.nav.can(false)),
                    MenuItem::sep(),
                    m("Declaration or Usages", Action::Cmd("goto.declaration")).key("Ctrl+B").enabled(has_doc),
                    m("Find Usages", Action::Cmd("find.usages")).key("Alt+F7").enabled(has_doc),
                    m("File Structure", Action::Tool(Tool::Structure)).key("Alt+7"),
                    MenuItem::sep(),
                    m("Select in Project View", Action::Menu(LOCATE)).key("Alt+F1").enabled(has_doc),
                    MenuItem::sep(),
                    m("Bookmarks", Action::Tool(Tool::Bookmarks)).key("Alt+2"),
                ],
            ),
            MenuItem::sub(
                "Code",
                vec![
                    m("Code Completion", Action::Cmd("code.complete")).key("Ctrl+Space").enabled(has_doc),
                    m("Comment with Line Comment", Action::Menu(COMMENT)).key("Ctrl+/").enabled(has_doc),
                    m("Move Line Up", Action::Cmd("code.lineup")).key("Alt+Shift+Up").enabled(has_doc),
                    m("Move Line Down", Action::Cmd("code.linedown")).key("Alt+Shift+Down").enabled(has_doc),
                    m("Reformat Code", Action::Cmd("code.reformat")).key("Ctrl+Alt+L").enabled(has_doc),
                    MenuItem::sep(),
                    m("Inspect Code…", Action::Tool(Tool::InspectionResults)),
                    m("Locate Duplicates…", Action::Tool(Tool::Duplicates)),
                ],
            ),
            MenuItem::sub(
                "Refactor",
                vec![m("Rename…", Action::Cmd("refactor.rename")).key("Shift+F6").enabled(has_doc)],
            ),
            MenuItem::sub(
                "Run",
                vec![
                    m(&format!("Run '{}'", self.run_widget().map(|w|w.0).unwrap_or_else(||self.run_title())), Action::Menu(RUN)).key("Shift+F10").icon(icons::RUN),
                    m(&format!("Debug '{}'", self.run_widget().map(|w|w.0).unwrap_or_else(||self.run_title())), Action::Cmd("run.debug")).key("Shift+F9").icon(icons::DEBUG),
                    m("Stop", Action::Menu(STOP)).key("Ctrl+F2").icon(icons::STOP),
                    MenuItem::sep(),
                    m("Edit Configurations…", Action::Cmd("run.configs")),
                    MenuItem::sep(),
                    m("Toggle Line Breakpoint", Action::Cmd("debug.breakpoint")).key("Ctrl+F8").enabled(has_doc),
                    m("Step Over", Action::Cmd("debug.over")).key("F8"),
                    m("Step Into", Action::Cmd("debug.into")).key("F7"),
                    m("Step Out", Action::Cmd("debug.out")).key("Shift+F8"),
                    m("Resume Program", Action::Cmd("debug.resume")).key("F9"),
                    m("Pause Program", Action::Cmd("debug.pause")).enabled(self.ide.dap.is_some()),
                    MenuItem::sep(),
                    m("Evaluate Expression…", Action::Cmd("debug.evaluate")).key("Alt+F8").enabled(self.ide.dap.is_some()),
                    m("Add to Watches…", Action::Cmd("debug.watch")).enabled(self.ide.dap.is_some()),
                ],
            ),
            MenuItem::sub(
                "Tools",
                vec![
                    m("Python Console", Action::Tool(Tool::PythonConsole)),
                    m("Python Packages", Action::Tool(Tool::PythonPackages)),
                    m("Database", Action::Tool(Tool::Database)),
                    m("Terminal", Action::Tool(Tool::Terminal)).key("Alt+F12"),
                    m("GraphQL", Action::Tool(Tool::GraphQL)),
                    m("Remote Host", Action::Tool(Tool::RemoteHost)),
                ],
            ),
            MenuItem::sub(
                "Git",
                vec![
                    m("Commit…", Action::Tool(Tool::Commit)).key("Ctrl+K"),
                    m("Push…", Action::Git(vec!["push".into()])).key("Ctrl+Shift+K"),
                    m("Update Project…", Action::Git(vec!["pull".into(), "--rebase".into()])).key("Ctrl+T"),
                    m("Fetch", Action::Git(vec!["fetch".into(), "--all".into(), "--prune".into()])),
                    MenuItem::sep(),
                    m("Branches…", Action::Cmd("git.branches")),
                    m("New Branch…", Action::Cmd("git.newbranch")),
                    MenuItem::sep(),
                    m("Show Git Log", Action::Tool(Tool::Git)).key("Alt+9"),
                    m("Pull Requests", Action::Tool(Tool::PullRequests)),
                ],
            ),
            MenuItem::sub(
                "Window",
                vec![
                    m("Hide All Tool Windows", Action::Cmd("window.hideall")).key("Ctrl+Shift+F12"),
                    m("Restore Default Layout", Action::Cmd("window.restore")),
                ],
            ),
            MenuItem::sub(
                "Help",
                vec![
                    m("Keyboard Shortcuts", Action::Settings(Some("Keymap".into()))),
                    m("Check for Updates…", Action::CheckUpdates),
                    MenuItem::sep(),
                    m("About Osiris", Action::Menu(ABOUT)),
                ],
            ),
        ]
    }

    /// The project widget dropdown: open, recent projects, close.
    pub fn project_menu(&self) -> Vec<MenuItem> {
        let mut v = vec![m("Open…", Action::Menu(id::OPEN_PROJECT)).key("Ctrl+Shift+O"), m("Open File…", Action::Menu(id::OPEN_FILE)).key("Ctrl+O")];
        let recent: Vec<PathBuf> = crate::state::recent_projects().into_iter().filter(|p| Some(p) != self.project.as_ref()).collect();
        if !recent.is_empty() {
            v.push(MenuItem::sep());
            for p in recent.into_iter().take(12) {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                v.push(m(&format!("{name}    {}", p.display()), Action::OpenRecent(p)));
            }
        }
        if self.project.is_some() {
            v.push(MenuItem::sep());
            v.push(m("Close Project", Action::Menu(id::CLOSE_PROJECT)));
        }
        v
    }

    /// Branches popup: local branches to check out, plus common actions.
    pub fn branch_menu(&self) -> Vec<MenuItem> {
        let mut v = vec![
            m("Update Project…", Action::Git(vec!["pull".into(), "--rebase".into()])).key("Ctrl+T"),
            m("Commit…", Action::Tool(Tool::Commit)).key("Ctrl+K"),
            m("Push…", Action::Git(vec!["push".into()])).key("Ctrl+Shift+K"),
            MenuItem::sep(),
            m("New Branch…", Action::Cmd("git.newbranch")).icon(icons::ADD),
        ];
        if let Some(p) = &self.project {
            let (_, local) = super::ide::git(p, &["branch", "--format=%(refname:short)"]);
            let (_, remote) = super::ide::git(p, &["branch", "-r", "--format=%(refname:short)"]);
            let cur = self.branch.clone().unwrap_or_default();
            if !local.is_empty() {
                v.push(MenuItem::sep());
                v.push(m("Local", Action::None).enabled(false));
                for b in local.into_iter().filter(|b| !b.is_empty()).take(40) {
                    let is_cur = b == cur;
                    v.push(MenuItem::sub(
                        &b,
                        vec![
                            m("Checkout", Action::Git(vec!["checkout".into(), b.clone()])).enabled(!is_cur),
                            m(&format!("Merge '{b}' into '{cur}'"), Action::Git(vec!["merge".into(), b.clone()])).enabled(!is_cur),
                            m(&format!("Rebase '{cur}' onto '{b}'"), Action::Git(vec!["rebase".into(), b.clone()])).enabled(!is_cur),
                            MenuItem::sep(),
                            m("Delete", Action::Git(vec!["branch".into(), "-d".into(), b.clone()])).enabled(!is_cur),
                        ],
                    )
                    .checked(is_cur));
                }
            }
            let remote: Vec<String> = remote.into_iter().filter(|b| !b.is_empty() && !b.ends_with("/HEAD") && b.contains('/')).take(40).collect();
            if !remote.is_empty() {
                v.push(MenuItem::sub(
                    "Remote",
                    remote.into_iter().map(|b| {
                        let local = b.split_once('/').map(|(_, l)| l.to_string()).unwrap_or_else(|| b.clone());
                        m(&b, Action::Git(vec!["checkout".into(), "-b".into(), local, "--track".into(), b.clone()]))
                    }).collect(),
                ));
            }
        }
        v
    }

    /// Right click in the editor.
    pub fn editor_context_menu(&self) -> Vec<MenuItem> {
        let has_sel = self.doc().is_some_and(|d| d.doc.has_selection());
        let title = self.doc().map(|d| d.doc.title()).unwrap_or_default();
        vec![
            m("Go to Declaration or Usages", Action::Cmd("goto.declaration")).key("Ctrl+B"),
            m("Find Usages", Action::Cmd("find.usages")).key("Alt+F7"),
            m("Quick Documentation", Action::Cmd("code.quickdoc")).key("Ctrl+Q"),
            MenuItem::sub("Refactor", vec![m("Rename…", Action::Cmd("refactor.rename")).key("Shift+F6")]),
            m("Reformat Code", Action::Cmd("code.reformat")).key("Ctrl+Alt+L"),
            m("Show Context Actions", Action::Cmd("code.actions")).key("Alt+Enter"),
            m("Annotate with Git Blame",Action::Cmd("edit.blame")),
            m("Resolve Conflicts…",Action::Cmd("edit.resolve")),
            m("Local History",Action::Cmd("edit.history")),
            MenuItem::sep(),
            m("Cut", Action::Menu(id::CUT)).key("Ctrl+X").enabled(has_sel),
            m("Copy", Action::Menu(id::COPY)).key("Ctrl+C").enabled(has_sel),
            m("Copy Path", Action::Cmd("edit.copypath")).key("Ctrl+Shift+C"),
            m("Paste", Action::Menu(id::PASTE)).key("Ctrl+V"),
            MenuItem::sep(),
            m("Comment with Line Comment", Action::Menu(id::COMMENT)).key("Ctrl+/"),
            m("Toggle Bookmark", Action::Cmd("bookmark.toggle")).key("F11"),
            m("Toggle Line Breakpoint", Action::Cmd("debug.breakpoint")).key("Ctrl+F8"),
            MenuItem::sep(),
            m(&format!("Run '{title}'"), Action::Menu(id::RUN)).icon(icons::RUN).key("Ctrl+Shift+F10"),
            m(&format!("Debug '{title}'"), Action::Cmd("run.debug")).icon(icons::DEBUG),
            MenuItem::sep(),
            m("Select in Project View", Action::Menu(id::LOCATE)).key("Alt+F1"),
            m("Open in Explorer", Action::Cmd("edit.reveal")),
            m("Open in Terminal", Action::Cmd("edit.terminal")),
        ]
    }

    /// Right click on a Project view row.
    fn selected_paths(&self) -> Vec<std::path::PathBuf> {
        self.rows.get(self.tree_range()).unwrap_or_default().iter().map(|r|r.path.clone()).collect()
    }

    pub fn copy_tree_paths(&self) {
        let paths = self.selected_paths();
        let text = paths.iter().map(|p|p.to_string_lossy()).collect::<Vec<_>>().join("\n");
        if !text.is_empty() { super::sys::clipboard_set(self.hwnd, &text); }
    }

    pub fn confirm_tree_delete(&mut self) {
        let mut paths = self.selected_paths();
        let Some(root) = self.project.clone() else { return };
        if paths.is_empty() || paths.iter().any(|p| p == &root || !p.starts_with(&root)) {
            self.flash("Cannot delete the project root");
            return;
        }
        paths.sort();
        let mut targets: Vec<std::path::PathBuf> = Vec::new();
        for path in paths {
            if targets.last().is_none_or(|p|!path.starts_with(p)) { targets.push(path); }
        }
        let name = targets[0].file_name().unwrap_or_default().to_string_lossy();
        let text = if targets.len()==1 { format!("Permanently delete {name} and its contents?") }
            else { format!("Permanently delete {} items including {name} and all contents?",targets.len()) };
        self.open_dialog(Box::new(ConfirmDialog::new("Delete", &text, "Delete", move |app| {
            if app.project.as_ref()!=Some(&root) { return; }
            if app.docs.iter().any(|d|d.doc.dirty() && d.doc.path.as_ref().is_some_and(|p|targets.iter().any(|t|p.starts_with(t)))) {
                app.flash("Save or discard unsaved edits before deleting"); return;
            }
            let canonical = root.canonicalize().ok();
            for p in targets {
                if !canonical.as_ref().is_some_and(|base|p.parent().and_then(|d|d.canonicalize().ok()).is_some_and(|d|d.starts_with(base))) {
                    app.flash("Cannot delete outside project"); break;
                }
                let result = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
                if let Err(e)=result { app.notice("Cannot delete",format!("{}: {e}",p.display()),2,vec![]); break; }
                for i in (0..app.docs.len()).rev() {
                    if app.docs[i].doc.path.as_ref().is_some_and(|dp|dp.starts_with(&p)) { app.close_tab(i); }
                }
            }
            app.refresh_tree_keep();
        })));
    }

    pub fn tree_context_menu(&self, path: &Path, is_dir: bool) -> Vec<MenuItem> {
        let dir = if is_dir { path.to_path_buf() } else { path.parent().map(Path::to_path_buf).unwrap_or_default() };
        let p = path.to_path_buf();
        let runnable = !is_dir && self.project.as_ref().is_some_and(|proj| crate::model::run::command_for(proj, path).is_some());
        let mut v = vec![
            MenuItem::sub(
                "New",
                vec![
                    m("File", Action::PathCmd("tree.newfile", dir.clone())),
                    m("Directory", Action::PathCmd("tree.newdir", dir.clone())),
                    m("Python File", Action::PathCmd("tree.newpy", dir.clone())),
                    m("Python Package", Action::PathCmd("tree.newpkg", dir.clone())),
                ],
            ),
            MenuItem::sep(),
            m("File Nesting",Action::Cmd("tree.nest")).checked(crate::state::get("tree.nest").as_deref()==Some("1")),
            m("Cut", Action::PathCmd("tree.cut", p.clone())).key("Ctrl+X"),
            m("Copy", Action::PathCmd("tree.copy", p.clone())).key("Ctrl+C"),
            m("Copy Path", Action::PathCmd("tree.copypath", p.clone())).key("Ctrl+Shift+C"),
            m("Copy Relative Path", Action::PathCmd("tree.copyrel", p.clone())),
            m("Paste", Action::PathCmd("tree.paste", dir.clone())).key("Ctrl+V").enabled(self.tree_clipboard.is_some()),
            MenuItem::sep(),
            m("Find in Files…", Action::PathCmd("tree.find", dir.clone())).key("Ctrl+Shift+F"),
            MenuItem::sep(),
            m("Rename…", Action::PathCmd("tree.rename", p.clone())).key("Shift+F6"),
            m("Delete…", Action::PathCmd("tree.delete", p.clone())).key("Delete"),
        ];
        if runnable {
            v.push(MenuItem::sep());
            v.push(m(&format!("Run '{}'", path.file_name().unwrap_or_default().to_string_lossy()), Action::PathCmd("tree.run", p.clone())).icon(icons::RUN).key("Ctrl+Shift+F10"));
            v.push(m(&format!("Debug '{}'", path.file_name().unwrap_or_default().to_string_lossy()), Action::PathCmd("tree.debug", p.clone())).icon(icons::DEBUG));
        }
        v.push(MenuItem::sep());
        v.push(m("Open in Explorer", Action::PathCmd("tree.reveal", p.clone())));
        v.push(m("Open in Terminal", Action::PathCmd("tree.terminal", dir)));
        v.push(MenuItem::sep());
        v.push(m("Reload from Disk", Action::Cmd("tree.refresh")));
        v
    }

    /// Right click on a stripe button.
    pub fn stripe_context_menu(&self, t: Tool) -> Vec<MenuItem> {
        let mut v = vec![m(if self.is_tool_open(t) { "Hide" } else { "Show" }, Action::Tool(t))];
        if !t.default_on_stripe() {
            v.push(m("Remove from Sidebar", Action::RemoveStripe(t)));
        }
        v
    }

    pub fn is_tool_open(&self, t: Tool) -> bool {
        self.left_tool == Some(t) || self.right_tool == Some(t) || self.bottom_tool == Some(t)
    }

    /// Right mouse button: context menus.
    pub fn on_right_click(&mut self, x: f32, y: f32) {
        if self.menu.is_none() && self.dialog.is_some() && let Some(Hit::Dialog(id))=self.hit_at(x,y) {
            self.with_dialog(|d,a| {
                if let Some(run)=d.as_any().downcast_mut::<super::runconfigs::RunConfigsDialog>() { run.text_menu(a,id,x,y); }
            });
            return;
        }
        if self.menu.is_some() || self.dialog.is_some() {
            self.menu = None;
            return;
        }
        let h = self.hit_at(x, y);
        match h {
            Some(Hit::Panel(t, id)) => {
                self.focus = Focus::Panel(t);
                self.with_panel(t, |p, app| p.context(app, id, x, y));
            }
            Some(Hit::EditorText) => {
                self.focus = Focus::Editor;
                // Right click on a breakpoint: edit its condition, as IDEA's breakpoint balloon does.
                if x < self.text_x - 4.0 && x > self.text_x - 26.0
                    && let Some(p) = self.pos_at(self.text_x, y)
                    && let Some(od) = self.doc()
                    && let Some(path) = od.doc.path.clone()
                {
                    let line = od.doc.rope.char_to_line(p);
                    if self.ide.breakpoints.get(&path).is_some_and(|s| s.contains(&line)) {
                        self.breakpoint_condition_dialog(path, line);
                        return;
                    }
                }
                let items = self.editor_context_menu();
                self.open_menu(items, x, y);
            }
            Some(Hit::TreeRow(i)) => {
                if !self.tree_range().contains(&i) { self.select_tree_row(i,false); }
                self.focus = Focus::Tree;
                if let Some(r) = self.rows.get(i) {
                    let (p, d) = (r.path.clone(), r.is_dir);
                    let items = if self.tree_range().count()>1 {
                        vec![m("Copy Paths",Action::PathCmd("tree.copypath",p.clone())).key("Ctrl+C"),
                             m("Delete...",Action::PathCmd("tree.delete",p)).key("Delete")]
                    } else { self.tree_context_menu(&p, d) };
                    self.open_menu(items, x, y);
                }
            }
            Some(Hit::TreeArea) => {
                if let Some(p) = self.project.clone() {
                    let items = self.tree_context_menu(&p, true);
                    self.open_menu(items, x, y);
                }
            }
            Some(Hit::Stripe(t)) => {
                let items = self.stripe_context_menu(t);
                self.open_menu(items, x, y);
            }
            Some(Hit::Tab(i)) => {
                self.active = i;
                let items = vec![
                    m("Close", Action::Menu(id::CLOSE_TAB)).key("Ctrl+F4"),
                    m("Split Right",Action::Cmd("tabs.right")),
                    m("Split Down",Action::Cmd("tabs.down")),
                    m("Unsplit",Action::Cmd("tabs.unsplit")).enabled(self.split.is_some()),
                    m("Close Other Tabs", Action::Cmd("tabs.closeothers")),
                    m("Close All Tabs", Action::Cmd("tabs.closeall")),
                    MenuItem::sep(),
                    m("Copy Path", Action::Cmd("edit.copypath")),
                    m("Select in Project View", Action::Menu(id::LOCATE)),
                    m("Open in Explorer", Action::Cmd("edit.reveal")),
                ];
                self.open_menu(items, x, y);
            }
            _ => {}
        }
    }
}



/// Runs a menu action. `on_menu` handles the classic main-menu ids.
pub fn run_action(hwnd: HWND, a: Action) {
    match a {
        Action::None => {}
        Action::Menu(i) => super::on_menu(hwnd, i),
        Action::RemoveStripe(t) => { super::with_app(|app| app.remove_from_stripe(t)); }
        Action::Tool(t) => {
            super::with_app(|app| app.show_tool(t));
        }
        Action::Settings(page) => {
            super::with_app(|app| app.open_dialog(Box::new(super::settings::SettingsDialog::new(page,app.project.clone()))));
        }
        Action::ProjectStructure => {
            super::with_app(|app| app.open_dialog(Box::new(super::settings::ProjectStructureDialog::new(app))));
        }
        Action::Plugins => {
            super::with_app(|app| app.open_dialog(Box::new(super::settings::SettingsDialog::new(Some("Plugins".into()),app.project.clone()))));
        }
        Action::RunAnything => {
            super::with_app(|app| app.open_dialog(Box::new(RunAnythingDialog::default())));
        }
        Action::CheckUpdates => {
            super::with_app(|app| super::update::check(app, true));
        }
        Action::Theme(name) => {
            super::with_app(|app| app.set_theme(&name));
        }
        Action::ViewMode(mode) => {
            super::with_app(|app| app.toggle_view_mode(&mode));
        }
        Action::Toolbar(k) => {
            let key = format!("toolbar.{k}");
            let on = crate::state::get(&key).as_deref() != Some("0");
            crate::state::set(&key, if on { "0" } else { "1" });
        }
        Action::OpenRecent(p) => {
            if p.is_dir() {
                super::with_app(|app| app.open_project(&p));
            } else {
                super::with_app(|app| app.flash(format!("{} no longer exists", p.display())));
            }
        }
        Action::Panel(t, id) => {
            super::with_app(|app| app.with_panel(t, |p, app| p.action(app, id)));
        }
        Action::Dialog(id) => {
            super::with_app(|app| app.with_dialog(|d, app| d.action(app, id)));
        }
        Action::Git(args) => {
            super::with_app(|app| {
                let refs: Vec<&str> = args.iter().map(String::as_str).collect();
                app.git_stream(&refs);
            });
        }
        Action::CodeAction(i) => {
            super::with_app(|app| app.run_code_action(i));
        }
        Action::Thread(id)=>{super::with_app(|a|a.debug_cmd(|d|d.select_thread(id)));}
        Action::Cmd(c) => run_cmd(hwnd, c),
        Action::PathCmd(c, p) => run_path_cmd(hwnd, c, p),
    }
}

fn run_cmd(hwnd: HWND, c: &'static str) {
    if let Some(tool) = c.strip_prefix("debugger.install:") {
        super::with_app(|app| app.install_debugger(tool));
        return;
    }

    match c {
        "file.new" => {
            let dir = super::with_app(|app| app.project.clone()).flatten();
            if let Some(d) = dir {
                run_path_cmd(hwnd, "tree.newfile", d);
            }
        }
        "file.scratch" => {
            super::with_app(|app| app.new_scratch());
        }
        "file.reload" => {
            super::with_app(|app| app.reload_all());
        }
        "edit.copypath" => {
            super::with_app(|app| {
                if let Some(p) = app.doc().and_then(|d| d.doc.path.clone()) {
                    super::sys::clipboard_set(app.hwnd, &p.to_string_lossy());
                    app.flash("Path copied");
                }
            });
        }
        "edit.reveal" => {
            if let Some(p) = super::with_app(|app| app.doc().and_then(|d| d.doc.path.clone())).flatten() {
                reveal(&p);
            }
        }
        "edit.terminal" => {
            super::with_app(|app| {
                if let Some(d) = app.doc().and_then(|d| d.doc.path.clone()).and_then(|p| p.parent().map(Path::to_path_buf)) {
                    app.ide.term_cwd = Some(d);
                    app.show_tool(Tool::Terminal);
                }
            });
        }
        "search.everywhere" => {
            super::with_app(|app| app.open_popup());
        }
        "goto.declaration" => {
            super::with_app(|app| app.goto_definition());
        }
        "find.usages" => {
            super::with_app(|app| app.find_usages());
        }
        "code.quickdoc" => {
            super::with_app(|app| app.quick_doc());
        }
        "code.complete" => {
            super::with_app(|app| app.request_completion(None));
        }
        "code.lineup" | "code.linedown" => {
            super::with_app(|app| app.doc_mut().map(|d| d.doc.move_lines(c == "code.linedown")));
        }
        "run.debug" => {
            super::with_app(|app| app.run_selected(true));
        }
        "run.configs" => {
            super::with_app(|app| app.open_dialog(Box::new(super::runconfigs::RunConfigsDialog::new(app))));
        }
        "debug.breakpoint" => {
            super::with_app(|app| app.toggle_breakpoint());
        }
        "debug.over" => {
            super::with_app(|app| app.debug_cmd(|d| d.step_over()));
        }
        "debug.into" => {
            super::with_app(|app| app.debug_cmd(|d| d.step_into()));
        }
        "debug.out" => {
            super::with_app(|app| app.debug_cmd(|d| d.step_out()));
        }
        "edit.replace" => {
            super::with_app(|app| app.open_find(true));
        }
        "refactor.rename" => {
            super::with_app(|app| app.rename_dialog());
        }
        "code.actions" => {
            super::with_app(|app| app.request_code_actions());
        }
        "code.reformat" => {
            super::with_app(|app| app.reformat());
        }
        "goto.line" => {
            super::with_app(|app| app.goto_line_dialog());
        }
        "nav.back" | "nav.forward" => {
            super::with_app(|app| app.nav_go(c == "nav.back"));
        }
        "debug.pause" => {
            super::with_app(|app| app.debug_cmd(|d| d.pause()));
        }
        "debug.evaluate" | "debug.watch" => {
            super::with_app(|app| app.evaluate_dialog(c == "debug.watch"));
        }
        "debug.resume" => {
            super::with_app(|app| app.debug_cmd(|d| d.resume()));
        }
        "bookmark.toggle" => {
            super::with_app(|app| {
                app.show_tool(Tool::Bookmarks);
                app.with_panel(Tool::Bookmarks, |p, app| p.action(app, super::panel::ACTION_TOGGLE_BOOKMARK));
                app.focus = Focus::Editor;
            });
        }
        "git.branches" => {
            super::with_app(|app| {
                let r = app.hit_rect(Hit::Branch);
                let items = app.branch_menu();
                app.open_menu_below(items, r);
            });
        }
        "git.newbranch" => {
            super::with_app(|app| {
                app.open_dialog(Box::new(InputDialog::new("Create New Branch", "New branch name:", "", |app, name| {
                    let name = name.trim().to_string();
                    if !name.is_empty() {
                        app.git_stream(&["checkout", "-b", &name]);
                    }
                })))
            });
        }
        "window.hideall" => {
            super::with_app(|app| {
                app.left_tool = None;
                app.right_tool = None;
                app.bottom_tool = None;
                app.focus = Focus::Editor;
            });
        }
        "window.restore" => {
            super::with_app(|app| {
                app.left_tool = Some(Tool::Project);
                app.right_tool = None;
                app.bottom_tool = None;
                app.project_w = 240.0;
                app.right_w = 360.0;
                app.bottom_h = 280.0;
            });
        }
        "edit.blame"=>{super::with_app(|a|a.annotate());}
        "edit.resolve"=>{super::with_app(super::diff::merge::open);}
        "edit.history"=>{super::with_app(|a|a.show_history());}
        "tree.nest"=>{super::with_app(|app|{
            let old=app.rows.get(app.tree_sel).map(|r|r.path.clone());
            let on=crate::state::get("tree.nest").as_deref()==Some("1");
            crate::state::set("tree.nest",if on{"0"}else{"1"});
            if let (Some(tree),Some(path))=(&mut app.tree,&old){tree.reveal(path);}
            app.refresh_rows();
            if let Some(i)=app.rows.iter().position(|r|Some(&r.path)==old.as_ref()){app.tree_sel=i;}
        });}
        "tabs.right"|"tabs.down" => {super::with_app(|app|app.split_editor(c=="tabs.down"));},
        "tabs.unsplit" => {super::with_app(|app|app.split=None);},
        "tabs.closeothers" => {
            super::with_app(|app| {
                // A tab whose save fails stays open, so track where the kept tab moves to.
                let mut keep = app.active;
                for i in (0..app.docs.len()).rev() {
                    if i != keep {
                        let before = app.docs.len();
                        app.close_tab(i);
                        if app.docs.len() < before && i < keep {
                            keep -= 1;
                        }
                    }
                }
                app.active = keep.min(app.docs.len().saturating_sub(1));
            });
        }
        "tabs.closeall" => {
            super::with_app(|app| {
                // One pass from the end: a tab that cannot be saved stays open instead of
                // retrying forever on the UI thread.
                for i in (0..app.docs.len()).rev() {
                    app.close_tab(i);
                }
            });
        }
        "update.install" => {
            super::with_app(super::update::install);
        }
        "update.notes" => super::update::open_notes(),
        "tree.refresh" => {
            super::with_app(|app| {
                if let Some(t) = app.tree.as_mut() {
                    t.refresh();
                }
                app.refresh_rows();
            });
        }
        _ => {}
    }
}

fn reveal(p: &Path) {
    let mut cmd = std::process::Command::new("explorer");
    if p.is_file() {
        cmd.arg(format!("/select,{}", p.display()));
    } else {
        cmd.arg(p);
    }
    let _ = cmd.spawn();
}

fn run_path_cmd(_hwnd: HWND, c: &'static str, p: PathBuf) {
    match c {
        "tree.newfile" | "tree.newpy" | "tree.newdir" | "tree.newpkg" => {
            let (title, label) = match c {
                "tree.newdir" => ("New Directory", "Name:"),
                "tree.newpkg" => ("New Python Package", "Name:"),
                "tree.newpy" => ("New Python File", "Name:"),
                _ => ("New File", "Name:"),
            };
            super::with_app(|app| {
                app.open_dialog(Box::new(InputDialog::new(title, label, "", move |app, name| {
                    let name = name.trim();
                    if name.is_empty() {
                        return;
                    }
                    let target = p.join(name);
                    let r = match c {
                        "tree.newdir" => std::fs::create_dir_all(&target),
                        "tree.newpkg" => std::fs::create_dir_all(&target).and_then(|_| std::fs::write(target.join("__init__.py"), "")),
                        _ => {
                            let target = if c == "tree.newpy" && !name.ends_with(".py") { p.join(format!("{name}.py")) } else { target.clone() };
                            if target.exists() {
                                Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "the file already exists"))
                            } else {
                                if let Some(parent) = target.parent() {
                                    let _ = std::fs::create_dir_all(parent);
                                }
                                std::fs::write(&target, "").map(|_| {
                                    app.refresh_tree_keep();
                                    app.open_file(&target);
                                })
                            }
                        }
                    };
                    match r {
                        Ok(()) => app.refresh_tree_keep(),
                        Err(e) => app.notice("Cannot create", format!("{}: {e}", p.join(name).display()), 2, vec![]),
                    }
                })))
            });
        }
        "tree.rename" => {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            super::with_app(|app| {
                let initial = name.clone();
                app.open_dialog(Box::new(InputDialog::new("Rename", "New name:", &initial, move |app, new| {
                    let new = new.trim();
                    if new.is_empty() || new == name {
                        return;
                    }
                    let target = p.with_file_name(new);
                    app.save_all();
                    match std::fs::rename(&p, &target) {
                        Ok(()) => {
                            for d in &mut app.docs {
                                if let Some(dp) = d.doc.path.clone()
                                    && let Ok(rest) = dp.strip_prefix(&p)
                                {
                                    d.doc.path = Some(if rest.as_os_str().is_empty() { target.clone() } else { target.join(rest) });
                                }
                            }
                            app.refresh_tree_keep();
                        }
                        Err(e) => app.notice("Cannot rename", format!("{}: {e}", p.display()), 2, vec![]),
                    }
                })))
            });
        }
        "tree.delete" => {
            super::with_app(|app| {
                if app.selected_paths().contains(&p) { app.confirm_tree_delete(); }
            });
        }
        "tree.copypath" => {
            super::with_app(|app| {
                if app.selected_paths().contains(&p) { app.copy_tree_paths(); } else { super::sys::clipboard_set(app.hwnd, &p.to_string_lossy()); }
                app.flash("Path copied");
            });
        }
        "tree.copyrel" => {
            super::with_app(|app| {
                let rel = app.project.as_ref().and_then(|pr| p.strip_prefix(pr).ok()).map(|r| r.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().into_owned());
                super::sys::clipboard_set(app.hwnd, &rel);
                app.flash("Relative path copied");
            });
        }
        "tree.cut" | "tree.copy" => {
            super::with_app(|app| {
                app.tree_clipboard = Some((p.clone(), c == "tree.cut"));
                app.flash(if c == "tree.cut" { "Cut" } else { "Copied" });
            });
        }
        "tree.paste" => {
            super::with_app(|app| {
                let Some((src, cut)) = app.tree_clipboard.clone() else { return };
                let Some(name) = src.file_name() else { return };
                let mut dst = p.join(name);
                if dst == src {
                    let stem = src.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    let ext = src.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
                    dst = p.join(format!("{stem}_copy{ext}"));
                }
                let r = if cut { std::fs::rename(&src, &dst) } else { copy_recursive(&src, &dst) };
                match r {
                    Ok(()) => {
                        if cut {
                            app.tree_clipboard = None;
                        }
                        app.refresh_tree_keep();
                    }
                    Err(e) => app.notice("Cannot paste", format!("{}: {e}", dst.display()), 2, vec![]),
                }
            });
        }
        "tree.find" => {
            super::with_app(|app| {
                app.find_scope = Some(p.clone());
                app.show_tool(Tool::Find);
            });
        }
        "tree.run" | "tree.debug" => {
            super::with_app(|app| {
                app.open_file(&p);
                if c == "tree.run" { app.run_current() } else { app.debug_current() }
            });
        }
        "tree.reveal" => reveal(&p),
        "tree.terminal" => {
            super::with_app(|app| {
                app.ide.term_cwd = Some(p.clone());
                app.show_tool(Tool::Terminal);
            });
        }
        _ => {}
    }
}

fn copy_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    if src.is_dir() {
        std::fs::create_dir_all(dst)?;
        for e in std::fs::read_dir(src)? {
            let e = e?;
            copy_recursive(&e.path(), &dst.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(src, dst).map(|_| ())
    }
}

impl App {
    /// Re-reads the Project view, keeping expanded folders and the selection.
    pub fn refresh_tree_keep(&mut self) {
        let sel = self.rows.get(self.tree_sel).map(|r| r.path.clone());
        if let Some(t) = self.tree.as_mut() {
            t.refresh();
        }
        self.refresh_rows();
        if let Some(s) = sel
            && let Some(i) = self.rows.iter().position(|r| r.path == s)
        {
            self.tree_sel = i;
        }
    }

    pub fn set_theme(&mut self, name: &str) {
        let dark = match name {
            "dark" => true,
            "light" => false,
            _ => crate::theme::system_dark(),
        };
        crate::state::set("theme", name);
        self.theme = if dark { crate::theme::Theme::DARK } else { crate::theme::Theme::LIGHT };
        super::set_dark_frame(self.hwnd, dark);
    }

    pub fn toggle_view_mode(&mut self, mode: &str) {
        match mode {
            "zen" => {
                self.zen = !self.zen;
                if self.zen {
                    self.left_tool = None;
                    self.right_tool = None;
                    self.bottom_tool = None;
                }
                if self.zen != self.full_screen {
                    self.set_full_screen(self.zen);
                }
            }
            "distraction" => {
                self.distraction_free = !self.distraction_free;
                if self.distraction_free {
                    self.left_tool = None;
                    self.right_tool = None;
                    self.bottom_tool = None;
                }
            }
            "fullscreen" => {
                let on = !self.full_screen;
                self.set_full_screen(on);
            }
            _ => {}
        }
        if !self.zen && !self.distraction_free && self.left_tool.is_none() && self.project.is_some() {
            self.left_tool = Some(Tool::Project);
        }
    }

    pub fn new_scratch(&mut self) {
        let dir = crate::state::data_dir().map(|d| d.join("scratches")).unwrap_or_else(std::env::temp_dir);
        let _ = std::fs::create_dir_all(&dir);
        let mut n = 1;
        let path = loop {
            let p = dir.join(format!("scratch_{n}.py"));
            if !p.exists() {
                break p;
            }
            n += 1;
        };
        if std::fs::write(&path, "").is_ok() {
            self.open_file(&path);
        }
    }

    pub fn reload_all(&mut self) {
        for d in &mut self.docs {
            if let Some(p) = d.doc.path.clone()
                && !d.doc.dirty()
                && let Ok(nd) = crate::model::editor::Document::open(&p)
            {
                let (caret, scroll) = (d.doc.caret, d.doc.scroll_line);
                d.doc = nd;
                d.doc.caret = caret.min(d.doc.rope.len_chars());
                d.doc.anchor = d.doc.caret;
                d.doc.scroll_line = scroll;
            }
        }
        self.refresh_tree_keep();
        self.flash("Reloaded from disk");
    }
}
