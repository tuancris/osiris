use super::*;
use crate::win::{
    gfx::{Align, Font, R},
    menu::Menu,
};
use crate::win::{settings, sys, with_app};
use ide_workspace::{settings::SettingsStore, workspace::Workspace};
#[allow(dead_code)]
mod shared {
    include!("../../../../crates/ide-host/src/menu_spec.rs");
}
use shared::Entry;
fn roots() -> &'static [Entry] {
    static DATA: std::sync::OnceLock<Vec<Entry>> = std::sync::OnceLock::new();
    DATA.get_or_init(|| shared::spec(shared::Os::Windows))
}
impl App {
    pub fn main_menu(&self) -> Vec<MenuItem> {
        self.entries(roots())
    }
    fn entries(&self, list: &[Entry]) -> Vec<MenuItem> {
        let mut out = vec![];
        for e in list {
            match e {
                Entry::Submenu { id, label, children } => {
                    let mut v = self.entries(children);
                    if *id == "new" && self.project.is_some() {
                        if let Ok(files) = std::fs::read_dir(templates()) {
                            let mut choices: Vec<_> = files
                                .flatten()
                                .filter(|f| f.file_type().is_ok_and(|t| t.is_file()))
                                .map(|f| {
                                    m(&f.file_name().to_string_lossy(), Action::PathCmd("template.create", f.path()))
                                })
                                .collect();
                            choices.sort_by(|a, b| a.label.cmp(&b.label));
                            if !choices.is_empty() {
                                v.push(MenuItem::sep());
                                v.extend(choices);
                            }
                        }
                    }
                    if *id == "tools" {
                        for t in [Tool::PythonConsole, Tool::PythonPackages, Tool::Terminal, Tool::GraphQL] {
                            v.push(m(t.title(), Action::Tool(t)).key(t.shortcut()))
                        }
                    }
                    if !v.is_empty() {
                        out.push(MenuItem::sub(*label, v))
                    }
                }
                Entry::Action { id, label, hint, .. } => out.push(self.binding(id, label, hint.unwrap_or(""))),
                Entry::Separator => {
                    if out.last().is_some_and(|i| !i.separator) {
                        out.push(MenuItem::sep())
                    }
                }
                Entry::RecentProjects => {
                    for p in crate::state::get("recent")
                        .unwrap_or_default()
                        .split('|')
                        .filter(|s| !s.is_empty())
                        .take(shared::MAX_RECENT)
                        .map(PathBuf::from)
                    {
                        out.push(MenuItem::new(p.display().to_string(), Action::OpenRecent(p)))
                    }
                }
                Entry::Dynamic("toolWindows") => {
                    let mut tools = Tool::ALL.to_vec();
                    tools.sort_by_key(|t| t.title());
                    for t in tools {
                        out.push(m(t.title(), Action::Tool(t)).icon(t.icon()).key(t.shortcut()))
                    }
                }
                _ => {}
            }
        }
        if out.last().is_some_and(|i| i.separator) {
            out.pop();
        }
        out
    }
    pub(crate) fn source_action(&mut self, id: &'static str, path: &std::path::Path) -> Option<Action> {
        if !path.is_file() { self.flash("File no longer exists"); return None; }
        self.open_file(path);
        if self.doc()?.doc.path.as_deref() != Some(path) { return None; }
        let item = self.binding(id, "", "");
        (item.enabled && !matches!(item.action, Action::None | Action::ChooseSource(_))).then_some(item.action)
    }

    /// What an OpenIDEA action id runs here (`Action::None`: unavailable).
    #[cfg(test)]
    pub fn resolve(&self, c: &'static str) -> Action {
        let item = self.binding(c, "", "");
        if item.enabled { item.action } else { Action::None }
    }

