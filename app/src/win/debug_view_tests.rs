use super::*;
use crate::model::dap::Dap;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

fn frame(id: i64, name: &str, path: &str) -> Frame {
    Frame { id, name: name.into(), path: (!path.is_empty()).then(|| PathBuf::from(path)), line: 5 }
}

#[test]
fn library_frames_collapse() {
    let root = PathBuf::from("C:/work/odoo");
    let f = [
        frame(1, "create", "C:\\work\\odoo\\addons\\sale.py"),
        frame(2, "call_kw", "C:\\py\\Lib\\site-packages\\x.py"),
        frame(3, "dispatch", "C:\\py\\Lib\\http.py"),
        frame(4, "main", "c:\\Work\\Odoo\\odoo-bin"),
        frame(5, "<module>", ""),
    ];
    use FrameRow::{Frame as F, Hidden};
    assert_eq!(group_frames(&f, Some(&root), 0, false), [F(0, false), Hidden(2), F(3, false), F(4, true)]);
    assert_eq!(group_frames(&f, Some(&root), 2, false), [F(0, false), F(1, true), F(2, true), F(3, false), F(4, true)]);
    assert_eq!(group_frames(&f, Some(&root), 0, true).len(), 5);
    // A virtual environment inside the project is still library code.
    assert!(is_library(&frame(6, "x", "C:/work/odoo/.venv/Lib/site-packages/a.py"), Some(&root)));
    // A folder that merely starts with the project's name is not in it.
    assert!(is_library(&frame(7, "x", "C:/work/odoo2/a.py"), Some(&root)));
}

#[test]
fn values_are_classified_and_unquoted() {
    assert_eq!(value_kind("41", "int"), Some(K::Number));
    assert_eq!(value_kind("-1.5e-3", "float"), Some(K::Number));
    assert_eq!(value_kind("None", "NoneType"), Some(K::Keyword));
    assert_eq!(value_kind("'Đơn hàng'", "str"), Some(K::String));
    assert_eq!(value_kind("b'x'", "bytes"), Some(K::String));
    assert_eq!(value_kind("{'a': 1}", "dict"), None);
    assert_eq!(value_kind("sale.order(1,)", "sale.order"), None);
    assert_eq!(value_kind("<object>", "string"), None);
    assert_eq!(unquote("'a\\nb\\\\c'"), "a\nb\\c");
    assert_eq!(unquote("[1, 2]"), "[1, 2]");
    assert_eq!(unquote("'"), "'");
}

