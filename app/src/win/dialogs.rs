//! Small modal dialogs: a one-line input, a confirmation and Run Anything.

use super::app::{App, Hit};
use super::dialog_focus::Kind;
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
    let y = body.b() - 12.0 - 28.0;
    app.ui_button(R::new(body.r() - 16.0 - cw - 12.0 - ow, y, ow, 28.0), ok, true, enabled, Hit::Dialog(OK));
    app.ui_button(R::new(body.r() - 16.0 - cw, y, cw, 28.0), "Cancel", false, true, Hit::Dialog(CANCEL));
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

/// The icon of a message box (IDEA's `Messages`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MessageIcon {
    Question,
    Info,
    Warning,
    Error,
}

/// A 32px message icon.
pub fn message_icon(app: &mut App, kind: MessageIcon, x: f32, y: f32) {
    let t = app.theme;
    let (color, shape, glyph) = match kind {
        MessageIcon::Question => (t.accent, "<circle cx='16' cy='16' r='14'/>", "<path d='M12.6 12.6a3.4 3.4 0 1 1 5 3c-1 .6-1.6 1.2-1.6 2.4v.6M16 22.2v.4'/>"),
        MessageIcon::Info => (t.accent, "<circle cx='16' cy='16' r='14'/>", "<path d='M16 15v7M16 10.2v.4'/>"),
        MessageIcon::Warning => (t.warning, "<path d='M13.4 4.6a3 3 0 0 1 5.2 0l11 19.4A3 3 0 0 1 27 28.5H5A3 3 0 0 1 2.4 24z'/>", "<path d='M16 11v6.5M16 21.6v.4'/>"),
        MessageIcon::Error => (t.danger, "<circle cx='16' cy='16' r='14'/>", "<path d='M12 12l8 8M20 12l-8 8'/>"),
    };
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"32\" height=\"32\" viewBox=\"0 0 32 32\"><g fill=\"#{:06x}\">{}</g><g fill=\"none\" stroke=\"#ffffff\" stroke-width=\"2.6\" stroke-linecap=\"round\" stroke-linejoin=\"round\">{}</g></svg>",
        color >> 8,
        shape.replace('\'', "\""),
        glyph.replace('\'', "\"")
    );
    app.gfx.catalog_svg(&svg, x, y, 32.0);
}

/// First extra button of a message box ("Don't Save"…).
const EXTRA: u32 = 10;
const CHECKBOX: u32 = 4;

/// A message box: icon, bold title, text and buttons (default first, then others, then Cancel).
pub struct ConfirmDialog {
    title: String,
    text: String,
    ok: String,
    on_ok: Option<OnOk>,
    extra: Vec<(String, Option<OnOk>)>,
    /// "Don't ask again": (label, checked, called with the state when OK is pressed).
    check: Option<(String, bool)>,
    on_check: Option<Box<dyn FnOnce(bool)>>,
    on_cancel: Option<OnOk>,
    cancel: bool,
    icon: MessageIcon,
    text_h: f32,
    done: bool,
}

impl ConfirmDialog {
    pub fn new(title: &str, text: &str, ok: &str, on_ok: impl FnOnce(&mut App) + 'static) -> Self {
        Self {
            title: title.into(),
            text: text.into(),
            ok: ok.into(),
            on_ok: Some(Box::new(on_ok)),
            extra: Vec::new(),
            check: None,
            on_check: None,
            on_cancel: None,
            cancel: true,
            icon: MessageIcon::Question,
            text_h: 20.0,
            done: false,
        }
    }
    /// A message with only an OK button.
    pub fn message(title: &str, text: &str, icon: MessageIcon) -> Self {
        let mut d = Self::new(title, text, "OK", |_| {});
        d.icon = icon;
        d.cancel = false;
        d
    }
    pub fn icon(mut self, icon: MessageIcon) -> Self {
        self.icon = icon;
        self
    }
    pub fn extra(mut self, label: &str, f: impl FnOnce(&mut App) + 'static) -> Self {
        self.extra.push((label.into(), Some(Box::new(f))));
        self
    }
    pub fn checkbox(mut self, label: &str, on: impl FnOnce(bool) + 'static) -> Self {
        self.check = Some((label.into(), false));
        self.on_check = Some(Box::new(on));
        self
    }
    /// The checkbox starts like this.
    pub fn checked(mut self, on: bool) -> Self {
        if let Some(c) = &mut self.check { c.1 = on }
        self
    }
    /// Runs for the Cancel button, after the checkbox callback.
    pub fn on_cancel(mut self, f: impl FnOnce(&mut App) + 'static) -> Self {
        self.on_cancel = Some(Box::new(f));
        self
    }
    fn finish(&mut self, app: &mut App, f: Option<OnOk>) {
        if let (Some(c), Some((_, on))) = (self.on_check.take(), &self.check) {
            c(*on);
        }
        if let Some(f) = f {
            f(app);
        }
        self.done = true;
    }
}

