//! `Win32::UI::WindowsAndMessaging`: windows, messages, timers, cursors and message boxes.
//! The work happens in `crate::rt`; this file is the Win32-shaped surface.

use std::ffi::c_void;

use crate::core::{BOOL, Error, Param, Result, WideArg, PCWSTR, E_FAIL};
use crate::rt;
use crate::w::foundation::*;

macro_rules! newtype {
    ($name:ident, $t:ty) => {
        #[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
        #[repr(transparent)]
        pub struct $name(pub $t);
        impl std::ops::BitOr for $name {
            type Output = Self;
            fn bitor(self, o: Self) -> Self { Self(self.0 | o.0) }
        }
        impl std::ops::BitOrAssign for $name {
            fn bitor_assign(&mut self, o: Self) { self.0 |= o.0 }
        }
        impl std::ops::BitAnd for $name {
            type Output = Self;
            fn bitand(self, o: Self) -> Self { Self(self.0 & o.0) }
        }
        impl std::ops::Not for $name {
            type Output = Self;
            fn not(self) -> Self { Self(!self.0) }
        }
        impl $name {
            pub fn contains(&self, o: Self) -> bool { self.0 & o.0 == o.0 }
        }
    };
}

newtype!(WINDOW_STYLE, u32);
newtype!(WINDOW_EX_STYLE, u32);
newtype!(WNDCLASS_STYLES, u32);
newtype!(SET_WINDOW_POS_FLAGS, u32);
newtype!(MESSAGEBOX_STYLE, u32);
newtype!(SHOW_WINDOW_CMD, i32);
newtype!(SYSTEM_METRICS_INDEX, i32);
newtype!(WINDOW_LONG_PTR_INDEX, i32);
newtype!(GET_WINDOW_CMD, u32);
newtype!(IMAGE_FLAGS, u32);
newtype!(FLASHWINFO_FLAGS, u32);
newtype!(WINDOWPLACEMENT_FLAGS, u32);
newtype!(TRACK_POPUP_MENU_FLAGS, u32);
newtype!(MENU_ITEM_FLAGS, u32);

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct MESSAGEBOX_RESULT(pub i32);

macro_rules! handle_types {
    ($($name:ident),*) => {$(
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        #[repr(transparent)]
        pub struct $name(pub *mut c_void);
        impl Default for $name { fn default() -> Self { Self(std::ptr::null_mut()) } }
        impl $name { pub fn is_invalid(&self) -> bool { self.0.is_null() } }
        unsafe impl Send for $name {}
        unsafe impl Sync for $name {}
    )*};
}
handle_types!(HICON, HCURSOR, HBRUSH, HMENU);

pub type WNDPROC = Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>;
pub type TIMERPROC = Option<unsafe extern "system" fn(HWND, u32, usize, u32)>;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct WNDCLASSEXW {
    pub cbSize: u32,
    pub style: WNDCLASS_STYLES,
    pub lpfnWndProc: WNDPROC,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: HINSTANCE,
    pub hIcon: HICON,
    pub hCursor: HCURSOR,
    pub hbrBackground: HBRUSH,
    pub lpszMenuName: PCWSTR,
    pub lpszClassName: PCWSTR,
    pub hIconSm: HICON,
}

impl Default for WNDCLASSEXW {
    fn default() -> Self {
        Self {
            cbSize: 0,
            style: WNDCLASS_STYLES(0),
            lpfnWndProc: None,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: HINSTANCE::default(),
            hIcon: HICON::default(),
            hCursor: HCURSOR::default(),
            hbrBackground: HBRUSH::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR::null(),
            hIconSm: HICON::default(),
        }
    }
}

#[derive(Clone, Copy, Default, Debug)]
#[repr(C)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: u32,
    pub wParam: WPARAM,
    pub lParam: LPARAM,
    pub time: u32,
    pub pt: POINT,
}

