//! The page tree and the declarative option pages of Settings (OpenIDEA's `OptionsPage`).
//! Values are read from and written to `settings.toml` through `SettingsStore`
//! (global: `%APPDATA%\Osiris`, project: `<root>\.osiris`), staged until OK / Apply.

use super::spec::{Opt, Page};
use crate::state;
use crate::win::app::{App, Hit};
use crate::win::gfx::{Align, Font, R};
use crate::win::ui::TextField;
use ide_workspace::settings::{SettingsScope, SettingsStore};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_UP};

/// Hit ids. Options: `OPT + index * 4 + part`; menu choices: `PICK + index * 100 + choice`.
pub const MASTER: u32 = 4990;
pub const SCOPE_GLOBAL: u32 = 4991;
pub const SCOPE_PROJECT: u32 = 4992;
pub const CRUMB: u32 = 4993;
pub const OPT: u32 = 10000;
pub const NODE: u32 = 20000;
pub const LINK: u32 = 22000;
pub const PICK: u32 = 30000;

/// Options the existing native code reads from `state.ini`: (settings.toml key, state key, kind).
/// Reads prefer the state value; Apply writes both.
const ALIASES: &[(&str, &str, Kind)] = &[
    ("editor.fontSize", "editor.size", Kind::Num),
    ("editor.tabSize", "editor.tab_size", Kind::Num),
    ("editor.showWhitespace", "editor.whitespace", Kind::Bool),
    ("editor.completion.autoPopup", "editor.autopopup", Kind::Bool),
    ("general.reopenLastProject", "startup.reopen", Kind::Bool),
    ("general.confirmExit", "exit.confirm", Kind::Bool),

    ("general.autoCheckUpdates", "update.auto", Kind::Bool),
    ("vcs.git.executable", "git.path", Kind::Str),
    ("terminal.shellPath", "terminal.shell", Kind::Str),
];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Num,
    Bool,
    Str,
}

/// Whether a `state.ini` key is edited through an option page.
pub fn owns_state_key(key: &str) -> bool {
    ALIASES.iter().any(|a| a.1 == key)
}

/// A node of the page tree: a page or a group folder.
pub struct Node {
    pub key: String,
    pub title: &'static str,
    pub page: Option<&'static Page>,
    pub children: Vec<usize>,
    pub order: i32,
}

pub const GROUP_DESCRIPTIONS: &[(&str, &str)] = &[
    ("Appearance & Behavior", "Customize IDE appearance and behavior: change themes and font size, configure system settings and notifications."),
    ("Editor", "Configure code editing: completion, folding, tabs, fonts, colors, code style and inspections."),
    ("Build, Execution, Deployment", "Configure build tools, run configurations, debugger and deployment."),
    ("Languages & Frameworks", "Configure language servers, interpreters, SDKs and framework support."),
    ("Python", "Configure the project interpreter and its packages, every interpreter the IDE knows, and Ruff."),
    ("Agents", "Install coding agents and configure how they launch, chat and connect to the IDE."),
    ("MCP", "Configure external MCP servers for agents and Osiris's built-in IDE MCP server."),
    ("Tools", "Configure external tools, terminal, database and other integrations."),
    ("Version Control", "Configure the settings related to version control used in your project"),
];

/// Builds OpenIDEA's tree: a dotted id nests under the page with its longest registered
/// prefix, otherwise under its group folder, otherwise at the top level. Returns (nodes, roots).
pub fn build_tree() -> (Vec<Node>, Vec<usize>) {
    let list: Vec<&'static Page> = super::spec::pages().collect();
    let ids: HashMap<&str, usize> = list.iter().enumerate().map(|(i, p)| (p.id, i)).collect();
    let mut nodes: Vec<Node> = list.iter().map(|p| Node { key: p.id.to_string(), title: p.title, page: Some(p), children: vec![], order: p.order }).collect();
    let mut roots = vec![];
    let mut groups: HashMap<&str, usize> = HashMap::new();
    for (i, p) in list.iter().enumerate() {
        let mut parent = None;
        let mut end = p.id.len();
        while let Some(dot) = p.id[..end].rfind('.') {
            if let Some(&j) = ids.get(&p.id[..dot]) {
                parent = Some(j);
                break;
            }
            end = dot;
        }
        if let Some(j) = parent {
            nodes[j].children.push(i);
        } else if !p.group.is_empty() {
            let g = *groups.entry(p.group).or_insert_with(|| {
                nodes.push(Node { key: format!("group:{}", p.group), title: p.group, page: None, children: vec![], order: p.order });
                roots.push(nodes.len() - 1);
                nodes.len() - 1
            });
            nodes[g].order = nodes[g].order.min(p.order);
            nodes[g].children.push(i);
        } else {
            roots.push(i);
        }
    }
    let key = |n: &Node| (n.order, n.title.to_lowercase());
    roots.sort_by_key(|&i| key(&nodes[i]));
    for i in 0..nodes.len() {
        let mut c = std::mem::take(&mut nodes[i].children);
        c.sort_by_key(|&j| key(&nodes[j]));
        nodes[i].children = c;
    }
    (nodes, roots)
}

/// Search texts of a page: its title, group, keywords and every option label.
pub fn page_matches(p: &Page, q: &str) -> bool {
    fn opts(o: &[Opt], q: &str) -> bool {
        o.iter().any(|o| {
            o.label().to_lowercase().contains(q)
                || matches!(o, Opt::Select { options, .. } if options.iter().any(|(_, l)| l.to_lowercase().contains(q)))
                || opts(o.children(), q)
        })
    }
    p.title.to_lowercase().contains(q)
        || p.group.to_lowercase().contains(q)
        || p.keywords.iter().any(|k| k.to_lowercase().contains(q))
        || p.master.is_some_and(|m| m.1.to_lowercase().contains(q))
        || p.sections.iter().any(|s| s.title.to_lowercase().contains(q) || opts(s.opts, q))
}

