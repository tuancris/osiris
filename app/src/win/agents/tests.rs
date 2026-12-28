//! The composer and the conversation with long text, and files an agent changes on disk.

use super::*;
use crate::win::search::tests::bench;
use std::path::Path;

const LONG: &str = "Bạn kiểm tra giúp mình module lương: khi nhân viên nghỉ phép nửa ngày thì công thức tính ngày công đang bị sai, nhớ xem cả file https://example.com/a/very/long/path/without/any/space/that/does/not/fit/on/a/single/row/of/the/composer/at/all/index.html rồi sửa lại cho đúng";

pub(super) fn git(dir: &Path, args: &[&str]) {
    let o = std::process::Command::new("git").current_dir(dir).args(["-c", "user.name=T", "-c", "user.email=t@e.org"]).args(args).output().unwrap();
    assert!(o.status.success(), "{args:?}: {} {}", o.status, String::from_utf8_lossy(&o.stderr));
}

pub(super) fn shot(a: &mut App, name: &str) {
    if let Some(d) = std::env::var_os("OSIRIS_SNAPSHOT_DIR") {
        std::fs::create_dir_all(&d).unwrap();
        a.snapshot(&Path::new(&d).join(name)).unwrap();
    }
}

pub(super) fn paint(a: &mut App) {
    a.hits.clear();
    a.paint();
}

pub(super) fn typed(a: &mut App, s: &str) {
    a.panel::<Agents, _>(Tool::Agents, |p, a| {
        for c in s.chars() {
            assert!(p.char(a, c));
        }
    });
}

/// The target's box, as the mouse finds it.
pub(super) fn rect(a: &mut App, f: impl Fn(&Target) -> bool) -> R {
    let id = a.panel::<Agents, _>(Tool::Agents, |p, _| p.targets.iter().position(&f).unwrap() as u32 + DYN).unwrap();
    a.hit_rect(hit(id))
}

pub(super) fn task(root: &Path, entries: serde_json::Value) -> hub::TaskView {
    let task = serde_json::from_value(serde_json::json!({
        "id": "t1", "title": "Sửa công thức ngày công", "provider": "claude", "previousAgents": [], "model": "Opus 5.6", "status": "ready",
        "isolation": "local", "cwd": root, "branch": null, "base": null, "baseCommit": null, "error": null, "createdMs": 1.0, "updatedMs": 1.0,
        "config": [], "commands": [], "usage": null, "queue": [], "pinned": false,
    }))
    .unwrap();
    let list: Vec<AgentEntry> = serde_json::from_value(entries).unwrap();
    hub::TaskView::for_test(task, list)
}