    pub(super) fn binding(&self, c: &'static str, label: &str, hint: &str) -> MenuItem {
        use Action::{Cmd as C, Menu as A, Tool as T};
        use id::*;
        let doc = self.doc().is_some();
        let path = self.doc().and_then(|d| d.doc.path.as_ref());
        let project = self.project.is_some();
        let single = |s| path.map(|p| Action::SinglePath(s, p.clone())).unwrap_or(Action::None);
        let (action, key) = match c {
            _ if let Some((on, key)) = crate::win::search::commands::supports(self, c) => (if on { C(c) } else { Action::None }, if key.is_empty() { hint } else { key }),
            _ if let Some((on, key)) = crate::win::navwin::supports(self, c) => (if on { C(c) } else { Action::None }, key),
            _ if let Some(on) = crate::win::viewers::supports(self, c).or_else(|| crate::win::http::supports(self, c)).or_else(|| crate::win::panels::services::supports(self, c)).or_else(|| crate::win::panels::database::supports(self, c)) => (if on { C(c) } else { Action::None }, ""),
            "file.importSettings"
            | "workspace.create"
            | "workspace.open"
            | "file.newProject"
            | "welcome.recentProjects"
            | "file.newUntitled" => (C(c), ""),
            "project.attach" if project => (C(c), ""),
            "workspace.manage" if project => (C(c), ""),
            "file.openProject" => (A(OPEN_PROJECT), ""),
            "file.openFile" => (A(OPEN_FILE), ""),
            "file.new" if project => (C(c), ""),
            "file.newScratchFile" => (C("file.scratch"), "Ctrl+Alt+Shift+Insert"),
            "file.openInNewWindow" | "window.new" | "file.togglePowerSave" | "file.exportSettings" => (C(c), ""),
            "file.renameProject" | "file.invalidateCaches" if project => (C(c), ""),
            "file.closeProject" if project => (A(CLOSE_PROJECT), ""),
            "file.saveAs" if doc => (C(c), "Ctrl+Shift+S"),
            "file.save" => (A(SAVE_ALL), "Ctrl+S"),
            "file.reloadAllFromDisk" => (C("file.reload"), ""),
            "templates.saveFileAsTemplate" if doc => (C(c), ""),
            "file.lineSeparators.crLf" | "file.lineSeparators.lf" | "file.lineSeparators.cr" | "file.toggleReadOnly" if path.is_some() => {
                (C(c), "")
            }
            "file.projectStructure" => (Action::ProjectStructure, "Ctrl+Alt+Shift+S"),
            "file.settings" => (Action::Settings(None), "Ctrl+Alt+S"),
            "tools.languageServers" => (Action::Settings(Some("Language Servers".into())), ""),
            "file.newProjectsSettings" => (C(c), ""),
            "app.quit" => (A(EXIT), ""),
            "edit.undo" => (A(UNDO), "Ctrl+Z"),
            "edit.redo" => (A(REDO), "Ctrl+Shift+Z"),
            "edit.copy" => (A(COPY), "Ctrl+C"),
            "edit.cut" => (A(CUT), "Ctrl+X"),
            "edit.paste" | "code.pasteAsPlainText" => (A(PASTE), hint),
            "edit.selectAll" => (A(SELECT_ALL), "Ctrl+A"),
            "editor.copyPath" => (C("edit.copypath"), "Ctrl+Shift+C"),
            "find.inFile" => (A(FIND), "Ctrl+F"),
            "find.replaceInFile" => (C("edit.replace"), "Ctrl+R"),
            "find.inPath" => (T(Tool::Find), "Ctrl+Shift+F"),
            "find.replaceInPath" if project => {
                (Action::SinglePath("project.replace", self.project.clone().unwrap()), "")
            }
            "find.usages" | "find.showUsages" => (C("find.usages"), "Alt+F7"),
            "toolwindow.hideAll" => (C("window.hideall"), "Ctrl+Shift+F12"),
            "editor.toggleZen" => (Action::ViewMode("distraction".into()), ""),
            "view.toggleZenMode" => (Action::ViewMode("zen".into()), ""),
            "window.toggleFullScreen" => (Action::ViewMode("fullscreen".into()), ""),
            "view.toggleTheme" => (A(THEME), ""),
            "view.notifications" => (T(Tool::Notifications), ""),
            "diff.compareWithClipboard" => (C("edit.clipdiff"), ""),
            "navigate.searchEverywhere" => (C("search.everywhere"), "Double Shift"),
            "navigate.gotoFile" => (A(GOTO_FILE), "Ctrl+Shift+N"),
            "navigate.gotoLine" => (C("goto.line"), "Ctrl+G"),
            "navigate.back" => (C("nav.back"), "Ctrl+Alt+Left"),
            "navigate.forward" => (C("nav.forward"), "Ctrl+Alt+Right"),
            "navigate.declaration" => (C("goto.declaration"), "Ctrl+B"),
            "navigate.fileStructure" => (T(Tool::Structure), "Alt+7"),
            "navigate.selectIn" => (A(LOCATE), "Alt+F1"),
            "navigate.toggleBookmark" => (C("bookmark.toggle"), "F11"),
            "navigate.showBookmarks" => (T(Tool::Bookmarks), "Alt+2"),
            "code.completion" => (C("code.complete"), "Ctrl+Space"),
            "code.parameterInfo" => (C(c), "Ctrl+P"),
            "code.quickDocumentation" => (C("code.quickdoc"), "Ctrl+Q"),
            "code.showIntentions" => (C("code.actions"), "Alt+Enter"),
            "code.reformat" => (C(c), "Ctrl+Alt+L"),
            "code.commentLine" => (A(COMMENT), "Ctrl+/"),
            "code.duplicateLine" => (A(DUPLICATE), "Ctrl+D"),
            "code.moveLineUp" => (C("code.lineup"), "Alt+Shift+Up"),
            "code.moveLineDown" => (C("code.linedown"), "Alt+Shift+Down"),
            "code.foldToggle"
            | "code.deleteLine"
            | "code.sortLines"
            | "code.reverseLines"
            | "editor.toggleLocalWhitespaces"
            | "editor.toggleLocalLineNumbers"
            | "editor.toggleLocalIndentGuides" => (C(c), ""),
            "code.foldAll" => (C("fold.collapseall"), ""),
            "code.unfoldAll" => (C("fold.expandall"), ""),
            "analyze.inspectCode" => (T(Tool::InspectionResults), ""),
            "analyze.locateDuplicates" => (T(Tool::Duplicates), ""),
            "refactor.rename" => (C(c), "Shift+F6"),
            "refactor.move" => (single("project.move"), "F6"),
            "project.copyElement" => (single("project.duplicate"), "F5"),
            "build.buildProject" if project => (C(c), "Ctrl+F9"),
            "build.buildModule" if project => (
                Action::SinglePath(
                    "project.build",
                    path.and_then(|p| p.parent())
                        .map(Path::to_path_buf)
                        .unwrap_or_else(|| self.project.clone().unwrap()),
                ),
                "",
            ),
            "run.run" => (A(RUN), "Shift+F10"),
            "run.debug" => (C(c), "Shift+F9"),
            "run.stop" => (A(STOP), "Ctrl+F2"),
            "run.chooseConfig" | "run.chooseDebugConfig" => (C(c), ""),
            "runAnything.show" => (Action::RunAnything, "Ctrl, Ctrl"),
            "run.editConfigs" => (C("run.configs"), ""),
            "debug.resume" => (C(c), "F9"),
            "debug.pause" => (C(c), ""),
            "debug.stepOver" => (C("debug.over"), "F8"),
            "debug.stepInto" => (C("debug.into"), "F7"),
            "debug.stepOut" => (C("debug.out"), "Shift+F8"),
            "debug.runToCursor" => (C("debug.runtocursor"), "Alt+F9"),
            "debug.evaluate" => (C(c), "Alt+F8"),
            "debug.toggleBreakpoint" => (C("debug.breakpoint"), "Ctrl+F8"),
            "vcs.commit" => (T(Tool::Commit), "Ctrl+K"),
            "vcs.merge" | "vcs.rebase" | "vcs.newTag" | "vcs.resetHead" | "vcs.compareWithBranch" | "vcs.newWorktree" | "vcs.unstash" | "vcs.clone" | "vcs.cloneProject" | "vcs.manageRemotes" | "vcs.checkoutRevision" => (C(c), hint),
            "vcs.push" => (C(c), "Ctrl+Shift+K"),
            "vcs.update" => (C(c), "Ctrl+T"),
            "vcs.pull" => (C(c), ""),
            "vcs.fetch" => (C(c), ""),
            "vcs.branches" => (C("git.branches"), ""),
            "vcs.newBranch" => (C("git.newbranch"), ""),
            "vcs.showLog" => (T(Tool::Git), "Alt+9"),
            "github.pullRequests" => (T(Tool::PullRequests), ""),
            "vcs.addToVcs" => (single("project.stage"), ""),
            "vcs.showDiff" => (single("project.diff"), ""),
            "vcs.nextChange" => (C(c), "Ctrl+Alt+Shift+Down"),
            "vcs.prevChange" => (C(c), "Ctrl+Alt+Shift+Up"),
            "vcs.annotate" => (C("edit.blame"), ""),
            "vcs.showHistory" => (C("edit.history"), ""),
            "vcs.localHistory" => (single("project.history"), ""),
            "localHistory.putLabel" => (single("project.label"), ""),
            "vcs.compareWithRevision" => (single("project.compareRevision"), ""),
            "vcs.showCurrentRevision" => (single("project.currentRevision"), ""),
            "vcs.ignoreShared" => (single("project.ignore"), ""),
            "vcs.ignoreLocal" => (single("project.exclude"), ""),
            "vcs.resolveConflicts" => (C("edit.resolve"), ""),
            "http.showToolWindow" => (T(Tool::HttpClient), ""),
            "db.showToolWindow" => (T(Tool::Database), ""),
            "ssh.startSession" => (Action::Panel(Tool::RemoteHost, 80), ""),
            "ssh.configurations" => (Action::Settings(Some("SSH Configurations".into())), ""),
            "deployment.browseRemoteHost" => (T(Tool::RemoteHost), ""),
            "layout.restoreDefault" => (C("window.restore"), ""),
            "editor.nextTab" | "editor.prevTab" | "toolwindow.focusEditor" | "navigate.findAction" => (C(c), ""),
            "editor.pinTab" => (C("tabs.pin"), ""),
            "editor.closeTab" => (A(CLOSE_TAB), "Ctrl+F4"),
            "editor.closeOtherTabs" => (C("tabs.closeothers"), ""),
            "editor.closeAllTabs" => (C("tabs.closeall"), ""),
            "editor.splitRight" => (C("tabs.right"), ""),
            "editor.splitDown" => (C("tabs.down"), ""),
            "editor.unsplitAll" | "editor.unsplit" => (C("tabs.unsplit"), ""),
            "help.keymapReference" => (Action::Settings(Some("Keymap".into())), ""),
            "app.whatsNew" => (C("app.whatsNew"), ""),
            "app.checkForUpdates" => (Action::CheckUpdates, ""),
            "app.about" => (A(ABOUT), ""),
            "code.collapseBlock" => (C("fold.collapse"), ""),
            _ if c.starts_with("macro.") => (C(c),""),
            "run.runContext"|"run.debugContext" if path.is_some() => (C(c),""),
            "run.rerunFailed" if self.bottom_tool == Some(Tool::Run) && self.has_tests() => (C("output.testFailed"),""),
            "debug.showExecutionPoint"|"debug.viewBreakpoints"|"debug.toggleBreakpointEnabled"|"find.highlightUsages"|"code.extendSelection"|"code.shrinkSelection"|"code.commentBlock"|"code.unwrap" => (C(c),""),
            "github.actions.show"=>(T(Tool::GitHubActions),""),
            "run.coverage"|"run.profile" if project => (C(c),""),
            "coverage.hide"|"view.zoomIn"|"view.zoomOut"|"view.resetZoom"|"layout.save"|"layout.saveCurrent"|"layout.restoreCurrent"|"code.showErrorDescription"|"debug.quickEvaluate"|"code.expressionTypeInfo"|"navigate.previousMethod"|"navigate.nextMethod"|"navigate.customRegion"|"code.collapseDocComments"|"code.expandDocComments"|"code.surroundWith"|"code.insertLiveTemplate"|"code.surroundWithLiveTemplate"|"code.saveAsLiveTemplate"|"code.pasteFromHistory" => (C(c),""),
            "view.quickSwitchScheme"=>(A(THEME),""),
            "db.newDataSource" => (Action::Panel(Tool::Database,0),""),
            "db.openConsole" => (Action::Panel(Tool::Database,17),""),
            "view.toggleToolbar"|"view.toggleStatusBar"|"view.toggleToolWindowBars"|"editor.resetFontSize"|"editor.resetFontSizeAll" => (C(c),""),
            _ if c.starts_with("deployment.") && project => (C(c),""),
            "navigate.callHierarchy"=>(T(Tool::Hierarchy),""),
            _ if gaps_run::supports(c)=>(C(c),hint),
            _ if gaps::supports(c) => (C(c), gaps::key(c).unwrap_or(hint)),
            _ if more::supports(c)=>(C(c),hint),
            _ if extended::supports(c) => (C(c), hint),
            _ => (Action::None, hint),
        };
        let enabled = action != Action::None
            && gaps::enabled(self, c).unwrap_or(matches!(c, "editor.reopenClosedTab" | "editor.toggleZen" | "editor.resetFontSize" | "editor.resetFontSizeAll" | "editor.toggleLocalWhitespaces" | "editor.toggleLocalLineNumbers" | "editor.toggleLocalIndentGuides") || doc || !matches!(c.split('.').next(), Some("editor" | "code" | "edit" | "refactor")));
        let (action, enabled) = if !doc && c == "code.reformat" && project {
            let target = self.rows.get(self.tree_sel).map(|r| &r.path).or(self.project.as_ref()).unwrap();
            (Action::PathCmd("project.format", target.clone()), true)
        } else if !doc && !enabled && (c.starts_with("code.") || c.starts_with("refactor.")
            || matches!(c, "file.saveAs" | "templates.saveFileAsTemplate" | "file.toggleReadOnly"
                | "file.lineSeparators.crLf" | "file.lineSeparators.lf" | "file.lineSeparators.cr"
                | "project.copyElement" | "run.runContext" | "run.debugContext" | "vcs.addToVcs"
                | "vcs.showDiff" | "vcs.localHistory" | "localHistory.putLabel"
                | "find.usages" | "find.showUsages" | "navigate.toggleBookmark" | "navigate.toggleBookmarkWithMnemonic"
                | "navigate.typeHierarchy" | "navigate.callHierarchy" | "navigate.methodHierarchy"
                | "editor.contextInfo" | "find.structural" | "find.replaceStructural" | "editor.toggleSoftWrap" | "editor.toggleRenderedDocs"))
            && !matches!(c,"refactor.safeDelete" | "code.pasteFromHistory" | "code.pasteAsPlainText") {
            (Action::ChooseSource(c), true)
        } else { (action, enabled) };
        let mut item = m(label, action).enabled(enabled).key(key);
        match c {
            "file.openProject" | "file.openInNewWindow" | "workspace.open" | "project.attach" => {
                item.icon(icons::FOLDER)
            }
            "file.openFile" => item.icon(icons::FT_TEXT),
            "file.reloadAllFromDisk" | "file.invalidateCaches" => item.icon(icons::REFRESH),
            "file.settings" => item.icon(icons::SETTINGS16),
            "file.projectStructure" => item.icon(icons::PROJECT_STRUCTURE),
            "deployment.toggleAutoUpload"=>item.checked(self.auto_upload()),
            "view.toggleToolbar"=>item.checked(crate::state::options().appearance.show_main_toolbar),
            "view.toggleStatusBar"=>item.checked(crate::state::options().appearance.show_status_bar),
            "view.toggleToolWindowBars"=>item.checked(crate::state::options().appearance.show_tool_window_bars),
            "file.togglePowerSave" => item.checked(crate::state::get("power.save").as_deref() == Some("1")),
            "file.lineSeparators.crLf" | "file.lineSeparators.lf" | "file.lineSeparators.cr" => item.checked(self.doc().is_some_and(|d| match c {
                "file.lineSeparators.crLf" => d.doc.crlf,
                "file.lineSeparators.cr" => d.doc.cr,
                _ => !d.doc.crlf && !d.doc.cr,
            })),
            "vim.toggle"=>item.checked(crate::win::vim::enabled()),
            _ if gaps::checked(self, c).is_some() => item.checked(gaps::checked(self, c).unwrap_or(false)),
            "run.run" | "run.debug" => {
                if let Some((name, ..)) = self.run_widget() {
                    item.label = format!("{} '{}'", if c == "run.run" { "Run" } else { "Debug" }, name)
                }
                item.icon(if c == "run.run" { icons::RUN } else { icons::DEBUG })
            }
            "run.stop" => item.icon(icons::STOP),
            _ => item,
        }
    }
    fn title_rects(&self, selected: usize) -> Vec<(&'static str, R)> {
        let inset = self.titlebar_inset();
        let mut x = inset + 5.;
        let mut v = vec![];
        for e in roots() {
            if let Entry::Submenu { label, .. } = e {
                let label = *label;
                let w = self.gfx.measure(label, Font::Ui13).ceil() + 16.;
                v.push((label, R::new(x, 6., w, 30.)));
                x += w;
            }
        }
        let shift = (v[selected].1.r() + 4. - self.width).max(0.);
        for (_, r) in &mut v {
            r.x -= shift
        }
        v
    }
    pub fn paint_titles(&mut self) -> bool {
        let Some(i) = self.menu.as_ref().and_then(|m| m.title) else { return false };
        for (j, (label, r)) in self.title_rects(i).into_iter().enumerate() {
            if r.x < self.titlebar_inset() { continue; }
            if j == i {
                self.gfx.fill_round(r, 6., self.theme.toolbar_pressed);
            }
            self.gfx.text(label, r, Font::Ui13, self.theme.fg_strong, Align::Center);
            self.hit(r, Hit::MenuTitle(j));
        }
        true
    }
    pub fn open_title(&mut self, i: usize) {
        let i = if i == usize::MAX { roots().len() - 1 } else { i % roots().len() };
        let x = self.title_rects(i)[i].1.x;
        let Some(group) = self.entries(&roots()[i..=i]).pop() else { return };
        let items = group.children;
        let mut menu = Menu::new(items, x, 38.);
        if i == 0 {
            menu.min_w = 278.;
        }
        menu.title = Some(i);
        menu.compact = true;
        menu.sel = menu.items.iter().position(|it| it.enabled && !it.separator);
        self.ide.comp = None;
        self.hits.retain(|(_,h)|!matches!(h,Hit::MenuItem(..)|Hit::MenuArea(_)));
        self.menu = Some(menu);
    }
}
pub(super) fn execute(hwnd: HWND, c: &'static str) {
    use crate::win::runchooser::Mode;
    if crate::win::search::commands::execute(hwnd, c) || crate::win::navwin::execute(c) { return }
    if c.starts_with("macro."){with_app(|a|crate::win::macros::run(a,c,None));return}
    if c.starts_with("deployment."){with_app(|a|crate::win::deploy::menu(a,c,None));return}
    if gaps_run::supports(c){return gaps_run::execute(hwnd,c)}
    if gaps::supports(c){return gaps::execute(hwnd,c)}
    if more::supports(c){return more::execute(c)}
    if extended::supports(c) {return extended::execute(hwnd,c)}
    match c {
        "file.openInNewWindow" | "window.new" => {
            let Some(path) = sys::pick(hwnd, true) else { return };
            if let Err(e) = crate::win::open_workbench(path, None) {
                sys::warn(hwnd, "Open in New Window", &e.to_string());
            }
        }
        "file.exportSettings" => {
            if let Some(path) = sys::save_path(hwnd, "Export Settings", "osiris-settings.json") {
                let store = SettingsStore::load(&settings::form::config_dir(), None);
                if let Err(e) = store.export_bundle(&path, Default::default()) {
                    sys::warn(hwnd, "Export Settings", &e.to_string());
                }
            }
        }
        "file.importSettings" => {
            if let Some(path) = sys::pick(hwnd, false) {
                with_app(|a| {
                    a.open_dialog(Box::new(ConfirmDialog::new(
                        "Import Settings",
                        &format!("Replace global settings with {}?", path.display()),
                        "Import",
                        move |a| {
                            let store = SettingsStore::load(&settings::form::config_dir(), a.project.as_deref());
                            match store.import_bundle(&path) {
                                Ok((opts, _)) => {
                                    crate::state::install_options(opts);
                                    a.apply_editor_font();
                                    a.flash("Global settings imported");
                                }
                                Err(e) => a.flash(e.to_string()),
                            }
                        },
                    )))
                });
            }
        }
        "workspace.create" | "workspace.open" | "workspace.manage" | "project.attach" => workspace(hwnd, c),
        "welcome.recentProjects" => {
            with_app(|a| {
                let mut items = a.project_menu();
                items.push(m("Clear Recent Projects…", Action::Cmd("recent.clear")));
                a.open_menu(items, 12., 40.);
            });
        }
        "recent.clear" => {
            with_app(|a| {
                a.open_dialog(Box::new(ConfirmDialog::new(
                    "Clear Recent Projects",
                    "Remove all entries from the recent list? Files stay on disk.",
                    "Clear",
                    |_| crate::state::set("recent", ""),
                )))
            });
        }
        "file.newProject" => {
            with_app(|a| {
                let d = crate::win::newproject::NewProjectDialog::new(a);
                a.open_dialog(Box::new(d));
            });
        }
        "file.newUntitled" => {
            with_app(|a| {
                let dir = settings::form::config_dir().join("scratches");
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    a.flash(e.to_string());
                    return;
                }
                for i in 1..=10000 {
                    let file = dir.join(format!("Untitled-{i}.txt"));
                    match std::fs::File::create_new(&file) {
                        Ok(_) => {
                            a.open_file(&file);
                            break;
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                        Err(e) => {
                            a.flash(e.to_string());
                            break;
                        }
                    }
                }
            });
        }
        "templates.saveFileAsTemplate" => {
            with_app(|a| {
                let Some(d) = a.doc() else { return };
                let initial = d.doc.title();
                a.open_dialog(Box::new(InputDialog::new(
                    "Save File as Template",
                    "File name (including extension):",
                    &initial,
                    move |a, name| {
                        if !simple_name(&name) {
                            a.flash("Invalid template name");
                            return;
                        }
                        if let Some(d) = a.doc() {
                            let dir = templates();
                            let path = dir.join(name);
                            match std::fs::create_dir_all(dir)
                                .and_then(|_| std::fs::File::create_new(&path))
                                .and_then(|_| d.doc.write_copy(&path))
                            {
                                Ok(()) => a.flash("Saved to File → New"),
                                Err(e) => a.flash(e.to_string()),
                            }
                        }
                    },
                )));
            });
        }
        "file.saveAs" => {
            let Some((name, idx)) = with_app(|a| a.doc().map(|d| (d.doc.title(), a.active))).flatten() else { return };
            let Some(dst) = sys::save_path(hwnd, "Save As", &name) else {
                return;
            };
            with_app(|a| {
                if a.active != idx {
                    return;
                }
                if a.docs.iter().enumerate().any(|(i, d)| {
                    i != idx && d.doc.path.as_ref().is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(dst.as_os_str()))
                }) {
                    a.flash("Destination already open");
                    return;
                }
                let Some(d) = a.doc_mut() else { return };
                {
                    let old = d.doc.path.replace(dst.clone());
                    if let Err(e) = d.doc.save() {
                        d.doc.path = old;
                        a.flash(e.to_string());
                        return;
                    }
                    a.reset_saved_language();
                    a.refresh_title();
                    a.refresh_tree_keep();
                    a.lsp_sync();
                }
            });
        }
        _ => {
            with_app(|a| match c {
                "file.newProjectsSettings" => a.open_dialog(Box::new(settings::SettingsDialog::new(None, None))),
                "file.renameProject" => {
                    if let Some(p) = a.project.clone() {
                        a.open_dialog(Box::new(InputDialog::new(
                            "Rename Project",
                            "Display name (folder stays unchanged):",
                            &a.project_label(),
                            move |a, name| {
                                crate::state::set(&format!("project.name.{}", p.display()), name.trim());
                                a.refresh_title();
                            },
                        )))
                    }
                }
                "file.invalidateCaches" => a.open_dialog(Box::new(ConfirmDialog::new(
                    "Invalidate Caches",
                    "Rebuild the project file index and restart code analysis?",
                    "Invalidate",
                    |a| {
                        a.ide.lsp.clear();
                        a.ide.lsp_failed.clear();
                        a.index_files();
                        a.refresh_tree_keep();
                        a.lsp_sync();
                    },
                ))),
                "file.togglePowerSave" => {
                    let on = crate::state::get("power.save").as_deref() != Some("1");
                    crate::state::set("power.save", if on { "1" } else { "0" });
                    if on {
                        a.ide.lsp.clear();
                        a.ide.comp = None;
                        a.flash("Power Save Mode: code analysis paused")
                    } else {
                        a.lsp_sync();
                    }
                }
                "file.toggleReadOnly" => {
                    if let Some(p) = a.doc().and_then(|d| d.doc.path.as_ref())
                        && let Err(e) = std::fs::metadata(p).and_then(|md| {
                            let mut perm = md.permissions();
                            perm.set_readonly(!perm.readonly());
                            std::fs::set_permissions(p, perm)
                        })
                    {
                        a.flash(e.to_string())
                    }
                }
                "file.lineSeparators.crLf" | "file.lineSeparators.lf" | "file.lineSeparators.cr" => {
                    if let Some(d) = a.doc_mut() {
                        let want = (c.ends_with("crLf"), c.ends_with(".cr"));
                        if (d.doc.crlf, d.doc.cr) != want {
                            (d.doc.crlf, d.doc.cr) = want;
                            d.doc.version += 1;
                        }
                    }
                }
                "editor.resetFontSize"|"editor.resetFontSizeAll"=>a.apply_editor_font(),
                "view.toggleToolbar"|"view.toggleStatusBar"|"view.toggleToolWindowBars"=>{
                    let mut opts=(*crate::state::options()).clone();
                    let v=match c{
                        "view.toggleToolbar"=>&mut opts.appearance.show_main_toolbar,
                        "view.toggleStatusBar"=>&mut opts.appearance.show_status_bar,
                        _=>&mut opts.appearance.show_tool_window_bars
                    };
                    *v=!*v;crate::state::install_options(opts)
                }
                "run.coverage"|"run.profile"=>{
                    let tool=if c=="run.coverage"{Tool::Coverage}else{Tool::Profiler};
                    a.show_tool(tool);a.with_panel(tool,|p,a|p.action(a,1));
                }
                "coverage.hide"=>{for slot in [&mut a.left_tool,&mut a.right_tool,&mut a.bottom_tool]{if *slot==Some(Tool::Coverage){*slot=None}}a.focus=Focus::Editor}
                "view.zoomIn"|"view.zoomOut"|"view.resetZoom"=>crate::win::set_zoom(a,match c{"view.zoomIn"=>10,"view.zoomOut"=>-10,_=>0}),
                "layout.save"|"layout.saveCurrent"|"layout.restoreCurrent"=>extended::layout(a,c),
                "code.showErrorDescription"|"debug.quickEvaluate"|"code.expressionTypeInfo"|"navigate.previousMethod"|"navigate.nextMethod"|"navigate.customRegion"|"code.collapseDocComments"|"code.expandDocComments"|"code.surroundWith"|"code.insertLiveTemplate"|"code.surroundWithLiveTemplate"|"code.saveAsLiveTemplate"|"code.pasteFromHistory"=>extended::extra(a,c),
                "run.runContext"=>a.run_current(),
                "run.debugContext"=>a.debug_current(),
                "debug.showExecutionPoint"=>{
                    if let Some(f)=a.ide.dap.as_ref().and_then(|d|d.frames.get(d.frame)).cloned()&&let Some(p)=f.path{a.goto(&p,f.line.saturating_sub(1)as usize,0)}else{a.flash("Pause the debugger first")}
                }
                "debug.viewBreakpoints"=>a.view_breakpoints(),
                "find.highlightUsages"=>a.highlight_usages(),
                "debug.toggleBreakpointEnabled"=>{
                    if let Some((p,l))=a.doc().and_then(|d|Some((d.doc.path.clone()?,d.doc.line_col(d.doc.caret).0))){a.toggle_breakpoint_enabled(&p,l)}
                }
                "code.extendSelection"=>a.grow_selection(true),
                "code.shrinkSelection"=>a.grow_selection(false),
                "code.commentBlock"|"code.unwrap"=>{if let Some(d)=a.doc_mut(){extended::selection(&mut d.doc,c);a.rehighlight();a.ensure_caret_visible()}}
                "code.parameterInfo" => a.parameter_info(None),
                "build.buildProject" if a.project.is_some() => {
                    crate::win::runopts::build_project(a);
                }
                "run.chooseConfig" | "run.chooseDebugConfig" => {
                    a.open_config_chooser(if c == "run.chooseConfig" { Mode::Run } else { Mode::Debug })
                }
                "toolwindow.focusEditor" => a.focus = Focus::Editor,
                "navigate.findAction" => {
                    a.open_popup();
                    if let Some(p) = a.popup.as_mut() {
                        p.tab = 4;
                    }
                    a.filter_popup();
                }
                "editor.prevTab" | "editor.nextTab" if !a.docs.is_empty() => {
                    let n = a.docs.len();
                    a.active = (a.active + if c == "editor.prevTab" { n - 1 } else { 1 }) % n;
                    a.focus = Focus::Editor;
                    a.refresh_title();
                }
                "editor.toggleLocalWhitespaces"
                | "editor.toggleLocalLineNumbers"
                | "editor.toggleLocalIndentGuides" => {
                    let mut opts = (*crate::state::options()).clone();
                    let e = &mut opts.editor;
                    let v = match c {
                        "editor.toggleLocalWhitespaces" => &mut e.show_whitespace,
                        "editor.toggleLocalLineNumbers" => &mut e.appearance.line_numbers,
                        _ => &mut e.appearance.indent_guides,
                    };
                    *v = !*v;
                    crate::state::install_options(opts);
                }
                "code.foldToggle" | "code.deleteLine" | "code.sortLines" | "code.reverseLines" => {
                    if let Some(d) = a.doc_mut() {
                        match c {
                            "code.foldToggle" => d.doc.toggle_fold(d.doc.line_col(d.doc.caret).0),
                            "code.deleteLine" => d.doc.delete_line(),
                            _ => d.doc.reorder_lines(c == "code.reverseLines"),
                        }
                        a.rehighlight();
                        a.ensure_caret_visible();
                    }
                }
                _ => {}
            });
        }
    }
}

