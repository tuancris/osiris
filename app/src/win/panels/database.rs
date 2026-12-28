mod console;
mod data;
#[allow(dead_code)]
mod dbicons;
mod engine;
mod export;
mod exportdlg;
mod form;
pub(in crate::win) mod grid;
pub(in crate::win) mod output;
mod schema;
mod sql;
mod sqlbar;
mod sqldialogs;
#[allow(dead_code)]
mod sqltext;
mod value;
mod vendors;
mod view;
use super::super::{
    app::{App, Hit, Tool},
    gfx::R,
    input::Mods,
    menu::{Action, MenuItem},
    panel::{Dialog, Panel},
    ui::TextField,
};
use crate::{icons, model::runconfig::fresh_id};
use dbicons as ic;
use engine::{Inbox, engine};
use ide_db::{DataSource, DbDriver as D, DbManager, DbSourceFolder, DbTableKind, source};
pub use output::{closing, is_page, page_icon, page_title, page_wheel, paint_page, resizing, tip};
pub use sqlbar::{SCHEMA_KIND, click as sql_click, command, completes, completions, gutter as sql_gutter, kind_icon, line as sql_line, run_console, supports, tip as sql_tip, toolbar as sql_toolbar};
use std::{any::Any, path::PathBuf, sync::Arc};

