//! Loader for `osiris_grammars.dll`, the grammars split out of the executable (see the
//! `split!` macro in `grammars.rs`). The DLL is only mapped when the first file of one of
//! its languages is parsed, so the executable stays small and opening a Python project
//! never touches it. Loaded by absolute path from the executable's directory only.

use std::ffi::c_void;
use std::sync::OnceLock;

const DLL: &str = "osiris_grammars.dll";
const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: u32 = 0x0000_0100;
const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

/// Module handle, or 0 when the DLL is missing or failed to load (logged once).
fn module() -> usize {
    static MODULE: OnceLock<usize> = OnceLock::new();
    *MODULE.get_or_init(|| {
        let Some(path) = std::env::current_exe().ok().map(|exe| exe.with_file_name(DLL)) else { return 0 };
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: `wide` is a NUL-terminated absolute path.
        let module = unsafe {
            LoadLibraryExW(
                wide.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            tracing::warn!("{}: not found or failed to load; its languages have no syntax tree", path.display());
        }
        module as usize
    })
}

/// The `TSLanguage` returned by export `name` (NUL-terminated), or null when unavailable.
pub(crate) fn symbol(name: &[u8]) -> *const () {
    debug_assert_eq!(name.last(), Some(&0));
    let module = module();
    if module == 0 {
        return std::ptr::null();
    }
    // SAFETY: `module` is a loaded module that is never freed; `name` is NUL-terminated.
    let f = unsafe { GetProcAddress(module as *mut c_void, name.as_ptr()) };
    if f.is_null() {
        tracing::warn!("{DLL}: missing export {}", String::from_utf8_lossy(&name[..name.len() - 1]));
        return std::ptr::null();
    }
    // SAFETY: every `osiris_ts_*` export is `extern "C" fn() -> *const TSLanguage`.
    let f: unsafe extern "C" fn() -> *const () = unsafe { std::mem::transmute(f) };
    unsafe { f() }
}
