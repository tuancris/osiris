//! The Database tree's context menus, laid out like DataGrip's (New ▸, Copy/Paste ▸, SQL
//! Scripts ▸ …), what they do with several selected nodes, Quick Documentation, and dragging a
//! name into a SQL editor.

use super::*;
use crate::win::chooser::{self, Chooser};
use crate::win::panels::database::{comparedlg, importdlg, jbimport, quickdoc};

pub(super) const COMPARE: u32 = 280;
pub(super) const DIAGRAM_POPUP: u32 = 281;
pub(super) const QUICK_DOC: u32 = 282;
const FOLDER_FOR: u32 = 283;
pub(super) const JUMP: u32 = 284;
pub(super) const JETBRAINS: u32 = 285;
const JETBRAINS_IGNORE: u32 = 286;
pub(super) const IDS: std::ops::RangeInclusive<u32> = 280..=299;

fn m(l: &str, id: u32) -> MenuItem {
    MenuItem::new(l, Action::Panel(T, id))
}
fn copy_paste(items: Vec<MenuItem>) -> MenuItem {
    MenuItem::sub("Copy/Paste", items)
}

impl Explorer {
    /// The selected data sources, when nothing else is selected.
    fn chosen_sources(&self) -> Vec<String> {
        let all = self.selected();
        let ids: Vec<String> = all.iter().filter_map(|i| if let Item::Source(id) = i { Some(id.clone()) } else { None }).collect();
        if ids.len() == all.len() { ids } else { vec![] }
    }
    /// What Drop does with several selected nodes, and its label: databases of one server, or
    /// tables and views of one schema. It never takes only a part of the selection.
    fn batch_drop(&self) -> Option<(DataSource, What, String)> {
        let all = self.selected();
        let first = all.first()?;
        let s = self.bound(first.target()?).filter(|s| !s.read_only)?;
        if let Item::Database { .. } = first {
            let id = split_target(&s.id).0.to_owned();
            let names: Option<Vec<String>> = all
                .iter()
                .map(|i| match i {
                    Item::Database { target, name, current: false } if split_target(target).0 == id => Some(name.clone()),
                    _ => None,
                })
                .collect();
            let names = names.filter(|_| s.driver != D::Snowflake)?;
            let label = format!("Drop {} Databases…", names.len());
            return Some((s, What::DropDatabase(names), label));
        }
        let place = first.at()?;
        let mut objects = Vec::new();
        for i in &all {
            let Item::Table(at, _) = i else { return None };
            let o = i.object().filter(|o| objects::can_drop(s.driver, o.kind))?;
            if (&at.target, &at.schema) != (&place.target, &place.schema) {
                return None;
            }
            objects.push(o);
        }
        let mat = |o: &Object| o.kind == Kind::MatView;
        if objects.iter().any(|o| mat(o) != mat(&objects[0])) {
            return None;
        }
        // A table that a selected view reads cannot be dropped before the view.
        objects.sort_by_key(|o| o.kind != Kind::View);
        let word = if objects.iter().any(|o| o.kind != objects[0].kind) {
            "Objects"
        } else {
            match objects[0].kind {
                Kind::View => "Views",
                Kind::MatView => "Materialized Views",
                _ => "Tables",
            }
        };
        let label = format!("Drop {} {word}…", objects.len());
        Some((s, What::Drop(objects, None), label))
    }
    pub(super) fn drop_selected(&mut self, a: &mut App) {
        if let Some((s, what, _)) = self.batch_drop() {
            objdlg::open(a, s, what)
        }
    }
    pub(super) fn remove_sources(&self, a: &mut App) {
        let ids = self.chosen_sources();
        let names: Vec<&str> = ids.iter().filter_map(|i| self.source(i)).map(|s| s.name.as_str()).collect();
        let (title, text) = match names[..] {
            [] => return,
            [one] => ("Remove Data Source", format!("Remove {one} from the project? Database files are kept.")),
            _ => ("Remove Data Sources", format!("Remove {} from the project? Database files are kept.", names.join(", "))),
        };
        a.open_dialog(Box::new(ConfirmDialog::new(title, &text, "Remove", move |a| {
            a.panel::<Explorer, _>(T, |p, a| {
                let gone = ids.clone();
                p.edit_sources(a, move |v| v.retain(|x| !gone.contains(&x.id)), ids)
            });
        })))
    }
    /// Deactivate: closes the connections of the selected data sources and databases.
    pub(super) fn disconnect(&mut self, a: &App) {
        let mut targets: Vec<String> = self.selected().iter().filter_map(|i| i.target()).map(str::to_owned).collect();
        if targets.is_empty() {
            targets.extend(self.target())
        }
        targets.dedup();
        let e = engine(a.notify());
        for t in targets {
            self.forget(&t);
            let db = e.db(a.project.as_deref());
            e.spawn(async move {
                if split_target(&t).1.is_some() { db.disconnect(&t).await } else { db.disconnect_source(&t).await }
            });
        }
        self.rebuild();
    }
    /// Reads the selected nodes again.
    pub(super) fn refresh_selected(&mut self, a: &App) {
        let keys: Vec<String> = self.tree.sel.iter().filter_map(|&i| self.tree.nodes.get(i)).map(|n| n.key.clone()).collect();
        for k in keys {
            if let Some(i) = self.tree.nodes.iter().position(|n| n.key == k) {
                self.refresh_at(a, i)
            }
        }
        self.rebuild();
    }
    pub(super) fn move_sources(&mut self, a: &mut App, to: Option<String>) {
        let ids = self.chosen_sources();
        self.edit_folders(a, |v| {
            for f in v {
                f.sources.retain(|x| !ids.contains(x));
                if Some(&f.id) == to.as_ref() {
                    f.sources.extend(ids.iter().cloned())
                }
            }
        })
    }

