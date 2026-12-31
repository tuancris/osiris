//! What two schemas differ in, and the script that makes the target like the source.

use super::*;
use ide_db::{ColumnInfo, DbTableKind};

fn col(name: &str, ty: &str) -> ColumnInfo {
    ColumnInfo { name: name.into(), data_type: ty.into(), nullable: true, default: None, primary_key: false, comment: None, default_constraint: None }
}
fn id(name: &str, ty: &str) -> ColumnInfo {
    ColumnInfo { nullable: false, primary_key: true, ..col(name, ty) }
}
fn index(name: &str, unique: bool, column: &str, key: Option<DbKeyKind>) -> IndexInfo {
    IndexInfo { name: name.into(), unique, columns: vec![column.into()], key }
}
fn users_key(schema: &str) -> ForeignKey {
    ForeignKey { schema: "app".into(), table: "orders".into(), columns: vec!["user_id".into()], ref_schema: schema.into(), ref_table: "users".into(), ref_columns: vec!["id".into()], name: Some("orders_user_fk".into()), on_delete: None, on_update: None }
}
fn table(name: &str, columns: Vec<ColumnInfo>, indexes: Vec<IndexInfo>, foreign_keys: Vec<ForeignKey>) -> (TableInfo, TableDetails) {
    (TableInfo { name: name.into(), kind: DbTableKind::Table, comment: None }, TableDetails { columns, indexes, foreign_keys, ..Default::default() })
}
fn side<'a>(driver: D, schema: &'a str, tables: &'a Tables) -> Side<'a> {
    Side { driver, schema, tables }
}
fn source() -> Tables {
    let primary = || index("PRIMARY", true, "id", Some(DbKeyKind::Primary));
    vec![
        table("users", vec![id("id", "int"), ColumnInfo { nullable: false, ..col("email", "varchar(255)") }, ColumnInfo { default: Some("0".into()), ..col("age", "int") }], vec![primary(), index("users_email", true, "email", None)], vec![]),
        table("orders", vec![id("id", "int"), col("user_id", "int")], vec![primary(), index("orders_user", false, "user_id", None)], vec![users_key("app")]),
    ]
}
fn target() -> Tables {
    vec![
        table("users", vec![id("ID", "INT"), col("email", "varchar(100)"), col("nickname", "text")], vec![index("PRIMARY", true, "id", Some(DbKeyKind::Primary))], vec![]),
        table("legacy", vec![col("x", "int")], vec![], vec![]),
    ]
}

#[test]
fn differences_of_tables_columns_and_indexes() {
    let (s, t) = (source(), target());
    let d = diff(&side(D::Mysql, "app", &s), &side(D::Mysql, "app", &t));
    assert_eq!(d.iter().map(|t| (t.name.as_str(), t.state)).collect::<Vec<_>>(), [("legacy", State::Removed), ("orders", State::Added), ("users", State::Changed)]);
    let of = |g| d[2].items.iter().filter(|i| i.group == g).map(|i| (i.name.as_str(), i.state, i.changes.join("+"))).collect::<Vec<_>>();
    assert_eq!(of(Group::Columns), [("id", State::Same, String::new()), ("email", State::Changed, "type+nullable".into()), ("age", State::Added, String::new()), ("nickname", State::Removed, String::new())]);
    assert_eq!(of(Group::Keys), [("PRIMARY (primary)", State::Same, String::new())]);
    assert_eq!(of(Group::Indexes), [("users_email", State::Added, String::new())]);
}

#[test]
fn the_script_makes_the_picked_changes_only() {
    let (s, t) = (source(), target());
    let (from, to) = (side(D::Mysql, "app", &s), side(D::Mysql, "app", &t));
    let d = diff(&from, &to);
    let all = migration(&from, &to, &d, &differences(&d));
    let at = |w: &str| all.find(w).unwrap_or_else(|| panic!("no {w}\n{all}"));
    // Old tables go, new ones come, then the changes, and the links once every table is there.
    let order = [at("drop table app.legacy"), at("create table app.orders"), at("references app.users")];
    assert!(order.is_sorted(), "{all}");
    for w in ["varchar(255)", "nickname", "users_email", "orders_user"] {
        at(w);
    }
    let (from, to) = (side(D::Postgres, "app", &s), side(D::Postgres, "public", &t));
    let d = diff(&from, &to);
    let age = d[2].items.iter().position(|i| i.name == "age").unwrap();
    let same = d[2].items.iter().position(|i| i.name == "id").unwrap();
    let some = migration(&from, &to, &d, &HashSet::from([(2, Some(age)), (2, Some(same)), (0, None)]));
    assert_eq!(some.matches(';').count(), 2, "{some}");
    assert!(some.contains("drop table public.legacy;") && some.contains("age int default 0"), "{some}");
    // Nothing differs from itself.
    let d = diff(&from, &side(D::Postgres, "app", &s));
    assert!(differences(&d).is_empty());
}

#[test]
fn literals_compare_exactly_and_the_own_schema_does_not_count() {
    let with = |v: &str| vec![table("users", vec![ColumnInfo { default: Some(v.into()), ..col("status", "varchar(10)") }], vec![], vec![])];
    let changes = |a: &str, b: &str| {
        let (s, t) = (with(a), with(b));
        diff(&side(D::Postgres, "new", &s), &side(D::Postgres, "old", &t))[0].items[0].changes.clone()
    };
    for (a, b) in [("'ACTIVE'", "'active'"), ("'a  b'", "'a b'"), ("'it''s'", "'it''S'")] {
        assert_eq!(changes(a, b), ["default"], "{a} {b}");
    }
    for (a, b) in [("CURRENT_TIMESTAMP", "current_timestamp"), ("nextval( 'seq'::regclass)", "NEXTVAL('seq'::REGCLASS)"), ("nextval('new.t_id_seq'::regclass)", "nextval('old.t_id_seq'::regclass)")] {
        assert!(changes(a, b).is_empty(), "{a} {b}");
    }
}

#[test]
fn links_into_another_schema_stay_there() {
    let orders = |keys| vec![table("orders", vec![col("user_id", "int")], vec![], keys)];
    let run = |s: Tables, t: Tables| {
        let (from, to) = (side(D::Postgres, "app", &s), side(D::Postgres, "deployment", &t));
        let d = diff(&from, &to);
        let links: Vec<_> = d[0].items.iter().filter(|i| i.group == Group::Foreign).map(|i| i.state).collect();
        (links, migration(&from, &to, &d, &differences(&d)))
    };
    assert!(run(orders(vec![users_key("shared")]), orders(vec![])).1.contains("references shared.users (id)"));
    assert!(run(orders(vec![users_key("app")]), orders(vec![])).1.contains("references deployment.users (id)"));
    // The same link, one into the schema's own users and one into shared.
    let own = ForeignKey { schema: "deployment".into(), ..users_key("deployment") };
    assert_eq!(run(orders(vec![users_key("shared")]), orders(vec![own.clone()])).0, [State::Added, State::Removed]);
    assert_eq!(run(orders(vec![users_key("app")]), orders(vec![own])).0, [State::Same]);
}

#[test]
fn texts_line_up() {
    let v = aligned("a\nb\nc", "a\nx\nc\nd");
    let got: Vec<(&str, &str, bool)> = v.iter().map(|(a, b, d)| (a.as_deref().unwrap_or("-"), b.as_deref().unwrap_or("-"), *d)).collect();
    assert_eq!(got, [("a", "a", false), ("b", "x", true), ("c", "c", false), ("-", "d", true)]);
}
