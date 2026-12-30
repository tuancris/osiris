//! SQL of New Table and Modify Table: columns, keys, indexes, foreign keys, checks, comments and
//! table properties per dialect. Pure functions. Statements come without the final semicolon.

use super::sqltext::{qualified, quote_ident as q};
use ide_db::{CheckInfo, ColumnInfo, DbDriver as D, DbKeyKind, DbPersistence, DbReferentialAction as Action, ForeignKey, IndexInfo, TableDetails};

fn literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}
fn list(d: D, names: &[String]) -> String {
    names.iter().map(|n| q(n, d)).collect::<Vec<_>>().join(", ")
}

pub fn can_modify(d: D) -> bool {
    !matches!(d, D::Clickhouse | D::Jdbc)
}

/// The data types the type field offers.
pub fn types(d: D) -> &'static [&'static str] {
    match d {
        D::Jdbc => &[],
        D::Snowflake => &["NUMBER(38,0)", "NUMBER(10,2)", "FLOAT", "VARCHAR", "BOOLEAN", "DATE", "TIME", "TIMESTAMP_NTZ", "TIMESTAMP_LTZ", "TIMESTAMP_TZ", "VARIANT", "OBJECT", "ARRAY", "BINARY"],
        D::Sqlite => &["INTEGER", "TEXT", "REAL", "NUMERIC", "BLOB", "BOOLEAN", "DATE", "DATETIME"],
        D::Postgres => &["integer", "bigint", "smallint", "serial", "bigserial", "numeric", "real", "double precision", "boolean", "text", "varchar(255)", "uuid", "date", "timestamp", "timestamptz", "jsonb", "bytea"],
        D::Mysql => &["int", "bigint", "smallint", "tinyint(1)", "decimal(10,2)", "double", "varchar(255)", "text", "date", "datetime", "timestamp", "json", "blob"],
        D::SqlServer => &["int", "bigint", "smallint", "tinyint", "decimal(10,2)", "float", "real", "varchar(255)", "nvarchar(255)", "text", "ntext", "date", "datetime", "datetime2", "uniqueidentifier", "bit", "varbinary(max)"],
        D::Clickhouse => &["UInt64", "Int64", "Float64", "String", "Bool", "Date", "DateTime", "UUID", "Nullable(String)"],
        D::Oracle => &["NUMBER", "NUMBER(10)", "NUMBER(19, 4)", "INTEGER", "BINARY_FLOAT", "BINARY_DOUBLE", "VARCHAR2(255)", "VARCHAR2(4000)", "NVARCHAR2(255)", "CHAR(1)", "CLOB", "BLOB", "RAW(16)", "DATE", "TIMESTAMP", "TIMESTAMP WITH TIME ZONE", "INTERVAL DAY TO SECOND", "XMLTYPE"],
    }
}

// ------------------------------------------------------------------ drafts

/// A column as edited; `original` is the one it started as (`None`: new).
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Column {
    pub key: u32,
    pub original: Option<ColumnInfo>,
    pub name: String,
    pub data_type: String,
    pub not_null: bool,
    /// SQL expression; empty for none.
    pub default: String,
    pub primary: bool,
    pub comment: String,
    pub dropped: bool,
}
impl Column {
    pub fn of(c: &ColumnInfo, key: u32) -> Self {
        Self {
            key,
            original: Some(c.clone()),
            name: c.name.clone(),
            data_type: c.data_type.clone(),
            not_null: !c.nullable,
            default: c.default.clone().unwrap_or_default(),
            primary: c.primary_key,
            comment: c.comment.clone().unwrap_or_default(),
            dropped: false,
        }
    }
    pub fn live(&self) -> bool {
        !self.dropped && !self.name.trim().is_empty()
    }
}

/// A unique key or an index. An existing one is kept or dropped, not edited: the catalog does not
/// tell everything that defines it (predicates, expressions), so it could not be rebuilt.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Index {
    pub key: u32,
    /// A unique constraint (Keys), not an index (Indexes).
    pub constraint: bool,
    pub original: Option<IndexInfo>,
    pub name: String,
    pub columns: Vec<String>,
    pub unique: bool,
    pub dropped: bool,
}
impl Index {
    /// `None` for the primary key's, which follows the columns' Primary key flags.
    pub fn of(i: &IndexInfo, key: u32) -> Option<Self> {
        (i.key != Some(DbKeyKind::Primary)).then(|| Self {
            key,
            constraint: i.key == Some(DbKeyKind::Unique),
            original: Some(i.clone()),
            name: i.name.clone(),
            columns: i.columns.clone(),
            unique: i.unique,
            dropped: false,
        })
    }
}

