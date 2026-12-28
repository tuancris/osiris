use super::*;
use crate::model::tests::MARK;
use crate::win::gfx::Gfx;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

fn app(root: &Path) -> App {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("tests"), WS_POPUP, 0, 0, 1280, 800, None, None, None, None).unwrap();
        let mut a = App::new(h, Gfx::new(h, 96.).unwrap(), true);
        (a.width, a.height) = (1280., 800.);
        a.project = Some(root.into());
        a.bottom_tool = Some(Tool::Run);
        a.bottom_h = 360.;
        a.active_window = true;
        a.con.test.filters = Some(Filters { passed: false, ignored: true, sort: 0 });
        a
    }
}

fn paint(a: &mut App) {
    a.hits.clear();
    a.paint();
}

fn click(a: &mut App, h: Hit) {
    let r = a.hit_rect(h);
    assert!(r.w > 0., "{h:?} is not on screen");
    // Right of a tree row's arrow, inside a button.
    let (x, y) = (r.x + (r.w * 0.6), r.y + r.h / 2.);
    assert_eq!(a.hit_at(x, y), Some(h));
    a.on_mouse_down(x, y);
    a.on_mouse_up(x, y);
    paint(a);
}

fn names(a: &mut App) -> Vec<String> {
    let nodes: Vec<usize> = a.con.test.rows.iter().map(|r| r.node).collect();
    a.with_tests(|t| nodes.iter().map(|&n| t.tree.nodes[n].name.clone()).collect()).unwrap()
}

fn row(a: &mut App, name: &str) -> Hit {
    let i = names(a).iter().position(|n| n == name).unwrap_or_else(|| panic!("no row {name}"));
    Hit::Test(ROW + a.con.test.rows[i].node as u32)
}

