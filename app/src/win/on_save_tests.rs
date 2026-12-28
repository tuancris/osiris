use super::*;

#[test]
fn excluded_matches_names_and_relative_paths() {
    let root = Path::new("/proj");
    let globs = vec!["*.min.js".into(), "generated/*".into(), "vendor".into()];
    assert!(excluded(Path::new("/proj/web/app.min.js"), Some(root), &globs));
    assert!(excluded(Path::new("/proj/generated/out.py"), Some(root), &globs));
    assert!(excluded(Path::new("/proj/vendor/lib/a.py"), Some(root), &globs));
    assert!(!excluded(Path::new("/proj/src/app.py"), Some(root), &globs));
}

#[test]
fn formatter_off_on_tags_protect_regions() {
    let mut s = Settings::default();
    s.editor.code_style.formatter_tags_enabled = true;
    s.editor.code_style.formatter_off_tag = "@formatter:off".into();
    s.editor.code_style.formatter_on_tag = "@formatter:on".into();
    let old = "a=1\n# @formatter:off\nb=   2\n# @formatter:on\nc=3\n";
    let formatted = "a = 1\n# @formatter:off\nb = 2\n# @formatter:on\nc = 3\n".to_owned();
    assert_eq!(guard(old, formatted, &s), "a = 1\n# @formatter:off\nb=   2\n# @formatter:on\nc = 3\n");
}

#[test]
fn set_text_replaces_content_and_reports_change() {
    let mut d = Document::from_text(None, "a = 1\nb = 2\n");
    assert!(!set_text(&mut d, "a = 1\nb = 2\n"));
    assert!(set_text(&mut d, "a = 1\r\nb = 3\r\n"));
    assert_eq!(d.rope.to_string(), "a = 1\nb = 3\n");
}
