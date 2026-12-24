//! Settings › Editor › Live Templates and Editor › General › Postfix Completion: the lists with
//! their switches, and the editors of a template. Changes are staged until Apply.

use crate::icons;
use crate::model::templates::{self as model, Env, LiveTemplate, Postfix, Store, Variable};
use crate::win::app::{App, Hit};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::menu::{Action, MenuItem};
use crate::win::templates::TEMPLATE;
use crate::win::ui::TextField;
use std::collections::{HashMap, HashSet};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const BASE: u32 = 96_000;
pub const END: u32 = 98_000;
const TAB_KEY: u32 = BASE;
const IN_LIST: u32 = BASE + 1;
const ENABLED: u32 = BASE + 2;
const ADD: u32 = BASE + 3;
const COPY: u32 = BASE + 4;
const REMOVE: u32 = BASE + 5;
const RESTORE: u32 = BASE + 6;
const RESTORE_ALL: u32 = BASE + 7;
const LITERALS: u32 = BASE + 8;
const CONTEXTS: u32 = BASE + 9;
const LIST: u32 = BASE + 10;
const LANG: u32 = BASE + 50;
const ROW: u32 = BASE + 100;
const CHECK: u32 = BASE + 700;
const FILTER: u32 = BASE + 1300;
const ABBREV: u32 = BASE + 1301;
const ABOUT: u32 = BASE + 1302;
const GROUP: u32 = BASE + 1303;
const BODY: u32 = BASE + 1304;
const KEY: u32 = BASE + 1305;
const PABOUT: u32 = BASE + 1306;
const PBODY: u32 = BASE + 1307;
const VAR: u32 = BASE + 1400;
const CONTEXT: u32 = BASE + 1700;

const ROW_H: f32 = 24.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Which {
    Live,
    Postfix,
}

#[derive(Clone, PartialEq, Debug)]
enum Row {
    Group(String, usize),
    Item(String),
}

pub(in crate::win) struct Page {
    pub draft: Store,
    saved: Store,
    /// The template (its id) being edited on each page.
    pub live: Option<String>,
    pub postfix: Option<String>,
    lang: usize,
    unfolded: Option<HashSet<String>>,
    fields: HashMap<u32, TextField>,
    rects: HashMap<u32, R>,
    focus: Option<u32>,
    /// The list shows its selection on the next paint.
    reveal: bool,
    scroll: f32,
    vscroll: f32,
    list: R,
    vars: R,
}

/// Languages the contexts menu offers, by name.
fn contexts() -> Vec<(String, String)> {
    let mut ids: Vec<&str> = model::builtins().live.iter().flat_map(|t| t.contexts.iter().map(String::as_str)).chain(["json", "css", "scss", "yaml", "toml", "shellscript", "csharp", "swift", "dart", "scala"]).collect();
    ids.sort();
    ids.dedup();
    let mut out: Vec<_> = ids.into_iter().filter(|i| *i != "any").map(|i| (i.to_owned(), context_name(i))).collect();
    out.sort_by_key(|c| c.1.to_lowercase());
    out.insert(0, ("any".into(), context_name("any")));
    out
}

fn context_name(id: &str) -> String {
    match id {
        "any" => return "Any file".into(),
        "unity-csharp" => return "Unity C#".into(),
        "unity-asmdef" => return "Unity assembly definition".into(),
        "unity-asmref" => return "Unity assembly reference".into(),
        "sql-code" => return "SQL".into(),
        "sql-statement" => return "SQL: statement".into(),
        "sql-query" => return "SQL: inside a query".into(),
        _ => {}
    }
    let l = crate::model::highlight::languages();
    let name = l.name(&ide_core::LanguageId::new(id));
    if name == "Plain text" { id.to_owned() } else { name }
}

/// What a postfix template makes of a sample expression.
fn sample(p: &Postfix, lang: &str) -> (String, String) {
    let expr = "items";
    let vars: Vec<Variable> = p.variables.iter().cloned().map(|mut v| {
        if v.expression.contains("suggestVariableName") {
            v.expression = format!("\"{}\"", model::suggest_name("load_items()", lang));
        }
        v
    }).collect();
    let env = Env { functions: &|_| None, selection: "", selection_indent: "", fixed: &[("EXPR", expr.into())], indent: "", unit: "    " };
    (format!("{expr}.{}", p.key), model::expand(&p.body, &vars, &env).0.text)
}

