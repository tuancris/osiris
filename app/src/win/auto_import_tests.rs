use super::*;

#[test]
fn words_extracts_identifiers_only() {
    let got = words("foo_bar(123) + _x - baz.qux");
    assert!(got.contains("foo_bar"));
    assert!(got.contains("_x"));
    assert!(got.contains("baz"));
    assert!(got.contains("qux"));
    assert!(!got.contains("123"));
}
