//! Small modal dialogs: a one-line input, a confirmation and Run Anything.

use super::app::{App, Hit};
use super::gfx::{Align, Font, R};
use super::input::Mods;
use super::panel::Dialog;
use super::ui::TextField;
use std::any::Any;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

type OnText = Box<dyn FnOnce(&mut App, String)>;
type OnOk = Box<dyn FnOnce(&mut App)>;

const OK: u32 = 1;
const CANCEL: u32 = 2;
const FIELD: u32 = 3;

/// Paints OK/Cancel at the bottom right of `body`.
pub fn ok_cancel(app: &mut App, body: R, ok: &str, enabled: bool) {
    let cw = app.button_w("Cancel");
    let ow = app.button_w(ok);
    let y = body.b() - 16.0 - 28.0;
    app.ui_button(R::new(body.r() - 16.0 - cw, y, cw, 28.0), "Cancel", false, true, Hit::Dialog(CANCEL));
    app.ui_button(R::new(body.r() - 16.0 - cw - 10.0 - ow, y, ow, 28.0), ok, true, enabled, Hit::Dialog(OK));
}

pub struct InputDialog {
    title: String,
    label: String,
    field: TextField,
    on_ok: Option<OnText>,
    optional: bool,
    done: bool,
    field_r: R,
}

impl InputDialog {
    pub fn new(title: &str, label: &str, initial: &str, on_ok: impl FnOnce(&mut App, String) + 'static) -> Self {
        let mut field = TextField::new(initial);
        // Select the name without its extension, as IDEA's Rename does.
        field.anchor = 0;
        field.caret = initial.rfind('.').filter(|&i| i > 0).unwrap_or(initial.len());
        Self { title: title.into(), label: label.into(), field, optional:false, on_ok: Some(Box::new(on_ok)), done: false, field_r: R::default() }
    }

    pub fn optional(mut self)->Self{self.optional=true;self}
    pub fn masked(mut self) -> Self { self.field.password=true; self }

    fn accept(&mut self, app: &mut App) {
        if let Some(f) = self.on_ok.take() {
            f(app, self.field.text.clone());
        }
        self.done = true;
    }
}

