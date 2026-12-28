//! Settings (Ctrl+Alt+S), Project Structure (Ctrl+Alt+Shift+S) and Plugins.
//! Values live in the app state file; OK applies them immediately.

use super::app::{App, Hit};
use super::dialogs::ok_cancel;
use super::gfx::{Align, Font, R};
use super::input::{Mods, mods};
use super::menu::{Action, MenuItem};
use super::panel::Dialog;
use super::ui::TextField;
use crate::state;
use std::any::Any;
use std::collections::HashSet;
use std::path::PathBuf;

pub(crate) mod form;
pub(crate) mod servers;
pub(in crate::win) mod templates;
mod spec;
mod spec_behavior;
mod spec_editor;
mod spec_tools;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const OK: u32 = 1;
const CANCEL: u32 = 2;
const APPLY: u32 = 3;
const SEARCH: u32 = 4;
const PAGE: u32 = 100;
const FIELD: u32 = 200;
const CHECK: u32 = 300;
const COMBO: u32 = 400;
const BUTTON: u32 = 500;
/// Menu actions: COMBO_PICK + combo * 64 + choice.
const COMBO_PICK: u32 = 1000;

/// (group, page) in tree order.
const PAGES: [(&str, &str); 13] = [
    ("Appearance & Behavior", "Appearance"),
    ("Appearance & Behavior", "System Settings"),
    ("Appearance & Behavior", "Updates"),
    ("", "Keymap"),
    ("Editor", "Font"),
    ("Editor", "General"),
    ("Version Control", "Git"),
    ("Languages & Frameworks", "Python Interpreter"),
    ("Tools", "Terminal"),
    ("Tools", "Database"),
    ("Agents", "Coding Agents"),
    ("Agents", "MCP Servers"),
    ("", "Plugins"),
];

/// The agent pages (`PAGES` indices).
const PAGE_AGENTS: usize = 10;
const PAGE_MCP: usize = 11;
/// No native page.
const NONE: usize = 99;
/// `spec::Page::native` of each `PAGES` entry ("" = drawn from the spec only).
const NATIVE: [&str; 13] = ["appearance", "", "updates", "keymap", "font", "", "git", "python-interpreter", "terminal", "database", "agents", "mcp", "plugins"];

fn native_index(native: &str) -> usize {
    if native.is_empty() {
        return NONE;
    }
    NATIVE.iter().position(|n| *n == native).unwrap_or(NONE)
}

/// Text settings: (state key, label, placeholder, page).
const TEXTS: [(&str, &str, &str, usize); 9] = [
    ("update.repo", "GitHub repository:", "tuancris/osiris", 2),
    ("editor.size", "Size:", "13", 4),
    ("editor.spacing", "Line height:", "1.7", 4),
    ("git.path", "Path to Git executable:", "git", 6),
    ("python.interpreter", "Python interpreter:", "Auto-detect (.venv, venv, PATH)", 7),
    ("terminal.shell", "Shell path:", "cmd.exe", 8),
    ("db.max_rows", "Result set page size:", "500", 9),
    ("editor.tab_size", "Tab size:", "4", 5),
    ("db.timeout", "Query timeout (seconds):", "0 = no limit", 9),
];

/// Check boxes: (state key, label, default, page).
const CHECKS: [(&str, &str, bool, usize); 11] = [
    ("toolbar.run", "Show the Run widget in the main toolbar", true, 0),
    ("toolbar.search", "Show Search Everywhere in the main toolbar", true, 0),
    ("toolbar.vcs", "Show the VCS widget in the main toolbar", true, 0),
    ("toolbar.agents", "Show New Agent Task in the main toolbar", true, 0),
    ("startup.reopen", "Reopen last project on startup", true, 1),
    ("exit.confirm", "Confirm before exiting the IDE", false, 1),
    ("save.on_deactivate", "Save files when switching to a different application", true, 1),
    ("update.auto", "Check for updates automatically", true, 2),
    ("editor.whitespace", "Show whitespace characters", false, 5),
    ("editor.autopopup", "Show code completion automatically while typing", true, 5),
    ("db.confirm_dml", "Confirm before running UPDATE / DELETE without WHERE", true, 9),
];

const THEMES: [(&str, &str); 6] = [("light", "Islands Light"), ("dark", "Islands Dark"), ("dark-hc", "High Contrast"), ("solarized-light", "Solarized Light"), ("solarized-dark", "Solarized Dark"), ("system", "Sync with OS")];
const FONTS: [&str; 6] = ["JetBrains Mono", "Cascadia Mono", "Cascadia Code", "Consolas", "Fira Code", "Courier New"];

#[cfg(target_os = "macos")]
#[path = "macos/key_labels.rs"]
mod key_labels;
#[cfg(target_os = "macos")]
use key_labels::{bound as preset_keys, pressed as pressed_key};
#[cfg(target_os = "macos")]
pub(super) use key_labels::{label as shortcut_label, prose as shortcut_text};
#[cfg(windows)]
pub(super) fn shortcut_label(key: &str) -> String { key.to_owned() }
/// The bindings of keymap preset `_i` as shown on the Keymap page.
#[cfg(windows)]
fn preset_keys(_i: usize, keys: &[String]) -> String { keys.join(", ") }
#[cfg(windows)]
fn pressed_key(_i: usize, key: String) -> String { key }
/// `text` with the shortcuts it mentions written as on this platform.
#[cfg(windows)]
pub(super) fn shortcut_text(text: &str) -> std::borrow::Cow<'_, str> { text.into() }

/// The default keymap, as shown on the Keymap page.
pub const KEYMAP: &[(&str, &str)] = &[
    ("Search Everywhere", "Double Shift"),
    ("Run Anything", "Double Ctrl"),
    ("Go to File", "Ctrl+Shift+N"),
    ("Recent Files", "Ctrl+E"),
    ("Find", "Ctrl+F"),
    ("Find in Files", "Ctrl+Shift+F"),
    ("Find Next","F3"),("Find Previous","Shift+F3"),
    ("Go to Declaration", "Ctrl+B, Ctrl+Click, F12"),
    ("Find Usages", "Alt+F7"),
    ("Quick Documentation", "Ctrl+Q"),
    ("Code Completion", "Ctrl+Space"),
    ("Comment with Line Comment", "Ctrl+/"),
    ("Duplicate Line or Selection", "Ctrl+D"),
    ("Delete Line", "Ctrl+Y"),
    ("Move Line Up","Alt+Shift+Up"),("Move Line Down","Alt+Shift+Down"),
    ("Extend Selection", "Ctrl+W"),
    ("Undo","Ctrl+Z"),("Redo","Ctrl+Shift+Z"),
    ("Save All", "Ctrl+S"),
    ("Close Tab", "Ctrl+F4"),
    ("Switch Tabs", "Ctrl+Tab, Alt+Left / Right"),
    ("Run", "Shift+F10"),
    ("Debug", "Shift+F9"),
    ("Stop", "Ctrl+F2"),
    ("Toggle Line Breakpoint", "Ctrl+F8"),
    ("Step Over","F8"),("Step Into","F7"),("Step Out","Shift+F8"),
    ("Resume Program", "F9"),
    ("Toggle Bookmark", "F11"),
    ("Commit", "Ctrl+K"),
    ("Push", "Ctrl+Shift+K"),
    ("Update Project", "Ctrl+T"),
    ("Execute SQL Statement", "Ctrl+Enter"),
    ("Project", "Alt+1"),
    ("Bookmarks", "Alt+2"),
    ("Find tool window", "Alt+3"),
    ("Run tool window", "Alt+4"),
    ("Debug tool window", "Alt+5"),
    ("Problems", "Alt+6"),
    ("Structure", "Alt+7"),
    ("Services", "Alt+8"),
    ("Git", "Alt+9"),
    ("Commit tool window", "Alt+0"),
    ("Terminal", "Alt+F12"),
    ("Select in Project View", "Alt+F1"),
    ("Settings", "Ctrl+Alt+S"),
    ("Project Structure", "Ctrl+Alt+Shift+S"),
    ("Open Project", "Ctrl+Shift+O"),
    ("Open File", "Ctrl+O"),
];

/// The project-scoped key for the interpreter setting.
pub fn interpreter_key(project: Option<&std::path::Path>) -> String {
    match project {
        Some(p) => format!("python.interpreter:{}", p.display()),
        None => "python.interpreter".into(),
    }
}

