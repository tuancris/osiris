//! Export with 'pg_dump' / 'mysqldump' and Restore with 'pg_restore' / 'psql' / 'mysql': one
//! dialog, whose rows depend on the tool. A run goes on in Database Output (see `dumprun`).

use super::dbicons as ic;
use super::dump::{self, FORMATS, major_of, name_list, pattern_name, toggle_name, unquote_name};
use super::dumprun::{self, Request, ToolWork, Work};
use super::engine::{self, Inbox, engine};
use crate::icons;
use crate::model::runconfig::split_args;
use crate::win::app::{App, Hit};
use crate::win::dialogs::{ConfirmDialog, MessageIcon};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::menu::{Action, MenuItem};
use crate::win::panel::Dialog;
use crate::win::sys;
use crate::win::ui::{TextField, wrap_rows};
use ide_db::tools::*;
use ide_db::{DataSource, DbDriver, DbTableKind, split_target};
use std::any::Any;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

const EXE: usize = 0;
const DB: usize = 1;
const FILE: usize = 2;
/// Of mysqldump: the databases.
const SCHEMAS: usize = 3;
const TABLES: usize = 4;
const EXCLUDE: usize = 5;
const JOBS: usize = 6;
const EXTRA: usize = 7;
const FIELDS: usize = 8;

// Dialog ids: fields 1.., buttons beside them, choices, check boxes, menu items.
const FIELD: u32 = 1;
const LIST_EXE: u32 = 20;
const BROWSE_EXE: u32 = 21;
const BROWSE_FILE: u32 = 22;
const BROWSE_DIR: u32 = 23;
const NAMES: u32 = 24;
const DATABASE: u32 = 30;
const FORMAT: u32 = 31;
const STATEMENTS: u32 = 32;
const CONTENT: u32 = 33;
const TOOL: u32 = 34;
const COPY: u32 = 40;
pub const RUN: u32 = 41;
const CANCEL: u32 = 42;
const AREA: u32 = 43;
pub const CHECK: u32 = 50;
const PICK: u32 = 1000;

const CONTENTS: [(DbDumpContent, &str); 3] =
    [(DbDumpContent::All, "Schema and data"), (DbDumpContent::SchemaOnly, "Schema only"), (DbDumpContent::DataOnly, "Data only")];
const STATEMENT: [(DbDumpStatements, &str); 3] =
    [(DbDumpStatements::Copy, "COPY"), (DbDumpStatements::Inserts, "INSERT"), (DbDumpStatements::ColumnInserts, "INSERT with column names")];

const LABEL_W: f32 = 146.0;
const FOOTER: f32 = 54.0;

/// What was typed and ticked; a run keeps it for Change Options….
#[derive(Clone)]
pub struct Form {
    source: DataSource,
    pub tool: DbTool,
    /// The user chose between pg_restore and psql.
    picked: bool,
    pub fields: [TextField; FIELDS],
    /// The executable of the other one of the two.
    other: String,
    pub dump: DbPgDumpOptions,
    pub restore: DbPgRestoreOptions,
    pub psql: DbPsqlOptions,
    pub mysqldump: DbMysqldumpOptions,
    masking: bool,
    force: bool,
}

/// What a tree node exports, or restores into.
pub struct Scope {
    pub source: DataSource,
    /// Empty for the data source's own.
    pub database: String,
    pub schema: String,
    pub table: String,
}

impl Form {
    pub fn new(scope: Scope, restore: bool) -> Self {
        let mysql = scope.source.driver == DbDriver::Mysql;
        let tool = match (mysql, restore) {
            (false, false) => DbTool::PgDump,
            (false, true) => DbTool::PgRestore,
            (true, false) => DbTool::Mysqldump,
            (true, true) => DbTool::Mysql,
        };
        let mut fields: [TextField; FIELDS] = Default::default();
        for i in [SCHEMAS, TABLES, EXCLUDE] {
            fields[i].placeholder = if mysql && i == SCHEMAS { "All databases" } else { "All" }.into();
        }
        fields[JOBS].set("1");
        fields[EXTRA].placeholder = "Added to the command as typed".into();
        if mysql {
            // A schema of MySQL is a database.
            fields[if restore { DB } else { SCHEMAS }].set(if scope.schema.is_empty() { scope.database } else { scope.schema });
            fields[TABLES].set(scope.table);
        } else {
            fields[DB].set(scope.database);
            if !restore && !scope.table.is_empty() {
                fields[TABLES].set(format!("{}.{}", pattern_name(&scope.schema), pattern_name(&scope.table)));
            } else if !restore && !scope.schema.is_empty() {
                fields[SCHEMAS].set(pattern_name(&scope.schema));
            }
        }
        if !restore {
            let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
            let dir = crate::state::get("db.dump_dir").map(PathBuf::from).filter(|p| p.is_dir()).or(home).unwrap_or_default();
            fields[FILE].set(dir.join("{data_source}-{database}-{timestamp}.sql").to_string_lossy());
        }
        Self {
            source: scope.source,
            tool,
            picked: false,
            fields,
            other: String::new(),
            dump: DbPgDumpOptions {
                format: DbDumpFormat::Plain,
                statements: DbDumpStatements::Copy,
                content: DbDumpContent::All,
                schemas: vec![],
                tables: vec![],
                exclude_tables: vec![],
                clean: false,
                if_exists: false,
                create: false,
                no_owner: false,
                no_privileges: false,
                jobs: 1,
            },
            restore: DbPgRestoreOptions {
                content: DbDumpContent::All,
                schemas: vec![],
                create: false,
                clean: false,
                if_exists: false,
                no_owner: false,
                no_privileges: false,
                single_transaction: false,
                exit_on_error: true,
                jobs: 1,
            },
            psql: DbPsqlOptions { single_transaction: true, stop_on_error: true },
            // mysqldump's own defaults, except the snapshot: locks need a privilege most users lack.
            mysqldump: DbMysqldumpOptions {
                databases: vec![],
                tables: vec![],
                add_drop_table: true,
                disable_keys: true,
                add_locks: true,
                add_drop_trigger: false,
                no_data: false,
                complete_insert: false,
                create_options: true,
                routines: false,
                events: false,
                single_transaction: true,
                lock_all_tables: false,
                masking_policies: None,
            },
            masking: false,
            force: false,
        }
    }

