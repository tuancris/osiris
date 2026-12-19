//! Native AppKit workbench. The chrome — title bar, tool window stripes, islands, tabs and status
//! bar — is painted like the Windows workbench (`win/paint.rs`) into one flipped view; editors and
//! the console are NSTextViews, so input methods, undo, the find bar and accessibility are
//! AppKit's own. One process, no WebView.
mod editor;
mod gfx;
mod gutter;
mod menu;
mod paint;
mod qa;
mod quick;
mod svg;
mod tools;
mod view;

use std::{
    cell::{Cell, OnceCell, RefCell},
    ffi::{CStr, OsString},
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class,
    rc::Retained,
    runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject},
    sel,
};
use objc2_app_kit::*;
use objc2_foundation::{NSArray, NSNotification, NSRange, NSString, NSTimer, NSURL};

use crate::{
    model::{
        highlight::languages,
        run::{self, Runner, Stream},
        tree::{Node, Row},
    },
    theme::Theme,
};
use editor::{CodeView, Editor};
use gfx::R;
use paint::{Drag, Focus, Hit};
use tools::Tool;
use view::{ChromeView, Role, Window};

struct HighlightJob {
    editor: std::rc::Weak<Editor>,
    revision: u64,
    results: mpsc::Receiver<(String, Option<ide_language::SyntaxHighlights>)>,
}

struct Console {
    scroll: Retained<NSScrollView>,
    view: Retained<CodeView>,
    revision: Cell<Option<u64>>,
}

struct Ui {
    pub window: Retained<Window>,
    pub chrome: Retained<ChromeView>,
    pub title: Retained<ChromeView>,
    pub overlay: Retained<ChromeView>,
    pub console: Console,
}

struct State {
    initial_path: RefCell<Option<PathBuf>>,
    startup_paths: RefCell<Vec<PathBuf>>,
    ui: OnceCell<Ui>,
    theme: Cell<Theme>,
    root: RefCell<Option<Node>>,
    rows: RefCell<Vec<Row>>,
    branch: RefCell<Option<String>>,
    editors: RefCell<Vec<Rc<Editor>>>,
    active: Cell<usize>,
    /// Files opened in this session, newest first (Recent Files).
    recent_files: RefCell<Vec<PathBuf>>,
    highlight_after: Cell<Option<Instant>>,
    highlight_job: RefCell<Option<HighlightJob>>,
    timer_pending: Cell<bool>,
    runner: OnceCell<Runner>,
    run_title: RefCell<Option<String>>,
    quick: RefCell<Option<quick::Popup>>,
    quick_index: quick::Index,
    status: RefCell<Option<(String, Instant)>>,
    last_shift: Cell<Option<Instant>>,
    // Painting and input state of the chrome.
    hits: RefCell<Vec<(R, Hit)>>,
    title_hits: RefCell<Vec<(R, Hit)>>,
    painting: Cell<Role>,
    overlay_hits: RefCell<Vec<(R, Hit)>>,
    hover: Cell<Option<Hit>>,
    pressed: Cell<Option<Hit>>,
    mouse: Cell<(f64, f64)>,
    drag: Cell<Drag>,
    focus: Cell<Focus>,
    left_tool: Cell<Option<Tool>>,
    right_tool: Cell<Option<Tool>>,
    bottom_tool: Cell<Option<Tool>>,
    project_w: Cell<f64>,
    right_w: Cell<f64>,
    bottom_h: Cell<f64>,
    tree_scroll: Cell<f64>,
    tree_sel: Cell<Option<usize>>,
    tab_scroll: Cell<f64>,
    context_path: RefCell<Option<PathBuf>>,
    qa: RefCell<Option<Vec<String>>>,
}

impl State {
    fn new(path: Option<PathBuf>) -> Self {
        let number = |key: &str, default: f64| crate::state::get(key).and_then(|v| v.parse().ok()).unwrap_or(default);
        Self {
            initial_path: RefCell::new(path),
            startup_paths: RefCell::default(),
            ui: OnceCell::new(),
            theme: Cell::new(current_theme()),
            root: RefCell::default(),
            rows: RefCell::default(),
            branch: RefCell::default(),
            editors: RefCell::default(),
            active: Cell::new(0),
            recent_files: RefCell::default(),
            highlight_after: Cell::default(),
            highlight_job: RefCell::default(),
            timer_pending: Cell::default(),
            runner: OnceCell::new(),
            run_title: RefCell::default(),
            quick: RefCell::default(),
            quick_index: quick::Index::default(),
            status: RefCell::default(),
            last_shift: Cell::default(),
            hits: RefCell::default(),
            title_hits: RefCell::default(),
            painting: Cell::new(Role::Base),
            overlay_hits: RefCell::default(),
            hover: Cell::default(),
            pressed: Cell::default(),
            mouse: Cell::new((-1.0, -1.0)),
            drag: Cell::new(Drag::None),
            focus: Cell::new(Focus::Tree),
            left_tool: Cell::new((crate::state::get("mac.left").as_deref() != Some("none")).then_some(Tool::Project)),
            right_tool: Cell::default(),
            bottom_tool: Cell::default(),
            project_w: Cell::new(number("mac.project_w", 240.0)),
            right_w: Cell::new(number("right_w", 360.0)),
            bottom_h: Cell::new(number("mac.bottom_h", 280.0)),
            tree_scroll: Cell::default(),
            tree_sel: Cell::default(),
            tab_scroll: Cell::default(),
            context_path: RefCell::default(),
            qa: RefCell::new(qa::steps()),
        }
    }
}

/// The `theme` setting; Islands Dark until the user picks another.
fn current_theme() -> Theme {
    Theme::by_id(&crate::state::get("theme").unwrap_or_else(|| "dark".into()))
}

thread_local! {
    static APP: OnceCell<Retained<Controller>> = const { OnceCell::new() };
}

