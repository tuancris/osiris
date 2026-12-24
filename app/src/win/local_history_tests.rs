//! Annotations and Local History on real files and a real repository.

use super::*;
use crate::win::{app::{Focus, Tool}, gfx, menu::Action, vcs::{self, blame, log::LogView}};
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
    a.editor_rect.y + (a.doc().unwrap().doc.line_to_row(line) as f32 - a.doc().unwrap().doc.scroll_line + 0.5) * a.gfx.line_h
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

// ------------------------------------------------------------------ revisions

fn viewer<T>(a: &mut App, f: impl FnOnce(&mut Viewer) -> T) -> Option<T> {
    a.with_dialog(|d, _| d.as_any().downcast_mut::<Viewer>().map(f)).flatten()
}

/// Waits for a diff with annotations whose left title is `rev`.
fn annotated(a: &mut App, rev: &str) {
    wait(a, "annotated diff", |a| viewer(a, |v| v.labels()[0] == rev[..8] && v.panes[0].blame.is_some()) == Some(true));
    a.paint();
}

/// Picks an entry of the open menu.
fn pick(a: &mut App, label: &str) {
    let items = std::mem::take(&mut a.menu.as_mut().expect("menu").items);
    a.menu = None;
    let i = items.iter().find(|i| i.label == label).unwrap_or_else(|| panic!("no {label}"));
    match i.action.clone() {
        Action::Blame(id) => blame::action(a, id),
        Action::Dialog(id) => {
            a.with_dialog(|d, a| d.action(a, id));
        }
        _ => panic!("{label}"),
    }
}

/// Right click on the annotation of a left line.
fn left_menu(a: &mut App, line: usize) {
    a.paint();
    let id = viewer(a, |v| v.panes[0].blame_hit).unwrap() + line as u32;
    let r = a.hit_rect(Hit::Dialog(id));
    assert!(r.w > 40.0, "no annotation on line {line}");
    a.on_right_click(r.x + 5.0, r.y + 5.0);
}

#[test]
fn annotations_of_older_revisions() {
    let (_t, d, [one, two, three]) = project();
    with(|a| {
        enter(a, &d);
        a.open_file(&d.join("order.py"));
        a.paint();
        blame::toggle(a);
        wait(a, "annotations", |a| shown(a));
        a.paint();
        // The line the third commit changed, before that commit.
        assert!(blame::context(a, a.editor_rect.x + 20.0, row_y(a, 4)));
        let labels: Vec<_> = a.menu.as_ref().unwrap().items.iter().map(|i| i.label.clone()).collect();
        assert_eq!(labels, ["Close Annotations", "Show Diff", "Copy Revision Number", "", "Annotate at Revision…", "Annotate Revision", "Annotate Previous Revision", "Show Commit in Git Log", "Ignore This Commit", "Options"]);
        pick(a, "Annotate Previous Revision");
        annotated(a, &two);
        let (text, by, title) = viewer(a, |v| (v.panes[0].doc.rope.to_string(), v.panes[0].blame.as_ref().unwrap().commit(4).unwrap(), v.labels()[1].clone())).unwrap();
        assert_eq!((text.as_str(), by.id.as_str(), title.as_str()), (FIRST, one.as_str(), &three[..8]));
        shot(a, "annotate-previous.png");
        // From there to the first version, over this diff; its lines have nothing before them.
        left_menu(a, 4);
        shot(a, "annotate-previous-menu.png");
        pick(a, "Annotate Revision");
        annotated(a, &one);
        assert_eq!(a.dialog_stack.len(), 1);
        assert_eq!(viewer(a, |v| v.set.files[0].revs[0].clone()).unwrap().unwrap().path, d.join("old.py"));
        shot(a, "annotate-revision.png");
        left_menu(a, 0);
        pick(a, "Annotate Previous Revision");
        wait(a, "notice", |a| a.notices.iter().any(|n| n.title == "No Previous Revision"));
        // Closing it goes back; annotations close and open again from the text.
        a.close_dialog();
        a.paint();
        assert_eq!(viewer(a, |v| v.labels()[0].clone()).unwrap(), &two[..8]);
        left_menu(a, 0);
        pick(a, "Close Annotations");
        assert!(viewer(a, |v| v.panes[0].blame.is_none()).unwrap());
        a.paint();
        let r = viewer(a, |v| v.panes[0].text_r).unwrap();
        a.on_right_click(r.x + 50.0, r.y + 30.0);
        pick(a, "Annotate with Git Blame");
        annotated(a, &two);
        // The log takes over from the diff.
        left_menu(a, 0);
        pick(a, "Show Commit in Git Log");
        assert!(a.dialog.is_none() && a.dialog_stack.is_empty());
        wait(a, "log", |a| log(a).0.as_ref() == Some(&one));
        // Before a rename the file has its old name.
        vcs::revisions::previous(a, &d.join("order.py"), &two, 0);
        annotated(a, &one);
        assert_eq!(viewer(a, |v| v.set.files[0].revs[0].clone()).unwrap().unwrap().path, d.join("old.py"));
        a.close_dialog();
        vcs::revisions::current(a, &d.join("order.py"));
        wait(a, "current revision", |a| log(a).0.is_some());
    });
}