    fn text(&self, i: usize) -> &str {
        self.fields[i].text.trim()
    }
    fn writes(&self) -> bool {
        matches!(self.tool, DbTool::PgDump | DbTool::Mysqldump)
    }
    fn postgres(&self) -> bool {
        self.tool.driver() == DbDriver::Postgres
    }
    fn plain(&self) -> bool {
        self.dump.format == DbDumpFormat::Plain
    }

    /// The options as check boxes: label, state, whether it can be changed.
    fn checks(&mut self, masking: bool) -> Vec<(&'static str, &mut bool, bool)> {
        const NO_OWNER: &str = "Skip ownership (--no-owner)";
        const NO_PRIVILEGES: &str = "Skip privileges (--no-privileges)";
        const WRAP: &str = "Wrap the restore in BEGIN … COMMIT";
        const FIRST: &str = "Stop on the first error";
        let plain = self.plain();
        match self.tool {
            DbTool::PgDump => {
                let clean = self.dump.clean;
                let o = &mut self.dump;
                vec![
                    ("Add DROP before CREATE", &mut o.clean, plain),
                    ("Use DROP … IF EXISTS", &mut o.if_exists, plain && clean),
                    ("Add CREATE DATABASE", &mut o.create, plain),
                    (NO_OWNER, &mut o.no_owner, true),
                    (NO_PRIVILEGES, &mut o.no_privileges, true),
                ]
            }
            DbTool::PgRestore => {
                let clean = self.restore.clean;
                let o = &mut self.restore;
                vec![
                    ("Create the database from the archive (--create)", &mut o.create, true),
                    ("Drop objects before recreating them", &mut o.clean, true),
                    ("Use DROP … IF EXISTS", &mut o.if_exists, clean),
                    (WRAP, &mut o.single_transaction, true),
                    (FIRST, &mut o.exit_on_error, true),
                    (NO_OWNER, &mut o.no_owner, true),
                    (NO_PRIVILEGES, &mut o.no_privileges, true),
                ]
            }
            DbTool::Psql => vec![(WRAP, &mut self.psql.single_transaction, true), (FIRST, &mut self.psql.stop_on_error, true)],
            DbTool::Mysqldump => {
                let locks = self.mysqldump.lock_all_tables;
                let o = &mut self.mysqldump;
                let mut v = vec![
                    ("Add DROP TABLE before CREATE TABLE", &mut o.add_drop_table, true),
                    ("Include column names in each INSERT", &mut o.complete_insert, true),
                    ("Add DISABLE KEYS before each INSERT block", &mut o.disable_keys, true),
                    ("Include all table options in CREATE TABLE", &mut o.create_options, true),
                    ("Add LOCK TABLES around each table", &mut o.add_locks, true),
                    ("Include stored routines", &mut o.routines, true),
                    ("Add DROP TRIGGER before CREATE TRIGGER", &mut o.add_drop_trigger, true),
                    ("Include scheduled events", &mut o.events, true),
                    ("Export schema without data", &mut o.no_data, true),
                    ("Consistent snapshot (--single-transaction)", &mut o.single_transaction, !locks),
                    ("Lock all tables for the whole export", &mut o.lock_all_tables, true),
                ];
                if masking {
                    v.push(("Include masking policies", &mut self.masking, true));
                }
                v
            }
            DbTool::Mysql => vec![("Continue after errors (--force)", &mut self.force, true)],
        }
    }

    /// The job with `file` for its file. `masking`: mysqldump knows the masking options.
    fn job(&self, file: String, masking: bool) -> DbToolJob {
        let list = |i: usize| name_list(&self.fields[i].text);
        let jobs = self.text(JOBS).parse().unwrap_or(1).clamp(1, 64);
        match self.tool {
            DbTool::PgDump => {
                DbToolJob::PgDump { file, options: DbPgDumpOptions { schemas: list(SCHEMAS), tables: list(TABLES), exclude_tables: list(EXCLUDE), jobs, ..self.dump.clone() } }
            }
            DbTool::PgRestore => DbToolJob::PgRestore { file, options: DbPgRestoreOptions { schemas: list(SCHEMAS), jobs, ..self.restore.clone() } },
            DbTool::Psql => DbToolJob::Psql { file, options: self.psql.clone() },
            DbTool::Mysqldump => {
                let databases = list(SCHEMAS);
                let tables = if databases.len() == 1 { list(TABLES) } else { vec![] };
                DbToolJob::Mysqldump { file, options: DbMysqldumpOptions { databases, tables, masking_policies: masking.then_some(self.masking), ..self.mysqldump.clone() } }
            }
            DbTool::Mysql => DbToolJob::Mysql { file, options: DbMysqlOptions { database: self.text(DB).to_owned(), force: self.force } },
        }
    }
}

/// Answers of the background, for the dialog with this number.
struct News(u64, What);
enum What {
    Installs(DbTool, Vec<ToolInstall>),
    /// `--version` of a path, and whether `--help` lists the masking policies.
    Checked(String, Result<String, String>, bool),
    /// The databases, the data source's own one, and the server's major version.
    Server(Result<(Vec<String>, String), String>, Option<u32>),
    Dump(String, Option<DumpInfo>),
    Names(usize, Result<Vec<String>, String>),
}

