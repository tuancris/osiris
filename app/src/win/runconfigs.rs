//! Run/Debug Configurations dialog and running a saved configuration.

use super::app::{App, Hit, Tool};
use super::gfx::{Align, Font, R};
use super::input::{Mods, mods};
use super::menu::{Action, MenuItem};
use super::panel::Dialog;
use super::ui::TextField;
use crate::icons;
use crate::model::dap::Dap;
use crate::model::runconfig::{self, RunConfig};
use crate::model::runtypes::*;
use std::any::Any;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const OK: u32 = 1;
const CANCEL: u32 = 2;
const ADD: u32 = 3;
const REMOVE: u32 = 4;
const COPY: u32 = 5;

const FOLDER: u32 = 9;
const UP: u32 = 10;
const DOWN: u32 = 11;
pub(super) const MOVE: u32 = u32::MAX;
pub(super) const RIGHT: u32 = MOVE - 1;
pub(super) const BOTTOM: u32 = MOVE - 2;
pub(super) const CORNER: u32 = MOVE - 3;
pub(super) const SPLIT: u32 = MOVE - 4;
const NODE: u32 = 1_000_000;

fn neighbor(items: &[RunConfig], i: usize, up: bool) -> Option<usize> {
    let c = items.get(i)?;
    let same = |j: &usize| items[*j].kind == c.kind && items[*j].folder == c.folder;
    if up { (0..i).rev().find(same) } else { (i + 1..items.len()).find(same) }
}
fn resized(mut r: R, id: u32, dx: f32, dy: f32, width: f32, height: f32) -> R {
    if id == MOVE {
        r.x = (r.x + dx).clamp(0., (width - r.w).max(0.));
        r.y = (r.y + dy).clamp(0., (height - r.h).max(0.));
    }
    if matches!(id, RIGHT | CORNER) {
        r.w = (r.w + dx).max(640.).min(width - r.x);
    }
    if matches!(id, BOTTOM | CORNER) {
        r.h = (r.h + dy).max(360.).min(height - r.y);
    }
    r
}
const FIELD: u32 = 100;
const PICK: u32 = 200;
const ROW: u32 = 1000;
const APPLY: u32 = 6;
const RUN: u32 = 7;
const DEBUG: u32 = 8;
pub(super) fn debuggable(c: &RunConfig) -> bool {
    c.values.get("$target").is_none_or(|v| v.is_empty() || v == "local")
        && c.values.get("$adapter").is_none_or(|v| matches!(v.as_str(), "" | "debugpy" | "custom"))
        && ["$stdin", "$output"].iter().all(|k| c.values.get(*k).is_none_or(|v| v.is_empty()))
        && if c.kind.is_empty() {
            true
        } else {
            (c.kind=="program" && c.values.get("program").is_some_and(|v|matches!(v.trim().to_ascii_lowercase().as_str(),"dotnet"|"dotnet.exe")) && c.values.get("arguments").is_some_and(|v|parse_args(v).first().is_some_and(|a|a.to_ascii_lowercase().ends_with(".dll"))))
            || (c.kind=="program" && c.values.get("program").is_some_and(|p|p.to_lowercase().ends_with(".exe") && !p.eq_ignore_ascii_case("dotnet.exe") && std::path::Path::new(p).is_absolute()))
            || (c.kind=="node" && c.values.get("nodeOptions").is_none_or(|v|v.trim().is_empty()) && c.values.get("interpreter").is_none_or(|v|matches!(v.trim(),"node"|"node.exe"|"")) && c.values.get("file").is_some_and(|p|matches!(p.rsplit('.').next(),Some("js"|"ts"|"cjs"|"mjs"|"mts"|"cts"))))
            || (c.kind=="go" && c.values.get("target").is_some_and(|v|v.ends_with(".go")) && c.values.get("toolArgs").is_none_or(|v|v.trim().is_empty()) && c.values.get("runAfterBuild").is_some_and(|v|v=="true"))
            || c.kind == "python" && c.values.get("runnerArgs").is_none_or(|v| v.trim().is_empty())
            || (crate::model::runtypes::debug_only(&c.kind) && c.kind != "unity-editor")
            || matches!(c.kind.as_str(), "application" | "spring-boot")
        }
}
fn icon(t: &RunType) -> icons::Icon {
    icons::run_type(t.icon)
}
struct Input {
    key: &'static str,
    label: &'static str,
    control: Control,
    browse: Option<Browse>,
    field: TextField,
    r: R,
}
const OPTIONS: [(&str, &str); 4] = [
    ("$stdin", "Redirect input from"),
    ("$envFiles", "Paths to .env files"),
    ("$output", "Save console output to file"),
    ("$hide", "Do not open Run tool window"),
];
pub struct RunConfigsDialog {
    parent: Option<Box<RunConfigsDialog>>,
    configs: Vec<RunConfig>,
    sel: usize,
    fields: Vec<Input>,
    focus: usize,
    done: bool,
    choices: Vec<String>,
    offset: usize,
    left: usize,
    divider: f32,
    frame: R,
    placed: R,
    selecting: bool,
    gesture: Option<(u32, f32, f32, R)>,
    ratio: f32,
    split_changed: bool,
    nodes: Vec<(String, String)>,
    closed: std::collections::HashSet<(String, String)>,
    folder: Option<(String, String)>,
    baseline: Vec<RunConfig>,
    checked: Vec<RunConfig>,
    previews: Vec<Result<String, String>>,
    reveal: bool,
    row_count: usize,
    picker: Option<super::typepicker::TypePicker>,
}
impl Drop for RunConfigsDialog {
    fn drop(&mut self) {
        if self.split_changed {
            crate::state::set("run.dialog.split", &self.ratio.to_string());
        }
    }
}
pub(super) fn config_icon(c:&RunConfig)->icons::Icon {by_id(&c.kind).map(icon).unwrap_or(icons::RUN)}
impl RunConfigsDialog {
    pub(super) fn select_key(&mut self,key:&str){
        if let Some(i)=self.configs.iter().position(|c|super::runchooser::key_of(c)==key){
            self.sel=i;
            self.load_fields();
        }
    }
    // Repainting during a drag should never probe the filesystem for interpreters.
    fn validate(&mut self, project: &std::path::Path) {
        if self.parent.is_some() {
            self.previews.clear();
            return;
        }
        if self.checked == self.configs {
            return;
        }
        self.previews = self
            .configs
            .iter()
            .enumerate()
            .map(|(i, c)| {
                if c.name.trim().is_empty() || self.configs[..i].iter().any(|o| o.name.trim() == c.name.trim()) {
                    return Err("Enter a unique configuration name".into());
                }
                if c.kind == "compound" {
                    return runconfig::plan(&self.configs, i, project).map(|_| String::new());
                }
                if let Some(e) = crate::model::runtypes::validate(&c.kind, &c.values) {
                    return Err(e);
                }
                if crate::model::runtypes::debug_only(&c.kind) {
                    return c.check_required().map(|_| String::new());
                }
                if self.checked.get(i) == Some(c)
                    && let Some(Ok(line)) = self.previews.get(i)
                {
                    return Ok(line.clone());
                }
                let (exe, mut args, _, _) = c.resolve(project)?;
                args.insert(0, exe.to_string_lossy().into_owned());
                Ok(format_args(&args))
            })
            .collect();
        self.checked.clone_from(&self.configs);
    }

