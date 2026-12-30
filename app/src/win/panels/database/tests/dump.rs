//! Export, restore and script files: the dialogs by real clicks and keys, and (ignored) against
//! the scratch PostgreSQL server of `OSIRIS_PG_PORT`.

use super::super::dumpdlg::{CHECK, DumpDialog, RUN, Scope};
use super::super::dumprun::{self, Status};
use super::*;
use ide_db::tools::{DbDumpFormat, DbTool};

const DUMP: u32 = 250;
const RESTORE: u32 = 251;
const RUN_SCRIPT: u32 = 252;
const FILE: u32 = 3;

fn dialog<V>(a: &mut App, f: impl FnOnce(&mut DumpDialog) -> V) -> V {
    a.with_dialog(|d, _| f(d.as_any().downcast_mut::<DumpDialog>().expect("the dump dialog"))).expect("a dialog")
}
fn type_in(a: &mut App, field: u32, s: &str) {
    a.paint();
    press(a, Hit::Dialog(field));
    key(a, "ctrl+a");
    text(a, s);
}
/// Everything in a menu, `parent/child`.
fn menu(a: &App) -> Vec<String> {
    fn walk(v: &[MenuItem], at: &str, out: &mut Vec<String>) {
        for i in v.iter().filter(|i| !i.separator) {
            out.push(format!("{at}{}{}", i.label, if i.enabled { "" } else { " (off)" }));
            walk(&i.children, &format!("{at}{}/", i.label), out);
        }
    }
    let mut out = vec![];
    walk(&a.menu.as_ref().expect("a menu").items, "", &mut out);
    out
}
fn context(a: &mut App, label: &str) -> Vec<String> {
    row(a, label, 1);
    let Hit::Panel(t, id) = tree(a, |p| p.row_hit(label)) else { unreachable!() };
    a.with_panel(t, |p, a| p.context(a, id, 20., 20.));
    let m = menu(a);
    a.menu = None;
    m
}
fn run_text(a: &mut App) -> (Status, String, String) {
    a.panel::<Output, _>(OUT, |o, _| {
        let r = o.runs.last().expect("a run");
        (r.status, r.header(), r.text())
    })
    .unwrap()
}
fn finished(a: &mut App) -> (Status, String) {
    wait(a, "the run", |a| run_text(a).0 != Status::Running);
    let (s, h, t) = run_text(a);
    (s, format!("{h}\n{t}"))
}
/// Runs on the engine's runtime: connections belong to the runtime that opened them.
fn on<T: Send + 'static>(a: &App, f: impl FnOnce(std::sync::Arc<DbManager>) -> std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send>>) -> T {
    let e = engine(a.notify());
    let job = f(e.db(a.project.as_deref()));
    let (tx, rx) = std::sync::mpsc::channel();
    e.spawn(async move {
        let _ = tx.send(job.await);
    });
    rx.recv().unwrap()
}
fn query(a: &App, target: &str, sql: &str) -> String {
    let (t, q) = (target.to_owned(), sql.to_owned());
    let r = on(a, |db| Box::pin(async move { db.execute(&t, &q, 10_000, &ide_core::CancellationToken::new()).await })).unwrap_or_else(|e| panic!("{sql}: {}", e.message));
    r.rows.iter().map(|r| r.iter().map(|c| c.clone().unwrap_or("∅".into())).collect::<Vec<_>>().join("|")).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_script_file_runs_statement_by_statement() {
    with(|a, dir, s| {
        a.show_tool(Tool::Database);
        a.paint();
        assert!(context(a, "Shop").contains(&"SQL Scripts/Run SQL Script…".to_owned()));
        assert!(!context(a, "Shop").iter().any(|m| m.starts_with("Import/Export")), "SQLite has no client tools");
        let folder = dir.join("Tập lệnh ế");
        std::fs::create_dir_all(&folder).unwrap();
        let (one, two) = (folder.join("một.sql"), folder.join("two.sql"));
        std::fs::write(&one, "CREATE TABLE khach (ten TEXT);\n-- một\nINSERT INTO khach VALUES ('Nguyễn; Dũng');\n\nINSERT INTO nope\nVALUES (1);\nINSERT INTO khach VALUES ('sau lỗi');\n").unwrap();
        std::fs::write(&two, "SELECT * FROM khach;\n").unwrap();
        row(a, "Shop", 1);
        act(a, RUN_SCRIPT);
        // A file that is not there is said in the dialog, which stays.
        type_in(a, 1, "C:\\không có.sql");
        key(a, "ctrl+enter");
        assert!(a.dialog.is_some());
        type_in(a, 1, &one.to_string_lossy());
        key(a, "enter");
        text(a, &two.to_string_lossy());
        shot(a, "script-dialog.png");
        // By default the first error stops it.
        key(a, "ctrl+enter");
        assert!(a.dialog.is_none());
        let (status, t) = finished(a);
        assert_eq!(status, Status::Failed, "{t}");
        assert!(t.contains("một.sql:5> failed: ") && t.contains("!     INSERT INTO nope\n!     VALUES (1)"), "{t}");
        assert!(t.contains("2 statements ran on Shop.") && t.contains("1 statement failed."), "{t}");
        assert_eq!(query(a, &s.id, "SELECT * FROM khach"), "Nguyễn; Dũng");
        shot(a, "script-failed.png");
        let n = a.notices.last().unwrap();
        assert!(matches!(&n.actions[0].1, Action::Location(p, 4) if *p == one), "{:?}", n.title);
        // Change Options… keeps what was typed; without the check box it goes on after errors.
        press(a, Hit::Panel(OUT, dumprun::OPTIONS));
        press(a, Hit::Dialog(3));
        press(a, Hit::Dialog(4));
        let (status, t) = finished(a);
        assert_eq!(status, Status::Failed);
        assert!(t.contains("two.sql:1> SELECT * FROM khach  — 3 rows retrieved"), "{t}");
        assert!(t.contains("3 statements ran") && t.contains("2 statements failed."), "{t}");
        // The tree knows the new table.
        row(a, "Shop", 2);
        wait(a, "tree", |a| tree(a, |p| p.labels()).len() > 1);
        assert_eq!(a.panel::<Output, _>(OUT, |o, _| o.runs.len()), Some(2));
        press(a, Hit::Panel(OUT, 731));
        press(a, Hit::Panel(OUT, 730));
        assert_eq!(a.panel::<Output, _>(OUT, |o, _| o.runs.len()), Some(0));
    });
}

#[test]
fn a_long_script_stops() {
    with(|a, dir, s| {
        let p = dir.join("long.sql");
        let mut sql = "CREATE TABLE n (i INTEGER);\n".to_owned();
        for i in 0..20_000 {
            sql.push_str(&format!("INSERT INTO n VALUES ({i});\n"));
        }
        std::fs::write(&p, sql).unwrap();
        a.show_tool(Tool::Database);
        a.paint();
        row(a, "Shop", 1);
        act(a, RUN_SCRIPT);
        type_in(a, 1, &p.to_string_lossy());
        press(a, Hit::Dialog(4));
        wait(a, "progress", |a| run_text(a).1.contains(" of 20001…"));
        shot(a, "script-running.png");
        press(a, Hit::Panel(OUT, dumprun::STOP));
        let (status, t) = finished(a);
        assert_eq!(status, Status::Stopped, "{t}");
        let n: usize = query(a, &s.id, "SELECT count(*) FROM n").parse().unwrap();
        assert!(n > 0 && n < 20_000, "{n}");
    });
}

fn mysql(a: &App) -> DataSource {
    let s = DataSource { name: "web".into(), id: fresh_id(), driver: D::Mysql, host: "db.test".into(), user: "app".into(), ..Default::default() };
    let db = engine(a.notify()).db(a.project.as_deref());
    block(db.save_sources(vec![s.clone()])).unwrap();
    s
}

#[test]
fn the_mysql_dialogs_build_their_commands() {
    with(|a, dir, _| {
        let s = mysql(a);
        a.show_tool(Tool::Database);
        a.paint();
        let m = context(a, "web");
        assert!(m.contains(&"Import/Export/Export with 'mysqldump'…".to_owned()) && m.contains(&"Import/Export/Restore with 'mysql'…".to_owned()), "{m:?}");
        let scope = |table: &str| Scope { source: s.clone(), database: String::new(), schema: "shop".into(), table: table.into() };
        let d = DumpDialog::new(a, scope("items"), false);
        a.open_dialog(Box::new(d));
        type_in(a, FILE, "C:\\out\\shop.sql");
        press(a, Hit::Dialog(CHECK + 5));
        type_in(a, 8, "--hex-blob --where=\"id > 5\"");
        shot(a, "mysqldump.png");
        let p = dialog(a, |d| d.command().to_owned());
        assert_eq!(
            p,
            "mysqldump --host=db.test --port=3306 --user=app --protocol=TCP --ssl-mode=PREFERRED --hex-blob '--where=id > 5' '--result-file=C:\\out\\shop.sql' --routines --single-transaction --no-tablespaces --verbose shop items"
        );
        // Several databases, or all: no tables.
        type_in(a, 4, "shop, crm");
        assert!(dialog(a, |d| d.command().ends_with("--databases shop crm")));
        type_in(a, 4, " ");
        assert!(dialog(a, |d| d.command().ends_with("--all-databases")));
        a.close_dialog();
        // Restore: the dump decides whether a database is needed.
        let file = dir.join("shop.sql");
        std::fs::write(&file, "-- MySQL dump 10.13\n--\n-- Host: x\nDROP TABLE IF EXISTS `items`;\n").unwrap();
        let d = DumpDialog::new(a, Scope { schema: String::new(), ..scope("") }, true);
        a.open_dialog(Box::new(d));
        type_in(a, 1, "C:\\Windows\\System32\\cmd.exe");
        type_in(a, FILE, &file.to_string_lossy());
        wait(a, "the header", |a| dialog(a, |d| d.hints().iter().any(|h| h.contains("does not create its database"))));
        assert!(!a.hits.iter().any(|h| h.1 == Hit::Dialog(RUN)));
        std::fs::write(&file, "--\n-- PostgreSQL database dump\n--\n").unwrap();
        type_in(a, FILE, &file.to_string_lossy());
        wait(a, "the header", |a| dialog(a, |d| d.hints().iter().any(|h| h.contains("PostgreSQL dump"))));
        shot(a, "mysql-restore.png");
    });
}

fn live(f: impl FnOnce(&mut App, &Path, DataSource, u16)) {
    let port: u16 = std::env::var("OSIRIS_PG_PORT").unwrap().parse().unwrap();
    assert_ne!(port, 5432);
    with(|a, dir, _| {
        let s = DataSource { name: "local".into(), id: fresh_id(), driver: D::Postgres, host: "127.0.0.1".into(), port: Some(port), user: "qa".into(), database: "qa_dump".into(), ..Default::default() };
        let db = engine(a.notify()).db(a.project.as_deref());
        block(db.save_sources(vec![s.clone()])).unwrap();
        a.show_tool(Tool::Database);
        a.paint();
        f(a, dir, s.clone(), port);
        on(a, |db| Box::pin(async move { db.disconnect_source(&s.id).await }));
    });
}

fn seed(a: &App, s: &DataSource) {
    for sql in [
        "DROP SCHEMA IF EXISTS \"Bán hàng\" CASCADE",
        "DROP SCHEMA public CASCADE",
        "CREATE SCHEMA public",
        "CREATE SCHEMA \"Bán hàng\"",
        "CREATE TABLE sale_order (id serial PRIMARY KEY, name text NOT NULL, total numeric(12,2), at timestamptz DEFAULT now(), data jsonb, raw bytea)",
        "INSERT INTO sale_order (name, total, data, raw) SELECT 'Đơn hàng số ' || n || E'\\tế\\n''x''', n * 1.25, jsonb_build_object('khách', 'Nguyễn ' || n), decode(lpad(to_hex(n), 8, '0'), 'hex') FROM generate_series(1, 500) n",
        "INSERT INTO sale_order (name) VALUES ('')",
        "CREATE TABLE \"Bán hàng\".\"Khách hàng\" (\"Tên\" text)",
        "INSERT INTO \"Bán hàng\".\"Khách hàng\" VALUES ('Dũng'), (NULL)",
        "CREATE VIEW big_order AS SELECT * FROM sale_order WHERE total > 100",
        "CREATE FUNCTION twice(n int) RETURNS int LANGUAGE sql AS $$ SELECT n * 2; $$",
    ] {
        query(a, &s.id, sql);
    }
}
const ROWS: &str = "SELECT * FROM sale_order ORDER BY id";
const ALL: [&str; 4] = [ROWS, "SELECT * FROM \"Bán hàng\".\"Khách hàng\" ORDER BY 1", "SELECT count(*), sum(total) FROM big_order", "SELECT twice(21)"];

fn fresh(a: &App, s: &DataSource, name: &str) {
    let (id, name) = (s.id.clone(), name.to_owned());
    on(a, |db| {
        Box::pin(async move {
            let _ = db.drop_database(&id, &name, &format!("DROP DATABASE IF EXISTS \"{name}\"")).await;
            db.create_database(&id, "template1", &format!("CREATE DATABASE \"{name}\"")).await
        })
    })
    .unwrap();
}
fn remove(a: &App, s: &DataSource, name: &str) {
    let (id, name) = (s.id.clone(), name.to_owned());
    on(a, |db| Box::pin(async move { db.drop_database(&id, &name, &format!("DROP DATABASE IF EXISTS \"{name}\"")).await })).unwrap();
}
fn open(a: &mut App, s: &DataSource, database: &str, restore: bool) {
    let d = DumpDialog::new(a, Scope { source: s.clone(), database: database.into(), schema: String::new(), table: String::new() }, restore);
    a.open_dialog(Box::new(d));
}
fn ready(a: &mut App) {
    wait(a, "Run", |a| a.hits.iter().any(|h| h.1 == Hit::Dialog(RUN)) && dialog(a, |d| d.settled()));
}

/// Every format, to a folder and file with Vietnamese letters and spaces, and back.
#[test]
#[ignore]
fn live_dumps_come_back_the_same() {
    live(|a, dir, s, _| {
        seed(a, &s);
        let folder = dir.join("Thư mục xuất ế");
        std::fs::create_dir_all(&folder).unwrap();
        for (format, name, label) in [(DbDumpFormat::Plain, "bản sao.sql", "plain"), (DbDumpFormat::Custom, "bản sao.dump", "custom"), (DbDumpFormat::Directory, "bản sao", "directory"), (DbDumpFormat::Tar, "ascii.tar", "tar")] {
            let file = folder.join(name);
            open(a, &s, "qa_dump", false);
            dialog(a, |d| d.form.dump.format = format);
            type_in(a, FILE, &file.to_string_lossy());
            ready(a);
            if format == DbDumpFormat::Plain {
                shot(a, "pg-dump.png");
                a.set_theme("Light");
                shot(a, "pg-dump-light.png");
                a.set_theme("Dark");
            }
            press(a, Hit::Dialog(RUN));
            let (status, t) = finished(a);
            assert_eq!(status, Status::Done, "{t}");
            assert!(t.contains(&format!("--file={}", file.display())) || t.contains(&format!("'--file={}'", file.display())), "{t}");
            assert!(file.exists());
            assert_eq!(std::fs::read_dir(&folder).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with("osiris")).count(), 0);
            shot(a, &format!("run-{label}.png"));

            let to = format!("qa_dump_{label}");
            fresh(a, &s, &to);
            open(a, &s, &to, true);
            type_in(a, FILE, &file.to_string_lossy());
            ready(a);
            assert_eq!(dialog(a, |d| d.form.tool), if format == DbDumpFormat::Plain { DbTool::Psql } else { DbTool::PgRestore });
            shot(a, &format!("restore-{label}.png"));
            press(a, Hit::Dialog(RUN));
            let (status, t) = finished(a);
            assert_eq!(status, Status::Done, "{t}");
            for q in ALL {
                assert_eq!(query(a, &format!("{}:{to}", s.id), q), query(a, &s.id, q), "{label}: {q}");
            }
            assert_eq!(query(a, &s.id, ROWS).matches("Đơn hàng số").count(), 500);
            // Into the same database again: it fails, says why, and leaves the rows alone.
            press(a, Hit::Panel(OUT, dumprun::OPTIONS));
            ready(a);
            press(a, Hit::Dialog(RUN));
            let (status, t) = finished(a);
            assert_eq!(status, Status::Failed, "{t}");
            assert!(t.contains("already exists") && t.contains("Failed with exit code"), "{t}");
            assert!(a.notices.last().unwrap().title.contains("failed: local: "));
            if format == DbDumpFormat::Custom {
                shot(a, "restore-failed.png");
                // With DROP it asks first, then replaces them.
                press(a, Hit::Panel(OUT, dumprun::OPTIONS));
                ready(a);
                press(a, Hit::Dialog(CHECK + 1));
                press(a, Hit::Dialog(CHECK + 2));
                query(a, &format!("{}:{to}", s.id), "DELETE FROM sale_order WHERE id > 7");
                press(a, Hit::Dialog(RUN));
                shot(a, "restore-warning.png");
                key(a, "esc");
                ready(a);
                press(a, Hit::Dialog(RUN));
                key(a, "enter");
                a.paint();
                assert!(a.dialog.is_none());
                let (status, t) = finished(a);
                assert_eq!(status, Status::Done, "{t}");
                assert_eq!(query(a, &format!("{}:{to}", s.id), ROWS), query(a, &s.id, ROWS));
            }
            remove(a, &s, &to);
        }
    });
}