/// One laid-out row of a page.
enum Row {
    Section(&'static str),
    Opt { opt: &'static Opt, depth: usize, gates: Vec<&'static str> },
}

fn rows(page: &Page) -> Vec<Row> {
    fn walk(out: &mut Vec<Row>, opts: &'static [Opt], depth: usize, gates: &[&'static str]) {
        for o in opts {
            out.push(Row::Opt { opt: o, depth, gates: gates.to_vec() });
            if let Opt::Toggle { key, children, .. } = o
                && !children.is_empty()
            {
                let mut g = gates.to_vec();
                g.push(key);
                walk(out, children, depth + 1, &g);
            }
        }
    }
    let mut out = vec![];
    for s in page.sections {
        out.push(Row::Section(s.title));
        walk(&mut out, s.opts, if s.title.is_empty() { 0 } else { 1 }, &[]);
    }
    out
}

/// The option rows only (the index used by hit ids).
fn opt_at(page: &Page, idx: usize) -> Option<&'static Opt> {
    rows(page).into_iter().filter_map(|r| if let Row::Opt { opt, .. } = r { Some(opt) } else { None }).nth(idx)
}

fn scope_ix(s: SettingsScope) -> usize {
    (s == SettingsScope::Project) as usize
}

fn lookup<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    key.split('.').try_fold(v, |v, k| v.get(k))
}

pub fn config_dir() -> PathBuf {
    state::data_dir().unwrap_or_else(std::env::temp_dir)
}

