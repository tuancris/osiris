//! The AppKit side: one `NSWindow` per workbench window, a flipped view that turns AppKit
//! events into window messages, the main-queue message pump, timers, the menu bar, IME and
//! the macOS keymap (⌘ for Ctrl, ⌥ for Alt, plus the JetBrains macOS bindings that differ).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::*;

use crate::mac::ffi::{self, CGContextRef};
use crate::w::foundation::*;
use crate::w::wam::*;

// Opaque Core Graphics type returned by NSGraphicsContext.CGContext.
#[repr(C)]
struct CGContext {
    opaque: [u8; 0],
}

unsafe impl objc2::encode::RefEncode for CGContext {
    const ENCODING_REF: objc2::encode::Encoding =
        objc2::encode::Encoding::Pointer(&objc2::encode::Encoding::Struct("CGContext", &[]));
}

#[repr(C)]
struct CGImage {
    opaque: [u8; 0],
}

unsafe impl objc2::encode::RefEncode for CGImage {
    const ENCODING_REF: objc2::encode::Encoding =
        objc2::encode::Encoding::Pointer(&objc2::encode::Encoding::Struct("CGImage", &[]));
}

// ------------------------------------------------------------------------------- dispatch

#[allow(non_camel_case_types)]
type dispatch_object = *mut c_void;

#[link(name = "System", kind = "dylib")]
unsafe extern "C" {
    static _dispatch_main_q: c_void;
    static _dispatch_source_type_timer: c_void;
    fn dispatch_async_f(q: *const c_void, ctx: *mut c_void, f: extern "C" fn(*mut c_void));
    fn dispatch_source_create(kind: *const c_void, handle: usize, mask: usize, q: *const c_void) -> dispatch_object;
    fn dispatch_source_set_timer(s: dispatch_object, start: u64, interval: u64, leeway: u64);
    fn dispatch_source_set_event_handler_f(s: dispatch_object, f: extern "C" fn(*mut c_void));
    fn dispatch_source_cancel(s: dispatch_object);
    fn dispatch_set_context(o: dispatch_object, ctx: *mut c_void);
    fn dispatch_resume(o: dispatch_object);
    fn dispatch_release(o: dispatch_object);
    fn dispatch_time(when: u64, delta: i64) -> u64;
    fn pthread_main_np() -> i32;
}

fn main_q() -> *const c_void {
    unsafe { &_dispatch_main_q as *const c_void }
}

pub(crate) fn is_main() -> bool {
    unsafe { pthread_main_np() != 0 }
}

fn on_main(f: impl FnOnce() + Send + 'static) {
    if is_main() {
        f();
        return;
    }
    defer(f);
}

pub fn defer(f: impl FnOnce() + Send + 'static) {
    extern "C" fn run(ctx: *mut c_void) {
        let f = unsafe { Box::from_raw(ctx as *mut Box<dyn FnOnce() + Send>) };
        f();
    }
    let b: Box<Box<dyn FnOnce() + Send>> = Box::new(Box::new(f));
    unsafe { dispatch_async_f(main_q(), Box::into_raw(b) as *mut c_void, run) };
}

// ------------------------------------------------------------------------------- state

/// Title bar height of the workbench (`paint::TITLE_H`): the traffic lights sit in its middle
/// and clicks there go to the workbench, not AppKit's title bar.
const TITLE_H: f64 = 40.0;

struct NsWin {
    window: Retained<OsirisWindow>,
    view: Retained<OsirisView>,
}

struct Win {
    proc: WNDPROC,
    class: String,
    style: u32,
    title: String,
    props: HashMap<String, HANDLE>,
    ns: Option<NsWin>,
    size: (i32, i32),
}

#[derive(Default)]
struct Mods {
    shift: bool,
    ctrl: bool,
    cmd: bool,
    opt: bool,
    caps: bool,
}

/// Windows modifier state reported while a translated key is dispatched.
#[derive(Clone, Copy)]
struct Forced {
    ctrl: bool,
    shift: bool,
    alt: bool,
}

thread_local! {
    static CLASSES: RefCell<HashMap<String, WNDPROC>> = RefCell::new(HashMap::new());
    static WINS: RefCell<HashMap<usize, Win>> = RefCell::new(HashMap::new());
    static MODS: RefCell<Mods> = RefCell::new(Mods::default());
    static FORCED: Cell<Option<Forced>> = const { Cell::new(None) };
    /// The physical key being handled: key, ⌘, ⌃, ⇧, ⌥.
    static RAW: Cell<Option<(u16, bool, bool, bool, bool)>> = const { Cell::new(None) };
    static BUTTONS: Cell<u32> = const { Cell::new(0) };
    static CG: Cell<CGContextRef> = const { Cell::new(std::ptr::null_mut()) };
    static TIMERS: RefCell<HashMap<(usize, usize), (usize, usize)>> = RefCell::new(HashMap::new());
    static UNHANDLED: Cell<bool> = const { Cell::new(false) };
    static MAIN: Cell<usize> = const { Cell::new(0) };
    static DELEGATE: RefCell<Option<Retained<OsirisDelegate>>> = const { RefCell::new(None) };
    static CARET: Cell<Option<(f32, f32, f32)>> = const { Cell::new(None) };
    static TERMINAL_KEYS: Cell<bool> = const { Cell::new(false) };
    static MENU_ACTIONS: RefCell<Vec<MenuAction>> = const { RefCell::new(Vec::new()) };
    static CURSOR: Cell<usize> = const { Cell::new(0) };
    static WHEEL: Cell<(f64, f64)> = const { Cell::new((0.0, 0.0)) };
    static RECENT: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
    static ACCEPT_FILES: Cell<bool> = const { Cell::new(false) };
}

static NEXT_HWND: AtomicUsize = AtomicUsize::new(0x1_0000);
static QUIT: AtomicBool = AtomicBool::new(false);
static QUEUE: Mutex<VecDeque<(usize, u32, usize, isize)>> = Mutex::new(VecDeque::new());
static SCHEDULED: AtomicBool = AtomicBool::new(false);
/// The main window, readable from any thread (for `GetForegroundWindow` comparisons).
static MAIN_HWND: AtomicUsize = AtomicUsize::new(0);

fn id(h: HWND) -> usize {
    h.0 as usize
}

fn hwnd(id: usize) -> HWND {
    HWND(id as *mut c_void)
}

fn with_ns<R>(h: HWND, f: impl FnOnce(&OsirisWindow, &OsirisView) -> R) -> Option<R> {
    let pair = WINS.with(|w| w.borrow().get(&id(h)).and_then(|w| w.ns.as_ref().map(|n| (n.window.clone(), n.view.clone()))));
    pair.map(|(w, v)| f(&w, &v))
}

fn main_ns() -> Option<(Retained<OsirisWindow>, Retained<OsirisView>)> {
    let m = MAIN.get();
    WINS.with(|w| w.borrow().get(&m).and_then(|w| w.ns.as_ref().map(|n| (n.window.clone(), n.view.clone()))))
}

// ------------------------------------------------------------------------------- messages

pub(crate) fn register_class(name: &str, proc: WNDPROC) {
    CLASSES.with(|c| c.borrow_mut().insert(name.to_owned(), proc));
}

pub(crate) fn exists(h: HWND) -> bool {
    WINS.with(|w| w.borrow().contains_key(&id(h)))
}

/// Calls the window procedure; no borrow is held across the call, so it may re-enter.
pub(crate) fn call(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let proc = WINS.with(|w| w.borrow().get(&id(h)).and_then(|w| w.proc));
    match proc {
        Some(p) => unsafe { p(h, msg, wp, lp) },
        None => def_window_proc(h, msg, wp, lp),
    }
}

pub(crate) fn def_window_proc(h: HWND, msg: u32, _wp: WPARAM, _lp: LPARAM) -> LRESULT {
    match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_SYSCHAR => {
            UNHANDLED.set(true);
            LRESULT(0)
        }
        WM_CLOSE => {
            destroy_window(h);
            LRESULT(0)
        }
        WM_NCHITTEST => LRESULT(HTCLIENT as isize),
        _ => LRESULT(0),
    }
}

pub(crate) fn send(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if !is_main() {
        post(h, msg, wp, lp);
        return LRESULT(0);
    }
    call(h, msg, wp, lp)
}

/// Queues a message for the main thread. Repeats of a parameterless message already waiting
/// (run output, "files indexed") fold into one, as they only ask for a poll and a repaint.
pub(crate) fn post(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) {
    let h = if h.0.is_null() { MAIN_HWND.load(Ordering::Relaxed) } else { id(h) };
    {
        let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        let entry = (h, msg, wp.0, lp.0);
        if !(wp.0 == 0 && lp.0 == 0 && q.contains(&entry)) {
            q.push_back(entry);
        }
    }
    if !SCHEDULED.swap(true, Ordering::AcqRel) {
        unsafe { dispatch_async_f(main_q(), std::ptr::null_mut(), drain) };
    }
}

extern "C" fn drain(_: *mut c_void) {
    SCHEDULED.store(false, Ordering::Release);
    loop {
        let next = QUEUE.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
        let Some((h, msg, wp, lp)) = next else { break };
        if msg == WM_QUIT {
            continue;
        }
        call(hwnd(h), msg, WPARAM(wp), LPARAM(lp));
    }
}

pub(crate) fn post_quit(_code: i32) {
    QUIT.store(true, Ordering::Release);
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    app.stop(None);
    // `stop:` takes effect after the current event; wake the loop with one.
    if let Some(ev) = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
        NSEventType::ApplicationDefined,
        NSPoint::new(0.0, 0.0),
        NSEventModifierFlags::empty(),
        0.0,
        0,
        None,
        0,
        0,
        0,
    ) {
        app.postEvent_atStart(&ev, true);
    }
}

pub(crate) fn run_loop() {
    if QUIT.load(Ordering::Acquire) {
        return;
    }
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    app.run();
}

// ------------------------------------------------------------------------------- timers

extern "C" fn timer_fired(ctx: *mut c_void) {
    let (h, tid) = unsafe { *(ctx as *const (usize, usize)) };
    if TIMERS.with(|t| t.borrow().contains_key(&(h, tid))) {
        call(hwnd(h), WM_TIMER, WPARAM(tid), LPARAM(0));
    }
}

extern "C" fn timer_free(ctx: *mut c_void) {
    drop(unsafe { Box::from_raw(ctx as *mut (usize, usize)) });
}

#[link(name = "System", kind = "dylib")]
unsafe extern "C" {
    fn dispatch_source_set_cancel_handler_f(s: dispatch_object, f: extern "C" fn(*mut c_void));
}

/// Win32 timers on the main dispatch queue: they keep firing during live resize and menus.
/// Setting an existing id restarts it with the new period, as `SetTimer` does.
pub(crate) fn set_timer(h: HWND, tid: usize, ms: u32) {
    if !is_main() {
        let raw = id(h);
        on_main(move || set_timer(hwnd(raw), tid, ms));
        return;
    }
    let key = (id(h), tid);
    let ns = ms.max(10) as u64 * 1_000_000;
    let existing = TIMERS.with(|t| t.borrow().get(&key).copied());
    unsafe {
        let src = match existing {
            Some((src, _)) => src as dispatch_object,
            None => {
                let src = dispatch_source_create(&_dispatch_source_type_timer as *const c_void, 0, 0, main_q());
                if src.is_null() {
                    return;
                }
                let ctx = Box::into_raw(Box::new(key)) as *mut c_void;
                dispatch_set_context(src, ctx);
                dispatch_source_set_event_handler_f(src, timer_fired);
                dispatch_source_set_cancel_handler_f(src, timer_free);
                TIMERS.with(|t| t.borrow_mut().insert(key, (src as usize, ctx as usize)));
                dispatch_resume(src);
                src
            }
        };
        dispatch_source_set_timer(src, dispatch_time(0, ns as i64), ns, ns / 10);
    }
}

pub(crate) fn kill_timer(h: HWND, tid: usize) {
    if !is_main() {
        let raw = id(h);
        on_main(move || kill_timer(hwnd(raw), tid));
        return;
    }
    if let Some((src, _)) = TIMERS.with(|t| t.borrow_mut().remove(&(id(h), tid))) {
        unsafe {
            dispatch_source_cancel(src as dispatch_object);
            dispatch_release(src as dispatch_object);
        }
    }
}

