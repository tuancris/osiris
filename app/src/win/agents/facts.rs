//! What the conversation says about the agent's work, without drawing: durations, usage limits,
//! what a run of tool calls amounts to, what the agent is doing now, and which key sends.

use ide_agent::{AgentCost, AgentEntry, AgentLimit, AgentToolStatus};
use ide_core::settings::{SendKey, WhileRunning};
use std::collections::HashSet;

/// "850ms", "12s", "2m 05s", "1h 04m".
pub fn duration(ms: f64) -> String {
    let ms = ms.max(0.0) as u64;
    let s = ms / 1000;
    match s {
        0 => format!("{ms}ms"),
        1..60 => format!("{s}s"),
        60..3600 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, s / 60 % 60),
    }
}

/// `14:03` today, else with the date.
pub fn clock(ms: f64) -> String {
    let Ok(at) = jiff::Timestamp::from_millisecond(ms as i64) else { return String::new() };
    let zone = jiff::tz::TimeZone::system();
    let (at, now) = (at.to_zoned(zone.clone()), jiff::Timestamp::now().to_zoned(zone));
    at.strftime(if at.date() == now.date() { "%H:%M" } else { "%b %-d %H:%M" }).to_string()
}

/// What Enter does with the message in the composer: `Some(true)` sends it into the running
/// turn, `Some(false)` queues it for after the turn, `None` starts a new line.
pub fn send_key(shift: bool, ctrl: bool, with: SendKey, running: WhileRunning) -> Option<bool> {
    let other = match with {
        SendKey::Enter if shift => return None,
        SendKey::Enter => ctrl,
        SendKey::ModEnter if !ctrl => return None,
        SendKey::ModEnter => shift,
    };
    Some((running == WhileRunning::Steer) != other)
}

/// "5h 19%" for a usage-limit window.
pub fn limit(l: &AgentLimit) -> String {
    let (prefix, id) = l.window.rsplit_once(" · ").map_or(("", l.window.as_str()), |(p, id)| (p, id));
    let short = match id {
        "five_hour" => "5h",
        "seven_day" => "7d",
        "seven_day_opus" => "7d Opus",
        "seven_day_sonnet" => "7d Sonnet",
        "plan_usage" => "Plan",
        "key_limit" => "Key",
        "monthly" => "1mo",
        _ => id,
    };
    let sep = if prefix.is_empty() { "" } else { " " };
    format!("{prefix}{sep}{short} {}%", l.used_percent.round().clamp(0.0, 100.0))
}

pub fn cost(c: &AgentCost) -> String {
    match c.currency.as_str() {
        "credits" => format!("{:.1} credits", c.amount),
        "USD" => format!("${:.2}", c.amount),
        other => format!("{:.2} {other}", c.amount),
    }
}

/// Reasoning and tool calls fold together. A plan, an edit whose lines can be read here and a
/// command the user ran stay on their own row.
pub fn folds(e: &AgentEntry) -> bool {
    match e {
        AgentEntry::Thought { .. } => true,
        AgentEntry::Tool { id, diffs, .. } => !id.starts_with("shell-") && !diffs.iter().any(|d| d.patch.is_some()),
        _ => false,
    }
}

pub fn live_tool(e: &AgentEntry) -> bool {
    matches!(e, AgentEntry::Tool { status: AgentToolStatus::Pending | AgentToolStatus::Running, .. })
}

/// Runs of at least two foldable entries, as `(first, past the last)`.
pub fn runs<'a>(entries: impl Iterator<Item = &'a AgentEntry>) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let (mut from, mut n) = (0, 0);
    for (i, e) in entries.enumerate() {
        if !folds(e) {
            if i - from > 1 {
                out.push((from, i));
            }
            from = i + 1;
        }
        n = i + 1;
    }
    if n > from + 1 {
        out.push((from, n));
    }
    out
}

/// "Edited 2 files · Ran 3 commands", with the lines added and removed.
pub fn work<'a>(entries: impl Iterator<Item = &'a AgentEntry>) -> (String, u32, u32) {
    let (mut edited, mut read) = (HashSet::new(), HashSet::new());
    let (mut run, mut search, mut fetch, mut other, mut reads, mut thoughts) = (0, 0, 0, 0, 0, 0);
    let (mut added, mut removed) = (0, 0);
    for e in entries {
        let AgentEntry::Tool { kind, locations, diffs, .. } = e else {
            thoughts += 1;
            continue;
        };
        for d in diffs {
            edited.insert(&d.path.0);
            (added, removed) = (added + d.added, removed + d.removed);
        }
        match kind.as_str() {
            "read" if locations.is_empty() => reads += 1,
            "read" => read.extend(locations.iter().map(|l| &l.0)),
            "search" => search += 1,
            "execute" => run += 1,
            "fetch" => fetch += 1,
            "edit" | "delete" | "move" if diffs.is_empty() => edited.extend(locations.iter().map(|l| &l.0)),
            "edit" | "delete" | "move" | "think" => {}
            _ => other += 1,
        }
    }
    let parts: Vec<(usize, String)> = [
        (edited.len(), "Edited 1 file", "Edited # files"),
        (run, "Ran 1 command", "Ran # commands"),
        (read.len() + reads, "Read 1 file", "Read # files"),
        (search, "Searched once", "Searched # times"),
        (fetch, "Fetched 1 page", "Fetched # pages"),
        (other, "1 other tool call", "# other tool calls"),
    ]
    .into_iter()
    .filter(|p| p.0 > 0)
    .map(|(n, one, many)| (n, if n == 1 { one.to_string() } else { many.replace('#', &n.to_string()) }))
    .collect();
    let mut text: Vec<String> = parts.iter().take(2).map(|p| p.1.clone()).collect();
    match parts.iter().skip(2).map(|p| p.0).sum::<usize>() {
        0 => {}
        1 => text.push("1 other action".into()),
        n => text.push(format!("{n} other actions")),
    }
    if text.is_empty() && thoughts > 0 {
        text.push("Reasoning".into());
    }
    (text.join(" · "), added, removed)
}

