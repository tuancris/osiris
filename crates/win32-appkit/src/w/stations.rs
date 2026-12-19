//! `Win32::System::StationsAndDesktops`: one interactive desktop, named "Default".

use crate::core::Result;
use crate::w::foundation::*;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct HDESK(pub *mut std::ffi::c_void);

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct USER_OBJECT_INFORMATION_INDEX(pub i32);
pub const UOI_NAME: USER_OBJECT_INFORMATION_INDEX = USER_OBJECT_INFORMATION_INDEX(2);

pub unsafe fn GetThreadDesktop(_: u32) -> Result<HDESK> {
    Ok(HDESK(1 as *mut _))
}

pub unsafe fn GetUserObjectInformationW(_: HANDLE, _: USER_OBJECT_INFORMATION_INDEX, info: Option<*mut std::ffi::c_void>, len: u32, used: Option<*mut u32>) -> Result<()> {
    let name: Vec<u16> = "Default".encode_utf16().chain(Some(0)).collect();
    if let Some(p) = info {
        let n = name.len().min(len as usize / 2);
        unsafe { std::ptr::copy_nonoverlapping(name.as_ptr(), p as *mut u16, n) };
    }
    if let Some(u) = used {
        unsafe { *u = (name.len() * 2) as u32 };
    }
    Ok(())
}