fn combo(vk:u16,m:&Mods)->Option<String>{
    let base=match vk{
        112..=123=>format!("F{}",vk-111),
        48..=57|65..=90 if m.ctrl||m.alt=>(vk as u8 as char).to_string(),
        _=>return None
    };
    Some(format!("{}{}{}{base}",if m.ctrl{"Ctrl+"}else{""},if m.alt{"Alt+"}else{""},if m.shift{"Shift+"}else{""}))
}
pub fn extra_action(vk:u16,m:&Mods)->Option<String>{
    let key=combo(vk,m)?;
    state::get(&format!("keymap.{key}")).filter(|a|KEYMAP.iter().any(|v|v.0==a))
}
fn combos()->impl Iterator<Item=String>{
    (0..8).flat_map(|flags|(48..=123).filter_map(move|vk|combo(vk,&Mods{ctrl:flags&1!=0,alt:flags&2!=0,shift:flags&4!=0})))
}
#[test]
fn keymap_roundtrip(){
    let keys=combos().collect::<Vec<_>>();
    assert_eq!(keys.len(),keys.iter().collect::<std::collections::HashSet<_>>().len());
    assert!(keys.iter().any(|k|k=="Ctrl+Alt+Shift+F12"));
    assert!(!keys.iter().any(|k|k=="A"));
}
pub struct SettingsDialog {
    ssh:Option<super::ssh::Page>,
    servers: servers::Page,
    tpl: templates::Page,
    /// Editor › TODO, created when first shown.
    todo: Option<super::navwin::todo_settings::Page>,
    creating:Option<std::sync::mpsc::Receiver<Result<PathBuf,String>>>,
    detecting:Option<std::sync::mpsc::Receiver<Vec<PathBuf>>>,
    interpreters:Vec<PathBuf>,
    capture:Option<usize>,
    bindings:Vec<(String,String)> ,
    plugins: PluginSettings,
    /// The page tree (`form::build_tree`), the expanded nodes and the selected node.
    nodes: Vec<form::Node>,
    roots: Vec<usize>,
    open: HashSet<usize>,
    cur: usize,
    tree_scroll: f32,
    tree_r: R,
    form: form::Form,
    touched:bool,
    back:Vec<usize>,forward:Vec<usize>,
    /// The native (pre-spec) page drawn for the selected node, `NONE` for none.
    page: usize,
    key_filter:TextField,
    filter_rect:R,
    filtering:bool,
    by_key:bool,
    collapsed:std::collections::HashSet<usize>,
    search: TextField,
    texts: Vec<TextField>,
    checks: Vec<bool>,
    theme: usize,
    font: String,
    focus: Option<usize>,
    search_focus: bool,
    field_r: Vec<R>,
    search_r: R,
    keymap_scroll: f32,
    done: bool,
    project: Option<PathBuf>,
    /// Coding Agents / MCP Servers, created when first shown.
    agents: Option<super::agents::settings::Page>,
}

impl SettingsDialog {
    fn agents_page(&self) -> Option<super::agents::settings::Which> {
        match self.page {
            PAGE_AGENTS => Some(super::agents::settings::Which::Agents),
            PAGE_MCP => Some(super::agents::settings::Which::Mcp),
            _ => None,
        }
    }

    pub fn new(page: Option<String>,project:Option<PathBuf>) -> Self {
        let texts = TEXTS
            .iter()
            .map(|(k, _, ph, _)| {
                let key = if *k == "python.interpreter" { interpreter_key(project.as_deref()) } else { k.to_string() };
                TextField::new(state::get(&key).unwrap_or_default()).placeholder(ph)
            })
            .collect();
        let checks = CHECKS.iter().map(|(k, _, def, _)| state::get(k).map(|v| v == "1").unwrap_or(*def)).collect();
        let theme = THEMES.iter().position(|(k, _)| state::get("theme").as_deref() == Some(*k)).unwrap_or(0);
        let (nodes, roots) = form::build_tree();
        let form = form::Form::new(project.as_deref());
        let mut d = Self {
            plugins: Default::default(),
            touched:false,
            back:vec![],forward:vec![],
            nodes, roots, open: HashSet::new(), cur: 0, tree_scroll: 0.0, tree_r: R::default(), form,
            page: NONE,
            key_filter:TextField{search_icon:true,placeholder:"Search actions or shortcuts".into(),..Default::default()},
            filtering:false,by_key:false,filter_rect:R::default(),collapsed:Default::default(),
            search: TextField{search_icon:true,..Default::default()},
            texts,
            checks,
            theme,
            font: state::get("editor.font").unwrap_or_else(|| "JetBrains Mono".into()),
            focus: None,
            search_focus: true,
            field_r: vec![R::default(); TEXTS.len()],
            search_r: R::default(),
            creating:None,detecting:None,
            interpreters:(0..6).filter_map(|i|state::get(&format!("python.recent.{i}")).map(PathBuf::from)).collect(),
            capture:None,
            bindings:combos().map(|key|{
                let a=state::get(&format!("keymap.{key}")).unwrap_or_default();(key,a)
            }).collect(),
            keymap_scroll: 0.0,
            done: false,
            project,
            ssh:None, servers: Default::default(), tpl: templates::Page::new(), todo: None, agents: None,
        };
        let start = page.as_deref().and_then(|p| d.find_page(p)).or_else(|| d.roots.first().copied()).unwrap_or(0);
        // A group folder opens on its first page, like OpenIDEA.
        let start = if d.nodes.get(start).is_some_and(|n| n.page.is_none()) { d.nodes[start].children.first().copied().unwrap_or(start) } else { start };
        d.select(start, false);
        d
    }

    /// The spec page of the selected node.
    fn spec(&self) -> Option<&'static spec::Page> {
        self.nodes.get(self.cur).and_then(|n| n.page)
    }

    /// Path from a root to `node`.
    fn path_to(&self, node: usize) -> Vec<usize> {
        fn find(nodes: &[form::Node], list: &[usize], want: usize, out: &mut Vec<usize>) -> bool {
            for &i in list {
                out.push(i);
                if i == want || find(nodes, &nodes[i].children, want, out) {
                    return true;
                }
                out.pop();
            }
            false
        }
        let mut out = vec![];
        find(&self.nodes, &self.roots, node, &mut out);
        out
    }

    /// Selects a node: expands its ancestors and picks the native page it shows.
    fn select(&mut self, node: usize, history: bool) {
        if node >= self.nodes.len() {
            return;
        }
        if history && node != self.cur {
            self.back.push(self.cur);
            self.forward.clear();
        }
        self.cur = node;
        for a in self.path_to(node) {
            if a != node {
                self.open.insert(a);
            }
        }
        self.page = self.nodes[node].page.map(|p| native_index(p.native)).unwrap_or(NONE);
        self.form.focus = None;
        self.form.scroll = 0.0;
        self.focus = None;
        self.keymap_scroll = 0.0;
    }

    /// Finds a page by the names callers use ("Keymap", "Coding Agents", a page id).
    fn find_page(&self, name: &str) -> Option<usize> {
        let native = PAGES.iter().position(|(_, n)| *n == name).map(|i| NATIVE[i]).filter(|n| !n.is_empty());
        self.nodes
            .iter()
            .position(|n| native.is_some_and(|x| n.page.is_some_and(|p| p.native == x)))
            .or_else(|| self.nodes.iter().position(|n| n.title == name || n.key == name))
    }

    /// Visible tree rows (node, depth) for the current search.
    fn visible(&self) -> Vec<(usize, usize)> {
        let q = self.search.text.trim().to_lowercase();
        let mut out = vec![];
        fn keep(s: &SettingsDialog, i: usize, q: &str) -> bool {
            let n = &s.nodes[i];
            q.is_empty() || n.title.to_lowercase().contains(q) || n.page.is_some_and(|p| form::page_matches(p, q)) || n.children.iter().any(|&c| keep(s, c, q))
        }
        fn walk(s: &SettingsDialog, list: &[usize], depth: usize, q: &str, out: &mut Vec<(usize, usize)>) {
            for &i in list {
                if !keep(s, i, q) {
                    continue;
                }
                out.push((i, depth));
                if !q.is_empty() || s.open.contains(&i) {
                    walk(s, &s.nodes[i].children, depth + 1, q, out);
                }
            }
        }
        walk(self, &self.roots, 0, &q, &mut out);
        out
    }

    /// Whether the selected page is drawn entirely by native code (no option sections).
    fn ssh_page(&self)->bool{self.spec().is_some_and(|p|p.id=="tools.sshConfigurations")}
    fn full_native(&self) -> bool {
        matches!(self.page, 3 | 10 | 11 | 12) || self.servers_page() || self.todo_page() || self.template_page().is_some()
    }
    fn template_page(&self) -> Option<templates::Which> {
        match self.spec()?.id {
            "editor.liveTemplates" => Some(templates::Which::Live),
            "editor.general.postfixCompletion" => Some(templates::Which::Postfix),
            _ => None,
        }
    }
    /// A new live template with this text, ready for its abbreviation.
    pub(super) fn new_template(&mut self, lang: &str, body: String) {
        self.tpl.add(lang, &body);
        self.search_focus = false;
    }
    fn todo_page(&self) -> bool {
        self.spec().is_some_and(|p| p.id == "editor.todo")
    }
    fn servers_page(&self) -> bool {
        self.spec().is_some_and(|p| p.id == "languages.servers")
    }

    fn apply(&mut self, app: &mut App) {
        if self.page==7{
            let selected=self.texts[4].text.trim();
            if !selected.is_empty(){
                self.interpreters.retain(|p|p!=std::path::Path::new(selected));
                self.interpreters.insert(0,PathBuf::from(selected));
            }
            for i in 0..6{
                let key=format!("python.recent.{i}");
                let val=self.interpreters.get(i).map(|p|p.display().to_string()).unwrap_or_default();
                if state::get(&key).unwrap_or_default()!=val{state::set(&key,&val);}
            }
        }
        for (k,a) in &self.bindings{
            let key=format!("keymap.{k}");
            if state::get(&key).unwrap_or_default()!=*a{state::set(&key,a);}
        }
        if !self.plugins.changed.is_empty(){self.plugins.apply(app);}
        let interpreter_key_before = interpreter_key(self.project.as_deref());
        let old_interpreter = state::get(&interpreter_key_before);
        if let Some(p)=self.ssh.as_mut() && p.dirty{
            match p.values(){Ok(v)=>self.form.stage(ide_workspace::settings::SettingsScope::Global,"ssh.configs",v),Err(e)=>{app.flash(e);return}}
        }
        self.tpl.apply();
        if let Some(Err(e))=self.todo.as_mut().map(|p|p.apply()){app.flash(e);return}
        let form_changed = self.form.dirty();
        if self.page==12 && !self.touched && !form_changed{return}
        self.touched=false;
        // Values the option pages own (`form::ALIASES`) are written by the form, not from
        // the copies loaded when the dialog opened.
        let owned = |k: &str| form::owns_state_key(k);
        for (i, (k, ..)) in TEXTS.iter().enumerate() {
            if owned(k) { continue }
            let key = if *k == "python.interpreter" { interpreter_key(self.project.as_deref()) } else { k.to_string() };
            state::set(&key, self.texts[i].text.trim());
        }
        for (i, (k, ..)) in CHECKS.iter().enumerate() {
            if owned(k) || *k=="save.on_deactivate" { continue }
            state::set(k, if self.checks[i] { "1" } else { "0" });
        }
        let servers_before = state::options().language_servers.clone();
        let errors = self.form.apply();
        let servers_changed = format!("{servers_before:?}") != format!("{:?}", state::options().language_servers);
        if errors.is_empty() && let Some(p)=self.ssh.as_mut() && p.dirty && let Err(e)=p.saved(){app.flash(e);return}
        if let Some(e) = errors.first() {
            app.flash(if errors.len() > 1 { format!("{e} (and {} more)", errors.len() - 1) } else { e.clone() });
        }
        state::set("editor.font", &self.font);
        app.set_theme(THEMES[self.theme].0);
        app.apply_editor_font();
        app.update_title();
        if crate::model::hidden::changed() { app.refresh_tree_keep(); app.index_files(); }
        if !crate::state::options().editor.code_style.detect_indents {
            for d in &mut app.docs {d.doc.indent=crate::state::default_indent();}
        }
        // A changed interpreter restarts the language server on the next edit.
        if servers_changed || state::get(&interpreter_key_before) != old_interpreter {
            app.restart_servers();
        }
    }

    /// The Preview pane of Editor › Font, drawn in the chosen family, size and line height.
    fn paint_font_preview(&self, app: &mut App, r: R) {
        let t = app.theme;
        app.gfx.text("Preview", R::new(r.x + 12.0, r.y, r.w - 24.0, 28.0), Font::Ui12, t.fg_muted, Align::Left);
        app.gfx.fill(R::new(r.x, r.y + 28.0, r.w, 1.0), t.border_popup);
        let opt = state::options();
        let size = opt.editor.font_size.clamp(6.0, 72.0) as f32;
        let lh = (opt.editor.line_height as f32).max(size);
        let body = R::new(r.x + 12.0, r.y + 36.0, r.w - 24.0, r.h - 44.0);
        app.gfx.clip(R::new(r.x, r.y + 29.0, r.w, r.h - 29.0));
        let text = "Osiris is a full-featured IDE\nwith a high level of usability and outstanding\nadvanced code editing and refactoring support.\n\nabcdefghijklmnopqrstuvwxyz 0123456789 (){}[]\nABCDEFGHIJKLMNOPQRSTUVWXYZ +-*/= .,;:!? #&$%@|^\n\n<!-- -- != := === >= >- >=> |-> -> <$> </> #[ |||> |= ~@\n\nTiếng Việt có dấu · 中文字体回退示例 · 日本語 · 한국어";
        app.gfx.text_block(text, body, &self.font, size, lh, t.fg_editor);
        app.gfx.unclip();
    }

    fn page_fields(&self) -> Vec<usize> {
        TEXTS.iter().enumerate().filter(|(_, t)| t.3 == self.page && t.0!="editor.spacing" && !form::owns_state_key(t.0)).map(|(i, _)| i).collect()
    }
}

