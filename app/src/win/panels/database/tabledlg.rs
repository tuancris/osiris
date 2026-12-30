//! New Table and Modify Table: columns, keys, foreign keys, indexes and checks on the left, the
//! selected one on the right, table properties and grants on their own tabs, and the SQL below.

use super::dbdialog::{Fetch, Preview, Runner};
use super::dbicons as ic;
use super::explorer::Explorer;
use super::tablesql::{self as sql, Check, Column, Foreign, Index, Keys, Properties};
use crate::icons::{self, Icon};
use crate::win::app::{App, Hit, Tool};
use crate::win::dialogs::ok_cancel;
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::menu::{Action, MenuItem};
use crate::win::panel::Dialog;
use crate::win::ui::TextField;
use ide_core::IdeResult;
use ide_db::{ColumnInfo, DataSource, DbDriver as D, DbManager, DbPersistence, DbReferentialAction, DbTableKind, IndexInfo, TableDetails, TableGrant};
use std::any::Any;
use std::collections::HashSet;
use std::sync::Arc;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const OK: u32 = 1;
const CANCEL: u32 = 2;
const PREVIEW: u32 = 3;
const TABS: u32 = 4;
/// Text fields: `FIELDS + F`.
const FIELDS: u32 = 10;
const TYPE_LIST: u32 = 30;
const REF_LIST: u32 = 31;
const REF_SCHEMA: u32 = 32;
const ON_DELETE: u32 = 33;
const ON_UPDATE: u32 = 34;
const NOT_NULL: u32 = 35;
const PRIMARY: u32 = 36;
const UNIQUE: u32 = 37;
const ENGINE: u32 = 38;
const SPACE: u32 = 39;
const PERSISTENCE: u32 = 40;
const ROW_FORMAT: u32 = 41;
const COMPRESSION: u32 = 42;
const ADD_COLUMN: u32 = 50;
const ADD_UNIQUE: u32 = 51;
const ADD_INDEX: u32 = 52;
const ADD_FOREIGN: u32 = 53;
const ADD_CHECK: u32 = 54;
const REMOVE: u32 = 55;
const LIST: u32 = 56;
const KEYS: u32 = 57;
/// Check boxes of the columns of a key.
const KEY_COLUMN: u32 = 10_000;
/// The referenced column of each column of a foreign key.
const REF_COLUMN: u32 = 20_000;
const ROW: u32 = 30_000;
const PICK: u32 = 500;
const MENU_ROWS: usize = 600;

const ROW_H: f32 = 24.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum F {
    Table,
    Comment,
    Filter,
    Name,
    Type,
    Default,
    ColumnComment,
    Expression,
    RefTable,
    Owner,
    Space,
    Options,
}
const COUNT: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Group {
    Columns,
    Keys,
    Foreign,
    Indexes,
    Checks,
    Triggers,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Row {
    Head(Group),
    Column(u32),
    /// The primary key of the columns as edited.
    Primary,
    Index(u32),
    Foreign(u32),
    Check(u32),
    Trigger(usize),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab {
    Columns,
    Properties,
    Grants,
}

/// A new key names its columns by their drafts, so that renaming a column carries over; `refs`
/// are the referenced columns in the same order. `named`: its name was typed.
struct Keyed<V> {
    draft: V,
    keys: Vec<u32>,
    refs: Vec<String>,
    named: bool,
}
impl<V> Keyed<V> {
    fn of(draft: V) -> Self {
        Self { draft, keys: vec![], refs: vec![], named: true }
    }
}

/// What a menu of the dialog picks.
#[derive(Clone, Copy, PartialEq)]
enum Pick {
    Type,
    RefSchema,
    RefTable,
    RefColumn(usize),
    OnDelete,
    OnUpdate,
    Engine,
    Space,
    Persistence,
    RowFormat,
    Compression,
}

type Loaded = (TableDetails, Vec<TableGrant>);

pub struct TableDialog {
    source: DataSource,
    schema: String,
    /// `None`: New Table.
    table: Option<String>,
    /// The column to select once the table is read, or to add one.
    start: (Option<String>, bool),
    details: Fetch<Loaded>,
    original: Option<TableDetails>,
    grants: Vec<TableGrant>,
    ready: bool,
    columns: Vec<Column>,
    indexes: Vec<Keyed<Index>>,
    foreign: Vec<Keyed<Foreign>>,
    checks: Vec<Check>,
    properties: Properties,
    next: u32,
    selected: Option<Row>,
    closed: HashSet<Group>,
    rows: Vec<Row>,
    tab: Tab,
    schemas: Fetch<Vec<String>>,
    /// Tables of `tables_of`.
    tables: Fetch<Vec<String>>,
    tables_of: String,
    target: Fetch<(Vec<ColumnInfo>, Vec<IndexInfo>)>,
    target_of: (String, String),
    fields: [TextField; COUNT],
    rects: [R; COUNT],
    focus: F,
    scroll: f32,
    keys_scroll: f32,
    list_h: f32,
    show: bool,
    pick: Pick,
    picks: Vec<String>,
    statements: Vec<String>,
    preview: Preview,
    runner: Runner,
    done: bool,
}

/// Opens New Table (`table` is `None`) or Modify Table on a column of it, or with a new column.
pub fn open(a: &mut App, source: DataSource, schema: String, table: Option<String>, column: Option<String>, add: bool) {
    let mut d = TableDialog {
        details: Fetch::default(),
        original: None,
        grants: vec![],
        ready: table.is_none(),
        columns: vec![],
        indexes: vec![],
        foreign: vec![],
        checks: vec![],
        properties: Properties::default(),
        next: 1,
        selected: None,
        closed: HashSet::new(),
        rows: vec![],
        tab: Tab::Columns,
        schemas: Fetch::default(),
        tables: Fetch::default(),
        tables_of: String::new(),
        target: Fetch::default(),
        target_of: Default::default(),
        fields: Default::default(),
        rects: [R::default(); COUNT],
        focus: F::Name,
        scroll: 0.0,
        keys_scroll: 0.0,
        list_h: 0.0,
        show: false,
        pick: Pick::Type,
        picks: vec![],
        statements: vec![],
        preview: Preview::default(),
        runner: Runner::default(),
        done: false,
        start: (column, add),
        source,
        schema,
        table,
    };
    d.fields[F::Filter as usize] = TextField { search_icon: true, bare: true, ..TextField::new("").placeholder("Filter by name or type") };
    for (f, p) in [(F::Default, "expression"), (F::Expression, "condition"), (F::RefTable, "table"), (F::Options, options_hint(d.source.driver))] {
        d.fields[f as usize].placeholder = p.into();
    }
    for f in [F::Type, F::Default, F::Expression, F::Options] {
        d.fields[f as usize].code = true;
    }
    match &d.table {
        Some(t) => {
            d.fields[F::Table as usize].set(t.clone());
            let (id, schema, t, driver) = (d.source.id.clone(), d.schema.clone(), t.clone(), d.source.driver);
            d.details.start(a, move |db: Arc<DbManager>| async move {
                let details = db.table_details(&id, &schema, &t).await?;
                // Reading privileges may itself be refused; the rest still can be edited.
                let grants = if matches!(driver, D::Postgres | D::Mysql) { db.table_grants(&id, &schema, &t).await.unwrap_or_default() } else { vec![] };
                Ok((details, grants))
            });
        }
        None => {
            let key = d.key();
            let first = Column { key, name: "id".into(), data_type: d.first_type(), not_null: true, primary: d.source.driver != D::Clickhouse, ..Column::default() };
            d.columns.push(first);
            d.selected = Some(Row::Column(key));
            d.fields[F::Table as usize].set("table_name");
            d.fields[F::Table as usize].anchor = 0;
            d.fill();
            d.focus = F::Table;
            d.changed();
        }
    }
    a.open_dialog(Box::new(d));
}

fn options_hint(d: D) -> &'static str {
    match d {
        D::Mysql => "key_block_size=8, stats_persistent=1",
        D::Oracle => "pctfree=10, initrans=2",
        _ => "fillfactor=70, autovacuum_enabled=false",
    }
}
fn persistence_word(p: DbPersistence) -> &'static str {
    match p {
        DbPersistence::Permanent => "Permanent",
        DbPersistence::Unlogged => "Unlogged",
        DbPersistence::Temporary => "Temporary",
    }
}
fn list(names: &[String]) -> String {
    format!("({})", names.join(", "))
}

