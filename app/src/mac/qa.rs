//! Scripted UI checks without screen recording: `OSIRIS_QA="open=src/app.py;wait=800;shot=/tmp/a.png;quit"`
//! runs each step on the main thread and renders the window (title bar included) to PNG.
//! Unset in normal use; nothing here runs unless the variable is present.

use std::path::PathBuf;

use objc2::{DefinedClass, MainThreadOnly, sel};
use objc2_app_kit::*;
use objc2_foundation::{NSDictionary, NSString, NSTimer};

use super::{Controller, tools::Tool};

pub(super) fn steps() -> Option<Vec<String>> {
    let script = std::env::var("OSIRIS_QA").ok()?;
    Some(script.split(';').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).rev().collect())
}

impl Controller {
    pub(super) fn qa_next(&self) {
        let step = self.ivars().qa.borrow_mut().as_mut().and_then(Vec::pop);
        let Some(step) = step else { return };
        let (name, arg) = step.split_once('=').unwrap_or((&step, ""));
        let mut delay = 0.15;
        match name {
            "open" => {
                let path = PathBuf::from(arg);
                let path = if path.is_relative() {
                    self.ivars().root.borrow().as_ref().map(|root| root.path.join(&path)).unwrap_or(path)
                } else {
                    path
                };
                self.open_path(path);
                delay = 0.4;
            }
            "wait" => delay = arg.parse::<f64>().unwrap_or(500.0) / 1000.0,
            "run" => self.run_current_file(),
            "quick" => {
                self.show_quick_open(super::quick::Mode::Files);
                let field = self.ivars().quick.borrow().as_ref().map(|p| p.field());
                if let Some(field) = field {
                    field.setStringValue(&NSString::from_str(arg));
                }
                self.filter_quick_open();
                delay = 0.6;
            }
            "recent" => self.show_quick_open(super::quick::Mode::Recent),
            "dismiss" => self.dismiss_quick_open(),
            "tool" => {
                let tool = [Tool::Project, Tool::Run, Tool::Terminal, Tool::Notifications, Tool::Commit]
                    .into_iter()
                    .find(|tool| tool.title().eq_ignore_ascii_case(arg));
                if let Some(tool) = tool {
                    self.toggle_tool(tool);
                }
            }
            "theme" => {
                crate::state::set("theme", arg);
                self.apply_theme(crate::theme::Theme::by_id(arg));
            }
            "type" => {
                if let Some(editor) = self.active_editor() {
                    let text: &NSTextView = &editor.view;
                    let range = NSTextInputClient::selectedRange(text);
                    unsafe { text.insertText_replacementRange(&NSString::from_str(&arg.replace("\\n", "\n")), range) };
                }
            }
            "hover" => {
                let (x, y) = arg.split_once(',').unwrap_or(("0", "0"));
                self.mouse_moved(super::view::Role::Base, Some((x.parse().unwrap_or(0.0), y.parse().unwrap_or(0.0))));
            }
            "size" => {
                let (w, h) = arg.split_once('x').unwrap_or(("1280", "800"));
                let window = &self.ui().window;
                let mut frame = window.frame();
                frame.size.width = w.parse().unwrap_or(1280.0);
                frame.size.height = h.parse().unwrap_or(800.0);
                window.setFrame_display(frame, true);
            }
            "click" => {
                let (x, y) = arg.split_once(',').unwrap_or(("0", "0"));
                self.qa_click(x.parse().unwrap_or(0.0), y.parse().unwrap_or(0.0));
                delay = 0.4;
            }
            "shot" => self.qa_snapshot(arg),
            "quit" => {
                for editor in self.editor_snapshot() {
                    editor.dirty.set(false);
                }
                self.stop_runner();
                NSApplication::sharedApplication(self.mtm()).terminate(None);
                return;
            }
            _ => eprintln!("osiris qa: unknown step {step}"),
        }
        unsafe {
            NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(delay, self, sel!(qaStep:), None, false);
        }
    }

    /// Sends a left click at top-left based window coordinates through `-[NSWindow sendEvent:]`,
    /// so title bar hit-testing is the real one.
    fn qa_click(&self, x: f64, y: f64) {
        let window = &self.ui().window;
        let height = window.contentView().map(|v| v.frame().size.height).unwrap_or(0.0);
        let point = objc2_foundation::NSPoint::new(x, height - y);
        for kind in [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp] {
            let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind,
                point,
                NSEventModifierFlags::empty(),
                0.0,
                window.windowNumber(),
                None,
                0,
                1,
                1.0,
            );
            if let Some(event) = event {
                window.sendEvent(&event);
            }
        }
        let target = super::view::hit_view(window, point);
        eprintln!("osiris qa: click {x},{y} -> {target}");
    }

    fn qa_snapshot(&self, path: &str) {
        let window = &self.ui().window;
        // The theme frame draws the title bar and traffic lights around the content view.
        let frame_view = if std::env::var_os("OSIRIS_QA_CONTENT").is_some() {
            objc2::rc::Retained::into_super(self.ui().chrome.clone())
        } else {
            let Some(frame_view) = super::view::superview(&self.ui().chrome) else { return };
            frame_view
        };
        frame_view.displayIfNeeded();
        let bounds = frame_view.bounds();
        let Some(rep) = frame_view.bitmapImageRepForCachingDisplayInRect(bounds) else { return };
        frame_view.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
        let props = NSDictionary::new();
        if let Some(png) = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &props) } {
            let ok = std::fs::write(path, png.to_vec()).is_ok();
            eprintln!("osiris qa: {path} {}x{} {}", bounds.size.width, bounds.size.height, if ok { "ok" } else { "failed" });
        }
        let _ = window;
    }
}