impl Dialog for InputDialog {
    fn title(&self) -> String {
        self.title.clone()
    }
    fn size(&self) -> (f32, f32) {
        (440.0, 170.0)
    }
    fn paint(&mut self, app: &mut App, body: R) {
        app.ui_label(R::new(body.x + 16.0, body.y, body.w - 32.0, 24.0), &self.label);
        self.field_r = R::new(body.x + 16.0, body.y + 28.0, body.w - 32.0, 30.0);
        let r = self.field_r;
        app.ui_field(&mut self.field, r, true, Hit::Dialog(FIELD));
        ok_cancel(app, body, "OK", self.optional || !self.field.text.trim().is_empty());
    }
    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            FIELD => {
                let r = self.field_r;
                self.field.click(app, r, x, y, super::input::mods().shift, clicks);
            }
            OK => self.accept(app),
            CANCEL => self.done = true,
            _ => {}
        }
    }
    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        if VIRTUAL_KEY(vk) == VK_RETURN {
            if self.optional || !self.field.text.trim().is_empty() {
                self.accept(app);
            }
            return true;
        }
        self.field.key(vk, m, app.hwnd)
    }
    fn char(&mut self, _app: &mut App, ch: char) -> bool {
        self.field.char(ch)
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == FIELD
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

pub struct ConfirmDialog {
    title: String,
    text: String,
    ok: String,
    on_ok: Option<OnOk>,
    done: bool,
}

impl ConfirmDialog {
    pub fn new(title: &str, text: &str, ok: &str, on_ok: impl FnOnce(&mut App) + 'static) -> Self {
        Self { title: title.into(), text: text.into(), ok: ok.into(), on_ok: Some(Box::new(on_ok)), done: false }
    }
}

impl Dialog for ConfirmDialog {
    fn title(&self) -> String {
        self.title.clone()
    }
    fn size(&self) -> (f32, f32) {
        (460.0, 160.0)
    }
    fn paint(&mut self, app: &mut App, body: R) {
        for (i, l) in self.text.lines().take(4).enumerate() {
            app.ui_label(R::new(body.x + 16.0, body.y + i as f32 * 20.0, body.w - 32.0, 20.0), l);
        }
        let ok = self.ok.clone();
        ok_cancel(app, body, &ok, true);
    }
    fn click(&mut self, app: &mut App, id: u32, _x: f32, _y: f32, _clicks: u32) {
        match id {
            OK => {
                if let Some(f) = self.on_ok.take() {
                    f(app);
                }
                self.done = true;
            }
            CANCEL => self.done = true,
            _ => {}
        }
    }
    fn key(&mut self, app: &mut App, vk: u16, _m: &Mods) -> bool {
        if VIRTUAL_KEY(vk) == VK_RETURN {
            if let Some(f) = self.on_ok.take() {
                f(app);
            }
            self.done = true;
            return true;
        }
        false
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

/// Run Anything (Ctrl, Ctrl): runs a command line in the project, or a run configuration by name.
#[derive(Default)]
pub struct RunAnythingDialog {
    field: TextField,
    sel: usize,
    done: bool,
    field_r: R,
}

impl RunAnythingDialog {
    fn suggestions(&self, app: &App) -> Vec<(String, String)> {
        let q = self.field.text.trim().to_lowercase();
        let mut v: Vec<(String, String)> = Vec::new();
        for c in crate::model::runconfig::load(app.project.as_deref()) {
            if q.is_empty() || c.name.to_lowercase().contains(&q) {
                v.push((c.name.clone(), "Run configuration".into()));
            }
        }
        let py = app.project.as_deref().map(crate::model::run::python_for).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "python".into());
        let common = [
            (format!("{py} -m pip install "), "pip install"),
            (format!("{py} -m pytest"), "Run tests"),
            ("git status".to_string(), "Git"),
            ("git pull --rebase".to_string(), "Git"),
        ];
        for (cmd, what) in common {
            if q.is_empty() || cmd.to_lowercase().contains(&q) {
                v.push((cmd, what.into()));
            }
        }
        for h in app.term_history.iter().rev().take(20) {
            if (q.is_empty() || h.to_lowercase().contains(&q)) && !v.iter().any(|(c, _)| c == h) {
                v.push((h.clone(), "Recent".into()));
            }
        }
        v.truncate(12);
        v
    }

    fn run(&mut self, app: &mut App) {
        let sugg = self.suggestions(app);
        let typed = self.field.text.trim().to_string();
        let pick = sugg.get(self.sel).cloned();
        let configs = crate::model::runconfig::load(app.project.as_deref());
        let cmd = match pick {
            Some((name, kind)) if kind == "Run configuration" => {
                if let Some(i) = configs.iter().position(|c| c.name == name) {
                    app.run_config(i, false);
                }
                self.done = true;
                return;
            }
            // A typed line wins over a suggestion that only contains it.
            Some((c, _)) if typed.is_empty() || self.sel > 0 => c,
            _ => typed,
        };
        if cmd.trim().is_empty() {
            return;
        }
        app.term_history.push(cmd.clone());
        let cwd = app.terminal_cwd();
        let (prog, args) = super::app::shell_command(&cmd);
        app.archive_run();app.runner.start_opts(cmd.clone(), prog, args, &cwd, &[], true, app.notify());
        app.show_tool(super::app::Tool::Run);
        app.console_follow = true;
        self.done = true;
    }
}

impl Dialog for RunAnythingDialog {
    fn title(&self) -> String {
        "Run Anything".into()
    }
    fn size(&self) -> (f32, f32) {
        (640.0, 420.0)
    }
    fn paint(&mut self, app: &mut App, body: R) {
        let t = app.theme;
        if self.field.placeholder.is_empty() {
            self.field.placeholder = "Type a command, e.g. python manage.py, odoo-bin -u module, pip install…".into();
        }
        self.field_r = R::new(body.x + 16.0, body.y, body.w - 32.0, 32.0);
        let r = self.field_r;
        app.ui_field(&mut self.field, r, true, Hit::Dialog(FIELD));
        let sugg = self.suggestions(app);
        if self.sel >= sugg.len() {
            self.sel = sugg.len().saturating_sub(1);
        }
        for (i, (cmd, kind)) in sugg.iter().enumerate() {
            let rr = R::new(body.x + 10.0, body.y + 42.0 + i as f32 * 26.0, body.w - 20.0, 26.0);
            app.ui_row_bg(rr, i == self.sel, true, Hit::Dialog(100 + i as u32));
            app.gfx.text(cmd, R::new(rr.x + 10.0, rr.y, rr.w - 160.0, rr.h), Font::Code12, t.fg_strong, Align::Left);
            app.gfx.text(kind, R::new(rr.r() - 150.0, rr.y, 140.0, rr.h), Font::Ui12, t.fg_muted, Align::Right);
        }
        app.gfx.text("Enter runs in the Run tool window · ↑↓ choose", R::new(body.x + 16.0, body.b() - 28.0, body.w - 32.0, 20.0), Font::Ui12, t.fg_muted, Align::Left);
    }
    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        if id == FIELD {
            let r = self.field_r;
            self.field.click(app, r, x, y, false, clicks);
        } else if id >= 100 {
            self.sel = (id - 100) as usize;
            if clicks >= 2 {
                self.run(app);
            }
        }
    }
    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_RETURN => {
                self.run(app);
                true
            }
            VK_DOWN => {
                self.sel += 1;
                true
            }
            VK_UP => {
                self.sel = self.sel.saturating_sub(1);
                true
            }
            _ => {
                let r = self.field.key(vk, m, app.hwnd);
                if r {
                    self.sel = 0;
                }
                r
            }
        }
    }
    fn char(&mut self, _app: &mut App, ch: char) -> bool {
        self.sel = 0;
        self.field.char(ch)
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == FIELD
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}
