#[allow(dead_code)]
mod dbicons;
#[allow(dead_code)]
mod engine;
mod form;
use super::super::{
    app::{App, Hit, Tool},
    gfx::{R,Align,Font},
    input::Mods,
    menu::{Action, MenuItem},
    panel::{Dialog, Panel},
    ui::{Grid, TextField},
};
use crate::{icons, model::runconfig::fresh_id};
use dbicons as ic;
use engine::{Inbox, engine};
use ide_db::{DataSource, DbDriver as D, DbManager, DbSourceFolder, QueryResult, source};
use std::{any::Any, path::PathBuf, sync::Arc};

pub fn create(tool: Tool) -> Option<Box<dyn Panel>> {
    if tool == Tool::DatabaseOutput {
        return Some(Box::<Output>::default());
    }
    (tool == Tool::Database).then(|| Box::<Explorer>::default() as Box<dyn Panel>)
}
mod vendors;
mod schema;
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
    tables: Vec<String>,
    table: String,
    status: String,
    request: String,
    scroll: usize,
}
enum Tree {
    Reload,
    Schemas(Vec<String>),
    Tables(Vec<String>),
    Disconnected,
}
type Response = (String, Result<Tree, String>);
impl Explorer {
    fn reload(&mut self, a: &App) {
        let db = engine(a.notify()).db(a.project.as_deref());
        self.root = a.project.clone();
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
        }
        self.status = "Working…".into();
        engine(a.notify()).run(Inbox::Explorer, async move {
            let r = match op {
                3 => {
                    db.disconnect_source(&id).await;
                    Ok(Tree::Disconnected)
                }
                11 => db.tables(&id, &schema).await.map(|v| Tree::Tables(v.into_iter().map(|t| t.name).collect())),
                _ => db.schemas(&id).await.map(Tree::Schemas),
            };
            (token, r.map_err(engine::msg))
        });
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
        let mut row = |depth, icon, label: &str, branch, open, sel, id| {
            let y = b.y + 30. + (n as f32 - self.scroll as f32) * 24.;
            n += 1;
            if y >= b.y + 30. && y + 24. <= b.b() - 24. {
                a.ui_tree_row(R::new(b.x, y, b.w, 24.), depth, branch, open, Some(icon), label, "", sel, true, hit(id));
            }
        };

