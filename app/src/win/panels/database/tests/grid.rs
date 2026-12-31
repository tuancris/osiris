//! Import of files and the editing of table data beyond plain cells, by real clicks and keys.

use super::super::importdlg::{self, ImportDialog};
use super::super::{editdlg, listdlg};
use super::*;
use crate::win::panels::database::view as v;
use std::process::Command;

fn import<T>(a: &mut App, f: impl FnOnce(&mut ImportDialog) -> T) -> T {
    a.with_dialog(|d, _| f(d.as_any().downcast_mut().expect("the import dialog"))).expect("a dialog")
}

/// Picks an item of the open menu, inside of `sub` when given; a click on the item itself.
fn pick(a: &mut App, sub: &str, label: &str) {
    let m = a.menu.take().expect("a menu");
    let labels = |l: &[MenuItem]| l.iter().map(|i| i.label.clone()).collect::<Vec<_>>();
    let list = if sub.is_empty() { &m.items } else { &m.items.iter().find(|i| i.label == sub).unwrap_or_else(|| panic!("{sub} in {:?}", labels(&m.items))).children };
    let i = list.iter().find(|i| i.label == label).unwrap_or_else(|| panic!("{label} in {:?}", labels(list)));
    assert!(i.enabled, "{label} is disabled");
    match i.action {
        Action::Panel(t, id) => a.with_panel(t, |p, a| p.action(a, id)),
        Action::Dialog(id) => a.with_dialog(|d, a| d.action(a, id)),
        _ => panic!("{label} does nothing"),
    };
    a.paint();
}

fn menu_at(a: &mut App, r: usize, c: usize) {
    let q = view(a, |v| v.grid.cell_rect(r, c));
    a.on_mouse_move(q.x + 9., q.y + 9.);
    a.on_right_click(q.x + 9., q.y + 9.);
    a.paint();
}

fn sql(a: &mut App, s: &DataSource, q: &str) -> Vec<Vec<Option<String>>> {
    let db = engine(a.notify()).db(a.project.as_deref());
    block(db.execute(&s.id, q, 1000, &Default::default())).unwrap().rows
}

fn one(a: &mut App, s: &DataSource, q: &str) -> String {
    sql(a, s, q)[0][0].clone().unwrap_or_default()
}

fn ready(a: &mut App) {
    wait(a, "the file's preview", |a| import(a, |d| d.is_ready()));
}

/// Presses Import; the error, or None when the dialog closed.
fn run(a: &mut App) -> Option<String> {
    press(a, Hit::Dialog(importdlg::IMPORT));
    wait(a, "the import", |a| a.dialog.is_none() || !import(a, |d| d.running()));
    a.dialog.is_some().then(|| import(a, |d| d.error().unwrap_or_default().to_owned()))
}

