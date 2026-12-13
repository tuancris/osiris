//! Rust + AppKit front end (first step). It opens a native NSWindow with an
//! NSTextView for the file given on the command line. The Islands workbench
//! of the Windows build is not ported to AppKit yet, and this file has not
//! been built on a Mac: treat it as a starting point.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSScrollView, NSTextView, NSWindow, NSWindowStyleMask};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use std::path::PathBuf;

#[allow(unused_unsafe)]
pub fn run(arg: Option<PathBuf>) {
    let mtm = MainThreadMarker::new().expect("AppKit must run on the main thread");
    let text = arg.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    let title = arg.as_ref().and_then(|p| p.file_name()).map(|n| format!("{} – Osiris", n.to_string_lossy())).unwrap_or_else(|| "Osiris".into());
    unsafe {
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1100.0, 720.0));
        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable | NSWindowStyleMask::Resizable;
        let window: Retained<NSWindow> = NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), rect, style, NSBackingStoreType::Buffered, false);
        window.setReleasedWhenClosed(false);
        window.setTitle(&NSString::from_str(&title));
        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect);
        scroll.setHasVerticalScroller(true);
        let view = NSTextView::initWithFrame(NSTextView::alloc(mtm), rect);
        view.setString(&NSString::from_str(&text));
        scroll.setDocumentView(Some(&view));
        window.setContentView(Some(&scroll));
        window.center();
        window.makeKeyAndOrderFront(None);
        app.run();
    }
}
