//! Runs of the client tools (`pg_dump`, `mysql`…) and of SQL script files: each has a tab in
//! Database Output with what it prints, and goes on after its dialog closed.

use super::dump::{elapsed, short};
use super::dumpdlg::{DumpDialog, Form};
use super::engine::{self, Inbox, engine};
use super::output::{Msg, Output};
use super::runscript::{Script, ScriptDialog};
use super::{dbicons as ic, explorer::Explorer, sqlbar};
use crate::icons::{self, Icon};
use crate::win::app::{App, Hit, Tool};
use crate::win::dialogs::ConfirmDialog;
use crate::win::gfx::{Align, Font, R};
use crate::win::menu::{Action, MenuItem};
use crate::win::sys;
use crate::win::ui::wrap_rows;
use ide_core::error::ErrorKind;
use ide_core::{CancellationToken, IdeResult};
use ide_db::tools::DbToolJob;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const T: Tool = Tool::DatabaseOutput;
/// The ids of this module among those of the Database Output panel.
pub const IDS: Range<u32> = 700..1000;
const TABS: u32 = IDS.start;
const CLOSE: u32 = 730;
pub const STOP: u32 = 760;
pub const RERUN: u32 = 761;
pub const OPTIONS: u32 = 762;
pub const COPY: u32 = 763;
pub const OPEN: u32 = 764;
pub const REVEAL: u32 = 765;
const LOG: u32 = 766;
const CLOSE_FINISHED: u32 = 767;
const CLOSE_OTHERS: u32 = 770;
/// At most this many tabs; the oldest finished one goes first.
const MAX_RUNS: usize = 20;
const MAX_LINES: usize = 5000;
const LINE_H: f32 = 18.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Look {
    Plain,
    Muted,
    Error,
}

pub struct Line {
    pub text: String,
    pub look: Look,
}