enum Row {
    Tools,
    Exe,
    Hint(String, bool),
    Database,
    File,
    Choice(u32, &'static str, &'static str),
    Names(usize, &'static str),
    Text(usize, &'static str),
    Checks,
    Preview,
}

pub struct DumpDialog {
    number: u64,
    pub form: Form,
    focus: usize,
    rects: [R; FIELDS],
    installs: Vec<ToolInstall>,
    searched: bool,
    version: Option<(String, Result<String, String>)>,
    masking: bool,
    databases: Option<Vec<String>>,
    current: String,
    server: Option<u32>,
    info: Option<(String, Option<DumpInfo>)>,
    /// What the open menu offers, and for what.
    menu: (u32, Vec<String>),
    preview: String,
    error: String,
    scroll: f32,
    tall: f32,
    view: R,
    wide: f32,
    /// Run Again: starts once everything is known.
    pub run_now: bool,
    started: Rc<Cell<bool>>,
    done: bool,
}

impl DumpDialog {
    pub fn new(a: &App, scope: Scope, restore: bool) -> Self {
        Self::with(a, Form::new(scope, restore))
    }

    pub fn with(a: &App, form: Form) -> Self {
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let focus = if form.writes() || form.text(FILE).is_empty() { FILE } else { EXE };
        let mut d = Self {
            number: NUMBER.fetch_add(1, Ordering::Relaxed),
            form,
            focus,
            rects: Default::default(),
            installs: vec![],
            searched: false,
            version: None,
            masking: false,
            databases: None,
            current: String::new(),
            server: None,
            info: None,
            menu: (0, vec![]),
            preview: String::new(),
            error: String::new(),
            scroll: 0.0,
            tall: 0.0,
            view: R::default(),
            wide: 800.0,
            run_now: false,
            started: Rc::default(),
            done: false,
        };
        let (n, id, mysql) = (d.number, d.source_id(), !d.form.postgres());
        let e = engine(a.notify());
        let db = e.db(a.project.as_deref());
        e.run(Inbox::Dialog, async move {
            let names = if mysql { db.schemas(&id).await.map(|v| (v, String::new())) } else { db.databases(&id).await.map(|d| (d.names, d.current)) };
            let version = if mysql { None } else { db.server_version(&id).await.ok().map(|v| v / 10000) };
            News(n, What::Server(names.map_err(engine::msg), version))
        });
        d.find_tools(a);
        d.check_tool(a);
        d.read_dump(a);
        d.changed(a);
        d
    }

    fn source_id(&self) -> String {
        split_target(&self.form.source.id).0.to_owned()
    }
    /// The connection the tool makes: of MySQL always the data source's.
    fn target(&self) -> String {
        let (id, db) = (self.source_id(), self.form.text(DB));
        if self.form.postgres() && !db.is_empty() && db != self.current { format!("{id}:{db}") } else { id }
    }
    fn database(&self) -> &str {
        let db = self.form.text(DB);
        if db.is_empty() { &self.current } else { db }
    }
    fn source_name(&self) -> &str {
        // A target of another database is named `local: shop`.
        let s = &self.form.source;
        match split_target(&s.id).1 {
            Some(d) => s.name.strip_suffix(d).map_or(s.name.as_str(), |n| n.trim_end_matches([' ', ':'])),
            None => &s.name,
        }
    }
    fn info(&self) -> Option<DumpInfo> {
        self.info.as_ref().filter(|(p, _)| p == self.form.text(FILE)).and_then(|(_, i)| *i)
    }
    fn info_known(&self) -> bool {
        self.info.as_ref().is_some_and(|(p, _)| p == self.form.text(FILE))
    }
    /// The restored dump creates its database itself.
    fn creates(&self) -> bool {
        if self.form.tool == DbTool::PgRestore { self.form.restore.create } else { self.info().is_some_and(|i| i.creates_database) }
    }
    fn path_key(tool: DbTool) -> String {
        format!("db.toolPath.{}", tool.program())
    }

    fn blocking(&self, a: &App, f: impl FnOnce() -> What + Send + 'static) {
        let n = self.number;
        engine(a.notify()).run(Inbox::Dialog, async move {
            match tokio::task::spawn_blocking(f).await {
                Ok(w) => News(n, w),
                Err(e) => News(n, What::Checked(String::new(), Err(e.to_string()), false)),
            }
        });
    }
    fn find_tools(&mut self, a: &App) {
        let tool = self.form.tool;
        self.searched = false;
        self.blocking(a, move || What::Installs(tool, find_installs(tool)));
    }
    fn check_tool(&self, a: &App) {
        let (path, mysqldump) = (self.form.text(EXE).to_owned(), self.form.tool == DbTool::Mysqldump);
        if path.is_empty() || self.version.as_ref().is_some_and(|v| v.0 == path) {
            return;
        }
        let tool = self.form.tool;
        self.blocking(a, move || {
            let p = Path::new(&path);
            let version = if p.is_file() && !tool.is_program(p) { Err(format!("{} is not {}", p.display(), tool.program())) } else { version_of(p).map_err(engine::msg) };
            let masking = mysqldump && version.is_ok() && options_of(p).is_ok_and(|o| o.iter().any(|o| o == "masking-policies"));
            What::Checked(path, version, masking)
        });
    }
    fn read_dump(&self, a: &App) {
        let path = self.form.text(FILE).to_owned();
        if !self.form.writes() && !path.is_empty() {
            self.blocking(a, move || {
                let i = dump_info(Path::new(&path)).ok();
                What::Dump(path, i)
            });
        }
    }

    /// After every change: the command.
    fn changed(&mut self, a: &App) {
        self.error.clear();
        let exe = match self.form.text(EXE) {
            "" => self.form.tool.program(),
            p => p,
        };
        let job = self.form.job(self.form.text(FILE).to_owned(), self.masking);
        let db = engine(a.notify()).db(a.project.as_deref());
        self.preview = db.tool_preview_with(&self.target(), Path::new(exe), &job, &split_args(self.form.text(EXTRA))).unwrap_or_else(engine::msg);
    }
    /// After a change of field `i`.
    fn edited(&mut self, a: &App, i: usize) {
        match i {
            EXE => self.check_tool(a),
            FILE => self.read_dump(a),
            _ => {}
        }
        self.changed(a);
    }

    fn use_tool(&mut self, a: &App, tool: DbTool) {
        if tool != self.form.tool {
            self.form.tool = tool;
            let former = std::mem::take(&mut self.form.other);
            self.form.other = std::mem::take(&mut self.form.fields[EXE].text);
            self.form.fields[EXE].set(former);
            self.installs.clear();
            self.version = None;
            self.find_tools(a);
            self.check_tool(a);
        }
        self.changed(a);
    }

    fn receive(&mut self, a: &mut App) {
        let Some(e) = engine::running() else { return };
        for m in e.take(Inbox::Dialog) {
            let Ok(m) = m.downcast::<News>() else { continue };
            if m.0 != self.number {
                continue;
            }
            match m.1 {
                What::Installs(tool, v) => {
                    if tool == self.form.tool {
                        self.installs = v;
                        self.searched = true;
                        self.preselect(a);
                    }
                }
                What::Checked(path, r, masking) => {
                    if path == self.form.text(EXE) {
                        self.version = Some((path, r));
                        self.masking = masking;
                    }
                }
                What::Server(names, version) => {
                    self.server = version;
                    match names {
                        Ok((names, current)) => (self.databases, self.current) = (Some(names), current),
                        Err(e) => self.error = e,
                    }
                    self.preselect(a);
                    let error = std::mem::take(&mut self.error);
                    self.changed(a);
                    self.error = error;
                    continue;
                }
                What::Dump(path, info) => {
                    if path == self.form.text(FILE) {
                        self.info = Some((path, info));
                        if self.form.postgres() && !self.form.picked {
                            let tool = dump::restore_tool(self.form.text(FILE), info.map(|i| i.kind));
                            self.use_tool(a, tool);
                        }
                    }
                }
                What::Names(field, r) => match r {
                    Ok(v) => self.names_menu(a, field, v),
                    Err(e) => self.error = e,
                },
            }
            if self.error.is_empty() {
                self.changed(a);
            }
        }
        if self.run_now && self.databases.is_some() && (self.form.writes() || self.info_known()) && !self.form.text(EXE).is_empty() {
            self.run_now = false;
            self.run(a);
        }
    }
    fn preselect(&mut self, a: &App) {
        // Once the server's version is known too, unless there is only its error.
        let ready = self.searched && (self.server.is_some() || self.databases.is_some() || !self.error.is_empty() || !self.form.postgres());
        if ready && self.form.text(EXE).is_empty() {
            let last = crate::state::get(&Self::path_key(self.form.tool));
            let path = dump::pick_install(&self.installs, self.server, last);
            self.form.fields[EXE].set(path);
            self.check_tool(a);
        }
    }

    /// Why Run is off.
    fn blocked(&self) -> bool {
        let f = &self.form;
        let restore = !f.writes() && (f.source.read_only || !self.info_known() || self.mismatch().is_some() || self.problem().is_some());
        f.text(EXE).is_empty() || f.text(FILE).is_empty() || restore
    }
    fn mismatch(&self) -> Option<&'static str> {
        dump::mismatch(self.form.tool, self.info().map(|i| i.kind))
    }
    fn problem(&self) -> Option<String> {
        let mysql = !self.form.postgres();
        let known = self.info().is_none_or(|i| i.creates_database);
        dump::target_problem(if mysql { self.form.text(DB) } else { self.database() }, self.databases.as_deref(), mysql, known)
    }

    /// What will be lost, asked before it runs.
    fn warning(&self, file: &Path) -> Option<(&'static str, String, &'static str)> {
        let (f, db) = (&self.form, self.database());
        if f.writes() {
            let there = if file.is_dir() { std::fs::read_dir(file).is_ok_and(|mut d| d.next().is_some()) } else { file.exists() };
            return (there && !file.is_dir()).then(|| ("Replace File", format!("{} exists already. The export replaces it.", file.display()), "Replace"));
        }
        let drops = match f.tool {
            DbTool::PgRestore => f.restore.clean,
            _ => self.info().is_some_and(|i| i.drops),
        };
        let place = if db.is_empty() { self.source_name().to_owned() } else { db.to_owned() };
        let text = match (drops, self.creates()) {
            (true, true) => format!("This restore drops the database named in the dump, with everything in it, and creates it again. Connections of {} are closed first.", self.source_name()),
            (true, false) => format!("This restore drops the tables and other objects of {place} that are in the dump, with their data, before it creates them again."),
            (false, true) => format!("This restore creates the database named in the dump on the server of {}.", self.source_name()),
            (false, false) => return None,
        };
        Some(("Restore", text + " This cannot be undone.", "Restore"))
    }

    pub fn run(&mut self, a: &mut App) {
        if self.blocked() {
            return;
        }
        let f = &self.form;
        let database = if f.tool == DbTool::Mysqldump { name_list(f.text(SCHEMAS)).join("_") } else { self.database().to_owned() };
        let text = if f.writes() { dump::output_path(f.text(FILE), self.source_name(), &database, &dump::timestamp()) } else { f.text(FILE).to_owned() };
        let (file, exe) = (PathBuf::from(&text), PathBuf::from(f.text(EXE)));
        let folder = file.parent().filter(|p| !p.as_os_str().is_empty());
        self.error = match folder {
            _ if !file.is_absolute() => "Enter the full path of the file.".into(),
            Some(p) if f.writes() && !p.is_dir() => format!("The folder {} does not exist.", p.display()),
            _ if !exe.is_file() => format!("{} does not exist.", exe.display()),
            _ if f.tool == DbTool::PgDump && f.dump.format == DbDumpFormat::Directory && std::fs::read_dir(&file).is_ok_and(|mut d| d.next().is_some()) => format!("The folder {} is not empty.", file.display()),
            _ => String::new(),
        };
        if !self.error.is_empty() {
            return;
        }
        let f = &self.form;
        crate::state::set(&Self::path_key(f.tool), f.text(EXE));
        if let Some(p) = folder.filter(|_| f.writes()) {
            crate::state::set("db.dump_dir", &p.to_string_lossy());
        }
        let (target, extra) = (self.target(), split_args(f.text(EXTRA)));
        let job = f.job(text.clone(), self.masking);
        let db = engine(a.notify()).db(a.project.as_deref());
        let command = match db.tool_preview_with(&target, &exe, &job, &extra) {
            Ok(c) => c,
            Err(e) => {
                self.error = engine::msg(e);
                return;
            }
        };
        let place = if database.is_empty() { if f.writes() { "all databases".into() } else { self.source_name().to_owned() } } else { database.clone() };
        let label = if database.is_empty() { self.source_name().to_owned() } else { format!("{}: {database}", self.source_name()) };
        // Tables of a database, or databases of the server, are new after a restore.
        let refresh = (!f.writes()).then(|| if self.creates() || !f.postgres() { self.source_id() } else { target.clone() });
        let warning = self.warning(&file);
        let work = Work::Tool(Box::new(ToolWork {
            executable: exe,
            job,
            extra,
            command: command.clone(),
            output: f.writes().then_some(file),
            refresh,
            disconnect: !f.writes() && self.creates() && warning.is_some(),
            form: f.clone(),
        }));
        let (from, to) = if f.writes() { (place, text) } else { (text, place) };
        let request = Request { target, label, program: f.tool.program().into(), from, to, work };
        let Some((title, text, ok)) = warning else {
            dumprun::start(a, request);
            self.done = true;
            return;
        };
        let started = self.started.clone();
        a.open_child_dialog(Box::new(ConfirmDialog::new(title, &format!("{text}\n\n{command}"), ok, move |a| {
            dumprun::start(a, request);
            started.set(true);
        }).icon(MessageIcon::Warning)));
    }

    // -------------------------------------------------------------- menus

    fn offer(&mut self, a: &mut App, id: u32, items: Vec<(String, bool)>) {
        let r = a.hit_rect(Hit::Dialog(id));
        let menu = items.iter().enumerate().map(|(i, (l, on))| MenuItem::new(l.as_str(), Action::Dialog(PICK + i as u32)).checked(*on)).collect();
        self.menu = (id, items.into_iter().map(|i| i.0).collect());
        a.open_menu_below(menu, r);
    }
    /// Reads the names beside field `i`, then offers them.
    fn choose_names(&mut self, a: &App, i: usize) {
        let (n, target, mysql) = (self.number, self.target(), !self.form.postgres());
        if mysql && i == SCHEMAS {
            if let Some(v) = self.databases.clone() {
                engine(a.notify()).post(Inbox::Dialog, News(n, What::Names(i, Ok(v))));
            }
            return;
        }
        let e = engine(a.notify());
        let db = e.db(a.project.as_deref());
        let typed: Vec<String> = name_list(&self.form.fields[SCHEMAS].text).iter().map(|s| if mysql { s.clone() } else { unquote_name(s) }).collect();
        e.run(Inbox::Dialog, async move {
            let read = async {
                if i == SCHEMAS {
                    return Ok(db.schemas(&target).await?.iter().map(|s| pattern_name(s)).collect());
                }
                let schemas: Vec<String> = if mysql {
                    typed
                } else {
                    let all = db.schemas(&target).await?;
                    let some: Vec<String> = all.iter().filter(|s| typed.contains(s)).cloned().collect();
                    if some.is_empty() { all } else { some }
                };
                let mut out = Vec::new();
                for s in &schemas {
                    for t in db.tables(&target, s).await?.into_iter().filter(|t| t.kind == DbTableKind::Table) {
                        out.push(if mysql { t.name } else { format!("{}.{}", pattern_name(s), pattern_name(&t.name)) });
                    }
                }
                Ok(out)
            };
            News(n, What::Names(i, read.await.map_err(engine::msg)))
        });
    }
    fn names_menu(&mut self, a: &mut App, i: usize, mut names: Vec<String>) {
        names.truncate(2000);
        if names.is_empty() {
            self.error = "There is nothing to choose from.".into();
            return;
        }
        let chosen = name_list(&self.form.fields[i].text);
        let items = names.into_iter().map(|n| { let on = chosen.contains(&n); (n, on) }).collect();
        self.offer(a, NAMES + (i - SCHEMAS) as u32, items);
    }

    // ------------------------------------------------------------- layout

    fn rows(&self) -> Vec<Row> {
        let f = &self.form;
        let mut v = Vec::new();
        let restore_pg = matches!(f.tool, DbTool::PgRestore | DbTool::Psql);
        if restore_pg {
            v.push(Row::Tools);
        }
        v.push(Row::Exe);
        let program = f.tool.program();
        v.push(match &self.version {
            _ if self.searched && f.text(EXE).is_empty() => {
                let what = if f.postgres() { "PostgreSQL" } else { "MySQL or MariaDB" };
                Row::Hint(format!("{program} was not found. Install the {what} client tools or choose the executable."), true)
            }
            Some((p, Ok(version))) if p == f.text(EXE) => {
                let (text, warn) = dump::version_hint(f.tool, version, self.server);
                Row::Hint(text, warn)
            }
            Some((p, Err(e))) if p == f.text(EXE) => Row::Hint(e.clone(), true),
            _ => Row::Hint(String::new(), false),
        });
        if f.tool != DbTool::Mysqldump {
            v.push(Row::Database);
        }
        if !f.writes() {
            let creates = self.creates();
            let note = match f.tool {
                DbTool::PgRestore if creates => format!("pg_restore connects to {} and creates the database the archive names.", self.database()),
                DbTool::Psql if creates => format!("The dump creates its own database. psql connects to {} first.", self.database()),
                DbTool::Mysql if creates => "The dump creates the databases it names.".into(),
                _ => String::new(),
            };
            match self.problem() {
                Some(p) => v.push(Row::Hint(p, true)),
                None if !note.is_empty() => v.push(Row::Hint(note, false)),
                None => {}
            }
        }
        v.push(Row::File);
        if f.writes() {
            v.push(Row::Hint("Allowed substitution patterns: {timestamp}, {data_source}, {database}".into(), false));
        } else {
            let missing = self.info_known() && self.info().is_none();
            v.push(match (self.mismatch(), self.info().map(|i| i.kind)) {
                (Some(m), _) => Row::Hint(m.into(), true),
                _ if missing => Row::Hint("There is no such file or directory.".into(), true),
                (_, Some(DbDumpKind::PostgresArchive)) => Row::Hint("A pg_dump archive.".into(), false),
                (_, Some(DbDumpKind::PostgresSql)) => Row::Hint("A plain SQL dump of pg_dump.".into(), false),
                (_, Some(DbDumpKind::MysqlSql)) => Row::Hint("An SQL dump of mysqldump.".into(), false),
                _ => Row::Hint(
                    match f.tool {
                        DbTool::Psql => "psql runs a plain SQL dump (.sql).",
                        DbTool::Mysql => "mysql runs the SQL dump that mysqldump wrote.",
                        _ => "pg_restore reads custom, directory and tar archives.",
                    }
                    .into(),
                    false,
                ),
            });
        }
        let content = |c: DbDumpContent| Row::Choice(CONTENT, "Content:", CONTENTS.iter().find(|x| x.0 == c).unwrap().1);
        match f.tool {
            DbTool::PgDump => {
                v.push(Row::Choice(FORMAT, "Format:", FORMATS.iter().find(|x| x.0 == f.dump.format).unwrap().1));
                v.push(Row::Choice(STATEMENTS, "Statements:", STATEMENT.iter().find(|x| x.0 == f.dump.statements).unwrap().1));
                v.push(content(f.dump.content));
                v.extend([Row::Names(SCHEMAS, "Schemas:"), Row::Names(TABLES, "Tables:"), Row::Names(EXCLUDE, "Exclude tables:")]);
                if f.dump.format == DbDumpFormat::Directory {
                    v.push(Row::Text(JOBS, "Parallel jobs:"));
                }
            }
            DbTool::PgRestore => {
                v.push(content(f.restore.content));
                v.push(Row::Text(SCHEMAS, "Schemas:"));
                if !f.restore.single_transaction {
                    v.push(Row::Text(JOBS, "Parallel jobs:"));
                }
            }
            DbTool::Mysqldump => {
                v.push(Row::Names(SCHEMAS, "Databases to dump:"));
                // Tables can be chosen when one database is dumped.
                if name_list(f.text(SCHEMAS)).len() == 1 {
                    v.push(Row::Names(TABLES, "Tables to dump:"));
                }
            }
            _ => {}
        }
        v.push(Row::Checks);
        v.push(Row::Text(EXTRA, "Extra arguments:"));
        if !f.writes() && f.source.read_only {
            v.push(Row::Hint("The data source is read-only.".into(), true));
        }
        v.push(Row::Preview);
        v
    }
    fn preview_rows(&self, a: &App) -> Vec<(usize, usize)> {
        wrap_rows(&self.preview, self.wide - 32.0 - 20.0 - 30.0, &|s| a.gfx.measure(s, Font::Code12))
    }
    fn height(&mut self, a: &App, row: &Row) -> f32 {
        match row {
            Row::Hint(..) => 22.0,
            Row::Tools => 36.0,
            Row::Checks => self.form.checks(self.masking).len().div_ceil(2) as f32 * 26.0 + 6.0,
            Row::Preview => self.preview_rows(a).len() as f32 * 18.0 + 24.0,
            _ => 34.0,
        }
    }
    fn field(&mut self, a: &mut App, i: usize, r: R) {
        self.rects[i] = r;
        // A short text after a long one starts at the left again.
        if a.gfx.measure(&self.form.fields[i].text, Font::Ui13) < r.w - 20.0 {
            self.form.fields[i].scroll_x = 0.0;
        }
        a.ui_field(&mut self.form.fields[i], r, self.focus == i, Hit::Dialog(FIELD + i as u32));
    }
    fn paint_row(&mut self, a: &mut App, row: Row, x: f32, y: f32, w: f32) {
        let t = a.theme;
        let (fx, fw) = (x + LABEL_W, w - LABEL_W);
        let label = |a: &App, s: &str| a.gfx.text(s, R::new(x, y, LABEL_W - 8.0, 28.0), Font::Ui13, t.fg_strong, Align::Left);
        match row {
            Row::Tools => {
                let names = [DbTool::PgRestore, DbTool::Psql].map(|t| t.program().to_owned());
                a.ui_tabs(x, y, &names, usize::from(self.form.tool == DbTool::Psql), |i| Hit::Dialog(TOOL + i as u32));
            }
            Row::Exe => {
                label(a, "Path to executable:");
                self.field(a, EXE, R::new(fx, y, fw - 60.0, 28.0));
                a.ui_icon_button(fx + fw - 54.0, y + 2.0, icons::CHEVRON_DOWN, Hit::Dialog(LIST_EXE), !self.installs.is_empty());
                a.ui_icon_button(fx + fw - 26.0, y + 2.0, ic::FOLDER, Hit::Dialog(BROWSE_EXE), true);
            }
            Row::Hint(text, warn) => {
                a.gfx.text(&text, R::new(fx, y - 5.0, fw, 20.0), Font::Ui12, if warn { t.danger } else { t.fg_muted }, Align::Left);
            }
            Row::Database => {
                label(a, "Database:");
                let r = R::new(fx, y, fw, 28.0);
                if self.databases.is_some() {
                    let name = if self.form.postgres() { self.database().to_owned() } else { self.form.text(DB).to_owned() };
                    a.ui_combo(r, if name.is_empty() { "As named in the dump" } else { &name }, Hit::Dialog(DATABASE));
                } else {
                    self.field(a, DB, r);
                }
            }
            Row::File => {
                label(a, if self.form.writes() { "Output result to:" } else { "Path to dump:" });
                let archive = self.form.tool == DbTool::PgRestore;
                self.field(a, FILE, R::new(fx, y, fw - if archive { 60.0 } else { 32.0 }, 28.0));
                if archive {
                    a.ui_icon_button(fx + fw - 54.0, y + 2.0, icons::LIST_FILES, Hit::Dialog(BROWSE_FILE), true);
                    a.ui_icon_button(fx + fw - 26.0, y + 2.0, ic::FOLDER, Hit::Dialog(BROWSE_DIR), true);
                } else {
                    a.ui_icon_button(fx + fw - 26.0, y + 2.0, ic::FOLDER, Hit::Dialog(BROWSE_FILE), true);
                }
            }
            Row::Choice(id, name, value) => {
                label(a, name);
                a.ui_combo(R::new(fx, y, fw, 28.0), value, Hit::Dialog(id));
            }
            Row::Names(i, name) => {
                label(a, name);
                self.field(a, i, R::new(fx, y, fw - 32.0, 28.0));
                a.ui_icon_button(fx + fw - 26.0, y + 2.0, icons::ADD, Hit::Dialog(NAMES + (i - SCHEMAS) as u32), true);
            }
            Row::Text(i, name) => {
                label(a, name);
                self.field(a, i, R::new(fx, y, if i == JOBS { 80.0 } else { fw }, 28.0));
            }
            Row::Checks => {
                let half = (fw * 0.515).round();
                for (i, (text, on, enabled)) in self.form.checks(self.masking).into_iter().enumerate() {
                    let (cx, cy) = (fx + (i % 2) as f32 * half, y + (i / 2) as f32 * 26.0);
                    if enabled {
                        a.ui_checkbox(cx, cy, text, *on, Hit::Dialog(CHECK + i as u32));
                    } else {
                        a.gfx.stroke_round(R::new(cx, cy + 4.0, 16.0, 16.0), 3.0, t.border, 1.0);
                        a.gfx.text(text, R::new(cx + 22.0, cy, half - 24.0, 24.0), Font::Ui13, t.fg_faint, Align::Left);
                    }
                }
            }
            Row::Preview => {
                let rows = self.preview_rows(a);
                let r = R::new(x, y + 2.0, w, rows.len() as f32 * 18.0 + 12.0);
                a.gfx.fill_round(r, 4.0, t.input_bg);
                a.gfx.stroke_round(r, 4.0, t.border_popup, 1.0);
                for (i, (from, to)) in rows.into_iter().enumerate() {
                    a.gfx.text(&self.preview[from..to], R::new(r.x + 10.0, r.y + 6.0 + i as f32 * 18.0, r.w - 46.0, 18.0), Font::Code12, t.fg_editor, Align::Left);
                }
                a.ui_icon_button(r.r() - 30.0, r.y + 3.0, icons::COPY, Hit::Dialog(COPY), true);
            }
        }
    }

    fn browse(&mut self, a: &mut App, id: u32) {
        let i = if id == BROWSE_EXE { EXE } else { FILE };
        let text = self.form.text(FILE).to_owned();
        let name = Path::new(&text).file_name().unwrap_or_default().to_string_lossy().into_owned();
        let picked = match id {
            BROWSE_EXE => sys::pick_titled(a.hwnd, false, &format!("Path to {}", self.form.tool.program())),
            BROWSE_DIR => sys::pick_titled(a.hwnd, true, "Path to dump"),
            _ if !self.form.writes() => sys::pick_titled(a.hwnd, false, "Path to dump"),
            // The dialog of Windows does not take the braces' folder: only the name goes along.
            _ => sys::save_path(a.hwnd, "Output result to", &name),
        };
        if let Some(p) = picked {
            self.form.fields[i].set(p.to_string_lossy());
            self.edited(a, i);
        }
    }
}

impl Dialog for DumpDialog {
    fn title(&self) -> String {
        let what = match self.form.tool {
            DbTool::PgDump => "Export with 'pg_dump'",
            DbTool::Mysqldump => "Export with 'mysqldump'",
            DbTool::Mysql => "Restore with 'mysql'",
            _ => "Restore with 'pg_restore'/'psql'",
        };
        format!("{what} ({})", self.source_name())
    }
    fn prepare(&mut self, a: &mut App) {
        self.receive(a);
        let rows = self.rows();
        self.tall = rows.iter().map(|r| self.height(a, r)).sum();
    }
    fn size(&self) -> (f32, f32) {
        (800.0, 32.0 + 12.0 + self.tall + FOOTER + 14.0)
    }
    fn min_size(&self) -> (f32, f32) {
        (640.0, 300.0)
    }
    fn done(&self) -> bool {
        self.done || self.started.get()
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn poll(&mut self, a: &mut App) {
        self.receive(a);
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        self.wide = b.w;
        let v = R::new(b.x, b.y, b.w, (b.h - FOOTER).max(0.0));
        self.view = v;
        self.scroll = self.scroll.clamp(0.0, (self.tall - v.h).max(0.0));
        a.push_hit(v, Hit::Dialog(AREA));
        a.gfx.clip(v);
        let mut y = v.y + 2.0 - self.scroll;
        for row in self.rows() {
            let h = self.height(a, &row);
            // Rows out of sight are painted too: Tab goes through them.
            self.paint_row(a, row, b.x + 16.0, y, b.w - 32.0);
            y += h;
        }
        a.gfx.unclip();
        // What is scrolled out takes no clicks.
        for h in a.hits.iter_mut().filter(|h| matches!(h.1, Hit::Dialog(_))) {
            let (top, end) = (h.0.y.max(v.y), h.0.b().min(v.b()));
            h.0 = R::new(h.0.x, top, h.0.w, (end - top).max(0.0));
        }
        a.ui_vscroll(v, self.tall, self.scroll, None);
        let mut right = b.r() - 16.0;
        let on = !self.blocked();
        for (text, id, primary) in [("Cancel", CANCEL, false), ("Run", RUN, true)] {
            let w = a.button_w(text);
            right -= w;
            a.ui_button(R::new(right, b.b() - 40.0, w, 28.0), text, primary, !primary || on, Hit::Dialog(id));
            right -= 10.0;
        }
        a.gfx.paragraph(&self.error, R::new(b.x + 16.0, b.b() - 44.0, (right - b.x - 24.0).max(0.0), 36.0), Font::Ui12, t.danger);
    }
    fn reveal(&mut self, _: &mut App, r: R) {
        if self.view.h <= 0.0 || r.y >= self.view.b() + self.tall {
            return;
        }
        if r.y < self.view.y {
            self.scroll -= self.view.y - r.y + 8.0;
        } else if r.b() > self.view.b() && r.y < self.view.y + self.tall - self.scroll {
            self.scroll += r.b() - self.view.b() + 8.0;
        }
        self.scroll = self.scroll.clamp(0.0, (self.tall - self.view.h).max(0.0));
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            FIELD..LIST_EXE => {
                let i = (id - FIELD) as usize;
                self.focus = i;
                self.form.fields[i].click(a, self.rects[i], x, y, crate::win::input::mods().shift, clicks);
            }
            LIST_EXE => {
                let current = self.form.text(EXE).to_owned();
                let items = self.installs.iter().map(|i| (i.path.clone(), i.path == current)).collect();
                self.offer(a, id, items);
            }
            BROWSE_EXE | BROWSE_FILE | BROWSE_DIR => self.browse(a, id),
            NAMES..DATABASE => self.choose_names(a, SCHEMAS + (id - NAMES) as usize),
            DATABASE => {
                let now = if self.form.postgres() { self.database().to_owned() } else { self.form.text(DB).to_owned() };
                let mut names = self.databases.clone().unwrap_or_default();
                if !self.form.postgres() {
                    names.insert(0, "As named in the dump".into());
                }
                let items = names.into_iter().map(|n| { let on = n == now; (n, on) }).collect();
                self.offer(a, id, items);
            }
            FORMAT => {
                let now = self.form.dump.format;
                self.offer(a, id, FORMATS.iter().map(|f| (f.1.into(), f.0 == now)).collect());
            }
            STATEMENTS => {
                let now = self.form.dump.statements;
                self.offer(a, id, STATEMENT.iter().map(|s| (s.1.into(), s.0 == now)).collect());
            }
            CONTENT => {
                let now = if self.form.writes() { self.form.dump.content } else { self.form.restore.content };
                self.offer(a, id, CONTENTS.iter().map(|c| (c.1.into(), c.0 == now)).collect());
            }
            TOOL | 35 => {
                self.form.picked = true;
                self.use_tool(a, if id == TOOL { DbTool::PgRestore } else { DbTool::Psql });
            }
            COPY => {
                sys::clipboard_set(a.hwnd, &self.preview);
                a.flash("Copied to the clipboard");
            }
            RUN => self.run(a),
            CANCEL => self.done = true,
            CHECK..PICK => {
                if let Some((_, on, true)) = self.form.checks(self.masking).into_iter().nth((id - CHECK) as usize) {
                    *on = !*on;
                }
                self.changed(a);
            }
            _ => {}
        }
    }
    fn action(&mut self, a: &mut App, id: u32) {
        let Some(i) = id.checked_sub(PICK).map(|i| i as usize) else { return };
        let Some(text) = self.menu.1.get(i).cloned() else { return };
        match self.menu.0 {
            LIST_EXE => {
                self.form.fields[EXE].set(text);
                self.check_tool(a);
            }
            DATABASE => self.form.fields[DB].set(if !self.form.postgres() && i == 0 { String::new() } else { text }),
            FORMAT => {
                self.form.dump.format = FORMATS[i].0;
                let path = dump::with_extension(self.form.text(FILE), FORMATS[i].0);
                self.form.fields[FILE].set(path);
            }
            STATEMENTS => self.form.dump.statements = STATEMENT[i].0,
            CONTENT if self.form.writes() => self.form.dump.content = CONTENTS[i].0,
            CONTENT => self.form.restore.content = CONTENTS[i].0,
            n @ NAMES..DATABASE => {
                let f = SCHEMAS + (n - NAMES) as usize;
                let list = toggle_name(&self.form.fields[f].text, &text);
                self.form.fields[f].set(list);
            }
            _ => {}
        }
        self.changed(a);
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        if let Some(Hit::Dialog(id @ FIELD..LIST_EXE)) = a.pressed {
            let i = (id - FIELD) as usize;
            self.form.fields[i].click(a, self.rects[i], x, y, true, 1);
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        let before = self.form.fields[self.focus].text.clone();
        let used = self.form.fields[self.focus].key(vk, m, a.hwnd);
        if self.form.fields[self.focus].text != before {
            self.edited(a, self.focus);
        }
        used
    }
    fn char(&mut self, a: &mut App, ch: char) -> bool {
        if self.focus == JOBS && !ch.is_ascii_digit() {
            return false;
        }
        let used = self.form.fields[self.focus].char(ch);
        self.edited(a, self.focus);
        used
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) {
        self.scroll += lines * 34.0;
    }
    fn text_cursor(&self, id: u32) -> bool {
        (FIELD..LIST_EXE).contains(&id)
    }
    fn tip(&self, id: u32) -> Option<(String, &'static str)> {
        let archive = self.form.tool == DbTool::PgRestore;
        let text = match id {
            LIST_EXE => "Installed Copies",
            BROWSE_FILE if archive => "Choose File…",
            BROWSE_DIR => "Choose Directory Archive…",
            BROWSE_EXE | BROWSE_FILE => "Browse…",
            NAMES..DATABASE => "Choose from the Server…",
            COPY => "Copy Command",
            _ => return None,
        };
        Some((text.into(), ""))
    }
}

#[cfg(test)]
impl DumpDialog {
    pub fn command(&self) -> &str {
        &self.preview
    }
    pub fn hints(&self) -> Vec<String> {
        self.rows().into_iter().filter_map(|r| if let Row::Hint(t, _) = r { Some(t) } else { None }).collect()
    }
    /// Everything asked in the background was answered.
    pub fn settled(&self) -> bool {
        self.databases.is_some() && self.version.is_some() && (self.form.writes() || self.info_known())
    }
}
