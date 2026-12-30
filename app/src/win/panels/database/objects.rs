//! SQL the Database tree runs or writes into a console: rename, drop, truncate, create, and the
//! templates of SQL Scripts. Statements come without the final semicolon (Oracle refuses it).

use super::sqltext::{qualified, quote_ident as q};
use ide_db::{ColumnInfo, DbDriver as D};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Table,
    View,
    MatView,
    Column,
    Index,
    Schema,
    Function,
    Procedure,
    Package,
    Trigger,
    Sequence,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Self::Table => "table",
            Self::View => "view",
            Self::MatView => "materialized view",
            Self::Column => "column",
            Self::Index => "index",
            Self::Schema => "schema",
            Self::Function => "function",
            Self::Procedure => "procedure",
            Self::Package => "package",
            Self::Trigger => "trigger",
            Self::Sequence => "sequence",
        }
    }
}

/// An object of a schema. `table` is the one a column, index or trigger belongs to.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Object {
    pub kind: Kind,
    pub schema: String,
    pub table: String,
    pub name: String,
    /// Argument types of a routine: overloads share a name.
    pub arguments: String,
}

/// Copy Reference: the qualified name.
pub fn reference(d: D, o: &Object) -> String {
    match o.kind {
        Kind::Schema => q(&o.name, d),
        Kind::Column => format!("{}.{}", qualified(&o.schema, &o.table, d), q(&o.name, d)),
        _ => qualified(&o.schema, &o.name, d),
    }
}

pub fn can_rename(d: D, k: Kind) -> bool {
    d != D::Jdbc
        && match k {
            Kind::Table | Kind::Column => true,
            // Oracle renames a view only in the connected user's own schema.
            Kind::View => !matches!(d, D::Sqlite | D::Oracle),
            Kind::Index => d == D::Postgres,
            Kind::Schema => matches!(d, D::Postgres | D::Snowflake),
            _ => false,
        }
}

pub fn can_drop(d: D, k: Kind) -> bool {
    match d {
        D::Jdbc => false,
        D::Clickhouse => matches!(k, Kind::Table | Kind::View | Kind::MatView | Kind::Column | Kind::Schema),
        D::Snowflake => !matches!(k, Kind::Index | Kind::Trigger),
        D::Sqlite => k != Kind::Schema,
        // Its default constraint would have to go first.
        D::SqlServer => k != Kind::Column,
        _ => true,
    }
}

fn literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

pub fn rename(d: D, o: &Object, to: &str) -> String {
    let name = reference(d, o);
    if d == D::SqlServer {
        let kind = if o.kind == Kind::Column { ", N'COLUMN'" } else { "" };
        return format!("exec sp_rename N{}, N{}{kind}", literal(&name), literal(to));
    }
    let bare = q(to, d);
    let full = qualified(&o.schema, to, d);
    match o.kind {
        Kind::Schema => format!("alter schema {name} rename to {bare}"),
        Kind::Column => format!("alter table {} rename column {} to {bare}", qualified(&o.schema, &o.table, d), q(&o.name, d)),
        Kind::Index => format!("alter index {name} rename to {bare}"),
        _ if matches!(d, D::Mysql | D::Clickhouse) => format!("rename table {name} to {full}"),
        // An unqualified new name would move the object to the session's schema.
        k if d == D::Snowflake => format!("alter {} {name} rename to {full}", k.word()),
        k => format!("alter {} {name} rename to {bare}", k.word()),
    }
}

pub fn drop(d: D, o: &Object, cascade: bool) -> String {
    let name = reference(d, o);
    let table = qualified(&o.schema, &o.table, d);
    let cascade = if cascade && d == D::Postgres { " cascade" } else { "" };
    match o.kind {
        Kind::Column => format!("alter table {table} drop column {}{cascade}", q(&o.name, d)),
        Kind::Index if matches!(d, D::Mysql | D::SqlServer) => format!("drop index {} on {table}", q(&o.name, d)),
        Kind::Schema if d == D::Oracle => format!("drop user {name} cascade"),
        Kind::Schema if matches!(d, D::Mysql | D::Clickhouse) => format!("drop database {name}"),
        Kind::MatView if d == D::Clickhouse => format!("drop table {name}"),
        Kind::Function | Kind::Procedure if matches!(d, D::Postgres | D::Snowflake) => {
            format!("drop {} {name}({}){cascade}", o.kind.word(), o.arguments)
        }
        Kind::Trigger if d == D::Postgres => format!("drop trigger {} on {table}{cascade}", q(&o.name, d)),
        k => format!("drop {} {name}{cascade}", k.word()),
    }
}

pub fn truncate(d: D, schema: &str, table: &str) -> String {
    let name = qualified(schema, table, d);
    if d == D::Sqlite { format!("delete from {name}") } else { format!("truncate table {name}") }
}

