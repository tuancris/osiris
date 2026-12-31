//! Diagrams, schema comparison, documentation and the tree's menus, driven by real clicks.

use super::super::diagram::Diagram;
use super::*;

fn sql(a: &mut App, id: &str, statements: &[&str]) {
    let db = engine(a.notify()).db(a.project.as_deref());
    block(async {
        for s in statements {
            db.execute(id, s, 10, &ide_core::CancellationToken::new()).await.unwrap_or_else(|e| panic!("{s}: {}", e.message));
        }
    });
}
const SHOP: [&str; 5] = [
    "CREATE TABLE country (code TEXT PRIMARY KEY, label TEXT)",
    "CREATE TABLE partner (id INTEGER PRIMARY KEY, name TEXT NOT NULL, parent_id INTEGER REFERENCES partner(id), country TEXT REFERENCES country(code))",
    "CREATE TABLE invoice (id INTEGER PRIMARY KEY, partner_id INTEGER NOT NULL REFERENCES partner(id), number TEXT UNIQUE, total NUMERIC(10,2))",
    "CREATE INDEX invoice_partner ON invoice(partner_id)",
    "CREATE TABLE invoice_line (id INTEGER PRIMARY KEY, invoice_id INTEGER NOT NULL REFERENCES invoice(id), qty REAL)",
];

fn diagram<T>(a: &mut App, f: impl FnOnce(&mut Diagram) -> T) -> T {
    a.panel::<Output, _>(OUT, |o, _| f(o.shown_diagram())).unwrap()
}
fn dhit(a: &mut App, id: u32) -> Hit {
    Hit::Panel(OUT, diagram(a, |d| d.page.unwrap()) * IDS + id)
}
/// Opens the tree down to the tables of the SQLite file.
fn tables(a: &mut App) {
    a.show_tool(Tool::Database);
    a.paint();
    for r in ["Shop", "main", "tables"] {
        row(a, r, 2);
    }
}

#[test]
fn a_schema_shows_as_a_diagram() {
    with(|a, dir, s| {
        sql(a, &s.id, &SHOP);
        tables(a);
        row(a, "main", 1);
        act(a, 212);
        wait(a, "diagram", |a| diagram(a, |d| d.ready()));
        assert_eq!(a.docs[a.active].tab_title(a), "main");
        assert_eq!(diagram(a, |d| (d.labels().len(), d.edges())), (6, 4));
        shot(a, "diagram.png");
        // Clicking selects, Ctrl adds; dragging moves both and is kept for the next time.
        let p = diagram(a, |d| d.header_of("invoice"));
        at(a, p.0, p.1);
        assert_eq!(diagram(a, |d| d.picked()), ["invoice"]);
        shot(a, "diagram-selected.png");
        let before = diagram(a, |d| d.place_of("invoice"));
        drag(a, p, (p.0 + 60., p.1 + 40.));
        let moved = diagram(a, |d| d.place_of("invoice"));
        let z = diagram(a, |d| d.view().z);
        assert!((moved.0 - before.0 - 60. / z).abs() < 1.5, "{before:?} {moved:?} {z}");
        // An empty place pans.
        let v = diagram(a, |d| d.view());
        let c = dhit(a, 900);
        let r = a.hit_rect(c);
        drag(a, (r.x + 3., r.b() - 3.), (r.x + 33., r.b() - 23.));
        assert_eq!(diagram(a, |d| (d.view().x - v.x, d.view().y - v.y)), (30., -20.));
        // The wheel pans, Ctrl+wheel zooms at the pointer, the buttons zoom at the middle.
        a.on_wheel(p.0, p.1, -120., false);
        assert!(diagram(a, |d| d.view().y) < v.y - 100.);
        let h = dhit(a, 902);
        press(a, h);
        assert!(diagram(a, |d| d.view().z) < z);
        let h = dhit(a, 903);
        press(a, h);
        assert_eq!(diagram(a, |d| d.view().z), 1.);
        // Typing finds a table; Enter opens its rows.
        for c in "line".chars() {
            a.on_char(c);
        }
        a.paint();
        assert_eq!(diagram(a, |d| d.picked()), ["invoice_line"]);
        shot(a, "diagram-find.png");
        key(a, "esc");
        // Hiding and showing.
        a.panel::<Output, _>(OUT, |o, a| o.shown_diagram().act(a, 912));
        assert_eq!(diagram(a, |d| d.labels().len()), 5);
        a.paint();
        let h = dhit(a, 907);
        press(a, h);
        assert_eq!(diagram(a, |d| d.labels().len()), 6);
        // Collapse all.
        let h = dhit(a, 906);
        press(a, h);
        let h = dhit(a, 904);
        press(a, h);
        shot(a, "diagram-collapsed.png");
        let h = dhit(a, 906);
        press(a, h);
        // Pictures.
        for name in ["d.svg", "d.png"] {
            let p = dir.join(name);
            a.panel::<Output, _>(OUT, |o, a| o.shown_diagram().export(a, &p));
            assert!(std::fs::metadata(&p).unwrap().len() > 3000);
            if let Some(d) = std::env::var_os("OSIRIS_SNAPSHOT_DIR") {
                std::fs::copy(&p, Path::new(&d).join(format!("export-{name}"))).unwrap();
            }
        }
        // The same tables open the same tab; closed and opened again, everything is where it was.
        row(a, "main", 1);
        act(a, 212);
        assert_eq!(a.docs.len(), 1);
        std::thread::sleep(std::time::Duration::from_millis(300));
        a.close_tab(0);
        act(a, 212);
        wait(a, "again", |a| diagram(a, |d| d.ready()));
        assert_eq!(diagram(a, |d| d.place_of("invoice")), moved);
        // A double click opens the table.
        let p = diagram(a, |d| d.header_of("partner"));
        a.on_mouse_move(p.0, p.1);
        a.last_click.0 -= std::time::Duration::from_secs(5);
        for _ in 0..2 {
            a.on_mouse_down(p.0, p.1);
            a.on_mouse_up(p.0, p.1);
        }
        wait(a, "the rows", |a| a.docs.iter().any(|d| d.tab_title(a) == "partner [Shop]"));
        idle(a);
    });
}

