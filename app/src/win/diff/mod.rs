//! Diff viewer (side-by-side and unified), shared by Commit, Git Log, Local
//! History and Compare actions. Owned by the diff work stream; other code only
//! calls [`open_diff`].

pub(crate) mod algo;
pub mod hunk;
pub mod merge;
mod pane;
pub(super) mod view;

#[cfg(test)]
mod tests;

pub use view::{open_diff, open_diff_at, open_preview, open_over};
use super::app::App;
use std::path::PathBuf;

/// One side of a comparison.
#[derive(Clone, Debug, Default)]
pub struct DiffSide {
    /// Header title, e.g. "HEAD (27f72aa)", "Your version", "Staged".
    pub title: String,
    /// Full file text of this side ("" for an added/deleted file).
    pub text: String,
}

/// A comparison of one file. `files` in [`DiffSet`] lets the viewer step
/// between files (F7 / Shift+F7 style "next/previous file").
#[derive(Clone, Debug, Default)]
pub struct DiffRequest {
    /// Project-relative or absolute path, used for the tab title and syntax colours.
    pub path: PathBuf,
    pub left: DiffSide,
    pub right: DiffSide,
    /// The right side is the working-tree file and may be edited in place.
    pub right_editable: bool,
    /// Where the two texts come from in Git, for their annotations.
    pub revs: [Option<Rev>; 2],
}

/// A file (its absolute path there) at a revision; no revision for the working tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Rev {
    pub id: Option<String>,
    pub path: PathBuf,
}

impl Rev {
    pub fn at(id: &str, path: &std::path::Path) -> Option<Self> {
        Some(Self { id: Some(id.into()), path: path.into() })
    }
    pub fn worktree(path: &std::path::Path) -> Option<Self> {
        Some(Self { id: None, path: path.into() })
    }
}

#[derive(Clone, Debug, Default)]
pub struct DiffSet {
    pub title: String,
    pub files: Vec<DiffRequest>,
    pub selected: usize,
}

/// `text` as an editor document holds it: `\n` line ends and no byte order mark.
pub(crate) fn normal(text: &str) -> String {
    text.strip_prefix('\u{feff}').unwrap_or(text).replace("\r\n", "\n")
}

/// What `path` holds now: the open document's text, else the file's.
pub(crate) fn current_text(app: &App, path: &std::path::Path) -> Option<String> {
    if let Some(od) = app.docs.iter().find(|d| d.doc.path.as_deref() == Some(path)) {
        return Some(od.doc.rope.to_string());
    }
    String::from_utf8(std::fs::read(path).ok()?).ok().map(|s| normal(&s))
}

/// Replaces the text of a project file: in its open document as one undo step, else on disk,
/// keeping its line ends and byte order mark.
pub(crate) fn write_text(app: &mut App, path: &std::path::Path, text: &str) -> Result<(), String> {
    use super::refactor::line_edits;
    if let Some(od) = app.docs.iter_mut().find(|d| d.doc.path.as_deref() == Some(path)) {
        let old = od.doc.rope.to_string();
        od.doc.replace_ranges(&line_edits(&old, text));
        app.rehighlight();
        app.after_edit();
        return Ok(());
    }
    if !path.exists() {
        return std::fs::write(path, text).map_err(|e| e.to_string());
    }
    let mut d = crate::model::editor::Document::open(path).map_err(|e| e.to_string())?;
    let old = d.rope.to_string();
    d.replace_ranges(&line_edits(&old, text));
    d.write_copy(path).map_err(|e| e.to_string())
}