#[test]
fn import_a_file_into_a_table() {
    with(|a, dir, s| {
        open(a, &s, "sale_order");
        let file = dir.join("orders.csv");
        let text = "Name;id;amount_total;remark\r\n\"Đơn \"\"Tết\"\"\r\nhai dòng\";9001;1.5;x\r\nB;9002;;y\r\nC;1;3;z\r\n";
        std::fs::write(&file, text).unwrap();
        let button = control(a, v::IMPORT);
        press(a, button);
        press(a, Hit::Dialog(importdlg::FILE));
        super::text(a, &file.to_string_lossy());
        ready(a);
        assert_eq!(import(a, |d| d.mapping().iter().map(|m| m.map(str::to_owned)).collect::<Vec<_>>()), [Some("name".to_owned()), Some("id".into()), Some("amount_total".into()), None]);
        shot(a, "import.png");
        // The remark goes to another column.
        press(a, Hit::Dialog(importdlg::COLUMN + 3));
        pick(a, "", "note");
        assert_eq!(import(a, |d| d.mapping()[3].map(str::to_owned)).as_deref(), Some("note"));
        // The third row has a used key: its line, and nothing stays.
        let e = run(a).expect("the key exists");
        assert!(e.contains("Line 5") && e.contains("UNIQUE"), "{e}");
        shot(a, "import-error.png");
        assert_eq!(one(a, &s, "SELECT count(*) FROM sale_order"), "1203");
        // The file is repaired; the same dialog goes on.
        std::fs::write(&file, text.replace("C;1;", "C;9003;")).unwrap();
        assert_eq!(run(a), None);
        assert_eq!(sql(a, &s, "SELECT name, amount_total, note FROM sale_order WHERE id > 9000 ORDER BY id"), [
            [Some("Đơn \"Tết\"\r\nhai dòng".to_owned()), Some("1.5".into()), Some("x".into())],
            [Some("B".into()), None, Some("y".into())],
            [Some("C".into()), Some("3".into()), Some("z".into())],
        ]);
        // Light, dropped on the grid.
        let q = view(a, |v| v.grid.cell_rect(1, 1));
        assert!(output::drop_file(a, &[file.clone()], q.x + 9., q.y + 9.));
        ready(a);
        a.theme = crate::theme::Theme::LIGHT;
        shot(a, "import-light.png");
        press(a, Hit::Dialog(importdlg::CANCEL));
        assert!(a.dialog.is_none() && !output::drop_file(a, &[dir.join("shop.db")], q.x + 9., q.y + 9.));
        // From the Database tree: its menu, and a file dropped on a table.
        a.theme = crate::theme::Theme::by_id("dark");
        a.show_tool(Tool::Database);
        a.paint();
        for r in ["Shop", "main", "tables"] {
            row(a, r, 2);
        }
        row(a, "log", 1);
        let n = tree(a, |e| e.labels().iter().position(|l| l == "log").unwrap() as u32);
        let r = a.hit_rect(Hit::Panel(Tool::Database, crate::win::navwin::ROWS + n));
        a.on_right_click(r.x + 60., r.y + 9.);
        a.paint();
        shot(a, "tree-menu.png");
        pick(a, "Import/Export", "Import Data from File…");
        a.paint();
        assert_eq!(a.with_dialog(|d, _| d.title()).unwrap(), "Import Data into main.log");
        press(a, Hit::Dialog(importdlg::CANCEL));
        assert!(output::drop_file(a, &[file.clone()], r.x + 60., r.y + 9.));
        // No column fits: nothing to import yet.
        wait(a, "the mapping", |a| import(a, |d| d.mapping().len() == 4 && !d.is_ready()));
        assert_eq!(a.with_dialog(|d, _| d.title()).unwrap(), "Import Data into main.log");
        a.close_dialog();
    });
}

#[test]
fn columns_clones_pasted_rows_and_values() {
    with(|a, dir, s| {
        open(a, &s, "sale_order");
        // Hide by the header's menu, find another in the dialog.
        let q = view(a, |v| v.grid.cell_rect(0, 2));
        a.on_mouse_move(q.x + 30., q.y - 12.);
        a.on_right_click(q.x + 30., q.y - 12.);
        pick(a, "", "Hide Column");
        assert_eq!(cell(a, 0, 2).as_deref(), Some("Deliver to gate 1"));
        key(a, "ctrl+f12");
        shot(a, "columns.png");
        press(a, Hit::Dialog(listdlg::SHOW_ALL));
        press(a, Hit::Dialog(listdlg::OK));
        assert_eq!(cell(a, 0, 2).as_deref(), Some("1.5"));
        // A cloned row has no key; pasted rows start at the selected column.
        click_cell(a, 1, 1);
        key(a, "ctrl+d");
        let (n, at) = view(a, |v| (v.page.as_ref().unwrap().len(), v.grid.lead().unwrap().0));
        assert_eq!((n, at), (501, 500));
        assert_eq!((cell(a, 500, 0), cell(a, 500, 1).as_deref()), (None, Some("S00002")));
        sys::clipboard_set(a.hwnd, "P1\t7\r\nP2\t8");
        key(a, "ctrl+home");
        click_cell(a, 0, 1);
        menu_at(a, 0, 1);
        shot(a, "grid-menu.png");
        pick(a, "", "Paste as New Rows");
        assert_eq!((cell(a, 501, 1).as_deref(), cell(a, 502, 2).as_deref()), (Some("P1"), Some("8")));
        let show = control(a, v::PREVIEW);
        press(a, show);
        wait(a, "the preview", |a| a.dialog.is_some());
        press(a, Hit::Dialog(editdlg::OK));
        wait(a, "submitted", |a| view(a, |v| !v.dirty() && !v.is_busy()));
        assert_eq!(one(a, &s, "SELECT group_concat(name) FROM (SELECT name FROM sale_order WHERE id > 1203 ORDER BY id)"), "S00002,P1,P2");
        // Space turns a boolean, Enter lists its values.
        key(a, "ctrl+home");
        click_cell(a, 0, 5);
        text(a, " ");
        assert_eq!(cell(a, 0, 5).as_deref(), Some("0"));
        key(a, "enter");
        shot(a, "boolean.png");
        pick(a, "", "NULL");
        assert_eq!(cell(a, 0, 5), None);
        // A value from a file.
        let f = dir.join("v.txt");
        std::fs::write(&f, "\u{feff}Xin chào").unwrap();
        click_cell(a, 0, 3);
        view(a, |v| v.load_value_from(&f));
        assert_eq!(cell(a, 0, 3).as_deref(), Some("Xin chào"));
        key(a, "ctrl+alt+z");
        // The row count and Go to Row.
        let count = control(a, v::COUNT);
        press(a, count);
        wait(a, "the count", |a| view(a, |v| v.plus_state().0 == Some(1206)));
        shot(a, "count.png");
        key(a, "ctrl+g");
        key(a, "ctrl+a");
        text(a, "1100");
        key(a, "enter");
        idle(a);
        assert_eq!((view(a, |v| v.grid.lead().unwrap().0), cell(a, 99, 0).as_deref()), (99, Some("1100")));
    });
}

