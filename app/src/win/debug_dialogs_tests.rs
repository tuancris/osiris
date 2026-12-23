use super::*;
use crate::model::dap::Dap;
use crate::win::app::Focus;
use crate::win::debug_view::{EVAL, Pane, REPL};
use crate::win::expr::PANEL_ROW;
use crate::win::tools::Tool;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const SCRIPT: &str = "import numpy as np\nimport pandas as pd\n\n\nclass Order:\n    def __init__(self):\n        self.name = 'SO001'\n        self.lines = [10, 20]\n        self._cache = {}\n\n    def confirm(self):\n        return True\n\n\ndef report(order):\n    df = pd.DataFrame({f'cột_{i}': range(i, i + 250) for i in range(40)})\n    df.insert(0, 'khách', [f'Công ty \"{i}\"' for i in range(250)])\n    totals = df['cột_1'].head(5)\n    grid = np.arange(12).reshape(3, 4)\n    cube = np.zeros((2, 2, 2))\n    amount = 5\n    df = df.head(3)\n    return len(df)\n\n\nreport(Order())\n";

/// Completion, Evaluate and View as Table against a real debugpy session. `OSIRIS_TEST_PYTHON`
/// needs debugpy, numpy and pandas; `OSIRIS_SNAPSHOT_DIR` keeps pictures.
#[test]
#[ignore = "needs debugpy and pandas in OSIRIS_TEST_PYTHON"]
fn debug_expressions_flow() {
    let py = PathBuf::from(std::env::var_os("OSIRIS_TEST_PYTHON").expect("OSIRIS_TEST_PYTHON"));
    let shots = std::env::var_os("OSIRIS_SNAPSHOT_DIR").map(PathBuf::from);
    if let Some(d) = &shots { std::fs::create_dir_all(d).unwrap() }
    let dir = tempfile::tempdir().unwrap();
    let root = PathBuf::from(dir.path().canonicalize().unwrap().to_string_lossy().trim_start_matches(r"\\?\"));
    let file = root.join("report.py");
    std::fs::write(&file, SCRIPT).unwrap();
    crate::state::set("debug.watches", "[]");
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris debug test"), WS_POPUP, 0, 0, 1440, 900, None, None, None, None).unwrap();
        let mut a = App::new(h, crate::win::gfx::Gfx::new(h, 96.0).unwrap(), true);
        (a.width, a.height, a.bottom_h) = (1440.0, 900.0, 380.0);
        a.active_window = true;
        a.project = Some(root.clone());
        a.open_file(&file);
        let stop = SCRIPT.lines().position(|l| l.contains("amount = 5")).unwrap();
        a.ide.breakpoints = BTreeMap::from([(file.clone(), BTreeSet::from([stop]))]);
        let d = Dap::start_python(&py, &file, &[], &root, a.ide.breakpoints.clone(), Arc::new(|| {})).unwrap();
        a.install_debug(d);
        a.bottom_tool = Some(Tool::Debug);
        fn until(a: &mut App, what: &str, f: impl Fn(&mut App) -> bool) {
            for _ in 0..1500 {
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
            assert_eq!(a.hit_at(x, y), Some(h), "covered");
            (a.last_click.3, a.last_click.1) = (0, -99.0);
            a.on_mouse_down(x, y);
            a.on_mouse_up(x, y);
        };
        let shot = |a: &mut App, n: &str| if let Some(d) = &shots { a.paint(); a.snapshot(&d.join(n)).unwrap() };
        let none = Mods { ctrl: false, shift: false, alt: false };
        let ctrl = Mods { ctrl: true, shift: false, alt: false };
        let typed = |a: &mut App, s: &str| s.chars().for_each(|c| assert!(a.debug_char(c), "{c}"));
        until(&mut a, "locals", |a| a.ide.var_keys.iter().any(|k| k == "Locals/cube"));

        // Members after a dot, narrowed by typing; Enter inserts and does not evaluate.
        click(&mut a, Hit::Dbg(EVAL));
        typed(&mut a, "order.");
        until(&mut a, "members", |a| a.dbg.expr.open());
        shot(&mut a, "expr-members.png");
        typed(&mut a, "con");
        a.paint();
        assert!(a.dbg.expr.open());
        assert!(a.debug_key(VK_RETURN.0, &none));
        assert!(a.dbg.eval.text.starts_with("order.confirm"), "{}", a.dbg.eval.text);
        assert!(!a.dbg.expr.open() && a.ide.dap.as_ref().unwrap().eval.is_none());
        // Escape closes the list and keeps the field; Ctrl+Space opens it again; a click picks.
        a.dbg.eval.set("");
        typed(&mut a, "tot");
        until(&mut a, "locals list", |a| a.dbg.expr.open());
        assert!(a.debug_key(VK_ESCAPE.0, &none) && a.dbg.pane == Pane::Eval && a.focus == Focus::Panel(Tool::Debug) && !a.dbg.expr.open());
        assert!(a.debug_key(VK_SPACE.0, &ctrl));
        until(&mut a, "asked again", |a| a.dbg.expr.open());
        click(&mut a, Hit::Dbg(PANEL_ROW));
        assert_eq!((a.dbg.eval.text.as_str(), a.dbg.pane), ("totals", Pane::Eval));
        // The console prompt completes too, and the list opens above it.
        click(&mut a, Hit::DebugConsole(true));
        click(&mut a, Hit::Dbg(REPL));
        typed(&mut a, "order.li");
        until(&mut a, "prompt", |a| a.dbg.expr.open());
        assert!(a.hit_rect(Hit::Dbg(PANEL_ROW)).b() <= a.hit_rect(Hit::Dbg(REPL)).y + 1.0);
        shot(&mut a, "expr-console.png");
        assert!(a.debug_key(VK_TAB.0, &none));
        assert_eq!(a.dbg.repl.text, "order.lines");
        a.dbg.repl.set("");
        click(&mut a, Hit::DebugConsole(false));

        // Evaluate: completion with Tab, a result tree, a statement that changes a variable.
        a.dbg.history.clear();
        a.evaluate_dialog(false);
        let dtyped = |a: &mut App, s: &str| s.chars().for_each(|c| assert!(a.with_dialog(|d, a| d.char(a, c)).unwrap()));
        let dkey = |a: &mut App, k: VIRTUAL_KEY| a.with_dialog(|d, a| d.key(a, k.0, &none)).unwrap();
        let field = |a: &mut App| a.with_dialog(|d, _| d.as_any().downcast_mut::<Evaluate>().unwrap().field.text.clone()).unwrap();
        a.with_dialog(|d, _| d.as_any().downcast_mut::<Evaluate>().unwrap().field.set(""));
        dtyped(&mut a, "orde"); // `ord` is a builtin
        until(&mut a, "dialog list", |a| a.dbg.expr.open());
        shot(&mut a, "evaluate-completion.png");
        a.on_key(VK_TAB.0);
        assert_eq!(field(&mut a), "order");
        assert!(dkey(&mut a, VK_RETURN));
        until(&mut a, "result", |a| a.hit_rect(Hit::Dialog(ARROWS)).w > 0.0);
        click(&mut a, Hit::Dialog(ARROWS));
        until(&mut a, "children", |a| a.debug_rows().iter().any(|r| r.key == "#eval/lines"));
        shot(&mut a, "evaluate-result.png");
        assert_eq!(a.ide.dap.as_ref().unwrap().expr_for_key("#eval/lines/0").as_deref(), Some("order.lines[0]"));
        a.with_dialog(|d, _| d.as_any().downcast_mut::<Evaluate>().unwrap().field.set("amount = 77"));
        assert!(dkey(&mut a, VK_RETURN));
        // `amount` is assigned after the breakpoint, so the statement created it.
        until(&mut a, "assignment", |a| a.debug_rows().iter().any(|r| r.key == "Locals/amount" && r.value == "77"));
        // Up walks the history.
        assert!(dkey(&mut a, VK_UP) && dkey(&mut a, VK_UP));
        assert_eq!(field(&mut a), "order");
        a.close_dialog();
        a.debug_focus(Pane::Vars);

        // View as Table from the link of the row.
        until(&mut a, "locals still there", |a| a.ide.var_keys.iter().any(|k| k == "Locals/df"));
        shot(&mut a, "table-links.png");
        let at = |a: &App, k: &str| a.ide.var_keys.iter().position(|x| x == k).unwrap();
        let i = at(&a, "Locals/df");
        let row = a.debug_rows()[i].ty.clone();
        assert_eq!(row, "DataFrame");
        a.debug_var_show(i, false);
        fn table<T>(a: &mut App, f: impl FnOnce(&mut Table) -> T) -> T { a.with_dialog(|d, _| f(d.as_any().downcast_mut::<Table>().unwrap())).unwrap() }
        fn page(a: &mut App) -> Option<Page> { table(a, |t| match &t.page { Some(Ok(p)) => Some(p.clone()), Some(Err(e)) => panic!("{e}"), None => None }) }
        until(&mut a, "table", |a| page(a).is_some());
        let p = page(&mut a).unwrap();
        assert_eq!((p.rows, p.columns, p.cells.len(), p.headers.len()), (250, 41, ROW_PAGE, COLUMN_PAGE));
        assert_eq!((p.headers[0].as_str(), p.cells[1][0].as_str(), p.headers[1].as_str()), ("khách", "Công ty \"1\"", "cột_0"));
        shot(&mut a, "table-frame.png");
        // The horizontal bar drags the columns.
        let b = a.hit_rect(Hit::Dialog(HBAR));
        assert!(b.w > 0.0);
        a.on_mouse_down(b.x + 5.0, b.y + 6.0);
        a.on_mouse_move(b.r(), b.y + 60.0);
        a.on_mouse_up(b.r(), b.y + 60.0);
        assert!(table(&mut a, |t| t.grid.scroll_x > 100.0));
        shot(&mut a, "table-scrolled.png");
        // Next rows twice reaches the short last page, which has no next.
        for want in ["100", "200"] {
            click(&mut a, Hit::Dialog(NEXT));
            until(&mut a, "next rows", |a| page(a).is_some_and(|p| p.index[0] == want));
        }
        a.paint();
        assert_eq!((page(&mut a).unwrap().cells.len(), a.hit_rect(Hit::Dialog(NEXT)).w), (50, 0.0));
        click(&mut a, Hit::Dialog(NEXT + 2));
        until(&mut a, "next columns", |a| page(a).is_some_and(|p| p.headers.len() == 11));
        // Stepping over `df = df.head(3)` moves back to the page that still exists.
        for _ in 0..2 {
            let v = a.ide.dap.as_ref().unwrap().view;
            assert!(dkey(&mut a, VK_F8));
            until(&mut a, "step", |a| a.ide.dap.as_ref().is_some_and(|d| d.view > v && d.state == State::Stopped));
        }
        until(&mut a, "smaller table", |a| page(a).is_some_and(|p| p.rows == 3 && p.cells.len() == 3));
        // Another expression in the same dialog: an array, and one with too many dimensions.
        let show = |a: &mut App, e: &str| {
            table(a, |t| t.field.set(e));
            assert!(a.with_dialog(|d, a| d.key(a, VK_RETURN.0, &none)).unwrap());
        };
        show(&mut a, "grid * 2");
        until(&mut a, "array", |a| page(a).is_some_and(|p| p.kind == "array" && p.cells[2][3] == "22"));
        shot(&mut a, "table-array.png");
        show(&mut a, "totals");
        until(&mut a, "series", |a| page(a).is_some_and(|p| p.kind == "series" && p.headers == ["cột_1"]));
        for (e, m) in [("cube", "A 3-dimensional array"), ("order", "Not a pandas"), ("nope", "nope")] {
            show(&mut a, e);
            until(&mut a, e, |a| table(a, |t| matches!(&t.page, Some(Err(s)) if s.contains(m))));
        }
        shot(&mut a, "table-error.png");
        a.close_dialog();
        a.debug_cmd(|d| d.resume());
        until(&mut a, "end", |a| !a.debugging());
        let _ = DestroyWindow(h);
    }
}
