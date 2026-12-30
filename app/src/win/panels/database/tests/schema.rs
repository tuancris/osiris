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
    let s = DataSource { name: "scratch".into(), id: fresh_id(), driver: D::Postgres, host: "127.0.0.1".into(), port: Some(port), user: "qa".into(), database: database.into(), ..Default::default() };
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