    pub(super) fn schema_act(&mut self, a: &mut App, id: u32) {
        match id {
            COMPARE => {
                let from = self.lead().and_then(|i| Some((self.bound(i.target()?)?, i.at().map(|at| at.schema.clone()).unwrap_or_default())));
                comparedlg::open(a, from.filter(|f| f.0.driver != D::Jdbc));
            }
            DIAGRAM_POPUP => {
                if let Some(want) = self.diagram() {
                    diagram::popup(a, want)
                }
            }
            QUICK_DOC => self.quick_doc(a),
            FOLDER_FOR => {
                let ids = self.chosen_sources();
                a.open_dialog(Box::new(InputDialog::new("New Data Source Folder", "Name:", "", move |a, name| {
                    let name = name.trim().to_owned();
                    a.panel::<Explorer, _>(T, |p, a| {
                        p.edit_folders(a, |v| {
                            v.iter_mut().for_each(|f| f.sources.retain(|x| !ids.contains(x)));
                            let order = v.iter().map(|f| f.order + 1).max().unwrap_or(0);
                            v.push(DbSourceFolder { id: fresh_id(), name, parent: None, order, sources: ids });
                        })
                    });
                })))
            }
            JUMP => self.jump(a),
            JETBRAINS => {
                let Some(root) = a.project.clone() else { return };
                let new = jbimport::found(&root, &self.sources);
                match new.len() {
                    0 => a.notice("No new data sources", "The project already has every data source of .idea/dataSources.xml.", 0, vec![]),
                    n => {
                        self.edit_sources(a, move |v| new.into_iter().for_each(|s| if v.iter().all(|x| x.id != s.id) { v.push(s) }), vec![]);
                        a.flash(if n == 1 { "1 data source imported".to_owned() } else { format!("{n} data sources imported") });
                    }
                }
            }
            JETBRAINS_IGNORE => {
                if let Some(root) = a.project.clone() {
                    jbimport::ignore(&root, &jbimport::found(&root, &self.sources))
                }
            }
            _ => {}
        }
    }
    /// Offers the data sources of the project's `.idea/dataSources.xml` once per opening of it.
    pub(super) fn offer(&self, a: &mut App) {
        let Some(root) = a.project.clone() else { return };
        let new: Vec<String> = jbimport::found(&root, &self.sources).into_iter().filter(|s| !jbimport::ignored(&root, s)).map(|s| s.name).collect();
        if !new.is_empty() {
            let text = format!(".idea/dataSources.xml lists data sources this project doesn't have: {}", new.join(", "));
            a.notice("Project data sources found", text, 0, vec![("Import".into(), Action::Panel(T, JETBRAINS)), ("Ignore".into(), Action::Panel(T, JETBRAINS_IGNORE))]);
        }
    }

