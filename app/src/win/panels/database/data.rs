//! The rows a data view shows, with the pending changes of the table editor on top of them.

use super::dbicons as ic;
use super::export::{Column, Table};
use super::grid::{Head, RowState, Rows, numeric_type};
use ide_db::{CellValue, ColumnInfo, DbDriver, DbRowEdit, ForeignKey, QueryResult, SortKey, TablePage};
use std::collections::{BTreeSet, HashMap};

type Cell = Option<String>;

#[derive(Default)]
pub struct Edits {
    updates: HashMap<(usize, usize), Cell>,
    deletes: BTreeSet<usize>,
    /// New rows after the loaded ones; a missing column keeps its default.
    inserts: Vec<HashMap<usize, Cell>>,
}

impl Edits {
    pub fn is_empty(&self) -> bool {
        self.updates.is_empty() && self.deletes.is_empty() && self.inserts.is_empty()
    }
}

pub struct Page {
    /// Every column of the result.
    heads: Vec<Head>,
    /// The columns the grid shows, in its order: their heads and their place in the result. The
    /// grid's column numbers, and those of the methods below, count these.
    shown: Vec<Head>,
    cols: Vec<usize>,
    pub foreign_keys: Vec<ForeignKey>,
    pub result: QueryResult,
    /// The table's column behind each result column; empty for query results.
    columns: Vec<Option<ColumnInfo>>,
    /// Result columns of the primary key.
    keys: Vec<usize>,
    /// Display order of a locally sorted query result; empty: as loaded.
    order: Vec<u32>,
    pub offset: u64,
    pub edits: Edits,
}

/// Whether `col = 'text'` reliably matches the stored value: false for json, xml, geometric,
/// approximate-numeric and legacy LOB types, where it errors or never matches, and for untyped
/// SQLite columns, where text never equals a number.
fn comparable(type_name: &str) -> bool {
    let t = type_name.to_ascii_lowercase();
    !t.trim().is_empty()
        && ![
            "json", "xml", "point", "line", "lseg", "box", "path", "polygon", "circle", "geometry", "geography", "float", "real",
            "double", "ntext", "image", "hstore", "tsvector", "variant", "object",
        ]
        .iter()
        .any(|k| t.contains(k))
}

impl Page {
    pub fn query(result: QueryResult, offset: u64) -> Self {
        let heads: Vec<Head> = result
            .columns
            .iter()
            .map(|c| Head { name: c.name.clone(), note: c.type_name.clone(), icon: None, numeric: numeric_type(&c.type_name) })
            .collect();
        Self { shown: heads.clone(), cols: (0..heads.len()).collect(), foreign_keys: vec![], heads, result, columns: vec![], keys: vec![], order: vec![], offset, edits: Edits::default() }
    }

    pub fn table(page: TablePage, offset: u64) -> Self {
        let TablePage { result, details, .. } = page;
        let fk: Vec<&str> = details.foreign_keys.iter().flat_map(|k| k.columns.iter().map(String::as_str)).collect();
        let columns: Vec<Option<ColumnInfo>> =
            result.columns.iter().map(|c| details.columns.iter().find(|d| d.name == c.name).cloned()).collect();
        let heads: Vec<Head> = result
            .columns
            .iter()
            .zip(&columns)
            .map(|(c, d)| {
                let note = d.as_ref().map_or(&c.type_name, |d| &d.data_type).clone();
                let icon = match d {
                    Some(d) if d.primary_key => ic::COLUMN_KEY,
                    _ if fk.contains(&c.name.as_str()) => ic::COLUMN_FK,
                    _ => ic::COLUMN,
                };
                Head { name: c.name.clone(), numeric: numeric_type(&note), note, icon: Some(icon) }
            })
            .collect();
        // Every key column must be in the result, else a row could not be identified.
        let wanted = details.columns.iter().filter(|c| c.primary_key).count();
        let keys: Vec<usize> = (0..columns.len()).filter(|&i| columns[i].as_ref().is_some_and(|c| c.primary_key)).collect();
        let keys = if keys.len() == wanted { keys } else { vec![] };
        Self { shown: heads.clone(), cols: (0..heads.len()).collect(), foreign_keys: details.foreign_keys, heads, result, columns, keys, order: vec![], offset, edits: Edits::default() }
    }

