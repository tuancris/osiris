//! The conversation of a task: messages, reasoning, tool calls and the agent's requests, laid out
//! once per entry and painted where visible. A run of reasoning and tool calls folds into one
//! line that sums it up (Settings › Agents › General).

use super::*;
use ide_agent::{AgentPermissionOption, AgentSubagentStatus, AgentToolDiff};
use ide_core::settings::{AgentSettings, ThinkingDisplay, ToolCallDisplay};
use std::time::Instant;

/// The summary line of a run, and a folded row.
const ROW: f32 = 26.0;
/// Time and actions over a message and under a reply.
const HEAD: f32 = 24.0;
const PATCH_LINE: f32 = 18.0;
const CARD_HEAD: f32 = 30.0;

/// How an entry is shown: part of what its height depends on.
#[derive(Clone, Copy, PartialEq, Default)]
pub(super) struct Shape {
    open: bool,
    /// The last reply of a finished turn: its time and actions follow.
    foot: bool,
    w: f32,
}

/// The text of a reply that streams in is revealed at a steady pace.
pub(super) struct Reveal {
    entry: usize,
    shown: f32,
    at: Instant,
}

/// The fonts of the conversation, for the settings they were made from.
pub(super) struct Fonts {
    key: u64,
    look: md::Look,
}

fn font_key(o: &AgentSettings) -> u64 {
    let ui = if o.chat_use_ui_font { String::new() } else { format!("{},{} {}", o.chat_font_family, o.chat_font_fallback, o.chat_font_size) };
    let code = if o.code_use_default_font { String::new() } else { format!("{},{} {}", o.code_font_family, o.code_font_fallback, o.code_font_size) };
    hash(&format!("{ui}|{code}"))
}

/// Number of the turn entry `i` belongs to (0-based), and the entry that started it.
fn turn_of(entries: &[Arc<AgentEntry>], i: usize) -> Option<(usize, usize)> {
    let starts = |e: &Arc<AgentEntry>| matches!(**e, AgentEntry::User { steered: false, .. });
    let at = entries[..=i].iter().rposition(starts)?;
    Some((entries[..at].iter().filter(|e| starts(e)).count(), at))
}

/// How long the thought `i` took: until what came next began.
fn thought_ms(entries: &[Arc<AgentEntry>], i: usize) -> Option<f64> {
    let AgentEntry::Thought { started_ms: Some(from), .. } = &*entries[i] else { return None };
    for e in &entries[i + 1..] {
        match &**e {
            AgentEntry::Tool { started_ms: Some(t), .. } | AgentEntry::Thought { started_ms: Some(t), .. } => return Some(t - from),
            AgentEntry::User { steered: false, .. } => break,
            _ => {}
        }
    }
    let (_, at) = turn_of(entries, i)?;
    match &*entries[at] {
        AgentEntry::User { done_ms: Some(t), .. } => Some(t - from),
        _ => None,
    }
}

/// An approval that was granted says nothing the tool call beside it doesn't.
fn hidden(e: &AgentEntry) -> bool {
    match e {
        AgentEntry::Permission { chosen: Some(c), options, questions, form, .. } => {
            questions.is_empty()
                && form.is_none()
                && (c.ends_with(" (whitelisted)") || options.iter().any(|o| o.name == *c && o.kind.starts_with("allow")))
        }
        _ => false,
    }
}

/// "Allow Once", "Always Allow", "Decline"…: the option as the user knows it.
fn option_label(o: &AgentPermissionOption, command: bool) -> String {
    let name = o.name.trim().to_lowercase();
    let plain = command || ["allow", "allow once", "accept", "decline", "reject"].contains(&name.as_str());
    match o.kind.as_str() {
        _ if o.id == "cancel" || name.contains("decline and stop") => "Decline and Stop".into(),
        "allow_always" if name.contains("this session") || name.contains("the session") => "Allow for This Session".into(),
        "allow_always" => "Always Allow".into(),
        "reject_always" => "Always Decline".into(),
        "allow_once" if plain => "Allow Once".into(),
        "reject_once" if plain => "Decline".into(),
        _ => o.name.clone(),
    }
}

/// Offset and row of each option button within `w`.
fn option_rows(app: &App, options: &[AgentPermissionOption], command: bool, w: f32) -> Vec<(f32, usize)> {
    let (mut x, mut row) = (0.0, 0);
    let place = |o| {
        let bw = app.button_w(&option_label(o, command)).min(w);
        if x > 0.0 && x + bw > w {
            x = 0.0;
            row += 1;
        }
        let at = (x, row);
        x += bw + 8.0;
        at
    };
    options.iter().map(place).collect()
}

/// What the agent asks for, with the whole command: the user approves all of it.
fn permission_text(agent: &str, title: &str, command: Option<&str>) -> String {
    match command.filter(|c| !c.trim().is_empty()) {
        Some(c) => format!("**{agent} wants to run a command**\n\n```\n{}\n```", c.trim().replace("```", "ˋˋˋ")),
        None => format!("**Allow tool call?**\n\n{title}"),
    }
}

