//! Tool window implementations, one group per file (or folder). Each group
//! exposes `create(tool) -> Option<Box<dyn Panel>>` for the tools it owns.

use super::panel::Panel;
use super::tools::Tool;

pub(super) mod database;
mod nav;
pub(super) use nav::Nav;
mod notifications;
mod python;
mod remote;
pub(super) mod services;
#[cfg(test)]
pub(crate) use remote::check_dialogs;
pub(crate) use remote::open_snapshot;
pub(super) use remote::EXTRA;

pub use notifications::NotificationsPanel;

pub fn create(tool: Tool) -> Option<Box<dyn Panel>> {
    if tool==Tool::Terminal{return Some(Box::new(super::terminal::Terminal::default()))}
    if tool == Tool::Agents {
        return Some(Box::new(super::agents::Agents::default()));
    }
    super::vcs::create(tool).or_else(||notifications::create(tool))
        .or_else(|| database::create(tool))
        .or_else(|| super::navwin::create(tool))
        .or_else(|| nav::create(tool))
        .or_else(|| python::create(tool))
        .or_else(|| services::create(tool))
        .or_else(|| super::http::create(tool))
        .or_else(|| remote::create(tool))
}

/// Whether a tool window has an implementation.
pub fn implemented(tool: Tool) -> bool {
    !matches!(tool, Tool::Project | Tool::Run | Tool::Debug | Tool::Problems)
}
