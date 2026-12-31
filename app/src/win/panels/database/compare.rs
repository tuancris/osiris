//! Compare Structure: the differences between a source and a target schema (tables, columns, keys,
//! indexes, foreign keys and checks) and the script that makes the chosen parts of the target match
//! the source. Pure functions; nothing here runs a statement.

use super::objects::{self, Kind, Object};
use super::tablesql::{self as sql, Alter, Check, Column, Foreign, Index, Keys};
use ide_db::{DbDriver as D, DbKeyKind, DbReferentialAction as Action, ForeignKey, IndexInfo, TableDetails, TableInfo};
use std::collections::HashSet;

pub type Tables = Vec<(TableInfo, TableDetails)>;

/// `Added`: only in the source, the migration creates it. `Removed`: only in the target, it drops it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Added,
    Removed,
    Changed,
    Same,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Columns,
    Keys,
    Indexes,
    Foreign,
    Checks,
}
pub const GROUPS: [(Group, &str); 5] = [(Group::Columns, "columns"), (Group::Keys, "keys"), (Group::Indexes, "indexes"), (Group::Foreign, "foreign keys"), (Group::Checks, "checks")];

#[derive(Clone, Debug)]
pub struct Item {
    pub group: Group,
    pub name: String,
    pub state: State,
    /// Where it is in the source and target table's columns, indexes, foreign keys or checks.
    source: Option<usize>,
    target: Option<usize>,
    pub detail: String,
    /// What differs: `type`, `nullable`, `default`, `primary key`, `unique`, `columns`, …
    pub changes: Vec<&'static str>,
}
#[derive(Clone, Debug)]
pub struct TableDiff {
    pub name: String,
    pub state: State,
    pub source: Option<usize>,
    pub target: Option<usize>,
    pub items: Vec<Item>,
}
/// A table, or an item of it, by their places in the comparison.
pub type Pick = (usize, Option<usize>);

/// A schema as it is compared.
pub struct Side<'a> {
    pub driver: D,
    pub schema: &'a str,
    pub tables: &'a Tables,
}

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}
/// SQL compared as text: case and spacing count only inside literals, the schema's own name not at all.
fn norm_sql(s: &str, schema: &str) -> String {
    let own = [format!("{}.", schema.to_lowercase()), format!("\"{}\".", schema.to_lowercase())];
    let mut out = String::new();
    for (i, part) in s.trim().split('\'').enumerate() {
        if i > 0 {
            out.push('\'');
        }
        // nextval('public.t_id_seq'::regclass) names the schema inside the literal.
        let name = part.to_lowercase().starts_with(&own[0]) || part.to_lowercase().starts_with(&own[1]);
        if i % 2 == 1 && !name {
            out.push_str(part);
            continue;
        }
        let mut p: String = part.split_whitespace().collect::<Vec<_>>().join(" ");
        if i % 2 == 0 {
            p = p.to_lowercase();
        }
        for o in &own {
            let at = p.to_lowercase();
            if at.starts_with(o.as_str()) {
                p = p[o.len()..].to_owned();
            }
            p = p.replace(&format!(" {o}"), " ").replace(&format!("({o}"), "(");
        }
        out.push_str(&p);
    }
    while out.starts_with('(') && out.ends_with(')') && balanced(&out[1..out.len() - 1]) {
        out = out[1..out.len() - 1].trim().to_owned();
    }
    out
}
fn balanced(s: &str) -> bool {
    let mut depth = 0i32;
    s.chars().all(|c| {
        depth += i32::from(c == '(') - i32::from(c == ')');
        depth >= 0
    }) && depth == 0
}