        for group in 0..=self.folders.len() {
            let folder = self.folders.get(group);
            if let Some(f) = folder {
                row(0, ic::FOLDER, &f.name, false, false, false, 400000 + group as u32)
            }
            let depth = usize::from(folder.is_some());
            for (i, s) in self.sources.iter().enumerate() {
                if self.folders.iter().position(|f| f.sources.contains(&s.id)).unwrap_or(self.folders.len()) != group {
                    continue;
                }
                let sel = self.selected == s.id;
                row(depth, ic::vendor(s.driver, &s.vendor), &s.name, true, sel, sel, 100 + i as u32);
                if sel {
                    for (j, sc) in self.schemas.iter().enumerate() {
                        let active = sc == &self.schema;
                        row(depth + 1, ic::SCHEMA, sc, true, active, false, 100000 + j as u32);
                        if active {
                            for (k, t) in self.tables.iter().enumerate() {
                                row(depth + 2, ic::TABLE, t, false, false, t == &self.table, 200000 + k as u32)
                            }
                        }
                    }
                }
            }
        }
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
            if self.selected != s.id {
                self.selected = s.id.clone();
                self.schemas.clear();
                self.table.clear();
                self.request.clear();
            }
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
                    let mut e = Editor::new(a, s, 4);
                    e.console = id == 17;
                    a.open_dialog(Box::new(e))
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
            200000.. => {
                if let Some(t) = self.tables.get((id - 200000) as usize) {
                    self.table = t.clone();
                    if count >= 2 {
                        self.click(a, 5, x, y, 1)
                    }
                }
            }
            100000.. => {
                if let Some(s) = self.schemas.get((id - 100000) as usize) {
                    self.schema = s.clone();
                    self.fetch(a, 11)
                }
            }
            100.. => {
                if let Some(s) = self.sources.get((id - 100) as usize) {
                    if self.selected == s.id {
                        self.selected.clear();
                        self.request.clear();
                        self.table.clear()
                    } else {
                        self.selected = s.id.clone();
                        self.fetch(a, 2)
                    }
                }
            }
            1 | 5..=7 | 20..=99 => {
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
                if id == 5 || id == 6 {
                    let q = |n: &str| ide_db::sql::quote_ident(dialog.s.driver, n);
                    dialog.fields[0].set(format!("SELECT * FROM {}.{}", q(&self.schema), q(&self.table)));
                    if id == 5 {
                        dialog.browse = Some((self.schema.clone(), self.table.clone(), dialog.fields[0].text.clone()));
                    }
                    dialog.submit(a, id, self.schema.clone(), self.table.clone());
                }
                a.open_dialog(Box::new(dialog))
            }
            _ => {}
        }
    }
}
/// Whether `col = 'text'` reliably matches the stored value: false for json, xml, geometric,
/// approximate-numeric and legacy LOB types, where it errors or never matches.
fn comparable(type_name:&str)->bool{
    let t=type_name.to_ascii_lowercase();
    !["json","xml","point","line","lseg","box","path","polygon","circle","geometry","geography",
      "float","real","double","ntext","image","hstore","tsvector","variant","object"]
        .iter().any(|k|t.contains(k))
}
fn insert_row(r:&QueryResult,text:&str)->Option<ide_db::DbRowEdit>{
    let obj=serde_json::from_str::<serde_json::Map<String,serde_json::Value>>(text).ok()?;
    if obj.is_empty(){return None}
    let mut values=vec![];
    for (column,v) in obj{
        if !r.columns.iter().any(|c|c.name==column)||v.is_array()||v.is_object(){return None}
        let value=match v{
            serde_json::Value::Null=>None,
            serde_json::Value::String(s)=>Some(s),
            // Every engine accepts 1/0 for a boolean column; MySQL strict mode rejects 'true'.
            serde_json::Value::Bool(b)=>Some(if b{"1"}else{"0"}.into()),
            serde_json::Value::Number(n)=>{
                // Above 2^53 serde_json may have rounded the literal; ask for a quoted string.
                if n.as_i64().is_none()&&n.as_u64().is_none()&&n.as_f64().is_some_and(|f|f.abs()>9.007e15){return None}
                Some(n.to_string())
            }
            _=>return None,
        };
        values.push(ide_db::CellValue{column,value});
    }
    Some(ide_db::DbRowEdit::Insert{values})
}
fn delete_row(r:&QueryResult,keys:&[String],i:usize)->Option<ide_db::DbRowEdit>{
    let row=r.rows.get(i)?;
    if keys.is_empty()||row.len()!=r.columns.len()||!keys.iter().all(|k|r.columns.iter().position(|c|&c.name==k).is_some_and(|j|row[j].is_some())){return None}
    // Key on the primary key plus the old value of every column `=` can compare, so a row
    // changed meanwhile is not deleted; json, xml, geometry and float columns are skipped.
    let key=r.columns.iter().zip(row).filter(|(c,_)|keys.contains(&c.name)||comparable(&c.type_name))
        .map(|(c,v)|ide_db::CellValue{column:c.name.clone(),value:v.clone()}).collect();
    Some(ide_db::DbRowEdit::Delete{key})
}
fn cell_update(r:&QueryResult,keys:&[String],i:usize,j:usize,value:Option<String>)->Option<ide_db::DbRowEdit>{
    let row=r.rows.get(i)?;
    let name=&r.columns.get(j)?.name;
    if keys.is_empty()||keys.contains(name){return None}
    let mut key=Vec::new();
    for column in keys{
        let pos=r.columns.iter().position(|c|&c.name==column)?;
        key.push(ide_db::CellValue{column:column.clone(),value:Some(row.get(pos)?.clone()?)});
    }
    if comparable(&r.columns[j].type_name){
        key.push(ide_db::CellValue{column:name.clone(),value:row.get(j)?.clone()});
    }
    Some(ide_db::DbRowEdit::Update{key,values:vec![ide_db::CellValue{column:name.clone(),value}]})
}
enum Reply {
    Page(ide_db::TablePage),
    Applied,
    Message(String),
    Saved,
    Result(QueryResult),
    Ddl(String),
}
type Answer = (String, Result<Reply, String>);
struct Editor {
    console: bool,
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
    editing:Option<(usize,usize,TextField)>,
    set_null:bool,
    keys:Vec<String>,
    chart:Option<usize>,
    result: Option<Arc<QueryResult>>,
    browse: Option<(String, String, String)>,
    page_size: u64,
    offset: u64,
    requested: u64,
    grid: Grid,
    cancel: ide_core::CancellationToken,
}
fn number(s:&str)->Option<f64>{s.trim().parse::<f64>().ok().filter(|x|x.is_finite())}
fn tsv(s:&str)->String{
    if s.contains(['\t','\r','\n','"']){format!("\"{}\"",s.replace('"',"\"\""))}else{s.into()}
}
#[test]fn edits_skip_columns_equality_cannot_match(){
    use ide_db::{DbRowEdit,conn::ResultColumn};
    let col=|n:&str,t:&str|ResultColumn{name:n.into(),type_name:t.into()};
    let r=QueryResult{statement:String::new(),columns:vec![col("id","int4"),col("payload","json"),col("f","float"),col("name","text")],
        rows:vec![vec![Some("1".into()),Some("{\"a\":1}".into()),Some("1.1".into()),None]],affected:None,has_more:false,elapsed_ms:0.,execution_ms:0.,truncated:vec![]};
    let keys=vec!["id".to_owned()];
    let Some(DbRowEdit::Delete{key})=delete_row(&r,&keys,0) else{panic!()};
    assert_eq!(key.iter().map(|c|c.column.as_str()).collect::<Vec<_>>(),["id","name"]);
    let Some(DbRowEdit::Update{key,..})=cell_update(&r,&keys,0,1,Some("{}".into())) else{panic!()};
    assert_eq!(key.len(),1);
    let Some(DbRowEdit::Update{key,..})=cell_update(&r,&keys,0,3,Some("x".into())) else{panic!()};
    assert_eq!(key.len(),2);
    let Some(DbRowEdit::Update{values,..})=cell_update(&r,&keys,0,3,None) else{panic!()};
    assert!(values[0].value.is_none());
    let Some(DbRowEdit::Insert{values})=insert_row(&r,r#"{"id":2,"name":true}"#) else{panic!()};
    assert!(values.iter().any(|v|v.column=="name"&&v.value.as_deref()==Some("1")));
    assert!(insert_row(&r,r#"{"id":12345678901234567890123}"#).is_none());
}
#[test]fn chart_and_tsv(){
    assert_eq!(number(" -4.2 "),Some(-4.2));assert!(number("NaN").is_none());
    assert_eq!(tsv("a\t\"x\""),"\"a\t\"\"x\"\"\"");
}
impl Editor {
    fn new(a: &App, mut s: DataSource, mode: u32) -> Self {
        let mut fields = match mode {
            4..=6 => vec![TextField::new("SELECT 1").multiline()],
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
            console: false,
            s,
            mode,
            fields,

            focus: 0,
            status: String::new(),
            token: String::new(),
            done: false,
            editing:None,set_null:false,keys:vec![],chart:None,
            result: None,
            browse: None,
            page_size: 500,
            offset: 0,
            requested: 0,
            grid: Grid::default(),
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
        let cancel = self.cancel.clone();
        let mode = self.mode;
        let change=if id==35{
            self.editing.as_ref().and_then(|(i,j,f)|{
                let r=self.result.as_ref()?;
                if *i==usize::MAX{insert_row(r,&f.text)}
                else if *j==usize::MAX{if f.text=="DELETE"{delete_row(r,&self.keys,*i)}else{None}}
                else if self.set_null{cell_update(r,&self.keys,*i,*j,None)}
                else if f.text.is_empty()&&r.rows.get(*i).and_then(|row|row.get(*j)).is_some_and(|v|v.is_none()){None}// an untouched NULL cell stays NULL instead of becoming ''
                else{cell_update(r,&self.keys,*i,*j,Some(f.text.clone()))}
            })
        }else{None};
        let page = self.browse.clone().filter(|(_, _, sql)| *sql == text && id == 5);
        if self.requested==0 {
            self.page_size = crate::state::get("db.max_rows").and_then(|s|s.parse::<u64>().ok()).unwrap_or(500).clamp(1,10000);
        }
        let page_size = self.page_size;
        let offset = self.requested;
        if id == 5 {
            self.result = None;self.keys.clear();
            if page.is_none() {
                self.browse = None;
            }
        }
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
                    35=>{let edit=change.ok_or_else(||ide_core::IdeError::invalid("Check the JSON column names, DELETE confirmation or primary key"))?;
                        db.apply_edits(&s.id,&schema,&table,&[edit]).await?;
                        Ok(Reply::Applied)
                    }
                    6 => db.ddl(&s.id, &schema, &table).await.map(Reply::Ddl),
                    5 => {
                        if let Some((schema, table, _)) = page {
                            db.table_page(&s.id, &schema, &table, None, &[], offset, page_size, &cancel)
                                .await
                                .map(Reply::Page)
                        } else {
                            db.execute(&s.id, &text, page_size as usize, &cancel).await.map(Reply::Result)
                        }
                    }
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
            4 if self.console => format!("Query Console  ·  {}", self.s.name),
            4..=6 => format!("Query Workspace  ·  {}", self.s.name),
            7 => "New Folder".into(),
            1 => "Data Source Properties".into(),
            _ => "New Data Source".into(),
        }
    }
    fn size(&self) -> (f32, f32) {
        match self.mode {
            4..=6 => (860., 570.),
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
        let query = (4..=6).contains(&self.mode);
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
            R::new(b.x + 16., b.y + 16., b.w - 32., 110.)
        } else {
            a.ui_label(R::new(b.x + 16., b.y + 16., 108., 28.), "Name");
            R::new(b.x + 126., b.y + 16., b.w - 151., 28.)
        };
        self.rects[0] = r;
        if let Some((i,j,field))=&mut self.editing{
            let title=if *i==usize::MAX{"Insert row as JSON object (omit generated columns)".to_owned()}
                else if *j==usize::MAX{format!("Delete row {}? Type DELETE to confirm",*i+1)}
                else{format!("Edit row {}, column {}",*i+1,*j+1)};
            a.ui_label(R::new(r.x,r.y,r.w,24.),&format!("{title}   -   Esc to cancel"));
            let cell=*i!=usize::MAX&&*j!=usize::MAX;
            self.rects[0]=R::new(r.x,r.y+30.,r.w-if cell{220.}else{120.},30.);
            a.ui_field(field,self.rects[0],true,Hit::Dialog(100));
            if cell{a.ui_button(R::new(r.r()-210.,r.y+30.,94.,30.),"Set NULL",false,self.token.is_empty(),Hit::Dialog(38));}
            a.ui_button(R::new(r.r()-110.,r.y+30.,110.,30.),"Apply edit",true,self.token.is_empty(),Hit::Dialog(35));
        }else{a.ui_field(&mut self.fields[0], r, true, Hit::Dialog(100));}
        if let Some(r) = &self.result {
            let view=R::new(b.x+16.,b.y+138.,b.w-32.,b.h-220.);
            for (i,label) in ["Table","Chart","Copy cell","Copy TSV"].iter().enumerate(){
                a.ui_button(R::new(b.x+16.+i as f32*84.,b.b()-43.,80.,28.),label,
                    (i==0&&self.chart.is_none())||(i==1&&self.chart.is_some()),i!=2||self.grid.sel_col.is_some(),Hit::Dialog(31+i as u32));
            }
            if let Some(col)=self.chart.filter(|&j|j<r.columns.len()){
                let values:Vec<_>=r.rows.iter().take(((view.h-30.)/23.).max(0.) as usize)
                    .map(|row|row.get(col).and_then(|x|x.as_deref()).and_then(number)).collect();
                let max=values.iter().flatten().fold(0f64,|acc,x|acc.max(x.abs())).max(f64::MIN_POSITIVE);
                a.ui_label(R::new(view.x,view.y,view.w,26.),&format!("{}   ·   first {} rows on this page",r.columns[col].name,values.len()));
                let zero=view.x+view.w*0.52;
                let scale=view.w*0.29;
                for (i,value) in values.iter().enumerate(){
                    let y=view.y+28.+i as f32*23.;
                    let label=if col==0{(i+1).to_string()}else{r.rows[i].first().cloned().flatten().unwrap_or_default()};
                    a.ui_label(R::new(view.x,y,view.w*0.20,22.),&label);
                    a.gfx.fill(R::new(zero,y,1.,23.),a.theme.border_popup);
                    if let Some(v)=value{
                        let dx=(*v/max) as f32*scale;
                        a.gfx.fill_round(R::new(zero+dx.min(0.),y+4.,dx.abs(),14.),2.,if dx<0.{0xdf785cff}else{a.theme.accent});
                        a.gfx.text(&v.to_string(),R::new(view.x+view.w*0.82,y,view.w*0.18,22.),Font::Ui12,a.theme.fg_strong,Align::Right);
                    }
                }
            }else{
            let h: Vec<_> = r.columns.iter().map(|c| c.name.clone()).collect();
            a.ui_grid(
                R::new(b.x + 16., b.y + 138., b.w - 32., b.h - 220.),
                &mut self.grid,
                &h,
                r.rows.len(),
                &|i, j| r.rows[i][j].clone(),
                Hit::Dialog(14),
            )}
        }
        let paged = self.browse.as_ref().is_some_and(|(_, _, sql)| sql == &self.fields[0].text);
        if paged {
            let idle = self.token.is_empty()&&self.editing.is_none();
            a.ui_button(R::new(b.x+16.,b.b()-78.,76.,26.),"+ Row",false,idle&&!self.s.read_only&&self.result.is_some(),Hit::Dialog(36));
            a.ui_button(R::new(b.x+96.,b.b()-78.,90.,26.),"Delete row",false,idle&&!self.s.read_only&&!self.keys.is_empty()&&self.grid.sel_row.is_some(),Hit::Dialog(37));
            for (i, label) in ["First", "Previous", "Next"].iter().enumerate() {
                let enabled =
                    idle && if i == 2 { self.result.as_ref().is_some_and(|r| r.has_more) } else { self.offset > 0 };
                a.ui_button(
                    R::new(b.r() - 268. + i as f32 * 85., b.b() - 78., 80., 26.),
                    label,
                    false,
                    enabled,
                    Hit::Dialog(16 + i as u32),
                );
            }
        }
        a.ui_label(R::new(b.x + if paged{192.}else{16.}, b.b() - 78., b.w - if paged { 476. } else { 32. }, 30.), &self.status);
        a.ui_button(
            R::new(b.r() - 186., b.b() - 43., 76., 28.),
            if query { "Run" } else { "OK" },
            true,
            self.token.is_empty(),
            Hit::Dialog(if query { 5 } else { 9 }),
        );
        a.ui_button(R::new(b.r() - 98., b.b() - 43., 82., 28.), "Cancel", false, true, Hit::Dialog(10))
    }
    fn action(&mut self, a: &mut App, id: u32) {
        self.form_action(a, id)
    }
    fn text_cursor(&self, id: u32) -> bool {
        (100..100 + self.fields.len() as u32).contains(&id)
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, c: u32) {
        if let Some((_,_,f))=&mut self.editing{
            if !self.token.is_empty(){return}
            match id{
                35|38=>if let Some((s,t,_))=self.browse.clone(){self.set_null=id==38;self.submit(a,35,s,t);self.set_null=false},
                100=>f.click(a,self.rects[0],x,y,false,c),
                10=>self.editing=None,
                _=>{}
            }
            return
        }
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
            36 if self.token.is_empty()=>self.editing=Some((usize::MAX,0,TextField::new("{}"))),
            37 if self.token.is_empty()=>if let Some(i)=self.grid.sel_row{self.editing=Some((i,usize::MAX,TextField::new(String::new())));},
            31=>self.chart=None,
            32=>if let Some(r)=&self.result{
                let valid=|&j:&usize|r.rows.iter().take(100).any(|row|row.get(j).and_then(|v|v.as_deref()).and_then(number).is_some());
                self.chart=self.grid.sel_col.filter(valid).or_else(||(0..r.columns.len()).find(valid));
                if self.chart.is_none(){a.flash("Select a numeric column to chart");}
            },
            33|34=>if let Some(r)=&self.result{
                if id==33{
                    if let (Some(i),Some(j))=(self.grid.sel_row,self.grid.sel_col) && let Some(cell)=r.rows.get(i).and_then(|row|row.get(j)){
                        super::super::sys::clipboard_set(a.hwnd,cell.as_deref().unwrap_or("NULL"));
                    }
                }else{
                    let mut data=r.columns.iter().map(|c|tsv(&c.name)).collect::<Vec<_>>().join("\t");
                    for row in &r.rows{
                        data.push_str("\r\n");
                        for (i,cell) in row.iter().enumerate(){
                            if i>0{data.push('\t');}
                            data.push_str(&tsv(cell.as_deref().unwrap_or("")));
                            if data.len()>8*1024*1024{a.flash("Page exceeds the 8 MB clipboard limit");return}
                        }
                    }
                    super::super::sys::clipboard_set(a.hwnd,&data);
                }
            },
            14 => {
                if let Some(r) = &self.result
                    && let Some((i, j)) = self.grid.cell_at(a, r.rows.len(), x, y)
                {
                    self.grid.sel_row = Some(i);
                    self.grid.sel_col = (j < r.columns.len()).then_some(j);
                    if c>=2 && self.token.is_empty() && self.browse.as_ref().is_some_and(|(_,_,sql)|sql==&self.fields[0].text){
                        if !self.s.read_only && cell_update(r,&self.keys,i,j,Some(String::new())).is_some(){
                            self.editing=Some((i,j,TextField::new(r.rows[i][j].clone().unwrap_or_default())));
                        }else{self.status="Editing requires a writable table, primary key and non-key column".into();}
                    }
                }
            }
            15 => self.s.save_password = !self.s.save_password,
            13 => self.s.read_only = !self.s.read_only,
            16..=18
                if self.token.is_empty()
                    && self.browse.as_ref().is_some_and(|(_, _, sql)| sql == &self.fields[0].text) =>
            {
                self.requested = match id {
                    16 => 0,
                    17 => self.offset.saturating_sub(self.page_size),
                    _ => self.offset + self.page_size,
                };
                self.submit(a, 5, String::new(), String::new())
            }
            5 | 8 | 9 | 19 => {
                if self.token.is_empty() {
                    self.requested = 0;
                    self.submit(a, id, String::new(), String::new())
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, k: u16, m: &Mods) -> bool {
        if let Some((_,_,f))=&mut self.editing{
            if self.token.is_empty(){if k==27{self.editing=None}else{f.key(k,m,a.hwnd);}}
            return true
        }
        if k == 13 && m.ctrl && (4..=6).contains(&self.mode) && self.token.is_empty() {
            self.requested = 0;
            self.submit(a, 5, String::new(), String::new());
            return true;
        }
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
        if let Some((_,_,f))=&mut self.editing{if self.token.is_empty(){f.char(c);}return true}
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
        self.grid.wheel(l, super::super::input::mods().shift)
    }
    fn poll(&mut self, a: &mut App) {
        for v in engine(a.notify()).take(Inbox::Dialog) {
            if let Ok(v) = v.downcast::<Answer>() {
                let (token, r) = *v;
                if token != self.token {
                    continue;
                }
                self.token.clear();
                let r=match r{
                    Ok(Reply::Applied)=>{self.editing=None;self.submit(a,5,String::new(),String::new());continue}
                    Ok(Reply::Page(page))=>{
                        self.keys=page.details.columns.into_iter().filter(|c|c.primary_key).map(|c|c.name).collect();
                        Ok(Reply::Result(page.result))
                    }
                    other=>other,
                };
                match r {
                    Ok(Reply::Applied|Reply::Page(_))=>unreachable!(),
                    Ok(Reply::Saved) => {
                        self.done = true;
                        a.panel::<Explorer, _>(Tool::Database, |p, a| {
                            *p = Explorer::default();
                            p.reload(a);
                        });
                    }
                    Ok(Reply::Result(r)) => {
                        self.status = format!(
                            "{} rows · {:.1} ms{}",
                            r.affected.unwrap_or(r.rows.len() as f64),
                            r.elapsed_ms,
                            if r.has_more { " · truncated" } else { "" }
                        );
                        self.grid = Grid::default();
                        self.offset = self.requested;
                        if self.browse.is_some() {
                            self.status = format!(
                                "Page {}  ·  {} rows  ·  {:.1} ms  ·  Double-click a cell to edit",
                                self.offset / self.page_size + 1,
                                r.rows.len(),
                                r.elapsed_ms
                            );
                        }
                        let data = Arc::new(r);
                        self.chart=None;self.result = Some(data.clone());
                        a.panel::<Output, _>(Tool::DatabaseOutput, |out, _| {
                            out.record(&self.s.name, &self.status, Some(data))
                        });
                    }
                    Err(m) if (4..=6).contains(&self.mode) => {
                        self.status = m;
                        a.panel::<Output, _>(Tool::DatabaseOutput, |out, _| {
                            out.record(&self.s.name, &self.status, None)
                        });
                    }
                    Ok(Reply::Message(m)) | Err(m) => self.status = m,
                    Ok(Reply::Ddl(s)) => {
                        self.fields[0].set(s);
                        self.status.clear()
                    }
                }
            }
        }
    }
}

#[test]
fn sqlite_connection_tree_query_ddl() {
    let dir = std::env::temp_dir().join(fresh_id());
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("test.db");
    std::fs::File::create(&path).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(Box::pin(async {
        let db = DbManager::new(
            dir.clone(),
            dir.join("pw"),
            dir.join("history"),
            Arc::new(ide_ssh::SshManager::new(dir.join("ssh"))),
        );
        let s = DataSource {
            name: "Test".into(),
            id: fresh_id(),
            file: Some(ide_core::IpcPath(path)),
            ..Default::default()
        };
        db.test(&s, None, None).await.unwrap();
        db.save_sources(vec![s.clone()]).await.unwrap();
        let id = &s.id;
        let cancel = ide_core::CancellationToken::new();
        db.execute(id, "CREATE TABLE sample (n INTEGER)", 500, &cancel).await.unwrap();
        assert_eq!(db.sources().unwrap()[0].id, *id);
        let schemas = db.schemas(id).await.unwrap();
        assert!(!schemas.is_empty());
        let schema = &schemas[0];
        assert!(db.tables(id, schema).await.unwrap().iter().any(|t| t.name == "sample"));
        assert!(db.ddl(id, schema, "sample").await.unwrap().contains("sample"));
        assert_eq!(db.execute(id, "SELECT 42", 500, &cancel).await.unwrap().rows[0][0].as_deref(), Some("42"));
        db.execute(id,"WITH RECURSIVE x(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM x WHERE n<503) INSERT INTO sample SELECT n FROM x",500,&cancel).await.unwrap();
        let first=db.table_page(id,schema,"sample",None,&[],0,500,&cancel).await.unwrap().result;
        let last=db.table_page(id,schema,"sample",None,&[],500,500,&cancel).await.unwrap().result;
        assert!(first.has_more);assert_eq!(first.rows.len(),500);
        assert!(!last.has_more);assert_eq!(last.rows.len(),3);
        assert_eq!(last.rows[0][0].as_deref(),Some("501"));
        db.execute(id,"CREATE TABLE cells (id INTEGER PRIMARY KEY, value TEXT)",500,&cancel).await.unwrap();
        db.execute(id,"INSERT INTO cells VALUES (1,'old')",500,&cancel).await.unwrap();
        let page=db.table_page(id,schema,"cells",None,&[],0,500,&cancel).await.unwrap();
        let cancel=ide_core::CancellationToken::new();
        let catalog=schema::load(&db,id,schema,&cancel).await.unwrap();
        let snapshot=schema::snapshot(&catalog);
        assert!(snapshot.contains("TABLE cells")&&snapshot.contains(" PK"));
        let keys=vec!["id".to_owned()];
        assert!(cell_update(&page.result,&keys,0,0,Some("2".into())).is_none());
        let edit=cell_update(&page.result,&keys,0,1,Some("O'Brien".into())).unwrap();
        db.apply_edits(id,schema,"cells",std::slice::from_ref(&edit)).await.unwrap();
        assert!(db.apply_edits(id,schema,"cells",&[edit]).await.is_err());
        let page=db.table_page(id,schema,"cells",None,&[],0,500,&cancel).await.unwrap();
        assert_eq!(page.result.rows[0][1].as_deref(),Some("O'Brien"));
        let insert=insert_row(&page.result,r#"{"id":42,"value":"test"}"#).unwrap();
        assert!(insert_row(&page.result,r#"{"unknown":1}"#).is_none());
        db.apply_edits(id,schema,"cells",&[insert]).await.unwrap();
        let page=db.table_page(id,schema,"cells",None,&[],0,500,&cancel).await.unwrap();
        let idx=page.result.rows.iter().position(|row|row[0].as_deref()==Some("42")).unwrap();
        let del=delete_row(&page.result,&keys,idx).unwrap();
        db.apply_edits(id,schema,"cells",std::slice::from_ref(&del)).await.unwrap();
        assert!(db.apply_edits(id,schema,"cells",&[del]).await.is_err());
        let mut output=Output::default();
        let data=Arc::new(last);
        output.record("test","ok",Some(data.clone()));
        assert_eq!(Arc::strong_count(&data),2);
        for _ in 0..110{output.record("test","failed",None);}
        assert_eq!(output.lines.len(),100);assert_eq!(Arc::strong_count(&data),1);
        db.disconnect_source(id).await;
    }));
    drop(rt);
    let _ = std::fs::remove_dir_all(dir);
}

#[derive(Default)]
struct Output {
    data: Option<Arc<QueryResult>>,
    lines: std::collections::VecDeque<String>,
    grid: Grid,
    tab: usize,
}
impl Output {
    fn record(&mut self, source: &str, summary: &str, data: Option<Arc<QueryResult>>) {
        self.grid = Grid::default();
        self.tab = usize::from(data.is_some());
        self.data = data;
        self.lines
            .push_front(format!("{}   {}", source, summary.lines().next().unwrap_or("")).chars().take(512).collect());
        self.lines.truncate(100);
    }
}
impl Panel for Output {
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
    fn actions(&self, _: &App) -> Vec<(u32, icons::Icon, &'static str)> {
        vec![(1, icons::DELETE, "Clear All")]
    }
    fn action(&mut self, _: &mut App, id: u32) {
        if id == 1 {
            *self = Self::default()
        }
    }
    fn paint(&mut self, a: &mut App, t: Tool, b: R) {
        if self.lines.is_empty() {
            a.ui_empty(b, "No database output", &[]);
            return;
        }
        let mut tabs = vec!["Output".into()];
        if self.data.is_some() {
            tabs.push("Result".into());
        }
        a.ui_tabs(b.x + 8., b.y, &tabs, self.tab, |i| Hit::Panel(t, i as u32));
        let r = R::new(b.x, b.y + 32., b.w, (b.h - 32.).max(0.));
        if self.tab == 1
            && let Some(data) = &self.data
        {
            let headers = data.columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
            if headers.is_empty() {
                a.ui_empty(r, &self.lines[0], &[]);
                return;
            }
            a.ui_grid(r, &mut self.grid, &headers, data.rows.len(), &|i, j| data.rows[i][j].clone(), Hit::Panel(t, 2));
        } else {
            a.ui_grid(
                r,
                &mut self.grid,
                &["Database Output".into()],
                self.lines.len(),
                &|i, _| Some(self.lines[i].clone()),
                Hit::Panel(t, 2),
            );
        }
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, _: u32) {
        if id < 2 {
            self.tab = id as usize;
            self.grid = Grid::default();
            return;
        }
        let n = if self.tab == 0 { self.lines.len() } else { self.data.as_ref().map_or(0, |d| d.rows.len()) };
        if let Some((i, j)) = self.grid.cell_at(a, n, x, y) {
            self.grid.sel_row = Some(i);
            self.grid.sel_col = Some(j);
        }
    }
    fn wheel(&mut self, _: &mut App, _: f32, _: f32, l: f32) {
        self.grid.wheel(l, super::super::input::mods().shift)
    }
}