// ------------------------------------------------------------------------------- windows

fn primary_height() -> f64 {
    MainThreadMarker::new()
        .and_then(|mtm| NSScreen::screens(mtm).firstObject())
        .map(|s| s.frame().size.height)
        .unwrap_or(900.0)
}

pub(crate) fn screen_size() -> (i32, i32) {
    MainThreadMarker::new()
        .and_then(|mtm| NSScreen::mainScreen(mtm))
        .map(|s| {
            let f = s.visibleFrame();
            (f.size.width as i32, f.size.height as i32)
        })
        .unwrap_or((1440, 900))
}

/// Win32 screen rectangles are y-down from the primary screen's top-left.
fn to_cocoa(x: i32, y: i32, w: i32, h: i32) -> NSRect {
    let ph = primary_height();
    NSRect::new(NSPoint::new(x as f64, ph - (y + h) as f64), NSSize::new(w as f64, h as f64))
}

fn from_cocoa(r: NSRect) -> RECT {
    let ph = primary_height();
    let top = (ph - (r.origin.y + r.size.height)).round() as i32;
    RECT { left: r.origin.x.round() as i32, top, right: (r.origin.x + r.size.width).round() as i32, bottom: top + r.size.height.round() as i32 }
}

fn on_some_screen(r: NSRect, mtm: MainThreadMarker) -> bool {
    NSScreen::screens(mtm).iter().any(|s| {
        let f = s.visibleFrame();
        let ix = (r.origin.x + r.size.width).min(f.origin.x + f.size.width) - r.origin.x.max(f.origin.x);
        let iy = (r.origin.y + r.size.height).min(f.origin.y + f.size.height) - r.origin.y.max(f.origin.y);
        ix > 120.0 && iy > 80.0
    })
}

pub(crate) fn create_window(class: &str, title: &str, style: u32, x: i32, y: i32, w: i32, h: i32) -> Option<HWND> {
    let raw = NEXT_HWND.fetch_add(0x10, Ordering::Relaxed);
    let h_ = hwnd(raw);
    let proc = CLASSES.with(|c| c.borrow().get(class).copied().flatten());
    let size = (if w == CW_USEDEFAULT { 1280 } else { w }, if h == CW_USEDEFAULT { 820 } else { h });
    let mut win = Win { proc, class: class.to_owned(), style, title: title.to_owned(), props: HashMap::new(), ns: None, size };
    // Registered classes get a real window; "STATIC" (tests, off-screen painting) does not.
    let real = proc.is_some() && is_main();
    if real {
        let mtm = MainThreadMarker::new()?;
        ensure_app(mtm);
        let mut frame = if x == CW_USEDEFAULT || y == CW_USEDEFAULT { NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(size.0 as f64, size.1 as f64)) } else { to_cocoa(x, y, size.0, size.1) };
        let center = x == CW_USEDEFAULT || !on_some_screen(frame, mtm);
        if center {
            frame.origin = NSPoint::new(0.0, 0.0);
        }
        let (window, view) = make_window(mtm, raw, frame, title);
        if center {
            window.center();
        }
        win.ns = Some(NsWin { window, view });
        if MAIN.get() == 0 {
            MAIN.set(raw);
            MAIN_HWND.store(raw, Ordering::Relaxed);
        }
    }
    WINS.with(|ws| ws.borrow_mut().insert(raw, win));
    if real {
        call(h_, WM_CREATE, WPARAM(0), LPARAM(0));
        let mut mm = MINMAXINFO::default();
        call(h_, WM_GETMINMAXINFO, WPARAM(0), LPARAM(&mut mm as *mut MINMAXINFO as isize));
        if mm.ptMinTrackSize.x > 0 {
            with_ns(h_, |w, _| w.setContentMinSize(NSSize::new(mm.ptMinTrackSize.x as f64, mm.ptMinTrackSize.y as f64)));
        }
    }
    Some(h_)
}

fn make_window(mtm: MainThreadMarker, raw: usize, frame: NSRect, title: &str) -> (Retained<OsirisWindow>, Retained<OsirisView>) {
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable | NSWindowStyleMask::Resizable | NSWindowStyleMask::FullSizeContentView;
    let window: Retained<OsirisWindow> = unsafe {
        msg_send![
            super(OsirisWindow::alloc(mtm).set_ivars(WindowIvars { hwnd: Cell::new(raw), pressed: Cell::new(false) })),
            initWithContentRect: frame,
            styleMask: style,
            backing: NSBackingStoreType::Buffered,
            defer: false
        ]
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&NSString::from_str(title));
    window.setTitlebarAppearsTransparent(true);
    window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    window.setMovableByWindowBackground(false);
    window.setCollectionBehavior(NSWindowCollectionBehavior::FullScreenPrimary);
    window.setTabbingMode(NSWindowTabbingMode::Disallowed);
    window.setAcceptsMouseMovedEvents(true);
    let view = OsirisView::new(mtm, raw, NSRect::new(NSPoint::new(0.0, 0.0), frame.size));
    window.setContentView(Some(&view));
    window.makeFirstResponder(Some(&view));
    DELEGATE.with(|d| {
        if let Some(d) = d.borrow().as_ref() {
            window.setDelegate(Some(ProtocolObject::from_ref(&**d)));
        }
    });
    (window, view)
}

pub(crate) fn destroy_window(h: HWND) {
    let removed = WINS.with(|w| w.borrow().contains_key(&id(h)));
    if !removed {
        return;
    }
    let timers: Vec<usize> = TIMERS.with(|t| t.borrow().keys().filter(|(w, _)| *w == id(h)).map(|(_, t)| *t).collect());
    for t in timers {
        kill_timer(h, t);
    }
    call(h, WM_DESTROY, WPARAM(0), LPARAM(0));
    let win = WINS.with(|w| w.borrow_mut().remove(&id(h)));
    if MAIN.get() == id(h) {
        let next = workbench_windows().first().map(|(h, _)| id(*h)).unwrap_or_default();
        MAIN.set(next);
        MAIN_HWND.store(next, Ordering::Relaxed);
    }
    if let Some(Win { ns: Some(ns), .. }) = win {
        let was_tabbed = ns.window.tabbedWindows().is_some_and(|tabs| tabs.len() > 1);
        ns.window.setDelegate(None);
        ns.window.orderOut(None);
        ns.window.close();
        if was_tabbed {
            defer(|| {
                for (_, window) in workbench_windows() {
                    place_traffic_lights(&window);
                }
            });
        }
    }
}

pub(crate) fn show_window(h: HWND, cmd: i32) -> bool {
    let Some(mtm) = MainThreadMarker::new() else { return false };
    let was = is_visible(h);
    with_ns(h, |w, _| {
        match SHOW_WINDOW_CMD(cmd) {
            SW_HIDE => w.orderOut(None),
            SW_MINIMIZE | SW_SHOWMINIMIZED => w.miniaturize(None),
            SW_MAXIMIZE => {
                if !w.isVisible() {
                    w.makeKeyAndOrderFront(None);
                }
                if !w.isZoomed() {
                    w.zoom(None);
                }
            }
            SW_RESTORE => {
                if w.isMiniaturized() {
                    w.deminiaturize(None);
                } else if w.isZoomed() {
                    w.zoom(None);
                }
                w.makeKeyAndOrderFront(None);
            }
            SW_SHOWNOACTIVATE | SW_SHOWNA => w.orderFront(None),
            _ => w.makeKeyAndOrderFront(None),
        }
        if cmd != SW_HIDE.0 && cmd != SW_SHOWNOACTIVATE.0 && cmd != SW_SHOWNA.0 {
            #[allow(deprecated)]
            NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
        }
        place_traffic_lights(w);
    });
    was
}

pub(crate) fn is_zoomed(h: HWND) -> bool {
    with_ns(h, |w, _| w.isZoomed() || w.styleMask().contains(NSWindowStyleMask::FullScreen)).unwrap_or(false)
}

pub(crate) fn is_iconic(h: HWND) -> bool {
    with_ns(h, |w, _| w.isMiniaturized()).unwrap_or(false)
}

pub(crate) fn is_visible(h: HWND) -> bool {
    with_ns(h, |w, _| w.isVisible()).unwrap_or_else(|| exists(h))
}

pub(crate) fn client_size(h: HWND) -> (i32, i32) {
    with_ns(h, |_, v| {
        let b = v.bounds();
        (b.size.width as i32, b.size.height as i32)
    })
    .unwrap_or_else(|| WINS.with(|w| w.borrow().get(&id(h)).map(|w| w.size).unwrap_or((0, 0))))
}

pub(crate) fn window_rect(h: HWND) -> Option<RECT> {
    with_ns(h, |w, _| from_cocoa(w.frame())).or_else(|| {
        WINS.with(|w| w.borrow().get(&id(h)).map(|w| RECT { left: 0, top: 0, right: w.size.0, bottom: w.size.1 }))
    })
}

/// The frame without zoom or full screen, for saving the window position.
pub(crate) fn normal_rect(h: HWND) -> Option<RECT> {
    with_ns(h, |w, _| from_cocoa(w.frame())).or_else(|| window_rect(h))
}

pub(crate) fn set_window_rect(h: HWND, pos: Option<(i32, i32)>, size: Option<(i32, i32)>) {
    let done = with_ns(h, |w, _| {
        let cur = from_cocoa(w.frame());
        let (x, y) = pos.unwrap_or((cur.left, cur.top));
        let (cx, cy) = size.unwrap_or((cur.right - cur.left, cur.bottom - cur.top));
        w.setFrame_display(to_cocoa(x, y, cx.max(100), cy.max(100)), true);
    });
    if done.is_none()
        && let Some(s) = size
    {
        WINS.with(|w| {
            if let Some(w) = w.borrow_mut().get_mut(&id(h)) {
                w.size = s;
            }
        });
    }
}

pub(crate) fn style(h: HWND) -> u32 {
    WINS.with(|w| w.borrow().get(&id(h)).map(|w| w.style).unwrap_or(0))
}

pub(crate) fn set_style(h: HWND, s: u32) -> u32 {
    WINS.with(|w| w.borrow_mut().get_mut(&id(h)).map(|w| std::mem::replace(&mut w.style, s)).unwrap_or(0))
}

pub(crate) fn set_title(h: HWND, t: &str) {
    WINS.with(|w| {
        if let Some(w) = w.borrow_mut().get_mut(&id(h)) {
            w.title = t.to_owned();
        }
    });
    // Mission Control, the Window menu and ⌘` list windows by title.
    with_ns(h, |w, _| w.setTitle(&NSString::from_str(t)));
}

pub(crate) fn class_name(h: HWND) -> String {
    WINS.with(|w| w.borrow().get(&id(h)).map(|w| w.class.clone()).unwrap_or_default())
}

pub(crate) fn set_prop(h: HWND, k: &str, v: HANDLE) {
    WINS.with(|w| {
        if let Some(w) = w.borrow_mut().get_mut(&id(h)) {
            if v.0.is_null() {
                w.props.remove(k);
            } else {
                w.props.insert(k.to_owned(), v);
            }
        }
    });
}

pub(crate) fn get_prop(h: HWND, k: &str) -> HANDLE {
    WINS.with(|w| w.borrow().get(&id(h)).and_then(|w| w.props.get(k).copied()).unwrap_or_default())
}

pub(crate) fn invalidate(h: HWND) {
    if !is_main() {
        let raw = id(h);
        on_main(move || invalidate(hwnd(raw)));
        return;
    }
    with_ns(h, |_, v| v.setNeedsDisplay(true));
}

pub(crate) fn update_now(h: HWND) {
    with_ns(h, |_, v| v.displayIfNeeded());
}

pub(crate) fn cursor_pos() -> (i32, i32) {
    let Some((w, v)) = main_ns() else { return (0, 0) };
    let p = w.mouseLocationOutsideOfEventStream();
    let p = v.convertPoint_fromView(p, None);
    (p.x.round() as i32, p.y.round() as i32)
}

