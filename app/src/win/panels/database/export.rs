//! Text formats of a result: the Copy as menu and the Export Data dialog, and the figures of the
//! Aggregates panel. Pure functions.

use super::grid::numeric_type;
use super::sqltext::{insert_statements, quote_ident, sql_literal, tsv};
use ide_db::DbDriver;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Csv,
    Tsv,
    Json,
    Inserts,
    Updates,
    Deletes,
    Where,
    Markdown,
    OneRow,
}

impl Format {
    pub const ALL: [Format; 9] =
        [Self::Csv, Self::Tsv, Self::Json, Self::Inserts, Self::Updates, Self::Deletes, Self::Where, Self::Markdown, Self::OneRow];
    pub fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Tsv => "TSV",
            Self::Json => "JSON",
            Self::Inserts => "SQL Inserts",
            Self::Updates => "SQL Updates",
            Self::Deletes => "SQL Deletes",
            Self::OneRow => "One-Row",
            Self::Where => "Where Clause",
            Self::Markdown => "Markdown",
        }
    }
    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Tsv => "tsv",
            Self::Json => "json",
            Self::Inserts | Self::Updates | Self::Deletes | Self::Where => "sql",
            Self::OneRow => "txt",
            Self::Markdown => "md",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Column {
    pub name: String,
    pub type_name: String,
    pub key: bool,
}

/// How CSV is written. Excel needs the mark to read UTF-8, and in many countries a semicolon.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CsvStyle {
    pub separator: char,
    pub quote_all: bool,
    /// Files start with a UTF-8 byte order mark.
    pub bom: bool,
}

impl Default for CsvStyle {
    fn default() -> Self {
        Self { separator: ',', quote_all: false, bom: false }
    }
}

impl CsvStyle {
    /// As stored: the separator, then a letter per option.
    pub fn load(text: &str) -> Self {
        let mut c = text.chars();
        Self { separator: c.next().filter(|c| matches!(c, ',' | ';' | '|')).unwrap_or(','), quote_all: text.contains('q'), bom: text.contains('b') }
    }
    pub fn store(self) -> String {
        format!("{}{}{}", self.separator, if self.quote_all { "q" } else { "" }, if self.bom { "b" } else { "" })
    }
    fn line(self, cells: impl Iterator<Item = Option<String>>) -> String {
        let field = |v: Option<String>| match v {
            None => String::new(),
            Some(s) if self.quote_all || s.contains([self.separator, '\n', '\r', '"']) || s.starts_with(' ') || s.ends_with(' ') => format!("\"{}\"", s.replace('"', "\"\"")),
            Some(s) => s,
        };
        cells.map(field).collect::<Vec<_>>().join(&self.separator.to_string())
    }
}

/// What is copied or exported.
#[derive(Clone, Debug)]
pub struct Table {
    /// Qualified and quoted, as the SQL formats write it.
    pub target: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Option<String>>>,
    pub driver: DbDriver,
    pub csv: CsvStyle,
}

fn json_cell(v: &Option<String>, numeric: bool) -> String {
    match v {
        None => "null".into(),
        // The digits stay as they are: a round trip through f64 would change a long number.
        Some(s) if numeric && serde_json::from_str::<serde_json::Number>(s).is_ok() => s.clone(),
        Some(s) => serde_json::to_string(s).unwrap_or_default(),
    }
}

impl Table {
    /// The columns identifying a row: the primary key, else all of them.
    fn keys(&self) -> Vec<usize> {
        let keys: Vec<usize> = (0..self.columns.len()).filter(|i| self.columns[*i].key).collect();
        if keys.is_empty() { (0..self.columns.len()).collect() } else { keys }
    }

    fn condition(&self, row: &[Option<String>], cols: &[usize]) -> String {
        cols.iter()
            .map(|&i| {
                let name = quote_ident(&self.columns[i].name, self.driver);
                match &row[i] {
                    None => format!("{name} IS NULL"),
                    v => format!("{name} = {}", sql_literal(v, &self.columns[i].type_name)),
                }
            })
            .collect::<Vec<_>>()
            .join(" AND ")
    }

