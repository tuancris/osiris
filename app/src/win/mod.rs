//! Rust + Win32 front end: one top-level window, custom frame, everything
//! painted with Direct2D. No WebView, no JavaScript, no UI framework.

mod app;
mod gfx;
mod ide;
mod input;
mod paint;
mod sys;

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
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

const TIMER_CARET: usize = 1;
const TIMER_HIGHLIGHT: usize = 2;
const ICO: &[u8] = include_bytes!("../../../assets/osiris.ico");

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

pub fn set_dark_frame(hwnd: HWND, dark: bool) {
    let v: windows::core::BOOL = dark.into();
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &v as *const _ as _, 4);
    }
}

pub fn run(initial: Option<PathBuf>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let big = sys::icon_from_ico(ICO, 32).unwrap_or_default();
        let small = sys::icon_from_ico(ICO, 16).unwrap_or_default();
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
        .expect("CreateWindowExW");
        let dpi = GetDpiForWindow(hwnd) as f32;
        let gfx = gfx::Gfx::new(hwnd, dpi).expect("Direct2D");
        let dark = match crate::state::get("theme").as_deref() {
            Some("dark") => true,
            Some("light") => false,
            _ => false, // Islands Light is the default, as in the original.
        };
        let mut app = App::new(hwnd, gfx, dark);
        set_dark_frame(hwnd, dark);
        // A file opens inside the last project when it belongs to it, else in its folder.
        let last = crate::state::last_project();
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
        APP.with(|a| *a.borrow_mut() = Some(app));
        let m = MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &m);
        DragAcceptFiles(hwnd, true);
        // Re-run WM_NCCALCSIZE so the custom frame takes effect before showing.
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
        let show = if crate::state::get("maximized").as_deref() == Some("1") { SW_SHOWMAXIMIZED } else { SW_SHOW };
        let _ = ShowWindow(hwnd, show);
        SetTimer(Some(hwnd), TIMER_CARET, 530, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn lparam_xy(l: LPARAM) -> (i32, i32) {
    ((l.0 & 0xffff) as i16 as i32, ((l.0 >> 16) & 0xffff) as i16 as i32)
}

fn dips(hwnd: HWND, px: i32, py: i32) -> (f32, f32) {
    let dpi = unsafe { GetDpiForWindow(hwnd) } as f32;
    let s = 96.0 / dpi.max(1.0);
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
                with_app(|a| a.open_project(&p));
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
        Command::MainMenu => show_main_menu(hwnd),
        Command::Repaint | Command::None => {}
    }
    invalidate(hwnd);
}

// Menu command ids.
const ID_OPEN_PROJECT: usize = 100;
const ID_OPEN_FILE: usize = 101;
const ID_SAVE_ALL: usize = 102;
const ID_CLOSE_TAB: usize = 103;
const ID_CLOSE_PROJECT: usize = 104;
const ID_EXIT: usize = 105;
const ID_UNDO: usize = 200;
const ID_REDO: usize = 201;
const ID_CUT: usize = 202;
const ID_COPY: usize = 203;
const ID_PASTE: usize = 204;
const ID_SELECT_ALL: usize = 205;
const ID_FIND: usize = 206;
const ID_DUPLICATE: usize = 207;
const ID_COMMENT: usize = 208;
const ID_TW_PROJECT: usize = 300;
const ID_TW_RUN: usize = 301;
const ID_TW_TERMINAL: usize = 302;
const ID_THEME: usize = 303;
const ID_GOTO_FILE: usize = 400;
const ID_LOCATE: usize = 401;
const ID_RUN: usize = 500;
const ID_STOP: usize = 501;
const ID_ABOUT: usize = 900;

