use super::*;
use crate::model::lsp::TextEdit;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

fn doc(text: &str) -> Document {
    let caret = text.chars().position(|c| c == '|').unwrap();
    let mut d = Document::from_text(None, &text.replacen('|', "", 1));
    (d.caret, d.anchor) = (caret, caret);
    d
}

fn item(name: &str, kind: u8) -> Completion {
    Completion { label: name.into(), insert: name.into(), filter: name.into(), kind, ..Default::default() }
}

/// The text after accepting `i`, with `|` at the caret.
fn accept(text: &str, i: &Completion, start: usize, replace: bool) -> String {
    let mut d = doc(text);
    let ins = insertion(&d, i, start, replace, true);
    d.replace_ranges(&ins.edits);
    let caret = ins.at + ins.expanded.stops[0][0].1;
    let mut s = d.rope.to_string();
    let b = s.char_indices().nth(caret).map_or(s.len(), |c| c.0);
    s.insert(b, '|');
    s
}

#[test]
fn accepting_inserts_or_replaces() {
    assert_eq!(accept("x = na|me", &item("names", 6), 4, false), "x = names|me");
    assert_eq!(accept("x = na|me", &item("names", 6), 4, true), "x = names|");
    // Vietnamese text before the word: offsets are chars, not bytes.
    assert_eq!(accept("s = 'Đơn'; na|", &item("names", 6), 11, false), "s = 'Đơn'; names|");
}

#[test]
fn parentheses_only_where_a_call_makes_sense() {
    let mut f = item("write", 2);
    f.params = "(self, vals)".into();
    assert_eq!(accept("a.wr|", &f, 2, false), "a.write(|)");
    assert_eq!(accept("a.wr|(x)", &f, 2, false), "a.write|(x)");
    assert_eq!(accept("from a import wr|", &f, 14, false), "from a import write|");
    assert_eq!(accept("@wr|", &f, 1, false), "@write|");
    f.params = "()".into();
    assert_eq!(accept("a.wr|", &f, 2, false), "a.write()|");
}

#[test]
fn an_import_above_moves_the_caret_along() {
    let mut c = item("OrderedDict", 7);
    c.additional = vec![TextEdit { start: (0, 0), end: (0, 0), text: "from collections import OrderedDict\n".into() }];
    assert_eq!(accept("x = Ord|", &c, 4, false), "from collections import OrderedDict\nx = OrderedDict|");
}

#[test]
fn every_caret_gets_the_word() {
    let mut d = doc("na|\nna\n");
    d.extra = vec![Caret::at(5)];
    let ins = insertion(&d, &item("name", 6), 0, false, true);
    d.replace_ranges(&ins.edits);
    assert_eq!(d.rope.to_string(), "name\nname\n");
}

#[test]
fn words_of_the_file() {
    let d = doc("alpha beta alpha 12ab be|");
    let w: Vec<_> = words(&d, 22).into_iter().map(|c| c.label).collect();
    assert_eq!(w, ["alpha", "beta"]);
}

