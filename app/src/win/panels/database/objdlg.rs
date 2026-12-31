//! Rename, Confirm Drop, Truncate, New Database, New Schema and Drop Database: small dialogs
//! that show the SQL they run, and stay open with the server's error when it refuses.

use super::dbdialog::{Fetch, Preview, Runner};
use super::explorer::Explorer;
use super::objects::{self, CreateOptions, DropOptions, Kind, Object};
use crate::win::app::{App, Hit, Tool};
use crate::win::dialogs::ok_cancel;
use crate::win::gfx::{Font, R};
use crate::win::input::Mods;
use crate::win::menu::{Action, MenuItem};
use crate::win::panel::Dialog;
use crate::win::ui::TextField;
use ide_db::{DataSource, DbDriver as D, split_target};
use std::any::Any;

const OK: u32 = 1;
const CANCEL: u32 = 2;
const PREVIEW: u32 = 3;
const TEMPLATE: u32 = 4;
const FIELD: u32 = 10;
const CHECK: u32 = 30;
const PICK: u32 = 500;
const TEMPLATES: [&str; 3] = ["Server default", "template0", "template1"];

pub enum What {
    Rename(Object),
    RenameDatabase(String),
    /// Objects of one kind; the constraint is a SQL Server column's default.
    Drop(Vec<Object>, Option<String>),
    Truncate { schema: String, table: String },
    NewDatabase,
    NewSchema,
    DropDatabase(Vec<String>),
}