#[test]
fn long_chat_text_wraps() {
    let tmp = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("OSIRIS_AGENT_DATA", tmp.path().join("agents")) };
    let root = tmp.path().join("payroll");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.py"), "x = 1\n").unwrap();
    let mut b = bench(&root);
    let a = &mut b.a;
    new_task(a);
    paint(a);
    let empty = rect(a, |t| *t == Target::HomeInput);
    typed(a, LONG);
    paint(a);
    shot(a, "composer-long.png");
    let grown = rect(a, |t| *t == Target::HomeInput);
    assert!(grown.h > empty.h, "the box grows: {} → {}", empty.h, grown.h);
    a.panel::<Agents, _>(Tool::Agents, |p, a| {
        // Every row fits, and together they are the whole text.
        assert!(p.home.rows.len() >= 4);
        for &(s, e) in &p.home.rows {
            assert!(a.gfx.measure(p.home.text[s..e].trim_end(), Font::Ui13) <= grown.w - 16.0);
        }
        // Up moves one row, not to the start of the text; a click lands in its row.
        assert_eq!(p.home.caret, LONG.len());
        assert!(p.key(a, VK_UP.0, &Mods { ctrl: false, shift: false, alt: false }));
        let rows = p.home.rows.clone();
        let (s, e) = rows[rows.len() - 2];
        assert!((s..=e).contains(&p.home.caret));
        let i = p.targets.iter().position(|t| *t == Target::HomeInput).unwrap() as u32 + DYN;
        p.click(a, i, grown.x + 10.0, grown.y + 34.0, 1);
        assert_eq!(p.home.caret, rows[1].0);
        // Dragging selects across rows.
        p.drag(a, grown.x + 10.0, grown.y + 54.0);
        assert_eq!(p.home.selection(), (rows[1].0, rows[2].0));
    });
    // A very long text stops growing and scrolls to the caret; the wheel scrolls back.
    for _ in 0..12 {
        typed(a, LONG);
    }
    paint(a);
    let full = rect(a, |t| *t == Target::HomeInput);
    let bar = rect(a, |t| *t == Target::Plus);
    assert!(bar.b() <= a.height && full.b() <= bar.y + 2.0, "the toolbar stays visible below the text");
    a.panel::<Agents, _>(Tool::Agents, |p, a| {
        assert!(p.home.scroll_y > 0.0);
        p.wheel(a, full.x + 20.0, full.y + 20.0, -500.0);
        assert_eq!(p.home.scroll_y, 0.0);
    });
    paint(a);
    a.panel::<Agents, _>(Tool::Agents, |p, _| assert_eq!(p.home.scroll_y, 0.0, "painting keeps the place"));

    // The conversation.
    let hub = hub::existing().unwrap();
    let reply = format!(
        "Mình đã sửa xong.\nDòng này nằm riêng.\n\n- {LONG}\n- Mục ngắn\n\n| File | Thay đổi | Ghi chú |\n|---|---|---|\n| `models/hr_payslip.py` | {LONG} | Đã test |\n| `views/a.xml` | Không đổi | |\n\n```python\nraise UserError(\"một dòng code rất dài {LONG}\")\n```"
    );
    let view = task(&root, serde_json::json!([
        { "type": "user", "text": format!("Ngắn\n{LONG}"), "attachments": [], "images": [] },
        { "type": "plan", "items": [{ "content": "Đọc code", "status": "completed" }, { "content": LONG, "status": "in_progress" }, { "content": "Chạy test", "status": "pending" }] },
        { "type": "tool", "id": "x", "title": "Run tests", "kind": "execute", "status": "completed", "locations": [], "output": "ok", "diffs": [], "command": format!("python -m pytest \\\n  {LONG}") },
        { "type": "permission", "id": 7, "title": "Chạy lệnh?", "command": format!("git add -A\n{LONG}"), "chosen": null, "options": [
            { "id": "a", "name": "Yes, and don't ask again for git commands in this project", "kind": "always" },
            { "id": "b", "name": "Yes, allow this command only once in this session", "kind": "once" },
            { "id": "c", "name": "No, and tell the agent what to do differently instead", "kind": "reject_once" } ] },
        { "type": "agent", "text": reply },
    ]));
    hub.store.lock().tasks.insert(0, view);
    open_page(a, "agent:t1".into());
    a.panel::<Agents, _>(Tool::Agents, |p, _| {
        let s = p.session("t1");
        s.expanded.insert(2, true);
        s.follow = false;
    });
    paint(a);
    shot(a, "chat-top.png");
    let w = a.panel::<Agents, _>(Tool::Agents, |p, a| {
        let options: Vec<R> = p.targets.iter().enumerate().filter(|(_, t)| matches!(t, Target::Permission(..))).map(|(i, _)| a.hit_rect(hit(DYN + i as u32))).collect();
        assert_eq!(options.len(), 3);
        let r = p.sessions["t1"].rects[3].1;
        assert!(options.iter().all(|o| o.r() <= r.r() && o.b() <= r.b()), "options stay in the card");
        assert!(options.iter().any(|o| o.y > options[0].y), "and take a second row");
        r.w
    }).unwrap();
    // The reply's blocks are no wider than the column; the table's long cell wraps.
    let r = md::render(&a.gfx, &md::keep_breaks(&reply), w, true);
    assert!(r.blocks[0].text.contains('\n'), "line ends are kept");
    let table = r.blocks.iter().find(|b| b.kind == md::Kind::Table).unwrap();
    assert!(table.h > 100.0, "the long cell wraps");
    typed(a, LONG);
    // Back to the newest message.
    let latest = a.panel::<Agents, _>(Tool::Agents, |p, _| p.targets.iter().position(|t| *t == Target::ToLatest).unwrap() as u32 + DYN).unwrap();
    a.panel::<Agents, _>(Tool::Agents, |p, a| p.click(a, latest, 0.0, 0.0, 1));
    paint(a);
    shot(a, "chat-bottom.png");
    let (field, send) = (rect(a, |t| *t == Target::SessionInput), rect(a, |t| *t == Target::Send));
    assert!(field.h > 60.0 && field.b() <= send.y + 2.0 && send.b() <= a.height);
    // Select text with the mouse, from the first line of the reply into its list, and copy it.
    a.panel::<Agents, _>(Tool::Agents, |p, a| {
        let stream = p.targets.iter().position(|t| *t == Target::Stream).unwrap() as u32 + DYN;
        let &(i, x, y) = p.sessions["t1"].origins.last().unwrap();
        assert_eq!(i, 4);
        p.session("t1").input.take();
        p.click(a, stream, x, y + 5.0, 1);
        p.drag(a, x + 5000.0, y + 28.0);
        let ctrl_c = Mods { ctrl: true, shift: false, alt: false };
        assert!(p.key(a, VK_C.0, &ctrl_c));
        assert_eq!(crate::win::sys::clipboard_get(a.hwnd).unwrap(), "Mình đã sửa xong.\nDòng này nằm riêng.");
        p.click(a, stream, x + 14.0, y + 5.0, 2);
        assert_eq!(p.selected_text("t1").unwrap(), "Mình");
        p.click(a, stream, x + 14.0, y + 5.0, 3);
        p.drag(a, x, y + 2000.0);
        let code = p.targets.iter().find_map(|t| if let Target::CopyCode(c) = t && c.starts_with("raise") { Some(c.clone()) } else { None }).unwrap();
        assert!(code.ends_with("\")"));
        let r = &p.sessions["t1"].layouts[&4].3;
        assert!(r.blocks.iter().any(|b| !b.syntax.is_empty()), "code has colours");
        p.click(a, stream, x, y + 5.0, 1);
        p.drag(a, x + 200.0, y + 200.0);
    });
    // Messages waiting for the turn to end are listed with their actions.
    {
        let mut st = hub.store.lock();
        let t = st.tasks.iter_mut().find(|t| t.task.id == "t1").unwrap();
        for k in 0..2 {
            t.task.queue.push(ide_agent::AgentQueued { id: format!("q{k}"), prompt: ide_agent::AgentPrompt { text: format!("Tiếp theo {k}: {LONG}"), ..Default::default() }, scheduled: None });
        }
    }
    paint(a);
    shot(a, "chat-queue.png");
    a.panel::<Agents, _>(Tool::Agents, |p, _| {
        for t in [Target::QueueNow("q0".into()), Target::QueueEdit("q1".into()), Target::QueueDrop("q1".into())] {
            assert!(p.targets.contains(&t), "{t:?}");
        }
    });
    hub.mgr.shutdown();
    hub::shutdown();
}

