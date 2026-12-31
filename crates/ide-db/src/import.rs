//! Bulk insert of rows read from a file: batches arrive through a bounded channel, so a file of any
//! size needs little memory, and all of them run in one transaction. PostgreSQL takes them with
//! `COPY`, the others with multi-row `INSERT`s. A failure names the line and the column.

use crate::conn::{Held, Pool, db_err};
use crate::source::DbDriver;
use crate::sql::{binary_column, qualified, quote_ident, quote_literal};
use crate::{DbManager, sql};
use ide_core::error::ErrorKind;
use ide_core::{CancellationToken, IdeError, IdeResult};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::mpsc::Receiver;

/// Rows of one `INSERT` statement.
const INSERT_ROWS: usize = 500;

/// Some rows of the file, one value per imported column. An empty batch is the end of the file.
#[derive(Debug, Default)]
pub struct ImportBatch {
    /// The line each row starts at.
    pub lines: Vec<u64>,
    pub rows: Vec<Vec<Option<String>>>,
}

/// Why nothing was imported.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportError {
    /// The first and last line the error can come from; the same when it is known.
    pub lines: Option<(u64, u64)>,
    pub column: Option<String>,
    pub message: String,
    pub cancelled: bool,
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.lines {
            Some((a, b)) if a == b => write!(f, "Line {a}")?,
            Some((a, b)) => write!(f, "Lines {a} to {b}")?,
            None => {}
        }
        if let Some(c) = &self.column {
            write!(f, "{}column {c}", if self.lines.is_some() { ", " } else { "" })?;
        }
        write!(f, "{}{}", if self.lines.is_some() || self.column.is_some() { ": " } else { "" }, self.message)
    }
}

impl From<IdeError> for ImportError {
    fn from(e: IdeError) -> Self {
        Self { cancelled: e.kind == ErrorKind::Cancelled, message: e.message, ..Self::default() }
    }
}

struct Target {
    driver: DbDriver,
    table: String,
    name: String,
    columns: Vec<String>,
    binary: Vec<String>,
}

impl Target {
    fn list(&self) -> String {
        self.columns.iter().map(|c| quote_ident(self.driver, c)).collect::<Vec<_>>().join(", ")
    }

    fn insert(&self, rows: &[Vec<Option<String>>]) -> String {
        let mut out = format!("INSERT INTO {} ({}) VALUES ", self.table, self.list());
        for (i, r) in rows.iter().enumerate() {
            out.push_str(if i > 0 { ",(" } else { "(" });
            for (c, v) in r.iter().enumerate() {
                if c > 0 {
                    out.push(',');
                }
                match v {
                    None => out.push_str("NULL"),
                    Some(v) if self.binary.contains(&self.columns[c]) => out.push_str(&sql::column_literal(self.driver, &self.columns[c], v, &self.binary)),
                    // Without N, SQL Server would lose letters outside the database's code page.
                    Some(v) if self.driver == DbDriver::SqlServer => {
                        out.push('N');
                        out.push_str(&quote_literal(self.driver, v));
                    }
                    Some(v) => out.push_str(&quote_literal(self.driver, v)),
                }
            }
            out.push(')');
        }
        out
    }

    /// The imported column a message names: `for column 'x'`, `failed: t.x`, `Key (x)=`.
    fn column_in(&self, message: &str) -> Option<String> {
        let mut names: Vec<&String> = self.columns.iter().collect();
        names.sort_by_key(|n| std::cmp::Reverse(n.len()));
        names
            .into_iter()
            .find(|n| {
                [format!("'{n}'"), format!("\"{n}\""), format!("({n})=")].iter().any(|p| message.contains(p.as_str()))
                    || message.ends_with(&format!(".{n}"))
            })
            .cloned()
    }
}

/// The text format of `COPY`: one line per row.
fn copy_text(rows: &[Vec<Option<String>>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rows.len() * 64);
    for r in rows {
        for (c, v) in r.iter().enumerate() {
            if c > 0 {
                out.push(b'\t');
            }
            match v {
                None => out.extend_from_slice(b"\\N"),
                Some(v) => {
                    for b in v.bytes() {
                        match b {
                            b'\\' => out.extend_from_slice(b"\\\\"),
                            b'\n' => out.extend_from_slice(b"\\n"),
                            b'\r' => out.extend_from_slice(b"\\r"),
                            b'\t' => out.extend_from_slice(b"\\t"),
                            b => out.push(b),
                        }
                    }
                }
            }
        }
        out.push(b'\n');
    }
    out
}