    /// One console opens directly; several are listed, with New Query Console.
    fn jump(&self, a: &mut App) {
        let Some(s) = self.target().and_then(|t| self.bound(&t)) else { return self.open_console(a) };
        let files = console::files(&s);
        if files.len() < 2 {
            return console::open(a, &s);
        }
        let mut items: Vec<chooser::Item> = files.iter().map(|f| chooser::Item { icon: Some(ic::CONSOLE), ..chooser::Item::new(f.file_stem().unwrap_or_default().to_string_lossy()) }).collect();
        items.push(chooser::Item { section: Some(String::new()), ..chooser::Item::new("New Query Console") });
        let at = self.place(a);
        Chooser::new("Query Consoles", items, move |a, i| match files.get(i) {
            Some(f) => a.open_file(f),
            None => console::create(a, &s),
        })
        .open_at(a, at);
    }
    /// Under the selected row.
    fn place(&self, a: &App) -> (f32, f32) {
        let row = self.tree.lead.and_then(|i| self.tree.row_of(i)).map(|r| a.hit_rect(hit(ROWS + r as u32)));
        match row.filter(|r| r.h > 0.0) {
            Some(r) => (r.x + 24.0, r.b() + 2.0),
            None => (self.anchor.x, self.anchor.b() + 4.0),
        }
    }