pub fn line(text: impl Into<String>, look: Look) -> Line {
    Line { text: text.into(), look }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Status {
    Running,
    Done,
    Failed,
    Stopped,
}

/// What a run does; kept to run it again.
#[derive(Clone)]
pub enum Work {
    Tool(Box<ToolWork>),
    Script(Script),
}

#[derive(Clone)]
pub struct ToolWork {
    pub executable: PathBuf,
    pub job: DbToolJob,
    pub extra: Vec<String>,
    /// As the user reads it, without the password.
    pub command: String,
    /// What a dump writes.
    pub output: Option<PathBuf>,
    /// Restores: the target the tree reads again.
    pub refresh: Option<String>,
    /// The dump drops databases: the IDE's connections to them must go first.
    pub disconnect: bool,
    pub form: Form,
}

#[derive(Clone)]
pub struct Request {
    pub target: String,
    /// `local: shop`, for the messages.
    pub label: String,
    pub program: String,
    pub from: String,
    pub to: String,
    pub work: Work,
}

pub enum Event {
    Lines(u32, Vec<Line>),
    /// Statements done, and how many there are.
    Progress(u32, usize, usize),
    /// A second went by.
    Tick,
    ToolEnded(u32, IdeResult<Option<i32>>),
    ScriptEnded(u32, super::runscript::Outcome),
}

pub struct Run {
    id: u32,
    pub status: Status,
    /// Why it failed.
    pub error: String,
    lines: Vec<Line>,
    /// The visual rows, wrapped at `width`: line, then the bytes of it.
    rows: Vec<(usize, usize, usize)>,
    wrapped: usize,
    width: f32,
    scroll: f32,
    follow: bool,
    /// Height of the painted text.
    view: f32,
    started: Instant,
    took: Option<Duration>,
    progress: Option<(usize, usize)>,
    /// Where a script failed first.
    failed_at: Option<(PathBuf, usize)>,
    cancel: CancellationToken,
    request: Request,
}

impl Run {
    fn push(&mut self, lines: Vec<Line>) {
        self.lines.extend(lines);
        if self.lines.len() > MAX_LINES + 500 {
            self.lines.drain(..self.lines.len() - MAX_LINES);
            (self.wrapped, self.width) = (0, 0.0);
        }
    }
    fn wrap(&mut self, a: &App, width: f32) {
        if width != self.width {
            (self.width, self.wrapped) = (width, 0);
            self.rows.clear();
        }
        for (i, l) in self.lines.iter().enumerate().skip(self.wrapped) {
            self.rows.extend(wrap_rows(&l.text, width, &|s| a.gfx.measure(s, Font::Code12)).into_iter().map(|(x, y)| (i, x, y)));
        }
        self.wrapped = self.lines.len();
    }
    fn route(&self) -> String {
        format!("{} → {}", short(&self.request.from), short(&self.request.to))
    }
    fn headline(&self) -> String {
        let took = elapsed(self.took.unwrap_or_else(|| self.started.elapsed()));
        let program = &self.request.program;
        match self.status {
            Status::Running => match self.progress {
                Some((n, all)) => format!("Running statement {} of {all}… {took}", (n + 1).min(all)),
                None => format!("Running {program}… {took}"),
            },
            Status::Done => format!("Finished in {took}"),
            Status::Stopped => format!("Stopped after {took}"),
            Status::Failed => format!("{} after {took}", self.error.lines().next().unwrap_or("Failed").trim_end_matches('.')),
        }
    }
    /// The file to show when it is done.
    fn result(&self) -> Option<&Path> {
        match &self.request.work {
            Work::Tool(w) if self.status == Status::Done => w.output.as_deref(),
            _ => None,
        }
    }
    /// What Open File opens: a plain dump, or the place a script failed.
    fn opens(&self) -> Option<(PathBuf, usize)> {
        if let Some(at) = &self.failed_at {
            return Some(at.clone());
        }
        let p = self.result()?;
        p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sql")).then(|| (p.to_owned(), 0))
    }
    /// The last lines the tool wrote about errors, else its last lines.
    fn tail(&self) -> String {
        let errors: Vec<&str> = self.lines.iter().filter(|l| l.look == Look::Error).map(|l| l.text.as_str()).collect();
        errors[errors.len().saturating_sub(3)..].join("\n")
    }
}

#[derive(Default)]
pub struct Runs {
    list: Vec<Run>,
    /// The run shown instead of the log or a result.
    pub selected: Option<usize>,
    next: u32,
}

impl Runs {
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
    pub fn running(&self) -> bool {
        self.list.iter().any(|r| r.status == Status::Running)
    }
    pub fn stop_all(&self) {
        self.list.iter().for_each(|r| r.cancel.cancel());
    }
    /// Clear All: what still runs stays.
    pub fn clear(&mut self) {
        self.list.retain(|r| r.status == Status::Running);
        self.selected = None;
    }
    fn get(&mut self, id: u32) -> Option<&mut Run> {
        self.list.iter_mut().find(|r| r.id == id)
    }
    fn close(&mut self, i: usize) {
        if i >= self.list.len() {
            return;
        }
        self.list.remove(i).cancel.cancel();
        self.selected = match self.selected {
            Some(s) if s == i => i.checked_sub(1).or((!self.list.is_empty()).then_some(0)),
            Some(s) if s > i => Some(s - 1),
            s => s,
        };
    }
    #[cfg(test)]
    pub fn last(&self) -> Option<&Run> {
        self.list.last()
    }
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.list.len()
    }
}

#[cfg(test)]
impl Run {
    pub fn text(&self) -> String {
        self.lines.iter().map(|l| format!("{}{}\n", if l.look == Look::Error { "! " } else { "" }, l.text)).collect()
    }
    pub fn header(&self) -> String {
        self.headline()
    }
}

/// Starts a run in a tab of its own and shows it.
pub fn start(a: &mut App, request: Request) {
    a.show_tool(T);
    a.panel::<Output, _>(T, |o, a| start_in(o, a, request));
}

