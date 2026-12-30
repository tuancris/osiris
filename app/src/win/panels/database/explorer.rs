//! The Database tool window: data source → database → schema → folders of tables, views,
//! routines and sequences → table → columns, keys, foreign keys, indexes and triggers. Every
//! level is read when it is first opened. A database other than the data source's own is the
//! target `<id>:<database>` (see `ide_db::split_target`), which every `DbManager` call takes.

use super::diagram::{self, Part, Want};
use super::objdlg::{self, What};
use super::objects::{self, Kind, Object, SCRIPTS, Script};
use super::sqltext::quote_ident;
use super::*;
use crate::win::dialogs::{ConfirmDialog, InputDialog};
use crate::win::gfx::{Align, Font};
use crate::win::navwin::tree::{Ev, Node, Tree};
use crate::win::navwin::{ROWS, label};
use crate::win::{input, sys};
use ide_core::{CancellationToken, IdeResult};
use ide_db::{Databases, DbObjectKind, DbVisibilityChange, SchemaObjects, TableDetails, TableInfo, TableSize, source::DbSchemaSelection, split_target};
use std::collections::{HashMap, HashSet};

const T: Tool = Tool::Database;

// Ids below 100 are the toolbar's and the New menu's (see `vendors`); 100 and 101 the tree's.
pub(super) const PROPERTIES: u32 = 1;
pub(super) const REFRESH: u32 = 2;
const DISCONNECT: u32 = 3;
const EDIT_DATA: u32 = 5;
const DDL: u32 = 6;
const NEW_FOLDER: u32 = 7;
const REMOVE: u32 = 16;
const CONSOLE: u32 = 17;
const EXPAND: u32 = 200;
const COLLAPSE: u32 = 201;
const RENAME: u32 = 202;
const DROP: u32 = 203;
const TRUNCATE: u32 = 204;
const COPY_REF: u32 = 205;
const DDL_COPY: u32 = 206;
const DDL_CONSOLE: u32 = 207;
const NEW_DATABASE: u32 = 208;
const NEW_SCHEMA: u32 = 209;
const DUPLICATE: u32 = 210;
const REFERENCED: u32 = 211;
const DIAGRAM: u32 = 212;
const FOLDER_RENAME: u32 = 213;
const FOLDER_DELETE: u32 = 214;
const SCRIPT: u32 = 220;
const NEW_TABLE: u32 = 230;
const NEW_COLUMN: u32 = 231;
const MODIFY: u32 = 232;
const SIZES: u32 = 233;
/// The objects Search Everywhere lists, by their place in `FOUND`.
const FOUND_ID: u32 = 10_000_000;
const DUMP: u32 = 250;
const RESTORE: u32 = 251;
const RUN_SCRIPT: u32 = 252;
const TO_ROOT: u32 = 300;
const TO_FOLDER: u32 = 301;
const PICK_ALL: u32 = 999;
const PICK: u32 = 1000;
const COMPARE: u32 = 5000;
/// The "3 of 6" button of a node, by node index.
const BADGE: u32 = 5_000_000;

/// Something read from the server. The former value stays while it is read again.
struct Load<V> {
    seq: u64,
    value: Option<Result<V, String>>,
}
pub(super) type Key2 = (String, String);
pub(super) type Key3 = (String, String, String);
pub(super) type Members = (Vec<TableInfo>, SchemaObjects);

/// Where a node is: the connection target, schema and table.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct At {
    pub target: String,
    pub schema: String,
    pub table: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Dir {
    Tables,
    Views,
    MatViews,
    Routines,
    Packages,
    Sequences,
    Stages,
    Streams,
    Tasks,
    Pipes,
    FileFormats,
}
const DIRS: [(Dir, &str); 11] = [
    (Dir::Tables, "tables"),
    (Dir::Views, "views"),
    (Dir::MatViews, "materialized views"),
    (Dir::Routines, "routines"),
    (Dir::Packages, "packages"),
    (Dir::Sequences, "sequences"),
    (Dir::Stages, "stages"),
    (Dir::Streams, "streams"),
    (Dir::Tasks, "tasks"),
    (Dir::Pipes, "pipes"),
    (Dir::FileFormats, "file formats"),
];

#[derive(Clone, PartialEq, Debug)]
enum Item {
    Folder(String),
    Source(String),
    Database { target: String, name: String, current: bool },
    Schema(At),
    Dir(At, Dir),
    Table(At, DbTableKind),
    Group(At),
    Column { at: At, name: String, primary: bool, foreign: bool },
    Key(At),
    ForeignKey { at: At, schema: String, table: String },
    Index(At, String),
    Trigger(At, String),
    Routine { at: At, name: String, arguments: String, procedure: bool },
    Package(At, String),
    Sequence(At, String),
    Other(At, Dir),
    /// Loading, empty, or what went wrong.
    Message(bool),
}

pub(super) struct Row {
    item: Item,
    detail: String,
    /// "3 of 6": the databases or schemas shown, and how many there are.
    badge: String,
}

pub enum Msg {
    /// Shows a table in the tree, or (`true`) opens its rows.
    Go(At, DbTableKind, bool),
    Databases(String, u64, Result<Databases, String>),
    Schemas(String, u64, Result<Vec<String>, String>),
    Members(Key2, u64, Result<Members, String>),
    Details(Key3, u64, Result<TableDetails, String>),
    Sizes(Key2, u64, Result<HashMap<String, TableSize>, String>),
    /// The data sources were edited.
    Sources(Option<PathBuf>, Result<(), String>),
    /// A statement ran on a target; the title is for its error.
    Ran(String, String, Result<(), String>),
    /// SQL for the clipboard, or for the console of a target.
    Sql(Option<String>, Result<String, String>),
}

/// The open "3 of 6" menu.
struct Pick {
    source: String,
    /// Schemas of this database; `None`: the source's own databases or schemas.
    database: Option<String>,
    databases: bool,
    available: Vec<String>,
    shown: Vec<String>,
    current: String,
    x: f32,
    y: f32,
}

#[derive(Default)]
pub(super) struct Explorer {
    ready: bool,
    anchor: R,
    root: Option<PathBuf>,
    sources: Vec<DataSource>,
    folders: Vec<DbSourceFolder>,
    tree: Tree<Row>,
    /// Keys of the expanded nodes.
    open: HashSet<String>,
    seq: u64,
    databases: HashMap<String, Load<Databases>>,
    schemas: HashMap<String, Load<Vec<String>>>,
    members: HashMap<Key2, Load<Members>>,
    details: HashMap<Key3, Load<TableDetails>>,
    /// Read only with Show Table Sizes.
    sizes: HashMap<Key2, Load<HashMap<String, TableSize>>>,
    /// A node to select once it is there.
    want: Option<String>,
    /// A table to show once its data source has told its databases.
    goal: Option<(At, DbTableKind)>,
    pick: Option<Pick>,
    /// Compare Schema with ▸: the target and its schemas.
    compare: Vec<String>,
}

fn source_key(id: &str) -> String {
    format!("s:{id}")
}
fn database_key(id: &str, name: &str) -> String {
    format!("s:{id}/@{name}")
}
fn join(key: &str, name: &str) -> String {
    format!("{key}/{name}")
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// PostgreSQL, SQL Server and Snowflake servers hold several databases.
pub(super) fn lists_databases(s: &DataSource) -> bool {
    matches!(s.driver, D::Postgres | D::SqlServer | D::Snowflake) && !s.options.single_database
}

/// The names the tree shows: all, or those matching a picked name or pattern.
fn shown(names: &[String], all: bool, chosen: &[String], keep: &str) -> Vec<String> {
    let hit = |n: &String| all || n == keep || chosen.iter().map(|p| p.trim()).any(|p| !p.is_empty() && source::schema_matches(p, n));
    names.iter().filter(|n| hit(n)).cloned().collect()
}

/// Schemas tab › Object filter.
fn passes(name: &str, filter: &str) -> bool {
    let mut any = false;
    let name = name.to_lowercase();
    for p in filter.split(|c: char| c == ',' || c.is_whitespace()).filter(|p| !p.is_empty()) {
        any = true;
        if source::schema_matches(&p.to_lowercase(), &name) {
            return true;
        }
    }
    !any
}

fn table_dir(k: DbTableKind) -> Dir {
    match k {
        DbTableKind::View => Dir::Views,
        DbTableKind::MaterializedView => Dir::MatViews,
        DbTableKind::Table => Dir::Tables,
    }
}
fn other_dir(kind: &str) -> Option<Dir> {
    Some(match kind {
        "stage" => Dir::Stages,
        "stream" => Dir::Streams,
        "task" => Dir::Tasks,
        "pipe" => Dir::Pipes,
        "fileFormat" => Dir::FileFormats,
        _ => return None,
    })
}

/// Collects the nodes, all branches with the expanded ones marked in `open`.
struct Build<'a> {
    out: Vec<Node<Row>>,
    open: &'a HashSet<String>,
}
impl Build<'_> {
    /// Adds a node; whether its children are to follow.
    fn add(&mut self, key: &str, depth: usize, branch: bool, label: &str, item: Item, detail: String, badge: String) -> bool {
        self.out.push(Node::new(key, depth, branch, label, Row { item, detail, badge }));
        branch && self.open.contains(key)
    }
    fn leaf(&mut self, key: String, depth: usize, label: &str, item: Item, detail: String) {
        self.add(&key, depth, false, label, item, detail, String::new());
    }
    fn message(&mut self, key: &str, depth: usize, text: &str, error: bool) {
        self.leaf(join(key, "?"), depth, &one_line(text), Item::Message(error), String::new());
    }
    /// The value, or a row that says why there is none.
    fn value<'v, V>(&mut self, key: &str, depth: usize, l: Option<&'v Load<V>>) -> Option<&'v V> {
        match l.and_then(|l| l.value.as_ref()) {
            Some(Ok(v)) => return Some(v),
            Some(Err(e)) => self.message(key, depth, e, true),
            None => self.message(key, depth, "Loading…", false),
        }
        None
    }
}