pub(crate) fn set_cursor(id: usize) {
    let Some(_mtm) = MainThreadMarker::new() else { return };
    CURSOR.set(id);
    let c = match id {
        32513 => NSCursor::IBeamCursor(),
        32649 => NSCursor::pointingHandCursor(),
        32644 => resize_cursor(true),
        32645 => resize_cursor(false),
        32646 => NSCursor::openHandCursor(),
        32648 => NSCursor::operationNotAllowedCursor(),
        32515 => NSCursor::crosshairCursor(),
        32642 | 32643 => {
            // The diagonal resize cursors are private before macOS 15.
            let name = if id == 32642 { sel!(_windowResizeNorthWestSouthEastCursor) } else { sel!(_windowResizeNorthEastSouthWestCursor) };
            let cls = NSCursor::class();
            let has: bool = unsafe { msg_send![cls, respondsToSelector: name] };
            if has {
                let c: Option<Retained<NSCursor>> = unsafe { msg_send![cls, performSelector: name] };
                c.unwrap_or_else(NSCursor::arrowCursor)
            } else {
                NSCursor::crosshairCursor()
            }
        }
        _ => NSCursor::arrowCursor(),
    };
    c.set();
}

#[allow(deprecated)]
fn resize_cursor(horizontal: bool) -> Retained<NSCursor> {
    if horizontal { NSCursor::resizeLeftRightCursor() } else { NSCursor::resizeUpDownCursor() }
}

pub(crate) fn activate(h: HWND) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    with_ns(h, |w, _| {
        if w.isMiniaturized() {
            w.deminiaturize(None);
        }
        w.makeKeyAndOrderFront(None);
    });
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
}

pub(crate) fn foreground() -> HWND {
    let Some(mtm) = MainThreadMarker::new() else { return HWND::default() };
    let app = NSApplication::sharedApplication(mtm);
    if !app.isActive() {
        return HWND::default();
    }
    app.keyWindow()
        .and_then(|k| k.downcast::<OsirisWindow>().ok())
        .map(|w| hwnd(w.ivars().hwnd.get()))
        .unwrap_or_default()
}

fn workbench_windows() -> Vec<(HWND, Retained<OsirisWindow>)> {
    let mut windows: Vec<_> = WINS.with(|windows| {
        windows.borrow().iter().filter_map(|(&id, win)| {
            let ns = win.ns.as_ref()?;
            (win.class == "OsirisWorkbench").then(|| (hwnd(id), ns.window.clone()))
        }).collect()
    });
    windows.sort_by_key(|(h, _)| id(*h));
    windows
}

pub fn merge_workbench_windows(h: HWND) -> bool {
    let windows = workbench_windows();
    if windows.len() < 2 {
        return false;
    }
    with_ns(h, |window, _| {
        window.setTabbingMode(NSWindowTabbingMode::Preferred);
        for (other, tab) in windows {
            if other != h && !window.tabbedWindows().is_some_and(|tabs| tabs.iter().any(|w| w.windowNumber() == tab.windowNumber())) {
                if tab.isMiniaturized() {
                    tab.deminiaturize(None);
                }
                tab.setTabbingMode(NSWindowTabbingMode::Preferred);
                window.addTabbedWindow_ordered(&tab, NSWindowOrderingMode::Above);
            }
        }
        if let Some(tabs) = window.tabbedWindows() {
            for tab in tabs.iter() {
                place_traffic_lights(&tab);
            }
        }
        window.makeKeyAndOrderFront(None);
    }).is_some()
}

pub fn switch_workbench_window(h: HWND, previous: bool, tabs_only: bool) -> bool {
    let windows = if tabs_only {
        with_ns(h, |w, _| {
            w.tabbedWindows().into_iter().flat_map(|tabs| tabs.to_vec())
                .filter_map(|w| w.downcast::<OsirisWindow>().ok())
                .map(|w| (hwnd(w.ivars().hwnd.get()), w))
                .collect::<Vec<_>>()
        }).unwrap_or_default()
    } else {
        workbench_windows()
    };
    let Some(index) = windows.iter().position(|(candidate, _)| *candidate == h) else { return false };
    if windows.len() < 2 {
        return false;
    }
    let next = if previous { windows.len() - 1 } else { 1 };
    activate(windows[(index + next) % windows.len()].0);
    true
}

pub(crate) fn request_attention() {
    if let Some(mtm) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(mtm);
        if !app.isActive() {
            app.requestUserAttention(NSRequestUserAttentionType::InformationalRequest);
        }
    }
}

pub(crate) fn double_click_ms() -> u32 {
    (NSEvent::doubleClickInterval() * 1000.0) as u32
}

pub(crate) fn beep() {
    NSBeep();
}

pub(crate) fn accept_files(h: HWND, on: bool) {
    ACCEPT_FILES.set(on);
    with_ns(h, |_, v| {
        if on {
            let types = NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]);
            v.registerForDraggedTypes(&types);
        } else {
            v.unregisterDraggedTypes();
        }
    });
}

pub(crate) fn current_cg_context() -> CGContextRef {
    CG.get()
}

// ------------------------------------------------------------------------------- appearance

pub(crate) fn system_dark() -> bool {
    let d = NSUserDefaults::standardUserDefaults();
    d.stringForKey(&NSString::from_str("AppleInterfaceStyle")).is_some_and(|s| s.to_string().eq_ignore_ascii_case("dark"))
}

pub(crate) fn set_dark(h: HWND, dark: bool) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let name = unsafe { if dark { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } };
    let Some(appearance) = NSAppearance::appearanceNamed(name) else { return };
    NSApplication::sharedApplication(mtm).setAppearance(Some(&appearance));
    with_ns(h, |w, _| {
        w.setAppearance(Some(&appearance));
        let bg = if dark { NSColor::colorWithSRGBRed_green_blue_alpha(0.118, 0.122, 0.133, 1.0) } else { NSColor::colorWithSRGBRed_green_blue_alpha(0.97, 0.97, 0.97, 1.0) };
        w.setBackgroundColor(Some(&bg));
    });
}

/// Centres the traffic lights in the 40 px title bar, as JetBrains IDEs do on macOS. AppKit
/// lays the title bar out again on resize, focus and full-screen changes, so this repeats.
fn place_traffic_lights(window: &NSWindow) {
    let mut style = window.styleMask();
    if style.contains(NSWindowStyleMask::FullScreen) {
        return;
    }
    // A grouped window needs AppKit to reserve space for its tab strip. A
    // standalone window uses that space for the workbench's own title bar.
    let tabbed = window.tabbedWindows().is_some_and(|tabs| tabs.len() > 1);
    if style.contains(NSWindowStyleMask::FullSizeContentView) == tabbed {
        style.set(NSWindowStyleMask::FullSizeContentView, !tabbed);
        window.setStyleMask(style);
        window.setTitlebarAppearsTransparent(!tabbed);
    }
    if tabbed {
        return;
    }
    let Some(close) = window.standardWindowButton(NSWindowButton::CloseButton) else { return };
    let Some(mini) = window.standardWindowButton(NSWindowButton::MiniaturizeButton) else { return };
    let Some(zoom) = window.standardWindowButton(NSWindowButton::ZoomButton) else { return };
    let Some(container) = (unsafe { close.superview().and_then(|bar| bar.superview()) }) else { return };
    let window_h = window.frame().size.height;
    let mut bar = container.frame();
    bar.size.height = TITLE_H;
    bar.origin.y = window_h - TITLE_H;
    container.setFrame(bar);
    let spacing = (mini.frame().origin.x - close.frame().origin.x).clamp(18.0, 26.0);
    let mut x = 14.0;
    for button in [&close, &mini, &zoom] {
        let size = button.frame().size;
        button.setFrameOrigin(NSPoint::new(x, ((TITLE_H - size.height) / 2.0).round()));
        x += spacing;
    }
}

/// Points the workbench leaves free on the left of its title bar for the traffic lights
/// (none in full screen, where AppKit hides them).
pub fn traffic_lights_width(h: HWND) -> f32 {
    with_ns(h, |w, _| {
        let style = w.styleMask();
        if style.contains(NSWindowStyleMask::FullScreen) || !style.contains(NSWindowStyleMask::FullSizeContentView) {
            return 0.0;
        }
        match w.standardWindowButton(NSWindowButton::ZoomButton) {
            Some(z) => (z.frame().origin.x + z.frame().size.width + 14.0) as f32,
            None => 78.0,
        }
    })
    .unwrap_or(0.0)
}

pub fn full_screen(h: HWND) -> bool {
    with_ns(h, |w, _| w.styleMask().contains(NSWindowStyleMask::FullScreen)).unwrap_or(false)
}

pub fn toggle_full_screen(h: HWND) {
    with_ns(h, |w, _| w.toggleFullScreen(None));
}

// ------------------------------------------------------------------------------- services

pub fn pasteboard_text() -> Option<String> {
    let pb = NSPasteboard::generalPasteboard();
    pb.stringForType(unsafe { NSPasteboardTypeString }).map(|s| s.to_string())
}

/// Files copied in Finder (file URLs on the general pasteboard).
pub fn pasteboard_files() -> Vec<PathBuf> {
    let pb = NSPasteboard::generalPasteboard();
    let Some(items) = pb.pasteboardItems() else { return Vec::new() };
    let kind = unsafe { NSPasteboardTypeFileURL };
    items
        .iter()
        .filter_map(|item| item.stringForType(kind))
        .filter_map(|url| NSURL::URLWithString(&url))
        .filter_map(|url| url.path().map(|p| PathBuf::from(p.to_string())))
        .collect()
}

/// Whether the general pasteboard holds a picture (PNG or TIFF: screenshots, "Copy Image").
pub fn pasteboard_has_image() -> bool {
    let pb = NSPasteboard::generalPasteboard();
    let types = NSArray::from_slice(&[unsafe { NSPasteboardTypePNG }, unsafe { NSPasteboardTypeTIFF }]);
    pb.availableTypeFromArray(&types).is_some()
}

/// The pasteboard's picture as PNG bytes: PNG data as it is, TIFF (what screenshots and most
/// apps copy) converted through `NSBitmapImageRep`.
pub fn pasteboard_png() -> Option<Vec<u8>> {
    let pb = NSPasteboard::generalPasteboard();
    if let Some(data) = pb.dataForType(unsafe { NSPasteboardTypePNG }) {
        let bytes = data.to_vec();
        if bytes.starts_with(b"\x89PNG") {
            return Some(bytes);
        }
    }
    let tiff = pb.dataForType(unsafe { NSPasteboardTypeTIFF })?;
    let rep = NSBitmapImageRep::imageRepWithData(&tiff)?;
    let png = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
    Some(png.to_vec())
}

pub fn set_pasteboard_text(t: &str) {
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    pb.setString_forType(&NSString::from_str(t), unsafe { NSPasteboardTypeString });
}

/// Adds an HTML form of the text that was just copied, for apps that paste colours.
pub fn add_pasteboard_html(html: &str) {
    let pb = NSPasteboard::generalPasteboard();
    // Without a charset, apps read the bytes as Latin-1.
    let page = format!("<meta charset=\"utf-8\">{html}");
    pb.setString_forType(&NSString::from_str(&page), unsafe { NSPasteboardTypeHTML });
}

/// Files for Finder and other apps; `text` goes with them for editors and terminals.
pub fn set_pasteboard_files(paths: &[PathBuf], text: &str) {
    let pb = NSPasteboard::generalPasteboard();
    pb.clearContents();
    let mut items = Vec::new();
    for (i, p) in paths.iter().enumerate() {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
        let Some(url) = url.absoluteString() else { continue };
        let item = NSPasteboardItem::new();
        item.setString_forType(&url, unsafe { NSPasteboardTypeFileURL });
        if i == 0 {
            item.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
        }
        items.push(ProtocolObject::from_retained(item));
    }
    if items.is_empty() || !pb.writeObjects(&NSArray::from_retained_slice(&items)) {
        set_pasteboard_text(text);
    }
}

/// `path` in the Trash of its volume, or why it could not go there. Finder names the copy, so
/// the place it went to is returned.
pub fn move_to_trash(path: &std::path::Path) -> std::io::Result<Option<PathBuf>> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let mut to: Option<Retained<NSURL>> = None;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut to))
        .map_err(|e| std::io::Error::other(e.localizedDescription().to_string()))?;
    Ok(to.and_then(|u| u.path()).map(|p| PathBuf::from(p.to_string())))
}

