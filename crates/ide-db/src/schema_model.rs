//! A whole schema at once: every table with its columns, indexes and foreign keys, for the
//! diagram and the schema comparison. PostgreSQL and MySQL answer with a few catalog queries;
//! the other engines are asked table by table.

use super::*;
use futures::StreamExt;

/// Tables read at the same time where every table needs its own queries.
const PARALLEL: usize = 4;

/// The catalog queries of a schema: columns, indexes and foreign keys, each row led by its table.
fn queries(driver: DbDriver, schema: &str) -> Option<[String; 4]> {
    let s = sql::quote_literal(driver, schema);
    match driver {
        DbDriver::Postgres => Some([
            format!(
                "SELECT c.relname, a.attname, format_type(a.atttypid, a.atttypmod), \
                 CASE WHEN a.attnotnull THEN 'NO' ELSE 'YES' END, pg_get_expr(d.adbin, d.adrelid), \
                 CASE WHEN a.attnum = ANY (pk.indkey) THEN 1 ELSE 0 END, col_description(c.oid, a.attnum) \
                 FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
                 JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped \
                 LEFT JOIN pg_attrdef d ON d.adrelid = c.oid AND d.adnum = a.attnum \
                 LEFT JOIN pg_index pk ON pk.indrelid = c.oid AND pk.indisprimary \
                 WHERE n.nspname = {s} AND c.relkind IN ('r', 'v', 'm', 'p', 'f') ORDER BY c.relname, a.attnum"
            ),
            format!(
                "SELECT t.relname, i.relname, CASE WHEN ix.indisunique THEN 1 ELSE 0 END, a.attname, \
                 CASE WHEN ix.indisprimary THEN 'p' WHEN con.oid IS NOT NULL THEN 'u' END \
                 FROM pg_index ix JOIN pg_class t ON t.oid = ix.indrelid JOIN pg_class i ON i.oid = ix.indexrelid \
                 JOIN pg_namespace n ON n.oid = t.relnamespace \
                 JOIN generate_series(0, current_setting('max_index_keys')::int - 1) AS k(ord) ON k.ord < ix.indnatts \
                 JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = ix.indkey[k.ord] \
                 LEFT JOIN pg_constraint con ON con.conindid = ix.indexrelid AND con.conrelid = ix.indrelid \
                 AND con.contype = 'u' WHERE n.nspname = {s} ORDER BY t.relname, i.relname, k.ord"
            ),
            format!(
                "SELECT sn.nspname, sc.relname, con.conname, sa.attname, tn.nspname, tc.relname, ta.attname, \
                 con.confdeltype::text, con.confupdtype::text FROM pg_constraint con \
                 JOIN pg_class sc ON sc.oid = con.conrelid JOIN pg_namespace sn ON sn.oid = sc.relnamespace \
                 JOIN pg_class tc ON tc.oid = con.confrelid JOIN pg_namespace tn ON tn.oid = tc.relnamespace \
                 JOIN generate_series(1, current_setting('max_index_keys')::int) AS k(ord) \
                 ON k.ord <= array_upper(con.conkey, 1) \
                 JOIN pg_attribute sa ON sa.attrelid = sc.oid AND sa.attnum = con.conkey[k.ord] \
                 JOIN pg_attribute ta ON ta.attrelid = tc.oid AND ta.attnum = con.confkey[k.ord] \
                 WHERE con.contype = 'f' AND sn.nspname = {s} ORDER BY 2, 3, k.ord"
            ),
            format!(
                "SELECT c.relname, con.conname, pg_get_expr(con.conbin, con.conrelid) FROM pg_constraint con \
                 JOIN pg_class c ON c.oid = con.conrelid JOIN pg_namespace n ON n.oid = c.relnamespace \
                 WHERE con.contype = 'c' AND n.nspname = {s} ORDER BY 1, 2"
            ),
        ]),
        DbDriver::Mysql => Some([
            format!(
                "SELECT table_name, column_name, column_type, is_nullable, column_default, \
                 CASE WHEN column_key = 'PRI' THEN 1 ELSE 0 END, column_comment \
                 FROM information_schema.columns WHERE table_schema = {s} ORDER BY table_name, ordinal_position"
            ),
            format!(
                "SELECT table_name, index_name, CASE WHEN non_unique = 0 THEN 1 ELSE 0 END, column_name, \
                 CASE WHEN index_name = 'PRIMARY' THEN 'p' WHEN non_unique = 0 THEN 'u' END \
                 FROM information_schema.statistics WHERE table_schema = {s} \
                 ORDER BY table_name, index_name, seq_in_index"
            ),
            format!(
                "SELECT k.table_schema, k.table_name, k.constraint_name, k.column_name, k.referenced_table_schema, \
                 k.referenced_table_name, k.referenced_column_name, r.delete_rule, r.update_rule \
                 FROM information_schema.key_column_usage k JOIN information_schema.referential_constraints r \
                 ON r.constraint_schema = k.constraint_schema AND r.constraint_name = k.constraint_name \
                 AND r.table_name = k.table_name \
                 WHERE k.referenced_table_name IS NOT NULL AND k.table_schema = {s} \
                 ORDER BY k.table_name, k.constraint_name, k.ordinal_position"
            ),
            format!(
                "SELECT tc.table_name, c.constraint_name, c.check_clause FROM information_schema.table_constraints tc \
                 JOIN information_schema.check_constraints c ON c.constraint_schema = tc.constraint_schema \
                 AND c.constraint_name = tc.constraint_name /*M! AND c.table_name = tc.table_name */ \
                 WHERE tc.constraint_type = 'CHECK' AND tc.table_schema = {s} ORDER BY 1, 2"
            ),
        ]),
        _ => None,
    }
}

