//! Rust + Win32 front end: one top-level window, custom frame, everything
//! painted with Direct2D. No WebView, no JavaScript, no UI framework.

mod actions;
pub(crate) mod agents;
mod app;
mod assist;
mod chooser;
mod editing;
mod inplace;
mod intentions;
mod quickdef;
mod templates;
mod breakpoints;
mod usages;
mod code_vision;
pub mod inlays;
#[cfg(test)]
mod inlays_tests;
mod sticky;
mod local_history;
mod file_ops;
mod file_refs;
mod new_item;
mod trash;
mod chrome;
mod console_sel;
mod console_view;
mod debug_view;
mod debug_dialogs;
mod expr;
mod run_view;
mod test_view;
mod project_view;
mod tool_chrome;
mod hover;
pub(crate) mod debugtools;
mod beforelaunch;
mod dialog_focus;
mod envdialog;
mod newproject;
mod dialogs;
mod find;
mod fs_watch;
mod refactor;
mod diff;
#[cfg_attr(target_os = "macos", path = "macos/gfx.rs")]
mod gfx;
mod ide;
mod input;
mod keymap;
mod navwin;
mod menu;
mod paint;
mod problems;
#[cfg(all(test, windows))]
mod parity;
mod panel;
mod panels;
#[cfg_attr(target_os = "macos", path = "macos/prewarm.rs")]
mod prewarm;
mod runconfigs;
mod runchooser;
mod search;
mod typepicker;
mod settings;
mod ssh;
mod deploy;
mod macros;
#[cfg_attr(target_os = "macos", path = "macos/single.rs")]
mod single;
#[cfg_attr(target_os = "macos", path = "macos/sys.rs")]
mod sys;
mod tools;
mod ui;
mod update;
mod whatsnew;
pub(crate) mod viewers;
mod http;
mod vcs;
mod terminal;
mod web_links;
pub(crate) mod vim;

use app::{App, Focus, Hit, WM_FILES_INDEXED, WM_RUN_OUTPUT};
use input::Command;
use paint::{CAPTION_W, TITLE_H};
use std::cell::RefCell;
use std::path::PathBuf;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT, ScreenToClient};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, DragQueryPoint, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

#[cfg(windows)]
thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

#[cfg(target_os = "macos")]
mod workspaces;

const TIMER_SELECT_EDGE: usize = 12;
const TIMER_CARET: usize = 1;
const TIMER_HIGHLIGHT: usize = 2;
const ICO: &[u8] = include_bytes!("../../../assets/osiris.ico");

pub(super) fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    #[cfg(windows)]
    return APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)));
    #[cfg(target_os = "macos")]
    workspaces::app().and_then(|app| app.state.try_borrow_mut().ok().map(|mut a| f(&mut a)))
}

/// Read access while the app may already be borrowed mutably (dialog constructors).
pub(super) fn with_app_ref<R>(f: impl FnOnce(&App) -> R) -> Option<R> {
    #[cfg(windows)]
    return APP.with(|a| a.try_borrow().ok().and_then(|a| a.as_ref().map(f)));
    #[cfg(target_os = "macos")]
    workspaces::app().and_then(|app| app.state.try_borrow().ok().map(|a| f(&a)))
}

thread_local! {
    static FULLSCREEN: std::cell::Cell<Option<WINDOWPLACEMENT>> = const { std::cell::Cell::new(None) };
}

impl App {
    /// Borderless full screen on the window's monitor (View Mode > Full Screen).
    pub fn set_full_screen(&mut self, on: bool) {
        use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
        let hwnd = self.hwnd;
        unsafe {
            if on && FULLSCREEN.with(|f| f.get()).is_none() {
                let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                let _ = GetWindowPlacement(hwnd, &mut wp);
                FULLSCREEN.with(|f| f.set(Some(wp)));
                let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
                let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                SetWindowLongW(hwnd, GWL_STYLE, (style & !WS_OVERLAPPEDWINDOW.0 | WS_POPUP.0) as i32);
                let r = mi.rcMonitor;
                let _ = SetWindowPos(hwnd, Some(HWND_TOP), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_FRAMECHANGED | SWP_NOOWNERZORDER);
                self.full_screen = true;
            } else if !on && let Some(wp) = FULLSCREEN.with(|f| f.take()) {
                let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                SetWindowLongW(hwnd, GWL_STYLE, (style & !WS_POPUP.0 | WS_OVERLAPPEDWINDOW.0) as i32);
                let _ = SetWindowPlacement(hwnd, &wp);
                let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER);
                self.full_screen = false;
            }
        }
    }

    pub fn apply_editor_font(&mut self) {
        let family = crate::state::get("editor.font").unwrap_or_else(|| "JetBrains Mono".into());
        let size: f32 = crate::state::get("editor.size").and_then(|v| v.parse().ok()).unwrap_or(13.0);
        let opt = crate::state::options();
        let spacing = opt.editor.line_height / size.max(8.0);
        unsafe { SetTimer(Some(self.hwnd), TIMER_CARET, opt.editor.appearance.caret_blink_period.clamp(100, 5000), None); }
        self.gfx.set_code_font(&family, size, spacing);
    }
}

pub fn set_dark_frame(hwnd: HWND, dark: bool) {
    let v: windows::core::BOOL = dark.into();
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &v as *const _ as _, 4);
    }
}

pub fn run(initial: Option<PathBuf>) {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if single::applies(&args) && single::forwardable(initial.as_deref()) {
        let paths: Vec<PathBuf> = initial.iter().map(|p| std::path::absolute(p).unwrap_or_else(|_| p.clone())).collect();
        if !single::claim(&paths) {
            return;
        }
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let hinst: HINSTANCE = GetModuleHandleW(PCWSTR::null()).unwrap_or_default().into();
        // System metrics give DPI-correct sizes (e.g. 40/20 px at 125%), so the taskbar
        // and title bar get a crisp bitmap instead of a scaled 32/16 one.
        let big = sys::icon_from_ico(ICO, GetSystemMetrics(SM_CXICON).max(32)).unwrap_or_default();
        let small = sys::icon_from_ico(ICO, GetSystemMetrics(SM_CXSMICON).max(16)).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            hIcon: big,
            hIconSm: small,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: w!("OsirisWorkbench"),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hint = std::env::args_os().nth(2).map(PathBuf::from).filter(|p| p.is_dir());
        create_workbench(initial, hint, true).expect("Create workbench");

        prewarm::ensure();

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

pub(super) fn create_workbench(initial: Option<PathBuf>, hint: Option<PathBuf>, startup: bool) -> windows::core::Result<()> {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(PCWSTR::null()).unwrap_or_default().into();
        let (x, y, cw, ch) = crate::state::window_rect().unwrap_or((CW_USEDEFAULT, CW_USEDEFAULT, 1280, 820));
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("OsirisWorkbench"),
            w!("Osiris"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            x,
            y,
            cw,
            ch,
            None,
            None,
            Some(hinst),
            None,
        )
        ?;
        // The taskbar asks the window first (WM_GETICON). Without this it falls back to the
        // shell's cached icon for osiris.exe, which keeps showing an old icon after an update.
        SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(sys::icon_from_ico(ICO, GetSystemMetrics(SM_CXICON).max(32)).unwrap_or_default().0 as isize)));
        SendMessageW(hwnd, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(sys::icon_from_ico(ICO, GetSystemMetrics(SM_CXSMICON).max(16)).unwrap_or_default().0 as isize)));
        #[cfg(target_os = "macos")]
        let _scope = workspaces::enter(hwnd);
        let dpi = GetDpiForWindow(hwnd) as f32;
        let gfx = gfx::Gfx::new(hwnd, dpi).expect("Direct2D");
        // Islands Light is the default, as in the original.
        let theme_id = crate::state::get("theme").unwrap_or_else(|| if cfg!(target_os = "macos") { "dark" } else { "light" }.into());
        let dark = crate::theme::Theme::by_id(&theme_id).dark;
        crate::state::load_options(None);
        let mut app = App::new(hwnd, gfx, dark);
        app.theme = crate::theme::Theme::by_id(&theme_id);
        app.apply_editor_font();
        set_dark_frame(hwnd, dark);
        #[cfg(windows)]
        APP.with(|a| *a.borrow_mut() = Some(app));
        #[cfg(target_os = "macos")]
        workspaces::insert(hwnd, app);
        let m = MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &m);
        DragAcceptFiles(hwnd, true);
        // Re-run WM_NCCALCSIZE so the custom frame takes effect before showing.
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
        let show = if crate::state::get("maximized").as_deref() == Some("1") { SW_SHOWMAXIMIZED } else { SW_SHOW };
        let _ = ShowWindow(hwnd, show);
        // Paint before touching project files, network paths or Git.
        let _ = windows::Win32::Graphics::Gdi::UpdateWindow(hwnd);
        with_app(|app|{
            // A file opens inside the last project when it belongs to it, else in its folder.
            let reopen = crate::state::get("startup.reopen").as_deref() != Some("0");
            let last = crate::state::last_project().filter(|_| reopen && startup);
            // `osiris <file> <project>` (a tab dragged out of another window) names the project.
            let last = hint.or(last);
            let project = match &initial {
                Some(p) if p.is_dir() => Some(p.clone()),
                Some(f) => match last {
                    Some(l) if f.starts_with(&l) => Some(l),
                    _ => f.parent().map(|d| d.to_path_buf()),
                },
                None => last,
            };
            if let Some(p) = &project {
                app.open_project(p);
            }
            if let Some(f) = initial.filter(|p| p.is_file()) {
                app.open_file(&f);
            }
            if startup { update::auto_check(app); }
        });
        invalidate(hwnd);
        Ok(())
    }
}

pub(super) fn open_workbench(path: PathBuf, project: Option<PathBuf>) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let mut command = std::process::Command::new(std::env::current_exe()?);
        command.arg(path);
        if let Some(project) = project {
            command.arg(project);
        }
        command.spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        // Defer until the current input handler releases its workbench and settings.
        windows::mac::defer(move || {
            if let Err(error) = create_workbench(Some(path), project, false) {
                eprintln!("Could not open Osiris window: {error:?}");
            }
        });
    }
    Ok(())
}

/// Posted to itself after WM_COPYDATA; LPARAM is a `Box<Vec<PathBuf>>`.
const WM_OPEN_PATHS: u32 = WM_APP + 64;

/// Opens dropped or forwarded paths: folders as projects, files in the current project.
fn open_paths(hwnd: HWND, paths: Vec<PathBuf>) {
    with_app(|a| {
        for p in paths {
            if p.is_dir() {
                a.open_project(&p);
            } else {
                if a.project.is_none()
                    && let Some(parent) = p.parent()
                {
                    a.open_project(parent);
                }
                a.open_file(&p);
            }
        }
    });
    invalidate(hwnd);
}

