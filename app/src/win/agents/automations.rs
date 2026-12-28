//! Agent Automations: tasks started on a schedule (hourly, daily, weekdays, chosen weekdays, a
//! 5-field cron expression with a time zone, or once at a given time) while the project is open
//! in Osiris. Definitions are `ide_agent::AgentAutomation`s kept in the project's agent store as
//! `automations.json`; the triggers and the portable `.automation.md` format come from
//! `ide_agent::automation`, so files exported here import into OpenIDEA and back.
//!
//! The scheduler is one sleeping tokio task on the hub's runtime: it wakes at the next due run
//! (at most every 30 s) and does nothing else. Runs missed while Osiris was closed are skipped,
//! not caught up, so a laptop waking in the morning doesn't start a pile of old runs.

use ide_agent::{
    AgentAutomation, AgentManager, AgentPrompt, AgentStatus, AgentTaskAutomation, AutomationContinuity,
    AutomationPermissionMode, AutomationTrigger, AutomationWorkspace, Isolation, NewAgentTask,
};
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub fn now_ms() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}

/// The automations of one project, saved on every change.
pub struct Automations {
    file: PathBuf,
    pub list: Mutex<Vec<AgentAutomation>>,
}

impl Automations {
    pub fn load(store_dir: &Path) -> Self {
        let file = store_dir.join("automations.json");
        let mut list: Vec<AgentAutomation> =
            std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        // A run missed while Osiris was closed keeps its time: `take_due` starts or skips it.
        let now = now_ms();
        for a in &mut list {
            if !a.enabled || a.next_run_ms.is_none_or(|t| t > now) {
                a.next_run_ms = next_run(a, now);
            }
        }
        Self { file, list: Mutex::new(list) }
    }

    fn save_locked(&self, list: &[AgentAutomation]) {
        if let Some(dir) = self.file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_vec_pretty(list) {
            let tmp = self.file.with_extension("json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, &self.file);
            }
        }
    }

    pub fn snapshot(&self) -> Vec<AgentAutomation> {
        self.list.lock().clone()
    }

    pub fn get(&self, id: &str) -> Option<AgentAutomation> {
        self.list.lock().iter().find(|a| a.id == id).cloned()
    }

    /// Adds or replaces `a` (by id) after checking its trigger.
    pub fn upsert(&self, mut a: AgentAutomation) -> Result<AgentAutomation, String> {
        let now = now_ms();
        a.name = a.name.trim().to_string();
        if a.name.is_empty() {
            return Err("Give the automation a name".into());
        }
        if a.prompt.text.trim().is_empty() {
            return Err("Describe what the agent should do".into());
        }
        a.trigger.next_run_after(now).map_err(|e| e.to_string())?;
        if let AutomationTrigger::OneShot { run_at_ms } = a.trigger
            && run_at_ms <= now
        {
            return Err("The time to run at has already passed".into());
        }
        a.updated_ms = now;
        a.next_run_ms = next_run(&a, now);
        let mut list = self.list.lock();
        match list.iter_mut().find(|x| x.id == a.id) {
            Some(x) => {
                a.created_ms = x.created_ms;
                a.run_count = x.run_count;
                a.last_task_id = x.last_task_id.clone();
                *x = a.clone();
            }
            None => {
                if a.id.is_empty() {
                    a.id = unique_id(&list, &a.name);
                }
                a.created_ms = now;
                list.push(a.clone());
            }
        }
        self.save_locked(&list);
        Ok(a)
    }

    pub fn remove(&self, id: &str) {
        let mut list = self.list.lock();
        list.retain(|a| a.id != id);
        self.save_locked(&list);
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) {
        let mut list = self.list.lock();
        if let Some(a) = list.iter_mut().find(|a| a.id == id) {
            a.enabled = enabled;
            a.paused_reason = None;
            a.updated_ms = now_ms();
            a.next_run_ms = next_run(a, now_ms());
        }
        self.save_locked(&list);
    }