impl Page {
    pub fn new() -> Self {
        let s = (*model::store()).clone();
        Self {
            draft: s.clone(),
            saved: s,
            live: None,
            postfix: None,
            lang: model::builtins().groups.iter().position(|g| g.id == "py").unwrap_or(0),
            unfolded: None,
            fields: HashMap::new(),
            rects: HashMap::new(),
            focus: None,
            reveal: false,
            scroll: 0.0,
            vscroll: 0.0,
            list: R::default(),
            vars: R::default(),
        }
    }

    pub fn dirty(&self) -> bool {
        self.draft != self.saved
    }
    pub fn apply(&mut self) {
        if self.dirty() {
            model::save(self.draft.clone());
            self.saved = self.draft.clone();
        }
    }
    pub fn has_focus(&self) -> bool {
        self.focus.is_some()
    }
    pub fn blur(&mut self) {
        self.focus = None;
    }

    fn text(&self, id: u32) -> String {
        self.fields.get(&id).map(|f| f.text.clone()).unwrap_or_default()
    }
    fn put(&mut self, id: u32, text: &str) {
        let mut f = TextField::new(text);
        f.code = matches!(id, ABBREV | BODY | KEY | PBODY) || id >= VAR;
        f.multiline = matches!(id, BODY | PBODY);
        f.search_icon = id == FILTER;
        if id == FILTER {
            f.placeholder = "Filter".into();
        }
        f.caret = 0;
        f.anchor = 0;
        self.fields.insert(id, f);
    }

    fn template(&self) -> Option<LiveTemplate> {
        let id = self.live.as_ref()?;
        self.draft.custom.templates.get(id).cloned().or_else(|| self.draft.templates().into_iter().find(|t| t.id == *id))
    }
    fn custom(&self) -> Option<Postfix> {
        self.draft.postfix.custom.iter().find(|p| Some(&p.id) == self.postfix.as_ref()).cloned()
    }

    fn select(&mut self, id: Option<String>) {
        self.live = id;
        self.vscroll = 0.0;
        if let Some(t) = self.template() {
            self.unfolded.get_or_insert_default().insert(t.group.clone());
            self.put(ABBREV, &t.abbrev);
            self.put(ABOUT, &t.description);
            self.put(GROUP, &t.group);
            self.put(BODY, &t.body);
            self.load_variables(&t);
        }
    }
    fn load_variables(&mut self, t: &LiveTemplate) {
        self.fields.retain(|k, _| *k < VAR);
        for (i, n) in model::variables(&t.body).iter().enumerate().take(60) {
            let v = t.variables.iter().find(|v| v.name == *n).cloned().unwrap_or_default();
            self.put(VAR + i as u32 * 4, &v.expression);
            self.put(VAR + i as u32 * 4 + 1, &v.default_value);
        }
    }
    fn select_postfix(&mut self, id: Option<String>) {
        self.postfix = id;
        if let Some(p) = self.custom() {
            self.put(KEY, &p.key);
            self.put(PABOUT, &p.description);
            self.put(PBODY, &p.body);
        }
    }

    /// Stages an edited template; a built-in back at its default counts as unedited.
    fn store(&mut self, t: LiveTemplate) {
        if model::builtins().live.iter().any(|b| *b == t) {
            self.draft.reset(&t.id);
        } else {
            self.draft.put(t);
        }
    }

    pub fn add(&mut self, lang: &str, body: &str) {
        let id = model::new_id("user");
        self.fields.remove(&FILTER);
        self.draft.put(LiveTemplate { id: id.clone(), group: "User".into(), abbrev: String::new(), description: String::new(), body: body.into(), contexts: vec![lang.into()], variables: Vec::new(), enabled: true, scope: String::new() });
        self.select(Some(id));
        self.focus = Some(ABBREV);
        self.reveal = true;
    }

