//! Interactive rebase: the plan dialog (pick, reword, squash, fixup, drop, reorder) and the
//! commit menu actions built on it (edit a message, drop and squash commits).

use super::form::{Ask, Form, Kind};
use super::git::{self, Res, git};
use super::ops::{self, exec_with};
use super::repo;
use crate::icons;
use crate::win::{
    app::{App, Hit},
    gfx::{Align, Font, R},
    input::{Mods, mods},
    panel::Dialog,
    ui::TextField,
};
use std::{
    any::Any,
    path::{Path, PathBuf},
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Do {
    Pick,
    Reword,
    Squash,
    Fixup,
    Drop,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub hash: String,
    pub subject: String,
    pub message: String,
    pub author: String,
    pub todo: Do,
    /// New message of a reworded commit or of the commit a squash ends up in.
    pub reword: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub root: PathBuf,
    /// Commits after this one are rewritten; None rewrites from the first commit.
    pub base: Option<String>,
    pub onto: Option<String>,
    pub switch: Option<String>,
    pub entries: Vec<Entry>,
}

/// The commits from `base` (exclusive) to `tip`, oldest first.
fn commits(root: &Path, base: Option<&str>, tip: &str) -> Res<Vec<Entry>> {
    let range = base.map_or(tip.to_string(), |b| format!("{b}..{tip}"));
    let s = git(root, &["log", "--reverse", "--topo-order", "--format=%H%x1f%P%x1f%s%x1f%an%x1f%B%x1e", &range, "--"])?;
    let mut v = Vec::new();
    for r in s.split('\u{1e}').map(|r| r.trim_start_matches('\n')).filter(|r| !r.is_empty()) {
        let f: Vec<&str> = r.splitn(5, '\u{1f}').collect();
        if f.len() < 5 {
            continue;
        }
        if f[1].split_whitespace().count() > 1 {
            return Err(format!("The range contains a merge commit ({} {}), which an interactive rebase would flatten.", &f[0][..8], f[2]));
        }
        v.push(Entry { hash: f[0].into(), subject: f[2].into(), author: f[3].into(), message: f[4].trim_end().into(), todo: Do::Pick, reword: None });
    }
    Ok(v)
}

/// The plan that rewrites `hash` and everything after it, all picked.
pub fn plan_from(root: &Path, hash: &str) -> Res<Plan> {
    if git(root, &["merge-base", "--is-ancestor", hash, "HEAD"]).is_err() {
        return Err("The commit is not in the current branch".into());
    }
    if repo::stopped(root).is_some() {
        return Err("Finish or abort the operation in progress first.".into());
    }
    for b in git(root, &["for-each-ref", "--contains", hash, "--format=%(refname:strip=3)", "refs/remotes"]).unwrap_or_default().lines() {
        if repo::is_protected(b) {
            return Err(format!("The commit is already in the protected remote branch '{b}'."));
        }
    }
    let parent = git(root, &["rev-parse", "--verify", "--quiet", &format!("{hash}^")]).ok().map(|s| s.trim().to_string());
    let entries = commits(root, parent.as_deref(), "HEAD")?;
    Ok(Plan { root: root.to_path_buf(), base: parent, entries, ..Default::default() })
}

/// Runs the plan without an editor: git reads our todo list, new messages come from files.
pub fn execute(p: &Plan) -> Res<String> {
    let live: Vec<&Entry> = p.entries.iter().filter(|e| e.todo != Do::Drop).collect();
    if live.first().is_some_and(|e| matches!(e.todo, Do::Squash | Do::Fixup)) {
        return Err("The first commit cannot be squashed: there is nothing before it.".into());
    }
    let dir = std::env::temp_dir().join(format!("osiris-rebase-{}-{}", std::process::id(), p.entries.first().map_or("", |e| &e.hash[..8.min(e.hash.len())])));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let sh = |f: &Path| format!("'{}'", f.to_string_lossy().replace('\\', "/").replace('\'', "'\\''"));
    let mut todo = String::new();
    let mut amend = |todo: &mut String, n: usize, text: &str| -> Res<()> {
        let f = dir.join(format!("message-{n}"));
        std::fs::write(&f, text).map_err(|e| e.to_string())?;
        todo.push_str(&format!("exec git commit --amend --no-verify --allow-empty --cleanup=strip -q -F {}\n", sh(&f)));
        Ok(())
    };
    let mut i = 0;
    while i < p.entries.len() {
        let e = &p.entries[i];
        i += 1;
        if e.todo == Do::Drop {
            todo.push_str(&format!("drop {}\n", e.hash));
            continue;
        }
        todo.push_str(&format!("pick {}\n", e.hash));
        // Everything folded into this commit, then its message once.
        let mut message = e.reword.clone().unwrap_or_else(|| e.message.clone());
        let mut changed = e.todo == Do::Reword && message != e.message;
        while let Some(n) = p.entries.get(i).filter(|n| matches!(n.todo, Do::Squash | Do::Fixup | Do::Drop)) {
            i += 1;
            if n.todo == Do::Drop {
                todo.push_str(&format!("drop {}\n", n.hash));
                continue;
            }
            todo.push_str(&format!("fixup {}\n", n.hash));
            if n.todo == Do::Squash {
                message = n.reword.clone().unwrap_or_else(|| format!("{message}\n\n{}", n.message));
                changed = true;
            }
        }
        if changed {
            amend(&mut todo, i, &message)?;
        }
    }
    let list = dir.join("todo");
    std::fs::write(&list, todo).map_err(|e| e.to_string())?;
    let editor = format!("cp {}", sh(&list));
    let mut args = vec!["rebase", "-i", "--autostash", "--empty=keep"];
    if let Some(o) = &p.onto {
        args.extend(["--onto", o]);
    }
    match &p.base {
        Some(b) => args.push(b),
        None => args.push("--root"),
    }
    args.extend(p.switch.as_deref());
    let r = exec_with(&p.root, &args, &[("GIT_SEQUENCE_EDITOR", &editor), ("GIT_EDITOR", "true")], None);
    // A stopped rebase still needs the message files for its later steps.
    if repo::stopped(&p.root).is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    r
}

fn start(a: &mut App, title: &'static str, ok: impl Into<String>, p: Plan) {
    ops::op(a, title, ok, move || execute(&p));
}

// ------------------------------------------------------------------ commit menu actions

/// Loads the plan from `hash` on, then hands it to `f`; problems are shown as "Cannot rebase".
fn with_plan(a: &mut App, root: PathBuf, hash: String, f: impl FnOnce(&mut App, Plan) + 'static) {
    ops::run(a, move || plan_from(&root, &hash), move |a, r| match r {
        Ok(p) => f(a, p),
        Err(e) => a.notice("Cannot rebase", e, 2, vec![]),
    });
}

pub fn open_from(a: &mut App, root: PathBuf, hash: String) {
    with_plan(a, root, hash, |a, p| a.open_dialog(Box::new(PlanDialog::new(p))));
}

/// The Rebase dialog's --interactive option.
pub fn open_onto(a: &mut App, root: PathBuf, upstream: String, onto: Option<String>, switch: Option<String>) {
    let tip = switch.clone().unwrap_or_else(|| "HEAD".into());
    let (r2, u2) = (root.clone(), upstream.clone());
    ops::run(a, move || commits(&r2, Some(&u2), &tip), move |a, r| match r {
        Ok(entries) if entries.is_empty() => a.notice("Nothing to rebase", format!("There are no commits after {upstream}."), 1, vec![]),
        Ok(entries) => a.open_dialog(Box::new(PlanDialog::new(Plan { root, base: Some(upstream), onto, switch, entries }))),
        Err(e) => a.notice("Cannot rebase", e, 2, vec![]),
    });
}

/// Edit Commit Message… (F2).
pub fn edit_message(a: &mut App, root: PathBuf, hash: String) {
    with_plan(a, root, hash, |a, p| {
        let old = p.entries[0].message.clone();
        let short: String = p.entries[0].hash.chars().take(8).collect();
        let o2 = old.clone();
        Form::new("reword", format!("Edit Commit Message: {short}"), 600.0, "OK")
            .row("message", "", Kind::Area(TextField::new(old).multiline()))
            .on_change(move |f, _| {
                let t = f.text("message");
                f.blocked = t.is_empty() || t == o2.trim();
            })
            .on_ok(move |f, a| {
                let mut p = p.clone();
                p.entries[0].todo = Do::Reword;
                p.entries[0].reword = Some(f.text("message"));
                start(a, "Edit Commit Message", "Commit message changed", p);
                true
            })
            .open(a);
    });
}

/// `hashes` in log order (newest first).
pub fn drop_commits(a: &mut App, root: PathBuf, hashes: Vec<String>) {
    let Some(oldest) = hashes.last().cloned() else { return };
    with_plan(a, root, oldest, move |a, mut p| {
        let mut n = 0;
        for e in p.entries.iter_mut().filter(|e| hashes.contains(&e.hash)) {
            e.todo = Do::Drop;
            n += 1;
        }
        if n != hashes.len() {
            return a.notice("Cannot rebase", "Some of the commits are not in the current branch.", 2, vec![]);
        }
        let what = if n == 1 { format!("commit '{}'", p.entries[0].subject) } else { format!("{n} commits") };
        let ok = if n == 1 { "Commit dropped".to_string() } else { format!("{n} commits dropped") };
        if !crate::state::options().vcs.confirmation.confirm_drop_commits {
            return start(a, "Drop Commits", ok, p);
        }
        Ask::new("Drop Commits", format!("Drop {what} from the current branch? The commits after it are rewritten.")).button("Drop", move |a| start(a, "Drop Commits", ok, p)).cancel("Cancel").open(a);
    });
}

pub fn squash_commits(a: &mut App, root: PathBuf, hashes: Vec<String>) {
    let Some(oldest) = hashes.last().cloned() else { return };
    with_plan(a, root, oldest, move |a, mut p| {
        // The selected commits move next to the oldest one and fold into it.
        let (mut own, rest): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut p.entries).into_iter().partition(|e| hashes.contains(&e.hash));
        if own.len() != hashes.len() {
            return a.notice("Cannot rebase", "Some of the commits are not in the current branch.", 2, vec![]);
        }
        let n = own.len();
        let text = own.iter().map(|e| e.message.clone()).collect::<Vec<_>>().join("\n\n");
        for e in own.iter_mut().skip(1) {
            e.todo = Do::Fixup;
        }
        own.extend(rest);
        p.entries = own;
        Form::new("reword", format!("Squash {n} Commits"), 600.0, "Squash")
            .row("message", "", Kind::Area(TextField::new(text).multiline()))
            .on_change(|f, _| f.blocked = f.text("message").is_empty())
            .on_ok(move |f, a| {
                let mut p = p.clone();
                p.entries[0].todo = Do::Reword;
                p.entries[0].reword = Some(f.text("message"));
                start(a, "Squash Commits", format!("{n} commits squashed"), p);
                true
            })
            .open(a);
    });
}

