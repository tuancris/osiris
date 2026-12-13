//! Pure text logic of the Database tool windows: the statement(s) to run for
//! a caret or selection, identifier quoting, the URL preview of the data
//! source dialog, and copying result cells as TSV / CSV / INSERT statements.

use ide_db::DbDriver;
use ide_db::split::{statement_at, statements_in};

/// A data source type of New ▸ Data Source (OpenIDEA's `vendors.ts`, built-in drivers only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vendor {
    /// OpenIDEA's vendor id; stored in `DataSource.vendor` unless it is the driver's own.
    pub id: &'static str,
    pub label: &'static str,
    pub driver: DbDriver,
    pub port: Option<u16>,
    /// JDBC URL scheme shown in the URL field.
    pub scheme: &'static str,
    /// Managed services that only accept encrypted connections.
    pub ssl_required: bool,
}

const fn v(id: &'static str, label: &'static str, driver: DbDriver, port: Option<u16>, scheme: &'static str, ssl_required: bool) -> Vendor {
    Vendor { id, label, driver, port, scheme, ssl_required }
}

/// A–Z, as New ▸ Data Source lists them. Custom JDBC, DuckDB and Snowflake need
/// JDBC driver profiles / key pairs and are not offered here.
pub const VENDORS: [Vendor; 18] = [
    v("aurora-mysql", "Amazon Aurora MySQL", DbDriver::Mysql, Some(3306), "mysql", false),
    v("redshift", "Amazon Redshift", DbDriver::Postgres, Some(5439), "redshift", true),
    v("clickhouse", "ClickHouse", DbDriver::Clickhouse, Some(8123), "clickhouse", false),
    v("cockroachdb", "CockroachDB", DbDriver::Postgres, Some(26257), "postgresql", false),
    v("greenplum", "Greenplum", DbDriver::Postgres, Some(5432), "postgresql", false),
    v("mariadb", "MariaDB", DbDriver::Mysql, Some(3306), "mariadb", false),
    v("sqlServer", "Microsoft SQL Server", DbDriver::SqlServer, Some(1433), "sqlserver", false),
    v("mysql", "MySQL", DbDriver::Mysql, Some(3306), "mysql", false),
    v("neon", "Neon", DbDriver::Postgres, Some(5432), "postgresql", true),
    v("oceanbase", "OceanBase (MySQL mode)", DbDriver::Mysql, Some(2881), "oceanbase", false),
    v("oracle", "Oracle", DbDriver::Oracle, Some(1521), "oracle", false),
    v("postgres", "PostgreSQL", DbDriver::Postgres, Some(5432), "postgresql", false),
    v("singlestore", "SingleStore", DbDriver::Mysql, Some(3306), "singlestore", false),
    v("sqlite", "SQLite", DbDriver::Sqlite, None, "sqlite", false),
    v("starrocks", "StarRocks", DbDriver::Mysql, Some(9030), "starrocks", false),
    v("supabase", "Supabase", DbDriver::Postgres, Some(5432), "postgresql", true),
    v("tidb", "TiDB", DbDriver::Mysql, Some(4000), "mysql", false),
    v("timescaledb", "TimescaleDB", DbDriver::Postgres, Some(5432), "postgresql", false),
];

/// The driver's own vendor id (`DataSource.vendor` stays empty for it).
pub fn driver_vendor_id(d: DbDriver) -> &'static str {
    match d {
        DbDriver::Sqlite => "sqlite",
        DbDriver::Postgres => "postgres",
        DbDriver::Mysql => "mysql",
        DbDriver::SqlServer => "sqlServer",
        DbDriver::Clickhouse => "clickhouse",
        DbDriver::Oracle => "oracle",
        DbDriver::Snowflake => "snowflake",
        DbDriver::Jdbc => "jdbc",
    }
}

/// The vendor of a stored data source (its `vendor` id, else the driver's own).
pub fn vendor_of(driver: DbDriver, vendor: &str) -> usize {
    VENDORS
        .iter()
        .position(|v| !vendor.is_empty() && v.id == vendor && v.driver == driver)
        .or_else(|| VENDORS.iter().position(|v| v.id == driver_vendor_id(driver)))
        .unwrap_or(11)
}

/// What `DataSource.vendor` stores for vendor `v`.
pub fn stored_vendor(v: &Vendor) -> String {
    if v.id == driver_vendor_id(v.driver) { String::new() } else { v.id.to_string() }
}

