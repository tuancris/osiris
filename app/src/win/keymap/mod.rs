#[allow(dead_code)]
pub mod data;
use super::{
    input::Mods,
    menu::{Action, MenuItem},
};
use std::collections::BTreeMap;
type Map = BTreeMap<&'static str, Vec<String>>;
pub fn current() -> usize {
    let saved = crate::state::get("keyboard.preset");
    data::PRESETS.iter().position(|p| Some(p.0) == saved.as_deref()).unwrap_or(if cfg!(target_os = "macos") {
        0
    } else {
        2
    })
}
pub fn choices() -> Vec<MenuItem> {
    let selected = current();
    data::PRESETS
        .iter()
        .enumerate()
        .map(|(i, p)| MenuItem::new(p.1, Action::Preset(i)).checked(i == selected))
        .collect()
}
fn expand(name: &str) -> Map {
    let mut map = Map::new();
    if let Some(p) = data::PRESETS.iter().find(|p| p.0 == name) {
        for item in p.2 {
            match item {
                data::Item::Bind(id, keys) => {
                    map.insert(*id, keys.iter().map(|s| s.to_string()).collect());
                }
                data::Item::Spread(parent) => map.extend(expand(parent)),
                data::Item::SpreadCtrl(parent) => {
                    for (id, keys) in expand(parent) {
                        map.insert(id, keys.iter().map(|s| s.replace("Meta+", "Ctrl+")).collect());
                    }
                }
            }
        }
    }
    map
}
pub fn bindings(i: usize) -> &'static Map {
    static MAPS: std::sync::OnceLock<Vec<Map>> = std::sync::OnceLock::new();
    &MAPS.get_or_init(|| data::PRESETS.iter().map(|p| expand(p.0)).collect())[i]
}
fn parse(key: &str) -> Option<(u16, bool, bool, bool)> {
    let mut ctrl = false;
    let mut shift = false;
    let mut alt = false;
    let mut vk = None;
    for part in key.split('+') {
        match part {
            "Ctrl" | "Meta" => ctrl = true,
            "Alt" => alt = true,
            "Shift" => shift = true,
            _ => {
                vk = Some(match part {
                    "Enter" => 13,
                    "Space" => 32,
                    "Tab" => 9,
                    "Backspace" => 8,
                    "Delete" => 46,
                    "Insert" => 45,
                    "Escape" => 27,
                    "ArrowUp" | "Up" => 38,
                    "ArrowDown" | "Down" => 40,
                    "ArrowLeft" | "Left" => 37,
                    "ArrowRight" | "Right" => 39,
                    "/" => 191,
                    "," => 188,
                    "." => 190,
                    ";" => 186,
                    "[" => 219,
                    "]" => 221,
                    "-" => 189,
                    "=" => 187,
                    s if s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() => {
                        s.as_bytes()[0].to_ascii_uppercase() as u16
                    }
                    s if s.starts_with('F') => 111 + s[1..].parse::<u16>().ok().filter(|n| (1..=12).contains(n))?,
                    _ => return None,
                })
            }
        }
    }
    Some((vk?, ctrl, shift, alt))
}
fn translate(i: usize, key: (u16, bool, bool, bool)) -> Option<(u16, bool, bool, bool)> {
    if i == 2 {
        return None;
    }
    let map = bindings(i);
    let base = bindings(2);
    for (id, _, group, _, _) in data::ACTIONS {
        if !matches!(
            *group,
            "File"
                | "Edit"
                | "Navigate"
                | "Code"
                | "Run"
                | "Refactor"
                | "View"
                | "Build"
                | "Git"
                | "Window"
                | "Tools"
                | "Help"
        ) {
            continue;
        }
        if map.get(id).is_some_and(|v| v.iter().any(|s| parse(s) == Some(key)))
            && let Some(out) = base.get(id).and_then(|v| v.iter().find_map(|s| parse(s)))
        {
            return Some(out);
        }
    }
    None
}
/// The shortcut of the Windows keymap for a physical macOS one: key, ⌘, ⌃, ⇧, ⌥. `got` is what
/// the window layer made of it. The macOS presets bind ⌘ (`Meta`) and ⌃ (`Ctrl`) to different
/// actions, ⌘R replaces and ⌃R runs, so the two must not be mixed up here.
#[cfg(target_os = "macos")]
fn translate_mac(i: usize, raw: (u16, bool, bool, bool, bool), got: (u16, bool, bool, bool), tree: bool) -> (u16, bool, bool, bool) {
    let (vk, cmd, ctrl, shift, alt) = raw;
    if i == 0 {
        // ⌘⌫ deletes the file in the Project view and the line in the editor.
        if tree && vk == 8 && cmd && !ctrl && !shift && !alt {
            return (46, false, false, false);
        }
        if got != (vk, cmd || ctrl, shift, alt) {
            return got;
        }
    }
    if !cmd && !ctrl && !alt && !(112..=123).contains(&vk) {
        return got;
    }
    // A preset without `Meta` is a Windows one, used with ⌘ for Ctrl.
    let has_meta = bindings(i).values().flatten().any(|s| s.contains("Meta+"));
    let bound = |s: &String| {
        parse(s) == Some((vk, cmd || ctrl, shift, alt)) && if has_meta { s.contains("Meta+") == cmd && s.contains("Ctrl+") == ctrl } else { true }
    };
    let (map, base) = (bindings(i), bindings(2));
    let mut first = None;
    for (id, _, group, _, _) in data::ACTIONS {
        if !map.get(id).is_some_and(|v| v.iter().any(bound)) {
            continue;
        }
        let Some(keys) = base.get(id) else { continue };
        if keys.iter().any(|s| parse(s) == Some(got)) {
            return got;
        }
        if first.is_none() && matches!(*group, "File" | "Edit" | "Find" | "Navigate" | "Bookmarks" | "Code" | "Run" | "Debug" | "Refactor" | "View" | "Build" | "Git" | "Window" | "Tools" | "Help") {
            first = keys.iter().find_map(|s| parse(s));
        }
    }
    first.unwrap_or(got)
}
#[cfg(target_os = "macos")]
pub fn remap(vk: u16, m: &mut Mods, tree: bool) -> u16 {
    // Menu items and replayed shortcuts are Windows shortcuts already.
    let Some(raw) = windows::mac::physical_key() else { return vk };
    let (v, ctrl, shift, alt) = translate_mac(current(), raw, (vk, m.ctrl, m.shift, m.alt), tree);
    *m = Mods { ctrl, shift, alt };
    v
}
#[cfg(windows)]
pub fn remap(vk: u16, m: &mut Mods, _tree: bool) -> u16 {
    if (!m.ctrl && !m.alt && !(112..=123).contains(&vk)) || m.ctrl && m.alt {
        return vk;
    }
    if let Some((v, c, s, a)) = translate(current(), (vk, m.ctrl, m.shift, m.alt)) {
        *m = Mods { ctrl: c, shift: s, alt: a };
        return v;
    }
    vk
}
/// Every macOS shortcut of an action the editor handles reaches that action.
#[cfg(target_os = "macos")]
#[test]
fn mac_shortcuts_reach_their_actions() {
    let press = |s: &str| {
        let (vk, _, shift, alt) = parse(s).unwrap();
        let (cmd, ctrl) = (s.contains("Meta+"), s.contains("Ctrl+"));
        translate_mac(0, (vk, cmd, ctrl, shift, alt), windows::mac::windows_key(vk, cmd, ctrl, shift, alt), false)
    };
    for (mac, windows) in [
        ("Meta+R", "Ctrl+R"), ("Meta+Shift+R", "Ctrl+Shift+R"), ("Ctrl+R", "Shift+F10"), ("Ctrl+D", "Shift+F9"), ("Meta+D", "Ctrl+D"),
        ("Meta+Shift+O", "Ctrl+Shift+N"), ("Meta+Shift+N", "Ctrl+Alt+Shift+Insert"), ("Meta+T", "Ctrl+T"), ("Ctrl+T", "Ctrl+Alt+Shift+T"),
        ("Meta+L", "Ctrl+G"), ("Meta+G", "F3"), ("F3", "F11"), ("Meta+F3", "Shift+F11"), ("Shift+F6", "Shift+F6"), ("Meta+Alt+R", "F9"),
        ("Meta+Shift+Backspace", "Ctrl+Shift+Backspace"), ("Meta+Backspace", "Ctrl+Y"), ("Meta+Shift+]", "Alt+Shift+Right"),
    ] {
        assert_eq!(press(mac), parse(windows).unwrap(), "{mac}");
    }
    assert_eq!(translate_mac(0, (8, true, false, false, false), (89, true, false, false), true), (46, false, false, false));
    // ⌘R refreshes in tool windows and replaces in the editor.
    let elsewhere = ["run.rerun", "find.rerun", "usages.rerun"];
    // Two actions may share a chord in different windows; these are the ones the editor gives to
    // another action, or that move the caret as every Mac text field does.
    let other = ["Meta+Down", "Meta+Shift+[", "Meta+Shift+]", "Alt+Down", "Ctrl+Meta+Left", "Ctrl+Meta+Right"];
    let base = bindings(2);
    let mut wrong = Vec::new();
    for (id, _, group, _, _) in data::ACTIONS {
        if !matches!(*group, "File" | "Edit" | "Find" | "Navigate" | "Bookmarks" | "Code" | "Run" | "Refactor" | "View" | "Build" | "Git" | "Window") {
            continue;
        }
        if elsewhere.contains(id) {
            continue;
        }
        let want: Vec<_> = base.get(id).into_iter().flatten().filter_map(|s| parse(s)).collect();
        for s in bindings(0).get(id).into_iter().flatten().filter(|s| parse(s).is_some() && !other.contains(&s.as_str())) {
            if !want.is_empty() && !want.contains(&press(s)) {
                wrong.push(format!("{id} {s} -> {:?}", press(s)));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
#[test]
fn presets() {
    for i in 0..data::PRESETS.len() {
        assert!(!bindings(i).is_empty());
    }
    assert_eq!(translate(4, parse("Ctrl+P").unwrap()), parse("Ctrl+Shift+N"));
    assert_eq!(translate(0, parse("Meta+Shift+O").unwrap()), parse("Ctrl+Shift+N"));
}
