//! Osiris — a native IDE. Rust + Win32 on Windows, Rust + AppKit on macOS.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod model;
mod state;
mod theme;

#[cfg(windows)]
mod icons;
#[cfg(windows)]
mod win;

#[cfg(target_os = "macos")]
mod mac;

fn main() {
    // `osiris --prewarm` (run hidden by the installer and updater right after copying the
    // files): maps the executable and the grammar DLL once, so Windows Defender scans the new
    // binaries then and the user's first click starts in milliseconds instead of seconds.
    #[cfg(windows)]
    if std::env::args_os().nth(1).is_some_and(|a| a == "--prewarm") {
        prewarm_grammars();
        return;
    }
    let arg = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    #[cfg(windows)]
    win::run(arg);
    #[cfg(target_os = "macos")]
    mac::run(arg);
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = arg;
        eprintln!("Osiris supports Windows (Win32) and macOS (AppKit).");
    }
}

#[cfg(windows)]
fn prewarm_grammars() {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut std::ffi::c_void, flags: u32) -> *mut std::ffi::c_void;
        fn FreeLibrary(module: *mut std::ffi::c_void) -> i32;
    }
    let Some(dll) = std::env::current_exe().ok().map(|e| e.with_file_name("osiris_grammars.dll")) else { return };
    let wide: Vec<u16> = dll.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: NUL-terminated absolute path; same search flags as the real loader. The DLL has no
    // DllMain side effects beyond the CRT, and nothing from it is called before it is freed.
    unsafe {
        let m = LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), 0x100 | 0x800);
        if !m.is_null() {
            FreeLibrary(m);
        }
    }
}