/// UTF-16 offset of char index `ch` in `text`.
pub fn utf16_of_char(text: &str, ch: usize) -> u32 {
    text.chars().take(ch).map(|c| c.len_utf16() as u32).sum()
}

/// The statements to run for a caret (char index) or a selection (`sel` = char range):
/// the selection's statements, else the one under (or right before) the caret.
pub fn statements_to_run(text: &str, caret: usize, sel: Option<(usize, usize)>, driver: DbDriver) -> Vec<String> {
    match sel.filter(|(a, b)| a != b) {
        Some((a, b)) => statements_in(text, utf16_of_char(text, a), utf16_of_char(text, b), driver).into_iter().map(|s| s.text).filter(|s| !s.trim().is_empty()).collect(),
        None => statement_at(text, utf16_of_char(text, caret), driver).map(|s| s.text).into_iter().collect(),
    }
}

/// Whether an identifier can be written without quotes.
fn plain_ident(name: &str, driver: DbDriver) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else { return false };
    // PostgreSQL folds unquoted names to lower case; a name with capitals needs quotes.
    let ok = |c: char| c == '_' || c.is_ascii_digit() || if driver == DbDriver::Postgres { c.is_ascii_lowercase() } else { c.is_ascii_alphabetic() };
    (first == '_' || first.is_ascii_alphabetic()) && ok(first) && chars.all(ok) && !RESERVED.contains(&name.to_ascii_lowercase().as_str())
}

const RESERVED: &[&str] = &[
    "all", "and", "as", "by", "case", "check", "column", "constraint", "create", "default", "delete", "desc", "distinct", "drop", "else", "end", "from", "group", "having", "in", "index", "insert", "into", "is", "join", "key", "limit", "not", "null", "on", "or", "order", "primary", "references", "select", "table", "then", "to", "union", "unique", "update", "user", "using", "values", "when", "where", "with",
];