const MESSAGE_W: f32 = 460.0;

impl Dialog for ConfirmDialog {
    fn title(&self) -> String {
        self.title.clone()
    }
    fn message(&self) -> bool {
        true
    }
    fn prepare(&mut self, app: &mut App) {
        self.text_h = app.gfx.paragraph(&self.text, R::new(-9000.0, -9000.0, MESSAGE_W - 92.0, 20.0), Font::Ui13, 0);
    }
    fn size(&self) -> (f32, f32) {
        (MESSAGE_W, 24.0 + 20.0 + 8.0 + self.text_h.max(20.0) + if self.check.is_some() { 32.0 } else { 0.0 } + 20.0 + 28.0 + 20.0)
    }
    fn paint(&mut self, app: &mut App, r: R) {
        let t = app.theme;
        message_icon(app, self.icon, r.x + 20.0, r.y + 20.0);
        let x = r.x + 68.0;
        let w = r.r() - 24.0 - x;
        app.gfx.text(&self.title, R::new(x, r.y + 22.0, w, 22.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        app.gfx.paragraph(&self.text, R::new(x, r.y + 52.0, w, 20.0), Font::Ui13, t.fg_strong);
        if let Some((label, on)) = &self.check {
            app.ui_checkbox(x, r.y + 58.0 + self.text_h, label, *on, Hit::Dialog(CHECKBOX));
        }
        let mut buttons = vec![(self.ok.clone(), OK)];
        buttons.extend(self.extra.iter().enumerate().map(|(i, (l, _))| (l.clone(), EXTRA + i as u32)));
        if self.cancel {
            buttons.push(("Cancel".into(), CANCEL));
        }
        let ws: Vec<f32> = buttons.iter().map(|(l, _)| app.button_w(l)).collect();
        let mut bx = r.r() - 24.0 - ws.iter().sum::<f32>() - 12.0 * (ws.len() - 1) as f32;
        for ((l, id), w) in buttons.iter().zip(ws) {
            app.ui_button(R::new(bx, r.b() - 48.0, w, 28.0), l, *id == OK, true, Hit::Dialog(*id));
            bx += w + 12.0;
        }
    }
    fn click(&mut self, app: &mut App, id: u32, _x: f32, _y: f32, _clicks: u32) {
        match id {
            OK => {
                let f = self.on_ok.take();
                self.finish(app, f);
            }
            CANCEL => match self.on_cancel.take() {
                None => self.done = true,
                f => self.finish(app, f),
            },
            CHECKBOX => {
                if let Some(c) = &mut self.check {
                    c.1 = !c.1;
                }
            }
            i if i >= EXTRA => {
                let f = self.extra.get_mut((i - EXTRA) as usize).and_then(|e| e.1.take());
                self.finish(app, f);
            }
            _ => {}
        }
    }
    fn key(&mut self, app: &mut App, vk: u16, _m: &Mods) -> bool {
        if VIRTUAL_KEY(vk) == VK_RETURN {
            self.click(app, OK, 0.0, 0.0, 1);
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

/// Help › About.
#[derive(Default)]
pub struct AboutDialog {
    copied: bool,
    done: bool,
}

impl AboutDialog {
    pub fn info() -> String {
        format!("Osiris {}\nPlatform: {}\nRuntime: {}\nConfiguration: {}", env!("CARGO_PKG_VERSION"), Self::platform(), Self::runtime(), crate::state::data_dir().unwrap_or_default().display())
    }
    fn platform() -> String {
        let os = match std::env::consts::OS { "windows" => "Windows", "macos" => "macOS", o => o };
        format!("{os} {}", std::env::consts::ARCH)
    }
    fn runtime() -> &'static str {
        if cfg!(windows) { "Rust, Win32, Direct2D" } else { "Rust, AppKit" }
    }
}

const ABOUT_LINKS: [&str; 4] = ["Keymap Reference", "Show Log in Explorer", "Open Configuration Folder", "Report an Issue"];

impl Dialog for AboutDialog {
    fn title(&self) -> String {
        "About Osiris".into()
    }
    fn message(&self) -> bool {
        true
    }
    fn size(&self) -> (f32, f32) {
        (520.0, 356.0)
    }
    fn paint(&mut self, app: &mut App, r: R) {
        let t = app.theme;
        app.gfx.catalog_svg(include_str!("../../../assets/osiris.svg"), r.x + 24.0, r.y + 24.0, 64.0);
        let x = r.x + 108.0;
        let w = r.r() - 24.0 - x;
        let mut y = r.y + 24.0;
        app.gfx.text(&format!("Osiris {}", env!("CARGO_PKG_VERSION")), R::new(x, y, w, 24.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        y += 30.0;
        for l in ["A native, open-source IDE inspired by IntelliJ IDEA".to_string(), String::new(), format!("Platform: {}", Self::platform()), format!("Runtime: {}", Self::runtime())] {
            if l.is_empty() {
                y += 10.0;
                continue;
            }
            app.gfx.text(&l, R::new(x, y, w, 20.0), Font::Ui13, t.fg, Align::Left);
            y += 20.0;
        }
        let config = crate::state::data_dir();
        if let Some(path) = &config {
            app.gfx.text(&format!("Configuration: {}", path.display()), R::new(x, y, w, 20.0), Font::Ui13, t.fg, Align::Left);
            y += 20.0;
        }
        y += 8.0;
        let mut lx = x;
        for (i, l) in ABOUT_LINKS.iter().enumerate() {
            if i == 2 && config.is_none() {
                continue;
            }
            let lw = app.gfx.measure(l, Font::Ui13);
            if lx + lw > r.r() - 16.0 {
                lx = x;
                y += 22.0;
            }
            let lr = R::new(lx, y, lw + 1.0, 20.0);
            let hit = Hit::Dialog(EXTRA + i as u32);
            app.dialog_control(hit, lr, Kind::Button);
            app.dialog_ring(hit, lr, 2.0);
            app.gfx.text(l, lr, Font::Ui13, t.link, Align::Left);
            if app.is_hover(hit) {
                app.gfx.fill(R::new(lx, y + 17.0, lw, 1.0), t.link);
            }
            app.hit(lr, hit);
            lx += lw + 16.0;
        }
        y += 30.0;
        for l in ["Copyright © 2026 Osiris contributors", "Licensed under the Apache License 2.0"] {
            app.gfx.text(l, R::new(x, y, w, 20.0), Font::Ui13, t.fg_muted, Align::Left);
            y += 20.0;
        }
        app.gfx.paragraph("Derived from OpenIDEA (Apache-2.0). Includes icons from the IntelliJ Platform (Apache-2.0). Not affiliated with JetBrains.", R::new(x, y, w, 20.0), Font::Ui12, t.fg_muted);
        let copy = R::new(r.x + 16.0, r.b() - 42.0, 24.0, 24.0);
        app.dialog_control(Hit::Dialog(FIELD), copy, Kind::Button);
        app.dialog_ring(Hit::Dialog(FIELD), copy, 4.0);
        app.ui_icon_button(copy.x, copy.y, if self.copied { crate::icons::CHECKED } else { crate::icons::COPY }, Hit::Dialog(FIELD), true);
        app.ui_button(R::new(r.r() - 16.0 - 76.0, r.b() - 44.0, 76.0, 28.0), "Close", true, true, Hit::Dialog(OK));
    }
    fn click(&mut self, app: &mut App, id: u32, _x: f32, _y: f32, _clicks: u32) {
        match id {
            OK => self.done = true,
            FIELD => {
                super::sys::clipboard_set(app.hwnd, &Self::info());
                self.copied = true;
            }
            10 => {
                self.done = true;
                app.pending_action = Some(super::menu::Action::Settings(Some("Keymap".into())));
            }
            11 => {
                self.done = true;
                app.pending_action = Some(super::menu::Action::Cmd("help.showLog"));
            }
            12 => {
                if let Some(path) = crate::state::data_dir() {
                    let opener = if cfg!(windows) { "explorer.exe" } else { "/usr/bin/open" };
                    if let Err(e) = std::fs::create_dir_all(&path).and_then(|_| std::process::Command::new(opener).arg(path).spawn()) {
                        app.flash(format!("Cannot open configuration folder: {e}"));
                    }
                }
            }
            13 => {
                let repo = crate::state::get("update.repo").as_deref().and_then(super::update::normalize_repo).unwrap_or_else(|| "tuancris/osiris".into());
                super::update::open_url(&format!("https://github.com/{repo}/issues/new"));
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

impl App {
    /// Shows a message box with an OK button.
    pub fn message(&mut self, title: &str, text: &str, icon: MessageIcon) {
        self.open_dialog(Box::new(ConfirmDialog::message(title, text, icon)));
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
    fn dismiss_outside(&self) -> bool {
        true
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
