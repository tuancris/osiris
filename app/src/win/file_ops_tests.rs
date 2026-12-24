//! The Project view's file operations through real keys, clicks and drags, on temporary folders.

use super::*;
use crate::model::tree::Node;
use crate::win::{gfx, tools::Tool};
use windows::Win32::{Foundation::HWND, System::Com::*, UI::WindowsAndMessaging::*};
use windows::core::w;

/// Runs the background work of `a` to its end.
pub fn settle(a: &mut App) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while crate::win::actions::gaps::busy() && std::time::Instant::now() < end {
        crate::win::actions::gaps::poll(a);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    a.paint();
}

#[test]
fn names_are_checked_like_the_reference() {
    let e = |n: &str, nested| name_error(n, nested, |x| x == "there.py").unwrap_or_default();
    assert_eq!(e("ok.py", false), "");
    assert_eq!(e("a/b/c.py", true), "");
    assert_eq!(e("a\\b.py", true), "");
    assert_eq!(e("", true), "Name cannot be empty");
    assert_eq!(e("/x", true), "Name cannot start with '/'");
    assert_eq!(e("a/b", false), "Name cannot contain '/'");
    assert_eq!(e("a//b", true), "Name contains an empty path segment");
    assert_eq!(e("../x", true), "'..' is not a valid name");
    assert_eq!(e("a:b", true), "'a:b' is not a valid file name");
    assert_eq!(e("NUL.txt", true), "'NUL.txt' is not a valid file name");
    assert_eq!(e("compare.py", true), "");
    assert_eq!(e("tên có dấu.py", true), "");
    assert_eq!(e("x.", true), "Windows file and folder names cannot end with a period or space");
    assert_eq!(e("there.py", true), "'there.py' already exists");
}

fn hold(ctrl: bool, shift: bool, alt: bool) {
    let mut held = [0u8; 256];
    for (on, k) in [(ctrl, VK_CONTROL), (shift, VK_SHIFT), (alt, VK_MENU)] { if on { held[k.0 as usize] = 0x80 } }
    unsafe { let _ = SetKeyboardState(&held); }
}

/// What the window does with the command of a key.
fn run(a: &mut App, c: Command) {
    if let Command::Action(x) = c { act(a, x) }
    if let Some(x) = a.pending_action.take() { act(a, x) }
    a.paint();
}
fn act(a: &mut App, x: Action) {
    match x {
        Action::PathCmd("tree.rename", p) => a.rename_file_dialog(&p),
        Action::PathCmd(c, p) if c.starts_with("new.") => a.new_command(c, p),
        Action::PathCmd(c, p) => a.project_command(c, p),
        Action::Cmd("project.undoFileOp") => a.undo_file_op(),
        x => panic!("{x:?}"),
    }
}
fn press(a: &mut App, keys: &str) {
    let parts: Vec<&str> = keys.split('+').collect();
    hold(parts.contains(&"ctrl"), parts.contains(&"shift"), parts.contains(&"alt"));
    let vk = match *parts.last().unwrap() { "enter" => VK_RETURN, "esc" => VK_ESCAPE, "del" => VK_DELETE, "ins" => VK_INSERT, "f5" => VK_F5, "f6" => VK_F6, "down" => VK_DOWN, c => VIRTUAL_KEY(c.to_uppercase().as_bytes()[0] as u16) };
    let c = a.on_key(vk.0).0;
    hold(false, false, false);
    run(a, c);
}
fn type_text(a: &mut App, s: &str) {
    for c in s.chars() { a.on_char(c); }
    a.paint();
}
fn center(a: &App, h: Hit) -> (f32, f32) {
    let r = a.hit_rect(h);
    assert!(r.w > 0.0, "{h:?} is not on screen");
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}
fn click(a: &mut App, h: Hit) {
    let (x, y) = center(a, h);
    a.on_mouse_move(x, y);
    let c = a.on_mouse_down(x, y);
    run(a, c);
    let c = a.on_mouse_up(x, y);
    run(a, c);
}
fn row(a: &App, name: &str) -> usize {
    a.rows.iter().position(|r| r.name == name).unwrap_or_else(|| panic!("no row {name}: {:?}", a.rows.iter().map(|r| &r.name).collect::<Vec<_>>()))
}
fn pick(a: &mut App, name: &str) {
    a.paint();
    let i = row(a, name);
    // Two quick presses would be a double click.
    a.last_click.3 = 0;
    click(a, Hit::TreeRow(i));
}
fn add(a: &mut App, name: &str) {
    hold(true, false, false);
    pick(a, name);
    hold(false, false, false);
}
fn title(a: &App) -> String {
    a.dialog.as_ref().map(|d| d.title()).unwrap_or_default()
}
fn names(a: &App) -> Vec<String> {
    a.picked_rows().map(|r| r.name.clone()).collect()
}
fn shot(a: &mut App, name: &str) {
    a.paint();
    if let Some(d) = std::env::var_os("OSIRIS_SNAPSHOT_DIR") {
        std::fs::create_dir_all(&d).unwrap();
        a.snapshot(&Path::new(&d).join(name)).unwrap();
    }
}

