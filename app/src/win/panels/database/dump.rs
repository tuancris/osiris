//! What the export and restore dialogs decide without a window: names, files, which tool reads a
//! dump, and whether its version fits the server.

use ide_db::tools::{DbDumpFormat as Format, DbDumpKind as Kind, DbTool, ToolInstall};
use std::path::{Path, PathBuf};

pub const FORMATS: [(Format, &str, &str); 4] =
    [(Format::Plain, "Plain SQL", ".sql"), (Format::Custom, "Custom archive", ".dump"), (Format::Directory, "Directory", ""), (Format::Tar, "Tar archive", ".tar")];

/// `a, b c` is three names; a double-quoted part keeps its spaces and commas: `public."Order Items"`.
pub fn name_list(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut now = String::new();
    let mut quoted = false;
    for c in text.chars() {
        if c == '"' {
            quoted = !quoted;
        }
        if !quoted && (c == ',' || c.is_whitespace()) {
            if !now.is_empty() {
                out.push(std::mem::take(&mut now));
            }
        } else {
            now.push(c);
        }
    }
    if !now.is_empty() {
        out.push(now);
    }
    out
}

/// The typed list with `name` added, or taken out when it is there.
pub fn toggle_name(text: &str, name: &str) -> String {
    let mut names = name_list(text);
    match names.iter().position(|n| n == name) {
        Some(i) => drop(names.remove(i)),
        None => names.push(name.to_owned()),
    }
    names.join(", ")
}

/// A name as a `pg_dump` pattern: quoted unless it is a lower-case identifier.
pub fn pattern_name(name: &str) -> String {
    let plain = name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_') && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '$'));
    if plain { name.to_owned() } else { format!("\"{}\"", name.replace('"', "\"\"")) }
}

/// A typed `pg_dump` name back to the name itself: `"My Schema"` is `My Schema`, `Public` is `public`.
pub fn unquote_name(pattern: &str) -> String {
    match pattern.strip_prefix('"').and_then(|p| p.strip_suffix('"')) {
        Some(p) => p.replace("\"\"", "\""),
        None => pattern.to_lowercase(),
    }
}

/// `psql` for plain SQL and `pg_restore` for archives: by the header when it is known, else by the name.
pub fn restore_tool(path: &str, kind: Option<Kind>) -> DbTool {
    match kind {
        Some(Kind::PostgresArchive) => DbTool::PgRestore,
        Some(Kind::PostgresSql) => DbTool::Psql,
        _ if path.trim().to_lowercase().ends_with(".sql") => DbTool::Psql,
        _ => DbTool::PgRestore,
    }
}

/// Why `tool` cannot restore a dump of `kind`.
pub fn mismatch(tool: DbTool, kind: Option<Kind>) -> Option<&'static str> {
    match (tool, kind?) {
        (_, Kind::Unknown) | (DbTool::Mysql, Kind::MysqlSql) => None,
        (DbTool::Mysql, _) => Some("This is a PostgreSQL dump: restore it into a PostgreSQL data source."),
        (_, Kind::MysqlSql) => Some("This is a MySQL dump: restore it into a MySQL data source."),
        (DbTool::Psql, Kind::PostgresArchive) => Some("This is a pg_dump archive: restore it with pg_restore."),
        (DbTool::PgRestore, Kind::PostgresSql) => Some("This is a plain SQL dump: restore it with psql."),
        _ => None,
    }
}

/// Why a restore cannot run in `database`. Without a name MySQL uses the databases the dump
/// names, which works only when it creates them.
pub fn target_problem(database: &str, existing: Option<&[String]>, mysql: bool, creates: bool) -> Option<String> {
    let name = database.trim();
    if name.is_empty() {
        return (mysql && !creates).then(|| "This dump does not create its database. Choose the database to restore into.".into());
    }
    existing.is_some_and(|v| !v.iter().any(|n| n == name)).then(|| format!("Database {name} does not exist."))
}