impl Item {
    /// The connection target it belongs to.
    fn target(&self) -> Option<&str> {
        match self {
            Self::Folder(_) | Self::Message(_) => None,
            Self::Source(id) => Some(id),
            Self::Database { target, .. } => Some(target),
            _ => self.at().map(|a| a.target.as_str()),
        }
    }
    fn at(&self) -> Option<&At> {
        match self {
            Self::Folder(_) | Self::Source(_) | Self::Database { .. } | Self::Message(_) => None,
            Self::Schema(at) | Self::Dir(at, _) | Self::Table(at, _) | Self::Group(at) | Self::Key(at) | Self::Index(at, _) | Self::Trigger(at, _) | Self::Package(at, _) | Self::Sequence(at, _) | Self::Other(at, _) => Some(at),
            Self::Column { at, .. } | Self::ForeignKey { at, .. } | Self::Routine { at, .. } => Some(at),
        }
    }
    /// The table it is, or is inside of.
    fn table(&self) -> Option<&At> {
        self.at().filter(|a| !a.table.is_empty())
    }
    /// What Rename, Drop and Copy Reference work on.
    fn object(&self) -> Option<Object> {
        let at = self.at()?;
        let make = |kind, name: &str, arguments: &str| Some(Object { kind, schema: at.schema.clone(), table: at.table.clone(), name: name.into(), arguments: arguments.into() });
        match self {
            Self::Schema(at) => make(Kind::Schema, &at.schema, ""),
            Self::Table(at, k) => make(match k { DbTableKind::Table => Kind::Table, DbTableKind::View => Kind::View, DbTableKind::MaterializedView => Kind::MatView }, &at.table, ""),
            Self::Column { name, .. } => make(Kind::Column, name, ""),
            Self::Index(_, n) => make(Kind::Index, n, ""),
            Self::Trigger(_, n) => make(Kind::Trigger, n, ""),
            Self::Routine { name, arguments, procedure, .. } => make(if *procedure { Kind::Procedure } else { Kind::Function }, name, arguments),
            Self::Package(_, n) => make(Kind::Package, n, ""),
            Self::Sequence(_, n) => make(Kind::Sequence, n, ""),
            _ => None,
        }
    }
    /// What Go to DDL reads: a routine, package, trigger or sequence by its kind, else the table.
    fn ddl(&self) -> Option<(At, Option<(DbObjectKind, String)>)> {
        let at = self.at()?.clone();
        let kind = match self {
            Self::Routine { name, procedure, .. } => (if *procedure { DbObjectKind::Procedure } else { DbObjectKind::Function }, name.clone()),
            Self::Package(_, n) => (DbObjectKind::Package, n.clone()),
            Self::Sequence(_, n) => (DbObjectKind::Sequence, n.clone()),
            Self::Trigger(_, n) => (DbObjectKind::Trigger, n.clone()),
            _ if !at.table.is_empty() => return Some((at, None)),
            _ => return None,
        };
        Some((at, Some(kind)))
    }
    fn icon(&self) -> Option<icons::Icon> {
        Some(match self {
            Self::Source(_) | Self::Message(false) => return None,
            Self::Message(true) => icons::ERROR,
            Self::Folder(_) | Self::Dir(..) | Self::Group(_) => ic::FOLDER,
            Self::Database { .. } => ic::DATABASE,
            Self::Schema(_) => ic::SCHEMA,
            Self::Table(_, DbTableKind::View) => ic::VIEW,
            Self::Table(_, DbTableKind::MaterializedView) => ic::MATVIEW,
            Self::Table(..) | Self::Other(_, Dir::Streams) => ic::TABLE,
            Self::Column { primary: true, .. } => ic::COLUMN_KEY,
            Self::Column { foreign: true, .. } => ic::COLUMN_FK,
            Self::Column { .. } => ic::COLUMN,
            Self::Key(_) => ic::KEY,
            Self::ForeignKey { .. } => ic::FOREIGN_KEY,
            Self::Index(..) => ic::INDEX,
            Self::Trigger(..) => ic::TRIGGER,
            Self::Sequence(..) => ic::SEQUENCE,
            Self::Other(_, Dir::Stages) => ic::FOLDER,
            Self::Routine { .. } | Self::Package(..) | Self::Other(..) => ic::ROUTINE,
        })
    }
}

impl Explorer {
    /// Reads the data sources again. What was loaded of an unchanged one stays.
    pub fn reload(&mut self, a: &mut App) {
        let db = engine(a.notify()).db(a.project.as_deref());
        self.root = a.project.clone();
        self.ready = true;
        sqlbar::refresh();
        match db.sources() {
            Ok(mut v) => {
                v.sort_by_key(|s| s.name.to_lowercase());
                let old = std::mem::replace(&mut self.sources, v);
                for s in &old {
                    // Visibility rules only change what is shown.
                    let same = self.sources.iter().any(|n| {
                        let mut o = s.clone();
                        o.introspection = n.introspection.clone();
                        o.name = n.name.clone();
                        o == *n && s.introspection.show_system == n.introspection.show_system && s.introspection.show_templates == n.introspection.show_templates
                    });
                    if !same {
                        self.forget(&s.id);
                    }
                }
            }
            Err(e) => a.notice("Cannot read the data sources", e.message, 2, vec![]),
        }
        self.folders.clear();
        if let Some(p) = &self.root {
            match source::load_folders(p) {
                Ok(mut v) => {
                    v.sort_by_key(|f| (f.order, f.name.to_lowercase()));
                    self.folders = v
                }
                Err(e) => a.notice("Cannot read the data source folders", e.message, 2, vec![]),
            }
        }
        self.rebuild();
    }

    /// A data source was added or edited in its dialog: it opens, like after connecting.
    pub fn saved(&mut self, a: &mut App, id: &str) {
        self.reload(a);
        if let Some(f) = self.folders.iter().find(|f| f.sources.iter().any(|s| s == id)) {
            self.open.insert(format!("f:{}", f.id));
        }
        self.want = Some(source_key(id));
        self.rebuild();
        self.expand(a, &source_key(id));
    }

    fn source(&self, target: &str) -> Option<&DataSource> {
        let id = split_target(target).0;
        self.sources.iter().find(|s| s.id == id)
    }
    /// The data source as the rest of the database tools take it, bound to the target's database.
    fn bound(&self, target: &str) -> Option<DataSource> {
        self.source(target).map(|s| sqlbar::on_target(s, target))
    }
    fn lead(&self) -> Option<&Item> {
        self.tree.lead_node().map(|n| &n.data.item)
    }
    /// The target the toolbar works on: the selection's, or the only data source.
    fn target(&self) -> Option<String> {
        match self.lead() {
            Some(i) => i.target().map(str::to_owned),
            None if self.sources.len() == 1 => Some(self.sources[0].id.clone()),
            None => None,
        }
    }
    fn live(&self, id: &str) -> bool {
        self.databases.get(id).is_some_and(|l| matches!(l.value, Some(Ok(_))))
            || self.schemas.iter().any(|(t, l)| split_target(t).0 == id && matches!(l.value, Some(Ok(_))))
    }

    /// Drops what target `id` loaded, and closes its nodes.
    pub(super) fn forget(&mut self, id: &str) {
        let (source, database) = split_target(id);
        let gone = |t: &str| t == id || database.is_none() && split_target(t).0 == source;
        self.databases.retain(|k, _| !gone(k));
        self.schemas.retain(|k, _| !gone(k));
        self.members.retain(|k, _| !gone(&k.0));
        self.sizes.retain(|k, _| !gone(&k.0));
        self.details.retain(|k, _| !gone(&k.0));
        let node = database.map_or_else(|| source_key(source), |d| database_key(source, d));
        self.open.retain(|k| *k != node && !k.starts_with(&format!("{node}/")));
    }

    // ------------------------------------------------------------ loading

    /// Reads what a node shows, unless it is there already (`again`: even then).
    fn load(&mut self, a: &App, item: &Item, again: bool) {
        fn due<K: std::hash::Hash + Eq, V>(m: &mut HashMap<K, Load<V>>, k: K, seq: &mut u64, again: bool) -> Option<u64> {
            *seq += 1;
            let l = m.entry(k).or_insert(Load { seq: 0, value: None });
            // Nothing is on its way before the first request, and an error is worth another try.
            let go = again || l.seq == 0 || matches!(l.value, Some(Err(_)));
            if matches!(l.value, Some(Err(_))) && go {
                l.value = None;
            }
            go.then(|| {
                l.seq = *seq;
                *seq
            })
        }
        let e = engine(a.notify());
        let db = e.db(a.project.as_deref());
        match item {
            Item::Source(id) => {
                let Some(s) = self.source(id) else { return };
                if !lists_databases(s) {
                    return self.load_schemas(a, id.clone(), again);
                }
                let id = id.clone();
                if let Some(seq) = due(&mut self.databases, id.clone(), &mut self.seq, again) {
                    e.run(Inbox::Explorer, async move {
                        let r = db.databases(&id).await.map_err(engine::msg);
                        Msg::Databases(id, seq, r)
                    });
                }
            }
            Item::Database { target, .. } => self.load_schemas(a, target.clone(), again),
            Item::Schema(at) => {
                let k = (at.target.clone(), at.schema.clone());
                if let Some(seq) = due(&mut self.members, k.clone(), &mut self.seq, again) {
                    e.run(Inbox::Explorer, async move {
                        let r = match db.tables(&k.0, &k.1).await {
                            // A server that refuses the catalog of routines still lists its tables.
                            Ok(t) => Ok((t, db.schema_objects(&k.0, &k.1).await.unwrap_or_default())),
                            Err(e) => Err(engine::msg(e)),
                        };
                        Msg::Members(k, seq, r)
                    });
                }
                let k = (at.target.clone(), at.schema.clone());
                if sizes_on()
                    && let Some(seq) = due(&mut self.sizes, k.clone(), &mut self.seq, again)
                {
                    let db = e.db(a.project.as_deref());
                    e.run(Inbox::Explorer, async move {
                        // The tables themselves are what connects.
                        let r = match db.schemas(&k.0).await {
                            Ok(_) => db.connected_table_sizes(&k.0, &k.1).await,
                            Err(e) => Err(e),
                        };
                        Msg::Sizes(k, seq, r.map(|v| v.into_iter().map(|s| (s.name.clone(), s)).collect()).map_err(engine::msg))
                    });
                }
            }
            Item::Table(at, _) => {
                let k = (at.target.clone(), at.schema.clone(), at.table.clone());
                if let Some(seq) = due(&mut self.details, k.clone(), &mut self.seq, again) {
                    e.run(Inbox::Explorer, async move {
                        let r = db.table_details(&k.0, &k.1, &k.2).await.map_err(engine::msg);
                        Msg::Details(k, seq, r)
                    });
                }
            }
            _ => {}
        }
    }
    fn load_schemas(&mut self, a: &App, target: String, again: bool) {
        let l = self.schemas.entry(target.clone()).or_insert(Load { seq: 0, value: None });
        if !again && l.seq != 0 && !matches!(l.value, Some(Err(_))) {
            return;
        }
        if matches!(l.value, Some(Err(_))) {
            l.value = None;
        }
        self.seq += 1;
        l.seq = self.seq;
        let seq = self.seq;
        let e = engine(a.notify());
        let db = e.db(a.project.as_deref());
        e.run(Inbox::Explorer, async move {
            let r = db.schemas(&target).await.map_err(engine::msg);
            Msg::Schemas(target, seq, r)
        });
    }