    pub fn new(app: &App) -> Self {
        let mut configs = runconfig::load(app.project.as_deref());
        for c in &mut configs {
            if c.id.is_empty() {
                c.id = runconfig::fresh_id()
            }
            c.upgrade()
        }
        let mut d = Self {
            parent: None,
            baseline: vec![],
            checked: vec![],
            previews: vec![],
            frame: R::default(),
            placed: R::default(),
            selecting: false,
            gesture: None,
            split_changed: false,
            ratio: crate::state::get("run.dialog.split")
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|r| (0.0..=0.45).contains(r))
                .unwrap_or(0.30),
            nodes: vec![],
            closed: Default::default(),
            folder: None,
            reveal: true,
            row_count: 0,
            picker: None,
            configs,
            sel: 0,
            fields: vec![],
            focus: 0,
            done: false,
            choices: vec![],
            offset: 0,
            left: 0,
            divider: 0.,
        };
        d.load_fields();
        d.store();
        d.baseline = d.configs.clone();
        d
    }
    pub(super) fn text_menu(&mut self,app:&mut App,id:u32,x:f32,y:f32) {
        if self.picker.is_some() || !self.text_cursor(id) {return;}
        self.focus=(id-FIELD) as usize;
        let f=&mut self.fields[self.focus];
        if f.field.anchor==f.field.caret { f.field.anchor=0; f.field.caret=f.field.text.len(); }
        let items=["Cut","Copy","Paste","Select All"].iter().enumerate().map(|(i,label)|
            MenuItem::new(*label,Action::Dialog(480+i as u32)).key(["Ctrl+X","Ctrl+C","Ctrl+V","Ctrl+A"][i])).collect();
        app.open_menu(items,x,y);
    }
    fn open_folder(&mut self, kind: String, name: String) {
        self.sel = self.configs.iter().position(|c| c.kind == kind && c.folder == name).unwrap_or(self.sel);
        self.load_fields();
        self.fields.truncate(1);
        self.fields[0].field.set(name.clone());
        self.folder = Some((kind, name));
    }
    fn load_fields(&mut self) {
        self.selecting = false;
        self.folder = None;
        self.reveal = true;
        self.fields.clear();
        self.focus = self.parent.is_some() as usize;
        self.offset = 0;
        let Some(c) = self.configs.get(self.sel) else { return };
        let Some(t) = by_id(&c.kind) else { return };
        let mut push = |key, label, control, browse, value: String, ph: &str| {
            let mut field = TextField::default();
            field.set(value);
            field.placeholder = ph.into();
            self.fields.push(Input { key, label, control, browse, field, r: R::default() });
        };
        push("$name", "Name", Control::Text, None, c.name.clone(), "");
        if c.kind == "compound" {
            return;
        }
        let attach_only = crate::model::runtypes::debug_only(&c.kind);
        let value = |k: &str| c.values.get(k).cloned().unwrap_or_default();
        if !attach_only { push(
            "$target",
            "Run on",
            Control::Select(&[
                ("", "Local machine"),
                ("docker", "Docker"),
                ("compose", "Docker Compose"),
                ("wsl", "WSL"),
            ]),
            None,
            value("$target"),
            "",
        ); }
        let target = value("$target");
        if !target.is_empty() {
            push(
                "$destination",
                match target.as_str() {
                    "docker" => "Image",
                    "compose" => "Service",
                    _ => "Distribution",
                },
                Control::Text,
                None,
                value("$destination"),
                "",
            );
        } else if c.kind == "python" {
            push(
                "$adapter",
                "Debug adapter",
                Control::Select(&[
                    ("", "Auto"),
                    ("debugpy", "debugpy (Python)"),
                    ("custom", "Custom debugpy interpreter"),
                    ("none", "None"),
                ]),
                None,
                value("$adapter"),
                "",
            );
            if value("$adapter") == "custom" {
                push(
                    "$adapterExe",
                    "Adapter interpreter",
                    Control::Text,
                    Some(Browse::File),
                    value("$adapterExe"),
                    "python.exe",
                );
            }
            if value("$adapter") != "none" {
                push("$library", "Debug library code", Control::Checkbox, None, value("$library"), "");
            }
        }
        for f in &t.fields {
            if (f.visible)(&c.values) {
                let v = if f.control == Control::Interpreter {
                    interpreter_choice(&c.values)
                } else {
                    c.values.get(f.key).cloned().unwrap_or_default()
                };
                push(f.key, f.label, f.control, f.browse, v, f.placeholder);
            }
        }
        if !t.owns_cwd {
            push("$cwd", "Working directory", Control::Text, Some(Browse::Dir), c.cwd.clone(), "Project directory")
        }
        for (key, label) in &OPTIONS[..3] {
            if c.values.contains_key(*key) || (c.kind=="python" && *key=="$envFiles") {
                push(key, label, Control::Text, Some(Browse::File), value(key), "");
            }
        }
        if !attach_only {
            push("$env", "Environment variables", Control::Text, None, c.env.clone(), "KEY=value; OTHER=value");
        }
        if c.kind=="python" {
            let order=["$name","interpreter","command","mode","script","module","args","$cwd","$env","$envFiles","runnerArgs","$target","$destination","$adapter","$adapterExe","$library"];
            self.fields.sort_by_key(|f|order.iter().position(|k|*k==f.key).unwrap_or(order.len()));
            for f in &mut self.fields {
                match f.key {
                    "args"=> f.field.placeholder="Script parameters".into(),
                    "script"=> f.field.placeholder="Script path".into(),
                    "module"=> f.field.placeholder="Module name".into(),
                    "command"=> f.browse=Some(Browse::File),
                    _=>{}
                }
            }
        }
    }
    fn store(&mut self) {
        if let Some((kind, name)) = &mut self.folder {
            let next = self.fields[0].field.text.trim();
            if !next.is_empty() && next != name && !self.configs.iter().any(|c| c.kind == *kind && c.folder == next) {
                for c in &mut self.configs {
                    if c.kind == *kind && c.folder == *name {
                        c.folder = next.into();
                    }
                }
                *name = next.into();
            }
            return;
        }
        if let Some(c) = self.configs.get_mut(self.sel) {
            for f in &self.fields {
                let v = f.field.text.clone();
                match f.key {
                    "$name" => c.name = v,
                    "$cwd" => c.cwd = v,
                    "$env" => c.env = v,
                    _ if matches!(f.control, Control::Interpreter | Control::Output(_)) => {}
                    k if v.is_empty() && !c.values.contains_key(k) => {}
                    k => {
                        c.values.insert(k.into(), v);
                    }
                }
            }
        }
    }
    fn append(&mut self, mut c: RunConfig) {
        self.store();
        if let Some((k, n)) = &self.folder {
            if c.kind == *k {
                c.folder = n.clone();
            }
        }
        c.id = runconfig::fresh_id();
        let base = c.name.clone();
        let mut n = 1;
        while self.configs.iter().any(|x| x.name == c.name) {
            c.name = format!("{base} ({n})");
            n += 1
        }
        self.sel = self.configs.len();
        self.configs.push(c);
        self.left = self.sel.saturating_sub(5);
        self.load_fields()
    }
    fn save(&mut self, app: &mut App, id: u32) {
        self.store();
        if self.folder.as_ref().is_some_and(|(_, name)| self.fields[0].field.text.trim() != name) {
            return;
        }
        let Some(p) = app.project.clone() else {
            app.flash("Open a project first");
            return;
        };
        if self.parent.is_some() {
            if let Err(e) = runconfig::write(&p, &self.configs, "runTemplates.json") {
                app.flash(e.to_string());
                return;
            }
            self.baseline = self.configs.clone();
            if id != APPLY {
                *self = *self.parent.take().unwrap();
            }
            return;
        }
        for (i, c) in self.configs.iter().enumerate() {
            if c.name.trim().is_empty() || self.configs[..i].iter().any(|x| x.name.trim() == c.name.trim()) {
                app.flash("Enter a unique configuration name");
                return;
            }
            if let Err(e) = runconfig::plan(&self.configs, i, &p) {
                app.flash(format!("{}: {e}", c.name));
                return;
            }
        }
        if let Err(e) = runconfig::save(&p, &self.configs) {
            app.notice("Cannot save run configurations", e.to_string(), 2, vec![]);
            return;
        }
        self.baseline = self.configs.clone();
        self.done = id != APPLY;
        if self.folder.is_none() && let Some(c)=self.configs.get(self.sel){
            super::runchooser::select_config(&p,&super::runchooser::key_of(c));
        }
        if matches!(id, RUN | DEBUG) {
            app.run_config(self.sel, id == DEBUG)
        }
    }
}
impl RunConfigsDialog {
    /// A new configuration of type `t` (from the project's template when one is saved).
    fn add_type(&mut self, app: &mut App, t: &RunType) {
        if let Some(mut template) =
            runconfig::read(app.project.as_deref(), "runTemplates.json").into_iter().find(|c| c.kind == t.id)
        {
            template.name = "Unnamed".into();
            self.append(template);
            return;
        }
        let mut values = (t.defaults)();
        if t.id == "python" {
            if let Some(p) =
                app.doc().and_then(|d| d.doc.path.as_ref()).filter(|p| p.extension().is_some_and(|e| e == "py"))
            {
                values.insert("script".into(), p.to_string_lossy().into_owned());
            }
        }
        self.append(RunConfig { name: "Unnamed".into(), kind: t.id.into(), env: if t.id=="python" {"PYTHONUNBUFFERED=1".into()} else {String::new()}, values, ..Default::default() })
    }
}
impl Dialog for RunConfigsDialog {
    fn dismiss_child(&mut self) -> bool {
        if self.picker.take().is_some() { return true; }
        if let Some(parent) = self.parent.take() {
            *self = *parent;
            return true;
        }
        false
    }
    fn title(&self) -> String {
        if self.parent.is_some() { "Edit Configuration Templates".into() } else { "Run/Debug Configurations".into() }
    }
    fn size(&self) -> (f32, f32) {
        if self.placed.w > 0. { (self.placed.w, self.placed.h) } else { (980., 724.) }
    }
    fn floating(&self) -> Option<R> {
        Some(self.placed)
    }
    fn drag(&mut self, app: &mut App, x: f32, y: f32) {
        if self.selecting {
            if let Some(f)=self.fields.get_mut(self.focus) { f.field.click(app,f.r,x,y,true,1); }
            return;
        }
        if let Some((id, x0, y0, r)) = self.gesture {
            if id == SPLIT {
                self.split_changed = true;
                self.ratio = ((x - r.x) / r.w).clamp(160f32.min(r.w * 0.45) / r.w, 0.45);
            } else {
                self.placed = resized(r, id, x - x0, y - y0, app.width, app.height);
            }
        }
    }
    fn paint(&mut self, app: &mut App, body: R) {
        self.store();
        let t = app.theme;
        self.frame = R::new(body.x, body.y - 34., body.w, body.h + 34.);
        let has = !self.configs.is_empty();
        let selected = has && self.folder.is_none();
        let list = R::new(body.x, body.y + 28., (body.w * self.ratio).max(160.).min(body.w * 0.45), body.h - 111.);
        let templates = self.parent.is_some();
        if !templates {
            let link = R::new(list.x + 8., list.b() + 2., list.w - 12., 26.);
            app.gfx.text("Edit configuration templates…", link, Font::Ui12, 0x589df6ff, Align::Left);
            app.hit(link, Hit::Dialog(12));
        }
        for (i, (ic, id, enabled)) in [
            (icons::ADD, ADD, true),
            (icons::REMOVE, REMOVE, has),
            (icons::COPY, COPY, selected),
            (icons::FOLDER, FOLDER, selected),
            (icons::CHEVRON_UP, UP, selected && neighbor(&self.configs, self.sel, true).is_some()),
            (icons::CHEVRON_DOWN, DOWN, selected && neighbor(&self.configs, self.sel, false).is_some()),
        ]
        .into_iter()
        .enumerate()
        {
            app.ui_icon_button(list.x + 4. + i as f32 * 24., body.y + 2., ic, Hit::Dialog(id), enabled && !templates);
        }
        app.gfx.fill(R::new(list.x, list.y - 1., list.w, 1.), t.border);
        app.gfx.fill(R::new(list.r(), body.y, 1., list.h + 28.), t.border);
        self.nodes.clear();
        let mut rows = vec![];
        let mut kinds = vec![];
        for c in &self.configs {
            if !kinds.contains(&c.kind) {
                kinds.push(c.kind.clone());
            }
        }
        for kind in kinds {
            let Some(ty) = by_id(&kind) else { continue };
            if templates {
                let i = rows.len();
                rows.push((0, false, false, icon(ty), ty.label.to_string(), i == self.sel, ROW + i as u32));
                continue;
            }
            let key = (kind.clone(), String::new());
            let current = self.configs.get(self.sel).filter(|c| c.kind == kind);
            if self.reveal && current.is_some() {
                self.closed.remove(&key);
            }
            let open = !self.closed.contains(&key);
            rows.push((0, true, open, icon(ty), ty.label.to_string(), false, NODE + self.nodes.len() as u32));
            self.nodes.push(key);
            if !open {
                continue;
            }
            let mut folders = vec![];
            for c in &self.configs {
                if c.kind == kind && !c.folder.is_empty() && !folders.contains(&c.folder) {
                    folders.push(c.folder.clone());
                }
            }
            folders.push(String::new());
            for folder in folders {
                if !folder.is_empty() {
                    let key = (kind.clone(), folder.clone());
                    if self.reveal && current.is_some_and(|c| c.folder == folder) {
                        self.closed.remove(&key);
                    }
                    let open = !self.closed.contains(&key);
                    rows.push((
                        1,
                        true,
                        open,
                        icons::FOLDER,
                        folder.clone(),
                        self.folder.as_ref() == Some(&key),
                        NODE + self.nodes.len() as u32,
                    ));
                    self.nodes.push(key);
                    if !open {
                        continue;
                    }
                }
                for (i, c) in self.configs.iter().enumerate().filter(|(_, c)| c.kind == kind && c.folder == folder) {
                    rows.push((
                        if folder.is_empty() { 1 } else { 2 },
                        false,
                        false,
                        icon(ty),
                        c.name.clone(),
                        selected && i == self.sel,
                        ROW + i as u32,
                    ));
                }
            }
        }
        let visible = ((list.h - 4.) / 24.).max(1.) as usize;
        self.row_count = rows.len();
        if self.reveal {
            if let Some(i) = rows.iter().position(|r| r.5) {
                self.left = self.left.clamp((i + 1).saturating_sub(visible), i);
            }
            self.reveal = false;
        }
        self.left = self.left.min(rows.len().saturating_sub(visible));
        for (j, (depth, branch, open, ic, name, sel, id)) in rows.into_iter().skip(self.left).take(visible).enumerate()
        {
            app.ui_tree_row(
                R::new(list.x, list.y + 4. + 24. * j as f32, list.w, 24.),
                depth,
                branch,
                open,
                Some(ic),
                &name,
                "",
                sel,
                true,
                Hit::Dialog(id),
            );
        }
        self.divider = list.r();
        let x = list.r() + 16.;
        let w = body.r() - 16. - x;
        app.hit(R::new(list.r() - 3., body.y, 7., body.h - 52.), Hit::Dialog(SPLIT));
        if !has {
            app.ui_empty(
                R::new(x, body.y, w, body.h - 60.),
                "No run configurations added.",
                &[("Add new run configuration\u{2026}", Hit::Dialog(ADD))],
            );
        }
        if has {
            app.gfx.fill(R::new(x, body.y + 48., w, 1.), t.border);
            if selected && let Some(ty) = by_id(&self.configs[self.sel].kind).filter(|t| t.id != "compound") {
                let opt = R::new(x + w - 142., body.y + 55., 142., 24.);
                app.gfx.text("Modify options  ▾", opt, Font::Ui13Bold, 0x589df6ff, Align::Left);
                app.hit(opt, Hit::Dialog(13));
                app.gfx.text(
                    if ty.id=="python" {"Run"} else {ty.label},
                    R::new(x, body.y + 56., w - 146., 24.),
                    Font::Ui13Bold,
                    t.fg_strong,
                    Align::Left,
                );
            }
        }
        let python=selected && self.configs[self.sel].kind=="python";
        let mode=self.fields.iter().position(|f|f.key=="mode").filter(|_|python);
        let cap = ((body.h - 140.) / 36.).max(1.) as usize + 1;
        if let Some(group) = self.configs.get(self.sel).filter(|c| selected && c.kind == "compound") {
            app.ui_label(R::new(x, body.y + 50., w, 28.), "Configurations to launch");
            let rows = cap.saturating_sub(2);
            self.offset = self.offset.min(self.configs.len().saturating_sub(1 + rows));
            if self.configs.len() == 1 {
                app.ui_label(R::new(x, body.y + 80., w, 28.), "Add another configuration with + first.");
            }
            for (row, (i, c)) in
                self.configs.iter().enumerate().filter(|(i, _)| *i != self.sel).skip(self.offset).take(rows).enumerate()
            {
                let order = group.compound.iter().position(|id| *id == c.id);
                let label = order.map_or_else(|| c.name.clone(), |n| format!("{}. {}", n + 1, c.name));
                app.ui_checkbox(
                    x,
                    body.y + 80. + row as f32 * 37.,
                    &label,
                    order.is_some(),
                    Hit::Dialog(100000 + i as u32),
                );
            }
        } else {
            self.offset = self.offset.min(self.fields.len().saturating_sub(cap+usize::from(mode.is_some())));
        }
        for (i, f) in self.fields.iter_mut().enumerate() {
            let row=i-usize::from(mode.is_some_and(|m|i>m));
            if i!=0 && (row<=self.offset || row>=self.offset+cap) {continue;}
            if templates && i == 0 {
                app.ui_label(R::new(x, body.y + 11., w, 28.), &self.configs[self.sel].name);
                continue;
            }
            let y = body.y + if i == 0 { 11. } else { 84. + (row - self.offset - 1) as f32 * 36. };
            let compact=python && matches!(f.key,"interpreter"|"mode"|"script"|"module"|"args");
            let lw = if compact {if matches!(f.key,"script"|"module"){120.}else{0.}} else if python && i==0 {68.} else {148f32.min(w*0.42)};
            let id = Hit::Dialog(FIELD + i as u32);
            let r = R::new(x + lw, y, if python && f.key=="mode" {112.} else {w - lw} - if f.browse.is_some() { 36. } else { 0. }, 28.);
            f.r = r;
            if !compact && f.control != Control::Checkbox {
                app.ui_label(R::new(x, y, lw - 6., 28.), f.label);
            }
            let v = f.field.text.as_str();
            match f.control {
                Control::Checkbox => {
                    app.ui_checkbox(r.x, y + 2., f.label, v == "true", id);
                }
                Control::Interpreter | Control::Select(_) => {
                    let label = match f.control {
                        Control::Select(opts) => opts.iter().find(|o| o.0 == v).map_or(v, |o| o.1),
                        _ => match v {
                            "" => "Project default",
                            "custom" => "Custom command",
                            _ => v,
                        },
                    };
                    let label=if python && f.key=="mode" { if v=="module" {"module"} else {"script"} }
                        else if python && f.key=="interpreter" && v.is_empty() {"Python - Project interpreter"} else {label};
                    app.ui_combo(r, label, id);
                }
                Control::Output(tag) => {
                    let text = crate::model::runtypes::output(tag, &self.configs[self.sel].values);
                    app.gfx.fill_round(r, 4., t.island);
                    app.gfx.stroke_round(r, 4., t.border, 1.);
                    app.gfx.clip(r.inset(8., 0.));
                    app.gfx.text(&text, r.inset(8., 0.), Font::Code12, t.fg_secondary, Align::Left);
                    app.gfx.unclip();
                }
                _ => {
                    app.ui_field(&mut f.field, r, self.focus == i, id);
                }
            }
            if f.browse.is_some() {
                app.ui_icon_button(r.r() + 8., y + 2., icons::FOLDER, Hit::Dialog(PICK + i as u32), true);
            }
        }
        let mut error = None;
        if let Some((_, name)) = &self.folder {
            if self.fields[0].field.text.trim() != name {
                error = Some("Enter a unique folder name".to_owned());
            }
        }
        if let Some(p) = app.project.as_deref() {
            self.validate(p);
            if error.is_none() {
                error = self
                    .previews
                    .iter()
                    .enumerate()
                    .find_map(|(i, r)| r.as_ref().err().map(|e| format!("{}: {e}", self.configs[i].name)));
            }
            if selected
                && let Some(Ok(cmd)) = self.previews.get(self.sel)
                && !cmd.is_empty()
            {
                let top = body.y + 100. + self.fields.len().saturating_sub(1 + self.offset + usize::from(mode.is_some())) as f32 * 36.;
                if top + 58. <= body.b() - 52. {
                    let width = w - 20.;
                    let wrap = app.gfx.measure(cmd, Font::Code12) > width && top + 72. <= body.b() - 52.;
                    app.gfx.fill_round(R::new(x, top, w, if wrap { 72. } else { 58. }), 4., t.elev);
                    app.gfx.text(
                        "Command line",
                        R::new(x + 10., top + 5., width, 18.),
                        Font::Ui12,
                        t.fg_muted,
                        Align::Left,
                    );
                    let mut rest = cmd.as_str();
                    for row in 0..if wrap { 2 } else { 1 } {
                        let split = if wrap && row == 0 {
                            let n = (width / app.gfx.measure("M", Font::Code12)).max(1.) as usize;
                            rest.char_indices().nth(n).map_or(rest.len(), |(i, _)| i)
                        } else {
                            rest.len()
                        };
                        app.gfx.text(
                            &rest[..split],
                            R::new(x + 10., top + 25. + row as f32 * 17., width, 18.),
                            Font::Code12,
                            t.fg,
                            Align::Left,
                        );
                        rest = &rest[split..];
                    }
                }
            }
        }
        let valid = error.is_none();
        let y = body.b() - 40.;
        if let Some(msg) = error {
            app.gfx.text(
                &msg,
                R::new(body.x + 204., y, (body.w - 480.).max(0.), 28.),
                Font::Ui12,
                0xe57878ff,
                Align::Left,
            );
        }
        for (id, label, bx, bw, enabled) in [
            (RUN, "     Run", body.x + 16., 76., selected && valid && !self.configs.get(self.sel).is_some_and(|c| crate::model::runtypes::debug_only(&c.kind))),
            (
                DEBUG,
                "     Debug",
                body.x + 100.,
                92.,
                selected && valid && self.configs.get(self.sel).is_some_and(debuggable),
            ),
            (OK, "OK", body.r() - 260., 72., valid),
            (CANCEL, "Cancel", body.r() - 176., 76., true),
            (APPLY, "Apply", body.r() - 88., 72., valid && self.configs != self.baseline),
        ] {
            if templates && matches!(id, RUN | DEBUG) {
                continue;
            }
            let rect = R::new(bx, y, bw, 28.);
            app.ui_button(rect, label, id == OK, enabled, Hit::Dialog(id));
            if id == RUN || id == DEBUG {
                app.gfx.icon(if id == RUN { icons::RUN } else { icons::DEBUG }, t.dark, bx + 12., y + 6., 16.);
                if !enabled {
                    app.gfx.fill(rect.inset(2., 2.), (t.island & 0xffffff00) | 0x85);
                }
            }
        }
        app.hit(R::new(body.r() - 5., body.y, 8., body.h), Hit::Dialog(RIGHT));
        app.hit(R::new(body.x, body.b() - 5., body.w, 8.), Hit::Dialog(BOTTOM));
        for i in 0..3 {
            for j in 0..3 - i {
                app.gfx.fill(R::new(body.r() - 5. - i as f32 * 4., body.b() - 5. - j as f32 * 4., 2., 2.), t.fg_muted);
            }
        }
        app.hit(R::new(body.r() - 15., body.b() - 15., 18., 18.), Hit::Dialog(CORNER));
        if let Some(p) = &mut self.picker {
            p.paint(app);
        }
    }
    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        self.store();
        self.gesture = None;
        self.selecting = false;
        if let Some(p) = &mut self.picker {
            // Like a popup: a click elsewhere only closes it.
            if id >= super::typepicker::H_SEARCH {
                if let Some(t) = p.click(id) {
                    self.picker = None;
                    self.add_type(app, t);
                }
            } else {
                self.picker = None;
            }
            return;
        }
        if self.parent.is_some() {
            if id == CANCEL {
                *self = *self.parent.take().unwrap();
                return;
            }
            if matches!(id, ADD | REMOVE | COPY | FOLDER | UP | DOWN | RUN | DEBUG) {
                return;
            }
        }
        match id {
            12 => {
                let mut d = Self::new(app);
                let saved = runconfig::read(app.project.as_deref(), "runTemplates.json");
                d.configs = all()
                    .iter()
                    .filter(|t| t.id != "compound")
                    .map(|t| {
                        saved.iter().find(|c| c.kind == t.id).cloned().unwrap_or_else(|| RunConfig {
                            name: t.label.into(),
                            kind: t.id.into(),
                            values: (t.defaults)(),
                            ..Default::default()
                        })
                    })
                    .collect();
                d.sel = 0;
                d.baseline = d.configs.clone();
                d.placed = self.frame;
                d.load_fields();
                d.focus = 1;
                let old = std::mem::replace(self, d);
                self.parent = Some(Box::new(old));
            }
            13 => {
                if let Some(c) = self.configs.get(self.sel) {
                    app.open_menu(
                        OPTIONS
                            .iter()
                            .enumerate()
                            .filter(|(_, (k,_))| c.kind!="python" || *k!="$envFiles")
                            .map(|(i, (k, l))| {
                                MenuItem::new(*l, Action::Dialog(300 + i as u32)).checked(c.values.contains_key(*k))
                            })
                            .collect(),
                        x,
                        y,
                    );
                }
            }
            MOVE | RIGHT | BOTTOM | CORNER | SPLIT => self.gesture = Some((id, x, y, self.frame)),
            UP | DOWN => {
                if let Some(j) = neighbor(&self.configs, self.sel, id == UP) {
                    self.configs.swap(j, self.sel);
                    self.sel = j;
                    self.reveal = true;
                }
            }
            FOLDER if self.sel < self.configs.len() => {
                let kind = self.configs[self.sel].kind.clone();
                let mut name = "New Folder".to_string();
                let mut n = 1;
                while self.configs.iter().any(|c| c.kind == kind && c.folder == name) {
                    name = format!("New Folder {n}");
                    n += 1;
                }
                self.configs[self.sel].folder = name.clone();
                self.open_folder(kind, name);
            }
            REMOVE if self.folder.is_some() => {
                let (kind, name) = self.folder.take().unwrap();
                for c in &mut self.configs {
                    if c.kind == kind && c.folder == name {
                        c.folder.clear();
                    }
                }
                self.load_fields()
            }
            i if i >= NODE => {
                let Some(key) = self.nodes.get((i - NODE) as usize).cloned() else { return };
                if key.1.is_empty() || x < self.frame.x + 42. {
                    if !self.closed.remove(&key) {
                        self.closed.insert(key);
                    }
                } else {
                    self.open_folder(key.0, key.1);
                }
            }
            OK | APPLY | RUN | DEBUG => self.save(app, id),
            CANCEL => self.done = true,
            ADD => {
                // From the toolbar `+` the popup hangs under the button; from the empty
                // state's link, under the link.
                let at = if y < self.frame.y + 70. { (self.frame.x + 4., self.frame.y + 62.) } else { (x - 8., y + 12.) };
                self.picker = Some(super::typepicker::TypePicker::new(app, at.0, at.1));
            }
            REMOVE if self.sel < self.configs.len() => {
                let removed = self.configs.remove(self.sel);
                for c in &mut self.configs {
                    c.compound.retain(|id| *id != removed.id)
                }
                self.sel = self.sel.min(self.configs.len().saturating_sub(1));
                self.left = self.left.min(self.sel);
                self.load_fields()
            }
            COPY => {
                if let Some(c) = self.configs.get(self.sel).cloned() {
                    self.append(c)
                }
            }
            i if i >= 100000 => {
                let key = self.configs[(i - 100000) as usize].id.clone();
                let members = &mut self.configs[self.sel].compound;
                if members.contains(&key) { members.retain(|k| *k != key) } else { members.push(key) }
            }
            i if i >= ROW => {
                self.sel = (i - ROW) as usize;
                self.load_fields()
            }
            i if i >= PICK => {
                let f = &mut self.fields[(i - PICK) as usize];
                if let Some(p) = super::sys::pick(app.hwnd, f.browse == Some(Browse::Dir)) {
                    f.field.set(p.to_string_lossy().into_owned())
                }
            }
            i if i >= FIELD => {
                self.focus = (i - FIELD) as usize;
                let f = &mut self.fields[self.focus];
                match f.control {
                    Control::Checkbox => {
                        f.field.set(if f.field.text == "true" { "false" } else { "true" });
                        self.store();
                        self.load_fields()
                    }
                    Control::Interpreter | Control::Select(_) => {
                        let opts = match f.control {
                            Control::Select(o) => o,
                            _ => &[("", "Project default"), ("custom", "Custom command")],
                        };
                        self.choices = opts.iter().map(|o| o.0.into()).collect();
                        let mut labels: Vec<String>=opts.iter().map(|o|o.1.into()).collect();
                        if f.control==Control::Interpreter {
                            let target=self.configs[self.sel].values.get("$target");
                            if target.is_none_or(String::is_empty) {
                                if let Some(root)=app.project.as_deref() {
                                    let default=crate::model::run::python_for(root);
                                    labels[0]=format!("Project default - {}",default.display());
                                    let mut paths=vec![default];
                                    paths.extend([".venv","venv","env",".env"].map(|dir|root.join(dir).join("Scripts/python.exe")));
                                    for p in paths {
                                        let path=p.to_string_lossy().into_owned();
                                        if p.is_file() && !self.choices.contains(&path) {
                                            labels.push(path.clone()); self.choices.push(path);
                                        }
                                    }
                                }
                                if !self.choices.contains(&f.field.text) {
                                    labels.push(f.field.text.clone()); self.choices.push(f.field.text.clone());
                                }
                            }
                        }
                        let mut menu:Vec<_>=labels.into_iter().enumerate().map(|(j,label)|
                            MenuItem::new(&label,Action::Dialog(500+j as u32)).checked(f.field.text==self.choices[j])).collect();
                        if f.control==Control::Interpreter && self.configs[self.sel].values.get("$target").is_none_or(String::is_empty) {
                            menu.push(MenuItem::new("Browse for Python...",Action::Dialog(490)));
                        }
                        app.open_menu(menu,f.r.x,f.r.b());
                    }
                    _ => {
                        self.selecting=clicks==1;
                        f.field.click(app, f.r, x, y, mods().shift, clicks);
                    }
                }
            }
            _ => {}
        }
    }
    fn action(&mut self, app: &mut App, id: u32) {
        if (480..484).contains(&id) {
            let key=[VK_X,VK_C,VK_V,VK_A][(id-480) as usize];
            self.key(app,key.0,&Mods{ctrl:true,alt:false,shift:false});
            return;
        }
        self.store();
        if id==490 {
            if let Some(path)=super::sys::pick(app.hwnd,false) {
                let c=&mut self.configs[self.sel];
                c.values=choose_interpreter(&path.to_string_lossy(),&c.values);
                self.load_fields();
            }
            return;
        }
        if let Some(&(key, _)) = id.checked_sub(300).and_then(|i| OPTIONS.get(i as usize)) {
            let c = &mut self.configs[self.sel];
            if c.values.remove(key).is_none() {
                c.values.insert(key.into(), if key == "$hide" { "true".into() } else { String::new() });
            }
            self.load_fields();
            if let Some(i) = self.fields.iter().position(|f| f.key == key) {
                self.focus = i;
                self.offset = i.saturating_sub(3);
            }
        } else if id >= 500 {
            let Some(v) = self.choices.get((id - 500) as usize) else { return };
            let c = &mut self.configs[self.sel];
            let f = &self.fields[self.focus];
            if f.control == Control::Interpreter {
                c.values = choose_interpreter(v, &c.values)
            } else {
                if f.key == "$target" {
                    c.values.remove("$destination");
                }
                c.values.insert(f.key.into(), v.clone());
            }
            self.load_fields()
        } else if let Some(t) = id.checked_sub(100).and_then(|i| all().get(i as usize)) {
            self.add_type(app, t)
        }
    }
    fn wheel(&mut self, _: &mut App, x: f32, _: f32, lines: f32) {
        if let Some(p) = &mut self.picker {
            p.wheel(lines);
            return;
        }
        if x < self.divider {
            self.left = self.left.saturating_add_signed(lines as isize).min(self.row_count.saturating_sub(1))
        } else {
            self.offset = self.offset.saturating_add_signed(lines as isize)
        }
    }
    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        if let Some(p) = &mut self.picker {
            match p.key(vk, m, app.hwnd) {
                Err(()) => self.picker = None,
                Ok(Some(t)) => {
                    self.picker = None;
                    self.add_type(app, t);
                }
                Ok(None) => {}
            }
            return true;
        }
        let n = self.fields.len();
        match VIRTUAL_KEY(vk) {
            VK_M if m.alt && self.sel < self.configs.len() && self.folder.is_none() => {
                self.click(app, 13, self.frame.r() - 180., self.frame.y + 110., 1);
                true
            }
            VK_ESCAPE if self.parent.is_some() => {
                self.click(app, CANCEL, 0., 0., 1);
                true
            }
            VK_N if m.ctrl && !m.alt => {
                self.click(app, ADD, self.frame.x + 6., self.frame.y + 50., 1);
                true
            }
            VK_INSERT if m.alt => {
                self.click(app, ADD, self.frame.x + 6., self.frame.y + 50., 1);
                true
            }
            VK_RETURN => {
                self.save(app, OK);
                true
            }
            VK_TAB if n > 0 => {
                for _ in 0..n {
                    self.focus = (self.focus + if m.shift { n - 1 } else { 1 }) % n;
                    if self.text_cursor(FIELD + self.focus as u32) {
                        break;
                    }
                }
                let visible = ((self.frame.h - 174.) / 36.).max(1.) as usize;
                if self.fields.len() > 1 {
                    let row=self.focus-usize::from(self.fields.iter().take(self.focus).any(|f|f.key=="mode") &&
                        self.configs.get(self.sel).is_some_and(|c|c.kind=="python"));
                    self.offset = row.saturating_sub(visible);
                }
                true
            }
            _ if self.text_cursor(FIELD + self.focus as u32) => self.fields[self.focus].field.key(vk, m, app.hwnd),
            _ => false,
        }
    }
    fn char(&mut self, _: &mut App, ch: char) -> bool {
        if let Some(p) = &mut self.picker {
            p.char(ch);
            return true;
        }
        self.text_cursor(FIELD + self.focus as u32) && self.fields[self.focus].field.char(ch)
    }
    fn text_cursor(&self, id: u32) -> bool {
        if self.picker.is_some() {
            return id == super::typepicker::H_SEARCH;
        }
        if self.parent.is_some() && id == FIELD {
            return false;
        }
        id.checked_sub(FIELD)
            .and_then(|i| self.fields.get(i as usize))
            .is_some_and(|f| matches!(f.control, Control::Text | Control::Arguments | Control::Textarea))
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}
impl App {
    /// Runs (or debugs) saved configuration `i`.
    pub fn run_config(&mut self, i: usize, debug: bool) {
        self.save_all();
        let Some(project) = self.project.clone() else { return };
        let configs = runconfig::load(Some(&project));
        let Some(c) = configs.get(i) else { return };
        if c.kind == "compound" {
            if debug {
                self.flash("Compound debugging is unavailable");
                return;
            }
            match runconfig::plan(&configs, i, &project) {
                Ok(jobs) => {
                    let jobs = jobs
                        .into_iter()
                        .map(|(name, _)| {
                            let config = configs.iter().find(|c| c.name == name).ok_or("Missing configuration")?;
                            Ok((name, config.launch(&project)?))
                        })
                        .collect::<Result<Vec<_>, String>>();
                    let jobs = match jobs {
                        Ok(j) => j,
                        Err(e) => {
                            self.flash(e);
                            return;
                        }
                    };
                    self.note_config_started(c); self.archive_run();self.runner.configured(c.name.clone(), jobs, false, self.notify(), &configs, &project);
                    self.bottom_tool = Some(Tool::Run);
                    self.console_follow = true;
                }
                Err(e) => self.flash(e),
            }
            return;
        }
        if debug_only(&c.kind) {
            if !debug {
                self.flash("Only Debug applies to this configuration");
                return;
            }
            if let Some(e) = validate(&c.kind, &c.values).or_else(|| c.check_required().err()) {
                self.flash(e);
                return;
            }
            
            let python = crate::model::run::python_for(&project);
            let just_my_code = c.values.get("$library").map_or_else(||crate::state::options().debugger.skip_library_code, |v|v!="true");
            match Dap::attach(&c.kind, &c.values, &project, &python, just_my_code, self.ide.breakpoints.clone(), self.notify()) {
                Ok(d) => {
                    self.note_config_started(c);
                    self.install_debug(d);
                    self.bottom_tool = Some(Tool::Debug);
                }
                Err(e) => self.debug_failed(e, super::debugtools::Retry::Config(i)),
            }
            return;
        }
        // JVM applications build first (Maven, Gradle or javac), then launch on the resolved classpath.
        let mut java = None;
        if matches!(c.kind.as_str(), "application" | "spring-boot") {
            match super::debugtools::take_java(i) {
                Some(j) => java = Some(j),
                None => {
                    if let Err(e) = c.check_required() {
                        self.flash(e);
                        return;
                    }
                    let module = c.values.get("module").map(|m| m.trim()).filter(|m| !m.is_empty()).map_or(project.clone(), |m| project.join(m));
                    let test = c.values.get("classpath").is_some_and(|v| v == TEST_CLASSPATH);
                    let main = c.values.get("mainClass").map(|m| m.trim().to_owned()).unwrap_or_default();
                    self.build_java_config(i, debug, module, project.clone(), test, main);
                    return;
                }
            }
        }
        let (py, mut args, cwd, env) = match c.launch(&project) {
            Ok(v) => v,
            Err(e) => {
                self.flash(e);
                return;
            }
        };
        if let Some(j) = &java {
            for a in &mut args {
                if a == CLASSPATH || a == TEST_CLASSPATH {
                    *a = j.classpath.clone();
                }
            }
            // Past the Windows command-line limit the classpath goes to an @argfile (Java 9+).
            if j.classpath.len() > 24_000 && c.values.get("shorten").is_none_or(|v| v.is_empty() || v == "argfile") {
                if let Some(at) = args.iter().position(|a| a == "-cp") {
                    let file = std::env::temp_dir().join(format!("osiris-cp-{}.txt", runconfig::fresh_id()));
                    let text = format!("-cp\n\"{}\"", j.classpath.replace('\\', "\\\\"));
                    if std::fs::write(&file, text).is_ok() {
                        args.splice(at..at + 2, [format!("@{}", file.display())]);
                    }
                }
            }
            if debug {
                let Some(src) = j.main_source.clone() else {
                    self.flash("The main class's source is not in the module; Debug needs it");
                    return;
                };
                
                let main = c.values.get("mainClass").map(|m| m.trim().to_owned());
                let mut prog = Vec::new();
                if c.kind == "spring-boot" && let Some(p) = c.values.get("activeProfiles").filter(|p| !p.trim().is_empty()) {
                    prog.push(format!("--spring.profiles.active={}", p.trim()));
                }
                prog.extend(parse_args(c.values.get("programArgs").map(String::as_str).unwrap_or("")));
                let project_info = crate::model::dap::JavaProject { classpath: Some(j.classpath.clone()), source_roots: j.roots.clone(), main_class: main };
                match Dap::compiled_with(&src, &prog, &env, &cwd, self.ide.breakpoints.clone(), self.notify(), &project_info) {
                    Ok(d) => {
                        self.note_config_started(c);
                        self.install_debug(d);
                        self.bottom_tool = Some(Tool::Debug);
                    }
                    Err(e) => self.debug_failed(e, super::debugtools::Retry::Config(i)),
                }
                return;
            }
        }
        if debug && !debuggable(&c) {
            self.flash("Debug a local Python script, Node file with default options, Go file, dotnet DLL or absolute native .exe without stream redirection");
            return;
        }
        if debug {
            
            if matches!(c.kind.as_str(),"go"|"program"|"node") {
                let (path,rest)=if c.kind=="program" && py.is_absolute() {
                    (py.clone(),args.as_slice())
                }else{
                    let i=usize::from(c.kind=="go");
                    let Some(entry)=args.get(i) else {self.flash("Missing debug entry point");return};
                    (cwd.join(entry),&args[i+1..])
                };
                if !path.is_file(){self.flash(format!("Missing debug entry point: {}",path.display()));return}
                match Dap::compiled(&path,rest,&env,&cwd,self.ide.breakpoints.clone(),self.notify()){
                    Ok(d)=>{self.note_config_started(c);self.install_debug(d);self.bottom_tool=Some(Tool::Debug);}
                    Err(e)=>self.debug_failed(e, super::debugtools::Retry::Config(i)),
                }
                return;
            }
            let module = args.first().is_some_and(|s| s == "-m");
            let Some(script) = args.get(module as usize) else {
                self.flash("Missing Python entry point");
                return;
            };
            let rest = &args[1 + module as usize..];
            let adapter = if c.values.get("$adapter").is_some_and(|v| v == "custom") {
                let Some(path) = c.values.get("$adapterExe").filter(|p| !p.trim().is_empty()) else {
                    self.flash("Select a debugpy interpreter");
                    return;
                };
                Some(std::path::Path::new(path))
            } else {
                None
            };
            match Dap::configured(
                &py,
                std::path::Path::new(script),
                rest,
                &cwd,
                self.ide.breakpoints.clone(),
                self.notify(),
                &env,
                module,
                c.values.get("$library").map_or_else(||crate::state::options().debugger.skip_library_code, |v|v!="true"),
                adapter,
            ) {
                Ok(d) => {
                    self.note_config_started(c); self.install_debug(d);
                    self.bottom_tool = Some(Tool::Debug);
                }
                Err(e) => self.debug_failed(e, super::debugtools::Retry::Config(i)),
            }
            return;
        }
        self.note_config_started(c); self.archive_run();self.runner.configured(
            c.name.clone(),
            vec![(c.name.clone(), (py, args, cwd, env))],
            false,
            self.notify(),
            std::slice::from_ref(c),
            &project,
        );
        if c.values.contains_key("$hide") {
            return;
        }
        self.bottom_tool = Some(Tool::Run);
        self.console_follow = true;
    }
}