    /// The fields changed: into the template.
    fn commit(&mut self, id: u32) {
        match id {
            FILTER => self.scroll = 0.0,
            KEY | PABOUT | PBODY => {
                let (key, about, body) = (self.text(KEY), self.text(PABOUT), self.text(PBODY));
                if let Some(p) = self.draft.postfix.custom.iter_mut().find(|p| Some(&p.id) == self.postfix.as_ref()) {
                    p.key = key.trim().trim_start_matches('.').into();
                    p.description = about;
                    p.body = body;
                }
            }
            _ => {
                let Some(mut t) = self.template() else { return };
                let names = model::variables(&t.body);
                t.abbrev = self.text(ABBREV).trim().into();
                t.description = self.text(ABOUT);
                t.body = self.text(BODY);
                if id == GROUP {
                    let g = self.text(GROUP);
                    t.group = if g.trim().is_empty() { "User".into() } else { g.trim().into() };
                    self.unfolded.get_or_insert_default().insert(t.group.clone());
                }
                if id >= VAR && let Some(n) = names.get(((id - VAR) / 4) as usize) {
                    let value = self.text(id);
                    if !t.variables.iter().any(|v| v.name == *n) {
                        t.variables.push(Variable { name: n.clone(), ..Default::default() });
                    }
                    let v = t.variables.iter_mut().find(|v| v.name == *n).unwrap();
                    match (id - VAR) % 4 {
                        0 => v.expression = value,
                        _ => v.default_value = value,
                    }
                    let empty = |v: &Variable| v.expression.is_empty() && v.default_value.is_empty() && !v.skip_if_defined;
                    let builtin = model::builtins().live.iter().find(|b| b.id == t.id);
                    t.variables.retain(|v| !empty(v) || builtin.is_some_and(|b| b.variables.contains(v)));
                }
                if id == BODY && names != model::variables(&t.body) {
                    let now = t.clone();
                    self.load_variables(&now);
                }
                self.store(t);
            }
        }
    }

    // ------------------------------------------------------------ painting

    fn field(&mut self, app: &mut App, id: u32, r: R) {
        if !self.fields.contains_key(&id) {
            self.put(id, "");
        }
        self.rects.insert(id, r);
        let focused = self.focus == Some(id);
        let f = self.fields.get_mut(&id).unwrap();
        app.ui_field(f, r, focused, Hit::Dialog(id));
    }
    fn labeled(&mut self, app: &mut App, id: u32, label: &str, x: f32, y: f32, w: f32) {
        app.gfx.text(label, R::new(x, y, w, 18.0), Font::Ui12, app.theme.fg_muted, Align::Left);
        self.field(app, id, R::new(x, y + 19.0, w, 28.0));
    }

    fn rows(&self) -> Vec<Row> {
        let q = self.text(FILTER).to_lowercase();
        let all = self.draft.templates();
        let mut order: Vec<&str> = Vec::new();
        for t in &all {
            if !order.contains(&t.group.as_str()) {
                order.push(&t.group);
            }
        }
        let mut out = Vec::new();
        for g in order {
            let list: Vec<_> = all.iter().filter(|t| t.group == g && (q.is_empty() || t.abbrev.to_lowercase().contains(&q) || t.description.to_lowercase().contains(&q))).collect();
            if list.is_empty() {
                continue;
            }
            out.push(Row::Group(g.into(), list.len()));
            if !q.is_empty() || self.unfolded.as_ref().is_some_and(|u| u.contains(g)) {
                out.extend(list.iter().map(|t| Row::Item(t.id.clone())));
            }
        }
        out
    }

    pub fn paint(&mut self, app: &mut App, which: Which, r: R) {
        self.rects.clear();
        if self.unfolded.is_none() {
            // The group of the file being edited is open.
            let lang = app.docs.get(app.active).map(|d| d.lang.0.clone()).unwrap_or_default();
            let g = model::builtins().live.iter().find(|t| t.contexts.contains(&lang)).map(|t| t.group.clone());
            self.unfolded = Some(g.into_iter().collect());
            if let Some(i) = model::builtins().groups.iter().position(|g| g.langs.contains(&lang)) {
                self.lang = i;
            }
        }
        match which {
            Which::Live => self.paint_live(app, r),
            Which::Postfix => self.paint_postfix(app, r),
        }
    }

    fn list_box(&mut self, app: &mut App, r: R) {
        let t = app.theme;
        self.list = r;
        app.gfx.fill_round(r, 4.0, t.input_bg);
        app.gfx.stroke_round(r, 4.0, t.border_popup, 1.0);
        app.hit(r, Hit::Dialog(LIST));
    }

    fn list_row(&self, app: &mut App, rr: R, id: u32, selected: bool) {
        let hit = Hit::Dialog(id);
        if selected {
            app.gfx.fill_round(rr, 4.0, app.theme.tree_selected);
        } else if app.is_hover(hit) {
            app.gfx.fill_round(rr, 4.0, app.theme.tree_hover);
        }
        let (y, b) = (rr.y.max(self.list.y), rr.b().min(self.list.b()));
        app.hit(R::new(rr.x, y, rr.w, (b - y).max(0.0)), hit);
    }

