//! SQL files on the temporary Shop database: the bar, running, asking, transactions, history and
//! completion, by real clicks and keys.

use super::super::sqlbar::{self, probe};
use super::super::sqldialogs::{HistoryDialog, ParamsDialog};
use super::*;
use std::path::PathBuf;

const RUN: u32 = 0x50000;
const SCRIPT: u32 = RUN + 1;
const HISTORY: u32 = RUN + 2;
const PLAN: u32 = RUN + 3;
const TX: u32 = RUN + 4;
const COMMIT: u32 = RUN + 5;
const ROLLBACK: u32 = RUN + 6;
const STOP: u32 = RUN + 7;
const LIMIT: u32 = RUN + 8;
const SOURCE: u32 = RUN + 9;
const ASK_RUN: u32 = RUN + 11;
const ASK_SUPPRESS: u32 = RUN + 12;
const BANNER_CLOSE: u32 = RUN + 13;

fn sql(a: &mut App, dir: &Path, name: &str, text: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    a.open_file(&p);
    a.focus = Focus::Editor;
    a.paint();
    p
}

fn bar(a: &mut App, id: u32) {
    press(a, Hit::View(id));
}
fn has(a: &App, id: u32) -> bool {
    a.hits.iter().any(|h| h.1 == Hit::View(id))
}

/// Puts the caret before `at` in the active file.
fn caret(a: &mut App, at: &str) {
    let d = &mut a.doc_mut().unwrap().doc;
    let text = d.rope.to_string();
    let p = text[..text.find(at).unwrap()].chars().count();
    (d.caret, d.anchor) = (p, p);
    a.focus = Focus::Editor;
    a.paint();
}

fn done(a: &mut App) {
    wait(a, "the run", |_| !sqlbar::running());
}

fn choose(a: &mut App, label: &str) {
    let m = a.menu.as_ref().expect("a menu");
    let i = m.items.iter().position(|i| i.label == label).unwrap_or_else(|| panic!("{label} in {:?}", m.items.iter().map(|i| &i.label).collect::<Vec<_>>()));
    let r = a.hit_rect(Hit::MenuItem(0, i as u16));
    a.on_mouse_move(r.x + 30., r.y + r.h / 2.);
    a.on_mouse_down(r.x + 30., r.y + r.h / 2.);
    if let crate::win::input::Command::Action(Action::Panel(t, id)) = a.on_mouse_up(r.x + 30., r.y + r.h / 2.) {
        a.with_panel(t, |p, a| p.action(a, id));
    }
    a.menu = None;
    a.paint();
}

fn button(a: &mut App, id: u32) {
    a.paint();
    press(a, Hit::Dialog(id));
}

fn log(a: &mut App) -> String {
    a.panel::<Output, _>(OUT, |o, _| o.log_text()).unwrap()
}
fn results(a: &mut App) -> usize {
    a.panel::<Output, _>(OUT, |o, _| o.result_ids().len()).unwrap()
}
fn count(a: &App, s: &DataSource, from: &str) -> String {
    let db = engine(a.notify()).db(a.project.as_deref());
    let q = format!("SELECT count(*) FROM {from}");
    let r = block(db.execute(&s.id, &q, 1, &ide_core::CancellationToken::new())).unwrap();
    r.rows[0][0].clone().unwrap()
}

