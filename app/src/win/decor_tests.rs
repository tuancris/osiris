use super::*;
use crate::model::highlight::{Highlights, Span};
use ide_core::ids::LanguageId;

#[test]
fn rainbow_brackets_nest_and_skip_strings() {
    let mut od = OpenDoc {
        doc: Document::from_text(Some(PathBuf::from("a.py")), "f([\"(\"], {1})\n)"),
        hl: Highlights::default(),
        lang: LanguageId("python".into()),
        lang_name: "Python".into(),
        comment: "#".into(),
        blame: None,
        secondary: 0,
        pinned: false,
        page: None,
        view: None,
        tab: super::super::tabs::TabInfo::default(),
    };
    // Mark `"("` at cols 3..6 as a string literal.
    od.hl.lines = vec![vec![Span { start: 3, end: 6, kind: K::String }], vec![]];
    let b = color(&od, true, true, true, 4);
    assert_eq!(b[0], vec![(1, Some(0)), (2, Some(1)), (6, Some(1)), (9, Some(1)), (11, Some(1)), (12, Some(0))]);
    assert_eq!(b[1], vec![(0, None)]);
}

#[test]
fn fold_defaults_handles_header_imports_and_no_header() {
    // Regression: file without leading comment must not underflow in top_regions().
    let plain = Document::from_text(Some(PathBuf::from("a.py")), "import os\nimport sys\n\nx = 1\n");
    let (hdr, imp) = plain.top_regions();
    assert!(hdr.is_none());
    assert_eq!(imp.map(|r| (r.start, r.end)), Some((0, 1)));

    let with_hdr = Document::from_text(Some(PathBuf::from("b.py")), "# Copyright\n# Line 2\nimport os\nimport sys\n\nx = 1\n");
    let (hdr, imp) = with_hdr.top_regions();
    assert_eq!(hdr.map(|r| (r.start, r.end)), Some((0, 1)));
    assert_eq!(imp.map(|r| (r.start, r.end)), Some((2, 3)));
}

#[test]
fn scroll_max_clamps_short_documents() {
    let d = Document::from_text(None, "a\nb\nc\n");
    let max = scroll_max(&d, 20.0);
    assert!(max >= 0.0 && max <= 4.0);
}
