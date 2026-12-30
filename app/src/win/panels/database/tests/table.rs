//! New Table, Modify Table and the object dialogs, on SQLite and on a scratch PostgreSQL.

use super::super::objdlg::ObjectDialog;
use super::super::tabledlg::{F, TableDialog};
use super::*;

const OK: Hit = Hit::Dialog(1);

fn dlg<T>(a: &mut App, f: impl FnOnce(&mut TableDialog) -> T) -> T {
    a.with_dialog(|d, _| f(d.as_any().downcast_mut::<TableDialog>().expect("the table dialog"))).expect("a dialog")
}
fn sql(a: &mut App) -> String {
    dlg(a, |d| d.state().1)
}
fn obj(a: &mut App) -> (bool, String, String) {
    a.with_dialog(|d, _| d.as_any().downcast_mut::<ObjectDialog>().expect("the object dialog").state()).expect("a dialog")
}
/// Types into a field from the start, as Tab into it does.
fn fill(a: &mut App, f: F, s: &str) {
    press(a, Hit::Dialog(10 + f as u32));
    key(a, "ctrl+a");
    text(a, s);
}
fn pick(a: &mut App, hit: u32, name: &str) {
    a.paint();
    press(a, Hit::Dialog(hit));
    let i = a.menu.as_ref().unwrap_or_else(|| panic!("no menu for {name}")).items.iter().position(|i| i.label == name).unwrap_or_else(|| panic!("no {name}"));
    a.menu = None;
    a.with_dialog(|d, a| d.action(a, 500 + i as u32));
    a.paint();
}
fn choose(a: &mut App, name: &str) {
    a.paint();
    let h = dlg(a, |d| d.row_hit(name));
    press(a, h);
}
fn closed(a: &mut App, what: &str) {
    let t = std::time::Instant::now();
    while a.dialog.is_some() {
        a.poll_panels();
        a.paint();
        let e = a.with_dialog(|d, _| if let Some(d) = d.as_any().downcast_mut::<TableDialog>() { d.state().2 } else { d.as_any().downcast_mut::<ObjectDialog>().map(|d| d.state().2).unwrap_or_default() }).unwrap_or_default();
        assert!(e.is_empty() && t.elapsed().as_secs() < 15, "{what}: {e}");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}
fn ready(a: &mut App) {
    wait(a, "the table", |a| dlg(a, |d| !d.state().1.is_empty()));
}

#[test]
fn a_table_is_created_and_modified_on_sqlite() {
    with(|a, _, _| {
        a.show_tool(Tool::Database);
        a.paint();
        for r in ["Shop", "main", "tables"] {
            row(a, r, 2);
        }
        act(a, 230);
        text(a, "item");
        assert_eq!(sql(a), "create table item\n(\n    id INTEGER not null,\n    primary key (id)\n);");
        press(a, Hit::Dialog(50));
        text(a, "title");
        fill(a, F::Type, "TEXT");
        press(a, Hit::Dialog(35));
        fill(a, F::Default, "'new'");
        press(a, Hit::Dialog(52));
        shot(a, "new-table.png");
        assert_eq!(sql(a), "create table item\n(\n    id INTEGER not null,\n    title TEXT default 'new' not null,\n    primary key (id)\n);\ncreate index item_index on item (title);");
        press(a, OK);
        closed(a, "create");
        wait(a, "the new table", |a| tree(a, |p| p.lead_label()) == "item");
        // A column that exists can only be renamed or dropped here.
        act(a, 231);
        ready(a);
        text(a, "price");
        choose(a, "title");
        fill(a, F::Name, "name");
        choose(a, "item_index");
        press(a, Hit::Dialog(55));
        assert_eq!(sql(a), "drop index item_index;\nalter table item rename column title to name;\nalter table item add column price INTEGER;");
        a.theme = crate::theme::Theme::LIGHT;
        shot(a, "modify-sqlite-light.png");
        a.theme = crate::theme::Theme::DARK;
        press(a, OK);
        closed(a, "modify");
        // What the server refuses is said in the dialog, and nothing is lost or half done.
        act(a, 232);
        ready(a);
        choose(a, "price");
        fill(a, F::Name, "cost");
        choose(a, "name");
        fill(a, F::Name, "id");
        press(a, OK);
        wait(a, "the error", |a| dlg(a, |d| !d.state().2.is_empty()));
        shot(a, "modify-error.png");
        fill(a, F::Name, "label");
        assert_eq!(dlg(a, |d| d.state().2), "");
        press(a, OK);
        closed(a, "again");
        wait(a, "columns", |a| tree(a, |p| p.lead_label()) == "item");
        a.focus = Focus::Panel(Tool::Database);
        key(a, "right");
        row(a, "columns", 2);
        wait(a, "the columns", |a| tree(a, |p| ["id", "label", "cost"].iter().all(|c| p.labels().iter().any(|l| l == c))));
        // A read-only data source has none of it.
        tree(a, |p| p.set_read_only());
        row(a, "item", 1);
        act(a, 232);
        act(a, 203);
        assert!(a.dialog.is_none());
    });
}

fn pg(a: &mut App) -> (DataSource, Arc<DbManager>) {
    let port: u16 = std::env::var("OSIRIS_PG_PORT").unwrap().parse().unwrap();
    let s = DataSource { name: "local".into(), id: fresh_id(), driver: D::Postgres, host: "127.0.0.1".into(), port: Some(port), user: "qa".into(), database: "qa_table".into(), ..Default::default() };
    let db = engine(a.notify()).db(a.project.as_deref());
    let mut all = db.sources().unwrap();
    all.push(s.clone());
    block(db.save_sources(all)).unwrap();
    (s, db)
}
/// On the engine's own runtime: the connection stays usable for the panels.
fn on<T: Send + 'static>(f: impl std::future::Future<Output = ide_core::IdeResult<T>> + Send + 'static) -> T {
    let (to, from) = std::sync::mpsc::channel();
    engine::running().unwrap().spawn(async move {
        let _ = to.send(f.await);
    });
    from.recv().unwrap().unwrap_or_else(|e| panic!("{}", e.message))
}
fn run(db: &Arc<DbManager>, s: &DataSource, sql: &str) -> Vec<Vec<Option<String>>> {
    let (db, id, q) = (db.clone(), s.id.clone(), sql.to_owned());
    on(async move { db.execute(&id, &q, 100, &ide_core::CancellationToken::new()).await }).rows
}
fn details(db: &Arc<DbManager>, s: &DataSource, table: &'static str) -> ide_db::TableDetails {
    let (db, id) = (db.clone(), s.id.clone());
    on(async move { db.table_details(&id, "design", table).await })
}