fn with(f: impl FnOnce(&mut App, &Path)) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let root = PathBuf::from(root.to_string_lossy().trim_start_matches(r"\\?\")).join("shop");
    for d in ["pkg", "out"] { std::fs::create_dir_all(root.join(d)).unwrap() }
    for (p, s) in [("pkg/__init__.py", ""), ("pkg/a.py", "x = 1\n"), ("main.py", "from pkg import a\nprint(a.x)\n"), ("b.txt", "new b"), ("c.txt", "c"), ("out/__init__.py", "")] { std::fs::write(root.join(p), s).unwrap() }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris file test"), WS_POPUP, 0, 0, 1440, 900, None, None, None, None).unwrap();
        let mut a = App::new(h, gfx::Gfx::new(h, 96.).unwrap(), true);
        (a.width, a.height) = (1440., 900.);
        a.project = Some(root.clone());
        let mut t = Node::new(root.clone(), true);
        t.toggle();
        a.tree = Some(t);
        a.refresh_rows();
        a.left_tool = Some(Tool::Project);
        a.focus = Focus::Tree;
        a.reveal_in_tree(&root.join("pkg/a.py"));
        a.paint();
        f(&mut a, &root);
        let _ = DestroyWindow(h);
    }
}

#[test]
fn copy_paste_conflicts_and_undo() {
    with(|a, root| {
        let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
        pick(a, "b.txt");
        press(a, "ctrl+c");
        pick(a, "out");
        press(a, "ctrl+v");
        assert_eq!(title(a), "Copy");
        press(a, "enter");
        settle(a);
        assert_eq!(read("out/b.txt"), "new b");
        assert_eq!(names(a), ["b.txt"], "the copy is selected");
        assert!(a.rows[a.tree_sel].path.ends_with("out/b.txt") && a.focus == Focus::Tree);
        press(a, "ctrl+z");
        settle(a);
        assert!(!root.join("out/b.txt").exists() && root.join("b.txt").exists());

        // The folder has its own b.txt now: two files, one conflict.
        std::fs::write(root.join("out/b.txt"), "old b").unwrap();
        a.refresh_tree_keep();
        let copy_both = |a: &mut App| {
            a.collapse_all();
            pick(a, "b.txt");
            add(a, "c.txt");
            assert_eq!(names(a), ["b.txt", "c.txt"]);
            press(a, "ctrl+c");
            pick(a, "out");
            press(a, "ctrl+v");
            assert_eq!(title(a), "Copy");
            press(a, "enter");
            assert_eq!(title(a), "File Already Exists");
        };
        copy_both(a);
        assert_eq!(read("out/b.txt"), "old b");
        assert!(!root.join("out/c.txt").exists(), "nothing happens before the answer");
        click(a, Hit::Dialog(10)); // Skip
        settle(a);
        assert_eq!((read("out/b.txt"), read("out/c.txt")), ("old b".into(), "c".into()));
        std::fs::remove_file(root.join("out/c.txt")).unwrap();
        copy_both(a);
        click(a, Hit::Dialog(11)); // Overwrite
        settle(a);
        assert_eq!(read("out/b.txt"), "new b");
        a.focus = Focus::Tree;
        press(a, "ctrl+z");
        settle(a);
        assert_eq!(read("out/b.txt"), "old b", "the replaced file is back");
        assert!(!root.join("out/c.txt").exists());
        copy_both(a);
        press(a, "enter"); // Create Copy
        settle(a);
        assert_eq!((read("out/b.txt"), read("out/b_copy.txt")), ("old b".into(), "new b".into()));
        copy_both(a);
        press(a, "esc");
        settle(a);
        assert_eq!(read("out/b.txt"), "old b");
    });
}

