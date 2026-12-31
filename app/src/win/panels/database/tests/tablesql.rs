use super::*;

fn col(name: &str, ty: &str) -> ColumnInfo {
    ColumnInfo { name: name.into(), data_type: ty.into(), nullable: true, default: None, primary_key: false, comment: None, default_constraint: None }
}
fn pk(name: &str, ty: &str) -> ColumnInfo {
    ColumnInfo { nullable: false, primary_key: true, ..col(name, ty) }
}
fn drafts(c: &[ColumnInfo]) -> Vec<Column> {
    c.iter().enumerate().map(|(i, c)| Column::of(c, i as u32)).collect()
}
fn new(key: u32, name: &str, ty: &str) -> Column {
    Column { key, name: name.into(), data_type: ty.into(), ..Column::default() }
}
fn alter(d: D, schema: &str, (table, name): (&str, &str), columns: &[Column], keys: Keys) -> Vec<String> {
    alter_table(d, &Alter { schema, table, name, columns, comment: ("", ""), keys: &keys, properties: None })
}
fn orders(keyed: bool) -> Vec<Column> {
    drafts(&[if keyed { pk("id", "int") } else { ColumnInfo { nullable: false, ..col("id", "int") } }, col("code", "varchar(10)")])
}
const ALL: [(D, &str); 5] = [(D::Postgres, "public"), (D::Mysql, "app"), (D::SqlServer, "dbo"), (D::Oracle, "APP"), (D::Sqlite, "main")];
fn each(f: impl Fn(D, &str) -> Vec<String>) -> Vec<String> {
    ALL.iter().map(|(d, s)| f(*d, s).join("; ")).collect()
}

#[test]
fn columns_per_dialect() {
    let users = [pk("id", "INTEGER"), ColumnInfo { nullable: false, ..col("email", "TEXT") }, col("name", "TEXT")];
    assert_eq!(create_table(D::Sqlite, "main", "people", &drafts(&users), "", &Keys::default()), ["create table people\n(\n    id INTEGER not null,\n    email TEXT not null,\n    name TEXT,\n    primary key (id)\n)"]);
    let mut c = drafts(&users);
    c[1].name = "mail".into();
    c[2].dropped = true;
    c.push(Column { default: "0".into(), ..new(9, "age", "INTEGER") });
    assert_eq!(
        alter(D::Sqlite, "main", ("users", "people"), &c, Keys::default()),
        ["alter table users rename column email to mail", "alter table users drop column name", "alter table users add column age INTEGER default 0", "alter table users rename to people"]
    );
    let mut c = drafts(&users);
    (c[2].data_type, c[2].not_null, c[2].default) = ("varchar(40)".into(), true, "''".into());
    assert_eq!(
        alter(D::Postgres, "public", ("users", "users"), &c, Keys::default()),
        ["alter table public.users alter column name type varchar(40)", "alter table public.users alter column name set not null", "alter table public.users alter column name set default ''"]
    );
    assert_eq!(alter(D::Mysql, "app", ("users", "users"), &c, Keys::default()), ["alter table app.users change column name name varchar(40) default '' not null"]);
    let mut c = drafts(&[pk("ID", "NUMBER"), col("NAME", "VARCHAR2(40)")]);
    (c[1].data_type, c[1].not_null, c[1].name) = ("VARCHAR2(80)".into(), true, "FULL_NAME".into());
    c.push(Column { default: "SYSDATE".into(), ..new(9, "HIRED", "DATE") });
    assert_eq!(
        alter(D::Oracle, "HR", ("EMP", "EMP"), &c, Keys::default()),
        ["alter table HR.EMP modify (NAME VARCHAR2(80))", "alter table HR.EMP modify (NAME not null)", "alter table HR.EMP rename column NAME to FULL_NAME", "alter table HR.EMP add (HIRED DATE default SYSDATE)"]
    );
}

#[test]
fn sql_server_defaults_are_constraints() {
    let c = drafts(&[pk("id", "int"), ColumnInfo { default: Some("('new')".into()), default_constraint: Some("DF_state".into()), ..col("state", "varchar(10)") }]);
    let change = |f: fn(&mut Column)| {
        let mut c = c.clone();
        f(&mut c[1]);
        alter(D::SqlServer, "dbo", ("orders", "orders"), &c, Keys::default())
    };
    assert_eq!(change(|c| c.dropped = true), ["alter table dbo.orders drop constraint DF_state", "alter table dbo.orders drop column state"]);
    assert_eq!(
        change(|c| (c.name, c.data_type) = ("the state".into(), "varchar(40)".into())),
        [
            "exec sp_rename N'dbo.orders.state', N'the state', N'COLUMN'",
            "alter table dbo.orders drop constraint DF_state",
            "alter table dbo.orders alter column [the state] varchar(40) null",
            "alter table dbo.orders add constraint DF_state default ('new') for [the state]"
        ]
    );
    assert_eq!(change(|c| c.default.clear()), ["alter table dbo.orders drop constraint DF_state"]);
}