    fn paint_live(&mut self, app: &mut App, r: R) {
        let t = app.theme;
        let mut y = r.y;
        let w = app.ui_checkbox(r.x, y, "Expand abbreviations with Tab", self.draft.live.expand_with_tab, Hit::Dialog(TAB_KEY));
        app.ui_checkbox(r.x + w.max(240.0) + 16.0, y, "Show live templates in code completion", self.draft.live.show_in_completion, Hit::Dialog(IN_LIST));
        y += 32.0;
        let sel = self.template();
        app.ui_icon_button(r.x, y, icons::ADD, Hit::Dialog(ADD), true);
        app.ui_icon_button(r.x + 28.0, y, icons::REMOVE, Hit::Dialog(REMOVE), sel.is_some());
        app.ui_icon_button(r.x + 56.0, y, icons::COPY, Hit::Dialog(COPY), sel.is_some());
        if !self.draft.custom.deleted.is_empty() {
            let w = app.button_w("Restore Removed");
            app.ui_button(R::new(r.x + 92.0, y - 2.0, w, 28.0), "Restore Removed", false, true, Hit::Dialog(RESTORE_ALL));
        }
        self.field(app, FILTER, R::new(r.r() - 220.0, y - 2.0, 220.0, 28.0));
        y += 32.0;
        let list_h = ((r.b() - y) * 0.4).max(100.0);
        self.list_box(app, R::new(r.x, y, r.w, list_h));
        let rows = self.rows();
        let inner = R::new(r.x + 1.0, y + 1.0, r.w - 2.0, list_h - 2.0);
        let content = rows.len() as f32 * ROW_H + 8.0;
        if std::mem::take(&mut self.reveal) && let Some(k) = rows.iter().position(|x| matches!(x, Row::Item(i) if Some(i) == self.live.as_ref())) {
            let top = k as f32 * ROW_H;
            self.scroll = self.scroll.clamp((top + ROW_H + 8.0 - inner.h).max(0.0), top);
        }
        self.scroll = self.scroll.clamp(0.0, (content - inner.h).max(0.0));
        app.gfx.clip(inner);
        let all: HashMap<String, LiveTemplate> = self.draft.templates().into_iter().map(|t| (t.id.clone(), t)).collect();
        for (k, row) in rows.iter().enumerate() {
            let ry = inner.y + 4.0 + k as f32 * ROW_H - self.scroll;
            if ry + ROW_H < inner.y || ry > inner.b() {
                continue;
            }
            let rr = R::new(inner.x + 4.0, ry, inner.w - 8.0, ROW_H);
            match row {
                Row::Group(g, n) => {
                    self.list_row(app, rr, ROW + k as u32, false);
                    let open = rows.get(k + 1).is_some_and(|x| matches!(x, Row::Item(_)));
                    app.gfx.icon(if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, rr.x + 4.0, ry + 4.0, 16.0);
                    let w = app.gfx.measure(g, Font::Ui13Bold);
                    app.gfx.text(g, R::new(rr.x + 26.0, ry, w + 4.0, ROW_H), Font::Ui13Bold, t.fg_strong, Align::Left);
                    app.gfx.text(&n.to_string(), R::new(rr.x + 34.0 + w, ry, 40.0, ROW_H), Font::Ui12, t.fg_muted, Align::Left);
                }
                Row::Item(id) => {
                    let Some(tp) = all.get(id) else { continue };
                    self.list_row(app, rr, ROW + k as u32, Some(id) == self.live.as_ref());
                    app.ui_checkbox(rr.x + 22.0, ry, "", tp.enabled, Hit::Dialog(CHECK + k as u32));
                    app.gfx.icon(TEMPLATE, t.dark, rr.x + 48.0, ry + 4.0, 16.0);
                    let name = if tp.abbrev.is_empty() { "<no abbreviation>" } else { &tp.abbrev };
                    let color = if tp.enabled { t.fg_strong } else { t.fg_muted };
                    let w = app.gfx.measure(name, Font::Code12);
                    app.gfx.text(name, R::new(rr.x + 72.0, ry, w + 2.0, ROW_H), Font::Code12, color, Align::Left);
                    let x = rr.x + 72.0 + w.max(96.0) + 14.0;
                    app.gfx.text(&tp.description, R::new(x, ry, (rr.r() - x - 70.0).max(0.0), ROW_H), Font::Ui13, t.fg_muted, Align::Left);
                    if model::is_builtin(id) && self.draft.custom.templates.contains_key(id) {
                        app.gfx.text("edited", R::new(rr.r() - 64.0, ry, 54.0, ROW_H), Font::Ui12, t.link, Align::Right);
                    }
                }
            }
        }
        app.gfx.unclip();
        app.ui_vscroll(inner, content, self.scroll, None);
        y += list_h + 10.0;
        let Some(sel) = sel else {
            app.gfx.text("Select a template to edit it", R::new(r.x, y, r.w, 60.0), Font::Ui13, t.fg_muted, Align::Center);
            return;
        };
        let (aw, gw) = (150.0, 170.0);
        self.labeled(app, ABBREV, "Abbreviation:", r.x, y, aw);
        self.labeled(app, ABOUT, "Description:", r.x + aw + 10.0, y, r.w - aw - gw - 20.0);
        self.labeled(app, GROUP, "Group:", r.r() - gw, y, gw);
        y += 54.0;
        app.gfx.text("Template text:", R::new(r.x, y, 120.0, 18.0), Font::Ui12, t.fg_muted, Align::Left);
        app.gfx.text("$NAME$ is a variable, $END$ the caret, $SELECTION$ the selection", R::new(r.x + 120.0, y, r.w - 120.0, 18.0), Font::Ui12, t.fg_faint, Align::Right);
        y += 19.0;
        let names = model::variables(&sel.body);
        let below = 34.0 + if names.is_empty() { 0.0 } else { 26.0 + (names.len() as f32 * 32.0).min(98.0) };
        let bh = (r.b() - y - below - 6.0).max(60.0);
        self.field(app, BODY, R::new(r.x, y, r.w, bh));
        y += bh + 6.0;
        app.gfx.text("Applicable in:", R::new(r.x, y, 90.0, 28.0), Font::Ui13, t.fg, Align::Left);
        let named: Vec<String> = sel.contexts.iter().map(|c| context_name(c)).collect();
        let cr = R::new(r.x + 94.0, y, 230.0f32.min(r.w * 0.35), 28.0);
        self.rects.insert(CONTEXTS, cr);
        app.ui_combo(cr, &if named.is_empty() { "Nowhere".into() } else { named.join(", ") }, Hit::Dialog(CONTEXTS));
        app.ui_checkbox(cr.r() + 14.0, y + 2.0, "Also in comments and strings", sel.scope == "any", Hit::Dialog(LITERALS));
        let edited = model::is_builtin(&sel.id) && self.draft.custom.templates.contains_key(&sel.id);
        if edited {
            let w = app.button_w("Restore Default");
            app.ui_button(R::new(r.r() - w, y, w, 28.0), "Restore Default", false, true, Hit::Dialog(RESTORE));
        }
        y += 34.0;
        if names.is_empty() {
            return;
        }
        let nw = 110.0;
        let ew = (r.w - nw - 120.0 - 16.0) * 0.56;
        let dw = r.w - nw - ew - 120.0 - 16.0;
        for (label, x) in [("Variable", 0.0), ("Expression", nw), ("Default value", nw + ew + 8.0), ("Skip if defined", nw + ew + dw + 16.0)] {
            app.gfx.text(label, R::new(r.x + x, y, 140.0, 20.0), Font::Ui12, t.fg_muted, Align::Left);
        }
        y += 22.0;
        let area = R::new(r.x - 2.0, y, r.w + 4.0, (r.b() - y).max(30.0));
        self.vars = area;
        self.vscroll = self.vscroll.clamp(0.0, (names.len() as f32 * 32.0 - area.h).max(0.0));
        app.gfx.clip(area);
        for (i, n) in names.iter().enumerate().take(60) {
            let ry = y + i as f32 * 32.0 - self.vscroll;
            if ry < area.y - 4.0 || ry + 28.0 > area.b() + 4.0 {
                continue;
            }
            app.gfx.text(n, R::new(r.x, ry, nw - 6.0, 28.0), Font::Code12, t.fg_strong, Align::Left);
            self.field(app, VAR + i as u32 * 4, R::new(r.x + nw, ry, ew, 28.0));
            self.field(app, VAR + i as u32 * 4 + 1, R::new(r.x + nw + ew + 8.0, ry, dw, 28.0));
            let skip = sel.variables.iter().any(|v| v.name == *n && v.skip_if_defined);
            app.ui_checkbox(r.x + nw + ew + dw + 20.0, ry + 2.0, "", skip, Hit::Dialog(VAR + i as u32 * 4 + 2));
        }
        app.gfx.unclip();
        app.ui_vscroll(area, names.len() as f32 * 32.0, self.vscroll, None);
    }

