//! What the data grid asks about a table besides its rows: the keys that point to it, the values
//! of its enum columns, and the statements its pending changes will run.

use crate::source::DbDriver;
use crate::sql::{self, DbRowEdit, quote_literal};
use crate::{DbManager, ForeignKey, binary_columns, group_foreign_keys};
use ide_core::{IdeError, IdeResult};

#[derive(Debug, Clone, Default)]
pub struct TableRelations {
    /// Foreign keys of other tables (or this one) that reference the table. Without `ref_columns`
    /// they reference its primary key.
    pub incoming: Vec<ForeignKey>,
    /// The values of each enum column, in their order.
    pub enums: Vec<(String, Vec<String>)>,
}

impl DbManager {
    pub async fn table_relations(&self, id: &str, schema: &str, table: &str) -> IdeResult<TableRelations> {
        let pool = self.pool(id).await?;
        let driver = pool.driver();
        let mut out = TableRelations::default();
        if matches!(driver, DbDriver::Jdbc | DbDriver::Clickhouse | DbDriver::Snowflake) {
            return Ok(out);
        }
        let rows = pool.rows(sql::foreign_keys(driver), 20_000).await?;
        out.incoming = group_foreign_keys(rows, &[], driver != DbDriver::Sqlite).into_iter().filter(|k| k.ref_schema == schema && k.ref_table == table).collect();
        if driver == DbDriver::Postgres {
            let sql = format!(
                "SELECT a.attname, e.enumlabel FROM pg_attribute a JOIN pg_class c ON c.oid = a.attrelid \
                 JOIN pg_namespace n ON n.oid = c.relnamespace JOIN pg_enum e ON e.enumtypid = a.atttypid \
                 WHERE n.nspname = {} AND c.relname = {} AND NOT a.attisdropped ORDER BY a.attnum, e.enumsortorder",
                quote_literal(driver, schema),
                quote_literal(driver, table)
            );
            // CockroachDB and others may lack the catalog: no list of values then.
            for r in pool.rows(&sql, 5000).await.unwrap_or_default() {
                let mut r = r.into_iter().flatten();
                let (Some(column), Some(value)) = (r.next(), r.next()) else { continue };
                match out.enums.last_mut() {
                    Some((c, v)) if *c == column => v.push(value),
                    _ => out.enums.push((column, vec![value])),
                }
            }
        }
        Ok(out)
    }

    /// The statements [`DbManager::apply_edits`] runs for `edits`.
    pub async fn edit_statements(&self, id: &str, schema: &str, table: &str, edits: &[DbRowEdit]) -> IdeResult<Vec<String>> {
        let pool = self.pool(id).await?;
        let driver = pool.driver();
        let binary = binary_columns(&pool, driver, schema, table, edits).await?;
        edits.iter().map(|e| sql::edit_statement(driver, schema, table, e, &binary).map_err(IdeError::invalid)).collect()
    }
}
