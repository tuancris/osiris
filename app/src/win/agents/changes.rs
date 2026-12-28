//! What a task changed on disk: the files since it started, or of one turn (the "2 files
//! changed" line under a message), with their diffs and rollback.

use super::*;
use crate::win::diff::{DiffRequest, DiffSet, DiffSide};
use ide_agent::{AgentChange, AgentChangesView};
use ide_vcs::ChangeKind;

const HEAD: f32 = 34.0;
const ROW: f32 = 25.0;

fn on_disk(path: &std::path::Path) -> String {
    std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

impl Agents {
    /// Shows the changed files instead of the conversation: of `turn`, or of the whole task.
    pub(super) fn show_changes(&mut self, app: &mut App, id: &str, turn: Option<usize>) {
        let s = self.session(id);
        s.file_scroll = 0.0;
        s.scope = turn;
        self.load_changes(app, id);
    }

    pub(super) fn load_changes(&mut self, app: &mut App, id: &str) {
        let Some(hub) = self.hub.clone() else { return };
        let (tx, rx) = std::sync::mpsc::channel();
        let s = self.session(id);
        s.changes = Some(rx);
        s.files = None;
        let scope = s.scope;
        let mgr = hub.mgr.clone();
        let notify = app.notify();
        let id = id.to_string();
        hub.rt.spawn(async move {
            let r = match scope {
                Some(turn) => mgr.changes_of_turn(&id, turn).await,
                None => mgr.changes(&id).await,
            };
            let _ = tx.send(r.map_err(|e| e.to_string()));
            notify();
        });
    }

    /// Diff of a file the agent changed: before the task or turn ↔ after it.
    pub(super) fn open_change_diff(&mut self, app: &mut App, id: &str, path: std::path::PathBuf) {
        let Some(hub) = self.hub.clone() else { return };
        let tx = self.diff_chan.0.clone();
        let s = self.session(id);
        let scope = s.scope.filter(|_| s.files.is_some());
        let mgr = hub.mgr.clone();
        let notify = app.notify();
        let id = id.to_string();
        hub.rt.spawn(async move {
            let r = match scope {
                Some(turn) => mgr.texts_of_turn(&id, turn, path.clone()).await,
                None => mgr.base_text(&id, path.clone(), AgentChangesView::SinceStart).await.map(|t| (t, None)),
            };
            let r = r.map_err(|e| e.to_string()).map(|(before, after)| {
                let now = after.is_none();
                DiffRequest {
                    left: DiffSide { title: if scope.is_some() { "Before this turn" } else { "Before the task" }.into(), text: before.unwrap_or_default() },
                    right: DiffSide {
                        title: if now { "Now" } else { "After this turn" }.into(),
                        text: after.map_or_else(|| on_disk(&path), Option::unwrap_or_default),
                    },
                    right_editable: now && path.is_file(),
                    revs: Default::default(),
                    path,
                }
            });
            let _ = tx.send(r);
            notify();
        });
    }

    pub(super) fn diff_ready(&self, app: &mut App, r: Result<DiffRequest, String>) {
        match r {
            Err(e) => app.flash(format!("Diff unavailable: {}", first_line(&e))),
            Ok(file) => {
                let rel = app.project.as_ref().map_or_else(|| file.path.display().to_string(), |r| complete::rel(r, &file.path));
                crate::win::diff::open_diff(app, DiffSet { title: format!("Agent changes · {rel}"), files: vec![file], selected: 0 });
            }
        }
    }

    /// Puts `rel` (or every listed file) back as it was when the task or its last turn
    /// started, after asking.
    pub(super) fn rollback(&mut self, app: &mut App, id: &str, rel: Option<String>) {
        let Some(hub) = self.hub.clone() else { return };
        let (tx, rx) = std::sync::mpsc::channel();
        let s = self.session(id);
        let (view, since) = if s.scope.is_some() { (AgentChangesView::LastTurn, "this turn") } else { (AgentChangesView::SinceStart, "the task") };
        s.rollback = Some(rx);
        let what = rel.clone().map_or_else(|| format!("every file {since} changed"), |r| format!("\"{r}\""));
        let id = id.to_string();
        let notify = app.notify();
        app.open_dialog(Box::new(crate::win::dialogs::ConfirmDialog::new(
            "Rollback Agent Changes",
            &format!("Put {what} back as it was when {since} started?\n\nEdits made since then, also yours, are lost."),
            "Rollback",
            move |_app| {
                let mgr = hub.mgr.clone();
                hub.rt.spawn(async move {
                    let r = mgr.rollback_changes(&id, rel.map(|r| vec![r]), view).await.map_err(|e| e.to_string());
                    let _ = tx.send(r);
                    notify();
                });
            },
        )));
    }

    /// Roll Back to Here: the conversation and the files as they were before turn `turn`.
    pub(super) fn roll_back_to(&mut self, app: &mut App, id: &str, turn: u32) {
        let Some(hub) = self.hub.clone() else { return };
        let id = id.to_string();
        app.open_dialog(Box::new(crate::win::dialogs::ConfirmDialog::new(
            "Roll Back to Here",
            "Remove this message and everything after it from the conversation, and put the files changed since then back?\n\nThe message returns to the prompt for editing.",
            "Roll Back",
            move |_app| hub.roll_back_to(&id, turn),
        )));
    }

    pub(super) fn paint_changes(&mut self, app: &mut App, tv: &TaskView, r: R, x: f32, w: f32) {
        let t = app.theme;
        let id = tv.task.id.as_str();
        let turns = tv.entries.iter().filter(|e| matches!(***e, AgentEntry::User { steered: false, .. })).count();
        let s = self.session(id);
        let (scope, loading, rolling) = (s.scope, s.changes.is_some(), s.rollback.is_some());
        let files: Result<Vec<AgentChange>, String> = s.files.clone().unwrap_or(Ok(Vec::new()));
        // Which changes: the whole task's or one turn's.
        let last = turns.checked_sub(1);
        let mut tabs = vec![(None, "Since the task started".to_string())];
        if let Some(turn) = scope.filter(|s| Some(*s) != last) {
            tabs.push((Some(turn), format!("Turn {}", turn + 1)));
        }
        if let Some(l) = last {
            tabs.push((Some(l), "Last turn".into()));
        }
        let mut tx = x;
        for (to, label) in tabs {
            let lw = app.gfx.measure(&label, Font::Ui12) + 20.0;
            let b = R::new(tx, r.y + 6.0, lw, 24.0);
            let h = self.target(Target::ChangesOf(to));
            if scope == to {
                app.gfx.fill_round(b, 4.0, t.toolbar_pressed);
            } else if app.hover_is(h) {
                app.gfx.fill_round(b, 4.0, t.toolbar_hover);
            }
            app.gfx.text(&label, b, Font::Ui12, if scope == to { t.fg_strong } else { t.fg_muted }, Align::Center);
            app.push_hit(b, h);
            tx += lw + 4.0;
        }
        let body = R::new(r.x, r.y + HEAD, r.w, r.h - HEAD);
        if loading {
            return app.ui_empty(body, "Loading changes…", &[]);
        }
        let files = match files {
            Err(e) => return app.ui_empty(body, &e, &[]),
            Ok(f) if f.is_empty() => return app.ui_empty(body, "No changes", &[]),
            Ok(f) => f,
        };
        let can_roll = !rolling && !busy(tv.task.status) && (scope.is_none() || scope == last);
        let (added, removed) = files.iter().fold((0, 0), |(a, d), f| (a + f.added, d + f.removed));
        let head = if files.len() == 1 { "1 file changed".to_string() } else { format!("{} files changed", files.len()) };
        app.gfx.text(&format!("{head}  +{added} −{removed}"), R::new(x, body.y, w - 120.0, ROW), Font::Ui12, t.fg_muted, Align::Left);
        if can_roll {
            let all = self.target(Target::Rollback(None));
            let lw = app.gfx.measure("Rollback All", Font::Ui12);
            self.link(app, x + w - lw - 4.0, body.y + 2.0, "Rollback All", all);
        }
        let page = ((body.h - ROW - 4.0) / ROW).max(1.0) as usize;
        let s = self.session(id);
        s.file_scroll = s.file_scroll.clamp(0.0, files.len().saturating_sub(page) as f32);
        let skip = s.file_scroll as usize;
        for (i, f) in files.iter().skip(skip).take(page).enumerate() {
            let row = R::new(x - 4.0, body.y + ROW + 4.0 + ROW * i as f32, w + 8.0, ROW);
            let h = self.target(Target::ChangeFile(f.path.0.clone()));
            if app.hover_is(h) {
                app.gfx.fill_round(row, 4.0, t.tree_hover);
            }
            app.push_hit(row, h);
            app.gfx.icon(icons::for_file(&f.rel_path), t.dark, x, row.y + 4.5, 16.0);
            let mut right = x + w;
            if can_roll {
                let back = self.target(Target::Rollback(Some(f.rel_path.clone())));
                app.ui_icon_button(right - 24.0, row.y + 0.5, UNDO, back, true);
                right -= 30.0;
            }
            for (n, mark, c) in [(f.removed, "−", t.danger), (f.added, "+", t.success)] {
                if n > 0 {
                    let s = format!("{mark}{n}");
                    let sw = app.gfx.measure(&s, Font::Ui12);
                    app.gfx.text(&s, R::new(right - sw, row.y, sw + 4.0, ROW), Font::Ui12, c, Align::Left);
                    right -= sw + 6.0;
                }
            }
            let color = match f.kind {
                ChangeKind::Added | ChangeKind::Untracked => t.success,
                ChangeKind::Deleted => t.fg_muted,
                _ => t.vcs_modified,
            };
            let rel = f.rel_path.replace('\\', "/");
            let (dir, name) = rel.rsplit_once('/').unwrap_or(("", &rel));
            let nw = app.gfx.measure(name, Font::Ui13).min((right - x - 34.0).max(0.0));
            app.gfx.text(name, R::new(x + 24.0, row.y, nw + 4.0, ROW), Font::Ui13, color, Align::Left);
            app.gfx.text(dir, R::new(x + 34.0 + nw, row.y, (right - x - nw - 44.0).max(0.0), ROW), Font::Ui12, t.fg_muted, Align::Left);
        }
        app.ui_vscroll(R::new(body.x, body.y + ROW, body.w, body.h - ROW), files.len() as f32 * ROW, skip as f32 * ROW, None);
    }
}