/// What the user sees while an agent works: colours, tree, open file and Go to File follow
/// without the Commit window and without coming back to the app.
#[test]
fn files_changed_outside_show_at_once() {
    let tmp = tempfile::tempdir().unwrap();
    let root = crate::win::app::dunce_canonical(tmp.path()).join("payroll");
    std::fs::create_dir_all(root.join("models")).unwrap();
    let (a_py, b_py) = (root.join("a.py"), root.join("models").join("b.py"));
    std::fs::write(&a_py, "x = 1\n").unwrap();
    std::fs::write(&b_py, "y = 1\n").unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "core.autocrlf", "false"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "init"]);
    let mut b = bench(&root);
    let until = |b: &mut crate::win::search::tests::Bench, what: &str, f: &dyn Fn(&App) -> bool| {
        let t = std::time::Instant::now();
        while !f(&b.a) {
            assert!(t.elapsed().as_secs() < 20, "timed out: {what}");
            b.poll();
            b.a.poll_disk();
            crate::win::fs_watch::poll(&mut b.a);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        eprintln!("{what}: {} ms", t.elapsed().as_millis());
    };
    until(&mut b, "status", &|a| !a.files.lock().is_empty() && a.branch.as_deref() == Some("main"));
    b.a.files_ready = true; // The window procedure's part.
    until(&mut b, "watching", &|_| crate::win::fs_watch::ready());
    assert_ne!(b.a.left_tool, Some(Tool::Commit));
    b.a.open_file(&a_py);
    assert!(b.a.git_colors.is_empty());

    std::fs::write(&a_py, "x = 2\nz = 3\n").unwrap();
    until(&mut b, "modified", &|a| a.git_colors.contains_key(&a_py));
    let modified = b.a.git_colors[&a_py];
    until(&mut b, "editor", &|a| a.docs.iter().any(|d| d.doc.rope.to_string().contains("z = 3")));

    let new = root.join("new_wizard.py");
    std::fs::write(&new, "").unwrap();
    until(&mut b, "added", &|a| a.git_colors.get(&new).is_some_and(|c| *c != modified) && a.rows.iter().any(|r| r.path == new) && a.files.lock().contains(&new));
    paint(&mut b.a);
    shot(&mut b.a, "colors.png");

    std::fs::remove_file(&new).unwrap();
    until(&mut b, "deleted", &|a| !a.git_colors.contains_key(&new) && !a.rows.iter().any(|r| r.path == new) && !a.files.lock().contains(&new));

    git(&root, &["checkout", "-qb", "feature"]);
    until(&mut b, "branch", &|a| a.branch.as_deref() == Some("feature"));
    git(&root, &["commit", "-qam", "done"]);
    until(&mut b, "committed", &|a| a.git_colors.is_empty());

    // Quiet afterwards: reading the status must not cause the next one.
    std::thread::sleep(std::time::Duration::from_millis(800));
    crate::win::fs_watch::poll(&mut b.a);
    std::thread::sleep(std::time::Duration::from_millis(800));
    b.poll();
    std::thread::sleep(std::time::Duration::from_millis(800));
    assert!(!crate::win::fs_watch::pending(), "no refresh loop");
    crate::win::fs_watch::stop();
}