#[test]
fn a_table_shows_with_its_neighbours() {
    with(|a, _, s| {
        sql(a, &s.id, &SHOP);
        tables(a);
        row(a, "invoice", 1);
        act(a, 212);
        wait(a, "diagram", |a| diagram(a, |d| d.ready()));
        let mut l = diagram(a, |d| d.labels());
        l.sort();
        assert_eq!(l, ["invoice", "invoice_line", "partner"]);
        shot(a, "diagram-table.png");
        // F4 shows the table in the tree.
        let p = diagram(a, |d| d.header_of("partner"));
        at(a, p.0, p.1);
        a.focus = Focus::Editor;
        a.paint();
        a.on_key(VK_F4.0);
        wait(a, "the tree", |a| tree(a, |p| p.lead_label()) == "partner");
    });
}

fn server(a: &mut App, database: &str) -> DataSource {
    let port: u16 = std::env::var("OSIRIS_PG_PORT").unwrap().parse().unwrap();
    let s = DataSource { name: format!("scratch {database}"), id: fresh_id(), driver: D::Postgres, host: "127.0.0.1".into(), port: Some(port), user: "qa".into(), database: database.into(), ..Default::default() };
    let db = engine(a.notify()).db(a.project.as_deref());
    let mut all = db.sources().unwrap();
    all.push(s.clone());
    block(db.save_sources(all)).unwrap();
    s
}

