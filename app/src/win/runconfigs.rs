//! Run/Debug Configurations dialog and running a saved configuration.

use super::app::{App, Hit, Tool};
use super::dialogs::ok_cancel;
use super::gfx::{Align, Font, R};
use super::input::{Mods, mods};
use super::menu::{Action, MenuItem};
use super::panel::Dialog;
use super::ui::TextField;
use crate::icons;
use crate::model::dap::Dap;
use crate::model::runconfig::{self, RunConfig};
use std::any::Any;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const OK: u32 = 1;
const CANCEL: u32 = 2;
const ADD: u32 = 3;
const REMOVE: u32 = 4;
const COPY: u32 = 5;
const MODULE: u32 = 6;
const BROWSE: u32 = 7;
const ROW: u32 = 100;
const FIELD: u32 = 200;
/// Menu ids for the + templates.
const T_PYTHON: u32 = 10;
const T_ODOO: u32 = 11;
const T_PYTEST: u32 = 12;

const LABELS: [&str; 6] = ["Name:", "Script path:", "Parameters:", "Working directory:", "Interpreter:", "Environment variables:"];

pub struct RunConfigsDialog {
    configs: Vec<RunConfig>,
    sel: usize,
    fields: [TextField; 6],
    focus: usize,
    field_r: [R; 6],
    done: bool,
}

impl RunConfigsDialog {
    pub fn new(app: &App) -> Self {
        let configs = runconfig::load(app.project.as_deref());
        let mut d = Self { configs, sel: 0, fields: Default::default(), focus: 0, field_r: [R::default(); 6], done: false };
        d.fields[2].placeholder = "-c odoo.conf -u my_module -d my_db".into();
        d.fields[3].placeholder = "Project folder".into();
        d.fields[4].placeholder = "Project interpreter".into();
        d.fields[5].placeholder = "KEY=value; OTHER=value".into();
        d.load_fields();
        d
    }

    fn load_fields(&mut self) {
        let c = self.configs.get(self.sel).cloned().unwrap_or_default();
        for (i, v) in [c.name, c.script, c.params, c.cwd, c.interpreter, c.env].into_iter().enumerate() {
            self.fields[i].set(v);
        }
    }

    fn store_fields(&mut self) {
        if let Some(c) = self.configs.get_mut(self.sel) {
            c.name = self.fields[0].text.clone();
            c.script = self.fields[1].text.clone();
            c.params = self.fields[2].text.clone();
            c.cwd = self.fields[3].text.clone();
            c.interpreter = self.fields[4].text.clone();
            c.env = self.fields[5].text.clone();
        }
    }

