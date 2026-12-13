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
use std::path::PathBuf;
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
const PAGES: [(&str, &str); 10] = [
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
];

/// Text settings: (state key, label, placeholder, page).
const TEXTS: [(&str, &str, &str, usize); 9] = [
    ("update.repo", "GitHub repository:", "owner/osiris", 2),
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
const CHECKS: [(&str, &str, bool, usize); 10] = [
    ("toolbar.run", "Show the Run widget in the main toolbar", true, 0),
    ("toolbar.search", "Show Search Everywhere in the main toolbar", true, 0),
    ("toolbar.vcs", "Show the VCS widget in the main toolbar", true, 0),
    ("startup.reopen", "Reopen last project on startup", true, 1),
    ("exit.confirm", "Confirm before exiting the IDE", false, 1),
    ("save.on_deactivate", "Save files when switching to a different application", true, 1),
    ("update.auto", "Check for updates automatically", true, 2),
    ("editor.whitespace", "Show whitespace characters", false, 5),
    ("editor.autopopup", "Show code completion automatically while typing", true, 5),
    ("db.confirm_dml", "Confirm before running UPDATE / DELETE without WHERE", true, 9),
];

const THEMES: [(&str, &str); 3] = [("light", "Islands Light"), ("dark", "Islands Dark"), ("system", "Sync with OS")];
const FONTS: [&str; 6] = ["JetBrains Mono", "Cascadia Mono", "Cascadia Code", "Consolas", "Fira Code", "Courier New"];

/// The default keymap, as shown on the Keymap page.
pub const KEYMAP: &[(&str, &str)] = &[
    ("Search Everywhere", "Double Shift"),
    ("Run Anything", "Double Ctrl"),
    ("Go to File", "Ctrl+Shift+N"),
    ("Recent Files", "Ctrl+E"),
    ("Find", "Ctrl+F"),
    ("Find in Files", "Ctrl+Shift+F"),
    ("Find Next / Previous", "F3 / Shift+F3"),
    ("Go to Declaration", "Ctrl+B, Ctrl+Click, F12"),
    ("Find Usages", "Alt+F7"),
    ("Quick Documentation", "Ctrl+Q"),
    ("Code Completion", "Ctrl+Space"),
    ("Comment with Line Comment", "Ctrl+/"),
    ("Duplicate Line or Selection", "Ctrl+D"),
    ("Delete Line", "Ctrl+Y"),
    ("Move Line Up / Down", "Alt+Shift+Up / Down"),
    ("Extend Selection", "Ctrl+W"),
    ("Undo / Redo", "Ctrl+Z / Ctrl+Shift+Z"),
    ("Save All", "Ctrl+S"),
    ("Close Tab", "Ctrl+F4"),
    ("Switch Tabs", "Ctrl+Tab, Alt+Left / Right"),
    ("Run", "Shift+F10"),
    ("Debug", "Shift+F9"),
    ("Stop", "Ctrl+F2"),
    ("Toggle Line Breakpoint", "Ctrl+F8"),
    ("Step Over / Into / Out", "F8 / F7 / Shift+F8"),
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

pub struct SettingsDialog {
    page: usize,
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
}

impl SettingsDialog {
    pub fn new(page: Option<String>) -> Self {
        let project = super::with_app_ref(|a| a.project.clone()).flatten();
        let texts = TEXTS
            .iter()
            .map(|(k, _, ph, _)| {
                let key = if *k == "python.interpreter" { interpreter_key(project.as_deref()) } else { k.to_string() };
                TextField::new(state::get(&key).unwrap_or_default()).placeholder(ph)
            })
            .collect();
        let checks = CHECKS.iter().map(|(k, _, def, _)| state::get(k).map(|v| v == "1").unwrap_or(*def)).collect();
        let theme = THEMES.iter().position(|(k, _)| state::get("theme").as_deref() == Some(*k)).unwrap_or(0);
        let page = page.and_then(|p| PAGES.iter().position(|(_, n)| *n == p)).unwrap_or(0);
        Self {
            page,
            search: TextField::default().placeholder("Search settings"),
            texts,
            checks,
            theme,
            font: state::get("editor.font").unwrap_or_else(|| "JetBrains Mono".into()),
            focus: None,
            search_focus: true,
            field_r: vec![R::default(); TEXTS.len()],
            search_r: R::default(),
            keymap_scroll: 0.0,
            done: false,
            project,
        }
    }

    fn visible_pages(&self) -> Vec<usize> {
        let q = self.search.text.to_lowercase();
        (0..PAGES.len())
            .filter(|&i| {
                q.is_empty()
                    || PAGES[i].1.to_lowercase().contains(&q)
                    || PAGES[i].0.to_lowercase().contains(&q)
                    || TEXTS.iter().any(|(_, l, _, p)| *p == i && l.to_lowercase().contains(&q))
                    || CHECKS.iter().any(|(_, l, _, p)| *p == i && l.to_lowercase().contains(&q))
                    || (i == 3 && KEYMAP.iter().any(|(a, _)| a.to_lowercase().contains(&q)))
            })
            .collect()
    }

    fn apply(&mut self, app: &mut App) {
        for (i, (k, ..)) in TEXTS.iter().enumerate() {
            let key = if *k == "python.interpreter" { interpreter_key(self.project.as_deref()) } else { k.to_string() };
            state::set(&key, self.texts[i].text.trim());
        }
        for (i, (k, ..)) in CHECKS.iter().enumerate() {
            state::set(k, if self.checks[i] { "1" } else { "0" });
        }
        state::set("editor.font", &self.font);
        app.set_theme(THEMES[self.theme].0);
        app.apply_editor_font();
        // A changed interpreter restarts the language server on the next edit.
        app.ide.lsp.clear();
        app.ide.lsp_failed.clear();
        app.lsp_sync();
    }

    fn page_fields(&self) -> Vec<usize> {
        TEXTS.iter().enumerate().filter(|(_, t)| t.3 == self.page).map(|(i, _)| i).collect()
    }
}

impl Dialog for SettingsDialog {
    fn title(&self) -> String {
        "Settings".into()
    }
    fn size(&self) -> (f32, f32) {
        (980.0, 660.0)
    }
    fn paint(&mut self, app: &mut App, body: R) {
        let t = app.theme;
        let tree_w = 250.0;
        // Left: search + page tree.
        self.search_r = R::new(body.x + 12.0, body.y, tree_w - 12.0, 30.0);
        let sr = self.search_r;
        app.ui_field(&mut self.search, sr, self.search_focus, Hit::Dialog(SEARCH));
        let pages = self.visible_pages();
        if !pages.contains(&self.page)
            && let Some(&p) = pages.first()
        {
            self.page = p;
        }
        let mut y = body.y + 40.0;
        let mut last_group = "";
        for &i in &pages {
            let (g, name) = PAGES[i];
            if g != last_group && !g.is_empty() {
                app.gfx.text(g, R::new(body.x + 18.0, y, tree_w - 20.0, 24.0), Font::Ui13, t.fg_muted, Align::Left);
                y += 24.0;
            }
            last_group = g;
            let rr = R::new(body.x + 8.0, y, tree_w - 4.0, 24.0);
            let depth = if g.is_empty() { 0 } else { 1 };
            app.ui_tree_row(rr, depth, false, false, None, name, "", i == self.page, true, Hit::Dialog(PAGE + i as u32));
            y += 24.0;
        }
        app.gfx.fill(R::new(body.x + tree_w + 10.0, body.y - 6.0, 1.0, body.h - 56.0), t.border);
        // Right: the page.
        let px = body.x + tree_w + 28.0;
        let pw = body.r() - 20.0 - px;
        let (g, name) = PAGES[self.page];
        let crumb = if g.is_empty() { name.to_string() } else { format!("{g}  ›  {name}") };
        app.gfx.text(&crumb, R::new(px, body.y, pw, 28.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        let mut y = body.y + 40.0;
        let label_w = 210.0;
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
                let q = self.search.text.to_lowercase();
                let rows: Vec<&(&str, &str)> = KEYMAP.iter().filter(|(a, k)| q.is_empty() || a.to_lowercase().contains(&q) || k.to_lowercase().contains(&q)).collect();
                let list = R::new(px, y, pw, body.b() - 60.0 - y);
                app.gfx.fill_round(list, 6.0, t.island);
                app.gfx.clip(list);
                let max = (rows.len() as f32 * 24.0 + 8.0 - list.h).max(0.0);
                self.keymap_scroll = self.keymap_scroll.clamp(0.0, max);
                for (i, (a, k)) in rows.iter().enumerate() {
                    let ry = list.y + 4.0 + i as f32 * 24.0 - self.keymap_scroll;
                    app.gfx.text(a, R::new(list.x + 12.0, ry, list.w * 0.55, 24.0), Font::Ui13, t.fg_strong, Align::Left);
                    app.gfx.text(k, R::new(list.x + list.w * 0.55, ry, list.w * 0.45 - 12.0, 24.0), Font::Ui13, t.fg_muted, Align::Left);
                }
                app.gfx.unclip();
                app.ui_vscroll(list, rows.len() as f32 * 24.0 + 8.0, self.keymap_scroll, None);
            }
            4 => {
                app.ui_label(R::new(px, y, label_w, 30.0), "Font:");
                let f = self.font.clone();
                app.ui_combo(R::new(px + label_w, y, 260.0, 30.0), &f, Hit::Dialog(COMBO + 1));
                y += 44.0;
            }
            7 => {
                app.ui_button(R::new(px + label_w, y + 44.0, 150.0, 28.0), "Detect Interpreters", false, true, Hit::Dialog(BUTTON + 1));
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
            }
        }
        if self.page == 2 {
            app.ui_button(R::new(px, y + 4.0, 140.0, 28.0), "Check Now", false, true, Hit::Dialog(BUTTON));
            y += 44.0;
        }
        for (i, (_, label, _, p)) in CHECKS.iter().enumerate() {
            if *p == self.page {
                app.ui_checkbox(px, y, label, self.checks[i], Hit::Dialog(CHECK + i as u32));
                y += 30.0;
            }
        }
        if self.page == 4 {
            let size: f32 = self.texts[1].text.trim().parse().unwrap_or(13.0);
            let preview = R::new(px, y + 10.0, pw, 120.0);
            app.gfx.fill_round(preview, 6.0, t.island);
            app.gfx.text(&format!("{} {}pt — def odoo_model(self): return self.env['res.partner']", self.font, size), R::new(preview.x + 12.0, preview.y + 10.0, preview.w - 24.0, 24.0), Font::Code, t.fg_editor, Align::Left);
        }
        if self.page == 6 {
            let (ok, v) = super::ide::git(self.project.as_deref().unwrap_or(std::path::Path::new(".")), &["--version"]);
            app.gfx.text(if ok { v.first().map(String::as_str).unwrap_or("") } else { "Git was not found" }, R::new(px, y + 4.0, pw, 22.0), Font::Ui12, if ok { t.fg_muted } else { t.danger }, Align::Left);
        }
        let aw = app.button_w("Apply");
        let cw = app.button_w("Cancel");
        let ow = app.button_w("OK");
        let by = body.b() - 16.0 - 28.0;
        app.ui_button(R::new(body.r() - 16.0 - aw, by, aw, 28.0), "Apply", false, true, Hit::Dialog(APPLY));
        app.ui_button(R::new(body.r() - 16.0 - aw - 10.0 - cw, by, cw, 28.0), "Cancel", false, true, Hit::Dialog(CANCEL));
        app.ui_button(R::new(body.r() - 16.0 - aw - 20.0 - cw - ow, by, ow, 28.0), "OK", true, true, Hit::Dialog(OK));
    }

    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            OK => {
                self.apply(app);
                self.done = true;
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
                // Remember the list so the menu pick can map back to a path.
                let found = detect_interpreters(self.project.as_deref());
                if found.is_empty() {
                    app.flash("No Python interpreters found");
                } else {
                    let items: Vec<MenuItem> = found.iter().take(60).enumerate().map(|(k, p)| MenuItem::new(p.to_string_lossy(), Action::Dialog(COMBO_PICK + 2 * 64 + k as u32))).collect();
                    INTERP.with(|c| *c.borrow_mut() = found);
                    app.open_menu(items, x, y + 12.0);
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
            i if (PAGE..PAGE + 100).contains(&i) => self.page = (i - PAGE) as usize,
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

    fn action(&mut self, _app: &mut App, id: u32) {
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
        match VIRTUAL_KEY(vk) {
            VK_RETURN => {
                self.apply(app);
                self.done = true;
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
                let pages = self.visible_pages();
                if let Some(pos) = pages.iter().position(|p| *p == self.page) {
                    let n = pages.len();
                    self.page = pages[if VIRTUAL_KEY(vk) == VK_DOWN { (pos + 1) % n } else { (pos + n - 1) % n }];
                }
                true
            }
            _ => match self.focus {
                Some(i) if !self.search_focus => self.texts[i].key(vk, m, app.hwnd),
                _ => self.search.key(vk, m, app.hwnd),
            },
        }
    }

    fn char(&mut self, _app: &mut App, ch: char) -> bool {
        match self.focus {
            Some(i) if !self.search_focus => self.texts[i].char(ch),
            _ => self.search.char(ch),
        }
    }

    fn wheel(&mut self, _app: &mut App, _x: f32, _y: f32, lines: f32) {
        self.keymap_scroll = (self.keymap_scroll + lines * 24.0).max(0.0);
    }

    fn text_cursor(&self, id: u32) -> bool {
        id == SEARCH || (FIELD..FIELD + 100).contains(&id)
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
        use std::os::windows::process::CommandExt;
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
        use std::os::windows::process::CommandExt;
        if let Ok(o) = std::process::Command::new("py").arg("-0p").creation_flags(0x0800_0000).output() {
            for l in String::from_utf8_lossy(&o.stdout).lines() {
                if let Some(path) = l.split_whitespace().last() {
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
    fields: [TextField; 3],
    focus: usize,
    field_r: [R; 3],
    done: bool,
    project: Option<PathBuf>,
}

impl ProjectStructureDialog {
    pub fn new(app: &App) -> Self {
        let p = app.project.clone();
        let excluded = p.as_ref().map(|p| std::fs::read_to_string(p.join(".osiris").join("excluded")).unwrap_or_default().lines().collect::<Vec<_>>().join("; ")).unwrap_or_default();
        Self {
            fields: [
                TextField::new(p.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                TextField::new(state::get(&interpreter_key(p.as_deref())).unwrap_or_default()).placeholder("Auto-detect"),
                TextField::new(excluded).placeholder("node_modules; .venv; build"),
            ],
            focus: 1,
            field_r: [R::default(); 3],
            done: false,
            project: p,
        }
    }

    fn apply(&mut self, app: &mut App) {
        let Some(p) = self.project.clone() else { return };
        state::set(&interpreter_key(Some(&p)), self.fields[1].text.trim());
        let excluded: Vec<String> = self.fields[2].text.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        let _ = std::fs::create_dir_all(p.join(".osiris"));
        let _ = std::fs::write(p.join(".osiris").join("excluded"), excluded.join("\n"));
        app.ide.lsp.clear();
        app.ide.lsp_failed.clear();
        app.open_project(&p);
    }
}

impl Dialog for ProjectStructureDialog {
    fn title(&self) -> String {
        "Project Structure".into()
    }
    fn size(&self) -> (f32, f32) {
        (720.0, 380.0)
    }
    fn paint(&mut self, app: &mut App, body: R) {
        let t = app.theme;
        let Some(p) = self.project.clone() else {
            app.ui_empty(body, "Open a project to edit its structure", &[]);
            return;
        };
        let lw = 170.0;
        let labels = ["Name:", "Python interpreter:", "Excluded folders:"];
        for i in 0..3 {
            let y = body.y + 8.0 + i as f32 * 44.0;
            app.ui_label(R::new(body.x + 20.0, y, lw, 30.0), labels[i]);
            self.field_r[i] = R::new(body.x + 20.0 + lw, y, body.w - 60.0 - lw, 30.0);
            let r = self.field_r[i];
            app.ui_field(&mut self.fields[i], r, self.focus == i, Hit::Dialog(FIELD + i as u32));
        }
        app.gfx.text(&format!("Content root: {}", p.display()), R::new(body.x + 20.0, body.y + 150.0, body.w - 40.0, 22.0), Font::Ui13, t.fg_muted, Align::Left);
        let py = crate::model::run::python_for(&p);
        app.gfx.text(&format!("Interpreter in use: {}", py.display()), R::new(body.x + 20.0, body.y + 174.0, body.w - 40.0, 22.0), Font::Ui13, t.fg_muted, Align::Left);
        ok_cancel(app, body, "OK", true);
    }
    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            OK => {
                self.apply(app);
                self.done = true;
            }
            CANCEL => self.done = true,
            i if (FIELD..FIELD + 3).contains(&i) => {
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
                self.focus = (self.focus + 1) % 3;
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
        (FIELD..FIELD + 3).contains(&id)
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
        ("Remote Hosts", "Browse and transfer files over SSH/SFTP.", &[RemoteHost]),
        ("GraphQL", "Run GraphQL queries against an endpoint.", &[GraphQL]),
        ("Android", "Logcat for connected devices (adb).", &[Logcat]),
        (".NET", "NuGet package management (dotnet CLI).", &[NuGet]),
        ("Code Analysis", "Inspections, duplicates and TODO.", &[InspectionResults, Duplicates, Todo]),
    ]
};

pub fn plugin_enabled(name: &str) -> bool {
    state::get(&format!("plugin.{name}")).as_deref() != Some("0")
}

#[derive(Default)]
pub struct PluginsDialog {
    done: bool,
    changed: Vec<(String, bool)>,
}

impl Dialog for PluginsDialog {
    fn title(&self) -> String {
        "Plugins".into()
    }
    fn size(&self) -> (f32, f32) {
        (720.0, 560.0)
    }
    fn paint(&mut self, app: &mut App, body: R) {
        let t = app.theme;
        app.gfx.text("Installed", R::new(body.x + 20.0, body.y, 200.0, 24.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        for (i, (name, desc, _)) in BUNDLED.iter().enumerate() {
            let y = body.y + 32.0 + i as f32 * 48.0;
            let on = self.changed.iter().rev().find(|(n, _)| n == name).map(|(_, v)| *v).unwrap_or_else(|| plugin_enabled(name));
            app.ui_checkbox(body.x + 20.0, y, name, on, Hit::Dialog(CHECK + i as u32));
            app.gfx.text(desc, R::new(body.x + 42.0, y + 22.0, body.w - 70.0, 20.0), Font::Ui12, t.fg_muted, Align::Left);
        }
        ok_cancel(app, body, "OK", true);
    }
    fn click(&mut self, app: &mut App, id: u32, _x: f32, _y: f32, _clicks: u32) {
        match id {
            OK => {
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
                self.done = true;
            }
            CANCEL => self.done = true,
            i if (CHECK..CHECK + 100).contains(&i) => {
                let (name, ..) = BUNDLED[(i - CHECK) as usize];
                let cur = self.changed.iter().rev().find(|(n, _)| n == name).map(|(_, v)| *v).unwrap_or_else(|| plugin_enabled(name));
                self.changed.push((name.to_string(), !cur));
            }
            _ => {}
        }
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}
