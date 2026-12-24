//! Annotations and Local History on real files and a real repository.

use super::*;
use crate::win::{app::{Focus, Tool}, gfx, vcs::{self, blame, log::LogView}};
use windows::{
    Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

fn with(f: impl FnOnce(&mut App)) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris history test"), WS_POPUP, 0, 0, 1440, 900, None, None, None, None).unwrap();
        let mut a = App::new(h, gfx::Gfx::new(h, 96.).unwrap(), true);
        (a.width, a.height) = (1440., 900.);
        f(&mut a);
        let _ = DestroyWindow(h);
    }
}

fn shot(a: &mut App, name: &str) {
    a.paint();
    if let Some(d) = std::env::var_os("OSIRIS_SNAPSHOT_DIR") {
        std::fs::create_dir_all(&d).unwrap();
        a.snapshot(&Path::new(&d).join(name)).unwrap();
    }
}

/// Paints too: the blame is kept up to date by painting.
fn wait(a: &mut App, what: &str, mut ok: impl FnMut(&mut App) -> bool) {
    let t = std::time::Instant::now();
    while !ok(a) {
        assert!(t.elapsed().as_secs() < 40, "timed out: {what}");
        std::thread::sleep(std::time::Duration::from_millis(15));
        a.poll_panels();
        crate::win::refactor::poll(a);
        a.paint();
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = vcs::git::command(dir, args).output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn commit(d: &Path, who: &str, date: &str, msg: &str) -> String {
    git(d, &["add", "-A"]);
    let o = vcs::git::command(d, &["-c", &format!("user.name={who}"), "-c", "user.email=dev@example.com", "commit", "-q", "-m", msg])
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    git(d, &["rev-parse", "HEAD"])
}

const FIRST: &str = "class Order:\n    rate = 10\n\n    def confirm(self):\n        return True\n\n    def cancel(self):\n        pass\n";

/// `order.py` renamed from `old.py`, three commits by two authors.
fn project() -> (tempfile::TempDir, PathBuf, [String; 3]) {
    let t = tempfile::tempdir().unwrap();
    let d = t.path().join("shop");
    std::fs::create_dir_all(&d).unwrap();
    for a in [&["init", "-q", "-b", "main"][..], &["config", "core.autocrlf", "false"]] {
        git(&d, a);
    }
    std::fs::write(d.join("old.py"), FIRST).unwrap();
    let one = commit(&d, "Lan Tran", "2024-03-01T10:00:00Z", "Add orders");
    git(&d, &["mv", "old.py", "order.py"]);
    let two = commit(&d, "Lan Tran", "2024-05-10T10:00:00Z", "Rename the module");
    std::fs::write(d.join("order.py"), FIRST.replace("return True", "return self.check()")).unwrap();
    std::fs::write(d.join("a.txt"), "a\n").unwrap();
    let three = commit(&d, "Minh Le", "2024-08-20T10:00:00Z", "Check before confirming\n\nStock may be gone:\n- reserve it first");
    (t, d, [one, two, three])
}

fn enter(a: &mut App, d: &Path) {
    a.project = Some(d.into());
    a.branch = Some("main".into());
    vcs::repo::set_roots(Some(d.into()), vec![(d.into(), String::new())]);
    open_store(Some(d));
}

fn shown(a: &App) -> bool {
    a.doc().is_some_and(|d| d.blame.as_ref().is_some_and(|b| b.shown))
}

fn row_y(a: &App, line: usize) -> f32 {
    a.editor_rect.y + (line as f32 - a.doc().unwrap().doc.scroll_line + 0.5) * a.gfx.line_h
}

fn press(a: &mut App, x: f32, y: f32) {
    a.on_mouse_move(x, y);
    a.on_mouse_down(x, y);
    a.on_mouse_up(x, y);
}

fn log(a: &mut App) -> (Option<String>, Option<String>, String, Vec<String>) {
    let mut s = Default::default();
    a.panel::<LogView, _>(Tool::Git, |v, _| s = v.state());
    s
}

fn history<T>(a: &mut App, f: impl FnOnce(&mut History, &mut App) -> T) -> T {
    a.with_dialog(|d, a| f(d.as_any().downcast_mut::<History>().expect("Local History"), a)).expect("dialog")
}

fn titles(a: &mut App) -> Vec<String> {
    history(a, |h, _| h.rows.iter().map(|r| r.title.clone()).collect())
}

fn sides(a: &mut App) -> (String, String) {
    history(a, |h, _| {
        let r = &h.viewer.as_ref().expect("diff").set.files[0];
        (r.left.text.clone(), r.right.text.clone())
    })
}

/// Answers the question on top of the history.
fn confirm(a: &mut App) {
    a.paint();
    a.on_key(VK_RETURN.0);
    a.paint();
}

#[test]
fn annotations_card_and_log() {
    let (_t, d, [one, _, three]) = project();
    with(|a| {
        enter(a, &d);
        a.open_file(&d.join("order.py"));
        a.paint();
        let plain = a.text_x;
        blame::toggle(a);
        wait(a, "annotations", |a| shown(a));
        a.paint();
        let w = blame::width(a.doc().unwrap());
        assert!(w > 60.0 && (a.text_x - plain - w).abs() < 1.5, "{w} {plain} {}", a.text_x);
        shot(a, "annotate.png");
        // The renamed file keeps its first commit; the changed line has the last.
        let id = |a: &App, l: usize| a.doc().unwrap().blame.as_ref().unwrap().commit(l).map(|c| c.id);
        assert_eq!((id(a, 0), id(a, 4)), (Some(one.clone()), Some(three.clone())));
        // Typing keeps the others in place; the new line belongs to nobody.
        let doc = &mut a.doc_mut().unwrap().doc;
        (doc.caret, doc.anchor) = (0, 0);
        doc.insert("import os\n", crate::model::editor::EditKind::Other);
        a.paint();
        assert!(shown(a));
        assert_eq!((id(a, 0), id(a, 1), id(a, 5)), (None, Some(one.clone()), Some(three.clone())));
        a.doc_mut().unwrap().doc.undo();
        a.paint();
        // The card of the commit under the pointer.
        let (x, y) = (a.editor_rect.x + 20.0, row_y(a, 4));
        a.on_mouse_move(x, y);
        assert_eq!(blame::hot(a), Some(three.clone()));
        a.hover_fire();
        wait(a, "commit card", |a| a.mouse_hover.as_ref().is_some_and(|h| h.md.is_some()));
        let md = a.mouse_hover.as_ref().unwrap().md.clone().unwrap();
        assert!(md.contains("Minh Le") && md.contains("**Check before confirming**") && md.contains("reserve it first"), "{md}");
        shot(a, "annotate-card.png");
        // Its menu.
        assert!(blame::context(a, x, y));
        shot(a, "annotate-menu.png");
        a.menu = None;
        a.paint();
        // A click selects the commit, and the file in it, in the log.
        press(a, x, y);
        wait(a, "commit in the log", |a| log(a).1.is_some());
        let s = log(a);
        assert_eq!((s.0, s.1.as_deref()), (Some(three.clone()), Some("order.py")));
        shot(a, "annotate-log.png");
        // The first commit knew the file under its old name.
        a.paint();
        press(a, a.editor_rect.x + 20.0, row_y(a, 0));
        wait(a, "first commit in the log", |a| log(a).1.as_deref() == Some("old.py"));
        assert_eq!(log(a).0, Some(one.clone()));
        // Git › Show History follows the rename and leaves other files out.
        blame::show_history(a, &d.join("order.py"));
        wait(a, "file history", |a| { let s = log(a); s.2 == "order.py" && s.3.len() == 3 });
        assert_eq!(log(a).3, ["Check before confirming", "Rename the module", "Add orders"]);
        blame::show_history(a, &d.join("a.txt"));
        wait(a, "other history", |a| log(a).3 == ["Check before confirming"]);
        blame::toggle(a);
        a.paint();
        assert!((a.text_x - plain).abs() < 0.5);
    });
}

#[test]
fn inline_blame_follows_the_caret() {
    let (_t, d, [_, _, three]) = project();
    with(|a| {
        enter(a, &d);
        a.open_file(&d.join("order.py"));
        a.focus = Focus::Editor;
        a.paint();
        assert!(a.doc().unwrap().blame.is_none(), "off by default");
        let mut o = (*crate::state::options()).clone();
        o.vcs.git.inline_blame = true;
        let old = crate::state::options();
        crate::state::install_options(o);
        wait(a, "inline blame", |a| a.doc().unwrap().blame.is_some());
        let at = a.doc().unwrap().doc.rope.line_to_char(4);
        let doc = &mut a.doc_mut().unwrap().doc;
        (doc.caret, doc.anchor) = (at, at);
        shot(a, "inline-blame.png");
        let s = blame::inline(a.doc().unwrap()).unwrap();
        assert!(s.starts_with("Minh Le, ") && s.ends_with(" ago · Check before confirming"), "{s}");
        assert!(!shown(a) && blame::width(a.doc().unwrap()) == 0.0);
        // The text after the line answers to clicks.
        let y = row_y(a, 4);
        let x = (a.text_x as i32..a.editor_rect.r() as i32).map(|x| x as f32).find(|&x| a.hit_at(x, y) == Some(Hit::InlineBlame)).expect("inline blame on screen") + 10.0;
        press(a, x, y);
        wait(a, "commit in the log", |a| log(a).0.as_ref() == Some(&three));
        // Uncommitted lines say so.
        let doc = &mut a.doc_mut().unwrap().doc;
        doc.insert("# mine\n", crate::model::editor::EditKind::Other);
        let doc = &mut a.doc_mut().unwrap().doc;
        let at = doc.rope.line_to_char(4);
        (doc.caret, doc.anchor) = (at, at);
        a.paint();
        wait(a, "blame of the edit", |a| blame::inline(a.doc().unwrap()).is_some());
        assert_eq!(blame::inline(a.doc().unwrap()).unwrap(), "You, now · Uncommitted changes");
        crate::state::install_options((*old).clone());
    });
}

fn save(a: &mut App, text: &str) {
    let doc = &mut a.doc_mut().unwrap().doc;
    doc.select_all();
    doc.insert(text, crate::model::editor::EditKind::Other);
    a.save_all();
    // Revisions are told apart by their time.
    std::thread::sleep(std::time::Duration::from_millis(5));
}

#[test]
fn local_history_lists_compares_and_reverts() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path().join("shop");
    std::fs::create_dir_all(d.join("models")).unwrap();
    let (f, gone) = (d.join("order.py"), d.join("models").join("gone.py"));
    std::fs::write(&f, "a = 1\nb = 1\nx = 0\nc = 1\n").unwrap();
    std::fs::write(&gone, "kept = True\n").unwrap();
    std::fs::write(d.join(".env"), "SECRET=1\n").unwrap();
    with(|a| {
        enter(a, &d);
        a.open_file(&f);
        a.paint();
        save(a, "a = 1\nb = 2\nx = 0\nc = 1\n");
        label(&d, "Before the change");
        std::thread::sleep(std::time::Duration::from_millis(5));
        save(a, "a = 1\nb = 3\nx = 0\nc = 1\n");
        save(a, "a = 1\nb = 3\nx = 0\nc = 9\n");
        open(a, &f);
        a.paint();
        assert_eq!(titles(a), ["Saved", "Saved", "Before the change", "Saved", "Original"]);
        // The second newest against the current text.
        a.on_key(VK_DOWN.0);
        assert_eq!(sides(a), ("a = 1\nb = 3\nx = 0\nc = 1\n".into(), "a = 1\nb = 3\nx = 0\nc = 9\n".into()));
        shot(a, "local-history.png");
        // Two selected: the older on the left.
        history(a, |h, a| h.select(a, 4, &Mods { ctrl: true, shift: false, alt: false }));
        assert_eq!(sides(a), ("a = 1\nb = 1\nx = 0\nc = 1\n".into(), "a = 1\nb = 3\nx = 0\nc = 1\n".into()));
        shot(a, "local-history-two.png");
        // Back to the label.
        history(a, |h, a| h.select(a, 2, &Mods { ctrl: false, shift: false, alt: false }));
        history(a, |h, a| h.revert(a));
        a.paint();
        shot(a, "local-history-revert.png");
        confirm(a);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "a = 1\nb = 2\nx = 0\nc = 1\n");
        assert_eq!(a.doc().unwrap().doc.rope.to_string(), "a = 1\nb = 2\nx = 0\nc = 1\n");
        wait(a, "the revert in the list", |a| titles(a).len() > 5);
        a.close_dialog();
        // History of line 2 only: `c` changed without it.
        let doc = &mut a.doc_mut().unwrap().doc;
        let at = doc.rope.line_to_char(1);
        (doc.anchor, doc.caret) = (at, at + 3);
        open_selection(a);
        a.paint();
        let texts: Vec<String> = history(a, |h, _| h.rows.iter().map(|r| r.sides.as_ref().unwrap().0.text.clone()).collect());
        assert!(texts.iter().all(|t| t.starts_with("b = ") && t.lines().count() == 1), "{texts:?}");
        assert!(texts.contains(&"b = 3\n".into()) && texts.contains(&"b = 1\n".into()), "{texts:?}");
        shot(a, "local-history-selection.png");
        a.close_dialog();
        // A deleted file comes back from its folder's history.
        deleting(&d.join("models"));
        std::fs::remove_dir_all(d.join("models")).unwrap();
        open(a, &d);
        a.paint();
        shot(a, "local-history-folder.png");
        let i = history(a, |h, _| match &h.kind { Kind::Files { revs, deleted, .. } => { assert!(deleted.contains(&gone)); revs.iter().position(|r| r.path == gone).unwrap() } _ => unreachable!() });
        history(a, |h, a| h.select(a, i, &Mods { ctrl: false, shift: false, alt: false }));
        history(a, |h, a| h.revert(a));
        confirm(a);
        assert_eq!(std::fs::read_to_string(&gone).unwrap(), "kept = True\n");
        a.close_dialog();
        // Recent Changes lists both files; secrets are nowhere.
        a.open_file(&d.join(".env"));
        save(a, "SECRET=2\n");
        let all = recent(&d, 40);
        assert!(all.iter().any(|r| r.2 == f) && all.iter().any(|r| r.2 == gone));
        let env = revisions(&d.join(".env")).0;
        assert!(env.iter().all(Rev::is_label), "{env:?}");
        finish();
        let mut dirs = vec![data().unwrap()];
        while let Some(dir) = dirs.pop() {
            for e in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()) {
                if e.is_dir() {
                    dirs.push(e);
                } else {
                    let b = std::fs::read(&e).unwrap();
                    assert!(!b.windows(6).any(|w| w == b"SECRET"), "{}", e.display());
                }
            }
        }
        // A change made by another program: what the editor held is kept.
        a.open_file(&f);
        std::fs::write(&f, "outside = 1\n").unwrap();
        let held = a.doc().unwrap().doc.rope.to_string();
        external(&a.doc().unwrap().doc);
        let texts: Vec<String> = revisions(&f).0.iter().filter_map(Rev::text).collect();
        assert_eq!((texts[0].as_str(), texts.contains(&held)), ("outside = 1\n", true));
    });
}