pub fn create(tool: Tool) -> Option<Box<dyn Panel>> {
    if tool == Tool::DatabaseOutput {
        return Some(Box::<output::Output>::default());
    }
    (tool == Tool::Database).then(|| Box::<Explorer>::default() as Box<dyn Panel>)
}
fn hit(i: u32) -> Hit {
    Hit::Panel(Tool::Database, i)
}
#[derive(Default)]
struct Explorer {
    compare_from:Option<String>,
    anchor: R,
    root: Option<PathBuf>,
    sources: Vec<DataSource>,
    folders: Vec<DbSourceFolder>,
    selected: String,
    schemas: Vec<String>,
    schema: String,
    tables: Vec<(String, DbTableKind)>,
    table: String,
    status: String,
    request: String,
    scroll: usize,
    /// The selected data source is expanded.
    open: bool,
    /// The highlighted row, by hit id.
    lead: u32,
    /// The painted tree: hit id, depth, expandable, expanded.
    rows: Vec<(u32, usize, bool, bool)>,
    rows_x: f32,
    visible: usize,
}
enum Tree {
    Reload,
    Schemas(Vec<String>),
    Tables(Vec<(String, DbTableKind)>),
    Disconnected,
}
type Response = (String, Result<Tree, String>);
impl Explorer {
    fn reload(&mut self, a: &App) {
        let db = engine(a.notify()).db(a.project.as_deref());
        self.root = a.project.clone();
        sqlbar::refresh();
        match db.sources() {
            Ok(v) => self.sources = v,
            Err(e) => self.status = e.message,
        }
        if let Some(p) = &self.root {
            match source::load_folders(p) {
                Ok(v) => self.folders = v,
                Err(e) => self.status = e.message,
            }
        }
    }
    fn fetch(&mut self, a: &App, op: u32) {
        let db = engine(a.notify()).db(a.project.as_deref());
        self.request = fresh_id();
        let token = self.request.clone();
        let id = self.selected.clone();
        let schema = self.schema.clone();
        self.tables.clear();
        self.table.clear();
        if op != 11 {
            self.schemas.clear();
            self.schema.clear();
            self.open = op != 3;
        }
        self.status = "Working…".into();
        engine(a.notify()).run(Inbox::Explorer, async move {
            let r = match op {
                3 => {
                    db.disconnect_source(&id).await;
                    Ok(Tree::Disconnected)
                }
                11 => db.tables(&id, &schema).await.map(|v| Tree::Tables(v.into_iter().map(|t| (t.name, t.kind)).collect())),
                _ => db.schemas(&id).await.map(Tree::Schemas),
            };
            (token, r.map_err(engine::msg))
        });
    }
}
impl Explorer {
    fn choose(&mut self, source: String) {
        if self.selected != source {
            self.selected = source;
            self.open = false;
            self.schemas.clear();
            self.schema.clear();
            self.tables.clear();
            self.request.clear();
            self.status.clear();
        }
        self.table.clear();
    }
    /// Moves the highlight to a row, with the source, schema or table it stands for.
    fn highlight(&mut self, id: u32) {
        self.lead = id;
        match id {
            400000.. => self.table.clear(),
            200000.. => {
                if let Some((t, _)) = self.tables.get((id - 200000) as usize) {
                    self.table = t.clone()
                }
            }
            100000.. => self.table.clear(),
            100.. => {
                if let Some(s) = self.sources.get((id - 100) as usize) {
                    let id = s.id.clone();
                    self.choose(id)
                }
            }
            _ => {}
        }
        if let Some(i) = self.rows.iter().position(|r| r.0 == id) {
            let page = self.visible.max(1);
            self.scroll = self.scroll.clamp((i + 1).saturating_sub(page), i);
        }
    }
    /// Expands or collapses a row; a table opens.
    fn toggle(&mut self, a: &mut App, id: u32) {
        match id {
            400000.. => {}
            200000.. => self.click(a, 5, 0., 0., 1),
            100000.. => {
                let Some(s) = self.schemas.get((id - 100000) as usize).cloned() else { return };
                if s == self.schema {
                    self.schema.clear();
                    self.tables.clear()
                } else {
                    self.schema = s;
                    self.fetch(a, 11)
                }
            }
            100.. => {
                if self.open {
                    self.open = false
                } else if self.schemas.is_empty() {
                    self.fetch(a, 2)
                } else {
                    self.open = true
                }
            }
            _ => {}
        }
    }
}
impl Panel for Explorer {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn paint(&mut self, a: &mut App, _: Tool, b: R) {
        if self.root != a.project || self.root.is_none() && self.request.is_empty() {
            *self = Self::default();
            self.request = fresh_id();
            self.reload(a)
        }
        self.anchor = R::new(b.x + 8., b.y + 2., 24., 24.);
        let yes = !self.selected.is_empty();
        let table = !self.table.is_empty();
        for (i, icon) in [ic::ADD_DROPDOWN, ic::PROPERTIES, icons::REFRESH, ic::DISCONNECT, ic::CONSOLE, ic::TABLE]
            .into_iter()
            .enumerate()
        {
            a.ui_icon_button(
                b.x + 6. + i as f32 * 27.,
                b.y + 2.,
                icon,
                hit(i as u32),
                i == 0 || yes && (i != 5 || table),
            );
        }
        let ddl = R::new(b.x + 169., b.y + 2., 36., 24.);
        a.ui_label(ddl, "DDL");
        if table {
            a.hit(ddl, hit(6))
        }
        let mut n = 0;
        let (lead, focused) = (self.lead, a.focus == super::super::app::Focus::Panel(Tool::Database));
        let mut rows = Vec::new();
        let mut row = |depth, icon, label: &str, branch, open, id| {
            rows.push((id, depth, branch, open));
            let y = b.y + 30. + (n as f32 - self.scroll as f32) * 24.;
            n += 1;
            if y >= b.y + 30. && y + 24. <= b.b() - 24. {
                a.ui_tree_row(R::new(b.x, y, b.w, 24.), depth, branch, open, Some(icon), label, "", id == lead, focused, hit(id));
            }
        };