/// Row (from 0) and column in the server's context, `COPY orders, line 12, column qty: "x"`.
/// The words are in the server's language; the table's name and the numbers are not.
fn copy_context(context: &str, table: &str, columns: &[String]) -> Option<(usize, Option<String>)> {
    let line = context.lines().find(|l| l.starts_with("COPY "))?;
    let rest = &line[line.find(table)? + table.len()..];
    let from = rest.find(|c: char| c.is_ascii_digit())?;
    let digits: String = rest[from..].chars().take_while(char::is_ascii_digit).collect();
    let after = &rest[from + digits.len()..];
    let row = digits.parse::<usize>().ok()?.checked_sub(1)?;
    // The value after the colon may hold anything.
    let column = columns.iter().filter(|c| after.find(&format!(" {c}:")).is_some_and(|i| i < after.find('"').unwrap_or(after.len()))).max_by_key(|c| c.len());
    Some((row, column.cloned()))
}

/// The row a foreign key error is about: `Key (a, b)=(1, x) is not present in table …`.
fn key_row(detail: &str, columns: &[String], rows: &[Vec<Option<String>>]) -> Option<usize> {
    let from = detail.find('(')? + 1;
    let mid = from + detail[from..].find(")=(")?;
    let names: Vec<usize> = detail[from..mid].split(", ").map(|n| columns.iter().position(|c| c == n.trim_matches('"'))).collect::<Option<_>>()?;
    let values = &detail[mid + 3..];
    rows.iter().position(|r| {
        let key = names.iter().map(|&i| r[i].as_deref().unwrap_or("null").trim()).collect::<Vec<_>>().join(", ");
        values.strip_prefix(key.as_str()).is_some_and(|rest| rest.starts_with(')'))
    })
}

enum CopyError {
    /// The server refused the statement before it read any row.
    Refused(ImportError),
    Failed(ImportError),
}

fn copy_error(e: sqlx::Error, target: &Target, batch: &ImportBatch) -> ImportError {
    let (mut row, mut column, mut more) = (None, None, String::new());
    if let sqlx::Error::Database(d) = &e
        && let Some(d) = d.try_downcast_ref::<sqlx::postgres::PgDatabaseError>()
    {
        if let Some((r, c)) = d.r#where().and_then(|w| copy_context(w, &target.name, &target.columns)) {
            (row, column) = (Some(r), c);
        }
        if let Some(detail) = d.detail() {
            row = row.or_else(|| key_row(detail, &target.columns, &batch.rows));
            column = column.or_else(|| target.column_in(detail));
            // For NOT NULL and CHECK the detail is the whole row.
            if !matches!(d.code(), "23502" | "23514") {
                more = format!(". {detail}");
            }
        }
        column = d.column().map(str::to_owned).or(column);
    }
    let known = row.and_then(|r| batch.lines.get(r)).map(|l| (*l, *l));
    let database = matches!(e, sqlx::Error::Database(_));
    let mut out = ImportError::from(db_err(e));
    out.message.push_str(&more);
    out.lines = known.or_else(|| database.then(|| range(&batch.lines)).flatten());
    out.column = column;
    out
}

fn range(lines: &[u64]) -> Option<(u64, u64)> {
    Some((*lines.first()?, *lines.last()?))
}

async fn copy(held: &mut Held, target: &Target, batch: &ImportBatch) -> Result<(), CopyError> {
    let Held::Postgres(c) = held else { return Err(CopyError::Refused(ImportError::default())) };
    let statement = format!("COPY {} ({}) FROM STDIN", target.table, target.list());
    let mut copy = (****c).copy_in_raw(&statement).await.map_err(|e| CopyError::Refused(db_err(e).into()))?;
    let failed = |e| CopyError::Failed(copy_error(e, target, batch));
    copy.send(copy_text(&batch.rows)).await.map_err(failed)?;
    copy.finish().await.map_err(failed)?;
    Ok(())
}

/// Runs a statement inside the transaction; a failure leaves the transaction usable.
async fn attempt(held: &mut Held, driver: DbDriver, sql: &str) -> IdeResult<()> {
    let savepoint = driver == DbDriver::Postgres;
    if savepoint {
        held.command("SAVEPOINT osiris_import").await?;
    }
    let r = held.command(sql).await;
    if savepoint {
        held.command(if r.is_ok() { "RELEASE SAVEPOINT osiris_import" } else { "ROLLBACK TO SAVEPOINT osiris_import" }).await?;
    }
    r
}

