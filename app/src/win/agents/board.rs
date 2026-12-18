//! The pages that manage many agents at once:
//!
//! * **Agent Tasks** (`agent-manager`): every task as a card in three columns — *Needs you*
//!   (waiting for an answer, failed, out of quota), *Working* and *Done* — with its agent, branch,
//!   context use and tokens, and the actions that matter on a card: open, stop, fork, archive,
//!   switch agent, show all changes, merge or open a pull request.
//! * **Swarm Board** (`swarm-board`): the teams, their members (status, machine, remove, move to
//!   another machine), the bulletin board with a box to post to it, and the machines members
//!   may run on (this computer and the SSH configurations).
//! * **Automations** (`automations`): scheduled tasks (see `automations.rs`), with a dialog to
//!   create and edit them, Run Now, export and import of `.automation.md` files.

use super::automations::{self, format_local};
use super::hub::{Hub, TaskView};
use super::{Agents, Pick, Target, ago, busy, first_line, provider_icon, status_text};
use crate::icons;
use crate::win::app::{App, Hit};
use crate::win::gfx::{Align, Font, R};
use crate::win::input::Mods;
use crate::win::menu::{Action, MenuItem};
use crate::win::panel::Dialog;
use crate::win::ui::TextField;
use ide_agent::{
    AgentAutomation, AgentStatus, AutomationContinuity, AutomationPermissionMode, AutomationTrigger, Isolation,
};
use std::any::Any;
use std::sync::Arc;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub const MANAGER: &str = "agent-manager";
pub const SWARM: &str = "swarm-board";
pub const AUTOS: &str = "automations";

/// What a card action does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Stop,
    Archive(bool),
    Fork,
    Changes,
    Merge,
    Pr,
}

#[derive(Clone, Copy, PartialEq)]
enum Column {
    Attention,
    Working,
    Done,
}

fn column(s: AgentStatus) -> Column {
    match s {
        AgentStatus::NeedsInput | AgentStatus::Failed | AgentStatus::Limited => Column::Attention,
        AgentStatus::Starting | AgentStatus::Running => Column::Working,
        AgentStatus::Ready | AgentStatus::Archived => Column::Done,
    }
}

fn tokens(n: u32) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..1_000_000 => format!("{:.1}k", n as f32 / 1000.0),
        _ => format!("{:.1}M", n as f32 / 1_000_000.0),
    }
}

impl Agents {
    // ------------------------------------------------------------ Agent Tasks

    pub(super) fn paint_manager(&mut self, app: &mut App, body: R) {
        let t = app.theme;
        let Some(hub) = self.hub(app) else {
            app.ui_empty(body, "Open a project to use agents", &[]);
            return;
        };
        let all: Vec<TaskView> = hub.store.lock().tasks.iter().map(TaskView::summary).collect();
        let archived = all.iter().filter(|v| v.task.status == AgentStatus::Archived).count();
        let tasks: Vec<&TaskView> =
            all.iter().filter(|v| self.show_archived || v.task.status != AgentStatus::Archived).collect();
        // Header.
        let x = body.x + 20.0;
        let hy = body.y + 12.0;
        app.gfx.text("Agent Tasks", R::new(x, hy, 200.0, 28.0), Font::Ui15, t.fg_strong, Align::Left);
        let count = |c: Column| tasks.iter().filter(|v| column(v.task.status) == c && v.task.status != AgentStatus::Archived).count();
        let (need, work, done) = (count(Column::Attention), count(Column::Working), count(Column::Done));
        let summary = format!("{work} working · {need} need you · {done} done");
        app.gfx.text(&summary, R::new(x + 130.0, hy, 320.0, 28.0), Font::Ui12, t.fg_muted, Align::Left);
        let mut bx = body.r() - 20.0;
        for (label, tg, primary) in [
            ("Swarm Board", Target::OpenPage(SWARM.into()), false),
            ("Automations", Target::OpenPage(AUTOS.into()), false),
            ("New Task", Target::ListNew, true),
        ] {
            let w = app.button_w(label);
            bx -= w;
            let h = self.target(tg);
            app.ui_button(R::new(bx, hy, w, 28.0), label, primary, true, h);
            bx -= 8.0;
        }
        let h = self.target(Target::ShowArchived);
        let label = format!("Show archived ({archived})");
        let cw = 22.0 + app.gfx.measure(&label, Font::Ui13) + 4.0;
        app.ui_checkbox(bx - cw - 8.0, hy + 2.0, &label, self.show_archived, h);
        // Columns.
        let top = hy + 44.0;
        app.gfx.fill(R::new(body.x, top - 6.0, body.w, 1.0), t.border);
        let area = R::new(body.x, top, body.w, body.b() - top);
        if tasks.is_empty() {
            let h = self.target(Target::ListNew);
            app.ui_empty(area, "No agent tasks yet", &[("New Agent Task", h)]);
            return;
        }
        let cols = [
            (Column::Attention, "Needs you", t.warning),
            (Column::Working, "Working", t.accent),
            (Column::Done, "Done", t.success),
        ];
        let wide = area.w >= 760.0;
        let card_h = 74.0;
        app.gfx.clip(area);
        let scroll = self.board_scroll;
        let mut content: f32 = 0.0;
        if wide {
            let gap = 12.0;
            let cw = (area.w - 40.0 - gap * 2.0) / 3.0;
            for (k, (col, name, color)) in cols.iter().enumerate() {
                let cx = area.x + 20.0 + k as f32 * (cw + gap);
                let list: Vec<&&TaskView> = tasks.iter().filter(|v| column(v.task.status) == *col).collect();
                let mut y = area.y + 4.0 - scroll;
                app.gfx.ellipse(cx + 5.0, y + 11.0, 4.0, *color);
                app.gfx.text(&format!("{name}  {}", list.len()), R::new(cx + 16.0, y, cw, 22.0), Font::Ui13Bold, t.fg_strong, Align::Left);
                y += 28.0;
                for v in list {
                    if y + card_h >= area.y && y <= area.b() {
                        self.card(app, &hub, R::new(cx, y, cw, card_h), v);
                    }
                    y += card_h + 8.0;
                }
                content = content.max(y + scroll - area.y);
            }
        } else {
            let mut y = area.y + 4.0 - scroll;
            for (col, name, color) in cols {
                let list: Vec<&&TaskView> = tasks.iter().filter(|v| column(v.task.status) == col).collect();
                if list.is_empty() {
                    continue;
                }
                app.gfx.ellipse(area.x + 25.0, y + 11.0, 4.0, color);
                app.gfx.text(&format!("{name}  {}", list.len()), R::new(area.x + 36.0, y, 300.0, 22.0), Font::Ui13Bold, t.fg_strong, Align::Left);
                y += 28.0;
                for v in list {
                    if y + card_h >= area.y && y <= area.b() {
                        self.card(app, &hub, R::new(area.x + 20.0, y, area.w - 40.0, card_h), v);
                    }
                    y += card_h + 8.0;
                }
                y += 8.0;
            }
            content = y + scroll - area.y;
        }
        app.gfx.unclip();
        self.board_scroll = self.board_scroll.clamp(0.0, (content - area.h + 12.0).max(0.0));
        app.ui_vscroll(area, content, self.board_scroll, None);
    }

