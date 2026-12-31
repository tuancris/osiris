mod compare;
mod comparedlg;
mod console;
mod data;
mod dbdialog;
#[allow(dead_code)]
mod dbicons;
mod diagram;
mod diagramlayout;
mod dump;
mod dumpdlg;
mod dumprun;
mod engine;
mod editdlg;
mod explorer;
mod export;
mod exportdlg;
mod form;
pub(in crate::win) mod grid;
mod jbimport;
mod importcsv;
mod importdlg;
mod listdlg;
mod objdlg;
mod objects;
pub(in crate::win) mod output;
mod quickdoc;
mod runscript;
mod sql;
mod sqlbar;
mod sqldialogs;
#[allow(dead_code)]
mod sqltext;
mod suggest;
mod tabledlg;
pub(in crate::win) mod tablesql;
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
use explorer::Explorer;
use ide_db::{DataSource, DbDriver as D, DbManager, DbSourceFolder, DbTableKind, source};
pub use explorer::{paint_carried, search_objects};
pub use output::{closing, drop_file, is_page, page_icon, page_title, page_wheel, paint_page, resizing, tip};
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
    /// What the last successful test said; `status` is an error when it is anything else.
    good: String,
    /// Go to DDL of something other than a table or view.
    object: Option<(ide_db::DbObjectKind, String)>,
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
            good: String::new(),
            object: None,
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
        let object = self.object.clone();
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
                let began = std::time::Instant::now();
                let tested = |m: String| Reply::Message(format!("Succeeded ({})\n{m}", sqltext::duration(began.elapsed().as_secs_f64() * 1000.)));
                match id {
                    6 => match object {
                        Some((kind, name)) => db.object_ddl(&s.id, &schema, kind, &name).await,
                        None => db.ddl(&s.id, &schema, &table).await,
                    }
                    .map(Reply::Ddl),
                    19 => db.test_tunnel(&s, ssh_pw).await.map(tested),
                    8 => db.test(&s, pw, ssh_pw).await.map(tested),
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
                        let id = (self.mode != 7).then(|| self.s.id.clone());
                        a.panel::<Explorer, _>(Tool::Database, |p, a| match id {
                            Some(id) => p.saved(a, &id),
                            None => p.reload(a),
                        });
                    }
                    Ok(Reply::Message(m)) => {
                        self.good = m.clone();
                        self.status = m
                    }
                    Err(m) => self.status = m,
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
