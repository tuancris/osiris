//! Search Everywhere, File Structure, the find bar, Problems and the editor menus, driven as a user would.

use super::super::app::Hit;
use super::super::menu::{Action, MenuItem};
use super::super::tools::Tool;
use super::tests::{Bench, bench};
use crate::model::lsp::Diag;

const PY: &str = "class Order:\n    def total(self):\n        return Total\n\n\ndef total_all():\n    return TOTAL\n";

fn open(tmp: &tempfile::TempDir) -> Bench {
    let p = tmp.path();
    std::fs::write(p.join("order.py"), PY).unwrap();
    std::fs::write(p.join("notes.txt"), "a total here\n").unwrap();
    let mut b = bench(p);
    b.a.open_file(&p.join("order.py"));
    b
}

fn labels(items: &[MenuItem]) -> Vec<String> {
    items.iter().map(|m| m.label.clone()).collect()
}

#[test]
fn menus_follow_the_selection() {
    let tmp = tempfile::tempdir().unwrap();
    let mut b = open(&tmp);
    let plain = labels(&b.a.editor_context_menu());
    assert!(!plain.iter().any(|l| l == "Cut" || l == "Copy"), "{plain:?}");
    assert!(plain.iter().any(|l| l == "Paste"), "{plain:?}");
    b.a.doc_mut().unwrap().doc.caret = 5;
    let sel = labels(&b.a.editor_context_menu());
    assert!(sel.iter().any(|l| l == "Cut") && sel.iter().any(|l| l == "Copy"), "{sel:?}");
    // No separator at an end or next to another one, and no empty submenu.
    for menu in [b.a.editor_context_menu(), b.a.tab_menu()] {
        let l = labels(&menu);
        assert!(!l.first().unwrap().is_empty() && !l.last().unwrap().is_empty(), "{l:?}");
        assert!(l.windows(2).all(|w| !(w[0].is_empty() && w[1].is_empty())), "{l:?}");
        assert!(menu.iter().all(|m| m.label.is_empty() || !matches!(m.action, Action::None) || !m.children.is_empty()), "{l:?}");
    }
    assert!(!labels(&b.a.tab_menu()).iter().any(|l| l.contains("Pinned")));
}

#[test]
fn search_everywhere_edits_the_query_and_finds_text() {
    let tmp = tempfile::tempdir().unwrap();
    let mut b = open(&tmp);
    b.a.open_popup();
    b.typed("otal");
    b.key("home");
    b.typed("t");
    assert_eq!(b.a.popup.as_ref().unwrap().query, "total");
    b.click(Hit::SearchTab(5));
    let rows = |a: &super::super::app::App| a.popup.as_ref().map_or(0, |p| p.text_rows.len());
    b.until(|a| rows(a) == 5);
    b.paint();
    b.click(Hit::SearchOpt(1));
    b.until(|a| rows(a) == 3);
    b.click(Hit::SearchOpt(2));
    b.until(|a| rows(a) == 2);
    b.key("down");
    b.key("enter");
    assert!(b.a.popup.is_none());
    assert_eq!(b.a.doc().unwrap().doc.selected_text(), "total");
}

#[test]
fn ctrl_f12_lists_and_filters_members() {
    let tmp = tempfile::tempdir().unwrap();
    let mut b = open(&tmp);
    b.key("ctrl+f12");
    assert!(b.a.dialog.is_some());
    b.paint();
    b.typed("all");
    b.key("enter");
    assert!(b.a.dialog.is_none());
    let d = &b.a.doc().unwrap().doc;
    assert_eq!(d.line_col(d.caret).0, 5);
}

#[test]
fn replace_keeps_case_and_skips_excluded_matches() {
    let tmp = tempfile::tempdir().unwrap();
    let mut b = open(&tmp);
    b.key("ctrl+r");
    b.typed("total");
    b.click(Hit::FindReplace);
    b.typed("sum");
    b.click(Hit::FindOpt(4));
    // The second match (Total) stays.
    b.click(Hit::FindAct(1));
    b.click(Hit::FindAct(4));
    assert_eq!(b.a.find.as_ref().unwrap().excluded.len(), 1);
    b.click(Hit::FindAct(3));
    assert_eq!(b.text(), "class Order:\n    def sum(self):\n        return Total\n\n\ndef sum_all():\n    return SUM\n");
    // Clearing the text empties the results; the close button closes the bar.
    b.click(Hit::FindAct(5));
    assert!(b.a.find.as_ref().unwrap().field.text.is_empty());
    b.click(Hit::FindClose);
    assert!(b.a.find.is_none());
}

#[test]
fn an_excluded_match_survives_replacing_one_before_it() {
    let tmp = tempfile::tempdir().unwrap();
    let mut b = open(&tmp);
    b.key("ctrl+r");
    b.typed("total");
    b.click(Hit::FindReplace);
    b.typed("x");
    b.click(Hit::FindAct(1));
    b.click(Hit::FindAct(4));
    // Back to the first match, replace it, then everything else.
    b.click(Hit::FindAct(0));
    b.click(Hit::FindAct(0));
    b.click(Hit::FindAct(2));
    assert_eq!(b.a.find.as_ref().unwrap().excluded.len(), 1);
    b.click(Hit::FindAct(3));
    assert_eq!(b.text(), "class Order:\n    def x(self):\n        return Total\n\n\ndef x_all():\n    return x\n");
}

#[test]
fn problems_tree_filters_and_navigates() {
    let tmp = tempfile::tempdir().unwrap();
    let mut b = open(&tmp);
    let d = |line, severity| Diag { line, col: 4, end_line: line, end_col: 8, severity, message: format!("m{line}"), source: "ruff".into(), raw: Default::default() };
    b.a.ide.diags.insert(tmp.path().join("order.py"), vec![d(5, 2), d(2, 1)]);
    b.a.ide.diags.insert(tmp.path().join("notes.txt"), vec![d(0, 1)]);
    b.a.show_tool(Tool::Problems);
    b.paint();
    let rows = |b: &Bench| b.a.hits.iter().filter(|(_, h)| matches!(h, Hit::Problem(_))).count();
    assert_eq!(rows(&b), 3);
    // Errors come first.
    b.click(Hit::Problem(1));
    assert_eq!(b.a.doc().unwrap().doc.line_col(b.a.doc().unwrap().doc.caret).0, 2);
    b.click(Hit::ProblemAct(3));
    assert_eq!(b.a.doc().unwrap().doc.line_col(b.a.doc().unwrap().doc.caret).0, 5);
    b.click(Hit::ProblemAct(7));
    b.paint();
    assert_eq!(rows(&b), 2);
    b.click(Hit::ProblemAct(1));
    b.paint();
    assert_eq!(rows(&b), 4);
    b.click(Hit::ProblemAct(5));
    b.paint();
    assert_eq!(rows(&b), 2);
    b.key("right");
    b.paint();
    assert_eq!(rows(&b), 3);
    b.key("down");
    b.key("enter");
    assert_eq!(b.a.doc().unwrap().doc.path.as_deref(), Some(tmp.path().join("notes.txt").as_path()));
}
