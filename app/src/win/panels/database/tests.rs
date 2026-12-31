//! The data grid, its editor tabs, consoles and exports on temporary SQLite files, driven by
//! real clicks and keys.

use super::output::Output;
use super::view::{DataView, GRID, IDS};
use super::*;
use crate::win::app::Focus;
use crate::win::gfx::Gfx;
use crate::win::sys;
use grid::Rows;
use std::path::Path;
use windows::{
    Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

#[path = "tests/schema.rs"]
mod schema_tests;
#[path = "tests/table.rs"]
mod table;
#[path = "tests/dump.rs"]
mod dump;
#[path = "tests/grid.rs"]
mod data;
#[path = "tests/sqlfiles.rs"]
mod sqlfiles;

const OUT: Tool = Tool::DatabaseOutput;

fn with(f: impl FnOnce(&mut App, &Path, DataSource)) {
    let dir = std::env::temp_dir().join(format!("osiris-db-{}-{}", std::process::id(), fresh_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("shop.db");
    std::fs::File::create(&file).unwrap();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris database test"), WS_POPUP, 0, 0, 1440, 900, None, None, None, None).unwrap();
        let mut a = App::new(h, Gfx::new(h, 96.).unwrap(), true);
        (a.width, a.height) = (1440., 900.);
        a.project = Some(dir.clone());
        let s = DataSource { name: "Shop".into(), id: fresh_id(), file: Some(ide_core::IpcPath(file)), ..Default::default() };
        let db = engine(a.notify()).db(a.project.as_deref());
        block(async {
            db.save_sources(vec![s.clone()]).await.unwrap();
            let cancel = ide_core::CancellationToken::new();
            for sql in [
                "CREATE TABLE sale_order (id INTEGER PRIMARY KEY, name TEXT NOT NULL, amount_total NUMERIC, note TEXT, payload JSON, active BOOLEAN DEFAULT 1)",
                "WITH RECURSIVE x(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM x WHERE n<1203) INSERT INTO sale_order
                 SELECT n, 'S' || printf('%05d', n), n * 1.5, CASE WHEN n % 3 = 0 THEN NULL ELSE 'Deliver to gate ' || n END,
                 '{\"lines\":[' || n || ',2],\"state\":\"sale\"}', n % 2 FROM x",
                "CREATE TABLE log (line TEXT)",
                "INSERT INTO log VALUES ('a')",
            ] {
                db.execute(&s.id, sql, 10, &cancel).await.unwrap();
            }
        });
        f(&mut a, &dir, s.clone());
        block(db.disconnect_source(&s.id));
        drop(a);
        let _ = DestroyWindow(h);
    }
    let _ = std::fs::remove_dir_all(dir);
}

fn block<T>(f: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(Box::pin(f))
}

fn shot(a: &mut App, name: &str) {
    a.paint();
    if let Some(d) = std::env::var_os("OSIRIS_SNAPSHOT_DIR") {
        std::fs::create_dir_all(&d).unwrap();
        a.snapshot(&Path::new(&d).join(name)).unwrap();
    }
}

fn wait(a: &mut App, what: &str, mut ok: impl FnMut(&mut App) -> bool) {
    let t = std::time::Instant::now();
    loop {
        a.poll_panels();
        a.paint();
        if ok(a) {
            return;
        }
        assert!(t.elapsed().as_secs() < 15, "timed out: {what}: {:?}, {:?}", tree(a, |p| p.labels()), a.with_dialog(|d, _| d.as_any().downcast_mut::<Editor>().map(|e| e.status.clone())));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn key(a: &mut App, keys: &str) {
    let mut held = [0u8; 256];
    let mut vk = VK_ESCAPE;
    for k in keys.split('+') {
        match k {
            "ctrl" => held[VK_CONTROL.0 as usize] = 0x80,
            "shift" => held[VK_SHIFT.0 as usize] = 0x80,
            "alt" => held[VK_MENU.0 as usize] = 0x80,
            "enter" => vk = VK_RETURN,
            "tab" => vk = VK_TAB,
            "esc" => vk = VK_ESCAPE,
            "up" => vk = VK_UP,
            "down" => vk = VK_DOWN,
            "left" => vk = VK_LEFT,
            "right" => vk = VK_RIGHT,
            "home" => vk = VK_HOME,
            "end" => vk = VK_END,
            "back" => vk = VK_BACK,
            "ins" => vk = VK_INSERT,
            "f2" => vk = VK_F2,
            "f12" => vk = VK_F12,
            "space" => vk = VK_SPACE,
            c => vk = VIRTUAL_KEY(c.to_uppercase().as_bytes()[0] as u16),
        }
    }
    unsafe {
        let _ = SetKeyboardState(&held);
        a.on_key(vk.0);
        let _ = SetKeyboardState(&[0; 256]);
    }
    a.paint();
}

fn text(a: &mut App, s: &str) {
    for c in s.chars() {
        a.on_char(c);
    }
    a.paint();
}

fn at(a: &mut App, x: f32, y: f32) {
    a.last_click.0 -= std::time::Duration::from_secs(5);
    a.on_mouse_move(x, y);
    a.on_mouse_down(x, y);
    a.on_mouse_up(x, y);
    a.paint();
}

fn drag(a: &mut App, from: (f32, f32), to: (f32, f32)) {
    a.last_click.0 -= std::time::Duration::from_secs(5);
    a.on_mouse_move(from.0, from.1);
    a.on_mouse_down(from.0, from.1);
    a.on_mouse_move(to.0, to.1);
    a.on_mouse_up(to.0, to.1);
    a.paint();
}

fn press(a: &mut App, h: Hit) {
    let r = a.hits.iter().rev().find(|(_, x)| *x == h).unwrap_or_else(|| panic!("no hit {h:?}")).0;
    at(a, r.x + r.w / 2., r.y + r.h / 2.);
}

/// The table's view, or the shown query result.
fn view<T>(a: &mut App, f: impl FnOnce(&mut DataView) -> T) -> T {
    a.panel::<Output, _>(OUT, |o, _| {
        let id = o.page_ids().first().copied().or(o.result_ids().last().copied()).expect("a view");
        f(o.view_mut(id).unwrap())
    })
    .unwrap()
}

/// The hit of a view's control, by its local id.
fn control(a: &mut App, id: u32) -> Hit {
    Hit::Panel(OUT, view(a, |v| v.id) * IDS + id)
}

fn cell(a: &mut App, r: usize, c: usize) -> Option<String> {
    view(a, |v| v.page.as_ref().unwrap().cell(r, c).map(str::to_owned))
}

fn click_cell(a: &mut App, r: usize, c: usize) {
    let q = view(a, |v| v.grid.cell_rect(r, c));
    at(a, q.x + 12., q.y + 12.);
}

fn idle(a: &mut App) {
    wait(a, "the rows", |a| view(a, |v| v.page.is_some() && !v.is_busy()));
}

fn open(a: &mut App, s: &DataSource, table: &str) {
    output::open_table(a, s.clone(), "main".into(), table.into());
    idle(a);
}

#[test]
fn table_tab_navigates_sorts_filters_and_copies() {
    with(|a, _, s| {
        open(a, &s, "sale_order");
        assert_eq!(a.focus, Focus::Panel(OUT));
        assert_eq!(a.docs[a.active].tab_title(a), "sale_order [Shop]");
        view(a, |v| assert_eq!(v.page.as_ref().unwrap().len(), v.limit() as usize));
        shot(a, "table.png");
        // Paging by button and by key.
        let next = control(a, 10);
        press(a, next);
        idle(a);
        assert_eq!(cell(a, 0, 0).as_deref(), Some("501"));
        view(a, |v| assert_eq!(v.page.as_ref().unwrap().label(0), "501"));
        key(a, "ctrl+alt+up");
        idle(a);
        assert_eq!(cell(a, 0, 0).as_deref(), Some("1"));
        // Mouse: a cell, a range by Shift and by dragging.
        click_cell(a, 1, 1);
        assert_eq!(view(a, |v| v.grid.lead()), Some((1, 1)));
        key(a, "ctrl+c");
        assert_eq!(sys::clipboard_get(a.hwnd).as_deref(), Some("S00002"));
        key(a, "shift+down");
        key(a, "shift+right");
        key(a, "ctrl+c");
        assert_eq!(sys::clipboard_get(a.hwnd).as_deref(), Some("S00002,3\r\nS00003,4.5"));
        let (p, q) = view(a, |v| (v.grid.cell_rect(4, 0), v.grid.cell_rect(6, 1)));
        drag(a, (p.x + 9., p.y + 9.), (q.x + 9., q.y + 9.));
        assert_eq!(view(a, |v| v.grid.selected_rows()), [4, 5, 6]);
        key(a, "ctrl+end");
        assert_eq!(view(a, |v| v.grid.lead()), Some((499, 5)));
        key(a, "ctrl+home");
        // A column edge resizes; the column does not sort.
        let w = view(a, |v| v.grid.cell_rect(0, 1));
        drag(a, (w.r() - 1., w.y - 12.), (w.r() + 59., w.y - 12.));
        view(a, |v| {
            assert!((v.grid.cell_rect(0, 1).w - w.w - 60.).abs() < 1.5);
            assert!(v.grid.sort.is_empty());
        });
        // The header sorts: ascending, descending, none.
        for (sort, first) in [(vec![(2, false)], "1"), (vec![(2, true)], "1203"), (vec![], "1")] {
            let h = view(a, |v| v.grid.cell_rect(0, 2));
            at(a, h.x + 40., h.y - 12.);
            idle(a);
            assert_eq!(view(a, |v| v.grid.sort.clone()), sort);
            assert_eq!(cell(a, 0, 0).as_deref(), Some(first));
        }
        // WHERE and ORDER BY fields.
        let field = control(a, 14);
        press(a, field);
        text(a, "id < 5");
        key(a, "tab");
        text(a, "name DESC");
        key(a, "enter");
        idle(a);
        view(a, |v| assert_eq!(v.page.as_ref().unwrap().len(), 4));
        assert_eq!(cell(a, 0, 0).as_deref(), Some("4"));
        // A wrong condition keeps the rows and tells why.
        press(a, field);
        text(a, " AND nope = 1");
        key(a, "enter");
        idle(a);
        shot(a, "filter-error.png");
        view(a, |v| assert_eq!(v.page.as_ref().unwrap().len(), 4));
        key(a, "esc");
        // Find in the page.
        key(a, "ctrl+f");
        text(a, "s00002");
        assert_eq!(view(a, |v| v.grid.lead()), Some((2, 1)));
        shot(a, "find.png");
        key(a, "esc");
        // Opening the table again shows the same tab.
        output::open_table(a, s.clone(), "main".into(), "sale_order".into());
        assert_eq!(a.docs.len(), 1);
        a.close_tab(0);
        assert!(a.panel::<Output, _>(OUT, |o, _| o.page_ids().is_empty()).unwrap());
    });
}

#[test]
fn table_tab_edits_submits_and_reverts() {
    with(|a, _, s| {
        open(a, &s, "sale_order");
        // Enter opens the cell; its own character does not count as typing, so NULL stays NULL.
        click_cell(a, 2, 3);
        key(a, "enter");
        a.on_char('\r');
        key(a, "enter");
        assert!(cell(a, 2, 3).is_none() && !view(a, |v| v.dirty()));
        // F2, a new value, Tab to the next cell.
        click_cell(a, 0, 1);
        key(a, "f2");
        text(a, "O'Brien");
        key(a, "tab");
        assert_eq!(cell(a, 0, 1).as_deref(), Some("O'Brien"));
        assert_eq!(view(a, |v| v.grid.lead()), Some((0, 2)));
        // Typing replaces, Ctrl+Backspace sets NULL.
        text(a, "42");
        key(a, "enter");
        click_cell(a, 1, 3);
        key(a, "ctrl+back");
        assert!(cell(a, 1, 3).is_none());
        // Delete a row, add one.
        click_cell(a, 4, 0);
        key(a, "ctrl+y");
        key(a, "alt+ins");
        let row = view(a, |v| v.grid.lead().unwrap().0);
        assert_eq!(row, 500);
        text(a, "5000");
        key(a, "tab");
        text(a, "New order");
        key(a, "enter");
        shot(a, "new-row.png");
        key(a, "ctrl+home");
        shot(a, "edits.png");
        let q = view(a, |v| v.grid.cell_rect(1, 1));
        a.on_mouse_move(q.x + 9., q.y + 9.);
        a.on_right_click(q.x + 9., q.y + 9.);
        assert!(a.menu.is_some());
        shot(a, "context.png");
        a.menu = None;
        // Leaving asks first.
        a.close_tab(0);
        a.paint();
        assert!(a.dialog.is_some() && a.docs.len() == 1);
        shot(a, "discard.png");
        a.close_dialog();
        // So do quitting and switching the project.
        assert!(!a.save_before_leaving() && a.dialog.is_some() && a.docs.len() == 1);
        a.close_dialog();
        a.focus = Focus::Editor;
        a.paint();
        key(a, "ctrl+enter");
        // A deleted row shows the statements before they run.
        wait(a, "the preview", |a| a.dialog.is_some());
        let sql = a.with_dialog(|d, _| d.as_any().downcast_mut::<editdlg::PreviewDialog>().unwrap().text().to_owned()).unwrap();
        assert!(sql.contains("DELETE FROM") && sql.contains("O''Brien") && sql.contains("5000"), "{sql}");
        shot(a, "preview.png");
        press(a, Hit::Dialog(editdlg::OK));
        assert!(a.dialog.is_none());
        wait(a, "submitted", |a| view(a, |v| !v.dirty() && !v.is_busy()));
        assert!(a.save_before_leaving());
        assert_eq!(cell(a, 0, 1).as_deref(), Some("O'Brien"));
        assert_eq!(cell(a, 0, 2).as_deref(), Some("42"));
        assert!(cell(a, 1, 3).is_none());
        assert_eq!(cell(a, 4, 0).as_deref(), Some("6"));
        let db = engine(a.notify()).db(a.project.as_deref());
        let r = block(db.execute(&s.id, "SELECT name, active, note FROM sale_order WHERE id = 5000", 10, &Default::default())).unwrap();
        assert_eq!(r.rows, [[Some("New order".to_owned()), Some("1".into()), None]]);
        // Revert drops everything; a failed submit keeps the changes.
        click_cell(a, 0, 1);
        key(a, "ctrl+back");
        key(a, "ctrl+enter");
        idle(a);
        assert!(view(a, |v| v.dirty()), "NOT NULL refuses the change");
        shot(a, "submit-error.png");
        key(a, "ctrl+alt+z");
        assert!(!view(a, |v| v.dirty()));
        assert_eq!(cell(a, 0, 1).as_deref(), Some("O'Brien"));
        // Paste fills cells from the selection on.
        sys::clipboard_set(a.hwnd, "x\t1\r\ny\t2");
        click_cell(a, 6, 1);
        key(a, "ctrl+v");
        assert_eq!((cell(a, 6, 1).as_deref(), cell(a, 7, 2).as_deref()), (Some("x"), Some("2")));
        key(a, "ctrl+alt+z");
        assert!(!view(a, |v| v.dirty()));
    });
}

#[test]
fn table_without_key_is_read_only() {
    with(|a, _, s| {
        open(a, &s, "log");
        click_cell(a, 0, 0);
        key(a, "f2");
        text(a, "zz");
        key(a, "ctrl+back");
        key(a, "alt+ins");
        view(a, |v| assert!(!v.dirty() && v.page.as_ref().unwrap().len() == 1));
        shot(a, "read-only.png");
    });
}

#[test]
fn value_panel_and_aggregates() {
    with(|a, _, s| {
        open(a, &s, "sale_order");
        click_cell(a, 0, 4);
        let panel = control(a, 13);
        press(a, panel);
        shot(a, "value.png");
        // The JSON opens pretty-printed; an edit is applied as a pending change.
        let field = control(a, 30 + value::TEXT);
        let r = a.hits.iter().rev().find(|(_, h)| *h == field).unwrap().0;
        at(a, r.x + 20., r.y + 10.);
        key(a, "ctrl+a");
        text(a, "[1]");
        let apply = control(a, 30 + value::APPLY);
        press(a, apply);
        assert_eq!(cell(a, 0, 4).as_deref(), Some("[1]"));
        let null = control(a, 30 + value::SET_NULL);
        press(a, null);
        assert_eq!(cell(a, 0, 4), None);
        key(a, "ctrl+alt+z");
        // Numbers of the selection.
        click_cell(a, 0, 2);
        key(a, "shift+down");
        key(a, "shift+down");
        let tab = control(a, 30 + value::TAB_AGGREGATES);
        press(a, tab);
        shot(a, "aggregates.png");
        // The panel's edge resizes it.
        let split = control(a, 21);
        let r = a.hits.iter().rev().find(|(_, h)| *h == split).unwrap().0;
        drag(a, (r.x + 3., r.y + 200.), (r.x - 97., r.y + 200.));
        let r2 = a.hits.iter().rev().find(|(_, h)| *h == split).unwrap().0;
        assert!((r.x - r2.x - 100.).abs() < 2.);
        let close = control(a, 30 + value::CLOSE);
        press(a, close);
        assert!(!a.hits.iter().any(|(_, h)| *h == split));
        // The transposed grid keeps the selection and the keys follow it.
        click_cell(a, 0, 1);
        let id = view(a, |v| v.id) * IDS;
        a.with_panel(OUT, |p, a| p.action(a, id + 192));
        a.paint();
        key(a, "down");
        assert_eq!(view(a, |v| v.grid.lead()), Some((0, 2)));
        shot(a, "transposed.png");
    });
}

#[test]
fn export_writes_all_rows() {
    with(|a, dir, s| {
        open(a, &s, "sale_order");
        let button = control(a, 12);
        press(a, button);
        shot(a, "export-menu.png");
        a.menu = None;
        let id = view(a, |v| v.id) * IDS;
        for (format, name) in [(0u32, "orders.csv"), (1, "orders.tsv"), (2, "orders.json"), (3, "orders.sql")] {
            a.with_panel(OUT, |p, a| p.action(a, id + 160));
            a.with_dialog(|d, a| d.action(a, 20 + format));
            a.paint();
            press(a, Hit::Dialog(10));
            press(a, Hit::Dialog(3));
            key(a, "ctrl+a");
            let path = dir.join(name);
            text(a, &path.to_string_lossy());
            if format == 0 {
                shot(a, "export.png");
            }
            press(a, Hit::Dialog(6));
            assert!(a.dialog.is_none());
            wait(a, name, |a| a.notices.iter().any(|n| n.body.ends_with(name)));
            assert_eq!(a.notices.last().unwrap().title, "1203 rows exported");
            let out = std::fs::read_to_string(&path).unwrap();
            match format {
                0 | 1 => assert_eq!(out.lines().count(), 1204),
                2 => {
                    let v: Vec<serde_json::Value> = serde_json::from_str(&out).unwrap();
                    assert_eq!((v.len(), v[1202]["id"].as_i64(), v[2]["note"].is_null()), (1203, Some(1203), true));
                }
                _ => {
                    assert_eq!(out.lines().count(), 1203);
                    assert!(out.starts_with("INSERT INTO sale_order (id, name, amount_total, note, payload, active) VALUES (1, 'S00001', 1.5,"));
                }
            }
            assert!(!dir.join(format!("{name}.part")).exists());
        }
        // Copy the page from the export menu.
        a.with_panel(OUT, |p, a| p.action(a, id + 161));
        wait(a, "clipboard", |a| sys::clipboard_get(a.hwnd).is_some_and(|t| t.starts_with("id,name,") && t.lines().count() == 501));
    });
}

#[test]
fn console_runs_statements_into_result_tabs() {
    with(|a, _, s| {
        console::open(a, &s);
        a.paint();
        assert_eq!(a.docs.len(), 1);
        let sql = "SELECT id, name FROM sale_order;\nUPDATE log SET line = 'b';\nSELECT count(*) AS n FROM sale_order WHERE id > 1000;\n";
        a.docs[0].doc.insert(sql, crate::model::editor::EditKind::Other);
        a.paint();
        // The statement at the caret.
        (a.docs[0].doc.caret, a.docs[0].doc.anchor) = (3, 3);
        a.focus = Focus::Editor;
        key(a, "ctrl+enter");
        assert_eq!((a.focus, a.bottom_tool), (Focus::Editor, Some(OUT)));
        let done = |a: &mut App| a.panel::<Output, _>(OUT, |o, _| !o.running()).unwrap();
        wait(a, "first run", done);
        assert_eq!(cell(a, 499, 1).as_deref(), Some("S00500"));
        shot(a, "result.png");
        // A result sorts in place and pages.
        let h = view(a, |v| v.grid.cell_rect(0, 0));
        at(a, h.x + 20., h.y - 12.);
        let h = view(a, |v| v.grid.cell_rect(0, 0));
        at(a, h.x + 20., h.y - 12.);
        assert_eq!(cell(a, 0, 0).as_deref(), Some("500"));
        key(a, "ctrl+alt+down");
        idle(a);
        assert_eq!(cell(a, 0, 0).as_deref(), Some("501"));
        // The whole selection, one after the other; its results replace the former ones.
        a.focus = Focus::Editor;
        key(a, "ctrl+a");
        key(a, "ctrl+enter");
        // The UPDATE has no WHERE: the editor asks.
        press(a, Hit::View(0x50000 + 11));
        wait(a, "second run", done);
        assert_eq!(a.panel::<Output, _>(OUT, |o, _| o.result_ids().len()).unwrap(), 2);
        assert_eq!(cell(a, 0, 0).as_deref(), Some("203"));
        let log = a.panel::<Output, _>(OUT, |o, _| o.log_text()).unwrap();
        assert!(log.contains("1 row affected") && log.contains("500+ rows retrieved"), "{log}");
        // An error shows in the log.
        a.docs[0].doc.insert("SELECT nope;", crate::model::editor::EditKind::Other);
        (a.docs[0].doc.caret, a.docs[0].doc.anchor) = (3, 3);
        a.focus = Focus::Editor;
        key(a, "ctrl+enter");
        wait(a, "third run", done);
        shot(a, "log.png");
        let log = a.panel::<Output, _>(OUT, |o, _| o.log_text()).unwrap();
        assert!(log.lines().last().unwrap().starts_with("! "), "{log}");
        let _ = std::fs::remove_dir_all(engine::consoles_dir().join(&s.id));
    });
}

fn tree<V>(a: &mut App, f: impl FnOnce(&mut Explorer) -> V) -> V {
    a.panel::<Explorer, _>(Tool::Database, |p, _| f(p)).unwrap()
}

/// Waits for a row, then clicks it (`n` times).
fn row(a: &mut App, label: &str, n: u32) {
    let l = label.to_owned();
    wait(a, label, move |a| tree(a, |p| p.labels().contains(&l)));
    tree(a, |p| p.scroll_to(label));
    a.paint();
    let h = tree(a, |p| p.row_hit(label));
    let r = a.hit_rect(h);
    assert!(r.w > 0., "{label} is not painted");
    a.last_click.0 -= std::time::Duration::from_secs(5);
    for _ in 0..n {
        a.on_mouse_down(r.r() - 24., r.y + r.h / 2.);
        a.on_mouse_up(r.r() - 24., r.y + r.h / 2.);
    }
    a.paint();
}

fn act(a: &mut App, id: u32) {
    a.with_panel(Tool::Database, |p, a| p.action(a, id));
    a.paint();
}

#[test]
fn explorer_opens_a_table_from_the_keyboard() {
    with(|a, _, _| {
        a.show_tool(Tool::Database);
        a.paint();
        a.focus = Focus::Panel(Tool::Database);
        key(a, "down");
        key(a, "right");
        wait(a, "schemas", |a| tree(a, |p| p.labels() == ["Shop", "main"]));
        key(a, "right");
        key(a, "right");
        wait(a, "folders", |a| tree(a, |p| p.labels() == ["Shop", "main", "tables"]));
        key(a, "right");
        key(a, "right");
        assert_eq!(tree(a, |p| p.labels()), ["Shop", "main", "tables", "log", "sale_order"]);
        // Typing finds a table.
        text(a, "sale");
        assert_eq!(tree(a, |p| p.lead_label()), "sale_order");
        key(a, "esc");
        key(a, "right");
        wait(a, "columns", |a| tree(a, |p| p.labels().contains(&"columns".into())));
        row(a, "columns", 2);
        row(a, "amount_total", 1);
        shot(a, "tree.png");
        // Left goes to the parent, a double click opens the data.
        key(a, "left");
        assert_eq!(tree(a, |p| p.lead_label()), "columns");
        row(a, "sale_order", 2);
        idle(a);
        assert_eq!(a.docs[0].tab_title(a), "sale_order [Shop]");
        // The DDL of the selected table.
        press(a, Hit::Panel(Tool::Database, 6));
        wait(a, "ddl", |a| a.with_dialog(|d, _| d.as_any().downcast_mut::<Editor>().is_some_and(|e| e.fields[0].text.contains("CREATE TABLE"))).unwrap());
        shot(a, "ddl.png");
        a.close_dialog();
        a.theme = crate::theme::Theme::LIGHT;
        shot(a, "light.png");
        let grid = control(a, GRID);
        press(a, grid);
        assert_eq!(a.focus, Focus::Panel(OUT));
    });
}

#[test]
fn explorer_changes_objects_and_keeps_its_place() {
    with(|a, _, s| {
        a.show_tool(Tool::Database);
        a.paint();
        for r in ["Shop", "main", "tables"] {
            row(a, r, 2);
        }
        row(a, "log", 1);
        act(a, 202);
        a.with_dialog(|d, a| d.key(a, VK_BACK.0, &crate::win::input::mods()));
        text(a, "journal");
        key(a, "enter");
        wait(a, "renamed", |a| tree(a, |p| p.labels() == ["Shop", "main", "tables", "journal", "sale_order"]));
        row(a, "journal", 1);
        // A template lands in the console.
        act(a, 222);
        wait(a, "script", |a| a.docs.iter().any(|d| d.doc.rope.to_string().contains("insert into journal (line)\nvalues (?);")));
        act(a, 203);
        shot(a, "drop.png");
        key(a, "enter");
        wait(a, "dropped", |a| tree(a, |p| p.labels() == ["Shop", "main", "tables", "sale_order"]));
        act(a, 201);
        assert_eq!(tree(a, |p| p.labels()), ["Shop"]);
        act(a, 200);
        assert_eq!(tree(a, |p| p.labels().len()), 4);
        // Deactivating forgets what was read.
        row(a, "Shop", 1);
        act(a, 3);
        assert_eq!(tree(a, |p| p.labels()), ["Shop"]);
        let _ = std::fs::remove_dir_all(engine::consoles_dir().join(&s.id));
    });
}

/// `OSIRIS_PG_PORT`: a scratch server (trust authentication, user `qa`); makes its own databases `qa_tree_*`.
#[test]
#[ignore]
fn explorer_lists_the_databases_of_a_server() {
    let port: u16 = std::env::var("OSIRIS_PG_PORT").unwrap().parse().unwrap();
    with(|a, _, _| {
        let mut s = DataSource { name: "local".into(), id: fresh_id(), driver: D::Postgres, host: "127.0.0.1".into(), port: Some(port), user: "qa".into(), database: "postgres".into(), ..Default::default() };
        s.introspection.all_databases = false;
        s.introspection.databases = vec!["qa_tree_crm".into(), "qa_tree_shop".into()];
        block(async {
            let db = engine(a.notify()).db(a.project.as_deref());
            let mut all = db.sources().unwrap();
            let shop = DataSource { id: fresh_id(), database: "qa_tree_shop".into(), ..s.clone() };
            let main = DataSource { id: fresh_id(), ..s.clone() };
            let kept = all.clone();
            all.extend([shop.clone(), main.clone()]);
            db.save_sources(all).await.unwrap();
            let cancel = ide_core::CancellationToken::new();
            for q in ["drop database if exists qa_tree_shop with (force)", "drop database if exists qa_tree_crm with (force)", "create database qa_tree_shop", "create database qa_tree_crm"] {
                db.execute(&main.id, q, 0, &cancel).await.unwrap();
            }
            for q in [
                "create schema empty",
                "create table sale_order (id serial primary key, name text)",
                "create table sale_order_line (id serial primary key, order_id int references sale_order, qty int)",
                "create index line_qty on sale_order_line (qty)",
                "create view big as select * from sale_order",
                "create function order_total(o int) returns bigint language sql as 'select sum(qty) from sale_order_line where order_id = o'",
                "insert into sale_order (name) values ('S00001')",
            ] {
                db.execute(&shop.id, q, 0, &cancel).await.unwrap();
            }
            db.disconnect_source(&shop.id).await;
            db.disconnect_source(&main.id).await;
            db.save_sources(kept).await.unwrap();
        });
        // Test Connection says it worked.
        a.show_tool(Tool::Database);
        a.paint();
        let d = Editor::new(a, s.clone(), 2);
        a.open_dialog(Box::new(d));
        a.paint();
        press(a, Hit::Dialog(100));
        text(a, "local");
        press(a, Hit::Dialog(8));
        wait(a, "test", |a| a.with_dialog(|d, _| d.as_any().downcast_mut::<Editor>().is_some_and(|e| e.status.starts_with("Succeeded ("))).unwrap());
        shot(a, "pg-test.png");
        // OK connects and opens it.
        press(a, Hit::Dialog(9));
        wait(a, "databases", |a| tree(a, |p| p.labels()) == ["local", "postgres", "qa_tree_crm", "qa_tree_shop", "Shop"]);
        assert!(tree(a, |p| p.badge("local")).starts_with("3 of "));
        // Another database of the server, down to the columns.
        row(a, "qa_tree_shop", 2);
        row(a, "public", 2);
        row(a, "tables", 2);
        assert_eq!(tree(a, |p| p.labels()), ["local", "postgres", "qa_tree_crm", "qa_tree_shop", "empty", "public", "tables", "sale_order", "sale_order_line", "views", "routines", "sequences", "Shop"]);
        for r in ["routines", "sequences", "views", "sale_order_line", "columns", "foreign keys", "indexes"] {
            row(a, r, if r == "sale_order_line" { 1 } else { 2 });
            if r == "sale_order_line" {
                a.focus = Focus::Panel(Tool::Database);
                key(a, "right");
            }
        }
        shot(a, "pg-tree.png");
        // Its data, its DDL and its console work in that database.
        row(a, "sale_order", 2);
        idle(a);
        assert_eq!(a.docs[0].tab_title(a), "sale_order [local: qa_tree_shop]");
        assert_eq!(cell(a, 0, 1).as_deref(), Some("S00001"));
        row(a, "order_total", 2);
        wait(a, "ddl", |a| a.with_dialog(|d, _| d.as_any().downcast_mut::<Editor>().is_some_and(|e| e.fields[0].text.contains("order_total"))).unwrap());
        a.close_dialog();
        row(a, "public", 1);
        act(a, 17);
        let i = a.active;
        a.docs[i].doc.insert("SELECT current_database() AS db;", crate::model::editor::EditKind::Other);
        a.focus = Focus::Editor;
        key(a, "ctrl+enter");
        wait(a, "query", |a| a.panel::<Output, _>(OUT, |o, _| !o.running() && !o.result_ids().is_empty()).unwrap());
        let got = a.panel::<Output, _>(OUT, |o, _| {
            let id = *o.result_ids().last().unwrap();
            o.view_mut(id).unwrap().page.as_ref().unwrap().cell(0, 0).map(str::to_owned)
        });
        assert_eq!(got.flatten().as_deref(), Some("qa_tree_shop"));
        shot(a, "pg-console.png");
        // A schema without tables, and the way to the referenced table.
        row(a, "empty", 2);
        wait(a, "empty", |a| tree(a, |p| p.labels().contains(&"Empty".into())));
        row(a, "foreign-key #1", 1);
        act(a, 211);
        assert_eq!(tree(a, |p| p.lead_label()), "sale_order");
        // Hiding a database.
        let h = tree(a, |p| p.badge_hit("local"));
        a.with_panel(Tool::Database, |p, a| {
            let Hit::Panel(_, id) = h else { unreachable!() };
            p.click(a, id, 0., 0., 1)
        });
        shot(a, "pg-pick.png");
        let i = a.menu.as_ref().unwrap().items.iter().filter(|i| i.label != "All databases" && !i.separator).position(|i| i.label == "qa_tree_crm").unwrap();
        act(a, 1000 + i as u32);
        a.menu = None;
        assert!(tree(a, |p| p.badge("local")).starts_with("2 of "));
        assert!(!tree(a, |p| p.labels()).contains(&"qa_tree_crm".into()));
        // Creating and dropping a schema refreshes in place.
        row(a, "qa_tree_shop", 1);
        act(a, 209);
        text(a, "extra");
        key(a, "enter");
        wait(a, "created", |a| tree(a, |p| p.labels().contains(&"extra".into())));
        row(a, "extra", 1);
        act(a, 203);
        shot(a, "pg-drop.png");
        key(a, "enter");
        wait(a, "dropped", |a| !tree(a, |p| p.labels().contains(&"extra".into())));
        a.theme = crate::theme::Theme::LIGHT;
        shot(a, "pg-light.png");
        // A server that does not answer explains itself in the tree.
        let db = engine(a.notify()).db(a.project.as_deref());
        block(db.disconnect_source(&s.id));
        let _ = std::fs::remove_dir_all(engine::consoles_dir());
    });
}
