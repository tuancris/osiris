//! Scripted off-screen gallery for side-by-side comparison with OpenIDEA.
//!
//! `OSIRIS_SCENES=<file> OSIRIS_SNAPSHOT_DIR=<dir> OSIRIS_PARITY_PROJECT=<dir>
//!  python app/tools/hidden_tests.py <test exe> parity_gallery --ignored`
//!
//! Each line of the scene file is `name | step; step; …`. A real workbench window
//! runs on the private test desktop. Steps:
//!   open:REL        open a project file          cmd:ID      run an OpenIDEA action id (prints UNBOUND when unknown)
//!   tool:Commit     show a tool window           hide:Commit hide it
//!   click:HIT       click the first hit whose Debug text equals HIT (rclick:, dblclick:, hover:)
//!   at:X,Y          click at a point (rat:, hat: for right click / hover)
//!   key:ctrl+shift+n   type:TEXT   wait:MS   theme:dark   size:W,H   hits:  (prints every hit)
//! `Escape` is pressed and dialogs are closed between scenes, unless a name starts with `+`.
use super::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

fn pump(ms: u64) {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    let mut m = MSG::default();
    loop {
        unsafe {
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        if std::time::Instant::now() >= end {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn mouse(h: HWND, x: f32, y: f32, kind: &str) {
    let s = with_app(|a| a.gfx.dpi / 96.).unwrap_or(1.);
    let lp = LPARAM((((y * s) as i32 as isize) << 16) | ((x * s) as i32 as isize & 0xffff));
    unsafe {
        SendMessageW(h, WM_MOUSEMOVE, None, Some(lp));
        let pairs: &[(u32, u32)] = match kind {
            "click" => &[(WM_LBUTTONDOWN, WM_LBUTTONUP)],
            "dblclick" => &[(WM_LBUTTONDOWN, WM_LBUTTONUP), (WM_LBUTTONDOWN, WM_LBUTTONUP)],
            "rclick" => &[(WM_RBUTTONDOWN, WM_RBUTTONUP)],
            _ => &[],
        };
        for (down, up) in pairs {
            SendMessageW(h, *down, None, Some(lp));
            SendMessageW(h, *up, None, Some(lp));
        }
    }
}

fn key(h: HWND, text: &str) {
    let parts: Vec<&str> = text.split('+').collect();
    let vk = match *parts.last().unwrap() {
        "esc" => VK_ESCAPE.0,
        "enter" => VK_RETURN.0,
        "tab" => VK_TAB.0,
        "up" => VK_UP.0,
        "down" => VK_DOWN.0,
        "left" => VK_LEFT.0,
        "right" => VK_RIGHT.0,
        "home" => VK_HOME.0,
        "end" => VK_END.0,
        "pgup" => VK_PRIOR.0,
        "pgdn" => VK_NEXT.0,
        "del" => VK_DELETE.0,
        "ins" => VK_INSERT.0,
        "back" => VK_BACK.0,
        "space" => VK_SPACE.0,
        f if f.len() > 1 && f.starts_with('f') => VK_F1.0 + f[1..].parse::<u16>().unwrap() - 1,
        c => c.to_uppercase().bytes().next().unwrap() as u16,
    };
    let mut held = [0u8; 256];
    for m in &parts[..parts.len() - 1] {
        held[match *m { "ctrl" => VK_CONTROL.0, "shift" => VK_SHIFT.0, "alt" => VK_MENU.0, o => panic!("modifier {o}") } as usize] = 0x80;
    }
    let msg = if parts.contains(&"alt") && !parts.contains(&"ctrl") { WM_SYSKEYDOWN } else { WM_KEYDOWN };
    unsafe {
        let _ = SetKeyboardState(&held);
        SendMessageW(h, msg, Some(WPARAM(vk as usize)), Some(LPARAM(1)));
        let _ = SetKeyboardState(&[0u8; 256]);
    }
}

fn step(h: HWND, project: &std::path::Path, s: &str) {
    let (op, arg) = s.split_once(':').unwrap_or((s, ""));
    let xy = || {
        let (x, y) = arg.split_once(',').expect("X,Y");
        (x.trim().parse::<f32>().unwrap(), y.trim().parse::<f32>().unwrap())
    };
    let tool = |t: &str| tools::Tool::from_key(t).unwrap_or_else(|| panic!("tool {t}"));
    match op {
        "open" => { with_app(|a| a.open_file(&project.join(arg))); }
        "cmd" => {
            let id: &'static str = Box::leak(arg.to_owned().into_boxed_str());
            let action = with_app(|a| a.resolve(id)).unwrap_or(menu::Action::None);
            if action == menu::Action::None { println!("  UNBOUND {id}"); }
            run_command(h, Command::Action(if action == menu::Action::None { menu::Action::Cmd(id) } else { action }));
        }
        "tool" => { with_app(|a| a.show_tool(tool(arg))); }
        "hide" => { with_app(|a| {
            let t = Some(tool(arg));
            for slot in [&mut a.left_tool, &mut a.right_tool, &mut a.bottom_tool] { if *slot == t { *slot = None } }
        }); }
        "click" | "rclick" | "dblclick" | "hover" => {
            let hit = with_app(|a| a.hits.iter().rev().find(|(_, x)| format!("{x:?}") == arg).map(|(r, _)| *r)).flatten();
            match hit {
                Some(r) => mouse(h, r.x + r.w.min(80.) / 2., r.y + r.h / 2., op),
                None => println!("  no hit {arg}"),
            }
        }
        "at" | "rat" | "hat" => { let (x, y) = xy(); mouse(h, x, y, match op { "at" => "click", "rat" => "rclick", _ => "hover" }) }
        "key" => key(h, arg),
        "type" => for c in arg.encode_utf16() { unsafe { SendMessageW(h, WM_CHAR, Some(WPARAM(c as usize)), Some(LPARAM(1))); } },
        "wait" => pump(arg.parse().unwrap()),
        "theme" => { with_app(|a| a.theme = crate::theme::Theme::by_id(arg)); }
        "size" => { let (w, hh) = xy(); resize(h, w, hh) }
        "hits" => { with_app(|a| for (r, x) in &a.hits { println!("  {x:?} {:.0},{:.0} {:.0}x{:.0}", r.x, r.y, r.w, r.h) }); }
        "" => {}
        _ => panic!("unknown step {s}"),
    }
    invalidate(h);
    pump(30);
}

fn resize(h: HWND, w: f32, hh: f32) {
    let s = with_app(|a| a.gfx.dpi / 96.).unwrap_or(1.);
    unsafe {
        let _ = SetWindowPos(h, None, 0, 0, (w * s) as i32, (hh * s) as i32, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
    pump(50);
    with_app(|a| {
        a.width = w;
        a.height = hh;
    });
}

#[test]
#[ignore = "writes PNGs to OSIRIS_SNAPSHOT_DIR"]
fn parity_gallery() {
    let var = |k: &str| PathBuf::from(std::env::var_os(k).unwrap_or_else(|| panic!("set {k}")));
    let (out, project) = (var("OSIRIS_SNAPSHOT_DIR"), var("OSIRIS_PARITY_PROJECT"));
    let scenes = std::fs::read_to_string(var("OSIRIS_SCENES")).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    crate::state::set("theme", "dark");
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let hinst: HINSTANCE = GetModuleHandleW(PCWSTR::null()).unwrap_or_default().into();
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: w!("OsirisWorkbench"),
            ..Default::default()
        });
        create_workbench(Some(project.clone()), None, false).unwrap();
    }
    let h = with_app(|a| a.hwnd).unwrap();
    with_app(|a| runchooser::select_config(a.project.as_ref().unwrap(), "hrm"));
    resize(h, 1440., 900.);
    pump(1500);
    for line in scenes.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (name, steps) = line.split_once('|').unwrap_or((line, ""));
        let name = name.trim();
        if !name.starts_with('+') {
            for _ in 0..2 { key(h, "esc"); }
            with_app(|a| { if a.dialog.is_some() { a.close_dialog(); } a.menu = None; a.popup = None; });
        }
        println!("{name}");
        for s in steps.split(';').map(str::trim) { step(h, &project, s); }
        pump(250);
        with_app(|a| a.snapshot(&out.join(format!("{}.png", name.trim_start_matches('+')))).unwrap());
    }
    APP.with(|a| a.borrow_mut().take());
    unsafe { let _ = DestroyWindow(h); }
}