    fn quick_doc(&self, a: &mut App) {
        let Some(item) = self.lead() else { return };
        let Some(s) = item.target().and_then(|t| self.bound(t)) else { return };
        let label = self.tree.lead_node().map(|n| n.label.clone()).unwrap_or_default();
        let detail = self.tree.lead_node().map(|n| n.data.detail.clone()).unwrap_or_default();
        let root = self.source(&s.id).cloned().unwrap_or_default();
        let mut rows = vec![("Data Source", root.name.clone())];
        let database = match item {
            Item::Database { name, .. } => Some(name.clone()),
            _ => split_target(&s.id).1.map(str::to_owned),
        };
        rows.extend(database.map(|d| ("Database", d)));
        let at = item.at().cloned().unwrap_or_default();
        if !at.schema.is_empty() {
            rows.push(("Schema", at.schema.clone()))
        }
        let inside = !matches!(item, Item::Table(..)) && !at.table.is_empty();
        if inside {
            rows.push(("Table", at.table.clone()))
        }
        let t = self.table_details(&at);
        let mut definition = String::new();
        let (mut table, mut object) = (None, None);
        let q = |n: &str| quote_ident(n, s.driver);
        let list = |v: &[String]| v.iter().map(|c| q(c)).collect::<Vec<_>>().join(", ");
        let word = match item {
            Item::Source(id) => {
                rows.extend([("Driver", vendors::label(&root).to_owned()), ("Comment", root.comment.trim().to_owned())]);
                match &root.file {
                    Some(f) if root.driver == D::Sqlite => rows.push(("File", f.0.display().to_string())),
                    _ if root.host.is_empty() => {}
                    _ => rows.push(("Host", format!("{}{}{}", root.host, root.port.map(|p| format!(":{p}")).unwrap_or_default(), if root.database.is_empty() { String::new() } else { format!("/{}", root.database) }))),
                }
                rows.push(("Status", if self.live(id) { "Connected" } else { "Not connected" }.into()));
                "data source".to_owned()
            }
            Item::Database { .. } => "database".into(),
            Item::Schema(_) => {
                if let Some(Some(Ok((tables, o)))) = self.members.get(&(at.target.clone(), at.schema.clone())).map(|l| l.value.as_ref()) {
                    let count = |k| tables.iter().filter(|t| t.kind == k).count();
                    for (k, n) in [("Tables", count(DbTableKind::Table)), ("Views", count(DbTableKind::View) + count(DbTableKind::MaterializedView)), ("Routines", o.routines.len()), ("Sequences", o.sequences.len())] {
                        if n > 0 {
                            rows.push((k, n.to_string()))
                        }
                    }
                }
                "schema".into()
            }
            Item::Table(_, k) => {
                table = Some((at.clone(), *k));
                item.object().map_or("table", |o| o.kind.word()).into()
            }
            Item::Column { name, .. } => {
                if let Some(c) = t.and_then(|t| t.columns.iter().find(|c| c.name == *name)) {
                    definition = format!("{} {}{}{}{}", q(name), c.data_type, if c.nullable { "" } else { " not null" }, c.default.as_ref().map(|d| format!(" default {d}")).unwrap_or_default(), if c.primary_key { " primary key" } else { "" });
                    rows.push(("Comment", c.comment.clone().unwrap_or_default()));
                    for f in t.into_iter().flat_map(|t| &t.foreign_keys).filter(|f| f.columns.contains(name)) {
                        rows.push(("References", format!("{} ({})", f.ref_table, f.ref_columns.join(", "))))
                    }
                }
                "column".into()
            }
            Item::Index(_, name) => {
                if let Some(i) = t.and_then(|t| t.indexes.iter().find(|i| i.name == *name)) {
                    definition = format!("{}index {} ({})", if i.unique { "unique " } else { "" }, q(name), list(&i.columns))
                }
                "index".into()
            }
            Item::Key(_) => {
                let c: Vec<String> = t.into_iter().flat_map(|t| &t.columns).filter(|c| c.primary_key).map(|c| c.name.clone()).collect();
                definition = format!("primary key ({})", list(&c));
                "primary key".into()
            }
            Item::ForeignKey { .. } => {
                definition = detail.clone();
                let i = label.rsplit('#').next().and_then(|n| n.parse::<usize>().ok()).unwrap_or(1) - 1;
                if let Some(f) = t.and_then(|t| t.foreign_keys.get(i)) {
                    definition = format!("foreign key ({}) references {} ({})", list(&f.columns), q(&f.ref_table), list(&f.ref_columns));
                    rows.push(("Name", f.name.clone().unwrap_or_default()));
                }
                "foreign key".into()
            }
            Item::Check(_) => {
                definition = format!("constraint {} check ({detail})", q(&label));
                "check".into()
            }
            Item::Routine { name, .. } | Item::Package(_, name) | Item::Sequence(_, name) | Item::Trigger(_, name) => {
                let key = match item {
                    Item::Routine { .. } => "Signature",
                    Item::Trigger(..) => "Fires",
                    _ => "Type",
                };
                rows.push((key, detail.clone()));
                let kind = item.ddl().and_then(|d| d.1);
                object = kind.map(|(k, _)| (at.clone(), k, name.clone()));
                item.object().map_or("object", |o| o.kind.word()).into()
            }
            Item::Dir(..) | Item::Group(_) | Item::Other(..) | Item::Folder(_) | Item::Message(_) => return,
        };
        let icon = item.icon().or_else(|| Some(ic::vendor(root.driver, &root.vendor)));
        let about = quickdoc::About { icon, title: label, kind: word, driver: s.driver, rows, definition, table, object };
        let at = self.place(a);
        quickdoc::open(a, about, at);
    }

    // -------------------------------------------------------------- menus

    pub(super) fn new_menu(&self, a: &App) -> Vec<MenuItem> {
        let mut v = vendors::menu(&self.sources);
        if a.project.as_ref().is_some_and(|r| !jbimport::found(r, &self.sources).is_empty()) {
            // After Import from Clipboard.
            v.insert(v.len() - 2, m("Import from .idea/dataSources.xml", JETBRAINS));
        }
        v
    }
    fn move_menu(&self, ids: &[String]) -> MenuItem {
        let mut folders: Vec<(usize, &DbSourceFolder)> = self.folders.iter().enumerate().take(600).collect();
        folders.sort_by_key(|(_, f)| (f.order, f.name.to_lowercase()));
        let mut v: Vec<MenuItem> = folders.iter().map(|(i, f)| m(&f.name, TO_FOLDER + *i as u32).icon(ic::FOLDER).checked(ids.iter().all(|i| f.sources.contains(i)))).collect();
        if !v.is_empty() {
            v.push(MenuItem::sep())
        }
        v.push(m("New Folder…", FOLDER_FOR).icon(icons::FOLDER));
        v.push(m("Move to Root", TO_ROOT).enabled(self.folders.iter().any(|f| f.sources.iter().any(|s| ids.contains(s)))));
        MenuItem::sub("Move to Folder", v).icon(icons::FOLDER)
    }

