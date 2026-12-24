//! Settings › Languages & Frameworks › Language Servers, after OpenIDEA's
//! `features/tools/LanguageServersPage.tsx`: languages on the left; the selected one's servers
//! and debugger on the right, with the selected tool's install actions under its table.
//! Which server runs is staged until Apply; installing and uninstalling start right away.

use super::form::Form;
use crate::icons;
use crate::model::lsp;
use crate::model::servers::{self as model, Choice, Info, Infos, LANGUAGES, Status};
use crate::win::app::{App, Hit};
use crate::win::gfx::{Align, Font, R};
use ide_workspace::settings::SettingsScope;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

pub const BASE: u32 = 95_000;
pub const END: u32 = 96_000;
const LANG: u32 = BASE;
const TOOL: u32 = BASE + 100;
const AUTO: u32 = BASE + 200;
const OFF: u32 = BASE + 201;
const ONLY: u32 = BASE + 210;
const ROW_INSTALL: u32 = BASE + 250;
const INSTALL: u32 = BASE + 300;
const UNINSTALL: u32 = BASE + 301;
const HOMEPAGE: u32 = BASE + 302;
const CHOOSE: u32 = BASE + 303;
const RESET: u32 = BASE + 304;
const CANCEL: u32 = BASE + 305;
const UPDATES: u32 = BASE + 306;

const LIST_W: f32 = 190.0;
const ROW: f32 = 26.0;

enum Reply {
    Loaded(Infos),
    Updates(Vec<(String, String)>),
}

pub(super) struct Page {
    lang: usize,
    tool: Option<&'static str>,
    infos: Infos,
    loaded: bool,
    /// [`model::changes`] when the list was read.
    seen: u64,
    pending: Option<Receiver<Reply>>,
    checking: Option<Receiver<Reply>>,
    checked: bool,
    split: f32,
    list_scroll: f32,
    scroll: f32,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            lang: LANGUAGES.iter().position(|l| l.name == "Python").unwrap_or(0),
            tool: None,
            infos: Infos::new(),
            loaded: false,
            seen: 0,
            pending: None,
            checking: None,
            checked: false,
            split: 0.0,
            list_scroll: 0.0,
            scroll: 0.0,
        }
    }
}

