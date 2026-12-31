//! Presets follow the Database New menu, independently of the wire protocol.
use super::*;
use ide_db::DbSslMode;

struct Vendor {
    id: &'static str,
    label: &'static str,
    driver: D,
    port: Option<u16>,
    tls: bool,
}
const VENDORS: &[Vendor] = &[
    Vendor { id: "aurora-mysql", label: "Amazon Aurora MySQL", driver: D::Mysql, port: Some(3306), tls: false },
    Vendor { id: "redshift", label: "Amazon Redshift", driver: D::Postgres, port: Some(5439), tls: true },
    Vendor { id: "clickhouse", label: "ClickHouse", driver: D::Clickhouse, port: Some(8123), tls: false },
    Vendor { id: "cockroachdb", label: "CockroachDB", driver: D::Postgres, port: Some(26257), tls: false },
    Vendor { id: "jdbc", label: "Custom JDBC", driver: D::Jdbc, port: None, tls: false },
    Vendor { id: "duckdb", label: "DuckDB", driver: D::Jdbc, port: None, tls: false },
    Vendor { id: "greenplum", label: "Greenplum", driver: D::Postgres, port: Some(5432), tls: false },
    Vendor { id: "mariadb", label: "MariaDB", driver: D::Mysql, port: Some(3306), tls: false },
    Vendor { id: "sqlServer", label: "Microsoft SQL Server", driver: D::SqlServer, port: Some(1433), tls: false },
    Vendor { id: "mysql", label: "MySQL", driver: D::Mysql, port: Some(3306), tls: false },
    Vendor { id: "neon", label: "Neon", driver: D::Postgres, port: Some(5432), tls: true },
    Vendor { id: "oceanbase", label: "OceanBase (MySQL mode)", driver: D::Mysql, port: Some(2881), tls: false },
    Vendor { id: "oracle", label: "Oracle", driver: D::Oracle, port: Some(1521), tls: false },
    Vendor { id: "postgres", label: "PostgreSQL", driver: D::Postgres, port: Some(5432), tls: false },
    Vendor { id: "singlestore", label: "SingleStore", driver: D::Mysql, port: Some(3306), tls: false },
    Vendor { id: "snowflake", label: "Snowflake", driver: D::Snowflake, port: Some(443), tls: false },
    Vendor { id: "sqlite", label: "SQLite", driver: D::Sqlite, port: None, tls: false },
    Vendor { id: "starrocks", label: "StarRocks", driver: D::Mysql, port: Some(9030), tls: false },
    Vendor { id: "supabase", label: "Supabase", driver: D::Postgres, port: Some(5432), tls: true },
    Vendor { id: "tidb", label: "TiDB", driver: D::Mysql, port: Some(4000), tls: false },
    Vendor { id: "timescaledb", label: "TimescaleDB", driver: D::Postgres, port: Some(5432), tls: false },
    Vendor { id: "yugabytedb", label: "YugabyteDB", driver: D::Postgres, port: Some(5433), tls: false },
];
impl Vendor {
    fn matches(&self, s: &DataSource) -> bool {
        (self.driver == s.driver || s.driver == D::Jdbc)
            && (self.id == s.vendor || (s.vendor.is_empty() && self.driver == s.driver && self.builtin()))
    }
    fn builtin(&self) -> bool {
        matches!(
            self.id,
            "postgres" | "mysql" | "sqlServer" | "sqlite" | "oracle" | "clickhouse" | "snowflake" | "jdbc"
        )
    }
    fn preset(&self) -> DataSource {
        let mut s = DataSource {
            id: fresh_id(),
            name: self.label.into(),
            driver: self.driver,
            port: self.port,
            ..Default::default()
        };
        if !self.builtin() {
            s.vendor = self.id.into()
        }
        if self.tls {
            s.ssl = DbSslMode::Require
        }
        match self.id {
            "postgres" => s.database = "postgres".into(),
            "clickhouse" => {
                s.user = "default".into();
                s.database = "default".into();
                s.ssl = DbSslMode::Disable;
            }
            "snowflake" => {
                s.host.clear();
                s.snowflake = Some(Default::default())
            }
            "duckdb" => s.url = "jdbc:duckdb:".into(),
            _ => {}
        }
        s
    }
}
pub(super) fn identity(s: &DataSource) -> (&'static str, Option<u16>) {
    VENDORS.iter().find(|v| v.matches(s)).map(|v| (v.id, v.port)).unwrap_or(("", None))
}
pub(super) fn label(s: &DataSource) -> &'static str {
    VENDORS.iter().find(|v| v.matches(s)).map_or(s.driver.display_name(), |v| v.label)
}
pub(super) fn preset(index: u32) -> Option<DataSource> {
    VENDORS.get(index as usize).map(Vendor::preset)
}
fn action(id: u32) -> Action {
    Action::Panel(Tool::Database, id)
}
pub(super) fn menu(sources: &[DataSource]) -> Vec<MenuItem> {
    let mut recent = vec![];
    for s in sources.iter().rev() {
        if let Some(i) = VENDORS.iter().position(|v| v.matches(s))
            && !recent.contains(&i)
        {
            recent.push(i)
        }
        if recent.len() == 5 {
            break;
        }
    }
    let item = |i: usize| {
        let v = &VENDORS[i];
        MenuItem::new(v.label, action(20 + i as u32)).icon(ic::vendor(v.driver, v.id))
    };
    let mut children = vec![];
    if !recent.is_empty() {
        children.push(MenuItem::new("Recent", Action::None).enabled(false));
        children.extend(recent.iter().copied().map(item));
        children.push(MenuItem::sep());
    }
    children.extend((0..VENDORS.len()).filter(|i| !recent.contains(i)).map(item));
    vec![
        MenuItem::new("Query Console", action(17)).icon(ic::CONSOLE),
        MenuItem::new("Query Workspace", action(4)).icon(ic::CONSOLES),
        MenuItem::sep(),
        MenuItem::sub("Data Source", children).icon(icons::TW_DATABASE),
        MenuItem::new("Data Source from File…", action(8)).icon(icons::FOLDER),
        MenuItem::new("Data Source from URL…", action(9)).icon(icons::DB_LINK),
        MenuItem::new("Import from Clipboard", action(10)).icon(icons::DB_PASTE),
        MenuItem::sep(),
        MenuItem::new("Folder…", action(7)).icon(icons::FOLDER),
    ]
}
fn by_id(id: &str) -> &'static Vendor {
    VENDORS.iter().find(|v| v.id == id).unwrap()
}
pub(super) fn file(p: PathBuf) -> DataSource {
    let duck = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("duckdb"));
    let mut s = by_id(if duck { "duckdb" } else { "sqlite" }).preset();
    s.name = p.file_stem().unwrap_or_default().to_string_lossy().into();
    if duck {
        s.url.push_str(&p.to_string_lossy());
        s.file = Some(ide_core::IpcPath(p))
    } else {
        s.file = Some(ide_core::IpcPath(p))
    }
    s
}
pub(super) fn parse(raw: &str) -> Option<(DataSource, Option<String>)> {
    let raw = raw.trim();
    if raw.starts_with("jdbc:duckdb:") {
        let mut s = by_id("duckdb").preset();
        s.url = raw.into();
        s.url_only = true;
        return Some((s, None));
    }
    let u = source::parse_url(raw).ok()?;
    let d = u.driver?;
    let scheme = raw.strip_prefix("jdbc:").unwrap_or(raw).split(':').next()?;
    let v = VENDORS
        .iter()
        .find(|v| v.driver == d && v.id.eq_ignore_ascii_case(scheme))
        .or_else(|| VENDORS.iter().find(|v| v.driver == d && v.builtin()))?;
    let mut s = v.preset();
    s.url = raw.into();
    s.url_only = true;
    let mut s = s.resolved().ok()?;
    s.url.clear();
    s.url_only = false;
    s.port = s.port.or(v.port);
    s.properties.retain(|p| !p.name.eq_ignore_ascii_case("password"));
    Some((s, u.password))
}
pub(super) fn import(a: &mut App, raw: String) {
    if let Some((s, pw)) = parse(&raw) {
        let mut e = Editor::new(a, s, 2);
        if let Some(p) = pw {
            e.fields[4].set(p)
        }
        a.open_dialog(Box::new(e))
    } else {
        a.notice(
            "No data source found",
            "Enter a database URL such as postgresql://user@host:5432/db or jdbc:sqlite:/path/app.db.",
            0,
            vec![],
        )
    }
}

