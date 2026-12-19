//! The subset of the Win32 API that the Osiris workbench (`app/src/win`) uses, implemented on
//! AppKit. On macOS the app depends on this crate under the name `windows`, so the workbench,
//! panels and dialogs compile unchanged: window messages become AppKit events, timers run on
//! the main dispatch queue and DirectWrite text layouts are CoreText frames.
//!
//! Only what Osiris calls exists here. Coordinates are in points (96 "DPI"), so one DIP is one
//! point and the backing scale stays AppKit's business.
#![cfg(target_os = "macos")]
#![allow(non_snake_case, non_camel_case_types, non_upper_case_globals, clippy::missing_safety_doc, clippy::too_many_arguments, dead_code)]

pub mod core;
pub mod mac;
mod rt;

pub mod Win32 {
    pub mod Foundation { pub use crate::w::foundation::*; }
    pub mod Graphics {
        pub mod DirectWrite { pub use crate::w::dwrite::*; }
        pub mod Dwm { pub use crate::w::dwm::*; }
        pub mod Gdi { pub use crate::w::gdi::*; }
    }
    pub mod Networking { pub mod WinHttp { pub use crate::w::winhttp::*; } }
    pub mod Storage { pub mod FileSystem { pub use crate::w::filesystem::*; } }
    pub mod System {
        pub mod Com { pub use crate::w::com::*; }
        pub mod DataExchange { pub use crate::w::dataexchange::*; }
        pub mod LibraryLoader { pub use crate::w::libraryloader::*; }
        pub mod Memory { pub use crate::w::memory::*; }
        pub mod Registry { pub use crate::w::registry::*; }
        pub mod StationsAndDesktops { pub use crate::w::stations::*; }
        pub mod SystemInformation { pub use crate::w::sysinfo::*; }
        pub mod Threading { pub use crate::w::threading::*; }
    }
    pub mod UI {
        pub mod Controls { pub use crate::w::controls::*; }
        pub mod HiDpi { pub use crate::w::hidpi::*; }
        pub mod Input { pub mod KeyboardAndMouse { pub use crate::w::kbm::*; } }
        pub mod Shell { pub use crate::w::shell::*; }
        pub mod WindowsAndMessaging { pub use crate::w::wam::*; }
    }
}

mod w {
    pub mod com;
    pub mod controls;
    pub mod dataexchange;
    pub mod dwm;
    pub mod dwrite;
    pub mod filesystem;
    pub mod foundation;
    pub mod gdi;
    pub mod hidpi;
    pub mod kbm;
    pub mod libraryloader;
    pub mod memory;
    pub mod registry;
    pub mod shell;
    pub mod stations;
    pub mod sysinfo;
    pub mod threading;
    pub mod wam;
    pub mod winhttp;
}
