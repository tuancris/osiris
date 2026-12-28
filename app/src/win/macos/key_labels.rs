//! Display workbench bindings without changing their persisted identifiers.
pub fn label(key: &str) -> String {
    let name = match key {
        "Ctrl+Shift+N" => "⇧⌘O",
        "Ctrl+Shift+O" => "⌃⇧O",
        "Ctrl+Q" => "⌃Q",
        "Ctrl+W" => "⌥↑",
        "Ctrl+Shift+W" => "⌥↓",
        "Ctrl+F4" => "⌘W",
        "Ctrl+Y" => "⌘⌫",
        "Ctrl+G" => "⌘L",
        "Ctrl+Tab, Alt+Left / Right" => "⌃Tab, ⇧⌘[ / ⇧⌘]",
        "Ctrl+Tab" => "⌃Tab",
        "Ctrl+Shift+Tab" => "⌃⇧Tab",
        "Ctrl+Alt+Left" => "⌘[",
        "Ctrl+Alt+Right" => "⌘]",
        "Ctrl+Alt+S" => "⌘,",
        "Ctrl+Alt+Shift+S" => "⌘;",
        "Ctrl+F9" => "⌃⌘B",
        "Ctrl+Shift+F10" => "⌃⇧R",
        "Ctrl+Shift+F9" => "⌃⇧D",
        "Shift+F10" => "⌃R",
        "Shift+F9" => "⌃D",
        "F3" => "⌘G",
        "Shift+F3" => "⇧⌘G",
        "Alt+Insert" => "⌘N",
        "Double Ctrl" => "Double Control",
        _ if key.len() == 5 && key.starts_with("Alt+") && key.as_bytes()[4].is_ascii_digit() => {
            return format!("⌘{}", &key[4..]);
        }
        // Taken by macOS (Hide, Minimize, Spotlight, window cycling) or by a tool window: the
        // workbench gets these with Control.
        "Ctrl+H" => "⌃H",
        "Ctrl+Alt+H" => "⌃⌥H",
        "Ctrl+M" => "⌃M",
        "Ctrl+Space" => "⌃Space",
        "Ctrl+Shift+Space" => "⌃⇧Space",
        "Ctrl+Alt+Space" => "⌃⌥Space",
        "Ctrl+0" => "⌃0",
        "Ctrl+Backspace" => "⌥⌫",
        "Ctrl+Shift+Backspace" => "⇧⌘⌫",
        "Ctrl+Delete" => "⌥⌦",
        "Ctrl+Left" => "⌥←",
        "Ctrl+Right" => "⌥→",
        "Alt+Delete" => "⌘⌦",
        "Ctrl+Alt+Shift+Insert" => "⇧⌘N",
        _ => {
            let mut s = key
                .replace("Ctrl+Alt+Shift+", "⌥⇧⌘")
                .replace("Ctrl+Shift+", "⇧⌘")
                .replace("Ctrl+Alt+", "⌥⌘")
                .replace("Alt+Shift+", "⌥⇧")
                .replace("Ctrl+", "⌘")
                .replace("Alt+", "⌥")
                .replace("Shift+", "⇧");
            for (name, sign) in KEYS {
                if let Some(mods) = s.strip_suffix(name).filter(|m| m.ends_with(['⌘', '⌥', '⇧'])) {
                    s = format!("{mods}{sign}");
                    break;
                }
            }
            return s;
        }
    };
    name.to_owned()
}

/// The bindings of keymap preset `i`. The macOS presets name the physical keys (`Meta` is ⌘ and
/// `Ctrl` is ⌃); the others are Windows keymaps, typed with ⌘ for Ctrl.
pub fn bound(i: usize, keys: &[String]) -> String {
    let mac = i == 0 || crate::win::keymap::bindings(i).values().flatten().any(|s| s.contains("Meta+"));
    keys.iter().map(|k| if mac { physical(k) } else { label(k) }).collect::<Vec<_>>().join(", ")
}

/// The shortcut being pressed, as `bound` writes it in preset `i`; `key` is its Windows form.
pub fn pressed(i: usize, key: String) -> String {
    let Some((vk, cmd, ctrl, shift, alt)) = windows::mac::physical_key() else { return label(&key) };
    let name = match vk {
        112..=123 => format!("F{}", vk - 111),
        48..=57 | 65..=90 => (vk as u8 as char).to_string(),
        _ => return bound(i, &[key]),
    };
    let held = [(ctrl, "Ctrl+"), (alt, "Alt+"), (shift, "Shift+"), (cmd, "Meta+")];
    physical(&(held.iter().filter(|h| h.0).map(|h| h.1).collect::<String>() + &name))
}