    pub(super) fn menu(&mut self, item: &Item) -> Vec<MenuItem> {
        let sep = MenuItem::sep;
        let several = self.tree.sel.len() > 1;
        let refresh = || m("Refresh", REFRESH).icon(icons::REFRESH).key("Ctrl+F5");
        let sources = self.chosen_sources();
        if sources.len() > 1 {
            let n = sources.len();
            return vec![
                m(&format!("Refresh {n} Data Sources"), REFRESH).icon(icons::REFRESH).key("Ctrl+F5"),
                m(&format!("Deactivate {n} Data Sources"), DISCONNECT).icon(ic::DISCONNECT).enabled(sources.iter().any(|s| self.live(s))),
                sep(),
                self.move_menu(&sources),
                sep(),
                m(&format!("Remove {n} Data Sources…"), REMOVE).key("Delete"),
            ];
        }
        if let Item::Folder(_) = item {
            return vec![refresh(), sep(), m("Rename Folder…", FOLDER_RENAME).icon(icons::EDIT), sep(), m("Delete Folder…", FOLDER_DELETE)];
        }
        let Some(s) = item.target().and_then(|t| self.source(t)).cloned() else { return vec![] };
        let write = !s.read_only;
        let sql = s.driver != D::Jdbc;
        let o = item.object();
        let console = || m("Query Console", CONSOLE).icon(ic::CONSOLE);
        let reference = || m("Copy Reference", COPY_REF).icon(icons::COPY).key("Ctrl+C");
        let doc = || m("Quick Documentation", QUICK_DOC).key("Ctrl+Q");
        let rename = || m("Rename…", RENAME).key("Shift+F6").enabled(!several && write && o.as_ref().is_some_and(|o| objects::can_rename(s.driver, o.kind)));
        let drop = |p: &Self| {
            if several {
                let batch = p.batch_drop();
                return m(batch.as_ref().map_or("Drop…", |b| b.2.as_str()), DROP).key("Delete").enabled(batch.is_some());
            }
            m("Drop…", DROP).key("Delete").enabled(write && o.as_ref().is_some_and(|o| objects::can_drop(s.driver, o.kind)))
        };
        let ddl = || m("Go to DDL", DDL).key("Ctrl+B");
        let jump = || m("Jump to Query Console…", JUMP).icon(ic::CONSOLE);
        let navigation = |mut extra: Vec<MenuItem>| {
            extra.push(jump());
            MenuItem::sub("Navigation", extra)
        };
        let ddls = || vec![m("Generate DDL to Clipboard", DDL_COPY), m("Generate DDL to Query Console", DDL_CONSOLE)];
        let new = |v| MenuItem::sub("New", v).icon(icons::ADD);
        let table = || m("Table", NEW_TABLE).icon(ic::TABLE).enabled(write && sql);
        let column = || m("Column", NEW_COLUMN).icon(ic::COLUMN).enabled(write && tablesql::can_modify(s.driver));
        let modify = |l: &str, on: bool| m(l, MODIFY).key("Ctrl+F6").enabled(on && write && tablesql::can_modify(s.driver));
        let schema = || m("Schema…", NEW_SCHEMA).icon(ic::SCHEMA).enabled(write);
        let schemas = !matches!(s.driver, D::Sqlite | D::Jdbc | D::Oracle);
        let diagrams = || MenuItem::sub("Diagrams", vec![m("Show Diagram", DIAGRAM), m("Show Diagram Popup", DIAGRAM_POPUP)]);
        let compare = || m("Compare Structure…", COMPARE).icon(icons::DIFF);
        match item {
            Item::Source(id) => {
                let vendors = vendors::menu(&self.sources);
                let mut v = vec![console(), sep()];
                let databases = lists_databases(&s) && s.driver != D::Snowflake;
                if databases {
                    v.push(m("Database…", NEW_DATABASE).icon(ic::DATABASE).enabled(write))
                }
                if schemas {
                    v.push(schema())
                }
                if databases || schemas {
                    v.push(sep())
                }
                v.extend(vendors.into_iter().skip(3).take(4));
                let mut v = vec![
                    m("Properties", PROPERTIES).icon(ic::PROPERTIES),
                    sep(),
                    new(v),
                    copy_paste(vec![reference(), m("Duplicate", DUPLICATE)]),
                    self.move_menu(std::slice::from_ref(id)),
                    refresh(),
                    m("Deactivate", DISCONNECT).icon(ic::DISCONNECT).enabled(self.live(id)),
                    sep(),
                    m("Rename…", RENAME).key("Shift+F6"),
                    sep(),
                    doc(),
                    navigation(vec![]),
                    sep(),
                ];
                v.extend(Self::script_items(&s));
                if sql {
                    v.push(compare())
                }
                v.extend([sep(), m("Remove Data Source…", REMOVE).key("Delete")]);
                v
            }
            Item::Database { target, current, .. } => {
                let mut v = vec![console()];
                if schemas {
                    v.extend([sep(), schema()])
                }
                let own = write && !current && s.driver != D::Snowflake;
                let mut v = vec![
                    new(v),
                    copy_paste(vec![reference()]),
                    refresh(),
                    m("Deactivate", DISCONNECT).icon(ic::DISCONNECT).enabled(several || self.schemas.contains_key(target) && !current),
                    sep(),
                    m("Rename…", RENAME).key("Shift+F6").enabled(own && !several),
                    sep(),
                    doc(),
                    navigation(vec![]),
                ];
                v.extend(Self::script_items(&s));
                v.extend([compare(), sep(), if several { drop(self) } else { m("Drop…", DROP).key("Delete").enabled(own) }]);
                v
            }
            Item::Schema(_) => {
                let mut v = vec![new(vec![console(), sep(), table()]), copy_paste(vec![reference()]), refresh(), sep(), rename(), sep(), doc(), navigation(vec![]), sep()];
                v.extend(Self::script_items(&s));
                if sql {
                    v.push(compare())
                }
                v.extend([diagrams(), sep(), drop(self)]);
                v
            }
            Item::Dir(_, dir) => {
                let mut v = vec![new(if *dir == Dir::Tables { vec![console(), sep(), table()] } else { vec![console()] }), refresh(), sep(), navigation(vec![])];
                if matches!(dir, Dir::Tables | Dir::Views | Dir::MatViews) {
                    v.push(diagrams())
                }
                if *dir == Dir::Tables {
                    v.extend([sep(), m("Show Table Sizes", SIZES).checked(sizes_on())])
                }
                v
            }
            Item::Table(..) | Item::Column { .. } => {
                let real = matches!(item, Item::Table(_, DbTableKind::Table));
                let column_node = matches!(item, Item::Column { .. });
                let mut scripts = ddls();
                scripts.push(sep());
                scripts.extend(SCRIPTS.iter().enumerate().map(|(i, s)| m(s.1, SCRIPT + i as u32)));
                let mut v = vec![
                    new(vec![console(), sep(), column().enabled((real || column_node) && write && tablesql::can_modify(s.driver)), table()]),
                    if column_node { modify("Modify Column…", true) } else { modify("Modify Table…", real) },
                    copy_paste(vec![reference()]),
                    m("Edit Data", EDIT_DATA).icon(ic::TABLE).key("F4"),
                    refresh(),
                    sep(),
                    rename(),
                    sep(),
                    doc(),
                    navigation(vec![ddl()]),
                    sep(),
                    MenuItem::sub("SQL Scripts", scripts),
                ];
                if !column_node {
                    v.push(diagrams())
                }
                if real {
                    let mut files = vec![m("Import Data from File…", IMPORT_DATA).icon(ic::IMPORT).enabled(!several && importdlg::supported(&s))];
                    files.extend(Self::dump_items(&s, false));
                    v.push(MenuItem::sub("Import/Export", files));
                    v.push(MenuItem::sub("Object Actions", vec![m("Truncate…", TRUNCATE).enabled(!several && write && sql)]))
                }
                v.extend([sep(), drop(self)]);
                v
            }
            Item::Index(..) => vec![copy_paste(vec![reference()]), refresh(), sep(), rename(), sep(), doc(), navigation(vec![ddl()]), sep(), drop(self)],
            Item::ForeignKey { .. } => vec![refresh(), sep(), doc(), MenuItem::sub("Navigation", vec![m("Go to Referenced Table", REFERENCED), ddl()]), sep(), modify("Modify Table…", true)],
            Item::Routine { .. } | Item::Package(..) | Item::Sequence(..) | Item::Trigger(..) => {
                vec![copy_paste(vec![reference()]), refresh(), sep(), doc(), navigation(vec![ddl()]), MenuItem::sub("SQL Scripts", ddls()), sep(), drop(self)]
            }
            Item::Group(_) => vec![new(vec![column()]), refresh(), sep(), MenuItem::sub("Navigation", vec![ddl()]), modify("Modify Table…", true)],
            Item::Key(_) | Item::Check(_) => vec![refresh(), sep(), doc(), MenuItem::sub("Navigation", vec![ddl()]), modify("Modify Table…", true)],
            Item::Other(..) => vec![refresh()],
            Item::Message(_) | Item::Folder(_) => vec![],
        }
    }