#[test]
fn a_file_runs_from_its_bar() {
    with(|a, dir, _| {
        let p = sql(a, dir, "a.sql", "SELECT id, name FROM sale_order;\n\nSELECT count(*) AS n FROM log;\nSELECT nope FROM log;\nSELECT 7;\n");
        // The box shows what runs next, and follows the caret.
        assert_eq!(probe::boxed(&p), [(0, 0)]);
        caret(a, "count");
        assert_eq!(probe::boxed(&p), [(2, 2)]);
        bar(a, RUN);
        assert_eq!((a.focus, a.bottom_tool), (Focus::Editor, Some(OUT)));
        done(a);
        assert_eq!(cell(a, 0, 0).as_deref(), Some("1"));
        assert_eq!(probe::marks(&p), [(2, false)]);
        // The whole file, up to the first error.
        bar(a, SCRIPT);
        done(a);
        assert_eq!(probe::marks(&p), [(0, false), (2, false), (3, true)]);
        assert_eq!(results(a), 2);
        let e = probe::banner(&p).unwrap();
        assert!(e.starts_with("[Shop] ") && e.contains("nope"), "{e}");
        assert_eq!(a.ide.diags[&p][0].line, 3);
        shot(a, "sql-error.png");
        a.set_theme("Light");
        shot(a, "sql-error-light.png");
        a.set_theme("Dark");
        bar(a, BANNER_CLOSE);
        assert_eq!(probe::banner(&p), None);
        // Editing a statement drops its mark only.
        caret(a, "nope");
        text(a, "1 + ");
        assert_eq!(probe::marks(&p), [(0, false), (2, false)]);
        assert!(!a.ide.diags.contains_key(&p));
        assert!(!has(a, STOP));
    });
}

#[test]
fn each_file_remembers_its_data_source() {
    with(|a, dir, s| {
        let other = dir.join("other.db");
        std::fs::File::create(&other).unwrap();
        let t = DataSource { name: "Other".into(), id: fresh_id(), file: Some(ide_core::IpcPath(other)), ..Default::default() };
        let db = engine(a.notify()).db(a.project.as_deref());
        block(db.save_sources(vec![s.clone(), t.clone()])).unwrap();
        block(db.execute(&t.id, "CREATE TABLE only_here (x INTEGER)", 1, &ide_core::CancellationToken::new())).unwrap();
        sqlbar::refresh();
        sql(a, dir, "a.sql", "SELECT count(*) FROM only_here");
        // Two to choose from: nothing runs before one is picked.
        key(a, "ctrl+enter");
        assert!(!sqlbar::running());
        assert_eq!(a.notices.last().unwrap().title, "Choose a data source for this console");
        a.balloon = None;
        bar(a, SOURCE);
        shot(a, "sql-sources.png");
        choose(a, "Other");
        key(a, "ctrl+enter");
        done(a);
        assert_eq!(cell(a, 0, 0).as_deref(), Some("0"));
        sql(a, dir, "b.sql", "SELECT 1");
        bar(a, SOURCE);
        choose(a, "Shop");
        // Closed and opened again, the first still runs on its own.
        a.close_tab(0);
        sql(a, dir, "a.sql", "SELECT count(*) + 40 FROM only_here");
        key(a, "ctrl+enter");
        done(a);
        assert_eq!(cell(a, 0, 0).as_deref(), Some("40"));
        block(db.disconnect_source(&t.id));
    });
}

#[test]
fn unsafe_statements_ask_in_the_editor() {
    with(|a, dir, s| {
        let p = sql(a, dir, "a.sql", "DELETE FROM log;\nUPDATE log SET line = 'x';\n");
        key(a, "ctrl+enter");
        assert!(!sqlbar::running());
        assert!(probe::banner(&p).is_some());
        assert_eq!(a.ide.diags[&p][0].severity, 2);
        shot(a, "sql-unsafe.png");
        // Typing takes the question back, and so does its cross.
        caret(a, "log;");
        text(a, "a");
        assert_eq!(probe::banner(&p), None);
        key(a, "back");
        key(a, "ctrl+enter");
        bar(a, BANNER_CLOSE);
        assert_eq!((probe::banner(&p), count(a, &s, "log")), (None, "1".into()));
        // A script asks about each one.
        bar(a, SCRIPT);
        let first = probe::banner(&p).unwrap();
        bar(a, ASK_RUN);
        assert_ne!(probe::banner(&p).unwrap(), first);
        bar(a, ASK_SUPPRESS);
        done(a);
        assert_eq!(count(a, &s, "log"), "0");
        // Suppressed: not asked again in this file.
        key(a, "ctrl+enter");
        done(a);
        assert_eq!(log(a).matches("DELETE FROM log").count(), 2, "{}", log(a));
    });
}