fn physical(key: &str) -> String {
    if let Some((first, second)) = key.split_once(' ') {
        return format!("{} {}", physical(first), physical(second));
    }
    let mut name = key;
    let mut held = [false; 4];
    'next: loop {
        for (i, m) in ["Ctrl+", "Alt+", "Shift+", "Meta+"].iter().enumerate() {
            if let Some(rest) = name.strip_prefix(m).filter(|r| !r.is_empty()) {
                name = rest;
                held[i] = true;
                continue 'next;
            }
        }
        break;
    }
    let mut s: String = held.iter().zip("⌃⌥⇧⌘".chars()).filter(|h| *h.0).map(|h| h.1).collect();
    let sign = KEYS.iter().find(|k| k.0 == name && !s.is_empty()).map_or(name, |k| k.1);
    s.push_str(match sign {
        "Button1" => "Click",
        "Button2" => "Middle Click",
        "Button4" => "Mouse Back",
        "Button5" => "Mouse Forward",
        other => other,
    });
    s
}

const KEYS: [(&str, &str); 9] = [
    ("Enter", "↩"),
    ("Backspace", "⌫"),
    ("Delete", "⌦"),
    ("Up", "↑"),
    ("Down", "↓"),
    ("Left", "←"),
    ("Right", "→"),
    ("Plus", "+"),
    ("Minus", "-"),
];

/// `text` with every shortcut it mentions written the macOS way.
pub fn prose(text: &str) -> std::borrow::Cow<'_, str> {
    static KEY: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    if !text.contains("Ctrl+") && !text.contains("Alt+") && !text.contains("Shift+") {
        return text.into();
    }
    KEY.get_or_init(|| regex::Regex::new(r"(?:\b(?:Ctrl|Alt|Shift)\+)+(?:[A-Za-z]+[0-9]*|[0-9]|[^\s\w])").expect("shortcut pattern"))
        .replace_all(text, |c: &regex::Captures| label(&c[0]))
}

#[test]
fn displayed_bindings() {
    for (key, expected) in [
        ("Ctrl+Shift+N", "⇧⌘O"),
        ("Ctrl+Shift+O", "⌃⇧O"),
        ("Shift+F10", "⌃R"),
        ("Ctrl+F9", "⌃⌘B"),
        ("Alt+0", "⌘0"),
        ("Alt+F12", "⌥F12"),
        ("Ctrl+Shift+Z", "⇧⌘Z"),
        ("Ctrl+B, Ctrl+Click, F12", "⌘B, ⌘Click, F12"),
    ] {
        assert_eq!(label(key), expected);
    }
}

#[test]
fn shortcuts_in_text() {
    for (text, expected) in [
        ("Press Ctrl+H for the type hierarchy or Ctrl+Alt+H for the call hierarchy", "Press ⌃H for the type hierarchy or ⌃⌥H for the call hierarchy"),
        ("Use Find in Files (Ctrl+Shift+F) and", "Use Find in Files (⇧⌘F) and"),
        ("Change with Alt+Shift+= or Alt+Shift+-. Set to 100% with Alt+Shift+0", "Change with ⌥⇧= or ⌥⇧-. Set to 100% with ⌥⇧0"),
        ("Ctrl+Space opens them, Ctrl+Q shows documentation.", "⌃Space opens them, ⌃Q shows documentation."),
        ("Expand All  Ctrl+NumPad +", "Expand All  ⌘NumPad +"),
        ("press Ctrl+Enter", "press ⌘↩"),
        ("Alt+F7", "⌥F7"),
        ("Nothing to do", "Nothing to do"),
    ] {
        assert_eq!(prose(text), expected);
    }
    assert_eq!(label("Ctrl+Alt+Down"), "⌥⌘↓");
    assert_eq!(label("Ctrl+Plus"), "⌘+");
}

#[test]
fn preset_bindings() {
    let keys = |k: &[&str]| k.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(bound(0, &keys(&["Meta+Shift+O"])), "⇧⌘O");
    assert_eq!(bound(0, &keys(&["Ctrl+R", "F3", "Meta+Alt+Left"])), "⌃R, F3, ⌥⌘←");
    assert_eq!(bound(0, &keys(&["Meta+K Meta+["])), "⌘K ⌘[");
    assert_eq!(bound(2, &keys(&["Ctrl+Shift+F"])), "⇧⌘F");
    for i in 0..crate::win::keymap::data::PRESETS.len() {
        for v in crate::win::keymap::bindings(i).values() {
            assert!(!bound(i, v).contains("Meta"), "{v:?}");
        }
    }
}