fn start_in(o: &mut Output, a: &mut App, request: Request) {
    o.runs.next += 1;
    let (id, cancel) = (o.runs.next, CancellationToken::new());
    let mut run = Run {
        id,
        status: Status::Running,
        error: String::new(),
        lines: vec![],
        rows: vec![],
        wrapped: 0,
        width: 0.0,
        scroll: 0.0,
        follow: true,
        view: 0.0,
        started: Instant::now(),
        took: None,
        progress: None,
        failed_at: None,
        cancel: cancel.clone(),
        request: request.clone(),
    };
    if let Work::Tool(w) = &request.work {
        o.line(w.command.as_str(), false);
        run.push(vec![line(w.command.as_str(), Look::Muted)]);
    }
    if o.runs.list.len() >= MAX_RUNS
        && let Some(i) = o.runs.list.iter().position(|r| r.status != Status::Running)
    {
        o.runs.close(i);
    }
    o.runs.list.push(run);
    o.runs.selected = Some(o.runs.list.len() - 1);
    let eng = engine(a.notify());
    let db = eng.db(a.project.as_deref());
    // The clock of the header, while it runs.
    let ticking = cancel.child_token();
    let ticks = ticking.clone();
    eng.spawn(async move {
        loop {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(1)) => eng.post(Inbox::Output, Msg::Tool(Event::Tick)),
                _ = ticks.cancelled() => return,
            }
        }
    });
    match request.work {
        Work::Tool(w) => eng.run(Inbox::Output, async move {
            if w.disconnect {
                db.disconnect_source(ide_db::split_target(&request.target).0).await;
            }
            let print = |batch: Vec<ide_db::tools::ToolLine>| {
                let look = |l: &ide_db::tools::ToolLine| {
                    let low = l.text.to_lowercase();
                    if l.stderr && (low.contains("error") || low.contains("fatal")) { Look::Error } else { Look::Plain }
                };
                eng.post(Inbox::Output, Msg::Tool(Event::Lines(id, batch.iter().map(|l| line(l.text.as_str(), look(l))).collect())));
            };
            let r = db.run_tool_with(&request.target, &w.executable, &w.job, &w.extra, &cancel, print).await;
            ticking.cancel();
            Msg::Tool(Event::ToolEnded(id, r))
        }),
        Work::Script(s) => eng.run(Inbox::Output, async move {
            let r = super::runscript::run(eng, &db, id, &request.target, s, &cancel).await;
            ticking.cancel();
            Msg::Tool(Event::ScriptEnded(id, r))
        }),
    }
}

fn refresh(a: &mut App, target: &str) {
    sqlbar::forget_models(ide_db::split_target(target).0);
    a.panel::<Explorer, _>(Tool::Database, |e, a| e.refresh_target(a, target));
}