/// `languageServers.<tool>`, one leaked string per tool: the form keeps `&'static str` keys.
fn key(tool: &'static str) -> &'static str {
    static KEYS: parking_lot::Mutex<Vec<(&str, &str)>> = parking_lot::Mutex::new(Vec::new());
    let mut keys = KEYS.lock();
    if let Some(k) = keys.iter().find(|k| k.0 == tool) {
        return k.1;
    }
    let k: &'static str = Box::leak(format!("languageServers.{tool}").into_boxed_str());
    keys.push((tool, k));
    k
}

fn on(form: &Form, scope: SettingsScope, tool: &'static str) -> bool {
    form.get(scope, key(tool)).get("enabled").and_then(Value::as_bool).unwrap_or(true)
}

fn executable(form: &Form, scope: SettingsScope, tool: &'static str) -> String {
    form.get(scope, key(tool)).get("command").and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// Changes one field of a server's entry, keeping what else the settings file says about it.
fn stage(form: &mut Form, scope: SettingsScope, tool: &'static str, field: &str, v: Value) {
    let mut entry = match form.get(scope, key(tool)) {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    if entry.get(field) == Some(&v) {
        return;
    }
    entry.insert(field.into(), v);
    form.stage(scope, key(tool), Value::Object(entry));
}

/// "ty (Python)" is just "ty" under Python.
fn short(display: &str) -> &str {
    display.split(" (").next().unwrap_or(display)
}

fn status_text(i: &Info) -> String {
    let s = match i.status {
        Status::Installed => "Installed",
        Status::OnPath => "On PATH",
        Status::Project => "Project environment",
        Status::Missing => "Not installed",
    };
    match &i.version {
        Some(v) if i.status != Status::Missing => format!("{v} · {s}"),
        _ => s.into(),
    }
}

fn radio(a: &mut App, x: f32, y: f32, checked: bool, hit: Hit) {
    let t = a.theme;
    let r = R::new(x, y, 16.0, 16.0);
    if checked {
        a.gfx.fill_round(r, 8.0, t.accent);
        a.gfx.fill_round(r.inset(5.0, 5.0), 3.0, 0xffffffff);
    } else {
        a.gfx.fill_round(r, 8.0, t.input_bg);
        a.gfx.stroke_round(r, 8.0, if a.hover_is(hit) { t.accent } else { t.fg_faint }, 1.0);
    }
    a.hit(r, hit);
}

/// A text link; returns the x after it.
fn link(a: &mut App, x: f32, y: f32, label: &str, id: u32) -> f32 {
    let t = a.theme;
    let w = a.gfx.measure(label, Font::Ui13).ceil() + 2.0;
    let r = R::new(x, y, w, 20.0);
    a.gfx.text(label, r, Font::Ui13, t.link, Align::Left);
    if a.hover_is(Hit::Dialog(id)) {
        a.gfx.fill(R::new(x, r.b() - 2.0, w - 2.0, 1.0), t.link);
    }
    a.hit(r, Hit::Dialog(id));
    x + w
}

impl Page {
    fn info(&self, tool: &str) -> Info {
        self.infos.get(tool).cloned().unwrap_or_else(|| Info { display: tool.into(), ..Info::default() })
    }

    /// The names of the language's servers worth a row: installable or already there.
    fn servers(&self, lang: usize) -> Vec<&'static str> {
        let all = LANGUAGES[lang].servers();
        all.iter().map(|s| s.0).filter(|s| !self.loaded || self.infos.get(s).is_some_and(|i| i.can_install || i.reason.is_some() || i.status != Status::Missing)).collect()
    }

    /// The server that will run: the first one allowed and present.
    fn runs(&self, form: &Form, scope: SettingsScope, names: &[&'static str]) -> Option<&'static str> {
        names.iter().copied().find(|n| on(form, scope, n) && (self.info(n).status != Status::Missing || Path::new(&executable(form, scope, n)).is_file()))
    }

    fn poll(&mut self, a: &App, project: Option<&Path>) {
        if !self.loaded && self.pending.is_none() {
            self.focus_language(a.doc().and_then(|d| d.doc.path.as_ref()));
        }
        if !self.loaded && self.pending.is_none() || self.seen != model::changes() {
            self.seen = model::changes();
            let found = model::lookup(project.unwrap_or(Path::new(".")));
            let (tx, rx) = channel();
            let wake = a.notify();
            self.pending = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(Reply::Loaded(model::load(found)));
                wake();
            });
        }
        if let Some(Reply::Loaded(mut m)) = self.pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
            for (k, i) in &mut m {
                // Still newer than what is installed now?
                i.update = self.infos.get(k).filter(|old| old.version == i.version).and_then(|old| old.update.clone());
            }
            self.infos = m;
            self.loaded = true;
            self.pending = None;
        }
        if let Some(Reply::Updates(list)) = self.checking.as_ref().and_then(|rx| rx.try_recv().ok()) {
            for (name, latest) in list {
                if let Some((_, i)) = self.infos.iter_mut().find(|(k, _)| **k == name) {
                    i.update = Some(latest);
                }
            }
            self.checking = None;
            self.checked = true;
        }
    }

    pub(super) fn paint(&mut self, a: &mut App, form: &mut Form, scope: SettingsScope, project: Option<&Path>, r: R) {
        self.poll(a, project);
        let t = a.theme;
        self.split = r.x + LIST_W;
        a.gfx.stroke_round(r, 6.0, t.border_popup, 1.0);
        a.gfx.fill(R::new(self.split, r.y + 1.0, 1.0, r.h - 2.0), t.border_popup);

        // Left: the languages, with a dot for those that have what they need.
        let list = R::new(r.x + 1.0, r.y + 4.0, LIST_W - 1.0, r.h - 38.0);
        let full = LANGUAGES.len() as f32 * ROW;
        self.list_scroll = self.list_scroll.clamp(0.0, (full - list.h).max(0.0));
        a.gfx.clip(list);
        for (i, l) in LANGUAGES.iter().enumerate() {
            let rr = R::new(list.x + 4.0, list.y + i as f32 * ROW - self.list_scroll, list.w - 8.0, ROW);
            if rr.y < list.y - 1.0 && rr.b() <= list.y || rr.y >= list.b() {
                continue;
            }
            let hit = Hit::Dialog(LANG + i as u32);
            a.ui_row_bg(R::new(rr.x, rr.y, rr.w, rr.h), i == self.lang, true, hit);
            a.gfx.icon(icons::for_file(l.sample), t.dark, rr.x + 6.0, rr.y + 5.0, 16.0);
            a.gfx.text(l.name, R::new(rr.x + 28.0, rr.y, rr.w - 46.0, ROW), Font::Ui13, t.fg_strong, Align::Left);
            if self.loaded && self.ready(form, scope, i) {
                a.gfx.fill_round(R::new(rr.r() - 14.0, rr.y + 10.0, 6.0, 6.0), 3.0, t.success);
            }
            // Only the visible part takes clicks.
            let (top, bottom) = (rr.y.max(list.y), rr.b().min(list.b()));
            a.hit(R::new(rr.x, top, rr.w, (bottom - top).max(0.0)), hit);
        }
        a.gfx.unclip();
        a.ui_vscroll(list, full, self.list_scroll, None);
        a.gfx.fill(R::new(r.x + 1.0, r.b() - 32.0, LIST_W - 1.0, 1.0), t.border_popup);
        if self.checking.is_some() {
            a.gfx.text("Checking…", R::new(r.x + 12.0, r.b() - 27.0, LIST_W - 20.0, 20.0), Font::Ui13, t.fg_muted, Align::Left);
        } else {
            let none = self.checked && !self.infos.values().any(|i| i.update.is_some());
            link(a, r.x + 12.0, r.b() - 27.0, if none { "No updates · Check again" } else { "Check for Updates" }, UPDATES);
        }

        // Right: the selected language.
        let pane = R::new(self.split + 1.0, r.y + 1.0, r.w - LIST_W - 2.0, r.h - 2.0);
        a.gfx.clip(pane);
        let hits = a.hits.len();
        let h = self.paint_language(a, form, scope, R::new(pane.x + 16.0, pane.y + 10.0 - self.scroll, pane.w - 34.0, pane.h));
        // Rows scrolled out of the pane must not be clickable through what covers them.
        for (hr, _) in &mut a.hits[hits..] {
            let (top, bottom) = (hr.y.max(pane.y), hr.b().min(pane.b()));
            (hr.y, hr.h) = (top, (bottom - top).max(0.0));
        }
        a.gfx.unclip();
        let content = h + 24.0;
        self.scroll = self.scroll.clamp(0.0, (content - pane.h).max(0.0));
        a.ui_vscroll(pane, content, self.scroll, None);
    }

    /// Has a server (when Osiris knows one for it) and its debugger.
    fn ready(&self, form: &Form, scope: SettingsScope, lang: usize) -> bool {
        let names = self.servers(lang);
        (names.is_empty() || self.runs(form, scope, &names).is_some()) && LANGUAGES[lang].debugger.is_none_or(|d| self.info(d.tool).status != Status::Missing)
    }

    /// Returns the height used.
    fn paint_language(&mut self, a: &mut App, form: &Form, scope: SettingsScope, r: R) -> f32 {
        let t = a.theme;
        let l = &LANGUAGES[self.lang];
        let mut y = r.y;
        a.gfx.icon(icons::for_file(l.sample), t.dark, r.x, y + 4.0, 16.0);
        a.gfx.text(l.name, R::new(r.x + 24.0, y, r.w - 24.0, 24.0), Font::Ui15, t.fg_strong, Align::Left);
        y += 34.0;
        if !self.loaded {
            a.gfx.text("Looking for installed tools…", R::new(r.x, y, r.w, 24.0), Font::Ui13, t.fg_muted, Align::Left);
            return y + 24.0 - r.y;
        }
        let names = self.servers(self.lang);
        let debugger = l.debugger.map(|d| d.tool);
        if !self.tool.is_some_and(|s| names.contains(&s) || debugger == Some(s)) {
            // What is being installed, what runs, what Osiris recommends, then anything installable.
            let busy = names.iter().copied().chain(debugger).find(|n| model::busy(n));
            let advised = l.ids.first().and_then(|id| lsp::installable(id)).map(|s| s.0).filter(|s| names.contains(s) && self.info(s).can_install);
            self.tool = busy.or(self.runs(form, scope, &names)).or(advised).or(names.iter().copied().find(|n| self.info(n).can_install)).or(debugger);
        }
        if !names.is_empty() {
            a.gfx.text("Language Server", R::new(r.x, y, r.w, 20.0), Font::Ui13Bold, t.fg_strong, Align::Left);
            if names.len() > 1 {
                a.gfx.text("Only one runs at a time", R::new(r.x, y, r.w, 20.0), Font::Ui12, t.fg_muted, Align::Right);
            }
            y += 26.0;
            let choice = model::choice(&names, |n| on(form, scope, n));
            let running = self.runs(form, scope, &names);
            let order = names.iter().map(|n| short(&self.info(n).display).to_owned()).collect::<Vec<_>>().join(" → ");
            if names.len() > 1 {
                self.choice_row(a, R::new(r.x, y, r.w, ROW), choice == Choice::Auto, "Automatic", &format!("First available: {order}"), AUTO);
                y += ROW;
            }
            for (k, n) in names.iter().enumerate() {
                let picked = if names.len() > 1 { choice == Choice::Only(n) } else { choice == Choice::Auto };
                self.tool_row(a, R::new(r.x, y, r.w, ROW), n, k as u32, Some(picked), running == Some(*n));
                y += ROW;
            }
            self.choice_row(a, R::new(r.x, y, r.w, ROW), choice == Choice::None, "None", "No language server for these files", OFF);
            y += ROW + 6.0;
            if let Some(s) = self.tool.filter(|s| names.contains(s)) {
                y = self.details(a, form, scope, s, true, R::new(r.x, y, r.w, 0.0));
            }
            y += 14.0;
        }
        if let Some(d) = debugger {
            a.gfx.text("Debugger", R::new(r.x, y, r.w, 20.0), Font::Ui13Bold, t.fg_strong, Align::Left);
            y += 26.0;
            self.tool_row(a, R::new(r.x, y, r.w, ROW), d, names.len() as u32, None, false);
            y += ROW + 6.0;
            if self.tool == Some(d) {
                y = self.details(a, form, scope, d, false, R::new(r.x, y, r.w, 0.0));
            }
        }
        y - r.y
    }

    fn choice_row(&self, a: &mut App, r: R, on: bool, label: &str, hint: &str, id: u32) {
        let t = a.theme;
        a.ui_row_bg(r, false, false, Hit::Dialog(id));
        a.hit(r, Hit::Dialog(id));
        radio(a, r.x + 6.0, r.y + 5.0, on, Hit::Dialog(id));
        a.gfx.text(label, R::new(r.x + 30.0, r.y, 90.0, r.h), Font::Ui13, t.fg_strong, Align::Left);
        a.gfx.text(hint, R::new(r.x + 120.0, r.y, r.w - 128.0, r.h), Font::Ui12, t.fg_muted, Align::Right);
    }

    fn tool_row(&self, a: &mut App, r: R, tool: &'static str, k: u32, picked: Option<bool>, running: bool) {
        let t = a.theme;
        let i = self.info(tool);
        let row = Hit::Dialog(TOOL + k);
        a.ui_row_bg(r, self.tool == Some(tool), true, row);
        a.hit(r, row);
        let mut x = r.x + 8.0;
        if let Some(on) = picked {
            radio(a, r.x + 6.0, r.y + 5.0, on, Hit::Dialog(ONLY + k));
            x = r.x + 30.0;
        }
        let name = short(&i.display);
        let nw = a.gfx.measure(name, Font::Ui13).ceil() + 2.0;
        a.gfx.text(name, R::new(x, r.y, nw, r.h), Font::Ui13, t.fg_strong, Align::Left);
        x += nw + 8.0;
        for (tag, color) in [(running.then_some("In use"), t.success), (i.update.as_ref().map(|_| "Update"), t.accent)] {
            if let Some(tag) = tag {
                let w = a.gfx.measure(tag, Font::Ui12).ceil() + 2.0;
                a.gfx.text(tag, R::new(x, r.y, w, r.h), Font::Ui12, color, Align::Left);
                x += w + 8.0;
            }
        }
        let mut right = r.r() - 8.0;
        if let Some(j) = model::job(tool) {
            let s = if j.removing { "Uninstalling…" } else { "Installing…" };
            a.gfx.text(s, R::new(x, r.y, right - x, r.h), Font::Ui12, t.fg_muted, Align::Right);
            return;
        }
        if i.status == Status::Missing && i.can_install {
            let w = a.gfx.measure("Install", Font::Ui13).ceil() + 2.0;
            link(a, right - w, r.y + 3.0, "Install", ROW_INSTALL + k);
            right -= w + 12.0;
        }
        a.gfx.text(&status_text(&i), R::new(x, r.y, right - x, r.h), Font::Ui12, t.fg_muted, Align::Right);
    }

    /// The selected tool's card; returns the y below it.
    fn details(&self, a: &mut App, form: &Form, scope: SettingsScope, tool: &'static str, server: bool, r: R) -> f32 {
        let t = a.theme;
        let i = self.info(tool);
        let job = model::job(tool);
        let x = r.x + 8.0;
        let w = r.w - 16.0;
        let mut y = r.y + 4.0;
        let tw = a.gfx.measure(&i.display, Font::Ui13Bold).ceil() + 2.0;
        a.gfx.text(&i.display, R::new(x, y, tw, 22.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        if i.homepage.is_some() {
            link(a, x + tw + 10.0, y + 1.0, "Homepage", HOMEPAGE);
        }
        y += 28.0;

        let idle = job.is_none();
        let mut bx = x;
        if i.can_install {
            let label = match (&i.update, i.status) {
                (Some(_), _) => "Update",
                (_, Status::Installed) => "Reinstall",
                (_, Status::Missing) => "Install",
                _ => "Install Osiris Copy",
            };
            let bw = a.button_w(label);
            a.ui_button(R::new(bx, y, bw, 28.0), label, i.status == Status::Missing || i.update.is_some(), idle, Hit::Dialog(INSTALL));
            bx += bw + 8.0;
        }
        if i.can_uninstall {
            let bw = a.button_w("Uninstall");
            a.ui_button(R::new(bx, y, bw, 28.0), "Uninstall", false, idle, Hit::Dialog(UNINSTALL));
            bx += bw + 8.0;
        }
        if server {
            let bw = a.button_w("Choose Executable…");
            a.ui_button(R::new(bx, y, bw, 28.0), "Choose Executable…", false, idle, Hit::Dialog(CHOOSE));
            bx += bw;
        }
        if bx > x {
            y += 36.0;
        }

        if let Some(j) = &job {
            let bar = R::new(x, y + 2.0, w, 4.0);
            a.gfx.fill_round(bar, 2.0, t.toolbar_hover);
            a.gfx.fill_round(R::new(bar.x, bar.y, bar.w * j.fraction.unwrap_or(0.15).clamp(0.02, 1.0), 4.0), 2.0, t.accent);
            y += 10.0;
            let cw = if j.removing { 0.0 } else { a.gfx.measure("Cancel", Font::Ui13).ceil() + 2.0 };
            a.gfx.text(&j.message, R::new(x, y, w - cw - 12.0, 20.0), Font::Ui12, t.fg_muted, Align::Left);
            if !j.removing {
                link(a, x + w - cw, y, "Cancel", CANCEL);
            }
            y += 26.0;
        }
        let mut line = |a: &mut App, s: &str, c: u32| {
            y += a.gfx.paragraph(s, R::new(x, y, w, 20.0), Font::Ui12, c).max(18.0) + 4.0;
        };
        if let Some(v) = &i.update {
            line(a, &format!("Version {v} is available."), t.fg);
        }
        if let Some(reason) = i.reason.as_ref().filter(|_| i.status == Status::Missing) {
            line(a, reason, t.warning);
        }
        let custom = if server { executable(form, scope, tool) } else { String::new() };
        if !custom.is_empty() {
            let ok = Path::new(&custom).is_file();
            line(a, &format!("{} {custom}", if ok { "Chosen executable:" } else { "The chosen executable does not exist:" }), if ok { t.fg_muted } else { t.warning });
        } else if let Some(p) = &i.path {
            line(a, &p.display().to_string(), t.fg_muted);
        }
        if i.can_install && i.status != Status::Installed && let Some(m) = &i.method {
            line(a, &format!("Installs into Osiris's own tools folder via {m}."), t.fg_muted);
        }
        if !custom.is_empty() {
            link(a, x, y, "Use the Default Executable", RESET);
            y += 24.0;
        }
        y
    }

    /// The tool at row `k`: the servers, then the debugger.
    fn at(&self, k: u32) -> Option<&'static str> {
        let names = self.servers(self.lang);
        names.get(k as usize).copied().or_else(|| LANGUAGES[self.lang].debugger.map(|d| d.tool).filter(|_| k as usize == names.len()))
    }

    pub(super) fn click(&mut self, a: &mut App, form: &mut Form, scope: SettingsScope, id: u32) {
        let names = self.servers(self.lang);
        let mut choose = |c: Choice| {
            for n in &names {
                // An untouched server stays out of the settings file.
                if on(form, scope, n) != c.allows(n) {
                    stage(form, scope, n, "enabled", json!(c.allows(n)));
                }
            }
        };
        match id {
            AUTO => choose(Choice::Auto),
            OFF => choose(Choice::None),
            ONLY..ROW_INSTALL => {
                if let Some(n) = self.at(id - ONLY) {
                    choose(if names.len() > 1 { Choice::Only(n) } else { Choice::Auto });
                    self.tool = Some(n);
                }
            }
            ROW_INSTALL..INSTALL => {
                if let Some(n) = self.at(id - ROW_INSTALL) {
                    self.tool = Some(n);
                    a.tool_job(n, false);
                }
            }
            TOOL..AUTO => self.tool = self.at(id - TOOL).or(self.tool),
            UPDATES => {
                if self.checking.is_none() {
                    let (tx, rx) = channel();
                    let wake = a.notify();
                    self.checking = Some(rx);
                    std::thread::spawn(move || {
                        let _ = tx.send(Reply::Updates(model::updates()));
                        wake();
                    });
                }
            }
            LANG..TOOL => {
                self.lang = ((id - LANG) as usize).min(LANGUAGES.len() - 1);
                self.tool = None;
                self.scroll = 0.0;
            }
            _ => {
                let Some(tool) = self.tool else { return };
                match id {
                    INSTALL => a.tool_job(tool, false),
                    UNINSTALL => a.tool_job(tool, true),
                    CANCEL => model::cancel(tool),
                    HOMEPAGE => {
                        if let Some(u) = self.info(tool).homepage {
                            crate::win::update::open_url(&u);
                        }
                    }
                    CHOOSE => {
                        if let Some(p) = crate::win::sys::pick(a.hwnd, false) {
                            stage(form, scope, tool, "command", json!(p.display().to_string()));
                        }
                    }
                    RESET => stage(form, scope, tool, "command", json!("")),
                    _ => {}
                }
            }
        }
    }

    pub(super) fn wheel(&mut self, x: f32, lines: f32) {
        let s = if x < self.split { &mut self.list_scroll } else { &mut self.scroll };
        *s = (*s + lines * 24.0).max(0.0);
    }

    /// Opens on the language of the file being edited.
    fn focus_language(&mut self, path: Option<&PathBuf>) {
        if let Some(l) = path.and_then(|p| lsp::language_id(p)).and_then(|id| LANGUAGES.iter().position(|l| l.ids.contains(&id))) {
            self.lang = l;
        }
    }
}

#[cfg(test)]
#[path = "servers_tests.rs"]
mod tests;