/// Privileges as columns, in the order the SQL standard names them, and who holds them: whether
/// each may be granted on.
fn grant_matrix(grants: &[TableGrant]) -> (Vec<String>, Vec<(String, String, Vec<Option<bool>>)>) {
    const ORDER: [&str; 15] = ["SELECT", "INSERT", "UPDATE", "DELETE", "TRUNCATE", "REFERENCES", "TRIGGER", "MAINTAIN", "INDEX", "ALTER", "CREATE", "DROP", "CREATE VIEW", "SHOW VIEW", "DELETE HISTORY"];
    let mut names: Vec<String> = Vec::new();
    for g in grants {
        if !names.contains(&g.privilege) {
            names.push(g.privilege.clone())
        }
    }
    names.sort_by_key(|p| (ORDER.iter().position(|o| o == p).unwrap_or(ORDER.len()), p.clone()));
    let mut rows: Vec<(String, String, Vec<Option<bool>>)> = Vec::new();
    for g in grants {
        let by = g.grantor.clone().unwrap_or_else(|| "—".into());
        let i = rows.iter().position(|r| r.0 == g.grantee && r.1 == by).unwrap_or_else(|| {
            rows.push((g.grantee.clone(), by, vec![None; names.len()]));
            rows.len() - 1
        });
        let p = names.iter().position(|n| *n == g.privilege).unwrap_or(0);
        rows[i].2[p] = Some(rows[i].2[p].unwrap_or(false) || g.grantable);
    }
    (names, rows)
}

impl TableDialog {
    fn key(&mut self) -> u32 {
        self.next += 1;
        self.next
    }
    fn driver(&self) -> D {
        self.source.driver
    }
    fn first_type(&self) -> String {
        sql::types(self.driver()).first().copied().unwrap_or("integer").into()
    }
    fn text(&self, f: F) -> &str {
        &self.fields[f as usize].text
    }
    fn set(&mut self, f: F, s: impl Into<String>) {
        self.fields[f as usize].set(s)
    }

    /// The table was read: its drafts.
    fn loaded(&mut self, (t, grants): Loaded) {
        for c in &t.columns {
            let k = self.key();
            self.columns.push(Column::of(c, k));
        }
        for i in &t.indexes {
            let k = self.key();
            self.indexes.extend(Index::of(i, k).map(Keyed::of));
        }
        for f in &t.foreign_keys {
            let k = self.key();
            self.foreign.push(Keyed::of(Foreign::of(f, k)));
        }
        for c in &t.checks {
            let k = self.key();
            self.checks.push(Check::of(c, k));
        }
        self.properties = Properties::of(&t);
        self.set(F::Comment, t.comment.clone().unwrap_or_default());
        self.set(F::Owner, self.properties.owner.clone());
        self.set(F::Space, self.properties.tablespace.clone());
        self.set(F::Options, self.properties.options.clone());
        self.grants = grants;
        self.original = Some(t);
        self.ready = true;
        let (column, add) = std::mem::take(&mut self.start);
        if add {
            return self.add_column();
        }
        let c = self.columns.iter().find(|c| Some(&c.name) == column.as_ref()).or(self.columns.first());
        if let Some(k) = c.map(|c| c.key) {
            self.select(Row::Column(k))
        }
        self.changed();
    }

    // -------------------------------------------------------- the drafts

    fn column(&self) -> Option<usize> {
        let Some(Row::Column(k)) = self.selected else { return None };
        self.columns.iter().position(|c| c.key == k)
    }
    fn index(&self) -> Option<usize> {
        let Some(Row::Index(k)) = self.selected else { return None };
        self.indexes.iter().position(|c| c.draft.key == k)
    }
    fn fk(&self) -> Option<usize> {
        let Some(Row::Foreign(k)) = self.selected else { return None };
        self.foreign.iter().position(|c| c.draft.key == k)
    }
    fn check(&self) -> Option<usize> {
        let Some(Row::Check(k)) = self.selected else { return None };
        self.checks.iter().position(|c| c.key == k)
    }

    /// Names the columns of new keys as the columns are named now; one that was dropped drops out.
    fn resolve(&mut self) {
        let name = |k: &u32| self.columns.iter().find(|c| c.key == *k && c.live()).map(|c| c.name.trim().to_owned());
        for i in self.indexes.iter_mut().filter(|i| i.draft.original.is_none()) {
            i.draft.columns = i.keys.iter().filter_map(name).collect();
        }
        for f in self.foreign.iter_mut().filter(|f| f.draft.original.is_none()) {
            let pairs: Vec<(String, String)> = f.keys.iter().enumerate().filter_map(|(i, k)| Some((name(k)?, f.refs.get(i).cloned().unwrap_or_default()))).collect();
            (f.draft.columns, f.draft.ref_columns) = pairs.into_iter().unzip();
        }
    }

    /// A draft changed: the statements and the list follow.
    fn changed(&mut self) {
        self.resolve();
        let keys = Keys {
            primary: self.original.as_ref().and_then(|t| t.indexes.iter().find(|i| i.key == Some(ide_db::DbKeyKind::Primary))).map(|i| i.name.clone()),
            indexes: self.indexes.iter().map(|i| i.draft.clone()).collect(),
            foreign: self.foreign.iter().map(|i| i.draft.clone()).collect(),
            checks: self.checks.clone(),
        };
        let (d, name) = (self.driver(), self.text(F::Table).trim().to_owned());
        self.statements = match (&self.table, &self.original) {
            (Some(t), Some(o)) => {
                let before = Properties::of(o);
                let change = sql::Alter {
                    schema: &self.schema,
                    table: t,
                    name: &name,
                    columns: &self.columns,
                    comment: (o.comment.as_deref().unwrap_or_default(), self.text(F::Comment)),
                    keys: &keys,
                    properties: sql::has_properties(o).then_some((&before, &self.properties)),
                };
                sql::alter_table(d, &change)
            }
            (None, _) => sql::create_table(d, &self.schema, if name.is_empty() { "table_name" } else { &name }, &self.columns, self.text(F::Comment), &keys),
            _ => vec![],
        };
        let script = sql::script(&self.statements);
        if script != self.preview.sql() {
            self.runner.clear();
        }
        self.preview.set(if script.is_empty() { "-- No changes".into() } else { script });
        self.list_rows();
    }

    /// Whether what was typed is complete enough to run.
    fn valid(&self) -> bool {
        let whole = |f: &Keyed<Foreign>| f.draft.original.is_some() || f.draft.complete();
        let index = |i: &Keyed<Index>| i.draft.original.is_some() || !i.draft.name.trim().is_empty() && !i.draft.columns.is_empty();
        self.ready
            && !self.statements.is_empty()
            && !self.text(F::Table).trim().is_empty()
            && self.columns.iter().any(Column::live)
            && self.columns.iter().all(|c| c.dropped || !c.name.trim().is_empty())
            && self.indexes.iter().all(index)
            && self.foreign.iter().all(whole)
            && self.checks.iter().all(|c| c.original.is_some() || !c.name.trim().is_empty() && !c.expression.trim().is_empty())
    }

    fn list_rows(&mut self) {
        let filter = self.text(F::Filter).trim().to_lowercase();
        let hit = |s: &[&str]| filter.is_empty() || s.iter().any(|s| s.to_lowercase().contains(&filter));
        let mut out = Vec::new();
        let mut group = |g: Group, rows: Vec<Row>| {
            if !rows.is_empty() {
                out.push(Row::Head(g));
                if !self.closed.contains(&g) || !filter.is_empty() {
                    out.extend(rows)
                }
            }
        };
        group(Group::Columns, self.columns.iter().filter(|c| hit(&[&c.name, &c.data_type])).map(|c| Row::Column(c.key)).collect());
        let mut keys = Vec::new();
        if self.columns.iter().any(|c| c.primary && c.live()) && hit(&["PRIMARY KEY"]) {
            keys.push(Row::Primary)
        }
        let of = |constraint: bool| self.indexes.iter().filter(move |i| i.draft.constraint == constraint);
        keys.extend(of(true).filter(|i| hit(&[&i.draft.name])).map(|i| Row::Index(i.draft.key)));
        group(Group::Keys, keys);
        group(Group::Foreign, self.foreign.iter().filter(|f| hit(&[&f.draft.name, &f.draft.ref_table])).map(|f| Row::Foreign(f.draft.key)).collect());
        group(Group::Indexes, of(false).filter(|i| hit(&[&i.draft.name])).map(|i| Row::Index(i.draft.key)).collect());
        group(Group::Checks, self.checks.iter().filter(|c| hit(&[&c.name, &c.expression])).map(|c| Row::Check(c.key)).collect());
        let triggers = self.original.as_ref().map_or(&[][..], |t| &t.triggers);
        group(Group::Triggers, triggers.iter().enumerate().filter(|(_, t)| hit(&[&t.name])).map(|(i, _)| Row::Trigger(i)).collect());
        self.rows = out;
    }