/// An SVG document drawn by AppKit at `w`×`h` pixels; `None` when it is not valid.
pub fn svg_image(src: &str, w: u32, h: u32) -> Option<ffi::Cf> {
    let data = NSData::with_bytes(src.as_bytes());
    let image = NSImage::initWithData(NSImage::alloc(), &data)?;
    let mut rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w as f64, h as f64));
    image.setSize(rect.size);
    // SAFETY: the rectangle outlives the call; the returned CGImage is retained before use.
    unsafe {
        let made: *const CGImage = msg_send![&*image, CGImageForProposedRect: &mut rect as *mut NSRect, context: std::ptr::null::<AnyObject>(), hints: std::ptr::null::<AnyObject>()];
        if made.is_null() { None } else { ffi::Cf::new(ffi::CFRetain(made.cast())) }
    }
}

pub(crate) fn message_box(_h: Option<HWND>, caption: &str, text: &str, style: u32) -> i32 {
    let Some(mtm) = MainThreadMarker::new() else { return IDOK.0 };
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(if caption.is_empty() { "Osiris" } else { caption }));
    alert.setInformativeText(&NSString::from_str(text));
    let icon = style & 0xF0;
    alert.setAlertStyle(match icon {
        0x10 => NSAlertStyle::Critical,
        0x30 => NSAlertStyle::Warning,
        _ => NSAlertStyle::Informational,
    });
    let buttons: &[(&str, i32)] = match style & 0xF {
        1 => &[("OK", IDOK.0), ("Cancel", IDCANCEL.0)],
        3 => &[("Yes", IDYES.0), ("No", IDNO.0), ("Cancel", IDCANCEL.0)],
        4 => &[("Yes", IDYES.0), ("No", IDNO.0)],
        _ => &[("OK", IDOK.0)],
    };
    for (title, _) in buttons {
        alert.addButtonWithTitle(&NSString::from_str(title));
    }
    if style & 0x100 != 0 {
        let b = alert.buttons();
        if b.count() > 1 {
            b.objectAtIndex(0).setKeyEquivalent(&NSString::from_str(""));
            b.objectAtIndex(1).setKeyEquivalent(&NSString::from_str("\r"));
        }
    }
    let r = alert.runModal();
    let i = (r - NSAlertFirstButtonReturn) as usize;
    let result = buttons.get(i).map(|b| b.1).unwrap_or(IDCANCEL.0);
    if let Some((w, v)) = main_ns() {
        w.makeFirstResponder(Some(&v));
    }
    result
}

/// An open panel for a folder or a file; `None` when cancelled.
pub fn pick_path(folder: bool, title: &str) -> Option<PathBuf> {
    let mtm = MainThreadMarker::new()?;
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseDirectories(folder);
    panel.setCanChooseFiles(!folder);
    panel.setAllowsMultipleSelection(false);
    panel.setCanCreateDirectories(true);
    panel.setMessage(Some(&NSString::from_str(title)));
    panel.setPrompt(Some(&NSString::from_str("Open")));
    let r = panel.runModal();
    let out = if r == NSModalResponseOK { panel.URL().and_then(|u| u.path()).map(|p| PathBuf::from(p.to_string())) } else { None };
    if let Some((w, v)) = main_ns() {
        w.makeFirstResponder(Some(&v));
    }
    out
}

/// A save panel starting at `name`; `None` when cancelled.
pub fn save_path(title: &str, name: &str) -> Option<PathBuf> {
    let mtm = MainThreadMarker::new()?;
    let panel = NSSavePanel::savePanel(mtm);
    panel.setMessage(Some(&NSString::from_str(title)));
    panel.setNameFieldStringValue(&NSString::from_str(name));
    panel.setCanCreateDirectories(true);
    let r = panel.runModal();
    let out = if r == NSModalResponseOK { panel.URL().and_then(|u| u.path()).map(|p| PathBuf::from(p.to_string())) } else { None };
    if let Some((w, v)) = main_ns() {
        w.makeFirstResponder(Some(&v));
    }
    out
}

/// Reveals `path` in Finder (selected), or opens a folder.
pub fn open_with_finder(path: &std::path::Path) -> bool {
    let p = path.to_string_lossy().to_string();
    let args: Vec<&str> = if path.is_dir() { vec![&p] } else { vec!["-R", &p] };
    std::process::Command::new("/usr/bin/open").args(args).spawn().is_ok()
}

/// `ShellExecute`: URLs and documents open in their default app; `explorer` arguments
/// (`/select,<path>` or a folder) reveal in Finder.
pub(crate) fn shell_open(verb: &str, file: &str, params: &str, dir: Option<&str>) -> bool {
    let f = file.trim().trim_matches('"');
    let lower = f.to_ascii_lowercase();
    if lower == "explorer" || lower == "explorer.exe" {
        let p = params.trim();
        if let Some(rest) = p.strip_prefix("/select,") {
            return open_with_finder(std::path::Path::new(rest.trim().trim_matches('"')));
        }
        return open_with_finder(std::path::Path::new(p.trim_matches('"')));
    }
    if verb.eq_ignore_ascii_case("explore") {
        return open_with_finder(std::path::Path::new(f));
    }
    let mut cmd = std::process::Command::new("/usr/bin/open");
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    let path = std::path::Path::new(f);
    if !f.contains("://") && !path.is_absolute() && !path.exists() && !params.is_empty() {
        // A program with arguments.
        let mut c = std::process::Command::new(f);
        c.args(params.split_whitespace());
        if let Some(d) = dir {
            c.current_dir(d);
        }
        return c.spawn().is_ok();
    }
    cmd.arg(f).spawn().is_ok()
}

#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

/// A Notification Center banner and a Dock bounce while Osiris is in the background (the
/// notification-area toast on Windows). macOS asks for permission the first time.
pub fn os_notify(title: &str, body: &str) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    if NSApplication::sharedApplication(mtm).isActive() {
        return;
    }
    request_attention();
    // The notification center raises an exception in a process without an app bundle.
    if NSBundle::mainBundle().bundleIdentifier().is_none() || !NSBundle::mainBundle().bundlePath().to_string().ends_with(".app") {
        return;
    }
    let (title, body) = (title.to_owned(), body.to_owned());
    let send = block2::RcBlock::new(move |granted: objc2::runtime::Bool, _: *mut NSError| {
        if !granted.as_bool() {
            return;
        }
        // SAFETY: documented selectors, usable from any thread; every argument is an object of
        // the documented class or a nullable null.
        unsafe {
            let content: Retained<AnyObject> = msg_send![objc2::class!(UNMutableNotificationContent), new];
            let _: () = msg_send![&*content, setTitle: &*NSString::from_str(&title)];
            let _: () = msg_send![&*content, setBody: &*NSString::from_str(&body)];
            let id = NSUUID::new().UUIDString();
            let request: Retained<AnyObject> = msg_send![objc2::class!(UNNotificationRequest), requestWithIdentifier: &*id, content: &*content, trigger: std::ptr::null::<AnyObject>()];
            let center: Retained<AnyObject> = msg_send![objc2::class!(UNUserNotificationCenter), currentNotificationCenter];
            let done: *const block2::Block<dyn Fn(*mut NSError)> = std::ptr::null();
            let _: () = msg_send![&*center, addNotificationRequest: &*request, withCompletionHandler: done];
        }
    });
    // SAFETY: as above; 4 is UNAuthorizationOptionAlert (Osiris plays its own sound).
    unsafe {
        let center: Retained<AnyObject> = msg_send![objc2::class!(UNUserNotificationCenter), currentNotificationCenter];
        let _: () = msg_send![&*center, requestAuthorizationWithOptions: 4usize, completionHandler: &*send];
    }
}

// ------------------------------------------------------------------------------- keyboard

pub(crate) fn key_state(vk: u16) -> i16 {
    if let Some(f) = FORCED.get() {
        match vk {
            0x11 | 0xA2 | 0xA3 => return if f.ctrl { -128 } else { 0 },
            0x10 | 0xA0 | 0xA1 => return if f.shift { -128 } else { 0 },
            0x12 | 0xA4 => return if f.alt { -128 } else { 0 },
            0xA5 => return 0,
            _ => {}
        }
    }
    let m = MODS.with(|m| {
        let m = m.borrow();
        (m.shift, m.ctrl || m.cmd, m.opt, m.caps)
    });
    let down = match vk {
        0x10 | 0xA0 | 0xA1 => m.0,
        0x11 | 0xA2 | 0xA3 => m.1,
        0x12 | 0xA4 => m.2,
        // No AltGr on macOS: ⌥ is never a Ctrl+Alt chord.
        0xA5 => false,
        0x14 => return m.3 as i16,
        0x01 => BUTTONS.get() & 1 != 0,
        0x02 => BUTTONS.get() & 2 != 0,
        0x04 => BUTTONS.get() & 0x10 != 0,
        _ => false,
    };
    if down { -128 } else { 0 }
}

pub(crate) fn force_modifiers(ctrl: bool, shift: bool, alt: bool) {
    FORCED.set((ctrl || shift || alt).then_some(Forced { ctrl, shift, alt }));
}

/// ⌘ is down (as opposed to ⌃); both report as Ctrl through `GetKeyState`.
pub fn command_down() -> bool {
    MODS.with(|m| m.borrow().cmd)
}

/// The physical ⌃ key is down.
pub fn control_down() -> bool {
    MODS.with(|m| m.borrow().ctrl)
}

/// While the terminal has focus, ⌃ letters stay control characters (⌃R is reverse search,
/// not Run).
pub fn set_terminal_keys(on: bool) {
    TERMINAL_KEYS.set(on);
}

/// Where the editor caret is (view coordinates), for the IME candidate window and the
/// composition overlay.
pub fn set_caret_rect(x: f32, y: f32, h: f32) {
    CARET.set(Some((x, y, h)));
}

fn update_mods(flags: NSEventModifierFlags) {
    MODS.with(|m| {
        let mut m = m.borrow_mut();
        m.shift = flags.contains(NSEventModifierFlags::Shift);
        m.ctrl = flags.contains(NSEventModifierFlags::Control);
        m.cmd = flags.contains(NSEventModifierFlags::Command);
        m.opt = flags.contains(NSEventModifierFlags::Option);
        m.caps = flags.contains(NSEventModifierFlags::CapsLock);
    });
}

/// Virtual key for a macOS key code (ANSI positions; letters and digits follow the layout).
fn vk_of(code: u16, chars: Option<&str>) -> u16 {
    let fixed = match code {
        36 | 76 => 0x0D,
        48 => 0x09,
        49 => 0x20,
        51 => 0x08,
        53 => 0x1B,
        117 => 0x2E,
        115 => 0x24,
        119 => 0x23,
        116 => 0x21,
        121 => 0x22,
        123 => 0x25,
        124 => 0x27,
        125 => 0x28,
        126 => 0x26,
        114 => 0x2D,
        122 => 0x70,
        120 => 0x71,
        99 => 0x72,
        118 => 0x73,
        96 => 0x74,
        97 => 0x75,
        98 => 0x76,
        100 => 0x77,
        101 => 0x78,
        109 => 0x79,
        103 => 0x7A,
        111 => 0x7B,
        105 => 0x7C,
        107 => 0x7D,
        113 => 0x7E,
        106 => 0x7F,
        64 => 0x80,
        79 => 0x81,
        80 => 0x82,
        82..=89 => 0x60 + (code - 82),
        91 => 0x68,
        92 => 0x69,
        65 => 0x6E,
        67 => 0x6A,
        69 => 0x6B,
        75 => 0x6F,
        78 => 0x6D,
        81 => 0xBB,
        71 => 0x0C,
        _ => 0,
    };
    if fixed != 0 {
        return fixed;
    }
    if let Some(c) = chars.and_then(|s| s.chars().next())
        && c.is_ascii_alphanumeric()
    {
        return c.to_ascii_uppercase() as u16;
    }
    match code {
        0 => 0x41,
        11 => 0x42,
        8 => 0x43,
        2 => 0x44,
        14 => 0x45,
        3 => 0x46,
        5 => 0x47,
        4 => 0x48,
        34 => 0x49,
        38 => 0x4A,
        40 => 0x4B,
        37 => 0x4C,
        46 => 0x4D,
        45 => 0x4E,
        31 => 0x4F,
        35 => 0x50,
        12 => 0x51,
        15 => 0x52,
        1 => 0x53,
        17 => 0x54,
        32 => 0x55,
        9 => 0x56,
        13 => 0x57,
        7 => 0x58,
        16 => 0x59,
        6 => 0x5A,
        29 => 0x30,
        18 => 0x31,
        19 => 0x32,
        20 => 0x33,
        21 => 0x34,
        23 => 0x35,
        22 => 0x36,
        26 => 0x37,
        28 => 0x38,
        25 => 0x39,
        41 => 0xBA,
        24 => 0xBB,
        43 => 0xBC,
        27 => 0xBD,
        47 => 0xBE,
        44 => 0xBF,
        50 => 0xC0,
        33 => 0xDB,
        42 => 0xDC,
        30 => 0xDD,
        39 => 0xDE,
        10 => 0xE2,
        _ => 0,
    }
}