    /// PostgreSQL sends booleans as `t` and `f`; they are shown, copied and compared as words.
    pub fn name_booleans(&mut self) {
        for c in (0..self.heads.len()).filter(|&c| is_boolean(&self.heads[c].note)) {
            for v in self.result.rows.iter_mut().filter_map(|r| r[c].as_mut()) {
                match v.as_str() {
                    "t" => *v = "true".into(),
                    "f" => *v = "false".into(),
                    _ => {}
                }
            }
        }
    }

    /// Shows these columns of the result, in this order.
    pub fn arrange(&mut self, cols: Vec<usize>) {
        self.shown = cols.iter().map(|&c| self.heads[c].clone()).collect();
        self.cols = cols;
    }

    /// The result's columns behind the grid's.
    pub fn arranged(&self) -> &[usize] {
        &self.cols
    }

    /// Every column, shown or not.
    pub fn all_heads(&self) -> &[Head] {
        &self.heads
    }

    /// The grid's column with this name.
    pub fn shown_at(&self, name: &str) -> Option<usize> {
        self.shown.iter().position(|h| h.name == name)
    }

    /// A value by the column's name, whether the grid shows it or not; `None` without the column.
    pub fn named(&self, row: usize, name: &str) -> Option<Option<&str>> {
        self.heads.iter().position(|h| h.name == name).map(|c| self.value(row, c))
    }

    /// What the database knows of a column of the grid.
    pub fn info(&self, col: usize) -> Option<&ColumnInfo> {
        self.columns.get(*self.cols.get(col)?)?.as_ref()
    }

    fn value(&self, row: usize, c: usize) -> Option<&str> {
        let loaded = self.loaded();
        if row >= loaded {
            return self.edits.inserts.get(row - loaded)?.get(&c)?.as_deref();
        }
        match self.edits.updates.get(&(row, c)) {
            Some(v) => v.as_deref(),
            None => self.result.rows[self.source_row(row)].get(c)?.as_deref(),
        }
    }

    pub fn has_key(&self) -> bool {
        !self.keys.is_empty()
    }

    pub fn key_names(&self) -> Vec<String> {
        self.keys.iter().map(|&k| self.heads[k].name.clone()).collect()
    }

    /// Rows read from the database, without the new ones.
    pub fn loaded(&self) -> usize {
        self.result.rows.len()
    }

    fn source_row(&self, row: usize) -> usize {
        self.order.get(row).map_or(row, |r| *r as usize)
    }

    pub fn names(&self) -> Vec<String> {
        self.heads.iter().map(|h| h.name.clone()).collect()
    }

    /// Whether the values of this row can be changed (not of a row marked for deletion).
    pub fn row_editable(&self, row: usize) -> bool {
        !self.edits.deletes.contains(&row) && row < self.len()
    }

    /// Changes a cell; setting the stored value again drops the change.
    pub fn set(&mut self, row: usize, col: usize, value: Cell) {
        let Some(&col) = self.cols.get(col).filter(|_| self.row_editable(row)) else { return };
        let loaded = self.loaded();
        if row >= loaded {
            self.edits.inserts[row - loaded].insert(col, value);
        } else if self.result.rows[row][col] == value {
            self.edits.updates.remove(&(row, col));
        } else {
            self.edits.updates.insert((row, col), value);
        }
    }

    /// Set Default: a new row's cell keeps the column's default again.
    pub fn set_default(&mut self, row: usize, col: usize) {
        if let (Some(r), Some(col)) = (row.checked_sub(self.loaded()).and_then(|i| self.edits.inserts.get_mut(i)), self.cols.get(col)) {
            r.remove(col);
        }
    }

