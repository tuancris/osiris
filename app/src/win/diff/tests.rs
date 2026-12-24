use super::{
    merge::{self, Act, ChangeKind, Conflicts, Merge, Model},
    view::Viewer,
    *,
};
use crate::model::editor::Document;
use crate::win::{app::Hit, gfx, input::Mods};
use std::path::{Path, PathBuf};
use windows::{
    Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

const NONE: Mods = Mods { ctrl: false, shift: false, alt: false };
const CTRL: Mods = Mods { ctrl: true, shift: false, alt: false };

fn with(f: impl FnOnce(&mut App)) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris diff test"), WS_POPUP, 0, 0, 1440, 900, None, None, None, None).unwrap();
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

fn wait(a: &mut App, what: &str, mut ok: impl FnMut(&mut App) -> bool) {
    let t = std::time::Instant::now();
    while !ok(a) {
        assert!(t.elapsed().as_secs() < 40, "timed out: {what}");
        std::thread::sleep(std::time::Duration::from_millis(15));
        a.poll_panels();
        crate::win::refactor::poll(a);
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = crate::win::vcs::git::command(dir, args).output().unwrap();
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn repo() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let d = t.path().join("shop");
    std::fs::create_dir_all(&d).unwrap();
    for a in [&["init", "-q", "-b", "main"][..], &["config", "user.name", "t"], &["config", "user.email", "t@t"], &["config", "core.autocrlf", "false"]] {
        git(&d, a);
    }
    (t, d)
}

fn commit(d: &Path, msg: &str) {
    git(d, &["add", "-A"]);
    git(d, &["commit", "-q", "-m", msg]);
}

fn viewer<T>(a: &mut App, f: impl FnOnce(&mut Viewer, &mut App) -> T) -> T {
    a.with_dialog(|d, a| f(d.as_any().downcast_mut::<Viewer>().expect("diff viewer"), a)).expect("dialog")
}

fn merging<T>(a: &mut App, f: impl FnOnce(&mut Merge, &mut App) -> T) -> T {
    a.with_dialog(|d, a| f(d.as_any().downcast_mut::<Merge>().expect("merge editor"), a)).expect("dialog")
}

// --------------------------------------------------------------------------- merge model

const BASE: &str = "one\ntwo\nthree\nfour\nfive\nsix\n";

#[test]
fn merge_classifies_changes() {
    let l = "ONE\ntwo\nthree\nfour\nfive L\nsix\n";
    let r = "one\ntwo\nthree\nfour\nfive R\nsix\nseven\n";
    let c = merge::changes(l, BASE, r);
    let kinds: Vec<_> = c.iter().map(|c| c.kind).collect();
    assert_eq!(kinds, [ChangeKind::Left, ChangeKind::Conflict, ChangeKind::Right]);
    assert_eq!((c[2].text[1].as_str(), c[2].text[2].as_str()), ("", "seven\n"));
    // The same change on both sides is not a conflict; no change is nothing.
    assert_eq!(merge::changes("x\ntwo\n", "one\ntwo\n", "x\ntwo\n")[0].kind, ChangeKind::Both);
    assert!(merge::changes(BASE, BASE, BASE).is_empty());
}

#[test]
fn merge_accept_ignore_and_undo() {
    let (l, r) = ("ONE\ntwo\nthree\nfour\nfive L\nsix\n", "one\ntwo\nthree\nfour\nfive R\nsix\nseven\n");
    let mut m = Model::new(l, BASE, r);
    let mut d = Document::from_text(None, BASE);
    // Everything but the conflict.
    let easy: Vec<usize> = (0..3).filter(|&i| m.changes[i].kind != ChangeKind::Conflict).collect();
    assert!(m.apply(&mut d, &easy, Act::Auto(None)));
    assert_eq!(d.rope.to_string(), "ONE\ntwo\nthree\nfour\nfive\nsix\nseven\n");
    // One side, then the other below it.
    assert!(m.apply(&mut d, &[1], Act::Accept { side: 0, resolve: false }));
    assert!(m.changes[1].oneside && !m.changes[1].resolved());
    assert!(m.apply(&mut d, &[1], Act::Accept { side: 1, resolve: false }));
    assert_eq!(d.rope.to_string(), "ONE\ntwo\nthree\nfour\nfive L\nfive R\nsix\nseven\n");
    assert!(m.changes.iter().all(|c| c.resolved()));
    // Undo brings the open conflict back with its text.
    d.undo();
    m.restore(&d.rope);
    assert!(m.changes[1].oneside && !m.changes[1].resolved());
    d.undo();
    m.restore(&d.rope);
    assert_eq!(m.changes[1].done, [false, false]);
    assert!(m.apply(&mut d, &[1], Act::Accept { side: 1, resolve: true }));
    assert_eq!(d.rope.to_string(), "ONE\ntwo\nthree\nfour\nfive R\nsix\nseven\n");
    // Revert goes back to the base everywhere.
    m.revert(&mut d);
    assert_eq!(d.rope.to_string(), BASE);
    assert!(m.changes.iter().all(|c| c.done == [false, false]));
    // Ignoring keeps the base text.
    assert!(m.apply(&mut d, &[0], Act::Ignore { side: 0, resolve: false }));
    assert!(m.changes[0].resolved());
    assert_eq!(d.rope.to_string(), BASE);
}

#[test]
fn merge_ranges_follow_typing() {
    let (l, r) = ("one\ntwo\nTHREE\nfour\n", "one\ntwo\nthree\nfour\nfive\n");
    let base = "one\ntwo\nthree\nfour\n";
    let mut m = Model::new(l, base, r);
    let mut d = Document::from_text(None, base);
    d.caret = 0;
    d.anchor = 0;
    d.insert("zero\n", crate::model::editor::EditKind::Other);
    m.follow(&d.rope);
    assert_eq!(d.rope.slice(m.changes[0].from..m.changes[0].to).to_string(), "three\n");
    assert!(m.apply(&mut d, &[0, 1], Act::Auto(None)));
    assert_eq!(d.rope.to_string(), "zero\none\ntwo\nTHREE\nfour\nfive\n");
    // An edited change is never resolved automatically.
    let mut m = Model::new(l, base, r);
    let mut d = Document::from_text(None, base);
    let p = d.pos(2, 2);
    d.caret = p;
    d.anchor = p;
    d.insert("X", crate::model::editor::EditKind::Other);
    m.follow(&d.rope);
    assert!(!m.can(&d.rope, 0, Act::Auto(None)) && m.can(&d.rope, 1, Act::Auto(None)));
}

#[test]
fn merge_resolves_words_and_markers() {
    let c = merge::changes("price = qty * cost\n", "price = qty * rate\n", "total = qty * rate\n");
    assert_eq!(c[0].kind, ChangeKind::Conflict);
    assert_eq!(c[0].auto.as_deref(), Some("total = qty * cost\n"));
    assert_eq!(merge::changes("a = 1\n", "a = 0\n", "a = 2\n")[0].auto, None);
    let v = merge::split_markers("top\n<<<<<<< HEAD\nα\n||||||| base\nold\n=======\nβ\n>>>>>>> branch\nend").unwrap();
    assert_eq!(v, ["top\nα\nend", "top\nold\nend", "top\nβ\nend"]);
    let v = merge::split_markers("<<<<<<< HEAD\na\n=======\nb\n>>>>>>> x\n").unwrap();
    assert_eq!(v, ["a\n", "", "b\n"]);
    assert!(merge::split_markers("<<<<<<< HEAD\nabc\n=======\n").is_none());
    assert!(merge::split_markers("plain\n=======\n").is_none());
}

// ------------------------------------------------------------------------------- viewer

fn sample() -> (String, String) {
    let body = |n: usize| (0..n).map(|i| format!("    line_{i} = compute({i})\n")).collect::<String>();
    let old = format!("import os\nfrom odoo import models\n\n\nclass Order(models.Model):\n    _name = 'shop.order'\n    rate = 10\n{}    def confirm(self):\n        return self.write({{'state': 'done'}})\n\n    def cancel(self):\n        pass\n", body(60));
    let new = old.replace("import os\n", "").replace("rate = 10", "rate = 12.5").replace("    def cancel(self):\n        pass\n", "    def cancel(self):\n        self.ensure_one()\n        return self.write({'state': 'cancel'})\n");
    (old, new)
}

#[test]
fn diff_viewer_steps_folds_and_edits() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("order.py");
    let (old, new) = sample();
    std::fs::write(&path, new.replace('\n', "\r\n")).unwrap();
    with(|a| {
        let f = DiffRequest { path: path.clone(), left: DiffSide { title: "HEAD".into(), text: old.clone() }, right: DiffSide { title: "Your version".into(), text: new.clone() }, right_editable: true, revs: Default::default() };
        open_diff(a, DiffSet { title: "Diff".into(), files: vec![f], selected: 0 });
        shot(a, "diff-side.png");
        let (n, folded) = viewer(a, |v, _| (v.chunks.len(), v.panes[0].rows.iter().any(|r| r.is_err())));
        assert_eq!((n, folded), (3, true));
        // F7 walks the differences; past the last it says so instead of wrapping around.
        for want in [1usize, 2, 2] {
            a.with_dialog(|d, a| d.key(a, VK_F7.0, &NONE));
            let (line, at) = viewer(a, |v, _| (v.panes[1].caret_line(), v.chunks[want].r0));
            assert_eq!(line, at);
        }
        shot(a, "diff-last.png");
        // The change stays level on both sides.
        let (l, r) = viewer(a, |v, a| (v.panes[0].span_y(a, v.chunks[2].l0, v.chunks[2].l1).0, v.panes[1].span_y(a, v.chunks[2].r0, v.chunks[2].r1).0));
        assert!((l - r).abs() < 60.0, "{l} {r}");
        // Expanding a fold shows its lines.
        let fold = a.hits.iter().find_map(|(_, h)| match h { Hit::Dialog(i) if *i >= 10_000_000 => Some(*i), _ => None }).expect("fold");
        let before = viewer(a, |v, _| v.panes[0].rows.len());
        a.with_dialog(|d, a| d.click(a, fold, 0., 0., 1));
        assert!(viewer(a, |v, _| v.panes[0].rows.len()) > before);
        // The arrow takes the old text for one change; the file follows once the diff closes.
        a.with_dialog(|d, a| d.click(a, 100_000 + 1, 0., 0., 1));
        assert_eq!(viewer(a, |v, _| v.chunks.len()), 2);
        assert!(std::fs::read_to_string(&path).unwrap().contains("12.5"));
        // Typing edits the right side; Ctrl+Z takes it back.
        viewer(a, |v, _| v.panes[1].caret_to(0));
        a.with_dialog(|d, a| d.char(a, '#'));
        assert_eq!(viewer(a, |v, _| v.panes[1].doc.line_text(0)), "#from odoo import models");
        a.with_dialog(|d, a| d.key(a, 0x5A, &CTRL));
        a.close_dialog();
        assert!(a.dialog.is_none());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), new.replace("12.5", "10").replace('\n', "\r\n"));
        // The unified viewer: both texts in one pane, with its own selection.
        let f = DiffRequest { path: path.clone(), left: DiffSide { title: "HEAD".into(), text: old }, right: DiffSide { title: "Your version".into(), text: new }, right_editable: false, revs: Default::default() };
        open_diff(a, DiffSet { title: "Diff".into(), files: vec![f.clone(), f], selected: 0 });
        a.with_dialog(|d, a| d.click(a, 9, 0., 0., 1));
        shot(a, "diff-unified.png");
        assert!(viewer(a, |v, _| v.unified));
        a.with_dialog(|d, a| d.key(a, 0x41, &CTRL));
        a.with_dialog(|d, a| d.key(a, 0x43, &CTRL));
        a.with_dialog(|d, a| d.click(a, 8, 0., 0., 1));
        assert!(!viewer(a, |v, _| v.unified));
        a.close_dialog();
    });
}

