use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use ide_core::settings::Settings;
use windows::Win32::Foundation::HWND;

use super::App;

pub(super) struct Workbench {
    pub state: RefCell<App>,
    options: RefCell<Rc<Settings>>,
}

thread_local! {
    static WINDOWS: RefCell<HashMap<HWND, Rc<Workbench>>> = RefCell::new(HashMap::new());
    static CURRENT: Cell<HWND> = Cell::new(HWND::default());
}

pub(super) fn current() -> HWND {
    CURRENT.get()
}

fn workbench(hwnd: HWND) -> Option<Rc<Workbench>> {
    WINDOWS.with(|windows| windows.borrow().get(&hwnd).cloned())
}

pub(super) fn app() -> Option<Rc<Workbench>> {
    workbench(current())
}

pub(super) fn insert(hwnd: HWND, state: App) {
    let app = Workbench {
        state: RefCell::new(state),
        options: RefCell::new(crate::state::options()),
    };
    WINDOWS.with(|windows| windows.borrow_mut().insert(hwnd, Rc::new(app)));
}

pub(super) fn remove(hwnd: HWND) -> bool {
    let (removed, empty) = WINDOWS.with(|windows| {
        let mut windows = windows.borrow_mut();
        (windows.remove(&hwnd), windows.is_empty())
    });
    drop(removed);
    empty
}

pub(super) struct Scope {
    previous: HWND,
    saved: Option<Rc<Settings>>,
}

pub(super) fn enter(hwnd: HWND) -> Scope {
    let previous = CURRENT.replace(hwnd);
    let saved = (previous != hwnd).then(|| {
        let options = workbench(hwnd)
            .map(|app| app.options.borrow().clone())
            .unwrap_or_else(crate::state::options);
        crate::state::swap_options(options)
    });
    Scope { previous, saved }
}

impl Drop for Scope {
    fn drop(&mut self) {
        if let Some(saved) = self.saved.take() {
            let options = crate::state::swap_options(saved);
            if let Some(app) = app() {
                app.options.replace(options);
            }
        }
        CURRENT.set(self.previous);
    }
}

pub(super) fn single_window() -> bool {
    WINDOWS.with(|windows| windows.borrow().len() == 1)
}
