//! Keyboard focus shared by every dialog.
//!
//! The common widgets (`ui_button`, `ui_checkbox`, `ui_combo`, `ui_field`) report themselves
//! while a dialog paints, in tab order. Tab / Shift+Tab then walk over them, Space / Enter
//! press the focused one and Enter elsewhere presses the default button, as in OpenIDEA's
//! `Dialog`. A dialog only has to paint its controls in tab order.

use super::app::{App, Hit};
use super::gfx::R;
use super::input::Mods;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Button,
    /// The filled accent button Enter presses.
    Default,
    Check,
    Combo,
    Field,
    Multiline,
}

#[derive(Clone, Copy, Debug)]
pub struct Control {
    pub id: u32,
    pub r: R,
    pub kind: Kind,
}

#[derive(Default)]
pub struct State {
    pub painting: bool,
    pub opened: bool,
    pub controls: Vec<Control>,
    /// The focused control that is not a text field (fields keep their focus in the dialog).
    pub focus: Option<u32>,
    /// Draw the ring: focus came from the keyboard.
    pub ring: bool,
    /// The field painted with a caret last time.
    pub field: Option<u32>,
}

impl State {
    pub fn reset(&mut self) {
        *self = State::default();
    }
    pub fn ringed(&self, hit: Hit) -> bool {
        self.painting && self.ring && matches!(hit, Hit::Dialog(i) if self.focus == Some(i))
    }
}

impl App {
    /// Reports a control painted by a dialog.
    pub fn dialog_control(&mut self, hit: Hit, r: R, kind: Kind) {
        if self.dlg.painting
            && let Hit::Dialog(id) = hit
        {
            self.dlg.controls.push(Control { id, r, kind });
        }
    }

    /// The 2px accent outline around a keyboard-focused control.
    pub fn dialog_ring(&mut self, hit: Hit, r: R, radius: f32) {
        if self.dlg.ringed(hit) {
            self.gfx.stroke_round(r.inset(-2.0, -2.0), radius + 2.0, self.theme.accent, 2.0);
        }
    }

    /// A mouse press on a dialog control moves the focus there without a ring.
    pub fn dialog_pressed(&mut self, id: u32) {
        let kind = self.dlg.controls.iter().find(|c| c.id == id).map(|c| c.kind);
        self.dlg.ring = false;
        self.dlg.focus = matches!(kind, Some(Kind::Button | Kind::Default | Kind::Check | Kind::Combo)).then_some(id);
    }

    fn press_dialog_control(&mut self, c: Control, clicks: u32) {
        let (x, y) = (c.r.x + c.r.w / 2.0, c.r.y + c.r.h / 2.0);
        self.with_dialog(|d, app| d.click(app, c.id, x, y, clicks));
    }

    /// Focus traversal before the dialog sees the key. Returns true when consumed.
    pub fn dialog_focus_key(&mut self, vk: u16, m: &Mods) -> bool {
        let key = VIRTUAL_KEY(vk);
        let controls = self.dlg.controls.clone();
        if controls.is_empty() {
            return false;
        }
        let current = self.dlg.focus.or(self.dlg.field);
        let at = controls.iter().position(|c| Some(c.id) == current);
        if key == VK_TAB && !m.ctrl && !m.alt {
            // Tab types into a multi-line field; Shift+Tab still leaves it.
            if self.dlg.focus.is_none() && !m.shift && at.is_some_and(|i| controls[i].kind == Kind::Multiline) {
                return false;
            }
            let n = controls.len();
            let next = match at {
                Some(i) if m.shift => (i + n - 1) % n,
                Some(i) => (i + 1) % n,
                None if m.shift => n - 1,
                None => 0,
            };
            self.focus_dialog_control(controls[next]);
            return true;
        }
        let Some(id) = self.dlg.focus else { return false };
        let Some(i) = at else {
            // The control went away (another page): the keyboard returns to the dialog.
            self.dlg.focus = None;
            return false;
        };
        let c = controls[i];
        match key {
            VK_SPACE if !m.ctrl && !m.alt => {
                self.press_dialog_control(c, 1);
                self.dlg.ring = true;
                true
            }
            VK_RETURN if !m.ctrl && !m.alt => {
                let c = if matches!(c.kind, Kind::Button | Kind::Default) { Some(c) } else { controls.iter().rfind(|c| c.kind == Kind::Default).copied() };
                if let Some(c) = c {
                    self.press_dialog_control(c, 1);
                }
                true
            }
            VK_DOWN | VK_UP if c.kind == Kind::Combo => {
                self.press_dialog_control(c, 1);
                true
            }
            VK_LEFT | VK_RIGHT if matches!(c.kind, Kind::Button | Kind::Default) => {
                let same: Vec<Control> = controls.iter().filter(|b| matches!(b.kind, Kind::Button | Kind::Default) && (b.r.y - c.r.y).abs() < 2.0).copied().collect();
                let p = same.iter().position(|b| b.id == id).unwrap_or(0);
                let n = same.len();
                let next = if key == VK_RIGHT { (p + 1) % n } else { (p + n - 1) % n };
                self.focus_dialog_control(same[next]);
                true
            }
            _ => {
                if !self.dlg.ring {
                    self.dlg.focus = None;
                }
                false
            }
        }
    }

    /// Enter the dialog did not use presses its default button.
    pub fn dialog_default_key(&mut self, vk: u16, m: &Mods) -> bool {
        if VIRTUAL_KEY(vk) != VK_RETURN || m.shift || m.alt {
            return false;
        }
        let Some(c) = self.dlg.controls.iter().rfind(|c| c.kind == Kind::Default).copied() else { return false };
        self.press_dialog_control(c, 1);
        true
    }

    fn focus_dialog_control(&mut self, c: Control) {
        self.with_dialog(|d, app| d.reveal(app, c.r));
        if matches!(c.kind, Kind::Field | Kind::Multiline) {
            self.dlg.focus = None;
            self.dlg.ring = false;
            // A triple click selects the whole value, as focusing a field with Tab does.
            self.press_dialog_control(c, if c.kind == Kind::Field { 3 } else { 1 });
            self.dlg.field = Some(c.id);
        } else {
            self.dlg.focus = Some(c.id);
            self.dlg.ring = true;
        }
    }
}