    /// The fields show the selected draft.
    fn fill(&mut self) {
        if let Some(i) = self.column() {
            let c = self.columns[i].clone();
            self.set(F::Name, c.name);
            self.set(F::Type, c.data_type);
            self.set(F::Default, c.default);
            self.set(F::ColumnComment, c.comment);
        } else if let Some(i) = self.index() {
            self.set(F::Name, self.indexes[i].draft.name.clone());
        } else if let Some(i) = self.fk() {
            let f = self.foreign[i].draft.clone();
            self.set(F::Name, f.name);
            self.set(F::RefTable, f.ref_table);
        } else if let Some(i) = self.check() {
            let c = self.checks[i].clone();
            self.set(F::Name, c.name);
            self.set(F::Expression, c.expression);
        }
        self.keys_scroll = 0.0;
    }
    fn select(&mut self, r: Row) {
        self.selected = Some(r);
        self.fill();
        self.focus = F::Name;
        self.fields[F::Name as usize].anchor = 0;
        self.show = true;
    }

    /// The selected draft takes what was typed in field `f`.
    fn typed(&mut self, f: F) {
        let text = self.text(f).to_owned();
        if let Some(i) = self.column() {
            let c = &mut self.columns[i];
            match f {
                F::Name => c.name = text,
                F::Type => c.data_type = text,
                F::Default => c.default = text,
                F::ColumnComment => c.comment = text,
                _ => {}
            }
        } else if let Some(i) = self.index() {
            if f == F::Name {
                self.indexes[i].draft.name = text
            }
        } else if let Some(i) = self.fk() {
            if f == F::Name {
                (self.foreign[i].draft.name, self.foreign[i].named) = (text, true)
            } else if f == F::RefTable {
                self.refer(i, text)
            }
        } else if let Some(i) = self.check() {
            match f {
                F::Name => self.checks[i].name = text,
                F::Expression => self.checks[i].expression = text,
                _ => {}
            }
        }
        match f {
            F::Owner => self.properties.owner = self.text(f).into(),
            F::Space => self.properties.tablespace = self.text(f).into(),
            F::Options => self.properties.options = self.text(f).into(),
            F::Filter => self.scroll = 0.0,
            _ => {}
        }
        self.changed();
    }

    /// Whether the selected thing can be edited; a name typed into a fixed one is refused.
    fn editable(&self, f: F) -> bool {
        let alters = |c: &Column| sql::can_alter_column(self.driver(), c);
        let props = sql::property_support(self.driver());
        match f {
            F::Table | F::Filter | F::Comment => true,
            F::Owner => props.owner,
            F::Space => props.tablespace && self.original.as_ref().is_none_or(|t| t.tablespaces.is_none()),
            F::Options => props.options,
            _ => {
                if let Some(i) = self.column() {
                    let c = &self.columns[i];
                    !c.dropped && (f == F::Name || f == F::ColumnComment || alters(c))
                } else if let Some(i) = self.index() {
                    self.indexes[i].draft.original.is_none()
                } else if let Some(i) = self.fk() {
                    self.foreign[i].draft.original.is_none()
                } else {
                    self.check().is_some_and(|i| self.checks[i].original.is_none())
                }
            }
        }
    }

    /// A name for a new key, none of the dialog has yet.
    fn free_name(&self, suffix: &str, own: Option<u32>) -> String {
        let base = self.text(F::Table).trim();
        let base = if base.is_empty() { "table_name" } else { base };
        let taken = |n: &String| {
            self.indexes.iter().any(|i| i.draft.name == *n) || self.checks.iter().any(|c| c.name == *n) || self.foreign.iter().any(|f| f.draft.name == *n && Some(f.draft.key) != own)
        };
        let first = sql::key_name(self.driver(), base, suffix);
        if !taken(&first) {
            return first;
        }
        (2..).map(|i| sql::key_name(self.driver(), base, &format!("{suffix}_{i}"))).find(|n| !taken(n)).unwrap_or(first)
    }

    fn add_column(&mut self) {
        let key = self.key();
        let name = (self.columns.len() + 1..).map(|n| format!("column_{n}")).find(|n| self.columns.iter().all(|c| c.name != *n)).unwrap_or_default();
        self.columns.push(Column { key, name, data_type: self.first_type(), ..Column::default() });
        self.added(Group::Columns, Row::Column(key));
    }
    fn added(&mut self, g: Group, r: Row) {
        self.closed.remove(&g);
        self.set(F::Filter, "");
        self.select(r);
        self.changed();
    }
    /// The selected column starts a new key.
    fn seed(&self) -> Vec<u32> {
        self.column().map(|i| &self.columns[i]).filter(|c| !c.dropped).map(|c| c.key).into_iter().collect()
    }
    fn add_index(&mut self, constraint: bool) {
        let keys = self.seed();
        let key = self.key();
        let name = self.free_name(if constraint { "uk" } else { "index" }, None);
        self.indexes.push(Keyed { draft: Index { key, constraint, name, unique: constraint, ..Index::default() }, keys, refs: vec![], named: true });
        self.added(if constraint { Group::Keys } else { Group::Indexes }, Row::Index(key));
    }
    fn add_foreign(&mut self) {
        let keys = self.seed();
        let key = self.key();
        let name = self.free_name("fk", None);
        let refs = vec![String::new(); keys.len()];
        self.foreign.push(Keyed { draft: Foreign { key, name, ref_schema: self.schema.clone(), ..Foreign::default() }, keys, refs, named: false });
        self.added(Group::Foreign, Row::Foreign(key));
        self.focus = F::RefTable;
    }
    fn add_check(&mut self) {
        let key = self.key();
        let name = self.free_name("check", None);
        self.checks.push(Check { key, name, ..Check::default() });
        self.added(Group::Checks, Row::Check(key));
        self.focus = F::Expression;
    }