    /// Reads the open nodes under the selection again; closed ones when they open next.
    fn refresh(&mut self, a: &App) {
        let Some(i) = self.tree.lead else {
            for i in 0..self.tree.nodes.len() {
                if self.tree.nodes[i].depth == 0 {
                    self.refresh_at(a, i);
                }
            }
            return self.rebuild();
        };
        self.refresh_at(a, i);
        self.rebuild();
    }
    fn refresh_at(&mut self, a: &App, i: usize) {
        // Folders and leaves belong to the table or schema they are listed in.
        let mut top = i;
        while !matches!(self.tree.nodes[top].data.item, Item::Folder(_) | Item::Source(_) | Item::Database { .. } | Item::Schema(_) | Item::Table(..)) {
            let Some(p) = self.tree.parent(top) else { return };
            top = p;
        }
        let nodes: Vec<(Item, bool)> = std::iter::once(top).chain(self.tree.below(top)).map(|j| (self.tree.nodes[j].data.item.clone(), self.tree.is_open(j))).collect();
        // What is closed is read when it opens again.
        let open: Vec<&Item> = nodes.iter().filter(|(_, o)| *o).map(|(n, _)| n).collect();
        let inside = |t: &str, schema: Option<&str>| match &nodes[0].0 {
            Item::Source(id) => split_target(t).0 == id,
            Item::Database { target, .. } => t == target,
            Item::Schema(at) => t == at.target && schema == Some(&at.schema),
            _ => false,
        };
        self.schemas.retain(|k, _| !inside(k, None) || open.iter().any(|n| matches!(n, Item::Source(t) | Item::Database { target: t, .. } if t == k)));
        self.members.retain(|k, _| !inside(&k.0, Some(&k.1)) || open.iter().any(|n| matches!(n, Item::Schema(at) if at.target == k.0 && at.schema == k.1)));
        self.details.retain(|k, _| !inside(&k.0, Some(&k.1)) || open.iter().any(|n| matches!(n, Item::Table(at, _) if at.target == k.0 && at.schema == k.1 && at.table == k.2)));
        for (n, open) in &nodes {
            if *open || *n == nodes[0].0 && !matches!(n, Item::Folder(_)) {
                self.load(a, n, true);
            }
        }
    }

    fn expand(&mut self, a: &App, key: &str) {
        self.open.insert(key.to_owned());
        if let Some(n) = self.tree.nodes.iter().find(|n| n.key == key) {
            let item = n.data.item.clone();
            self.load(a, &item, false);
        }
        self.rebuild();
    }

    /// Takes over what a key or click opened and closed.
    fn sync(&mut self, a: &App) {
        let mut opened = Vec::new();
        let mut changed = false;
        for i in 0..self.tree.nodes.len() {
            let n = &self.tree.nodes[i];
            if !n.branch {
                continue;
            }
            if self.tree.is_open(i) {
                if self.open.insert(n.key.clone()) {
                    opened.push(n.data.item.clone());
                    changed = true;
                }
            } else {
                changed |= self.open.remove(&n.key);
            }
        }
        for i in &opened {
            self.load(a, i, false);
        }
        if changed {
            self.rebuild();
        }
    }

    /// Opens every node whose contents are there: connects to nothing and runs no query.
    fn expand_all(&mut self) {
        loop {
            let before = self.open.len();
            for n in self.tree.nodes.iter().filter(|n| n.branch) {
                let there = match &n.data.item {
                    Item::Source(id) => self.databases.contains_key(id) || self.schemas.contains_key(id),
                    Item::Database { target, .. } => self.schemas.contains_key(target),
                    Item::Schema(at) => self.members.contains_key(&(at.target.clone(), at.schema.clone())),
                    Item::Table(at, _) => self.details.contains_key(&(at.target.clone(), at.schema.clone(), at.table.clone())),
                    _ => true,
                };
                if there {
                    self.open.insert(n.key.clone());
                }
            }
            if self.open.len() == before {
                break;
            }
            self.rebuild();
        }
    }

    // ----------------------------------------------------------- the tree

    fn rebuild(&mut self) {
        let open = std::mem::take(&mut self.open);
        let mut b = Build { out: Vec::new(), open: &open };
        let grouped: HashSet<&str> = self.folders.iter().flat_map(|f| f.sources.iter().map(String::as_str)).collect();
        for f in &self.folders {
            let key = format!("f:{}", f.id);
            let inside: Vec<&DataSource> = self.sources.iter().filter(|s| f.sources.contains(&s.id)).collect();
            if b.add(&key, 0, true, &f.name, Item::Folder(f.id.clone()), inside.len().to_string(), String::new()) {
                for s in &inside {
                    self.add_source(&mut b, s, 1);
                }
                if inside.is_empty() {
                    b.message(&key, 1, "Empty", false);
                }
            }
        }
        for s in self.sources.iter().filter(|s| !grouped.contains(s.id.as_str())) {
            self.add_source(&mut b, s, 0);
        }
        let nodes = b.out;
        self.tree.set_open_only(nodes, &open);
        self.open = open;
        if let Some(k) = self.want.take()
            && !self.tree.select_key(&k)
        {
            self.want = Some(k)
        }
    }

    fn shown_schemas(s: &DataSource, names: &[String], database: Option<&str>) -> Vec<String> {
        let i = &s.introspection;
        match database.and_then(|d| i.schemas_by_database.get(d)) {
            Some(rule) => names.iter().filter(|n| rule.all || rule.names.contains(n)).cloned().collect(),
            None => shown(names, i.all_schemas, &i.schemas, ""),
        }
    }

    fn add_source(&self, b: &mut Build, s: &DataSource, depth: usize) {
        let key = source_key(&s.id);
        let item = Item::Source(s.id.clone());
        let detail = if s.global { "global".into() } else { String::new() };
        if !lists_databases(s) {
            let names = self.schemas.get(&s.id).and_then(|l| l.value.as_ref()).and_then(|r| r.as_ref().ok());
            let badge = names.filter(|_| s.driver != D::Sqlite).map(|n| format!("{} of {}", Self::shown_schemas(s, n, None).len(), n.len())).unwrap_or_default();
            if b.add(&key, depth, true, &s.name, item, detail, badge) {
                self.add_schemas(b, s, &s.id, None, &key, depth + 1);
            }
            return;
        }
        let l = self.databases.get(&s.id);
        let i = &s.introspection;
        let pick = |d: &Databases| shown(&d.names, i.all_databases, &i.databases, &d.current);
        let badge = l.and_then(|l| l.value.as_ref()).and_then(|r| r.as_ref().ok()).map(|d| format!("{} of {}", pick(d).len(), d.names.len())).unwrap_or_default();
        if !b.add(&key, depth, true, &s.name, item, detail, badge) {
            return;
        }
        let Some(d) = b.value(&key, depth + 1, l) else { return };
        for name in pick(d) {
            let current = name == d.current;
            let target = if current { s.id.clone() } else { format!("{}:{name}", s.id) };
            let key = database_key(&s.id, &name);
            let names = self.schemas.get(&target).and_then(|l| l.value.as_ref()).and_then(|r| r.as_ref().ok());
            let badge = names.map(|n| format!("{} of {}", Self::shown_schemas(s, n, Some(&name)).len(), n.len())).unwrap_or_default();
            if b.add(&key, depth + 1, true, &name, Item::Database { target: target.clone(), name: name.clone(), current }, String::new(), badge) {
                self.add_schemas(b, s, &target, Some(&name), &key, depth + 2);
            }
        }
    }

    fn add_schemas(&self, b: &mut Build, s: &DataSource, target: &str, database: Option<&str>, parent: &str, depth: usize) {
        let Some(names) = b.value(parent, depth, self.schemas.get(target)) else { return };
        let names = Self::shown_schemas(s, names, database);
        if names.is_empty() {
            b.message(parent, depth, "Empty", false);
        }
        for schema in names {
            let key = format!("{parent}/{schema}");
            let at = At { target: target.into(), schema, table: String::new() };
            if b.add(&key, depth, true, &at.schema, Item::Schema(at.clone()), String::new(), String::new()) {
                self.add_members(b, s, &at, &key, depth + 1);
            }
        }
    }