#[test]
fn filters_complete_and_remember() {
    with(|a, _, s| {
        open(a, &s, "sale_order");
        let field = control(a, 14);
        press(a, field);
        text(a, "amo");
        assert_eq!(view(a, |v| v.plus_state().2), ["amount_total"]);
        shot(a, "complete.png");
        key(a, "enter");
        text(a, " > 1800");
        key(a, "enter");
        idle(a);
        view(a, |v| assert_eq!(v.page.as_ref().unwrap().len(), 3));
        // The history is one key away.
        press(a, field);
        key(a, "ctrl+a");
        key(a, "back");
        key(a, "down");
        pick(a, "", "amount_total > 1800");
        idle(a);
        // From a cell.
        click_cell(a, 0, 0);
        menu_at(a, 0, 0);
        let name = a.menu.as_ref().unwrap().items.iter().find(|i| i.label == "Filter by").unwrap().children[0].label.clone();
        pick(a, "Filter by", &name);
        idle(a);
        view(a, |v| assert_eq!(v.page.as_ref().unwrap().len(), 1));
    });
}

#[test]
fn related_rows_and_refresh() {
    with(|a, _, s| {
        sql(a, &s, "CREATE TABLE line (id INTEGER PRIMARY KEY, order_id INTEGER REFERENCES sale_order(id), day DATE)");
        sql(a, &s, "INSERT INTO line VALUES (1, 3, '2026-02-10'), (2, 3, NULL), (3, 7, NULL)");
        open(a, &s, "line");
        wait(a, "relations", |a| view(a, |v| v.plus_state().1));
        // The row chooser of a key.
        click_cell(a, 0, 1);
        key(a, "ctrl+space");
        wait(a, "the orders", |a| a.with_dialog(|d, _| !d.as_any().downcast_mut::<listdlg::ReferenceDialog>().unwrap().rows().is_empty()).unwrap());
        text(a, "S00012");
        wait(a, "the search", |a| a.with_dialog(|d, _| d.as_any().downcast_mut::<listdlg::ReferenceDialog>().unwrap().rows().len() == 1).unwrap());
        shot(a, "reference.png");
        key(a, "enter");
        assert!(a.dialog.is_none());
        assert_eq!(cell(a, 0, 1).as_deref(), Some("12"));
        key(a, "ctrl+alt+z");
        // The calendar.
        click_cell(a, 0, 2);
        key(a, "ctrl+space");
        a.paint();
        shot(a, "calendar.png");
        key(a, "down");
        key(a, "enter");
        assert!(a.dialog.is_none());
        assert_eq!(cell(a, 0, 2).as_deref(), Some("2026-02-17"));
        key(a, "ctrl+alt+z");
        // To the order, and from it back to its lines.
        click_cell(a, 0, 0);
        menu_at(a, 0, 0);
        shot(a, "related.png");
        pick(a, "Go to Related Rows", "sale_order (id)");
        assert_eq!(a.docs.len(), 2);
        let order = |a: &mut App, f: &mut dyn FnMut(&mut DataView) -> bool| {
            a.panel::<Output, _>(OUT, |o, _| {
                let id = *o.page_ids().last().unwrap();
                f(o.view_mut(id).unwrap())
            })
            .unwrap()
        };
        wait(a, "one order", |a| order(a, &mut |v| !v.is_busy() && v.page.as_ref().is_some_and(|p| p.len() == 1 && p.cell(0, 0) == Some("3"))));
        // Rows from elsewhere appear with the refresh; the timer ends with the view.
        a.close_tab(1);
        a.paint();
        sql(a, &s, "INSERT INTO line VALUES (4, 3, NULL)");
        let id = view(a, |v| v.id);
        a.panel::<Output, _>(OUT, |o, a| o.view_mut(id).unwrap().set_auto(a, 1));
        wait(a, "the new line", |a| view(a, |v| v.page.as_ref().unwrap().len() == 4));
        shot(a, "auto.png");
    });
}