fn templates() -> PathBuf {
    settings::form::config_dir().join("fileTemplates")
}
fn simple_name(name: &str) -> bool {
    !name.trim().is_empty() && !name.contains(['/', '\\', ':']) && name != "." && name != ".."
}
pub(super) fn path_command(c: &str, path: PathBuf) {
    with_app(|a| {
        let Some(root) = a.project.clone() else { return };
        if c == "template.create" {
            let initial=path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            a.open_dialog(Box::new(InputDialog::new(
                "New File from Template",
                "File name:",
                &initial,
                move |a, name| {
                    if !simple_name(&name) {
                        a.flash("Invalid file name");
                        return;
                    }
                    let dst = root.join(name);
                    match std::fs::read(path).and_then(|bytes| {
                        use std::io::Write;
                        std::fs::File::create_new(&dst)?.write_all(&bytes)
                    }) {
                        Ok(()) => {
                            a.refresh_tree_keep();
                            a.open_file(&dst)
                        }
                        Err(e) => a.flash(e.to_string()),
                    }
                },
            )));
        } else {
            a.open_dialog(Box::new(ConfirmDialog::new(
                "Detach Project",
                &format!("Remove {} from this workspace? Files stay on disk.", path.display()),
                "Detach",
                move |a| {
                    if let Ok(Some(mut w)) = Workspace::load(&root) {
                        w.projects.retain(|p| *p != path);
                        match Workspace::save(&root, &w.name, w.projects, false) {
                            Ok(_) => a.flash("Project detached"),
                            Err(e) => a.flash(e.to_string()),
                        }
                    }
                },
            )));
        }
    });
}
fn workspace(hwnd: HWND, c: &str) {
    if c == "workspace.open" {
        if let Some(path) = sys::pick(hwnd, true) {
            with_app(|a| a.open_project(&path));
        }
        return;
    }
    let create = c == "workspace.create";
    let Some(root) = (if create { sys::pick(hwnd, true) } else { with_app(|a| a.project.clone()).flatten() }) else {
        return;
    };
    let current = match Workspace::load(&root) {
        Ok(w) => w,
        Err(e) => {
            sys::warn(hwnd, "Workspace", &e.to_string());
            return;
        }
    };
    if c == "workspace.manage" {
        if let Some(w) = current {
            let mut items = vec![
                m(&w.name, Action::None).enabled(false),
                MenuItem::sep(),
                m("Attach Project…", Action::Cmd("project.attach")),
            ];
            for p in w.projects.into_iter().filter(|p| *p != root) {
                items.push(MenuItem::sub(
                    p.display().to_string(),
                    vec![
                        m("Open", Action::OpenRecent(p.clone())),
                        m("Detach Project…", Action::PathCmd("workspace.detach", p)),
                    ],
                ));
            }
            with_app(|a| a.open_menu(items, 12., 40.));
        } else {
            // No workspace yet: offer to turn this project into one, as OpenIDEA's manager does.
            let items = vec![
                m("This project is not part of a workspace", Action::None).enabled(false),
                MenuItem::sep(),
                m("Attach Project to This Project…", Action::Cmd("project.attach")),
                m("New Workspace…", Action::Cmd("workspace.create")),
                m("Open Workspace…", Action::Cmd("workspace.open")),
            ];
            with_app(|a| a.open_menu(items, 12., 40.));
        }
        return;
    }
    if create && current.is_some() {
        sys::warn(hwnd, "New Workspace", "This folder already contains a workspace.");
        return;
    }
    let Some(member) = sys::pick(hwnd, true) else { return };
    let init = current.is_none();
    let mut w = current.unwrap_or_else(|| Workspace {
        version: 1,
        name: root.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        projects: if create { vec![] } else { vec![root.clone()] },
    });
    w.projects.push(member);
    let result = if init && !create {
        Workspace::attach(&root, &w.name, w.projects)
    } else {
        Workspace::save(&root, &w.name, w.projects, create)
    };
    match result {
        Ok(_) => {
            with_app(|a| {
                if create {
                    a.open_project(&root)
                }
                a.flash("Project linked. Use File → Manage Workspace to open it.");
            });
        }
        Err(e) => sys::warn(hwnd, "Workspace", &e.to_string()),
    }
}
