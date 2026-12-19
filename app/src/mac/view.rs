//! The window and the two custom views the workbench paints into: the chrome (title bar,
//! stripes, islands, tabs, status bar) and an overlay for popups such as Go to File. Text views
//! for editors and the console sit between them as ordinary AppKit subviews.

use std::cell::Cell;

use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained};
use objc2_app_kit::*;
use objc2::runtime::ProtocolObject;
use objc2_foundation::{NSArray, NSObject, NSPoint, NSRect, NSSize, NSString, NSURL};

use super::{gfx::color, with_app};
use crate::theme::Theme;

/// Height of the title bar the traffic lights are centred in.
pub(super) const TITLE_H: f64 = 40.0;
/// Width the traffic lights take, so the toolbar widgets start after them.
pub(super) const TRAFFIC_LIGHTS_W: f64 = 76.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Role {
    /// The content view: stripes, islands, tabs, status bar.
    #[default]
    Base,
    /// Title bar widgets, inside AppKit's title bar so clicks reach them.
    Title,
    /// Popups above the editors.
    Overlay,
}

#[derive(Default)]
pub(super) struct ChromeState {
    pub role: Cell<Role>,
    /// The base view takes keyboard focus only for the project tree, so toolbar and tab clicks
    /// leave the editor focused.
    pub accept_focus: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OsirisChromeView"]
    #[ivars = ChromeState]
    pub(super) struct ChromeView;

    impl ChromeView {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool {
            true
        }

        #[unsafe(method(isOpaque))]
        fn opaque(&self) -> bool {
            self.ivars().role.get() == Role::Base
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            self.ivars().role.get() == Role::Base && self.ivars().accept_focus.get()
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
            let size = self.bounds().size;
            let role = self.ivars().role.get();
            with_app(|app| match role {
                Role::Base => app.paint(size),
                Role::Title => app.paint_title_view(size),
                Role::Overlay => app.paint_overlay(size),
            });
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let p = self.point(event);
            let role = self.ivars().role.get();
            with_app(|app| app.mouse_down(role, p, event));
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            let p = self.point(event);
            with_app(|app| app.mouse_dragged(p));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let p = self.point(event);
            let role = self.ivars().role.get();
            with_app(|app| app.mouse_up(role, p));
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            let p = self.point(event);
            let role = self.ivars().role.get();
            with_app(|app| app.mouse_moved(role, Some(p)));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            let role = self.ivars().role.get();
            with_app(|app| app.mouse_moved(role, None));
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            let p = self.point(event);
            if self.ivars().role.get() == Role::Base {
                with_app(|app| app.context_menu(p, event));
            }
        }

        #[unsafe(method(otherMouseUp:))]
        fn other_mouse_up(&self, event: &NSEvent) {
            let p = self.point(event);
            if self.ivars().role.get() == Role::Base {
                with_app(|app| app.middle_click(p));
            }
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let p = self.point(event);
            let precise = event.hasPreciseScrollingDeltas();
            let (dx, dy) = (event.scrollingDeltaX(), event.scrollingDeltaY());
            let (dx, dy) = if precise { (dx, dy) } else { (dx * 24.0, dy * 24.0) };
            let role = self.ivars().role.get();
            with_app(|app| app.scroll(role, p, dx, dy));
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            let handled = with_app(|app| app.key_down(event)).unwrap_or(false);
            if !handled {
                let _: () = unsafe { msg_send![super(self), keyDown: event] };
            }
        }

        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            if dropped_paths(sender).is_empty() { NSDragOperation::None } else { NSDragOperation::Copy }
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            let paths = dropped_paths(sender);
            let any = !paths.is_empty();
            with_app(|app| {
                for path in paths {
                    app.open_path(path);
                }
            });
            any
        }

        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            with_app(|app| app.chrome_focus(true));
            true
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> bool {
            self.ivars().accept_focus.set(false);
            with_app(|app| app.chrome_focus(false));
            true
        }
    }
);

impl ChromeView {
    pub fn new(mtm: MainThreadMarker, frame: NSRect, role: Role) -> Retained<Self> {
        let state = ChromeState { role: Cell::new(role), accept_focus: Cell::new(false) };
        let view: Retained<Self> = unsafe { msg_send![super(Self::alloc(mtm).set_ivars(state)), initWithFrame: frame] };
        view.setAutoresizingMask(if role == Role::Title {
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMinYMargin
        } else {
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable
        });
        let options = NSTrackingAreaOptions::MouseMoved
            | NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::ActiveInKeyWindow
            | NSTrackingAreaOptions::InVisibleRect;
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), NSRect::ZERO, options, Some(&view), None)
        };
        view.addTrackingArea(&area);
        if role == Role::Base {
            let types = NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]);
            view.registerForDraggedTypes(&types);
        }
        view
    }

    /// Lets the next `makeFirstResponder` give this view the keyboard (project tree).
    pub fn allow_focus(&self) {
        self.ivars().accept_focus.set(true);
    }

    fn point(&self, event: &NSEvent) -> (f64, f64) {
        let p = self.convertPoint_fromView(event.locationInWindow(), None);
        (p.x, p.y)
    }
}

