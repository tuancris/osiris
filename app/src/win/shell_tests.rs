use super::*;

fn set(f: impl FnOnce(&mut ide_core::settings::Settings)) {
    let mut o = (*crate::state::options()).clone();
    f(&mut o);
    crate::state::install_options(o);
}

#[test]
fn widescreen_layout_extends_sides_and_narrows_bottom() {
    let prev = crate::state::options().appearance.widescreen_tool_windows;
    set(|s| s.appearance.widescreen_tool_windows = true);
    let mut l = Layout {
        left: Some(R::new(40.0, 40.0, 240.0, 400.0)),
        right: Some(R::new(1120.0, 40.0, 240.0, 400.0)),
        bottom: Some(R::new(40.0, 444.0, 1320.0, 200.0)),
        editor: R::new(284.0, 40.0, 832.0, 400.0),
    };
    widescreen(&mut l);
    set(|s| s.appearance.widescreen_tool_windows = prev);
    let left = l.left.unwrap();
    let right = l.right.unwrap();
    let bottom = l.bottom.unwrap();
    assert_eq!(left.b(), bottom.b());
    assert_eq!(right.b(), bottom.b());
    assert_eq!(bottom.x, left.r() + GAP);
    assert_eq!(bottom.r(), right.x - GAP);
}

#[test]
fn look_applies_colorblind_and_contrast_options() {
    let orig = crate::state::options().appearance.clone();
    set(|s| {
        s.appearance.contrast_scrollbars = true;
        s.appearance.red_green_vision = true;
    });
    let base = Theme::DARK;
    let themed = look(base);
    let (added, modified) = gutter(true);
    set(|s| s.appearance = orig);
    assert_ne!(themed.scrollbar_thumb, base.scrollbar_thumb);
    assert_ne!(themed.success, base.success);
    assert_eq!((added, modified), (0x3f7fd0ff, 0xa37a2cff));
}