#[test]
fn parameters_are_asked_for_and_remembered() {
    with(|a, dir, _| {
        sql(a, dir, "a.sql", "SELECT name FROM sale_order WHERE id = :id AND ':no' <> ?");
        key(a, "ctrl+enter");
        assert!(a.with_dialog(|d, _| d.as_any().is::<ParamsDialog>()).unwrap());
        text(a, "12");
        key(a, "tab");
        text(a, "'it''s'");
        shot(a, "sql-params.png");
        key(a, "enter");
        done(a);
        assert_eq!(cell(a, 0, 0).as_deref(), Some("S00012"));
        assert!(log(a).contains("WHERE id = 12 AND ':no' <> 'it''s'"), "{}", log(a));
        // The values are there again; Escape runs nothing.
        a.focus = Focus::Editor;
        key(a, "ctrl+enter");
        key(a, "esc");
        assert!(a.dialog.is_none() && !sqlbar::running());
        key(a, "ctrl+enter");
        key(a, "enter");
        done(a);
        assert_eq!(cell(a, 0, 0).as_deref(), Some("S00012"));
    });
}

#[test]
fn a_manual_transaction_is_committed_or_rolled_back() {
    with(|a, dir, s| {
        sql(a, dir, "a.sql", "INSERT INTO log VALUES ('b');\nSELECT count(*) FROM log;\n");
        assert!(!has(a, COMMIT));
        bar(a, TX);
        choose(a, "Manual");
        assert!(!has(a, COMMIT), "nothing to commit yet");
        // Reading leaves nothing to commit.
        caret(a, "SELECT");
        key(a, "ctrl+enter");
        done(a);
        a.paint();
        assert!(!has(a, COMMIT));
        caret(a, "INSERT");
        key(a, "ctrl+enter");
        done(a);
        a.paint();
        shot(a, "sql-manual.png");
        bar(a, ROLLBACK);
        wait(a, "rollback", |a| log(a).contains("ROLLBACK"));
        a.paint();
        assert!(!has(a, COMMIT));
        assert_eq!(count(a, &s, "log"), "1");
        key(a, "ctrl+enter");
        done(a);
        a.paint();
        bar(a, COMMIT);
        wait(a, "commit", |a| log(a).contains("COMMIT"));
        assert_eq!(count(a, &s, "log"), "2");
        // Closing the file with an open transaction asks.
        key(a, "ctrl+enter");
        done(a);
        assert!(output::unsubmitted(a));
        button(a, 2);
        assert_eq!(a.docs.len(), 1);
        a.close_tab(0);
        assert_eq!(a.docs.len(), 1);
        shot(a, "sql-close.png");
        button(a, 1);
        wait(a, "the tab to close", |a| a.docs.is_empty());
        assert_eq!(count(a, &s, "log"), "3");
        assert!(!output::unsubmitted(a));
    });
}

#[test]
fn leaving_manual_mode_asks_about_changes() {
    with(|a, dir, s| {
        sql(a, dir, "a.sql", "INSERT INTO log VALUES ('b')");
        bar(a, TX);
        choose(a, "Manual");
        key(a, "ctrl+enter");
        done(a);
        a.paint();
        bar(a, TX);
        choose(a, "Auto");
        assert!(a.dialog.is_some());
        // Roll Back.
        a.paint();
        let r = a.hits.iter().filter(|h| matches!(h.1, Hit::Dialog(i) if i > 3)).map(|h| h.0).next().expect("Roll Back");
        at(a, r.x + 10., r.y + 10.);
        wait(a, "auto mode", |a| log(a).contains("ROLLBACK") && !has(a, COMMIT));
        assert_eq!(count(a, &s, "log"), "1");
        a.focus = Focus::Editor;
        key(a, "ctrl+enter");
        done(a);
        a.paint();
        assert!(!has(a, COMMIT));
        assert_eq!(count(a, &s, "log"), "2");
    });
}