#[cfg(test)]
mod dialog_tests {
    use super::*;
    #[test]
    fn move_only_among_siblings() {
        let item = |k: &str, f: &str| RunConfig { kind: k.into(), folder: f.into(), ..Default::default() };
        let v = [item("python", "a"), item("python", "b"), item("npm", "a"), item("python", "a")];
        assert_eq!(neighbor(&v, 0, false), Some(3));
        assert_eq!(neighbor(&v, 3, true), Some(0));
        assert_eq!(neighbor(&v, 1, false), None);
    }
    #[test]
    fn resize_limits() {
        let r = R::new(50., 50., 860., 592.);
        assert_eq!(resized(r, CORNER, -900., -900., 1200., 800.), R::new(50., 50., 640., 360.));
        assert_eq!(resized(r, MOVE, -400., 900., 1200., 800.), R::new(0., 208., 860., 592.));
        assert_eq!(resized(r, RIGHT, 900., 900., 1200., 800.).w, 1150.);
    }
}

#[test]
fn debug_routes_preserve_runtime_and_target(){
    let mut c=RunConfig{kind:"node".into(),..Default::default()};
    c.values.insert("file".into(),"src/test.ts".into());
    assert!(debuggable(&c));
    c.values.insert("nodeOptions".into(),"--inspect".into());
    assert!(!debuggable(&c));
    c.values.clear();
    c.kind="program".into();
    c.values.insert("program".into(),r"C:\sample app\test.exe".into());
    assert!(debuggable(&c));
    c.values.insert("$target".into(),"docker".into());
    assert!(!debuggable(&c));
    c.values.clear();
    c.values.insert("program".into(),"dotnet.exe".into());
    assert!(!debuggable(&c));
    c.values.insert("arguments".into(),"app.dll".into());
    assert!(debuggable(&c));
}

