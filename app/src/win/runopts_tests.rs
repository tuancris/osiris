use super::*;
use crate::model::run::Stream;
use crate::win::gfx::Gfx;
use windows::{Win32::UI::WindowsAndMessaging::*, core::w};

fn with(f: impl FnOnce(&mut App)) {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris run options"), WS_POPUP, 0, 0, 1200, 800, None, None, None, None).unwrap();
        let mut a = App::new(h, Gfx::new(h, 96.).unwrap(), true);
        (a.width, a.height) = (1200., 800.);
        let before = crate::state::options();
        f(&mut a);
        crate::state::install_options((*before).clone());
        drop(a);
        let _ = DestroyWindow(h);
    }
}

fn set(f: impl FnOnce(&mut ide_core::settings::Settings)) {
    let mut o = (*crate::state::options()).clone();
    f(&mut o);
    crate::state::install_options(o);
}

fn press(a: &mut App, h: Hit) {
    a.paint();
    let r = a.hits.iter().rev().find(|x| x.1 == h).unwrap_or_else(|| panic!("no {h:?}")).0;
    let (x, y) = (r.x + r.w / 2., r.y + r.h / 2.);
    a.on_mouse_move(x, y);
    a.on_mouse_down(x, y);
    a.on_mouse_up(x, y);
    a.paint();
}

/// A console that looks like a live run.
fn live(a: &mut App, title: &str) {
    let mut c = a.runner.console.lock();
    (c.title, c.running) = (title.into(), true);
    c.push(Stream::Out, "started".into());
    drop(c);
    a.bottom_tool = Some(Tool::Run);
}

#[test]
fn closing_a_live_tab_asks_unless_told_not_to() {
    with(|a| {
        live(a, "server");
        press(a, Hit::CloseRun(0));
        assert!(a.dialog.is_some());
        press(a, Hit::Dialog(2));
        assert_eq!(a.runner.console.lock().title, "server");
        set(|o| o.run.confirm_terminate = false);
        press(a, Hit::CloseRun(0));
        assert!(a.dialog.is_none());
        assert!(a.runner.console.lock().title.is_empty());
    });
}

#[test]
fn rerunning_a_live_configuration_asks_first() {
    with(|a| {
        live(a, "server");
        a.rerun_console();
        assert!(a.dialog.is_some());
        press(a, Hit::Dialog(2));
        assert!(a.dialog.is_none() && a.runner.is_running());
        set(|o| o.run.confirm_rerun = false);
        let ran = Rc::new(Cell::new(false));
        let r = ran.clone();
        confirm_rerun(a, "server", move |_| r.set(true));
        assert!(ran.get() && a.dialog.is_none());
    });
}

#[test]
fn a_start_shows_the_window_and_pins_as_told() {
    with(|a| {
        a.bottom_tool = None;
        set(|o| o.run.show_on_start = false);
        a.show_run(Tool::Run);
        assert_eq!(a.bottom_tool, None);
        set(|o| (o.run.show_on_start, o.run.pin_tabs) = (true, true));
        a.show_run(Tool::Run);
        assert_eq!(a.bottom_tool, Some(Tool::Run));
        // Pinned from the start, so its log stays when the next run takes its place.
        a.archive_run();
        assert!(a.con.pinned.contains(&a.run_tab_id()));
        for n in 0..6 {
            let mut c = a.runner.console.lock();
            c.title = format!("run {n}");
            c.lines.clear();
            c.push(Stream::Out, format!("output {n}"));
            drop(c);
            a.archive_run();
        }
        assert_eq!(a.past_runs.len(), 6);
    });
}

#[test]
fn the_console_keeps_its_buffer_size() {
    with(|a| {
        set(|o| o.console.buffer_kb = 16);
        a.new_run();
        let mut c = a.runner.console.lock();
        for i in 0..5000 {
            c.push(Stream::Out, format!("line {i:06}"));
        }
        let size: usize = c.lines.iter().map(|l| l.1.len()).sum();
        assert_eq!(size, c.chars);
        assert!((14 * 1024..=16 * 1024).contains(&size), "{size}");
        assert_eq!(c.lines.last().unwrap().1, "line 004999");
        assert_eq!(c.line_id(c.lines.len() - 1), 4999);
        drop(c);
        // Without the override only the number of lines counts.
        set(|o| o.console.override_buffer = false);
        a.limit_consoles();
        let mut c = a.runner.console.lock();
        for i in 0..5000 {
            c.push(Stream::Out, format!("line {i:06}"));
        }
        assert!(c.lines.len() > 5000);
    });
}

#[test]
fn matching_console_lines_fold_and_unfold() {
    with(|a| {
        live(a, "junit");
        {
            let mut c = a.runner.console.lock();
            for l in ["failed", "  at org.junit.A", "  at org.junit.B", "  at mine.Test", "  at org.junit.C"] {
                c.push(Stream::Out, l.into());
            }
        }
        a.paint();
        let rows = |a: &App| a.con.rows.iter().map(|r| r.line).collect::<Vec<_>>();
        assert_eq!(rows(a), [0, 1, 4]);
        if let Some(d) = std::env::var_os("OSIRIS_SNAPSHOT_DIR") {
            a.snapshot(&PathBuf::from(d).join("console-folds.png")).unwrap();
        }
        let first = a.hits.iter().find(|h| h.1 == Hit::ConsoleFold).unwrap().0;
        a.on_mouse_move(first.x + 5., first.y + 5.);
        a.on_mouse_down(first.x + 5., first.y + 5.);
        a.on_mouse_up(first.x + 5., first.y + 5.);
        a.paint();
        assert_eq!(rows(a), [0, 1, 2, 3, 4]);
        // More output: the last run goes on.
        a.runner.console.lock().push(Stream::Out, "  at org.junit.D".into());
        a.paint();
        assert_eq!(rows(a), [0, 1, 2, 3, 4]);
        set(|o| o.console.fold_patterns.clear());
        a.paint();
        assert!(rows(a).is_empty());
    });
}

#[test]
fn breakpoints_stay_with_languages_that_stop() {
    with(|a| {
        let dir = std::env::temp_dir().join(format!("osiris-runopts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("notes.log");
        std::fs::write(&p, "one\ntwo\n").unwrap();
        a.open_file(&p);
        a.paint();
        let n = |a: &App| a.ide.breakpoints.get(&p).map_or(0, |b| b.len());
        a.toggle_breakpoint_at(0);
        assert_eq!(n(a), 0);
        set(|o| o.debugger.breakpoints_any_file = true);
        a.toggle_breakpoint_at(0);
        assert_eq!(n(a), 1);
        a.toggle_breakpoint_at(0);
        set(|o| o.debugger.breakpoints_any_file = false);
        assert!(takes_breakpoints(Path::new("a.py")) && takes_breakpoints(Path::new("x/templates/a.html")) && !takes_breakpoints(Path::new("x/a.html")));
        let _ = std::fs::remove_dir_all(dir);
    });
}