async fn insert(held: &mut Held, target: &Target, lines: &[u64], rows: &[Vec<Option<String>>]) -> Result<(), ImportError> {
    let Err(first) = attempt(held, target.driver, &target.insert(rows)).await else { return Ok(()) };
    if first.kind == ErrorKind::Io {
        return Err(first.into());
    }
    let mut error = first;
    let (mut from, mut to) = (0, rows.len());
    // An error may end SQL Server's transaction, so its rows cannot be tried again.
    if target.driver != DbDriver::SqlServer {
        while to - from > 1 {
            let mid = (from + to) / 2;
            match attempt(held, target.driver, &target.insert(&rows[from..mid])).await {
                Ok(()) => from = mid,
                Err(e) => (to, error) = (mid, e),
            }
        }
        if let Err(e) = attempt(held, target.driver, &target.insert(&rows[from..to])).await {
            error = e;
        }
    }
    let column = target.column_in(&error.message);
    Err(ImportError { lines: range(&lines[from..to]), column, ..error.into() })
}

async fn run(
    held: &mut Held,
    target: &Target,
    batches: &mut Receiver<Result<ImportBatch, ImportError>>,
    done: &AtomicU64,
    progress: &(dyn Fn() + Send + Sync),
    cancel: &CancellationToken,
) -> Result<(), ImportError> {
    let mut copies = target.driver == DbDriver::Postgres;
    let mut first = true;
    loop {
        let batch = tokio::select! {
            b = batches.recv() => b,
            () = cancel.cancelled() => return Err(IdeError::cancelled().into()),
        };
        // Only an empty batch ends the file: a reader that stopped early must not save half of it.
        let Some(batch) = batch else { return Err(IdeError::invalid("The file was not read to its end").into()) };
        let batch = batch?;
        if batch.rows.is_empty() {
            return Ok(());
        }
        if copies {
            match copy(held, target, &batch).await {
                Ok(()) => {}
                // Row-level security, or a server without COPY: go on with INSERT.
                Err(CopyError::Refused(_)) if first => {
                    copies = false;
                    held.command("ROLLBACK").await?;
                    held.begin_manual(target.driver).await?;
                }
                Err(CopyError::Refused(e) | CopyError::Failed(e)) => return Err(e),
            }
        }
        if !copies {
            let size = if target.driver == DbDriver::Oracle { 1 } else { INSERT_ROWS };
            for (lines, rows) in batch.lines.chunks(size).zip(batch.rows.chunks(size)) {
                if cancel.is_cancelled() {
                    return Err(IdeError::cancelled().into());
                }
                insert(held, target, lines, rows).await?;
            }
        }
        first = false;
        done.fetch_add(batch.rows.len() as u64, Ordering::Relaxed);
        progress();
    }
}

impl DbManager {
    /// Inserts the rows of `batches` into `columns` of a table, all or none; the number of rows.
    /// `done` counts the rows sent so far, `progress` is called when it changed.
    #[allow(clippy::too_many_arguments)]
    pub async fn import_rows(
        &self,
        id: &str,
        schema: &str,
        table: &str,
        columns: Vec<String>,
        mut batches: Receiver<Result<ImportBatch, ImportError>>,
        done: &AtomicU64,
        progress: &(dyn Fn() + Send + Sync),
        cancel: &CancellationToken,
    ) -> Result<u64, ImportError> {
        if self.source(id)?.read_only {
            return Err(IdeError::new(ErrorKind::PermissionDenied, "the data source is read-only").into());
        }
        let pool = self.pool(id).await?;
        let driver = pool.driver();
        if matches!(driver, DbDriver::Clickhouse | DbDriver::Jdbc | DbDriver::Snowflake) {
            return Err(IdeError::invalid(format!("Importing into {} is unsupported", driver.display_name())).into());
        }
        if pool.transaction_read_only() {
            return Err(IdeError::invalid("Cannot import into a read-only PostgreSQL source").into());
        }
        if columns.is_empty() {
            return Err(IdeError::invalid("No column of the file is mapped to the table").into());
        }
        let types = pool.rows(&sql::columns(driver, schema, table), 5000).await?;
        let binary = types
            .into_iter()
            .filter_map(|r| {
                let mut r = r.into_iter();
                let name = r.next().flatten()?;
                r.next().flatten().is_some_and(|t| binary_column(driver, &t)).then_some(name)
            })
            .collect();
        let target = Target { driver, table: qualified(driver, schema, table), name: table.to_owned(), columns, binary };
        let mut held = Held::acquire_own(&pool).await?;
        held.apply_context(None).await?;
        let backend = backend(&mut held).await;
        held.begin_manual(driver).await?;
        let work = async {
            run(&mut held, &target, &mut batches, done, progress, cancel).await?;
            // Checked last: from here on the rows are saved.
            if cancel.is_cancelled() {
                return Err(IdeError::cancelled().into());
            }
            held.finish_manual(true).await.map_err(ImportError::from)
        };
        let result = tokio::select! {
            r = work => Some(r),
            // A statement that waits for a lock does not notice the cancellation.
            () = async { cancel.cancelled().await; tokio::time::sleep(Duration::from_millis(700)).await } => None,
        };
        let Some(result) = result else {
            if let Some(kill) = backend {
                pool.cancel_query(kill).await;
            }
            held.discard().await;
            return Err(IdeError::cancelled().into());
        };
        let clean = result.is_ok() || held.finish_manual(false).await.is_ok();
        // SQLite's connection is the pool's own; the others were opened for this.
        if !clean || !matches!(pool.as_ref(), Pool::Sqlite(_)) {
            held.discard().await;
        }
        result.map(|()| done.load(Ordering::Relaxed))
    }
}