#[test]
fn revision_chooser_compares_and_annotates() {
    let (_t, d, [one, two, _]) = project();
    with(|a| {
        enter(a, &d);
        a.open_file(&d.join("order.py"));
        let rows = |a: &App| a.hits.iter().filter(|h| matches!(h.1, Hit::Dialog(100..=199))).count();
        vcs::revisions::choose(a, &d.join("order.py"), false);
        wait(a, "revisions", |a| rows(a) == 3);
        shot(a, "revision-chooser.png");
        for c in "rename".chars() {
            a.on_char(c);
        }
        a.paint();
        assert_eq!(rows(a), 1);
        a.on_key(VK_RETURN.0);
        wait(a, "comparison", |a| viewer(a, |v| v.labels()) == Some([two[..8].to_string(), "Your version".into()]));
        assert!(viewer(a, |v| v.panes[0].blame.is_none() && v.panes[1].editable).unwrap());
        a.close_dialog();
        vcs::revisions::choose(a, &d.join("order.py"), true);
        wait(a, "revisions", |a| rows(a) == 3);
        a.on_key(VK_UP.0);
        a.on_key(VK_RETURN.0);
        annotated(a, &one);
        a.close_dialog();
    });
}

#[test]
fn git_submenu_commits_rolls_back_and_ignores() {
    let (_t, d, _) = project();
    std::fs::write(d.join("a.txt"), "b\n").unwrap();
    std::fs::write(d.join("order.py"), "x = 1\n").unwrap();
    std::fs::write(d.join("notes.log"), "n\n").unwrap();
    with(|a| {
        enter(a, &d);
        a.open_file(&d.join("order.py"));
        let menu = a.editor_context_menu().into_iter().find(|i| i.label == "Git").unwrap().children;
        let labels: Vec<_> = menu.iter().filter(|i| !i.separator).map(|i| i.label.as_str()).collect();
        // OpenIDEA's `editorGitMenu.spec.ts`.
        assert_eq!(labels, ["Commit File…", "Add", "Add to .gitignore", "Annotate with Git Blame", "Show Diff", "Compare with Branch…", "Compare with Revision…", "Show History", "Show Current Revision", "Show History for Selection", "Rollback…", "Push…", "Pull…", "Fetch", "Merge…", "Rebase…", "Branches…", "New Branch…", "New Tag…", "Reset HEAD…", "Stash Changes…", "Unstash Changes…", "GitHub", "Manage Remotes…", "Get from Version Control…"]);
        assert_eq!(menu.iter().filter(|i| i.separator).count(), 6);
        a.open_menu(menu, 300.0, 40.0);
        shot(a, "git-submenu.png");
        a.menu = None;
        a.project_command("project.commit", d.join("order.py"));
        wait(a, "commit files", |a| a.panel::<vcs::CommitView, _>(Tool::Commit, |v, _| v.changes.len() == 3 && v.checks.len() == 3).unwrap());
        let on = a.panel::<vcs::CommitView, _>(Tool::Commit, |v, _| v.checks.iter().filter(|c| *c.1 != vcs::Check::None).map(|c| c.0.clone()).collect::<Vec<_>>()).unwrap();
        assert!(on.len() == 1 && on[0].ends_with("order.py"), "{on:?}");
        shot(a, "commit-file.png");
        // Saving from within the panel must not replace it.
        a.panel::<vcs::CommitView, _>(Tool::Commit, |v, a| { a.save_all(); assert_eq!(v.checks.len(), 3) });
        assert_eq!(a.panel::<vcs::CommitView, _>(Tool::Commit, |v, _| v.checks.len()), Some(3));
        a.project_command("project.rollback", d.join("a.txt"));
        wait(a, "rollback", |a| a.dialog.is_some());
        shot(a, "rollback-file.png");
        a.on_key(VK_RETURN.0);
        wait(a, "file back", |_| std::fs::read_to_string(d.join("a.txt")).unwrap() == "a\n");
        assert_eq!(std::fs::read_to_string(d.join("order.py")).unwrap(), "x = 1\n");
        a.project_command("project.ignore", d.join("notes.log"));
        wait(a, ".gitignore", |a| a.doc().is_some_and(|x| x.doc.path == Some(d.join(".gitignore"))));
        assert!(git(&d, &["status", "--porcelain"]).lines().all(|l| !l.contains("notes.log")));
        a.project_command("project.stage", d.join("order.py"));
        wait(a, "added", |_| git(&d, &["diff", "--cached", "--name-only"]) == "order.py");
    });
}