/// Scrolling and dragging with the mouse, through the window's own event handlers.
#[test]
fn diff_viewer_mouse() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("a.py");
    let old: String = (0..300).map(|i| format!("value_{i} = {i}\n")).collect();
    let new = old.replace("value_150 = 150\n", "value_150 = 150  # changed\nextra = 1\n");
    std::fs::write(&path, &new).unwrap();
    with(|a| {
        let f = DiffRequest { path, left: DiffSide { title: "Old".into(), text: old }, right: DiffSide { title: "New".into(), text: new }, right_editable: false, revs: Default::default() };
        open_diff(a, DiffSet { title: "Diff".into(), files: vec![f], selected: 0 });
        a.with_dialog(|d, a| d.click(a, 12, 0., 0., 1));
        a.paint();
        let bar = a.hit_rect(Hit::Dialog(24));
        assert!(bar.h > 100.0, "scrollbar");
        let top = viewer(a, |v, _| v.panes[1].top);
        a.on_mouse_down(bar.x + 6., bar.y + 40.);
        a.on_mouse_move(bar.x + 6., bar.b() - 10.);
        a.on_mouse_up(bar.x + 6., bar.b() - 10.);
        let (l, r) = viewer(a, |v, _| (v.panes[0].top, v.panes[1].top));
        assert!(r > top + 50.0 && (r - l - 1.0).abs() < 2.0, "{top} {l} {r}");
        // Dragging over text selects it, on the side under the pointer.
        a.paint();
        let p = viewer(a, |v, _| v.panes[0].text_r);
        a.on_mouse_down(p.x + 8., p.y + 30.);
        a.on_mouse_move(p.x + 200., p.y + 90.);
        a.on_mouse_up(p.x + 200., p.y + 90.);
        assert!(viewer(a, |v, _| v.panes[0].doc.has_selection()));
        a.close_dialog();
        // Leave the saved options as a new profile has them.
        crate::state::set("diff.collapse", "1");
    });
}