/// Names Windows cannot pass to the tools: a database, a table; and the menus of the tree.
#[test]
#[ignore]
fn live_names_outside_ascii() {
    live(|a, dir, s, _| {
        seed(a, &s);
        let name = "qa_dump_Dữ liệu";
        fresh(a, &s, name);
        let file = dir.join("t.dump");
        // From the tree: the table of a schema.
        row(a, "local", 2);
        wait(a, "databases", |a| tree(a, |p| p.labels()).iter().any(|l| l == "qa_dump"));
        row(a, "qa_dump", 2);
        wait(a, "schemas", |a| tree(a, |p| p.labels()).iter().any(|l| l == "Bán hàng"));
        for label in ["local", "qa_dump", "Bán hàng"] {
            let m = context(a, label);
            for item in ["SQL Scripts/Run SQL Script…", "Import/Export/Export with 'pg_dump'…", "Import/Export/Restore with 'pg_restore'/'psql'…"] {
                assert!(m.iter().any(|x| x == item), "{label}: {m:?}");
            }
        }
        row(a, "Bán hàng", 2);
        wait(a, "tables", |a| tree(a, |p| p.labels()).iter().any(|l| l == "tables"));
        row(a, "tables", 2);
        let m = context(a, "Khách hàng");
        assert!(m.contains(&"Import/Export/Export with 'pg_dump'…".to_owned()) && !m.iter().any(|x| x.contains("Restore")), "{m:?}");
        act(a, DUMP);
        type_in(a, FILE, &file.to_string_lossy());
        dialog(a, |d| d.form.dump.format = DbDumpFormat::Custom);
        ready(a);
        assert!(dialog(a, |d| d.command().contains("--table=\"Bán hàng\".\"Khách hàng\"")), "{}", dialog(a, |d| d.command().to_owned()));
        press(a, Hit::Dialog(RUN));
        let (status, t) = finished(a);
        assert_eq!(status, Status::Done, "{t}");
        query(a, &format!("{}:{name}", s.id), "CREATE SCHEMA \"Bán hàng\"");
        // Restored from the node of the database, which then shows it.
        a.show_tool(Tool::Database);
        row(a, "local", 1);
        act(a, 2);
        wait(a, "databases", |a| tree(a, |p| p.labels()).iter().any(|l| l == name));
        row(a, name, 2);
        wait(a, "schemas", |a| tree(a, |p| p.labels()).iter().filter(|l| *l == "Bán hàng").count() == 2);
        row(a, name, 1);
        act(a, RESTORE);
        type_in(a, FILE, &file.to_string_lossy());
        ready(a);
        press(a, Hit::Dialog(RUN));
        let (status, t) = finished(a);
        assert_eq!(status, Status::Done, "{t}");
        let q = "SELECT * FROM \"Bán hàng\".\"Khách hàng\" ORDER BY 1";
        assert_eq!(query(a, &format!("{}:{name}", s.id), q), query(a, &s.id, q));
        // And that database exported.
        open(a, &s, name, false);
        type_in(a, FILE, &dir.join("db.sql").to_string_lossy());
        ready(a);
        press(a, Hit::Dialog(RUN));
        let (status, t) = finished(a);
        assert_eq!(status, Status::Done, "{t}");
        assert!(std::fs::read_to_string(dir.join("db.sql")).unwrap().contains("Dũng"));
        remove(a, &s, name);
    });
}