pub fn event(o: &mut Output, a: &mut App, e: Event) {
    match e {
        Event::Lines(id, lines) => {
            if let Some(r) = o.runs.get(id) {
                r.push(lines);
            }
        }
        Event::Progress(id, n, all) => {
            if let Some(r) = o.runs.get(id) {
                r.progress = Some((n, all));
            }
        }
        Event::Tick => {}
        Event::ToolEnded(id, result) => {
            let Some(r) = o.runs.get(id) else { return };
            r.took = Some(r.started.elapsed());
            let (took, program, label) = (elapsed(r.started.elapsed()), r.request.program.clone(), r.request.label.clone());
            let Work::Tool(work) = r.request.work.clone() else { return };
            match result {
                Ok(code) => {
                    let ok = code == Some(0);
                    let code = code.map_or("?".into(), |c| c.to_string());
                    r.status = if ok { Status::Done } else { Status::Failed };
                    r.error = if ok { String::new() } else { format!("Failed with exit code {code}") };
                    let text = format!("{program} finished with exit code {code} in {took}");
                    let (route, tail, file) = (r.route(), r.tail(), r.result().map(Path::to_owned));
                    r.push(vec![line(text.as_str(), if ok { Look::Muted } else { Look::Error })]);
                    let opens = r.opens();
                    o.line(text, !ok);
                    if ok {
                        let mut actions = Vec::new();
                        if let Some((p, l)) = opens {
                            actions.push(("Open File".into(), Action::Location(p, l)));
                        }
                        if let Some(p) = file {
                            actions.push(("Show in Explorer".into(), Action::PathCmd("tree.reveal", p)));
                        }
                        a.notice(format!("{program} finished: {label}"), format!("{route} in {took}"), 0, actions);
                    } else {
                        let body = if tail.is_empty() { format!("Exit code {code}. Its tab in Database Output has the details.") } else { tail };
                        a.notice(format!("{program} failed: {label}"), body, 2, vec![]);
                    }
                }
                Err(e) if e.kind == ErrorKind::Cancelled => {
                    r.status = Status::Stopped;
                    let text = format!("{program} stopped after {took}");
                    r.push(vec![line(text.as_str(), Look::Muted)]);
                    o.line(text, false);
                }
                Err(e) => {
                    r.status = Status::Failed;
                    r.error = engine::msg(e);
                    let error = r.error.clone();
                    r.push(error.lines().map(|l| line(l, Look::Error)).collect());
                    o.line(error.as_str(), true);
                    a.notice(format!("Cannot run {program}"), error, 2, vec![]);
                }
            }
            // A restore that failed or was stopped may have done part of its work.
            if let Some(t) = &work.refresh {
                refresh(a, t);
            }
        }
        Event::ScriptEnded(id, x) => {
            let Some(r) = o.runs.get(id) else { return };
            r.took = Some(r.started.elapsed());
            r.failed_at = x.failed_at.clone();
            let (target, label) = (r.request.target.clone(), r.request.label.clone());
            let count = |n: usize| if n == 1 { "1 statement".to_owned() } else { format!("{n} statements") };
            r.status = if x.stopped { Status::Stopped } else if x.failed > 0 || x.error.is_some() { Status::Failed } else { Status::Done };
            r.error = x.error.clone().unwrap_or_else(|| format!("{} failed", count(x.failed)));
            let mut lines = Vec::new();
            if let Some(e) = &x.error {
                lines.push(line(e.as_str(), Look::Error));
            }
            let done = if x.stopped { format!("Stopped: {} ran on {}.", count(x.ran), r.request.label) } else { format!("{} ran on {}.", count(x.ran), r.request.label) };
            lines.push(line(done.as_str(), Look::Muted));
            if x.failed > 0 {
                lines.push(line(format!("{} failed.", count(x.failed)), Look::Error));
            }
            r.push(lines);
            o.line(format!("{label}> Run SQL Script: {done}"), false);
            let go = x.failed_at.map(|(p, l)| ("Go to Error".to_owned(), Action::Location(p, l))).into_iter().collect();
            if let Some(e) = x.error.clone().filter(|_| x.ran + x.failed == 0) {
                o.line(e.as_str(), true);
                a.notice("Cannot run the script", e, 2, go);
            } else if !x.stopped {
                let body = match (x.failed, x.error) {
                    (0, e) => e.unwrap_or_default(),
                    (n, _) => format!("{} failed.\n{}", count(n), x.first_error),
                };
                a.notice(format!("Script finished: {}", done.trim_end_matches('.')), body.as_str(), u8::from(!body.is_empty()), go);
            }
            if x.changed {
                refresh(a, &target);
            }
        }
    }
}

/// The tabs of the runs, after those of the results; `x` is where they start.
pub fn paint_tabs(runs: &Runs, a: &mut App, bar: R, mut x: f32) {
    let t = a.theme;
    for (i, r) in runs.list.iter().enumerate() {
        let label = &r.request.program;
        let tw = a.gfx.measure(label, Font::Ui13).min(200.0);
        let tr = R::new(x, bar.y + 3.0, tw + 56.0, 26.0);
        let hit = Hit::Panel(T, TABS + i as u32);
        if runs.selected == Some(i) {
            a.gfx.fill_round(tr, 4.0, t.stripe_selected);
        } else if a.is_hover(hit) {
            a.gfx.fill_round(tr, 4.0, t.toolbar_hover);
        }
        a.gfx.icon(status_icon(r.status), t.dark, x + 8.0, tr.y + 5.0, 16.0);
        a.gfx.text(label, R::new(x + 28.0, tr.y, tw + 2.0, 26.0), Font::Ui13, t.fg_strong, Align::Left);
        a.push_hit(tr, hit);
        let close = Hit::Panel(T, CLOSE + i as u32);
        let cr = R::new(tr.r() - 21.0, tr.y + 5.0, 16.0, 16.0);
        if a.is_hover(close) {
            a.gfx.fill_round(cr, 3.0, t.toolbar_hover);
        }
        a.gfx.icon(icons::CLOSE, t.dark, cr.x + 1.0, cr.y + 1.0, 14.0);
        a.push_hit(cr, close);
        x += tr.w + 4.0;
    }
}