/// Runs `f` with the controller. Views call in from AppKit callbacks on the main thread.
fn with_app<T>(f: impl FnOnce(&Controller) -> T) -> Option<T> {
    let app = APP.with(|app| app.get().cloned())?;
    Some(f(&app))
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OsirisWorkbenchController"]
    #[ivars = State]
    struct Controller;

    unsafe impl NSObjectProtocol for Controller {}

    unsafe impl NSApplicationDelegate for Controller {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_launch(&self, _: &NSNotification) {
            let mtm = self.mtm();
            let theme = self.theme();
            let app = NSApplication::sharedApplication(mtm);
            view::apply_appearance(&app, &theme);
            gfx::install_fonts();
            let (window, chrome) = view::create_window(mtm, &theme);
            let overlay = ChromeView::new(mtm, chrome.bounds(), Role::Overlay);
            let title = ChromeView::new(mtm, R::new(0.0, 0.0, chrome.bounds().size.width, view::TITLE_H).ns(), Role::Title);
            let (scroll, console_view) = editor::code_view(mtm, false, &theme);
            editor::style_text(&console_view, &theme, false);
            scroll.setHidden(true);
            chrome.addSubview(&scroll);
            let console = Console { scroll, view: console_view, revision: Cell::new(None) };
            let _ = self.ivars().ui.set(Ui { window, chrome, title, overlay, console });
            menu::install(&app, self);
            let ui = self.ui();
            ui.window.setDelegate(Some(ProtocolObject::from_ref(self)));
            view::place_traffic_lights(&ui.window);
            view::install_title_view(&ui.window, &ui.title);
            view::place_traffic_lights(&ui.window);
            let before_launch = self.ivars().startup_paths.take();
            if let Some(path) = self.ivars().initial_path.take() {
                self.open_path(path);
            }
            for path in before_launch {
                self.open_path(path);
            }
            if self.ivars().root.borrow().is_none()
                && self.ivars().editors.borrow().is_empty()
                && let Some(path) = crate::state::last_project()
            {
                self.open_project_path(path);
            }
            self.layout_views();
            ui.window.makeKeyAndOrderFront(None);
            view::place_traffic_lights(&ui.window);
            // `activate` needs macOS 14; this works from macOS 11.
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
            if self.ivars().qa.borrow().is_some() {
                unsafe {
                    NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(0.6, self, sel!(qaStep:), None, false);
                }
            }
        }

        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _: &NSApplication, urls: &NSArray<NSURL>) {
            for url in urls {
                if let Some(path) = path_from_url(&url) {
                    if self.ivars().ui.get().is_some() {
                        self.open_path(path);
                    } else {
                        self.ivars().startup_paths.borrow_mut().push(path);
                    }
                }
            }
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _: &NSApplication, _: bool) -> bool {
            self.ui().window.makeKeyAndOrderFront(None);
            true
        }

        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _: &NSApplication) -> NSApplicationTerminateReply {
            if self.confirm_close_all() {
                self.stop_runner();
                NSApplicationTerminateReply::TerminateNow
            } else {
                NSApplicationTerminateReply::TerminateCancel
            }
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn quit_after_close(&self, _: &NSApplication) -> bool {
            true
        }
    }

    unsafe impl NSWindowDelegate for Controller {
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, _: &NSWindow) -> bool {
            if !self.confirm_close_all() {
                return false.into();
            }
            self.stop_runner();
            true
        }

        #[unsafe(method(windowDidResize:))]
        fn did_resize(&self, _: &NSNotification) {
            view::place_traffic_lights(&self.ui().window);
            self.layout_views();
        }

        #[unsafe(method(windowDidBecomeKey:))]
        fn did_become_key(&self, _: &NSNotification) {
            view::place_traffic_lights(&self.ui().window);
            self.repaint();
        }

        #[unsafe(method(windowDidResignKey:))]
        fn did_resign_key(&self, _: &NSNotification) {
            view::place_traffic_lights(&self.ui().window);
            self.ivars().hover.set(None);
            self.repaint();
        }

        #[unsafe(method(windowDidEnterFullScreen:))]
        fn did_enter_full_screen(&self, _: &NSNotification) {
            self.layout_views();
        }

        #[unsafe(method(windowDidExitFullScreen:))]
        fn did_exit_full_screen(&self, _: &NSNotification) {
            view::place_traffic_lights(&self.ui().window);
            self.layout_views();
        }
    }

    unsafe impl NSTextDelegate for Controller {
        #[unsafe(method(textDidChange:))]
        fn text_changed(&self, notification: &NSNotification) {
            let Some(editor) = self.editor_for_notification(notification) else { return };
            editor.revision.set(editor.revision.get().wrapping_add(1));
            editor.ruler.invalidate();
            if !editor.dirty.replace(true) {
                self.ui().window.setDocumentEdited(true);
                self.repaint();
            }
            self.queue_highlight(Duration::from_millis(120));
        }
    }

    unsafe impl NSTextViewDelegate for Controller {
        #[unsafe(method(textView:doCommandBySelector:))]
        fn do_command(&self, text: &NSTextView, command: objc2::runtime::Sel) -> bool {
            self.editor_command(text, command)
        }

        #[unsafe(method(textViewDidChangeSelection:))]
        fn selection_changed(&self, notification: &NSNotification) {
            let Some(editor) = self.editor_for_notification(notification) else { return };
            editor.view.caret_moved();
            editor.ruler.setNeedsDisplay(true);
            self.repaint_status();
        }
    }

    unsafe impl NSControlTextEditingDelegate for Controller {
        #[unsafe(method(controlTextDidChange:))]
        fn filter_changed(&self, _: &NSNotification) {
            self.filter_quick_open();
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn picker_key(&self, _: &NSControl, _: &NSTextView, command: objc2::runtime::Sel) -> bool {
            if command == sel!(moveDown:) {
                self.move_quick_selection(1)
            } else if command == sel!(moveUp:) {
                self.move_quick_selection(-1)
            } else if command == sel!(cancelOperation:) {
                self.dismiss_quick_open();
                true
            } else if command == sel!(insertNewline:) {
                self.open_quick_match(None);
                true
            } else if command == sel!(insertTab:) {
                self.next_quick_tab();
                true
            } else {
                false
            }
        }
    }

    unsafe impl NSTextFieldDelegate for Controller {}

    impl Controller {
        #[unsafe(method(newFile:))]
        fn new_file(&self, _: Option<&AnyObject>) {
            self.create_file();
        }

        #[unsafe(method(newProject:))]
        fn new_project(&self, _: Option<&AnyObject>) {
            self.create_project();
        }

        #[unsafe(method(openAny:))]
        fn open_any(&self, _: Option<&AnyObject>) {
            if let Some(path) = self.choose_path(true, true) {
                self.open_path(path);
            }
        }

        #[unsafe(method(openProject:))]
        fn open_project(&self, _: Option<&AnyObject>) {
            if let Some(path) = self.choose_path(true, false) {
                self.open_project_path(path);
            }
        }

        #[unsafe(method(openFile:))]
        fn open_file(&self, _: Option<&AnyObject>) {
            if let Some(path) = self.choose_path(false, true) {
                self.open_path(path);
            }
        }

        #[unsafe(method(openRecentProject:))]
        fn open_recent_project(&self, sender: Option<&NSMenuItem>) {
            let Some(sender) = sender else { return };
            let recent = crate::state::recent_projects();
            if let Some(path) = recent.get(sender.tag() as usize) {
                self.open_project_path(path.clone());
            }
        }

        #[unsafe(method(closeProject:))]
        fn close_project(&self, _: Option<&AnyObject>) {
            if !self.confirm_close_all() {
                return;
            }
            for editor in self.ivars().editors.take() {
                editor.scroll.removeFromSuperview();
            }
            self.ivars().root.replace(None);
            self.ivars().rows.replace(Vec::new());
            self.ivars().branch.replace(None);
            crate::state::set("project", "");
            self.sync_selection();
        }

        #[unsafe(method(refreshProject:))]
        fn refresh_project(&self, _: Option<&AnyObject>) {
            if let Some(root) = self.ivars().root.borrow_mut().as_mut() {
                root.refresh();
            }
            self.read_branch();
            self.reload_tree(None);
        }

        #[unsafe(method(saveFile:))]
        fn save_file(&self, _: Option<&AnyObject>) {
            if let Some(editor) = self.active_editor() {
                self.save(&editor);
            }
        }

        #[unsafe(method(saveAll:))]
        fn save_all(&self, _: Option<&AnyObject>) {
            for editor in self.editor_snapshot() {
                if !self.save(&editor) {
                    break;
                }
            }
        }

        #[unsafe(method(closeTab:))]
        fn close_tab(&self, _: Option<&AnyObject>) {
            if self.ivars().quick.borrow().is_some() {
                self.dismiss_quick_open();
                return;
            }
            if self.active_editor().is_some() {
                self.close_editor(self.ivars().active.get());
            } else {
                self.ui().window.performClose(None);
            }
        }

        #[unsafe(method(closeOtherTabs:))]
        fn close_other_tabs(&self, _: Option<&AnyObject>) {
            let Some(keep) = self.active_editor() else { return };
            for editor in self.editor_snapshot() {
                if !Rc::ptr_eq(&editor, &keep) && !self.close_rc(&editor) {
                    break;
                }
            }
        }

        #[unsafe(method(nextTab:))]
        fn next_tab(&self, _: Option<&AnyObject>) {
            self.cycle_tab(1);
        }

        #[unsafe(method(previousTab:))]
        fn previous_tab(&self, _: Option<&AnyObject>) {
            self.cycle_tab(-1);
        }

        #[unsafe(method(findText:))]
        fn find_text(&self, _: Option<&AnyObject>) {
            self.text_finder(NSTextFinderAction::ShowFindInterface);
        }

        #[unsafe(method(replaceText:))]
        fn replace_text(&self, _: Option<&AnyObject>) {
            self.text_finder(NSTextFinderAction::ShowReplaceInterface);
        }

        #[unsafe(method(findNext:))]
        fn find_next(&self, _: Option<&AnyObject>) {
            self.text_finder(NSTextFinderAction::NextMatch);
        }

        #[unsafe(method(findPrevious:))]
        fn find_previous(&self, _: Option<&AnyObject>) {
            self.text_finder(NSTextFinderAction::PreviousMatch);
        }

        #[unsafe(method(goToLine:))]
        fn go_to_line_action(&self, _: Option<&AnyObject>) {
            self.go_to_line();
        }

        #[unsafe(method(toggleLineComment:))]
        fn toggle_line_comment(&self, _: Option<&AnyObject>) {
            self.comment_lines();
        }

        #[unsafe(method(revealFile:))]
        fn reveal_file(&self, _: Option<&AnyObject>) {
            let path = self.active_editor().map(|editor| editor.path.clone())
                .or_else(|| self.ivars().root.borrow().as_ref().map(|root| root.path.clone()));
            if let Some(path) = path {
                NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[file_url(&path)]));
            }
        }

        #[unsafe(method(quickOpen:))]
        fn quick_open(&self, _: Option<&AnyObject>) {
            self.show_quick_open(quick::Mode::Files);
        }

        #[unsafe(method(recentFiles:))]
        fn recent_files(&self, _: Option<&AnyObject>) {
            self.show_quick_open(quick::Mode::Recent);
        }

        #[unsafe(method(runFile:))]
        fn run_file(&self, _: Option<&AnyObject>) {
            self.run_current_file();
        }

        #[unsafe(method(rerun:))]
        fn rerun(&self, _: Option<&AnyObject>) {
            self.rerun_last();
        }

        #[unsafe(method(stopRun:))]
        fn stop_run(&self, _: Option<&AnyObject>) {
            self.stop_runner();
        }

        #[unsafe(method(debugFile:))]
        fn debug_file(&self, _: Option<&AnyObject>) {
            self.flash("Debugging is not in the macOS preview yet. Use Run (⌃R).");
        }

        #[unsafe(method(toggleTool:))]
        fn toggle_tool_action(&self, sender: Option<&NSMenuItem>) {
            let Some(sender) = sender else { return };
            if let Some(tool) = menu::tool_from_tag(sender.tag()) {
                self.toggle_tool(tool);
            }
        }

        #[unsafe(method(chooseTheme:))]
        fn choose_theme(&self, sender: Option<&NSMenuItem>) {
            let Some(sender) = sender else { return };
            if let Some((id, _)) = Theme::BUILTIN.get(sender.tag() as usize) {
                crate::state::set("theme", id);
                self.apply_theme(Theme::by_id(id));
            }
        }

        #[unsafe(method(zoomIn:))]
        fn zoom_in(&self, _: Option<&AnyObject>) {
            self.change_font_size(1.0);
        }

        #[unsafe(method(zoomOut:))]
        fn zoom_out(&self, _: Option<&AnyObject>) {
            self.change_font_size(-1.0);
        }

        #[unsafe(method(zoomReset:))]
        fn zoom_reset(&self, _: Option<&AnyObject>) {
            self.change_font_size(0.0);
        }

        #[unsafe(method(copyPath:))]
        fn copy_path(&self, _: Option<&AnyObject>) {
            let path = self.context_path().or_else(|| self.active_editor().map(|editor| editor.path.clone()));
            if let Some(path) = path {
                let board = NSPasteboard::generalPasteboard();
                board.clearContents();
                board.setString_forType(&NSString::from_str(&path.to_string_lossy()), unsafe { NSPasteboardTypeString });
                self.flash("Copied path");
            }
        }

        #[unsafe(method(revealContextPath:))]
        fn reveal_context_path(&self, _: Option<&AnyObject>) {
            if let Some(path) = self.context_path() {
                NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[file_url(&path)]));
            }
        }

        #[unsafe(method(openContextPath:))]
        fn open_context_path(&self, _: Option<&AnyObject>) {
            if let Some(path) = self.context_path() {
                self.open_path(path);
            }
        }

        #[unsafe(method(unavailable:))]
        fn unavailable(&self, sender: Option<&NSMenuItem>) {
            let title = sender.map(|item| item.title().to_string()).unwrap_or_default();
            self.flash(&format!("{title} is not in the macOS preview yet."));
        }

        #[unsafe(method(qaStep:))]
        fn qa_step(&self, _: &NSTimer) {
            self.qa_next();
        }

        #[unsafe(method(pump:))]
        fn pump(&self, _: &NSTimer) {
            self.ivars().timer_pending.set(false);
            self.update_highlights();
            self.update_console();
            self.update_quick_open();
            let flash_pending = self.ivars().status.borrow().as_ref().is_some_and(|(_, at)| at.elapsed() < FLASH);
            if self.ivars().status.borrow().as_ref().is_some_and(|(_, at)| at.elapsed() >= FLASH) {
                self.ivars().status.replace(None);
                self.repaint();
            }
            if self.ivars().highlight_job.borrow().is_some()
                || self.ivars().highlight_after.get().is_some()
                || self.ivars().runner.get().is_some_and(Runner::is_running)
                || self.ivars().quick_index.busy()
                || flash_pending
            {
                self.schedule_pump();
            }
        }
    }
);