// ------------------------------------------------------------------ plan dialog

const OK: u32 = 1;
const CANCEL: u32 = 2;
const MSG: u32 = 3;
const RESET: u32 = 4;
const B_ACT: u32 = 10;
const B_UP: u32 = 20;
const B_DOWN: u32 = 21;
const ROW: u32 = 100;
const ROW_H: f32 = 26.0;

pub struct PlanDialog {
    pub plan: Plan,
    original: Vec<Entry>,
    sel: usize,
    scroll: f32,
    msg: TextField,
    msg_focus: bool,
    msg_r: R,
    list: R,
    done: bool,
}

impl PlanDialog {
    pub fn new(plan: Plan) -> Self {
        let mut d = Self { original: plan.entries.clone(), plan, sel: 0, scroll: 0.0, msg: TextField::default().multiline(), msg_focus: false, msg_r: R::default(), list: R::default(), done: false };
        d.select(0);
        d
    }
    fn select(&mut self, i: usize) {
        self.sel = i.min(self.plan.entries.len().saturating_sub(1));
        self.show_message();
        let y = self.sel as f32 * ROW_H;
        self.scroll = self.scroll.min(y).max(y + ROW_H - self.list.h.max(ROW_H));
    }
    /// The message the selected commit will end up with.
    fn show_message(&mut self) {
        let Some(e) = self.plan.entries.get(self.sel) else { return };
        let text = match (&e.reword, e.todo) {
            (Some(m), _) => m.clone(),
            (None, Do::Squash) => {
                let into = self.plan.entries[..self.sel].iter().rfind(|x| !matches!(x.todo, Do::Drop | Do::Fixup));
                format!("{}{}", into.map(|x| format!("{}\n\n", x.reword.as_ref().unwrap_or(&x.message))).unwrap_or_default(), e.message)
            }
            _ => e.message.clone(),
        };
        self.msg.set(text);
        self.msg.caret = 0;
        self.msg.anchor = 0;
    }
    fn editable(&self) -> bool {
        self.plan.entries.get(self.sel).is_some_and(|e| matches!(e.todo, Do::Reword | Do::Squash))
    }
    pub fn set(&mut self, d: Do) {
        let first = self.plan.entries[..self.sel].iter().all(|e| e.todo == Do::Drop);
        if first && matches!(d, Do::Squash | Do::Fixup) {
            return;
        }
        if let Some(e) = self.plan.entries.get_mut(self.sel) {
            e.todo = if e.todo == d { Do::Pick } else { d };
            e.reword = None;
        }
        self.show_message();
        self.msg_focus = self.editable();
    }
    pub fn shift(&mut self, down: bool) {
        let to = if down { self.sel + 1 } else { self.sel.wrapping_sub(1) };
        if to < self.plan.entries.len() {
            self.plan.entries.swap(self.sel, to);
            self.select(to);
        }
    }
    fn problem(&self) -> Option<&'static str> {
        let first = self.plan.entries.iter().find(|e| e.todo != Do::Drop);
        match first {
            None => Some("Every commit would be dropped."),
            Some(e) if matches!(e.todo, Do::Squash | Do::Fixup) => Some("The first commit cannot be squashed: there is nothing before it."),
            _ => None,
        }
    }
    fn edited(&mut self) {
        let t = self.msg.text.clone();
        if let Some(e) = self.plan.entries.get_mut(self.sel) {
            e.reword = Some(t);
        }
    }
}