fn status_icon(s: Status) -> Icon {
    match s {
        Status::Running => icons::RUN,
        Status::Done => icons::CHECKMARK,
        Status::Failed => icons::ERROR,
        Status::Stopped => icons::STOP,
    }
}

/// The selected run: how it goes, its buttons and what it printed.
pub fn paint(runs: &mut Runs, a: &mut App, b: R) {
    let Some(run) = runs.selected.and_then(|i| runs.list.get_mut(i)) else { return };
    let t = a.theme;
    let mut buttons: Vec<(Icon, u32)> = vec![(icons::COPY, COPY)];
    if run.status == Status::Running {
        buttons.push((icons::STOP, STOP));
    } else {
        buttons.extend([(icons::EDIT, OPTIONS), (icons::RERUN, RERUN)]);
        if run.result().is_some() {
            buttons.push((ic::FOLDER, REVEAL));
        }
        if run.opens().is_some() {
            buttons.push((icons::EDIT_SOURCE, OPEN));
        }
    }
    let mut x = b.r() - 8.0;
    for (icon, id) in buttons {
        x -= 28.0;
        a.ui_icon_button(x, b.y + 4.0, icon, Hit::Panel(T, id), true);
    }
    let headline = run.headline();
    let hx = b.x + 10.0;
    a.gfx.icon(status_icon(run.status), t.dark, hx, b.y + 8.0, 16.0);
    let w = a.gfx.measure(&headline, Font::Ui13).min((x - hx - 40.0).max(0.0)) + 2.0;
    let color = if run.status == Status::Failed { t.danger } else { t.fg_strong };
    a.gfx.text(&headline, R::new(hx + 22.0, b.y, w, 32.0), Font::Ui13, color, Align::Left);
    let rx = hx + 22.0 + w + 14.0;
    a.gfx.text(&run.route(), R::new(rx, b.y, (x - rx - 8.0).max(0.0), 32.0), Font::Ui12, t.fg_muted, Align::Left);
    if let Some((n, all)) = run.progress.filter(|p| run.status == Status::Running && p.1 > 0) {
        a.gfx.fill(R::new(b.x, b.y + 31.0, b.w, 2.0), t.border);
        a.gfx.fill(R::new(b.x, b.y + 31.0, b.w * n as f32 / all as f32, 2.0), t.accent);
    }
    let r = R::new(b.x + 10.0, b.y + 34.0, b.w - 12.0, (b.h - 36.0).max(0.0));
    run.wrap(a, (r.w - 16.0).max(60.0));
    run.view = r.h;
    let total = run.rows.len() as f32 * LINE_H;
    let max = (total - r.h).max(0.0);
    run.scroll = if run.follow { max } else { run.scroll.clamp(0.0, max) };
    a.push_hit(r, Hit::Panel(T, LOG));
    a.gfx.clip(r);
    let first = (run.scroll / LINE_H) as usize;
    for (i, &(l, from, to)) in run.rows.iter().enumerate().skip(first).take((r.h / LINE_H) as usize + 2) {
        let l = &run.lines[l];
        let c = match l.look {
            Look::Plain => t.fg_editor,
            Look::Muted => t.fg_muted,
            Look::Error => t.danger,
        };
        a.gfx.text(&l.text[from..to], R::new(r.x, r.y + i as f32 * LINE_H - run.scroll, r.w, LINE_H), Font::Code12, c, Align::Left);
    }
    a.gfx.unclip();
    a.ui_vscroll(r, total, run.scroll, None);
}

pub fn wheel(runs: &mut Runs, lines: f32) {
    if let Some(r) = runs.selected.and_then(|i| runs.list.get_mut(i)) {
        r.scroll = (r.scroll + lines * LINE_H).max(0.0);
        // Back at the end it follows the output again.
        r.follow = lines > 0.0 && r.scroll >= r.rows.len() as f32 * LINE_H - r.view;
    }
}

