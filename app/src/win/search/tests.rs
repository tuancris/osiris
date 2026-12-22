//! Behaviour of the navigation popups and editing keys, driven through the real key handler.

use super::super::app::{App, Focus, Hit};
use super::super::gfx::Gfx;
use super::super::input::Command;
use super::super::menu::Action;
use super::files::FindInFiles;
use std::path::Path;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

pub struct Bench {
    pub a: App,
    h: HWND,
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.a.dialog = None;
        unsafe {
            let _ = DestroyWindow(self.h);
        }
    }
}

pub fn bench(root: &Path) -> Bench {
    for k in ["find.options", "find.history", "find.size", "find.split"] {
        crate::state::set(k, "");
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // A new thread starts with whatever keys are held down on the machine.
        let _ = SetKeyboardState(&[0u8; 256]);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("search"), WS_POPUP, 0, 0, 1440, 900, None, None, None, None).unwrap();
        let mut a = App::new(h, Gfx::new(h, 96.).unwrap(), true);
        (a.width, a.height) = (1440., 900.);
        a.open_project(root);
        let mut b = Bench { a, h };
        b.until(|a| a.files_ready || !a.files.lock().is_empty());
        b
    }
}

impl Bench {
    /// Polls as the window procedure does until `f` holds.
    pub fn until(&mut self, f: impl Fn(&App) -> bool) {
        for _ in 0..1000 {
            self.poll();
            if f(&self.a) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("timed out");
    }
    pub fn poll(&mut self) {
        self.a.poll_ide();
        self.a.poll_panels();
        self.a.poll_catalog();
    }
    /// A key press with modifiers, e.g. `ctrl+shift+f`; commands run as the window would.
    pub fn key(&mut self, text: &str) {
        let parts: Vec<&str> = text.split('+').collect();
        let vk = match *parts.last().unwrap() {
            "esc" => VK_ESCAPE,
            "enter" => VK_RETURN,
            "tab" => VK_TAB,
            "up" => VK_UP,
            "down" => VK_DOWN,
            "left" => VK_LEFT,
            "right" => VK_RIGHT,
            "home" => VK_HOME,
            "end" => VK_END,
            "pgup" => VK_PRIOR,
            "pgdn" => VK_NEXT,
            "del" => VK_DELETE,
            "back" => VK_BACK,
            "[" => VK_OEM_4,
            "]" => VK_OEM_6,
            "." => VK_OEM_PERIOD,
            "/" => VK_OEM_2,
            f if f.len() > 1 && f.starts_with('f') => VIRTUAL_KEY(VK_F1.0 + f[1..].parse::<u16>().unwrap() - 1),
            c => VIRTUAL_KEY(c.to_uppercase().bytes().next().unwrap() as u16),
        };
        let mut held = [0u8; 256];
        for m in &parts[..parts.len() - 1] {
            held[match *m { "ctrl" => VK_CONTROL.0, "shift" => VK_SHIFT.0, "alt" => VK_MENU.0, o => panic!("{o}") } as usize] = 0x80;
        }
        unsafe {
            let _ = SetKeyboardState(&held);
        }
        let (cmd, _) = self.a.on_key(vk.0);
        unsafe {
            let _ = SetKeyboardState(&[0u8; 256]);
        }
        if let Command::Action(act) = cmd {
            self.act(act);
        }
    }
    pub fn act(&mut self, act: Action) {
        match act {
            Action::Cmd(c) => {
                assert!(super::commands::supports(&self.a, c).is_some_and(|s| s.0), "{c}");
                self.a.nav_command(c)
            }
            Action::Dialog(id) => {
                self.a.with_dialog(|d, a| d.action(a, id));
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    pub fn typed(&mut self, s: &str) {
        for c in s.chars() {
            self.a.on_char(c);
        }
    }
    pub fn dialog<T: 'static, R>(&mut self, f: impl FnOnce(&mut T) -> R) -> R {
        self.a.with_dialog(|d, _| f(d.as_any().downcast_mut::<T>().expect("another dialog"))).expect("no dialog")
    }
    /// Lays out one frame off screen so hits exist.
    pub fn paint(&mut self) {
        let f = std::env::temp_dir().join(format!("osiris-search-{}.png", std::process::id()));
        self.a.snapshot(&f).unwrap();
        let _ = std::fs::remove_file(f);
    }
    pub fn click(&mut self, hit: Hit) {
        self.paint();
        let r = self.a.hits.iter().rev().find(|(_, h)| *h == hit).unwrap_or_else(|| panic!("no {hit:?}")).0;
        let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let cmd = self.a.on_mouse_down(x, y);
        self.a.on_mouse_up(x, y);
        if let Command::Action(act) = cmd {
            self.act(act);
        }
    }
    pub fn text(&self) -> String {
        self.a.doc().unwrap().doc.rope.to_string()
    }
}

fn done(a: &App) -> bool {
    a.dialog.is_none()
}

#[test]
fn find_in_files_popup_streams_and_opens() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    std::fs::create_dir(p.join("sale")).unwrap();
    std::fs::write(p.join("sale/__manifest__.py"), "{}\n").unwrap();
    std::fs::write(p.join("sale/order.py"), "class Order:\n    def total(self):\n        return Total\n").unwrap();
    std::fs::write(p.join("notes.txt"), "total\n").unwrap();
    let mut b = bench(p);
    b.a.open_file(&p.join("notes.txt"));
    b.key("ctrl+shift+f");
    b.typed("total");
    b.until(|_| true);
    let settled = |b: &mut Bench, rows: usize| {
        for _ in 0..600 {
            b.poll();
            if b.dialog(|f: &mut FindInFiles| f.test_settled()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(b.dialog(|f: &mut FindInFiles| f.test_rows()).len(), rows);
    };
    settled(&mut b, 3);
    b.paint();
    b.key("alt+c");
    settled(&mut b, 2);
    b.key("alt+w");
    b.key("alt+c");
    settled(&mut b, 3);
    // Module scope: only the add-on's files.
    b.key("alt+m");
    b.paint();
    b.key("alt+d");
    b.typed("nowhere");
    b.poll();
    b.key("alt+p");
    settled(&mut b, 3);
    b.key("down");
    b.key("down");
    let (path, line) = b.dialog(|f: &mut FindInFiles| f.test_rows())[2].clone();
    b.key("enter");
    assert!(done(&b.a));
    let d = &b.a.doc().unwrap().doc;
    assert_eq!((d.path.clone().unwrap(), d.line_col(d.anchor).0), (path, line));
    assert_eq!(d.selected_text().to_lowercase(), "total");
    assert_eq!(b.a.focus, Focus::Editor);
}

#[test]
fn replace_in_files_edits_open_and_closed_files() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    std::fs::write(p.join("a.py"), "name = 1\nName = 2\n").unwrap();
    std::fs::write(p.join("b.py"), b"\xEF\xBB\xBFname\r\nNAME\r\n").unwrap();
    std::fs::write(p.join("c.py"), b"name \xE9\n").unwrap();
    let mut b = bench(p);
    b.a.open_file(&p.join("a.py"));
    b.key("ctrl+shift+r");
    b.typed("name");
    let wait = |b: &mut Bench| {
        for _ in 0..600 {
            b.poll();
            if b.dialog(|f: &mut FindInFiles| f.test_settled()) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    wait(&mut b);
    assert_eq!(b.dialog(|f: &mut FindInFiles| f.test_rows()).len(), 5);
    b.key("tab");
    b.typed("title");
    b.key("alt+e");
    // Enter replaces the selected line only and goes on with the next one.
    b.key("enter");
    assert_eq!(b.text(), "title = 1\nName = 2\n");
    assert_eq!(b.dialog(|f: &mut FindInFiles| f.test_rows()).len(), 4);
    b.key("alt+a");
    b.paint();
    b.key("enter");
    b.until(done);
    assert_eq!(b.text(), "title = 1\nTitle = 2\n");
    assert_eq!(std::fs::read(p.join("b.py")).unwrap(), b"\xEF\xBB\xBFtitle\r\nTITLE\r\n");
    assert_eq!(std::fs::read(p.join("c.py")).unwrap(), b"name \xE9\n", "a file in another encoding is left alone");
    b.a.doc_mut().unwrap().doc.undo();
    assert_eq!(b.text(), "title = 1\nName = 2\n");
}

/// `OSIRIS_BIG_TREE=<dir>`: time to the first results and to the end on a large project.
#[test]
#[ignore = "needs OSIRIS_BIG_TREE"]
fn big_tree_speed() {
    use crate::model::nav::search::{Query, Session};
    let root = std::path::PathBuf::from(std::env::var_os("OSIRIS_BIG_TREE").unwrap());
    for (q, mask) in [("_compute_amount_total", "*.py"), ("account.move.line", ""), ("zzqqxx_nothing", "")] {
        let mut query = Query::literal(q);
        query.mask = mask.into();
        let t = std::time::Instant::now();
        let mut s = Session::start(&root, query, Default::default(), std::sync::Arc::new(|| {})).unwrap();
        let mut first = None;
        while !s.done {
            s.poll();
            if first.is_none() && !s.files.is_empty() {
                first = Some(t.elapsed());
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        println!("{q} [{mask}]: first {first:?}, all {:?}, {}", t.elapsed(), s.summary());
    }
}

#[test]
fn recent_shortcuts_select_the_previous_document() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["a.txt", "b.txt"] {
        std::fs::write(tmp.path().join(name), name).unwrap();
    }
    let mut b = bench(tmp.path());
    for name in ["a.txt", "b.txt"] {
        let path = tmp.path().join(name);
        b.a.open_file(&path);
        b.a.track_recent();
    }
    b.key("ctrl+e");
    b.dialog(|_: &mut super::recent::RecentFiles| ());
    b.key("enter");
    assert_eq!(b.text(), "a.txt");
    b.key("ctrl+shift+e");
    b.dialog(|_: &mut super::recent::RecentPlaces| ());
    b.key("esc");
    b.key("ctrl+tab");
    b.a.switcher_released();
    assert_eq!(b.text(), "b.txt");
}