/// The statement that stops what this connection runs.
async fn backend(held: &mut Held) -> Option<String> {
    let (id, kill) = match held {
        Held::Postgres(_) => ("SELECT pg_backend_pid()", "SELECT pg_cancel_backend"),
        Held::Mysql(_) => ("SELECT CONNECTION_ID()", "KILL QUERY "),
        _ => return None,
    };
    let id = held.fetch_rows(id, 1).await.ok()?.1.into_iter().next()?.into_iter().next()??;
    Some(if kill.starts_with("KILL") { format!("{kill}{id}") } else { format!("{kill}({id})") })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(driver: DbDriver) -> Target {
        Target { driver, table: qualified(driver, "s", "t"), name: "t".into(), columns: vec!["id".into(), "name".into()], binary: vec![] }
    }

    #[test]
    fn statements() {
        let rows = vec![vec![Some("1".into()), Some("O'Neil \\ x".into())], vec![None, Some("Hà".into())]];
        assert_eq!(target(DbDriver::Sqlite).insert(&rows), r#"INSERT INTO "s"."t" ("id", "name") VALUES ('1','O''Neil \ x'),(NULL,'Hà')"#);
        assert_eq!(target(DbDriver::Mysql).insert(&rows), r"INSERT INTO `s`.`t` (`id`, `name`) VALUES ('1','O''Neil \\ x'),(NULL,'Hà')");
        assert_eq!(target(DbDriver::SqlServer).insert(&rows[1..]), "INSERT INTO [s].[t] ([id], [name]) VALUES (NULL,N'Hà')");
        let rows = vec![vec![Some("a\tb\\N".into()), None], vec![Some("x\r\ny".into()), Some(String::new())]];
        assert_eq!(copy_text(&rows), b"a\\tb\\\\N\t\\N\nx\\r\\ny\t\n");
    }

    #[test]
    fn where_an_error_is() {
        let c = vec!["qty".to_string(), "unit qty".to_string(), "partner_id".to_string()];
        assert_eq!(copy_context("COPY sale 2, line 12, column qty: \"x column partner_id: \"", "sale 2", &c), Some((11, Some("qty".into()))));
        assert_eq!(copy_context("COPY t, dòng 3, cột unit qty: \"x\"", "t", &c), Some((2, Some("unit qty".into()))));
        assert_eq!(copy_context("COPY t, line 3: \"1 2\"", "t", &c), Some((2, None)));
        let rows = vec![vec![Some("1".into()), None, Some("7".into())], vec![Some("1".into()), None, Some("77".into())]];
        assert_eq!(key_row("Key (partner_id)=(77) is not present in table \"p\".", &c, &rows), Some(1));
        assert_eq!(key_row("Key (qty, partner_id)=(1, 7) is not present", &c, &rows), Some(0));
        assert_eq!(key_row("Key (other)=(1) is not present", &c, &rows), None);
        let t = target(DbDriver::Sqlite);
        assert_eq!(t.column_in("NOT NULL constraint failed: t.name"), Some("name".into()));
        assert_eq!(t.column_in("Incorrect integer value: 'x' for column 'id' at row 1"), Some("id".into()));
        let e = ImportError { lines: Some((4, 4)), column: Some("id".into()), message: "no".into(), cancelled: false };
        assert_eq!(e.to_string(), "Line 4, column id: no");
    }
}