fn show_main_menu(hwnd: HWND) {
    unsafe {
        let Ok(bar) = CreatePopupMenu() else { return };
        let add = |m: HMENU, id: usize, text: &str| {
            let w: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
            let _ = AppendMenuW(m, MF_STRING, id, PCWSTR(w.as_ptr()));
        };
        let sep = |m: HMENU| {
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        };
        let sub = |title: &str, build: &dyn Fn(HMENU)| {
            if let Ok(m) = CreatePopupMenu() {
                build(m);
                let w: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
                let _ = AppendMenuW(bar, MF_POPUP, m.0 as usize, PCWSTR(w.as_ptr()));
            }
        };
        sub("&File", &|m| {
            add(m, ID_OPEN_PROJECT, "&Open Project…\tCtrl+Shift+O");
            add(m, ID_OPEN_FILE, "Open &File…\tCtrl+O");
            sep(m);
            add(m, ID_SAVE_ALL, "&Save All\tCtrl+S");
            add(m, ID_CLOSE_TAB, "&Close Tab\tCtrl+F4");
            add(m, ID_CLOSE_PROJECT, "Close &Project");
            sep(m);
            add(m, ID_EXIT, "E&xit");
        });
        sub("&Edit", &|m| {
            add(m, ID_UNDO, "&Undo\tCtrl+Z");
            add(m, ID_REDO, "&Redo\tCtrl+Shift+Z");
            sep(m);
            add(m, ID_CUT, "Cu&t\tCtrl+X");
            add(m, ID_COPY, "&Copy\tCtrl+C");
            add(m, ID_PASTE, "&Paste\tCtrl+V");
            add(m, ID_SELECT_ALL, "Select &All\tCtrl+A");
            sep(m);
            add(m, ID_FIND, "&Find…\tCtrl+F");
            add(m, ID_DUPLICATE, "&Duplicate Line or Selection\tCtrl+D");
            add(m, ID_COMMENT, "Comment with &Line Comment\tCtrl+/");
        });
        sub("&View", &|m| {
            add(m, ID_TW_PROJECT, "&Project\tAlt+1");
            add(m, ID_TW_RUN, "&Run\tAlt+4");
            add(m, ID_TW_TERMINAL, "&Terminal\tAlt+F12");
            sep(m);
            add(m, ID_THEME, "Switch &Theme (Islands Light / Dark)");
        });
        sub("&Navigate", &|m| {
            add(m, ID_GOTO_FILE, "&File…\tCtrl+Shift+N");
            add(m, ID_LOCATE, "&Select in Project View\tAlt+F1");
        });
        sub("&Run", &|m| {
            add(m, ID_RUN, "&Run\tShift+F10");
            add(m, ID_STOP, "&Stop\tCtrl+F2");
        });
        sub("&Help", &|m| add(m, ID_ABOUT, "&About Osiris"));
        let mut pt = POINT::default();
        let dpi = GetDpiForWindow(hwnd) as f32 / 96.0;
        pt.x = (5.0 * dpi) as i32;
        pt.y = (TITLE_H * dpi) as i32;
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut pt);
        let id = TrackPopupMenu(bar, TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN, pt.x, pt.y, Some(0), hwnd, None);
        let _ = DestroyMenu(bar);
        on_menu(hwnd, id.0 as usize);
    }
}

