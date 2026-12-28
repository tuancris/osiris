//! File › New Project…: the generators of `ide-scaffold` on the left, the chosen one's form on
//! the right, then a progress view while a background thread creates the project.
//!
//! Python is Osiris's own generator (PyCharm's form: a new virtual environment or an existing
//! interpreter). The rest run the catalog of `generators/*.toml`; one whose program is missing
//! says so and cannot be created. Generators that need an online project service or Xcode are
//! not listed.

use super::app::{App, Hit};
use super::dialogs::ConfirmDialog;
use super::gfx::{Align, Font, R};
use super::input::{Mods, mods};
use super::menu::{Action, MenuItem};
use super::panel::Dialog;
use super::ui::TextField;
use crate::icons;
use ide_scaffold::{FieldKind, GeneratorInfo, Requirement, ScaffoldEvent, Values};
use std::any::Any;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const CREATE: u32 = 1;
const CANCEL: u32 = 2;
const SEARCH: u32 = 3;
const NAME: u32 = 4;
const LOCATION: u32 = 5;
const BROWSE: u32 = 6;
const GIT: u32 = 7;
const PY_VENV: u32 = 10;
const PY_EXISTING: u32 = 11;
const PY_BASE: u32 = 12;
const PY_BROWSE: u32 = 13;
const PY_INHERIT: u32 = 14;
const PY_WELCOME: u32 = 15;
const BACK: u32 = 16;
const GENERATOR: u32 = 1000;
/// Generator fields: `FIELD + index * 20 + part` (part: a segment of a segmented choice).
const FIELD: u32 = 2000;
const PICK_BASE: u32 = 4000;
/// Menu choices: `PICK + field * 100 + option`.
const PICK: u32 = 5000;

const PYTHON: &str = "python";

/// What the background job reports.
enum Msg {
    Step(String),
    Line(String),
    Done(Result<PathBuf, String>),
}

struct Job {
    steps: Vec<String>,
    lines: Vec<String>,
    error: Option<String>,
    rx: Receiver<Msg>,
    cancel: ide_core::CancellationToken,
}

/// The Python generator's choices.
#[derive(Clone, Debug)]
pub struct PythonOptions {
    /// Create `.venv` from `python`; otherwise use `python` as the project interpreter.
    pub venv: bool,
    pub python: PathBuf,
    pub inherit: bool,
    pub welcome: bool,
    pub git: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Focus {
    Search,
    Name,
    Location,
    Field(usize),
}

pub struct NewProjectDialog {
    catalog: Vec<GeneratorInfo>,
    selected: String,
    search: TextField,
    name: TextField,
    name_edited: bool,
    location: TextField,
    git: bool,
    /// Text fields by (generator, field), and the values the user chose.
    texts: HashMap<(String, String), TextField>,
    edited: HashMap<String, Values>,
    focus: Focus,
    requirements: (String, Option<Vec<Requirement>>),
    req_rx: Option<Receiver<(String, Vec<Requirement>)>>,
    venv: bool,
    inherit: bool,
    welcome: bool,
    pythons: Option<Vec<PathBuf>>,
    python: Option<PathBuf>,
    py_rx: Option<Receiver<Vec<PathBuf>>>,
    list_scroll: f32,
    scroll: f32,
    list_r: R,
    form_r: R,
    field_r: HashMap<u32, R>,
    job: Option<Job>,
    done: bool,
}

/// The default parent folder: the configured one, the last used, the open project's parent, home.
fn initial_location(app: &App) -> String {
    let preset = crate::state::options().general.default_project_directory.trim().to_string();
    if !preset.is_empty() {
        return preset;
    }
    if let Some(p) = crate::state::get("newproject.location").filter(|p| !p.is_empty()) {
        return p;
    }
    if let Some(p) = app.project.as_deref().and_then(Path::parent) {
        return p.display().to_string();
    }
    std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(|h| PathBuf::from(h).join("OsirisProjects").display().to_string()).unwrap_or_default()
}

impl NewProjectDialog {
    pub fn new(app: &App) -> Self {
        let mut catalog: Vec<GeneratorInfo> = ide_scaffold::catalog().into_iter().filter(|g| !g.dynamic && g.platforms.is_empty()).collect();
        // Osiris's own Python generator needs no uv.
        if let Some(p) = catalog.iter_mut().find(|g| g.id == PYTHON) {
            p.fields.clear();
            p.description = "A Python project with its own virtual environment or an existing interpreter.".into();
        }
        let location = initial_location(app);
        let mut name = TextField::new(ide_scaffold::free_name(Path::new(&location), "untitled"));
        name.anchor = 0;
        let selected = crate::state::get("newproject.generator").filter(|id| catalog.iter().any(|g| g.id == *id)).unwrap_or_else(|| PYTHON.into());
        Self {
            catalog,
            selected,
            search: TextField { placeholder: "Search".into(), ..Default::default() },
            name,
            name_edited: false,
            location: TextField::new(location),
            git: true,
            texts: HashMap::new(),
            edited: HashMap::new(),
            focus: Focus::Name,
            requirements: Default::default(),
            req_rx: None,
            venv: true,
            inherit: false,
            welcome: true,
            pythons: None,
            python: None,
            py_rx: None,
            list_scroll: 0.0,
            scroll: 0.0,
            list_r: R::default(),
            form_r: R::default(),
            field_r: HashMap::new(),
            job: None,
            done: false,
        }
    }

    fn generator(&self) -> Option<&GeneratorInfo> {
        self.catalog.iter().find(|g| g.id == self.selected)
    }