fn lparam_xy(l: LPARAM) -> (i32, i32) {
    ((l.0 & 0xffff) as i16 as i32, ((l.0 >> 16) & 0xffff) as i16 as i32)
}

thread_local! {static MENU_ZOOM:std::cell::Cell<i32>=const{std::cell::Cell::new(100)};}
fn zoom()->f32{MENU_ZOOM.get()as f32/100.}
fn set_zoom(a:&mut App,delta:i32){
    let old=zoom();
    MENU_ZOOM.set(if delta==0{100}else{(MENU_ZOOM.get()+delta).clamp(70,180)});
    let ratio=zoom()/old;
    a.width/=ratio;a.height/=ratio;
    a.gfx.set_dpi(a.gfx.dpi*ratio);
    a.flash(format!("Zoom {}%",MENU_ZOOM.get()))
}
fn dips(hwnd: HWND, px: i32, py: i32) -> (f32, f32) {
    let dpi = unsafe { GetDpiForWindow(hwnd) } as f32;
    let s = 96.0 / (dpi.max(1.0)*zoom());
    (px as f32 * s, py as f32 * s)
}

fn invalidate(hwnd: HWND) {
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false);
    }
}

fn frame_thickness(hwnd: HWND) -> (i32, i32) {
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
        (GetSystemMetricsForDpi(SM_CXFRAME, dpi) + pad, GetSystemMetricsForDpi(SM_CYFRAME, dpi) + pad)
    }
}

fn run_command(hwnd: HWND, cmd: Command) {
    match cmd {
        Command::OpenProject => {
            if let Some(p) = sys::pick(hwnd, true) {
                with_app(|a| a.open_project_with_policy(&p));
            }
        }
        Command::OpenFile => {
            if let Some(p) = sys::pick(hwnd, false) {
                with_app(|a| {
                    if a.project.is_none()
                        && let Some(parent) = p.parent()
                    {
                        a.open_project(parent);
                    }
                    a.open_file(&p);
                });
            }
        }
        Command::MainMenu => {
            with_app(|a| {
                a.open_title(0);
            });
        }
        Command::Action(act) => actions::run_action(hwnd, act),
        Command::Repaint | Command::None => {}
    }
    flush_pending(hwnd);
    invalidate(hwnd);
}

/// Runs actions queued by panels and dialogs (they can't open system dialogs mid-borrow).
fn flush_pending(hwnd: HWND) {
    for _ in 0..8 {
        let Some(a) = with_app(|a| a.pending_action.take()).flatten() else { return };
        actions::run_action(hwnd, a);
    }
}

use actions::id::*;

pub(super) fn on_menu(hwnd: HWND, id: usize) {
    if let Some(op)=match id{CUT=>Some("cut"),COPY=>Some("copy"),PASTE=>Some("paste"),SELECT_ALL=>Some("selectAll"),_=>None}
        &&with_app(|a|actions::gaps::edit(a,op)).unwrap_or(false){return}
    match id {
        OPEN_PROJECT => run_command(hwnd, Command::OpenProject),
        OPEN_FILE => run_command(hwnd, Command::OpenFile),
        SAVE_ALL => {
            with_app(|a| a.explicit_save());
        }
        CLOSE_TAB => {
            with_app(|a| a.close_tab(a.active));
        }
        CLOSE_PROJECT => {
            with_app(|a| {
                if !a.save_before_leaving() { return; }
                a.nav = Default::default();
                a.menu_history = Default::default();
                a.deploy=Default::default();
                a.panels.remove(&tools::Tool::Agents);
                agents::hub::shutdown();
                a.stop_runs();
                a.stop_debug_sessions();
                a.popup = None;
                a.split = None;
                a.closed_tabs.clear();
                local_history::open_store(None);
                a.project = None;
                crate::state::load_options(None);
                a.apply_editor_font();
                a.tree = None;
                a.rows.clear();
                a.docs.clear();
                a.active = 0;
                a.branch = None;
                a.vcs_root = None;
                a.right_tool = None;
                a.bottom_tool = None;
                crate::state::set("project", "");
            });
        }
        EXIT => unsafe {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        },
        // Edit commands reuse the editor keymap with a synthetic Ctrl state.
        UNDO => {
            with_app(|a| a.doc_mut().map(|d| d.doc.undo()));
        }
        REDO => {
            with_app(|a| a.doc_mut().map(|d| d.doc.redo()));
        }
        CUT => {
            with_app(|a| {
                let hwnd = a.hwnd;
                if let Some(d) = a.doc_mut().filter(|d| d.doc.has_selection()) {
                    sys::clipboard_set(hwnd, &d.doc.selected_text());
                    d.doc.insert("", crate::model::editor::EditKind::Other);
                }
            });
        }
        COPY => {
            with_app(|a| {
                let hwnd = a.hwnd;
                if let Some(d) = a.doc().filter(|d| d.doc.has_selection()) {
                    sys::clipboard_set(hwnd, &d.doc.selected_text());
                }
            });
        }
        PASTE => {
            with_app(|a| {
                if let Some(t) = sys::clipboard_get(a.hwnd)
                    && let Some(d) = a.doc_mut()
                {
                    d.doc.insert(&t, crate::model::editor::EditKind::Other);
                }
            });
        }
        SELECT_ALL => {
            with_app(|a| a.doc_mut().map(|d| d.doc.select_all()));
        }
        FIND => {
            with_app(|a| {
                if !a.docs.is_empty() {
                    a.open_find(false);
                }
            });
        }
        DUPLICATE => {
            with_app(|a| a.doc_mut().map(|d| d.doc.duplicate()));
        }
        COMMENT => {
            with_app(|a| {
                if let Some(d) = a.doc_mut() {
                    let prefix = d.comment.clone();
                    d.doc.toggle_comment(&prefix);
                }
            });
        }
        THEME => {
            with_app(|a| a.toggle_theme());
        }
        GOTO_FILE => {
            with_app(|a| a.open_popup());
        }
        LOCATE => {
            with_app(|a| a.locate_active());
        }
        RUN => {
            with_app(|a| a.run_selected(false));
        }
        STOP => {
            with_app(|a| a.stop_runs());
        }
        ABOUT => {
            with_app(|a| a.open_dialog(Box::new(dialogs::AboutDialog::default())));
        }
        _ => {}
    }
    invalidate(hwnd);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    #[cfg(target_os = "macos")]
    let _scope = workspaces::enter(hwnd);
    let r = unsafe { wndproc_inner(hwnd, msg, wp, lp) };
    if matches!(msg, WM_LBUTTONUP | WM_LBUTTONDOWN | WM_RBUTTONUP | WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR | WM_RUN_OUTPUT) {
        let had = with_app(|a| a.pending_action.is_some()).unwrap_or(false);
        if had {
            flush_pending(hwnd);
            invalidate(hwnd);
        }
    }
    r
}