/// A foreign key; an existing one is kept or dropped.
#[derive(Clone, PartialEq, Debug)]
pub struct Foreign {
    pub key: u32,
    pub original: Option<ForeignKey>,
    pub name: String,
    pub columns: Vec<String>,
    /// Empty: the table's own schema.
    pub ref_schema: String,
    pub ref_table: String,
    /// The referenced column of each of `columns`.
    pub ref_columns: Vec<String>,
    pub on_delete: Action,
    pub on_update: Action,
    pub dropped: bool,
}
impl Default for Foreign {
    fn default() -> Self {
        Self { key: 0, original: None, name: String::new(), columns: vec![], ref_schema: String::new(), ref_table: String::new(), ref_columns: vec![], on_delete: Action::NoAction, on_update: Action::NoAction, dropped: false }
    }
}
impl Foreign {
    pub fn of(k: &ForeignKey, key: u32) -> Self {
        Self {
            key,
            original: Some(k.clone()),
            name: k.name.clone().unwrap_or_default(),
            columns: k.columns.clone(),
            ref_schema: k.ref_schema.clone(),
            ref_table: k.ref_table.clone(),
            ref_columns: k.ref_columns.clone(),
            on_delete: k.on_delete.unwrap_or(Action::NoAction),
            on_update: k.on_update.unwrap_or(Action::NoAction),
            dropped: false,
        }
    }
    /// Everything `add foreign key` needs is there.
    pub fn complete(&self) -> bool {
        !self.name.trim().is_empty() && !self.ref_table.is_empty() && !self.columns.is_empty() && self.ref_columns.len() == self.columns.len() && self.ref_columns.iter().all(|c| !c.is_empty())
    }
}

/// A check constraint; an existing one is kept or dropped.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Check {
    pub key: u32,
    pub original: Option<CheckInfo>,
    pub name: String,
    pub expression: String,
    pub dropped: bool,
}
impl Check {
    pub fn of(c: &CheckInfo, key: u32) -> Self {
        Self { key, original: Some(c.clone()), name: c.name.clone(), expression: c.expression.clone(), dropped: false }
    }
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Keys {
    /// The primary key's constraint: PostgreSQL and SQL Server drop it by name.
    pub primary: Option<String>,
    pub indexes: Vec<Index>,
    pub foreign: Vec<Foreign>,
    pub checks: Vec<Check>,
}

// ----------------------------------------------------------------- support

/// What an engine's `alter table` adds and drops besides columns.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Support {
    pub primary: bool,
    pub unique: bool,
    pub index: bool,
    pub foreign: bool,
    pub check: bool,
}
pub fn support(d: D) -> Support {
    match d {
        D::Postgres | D::Mysql | D::SqlServer | D::Oracle => Support { primary: true, unique: true, index: true, foreign: true, check: true },
        // Constraints would take rebuilding the table; a unique index does a unique key's work.
        D::Sqlite => Support { index: true, ..Support::default() },
        D::Snowflake => Support { primary: true, ..Support::default() },
        D::Clickhouse | D::Jdbc => Support::default(),
    }
}
fn drops_key_by_name(d: D) -> bool {
    matches!(d, D::Postgres | D::SqlServer)
}
pub fn can_change_primary(d: D, columns: &[Column], name: Option<&str>) -> bool {
    support(d).primary && (!drops_key_by_name(d) || name.is_some() || !columns.iter().any(|c| c.original.as_ref().is_some_and(|o| o.primary_key)))
}
/// SQLite only renames, adds and drops.
pub fn can_alter_column(d: D, c: &Column) -> bool {
    d != D::Sqlite || c.original.is_none()
}
pub fn can_alter_index(d: D, i: &Index) -> bool {
    if i.constraint { support(d).unique } else { support(d).index }
}
pub fn can_alter_foreign(d: D, k: &Foreign) -> bool {
    support(d).foreign && k.original.as_ref().is_none_or(|o| o.name.as_ref().is_some_and(|n| !n.is_empty()))
}
pub fn comments(d: D) -> bool {
    matches!(d, D::Postgres | D::Mysql | D::Oracle | D::Snowflake)
}