/// Stop ends a dump that waits for a lock, and leaves no half of a file; a script stops too.
#[test]
#[ignore]
fn live_stop() {
    live(|a, dir, s, _| {
        seed(a, &s);
        let id = s.id.clone();
        let c = ide_db::ConsoleId::script("test", "lock");
        on(a, |db| {
            Box::pin(async move {
                for sql in ["BEGIN", "LOCK TABLE sale_order IN ACCESS EXCLUSIVE MODE"] {
                    db.execute_in_console(&id, sql, 0, 1, &ide_core::CancellationToken::new(), None, Some(c)).await.unwrap();
                }
            })
        });
        let file = dir.join("chờ.sql");
        open(a, &s, "qa_dump", false);
        type_in(a, FILE, &file.to_string_lossy());
        ready(a);
        press(a, Hit::Dialog(RUN));
        wait(a, "output", |a| run_text(a).2.lines().count() > 3);
        assert_eq!(run_text(a).0, Status::Running);
        shot(a, "run-running.png");
        press(a, Hit::Panel(OUT, dumprun::STOP));
        let (status, t) = finished(a);
        assert_eq!(status, Status::Stopped, "{t}");
        assert_eq!(std::fs::read_dir(dir).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains("dump-")).count(), 0);
        assert!(!file.exists());
        on(a, |db| Box::pin(async move { db.release_target_console(c, None).await })).unwrap();
        // A script in one session: its transaction holds over the statements.
        let p = dir.join("s.sql");
        std::fs::write(&p, "BEGIN;\nCREATE TEMP TABLE x (a int);\nINSERT INTO x VALUES (1);\nCOMMIT;\nSELECT * FROM x;\nCREATE FUNCTION f() RETURNS int LANGUAGE plpgsql AS $$ BEGIN RETURN 1; END $$;\nSELECT pg_sleep(60);\n").unwrap();
        row(a, "local", 1);
        act(a, RUN_SCRIPT);
        type_in(a, 1, &p.to_string_lossy());
        press(a, Hit::Dialog(4));
        wait(a, "the last one", |a| run_text(a).1.contains("statement 7 of 7"));
        press(a, Hit::Panel(OUT, dumprun::STOP));
        let (status, t) = finished(a);
        assert_eq!(status, Status::Stopped, "{t}");
        assert!(t.contains("SELECT * FROM x  — 1 row retrieved") && t.contains("SELECT pg_sleep(60)  — stopped"), "{t}");
    });
}

