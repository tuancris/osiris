//! std's Windows-only extensions the workbench calls, with their macOS meaning. On Windows
//! these are the std/ide-core items themselves.

#[cfg(windows)]
pub use std::os::windows::process::CommandExt;

/// `creation_flags`: `CREATE_NO_WINDOW` and friends hide console windows, which macOS
/// processes do not get in the first place.
#[cfg(not(windows))]
pub trait CommandExt {
    fn creation_flags(&mut self, flags: u32) -> &mut std::process::Command;
}

#[cfg(not(windows))]
impl CommandExt for std::process::Command {
    fn creation_flags(&mut self, _flags: u32) -> &mut std::process::Command {
        self
    }
}

/// A link or junction (a reparse point) on Windows, a symbolic link elsewhere.
pub fn is_link(m: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        m.file_type().is_symlink()
    }
}

#[cfg(windows)]
pub use ide_core::process::Job;

/// Ends a child and everything it started (a Job object on Windows).
#[cfg(not(windows))]
pub struct Job(u32);

#[cfg(not(windows))]
impl Job {
    pub fn for_child(child: &std::process::Child) -> Option<Job> {
        Some(Job(child.id()))
    }
    pub fn terminate(&self) -> bool {
        ide_core::process::kill_tree_of(self.0);
        true
    }
}