/// The whole window against a real debugpy session, with clicks and keys. Set `OSIRIS_TEST_PYTHON`
/// to an interpreter with debugpy, and `OSIRIS_SNAPSHOT_DIR` to keep pictures.
#[test]
#[ignore = "needs debugpy in OSIRIS_TEST_PYTHON"]
fn debug_window_flow() {
    let py = PathBuf::from(std::env::var_os("OSIRIS_TEST_PYTHON").expect("OSIRIS_TEST_PYTHON"));
    let shots = std::env::var_os("OSIRIS_SNAPSHOT_DIR").map(PathBuf::from);
    if let Some(d) = &shots { std::fs::create_dir_all(d).unwrap() }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let root = PathBuf::from(root.to_string_lossy().trim_start_matches(r"\\?\"));
    let file = root.join("sale_order.py");
    std::fs::write(&file, "import json\n\n\nclass Order:\n    def __init__(self, name):\n        self.name = name\n        self.lines = [10, 20, 30]\n\n\ndef total(order, tax):\n    amount = sum(order.lines)\n    note = 'Ghi chú ' * 200\n    vals = {'amount': amount, 'tax': tax, 'ok': True}\n    amount += 5\n    print('amount', amount)\n    return vals\n\n\norder = Order('SO001')\njson.loads('{}', object_hook=lambda d: total(order, 0.1))\nprint('done')\n").unwrap();
    crate::state::set("debug.watches", "[]");
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris debug test"), WS_POPUP, 0, 0, 1440, 900, None, None, None, None).unwrap();
        let mut a = App::new(h, super::super::gfx::Gfx::new(h, 96.0).unwrap(), true);
        (a.width, a.height, a.bottom_h) = (1440.0, 900.0, 380.0);
        a.active_window = true;
        a.project = Some(root.clone());
        a.open_file(&file);
        a.ide.breakpoints = BTreeMap::from([(file.clone(), BTreeSet::from([13, 14]))]);
        let d = Dap::start_python(&py, &file, &[], &root, a.ide.breakpoints.clone(), Arc::new(|| {})).unwrap();
        a.install_debug(d);
        a.bottom_tool = Some(Tool::Debug);
        fn until(a: &mut App, what: &str, f: impl Fn(&mut App) -> bool) {
            for _ in 0..1000 {
                a.poll_ide();
                a.paint();
                if f(a) { return }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            let d = a.ide.dap.as_ref().unwrap();
            panic!("{what}: {:?} {:?} {:?}", d.state, a.ide.var_keys, d.console.lock().lines.iter().map(|l| l.1.as_str()).collect::<Vec<_>>());
        }
        let click = |a: &mut App, h: Hit| {
            a.paint();
            let r = a.hit_rect(h);
            assert!(r.w > 0.0, "{h:?} is not on screen");
            let (x, y) = (r.x + r.w.min(30.0) / 2.0, r.y + r.h / 2.0);
            a.last_click.3 = 0;
            a.last_click.1 = -99.0;
            a.on_mouse_down(x, y);
            a.on_mouse_up(x, y)
        };
        let typed = |a: &mut App, s: &str| s.chars().for_each(|c| assert!(a.debug_char(c), "{c}"));
        let shot = |a: &mut App, n: &str| if let Some(d) = &shots { a.paint(); a.snapshot(&d.join(n)).unwrap() };
        let none = Mods { ctrl: false, shift: false, alt: false };
        let key = |a: &mut App, k: VIRTUAL_KEY| a.debug_key(k.0, &none);
        let has = |a: &mut App, k: &str| a.ide.var_keys.iter().any(|x| x == k);
        until(&mut a, "locals", |a| has(a, "Locals/vals"));
        assert_eq!(a.ide.dap.as_ref().unwrap().title, "sale_order.py");
        // Locals sit at the top level, without a "Locals" node, and json's frames are folded.
        assert!(!has(&mut a, "Locals") && has(&mut a, "Globals"), "{:?}", a.ide.var_keys);
// debugpy already leaves out library frames (Just My Code), so two are added by hand.
        for i in [1, 2] { a.ide.dap.as_mut().unwrap().frames.insert(i, frame(-1, "decode", "C:/Python/Lib/json/decoder.py")) }
        assert!(a.frame_rows().contains(&FrameRow::Hidden(2)), "{:?}", a.frame_rows());
        // Expand by the arrow, then walk with the keyboard.
        let at = |a: &App, k: &str| a.ide.var_keys.iter().position(|x| x == k).unwrap_or_else(|| panic!("{k}: {:?}", a.ide.var_keys));
        let i = at(&a, "Locals/order");
        click(&mut a, Hit::DebugVarArrow(i));
        until(&mut a, "children", |a| has(a, "Locals/order/lines"));
        assert!(key(&mut a, VK_DOWN));
        assert_ne!(a.dbg.sel.as_deref(), Some("Locals/order"));
        assert!(key(&mut a, VK_LEFT) && key(&mut a, VK_LEFT));
        // Evaluate, then keep the expression as a watch.
        click(&mut a, Hit::Dbg(EVAL));
        typed(&mut a, "amount * 2");
        shot(&mut a, "debug-typing.png");
        assert!(key(&mut a, VK_RETURN));
        until(&mut a, "evaluation", |a| a.debug_rows().iter().any(|r| r.key == "#eval" && r.value == "120"));
        a.paint();
        click(&mut a, Hit::Dbg(ADD_WATCH));
        until(&mut a, "watch", |a| a.debug_rows().iter().any(|r| r.key == "#watch0" && r.value == "120"));
        assert_eq!(saved_watches(), ["amount * 2"]);
        // Set Value from the keyboard.
        a.paint();
        let i = at(&a, "Locals/tax");
        click(&mut a, Hit::DebugVar(i));
        assert!(key(&mut a, VK_F2));
        assert_eq!(a.dbg.pane, Pane::Edit);
        typed(&mut a, "7");
        shot(&mut a, "debug-set-value.png");
        assert!(key(&mut a, VK_RETURN));
        until(&mut a, "set value", |a| a.debug_rows().iter().any(|r| r.key == "Locals/tax" && r.value == "7"));
        // A long string opens whole.
        let i = at(&a, "Locals/note");
        click(&mut a, Hit::DebugVarShow(i));
        until(&mut a, "value dialog", |a| a.dialog.is_some());
        let len = a.with_dialog(|d, _| d.as_any().downcast_mut::<ValueDialog>().unwrap().text.chars().count()).unwrap();
        assert_eq!(len, 1600);
        shot(&mut a, "debug-value.png");
        a.close_dialog();
        // Library frames unfold; the arrows change the frame and its variables.
        let folded = a.frame_rows().len();
        click(&mut a, Hit::Dbg(HIDDEN));
        assert!(a.frame_rows().len() > folded);
        shot(&mut a, "debug-all-frames.png");
        a.dbg.show_all = false;
        a.ide.dap.as_mut().unwrap().frames.drain(1..3);
        click(&mut a, Hit::DebugFrame(0));
        assert!(key(&mut a, VK_DOWN));
        assert_ne!(a.ide.dap.as_ref().unwrap().frame, 0);
        assert!(key(&mut a, VK_UP));
        assert_eq!(a.ide.dap.as_ref().unwrap().frame, 0);
        until(&mut a, "locals again", |a| has(a, "Locals/vals"));
        shot(&mut a, "debug-variables.png");
        // The toolbar button steps over; the changed value is marked and the watch follows.
        assert!(matches!(click(&mut a, Hit::Dbg(B_OVER)), super::super::input::Command::Action(Action::Cmd("debug.over"))));
        a.debug_cmd(|d| d.step_over());
        assert_eq!(a.hit_rect(Hit::Dbg(B_OVER)).w > 0.0, true);
        until(&mut a, "step", |a| a.debug_rows().iter().any(|r| r.key == "Locals/amount" && r.value == "65" && r.changed));
        until(&mut a, "watch after step", |a| a.debug_rows().iter().any(|r| r.key == "#watch0" && r.value == "130"));
        shot(&mut a, "debug-stepped.png");
        // Tooltips name the icons.
        a.paint();
        let r = a.hit_rect(Hit::Dbg(B_INTO));
        a.on_mouse_move(r.x + 5.0, r.y + 5.0);
        std::thread::sleep(std::time::Duration::from_millis(TIP_MS as u64 + 30));
        shot(&mut a, "debug-tooltip.png");
        // Panes scroll and the splitter drags.
        a.debug_wheel(1400.0, 4.0);
        a.bottom_h = 200.0;
        a.paint();
        assert!(a.dbg.scroll[1] > 0.0);
        a.debug_press(VARS_BAR, 0.0, a.dbg.thumb[1].0 + 2.0, 1);
        a.debug_drag(0.0, 2000.0);
        assert!((a.dbg.scroll[1] - a.dbg.thumb[1].2).abs() < 1.0);
        a.drag = Drag::None;
        a.bottom_h = 380.0;
        let (split, r) = (a.dbg.split, a.hit_rect(Hit::Dbg(SPLIT)));
        a.on_mouse_down(r.x + 3.0, r.y + 60.0);
        a.on_mouse_move(r.x + 103.0, r.y + 60.0);
        a.on_mouse_up(r.x + 103.0, r.y + 60.0);
        assert!(a.dbg.split > split);
        // Mute stops sending breakpoints and can be undone.
        a.debug_view_cmd("debugview.mute");
        assert!(crate::model::bp::muted());
        a.debug_view_cmd("debugview.mute");
        // Console prompt.
        click(&mut a, Hit::DebugConsole(true));
        click(&mut a, Hit::Dbg(REPL));
        typed(&mut a, "order.name");
        assert!(key(&mut a, VK_RETURN));
        until(&mut a, "prompt", |a| a.ide.dap.as_ref().unwrap().console.lock().lines.iter().any(|l| l.1.contains("'SO001'")));
        shot(&mut a, "debug-console.png");
        a.debug_cmd(|d| d.resume());
        until(&mut a, "end", |a| !a.debugging());
        shot(&mut a, "debug-ended.png");
        // Watches outlive the session, and closing the tab leaves the empty state.
        assert_eq!(saved_watches(), ["amount * 2"]);
        click(&mut a, Hit::DebugClose(usize::MAX));
        assert!(a.ide.dap.is_none());
        a.theme = crate::theme::Theme::by_id("light");
        shot(&mut a, "debug-empty-light.png");
        let _ = DestroyWindow(h);
    }
}