fn plan_text(items: &[ide_agent::AgentPlanItem]) -> String {
    let line = |i: &ide_agent::AgentPlanItem| {
        let mark = match i.status.as_str() {
            "completed" => "[x]",
            "in_progress" => "[>]",
            _ => "[ ]",
        };
        format!("- {mark} {}", i.content.replace('\n', " "))
    };
    items.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// A tool call opened: its whole command, then its output.
pub(super) fn tool_details(command: Option<&str>, output: Option<&str>) -> String {
    let mut parts = Vec::new();
    if let Some(c) = command.filter(|c| !c.trim().is_empty()) {
        parts.push(format!("```\n$ {}\n```", c.trim().replace("```", "ˋˋˋ")));
    }
    let (out, cut) = tool_output(output);
    if cut > 0 {
        parts.push(format!("*{cut} earlier lines*"));
    }
    if !out.is_empty() {
        parts.push(format!("```\n{out}\n```"));
    }
    parts.join("\n\n")
}

/// The last lines of a tool's output, and how many came before.
fn tool_output(out: Option<&str>) -> (String, usize) {
    let out = out.unwrap_or("").trim_end();
    let lines: Vec<&str> = out.lines().collect();
    let cut = lines.len().saturating_sub(40);
    (crate::win::agents::plain(&lines[cut..].join("\n")).replace("```", "ˋˋˋ"), cut)
}

fn subagent_text(prompt: Option<&str>, reply: Option<&str>, error: Option<&str>) -> String {
    let part = |t: &str, s: Option<&str>| s.filter(|s| !s.trim().is_empty()).map(|s| format!("**{t}**\n\n{s}"));
    [part("Error", error), part("Task", prompt), part("Result", reply)].into_iter().flatten().collect::<Vec<_>>().join("\n\n")
}

fn patch_h(d: &AgentToolDiff) -> f32 {
    d.patch.as_ref().map_or(0.0, |p| p.lines().count() as f32 * PATCH_LINE + 8.0)
}

/// Code blocks that name their language get its colours.
fn highlight(r: &mut md::Rendered) {
    for b in r.blocks.iter_mut().filter(|b| b.kind == md::Kind::Code && !b.marker.is_empty() && b.syntax.is_empty() && b.text.len() < 20_000) {
        let Some(lang) = crate::win::viewers::markdown::source::language(&b.marker) else { continue };
        b.syntax = crate::model::highlight::utf16_spans(&lang, &b.text);
    }
}

fn failed(e: &AgentEntry) -> bool {
    matches!(e, AgentEntry::Tool { status: AgentToolStatus::Failed, .. })
}

impl Agents {
    fn look(&mut self, app: &App) -> Option<md::Look> {
        let s = crate::state::options();
        let o = &s.agents;
        let key = font_key(o);
        if self.fonts.as_ref().is_none_or(|f| f.key != key) {
            let join = |a: &str, b: &str| format!("{a},{b}");
            let (ui, size) = if o.chat_use_ui_font { (String::new(), 13.0) } else { (join(&o.chat_font_family, &o.chat_font_fallback), o.chat_font_size as f32) };
            let (code, code_size) = if o.code_use_default_font { (String::new(), 12.0) } else { (join(&o.code_font_family, &o.code_font_fallback), o.code_font_size as f32) };
            self.fonts = md::Look::agent(&app.gfx, &ui, size, &code, code_size).map(|look| Fonts { key, look });
        }
        self.fonts.as_ref().map(|f| f.look.clone())
    }

    pub(super) fn rendered(&mut self, app: &App, id: &str, i: usize, text: &str, width: f32, markdown: bool) -> f32 {
        let key = hash(text) ^ (markdown as u64);
        let dark = app.theme.dark;
        let old = self.session(id).layouts.remove(&i);
        let same = |o: &(u64, f32, bool, md::Rendered)| (o.1 - width).abs() < 0.5 && o.2 == dark;
        if let Some(o) = old {
            if o.0 == key && same(&o) {
                let h = o.3.h;
                self.session(id).layouts.insert(i, o);
                return h;
            }
            // A text that streams in keeps the blocks before its last one.
            return self.lay_out(app, id, i, key, text, width, markdown, same(&o).then_some(o.3));
        }
        self.lay_out(app, id, i, key, text, width, markdown, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn lay_out(&mut self, app: &App, id: &str, i: usize, key: u64, text: &str, width: f32, markdown: bool, old: Option<md::Rendered>) -> f32 {
        let mut r = match self.look(app) {
            Some(look) => md::render_with(&app.gfx, text, width, markdown, &look, old),
            None => md::render(&app.gfx, text, width, markdown),
        };
        highlight(&mut r);
        let h = r.h;
        self.session(id).layouts.insert(i, (key, width, app.theme.dark, r));
        h
    }

    /// Lays out text `k` of entry `i`, beside its main one.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn part(&mut self, app: &App, id: &str, i: usize, k: usize, text: &str, width: f32, markdown: bool) -> f32 {
        let key = hash(text);
        if let Some((old, w, r)) = self.session(id).parts.get(&(i, k))
            && *old == key
            && (*w - width).abs() < 0.5
        {
            return r.h;
        }
        let r = match self.look(app) {
            Some(look) => md::render_with(&app.gfx, text, width, markdown, &look, None),
            None => md::render(&app.gfx, text, width, markdown),
        };
        let h = r.h;
        self.session(id).parts.insert((i, k), (key, width, r));
        h
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_part(&self, app: &App, id: &str, i: usize, k: usize, x: f32, y: f32, w: f32, fg: u32) -> f32 {
        let Some((.., r)) = self.sessions.get(id).and_then(|s| s.parts.get(&(i, k))) else { return 0.0 };
        md::paint(&app.gfx, r, x, y, w, fg, &app.theme);
        r.h
    }

    /// Whether an entry shows its details; `live` is the one the agent works on.
    fn is_open(&self, id: &str, i: usize, e: &AgentEntry, live: bool, o: &AgentSettings) -> bool {
        if let Some(open) = self.sessions.get(id).and_then(|s| s.expanded.get(&i)) {
            return *open;
        }
        match e {
            AgentEntry::Thought { .. } => match o.thinking {
                ThinkingDisplay::Auto => live,
                ThinkingDisplay::Expanded => true,
                ThinkingDisplay::Collapsed => false,
            },
            AgentEntry::Tool { id, .. } => o.expand_tool_output || id.starts_with("shell-") || failed(e),
            _ => false,
        }
    }

    /// Opens or folds an entry.
    pub(super) fn toggle(&mut self, id: &str, i: usize) {
        let open = self.sessions.get(id).and_then(|s| s.shapes.get(i)).is_some_and(|s| s.open);
        let s = self.session(id);
        s.expanded.insert(i, !open);
        s.follow = false;
    }

    /// How much of the reply that streams in is shown: `(entry, bytes)` while it is behind.
    fn reveal(&mut self, id: &str, entries: &[Arc<AgentEntry>], working: bool, smooth: bool) -> Option<(usize, usize)> {
        let s = self.session(id);
        let known = std::mem::replace(&mut s.known, entries.len());
        let last = entries.len().wrapping_sub(1);
        let text = match entries.last().map(|e| &**e) {
            Some(AgentEntry::Agent { text }) if working && smooth => text,
            _ => {
                s.reveal = None;
                return None;
            }
        };
        let r = s.reveal.get_or_insert_with(|| Reveal { entry: usize::MAX, shown: 0.0, at: Instant::now() });
        if r.entry != last {
            // A conversation opened in the middle of a reply shows what is there.
            *r = Reveal { entry: last, shown: if known > 0 && last >= known { 0.0 } else { text.len() as f32 }, at: Instant::now() };
        }
        let dt = r.at.elapsed().as_secs_f32().min(0.1);
        r.at = Instant::now();
        let behind = text.len() as f32 - r.shown;
        if behind <= 0.0 {
            return None;
        }
        // The backlog is caught up in about a fifth of a second, at least at reading pace.
        r.shown = (r.shown + (behind * dt * 5.0).max(dt * 90.0)).min(text.len() as f32);
        let mut cut = r.shown as usize;
        while !text.is_char_boundary(cut) {
            cut += 1;
        }
        self.frame();
        (cut < text.len()).then_some((last, cut))
    }

    /// Paints again soon; used only while text is being revealed.
    fn frame(&self) {
        let Some(hub) = &self.hub else { return };
        if self.frame.swap(true, Ordering::AcqRel) {
            return;
        }
        let (flag, hub2) = (self.frame.clone(), Arc::downgrade(hub));
        hub.rt.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(33)).await;
            flag.store(false, Ordering::Release);
            if let Some(h) = hub2.upgrade() {
                h.repaint();
            }
        });
    }

    pub(super) fn paint_stream(&mut self, app: &mut App, tv: &TaskView, r: R, x: f32, w: f32) {
        let t = app.theme;
        let dark = t.dark;
        let options = crate::state::options();
        let o = &options.agents;
        let id = tv.task.id.clone();
        app.gfx.clip(r);
        let stream_hit = self.target(Target::Stream);
        app.push_hit(r, stream_hit);
        let working = matches!(tv.task.status, AgentStatus::Starting | AgentStatus::Running);
        let n = tv.entries.len();
        let cut = self.reveal(&id, &tv.entries, working, o.smooth_text);
        let geometry = (w, dark, font_key(o));
        let session = self.session(&id);
        if session.geometry != Some(geometry) {
            session.geometry = Some(geometry);
            session.heights.clear();
            session.layouts.clear();
            session.parts.clear();
        }
        session.layouts.retain(|i, _| *i < n);
        session.cut = cut;
        let (scroll, follow) = (session.scroll, session.follow);
        let mut heights = std::mem::take(&mut session.heights);
        let mut shapes = std::mem::take(&mut session.shapes);
        heights.truncate(n);
        shapes.clear();
        let runs = if o.tool_calls == ToolCallDisplay::Grouped { facts::runs(tv.entries.iter().map(|e| &**e)) } else { Vec::new() };
        // Lay out (or reuse) each entry, then paint the visible ones.
        let mut run = runs.iter().peekable();
        for (i, e) in tv.entries.iter().enumerate() {
            while run.next_if(|r| r.1 <= i).is_some() {}
            let within = run.peek().filter(|r| r.0 <= i);
            if within.is_some_and(|r| !self.sessions[&id].runs.contains(&r.0)) || hidden(e) {
                let none = (std::sync::Weak::new(), Shape::default(), 0.0);
                if i == heights.len() { heights.push(none) } else { heights[i] = none }
                shapes.push(Shape::default());
                continue;
            }
            let ends = tv.entries.get(i + 1).map_or(!busy(tv.task.status), |e| matches!(**e, AgentEntry::User { steered: false, .. }));
            let shape = Shape {
                open: self.is_open(&id, i, e, working && i + 1 == n, o),
                foot: ends && matches!(**e, AgentEntry::Agent { .. }),
                w: if within.is_some() { w - 16.0 } else { w },
            };
            shapes.push(shape);
            let partial = cut.is_some_and(|c| c.0 == i);
            if let Some((old, s, _)) = heights.get(i)
                && *s == shape
                && !partial
                && old.as_ptr() == Arc::as_ptr(e)
            {
                continue;
            }
            let h = self.entry_height(app, tv, i, e, shape);
            let item = (if partial { std::sync::Weak::new() } else { Arc::downgrade(e) }, shape, h);
            if i == heights.len() { heights.push(item) } else { heights[i] = item }
        }
        // A failed turn can publish the same error in the transcript and in task metadata.
        // Keep status errors that arrive without a transcript entry, such as launch failures.
        let status_error = tv.task.error.as_deref().filter(|error| {
            !matches!(tv.entries.last().map(Arc::as_ref), Some(AgentEntry::Error { message }) if message == *error)
        });
        let status_h = if busy(tv.task.status) || status_error.is_some() { 32.0 } else { 0.0 };
        let content = heights.iter().map(|e| e.2).sum::<f32>() + runs.len() as f32 * (ROW + 6.0) + 32.0 + status_h;
        let max = (content - r.h).max(0.0);
        let scroll = if follow { max } else { scroll.clamp(0.0, max) };
        {
            let s = self.session(&id);
            s.scroll = scroll;
            s.content_h = content;
            s.rects.clear();
            s.origins.clear();
            s.ask_rects.clear();
            s.stream_r = r;
            s.shapes = shapes;
        }
        let asking = self.asking(&id);
        let mut ask_y = None;
        let mut y = r.y + 16.0 - scroll;
        let mut run = runs.iter().peekable();
        for (i, e) in tv.entries.iter().enumerate() {
            while run.next_if(|r| r.1 <= i).is_some() {}
            let within = run.peek().filter(|r| r.0 <= i).copied();
            if let Some(&(a, b)) = within.filter(|r| r.0 == i) {
                if y + ROW >= r.y && y <= r.b() {
                    self.paint_run(app, tv, (a, b), working && b == n, R::new(x, y, w, ROW));
                }
                y += ROW + 6.0;
            }
            let h = heights[i].2;
            if asking == Some(i) {
                ask_y = Some((y, y + h));
            }
            if h > 0.0 && y + h >= r.y && y <= r.b() {
                let area = if within.is_some() { R::new(x + 16.0, y, w - 16.0, h) } else { R::new(x, y, w, h) };
                if within.is_some() {
                    app.gfx.fill(R::new(x + 7.0, y, 1.0, h), t.border);
                }
                self.paint_entry(app, tv, i, e, area);
                self.session(&id).rects.push((i, area, w));
            }
            y += h;
        }
        self.session(&id).heights = heights;
        if status_h > 0.0 {
            let sr = R::new(x, y + 6.0, w, 22.0);
            if let Some(err) = status_error {
                app.gfx.icon(ERROR, dark, sr.x, sr.y + 3.0, 16.0);
                app.gfx.text(first_line(err), R::new(sr.x + 22.0, sr.y, sr.w - 22.0, 22.0), Font::Ui13, t.danger, Align::Left);
            } else {
                self.paint_working(app, tv, sr);
            }
        }
        app.gfx.unclip();
        app.ui_vscroll(r, content, scroll, None);
        // A request out of sight must not leave the user waiting for the agent, and the agent
        // for the user.
        let unseen = ask_y.is_some_and(|(top, bottom)| top > r.b() - 40.0 || bottom < r.y + 40.0);
        if unseen {
            let label = "The agent waits for your answer";
            let lw = app.gfx.measure(label, Font::Ui13);
            let b = R::new(r.x + (r.w - lw - 48.0) / 2.0, r.b() - 40.0, lw + 48.0, 30.0);
            let h = self.target(Target::ToAsk);
            app.gfx.fill_round(b, 15.0, if app.hover_is(h) { t.toolbar_hover } else { t.popup });
            app.gfx.stroke_round(b, 15.0, t.warning, 1.0);
            app.gfx.icon(WARNING, dark, b.x + 12.0, b.y + 7.0, 16.0);
            app.gfx.text(label, R::new(b.x + 34.0, b.y, lw + 6.0, b.h), Font::Ui13, t.fg_strong, Align::Left);
            app.push_hit(b, h);
        } else if max - scroll > 120.0 {
            // Reading further up: the way back to the newest message.
            let b = R::new(r.x + (r.w - 32.0) / 2.0, r.b() - 40.0, 32.0, 32.0);
            let h = self.target(Target::ToLatest);
            app.gfx.fill_round(b, 16.0, if app.hover_is(h) { t.toolbar_hover } else { t.popup });
            app.gfx.stroke_round(b, 16.0, t.border_popup, 1.0);
            app.gfx.icon(icons::CHEVRON_DOWN, dark, b.x + 8.0, b.y + 8.0, 16.0);
            app.push_hit(b, h);
        }
    }

    /// Scrolls to the request that waits for an answer.
    pub(super) fn show_ask(&mut self, id: &str) {
        let Some(i) = self.asking(id) else { return };
        let grouped = crate::state::options().agents.tool_calls == ToolCallDisplay::Grouped;
        let Some(entries) = self.hub.as_ref().and_then(|h| h.store.lock().task(id).map(|v| v.entries.clone())) else { return };
        let runs = if grouped { facts::runs(entries.iter().map(|e| &**e)).iter().filter(|r| r.0 < i).count() } else { 0 };
        let s = self.session(id);
        s.follow = false;
        s.scroll = s.heights.iter().take(i).map(|h| h.2).sum::<f32>() + runs as f32 * (ROW + 6.0);
    }

    /// What the agent is doing and for how long.
    fn paint_working(&mut self, app: &mut App, tv: &TaskView, r: R) {
        let t = app.theme;
        if tv.task.status == AgentStatus::NeedsInput {
            app.gfx.icon(WARNING, t.dark, r.x, r.y + 3.0, 16.0);
            app.gfx.text("Waiting for your answer", R::new(r.x + 22.0, r.y, r.w - 22.0, r.h), Font::Ui13, t.warning, Align::Left);
            return;
        }
        spinner(app, r.x + 8.0, r.y + 11.0);
        let now = automations::now_ms();
        let label = match &tv.task.retry {
            Some(a) if a.deadline_ms.is_some() => "Waiting for network connection…".to_string(),
            Some(a) => {
                let wait = ((a.retry_at_ms - now) / 1000.0).ceil().max(0.0);
                let of = a.max_retries.map_or(String::new(), |m| format!("/{m}"));
                if wait > 0.0 { format!("API request failed, retrying in {wait}s (attempt {}{of})", a.attempt) } else { format!("API request failed, retrying (attempt {}{of})", a.attempt) }
            }
            None if tv.task.status == AgentStatus::Starting => "Starting the agent…".into(),
            None => facts::activity(tv.entries.last().map(|e| &**e)),
        };
        let lw = app.gfx.measure(&label, Font::Ui13) + 6.0;
        app.gfx.text(&label, R::new(r.x + 22.0, r.y, lw.min(r.w - 22.0), r.h), Font::Ui13, t.fg_muted, Align::Left);
        let sent = tv.entries.iter().rev().find_map(|e| match &**e {
            AgentEntry::User { steered: false, sent_ms, done_ms: None, .. } => *sent_ms,
            _ => None,
        });
        if let Some(sent) = sent {
            app.gfx.text(&facts::duration(((now - sent) / 1000.0).floor() * 1000.0), R::new(r.x + 28.0 + lw, r.y, 90.0, r.h), Font::Ui12, t.fg_faint, Align::Left);
        }
    }

    /// The line that sums up a run of reasoning and tool calls.
    fn paint_run(&mut self, app: &mut App, tv: &TaskView, (a, b): (usize, usize), working: bool, r: R) {
        let t = app.theme;
        let h = self.target(Target::Run(a));
        if app.hover_is(h) {
            app.gfx.fill_round(r, 4.0, t.tree_hover);
        }
        let open = self.sessions[&tv.task.id].runs.contains(&a);
        app.gfx.icon(if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, r.x, r.y + 5.0, 16.0);
        let entries = || tv.entries[a..b].iter().map(|e| &**e);
        let (mut label, added, removed) = facts::work(entries());
        let live = entries().rev().find(|e| facts::live_tool(e));
        if !working && live.is_none() && let Some(ms) = facts::elapsed(entries()).filter(|ms| *ms >= 1000.0) {
            label = format!("Worked {} · {label}", facts::duration(ms));
        }
        let failures = entries().filter(|e| failed(e)).count();
        let mut x = r.x + 20.0;
        let mut put = |app: &mut App, s: &str, c: u32| {
            let w = app.gfx.measure(s, Font::Ui12).min((r.r() - x).max(0.0));
            app.gfx.text(s, R::new(x, r.y, w + 4.0, r.h), Font::Ui12, c, Align::Left);
            x += w + 10.0;
        };
        put(app, &label, t.fg_muted);
        if failures > 0 {
            put(app, &format!("{failures} failed"), t.danger);
        }
        if added > 0 {
            put(app, &format!("+{added}"), t.success);
        }
        if removed > 0 {
            put(app, &format!("−{removed}"), t.danger);
        }
        let current = match live {
            Some(AgentEntry::Tool { title, command, description, .. }) => description.clone().or(command.clone()).unwrap_or(title.clone()),
            _ if working && matches!(*tv.entries[b - 1], AgentEntry::Thought { .. }) => "Thinking".into(),
            _ => String::new(),
        };
        if !current.is_empty() {
            put(app, &facts::shorten(first_line(&current), &tv.task.cwd.0), t.fg);
        }
        app.push_hit(r, h);
    }

    /// The bubble's text width.
    fn bubble_w(&mut self, app: &App, text: &str, w: f32) -> f32 {
        let o = crate::state::options();
        let scale = if o.agents.chat_use_ui_font { 1.0 } else { o.agents.chat_font_size as f32 / 13.0 * 1.15 };
        let most = w * 0.8;
        let mut bw = 0.0f32;
        for l in text.lines() {
            bw = bw.max(app.gfx.measure(l, Font::Ui13) * scale + 4.0);
            if bw >= most {
                return most;
            }
        }
        bw.max(12.0)
    }

    fn entry_height(&mut self, app: &App, tv: &TaskView, i: usize, e: &AgentEntry, shape: Shape) -> f32 {
        let id = &tv.task.id;
        let Shape { open, foot, w } = shape;
        match e {
            AgentEntry::User { recovery: Some(_), .. } => 34.0,
            AgentEntry::User { text, attachments, images, turn_summary, .. } => {
                let bw = self.bubble_w(app, text, w);
                self.rendered(app, id, i, text, bw, false)
                    + HEAD
                    + 16.0
                    + 14.0
                    + if images.is_empty() { 0.0 } else { 80.0 }
                    + if attachments.is_empty() { 0.0 } else { 20.0 }
                    + if turn_summary.is_some() { 20.0 } else { 0.0 }
            }
            AgentEntry::Agent { text } => {
                let shown = self.sessions[id].cut.filter(|c| c.0 == i).map_or(text.as_str(), |c| &text[..c.1]);
                self.rendered(app, id, i, &md::keep_breaks(shown), w, true) + if foot { HEAD + 16.0 } else { 14.0 }
            }
            AgentEntry::Thought { text, .. } => ROW + if open { self.rendered(app, id, i, text, w - 22.0, true) + 10.0 } else { 2.0 },
            AgentEntry::Tool { output, diffs, command, .. } => {
                let details = |me: &mut Self, command: Option<&str>, w: f32| {
                    let text = tool_details(command, output.as_deref());
                    if text.is_empty() { 0.0 } else { me.rendered(app, id, i, &text, w, true) + 8.0 }
                };
                if !diffs.is_empty() {
                    let cards: f32 = diffs.iter().map(|d| CARD_HEAD + 6.0 + if open { patch_h(d) } else { 0.0 }).sum();
                    cards + 2.0 + if open && failed(e) { details(self, None, w) } else { 0.0 }
                } else if is_card(e) {
                    CARD_HEAD + 8.0 + if open { details(self, command.as_deref(), w - 16.0) + 4.0 } else { 0.0 }
                } else {
                    ROW + 2.0 + if open { details(self, command.as_deref(), w - 22.0) } else { 0.0 }
                }
            }
            AgentEntry::Plan { items } => ROW + if open { self.rendered(app, id, i, &plan_text(items), w - 22.0, true) + 12.0 } else { 4.0 },
            AgentEntry::Permission { chosen: None, .. } | AgentEntry::Question { chosen: None, .. } if ask::ask_of(e).is_some() => {
                let ask = ask::ask_of(e).unwrap();
                self.ask_height(app, id, i, &ask, w) + 14.0
            }
            AgentEntry::Permission { title, command, options, chosen: None, .. } => {
                let agent = self.agent_name(&tv.task.provider);
                let text = permission_text(&agent, title, command.as_deref());
                let rows = option_rows(app, options, command.is_some(), w - 24.0).last().map_or(1, |o| o.1 + 1);
                self.rendered(app, id, i, &text, w - 24.0, true) + 22.0 + rows as f32 * 34.0 + 14.0
            }
            AgentEntry::Permission { title, command, questions, form, chosen: Some(c), .. } => {
                let text = if questions.is_empty() && form.is_none() { format!("{c}: {}", command.as_ref().unwrap_or(title)) } else { ask::record(questions, title, c) };
                self.rendered(app, id, i, &text, w - 22.0, false) + 12.0
            }
            AgentEntry::Question { title, questions, chosen, .. } => {
                self.rendered(app, id, i, &ask::record(questions, title, chosen.as_deref().unwrap_or_default()), w - 22.0, false) + 12.0
            }
            AgentEntry::Error { message } => self.rendered(app, id, i, message, w - 24.0, false) + 14.0,
            AgentEntry::Notice { title, description, .. } => {
                let text = if description.trim().is_empty() { title.clone() } else { format!("{title}\n{description}") };
                self.rendered(app, id, i, &text, w - 46.0, false) + 16.0 + 12.0
            }
            AgentEntry::Subagent { prompt, reply, error, activity, ended_ms, .. } => {
                let text = subagent_text(prompt.as_deref(), reply.as_deref(), error.as_deref());
                CARD_HEAD
                    + 8.0
                    + if ended_ms.is_none() && activity.is_some() { 20.0 } else { 0.0 }
                    + if open && !text.is_empty() { self.rendered(app, id, i, &text, w - 32.0, true) + 14.0 } else { 0.0 }
            }
            AgentEntry::Message { text, .. } => 20.0 + self.rendered(app, id, i, text, w - 16.0, true) + 14.0,
        }
    }

    fn agent_name(&self, provider: &str) -> String {
        self.hub.as_ref().and_then(|h| h.store.lock().provider(provider).map(|p| p.name.clone())).unwrap_or_else(|| provider.to_string())
    }

    fn paint_entry(&mut self, app: &mut App, tv: &TaskView, i: usize, e: &AgentEntry, r: R) {
        let t = app.theme;
        let dark = t.dark;
        let id = tv.task.id.as_str();
        let shape = self.sessions[id].shapes.get(i).copied().unwrap_or_default();
        let open = shape.open;
        let lw = self.sessions[id].layouts.get(&i).map_or(0.0, |l| l.1);
        let lh = self.sessions[id].layouts.get(&i).map_or(0.0, |l| l.3.h);
        let mut copies: Vec<(R, Hit)> = Vec::new();
        if let Some((ox, oy, w)) = text_origin(e, r, lw, open) {
            self.session(id).origins.push((i, ox, oy));
            // A copy button in the corner of each code block.
            for (b, text) in self.sessions[id].layouts.get(&i).map(|l| md::code_boxes(&l.3, ox, oy, w)).unwrap_or_default() {
                let text = text.strip_prefix("$ ").filter(|_| matches!(e, AgentEntry::Tool { .. })).map_or(text.clone(), str::to_string);
                copies.push((R::new(b.r() - 27.0, b.y + 3.0, 24.0, 24.0), self.target(Target::CopyCode(text))));
            }
        }
        let lay = |me: &Self, app: &App, fg: u32| {
            if let (Some((x, y, w)), Some(l)) = (text_origin(e, r, lw, open), me.sessions[id].layouts.get(&i)) {
                md::paint_selected(&app.gfx, &l.3, x, y, w, fg, &app.theme, me.selected_in(id, i));
            }
        };
        match e {
            AgentEntry::User { recovery: Some(_), sent_ms, .. } => {
                let label = format!("Resumed after an interruption{}", sent_ms.map_or(String::new(), |ms| format!(" · {}", facts::clock(ms))));
                let tw = app.gfx.measure(&label, Font::Ui12) + 24.0;
                let y = r.y + 11.0;
                app.gfx.fill(R::new(r.x, y, (r.w - tw) / 2.0, 1.0), t.border);
                app.gfx.fill(R::new(r.r() - (r.w - tw) / 2.0, y, (r.w - tw) / 2.0, 1.0), t.border);
                app.gfx.text(&label, R::new(r.x, r.y, r.w, 22.0), Font::Ui12, t.fg_muted, Align::Center);
            }
            AgentEntry::User { text, attachments, images, sent_ms, turn_summary, steered, .. } => {
                let turn = (!steered).then(|| turn_of(&tv.entries, i)).flatten().map(|t| t.0);
                let who = format!("{}You", sent_ms.map_or(String::new(), |ms| format!("{}  ", facts::clock(ms))));
                app.gfx.text(&who, R::new(r.x, r.y, r.w, HEAD), Font::Ui12, t.fg_faint, Align::Right);
                let mut bx = r.r() - app.gfx.measure(&who, Font::Ui12) - 32.0;
                let copy = self.target(Target::CopyCode(text.clone()));
                app.ui_icon_button(bx, r.y, icons::COPY, copy, true);
                if let Some(turn) = turn.filter(|_| tv.task.capabilities.rollback && !busy(tv.task.status) && tv.task.status != AgentStatus::Archived) {
                    bx -= 24.0;
                    let back = self.target(Target::RollBackTo(turn as u32));
                    app.ui_icon_button(bx, r.y, UNDO, back, true);
                }
                let b = R::new(r.r() - lw - 24.0, r.y + HEAD, lw + 24.0, lh + 16.0);
                app.gfx.fill_round(b, 8.0, if dark { 0x393b40ff } else { 0xebecf0ff });
                lay(self, app, t.fg_strong);
                let mut y = b.b() + 2.0;
                if !attachments.is_empty() {
                    app.gfx.icon(PAPERCLIP, dark, r.r() - 16.0, y + 1.0, 16.0);
                    app.gfx.text(&attachments.join(", "), R::new(r.x, y, r.w - 20.0, 18.0), Font::Ui12, t.fg_muted, Align::Right);
                    y += 20.0;
                }
                if !images.is_empty() {
                    let iw = (images.len() as f32 * 80.0).min(r.w);
                    self.thumbnails(app, "", images, R::new(r.r() - iw, y, iw, 76.0));
                    y += 80.0;
                }
                if let (Some(s), Some(turn)) = (turn_summary, turn) {
                    let h = self.target(Target::TurnChanges(turn));
                    let files = if s.files == 1 { "1 file changed".to_string() } else { format!("{} files changed", s.files) };
                    let parts = [(files, if app.hover_is(h) { t.link } else { t.fg_muted }), (format!("+{}", s.added), t.success), (format!("−{}", s.removed), t.danger)];
                    let widths = parts.each_ref().map(|p| app.gfx.measure(&p.0, Font::Ui12));
                    let total = widths.iter().sum::<f32>() + 12.0;
                    let mut px = r.r() - total;
                    app.push_hit(R::new(px, y, total, 20.0), h);
                    for ((s, c), pw) in parts.iter().zip(widths) {
                        app.gfx.text(s, R::new(px, y, pw + 4.0, 20.0), Font::Ui12, *c, Align::Left);
                        px += pw + 6.0;
                    }
                }
            }
            AgentEntry::Agent { text } => {
                lay(self, app, t.fg_strong);
                if shape.foot {
                    let y = r.y + lh + 4.0;
                    let mut fx = r.x;
                    if let Some((_, at)) = turn_of(&tv.entries, i)
                        && let AgentEntry::User { sent_ms, done_ms: Some(done), .. } = &*tv.entries[at]
                    {
                        let took = sent_ms.map_or(String::new(), |s| format!(" · {}", facts::duration(done - s)));
                        let label = format!("{}{took}", facts::clock(*done));
                        app.gfx.text(&label, R::new(fx, y, 260.0, HEAD), Font::Ui12, t.fg_faint, Align::Left);
                        fx += app.gfx.measure(&label, Font::Ui12) + 8.0;
                    }
                    let h = self.target(Target::CopyCode(text.clone()));
                    app.ui_icon_button(fx, y, icons::COPY, h, true);
                }
            }
            AgentEntry::Thought { text, .. } => {
                let live = i + 1 == tv.entries.len() && tv.task.status == AgentStatus::Running;
                let label = if live { "Thinking".into() } else { facts::preview(text) };
                let took = if live { None } else { thought_ms(&tv.entries, i).filter(|ms| *ms >= 1000.0) };
                self.fold_row(app, i, r, open, None, if label.is_empty() { "Reasoning" } else { &label }, t.fg_muted, took.map(facts::duration));
                if open {
                    app.gfx.fill(R::new(r.x + 7.0, r.y + ROW, 1.0, r.h - ROW - 6.0), t.border);
                    lay(self, app, t.fg_secondary);
                }
            }
            AgentEntry::Tool { diffs, .. } if !diffs.is_empty() => {
                self.paint_edits(app, tv, i, e, r, open);
                if open && failed(e) {
                    lay(self, app, t.fg);
                }
            }
            AgentEntry::Tool { title, kind, command, description, output, locations, started_ms, ended_ms, .. } => {
                let took = started_ms.zip(*ended_ms).map(|(a, b)| b - a).filter(|ms| *ms >= 1000.0).map(facts::duration);
                let cwd = &tv.task.cwd.0;
                let what = if title.is_empty() { kind } else { title };
                if is_card(e) {
                    let card = R::new(r.x, r.y, r.w, r.h - 8.0);
                    app.gfx.fill_round(card, 6.0, t.elev);
                    app.gfx.stroke_round(card, 6.0, t.border, 1.0);
                    let label = description.clone().or_else(|| command.as_ref().map(|c| first_line(c).to_string())).unwrap_or_else(|| what.clone());
                    let row = R::new(card.x + 4.0, card.y + 2.0, card.w - 8.0, ROW);
                    let font = if description.is_some() { Font::Ui13 } else { Font::Code12 };
                    self.tool_row(app, i, e, row, open, icons::TERMINAL, &facts::shorten(&label, cwd), font, took);
                } else {
                    let icon = match (kind.as_str(), locations.first()) {
                        ("read" | "edit" | "delete" | "move", Some(l)) => icons::for_file(&l.0.to_string_lossy()),
                        ("search", _) => icons::SEARCH,
                        ("execute", _) => icons::TERMINAL,
                        ("fetch", _) => icons::FETCH,
                        _ => icons::EXTERNAL_TOOLS,
                    };
                    self.tool_row(app, i, e, R::new(r.x, r.y, r.w, ROW), open && output.is_some(), icon, &facts::shorten(what, cwd), Font::Ui13, took);
                }
                if open {
                    lay(self, app, t.fg);
                }
            }
            AgentEntry::Plan { items } => {
                let done = items.iter().filter(|i| i.status == "completed").count();
                let now = items.iter().find(|i| i.status == "in_progress").or_else(|| items.iter().find(|i| i.status != "completed"));
                let label = format!("Plan {done}/{}{}", items.len(), now.map_or(String::new(), |i| format!(" · {}", first_line(&i.content))));
                self.fold_row(app, i, r, open, Some(icons::LIST_FILES), &label, t.fg, None);
                if open {
                    lay(self, app, t.fg);
                }
            }
            AgentEntry::Permission { chosen: None, .. } | AgentEntry::Question { chosen: None, .. } if ask::ask_of(e).is_some() => {
                self.paint_ask(app, id, i, &ask::ask_of(e).unwrap(), R::new(r.x, r.y, r.w, r.h - 14.0));
            }
            AgentEntry::Permission { id: pid, options, command, chosen: None, .. } => {
                let card = R::new(r.x, r.y, r.w, r.h - 14.0);
                app.gfx.fill_round(card, 8.0, t.elev);
                app.gfx.stroke_round(card, 8.0, t.warning, 1.0);
                lay(self, app, t.fg_strong);
                let y = card.y + lh + 18.0;
                let first = options.iter().position(|o| o.kind == "allow_once").unwrap_or(0);
                if options.is_empty() {
                    let h = self.target(Target::Permission(*pid, None));
                    app.ui_button(R::new(card.x + 12.0, y, app.button_w("Cancel"), 28.0), "Cancel", false, true, h);
                }
                for (k, (o, (dx, row))) in options.iter().zip(option_rows(app, options, command.is_some(), card.w - 24.0)).enumerate() {
                    let label = option_label(o, command.is_some());
                    let bw = app.button_w(&label).min(card.w - 24.0);
                    let h = self.target(Target::Permission(*pid, Some(o.id.clone())));
                    app.ui_button(R::new(card.x + 12.0 + dx, y + 34.0 * row as f32, bw, 28.0), &label, k == first, true, h);
                }
            }
            AgentEntry::Permission { questions, form, .. } => {
                let asked = !questions.is_empty() || form.is_some();
                app.gfx.icon(if asked { icons::CHECKMARK } else { WARNING }, dark, r.x, r.y + 2.0, 16.0);
                lay(self, app, t.fg_muted);
            }
            AgentEntry::Question { .. } => {
                app.gfx.icon(icons::CHECKMARK, dark, r.x, r.y + 2.0, 16.0);
                lay(self, app, t.fg_muted);
            }
            AgentEntry::Error { .. } => {
                app.gfx.icon(ERROR, dark, r.x, r.y + 2.0, 16.0);
                lay(self, app, t.danger);
            }
            AgentEntry::Notice { severity, .. } => {
                let (icon, color) = match severity.as_str() {
                    "error" => (ERROR, t.danger),
                    "warning" => (WARNING, t.warning),
                    _ => (icons::INFO, t.accent),
                };
                let card = R::new(r.x, r.y, r.w, r.h - 12.0);
                app.gfx.fill_round(card, 6.0, (color & 0xffffff00) | 0x1c);
                app.gfx.stroke_round(card, 6.0, (color & 0xffffff00) | 0x80, 1.0);
                app.gfx.icon(icon, dark, card.x + 10.0, card.y + 9.0, 16.0);
                lay(self, app, t.fg);
            }
            AgentEntry::Subagent { title, description, status, tools, activity, started_ms, ended_ms, .. } => {
                let card = R::new(r.x, r.y, r.w, r.h - 8.0);
                app.gfx.fill_round(card, 6.0, t.elev);
                app.gfx.stroke_round(card, 6.0, t.border, 1.0);
                let h = self.target(Target::Expand(i));
                let row = R::new(card.x + 4.0, card.y + 2.0, card.w - 8.0, ROW);
                if app.hover_is(h) {
                    app.gfx.fill_round(row, 4.0, t.tree_hover);
                }
                app.gfx.icon(if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, dark, row.x, row.y + 5.0, 16.0);
                match status {
                    AgentSubagentStatus::Running => spinner(app, row.x + 28.0, row.y + 13.0),
                    AgentSubagentStatus::NeedsInput => app.gfx.icon(WARNING, dark, row.x + 20.0, row.y + 5.0, 16.0),
                    AgentSubagentStatus::Done => app.gfx.icon(SUCCESS, dark, row.x + 20.0, row.y + 5.0, 16.0),
                    AgentSubagentStatus::Failed => app.gfx.icon(ERROR, dark, row.x + 20.0, row.y + 5.0, 16.0),
                    AgentSubagentStatus::Cancelled => app.gfx.icon(icons::STOP, dark, row.x + 20.0, row.y + 5.0, 16.0),
                }
                let calls = match tools {
                    0 => String::new(),
                    1 => "1 tool call · ".into(),
                    n => format!("{n} tool calls · "),
                };
                let meta = format!("{calls}{}", facts::duration(ended_ms.unwrap_or_else(automations::now_ms) - started_ms));
                let mw = app.gfx.measure(&meta, Font::Ui12);
                app.gfx.text(&meta, R::new(row.r() - mw - 6.0, row.y, mw + 6.0, ROW), Font::Ui12, t.fg_muted, Align::Left);
                let name = title.clone().or(description.clone()).unwrap_or_else(|| "Subagent".into());
                let nw = app.gfx.measure(&name, Font::Ui13).min(row.w - 60.0 - mw);
                app.gfx.text(&name, R::new(row.x + 42.0, row.y, nw + 4.0, ROW), Font::Ui13, t.fg_strong, Align::Left);
                if let Some(d) = description.as_ref().filter(|d| **d != name) {
                    app.gfx.text(first_line(d), R::new(row.x + 52.0 + nw, row.y, (row.w - nw - mw - 70.0).max(0.0), ROW), Font::Ui12, t.fg_muted, Align::Left);
                }
                app.push_hit(row, h);
                if ended_ms.is_none() && let Some(a) = activity {
                    app.gfx.text(&facts::shorten(first_line(a), &tv.task.cwd.0), R::new(row.x + 42.0, row.b(), row.w - 50.0, 20.0), Font::Ui12, t.fg_muted, Align::Left);
                }
                if open {
                    lay(self, app, t.fg);
                }
            }
            AgentEntry::Message { incoming, .. } => {
                let label = if *incoming { "Task from the parent agent" } else { "Report to the parent agent" };
                app.gfx.text(label, R::new(r.x, r.y, r.w, 18.0), Font::Ui12, t.fg_faint, Align::Left);
                lay(self, app, t.fg);
            }
        }
        for (b, h) in copies {
            app.gfx.fill_round(b, 4.0, t.elev);
            app.ui_icon_button(b.x, b.y, icons::COPY, h, true);
        }
    }

    /// A quiet row that opens: reasoning and plans.
    #[allow(clippy::too_many_arguments)]
    fn fold_row(&mut self, app: &mut App, i: usize, r: R, open: bool, icon: Option<Icon>, label: &str, fg: u32, took: Option<String>) {
        let t = app.theme;
        let h = self.target(Target::Expand(i));
        let row = R::new(r.x, r.y, r.w, ROW);
        if app.hover_is(h) {
            app.gfx.fill_round(row, 4.0, t.tree_hover);
        }
        app.gfx.icon(if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, row.x, row.y + 5.0, 16.0);
        let mut x = row.x + 20.0;
        if let Some(ic) = icon {
            app.gfx.icon(ic, t.dark, x, row.y + 5.0, 16.0);
            x += 20.0;
        }
        let took = took.unwrap_or_default();
        let kw = app.gfx.measure(&took, Font::Ui12);
        let lw = (app.gfx.measure(label, Font::Ui13) + 4.0).min(row.r() - x - kw - 16.0);
        app.gfx.text(label, R::new(x, row.y, lw, ROW), Font::Ui13, fg, Align::Left);
        app.gfx.text(&took, R::new(x + lw + 6.0, row.y, kw + 4.0, ROW), Font::Ui12, t.fg_faint, Align::Left);
        app.push_hit(row, h);
    }

    /// The header of a tool call: chevron, icon, what it does, how long it took and its state.
    #[allow(clippy::too_many_arguments)]
    fn tool_row(&mut self, app: &mut App, i: usize, e: &AgentEntry, row: R, open: bool, icon: Icon, label: &str, font: Font, took: Option<String>) {
        let t = app.theme;
        let details = matches!(e, AgentEntry::Tool { output, command, .. } if output.is_some() || command.is_some());
        let h = self.target(Target::Expand(i));
        if details {
            if app.hover_is(h) {
                app.gfx.fill_round(row, 4.0, t.tree_hover);
            }
            app.gfx.icon(if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, row.x, row.y + 5.0, 16.0);
            app.push_hit(row, h);
        }
        app.gfx.icon(icon, t.dark, row.x + 20.0, row.y + 5.0, 16.0);
        let mut right = row.r() - 4.0;
        if facts::live_tool(e) {
            spinner(app, right - 10.0, row.y + 13.0);
            right -= 24.0;
        } else if failed(e) {
            app.gfx.icon(ERROR, t.dark, right - 16.0, row.y + 5.0, 16.0);
            right -= 22.0;
        }
        if let Some(s) = took {
            let sw = app.gfx.measure(&s, Font::Ui12);
            app.gfx.text(&s, R::new(right - sw, row.y, sw + 4.0, ROW), Font::Ui12, t.fg_faint, Align::Left);
            right -= sw + 8.0;
        }
        app.gfx.text(label, R::new(row.x + 41.0, row.y, right - row.x - 41.0, ROW), font, t.fg, Align::Left);
    }

    /// The files an edit changed, each a card with its lines.
    fn paint_edits(&mut self, app: &mut App, tv: &TaskView, i: usize, e: &AgentEntry, r: R, open: bool) {
        let t = app.theme;
        let AgentEntry::Tool { diffs, .. } = e else { return };
        let bounds = self.sessions[&tv.task.id].stream_r;
        let mut y = r.y;
        for d in diffs {
            let body = if open { patch_h(d) } else { 0.0 };
            let card = R::new(r.x, y, r.w, CARD_HEAD + body);
            app.gfx.fill_round(card, 6.0, t.elev);
            let row = R::new(card.x + 4.0, card.y + 2.0, card.w - 8.0, ROW);
            let h = self.target(Target::Expand(i));
            if d.patch.is_some() {
                if app.hover_is(h) {
                    app.gfx.fill_round(row, 4.0, t.tree_hover);
                }
                app.gfx.icon(if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, t.dark, row.x, row.y + 5.0, 16.0);
                app.push_hit(row, h);
            }
            let path = if d.path.0.is_absolute() { d.path.0.clone() } else { tv.task.cwd.0.join(&d.path.0) };
            let shown = facts::shorten(&path.to_string_lossy(), &tv.task.cwd.0).replace('\\', "/");
            let (dir, name) = shown.rsplit_once('/').unwrap_or(("", &shown));
            app.gfx.icon(icons::for_file(name), t.dark, row.x + 20.0, row.y + 5.0, 16.0);
            let mut right = row.r();
            let diff = self.target(Target::ChangeFile(path.clone()));
            app.ui_icon_button(right - 24.0, row.y + 1.0, icons::DIFF, diff, true);
            right -= 28.0;
            if facts::live_tool(e) {
                spinner(app, right - 10.0, row.y + 13.0);
                right -= 24.0;
            } else if failed(e) {
                app.gfx.icon(ERROR, t.dark, right - 16.0, row.y + 5.0, 16.0);
                right -= 22.0;
            }
            let nw = app.gfx.measure(name, Font::Ui13).min(row.w * 0.5);
            let open_file = self.target(Target::OpenFile(path));
            let nr = R::new(row.x + 41.0, row.y, nw + 4.0, ROW);
            app.gfx.text(name, nr, Font::Ui13, if app.hover_is(open_file) { t.link } else { t.fg_strong }, Align::Left);
            app.push_hit(nr, open_file);
            let mut x = nr.r() + 6.0;
            for (n, mark, c) in [(d.added, "+", t.success), (d.removed, "−", t.danger)] {
                if n > 0 {
                    let s = format!("{mark}{n}");
                    let sw = app.gfx.measure(&s, Font::Ui12);
                    app.gfx.text(&s, R::new(x, row.y, sw + 4.0, ROW), Font::Ui12, c, Align::Left);
                    x += sw + 6.0;
                }
            }
            app.gfx.text(dir, R::new(x + 4.0, row.y, (right - x - 8.0).max(0.0), ROW), Font::Ui12, t.fg_faint, Align::Left);
            if let Some(p) = d.patch.as_ref().filter(|_| open) {
                app.gfx.fill(R::new(card.x, y + CARD_HEAD, card.w, 1.0), t.border);
                let mut ly = y + CARD_HEAD + 4.0;
                for l in p.lines() {
                    if ly > bounds.b() {
                        break;
                    }
                    if ly + PATCH_LINE >= bounds.y {
                        let (mark, text) = l.split_at(l.chars().next().map_or(0, char::len_utf8));
                        let line = R::new(card.x + 1.0, ly, card.w - 2.0, PATCH_LINE);
                        match mark {
                            "+" => app.gfx.fill(line, if t.dark { 0x54915940 } else { 0x54a85a38 }),
                            "-" => app.gfx.fill(line, if t.dark { 0xc94f4f3c } else { 0xe5545430 }),
                            _ => {}
                        }
                        if mark == "@" {
                            app.gfx.text("⋯", R::new(line.x + 9.0, ly, 30.0, PATCH_LINE), Font::Ui12, t.fg_faint, Align::Left);
                        } else {
                            app.gfx.text(mark, R::new(line.x + 9.0, ly, 14.0, PATCH_LINE), Font::Code12, t.fg_muted, Align::Left);
                            app.gfx.text(&text.replace('\t', "    "), R::new(line.x + 24.0, ly, line.w - 30.0, PATCH_LINE), Font::Code12, t.fg, Align::Left);
                        }
                    }
                    ly += PATCH_LINE;
                }
            }
            app.gfx.stroke_round(card, 6.0, t.border, 1.0);
            y += CARD_HEAD + body + 6.0;
        }
    }
}