    /// The value of every field: the user's, else the rendered default.
    fn values(&self) -> Values {
        let mut out = Values::new();
        out.insert("name".into(), self.name.text.trim().to_string());
        let own = self.edited.get(&self.selected);
        if let Some(g) = self.generator() {
            for f in &g.fields {
                let v = own.and_then(|o| o.get(&f.id)).cloned().unwrap_or_else(|| ide_scaffold::render(&f.default, &out));
                out.insert(f.id.clone(), v);
            }
        }
        out
    }

    fn visible_fields(&self, values: &Values) -> Vec<usize> {
        let Some(g) = self.generator() else { return vec![] };
        g.fields
            .iter()
            .enumerate()
            .filter(|(_, f)| f.visible.iter().all(|(id, allowed)| allowed.iter().any(|a| Some(a) == values.get(id))) && !matches!(f.kind, FieldKind::Dependencies { .. }))
            .map(|(i, _)| i)
            .collect()
    }

    fn target(&self) -> PathBuf {
        let name = self.name.text.trim();
        let folder = self.generator().and_then(|g| g.directory.clone()).map(|d| ide_scaffold::render(&d, &self.values()).trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| name.to_string());
        Path::new(self.location.text.trim()).join(folder)
    }

    /// Why the name or location cannot be used.
    fn name_error(&self) -> Option<String> {
        if let Some(e) = ide_scaffold::name_error(&self.name.text) {
            return Some(e.into());
        }
        if let Some(p) = self.generator().and_then(|g| g.name_pattern.as_deref())
            && regex::Regex::new(p).is_ok_and(|r| !r.is_match(self.name.text.trim()))
        {
            return Some("Use letters, digits, spaces, hyphens and underscores, starting with a letter, digit or underscore".into());
        }
        if !Path::new(self.location.text.trim()).is_absolute() {
            return Some("Enter an absolute location".into());
        }
        ide_scaffold::target_taken(&self.target()).then(|| "A folder with this name already exists and is not empty".into())
    }

    fn field_ok(&self, i: usize, values: &Values) -> bool {
        let Some(f) = self.generator().and_then(|g| g.fields.get(i)) else { return true };
        match &f.kind {
            FieldKind::Text { pattern: Some(p), .. } => regex::Regex::new(p).map(|r| r.is_match(values.get(&f.id).map(String::as_str).unwrap_or(""))).unwrap_or(true),
            _ => true,
        }
    }

    fn missing(&self) -> Vec<Requirement> {
        self.requirements.1.iter().flatten().filter(|r| !r.satisfied).cloned().collect()
    }

    fn valid(&self) -> bool {
        let values = self.values();
        let ready = if self.selected == PYTHON { self.base_python().is_some() } else { self.requirements.1.is_some() && self.missing().is_empty() };
        ready && self.generator().is_some() && self.name_error().is_none() && self.visible_fields(&values).into_iter().all(|i| self.field_ok(i, &values))
    }

    fn base_python(&self) -> Option<&PathBuf> {
        self.python.as_ref().or_else(|| self.pythons.as_ref().and_then(|p| p.first()))
    }

    /// Checks the programs the generator needs, once per generator and choice of tool.
    fn check_requirements(&mut self, app: &App) {
        if self.selected == PYTHON {
            if self.pythons.is_none() && self.py_rx.is_none() {
                let (tx, rx) = channel();
                self.py_rx = Some(rx);
                let notify = app.notify();
                std::thread::spawn(move || {
                    let _ = tx.send(super::settings::detect_interpreters(None));
                    notify();
                });
            }
            return;
        }
        let Some(g) = self.generator() else { return };
        let values = self.values();
        let mut key = g.id.clone();
        for f in &g.fields {
            if matches!(f.kind, FieldKind::Choice { .. } | FieldKind::Checkbox) {
                key.push('\0');
                key.push_str(values.get(&f.id).map(String::as_str).unwrap_or(""));
            }
        }
        if self.requirements.0 == key {
            return;
        }
        let id = g.id.clone();
        self.requirements = (key.clone(), None);
        let (tx, rx) = channel();
        self.req_rx = Some(rx);
        let notify = app.notify();
        std::thread::spawn(move || {
            let _ = tx.send((key, ide_scaffold::requirements(&id, &values, None).unwrap_or_default()));
            notify();
        });
    }

    fn select(&mut self, id: &str) {
        self.selected = id.to_string();
        self.scroll = 0.0;
        if matches!(self.focus, Focus::Field(_)) {
            self.focus = Focus::Name;
        }
    }

    /// Rows of the list: headings and generator indices.
    fn rows(&self) -> Vec<Result<usize, String>> {
        let q = self.search.text.trim().to_lowercase();
        let mut out: Vec<Result<usize, String>> = vec![];
        let mut last = "";
        for (i, g) in self.catalog.iter().enumerate() {
            if !q.is_empty() && !g.name.to_lowercase().contains(&q) && !g.group.to_lowercase().contains(&q) && !g.id.contains(&q) {
                continue;
            }
            if g.group != last {
                out.push(Err(g.group.clone()));
                last = &g.group;
            }
            out.push(Ok(i));
        }
        out
    }