impl Dialog for PlanDialog {
    fn title(&self) -> String {
        let n = self.plan.entries.len();
        format!("Rebasing {n} Commit{}", if n == 1 { "" } else { "s" })
    }
    fn size(&self) -> (f32, f32) {
        (860.0, 520.0)
    }
    fn min_size(&self) -> (f32, f32) {
        (640.0, 320.0)
    }
    fn paint(&mut self, a: &mut App, b: R) {
        let t = a.theme;
        let mut x = b.x + 16.0;
        let cur = self.plan.entries.get(self.sel).map(|e| e.todo);
        for (i, (l, d)) in [("Pick", Do::Pick), ("Reword", Do::Reword), ("Squash", Do::Squash), ("Fixup", Do::Fixup), ("Drop", Do::Drop)].into_iter().enumerate() {
            let w = a.gfx.measure(l, Font::Ui13) + 24.0;
            let r = R::new(x, b.y, w, 26.0);
            if cur == Some(d) {
                a.gfx.fill_round(r, 4.0, t.tree_selected);
            }
            a.ui_button(r, l, false, true, Hit::Dialog(B_ACT + i as u32));
            x += w + 6.0;
        }
        x += 6.0;
        a.ui_icon_button(x, b.y + 1.0, icons::ARROW_UP, Hit::Dialog(B_UP), self.sel > 0);
        a.ui_icon_button(x + 26.0, b.y + 1.0, icons::ARROW_DOWN, Hit::Dialog(B_DOWN), self.sel + 1 < self.plan.entries.len());
        let top = b.y + 34.0;
        let foot = b.b() - 60.0;
        let mid = b.x + b.w * 0.58;
        let list = R::new(b.x + 16.0, top, mid - b.x - 24.0, foot - top);
        a.gfx.stroke_round(list, 4.0, t.border_popup, 1.0);
        let list = list.inset(4.0, 4.0);
        self.list = list;
        self.scroll = self.scroll.clamp(0.0, (self.plan.entries.len() as f32 * ROW_H - list.h).max(0.0));
        a.gfx.clip(list);
        for (i, e) in self.plan.entries.iter().enumerate() {
            let r = R::new(list.x, list.y + i as f32 * ROW_H - self.scroll, list.w, ROW_H);
            if r.b() < list.y || r.y > list.b() {
                continue;
            }
            let h = Hit::Dialog(ROW + i as u32);
            if i == self.sel {
                a.gfx.fill_round(r, 4.0, if self.msg_focus { t.tree_selected_inactive } else { t.tree_selected });
            } else if a.hover_is(h) {
                a.gfx.fill_round(r, 4.0, t.tree_hover);
            }
            a.push_hit(R::new(r.x, r.y.max(list.y), r.w, r.b().min(list.b()) - r.y.max(list.y)), h);
            let label = match e.todo {
                Do::Pick => "",
                Do::Reword => "reword",
                Do::Squash => "squash",
                Do::Fixup => "fixup",
                Do::Drop => "drop",
            };
            let folded = matches!(e.todo, Do::Squash | Do::Fixup);
            let x = r.x + 10.0 + if folded { 18.0 } else { 0.0 };
            let gone = e.todo == Do::Drop;
            a.gfx.ellipse(x + 2.0, r.y + ROW_H / 2.0, if folded { 2.5 } else { 4.0 }, if gone { t.fg_faint } else { t.accent });
            let c = if gone { t.fg_faint } else { t.fg_strong };
            let subject = if e.todo == Do::Reword { e.reword.as_ref().and_then(|m| m.lines().next()).unwrap_or(&e.subject) } else { &e.subject };
            let lw = if label.is_empty() { 0.0 } else { a.gfx.measure(label, Font::Ui12) + 14.0 };
            let w = r.r() - x - 18.0 - lw;
            a.gfx.text(subject, R::new(x + 14.0, r.y, w, ROW_H), Font::Ui13, c, Align::Left);
            if gone {
                a.gfx.fill(R::new(x + 14.0, r.y + ROW_H / 2.0, a.gfx.measure(subject, Font::Ui13).min(w), 1.0), t.fg_faint);
            }
            if !label.is_empty() {
                a.gfx.text(label, R::new(r.r() - lw, r.y, lw - 6.0, ROW_H), Font::Ui12, t.fg_muted, Align::Right);
            }
        }
        a.gfx.unclip();
        a.ui_vscroll(list, self.plan.entries.len() as f32 * ROW_H, self.scroll, None);
        // Message of the selected commit.
        if let Some(e) = self.plan.entries.get(self.sel) {
            let r = R::new(mid, top, b.r() - mid - 16.0, foot - top);
            a.gfx.text(&format!("{}  {}", &e.hash[..8.min(e.hash.len())], e.author), R::new(r.x, r.y, r.w, 22.0), Font::Ui12, t.fg_muted, Align::Left);
            let mr = R::new(r.x, r.y + 26.0, r.w, r.h - 26.0);
            self.msg_r = mr;
            if self.editable() {
                a.ui_field(&mut self.msg, mr, self.msg_focus, Hit::Dialog(MSG));
            } else {
                a.gfx.clip(mr);
                a.gfx.paragraph(&self.msg.text, mr, Font::Ui13, t.fg);
                a.gfx.unclip();
            }
        }
        let y = b.b() - 44.0;
        let p = self.problem();
        let w = a.button_w("Reset");
        a.ui_button(R::new(b.x + 16.0, y, w, 28.0), "Reset", false, true, Hit::Dialog(RESET));
        if let Some(p) = p {
            a.gfx.text(p, R::new(b.x + 30.0 + w, y, 420.0, 28.0), Font::Ui12, t.danger, Align::Left);
        }
        let (cw, ow) = (a.button_w("Cancel"), a.button_w("Start Rebasing"));
        a.ui_button(R::new(b.r() - 16.0 - cw - 10.0 - ow, y, ow, 28.0), "Start Rebasing", true, p.is_none(), Hit::Dialog(OK));
        a.ui_button(R::new(b.r() - 16.0 - cw, y, cw, 28.0), "Cancel", false, true, Hit::Dialog(CANCEL));
    }
    fn click(&mut self, a: &mut App, id: u32, x: f32, y: f32, n: u32) {
        match id {
            OK if self.problem().is_none() => {
                self.done = true;
                start(a, "Rebase", "Rebase finished", self.plan.clone());
            }
            CANCEL => self.done = true,
            RESET => {
                self.plan.entries = self.original.clone();
                self.select(0);
            }
            MSG => {
                self.msg_focus = true;
                let r = self.msg_r;
                self.msg.click(a, r, x, y, mods().shift, n);
            }
            B_ACT..B_UP => self.set([Do::Pick, Do::Reword, Do::Squash, Do::Fixup, Do::Drop][(id - B_ACT).min(4) as usize]),
            B_UP => self.shift(false),
            B_DOWN => self.shift(true),
            ROW.. => {
                self.msg_focus = false;
                self.select((id - ROW) as usize);
                if n == 2 {
                    self.set(Do::Reword);
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, a: &mut App, vk: u16, m: &Mods) -> bool {
        let key = VIRTUAL_KEY(vk);
        if self.msg_focus {
            if key == VK_ESCAPE {
                self.msg_focus = false;
                return true;
            }
            let used = self.msg.key(vk, m, a.hwnd);
            if self.editable() {
                self.edited();
            }
            return used;
        }
        match key {
            VK_UP if m.alt => self.shift(false),
            VK_DOWN if m.alt => self.shift(true),
            VK_UP => self.select(self.sel.saturating_sub(1)),
            VK_DOWN => self.select(self.sel + 1),
            VK_P if !m.ctrl => self.set(Do::Pick),
            VK_R | VK_F2 if !m.ctrl => self.set(Do::Reword),
            VK_S if !m.ctrl => self.set(Do::Squash),
            VK_F if !m.ctrl => self.set(Do::Fixup),
            VK_D | VK_DELETE if !m.ctrl => self.set(Do::Drop),
            _ => return false,
        }
        true
    }
    fn char(&mut self, _a: &mut App, c: char) -> bool {
        if !self.msg_focus || !self.editable() {
            return false;
        }
        let used = self.msg.char(c);
        self.edited();
        used
    }
    fn wheel(&mut self, _a: &mut App, _x: f32, _y: f32, l: f32) {
        self.scroll += l * ROW_H;
    }
    fn text_cursor(&self, id: u32) -> bool {
        id == MSG
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}