/// The JetBrains macOS keymap where it differs from "Windows with ⌘ for Ctrl": returns the
/// Windows key and modifiers to dispatch.
fn mac_keymap(vk: u16, m: &Mods) -> (u16, Forced) {
    let mut f = Forced { ctrl: m.cmd || m.ctrl, shift: m.shift, alt: m.opt };
    let cmd = m.cmd && !m.ctrl;
    let ctrl_only = m.ctrl && !m.cmd && !m.opt;
    match vk {
        // ⌘← / ⌘→: line start / end; ⌘↑ / ⌘↓: document start / end.
        0x25 | 0x27 if cmd && !m.opt => {
            f.ctrl = false;
            return (if vk == 0x25 { 0x24 } else { 0x23 }, f);
        }
        0x26 | 0x28 if cmd && !m.opt => return (if vk == 0x26 { 0x24 } else { 0x23 }, f),
        // ⌥← / ⌥→: by word.
        0x25 | 0x27 if m.opt && !m.cmd && !m.ctrl => {
            f.alt = false;
            f.ctrl = true;
            return (vk, f);
        }
        // ⌥↑ / ⌥↓: Extend / Shrink Selection.
        0x26 | 0x28 if m.opt && !m.cmd && !m.ctrl && !m.shift => {
            f = Forced { ctrl: true, shift: vk == 0x28, alt: false };
            return (0x57, f);
        }
        // ⌥⌫ / ⌥⌦: delete a word.
        0x08 | 0x2E if m.opt && !m.cmd && !m.ctrl => {
            f.alt = false;
            f.ctrl = true;
            return (vk, f);
        }
        // ⌘⌫: Delete Line; ⌘⌦: Safe Delete.
        0x08 if cmd && !m.shift => return (0x59, f),
        0x2E if cmd && !m.shift && !m.opt => return (vk, Forced { ctrl: false, shift: false, alt: true }),
        // ⌘0…⌘9: tool windows (Alt+digit on Windows).
        0x30..=0x39 if cmd && !m.opt && !m.shift => {
            f.ctrl = false;
            f.alt = true;
            return (vk, f);
        }
        // ⌘, : Settings; ⌘; : Project Structure.
        0xBC if cmd && !m.shift => return (0x53, Forced { ctrl: true, shift: false, alt: true }),
        0xBA if cmd => return (0x53, Forced { ctrl: true, shift: true, alt: true }),
        // ⌘W: Close Tab.
        0x57 if cmd && !m.shift && !m.opt => {
            f.ctrl = true;
            return (0x73, f);
        }
        // ⌘L: Go to Line.
        0x4C if cmd && !m.shift && !m.opt => return (0x47, f),
        // ⌘G / ⇧⌘G: Find Next / Previous.
        0x47 if cmd && !m.opt => {
            f.ctrl = false;
            return (0x72, f);
        }
        // ⇧⌘O: Go to File; ⌥⌘O: Go to Symbol.
        0x4F if cmd && m.shift && !m.opt => return (0x4E, f),
        0x4F if cmd && m.opt => return (0x4E, Forced { ctrl: true, shift: true, alt: true }),
        // ⇧⌘N: New Scratch File.
        0x4E if cmd && m.shift && !m.opt => return (0x2D, Forced { ctrl: true, shift: true, alt: true }),
        // ⌘N: Generate (Alt+Insert).
        0x4E if cmd && !m.shift && !m.opt => return (0x2D, Forced { ctrl: false, shift: false, alt: true }),
        // ⌘[ / ⌘]: Back / Forward; ⇧⌘[ / ⇧⌘]: previous / next tab.
        0xDB | 0xDD if cmd && !m.opt => {
            let v = if vk == 0xDB { 0x25 } else { 0x27 };
            return if m.shift { (v, Forced { ctrl: false, shift: true, alt: true }) } else { (v, Forced { ctrl: true, shift: false, alt: true }) };
        }
        0x42 if m.cmd && m.ctrl && !m.opt && !m.shift => return (0x78, f),
        // ⌃R / ⌃D: Run / Debug; with ⇧ the context configuration.
        0x52 | 0x44 if ctrl_only && !TERMINAL_KEYS.get() => {
            let fkey = if vk == 0x52 { 0x79 } else { 0x78 };
            return (fkey, Forced { ctrl: m.shift, shift: true, alt: false });
        }
        _ => {}
    }
    (vk, f)
}

/// The physical key behind the key message being handled: key, ⌘, ⌃, ⇧, ⌥. `None` for menu items
/// and replayed shortcuts, which are Windows shortcuts to begin with.
pub fn physical_key() -> Option<(u16, bool, bool, bool, bool)> {
    RAW.get()
}

/// The Windows key, Ctrl, Shift and Alt that the workbench gets for a physical shortcut.
pub fn windows_key(vk: u16, cmd: bool, ctrl: bool, shift: bool, opt: bool) -> (u16, bool, bool, bool) {
    let (vk, f) = mac_keymap(vk, &Mods { shift, ctrl, cmd, opt, caps: false });
    (vk, f.ctrl, f.shift, f.alt)
}

fn make_lparam(x: f64, y: f64) -> LPARAM {
    let (x, y) = (x.round().clamp(-32768.0, 32767.0) as i16 as u16 as u32, y.round().clamp(-32768.0, 32767.0) as i16 as u16 as u32);
    LPARAM((y << 16 | x) as i32 as isize)
}

/// Sends `vk` down (and up) with the given modifiers, as a menu item's shortcut would.
fn replay_key(h: HWND, vk: u16, forced: Forced) {
    FORCED.set(Some(forced));
    let msg = if forced.alt { WM_SYSKEYDOWN } else { WM_KEYDOWN };
    call(h, msg, WPARAM(vk as usize), LPARAM(1));
    call(h, if forced.alt { WM_SYSKEYUP } else { WM_KEYUP }, WPARAM(vk as usize), LPARAM(0xC000_0001u32 as i32 as isize));
    FORCED.set(None);
}

// ------------------------------------------------------------------------------- the view

pub(crate) struct ViewIvars {
    hwnd: Cell<usize>,
    tracking: RefCell<Option<Retained<NSTrackingArea>>>,
    marked: RefCell<String>,
    right_from_ctrl: Cell<bool>,
    in_title: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OsirisWorkbenchView"]
    #[ivars = ViewIvars]
    pub(crate) struct OsirisView;