    fn card(&mut self, app: &mut App, hub: &Arc<Hub>, r: R, v: &TaskView) {
        let t = app.theme;
        let task = &v.task;
        let open = self.target(Target::Card(task.id.clone()));
        app.gfx.fill_round(r, 8.0, if app.hover_is(open) { t.tree_hover } else { t.island });
        let attention = column(task.status) == Column::Attention;
        app.gfx.stroke_round(r, 8.0, if attention { t.warning } else { t.border }, 1.0);
        app.push_hit(r, open);
        // Line 1: agent, title, age.
        app.gfx.icon(provider_icon(&task.provider), t.dark, r.x + 10.0, r.y + 9.0, 16.0);
        let when = ago(task.updated_ms);
        let ww = app.gfx.measure(&when, Font::Ui12);
        app.gfx.text(&task.title, R::new(r.x + 32.0, r.y + 4.0, r.w - 48.0 - ww, 26.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        app.gfx.text(&when, R::new(r.r() - 10.0 - ww, r.y + 4.0, ww + 2.0, 26.0), Font::Ui12, t.fg_muted, Align::Left);
        // Line 2: status, where, context and tokens.
        let provider = hub.store.lock().provider(&task.provider).map(|p| p.name.clone()).unwrap_or(task.provider.clone());
        let status = match (&task.error, task.status) {
            (Some(e), AgentStatus::Failed | AgentStatus::Limited) => format!("{} — {}", status_text(task.status), first_line(e)),
            _ => status_text(task.status).to_string(),
        };
        let mut meta = vec![provider];
        match (&task.branch, task.isolation) {
            (Some(b), Isolation::Worktree) => meta.push(format!("⎇ {b}")),
            _ => meta.push("local".into()),
        }
        if let Some(m) = &task.remote {
            meta.push(format!("on {}", m.label));
        }
        if let Some(u) = &task.usage
            && u.size > 0
        {
            meta.push(format!("{}% context", u.used as u64 * 100 / u.size as u64));
        }
        if let Some(tk) = &task.stats.tokens {
            meta.push(format!("↑{} ↓{}", tokens(tk.input + tk.cached), tokens(tk.output)));
        }
        if let Some(a) = &task.automation {
            meta.push(format!("⏱ {}", a.automation_name));
        }
        let sc = match column(task.status) {
            Column::Attention => if task.status == AgentStatus::NeedsInput { t.warning } else { t.danger },
            Column::Working => t.accent,
            Column::Done => t.fg_muted,
        };
        let sw = app.gfx.measure(&status, Font::Ui12).min(r.w * 0.55);
        app.gfx.text(&status, R::new(r.x + 12.0, r.y + 27.0, sw + 2.0, 20.0), Font::Ui12, sc, Align::Left);
        app.gfx.text(&format!("·  {}", meta.join("  ·  ")), R::new(r.x + 18.0 + sw, r.y + 27.0, r.w - sw - 30.0, 20.0), Font::Ui12, t.fg_muted, Align::Left);
        // Line 3: actions.
        let mut lx = r.x + 12.0;
        let ly = r.y + 50.0;
        let mut acts: Vec<(&str, Act)> = Vec::new();
        if busy(task.status) {
            acts.push(("Stop", Act::Stop));
        }
        if task.status == AgentStatus::Archived {
            acts.push(("Unarchive", Act::Archive(false)));
        } else if !busy(task.status) {
            acts.push(("Archive", Act::Archive(true)));
        }
        if !busy(task.status) && task.status != AgentStatus::Archived {
            acts.push(("Fork", Act::Fork));
        }
        acts.push(("Changes", Act::Changes));
        if task.isolation == Isolation::Worktree && task.branch.is_some() && !busy(task.status) {
            acts.push(("Merge", Act::Merge));
            acts.push(("Pull Request", Act::Pr));
        }
        for (label, act) in acts {
            if lx + 60.0 > r.r() - 30.0 {
                break;
            }
            let h = self.target(Target::CardAct(task.id.clone(), act));
            lx += self.link(app, lx, ly, label, h) + 14.0;
        }
        let more = self.target(Target::CardMenu(task.id.clone()));
        app.ui_icon_button(r.r() - 30.0, ly - 3.0, icons::MORE_V, more, true);
    }

    /// The task's menu (cards, the Agents list, the conversation's ⋯).
    pub(super) fn task_menu(&mut self, app: &mut App, id: &str, x: f32, y: f32) {
        let Some(hub) = self.hub(app) else { return };
        let Some(task) = hub.store.lock().task(id).map(|v| v.task.clone()) else { return };
        let providers = hub.store.lock().providers.clone();
        let running = busy(task.status);
        let mut items = vec![self.pick("Open", Pick::OpenTask(id.into()))];
        if running {
            items.push(self.pick("Stop", Pick::StopTask(id.into())).icon(icons::STOP));
        }
        items.push(self.pick("Rename…", Pick::Rename(id.into())));
        items.push(MenuItem::sep());
        if !running && task.status != AgentStatus::Archived {
            items.push(self.pick("Fork into a New Task", Pick::Fork(id.into())));
        }
        let mut switch = Vec::new();
        for p in providers.iter().filter(|p| p.installed && p.id != task.provider) {
            switch.push(self.pick(p.name.clone(), Pick::Handoff(id.into(), p.id.clone())).icon(provider_icon(&p.id)));
        }
        if !switch.is_empty() && !running {
            items.push(MenuItem::sub("Continue with Another Agent", switch));
        }
        items.push(MenuItem::sep());
        items.push(self.pick("Show All Changes", Pick::AllChanges(id.into())));
        if task.isolation == Isolation::Worktree && task.branch.is_some() {
            let current = app.branch.clone().unwrap_or_else(|| "the current branch".into());
            items.push(self.pick("Apply Changes to Project (uncommitted)", Pick::Apply(id.into())));
            items.push(self.pick(format!("Merge into {current}…"), Pick::Integrate(id.into(), false)).icon(icons::BRANCH));
            items.push(self.pick("Push and Create Pull Request…", Pick::Integrate(id.into(), true)));
        }
        items.push(MenuItem::sep());
        if task.status == AgentStatus::Archived {
            items.push(self.pick("Unarchive", Pick::Archive(id.into(), false)));
        } else if !running {
            items.push(self.pick("Archive", Pick::Archive(id.into(), true)));
        }
        items.push(self.pick("Delete Task", Pick::DeleteTask(id.into())).icon(icons::DELETE));
        app.open_menu(items, x, y);
    }

    pub(super) fn card_act(&mut self, app: &mut App, id: &str, act: Act) {
        let Some(hub) = self.hub(app) else { return };
        match act {
            Act::Stop => hub.cancel(id),
            Act::Archive(a) => {
                hub.archive(id, a);
                if a && let Some(i) = app.docs.iter().position(|d| d.page.as_deref() == Some(&format!("agent:{id}"))) {
                    app.close_tab(i);
                }
            }
            Act::Fork => {
                let key = self.next_key;
                self.next_key += 1;
                self.forking = Some(key);
                hub.fork(key, id);
                app.flash("Forking the task…");
            }
            Act::Changes => {
                hub.all_changes(id, self.all_chan.0.clone());
                app.flash("Collecting the task's changes…");
            }
            Act::Merge | Act::Pr => self.confirm_integrate(app, id, act == Act::Pr),
        }
    }

    pub(super) fn confirm_integrate(&mut self, app: &mut App, id: &str, pr: bool) {
        let Some(hub) = self.hub(app) else { return };
        let Some(task) = hub.store.lock().task(id).map(|v| v.task.clone()) else { return };
        let branch = task.branch.clone().unwrap_or_default();
        let current = app.branch.clone().unwrap_or_else(|| "the current branch".into());
        let (title, text, ok) = if pr {
            (
                "Create Pull Request",
                format!(
                    "Commit what the agent left uncommitted on {branch}, push {branch}\nto the remote and open a pull request for it?\n\nUses the GitHub CLI (gh) when signed in, else opens the host's page."
                ),
                "Push and Create",
            )
        } else {
            (
                "Merge Agent Task",
                format!(
                    "Commit what the agent left uncommitted on {branch} and merge\n{branch} into {current} (a merge commit)?\n\nOn conflicts nothing is changed."
                ),
                "Merge",
            )
        };
        let id = id.to_string();
        app.open_dialog(Box::new(crate::win::dialogs::ConfirmDialog::new(title, &text, ok, move |app| {
            hub.integrate(&id, pr);
            app.flash(if pr { "Pushing the task's branch…" } else { "Merging…" });
        })));
    }

    // ------------------------------------------------------------ Swarm Board

    pub(super) fn paint_swarm(&mut self, app: &mut App, body: R) {
        let t = app.theme;
        let Some(hub) = self.hub(app) else {
            app.ui_empty(body, "Open a project to use agents", &[]);
            return;
        };
        hub.mgr.start_swarms();
        let runs = hub.mgr.swarms();
        // Left: the teams and the machines.
        let lw = (body.w * 0.28).clamp(220.0, 320.0);
        let left = R::new(body.x, body.y, lw, body.h);
        app.gfx.fill(R::new(left.r(), body.y, 1.0, body.h), t.border);
        let mut y = body.y + 12.0;
        app.gfx.text("Swarms", R::new(left.x + 16.0, y, lw - 32.0, 24.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        y += 28.0;
        if self.swarm_sel.as_ref().is_none_or(|s| !runs.iter().any(|r| &r.id == s)) {
            self.swarm_sel = runs.first().map(|r| r.id.clone());
        }
        if runs.is_empty() {
            app.gfx.text("No swarms yet. Start one with", R::new(left.x + 16.0, y, lw - 24.0, 20.0), Font::Ui12, t.fg_muted, Align::Left);
            y += 20.0;
            app.gfx.text("+ › Send as Swarm… on a new task.", R::new(left.x + 16.0, y, lw - 24.0, 20.0), Font::Ui12, t.fg_muted, Align::Left);
            y += 28.0;
        }
        for run in &runs {
            if y > body.b() - 180.0 {
                break;
            }
            let row = R::new(left.x + 8.0, y, lw - 16.0, 40.0);
            let h = self.target(Target::SwarmPick(run.id.clone()));
            app.ui_row_bg(row, self.swarm_sel.as_deref() == Some(run.id.as_str()), true, h);
            let state = format!("{:?}", run.state);
            let color = match state.as_str() {
                "Running" => t.accent,
                "Stopped" => t.warning,
                _ => t.success,
            };
            app.gfx.ellipse(row.x + 12.0, row.y + 13.0, 4.0, color);
            app.gfx.text(&run.title, R::new(row.x + 24.0, row.y + 2.0, row.w - 30.0, 20.0), Font::Ui13, t.fg_strong, Align::Left);
            let workers = run.members.iter().filter(|m| !m.removed && m.name != "coordinator").count();
            app.gfx.text(&format!("{state} · {workers} members · {}", ago(run.created_ms)), R::new(row.x + 24.0, row.y + 20.0, row.w - 30.0, 18.0), Font::Ui12, t.fg_muted, Align::Left);
            app.push_hit(row, h);
            y += 44.0;
        }
        // Machines.
        let mut my = (y + 12.0).max(body.b() - 168.0);
        app.gfx.fill(R::new(left.x + 12.0, my - 8.0, lw - 24.0, 1.0), t.border);
        app.gfx.text("Machines", R::new(left.x + 16.0, my, lw - 32.0, 22.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        my += 24.0;
        let machines = hub.mgr.swarm_machines();
        for m in machines.iter().take(5) {
            let h = self.target(Target::Machine(m.id.clone(), !m.enabled));
            let label = if m.id == ide_core::settings::SWARM_LOCAL_MACHINE { "This computer".to_string() } else { m.label.clone() };
            app.ui_checkbox(left.x + 16.0, my, &label, m.enabled, h);
            let info = format!("{}/{}", m.working, m.parallel);
            let iw = app.gfx.measure(&info, Font::Ui12);
            let minus = self.target(Target::MachineParallel(m.id.clone(), -1));
            let plus = self.target(Target::MachineParallel(m.id.clone(), 1));
            let rx = left.r() - 16.0;
            app.gfx.text("+", R::new(rx - 14.0, my, 14.0, 24.0), Font::Ui13, t.link, Align::Center);
            app.push_hit(R::new(rx - 16.0, my, 16.0, 24.0), plus);
            app.gfx.text(&info, R::new(rx - 20.0 - iw, my, iw + 2.0, 24.0), Font::Ui12, t.fg_muted, Align::Left);
            app.gfx.text("−", R::new(rx - 38.0 - iw, my, 14.0, 24.0), Font::Ui13, t.link, Align::Center);
            app.push_hit(R::new(rx - 40.0 - iw, my, 16.0, 24.0), minus);
            my += 24.0;
        }
        if machines.len() <= 1 {
            let h = self.target(Target::OpenSsh);
            self.link(app, left.x + 16.0, my + 2.0, "Add an SSH machine…", h);
        }
        // Right: the selected swarm.
        let right = R::new(left.r() + 1.0, body.y, body.r() - left.r() - 1.0, body.h);
        let Some(id) = self.swarm_sel.clone() else {
            app.ui_empty(right, "Select a swarm", &[]);
            return;
        };
        let board = match hub.mgr.swarm(&id) {
            Ok(b) => b,
            Err(e) => {
                app.ui_empty(right, &e.to_string(), &[]);
                return;
            }
        };
        let x = right.x + 20.0;
        let w = right.w - 40.0;
        let mut y = right.y + 12.0;
        app.gfx.text(&board.swarm.title, R::new(x, y, w - 200.0, 28.0), Font::Ui15, t.fg_strong, Align::Left);
        let state = format!("{:?}", board.swarm.state);
        if state != "Done" {
            let stop = state == "Running";
            let label = if stop { "Stop All" } else { "Resume" };
            let bw = app.button_w(label);
            let h = self.target(Target::BoardToggle(id.clone(), stop));
            app.ui_button(R::new(x + w - bw, y, bw, 28.0), label, false, true, h);
        }
        y += 36.0;
        // Members.
        let members: Vec<_> = board.swarm.members.iter().filter(|m| !m.removed).cloned().collect();
        for m in &members {
            if y > right.b() - 200.0 {
                break;
            }
            let row = R::new(x, y, w, 28.0);
            let snap = m.task.as_ref().and_then(|tid| hub.store.lock().task(tid).map(|v| v.task.clone()));
            let h = self.target(Target::Member(id.clone(), m.name.clone()));
            app.ui_row_bg(row, false, false, h);
            app.gfx.icon(provider_icon(&m.provider), t.dark, row.x + 6.0, row.y + 6.0, 16.0);
            app.gfx.text(&m.name, R::new(row.x + 28.0, row.y, 130.0, 28.0), Font::Ui13Bold, t.fg_strong, Align::Left);
            let (st, sc) = match &snap {
                Some(s) => (status_text(s.status).to_string(), match column(s.status) { Column::Attention => t.warning, Column::Working => t.accent, Column::Done => t.fg_muted }),
                None => ("Starting…".into(), t.fg_muted),
            };
            app.gfx.text(&st, R::new(row.x + 160.0, row.y, 150.0, 28.0), Font::Ui12, sc, Align::Left);
            let mut desc = m.owns.clone();
            if let Some(r) = snap.as_ref().and_then(|s| s.remote.as_ref()) {
                desc = format!("on {} · {desc}", r.label);
            }
            app.gfx.text(&desc, R::new(row.x + 310.0, row.y, row.w - 350.0, 28.0), Font::Ui12, t.fg_muted, Align::Left);
            let more = self.target(Target::Member(id.clone(), m.name.clone()));
            app.ui_icon_button(row.r() - 28.0, row.y + 2.0, icons::MORE_V, more, true);
            app.push_hit(row, h);
            y += 30.0;
        }
        // Posts.
        y += 8.0;
        app.gfx.text("Bulletin board", R::new(x, y, w, 22.0), Font::Ui13Bold, t.fg_strong, Align::Left);
        y += 26.0;
        let input_h = 64.0;
        let posts_r = R::new(x, y, w, (right.b() - input_h - 20.0 - y).max(40.0));
        app.gfx.fill_round(posts_r, 6.0, t.island);
        app.gfx.clip(posts_r);
        let line_h = 18.0;
        // Newest at the bottom; wrapped by hand to the card width.
        let width = posts_r.w - 24.0;
        let mut lines: Vec<(String, u32, Font)> = Vec::new();
        for p in &board.posts {
            let color = if p.author == "you" { t.accent } else if p.author == "osiris" { t.fg_muted } else { t.fg_strong };
            lines.push((format!("{}  ·  {}", p.author, ago(p.time_ms)), color, Font::Ui12));
            for l in p.text.lines() {
                let mut cur = String::new();
                for word in l.split(' ') {
                    let next = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
                    if !cur.is_empty() && app.gfx.measure(&next, Font::Ui13) > width {
                        lines.push((std::mem::take(&mut cur), t.fg, Font::Ui13));
                        cur = word.to_string();
                    } else {
                        cur = next;
                    }
                }
                lines.push((cur, t.fg, Font::Ui13));
            }
            lines.push((String::new(), t.fg, Font::Ui12));
        }
        let content = lines.len() as f32 * line_h + 16.0;
        let max = (content - posts_r.h).max(0.0);
        if self.swarm_follow {
            self.swarm_scroll = max;
        }
        self.swarm_scroll = self.swarm_scroll.clamp(0.0, max);
        let mut ly = posts_r.y + 8.0 - self.swarm_scroll;
        if lines.is_empty() {
            app.gfx.text("No posts yet", R::new(posts_r.x + 12.0, ly, width, line_h), Font::Ui12, t.fg_muted, Align::Left);
        }
        for (text, color, font) in &lines {
            if ly + line_h >= posts_r.y && ly <= posts_r.b() {
                app.gfx.text(text, R::new(posts_r.x + 12.0, ly, width, line_h), *font, *color, Align::Left);
            }
            ly += line_h;
        }
        app.gfx.unclip();
        let ph = self.target(Target::SwarmPosts);
        app.push_hit(posts_r, ph);
        app.ui_vscroll(posts_r, content, self.swarm_scroll, None);
        // Composer.
        let box_r = R::new(x, posts_r.b() + 10.0, w, input_h);
        let focused = self.field.as_deref() == Some(SWARM) && app.focus == crate::win::app::Focus::Panel(crate::win::tools::Tool::Agents);
        app.gfx.fill_round(box_r, 8.0, t.island);
        app.gfx.stroke_round(box_r, 8.0, if focused { t.accent } else { t.border_popup }, if focused { 2.0 } else { 1.0 });
        let input_r = R::new(box_r.x + 2.0, box_r.y + 2.0, box_r.w - 48.0, box_r.h - 4.0);
        self.swarm_input_r = input_r;
        let mut f = std::mem::take(&mut self.swarm_input);
        super::paint_field(app, &mut f, input_r, focused);
        let can = !f.text.trim().is_empty();
        self.swarm_input = f;
        let h = self.target(Target::SwarmInput);
        app.push_hit(input_r, h);
        let send = self.target(Target::SwarmSend);
        self.send_button(app, R::new(box_r.r() - 38.0, box_r.b() - 36.0, 28.0, 28.0), can, false, send);
    }

    pub(super) fn swarm_post(&mut self, app: &mut App) {
        let Some(id) = self.swarm_sel.clone() else { return };
        let Some(hub) = self.hub(app) else { return };
        let text = self.swarm_input.text.trim().to_string();
        if text.is_empty() {
            return;
        }
        match hub.mgr.swarm_user_post(&id, &text) {
            Ok(_) => {
                self.swarm_input.take();
                self.swarm_follow = true;
            }
            Err(e) => app.flash(e.to_string()),
        }
    }

    pub(super) fn member_menu(&mut self, app: &mut App, swarm: &str, name: &str, x: f32, y: f32) {
        let Some(hub) = self.hub(app) else { return };
        let Ok(board) = hub.mgr.swarm(swarm) else { return };
        let Some(m) = board.swarm.members.iter().find(|m| m.name == name).cloned() else { return };
        let mut items = Vec::new();
        if let Some(t) = &m.task {
            items.push(self.pick("Open Conversation", Pick::OpenTask(t.clone())));
        }
        if m.name != "coordinator" {
            let mut moves = vec![self.pick("This computer", Pick::MoveMember(swarm.into(), name.into(), None))];
            for mc in hub.mgr.swarm_machines().into_iter().filter(|mc| mc.id != ide_core::settings::SWARM_LOCAL_MACHINE && mc.enabled) {
                moves.push(self.pick(mc.label.clone(), Pick::MoveMember(swarm.into(), name.into(), Some(mc.id.clone()))));
            }
            items.push(MenuItem::sub("Move to Machine", moves));
            items.push(MenuItem::sep());
            items.push(self.pick(format!("Remove {name} from the Swarm"), Pick::RemoveMember(swarm.into(), name.into())).icon(icons::DELETE));
        }
        if !items.is_empty() {
            app.open_menu(items, x, y);
        }
    }

    pub(super) fn machine_setting(&mut self, app: &mut App, id: &str, enabled: Option<bool>, delta: i32) {
        let root = app.project.clone();
        let store = ide_workspace::settings::SettingsStore::load(&crate::win::settings::form::config_dir(), root.as_deref());
        let mut swarm = store.effective().agents.swarm;
        let mut m = swarm.machine(id);
        if let Some(e) = enabled {
            m.enabled = e;
        }
        m.parallel = (m.parallel as i32 + delta).clamp(1, 32) as u32;
        swarm.machines.insert(id.to_string(), m);
        let value = serde_json::to_value(&swarm.machines).unwrap_or_default();
        if let Err(e) = store.set(ide_workspace::settings::SettingsScope::Global, "agents.swarm.machines", value) {
            app.flash(e.to_string());
        }
    }

    // ------------------------------------------------------------ Automations

    pub(super) fn paint_autos(&mut self, app: &mut App, body: R) {
        let t = app.theme;
        let Some(hub) = self.hub(app) else {
            app.ui_empty(body, "Open a project to use automations", &[]);
            return;
        };
        let x = body.x + 20.0;
        let w = body.w - 40.0;
        let hy = body.y + 12.0;
        app.gfx.text("Automations", R::new(x, hy, 200.0, 28.0), Font::Ui15, t.fg_strong, Align::Left);
        app.gfx.text(
            "Agent tasks on a schedule. They run while this project is open in Osiris.",
            R::new(x + 130.0, hy, w - 380.0, 28.0),
            Font::Ui12,
            t.fg_muted,
            Align::Left,
        );
        let mut bx = x + w;
        for (label, tg, primary) in [("Import…", Target::AutoImport, false), ("New Automation", Target::AutoNew, true)] {
            let bw = app.button_w(label);
            bx -= bw;
            let h = self.target(tg);
            app.ui_button(R::new(bx, hy, bw, 28.0), label, primary, true, h);
            bx -= 8.0;
        }
        let top = hy + 44.0;
        app.gfx.fill(R::new(body.x, top - 6.0, body.w, 1.0), t.border);
        let list = hub.autos.snapshot();
        let area = R::new(body.x, top, body.w, body.b() - top);
        if list.is_empty() {
            let h = self.target(Target::AutoNew);
            app.ui_empty(area, "No automations yet. Example: every weekday at 8:30, review yesterday's commits.", &[("New Automation", h)]);
            return;
        }
        let row_h = 64.0;
        let content = list.len() as f32 * (row_h + 8.0) + 8.0;
        self.auto_scroll = self.auto_scroll.clamp(0.0, (content - area.h).max(0.0));
        app.gfx.clip(area);
        let mut y = area.y + 4.0 - self.auto_scroll;
        let names: std::collections::HashMap<String, String> =
            hub.store.lock().providers.iter().map(|p| (p.id.clone(), p.name.clone())).collect();
        for a in &list {
            if y + row_h >= area.y && y <= area.b() {
                let r = R::new(x, y, w, row_h);
                let edit = self.target(Target::AutoEdit(a.id.clone()));
                app.gfx.fill_round(r, 8.0, if app.hover_is(edit) { t.tree_hover } else { t.island });
                app.gfx.stroke_round(r, 8.0, t.border, 1.0);
                app.push_hit(r, edit);
                let tg = self.target(Target::AutoToggle(a.id.clone(), !a.enabled));
                app.ui_checkbox(r.x + 12.0, r.y + 8.0, "", a.enabled, tg);
                app.gfx.icon(provider_icon(&a.provider), t.dark, r.x + 40.0, r.y + 12.0, 16.0);
                app.gfx.text(&a.name, R::new(r.x + 62.0, r.y + 6.0, r.w * 0.45, 26.0), Font::Ui13Bold, if a.enabled { t.fg_strong } else { t.fg_muted }, Align::Left);
                let next = match (a.enabled, a.next_run_ms) {
                    (true, Some(n)) => format!("next {}", format_local(n)),
                    (true, None) if a.trigger == AutomationTrigger::Manual => "run by hand".into(),
                    (true, None) => "no more runs".into(),
                    (false, _) => "paused".into(),
                };
                let agent = names.get(&a.provider).cloned().unwrap_or(a.provider.clone());
                let iso = if automations::isolation_of(a) == Isolation::Worktree { "worktree" } else { "local" };
                let meta = format!("{} · {next} · {agent} · {iso} · {} runs", a.trigger.summary(), a.run_count);
                app.gfx.text(&meta, R::new(r.x + 62.0, r.y + 30.0, r.w - 330.0, 20.0), Font::Ui12, t.fg_muted, Align::Left);
                let mut lx = r.r() - 12.0;
                let mut acts = vec![("Delete", Target::AutoDelete(a.id.clone())), ("Export", Target::AutoExport(a.id.clone())), ("Run Now", Target::AutoRun(a.id.clone()))];
                if a.last_task_id.as_ref().is_some_and(|id| hub.store.lock().task(id).is_some()) {
                    acts.push(("Last Run", Target::AutoLast(a.id.clone())));
                }
                for (label, tg) in acts {
                    let lw = app.gfx.measure(label, Font::Ui12);
                    lx -= lw;
                    let h = self.target(tg);
                    self.link(app, lx, r.y + 22.0, label, h);
                    lx -= 16.0;
                }
            }
            y += row_h + 8.0;
        }
        app.gfx.unclip();
        app.ui_vscroll(area, content, self.auto_scroll, None);
    }

    pub(super) fn edit_automation(&mut self, app: &mut App, id: Option<String>) {
        let Some(hub) = self.hub(app) else { return };
        let Some(root) = app.project.clone() else { return };
        let mut a = id.and_then(|id| hub.autos.get(&id)).unwrap_or_else(|| {
            let mut a = automations::blank(&root, &self.provider);
            a.prompt.text = self.home.text.trim().to_string();
            a
        });
        if a.provider.is_empty() {
            a.provider = self.provider.clone();
        }
        app.open_dialog(Box::new(AutomationDialog::new(hub, root, a)));
    }

    pub(super) fn export_automation(&mut self, app: &mut App, id: &str) {
        let Some(hub) = self.hub(app) else { return };
        let Some(a) = hub.autos.get(id) else { return };
        let Some(root) = app.project.clone() else { return };
        match ide_agent::export_markdown(&a) {
            Ok(md) => {
                let dir = root.join(".osiris").join("automations");
                let path = dir.join(format!("{}.automation.md", a.id));
                match std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, md)) {
                    Ok(()) => {
                        app.open_file(&path);
                        app.flash(format!("Exported to {}", path.display()));
                    }
                    Err(e) => app.flash(e.to_string()),
                }
            }
            Err(e) => app.flash(e.to_string()),
        }
    }

    pub(super) fn import_automation(&mut self, app: &mut App) {
        let Some(hub) = self.hub(app) else { return };
        let Some(root) = app.project.clone() else { return };
        let Some(path) = crate::win::sys::pick(app.hwnd, false) else { return };
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => return app.flash(e.to_string()),
        };
        match ide_agent::parse_markdown(&text) {
            Ok(p) => {
                let mut a = automations::blank(&root, &self.provider);
                a.name = p.name;
                a.prompt.text = p.prompt;
                a.trigger = p.trigger;
                a.allow_agent_schedule = p.allow_agent_schedule;
                a.disable_after_ms = p.disable_after_ms;
                a.max_runs = p.max_runs;
                match hub.autos.upsert(a) {
                    Ok(a) => {
                        hub.automations_changed();
                        app.flash(format!("Imported \"{}\"", a.name));
                    }
                    Err(e) => app.flash(e),
                }
            }
            Err(e) => app.flash(e.to_string()),
        }
    }
}

// ---------------------------------------------------------------- the automation dialog

const KINDS: [&str; 8] =
    ["Every N minutes", "Hourly", "Daily", "Weekdays (Mon–Fri)", "Weekly on…", "Cron expression", "Once at…", "Manual only"];
const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

const OK: u32 = 1;
const CANCEL: u32 = 2;
const F_NAME: u32 = 3;
const F_PROMPT: u32 = 4;
const F_VALUE: u32 = 5;
const F_TZ: u32 = 6;
const KIND: u32 = 7;
const AGENT: u32 = 8;
const WORKSPACE: u32 = 9;
const CONTINUITY: u32 = 10;
const PERMS: u32 = 11;
const ENABLED: u32 = 12;
const DAY: u32 = 20;
const MENU: u32 = 100;

pub struct AutomationDialog {
    hub: Arc<Hub>,
    root: std::path::PathBuf,
    a: AgentAutomation,
    name: TextField,
    prompt: TextField,
    /// Minutes, a time, a cron expression or a date, by `kind`.
    value: TextField,
    tz: TextField,
    kind: usize,
    days: [bool; 7],
    focus: u32,
    rects: [R; 4],
    menu: Vec<(u32, String)>,
    error: Option<String>,
    done: bool,
}

impl AutomationDialog {
    pub fn new(hub: Arc<Hub>, root: std::path::PathBuf, a: AgentAutomation) -> Self {
        let mut days = [false; 7];
        let (kind, value, tz) = match &a.trigger {
            AutomationTrigger::Cron { expression, time_zone } => {
                // "*/N * * * *" shows as Every N minutes.
                let every = expression.strip_prefix("*/").and_then(|r| r.strip_suffix(" * * * *")).filter(|n| n.parse::<u32>().is_ok());
                match every {
                    Some(n) => (0, n.to_string(), time_zone.clone()),
                    None => (5, expression.clone(), time_zone.clone()),
                }
            }
            AutomationTrigger::Hourly { minute, time_zone } => (1, format!("{minute}"), time_zone.clone()),
            AutomationTrigger::Daily { hour, minute, time_zone } => (2, format!("{hour:02}:{minute:02}"), time_zone.clone()),
            AutomationTrigger::Weekdays { hour, minute, time_zone } => (3, format!("{hour:02}:{minute:02}"), time_zone.clone()),
            AutomationTrigger::Weekly { days: d, hour, minute, time_zone } => {
                for x in d {
                    days[(*x % 7) as usize] = true;
                }
                (4, format!("{hour:02}:{minute:02}"), time_zone.clone())
            }
            AutomationTrigger::OneShot { run_at_ms } => {
                let s = format_local(*run_at_ms);
                (6, format!("{s}"), "local".into())
            }
            AutomationTrigger::Manual => (7, String::new(), "local".into()),
        };
        let value = if kind == 6 {
            // dd/mm HH:MM → dd/mm/yyyy HH:MM
            match &a.trigger {
                AutomationTrigger::OneShot { run_at_ms } => jiff::Timestamp::from_millisecond(*run_at_ms as i64)
                    .map(|ts| {
                        let z = ts.to_zoned(jiff::tz::TimeZone::system());
                        format!("{:02}/{:02}/{} {:02}:{:02}", z.day(), z.month(), z.year(), z.hour(), z.minute())
                    })
                    .unwrap_or(value),
                _ => value,
            }
        } else {
            value
        };
        if !days.iter().any(|d| *d) {
            days[1] = true;
        }
        Self {
            name: TextField::new(a.name.clone()).placeholder("Morning review"),
            prompt: TextField::new(a.prompt.text.clone()).multiline().placeholder("What should the agent do on each run?"),
            value: TextField::new(value),
            tz: TextField::new(tz),
            hub,
            root,
            a,
            kind,
            days,
            focus: F_NAME,
            rects: [R::default(); 4],
            menu: Vec::new(),
            error: None,
            done: false,
        }
    }

    fn field(&mut self, id: u32) -> Option<&mut TextField> {
        match id {
            F_NAME => Some(&mut self.name),
            F_PROMPT => Some(&mut self.prompt),
            F_VALUE => Some(&mut self.value),
            F_TZ => Some(&mut self.tz),
            _ => None,
        }
    }

    fn trigger(&self) -> Result<AutomationTrigger, String> {
        trigger_of(self.kind, &self.value.text, &self.tz.text, &self.days)
    }

    fn save(&mut self, _app: &mut App) {
        let trigger = match self.trigger() {
            Ok(t) => t,
            Err(e) => return self.error = Some(e),
        };
        let mut a = self.a.clone();
        a.name = self.name.text.clone();
        a.prompt.text = self.prompt.text.trim().to_string();
        a.trigger = trigger;
        match self.hub.autos.upsert(a) {
            Ok(_) => {
                self.hub.automations_changed();
                self.done = true;
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn value_hint(&self) -> (&'static str, &'static str) {
        match self.kind {
            0 => ("Every", "minutes"),
            1 => ("At minute", "of every hour"),
            2..=4 => ("At", "HH:MM"),
            5 => ("Cron", "min hour day month weekday"),
            6 => ("At", "dd/mm/yyyy HH:MM"),
            _ => ("", ""),
        }
    }

    fn open_menu(&mut self, app: &mut App, which: u32, r: R) {
        self.menu.clear();
        let mut items = Vec::new();
        let add = |me: &mut Self, label: String, checked: bool, value: String| {
            me.menu.push((which, value));
            MenuItem::new(label, Action::Dialog(MENU + me.menu.len() as u32 - 1)).checked(checked)
        };
        match which {
            KIND => {
                for (i, k) in KINDS.iter().enumerate() {
                    items.push(add(self, k.to_string(), i == self.kind, i.to_string()));
                }
            }
            AGENT => {
                let providers = self.hub.store.lock().providers.clone();
                for p in providers.into_iter().filter(|p| p.installed) {
                    let checked = p.id == self.a.provider;
                    items.push(add(self, p.name.clone(), checked, p.id.clone()).icon(provider_icon(&p.id)));
                }
            }
            WORKSPACE => {
                let cur = automations::isolation_of(&self.a);
                items.push(add(self, "Project checkout (edits your files)".into(), cur == Isolation::Local, "local".into()));
                items.push(add(self, "New worktree each run (away from your changes)".into(), cur == Isolation::Worktree, "worktree".into()));
            }
            CONTINUITY => {
                let cur = self.a.continuity;
                items.push(add(self, "A new task each run".into(), cur == AutomationContinuity::NewTask, "new".into()));
                items.push(add(self, "Continue the last run's conversation".into(), cur == AutomationContinuity::SameTask, "same".into()));
            }
            PERMS => {
                use AutomationPermissionMode::*;
                let cur = self.a.permissions;
                for (label, m, v) in [
                    ("Ask before edits and commands", Default, "ask"),
                    ("Accept file edits, ask before commands", Assisted, "assisted"),
                    ("Allow all (within Settings › Agents rules)", AllowAll, "all"),
                ] {
                    items.push(add(self, label.into(), cur == m, v.into()));
                }
            }
            _ => {}
        }
        app.open_menu_below(items, r);
    }
}

/// The trigger the dialog's schedule fields describe.
fn trigger_of(kind: usize, value: &str, tz: &str, days: &[bool; 7]) -> Result<AutomationTrigger, String> {
    let tz = if tz.trim().is_empty() { "local".to_string() } else { tz.trim().to_string() };
    let v = value.trim();
    let hm = || automations::parse_hm(v).ok_or_else(|| "Enter a time as HH:MM, e.g. 08:30".to_string());
    Ok(match kind {
        0 => {
            let n: u64 = v.parse().map_err(|_| "Enter the number of minutes, e.g. 30".to_string())?;
            if !(1..=720).contains(&n) {
                return Err("Minutes must be between 1 and 720 (use Daily for longer)".into());
            }
            match automations::every_minutes(n) {
                AutomationTrigger::Cron { expression, .. } => AutomationTrigger::Cron { expression, time_zone: tz },
                AutomationTrigger::Hourly { minute, .. } => AutomationTrigger::Hourly { minute, time_zone: tz },
                other => other,
            }
        }
        1 => {
            let m: u8 = v.trim_start_matches(':').parse().map_err(|_| "Enter the minute of the hour (0–59)".to_string())?;
            AutomationTrigger::Hourly { minute: m.min(59), time_zone: tz }
        }
        2 => {
            let (hour, minute) = hm()?;
            AutomationTrigger::Daily { hour, minute, time_zone: tz }
        }
        3 => {
            let (hour, minute) = hm()?;
            AutomationTrigger::Weekdays { hour, minute, time_zone: tz }
        }
        4 => {
            let (hour, minute) = hm()?;
            let days: Vec<u8> = (0..7u8).filter(|d| days[*d as usize]).collect();
            AutomationTrigger::Weekly { days, hour, minute, time_zone: tz }
        }
        5 => AutomationTrigger::Cron { expression: v.to_string(), time_zone: tz },
        6 => AutomationTrigger::OneShot {
            run_at_ms: automations::parse_local_datetime(v)
                .ok_or_else(|| "Enter a date and time as dd/mm/yyyy HH:MM".to_string())?,
        },
        _ => AutomationTrigger::Manual,
    })
}
fn perms_label(
p: AutomationPermissionMode) -> &'static str {
    match p {
        AutomationPermissionMode::Default => "Ask before edits and commands",
        AutomationPermissionMode::Assisted => "Accept edits, ask before commands",
        AutomationPermissionMode::AllowAll => "Allow all",
    }
}

impl Dialog for AutomationDialog {
    fn title(&self) -> String {
        if self.a.id.is_empty() { "New Automation".into() } else { "Edit Automation".into() }
    }
    fn size(&self) -> (f32, f32) {
        (620.0, 600.0)
    }
    fn paint(&mut self, app: &mut App, body: R) {
        let t = app.theme;
        let lx = body.x + 20.0;
        let fx = body.x + 150.0;
        let fw = body.w - 170.0;
        let mut y = body.y + 6.0;
        let label = |app: &mut App, y: f32, s: &str| {
            app.gfx.text(s, R::new(lx, y, 130.0, 30.0), Font::Ui13, t.fg, Align::Left);
        };
        label(app, y, "Name:");
        self.rects[0] = R::new(fx, y, fw, 30.0);
        let f = self.focus == F_NAME;
        app.ui_field(&mut self.name, self.rects[0], f, Hit::Dialog(F_NAME));
        y += 40.0;
        label(app, y, "Task:");
        self.rects[1] = R::new(fx, y, fw, 96.0);
        let f = self.focus == F_PROMPT;
        app.ui_field(&mut self.prompt, self.rects[1], f, Hit::Dialog(F_PROMPT));
        y += 106.0;
        label(app, y, "Schedule:");
        app.ui_combo(R::new(fx, y, 220.0, 30.0), KINDS[self.kind], Hit::Dialog(KIND));
        let (before, after) = self.value_hint();
        if self.kind < 7 {
            let bw = app.gfx.measure(before, Font::Ui13);
            app.gfx.text(before, R::new(fx + 232.0, y, bw + 4.0, 30.0), Font::Ui13, t.fg, Align::Left);
            let vw = if self.kind >= 5 { fw - 232.0 - bw - 12.0 } else { 80.0 };
            self.rects[2] = R::new(fx + 240.0 + bw, y, vw, 30.0);
            let f = self.focus == F_VALUE;
            app.ui_field(&mut self.value, self.rects[2], f, Hit::Dialog(F_VALUE));
            if self.kind < 5 {
                app.gfx.text(after, R::new(self.rects[2].r() + 8.0, y, 160.0, 30.0), Font::Ui12, t.fg_muted, Align::Left);
            }
        }
        y += 40.0;
        if self.kind == 4 {
            let mut dx = fx;
            for (i, d) in DAYS.iter().enumerate() {
                dx += app.ui_checkbox(dx, y, d, self.days[i], Hit::Dialog(DAY + i as u32)) + 6.0;
            }
            y += 32.0;
        }
        if self.kind < 6 {
            label(app, y, "Time zone:");
            self.rects[3] = R::new(fx, y, 220.0, 30.0);
            let f = self.focus == F_TZ;
            app.ui_field(&mut self.tz, self.rects[3], f, Hit::Dialog(F_TZ));
            app.gfx.text("local, or e.g. Asia/Ho_Chi_Minh", R::new(fx + 230.0, y, fw - 230.0, 30.0), Font::Ui12, t.fg_muted, Align::Left);
            y += 40.0;
        }
        // The next runs, so a wrong cron shows at once.
        let preview = match self.trigger() {
            Ok(tr) => match ide_agent::preview_trigger_runs(&tr, automations::now_ms(), 3) {
                Ok(v) if v.is_empty() => ("Runs only when you press Run Now".to_string(), t.fg_muted),
                Ok(v) => (format!("Next: {}", v.iter().map(|ms| format_local(*ms)).collect::<Vec<_>>().join("   ")), t.fg_muted),
                Err(e) => (e.to_string(), t.danger),
            },
            Err(e) => (e, t.danger),
        };
        app.gfx.text(&preview.0, R::new(fx, y - 6.0, fw, 22.0), Font::Ui12, preview.1, Align::Left);
        y += 24.0;
        let providers = self.hub.store.lock().providers.clone();
        let agent = providers.iter().find(|p| p.id == self.a.provider).map(|p| p.name.clone()).unwrap_or(self.a.provider.clone());
        label(app, y, "Agent:");
        app.ui_combo(R::new(fx, y, 260.0, 30.0), &agent, Hit::Dialog(AGENT));
        y += 40.0;
        label(app, y, "Works in:");
        let ws = if automations::isolation_of(&self.a) == Isolation::Worktree { "New worktree each run" } else { "Project checkout" };
        app.ui_combo(R::new(fx, y, 260.0, 30.0), ws, Hit::Dialog(WORKSPACE));
        y += 40.0;
        label(app, y, "Each run:");
        let cont = if self.a.continuity == AutomationContinuity::SameTask { "Continues the last conversation" } else { "Starts a new task" };
        app.ui_combo(R::new(fx, y, 260.0, 30.0), cont, Hit::Dialog(CONTINUITY));
        y += 40.0;
        label(app, y, "Approvals:");
        app.ui_combo(R::new(fx, y, 300.0, 30.0), perms_label(self.a.permissions), Hit::Dialog(PERMS));
        y += 40.0;
        app.ui_checkbox(fx, y, "Enabled", self.a.enabled, Hit::Dialog(ENABLED));
        if let Some(e) = &self.error {
            app.gfx.text(e, R::new(lx, body.b() - 44.0, body.w - 260.0, 28.0), Font::Ui12, t.danger, Align::Left);
        }
        crate::win::dialogs::ok_cancel(app, body, "Save", true);
    }
    fn click(&mut self, app: &mut App, id: u32, x: f32, y: f32, clicks: u32) {
        let shift = crate::win::input::mods().shift;
        match id {
            OK => self.save(app),
            CANCEL => self.done = true,
            F_NAME | F_PROMPT | F_VALUE | F_TZ => {
                self.focus = id;
                let r = self.rects[(id - F_NAME) as usize];
                if let Some(f) = self.field(id) {
                    let mut f = std::mem::take(f);
                    f.click(app, r, x, y, shift, clicks);
                    *self.field(id).unwrap() = f;
                }
            }
            KIND | AGENT | WORKSPACE | CONTINUITY | PERMS => self.open_menu(app, id, R::new(x - 100.0, y - 15.0, 200.0, 30.0)),
            ENABLED => self.a.enabled = !self.a.enabled,
            d if (DAY..DAY + 7).contains(&d) => self.days[(d - DAY) as usize] ^= true,
            _ => {}
        }
        self.error = None;
    }
    fn action(&mut self, _app: &mut App, id: u32) {
        let Some((which, value)) = id.checked_sub(MENU).and_then(|i| self.menu.get(i as usize)).cloned() else { return };
        match which {
            KIND => {
                let k: usize = value.parse().unwrap_or(2);
                if k != self.kind {
                    self.kind = k;
                    self.value.set(match k {
                        0 => "30",
                        1 => "0",
                        2..=4 => "09:00",
                        5 => "0 9 * * MON-FRI",
                        6 => "",
                        _ => "",
                    });
                    if k == 6 {
                        let soon = automations::now_ms() + 3_600_000.0;
                        if let Ok(ts) = jiff::Timestamp::from_millisecond(soon as i64) {
                            let z = ts.to_zoned(jiff::tz::TimeZone::system());
                            self.value.set(format!("{:02}/{:02}/{} {:02}:00", z.day(), z.month(), z.year(), z.hour()));
                        }
                    }
                }
            }
            AGENT => self.a.provider = value,
            WORKSPACE => {
                let iso = if value == "worktree" { Isolation::Worktree } else { Isolation::Local };
                automations::set_isolation(&mut self.a, &self.root, iso);
            }
            CONTINUITY => {
                self.a.continuity = if value == "same" { AutomationContinuity::SameTask } else { AutomationContinuity::NewTask }
            }
            PERMS => {
                self.a.permissions = match value.as_str() {
                    "assisted" => AutomationPermissionMode::Assisted,
                    "all" => AutomationPermissionMode::AllowAll,
                    _ => AutomationPermissionMode::Default,
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, app: &mut App, vk: u16, m: &Mods) -> bool {
        let key = VIRTUAL_KEY(vk);
        if key == VK_TAB {
            let order = [F_NAME, F_PROMPT, F_VALUE, F_TZ];
            let i = order.iter().position(|f| *f == self.focus).unwrap_or(0);
            self.focus = order[(i + if m.shift { 3 } else { 1 }) % 4];
            return true;
        }
        if key == VK_RETURN && (self.focus != F_PROMPT || m.ctrl) {
            self.save(app);
            return true;
        }
        let hwnd = app.hwnd;
        let focus = self.focus;
        self.field(focus).is_some_and(|f| f.key(vk, m, hwnd))
    }
    fn char(&mut self, _app: &mut App, ch: char) -> bool {
        if ch == '\t' || (ch == '\r' && self.focus != F_PROMPT) {
            return true;
        }
        let focus = self.focus;
        let ch = if ch == '\r' { '\n' } else { ch };
        self.field(focus).is_some_and(|f| f.char(ch))
    }
    fn text_cursor(&self, id: u32) -> bool {
        matches!(id, F_NAME | F_PROMPT | F_VALUE | F_TZ)
    }
    fn done(&self) -> bool {
        self.done
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_columns_and_token_labels() {
        assert!(column(AgentStatus::NeedsInput) == Column::Attention);
        assert!(column(AgentStatus::Limited) == Column::Attention);
        assert!(column(AgentStatus::Running) == Column::Working);
        assert!(column(AgentStatus::Archived) == Column::Done);
        assert_eq!(tokens(950), "950");
        assert_eq!(tokens(12_300), "12.3k");
        assert_eq!(tokens(2_500_000), "2.5M");
    }

    #[test]
    fn schedule_fields_make_triggers() {
        let mut days = [false; 7];
        days[1] = true;
        days[3] = true;
        assert!(matches!(trigger_of(4, "8:30", "", &days), Ok(AutomationTrigger::Weekly { ref days, hour: 8, minute: 30, ref time_zone }) if *days == vec![1, 3] && time_zone == "local"));
        assert!(matches!(trigger_of(0, "15", "Asia/Ho_Chi_Minh", &days), Ok(AutomationTrigger::Cron { ref expression, ref time_zone }) if expression == "*/15 * * * *" && time_zone == "Asia/Ho_Chi_Minh"));
        assert!(matches!(trigger_of(0, "60", "local", &days), Ok(AutomationTrigger::Hourly { minute: 0, .. })));
        assert!(trigger_of(0, "0", "local", &days).is_err());
        assert!(trigger_of(2, "25:00", "local", &days).is_err());
        assert!(matches!(trigger_of(3, "07:05", "local", &days), Ok(AutomationTrigger::Weekdays { hour: 7, minute: 5, .. })));
        assert!(matches!(trigger_of(1, ":45", "local", &days), Ok(AutomationTrigger::Hourly { minute: 45, .. })));
        assert!(matches!(trigger_of(6, "01/02/2031 09:00", "local", &days), Ok(AutomationTrigger::OneShot { .. })));
        assert!(trigger_of(6, "tomorrow", "local", &days).is_err());
        assert!(matches!(trigger_of(7, "", "local", &days), Ok(AutomationTrigger::Manual)));
        // A cron expression is taken as written; the preview shows when it is wrong.
        let bad = trigger_of(5, "61 * * * *", "local", &days).unwrap();
        assert!(ide_agent::preview_trigger_runs(&bad, automations::now_ms(), 3).is_err());
        let good = trigger_of(5, "30 8 * * MON-FRI", "local", &days).unwrap();
        assert_eq!(ide_agent::preview_trigger_runs(&good, automations::now_ms(), 3).unwrap().len(), 3);
    }
}