#[test]
fn keys_and_indexes() {
    let add = each(|d, s| {
        let mut c = orders(false);
        c[0].primary = true;
        alter(d, s, ("orders", "orders"), &c, Keys::default())
    });
    assert_eq!(
        add,
        [
            "alter table public.orders add constraint orders_pk primary key (id)",
            "alter table app.orders add primary key (id)",
            "alter table dbo.orders add constraint orders_pk primary key (id)",
            "alter table APP.\"orders\" add constraint ORDERS_PK primary key (\"id\")",
            ""
        ]
    );
    let mut c = orders(true);
    (c[1].name, c[1].primary, c[1].not_null) = ("sku".into(), true, true);
    assert_eq!(
        alter(D::Postgres, "public", ("orders", "orders"), &c, Keys { primary: Some("orders_pkey".into()), ..Keys::default() }),
        [
            "alter table public.orders drop constraint orders_pkey",
            "alter table public.orders rename column code to sku",
            "alter table public.orders alter column sku set not null",
            "alter table public.orders add constraint orders_pk primary key (id, sku)"
        ]
    );
    // Without the constraint's name there is nothing to drop it by.
    let mut c = orders(true);
    c[0].primary = false;
    assert!(alter(D::Postgres, "public", ("orders", "orders"), &c, Keys::default()).is_empty() && !can_change_primary(D::Postgres, &c, None));
    // Renaming a key column keeps the key.
    let mut c = orders(true);
    c[0].name = "order_id".into();
    assert_eq!(alter(D::Mysql, "app", ("orders", "orders"), &c, Keys::default()), ["alter table app.orders change column id order_id int not null"]);

    let index = |constraint, name: &str| Keys { indexes: vec![Index { constraint, name: name.into(), columns: vec!["code".into()], unique: true, ..Index::default() }], ..Keys::default() };
    assert_eq!(
        each(|d, s| alter(d, s, ("orders", "orders"), &orders(false), index(false, "ix"))),
        [
            "create unique index ix on public.orders (code)",
            "create unique index ix on app.orders (code)",
            "create unique index ix on dbo.orders (code)",
            "create unique index APP.\"ix\" on APP.\"orders\" (\"code\")",
            "create unique index ix on orders (code)"
        ]
    );
    let old = |key, d: D, s: &str| {
        let i = IndexInfo { name: "old".into(), unique: true, columns: vec!["code".into()], key };
        alter(d, s, ("orders", "orders"), &orders(false), Keys { indexes: vec![Index { dropped: true, ..Index::of(&i, 1).unwrap() }], ..Keys::default() })
    };
    assert_eq!(each(|d, s| old(None, d, s)), ["drop index public.old", "drop index old on app.orders", "drop index old on dbo.orders", "drop index APP.\"old\"", "drop index old"]);
    assert_eq!(
        each(|d, s| old(Some(DbKeyKind::Unique), d, s)),
        ["alter table public.orders drop constraint old", "alter table app.orders drop index old", "alter table dbo.orders drop constraint old", "alter table APP.\"orders\" drop constraint \"old\"", ""]
    );
    assert!(Index::of(&IndexInfo { name: "p".into(), unique: true, columns: vec![], key: Some(DbKeyKind::Primary) }, 1).is_none());
    assert_eq!(create_index(D::Sqlite, "aux", "t", "ix", false, &["a".into()]), "create index aux.ix on t (a)");
}

#[test]
fn foreign_keys_and_checks() {
    let k = Foreign { name: "orders_customers_fk".into(), columns: vec!["code".into()], ref_table: "customers".into(), ref_columns: vec!["id".into()], on_delete: Action::Cascade, ..Foreign::default() };
    let keys = |k: Foreign| Keys { foreign: vec![k], checks: vec![Check { name: "c".into(), expression: "code > 0".into(), ..Check::default() }], ..Keys::default() };
    assert_eq!(
        alter(D::Postgres, "public", ("orders", "orders"), &orders(false), keys(Foreign { ref_schema: "sales".into(), on_update: Action::SetNull, ..k.clone() })),
        [
            "alter table public.orders add constraint c check (code > 0)",
            "alter table public.orders add constraint orders_customers_fk foreign key (code) references sales.customers (id) on delete cascade on update set null"
        ]
    );
    assert!(alter(D::Sqlite, "main", ("orders", "orders"), &orders(false), keys(k.clone())).is_empty());
    assert_eq!(create_table(D::Mysql, "app", "orders", &orders(true), "", &keys(k.clone())).len(), 3);
    for bad in [Foreign { name: " ".into(), ..k.clone() }, Foreign { ref_table: String::new(), ..k.clone() }, Foreign { ref_columns: vec![String::new()], ..k.clone() }] {
        assert!(!bad.complete());
    }
    let old = ForeignKey { schema: "app".into(), table: "orders".into(), columns: vec!["code".into()], ref_schema: "app".into(), ref_table: "customers".into(), ref_columns: vec!["id".into()], name: Some("fk".into()), on_delete: Some(Action::Cascade), on_update: None };
    let drop = |d| alter(d, "app", ("orders", "orders"), &orders(false), Keys { foreign: vec![Foreign { dropped: true, ..Foreign::of(&old, 1) }], ..Keys::default() });
    assert_eq!(drop(D::Postgres), ["alter table app.orders drop constraint fk"]);
    assert_eq!(drop(D::Mysql), ["alter table app.orders drop foreign key fk"]);
    assert!(!can_alter_foreign(D::Postgres, &Foreign::of(&ForeignKey { name: None, ..old }, 1)));
    let columns = [pk("id", "int"), col("code", "int"), col("email", "int")];
    let ix = |n: &str, key| IndexInfo { name: n.into(), unique: true, columns: vec![n.into()], key };
    let indexes = [ix("code", Some(DbKeyKind::Unique)), ix("email", None)];
    assert_eq!(referenceable(D::Postgres, &columns, &indexes), ["id", "code", "email"]);
    assert_eq!(referenceable(D::Oracle, &columns, &indexes), ["id", "code"]);
}