/// Pairs items: by the first of `keys` that is equal, exactly and then ignoring case.
fn pair<T>(source: &[T], target: &[T], keys: &[&dyn Fn(&T) -> String]) -> Vec<(Option<usize>, Option<usize>)> {
    let mut to: Vec<Option<usize>> = vec![None; source.len()];
    let mut free: HashSet<usize> = (0..target.len()).collect();
    for key in keys {
        for fold in [false, true] {
            let of = |t: &T| if fold { key(t).to_lowercase() } else { key(t) };
            let mut at: std::collections::HashMap<String, Vec<usize>> = Default::default();
            for i in (0..target.len()).rev().filter(|i| free.contains(i)) {
                at.entry(of(&target[i])).or_default().push(i);
            }
            for (i, s) in source.iter().enumerate().filter(|(i, _)| to[*i].is_none()).collect::<Vec<_>>() {
                if let Some(t) = at.get_mut(&of(s)).and_then(Vec::pop) {
                    to[i] = Some(t);
                    free.remove(&t);
                }
            }
        }
    }
    let mut out: Vec<_> = to.into_iter().enumerate().map(|(i, t)| (Some(i), t)).collect();
    out.extend((0..target.len()).filter(|t| free.contains(t)).map(|t| (None, Some(t))));
    out
}

fn state(p: (Option<usize>, Option<usize>), changed: bool) -> State {
    match p {
        (Some(_), None) => State::Added,
        (None, _) => State::Removed,
        _ if changed => State::Changed,
        _ => State::Same,
    }
}

/// What a foreign key links; the table is qualified only when it lies outside the key's own schema.
fn link(k: &ForeignKey, schema: &str) -> String {
    let table = if k.ref_schema.is_empty() || k.ref_schema == schema { k.ref_table.clone() } else { format!("{}.{}", k.ref_schema, k.ref_table) };
    format!("({}) → {table} ({})", k.columns.join(", "), k.ref_columns.join(", "))
}
fn actions(k: &ForeignKey) -> (Action, Action) {
    let plain = |a: Option<Action>| a.unwrap_or(Action::NoAction);
    (plain(k.on_delete), plain(k.on_update))
}
fn is_key(i: &IndexInfo) -> bool {
    i.key.is_some()
}