#[test]
fn text_copied_later_replaces_copied_files() {
    with(|a, root| {
        pick(a, "b.txt");
        press(a, "ctrl+c");
        sys::clipboard_set(a.hwnd, "words");
        pick(a, "out");
        press(a, "ctrl+v");
        assert_eq!(title(a), "Paste as New File");
        press(a, "esc");
        // Files from another program are copied, never moved.
        let other = root.with_file_name("elsewhere.txt");
        std::fs::write(&other, "e").unwrap();
        sys::set_test_media(Some(sys::Clip::Files(vec![other.clone()])));
        press(a, "ctrl+v");
        settle(a);
        assert!(other.exists() && root.join("out/elsewhere.txt").exists());
    });
}

#[test]
fn cut_and_paste_moves_with_references() {
    with(|a, root| {
        let main = || std::fs::read_to_string(root.join("main.py")).unwrap();
        a.open_file(&root.join("pkg/a.py"));
        pick(a, "a.py");
        press(a, "ctrl+x");
        pick(a, "out");
        press(a, "ctrl+v");
        assert_eq!(title(a), "Move");
        press(a, "enter");
        settle(a);
        assert_eq!(title(a), "Refactoring Preview");
        assert!(root.join("pkg/a.py").exists(), "nothing moves before the answer");
        press(a, "enter");
        settle(a);
        assert!(root.join("out/a.py").exists() && !root.join("pkg/a.py").exists());
        assert!(main().starts_with("from out import a\n"), "{}", main());
        assert_eq!(a.doc().unwrap().doc.path.as_deref(), Some(root.join("out/a.py").as_path()));
        assert!(a.tree_clipboard.is_none());
        press(a, "ctrl+z");
        settle(a);
        assert!(root.join("pkg/a.py").exists() && !root.join("out/a.py").exists());
        assert!(main().starts_with("from pkg import a\n"));
        assert_eq!(a.doc().unwrap().doc.path.as_deref(), Some(root.join("pkg/a.py").as_path()));
        // F6 starts in the file's own folder, where there is nothing to do yet.
        pick(a, "a.py");
        press(a, "f6");
        assert_eq!(title(a), "Move");
        press(a, "enter");
        assert_eq!(title(a), "Move", "already there");
        // A folder can't go into itself, whatever the case.
        press(a, "esc");
        pick(a, "pkg");
        press(a, "f6");
        press(a, "ctrl+a");
        type_text(a, &root.join("PKG").join("in").to_string_lossy());
        press(a, "enter");
        assert_eq!(title(a), "Move");
        assert!(!root.join("pkg/in").exists());
        press(a, "esc");
    });
}

#[test]
fn rename_dialog_updates_references() {
    with(|a, root| {
        a.open_file(&root.join("pkg/a.py"));
        pick(a, "a.py");
        press(a, "shift+f6");
        assert_eq!(title(a), "Rename");
        type_text(a, "__init__");
        press(a, "enter");
        assert_eq!(title(a), "Rename", "the name is taken");
        press(a, "ctrl+a");
        type_text(a, "tax.py");
        press(a, "enter");
        settle(a);
        press(a, "enter");
        settle(a);
        assert!(root.join("pkg/tax.py").exists() && !root.join("pkg/a.py").exists());
        let main = std::fs::read_to_string(root.join("main.py")).unwrap();
        assert!(main.starts_with("from pkg import tax as a\n"), "{main}");
        assert_eq!(names(a), ["tax.py"]);
        // Only the case changes; without a search there is no preview.
        press(a, "shift+f6");
        type_text(a, "Tax");
        click(a, Hit::Dialog(C_REFS));
        click(a, Hit::Dialog(C_TEXT));
        press(a, "enter");
        settle(a);
        assert!(std::fs::read_dir(root.join("pkg")).unwrap().flatten().any(|e| e.file_name() == "Tax.py"));
        // The project itself can't be renamed here.
        pick(a, "shop");
        press(a, "shift+f6");
        press(a, "del");
        assert!(a.dialog.is_none());
        keep("rename.references", true);
        keep("rename.occurrences", true);
    });
}

