//! Osiris â€” a native IDE. Rust + Win32 on Windows, Rust + AppKit on macOS.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
extern crate osiris_win32_appkit as windows;

#[cfg(any(windows, target_os = "macos"))]
mod compat;
mod model;
mod state;
mod theme;

#[cfg(any(windows, target_os = "macos"))]
mod icons;
/// The workbench. On macOS the same code runs on AppKit through `crates/win32-appkit`.
#[cfg(any(windows, target_os = "macos"))]
mod win;

fn main() {
    #[cfg(target_os = "macos")]
    configure_tool_path();
    #[cfg(windows)]
    if let Some(expected) = std::env::args_os().nth(1).and_then(|a| a.to_str()?.strip_prefix("--verify-update=").map(str::to_owned)) {
        if expected != env!("CARGO_PKG_VERSION") { std::process::exit(3); }
        if !prewarm_grammars() { std::process::exit(4); }
        return;
    }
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
    win::run(arg);
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = arg;
        eprintln!("Osiris supports Windows (Win32) and macOS (AppKit).");
    }
}

#[cfg(windows)]
fn prewarm_grammars() -> bool {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut std::ffi::c_void, flags: u32) -> *mut std::ffi::c_void;
        fn FreeLibrary(module: *mut std::ffi::c_void) -> i32;
    }
    let Some(dll) = std::env::current_exe().ok().map(|e| e.with_file_name("osiris_grammars.dll")) else { return false };
    let wide: Vec<u16> = dll.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: NUL-terminated absolute path; same search flags as the real loader. The DLL has no
    // DllMain side effects beyond the CRT, and nothing from it is called before it is freed.
    unsafe {
        let m = LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), 0x100 | 0x800);
        if !m.is_null() {
            FreeLibrary(m);
        }
        !m.is_null()
    }
}

#[cfg(target_os = "macos")]
fn configure_tool_path() {
    use std::path::PathBuf;

    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let mut paths: Vec<_> = std::env::split_paths(&inherited).collect();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let tool_dirs = home
        .iter()
        .flat_map(|home| [home.join(".cargo/bin"), home.join(".local/bin")])
        .chain([PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin")]);
    let mut system_start = paths.iter().position(|dir| dir == std::path::Path::new("/usr/bin")).unwrap_or(paths.len());
    for dir in tool_dirs {
        if dir.is_dir() && !paths.contains(&dir) {
            paths.insert(system_start, dir);
            system_start += 1;
        }
    }
    // Finder does not inherit the PATH that ChatGPT gives its integrated terminal.
    let bundled_codex = PathBuf::from("/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin");
    if bundled_codex.join("codex").is_file() && !paths.contains(&bundled_codex) {
        paths.push(bundled_codex);
    }
    if let Ok(path) = std::env::join_paths(paths) {
        // Set it before AppKit, plugins and the workbench can start worker threads.
        unsafe { std::env::set_var("PATH", path) };
    }
}