#[test]
fn git_history_of_a_selection() {
    let (_t, d, [one, _, three]) = project();
    with(|a| {
        enter(a, &d);
        a.open_file(&d.join("order.py"));
        let doc = &mut a.doc_mut().unwrap().doc;
        let at = doc.rope.line_to_char(4);
        (doc.anchor, doc.caret) = (at, at + 4);
        doc.insert("    ", crate::model::editor::EditKind::Other);
        doc.anchor = doc.caret;
        blame::selection_history(a);
        wait(a, "history for selection", |a| a.dialog.is_some());
        let rows: Vec<[String; 4]> = history(a, |h, _| h.rows.iter().map(|r| r.cells.clone()).collect());
        let ids: Vec<&str> = rows.iter().map(|r| r[0].as_str()).filter(|s| !s.is_empty()).collect();
        assert!(three.starts_with(ids[0]) && one.starts_with(ids.last().unwrap()), "{rows:?}");
        shot(a, "git-selection-history.png");
        history(a, |h, a| h.select(a, h.rows.iter().position(|r| three.starts_with(&r.cells[0]) && !r.cells[0].is_empty()).unwrap(), &Mods { ctrl: false, shift: false, alt: false }));
        assert_eq!(sides(a), ("        return True\n".into(), "        return self.check()\n".into()));
    });
}
