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
pub fn remap(vk: u16, m: &mut Mods) -> u16 {
    if (!m.ctrl && !m.alt && !(112..=123).contains(&vk)) || m.ctrl && m.alt {
        return vk;
    }
    if let Some((v, c, s, a)) = translate(current(), (vk, m.ctrl, m.shift, m.alt)) {
        *m = Mods { ctrl: c, shift: s, alt: a };
        return v;
    }
    vk
}
#[test]
fn presets() {
    for i in 0..data::PRESETS.len() {
        assert!(!bindings(i).is_empty());
    }
    assert_eq!(translate(4, parse("Ctrl+P").unwrap()), parse("Ctrl+Shift+N"));
    assert_eq!(translate(0, parse("Meta+Shift+O").unwrap()), parse("Ctrl+Shift+N"));
}
