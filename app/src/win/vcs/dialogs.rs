//! Dialogs of the Commit tool window: Rollback Changes, Stash and Commit Options.

use super::commit::CommitView;
use super::git::CommitOptions;
use super::pal;
use super::tree::{Change, Kind};
use crate::icons;
use crate::win::{
    app::{App, Hit},
    gfx::{Align, Font, R},
    input::Mods,
    panel::Dialog,
    tools::Tool,
    ui::TextField,
};
use std::any::Any;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const OK: u32 = 1;
const CANCEL: u32 = 2;
const FIELD: u32 = 3;
const OPT1: u32 = 4;
const OPT2: u32 = 5;
const ROW: u32 = 100;

fn with_view(a: &mut App, f: impl FnOnce(&mut CommitView, &mut App)) {
    a.with_panel(Tool::Commit, |p, a| {
        if let Some(v) = p.as_any().downcast_mut::<CommitView>() {
            f(v, a)
        }
    });
}

/// Paints the default and cancel buttons at the bottom right of `body`.
fn buttons(a: &mut App, body: R, ok: &str, cancel: &str, enabled: bool) {
    let cw = a.button_w(cancel);
    let ow = a.button_w(ok);
    let y = body.b() - 16.0 - 28.0;
    a.ui_button(R::new(body.r() - 16.0 - cw, y, cw, 28.0), cancel, false, true, Hit::Dialog(CANCEL));
    a.ui_button(R::new(body.r() - 16.0 - cw - 10.0 - ow, y, ow, 28.0), ok, true, enabled, Hit::Dialog(OK));
}

fn checkbox(a: &mut App, x: f32, y: f32, label: &str, on: bool, enabled: bool, id: u32) {
    if enabled {
        a.ui_checkbox(x, y, label, on, Hit::Dialog(id));
    } else {
        let t = a.theme;
        a.gfx.stroke_round(R::new(x, y + 4.0, 16.0, 16.0), 3.0, t.border, 1.0);
        a.gfx.text(label, R::new(x + 22.0, y, 400.0, 24.0), Font::Ui13, t.fg_faint, Align::Left);
    }
}

// ------------------------------------------------------------------ Rollback

pub struct RollbackDialog {
    files: Vec<(Change, String)>,
    on: Vec<bool>,
    delete_added: bool,
    done: bool,
}

impl RollbackDialog {
    pub fn new(files: Vec<(Change, String)>) -> Self {
        let on = vec![true; files.len()];
        Self { files, on, delete_added: false, done: false }
    }
    fn chosen(&self) -> Vec<Change> {
        self.files.iter().zip(&self.on).filter(|(_, o)| **o).map(|(f, _)| f.0.clone()).collect()
    }
}