/// A name for a new key, as DataGrip gives them (`orders_pk`).
pub fn key_name(d: D, table: &str, suffix: &str) -> String {
    let n = format!("{table}_{suffix}");
    if matches!(d, D::Oracle | D::Snowflake) { n.to_uppercase() } else { n }
}

/// The columns a foreign key can reference: those of primary and unique keys.
pub fn referenceable(d: D, columns: &[ColumnInfo], indexes: &[IndexInfo]) -> Vec<String> {
    let mut out: Vec<String> = columns.iter().filter(|c| c.primary_key).map(|c| c.name.clone()).collect();
    for i in indexes.iter().filter(|i| if d == D::Oracle { i.key == Some(DbKeyKind::Unique) } else { i.unique }) {
        for c in &i.columns {
            if !out.contains(c) {
                out.push(c.clone())
            }
        }
    }
    out
}

/// The actions on delete and on update, the default first.
pub fn actions(d: D) -> (&'static [Action], &'static [Action]) {
    use Action::*;
    const ALL: &[Action] = &[NoAction, Restrict, Cascade, SetNull, SetDefault];
    const INNODB: &[Action] = &[NoAction, Restrict, Cascade, SetNull];
    const TSQL: &[Action] = &[NoAction, Cascade, SetNull, SetDefault];
    match d {
        D::Postgres | D::Sqlite => (ALL, ALL),
        D::Mysql => (INNODB, INNODB),
        D::SqlServer => (TSQL, TSQL),
        D::Oracle => (&[NoAction, Cascade, SetNull], &[]),
        _ => (&[], &[]),
    }
}
pub fn action_word(a: Action) -> &'static str {
    match a {
        Action::NoAction => "no action",
        Action::Restrict => "restrict",
        Action::Cascade => "cascade",
        Action::SetNull => "set null",
        Action::SetDefault => "set default",
    }
}
pub fn action_sql(when: &str, a: Action) -> String {
    if a == Action::NoAction { String::new() } else { format!("on {when} {}", action_word(a)) }
}

// -------------------------------------------------------------- statements

/// MySQL and Snowflake read backslash escapes.
fn comment_literal(d: D, s: &str) -> String {
    if matches!(d, D::Mysql | D::Snowflake) { literal(&s.replace('\\', "\\\\")) } else { literal(s) }
}

fn definition(d: D, c: &Column) -> String {
    let fallback = match d {
        D::Clickhouse => "String",
        D::Sqlite => "TEXT",
        D::Oracle => "VARCHAR2(255)",
        D::Snowflake => "VARCHAR",
        _ => "text",
    };
    let ty = if c.data_type.trim().is_empty() { fallback } else { c.data_type.trim() };
    let mut s = format!("{} {ty}", q(c.name.trim(), d));
    if !c.default.trim().is_empty() {
        s += &format!(" default {}", c.default.trim());
    }
    if c.not_null && d != D::Clickhouse {
        s += " not null";
    }
    // MySQL keeps the comment in the definition: `change column` without it drops it.
    if d == D::Mysql && !c.comment.is_empty() {
        s += &format!(" comment {}", comment_literal(d, &c.comment));
    }
    s
}

/// Sets changed comments, naming columns as they end up and the table as it is.
fn comment_sql(d: D, schema: &str, table: &str, columns: &[Column], comment: (&str, &str)) -> Vec<String> {
    let mut out = Vec::new();
    if !comments(d) {
        return out;
    }
    let t = qualified(schema, table, d);
    let value = |v: &str| if v.is_empty() && d == D::Postgres { "null".into() } else { comment_literal(d, v) };
    let (old, new) = comment;
    if old != new {
        out.push(match d {
            D::Mysql => format!("alter table {t} comment = {}", comment_literal(d, new)),
            D::Snowflake if new.is_empty() => format!("alter table {t} unset comment"),
            _ => format!("comment on table {t} is {}", value(new)),
        });
    }
    if d == D::Mysql {
        return out;
    }
    for c in columns.iter().filter(|c| !c.dropped) {
        let old = c.original.as_ref().and_then(|o| o.comment.as_deref()).unwrap_or_default();
        let name = if c.name.trim().is_empty() { c.original.as_ref().map_or("", |o| o.name.as_str()) } else { c.name.trim() };
        if name.is_empty() || c.comment == old {
            continue;
        }
        let name = q(name, d);
        out.push(if c.comment.is_empty() && d == D::Snowflake { format!("alter table {t} alter column {name} unset comment") } else { format!("comment on column {t}.{name} is {}", value(&c.comment)) });
    }
    out
}