    fn add_members(&self, b: &mut Build, s: &DataSource, at: &At, parent: &str, depth: usize) {
        let Some((tables, o)) = b.value(parent, depth, self.members.get(&(at.target.clone(), at.schema.clone()))) else { return };
        let ok = |n: &str| passes(n, &s.introspection.object_filter);
        let sizes = self.sizes.get(&(at.target.clone(), at.schema.clone())).filter(|_| sizes_on()).and_then(|l| l.value.as_ref()).and_then(|r| r.as_ref().ok());
        let mut any = false;
        for (dir, name) in DIRS {
            let count = match dir {
                Dir::Tables | Dir::Views | Dir::MatViews => tables.iter().filter(|t| table_dir(t.kind) == dir && ok(&t.name)).count(),
                Dir::Routines => o.routines.iter().filter(|r| ok(&r.name)).count(),
                Dir::Packages => o.packages.iter().filter(|r| ok(&r.name)).count(),
                Dir::Sequences => o.sequences.iter().filter(|r| ok(&r.name)).count(),
                _ => o.others.iter().filter(|r| other_dir(&r.kind) == Some(dir) && ok(&r.name)).count(),
            };
            if count == 0 {
                continue;
            }
            any = true;
            let key = join(parent, name);
            if !b.add(&key, depth, true, name, Item::Dir(at.clone(), dir), count.to_string(), String::new()) {
                continue;
            }
            let d = depth + 1;
            match dir {
                Dir::Tables | Dir::Views | Dir::MatViews => {
                    for t in tables.iter().filter(|t| table_dir(t.kind) == dir && ok(&t.name)) {
                        let key = join(&key, &t.name);
                        let at = At { table: t.name.clone(), ..at.clone() };
                        let mut detail = t.comment.as_deref().map(one_line).unwrap_or_default();
                        if let Some(size) = sizes.and_then(|s| s.get(&t.name)) {
                            let size = crate::win::viewers::size_text(size.total_bytes);
                            detail = if detail.is_empty() { size } else { format!("{size} · {detail}") };
                        }
                        if b.add(&key, d, true, &t.name, Item::Table(at.clone(), t.kind), detail, String::new()) {
                            self.add_details(b, &at, &key, d + 1);
                        }
                    }
                }
                Dir::Routines => {
                    for r in o.routines.iter().filter(|r| ok(&r.name)) {
                        let detail = match &r.returns {
                            Some(t) => format!("({}): {t}", r.arguments),
                            None => format!("({})", r.arguments),
                        };
                        let item = Item::Routine { at: at.clone(), name: r.name.clone(), arguments: r.arguments.clone(), procedure: r.kind == DbObjectKind::Procedure };
                        b.leaf(format!("{key}/{}({})", r.name, r.arguments), d, &r.name, item, one_line(&detail));
                    }
                }
                Dir::Packages => {
                    for p in o.packages.iter().filter(|r| ok(&r.name)) {
                        b.leaf(join(&key, &p.name), d, &p.name, Item::Package(at.clone(), p.name.clone()), String::new());
                    }
                }
                Dir::Sequences => {
                    for q in o.sequences.iter().filter(|r| ok(&r.name)) {
                        b.leaf(join(&key, &q.name), d, &q.name, Item::Sequence(at.clone(), q.name.clone()), q.data_type.clone());
                    }
                }
                _ => {
                    for x in o.others.iter().filter(|r| other_dir(&r.kind) == Some(dir) && ok(&r.name)) {
                        b.leaf(join(&key, &x.name), d, &x.name, Item::Other(at.clone(), dir), one_line(&x.detail));
                    }
                }
            }
        }
        if !any {
            b.message(parent, depth, "Empty", false);
        }
    }

    fn add_details(&self, b: &mut Build, at: &At, parent: &str, depth: usize) {
        let k = (at.target.clone(), at.schema.clone(), at.table.clone());
        let Some(t) = b.value(parent, depth, self.details.get(&k)) else { return };
        let d = depth + 1;
        let group = |b: &mut Build, name: &str, count: usize| {
            let key = join(parent, name);
            (count > 0 && b.add(&key, depth, true, name, Item::Group(at.clone()), count.to_string(), String::new())).then_some(key)
        };
        if let Some(key) = group(b, "columns", t.columns.len()) {
            for c in &t.columns {
                let mut detail = match &c.default {
                    Some(v) => format!("{} = {v}", c.data_type),
                    None => c.data_type.clone(),
                };
                if let Some(c) = &c.comment {
                    detail.push_str(" · ");
                    detail.push_str(c);
                }
                let foreign = t.foreign_keys.iter().any(|f| f.columns.contains(&c.name));
                b.leaf(join(&key, &c.name), d, &c.name, Item::Column { at: at.clone(), name: c.name.clone(), primary: c.primary_key, foreign }, one_line(&detail));
            }
        }
        let primary: Vec<&str> = t.columns.iter().filter(|c| c.primary_key).map(|c| c.name.as_str()).collect();
        if let Some(key) = group(b, "keys", usize::from(!primary.is_empty())) {
            let name = t.indexes.iter().find(|i| i.key == Some(ide_db::DbKeyKind::Primary)).map_or("key #1", |i| i.name.as_str());
            b.leaf(join(&key, "pk"), d, name, Item::Key(at.clone()), format!("({})", primary.join(", ")));
        }
        if let Some(key) = group(b, "foreign keys", t.foreign_keys.len()) {
            for (i, f) in t.foreign_keys.iter().enumerate() {
                let detail = format!("({}) → {} ({})", f.columns.join(", "), f.ref_table, f.ref_columns.join(", "));
                let item = Item::ForeignKey { at: at.clone(), schema: f.ref_schema.clone(), table: f.ref_table.clone() };
                b.leaf(join(&key, &i.to_string()), d, &format!("foreign-key #{}", i + 1), item, detail);
            }
        }
        if let Some(key) = group(b, "indexes", t.indexes.len()) {
            for i in &t.indexes {
                let detail = format!("{}({})", if i.unique { "unique " } else { "" }, i.columns.join(", "));
                b.leaf(join(&key, &i.name), d, &i.name, Item::Index(at.clone(), i.name.clone()), detail);
            }
        }
        if let Some(key) = group(b, "triggers", t.triggers.len()) {
            for g in &t.triggers {
                b.leaf(join(&key, &g.name), d, &g.name, Item::Trigger(at.clone(), g.name.clone()), format!("{} {}", g.timing, g.events).trim().into());
            }
        }
    }

    /// Selects a table, opening and loading what is around it.
    pub(super) fn reveal(&mut self, a: &App, target: &str, schema: &str, table: &str, kind: DbTableKind) {
        let Some(s) = self.source(target).cloned() else { return };
        let mut key = source_key(&s.id);
        if let Some(f) = self.folders.iter().find(|f| f.sources.contains(&s.id)) {
            self.open.insert(format!("f:{}", f.id));
        }
        self.open.insert(key.clone());
        self.load(a, &Item::Source(s.id.clone()), false);
        if lists_databases(&s) {
            let current = self.databases.get(&s.id).and_then(|l| l.value.as_ref()).and_then(|r| r.as_ref().ok()).map(|d| d.current.clone());
            let Some(name) = split_target(target).1.map(str::to_owned).or(current) else {
                self.goal = Some((At { target: target.into(), schema: schema.into(), table: table.into() }, kind));
                return self.rebuild();
            };
            key = database_key(&s.id, &name);
            self.open.insert(key.clone());
            self.load_schemas(a, target.into(), false);
        }
        key = join(&key, schema);
        self.open.insert(key.clone());
        self.load(a, &Item::Schema(At { target: target.into(), schema: schema.into(), table: String::new() }), false);
        let dir = table_dir(kind);
        key = join(&key, DIRS.iter().find(|d| d.0 == dir).map_or("tables", |d| d.1));
        self.open.insert(key.clone());
        self.want = Some(join(&key, table));
        self.rebuild();
    }

    // ------------------------------------------------------------ picking

    /// The "3 of 6" menu of a node: which databases or schemas the tree shows.
    fn open_pick(&mut self, a: &mut App, node: usize, x: f32, y: f32) {
        let Some(item) = self.tree.nodes.get(node).map(|n| n.data.item.clone()) else { return };
        let Some(s) = item.target().and_then(|t| self.source(t)).cloned() else { return };
        let (database, databases, available, now, current) = match &item {
            Item::Source(id) if lists_databases(&s) => {
                let Some(Some(Ok(d))) = self.databases.get(id).map(|l| l.value.as_ref()) else { return };
                let i = &s.introspection;
                (None, true, d.names.clone(), shown(&d.names, i.all_databases, &i.databases, &d.current), d.current.clone())
            }
            Item::Source(target) | Item::Database { target, .. } => {
                let name = match &item {
                    Item::Database { name, .. } => Some(name.clone()),
                    _ => None,
                };
                let Some(Some(Ok(v))) = self.schemas.get(target).map(|l| l.value.as_ref()) else { return };
                let now = Self::shown_schemas(&s, v, name.as_deref());
                (name, false, v.clone(), now, String::new())
            }
            _ => return,
        };
        self.pick = Some(Pick { source: s.id, database, databases, available, shown: now, current, x, y });
        self.pick_menu(a);
    }
    fn pick_menu(&self, a: &mut App) {
        let (Some(p), Some(s)) = (&self.pick, self.pick.as_ref().and_then(|p| self.source(&p.source))) else { return };
        let i = &s.introspection;
        let (all, rules): (bool, &[String]) = match &p.database {
            Some(d) => (i.schemas_by_database.get(d).map_or(i.all_schemas, |r| r.all), &[]),
            None if p.databases => (i.all_databases, &i.databases),
            None => (i.all_schemas, &i.schemas),
        };
        // Patterns are edited where they were typed.
        let patterns = !all && rules.iter().any(|r| r.contains(['*', '?']));
        let what = if p.databases { "All databases" } else { "All schemas" };
        let mut v = vec![MenuItem::new(what, Action::Panel(T, PICK_ALL)).checked(all), MenuItem::sep()];
        for (i, n) in p.available.iter().take((COMPARE - PICK) as usize).enumerate() {
            v.push(MenuItem::new(n.clone(), Action::Panel(T, PICK + i as u32)).checked(p.shown.contains(n)).enabled(!patterns && *n != p.current));
        }
        a.open_menu(v, p.x, p.y);
    }
    fn picked(&mut self, a: &mut App, id: u32) {
        let Some(p) = &mut self.pick else { return };
        let all = id == PICK_ALL && p.shown.len() < p.available.len();
        if id == PICK_ALL {
            p.shown = if all { p.available.clone() } else { p.available.iter().filter(|n| **n == p.current).cloned().collect() };
        } else if let Some(n) = p.available.get((id - PICK) as usize) {
            if let Some(i) = p.shown.iter().position(|s| s == n) {
                p.shown.remove(i);
            } else {
                p.shown.push(n.clone());
            }
        }
        let selection = DbSchemaSelection { all, names: if all { vec![] } else { p.shown.clone() } };
        let change = match &p.database {
            Some(d) => DbVisibilityChange::DatabaseSchemas { database: d.clone(), selection: Some(selection) },
            None if p.databases => DbVisibilityChange::Databases { selection },
            None => DbVisibilityChange::Schemas { selection },
        };
        let db = engine(a.notify()).db(a.project.as_deref());
        if let Err(e) = db.save_source_visibility(&p.source, &p.available, change) {
            a.notice("Cannot save the data source", e.message, 2, vec![]);
            return;
        }
        self.reload(a);
        self.pick_menu(a);
    }