pub struct Form {
    store: SettingsStore,
    has_project: bool,
    /// [global layer, effective with the project layer], as JSON.
    values: [Value; 2],
    staged: Vec<(SettingsScope, &'static str, Value)>,
    invalid: HashMap<(usize,&'static str),String>,
    fields: HashMap<(usize, &'static str), TextField>,
    field_r: HashMap<&'static str, R>,
    combo_r: HashMap<usize, R>,
    pub focus: Option<&'static str>,
    scopes: HashMap<&'static str, SettingsScope>,
    pub scroll: f32,
    heights: HashMap<(usize, u32), f32>,
    content_h: f32,
    view_h: f32,
}

/// Changes one global setting outside the dialog.
pub fn set_global(project: Option<&Path>, key: &'static str, v: Value) -> Result<(), String> {
    let mut store = SettingsStore::load(&config_dir(), project);
    store.set(SettingsScope::Global, key, v).map_err(|e| e.to_string())?;
    state::install_options(store.effective());
    Ok(())
}

impl Form {
    pub fn new(project: Option<&Path>) -> Self {
        Self::with_dir(&config_dir(), project)
    }

    pub(super) fn with_dir(dir: &Path, project: Option<&Path>) -> Self {
        let store = SettingsStore::load(dir, project);
        let mut f = Self {
            store,
            has_project: project.is_some(),
            values: [Value::Null, Value::Null],
            staged: vec![],
            invalid: HashMap::new(),
            fields: HashMap::new(),
            field_r: HashMap::new(),
            combo_r: HashMap::new(),
            focus: None,
            scopes: HashMap::new(),
            scroll: 0.0,
            heights: HashMap::new(),
            content_h: 0.0,
            view_h: 0.0,
        };
        f.reload();
        f
    }

    fn reload(&mut self) {
        self.values = [
            serde_json::to_value(self.store.layer(SettingsScope::Global)).unwrap_or(Value::Null),
            serde_json::to_value(self.store.reload()).unwrap_or(Value::Null),
        ];
    }

    pub fn dirty(&self) -> bool {
        !self.staged.is_empty() || !self.invalid.is_empty()
    }

    pub fn scope(&self, page: &Page) -> SettingsScope {
        if !page.project_scope || !self.has_project {
            return SettingsScope::Global;
        }
        *self.scopes.get(page.id).unwrap_or(if page.default_project { &SettingsScope::Project } else { &SettingsScope::Global })
    }

    pub fn set_scope(&mut self, page: &'static Page, s: SettingsScope) {
        self.scopes.insert(page.id, s);
        self.focus = None;
    }

    pub fn get(&self, scope: SettingsScope, key: &str) -> Value {
        if let Some((_, _, v)) = self.staged.iter().rev().find(|(s, k, _)| *s == scope && *k == key) {
            return v.clone();
        }
        if scope == SettingsScope::Global
            && let Some((_, sk, kind)) = ALIASES.iter().find(|a| a.0 == key)
            && let Some(v) = state::get(sk)
        {
            return match kind {
                Kind::Bool => Value::Bool(v == "1"),
                Kind::Num => match v.parse::<i64>() {
                    Ok(n) => Value::from(n),
                    Err(_) => v.parse::<f64>().ok().and_then(serde_json::Number::from_f64).map(Value::Number).unwrap_or(Value::Null),
                },
                Kind::Str => Value::String(v),
            };
        }
        lookup(&self.values[scope_ix(scope)], key).cloned().unwrap_or(Value::Null)
    }

    fn get_bool(&self, scope: SettingsScope, key: &str) -> bool {
        self.get(scope, key).as_bool().unwrap_or(false)
    }

    pub(super) fn stage(&mut self, scope: SettingsScope, key: &'static str, v: Value) {
        self.staged.retain(|(s, k, _)| !(*s == scope && *k == key));
        self.staged.push((scope, key, v));
    }

    /// Writes the staged values. Returns the error of each value the backend refused.
    pub fn apply(&mut self) -> Vec<String> {
        if !self.invalid.is_empty() {return self.invalid.values().cloned().collect();}
        let mut errors = vec![];
        for (scope, key, v) in std::mem::take(&mut self.staged) {
            if let Err(e) = self.store.set(scope, key, v.clone()) {
                self.stage(scope, key, v);
                errors.push(format!("{key}: {e}"));
                continue;
            }
            if scope == SettingsScope::Global
                && let Some((_, sk, kind)) = ALIASES.iter().find(|a| a.0 == key)
            {
                let s = match (kind, &v) {
                    (Kind::Bool, Value::Bool(b)) => (if *b { "1" } else { "0" }).to_string(),
                    (Kind::Num, Value::Number(n)) => n.to_string(),
                    (Kind::Str, Value::String(v)) => v.clone(),
                    _ => String::new(),
                };
                state::set(sk, &s);
            }
        }
        self.reload();
        self.fields.clear();
        state::install_options(self.store.effective());
        errors
    }

    fn text_of(&self, scope: SettingsScope, o: &Opt) -> String {
        let v = self.get(scope, o.key().unwrap_or(""));
        match (o, &v) {
            (_, Value::Null) => String::new(),
            (Opt::List { .. }, Value::Array(a)) => a.iter().map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).collect::<Vec<_>>().join("; "),
            (_, Value::String(s)) => s.clone(),
            (_, v) => v.to_string(),
        }
    }

    /// Stages a text field's value after an edit.
    fn commit_field(&mut self, page: &'static Page, key: &'static str) {
        let scope = self.scope(page);
        let Some(f) = self.fields.get(&(scope_ix(scope), key)) else { return };
        let text = f.text.trim().to_string();
        let Some(o) = rows(page).into_iter().find_map(|r| match r {
            Row::Opt { opt, .. } if opt.key() == Some(key) => Some(opt),
            _ => None,
        }) else {
            return;
        };
        let v = match o {
            Opt::Number { min, max, integer, .. } => {
                let id = (scope_ix(scope),key);
                let Some(n) = text.parse::<f64>().ok().filter(|n|n.is_finite()) else {
                    self.invalid.insert(id,format!("{key}: enter a valid number"));
                    return;
                };
                self.invalid.remove(&id);
                let n = n.clamp(*min, *max);
                if *integer { Value::from(n.round() as i64) } else { serde_json::Number::from_f64(n).map(Value::Number).unwrap_or(Value::Null) }
            }
            Opt::List { .. } => Value::Array(text.split(';').map(str::trim).filter(|s| !s.is_empty()).map(|s| Value::String(s.into())).collect()),
            _ => {
                // Optional strings stored as null stay null when emptied.
                if text.is_empty() && self.get(scope, key).is_null() { Value::Null } else { Value::String(text) }
            }
        };
        self.stage(scope, key, v);
    }

    // ---------------------------------------------------------------- paint

    /// Paints the page header (breadcrumb, scope switch, scope note); returns the y below it.
    pub fn paint_header(&mut self, app: &mut App, page: Option<&'static Page>, crumbs: &[&'static str], r: R) -> f32 {
        let t = app.theme;
        let mut x = r.x;
        for (i, c) in crumbs.iter().enumerate() {
            let last = i + 1 == crumbs.len();
            let w = app.gfx.measure(c, Font::Ui13Bold);
            let cr = R::new(x, r.y, w + 2.0, 28.0);
            let hit = Hit::Dialog(CRUMB + i as u32);
            let col = if !last && app.is_hover(hit) { t.link } else { t.fg_strong };
            app.gfx.text(c, cr, Font::Ui13Bold, col, Align::Left);
            if !last {
                app.hit(cr, hit);
                app.gfx.icon(crate::icons::CHEVRON_RIGHT, t.dark, x + w + 4.0, r.y + 8.0, 12.0);
            }
            x += w + 20.0;
        }
        let mut y = r.y + 30.0;
        let Some(page) = page else { return y };
        let scope = self.scope(page);
        if page.project_scope && self.has_project {
            // Global | This project, left of the back / forward arrows.
            let labels = [("Global", SCOPE_GLOBAL, SettingsScope::Global), ("This project", SCOPE_PROJECT, SettingsScope::Project)];
            let ws: Vec<f32> = labels.iter().map(|l| app.gfx.measure(l.0, Font::Ui12) + 20.0).collect();
            let total: f32 = ws.iter().sum::<f32>() + 4.0;
            let sr = R::new(r.r() - 62.0 - total, r.y + 2.0, total, 24.0);
            app.gfx.fill_round(sr, 4.0, t.island);
            app.gfx.stroke_round(sr, 4.0, t.border_popup, 1.0);
            let mut bx = sr.x + 2.0;
            for (i, (label, id, s)) in labels.iter().enumerate() {
                let br = R::new(bx, sr.y + 2.0, ws[i], 20.0);
                if scope == *s {
                    app.gfx.fill_round(br, 3.0, t.tree_selected);
                } else if app.is_hover(Hit::Dialog(*id)) {
                    app.gfx.fill_round(br, 3.0, t.toolbar_hover);
                }
                app.gfx.text(label, br, Font::Ui12, if scope == *s { t.fg_strong } else { t.fg }, Align::Center);
                app.hit(br, Hit::Dialog(*id));
                bx += ws[i];
            }
            let note = if scope == SettingsScope::Project {
                Some("Saved to .osiris/settings.toml in this project; overrides the global value.")
            } else if page.default_project {
                Some("Saved to the global settings: used by new projects and by projects without their own value.")
            } else {
                None
            };
            if let Some(n) = note {
                app.gfx.icon(crate::icons::INFO, t.dark, r.x, y + 1.0, 14.0);
                app.gfx.text(n, R::new(r.x + 20.0, y - 3.0, r.w - 20.0, 22.0), Font::Ui12, t.fg_muted, Align::Left);
                y += 24.0;
            }
        }
        y + 6.0
    }

    /// A group folder's page: its description and links to its children.
    pub fn paint_group(&mut self, app: &mut App, title: &str, children: &[(usize, &'static str)], r: R) {
        let t = app.theme;
        let mut y = r.y;
        if let Some((_, d)) = GROUP_DESCRIPTIONS.iter().find(|g| g.0 == title) {
            y += app.gfx.paragraph(d, R::new(r.x, y, r.w, 20.0), Font::Ui13, t.fg) + 14.0;
        }
        for (node, label) in children {
            let w = app.gfx.measure(label, Font::Ui13);
            let lr = R::new(r.x, y, w + 2.0, 20.0);
            let hit = Hit::Dialog(LINK + *node as u32);
            app.gfx.text(label, lr, Font::Ui13, t.link, Align::Left);
            if app.is_hover(hit) {
                app.gfx.fill(R::new(lr.x, lr.b() - 3.0, w, 1.0), t.link);
            }
            app.hit(lr, hit);
            y += 22.0;
        }
    }

    /// Paints the option sections from `y` (already scrolled) inside `clip`; returns the content height.
    pub fn paint_options(&mut self, app: &mut App, page: &'static Page, x: f32, y0: f32, w: f32, clip: R) -> f32 {
        let t = app.theme;
        let scope = self.scope(page);
        let si = scope_ix(scope);
        let mut y = y0;
        let mut master_on = true;
        if let Some((key, label, hint)) = page.master {
            master_on = self.get_bool(scope, key);
            self.check(app, x, y, label, master_on, true, Hit::Dialog(MASTER));
            y += 26.0;
            if !hint.is_empty() {
                y += self.para(app, hint, R::new(x + 22.0, y, w - 22.0, 18.0), clip) + 4.0;
            }
            y += 14.0;
        }
        let rows = rows(page);
        // Label column: fit-content(45%) of the widest label of the page.
        let label_w = rows
            .iter()
            .filter_map(|r| match r {
                Row::Opt { opt, depth, .. } if !matches!(opt, Opt::Toggle { .. } | Opt::Note { .. }) => Some(app.gfx.measure(opt.label(), Font::Ui13) + *depth as f32 * 22.0),
                _ => None,
            })
            .fold(0.0f32, f32::max)
            .min(w * 0.45)
            + 12.0;
        let mut idx = 0usize;
        let mut first = true;
        for row in rows {
            match row {
                Row::Section(title) => {
                    if !first {
                        y += 18.0;
                    }
                    first = false;
                    if !title.is_empty() {
                        let tw = app.gfx.measure(title, Font::Ui13);
                        app.gfx.text(title, R::new(x, y, tw + 2.0, 22.0), Font::Ui13, t.fg_strong, Align::Left);
                        app.gfx.fill(R::new(x + tw + 8.0, y + 11.0, (w - tw - 8.0).max(0.0), 1.0), t.border);
                        y += 28.0;
                    }
                }
                Row::Opt { opt, depth, gates } => {
                    let i = idx;
                    idx += 1;
                    let enabled = master_on && gates.iter().all(|g| self.get_bool(scope, g));
                    let ox = x + depth as f32 * 22.0;
                    let ow = w - depth as f32 * 22.0;
                    let visible = y < clip.b() && y + 80.0 > clip.y;
                    let hit = Hit::Dialog(OPT + i as u32 * 4);
                    match opt {
                        Opt::Note { text } => {
                            y += self.para(app, *text, R::new(ox, y + 2.0, ow, 18.0), clip) + 8.0;
                        }
                        Opt::Toggle { key, label, hint, .. } => {
                            let on = self.get_bool(scope, key);
                            if visible {
                                self.check(app, ox, y, label, on, enabled, hit);
                            }
                            y += 26.0;
                            if !hint.is_empty() {
                                y += self.para(app, *hint, R::new(ox + 22.0, y - 2.0, ow - 22.0, 18.0), clip) + 4.0;
                            }
                            y += 2.0;
                        }
                        _ => {
                            let key = opt.key().unwrap_or("");
                            app.gfx.text(opt.label(), R::new(ox, y, label_w - depth as f32 * 22.0, 28.0), Font::Ui13, if enabled { t.fg_strong } else { t.fg_faint }, Align::Left);
                            let cx = x + label_w;
                            let cw = (x + w - cx).max(80.0);
                            match opt {
                                Opt::Select { options, .. } => {
                                    let cur = self.get(scope, key);
                                    let cur_s = match &cur {
                                        Value::String(s) => s.clone(),
                                        Value::Null => String::new(),
                                        v => v.to_string(),
                                    };
                                    let shown = options.iter().find(|(v, _)| *v == cur_s).map(|(_, l)| *l).unwrap_or(if cur_s.is_empty() { "" } else { cur_s.as_str() }).to_string();
                                    let widest = options.iter().map(|(_, l)| app.gfx.measure(l, Font::Ui13)).fold(0.0f32, f32::max);
                                    let r = R::new(cx, y, (widest + 44.0).clamp(140.0, 512.0).min(cw), 28.0);
                                    self.combo_r.insert(i, r);
                                    if visible {
                                        if enabled {
                                            app.ui_combo(r, &shown, hit);
                                        } else {
                                            disabled_box(app, r, &shown);
                                        }
                                    }
                                }
                                _ => {
                                    let fw = match opt {
                                        Opt::Number { .. } => 100.0,
                                        Opt::Path { .. } => (cw - 32.0).min(512.0),
                                        _ => cw.min(512.0),
                                    };
                                    let r = R::new(cx, y, fw, 28.0);
                                    self.field_r.insert(key, r);
                                    if !self.fields.contains_key(&(si, key)) {
                                        let ph = match opt {
                                            Opt::Text { placeholder, .. } | Opt::List { placeholder, .. } | Opt::Path { placeholder, .. } => *placeholder,
                                            _ => "",
                                        };
                                        let text = self.text_of(scope, opt);
                                        self.fields.insert((si, key), TextField::new(text).placeholder(ph));
                                    }
                                    if visible {
                                        let focused = self.focus == Some(key);
                                        let f = self.fields.get_mut(&(si, key)).unwrap();
                                        if enabled {
                                            app.ui_field(f, r, focused, hit);
                                        } else {
                                            let s = f.text.clone();
                                            disabled_box(app, r, &s);
                                        }
                                        if let Opt::Number { unit, .. } = opt
                                            && !unit.is_empty()
                                        {
                                            app.gfx.text(unit, R::new(r.r() + 8.0, y, 120.0, 28.0), Font::Ui13, t.fg_muted, Align::Left);
                                        }
                                        if let Opt::Path { .. } = opt {
                                            let br = R::new(r.r() + 6.0, y + 2.0, 24.0, 24.0);
                                            let bh = Hit::Dialog(OPT + i as u32 * 4 + 1);
                                            if enabled && app.is_hover(bh) {
                                                app.gfx.fill_round(br, 4.0, t.toolbar_hover);
                                            }
                                            app.gfx.icon(crate::icons::FOLDER, t.dark, br.x + 4.0, br.y + 4.0, 16.0);
                                            if enabled {
                                                app.dialog_control(bh, br, crate::win::dialog_focus::Kind::Button);
                                                app.dialog_ring(bh, br, 4.0);
                                                app.hit(br, bh);
                                            }
                                        }
                                    }
                                }
                            }
                            y += 32.0;
                            if !opt.hint().is_empty() {
                                y += self.para(app, opt.hint(), R::new(cx, y - 3.0, (x + w - cx).max(120.0), 18.0), clip) + 4.0;
                            }
                        }
                    }
                }
            }
        }
        let _ = clip;
        y - y0 + 16.0
    }

    /// Records the scrolled content's height and the viewport's, and clamps the scroll.
    pub fn set_extent(&mut self, content: f32, view: f32) {
        self.content_h = content;
        self.view_h = view;
        self.scroll = self.scroll.clamp(0.0, (content - view).max(0.0));
    }

    pub fn wheel(&mut self, lines: f32) {
        self.scroll = (self.scroll + lines * 40.0).clamp(0.0, (self.content_h - self.view_h).max(0.0));
    }

    /// A muted wrapped paragraph; off-screen ones reuse their measured height.
    fn para(&mut self, app: &mut App, text: &'static str, r: R, clip: R) -> f32 {
        let key = (text.as_ptr() as usize, r.w as u32);
        if let Some(&h) = self.heights.get(&key)
            && (r.y > clip.b() || r.y + h < clip.y)
        {
            return h;
        }
        let h = app.gfx.paragraph(&super::shortcut_text(text), r, Font::Ui12, app.theme.fg_muted);
        self.heights.insert(key, h);
        h
    }

    fn check(&self, app: &mut App, x: f32, y: f32, label: &str, on: bool, enabled: bool, hit: Hit) {
        if enabled {
            app.ui_checkbox(x, y, label, on, hit);
            return;
        }
        let t = app.theme;
        let b = R::new(x, y + 4.0, 16.0, 16.0);
        app.gfx.fill_round(b, 3.0, if on { t.fg_faint } else { t.input_bg });
        app.gfx.stroke_round(b, 3.0, t.border, 1.0);
        app.gfx.text(label, R::new(x + 22.0, y, 2000.0, 24.0), Font::Ui13, t.fg_faint, Align::Left);
    }

    // ---------------------------------------------------------------- input

    /// Handles a click on an option of `page`. Returns true when handled.
    pub fn click(&mut self, app: &mut App, page: &'static Page, id: u32, x: f32, y: f32, clicks: u32) -> bool {
        let scope = self.scope(page);
        if id == MASTER {
            self.focus = None;
            if let Some((key, ..)) = page.master {
                let v = !self.get_bool(scope, key);
                self.stage(scope, key, Value::Bool(v));
            }
            return true;
        }
        if id == SCOPE_GLOBAL || id == SCOPE_PROJECT {
            self.set_scope(page, if id == SCOPE_GLOBAL { SettingsScope::Global } else { SettingsScope::Project });
            return true;
        }
        if !(OPT..NODE).contains(&id) {
            return false;
        }
        let i = ((id - OPT) / 4) as usize;
        let part = (id - OPT) % 4;
        let Some(o) = opt_at(page, i) else { return true };
        let key = o.key().unwrap_or("");
        match (o, part) {
            (Opt::Toggle { .. }, _) => {
                let v = !self.get_bool(scope, key);
                self.stage(scope, key, Value::Bool(v));
                self.focus = None;
            }
            (Opt::Select { options, .. }, _) => {
                let cur = self.get(scope, key);
                let cur_s = cur.as_str().map(str::to_string).unwrap_or_else(|| cur.to_string());
                let items = options
                    .iter()
                    .enumerate()
                    .map(|(k, (v, l))| crate::win::menu::MenuItem::new(*l, crate::win::menu::Action::Dialog(PICK + i as u32 * 100 + k as u32)).checked(*v == cur_s))
                    .collect();
                let r = self.combo_r.get(&i).copied().unwrap_or(R::new(x, y, 160.0, 28.0));
                app.open_menu_below(items, r);
                self.focus = None;
            }
            (Opt::Path { folder, .. }, 1) => {
                self.focus = None;
                if let Some(p) = crate::win::sys::pick(app.hwnd, *folder) {
                    let si = scope_ix(scope);
                    if let Some(f) = self.fields.get_mut(&(si, key)) {
                        f.set(p.display().to_string());
                    }
                    self.commit_field(page, key);
                }
            }
            (_, _) => {
                self.focus = Some(key);
                let si = scope_ix(scope);
                if let (Some(f), Some(r)) = (self.fields.get_mut(&(si, key)), self.field_r.get(key).copied()) {
                    f.click(app, r, x, y, crate::win::input::mods().shift, clicks);
                }
            }
        }
        true
    }

    /// Whether an option hit is a text field (for the I-beam cursor).
    pub fn is_text(&self, page: Option<&'static Page>, id: u32) -> bool {
        let Some(page) = page else { return false };
        (id - OPT) % 4 == 0 && matches!(opt_at(page, ((id - OPT) / 4) as usize), Some(Opt::Text { .. } | Opt::Number { .. } | Opt::List { .. } | Opt::Path { .. }))
    }

    /// A choice picked from a Select menu.
    pub fn action(&mut self, page: &'static Page, id: u32) -> bool {
        if id < PICK {
            return false;
        }
        let i = ((id - PICK) / 100) as usize;
        let k = ((id - PICK) % 100) as usize;
        let scope = self.scope(page);
        if let Some(Opt::Select { key, options, .. }) = opt_at(page, i)
            && let Some((v, _)) = options.get(k)
        {
            let cur = self.get(scope, key);
            let val = match cur {
                Value::Number(_) | Value::Bool(_) => serde_json::from_str(v).unwrap_or_else(|_| Value::String(v.to_string())),
                _ => Value::String(v.to_string()),
            };
            self.stage(scope, key, val);
        }
        true
    }

    /// Step from the last valid value, even while the field contains an invalid draft.
    fn step_number(&mut self, page: &'static Page, key: &'static str, up: bool) -> bool {
        let Some((min, max)) = rows(page).into_iter().find_map(|row| match row {
            Row::Opt { opt: Opt::Number { key: k, min, max, .. }, .. } if *k == key => Some((*min, *max)),
            _ => None,
        }) else { return false };
        let step = match key {
            "terminal.lineHeight" | "terminal.columnWidth" => 0.1,
            "debugger.valueTooltipDelay" => 100.0,
            "run.terminationTimeoutMs" => 500.0,
            "files.localHistoryMaxMb" => 64.0,
            _ => 1.0,
        };
        let scope = self.scope(page);
        let value = self.get(scope, key).as_f64().unwrap_or(min);
        let next = value + if up { step } else { -step };
        let next = ((next * 10000.0).round() / 10000.0).clamp(min, max);
        let Some(field) = self.fields.get_mut(&(scope_ix(scope), key)) else { return false };
        field.set(next.to_string());
        self.commit_field(page, key);
        true
    }

    pub fn key(&mut self, app: &mut App, page: &'static Page, vk: u16, m: &crate::win::input::Mods) -> bool {
        let Some(key) = self.focus else { return false };
        if (vk == VK_UP.0 || vk == VK_DOWN.0) && self.step_number(page, key, vk == VK_UP.0) {
            return true;
        }
        let si = scope_ix(self.scope(page));
        let Some(f) = self.fields.get_mut(&(si, key)) else { return false };
        let before = f.text.clone();
        let handled = f.key(vk, m, app.hwnd);
        if f.text != before {
            self.commit_field(page, key);
        }
        handled
    }

    pub fn char(&mut self, page: &'static Page, ch: char) -> bool {
        let Some(key) = self.focus else { return false };
        let si = scope_ix(self.scope(page));
        let Some(f) = self.fields.get_mut(&(si, key)) else { return false };
        let handled = f.char(ch);
        self.commit_field(page, key);
        handled
    }
}

fn disabled_box(app: &mut App, r: R, text: &str) {
    let t = app.theme;
    app.gfx.fill_round(r, 4.0, t.island);
    app.gfx.stroke_round(r, 4.0, t.border, 1.0);
    app.gfx.text(text, R::new(r.x + 8.0, r.y, r.w - 16.0, r.h), Font::Ui13, t.fg_faint, Align::Left);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_page_is_in_the_tree_once() {
        let (nodes, roots) = build_tree();
        let mut seen = HashSet::new();
        fn walk(nodes: &[Node], i: usize, seen: &mut HashSet<String>) {
            assert!(seen.insert(nodes[i].key.clone()), "{} twice", nodes[i].key);
            for &c in &nodes[i].children {
                walk(nodes, c, seen);
            }
        }
        for &r in &roots {
            walk(&nodes, r, &mut seen);
        }
        assert_eq!(seen.len(), nodes.len());
        let ids: Vec<&str> = super::super::spec::pages().map(|p| p.id).collect();
        assert_eq!(ids.len(), ids.iter().collect::<HashSet<_>>().len(), "duplicate page ids");
    }

    /// Every option key is a real `settings.toml` key: setting it to its current value succeeds.
    #[test]
    fn changed_values_survive_reload() {
        use SettingsScope::Global;
        let mut failures = Vec::new();
        let mut report = String::from("page\tkey\tchecks\n");
        for page in super::super::spec::pages() {
            let tmp = tempfile::tempdir().unwrap();
            let mut f = Form::with_dir(tmp.path(), None);
            let mut cases = vec![];
            if let Some((k,_,_)) = page.master {
                cases.push((k, vec![Value::Bool(!f.get_bool(Global,k))]));
            }
            for (i, o) in rows(page).into_iter().filter_map(|r| match r {Row::Opt{opt,..}=>Some(opt),_=>None}).enumerate() {
                let Some(k) = o.key() else {continue};
                let values = match o {
                    Opt::Toggle{..} => vec![Value::Bool(!f.get_bool(Global,k))],
                    Opt::Select{options,..} => (0..options.len()).map(|j| {
                        f.action(page,PICK+i as u32*100+j as u32);
                        f.get(Global,k)
                    }).collect(),
                    Opt::Number{min,max,integer,..} => [*min,*max].into_iter().map(|n|
                        if *integer {Value::from(n as i64)} else {Value::from(n)}).collect(),
                    Opt::List{..} => vec![serde_json::json!(["abc","xyz"])],
                    _ => vec![Value::from("example")],
                };
                cases.push((k,values));
            }
            for (key,values) in cases {
                report.push_str(&format!("{}\t{}\t{}\n",page.id,key,values.len()));
                for v in values {
                    let result = f.store.set(Global,key,v.clone());
                    let saved = serde_json::to_value(f.store.reload()).unwrap();
                    let got = lookup(&saved,key);
                    if result.is_err() || !(got==Some(&v) || v.as_f64().is_some_and(|n|
                        got.and_then(Value::as_f64).is_some_and(|x|(n-x).abs()<0.0001))) {
                        failures.push(format!("{key} {v}: {:?} => {got:?}",result.err()));
                    }
                }
            }
        }
        if let Some(path)=std::env::var_os("OSIRIS_SETTINGS_REPORT") {std::fs::write(path,report).unwrap();}
        assert!(failures.is_empty(),"{}",failures.join("\n"));
    }

    #[test]
    fn apply_changes_editor_behavior_and_respects_scope() {
        use crate::model::editor::Document;
        let dir=tempfile::tempdir().unwrap();
        let root=tempfile::tempdir().unwrap();
        let mut f=Form::with_dir(dir.path(),Some(root.path()));
        f.stage(SettingsScope::Global,"editor.smartKeys.pairQuotes",false.into());
        f.stage(SettingsScope::Project,"editor.insertSpaces",false.into());
        f.stage(SettingsScope::Global,"editor.smartKeys.smartHome",false.into());
        f.stage(SettingsScope::Global,"editor.smartKeys.pairBrackets",false.into());
        f.stage(SettingsScope::Global,"editor.smartKeys.smartIndent",false.into());
        f.stage(SettingsScope::Global,"files.autoSave",false.into());
        f.stage(SettingsScope::Global,"files.syncOnFocus",true.into());
        assert!(state::options().editor.smart_keys.pair_quotes);
        assert_eq!(f.apply(),Vec::<String>::new());
        assert_eq!(state::default_indent(),"\t");
        assert!(!state::options().files.auto_save && state::options().files.sync_on_focus);
        let mut d=Document::empty();
        d.type_char('"');
        d.type_char('(');
        d.newline();
        assert_eq!(d.rope.to_string(),"\"(\n");
        let mut d=Document::from_text(None,"  test");
        d.doc_end(false);
        d.home(false);
        assert_eq!(d.caret,0);
        f.stage(SettingsScope::Global,"editor.tabSize","invalid".into());
        assert!(!f.apply().is_empty() && f.dirty());
    }

    #[test]
    fn every_option_key_is_accepted_by_the_backend() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::load(dir.path(), None);
        let defaults = serde_json::to_value(store.effective()).unwrap();
        let mut bad = vec![];
        for p in super::super::spec::pages() {
            let mut keys: Vec<&str> = p.master.iter().map(|m| m.0).collect();
            for r in rows(p) {
                if let Row::Opt { opt, .. } = r
                    && let Some(k) = opt.key()
                {
                    keys.push(k);
                }
            }
            for k in keys {
                // A key missing from the defaults is an optional value (None): it must still
                // accept some value, or the backend does not know it.
                let ok = match lookup(&defaults, k) {
                    Some(v) => store.set(SettingsScope::Global, k, v.clone()).is_ok(),
                    None => [Value::String(String::new()), Value::Bool(false), Value::from(0), Value::Array(vec![])]
                        .into_iter()
                        .any(|v| store.set(SettingsScope::Global, k, v).is_ok()),
                };
                if !ok {
                    bad.push(format!("{} › {k}", p.id));
                }
            }
        }
        assert!(bad.is_empty(), "rejected keys:\n{}", bad.join("\n"));
    }

    #[test]
    fn select_values_match_the_backend_values() {
        // A select whose stored default is not one of its options shows a raw value.
        let dir = tempfile::tempdir().unwrap();
        let defaults = serde_json::to_value(SettingsStore::load(dir.path(), None).effective()).unwrap();
        let mut bad = vec![];
        for p in super::super::spec::pages() {
            for r in rows(p) {
                if let Row::Opt { opt: Opt::Select { key, options, .. }, .. } = r {
                    let v = lookup(&defaults, key).cloned().unwrap_or(Value::Null);
                    let s = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
                    if !v.is_null() && !options.iter().any(|(o, _)| *o == s) {
                        bad.push(format!("{} › {key} = {s}", p.id));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "defaults outside the options:\n{}", bad.join("\n"));
    }

    #[test]
    fn staged_values_are_written_to_their_scope_on_apply() {
        let cfg = tempfile::tempdir().unwrap();
        let proj = tempfile::tempdir().unwrap();
        let mut f = Form::with_dir(cfg.path(), Some(proj.path()));
        let sticky = !f.get_bool(SettingsScope::Global, "editor.stickyScroll");
        f.stage(SettingsScope::Global, "editor.stickyScroll", Value::Bool(sticky));
        f.stage(SettingsScope::Project, "editor.tabSize", Value::from(2));
        assert!(f.dirty());
        assert_eq!(f.get(SettingsScope::Project, "editor.tabSize"), Value::from(2));
        assert!(f.apply().is_empty());
        assert!(!f.dirty());
        let project = std::fs::read_to_string(proj.path().join(".osiris/settings.toml")).unwrap();
        assert!(project.contains("tabSize = 2"), "{project}");
        let global = std::fs::read_to_string(cfg.path().join("settings.toml")).unwrap();
        assert!(global.contains(&format!("stickyScroll = {sticky}")), "{global}");
        // Reloaded from disk: the project layer wins, the global layer keeps its own value.
        assert_eq!(f.get(SettingsScope::Project, "editor.tabSize"), Value::from(2));
        assert_eq!(f.get_bool(SettingsScope::Global, "editor.stickyScroll"), sticky);
        // A refused value is reported, not written.
        f.stage(SettingsScope::Global, "editor.tabSize", Value::String("wide".into()));
        assert_eq!(f.apply().len(), 1);
    }

    #[test]
    fn number_arrows_recover_invalid_drafts_and_respect_limits() {
        let cfg = tempfile::tempdir().unwrap();
        let mut f = Form::with_dir(cfg.path(), None);
        let key = "terminal.columnWidth";
        let page = super::super::spec::pages().find(|p| rows(p).iter().any(|r| {
            matches!(r, Row::Opt { opt, .. } if opt.key() == Some(key))
        })).unwrap();
        f.stage(SettingsScope::Global, key, Value::from(1.1));
        f.fields.insert((0, key), TextField::new("invalid"));
        f.commit_field(page, key);
        assert!(f.step_number(page, key, true));
        assert!(f.invalid.is_empty());
        assert_eq!(f.fields[&(0, key)].text, "1.2");
        assert_eq!(f.get(SettingsScope::Global, key), Value::from(1.2));
        for _ in 0..10 {
            assert!(f.step_number(page, key, false));
        }
        assert_eq!(f.get(SettingsScope::Global, key), Value::from(0.5));
    }

    #[test]
    fn number_fields_are_clamped_and_lists_split() {
        let cfg = tempfile::tempdir().unwrap();
        let mut f = Form::with_dir(cfg.path(), None);
        let page: &'static Page = super::super::spec::pages().find(|p| rows(p).iter().any(|r| matches!(r, Row::Opt { opt: Opt::Number { integer: true, .. }, .. }))).unwrap();
        let (key, min, max) = rows(page).into_iter().find_map(|r| match r { Row::Opt { opt: Opt::Number { key, min, max, integer: true, .. }, .. } => Some((*key, *min, *max)), _ => None }).unwrap();
        f.fields.insert((0, key), TextField::new(format!("{}", max + 1000.0)));
        f.commit_field(page, key);
        assert_eq!(f.get(SettingsScope::Global, key), Value::from(max as i64));
        f.fields.insert((0, key), TextField::new("abc"));
        f.commit_field(page, key);
        assert_eq!(f.get(SettingsScope::Global, key), Value::from(max as i64), "an unparsable number is not staged");
        assert!(!f.apply().is_empty() && f.dirty());
        f.fields.insert((0,key), TextField::new(min.to_string()));
        f.commit_field(page,key);
        assert!(f.invalid.is_empty());
        let page: &'static Page = super::super::spec::pages().find(|p| rows(p).iter().any(|r| matches!(r, Row::Opt { opt: Opt::List { .. }, .. }))).unwrap();
        let key = rows(page).into_iter().find_map(|r| match r { Row::Opt { opt: Opt::List { key, .. }, .. } => Some(*key), _ => None }).unwrap();
        f.fields.insert((0, key), TextField::new(" a ; b;; c "));
        f.commit_field(page, key);
        assert_eq!(f.get(SettingsScope::Global, key), serde_json::json!(["a", "b", "c"]));
    }

    #[test]
    fn a_project_value_overrides_the_global_one() {
        let cfg = tempfile::tempdir().unwrap();
        let proj = tempfile::tempdir().unwrap();
        let store = SettingsStore::load(cfg.path(), Some(proj.path()));
        store.set(SettingsScope::Global, "editor.tabSize", Value::from(4)).unwrap();
        store.set(SettingsScope::Project, "editor.tabSize", Value::from(2)).unwrap();
        let eff = serde_json::to_value(store.reload()).unwrap();
        assert_eq!(lookup(&eff, "editor.tabSize"), Some(&Value::from(2)));
        let global = serde_json::to_value(store.layer(SettingsScope::Global)).unwrap();
        assert_eq!(lookup(&global, "editor.tabSize"), Some(&Value::from(4)));
    }
}
