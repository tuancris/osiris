use super::*;
use crate::win::gfx::Gfx;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

fn moved(old: &str, new: &str, line: usize) -> Option<usize> {
    map_lines(&Rope::from_str(old), &Rope::from_str(new), &BTreeSet::from([line]))[0].1
}

#[test]
fn lines_follow_their_text() {
    let old = "a\nb\nc\nd";
    assert_eq!(moved(old, "x\ny\na\nb\nc\nd", 2), Some(4), "inserted above");
    assert_eq!(moved(old, "a\nb\nc\nx\nd", 2), Some(2), "inserted below");
    assert_eq!(moved(old, "a\nb\n\nc\nd", 2), Some(3), "Enter at the start of the line");
    assert_eq!(moved(old, "a\nb\nc\n\nd", 2), Some(2), "Enter at its end");
    assert_eq!(moved(old, "b\nc\nd", 2), Some(1), "deleted above");
    assert_eq!(moved(old, "a\nb\nd", 2), None, "the line was deleted");
    assert_eq!(moved(old, "a\nb\nc + 1\nd", 2), Some(2), "edited");
    assert_eq!(moved(old, "a\nc\nb\nd", 2), Some(1), "moved up");
    assert_eq!(moved("a\n  b\n", "a\n    b\n", 1), Some(1), "indented");
    assert_eq!(moved("a\nb", "a\nb\n", 1), Some(1), "last line gets a newline");
    assert_eq!(moved("a\r\nb\r\n", "a\nb\n", 1), Some(1), "other line separators");
}

#[test]
fn looks() {
    let p = |f: fn(&mut bp::Props)| { let mut p = bp::Props::default(); f(&mut p); p };
    assert_eq!(look_of(&p(|_| {}), None, false), Look::Normal);
    assert_eq!(look_of(&p(|_| {}), Some(true), false), Look::Verified);
    assert_eq!(look_of(&p(|_| {}), Some(false), false), Look::Unverified);
    assert_eq!(look_of(&p(|_| {}), None, true), Look::Muted);
    assert_eq!(look_of(&p(|p| p.enabled = false), None, true), Look::Disabled);
    assert_eq!(look_of(&p(|p| p.suspend = false), None, false), Look::Log);
    assert_eq!(look_of(&p(|p| p.hit = "3".into()), Some(true), false), Look::Conditional);
}

