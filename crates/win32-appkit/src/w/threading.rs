//! `Win32::System::Threading`: named mutexes (per-user lock files) and waits.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::core::{BOOL, Param, Result, WideArg};
use crate::w::foundation::*;

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct WAIT_EVENT(pub u32);
pub const WAIT_OBJECT_0: WAIT_EVENT = WAIT_EVENT(0);
pub const WAIT_ABANDONED: WAIT_EVENT = WAIT_EVENT(0x80);
pub const WAIT_TIMEOUT: WAIT_EVENT = WAIT_EVENT(0x102);
pub const WAIT_FAILED: WAIT_EVENT = WAIT_EVENT(0xFFFF_FFFF);
pub const INFINITE: u32 = 0xFFFF_FFFF;

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(transparent)]
pub struct PROCESS_CREATION_FLAGS(pub u32);
pub const CREATE_NO_WINDOW: PROCESS_CREATION_FLAGS = PROCESS_CREATION_FLAGS(0x0800_0000);
pub const CREATE_NEW_CONSOLE: PROCESS_CREATION_FLAGS = PROCESS_CREATION_FLAGS(0x10);
pub const CREATE_NEW_PROCESS_GROUP: PROCESS_CREATION_FLAGS = PROCESS_CREATION_FLAGS(0x200);
pub const DETACHED_PROCESS: PROCESS_CREATION_FLAGS = PROCESS_CREATION_FLAGS(0x8);

/// Open lock files by handle id.
static LOCKS: Mutex<Option<HashMap<usize, (i32, bool)>>> = Mutex::new(None);
static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0x7000);

pub unsafe fn CreateMutexW(_: Option<*const std::ffi::c_void>, _initial: bool, name: impl Param<WideArg>) -> Result<HANDLE> {
    let name: String = name.param().string().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '_' }).collect();
    let dir = std::env::temp_dir().join(format!("osiris-{}", unsafe { libc::getuid() }));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("{name}.lock"));
    let c = std::ffi::CString::new(path.to_string_lossy().as_bytes()).map_err(|_| crate::core::Error::empty())?;
    let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDWR | libc::O_CREAT | libc::O_CLOEXEC, 0o600) };
    if fd < 0 {
        return Err(crate::core::Error::from_thread());
    }
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    LOCKS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(id, (fd, false));
    Ok(HANDLE(id as *mut _))
}

/// Takes the lock within `ms` milliseconds (`flock`, so it ends with the process).
pub unsafe fn WaitForSingleObject(h: HANDLE, ms: u32) -> WAIT_EVENT {
    let fd = {
        let g = LOCKS.lock().unwrap_or_else(|e| e.into_inner());
        match g.as_ref().and_then(|m| m.get(&(h.0 as usize))) {
            Some(&(fd, _)) => fd,
            None => return WAIT_FAILED,
        }
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(if ms == INFINITE { u64::MAX / 4 } else { ms as u64 });
    loop {
        if unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            if let Some(m) = LOCKS.lock().unwrap_or_else(|e| e.into_inner()).as_mut()
                && let Some(e) = m.get_mut(&(h.0 as usize))
            {
                e.1 = true;
            }
            return WAIT_OBJECT_0;
        }
        if std::time::Instant::now() >= deadline {
            return WAIT_TIMEOUT;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

pub unsafe fn ReleaseMutex(h: HANDLE) -> Result<()> {
    if let Some(m) = LOCKS.lock().unwrap_or_else(|e| e.into_inner()).as_mut()
        && let Some(e) = m.get_mut(&(h.0 as usize))
        && e.1
    {
        unsafe { libc::flock(e.0, libc::LOCK_UN) };
        e.1 = false;
    }
    Ok(())
}

pub(crate) fn close(h: HANDLE) {
    if let Some(m) = LOCKS.lock().unwrap_or_else(|e| e.into_inner()).as_mut()
        && let Some((fd, _)) = m.remove(&(h.0 as usize))
    {
        unsafe { libc::close(fd) };
    }
}

pub unsafe fn GetCurrentThreadId() -> u32 {
    let mut id: u64 = 0;
    unsafe { libc::pthread_threadid_np(0, &mut id) };
    id as u32
}

pub unsafe fn GetCurrentProcessId() -> u32 {
    std::process::id()
}

pub unsafe fn Sleep(ms: u32) {
    std::thread::sleep(std::time::Duration::from_millis(ms as u64));
}

pub fn _b() -> BOOL {
    BOOL(1)
}
