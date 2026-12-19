//! Run with a graphical macOS session. Synthetic NSEvents stay inside this test window.
#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags as Flags, NSEventType};
    use objc2_foundation::{NSPoint, NSString};
    use osiris_win32_appkit::{
        Win32::{
            Foundation::*,
            UI::{Input::KeyboardAndMouse::GetKeyState, WindowsAndMessaging::*},
        },
        core::w,
        mac,
    };
    use std::cell::Cell;
    thread_local! {
        static SHELL: Cell<bool> = const {Cell::new(false)};
        static KEY: Cell<(usize,u8)> = const {Cell::new((0,0))};
    }
    unsafe extern "system" fn record(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == WM_COMMAND && wp.0 == mac::TERMINAL_FOCUSED {
            return LRESULT(SHELL.get() as isize);
        }
        if msg == WM_COMMAND {
            KEY.set((wp.0, 0));
            return LRESULT(0);
        }
        if matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN) {
            let down = |vk| (unsafe { GetKeyState(vk) } < 0) as u8;
            KEY.set((wp.0, down(17) + down(16) * 2 + down(18) * 4));
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(h, msg, wp, lp) }
    }
    let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
    let h = unsafe {
        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.lpfnWndProc = Some(record);
        wc.lpszClassName = w!("ShortcutProbe");
        RegisterClassExW(&wc);
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("ShortcutProbe"),
            w!("Osiris shortcut probe"),
            WS_OVERLAPPEDWINDOW,
            100,
            100,
            600,
            350,
            None,
            None,
            None,
            None,
        )
        .unwrap()
    };

    unsafe {
        ShowWindow(h, SW_SHOW);
    }
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(500));
        mac::defer(|| unsafe { PostQuitMessage(0) });
    });
    app.run();
    let window = app.keyWindow().expect("probe window must have keyboard focus");
    window.makeKeyAndOrderFront(None);
    objc2_foundation::NSRunLoop::mainRunLoop()
        .runUntilDate(&objc2_foundation::NSDate::dateWithTimeIntervalSinceNow(0.35));
    assert!(window.isKeyWindow());
    let c = Flags::Command;
    let s = Flags::Shift;
    let k = Flags::Control;
    let o = Flags::Option;
    let mut failures = 0;
    let mut checked = 0;
    for (code, letter, flags, expected, shell) in [
        (1, "s", c, (0x53, 1), false),
        (13, "w", c, (0x73, 1), false),
        (14, "e", c, (0x45, 1), false),
        (31, "O", c | s, (0x4e, 3), false),
        (3, "f", c, (0x46, 1), false),
        (3, "F", c | s, (0x46, 3), false),
        (11, "b", k | c, (0x78, 1), false),
        (15, "r", k, (0x79, 2), false),
        (2, "d", k, (0x78, 2), false),
        (15, "R", k | s, (0x79, 3), false),
        (2, "D", k | s, (0x78, 3), false),
        (43, ",", c, (0x53, 5), false),
        (37, "l", c, (0x47, 1), false),
        (5, "g", c, (0x72, 0), false),
        (5, "G", c | s, (0x72, 2), false),
        (18, "1", c, (0x31, 4), false),
        (21, "4", c, (0x34, 4), false),
        (29, "0", c, (0x30, 4), false),
        (6, "z", c, (0x5a, 1), false),
        (6, "Z", s | c, (0x5a, 3), false),
        (8, "c", c, (0x43, 1), false),
        (7, "x", c, (0x58, 1), false),
        (9, "v", c, (0x56, 1), false),
        (0, "a", c, (0x41, 1), false),
        (48, "\t", k, (9, 1), false),
        (48, "\t", k | s, (9, 3), false),
        (51, "\x7f", o, (8, 1), false),
        (19, "2", c, (0x32, 4), false),
        (20, "3", c, (0x33, 4), false),
        (23, "5", c, (0x35, 4), false),
        (22, "6", c, (0x36, 4), false),
        (26, "7", c, (0x37, 4), false),
        (28, "8", c, (0x38, 4), false),
        (25, "9", c, (0x39, 4), false),
        (31, "o", c, (0x4f, 1), false),
        (15, "r", c, (0x52, 1), false),
        (2, "d", c, (0x44, 1), false),
        (44, "/", c, (0xbf, 1), false),
        (45, "n", c, (0x2d, 4), false),
        (11, "b", c, (0x42, 1), false),
        (40, "k", c, (0x4b, 1), false),
        (40, "K", c | s, (0x4b, 3), false),
        (33, "[", c, (0x25, 5), false),
        (30, "]", c, (0x27, 5), false),
        (33, "{", c | s, (0x25, 6), false),
        (30, "}", c | s, (0x27, 6), false),
        (123, "\u{f702}", c, (0x24, 0), false),
        (124, "\u{f703}", c, (0x23, 0), false),
        (126, "\u{f700}", c, (0x24, 1), false),
        (125, "\u{f701}", c, (0x23, 1), false),
        (123, "\u{f702}", o, (0x25, 1), false),
        (124, "\u{f703}", o, (0x27, 1), false),
        (126, "\u{f700}", o, (0x57, 1), false),
        (125, "\u{f701}", o, (0x57, 3), false),
        (120, "\u{f705}", c, (0x71, 1), false),
        (100, "\u{f70b}", c, (0x77, 1), false),
        (100, "\u{f70b}", s, (0x77, 2), false),
        (100, "\u{f70b}", Flags::empty(), (0x77, 0), false),
        (98, "\u{f70a}", Flags::empty(), (0x76, 0), false),
        (101, "\u{f70c}", Flags::empty(), (0x78, 0), false),
        (111, "\u{f70f}", o, (0x7b, 4), false),
        (97, "\u{f709}", s, (0x75, 2), false),
        (15, "r", k, (0x52, 1), true),
        (2, "d", k, (0x44, 1), true),
    ] {
        checked += 1;
        SHELL.set(shell);
        KEY.set((0, 0));
        let text = NSString::from_str(letter);
        let event=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,NSPoint::new(0.,0.),flags,0.,window.windowNumber(),None,&text,&text,false,code).unwrap();
        app.sendEvent(&event);
        if KEY.get() != expected {
            eprintln!("code={code} {letter:?} {flags:?} shell={shell}: {:?} expected {expected:?}", KEY.get());
            failures += 1;
        }
    }
    let help = app.helpMenu().unwrap();
    for (name, id) in [("What's New", mac::SHOW_NOTES), ("Check for Updates…", mac::CHECK_UPDATES)] {
        let index = help.indexOfItemWithTitle(&NSString::from_str(name));
        assert!(index >= 0);
        help.performActionForItemAtIndex(index);
        assert_eq!(KEY.get(), (id, 0));
    }
    unsafe {
        let _ = DestroyWindow(h);
    }
    assert_eq!(failures, 0);
    println!("AppKit shortcut dispatch passed for {checked} cases");
}