// ------------------------------------------------------------------------- change popup

#[test]
fn gutter_change_popup() {
    let (_t, d) = repo();
    let path = d.join("order.py");
    let (old, new) = sample();
    std::fs::write(&path, &old).unwrap();
    commit(&d, "first");
    std::fs::write(&path, &new).unwrap();
    with(|a| {
        a.project = Some(d.clone());
        crate::win::vcs::repo::set_roots(Some(d.clone()), vec![(d.clone(), String::new())]);
        a.open_file(&path);
        a.paint();
        wait(a, "HEAD text", |a| a.vcs_markers().is_some());
        a.paint();
        // Next Change lands on the changed line; a click on its marker opens the popup.
        hunk::command(a, "vcs.nextChange");
        let line = a.doc().map(|d| d.doc.line_col(d.doc.caret).0).unwrap();
        assert!(a.doc().unwrap().doc.line_text(line).contains("12.5"));
        a.paint();
        let (x, y) = (a.text_x - 5.0 - crate::win::chrome::FOLD - crate::win::chrome::BAR + 1.0, a.editor_rect.y + (line as f32 - a.doc().unwrap().doc.scroll_line + 0.5) * a.gfx.line_h);
        a.on_mouse_down(x, y);
        a.on_mouse_up(x, y);
        assert!(a.dialog.is_some(), "popup");
        shot(a, "hunk-popup.png");
        a.with_dialog(|d, a| d.click(a, 3, 0., 0., 1));
        assert!(a.dialog.is_none());
        assert_eq!(a.doc().unwrap().doc.rope.to_string(), new.replace("12.5", "10"));
        // Rolling back everything selected gives HEAD again, in one undo step.
        a.doc_mut().unwrap().doc.select_all();
        hunk::command(a, "vcs.rollbackLines");
        assert_eq!(a.doc().unwrap().doc.rope.to_string(), old);
        a.doc_mut().unwrap().doc.undo();
        assert_eq!(a.doc().unwrap().doc.rope.to_string(), new.replace("12.5", "10"));
        // Show Diff of the file opens the viewer on the working text.
        crate::win::vcs::cmds::diff_head(a, vec![path.clone()], Some(70));
        wait(a, "diff", |a| a.dialog.is_some());
        assert_eq!(viewer(a, |v, _| v.chunks.len()), 2);
        a.close_dialog();
    });
}