    fn create(&mut self, app: &mut App) {
        if self.job.is_some() || !self.valid() {
            return;
        }
        let (tx, rx) = channel();
        let cancel = ide_core::CancellationToken::new();
        self.job = Some(Job { steps: vec![], lines: vec![], error: None, rx, cancel: cancel.clone() });
        crate::state::set("newproject.location", self.location.text.trim());
        crate::state::set("newproject.generator", &self.selected);
        let notify = app.notify();
        let target = self.target();
        if self.selected == PYTHON {
            let opts = PythonOptions { venv: self.venv, python: self.base_python().cloned().unwrap_or_default(), inherit: self.inherit, welcome: self.welcome, git: self.git };
            std::thread::spawn(move || {
                let emit = |e: ScaffoldEvent| {
                    let _ = tx.send(match e { ScaffoldEvent::Step { text } => Msg::Step(text), ScaffoldEvent::Line { text } => Msg::Line(text) });
                    notify();
                };
                let r = create_python(&target, &opts, &cancel, &emit);
                let _ = tx.send(Msg::Done(r.map(|_| target)));
                notify();
            });
            return;
        }
        let values = self.values();
        let visible = self.visible_fields(&values);
        let g = self.generator().unwrap();
        let sent: Values = visible.iter().filter_map(|&i| g.fields.get(i)).map(|f| (f.id.clone(), values.get(&f.id).cloned().unwrap_or_default())).collect();
        let req = ide_scaffold::CreateRequest {
            generator: g.id.clone(),
            location: PathBuf::from(self.location.text.trim()).into(),
            name: self.name.text.trim().into(),
            git: self.git && g.git,
            values: sent,
        };
        std::thread::spawn(move || {
            let emit = |e: ScaffoldEvent| {
                let _ = tx.send(match e { ScaffoldEvent::Step { text } => Msg::Step(text), ScaffoldEvent::Line { text } => Msg::Line(text) });
                notify();
            };
            let r = ide_scaffold::create(&req, None, &cancel, &emit).map_err(|e| e.message);
            let _ = tx.send(Msg::Done(r));
            notify();
        });
    }

    fn set_value(&mut self, i: usize, v: String) {
        let Some(id) = self.generator().and_then(|g| g.fields.get(i)).map(|f| f.id.clone()) else { return };
        self.edited.entry(self.selected.clone()).or_default().insert(id, v);
    }

    fn focused_field(&mut self) -> Option<&mut TextField> {
        match self.focus {
            Focus::Search => Some(&mut self.search),
            Focus::Name => Some(&mut self.name),
            Focus::Location => Some(&mut self.location),
            Focus::Field(i) => {
                let id = self.generator()?.fields.get(i)?.id.clone();
                self.texts.get_mut(&(self.selected.clone(), id))
            }
        }
    }

    /// After typing: a name keeps following the first free one until it is edited.
    fn changed(&mut self) {
        match self.focus {
            Focus::Name => self.name_edited = true,
            Focus::Location if !self.name_edited => {
                self.name.set(ide_scaffold::free_name(Path::new(self.location.text.trim()), "untitled"));
            }
            Focus::Field(i) => {
                if let Some(t) = self.focused_field().map(|f| f.text.clone()) {
                    self.set_value(i, t);
                }
            }
            Focus::Search => self.list_scroll = 0.0,
            _ => {}
        }
    }

    fn paint_list(&mut self, app: &mut App, r: R) {
        let t = app.theme;
        let sr = R::new(r.x + 8.0, r.y + 8.0, r.w - 16.0, 28.0);
        self.field_r.insert(SEARCH, sr);
        app.ui_field(&mut self.search, sr, self.focus == Focus::Search, Hit::Dialog(SEARCH));
        let list = R::new(r.x, r.y + 44.0, r.w, r.h - 48.0);
        self.list_r = list;
        let rows = self.rows();
        let h: f32 = rows.iter().map(|r| if r.is_ok() { 24.0 } else { 28.0 }).sum();
        self.list_scroll = self.list_scroll.clamp(0.0, (h - list.h).max(0.0));
        app.gfx.clip(list);
        let mut y = list.y - self.list_scroll;
        for row in rows {
            match row {
                Err(group) => {
                    app.gfx.text(&group, R::new(list.x + 12.0, y + 6.0, list.w - 20.0, 20.0), Font::Ui12, t.fg_muted, Align::Left);
                    y += 28.0;
                }
                Ok(i) => {
                    if y + 24.0 > list.y && y < list.b() {
                        let g = &self.catalog[i];
                        let rr = R::new(list.x + 4.0, y, list.w - 8.0, 24.0);
                        app.ui_row_bg(rr, g.id == self.selected, true, Hit::Dialog(GENERATOR + i as u32));
                        app.gfx.icon(icons::generator(&g.icon), t.dark, rr.x + 8.0, y + 4.0, 16.0);
                        app.gfx.text(&g.name, R::new(rr.x + 32.0, y, rr.w - 36.0, 24.0), Font::Ui13, t.fg_strong, Align::Left);
                    }
                    y += 24.0;
                }
            }
        }
        app.gfx.unclip();
        app.ui_vscroll(list, h, self.list_scroll, None);
    }