/// A database the size of Odoo's: 640 tables, 3,200 foreign keys.
#[test]
#[ignore]
fn a_diagram_of_640_tables() {
    with(|a, dir, _| {
        let first = server(a, "qa_schema");
        sql(a, &first.id, &["DROP DATABASE IF EXISTS qa_schema_big WITH (FORCE)", "CREATE DATABASE qa_schema_big"]);
        block(engine(a.notify()).db(a.project.as_deref()).disconnect_source(&first.id));
        let s = server(a, "qa_schema_big");
        sql(a, &s.id, &["CREATE SCHEMA big", "DO $$
            DECLARE p text[] := array['sale','stock','account','mrp','hr','crm','project','website','mail','product'];
            t text; i int; j int; n text[] := array['res_users','res_company','res_partner'];
            BEGIN
              FOR i IN 4..640 LOOP n := n || (p[1 + i % 10] || '_' || (array['order','move','line','template','rule','report','stage','tag','picking','lot','wizard'])[1 + i % 11] || '_' || i); END LOOP;
              FOR i IN 1..640 LOOP
                EXECUTE format('CREATE TABLE big.%I (id serial PRIMARY KEY, name varchar(64) NOT NULL, active boolean DEFAULT true, create_uid int, write_uid int, company_id int, create_date timestamp, a_id int, b_id int, note text)', n[i]);
                FOR j IN 1..(i * 7 % 23) LOOP EXECUTE format('ALTER TABLE big.%I ADD COLUMN x_field_%s numeric(10,2)', n[i], j); END LOOP;
              END LOOP;
              FOR i IN 1..640 LOOP
                EXECUTE format('ALTER TABLE big.%I ADD FOREIGN KEY (create_uid) REFERENCES big.res_users, ADD FOREIGN KEY (write_uid) REFERENCES big.res_users, ADD FOREIGN KEY (company_id) REFERENCES big.res_company, ADD FOREIGN KEY (a_id) REFERENCES big.%I, ADD FOREIGN KEY (b_id) REFERENCES big.%I', n[i], n[1 + i * 31 % i], n[1 + (i * 17) % (i / 2 + 1)]);
              END LOOP;
            END $$"]);
        let want = |names: Option<Vec<String>>| super::super::diagram::Want { title: "big".into(), neighbours: names.is_some(), parts: vec![super::super::diagram::Part { target: s.id.clone(), schema: "big".into(), names, kind: DbTableKind::Table }] };
        let t = std::time::Instant::now();
        super::super::diagram::open(a, want(None));
        wait(a, "big diagram", |a| diagram(a, |d| d.ready()));
        println!("640 tables shown after {:?}", t.elapsed());
        assert_eq!(diagram(a, |d| (d.labels().len(), d.edges())), (640, 3200));
        let time = |a: &mut App, what: &str| {
            a.paint();
            let t = std::time::Instant::now();
            for i in 0..10 {
                diagram(a, |d| d.wheel(500., 400., if i % 2 == 0 { 1. } else { -1. }, false));
                a.paint();
            }
            println!("{what}: {:?} a frame", t.elapsed() / 10);
        };
        time(a, "whole");
        shot(a, "big.png");
        for (z, name) in [(0.2, "big-20.png"), (0.45, "big-45.png"), (0.7, "big-70.png"), (1.0, "big-100.png")] {
            diagram(a, |d| d.set_zoom(z));
            time(a, name);
            shot(a, name);
        }
        for c in "res_partner".chars() {
            a.on_char(c);
        }
        time(a, "found");
        shot(a, "big-find.png");
        key(a, "esc");
        let h = dhit(a, 904);
        press(a, h);
        time(a, "whole, one selected");
        shot(a, "big-selected.png");
        for name in ["big.svg", "big-export.png"] {
            let t = std::time::Instant::now();
            let p = std::env::var_os("OSIRIS_SNAPSHOT_DIR").map_or(dir.to_path_buf(), PathBuf::from).join(name);
            a.panel::<Output, _>(OUT, |o, a| o.shown_diagram().export(a, &p));
            println!("{name}: {:?}, {} KB", t.elapsed(), std::fs::metadata(&p).unwrap().len() / 1024);
        }
        super::super::diagram::open(a, want(Some(vec!["res_company".into()])));
        wait(a, "neighbours", |a| diagram(a, |d| d.ready()));
        shot(a, "big-neighbours.png");
        let db = engine(a.notify()).db(a.project.as_deref());
        block(db.disconnect_source(&s.id));
        sql(a, &first.id, &["DROP DATABASE IF EXISTS qa_schema_big WITH (FORCE)"]);
        block(db.disconnect_source(&first.id));
    });
}

/// The labels of the open context menu, submenus included as "Parent › Child".
fn labels(a: &App) -> Vec<String> {
    fn add(v: &mut Vec<String>, at: &str, items: &[MenuItem]) {
        for i in items.iter().filter(|i| !i.separator) {
            v.push(format!("{at}{}", i.label));
            add(v, &format!("{at}{} › ", i.label), &i.children);
        }
    }
    let mut v = vec![];
    add(&mut v, "", &a.menu.as_ref().expect("a menu").items);
    v
}
fn context(a: &mut App, label: &str) -> Vec<String> {
    let Hit::Panel(_, id) = tree(a, |p| p.row_hit(label)) else { unreachable!() };
    a.with_panel(Tool::Database, |p, a| p.context(a, id, 200., 200.));
    let v = labels(a);
    a.menu = None;
    v
}
fn add_row(a: &mut App, label: &str) {
    let h = tree(a, |p| p.row_hit(label));
    let r = a.hit_rect(h);
    let mut held = [0u8; 256];
    held[VK_CONTROL.0 as usize] = 0x80;
    unsafe { let _ = SetKeyboardState(&held); }
    at(a, r.r() - 24., r.y + r.h / 2.);
    unsafe { let _ = SetKeyboardState(&[0; 256]); }
}

#[test]
fn several_tables_drop_together() {
    with(|a, _, s| {
        sql(a, &s.id, &SHOP);
        tables(a);
        row(a, "invoice", 1);
        let one = context(a, "invoice");
        for l in ["New › Table", "Modify Table…", "Import/Export › Import Data from File…", "Diagrams › Show Diagram Popup", "Object Actions › Truncate…", "Quick Documentation", "Navigation › Go to DDL"] {
            assert!(one.contains(&l.to_owned()), "{l}: {one:?}");
        }
        row(a, "invoice", 1);
        add_row(a, "invoice_line");
        let two = context(a, "invoice_line");
        assert!(two.contains(&"Drop 2 Tables…".into()), "{two:?}");
        act(a, 203);
        shot(a, "drop-two.png");
        key(a, "enter");
        wait(a, "dropped", |a| tree(a, |p| !p.labels().iter().any(|l| l.starts_with("invoice"))));
        assert!(tree(a, |p| p.labels().contains(&"partner".into())));
        // A schema and a table together have no Drop.
        row(a, "partner", 1);
        add_row(a, "main");
        assert!(context(a, "partner").contains(&"Drop…".into()));
        act(a, 203);
        assert!(a.dialog.is_none());
    });
}

#[test]
fn quick_documentation_tells_what_a_table_is() {
    with(|a, _, s| {
        sql(a, &s.id, &SHOP);
        sql(a, &s.id, &["INSERT INTO partner (id, name) VALUES (1, 'Sơn Hà')"]);
        tables(a);
        row(a, "partner", 1);
        a.focus = Focus::Panel(Tool::Database);
        key(a, "ctrl+q");
        let doc = |a: &mut App| a.with_dialog(|d, _| d.as_any().downcast_mut::<super::super::quickdoc::QuickDoc>().map(|q| (q.loading(), q.text()))).flatten().expect("documentation");
        wait(a, "documentation", |a| !doc(a).0);
        a.paint();
        let text = doc(a).1;
        for w in ["table partner", "Shop", "Sơn Hà", "CREATE TABLE", "parent_id"] {
            assert!(text.contains(w), "{w}: {text}");
        }
        shot(a, "quickdoc.png");
        a.theme = crate::theme::Theme::LIGHT;
        shot(a, "quickdoc-light.png");
        // F4 goes on to the rows.
        unsafe { let _ = SetKeyboardState(&[0; 256]); }
        a.on_key(VK_F4.0);
        wait(a, "rows", |a| a.dialog.is_none() && a.docs.first().is_some_and(|d| d.tab_title(a).starts_with("partner")));
    });
}

#[test]
fn consoles_open_from_a_list() {
    with(|a, _, s| {
        tables(a);
        row(a, "Shop", 1);
        act(a, 4);
        assert_eq!(a.docs.len(), 1, "one console opens directly");
        console::create(a, &s);
        assert_eq!(a.docs.len(), 2);
        act(a, 4);
        shot(a, "consoles.png");
        assert!(a.dialog.is_some());
        key(a, "end");
        key(a, "enter");
        assert_eq!(a.docs.len(), 3, "New Query Console");
        assert_eq!(console::files(&s).len(), 3);
        let _ = std::fs::remove_dir_all(engine::consoles_dir().join(&s.id));
    });
}

#[test]
fn a_table_name_is_dragged_into_a_sql_file() {
    with(|a, dir, _| {
        let f = dir.join("q.sql");
        std::fs::write(&f, "select * from ").unwrap();
        tables(a);
        a.open_file(&f);
        a.paint();
        let h = tree(a, |p| p.row_hit("sale_order"));
        let r = a.hit_rect(h);
        let to = (a.editor_rect.x + a.editor_rect.w / 2., a.editor_rect.y + 8.);
        drag(a, (r.r() - 24., r.y + 10.), to);
        assert_eq!(a.docs[a.active].doc.rope.to_string().trim_end(), "select * from sale_order");
        // A plain click drags nothing.
        row(a, "log", 1);
        assert!(!a.docs[a.active].doc.rope.to_string().contains("log"));
    });
}

#[test]
fn data_sources_of_the_idea_folder_are_offered() {
    with(|a, dir, _| {
        std::fs::create_dir_all(dir.join(".idea")).unwrap();
        std::fs::write(dir.join(".idea/dataSources.xml"), r#"<project><component name="DataSourceManagerImpl"><data-source source="LOCAL" name="crm@localhost" uuid="AB-1"><jdbc-url>jdbc:postgresql://localhost:5999/crm</jdbc-url></data-source></component></project>"#).unwrap();
        a.show_tool(Tool::Database);
        a.paint();
        act(a, 285);
        wait(a, "imported", |a| tree(a, |p| p.labels().contains(&"crm@localhost".into())));
        // Nothing is imported twice.
        act(a, 285);
        a.poll_panels();
        a.paint();
        assert_eq!(tree(a, |p| p.labels().iter().filter(|l| *l == "crm@localhost").count()), 1);
    });
}

fn compare<T>(a: &mut App, f: impl FnOnce(&mut super::super::comparedlg::Compare) -> T) -> T {
    a.with_dialog(|d, _| f(d.as_any().downcast_mut().expect("Compare Structure"))).unwrap()
}
fn option(a: &mut App, combo: u32, label: &str) {
    press(a, Hit::Dialog(super::super::comparedlg::COMBO + combo));
    let action = a.menu.as_ref().unwrap().items.iter().find(|i| i.label == label).unwrap_or_else(|| panic!("no {label}")).action.clone();
    a.menu = None;
    let crate::win::menu::Action::Dialog(id) = action else { panic!("{action:?}") };
    a.with_dialog(|d, a| d.action(a, id));
    a.paint();
}
fn differences(a: &mut App) {
    press(a, Hit::Dialog(super::super::comparedlg::COMPARE));
    wait(a, "comparison", |a| {
        let (done, _, error) = compare(a, |d| d.state());
        assert_eq!(error, "");
        done
    });
}

/// The migration script of a comparison makes the target like the source.
#[test]
#[ignore]
fn pg_structures_compare_and_migrate() {
    with(|a, _, _| {
        let admin = server(a, "postgres");
        sql(a, &admin.id, &["drop database if exists qa_schema_cmp with (force)", "create database qa_schema_cmp"]);
        // Its connection belongs to a runtime that is gone.
        block(engine(a.notify()).db(a.project.as_deref()).disconnect_source(&admin.id));
        let s = server(a, "qa_schema_cmp");
        sql(a, &s.id, &[
            "create schema old", "create schema new",
            "create table new.partner (id serial primary key, name varchar(80) not null, vat text)",
            "create table new.invoice (id serial primary key, partner_id int not null references new.partner, total numeric(12,2) default 0, constraint total_ok check (total >= 0))",
            "create index invoice_partner on new.invoice (partner_id)",
            "create table old.partner (id serial primary key, name varchar(40), fax text)",
            "create table old.gone (id int)",
        ]);
        block(engine(a.notify()).db(a.project.as_deref()).disconnect_source(&s.id));
        a.show_tool(Tool::Database);
        a.panel::<Explorer, _>(Tool::Database, |p, a| p.reload(a));
        a.paint();
        // Check constraints have their own folder and documentation.
        for r in ["scratch qa_schema_cmp", "qa_schema_cmp", "new", "tables"] {
            if !tree(a, |p| p.labels().iter().any(|l| l == "invoice")) {
                row(a, r, 2);
            }
        }
        row(a, "invoice", 1);
        a.focus = Focus::Panel(Tool::Database);
        key(a, "right");
        row(a, "checks", 2);
        row(a, "total_ok", 1);
        assert!(tree(a, |p| p.detail("total_ok")).contains("total >= "));
        act(a, 282);
        shot(a, "check-doc.png");
        let text = a.with_dialog(|d, _| d.as_any().downcast_mut::<super::super::quickdoc::QuickDoc>().map(|q| q.text())).flatten().unwrap();
        assert!(text.contains("total_ok"), "{text}");
        a.close_dialog();
        let source = Some((s.clone(), "new".to_owned()));
        super::super::comparedlg::open(a, source);
        wait(a, "schemas", |a| compare(a, |d| d.schemas(0).len() >= 2 && d.schemas(1).len() >= 2));
        option(a, 3, "old");
        differences(a);
        shot(a, "compare.png");
        press(a, Hit::Dialog(super::super::comparedlg::DDL_TAB));
        shot(a, "compare-ddl.png");
        let script = compare(a, |d| d.sql().to_owned());
        for w in ["invoice", "vat", "fax"] {
            assert!(script.to_lowercase().contains(w), "{w}: {script}");
        }
        // Run what it says, then nothing differs but what it leaves to the user.
        let run = script.clone();
        let db = engine(a.notify()).db(a.project.as_deref());
        for q in ide_db::split::split(&run, D::Postgres).into_iter().map(|s| s.text.to_owned()) {
            block(db.execute(&s.id, &q, 0, &ide_core::CancellationToken::new())).unwrap_or_else(|e| panic!("{q}: {}\n{script}", e.message));
        }
        differences(a);
        let left = compare(a, |d| (d.sql().to_owned(), d.state().1));
        assert!(left.0.trim().is_empty(), "{left:?}\nfirst script:\n{script}");
        a.close_dialog();
        block(db.disconnect_source(&s.id));
        sql(a, &admin.id, &["drop database qa_schema_cmp with (force)"]);
    });
}
