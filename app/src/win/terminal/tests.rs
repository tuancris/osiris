use super::*;

/// The end of a fresh prompt: cmd, or zsh, the macOS login shell.
const PROMPT: &str = if cfg!(windows) { ">" } else { "%" };
const SHELL: &str = if cfg!(windows) { "cmd.exe" } else { "/bin/sh" };

fn text(s: &Session) -> String {
    s.screen.lock().dump()
}
fn wait(s: &Session, needle: &str, since: Instant) -> Duration {
    loop {
        if text(s).contains(needle) {
            return since.elapsed();
        }
        assert!(since.elapsed() < Duration::from_secs(15), "no {needle:?} in:\n{}", text(s));
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn key(shell: &str) -> Key {
    Key { dir: std::env::temp_dir(), shell: Some(shell.into()), ..Default::default() }
}
fn run(k: &Key) -> Session {
    spawn(k, DEFAULT_SIZE, Default::default(), Arc::new(|| {})).unwrap()
}
fn tab(state: State) -> Tab {
    Tab { name: "Local".into(), ..Tab::new(state, None) }
}

#[test]
fn shell_persists() {
    let t = run(&key(SHELL));
    t.write(if cfg!(windows) { "set OSIRIS_QA=works\r" } else { "OSIRIS_QA=works\r" });
    t.write(if cfg!(windows) { "echo result-%OSIRIS_QA%\r" } else { "echo result-$OSIRIS_QA\r" });
    wait(&t, "result-works", Instant::now());
}

/// The cursor-position reply goes out from the output thread: nobody polls
/// the session here, yet PowerShell reaches its prompt and runs a command.
#[cfg(windows)]
#[test]
fn powershell_ready_without_ui_thread() {
    let since = Instant::now();
    let t = run(&key("powershell.exe"));
    let prompt = wait(&t, "PS ", since);
    t.write("Write-Output ('osiris-' + (40+2))\r");
    let ran = wait(&t, "osiris-42", since);
    eprintln!("powershell prompt {prompt:?}, first command {ran:?}");
    assert!(!text(&t).contains("Copyright"), "banner shown:\n{}", text(&t));
    assert!(prompt < Duration::from_secs(3), "prompt took {prompt:?}");
}

/// The project's environment is active in cmd and PowerShell, prompt included.
#[cfg(windows)]
#[test]
fn virtual_environment_is_activated() {
    let dir = tempfile::tempdir().unwrap();
    let venv = dir.path().join("my venv");
    let bin = venv.join("Scripts");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(venv.join("pyvenv.cfg"), "").unwrap();
    std::fs::write(bin.join("python.exe"), "").unwrap();
    std::fs::write(bin.join("activate.bat"), "@set VIRTUAL_ENV=qa-venv\r\n@set PROMPT=(qa) $P$G\r\n").unwrap();
    std::fs::write(bin.join("Activate.ps1"), "$env:VIRTUAL_ENV='qa-venv'; function global:prompt { '(qa) PS> ' }").unwrap();
    for (shell, ask) in [("cmd.exe", "echo in-%VIRTUAL_ENV%\r"), ("powershell.exe", "echo \"in-$env:VIRTUAL_ENV\"\r")] {
        let t = run(&Key { venv: Some(venv.clone()), ..key(shell) });
        wait(&t, "(qa) ", Instant::now());
        t.write(ask);
        wait(&t, "in-qa-venv", Instant::now());
    }
}

/// Vietnamese and wide text through a real console, and the size the program sees after a resize.
#[cfg(windows)]
#[test]
fn unicode_and_resize_with_a_real_console() {
    let t = run(&key("cmd.exe"));
    wait(&t, ">", Instant::now());
    t.write("chcp 65001 >nul\r");
    t.write("echo Tiếng Việt: đường 你好 |more\r");
    wait(&t, "\nTiếng Việt: đường 你好", Instant::now());
    let long = "0123456789".repeat(9);
    t.write(&format!("cls\recho {long}\r"));
    wait(&t, &format!("\n{long}"), Instant::now());
    // Narrower, then wide again: the line is whole and nothing is doubled.
    for (cols, rows) in [(50, 20), (120, 24), (100, 12)] {
        t.screen.lock().resize(cols, rows);
        t.manager.resize(t.info.id, cols as u16, rows as u16).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let s = t.screen.lock();
        let all = s.text((s.dropped, 0), (s.dropped + s.lines().len() as u64, 0));
        assert_eq!(all.matches(&long).count(), 2, "{cols}x{rows}:\n{all}");
    }
    t.write("mode con\r");
    wait(&t, "100", Instant::now());
    t.write("echo after-%random:~0,0%resize\r");
    wait(&t, "after-resize", Instant::now());
}

#[test]
fn input_while_starting() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut term = Terminal::default();
    term.tabs.push(tab(State::Starting(rx)));
    assert!(term.send(if cfg!(windows) { "set /a 1324+4321\r" } else { "echo $((1324+4321))\r" }));
    tx.send(Ok(run(&key(SHELL)))).unwrap();
    term.tabs[0].poll();
    wait(term.tabs[0].session().expect("ready"), "5645", Instant::now());
}

#[test]
fn spare_is_reused_only_for_the_same_shell_and_dir() {
    let k = key(SHELL);
    let mut term = Terminal::default();
    let spare = |k: &Key| tab(start(k.clone(), DEFAULT_SIZE, Arc::new(|| {})));
    term.spare = Some((k.clone(), spare(&k), Instant::now()));
    // Still starting is fine: it is further along than a new shell.
    assert!(term.take_spare(&k).is_some());
    assert!(term.spare.is_none());
    for other in [Key { dir: k.dir.join("other"), ..k.clone() }, key("other-shell"), Key { venv: Some("v".into()), ..k.clone() }] {
        term.spare = Some((k.clone(), spare(&k), Instant::now()));
        assert!(term.take_spare(&other).is_none());
    }
    let mut dead = spare(&k);
    while dead.starting() {
        dead.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    if let State::Ready(s) = &dead.state {
        s.screen.lock().closed = true;
    }
    term.spare = Some((k.clone(), dead, Instant::now()));
    assert!(term.take_spare(&k).is_none());
}

/// A tab taken from a warm spare already shows its prompt.
#[cfg(windows)]
#[test]
fn new_tab_from_spare_is_instant() {
    let k = key("powershell.exe");
    let mut term = Terminal::default();
    let mut tab = tab(start(k.clone(), DEFAULT_SIZE, Arc::new(|| {})));
    let since = Instant::now();
    while !tab.session().is_some_and(|s| text(s).contains("PS ")) {
        tab.poll();
        assert!(since.elapsed() < Duration::from_secs(15));
        std::thread::sleep(Duration::from_millis(5));
    }
    term.spare = Some((k.clone(), tab, Instant::now()));
    let click = Instant::now();
    let State::Ready(s) = term.take_spare(&k).unwrap() else { panic!("not ready") };
    assert!(text(&s).contains("PS "));
    assert!(click.elapsed() < Duration::from_millis(50), "{:?}", click.elapsed());
}

#[test]
fn tab_names_follow_openidea() {
    assert_eq!(next_name(&[], "Local"), "Local");
    assert_eq!(next_name(&["Local"], "Local"), "Local (2)");
    assert_eq!(next_name(&["Local", "Local (2)"], "Local"), "Local (3)");
    assert_eq!(next_name(&["Local (2)"], "Local"), "Local");
}

mod ui {
    use super::*;
    use crate::win::*;

    const T: Tool = Tool::Terminal;

    fn app(project: Option<PathBuf>) -> App {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let hwnd = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Terminal test"), WS_POPUP, 0, 0, 1200, 800, None, None, None, None).unwrap();
            let mut a = App::new(hwnd, gfx::Gfx::new(hwnd, 96.).unwrap(), true);
            (a.width, a.height, a.active_window) = (1200., 800., true);
            a.gfx.resize(1200, 800);
            a.project = project;
            a
        }
    }
    fn done(a: App) {
        let h = a.hwnd;
        drop(a);
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
    fn paint(a: &mut App) {
        a.hits.clear();
        a.paint();
    }
    fn hit(a: &mut App, id: u32) -> R {
        paint(a);
        a.hit_rect(Hit::Panel(T, id))
    }
    fn click(a: &mut App, id: u32) {
        let r = hit(a, id);
        assert!(r.w > 0., "{id} not painted");
        press(a, r.x + r.w / 2., r.y + r.h / 2.);
    }
    fn press(a: &mut App, x: f32, y: f32) {
        a.last_click.0 = Instant::now() - Duration::from_secs(5);
        a.on_mouse_down(x, y);
        a.on_mouse_up(x, y);
    }
    fn term<R>(a: &mut App, f: impl FnOnce(&mut Terminal) -> R) -> R {
        a.panel::<Terminal, _>(T, |p, _| f(p)).unwrap()
    }
    /// A key, as the window hands it over.
    fn send(a: &mut App, vk: VIRTUAL_KEY, ctrl: bool, shift: bool, alt: bool) {
        a.with_panel(T, |p, a| p.key(a, vk.0, &Mods { ctrl, shift, alt }));
    }
    fn typed(a: &mut App, s: &str) {
        s.chars().for_each(|c| {
            a.on_char(c);
        });
    }
    /// Waits for the active session's text, polling as the window's wake-ups do.
    fn until(a: &mut App, needle: &str) {
        let since = Instant::now();
        loop {
            a.with_panel(T, |p, a| p.poll(a));
            let now = term(a, |t| t.session().map(|s| text(s)).unwrap_or_default());
            if now.contains(needle) {
                return;
            }
            assert!(since.elapsed() < Duration::from_secs(20), "no {needle:?} in\n{now}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    /// Shows `out` as the output of an idle shell.
    fn feed(a: &mut App, out: &str) {
        term(a, |t| t.session().unwrap().screen.lock().feed(&mut vte::Parser::new(), out.as_bytes()));
    }
    fn use_cmd() {
        if cfg!(windows) {
            crate::state::set("terminal.shell", "cmd.exe");
        }
    }
    fn cell(a: &mut App, row: usize, col: usize) -> (f32, f32) {
        paint(a);
        let (cw, lh) = (a.gfx.term_w, view::line_height(a));
        term(a, |t| {
            let v = &t.session().unwrap().view;
            (v.area.unwrap().x + (col as f32 + 0.3) * cw, v.top + (row - v.start) as f32 * lh + lh / 2.)
        })
    }

    #[test]
    fn select_copy_links_and_scrollbar() {
        use_cmd();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("models.py"), "a\nb\nc\nd\n").unwrap();
        let mut a = app(Some(dir.path().to_path_buf()));
        a.show_tool(T);
        until(&mut a, PROMPT);
        paint(&mut a);
        std::thread::sleep(Duration::from_millis(400));
        feed(&mut a, "\x1b[2J\x1b[3J\x1b[Halpha beta-gamma.txt (delta)\r\nTiếng Việt\r\nmodels.py:3: warning\r\nhttps://github.com/org/repo\r\n> ");
        // Drag over "beta".
        let (from, to) = (cell(&mut a, 0, 6), cell(&mut a, 0, 10));
        a.last_click.0 = Instant::now() - Duration::from_secs(5);
        a.on_mouse_down(from.0, from.1);
        a.on_mouse_move(to.0, to.1);
        a.on_mouse_up(to.0, to.1);
        assert_eq!(term(&mut a, |t| t.selection()).as_deref(), Some("beta"));
        send(&mut a, VK_C, true, false, false);
        assert_eq!(sys::clipboard_get(a.hwnd).as_deref(), Some("beta"));
        assert_eq!(term(&mut a, |t| t.selection()), None, "Ctrl+C again interrupts");
        a.last_click.0 = Instant::now() - Duration::from_secs(5);
        // A double click takes the word, a triple click the line.
        for _ in 0..2 {
            a.on_mouse_down(from.0, from.1);
            a.on_mouse_up(from.0, from.1);
        }
        assert_eq!(term(&mut a, |t| t.selection()).as_deref(), Some("beta-gamma.txt"));
        a.on_mouse_down(from.0, from.1);
        a.on_mouse_up(from.0, from.1);
        assert_eq!(term(&mut a, |t| t.selection()).as_deref(), Some("alpha beta-gamma.txt (delta)"));
        // Ctrl+F: seeded by the selection, finds, Escape closes.
        send(&mut a, VK_F, true, false, false);
        term(&mut a, |t| t.find.as_mut().unwrap().field.set(""));
        typed(&mut a, "việt");
        assert_eq!(term(&mut a, |t| t.find.as_ref().unwrap().counter()), "1/1");
        click(&mut a, crate::win::terminal::find::OPTIONS);
        assert_eq!(term(&mut a, |t| t.find.as_ref().unwrap().counter()), "0 results");
        send(&mut a, VK_ESCAPE, false, false, false);
        assert!(term(&mut a, |t| t.find.is_none()));
        // The file reference opens at its line; dragging from it selects instead.
        let (x, y) = cell(&mut a, 2, 2);
        a.last_click.0 = Instant::now() - Duration::from_secs(5);
        a.on_mouse_down(x, y);
        a.on_mouse_move(x + 30., y);
        a.on_mouse_up(x + 30., y);
        assert!(a.docs.is_empty() && term(&mut a, |t| t.selection()).is_some());
        press(&mut a, x, y);
        let d = a.doc().expect("opened");
        assert_eq!((d.doc.path.clone().unwrap(), d.doc.line_col(d.doc.caret).0), (dir.path().join("models.py"), 2));
        assert_eq!(term(&mut a, |t| t.session().unwrap().view.links.len()), 2);
        // Scrollback: the wheel leaves the end, new output doesn't move the view, dragging the
        // thumb to the top reaches the first line, typing returns to the prompt.
        feed(&mut a, &"line\r\n".repeat(300));
        paint(&mut a);
        let body = hit(&mut a, H_BODY);
        a.on_wheel(body.x + 50., body.y + 50., 120., false);
        paint(&mut a);
        let start = term(&mut a, |t| t.session().unwrap().view.start);
        feed(&mut a, "more\r\nmore\r\n");
        paint(&mut a);
        assert_eq!(term(&mut a, |t| t.session().unwrap().view.start), start);
        let bar = hit(&mut a, H_SCROLL);
        a.on_mouse_down(bar.x + 6., bar.b() - 12.);
        a.on_mouse_move(bar.x + 6., bar.y);
        a.on_mouse_up(bar.x + 6., bar.y);
        paint(&mut a);
        assert_eq!(term(&mut a, |t| t.session().unwrap().view.start), 0);
        a.focus = Focus::Panel(T);
        typed(&mut a, " ");
        assert_eq!(term(&mut a, |t| t.session().unwrap().view.scrolled), None);
        done(a);
    }

    #[test]
    fn tabs_rename_reorder_split_and_restore() {
        use_cmd();
        let dir = tempfile::tempdir().unwrap();
        let mut a = app(Some(dir.path().to_path_buf()));
        a.show_tool(T);
        until(&mut a, PROMPT);
        click(&mut a, A_NEW);
        until(&mut a, PROMPT);
        let names = |a: &mut App| term(a, |t| t.tabs.iter().map(|t| t.title()).collect::<Vec<_>>());
        assert_eq!(names(&mut a), ["Local", "Local (2)"]);
        // Double click renames; typing doesn't reach the shell.
        let r = hit(&mut a, H_TAB);
        for _ in 0..2 {
            a.on_mouse_down(r.x + 12., r.y + 8.);
            a.on_mouse_up(r.x + 12., r.y + 8.);
        }
        assert!(hit(&mut a, H_RENAME).w > 0.);
        typed(&mut a, "Máy chủ");
        send(&mut a, VK_RETURN, false, false, false);
        assert_eq!(names(&mut a), ["Máy chủ", "Local (2)"]);
        // Drag the first tab past the second.
        let (r, to) = (hit(&mut a, H_TAB), hit(&mut a, H_TAB + 1));
        a.last_click.0 = Instant::now() - Duration::from_secs(5);
        a.on_mouse_down(r.x + 12., r.y + 8.);
        a.on_mouse_move(to.r() - 3., to.y + 8.);
        a.on_mouse_up(to.r() - 3., to.y + 8.);
        assert_eq!(names(&mut a), ["Local (2)", "Máy chủ"]);
        // Split right in the same directory, then down; each group has its own header.
        a.with_panel(T, |p, a| p.action(a, A_SPLIT_RIGHT));
        until(&mut a, PROMPT);
        a.with_panel(T, |p, a| p.action(a, A_SPLIT_DOWN));
        until(&mut a, PROMPT);
        paint(&mut a);
        let panes = term(&mut a, |t| t.panes.iter().map(|p| p.area).collect::<Vec<_>>());
        assert_eq!(panes.len(), 3);
        assert!(panes[1].x > panes[0].r() && panes[2].y > panes[1].b() && panes[1].x == panes[2].x);
        assert!(hit(&mut a, H_GROUP_NEW + 1).w > 0. && hit(&mut a, H_GROUP_NEW + 2).w > 0.);
        // The divider moves; every shell learns its new size.
        let d = term(&mut a, |t| t.dividers.iter().find(|d| !d.down).copied().unwrap());
        a.on_mouse_down(d.line.x, d.line.y + 200.);
        a.on_mouse_move(d.line.x - 200., d.line.y + 200.);
        a.on_mouse_up(d.line.x - 200., d.line.y + 200.);
        paint(&mut a);
        let after = term(&mut a, |t| t.panes[0].area.w);
        assert!((panes[0].w - after - 200.).abs() < 2., "{after}");
        // Clicking in a pane makes it the active one.
        press(&mut a, panes[0].x + 40., panes[0].b() - 20.);
        assert_eq!(term(&mut a, |t| t.tabs[t.active].title()), "Máy chủ");
        let saved = term(&mut a, |t| t.layout.clone());
        done(a);
        // Another window of the project: names, order and splits are back.
        let mut a = app(Some(dir.path().to_path_buf()));
        a.show_tool(T);
        until(&mut a, PROMPT);
        assert_eq!(names(&mut a)[..2], ["Local (2)", "Máy chủ"]);
        assert!(term(&mut a, |t| t.layout == saved && matches!(t.tabs[0].state, State::Asleep)));
        a.with_panel(T, |p, a| p.action(a, A_UNSPLIT));
        assert_eq!(term(&mut a, |t| t.layout.groups().len()), 2);
        // Close Others, then the last one: the window hides.
        a.with_panel(T, |p, a| p.action(a, A_CLOSE_OTHERS));
        while term(&mut a, |t| t.tabs.len()) > 0 {
            a.with_panel(T, |p, a| p.action(a, A_CLOSE));
        }
        assert_eq!(a.bottom_tool, None);
        done(a);
    }

    /// A busy shell asks before it closes; `exit` closes the tab by itself.
    #[cfg(windows)]
    #[test]
    fn closing_busy_and_finished_shells() {
        use_cmd();
        let dir = tempfile::tempdir().unwrap();
        let mut a = app(Some(dir.path().to_path_buf()));
        a.show_tool(T);
        until(&mut a, PROMPT);
        typed(&mut a, "ping -n 30 127.0.0.1");
        send(&mut a, VK_RETURN, false, false, false);
        until(&mut a, "bytes=32");
        a.with_panel(T, |p, a| p.action(a, A_CLOSE));
        assert_eq!(a.dialog.as_ref().map(|d| d.title()).as_deref(), Some("Process 'Local' Is Running"));
        a.close_dialog();
        assert!(term(&mut a, |t| t.selection()).is_none());
        assert_eq!(super::keys::encode(VK_C.0, &Mods { ctrl:true, alt:false, shift:false }, false).as_deref(), Some("\x03"));
        // Ctrl+C reaches the program.
        send(&mut a, VK_C, true, false, false);
        let since = Instant::now();
        while term(&mut a, |t| { let s = t.session().unwrap(); s.manager.is_busy(s.info.id).unwrap_or(true) }) {
            assert!(since.elapsed() < Duration::from_secs(10), "still running: {}", term(&mut a, |t| text(t.session().unwrap())));
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(2000));
        typed(&mut a, "exit");
        send(&mut a, VK_RETURN, false, false, false);
        while term(&mut a, |t| !t.tabs.is_empty()) {
            a.with_panel(T, |p, a| p.poll(a));
            assert!(since.elapsed() < Duration::from_secs(15), "tab still open");
            std::thread::sleep(Duration::from_millis(20));
        }
        done(a);
    }

    /// While the window is being resized the last line holds still and the shell isn't told.
    #[test]
    fn dragging_the_window_edge() {
        use_cmd();
        let dir = tempfile::tempdir().unwrap();
        let mut a = app(Some(dir.path().to_path_buf()));
        a.show_tool(T);
        until(&mut a, PROMPT);
        paint(&mut a);
        std::thread::sleep(Duration::from_millis(400));
        feed(&mut a, &format!("\x1b[2J\x1b[H{}https://github.com/org/project/pull/new/dev\r\n> ", "history\r\n".repeat(60)));
        let before = term(&mut a, |t| { let s = t.session().unwrap().screen.lock(); (s.cols, s.rows) });
        a.drag = Drag::SplitBottom { y0: 0., h0: 0. };
        let mut line = None;
        for height in (200..380).step_by(3) {
            a.hits.clear();
            assert!(a.gfx.begin());
            a.with_panel(T, |p, a| p.paint(a, T, R::new(0., 750. - height as f32, 960., height as f32)));
            a.gfx.end();
            let r = a.hit_rect(Hit::Panel(T, H_LINK));
            assert!(r.w > 0.);
            assert_eq!(*line.get_or_insert(r.b()), r.b());
        }
        a.drag = Drag::None;
        assert_eq!(term(&mut a, |t| { let s = t.session().unwrap().screen.lock(); (s.cols, s.rows) }), before);
        assert!(a.gfx.begin());
        a.with_panel(T, |p, a| p.paint(a, T, R::new(0., 550., 960., 200.)));
        a.gfx.end();
        assert_ne!(term(&mut a, |t| t.session().unwrap().screen.lock().rows), before.1);
        done(a);
    }

    /// Pictures for the eye: `OSIRIS_SNAPSHOT_DIR=<dir> hidden_tests.py <exe> terminal_pictures --ignored`.
    #[test]
    #[ignore = "writes pictures"]
    fn terminal_pictures() {
        let out = PathBuf::from(std::env::var("OSIRIS_SNAPSHOT_DIR").expect("OSIRIS_SNAPSHOT_DIR"));
        crate::state::set("terminal.shell", "powershell.exe");
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("addons")).unwrap();
        std::fs::write(dir.path().join("addons/sale.py"), "x\n".repeat(50)).unwrap();
        for dark in [true, false] {
            let mut a = app(Some(dir.path().to_path_buf()));
            if !dark { a.toggle_theme(); }
            a.bottom_h = 520.;
            a.show_tool(T);
            until(&mut a, "PS ");
            paint(&mut a);
            std::thread::sleep(Duration::from_millis(500));
            let mut out_text = String::from("\r\n");
            for b in [0, 1] {
                for i in 0..8 { out_text += &format!("\x1b[{};{}m color{i} \x1b[0m ", b, 30 + i) }
                for i in 0..8 { out_text += &format!("\x1b[{}m  {i}  \x1b[0m", 40 + i + b * 60) }
                out_text += "\r\n";
            }
            for i in 16..76 { out_text += &format!("\x1b[48;5;{i}m \x1b[0m") }
            out_text += "\x1b[38;2;255;120;0m truecolor\x1b[0m \x1b[3mitalic\x1b[0m \x1b[4munderline\x1b[0m \x1b[9mstrike\x1b[0m \x1b[2mdim\x1b[0m \x1b[7minverse\x1b[0m\r\n";
            out_text += "┌──────────┬──────┐ ▁▂▃▄▅▆▇█ ⣿⣾ → ✓ ✗ ❯ λ\r\n│ Tiếng Việt │ 你好 │ đường phố Hà Nội, Vie\u{302}\u{323}t 👍 |\r\n└──────────┴──────┘\r\n";
            out_text += "  File \"addons/sale.py\", line 12, in _compute\r\naddons/sale.py:7:3: E501 line too long, see https://docs.python.org/3/library/venv.html#x.\r\n> done";
            feed(&mut a, &out_text);
            typed(&mut a, "");
            a.last_click.0 = Instant::now() - Duration::from_secs(5);
            let (p, q) = (cell(&mut a, 3, 4), cell(&mut a, 4, 30));
            a.on_mouse_down(p.0, p.1);
            a.on_mouse_move(q.0, q.1);
            a.on_mouse_up(q.0, q.1);
            let name = if dark { "dark" } else { "light" };
            paint(&mut a);
            a.snapshot(&out.join(format!("term-{name}.png"))).unwrap();
            a.with_panel(T, |p, a| p.action(a, A_SPLIT_RIGHT));
            until(&mut a, "PS ");
            a.with_panel(T, |p, a| p.action(a, A_SPLIT_DOWN));
            until(&mut a, "PS ");
            click(&mut a, H_BODY);
            send(&mut a, VK_F, true, false, false);
            typed(&mut a, "sale");
            let id = term(&mut a, |t| t.tabs[1].id);
            paint(&mut a);
            a.snapshot(&out.join(format!("split-{name}.png"))).unwrap();
            term(&mut a, |t| { t.find = None; t.rename(id); t.set_zoom(2.) });
            paint(&mut a);
            a.snapshot(&out.join(format!("rename-{name}.png"))).unwrap();
            term(&mut a, |t| t.renaming = None);
            let r = hit(&mut a, H_BODY);
            a.on_right_click(r.x + 80., r.y + 20.);
            a.snapshot(&out.join(format!("menu-{name}.png"))).unwrap();
            a.menu = None;
            while term(&mut a, |t| t.tabs.len()) > 0 {
                a.with_panel(T, |p, a| { let id = p.as_any().downcast_mut::<Terminal>().unwrap().tabs[0].id; p.as_any().downcast_mut::<Terminal>().unwrap().remove(a, id) });
            }
            done(a);
        }
    }
}