    // ------------------------------------------------------------ actions

    /// The selected nodes.
    fn selected(&self) -> Vec<&Item> {
        self.tree.sel.iter().filter_map(|&i| self.tree.nodes.get(i)).map(|n| &n.data.item).collect()
    }
    /// Show Diagram: the tables of the selected schemas and folders, or the selected tables with
    /// the ones linked to them.
    fn diagram(&self) -> Option<Want> {
        let mut parts: Vec<Part> = Vec::new();
        let items = self.selected();
        for i in &items {
            let (at, kind) = match i {
                Item::Schema(at) => (at, DbTableKind::Table),
                Item::Dir(at, Dir::Tables) => (at, DbTableKind::Table),
                Item::Dir(at, Dir::Views) => (at, DbTableKind::View),
                Item::Dir(at, Dir::MatViews) => (at, DbTableKind::MaterializedView),
                Item::Table(at, _) => {
                    match parts.iter_mut().find(|p| p.names.is_some() && p.target == at.target && p.schema == at.schema) {
                        Some(p) => p.names.get_or_insert_default().push(at.table.clone()),
                        None => parts.push(Part { target: at.target.clone(), schema: at.schema.clone(), names: Some(vec![at.table.clone()]), kind: DbTableKind::Table }),
                    }
                    continue;
                }
                _ => continue,
            };
            parts.push(Part { target: at.target.clone(), schema: at.schema.clone(), names: None, kind });
        }
        let title = match items[..] {
            [Item::Table(at, _)] => at.table.clone(),
            [i] => i.at()?.schema.clone(),
            _ => "Diagram".into(),
        };
        let neighbours = parts.iter().all(|p| p.names.is_some());
        (!parts.is_empty()).then_some(Want { title, parts, neighbours })
    }
    /// A restore or script changed `target`: reads its open nodes again.
    pub fn refresh_target(&mut self, a: &App, target: &str) {
        let id = split_target(target);
        let (source, database) = (source_key(id.0), id.1.map(|d| database_key(id.0, d)));
        let find = |k: &String| self.tree.nodes.iter().position(|n| n.key == *k);
        if let Some(i) = database.as_ref().and_then(find).or_else(|| find(&source)) {
            self.refresh_at(a, i);
        }
        self.rebuild();
    }
    /// What Export and Restore with the client tools, and Run SQL Script, work on.
    fn scope(&self, item: &Item) -> Option<dumpdlg::Scope> {
        let source = self.bound(item.target()?)?;
        let at = item.at().cloned().unwrap_or_default();
        let database = match item {
            Item::Database { name, .. } => name.clone(),
            _ => split_target(&source.id).1.map_or_else(|| source.database.clone(), str::to_owned),
        };
        Some(dumpdlg::Scope { source, database, schema: at.schema, table: at.table })
    }
    fn dump_items(s: &DataSource, restore: bool) -> Vec<MenuItem> {
        let (dump, load) = match s.driver {
            D::Postgres => ("Export with 'pg_dump'…", "Restore with 'pg_restore'/'psql'…"),
            D::Mysql => ("Export with 'mysqldump'…", "Restore with 'mysql'…"),
            _ => return vec![],
        };
        let mut v = vec![MenuItem::new(dump, Action::Panel(T, DUMP))];
        if restore {
            v.push(MenuItem::new(load, Action::Panel(T, RESTORE)).enabled(!s.read_only));
        }
        v
    }
    /// SQL Scripts and Import/Export of a data source, database or schema.
    fn script_items(s: &DataSource) -> Vec<MenuItem> {
        let mut v = vec![MenuItem::sub("SQL Scripts", vec![MenuItem::new("Run SQL Script…", Action::Panel(T, RUN_SCRIPT)).icon(icons::RUN)])];
        let dump = Self::dump_items(s, true);
        if !dump.is_empty() {
            v.push(MenuItem::sub("Import/Export", dump));
        }
        v
    }

    /// Changes the list of data sources in the background.
    fn edit_sources(&self, a: &App, f: impl FnOnce(&mut Vec<DataSource>) + Send + 'static, disconnect: Option<String>) {
        let e = engine(a.notify());
        let (db, root) = (e.db(a.project.as_deref()), a.project.clone());
        e.run(Inbox::Explorer, async move {
            let r: IdeResult<()> = async {
                let mut v = db.sources()?;
                f(&mut v);
                db.save_sources(v).await?;
                if let Some(id) = disconnect {
                    db.disconnect_source(&id).await;
                }
                Ok(())
            }
            .await;
            Msg::Sources(root, r.map_err(engine::msg))
        });
    }
    fn edit_folders(&mut self, a: &mut App, f: impl FnOnce(&mut Vec<DbSourceFolder>)) {
        let Some(root) = &a.project else { return };
        let r = source::load_folders(root).and_then(|mut v| {
            f(&mut v);
            source::save_folders(root, &v)
        });
        match r {
            Ok(()) => self.reload(a),
            Err(e) => a.notice("Cannot save the data source folders", e.message, 2, vec![]),
        }
    }

    /// SQL made from the server's answer: for the clipboard, or the console of `to`.
    fn sql(&self, a: &App, to: Option<String>, f: impl FnOnce(Arc<DbManager>) -> futures_box::Text) {
        let e = engine(a.notify());
        let job = f(e.db(a.project.as_deref()));
        e.run(Inbox::Explorer, async move {
            let r = job.await.map_err(engine::msg);
            Msg::Sql(to, r)
        });
    }

    fn open_data(&self, a: &mut App) {
        if let Some(at) = self.lead().and_then(Item::table).cloned()
            && let Some(s) = self.bound(&at.target)
        {
            output::open_table(a, s, at.schema, at.table)
        }
    }
    fn open_ddl(&self, a: &mut App) {
        if let Some((at, object)) = self.lead().and_then(Item::ddl)
            && let Some(s) = self.bound(&at.target)
        {
            let mut d = Editor::new(a, s, DDL);
            d.object = object;
            d.submit(a, DDL, at.schema, at.table);
            a.open_dialog(Box::new(d))
        }
    }
    fn open_console(&self, a: &mut App) {
        match self.target().and_then(|t| self.bound(&t)) {
            Some(s) => console::open(a, &s),
            None => a.notice("Select a data source", "Add or select a data source to run SQL queries.", 0, vec![]),
        }
    }

    fn react(&mut self, a: &mut App, e: Ev) {
        self.sync(a);
        if e == Ev::Open {
            match self.lead() {
                Some(Item::Table(..) | Item::Column { .. }) => self.open_data(a),
                Some(i) if i.ddl().is_some_and(|d| d.1.is_some()) => self.open_ddl(a),
                Some(Item::ForeignKey { .. }) => self.act(a, REFERENCED, 0., 0.),
                _ => {}
            }
        }
    }
    /// A table opens on Enter and a double click; the other branches expand.
    fn aim(&mut self) {
        self.tree.open_branches = matches!(self.lead(), Some(Item::Table(..)));
    }

    fn rename(&mut self, a: &mut App) {
        match self.lead().cloned() {
            Some(Item::Source(id)) => {
                let Some(s) = self.source(&id) else { return };
                a.open_dialog(Box::new(InputDialog::new("Rename Data Source", "Name:", &s.name, move |a, name| {
                    a.panel::<Explorer, _>(T, |p, a| p.edit_sources(a, move |v| v.iter_mut().filter(|s| s.id == id).for_each(|s| s.name = name.trim().into()), None));
                })))
            }
            Some(Item::Folder(_)) => self.act(a, FOLDER_RENAME, 0., 0.),
            Some(Item::Database { target, name, current: false }) => {
                if let Some(s) = self.bound(&target).filter(|s| !s.read_only && s.driver != D::Snowflake) {
                    objdlg::open(a, s, What::RenameDatabase(name))
                }
            }
            Some(item) => {
                let (Some(o), Some(s)) = (item.object(), item.target().and_then(|t| self.bound(t))) else { return };
                if s.read_only || !objects::can_rename(s.driver, o.kind) {
                    return;
                }
                objdlg::open(a, s, What::Rename(o))
            }
            None => {}
        }
    }

    fn drop(&mut self, a: &mut App) {
        let Some(item) = self.lead().cloned() else { return };
        let Some(s) = item.target().and_then(|t| self.bound(t)) else { return };
        if s.read_only {
            return;
        }
        if let Item::Database { name, current: false, .. } = &item {
            return objdlg::open(a, s, What::DropDatabase(vec![name.clone()]));
        }
        let Some(o) = item.object().filter(|o| objects::can_drop(s.driver, o.kind)) else { return };
        let constraint = item.at().and_then(|at| self.table_details(at)).and_then(|t| t.columns.iter().find(|c| c.name == o.name)).and_then(|c| c.default_constraint.clone());
        objdlg::open(a, s, What::Drop(vec![o], constraint));
    }
    fn table_details(&self, at: &At) -> Option<&TableDetails> {
        self.details.get(&(at.target.clone(), at.schema.clone(), at.table.clone()))?.value.as_ref()?.as_ref().ok()
    }

    /// New Table in the selected schema, or Modify Table on the selected table or column.
    fn design(&mut self, a: &mut App, id: u32) {
        let Some(item) = self.lead().cloned() else { return };
        let Some(at) = item.at().cloned() else { return };
        let Some(s) = self.bound(&at.target).filter(|s| !s.read_only) else { return };
        if id == NEW_TABLE {
            return if s.driver != D::Jdbc { tabledlg::open(a, s, at.schema, None, None, false) };
        }
        if at.table.is_empty() || !tablesql::can_modify(s.driver) {
            return;
        }
        let column = match item {
            Item::Column { name, .. } => Some(name),
            _ => None,
        };
        tabledlg::open(a, s, at.schema, Some(at.table), column, id == NEW_COLUMN)
    }