pub fn create_schema(d: D, name: &str) -> String {
    format!("create {} {}", if matches!(d, D::Mysql | D::Clickhouse) { "database" } else { "schema" }, q(name, d))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Script {
    SelectAll,
    SelectFirst,
    Insert,
    Update,
    Delete,
}

pub const SCRIPTS: [(Script, &str); 5] = [
    (Script::SelectAll, "Select all rows from a table"),
    (Script::SelectFirst, "Select first N rows from a table"),
    (Script::Insert, "Insert rows into a table"),
    (Script::Update, "Update values in a table"),
    (Script::Delete, "Delete rows from a table"),
];

/// A template to fill in: `?` stands for the values.
pub fn script(d: D, kind: Script, schema: &str, table: &str, columns: &[ColumnInfo]) -> String {
    let t = qualified(schema, table, d);
    let names: Vec<String> = columns.iter().map(|c| q(&c.name, d)).collect();
    let keys: Vec<String> = columns.iter().filter(|c| c.primary_key).map(|c| q(&c.name, d)).collect();
    let by = if keys.is_empty() { names.iter().take(1).cloned().collect() } else { keys };
    let by = if by.is_empty() { "1 = 0".into() } else { by.iter().map(|k| format!("{k} = ?")).collect::<Vec<_>>().join(" and ") };
    match kind {
        Script::SelectAll => format!("select *\nfrom {t};\n"),
        Script::SelectFirst => match d {
            D::Oracle => format!("select *\nfrom {t}\nfetch first 10 rows only;\n"),
            D::SqlServer => format!("select top 10 *\nfrom {t};\n"),
            _ => format!("select *\nfrom {t}\nlimit 10;\n"),
        },
        Script::Insert => format!("insert into {t} ({})\nvalues ({});\n", names.join(", "), vec!["?"; names.len()].join(", ")),
        Script::Update => {
            let mut set: Vec<String> = columns.iter().filter(|c| !c.primary_key).map(|c| format!("{} = ?", q(&c.name, d))).collect();
            if d == D::Clickhouse {
                return format!("alter table {t}\nupdate {}\nwhere 1 = 0;\n", set.join(",\n       "));
            }
            if set.is_empty() {
                set = names.iter().map(|n| format!("{n} = ?")).collect();
            }
            format!("update {t}\nset {}\nwhere {by};\n", set.join(",\n    "))
        }
        Script::Delete if d == D::Clickhouse => format!("alter table {t}\ndelete\nwhere 1 = 0;\n"),
        Script::Delete => format!("delete\nfrom {t}\nwhere {by};\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o(kind: Kind, name: &str) -> Object {
        Object { kind, schema: "public".into(), table: "sale_order".into(), name: name.into(), arguments: "integer".into() }
    }

    #[test]
    fn statements_follow_the_dialect() {
        let pg = D::Postgres;
        assert_eq!(rename(pg, &o(Kind::Column, "name"), "Label"), "alter table public.sale_order rename column name to \"Label\"");
        assert_eq!(rename(pg, &o(Kind::View, "v"), "w"), "alter view public.v rename to w");
        assert_eq!(rename(D::Mysql, &o(Kind::Table, "a"), "b"), "rename table public.a to public.b");
        assert_eq!(rename(D::SqlServer, &o(Kind::Table, "a"), "b'c"), "exec sp_rename N'public.a', N'b''c'");
        assert_eq!(drop(pg, &o(Kind::Table, "a"), true), "drop table public.a cascade");
        assert_eq!(drop(pg, &o(Kind::Function, "f"), false), "drop function public.f(integer)");
        assert_eq!(drop(pg, &o(Kind::Trigger, "t"), false), "drop trigger t on public.sale_order");
        assert_eq!(drop(D::Mysql, &o(Kind::Index, "i"), true), "drop index i on public.sale_order");
        assert_eq!(truncate(D::Sqlite, "main", "log"), "delete from log");
        assert!(!can_drop(D::Sqlite, Kind::Schema) && !can_rename(D::Mysql, Kind::Index));
    }

    #[test]
    fn templates_use_the_key() {
        let c = |name: &str, primary_key| ColumnInfo { name: name.into(), data_type: "int".into(), nullable: false, default: None, primary_key, comment: None, default_constraint: None };
        let cols = [c("id", true), c("name", false)];
        assert_eq!(script(D::Postgres, Script::Update, "public", "t", &cols), "update public.t\nset name = ?\nwhere id = ?;\n");
        assert_eq!(script(D::Postgres, Script::Insert, "public", "t", &cols), "insert into public.t (id, name)\nvalues (?, ?);\n");
        assert_eq!(script(D::SqlServer, Script::SelectFirst, "dbo", "t", &cols), "select top 10 *\nfrom dbo.t;\n");
    }
}