/// New Table: `create table`, then its comments, keys, indexes and checks.
pub fn create_table(d: D, schema: &str, name: &str, columns: &[Column], comment: &str, keys: &Keys) -> Vec<String> {
    let live: Vec<Column> = columns.iter().filter(|c| c.live()).cloned().collect();
    let mut items: Vec<String> = live.iter().map(|c| format!("    {}", definition(d, c))).collect();
    let primary: Vec<String> = live.iter().filter(|c| c.primary).map(|c| c.name.trim().to_owned()).collect();
    if !primary.is_empty() && d != D::Clickhouse {
        items.push(format!("    primary key ({})", list(d, &primary)));
    }
    let options = match d {
        D::Clickhouse => "\nengine = MergeTree\norder by tuple()".into(),
        D::Mysql if !comment.is_empty() => format!("\ncomment = {}", comment_literal(d, comment)),
        _ => String::new(),
    };
    let mut out = vec![format!("create table {}\n(\n{}\n){options}", qualified(schema, name, d), items.join(",\n"))];
    if d != D::Mysql {
        out.extend(comment_sql(d, schema, name, &live, ("", comment)));
    }
    let fresh = Keys {
        primary: None,
        indexes: keys.indexes.iter().filter(|i| i.original.is_none()).cloned().collect(),
        foreign: keys.foreign.iter().filter(|i| i.original.is_none()).cloned().collect(),
        checks: keys.checks.iter().filter(|i| i.original.is_none()).cloned().collect(),
    };
    out.extend(key_sql(d, schema, name, &[], &fresh).1);
    out
}

pub fn create_index(d: D, schema: &str, table: &str, name: &str, unique: bool, columns: &[String]) -> String {
    let unique = if unique { "unique " } else { "" };
    let columns = list(d, columns);
    match d {
        // The index carries the schema; the table is then unqualified.
        D::Sqlite => format!("create {unique}index {} on {} ({columns})", qualified(schema, name, d), q(table, d)),
        D::Oracle => format!("create {unique}index {} on {} ({columns})", qualified(schema, name, d), qualified(schema, table, d)),
        _ => format!("create {unique}index {} on {} ({columns})", q(name, d), qualified(schema, table, d)),
    }
}
pub fn drop_index(d: D, schema: &str, table: &str, name: &str) -> String {
    if matches!(d, D::Mysql | D::SqlServer) { format!("drop index {} on {}", q(name, d), qualified(schema, table, d)) } else { format!("drop index {}", qualified(schema, name, d)) }
}
pub fn add_foreign(d: D, schema: &str, table: &str, k: &Foreign) -> String {
    let to = qualified(if k.ref_schema.is_empty() { schema } else { &k.ref_schema }, &k.ref_table, d);
    let named = if k.name.trim().is_empty() { String::new() } else { format!("constraint {} ", q(k.name.trim(), d)) };
    let actions: String = [action_sql("delete", k.on_delete), action_sql("update", k.on_update)].iter().filter(|a| !a.is_empty()).map(|a| format!(" {a}")).collect();
    format!("alter table {} add {named}foreign key ({}) references {to} ({}){actions}", qualified(schema, table, d), list(d, &k.columns), list(d, &k.ref_columns))
}
pub fn drop_foreign(d: D, schema: &str, table: &str, name: &str) -> String {
    format!("alter table {} drop {} {}", qualified(schema, table, d), if d == D::Mysql { "foreign key" } else { "constraint" }, q(name, d))
}