#[test]
fn comments_per_dialect() {
    let mut c = drafts(&[pk("id", "INTEGER"), ColumnInfo { comment: Some("Free text".into()), ..col("note", "TEXT") }]);
    c[0].comment = "Order's id".into();
    c[1].comment.clear();
    let run = |d, comment| alter_table(d, &Alter { schema: "HR", table: "T", name: "T", columns: &c, comment, keys: &Keys::default(), properties: None });
    assert_eq!(run(D::Postgres, ("", "Đơn")), ["comment on table \"HR\".\"T\" is 'Đơn'", "comment on column \"HR\".\"T\".id is 'Order''s id'", "comment on column \"HR\".\"T\".note is null"]);
    assert_eq!(run(D::Snowflake, ("Old", "")), ["alter table HR.T unset comment", "comment on column HR.T.\"id\" is 'Order''s id'", "alter table HR.T alter column \"note\" unset comment"]);
    assert_eq!(run(D::Mysql, ("", "a\\b")), ["alter table HR.T change column id id INTEGER not null comment 'Order''s id'", "alter table HR.T change column note note TEXT", "alter table HR.T comment = 'a\\\\b'"]);
    assert!(run(D::Sqlite, ("", "x")).is_empty());
}

#[test]
fn table_properties() {
    let of = |method: &str, space: &str, options: &[(&str, &str)]| {
        Properties::of(&TableDetails {
            owner: Some("loader".into()),
            tablespace: Some(space.into()),
            access_method: Some(method.into()),
            storage_options: Some(options.iter().map(|(a, b)| ((*a).into(), (*b).into())).collect()),
            persistence: Some(DbPersistence::Unlogged),
            ..TableDetails::default()
        })
    };
    let run = |d, o: &Properties, name, f: &dyn Fn(&mut Properties)| {
        let mut v = o.clone();
        f(&mut v);
        alter_table(d, &Alter { schema: "s", table: "bulk", name, columns: &[], comment: ("", ""), keys: &Keys::default(), properties: Some((o, &v)) })
    };
    let pg = of("heap", "pg_default", &[("fillfactor", "70"), ("toast.x", "false")]);
    assert_eq!(pg.options, "fillfactor=70, toast.x=false");
    assert!(run(D::Postgres, &pg, "bulk", &|_| {}).is_empty());
    assert_eq!(
        run(D::Postgres, &pg, "load", &|v| (v.owner, v.persistence, v.options) = ("admin".into(), Some(DbPersistence::Permanent), "fillfactor=50, y = a b".into())),
        ["alter table s.bulk set logged", "alter table s.bulk reset (toast.x)", "alter table s.bulk set (fillfactor = 50, y = 'a b')", "alter table s.bulk rename to load", "alter table s.load owner to admin"]
    );
    let my = of("InnoDB", "", &[("row_format", "compressed"), ("key_block_size", "8"), ("stats_persistent", "1")]);
    assert_eq!(
        run(D::Mysql, &my, "bulk", &|v| (v.access_method, v.row_format, v.options) = ("MyISAM".into(), "default".into(), "compression=zlib".into())),
        ["alter table s.bulk engine = MyISAM, row_format = default, key_block_size = 0, stats_persistent = default, compression = 'zlib'"]
    );
    let or = of("", "USERS", &[("pctfree", "20"), ("initrans", "2"), ("data_compression", "none")]);
    assert_eq!(run(D::Oracle, &or, "bulk", &|v| v.options = "pctfree=5, INITRANS=2".into()), ["alter table \"s\".\"bulk\" pctfree 5"]);
    assert_eq!(run(D::Oracle, &or, "bulk", &|v| v.compression = "basic".into()), ["alter table \"s\".\"bulk\" move pctfree 20 row store compress basic update indexes"]);
    assert_eq!(compressions(D::SqlServer, "mixed columnstore"), ["mixed columnstore", "columnstore", "columnstore_archive"]);
    assert_eq!(row_formats("MyISAM", "fixed"), ["fixed", "default", "dynamic", "compressed"]);
}