    /// Clone Row: new rows with the values of `rows`; a key with a default gets its own.
    pub fn clone_rows(&mut self, rows: &[usize]) {
        let own = |c: usize| self.columns.get(c).and_then(Option::as_ref).is_some_and(|i| i.primary_key && (i.default.is_some() || i.data_type.eq_ignore_ascii_case("integer")));
        let new: Vec<HashMap<usize, Cell>> = rows
            .iter()
            .map(|&r| {
                let unset = |c: usize| r >= self.loaded() && !self.edits.inserts[r - self.loaded()].contains_key(&c);
                (0..self.heads.len()).filter(|&c| !own(c) && !unset(c)).map(|c| (c, self.value(r, c).map(str::to_owned))).collect()
            })
            .collect();
        self.edits.inserts.extend(new);
    }

    /// Paste as New Rows: values by column, from the grid's column `left`; a first row that names
    /// columns of the table decides instead.
    pub fn insert_rows(&mut self, rows: Vec<Vec<String>>, left: usize) -> usize {
        let at = |n: &String| self.heads.iter().position(|h| h.name.eq_ignore_ascii_case(n.trim()));
        let header: Option<Vec<usize>> = rows.first().filter(|r| rows.len() > 1 && r.len() > 1).and_then(|r| r.iter().map(at).collect());
        let skip = usize::from(header.is_some());
        let to = header.unwrap_or_else(|| self.cols.iter().skip(left).copied().collect());
        let n = rows.len() - skip;
        // As the grid copies it, NULL is an empty field.
        let cell = |v: String| if v.is_empty() { None } else { Some(v) };
        self.edits.inserts.extend(rows.into_iter().skip(skip).map(|r| to.iter().copied().zip(r.into_iter().map(cell)).collect()));
        n
    }

    pub fn add_row(&mut self) -> usize {
        self.edits.inserts.push(HashMap::new());
        self.len() - 1
    }

    /// Marks rows for deletion; new rows disappear at once.
    pub fn delete_rows(&mut self, rows: &[usize]) {
        let loaded = self.loaded();
        for &r in rows.iter().rev() {
            if r >= loaded {
                if r - loaded < self.edits.inserts.len() {
                    self.edits.inserts.remove(r - loaded);
                }
            } else {
                self.edits.updates.retain(|(row, _), _| *row != r);
                self.edits.deletes.insert(r);
            }
        }
    }

    /// Loaded rows are marked for deletion.
    pub fn deletes(&self) -> bool {
        !self.edits.deletes.is_empty()
    }

    pub fn can_delete(&self, rows: &[usize]) -> bool {
        rows.iter().any(|r| !self.edits.deletes.contains(r))
    }

    pub fn has_edits(&self, rows: &[usize]) -> bool {
        rows.iter().any(|r| *r >= self.loaded() || self.edits.deletes.contains(r) || self.edits.updates.keys().any(|(row, _)| row == r))
    }

    /// Drops the changes of these rows (`rows` ascending).
    pub fn revert_rows(&mut self, rows: &[usize]) {
        let loaded = self.loaded();
        for &r in rows.iter().rev() {
            if r >= loaded {
                if r - loaded < self.edits.inserts.len() {
                    self.edits.inserts.remove(r - loaded);
                }
            } else {
                self.edits.deletes.remove(&r);
                self.edits.updates.retain(|(row, _), _| *row != r);
            }
        }
    }

    /// The primary key and, so a row somebody else changed meanwhile is not overwritten, the old
    /// values of `also` where `=` can compare them.
    fn row_key(&self, row: usize, also: impl Fn(usize) -> bool) -> Result<Vec<CellValue>, String> {
        let cells = &self.result.rows[row];
        if self.keys.is_empty() || self.keys.iter().any(|&k| cells[k].is_none()) {
            return Err(format!("Row {} has no primary key value to identify it", self.label(row)));
        }
        Ok((0..cells.len())
            .filter(|c| self.keys.contains(c) || also(*c) && comparable(&self.heads[*c].note))
            .map(|c| CellValue { column: self.heads[c].name.clone(), value: cells[c].clone() })
            .collect())
    }

