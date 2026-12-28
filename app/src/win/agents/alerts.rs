//! What a notification does besides its balloon (Settings › Appearance & Behavior ›
//! Notifications): a sound, and a system notification while Osiris isn't the active window.

use super::*;
use std::time::Duration;

#[cfg(test)]
thread_local! {
    /// What was played and sent, for the tests.
    pub static SENT: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn mirror(app: &App) {
    let options = crate::state::options();
    let Some(n) = app.notices.last() else { return };
    if options.notifications.sound {
        #[cfg(test)]
        SENT.with_borrow_mut(|s| s.push("sound".into()));
        #[cfg(not(test))]
        crate::win::terminal::beep();
    }
    if options.notifications.system_notifications && !app.active_window {
        #[cfg(test)]
        SENT.with_borrow_mut(|s| s.push(n.title.clone()));
        crate::win::sys::os_notify(app.hwnd, &n.title, &n.body);
    }
}

/// The notification for a terminal command that ended out of sight with `code` after `took`.
pub fn command_done(tab: &str, code: i32, took: Duration) -> Option<(String, String, u8)> {
    let options = crate::state::options();
    let n = &options.notifications;
    let long = took >= Duration::from_secs(n.terminal_threshold_seconds.into());
    // Stopped by the user with Ctrl+C: SIGINT, STATUS_CONTROL_C_EXIT.
    if n.terminal_completion == "off" || n.terminal_completion != "all" && !long || matches!(code, 130 | -1073741510) {
        return None;
    }
    let time = facts::duration(took.as_millis() as f64);
    Some(match code {
        0 => ("Command finished".into(), format!("{tab}: done after {time}"), 0),
        c => (format!("Command failed with exit code {c}"), format!("{tab}: ended after {time}"), 2),
    })
}