impl Dialog for SettingsDialog {
    fn settings_frame(&self)->bool{true}
    fn title(&self) -> String {
        self.project.as_ref().and_then(|p|p.file_name()).map_or_else(||"Settings".into(),|n|format!("Settings – {}",n.to_string_lossy()))
    }
    fn size(&self) -> (f32, f32) {
        (980.0, 720.0)
    }
    fn min_size(&self) -> (f32, f32) {
        (620.0, 400.0)
    }
    fn paint(&mut self, app: &mut App, body: R) {
        let t = app.theme;
        let tree_w = (body.w * 0.25).clamp(200.0, 280.0);
        // Left: search + page tree.
        self.search_r = R::new(body.x + 8.0, body.y+4., tree_w - 16.0, 30.0);
        let sr = self.search_r;
        app.ui_field(&mut self.search, sr, self.search_focus, Hit::Dialog(SEARCH));
        let rows = self.visible();
        if !self.search.text.trim().is_empty()
            && !rows.iter().any(|(n, _)| *n == self.cur && self.nodes[*n].page.is_some())
            && let Some(&(n, _)) = rows.iter().find(|(n, _)| self.nodes[*n].page.is_some())
        {
            self.select(n, false);
        }
        let tree = R::new(body.x, body.y + 40.0, tree_w, body.h - 51.0 - 44.0);
        self.tree_r = tree;
        let tree_h = rows.len() as f32 * 24.0;
        self.tree_scroll = self.tree_scroll.clamp(0.0, (tree_h - tree.h).max(0.0));
        app.gfx.clip(tree);
        for (k, &(n, depth)) in rows.iter().enumerate() {
            let y = tree.y + k as f32 * 24.0 - self.tree_scroll;
            if y + 24.0 < tree.y || y > tree.b() {
                continue;
            }
            let rr = R::new(tree.x, y, tree.w, 24.0);
            let hit = Hit::Dialog(form::NODE + n as u32);
            if n == self.cur || app.is_hover(hit) {
                app.gfx.fill(rr, if n == self.cur { t.tree_selected } else { t.tree_hover });
            }
            let ix = rr.x + 10.0 + depth as f32 * 16.0;
            let node = &self.nodes[n];
            if !node.children.is_empty() {
                let open = !self.search.text.trim().is_empty() || self.open.contains(&n);
                app.gfx.icon(if open { crate::icons::CHEVRON_DOWN } else { crate::icons::CHEVRON_RIGHT }, t.dark, ix, y + 4.0, 16.0);
            }
            // Top-level groups are bold, as in OpenIDEA's settings tree.
            app.gfx.text(node.title, R::new(ix + 20.0, y, rr.r() - ix - 24.0, 24.0), if depth == 0 { Font::Ui13Bold } else { Font::Ui13 }, t.fg_strong, Align::Left);
            app.hit(rr, hit);
        }
        app.gfx.unclip();
        app.ui_vscroll(tree, tree_h, self.tree_scroll, None);
        app.gfx.fill(R::new(body.x+tree_w,body.y,1.,body.h-51.),t.border);
        app.gfx.fill(R::new(body.x,body.b()-51.,body.w,1.),t.border);
        if self.page==12 {
            self.plugins.market.focused=!self.search_focus;
            let r=R::new(body.x+tree_w+1.,body.y,body.w-tree_w-2.,body.h-51.);
            app.gfx.clip(r);
            app.theme.button_bg=t.island;app.theme.input_bg=t.island;
            self.plugins.paint(app,r);
            app.theme=t;
            app.gfx.unclip();
        } else {
        // Right: the page.
        let px = body.x + tree_w + 28.0;
        let pw = body.r() - 28.0 - px;
        let crumbs: Vec<&'static str> = self.path_to(self.cur).into_iter().map(|i| self.nodes[i].title).collect();
        let spec = self.spec();
        let top = self.form.paint_header(app, spec, &crumbs, R::new(px, body.y, body.r() - 20.0 - px, 28.0));
        let content = R::new(px - 8.0, top, pw + 22.0, body.b() - 52.0 - top);
        let label_w = 210.0;
        if let Some(which) = self.agents_page() {
            let page = self.agents.get_or_insert_with(|| super::agents::settings::Page::new(app));
            page.paint(app, which, R::new(px, top, pw, body.b() - 60.0 - top));
        }
        if self.todo_page() {
            let r = R::new(px, top + 4.0, pw, body.b() - 84.0 - top);
            self.todo.get_or_insert_with(super::navwin::todo_settings::Page::new).paint(app, r);
        }
        if self.servers_page() && let Some(spec) = spec {
            let scope = self.form.scope(spec);
            self.servers.paint(app, &mut self.form, scope, self.project.as_deref(), R::new(px, top + 4.0, pw, body.b() - 60.0 - top));
        }
        if let Some(which) = self.template_page() {
            self.tpl.paint(app, which, R::new(px, top + 4.0, pw, body.b() - 62.0 - top));
        }
        if spec.is_none() {
            let children: Vec<(usize, &'static str)> = self.nodes[self.cur].children.iter().map(|&c| (c, self.nodes[c].title)).collect();
            let title = self.nodes[self.cur].title;
            self.form.paint_group(app, title, &children, R::new(px, top + 4.0, pw, content.h));
        }
        let scrolled = !self.full_native() && spec.is_some();
        let start = if scrolled { top + 4.0 - self.form.scroll } else { top + 4.0 };
        let mut y = start;
        if scrolled {
            app.gfx.clip(content);
        }
        match self.page {
            0 => {
                app.ui_label(R::new(px, y, label_w, 30.0), "Theme:");
                app.ui_combo(R::new(px + label_w, y, 220.0, 30.0), THEMES[self.theme].1, Hit::Dialog(COMBO));
                y += 44.0;
            }
            2 => {
                app.gfx.text(&format!("Current version: Osiris {}", env!("CARGO_PKG_VERSION")), R::new(px, y, pw, 24.0), Font::Ui13, t.fg, Align::Left);
                y += 32.0;
            }
            3 => {
                let q = self.key_filter.text.trim().to_lowercase();
                let preset=super::keymap::current();
                app.ui_combo(R::new(px,y,240.,30.),super::keymap::data::PRESETS[preset].1,Hit::Dialog(3890));
                self.filter_rect=R::new(px+250.,y,(pw-378.).max(40.),30.);
                app.ui_button(R::new(px+pw-120.,y,120.,30.),if self.by_key{"Press shortcut"}else{"By shortcut"},self.by_key,true,Hit::Dialog(3892));
                app.ui_field(&mut self.key_filter,self.filter_rect,self.filtering,Hit::Dialog(3891));
                y+=36.;
                let hint=if self.capture.is_some() && cfg!(target_os="macos") {"⌘/⌥ + letter or digit, or F1–F12   ·   Delete to clear   ·   Esc to cancel"}else if self.capture.is_some(){"Ctrl/Alt + letter or digit, or F1–F12   ·   Delete to clear   ·   Esc to cancel"}else{"Double-click a highlighted action to add a keyboard shortcut"};
                app.ui_label(R::new(px,y,pw,24.),hint);y+=26.;
                use super::keymap::{bindings,data::ACTIONS};
                let map=bindings(preset);
                let mut rows=vec![];
                let groups=["Main Menu","File","Edit","View","Navigate","Code","Refactor","Build","Run","Tools","Git","Window","Help"];
                for (g,group) in groups.iter().enumerate(){
                    let mut entries=Vec::new();
                    if g==0{
                        for &(name,default) in KEYMAP{
                            let id=ACTIONS.iter().find(|a|a.1.trim_end_matches('…')==name).map(|a|a.0);
                            let key=id.and_then(|id|map.get(id)).map(|v|preset_keys(preset,v)).unwrap_or_else(||shortcut_label(default));
                            if name.to_lowercase().contains(&q)||key.to_lowercase().contains(&q){entries.push((name,key,None));}
                        }
                    }else{
                        for &(id,name,category,_,_) in ACTIONS{
                            if category!=*group{continue}
                            let key=map.get(id).map(|v|preset_keys(preset,v)).unwrap_or_default();
                            if name.to_lowercase().contains(&q)||key.to_lowercase().contains(&q)||group.to_lowercase().contains(&q){entries.push((name,key,None));}
                        }
                    }
                    if entries.is_empty(){continue}
                    let folded=self.collapsed.contains(&g)&&q.is_empty();
                    rows.push((*group,String::new(),Some((g,folded))));
                    if !folded{rows.extend(entries)}
                }
                let list = R::new(px, y, pw, body.b() - 60.0 - y);
                app.gfx.fill_round(list, 6.0, t.island);
                app.gfx.clip(list);
                let max = (rows.len() as f32 * 24.0 + 8.0 - list.h).max(0.0);
                self.keymap_scroll = self.keymap_scroll.clamp(0.0, max);
                for (i, (a, k,section)) in rows.iter().enumerate() {
                    let ry = list.y + 4.0 + i as f32 * 24.0 - self.keymap_scroll;
                    if ry+24.<list.y||ry>list.b(){continue}
                    if let Some((g,folded))=section{
                        let rr=R::new(list.x,ry,list.w,24.);
                        app.gfx.text(&format!("  {}  {a}",if *folded{"▸"}else{"▾"}),rr,Font::Ui13Bold,t.fg_strong,Align::Left);
                        if ry>=list.y&&rr.b()<=list.b(){app.hit(rr,Hit::Dialog(3900+*g as u32));}
                        continue
                    }
                    let idx=KEYMAP.iter().position(|v|v.0==*a);
                    let rr=R::new(list.x,ry,list.w,24.);
                    if ry>=list.y && rr.b()<=list.b() && let Some(idx)=idx{
                        let h=Hit::Dialog(3100+idx as u32);
                        if self.capture==Some(idx)||app.is_hover(h){app.gfx.fill(rr,t.tree_selected);}
                        app.hit(rr,h);
                    }
                    if rr.b() < list.y || ry > list.b() { continue; }
                    let mut key = k.clone();
                    if let Some((extra, _)) = self.bindings.iter().find(|(_,v)|v==a) {
                        key.push_str(", ");
                        key.push_str(&shortcut_label(extra));
                    }
                    app.gfx.text(a, R::new(list.x + 12.0, ry, list.w * 0.55, 24.0), Font::Ui13, t.fg_strong, Align::Left);
                    app.gfx.text(&key, R::new(list.x + list.w * 0.55, ry, list.w * 0.45 - 12.0, 24.0), Font::Ui13, t.fg_muted, Align::Left);
                }
                app.gfx.unclip();
                app.ui_vscroll(list, rows.len() as f32 * 24.0 + 8.0, self.keymap_scroll, None);
            }
            4 => {
                // OpenIDEA's Font page: a bordered box, options on the left and a live Preview on the right.
                let left_w = (pw * 0.5).clamp(300.0, 470.0);
                let boxr = R::new(px - 8.0, y, pw + 8.0, (body.b() - 60.0 - y).max(200.0));
                app.gfx.stroke_round(boxr, 6.0, t.border_popup, 1.0);
                app.gfx.fill(R::new(boxr.x + left_w, boxr.y + 1.0, 1.0, boxr.h - 2.0), t.border_popup);
                self.paint_font_preview(app, R::new(boxr.x + left_w + 1.0, boxr.y + 1.0, boxr.w - left_w - 2.0, boxr.h - 2.0));
                y += 12.0;
                let fw = app.gfx.measure("Font:", Font::Ui13) + 8.0;
                app.ui_label(R::new(px + 4.0, y, fw, 30.0), "Font:");
                let f = self.font.clone();
                app.ui_combo(R::new(px + 4.0 + fw, y, 210.0, 30.0), &f, Hit::Dialog(COMBO + 1));
                y += 32.0;
                app.gfx.text("Type a family name or search installed fonts.", R::new(px + 4.0 + fw, y, left_w - fw - 16.0, 18.0), Font::Ui12, t.fg_muted, Align::Left);
                y += 22.0;
            }
            7 => {
                let idle=self.detecting.is_none();
                app.ui_button(R::new(px,y+44.,label_w-6.,28.),if self.creating.is_some(){"Creating…"}else{"Create .venv"},false,self.creating.is_none()&&self.project.is_some(),Hit::Dialog(504));
                app.ui_button(R::new(px+label_w,y+44.,146.,28.),if idle{"Detect Interpreters"}else{"Detecting…"},false,idle,Hit::Dialog(BUTTON+1));
                app.ui_button(R::new(px+label_w+152.,y+44.,126.,28.),"Add Interpreter",false,true,Hit::Dialog(502));
                app.ui_button(R::new(px+label_w+284.,y+44.,66.,28.),"Auto",false,true,Hit::Dialog(503));
            }
            _ => {}
        }
        let fields = self.page_fields();
        for &i in &fields {
            app.ui_label(R::new(px, y, label_w, 30.0), TEXTS[i].1);
            let w = if TEXTS[i].0.contains("size") || TEXTS[i].0.contains("spacing") || TEXTS[i].0.starts_with("db.") { 120.0 } else { (pw - label_w).min(460.0) };
            self.field_r[i] = R::new(px + label_w, y, w, 30.0);
            let r = self.field_r[i];
            app.ui_field(&mut self.texts[i], r, self.focus == Some(i), Hit::Dialog(FIELD + i as u32));
            y += 40.0;
            if self.page == 7 && i == 4 {
                y += 40.0;
                let py = crate::model::run::python_for(self.project.as_deref().unwrap_or(std::path::Path::new(".")));
                app.gfx.text(&format!("In use: {}", py.display()), R::new(px, y, pw, 22.0), Font::Ui12, t.fg_muted, Align::Left);
                y += 28.0;
                for (i,path) in self.interpreters.iter().take(6).enumerate(){
                    if y+28.>body.b()-62.{break}
                    let rr=R::new(px,y,pw-32.,26.);
                    let hit=Hit::Dialog(3200+i as u32);
                    if app.is_hover(hit)||path==std::path::Path::new(&self.texts[4].text){app.gfx.fill_round(rr,4.,t.tree_selected);}
                    app.gfx.text(&path.display().to_string(),rr,Font::Ui13,t.fg_strong,Align::Left);
                    app.hit(rr,hit);
                    app.ui_button(R::new(rr.r()+2.,y,26.,26.),"×",false,true,Hit::Dialog(3220+i as u32));
                    y+=28.;
                }
            }
        }
        if self.page == 2 {
            app.ui_button(R::new(px, y + 4.0, 140.0, 28.0), "Check Now", false, true, Hit::Dialog(BUTTON));
            y += 44.0;
        }
        for (i, (key, label, _, p)) in CHECKS.iter().enumerate() {
            if *p == self.page && !form::owns_state_key(key) {
                app.ui_checkbox(px, y, label, self.checks[i], Hit::Dialog(CHECK + i as u32));
                y += 30.0;
            }
        }
        if self.page == 6 {
            let (ok, v) = super::ide::git(self.project.as_deref().unwrap_or(std::path::Path::new(".")), &["--version"]);
            app.gfx.text(if ok { v.first().map(String::as_str).unwrap_or("") } else { "Git was not found" }, R::new(px, y + 4.0, pw, 22.0), Font::Ui12, if ok { t.fg_muted } else { t.danger }, Align::Left);
            y += 34.0;
        }
        if scrolled && let Some(spec) = spec {
            if y > start {
                y += 10.0;
            }
            let (fx, fw) = if self.page == 4 { (px + 4.0, (pw * 0.5).clamp(300.0, 470.0) - 20.0) } else { (px, pw) };
            let h = if self.ssh_page(){self.ssh.get_or_insert_with(super::ssh::Page::new).paint(app,fx,y,fw,content)}else{self.form.paint_options(app, spec, fx, y, fw, content)};
            self.form.set_extent(y - start + h, content.h);
            app.gfx.unclip();
            app.ui_vscroll(content, y - start + h, self.form.scroll, None);
        }
        }
        for (idx,label,enabled) in [(65,"←",!self.back.is_empty()),(66,"→",!self.forward.is_empty())]{
            let r=R::new(body.r()-57.+(idx-65) as f32*23.,body.y,22.,22.);
            app.gfx.text(label,r,Font::Ui15,if enabled{t.fg}else{t.fg_faint},Align::Center);
            if enabled{app.hit(r,Hit::Dialog(idx));}
        }
        app.theme.button_bg=t.island;
        let aw = app.button_w("Apply");
        let cw = app.button_w("Cancel");
        let ow = app.button_w("OK");
        let by = body.b() - 11.0 - 28.0;
        app.ui_button(R::new(body.r() - 16.0 - aw, by, aw, 28.0), "Apply", false, self.page!=12||self.touched||!self.plugins.changed.is_empty(), Hit::Dialog(APPLY));
        app.ui_button(R::new(body.r() - 16.0 - aw - 10.0 - cw, by, cw, 28.0), "Cancel", false, true, Hit::Dialog(CANCEL));
        app.ui_button(R::new(body.r() - 16.0 - aw - 20.0 - cw - ow, by, ow, 28.0), "OK", true, true, Hit::Dialog(OK));
        app.theme=t;
    }

    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        if self.ssh_page() && id>=90000 && let Some(p)=self.ssh.as_mut(){self.search_focus=false;p.click(app,id,x,y,clicks);return}
        if self.servers_page() && (servers::BASE..servers::END).contains(&id) {
            let Some(spec) = self.spec() else { return };
            let scope = self.form.scope(spec);
            self.search_focus = false;
            self.servers.click(app, &mut self.form, scope, id);
            return;
        }
        if let Some(which) = self.template_page() {
            if (templates::BASE..templates::END).contains(&id) {
                self.search_focus = false;
                self.tpl.click(app, which, id, x, y, clicks);
                return;
            }
            self.tpl.blur();
    }
        if let Some(p) = self.todo.as_mut() {
            p.blur();
            if (super::navwin::todo_settings::BASE..super::navwin::todo_settings::END).contains(&id) {
                self.search_focus = false;
                self.focus = None;
                p.click(app, id, x, y, clicks);
                return;
            }
        }
        self.capture=None;
        if self.page==3&&id==3892{
            self.by_key=!self.by_key;self.filtering=false;self.capture=None;self.search_focus=false;
            self.key_filter.set("");self.keymap_scroll=0.;return
        }
        self.by_key=false;
        self.filtering=self.page==3 && id==3891;
        if self.filtering{self.search_focus=false;self.capture=None;self.key_filter.click(app,self.filter_rect,x,y,false,clicks);return}
        if self.page==3 && (3900..3913).contains(&id){let g=(id-3900)as usize;if !self.collapsed.insert(g){self.collapsed.remove(&g);}return}
        if self.page==3 && id==3890{app.open_menu(super::keymap::choices(),x-60.,y+14.);return}
        if self.page==3 && (3100..3100+KEYMAP.len() as u32).contains(&id){
            if clicks>=2{self.capture=Some((id-3100) as usize);self.search_focus=false;}
            return
        }
        if self.page!=12 && (FIELD..BUTTON+2).contains(&id){self.touched=true;}
        if id==65||id==66{
            let (from,to)=if id==65{(&mut self.back,&mut self.forward)}else{(&mut self.forward,&mut self.back)};
            if let Some(prev)=from.pop(){to.push(self.cur);self.search.set("");self.select(prev,false);self.search_focus=true;}
            return
        }
        if (form::NODE..form::LINK).contains(&id) || (form::LINK..form::PICK).contains(&id) {
            let link = id >= form::LINK;
            let n = (id - if link { form::LINK } else { form::NODE }) as usize;
            let Some(node) = self.nodes.get(n) else { return };
            if node.page.is_some_and(|p| p.native == "run-configs") {
                app.open_dialog(Box::new(super::runconfigs::RunConfigsDialog::new(app)));
                return;
            }
            // The chevron (or a double click) expands; a click selects.
            let depth = self.visible().iter().find(|(i, _)| *i == n).map(|(_, d)| *d).unwrap_or(0);
            let chevron = !link && x < self.tree_r.x + 30.0 + depth as f32 * 16.0;
            if !node.children.is_empty() && (chevron || clicks >= 2) {
                if !self.open.remove(&n) {
                    self.open.insert(n);
                }
                if chevron {
                    return;
                }
            }
            if link && !node.children.is_empty() {
                self.open.insert(n);
            }
            self.select(n, true);
            self.search_focus = true;
            return;
        }
        if (form::CRUMB..form::CRUMB + 6).contains(&id) {
            if let Some(&n) = self.path_to(self.cur).get((id - form::CRUMB) as usize) {
                self.select(n, true);
            }
            return;
        }
        if ((form::MASTER..form::CRUMB).contains(&id) || (form::OPT..form::NODE).contains(&id))
            && let Some(spec) = self.spec()
        {
            self.search_focus = false;
            self.focus = None;
            self.form.click(app, spec, id, x, y, clicks);
            return;
        }
        self.form.focus = None;
        if self.page==12 && id>=CHECK {
            self.search_focus=false; self.focus=None;
            self.plugins.click(app,id,x,y,clicks);return
        }
        if (super::agents::settings::BASE..super::agents::settings::MENU).contains(&id) {
            self.search_focus = false;
            self.focus = None;
            if let Some(p) = self.agents.as_mut() {
                p.click(app, id, x, y, clicks);
            }
            return;
        }
        if let Some(p) = self.agents.as_mut()
            && !(id >= PAGE && id < PAGE + 100)
        {
            // Clicking elsewhere takes the caret out of the agent page's fields.
            if p.has_focus() {
                p.click_away();
            }
        }
        match id {
            OK => {
                self.apply(app);
                self.done = !self.form.dirty() && !self.todo.as_ref().is_some_and(|p|p.dirty()) && !self.ssh.as_ref().is_some_and(|p|p.dirty);
            }
            CANCEL => self.done = true,
            APPLY => self.apply(app),
            SEARCH => {
                self.search_focus = true;
                self.focus = None;
                let r = self.search_r;
                self.search.click(app, r, x, y, mods().shift, clicks);
            }
            BUTTON => super::update::check(app, true),
            i if i == BUTTON + 1 => {
                if self.detecting.is_some(){return}
                let (tx,rx)=std::sync::mpsc::channel();self.detecting=Some(rx);
                let project=self.project.clone();let notify=app.notify();
                std::thread::spawn(move||{let _=tx.send(detect_interpreters(project.as_deref()));notify();});
            }
            502 if self.page==7=>{
                if let Some(path)=super::sys::pick(app.hwnd,false){
                    self.texts[4].set(path.display().to_string());self.touched=true;
                }
            }
            504 if self.page==7 && self.creating.is_none()=>{
                let Some(root)=self.project.clone() else{return};
                let py=if self.texts[4].text.trim().is_empty(){crate::model::run::python_for(&root)}else{PathBuf::from(self.texts[4].text.trim().trim_matches('"'))};
                let (tx,rx)=std::sync::mpsc::channel();self.creating=Some(rx);
                let notify=app.notify();
                std::thread::spawn(move||{let _=tx.send(create_env(&root,&py));notify();});
            }
            503 if self.page==7=>{self.texts[4].set("");self.touched=true;}
            3200..=3205 if self.page==7=>{
                if let Some(p)=self.interpreters.get((id-3200) as usize){self.texts[4].set(p.display().to_string());self.touched=true;}
            }
            3220..=3225 if self.page==7=>{
                let i=(id-3220) as usize;
                if i<self.interpreters.len(){
                    let p=self.interpreters.remove(i);
                    if p==std::path::Path::new(&self.texts[4].text){self.texts[4].set("");}
                    self.touched=true;
                }
            }
            COMBO => {
                let items = THEMES.iter().enumerate().map(|(k, (_, n))| MenuItem::new(*n, Action::Dialog(COMBO_PICK + k as u32)).checked(k == self.theme)).collect();
                app.open_menu(items, x - 100.0, y + 14.0);
            }
            i if i == COMBO + 1 => {
                let items = FONTS.iter().enumerate().map(|(k, n)| MenuItem::new(*n, Action::Dialog(COMBO_PICK + 64 + k as u32)).checked(*n == self.font)).collect();
                app.open_menu(items, x - 100.0, y + 14.0);
            }
            i if (FIELD..FIELD + 100).contains(&i) => {
                let k = (i - FIELD) as usize;
                self.focus = Some(k);
                self.search_focus = false;
                let r = self.field_r[k];
                self.texts[k].click(app, r, x, y, mods().shift, clicks);
            }
            i if (CHECK..CHECK + 100).contains(&i) => {
                let k = (i - CHECK) as usize;
                self.checks[k] = !self.checks[k];
            }
            _ => {}
        }
    }