const FLASH: Duration = Duration::from_secs(4);

impl Controller {
    fn ui(&self) -> &Ui {
        self.ivars().ui.get().expect("workbench installed at launch")
    }

    fn theme(&self) -> Theme {
        self.ivars().theme.get()
    }

    fn repaint(&self) {
        if let Some(ui) = self.ivars().ui.get() {
            ui.chrome.setNeedsDisplay(true);
            ui.title.setNeedsDisplay(true);
            if view::has_superview(&ui.overlay) {
                ui.overlay.setNeedsDisplay(true);
            }
        }
    }

    fn repaint_status(&self) {
        if let Some(ui) = self.ivars().ui.get() {
            let size = ui.chrome.bounds().size;
            let rect = R::new(0.0, size.height - paint::STATUS_H, size.width, paint::STATUS_H);
            ui.chrome.setNeedsDisplayInRect(rect.ns());
        }
    }

    /// A short message in the status bar.
    fn flash(&self, message: &str) {
        self.ivars().status.replace(Some((message.to_owned(), Instant::now())));
        self.repaint();
        self.schedule_pump();
    }

    fn editor_for_notification(&self, notification: &NSNotification) -> Option<Rc<Editor>> {
        let view = notification.object()?.downcast::<NSTextView>().ok()?;
        self.ivars().editors.borrow().iter().find(|doc| std::ptr::eq(&**doc.view as *const NSTextView, &*view)).cloned()
    }