// ---------------------------------------------------------------------------- conflicts

#[test]
fn conflicts_flow() {
    let (_t, d) = repo();
    let (a_py, b_py, gone) = (d.join("order.py"), d.join("price.py"), d.join("old.py"));
    let base = "import os\n\n\nclass Order:\n    rate = 10\n    name = 'order'\n\n    def confirm(self):\n        return True\n\n    def cancel(self):\n        pass\n";
    std::fs::write(&a_py, base).unwrap();
    std::fs::write(&b_py, "x = 1\n").unwrap();
    std::fs::write(&gone, "y = 1\n").unwrap();
    commit(&d, "base");
    git(&d, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(&a_py, base.replace("rate = 10", "rate = 12").replace("        pass\n", "        self.state = 'cancel'\n")).unwrap();
    std::fs::write(&b_py, "x = 3\n").unwrap();
    std::fs::write(&gone, "y = 2\n").unwrap();
    commit(&d, "feature");
    git(&d, &["checkout", "-q", "main"]);
    std::fs::write(&a_py, base.replace("rate = 10", "rate = 15").replace("import os\n", "import os\nimport sys\n")).unwrap();
    std::fs::write(&b_py, "x = 2\n").unwrap();
    std::fs::remove_file(&gone).unwrap();
    commit(&d, "main");
    let out = git(&d, &["merge", "feature"]);
    assert!(out.contains("CONFLICT"), "{out}");
    with(|a| {
        a.project = Some(d.clone());
        crate::win::vcs::repo::set_roots(Some(d.clone()), vec![(d.clone(), String::new())]);
        merge::open(a);
        wait(a, "conflicts", |a| a.dialog.is_some());
        shot(a, "conflicts.png");
        let list = |a: &mut App| a.with_dialog(|d, _| d.as_any().downcast_mut::<Conflicts>().map(|c| c.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>())).flatten();
        assert_eq!(list(a).unwrap(), ["old.py", "order.py", "price.py"]);
        // Accept Yours on the file this branch deleted deletes it.
        a.with_dialog(|d, a| d.click(a, 1, 0., 0., 1));
        wait(a, "first accept", |a| list(a).is_some_and(|l| l.len() == 2));
        assert!(!gone.exists());
        // Accept Theirs on another.
        a.with_dialog(|d, a| d.click(a, 101, 0., 0., 1));
        a.with_dialog(|d, a| d.click(a, 2, 0., 0., 1));
        wait(a, "second accept", |a| list(a).is_some_and(|l| l.len() == 1));
        assert_eq!(std::fs::read_to_string(&b_py).unwrap(), "x = 3\n");
        // The last one in the merge editor.
        a.with_dialog(|d, a| d.click(a, 3, 0., 0., 1));
        wait(a, "merge editor", |a| a.with_dialog(|d, _| d.as_any().is::<Merge>()) == Some(true));
        shot(a, "merge.png");
        assert_eq!(merging(a, |m, _| m.model.changes.iter().map(|c| c.kind).collect::<Vec<_>>()), [ChangeKind::Left, ChangeKind::Conflict, ChangeKind::Right]);
        // Apply with open changes asks; the question can be declined.
        a.with_dialog(|d, a| d.click(a, 13, 0., 0., 1));
        a.paint();
        assert!(a.with_dialog(|d, _| d.message()).unwrap());
        a.close_dialog();
        a.with_dialog(|d, a| d.click(a, 4, 0., 0., 1));
        a.with_dialog(|d, a| d.click(a, 100_000 + 8 + 1, 0., 0., 1));
        a.with_dialog(|d, a| d.click(a, 100_000 + 8 + 2, 0., 0., 1));
        shot(a, "merge-done.png");
        assert!(merging(a, |m, _| m.model.changes.iter().all(|c| c.resolved())));
        a.with_dialog(|d, a| d.click(a, 13, 0., 0., 1));
        wait(a, "applied", |_| git(&d, &["ls-files", "-u"]).is_empty());
        let want = base.replace("rate = 10", "rate = 12").replace("import os\n", "import os\nimport sys\n").replace("        pass\n", "        self.state = 'cancel'\n");
        assert_eq!(std::fs::read_to_string(&a_py).unwrap(), want);
        wait(a, "last notice", |_| crate::win::vcs::ops::idle());
        assert!(a.dialog.is_none());
    });
}