    impl OsirisView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(isOpaque))]
        fn is_opaque(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDownCanMoveWindow))]
        fn can_move_window(&self) -> bool {
            false
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let Some(ctx) = NSGraphicsContext::currentContext() else { return };
            let cg: *mut CGContext = unsafe { msg_send![&*ctx, CGContext] };
            let cg: CGContextRef = cg.cast();
            CG.set(cg);
            call(self.h(), WM_PAINT, WPARAM(0), LPARAM(0));
            self.draw_marked(cg);
            CG.set(std::ptr::null_mut());
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            let (w, h) = (size.width.round() as u32, size.height.round() as u32);
            WINS.with(|ws| {
                if let Some(win) = ws.borrow_mut().get_mut(&self.ivars().hwnd.get()) {
                    win.size = (w as i32, h as i32);
                }
            });
            call(self.h(), WM_SIZE, WPARAM(0), LPARAM(((h & 0xffff) << 16 | (w & 0xffff)) as isize));
        }

        #[unsafe(method(viewDidChangeBackingProperties))]
        fn backing_changed(&self) {
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            if let Some(old) = self.ivars().tracking.borrow_mut().take() {
                self.removeTrackingArea(&old);
            }
            let opts = NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::MouseMoved
                | NSTrackingAreaOptions::ActiveAlways
                | NSTrackingAreaOptions::InVisibleRect
                | NSTrackingAreaOptions::CursorUpdate;
            let area = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), self.bounds(), opts, Some(self), None) };
            self.addTrackingArea(&area);
            *self.ivars().tracking.borrow_mut() = Some(area);
            let _: () = unsafe { msg_send![super(self), updateTrackingAreas] };
        }

        #[unsafe(method(cursorUpdate:))]
        fn cursor_update(&self, _: &NSEvent) {
            call(self.h(), WM_SETCURSOR, WPARAM(self.h().0 as usize), LPARAM(HTCLIENT as isize | (WM_MOUSEMOVE as isize) << 16));
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, ev: &NSEvent) {
            self.on_mouse_down(ev);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, ev: &NSEvent) {
            self.mouse(ev, WM_MOUSEMOVE);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, ev: &NSEvent) {
            self.on_mouse_up(ev);
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, ev: &NSEvent) {
            BUTTONS.set(BUTTONS.get() | 2);
            self.mouse(ev, WM_RBUTTONDOWN);
        }

        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, ev: &NSEvent) {
            BUTTONS.set(BUTTONS.get() & !2);
            self.mouse(ev, WM_RBUTTONUP);
        }

        #[unsafe(method(rightMouseDragged:))]
        fn right_mouse_dragged(&self, ev: &NSEvent) {
            self.mouse(ev, WM_MOUSEMOVE);
        }

        #[unsafe(method(otherMouseDown:))]
        fn other_mouse_down(&self, ev: &NSEvent) {
            if ev.buttonNumber() == 2 {
                BUTTONS.set(BUTTONS.get() | 0x10);
                self.mouse(ev, WM_MBUTTONDOWN);
            }
        }

        #[unsafe(method(otherMouseUp:))]
        fn other_mouse_up(&self, ev: &NSEvent) {
            if ev.buttonNumber() == 2 {
                BUTTONS.set(BUTTONS.get() & !0x10);
                self.mouse(ev, WM_MBUTTONUP);
            }
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, ev: &NSEvent) {
            self.on_mouse_moved(ev);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            call(self.h(), WM_MOUSELEAVE, WPARAM(0), LPARAM(0));
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, ev: &NSEvent) {
            self.on_scroll(ev);
        }

        #[unsafe(method(magnifyWithEvent:))]
        fn magnify(&self, _: &NSEvent) {}

        #[unsafe(method(keyDown:))]
        fn key_down(&self, ev: &NSEvent) {
            self.on_key_down(ev);
        }

        #[unsafe(method(keyUp:))]
        fn key_up(&self, ev: &NSEvent) {
            update_mods(ev.modifierFlags());
            if self.has_marked() {
                return;
            }
            let chars = ev.charactersIgnoringModifiers().map(|s| s.to_string());
            let vk = vk_of(ev.keyCode(), chars.as_deref());
            if vk != 0 {
                let m = MODS.with(|m| m.borrow().opt);
                call(self.h(), if m { WM_SYSKEYUP } else { WM_KEYUP }, WPARAM(vk as usize), LPARAM(0xC000_0001u32 as i32 as isize));
            }
        }

        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, ev: &NSEvent) {
            let before = MODS.with(|m| {
                let m = m.borrow();
                (m.shift, m.ctrl || m.cmd)
            });
            update_mods(ev.modifierFlags());
            let after = MODS.with(|m| {
                let m = m.borrow();
                (m.shift, m.ctrl || m.cmd)
            });
            // ⇧ and ⌘/⌃ report presses (double ⇧ is Search Everywhere; ⌘ hover is Ctrl hover).
            // ⌥ alone does not: Alt alone opens the main menu on Windows.
            for (was, now, vk) in [(before.0, after.0, 0x10usize), (before.1, after.1, 0x11)] {
                if was != now {
                    call(self.h(), if now { WM_KEYDOWN } else { WM_KEYUP }, WPARAM(vk), LPARAM(if now { 1 } else { 0xC000_0001u32 as i32 as isize }));
                }
            }
        }

        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, ev: &NSEvent) -> bool {
            // ⌃Tab and ⌃⇧Tab switch tabs instead of moving the key view.
            let flags = ev.modifierFlags();
            let tab = ev.keyCode() == 48 && flags.contains(NSEventModifierFlags::Control) && self.window().is_some_and(|w| w.isKeyWindow());
            // AppKit can match both Control and Control+Shift menu items
            // for the same letter. Resolve Run/Debug before menu dispatch.
            let run_key = matches!(ev.keyCode(), 2 | 15)
                && flags.contains(NSEventModifierFlags::Control)
                && !flags.intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Option)
                && self.window().is_some_and(|w| w.isKeyWindow());
            if run_key && !flags.contains(NSEventModifierFlags::Shift)
                && call(self.h(), WM_COMMAND, WPARAM(TERMINAL_FOCUSED), LPARAM(0)).0 != 0
            {
                replay_key(self.h(), if ev.keyCode() == 2 { 0x44 } else { 0x52 },
                    Forced { ctrl: true, shift: false, alt: false });
            } else if tab || run_key {
                self.on_key_down(ev);
            }
            tab || run_key
        }

        // Standard Edit actions reach the workbench as their Windows shortcuts.
        #[unsafe(method(copy:))]
        fn copy(&self, _: Option<&AnyObject>) {
            replay_key(self.h(), 0x43, Forced { ctrl: true, shift: false, alt: false });
        }

        #[unsafe(method(cut:))]
        fn cut(&self, _: Option<&AnyObject>) {
            replay_key(self.h(), 0x58, Forced { ctrl: true, shift: false, alt: false });
        }

        #[unsafe(method(paste:))]
        fn paste(&self, _: Option<&AnyObject>) {
            replay_key(self.h(), 0x56, Forced { ctrl: true, shift: false, alt: false });
        }

        #[unsafe(method(selectAll:))]
        fn select_all(&self, _: Option<&AnyObject>) {
            replay_key(self.h(), 0x41, Forced { ctrl: true, shift: false, alt: false });
        }

        #[unsafe(method(undo:))]
        fn undo(&self, _: Option<&AnyObject>) {
            replay_key(self.h(), 0x5A, Forced { ctrl: true, shift: false, alt: false });
        }

        #[unsafe(method(redo:))]
        fn redo(&self, _: Option<&AnyObject>) {
            replay_key(self.h(), 0x5A, Forced { ctrl: true, shift: true, alt: false });
        }

        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, _: &NSMenuItem) -> bool {
            true
        }

        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, _: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            if ACCEPT_FILES.get() { NSDragOperation::Copy } else { NSDragOperation::None }
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            let paths = dragged_paths(sender);
            let any = !paths.is_empty();
            if any {
                let p = self.convertPoint_fromView(sender.draggingLocation(), None);
                DROP_POINT.set(Some((p.x.round() as i32, p.y.round() as i32)));
                drop_files(self.h(), paths);
                DROP_POINT.set(None);
            }
            any
        }
    }

    unsafe impl NSObjectProtocol for OsirisView {}

    unsafe impl NSTextInputClient for OsirisView {
        #[unsafe(method(insertText:replacementRange:))]
        fn insert_text(&self, string: &AnyObject, replacement: NSRange) {
            let text = text_of(string);
            self.ivars().marked.borrow_mut().clear();
            // Input methods that rewrite what was just typed (Vietnamese Telex and friends)
            // name a range before the caret: erase it first.
            if replacement.location != NSNotFound as usize && replacement.length > 0 {
                let caret = RECENT.with(|r| r.borrow().len());
                let erase = caret.saturating_sub(replacement.location).min(64);
                for _ in 0..erase {
                    call(self.h(), WM_KEYDOWN, WPARAM(0x08), LPARAM(1));
                    call(self.h(), WM_CHAR, WPARAM(0x08), LPARAM(1));
                }
                RECENT.with(|r| {
                    let mut r = r.borrow_mut();
                    let keep = r.len().saturating_sub(erase);
                    r.truncate(keep);
                });
            }
            self.type_text(&text);
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(doCommandBySelector:))]
        fn do_command(&self, _: Sel) {}

        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        fn set_marked_text(&self, string: &AnyObject, _sel: NSRange, _rep: NSRange) {
            *self.ivars().marked.borrow_mut() = text_of(string);
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(unmarkText))]
        fn unmark_text(&self) {
            let text = std::mem::take(&mut *self.ivars().marked.borrow_mut());
            if !text.is_empty() {
                self.type_text(&text);
            }
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(selectedRange))]
        fn selected_range(&self) -> NSRange {
            NSRange::new(RECENT.with(|r| r.borrow().len()), 0)
        }

        #[unsafe(method(markedRange))]
        fn marked_range(&self) -> NSRange {
            let n = self.ivars().marked.borrow().encode_utf16().count();
            if n == 0 { NSRange::new(NSNotFound as usize, 0) } else { NSRange::new(RECENT.with(|r| r.borrow().len()), n) }
        }

        #[unsafe(method(hasMarkedText))]
        fn has_marked_text(&self) -> bool {
            self.has_marked()
        }

        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        fn attributed_substring(&self, range: NSRange, actual: *mut NSRange) -> Option<Retained<NSAttributedString>> {
            let recent = RECENT.with(|r| r.borrow().clone());
            let start = range.location.min(recent.len());
            let end = (range.location + range.length).min(recent.len());
            if !actual.is_null() {
                unsafe { *actual = NSRange::new(start, end - start) };
            }
            let s = String::from_utf16_lossy(&recent[start..end]);
            Some(NSAttributedString::from_nsstring(&NSString::from_str(&s)))
        }

        #[unsafe(method_id(validAttributesForMarkedText))]
        fn valid_attributes(&self) -> Retained<NSArray<NSString>> {
            NSArray::new()
        }

        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        fn first_rect(&self, _range: NSRange, _actual: *mut NSRange) -> NSRect {
            let (x, y, h) = CARET.get().unwrap_or((40.0, 80.0, 18.0));
            let local = NSRect::new(NSPoint::new(x as f64, y as f64), NSSize::new(1.0, h as f64));
            let in_window = self.convertRect_toView(local, None);
            match self.window() {
                Some(w) => w.convertRectToScreen(in_window),
                None => in_window,
            }
        }

        #[unsafe(method(characterIndexForPoint:))]
        fn character_index(&self, _: NSPoint) -> usize {
            NSNotFound as usize
        }
    }
);

fn text_of(obj: &AnyObject) -> String {
    if let Some(a) = obj.downcast_ref::<NSAttributedString>() {
        return a.string().to_string();
    }
    if let Some(s) = obj.downcast_ref::<NSString>() {
        return s.to_string();
    }
    String::new()
}

fn dragged_paths(sender: &ProtocolObject<dyn NSDraggingInfo>) -> Vec<PathBuf> {
    let board = sender.draggingPasteboard();
    let Some(items) = board.pasteboardItems() else { return Vec::new() };
    let kind = unsafe { NSPasteboardTypeFileURL };
    items
        .iter()
        .filter_map(|item| item.stringForType(kind))
        .filter_map(|url| NSURL::URLWithString(&url))
        .filter_map(|url| url.path().map(|p| PathBuf::from(p.to_string())))
        .collect()
}