#[test]
#[ignore]
fn tables_are_designed_on_postgres() {
    with(|a, _, _| {
        let (s, db) = pg(a);
        for q in [
            "drop schema if exists design cascade",
            "create schema design",
            "create table design.customer (id serial primary key, code text unique, name text)",
            "create table design.orders (id serial primary key, customer int, amount numeric(10,2) default 0, note text, old text, constraint amount_ok check (amount >= 0))",
            "create index orders_note on design.orders (note)",
            "comment on table design.orders is 'Sales'",
            "grant select on design.orders to public",
            "insert into design.orders (note) values ('a'), ('b')",
        ] {
            run(&db, &s, q);
        }
        a.show_tool(Tool::Database);
        a.paint();
        for r in ["local", "qa_table", "design", "tables"] {
            row(a, r, 2);
        }
        row(a, "orders", 1);
        act(a, 232);
        ready(a);
        assert_eq!(sql(a), "-- No changes");
        let t = details(&db, &s, "orders");
        assert_eq!(t.columns[2].data_type, "numeric(10,2)");
        choose(a, "note");
        fill(a, F::Name, "remark");
        fill(a, F::Type, "varchar(200)");
        press(a, Hit::Dialog(35));
        fill(a, F::ColumnComment, "Ghi chú của khách");
        choose(a, "old");
        press(a, Hit::Dialog(55));
        choose(a, "customer");
        // The foreign key follows the picked table: its name and the referenced column.
        press(a, Hit::Dialog(53));
        wait(a, "the tables", |a| {
            press(a, Hit::Dialog(31));
            a.menu.take().is_some()
        });
        pick(a, 31, "customer");
        wait(a, "the referenced column", |a| sql(a).contains("references design.customer (id)"));
        pick(a, 33, "cascade");
        shot(a, "modify-foreign.png");
        press(a, Hit::Dialog(54));
        text(a, "amount < 1000000");
        press(a, Hit::Dialog(50));
        text(a, "paid at");
        pick(a, 30, "timestamptz");
        fill(a, F::Default, "now()");
        press(a, Hit::Dialog(51));
        fill(a, F::Name, "orders_paid");
        fill(a, F::Comment, "Đơn hàng");
        choose(a, "remark");
        shot(a, "modify-pg.png");
        press(a, Hit::Dialog(5));
        fill(a, F::Options, "fillfactor=70");
        shot(a, "modify-properties.png");
        press(a, Hit::Dialog(6));
        shot(a, "modify-grants.png");
        press(a, Hit::Dialog(4));
        fill(a, F::Table, "order");
        assert_eq!(
            sql(a),
            "alter table design.orders rename column note to remark;
alter table design.orders alter column remark type varchar(200);
alter table design.orders alter column remark set not null;
alter table design.orders drop column old;
alter table design.orders add column \"paid at\" timestamptz default now();
alter table design.orders add constraint orders_paid unique (\"paid at\");
alter table design.orders add constraint orders_check check (amount < 1000000);
alter table design.orders add constraint orders_customer_fk foreign key (customer) references design.customer (id) on delete cascade;
comment on table design.orders is 'Đơn hàng';
comment on column design.orders.remark is 'Ghi chú của khách';
alter table design.orders set (fillfactor = 70);
alter table design.orders rename to \"order\";"
        );
        // The two rows get the same time: the unique key fails, and so nothing of it stays.
        press(a, OK);
        wait(a, "the error", |a| dlg(a, |d| !d.state().2.is_empty()));
        shot(a, "modify-pg-error.png");
        assert_eq!(run(&db, &s, "select count(*) from information_schema.columns where table_schema = 'design' and column_name = 'note'")[0][0].as_deref(), Some("1"));
        choose(a, "orders_paid");
        press(a, Hit::Dialog(55));
        press(a, OK);
        closed(a, "modify");
        wait(a, "the renamed table", |a| tree(a, |p| p.lead_label()) == "order");
        let t = details(&db, &s, "order");
        assert_eq!(t.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["id", "customer", "amount", "remark", "paid at"]);
        assert_eq!((t.foreign_keys.len(), t.checks.len(), t.comment.as_deref()), (1, 2, Some("Đơn hàng")));
        assert_eq!(t.columns[3].comment.as_deref(), Some("Ghi chú của khách"));
        assert_eq!(run(&db, &s, "select count(*) from design.\"order\"")[0][0].as_deref(), Some("2"));
        // Search Everywhere knows the tables the tree has read, and opens one.
        wait(a, "the tree", |a| tree(a, |p| p.labels().contains(&"order".into())));
        a.open_popup();
        for c in "customer".chars() {
            a.on_char(c);
        }
        shot(a, "search-table.png");
        let (name, detail, action) = {
            let p = a.popup.as_ref().unwrap();
            let r = &p.extras[usize::MAX - p.results[0]];
            (r.0.clone(), r.1.clone(), r.2.clone())
        };
        assert_eq!((name.as_str(), detail.as_str()), ("customer", "local · design"));
        a.popup = None;
        let Action::Panel(_, id) = action else { panic!() };
        act(a, id);
        idle(a);
        assert_eq!(a.docs[0].tab_title(a), "customer [local]");
        // Sizes of the tables.
        act(a, 233);
        wait(a, "the sizes", |a| tree(a, |p| p.detail("order")).contains("KB"));
        shot(a, "sizes.png");
        act(a, 233);
        assert!(!tree(a, |p| p.detail("order")).contains("KB"));
        // Another primary key.
        row(a, "order", 1);
        act(a, 232);
        ready(a);
        choose(a, "remark");
        press(a, Hit::Dialog(36));
        press(a, OK);
        closed(a, "primary key");
        let t = details(&db, &s, "order");
        assert_eq!(t.columns.iter().filter(|c| c.primary_key).count(), 2);
    });
}

#[test]
#[ignore]
fn objects_and_databases_change_on_postgres() {
    with(|a, _, _| {
        let (s, db) = pg(a);
        for q in ["drop schema if exists objects cascade", "drop schema if exists objects2 cascade", "drop database if exists qa_table_new", "drop database if exists qa_table_two"] {
            run(&db, &s, q);
        }
        a.show_tool(Tool::Database);
        a.paint();
        row(a, "local", 2);
        row(a, "qa_table", 2);
        act(a, 209);
        text(a, "objects");
        press(a, Hit::Dialog(11));
        text(a, "nobody");
        assert_eq!(obj(a).1, "create schema objects authorization nobody;");
        press(a, OK);
        wait(a, "the error", |a| !obj(a).2.is_empty());
        shot(a, "new-schema-error.png");
        fill(a, F::Comment, "qa");
        press(a, OK);
        closed(a, "new schema");
        row(a, "objects", 1);
        act(a, 202);
        text(a, "objects2");
        shot(a, "rename.png");
        key(a, "enter");
        closed(a, "rename");
        for q in ["create table objects2.a (id serial primary key)", "create table objects2.b (a int references objects2.a)", "insert into objects2.a default values", "insert into objects2.b values (1)"] {
            run(&db, &s, q);
        }
        row(a, "objects2", 2);
        row(a, "tables", 2);
        row(a, "a", 1);
        act(a, 204);
        press(a, Hit::Dialog(30));
        press(a, Hit::Dialog(31));
        assert_eq!(obj(a).1, "truncate table objects2.a restart identity cascade;");
        shot(a, "truncate.png");
        press(a, OK);
        closed(a, "truncate");
        assert_eq!(run(&db, &s, "insert into objects2.a default values returning id")[0][0].as_deref(), Some("1"));
        // Dropping needs cascade: the refusal says so and the dialog stays.
        act(a, 203);
        press(a, OK);
        wait(a, "the refusal", |a| obj(a).2.contains("depend"));
        press(a, Hit::Dialog(31));
        shot(a, "drop.png");
        press(a, OK);
        closed(a, "drop");
        wait(a, "dropped", |a| !tree(a, |p| p.labels().contains(&"a".into())));
        // Databases.
        row(a, "local", 1);
        act(a, 208);
        text(a, "qa_table_new");
        press(a, Hit::Dialog(12));
        text(a, "UTF8");
        a.with_dialog(|d, a| d.action(a, 501));
        assert_eq!(obj(a).1, "create database qa_table_new template template0 encoding 'UTF8';");
        shot(a, "new-database.png");
        press(a, OK);
        closed(a, "new database");
        row(a, "qa_table_new", 2);
        row(a, "public", 1);
        row(a, "qa_table_new", 1);
        act(a, 202);
        text(a, "qa_table_two");
        press(a, OK);
        closed(a, "rename database");
        // Somebody else is in it.
        let other = DataSource { id: fresh_id(), database: "qa_table_two".into(), ..s.clone() };
        let mut all = db.sources().unwrap();
        all.push(other.clone());
        block(db.save_sources(all)).unwrap();
        run(&db, &other, "select 1");
        row(a, "qa_table_two", 1);
        act(a, 203);
        wait(a, "the version", |a| {
            a.hits.iter().any(|h| h.1 == Hit::Dialog(30))
        });
        press(a, OK);
        wait(a, "the refusal", |a| !obj(a).2.is_empty());
        press(a, Hit::Dialog(30));
        a.theme = crate::theme::Theme::LIGHT;
        shot(a, "drop-database-light.png");
        press(a, OK);
        closed(a, "drop database");
        wait(a, "gone", |a| !tree(a, |p| p.labels().contains(&"qa_table_two".into())));
        run(&db, &s, "drop schema objects2 cascade");
    });
}