/// What to drop before the column changes, and what to add after them. Foreign keys go first and
/// come last, as one may reference a key of the same table.
fn key_sql(d: D, schema: &str, table: &str, columns: &[Column], keys: &Keys) -> (Vec<String>, Vec<String>) {
    let s = support(d);
    let t = qualified(schema, table, d);
    let (mut drops, mut adds) = (Vec::new(), Vec::new());
    if s.foreign {
        for k in keys.foreign.iter().filter(|k| k.dropped) {
            if let Some(n) = k.original.as_ref().and_then(|o| o.name.as_ref()).filter(|n| !n.is_empty()) {
                drops.push(drop_foreign(d, schema, table, n))
            }
        }
    }
    if s.check {
        for c in keys.checks.iter().filter(|c| c.dropped) {
            if let Some(o) = &c.original {
                drops.push(format!("alter table {t} drop constraint {}", q(&o.name, d)))
            }
        }
    }
    let before: Vec<u32> = columns.iter().filter(|c| c.original.as_ref().is_some_and(|o| o.primary_key)).map(|c| c.key).collect();
    let after: Vec<&Column> = columns.iter().filter(|c| c.primary && c.live()).collect();
    let changed = before.len() != after.len() || before.iter().any(|k| !after.iter().any(|c| c.key == *k));
    if changed && can_change_primary(d, columns, keys.primary.as_deref()) {
        if !before.is_empty() {
            drops.push(if drops_key_by_name(d) { format!("alter table {t} drop constraint {}", q(keys.primary.as_deref().unwrap_or_default(), d)) } else { format!("alter table {t} drop primary key") });
        }
        if !after.is_empty() {
            let names: Vec<String> = after.iter().map(|c| c.name.trim().to_owned()).collect();
            // MySQL names every primary key PRIMARY.
            let named = if d == D::Mysql { String::new() } else { format!("constraint {} ", q(&key_name(d, table, "pk"), d)) };
            adds.push(format!("alter table {t} add {named}primary key ({})", list(d, &names)));
        }
    }
    for i in keys.indexes.iter().filter(|i| can_alter_index(d, i)) {
        match &i.original {
            Some(o) if i.dropped => drops.push(match (i.constraint, d) {
                (false, _) => drop_index(d, schema, table, &o.name),
                // MySQL's unique key is its unique index.
                (true, D::Mysql) => format!("alter table {t} drop index {}", q(&o.name, d)),
                _ => format!("alter table {t} drop constraint {}", q(&o.name, d)),
            }),
            None if !i.dropped && !i.name.trim().is_empty() && !i.columns.is_empty() => adds.push(if i.constraint {
                format!("alter table {t} add constraint {} unique ({})", q(i.name.trim(), d), list(d, &i.columns))
            } else {
                create_index(d, schema, table, i.name.trim(), i.unique, &i.columns)
            }),
            _ => {}
        }
    }
    if s.check {
        for c in keys.checks.iter().filter(|c| c.original.is_none() && !c.dropped && !c.name.trim().is_empty() && !c.expression.trim().is_empty()) {
            adds.push(format!("alter table {t} add constraint {} check ({})", q(c.name.trim(), d), c.expression.trim()))
        }
    }
    if s.foreign {
        for k in keys.foreign.iter().filter(|k| k.original.is_none() && !k.dropped && k.complete()) {
            adds.push(add_foreign(d, schema, table, k))
        }
    }
    (drops, adds)
}

// -------------------------------------------------------------- properties

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PropertySupport {
    /// MySQL's storage engine.
    pub access_method: bool,
    pub owner: bool,
    pub tablespace: bool,
    pub options: bool,
    pub persistence: bool,
}
pub fn property_support(d: D) -> PropertySupport {
    let pg = d == D::Postgres;
    let storage = matches!(d, D::Postgres | D::Mysql | D::Oracle);
    PropertySupport { access_method: d == D::Mysql, owner: pg, tablespace: storage, options: storage, persistence: pg }
}

/// The table properties as the dialog's fields show them.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Properties {
    pub access_method: String,
    pub owner: String,
    pub tablespace: String,
    /// MySQL's row format.
    pub row_format: String,
    /// SQL Server's and Oracle's data compression.
    pub compression: String,
    /// `name=value, …` without the two above.
    pub options: String,
    pub persistence: Option<DbPersistence>,
}
impl Properties {
    pub fn of(t: &TableDetails) -> Self {
        let options = t.storage_options.as_deref().unwrap_or_default();
        let one = |k: &str| options.iter().find(|o| o.0 == k).map(|o| o.1.clone()).unwrap_or_default();
        Self {
            access_method: t.access_method.clone().unwrap_or_default(),
            owner: t.owner.clone().unwrap_or_default(),
            tablespace: t.tablespace.clone().unwrap_or_default(),
            row_format: one("row_format"),
            compression: one("data_compression"),
            options: options.iter().filter(|o| o.0 != "row_format" && o.0 != "data_compression").map(|o| format!("{}={}", o.0, o.1)).collect::<Vec<_>>().join(", "),
            persistence: t.persistence,
        }
    }
}
/// The catalog reported something: the dialog has a Properties tab.
pub fn has_properties(t: &TableDetails) -> bool {
    t.owner.is_some() || t.tablespace.is_some() || t.access_method.is_some() || t.storage_options.is_some() || t.partitioning.is_some() || t.persistence.is_some()
}

