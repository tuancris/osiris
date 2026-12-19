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
        _ => {
            return key
                .replace("Ctrl+Alt+Shift+", "⌥⇧⌘")
                .replace("Ctrl+Shift+", "⇧⌘")
                .replace("Ctrl+Alt+", "⌥⌘")
                .replace("Alt+Shift+", "⌥⇧")
                .replace("Ctrl+", "⌘")
                .replace("Alt+", "⌥")
                .replace("Shift+", "⇧");
        }
    };
    name.to_owned()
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
