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
