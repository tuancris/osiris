//! Tool windows on the stripes, with the anchors and icons of the Windows workbench
//! (`win/tools.rs`). The macOS preview implements Project and Run; the others open their
//! island and say they are coming.

use crate::icons::{self, Icon};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(super) enum Tool {
    Project,
    Commit,
    Structure,
    Notifications,
    Database,
    Agents,
    Run,
    Terminal,
    Debug,
    Problems,
    Git,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Anchor {
    Left,
    Right,
    Bottom,
}

pub(super) const TW_AGENTS: Icon = Icon {
    light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/toolwindows/agents@20x20.svg")),
    dark: None,
};

impl Tool {
    pub const LEFT: [Tool; 3] = [Tool::Project, Tool::Commit, Tool::Structure];
    pub const RIGHT: [Tool; 3] = [Tool::Notifications, Tool::Database, Tool::Agents];
    /// Bottom-left stripe, top to bottom.
    pub const BOTTOM: [Tool; 5] = [Tool::Run, Tool::Terminal, Tool::Debug, Tool::Problems, Tool::Git];

    pub fn title(self) -> &'static str {
        match self {
            Tool::Project => "Project",
            Tool::Commit => "Commit",
            Tool::Structure => "Structure",
            Tool::Notifications => "Notifications",
            Tool::Database => "Database",
            Tool::Agents => "Agents",
            Tool::Run => "Run",
            Tool::Terminal => "Terminal",
            Tool::Debug => "Debug",
            Tool::Problems => "Problems",
            Tool::Git => "Git",
        }
    }

    pub fn anchor(self) -> Anchor {
        match self {
            Tool::Project | Tool::Commit | Tool::Structure => Anchor::Left,
            Tool::Notifications | Tool::Database | Tool::Agents => Anchor::Right,
            _ => Anchor::Bottom,
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Tool::Project => icons::TW_PROJECT,
            Tool::Commit => icons::TW_COMMIT,
            Tool::Structure => icons::TW_STRUCTURE,
            Tool::Notifications => icons::TW_NOTIFICATIONS,
            Tool::Database => icons::TW_DATABASE,
            Tool::Agents => TW_AGENTS,
            Tool::Run => icons::TW_RUN,
            Tool::Terminal => icons::TW_TERMINAL,
            Tool::Debug => icons::TW_DEBUG,
            Tool::Problems => icons::TW_PROBLEMS,
            Tool::Git => icons::TW_VCS,
        }
    }

    /// The macOS keymap shortcut shown in tooltips and menus.
    pub fn shortcut(self) -> &'static str {
        match self {
            Tool::Project => "⌘1",
            Tool::Run => "⌘4",
            Tool::Debug => "⌘5",
            Tool::Problems => "⌘6",
            Tool::Structure => "⌘7",
            Tool::Git => "⌘9",
            Tool::Commit => "⌘0",
            Tool::Terminal => "⌥F12",
            _ => "",
        }
    }
}