/// `name=value, …` as typed: the last value of a name wins, entries without `=` are left out.
fn parse_options(text: &str, lower: bool) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for e in text.split(',') {
        let Some((k, v)) = e.split_once('=') else { continue };
        let k = if lower { k.trim().to_lowercase() } else { k.trim().to_owned() };
        let v = v.trim().to_owned();
        if k.is_empty() || v.is_empty() {
            continue;
        }
        match out.iter_mut().find(|o| o.0 == k) {
            Some(o) => o.1 = v,
            None => out.push((k, v)),
        }
    }
    out
}
fn option_value(v: &str) -> String {
    if v.chars().all(|c| c.is_ascii_alphanumeric() || "_.+-".contains(c)) { v.into() } else { literal(v) }
}
fn has(o: &[(String, String)], k: &str) -> bool {
    o.iter().any(|x| x.0 == k)
}

pub fn row_formats(engine: &str, current: &str) -> Vec<String> {
    let mut v: Vec<&str> = vec![current, "default"];
    v.extend_from_slice(match engine.to_lowercase().as_str() {
        "innodb" => &["dynamic", "compact", "redundant", "compressed"][..],
        "myisam" => &["dynamic", "fixed", "compressed"],
        "aria" => &["page", "dynamic", "fixed"],
        _ => &[],
    });
    unique(v)
}
pub fn compressions(d: D, original: &str) -> Vec<String> {
    let mut v = Vec::new();
    if d == D::Oracle {
        v.extend(["none", "basic", "advanced", original]);
    } else {
        if original.starts_with("mixed") {
            v.push(original)
        }
        v.extend(if original.contains("columnstore") { &["columnstore", "columnstore_archive"][..] } else { &["none", "row", "page"] });
    }
    unique(v)
}
fn unique(v: Vec<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in v {
        if !s.is_empty() && !out.iter().any(|o| o == s) {
            out.push(s.into())
        }
    }
    out
}

/// One statement: each `alter table` may rebuild the table.
fn mysql_properties(t: &str, o: &Properties, v: &Properties) -> Vec<String> {
    let (before, after) = (parse_options(&o.options, true), parse_options(&v.options, true));
    let mut c = Vec::new();
    let engine = v.access_method.trim();
    if !engine.is_empty() && engine != o.access_method {
        c.push(format!("engine = {}", q(engine, D::Mysql)));
    }
    if !v.row_format.is_empty() && v.row_format != o.row_format {
        c.push(format!("row_format = {}", v.row_format));
    }
    // There is no `reset`, and most numeric options refuse `default`.
    for (k, _) in before.iter().filter(|b| !has(&after, &b.0)) {
        c.push(format!(
            "{k} = {}",
            match k.as_str() {
                "autoextend_size" | "avg_row_length" | "checksum" | "delay_key_write" | "key_block_size" | "max_rows" | "min_rows" => "0",
                "compression" => "''",
                "encryption" => "'N'",
                _ => "default",
            }
        ));
    }
    for (k, x) in after.iter().filter(|a| !before.contains(a)) {
        c.push(format!("{k} = {}", if k == "compression" || k == "encryption" { literal(x) } else { option_value(x) }));
    }
    let space = v.tablespace.trim();
    if !space.is_empty() && space != o.tablespace {
        c.push(format!("tablespace {}", q(space, D::Mysql)));
    }
    if c.is_empty() { vec![] } else { vec![format!("alter table {t} {}", c.join(", "))] }
}

/// A tablespace or compression change moves the table, with everything else in the same statement.
fn oracle_properties(t: &str, o: &Properties, v: &Properties) -> Vec<String> {
    let (before, mut after) = (parse_options(&o.options, true), parse_options(&v.options, true));
    for (k, x) in [("pctfree", "10"), ("initrans", "1")] {
        if has(&before, k) && !has(&after, k) {
            after.push((k.into(), x.into()))
        }
    }
    let compresses = v.compression != o.compression;
    // A move to basic compression sets a `pctfree` it does not name to 0.
    let named = |k: &str| compresses && v.compression == "basic" && k == "pctfree";
    let attributes: Vec<String> = after.iter().filter(|a| !before.contains(a) || named(&a.0)).map(|(k, x)| format!("{k} {}", option_value(x))).collect();
    let mut parts = Vec::new();
    if v.tablespace != o.tablespace {
        parts.push(format!("tablespace {}", q(&v.tablespace, D::Oracle)))
    }
    let moves = !parts.is_empty() || compresses;
    parts.extend(attributes);
    if compresses {
        parts.push(if v.compression == "none" { "nocompress".into() } else { format!("row store compress {}", v.compression) })
    }
    if parts.is_empty() {
        vec![]
    } else if moves {
        // Without `update indexes` every index of the table becomes unusable.
        vec![format!("alter table {t} move {} update indexes", parts.join(" "))]
    } else {
        vec![format!("alter table {t} {}", parts.join(" "))]
    }
}