    /// The automations due at `now`, marked as run (their next time moves on).
    pub fn take_due(&self, now: f64) -> Vec<AgentAutomation> {
        let mut list = self.list.lock();
        let mut due = Vec::new();
        let mut skipped = false;
        for a in list.iter_mut() {
            if !a.enabled || a.next_run_ms.is_none_or(|t| t > now) {
                continue;
            }
            let scheduled = a.next_run_ms;
            let expired = a.disable_after_ms.is_some_and(|t| t <= now);
            if expired || scheduled.is_some_and(|t| now - t > MISSED_MS) && skips_missed(a) {
                a.next_run_ms = next_run(a, now + 1000.0);
                a.enabled = a.next_run_ms.is_some();
                skipped = true;
                continue;
            }
            a.run_count += 1;
            a.updated_ms = now;
            a.next_run_ms = next_run(a, now + 1000.0);
            if matches!(a.trigger, AutomationTrigger::OneShot { .. }) || a.max_runs.is_some_and(|m| a.run_count >= m) {
                a.enabled = false;
                a.next_run_ms = None;
            }
            let mut fired = a.clone();
            fired.next_run_ms = scheduled;
            due.push(fired);
        }
        if skipped || !due.is_empty() {
            self.save_locked(&list);
        }
        due
    }

    /// Counts a run started by hand (Run Now).
    pub fn count_run(&self, id: &str) -> Option<AgentAutomation> {
        let mut list = self.list.lock();
        let a = list.iter_mut().find(|a| a.id == id)?;
        a.run_count += 1;
        a.updated_ms = now_ms();
        let a = a.clone();
        self.save_locked(&list);
        Some(a)
    }

    pub fn set_last_task(&self, id: &str, task: &str) {
        let mut list = self.list.lock();
        if let Some(a) = list.iter_mut().find(|a| a.id == id) {
            a.last_task_id = Some(task.to_string());
        }
        self.save_locked(&list);
    }

    /// When the scheduler should wake next.
    pub fn next_due(&self) -> Option<f64> {
        self.list.lock().iter().filter(|a| a.enabled).filter_map(|a| a.next_run_ms).reduce(f64::min)
    }
}

/// Later than this a run counts as missed, not merely late.
const MISSED_MS: f64 = 90_000.0;

fn skips_missed(a: &AgentAutomation) -> bool {
    use ide_core::settings::AutomationMisfirePolicy as P;
    let set = || ide_workspace::settings::SettingsStore::load(&crate::win::settings::form::config_dir(), None).effective().agents.automations.misfire_policy;
    a.misfire_policy.unwrap_or_else(set) == P::Skip
}

fn next_run(a: &AgentAutomation, now: f64) -> Option<f64> {
    if !a.enabled || a.disable_after_ms.is_some_and(|t| t <= now) {
        return None;
    }
    a.trigger.next_run_after(now).ok().flatten()
}