/// Typing, the list, docs, snippets, hover card and quick fixes against a real server: a folder
/// with `ty.exe` in `OSIRIS_TEST_TY`. `OSIRIS_SNAPSHOT_DIR` keeps pictures.
#[test]
#[ignore = "needs ty in OSIRIS_TEST_TY"]
fn assist_flow() {
    let bin = std::env::var("OSIRIS_TEST_TY").expect("OSIRIS_TEST_TY");
    unsafe { std::env::set_var("PATH", std::env::join_paths(std::iter::once(PathBuf::from(&bin)).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap()))).unwrap()) };
    let shots = std::env::var_os("OSIRIS_SNAPSHOT_DIR").map(PathBuf::from);
    if let Some(d) = &shots {
        std::fs::create_dir_all(d).unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let root = PathBuf::from(dir.path().canonicalize().unwrap().to_string_lossy().trim_start_matches(r"\\?\"));
    let file = root.join("sale.py");
    let src = "class Order:\n    \"\"\"Đơn hàng.\"\"\"\n\n    def confirm(self, date: str, force: bool = False) -> bool:\n        \"\"\"Xác nhận **đơn hàng**.\"\"\"\n        return force\n\n    def cancel(self) -> None:\n        pass\n\n\norder = Order()\nbad = undefined_name\n";
    std::fs::write(&file, src).unwrap();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris assist test"), WS_POPUP, 0, 0, 1280, 800, None, None, None, None).unwrap();
        let mut a = App::new(h, super::super::gfx::Gfx::new(h, 96.0).unwrap(), true);
        (a.width, a.height, a.active_window) = (1280.0, 800.0, true);
        a.project = Some(root.clone());
        a.open_file(&file);
        a.focus = Focus::Editor;
        fn until(a: &mut App, what: &str, f: impl Fn(&App) -> bool) {
            for _ in 0..1000 {
                a.poll_ide();
                a.paint();
                if f(a) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            panic!("{what}: failed={:?} comp={:?} diags={:?}", a.ide.lsp_failed, a.ide.comp.as_ref().map(|c| c.shown.len()), a.ide.diags);
        }
        let shot = |a: &mut App, n: &str| {
            if let Some(d) = &shots {
                a.paint();
                a.snapshot(&d.join(n)).unwrap()
            }
        };
        let text = |a: &App| a.doc().unwrap().doc.rope.to_string();
        let picked = |a: &App| a.ide.comp.as_ref().and_then(|c| Some(c.items[*c.shown.get(c.sel)?].label.clone())).unwrap_or_default();
        until(&mut a, "diagnostics", |a| a.ide.diags.get(&a.docs[a.active].doc.path.clone().unwrap()).is_some_and(|d| !d.is_empty()));

        // The problem card under the mouse, with the server's quick fixes.
        a.paint();
        let line = "bad = undefined_name";
        let row = src.lines().position(|l| l == line).unwrap();
        let (x, y) = (a.text_x + a.gfx.measure("bad = unde", Font::Code), a.editor_rect.y + a.gfx.line_h * (row as f32 + 0.5));
        a.on_mouse_move(x, y);
        a.hover_fire();
        assert!(a.mouse_hover.as_ref().is_some_and(|h| !h.diags.is_empty()), "{:?}", a.ide.diags);
        until(&mut a, "quick fixes", |a| a.mouse_hover.as_ref().is_some_and(|h| !h.fixes.is_empty()));
        until(&mut a, "hover answer", |a| a.mouse_hover.as_ref().is_some_and(|h| h.md.is_some()));
        assert_eq!(a.mouse_hover.as_ref().unwrap().md.as_deref(), Some(""), "no card for an unknown type");
        shot(&mut a, "assist-problem.png");
        assert!(a.hit_rect(Hit::Assist(FIX)).w > 0.0 && a.hit_rect(Hit::HoverPopup).y > y);
        a.mouse_hover = None;

        // `order.` lists the members; typing narrows them; Enter inserts a call.
        a.doc_mut().unwrap().doc.doc_end(false);
        for c in "order.".chars() {
            a.on_char(c);
        }
        until(&mut a, "members", |a| a.ide.comp.is_some());
        shot(&mut a, "assist-members.png");
        for c in "conf".chars() {
            a.on_char(c);
        }
        until(&mut a, "narrowed", |a| a.ide.comp.is_some());
        assert_eq!(picked(&a), "confirm");
        until(&mut a, "documentation", |a| a.ide.comp.as_ref().is_some_and(|c| c.items[c.shown[c.sel]].doc.contains("Xác nhận")));
        assert_eq!(a.hit_rect(Hit::Assist(DOCS)).w, 0.0, "the panel is off until asked for, as in OpenIDEA");
        a.toggle_completion_docs();
        a.paint();
        let saved = ide_workspace::settings::SettingsStore::load(&crate::win::settings::form::config_dir(), None);
        assert!(saved.effective().editor.completion.show_documentation, "the choice is saved");
        assert!(a.hit_rect(Hit::Assist(DOCS)).w > 0.0);
        shot(&mut a, "assist-docs.png");
        a.on_key(VK_RETURN.0);
        assert!(text(&a).ends_with("order.confirm()"), "{}", text(&a));
        let d = &a.doc().unwrap().doc;
        assert_eq!(d.caret, d.rope.len_chars() - 1);

        // Quick Documentation at the caret.
        let at = text(&a).find("confirm").map(|b| text(&a)[..b].chars().count() + 2).unwrap();
        let od = a.doc_mut().unwrap();
        (od.doc.caret, od.doc.anchor) = (at, at);
        a.quick_doc();
        until(&mut a, "quick doc", |a| a.ide.hover.is_some());
        assert!(a.ide.hover.as_ref().unwrap().contains("Xác nhận"));
        shot(&mut a, "assist-quickdoc.png");
        assert!(a.ide.signature.is_none());
        a.ide.hover = None;

        // The caret on `confirm` marks its definition and the call.
        a.paint();
        a.usages_fire();
        until(&mut a, "usages", |a| a.usages_of(&a.doc().unwrap().doc).is_some_and(|u| u.len() == 2));
        shot(&mut a, "assist-usages.png");

        // A breakpoint's condition completes with the names in scope at its line.
        let line = text(&a).lines().position(|l| l.trim() == "return force").unwrap();
        let before = a.ide.diags.len();
        a.add_breakpoint(&file, line, |_| {});
        a.breakpoint_popover(file.clone(), line, 300.0, 300.0);
        for c in "forc".chars() {
            assert!(a.with_dialog(|d, a| d.char(a, c)).unwrap());
        }
        until(&mut a, "condition", |a| a.dbg.expr.open());
        shot(&mut a, "breakpoint-condition.png");
        a.on_key(VK_TAB.0);
        assert_eq!(crate::model::bp::props(&file, line).condition, "force");
        for c in " and self.can".chars() {
            assert!(a.with_dialog(|d, a| d.char(a, c)).unwrap());
        }
        until(&mut a, "member in the condition", |a| a.dbg.expr.open());
        a.on_key(VK_RETURN.0);
        assert!(a.dialog.is_some(), "Enter picks from the list and keeps the popover");
        assert_eq!(crate::model::bp::props(&file, line).condition, "force and self.cancel");
        a.close_dialog();
        // The copy the server saw left nothing behind, on disk or in Problems.
        assert_eq!((a.ide.diags.len(), std::fs::read_dir(&root).unwrap().count()), (before, 1));
        let _ = DestroyWindow(h);
    }
}
