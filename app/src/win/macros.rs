use super::{
    app::{App, Focus},
    dialogs::{ConfirmDialog, InputDialog},
    input::Mods,
    menu::{Action, MenuItem},
};
use crate::state;
use std::collections::BTreeMap;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
enum Event {
    Text(char),
    Key(u16, bool, bool, bool),
}
#[derive(Default)]
pub struct Recording {
    events: Vec<Event>,
    active: bool,
}
impl Recording {
    fn push(&mut self, e: Event) {
        if self.active && self.events.len() < 4096 {
            self.events.push(e)
        }
    }
    pub fn text(&mut self, ch: char) {
        self.push(Event::Text(ch))
    }
    pub fn key(&mut self, k: VIRTUAL_KEY, m: &Mods) {
        if matches!(
            k,
            VK_HOME
                | VK_END
                | VK_LEFT
                | VK_RIGHT
                | VK_UP
                | VK_DOWN
                | VK_DELETE
                | VK_BACK
                | VK_RETURN
                | VK_TAB
                | VK_PRIOR
                | VK_NEXT
        ) || m.ctrl && matches!(k, VK_A | VK_D | VK_V | VK_X | VK_C)
        {
            self.push(Event::Key(k.0, m.ctrl, m.shift, m.alt))
        }
    }
}
type Library = BTreeMap<String, Vec<Event>>;
fn library() -> Library {
    state::get("editor.macros").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}
fn save(lib: Library) {
    if let Ok(s) = serde_json::to_string(&lib) {
        state::set("editor.macros", &s)
    }
}
pub fn run(a: &mut App, c: &str, name: Option<String>) {
    match c {
        "macro.startRecording" => {
            if a.macros.active {
                return;
            }
            a.macros = Recording { active: true, ..Default::default() };
            a.focus = Focus::Editor;
            a.flash("Recording editor macro (up to 4096 events)")
        }
        "macro.stopRecording" => {
            if !a.macros.active {
                return;
            }
            a.macros.active = false;
            if a.macros.events.is_empty() {
                a.flash("No editor events recorded");
                return;
            }
            a.open_dialog(Box::new(
                InputDialog::new("Save Macro", "Name (leave blank for last macro only):", "", |a, name| {
                    let name = name.trim();
                    if name.is_empty() {
                        return;
                    }
                    let mut lib = library();
                    if lib.contains_key(name) {
                        a.flash("Name already used; macro available as last recording");
                        return;
                    }
                    lib.insert(name.to_owned(), a.macros.events.clone());
                    save(lib)
                })
                .optional(),
            ))
        }
        "macro.edit" | "macro.playSaved" if name.is_none() => {
            let items = library()
                .keys()
                .map(|n| {
                    MenuItem::new(
                        if c == "macro.edit" { format!("Delete {n}…") } else { n.clone() },
                        Action::Macro(c == "macro.edit", n.clone()),
                    )
                })
                .collect::<Vec<_>>();
            if items.is_empty() { a.flash("No saved macros") } else { a.open_menu(items, a.mouse.0, a.mouse.1) }
        }
        "macro.edit" => {
            let name = name.unwrap();
            a.open_dialog(Box::new(ConfirmDialog::new(
                "Edit Macros",
                &format!("Delete macro {name}?"),
                "Delete",
                move |_| {
                    let mut lib = library();
                    lib.remove(&name);
                    save(lib)
                },
            )))
        }
        _ => {
            if a.macros.active || a.doc().is_none() {
                a.flash("Stop recording and open an editor first");
                return;
            }
            let events =
                if let Some(n) = name { library().remove(&n).unwrap_or_default() } else { a.macros.events.clone() };
            if events.is_empty() {
                a.flash("No recorded macro");
                return;
            }
            a.focus = Focus::Editor;
            for e in events.into_iter().take(4096) {
                match e {
                    Event::Text(ch) => {
                        if let Some(d) = a.doc_mut() {
                            d.doc.type_char_all(ch)
                        }
                    }
                    Event::Key(k, ctrl, shift, alt) => {
                        a.key_editor(VIRTUAL_KEY(k), &Mods { ctrl, shift, alt });
                    }
                }
            }
            a.rehighlight();
            a.ensure_caret_visible()
        }
    }
}