/// A click or menu item of this module.
pub fn act(o: &mut Output, a: &mut App, id: u32) {
    match id {
        TABS..CLOSE => o.runs.selected = Some((id - TABS) as usize).filter(|i| *i < o.runs.list.len()),
        CLOSE..STOP => {
            let i = (id - CLOSE) as usize;
            let Some(r) = o.runs.list.get(i) else { return };
            if r.status != Status::Running {
                return o.runs.close(i);
            }
            let (run, text) = (r.id, format!("{} is still running. Closing its tab stops it.", r.request.program));
            a.open_dialog(Box::new(ConfirmDialog::new("Stop and Close", &text, "Stop", move |a| {
                a.panel::<Output, _>(T, |o, _| {
                    if let Some(i) = o.runs.list.iter().position(|r| r.id == run) {
                        o.runs.close(i);
                    }
                });
            })));
        }
        CLOSE_FINISHED => {
            o.runs.clear();
            o.runs.selected = o.runs.list.len().checked_sub(1);
        }
        CLOSE_OTHERS..1000 => {
            let keep = (id - CLOSE_OTHERS) as usize;
            let mut i = 0;
            // What still runs stays, as with Clear All.
            o.runs.list.retain(|r| {
                i += 1;
                i - 1 == keep || r.status == Status::Running
            });
            o.runs.selected = o.runs.list.len().checked_sub(1);
        }
        _ => {
            let Some(r) = o.runs.selected.and_then(|i| o.runs.list.get(i)) else { return };
            match id {
                STOP => r.cancel.cancel(),
                COPY => {
                    let text: Vec<&str> = r.lines.iter().map(|l| l.text.as_str()).collect();
                    sys::clipboard_set(a.hwnd, &text.join("\n"));
                    a.flash("Copied to the clipboard");
                }
                RERUN if r.status != Status::Running => match r.request.work.clone() {
                    // Its file name has the time, and a restore asks again: by the dialog.
                    Work::Tool(w) => {
                        let mut d = DumpDialog::with(a, w.form);
                        d.run_now = true;
                        a.open_dialog(Box::new(d));
                    }
                    Work::Script(_) => {
                        let request = r.request.clone();
                        start_in(o, a, request);
                    }
                },
                OPTIONS => match r.request.work.clone() {
                    Work::Tool(w) => {
                        let d = DumpDialog::with(a, w.form);
                        a.open_dialog(Box::new(d));
                    }
                    Work::Script(s) => a.open_dialog(Box::new(ScriptDialog::again(&r.request, s))),
                },
                OPEN => {
                    if let Some((p, l)) = r.opens() {
                        a.goto(&p, l, 0);
                    }
                }
                REVEAL => {
                    if let Some(p) = r.result() {
                        crate::win::actions::reveal(p);
                    }
                }
                _ => {}
            }
        }
    }
}

pub fn context(o: &mut Output, a: &mut App, id: u32, x: f32, y: f32) {
    let item = |label: &str, id: u32| MenuItem::new(label, Action::Panel(T, id));
    match id {
        TABS..STOP => {
            let i = if id >= CLOSE { id - CLOSE } else { id - TABS };
            let v = vec![item("Close", CLOSE + i), item("Close Others", CLOSE_OTHERS + i).enabled(o.runs.list.len() > 1), item("Close Finished", CLOSE_FINISHED)];
            a.open_menu(v, x, y);
        }
        LOG => {
            let running = o.runs.selected.and_then(|i| o.runs.list.get(i)).is_some_and(|r| r.status == Status::Running);
            a.open_menu(vec![item("Copy Output", COPY).icon(icons::COPY), item("Stop", STOP).icon(icons::STOP).enabled(running)], x, y);
        }
        _ => {}
    }
}

pub fn tip(id: u32) -> Option<&'static str> {
    Some(match id {
        STOP => "Stop",
        RERUN => "Run Again",
        OPTIONS => "Change Options…",
        COPY => "Copy Output",
        OPEN => "Open File",
        REVEAL => "Show in Explorer",
        _ => return None,
    })
}
