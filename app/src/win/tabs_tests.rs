use super::*;

#[test]
fn squeeze_shrinks_wide_tabs_within_room() {
    let out = squeeze(&[60.0, 200.0, 200.0], 312.0);
    assert_eq!(out[0], 60.0);
    assert!((out[1] - 120.0).abs() < 0.01);
    assert!((out[2] - 120.0).abs() < 0.01);
    let tiny = squeeze(&[100.0, 100.0, 100.0], 80.0);
    assert!(tiny.iter().all(|&w| w == LEAST));
}

#[test]
fn preview_tab_is_off_by_default() {
    assert!(!ide_core::settings::EditorTabsSettings::default().preview_tab);
}