fn wait(a: &mut App) {
    let t = std::time::Instant::now();
    while a.runner.is_running() {
        assert!(t.elapsed().as_secs() < 60, "the run did not end");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    paint(a);
}

fn text(a: &App) -> String {
    a.with_console(|_, l| l.iter().map(|l| l.1.as_str()).collect::<Vec<_>>().join("\n")).unwrap()
}

#[test]
fn summary_and_names() {
    let c = |failed, passed, skipped, total| Counts { failed, passed, skipped, total };
    assert_eq!(summary(c(1, 5, 0, 6), true, Some(120.)), "Tests failed: 1, passed: 5 of 6 – 120 ms");
    assert_eq!(summary(c(0, 2, 1, 6), true, None), "Stopped. Tests passed: 2, ignored: 1 of 6");
    assert_eq!(summary(c(0, 0, 0, 6), false, None), "Waiting for test results…");
    let mut v = ["test_10", "Test_9", "test_a"];
    v.sort_by(|a, b| natural(a, b));
    assert_eq!(v, ["Test_9", "test_10", "test_a"]);
    let text = "class A:\n    def test_x(self): pass\nclass B:\n    def test_xy(self): pass\n    async def test_x(self): pass\n";
    assert_eq!((declaration(text, &["B", "test_x"]), declaration(text, &["A"]), declaration(text, &[])), (4, 0, 0));
}

#[test]
fn tree_clicks_and_keys() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("test_a.py");
    std::fs::write(&file, "class TestA:\n    def test_ok(self):\n        pass\n\n    def test_bad(self):\n        assert 1 == 2\n\ndef test_worse():\n    assert 0\n").unwrap();
    let mut a = app(dir.path());
    // A run without tests keeps the plain console.
    a.runner.console.lock().title = "t".into();
    a.runner.echo(Stream::Out, "hello".into());
    paint(&mut a);
    assert_eq!((a.hit_rect(Hit::Test(AREA)).w, a.hit_rect(Hit::Test(FAILED)).w), (0., 0.));
    let wide = a.hit_rect(Hit::Console).w;

    let mut l: Launch = ("python".into(), vec!["-m".into(), "pytest".into()], dir.path().into(), vec![]);
    a.runner.console.lock().tests = tests::prepare(&mut l).map(Box::new);
    let feed = |a: &App, v: serde_json::Value| { a.runner.console.lock().tests.as_mut().unwrap().feed(Stream::Out, format!("{MARK}{v}")); };
    feed(&a, serde_json::json!({"e":"count","n":4}));
    feed(&a, serde_json::json!({"e":"start","p":["test_a.py","TestA","test_ok"]}));
    paint(&mut a);
    assert_eq!(names(&mut a), ["Test Results", "test_a.py", "TestA", "test_ok"], "a running test is in view");
    feed(&a, serde_json::json!({"e":"end","p":["test_a.py","TestA","test_ok"],"s":"passed","ms":1}));
    feed(&a, serde_json::json!({"e":"end","p":["test_a.py","TestA","test_bad"],"s":"failed","ms":5,"err":"E assert 1 == 2","x":"2","a":"1","f":file,"l":6}));
    feed(&a, serde_json::json!({"e":"end","p":["test_a.py","test_worse"],"s":"failed","ms":9,"err":"E assert 0","f":file,"l":9}));
    feed(&a, serde_json::json!({"e":"end","p":["test_a.py","test_skip"],"s":"skipped"}));
    a.runner.console.lock().tests.as_mut().unwrap().finish(Some(1));
    paint(&mut a);
    assert!(a.hit_rect(Hit::Console).w < wide);
    assert_eq!(names(&mut a), ["Test Results", "test_a.py", "TestA", "test_bad", "test_worse", "test_skip"]);
    click(&mut a, Hit::Test(B_PASSED));
    assert!(names(&mut a).contains(&"test_ok".into()));
    click(&mut a, Hit::Test(B_IGNORED));
    assert!(!names(&mut a).contains(&"test_skip".into()));

    // Selecting shows the test's output, the root shows everything.
    let bad = row(&mut a, "test_bad");
    click(&mut a, bad);
    assert_eq!(text(&a), format!("E assert 1 == 2\n{}", tests::DIFF_LINE));
    assert_eq!(a.focus, Focus::Panel(Tool::Run));
    let Hit::Test(id) = bad else { unreachable!() };
    click(&mut a, Hit::Test(DIFF + id - ROW));
    assert_eq!(a.dialog.as_ref().map(|d| d.title()).as_deref(), Some("Comparison Failure — test_bad"));
    a.close_dialog();
    a.focus = Focus::Panel(Tool::Run);
    paint(&mut a);
    let none = Mods { ctrl: false, shift: false, alt: false };
    let step = Mods { ctrl: true, shift: false, alt: true };
    assert!(a.test_key(VK_DOWN.0, &step));
    paint(&mut a);
    assert_eq!(text(&a), "E assert 0");
    assert!(a.test_key(VK_UP.0, &step) && a.test_key(VK_LEFT.0, &none));
    paint(&mut a);
    assert_eq!(a.with_tests(|t| t.view.sel).map(|n| Hit::Test(ROW + n as u32)), Some(row(&mut a, "TestA")));
    assert!(a.test_key(VK_LEFT.0, &none));
    paint(&mut a);
    assert!(!names(&mut a).contains(&"test_bad".into()), "Left folds the class");
    assert!(a.test_key(VK_RIGHT.0, &none) && a.test_key(VK_HOME.0, &none));
    paint(&mut a);
    assert_eq!(text(&a), "hello");
    // The arrow folds without selecting.
    let r = a.hit_rect(Hit::Test(ROW + 1));
    a.on_mouse_down(r.x + 4. + 16. + 8., r.y + 12.);
    a.on_mouse_up(r.x + 4. + 16. + 8., r.y + 12.);
    paint(&mut a);
    assert_eq!(names(&mut a), ["Test Results", "test_a.py"]);
    click(&mut a, Hit::Test(B_EXPAND));
    click(&mut a, Hit::Test(B_COLLAPSE));
    assert_eq!(names(&mut a), ["Test Results", "test_a.py"]);
    click(&mut a, Hit::Test(B_NEXT));
    assert_eq!(text(&a), format!("E assert 1 == 2\n{}", tests::DIFF_LINE), "Next Failed opens the folded class");
    click(&mut a, Hit::Test(B_SORT));
    assert_eq!(a.menu.as_ref().unwrap().items.len(), 2);
    a.menu = None;
    a.test_command("output.testSort2");
    paint(&mut a);
    assert_eq!(names(&mut a)[2], "test_worse", "slowest first");

    // F4 and double click open the source: the failing line, or a suite's declaration.
    assert!(a.test_key(VK_F4.0, &none));
    let line = |a: &App| a.doc().map(|d| d.doc.line_col(d.doc.caret).0);
    assert_eq!((a.focus, line(&a)), (Focus::Editor, Some(5)));
    paint(&mut a);
    let r = row(&mut a, "test_ok");
    let r = a.hit_rect(r);
    for _ in 0..2 {
        a.on_mouse_down(r.x + r.w * 0.6, r.y + 12.);
        a.on_mouse_up(r.x + r.w * 0.6, r.y + 12.);
    }
    assert_eq!(line(&a), Some(1));
    // The splitter.
    paint(&mut a);
    let (r, before) = (a.hit_rect(Hit::Test(SPLIT)), a.hit_rect(Hit::Test(AREA)).w);
    a.on_mouse_down(r.x + 3., r.b() - 5.);
    a.on_mouse_move(r.x + 63., r.b() - 5.);
    a.on_mouse_up(r.x + 63., r.b() - 5.);
    paint(&mut a);
    assert!((a.hit_rect(Hit::Test(AREA)).w - before - 60.).abs() < 3.);
    // The results stay with the log when another run takes its place.
    a.archive_run();
    a.select_run_tab(1);
    paint(&mut a);
    assert!(a.has_tests() && names(&mut a).len() > 3);
    a.close_run(1, true);
    paint(&mut a);
    assert!(a.con.tests.is_empty());
}