/// From the first start to the last end of a run.
pub fn elapsed<'a>(entries: impl Iterator<Item = &'a AgentEntry>) -> Option<f64> {
    let (mut from, mut to) = (f64::MAX, f64::MIN);
    for e in entries {
        match e {
            AgentEntry::Tool { started_ms, ended_ms, .. } => {
                from = started_ms.map_or(from, |s| from.min(s));
                to = ended_ms.map_or(to, |s| to.max(s));
            }
            AgentEntry::Thought { started_ms: Some(s), .. } => from = from.min(*s),
            _ => {}
        }
    }
    (to >= from).then_some(to - from)
}

/// What the agent is doing, from the turn's latest entry.
pub fn activity(last: Option<&AgentEntry>) -> String {
    let word = match last {
        Some(AgentEntry::Thought { .. }) => "Thinking",
        Some(AgentEntry::Agent { .. }) => "Writing",
        Some(e @ AgentEntry::Tool { kind, command, .. }) if live_tool(e) => match kind.as_str() {
            "read" => "Reading",
            "edit" => "Editing",
            "delete" => "Deleting",
            "move" => "Moving files",
            "search" => "Searching",
            "fetch" => "Fetching",
            "think" => "Thinking",
            "execute" => {
                let program = command.as_deref().and_then(|c| c.split_whitespace().next()).map(|p| p.rsplit(['/', '\\']).next().unwrap_or(p));
                return program.filter(|p| p.len() < 30).map_or("Running a command…".into(), |p| format!("Running {p}…"));
            }
            _ => "Working",
        },
        Some(AgentEntry::Subagent { ended_ms: None, .. }) => "Running a subagent",
        _ => "Working",
    };
    format!("{word}…")
}

/// The first line of reasoning without its Markdown marks: what a folded thought was about.
pub fn preview(text: &str) -> String {
    let line = super::first_line(text);
    let line = line.trim_start_matches(['#', '-', ' ']);
    line.replace(['*', '`'], "").trim().to_string()
}

/// `text` with the paths below `cwd` made relative.
pub fn shorten(text: &str, cwd: &std::path::Path) -> String {
    let cwd = cwd.to_string_lossy();
    if cwd.len() < 3 {
        return text.to_string();
    }
    let slashes = cwd.replace('\\', "/");
    text.replace(&format!("{cwd}\\"), "").replace(&format!("{slashes}/"), "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_sends_as_the_settings_say() {
        use {SendKey::*, WhileRunning::*};
        assert_eq!(send_key(false, false, Enter, Queue), Some(false));
        assert_eq!(send_key(false, true, Enter, Queue), Some(true), "the other choice");
        assert_eq!(send_key(true, false, Enter, Queue), None, "a new line");
        assert_eq!(send_key(false, false, Enter, Steer), Some(true));
        assert_eq!(send_key(false, true, Enter, Steer), Some(false));
        assert_eq!(send_key(false, false, ModEnter, Queue), None);
        assert_eq!(send_key(false, true, ModEnter, Queue), Some(false));
        assert_eq!(send_key(true, true, ModEnter, Queue), Some(true));
    }

    #[test]
    fn runs_are_folded_and_summed_up() {
        let list: Vec<AgentEntry> = serde_json::from_value(serde_json::json!([
            { "type": "thought", "text": "**Plan** first\nmore", "startedMs": 1000.0 },
            { "type": "tool", "id": "a", "title": "Read a", "kind": "read", "status": "completed", "locations": ["a.py", "b.py"], "diffs": [], "startedMs": 2000.0, "endedMs": 4000.0 },
            { "type": "tool", "id": "b", "title": "pytest", "kind": "execute", "status": "completed", "locations": [], "diffs": [], "startedMs": 4000.0, "endedMs": 66000.0 },
            { "type": "tool", "id": "c", "title": "grep", "kind": "search", "status": "running", "locations": [], "diffs": [] },
            { "type": "agent", "text": "Done" },
            { "type": "thought", "text": "alone" },
        ]))
        .unwrap();
        assert_eq!(runs(list.iter()), [(0, 4)]);
        assert_eq!(work(list[..4].iter()).0, "Ran 1 command · Read 2 files · 1 other action");
        assert_eq!(duration(elapsed(list[..4].iter()).unwrap()), "1m 05s");
        assert_eq!(activity(list.get(3)), "Searching…");
        assert_eq!(preview("## **Plan** first\nmore"), "Plan first");
        assert_eq!(shorten("Read C:\\p\\a.py and C:/p/b.py", std::path::Path::new("C:\\p")), "Read a.py and b.py");
    }

    #[test]
    fn limits_and_costs_are_short() {
        let l = |w: &str| AgentLimit { window: w.into(), used_percent: 18.6, resets_ms: None };
        assert_eq!(limit(&l("five_hour")), "5h 19%");
        assert_eq!(limit(&l("Max · seven_day")), "Max 7d 19%");
        assert_eq!(cost(&AgentCost { amount: 1.234, currency: "USD".into() }), "$1.23");
    }
}