    pub fn row_edits(&self) -> Result<Vec<DbRowEdit>, String> {
        let mut out = Vec::new();
        for &r in &self.edits.deletes {
            out.push(DbRowEdit::Delete { key: self.row_key(r, |_| true)? });
        }
        let mut rows: Vec<usize> = self.edits.updates.keys().map(|(r, _)| *r).collect();
        rows.sort_unstable();
        rows.dedup();
        for r in rows {
            let changed = |c: usize| self.edits.updates.contains_key(&(r, c));
            let values = (0..self.heads.len())
                .filter(|c| changed(*c))
                .map(|c| CellValue { column: self.heads[c].name.clone(), value: self.edits.updates[&(r, c)].clone() })
                .collect();
            out.push(DbRowEdit::Update { key: self.row_key(r, changed)?, values });
        }
        for row in &self.edits.inserts {
            let mut cols: Vec<_> = row.iter().collect();
            cols.sort_by_key(|(c, _)| **c);
            let values = cols.into_iter().map(|(c, v)| CellValue { column: self.heads[*c].name.clone(), value: v.clone() }).collect();
            out.push(DbRowEdit::Insert { values });
        }
        Ok(out)
    }

    /// Orders the loaded rows of a query result; numbers by value, NULL last.
    pub fn sort_local(&mut self, keys: &[(usize, bool)]) {
        self.order.clear();
        if keys.is_empty() {
            return;
        }
        let rows = &self.result.rows;
        let columns: Vec<(usize, bool, Option<Vec<Option<f64>>>)> = keys
            .iter()
            .map(|&(c, desc)| {
                let c = self.cols[c];
                // SQLite names no type for an expression: a column of numbers sorts as numbers.
                let parsed: Vec<Option<f64>> = rows.iter().map(|r| r[c].as_deref().and_then(|v| v.trim().parse().ok())).collect();
                let numeric = rows.iter().zip(&parsed).all(|(r, n)| r[c].is_none() || n.is_some());
                (c, desc, numeric.then_some(parsed))
            })
            .collect();
        let mut order: Vec<u32> = (0..rows.len() as u32).collect();
        order.sort_by(|&a, &b| {
            let (a, b) = (a as usize, b as usize);
            for (c, desc, numbers) in &columns {
                let (x, y) = (&rows[a][*c], &rows[b][*c]);
                let o = match (x, y) {
                    (None, None) => continue,
                    (None, _) => return std::cmp::Ordering::Greater,
                    (_, None) => return std::cmp::Ordering::Less,
                    (Some(x), Some(y)) => match numbers {
                        Some(n) => n[a].unwrap_or(0.0).total_cmp(&n[b].unwrap_or(0.0)),
                        None => x.cmp(y),
                    },
                };
                if o.is_ne() {
                    return if *desc { o.reverse() } else { o };
                }
            }
            std::cmp::Ordering::Equal
        });
        self.order = order;
    }

    /// The values of some rows and columns of the grid, for copying.
    pub fn extract(&self, rows: impl Iterator<Item = usize>, cols: &[usize], target: String, driver: DbDriver) -> Table {
        let cols: Vec<usize> = cols.iter().map(|&c| self.cols[c]).collect();
        self.extract_result(rows, &cols, target, driver)
    }

    /// Whole rows, with the columns the grid hides.
    pub fn extract_all(&self, rows: impl Iterator<Item = usize>, target: String, driver: DbDriver) -> Table {
        self.extract_result(rows, &(0..self.heads.len()).collect::<Vec<_>>(), target, driver)
    }

    fn extract_result(&self, rows: impl Iterator<Item = usize>, cols: &[usize], target: String, driver: DbDriver) -> Table {
        Table {
            csv: Default::default(),
            target,
            columns: cols
                .iter()
                .map(|&c| Column { name: self.heads[c].name.clone(), type_name: self.heads[c].note.clone(), key: self.keys.contains(&c) })
                .collect(),
            rows: rows.map(|r| cols.iter().map(|&c| self.value(r, c).map(str::to_owned)).collect()).collect(),
            driver,
        }
    }
}