impl Dialog for RollbackDialog {
    fn title(&self) -> String {
        "Rollback Changes".into()
    }
    fn size(&self) -> (f32, f32) {
        (540.0, (230.0 + self.files.len().min(12) as f32 * 24.0).max(300.0))
    }
    fn paint(&mut self, a: &mut App, body: R) {
        let t = a.theme;
        let p = pal(t.dark);
        let list_h = (body.h - 150.0).max(48.0);
        let list = R::new(body.x + 16.0, body.y + 4.0, body.w - 32.0, list_h);
        a.gfx.fill_round(list, 4.0, t.input_bg);
        a.gfx.stroke_round(list, 4.0, t.border_popup, 1.0);
        a.gfx.clip(list.inset(1.0, 1.0));
        for (i, (c, prefix)) in self.files.iter().enumerate() {
            let y = list.y + 4.0 + i as f32 * 24.0;
            if y > list.b() {
                break;
            }
            let x = list.x + 8.0;
            a.ui_checkbox(x, y, "", self.on[i], Hit::Dialog(ROW + i as u32));
            a.gfx.icon(icons::for_file(c.name()), t.dark, x + 24.0, y + 4.0, 16.0);
            let nw = a.gfx.measure(c.name(), Font::Ui13);
            a.gfx.text(c.name(), R::new(x + 46.0, y, list.r() - x - 50.0, 24.0), Font::Ui13, p.kind(c.kind()), Align::Left);
            let dir = match (prefix.is_empty(), c.dir().is_empty()) {
                (true, _) => c.dir().to_string(),
                (false, true) => prefix.clone(),
                (false, false) => format!("{prefix}/{}", c.dir()),
            };
            a.gfx.text(&dir, R::new(x + 46.0 + nw + 8.0, y, (list.r() - x - 54.0 - nw).max(0.0), 24.0), Font::Ui13, p.subtle, Align::Left);
        }
        a.gfx.unclip();
        // Summary.
        let chosen = self.chosen();
        let mut y = list.b() + 8.0;
        let mut x = body.x + 16.0;
        let (mut added, mut modified, mut deleted) = (0, 0, 0);
        for c in &chosen {
            match c.kind() {
                Some(Kind::Added) => added += 1,
                Some(Kind::Deleted) => deleted += 1,
                _ => modified += 1,
            }
        }
        if chosen.is_empty() {
            a.gfx.text("No files selected", R::new(x, y, 300.0, 20.0), Font::Ui13, p.subtle, Align::Left);
        }
        for (n, label, c) in [(added, "added", p.added), (modified, "modified", p.modified), (deleted, "deleted", p.deleted)] {
            if n > 0 {
                let s = format!("{n} {label}");
                let w = a.gfx.measure(&s, Font::Ui13);
                a.gfx.text(&s, R::new(x, y, w + 2.0, 20.0), Font::Ui13, c, Align::Left);
                x += w + 12.0;
            }
        }
        y += 24.0;
        let any_added = chosen.iter().any(|c| c.kind() == Some(Kind::Added));
        checkbox(a, body.x + 16.0, y, "Delete local copies of added files", any_added && self.delete_added, any_added, OPT1);
        y += 28.0;
        if !chosen.is_empty() {
            a.gfx.text("Rollback discards uncommitted changes in the selected files.", R::new(body.x + 16.0, y, body.w - 32.0, 18.0), Font::Ui12, p.subtle, Align::Left);
        }
        buttons(a, body, "Rollback", "Close", !chosen.is_empty());
    }
    fn click(&mut self, a: &mut App, id: u32, _x: f32, _y: f32, _n: u32) {
        match id {
            OK => {
                let files = self.chosen();
                let del = self.delete_added;
                self.done = true;
                with_view(a, |v, a| v.do_rollback(a, files, del));
            }
            CANCEL => self.done = true,
            OPT1 => self.delete_added = !self.delete_added,
            ROW.. => {
                if let Some(o) = self.on.get_mut((id - ROW) as usize) {
                    *o = !*o
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, _m: &Mods) -> bool {
        if VIRTUAL_KEY(vk) == VK_RETURN && !self.chosen().is_empty() {
            self.click(a, OK, 0.0, 0.0, 1);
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

// ------------------------------------------------------------------ Stash

pub struct StashDialog {
    repo: usize,
    branch: String,
    paths: Vec<String>,
    message: TextField,
    keep_index: bool,
    untracked: bool,
    field_r: R,
    done: bool,
}

impl StashDialog {
    pub fn new(repo: usize, branch: String, paths: Vec<String>) -> Self {
        Self { repo, branch, paths, message: TextField::new("").multiline().placeholder("WIP"), keep_index: false, untracked: false, field_r: R::default(), done: false }
    }
    fn accept(&mut self, a: &mut App) {
        self.done = true;
        let (repo, msg, keep, untracked, paths) = (self.repo, self.message.text.trim().to_string(), self.keep_index, self.untracked, std::mem::take(&mut self.paths));
        with_view(a, |v, a| v.do_stash(a, repo, msg, keep, untracked, paths));
    }
}

impl Dialog for StashDialog {
    fn title(&self) -> String {
        "Stash".into()
    }
    fn size(&self) -> (f32, f32) {
        (440.0, 290.0)
    }
    fn paint(&mut self, a: &mut App, body: R) {
        let t = a.theme;
        let mut y = body.y;
        if !self.branch.is_empty() {
            a.gfx.text(&format!("Current branch: {}", self.branch), R::new(body.x + 16.0, y, body.w - 32.0, 24.0), Font::Ui13, t.fg_muted, Align::Left);
            y += 28.0;
        }
        if !self.paths.is_empty() {
            let n = self.paths.len();
            a.gfx.text(&if n == 1 { format!("Stash {}", self.paths[0]) } else { format!("Stash {n} selected files") }, R::new(body.x + 16.0, y - 4.0, body.w - 32.0, 20.0), Font::Ui12, t.fg_muted, Align::Left);
            y += 18.0;
        }
        a.ui_label(R::new(body.x + 16.0, y, 100.0, 24.0), "Message:");
        y += 26.0;
        self.field_r = R::new(body.x + 16.0, y, body.w - 32.0, 66.0);
        let r = self.field_r;
        a.ui_field(&mut self.message, r, true, Hit::Dialog(FIELD));
        y += 74.0;
        let w = a.ui_checkbox(body.x + 16.0, y, "Keep index", self.keep_index, Hit::Dialog(OPT1));
        a.ui_checkbox(body.x + 16.0 + w + 16.0, y, "Include untracked files", self.untracked, Hit::Dialog(OPT2));
        buttons(a, body, "Create Stash", "Cancel", true);
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        match id {
            OK => self.accept(a),
            CANCEL => self.done = true,
            FIELD => {
                let r = self.field_r;
                self.message.click(a, r, x, y, crate::win::input::mods().shift, n)
            }
            OPT1 => self.keep_index = !self.keep_index,
            OPT2 => self.untracked = !self.untracked,
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        if VIRTUAL_KEY(vk) == VK_RETURN && m.ctrl {
            self.accept(a);
            return true;
        }
        self.message.key(vk, m, a.hwnd)
    }
    fn char(&mut self, _a: &mut App, c: char) -> bool {
        self.message.char(c)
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

// ------------------------------------------------------------------ Commit Options

pub struct CommitOptionsDialog {
    opts: CommitOptions,
    author: TextField,
    at: R,
    field_r: R,
    done: bool,
}

impl CommitOptionsDialog {
    pub fn new(opts: CommitOptions, at: R) -> Self {
        let author = TextField::new(opts.author.clone()).placeholder("Name <email>");
        Self { opts, author, at, field_r: R::default(), done: false }
    }
    /// Options apply as they change (the dialog may be closed with its ✕).
    fn sync(&mut self, a: &mut App) {
        self.opts.author = self.author.text.trim().to_string();
        let o = self.opts.clone();
        with_view(a, |v, _| v.opts = o);
    }
    fn section(a: &mut App, r: R, title: &str) {
        let t = a.theme;
        let w = a.gfx.measure(title, Font::Ui13);
        a.gfx.text(title, R::new(r.x, r.y, w + 2.0, r.h), Font::Ui13, t.fg_strong, Align::Left);
        a.gfx.fill(R::new(r.x + w + 8.0, r.y + r.h / 2.0, (r.w - w - 8.0).max(0.0), 1.0), t.border_popup);
    }
}

impl Dialog for CommitOptionsDialog {
    fn title(&self) -> String {
        "Commit Options".into()
    }
    fn floating(&self) -> Option<R> {
        Some(self.at)
    }
    fn size(&self) -> (f32, f32) {
        (384.0, 250.0)
    }
    fn paint(&mut self, a: &mut App, body: R) {
        let x = body.x + 16.0;
        let w = body.w - 32.0;
        let mut y = body.y;
        Self::section(a, R::new(x, y, w, 24.0), "Git");
        y += 30.0;
        a.ui_label(R::new(x + 16.0, y, 60.0, 28.0), "Author:");
        self.field_r = R::new(x + 76.0, y, w - 76.0, 28.0);
        let r = self.field_r;
        a.ui_field(&mut self.author, r, true, Hit::Dialog(FIELD));
        y += 34.0;
        a.ui_checkbox(x + 16.0, y, "Sign-off commit", self.opts.sign_off, Hit::Dialog(OPT1));
        y += 34.0;
        Self::section(a, R::new(x, y, w, 24.0), "Commit Checks");
        y += 30.0;
        a.ui_checkbox(x + 16.0, y, "Run Git hooks", self.opts.run_hooks, Hit::Dialog(OPT2));
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        match id {
            FIELD => {
                let r = self.field_r;
                self.author.click(a, r, x, y, crate::win::input::mods().shift, n)
            }
            OPT1 => self.opts.sign_off = !self.opts.sign_off,
            OPT2 => self.opts.run_hooks = !self.opts.run_hooks,
            _ => {}
        }
        self.sync(a);
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        if matches!(VIRTUAL_KEY(vk), VK_RETURN | VK_ESCAPE) {
            self.sync(a);
            self.done = true;
            return true;
        }
        let r = self.author.key(vk, m, a.hwnd);
        self.sync(a);
        r
    }
    fn char(&mut self, a: &mut App, c: char) -> bool {
        let r = self.author.char(c);
        self.sync(a);
        r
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
