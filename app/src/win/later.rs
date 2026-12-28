//! One-shot timers of the editor. Asking again starts the wait anew.

use super::app::App;

/// The next frame of a moving caret.
pub const CARET: usize = 20;
/// Parameter Info after `(`.
pub const PARAMETERS: usize = 21;
/// The documentation beside the completion list.
pub const DOCS: usize = 22;
/// Imports of new names, once typing pauses.
pub const IMPORTS: usize = 23;

pub fn owns(id: usize) -> bool {
    (CARET..=IMPORTS).contains(&id)
}

impl App {
    pub(super) fn later(&self, id: usize, ms: u32) {
        #[cfg(not(test))]
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(self.hwnd), id, ms.max(1), None);
        }
        #[cfg(test)]
        let _ = (id, ms);
    }

    /// The wait is over; the window repaints afterwards.
    pub fn later_fire(&mut self, id: usize) {
        match id {
            PARAMETERS => self.parameter_info(Some('(')),
            IMPORTS => self.imports_fire(),
            _ => {}
        }
    }
}