    pub fn text(&self, format: Format, header: bool) -> String {
        let names: Vec<String> = self.columns.iter().map(|c| c.name.clone()).collect();
        let rows: Vec<&[Option<String>]> = self.rows.iter().map(Vec::as_slice).collect();
        match format {
            Format::Tsv => tsv(header.then_some(&names[..]), &rows),
            Format::Csv => {
                let head = header.then(|| self.csv.line(names.iter().cloned().map(Some)));
                head.into_iter().chain(rows.iter().map(|r| self.csv.line(r.iter().cloned()))).collect::<Vec<_>>().join("\r\n")
            }
            // Every value after the other, as for an IN list.
            Format::OneRow => rows.iter().flat_map(|r| r.iter().enumerate()).map(|(i, v)| sql_literal(v, &self.columns[i].type_name)).collect::<Vec<_>>().join(", "),
            Format::Deletes => {
                let keys = self.keys();
                rows.iter().map(|r| format!("DELETE FROM {} WHERE {};", self.target, self.condition(r, &keys))).collect::<Vec<_>>().join("\n")
            }
            Format::Json => {
                if rows.is_empty() {
                    return "[]".into();
                }
                let keys: Vec<String> = names.iter().map(|n| serde_json::to_string(n).unwrap_or_default()).collect();
                let numeric: Vec<bool> = self.columns.iter().map(|c| numeric_type(&c.type_name)).collect();
                let objects: Vec<String> = rows
                    .iter()
                    .map(|r| {
                        let cells: Vec<String> =
                            r.iter().enumerate().map(|(i, v)| format!("    {}: {}", keys[i], json_cell(v, numeric[i]))).collect();
                        format!("  {{\n{}\n  }}", cells.join(",\n"))
                    })
                    .collect();
                format!("[\n{}\n]", objects.join(",\n"))
            }
            Format::Inserts => {
                let cols: Vec<(String, String)> = self.columns.iter().map(|c| (c.name.clone(), c.type_name.clone())).collect();
                insert_statements(&self.target, &cols, &rows, self.driver)
            }
            Format::Updates => {
                let keys = self.keys();
                let all = keys.len() == self.columns.len();
                rows.iter()
                    .map(|r| {
                        let set: Vec<String> = (0..self.columns.len())
                            .filter(|i| all || !keys.contains(i))
                            .map(|i| {
                                let c = &self.columns[i];
                                format!("{} = {}", quote_ident(&c.name, self.driver), sql_literal(&r[i], &c.type_name))
                            })
                            .collect();
                        format!("UPDATE {} SET {} WHERE {};", self.target, set.join(", "), self.condition(r, &keys))
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            Format::Where => self.where_clause(),
            Format::Markdown => {
                let line = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
                let cell = |s: &str| s.replace('|', "\\|").replace("\r\n", " ").replace(['\r', '\n'], " ");
                let mut out = vec![
                    line(names.iter().map(|n| cell(n)).collect()),
                    line(self.columns.iter().map(|c| if numeric_type(&c.type_name) { "--:".into() } else { "---".into() }).collect()),
                ];
                out.extend(rows.iter().map(|r| line(r.iter().map(|v| cell(v.as_deref().unwrap_or(""))).collect())));
                out.join("\n")
            }
        }
    }

    /// A condition matching the rows: `IN` for a single column, else one group per row.
    pub fn where_clause(&self) -> String {
        if self.rows.is_empty() || self.columns.is_empty() {
            return String::new();
        }
        if self.columns.len() == 1 {
            let c = &self.columns[0];
            let name = quote_ident(&c.name, self.driver);
            let mut values: Vec<String> = Vec::new();
            for r in &self.rows {
                let v = sql_literal(&r[0], &c.type_name);
                if r[0].is_some() && !values.contains(&v) {
                    values.push(v);
                }
            }
            let null = self.rows.iter().any(|r| r[0].is_none());
            let mut parts = match values.len() {
                0 => vec![],
                1 => vec![format!("{name} = {}", values[0])],
                _ => vec![format!("{name} IN ({})", values.join(", "))],
            };
            if null {
                parts.push(format!("{name} IS NULL"));
            }
            return format!("WHERE {}", parts.join(" OR "));
        }
        let keys = self.keys();
        let each: Vec<String> = self.rows.iter().map(|r| self.condition(r, &keys)).collect();
        if each.len() == 1 {
            format!("WHERE {}", each[0])
        } else {
            format!("WHERE {}", each.iter().map(|c| format!("({c})")).collect::<Vec<_>>().join(" OR "))
        }
    }
}

/// The Aggregates panel: (name, value).
pub fn aggregates<'a>(cells: impl Iterator<Item = Option<&'a str>>) -> Vec<(&'static str, String)> {
    let (mut count, mut nulls) = (0usize, 0usize);
    let mut distinct = std::collections::HashSet::new();
    let mut numbers = Vec::new();
    let mut all_numbers = true;
    for c in cells {
        count += 1;
        match c {
            None => nulls += 1,
            Some(s) => {
                distinct.insert(s);
                match s.trim().parse::<f64>().ok().filter(|n| n.is_finite()) {
                    Some(n) => numbers.push(n),
                    None => all_numbers = false,
                }
            }
        }
    }
    let mut out = vec![("Count", count.to_string()), ("Not null", (count - nulls).to_string()), ("Unique", distinct.len().to_string())];
    if all_numbers && !numbers.is_empty() {
        let n = numbers.len() as f64;
        let sum: f64 = numbers.iter().sum();
        let mean = sum / n;
        let mut sorted = numbers.clone();
        sorted.sort_by(f64::total_cmp);
        let mid = sorted.len() / 2;
        let median = if sorted.len() % 2 == 1 { sorted[mid] } else { (sorted[mid - 1] + sorted[mid]) / 2.0 };
        let show = |v: f64| {
            let s = format!("{v:.6}");
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        };
        out.extend([
            ("Sum", show(sum)),
            ("Average", show(mean)),
            ("Min", show(sorted[0])),
            ("Max", show(sorted[sorted.len() - 1])),
            ("Median", show(median)),
        ]);
    }
    out
}

/// Rows of clipboard text for a paste into the grid (TSV with quoted fields).
pub fn parse_tsv(text: &str) -> Vec<Vec<String>> {
    let text = text.strip_suffix("\r\n").or_else(|| text.strip_suffix('\n')).unwrap_or(text);
    let mut rows = vec![vec![String::new()]];
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    let mut start = true;
    while let Some(c) = chars.next() {
        let cell = rows.last_mut().and_then(|r| r.last_mut()).expect("a cell");
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    cell.push('"');
                }
                '"' => quoted = false,
                c => cell.push(c),
            }
            continue;
        }
        match c {
            '"' if start => quoted = true,
            '\t' => rows.last_mut().expect("a row").push(String::new()),
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' => rows.push(vec![String::new()]),
            c => cell.push(c),
        }
        start = matches!(c, '\t' | '\n');
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Table {
        let col = |n: &str, t: &str, key| Column { name: n.into(), type_name: t.into(), key };
        Table {
            target: "public.res_partner".into(),
            columns: vec![col("id", "int4", true), col("name", "varchar", false), col("ref", "text", false)],
            rows: vec![
                vec![Some("12345678901234567890".into()), Some("O'Neil | \"x\"".into()), None],
                vec![Some("7".into()), Some("a,b\nc".into()), Some("r".into())],
            ],
            driver: DbDriver::Postgres, csv: CsvStyle::default(),
        }
    }