/// Gutter clicks, the popover and the dialog with real mouse and key events.
/// `OSIRIS_SNAPSHOT_DIR` keeps pictures.
#[test]
fn breakpoint_flow() {
    let shots = std::env::var_os("OSIRIS_SNAPSHOT_DIR").map(PathBuf::from);
    let dir = tempfile::tempdir().unwrap();
    let root = PathBuf::from(dir.path().canonicalize().unwrap().to_string_lossy().trim_start_matches(r"\\?\"));
    let file = root.join("models").join("sale_order.py");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "# Đơn hàng\n\ndef total(order, tax):\n    amount = sum(order.lines)\n    amount += tax\n    return amount\n\n\nprint(total([], 1))\n").unwrap();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris breakpoint test"), WS_POPUP, 0, 0, 1280, 800, None, None, None, None).unwrap();
        let mut a = App::new(h, Gfx::new(h, 96.0).unwrap(), true);
        (a.width, a.height, a.active_window) = (1280.0, 800.0, true);
        a.open_project(&root);
        a.open_file(&file);
        a.rehighlight();
        a.paint();
        let lh = a.gfx.line_h;
        let shot = |a: &mut App, n: &str| { a.paint(); a.paint(); if let Some(d) = &shots { std::fs::create_dir_all(d).unwrap(); a.snapshot(&d.join(n)).unwrap() } };
        let press = |a: &mut App, x: f32, y: f32| { a.last_click.3 = 0; a.last_click.1 = -99.0; a.on_mouse_down(x, y); a.on_mouse_up(x, y); a.paint() };
        let gutter = |a: &App, line: usize| (a.editor_rect.x + 12.0, a.hit_rect(Hit::EditorText).y + (line as f32 + 0.5) * lh);
        let lines = |a: &App| a.ide.breakpoints.get(&file).cloned().unwrap_or_default().into_iter().collect::<Vec<_>>();
        let click = |a: &mut App, id: u32| {
            a.paint();
            let r = a.hit_rect(Hit::Dialog(id));
            assert!(r.w > 0.0, "{id} is not on screen");
            press(a, r.x + r.w.min(20.0) / 2.0, r.y + r.h / 2.0);
        };
        let typed = |a: &mut App, s: &str| s.chars().for_each(|c| assert!(a.on_char(c), "{c}"));
        // Comment-only and blank lines take no breakpoint; code does.
        for l in [0, 1, 3] {
            let (x, y) = gutter(&a, l);
            press(&mut a, x, y);
        }
        assert_eq!(lines(&a), [3]);
        // It follows the code, also through undo, and keeps its properties.
        a.doc_mut().unwrap().doc.caret = 0;
        a.doc_mut().unwrap().doc.anchor = 0;
        a.doc_mut().unwrap().doc.insert("import os\n", crate::model::editor::EditKind::Other);
        a.rehighlight();
        assert_eq!(lines(&a), [4]);
        assert_eq!(bp::load(&root).get(&file), Some(&BTreeSet::from([4])), "saved with the project");
        a.doc_mut().unwrap().doc.undo();
        a.rehighlight();
        a.paint();
        assert_eq!(lines(&a), [3]);
        // Middle click disables.
        let (x, y) = gutter(&a, 3);
        assert!(a.on_middle_down(x, y));
        assert!(!bp::props(&file, 3).enabled);
        a.on_middle_down(x, y);
        // Popover: a condition typed there is kept when it is dismissed by a click outside.
        a.breakpoint_popover(file.clone(), 3, x + 10.0, y);
        a.paint();
        typed(&mut a, "tax > 0");
        shot(&mut a, "breakpoint-popover.png");
        press(&mut a, 1200.0, 60.0);
        assert!(a.dialog.is_none());
        assert_eq!(bp::props(&file, 3).condition, "tax > 0");
        assert_eq!(bp::load(&root).len(), 1);
        assert!(a.ide.bp_edited.is_empty());
        // "More" opens the dialog on the same breakpoint.
        a.toggle_breakpoint_at(8);
        a.breakpoint_popover(file.clone(), 3, x + 10.0, y);
        click(&mut a, MORE);
        assert_eq!(a.dialog.as_ref().map(|d| d.title()).as_deref(), Some("Breakpoints"));
        click(&mut a, LOG_ON);
        typed(&mut a, "amount");
        click(&mut a, ONCE);
        let p = bp::props(&file, 3);
        assert!(p.temporary && p.log == "amount" && p.condition == "tax > 0", "{p:?}");
        shot(&mut a, "breakpoints.png");
        // The check box of the second row, its selection, then Delete.
        click(&mut a, CHECK + 2);
        assert!(!bp::props(&file, 8).enabled);
        let r = a.hit_rect(Hit::Dialog(ROW + 2));
        press(&mut a, r.x + r.w - 40.0, r.y + 12.0);
        a.on_key(VK_DELETE.0);
        assert_eq!(lines(&a), [3]);
        click(&mut a, GO);
        assert!(a.dialog.is_none());
        assert_eq!(a.doc().map(|d| d.doc.line_col(d.doc.caret).0), Some(3));
        // Another project has its own breakpoints; coming back restores them.
        let other = tempfile::tempdir().unwrap();
        a.open_project(other.path());
        assert!(a.ide.breakpoints.is_empty());
        a.open_project(&root);
        assert_eq!(lines(&a), [3]);
        // Usages: only what the server reported is marked, and only while the text matches.
        a.open_file(&file);
        a.rehighlight();
        a.goto(&file, 3, 5);
        a.paint();
        let v = a.doc().unwrap().doc.version;
        a.usages_answer(file.clone(), v, vec![([(3, 4), (3, 10)], true), ([(4, 4), (4, 10)], true), ([(5, 11), (5, 17)], false)]);
        shot(&mut a, "usages.png");
        assert_eq!(a.usages_of(&a.doc().unwrap().doc).map(|u| u.len()), Some(3));
        a.goto(&file, 5, 12);
        a.paint();
        assert_eq!(a.usages_of(&a.doc().unwrap().doc).map(|u| u.len()), Some(3), "kept while moving between usages");
        a.goto(&file, 2, 11);
        a.paint();
        assert!(a.usages_of(&a.doc().unwrap().doc).is_none());
        a.highlight_usages();
        a.goto(&file, 0, 0);
        a.paint();
        assert!(a.usages_of(&a.doc().unwrap().doc).is_some_and(|u| u.len() == 2), "Highlight Usages stays");
        a.on_key(VK_ESCAPE.0);
        assert!(a.usages_of(&a.doc().unwrap().doc).is_none());
        a.remove_breakpoint(&file, 3);
        let _ = DestroyWindow(h);
    }
}
