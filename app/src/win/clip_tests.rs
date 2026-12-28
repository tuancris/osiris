use super::*;
use crate::model::highlight::Span;
use ide_language::SyntaxHighlightKind as K;

#[test]
fn html_escapes_and_colors_syntax() {
    let d = Document::from_text(None, "if a < b:\n    pass\n");
    let hl = Highlights {
        version: d.version,
        lines: vec![
            vec![Span { start: 0, end: 2, kind: K::Keyword }],
            vec![Span { start: 4, end: 8, kind: K::Keyword }],
        ],
        ..Highlights::default()
    };
    let out = html(&d, &hl, 0, d.rope.len_chars(), &Theme::DARK, "JetBrains Mono", 13.0);
    assert!(out.starts_with("<pre "));
    assert!(out.ends_with("</pre>"));
    assert!(out.contains("<span style=\"color:#"));
    assert!(out.contains(">if</span>"));
    assert!(out.contains("a &lt; b:"));
    assert!(out.contains(">pass</span>"));
}

#[test]
fn markdown_picture_link_and_free_name() {
    let dir = tempfile::tempdir().unwrap();
    let plain = dir.path().join("images/shot.png");
    assert_eq!(link(dir.path(), &plain), "![shot](images/shot.png)");
    let spaced = dir.path().join("my images/a (1).png");
    assert_eq!(link(dir.path(), &spaced), "![a (1)](<my images/a (1).png>)");
    assert!(picture(Path::new("x.PNG")));
    assert!(picture(Path::new("x.webp")));
    assert!(!picture(Path::new("x.rs")));

    let first = free(dir.path(), "clip", "png");
    assert_eq!(first, dir.path().join("clip.png"));
    std::fs::write(&first, b"x").unwrap();
    let second = free(dir.path(), "clip", "png");
    assert_eq!(second, dir.path().join("clip-1.png"));
}
