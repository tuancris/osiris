//! Completion and history of a table's WHERE and ORDER BY fields.

use super::sqltext::quote_ident;
use ide_db::DbDriver;
use std::collections::BTreeMap;

const KEYWORDS: [&str; 14] = ["AND", "OR", "NOT", "IN", "IS NULL", "IS NOT NULL", "LIKE", "BETWEEN", "EXISTS", "TRUE", "FALSE", "NULL", "SELECT", "FROM"];
const FUNCTIONS: [&str; 7] = ["lower()", "upper()", "coalesce()", "length()", "trim()", "abs()", "count()"];
const ENTRIES: usize = 20;
const TABLES: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Column,
    Keyword,
    Function,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub label: String,
    pub insert: String,
    pub detail: String,
    pub kind: Kind,
}

#[derive(Default)]
pub struct Suggest {
    pub items: Vec<Item>,
    pub sel: usize,
    /// First shown row.
    pub top: usize,
    /// Where the word starts that a choice replaces.
    pub from: usize,
}

pub const ROWS: usize = 10;

impl Suggest {
    pub fn close(&mut self) {
        self.items.clear();
    }
    pub fn step(&mut self, by: isize) {
        let n = self.items.len() as isize;
        if n > 0 {
            self.sel = (self.sel as isize + by).rem_euclid(n) as usize;
            self.top = self.top.clamp((self.sel + 1).saturating_sub(ROWS), self.sel);
        }
    }

    /// Lists what fits the word before the caret; `explicit` (Ctrl+Space) also without one.
    pub fn update(&mut self, text: &str, caret: usize, order: bool, explicit: bool, columns: &[(String, String)], driver: DbDriver) {
        *self = Self::default();
        let before = &text[..caret];
        // Inside a string there is nothing to complete.
        if before.matches('\'').count() % 2 == 1 {
            return;
        }
        let word = |c: char| c.is_alphanumeric() || c == '_';
        self.from = before.char_indices().rev().take_while(|(_, c)| word(*c)).last().map_or(caret, |(i, _)| i);
        let typed = before[self.from..].to_lowercase();
        if typed.is_empty() && !explicit || typed.starts_with(|c: char| c.is_ascii_digit()) {
            return;
        }
        // An opening quote already belongs to the name.
        let quoted = before[..self.from].ends_with(['"', '`', '[']);
        self.from -= usize::from(quoted);
        let column = |(name, ty): &(String, String)| {
            // The ORDER BY field reads plain names too.
            let insert = if order && !quoted { name.clone() } else { quote_ident(name, driver) };
            Item { label: name.clone(), insert, detail: ty.clone(), kind: Kind::Column }
        };
        let (starts, rest): (Vec<_>, Vec<_>) = columns.iter().partition(|(n, _)| n.to_lowercase().starts_with(&typed));
        self.items.extend(starts.into_iter().map(column));
        if !quoted {
            let words: &[&str] = if order { &["ASC", "DESC"] } else { &KEYWORDS };
            let functions: &[&str] = if order { &[] } else { &FUNCTIONS };
            for (list, kind) in [(words, Kind::Keyword), (functions, Kind::Function)] {
                let fits = list.iter().filter(|k| k.to_lowercase().starts_with(&typed));
                self.items.extend(fits.map(|k| Item { label: k.to_string(), insert: k.to_string(), detail: String::new(), kind }));
            }
        }
        self.items.extend(rest.into_iter().filter(|(n, _)| !typed.is_empty() && n.to_lowercase().contains(&typed)).map(column));
        // The whole word is there already.
        if !explicit && matches!(&self.items[..], [i] if i.insert.eq_ignore_ascii_case(&text[self.from..caret])) {
            self.items.clear();
        }
    }
}

type Store = BTreeMap<String, [Vec<String>; 2]>;

/// Recent filters (0) and sort orders (1) per table, newest first, in a file of the app's data.
fn file() -> std::path::PathBuf {
    super::engine::data_dir().join("db-filters.json")
}

fn load() -> Store {
    std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(s: &Store) {
    // A convenience: a full disk only loses the history.
    if let Ok(text) = serde_json::to_vec(s) {
        let _ = std::fs::write(file(), text);
    }
}

pub fn table_key(source: &str, schema: &str, table: &str) -> String {
    [source, schema, table].join("\u{1}")
}

pub fn history(key: &str, order: bool) -> Vec<String> {
    load().remove(key).map(|mut h| std::mem::take(&mut h[usize::from(order)])).unwrap_or_default()
}

pub fn remember(key: &str, order: bool, text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let mut s = load();
    if s.len() >= TABLES && !s.contains_key(key) {
        s.pop_first();
    }
    let list = &mut s.entry(key.to_owned()).or_default()[usize::from(order)];
    if list.first().is_some_and(|t| t == text) {
        return;
    }
    list.retain(|t| t != text);
    list.insert(0, text.to_owned());
    list.truncate(ENTRIES);
    save(&s);
}

pub fn forget(key: &str, order: bool) {
    let mut s = load();
    if let Some(h) = s.get_mut(key) {
        h[usize::from(order)].clear();
        save(&s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(text: &str, order: bool, explicit: bool) -> (usize, Vec<String>) {
        let columns = [("name", "text"), ("Amount Total", "numeric"), ("partner_name", "text")].map(|(a, b)| (a.to_string(), b.to_string()));
        let mut s = Suggest::default();
        s.update(text, text.len(), order, explicit, &columns, DbDriver::Postgres);
        (s.from, s.items.into_iter().map(|i| i.insert).collect())
    }

    #[test]
    fn words() {
        assert_eq!(list("na", false, false), (0, vec!["name".into(), "partner_name".into()]));
        assert_eq!(list("name = 'na", false, true).1, Vec::<String>::new());
        assert_eq!(list("name is", false, false), (5, vec!["IS NULL".into(), "IS NOT NULL".into()]));
        assert_eq!(list("x > 1 and am", false, false), (10, vec!["\"Amount Total\"".into(), "name".into(), "partner_name".into()]));
        assert_eq!(list("\"Am", false, false), (0, vec!["\"Amount Total\"".into(), "name".into(), "partner_name".into()]));
        assert_eq!(list("name d", true, false), (5, vec!["DESC".into()]));
        assert_eq!(list("name", false, false).1.len(), 2);
        assert_eq!(list("", false, false).1.len(), 0);
        assert_eq!(list("", true, true).1.len(), 5);
        assert_eq!(list("a > 12", false, false).1.len(), 0);
    }
}
