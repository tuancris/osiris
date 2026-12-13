//! Diff viewer (side-by-side and unified), shared by Commit, Git Log, Local
//! History and Compare actions. Owned by the diff work stream; other code only
//! calls [`open_diff`].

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
}

#[derive(Clone, Debug, Default)]
pub struct DiffSet {
    pub title: String,
    pub files: Vec<DiffRequest>,
    pub selected: usize,
}

/// Opens the diff viewer for a set of files.
pub fn open_diff(app: &mut App, set: DiffSet) {
    let n = set.files.len();
    app.flash(format!("Diff viewer: {} ({} file(s))", set.title, n));
}