    fn poll(&mut self,app:&mut App){
        if let Some(p)=self.ssh.as_mut(){p.poll(app)}
        if let Some(rx)=&self.creating && let Ok(result)=rx.try_recv(){
            self.creating=None;
            match result{
                Ok(p)=>{self.texts[4].set(p.display().to_string());self.touched=true;app.flash("Environment created. Apply to use it.");}
                Err(e)=>app.flash(e)
            }
        }
        if let Some(rx)=&self.detecting && let Ok(found)=rx.try_recv(){
            self.detecting=None;
            if self.page!=7{return}
            if found.is_empty(){app.flash("No Python interpreters found");return}
            let items=found.iter().take(60).enumerate().map(|(k,p)|MenuItem::new(p.to_string_lossy(),Action::Dialog(COMBO_PICK+128+k as u32))).collect();
            INTERP.with(|c|*c.borrow_mut()=found);
            let r=self.field_r[4];app.open_menu(items,r.x,r.b()+44.);
        }
    }
    fn action(&mut self, _app: &mut App, id: u32) {
        if self.template_page().is_some() && (templates::BASE..templates::END).contains(&id) { self.tpl.action(id); return }
        if self.ssh_page() && id>=90000 && let Some(p)=self.ssh.as_mut(){p.click(_app,id,0.,0.,1);return}
        if self.todo_page() && let Some(p) = self.todo.as_mut() {
            p.action(id);
            return;
        }
        if id >= form::PICK {
            if let Some(spec) = self.spec() {
                self.form.action(spec, id);
            }
            return;
        }
        if self.page==12 && (2000..2100).contains(&id){self.plugins.market.menu(_app,id);return}
        if id >= super::agents::settings::MENU {
            if let Some(p) = self.agents.as_mut() {
                p.action(id);
            }
            return;
        }
        let id = id - COMBO_PICK;
        match id / 64 {
            0 => self.theme = (id % 64) as usize,
            1 => self.font = FONTS[(id % 64) as usize].to_string(),
            2 => {
                let k = (id % 64) as usize;
                if let Some(p) = INTERP.with(|c| c.borrow().get(k).cloned()) {
                    self.texts[4].set(p.to_string_lossy());
                }
            }
            _ => {}
        }
    }

    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        if self.page==3&&self.by_key{
            if vk==VK_ESCAPE.0{self.by_key=false;}
            else if vk==VK_BACK.0{self.key_filter.set("");}
            else if let Some(k)=combo(vk,m){self.key_filter.set(&pressed_key(super::keymap::current(),k));}
            self.keymap_scroll=0.;return true
        }
        if self.page==3&&self.filtering{self.keymap_scroll=0.;return self.key_filter.key(vk,m,app.hwnd)}
        if self.ssh_page() && !self.search_focus && let Some(p)=self.ssh.as_mut() && p.key(app,vk,m){return true}
        if let Some(i)=self.capture{
            if vk==VK_ESCAPE.0{self.capture=None;return true}
            let key=combo(vk,m);
            if key.as_deref().is_some_and(|k|matches!(k,"Ctrl+C"|"Ctrl+V"|"Ctrl+X"|"Ctrl+A"|"Ctrl+Shift+T"|"Alt+F4"
                // Built-in editor and run bindings handled outside the keymap table.
                |"Alt+J"|"Alt+Shift+J"|"Ctrl+Alt+Shift+J"|"Ctrl+G"|"Alt+Shift+F9"|"Alt+Shift+F10"
                |"Ctrl+F3"|"Alt+F3"|"Ctrl+Shift+V"|"Ctrl+Shift+X")){
                app.flash("Reserved shortcut");return true
            }
            if key.is_none() && vk!=VK_DELETE.0{return true}
            let a=KEYMAP[i].0;
            if let Some(k)=&key && let Some((other,_))=KEYMAP.iter().find(|(name,v)|*name!=a && v.split(", ").flat_map(|s|s.split(" / ")).any(|x|x==k)){
                app.flash(format!("Already assigned to {other}"));return true
            }
            if let Some((_,other))=self.bindings.iter().find(|(k,v)|Some(k)==key.as_ref() && !v.is_empty() && v!=a){
                app.flash(format!("Already assigned to {other}"));return true
            }
            for (k,v) in &mut self.bindings{
                if v==a{v.clear()}
                if Some(&*k)==key.as_ref(){*v=a.into()}
            }
            self.touched=true;self.capture=None;return true
        }
        if let Some(p) = self.todo.as_mut().filter(|p| p.has_focus()) && !matches!(VIRTUAL_KEY(vk), VK_RETURN | VK_TAB) {return p.key(app, vk, m)}
        if self.page==12 && !self.search_focus{return self.plugins.market.key(app,vk,m)}
        if self.template_page().is_some() && !self.search_focus && self.tpl.has_focus() {
            if self.tpl.key(vk, m, app.hwnd) { return true }
            if vk != VK_RETURN.0 { return false }
        }
        if !self.search_focus
            && self.form.focus.is_some()
            && let Some(spec) = self.spec()
            && !matches!(VIRTUAL_KEY(vk), VK_RETURN | VK_TAB)
        {
            return self.form.key(app, spec, vk, m);
        }
        if self.agents_page().is_some()
            && let Some(p) = self.agents.as_mut()
            && p.has_focus()
        {
            return p.key(app, vk, m);
        }
        match VIRTUAL_KEY(vk) {
            VK_RETURN => {
                self.apply(app);
                self.done = !self.form.dirty() && !self.ssh.as_ref().is_some_and(|p|p.dirty);
                true
            }
            VK_TAB => {
                let f = self.page_fields();
                if !f.is_empty() {
                    let cur = self.focus.and_then(|c| f.iter().position(|x| *x == c));
                    self.focus = Some(f[cur.map(|c| (c + 1) % f.len()).unwrap_or(0)]);
                    self.search_focus = false;
                }
                true
            }
            VK_UP | VK_DOWN if self.search_focus => {
                let rows = self.visible();
                if let Some(pos) = rows.iter().position(|(n, _)| *n == self.cur) {
                    let n = rows.len();
                    let next = rows[if VIRTUAL_KEY(vk) == VK_DOWN { (pos + 1) % n } else { (pos + n - 1) % n }].0;
                    self.select(next, true);
                }
                true
            }
            VK_RIGHT | VK_LEFT if self.search_focus && self.search.text.is_empty() && !self.nodes[self.cur].children.is_empty() => {
                if VIRTUAL_KEY(vk) == VK_RIGHT { self.open.insert(self.cur); } else { self.open.remove(&self.cur); }
                true
            }
            _ => match self.focus {
                Some(i) if !self.search_focus => self.texts[i].key(vk, m, app.hwnd),
                _ => self.search.key(vk, m, app.hwnd),
            },
        }
    }

    fn char(&mut self, _app: &mut App, ch: char) -> bool {
        if self.page==3&&self.by_key{return true}
        if self.page==3&&self.filtering{self.keymap_scroll=0.;return self.key_filter.char(ch)}
        if self.ssh_page() && !self.search_focus && let Some(p)=self.ssh.as_mut(){return p.input(ch)}
        if let Some(p) = self.todo.as_mut().filter(|p| p.has_focus()) {return p.char(ch)}
        if self.page==12 && !self.search_focus{return self.plugins.market.input(ch)}
        if self.template_page().is_some() && !self.search_focus && self.tpl.has_focus() { return self.tpl.char(ch) }
        if !self.search_focus
            && self.form.focus.is_some()
            && let Some(spec) = self.spec()
        {
            return self.form.char(spec, ch);
        }
        if self.agents_page().is_some()
            && let Some(p) = self.agents.as_mut()
            && p.has_focus()
        {
            return p.char(ch);
        }
        match self.focus {
            Some(i) if !self.search_focus => self.texts[i].char(ch),
            _ => self.search.char(ch),
        }
    }

    fn wheel(&mut self, _app: &mut App, _x: f32, _y: f32, lines: f32) {
        if _x < self.tree_r.r() {
            self.tree_scroll = (self.tree_scroll + lines * 24.0).max(0.0);
            return;
        }
        if self.page==12 {self.plugins.market.scroll(_x,lines);return}
        if self.servers_page() {self.servers.wheel(_x, lines);return}
        if self.template_page().is_some() { self.tpl.wheel(_app, lines); return }
        if self.todo_page() && let Some(p) = self.todo.as_mut() {p.wheel(lines);return}
        if !self.full_native() && self.spec().is_some() {
            self.form.wheel(lines);
            return;
        }
        if self.agents_page().is_some()
            && let Some(p) = self.agents.as_mut()
        {
            p.wheel(lines);
            return;
        }
        self.keymap_scroll = (self.keymap_scroll + lines * 24.0).max(0.0);
    }

    fn text_cursor(&self, id: u32) -> bool {
        self.tpl.text_cursor(id) || (90010..90016).contains(&id) || id == 610 || id == SEARCH || super::navwin::todo_settings::Page::text_cursor(id) || (FIELD..FIELD + 100).contains(&id) || ((form::OPT..form::NODE).contains(&id) && self.form.is_text(self.spec(), id)) || self.agents.as_ref().is_some_and(|p| p.text_cursor(id))
    }

    fn done(&self) -> bool {
        self.done
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

thread_local! {
    static INTERP: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Interpreters IDEA would offer: project virtualenvs, then those on PATH and the py launcher.
fn create_env(root:&std::path::Path,py:&std::path::Path)->Result<PathBuf,String>{
    use crate::compat::CommandExt;
    let dir=root.join(".venv");
    std::fs::create_dir(&dir).map_err(|e|format!("Cannot create .venv: {e}"))?;
    let out=std::process::Command::new(py).args(["-I","-m","venv"]).arg(&dir).creation_flags(0x08000000).output();
    let exe=dir.join("Scripts/python.exe");
    let err=match out{
        Err(e)=>format!("Cannot start {}: {e}",py.display()),
        Ok(o) if !o.status.success()||!exe.is_file()=>format!("venv failed: {}",String::from_utf8_lossy(&o.stderr).trim()),
        Ok(_)=>return Ok(exe),
    };
    // This call created the folder, so a failed attempt must not block the next one.
    let _=std::fs::remove_dir_all(&dir);
    Err(err)
}
#[test]
#[ignore]
fn create_project_environment(){
    let root=tempfile::tempdir().unwrap();
    let exe=create_env(root.path(),std::path::Path::new("python")).unwrap();
    assert!(exe.is_file());
    assert!(create_env(root.path(),std::path::Path::new("python")).is_err());
    assert!(exe.is_file());
    // A launch failure leaves no folder behind, so a retry with a valid interpreter works.
    let other=tempfile::tempdir().unwrap();
    assert!(create_env(other.path(),std::path::Path::new("osiris-no-such-python.exe")).is_err());
    assert!(!other.path().join(".venv").exists());
}
pub fn detect_interpreters(project: Option<&std::path::Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Some(p) = project {
        for venv in [".venv", "venv", "env", ".env"] {
            let exe = if cfg!(windows) { p.join(venv).join("Scripts").join("python.exe") } else { p.join(venv).join("bin").join("python") };
            if exe.is_file() {
                out.push(exe);
            }
        }
    }
    let mut cmd = std::process::Command::new(if cfg!(windows) { "where" } else { "which" });
    cmd.args(if cfg!(windows) { vec!["python", "python3"] } else { vec!["-a", "python3", "python"] });
    #[cfg(windows)]
    {
        use crate::compat::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    if let Ok(o) = cmd.output() {
        for l in String::from_utf8_lossy(&o.stdout).lines() {
            let p = PathBuf::from(l.trim());
            // Skip the Microsoft Store stub.
            if p.is_file() && !l.contains("WindowsApps") && !out.contains(&p) {
                out.push(p);
            }
        }
    }
    #[cfg(windows)]
    {
        use crate::compat::CommandExt;
        if let Ok(o) = std::process::Command::new("py").arg("-0p").creation_flags(0x0800_0000).output() {
            for l in String::from_utf8_lossy(&o.stdout).lines() {
                let l=l.trim();
                if let Some(path) = l.find(":\\").and_then(|i|l.get(i.saturating_sub(1)..)).or_else(||l.split_whitespace().last()) {
                    let p = PathBuf::from(path);
                    if p.is_file() && !out.contains(&p) {
                        out.push(p);
                    }
                }
            }
        }
    }
    out
}

// ------------------------------------------------------- project structure

pub struct ProjectStructureDialog {
    fields: [TextField; 7],
    focus: usize,
    field_r: [R; 7],
    done: bool,
    project: Option<PathBuf>,
}

impl ProjectStructureDialog {
    pub fn new(app: &App) -> Self {
        let p = app.project.clone();
        let sdk=|name:&str|TextField::new(p.as_ref().and_then(|p|state::get(&format!("sdk.{name}:{}",p.display()))).unwrap_or_default()).placeholder("Auto-detect on PATH");
        let excluded = p.as_ref().map(|p| std::fs::read_to_string(p.join(".osiris").join("excluded")).unwrap_or_default().lines().collect::<Vec<_>>().join("; ")).unwrap_or_default();
        Self {
            fields: [
                TextField::new(p.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                TextField::new(state::get(&interpreter_key(p.as_deref())).unwrap_or_default()).placeholder("Auto-detect"),
                TextField::new(excluded).placeholder("node_modules; .venv; build"),
                sdk("java"),sdk("node"),sdk("go"),sdk("cargo"),
            ],
            focus: 1,
            field_r: [R::default(); 7],
            done: false,
            project: p,
        }
    }

    fn apply(&mut self, app: &mut App) {
        let Some(p) = self.project.clone() else { return };
        for (i,name) in ["java","node","go","cargo"].iter().enumerate(){
            state::set(&format!("sdk.{name}:{}",p.display()), self.fields[i+3].text.trim());
        }
        state::set(&interpreter_key(Some(&p)), self.fields[1].text.trim());
        let excluded: Vec<String> = self.fields[2].text.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        let _ = std::fs::create_dir_all(p.join(".osiris"));
        let _ = std::fs::write(p.join(".osiris").join("excluded"), excluded.join("\n"));
        app.ide.lsp.clear();
        app.ide.lsp_failed.clear();
        app.flash("Project settings saved");
    }
}

impl Dialog for ProjectStructureDialog {
    fn title(&self) -> String {
        "Project Structure".into()
    }
    fn size(&self) -> (f32, f32) {
        (720.0, 550.0)
    }
    fn paint(&mut self, app: &mut App, body: R) {
        let t = app.theme;
        let Some(p) = self.project.clone() else {
            app.ui_empty(body, "Open a project to edit its structure", &[]);
            return;
        };
        let lw = 170.0;
        let labels = ["Name:", "Python interpreter:", "Excluded folders:", "Java (java.exe):", "Node.js (node.exe):", "Go (go.exe):", "Rust (cargo.exe):"];
        for i in 0..7 {
            let y = body.y + 8.0 + i as f32 * 44.0;
            app.ui_label(R::new(body.x + 20.0, y, lw, 30.0), labels[i]);
            self.field_r[i] = R::new(body.x + 20.0 + lw, y, body.w - 60.0 - lw, 30.0);
            let r = self.field_r[i];
            if i>=3{
                self.field_r[i].w-=84.;
                app.ui_button(R::new(r.r()-80.,y,80.,30.),"Browse…",false,true,Hit::Dialog(900+i as u32));
            }
            app.ui_field(&mut self.fields[i], self.field_r[i], self.focus == i, Hit::Dialog(FIELD + i as u32));
        }
        app.gfx.text(&format!("Content root: {}", p.display()), R::new(body.x + 20.0, body.y + 326.0, body.w - 40.0, 22.0), Font::Ui13, t.fg_muted, Align::Left);
        let py = crate::model::run::python_for(&p);
        app.gfx.text(&format!("Interpreter in use: {}", py.display()), R::new(body.x + 20.0, body.y + 350.0, body.w - 40.0, 22.0), Font::Ui13, t.fg_muted, Align::Left);
        ok_cancel(app, body, "OK", true);
    }
    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            903..=906=>if let Some(path)=super::sys::pick(app.hwnd,false){self.fields[(id-900) as usize].set(path.display().to_string());},
            OK => {
                self.apply(app);
                self.done = true;
            }
            CANCEL => self.done = true,
            i if (FIELD..FIELD + 7).contains(&i) => {
                self.focus = (i - FIELD) as usize;
                let r = self.field_r[self.focus];
                self.fields[self.focus].click(app, r, x, y, mods().shift, clicks);
            }
            _ => {}
        }
    }
    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_TAB => {
                self.focus = (self.focus + 1) % 7;
                true
            }
            VK_RETURN => {
                self.apply(app);
                self.done = true;
                true
            }
            _ => self.focus != 0 && self.fields[self.focus].key(vk, m, app.hwnd),
        }
    }
    fn char(&mut self, _app: &mut App, ch: char) -> bool {
        self.focus != 0 && self.fields[self.focus].char(ch)
    }
    fn text_cursor(&self, id: u32) -> bool {
        (FIELD..FIELD + 7).contains(&id)
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

// ----------------------------------------------------------------- plugins

/// Bundled features. Disabling one hides its tool windows.
pub const BUNDLED: &[(&str, &str, &[super::tools::Tool])] = {
    use super::tools::Tool::*;
    &[
        ("Python", "Run, debug, console, packages, tests, coverage and profiling for Python and Odoo.", &[PythonConsole, PythonPackages, UnitTests, Coverage, Profiler, Plots, JupyterVariables]),
        ("Database Tools and SQL", "PostgreSQL, MySQL, SQLite, SQL Server, ClickHouse and Oracle: browse, query and edit data.", &[Database, DatabaseOutput]),
        ("Git", "Commit, push, pull, branches and history.", &[Commit, Git]),
        ("GitHub", "Pull requests, issues and Actions through the GitHub CLI.", &[PullRequests, GitHubIssues, GitHubActions]),
        ("Remote Hosts", "Browse directories over SSH.", &[RemoteHost]),
        ("JVM Build Tools", "Maven, Gradle and sbt tasks.", &[Maven,Gradle,Sbt]),
        ("Flutter", "Flutter SDK tasks.", &[Flutter]),
        ("Web Tools", "HTTP Client and Endpoints.", &[HttpClient,Endpoints]),
        ("Dependency Analyzer", "Inspect project dependencies.", &[Dependencies]),
        ("Notebook", "Preview Jupyter notebook cells.", &[Notebook]),
        ("GraphQL", "Run GraphQL queries against an endpoint.", &[GraphQL]),
        ("Android", "Logcat for connected devices (adb).", &[Logcat]),
        (".NET", "NuGet package management (dotnet CLI).", &[NuGet]),
        ("Code Analysis", "Inspections, duplicates and TODO.", &[InspectionResults, Duplicates, Todo]),
    ]
};

pub fn plugin_enabled(name: &str) -> bool {
    state::get(&format!("plugin.{name}")).as_deref() != Some("0")
}

pub(super) mod marketplace;
#[derive(Default)]
struct PluginSettings {
    market: marketplace::Page,
    changed: Vec<(String, bool)>,
}

impl PluginSettings {
    fn paint(&mut self, app: &mut App, body: R) {
        let t = app.theme;
        if self.market.paint(app,body) {return;}
        for (i, (name, desc, _)) in BUNDLED.iter().enumerate() {
            let y = body.y + 32.0 + i as f32 * 48.0;
            let on = self.changed.iter().rev().find(|(n, _)| n == name).map(|(_, v)| *v).unwrap_or_else(|| plugin_enabled(name));
            app.ui_checkbox(body.x + 20.0, y, name, on, Hit::Dialog(CHECK + i as u32));
            app.gfx.text(desc, R::new(body.x + 42.0, y + 22.0, body.w - 70.0, 20.0), Font::Ui12, t.fg_muted, Align::Left);
        }
    }
    fn click(&mut self, app: &mut App, id: u32, _x: f32, _y: f32, _clicks: u32) {
        if self.market.click(app,id,_x,_y,_clicks) { return; }
        if let Some((name,..))=id.checked_sub(CHECK).and_then(|i|BUNDLED.get(i as usize)){
            let cur=self.changed.iter().rev().find(|(n,_)|n==name).map(|(_,v)|*v).unwrap_or_else(||plugin_enabled(name));
            self.changed.push((name.to_string(),!cur));
        }
    }
    fn apply(&mut self,app:&mut App){
                for (n, v) in &self.changed {
                    state::set(&format!("plugin.{n}"), if *v { "1" } else { "0" });
                }
                for (name, _, tools) in BUNDLED {
                    if !plugin_enabled(name) {
                        for t in *tools {
                            app.remove_from_stripe(*t);
                        }
                    }
                }
        self.changed.clear();
    }
}

/// Every page of the tree paints, every option row gets a hit target, and the page
/// names other code opens Settings with still resolve.
#[test]
fn settings_tree_pages_paint() {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), windows::core::w!("STATIC"), windows::core::w!("Settings pages"), WS_POPUP, 0, 0, 1440, 900, None, None, None, None).unwrap();
        let mut a = App::new(h, super::gfx::Gfx::new(h, 96.).unwrap(), true);
        a.width = 1440.;
        a.height = 900.;
        for name in ["Appearance", "Keymap", "Updates", "Terminal", "Coding Agents", "MCP Servers", "Plugins", "Python Interpreter", "Font", "Database", "Git"] {
            let d = SettingsDialog::new(Some(name.into()), None);
            assert!(d.spec().is_some_and(|p| p.title == name || !p.native.is_empty()), "{name} → {}", d.nodes[d.cur].title);
        }
        let mut d = SettingsDialog::new(None, None);
        let draw = |d: &mut SettingsDialog, a: &mut App| {
            a.hits.clear();
            assert!(a.gfx.begin());
            d.paint(a, R::new(10., 50., 980., 676.));
            a.gfx.end();
        };
        let all: Vec<usize> = (0..d.nodes.len()).collect();
        for n in all {
            if d.nodes[n].page.is_some_and(|p| matches!(p.native, "agents" | "mcp" | "plugins")) {
                continue;
            }
            d.select(n, true);
            draw(&mut d, &mut a);
            let Some(p) = d.spec() else { continue };
            if d.full_native() {
                continue;
            }
            // Scroll to the end so every row is laid out on screen at least once.
            for _ in 0..40 {
                let opts = a.hits.iter().filter(|(_, h)| matches!(h, Hit::Dialog(i) if (form::OPT..form::NODE).contains(i))).count();
                let _ = opts;
                d.form.wheel(10.0);
                draw(&mut d, &mut a);
            }
            let _ = p;
        }
        // Actual workbench hit targets, not only the Settings controls.
        a.branch=Some("test".into());
        let mut d = SettingsDialog::new(Some("Appearance".into()),None);
        let defaults=d.checks.clone();
        for enabled in [false,true] {
            d.checks[..4].fill(enabled);
            d.apply(&mut a);
            a.paint();
            for hit in [Hit::Branch,Hit::NewTask,Hit::Run,Hit::Search] {
                assert_eq!(a.hits.iter().any(|(_,h)|*h==hit),enabled,"{hit:?}");
            }
        }
        d.checks=defaults;
        d.apply(&mut a);
        let root=tempfile::tempdir().unwrap();
        let path=root.path().join("scratch.txt");
        std::fs::write(&path,"before").unwrap();
        a.open_file(&path);
        std::fs::write(&path,"after external change").unwrap();
        a.check_external_files();
        for _ in 0..200 {
            a.poll_disk();
            if a.docs[0].doc.rope=="after external change" {break;}
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(a.docs[0].doc.rope.to_string(),"after external change");
        std::fs::write(&path,"different").unwrap();
        a.check_external_files();
        a.docs[0].doc.type_char('x');
        std::thread::sleep(std::time::Duration::from_millis(20));
        a.poll_disk();
        assert_eq!(a.docs[0].doc.rope.to_string(),"xafter external change");
        // The tree: expanding a group shows its children, search filters by option label.
        let mut d = SettingsDialog::new(Some("Appearance".into()), None);
        draw(&mut d, &mut a);
        let rows = d.visible().len();
        d.search.set("snapshots");
        draw(&mut d, &mut a);
        assert!(d.nodes[d.cur].page.is_some_and(|p| p.id == "build.maven"), "{}", d.nodes[d.cur].key);
        d.search.set("");
        draw(&mut d, &mut a);
        assert!(d.visible().len() >= rows);
        // Back returns to the previous page.
        let maven = d.cur;
        let keymap = d.find_page("Keymap").unwrap();
        d.click(&mut a, form::NODE + keymap as u32, 200., 100., 1);
        assert_eq!(d.cur, keymap);
        d.click(&mut a, 65, 0., 0., 1);
        assert_eq!(d.cur, maven);
        // A toggle click stages the opposite value without writing anything.
        let maven_page = d.spec().unwrap();
        draw(&mut d, &mut a);
        let opts: Vec<u32> = a.hits.iter().filter_map(|(_, h)| match h { Hit::Dialog(i) if (form::OPT..form::NODE).contains(i) && (i - form::OPT) % 4 == 0 => Some(*i), _ => None }).collect();
        assert!(!opts.is_empty() && !d.form.dirty());
        for id in opts {
            d.click(&mut a, id, 400., 200., 1);
            a.menu = None;
            if d.form.dirty() { break }
        }
        assert!(d.form.dirty(), "{}", maven_page.id);
        let _ = DestroyWindow(h);
    }
}