    // ----------------------------------------------------------- dragging

    /// The pointer moves with the button down on a row: past a few pixels its name is dragged.
    pub(super) fn carry(&mut self, x: f32, y: f32) {
        let Some((x0, y0)) = self.press else { return };
        if CARRIED.with(|c| c.borrow().is_none()) && (x - x0).hypot(y - y0) >= 5.0 {
            let Some(item) = self.lead() else { return };
            let text = match item {
                Item::Table(..) | Item::Column { .. } | Item::Routine { .. } | Item::Sequence(..) => {
                    let d = item.target().and_then(|t| self.source(t)).map_or(D::Sqlite, |s| s.driver);
                    item.object().map(|o| quote_ident(&o.name, d))
                }
                _ => None,
            };
            CARRIED.with(|c| *c.borrow_mut() = text);
        }
    }
    /// Released over a SQL editor: the name goes where the pointer is.
    pub(super) fn drop_carried(&mut self, a: &mut App, x: f32, y: f32) {
        self.press = None;
        let Some(text) = CARRIED.with(|c| c.borrow_mut().take()) else { return };
        let sql = a.doc().is_some_and(|d| d.page.is_none() && d.doc.path.as_deref().and_then(|p| p.extension()).is_some_and(|e| e.eq_ignore_ascii_case("sql")));
        if !sql || !a.editor_rect.contains(x, y) {
            return;
        }
        let at = a.pos_at(x, y);
        if let Some(d) = a.doc_mut() {
            let at = at.unwrap_or_else(|| d.doc.rope.len_chars());
            (d.doc.caret, d.doc.anchor) = (at, at);
        }
        sqlbar::paste(a, &text);
        a.focus = crate::win::app::Focus::Editor;
    }
}

thread_local! {
    /// The name being dragged out of the tree.
    static CARRIED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}
/// The dragged name beside the pointer, over everything else.
pub fn paint_carried(a: &mut App) {
    let Some(text) = CARRIED.with(|c| c.borrow().clone()) else { return };
    let t = a.theme;
    let b = R::new(a.mouse.0 + 12.0, a.mouse.1 + 8.0, a.gfx.measure(&text, Font::Ui13) + 20.0, 24.0);
    a.gfx.fill_round(b, 6.0, t.popup);
    a.gfx.stroke_round(b, 6.0, t.border_popup, 1.0);
    a.gfx.text(&text, b, Font::Ui13, t.fg_strong, Align::Center);
}