        for group in 0..=self.folders.len() {
            let folder = self.folders.get(group);
            if let Some(f) = folder {
                row(0, ic::FOLDER, &f.name, false, false, 400000 + group as u32)
            }
            let depth = usize::from(folder.is_some());
            for (i, s) in self.sources.iter().enumerate() {
                if self.folders.iter().position(|f| f.sources.contains(&s.id)).unwrap_or(self.folders.len()) != group {
                    continue;
                }
                let sel = self.selected == s.id && self.open;
                row(depth, ic::vendor(s.driver, &s.vendor), &s.name, true, sel, 100 + i as u32);
                if sel {
                    for (j, sc) in self.schemas.iter().enumerate() {
                        let active = sc == &self.schema;
                        row(depth + 1, ic::SCHEMA, sc, true, active, 100000 + j as u32);
                        if active {
                            for (k, (t, kind)) in self.tables.iter().enumerate() {
                                let icon = match kind {
                                    DbTableKind::View => ic::VIEW,
                                    DbTableKind::MaterializedView => ic::MATVIEW,
                                    _ => ic::TABLE,
                                };
                                row(depth + 2, icon, t, false, false, 200000 + k as u32)
                            }
                        }
                    }
                }
            }
        }
        self.rows = rows;
        self.rows_x = b.x;
        self.visible = ((b.h - 54.) / 24.).max(1.) as usize;
        self.scroll = self.scroll.min((n as usize).saturating_sub(((b.h - 54.) / 24.).max(1.) as usize));
        if self.sources.is_empty() {
            a.ui_empty(
                R::new(b.x, b.y + 55., b.w, b.h - 80.),
                "No data sources",
                &[("New Data Source…", hit(0)), ("New Folder…", hit(7))],
            )
        }
        a.ui_label(R::new(b.x + 8., b.b() - 24., b.w - 12., 24.), &self.status);
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, l: f32) {
        self.scroll = (self.scroll as f32 + l).max(0.) as usize
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        let key = VIRTUAL_KEY(vk);
        if m.ctrl && key == VK_F5 {
            self.click(a, 2, 0., 0., 1);
            return true;
        }
        if m.ctrl || m.alt || m.shift || self.rows.is_empty() {
            return false;
        }
        let at = self.rows.iter().position(|r| r.0 == self.lead);
        let row = at.map(|i| self.rows[i]);
        let last = self.rows.len() - 1;
        let to = match key {
            VK_UP => at.map_or(0, |i| i.saturating_sub(1)),
            VK_DOWN => at.map_or(0, |i| (i + 1).min(last)),
            VK_HOME => 0,
            VK_END => last,
            VK_PRIOR => at.unwrap_or(0).saturating_sub(self.visible),
            VK_NEXT => (at.unwrap_or(0) + self.visible).min(last),
            VK_LEFT => match (at, row) {
                (_, Some((id, _, true, true))) => {
                    self.toggle(a, id);
                    return true;
                }
                (Some(i), Some((_, depth, ..))) => (0..i).rev().find(|&j| self.rows[j].1 < depth).unwrap_or(i),
                _ => 0,
            },
            VK_RIGHT => match (at, row) {
                (_, Some((id, _, true, false))) => {
                    self.toggle(a, id);
                    return true;
                }
                (i, _) => i.map_or(0, |i| (i + 1).min(last)),
            },
            VK_RETURN => {
                if let Some((id, ..)) = row {
                    self.toggle(a, id)
                }
                return true;
            }
            VK_F4 if !self.table.is_empty() => {
                self.click(a, 5, 0., 0., 1);
                return true;
            }
            VK_DELETE if row.is_some_and(|r| (100..100000).contains(&r.0)) => {
                self.click(a, 16, 0., 0., 1);
                return true;
            }
            _ => return false,
        };
        self.highlight(self.rows[to].0);
        true
    }
    fn poll(&mut self, a: &mut App) {
        if let Some(e) = engine::running() {
            for v in e.take(Inbox::Explorer) {
                if let Ok(v) = v.downcast::<Response>() {
                    let (token, r) = *v;
                    if token != self.request || self.root != a.project {
                        continue;
                    }
                    self.status = String::new();
                    match r {
                        Ok(Tree::Reload) => {
                            *self = Self::default();
                            self.reload(a)
                        }
                        Ok(Tree::Schemas(s)) => {
                            self.schemas = s;
                            self.status = "Connected".into()
                        }
                        Ok(Tree::Tables(t)) => self.tables = t,
                        Ok(Tree::Disconnected) => self.selected.clear(),
                        Err(m) => self.status = m,
                    }
                }
            }
        }
    }
    fn context(&mut self, a: &mut App, id: u32, x: f32, y: f32) {
        if id>=100{self.highlight(id);}
        if (200000..400000).contains(&id){
            let item=|label:&str,i|MenuItem::new(label,Action::Panel(Tool::Database,i));
            a.open_menu(vec![item("Edit Data",5).icon(ic::TABLE).key("F4"),item("Go to DDL",6),item("Query Console",17).icon(ic::CONSOLE)],x,y);return
        }
        if (100000..200000).contains(&id){
            let Some(sc)=self.schemas.get((id-100000) as usize) else{return};
            let mut items=vec![MenuItem::new("Show Diagram",Action::Panel(Tool::Database,600000+id-100000))];
            let choices=self.schemas.iter().enumerate().filter(|(_,s)|*s!=sc).map(|(j,name)|MenuItem::new(name.clone(),Action::Panel(Tool::Database,700000+j as u32))).collect::<Vec<_>>();
            self.compare_from=Some(sc.clone());
            if !choices.is_empty(){items.push(MenuItem::sub("Compare Schema with",choices));}
            a.open_menu(items,x,y);return
        }
        if !(100..100000).contains(&id) {
            return;
        }
        if let Some(s) = self.sources.get((id - 100) as usize) {
            let _ = s;
            let item = |label: &str, i| MenuItem::new(label, Action::Panel(Tool::Database, i));
            let mut folders = vec![item("Root", 500000)];
            for (i, f) in self.folders.iter().enumerate() {
                folders.push(item(&f.name, 500001 + i as u32))
            }
            a.open_menu(
                vec![
                    item("Properties…", 1),
                    item("Refresh", 2),
                    item("Query Console", 17),
                    item("Disconnect", 3),
                    MenuItem::sub("Move to Folder", folders),
                    MenuItem::sep(),
                    item("Remove Data Source…", 16),
                ],
                x,
                y,
            );
        }
    }
    fn action(&mut self, a: &mut App, id: u32) {
        self.click(a, id, 0., 0., 1)
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, count: u32) {
        let current = self.sources.iter().find(|s| s.id == self.selected).cloned();
        match id {
            0 => {
                let (x, y) = if self.anchor.contains(x, y) { (self.anchor.x, self.anchor.b() + 2.) } else { (x, y) };
                a.open_menu(vendors::menu(&self.sources), x, y);
                if let Some(m) = a.menu.as_mut() {
                    m.database = true;
                }
            }
            8 => {
                if let Some(p) = super::super::sys::pick(a.hwnd, false) {
                    a.open_dialog(Box::new(Editor::new(a, vendors::file(p), 2)))
                }
            }
            9 => a.open_dialog(Box::new(super::super::dialogs::InputDialog::new(
                "Data Source from URL",
                "URL",
                "",
                vendors::import,
            ))),
            10 => vendors::import(a, super::super::sys::clipboard_get(a.hwnd).unwrap_or_default()),
            17 | 4 => {
                if let Some(s) = current.or_else(|| (self.sources.len() == 1).then(|| self.sources[0].clone())) {
                    console::open(a, &s)
                } else {
                    a.notice("Select a data source", "Add or select a data source to run SQL queries.", 0, vec![])
                }
            }
            2 | 3 if current.is_some() => self.fetch(a, id),
            600000..=799999=>{
                if let Some(sc)=self.schemas.get((id%100000)as usize){
                    // "Compare <from> with <sc>": the right-clicked schema stays on the left.
                    match self.compare_from.clone().filter(|_|id>=700000){
                        Some(from)=>schema::open(a,self.selected.clone(),from,Some(sc.clone())),
                        None=>schema::open(a,self.selected.clone(),sc.clone(),None),
                    }
                }
            }
            500000.. => {
                if let Some(root) = &a.project {
                    let move_to = || -> ide_core::IdeResult<()> {
                        let mut groups = source::load_folders(root)?;
                        for f in &mut groups {
                            f.sources.retain(|s| s != &self.selected)
                        }
                        if id > 500000 {
                            let Some(f) = groups.get_mut((id - 500001) as usize) else {
                                return Err(ide_core::IdeError::invalid("Folder no longer exists"));
                            };
                            f.sources.push(self.selected.clone());
                        }
                        source::save_folders(root, &groups)
                    };
                    match move_to() {
                        Ok(()) => self.reload(a),
                        Err(e) => self.status = e.message,
                    }
                }
            }
            16 => {
                if let Some(s) = current {
                    a.open_dialog(Box::new(super::super::dialogs::ConfirmDialog::new(
                        "Remove Data Source",
                        &format!("Remove {} from the project? Database files are kept.", s.name),
                        "Remove",
                        move |a| {
                            a.panel::<Explorer, _>(Tool::Database, |p, a| {
                                let db = engine(a.notify()).db(a.project.as_deref());
                                p.request = fresh_id();
                                let token = p.request.clone();
                                engine(a.notify()).run(Inbox::Explorer, async move {
                                    let result: ide_core::IdeResult<Tree> = async {
                                        let mut v = db.sources()?;
                                        v.retain(|x| x.id != s.id);
                                        db.save_sources(v).await?;
                                        db.disconnect_source(&s.id).await;
                                        Ok(Tree::Reload)
                                    }
                                    .await;
                                    (token, result.map_err(engine::msg))
                                });
                            });
                        },
                    )))
                }
            }
            400000.. => {
                if let Some(f) = self.folders.get((id - 400000) as usize) {
                    self.status = f
                        .sources
                        .iter()
                        .filter_map(|i| self.sources.iter().find(|s| s.id == *i))
                        .map(|s| s.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            }
            100.. => {
                let depth = self.rows.iter().find(|r| r.0 == id).map_or(0, |r| r.1);
                self.highlight(id);
                let branch = id < 200000;
                if count == 2 || branch && App::tree_chevron_hit(R::new(self.rows_x, 0., 0., 24.), depth, x) {
                    self.toggle(a, id)
                }
            }
            5 => {
                if let Some(s) = current.filter(|_| !self.table.is_empty()) {
                    output::open_table(a, s, self.schema.clone(), self.table.clone())
                }
            }
            1 | 6 | 7 | 20..=99 => {
                let s = if id >= 20 {
                    let Some(s) = vendors::preset(id - 20) else { return };
                    s
                } else if id == 7 {
                    DataSource::default()
                } else if let Some(s) = current {
                    s
                } else {
                    self.click(a, 0, x, y, 1);
                    return;
                };
                let mut dialog = Editor::new(a, s, id);
                if id == 6 {
                    dialog.submit(a, id, self.schema.clone(), self.table.clone());
                }
                a.open_dialog(Box::new(dialog))
            }
            _ => {}
        }
    }
}
enum Reply {
    Message(String),
    Saved,
    Ddl(String),
}
type Answer = (String, Result<Reply, String>);
struct Editor {
    db: Arc<DbManager>,
    s: DataSource,
    mode: u32,
    fields: Vec<TextField>,
    rects: Vec<R>,
    form: form::Form,
    focus: usize,
    status: String,
    token: String,
    done: bool,
    cancel: ide_core::CancellationToken,
}
impl Editor {
    fn new(a: &App, mut s: DataSource, mode: u32) -> Self {
        let mut fields = match mode {
            6 => vec![TextField::default().multiline()],
            7 => vec![TextField::default()],
            _ => vec![
                TextField::new(&s.name),
                TextField::new(&s.host),
                TextField::new(s.port.map(|p| p.to_string()).unwrap_or_default()),
                TextField::new(&s.user),
                TextField::default().password(),
                TextField::new(s.file.as_ref().map_or_else(|| s.database.clone(), |p| p.0.display().to_string())),
            ],
        };
        let mut form = form::Form::init(&s, mode, &mut fields);
        let db = engine(a.notify()).db(a.project.as_deref());
        if fields.len() > 1 {
            form.setup(&mut s, &db, a.project.clone());
        }
        Self {
            form,
            rects: vec![R::default(); fields.len()],
            db,
            s,
            mode,
            fields,

            focus: 0,
            status: String::new(),
            token: String::new(),
            done: false,
            cancel: ide_core::CancellationToken::new(),
        }
    }
    fn submit(&mut self, a: &App, id: u32, schema: String, table: String) {
        if !self.token.is_empty() {
            return;
        }
        let mut s = self.s.clone();
        let mut pw = None;
        let text = self.fields[0].text.clone();
        let mut ssh_pw = None;
        if self.fields.len() > 1 {
            s = match self.form.source(&s, &self.fields) {
                Ok(v) => v,
                Err(e) => {
                    self.status = e;
                    return;
                }
            };
            pw = (s.vendor != "duckdb"
                && !(s.driver == D::Snowflake && s.snowflake().auth == source::DbSnowflakeAuth::Browser)
                && !self.fields[4].text.is_empty())
            .then(|| self.fields[4].text.clone());
            ssh_pw = s
                .ssh
                .as_ref()
                .filter(|v| v.enabled && v.auth != source::DbSshAuth::OpenSsh && !self.fields[24].text.is_empty())
                .map(|_| self.fields[24].text.clone());
        }
        self.status = "Working…".into();
        self.token = fresh_id();
        let token = self.token.clone();
        let db = self.db.clone();
        let root = a.project.clone();
        let mode = self.mode;
        engine(a.notify()).run(Inbox::Dialog, async move {
            let r: ide_core::IdeResult<Reply> = async {
                if mode == 7 {
                    let root = root.ok_or_else(|| ide_core::IdeError::invalid("Open a project first"))?;
                    let mut v = source::load_folders(&root)?;
                    v.push(DbSourceFolder {
                        id: fresh_id(),
                        name: text,
                        parent: None,
                        order: v.len() as i32,
                        sources: vec![],
                    });
                    source::save_folders(&root, &v)?;
                    return Ok(Reply::Saved);
                }
                match id {
                    6 => db.ddl(&s.id, &schema, &table).await.map(Reply::Ddl),
                    19 => db.test_tunnel(&s, ssh_pw).await.map(Reply::Message),
                    8 => db.test(&s, pw, ssh_pw).await.map(Reply::Message),
                    _ => {
                        let mut v = db.sources()?;
                        if let Some(old) = v.iter_mut().find(|x| x.id == s.id) {
                            *old = s.clone()
                        } else {
                            v.push(s.clone())
                        }
                        if s.driver == D::Jdbc && !s.global {
                            db.approve_jdbc_source(&s)?;
                        }
                        db.save_sources(v).await?;
                        if pw.is_some() {
                            db.set_password(&s.id, pw, s.save_password).await?
                        }
                        if ssh_pw.is_some() {
                            db.set_ssh_secret(&s.id, ssh_pw, s.ssh.as_ref().is_some_and(|v| v.save_secret)).await?;
                        }
                        Ok(Reply::Saved)
                    }
                }
            }
            .await;
            (token, r.map_err(engine::msg))
        });
    }
}
impl Drop for Editor {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
impl Dialog for Editor {
    fn source_form(&self) -> bool {
        self.fields.len() > 1
    }
    fn title(&self) -> String {
        match self.mode {
            6 => format!("DDL  ·  {}", self.s.name),
            7 => "New Folder".into(),
            1 => "Data Source Properties".into(),
            _ => "New Data Source".into(),
        }
    }
    fn size(&self) -> (f32, f32) {
        match self.mode {
            6 => (860., 570.),
            7 => (430., 190.),
            _ => (760., 646.),
        }
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn done(&self) -> bool {
        self.done
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let query = self.mode == 6;
        if self.fields.len() > 1 {
            let saved = a.theme;
            if saved.dark {
                a.theme.input_bg = saved.island;
                a.theme.button_bg = saved.island;
                a.theme.border_popup = 0x42454cff;
                a.theme.fg_secondary = 0xb2b5bcff;
                a.theme.tree_selected = 0x253757ff;
            }
            self.draw_form(a, b);
            a.theme = saved;
            return;
        }
        let r = if query {
            R::new(b.x + 16., b.y + 16., b.w - 32., b.h - 76.)
        } else {
            a.ui_label(R::new(b.x + 16., b.y + 16., 108., 28.), "Name");
            R::new(b.x + 126., b.y + 16., b.w - 151., 28.)
        };
        self.rects[0] = r;
        a.ui_field(&mut self.fields[0], r, true, Hit::Dialog(100));
        a.ui_label(R::new(b.x + 16., b.b() - 43., b.w - 216., 28.), &self.status);
        let (label, id) = if query { ("Copy", 20) } else { ("OK", 9) };
        a.ui_button(R::new(b.r() - 186., b.b() - 43., 76., 28.), label, true, self.token.is_empty(), Hit::Dialog(id));
        a.ui_button(R::new(b.r() - 98., b.b() - 43., 82., 28.), if query { "Close" } else { "Cancel" }, false, true, Hit::Dialog(10))
    }
    fn action(&mut self, a: &mut App, id: u32) {
        self.form_action(a, id)
    }
    fn text_cursor(&self, id: u32) -> bool {
        (100..100 + self.fields.len() as u32).contains(&id)
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, c: u32) {
        match id {
            _ if self.fields.len() > 1 && !self.token.is_empty() && id != 10 => return,
            20..=99 | 200.. if self.fields.len() > 1 => self.form_click(a, id, x, y),
            100.. if (id - 100) < self.fields.len() as u32 => {
                self.focus = (id - 100) as usize;
                self.fields[self.focus].click(a, self.rects[self.focus], x, y, false, c)
            }
            10 => {
                self.cancel.cancel();
                self.done = true
            }
            12 => {
                if let Some(p) = super::super::sys::pick(a.hwnd, false) {
                    self.fields[5].set(p.display().to_string())
                }
            }
            20 => {
                super::super::sys::clipboard_set(a.hwnd, &self.fields[0].text);
                self.done = true
            }
            15 => self.s.save_password = !self.s.save_password,
            13 => self.s.read_only = !self.s.read_only,
            8 | 9 | 19 => {
                if self.token.is_empty() {
                    self.submit(a, id, String::new(), String::new())
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, k: u16, m: &Mods) -> bool {
        if self.fields.len() > 1 && k != 27 {
            if !self.token.is_empty() {
                return true;
            }
            if k == 9 {
                self.next_field(m.shift);
                return true;
            }
            if k == 13 && self.form.managing() {
                return true;
            }
            if k == 13 && !self.fields[self.focus].multiline {
                self.submit(a, 9, String::new(), String::new());
                return true;
            }
        }
        if k == 27 {
            self.cancel.cancel();
            self.done = true;
            return true;
        }
        let old = self.fields[self.focus].text.clone();
        let r = self.fields[self.focus].key(k, m, a.hwnd);
        if old != self.fields[self.focus].text {
            self.changed()
        }
        r
    }
    fn char(&mut self, _: &mut App, c: char) -> bool {
        if self.fields.len() > 1 && !self.token.is_empty() {
            return true;
        }
        let r = self.fields[self.focus].char(c);
        if r {
            self.changed()
        }
        r
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, l: f32) {
        if self.fields.len() > 1 {
            self.form.scroll = (self.form.scroll - l * 32.).max(0.);
            return;
        }
        let f = &mut self.fields[0];
        let max = (f.text.lines().count() as f32 * 20. - 100.).max(0.);
        f.scroll_y = (f.scroll_y + l * 20.).clamp(0., max)
    }
    fn poll(&mut self, a: &mut App) {
        for v in engine(a.notify()).take(Inbox::Dialog) {
            if let Ok(v) = v.downcast::<Answer>() {
                let (token, r) = *v;
                if token != self.token {
                    continue;
                }
                self.token.clear();
                match r {
                    Ok(Reply::Saved) => {
                        self.done = true;
                        a.panel::<Explorer, _>(Tool::Database, |p, a| {
                            *p = Explorer::default();
                            p.reload(a);
                        });
                    }
                    Ok(Reply::Message(m)) | Err(m) => self.status = m,
                    Ok(Reply::Ddl(s)) => {
                        self.fields[0].set(s);
                        (self.fields[0].caret, self.fields[0].anchor) = (0, 0);
                        self.status.clear()
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "database/tests.rs"]
mod tests;