fn property_sql(d: D, schema: &str, table: &str, o: &Properties, v: &Properties) -> Vec<String> {
    let t = qualified(schema, table, d);
    match d {
        D::Mysql => mysql_properties(&t, o, v),
        D::Oracle => oracle_properties(&t, o, v),
        D::SqlServer if !v.compression.is_empty() && v.compression != o.compression => vec![format!("alter table {t} rebuild with (data_compression = {})", v.compression)],
        D::Postgres => {
            let mut out = Vec::new();
            if v.persistence != o.persistence && o.persistence != Some(DbPersistence::Temporary) {
                match v.persistence {
                    Some(DbPersistence::Unlogged) => out.push(format!("alter table {t} set unlogged")),
                    Some(DbPersistence::Permanent) => out.push(format!("alter table {t} set logged")),
                    _ => {}
                }
            }
            let (before, after) = (parse_options(&o.options, false), parse_options(&v.options, false));
            let reset: Vec<&str> = before.iter().filter(|b| !has(&after, &b.0)).map(|b| b.0.as_str()).collect();
            let set: Vec<String> = after.iter().filter(|a| !before.contains(a)).map(|(k, x)| format!("{k} = {}", option_value(x))).collect();
            if !reset.is_empty() {
                out.push(format!("alter table {t} reset ({})", reset.join(", ")))
            }
            if !set.is_empty() {
                out.push(format!("alter table {t} set ({})", set.join(", ")))
            }
            let space = v.tablespace.trim();
            if !space.is_empty() && space != o.tablespace {
                out.push(format!("alter table {t} set tablespace {}", q(space, d)))
            }
            out
        }
        _ => vec![],
    }
}

// ------------------------------------------------------------------- alter

pub struct Alter<'a> {
    pub schema: &'a str,
    pub table: &'a str,
    /// The new name.
    pub name: &'a str,
    pub columns: &'a [Column],
    /// The table's comment as it was and as edited.
    pub comment: (&'a str, &'a str),
    pub keys: &'a Keys,
    pub properties: Option<(&'a Properties, &'a Properties)>,
}

fn sp_rename(name: &str, to: &str, column: bool) -> String {
    format!("exec sp_rename N{}, N{}{}", literal(name), literal(to), if column { ", N'COLUMN'" } else { "" })
}

/// `alter column` takes the type and nullability together; the default is a constraint, which has
/// to go for as long as the type changes.
fn sqlserver_column(t: &str, name: &str, c: &Column, o: &ColumnInfo) -> Vec<String> {
    let ty = if c.data_type.trim().is_empty() { &o.data_type } else { c.data_type.trim() };
    let value = c.default.trim();
    let typed = ty != o.data_type;
    let defaulted = value != o.default.as_deref().unwrap_or_default().trim();
    let col = q(name, D::SqlServer);
    let named = o.default_constraint.as_ref().map(|n| q(n, D::SqlServer));
    let mut out = Vec::new();
    if let Some(n) = named.as_ref().filter(|_| typed || defaulted) {
        out.push(format!("alter table {t} drop constraint {n}"));
    }
    if typed || c.not_null == o.nullable {
        out.push(format!("alter table {t} alter column {col} {ty} {}", if c.not_null { "not null" } else { "null" }));
    }
    if !value.is_empty() && (defaulted || named.is_some() && typed) {
        let n = named.map(|n| format!("constraint {n} ")).unwrap_or_default();
        out.push(format!("alter table {t} add {n}default {value} for {col}"));
    }
    out
}