    fn postfix_rows(&self) -> Vec<Postfix> {
        let langs = &model::builtins().groups[self.lang].langs;
        self.draft.postfix.custom.iter().chain(&model::builtins().postfix).filter(|p| p.langs.iter().any(|l| langs.contains(l))).cloned().collect()
    }

    fn paint_postfix(&mut self, app: &mut App, r: R) {
        let t = app.theme;
        let mut y = r.y;
        let o = self.draft.postfix.clone();
        app.ui_checkbox(r.x, y, "Enable postfix completion", o.enabled, Hit::Dialog(ENABLED));
        y += 28.0;
        let w = app.ui_checkbox(r.x + 22.0, y, "Show postfix templates in code completion", o.show_in_completion, Hit::Dialog(IN_LIST));
        app.ui_checkbox(r.x + 22.0 + w.max(280.0) + 16.0, y, "Expand templates with Tab", o.expand_with_tab, Hit::Dialog(TAB_KEY));
        y += 34.0;
        let labels: Vec<String> = model::builtins().groups.iter().map(|g| g.title.clone()).collect();
        app.ui_tabs(r.x, y, &labels, self.lang, |i| Hit::Dialog(LANG + i as u32));
        y += 38.0;
        let lw = (r.w * 0.52).round();
        let custom = self.custom();
        app.ui_icon_button(r.x, y, icons::ADD, Hit::Dialog(ADD), true);
        app.ui_icon_button(r.x + 28.0, y, icons::REMOVE, Hit::Dialog(REMOVE), custom.is_some());
        app.ui_icon_button(r.x + 56.0, y, icons::COPY, Hit::Dialog(COPY), self.postfix.is_some());
        y += 30.0;
        let list = R::new(r.x, y, lw, r.b() - y);
        self.list_box(app, list);
        let rows = self.postfix_rows();
        let inner = R::new(list.x + 1.0, list.y + 1.0, list.w - 2.0, list.h - 2.0);
        let content = rows.len() as f32 * ROW_H + 8.0;
        self.scroll = self.scroll.clamp(0.0, (content - inner.h).max(0.0));
        app.gfx.clip(inner);
        for (k, p) in rows.iter().enumerate() {
            let ry = inner.y + 4.0 + k as f32 * ROW_H - self.scroll;
            if ry + ROW_H < inner.y || ry > inner.b() {
                continue;
            }
            let rr = R::new(inner.x + 4.0, ry, inner.w - 8.0, ROW_H);
            self.list_row(app, rr, ROW + k as u32, Some(&p.id) == self.postfix.as_ref());
            app.ui_checkbox(rr.x + 4.0, ry, "", !o.disabled.contains(&p.id), Hit::Dialog(CHECK + k as u32));
            let on = o.enabled && !o.disabled.contains(&p.id);
            let name = format!(".{}", p.key);
            let w = app.gfx.measure(&name, Font::Code12);
            app.gfx.text(&name, R::new(rr.x + 30.0, ry, w + 2.0, ROW_H), Font::Code12, if on { t.fg_strong } else { t.fg_muted }, Align::Left);
            let x = rr.x + 30.0 + w.max(64.0) + 12.0;
            app.gfx.text(&p.description, R::new(x, ry, (rr.r() - x - 6.0).max(0.0), ROW_H), Font::Ui13, t.fg_muted, Align::Left);
        }
        app.gfx.unclip();
        app.ui_vscroll(inner, content, self.scroll, None);
        let x = list.r() + 16.0;
        let w = r.r() - x;
        let Some(p) = rows.iter().find(|p| Some(&p.id) == self.postfix.as_ref()) else {
            app.gfx.text("Select a template to see what it does", R::new(x, y, w, 60.0), Font::Ui13, t.fg_muted, Align::Center);
            return;
        };
        if custom.is_some() {
            self.labeled(app, KEY, "Key:", x, y, 110.0);
            self.labeled(app, PABOUT, "Description:", x + 120.0, y, w - 120.0);
            y += 54.0;
            app.gfx.text("Template text ($EXPR$ is the expression):", R::new(x, y, w, 18.0), Font::Ui12, t.fg_muted, Align::Left);
            self.field(app, PBODY, R::new(x, y + 19.0, w, 96.0));
            y += 126.0;
            if !model::is_key(&p.key) {
                app.gfx.text("The key needs letters, digits or _ only", R::new(x, y, w, 18.0), Font::Ui12, t.danger, Align::Left);
                y += 22.0;
            }
        }
        let (before, after) = sample(p, &model::builtins().groups[self.lang].langs[0]);
        for (label, text) in [("Before:", before), ("After:", after)] {
            app.gfx.text(label, R::new(x, y, w, 20.0), Font::Ui12, t.fg_muted, Align::Left);
            let lines: Vec<&str> = text.split('\n').collect();
            let b = R::new(x, y + 21.0, w, lines.len() as f32 * 18.0 + 14.0);
            app.gfx.fill_round(b, 4.0, t.input_bg);
            app.gfx.stroke_round(b, 4.0, t.border_popup, 1.0);
            app.gfx.clip(b);
            for (i, l) in lines.iter().enumerate() {
                app.gfx.text(l, R::new(x + 10.0, b.y + 7.0 + i as f32 * 18.0, w - 16.0, 18.0), Font::Code12, t.fg_editor, Align::Left);
            }
            app.gfx.unclip();
            y = b.b() + 10.0;
        }
    }