pub struct ObjectDialog {
    /// Bound to the target it works on.
    source: DataSource,
    what: What,
    /// Label and text; the first is the name.
    fields: Vec<(&'static str, TextField, R)>,
    focus: usize,
    template: usize,
    /// Label, whether it is on, whether it can be.
    checks: Vec<(&'static str, bool, bool)>,
    version: Fetch<u32>,
    statements: Vec<String>,
    preview: Preview,
    runner: Runner,
    /// Paragraphs above the preview decide the height.
    height: f32,
    done: bool,
}

pub fn open(a: &mut App, source: DataSource, what: What) {
    let d = source.driver;
    let field = |label: &'static str, hint: &str| (label, TextField::new("").placeholder(hint), R::default());
    let option = |label| field(label, "Server default");
    let pg = d == D::Postgres;
    let (mut fields, mut checks) = (vec![], vec![]);
    match &what {
        What::Rename(Object { name, .. }) | What::RenameDatabase(name) => {
            let mut f = TextField::new(name.clone());
            f.anchor = 0;
            fields.push(("New name:", f, R::default()));
        }
        What::Drop(objects, _) => {
            let kind = objects.first().map(|o| o.kind);
            checks.push(("Use IF EXISTS", false, kind.is_some_and(|k| objects::takes_if_exists(d, k))));
            if pg {
                checks.push(("Cascade: also drop the objects that depend on it", false, true));
            }
        }
        What::Truncate { .. } if pg => checks.extend([("Restart identity: serial columns count from the start again", false, true), ("Cascade: also truncate the tables that reference it", false, true)]),
        What::Truncate { .. } => {}
        What::NewDatabase => {
            fields.push(field("Name:", ""));
            if pg {
                fields.extend([option("Owner:"), option("Encoding:"), option("Tablespace:")]);
            } else if d == D::SqlServer {
                fields.push(option("Collation:"));
            }
        }
        What::NewSchema => {
            fields.push(field("Name:", ""));
            match d {
                D::Mysql => fields.extend([option("Character set:"), option("Collation:")]),
                D::Postgres | D::SqlServer => fields.push(option("Owner:")),
                _ => {}
            }
        }
        What::DropDatabase(_) if pg || d == D::SqlServer => checks.push(("Close the sessions of other clients", false, d == D::SqlServer)),
        What::DropDatabase(_) => {}
    }
    let mut o = ObjectDialog { source, what, fields, focus: 0, template: 0, checks, version: Fetch::default(), statements: vec![], preview: Preview::default(), runner: Runner::default(), height: 300.0, done: false };
    if pg && matches!(o.what, What::DropDatabase(_)) {
        let id = o.source.id.clone();
        o.version.start(a, move |db| async move { db.server_version(&id).await });
    }
    o.changed();
    a.open_dialog(Box::new(o));
}

impl ObjectDialog {
    fn text(&self, label: &str) -> String {
        self.fields.iter().find(|f| f.0 == label).map(|f| f.1.text.trim().to_owned()).unwrap_or_default()
    }
    fn on(&self, i: usize) -> bool {
        self.checks.get(i).is_some_and(|c| c.1 && c.2)
    }
    fn options(&self) -> CreateOptions {
        CreateOptions {
            owner: self.text("Owner:"),
            template: if self.template == 0 { String::new() } else { TEMPLATES[self.template].into() },
            encoding: self.text("Encoding:"),
            tablespace: self.text("Tablespace:"),
            charset: self.text("Character set:"),
            collation: self.text("Collation:"),
        }
    }
    fn changed(&mut self) {
        let d = self.source.driver;
        let name = self.fields.first().map(|f| f.1.text.trim().to_owned()).unwrap_or_default();
        let shown = if name.is_empty() { "<name>" } else { &name };
        self.statements = match &self.what {
            What::Rename(o) if name.is_empty() || name == o.name => vec![],
            What::RenameDatabase(o) if name.is_empty() || name == *o => vec![],
            What::Rename(o) => vec![objects::rename(d, o, &name)],
            What::RenameDatabase(o) => vec![objects::rename_database(d, o, &name)],
            What::Drop(all, constraint) => {
                let options = DropOptions { if_exists: self.on(0), cascade: self.on(1), constraint: constraint.clone() };
                all.iter().map(|o| objects::drop(d, o, &options)).collect()
            }
            What::Truncate { schema, table } => vec![objects::truncate(d, schema, table, self.on(0), self.on(1))],
            What::NewDatabase => vec![objects::create_database(d, shown, &self.options())],
            What::NewSchema => vec![objects::create_schema(d, shown, &self.options())],
            What::DropDatabase(all) => all.iter().map(|n| objects::drop_database(d, n, self.on(0))).collect(),
        };
        let script = super::tablesql::script(&self.statements);
        if script != self.preview.sql() {
            self.runner.clear();
        }
        self.preview.set(if script.is_empty() { "-- The name stays".into() } else { script });
    }
    /// The question above the options.
    fn lead(&self) -> String {
        let d = self.source.driver;
        match &self.what {
            What::Drop(all, _) => match &all[..] {
                [o] => format!("Drop {} {}? This cannot be undone.", o.kind.word(), objects::reference(d, o)),
                _ => {
                    let names: Vec<&str> = all.iter().take(20).map(|o| o.name.as_str()).collect();
                    let more = if all.len() > 20 { format!(" and {} more", all.len() - 20) } else { String::new() };
                    let kind = all[0].kind;
                    let word = if all.iter().any(|o| o.kind != kind) { "object" } else { kind.word() };
                    let plural = match word.strip_suffix('x') { Some(w) => format!("{w}xes"), None => format!("{word}s") };
                    format!("Drop {} {plural}: {}{more}? This cannot be undone.", all.len(), names.join(", "))
                }
            },
            What::Truncate { table, .. } => format!("Delete all rows of {table}? This cannot be undone."),
            What::DropDatabase(all) => format!("Drop {} {}, with everything in {}? This cannot be undone. Osiris closes its own connections first.", if all.len() == 1 { "database" } else { "databases" }, all.join(", "), if all.len() == 1 { "it" } else { "them" }),
            What::Rename(o) if o.kind == Kind::Schema => "SQL that names the schema has to be changed by hand.".into(),
            What::NewDatabase if d == D::Postgres => "Restoring a dump needs template0: template1 may already hold extensions and schemas.".into(),
            _ => String::new(),
        }
    }
    fn valid(&self) -> bool {
        !self.statements.is_empty() && self.fields.first().is_none_or(|f| !f.1.text.trim().is_empty())
    }
    fn submit(&mut self, a: &mut App) {
        if self.runner.busy() {
            return;
        }
        if self.statements.is_empty() {
            self.done = true;
            return;
        }
        if !self.valid() {
            return;
        }
        let (target, all) = (self.source.id.clone(), self.statements.clone());
        let server = split_target(&target).0.to_owned();
        let sql = all[0].clone();
        match &self.what {
            What::Rename(_) => self.runner.execute(a, &target, "Cannot rename", all),
            What::Drop(..) => self.runner.execute(a, &target, "Cannot drop", all),
            What::Truncate { .. } => self.runner.execute(a, &target, "Cannot truncate", all),
            What::NewSchema => self.runner.execute(a, &target, "Cannot create the schema", all),
            What::NewDatabase => {
                let template = if self.source.driver == D::SqlServer { "model" } else { TEMPLATES[self.template.max(1)] };
                // Without a choice it is template1 that must not be in use.
                let template = if self.template == 0 && template == TEMPLATES[1] { TEMPLATES[2] } else { template };
                self.runner.start(a, &server.clone(), "Cannot create the database", move |db| Box::pin(async move { db.create_database(&server, template, &sql).await }));
            }
            What::RenameDatabase(name) => {
                let name = name.clone();
                self.runner.start(a, &server.clone(), "Cannot rename the database", move |db| Box::pin(async move { db.rename_database(&server, &name, &sql).await }));
            }
            What::DropDatabase(names) => {
                let names = names.clone();
                self.runner.start(a, &server.clone(), "Cannot drop the database", move |db| {
                    Box::pin(async move {
                        for (name, sql) in names.iter().zip(&all) {
                            if let Err(mut e) = db.drop_database(&server, name, sql).await {
                                if names.len() > 1 {
                                    e.message = format!("{name}: {}", e.message);
                                }
                                return Err(e);
                            }
                        }
                        Ok(())
                    })
                });
            }
        }
    }

    #[cfg(test)]
    pub fn state(&self) -> (bool, String, String) {
        (self.valid() && !self.runner.busy(), self.preview.sql().to_owned(), self.runner.error().to_owned())
    }
}

impl Dialog for ObjectDialog {
    fn title(&self) -> String {
        match &self.what {
            What::Rename(o) => format!("Rename {} {}", o.kind.word(), o.name),
            What::RenameDatabase(n) => format!("Rename Database {n}"),
            What::Drop(..) => "Confirm Drop".into(),
            What::Truncate { .. } => "Truncate Table".into(),
            What::NewDatabase => "New Database".into(),
            What::NewSchema => "New Schema".into(),
            What::DropDatabase(_) => "Drop Database".into(),
        }
    }
    fn size(&self) -> (f32, f32) {
        (540.0, self.height)
    }
    fn min_size(&self) -> (f32, f32) {
        (420.0, self.height)
    }
    fn prepare(&mut self, a: &mut App) {
        // Rows, the wrapped question, the preview and what it takes to show an error.
        let wrap = |s: &str| if s.is_empty() { 0.0 } else { crate::win::ui::wrap_rows(s, 500.0, &|s| a.gfx.measure(s, Font::Ui13)).len() as f32 * 20.0 + 8.0 };
        let template = matches!(self.what, What::NewDatabase) && self.source.driver == D::Postgres;
        let rows = self.fields.len() as f32 * 34.0 + self.checks.len() as f32 * 28.0 + if template { 34.0 } else { 0.0 };
        let lines = self.statements.iter().map(|s| s.lines().count()).sum::<usize>().clamp(2, 6) as f32;
        self.height = 40.0 + 12.0 + wrap(&self.lead()) + rows + 26.0 + lines * 18.0 + 14.0 + wrap(self.runner.error()).min(108.0) + 60.0;
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn poll(&mut self, a: &mut App) {
        if self.version.poll() {
            // `drop database … with (force)` came with PostgreSQL 13.
            self.checks[0].2 = self.version.ok().is_some_and(|v| *v >= 130_000);
        }
        if self.runner.poll() {
            self.done = true;
            if let What::DropDatabase(names) = &self.what {
                let id = split_target(&self.source.id).0.to_owned();
                let gone: Vec<String> = names.iter().map(|n| format!("{id}:{n}")).collect();
                a.panel::<Explorer, _>(Tool::Database, |p, _| gone.iter().for_each(|t| p.forget(t)));
            }
        }
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let (x, w) = (b.x + 16.0, b.w - 32.0);
        let mut y = b.y + 12.0;
        let lead = self.lead();
        let form = !self.fields.is_empty();
        let say = |a: &mut App, y: &mut f32| {
            if !lead.is_empty() {
                *y += a.gfx.paragraph(&lead, R::new(x, *y, w, 400.0), Font::Ui13, if form { t.fg_muted } else { t.fg_strong }) + 8.0;
            }
        };
        if !form {
            say(a, &mut y)
        }
        let template = matches!(self.what, What::NewDatabase) && self.source.driver == D::Postgres;
        let focus = self.focus;
        for (i, (label, f, r)) in self.fields.iter_mut().enumerate() {
            // The template belongs under the owner, in front of the encoding it decides on.
            if i == 2 && template {
                a.ui_label(R::new(x, y, 104.0, 28.0), "Template:");
                a.ui_combo(R::new(x + 108.0, y, w - 108.0, 28.0), TEMPLATES[self.template], Hit::Dialog(TEMPLATE));
                y += 34.0;
            }
            a.ui_label(R::new(x, y, 104.0, 28.0), label);
            *r = R::new(x + 108.0, y, w - 108.0, 28.0);
            a.ui_field(f, *r, i == focus, Hit::Dialog(FIELD + i as u32));
            y += 34.0;
        }
        for (i, (label, on, can)) in self.checks.iter().enumerate() {
            if *can {
                a.ui_checkbox(x, y, label, *on, Hit::Dialog(CHECK + i as u32));
            } else {
                a.gfx.stroke_round(R::new(x, y + 4.0, 16.0, 16.0), 3.0, t.border_popup, 1.0);
                a.gfx.text(label, R::new(x + 22.0, y, w - 22.0, 24.0), Font::Ui13, t.fg_faint, crate::win::gfx::Align::Left);
            }
            y += 28.0;
        }
        if form {
            say(a, &mut y)
        }
        let foot = b.b() - 52.0;
        let error = self.runner.paint(a, R::new(x, foot - 200.0, w, 200.0));
        a.ui_label(R::new(x, y, w, 22.0), "Preview:");
        y += 24.0;
        self.preview.paint(a, R::new(x, y, w, (foot - error - y - 2.0).max(20.0)), Hit::Dialog(PREVIEW));
        if self.runner.busy() {
            a.ui_label(R::new(x, b.b() - 40.0, 200.0, 28.0), "Running…");
        }
        let ok = match self.what {
            What::Drop(..) | What::DropDatabase(_) => "Drop",
            What::Truncate { .. } => "Truncate",
            _ => "OK",
        };
        let same = matches!(self.what, What::Rename(_) | What::RenameDatabase(_)) && self.statements.is_empty();
        ok_cancel(a, b, ok, (self.valid() || same) && !self.runner.busy());
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            CANCEL => self.done = true,
            _ if self.runner.busy() => {}
            OK => self.submit(a),
            TEMPLATE => {
                let items = TEMPLATES.iter().enumerate().map(|(i, s)| MenuItem::new(*s, Action::Dialog(PICK + i as u32)).checked(i == self.template)).collect();
                a.open_menu_below(items, a.hit_rect(Hit::Dialog(TEMPLATE)));
            }
            FIELD..CHECK => {
                let i = (id - FIELD) as usize;
                if let Some((_, f, r)) = self.fields.get_mut(i) {
                    self.focus = i;
                    f.click(a, *r, x, y, crate::win::input::mods().shift, clicks);
                }
            }
            CHECK..PICK => {
                if let Some(c) = self.checks.get_mut((id - CHECK) as usize) {
                    c.1 = !c.1
                }
                self.changed();
            }
            _ => {}
        }
    }
    fn action(&mut self, _: &mut App, id: u32) {
        if let Some(i) = id.checked_sub(PICK).filter(|i| *i < 3) {
            self.template = i as usize;
            self.changed();
        }
    }
    fn drag(&mut self, a: &mut App, x: f32, y: f32) {
        if let Some(Hit::Dialog(id)) = a.pressed
            && let Some((_, f, r)) = id.checked_sub(FIELD).and_then(|i| self.fields.get_mut(i as usize))
        {
            f.click(a, *r, x, y, true, 1);
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        if self.runner.busy() {
            return false;
        }
        let Some((_, f, _)) = self.fields.get_mut(self.focus) else { return false };
        let used = f.key(vk, m, a.hwnd);
        if used {
            self.changed()
        }
        used
    }
    fn char(&mut self, _: &mut App, ch: char) -> bool {
        if self.runner.busy() {
            return false;
        }
        let used = self.fields.get_mut(self.focus).is_some_and(|f| f.1.char(ch));
        if used {
            self.changed()
        }
        used
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, lines: f32) {
        self.preview.wheel(lines);
    }
    fn text_cursor(&self, id: u32) -> bool {
        (FIELD..CHECK).contains(&id)
    }
}
