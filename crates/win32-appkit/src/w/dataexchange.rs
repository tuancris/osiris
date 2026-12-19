//! `Win32::System::DataExchange`: the clipboard (the general pasteboard's text) and
//! `WM_COPYDATA`.

use crate::core::Result;
use crate::rt;
use crate::w::foundation::*;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct COPYDATASTRUCT {
    pub dwData: usize,
    pub cbData: u32,
    pub lpData: *mut std::ffi::c_void,
}

impl Default for COPYDATASTRUCT {
    fn default() -> Self {
        Self { dwData: 0, cbData: 0, lpData: std::ptr::null_mut() }
    }
}

const CF_UNICODETEXT: u32 = 13;

thread_local! {
    static STAGED: std::cell::RefCell<Option<HGLOBAL>> = const { std::cell::RefCell::new(None) };
}

pub unsafe fn OpenClipboard(_: Option<HWND>) -> Result<()> {
    Ok(())
}

pub unsafe fn CloseClipboard() -> Result<()> {
    Ok(())
}

pub unsafe fn EmptyClipboard() -> Result<()> {
    Ok(())
}

/// Copies the pasteboard's text into a NUL-terminated UTF-16 global.
pub unsafe fn GetClipboardData(format: u32) -> Result<HANDLE> {
    if format != CF_UNICODETEXT {
        return Err(crate::core::Error::empty());
    }
    let text = rt::pasteboard_text().ok_or_else(crate::core::Error::empty)?;
    let w: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let h = unsafe { crate::w::memory::GlobalAlloc(crate::w::memory::GMEM_MOVEABLE, w.len() * 2)? };
    unsafe { std::ptr::copy_nonoverlapping(w.as_ptr(), h.0 as *mut u16, w.len()) };
    // Freed on the next call; Win32 owns clipboard memory the same way.
    STAGED.with(|s| {
        if let Some(old) = s.borrow_mut().replace(h) {
            unsafe { libc::free(old.0) };
        }
    });
    Ok(HANDLE(h.0))
}

pub unsafe fn SetClipboardData(format: u32, h: Option<HANDLE>) -> Result<HANDLE> {
    let h = h.unwrap_or_default();
    if format == CF_UNICODETEXT && !h.0.is_null() {
        let p = h.0 as *const u16;
        let mut n = 0;
        while unsafe { *p.add(n) } != 0 {
            n += 1;
        }
        let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) });
        rt::set_pasteboard_text(&text);
        unsafe { libc::free(h.0) };
    }
    Ok(h)
}

pub unsafe fn IsClipboardFormatAvailable(format: u32) -> Result<()> {
    if format == CF_UNICODETEXT && rt::pasteboard_text().is_some() { Ok(()) } else { Err(crate::core::Error::empty()) }
}