    // ------------------------------------------------------------ input

    pub fn click(&mut self, app: &mut App, which: Which, id: u32, x: f32, y: f32, clicks: u32) {
        let field = self.fields.contains_key(&id);
        self.focus = field.then_some(id);
        if field {
            let r = self.rects.get(&id).copied().unwrap_or_default();
            if let Some(f) = self.fields.get_mut(&id) {
                f.click(app, r, x, y, false, clicks);
            }
            return;
        }
        let live = which == Which::Live;
        match id {
            TAB_KEY if live => self.draft.live.expand_with_tab ^= true,
            IN_LIST if live => self.draft.live.show_in_completion ^= true,
            TAB_KEY => self.draft.postfix.expand_with_tab ^= true,
            IN_LIST => self.draft.postfix.show_in_completion ^= true,
            ENABLED => self.draft.postfix.enabled ^= true,
            ADD if live => {
                let lang = self.template().and_then(|t| t.contexts.first().cloned()).or_else(|| app.doc().map(|d| d.lang.0.clone())).unwrap_or_else(|| "any".into());
                self.add(&lang, "");
            }
            COPY if live => {
                if let Some(mut t) = self.template() {
                    t.id = model::new_id("user");
                    t.group = "User".into();
                    let id = t.id.clone();
                    self.draft.put(t);
                    self.select(Some(id));
                    self.focus = Some(ABBREV);
                    self.reveal = true;
                }
            }
            REMOVE if live => {
                if let Some(id) = self.live.take() {
                    let rows = self.rows();
                    let k = rows.iter().position(|r| *r == Row::Item(id.clone())).unwrap_or(0);
                    self.draft.remove(&id);
                    let next = self.rows().get(k).or(rows.get(k.wrapping_sub(1))).and_then(|r| if let Row::Item(i) = r { Some(i.clone()) } else { None });
                    self.select(next);
                }
            }
            RESTORE => {
                if let Some(id) = self.live.clone() {
                    self.draft.reset(&id);
                    self.select(Some(id));
                }
            }
            RESTORE_ALL => self.draft.custom.deleted.clear(),
            LITERALS => {
                if let Some(mut t) = self.template() {
                    t.scope = if t.scope == "any" { String::new() } else { "any".into() };
                    self.store(t);
                }
            }
            CONTEXTS => {
                let on = self.template().map(|t| t.contexts).unwrap_or_default();
                let items = contexts().into_iter().enumerate().map(|(k, (id, name))| MenuItem::new(name, Action::Dialog(CONTEXT + k as u32)).checked(on.contains(&id))).collect();
                app.open_menu_below(items, self.rects.get(&CONTEXTS).copied().unwrap_or_default());
            }
            ADD | COPY => {
                let g = &model::builtins().groups[self.lang];
                let base = if id == COPY { self.postfix_rows().into_iter().find(|p| Some(&p.id) == self.postfix.as_ref()) } else { None };
                let id = model::new_id("user");
                let mut p = base.unwrap_or(Postfix { key: "new".into(), body: "$EXPR$$END$".into(), ..Default::default() });
                p.id = id.clone();
                p.langs = g.langs.clone();
                self.draft.postfix.custom.insert(0, p);
                self.select_postfix(Some(id));
                self.focus = Some(KEY);
                self.scroll = 0.0;
                if let Some(f) = self.fields.get_mut(&KEY) {
                    f.caret = f.text.len();
                }
            }
            REMOVE => {
                let id = self.postfix.take();
                self.draft.postfix.custom.retain(|p| Some(&p.id) != id.as_ref());
            }
            i if (LANG..ROW).contains(&i) => {
                self.lang = ((i - LANG) as usize).min(model::builtins().groups.len() - 1);
                self.scroll = 0.0;
                self.postfix = None;
            }
            i if (ROW..CHECK).contains(&i) => {
                let k = (i - ROW) as usize;
                if !live {
                    let id = self.postfix_rows().get(k).map(|p| p.id.clone());
                    self.select_postfix(id);
                    return;
                }
                match self.rows().get(k).cloned() {
                    Some(Row::Group(g, _)) => {
                        let u = self.unfolded.get_or_insert_default();
                        if !u.remove(&g) {
                            u.insert(g);
                        }
                    }
                    Some(Row::Item(id)) => self.select(Some(id)),
                    None => {}
                }
            }
            i if (CHECK..FILTER).contains(&i) => {
                let k = (i - CHECK) as usize;
                if !live {
                    if let Some(p) = self.postfix_rows().get(k) {
                        let d = &mut self.draft.postfix.disabled;
                        let n = d.len();
                        d.retain(|x| *x != p.id);
                        if d.len() == n {
                            d.push(p.id.clone());
                        }
                    }
                } else if let Some(Row::Item(id)) = self.rows().get(k)
                    && let Some(mut t) = self.draft.templates().into_iter().find(|t| t.id == *id)
                {
                    t.enabled ^= true;
                    self.store(t);
                }
            }
            i if (VAR..CONTEXT).contains(&i) => {
                if let Some(mut t) = self.template()
                    && let Some(n) = model::variables(&t.body).get(((i - VAR) / 4) as usize)
                {
                    match t.variables.iter_mut().find(|v| v.name == *n) {
                        Some(v) => v.skip_if_defined ^= true,
                        None => t.variables.push(Variable { name: n.clone(), skip_if_defined: true, ..Default::default() }),
                    }
                    self.store(t);
                }
            }
            _ => {}
        }
    }