impl Rows for Page {
    fn heads(&self) -> &[Head] {
        &self.shown
    }
    fn len(&self) -> usize {
        self.loaded() + self.edits.inserts.len()
    }
    fn cell(&self, row: usize, col: usize) -> Option<&str> {
        self.value(row, *self.cols.get(col)?)
    }
    fn is_default(&self, row: usize, col: usize) -> bool {
        row.checked_sub(self.loaded()).and_then(|i| self.edits.inserts.get(i)).is_some_and(|r| self.cols.get(col).is_some_and(|c| !r.contains_key(c)))
    }
    fn label(&self, row: usize) -> String {
        (self.offset as usize + row + 1).to_string()
    }
    fn state(&self, row: usize) -> RowState {
        if row >= self.loaded() {
            RowState::Inserted
        } else if self.edits.deletes.contains(&row) {
            RowState::Deleted
        } else {
            RowState::Plain
        }
    }
    fn changed(&self, row: usize, col: usize) -> bool {
        self.cols.get(col).is_some_and(|c| self.edits.updates.contains_key(&(row, *c)))
    }
}

pub fn is_boolean(type_name: &str) -> bool {
    matches!(type_name.to_ascii_lowercase().as_str(), "bool" | "boolean" | "tinyint(1)")
}

/// The values of MySQL's `enum('a','it''s')`.
pub fn enum_values(type_name: &str) -> Vec<String> {
    let t = type_name.trim();
    if !t.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("enum(")) || !t.ends_with(')') {
        return vec![];
    }
    let mut out = Vec::new();
    let mut value: Option<String> = None;
    let mut chars = t[5..t.len() - 1].chars().peekable();
    while let Some(c) = chars.next() {
        match (&mut value, c) {
            (None, '\'') => value = Some(String::new()),
            (Some(v), '\'') if chars.peek() == Some(&'\'') => {
                chars.next();
                v.push('\'');
            }
            (Some(_), '\'') => out.extend(value.take()),
            (Some(v), c) => v.push(c),
            _ => {}
        }
    }
    out
}

/// `name, "Other" DESC` as sort keys; `None` when it is not a list of the table's columns.
pub fn parse_order_by(text: &str, names: &[String]) -> Option<Vec<SortKey>> {
    if text.trim().is_empty() {
        return Some(vec![]);
    }
    text.split(',')
        .map(|part| {
            let part = part.trim();
            let (name, descending) = match part.rsplit_once(char::is_whitespace) {
                Some((n, d)) if d.eq_ignore_ascii_case("desc") => (n.trim(), true),
                Some((n, d)) if d.eq_ignore_ascii_case("asc") => (n.trim(), false),
                _ => (part, false),
            };
            let bare = name.trim_matches(|c| matches!(c, '"' | '`' | '[' | ']'));
            let found = names.iter().find(|n| *n == bare).or_else(|| names.iter().find(|n| n.eq_ignore_ascii_case(bare)))?;
            Some(SortKey { column: found.clone(), descending })
        })
        .collect()
}