/// An archive that creates its database again, over the IDE's own connections; and what a click
/// beside Tables, a missing folder, a read-only source and a psql file do.
#[test]
#[ignore]
fn live_create_choose_and_refuse() {
    live(|a, dir, s, _| {
        seed(a, &s);
        let name = "qa_dump_again";
        fresh(a, &s, name);
        let there = format!("{}:{name}", s.id);
        query(a, &there, "CREATE TABLE t AS SELECT 'cũ' AS v");
        open(a, &s, name, false);
        ready(a);
        // The names of the server, ticked in the list.
        press(a, Hit::Dialog(25));
        wait(a, "the tables", |a| a.menu.is_some());
        assert_eq!(menu(a), ["public.t"]);
        a.menu = None;
        a.with_dialog(|d, a| d.action(a, 1000));
        assert!(dialog(a, |d| d.command().contains("--table=public.t")));
        type_in(a, 5, " ");
        // The keyboard reaches every control.
        for _ in 0..30 {
            key(a, "tab");
        }
        type_in(a, FILE, &dir.join("no\\x.dump").to_string_lossy());
        ready(a);
        press(a, Hit::Dialog(RUN));
        assert!(a.dialog.is_some(), "the folder is missing: the dialog stays");
        shot(a, "pg-dump-error.png");
        let file = dir.join("tạo lại {database}");
        dialog(a, |d| d.form.dump.format = DbDumpFormat::Directory);
        type_in(a, FILE, &file.to_string_lossy());
        press(a, Hit::Dialog(7));
        key(a, "ctrl+a");
        text(a, "3x");
        ready(a);
        assert!(dialog(a, |d| d.command().contains("--jobs=3")));
        press(a, Hit::Dialog(RUN));
        let (status, t) = finished(a);
        assert_eq!(status, Status::Done, "{t}");
        query(a, &there, "UPDATE t SET v = 'mới'");
        open(a, &s, "", true);
        type_in(a, FILE, &dir.join("tạo lại qa_dump_again").to_string_lossy());
        ready(a);
        press(a, Hit::Dialog(CHECK));
        press(a, Hit::Dialog(CHECK + 1));
        press(a, Hit::Dialog(RUN));
        shot(a, "restore-create.png");
        key(a, "enter");
        let (status, t) = finished(a);
        assert_eq!(status, Status::Done, "{t}");
        assert_eq!(query(a, &there, "SELECT v FROM t"), "cũ");
        // Run Again asks again.
        press(a, Hit::Panel(OUT, dumprun::RERUN));
        wait(a, "the question", |a| a.dialog.is_some() && a.dialog_stack.len() == 1);
        key(a, "esc");
        key(a, "esc");
        assert!(a.dialog.is_none());
        remove(a, &s, name);
        // A dump of psql is not for the statement runner.
        let p = dir.join("copy.sql");
        std::fs::write(&p, "COPY t (v) FROM stdin;\nx\n\\.\n").unwrap();
        row(a, "local", 1);
        act(a, RUN_SCRIPT);
        type_in(a, 1, &p.to_string_lossy());
        press(a, Hit::Dialog(4));
        let (status, t) = finished(a);
        assert!(status == Status::Failed && t.contains("read by psql only"), "{t}");
        let ro = DataSource { read_only: true, ..s.clone() };
        open(a, &ro, "", true);
        type_in(a, FILE, &p.to_string_lossy());
        wait(a, "the answers", |a| dialog(a, |d| d.settled()));
        a.paint();
        assert!(!a.hits.iter().any(|h| h.1 == Hit::Dialog(RUN)));
        a.close_dialog();
    });
}