    fn apply_theme(&self, theme: Theme) {
        self.ivars().theme.set(theme);
        let ui = self.ui();
        view::apply_appearance(&NSApplication::sharedApplication(self.mtm()), &theme);
        ui.window.setBackgroundColor(Some(&gfx::color(theme.frame)));
        for editor in self.editor_snapshot() {
            editor.apply_theme(&theme);
        }
        editor::restyle_console(&ui.console.view, &ui.console.scroll, &theme);
        ui.console.revision.set(None);
        self.update_console();
        self.queue_highlight(Duration::ZERO);
        self.repaint();
    }

    fn change_font_size(&self, delta: f64) {
        let options = crate::state::options();
        let mut settings = (*options).clone();
        settings.editor.font_size = if delta == 0.0 { 13.0 } else { (settings.editor.font_size + delta as f32).clamp(8.0, 36.0) };
        settings.editor.line_height = (settings.editor.font_size * 22.0 / 13.0).round();
        crate::state::install_options(settings);
        gfx::install_fonts();
        self.apply_theme(self.theme());
    }

    fn create_file(&self) {
        let panel = NSSavePanel::savePanel(self.mtm());
        panel.setTitle(Some(&NSString::from_str("New File")));
        panel.setPrompt(Some(&NSString::from_str("Create")));
        panel.setCanCreateDirectories(true);
        if let Some(root) = self.ivars().root.borrow().as_ref().map(|root| file_url(&root.path)) {
            panel.setDirectoryURL(Some(&root));
        }
        if panel.runModal() != NSModalResponseOK {
            return;
        }
        let Some(path) = panel.URL().and_then(|url| path_from_url(&url)) else { return };
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => {
                if let Some(root) = self.ivars().root.borrow_mut().as_mut() {
                    root.refresh();
                }
                self.open_path(path);
            }
            Err(error) => self.error("Could not create file", &error.to_string()),
        }
    }

    fn create_project(&self) {
        let panel = NSSavePanel::savePanel(self.mtm());
        panel.setTitle(Some(&NSString::from_str("New Project")));
        panel.setMessage(Some(&NSString::from_str("Choose a name and location for the project folder.")));
        panel.setPrompt(Some(&NSString::from_str("Create")));
        panel.setNameFieldLabel(Some(&NSString::from_str("Project name:")));
        panel.setCanCreateDirectories(true);
        if panel.runModal() != NSModalResponseOK {
            return;
        }
        let Some(path) = panel.URL().and_then(|url| path_from_url(&url)) else { return };
        match std::fs::create_dir(&path) {
            Ok(()) => self.open_project_path(path),
            Err(error) => self.error("Could not create project", &error.to_string()),
        }
    }

    fn stop_runner(&self) {
        if let Some(runner) = self.ivars().runner.get() {
            runner.stop();
        }
        self.repaint();
    }

    fn editor_command(&self, text: &NSTextView, command: objc2::runtime::Sel) -> bool {
        if NSTextInputClient::hasMarkedText(text) {
            return false;
        }
        if command == sel!(insertTab:) && text.selectedRange().length == 0 {
            let indent = crate::state::default_indent();
            if indent != "\t" {
                let selection = NSTextInputClient::selectedRange(text);
                let source = text.string();
                let line = source.lineRangeForRange(NSRange::new(selection.location, 0));
                let column = selection.location - line.location;
                let width = indent.len();
                let spaces = " ".repeat(width - column % width);
                unsafe { text.insertText_replacementRange(&NSString::from_str(&spaces), selection) };
                return true;
            }
            return false;
        }
        if command != sel!(insertNewline:) {
            return false;
        }
        let source = text.string();
        let selection = NSTextInputClient::selectedRange(text);
        let offset = selection.location.min(source.length());
        let line = source.lineRangeForRange(NSRange::new(offset, 0));
        let prefix = source.substringWithRange(NSRange::new(line.location, offset - line.location)).to_string();
        let mut indent: String = prefix.chars().take_while(|&ch| ch == ' ' || ch == '\t').collect();
        let trimmed = prefix.trim_end();
        if trimmed.ends_with(['{', '(', '[', ':']) {
            indent.push_str(&crate::state::default_indent());
        }
        if indent.is_empty() {
            return false;
        }
        let insertion = NSString::from_str(&format!("\n{indent}"));
        // This delegate is handling an input-system command. Use the active replacement range.
        unsafe { text.insertText_replacementRange(&insertion, selection) };
        true
    }

    fn comment_lines(&self) {
        let Some(editor) = self.active_editor() else { return };
        let languages = languages();
        let id = languages.detect(&editor.path, None);
        let prefix = languages.line_comment(&id);
        if prefix.is_empty() {
            return;
        }
        let view = &editor.view;
        let source = view.string();
        let lines = source.lineRangeForRange(view.selectedRange());
        let block = source.substringWithRange(lines).to_string();
        let all_commented = block.lines().filter(|l| !l.trim().is_empty()).all(|l| l.trim_start().starts_with(&prefix));
        let mut out = String::with_capacity(block.len() + 16);
        for line in block.split_inclusive('\n') {
            let (body, newline) = line.strip_suffix('\n').map(|b| (b, "\n")).unwrap_or((line, ""));
            if body.trim().is_empty() {
                out.push_str(line);
                continue;
            }
            let indent = body.len() - body.trim_start().len();
            if all_commented {
                let rest = &body[indent..];
                let rest = rest.strip_prefix(&prefix).unwrap_or(rest);
                let rest = rest.strip_prefix(' ').unwrap_or(rest);
                out.push_str(&body[..indent]);
                out.push_str(rest);
            } else {
                out.push_str(&body[..indent]);
                out.push_str(&prefix);
                out.push(' ');
                out.push_str(&body[indent..]);
            }
            out.push_str(newline);
        }
        let replacement = NSString::from_str(&out);
        if view.shouldChangeTextInRange_replacementString(lines, Some(&replacement)) {
            if let Some(storage) = unsafe { view.textStorage() } {
                storage.replaceCharactersInRange_withString(lines, &replacement);
            }
            view.didChangeText();
            view.setSelectedRange(NSRange::new(lines.location, replacement.length()));
        }
    }

    fn choose_path(&self, folders: bool, files: bool) -> Option<PathBuf> {
        let panel = NSOpenPanel::openPanel(self.mtm());
        panel.setCanChooseDirectories(folders);
        panel.setCanChooseFiles(files);
        panel.setAllowsMultipleSelection(false);
        panel.setPrompt(Some(&NSString::from_str("Open")));
        if let Some(root) = self.ivars().root.borrow().as_ref().map(|root| file_url(&root.path)) {
            panel.setDirectoryURL(Some(&root));
        }
        if panel.runModal() == NSModalResponseOK { panel.URL().and_then(|url| path_from_url(&url)) } else { None }
    }

    fn open_path(&self, path: PathBuf) {
        let path = match path.canonicalize() {
            Ok(path) => path,
            Err(error) => {
                self.error("Could not open path", &format!("{}\n{error}", path.display()));
                return;
            }
        };
        if path.is_dir() {
            self.open_project_path(path);
            return;
        }
        let existing = self.ivars().editors.borrow().iter().position(|doc| doc.path == path);
        if let Some(index) = existing {
            self.activate_editor(index);
            return;
        }

        let theme = self.theme();
        let editor = match Editor::open(path.clone(), &theme, self.mtm()) {
            Ok(editor) => Rc::new(editor),
            Err(error) => {
                self.error("Could not open file", &format!("{}\n{error}", path.display()));
                return;
            }
        };
        if self.ivars().root.borrow().is_none()
            && let Some(parent) = path.parent()
        {
            let root = parent.ancestors().find(|dir| dir.join(".git").exists()).unwrap_or(parent);
            self.open_project_path(root.to_owned());
        }
        if let Some(root) = self.ivars().root.borrow_mut().as_mut() {
            root.reveal(&path);
        }
        self.reload_tree(Some(&path));
        editor.view.setDelegate(Some(ProtocolObject::from_ref(self)));
        editor.scroll.setHidden(true);
        self.ui().chrome.addSubview_positioned_relativeTo(&editor.scroll, NSWindowOrderingMode::Below, Some(&self.ui().console.scroll));
        // Open after the active tab, as JetBrains IDEs do.
        let index = if self.ivars().editors.borrow().is_empty() { 0 } else { self.ivars().active.get() + 1 };
        self.ivars().editors.borrow_mut().insert(index, editor);
        self.activate_editor(index);
    }

    fn open_project_path(&self, path: PathBuf) {
        let path = path.canonicalize().unwrap_or(path);
        if !path.is_dir() {
            self.error("Could not open project", &path.to_string_lossy());
            return;
        }
        if self.ivars().root.borrow().as_ref().is_some_and(|root| root.path == path) {
            return;
        }
        let mut root = Node::new(path, true);
        root.toggle();
        crate::state::remember_project(&root.path);
        crate::state::load_options(Some(&root.path));
        self.ivars().root.replace(Some(root));
        self.ivars().tree_scroll.set(0.0);
        self.ivars().tree_sel.set(Some(0));
        self.read_branch();
        self.reload_tree(None);
        self.sync_selection();
    }

    fn read_branch(&self) {
        let branch = self.ivars().root.borrow().as_ref().and_then(|root| git_branch(&root.path));
        self.ivars().branch.replace(branch);
    }

    fn reload_tree(&self, select: Option<&Path>) {
        let rows = self.ivars().root.borrow().as_ref().map(Node::rows).unwrap_or_default();
        let selected = select.and_then(|path| rows.iter().position(|row| row.path == path));
        let count = rows.len();
        self.ivars().rows.replace(rows);
        if let Some(row) = selected {
            self.ivars().tree_sel.set(Some(row));
            self.scroll_tree_to(row);
        } else if self.ivars().tree_sel.get().is_some_and(|sel| sel >= count) {
            self.ivars().tree_sel.set(count.checked_sub(1));
        }
        self.repaint();
    }

    fn editor_snapshot(&self) -> Vec<Rc<Editor>> {
        self.ivars().editors.borrow().clone()
    }

    fn active_editor(&self) -> Option<Rc<Editor>> {
        self.ivars().editors.borrow().get(self.ivars().active.get()).cloned()
    }

    fn activate_editor(&self, index: usize) {
        let editors = self.editor_snapshot();
        let Some(editor) = editors.get(index) else { return };
        self.ivars().active.set(index);
        for (i, other) in editors.iter().enumerate() {
            other.scroll.setHidden(i != index);
        }
        {
            let mut recent = self.ivars().recent_files.borrow_mut();
            recent.retain(|path| path != &editor.path);
            recent.insert(0, editor.path.clone());
            recent.truncate(50);
        }
        self.ensure_tab_visible(index);
        self.sync_selection();
        self.ui().window.makeFirstResponder(Some(&editor.view));
    }

    fn cycle_tab(&self, delta: isize) {
        let count = self.ivars().editors.borrow().len() as isize;
        if count > 1 {
            let next = (self.ivars().active.get() as isize + delta).rem_euclid(count);
            self.activate_editor(next as usize);
        }
    }

    /// Closes the editor at `index`; false when the user cancels.
    fn close_editor(&self, index: usize) -> bool {
        let Some(editor) = self.ivars().editors.borrow().get(index).cloned() else { return true };
        self.close_rc(&editor)
    }

    fn close_rc(&self, editor: &Rc<Editor>) -> bool {
        if !self.confirm_close(editor) {
            return false;
        }
        let was_active = self.active_editor().is_some_and(|active| Rc::ptr_eq(&active, editor));
        let index = {
            let mut editors = self.ivars().editors.borrow_mut();
            let Some(index) = editors.iter().position(|other| Rc::ptr_eq(other, editor)) else { return true };
            editors.remove(index);
            index
        };
        editor.scroll.removeFromSuperview();
        let count = self.ivars().editors.borrow().len();
        let active = self.ivars().active.get();
        if count == 0 {
            self.ivars().active.set(0);
            self.sync_selection();
            self.ui().window.makeFirstResponder(Some(&*self.ui().chrome));
        } else if was_active {
            // JetBrains selects the tab to the left of a closed active tab.
            self.activate_editor(index.saturating_sub(1).min(count - 1));
        } else {
            if index < active {
                self.ivars().active.set(active - 1);
            }
            self.sync_selection();
        }
        true
    }

    fn sync_selection(&self) {
        let ui = self.ui();
        let editor = self.active_editor();
        ui.window.setDocumentEdited(self.ivars().editors.borrow().iter().any(|editor| editor.dirty.get()));
        let root_name = self.ivars().root.borrow().as_ref().map(|root| root.name.clone());
        if let Some(editor) = &editor {
            let title = match &root_name {
                Some(root) => format!("{root} – {}", editor.name()),
                None => editor.name(),
            };
            ui.window.setTitle(&NSString::from_str(&title));
            ui.window.setRepresentedURL(Some(&file_url(&editor.path)));
            self.queue_highlight(Duration::ZERO);
        } else {
            ui.window.setRepresentedURL(None);
            ui.window.setTitle(&NSString::from_str(root_name.as_deref().unwrap_or("Osiris")));
        }
        view::place_traffic_lights(&ui.window);
        self.layout_views();
    }

    fn save(&self, editor: &Editor) -> bool {
        if !editor.dirty.get() {
            return true;
        }
        let overwrite = editor.has_external_change();
        if overwrite {
            let alert = self.alert("The file changed on disk", &editor.path.to_string_lossy());
            alert.addButtonWithTitle(&NSString::from_str("Cancel"));
            alert.addButtonWithTitle(&NSString::from_str("Overwrite"));
            if alert.runModal() != NSAlertSecondButtonReturn {
                return false;
            }
        }
        match editor.save(overwrite) {
            Ok(()) => {
                self.ui().window.setDocumentEdited(self.ivars().editors.borrow().iter().any(|editor| editor.dirty.get()));
                self.repaint();
                true
            }
            Err(error) => {
                self.error("Could not save file", &error.to_string());
                false
            }
        }
    }

    fn confirm_close_all(&self) -> bool {
        self.editor_snapshot().iter().all(|editor| self.confirm_close(editor))
    }

    fn confirm_close(&self, editor: &Editor) -> bool {
        if !editor.dirty.get() {
            return true;
        }
        let alert = self.alert(&format!("Save changes to “{}”?", editor.name()), &editor.path.to_string_lossy());
        alert.addButtonWithTitle(&NSString::from_str("Save"));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        alert.addButtonWithTitle(&NSString::from_str("Don’t Save"));
        match alert.runModal() {
            response if response == NSAlertFirstButtonReturn => self.save(editor),
            response if response == NSAlertThirdButtonReturn => true,
            _ => false,
        }
    }

    fn alert(&self, title: &str, detail: &str) -> Retained<NSAlert> {
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(detail));
        alert
    }

    fn error(&self, title: &str, detail: &str) {
        self.alert(title, detail).runModal();
    }

    fn text_finder(&self, action: NSTextFinderAction) {
        let Some(editor) = self.active_editor() else { return };
        self.ui().window.makeFirstResponder(Some(&*editor.view));
        let sender = NSMenuItem::new(self.mtm());
        sender.setTag(action.0);
        unsafe {
            NSApplication::sharedApplication(self.mtm()).sendAction_to_from(sel!(performTextFinderAction:), None, Some(&sender));
        }
    }

    fn go_to_line(&self) {
        let Some(editor) = self.active_editor() else { return };
        let mtm = self.mtm();
        let (line, column, _) = editor.caret();
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str("Go to Line:Column"));
        alert.addButtonWithTitle(&NSString::from_str("OK"));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        let field = NSTextField::initWithFrame(NSTextField::alloc(mtm), R::new(0.0, 0.0, 230.0, 24.0).ns());
        field.setStringValue(&NSString::from_str(&format!("{line}:{column}")));
        alert.setAccessoryView(Some(&field));
        alert.window().setInitialFirstResponder(Some(&field));
        if alert.runModal() != NSAlertFirstButtonReturn {
            return;
        }
        let input = field.stringValue().to_string();
        let mut parts = input.trim().split([':', ',']);
        let Some(line) = parts.next().and_then(|v| v.trim().parse::<usize>().ok()) else { return };
        let column = parts.next().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(1);
        self.reveal_line(&editor, line, column);
    }

    fn reveal_line(&self, editor: &Editor, line: usize, column: usize) {
        let source = editor.view.string();
        let text = source.to_string();
        let mut offset = 0;
        for (i, segment) in text.split_inclusive('\n').enumerate() {
            if i + 1 >= line {
                let within: usize = segment.trim_end_matches('\n').chars().take(column.saturating_sub(1)).map(char::len_utf16).sum();
                offset += within;
                break;
            }
            offset += segment.encode_utf16().count();
        }
        let range = NSRange::new(offset.min(source.length()), 0);
        editor.view.setSelectedRange(range);
        editor.view.scrollRangeToVisible(range);
        self.ui().window.makeFirstResponder(Some(&*editor.view));
    }

    fn queue_highlight(&self, delay: Duration) {
        if self.active_editor().is_some_and(|editor| editor.highlighted_revision.get() != editor.revision.get()) {
            self.ivars().highlight_after.set(Some(Instant::now() + delay));
            self.schedule_pump();
        }
    }

    fn schedule_pump(&self) {
        if !self.ivars().timer_pending.replace(true) {
            unsafe {
                NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(0.04, self, sel!(pump:), None, false);
            }
        }
    }

    fn update_highlights(&self) {
        let theme = self.theme();
        let mut pending = self.ivars().highlight_job.borrow_mut();
        if let Some(job) = pending.as_ref() {
            let result = match job.results.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => None,
                Err(mpsc::TryRecvError::Empty) => return,
            };
            if let Some(editor) = job.editor.upgrade() {
                if let Some((name, _)) = &result
                    && *editor.language.borrow() != *name
                {
                    editor.language.replace(name.clone());
                    self.repaint_status();
                }
                if editor.revision.get() == job.revision {
                    editor::apply_highlights(&editor.view, &theme, result.as_ref().and_then(|(_, h)| h.as_ref()));
                    editor.highlighted_revision.set(job.revision);
                }
            }
            pending.take();
        }
        if self.ivars().highlight_after.get().is_none_or(|after| Instant::now() < after) {
            return;
        }
        self.ivars().highlight_after.set(None);
        let Some(editor) = self.active_editor() else { return };
        let revision = editor.revision.get();
        if editor.highlighted_revision.get() == revision {
            return;
        }
        let source = editor.view.string();
        let too_large = source.length() > editor::MAX_HIGHLIGHT_UNITS;
        let text = if too_large { String::new() } else { source.to_string() };
        let path = editor.path.clone();
        let (sender, results) = mpsc::channel();
        let spawn = std::thread::Builder::new().name("osiris-syntax".into()).spawn(move || {
            let languages = languages();
            let id = languages.detect(&path, text.lines().next());
            let name = languages.name(&id);
            let highlights = if too_large { None } else { languages.syntax.highlights(&id, &text) };
            let _ = sender.send((name, highlights));
        });
        if spawn.is_ok() {
            *pending = Some(HighlightJob { editor: Rc::downgrade(&editor), revision, results });
            drop(pending);
            self.schedule_pump();
        }
    }

    fn run_current_file(&self) {
        let Some(editor) = self.active_editor() else {
            self.flash("Open a file to run it.");
            return;
        };
        if !self.save(&editor) {
            return;
        }
        let Some(parent) = editor.path.parent() else { return };
        let project = self
            .ivars()
            .root
            .borrow()
            .as_ref()
            .filter(|root| editor.path.starts_with(&root.path))
            .map(|root| root.path.clone());
        let cwd = project.as_deref().unwrap_or(parent);
        let Some((program, args)) = run::command_for(cwd, &editor.path) else {
            self.error("No run command for this file", "Open a script or a Rust source file in a Cargo project.");
            return;
        };
        let (program, env) = gui_program(program);
        self.ivars().run_title.replace(Some(editor.name()));
        let runner = self.ivars().runner.get_or_init(Runner::new);
        runner.start_env(editor.name(), program, args, cwd, &env, Arc::new(|| {}));
        // The console view joins the Run island once a runner exists.
        self.show_tool(Tool::Run);
        self.ui().console.revision.set(None);
        self.update_console();
        self.schedule_pump();
        self.repaint();
    }

    fn rerun_last(&self) {
        let title = self.ivars().run_title.borrow().clone();
        let target = title.and_then(|title| self.editor_snapshot().into_iter().position(|editor| editor.name() == title));
        if let Some(index) = target {
            self.activate_editor(index);
        }
        self.run_current_file();
    }

    fn is_running(&self) -> bool {
        self.ivars().runner.get().is_some_and(Runner::is_running)
    }

    fn update_console(&self) {
        let ui = self.ui();
        if ui.console.scroll.isHidden() {
            if self.is_running() {
                self.repaint();
            }
            return;
        }
        let Some(runner) = self.ivars().runner.get() else { return };
        let theme = self.theme();
        let (revision, text, colors) = {
            let state = runner.console.lock();
            if ui.console.revision.get() == Some(state.revision) {
                return;
            }
            let mut text = String::new();
            let mut colors = Vec::new();
            let mut offset = 0usize;
            for (stream, line) in state.lines.iter().rev().take(2_000).rev() {
                let line: String = line.chars().take(4_000).collect();
                let len = line.encode_utf16().count();
                let color = match stream {
                    Stream::Err => Some(theme.danger),
                    Stream::System => Some(theme.fg_muted),
                    Stream::Out => None,
                };
                if let Some(color) = color {
                    colors.push((offset, offset + len, color));
                }
                text.push_str(&line);
                text.push('\n');
                offset += len + 1;
            }
            (state.revision, text, colors)
        };
        let view = &ui.console.view;
        let clip = ui.console.scroll.contentView();
        let at_bottom = view.frame().size.height - (clip.bounds().origin.y + clip.bounds().size.height) < 30.0;
        view.setString(&NSString::from_str(&text));
        editor::style_text(view, &theme, false);
        editor::apply_console_colors(view, &colors);
        if at_bottom || ui.console.revision.get().is_none() {
            view.scrollRangeToVisible(NSRange::new(view.string().length(), 0));
        }
        ui.console.revision.set(Some(revision));
        self.repaint();
    }
}