#[test]
fn result_tabs_pin_and_rename() {
    with(|a, _, s| {
        console::open(a, &s);
        a.paint();
        a.docs[0].doc.insert("SELECT 1 AS one;\nSELECT 2 AS two;\n", crate::model::editor::EditKind::Other);
        a.focus = Focus::Editor;
        key(a, "ctrl+a");
        key(a, "ctrl+enter");
        let count = |a: &mut App| a.panel::<Output, _>(OUT, |o, _| if o.running() { 0 } else { o.result_ids().len() }).unwrap();
        wait(a, "two results", |a| count(a) == 2);
        let tab = |a: &mut App, i: u32, label: &str| {
            let r = a.hit_rect(Hit::Panel(OUT, output::TABS + i));
            a.on_mouse_move(r.x + 9., r.y + 9.);
            a.on_right_click(r.x + 9., r.y + 9.);
            pick(a, "", label);
        };
        tab(a, 1, "Pin Tab");
        tab(a, 1, "Rename Tab…");
        key(a, "ctrl+a");
        text(a, "Kept");
        key(a, "enter");
        shot(a, "tabs.png");
        tab(a, 2, "Close All but Pinned");
        assert_eq!(count(a), 1);
        // The next run keeps the pinned one.
        a.focus = Focus::Editor;
        key(a, "ctrl+a");
        key(a, "ctrl+enter");
        wait(a, "three results", |a| count(a) == 3);
        let first = a.panel::<Output, _>(OUT, |o, _| { let id = o.result_ids()[0]; o.view_mut(id).unwrap().title.clone() }).unwrap();
        assert_eq!(first, "Kept");
        let _ = std::fs::remove_dir_all(engine::consoles_dir().join(&s.id));
    });
}

// ----------------------------------------------------------------- PostgreSQL

/// `qa_grid` on the scratch server.
fn pg(f: impl FnOnce(&mut App, &Path, DataSource)) {
    let port: u16 = std::env::var("OSIRIS_PG_PORT").unwrap().parse().unwrap();
    assert_ne!(port, 5432);
    with(|a, dir, _| {
        let s = DataSource { name: "grid".into(), id: fresh_id(), driver: D::Postgres, host: "127.0.0.1".into(), port: Some(port), user: "qa".into(), database: "qa_grid".into(), ..Default::default() };
        let db = engine(a.notify()).db(a.project.as_deref());
        block(db.save_sources(vec![s.clone()])).unwrap();
        f(a, dir, s.clone());
        block(db.disconnect_source(&s.id));
    });
}