pub fn order_text(sort: &[SortKey]) -> String {
    sort.iter().map(|k| format!("{}{}", k.column, if k.descending { " DESC" } else { "" })).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ide_db::TableDetails;

    fn column(name: &str, ty: &str, primary_key: bool) -> ColumnInfo {
        ColumnInfo { name: name.into(), data_type: ty.into(), nullable: !primary_key, default: None, primary_key, comment: None, default_constraint: None }
    }

    pub fn result(cols: &[(&str, &str)], rows: Vec<Vec<Cell>>) -> QueryResult {
        QueryResult {
            statement: String::new(),
            columns: cols.iter().map(|(n, t)| ide_db::conn::ResultColumn { name: (*n).into(), type_name: (*t).into() }).collect(),
            rows,
            affected: None,
            has_more: false,
            elapsed_ms: 0.0,
            execution_ms: 0.0,
            truncated: vec![],
        }
    }

    fn page() -> Page {
        let s = |v: &str| Some(v.to_owned());
        let cols = [("id", "int4"), ("payload", "json"), ("ratio", "float"), ("name", "text")];
        let rows = vec![vec![s("1"), s("{}"), s("1.1"), None], vec![s("2"), None, None, s("b")]];
        let details = TableDetails { columns: cols.iter().map(|(n, t)| column(n, t, *n == "id")).collect(), ..Default::default() };
        Page::table(TablePage { result: result(&cols, rows), details, offset: 0.0 }, 0)
    }

    #[test]
    fn edits_become_statements() {
        let mut p = page();
        p.set(0, 3, Some("x".into()));
        p.set(0, 1, Some("[]".into()));
        // Setting the stored value again is no change.
        p.set(1, 3, Some("y".into()));
        p.set(1, 3, Some("b".into()));
        assert!(p.changed(0, 3) && !p.changed(1, 3));
        p.delete_rows(&[1]);
        p.set(1, 3, Some("ignored".into()));
        let r = p.add_row();
        assert_eq!((r, p.is_default(r, 0), p.state(r)), (2, true, RowState::Inserted));
        p.set(r, 0, Some("9".into()));
        p.set(r, 3, None);
        let names = |v: &[CellValue]| v.iter().map(|c| c.column.clone()).collect::<Vec<_>>();
        let e = p.row_edits().unwrap();
        // The key holds the primary key and only comparable old values.
        assert!(matches!(&e[0], DbRowEdit::Delete { key } if names(key) == ["id", "name"]));
        assert!(matches!(&e[1], DbRowEdit::Update { key, values } if names(key) == ["id", "name"] && names(values) == ["payload", "name"]));
        assert!(matches!(&e[2], DbRowEdit::Insert { values } if names(values) == ["id", "name"] && values[1].value.is_none()));
        p.revert_rows(&[0, 1, 2]);
        assert!(p.edits.is_empty() && p.len() == 2);
    }

    #[test]
    fn local_sort() {
        let s = |v: &str| vec![Some(v.to_owned())];
        let mut p = Page::query(result(&[("n", "")], vec![s("10"), vec![None], s("9"), s("-1.5")]), 0);
        p.sort_local(&[(0, false)]);
        assert_eq!((0..4).map(|r| p.cell(r, 0)).collect::<Vec<_>>(), [Some("-1.5"), Some("9"), Some("10"), None]);
        p.sort_local(&[(0, true)]);
        assert_eq!((p.cell(0, 0), p.cell(3, 0)), (Some("10"), None));
        p.sort_local(&[]);
        assert_eq!(p.cell(1, 0), None);
    }

    #[test]
    fn hidden_and_moved_columns() {
        let mut p = page();
        let names = p.names();
        p.arrange(vec![1, 0]);
        assert_eq!((p.heads()[0].name.as_str(), p.heads().len(), p.names()), (names[1].as_str(), 2, names.clone()));
        let was = p.cell(0, 1).map(str::to_owned);
        assert_eq!(p.named(0, &names[0]).unwrap().map(str::to_owned), was);
        p.set(0, 0, Some("new".into()));
        assert!(p.changed(0, 0) && !p.changed(0, 1));
        assert!(matches!(&p.row_edits().unwrap()[0], DbRowEdit::Update { values, .. } if values[0].column == names[1]));
        assert_eq!(p.extract(0..1, &[0], String::new(), DbDriver::Sqlite).columns[0].name, names[1]);
        // Rows pasted with their header go by name.
        assert_eq!(p.insert_rows(vec![vec![names[1].to_uppercase(), names[0].clone()], vec!["x".into(), "77".into()]], 0), 1);
        let r = p.len() - 1;
        assert_eq!((p.cell(r, 0), p.cell(r, 1)), (Some("x"), Some("77")));
        assert_eq!(p.insert_rows(vec![vec!["y".into(), String::new()]], 0), 1);
        assert_eq!((p.cell(r + 1, 0), p.cell(r + 1, 1), p.is_default(r + 1, 1)), (Some("y"), None, false));
    }

    #[test]
    fn enums() {
        assert_eq!(enum_values("enum('a','it''s','x,y')"), ["a", "it's", "x,y"]);
        assert!(enum_values("varchar(5)").is_empty());
    }

    #[test]
    fn order_by() {
        let names = ["id".to_owned(), "Name".to_owned()];
        let keys = parse_order_by("\"Name\" desc, ID", &names).unwrap();
        assert_eq!(order_text(&keys), "Name DESC, id");
        assert!(parse_order_by("missing", &names).is_none() && parse_order_by("id,,", &names).is_none());
        assert!(parse_order_by(" ", &names).unwrap().is_empty());
    }
}