    fn act(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        let item = self.lead().cloned();
        let source = self.target().and_then(|t| self.source(&t)).cloned();
        match id {
            0 => {
                let (x, y) = if self.anchor.contains(x, y) { (self.anchor.x, self.anchor.b() + 2.) } else { (x, y) };
                a.open_menu(vendors::menu(&self.sources), x, y);
                if let Some(m) = a.menu.as_mut() {
                    m.database = true;
                }
            }
            8 => {
                if let Some(p) = sys::pick(a.hwnd, false) {
                    a.open_dialog(Box::new(Editor::new(a, vendors::file(p), 2)))
                }
            }
            9 => a.open_dialog(Box::new(InputDialog::new("Data Source from URL", "URL", "", vendors::import))),
            10 => vendors::import(a, sys::clipboard_get(a.hwnd).unwrap_or_default()),
            4 | CONSOLE => self.open_console(a),
            REFRESH => {
                if self.sources.is_empty() { self.reload(a) } else { self.refresh(a) }
            }
            DISCONNECT => {
                let Some(t) = self.target() else { return };
                self.forget(&t);
                let e = engine(a.notify());
                let db = e.db(a.project.as_deref());
                e.spawn(async move {
                    if split_target(&t).1.is_some() { db.disconnect(&t).await } else { db.disconnect_source(&t).await }
                });
                self.rebuild();
            }
            EDIT_DATA => self.open_data(a),
            DDL => self.open_ddl(a),
            NEW_FOLDER => a.open_dialog(Box::new(Editor::new(a, DataSource::default(), 7))),
            PROPERTIES => match source {
                Some(s) => a.open_dialog(Box::new(Editor::new(a, s, 1))),
                None => self.act(a, 0, x, y),
            },
            20..=99 => {
                if let Some(s) = vendors::preset(id - 20) {
                    a.open_dialog(Box::new(Editor::new(a, s, id)))
                }
            }
            DUPLICATE => {
                if let Some(mut s) = source {
                    s.id = fresh_id();
                    s.name = (2..).map(|i| format!("{} ({i})", s.name)).find(|n| self.sources.iter().all(|x| x.name != *n)).unwrap_or_default();
                    a.open_dialog(Box::new(Editor::new(a, s, 2)))
                }
            }
            REMOVE => {
                if let Some(s) = source {
                    let text = format!("Remove {} from the project? Database files are kept.", s.name);
                    a.open_dialog(Box::new(ConfirmDialog::new("Remove Data Source", &text, "Remove", move |a| {
                        a.panel::<Explorer, _>(T, |p, a| {
                            let id = s.id.clone();
                            p.edit_sources(a, move |v| v.retain(|x| x.id != id), Some(s.id))
                        });
                    })))
                }
            }
            EXPAND => self.expand_all(),
            COLLAPSE => {
                self.open.clear();
                self.rebuild();
            }
            RENAME => self.rename(a),
            DROP => self.drop(a),
            TRUNCATE => {
                let Some(at) = item.as_ref().and_then(Item::table).cloned() else { return };
                let Some(s) = self.bound(&at.target).filter(|s| !s.read_only) else { return };
                objdlg::open(a, s, What::Truncate { schema: at.schema, table: at.table })
            }
            NEW_TABLE | NEW_COLUMN | MODIFY => self.design(a, id),
            SIZES => {
                crate::state::set("db.sizes", if sizes_on() { "0" } else { "1" });
                let open: Vec<Item> = self.tree.nodes.iter().filter(|n| self.open.contains(&n.key) && matches!(n.data.item, Item::Schema(_))).map(|n| n.data.item.clone()).collect();
                for i in open {
                    self.load(a, &i, false);
                }
                self.rebuild();
            }
            FOUND_ID.. => open_found(a, (id - FOUND_ID) as usize),
            COPY_REF => {
                let Some(item) = item else { return };
                let d = source.map_or(D::Sqlite, |s| s.driver);
                let text = match &item {
                    Item::Source(_) => self.tree.lead_node().map(|n| n.label.clone()),
                    Item::Database { name, .. } => Some(quote_ident(name, d)),
                    _ => item.object().map(|o| objects::reference(d, &o)),
                };
                if let Some(t) = text {
                    sys::clipboard_set(a.hwnd, &t)
                }
            }
            DDL_COPY | DDL_CONSOLE => {
                let Some((at, object)) = item.as_ref().and_then(Item::ddl) else { return };
                let to = (id == DDL_CONSOLE).then(|| at.target.clone());
                self.sql(a, to, move |db| {
                    Box::pin(async move {
                        match object {
                            Some((k, n)) => db.object_ddl(&at.target, &at.schema, k, &n).await,
                            None => db.ddl(&at.target, &at.schema, &at.table).await,
                        }
                    })
                });
            }
            SCRIPT..=224 => {
                let (Some(at), Some(s)) = (item.as_ref().and_then(Item::table).cloned(), source) else { return };
                let kind: Script = SCRIPTS[(id - SCRIPT) as usize].0;
                self.sql(a, Some(at.target.clone()), move |db| {
                    Box::pin(async move {
                        let t = db.table_details(&at.target, &at.schema, &at.table).await?;
                        Ok(objects::script(s.driver, kind, &at.schema, &at.table, &t.columns))
                    })
                });
            }
            NEW_DATABASE => {
                if let Some(s) = source.filter(|s| !s.read_only) {
                    objdlg::open(a, s, What::NewDatabase)
                }
            }
            NEW_SCHEMA => {
                if let Some(s) = self.target().and_then(|t| self.bound(&t)).filter(|s| !s.read_only) {
                    objdlg::open(a, s, What::NewSchema)
                }
            }
            REFERENCED => {
                if let Some(Item::ForeignKey { at, schema, table }) = item {
                    self.reveal(a, &at.target, &schema, &table, DbTableKind::Table)
                }
            }
            DIAGRAM => {
                if let Some(want) = self.diagram() {
                    diagram::open(a, want)
                }
            }
            FOLDER_RENAME => {
                let Some(Item::Folder(id)) = item else { return };
                let name = self.folders.iter().find(|f| f.id == id).map(|f| f.name.clone()).unwrap_or_default();
                a.open_dialog(Box::new(InputDialog::new("Rename Folder", "Name:", &name, move |a, name| {
                    a.panel::<Explorer, _>(T, |p, a| p.edit_folders(a, |v| v.iter_mut().filter(|f| f.id == id).for_each(|f| f.name = name.trim().into())));
                })))
            }
            FOLDER_DELETE => {
                let Some(Item::Folder(id)) = item else { return };
                a.open_dialog(Box::new(ConfirmDialog::new("Delete Folder", "Its data sources move to the root.", "Delete", move |a| {
                    a.panel::<Explorer, _>(T, |p, a| p.edit_folders(a, |v| v.retain(|f| f.id != id)));
                })))
            }
            DUMP | RESTORE => {
                if let Some(scope) = item.as_ref().and_then(|i| self.scope(i)) {
                    let d = dumpdlg::DumpDialog::new(a, scope, id == RESTORE);
                    a.open_dialog(Box::new(d));
                }
            }
            RUN_SCRIPT => {
                if let Some(s) = item.as_ref().and_then(|i| self.scope(i)) {
                    runscript::open(a, s.source.id, s.source.name, s.source.driver, Some(s.schema).filter(|s| !s.is_empty()));
                }
            }
            TO_ROOT..PICK_ALL => {
                let (Some(s), to) = (source, id.checked_sub(TO_FOLDER).and_then(|i| self.folders.get(i as usize)).map(|f| f.id.clone())) else { return };
                self.edit_folders(a, |v| {
                    for f in v {
                        f.sources.retain(|x| *x != s.id);
                        if Some(&f.id) == to.as_ref() {
                            f.sources.push(s.id.clone())
                        }
                    }
                })
            }
            PICK_ALL..COMPARE => self.picked(a, id),
            COMPARE..ROWS => {
                if let (Some(Item::Schema(at)), Some(with)) = (item, self.compare.get((id - COMPARE) as usize)) {
                    schema::open(a, at.target, at.schema, Some(with.clone()))
                }
            }
            _ => {}
        }
    }