    fn paint_form(&mut self, app: &mut App, r: R) {
        let t = app.theme;
        self.form_r = r;
        let Some(g) = self.generator().cloned() else { return };
        let values = self.values();
        let visible = self.visible_fields(&values);
        let python = g.id == PYTHON;
        let x = r.x + 16.0;
        let w = r.w - 32.0;
        let mut labels: Vec<&str> = vec!["Name:", "Location:"];
        if python {
            labels.extend(["Interpreter type:", "Python version:"]);
        }
        labels.extend(visible.iter().map(|&i| g.fields[i].label.as_str()));
        let lw = labels.iter().map(|l| app.gfx.measure(l, Font::Ui13)).fold(0.0f32, f32::max).min(w * 0.38) + 12.0;
        let (cx, cw) = (x + lw, w - lw);
        app.gfx.clip(r);
        let mut y = r.y + 16.0 - self.scroll;
        let top = y;
        if !g.description.is_empty() {
            y += app.gfx.paragraph(&g.description, R::new(x, y, w, 20.0), Font::Ui13, t.fg_muted) + 12.0;
        }
        let error = self.name_error();
        app.ui_label(R::new(x, y, lw, 28.0), "Name:");
        let nr = R::new(cx, y, cw, 28.0);
        self.field_r.insert(NAME, nr);
        app.ui_field(&mut self.name, nr, self.focus == Focus::Name, Hit::Dialog(NAME));
        y += 36.0;
        app.ui_label(R::new(x, y, lw, 28.0), "Location:");
        let lr = R::new(cx, y, cw, 28.0);
        self.field_r.insert(LOCATION, lr);
        app.ui_field(&mut self.location, lr, self.focus == Focus::Location, Hit::Dialog(LOCATION));
        app.gfx.fill(R::new(lr.r() - 30.0, y + 3.0, 26.0, 22.0), t.input_bg);
        app.ui_icon_button(lr.r() - 27.0, y + 2.0, icons::FOLDER, Hit::Dialog(BROWSE), true);
        y += 32.0;
        let hint = error.clone().unwrap_or_else(|| format!("Project will be created in: {}", self.target().display()));
        y += app.gfx.paragraph(&hint, R::new(cx, y, cw, 20.0), Font::Ui12, if error.is_some() { t.danger } else { t.fg_muted }).max(20.0) + 6.0;
        if g.git {
            app.ui_checkbox(cx, y, "Create Git repository", self.git, Hit::Dialog(GIT));
            y += 32.0;
        }
        if python {
            app.ui_label(R::new(x, y, lw, 28.0), "Interpreter type:");
            self.segments(app, cx, y, &[("Project venv", PY_VENV, self.venv), ("Existing interpreter", PY_EXISTING, !self.venv)]);
            y += 36.0;
            app.ui_label(R::new(x, y, lw, 28.0), if self.venv { "Python version:" } else { "Python path:" });
            let shown = match (self.base_python(), &self.pythons) {
                (Some(p), _) => p.display().to_string(),
                (None, None) => "Detecting…".into(),
                _ => "No Python interpreter found".into(),
            };
            let br = R::new(cx, y, cw - 32.0, 28.0);
            self.field_r.insert(PY_BASE, br);
            app.ui_combo(br, &shown, Hit::Dialog(PY_BASE));
            app.ui_icon_button(br.r() + 8.0, y + 2.0, icons::FOLDER, Hit::Dialog(PY_BROWSE), true);
            y += 32.0;
            let hint = if self.venv { "Python virtual environment will be created in the project root: .venv" } else { "The project uses this interpreter; packages are installed into it." };
            app.gfx.text(hint, R::new(cx, y, cw, 20.0), Font::Ui12, t.fg_muted, Align::Left);
            y += 26.0;
            if self.venv {
                app.ui_checkbox(cx, y, "Inherit packages from base interpreter", self.inherit, Hit::Dialog(PY_INHERIT));
                y += 28.0;
            }
            app.ui_checkbox(cx, y, "Create a welcome script", self.welcome, Hit::Dialog(PY_WELCOME));
            y += 32.0;
        }
        for i in visible {
            let f = &g.fields[i];
            let value = values.get(&f.id).cloned().unwrap_or_default();
            let id = FIELD + i as u32 * 20;
            if matches!(f.kind, FieldKind::Checkbox) {
                app.ui_checkbox(cx, y, &f.label, value == "true", Hit::Dialog(id));
                y += 28.0;
            } else {
                app.ui_label(R::new(x, y, lw, 28.0), &f.label);
                match &f.kind {
                    FieldKind::Choice { options, segmented } if *segmented && options.len() <= 4 => {
                        let seg: Vec<(&str, u32, bool)> = options.iter().enumerate().map(|(k, o)| (o.label.as_str(), id + k as u32, o.value == value)).collect();
                        self.segments(app, cx, y, &seg);
                    }
                    FieldKind::Choice { options, .. } => {
                        let label = options.iter().find(|o| o.value == value).map(|o| o.label.clone()).unwrap_or(value);
                        let widest = options.iter().map(|o| app.gfx.measure(&o.label, Font::Ui13)).fold(0.0f32, f32::max);
                        let br = R::new(cx, y, (widest + 44.0).clamp(140.0, cw), 28.0);
                        self.field_r.insert(id, br);
                        app.ui_combo(br, &label, Hit::Dialog(id));
                    }
                    FieldKind::Sdk { .. } => {
                        let br = R::new(cx, y, cw - 32.0, 28.0);
                        self.field_r.insert(id, br);
                        let auto = value.is_empty();
                        app.ui_combo(br, if auto { "Automatic" } else { &value }, Hit::Dialog(id));
                        app.ui_icon_button(br.r() + 8.0, y + 2.0, icons::FOLDER, Hit::Dialog(id + 1), true);
                    }
                    kind => {
                        let (ph, readonly) = match kind {
                            FieldKind::Text { placeholder, readonly, .. } => (placeholder.as_str(), *readonly),
                            _ => ("", false),
                        };
                        let fr = R::new(cx, y, cw, 28.0);
                        if readonly {
                            app.gfx.text(&value, fr, Font::Ui13, t.fg_muted, Align::Left);
                        } else {
                            self.field_r.insert(id, fr);
                            let focused = self.focus == Focus::Field(i);
                            let tf = self.texts.entry((g.id.clone(), f.id.clone())).or_insert_with(|| TextField::new(value.clone()).placeholder(ph));
                            // A default derived from the name follows it until this field is edited.
                            if tf.text != value {
                                tf.set(value.clone());
                            }
                            app.ui_field(tf, fr, focused, Hit::Dialog(id));
                            if !self.field_ok(i, &values) {
                                app.gfx.stroke_round(fr, 4.0, t.danger, 1.0);
                            }
                        }
                    }
                }
                y += 36.0;
            }
            if !f.hint.is_empty() {
                y += app.gfx.paragraph(&f.hint, R::new(cx, y - 6.0, cw, 20.0), Font::Ui12, t.fg_muted) + 2.0;
            }
        }
        if !python {
            for m in self.missing() {
                let text = match &m.found {
                    Some(v) => format!("{} {v} is installed, but this project needs {} or later. {}", m.program, m.min.as_deref().unwrap_or(""), m.hint),
                    None => format!("{} is not installed. {}", m.program, m.hint),
                };
                let h = app.gfx.paragraph(&text, R::new(x + 34.0, y + 8.0, w - 44.0, 20.0), Font::Ui13, t.fg_strong);
                app.gfx.stroke_round(R::new(x, y, w, h + 16.0), 4.0, t.warning, 1.0);
                app.gfx.catalog_svg(WARNING, x + 10.0, y + 9.0, 16.0);
                y += h + 24.0;
            }
        }
        app.gfx.unclip();
        let h = y - top + 24.0;
        self.scroll = self.scroll.clamp(0.0, (h - r.h).max(0.0));
        app.ui_vscroll(r, h, self.scroll, None);
    }