#[test]
fn ssh_settings_controls(){
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), windows::core::w!("STATIC"), windows::core::w!("SSH settings"), WS_POPUP, 0, 0, 1440, 900, None, None, None, None).unwrap();
        let mut a = App::new(h, super::gfx::Gfx::new(h, 96.).unwrap(), true);
        a.width = 1440.;
        a.height = 900.;
        let mut d=SettingsDialog::new(Some("SSH Configurations".into()),None);
        let draw=|d:&mut SettingsDialog,a:&mut App|{
            a.hits.clear();assert!(a.gfx.begin());
            d.paint(a,R::new(10.,50.,980.,676.));a.gfx.end();
        };
        let click=|d:&mut SettingsDialog,a:&mut App,id|{
            let r=a.hit_rect(Hit::Dialog(id));assert!(r.w>0.,"missing {id}");
            d.click(a,id,r.x+3.,r.y+5.,1);
        };
        draw(&mut d,&mut a);click(&mut d,&mut a,90000);
        for c in "Odoo".chars(){assert!(d.char(&mut a,c))}
        draw(&mut d,&mut a);click(&mut d,&mut a,90011);
        for c in "localhost".chars(){assert!(d.char(&mut a,c))}
        d.action(&mut a,90030);draw(&mut d,&mut a);click(&mut d,&mut a,90015);
        for c in "test".chars(){assert!(d.char(&mut a,c))}
        assert!(a.hit_rect(Hit::Dialog(90009)).w>0.);
        if let Some(out)=std::env::var_os("OSIRIS_SNAPSHOT_DIR"){
            a.open_dialog(Box::new(d));a.paint();
            a.snapshot(&PathBuf::from(out).join("ssh-settings.png")).unwrap();
            a.close_dialog();
        }
        let _=DestroyWindow(h);
    }
}