    fn menu(&mut self, item: &Item) -> Vec<MenuItem> {
        let m = |l: &str, id| MenuItem::new(l, Action::Panel(T, id));
        let sep = MenuItem::sep;
        let console = || m("Query Console", CONSOLE).icon(ic::CONSOLE);
        let refresh = || m("Refresh", REFRESH).icon(icons::REFRESH).key("Ctrl+F5");
        let reference = || m("Copy Reference", COPY_REF).icon(icons::COPY).key("Ctrl+C");
        if let Item::Folder(_) = item {
            return vec![refresh(), sep(), m("Rename Folder…", FOLDER_RENAME), m("Delete Folder…", FOLDER_DELETE)];
        }
        let Some(s) = item.target().and_then(|t| self.source(t)).cloned() else { return vec![] };
        let write = !s.read_only;
        let o = item.object();
        let rename = || m("Rename…", RENAME).key("Shift+F6").enabled(write && o.as_ref().is_some_and(|o| objects::can_rename(s.driver, o.kind)));
        let drop = || m("Drop…", DROP).key("Delete").enabled(write && o.as_ref().is_some_and(|o| objects::can_drop(s.driver, o.kind)));
        let ddl = || m("Go to DDL", DDL).key("Ctrl+B");
        let ddls = || vec![m("Copy DDL to Clipboard", DDL_COPY), m("Open DDL in Query Console", DDL_CONSOLE)];
        let table = || m("Table…", NEW_TABLE).icon(ic::TABLE).enabled(write && s.driver != D::Jdbc);
        let column = || m("Column…", NEW_COLUMN).icon(ic::COLUMN).enabled(write && tablesql::can_modify(s.driver));
        let modify = |l: &str| m(l, MODIFY).key("Ctrl+F6").enabled(write && tablesql::can_modify(s.driver));
        let schemas = !matches!(s.driver, D::Sqlite | D::Jdbc | D::Oracle);
        match item {
            Item::Source(_) => {
                let mut new = vec![console(), sep()];
                if lists_databases(&s) && s.driver != D::Snowflake {
                    new.push(m("Database…", NEW_DATABASE).icon(ic::DATABASE).enabled(write))
                }
                if schemas {
                    new.push(m("Schema…", NEW_SCHEMA).icon(ic::SCHEMA).enabled(write))
                }
                let mut folders: Vec<MenuItem> = self.folders.iter().enumerate().take(600).map(|(i, f)| m(&f.name, TO_FOLDER + i as u32).icon(ic::FOLDER).checked(f.sources.contains(&s.id))).collect();
                folders.push(m("Root", TO_ROOT));
                let mut v = vec![
                    m("Properties", PROPERTIES).icon(ic::PROPERTIES),
                    sep(),
                    MenuItem::sub("New", new),
                    reference(),
                    m("Duplicate…", DUPLICATE),
                    MenuItem::sub("Move to Folder", folders),
                    refresh(),
                    m("Deactivate", DISCONNECT).icon(ic::DISCONNECT).enabled(self.live(&s.id)),
                    sep(),
                    m("Rename…", RENAME).key("Shift+F6"),
                    sep(),
                ];
                v.extend(Self::script_items(&s));
                v.extend([sep(), m("Remove Data Source…", REMOVE).key("Delete")]);
                v
            }
            Item::Database { target, current, .. } => {
                let live = self.schemas.contains_key(target);
                let mut new = vec![console()];
                if schemas {
                    new.extend([sep(), m("Schema…", NEW_SCHEMA).icon(ic::SCHEMA).enabled(write)])
                }
                let mut v = vec![
                    MenuItem::sub("New", new),
                    reference(),
                    refresh(),
                    m("Deactivate", DISCONNECT).icon(ic::DISCONNECT).enabled(live && !current),
                    sep(),
                    m("Rename…", RENAME).key("Shift+F6").enabled(write && !current && s.driver != D::Snowflake),
                ];
                v.extend(Self::script_items(&s));
                v.extend([sep(), m("Drop…", DROP).key("Delete").enabled(write && !current && s.driver != D::Snowflake)]);
                v
            }
            Item::Schema(at) => {
                self.compare = self.schemas.get(&at.target).and_then(|l| l.value.as_ref()).and_then(|r| r.as_ref().ok()).map(|v| v.iter().filter(|n| **n != at.schema).take((ROWS - COMPARE) as usize).cloned().collect()).unwrap_or_default();
                let mut v = vec![MenuItem::sub("New", vec![console(), sep(), table()]), reference(), refresh(), sep(), rename(), sep(), m("Show Diagram", DIAGRAM)];
                v.extend(Self::script_items(&s));
                if !self.compare.is_empty() {
                    v.push(MenuItem::sub("Compare Schema with", self.compare.iter().enumerate().map(|(i, n)| m(n, COMPARE + i as u32).icon(ic::SCHEMA)).collect()))
                }
                v.extend([sep(), drop()]);
                v
            }
            Item::Dir(_, Dir::Tables) => vec![MenuItem::sub("New", vec![console(), sep(), table()]), refresh(), sep(), m("Show Table Sizes", SIZES).checked(sizes_on())],
            Item::Dir(..) => vec![console(), refresh()],
            Item::Table(_, kind) => {
                let mut scripts = ddls();
                scripts.push(sep());
                scripts.extend(SCRIPTS.iter().enumerate().map(|(i, s)| m(s.1, SCRIPT + i as u32)));
                let real = *kind == DbTableKind::Table;
                let new = if real { MenuItem::sub("New", vec![console(), sep(), table(), column()]) } else { console() };
                let mut v = vec![m("Edit Data", EDIT_DATA).icon(ic::TABLE).key("F4"), new, reference(), refresh(), sep()];
                if real {
                    v.push(modify("Modify Table…"))
                }
                v.extend([rename(), sep(), ddl(), MenuItem::sub("SQL Scripts", scripts), sep()]);
                if real {
                    let dump = Self::dump_items(&s, false);
                    if !dump.is_empty() {
                        v.push(MenuItem::sub("Import/Export", dump));
                    }
                    v.push(m("Truncate…", TRUNCATE).enabled(write && s.driver != D::Jdbc))
                }
                v.push(drop());
                v
            }
            Item::Column { .. } => vec![m("Edit Data", EDIT_DATA).icon(ic::TABLE).key("F4"), MenuItem::sub("New", vec![column()]), reference(), refresh(), sep(), modify("Modify Column…"), rename(), sep(), ddl(), sep(), drop()],
            Item::Index(..) => vec![reference(), refresh(), sep(), rename(), sep(), ddl(), sep(), drop()],
            Item::ForeignKey { .. } => vec![m("Go to Referenced Table", REFERENCED), modify("Modify Table…"), ddl(), sep(), refresh()],
            Item::Routine { .. } | Item::Package(..) | Item::Sequence(..) | Item::Trigger(..) => {
                vec![reference(), refresh(), sep(), ddl(), MenuItem::sub("SQL Scripts", ddls()), sep(), drop()]
            }
            Item::Group(_) | Item::Key(_) => vec![modify("Modify Table…"), refresh(), sep(), ddl()],
            Item::Other(..) => vec![refresh()],
            Item::Message(_) | Item::Folder(_) => vec![],
        }
    }
}

fn sizes_on() -> bool {
    crate::state::get("db.sizes").as_deref() == Some("1")
}

/// A table for Search Everywhere: its target, schema and name.
type Found = (String, String, String);
thread_local! {
    static FOUND: std::cell::RefCell<Vec<Found>> = const { std::cell::RefCell::new(Vec::new()) };
}
/// The tables and views read so far, by the tree or for completion: searching never connects.
/// Each with where it is, its icon and what opens it.
pub fn search_objects(a: &mut App) -> Vec<(String, String, icons::Icon, Action)> {
    let mut all: std::collections::BTreeMap<Found, DbTableKind> = sqlbar::known_tables().into_iter().collect();
    let mut names: HashMap<String, String> = HashMap::new();
    if a.panels.contains_key(&T) {
        a.panel::<Explorer, _>(T, |p, _| {
            names = p.sources.iter().map(|s| (s.id.clone(), s.name.clone())).collect();
            for ((target, schema), l) in &p.members {
                if let Some(Ok((tables, _))) = &l.value {
                    all.extend(tables.iter().map(|t| ((target.clone(), schema.clone(), t.name.clone()), t.kind)));
                }
            }
        });
    } else if !all.is_empty() {
        names = engine(a.notify()).db(a.project.as_deref()).sources().unwrap_or_default().into_iter().map(|s| (s.id, s.name)).collect();
    }
    all.retain(|k, _| names.contains_key(split_target(&k.0).0));
    let rows = all.iter().enumerate().map(|(i, ((target, schema, name), kind))| {
        let (id, database) = split_target(target);
        let place: Vec<&str> = [names[id].as_str(), database.unwrap_or_default(), schema].into_iter().filter(|s| !s.is_empty()).collect();
        let icon = match kind {
            DbTableKind::Table => ic::TABLE,
            DbTableKind::View => ic::VIEW,
            DbTableKind::MaterializedView => ic::MATVIEW,
        };
        (name.clone(), place.join(" · "), icon, Action::Panel(T, FOUND_ID + i as u32))
    });
    let rows = rows.collect();
    FOUND.with(|f| *f.borrow_mut() = all.into_keys().collect());
    rows
}
fn open_found(a: &mut App, i: usize) {
    let Some((target, schema, table)) = FOUND.with(|f| f.borrow().get(i).cloned()) else { return };
    let sources = engine(a.notify()).db(a.project.as_deref()).sources().unwrap_or_default();
    if let Some(s) = sources.iter().find(|s| s.id == split_target(&target).0) {
        output::open_table(a, sqlbar::on_target(s, &target), schema, table)
    }
}

pub(super) use futures_box::Job;
/// A dialog's statements ran on `target`: the tree reads it again.
pub(super) fn ran(e: &engine::Engine, target: String, title: String, r: Result<(), String>) {
    e.post(Inbox::Explorer, Msg::Ran(target, title, r));
}

/// Boxed work, named to keep the signatures readable.
mod futures_box {
    use ide_core::IdeResult;
    use std::{future::Future, pin::Pin};
    pub type Job = Pin<Box<dyn Future<Output = IdeResult<()>> + Send>>;
    pub type Text = Pin<Box<dyn Future<Output = IdeResult<String>> + Send>>;
}