    /// What Drop does to the selection: its tooltip, or `None` when it cannot go.
    fn removal(&self) -> Option<&'static str> {
        let d = self.driver();
        if let Some(i) = self.column() {
            return Some(if self.columns[i].dropped { "Keep Column" } else { "Drop Column" });
        }
        if let Some(i) = self.index() {
            let x = &self.indexes[i].draft;
            return (x.original.is_none() || sql::can_alter_index(d, x)).then_some(match (x.constraint, x.dropped) {
                (true, true) => "Keep Key",
                (true, false) => "Drop Key",
                (false, true) => "Keep Index",
                (false, false) => "Drop Index",
            });
        }
        if let Some(i) = self.fk() {
            let x = &self.foreign[i].draft;
            return (x.original.is_none() || sql::can_alter_foreign(d, x)).then_some(if x.dropped { "Keep Foreign Key" } else { "Drop Foreign Key" });
        }
        self.check().map(|i| if self.checks[i].dropped { "Keep Check" } else { "Drop Check" })
    }
    /// Drops an existing one or keeps it again; a new one goes at once.
    fn remove(&mut self) {
        if self.removal().is_none() {
            return;
        }
        let at = self.selected.and_then(|s| self.rows.iter().position(|r| *r == s)).unwrap_or(0);
        let gone = if let Some(i) = self.column() {
            let c = &mut self.columns[i];
            c.dropped = !c.dropped;
            c.original.is_none().then(|| self.columns.remove(i)).is_some()
        } else if let Some(i) = self.index() {
            let x = &mut self.indexes[i].draft;
            x.dropped = !x.dropped;
            x.original.is_none().then(|| self.indexes.remove(i)).is_some()
        } else if let Some(i) = self.fk() {
            let x = &mut self.foreign[i].draft;
            x.dropped = !x.dropped;
            x.original.is_none().then(|| self.foreign.remove(i)).is_some()
        } else if let Some(i) = self.check() {
            let x = &mut self.checks[i];
            x.dropped = !x.dropped;
            x.original.is_none().then(|| self.checks.remove(i)).is_some()
        } else {
            false
        };
        self.changed();
        if gone {
            let next = self.rows[..at.min(self.rows.len())].iter().rev().chain(self.rows.iter()).find(|r| !matches!(r, Row::Head(_)));
            match next.copied() {
                Some(r) => self.select(r),
                None => self.selected = None,
            }
        }
    }

    /// Up and Down walk over the list.
    fn step(&mut self, by: isize) {
        let rows: Vec<Row> = self.rows.iter().filter(|r| !matches!(r, Row::Head(_))).copied().collect();
        if rows.is_empty() {
            return;
        }
        let at = self.selected.and_then(|s| rows.iter().position(|r| *r == s));
        let to = at.map_or(0, |i| (i as isize + by).clamp(0, rows.len() as isize - 1) as usize);
        self.select(rows[to]);
    }

    /// Ticks or unticks a column of the selected new key; the order of ticking is the key's.
    fn toggle_key(&mut self, column: usize) {
        let Some(k) = self.columns.get(column).map(|c| c.key) else { return };
        let (index, fk) = (self.index(), self.fk());
        let (keys, refs) = match (index, fk) {
            (Some(i), _) => (&mut self.indexes[i].keys, None),
            (_, Some(i)) => {
                let f = &mut self.foreign[i];
                (&mut f.keys, Some(&mut f.refs))
            }
            _ => return,
        };
        match keys.iter().position(|x| *x == k) {
            Some(i) => {
                keys.remove(i);
                if let Some(r) = refs {
                    r.remove(i);
                }
            }
            None => {
                keys.push(k);
                if let Some(r) = refs {
                    r.push(String::new())
                }
            }
        }
        self.default_refs();
        self.changed();
    }

    // ------------------------------------------------- the referenced table

    /// Foreign key `i` references table `to`; its name follows until it was typed.
    fn refer(&mut self, i: usize, to: String) {
        if self.foreign[i].draft.ref_table == to {
            return;
        }
        let suffix = if to.is_empty() { "fk".to_owned() } else { format!("{to}_fk") };
        let name = self.free_name(&suffix, Some(self.foreign[i].draft.key));
        let f = &mut self.foreign[i];
        f.draft.ref_table = to;
        f.refs.iter_mut().for_each(String::clear);
        if !f.named {
            f.draft.name = name.clone();
            self.set(F::Name, name);
        }
    }
    /// The columns of the referenced table: of this dialog when it references itself.
    fn target(&self) -> (Vec<ColumnInfo>, Vec<IndexInfo>) {
        let Some(f) = self.fk().map(|i| &self.foreign[i].draft) else { return Default::default() };
        if self.table.as_ref() == Some(&f.ref_table) && f.ref_schema == self.schema {
            let columns = self.columns.iter().filter(|c| c.live()).map(|c| ColumnInfo { name: c.name.trim().into(), data_type: c.data_type.clone(), nullable: !c.not_null, default: None, primary_key: c.primary, comment: None, default_constraint: None });
            let indexes = self.indexes.iter().filter(|i| !i.draft.dropped).map(|i| IndexInfo {
                name: i.draft.name.clone(),
                unique: i.draft.unique,
                columns: i.draft.columns.clone(),
                key: i.draft.constraint.then_some(ide_db::DbKeyKind::Unique),
            });
            return (columns.collect(), indexes.collect());
        }
        if self.target_of == (f.ref_schema.clone(), f.ref_table.clone()) { self.target.ok().cloned().unwrap_or_default() } else { Default::default() }
    }
    /// A newly picked table's columns start as its primary key.
    fn default_refs(&mut self) {
        let Some(i) = self.fk().filter(|i| self.foreign[*i].draft.original.is_none()) else { return };
        let primary: Vec<String> = self.target().0.into_iter().filter(|c| c.primary_key).map(|c| c.name).collect();
        let f = &mut self.foreign[i];
        if !primary.is_empty() && f.refs.iter().all(String::is_empty) {
            f.refs = (0..f.keys.len()).map(|i| primary.get(i).cloned().unwrap_or_default()).collect();
        }
    }
    /// Reads the schemas, tables and columns the selected foreign key may reference.
    fn read_target(&mut self, a: &App) {
        let Some(f) = self.fk().map(|i| self.foreign[i].draft.clone()).filter(|f| f.original.is_none()) else { return };
        let id = self.source.id.clone();
        if self.schemas.value.is_none() && !self.schemas.loading() {
            let id = id.clone();
            self.schemas.start(a, move |db| async move { db.schemas(&id).await });
        }
        if self.tables_of != f.ref_schema || self.tables.value.is_none() && !self.tables.loading() {
            self.tables_of = f.ref_schema.clone();
            let (id, schema) = (id.clone(), f.ref_schema.clone());
            self.tables.start(a, move |db| async move { Ok(db.tables(&id, &schema).await?.into_iter().filter(|t| t.kind == DbTableKind::Table).map(|t| t.name).collect()) });
        }
        // Only tables that exist are read, not each letter of a name being typed.
        let known = self.tables.ok().is_some_and(|t| t.contains(&f.ref_table));
        let of = (f.ref_schema, f.ref_table);
        if known && self.target_of != of {
            self.target_of = of.clone();
            self.target.start(a, move |db| async move {
                let t: IdeResult<TableDetails> = db.table_details(&id, &of.0, &of.1).await;
                t.map(|t| (t.columns, t.indexes))
            });
        }
    }

    // ------------------------------------------------------------- painting

    fn field(&mut self, a: &mut App, f: F, r: R) {
        let i = f as usize;
        if self.editable(f) {
            self.rects[i] = r;
            let on = self.focus == f;
            a.ui_field(&mut self.fields[i], r, on, Hit::Dialog(FIELDS + i as u32));
        } else {
            let text = self.fields[i].text.clone();
            fixed(a, r, &text);
        }
    }
    /// A text field with a button that lists what can go into it.
    fn choice(&mut self, a: &mut App, f: F, r: R, hit: u32) {
        if self.editable(f) {
            self.field(a, f, R::new(r.x, r.y, r.w - 32.0, r.h));
            a.ui_icon_button(r.r() - 26.0, r.y + 2.0, icons::CHEVRON_DOWN, Hit::Dialog(hit), true);
        } else {
            self.field(a, f, r)
        }
    }

    fn describe(&self, r: Row) -> (Icon, String, String, bool) {
        match r {
            Row::Column(k) => {
                let c = self.columns.iter().find(|c| c.key == k);
                let c = c.cloned().unwrap_or_default();
                let foreign = self.foreign.iter().any(|f| !f.draft.dropped && f.draft.columns.contains(&c.name));
                let icon = if c.primary { ic::COLUMN_KEY } else if foreign { ic::COLUMN_FK } else { ic::COLUMN };
                let mut detail = c.data_type.clone();
                if !c.default.trim().is_empty() {
                    detail += &format!(" = {}", c.default.trim())
                }
                (icon, c.name, detail, c.dropped)
            }
            Row::Primary => {
                let names: Vec<String> = self.columns.iter().filter(|c| c.primary && c.live()).map(|c| c.name.clone()).collect();
                (ic::KEY, "PRIMARY KEY".into(), list(&names), false)
            }
            Row::Index(k) => {
                let Some(i) = self.indexes.iter().map(|i| &i.draft).find(|i| i.key == k) else { return (ic::INDEX, String::new(), String::new(), false) };
                let unique = if i.unique { "UNIQUE " } else { "" };
                (if i.constraint { ic::KEY } else { ic::INDEX }, i.name.clone(), format!("{unique}{}", list(&i.columns)), i.dropped)
            }
            Row::Foreign(k) => {
                let Some(f) = self.foreign.iter().map(|i| &i.draft).find(|i| i.key == k) else { return (ic::FOREIGN_KEY, String::new(), String::new(), false) };
                let mut detail = list(&f.columns);
                if !f.ref_table.is_empty() {
                    let schema = if f.ref_schema.is_empty() || f.ref_schema == self.schema { String::new() } else { format!("{}.", f.ref_schema) };
                    detail += &format!(" → {schema}{} {}", f.ref_table, list(&f.ref_columns));
                }
                for a in [sql::action_sql("delete", f.on_delete), sql::action_sql("update", f.on_update)] {
                    if !a.is_empty() {
                        detail += &format!(" {}", a.to_uppercase())
                    }
                }
                (ic::FOREIGN_KEY, f.name.clone(), detail, f.dropped)
            }
            Row::Check(k) => {
                let c = self.checks.iter().find(|c| c.key == k).cloned().unwrap_or_default();
                (ic::CHECK, c.name, c.expression, c.dropped)
            }
            Row::Trigger(i) => {
                let t = self.original.as_ref().and_then(|t| t.triggers.get(i));
                (ic::TRIGGER, t.map(|t| t.name.clone()).unwrap_or_default(), t.map(|t| format!("{} {}", t.timing, t.events).to_uppercase()).unwrap_or_default(), false)
            }
            Row::Head(_) => (ic::FOLDER, String::new(), String::new(), false),
        }
    }

    fn paint_list(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        a.gfx.stroke_round(r, 4.0, t.border_popup, 1.0);
        let s = sql::support(self.driver());
        // SQLite takes constraints only while the table is created, which its dialog leaves out.
        let mut x = r.x + 4.0;
        let tools = [(ADD_COLUMN, icons::ADD, true), (ADD_UNIQUE, ic::KEY, s.unique), (ADD_INDEX, ic::INDEX, s.index), (ADD_FOREIGN, ic::FOREIGN_KEY, s.foreign), (ADD_CHECK, ic::CHECK, s.check)];
        for (id, icon, shown) in tools {
            if shown {
                a.ui_icon_button(x, r.y + 4.0, icon, Hit::Dialog(id), true);
                x += 26.0;
            }
        }
        a.ui_icon_button(x, r.y + 4.0, icons::REMOVE, Hit::Dialog(REMOVE), self.removal().is_some());
        x += 30.0;
        self.field(a, F::Filter, R::new(x, r.y + 4.0, r.r() - x - 4.0, 24.0));
        a.gfx.fill(R::new(r.x + 1.0, r.y + 31.0, r.w - 2.0, 1.0), t.border);
        let body = R::new(r.x + 2.0, r.y + 33.0, r.w - 4.0, r.h - 35.0);
        a.push_hit(body, Hit::Dialog(LIST));
        let total = self.rows.len() as f32 * ROW_H;
        self.list_h = body.h;
        if std::mem::take(&mut self.show)
            && let Some(i) = self.selected.and_then(|s| self.rows.iter().position(|r| *r == s))
        {
            let y = i as f32 * ROW_H;
            self.scroll = self.scroll.clamp((y + ROW_H - body.h).max(0.0), y);
        }
        self.scroll = self.scroll.clamp(0.0, (total - body.h).max(0.0));
        a.gfx.clip(body);
        let first = (self.scroll / ROW_H) as usize;
        for (i, row) in self.rows.clone().into_iter().enumerate().skip(first).take((body.h / ROW_H) as usize + 2) {
            let rr = R::new(body.x, body.y + i as f32 * ROW_H - self.scroll, body.w, ROW_H);
            // Only what is inside takes clicks.
            let top = rr.y.max(body.y);
            let seen = R::new(rr.x, top, rr.w, (rr.b().min(body.b()) - top).max(0.0));
            if self.selected == Some(row) {
                a.gfx.fill_round(rr, 4.0, t.tree_selected);
            } else if a.hover_is(Hit::Dialog(ROW + i as u32)) {
                a.gfx.fill_round(rr, 4.0, t.tree_hover);
            }
            a.push_hit(seen, Hit::Dialog(ROW + i as u32));
            let mid = rr.y + (ROW_H - 16.0) / 2.0;
            if let Row::Head(g) = row {
                a.gfx.icon(if self.closed.contains(&g) { icons::CHEVRON_RIGHT } else { icons::CHEVRON_DOWN }, t.dark, rr.x + 4.0, mid, 16.0);
                let name = match g {
                    Group::Columns => "Columns",
                    Group::Keys => "Keys",
                    Group::Foreign => "Foreign Keys",
                    Group::Indexes => "Indexes",
                    Group::Checks => "Checks",
                    Group::Triggers => "Triggers",
                };
                a.gfx.text(name, R::new(rr.x + 24.0, rr.y, rr.w - 24.0, ROW_H), Font::Ui13, t.fg_strong, Align::Left);
                continue;
            }
            let (icon, name, detail, dropped) = self.describe(row);
            a.gfx.icon(icon, t.dark, rr.x + 24.0, mid, 16.0);
            let x = rr.x + 46.0;
            let w = a.gfx.measure(&name, Font::Ui13).min(rr.r() - x - 6.0);
            a.gfx.text(&name, R::new(x, rr.y, w + 1.0, ROW_H), Font::Ui13, if dropped { t.fg_faint } else { t.fg_strong }, Align::Left);
            a.gfx.text(&detail, R::new(x + w + 8.0, rr.y, (rr.r() - x - w - 14.0).max(0.0), ROW_H), Font::Ui13, if dropped { t.fg_faint } else { t.fg_muted }, Align::Left);
            if dropped {
                a.gfx.fill(R::new(x, rr.y + ROW_H / 2.0, w, 1.0), t.fg_muted);
            }
        }
        a.gfx.unclip();
        a.ui_vscroll(body, total, self.scroll, None);
    }

    /// The check boxes of a key's columns; an existing key shows its own.
    fn paint_keys(&mut self, a: &mut App, r: R, fixed_names: Option<Vec<String>>, keys: &[u32]) {
        let t = a.theme;
        a.gfx.stroke_round(r, 4.0, t.border_popup, 1.0);
        a.push_hit(r, Hit::Dialog(KEYS));
        let items: Vec<(Option<usize>, String, bool)> = match fixed_names {
            Some(n) => n.into_iter().map(|n| (None, n, true)).collect(),
            None => self.columns.iter().enumerate().filter(|(_, c)| c.live()).map(|(i, c)| (Some(i), c.name.trim().to_owned(), keys.contains(&c.key))).collect(),
        };
        let total = items.len() as f32 * ROW_H + 8.0;
        self.keys_scroll = self.keys_scroll.clamp(0.0, (total - r.h).max(0.0));
        for (n, (i, name, on)) in items.into_iter().enumerate() {
            let y = r.y + 4.0 + n as f32 * ROW_H - self.keys_scroll;
            if y < r.y || y + ROW_H > r.b() {
                continue;
            }
            match i {
                Some(i) => {
                    a.ui_checkbox(r.x + 8.0, y, &name, on, Hit::Dialog(KEY_COLUMN + i as u32));
                }
                None => a.gfx.text(&name, R::new(r.x + 10.0, y, r.w - 20.0, ROW_H), Font::Ui13, t.fg_muted, Align::Left),
            }
        }
        a.ui_vscroll(r, total, self.keys_scroll, None);
    }

    fn paint_panel(&mut self, a: &mut App, r: R) {
        let d = self.driver();
        let (lx, x, w) = (r.x, r.x + 104.0, r.w - 104.0);
        let mut y = r.y;
        let label = |a: &mut App, y: f32, s: &str| a.ui_label(R::new(lx, y, 100.0, 28.0), s);
        let hint = |a: &mut App, y: f32, s: &str| a.gfx.paragraph(s, R::new(lx, y, r.w, 60.0), Font::Ui13, a.theme.fg_muted);
        let line = |y: f32| R::new(x, y, w, 28.0);
        if let Some(i) = self.column() {
            let c = self.columns[i].clone();
            label(a, y, "Name:");
            self.field(a, F::Name, line(y));
            y += 34.0;
            label(a, y, "Data type:");
            self.choice(a, F::Type, line(y), TYPE_LIST);
            y += 34.0;
            let alters = !c.dropped && sql::can_alter_column(d, &c);
            let primary = !c.dropped && (self.table.is_none() || sql::can_change_primary(d, &self.columns, self.primary_name().as_deref()));
            if d != D::Clickhouse {
                let x2 = x + if alters && !c.primary { a.ui_checkbox(x, y, "Not null", c.not_null, Hit::Dialog(NOT_NULL)) } else { mark(a, x, y, "Not null", c.not_null) } + 16.0;
                if primary { a.ui_checkbox(x2, y, "Primary key", c.primary, Hit::Dialog(PRIMARY)) } else { mark(a, x2, y, "Primary key", c.primary) };
                y += 32.0;
            }
            label(a, y, "Default:");
            self.field(a, F::Default, line(y));
            y += 34.0;
            if sql::comments(d) {
                label(a, y, "Comment:");
                self.field(a, F::ColumnComment, line(y));
                y += 34.0;
            }
            if c.dropped {
                hint(a, y, "The column is dropped with OK. Press Keep Column to keep it.");
            } else if !alters {
                hint(a, y, "SQLite can rename or drop an existing column, not change its type, NOT NULL or default.");
            }
        } else if let Some(i) = self.index() {
            let k = &self.indexes[i];
            let (old, unique, keys, constraint) = (k.draft.original.clone(), k.draft.unique, k.keys.clone(), k.draft.constraint);
            let stuck = old.is_some() && !sql::can_alter_index(d, &k.draft);
            label(a, y, "Name:");
            self.field(a, F::Name, line(y));
            y += 34.0;
            if !constraint {
                if old.is_none() { a.ui_checkbox(x, y, "Unique", unique, Hit::Dialog(UNIQUE)) } else { mark(a, x, y, "Unique", unique) };
                y += 32.0;
            }
            label(a, y, "Columns:");
            let foot = if stuck { 44.0 } else { 0.0 };
            self.paint_keys(a, R::new(x, y + 2.0, w, (r.b() - y - 4.0 - foot).max(ROW_H)), old.map(|o| o.columns), &keys);
            if stuck {
                hint(a, r.b() - 40.0, "SQLite cannot drop the index of a primary key or unique constraint.");
            }
        } else if let Some(i) = self.fk() {
            self.paint_foreign(a, r, i);
        } else if self.check().is_some() {
            label(a, y, "Name:");
            self.field(a, F::Name, line(y));
            y += 34.0;
            label(a, y, "Expression:");
            self.field(a, F::Expression, line(y));
        } else {
            a.ui_empty(R::new(r.x, r.y, r.w, 80.0), "Select a column", &[]);
        }
    }

    fn paint_foreign(&mut self, a: &mut App, r: R, i: usize) {
        let (d, t) = (self.driver(), a.theme);
        let (lx, x, w) = (r.x, r.x + 104.0, r.w - 104.0);
        let f = self.foreign[i].draft.clone();
        let (keys, refs) = (self.foreign[i].keys.clone(), self.foreign[i].refs.clone());
        let new = f.original.is_none();
        let line = |y: f32| R::new(x, y, w, 28.0);
        let mut y = r.y;
        let label = |a: &mut App, y: f32, s: &str| a.ui_label(R::new(lx, y, 100.0, 28.0), s);
        label(a, y, "Name:");
        self.field(a, F::Name, line(y));
        y += 34.0;
        label(a, y, "To schema:");
        if new { a.ui_combo(line(y), &f.ref_schema, Hit::Dialog(REF_SCHEMA)) } else { fixed(a, line(y), &f.ref_schema) }
        y += 34.0;
        label(a, y, "To table:");
        self.choice(a, F::RefTable, line(y), REF_LIST);
        y += 34.0;
        let (on_delete, on_update) = sql::actions(d);
        let half = if on_update.is_empty() { w } else { (w - 84.0) / 2.0 };
        label(a, y, "On delete:");
        let word = |a: DbReferentialAction| sql::action_word(a);
        let rect = R::new(x, y, half, 28.0);
        if new { a.ui_combo(rect, word(f.on_delete), Hit::Dialog(ON_DELETE)) } else { fixed(a, rect, word(f.on_delete)) }
        if !on_update.is_empty() {
            a.ui_label(R::new(x + half + 10.0, y, 72.0, 28.0), "On update:");
            let rect = R::new(x + w - half, y, half, 28.0);
            if new { a.ui_combo(rect, word(f.on_update), Hit::Dialog(ON_UPDATE)) } else { fixed(a, rect, word(f.on_update)) }
        }
        y += 34.0;
        label(a, y, "Columns:");
        // Each ticked column with the column it references.
        let names = |k: &u32| self.columns.iter().find(|c| c.key == *k).map(|c| c.name.clone()).unwrap_or_default();
        let pairs: Vec<(String, String)> = if new { keys.iter().map(names).zip(refs).collect() } else { f.columns.iter().cloned().zip(f.ref_columns.iter().cloned()).collect() };
        let mut note = String::new();
        if !new && !sql::can_alter_foreign(d, &f) {
            note = if d == D::Sqlite { "SQLite cannot add or drop a foreign key of an existing table." } else { "This foreign key has no name, so it cannot be dropped here." }.into();
        } else if new && !f.ref_table.is_empty() {
            let (c, x) = self.target();
            if let Some(e) = self.target.error().or(self.tables.error()) {
                note = e.into()
            } else if self.tables.ok().is_some_and(|t| !t.contains(&f.ref_table)) && self.table.as_ref() != Some(&f.ref_table) {
                note = format!("There is no table {} in {}.", f.ref_table, f.ref_schema)
            } else if !c.is_empty() && sql::referenceable(d, &c, &x).is_empty() {
                note = "This table has no primary or unique key to reference.".into()
            }
        }
        let shown = pairs.len().min(3) as f32;
        let foot = shown * 32.0 + if note.is_empty() { 0.0 } else { 42.0 };
        if new {
            let h = (r.b() - y - 4.0 - foot).max(ROW_H + 8.0);
            self.paint_keys(a, R::new(x, y + 2.0, w, h), None, &keys);
            y += h + 6.0;
        }
        for (n, (column, to)) in pairs.iter().enumerate() {
            if y + 28.0 > r.b() + 2.0 {
                break;
            }
            let half = w / 2.0 - 14.0;
            a.gfx.text(column, R::new(x, y, half, 28.0), Font::Ui13, t.fg_strong, Align::Left);
            a.gfx.text("→", R::new(x + half, y, 28.0, 28.0), Font::Ui13, t.fg_muted, Align::Center);
            let rect = R::new(x + half + 28.0, y, half, 28.0);
            if new { a.ui_combo(rect, if to.is_empty() { "Select a column" } else { to }, Hit::Dialog(REF_COLUMN + n as u32)) } else { fixed(a, rect, to) }
            y += 32.0;
        }
        if !note.is_empty() {
            a.gfx.paragraph(&note, R::new(lx, y, r.w, 40.0), Font::Ui13, t.fg_muted);
        }
    }

    fn primary_name(&self) -> Option<String> {
        self.original.as_ref()?.indexes.iter().find(|i| i.key == Some(ide_db::DbKeyKind::Primary)).map(|i| i.name.clone())
    }

    fn paint_properties(&mut self, a: &mut App, r: R) {
        let Some(o) = self.original.clone() else { return };
        let (d, before) = (self.driver(), Properties::of(&o));
        let (support, v) = (sql::property_support(d), self.properties.clone());
        let w = (r.w - 130.0).min(420.0);
        let mut y = r.y;
        let mut row = |a: &mut App, s: &str| {
            a.ui_label(R::new(r.x, y, 126.0, 28.0), s);
            y += 36.0;
            R::new(r.x + 130.0, y - 36.0, w, 28.0)
        };
        if o.access_method.is_some() {
            let c = row(a, if d == D::Mysql { "Engine:" } else { "Access method:" });
            if support.access_method { a.ui_combo(c, &v.access_method, Hit::Dialog(ENGINE)) } else { fixed(a, c, &v.access_method) }
        }
        if o.owner.is_some() {
            let c = row(a, "Owner:");
            self.field(a, F::Owner, c)
        }
        if o.tablespace.is_some() {
            let c = row(a, if d == D::SqlServer { "Filegroup:" } else { "Tablespace:" });
            if support.tablespace && o.tablespaces.is_some() { a.ui_combo(c, &v.tablespace, Hit::Dialog(SPACE)) } else { self.field(a, F::Space, c) }
        }
        if let Some(p) = v.persistence {
            let c = row(a, "Persistence:");
            if support.persistence && before.persistence != Some(DbPersistence::Temporary) { a.ui_combo(c, persistence_word(p), Hit::Dialog(PERSISTENCE)) } else { fixed(a, c, persistence_word(p)) }
        }
        if !before.row_format.is_empty() {
            let c = row(a, "Row format:");
            a.ui_combo(c, &v.row_format, Hit::Dialog(ROW_FORMAT))
        }
        if !v.compression.is_empty() {
            let c = row(a, "Data compression:");
            a.ui_combo(c, &v.compression, Hit::Dialog(COMPRESSION))
        }
        if support.options && o.storage_options.is_some() {
            let c = row(a, "Storage options:");
            self.field(a, F::Options, c)
        }
        if let Some(p) = &o.partitioning {
            let c = row(a, "Partitioning:");
            fixed(a, c, p)
        }
    }

    fn paint_grants(&mut self, a: &mut App, r: R) {
        let t = a.theme;
        let (names, rows) = grant_matrix(&self.grants);
        if rows.is_empty() {
            return a.ui_empty(R::new(r.x, r.y, r.w, 80.0), "No privileges are granted on this table.", &[]);
        }
        let widest = |a: &App, all: &mut dyn Iterator<Item = &String>, head: &str| all.map(|s| a.gfx.measure(s, Font::Ui13)).fold(a.gfx.measure(head, Font::Ui13), f32::max).min(180.0) + 16.0;
        let (gw, bw) = (widest(a, &mut rows.iter().map(|r| &r.0), "Grantee"), widest(a, &mut rows.iter().map(|r| &r.1), "Grantor"));
        a.push_hit(r, Hit::Dialog(LIST));
        let total = (rows.len() + 1) as f32 * ROW_H;
        self.scroll = self.scroll.clamp(0.0, (total - r.h).max(0.0));
        a.gfx.clip(r);
        let mut x = r.x + gw + bw;
        let mut stops = Vec::new();
        for n in &names {
            let w = a.gfx.measure(n, Font::Ui12) + 14.0;
            stops.push((x, w));
            a.gfx.text(n, R::new(x, r.y, w, ROW_H), Font::Ui12, t.fg_muted, Align::Center);
            x += w;
        }
        a.gfx.text("Grantee", R::new(r.x, r.y, gw, ROW_H), Font::Ui12, t.fg_muted, Align::Left);
        a.gfx.text("Grantor", R::new(r.x + gw, r.y, bw, ROW_H), Font::Ui12, t.fg_muted, Align::Left);
        a.gfx.fill(R::new(r.x, r.y + ROW_H - 1.0, r.w, 1.0), t.border);
        for (i, (who, by, held)) in rows.iter().enumerate() {
            let y = r.y + (i + 1) as f32 * ROW_H - self.scroll;
            if y < r.y + ROW_H - 1.0 {
                continue;
            }
            a.gfx.text(who, R::new(r.x, y, gw - 8.0, ROW_H), Font::Ui13, t.fg_strong, Align::Left);
            a.gfx.text(by, R::new(r.x + gw, y, bw - 8.0, ROW_H), Font::Ui13, t.fg_muted, Align::Left);
            for ((x, w), h) in stops.iter().zip(held) {
                if let Some(grantable) = h {
                    a.gfx.text(if *grantable { "✓ +" } else { "✓" }, R::new(*x, y, *w, ROW_H), Font::Ui13, t.fg_strong, Align::Center);
                }
            }
        }
        a.gfx.unclip();
        a.gfx.text("✓ + may be granted on to others", R::new(r.x, r.b() - 20.0, r.w, 20.0), Font::Ui12, t.fg_muted, Align::Left);
    }

    fn tabs(&self) -> Vec<Tab> {
        let mut v = vec![Tab::Columns];
        if let Some(o) = &self.original {
            if sql::has_properties(o) {
                v.push(Tab::Properties)
            }
            if matches!(self.driver(), D::Postgres | D::Mysql) {
                v.push(Tab::Grants)
            }
        }
        v
    }

    // --------------------------------------------------------------- menus

    fn open_picks(&mut self, a: &mut App, pick: Pick, items: Vec<String>, current: &str, hit: u32) {
        self.pick = pick;
        self.picks = items;
        self.picks.truncate(MENU_ROWS);
        if self.picks.is_empty() {
            return a.flash("Nothing to choose from yet");
        }
        let menu = self.picks.iter().enumerate().map(|(i, s)| MenuItem::new(s.clone(), Action::Dialog(PICK + i as u32)).checked(s.eq_ignore_ascii_case(current))).collect();
        a.open_menu_below(menu, a.hit_rect(Hit::Dialog(hit)));
    }

    fn submit(&mut self, a: &mut App) {
        if !self.valid() || self.runner.busy() {
            return;
        }
        let title = if self.table.is_some() { "Cannot modify the table" } else { "Cannot create the table" };
        self.runner.execute(a, &self.source.id, title, self.statements.clone());
    }

    fn at(&self, id: u32) -> Option<F> {
        const ALL: [F; COUNT] = [F::Table, F::Comment, F::Filter, F::Name, F::Type, F::Default, F::ColumnComment, F::Expression, F::RefTable, F::Owner, F::Space, F::Options];
        ALL.get(id.checked_sub(FIELDS)? as usize).copied()
    }
    /// Whether the focused field is on the page: keys go nowhere else.
    fn typing(&self) -> bool {
        let shown = match self.focus {
            F::Table | F::Comment => true,
            F::Owner | F::Space | F::Options => self.tab == Tab::Properties,
            F::Filter => self.tab == Tab::Columns,
            F::Name => self.tab == Tab::Columns && self.selected.is_some(),
            F::Type | F::Default | F::ColumnComment => self.tab == Tab::Columns && self.column().is_some(),
            F::Expression => self.tab == Tab::Columns && self.check().is_some(),
            F::RefTable => self.tab == Tab::Columns && self.fk().is_some(),
        };
        self.ready && shown && self.editable(self.focus) && !self.runner.busy()
    }

    #[cfg(test)]
    pub fn state(&self) -> (bool, String, String) {
        (self.valid() && !self.runner.busy(), self.preview.sql().to_owned(), self.runner.error().to_owned())
    }
    #[cfg(test)]
    pub fn row_hit(&self, name: &str) -> Hit {
        let i = self.rows.iter().position(|r| self.describe(*r).1 == name).unwrap_or_else(|| panic!("no {name}"));
        Hit::Dialog(ROW + i as u32)
    }
}