unsafe fn wndproc_inner(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if matches!(msg, WM_KEYDOWN|WM_CHAR|WM_LBUTTONDOWN|WM_RBUTTONDOWN|WM_MOUSEWHEEL) {
            with_app(|a| a.last_input=Some(std::time::Instant::now()));
        }
        if matches!(msg,WM_KILLFOCUS|WM_LBUTTONDOWN|WM_RBUTTONDOWN|WM_MBUTTONDOWN) {
            with_app(|a|a.alt_menu_pending=false);
        }
        match msg {
            #[cfg(target_os = "macos")]
            WM_COMMAND => {
                match wp.0 {
                    windows::mac::SHOW_NOTES => { with_app(whatsnew::open_current); }
                    windows::mac::CHECK_UPDATES => { with_app(|a| update::check(a, true)); }
                    windows::mac::TERMINAL_FOCUSED => return LRESULT(with_app_ref(|a|
                        a.focus == Focus::Panel(tools::Tool::Terminal) && a.dialog.is_none() && a.popup.is_none()
                    ).unwrap_or(false) as isize),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_SYSKEYUP | WM_KEYUP if matches!(wp.0, 0x11 | 0xa2 | 0xa3) => {
                if with_app(|a| { a.switcher_released(); a.double_ctrl_released() }) == Some(true) {
                    run_command(hwnd, input::Command::Action(menu::Action::RunAnything));
                }
                invalidate(hwnd);
                LRESULT(0)
            }
            WM_SYSKEYUP | WM_KEYUP if wp.0==0x12 => {
                if with_app(|a| std::mem::take(&mut a.alt_menu_pending) && a.dialog.is_none() && a.popup.is_none() && crate::state::options().appearance.main_menu_alt).unwrap_or(false){
                    with_app(|a|if a.menu.is_some(){a.menu=None}else{a.open_title(0)});
                    invalidate(hwnd);
                    return LRESULT(0);
                }
                DefWindowProcW(hwnd,msg,wp,lp)
            }
            WM_NCCALCSIZE if wp.0 != 0 && FULLSCREEN.with(|f| f.get()).is_some() => LRESULT(0),
            WM_NCCALCSIZE if wp.0 != 0 => {
                // Remove the system caption; keep resize borders. When maximized
                // Windows overhangs the frame, so pull the client back on screen.
                let params = &mut *(lp.0 as *mut NCCALCSIZE_PARAMS);
                if IsZoomed(hwnd).as_bool() {
                    let (fx, fy) = frame_thickness(hwnd);
                    params.rgrc[0].left += fx;
                    params.rgrc[0].right -= fx;
                    params.rgrc[0].top += fy;
                    params.rgrc[0].bottom -= fy;
                } else {
                    // Keep a hairline top so DWM draws the shadow/accent border.
                    params.rgrc[0].top += 0;
                    let (fx, fy) = frame_thickness(hwnd);
                    params.rgrc[0].left += fx;
                    params.rgrc[0].right -= fx;
                    params.rgrc[0].bottom -= fy;
                }
                LRESULT(0)
            }
            WM_NCHITTEST => {
                let (sx, sy) = lparam_xy(lp);
                let mut pt = POINT { x: sx, y: sy };
                let _ = ScreenToClient(hwnd, &mut pt);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let (fx, fy) = frame_thickness(hwnd);
                if !IsZoomed(hwnd).as_bool() && pt.y < fy && pt.y >= 0 {
                    if pt.x < fx * 2 {
                        return LRESULT(HTTOPLEFT as isize);
                    }
                    if pt.x > rc.right - fx * 2 {
                        return LRESULT(HTTOPRIGHT as isize);
                    }
                    return LRESULT(HTTOP as isize);
                }
                let (x, y) = dips(hwnd, pt.x, pt.y);
                let r = with_app(|a| {
                    let maxr_x = a.width - 2.0 * CAPTION_W;
                    if cfg!(windows) && a.dialog.is_none() && a.menu.is_none() && a.popup.is_none() && y < TITLE_H && x >= maxr_x && x < maxr_x + CAPTION_W {
                        HTMAXBUTTON
                    } else if a.is_caption(x, y) {
                        HTCAPTION
                    } else {
                        HTCLIENT
                    }
                });
                if let Some(code) = r {
                    return LRESULT(code as isize);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            // Snap Layouts: Windows shows the flyout over HTMAXBUTTON, so the
            // maximize button's clicks arrive as non-client messages.
            WM_NCMOUSEMOVE => {
                let over = wp.0 as u32 == HTMAXBUTTON;
                let changed = with_app(|a| {
                    let h = if over { Some(Hit::Maximize) } else if wp.0 as u32 == HTCAPTION { Some(Hit::Caption) } else { None };
                    let c = a.hover != h;
                    a.hover = h;
                    c
                })
                .unwrap_or(false);
                if changed {
                    invalidate(hwnd);
                }
                if over {
                    let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | windows::Win32::UI::Input::KeyboardAndMouse::TME_NONCLIENT, hwndTrack: hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut tme);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_NCLBUTTONDOWN if wp.0 as u32 == HTMAXBUTTON => {
                with_app(|a| a.pressed = Some(Hit::Maximize));
                invalidate(hwnd);
                LRESULT(0)
            }
            WM_NCLBUTTONUP if wp.0 as u32 == HTMAXBUTTON => {
                with_app(|a| a.pressed = None);
                let _ = ShowWindow(hwnd, if IsZoomed(hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
                LRESULT(0)
            }
            0x02A2 /* WM_NCMOUSELEAVE */ | 0x02A3 /* WM_MOUSELEAVE */ => {
                with_app(|a| {
                    a.hover = None;
                    a.mouse = (-1.0, -1.0);
                });
                invalidate(hwnd);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                with_app(|a| a.paint());
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_SIZE => {
                let w = (lp.0 & 0xffff) as u32;
                let h = ((lp.0 >> 16) & 0xffff) as u32;
                with_app(|a| {
                    a.gfx.resize(w, h);
                    let (dw, dh) = dips(hwnd, w as i32, h as i32);
                    a.width = dw;
                    a.height = dh;
                    a.maximized = IsZoomed(hwnd).as_bool();
                });
                invalidate(hwnd);
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let dpi = (wp.0 & 0xffff) as f32;
                with_app(|a| a.gfx.set_dpi(dpi*zoom()));
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let mm = &mut *(lp.0 as *mut MINMAXINFO);
                let s = GetDpiForWindow(hwnd) as f32 * zoom() / 96.0;
                mm.ptMinTrackSize = POINT { x: (640.0 * s) as i32, y: (400.0 * s) as i32 };
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let (px, py) = lparam_xy(lp);
                let (x, y) = dips(hwnd, px, py);
                let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut tme);
                if with_app_ref(|a| matches!(a.drag,app::Drag::Select) &&
                    (x<a.text_x || x>a.editor_rect.r()-16.)).unwrap_or(false) {
                    SetTimer(Some(hwnd), TIMER_SELECT_EDGE, 32, None);
                }
                if with_app(|a| a.on_mouse_move(x, y)).unwrap_or(false) {
                    invalidate(hwnd);
                }
                LRESULT(0)
            }
            WM_MBUTTONDOWN => {
                let (px, py) = lparam_xy(lp);
                let (x, y) = dips(hwnd, px, py);
                if with_app(|a| a.on_middle_down(x, y)).unwrap_or(false) {
                    invalidate(hwnd);
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (px, py) = lparam_xy(lp);
                let (x, y) = dips(hwnd, px, py);
                SetCapture(hwnd);
                if let Some(cmd) = with_app(|a| a.on_mouse_down(x, y)) {
                    run_command(hwnd, cmd);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let (px, py) = lparam_xy(lp);
                let (x, y) = dips(hwnd, px, py);
                let _ = ReleaseCapture();
                let hit = with_app(|a| a.pressed.filter(|h| a.hit_at(x, y) == Some(*h))).flatten();
                match hit {
                    Some(Hit::Minimize) => {
                        with_app(|a| a.pressed = None);
                        let _ = ShowWindow(hwnd, SW_MINIMIZE);
                    }
                    Some(Hit::Maximize) => {
                        with_app(|a| a.pressed = None);
                        let _ = ShowWindow(hwnd, if IsZoomed(hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
                    }
                    Some(Hit::Close) => {
                        with_app(|a| a.pressed = None);
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                    _ => {
                        if let Some(cmd) = with_app(|a| a.on_mouse_up(x, y)) {
                            run_command(hwnd, cmd);
                        }
                    }
                }
                invalidate(hwnd);
                LRESULT(0)
            }
            WM_RBUTTONDOWN => {
                let (px, py) = lparam_xy(lp);
                let (x, y) = dips(hwnd, px, py);
                with_app(|a| a.on_right_click(x, y));
                invalidate(hwnd);
                LRESULT(0)
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let delta = ((wp.0 >> 16) & 0xffff) as i16 as f32;
                let (sx, sy) = lparam_xy(lp);
                let mut pt = POINT { x: sx, y: sy };
                let _ = ScreenToClient(hwnd, &mut pt);
                let (x, y) = dips(hwnd, pt.x, pt.y);
                with_app(|a| a.on_wheel(x, y, delta, msg == WM_MOUSEHWHEEL));
                invalidate(hwnd);
                LRESULT(0)
            }
            WM_SETCURSOR if (lp.0 & 0xffff) as u32 == HTCLIENT => {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = ScreenToClient(hwnd, &mut pt);
                let (x, y) = dips(hwnd, pt.x, pt.y);
                let cursor = with_app(|a| match a.hit_at(x, y) {
                    Some(Hit::EditorText) | Some(Hit::FindBar) | Some(Hit::FindReplace) | Some(Hit::PopupInput) | Some(Hit::ConsoleInput) => IDC_IBEAM,
                    Some(Hit::View(id)) => viewers::cursor(a, id),
                    Some(Hit::WebLink(_) | Hit::ConsoleLink(_)) | Some(Hit::Page(_)) => IDC_HAND,
                    Some(Hit::Panel(app::Tool::DatabaseOutput, id)) if panels::database::resizing(a, id, x, y) => IDC_SIZEWE,
                    Some(Hit::Panel(app::Tool::Services | app::Tool::HttpClient, panels::services::SPLIT)) => IDC_SIZEWE,
                    Some(Hit::Panel(t, id)) => {
                        a.with_panel(t, |p, _| match p.split_cursor(id) {
                            Some(down) => if down { IDC_SIZENS } else { IDC_SIZEWE },
                            _ if p.link_cursor(id) => IDC_HAND,
                            _ => if p.text_cursor(id) { IDC_IBEAM } else { IDC_ARROW },
                        }).unwrap_or(IDC_ARROW)
                    }
                    Some(Hit::Dialog(runconfigs::SPLIT | runconfigs::RIGHT)) => IDC_SIZEWE,
                    Some(Hit::Dialog(runconfigs::BOTTOM)) => IDC_SIZENS,
                    Some(Hit::Dialog(runconfigs::CORNER)) => IDC_SIZENWSE,
                    Some(Hit::Dialog(runconfigs::MOVE)) => IDC_SIZEALL,
                    Some(Hit::DialogFrame(e)) => {
                        use paint::{FRAME_B, FRAME_L, FRAME_MOVE, FRAME_R, FRAME_T};
                        let (h, v) = (e & (FRAME_L | FRAME_R) != 0, e & (FRAME_T | FRAME_B) != 0);
                        if e & FRAME_MOVE != 0 { IDC_ARROW }
                        else if h && v { if e == FRAME_L | FRAME_T || e == FRAME_R | FRAME_B { IDC_SIZENWSE } else { IDC_SIZENESW } }
                        else if h { IDC_SIZEWE } else { IDC_SIZENS }
                    }
                    Some(Hit::Dialog(id)) if a.dialog.as_ref().is_some_and(|d| d.split_cursor(id)) => IDC_SIZEWE,
                    Some(Hit::Dialog(id)) => {
                        if a.dialog.as_ref().is_some_and(|d| d.text_cursor(id)) { IDC_IBEAM } else { IDC_ARROW }
                    }
                    Some(Hit::SplitProject) | Some(Hit::SplitRight) | Some(Hit::Dbg(debug_view::SPLIT)) | Some(Hit::Test(test_view::SPLIT)) => IDC_SIZEWE,
                    Some(Hit::Dbg(debug_view::EVAL | debug_view::EDIT | debug_view::REPL)) => IDC_IBEAM,
                    Some(Hit::SplitBottom) => IDC_SIZENS,
                    _ => IDC_ARROW,
                })
                .unwrap_or(IDC_ARROW);
                SetCursor(LoadCursorW(None, cursor).ok());
                LRESULT(1)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = wp.0 as u16;
                // A held Shift or Ctrl auto-repeats WM_KEYDOWN. Those repeats are not taps: counting
                // them opened Search Everywhere (double Shift) or Run Anything (double Ctrl) while the
                // key was merely held. A hold also cancels a pending first tap, as in IntelliJ.
                if matches!(vk, 0x10 | 0x11) && lp.0 & (1 << 30) != 0 {
                    with_app(|a| { a.last_shift = None; a.last_ctrl = None; });
                    return LRESULT(0);
                }
                if vk!=0x12 || lp.0 & (1<<30)==0 {
                    with_app(|a|a.alt_menu_pending=vk==0x12 && !input::mods().ctrl && !input::mods().shift);
                }
                // Let Alt+F4 and Alt+Space reach the system.
                if msg == WM_SYSKEYDOWN && (vk == 0x73 || vk == 0x20) {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                }
                let r = with_app(|a| a.on_key(vk));
                match r {
                    Some((cmd, consumed)) => {
                        run_command(hwnd, cmd);
                        if consumed {
                            SetTimer(Some(hwnd), TIMER_HIGHLIGHT, 120, None);
                            return LRESULT(0);
                        }
                        if msg == WM_SYSKEYDOWN {
                            return DefWindowProcW(hwnd, msg, wp, lp);
                        }
                        LRESULT(0)
                    }
                    None => DefWindowProcW(hwnd, msg, wp, lp),
                }
            }
            WM_SYSCHAR => {
                // Swallow Alt+digit beeps; Alt+Space still opens the system menu.
                if wp.0 == 0x20 { DefWindowProcW(hwnd, msg, wp, lp) } else { LRESULT(0) }
            }
            WM_CHAR => {
                let code = wp.0 as u32;
                // Surrogate pairs arrive as two WM_CHARs.
                thread_local!(static HIGH: std::cell::Cell<u16> = const { std::cell::Cell::new(0) });
                let ch = if (0xD800..0xDC00).contains(&code) {
                    HIGH.with(|h| h.set(code as u16));
                    None
                } else if (0xDC00..0xE000).contains(&code) {
                    let hi = HIGH.with(|h| h.replace(0));
                    char::decode_utf16([hi, code as u16]).next().and_then(|r| r.ok())
                } else {
                    char::from_u32(code)
                };
                if let Some(ch) = ch
                    && with_app(|a| a.on_char(ch)).unwrap_or(false)
                {
                    SetTimer(Some(hwnd), TIMER_HIGHLIGHT, 120, None);
                    invalidate(hwnd);
                }
                LRESULT(0)
            }
            WM_TIMER => {
                match wp.0 {
                    TIMER_SELECT_EDGE => {
                        let changed = with_app(|a| {
                            let (x,y) = a.mouse;
                            if !matches!(a.drag,app::Drag::Select) || (x>=a.text_x && x<=a.editor_rect.r()-16.) {
                                return false;
                            }
                            let before = a.doc().map(|d|d.doc.scroll_x);
                            a.on_mouse_move(x,y);
                            before != a.doc().map(|d|d.doc.scroll_x)
                        }).unwrap_or(false);
                        if changed { invalidate(hwnd); } else { let _=KillTimer(Some(hwnd),TIMER_SELECT_EDGE); }
                    }
                    TIMER_CARET => {
                        // An unfocused or minimized frame shows a steady caret (as IDEA does) and is
                        // not repainted: blinking it redrew the whole workbench twice a second.
                        let idle = IsIconic(hwnd).as_bool() || with_app_ref(|a| !a.active_window).unwrap_or(false);
                        let changed = with_app(|a| {
                            let opt = crate::state::options();
                            let caret_was_on = a.caret_on;
                            let mut saved = false;
                            if opt.general.save_on_idle && a.last_input.is_some_and(|at| at.elapsed().as_secs()>=u64::from(opt.general.idle_seconds.max(1))) {
                                a.last_input=None;
                                if a.docs.iter().any(|d| d.doc.dirty()) {a.save_all(); saved = true;}
                            }
                            let no_caret = cfg!(target_os = "macos") && a.dialog.is_none() && a.popup.is_none()
                                && (a.focus == Focus::Tree || (a.focus == Focus::Editor
                                    && a.docs.get(a.active).is_none_or(|d| d.page.is_some())));
                            if idle || no_caret || !opt.editor.appearance.caret_blinking {
                                a.caret_on = true;
                            } else {
                                a.caret_on = !a.caret_on;
                            }
                            let term = tools::Tool::Terminal;
                            if ![a.left_tool, a.right_tool, a.bottom_tool].contains(&Some(term)) {
                                if let Some(p) = a.panels.get_mut(&term) {
                                    if let Some(t) = p.as_any().downcast_mut::<terminal::Terminal>() {
                                        t.hidden_tick();
                                    }
                                }
                            }
                            a.caret_on != caret_was_on || saved
                        }).unwrap_or(false);
                        if idle || !changed {
                            return LRESULT(0);
                        }
                    }
                    TIMER_HIGHLIGHT => {
                        let _ = KillTimer(Some(hwnd), TIMER_HIGHLIGHT);
                        with_app(|a| a.rehighlight());
                    }
                    hover::TIMER_HOVER => {
                        let _ = KillTimer(Some(hwnd), hover::TIMER_HOVER);
                        with_app(|a| a.hover_fire());
                    }
                    usages::TIMER_USAGES => {
                        let _ = KillTimer(Some(hwnd), usages::TIMER_USAGES);
                        with_app(|a| a.usages_fire());
                        return LRESULT(0);
                    }
                    intentions::TIMER_BULB => {
                        let _ = KillTimer(Some(hwnd), intentions::TIMER_BULB);
                        with_app(|a| a.bulb_fire());
                    }
                    debug_view::TIMER_TIP => {
                        let _ = KillTimer(Some(hwnd), debug_view::TIMER_TIP);
                    }
                    _ => {}
                }
                invalidate(hwnd);
                LRESULT(0)
            }
            WM_RUN_OUTPUT | WM_FILES_INDEXED => {
                if msg == WM_RUN_OUTPUT {
                    with_app(|a| {
                        a.poll_ide();
                        a.poll_disk();
                        fs_watch::poll(a);
                        a.poll_catalog();a.poll_panels();refactor::poll(a);
                        settings::marketplace::events(a);
                        update::poll(a);
                        debugtools::poll(a);
                        a.poll_servers();
                    });
                    if with_app(update::poll_download).unwrap_or(false) {
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(1), LPARAM(0));
                    }
                }
                if msg == WM_FILES_INDEXED {
                    with_app(|a| {
                        a.files_ready = true;
                        a.filter_popup();
                    });
                }
                invalidate(hwnd);
                LRESULT(0)
            }
            WM_ACTIVATE => {
                let active = (wp.0 & 0xffff) != 0;
                with_app(|a| {
                    a.active_window = active;
                    if active {
                        a.check_external_files();
                        // The watcher covers the project; its repository may be a folder above.
                        if a.vcs_root.as_ref().zip(a.project.as_ref()).is_some_and(|(r, p)| !r.starts_with(p)) { vcs::commit::files_changed(a); }
                    }
                    // IDEA saves when the frame loses focus.
                    if !active && crate::state::options().files.auto_save {
                        a.save_all();
                    }
                });
                invalidate(hwnd);
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_COPYDATA => {
                // A second launch (see single.rs) hands its file arguments to this window.
                let Some(paths) = single::received(lp) else { return DefWindowProcW(hwnd, msg, wp, lp) };
                // Open after returning, so the sender isn't blocked on project loading.
                let _ = PostMessageW(Some(hwnd), WM_OPEN_PATHS, WPARAM(0), LPARAM(Box::into_raw(Box::new(paths)) as isize));
                LRESULT(1)
            }
            WM_OPEN_PATHS => {
                let paths = *Box::from_raw(lp.0 as *mut Vec<PathBuf>);
                open_paths(hwnd, paths);
                LRESULT(0)
            }
            WM_DROPFILES => {
                let drop = HDROP(wp.0 as _);
                let n = DragQueryFileW(drop, u32::MAX, None);
                let mut paths = Vec::new();
                for i in 0..n {
                    let mut buf = [0u16; 1024];
                    let len = DragQueryFileW(drop, i, Some(&mut buf));
                    paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])));
                }
                let mut at = POINT::default();
                let inside = DragQueryPoint(drop, &mut at).as_bool();
                DragFinish(drop);
                // Over the Project view files are copied into the folder under the pointer.
                if inside && with_app(|a| { let s = a.gfx.dpi / 96.0; a.drop_on_tree(&paths, at.x as f32 / s, at.y as f32 / s) }) == Some(true) {
                    invalidate(hwnd);
                    return LRESULT(0);
                }
                open_paths(hwnd, paths);
                LRESULT(0)
            }
            WM_CLOSE => {
                // wp == 1: closing for an update, never ask.
                if wp.0 == 0 && crate::state::get("exit.confirm").as_deref() == Some("1") {
                    let r = MessageBoxW(Some(hwnd), &windows::core::HSTRING::from("Are you sure you want to exit Osiris?"), &windows::core::HSTRING::from("Confirm Exit"), MB_YESNO | MB_ICONQUESTION);
                    if r != IDYES {
                        return LRESULT(0);
                    }
                }
                if wp.0 == 0 && let Some(q) = agents::running_question() {
                    let r = MessageBoxW(Some(hwnd), &windows::core::HSTRING::from(q), &windows::core::HSTRING::from("Agent Tasks Are Running"), MB_YESNO | MB_ICONQUESTION);
                    if r != IDYES {
                        return LRESULT(0);
                    }
                }
                if with_app(|a| a.save_before_leaving()) != Some(true) {
                    return LRESULT(0);
                }
                if wp.0 == 1 && with_app(update::launch_after_save) != Some(true) {
                    return LRESULT(0);
                }
                with_app(|a| {
                    crate::state::set("right_w", &format!("{}", a.right_w as i32));
                    a.stop_debug_sessions();
                    a.ide.dap = None;
                    a.stop_runs();
                    a.terminal.stop();
                    local_history::finish();
                    let mut wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                    if GetWindowPlacement(hwnd, &mut wp).is_ok() {
                        let r = wp.rcNormalPosition;
                        crate::state::set("window", &format!("{} {} {} {}", r.left, r.top, r.right - r.left, r.bottom - r.top));
                        crate::state::set("maximized", if IsZoomed(hwnd).as_bool() { "1" } else { "0" });
                    }
                });
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                // Agent CLIs (and their MCP servers) end with the window.
                agents::hub::shutdown();
                #[cfg(windows)]
                PostQuitMessage(0);
                #[cfg(target_os = "macos")]
                if workspaces::remove(hwnd) {
                    update::discard_staged();
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

#[test]
fn workbench_interactions(){
    let dir=tempfile::tempdir().unwrap();
    let p=dir.path().join("one.txt");
    let q=dir.path().join("two.txt");
    std::fs::write(&p,"class Alpha:\n    def hello():\n        pass\n").unwrap();
    std::fs::write(&q,"struct Beta;\n").unwrap();
    unsafe{
        let _=CoInitializeEx(None,COINIT_APARTMENTTHREADED);
        let h=CreateWindowExW(WINDOW_EX_STYLE::default(),w!("STATIC"),w!("workbench"),WS_POPUP,0,0,1440,900,None,None,None,None).unwrap();
        for dark in [false,true]{
            let mut a=App::new(h,gfx::Gfx::new(h,96.).unwrap(),dark);
            a.width=1440.;a.height=900.;a.left_tool=None;a.bottom_tool=None;
            a.open_file(&p);a.open_file(&q);
            for down in [false,true]{
                a.split_editor(down);a.paint();
                let other=a.hit_rect(Hit::OtherPane(1-a.active));
                assert!(other.w>200. && other.h>100.);
                let old=a.active;
                a.on_mouse_down(other.x+80.,other.y+12.);
                a.on_mouse_up(other.x+80.,other.y+12.);
                assert_ne!(a.active,old);
                a.paint();assert_eq!(a.editor_rect.x,other.x);assert_eq!(a.editor_rect.y,other.y);
                a.split=None;
            }
            a.paint();
            let r=a.hit_rect(Hit::Tab(0));let s=a.hit_rect(Hit::Tab(1));
            a.on_mouse_down(r.x+12.,r.y+12.);a.on_mouse_up(s.x+12.,s.y+12.);
            assert_eq!(a.docs[1].doc.path.as_ref(),Some(&p));
            a.open_popup();
            for (i,query) in [(4,"Save All"),(1,"Beta"),(3,"hello")]{
                a.paint();let tab=a.hit_rect(Hit::SearchTab(i));
                a.on_mouse_down(tab.x+6.,tab.y+8.);a.on_mouse_up(tab.x+6.,tab.y+8.);
                let popup=a.popup.as_mut().unwrap();assert_eq!(popup.tab,i);
                popup.query=query.into();a.filter_popup();a.paint();
                assert!(!a.popup.as_ref().unwrap().results.is_empty(),"{query}");
            }
            a.accept_popup();assert_eq!(a.doc().unwrap().doc.line_col(a.doc().unwrap().doc.caret).0,1);
            let third=dir.path().join("other.py");
            std::fs::write(&third,"class OtherFileSymbol: pass").unwrap();
            a.files.lock().push(third.clone());a.files_ready=true;
            a.open_popup();let popup=a.popup.as_mut().unwrap();popup.tab=1;popup.query="OtherFileSymbol".into();a.filter_popup();
            for _ in 0..100{a.poll_catalog();if a.popup.as_ref().unwrap().symbols.is_none(){break}std::thread::sleep(std::time::Duration::from_millis(10))}
            a.accept_popup();assert_eq!(a.doc().unwrap().doc.path.as_ref(),Some(&third));
            a.close_tab(a.active);
            std::fs::write(&third,"class Changed: pass").unwrap();
            a.open_file(&third);assert_eq!(a.doc().unwrap().doc.rope,"class Changed: pass");
            a.split_editor(false);a.paint();
            a.split_editor(true);a.paint();
            let panes:Vec<_>=a.hits.iter().filter_map(|(r,h)|matches!(h,Hit::OtherPane(_)).then_some(*r)).collect();
            assert_eq!(panes.len(),2);
            assert!(panes.iter().any(|r|r.y>a.editor_rect.y));
            assert!(panes.iter().any(|r|r.x>a.editor_rect.x));
            a.split=None;
            if let Some(py)=std::env::var_os("OSIRIS_TEST_PYTHON"){
                let py=std::path::PathBuf::from(py);
                for name in ["one.py","two.py"]{
                    let path=dir.path().join(name);
                    std::fs::write(&path,"answer=41\nanswer+=1\nprint(answer)\n").unwrap();
                    let d=crate::model::dap::Dap::start_python(&py,&path,&[],dir.path(),std::collections::BTreeMap::from([(path.clone(),std::collections::BTreeSet::from([1]))]),std::sync::Arc::new(||{})).unwrap();
                    a.install_debug(d);
                }
                for _ in 0..500{
                    a.poll_ide();
                    if a.ide.exec_line.is_some()&&a.ide.background[0].1.is_some(){break}
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                assert!(a.ide.exec_line.as_ref().unwrap().0.ends_with("two.py"));
                a.switch_debug(0);assert!(a.ide.exec_line.as_ref().unwrap().0.ends_with("one.py"));
                a.ide.dap.take().unwrap().stop();a.ide.background.clear();
            }
            let start=|runner:&crate::model::run::Runner,name:&str,sleep:&str|{
                runner.start(name.into(),"python".into(),vec!["-c".into(),format!("import time; print('{name}',flush=True); time.sleep({sleep})")],dir.path(),std::sync::Arc::new(||{}));
            };
            start(&a.runner,"first","8");a.archive_run();
            assert!(a.sessions[0].is_running());assert!(!a.runner.is_running());
            start(&a.runner,"second","0.3");
            assert!(a.sessions[0].is_running()&&a.runner.is_running());
            for _ in 0..300{if !a.runner.is_running(){break}std::thread::sleep(std::time::Duration::from_millis(10));}
            a.sessions[0].stop();
            assert!(a.runner.console.lock().lines.iter().any(|(_,s)|s=="second"));
            assert!(!a.runner.console.lock().lines.iter().any(|(_,s)|s=="first"));
        }
        let _=DestroyWindow(h);
    }
}

#[test]
fn native_tool_frames() {
    use tools::{Anchor, Tool};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris render test"), WS_POPUP,
            0,0,1440,900,None,None,None,None).unwrap();
        for dark in [false,true] {
            let mut a=App::new(h,gfx::Gfx::new(h,96.).unwrap(),dark);
            a.width=1440.;a.height=900.;a.gfx.resize(1440,900);
            a.project=None;
            a.left_tool=None;a.right_tool=None;a.bottom_tool=None;
            a.paint();
            for id in 0..=3 {assert!(a.hit_rect(Hit::StartPage(id)).w>0.,"welcome {id}");}
            a.project=Some(std::env::temp_dir());
            panels::check_dialogs(&mut a);
            a.notice("Build", "Test", 0, vec![]);
            assert_eq!(a.unread_notices(), 1);
            a.with_panel(Tool::Notifications, |p,a| p.opened(a)).unwrap();
            assert_eq!(a.unread_notices(), 0);
            a.with_panel(Tool::Notifications, |p,a| p.action(a,1)).unwrap();
            assert!(a.notices.is_empty());
            a.balloon = None;
            for (w,h) in [(1440,900),(900,640)] {
                a.width=w as f32;
                a.height=h as f32;
                a.gfx.resize(w,h);
                a.open_config_chooser(runchooser::Mode::Select);
                a.paint();
                let rect = a.hit_rect(Hit::DialogArea);
                assert!(rect.w > 0.);
                a.on_mouse_down(rect.x+2., rect.y+2.);
                a.on_mouse_up(rect.x+2., rect.y+2.);
                assert!(a.dialog.is_some());
                a.on_mouse_down(4., 200.);
                a.on_mouse_up(4., 200.);
                assert!(a.dialog.is_none());
                a.open_dialog(Box::new(runconfigs::RunConfigsDialog::new(&a)));
                a.paint();
                let add = a.hit_rect(Hit::Dialog(3));
                assert!(add.w > 0.);
                a.on_mouse_down(add.x+5., add.y+5.);
                a.on_mouse_up(add.x+5., add.y+5.);
                a.paint();
                assert!(a.hit_rect(Hit::Dialog(typepicker::H_SEARCH)).w > 0.);
                // The first outside click closes the type popup, a second one leaves the modal dialog open.
                for _ in 0..2 {
                    a.on_mouse_down(4., 200.);
                    a.on_mouse_up(4., 200.);
                    assert!(a.dialog.is_some());
                    a.paint();
                    assert_eq!(a.hit_rect(Hit::Dialog(typepicker::H_SEARCH)).w, 0.);
                }
                a.close_dialog();
                a.paint();
                for t in Tool::ALL {
                    assert!(!a.stripe_context_menu(t).is_empty());
                    a.left_tool=None;
                    a.right_tool=None;
                    a.bottom_tool=None;
                    match t.anchor(){
                        Anchor::Left=>a.left_tool=Some(t),
                        Anchor::Right=>a.right_tool=Some(t),
                        Anchor::Bottom=>a.bottom_tool=Some(t),
                    }
                    a.hits.clear();
                    a.paint();
                    let r=a.hit_rect(if matches!(t, Tool::Commit | Tool::Terminal) { Hit::Panel(t, 1) } else { Hit::PanelHeader(t) });
                    assert!(r.w>0. && r.h>0. && r.x>=0. && r.r()<=a.width && r.b()<=a.height,"{} {w}",t.title());
                    assert!(a.hits.iter().all(|(r,_)|[r.x,r.y,r.w,r.h].iter().all(|x|x.is_finite())),"{}",t.title());
                }
            }
        }
        let mut a=App::new(h,gfx::Gfx::new(h,96.).unwrap(),true);
        let root=std::env::temp_dir().join(format!("osiris-build-test-{}",std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("Cargo.toml"),"[workspace]\n[package]\nname='test_build'\nversion='0.1.0'\nedition='2021'\n[[bin]]\nname='test_build'\npath='main.rs'").unwrap();
        std::fs::write(root.join("main.rs"),"fn main() {\n let x: u32 = true;\n}\n").unwrap();
        a.project=Some(root.clone());
        a.bottom_tool=Some(Tool::Build);
        a.with_panel(Tool::Build,|p,a|{p.opened(a);p.action(a,1)}).unwrap();
        let msg=Hit::Panel(Tool::Build,3000);
        for _ in 0..300 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            a.with_panel(Tool::Build,|p,a|p.poll(a));
            a.paint();
            if a.hit_rect(msg).w>0. {break}
        }
        assert!(a.hit_rect(msg).w>0.,"compiler diagnostic missing");
        a.with_panel(Tool::Build,|p,a|p.click(a,3000,0.,0.,2));
        let doc=&a.doc().expect("double click opens source").doc;
        assert_eq!(doc.path.as_ref(),Some(&root.join("main.rs")));
        assert_eq!(doc.rope.char_to_line(doc.caret),1);
        drop(a);
        for _ in 0..100 {
            if std::fs::remove_dir_all(&root).is_ok(){break}
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(!root.exists());
        DestroyWindow(h).unwrap();
        windows::Win32::System::Com::CoUninitialize();
    }
    terminal_header_flow();
}

/// The Terminal header as in OpenIDEA: tabs, New Tab (+), New Predefined Session (˅),
/// Options (⋮); closing the last tab hides the tool window.
#[cfg(test)]
fn terminal_header_flow() {
    use tools::Tool;
    const T: Tool = Tool::Terminal;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris terminal test"), WS_POPUP,
            0,0,1440,900,None,None,None,None).unwrap();
        let mut a = App::new(h, gfx::Gfx::new(h, 96.).unwrap(), true);
        a.width = 1440.;
        a.height = 900.;
        a.project = Some(std::env::temp_dir());
        let click = |a: &mut App, hit: Hit| {
            a.hits.clear();
            a.paint();
            let r = a.hit_rect(hit);
            assert!(r.w > 0., "{hit:?} not painted");
            a.on_mouse_down(r.x + r.w / 2., r.y + r.h / 2.);
            a.on_mouse_up(r.x + r.w / 2., r.y + r.h / 2.);
        };
        let shown = |a: &mut App, hit: Hit| {
            a.hits.clear();
            a.paint();
            a.hit_rect(hit).w > 0.
        };
        a.show_tool(T);
        assert!(shown(&mut a, Hit::Panel(T, 100)), "first tab");
        assert!(!shown(&mut a, Hit::Panel(T, 101)));
        // ˅ lists the installed shells and Settings.
        click(&mut a, Hit::Panel(T, 4));
        let labels: Vec<String> = a.menu.as_ref().expect("shell menu").items.iter().map(|i| i.label.clone()).collect();
        #[cfg(windows)]
        assert!(labels.iter().any(|l| l.eq_ignore_ascii_case("powershell") || l.eq_ignore_ascii_case("cmd")), "{labels:?}");
        #[cfg(target_os = "macos")]
        assert!(labels.iter().any(|l| matches!(l.as_str(), "zsh" | "bash" | "sh")), "{labels:?}");
        assert_eq!(labels.last().map(String::as_str), Some("Settings"));
        a.menu = None;
        // ⋮ options.
        click(&mut a, Hit::PanelAction(T, 5));
        let labels: Vec<String> = a.menu.as_ref().expect("options menu").items.iter().map(|i| i.label.clone()).collect();
        assert_eq!(labels[0], "New Tab");
        a.menu = None;
        // + adds "Local (2)", × closes it.
        click(&mut a, Hit::Panel(T, 1));
        assert!(shown(&mut a, Hit::Panel(T, 101)), "second tab");
        assert!(shown(&mut a, Hit::Panel(T, 201)), "close button on the selected tab");
        click(&mut a, Hit::Panel(T, 201));
        assert!(!shown(&mut a, Hit::Panel(T, 101)));
        assert_eq!(a.bottom_tool, Some(T));
        click(&mut a, Hit::Panel(T, 200));
        assert_eq!(a.bottom_tool, None, "closing the last tab hides the Terminal");
        let _ = DestroyWindow(h);
    }
}

#[test]
#[ignore = "isolated Win32 process with an empty agent store"]
fn agents_window_flow() {
    let tmp=tempfile::tempdir().unwrap();
    unsafe {
        std::env::set_var("OSIRIS_AGENT_DATA",tmp.path());
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris agents test"), WS_POPUP,
            0,0,1440,900,None,None,None,None).unwrap();
        let mut a = App::new(h, gfx::Gfx::new(h, 96.).unwrap(), true);
        a.width=1440.; a.height=900.; a.project=Some(tmp.path().to_path_buf());
        agents::new_task(&mut a);
        a.paint();
        assert!(a.agent_page().is_some());
        let hub=agents::hub::existing().unwrap();
        for _ in 0..200 {
            if !hub.store.lock().providers.is_empty(){break}
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        for id in ["claude","codex","gemini","grok"]{
            let store=hub.store.lock();
            let p=store.provider(id).expect(id);
            eprintln!("{id} installed={}",p.installed);
        }
        // The management pages paint with an empty store, and their tabs have titles.
        for (page, title) in [("agent-manager","Agent Tasks"),("swarm-board","Swarm Board"),("automations","Automations")]{
            agents::open_page(&mut a, page.into());
            a.hits.clear();a.paint();
            assert_eq!(a.agent_page().as_deref(),Some(page));
            assert_eq!(agents::tab_title(&a,page),title);
            assert!(a.hits.iter().any(|(_,hit)|matches!(hit,Hit::Panel(tools::Tool::Agents,i) if *i>=10_000)),"{page} has buttons");
        }
        for page in ["Coding Agents","MCP Servers"]{
            a.open_dialog(Box::new(settings::SettingsDialog::new(Some(page.into()),a.project.clone())));
            a.hits.clear();a.paint();
            assert!(a.hits.iter().any(|(_,hit)|matches!(hit,Hit::Dialog(i) if *i>=agents::settings::BASE)),"{page}");
            a.dialog=None;
        }
        agents::hub::shutdown();
        drop(a);
        let _=DestroyWindow(h);
    }
}

/// Off-screen PNGs of the agent management pages with real tasks of a fake ACP agent:
/// `OSIRIS_SNAPSHOT_DIR=<dir> python app/tools/hidden_tests.py <test exe> agent_page_snapshots --ignored`
#[test]
#[ignore = "writes PNGs; starts Python agent processes"]
fn agent_page_snapshots() {
    let out = std::path::PathBuf::from(std::env::var_os("OSIRIS_SNAPSHOT_DIR").expect("OSIRIS_SNAPSHOT_DIR"));
    std::fs::create_dir_all(&out).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hrm");
    std::fs::create_dir_all(dir.join(".data/agents/custom")).unwrap();
    unsafe {
        std::env::set_var("OSIRIS_AGENT_DATA", dir.join(".data"));
        std::env::set_var("USERPROFILE", dir.join(".data/home"));
    }
    std::fs::write(dir.join(".data/agents/custom/local-test.toml"), "name='Local Test'\ncommand='python'\nargs=['-u','fixture.py']\n").unwrap();
    std::fs::write(dir.join("fixture.py"), include_str!("agents/fixture.py")).unwrap();
    std::fs::write(dir.join("notes.txt"), "the secret word is mango\n").unwrap();
    std::fs::write(dir.join(".gitignore"), ".data/\n").unwrap();
    for args in [vec!["init", "-q", "-b", "main"], vec!["add", "."], vec!["-c", "user.name=T", "-c", "user.email=t@e.org", "commit", "-qm", "init"]] {
        assert!(std::process::Command::new("git").current_dir(&dir).args(args).status().unwrap().success());
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris agent snapshots"), WS_POPUP,
            0,0,1440,900,None,None,None,None).unwrap();
        let mut a = App::new(h, gfx::Gfx::new(h, 96.).unwrap(), true);
        a.width = 1440.;
        a.height = 900.;
        a.project = Some(dir.clone());
        a.branch = Some("main".into());
        agents::new_task(&mut a);
        a.paint();
        agents::verify_paste(&mut a,&out);
        let hub = agents::hub::existing().unwrap();
        let t0 = std::time::Instant::now();
        while hub.store.lock().provider("local-test").is_none() && t0.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let start = |key: u64, text: &str, iso: ide_agent::Isolation, swarm: bool| {
            hub.start(key, ide_agent::NewAgentTask {
                prompt: ide_agent::AgentPrompt { text: text.into(), ..Default::default() },
                provider: "local-test".into(), isolation: iso, swarm, ..Default::default()
            });
            let t = std::time::Instant::now();
            loop {
                if let Some(r) = hub.store.lock().started.remove(&key) { break r.unwrap(); }
                assert!(t.elapsed().as_secs() < 60);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        };
        let first = start(1, "Thêm trường ghi chú vào phiếu lương", ide_agent::Isolation::Worktree, false);
        start(2, "Read notes.txt and summarise", ide_agent::Isolation::Local, false);
        start(3, "Split the payroll module review between members", ide_agent::Isolation::Local, true);
        std::thread::sleep(std::time::Duration::from_secs(3));
        let mut auto = agents::automations::blank(&dir, "local-test");
        auto.name = "Review commits every weekday".into();
        auto.prompt.text = "Review yesterday's commits".into();
        auto.trigger = ide_agent::AutomationTrigger::Weekdays { hour: 8, minute: 30, time_zone: "local".into() };
        hub.autos.upsert(auto).unwrap();
        if let Some(s) = hub.mgr.swarms().first() {
            let _ = hub.mgr.swarm_user_post(&s.id, "Ưu tiên module HR trước nhé");
        }
        for (page, name) in [("agent-manager", "agent-tasks"), ("swarm-board", "swarm-board"), ("automations", "automations")] {
            agents::open_page(&mut a, page.into());
            a.paint();
            a.paint();
            a.snapshot(&out.join(format!("{name}.png"))).unwrap();
        }
        agents::open_page(&mut a, format!("agent:{first}"));
        a.paint();
        a.paint();
        a.snapshot(&out.join("agent-session.png")).unwrap();
        agents::new_automation_dialog(&mut a);
        a.paint();
        a.snapshot(&out.join("automation-dialog.png")).unwrap();
        a.dialog = None;
        hub.mgr.shutdown();
        agents::hub::shutdown();
        drop(a);
        let _ = DestroyWindow(h);
    }
}

/// Parity with OpenIDEA's look: bundled faces, the five built-in themes, the Run tool window
/// toolbar and Up / Down the Stack Trace, and the Odoo manifest's file icon.
#[test]
fn openidea_look_parity() {
    use tools::Tool;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris parity test"), WS_POPUP,
            0,0,1440,900,None,None,None,None).unwrap();
        let mut a = App::new(h, gfx::Gfx::new(h, 96.).unwrap(), true);
        a.width = 1440.;
        a.height = 900.;
        a.gfx.resize(1440, 900);
        // Inter and JetBrains Mono come with the app even when Windows lacks them.
        assert!(a.gfx.has_family("Inter"), "bundled Inter");
        assert!(a.gfx.has_family("JetBrains Mono"), "bundled JetBrains Mono");
        a.gfx.set_code_font("JetBrains Mono", 13.0, 22.0 / 13.0);
        assert!((a.gfx.char_w - 7.8).abs() < 0.05, "JetBrains Mono advance at 13px, got {}", a.gfx.char_w);
        // __manifest__.py is a Python file, as in OpenIDEA.
        assert!(std::ptr::eq(crate::icons::for_file("__manifest__.py").light, crate::icons::for_file("models.py").light));
        // Theme menu: the five built-in themes, then Appearance….
        let menu = a.settings_menu();
        let theme = menu.iter().find(|i| i.label == "Theme").expect("Theme submenu");
        let labels: Vec<&str> = theme.children.iter().filter(|i| !i.separator).map(|i| i.label.as_str()).collect();
        assert_eq!(labels, ["Islands Light", "Islands Dark", "High Contrast", "Solarized Light", "Solarized Dark", "Appearance…"]);
        let mut seen = Vec::new();
        for (id, _) in crate::theme::Theme::BUILTIN {
            a.set_theme(id);
            assert_eq!(a.theme.dark, matches!(id, "dark" | "dark-hc" | "solarized-dark"), "{id}");
            assert!(!seen.contains(&a.theme.island), "{id} has its own background");
            seen.push(a.theme.island);
            a.hits.clear();
            a.paint();
        }
        a.set_theme("dark");
        // Run tool window: OpenIDEA's toolbar, and Up / Down the Stack Trace over file:line links.
        let dir = std::env::temp_dir().join(format!("osiris-parity-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("runner.py");
        std::fs::write(&file, "a\nb\nc\nd\n").unwrap();
        a.project = Some(dir.clone());
        {
            let mut c = a.runner.console.lock();
            c.title = "hrm".into();
            c.push(crate::model::run::Stream::Err, "Traceback (most recent call last):".into());
            c.push(crate::model::run::Stream::Err, format!("  File \"{}\", line 2, in run", file.display()));
            c.push(crate::model::run::Stream::Err, "    self.wait()".into());
            c.push(crate::model::run::Stream::Err, format!("  File \"{}\", line 4, in wait", file.display()));
        }
        a.show_tool(Tool::Run);
        a.hits.clear();
        a.paint();
        for hit in [Hit::BottomRerun, Hit::RunDebug, Hit::RunStep(false), Hit::RunStep(true), Hit::RunFollow, Hit::ClearRun, Hit::RunMore, Hit::RunTab(0), Hit::CloseRun(0), Hit::RunBar(0), Hit::RunBar(1), Hit::RunBar(2)] {
            assert!(a.hit_rect(hit).w > 0., "{hit:?}");
        }
        let tab = a.hit_rect(Hit::RunTab(0));
        assert_eq!(tab.h, 22., "Islands tab height");
        a.console_step_link(true);
        assert_eq!(a.console_sel.map(|s| s.anchor.0), Some(1), "first trace line");
        a.console_step_link(true);
        assert_eq!(a.console_sel.map(|s| s.anchor.0), Some(3), "next trace line");
        a.console_step_link(false);
        assert_eq!(a.console_sel.map(|s| s.anchor.0), Some(1), "back up");
        let r = a.hit_rect(Hit::RunFollow);
        let follow = a.console_follow;
        a.on_mouse_down(r.x + 5., r.y + 5.);
        a.on_mouse_up(r.x + 5., r.y + 5.);
        assert_ne!(a.console_follow, follow, "Scroll to End toggles");
        a.hits.clear();
        a.paint();
        let r = a.hit_rect(Hit::RunMore);
        a.on_mouse_down(r.x + 5., r.y + 5.);
        a.on_mouse_up(r.x + 5., r.y + 5.);
        assert_eq!(a.menu.as_ref().map(|m| m.items[0].label.clone()).as_deref(), Some("Edit Configurations…"));
        a.menu = None;
        // Title bar: Run, Debug and More Actions while idle.
        a.hits.clear();
        a.paint();
        assert!(a.hit_rect(Hit::RunWidgetMore).w > 0.);
        let _ = DestroyWindow(h);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn dialog_move_and_resize() {
    use paint::{FRAME_B, FRAME_L, FRAME_MOVE, FRAME_R, FRAME_T, frame_dragged};
    let r0 = gfx::R::new(100., 100., 800., 600.);
    // Pure geometry: move stays inside the window, edges respect the minimum size.
    assert_eq!(frame_dragged(r0, FRAME_MOVE, -500., 50., 1440., 900., (620., 400.)), gfx::R::new(0., 150., 800., 600.));
    assert_eq!(frame_dragged(r0, FRAME_L, 600., 0., 1440., 900., (620., 400.)), gfx::R::new(280., 100., 620., 600.));
    assert_eq!(frame_dragged(r0, FRAME_L | FRAME_T, -300., -300., 1440., 900., (620., 400.)), gfx::R::new(0., 0., 900., 700.));
    assert_eq!(frame_dragged(r0, FRAME_R | FRAME_B, 900., 900., 1440., 900., (620., 400.)), gfx::R::new(100., 100., 1340., 800.));
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris dialog frame test"), WS_POPUP,
            0,0,1440,900,None,None,None,None).unwrap();
        let mut a = App::new(h, gfx::Gfx::new(h, 96.).unwrap(), true);
        a.width = 1440.;
        a.height = 900.;
        a.gfx.resize(1440, 900);
        a.open_dialog(Box::new(settings::SettingsDialog::new(Some("Appearance".into()), None)));
        a.paint();
        let r = a.hit_rect(Hit::DialogArea);
        assert_eq!((r.w, r.h), (980., 720.));
        // Drag the title bar: the whole dialog follows the mouse.
        let (tx, ty) = (r.x + 200., r.y + 15.);
        assert_eq!(a.hit_at(tx, ty), Some(Hit::DialogFrame(FRAME_MOVE)));
        a.on_mouse_down(tx, ty);
        a.on_mouse_move(tx - 60., ty + 40.);
        a.on_mouse_up(tx - 60., ty + 40.);
        a.paint();
        let m = a.hit_rect(Hit::DialogArea);
        assert_eq!((m.x, m.y, m.w, m.h), (r.x - 60., r.y + 40., r.w, r.h));
        assert!(a.dialog.is_some(), "dragging must not close the dialog");
        // Every edge and corner resizes; the opposite edge stays put.
        for (edges, px, py, dx, dy) in [
            (FRAME_R, m.r(), m.y + m.h / 2., 50., 0.),
            (FRAME_B, m.x + m.w / 2., m.b(), 0., -60.),
            (FRAME_L, m.x, m.y + m.h / 2., 30., 0.),
            (FRAME_T, m.x + m.w / 2., m.y, 0., 20.),
            (FRAME_L | FRAME_T, m.x, m.y, -10., -10.),
            (FRAME_R | FRAME_B, m.r(), m.b(), 15., 15.),
            (FRAME_L | FRAME_B, m.x, m.b(), 5., 5.),
            (FRAME_R | FRAME_T, m.r(), m.y, 5., 5.),
        ] {
            a.dialog_rect = Some(m);
            a.paint();
            assert_eq!(a.hit_at(px, py), Some(Hit::DialogFrame(edges)), "grip {edges}");
            a.on_mouse_down(px, py);
            a.on_mouse_move(px + dx, py + dy);
            a.on_mouse_up(px + dx, py + dy);
            a.paint();
            let n = a.hit_rect(Hit::DialogArea);
            assert_eq!(n, frame_dragged(m, edges, dx, dy, 1440., 900., (620., 400.)), "edges {edges}");
            assert!(a.dialog.is_some());
        }
        // Shrinking stops at the minimum size and the page still lays out (OK/Cancel visible).
        a.dialog_rect = Some(m);
        a.paint();
        a.on_mouse_down(m.r(), m.b());
        a.on_mouse_move(m.r() - 2000., m.b() - 2000.);
        a.on_mouse_up(m.r() - 2000., m.b() - 2000.);
        a.paint();
        let s = a.hit_rect(Hit::DialogArea);
        assert_eq!((s.x, s.y, s.w, s.h), (m.x, m.y, 620., 400.));
        assert!(a.hit_rect(Hit::DialogClose).w > 0.);
        // A newly opened dialog is centred again at its preferred size.
        a.close_dialog();
        a.open_dialog(Box::new(settings::SettingsDialog::new(None, None)));
        a.paint();
        assert_eq!(a.hit_rect(Hit::DialogArea), r);
        let _ = DestroyWindow(h);
    }
}

/// Off-screen PNGs of key screens for side-by-side comparison with OpenIDEA.
/// `OSIRIS_SNAPSHOT_DIR=<dir> cargo test -p osiris ui_snapshots -- --ignored`; never reads the screen.
#[test]
#[ignore = "writes PNGs to OSIRIS_SNAPSHOT_DIR"]
fn ui_snapshots() {
    let out = std::path::PathBuf::from(std::env::var_os("OSIRIS_SNAPSHOT_DIR").expect("OSIRIS_SNAPSHOT_DIR"));
    std::fs::create_dir_all(&out).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bom.py");
    std::fs::write(&file, "# -*- coding: utf-8 -*-\nfrom odoo import fields, models\n\n\nclass MrpBom(models.Model):\n    _inherit = 'mrp.bom'\n\n    note = fields.Text(string='Ghi chú')\n").unwrap();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris snapshots"), WS_POPUP,
            0,0,1440,900,None,None,None,None).unwrap();
        let mut a = App::new(h, gfx::Gfx::new(h, 96.).unwrap(), true);
        a.width = 1440.;
        a.height = 900.;
        a.open_file(&file);
        a.paint();
        a.snapshot(&out.join("editor.png")).unwrap();
        let xml = dir.path().join("corn_job.xml");
        std::fs::write(&xml, "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<odoo>\n    <data noupdate=\"0\">\n        <!-- Leave -->\n        <record id=\"cron_update_employee_leave\" model=\"ir.cron\">\n            <field name=\"name\">C\u{1ead}p nh\u{1ead}t ph\u{e9}p nh\u{e2}n vi\u{ea}n</field>\n            <field name=\"model_id\" ref=\"hr.model_hr_employee\"/>\n            <field name=\"interval_number\">1</field>\n            <field name=\"numbercall\">-1</field>\n            <field name=\"doall\" eval=\"False\"/>\n        </record>\n    </data>\n</odoo>\n").unwrap();
        a.open_file(&xml);
        a.paint();
        a.snapshot(&out.join("editor-xml.png")).unwrap();
        a.project=Some(dir.path().to_path_buf());
        let projects=a.project_menu();
        assert_eq!(projects[2].label,"Clone Repository…");
        a.open_menu(projects,80.,40.);
        a.paint();
        a.snapshot(&out.join("project-popup.png")).unwrap();
        assert!(a.menu.as_mut().unwrap().project_search(Some('C')));
        for ch in "lone Repository".chars(){assert!(a.menu.as_mut().unwrap().project_search(Some(ch)));}
        assert!(matches!(a.menu.as_ref().unwrap().items[0].action,menu::Action::Cmd("vcs.clone")));
        a.menu=None;
        for page in ["Appearance", "Font", "Keymap", "General"] {
            a.open_dialog(Box::new(settings::SettingsDialog::new(Some(page.into()), None)));
            a.paint();
            a.snapshot(&out.join(format!("settings-{}.png", page.to_lowercase()))).unwrap();
        }
        a.dialog_rect = Some(gfx::R::new(40., 30., 700., 460.));
        a.paint();
        a.snapshot(&out.join("settings-resized.png")).unwrap();
        a.close_dialog();
        a.open_dialog(Box::new(runconfigs::RunConfigsDialog::new(&a)));
        a.paint();
        a.snapshot(&out.join("run-configurations.png")).unwrap();
        let _ = DestroyWindow(h);
    }
}

/// The project colour tint behind the main toolbar (OpenIDEA `Workbench.module.css` `.framed`).
/// `OSIRIS_SNAPSHOT_DIR=<dir> cargo test -p osiris project_tint_snapshot -- --ignored`.
#[test]
#[ignore = "writes PNGs to OSIRIS_SNAPSHOT_DIR"]
fn project_tint_snapshot() {
    let out = std::path::PathBuf::from(std::env::var_os("OSIRIS_SNAPSHOT_DIR").expect("OSIRIS_SNAPSHOT_DIR"));
    std::fs::create_dir_all(&out).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("odoo17");
    std::fs::create_dir_all(&root).unwrap();
    let file = root.join("bom.py");
    std::fs::write(&file, "from odoo import fields, models\n").unwrap();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris tint"), WS_POPUP,
            0,0,1440,900,None,None,None,None).unwrap();
        let mut a = App::new(h, gfx::Gfx::new(h, 96.).unwrap(), true);
        a.theme = crate::theme::Theme::by_id("dark");
        a.width = 1440.;
        a.height = 900.;
        a.project = Some(root.clone());
        a.branch = Some("tuannv".into());
        a.open_file(&file);
        a.paint();
        a.snapshot(&out.join("project-tint-dark.png")).unwrap();
        a.theme = crate::theme::Theme::by_id("light");
        a.paint();
        a.snapshot(&out.join("project-tint-light.png")).unwrap();
        let _ = DestroyWindow(h);
    }
}


#[test]
fn title_menu_navigation() {
    use app::Hit;
    use menu::{Action,MenuItem};
    fn counts(items:&[MenuItem])->(usize,usize){
        let mut n=0;let mut bound=0;
        for it in items {
            if it.separator{continue}
            if it.children.is_empty(){n+=1;bound+=usize::from(it.action!=Action::None);}
            else{let (a,b)=counts(&it.children);n+=a;bound+=b;}
        }
        (n,bound)
    }
    unsafe {
        let _=CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h=CreateWindowExW(WINDOW_EX_STYLE::default(),w!("STATIC"),w!("Menu"),WS_POPUP,
            0,0,1274,797,None,None,None,None).unwrap();
        let mut a=App::new(h,gfx::Gfx::new(h,96.).unwrap(),true);
        let tmp=tempfile::tempdir().unwrap();
        let file=tmp.path().join("example.py");
        std::fs::write(&file,"\u{feff}b\r\na\r\n").unwrap();
        a.project=Some(tmp.path().into());
        let cold=a.main_menu();
        fn active(items:&[MenuItem]){
            for i in items.iter().filter(|i|!i.separator){
                assert!(i.enabled,"disabled without a tab: {}",i.label);
                active(&i.children);
            }
        }
        unresolved(&cold,"No document");
        let (total, bound) = counts(&cold);
        assert_eq!(total,bound,"menu lost bindings with no document");
        fn check_targets(app:&mut App,items:&[MenuItem],file:&std::path::Path){
            for i in items {
                if let Action::ChooseSource(id) = i.action {
                    assert!(app.source_action(id,file).is_some(),"no action after choosing source for {id}");
                }
                check_targets(app,&i.children,file);
            }
        }
        active(&cold[4].children);
        assert!(cold[4].children.iter().any(|i|matches!(&i.action,Action::PathCmd("project.format",p) if p==tmp.path())));
        assert!(a.source_action("code.deleteLine",&tmp.path().join("missing")).is_none());
        check_targets(&mut a,&cold,&file);
        assert_eq!(a.source_action("code.parameterInfo",&file),Some(Action::Cmd("code.parameterInfo")));
        a.width=1274.;a.height=797.;a.gfx.resize(1274,797);
        let opts=crate::state::options();
        for pos in [ide_core::settings::NavigationBarPosition::Top,ide_core::settings::NavigationBarPosition::StatusBar,ide_core::settings::NavigationBarPosition::Hidden]{
            let mut current=(*opts).clone();
            current.appearance.navigation_bar=pos;
            current.appearance.compact_mode=true;
            current.appearance.show_status_bar=true;
            crate::state::install_options(current);
            a.status=None;
            a.paint();
            assert_eq!(a.project_row_height(),20.);
            assert_eq!(a.top_navigation(),pos==ide_core::settings::NavigationBarPosition::Top);
            assert_eq!(a.hits.iter().any(|(_,h)|matches!(h,Hit::StatusCrumb(_))),pos!=ide_core::settings::NavigationBarPosition::Hidden);
        }
        crate::state::install_options((*opts).clone());
        let groups=a.main_menu();
        assert_eq!(groups.iter().map(|g|g.label.as_str()).collect::<Vec<_>>(),
            ["File","Edit","View","Navigate","Code","Refactor","Build","Run","Git","Tools","Window","Help"]);
        let (n,b)=counts(&groups);
        println!("Menu commands available in sample project: {b}/{n}");
        fn unresolved(items:&[MenuItem],group:&str){
            for i in items{
                if i.separator{continue}
                if !i.children.is_empty(){unresolved(&i.children,&format!("{group} > {}",i.label))}
                else if i.action==Action::None{println!("UNBOUND {group} > {}",i.label)} else if !i.enabled {println!("DISABLED {group} > {}",i.label)}
            }
        }
        unresolved(&groups,"Menu");
        assert_eq!(b,n,"unbound main menu actions in sample project");
        fn enabled(items:&[MenuItem],id:&str)->bool{
            items.iter().any(|i|matches!(i.action, Action::Cmd(c) if c==id && i.enabled) || enabled(&i.children,id))
        }
        assert!(!enabled(&groups,"nav.back") && !enabled(&groups,"nav.forward"));
        a.doc_mut().unwrap().doc.caret=0;
        a.nav_mark();
        a.doc_mut().unwrap().doc.caret=2;
        assert!(enabled(&a.main_menu(),"nav.back"));
        a.nav_go(true);
        assert_eq!(a.doc().unwrap().doc.caret,0);
        assert!(enabled(&a.main_menu(),"nav.forward"));
        a.nav_go(false);
        assert_eq!(a.doc().unwrap().doc.caret,2);
        assert!(!enabled(&a.main_menu(),"nav.forward"));
        let second=tmp.path().join("second.py");
        let third=tmp.path().join("third.py");
        for path in [&second,&third] {
            std::fs::write(path,"abcd").unwrap();
            a.open_file(path);
            a.doc_mut().unwrap().doc.caret=3;
        }
        for (back,path,pos) in [(true,&second,3),(true,&file,2),(false,&second,3),(false,&third,3)] {
            assert!(enabled(&a.main_menu(),if back {"nav.back"} else {"nav.forward"}));
            a.nav_go(back);
            let point=a.here().unwrap();
            assert_eq!((&point.path,point.pos),(path,pos));
        }
        assert!(!enabled(&a.main_menu(),"nav.forward"));
        let i=a.docs.iter().position(|d| d.doc.path.as_ref()==Some(&second)).unwrap();
        a.close_tab(i);
        std::fs::remove_file(&second).unwrap();
        a.nav_go(true);
        assert_eq!(a.here().unwrap().path,file);
        assert!(enabled(&a.main_menu(),"nav.forward"));
        let (line,col)=a.doc().unwrap().doc.line_col(a.here().unwrap().pos);
        a.goto(&file,line,col);
        assert!(enabled(&a.main_menu(),"nav.forward"));
        a.nav_go(false);
        assert_eq!(a.here().unwrap().path,third);
        a.doc_mut().unwrap().doc.type_char('x');
        a.nav_go(true);
        assert_eq!(a.here().unwrap().path,file);
        a.nav_go(false);
        assert_eq!(a.doc().unwrap().doc.rope.to_string(),"abcxd");
        assert_eq!(std::fs::read_to_string(&third).unwrap(),"abcd");
        a.doc_mut().unwrap().doc.undo();
        a.nav_go(true);
        a.open_file(&third);
        assert!(!enabled(&a.main_menu(),"nav.forward"));
        a.close_tab(a.active);
        a.nav=Default::default();
        for group in &groups{println!("{} {:?}",group.label,counts(&group.children));}
        a.paint();
        assert_eq!(a.hit_at(19.,20.),Some(Hit::MainMenu));
        a.open_title(0);
        a.paint();
        let file_menu=a.menu.as_ref().unwrap();
        assert_eq!(file_menu.items.first().unwrap().label,"New");
        assert_eq!(file_menu.items.last().unwrap().action,Action::Menu(actions::id::EXIT));
        assert_eq!(file_menu.sel,Some(0));
        assert!(file_menu.rect.y>=38.);
        if let Some(dir)=std::env::var_os("OSIRIS_SNAPSHOT_DIR"){
            a.snapshot(&std::path::PathBuf::from(dir).join("main-menu.png")).unwrap();
        }
        a.on_mouse_move(48.,56.);
        assert!(a.menu.as_ref().unwrap().child.is_some());
        a.menu_key(27);
        assert!(a.menu.as_ref().unwrap().child.is_none());
        for i in 1..groups.len(){
            let r=a.hit_rect(Hit::MenuTitle(i));
            assert!(r.w>0.);
            a.on_mouse_move(r.x+6.,18.);
            a.paint();
            let menu=a.menu.as_ref().unwrap();
            assert_eq!(menu.title,Some(i));
            assert_eq!(menu.items.len(),groups[i].children.len());
            assert!(menu.rect.y>=38.);
        }
        a.menu_key(39);
        assert_eq!(a.menu.as_ref().unwrap().title,Some(0));
        a.width=720.;a.height=460.;a.gfx.resize(720,460);a.paint();
        a.on_wheel(80.,180.,-2400.,false);a.paint();
        let last=groups[0].children.len()-1;
        assert!(a.hit_rect(Hit::MenuItem(0,last as u16)).w>0.);
        a.menu_key(27);assert!(a.menu.is_none());
        a.paint();assert_eq!(a.hit_at(19.,20.),Some(Hit::MainMenu));
        let doc=&mut a.doc_mut().unwrap().doc;
        doc.reorder_lines(false);
        let dst=tmp.path().join("copy.py");
        doc.write_copy(&dst).unwrap();
        assert_eq!(std::fs::read_to_string(&dst).unwrap(),"\u{feff}a\r\nb\r\n");
        doc.undo();
        assert_eq!(doc.rope.to_string(),"b\na\n");
        let old=a.gfx.dpi;
        set_zoom(&mut a,10);assert!((a.gfx.dpi-old*1.1).abs()<0.05);
        set_zoom(&mut a,0);assert!((a.gfx.dpi-old).abs()<0.05);
        macros::run(&mut a,"macro.startRecording",None);
        assert!(a.on_char('q'));
        macros::run(&mut a,"macro.stopRecording",None);
        a.dialog=None;
        let before=a.doc().unwrap().doc.rope.len_chars();
        macros::run(&mut a,"macro.playBack",None);
        assert_eq!(a.doc().unwrap().doc.rope.len_chars(),before+1);
        a.nav_mark();
        let next = tmp.path().join("other-project");
        std::fs::create_dir(&next).unwrap();
        a.open_project(&next);
        assert!(a.docs.is_empty());
        assert!(!a.nav.can(true) && !a.nav.can(false));


        drop(a);
        let _=DestroyWindow(h);
    }
}