fn items(s: &TableDetails, t: &TableDetails, from: &Side, to: &Side) -> Vec<Item> {
    let mut out = Vec::new();
    for p in pair(&s.columns, &t.columns, &[&|c| c.name.clone()]) {
        let (a, b) = (p.0.map(|i| &s.columns[i]), p.1.map(|i| &t.columns[i]));
        let text = |c: &ide_db::ColumnInfo| format!("{}{}{}", c.data_type, if c.nullable { "" } else { " not null" }, c.default.as_ref().map(|d| format!(" default {d}")).unwrap_or_default());
        let mut changes = Vec::new();
        let mut detail = a.or(b).map(text).unwrap_or_default();
        if let (Some(a), Some(b)) = (a, b) {
            let default = |c: &ide_db::ColumnInfo, schema| norm_sql(c.default.as_deref().unwrap_or_default(), schema);
            for (differs, name) in [
                (norm(&a.data_type) != norm(&b.data_type), "type"),
                (a.nullable != b.nullable, "nullable"),
                (default(a, from.schema) != default(b, to.schema), "default"),
                (a.primary_key != b.primary_key, "primary key"),
            ] {
                if differs {
                    changes.push(name)
                }
            }
            if !changes.is_empty() {
                detail = format!("{} → {}  ({})", text(b), text(a), changes.join(", "));
            }
        }
        out.push(Item { group: Group::Columns, name: a.or(b).unwrap().name.clone(), state: state(p, !changes.is_empty()), source: p.0, target: p.1, detail, changes });
    }
    // The primary key follows its columns; other keys and indexes pair by name, then by what they hold.
    let text = |i: &IndexInfo| format!("{}({})", if i.unique && !is_key(i) { "unique " } else { "" }, i.columns.join(", "));
    let holds = |i: &IndexInfo| if i.key == Some(DbKeyKind::Primary) { "primary".to_owned() } else { format!("{}{:?}{}", text(i), i.key, i.unique) };
    let name = |i: &IndexInfo| if i.key == Some(DbKeyKind::Primary) { "\0primary".to_owned() } else { i.name.clone() };
    for p in pair(&s.indexes, &t.indexes, &[&name, &holds]) {
        let (a, b) = (p.0.map(|i| &s.indexes[i]), p.1.map(|i| &t.indexes[i]));
        let any = a.or(b).unwrap();
        let mut changes = Vec::new();
        let mut detail = text(any);
        if let (Some(a), Some(b)) = (a, b) {
            if a.unique != b.unique || is_key(a) != is_key(b) {
                changes.push("unique")
            }
            if norm(&a.columns.join(",")) != norm(&b.columns.join(",")) {
                changes.push("columns")
            }
            if !changes.is_empty() {
                detail = format!("{} → {}", text(b), text(a));
            }
        }
        // The columns already say which tables have a primary key.
        let own = any.key == Some(DbKeyKind::Primary);
        out.push(Item { group: if is_key(any) { Group::Keys } else { Group::Indexes }, name: if own { format!("{} (primary)", any.name) } else { any.name.clone() }, state: state(p, !changes.is_empty()), source: p.0, target: p.1, detail, changes });
    }
    // Foreign keys often have no name of their own: they pair by what they link.
    let from_key = |k: &ForeignKey| link(k, if s.foreign_keys.iter().any(|x| std::ptr::eq(x, k)) { from.schema } else { to.schema });
    for p in pair(&s.foreign_keys, &t.foreign_keys, &[&from_key]) {
        let (a, b) = (p.0.map(|i| &s.foreign_keys[i]), p.1.map(|i| &t.foreign_keys[i]));
        let any = a.or(b).unwrap();
        let mut changes = Vec::new();
        if let (Some(a), Some(b)) = (a, b) {
            if actions(a).0 != actions(b).0 {
                changes.push("on delete")
            }
            if actions(a).1 != actions(b).1 {
                changes.push("on update")
            }
        }
        let rules = |k: &ForeignKey| [sql::action_sql("delete", actions(k).0), sql::action_sql("update", actions(k).1)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        let detail = match (a, b) {
            (Some(a), Some(b)) if !changes.is_empty() => {
                let plain = |s: String| if s.is_empty() { "no action".into() } else { s };
                format!("{} → {}", plain(rules(b)), plain(rules(a)))
            }
            _ => rules(any),
        };
        out.push(Item { group: Group::Foreign, name: from_key(any), state: state(p, !changes.is_empty()), source: p.0, target: p.1, detail, changes });
    }
    let ours = |c: &ide_db::CheckInfo| norm_sql(&c.expression, if s.checks.iter().any(|x| std::ptr::eq(x, c)) { from.schema } else { to.schema });
    for p in pair(&s.checks, &t.checks, &[&|c| c.name.clone(), &ours]) {
        let (a, b) = (p.0.map(|i| &s.checks[i]), p.1.map(|i| &t.checks[i]));
        let any = a.or(b).unwrap();
        let changed = a.zip(b).is_some_and(|(a, b)| ours(a) != ours(b));
        let detail = match (a, b) {
            (Some(a), Some(b)) if changed => format!("{} → {}", b.expression, a.expression),
            _ => any.expression.clone(),
        };
        out.push(Item { group: Group::Checks, name: any.name.clone(), state: state(p, changed), source: p.0, target: p.1, detail, changes: if changed { vec!["condition"] } else { vec![] } });
    }
    out
}

pub fn diff(source: &Side, target: &Side) -> Vec<TableDiff> {
    let none = TableDetails::default();
    let mut out: Vec<TableDiff> = pair(source.tables, target.tables, &[&|t: &(TableInfo, TableDetails)| t.0.name.clone()])
        .into_iter()
        .map(|p| {
            let (a, b) = (p.0.map(|i| &source.tables[i]), p.1.map(|i| &target.tables[i]));
            let items = items(a.map_or(&none, |t| &t.1), b.map_or(&none, |t| &t.1), source, target);
            let changed = items.iter().any(|i| i.state != State::Same);
            TableDiff { name: a.or(b).unwrap().0.name.clone(), state: state(p, changed), source: p.0, target: p.1, items }
        })
        .collect();
    out.sort_by_cached_key(|t| t.name.to_lowercase());
    out
}

/// Every difference: what a migration takes over at first.
pub fn differences(diffs: &[TableDiff]) -> HashSet<Pick> {
    let mut out = HashSet::new();
    for (i, t) in diffs.iter().enumerate().filter(|(_, t)| t.state != State::Same) {
        out.insert((i, None));
        out.extend(t.items.iter().enumerate().filter(|(_, x)| x.state != State::Same).map(|(k, _)| (i, Some(k))));
    }
    out
}

/// A foreign key of the source as the target gets it.
fn foreign(k: &ForeignKey, table: &str, from: &str, to: &str) -> Foreign {
    let mut f = Foreign::of(k, 0);
    f.original = None;
    if f.ref_schema.is_empty() || f.ref_schema == from {
        f.ref_schema = to.to_owned();
    }
    if f.name.is_empty() {
        f.name = format!("{table}_{}_fk", k.columns.join("_"));
    }
    f
}
fn index(i: &IndexInfo, table: &str) -> Option<Index> {
    let mut x = Index::of(i, 0)?;
    x.original = None;
    // SQLite's names of its own cannot be given to an index.
    if x.name.starts_with("sqlite_autoindex") {
        x.name = format!("{table}_{}_key", i.columns.join("_"));
    }
    Some(x)
}
/// A column of the source as new in the target. A PostgreSQL `serial` counts with a sequence of
/// the source, which the target has to make for itself.
fn column(c: &ide_db::ColumnInfo, driver: D, from: &str, to: &str) -> Column {
    let mut n = Column::of(c, 0);
    n.original = None;
    n.default = moved(&n.default, from, to);
    if driver == D::Postgres && n.default.starts_with("nextval(") {
        let serial = match c.data_type.as_str() {
            "integer" => "serial",
            "bigint" => "bigserial",
            "smallint" => "smallserial",
            _ => return n,
        };
        (n.data_type, n.default) = (serial.into(), String::new());
    }
    n
}
/// An expression of the source schema in the target schema.
fn moved(s: &str, from: &str, to: &str) -> String {
    if from.is_empty() || from == to {
        return s.to_owned();
    }
    let mut out = String::new();
    let mut rest = s;
    // `from.` where a name starts.
    while let Some(i) = rest.find(&format!("{from}.")) {
        let starts = rest[..i].chars().next_back().is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '.' || c == '"'));
        out.push_str(&rest[..i]);
        out.push_str(if starts { to } else { from });
        out.push('.');
        rest = &rest[i + from.len() + 1..];
    }
    out + rest
}