#[test]
fn new_menu_routes_all_presets() {
    let items = menu(&[]);
    assert_eq!(items.len(), 9);
    assert_eq!(items[3].children.len(), 22);
    for (i, it) in items[3].children.iter().enumerate() {
        assert_eq!(it.action, action(20 + i as u32));
        assert!(it.icon.is_some());
        let s = preset(i as u32).unwrap();
        assert_eq!(it.label, label(&s));
    }
    let s = by_id("neon").preset();
    assert_eq!(s.ssl, DbSslMode::Require);
    let m = menu(&[s.clone(), s]);
    assert_eq!(m[3].children[1].label, "Neon");
    assert_eq!(m[3].children.len(), 24);
}
#[test]
fn import_url_and_files() {
    let (s, p) = parse("postgresql://dev:sample@host:5433/db?sslmode=require").unwrap();
    assert_eq!(s.host, "host");
    assert_eq!(s.port, Some(5433));
    assert_eq!(s.ssl, DbSslMode::Require);
    assert_eq!(p.as_deref(), Some("sample"));
    assert!(s.url.is_empty());
    assert!(parse("ordinary text").is_none());
    assert_eq!(file("test.DUCKDB".into()).url, "jdbc:duckdb:test.DUCKDB");
    assert_eq!(file("test.db".into()).driver, D::Sqlite);
}

pub(super) fn choices() -> Vec<MenuItem> {
    VENDORS
        .iter()
        .enumerate()
        .map(|(i, v)| MenuItem::new(v.label, Action::Dialog(500 + i as u32)).icon(ic::vendor(v.driver, v.id)))
        .collect()
}
