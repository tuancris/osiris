//! `Win32::System::Memory`: movable global memory, as the clipboard code expects it.

use crate::core::Result;
use crate::w::foundation::*;

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct GLOBAL_ALLOC_FLAGS(pub u32);
pub const GMEM_MOVEABLE: GLOBAL_ALLOC_FLAGS = GLOBAL_ALLOC_FLAGS(2);
pub const GMEM_ZEROINIT: GLOBAL_ALLOC_FLAGS = GLOBAL_ALLOC_FLAGS(0x40);

pub unsafe fn GlobalAlloc(_: GLOBAL_ALLOC_FLAGS, n: usize) -> Result<HGLOBAL> {
    let p = unsafe { libc::calloc(n.max(1), 1) };
    if p.is_null() { Err(crate::core::Error::empty()) } else { Ok(HGLOBAL(p)) }
}

pub unsafe fn GlobalLock(h: HGLOBAL) -> *mut std::ffi::c_void {
    h.0
}

pub unsafe fn GlobalUnlock(_: HGLOBAL) -> Result<()> {
    Ok(())
}

pub unsafe fn GlobalFree(h: Option<HGLOBAL>) -> Result<HGLOBAL> {
    if let Some(h) = h {
        unsafe { libc::free(h.0) };
    }
    Ok(HGLOBAL::default())
}