/// Commands get a card, other calls a quiet row.
fn is_card(e: &AgentEntry) -> bool {
    matches!(e, AgentEntry::Tool { kind, .. } if kind == "execute")
}

pub(super) fn spinner(app: &App, cx: f32, cy: f32) {
    let a = (app.caret_frame() % 8) as f32 * std::f32::consts::FRAC_PI_4;
    for k in 0..3 {
        let ang = a + k as f32 * 0.6;
        app.gfx.ellipse(cx + 5.0 * ang.cos(), cy + 5.0 * ang.sin(), 1.6, app.theme.accent);
    }
}

/// Where the rendered text of an entry is painted in its rectangle `r`, and its width; `lw` is
/// the width it was laid out for.
fn text_origin(e: &AgentEntry, r: R, lw: f32, open: bool) -> Option<(f32, f32, f32)> {
    Some(match e {
        AgentEntry::User { recovery: Some(_), .. } => return None,
        AgentEntry::User { .. } => (r.r() - lw - 12.0, r.y + HEAD + 8.0, lw),
        AgentEntry::Agent { .. } => (r.x, r.y, r.w),
        AgentEntry::Thought { .. } | AgentEntry::Plan { .. } if open => (r.x + 22.0, r.y + ROW, r.w - 22.0),
        AgentEntry::Tool { diffs, .. } if open && !diffs.is_empty() => {
            (failed(e)).then(|| (r.x, r.y + diffs.iter().map(|d| CARD_HEAD + 6.0 + patch_h(d)).sum::<f32>(), r.w))?
        }
        AgentEntry::Tool { .. } if open && is_card(e) => (r.x + 8.0, r.y + CARD_HEAD + 2.0, r.w - 16.0),
        AgentEntry::Tool { .. } if open => (r.x + 22.0, r.y + ROW + 2.0, r.w - 22.0),
        AgentEntry::Subagent { ended_ms, activity, .. } if open => {
            (r.x + 16.0, r.y + CARD_HEAD + 4.0 + if ended_ms.is_none() && activity.is_some() { 20.0 } else { 0.0 }, r.w - 32.0)
        }
        AgentEntry::Permission { chosen: None, .. } | AgentEntry::Question { chosen: None, .. } if ask::ask_of(e).is_some() => return None,
        AgentEntry::Permission { chosen: None, .. } => (r.x + 12.0, r.y + 10.0, r.w - 24.0),
        AgentEntry::Permission { .. } | AgentEntry::Question { .. } | AgentEntry::Error { .. } => (r.x + 22.0, r.y, r.w - 22.0),
        AgentEntry::Notice { .. } => (r.x + 34.0, r.y + 8.0, r.w - 46.0),
        AgentEntry::Message { .. } => (r.x + 8.0, r.y + 20.0, r.w - 16.0),
        _ => return None,
    })
}
