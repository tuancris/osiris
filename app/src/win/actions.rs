//! Menus of the title bar, stripes and context menus, and the code that runs
//! a menu [`Action`]. Menu contents follow the original workbench.

pub(crate) mod project_menu;
pub use project_menu::ProjectMenuState;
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
                    {
                        // OpenIDEA's Theme submenu: the built-in themes, then Appearance settings.
                        let cur = crate::state::get("theme").unwrap_or_else(|| "light".into());
                        let _ = dark;
                        let mut v: Vec<MenuItem> = crate::theme::Theme::BUILTIN.iter()
                            .map(|(id, label)| m(*label, Action::Theme((*id).into())).checked(cur == *id)).collect();
                        v.push(MenuItem::sep());
                        v.push(m("Appearance…", Action::Settings(Some("Appearance".into()))).icon(icons::APPEARANCE));
                        v
                    },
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
                    m("Run to Cursor", Action::Cmd("debug.runtocursor")).key("Alt+F9").enabled(self.ide.dap.is_some()),
                    m("Pause Program", Action::Cmd("debug.pause")).enabled(self.ide.dap.is_some()),
                    m("Stop Debugging", Action::Cmd("debug.stop")).enabled(self.ide.dap.is_some()),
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
                    m("Start SSH Session…", Action::Panel(Tool::RemoteHost, 80)),
                    m("Browse SSH Host…", Action::Tool(Tool::RemoteHost)),
                    m("SSH Configurations…", Action::Settings(Some("SSH Configurations".into()))),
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
        if let Some(p) = self.vcs_root.as_ref().or(self.project.as_ref()) {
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

    pub(super) fn output_menu(&self,tab:bool)->Vec<MenuItem>{
        let sel=if tab{None}else{self.console_selection_text()};
        let mut v=vec![m("Copy",sel.map_or(Action::None,Action::CopyText)).key("Ctrl+C").enabled(!tab&&self.console_sel.is_some_and(|s|!s.is_empty())),
            m("Select All",Action::Cmd("output.selectall")).key("Ctrl+A"),
            MenuItem::sep(),
            m("Copy All",Action::Cmd("output.copy")),
            m("Scroll to Top",Action::Cmd("output.top")),
            m("Scroll to End",Action::Cmd("output.end")).checked(self.console_follow),
            m("Clear All",Action::Cmd("output.clear"))];
        if tab{
            v.push(MenuItem::sep());
            v.push(m("Close",Action::Cmd("output.close")));
            v.push(m("Close Saved Logs",Action::Cmd("output.past")).enabled(!self.past_runs.is_empty()));
        }
        v
    }
    pub fn select_run_tab(&mut self,i:usize){
        self.run_horizontal=0.;
        if i>0 && i<=self.sessions.len(){
            std::mem::swap(&mut self.runner,&mut self.sessions[i-1]);self.run_tab=0;self.run_page=0;
        }else{self.run_tab=i;}
        self.console_follow=true;
    }
    pub fn output_command(&mut self,c:&str){
        match c{
            "output.top"=>{self.console_scroll=0.;self.console_follow=false;}
            "output.end"=>self.console_follow=true,
            "output.selectall"=>{self.focus=super::app::Focus::Console;self.console_select_all();}
            "output.close"=>self.close_run(self.run_tab,false),
            "output.past"=>{self.past_runs.clear();self.select_run_tab(0);}
            "output.copy"|"output.clear"=>{
                let clear=c=="output.clear";
                let join=|lines:&[(crate::model::run::Stream,String)]|lines.iter().map(|(_,s)|s.as_str()).collect::<Vec<_>>().join("\r\n");
                let text=if self.bottom_tool==Some(Tool::Run)&&self.run_tab>self.sessions.len(){
                    let Some((_,lines))=self.past_runs.get_mut(self.run_tab-1-self.sessions.len())else{return};
                    if clear{*lines=Default::default();String::new()}else{join(lines)}
                }else{
                    let console=if self.bottom_tool==Some(Tool::Debug){
                        let Some(d)=&self.ide.dap else{return};d.console.clone()
                    }else{self.runner.console.clone()};
                    let mut data=console.lock();
                    if clear{data.lines.clear();data.revision+=1;String::new()}else{join(&data.lines)}
                };
                if clear{self.console_follow=true;self.console_sel=None;}else{super::sys::clipboard_set(self.hwnd,&text);}
            }
            _=>{}
        }
    }
    fn file_items(&self)->Vec<MenuItem>{
        let Some(d)=self.doc()else{return vec![]};
        let Some(p)=&d.doc.path else{return vec![]};
        let line=d.doc.line_col(d.doc.caret).0+1;
        let mut v=self.path_menu(p,false,vec![p.clone()]);
        v.retain(|i|matches!(i.label.as_str(),"File Color"|"Copy Path/Reference…"|"Git"|"Local History"|"Send to Agent"|"Open In"|"Compare With…"));
        for item in &mut v{
            if item.label.starts_with("Copy Path"){
                item.children.insert(1,m("Absolute Path with line number",Action::CopyText(format!("{}:{line}",p.display()))));
                if let Some(rel)=self.project.as_ref().and_then(|root|p.strip_prefix(root).ok()){
                    item.children.push(m("Path with line number",Action::CopyText(format!("{}:{line}",rel.display()))));
                }
            }
            for i in std::iter::once(&mut item.action).chain(item.children.iter_mut().map(|i|&mut i.action)){
                if let Action::PathCmd("tree.copypath",path)=i{*i=Action::CopyText(path.display().to_string());}
                if let Action::PathCmd(c,path)=i && c.starts_with("project."){*i=Action::SinglePath(c,path.clone());}
            }
        }
        v.push(m("Compare with Clipboard",Action::Cmd("edit.clipdiff")));
        v.push(m("Rename File…",Action::PathCmd("tree.rename",p.clone())));
        v.push(m("Select in Project View",Action::Menu(id::LOCATE)));
        v
    }
    fn in_group(&self,i:usize)->bool{
        self.split.is_none()||self.docs[i].secondary==self.docs[self.active].secondary
    }
    pub fn tab_menu(&self)->Vec<MenuItem>{
        let mut v=vec![m("Close",Action::Menu(id::CLOSE_TAB)).key("Ctrl+F4")];
        for (label,c) in [("Close Other Tabs","tabs.closeothers"),("Close All Tabs","tabs.closeall"),
            ("Close Unmodified Tabs","tabs.clean"),("Close All but Pinned","tabs.unpinned"),
            ("Close Tabs to the Left","tabs.leftclose"),("Close Tabs to the Right","tabs.rightclose")]{
            v.push(m(label,Action::Cmd(c)).enabled((0..self.docs.len()).any(|i|self.close_match(i,c))));
        }
        v.push(MenuItem::sep());
        v.extend(self.file_items());
        v.extend([MenuItem::sep(),m("Split Right",Action::Cmd("tabs.right")),m("Split Down",Action::Cmd("tabs.down")),
            m("Unsplit All",Action::Cmd("tabs.unsplit")).enabled(self.split.is_some()),
            m(if self.docs[self.active].pinned{"Unpin Tab"}else{"Pin Tab"},Action::Cmd("tabs.pin")),
            m("Configure Editor Tabs…",Action::Settings(Some("Editor Tabs".into())))]);
        v
    }
    fn close_match(&self,i:usize,c:&str)->bool{
        let d=&self.docs[i];
        self.in_group(i)&&(!d.pinned||c=="tabs.closeall")&&match c{
            "tabs.closeothers"=>i!=self.active,"tabs.clean"=>!d.doc.dirty(),
            "tabs.leftclose"=>i<self.active,"tabs.rightclose"=>i>self.active,
            "tabs.unpinned"|"tabs.closeall"=>true,_=>false
        }
    }
    pub fn close_group(&mut self,c:&str){
        let indices:Vec<_>=(0..self.docs.len()).rev().filter(|&i|self.close_match(i,c)).collect();
        for i in indices{self.close_tab(i);}
        self.refresh_title();
    }
    /// Right click in the editor.
    pub fn editor_context_menu(&self) -> Vec<MenuItem> {
        let has_sel = self.doc().is_some_and(|d| d.doc.has_selection());
        let title = self.doc().map(|d| d.doc.title()).unwrap_or_default();
        let mut items=vec![
            MenuItem::sub("Go To",vec![
            m("Go to Declaration or Usages", Action::Cmd("goto.declaration")).key("Ctrl+B"),
            m("Find Usages", Action::Cmd("find.usages")).key("Alt+F7")]),
            m("Quick Documentation", Action::Cmd("code.quickdoc")).key("Ctrl+Q"),
            MenuItem::sub("Folding",vec![m("Expand",Action::Cmd("fold.expand")),m("Collapse",Action::Cmd("fold.collapse")),
                m("Expand All",Action::Cmd("fold.expandall")),m("Collapse All",Action::Cmd("fold.collapseall"))]),
            MenuItem::sub("Refactor", vec![m("Rename…", Action::Cmd("refactor.rename")).key("Shift+F6")]),
            m("Reformat Code", Action::Cmd("code.reformat")).key("Ctrl+Alt+L"),
            m("Show Context Actions", Action::Cmd("code.actions")).key("Alt+Enter"),
            m("Annotate with Git Blame",Action::Cmd("edit.blame")),
            m("Resolve Conflicts…",Action::Cmd("edit.resolve")),
            m("Find…",Action::Menu(id::FIND)).key("Ctrl+F"),
            MenuItem::sep(),
            m("Cut", Action::Menu(id::CUT)).key("Ctrl+X").enabled(has_sel),
            m("Copy", Action::Menu(id::COPY)).key("Ctrl+C").enabled(has_sel),
            m("Copy Path", Action::Cmd("edit.copypath")).key("Ctrl+Shift+C"),
            m("Paste", Action::Menu(id::PASTE)).key("Ctrl+V"),
            MenuItem::sep(),
            m("Comment with Line Comment", Action::Menu(id::COMMENT)).key("Ctrl+/"),
            m("Toggle Bookmark", Action::Cmd("bookmark.toggle")).key("F11"),
            m("Toggle Line Breakpoint", Action::Cmd("debug.breakpoint")).key("Ctrl+F8"),
            m("Run to Cursor", Action::Cmd("debug.runtocursor")).key("Alt+F9").enabled(self.ide.dap.as_ref().is_some_and(|d|d.state==crate::model::dap::State::Stopped)),
            MenuItem::sep(),
            m(&format!("Run '{title}'"), Action::Menu(id::RUN)).icon(icons::RUN).key("Ctrl+Shift+F10"),
            m(&format!("Debug '{title}'"), Action::Cmd("run.debug")).icon(icons::DEBUG),
            MenuItem::sep(),
            m("Select All",Action::Menu(id::SELECT_ALL)).key("Ctrl+A"),
            m("Duplicate Line or Selection",Action::Menu(id::DUPLICATE)).key("Ctrl+D"),
        ];
        if self.doc().and_then(|d|d.doc.path.as_deref()).and_then(|p|p.parent()?.file_name()?.to_str()).is_some_and(|s|s.starts_with("osiris-ssh-")){
            items.insert(0,m("Upload to SSH Host…",Action::Panel(Tool::RemoteHost,81)));
        }

        items.extend(self.file_items());
        items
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
                    let items = self.tree_context_menu(&p,d);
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
            Some(Hit::Tab(i)|Hit::TabClose(i)) if i<self.docs.len()=>{
                self.active=i;
                self.focus=Focus::Editor;
                self.refresh_title();
                self.open_menu(self.tab_menu(),x,y);
            }
            Some(Hit::DebugVar(i))=>{
                if let Some(rows)=self.ide.dap.as_mut().map(|d|d.rows()) && let Some(r)=rows.get(i){
                    let mut items=vec![m("Copy Name",Action::CopyText(r.name.clone())),
                        m("Copy Value",Action::CopyText(r.value.clone())).enabled(!r.scope),
                        m("Copy Name and Value",Action::CopyText(format!("{} = {}",r.name,r.value))).enabled(!r.scope),
                        MenuItem::sep()];
                    let d=self.ide.dap.as_ref();
                    if let Some(n)=r.key.strip_prefix("#watch").and_then(|n|n.parse::<usize>().ok()){
                        items.push(m("Remove Watch",Action::RemoveWatch(n)));
                    }else if let Some(e)=d.and_then(|d|d.expr_for_key(&r.key)).filter(|_|!r.scope){
                        items.push(m("Add to Watches",Action::AddWatch(e)));
                    }
                    items.push(m("New Watch…",Action::Cmd("debug.watch")));
                    self.open_menu(items,x,y);
                }
            }
            Some(Hit::DebugFrame(i))=>{
                if let Some(f)=self.ide.dap.as_ref().and_then(|d|d.frames.get(i)){
                    let mut items=vec![m("Copy Frame Name",Action::CopyText(f.name.clone()))];
                    if let Some(p)=&f.path{items.push(m("Copy Source Location",Action::CopyText(format!("{}:{}",p.display(),f.line))));}
                    self.open_menu(items,x,y);
                }
            }
            Some(Hit::RunTab(i)|Hit::CloseRun(i))=>{
                self.select_run_tab(i);
                self.open_menu(self.output_menu(true),x,y);
            }
            Some(Hit::Console|Hit::ConsoleLink(_)) if matches!(self.bottom_tool,Some(Tool::Run|Tool::Debug))=>{
                self.open_menu(self.output_menu(false),x,y);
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
        Action::AddWatch(e) => {
            super::with_app(|app| app.debug_cmd(|d| d.add_watch(e)));
        }
        Action::RemoveWatch(i) => {
            super::with_app(|app| app.debug_cmd(|d| d.remove_watch(i)));
        }
        Action::CodeAction(i) => {
            super::with_app(|app| app.run_code_action(i));
        }
        Action::Thread(id)=>{super::with_app(|a|a.debug_cmd(|d|d.select_thread(id)));}
        Action::Cmd(c) => run_cmd(hwnd, c),
        Action::SinglePath(c,p)=>{super::with_app(|a|a.dispatch_project(c,p,true));}
        Action::CopyText(text)=>super::sys::clipboard_set(hwnd,&text),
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
        "debug.runtocursor" => {
            super::with_app(|app| app.run_to_cursor());
        }
        "debug.stop" => {
            super::with_app(|app| app.stop_debug());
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
        "tabs.pin"=>{super::with_app(|a|if let Some(d)=a.docs.get_mut(a.active){d.pinned=!d.pinned});}
        "tabs.closeothers"|"tabs.closeall"|"tabs.leftclose"|"tabs.rightclose"|"tabs.unpinned"|"tabs.clean"=>{super::with_app(|a|a.close_group(c));}
        _ if c.starts_with("output.")=>{super::with_app(|a|a.output_command(c));}
        _ if c.starts_with("fold.")=>{super::with_app(|a|if let Some(d)=a.doc_mut(){match c{
            "fold.expand"=>d.doc.expand_at_caret(),"fold.collapse"=>d.doc.collapse_at_caret(),
            "fold.expandall"=>d.doc.expand_all(),_=>d.doc.collapse_all()
        }});}
        "edit.clipdiff"=>{super::with_app(|a|{
            use super::diff::*;
            let Some(text)=super::sys::clipboard_get(a.hwnd)else{a.flash("No text on clipboard");return};
            let Some(d)=a.doc()else{return};
            let Some(path)=d.doc.path.clone()else{return};
            let file=DiffRequest{path,left:DiffSide{title:"Clipboard".into(),text},right:DiffSide{title:"Editor".into(),text:d.doc.rope.to_string()},right_editable:false};
            open_diff(a,DiffSet{title:"Compare with Clipboard".into(),files:vec![file],selected:0});
        });}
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
    if c.starts_with("project.") {
        super::with_app(|a| a.project_command(c,p));
        return;
    }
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
                    if !project_menu::valid_name(name) { app.flash("Invalid name"); return; }
                    let target = p.join(name);
                    let r = match c {
                        "tree.newdir" => std::fs::create_dir_all(&target),
                        "tree.newpkg" => std::fs::create_dir(&target).and_then(|_| std::fs::File::create_new(target.join("__init__.py")).map(drop)),
                        _ => {
                            let target = if c == "tree.newpy" && !name.ends_with(".py") { p.join(format!("{name}.py")) } else { target.clone() };
                            if target.exists() {
                                Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "the file already exists"))
                            } else {
                                if let Some(parent) = target.parent() {
                                    let _ = std::fs::create_dir_all(parent);
                                }
                                std::fs::File::create_new(&target).map(|_| {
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
                    if !project_menu::valid_name(new) { app.flash("Invalid name"); return; }
                    let target = p.with_file_name(new);
                    if target.exists() { app.flash("Name already exists"); return; }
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
        crate::state::set("theme", name);
        self.theme = crate::theme::Theme::by_id(name);
        super::set_dark_frame(self.hwnd, self.theme.dark);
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