/// `2026-03-07_09-05-02`, local time.
pub fn timestamp() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02}_{:02}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// Fills `{data_source}`, `{database}` and `{timestamp}` of an output path.
pub fn output_path(pattern: &str, source: &str, database: &str, timestamp: &str) -> String {
    let safe = |s: &str| {
        let mut out = String::new();
        for c in s.chars() {
            if c.is_whitespace() || "\\/:*?\"<>|".contains(c) {
                if !out.ends_with('_') {
                    out.push('_');
                }
            } else {
                out.push(c);
            }
        }
        out
    };
    pattern.trim().replace("{data_source}", &safe(source)).replace("{database}", &safe(database)).replace("{timestamp}", timestamp)
}

/// The path with the format's extension in place of the former one.
pub fn with_extension(path: &str, format: Format) -> String {
    let lower = path.to_lowercase();
    let cut = [".sql", ".dump", ".backup", ".tar"].iter().find(|e| lower.ends_with(**e)).map_or(path.len(), |e| path.len() - e.len());
    let extension = FORMATS.iter().find(|f| f.0 == format).map_or("", |f| f.2);
    format!("{}{extension}", path.get(..cut).unwrap_or(path))
}

/// `pg_dump (PostgreSQL) 17.2` is 17.
pub fn major_of(version: &str) -> Option<u32> {
    let rest = &version[version.find(|c: char| c.is_ascii_digit())?..];
    rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// The hint under an executable, and whether it is a warning. `pg_dump` refuses a server newer than
/// itself, and what a newer copy writes may not load into an older server.
pub fn version_hint(tool: DbTool, version: &str, server: Option<u32>) -> (String, bool) {
    if let (Some(own), Some(server)) = (major_of(version), server)
        && matches!(tool, DbTool::PgDump | DbTool::PgRestore)
    {
        if own < server && tool == DbTool::PgDump {
            return (format!("{version}: older than the server (PostgreSQL {server}), which pg_dump refuses. Choose version {server} or newer."), true);
        }
        if own > server {
            return (format!("{version}: newer than the server (PostgreSQL {server}). What it writes may not load into PostgreSQL {server}."), true);
        }
    }
    (version.to_owned(), false)
}

/// The copy to preselect: the server's major version, else the one used last, else the newest.
pub fn pick_install(installs: &[ToolInstall], server: Option<u32>, last: Option<String>) -> String {
    let matching = installs.iter().find(|i| server.is_some() && major_of(&i.version) == server);
    matching.map(|i| i.path.clone()).or(last.filter(|l| Path::new(l).is_file())).or_else(|| installs.first().map(|i| i.path.clone())).unwrap_or_default()
}

/// `< 1 s`, `4 s`, `12 min 4 s`, `2 h 5 min`.
pub fn elapsed(d: std::time::Duration) -> String {
    let s = d.as_secs();
    match (s / 3600, s / 60 % 60, s % 60) {
        (0, 0, 0) => "< 1 s".into(),
        (0, 0, s) => format!("{s} s"),
        (0, m, s) => format!("{m} min {s} s"),
        (h, m, _) => format!("{h} h {m} min"),
    }
}

/// A path as its last part, anything else as it is.
pub fn short(text: &str) -> String {
    if !text.contains(['\\', '/']) {
        return text.to_owned();
    }
    PathBuf::from(text).file_name().map_or_else(|| text.to_owned(), |n| n.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_typed_as_a_list() {
        assert_eq!(name_list(" public, audit  x "), ["public", "audit", "x"]);
        assert_eq!(name_list("public.\"Order Items\",\"a,b\""), ["public.\"Order Items\"", "\"a,b\""]);
        assert_eq!(name_list(""), Vec::<String>::new());
        assert_eq!(toggle_name("a, b", "c"), "a, b, c");
        assert_eq!(toggle_name("a, b, c", "b"), "a, c");
        assert_eq!((pattern_name("sale_order"), pattern_name("Khách \"x\"")), ("sale_order".into(), "\"Khách \"\"x\"\"\"".into()));
        assert_eq!((unquote_name("\"My \"\"S\"\"\""), unquote_name("Public")), ("My \"S\"".into(), "public".into()));
    }

    #[test]
    fn a_dump_picks_its_tool() {
        assert_eq!(restore_tool("a.SQL", None), DbTool::Psql);
        assert_eq!(restore_tool("a.dump", None), DbTool::PgRestore);
        assert_eq!(restore_tool("a.sql", Some(Kind::PostgresArchive)), DbTool::PgRestore);
        assert_eq!(restore_tool("folder", Some(Kind::PostgresSql)), DbTool::Psql);
        assert!(mismatch(DbTool::Mysql, Some(Kind::PostgresSql)).unwrap().contains("PostgreSQL dump"));
        assert!(mismatch(DbTool::Psql, Some(Kind::MysqlSql)).unwrap().contains("MySQL dump"));
        assert!(mismatch(DbTool::Psql, Some(Kind::PostgresArchive)).unwrap().contains("pg_restore"));
        assert!(mismatch(DbTool::PgRestore, Some(Kind::PostgresSql)).unwrap().contains("psql"));
        assert_eq!(mismatch(DbTool::PgRestore, Some(Kind::Unknown)).or(mismatch(DbTool::Mysql, None)), None);
    }

    #[test]
    fn a_restore_needs_its_database() {
        let v = ["shop".to_owned()];
        assert_eq!(target_problem("shop", Some(&v), false, false), None);
        assert_eq!(target_problem("shop2", Some(&v), false, false).unwrap(), "Database shop2 does not exist.");
        assert_eq!(target_problem("shop2", None, false, false), None);
        assert!(target_problem("", Some(&v), true, false).is_some());
        assert_eq!(target_problem("", Some(&v), true, true).or(target_problem("", Some(&v), false, false)), None);
    }

    #[test]
    fn output_files_follow_the_pattern_and_format() {
        assert_eq!(output_path("C:\\d\\{data_source}-{database}-{timestamp}.sql", "My: shop", "sữa", "T"), "C:\\d\\My_shop-sữa-T.sql");
        assert_eq!(with_extension("C:\\a.b\\x.sql", Format::Custom), "C:\\a.b\\x.dump");
        assert_eq!(with_extension("x.TAR", Format::Directory), "x");
        assert_eq!(with_extension("x", Format::Plain), "x.sql");
        assert_eq!(timestamp().len(), 19);
    }

    #[test]
    fn versions_are_compared_with_the_server() {
        let v = |n: u32| format!("pg_dump (PostgreSQL) {n}.2");
        assert_eq!(major_of(&v(17)), Some(17));
        assert!(!version_hint(DbTool::PgDump, &v(16), Some(16)).1);
        assert!(version_hint(DbTool::PgDump, &v(15), Some(16)).0.contains("refuses"));
        assert!(!version_hint(DbTool::PgRestore, &v(15), Some(16)).1);
        assert!(version_hint(DbTool::PgRestore, &v(17), Some(16)).1);
        assert!(!version_hint(DbTool::Psql, &v(17), Some(16)).1);
        let i = |n| ToolInstall { path: format!("p{n}"), version: v(n) };
        assert_eq!(pick_install(&[i(17), i(16)], Some(16), None), "p16");
        assert_eq!(pick_install(&[i(17), i(16)], Some(12), Some("gone".into())), "p17");
        assert_eq!(pick_install(&[], None, None), "");
    }

    #[test]
    fn times_and_paths_are_short() {
        let t = |s| elapsed(std::time::Duration::from_secs(s));
        assert_eq!([t(0), t(4), t(724), t(7500)], ["< 1 s", "4 s", "12 min 4 s", "2 h 5 min"]);
        assert_eq!((short("shop"), short("/a/b c.sql")), ("shop".into(), "b c.sql".into()));
    }
}