/// `create table` of a source table for schema `to`, and what comes after all tables are there.
fn create(d: D, name: &str, t: &TableDetails, from: &str, to: &str) -> (Vec<String>, Vec<String>) {
    let columns: Vec<Column> = t.columns.iter().map(|c| column(c, d, from, to)).collect();
    let mut keys = Keys { indexes: t.indexes.iter().filter_map(|i| index(i, name)).collect(), ..Default::default() };
    keys.checks = t.checks.iter().map(|c| Check { original: None, expression: moved(&c.expression, from, to), ..Check::of(c, 0) }).collect();
    let links: Vec<Foreign> = t.foreign_keys.iter().map(|k| foreign(k, name, from, to)).collect();
    let mut inside = Vec::new();
    if d == D::Sqlite {
        // It has no `alter table … add constraint`: they belong into the table.
        let list = |c: &[String]| c.iter().map(|c| super::sqltext::quote_ident(c, d)).collect::<Vec<_>>().join(", ");
        inside.extend(keys.indexes.iter().filter(|i| i.constraint).map(|i| format!("    unique ({})", list(&i.columns))));
        keys.indexes.retain(|i| !i.constraint);
        inside.extend(links.iter().map(|k| {
            let rules: String = [sql::action_sql("delete", k.on_delete), sql::action_sql("update", k.on_update)].iter().filter(|r| !r.is_empty()).map(|r| format!(" {r}")).collect();
            format!("    foreign key ({}) references {} ({}){rules}", list(&k.columns), super::sqltext::quote_ident(&k.ref_table, d), list(&k.ref_columns))
        }));
    }
    let mut out = sql::create_table(d, to, name, &columns, t.comment.as_deref().unwrap_or_default(), &keys);
    if !inside.is_empty()
        && let Some(open) = out[0].strip_suffix("\n)")
    {
        out[0] = format!("{open},\n{}\n)", inside.join(",\n"));
    }
    let after = if sql::support(d).foreign { links.iter().map(|k| sql::add_foreign(d, to, name, k)).collect() } else { vec![] };
    (out, after)
}