/// The current branch from `.git/HEAD` (or the worktree's `gitdir`), without running git.
fn git_branch(root: &Path) -> Option<String> {
    let mut git = root.ancestors().map(|dir| dir.join(".git")).find(|git| git.exists())?;
    if git.is_file() {
        let pointer = std::fs::read_to_string(&git).ok()?;
        let dir = pointer.strip_prefix("gitdir:")?.trim();
        git = git.parent()?.join(dir);
    }
    let head = std::fs::read_to_string(git.join("HEAD")).ok()?;
    let head = head.trim();
    Some(match head.strip_prefix("ref: refs/heads/") {
        Some(branch) => branch.to_owned(),
        None => head.chars().take(8).collect(),
    })
}

fn gui_program(program: PathBuf) -> (PathBuf, Vec<(String, String)>) {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut paths: Vec<_> = std::env::split_paths(&inherited).filter(|dir| !dir.as_os_str().is_empty()).collect();
    // Apps launched from Finder get a minimal PATH; add the usual toolchain locations.
    for dir in home
        .iter()
        .flat_map(|home| [home.join(".cargo/bin"), home.join(".local/bin")])
        .chain([PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin")])
    {
        if !paths.contains(&dir) && dir.is_dir() {
            paths.push(dir);
        }
    }
    let program = if program.components().count() == 1 {
        paths.iter().map(|dir| dir.join(&program)).find(|path| path.is_file()).unwrap_or(program)
    } else {
        program
    };
    let mut env: Vec<(String, String)> = std::env::join_paths(paths)
        .ok()
        .and_then(|path| path.into_string().ok())
        .map(|path| vec![("PATH".into(), path)])
        .unwrap_or_default();
    // Output in the order the program wrote it, as JetBrains IDEs run Python.
    env.push(("PYTHONUNBUFFERED".into(), "1".into()));
    (program, env)
}

fn path_from_url(url: &NSURL) -> Option<PathBuf> {
    if !url.isFileURL() {
        return None;
    }
    // Foundation owns the NUL-terminated representation for the life of the URL.
    let bytes = unsafe { CStr::from_ptr(url.fileSystemRepresentation().as_ptr()) }.to_bytes();
    Some(PathBuf::from(OsString::from_vec(bytes.to_vec())))
}

fn file_url(path: &Path) -> Retained<NSURL> {
    let mut bytes = path.as_os_str().as_bytes().to_vec();
    bytes.push(0);
    // Paths received from the filesystem have no embedded NUL.
    unsafe {
        NSURL::fileURLWithFileSystemRepresentation_isDirectory_relativeToURL(
            std::ptr::NonNull::from(&bytes[0]).cast(),
            path.is_dir(),
            None,
        )
    }
}

pub fn run(path: Option<PathBuf>) {
    let mtm = MainThreadMarker::new().expect("AppKit must run on the main thread");
    objc2::rc::autoreleasepool(|_| {
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        let controller: Retained<Controller> =
            unsafe { objc2::msg_send![super(Controller::alloc(mtm).set_ivars(State::new(path))), init] };
        APP.with(|cell| {
            let _ = cell.set(controller.clone());
        });
        app.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
        app.run();
        app.setDelegate(None);
    });
}