/// A value shown, not edited.
fn fixed(a: &mut App, r: R, text: &str) {
    a.gfx.stroke_round(r, 4.0, a.theme.border, 1.0);
    a.gfx.text(text, R::new(r.x + 8.0, r.y, r.w - 16.0, r.h), Font::Ui13, a.theme.fg_muted, Align::Left);
}
/// A check box that cannot be changed.
fn mark(a: &mut App, x: f32, y: f32, label: &str, on: bool) -> f32 {
    let t = a.theme;
    let b = R::new(x, y + 4.0, 16.0, 16.0);
    a.gfx.stroke_round(b, 3.0, t.border_popup, 1.0);
    if on {
        a.gfx.text("✓", b, Font::Ui12, t.fg_muted, Align::Center);
    }
    let w = a.gfx.measure(label, Font::Ui13);
    a.gfx.text(label, R::new(x + 22.0, y, w + 2.0, 24.0), Font::Ui13, t.fg_muted, Align::Left);
    26.0 + w
}

impl Dialog for TableDialog {
    fn title(&self) -> String {
        match &self.table {
            Some(t) => format!("Modify Table {t}"),
            None => "New Table".into(),
        }
    }
    fn size(&self) -> (f32, f32) {
        (860.0, 700.0)
    }
    fn min_size(&self) -> (f32, f32) {
        (700.0, 560.0)
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn poll(&mut self, a: &mut App) {
        if self.details.poll() && self.details.ok().is_some() {
            if let Some(Ok(v)) = self.details.value.take() {
                self.loaded(v)
            }
        }
        self.schemas.poll();
        let read = self.tables.poll() | self.target.poll();
        if self.ready {
            self.read_target(a);
            if read {
                self.default_refs();
                self.changed();
            }
        }
        if self.runner.poll() {
            self.done = true;
            // A new or renamed table is where the tree goes to.
            let name = self.text(F::Table).trim().to_owned();
            if self.table.as_ref() != Some(&name) {
                let (target, schema) = (self.source.id.clone(), self.schema.clone());
                a.panel::<Explorer, _>(Tool::Database, |p, a| p.reveal(a, &target, &schema, &name, DbTableKind::Table));
            }
        }
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let (x, w) = (b.x + 16.0, b.w - 32.0);
        if !self.ready {
            match self.details.error() {
                Some(e) => {
                    a.gfx.paragraph(e, R::new(x, b.y + 16.0, w, 200.0), Font::Ui13, t.danger);
                }
                None => a.ui_empty(R::new(x, b.y, w, b.h - 60.0), "Loading…", &[]),
            }
            return ok_cancel(a, b, "OK", false);
        }
        let mut y = b.y + 4.0;
        a.ui_label(R::new(x, y, 80.0, 28.0), "Table:");
        let hint = format!("in {}", self.schema);
        let hw = if self.schema.is_empty() { 0.0 } else { (a.gfx.measure(&hint, Font::Ui13) + 12.0).min(w / 3.0) };
        self.field(a, F::Table, R::new(x + 80.0, y, w - 80.0 - hw, 28.0));
        if hw > 0.0 {
            a.gfx.text(&hint, R::new(x + w - hw + 10.0, y, hw - 10.0, 28.0), Font::Ui13, t.fg_muted, Align::Left);
        }
        y += 34.0;
        if sql::comments(self.driver()) {
            a.ui_label(R::new(x, y, 80.0, 28.0), "Comment:");
            self.field(a, F::Comment, R::new(x + 80.0, y, w - 80.0, 28.0));
            y += 34.0;
        }
        let tabs = self.tabs();
        if tabs.len() > 1 {
            let names: Vec<String> = tabs.iter().map(|t| format!("{t:?}")).collect();
            a.ui_tabs(x, y, &names, tabs.iter().position(|t| *t == self.tab).unwrap_or(0), |i| Hit::Dialog(TABS + i as u32));
            y += 32.0;
        }
        let foot = b.b() - 52.0;
        let error = self.runner.paint(a, R::new(x, foot - 200.0, w, 200.0));
        let preview = R::new(x, foot - error - 140.0, w, 136.0);
        let main = R::new(x, y, w, preview.y - 26.0 - y);
        match self.tab {
            Tab::Columns => {
                let lw = (w * 0.47).round();
                self.paint_list(a, R::new(x, main.y, lw, main.h));
                self.paint_panel(a, R::new(x + lw + 16.0, main.y, w - lw - 16.0, main.h));
            }
            Tab::Properties => self.paint_properties(a, main),
            Tab::Grants => self.paint_grants(a, main),
        }
        a.gfx.text("Preview:", R::new(x, preview.y - 22.0, 200.0, 20.0), Font::Ui13, t.fg_strong, Align::Left);
        self.preview.paint(a, preview, Hit::Dialog(PREVIEW));
        if self.runner.busy() {
            a.gfx.text("Running…", R::new(x, b.b() - 40.0, 200.0, 28.0), Font::Ui13, t.fg_muted, Align::Left);
        }
        ok_cancel(a, b, "OK", self.valid() && !self.runner.busy());
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            CANCEL => self.done = true,
            _ if self.runner.busy() || !self.ready => {}
            OK => self.submit(a),
            TABS..FIELDS => {
                if let Some(t) = self.tabs().get((id - TABS) as usize) {
                    (self.tab, self.scroll) = (*t, 0.0)
                }
            }
            FIELDS..TYPE_LIST => {
                let Some(f) = self.at(id) else { return };
                self.focus = f;
                let r = self.rects[f as usize];
                self.fields[f as usize].click(a, r, x, y, crate::win::input::mods().shift, clicks);
            }
            TYPE_LIST => {
                let types = sql::types(self.driver()).iter().map(|s| (*s).to_owned()).collect();
                let now = self.text(F::Type).to_owned();
                self.open_picks(a, Pick::Type, types, &now, TYPE_LIST);
            }
            REF_SCHEMA | REF_LIST | ON_DELETE | ON_UPDATE | REF_COLUMN..ROW => {
                let Some(i) = self.fk() else { return };
                let f = self.foreign[i].draft.clone();
                let words = |v: &[DbReferentialAction]| v.iter().map(|a| sql::action_word(*a).to_owned()).collect::<Vec<_>>();
                let (on_delete, on_update) = sql::actions(self.driver());
                let (pick, items, now) = match id {
                    REF_SCHEMA => (Pick::RefSchema, self.schemas.ok().cloned().unwrap_or_default(), f.ref_schema),
                    REF_LIST => {
                        let all = self.tables.ok().cloned().unwrap_or_default();
                        // A name typed in part narrows the list; a whole one shows them all.
                        let part = f.ref_table.to_lowercase();
                        let some: Vec<String> = if all.contains(&f.ref_table) { vec![] } else { all.iter().filter(|t| t.to_lowercase().contains(&part)).cloned().collect() };
                        (Pick::RefTable, if some.is_empty() { all } else { some }, f.ref_table)
                    }
                    ON_DELETE => (Pick::OnDelete, words(on_delete), sql::action_word(f.on_delete).into()),
                    ON_UPDATE => (Pick::OnUpdate, words(on_update), sql::action_word(f.on_update).into()),
                    _ => {
                        let n = (id - REF_COLUMN) as usize;
                        let (c, x) = self.target();
                        (Pick::RefColumn(n), sql::referenceable(self.driver(), &c, &x), self.foreign[i].refs.get(n).cloned().unwrap_or_default())
                    }
                };
                self.open_picks(a, pick, items, &now, id);
            }
            NOT_NULL => {
                if let Some(i) = self.column() {
                    self.columns[i].not_null = !self.columns[i].not_null;
                    self.changed();
                }
            }
            PRIMARY => {
                if let Some(i) = self.column() {
                    let c = &mut self.columns[i];
                    c.primary = !c.primary;
                    // The columns of a primary key are never null.
                    c.not_null |= c.primary;
                    self.changed();
                }
            }
            UNIQUE => {
                if let Some(i) = self.index() {
                    self.indexes[i].draft.unique = !self.indexes[i].draft.unique;
                    self.changed();
                }
            }
            ENGINE => {
                let now = self.properties.access_method.clone();
                let mut all = self.original.as_ref().and_then(|t| t.engines.clone()).unwrap_or_default();
                if !all.iter().any(|e| e.eq_ignore_ascii_case(&now)) {
                    all.push(now.clone())
                }
                all.sort_by_key(|e| e.to_lowercase());
                self.open_picks(a, Pick::Engine, all, &now, id);
            }
            SPACE => {
                let now = self.properties.tablespace.clone();
                let all = self.original.as_ref().and_then(|t| t.tablespaces.clone()).unwrap_or_default();
                self.open_picks(a, Pick::Space, all, &now, id);
            }
            PERSISTENCE => {
                let now = self.properties.persistence.map_or("", persistence_word);
                self.open_picks(a, Pick::Persistence, vec!["Permanent".into(), "Unlogged".into()], now, id);
            }
            ROW_FORMAT => {
                let now = self.properties.row_format.clone();
                self.open_picks(a, Pick::RowFormat, sql::row_formats(&self.properties.access_method, &now), &now, id);
            }
            COMPRESSION => {
                let was = self.original.as_ref().map(Properties::of).unwrap_or_default().compression;
                let now = self.properties.compression.clone();
                self.open_picks(a, Pick::Compression, sql::compressions(self.driver(), &was), &now, id);
            }
            ADD_COLUMN => self.add_column(),
            ADD_UNIQUE => self.add_index(true),
            ADD_INDEX => self.add_index(false),
            ADD_FOREIGN => {
                self.add_foreign();
                self.read_target(a);
            }
            ADD_CHECK => self.add_check(),
            REMOVE => self.remove(),
            KEY_COLUMN..REF_COLUMN => self.toggle_key((id - KEY_COLUMN) as usize),
            ROW.. => match self.rows.get((id - ROW) as usize).copied() {
                Some(Row::Head(g)) => {
                    if !self.closed.remove(&g) {
                        self.closed.insert(g);
                    }
                    self.list_rows();
                }
                Some(r) => {
                    self.select(r);
                    self.show = false;
                    self.read_target(a);
                }
                None => {}
            },
            _ => {}
        }
    }
    fn action(&mut self, a: &mut App, id: u32) {
        let Some(v) = id.checked_sub(PICK).and_then(|i| self.picks.get(i as usize)).cloned() else { return };
        let act = |all: &[DbReferentialAction]| all.iter().copied().find(|a| sql::action_word(*a) == v).unwrap_or(DbReferentialAction::NoAction);
        let (fk, actions) = (self.fk(), sql::actions(self.driver()));
        match (self.pick, fk) {
            (Pick::Type, _) => {
                self.set(F::Type, v);
                return self.typed(F::Type);
            }
            (Pick::RefSchema, Some(i)) => {
                if self.foreign[i].draft.ref_schema != v {
                    self.foreign[i].draft.ref_schema = v;
                    self.set(F::RefTable, "");
                    self.refer(i, String::new());
                }
            }
            (Pick::RefTable, Some(i)) => {
                self.set(F::RefTable, v.clone());
                self.refer(i, v);
            }
            (Pick::RefColumn(n), Some(i)) => {
                if let Some(r) = self.foreign[i].refs.get_mut(n) {
                    *r = v
                }
            }
            (Pick::OnDelete, Some(i)) => self.foreign[i].draft.on_delete = act(actions.0),
            (Pick::OnUpdate, Some(i)) => self.foreign[i].draft.on_update = act(actions.1),
            (Pick::Engine, _) => {
                self.properties.access_method = v;
                // A row format of the former engine may not exist in this one.
                if !self.properties.row_format.is_empty() && !sql::row_formats(&self.properties.access_method, "").contains(&self.properties.row_format) {
                    self.properties.row_format = "default".into();
                }
            }
            (Pick::Space, _) => self.properties.tablespace = v,
            (Pick::Persistence, _) => self.properties.persistence = Some(if v == "Unlogged" { DbPersistence::Unlogged } else { DbPersistence::Permanent }),
            (Pick::RowFormat, _) => self.properties.row_format = v,
            (Pick::Compression, _) => self.properties.compression = v,
            _ => {}
        }
        self.read_target(a);
        self.default_refs();
        self.changed();
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        if let Some(Hit::Dialog(id)) = a.pressed
            && let Some(f) = self.at(id)
        {
            self.fields[f as usize].click(a, self.rects[f as usize], x, y, true, 1);
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        let key = VIRTUAL_KEY(vk);
        if self.tab == Tab::Columns && !m.ctrl && !m.alt && (key == VK_UP || key == VK_DOWN) && self.ready {
            self.step(if key == VK_UP { -1 } else { 1 });
            self.read_target(a);
            return true;
        }
        if key == VK_RETURN && m.ctrl {
            self.submit(a);
            return true;
        }
        if !self.typing() {
            return false;
        }
        let f = self.focus;
        let before = self.text(f).to_owned();
        let used = self.fields[f as usize].key(vk, m, a.hwnd);
        if self.text(f) != before {
            self.typed(f);
            self.read_target(a);
        }
        used
    }
    fn char(&mut self, a: &mut App, ch: char) -> bool {
        if !self.typing() {
            return false;
        }
        let used = self.fields[self.focus as usize].char(ch);
        if used {
            self.typed(self.focus);
            self.read_target(a);
        }
        used
    }
    fn wheel(&mut self, a: &mut App, _: f32, _: f32, lines: f32) {
        match a.hover {
            Some(Hit::Dialog(PREVIEW)) => self.preview.wheel(lines),
            Some(Hit::Dialog(KEYS | KEY_COLUMN..REF_COLUMN)) => self.keys_scroll += lines * ROW_H,
            _ => self.scroll += lines * ROW_H,
        }
    }
    fn text_cursor(&self, id: u32) -> bool {
        self.at(id).is_some()
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        let s = match id {
            ADD_COLUMN => "Add Column",
            ADD_UNIQUE => "Add Unique Key",
            ADD_INDEX => "Add Index",
            ADD_FOREIGN => "Add Foreign Key",
            ADD_CHECK => "Add Check",
            REMOVE => self.removal()?,
            _ => return None,
        };
        Some((s.into(), ""))
    }
}