fn unique_id(list: &[AgentAutomation], name: &str) -> String {
    let base = ide_agent::slugify_id(name);
    let base = if base.is_empty() { "automation".to_string() } else { base };
    let mut id = base.clone();
    let mut n = 2;
    while list.iter().any(|a| a.id == id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// A new automation for `root` with the usual defaults (daily at 9:00, local time).
pub fn blank(root: &Path, provider: &str) -> AgentAutomation {
    AgentAutomation {
        id: String::new(),
        name: String::new(),
        enabled: true,
        prompt: AgentPrompt::default(),
        workspace: AutomationWorkspace::Project {
            root: ide_core::IpcPath(root.to_path_buf()),
            isolation: Isolation::Local,
            base: None,
            auto_clean_worktree: true,
        },
        continuity: AutomationContinuity::NewTask,
        last_task_id: None,
        provider: provider.to_string(),
        config: Vec::new(),
        permissions: AutomationPermissionMode::Default,
        mcp_overrides: Default::default(),
        skill_overrides: Default::default(),
        memory_overrides: None,
        trigger: AutomationTrigger::Daily { hour: 9, minute: 0, time_zone: "local".into() },
        allow_agent_schedule: false,
        misfire_policy: None,
        disable_after_ms: None,
        max_runs: None,
        next_run_ms: None,
        next_run_override_ms: None,
        next_prompt_override: None,
        paused_reason: None,
        run_count: 0,
        unread_runs: 0,
        created_ms: 0.0,
        updated_ms: 0.0,
    }
}

pub fn isolation_of(a: &AgentAutomation) -> Isolation {
    match &a.workspace {
        AutomationWorkspace::Project { isolation, .. } => *isolation,
        AutomationWorkspace::ChatOnly => Isolation::Local,
    }
}

pub fn set_isolation(a: &mut AgentAutomation, root: &Path, iso: Isolation) {
    a.workspace = AutomationWorkspace::Project {
        root: ide_core::IpcPath(root.to_path_buf()),
        isolation: iso,
        base: None,
        auto_clean_worktree: true,
    };
}

/// Starts one run of `a`: a new task, or the next turn of its last task when it continues
/// one. A run is skipped while the previous one is still working. Returns the task's id.
pub async fn fire(mgr: &Arc<AgentManager>, a: &AgentAutomation, manual: bool) -> Result<Option<String>, String> {
    if let Some(last) = &a.last_task_id
        && let Some(t) = mgr.task_snapshot(last)
    {
        if matches!(t.status, AgentStatus::Starting | AgentStatus::Running | AgentStatus::NeedsInput) {
            return Ok(None);
        }
        if a.continuity == AutomationContinuity::SameTask && t.status != AgentStatus::Archived {
            mgr.prompt(last, a.prompt.clone(), false).await.map_err(|e| e.to_string())?;
            return Ok(Some(last.clone()));
        }
    }
    let (root, isolation) = match &a.workspace {
        AutomationWorkspace::Project { root, isolation, .. } => (Some(root.clone()), *isolation),
        AutomationWorkspace::ChatOnly => (None, Isolation::Local),
    };
    let req = NewAgentTask {
        prompt: a.prompt.clone(),
        provider: a.provider.clone(),
        config: a.config.clone(),
        isolation,
        project_root: root,
        skill_overrides: a.skill_overrides.clone(),
        memory_overrides: a.memory_overrides.clone(),
        ..Default::default()
    };
    let meta = AgentTaskAutomation {
        automation_id: a.id.clone(),
        automation_name: a.name.clone(),
        run_id: format!("{}-{}", a.id, a.run_count),
        run_number: a.run_count,
        trigger_summary: if manual { "Run now".into() } else { a.trigger.summary() },
        permissions: Some(a.permissions),
        scheduled_for_ms: if manual { None } else { a.next_run_ms },
        catch_up: false,
    };
    let title = format!("{} #{}", a.name, a.run_count);
    let t = mgr.create_automated(req, title, meta).await.map_err(|e| e.to_string())?;
    Ok(Some(t.id))
}

/// "Every N minutes" as a trigger (cron for under an hour, hourly or every N hours above).
pub fn every_minutes(minutes: u64) -> AutomationTrigger {
    let tz = "local".to_string();
    match minutes {
        0..60 => AutomationTrigger::Cron { expression: format!("*/{} * * * *", minutes.max(1)), time_zone: tz },
        60 => AutomationTrigger::Hourly { minute: 0, time_zone: tz },
        m => AutomationTrigger::Cron { expression: format!("0 */{} * * *", (m / 60).clamp(1, 23)), time_zone: tz },
    }
}

/// A local "HH:MM" (or "H") as (hour, minute).
pub fn parse_hm(s: &str) -> Option<(u8, u8)> {
    let s = s.trim();
    let (h, m) = s.split_once(':').unwrap_or((s, "0"));
    let h: u8 = h.trim().parse().ok()?;
    let m: u8 = m.trim().parse().ok()?;
    (h < 24 && m < 60).then_some((h, m))
}

/// "dd/mm/yyyy HH:MM" or "yyyy-mm-dd HH:MM" in local time, as ms since the epoch.
pub fn parse_local_datetime(s: &str) -> Option<f64> {
    let s = s.trim();
    let (date, time) = s.split_once(' ').unwrap_or((s, "00:00"));
    let (h, mi) = parse_hm(time)?;
    let parts: Vec<&str> = date.split(['/', '-', '.']).collect();
    if parts.len() != 3 {
        return None;
    }
    let (y, mo, d): (i16, i8, i8) = if parts[0].len() == 4 {
        (parts[0].parse().ok()?, parts[1].parse().ok()?, parts[2].parse().ok()?)
    } else {
        (parts[2].parse().ok()?, parts[1].parse().ok()?, parts[0].parse().ok()?)
    };
    let dt = jiff::civil::date(y, mo, d).at(h as i8, mi as i8, 0, 0);
    let zoned = dt.to_zoned(jiff::tz::TimeZone::system()).ok()?;
    Some(zoned.timestamp().as_millisecond() as f64)
}

/// A timestamp as local "dd/mm HH:MM".
pub fn format_local(ms: f64) -> String {
    let Ok(ts) = jiff::Timestamp::from_millisecond(ms as i64) else { return String::new() };
    let z = ts.to_zoned(jiff::tz::TimeZone::system());
    format!("{:02}/{:02} {:02}:{:02}", z.day(), z.month(), z.hour(), z.minute())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auto(name: &str, trigger: AutomationTrigger) -> AgentAutomation {
        let mut a = blank(Path::new("C:/p"), "claude");
        a.name = name.into();
        a.prompt.text = "Review the open PRs".into();
        a.trigger = trigger;
        a
    }

    #[test]
    fn upsert_validates_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let store = Automations::load(dir.path());
        assert!(store.upsert(auto("", AutomationTrigger::Manual)).is_err());
        let bad = AutomationTrigger::Cron { expression: "not cron".into(), time_zone: "local".into() };
        assert!(store.upsert(auto("Bad", bad)).is_err());
        let a = store.upsert(auto("Báo cáo sáng", every_minutes(15))).unwrap();
        assert!(!a.id.is_empty());
        assert!(a.next_run_ms.is_some_and(|t| t > now_ms() && t <= now_ms() + 15.0 * 60_000.0 + 1000.0));
        let b = store.upsert(auto("Báo cáo sáng", AutomationTrigger::Manual)).unwrap();
        assert_ne!(a.id, b.id, "same name gets a unique id");
        assert!(b.next_run_ms.is_none(), "manual never runs by itself");
        // Saved and loaded again.
        let again = Automations::load(dir.path());
        assert_eq!(again.snapshot().len(), 2);
        again.remove(&b.id);
        assert_eq!(Automations::load(dir.path()).snapshot().len(), 1);
    }

    #[test]
    fn due_runs_move_on_and_one_shots_end() {
        let dir = tempfile::tempdir().unwrap();
        let store = Automations::load(dir.path());
        let soon = now_ms() + 60_000.0;
        let once = store.upsert(auto("Once", AutomationTrigger::OneShot { run_at_ms: soon })).unwrap();
        let every = store.upsert(auto("Every", every_minutes(5))).unwrap();
        assert!(store.take_due(now_ms()).is_empty());
        let later = soon + 10.0 * 60_000.0;
        let due = store.take_due(later);
        assert_eq!(due.len(), 2);
        let once = store.get(&once.id).unwrap();
        assert!(!once.enabled && once.next_run_ms.is_none());
        let every = store.get(&every.id).unwrap();
        assert!(every.next_run_ms.unwrap() > later);
        assert_eq!(every.run_count, 1);
        // Disabled automations don't run.
        store.set_enabled(&every.id, false);
        assert!(store.take_due(later + 3_600_000.0).is_empty());
        assert!(store.next_due().is_none());
    }

    #[test]
    fn past_one_shot_is_refused_and_times_parse() {
        let dir = tempfile::tempdir().unwrap();
        let store = Automations::load(dir.path());
        assert!(store.upsert(auto("Late", AutomationTrigger::OneShot { run_at_ms: now_ms() - 1000.0 })).is_err());
        assert_eq!(parse_hm("9:05"), Some((9, 5)));
        assert_eq!(parse_hm("23"), Some((23, 0)));
        assert_eq!(parse_hm("24:00"), None);
        let a = parse_local_datetime("25/12/2030 08:30").unwrap();
        let b = parse_local_datetime("2030-12-25 08:30").unwrap();
        assert_eq!(a, b);
        assert_eq!(format_local(a), "25/12 08:30");
        assert!(matches!(every_minutes(120), AutomationTrigger::Cron { ref expression, .. } if expression == "0 */2 * * *"));
    }
}