#[test]
fn delete_asks_shows_usages_and_comes_back() {
    with(|a, root| {
        a.open_file(&root.join("pkg/a.py"));
        a.doc_mut().unwrap().doc.type_char_all('#');
        pick(a, "a.py");
        press(a, "del");
        assert_eq!(title(a), "Delete");
        press(a, "esc");
        assert!(root.join("pkg/a.py").exists());
        press(a, "del");
        press(a, "enter");
        settle(a);
        assert_eq!(title(a), "Usages Detected");
        assert!(root.join("pkg/a.py").exists());
        click(a, Hit::Dialog(10)); // Delete Anyway
        settle(a);
        assert!(!root.join("pkg/a.py").exists());
        assert!(a.docs.iter().all(|d| d.doc.path.as_deref() != Some(&root.join("pkg/a.py"))));
        a.focus = Focus::Tree;
        press(a, "ctrl+z");
        settle(a);
        assert!(root.join("pkg/a.py").exists());
        // Several at once, a folder with its contents.
        pick(a, "out");
        add(a, "c.txt");
        press(a, "del");
        press(a, "enter");
        settle(a);
        assert!(!root.join("out").exists() && !root.join("c.txt").exists() && root.join("b.txt").exists());
        assert_eq!(names(a), ["main.py"], "the next row that stays");
        press(a, "ctrl+z");
        settle(a);
        assert!(root.join("out/__init__.py").exists() && root.join("c.txt").exists());
    });
}

#[test]
fn dragging_moves_or_copies_the_selection() {
    with(|a, root| {
        pick(a, "b.txt");
        add(a, "c.txt");
        let drag = |a: &mut App, from: &str, to: &str, ctrl: bool| {
            a.last_click.3 = 0;
            let ((x, y), (tx, ty)) = (center(a, Hit::TreeRow(row(a, from))), center(a, Hit::TreeRow(row(a, to))));
            a.on_mouse_down(x, y);
            a.on_mouse_move(x + 8.0, y);
            a.on_mouse_move(tx, ty);
            a.paint();
            hold(ctrl, false, false);
            a.on_mouse_up(tx, ty);
            hold(false, false, false);
            a.paint();
        };
        drag(a, "c.txt", "out", true);
        assert_eq!(title(a), "Copy");
        press(a, "esc");
        assert_eq!(names(a), ["b.txt", "c.txt"], "still selected");
        drag(a, "b.txt", "out", false);
        assert_eq!(title(a), "Move");
        press(a, "enter");
        settle(a);
        assert!(root.join("out/b.txt").exists() && root.join("out/c.txt").exists() && !root.join("b.txt").exists());
        // A folder doesn't go into itself, and Escape gives up.
        drag(a, "out", "out", false);
        assert!(a.dialog.is_none());
        let (x, y) = center(a, Hit::TreeRow(row(a, "main.py")));
        let to = center(a, Hit::TreeRow(row(a, "pkg")));
        a.last_click.3 = 0;
        a.on_mouse_down(x, y);
        a.on_mouse_move(to.0, to.1);
        assert!(a.proj.drop.is_some());
        press(a, "esc");
        a.on_mouse_up(to.0, to.1);
        assert!(a.dialog.is_none() && root.join("main.py").exists());
        // From Explorer: copied, and the original stays.
        let other = root.with_file_name("dropped.txt");
        std::fs::write(&other, "d").unwrap();
        a.paint();
        let to = center(a, Hit::TreeRow(row(a, "pkg")));
        assert!(a.drop_on_tree(&[other.clone()], to.0, to.1));
        settle(a);
        assert!(other.exists() && root.join("pkg/dropped.txt").exists());
        assert!(!a.drop_on_tree(&[other], 1000.0, 400.0), "the editor opens it");
    });
}