impl DbManager {
    /// The tables of `schema` with their details, without triggers; only those in `names` when
    /// given. `read` hears how many of how many tables are there.
    pub async fn schema_details(
        &self,
        id: &str,
        schema: &str,
        names: Option<&[String]>,
        cancel: &CancellationToken,
        read: impl Fn(usize, usize),
    ) -> IdeResult<Vec<(TableInfo, TableDetails)>> {
        let mut tables = self.tables(id, schema).await?;
        if let Some(names) = names {
            tables.retain(|t| names.contains(&t.name));
        }
        let pool = self.pool(id).await?;
        // A few tables of a big schema are cheaper one by one.
        if (names.is_none() || tables.len() > 20)
            && let Some(q) = queries(pool.driver(), schema)
        {
            let all = futures::future::try_join4(
                pool.rows(&q[0], MAX_META_ROWS * 10),
                pool.rows(&q[1], MAX_META_ROWS * 10),
                pool.rows(&q[2], MAX_META_ROWS * 10),
                async {
                    // MySQL has no `check_constraints` before 8.0.16.
                    Ok(pool.rows(&q[3], MAX_META_ROWS).await.unwrap_or_else(|e| {
                        tracing::warn!("check constraints: {}", e.message);
                        Vec::new()
                    }))
                },
            );
            let all = tokio::select! {
                r = all => r,
                () = cancel.cancelled() => return Err(IdeError::invalid("Cancelled")),
            };
            match all {
                Ok(rows) => return Ok(assemble(pool.driver(), tables, rows)),
                // A server that only speaks the protocol may lack a catalog: ask table by table.
                Err(e) => tracing::warn!("schema catalog: {}", e.message),
            }
        }
        let total = tables.len();
        let mut out = Vec::with_capacity(total);
        let mut each = futures::stream::iter(tables.into_iter().map(|t| {
            let pool = pool.clone();
            async move { Self::table_details_on(&pool, None, schema, &t.name).await.map(|d| (t, d)) }
        }))
        .buffered(PARALLEL);
        while let Some(r) = each.next().await {
            if cancel.is_cancelled() {
                return Err(IdeError::invalid("Cancelled"));
            }
            out.push(r?);
            read(out.len(), total);
        }
        Ok(out)
    }

    /// Every foreign key of the target's database (at most 20,000 columns of them).
    pub async fn all_foreign_keys(&self, id: &str) -> IdeResult<Vec<ForeignKey>> {
        let pool = self.pool(id).await?;
        if pool.driver() == DbDriver::Jdbc {
            return Ok(Vec::new());
        }
        Ok(group_foreign_keys(pool.rows(sql::foreign_keys(pool.driver()), MAX_META_ROWS).await?, &[], true))
    }
}

type Rows = Vec<Vec<Option<String>>>;

fn assemble(
    driver: DbDriver,
    tables: Vec<TableInfo>,
    (columns, indexes, keys, checks): (Rows, Rows, Rows, Rows),
) -> Vec<(TableInfo, TableDetails)> {
    let mut out: Vec<(TableInfo, TableDetails)> = tables
        .into_iter()
        .map(|t| {
            let details = TableDetails { comment: t.comment.clone(), ..Default::default() };
            (t, details)
        })
        .collect();
    let index: std::collections::HashMap<String, usize> =
        out.iter().enumerate().map(|(i, (t, _))| (t.name.clone(), i)).collect();
    let at = |name: Option<String>| name.and_then(|n| index.get(&n).copied());
    for r in columns {
        let mut it = r.into_iter();
        let (Some(t), Some(name)) = (at(it.next().flatten()), it.next().flatten()) else { continue };
        let mut next = || it.next().flatten();
        out[t].1.columns.push(ColumnInfo {
            name,
            data_type: next().unwrap_or_default(),
            nullable: flag(&next()),
            default: next(),
            primary_key: flag(&next()),
            comment: next().filter(|c| !c.is_empty()),
            default_constraint: None,
        });
    }
    for r in indexes {
        let mut it = r.into_iter();
        let Some(t) = at(it.next().flatten()) else { continue };
        let mut next = || it.next().flatten();
        let (Some(name), unique, Some(column)) = (next(), next(), next()) else { continue };
        let list = &mut out[t].1.indexes;
        match list.last_mut() {
            Some(last) if last.name == name => last.columns.push(column),
            _ => list.push(IndexInfo {
                name,
                unique: flag(&unique),
                columns: vec![column],
                key: DbKeyKind::from_catalog(next().as_deref()),
            }),
        }
    }
    for k in group_foreign_keys(keys, &[], true) {
        if let Some(&t) = index.get(&k.table) {
            out[t].1.foreign_keys.push(k);
        }
    }
    for r in checks {
        let mut it = r.into_iter();
        if let (Some(t), Some(name), Some(sql)) = (at(it.next().flatten()), it.next().flatten(), it.next().flatten())
            && let Some(expression) = sql::check_expression(driver, &sql)
        {
            out[t].1.checks.push(CheckInfo { name, expression });
        }
    }
    out
}