impl Panel for Explorer {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn actions(&self, _: &App) -> Vec<(u32, icons::Icon, &'static str)> {
        vec![(EXPAND, icons::EXPAND_ALL, "Expand All"), (COLLAPSE, icons::COLLAPSE_ALL, "Collapse All")]
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        let (t, k) = match id {
            0 => ("New", ""),
            PROPERTIES => ("Data Source Properties", ""),
            REFRESH => ("Refresh", "Ctrl+F5"),
            DISCONNECT => ("Deactivate", ""),
            4 => ("Jump to Query Console", ""),
            EDIT_DATA => ("Edit Data", "F4"),
            DDL => ("Go to DDL", "Ctrl+B"),
            BADGE.. => ("Choose what the tree shows", ""),
            _ => return None,
        };
        Some((t.into(), k))
    }
    fn paint(&mut self, a: &mut App, _: Tool, b: R) {
        if !self.ready || self.root != a.project {
            *self = Self { seq: self.seq, ..Self::default() };
            self.reload(a)
        }
        let t = a.theme;
        let (target, table, ddl) = (self.target(), self.lead().is_some_and(|i| i.table().is_some()), self.lead().is_some_and(|i| i.ddl().is_some()));
        let live = target.as_deref().is_some_and(|t| self.live(split_target(t).0));
        let mut x = b.x + 6.;
        for (icon, id, on, rule) in [
            (ic::ADD_DROPDOWN, 0, true, false),
            (ic::PROPERTIES, PROPERTIES, target.is_some(), true),
            (icons::REFRESH, REFRESH, !self.sources.is_empty(), false),
            (ic::DISCONNECT, DISCONNECT, live, true),
            (ic::CONSOLE, 4, target.is_some(), false),
            (ic::TABLE, EDIT_DATA, table, false),
        ] {
            if id == 0 {
                self.anchor = R::new(x, b.y + 2., 24., 24.)
            }
            a.ui_icon_button(x, b.y + 2., icon, hit(id), on);
            x += 27.;
            if rule {
                a.gfx.fill(R::new(x + 3., b.y + 6., 1., 16.), t.border);
                x += 8.;
            }
        }
        let r = R::new(x, b.y + 2., 36., 24.);
        if ddl {
            if a.is_hover(hit(DDL)) {
                a.gfx.fill_round(r, 5., t.toolbar_hover);
            }
            a.hit(r, hit(DDL))
        }
        a.gfx.text("DDL", r, Font::Ui13, if ddl { t.fg_strong } else { t.fg_faint }, Align::Center);
        let body = R::new(b.x, b.y + 30., b.w, (b.h - 30.).max(0.));
        if self.tree.nodes.is_empty() {
            a.ui_empty(body, "No data sources", &[("New Data Source…", hit(0)), ("New Folder…", hit(NEW_FOLDER))]);
            return;
        }
        let focused = a.focus == crate::win::app::Focus::Panel(T);
        let looks: HashMap<String, (icons::Icon, bool)> = self.sources.iter().map(|s| (s.id.clone(), (ic::vendor(s.driver, &s.vendor), self.live(&s.id)))).collect();
        self.tree.paint(a, T, body, focused, &mut |a, n, i, r, marks| {
            let t = a.theme;
            let mut x = r.x;
            let (icon, live) = match &n.data.item {
                Item::Source(id) => looks.get(id).map_or((None, false), |l| (Some(l.0), l.1)),
                i => (i.icon(), false),
            };
            if let Some(icon) = icon {
                a.gfx.icon(icon, t.dark, x, r.y + 4., 16.);
                if live {
                    a.gfx.ellipse(x + 14., r.y + 17., 3.5, t.island);
                    a.gfx.ellipse(x + 14., r.y + 17., 2.5, t.success);
                }
                x += 20.;
            }
            let color = match &n.data.item {
                Item::Message(true) => t.danger,
                Item::Message(false) => t.fg_muted,
                Item::Key(_) | Item::ForeignKey { .. } => t.fg_secondary,
                _ => t.fg_strong,
            };
            x += label(a, &n.label, R::new(x, r.y, r.r() - x, r.h), marks, color) + 7.;
            if !n.data.badge.is_empty() && x < r.r() - 20. {
                let w = a.gfx.measure(&n.data.badge, Font::Ui12) + 10.;
                let c = R::new(x, r.y + 4., w, 16.);
                let h = hit(BADGE + i as u32);
                if a.is_hover(h) {
                    a.gfx.fill_round(c, 3., t.toolbar_hover);
                }
                a.gfx.stroke_round(c, 3., t.border, 1.);
                a.gfx.text(&n.data.badge, c, Font::Ui12, t.fg_muted, Align::Center);
                a.push_hit(c, h);
                x += w + 7.;
            }
            if !n.data.detail.is_empty() && x < r.r() - 12. {
                a.gfx.text(&n.data.detail, R::new(x, r.y, r.r() - x, r.h), Font::Ui12, t.fg_muted, Align::Left);
            }
        });
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) {
        self.tree.wheel(lines)
    }
    fn drag(&mut self, _: &mut App, _: f32, y: f32) {
        self.tree.drag(y)
    }
    fn char(&mut self, _: &mut App, c: char) -> bool {
        self.tree.char(c);
        true
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        let key = VIRTUAL_KEY(vk);
        let plain = !m.ctrl && !m.alt && !m.shift;
        match key {
            VK_F5 if m.ctrl && !m.alt => self.act(a, REFRESH, 0., 0.),
            VK_F6 if m.shift && !m.ctrl && !m.alt => self.rename(a),
            VK_F6 if m.ctrl && !m.shift && !m.alt => self.design(a, MODIFY),
            VK_C if m.ctrl && !m.alt && !m.shift => self.act(a, COPY_REF, 0., 0.),
            VK_B if m.ctrl && !m.alt && !m.shift => self.open_ddl(a),
            VK_ADD | VK_OEM_PLUS if m.ctrl && !m.alt => self.expand_all(),
            VK_F4 if plain => self.open_data(a),
            VK_DELETE if plain && self.tree.speed.is_empty() => {
                let id = if matches!(self.lead(), Some(Item::Source(_))) { REMOVE } else { DROP };
                self.act(a, id, 0., 0.)
            }
            _ => {
                self.aim();
                let Some(e) = self.tree.key(vk, m) else { return false };
                self.react(a, e);
            }
        }
        true
    }
    fn poll(&mut self, a: &mut App) {
        let Some(e) = engine::running() else { return };
        /// Files an answer unless a newer request is on its way, or it was forgotten.
        fn put<K: std::hash::Hash + Eq, V>(m: &mut HashMap<K, Load<V>>, k: &K, seq: u64, v: Result<V, String>) {
            if let Some(l) = m.get_mut(k).filter(|l| l.seq == seq) {
                l.value = Some(v)
            }
        }
        let mut changed = false;
        for v in e.take(Inbox::Explorer) {
            let Ok(v) = v.downcast::<Msg>() else { continue };
            changed = true;
            match *v {
                Msg::Go(at, _, true) => {
                    if let Some(s) = self.bound(&at.target) {
                        a.close_dialog();
                        output::open_table(a, s, at.schema, at.table);
                    }
                }
                Msg::Go(at, kind, false) => {
                    // Not `show_tool`: it would look for this panel, which is running.
                    *a.slot(T.anchor()) = Some(T);
                    a.focus = crate::win::app::Focus::Panel(T);
                    self.reveal(a, &at.target, &at.schema, &at.table, kind);
                }
                Msg::Databases(k, seq, r) => {
                    if let Ok(d) = &r {
                        sqlbar::set_databases(&k, d)
                    }
                    put(&mut self.databases, &k, seq, r)
                }
                Msg::Schemas(k, seq, r) => put(&mut self.schemas, &k, seq, r),
                Msg::Members(k, seq, r) => put(&mut self.members, &k, seq, r),
                Msg::Sizes(k, seq, r) => put(&mut self.sizes, &k, seq, r),
                Msg::Details(k, seq, r) => put(&mut self.details, &k, seq, r),
                Msg::Sources(root, r) => {
                    if let Err(e) = r {
                        a.notice("Cannot save the data sources", e, 2, vec![])
                    }
                    if root == a.project {
                        self.reload(a)
                    }
                }
                Msg::Ran(target, title, r) => {
                    if let Err(e) = r {
                        a.notice(title, e, 2, vec![])
                    }
                    let id = split_target(&target);
                    sqlbar::forget_models(id.0);
                    let key = id.1.map_or_else(|| source_key(id.0), |d| database_key(id.0, d));
                    if let Some(i) = self.tree.nodes.iter().position(|n| n.key == key) {
                        self.refresh_at(a, i)
                    }
                }
                Msg::Sql(_, Err(e)) => a.notice("Cannot read the definition", e, 2, vec![]),
                Msg::Sql(None, Ok(s)) => {
                    sys::clipboard_set(a.hwnd, &s);
                    a.flash("DDL copied");
                }
                Msg::Sql(Some(t), Ok(s)) => {
                    if let Some(source) = self.bound(&t) {
                        console::open(a, &source);
                        sqlbar::append(a, &s);
                    }
                }
            }
        }
        if changed {
            self.rebuild();
            if let Some((at, kind)) = self.goal.take() {
                if self.databases.get(split_target(&at.target).0).is_some_and(|l| l.value.is_none()) {
                    self.goal = Some((at, kind));
                } else {
                    self.reveal(a, &at.target, &at.schema, &at.table, kind);
                }
            }
        }
    }
    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        if id >= BADGE {
            return self.open_pick(a, (id - BADGE) as usize, x, y);
        }
        match self.tree.context(id) {
            Some(i) => {
                let item = self.tree.nodes[i].data.item.clone();
                let items = self.menu(&item);
                if !items.is_empty() {
                    a.open_menu(items, x, y)
                }
            }
            None if id == crate::win::navwin::TREE_AREA => a.open_menu(vendors::menu(&self.sources), x, y),
            None => {}
        }
    }
    fn action(&mut self, a: &mut App, id: u32) {
        self.act(a, id, 0., 0.)
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            BADGE.. => {
                let r = a.hit_rect(hit(id));
                self.open_pick(a, (id - BADGE) as usize, r.x, r.b() + 2.)
            }
            ROWS.. | 100 | 101 => {
                self.aim();
                let e = self.tree.click(a, T, id, x, y, clicks, &input::mods());
                self.react(a, e)
            }
            _ => self.act(a, id, x, y),
        }
    }
}

#[cfg(test)]
impl Explorer {
    /// The labels on screen.
    pub fn set_read_only(&mut self) {
        self.sources.iter_mut().for_each(|s| s.read_only = true)
    }
    pub fn detail(&self, label: &str) -> String {
        self.tree.nodes.iter().find(|n| n.label == label).map(|n| n.data.detail.clone()).unwrap_or_default()
    }
    pub fn labels(&self) -> Vec<String> {
        (0..).map_while(|r| self.tree.at(r)).map(|n| n.label.clone()).collect()
    }
    pub fn lead_label(&self) -> String {
        self.tree.lead_node().map(|n| n.label.clone()).unwrap_or_default()
    }
    pub fn scroll_to(&mut self, label: &str) {
        let r = self.labels().iter().position(|l| l == label).unwrap_or_else(|| panic!("no row {label}: {:?}", self.labels()));
        self.tree.list.select(r, self.labels().len());
    }
    pub fn row_hit(&self, label: &str) -> Hit {
        hit(ROWS + self.labels().iter().position(|l| l == label).unwrap_or_else(|| panic!("no row {label}: {:?}", self.labels())) as u32)
    }
    pub fn badge_hit(&self, label: &str) -> Hit {
        hit(BADGE + self.tree.nodes.iter().position(|n| n.label == label).unwrap() as u32)
    }
    pub fn badge(&self, label: &str) -> String {
        self.tree.nodes.iter().find(|n| n.label == label).unwrap().data.badge.clone()
    }
}
