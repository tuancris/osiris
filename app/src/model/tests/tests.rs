use super::*;

fn args(s: &str) -> Vec<String> {
    s.split_whitespace().map(str::to_owned).collect()
}

fn launch(program: &str, a: &str) -> Launch {
    (program.into(), args(a), "C:/work".into(), vec![])
}

fn rec(t: &mut TestRun, json: &str) {
    assert_eq!(t.feed(Stream::Out, format!("{MARK}{json}")), None);
}

#[test]
fn test_commands_are_recognised() {
    let kind = |p: &str, a: &str| prepare(&mut launch(p, a)).map(|t| t.kind);
    assert_eq!(kind("C:/v/Scripts/pytest.exe", "tests -x"), Some(Kind::Pytest));
    assert_eq!(kind("python", "-W ignore -m pytest tests"), Some(Kind::Pytest));
    assert_eq!(kind("uv", "run --frozen pytest"), Some(Kind::Pytest));
    assert_eq!(kind("python", "-m unittest"), Some(Kind::Unittest));
    assert_eq!(kind("python", "odoo-bin -d x --test-enable"), Some(Kind::Odoo));
    for (p, a) in [("python", "odoo-bin -d x"), ("python", "main.py -m pytest"), ("python", "test_a.py"), ("python", "-m pytest --version"), ("cargo", "run app")] {
        assert_eq!(kind(p, a), None, "{p} {a}");
    }
    let mut l = launch("python", "-m unittest -v tests.test_a");
    let t = prepare(&mut l).unwrap();
    assert!(l.1[0].ends_with("osiris_unittest.py") && l.1[1..] == args("-v tests.test_a"), "{:?}", l.1);
    assert_eq!(t.base.1, args("-m unittest -v tests.test_a"));
}

#[test]
fn records_build_the_tree_and_select_reruns() {
    let mut t = prepare(&mut launch("python", "-m pytest tests -k foo --tb short -q")).unwrap();
    assert!(t.shown());
    rec(&mut t, r#"{"e":"root","d":"C:/work"}"#);
    rec(&mut t, r#"{"e":"count","n":4}"#);
    // `-v` writes the test's name before the record and its outcome after: one console line.
    assert_eq!(t.feed(Stream::Out, format!("t.py::a {MARK}{{\"e\":\"start\",\"p\":[\"t.py\",\"C\",\"a\"]}}")), None);
    assert_eq!(t.tree.aggregate()[0].status, Some(Status::Running));
    rec(&mut t, r#"{"e":"end","p":["t.py","C","a"],"s":"passed","ms":2}"#);
    assert_eq!(t.feed(Stream::Out, "PASSED".into()).as_deref(), Some("t.py::a PASSED"));
    rec(&mut t, r#"{"e":"end","p":["t.py","b","[1]"],"s":"failed","ms":3,"err":"boom","x":"1","a":"2","f":"t.py","l":7}"#);
    rec(&mut t, r#"{"e":"end","p":["t.py","c"],"s":"skipped"}"#);
    rec(&mut t, r#"{"e":"start","p":["t.py","d"]}"#);
    assert_eq!(t.tree.counts(), Counts { passed: 1, failed: 1, skipped: 1, total: 4 });
    t.finish(None);
    assert_eq!(t.tree.counts(), Counts { passed: 1, failed: 1, skipped: 1, total: 4 });
    assert_eq!(t.tree.aggregate()[0], Agg { status: Some(Status::Failed), ms: Some(5.0) });
    let failed = t.tree.failed(0);
    assert_eq!(failed.iter().map(|&n| t.tree.path(n)).collect::<Vec<_>>(), [["t.py", "b", "[1]"]]);
    let (lines, diffs) = t.tree.output(0);
    assert_eq!((lines[0].1.as_str(), lines[1].1.as_str(), diffs), ("boom", DIFF_LINE, vec![(1, failed[0])]));
    let l = select(&t, &failed).unwrap();
    assert_eq!(l.1[..5], args("-m pytest --tb short -q"));
    assert_eq!(l.1[5].replace('\\', "/"), "C:/work/t.py::b[1]");

    let mut t = prepare(&mut launch("python", "-m unittest discover -s tests -p test*.py -v")).unwrap();
    rec(&mut t, r#"{"e":"root","d":"C:/work","top":"C:/work/tests"}"#);
    rec(&mut t, r#"{"e":"end","p":["test_a","A","test_x","(i=1)"],"s":"failed"}"#);
    let l = select(&t, &t.tree.failed(0)).unwrap();
    assert_eq!(l.1, args("-m unittest -v test_a.A.test_x"));
    assert_eq!(l.3, [("OSIRIS_TEST_TOP".to_owned(), "C:/work/tests".to_owned())]);
}

/// No reporter answered (pytest is not installed): the plain console comes back.
#[test]
fn a_run_without_records_has_no_tree() {
    let mut t = prepare(&mut launch("python", "-m pytest")).unwrap();
    assert_eq!(t.feed(Stream::Err, "No module named pytest".into()).as_deref(), Some("No module named pytest"));
    t.finish(Some(1));
    assert!(!t.shown());
}

#[test]
fn odoo_log() {
    let mut t = prepare(&mut launch("python", "odoo-bin -d x --test-tags /sale")).unwrap();
    assert!(!t.shown());
    let log = "\
2026-12-20 10:00:00,000 12 INFO x odoo.modules.loading: Loading module sale (1/1)
2026-12-20 10:00:01,000 12 INFO x odoo.addons.sale.tests.test_sale: Starting TestSale.test_ok ...
2026-12-20 10:00:01,250 12 INFO x odoo.addons.sale.tests.test_sale: Starting TestSale.test_bad ...
2026-12-20 10:00:01,300 12 INFO x odoo.addons.sale.tests.test_sale: ======================================================================
2026-12-20 10:00:01,300 12 ERROR x odoo.addons.sale.tests.test_sale: FAIL: TestSale.test_bad
Traceback (most recent call last):
  File \"/srv/sale/tests/test_sale.py\", line 21, in test_bad
    self.assertEqual(1, 2)
AssertionError: 1 != 2
2026-12-20 10:00:02,000 12 INFO x odoo.modules.loading: Module sale loaded
2026-12-20 10:00:02,100 12 INFO x odoo.tests.stats: sale: 2 tests 1.10s 30 queries
2026-12-20 10:00:02,200 12 ERROR x odoo.tests.result: 1 failed, 0 error(s) of 2 tests when loading database 'x'";
    for l in log.lines() {
        assert_eq!(t.feed(Stream::Err, l.into()).as_deref(), Some(l));
    }
    t.finish(Some(1));
    assert_eq!(t.tree.counts(), Counts { passed: 1, failed: 1, skipped: 0, total: 2 });
    let bad = t.tree.failed(0)[0];
    assert_eq!(t.tree.path(bad), ["sale.tests.test_sale", "TestSale", "test_bad"]);
    assert_eq!(t.tree.nodes[bad].loc, Some(Loc::at("/srv/sale/tests/test_sale.py", 21)));
    assert!(t.tree.nodes[bad].out.iter().any(|l| l.1 == "AssertionError: 1 != 2"));
}

#[test]
fn durations() {
    assert_eq!([0.4, 850.0, 1250.0, 12_340.0, 125_000.0].map(duration), ["0 ms", "850 ms", "1.25 s", "12.3 s", "2 m 5 s"]);
}
