//! `Win32::Graphics::Gdi`: painting brackets, invalidation, monitors and coordinates.

use crate::core::{BOOL, Result};
use crate::rt;
use crate::w::foundation::*;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct HDC(pub *mut std::ffi::c_void);
impl Default for HDC {
    fn default() -> Self {
        Self(std::ptr::null_mut())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct HMONITOR(pub *mut std::ffi::c_void);
impl Default for HMONITOR {
    fn default() -> Self {
        Self(std::ptr::null_mut())
    }
}

#[derive(Clone, Copy, Default, Debug)]
#[repr(C)]
pub struct PAINTSTRUCT {
    pub hdc: HDC,
    pub fErase: BOOL,
    pub rcPaint: RECT,
    pub fRestore: BOOL,
    pub fIncUpdate: BOOL,
    pub rgbReserved: [u8; 32],
}

#[derive(Clone, Copy, Default, Debug)]
#[repr(C)]
pub struct MONITORINFO {
    pub cbSize: u32,
    pub rcMonitor: RECT,
    pub rcWork: RECT,
    pub dwFlags: u32,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct MONITOR_FROM_FLAGS(pub u32);
pub const MONITOR_DEFAULTTONULL: MONITOR_FROM_FLAGS = MONITOR_FROM_FLAGS(0);
pub const MONITOR_DEFAULTTOPRIMARY: MONITOR_FROM_FLAGS = MONITOR_FROM_FLAGS(1);
pub const MONITOR_DEFAULTTONEAREST: MONITOR_FROM_FLAGS = MONITOR_FROM_FLAGS(2);

pub unsafe fn BeginPaint(_: HWND, ps: *mut PAINTSTRUCT) -> HDC {
    if let Some(ps) = unsafe { ps.as_mut() } {
        *ps = PAINTSTRUCT::default();
    }
    HDC(1 as *mut _)
}

pub unsafe fn EndPaint(_: HWND, _: *const PAINTSTRUCT) -> BOOL {
    BOOL(1)
}

pub unsafe fn InvalidateRect(hwnd: Option<HWND>, _: Option<*const RECT>, _: bool) -> BOOL {
    rt::invalidate(hwnd.unwrap_or_default());
    BOOL(1)
}

pub unsafe fn UpdateWindow(hwnd: HWND) -> BOOL {
    rt::update_now(hwnd);
    BOOL(1)
}

/// "Screen" coordinates are the main window's client coordinates: nothing in the workbench
/// positions anything against the desktop.
pub unsafe fn ScreenToClient(_: HWND, _: *mut POINT) -> BOOL {
    BOOL(1)
}

pub unsafe fn ClientToScreen(_: HWND, _: *mut POINT) -> BOOL {
    BOOL(1)
}

pub unsafe fn MonitorFromWindow(_: HWND, _: MONITOR_FROM_FLAGS) -> HMONITOR {
    HMONITOR(1 as *mut _)
}

pub unsafe fn GetMonitorInfoW(_: HMONITOR, mi: *mut MONITORINFO) -> BOOL {
    let (w, h) = rt::screen_size();
    if let Some(mi) = unsafe { mi.as_mut() } {
        mi.rcMonitor = RECT { left: 0, top: 0, right: w, bottom: h };
        mi.rcWork = mi.rcMonitor;
    }
    BOOL(1)
}

pub unsafe fn GetDC(_: Option<HWND>) -> HDC {
    HDC(1 as *mut _)
}

pub unsafe fn ReleaseDC(_: Option<HWND>, _: HDC) -> i32 {
    1
}

pub fn _unused() -> Result<()> {
    Ok(())
}