#[test]
fn selecting_rows_one_by_one() {
    with(|a, root| {
        pick(a, "out");
        add(a, "main.py");
        add(a, "c.txt");
        assert_eq!(names(a), ["out", "c.txt", "main.py"]);
        std::fs::write(root.join("aa.txt"), "").unwrap();
        a.refresh_tree_keep();
        assert_eq!(names(a), ["out", "c.txt", "main.py"], "kept when files change");
        add(a, "c.txt");
        assert_eq!(names(a), ["out", "main.py"]);
        pick(a, "out");
        assert_eq!(names(a), ["out"], "a plain click selects one");
        pick(a, "main.py");
        assert_eq!(names(a), ["main.py"], "nothing comes back");
        press(a, "shift+down");
        assert_eq!(a.picked_rows().count(), if a.tree_sel + 1 == a.rows.len() && row(a, "main.py") == a.tree_sel { 1 } else { 2 });
    });
}

#[test]
fn new_popup_makes_packages_and_python_files() {
    with(|a, root| {
        pick(a, "out");
        press(a, "alt+ins");
        assert_eq!(title(a), "New");
        type_text(a, "pack");
        press(a, "enter");
        assert_eq!(title(a), "New Python Package");
        type_text(a, "sale.tax");
        press(a, "enter");
        assert!(root.join("out/sale/__init__.py").exists() && root.join("out/sale/tax/__init__.py").exists());
        assert_eq!((names(a), a.focus), (vec!["tax".to_string()], Focus::Tree));
        press(a, "alt+ins");
        type_text(a, "python f");
        press(a, "enter");
        type_text(a, "rate");
        press(a, "enter");
        assert!(root.join("out/sale/tax/rate.py").exists());
        assert!(a.focus == Focus::Editor && a.doc().unwrap().doc.path.as_deref() == Some(&root.join("out/sale/tax/rate.py")));
        // A name that is taken keeps the dialog.
        pick(a, "main.py");
        press(a, "alt+ins");
        press(a, "enter");
        assert_eq!(title(a), "New File");
        type_text(a, "main.py");
        press(a, "enter");
        assert_eq!(title(a), "New File");
        press(a, "esc");
        assert!(std::fs::read_to_string(root.join("main.py")).unwrap().contains("print"));
        press(a, "alt+ins");
        press(a, "down");
        press(a, "enter");
        type_text(a, "views/extra");
        press(a, "enter");
        assert!(root.join("views/extra").is_dir());
    });
}

/// Pictures of the dialogs, dark and light: `OSIRIS_SNAPSHOT_DIR`.
#[test]
#[ignore = "writes PNGs"]
fn file_dialog_gallery() {
    with(|a, _| {
        for theme in ["dark", "light"] {
            a.theme = crate::theme::Theme::by_id(theme);
            let s = |a: &mut App, n: &str| shot(a, &format!("{theme}-{n}.png"));
            pick(a, "b.txt");
            add(a, "main.py");
            s(a, "selection");
            press(a, "ctrl+x");
            pick(a, "out");
            press(a, "ctrl+v");
            s(a, "move");
            press(a, "esc");
            pick(a, "a.py");
            press(a, "ctrl+c");
            press(a, "f5");
            s(a, "copy");
            press(a, "esc");
            press(a, "shift+f6");
            s(a, "rename");
            type_text(a, "__init__");
            s(a, "rename-error");
            press(a, "esc");
            press(a, "del");
            s(a, "delete");
            press(a, "enter");
            settle(a);
            s(a, "usages");
            press(a, "esc");
            press(a, "alt+ins");
            s(a, "new");
            type_text(a, "python f");
            s(a, "new-filter");
            press(a, "enter");
            type_text(a, "rate");
            s(a, "new-python");
            press(a, "esc");
            let (x, y) = center(a, Hit::TreeRow(row(a, "b.txt")));
            let to = center(a, Hit::TreeRow(row(a, "out")));
            a.last_click.3 = 0;
            a.on_mouse_down(x, y);
            a.on_mouse_move(to.0, to.1);
            s(a, "drag");
            press(a, "esc");
            a.on_mouse_up(to.0, to.1);
            let i = row(a, "a.py");
            pick(a, "a.py");
            let (x, y) = center(a, Hit::TreeRow(i));
            a.on_right_click(x, y);
            s(a, "menu");
            a.menu = None;
        }
    });
}
