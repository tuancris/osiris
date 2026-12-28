//! The conversation with a local fake agent (`chat_fixture.py`): changed files of a turn,
//! questions, sending while it works, command rules; and what Settings › Agents changes.

use super::tests::{git, paint, rect, shot, task, typed};
use super::*;
use crate::win::search::tests::{Bench, bench};
use ide_core::settings::{SendKey, ThinkingDisplay, ToolCallDisplay, WhileRunning};
use std::path::Path;

fn click(b: &mut Bench, f: impl Fn(&Target) -> bool) {
    paint(&mut b.a);
    let r = rect(&mut b.a, &f);
    let at = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let h = b.a.hit_at(at.0, at.1).expect("something under the pointer");
    let Hit::Panel(_, id) = h else { panic!("{h:?} covers the target") };
    b.a.panel::<Agents, _>(Tool::Agents, |p, a| {
        assert!(p.target_of(id).is_some_and(|t| f(&t)), "covered by {:?}", p.target_of(id));
        p.click(a, id, at.0, at.1, 1);
    });
}

fn wait(b: &mut Bench, id: &str, what: &str, f: impl Fn(&hub::TaskView) -> bool) {
    let hub = hub::existing().unwrap();
    let t0 = Instant::now();
    loop {
        b.poll();
        let (ok, now) = {
            let s = hub.store.lock();
            let v = s.task(id);
            (v.is_some_and(&f), v.map(|v| format!("{:?} {:?} {:#?}", v.task.status, v.task.error, v.entries)))
        };
        if ok {
            return;
        }
        assert!(t0.elapsed().as_secs() < 40, "{what}: {now:?} {:?}", b.a.notices.iter().map(|n| &n.body).collect::<Vec<_>>());
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn idle(v: &hub::TaskView) -> bool {
    v.task.status == AgentStatus::Ready && v.task.queue.is_empty()
}

fn replies(v: &hub::TaskView) -> String {
    v.entries.iter().filter_map(|e| if let AgentEntry::Agent { text, .. } = &**e { Some(text.as_str()) } else { None }).collect::<Vec<_>>().join("\n")
}

fn with<T>(a: &mut App, f: impl FnOnce(&mut Agents, &mut App) -> T) -> T {
    a.panel::<Agents, _>(Tool::Agents, f).unwrap()
}

fn texts(id: &str, f: impl Fn(&AgentEntry) -> bool) -> usize {
    hub::existing().unwrap().store.lock().task(id).unwrap().entries.iter().filter(|e| f(e)).count()
}

#[test]
#[ignore = "starts a Python agent process and git"]
fn chat_with_fake_agent() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    unsafe { std::env::set_var("OSIRIS_AGENT_DATA", &data) };
    let root = tmp.path().join("dự án");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(data.join("agents/custom")).unwrap();
    let script = tmp.path().join("chat_fixture.py");
    std::fs::write(&script, include_str!("chat_fixture.py")).unwrap();
    std::fs::write(data.join("agents/custom/chat-test.toml"), format!("name='Chat Test'\ncommand='python'\nargs=['-u','{}']\n", script.display())).unwrap();
    std::fs::write(root.join("a.py"), "one = 1\ntwo = 2\n").unwrap();
    std::fs::write(root.join("c.txt"), "bye\n").unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "core.autocrlf", "false"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "init"]);
    // Command rules, as Settings › Agents › Permissions stores them.
    let config = crate::win::settings::form::config_dir();
    let mut store = ide_workspace::settings::SettingsStore::load(&config, None);
    let global = ide_workspace::settings::SettingsScope::Global;
    store.set(global, "agentSecurity.blockedCommands", serde_json::json!(["rm -rf *"])).unwrap();
    store.set(global, "agentSecurity.allowedCommands", serde_json::json!(["cargo test"])).unwrap();
    store.set(global, "agents.newTaskApprovals", "ask".into()).unwrap();

    let mut b = bench(&root);
    b.a.active_window = true;
    new_task(&mut b.a);
    let hub = with(&mut b.a, |p, a| p.hub(a)).unwrap();
    let t0 = Instant::now();
    while !hub.store.lock().providers.iter().any(|p| p.id == "chat-test") {
        assert!(t0.elapsed().as_secs() < 30);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    hub.start(77, ide_agent::NewAgentTask { prompt: ide_agent::AgentPrompt { text: "Please edit files".into(), ..Default::default() }, provider: "chat-test".into(), ..Default::default() });
    let id = loop {
        if let Some(r) = hub.store.lock().started.remove(&77) {
            break r.unwrap();
        }
        assert!(t0.elapsed().as_secs() < 60);
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    open_page(&mut b.a, format!("agent:{id}"));

    // The turn's files, with counts, under its message.
    wait(&mut b, &id, "first turn", |v| idle(v) && v.entries.iter().any(|e| matches!(&**e, AgentEntry::User { turn_summary: Some(s), .. } if (s.files, s.added, s.removed) == (3, 4, 2))));
    paint(&mut b.a);
    shot(&mut b.a, "agent-turn.png");
    assert_eq!(texts(&id, |e| matches!(e, AgentEntry::Notice { title, .. } if title == "Context compacted")), 1);
    // A folded run of tool calls opens.
    let folded = with(&mut b.a, |p, _| p.targets.iter().filter(|t| matches!(t, Target::Expand(_))).count());
    click(&mut b, |t| matches!(t, Target::Run(_)));
    paint(&mut b.a);
    assert!(with(&mut b.a, |p, _| p.targets.iter().filter(|t| matches!(t, Target::Expand(_))).count()) > folded);
    shot(&mut b.a, "agent-run-open.png");

    typed(&mut b.a, "second change");
    b.key("enter");
    wait(&mut b, &id, "second turn", |v| idle(v) && replies(v).contains("One more line"));
    wait(&mut b, &id, "second summary", |v| v.entries.iter().filter(|e| matches!(&***e, AgentEntry::User { turn_summary: Some(_), .. })).count() == 2);

    // Turn 1 lists its three files; its diff ends where turn 2 began.
    let listed = |b: &mut Bench, id: &str| {
        let t0 = Instant::now();
        loop {
            b.poll();
            paint(&mut b.a);
            if with(&mut b.a, |p, _| p.sessions[id].files.is_some()) {
                break;
            }
            assert!(t0.elapsed().as_secs() < 20);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        with(&mut b.a, |p, _| p.sessions[id].files.clone()).unwrap().unwrap()
    };
    with(&mut b.a, |p, _| {
        let s = p.session(&id);
        (s.follow, s.scroll) = (false, 0.0);
    });
    click(&mut b, |t| *t == Target::TurnChanges(0));
    let files = listed(&mut b, &id);
    assert_eq!(files.len(), 3);
    shot(&mut b.a, "agent-changes-turn1.png");
    assert!(!with(&mut b.a, |p, _| p.targets.iter().any(|t| matches!(t, Target::Rollback(_)))), "an earlier turn can't be rolled back alone");
    let docs = b.a.docs.len();
    click(&mut b, |t| matches!(t, Target::ChangeFile(p) if p.ends_with("a.py")));
    let t0 = Instant::now();
    while b.a.docs.len() == docs {
        b.poll();
        assert!(t0.elapsed().as_secs() < 20, "the diff opens");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    paint(&mut b.a);
    shot(&mut b.a, "agent-turn-diff.png");
    open_page(&mut b.a, format!("agent:{id}"));

    // The last turn's changes go back: only the second line disappears.
    click(&mut b, |t| *t == Target::ChangesOf(Some(1)));
    assert_eq!(listed(&mut b, &id).len(), 1);
    click(&mut b, |t| matches!(t, Target::Rollback(Some(_))));
    paint(&mut b.a);
    shot(&mut b.a, "agent-rollback.png");
    b.key("enter");
    let t0 = Instant::now();
    while std::fs::read_to_string(root.join("a.py")).unwrap().contains("again") {
        b.poll();
        assert!(t0.elapsed().as_secs() < 20, "rolled back");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(std::fs::read_to_string(root.join("a.py")).unwrap(), "uno = 1\ntwo = 2\nlast = 9\n");
    b.poll();
    paint(&mut b.a);
    click(&mut b, |t| *t == Target::Changes);

    // Questions: an option by key, several by mouse, and one typed.
    with(&mut b.a, |p, _| (p.field, p.session(&id).follow) = (Some(id.clone()), true));
    typed(&mut b.a, "question time");
    b.key("enter");
    wait(&mut b, &id, "asked", |v| v.task.status == AgentStatus::NeedsInput);
    paint(&mut b.a);
    shot(&mut b.a, "agent-question.png");
    let i = with(&mut b.a, |p, _| p.asking(&id)).unwrap();
    typed(&mut b.a, "2");
    click(&mut b, |t| *t == Target::Ask(i, 1, 0));
    click(&mut b, |t| *t == Target::Ask(i, 1, 3));
    typed(&mut b.a, "Tests ✓");
    paint(&mut b.a);
    shot(&mut b.a, "agent-question-answered.png");
    click(&mut b, |t| *t == Target::AskSubmit(i));
    wait(&mut b, &id, "answered", |v| idle(v) && replies(v).contains("got "));
    let got = replies(hub.store.lock().task(&id).unwrap());
    for want in ["SQLite", "API", "Tests"] {
        assert!(got.contains(want), "{want} in {got}");
    }
    assert!(!got.contains("PostgreSQL"));
    paint(&mut b.a);
    shot(&mut b.a, "agent-question-done.png");

    // Command rules answer without asking; others ask.
    for (cmd, answer) in [("rm -rf build", "answer no"), ("cargo test --all", "answer yes")] {
        typed(&mut b.a, &format!("run command {cmd}"));
        b.key("enter");
        wait(&mut b, &id, cmd, |v| idle(v) && v.entries.last().is_some_and(|e| matches!(&**e, AgentEntry::Agent { text, .. } if text == answer)));
    }
    typed(&mut b.a, "run command git push");
    b.key("enter");
    wait(&mut b, &id, "asks", |v| v.task.status == AgentStatus::NeedsInput);
    paint(&mut b.a);
    shot(&mut b.a, "agent-permission.png");
    click(&mut b, |t| matches!(t, Target::Permission(_, o) if o == "no"));
    wait(&mut b, &id, "rejected", |v| idle(v) && replies(v).matches("answer no").count() == 2);

    // While a turn runs a message waits, and the window asks before closing.
    typed(&mut b.a, "wait for go");
    b.key("enter");
    wait(&mut b, &id, "working", |v| busy(v.task.status) && replies(v).contains("Working on it"));
    typed(&mut b.a, "next");
    b.key("enter");
    wait(&mut b, &id, "queued", |v| v.task.queue.len() == 1);
    assert!(running_question().unwrap().contains("still running"));
    paint(&mut b.a);
    shot(&mut b.a, "agent-working.png");
    // The end of a turn is told while the user looks elsewhere.
    b.a.active_window = false;
    let before = b.a.notices.len();
    std::fs::write(root.join("go"), "").unwrap();
    wait(&mut b, &id, "the queue runs", |v| idle(v) && replies(v).contains("echo next"));
    b.poll();
    assert!(b.a.notices[before..].iter().any(|n| n.body == "The agent is done." && !n.actions.is_empty()));
    assert!(running_question().is_none());
    assert!(alerts::SENT.with_borrow(|s| !s.is_empty()));
    b.a.active_window = true;

    // Roll Back to Here on the first message: files and conversation as before it.
    with(&mut b.a, |p, _| {
        let s = p.session(&id);
        (s.follow, s.scroll) = (false, 0.0);
    });
    click(&mut b, |t| *t == Target::RollBackTo(0));
    b.key("enter");
    let t0 = Instant::now();
    while with(&mut b.a, |p, _| p.sessions[&id].input.text != "Please edit files") {
        b.poll();
        assert!(t0.elapsed().as_secs() < 20, "{:?}", b.a.notices.last().map(|n| &n.body));
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(std::fs::read_to_string(root.join("a.py")).unwrap(), "one = 1\ntwo = 2\n");
    assert!(root.join("c.txt").exists() && !root.join("new.txt").exists());
    hub.mgr.shutdown();
    hub::shutdown();
}

fn set(f: impl FnOnce(&mut ide_core::settings::Settings)) {
    let mut o = (*crate::state::options()).clone();
    f(&mut o);
    crate::state::install_options(o);
}

/// Every option of Settings › Agents › General changes what is painted or what a key does.
#[test]
fn chat_options_apply() {
    let tmp = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("OSIRIS_AGENT_DATA", tmp.path().join("agents")) };
    let root = tmp.path().join("shop");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.py"), "x = 1\n").unwrap();
    let mut b = bench(&root);
    new_task(&mut b.a);
    paint(&mut b.a);
    let hub = hub::existing().unwrap();
    let tool = |id: &str, kind: &str, title: &str| serde_json::json!({ "type": "tool", "id": id, "title": title, "kind": kind, "status": "completed", "locations": [], "output": "line 1\nline 2\nline 3", "diffs": [], "command": null });
    let mut view = task(&root, serde_json::json!([
        { "type": "user", "text": "Look at the shop", "attachments": [], "images": [] },
        { "type": "thought", "text": "First the models, then the views." },
        tool("1", "read", "Read a.py"), tool("2", "search", "Search for price"), tool("3", "execute", "Run tests"),
        { "type": "agent", "text": "All good.\n\n```python\nprice = 1\n```\n\nMore about `price`." },
        { "type": "error", "message": "The connection dropped" },
        { "type": "user", "text": "Go on", "attachments": [], "images": [] },
        { "type": "agent", "text": "Done." },
    ]));
    view.task.usage = Some(serde_json::from_value(serde_json::json!({ "used": 150000, "size": 200000, "cost": { "amount": 1.5, "currency": "USD" } })).unwrap());
    {
        let mut s = hub.store.lock();
        s.tasks.insert(0, view);
        s.limits.insert("claude".into(), serde_json::from_value(serde_json::json!([{ "window": "five_hour", "usedPercent": 92.0, "resetsMs": null }])).unwrap());
    }
    open_page(&mut b.a, "agent:t1".into());
    paint(&mut b.a);
    shot(&mut b.a, "options-default.png");
    let heights = |a: &mut App| {
        paint(a);
        with(a, |p, _| p.sessions["t1"].heights.iter().map(|h| h.2).collect::<Vec<_>>())
    };
    let count = |a: &mut App, f: fn(&Target) -> bool| {
        paint(a);
        with(a, |p, _| p.targets.iter().filter(|t| f(t)).count())
    };
    let base = heights(&mut b.a);
    // Grouped ↔ one per line.
    assert_eq!(count(&mut b.a, |t| matches!(t, Target::Run(_))), 1);
    set(|o| o.agents.tool_calls = ToolCallDisplay::Each);
    assert_eq!(count(&mut b.a, |t| matches!(t, Target::Run(_))), 0);
    let each = heights(&mut b.a);
    // Output without opening it; reasoning open.
    set(|o| o.agents.expand_tool_output = true);
    assert!(heights(&mut b.a)[4] > each[4]);
    set(|o| (o.agents.expand_tool_output, o.agents.thinking) = (false, ThinkingDisplay::Expanded));
    let open = heights(&mut b.a);
    assert!(open[1] > each[1] && open[4] == each[4]);
    shot(&mut b.a, "options-each.png");
    set(|o| o.agents.thinking = ThinkingDisplay::Collapsed);
    assert_eq!(heights(&mut b.a)[1], each[1]);
    // Fonts.
    set(|o| (o.agents.chat_use_ui_font, o.agents.chat_font_family, o.agents.chat_font_size) = (false, "Georgia".into(), 20));
    assert!(heights(&mut b.a)[8] > base[8]);
    let prose = heights(&mut b.a)[5];
    set(|o| (o.agents.code_use_default_font, o.agents.code_font_family, o.agents.code_font_size) = (false, "Consolas".into(), 28));
    assert!(heights(&mut b.a)[5] > prose);
    shot(&mut b.a, "options-fonts.png");
    set(|o| (o.agents.code_use_default_font, o.agents.chat_use_ui_font) = (true, true));
    assert_eq!(heights(&mut b.a)[8], base[8]);
    // Width.
    let narrow = rect(&mut b.a, |t| *t == Target::SessionInput).w;
    set(|o| o.agents.fit_window_width = true);
    paint(&mut b.a);
    assert!(rect(&mut b.a, |t| *t == Target::SessionInput).w > narrow + 100.0);
    set(|o| (o.agents.fit_window_width, o.agents.show_cost) = (false, true));
    paint(&mut b.a);
    shot(&mut b.a, "options-header.png");
    // Keys: what sends, and what makes a new line.
    let text = |b: &mut Bench| with(&mut b.a, |p, _| p.sessions["t1"].input.text.clone());
    set(|o| (o.agents.send_with, o.agents.while_running) = (SendKey::ModEnter, WhileRunning::Queue));
    typed(&mut b.a, "one");
    b.key("enter");
    typed(&mut b.a, "two");
    assert_eq!(text(&mut b), "one\ntwo");
    b.key("ctrl+enter");
    assert_eq!(text(&mut b), "", "sent");
    set(|o| o.agents.send_with = SendKey::Enter);
    typed(&mut b.a, "one");
    b.key("shift+enter");
    assert_eq!(text(&mut b), "one\n");
    b.key("enter");
    assert_eq!(text(&mut b), "");
    // Closing with a task at work.
    hub.store.lock().tasks[0].task.status = AgentStatus::Working;
    assert!(running_question().unwrap().contains("Sửa công thức"));
    paint(&mut b.a);
    shot(&mut b.a, "options-working.png");
    set(|o| o.agents.confirm_terminate_on_close = false);
    assert!(running_question().is_none());
    hub.mgr.shutdown();
    hub::shutdown();
}

/// Settings › Notifications: sound, system notifications and finished terminal commands.
#[test]
fn notification_options_apply() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.py"), "x = 1\n").unwrap();
    let mut b = bench(tmp.path());
    let sent = || alerts::SENT.with_borrow_mut(std::mem::take);
    let notice = |b: &mut Bench| b.a.notice("Build done", "3 s", 0, vec![]);
    set(|o| (o.notifications.sound, o.notifications.system_notifications) = (false, true));
    sent();
    b.a.active_window = true;
    notice(&mut b);
    assert!(sent().is_empty(), "the balloon is enough in the active window");
    b.a.active_window = false;
    notice(&mut b);
    assert_eq!(sent(), ["Build done"]);
    set(|o| (o.notifications.sound, o.notifications.system_notifications) = (true, false));
    notice(&mut b);
    assert_eq!(sent(), ["sound"]);

    let s = std::time::Duration::from_secs;
    set(|o| (o.notifications.terminal_completion, o.notifications.terminal_threshold_seconds) = ("longRunning".into(), 10));
    assert!(alerts::command_done("Local", 0, s(9)).is_none());
    assert_eq!(alerts::command_done("Local", 0, s(11)).unwrap().0, "Command finished");
    assert_eq!(alerts::command_done("Local", 2, s(11)).unwrap().0, "Command failed with exit code 2");
    assert!(alerts::command_done("Local", 130, s(60)).is_none(), "stopped with Ctrl+C");
    set(|o| o.notifications.terminal_completion = "all".into());
    assert!(alerts::command_done("Local", 0, s(1)).is_some());
    set(|o| o.notifications.terminal_completion = "off".into());
    assert!(alerts::command_done("Local", 1, s(100)).is_none());
}

/// Runs missed while Osiris was closed run once or not at all.
#[test]
fn missed_automation_runs() {
    use ide_core::settings::AutomationMisfirePolicy as P;
    let tmp = tempfile::tempdir().unwrap();
    let root: &Path = tmp.path();
    for (policy, runs) in [(P::RunOnce, 1), (P::Skip, 0)] {
        let dir = root.join(format!("{policy:?}"));
        let autos = automations::Automations::load(&dir);
        let mut a = automations::blank(root, "claude");
        (a.name, a.prompt.text, a.trigger, a.misfire_policy) = ("Nightly".into(), "Check".into(), automations::every_minutes(30), Some(policy));
        let id = autos.upsert(a).unwrap().id;
        let now = automations::now_ms();
        autos.list.lock()[0].next_run_ms = Some(now - 5.0 * 3_600_000.0);
        autos.set_last_task(&id, "t"); // saves
        let again = automations::Automations::load(&dir);
        assert_eq!(again.take_due(now).len(), runs, "{policy:?}");
        assert!(again.take_due(now).is_empty(), "coalesced");
        let a = again.get(&id).unwrap();
        assert!(a.enabled && a.next_run_ms.unwrap() > now);
    }
}
