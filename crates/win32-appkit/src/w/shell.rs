//! `Win32::UI::Shell`: opening documents and URLs, and dropped files.

use crate::core::{BOOL, Param, WideArg};
use crate::rt;
use crate::w::foundation::*;
use crate::w::wam::SHOW_WINDOW_CMD;

/// A list of dropped paths; `WM_DROPFILES` carries one in its WPARAM.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct HDROP(pub *mut std::ffi::c_void);

pub unsafe fn DragAcceptFiles(hwnd: HWND, accept: bool) {
    rt::accept_files(hwnd, accept);
}

/// `u32::MAX` asks for the count; otherwise copies path `i` and returns its length in units.
pub unsafe fn DragQueryFileW(h: HDROP, i: u32, buf: Option<&mut [u16]>) -> u32 {
    let paths = unsafe { &*(h.0 as *const Vec<std::path::PathBuf>) };
    if i == u32::MAX {
        return paths.len() as u32;
    }
    let Some(p) = paths.get(i as usize) else { return 0 };
    let w: Vec<u16> = p.to_string_lossy().encode_utf16().collect();
    match buf {
        Some(b) => {
            let n = w.len().min(b.len().saturating_sub(1));
            b[..n].copy_from_slice(&w[..n]);
            if let Some(z) = b.get_mut(n) {
                *z = 0;
            }
            n as u32
        }
        None => w.len() as u32,
    }
}

/// Where the files were dropped, in the window's client area; false when they came from Finder
/// or the Dock instead of a drag.
pub unsafe fn DragQueryPoint(_: HDROP, at: *mut POINT) -> BOOL {
    let Some((x, y)) = rt::drop_point() else { return false.into() };
    if let Some(at) = unsafe { at.as_mut() } {
        *at = POINT { x, y };
    }
    true.into()
}

pub unsafe fn DragFinish(h: HDROP) {
    if !h.0.is_null() {
        drop(unsafe { Box::from_raw(h.0 as *mut Vec<std::path::PathBuf>) });
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct HINSTANCE_RESULT(pub isize);

/// `open` (and `explore`) a file, folder or URL with its default application.
pub unsafe fn ShellExecuteW(
    _: Option<HWND>,
    verb: impl Param<WideArg>,
    file: impl Param<WideArg>,
    params: impl Param<WideArg>,
    dir: impl Param<WideArg>,
    _: SHOW_WINDOW_CMD,
) -> HINSTANCE {
    let verb = verb.param().string();
    let file = file.param().string();
    let params = params.param();
    let params = if params.is_null() { String::new() } else { params.string() };
    let dir = dir.param();
    let dir = if dir.is_null() { None } else { Some(dir.string()) };
    if rt::shell_open(&verb, &file, &params, dir.as_deref()) { HINSTANCE(33 as *mut _) } else { HINSTANCE(2 as *mut _) }
}