#[test]
fn history_plan_and_page_size() {
    with(|a, dir, _| {
        sql(a, dir, "a.sql", "SELECT id FROM sale_order;\nSELECT 5;\n");
        bar(a, LIMIT);
        choose(a, "100 rows");
        key(a, "ctrl+enter");
        done(a);
        assert!(log(a).contains("100+ rows"), "{}", log(a));
        crate::state::set("db.max_rows", "500");
        bar(a, PLAN);
        done(a);
        let scan = cell(a, 0, 0).unwrap();
        assert!(!scan.is_empty() && log(a).contains("EXPLAIN SELECT id"), "{scan}");
        shot(a, "sql-plan.png");
        caret(a, "SELECT 5");
        key(a, "ctrl+enter");
        done(a);
        // The history has them newest first; Enter pastes over the selection.
        bar(a, HISTORY);
        let texts = |a: &mut App| a.with_dialog(|d, _| d.as_any().downcast_mut::<HistoryDialog>().unwrap().texts()).unwrap();
        wait(a, "history", |a| {
            a.with_dialog(|d, a| d.poll(a));
            texts(a).len() > 1
        });
        assert_eq!(texts(a)[0], "SELECT 5");
        shot(a, "sql-history.png");
        text(a, "sale_order;");
        text(a, "\u{8}");
        key(a, "back");
        let found = texts(a);
        assert!(!found.is_empty() && found.iter().all(|t| t.contains("sale_order")), "{found:?}");
        let end = a.doc().unwrap().doc.rope.len_chars();
        (a.docs[0].doc.caret, a.docs[0].doc.anchor) = (end, end);
        key(a, "enter");
        assert!(a.dialog.is_none());
        assert!(a.doc().unwrap().doc.rope.to_string().ends_with(&found[0]));
    });
}

fn labels(a: &App) -> Vec<String> {
    a.ide.comp.as_ref().map(|c| c.shown.iter().map(|&i| c.items[i].label.clone()).collect()).unwrap_or_default()
}

#[test]
fn names_complete_from_the_data_source() {
    with(|a, dir, _| {
        sql(a, dir, "a.sql", "");
        // The first letter reads the model; the list opens once it is there.
        text(a, "select * from sale_order s where s.");
        wait(a, "the model", |a| !labels(a).is_empty());
        assert_eq!(labels(a), ["id", "name", "amount_total", "note", "payload", "active"]);
        shot(a, "sql-completion.png");
        text(a, "amo");
        assert_eq!(labels(a), ["amount_total"]);
        key(a, "tab");
        text(a, " > 1;");
        key(a, "enter");
        text(a, "select na");
        assert!(labels(a).contains(&"name".to_owned()), "{:?}", labels(a));
        // Taken before any FROM, a column brings its table along.
        while a.ide.comp.as_ref().is_some_and(|c| c.items[c.shown[c.sel]].label != "name") {
            key(a, "down");
        }
        key(a, "enter");
        let d = &a.doc().unwrap().doc;
        assert!(d.rope.to_string().ends_with("s.amount_total > 1;\nselect name from sale_order"), "{}", d.rope);
        assert_eq!(d.rope.len_chars() - d.caret, " from sale_order".len());
        key(a, "ctrl+enter");
        done(a);
        assert_eq!(cell(a, 0, 0).as_deref(), Some("S00001"));
    });
}

#[test]
fn keywords_complete_and_strings_stay_quiet() {
    with(|a, dir, _| {
        sql(a, dir, "a.sql", "SELECT 1;\n");
        key(a, "ctrl+end");
        text(a, "UPD");
        wait(a, "keywords", |a| labels(a).contains(&"UPDATE".to_owned()));
        key(a, "tab");
        text(a, " log SET line = 'sal");
        assert!(labels(a).is_empty(), "{:?}", labels(a));
        assert!(a.doc().unwrap().doc.rope.to_string().contains("UPDATE log SET line = 'sal"));
    });
}