    fn add(&mut self, app: &App, template: u32) {
        self.store_fields();
        let proj = app.project.clone().unwrap_or_default();
        let mut c = RunConfig::default();
        match template {
            T_ODOO => {
                c.name = "Odoo".into();
                // odoo-bin in the project or in an `odoo` checkout inside it.
                c.script = ["odoo-bin", "odoo/odoo-bin", "src/odoo/odoo-bin"].into_iter().find(|s| proj.join(s).is_file()).unwrap_or("odoo-bin").into();
                let conf = ["odoo.conf", "odoo/odoo.conf", ".odoorc", "debian/odoo.conf"].into_iter().find(|s| proj.join(s).is_file());
                c.params = conf.map(|f| format!("-c {}", proj.join(f).display())).unwrap_or_else(|| "--dev=all".into());
            }
            T_PYTEST => {
                c.name = "pytest".into();
                c.script = "pytest".into();
                c.module = true;
            }
            _ => {
                let cur = app.doc().and_then(|d| d.doc.path.clone());
                c.name = cur.as_ref().and_then(|p| p.file_stem()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Unnamed".into());
                c.script = cur.map(|p| p.strip_prefix(&proj).map(|r| r.to_string_lossy().into_owned()).unwrap_or_else(|_| p.to_string_lossy().into_owned())).unwrap_or_default();
            }
        }
        let base = c.name.clone();
        let mut n = 1;
        while self.configs.iter().any(|x| x.name == c.name) {
            n += 1;
            c.name = format!("{base} ({n})");
        }
        self.configs.push(c);
        self.sel = self.configs.len() - 1;
        self.load_fields();
        self.focus = 0;
    }

    fn save(&mut self, app: &mut App) {
        self.store_fields();
        let Some(p) = app.project.clone() else {
            app.flash("Open a project first");
            return;
        };
        self.configs.retain(|c| !c.name.trim().is_empty());
        match runconfig::save(&p, &self.configs) {
            Ok(()) => app.flash("Run configurations saved"),
            Err(e) => app.notice("Cannot save run configurations", e.to_string(), 2, vec![]),
        }
    }
}

impl Dialog for RunConfigsDialog {
    fn title(&self) -> String {
        "Run/Debug Configurations".into()
    }
    fn size(&self) -> (f32, f32) {
        (860.0, 520.0)
    }
    fn paint(&mut self, app: &mut App, body: R) {
        let t = app.theme;
        let lw = 230.0;
        let list = R::new(body.x + 12.0, body.y + 32.0, lw, body.h - 32.0 - 60.0);
        app.ui_icon_button(body.x + 12.0, body.y, icons::ADD, Hit::Dialog(ADD), true);
        app.ui_icon_button(body.x + 40.0, body.y, icons::REMOVE, Hit::Dialog(REMOVE), !self.configs.is_empty());
        app.ui_icon_button(body.x + 68.0, body.y, icons::COPY, Hit::Dialog(COPY), !self.configs.is_empty());
        app.gfx.fill_round(list, 6.0, t.island);
        for (i, c) in self.configs.iter().enumerate() {
            let rr = R::new(list.x + 4.0, list.y + 4.0 + i as f32 * 24.0, list.w - 8.0, 24.0);
            let name = c.name.clone();
            app.ui_tree_row(rr, 0, false, false, Some(if c.script.ends_with("odoo-bin") { icons::RUN_ALL } else { icons::RUN }), &name, "", i == self.sel, true, Hit::Dialog(ROW + i as u32));
        }
        let fx = body.x + 12.0 + lw + 16.0;
        let fw = body.r() - 16.0 - fx;
        if self.configs.is_empty() {
            app.ui_empty(R::new(fx, body.y, fw, body.h - 60.0), "No run configurations", &[("Add Python", Hit::Dialog(ADD)), ("Add Odoo", Hit::Dialog(T_ODOO + 1000))]);
        } else {
            let label_w = 160.0;
            for i in 0..6 {
                let y = body.y + 4.0 + i as f32 * 40.0;
                app.ui_label(R::new(fx, y, label_w, 30.0), LABELS[i]);
                let w = if i == 1 { fw - label_w - 140.0 } else { fw - label_w };
                self.field_r[i] = R::new(fx + label_w, y, w, 30.0);
                let r = self.field_r[i];
                app.ui_field(&mut self.fields[i], r, self.focus == i, Hit::Dialog(FIELD + i as u32));
            }
            let module = self.configs.get(self.sel).is_some_and(|c| c.module);
            let mr = self.field_r[1];
            app.ui_checkbox(mr.r() + 10.0, mr.y + 3.0, "Module", module, Hit::Dialog(MODULE));
            app.ui_button(R::new(mr.r() + 84.0, mr.y, 52.0, 30.0), "…", false, true, Hit::Dialog(BROWSE));
            if let (Some(c), Some(p)) = (self.configs.get(self.sel), app.project.clone()) {
                let mut c = c.clone();
                c.name = self.fields[0].text.clone();
                c.script = self.fields[1].text.clone();
                c.params = self.fields[2].text.clone();
                c.cwd = self.fields[3].text.clone();
                c.interpreter = self.fields[4].text.clone();
                let (py, args, cwd, _) = c.command(&p);
                let line = format!("{} {}", py.display(), args.join(" "));
                app.gfx.text("Command line:", R::new(fx, body.y + 252.0, label_w, 20.0), Font::Ui12, t.fg_muted, Align::Left);
                app.gfx.text(&line, R::new(fx, body.y + 272.0, fw, 20.0), Font::Code12, t.fg, Align::Left);
                app.gfx.text(&format!("in {}", cwd.display()), R::new(fx, body.y + 292.0, fw, 20.0), Font::Ui12, t.fg_muted, Align::Left);
            }
        }
        ok_cancel(app, body, "OK", true);
    }
    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        match id {
            OK => {
                self.save(app);
                self.done = true;
            }
            CANCEL => self.done = true,
            ADD => {
                let items = vec![
                    MenuItem::new("Python", Action::Dialog(T_PYTHON)).icon(icons::RUN),
                    MenuItem::new("Odoo (odoo-bin)", Action::Dialog(T_ODOO)).icon(icons::RUN_ALL),
                    MenuItem::new("pytest", Action::Dialog(T_PYTEST)).icon(icons::TW_UNIT_TESTS),
                ];
                app.open_menu(items, x, y + 12.0);
            }
            i if i == T_ODOO + 1000 => self.add(app, T_ODOO),
            REMOVE => {
                if self.sel < self.configs.len() {
                    self.configs.remove(self.sel);
                    self.sel = self.sel.min(self.configs.len().saturating_sub(1));
                    self.load_fields();
                }
            }
            COPY => {
                self.store_fields();
                if let Some(mut c) = self.configs.get(self.sel).cloned() {
                    c.name = format!("{} (copy)", c.name);
                    self.configs.push(c);
                    self.sel = self.configs.len() - 1;
                    self.load_fields();
                }
            }
            MODULE => {
                if let Some(c) = self.configs.get_mut(self.sel) {
                    c.module = !c.module;
                }
            }
            BROWSE => {
                if let Some(p) = super::sys::pick(app.hwnd, false) {
                    let rel = app.project.as_ref().and_then(|pr| p.strip_prefix(pr).ok()).map(|r| r.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().into_owned());
                    self.fields[1].set(rel);
                }
            }
            i if (ROW..ROW + 1000).contains(&i) => {
                self.store_fields();
                self.sel = (i - ROW) as usize;
                self.load_fields();
            }
            i if (FIELD..FIELD + 6).contains(&i) => {
                self.focus = (i - FIELD) as usize;
                let r = self.field_r[self.focus];
                self.fields[self.focus].click(app, r, x, y, mods().shift, clicks);
            }
            _ => {}
        }
    }
    fn action(&mut self, app: &mut App, id: u32) {
        self.add(app, id);
    }
    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_TAB => {
                self.focus = if m.shift { (self.focus + 5) % 6 } else { (self.focus + 1) % 6 };
                true
            }
            VK_RETURN => {
                self.save(app);
                self.done = true;
                true
            }
            _ if self.configs.is_empty() => false,
            _ => self.fields[self.focus].key(vk, m, app.hwnd),
        }
    }
    fn char(&mut self, _app: &mut App, ch: char) -> bool {
        !self.configs.is_empty() && self.fields[self.focus].char(ch)
    }
    fn text_cursor(&self, id: u32) -> bool {
        (FIELD..FIELD + 6).contains(&id)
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
        let Some(c) = runconfig::load(Some(&project)).into_iter().nth(i) else { return };
        let (py, args, cwd, env) = c.command(&project);
        if debug {
            if let Some(mut d) = self.ide.dap.take() {
                d.stop();
            }
            let script = c.script_path(&project);
            let rest: Vec<String> = args.iter().skip(if c.module { 2 } else { 1 }).cloned().collect();
            match Dap::start_python(&py, &script, &rest, &cwd, self.ide.breakpoints.clone(), self.notify()) {
                Ok(d) => {
                    self.ide.dap = Some(d);
                    self.bottom_tool = Some(Tool::Debug);
                }
                Err(e) => self.flash(format!("Cannot start debugger: {e}")),
            }
            return;
        }
        self.runner.start_env(c.name.clone(), py, args, &cwd, &env, self.notify());
        self.bottom_tool = Some(Tool::Run);
        self.console_follow = true;
    }
}