    /// A pick in the contexts menu.
    pub fn action(&mut self, id: u32) {
        if let Some((ctx, _)) = contexts().get((id.saturating_sub(CONTEXT)) as usize)
            && let Some(mut t) = self.template()
        {
            if t.contexts.contains(ctx) {
                t.contexts.retain(|c| c != ctx);
            } else if ctx == "any" {
                t.contexts = vec!["any".into()];
            } else {
                t.contexts.retain(|c| c != "any");
                t.contexts.push(ctx.clone());
            }
            self.store(t);
        }
    }

    /// Keys of the focused field; `false` leaves Enter and Esc to the dialog.
    pub fn key(&mut self, vk: u16, m: &Mods, hwnd: windows::Win32::Foundation::HWND) -> bool {
        let Some(id) = self.focus else { return false };
        let key = VIRTUAL_KEY(vk);
        let Some(f) = self.fields.get_mut(&id) else { return false };
        let used = if key == VK_TAB && f.multiline && !m.shift && !m.ctrl {
            f.insert("\t");
            true
        } else if key == VK_RETURN && !f.multiline {
            false
        } else {
            f.key(vk, m, hwnd)
        };
        if used {
            self.commit(id);
        }
        used
    }
    pub fn char(&mut self, ch: char) -> bool {
        let Some(id) = self.focus else { return false };
        let used = self.fields.get_mut(&id).is_some_and(|f| f.char(ch));
        if used {
            self.commit(id);
        }
        used
    }
    pub fn wheel(&mut self, app: &App, lines: f32) {
        let (x, y) = app.mouse;
        let over = |r: &R| x >= r.x && x < r.r() && y >= r.y && y < r.b();
        for id in [BODY, PBODY] {
            if let Some(r) = self.rects.get(&id).filter(|r| over(r)) {
                let h = r.h;
                if let Some(f) = self.fields.get_mut(&id) {
                    f.wheel(lines, h);
                }
                return;
            }
        }
        if over(&self.vars) && !over(&self.list) {
            self.vscroll += lines * 24.0;
        } else {
            self.scroll = (self.scroll + lines * 24.0).max(0.0);
        }
    }
    pub fn text_cursor(&self, id: u32) -> bool {
        self.fields.contains_key(&id)
    }
}

pub fn tip(id: u32) -> Option<(String, &'static str)> {
    Some((match id { ADD => "Add", REMOVE => "Remove", COPY => "Duplicate", _ => return None }.into(), ""))
}