define_class!(
    /// Watches modifier presses for Search Everywhere (double ⇧) before AppKit routes them.
    #[unsafe(super(NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OsirisWindow"]
    pub(super) struct Window;

    impl Window {
        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            if event.r#type() == NSEventType::FlagsChanged {
                with_app(|app| app.flags_changed(event));
            } else if event.r#type() == NSEventType::KeyDown {
                with_app(|app| app.any_key());
            }
            let _: () = unsafe { msg_send![super(self), sendEvent: event] };
        }
    }
);

pub(super) fn create_window(mtm: MainThreadMarker, theme: &Theme) -> (Retained<Window>, Retained<ChromeView>) {
    let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1280.0, 800.0));
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable
        | NSWindowStyleMask::FullSizeContentView;
    let window: Retained<Window> = unsafe {
        msg_send![
            super(Window::alloc(mtm).set_ivars(())),
            initWithContentRect: frame,
            styleMask: style,
            backing: NSBackingStoreType::Buffered,
            defer: false
        ]
    };
    // The controller keeps the window for the app's lifetime.
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&NSString::from_str("Osiris"));
    window.setTitlebarAppearsTransparent(true);
    window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    window.setMovableByWindowBackground(false);
    window.setContentMinSize(NSSize::new(720.0, 420.0));
    window.setBackgroundColor(Some(&color(theme.frame)));
    window.setCollectionBehavior(NSWindowCollectionBehavior::FullScreenPrimary);
    window.setTabbingMode(NSWindowTabbingMode::Disallowed);
    let chrome = ChromeView::new(mtm, frame, Role::Base);
    window.setContentView(Some(&chrome));
    window.center();
    window.setFrameAutosaveName(&NSString::from_str("Osiris.Workbench"));
    (window, chrome)
}

/// Centres the traffic lights in the 40px title bar, as JetBrains IDEs do on macOS. AppKit lays
/// the title bar out again on resize, focus and full-screen changes, so callers repeat this.
pub(super) fn place_traffic_lights(window: &NSWindow) {
    if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
        return;
    }
    let Some(close) = window.standardWindowButton(NSWindowButton::CloseButton) else { return };
    let Some(mini) = window.standardWindowButton(NSWindowButton::MiniaturizeButton) else { return };
    let Some(zoom) = window.standardWindowButton(NSWindowButton::ZoomButton) else { return };
    // SAFETY: the title bar views are owned by the window, which outlives this call.
    let Some(container) = (unsafe { close.superview().and_then(|bar| bar.superview()) }) else { return };
    let window_h = window.frame().size.height;
    let mut bar = container.frame();
    bar.size.height = TITLE_H;
    bar.origin.y = window_h - TITLE_H;
    container.setFrame(bar);
    if let Some(bar) = unsafe { close.superview() } {
        let bounds = bar.bounds();
        for view in bar.subviews().iter() {
            if let Ok(title) = view.downcast::<ChromeView>() {
                title.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), bounds.size));
            }
        }
    }
    let spacing = (mini.frame().origin.x - close.frame().origin.x).clamp(18.0, 26.0);
    let mut x = 14.0;
    for button in [&close, &mini, &zoom] {
        let size = button.frame().size;
        button.setFrameOrigin(NSPoint::new(x, ((TITLE_H - size.height) / 2.0).round()));
        x += spacing;
    }
}

pub(super) fn apply_appearance(app: &NSApplication, theme: &Theme) {
    let name = unsafe { if theme.dark { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } };
    if let Some(appearance) = NSAppearance::appearanceNamed(name) {
        app.setAppearance(Some(&appearance));
    }
}

pub(super) fn has_superview(view: &NSView) -> bool {
    // SAFETY: only compared against None; the superview is not retained past this call.
    unsafe { view.superview() }.is_some()
}

/// The window's theme frame (title bar, traffic lights) around a content view.
pub(super) fn superview(view: &NSView) -> Option<Retained<NSView>> {
    // SAFETY: the superview is retained for the caller.
    unsafe { view.superview() }
}

/// File URLs on a drag pasteboard (Finder drags files and folders this way).
fn dropped_paths(sender: &ProtocolObject<dyn NSDraggingInfo>) -> Vec<std::path::PathBuf> {
    let board = sender.draggingPasteboard();
    let Some(items) = board.pasteboardItems() else { return Vec::new() };
    let kind = unsafe { NSPasteboardTypeFileURL };
    items
        .iter()
        .filter_map(|item| item.stringForType(kind))
        .filter_map(|url| NSURL::URLWithString(&url))
        .filter_map(|url| super::path_from_url(&url))
        .collect()
}

/// The class of the view that receives a click at `point` (window coordinates), for QA logs.
pub(super) fn hit_view(window: &NSWindow, point: NSPoint) -> String {
    let Some(frame) = window.contentView().and_then(|v| superview(&v)) else { return "none".into() };
    let local = frame.convertPoint_fromView(point, None);
    frame.hitTest(local).map(|v| v.class().name().to_string_lossy().into_owned()).unwrap_or_else(|| "none".into())
}

/// Puts the title bar widget view inside AppKit's title bar, below the traffic lights. Views in
/// the title bar receive clicks there; the content view underneath does not.
pub(super) fn install_title_view(window: &NSWindow, title: &ChromeView) {
    let Some(close) = window.standardWindowButton(NSWindowButton::CloseButton) else { return };
    let Some(bar) = (unsafe { close.superview() }) else { return };
    title.setFrame(bar.bounds());
    bar.addSubview_positioned_relativeTo(title, NSWindowOrderingMode::Below, Some(&close));
}