    #[test]
    fn formats() {
        let t = table();
        assert_eq!(t.text(Format::Tsv, false), "12345678901234567890\t\"O'Neil | \"\"x\"\"\"\t\n7\t\"a,b\nc\"\tr");
        assert!(t.text(Format::Csv, true).starts_with("id,name,ref\r\n12345678901234567890,"));
        assert!(t.text(Format::Csv, false).starts_with("12345678901234567890,"));
        let json = t.text(Format::Json, true);
        assert!(json.contains("\"id\": 12345678901234567890,") && json.contains("\"ref\": null"));
        assert_eq!(serde_json::from_str::<serde_json::Value>(&json).unwrap()[1]["name"], "a,b\nc");
        assert!(t.text(Format::Inserts, true).starts_with("INSERT INTO public.res_partner (id, name, ref) VALUES (12345678901234567890, 'O''Neil | \"x\"', NULL);"));
        assert!(t.text(Format::Updates, true).ends_with("UPDATE public.res_partner SET name = 'a,b\nc', ref = 'r' WHERE id = 7;"));
        assert_eq!(t.where_clause(), "WHERE (id = 12345678901234567890) OR (id = 7)");
        assert!(t.text(Format::Markdown, true).contains("| 7 | a,b c | r |"));
        assert!(t.text(Format::Markdown, true).contains("O'Neil \\| \"x\""));
    }

    #[test]
    fn csv_styles() {
        let mut t = table();
        t.rows = vec![vec![Some("a;b".into()), None]];
        t.columns.truncate(2);
        t.csv = CsvStyle::load(";b");
        assert_eq!(t.csv, CsvStyle { separator: ';', quote_all: false, bom: true });
        assert_eq!(t.text(Format::Csv, false), "\"a;b\";");
        t.csv.quote_all = true;
        assert_eq!((t.text(Format::Csv, false).as_str(), t.csv.store().as_str()), ("\"a;b\";", ";qb"));
        assert_eq!(t.text(Format::OneRow, false), "'a;b', NULL");
    }

    #[test]
    fn single_column_where() {
        let mut t = table();
        t.columns = vec![Column { name: "State".into(), type_name: "text".into(), key: false }];
        t.rows = vec![vec![Some("a".into())], vec![Some("a".into())], vec![None], vec![Some("b".into())]];
        assert_eq!(t.where_clause(), "WHERE \"State\" IN ('a', 'b') OR \"State\" IS NULL");
    }

    #[test]
    fn figures() {
        let a = aggregates([Some("1"), Some("2.5"), None, Some("2.5")].into_iter());
        let get = |k: &str| a.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str());
        assert_eq!((get("Count"), get("Not null"), get("Unique")), (Some("4"), Some("3"), Some("2")));
        assert_eq!((get("Sum"), get("Average"), get("Median")), (Some("6"), Some("2"), Some("2.5")));
        assert_eq!(aggregates([Some("x"), Some("1")].into_iter()).len(), 3);
    }

    #[test]
    fn paste() {
        assert_eq!(parse_tsv("a\tb\r\nc\t\r\n"), [["a", "b"], ["c", ""]]);
        assert_eq!(parse_tsv("\"x\ty\n\"\"z\"\"\"\t5\""), [["x\ty\n\"z\"", "5\""]]);
        assert_eq!(parse_tsv(""), [[""]]);
    }
}