thread_local! {
    /// Where the drag being delivered ended, in view points.
    static DROP_POINT: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

pub(crate) fn drop_point() -> Option<(i32, i32)> {
    DROP_POINT.get()
}

fn drop_files(h: HWND, paths: Vec<PathBuf>) {
    let b = Box::into_raw(Box::new(paths));
    call(h, crate::w::wam::WM_DROPFILES, WPARAM(b as usize), LPARAM(0));
}

impl OsirisView {
    fn new(mtm: MainThreadMarker, raw: usize, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ViewIvars {
            hwnd: Cell::new(raw),
            tracking: RefCell::new(None),
            marked: RefCell::new(String::new()),
            right_from_ctrl: Cell::new(false),
            in_title: Cell::new(false),
        });
        let v: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        v.setWantsLayer(true);
        v.setLayerContentsRedrawPolicy(NSViewLayerContentsRedrawPolicy::DuringViewResize);
        v
    }

    fn h(&self) -> HWND {
        hwnd(self.ivars().hwnd.get())
    }

    fn has_marked(&self) -> bool {
        !self.ivars().marked.borrow().is_empty()
    }

    fn local(&self, ev: &NSEvent) -> (f64, f64) {
        let p = self.convertPoint_fromView(ev.locationInWindow(), None);
        (p.x, p.y)
    }

    fn mk(&self) -> usize {
        let b = BUTTONS.get();
        let (shift, ctrl) = MODS.with(|m| {
            let m = m.borrow();
            (m.shift, m.ctrl || m.cmd)
        });
        (b as usize & 0x13) | if shift { 4 } else { 0 } | if ctrl { 8 } else { 0 }
    }

    fn mouse(&self, ev: &NSEvent, msg: u32) {
        update_mods(ev.modifierFlags());
        let (x, y) = self.local(ev);
        call(self.h(), msg, WPARAM(self.mk()), make_lparam(x, y));
    }

    fn on_mouse_down(&self, ev: &NSEvent) {
        update_mods(ev.modifierFlags());
        RECENT.with(|r| r.borrow_mut().clear());
        let flags = ev.modifierFlags();
        // ⌃-click is the secondary click on macOS.
        if flags.contains(NSEventModifierFlags::Control) && !flags.contains(NSEventModifierFlags::Command) {
            self.ivars().right_from_ctrl.set(true);
            BUTTONS.set(BUTTONS.get() | 2);
            self.mouse(ev, WM_RBUTTONDOWN);
            return;
        }
        let (x, y) = self.local(ev);
        let hit = call(self.h(), WM_NCHITTEST, WPARAM(0), make_lparam(x, y)).0 as u32;
        if hit == HTCAPTION {
            self.ivars().in_title.set(true);
            let Some(w) = self.window() else { return };
            if ev.clickCount() >= 2 {
                let action = NSUserDefaults::standardUserDefaults().stringForKey(&NSString::from_str("AppleActionOnDoubleClick")).map(|s| s.to_string());
                match action.as_deref() {
                    Some("Minimize") => w.performMiniaturize(None),
                    Some("None") => {}
                    _ => w.performZoom(None),
                }
            } else {
                w.performWindowDragWithEvent(ev);
            }
            return;
        }
        self.ivars().in_title.set(false);
        BUTTONS.set(BUTTONS.get() | 1);
        call(self.h(), WM_LBUTTONDOWN, WPARAM(self.mk()), make_lparam(x, y));
    }

    fn on_mouse_up(&self, ev: &NSEvent) {
        if self.ivars().right_from_ctrl.replace(false) {
            BUTTONS.set(BUTTONS.get() & !2);
            self.mouse(ev, WM_RBUTTONUP);
            return;
        }
        if self.ivars().in_title.replace(false) {
            return;
        }
        BUTTONS.set(BUTTONS.get() & !1);
        self.mouse(ev, WM_LBUTTONUP);
    }

    fn on_mouse_moved(&self, ev: &NSEvent) {
        update_mods(ev.modifierFlags());
        let (x, y) = self.local(ev);
        call(self.h(), WM_MOUSEMOVE, WPARAM(self.mk()), make_lparam(x, y));
        call(self.h(), WM_SETCURSOR, WPARAM(self.h().0 as usize), LPARAM(HTCLIENT as isize | (WM_MOUSEMOVE as isize) << 16));
    }

    /// Wheel notches are 120 units for three lines. Trackpads report points: one unit per
    /// 0.18 point keeps a two-finger swipe under the finger, and fractions carry over.
    fn on_scroll(&self, ev: &NSEvent) {
        update_mods(ev.modifierFlags());
        let (x, y) = self.local(ev);
        let (dx, dy) = (ev.scrollingDeltaX(), ev.scrollingDeltaY());
        let per = if ev.hasPreciseScrollingDeltas() { 120.0 / 66.0 } else { 40.0 };
        let (mut ax, mut ay) = WHEEL.get();
        // A gesture starting in the other direction drops the leftover fraction.
        if ev.phase().contains(NSEventPhase::Began) {
            (ax, ay) = (0.0, 0.0);
        }
        ay += dy * per;
        ax += -dx * per;
        let (iy, ix) = (ay.trunc(), ax.trunc());
        WHEEL.set((ax - ix, ay - iy));
        let lp = make_lparam(x, y);
        if iy != 0.0 {
            let d = iy.clamp(-32000.0, 32000.0) as i16 as u16 as usize;
            call(self.h(), WM_MOUSEWHEEL, WPARAM(d << 16 | self.mk()), lp);
        }
        if ix != 0.0 {
            let d = ix.clamp(-32000.0, 32000.0) as i16 as u16 as usize;
            call(self.h(), WM_MOUSEHWHEEL, WPARAM(d << 16 | self.mk()), lp);
        }
    }

    fn type_text(&self, text: &str) {
        for u in text.encode_utf16() {
            call(self.h(), WM_CHAR, WPARAM(u as usize), LPARAM(1));
        }
        RECENT.with(|r| {
            let mut r = r.borrow_mut();
            r.extend(text.encode_utf16());
            let n = r.len();
            if n > 256 {
                r.drain(..n - 128);
            }
        });
    }

    fn on_key_down(&self, ev: &NSEvent) {
        update_mods(ev.modifierFlags());
        if self.has_marked() {
            self.interpret(ev);
            return;
        }
        let chars = ev.charactersIgnoringModifiers().map(|s| s.to_string());
        let code = ev.keyCode();
        let vk = vk_of(code, chars.as_deref());
        let m = MODS.with(|m| {
            let m = m.borrow();
            Mods { shift: m.shift, ctrl: m.ctrl, cmd: m.cmd, opt: m.opt, caps: m.caps }
        });
        if vk == 0 {
            if !m.cmd {
                self.interpret(ev);
            }
            return;
        }
        let (wvk, forced) = mac_keymap(vk, &m);
        let plain = Forced { ctrl: m.cmd || m.ctrl, shift: m.shift, alt: m.opt };
        let remapped = wvk != vk || forced.ctrl != plain.ctrl || forced.shift != plain.shift || forced.alt != plain.alt;
        let lp = LPARAM(1 | if ev.isARepeat() { 1 << 30 } else { 0 });
        let msg = if forced.alt { WM_SYSKEYDOWN } else { WM_KEYDOWN };
        UNHANDLED.set(false);
        FORCED.set(Some(forced));
        RAW.set(Some((vk, m.cmd, m.ctrl, m.shift, m.opt)));
        call(self.h(), msg, WPARAM(wvk as usize), lp);
        RAW.set(None);
        FORCED.set(None);
        let unhandled = UNHANDLED.replace(false);
        // TranslateMessage: ⌘ shortcuts and remapped keys type nothing.
        if m.cmd || remapped {
            return;
        }
        if m.ctrl && !m.opt {
            let c = match vk {
                0x41..=0x5A => Some(vk - 0x40),
                0xDB => Some(0x1B),
                0xDC => Some(0x1C),
                0xDD => Some(0x1D),
                0x20 => Some(0x20),
                0x0D => Some(0x0A),
                0x08 => Some(0x7F),
                _ => None,
            };
            if let Some(c) = c {
                call(self.h(), WM_CHAR, WPARAM(c as usize), LPARAM(1));
            }
            return;
        }
        match vk {
            0x0D | 0x09 | 0x1B => {
                call(self.h(), WM_CHAR, WPARAM(vk as usize), LPARAM(1));
                RECENT.with(|r| r.borrow_mut().clear());
            }
            0x08 => {
                call(self.h(), WM_CHAR, WPARAM(0x08), LPARAM(1));
                RECENT.with(|r| {
                    r.borrow_mut().pop();
                });
            }
            0x20 | 0x30..=0x5A | 0x60..=0x6F | 0xBA..=0xE2 | 0x0C => {
                // ⌥ shortcuts the workbench took do not also type their special character.
                if m.opt && !unhandled {
                    return;
                }
                self.interpret(ev);
            }
            // Navigation, function and editing keys type nothing.
            _ => {}
        }
    }

    fn interpret(&self, ev: &NSEvent) {
        let arr = NSArray::from_slice(&[ev]);
        self.interpretKeyEvents(&arr);
    }

    /// The input method's composition, underlined at the caret over the editor.
    fn draw_marked(&self, cg: CGContextRef) {
        let marked = self.ivars().marked.borrow().clone();
        if marked.is_empty() || cg.is_null() {
            return;
        }
        let (x, y, h) = CARET.get().unwrap_or((40.0, 80.0, 18.0));
        let fmt = crate::w::dwrite::IDWriteTextFormat::new("JetBrains Mono", (h * 0.62).clamp(10.0, 28.0), 400, false);
        let w = fmt.measure(&marked);
        unsafe {
            let dark = system_dark();
            ffi::fill_color(cg, if dark { 0x2B2D30FF } else { 0xFFFFFFFF });
            ffi::CGContextFillRect(cg, ffi::CGRect::new(x as f64, y as f64, (w + 2.0) as f64, h as f64));
            let fg = if dark { 0xDFE1E5FF } else { 0x1E1F22FF };
            let _ = fmt.SetParagraphAlignment(crate::w::dwrite::DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            fmt.draw_text(cg, &marked, x + 1.0, y, w + 2.0, h, fg);
            ffi::fill_color(cg, fg);
            ffi::CGContextFillRect(cg, ffi::CGRect::new(x as f64 + 1.0, (y + h - 2.0) as f64, w as f64, 1.0));
        }
    }
}

// ------------------------------------------------------------------------------- the window

pub(crate) struct WindowIvars {
    hwnd: Cell<usize>,
    pressed: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OsirisWorkbenchWindow"]
    #[ivars = WindowIvars]
    pub(crate) struct OsirisWindow;

    impl OsirisWindow {
        /// Clicks in the 40 px title bar belong to the workbench (tabs, run widget, search),
        /// except on the traffic lights. AppKit's title bar view would otherwise take them.
        #[unsafe(method(sendEvent:))]
        fn send_event(&self, ev: &NSEvent) {
            let t = ev.r#type();
            let mouse = matches!(t, NSEventType::LeftMouseDown | NSEventType::LeftMouseUp | NSEventType::LeftMouseDragged | NSEventType::RightMouseDown | NSEventType::RightMouseUp | NSEventType::MouseMoved);
            let style = self.styleMask();
            if mouse && style.contains(NSWindowStyleMask::FullSizeContentView) && !style.contains(NSWindowStyleMask::FullScreen) {
                let p = ev.locationInWindow();
                let h = self.frame().size.height;
                let in_bar = h - p.y < TITLE_H;
                let pressed = self.ivars().pressed.get();
                if (in_bar || pressed) && !self.over_traffic_light(p) {
                    if let Some(view) = self.contentView().and_then(|v| v.downcast::<OsirisView>().ok()) {
                        match t {
                            NSEventType::LeftMouseDown => {
                                self.ivars().pressed.set(true);
                                view.on_mouse_down(ev);
                                if !view.ivars().in_title.get() {
                                    self.makeFirstResponder(Some(&view));
                                } else {
                                    self.ivars().pressed.set(false);
                                }
                            }
                            NSEventType::LeftMouseDragged => view.mouse(ev, WM_MOUSEMOVE),
                            NSEventType::LeftMouseUp => {
                                self.ivars().pressed.set(false);
                                view.on_mouse_up(ev);
                            }
                            NSEventType::RightMouseDown => {
                                BUTTONS.set(BUTTONS.get() | 2);
                                view.mouse(ev, WM_RBUTTONDOWN);
                            }
                            NSEventType::RightMouseUp => {
                                BUTTONS.set(BUTTONS.get() & !2);
                                view.mouse(ev, WM_RBUTTONUP);
                            }
                            _ => view.on_mouse_moved(ev),
                        }
                        return;
                    }
                }
            }
            let _: () = unsafe { msg_send![super(self), sendEvent: ev] };
        }

        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }
    }
);

impl OsirisWindow {
    fn over_traffic_light(&self, p: NSPoint) -> bool {
        [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton].into_iter().any(|b| {
            self.standardWindowButton(b).is_some_and(|btn| {
                let r = btn.convertRect_toView(btn.bounds(), None);
                let r = NSRect::new(NSPoint::new(r.origin.x - 4.0, r.origin.y - 4.0), NSSize::new(r.size.width + 8.0, r.size.height + 8.0));
                p.x >= r.origin.x && p.x <= r.origin.x + r.size.width && p.y >= r.origin.y && p.y <= r.origin.y + r.size.height
            })
        })
    }
}

// ------------------------------------------------------------------------------- delegate

/// What a menu bar item does.
#[derive(Clone, Debug)]
pub enum MenuItem {
    /// A Windows shortcut sent to the workbench: (title, mac key equivalent, ⌘⇧⌥⌃ mask, vk, ctrl, shift, alt).
    Key { title: String, key: String, mods: u8, vk: u16, ctrl: bool, shift: bool, alt: bool },
    /// `WM_COMMAND` with this id.
    Command { title: String, key: String, mods: u8, id: usize },
    /// A standard AppKit action sent down the responder chain.
    Native { title: String, key: String, mods: u8, selector: &'static str },
    Separator,
    Submenu { title: String, items: Vec<MenuItem> },
}

#[derive(Clone)]
enum MenuAction {
    Key(u16, Forced),
    Command(usize),
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OsirisAppDelegate"]
    pub(crate) struct OsirisDelegate;

    impl OsirisDelegate {
        #[unsafe(method(osirisMenu:))]
        fn menu_action(&self, sender: &NSMenuItem) {
            let tag = sender.tag() as usize;
            let Some(action) = MENU_ACTIONS.with(|a| a.borrow().get(tag).cloned()) else { return };
            let active = foreground();
            let h = if active.0.is_null() { hwnd(MAIN.get()) } else { active };
            match action {
                MenuAction::Key(vk, f) => replay_key(h, vk, f),
                MenuAction::Command(id) => {
                    call(h, WM_COMMAND, WPARAM(id), LPARAM(0));
                }
            }
            invalidate(h);
        }
    }

    unsafe impl NSObjectProtocol for OsirisDelegate {}

    unsafe impl NSApplicationDelegate for OsirisDelegate {
        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _: &NSApplication) -> NSApplicationTerminateReply {
            let windows = workbench_windows();
            if windows.is_empty() {
                return NSApplicationTerminateReply::TerminateNow;
            }
            defer(move || {
                for (h, _) in workbench_windows() {
                    call(h, WM_CLOSE, WPARAM(0), LPARAM(0));
                    if exists(h) {
                        break;
                    }
                }
            });
            NSApplicationTerminateReply::TerminateCancel
        }

        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _: &NSApplication, urls: &NSArray<NSURL>) {
            let paths: Vec<PathBuf> = urls.iter().filter_map(|u| u.path()).map(|p| PathBuf::from(p.to_string())).collect();
            let active = foreground();
            let h = if active.0.is_null() { hwnd(MAIN.get()) } else { active };
            if !paths.is_empty() && !h.0.is_null() {
                drop_files(h, paths);
            }
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _: &NSApplication, visible: bool) -> bool {
            if !visible && let Some((w, _)) = main_ns() {
                w.makeKeyAndOrderFront(None);
            }
            true
        }