/// The definition of a table as this comparison sees it, for reading.
pub fn ddl(side: &Side, table: usize) -> String {
    let (info, t) = &side.tables[table];
    let (mut a, b) = create(side.driver, &info.name, t, side.schema, side.schema);
    a.extend(b);
    // One column per line; what the engines write differently for the same thing is as they say it.
    script(&a.into_iter().map(Step::Sql).collect::<Vec<_>>())
}

enum Step {
    Sql(String),
    /// Something to do by hand.
    Note(String),
}
fn script(steps: &[Step]) -> String {
    steps
        .iter()
        .map(|s| match s {
            Step::Sql(s) => format!("{s};\n"),
            Step::Note(s) => format!("-- {s}\n"),
        })
        .collect()
}

/// The script that makes the picked differences of the target match the source: foreign keys go
/// first and come last, so that tables and keys can change in between.
pub fn migration(source: &Side, target: &Side, diffs: &[TableDiff], picked: &HashSet<Pick>) -> String {
    let d = target.driver;
    let (from, to) = (source.schema, target.schema);
    let (mut first, mut drops, mut tables, mut last) = (vec![], vec![], vec![], vec![]);
    let alter = |name: &str, columns: &[Column], keys: &Keys| -> Vec<Step> { sql::alter_table(d, &Alter { schema: to, table: name, name, columns, comment: ("", ""), keys, properties: None }).into_iter().map(Step::Sql).collect() };
    for (n, t) in diffs.iter().enumerate() {
        if t.state == State::Same {
            continue;
        }
        let place = super::sqltext::qualified(to, &t.name, d);
        let (Some(theirs), Some(ours)) = (t.target, t.source) else {
            if !picked.contains(&(n, None)) {
                continue;
            }
            if let Some(s) = t.source {
                let (a, b) = create(d, &t.name, &source.tables[s].1, from, to);
                tables.extend(a.into_iter().map(Step::Sql));
                last.extend(b.into_iter().map(Step::Sql));
            } else if let Some(old) = t.target {
                // Dropped tables may reference each other.
                if sql::support(d).foreign {
                    for k in &target.tables[old].1.foreign_keys {
                        if let Some(name) = &k.name {
                            first.push(Step::Sql(sql::drop_foreign(d, to, &t.name, name)))
                        }
                    }
                }
                drops.push(Step::Sql(objects::drop(d, &Object { kind: Kind::Table, schema: to.into(), table: t.name.clone(), name: t.name.clone(), arguments: String::new() }, &objects::DropOptions::default())));
            }
            continue;
        };
        let (s, old) = (&source.tables[ours].1, &target.tables[theirs].1);
        // The table's name is the target's own: names pair ignoring case.
        let name = &target.tables[theirs].0.name;
        let mut columns: Vec<Column> = old.columns.iter().enumerate().map(|(i, c)| Column::of(c, i as u32)).collect();
        let mut keys = Keys { primary: old.indexes.iter().find(|i| i.key == Some(DbKeyKind::Primary)).map(|i| i.name.clone()), ..Default::default() };
        let mut gone = Keys::default();
        for (_, x) in t.items.iter().enumerate().filter(|(k, x)| x.state != State::Same && picked.contains(&(n, Some(*k)))) {
            let by_hand = |what: &str| Step::Note(format!("{} {} of {place} has to be changed by hand", what, x.name));
            match x.group {
                Group::Columns => match (x.source, x.target) {
                    (Some(a), None) => columns.push(Column { key: columns.len() as u32 + 1000, ..column(&s.columns[a], d, from, to) }),
                    (None, Some(b)) => columns[b].dropped = true,
                    (Some(a), Some(b)) => {
                        let new = &s.columns[a];
                        if d == D::Sqlite {
                            tables.push(Step::Note(format!("SQLite cannot alter {place}.{} ({}): rebuild the table", x.name, x.changes.join(", "))));
                            continue;
                        }
                        let c = &mut columns[b];
                        if x.changes.contains(&"type") {
                            c.data_type = new.data_type.clone();
                        }
                        c.not_null = !new.nullable;
                        if x.changes.contains(&"default") {
                            c.default = moved(new.default.as_deref().unwrap_or_default(), from, to);
                        }
                        c.primary = new.primary_key;
                    }
                    _ => {}
                },
                Group::Keys | Group::Indexes => {
                    // The primary key goes with its columns' flags.
                    if let Some(b) = x.target.and_then(|b| Index::of(&old.indexes[b], b as u32)) {
                        if sql::can_alter_index(d, &b) { keys.indexes.push(Index { dropped: true, ..b }) } else { tables.push(by_hand("key")) }
                    }
                    if let Some(mut a) = x.source.and_then(|a| index(&s.indexes[a], name)) {
                        // A unique index does a unique key's work where a key cannot be added.
                        a.constraint &= sql::support(d).unique;
                        if sql::can_alter_index(d, &a) { keys.indexes.push(a) } else { tables.push(by_hand("index")) }
                    }
                }
                Group::Foreign => {
                    if let Some(b) = x.target.map(|b| Foreign::of(&old.foreign_keys[b], b as u32)) {
                        if sql::can_alter_foreign(d, &b) { gone.foreign.push(Foreign { dropped: true, ..b }) } else { first.push(by_hand("foreign key")) }
                    }
                    if let Some(a) = x.source.map(|a| foreign(&s.foreign_keys[a], name, from, to)) {
                        if sql::support(d).foreign { last.push(Step::Sql(sql::add_foreign(d, to, name, &a))) } else if x.target.is_none() { last.push(by_hand("foreign key")) }
                    }
                }
                Group::Checks => {
                    if !sql::support(d).check {
                        tables.push(by_hand("check"));
                        continue;
                    }
                    if let Some(b) = x.target {
                        keys.checks.push(Check { dropped: true, ..Check::of(&old.checks[b], b as u32) })
                    }
                    if let Some(a) = x.source {
                        let c = &s.checks[a];
                        keys.checks.push(Check { key: a as u32 + 1000, original: None, expression: moved(&c.expression, from, to), ..Check::of(c, 0) })
                    }
                }
            }
        }
        if !gone.foreign.is_empty() {
            let as_is: Vec<Column> = old.columns.iter().enumerate().map(|(i, c)| Column::of(c, i as u32)).collect();
            first.extend(alter(name, &as_is, &gone));
        }
        tables.extend(alter(name, &columns, &keys));
    }
    first.extend(drops);
    first.extend(tables);
    first.extend(last);
    script(&first)
}