#[derive(Clone, Copy, Default, Debug)]
#[repr(C)]
pub struct MINMAXINFO {
    pub ptReserved: POINT,
    pub ptMaxSize: POINT,
    pub ptMaxPosition: POINT,
    pub ptMinTrackSize: POINT,
    pub ptMaxTrackSize: POINT,
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct WINDOWPOS {
    pub hwnd: HWND,
    pub hwndInsertAfter: HWND,
    pub x: i32,
    pub y: i32,
    pub cx: i32,
    pub cy: i32,
    pub flags: SET_WINDOW_POS_FLAGS,
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct NCCALCSIZE_PARAMS {
    pub rgrc: [RECT; 3],
    pub lppos: *mut WINDOWPOS,
}

#[derive(Clone, Copy, Default, Debug)]
#[repr(C)]
pub struct WINDOWPLACEMENT {
    pub length: u32,
    pub flags: WINDOWPLACEMENT_FLAGS,
    pub showCmd: u32,
    pub ptMinPosition: POINT,
    pub ptMaxPosition: POINT,
    pub rcNormalPosition: RECT,
}

#[derive(Clone, Copy, Default, Debug)]
#[repr(C)]
pub struct FLASHWINFO {
    pub cbSize: u32,
    pub hwnd: HWND,
    pub dwFlags: FLASHWINFO_FLAGS,
    pub uCount: u32,
    pub dwTimeout: u32,
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct CREATESTRUCTW {
    pub lpCreateParams: *mut c_void,
}

// ---------------------------------------------------------------------------------- styles

pub const WS_OVERLAPPED: WINDOW_STYLE = WINDOW_STYLE(0);
pub const WS_POPUP: WINDOW_STYLE = WINDOW_STYLE(0x8000_0000);
pub const WS_CHILD: WINDOW_STYLE = WINDOW_STYLE(0x4000_0000);
pub const WS_VISIBLE: WINDOW_STYLE = WINDOW_STYLE(0x1000_0000);
pub const WS_CLIPCHILDREN: WINDOW_STYLE = WINDOW_STYLE(0x0200_0000);
pub const WS_CAPTION: WINDOW_STYLE = WINDOW_STYLE(0x00C0_0000);
pub const WS_SYSMENU: WINDOW_STYLE = WINDOW_STYLE(0x0008_0000);
pub const WS_THICKFRAME: WINDOW_STYLE = WINDOW_STYLE(0x0004_0000);
pub const WS_MINIMIZEBOX: WINDOW_STYLE = WINDOW_STYLE(0x0002_0000);
pub const WS_MAXIMIZEBOX: WINDOW_STYLE = WINDOW_STYLE(0x0001_0000);
pub const WS_OVERLAPPEDWINDOW: WINDOW_STYLE = WINDOW_STYLE(0x00CF_0000);
pub const WS_EX_TOOLWINDOW: WINDOW_EX_STYLE = WINDOW_EX_STYLE(0x80);
pub const WS_EX_TOPMOST: WINDOW_EX_STYLE = WINDOW_EX_STYLE(0x8);
pub const WS_EX_NOACTIVATE: WINDOW_EX_STYLE = WINDOW_EX_STYLE(0x0800_0000);

pub const CS_HREDRAW: WNDCLASS_STYLES = WNDCLASS_STYLES(2);
pub const CS_VREDRAW: WNDCLASS_STYLES = WNDCLASS_STYLES(1);
pub const CS_DBLCLKS: WNDCLASS_STYLES = WNDCLASS_STYLES(8);

pub const CW_USEDEFAULT: i32 = i32::MIN;

pub const GWL_STYLE: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(-16);
pub const GWL_EXSTYLE: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(-20);
pub const GWLP_USERDATA: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(-21);

pub const SW_HIDE: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(0);
pub const SW_SHOWNORMAL: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(1);
pub const SW_NORMAL: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(1);
pub const SW_SHOWMINIMIZED: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(2);
pub const SW_SHOWMAXIMIZED: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(3);
pub const SW_MAXIMIZE: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(3);
pub const SW_SHOWNOACTIVATE: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(4);
pub const SW_SHOW: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(5);
pub const SW_MINIMIZE: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(6);
pub const SW_SHOWNA: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(8);
pub const SW_RESTORE: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(9);
pub const SW_SHOWDEFAULT: SHOW_WINDOW_CMD = SHOW_WINDOW_CMD(10);

pub const SWP_NOSIZE: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(0x1);
pub const SWP_NOMOVE: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(0x2);
pub const SWP_NOZORDER: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(0x4);
pub const SWP_NOACTIVATE: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(0x10);
pub const SWP_FRAMECHANGED: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(0x20);
pub const SWP_SHOWWINDOW: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(0x40);
pub const SWP_NOOWNERZORDER: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(0x200);
pub const SWP_ASYNCWINDOWPOS: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(0x4000);

pub const HWND_TOP: HWND = HWND(std::ptr::null_mut());
pub const HWND_TOPMOST: HWND = HWND(-1isize as *mut c_void);
pub const HWND_NOTOPMOST: HWND = HWND(-2isize as *mut c_void);

pub const GW_HWNDFIRST: GET_WINDOW_CMD = GET_WINDOW_CMD(0);
pub const GW_HWNDNEXT: GET_WINDOW_CMD = GET_WINDOW_CMD(2);
pub const GW_HWNDPREV: GET_WINDOW_CMD = GET_WINDOW_CMD(3);
pub const GW_OWNER: GET_WINDOW_CMD = GET_WINDOW_CMD(4);

pub const SM_CXSCREEN: SYSTEM_METRICS_INDEX = SYSTEM_METRICS_INDEX(0);
pub const SM_CYSCREEN: SYSTEM_METRICS_INDEX = SYSTEM_METRICS_INDEX(1);
pub const SM_CXICON: SYSTEM_METRICS_INDEX = SYSTEM_METRICS_INDEX(11);
pub const SM_CYICON: SYSTEM_METRICS_INDEX = SYSTEM_METRICS_INDEX(12);
pub const SM_CXFRAME: SYSTEM_METRICS_INDEX = SYSTEM_METRICS_INDEX(32);
pub const SM_CYFRAME: SYSTEM_METRICS_INDEX = SYSTEM_METRICS_INDEX(33);
pub const SM_CXDOUBLECLK: SYSTEM_METRICS_INDEX = SYSTEM_METRICS_INDEX(36);
pub const SM_CYDOUBLECLK: SYSTEM_METRICS_INDEX = SYSTEM_METRICS_INDEX(37);
pub const SM_CXSMICON: SYSTEM_METRICS_INDEX = SYSTEM_METRICS_INDEX(49);
pub const SM_CYSMICON: SYSTEM_METRICS_INDEX = SYSTEM_METRICS_INDEX(50);
pub const SM_CXDRAG: SYSTEM_METRICS_INDEX = SYSTEM_METRICS_INDEX(68);
pub const SM_CYDRAG: SYSTEM_METRICS_INDEX = SYSTEM_METRICS_INDEX(69);
pub const SM_CXPADDEDBORDER: SYSTEM_METRICS_INDEX = SYSTEM_METRICS_INDEX(92);

pub const ICON_SMALL: u32 = 0;
pub const ICON_BIG: u32 = 1;
pub const LR_DEFAULTCOLOR: IMAGE_FLAGS = IMAGE_FLAGS(0);

pub const MB_OK: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(0);
pub const MB_OKCANCEL: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(1);
pub const MB_YESNOCANCEL: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(3);
pub const MB_YESNO: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(4);
pub const MB_ICONERROR: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(0x10);
pub const MB_ICONHAND: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(0x10);
pub const MB_ICONQUESTION: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(0x20);
pub const MB_ICONWARNING: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(0x30);
pub const MB_ICONEXCLAMATION: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(0x30);
pub const MB_ICONINFORMATION: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(0x40);
pub const MB_DEFBUTTON2: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(0x100);
pub const MB_TOPMOST: MESSAGEBOX_STYLE = MESSAGEBOX_STYLE(0x40000);

pub const IDOK: MESSAGEBOX_RESULT = MESSAGEBOX_RESULT(1);
pub const IDCANCEL: MESSAGEBOX_RESULT = MESSAGEBOX_RESULT(2);
pub const IDYES: MESSAGEBOX_RESULT = MESSAGEBOX_RESULT(6);
pub const IDNO: MESSAGEBOX_RESULT = MESSAGEBOX_RESULT(7);

pub const FLASHW_TRAY: FLASHWINFO_FLAGS = FLASHWINFO_FLAGS(2);
pub const FLASHW_TIMERNOFG: FLASHWINFO_FLAGS = FLASHWINFO_FLAGS(12);
pub const FLASHW_ALL: FLASHWINFO_FLAGS = FLASHWINFO_FLAGS(3);

// Cursors are `MAKEINTRESOURCE` ids.
pub const IDC_ARROW: PCWSTR = PCWSTR(32512 as *const u16);
pub const IDC_IBEAM: PCWSTR = PCWSTR(32513 as *const u16);
pub const IDC_WAIT: PCWSTR = PCWSTR(32514 as *const u16);
pub const IDC_CROSS: PCWSTR = PCWSTR(32515 as *const u16);
pub const IDC_SIZENWSE: PCWSTR = PCWSTR(32642 as *const u16);
pub const IDC_SIZENESW: PCWSTR = PCWSTR(32643 as *const u16);
pub const IDC_SIZEWE: PCWSTR = PCWSTR(32644 as *const u16);
pub const IDC_SIZENS: PCWSTR = PCWSTR(32645 as *const u16);
pub const IDC_SIZEALL: PCWSTR = PCWSTR(32646 as *const u16);
pub const IDC_NO: PCWSTR = PCWSTR(32648 as *const u16);
pub const IDC_HAND: PCWSTR = PCWSTR(32649 as *const u16);
pub const IDC_APPSTARTING: PCWSTR = PCWSTR(32650 as *const u16);

// Hit-test codes.
pub const HTERROR: u32 = -2i32 as u32;
pub const HTTRANSPARENT: u32 = -1i32 as u32;
pub const HTNOWHERE: u32 = 0;
pub const HTCLIENT: u32 = 1;
pub const HTCAPTION: u32 = 2;
pub const HTSYSMENU: u32 = 3;
pub const HTMINBUTTON: u32 = 8;
pub const HTMAXBUTTON: u32 = 9;
pub const HTLEFT: u32 = 10;
pub const HTRIGHT: u32 = 11;
pub const HTTOP: u32 = 12;
pub const HTTOPLEFT: u32 = 13;
pub const HTTOPRIGHT: u32 = 14;
pub const HTBOTTOM: u32 = 15;
pub const HTBOTTOMLEFT: u32 = 16;
pub const HTBOTTOMRIGHT: u32 = 17;
pub const HTCLOSE: u32 = 20;

pub const WA_INACTIVE: u32 = 0;
pub const WA_ACTIVE: u32 = 1;
pub const WA_CLICKACTIVE: u32 = 2;

pub const SIZE_RESTORED: u32 = 0;
pub const SIZE_MINIMIZED: u32 = 1;
pub const SIZE_MAXIMIZED: u32 = 2;

pub const PM_REMOVE: u32 = 1;

// ---------------------------------------------------------------------------------- messages

pub const WM_NULL: u32 = 0x0000;
pub const WM_CREATE: u32 = 0x0001;
pub const WM_DESTROY: u32 = 0x0002;
pub const WM_MOVE: u32 = 0x0003;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_ACTIVATE: u32 = 0x0006;
pub const WM_SETFOCUS: u32 = 0x0007;
pub const WM_KILLFOCUS: u32 = 0x0008;
pub const WM_SETTEXT: u32 = 0x000C;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_QUIT: u32 = 0x0012;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_SHOWWINDOW: u32 = 0x0018;
pub const WM_SETTINGCHANGE: u32 = 0x001A;
pub const WM_ACTIVATEAPP: u32 = 0x001C;
pub const WM_SETCURSOR: u32 = 0x0020;
pub const WM_GETMINMAXINFO: u32 = 0x0024;
pub const WM_COPYDATA: u32 = 0x004A;
pub const WM_GETICON: u32 = 0x007F;
pub const WM_SETICON: u32 = 0x0080;
pub const WM_NCCREATE: u32 = 0x0081;
pub const WM_NCCALCSIZE: u32 = 0x0083;
pub const WM_NCHITTEST: u32 = 0x0084;
pub const WM_NCMOUSEMOVE: u32 = 0x00A0;
pub const WM_NCLBUTTONDOWN: u32 = 0x00A1;
pub const WM_NCLBUTTONUP: u32 = 0x00A2;
pub const WM_NCLBUTTONDBLCLK: u32 = 0x00A3;
pub const WM_NCMOUSELEAVE: u32 = 0x02A2;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_KEYUP: u32 = 0x0101;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_SYSKEYUP: u32 = 0x0105;
pub const WM_SYSCHAR: u32 = 0x0106;
pub const WM_UNICHAR: u32 = 0x0109;
pub const WM_COMMAND: u32 = 0x0111;
pub const WM_SYSCOMMAND: u32 = 0x0112;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_MBUTTONDOWN: u32 = 0x0207;
pub const WM_MBUTTONUP: u32 = 0x0208;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_XBUTTONDOWN: u32 = 0x020B;
pub const WM_XBUTTONUP: u32 = 0x020C;
pub const WM_MOUSEHWHEEL: u32 = 0x020E;
pub const WM_CAPTURECHANGED: u32 = 0x0215;
pub const WM_DROPFILES: u32 = 0x0233;
pub const WM_MOUSELEAVE: u32 = 0x02A3;
pub const WM_DPICHANGED: u32 = 0x02E0;
pub const WM_USER: u32 = 0x0400;
pub const WM_APP: u32 = 0x8000;

pub const MK_LBUTTON: u32 = 1;
pub const MK_RBUTTON: u32 = 2;
pub const MK_SHIFT: u32 = 4;
pub const MK_CONTROL: u32 = 8;
pub const MK_MBUTTON: u32 = 0x10;

pub const WHEEL_DELTA: u32 = 120;

// ---------------------------------------------------------------------------------- functions

pub unsafe fn GetModuleHandleW(_: impl Param<WideArg> + Copy) -> Result<HMODULE> {
    Ok(HMODULE(1 as *mut c_void))
}

pub unsafe fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16 {
    let wc = unsafe { &*wc };
    rt::register_class(&wc.lpszClassName.lossy(), wc.lpfnWndProc);
    1
}

pub unsafe fn CreateWindowExW(
    _ex: WINDOW_EX_STYLE,
    class: impl Param<WideArg>,
    title: impl Param<WideArg>,
    style: WINDOW_STYLE,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    _parent: Option<HWND>,
    _menu: Option<HMENU>,
    _inst: Option<HINSTANCE>,
    _param: Option<*const c_void>,
) -> Result<HWND> {
    rt::create_window(&class.param().string(), &title.param().string(), style.0, x, y, w, h).ok_or_else(|| Error::new(E_FAIL, "CreateWindowExW"))
}

pub unsafe fn DestroyWindow(hwnd: HWND) -> Result<()> {
    rt::destroy_window(hwnd);
    Ok(())
}

pub unsafe fn ShowWindow(hwnd: HWND, cmd: SHOW_WINDOW_CMD) -> BOOL {
    rt::show_window(hwnd, cmd.0).into()
}

pub unsafe fn ShowWindowAsync(hwnd: HWND, cmd: SHOW_WINDOW_CMD) -> BOOL {
    rt::show_window(hwnd, cmd.0).into()
}

pub unsafe fn IsZoomed(hwnd: HWND) -> BOOL {
    rt::is_zoomed(hwnd).into()
}

pub unsafe fn IsIconic(hwnd: HWND) -> BOOL {
    rt::is_iconic(hwnd).into()
}

pub unsafe fn IsWindowVisible(hwnd: HWND) -> BOOL {
    rt::is_visible(hwnd).into()
}

pub unsafe fn IsWindow(hwnd: Option<HWND>) -> BOOL {
    hwnd.is_some_and(rt::exists).into()
}

pub unsafe fn GetMessageW(msg: *mut MSG, _: Option<HWND>, _: u32, _: u32) -> BOOL {
    // AppKit owns the loop: events and posted messages reach the window procedure from inside
    // `NSApplication.run`, which returns after `PostQuitMessage`.
    rt::run_loop();
    if let Some(m) = unsafe { msg.as_mut() } {
        *m = MSG { message: WM_QUIT, ..Default::default() };
    }
    BOOL(0)
}

pub unsafe fn PeekMessageW(_: *mut MSG, _: Option<HWND>, _: u32, _: u32, _: u32) -> BOOL {
    BOOL(0)
}

pub unsafe fn TranslateMessage(_: *const MSG) -> BOOL {
    BOOL(0)
}

pub unsafe fn DispatchMessageW(m: *const MSG) -> LRESULT {
    let m = unsafe { &*m };
    rt::call(m.hwnd, m.message, m.wParam, m.lParam)
}

pub unsafe fn DefWindowProcW(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    rt::def_window_proc(hwnd, msg, wp, lp)
}

pub unsafe fn PostQuitMessage(code: i32) {
    rt::post_quit(code);
}

pub unsafe fn PostMessageW(hwnd: Option<HWND>, msg: u32, wp: WPARAM, lp: LPARAM) -> Result<()> {
    rt::post(hwnd.unwrap_or_default(), msg, wp, lp);
    Ok(())
}

pub unsafe fn SendMessageW(hwnd: HWND, msg: u32, wp: Option<WPARAM>, lp: Option<LPARAM>) -> LRESULT {
    rt::send(hwnd, msg, wp.unwrap_or_default(), lp.unwrap_or_default())
}

pub unsafe fn SetTimer(hwnd: Option<HWND>, id: usize, ms: u32, _proc: TIMERPROC) -> usize {
    rt::set_timer(hwnd.unwrap_or_default(), id, ms);
    id
}

pub unsafe fn KillTimer(hwnd: Option<HWND>, id: usize) -> Result<()> {
    rt::kill_timer(hwnd.unwrap_or_default(), id);
    Ok(())
}

pub unsafe fn GetClientRect(hwnd: HWND, r: *mut RECT) -> Result<()> {
    let (w, h) = rt::client_size(hwnd);
    if let Some(r) = unsafe { r.as_mut() } {
        *r = RECT { left: 0, top: 0, right: w, bottom: h };
    }
    Ok(())
}

pub unsafe fn GetWindowRect(hwnd: HWND, r: *mut RECT) -> Result<()> {
    let rect = rt::window_rect(hwnd).ok_or_else(Error::empty)?;
    if let Some(r) = unsafe { r.as_mut() } {
        *r = rect;
    }
    Ok(())
}

pub unsafe fn SetWindowPos(hwnd: HWND, _after: Option<HWND>, x: i32, y: i32, cx: i32, cy: i32, flags: SET_WINDOW_POS_FLAGS) -> Result<()> {
    let pos = (!flags.contains(SWP_NOMOVE)).then_some((x, y));
    let size = (!flags.contains(SWP_NOSIZE)).then_some((cx, cy));
    rt::set_window_rect(hwnd, pos, size);
    Ok(())
}

pub unsafe fn GetWindowPlacement(hwnd: HWND, wp: *mut WINDOWPLACEMENT) -> Result<()> {
    let r = rt::normal_rect(hwnd).ok_or_else(Error::empty)?;
    if let Some(wp) = unsafe { wp.as_mut() } {
        wp.rcNormalPosition = r;
        wp.showCmd = if rt::is_zoomed(hwnd) { SW_SHOWMAXIMIZED.0 as u32 } else { SW_SHOWNORMAL.0 as u32 };
    }
    Ok(())
}

pub unsafe fn SetWindowPlacement(hwnd: HWND, wp: *const WINDOWPLACEMENT) -> Result<()> {
    let r = unsafe { (*wp).rcNormalPosition };
    rt::set_window_rect(hwnd, Some((r.left, r.top)), Some((r.right - r.left, r.bottom - r.top)));
    Ok(())
}

pub unsafe fn GetWindowLongW(hwnd: HWND, idx: WINDOW_LONG_PTR_INDEX) -> i32 {
    if idx == GWL_STYLE { rt::style(hwnd) as i32 } else { 0 }
}

pub unsafe fn SetWindowLongW(hwnd: HWND, idx: WINDOW_LONG_PTR_INDEX, v: i32) -> i32 {
    if idx == GWL_STYLE { rt::set_style(hwnd, v as u32) as i32 } else { 0 }
}

pub unsafe fn GetWindowLongPtrW(hwnd: HWND, idx: WINDOW_LONG_PTR_INDEX) -> isize {
    unsafe { GetWindowLongW(hwnd, idx) as isize }
}

pub unsafe fn SetWindowLongPtrW(hwnd: HWND, idx: WINDOW_LONG_PTR_INDEX, v: isize) -> isize {
    unsafe { SetWindowLongW(hwnd, idx, v as i32) as isize }
}

pub unsafe fn SetWindowTextW(hwnd: HWND, text: impl Param<WideArg>) -> Result<()> {
    rt::set_title(hwnd, &text.param().string());
    Ok(())
}

pub unsafe fn GetCursorPos(p: *mut POINT) -> Result<()> {
    let (x, y) = rt::cursor_pos();
    if let Some(p) = unsafe { p.as_mut() } {
        *p = POINT { x, y };
    }
    Ok(())
}

pub unsafe fn SetCursorPos(_: i32, _: i32) -> Result<()> {
    Ok(())
}

pub unsafe fn LoadCursorW(_: Option<HINSTANCE>, id: PCWSTR) -> Result<HCURSOR> {
    Ok(HCURSOR(id.0 as *mut c_void))
}

pub unsafe fn SetCursor(c: Option<HCURSOR>) -> HCURSOR {
    rt::set_cursor(c.map(|c| c.0 as usize).unwrap_or(0));
    HCURSOR::default()
}

pub unsafe fn GetSystemMetrics(i: SYSTEM_METRICS_INDEX) -> i32 {
    system_metric(i)
}

pub(crate) fn system_metric(i: SYSTEM_METRICS_INDEX) -> i32 {
    match i {
        SM_CXICON | SM_CYICON => 32,
        SM_CXSMICON | SM_CYSMICON => 16,
        SM_CXDOUBLECLK | SM_CYDOUBLECLK | SM_CXDRAG | SM_CYDRAG => 4,
        SM_CXSCREEN | SM_CYSCREEN => {
            let (w, h) = rt::screen_size();
            if i == SM_CXSCREEN { w } else { h }
        }
        // The frame belongs to AppKit: no resize borders inside the client area.
        _ => 0,
    }
}

pub unsafe fn MessageBoxW(hwnd: Option<HWND>, text: impl Param<WideArg>, caption: impl Param<WideArg>, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    MESSAGEBOX_RESULT(rt::message_box(hwnd, &caption.param().string(), &text.param().string(), style.0))
}

pub unsafe fn SetForegroundWindow(hwnd: HWND) -> BOOL {
    rt::activate(hwnd);
    BOOL(1)
}

pub unsafe fn GetForegroundWindow() -> HWND {
    rt::foreground()
}

pub unsafe fn GetActiveWindow() -> HWND {
    rt::foreground()
}

pub unsafe fn FlashWindowEx(_: *const FLASHWINFO) -> BOOL {
    rt::request_attention();
    BOOL(1)
}

pub unsafe fn GetWindow(_: HWND, _: GET_WINDOW_CMD) -> Result<HWND> {
    // Other applications' windows are not enumerated on macOS.
    Err(Error::empty())
}

pub unsafe fn GetClassNameW(hwnd: HWND, buf: &mut [u16]) -> i32 {
    let name = rt::class_name(hwnd);
    let n = name.encode_utf16().count().min(buf.len().saturating_sub(1));
    for (d, c) in buf.iter_mut().zip(name.encode_utf16().take(n)) {
        *d = c;
    }
    if let Some(z) = buf.get_mut(n) {
        *z = 0;
    }
    n as i32
}

pub unsafe fn SetPropW(hwnd: HWND, key: impl Param<WideArg>, v: Option<HANDLE>) -> Result<()> {
    rt::set_prop(hwnd, &key.param().string(), v.unwrap_or_default());
    Ok(())
}

pub unsafe fn GetPropW(hwnd: HWND, key: impl Param<WideArg>) -> HANDLE {
    rt::get_prop(hwnd, &key.param().string())
}

pub unsafe fn RemovePropW(hwnd: HWND, key: impl Param<WideArg>) -> Result<HANDLE> {
    let k = key.param().string();
    let v = rt::get_prop(hwnd, &k);
    rt::set_prop(hwnd, &k, HANDLE::default());
    Ok(v)
}

pub unsafe fn CreateIconFromResourceEx(_: &[u8], _: bool, _: u32, _: i32, _: i32, _: IMAGE_FLAGS) -> Result<HICON> {
    // The bundle's icns is the Dock and window icon.
    Ok(HICON(1 as *mut c_void))
}

pub unsafe fn DestroyIcon(_: HICON) -> Result<()> {
    Ok(())
}

pub unsafe fn GetDoubleClickTime() -> u32 {
    rt::double_click_ms()
}

pub unsafe fn MessageBeep(_: u32) -> Result<()> {
    rt::beep();
    Ok(())
}

pub unsafe fn GetWindowThreadProcessId(_: HWND, pid: Option<*mut u32>) -> u32 {
    if let Some(p) = pid {
        unsafe { *p = std::process::id() };
    }
    1
}