        #[unsafe(method(applicationSupportsSecureRestorableState:))]
        fn secure_restore(&self, _: &NSApplication) -> bool {
            true
        }
    }

    unsafe impl NSWindowDelegate for OsirisDelegate {
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, w: &NSWindow) -> bool {
            if let Ok(w) = w.retain().downcast::<OsirisWindow>() {
                post(hwnd(w.ivars().hwnd.get()), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            false
        }

        #[unsafe(method(windowDidBecomeKey:))]
        fn did_become_key(&self, n: &NSNotification) {
            if let Some(h) = notified(n) {
                with_ns(h, |w, _| place_traffic_lights(w));
                call(h, WM_ACTIVATE, WPARAM(WA_ACTIVE as usize), LPARAM(0));
            }
        }

        #[unsafe(method(windowDidResignKey:))]
        fn did_resign_key(&self, n: &NSNotification) {
            if let Some(h) = notified(n) {
                with_ns(h, |w, _| place_traffic_lights(w));
                MODS.with(|m| *m.borrow_mut() = Mods::default());
                call(h, WM_ACTIVATE, WPARAM(WA_INACTIVE as usize), LPARAM(0));
                call(h, WM_KILLFOCUS, WPARAM(0), LPARAM(0));
            }
        }

        #[unsafe(method(windowDidResize:))]
        fn did_resize(&self, n: &NSNotification) {
            if let Some(h) = notified(n) {
                with_ns(h, |w, _| place_traffic_lights(w));
            }
        }

        #[unsafe(method(windowDidEnterFullScreen:))]
        fn did_enter_full_screen(&self, n: &NSNotification) {
            if let Some(h) = notified(n) {
                invalidate(h);
            }
        }

        #[unsafe(method(windowDidExitFullScreen:))]
        fn did_exit_full_screen(&self, n: &NSNotification) {
            if let Some(h) = notified(n) {
                with_ns(h, |w, _| place_traffic_lights(w));
                invalidate(h);
            }
        }

        #[unsafe(method(windowDidChangeBackingProperties:))]
        fn did_change_backing(&self, n: &NSNotification) {
            if let Some(h) = notified(n) {
                invalidate(h);
            }
        }

        #[unsafe(method(windowDidDeminiaturize:))]
        fn did_deminiaturize(&self, n: &NSNotification) {
            if let Some(h) = notified(n) {
                with_ns(h, |w, _| place_traffic_lights(w));
                invalidate(h);
            }
        }
    }
);

fn notified(n: &NSNotification) -> Option<HWND> {
    let obj = n.object()?;
    let w = obj.downcast::<OsirisWindow>().ok()?;
    Some(hwnd(w.ivars().hwnd.get()))
}

fn ensure_app(mtm: MainThreadMarker) {
    if DELEGATE.with(|d| d.borrow().is_some()) {
        return;
    }
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let delegate: Retained<OsirisDelegate> = unsafe { msg_send![OsirisDelegate::alloc(mtm), init] };
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    DELEGATE.with(|d| *d.borrow_mut() = Some(delegate));
    menu_bar(default_menu());
}

pub const SHOW_NOTES: usize = 0x5101;
pub const CHECK_UPDATES: usize = 0x5102;
pub const TERMINAL_FOCUSED: usize = 0x5103;

fn key_item(title: &str, key: &str, mods: u8, vk: u16, ctrl: bool, shift: bool, alt: bool) -> MenuItem {
    MenuItem::Key { title: title.into(), key: key.into(), mods, vk, ctrl, shift, alt }
}

fn native(title: &str, key: &str, mods: u8, selector: &'static str) -> MenuItem {
    MenuItem::Native { title: title.into(), key: key.into(), mods, selector }
}

/// ⌘ = 1, ⇧ = 2, ⌥ = 4, ⌃ = 8.
pub(crate) fn default_menu() -> Vec<MenuItem> {
    vec![
        MenuItem::Submenu {
            title: "Osiris".into(),
            items: vec![
                native("About Osiris", "", 0, "orderFrontStandardAboutPanel:"),
                MenuItem::Separator,
                key_item("Settings…", ",", 1, 0x53, true, false, true),
                MenuItem::Separator,
                native("Hide Osiris", "h", 1, "hide:"),
                native("Hide Others", "h", 1 | 4, "hideOtherApplications:"),
                native("Show All", "", 0, "unhideAllApplications:"),
                MenuItem::Separator,
                native("Quit Osiris", "q", 1, "terminate:"),
            ],
        },
        MenuItem::Submenu {
            title: "File".into(),
            items: vec![
                key_item("Open…", "o", 1, 0x4F, true, false, false),
                key_item("Recent Files", "e", 1, 0x45, true, false, false),
                MenuItem::Separator,
                key_item("Close Tab", "w", 1, 0x73, true, false, false),
                key_item("Save All", "s", 1, 0x53, true, false, false),
            ],
        },
        MenuItem::Submenu {
            title: "Edit".into(),
            items: vec![
                native("Undo", "z", 1, "undo:"),
                native("Redo", "z", 1 | 2, "redo:"),
                MenuItem::Separator,
                native("Cut", "x", 1, "cut:"),
                native("Copy", "c", 1, "copy:"),
                native("Paste", "v", 1, "paste:"),
                native("Select All", "a", 1, "selectAll:"),
                MenuItem::Separator,
                key_item("Find…", "f", 1, 0x46, true, false, false),
                key_item("Replace…", "r", 1, 0x52, true, false, false),
                key_item("Find in Files…", "f", 1 | 2, 0x46, true, true, false),
            ],
        },
        MenuItem::Submenu {
            title: "View".into(),
            items: vec![
                key_item("Search Everywhere", "", 0, 0x4E, true, true, false),
                MenuItem::Separator,
                native("Enter Full Screen", "f", 1 | 8, "toggleFullScreen:"),
            ],
        },
        MenuItem::Submenu {
            title: "Run".into(),
            items: vec![
                key_item("Build Project", "b", 1 | 8, 0x78, true, false, false),
                key_item("Run Current File", "r", 8 | 2, 0x79, true, true, false),
                key_item("Debug Current File", "d", 8 | 2, 0x78, true, true, false),
                key_item("Run", "r", 8, 0x79, false, true, false),
                key_item("Debug", "d", 8, 0x78, false, true, false),
                key_item("Stop", "\u{F705}", 1, 0x71, true, false, false),
            ],
        },
        MenuItem::Submenu {
            title: "Window".into(),
            items: vec![native("Minimize", "m", 1, "performMiniaturize:"), native("Zoom", "", 0, "performZoom:"), MenuItem::Separator, native("Bring All to Front", "", 0, "arrangeInFront:")],
        },
        MenuItem::Submenu { title: "Help".into(), items: vec![
            MenuItem::Command { title: "What's New".into(), key: String::new(), mods: 0, id: SHOW_NOTES },
            MenuItem::Command { title: "Check for Updates…".into(), key: String::new(), mods: 0, id: CHECK_UPDATES },
        ] },
    ]
}

/// Replaces the menu bar. The first submenu is the application menu.
pub fn menu_bar(items: Vec<MenuItem>) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    MENU_ACTIONS.with(|a| a.borrow_mut().clear());
    let bar = NSMenu::new(mtm);
    let mut window_menu = None;
    let mut help_menu = None;
    for item in items {
        if let MenuItem::Submenu { title, items } = item {
            let top = NSMenuItem::new(mtm);
            let sub = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(&title));
            build_menu(mtm, &sub, items);
            top.setSubmenu(Some(&sub));
            bar.addItem(&top);
            match title.as_str() {
                "Window" => window_menu = Some(sub),
                "Help" => help_menu = Some(sub),
                _ => {}
            }
        }
    }
    app.setMainMenu(Some(&bar));
    if let Some(w) = window_menu {
        app.setWindowsMenu(Some(&w));
    }
    if let Some(h) = help_menu {
        app.setHelpMenu(Some(&h));
    }
}

fn build_menu(mtm: MainThreadMarker, menu: &NSMenu, items: Vec<MenuItem>) {
    let target = DELEGATE.with(|d| d.borrow().clone());
    for item in items {
        let mods_of = |m: u8| {
            let mut f = NSEventModifierFlags::empty();
            if m & 1 != 0 {
                f |= NSEventModifierFlags::Command;
            }
            if m & 2 != 0 {
                f |= NSEventModifierFlags::Shift;
            }
            if m & 4 != 0 {
                f |= NSEventModifierFlags::Option;
            }
            if m & 8 != 0 {
                f |= NSEventModifierFlags::Control;
            }
            f
        };
        let add = |title: &str, key: &str, mods: u8, action: Option<Sel>| -> Retained<NSMenuItem> {
            let mi = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), action, &NSString::from_str(key)) };
            if !key.is_empty() {
                mi.setKeyEquivalentModifierMask(mods_of(mods));
            }
            menu.addItem(&mi);
            mi
        };
        match item {
            MenuItem::Separator => menu.addItem(&NSMenuItem::separatorItem(mtm)),
            MenuItem::Submenu { title, items } => {
                let top = add(&title, "", 0, None);
                let sub = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(&title));
                build_menu(mtm, &sub, items);
                top.setSubmenu(Some(&sub));
            }
            MenuItem::Native { title, key, mods, selector } => {
                let s = Sel::register(&std::ffi::CString::new(selector).unwrap_or_default());
                add(&title, &key, mods, Some(s));
            }
            MenuItem::Key { title, key, mods, vk, ctrl, shift, alt } => {
                let tag = MENU_ACTIONS.with(|a| {
                    let mut a = a.borrow_mut();
                    a.push(MenuAction::Key(vk, Forced { ctrl, shift, alt }));
                    a.len() - 1
                });
                let mi = add(&title, &key, mods, Some(sel!(osirisMenu:)));
                mi.setTag(tag as isize);
                if let Some(t) = &target {
                    unsafe { mi.setTarget(Some(t)) };
                }
            }
            MenuItem::Command { title, key, mods, id } => {
                let tag = MENU_ACTIONS.with(|a| {
                    let mut a = a.borrow_mut();
                    a.push(MenuAction::Command(id));
                    a.len() - 1
                });
                let mi = add(&title, &key, mods, Some(sel!(osirisMenu:)));
                mi.setTag(tag as isize);
                if let Some(t) = &target {
                    unsafe { mi.setTarget(Some(t)) };
                }
            }
        }
    }
}

/// The CGContext of the current `WM_PAINT`, or null.
pub(crate) fn paint_context() -> CGContextRef {
    CG.get()
}

/// For the painter: runs `f` with `ctx` as the current context (off-screen frames).
pub fn with_context<R>(ctx: CGContextRef, f: impl FnOnce() -> R) -> R {
    let old = CG.replace(ctx);
    let r = f();
    CG.set(old);
    r
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;

    fn translated(vk: u16, mask: u8) -> (u16, bool, bool, bool) {
        let m = Mods { cmd: mask & 1 != 0, shift: mask & 2 != 0, opt: mask & 4 != 0, ctrl: mask & 8 != 0, caps: false };
        let (key, f) = mac_keymap(vk, &m);
        (key, f.ctrl, f.shift, f.alt)
    }

    #[test]
    fn menu_and_keyboard_agree() {
        let mut keys = std::collections::HashSet::new();
        for menu in default_menu() {
            let MenuItem::Submenu { items, .. } = menu else { continue };
            for item in items {
                if let MenuItem::Key { title, key, mods, vk, ctrl, shift, alt } = item {
                    if key.is_empty() { continue; }
                    assert!(keys.insert((key.clone(),mods)), "{title}");
                    let physical = match key.as_str() {
                        "," => 0xBC,
                        "\u{F705}" => 0x71,
                        _ => key.as_bytes()[0].to_ascii_uppercase() as u16,
                    };
                    assert_eq!(translated(physical,mods), (vk,ctrl,shift,alt), "{title}");
                }
            }
        }
    }

    #[test]
    fn movement_search_and_tools() {
        for vk in 0x30..=0x39 {
            assert_eq!(translated(vk,1), (vk,false,false,true));
        }
        for (key,mods,to,ctrl,shift,alt) in [
            (0x25,1,0x24,false,false,false),(0x27,3,0x23,false,true,false),
            (0x26,1,0x24,true,false,false),(0x28,3,0x23,true,true,false),
            (0x25,4,0x25,true,false,false),(0x27,6,0x27,true,true,false),
            (0x08,4,0x08,true,false,false),(0x2e,4,0x2e,true,false,false),
            (0x08,1,0x59,true,false,false),(0x26,4,0x57,true,false,false),
            (0x28,4,0x57,true,true,false),(0x4f,3,0x4e,true,true,false),
            (0x4c,1,0x47,true,false,false),(0x47,3,0x72,false,true,false),
            (0x4e,1,0x2d,false,false,true),(0x4e,3,0x2d,true,true,true),
            (0x2e,1,0x2e,false,false,true),(0xdb,1,0x25,true,false,true),
            (0xdd,3,0x27,false,true,true),(0xba,1,0x53,true,true,true),
        ] {
            assert_eq!(translated(key,mods),(to,ctrl,shift,alt));
        }
        for (code,vk) in [(122,0x70),(120,0x71),(98,0x76),(100,0x77),(101,0x78),(109,0x79),(111,0x7b)] {
            assert_eq!(vk_of(code,None),vk);
        }
    }
}