/// What psql says, on its own connection.
fn psql(q: &str) -> String {
    // By a file: arguments go through the ANSI code page.
    let f = std::env::temp_dir().join(format!("osiris-psql-{}.sql", fresh_id()));
    std::fs::write(&f, q).unwrap();
    let o = Command::new("C:/Program Files/PostgreSQL/16/bin/psql.exe")
        .args(["-h", "127.0.0.1", "-p", &std::env::var("OSIRIS_PG_PORT").unwrap(), "-U", "qa", "-w", "-X", "-q", "-A", "-t", "-v", "ON_ERROR_STOP=1", "-f", &f.to_string_lossy(), "qa_grid"])
        .env("PGCLIENTENCODING", "UTF8")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let _ = std::fs::remove_file(f);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().replace("\r\n", "\n")
}

fn open_pg(a: &mut App, s: &DataSource, table: &str, file: &Path) {
    importdlg::open(a, s.clone(), "public".into(), table.into(), Some(file));
    a.paint();
    ready(a);
}

#[test]
#[ignore]
fn pg_import() {
    pg(|a, dir, s| {
        psql("DROP TABLE IF EXISTS imp; DROP TABLE IF EXISTS imp_partner; CREATE TABLE imp_partner (id int PRIMARY KEY); INSERT INTO imp_partner SELECT generate_series(1, 100);
              CREATE TABLE imp (id int PRIMARY KEY, name text NOT NULL, qty numeric(12,2), day date, active boolean, note text DEFAULT 'none', partner int REFERENCES imp_partner(id))");
        let file = dir.join("big.csv");
        let row = |i: u32| format!("{i},\"Sản phẩm \"\"số {i}\"\"\",{}.25,2026-01-{:02},{},\"dòng 1\ndòng 2, \\N \\. \t{i}\",{}\n", i % 1000, i % 28 + 1, i % 2 == 0, i % 100 + 1);
        let head = "id,name,qty,day,active,note,partner\n".to_owned();
        let good: String = head.clone() + &(1..=100_000).map(row).collect::<String>();
        std::fs::write(&file, &good).unwrap();
        open_pg(a, &s, "imp", &file);
        shot(a, "pg-import.png");
        let t = std::time::Instant::now();
        assert_eq!(run(a), None);
        println!("100,000 rows in {:?}", t.elapsed());
        assert_eq!(psql("SELECT count(*), sum(id), min(name), max(day), count(*) FILTER (WHERE active) FROM imp"), "100000|5000050000|Sản phẩm \"số 1\"|2026-01-28|50000");
        assert_eq!(psql("SELECT note = E'dòng 1\\ndòng 2, \\\\N \\\\. \\t77' FROM imp WHERE id = 77"), "t");
        // Bad rows near the end: the line, the column, the message, and no row stays. Each record has two lines.
        psql("TRUNCATE imp");
        let line = |i: u32| 2 + (i - 1) * 2;
        for (i, bad, column, message) in [
            (90_001, "90001,x,12a,,,,1\n", "qty", "invalid input syntax"),
            (90_002, "90002,,1,,,,1\n", "name", "null value"),
            (90_003, "90003,x,1,,,,777\n", "", "foreign key"),
            (90_004, "90003,x,1,,,,1\n", "", "duplicate key"),
            (90_005, "90005,x,1,2026-02-31,,,1\n", "day", "out of range"),
        ] {
            let text = head.clone() + &(1..=95_000).map(|n| if n == i { bad.to_owned() } else { row(n) }).collect::<String>();
            std::fs::write(&file, text).unwrap();
            open_pg(a, &s, "imp", &file);
            let e = run(a).expect("an error");
            println!("{e}");
            assert!(e.contains(&format!("Line {}", line(i))) && e.contains(message) && (column.is_empty() || e.contains(&format!("column {column}"))), "line {}: {e}", line(i));
            if column == "qty" {
                shot(a, "pg-import-error.png");
            }
            assert_eq!(psql("SELECT count(*) FROM imp"), "0");
            press(a, Hit::Dialog(importdlg::CANCEL));
            assert!(a.dialog.is_none());
        }
        // A row with too few values.
        std::fs::write(&file, head.clone() + &row(1) + "2,x\n" + &row(3)).unwrap();
        open_pg(a, &s, "imp", &file);
        let e = run(a).expect("an error");
        assert!(e.contains("Line 4"), "{e}");
        press(a, Hit::Dialog(importdlg::CANCEL));
        // Cancel in the middle; the dialog stays, the rows do not.
        std::fs::write(&file, head + &(1..=600_000).map(row).collect::<String>()).unwrap();
        open_pg(a, &s, "imp", &file);
        press(a, Hit::Dialog(importdlg::IMPORT));
        wait(a, "some rows", |a| import(a, |d| d.sent() > 20_000));
        shot(a, "pg-import-running.png");
        let t = std::time::Instant::now();
        press(a, Hit::Dialog(importdlg::CANCEL));
        wait(a, "cancelled", |a| import(a, |d| !d.running()));
        println!("cancelled in {:?}", t.elapsed());
        assert!(import(a, |d| d.error().unwrap().starts_with("Cancelled")));
        assert_eq!(psql("SELECT count(*) FROM imp"), "0");
        assert_eq!(psql("SELECT count(*) FROM pg_stat_activity WHERE datname = 'qa_grid' AND state LIKE 'idle in%'"), "0");
        // UTF-16 with tabs, as Excel's "Unicode Text".
        press(a, Hit::Dialog(importdlg::CANCEL));
        let bytes: Vec<u8> = std::iter::once(0xFEFFu16).chain("id\tname\r\n1\tHồ Chí Minh\r\n".encode_utf16()).flat_map(u16::to_le_bytes).collect();
        std::fs::write(&file, bytes).unwrap();
        open_pg(a, &s, "imp", &file);
        assert_eq!(run(a), None);
        assert_eq!(psql("SELECT name, note FROM imp"), "Hồ Chí Minh|none");
    });
}

#[test]
#[ignore]
fn pg_editors_by_type() {
    pg(|a, _, s| {
        psql("DROP TABLE IF EXISTS ed_line, ed; DROP TYPE IF EXISTS ed_state; CREATE TYPE ed_state AS ENUM ('draft', 'sale', 'it''s done');
              CREATE TABLE ed (id serial PRIMARY KEY, state ed_state, ok boolean, at timestamp, parent int REFERENCES ed(id));
              CREATE TABLE ed_line (id serial PRIMARY KEY, ed_id int NOT NULL REFERENCES ed(id));
              INSERT INTO ed (state, ok, at) VALUES ('draft', false, '2026-03-01 10:20:30'), ('sale', NULL, NULL); INSERT INTO ed_line (ed_id) VALUES (1), (1), (2)");
        output::open_table(a, s.clone(), "public".into(), "ed".into());
        idle(a);
        wait(a, "relations", |a| view(a, |v| v.plus_state().1));
        click_cell(a, 0, 1);
        key(a, "enter");
        shot(a, "pg-enum.png");
        pick(a, "", "it's done");
        click_cell(a, 0, 2);
        text(a, " ");
        click_cell(a, 1, 4);
        key(a, "ctrl+space");
        wait(a, "the rows", |a| a.with_dialog(|d, _| !d.as_any().downcast_mut::<listdlg::ReferenceDialog>().unwrap().rows().is_empty()).unwrap());
        key(a, "enter");
        let show = control(a, v::PREVIEW);
        press(a, show);
        wait(a, "the preview", |a| a.dialog.is_some());
        shot(a, "pg-preview.png");
        press(a, Hit::Dialog(editdlg::OK));
        wait(a, "submitted", |a| view(a, |v| !v.dirty() && !v.is_busy()));
        assert_eq!(psql("SELECT state, ok, at FROM ed WHERE id = 1"), "it's done|t|2026-03-01 10:20:30");
        assert_eq!(psql("SELECT parent FROM ed WHERE id = 2"), "1");
        // The lines of row 1.
        menu_at(a, 0, 0);
        pick(a, "Go to Related Rows", "ed_line (ed_id)");
        wait(a, "its lines", |a| {
            a.panel::<Output, _>(OUT, |o, _| {
                let id = *o.page_ids().last().unwrap();
                o.view_mut(id).unwrap().page.as_ref().is_some_and(|p| p.len() == 2)
            })
            .unwrap()
        });
        shot(a, "pg-related.png");
    });
}