/// The statements that turn the table into what was edited.
pub fn alter_table(d: D, a: &Alter) -> Vec<String> {
    if !can_modify(d) {
        return vec![];
    }
    let t = qualified(a.schema, a.table, d);
    let (mut out, adds) = key_sql(d, a.schema, a.table, a.columns, a.keys);
    for c in a.columns {
        let Some(o) = &c.original else {
            if c.live() {
                let def = definition(d, c);
                out.push(match d {
                    D::Oracle => format!("alter table {t} add ({def})"),
                    D::SqlServer => format!("alter table {t} add {def}"),
                    _ => format!("alter table {t} add column {def}"),
                })
            }
            continue;
        };
        let old = q(&o.name, d);
        if c.dropped {
            if let Some(n) = &o.default_constraint {
                out.push(format!("alter table {t} drop constraint {}", q(n, d)))
            }
            out.push(format!("alter table {t} drop column {old}"));
            continue;
        }
        let name = if c.name.trim().is_empty() { &o.name } else { c.name.trim() };
        let renamed = name != o.name;
        let col = q(name, d);
        let ty = c.data_type.trim();
        let typed = !ty.is_empty() && ty != o.data_type;
        let nulled = c.not_null == o.nullable;
        let default = c.default.trim();
        let defaulted = default != o.default.as_deref().unwrap_or_default().trim();
        match d {
            D::Mysql => {
                if renamed || typed || nulled || defaulted || c.comment != o.comment.as_deref().unwrap_or_default() {
                    let whole = Column { name: name.into(), data_type: if ty.is_empty() { o.data_type.clone() } else { ty.into() }, ..c.clone() };
                    out.push(format!("alter table {t} change column {old} {}", definition(d, &whole)))
                }
            }
            D::Oracle => {
                if typed {
                    out.push(format!("alter table {t} modify ({old} {ty})"))
                }
                if nulled {
                    out.push(format!("alter table {t} modify ({old} {})", if c.not_null { "not null" } else { "null" }))
                }
                if defaulted {
                    out.push(format!("alter table {t} modify ({old} default {})", if default.is_empty() { "null" } else { default }))
                }
                if renamed {
                    out.push(format!("alter table {t} rename column {old} to {col}"))
                }
            }
            D::SqlServer => {
                if renamed {
                    out.push(sp_rename(&format!("{t}.{old}"), name, true))
                }
                out.extend(sqlserver_column(&t, name, c, o));
            }
            _ => {
                if renamed {
                    out.push(format!("alter table {t} rename column {old} to {col}"))
                }
                if d == D::Sqlite {
                    continue;
                }
                let alter = format!("alter table {t} alter column {col}");
                if typed {
                    out.push(format!("{alter} {} {ty}", if d == D::Snowflake { "set data type" } else { "type" }))
                }
                if nulled {
                    out.push(format!("{alter} {} not null", if c.not_null { "set" } else { "drop" }))
                }
                if defaulted && default.is_empty() {
                    out.push(format!("{alter} drop default"))
                } else if defaulted && d == D::Postgres {
                    // Snowflake cannot give an existing column a default.
                    out.push(format!("{alter} set default {default}"))
                }
            }
        }
    }
    let mut storage = a.properties.map(|(o, v)| property_sql(d, a.schema, a.table, o, v)).unwrap_or_default();
    // MySQL's engine goes before the added keys: MyISAM drops a foreign key without an error.
    if d == D::Mysql {
        out.append(&mut storage);
    }
    out.extend(adds);
    out.extend(comment_sql(d, a.schema, a.table, a.columns, a.comment));
    out.append(&mut storage);
    // Last: the statements above name the table as it was.
    let name = if a.name.trim().is_empty() { a.table } else { a.name.trim() };
    if name != a.table {
        out.push(match d {
            D::SqlServer => sp_rename(&t, name, false),
            D::Mysql => format!("rename table {t} to {}", qualified(a.schema, name, d)),
            D::Snowflake => format!("alter table {t} rename to {}", qualified(a.schema, name, d)),
            _ => format!("alter table {t} rename to {}", q(name, d)),
        });
    }
    // Renaming needs the table's ownership.
    if let Some((o, v)) = a.properties
        && property_support(d).owner
        && !v.owner.trim().is_empty()
        && v.owner.trim() != o.owner
    {
        out.push(format!("alter table {} owner to {}", qualified(a.schema, name, d), q(v.owner.trim(), d)));
    }
    out
}

/// Statements as a script.
pub fn script(statements: &[String]) -> String {
    statements.iter().map(|s| format!("{s};")).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
#[path = "tests/tablesql.rs"]
mod tests;