fn on_menu(hwnd: HWND, id: usize) {
    match id {
        ID_OPEN_PROJECT => run_command(hwnd, Command::OpenProject),
        ID_OPEN_FILE => run_command(hwnd, Command::OpenFile),
        ID_SAVE_ALL => {
            with_app(|a| a.save_all());
        }
        ID_CLOSE_TAB => {
            with_app(|a| a.close_tab(a.active));
        }
        ID_CLOSE_PROJECT => {
            with_app(|a| {
                a.save_all();
                a.project = None;
                a.tree = None;
                a.rows.clear();
                a.docs.clear();
                a.branch = None;
                crate::state::set("project", "");
            });
        }
        ID_EXIT => unsafe {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        },
        // Edit commands reuse the editor keymap with a synthetic Ctrl state.
        ID_UNDO => {
            with_app(|a| a.doc_mut().map(|d| d.doc.undo()));
        }
        ID_REDO => {
            with_app(|a| a.doc_mut().map(|d| d.doc.redo()));
        }
        ID_CUT => {
            with_app(|a| {
                let hwnd = a.hwnd;
                if let Some(d) = a.doc_mut().filter(|d| d.doc.has_selection()) {
                    sys::clipboard_set(hwnd, &d.doc.selected_text());
                    d.doc.insert("", crate::model::editor::EditKind::Other);
                }
            });
        }
        ID_COPY => {
            with_app(|a| {
                let hwnd = a.hwnd;
                if let Some(d) = a.doc().filter(|d| d.doc.has_selection()) {
                    sys::clipboard_set(hwnd, &d.doc.selected_text());
                }
            });
        }
        ID_PASTE => {
            with_app(|a| {
                if let Some(t) = sys::clipboard_get(a.hwnd)
                    && let Some(d) = a.doc_mut()
                {
                    d.doc.insert(&t, crate::model::editor::EditKind::Other);
                }
            });
        }
        ID_SELECT_ALL => {
            with_app(|a| a.doc_mut().map(|d| d.doc.select_all()));
        }
        ID_FIND => {
            with_app(|a| {
                if !a.docs.is_empty() {
                    a.find = Some(a.find.clone().unwrap_or_default());
                    a.focus = Focus::Find;
                }
            });
        }
        ID_DUPLICATE => {
            with_app(|a| a.doc_mut().map(|d| d.doc.duplicate()));
        }
        ID_COMMENT => {
            with_app(|a| {
                if let Some(d) = a.doc_mut() {
                    let prefix = d.comment.clone();
                    d.doc.toggle_comment(&prefix);
                }
            });
        }
        ID_TW_PROJECT => {
            with_app(|a| a.toggle_tool(app::Tool::Project));
        }
        ID_TW_RUN => {
            with_app(|a| a.toggle_tool(app::Tool::Run));
        }
        ID_TW_TERMINAL => {
            with_app(|a| a.toggle_tool(app::Tool::Terminal));
        }
        ID_THEME => {
            with_app(|a| a.toggle_theme());
        }
        ID_GOTO_FILE => {
            with_app(|a| a.open_popup());
        }
        ID_LOCATE => {
            with_app(|a| a.locate_active());
        }
        ID_RUN => {
            with_app(|a| a.run_current());
        }
        ID_STOP => {
            with_app(|a| a.runner.stop());
        }
        ID_ABOUT => sys::info(
            hwnd,
            "About Osiris",
            &format!(
                "Osiris {}\n\nA native IDE: Rust + Win32 on Windows, Rust + AppKit on macOS.\nNo WebView, no JavaScript runtime.\n\nDerived from OpenIDEA (Apache-2.0). See NOTICE.",
                env!("CARGO_PKG_VERSION")
            ),
        ),
        _ => {}
    }
    invalidate(hwnd);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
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
                    if y < TITLE_H && x >= maxr_x && x < maxr_x + CAPTION_W {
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
                with_app(|a| a.gfx.set_dpi(dpi));
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let mm = &mut *(lp.0 as *mut MINMAXINFO);
                let s = GetDpiForWindow(hwnd) as f32 / 96.0;
                mm.ptMinTrackSize = POINT { x: (640.0 * s) as i32, y: (400.0 * s) as i32 };
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let (px, py) = lparam_xy(lp);
                let (x, y) = dips(hwnd, px, py);
                let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut tme);
                if with_app(|a| a.on_mouse_move(x, y)).unwrap_or(false) {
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
                let hit = with_app(|a| a.hit_at(x, y)).flatten();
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
                    Some(Hit::EditorText) | Some(Hit::FindBar) | Some(Hit::PopupInput) | Some(Hit::ConsoleInput) => IDC_IBEAM,
                    Some(Hit::SplitProject) => IDC_SIZEWE,
                    Some(Hit::SplitBottom) => IDC_SIZENS,
                    _ => IDC_ARROW,
                })
                .unwrap_or(IDC_ARROW);
                SetCursor(LoadCursorW(None, cursor).ok());
                LRESULT(1)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = wp.0 as u16;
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
                    TIMER_CARET => {
                        with_app(|a| a.caret_on = !a.caret_on);
                    }
                    TIMER_HIGHLIGHT => {
                        let _ = KillTimer(Some(hwnd), TIMER_HIGHLIGHT);
                        with_app(|a| a.rehighlight());
                    }
                    _ => {}
                }
                invalidate(hwnd);
                LRESULT(0)
            }
            WM_RUN_OUTPUT | WM_FILES_INDEXED => {
                if msg == WM_RUN_OUTPUT {
                    with_app(|a| a.poll_ide());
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
                    // IDEA saves when the frame loses focus.
                    if !active {
                        a.save_all();
                    }
                });
                invalidate(hwnd);
                DefWindowProcW(hwnd, msg, wp, lp)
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
                DragFinish(drop);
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
                LRESULT(0)
            }
            WM_CLOSE => {
                with_app(|a| {
                    a.save_all();
                    a.runner.stop();
                    a.terminal.stop();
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
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