/// `name` quoted for `driver` when it needs quotes.
pub fn quote_ident(name: &str, driver: DbDriver) -> String {
    if plain_ident(name, driver) {
        return name.to_string();
    }
    match driver {
        DbDriver::Mysql | DbDriver::Clickhouse => format!("`{}`", name.replace('`', "``")),
        DbDriver::SqlServer => format!("[{}]", name.replace(']', "]]")),
        _ => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

/// `schema.table`, without the schema where it adds nothing (SQLite's `main`).
pub fn qualified(schema: &str, table: &str, driver: DbDriver) -> String {
    if schema.is_empty() || (driver == DbDriver::Sqlite && schema == "main") {
        quote_ident(table, driver)
    } else {
        format!("{}.{}", quote_ident(schema, driver), quote_ident(table, driver))
    }
}

/// `SELECT * FROM t` limited to `n` rows in the driver's dialect.
pub fn select_top(schema: &str, table: &str, driver: DbDriver, n: usize) -> String {
    let t = qualified(schema, table, driver);
    match driver {
        DbDriver::SqlServer => format!("SELECT TOP {n} * FROM {t}"),
        DbDriver::Oracle => format!("SELECT * FROM {t} FETCH FIRST {n} ROWS ONLY"),
        _ => format!("SELECT * FROM {t} LIMIT {n}"),
    }
}

/// The URL the data source dialog shows (OpenIDEA's `sourceUrl`).
pub fn url_preview(v: &Vendor, host: &str, port: &str, database: &str, file: &str) -> String {
    let host = if host.trim().is_empty() { "localhost".to_string() } else { host.trim().to_string() };
    let host = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host };
    let port = if port.trim().is_empty() { v.port.map(|p| p.to_string()).unwrap_or_default() } else { port.trim().to_string() };
    let db = database.trim();
    let db = if db.is_empty() { String::new() } else { format!("/{}", percent(db)) };
    match v.driver {
        DbDriver::Sqlite => format!("jdbc:sqlite:{}", file.trim()),
        DbDriver::Clickhouse => format!("http://{host}:{}{db}", if port.is_empty() { "8123" } else { &port }),
        _ if port.is_empty() => format!("jdbc:{}://{host}{db}", v.scheme),
        _ => format!("jdbc:{}://{host}:{port}{db}", v.scheme),
    }
}

fn percent(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// One TSV field: quoted when it holds a tab, line break or quote.
fn tsv_field(v: &Option<String>) -> String {
    match v {
        None => String::new(),
        Some(s) if s.contains(['\t', '\n', '\r', '"']) => format!("\"{}\"", s.replace('"', "\"\"")),
        Some(s) => s.clone(),
    }
}

fn csv_field(v: &Option<String>) -> String {
    match v {
        None => String::new(),
        Some(s) if s.contains([',', '\n', '\r', '"']) || s.starts_with(' ') || s.ends_with(' ') => format!("\"{}\"", s.replace('"', "\"\"")),
        Some(s) => s.clone(),
    }
}

pub fn tsv_row(cells: &[Option<String>]) -> String {
    cells.iter().map(tsv_field).collect::<Vec<_>>().join("\t")
}

/// Rows as TSV with an optional header line.
pub fn tsv(headers: Option<&[String]>, rows: &[&[Option<String>]]) -> String {
    let mut out: Vec<String> = Vec::with_capacity(rows.len() + 1);
    if let Some(h) = headers {
        out.push(h.iter().map(|s| tsv_field(&Some(s.clone()))).collect::<Vec<_>>().join("\t"));
    }
    out.extend(rows.iter().map(|r| tsv_row(r)));
    out.join("\n")
}

/// Rows as CSV (RFC 4180) with a header line.
pub fn csv(headers: &[String], rows: &[&[Option<String>]]) -> String {
    let mut out = String::new();
    out.push_str(&headers.iter().map(|s| csv_field(&Some(s.clone()))).collect::<Vec<_>>().join(","));
    for r in rows {
        out.push_str("\r\n");
        out.push_str(&r.iter().map(csv_field).collect::<Vec<_>>().join(","));
    }
    out
}

fn numeric_type(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    ["int", "numeric", "decimal", "float", "double", "real", "serial", "number", "money"].iter().any(|k| t.contains(k)) && !t.contains("interval") && !t.contains("point")
}

/// A SQL literal for a cell of a column of type `type_name`.
pub fn sql_literal(v: &Option<String>, type_name: &str) -> String {
    match v {
        None => "NULL".into(),
        Some(s) if numeric_type(type_name) && !s.is_empty() && s.parse::<f64>().is_ok() => s.clone(),
        Some(s) => format!("'{}'", s.replace('\'', "''")),
    }
}

/// `INSERT INTO table (cols) VALUES (...);` for each row.
pub fn insert_statements(table: &str, columns: &[(String, String)], rows: &[&[Option<String>]], driver: DbDriver) -> String {
    let cols = columns.iter().map(|(n, _)| quote_ident(n, driver)).collect::<Vec<_>>().join(", ");
    let table = if table.is_empty() { "my_table".to_string() } else { table.to_string() };
    rows.iter()
        .map(|r| {
            let vals = r.iter().zip(columns).map(|(v, (_, t))| sql_literal(v, t)).collect::<Vec<_>>().join(", ");
            format!("INSERT INTO {table} ({cols}) VALUES ({vals});")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A file-name-safe form of a data source id or database name.
pub fn safe_name(s: &str) -> String {
    s.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' }).collect()
}

/// `"12 ms"` / `"1.2 s"`.
pub fn duration(ms: f64) -> String {
    if ms < 1000.0 { format!("{} ms", ms.round() as u64) } else { format!("{:.1} s", ms / 1000.0) }
}

/// `"1 row"` / `"500 rows"`.
pub fn rows_label(n: usize) -> String {
    if n == 1 { "1 row".into() } else { format!("{n} rows") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statement_under_caret() {
        let text = "select 1;\nselect 'a;b' -- x;\n;\nselect 3";
        // Caret inside the second statement (in its string literal).
        let caret = text.find("a;b").unwrap() + 1;
        assert_eq!(statements_to_run(text, caret, None, DbDriver::Postgres), vec!["select 'a;b' -- x;".to_string()]);
        // Caret at the very start.
        assert_eq!(statements_to_run(text, 0, None, DbDriver::Postgres), vec!["select 1".to_string()]);
        // Caret at the end: the last statement.
        assert_eq!(statements_to_run(text, text.chars().count(), None, DbDriver::Postgres), vec!["select 3".to_string()]);
    }

    #[test]
    fn statement_after_semicolon_is_previous() {
        let text = "select 1;   \n\n\nselect 2;";
        assert_eq!(statements_to_run(text, 9, None, DbDriver::Sqlite), vec!["select 1".to_string()]);
    }

    #[test]
    fn selection_splits() {
        let text = "select 1; select 2; select 3";
        let a = text.find("select 2").unwrap();
        let sel = Some((a, text.chars().count()));
        assert_eq!(statements_to_run(text, 0, sel, DbDriver::Mysql), vec!["select 2".to_string(), "select 3".to_string()]);
    }

    #[test]
    fn non_ascii_offsets() {
        let text = "select 'é😀';\nselect 2";
        let caret = text.chars().count();
        assert_eq!(statements_to_run(text, caret, None, DbDriver::Postgres), vec!["select 2".to_string()]);
        assert_eq!(statements_to_run(text, 3, None, DbDriver::Postgres), vec!["select 'é😀'".to_string()]);
    }

    #[test]
    fn quoting() {
        assert_eq!(quote_ident("res_partner", DbDriver::Postgres), "res_partner");
        assert_eq!(quote_ident("Res", DbDriver::Postgres), "\"Res\"");
        assert_eq!(quote_ident("Res", DbDriver::Mysql), "Res");
        assert_eq!(quote_ident("my col", DbDriver::Mysql), "`my col`");
        assert_eq!(quote_ident("user", DbDriver::SqlServer), "[user]");
        assert_eq!(qualified("main", "t", DbDriver::Sqlite), "t");
        assert_eq!(qualified("public", "res_users", DbDriver::Postgres), "public.res_users");
        assert_eq!(select_top("dbo", "T", DbDriver::SqlServer, 500), "SELECT TOP 500 * FROM dbo.T");
        assert_eq!(select_top("public", "a", DbDriver::Postgres, 10), "SELECT * FROM public.a LIMIT 10");
    }

    #[test]
    fn copy_formats() {
        let r1 = vec![Some("a".to_string()), None, Some("x\ty".to_string())];
        let r2 = vec![Some("1,2".to_string()), Some("q\"".to_string()), Some(String::new())];
        assert_eq!(tsv_row(&r1), "a\t\t\"x\ty\"");
        let h = vec!["c1".to_string(), "c2".to_string(), "c3".to_string()];
        assert_eq!(tsv(Some(&h), &[&r1]), "c1\tc2\tc3\na\t\t\"x\ty\"");
        assert_eq!(csv(&h, &[&r2]), "c1,c2,c3\r\n\"1,2\",\"q\"\"\",");
        let cols = vec![("id".to_string(), "int4".to_string()), ("name".to_string(), "varchar".to_string())];
        let row = vec![Some("7".to_string()), Some("O'Neil".to_string())];
        let nul = vec![None, Some("x".to_string())];
        assert_eq!(insert_statements("public.t", &cols, &[&row, &nul], DbDriver::Postgres), "INSERT INTO public.t (id, name) VALUES (7, 'O''Neil');\nINSERT INTO public.t (id, name) VALUES (NULL, 'x');");
    }

    #[test]
    fn urls() {
        let pg = &VENDORS[vendor_of(DbDriver::Postgres, "")];
        assert_eq!(pg.label, "PostgreSQL");
        assert_eq!(url_preview(pg, "", "5432", "odoo", ""), "jdbc:postgresql://localhost:5432/odoo");
        assert_eq!(url_preview(pg, "h", "", "my db", ""), "jdbc:postgresql://h:5432/my%20db");
        let ms = &VENDORS[vendor_of(DbDriver::SqlServer, "")];
        assert_eq!(url_preview(ms, "srv", "1433", "db", ""), "jdbc:sqlserver://srv:1433/db");
        let lite = &VENDORS[vendor_of(DbDriver::Sqlite, "")];
        assert_eq!(url_preview(lite, "", "", "", "C:\\a.db"), "jdbc:sqlite:C:\\a.db");
        assert_eq!(VENDORS[vendor_of(DbDriver::Mysql, "mariadb")].label, "MariaDB");
        assert_eq!(VENDORS[vendor_of(DbDriver::Mysql, "")].label, "MySQL");
        assert_eq!(stored_vendor(&VENDORS[vendor_of(DbDriver::Mysql, "")]), "");
        assert_eq!(stored_vendor(&VENDORS[vendor_of(DbDriver::Mysql, "mariadb")]), "mariadb");
    }

    #[test]
    fn labels() {
        assert_eq!(duration(12.4), "12 ms");
        assert_eq!(duration(1500.0), "1.5 s");
        assert_eq!(rows_label(1), "1 row");
        assert_eq!(safe_name("a:b/c"), "a_b_c");
    }
}