/// The rows of two texts next to each other: equal lines level, the others marked.
pub fn aligned(a: &str, b: &str) -> Vec<(Option<String>, Option<String>, bool)> {
    let (a, b): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
    // The longest common subsequence; a table has some hundred lines at most.
    let mut best = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            best[i][j] = if a[i] == b[j] { best[i + 1][j + 1] + 1 } else { best[i + 1][j].max(best[i][j + 1]) };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out: Vec<(Option<String>, Option<String>, bool)> = Vec::new();
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let flush = |out: &mut Vec<_>, l: &mut Vec<String>, r: &mut Vec<String>| {
        for k in 0..l.len().max(r.len()) {
            out.push((l.get(k).cloned(), r.get(k).cloned(), true));
        }
        l.clear();
        r.clear();
    };
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            flush(&mut out, &mut left, &mut right);
            out.push((Some(a[i].into()), Some(b[j].into()), false));
            (i, j) = (i + 1, j + 1);
        } else if j >= b.len() || i < a.len() && best[i + 1][j] >= best[i][j + 1] {
            left.push(a[i].to_owned());
            i += 1;
        } else {
            right.push(b[j].to_owned());
            j += 1;
        }
    }
    flush(&mut out, &mut left, &mut right);
    out
}

#[cfg(test)]
#[path = "tests/compare.rs"]
mod tests;
