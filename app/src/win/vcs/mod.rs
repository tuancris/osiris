//! Version control tool windows: Commit (changes, message, stashes) and Git (log).
//! Nothing here runs until one of them is opened.

mod agent;
pub(super) mod blame;
pub(super) mod branches;
pub(super) mod cmds;
mod files;
pub(super) mod form;
pub(super) mod forms;
mod irebase;
pub(super) mod ops;
pub(super) mod push;
pub(super) mod repo;
pub(super) mod revisions;
pub mod commit;
mod dialogs;
pub(super) mod git;
pub(super) mod log;
mod tree;

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use {commit::CommitView, tree::Check};

use super::{panel::Panel, tools::Tool};

/// Commit File… and Rollback… of a file menu; `v` is the Commit tool window.
pub(super) fn commit_files(v: &mut dyn Panel, a: &mut super::app::App, rollback: bool, paths: Vec<std::path::PathBuf>) {
    if let Some(v) = v.as_any().downcast_mut::<commit::CommitView>() {
        v.for_files(a, rollback, paths);
    }
}

pub fn create(tool: Tool) -> Option<Box<dyn Panel>> {
    match tool {
        Tool::Commit => Some(Box::new(commit::create())),
        Tool::Git => Some(Box::new(log::LogView::default())),
        _ => None,
    }
}

/// Icons of the Commit tool window that the shared set doesn't have.
pub(crate) mod ic {
    use crate::icons::Icon;
    macro_rules! icon {
        ($p:literal) => {
            Icon {
                light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/", $p, ".svg")),
                dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/", $p, "_dark.svg"))),
            }
        };
        ($p:literal, light_only) => {
            Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/", $p, ".svg")), dark: None }
        };
    }
    pub const UNDO: Icon = icon!("expui/general/undo");
    pub const STASH: Icon = icon!("osiris/vcs/stash");
    pub const UPDATE: Icon = icon!("expui/vcs/update");
    pub const EYE: Icon = icon!("expui/general/show");
    pub const PREVIEW: Icon = icon!("expui/general/editorPreview");
    pub const DIFF: Icon = icon!("expui/vcs/diff");
    pub const PATCH: Icon = icon!("expui/vcs/patch");
    pub const COMMIT: Icon = icon!("expui/vcs/commit");
    pub const EXTERNAL: Icon = icon!("expui/ide/externalLink");
    pub const TAG: Icon = icon!("osiris/vcs/tag");
    pub const CURRENT: Icon = icon!("osiris/vcs/currentBranch");
    pub const STAR: Icon = icon!("osiris/vcs/favorite");
    pub const STAR_OFF: Icon = icon!("osiris/vcs/notFavorite");
    pub const PUSH: Icon = icon!("expui/vcs/push");
    pub const FETCH: Icon = icon!("expui/vcs/fetch");
    pub const MERGE: Icon = icon!("expui/vcs/merge");
    pub const REVERT: Icon = icon!("expui/vcs/revert");
    pub const CHERRY: Icon = icon!("expui/vcs/cherryPick");
    pub const ABORT: Icon = icon!("expui/vcs/abort");
    pub const CONTINUE: Icon = icon!("expui/vcs/resolveContinue");
    pub const INCOMING: Icon = icon!("expui/vcs/changesUpdate@12x12");
    pub const OUTGOING: Icon = icon!("expui/vcs/changesPush@12x12");
    pub const AGENT: Icon = icon!("osiris/toolwindows/agents", light_only);
    /// White glyphs for the check boxes.
    pub const CHECK_WHITE: Icon = Icon { light: CHECK_SVG.as_bytes(), dark: None };
    pub const MINUS_WHITE: Icon = Icon { light: MINUS_SVG.as_bytes(), dark: None };
    const CHECK_SVG: &str = r##"<svg width="16" height="16" viewBox="0 0 16 16" fill="none" xmlns="http://www.w3.org/2000/svg"><path d="M3.5 8.2L6.6 11.2L12.5 4.8" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>"##;
    const MINUS_SVG: &str = r##"<svg width="16" height="16" viewBox="0 0 16 16" fill="none" xmlns="http://www.w3.org/2000/svg"><path d="M4 8H12" stroke="#FFFFFF" stroke-width="1.8" stroke-linecap="round"/></svg>"##;
}

/// Colours from `design/tokens.css` that the theme doesn't carry (VCS file status, subtle text…).
#[derive(Clone, Copy)]
pub(crate) struct Pal {
    pub modified: u32,
    pub added: u32,
    pub deleted: u32,
    pub untracked: u32,
    pub conflict: u32,
    pub subtle: u32,
    pub control_off: u32,
    pub checkbox_bg: u32,
    pub border_button: u32,
    pub accent_hover: u32,
}

impl Pal {
    pub fn kind(&self, k: Option<tree::Kind>) -> u32 {
        use tree::Kind::*;
        match k {
            Some(Modified | Renamed) | None => self.modified,
            Some(Added) => self.added,
            Some(Deleted) => self.deleted,
            Some(Untracked) => self.untracked,
            Some(Conflicted) => self.conflict,
        }
    }
}

pub(crate) fn pal(dark: bool) -> Pal {
    let mut p = if dark {
        Pal {
            modified: 0x70aeffff,
            added: 0x73bd79ff,
            deleted: 0x6f737aff,
            untracked: 0xe88f89ff,
            conflict: 0xde6a66ff,
            subtle: 0x73767cff,
            control_off: 0x5f6269ff,
            checkbox_bg: 0x191a1cff,
            border_button: 0x40434aff,
            accent_hover: 0x4a7fe4ff,
        }
    } else {
        Pal {
            modified: 0x0033b3ff,
            added: 0x067d17ff,
            deleted: 0x6c707eff,
            untracked: 0xb23247ff,
            conflict: 0xde1b2eff,
            subtle: 0x73767cff,
            control_off: 0xc3c5cbff,
            checkbox_bg: 0xffffffff,
            border_button: 0xd1d3d9ff,
            accent_hover: 0x3366cdff,
        }
    };
    (p.added, p.modified) = crate::win::shell::files(dark, (p.added, p.modified));
    p
}