    /// A segmented choice: joined buttons in one frame.
    fn segments(&self, app: &mut App, x: f32, y: f32, items: &[(&str, u32, bool)]) {
        let t = app.theme;
        let ws: Vec<f32> = items.iter().map(|i| app.gfx.measure(i.0, Font::Ui13) + 24.0).collect();
        app.gfx.stroke_round(R::new(x, y, ws.iter().sum(), 28.0), 4.0, t.tab_border_inactive, 1.0);
        let mut bx = x;
        for ((label, id, on), w) in items.iter().zip(ws) {
            let r = R::new(bx, y, w, 28.0);
            let hit = Hit::Dialog(*id);
            app.dialog_control(hit, r, super::dialog_focus::Kind::Check);
            app.dialog_ring(hit, r, 4.0);
            if *on {
                app.gfx.fill_round(r, 4.0, t.tab_selected);
                app.gfx.stroke_round(r, 4.0, t.accent, 1.0);
            } else if app.is_hover(hit) {
                app.gfx.fill_round(r, 4.0, t.toolbar_hover);
            }
            app.gfx.text(label, r, Font::Ui13, t.fg_strong, Align::Center);
            app.hit(r, hit);
            bx += w;
        }
    }

    fn paint_progress(&mut self, app: &mut App, body: R) {
        let t = app.theme;
        let Some(job) = &self.job else { return };
        let mut y = body.y + 8.0;
        let last = job.steps.len().saturating_sub(1);
        for (i, s) in job.steps.iter().enumerate() {
            let current = i == last && job.error.is_none();
            app.gfx.text(&format!("{}.  {s}", i + 1), R::new(body.x + 20.0, y, body.w - 40.0, 22.0), Font::Ui13, if current { t.fg_strong } else { t.fg_muted }, Align::Left);
            y += 22.0;
        }
        y += 10.0;
        let err_h = job.error.as_ref().map(|e| app.gfx.paragraph(e, R::new(-9000.0, 0.0, body.w - 32.0, 20.0), Font::Ui12, 0) + 8.0).unwrap_or(0.0);
        let log = R::new(body.x + 16.0, y, body.w - 32.0, body.b() - 64.0 - err_h - y);
        app.gfx.stroke_round(log, 4.0, t.border_popup, 1.0);
        app.gfx.clip(log);
        let n = ((log.h - 12.0) / 18.0) as usize;
        for (k, l) in job.lines.iter().skip(job.lines.len().saturating_sub(n)).enumerate() {
            app.gfx.text(l, R::new(log.x + 8.0, log.y + 6.0 + k as f32 * 18.0, log.w - 16.0, 18.0), Font::Code12, t.fg_editor, Align::Left);
        }
        app.gfx.unclip();
        if let Some(e) = &job.error {
            app.gfx.paragraph(e, R::new(body.x + 16.0, log.b() + 8.0, body.w - 32.0, 20.0), Font::Ui12, t.danger);
        }
        let by = body.b() - 40.0;
        if job.error.is_some() {
            app.ui_button(R::new(body.r() - 16.0 - 156.0, by, 72.0, 28.0), "Back", true, true, Hit::Dialog(BACK));
            app.ui_button(R::new(body.r() - 16.0 - 72.0, by, 72.0, 28.0), "Close", false, true, Hit::Dialog(CANCEL));
        } else {
            app.ui_button(R::new(body.r() - 16.0 - 76.0, by, 76.0, 28.0), "Cancel", false, true, Hit::Dialog(CANCEL));
        }
    }
}

const WARNING: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"32\" height=\"32\" viewBox=\"0 0 32 32\"><path fill=\"#D59637\" d=\"M13.4 4.6a3 3 0 0 1 5.2 0l11 19.4A3 3 0 0 1 27 28.5H5A3 3 0 0 1 2.4 24z\"/><path fill=\"none\" stroke=\"#ffffff\" stroke-width=\"2.8\" stroke-linecap=\"round\" d=\"M16 11v6.5M16 22.6v.4\"/></svg>";

impl Dialog for NewProjectDialog {
    fn title(&self) -> String {
        "New Project".into()
    }
    fn settings_frame(&self) -> bool {
        false
    }
    fn source_form(&self) -> bool {
        true
    }
    fn size(&self) -> (f32, f32) {
        (860.0, 602.0)
    }
    fn min_size(&self) -> (f32, f32) {
        (720.0, 480.0)
    }
    fn paint(&mut self, app: &mut App, body: R) {
        if self.job.is_some() {
            self.paint_progress(app, body);
            return;
        }
        self.check_requirements(app);
        let t = app.theme;
        let foot = body.b() - 52.0;
        let side = (body.w * 0.25).max(170.0).round();
        self.paint_list(app, R::new(body.x, body.y, side, foot - body.y));
        app.gfx.fill(R::new(body.x + side, body.y, 1.0, foot - body.y), t.border);
        app.gfx.fill(R::new(body.x, foot, body.w, 1.0), t.border);
        self.paint_form(app, R::new(body.x + side + 1.0, body.y, body.w - side - 1.0, foot - body.y));
        super::dialogs::ok_cancel(app, body, "Create", self.valid());
    }
    fn reveal(&mut self, _app: &mut App, r: R) {
        if r.x > self.form_r.x && r.y < self.form_r.b() + 200.0 && r.h > 0.0 {
            if r.b() + 12.0 > self.form_r.b() && r.y < self.form_r.b() + 60.0 && self.form_r.b() > r.y - 60.0 && r.b() < self.form_r.b() + 40.0 {
                self.scroll += r.b() + 12.0 - self.form_r.b();
            } else if r.y < self.form_r.y + 8.0 {
                self.scroll = (self.scroll - (self.form_r.y + 8.0 - r.y)).max(0.0);
            }
        }
    }
    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        let place = |f: &mut TextField, r: Option<R>, app: &App| f.click(app, r.unwrap_or_default(), x, y, mods().shift, clicks);
        match id {
            CREATE => self.create(app),
            CANCEL => match &self.job {
                Some(j) if j.error.is_none() => j.cancel.cancel(),
                _ => self.done = true,
            },
            BACK => self.job = None,
            SEARCH | NAME | LOCATION => {
                let r = self.field_r.get(&id).copied();
                self.focus = match id { SEARCH => Focus::Search, NAME => Focus::Name, _ => Focus::Location };
                place(self.focused_field().unwrap(), r, app);
            }
            BROWSE => {
                if let Some(p) = super::sys::pick(app.hwnd, true) {
                    self.location.set(p.display().to_string());
                    self.focus = Focus::Location;
                    self.changed();
                }
            }
            GIT => self.git = !self.git,
            PY_VENV => self.venv = true,
            PY_EXISTING => self.venv = false,
            PY_INHERIT => self.inherit = !self.inherit,
            PY_WELCOME => self.welcome = !self.welcome,
            PY_BASE => {
                let cur = self.base_python().cloned();
                let items = self.pythons.iter().flatten().enumerate().map(|(i, p)| MenuItem::new(p.display().to_string(), Action::Dialog(PICK_BASE + i as u32)).checked(Some(p) == cur.as_ref())).collect::<Vec<_>>();
                if !items.is_empty() {
                    app.open_menu_below(items, self.field_r[&PY_BASE]);
                }
            }
            PY_BROWSE => {
                if let Some(p) = super::sys::pick(app.hwnd, false) {
                    self.python = Some(p);
                }
            }
            i if (GENERATOR..FIELD).contains(&i) => {
                if let Some(id) = self.catalog.get((i - GENERATOR) as usize).map(|g| g.id.clone()) {
                    self.select(&id);
                }
            }
            i if (FIELD..PICK_BASE).contains(&i) => {
                let (k, part) = (((i - FIELD) / 20) as usize, ((i - FIELD) % 20) as usize);
                let Some(f) = self.generator().and_then(|g| g.fields.get(k)).cloned() else { return };
                let value = self.values().get(&f.id).cloned().unwrap_or_default();
                match &f.kind {
                    FieldKind::Checkbox => self.set_value(k, if value == "true" { "false" } else { "true" }.into()),
                    FieldKind::Choice { options, segmented } if *segmented && options.len() <= 4 => {
                        if let Some(o) = options.get(part) {
                            self.set_value(k, o.value.clone());
                        }
                    }
                    FieldKind::Choice { options, .. } => {
                        let items = options.iter().enumerate().map(|(n, o)| MenuItem::new(&o.label, Action::Dialog(PICK + k as u32 * 100 + n as u32)).checked(o.value == value)).collect();
                        app.open_menu_below(items, self.field_r[&i]);
                    }
                    FieldKind::Sdk { .. } if part == 1 => {
                        if let Some(p) = super::sys::pick(app.hwnd, true) {
                            self.set_value(k, p.display().to_string());
                        }
                    }
                    FieldKind::Sdk { .. } => {
                        let mut items = vec![MenuItem::new("Automatic", Action::Dialog(PICK + k as u32 * 100)).checked(value.is_empty())];
                        if !value.is_empty() {
                            items.push(MenuItem::new(&value, Action::Dialog(PICK + k as u32 * 100 + 1)).checked(true));
                        }
                        app.open_menu_below(items, self.field_r[&i]);
                    }
                    _ => {
                        self.focus = Focus::Field(k);
                        let r = self.field_r.get(&i).copied();
                        if let Some(f) = self.focused_field() {
                            place(f, r, app);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    fn action(&mut self, _app: &mut App, id: u32) {
        if (PICK_BASE..PICK).contains(&id) {
            self.python = self.pythons.as_ref().and_then(|p| p.get((id - PICK_BASE) as usize)).cloned();
        } else if id >= PICK {
            let (k, n) = (((id - PICK) / 100) as usize, ((id - PICK) % 100) as usize);
            match self.generator().and_then(|g| g.fields.get(k)).map(|f| f.kind.clone()) {
                Some(FieldKind::Choice { options, .. }) => {
                    if let Some(o) = options.get(n) {
                        self.set_value(k, o.value.clone());
                    }
                }
                Some(FieldKind::Sdk { .. }) if n == 0 => self.set_value(k, String::new()),
                _ => {}
            }
        }
    }
    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        if let Some(j) = &self.job {
            if VIRTUAL_KEY(vk) == VK_ESCAPE && j.error.is_none() {
                j.cancel.cancel();
                return true;
            }
            return false;
        }
        match VIRTUAL_KEY(vk) {
            VK_UP | VK_DOWN => {
                let rows: Vec<usize> = self.rows().into_iter().filter_map(Result::ok).collect();
                if !rows.is_empty() {
                    let at = rows.iter().position(|&i| self.catalog[i].id == self.selected);
                    let n = match at {
                        Some(i) if VIRTUAL_KEY(vk) == VK_DOWN => (i + 1).min(rows.len() - 1),
                        Some(i) => i.saturating_sub(1),
                        None => 0,
                    };
                    let id = self.catalog[rows[n]].id.clone();
                    self.select(&id);
                    // Keep the row in view: headings add 28px each.
                    let mut y = 0.0;
                    for r in self.rows() {
                        match r {
                            Ok(i) if i == rows[n] => break,
                            Ok(_) => y += 24.0,
                            Err(_) => y += 28.0,
                        }
                    }
                    self.list_scroll = self.list_scroll.clamp((y + 24.0 - self.list_r.h).max(0.0), y.max(0.0));
                }
                true
            }
            VK_RETURN => {
                self.create(app);
                true
            }
            _ => {
                let hwnd = app.hwnd;
                let Some(f) = self.focused_field() else { return false };
                let before = f.text.clone();
                let used = f.key(vk, m, hwnd);
                if f.text != before {
                    self.changed();
                }
                used
            }
        }
    }
    fn char(&mut self, _app: &mut App, ch: char) -> bool {
        if self.job.is_some() {
            return false;
        }
        let used = self.focused_field().is_some_and(|f| f.char(ch));
        if used {
            self.changed();
        }
        used
    }
    fn wheel(&mut self, _app: &mut App, x: f32, _y: f32, lines: f32) {
        if x < self.list_r.r() {
            self.list_scroll = (self.list_scroll + lines * 24.0).max(0.0);
        } else {
            self.scroll = (self.scroll + lines * 36.0).max(0.0);
        }
    }
    fn poll(&mut self, app: &mut App) {
        if let Some(rx) = &self.py_rx
            && let Ok(found) = rx.try_recv()
        {
            self.py_rx = None;
            self.pythons = Some(found);
        }
        if let Some(rx) = &self.req_rx
            && let Ok((key, list)) = rx.try_recv()
        {
            self.req_rx = None;
            if key == self.requirements.0 {
                self.requirements.1 = Some(list);
            }
        }
        let mut finished = None;
        if let Some(j) = self.job.as_mut() {
            while let Ok(m) = j.rx.try_recv() {
                match m {
                    Msg::Step(s) => j.steps.push(s),
                    Msg::Line(l) => j.lines.push(l),
                    Msg::Done(r) => finished = Some((r, j.cancel.is_cancelled())),
                }
            }
        }
        match finished {
            Some((Ok(dir), _)) => {
                if self.selected == PYTHON {
                    let exe = if self.venv { venv_python(&dir) } else { self.base_python().cloned().unwrap_or_default() };
                    crate::state::set(&super::settings::interpreter_key(Some(&super::app::dunce_canonical(&dir))), &exe.display().to_string());
                }
                self.done = true;
                app.open_project_with_policy(&dir);
            }
            Some((Err(_), true)) => self.job = None,
            Some((Err(e), false)) => {
                if let Some(j) = self.job.as_mut() {
                    j.error = Some(e);
                }
            }
            None => {}
        }
    }
    fn text_cursor(&self, id: u32) -> bool {
        matches!(id, SEARCH | NAME | LOCATION)
            || (FIELD..PICK_BASE).contains(&id) && self.generator().and_then(|g| g.fields.get(((id - FIELD) / 20) as usize)).is_some_and(|f| matches!(f.kind, FieldKind::Text { .. }))
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

impl Drop for NewProjectDialog {
    fn drop(&mut self) {
        // Closing the dialog another way must not leave the generator running.
        if let Some(j) = &self.job {
            j.cancel.cancel();
        }
    }
}

/// The interpreter of a project's `.venv`.
pub fn venv_python(root: &Path) -> PathBuf {
    if cfg!(windows) { root.join(".venv").join("Scripts").join("python.exe") } else { root.join(".venv").join("bin").join("python") }
}

const WELCOME: &str = "# This is a sample Python script.\n\n# Press Shift+F10 to execute it or replace it with your code.\n# Press Double Shift to search everywhere for classes, files, tool windows, actions, and settings.\n\n\ndef print_hi(name):\n    # Use a breakpoint in the code line below to debug your script.\n    print(f'Hi, {name}')  # Press Ctrl+F8 to toggle the breakpoint.\n\n\n# Press the green button in the gutter to run the script.\nif __name__ == '__main__':\n    print_hi('Osiris')\n";

/// Creates a Python project at `dir`. A failed or cancelled attempt leaves nothing behind.
pub fn create_python(dir: &Path, o: &PythonOptions, cancel: &ide_core::CancellationToken, emit: &dyn Fn(ScaffoldEvent)) -> Result<(), String> {
    if ide_scaffold::target_taken(dir) {
        return Err(format!("{} already exists and is not empty", dir.display()));
    }
    let existed = dir.exists();
    let result = python_steps(dir, o, cancel, emit);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(dir);
        if existed {
            let _ = std::fs::create_dir(dir);
        }
    }
    result
}

fn python_steps(dir: &Path, o: &PythonOptions, cancel: &ide_core::CancellationToken, emit: &dyn Fn(ScaffoldEvent)) -> Result<(), String> {
    let step = |s: &str| emit(ScaffoldEvent::Step { text: s.into() });
    let err = |e: std::io::Error| e.to_string();
    step("Creating the project folder");
    std::fs::create_dir_all(dir).map_err(err)?;
    if o.welcome {
        std::fs::write(dir.join("main.py"), super::settings::shortcut_text(WELCOME).as_bytes()).map_err(err)?;
    }
    if o.venv {
        step("Creating the virtual environment");
        let mut args = vec!["-I", "-m", "venv", ".venv"];
        if o.inherit {
            args.push("--system-site-packages");
        }
        emit(ScaffoldEvent::Line { text: format!("{} {}", o.python.display(), args.join(" ")) });
        run(&o.python, &args, dir, cancel, emit)?;
        if !venv_python(dir).is_file() {
            return Err("The virtual environment has no Python interpreter".into());
        }
    } else {
        step("Checking the interpreter");
        run(&o.python, &["-I", "--version"], dir, cancel, emit)?;
    }
    if o.git {
        step("Creating Git repository");
        std::fs::write(dir.join(".gitignore"), ".venv/\n__pycache__/\n*.py[cod]\n.osiris/\n").map_err(err)?;
        if let Err(e) = ide_vcs::init(dir) {
            emit(ScaffoldEvent::Line { text: e.message });
        }
    }
    Ok(())
}

/// Runs a program without a console, sending its output, and kills it when cancelled.
fn run(program: &Path, args: &[&str], dir: &Path, cancel: &ide_core::CancellationToken, emit: &dyn Fn(ScaffoldEvent)) -> Result<(), String> {
    use crate::compat::CommandExt;
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    let mut child = std::process::Command::new(program)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(0x0800_0000)
        .spawn()
        .map_err(|e| format!("Cannot start {}: {e}", program.display()))?;
    let (tx, rx) = channel();
    let (out, errs) = (child.stdout.take(), child.stderr.take());
    let t2 = tx.clone();
    std::thread::spawn(move || out.into_iter().flat_map(|o| BufReader::new(o).lines().map_while(Result::ok)).for_each(|l| drop(tx.send(l))));
    std::thread::spawn(move || errs.into_iter().flat_map(|o| BufReader::new(o).lines().map_while(Result::ok)).for_each(|l| drop(t2.send(l))));
    let mut last = String::new();
    loop {
        match rx.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(l) => {
                last.clone_from(&l);
                emit(ScaffoldEvent::Line { text: l });
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(_) => {}
        }
        if cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Cancelled".into());
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err(if last.is_empty() { format!("{} failed ({status})", program.display()) } else { last }) }
}

impl App {
    /// Opens a project as Settings › System Settings › "Open project in" says; asks by default.
    pub fn open_project_with_policy(&mut self, dir: &Path) {
        if self.project.is_none() || self.project.as_deref() == Some(super::app::dunce_canonical(dir).as_path()) {
            self.open_project(dir);
            return;
        }
        match crate::state::options().general.open_project_in.as_str() {
            "new" => self.open_project_window(dir),
            "ask" => {
                let (here, other) = (dir.to_path_buf(), dir.to_path_buf());
                let name = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let remember = std::rc::Rc::new(std::cell::Cell::new(false));
                let (r1, r2, r3) = (remember.clone(), remember.clone(), remember);
                self.open_dialog(Box::new(
                    ConfirmDialog::new("Open Project", &format!("Where would you like to open the project '{name}'?"), "This Window", move |a| {
                        if r1.get() {
                            remember_policy(a, "same");
                        }
                        a.open_project(&here);
                    })
                    .extra("New Window", move |a| {
                        if r2.get() {
                            remember_policy(a, "new");
                        }
                        a.open_project_window(&other);
                    })
                    .checkbox("Don't ask again", move |on| r3.set(on)),
                ));
            }
            _ => self.open_project(dir),
        }
    }

    pub fn open_project_window(&mut self, dir: &Path) {
        if let Err(e) = super::open_workbench(dir.to_path_buf(), None) {
            self.flash(e.to_string());
        }
    }
}

fn remember_policy(app: &mut App, value: &str) {
    let store = ide_workspace::settings::SettingsStore::load(&super::settings::form::config_dir(), app.project.as_deref());
    if let Err(e) = store.set(ide_workspace::settings::SettingsScope::Global, "general.openProjectIn", value.into()) {
        app.flash(e.to_string());
    }
    crate::state::install_options(store.reload());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn python() -> Option<PathBuf> {
        super::super::settings::detect_interpreters(None).into_iter().next()
    }

    #[test]
    fn a_python_project_gets_a_working_venv_and_repository() {
        let Some(python) = python() else { return };
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("demo app");
        let o = PythonOptions { venv: true, python: python.clone(), inherit: false, welcome: true, git: true };
        let steps = std::cell::RefCell::new(vec![]);
        create_python(&dir, &o, &ide_core::CancellationToken::new(), &|e| {
            if let ScaffoldEvent::Step { text } = e {
                steps.borrow_mut().push(text);
            }
        })
        .unwrap();
        let out = std::process::Command::new(venv_python(&dir)).arg("main.py").current_dir(&dir).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "Hi, Osiris");
        let prefix = std::process::Command::new(venv_python(&dir)).args(["-c", "import sys; print(sys.prefix != sys.base_prefix)"]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&prefix.stdout).trim(), "True");
        assert!(dir.join(".git").is_dir());
        assert_eq!(steps.borrow().len(), 3);
        // The folder is taken now, and nothing of it is touched by a second attempt.
        assert!(create_python(&dir, &o, &ide_core::CancellationToken::new(), &|_| {}).is_err());
        assert!(dir.join("main.py").is_file());
        // A failure and a cancellation leave no folder behind.
        let bad = tmp.path().join("bad");
        assert!(create_python(&bad, &PythonOptions { python: "osiris-no-python".into(), ..o.clone() }, &ide_core::CancellationToken::new(), &|_| {}).is_err());
        let stop = ide_core::CancellationToken::new();
        stop.cancel();
        assert!(create_python(&bad, &o, &stop, &|_| {}).is_err());
        assert!(!bad.exists());
    }
}
