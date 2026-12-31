//! Database icons (IDEA's DataGrip set), kept here to stay out of `icons.rs`.

use crate::icons::Icon;
use ide_db::DbDriver;

macro_rules! icon {
    ($p:literal) => {
        Icon {
            light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/database/", $p, ".svg")),
            dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/database/", $p, "_dark.svg"))),
        }
    };
    ($p:literal, light_only) => {
        Icon {
            light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/database/", $p, ".svg")),
            dark: None,
        }
    };
}

pub const POSTGRES: Icon = icon!("postgres");
pub const MYSQL: Icon = icon!("mysql");
pub const MARIADB: Icon = icon!("mariadb", light_only);
pub const SQLITE: Icon = icon!("sqlite");
pub const SQLSERVER: Icon = icon!("sqlserver");
pub const CLICKHOUSE: Icon = icon!("clickhouse", light_only);
pub const ORACLE: Icon = icon!("oracle", light_only);
pub const COCKROACH: Icon = icon!("cockroach", light_only);
pub const REDSHIFT: Icon = icon!("redshift", light_only);
pub const DATABASE: Icon = icon!("database");
pub const SCHEMA: Icon = icon!("schema", light_only);
pub const TABLE: Icon = icon!("table", light_only);
pub const VIEW: Icon = icon!("view", light_only);
pub const MATVIEW: Icon = icon!("matview", light_only);
pub const COLUMN: Icon = icon!("column", light_only);
pub const COLUMNS: Icon = icon!("columns", light_only);
pub const PLAN: Icon = icon!("plan", light_only);
pub const COMMIT: Icon = Icon {
    light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/vcs/commit.svg")),
    dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/vcs/commit_dark.svg"))),
};
pub const ROLLBACK: Icon = Icon {
    light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/vcs/revert.svg")),
    dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/vcs/revert_dark.svg"))),
};
pub const COLUMN_KEY: Icon = icon!("columnKey");
pub const COLUMN_FK: Icon = icon!("columnForeignKey");
pub const KEY: Icon = icon!("key");
pub const FOREIGN_KEY: Icon = icon!("foreignKey");
pub const INDEX: Icon = icon!("index", light_only);
pub const FOLDER: Icon = icon!("folder");
pub const CONSOLE: Icon = icon!("console", light_only);
pub const DISCONNECT: Icon = icon!("disconnect");
pub const PROPERTIES: Icon = icon!("dataSourceProperties");
pub const ADD_DROPDOWN: Icon = icon!("addDropdown", light_only);
pub const ROUTINE: Icon = icon!("routine", light_only);
pub const SEQUENCE: Icon = icon!("sequence", light_only);
pub const TRIGGER: Icon = icon!("trigger", light_only);
pub const CHECK: Icon = icon!("check", light_only);
pub const AURORA: Icon = icon!("aurora", light_only);
pub const GREENPLUM: Icon = icon!("greenplum", light_only);
pub const NEON: Icon = icon!("neon", light_only);
pub const OCEANBASE: Icon = icon!("oceanbase", light_only);
pub const SINGLESTORE: Icon = icon!("singlestore", light_only);
pub const SUPABASE: Icon = icon!("supabase", light_only);
pub const TIDB: Icon = icon!("tidb", light_only);
pub const TIMESCALE: Icon = icon!("timescale", light_only);

/// The data source icon of a driver / vendor.
pub fn vendor(driver: DbDriver, vendor: &str) -> Icon {
    match (driver, vendor) {
        (DbDriver::Jdbc, "jdbc" | "") => crate::icons::TW_DATABASE,
        (_, "duckdb") => icon!("duckdb"),
        (_, "yugabytedb") => icon!("yugabyte", light_only),
        (DbDriver::Snowflake, _) => icon!("snowflake", light_only),
        (_, "mariadb") => MARIADB,
        (_, "cockroachdb") => COCKROACH,
        (_, "redshift") => REDSHIFT,
        (_, "aurora-mysql") => AURORA,
        (_, "greenplum") => GREENPLUM,
        (_, "neon") => NEON,
        (_, "oceanbase") => OCEANBASE,
        (_, "singlestore") => SINGLESTORE,
        (_, "supabase") => SUPABASE,
        (_, "tidb") => TIDB,
        (_, "timescaledb") => TIMESCALE,
        (DbDriver::Postgres, _) => POSTGRES,
        (DbDriver::Mysql, _) => MYSQL,
        (DbDriver::Sqlite, _) => SQLITE,
        (DbDriver::SqlServer, _) => SQLSERVER,
        (DbDriver::Clickhouse, _) => CLICKHOUSE,
        (DbDriver::Oracle, _) => ORACLE,
        _ => DATABASE,
    }
}

const fn general(light: &'static [u8]) -> Icon {
    Icon { light, dark: None }
}
pub const ZOOM_IN: Icon = general(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/general/zoomIn.svg")));
pub const ZOOM_OUT: Icon = general(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/general/zoomOut.svg")));
pub const ACTUAL: Icon = general(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/general/actualZoom.svg")));
pub const FIT: Icon = Icon {
    light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/image/fitContent.svg")),
    dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/image/fitContent_dark.svg"))),
};
pub const CONSOLES: Icon = icon!("consoles", light_only);
pub const SORT: Icon = icon!("sort", light_only);
pub const EXPORT: Icon =
    Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/general/export.svg")), dark: None };
pub const UNDO: Icon = Icon {
    light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/general/undo.svg")),
    dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/general/undo_dark.svg"))),
};
pub const IMPORT: Icon =
    Icon { light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/osiris/general/download.svg")), dark: None };
pub const SWAP: Icon = Icon {
    light: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/actions/swapPanels.svg")),
    dark: Some(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/expui/actions/swapPanels_dark.svg"))),
};