/// Real pytest and unittest runs, with clicks and keys. Set `OSIRIS_TEST_PYTHON` to an interpreter
/// with pytest, and `OSIRIS_SNAPSHOT_DIR` to keep pictures.
#[test]
#[ignore = "needs pytest in OSIRIS_TEST_PYTHON"]
fn live_pytest_and_unittest() {
    let py = PathBuf::from(std::env::var_os("OSIRIS_TEST_PYTHON").expect("OSIRIS_TEST_PYTHON"));
    let shots = std::env::var_os("OSIRIS_SNAPSHOT_DIR").map(PathBuf::from);
    if let Some(d) = &shots { std::fs::create_dir_all(d).unwrap() }
    let shot = |a: &mut App, n: &str| if let Some(d) = &shots { a.snapshot(&d.join(n)).unwrap() };
    let dir = tempfile::tempdir().unwrap();
    let root = PathBuf::from(dir.path().canonicalize().unwrap().to_string_lossy().trim_start_matches(r"\\?\"));
    std::fs::create_dir_all(root.join("tests")).unwrap();
    std::fs::create_dir_all(root.join(".osiris")).unwrap();
    let order = root.join("tests").join("test_order.py");
    std::fs::write(&order, "import time\nimport pytest\n\n\ndef test_total():\n    print('tổng = 42')\n    assert 40 + 2 == 42\n\n\nclass TestOrder:\n    def test_lines(self):\n        time.sleep(1.5)\n\n    def test_names(self):\n        assert ['desk', 'chair'] == ['desk', 'lamp']\n\n    @pytest.mark.parametrize('n', [1, 2, 3])\n    def test_qty(self, n):\n        assert n < 3\n\n\n@pytest.mark.skip(reason='later')\ndef test_refund():\n    pass\n").unwrap();
    let stock = root.join("tests").join("test_stock.py");
    std::fs::write(&stock, "import unittest\n\n\nclass StockCase(unittest.TestCase):\n    def test_move(self):\n        print('moving')\n        self.assertEqual({'qty': 1}, {'qty': 2})\n\n    def test_pick(self):\n        pass\n\n    @unittest.skip('no printer')\n    def test_print(self):\n        pass\n").unwrap();
    crate::state::set("python.interpreter", &py.to_string_lossy());
    let mut a = app(&root);
    a.con.test.filters = Some(Filters { passed: true, ignored: true, sort: 0 });

    // pytest from a run configuration: live, then finished.
    let cfg = |name: &str, kind: &str, values: &[(&str, &str)]| {
        let mut values: crate::model::runtypes::Params = values.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        values.insert("command".into(), py.to_string_lossy().into_owned());
        crate::model::runconfig::RunConfig { id: name.into(), name: name.into(), kind: kind.into(), values, ..Default::default() }
    };
    crate::model::runconfig::save(&root, &[cfg("orders", "pytest", &[("runnerArgs", "-m pytest"), ("target", "tests/test_order.py")]), cfg("stock", "unittest", &[("target", "discover -s tests -p test_st*.py")])]).unwrap();
    a.run_config(0, false);
    let t = std::time::Instant::now();
    loop {
        paint(&mut a);
        let c = a.con.test.counts;
        if a.con.test.rows.iter().any(|r| r.open.is_none() && r.status == Some(Status::Running)) && c.passed == 1 { break }
        assert!(t.elapsed().as_secs() < 30 && a.runner.is_running(), "no live results: {}", text(&a));
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    shot(&mut a, "1-running.png");
    wait(&mut a);
    assert_eq!(a.con.test.counts, Counts { passed: 4, failed: 2, skipped: 1, total: 7 }, "{}", text(&a));
    assert!(!text(&a).contains(MARK) && text(&a).contains("2 failed, 4 passed, 1 skipped"), "{}", text(&a));
    shot(&mut a, "2-pytest.png");
    let r = row(&mut a, "test_total");
    click(&mut a, r);
    assert_eq!(text(&a), "tổng = 42");
    let r = row(&mut a, "test_names");
    click(&mut a, r);
    assert!(text(&a).contains("test_order.py:15") && text(&a).ends_with(tests::DIFF_LINE), "{}", text(&a));
    a.console_scroll = 1e6;
    shot(&mut a, "3-failed.png");
    assert!(a.test_key(VK_F4.0, &Mods { ctrl: false, shift: false, alt: false }));
    assert_eq!(a.doc().map(|d| (d.doc.path.clone().unwrap(), d.doc.line_col(d.doc.caret).0)), Some((order.clone(), 14)));
    paint(&mut a);
    // Rerun Failed Tests, twice: only the failed ones, from the whole command each time.
    for _ in 0..2 {
        click(&mut a, Hit::Test(FAILED));
        wait(&mut a);
        assert_eq!(a.con.test.counts, Counts { passed: 0, failed: 2, skipped: 0, total: 2 }, "{}", text(&a));
    }
    shot(&mut a, "4-rerun-failed.png");
    // Rerun runs the configuration again; Stop ends it in the middle.
    click(&mut a, Hit::BottomRerun);
    let t = std::time::Instant::now();
    while a.con.test.counts.passed == 0 || !a.runner.is_running() {
        assert!(t.elapsed().as_secs() < 30, "{}", text(&a));
        std::thread::sleep(std::time::Duration::from_millis(20));
        paint(&mut a);
    }
    click(&mut a, Hit::BottomStop);
    wait(&mut a);
    assert_eq!(a.con.test.counts, Counts { passed: 1, failed: 0, skipped: 0, total: 7 });
    shot(&mut a, "5-stopped.png");

    // unittest discovery.
    a.run_config(1, false);
    wait(&mut a);
    assert_eq!(a.con.test.counts, Counts { passed: 1, failed: 1, skipped: 1, total: 3 }, "{}", text(&a));
    assert!(text(&a).contains("FAILED (failures=1, skipped=1)"), "{}", text(&a));
    let r = row(&mut a, "test_move");
    click(&mut a, r);
    assert!(text(&a).starts_with("moving\nTraceback"), "{}", text(&a));
    a.set_theme("light");
    shot(&mut a, "6-unittest-light.png");
    a.set_theme("dark");
    for _ in 0..2 {
        click(&mut a, Hit::Test(FAILED));
        wait(&mut a);
        assert_eq!(a.con.test.counts, Counts { passed: 0, failed: 1, skipped: 0, total: 1 }, "{}", text(&a));
    }

    // The gutter: a unittest class runs with unittest, a pytest function with pytest.
    for (file, line, counts, title) in [
        (&stock, 3, Counts { passed: 1, failed: 1, skipped: 1, total: 3 }, "StockCase"),
        (&order, 17, Counts { passed: 2, failed: 1, skipped: 0, total: 3 }, "test_qty"),
    ] {
        a.goto(file, line, 0);
        a.focus = Focus::Editor;
        a.active = a.docs.iter().position(|d| d.doc.path.as_deref() == Some(file.as_path())).unwrap();
        a.doc_mut().unwrap().doc.scroll_line = line as f32 - 2.;
        paint(&mut a);
        let d = &a.doc().unwrap().doc;
        let y = a.hit_rect(Hit::EditorText).y + (d.line_to_row(line) as f32 - d.scroll_line + 0.5) * a.gfx.line_h;
        let x = a.text_x - 5. - super::super::chrome::FOLD - super::super::chrome::BAR - super::super::chrome::ICONS + 8.;
        a.on_mouse_down(x, y);
        a.on_mouse_up(x, y);
        let item = a.menu.as_ref().expect("the gutter menu").items[0].clone();
        a.menu = None;
        let Action::RunTest(l) = item.action else { panic!("{}", item.label) };
        a.run_test_at(l);
        wait(&mut a);
        assert_eq!((a.con.test.counts, a.runner.console.lock().title.as_str()), (counts, title), "{}", text(&a));
        // Rerun works without a saved configuration.
        click(&mut a, Hit::BottomRerun);
        wait(&mut a);
        assert_eq!(a.con.test.counts, counts);
        assert!(!text(&a).contains(&format!("[{title}]")), "{}", text(&a));
    }
    shot(&mut a, "7-gutter.png");
}