#[cfg(test)]
pub(super) fn check_python_dialog(app:&mut App) {
    let mut d=RunConfigsDialog::new(app);
    d.add_type(app,by_id("python").unwrap());
    let path=r"C:\Dự án\odoo\odoo-bin";
    let i=d.fields.iter().position(|f|f.key=="script").unwrap();
    d.fields[i].field.set(path);
    app.open_dialog(Box::new(d));
    app.paint();
    let r=app.hit_rect(Hit::Dialog(FIELD+i as u32));
    let mode=app.hit_rect(Hit::Dialog(FIELD+i as u32-1));
    assert!(r.w>200. && mode.y==r.y && mode.r()<r.x);
    app.on_mouse_down(r.x+5.,r.y+10.);
    app.on_mouse_move(r.r()-5.,r.y+10.);
    app.on_mouse_up(r.r()-5.,r.y+10.);
    let ctrl=Mods{ctrl:true,shift:false,alt:false};
    app.with_dialog(|d,a|assert!(d.key(a,VK_C.0,&ctrl)));
    assert_eq!(super::sys::clipboard_get(app.hwnd).as_deref(),Some(path));
    app.on_right_click(r.x+20.,r.y+10.);
    assert!(app.menu.take().is_some());
    app.with_dialog(|d,a|{
        d.action(a,480);
        d.action(a,482);
        let d=d.as_any().downcast_mut::<RunConfigsDialog>().unwrap();
        assert_eq!(d.fields[i].field.text,path);
        d.store();
        assert_eq!(d.configs[d.sel].values["script"],path);
        assert_eq!(d.configs[d.sel].env,"PYTHONUNBUFFERED=1");
        let j=d.fields.iter().position(|f|f.key=="interpreter").unwrap();
        d.click(a,FIELD+j as u32,0.,0.,1);
        let k=d.choices.iter().position(|p|p.contains(".venv")).unwrap();
        let choice=d.choices[k].clone();
        d.action(a,500+k as u32);
        assert_eq!(d.configs[d.sel].values["command"],choice);
        assert_eq!(d.configs[d.sel].values["script"],path);
    });
    app.menu=None;
    app.close_dialog();
}
