//! Colour themes contributed by plugins (`[[contributes.themes]]`): a UI theme file
//! (`{"id", "name", "kind", "tokens": {"--bg-app": "#…"}}`, JSON with comments) and an
//! optional editor scheme with `--syn-*` tokens, mapped onto Osiris' [`Theme`].

use crate::theme::Theme;
use std::collections::HashMap;
use std::path::Path;

const MAX_THEME_FILE: u64 = 1 << 20;

/// A theme file read from a package.
#[derive(Clone, Debug)]
pub struct ThemeFile {
    pub id: String,
    pub name: String,
    pub dark: bool,
    pub tokens: HashMap<String, String>,
}

/// JSON with `//` and `/* */` comments (outside strings) and trailing commas.
fn strip_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let b: Vec<char> = src.chars().collect();
    let (mut i, mut in_str) = (0, false);
    while i < b.len() {
        let c = b[i];
        if in_str {
            out.push(c);
            if c == '\\' && i + 1 < b.len() {
                out.push(b[i + 1]);
                i += 1;
            } else if c == '"' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
            out.push(c);
        } else if c == '/' && b.get(i + 1) == Some(&'/') {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
            continue;
        } else if c == '/' && b.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                i += 1;
            }
            i += 2;
            continue;
        } else {
            out.push(c);
        }
        i += 1;
    }
    // Trailing commas before } or ].
    let mut cleaned = String::with_capacity(out.len());
    let chars: Vec<char> = out.chars().collect();
    let mut in_str = false;
    for (k, &c) in chars.iter().enumerate() {
        if c == '"' && (k == 0 || chars[k - 1] != '\\') {
            in_str = !in_str;
        }
        if !in_str
            && c == ','
            && chars[k + 1..].iter().find(|c| !c.is_whitespace()).is_some_and(|n| matches!(n, '}' | ']'))
        {
            continue;
        }
        cleaned.push(c);
    }
    cleaned
}

pub fn parse_theme(src: &str) -> Result<ThemeFile, String> {
    let v: serde_json::Value = serde_json::from_str(&strip_comments(src)).map_err(|e| e.to_string())?;
    let tokens = v
        .get("tokens")
        .and_then(|t| t.as_object())
        .map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned()))).collect())
        .unwrap_or_default();
    let name = v.get("name").and_then(|n| n.as_str()).unwrap_or("Theme").to_owned();
    Ok(ThemeFile {
        id: v
            .get("id")
            .and_then(|n| n.as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| name.to_lowercase().replace(' ', "-")),
        dark: v.get("kind").and_then(|k| k.as_str()) != Some("light"),
        name,
        tokens,
    })
}

pub fn read_theme_file(dir: &Path, rel: &str) -> Result<ThemeFile, String> {
    ide_extension::check_relative(Path::new(rel), "theme")?;
    let p = dir.join(rel);
    if std::fs::metadata(&p).map_err(|e| e.to_string())?.len() > MAX_THEME_FILE {
        return Err(format!("{rel}: too large"));
    }
    parse_theme(&std::fs::read_to_string(&p).map_err(|e| format!("{rel}: {e}"))?)
}

/// `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb()/rgba()` and `var(--x)` (within `tokens`) → 0xRRGGBBAA.
fn color(tokens: &HashMap<String, String>, value: &str, depth: usize) -> Option<u32> {
    let v = value.trim();
    if let Some(name) = v.strip_prefix("var(").and_then(|r| r.strip_suffix(')')) {
        let name = name.split(',').next()?.trim();
        return (depth < 8).then(|| color(tokens, tokens.get(name)?, depth + 1)).flatten();
    }
    if let Some(hex) = v.strip_prefix('#') {
        let d = |s: &str| u32::from_str_radix(s, 16).ok();
        return match hex.len() {
            3 => {
                let n = d(hex)?;
                let (r, g, b) = ((n >> 8) & 0xf, (n >> 4) & 0xf, n & 0xf);
                Some((r * 17) << 24 | (g * 17) << 16 | (b * 17) << 8 | 0xff)
            }
            6 => Some(d(hex)? << 8 | 0xff),
            8 => d(hex),
            _ => None,
        };
    }
    let inner = v.strip_prefix("rgba(").or_else(|| v.strip_prefix("rgb("))?.strip_suffix(')')?;
    let parts: Vec<&str> = inner.split([',', ' ', '/']).filter(|s| !s.is_empty()).collect();
    if parts.len() < 3 {
        return None;
    }
    let ch = |s: &str| s.parse::<f32>().ok().map(|f| f.clamp(0.0, 255.0) as u32);
    let a = parts
        .get(3)
        .and_then(|s| {
            if let Some(p) = s.strip_suffix('%') {
                p.parse::<f32>().ok().map(|f| f / 100.0)
            } else {
                s.parse::<f32>().ok()
            }
        })
        .unwrap_or(1.0);
    Some(ch(parts[0])? << 24 | ch(parts[1])? << 16 | ch(parts[2])? << 8 | (a.clamp(0.0, 1.0) * 255.0).round() as u32)
}

/// The Osiris theme for a plugin's UI theme and editor scheme.
pub fn to_theme(ui: &ThemeFile, scheme: Option<&ThemeFile>) -> Theme {
    let mut tokens = ui.tokens.clone();
    if let Some(s) = scheme {
        tokens.extend(s.tokens.clone());
    }
    let mut t = if ui.dark { Theme::DARK } else { Theme::LIGHT };
    let get = |names: &[&str]| names.iter().find_map(|n| color(&tokens, tokens.get(*n)?, 0));
    macro_rules! set {
        ($field:expr, $($n:literal),+) => {
            if let Some(c) = get(&[$($n),+]) {
                $field = c;
            }
        };
    }
    set!(t.input_bg, "--bg-field", "--bg-input");
    set!(t.button_bg, "--bg-button", "--bg-control");
    set!(t.frame, "--bg-frame", "--bg-popup");
    set!(t.island, "--bg-island", "--bg-app");
    set!(t.elev, "--bg-elev");
    set!(t.popup, "--bg-popup");
    set!(t.border, "--border");
    set!(t.border_popup, "--border-popup");
    set!(t.fg, "--fg");
    set!(t.fg_strong, "--fg-strong");
    set!(t.fg_secondary, "--fg-secondary");
    set!(t.fg_muted, "--fg-muted");
    set!(t.fg_faint, "--fg-faint");
    set!(t.accent, "--accent");
    set!(t.tree_selected, "--bg-tree-selected", "--bg-selected");
    set!(t.tree_selected_inactive, "--bg-tree-selected-inactive");
    set!(t.tree_hover, "--bg-tree-hover", "--bg-hover");
    set!(t.toolbar_hover, "--bg-toolbar-hover", "--bg-hover");
    set!(t.toolbar_pressed, "--bg-toolbar-pressed");
    set!(t.stripe_selected, "--bg-stripe-selected");
    set!(t.tab_selected, "--bg-tab-selected");
    set!(t.tab_selected_inactive, "--bg-tab-selected-inactive");
    set!(t.tab_hover, "--bg-tab-hover");
    set!(t.scrollbar_thumb, "--scrollbar-thumb");
    set!(t.scrollbar_thumb_hover, "--scrollbar-thumb-hover");
    set!(t.fg_editor, "--fg-editor");
    set!(t.caret, "--caret");
    set!(t.line_number, "--fg-line-number", "--fg-gutter");
    set!(t.line_number_current, "--fg-line-number-current");
    set!(t.current_line, "--bg-current-line");
    set!(t.selection, "--bg-editor-selection");
    set!(t.selection_inactive, "--bg-editor-selection-inactive");
    set!(t.search_result, "--bg-text-search-result");
    set!(t.matched_brace, "--bg-matched-brace");
    set!(t.indent_guide, "--border-indent-guide");
    set!(t.danger, "--danger");
    set!(t.warning, "--warning");
    set!(t.success, "--success");
    set!(t.link, "--link");
    set!(t.vcs_modified, "--vcs-modified");
    set!(t.tooltip, "--bg-tooltip");
    // Syntax, in `SyntaxHighlightKind` order.
    let syn: [&[&str]; ide_language::SyntaxHighlightKind::ALL.len()] = [
        &["--syn-keyword"],
        &["--syn-string"],
        &["--syn-escape", "--syn-string"],
        &["--syn-escape"],
        &["--syn-regexp"],
        &["--syn-constant"],
        &["--syn-number"],
        &["--syn-constant"],
        &["--syn-comment"],
        &["--syn-doc-comment", "--syn-comment"],
        &["--syn-function"],
        &["--syn-function-call"],
        &["--syn-builtin"],
        &["--syn-type"],
        &["--syn-namespace", "--fg-editor"],
        &["--syn-variable", "--fg-editor"],
        &["--syn-self"],
        &["--syn-property"],
        &["--syn-decorator", "--syn-annotation"],
        &["--syn-annotation", "--syn-decorator"],
        &["--syn-variable", "--fg-editor"],
        &["--syn-tag"],
        &["--syn-punct", "--fg-editor"],
        &["--syn-punct", "--fg-editor"],
        &["--syn-param", "--syn-variable"],
        &["--syn-shell-command", "--syn-function"],
        &["--syn-doc-comment-tag", "--syn-doc-comment"],
        &["--syn-doc-comment-tag-value", "--syn-doc-comment"],
        &["--syn-doc-markup", "--syn-doc-comment"],
        &["--syn-docstring", "--syn-string"],
        &["--syn-keyword-arg", "--syn-param"],
        &["--syn-predefined", "--syn-builtin"],
        &["--syn-python-fstring", "--syn-string"],
        &["--syn-link", "--syn-function"],
        &["--syn-markup-heading", "--syn-keyword"],
        &["--syn-invalid"],
        &["--fg-unused"],
    ];
    for (i, names) in syn.iter().enumerate() {
        if let Some(c) = get(names) {
            t.syn[i] = c;
        }
    }
    t
}

/// The theme `theme_id` of the installed plugin in `dir` (its `[[contributes.themes]]`).
pub fn load(dir: &Path, manifest: &ide_extension::Manifest, theme_id: &str) -> Result<Theme, String> {
    for d in manifest.declarations("themes") {
        let Some(path) = d.get("path").and_then(|p| p.as_str()) else { continue };
        let ui = read_theme_file(dir, path)?;
        if ui.id != theme_id {
            continue;
        }
        let scheme = d.get("editor-scheme").and_then(|p| p.as_str()).map(|p| read_theme_file(dir, p)).transpose()?;
        return Ok(to_theme(&ui, scheme.as_ref()));
    }
    Err(format!("{} has no theme {theme_id:?}", manifest.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_map_onto_osiris_colours() {
        let ui = parse_theme(
            "// Night: UI\n{\n  \"id\": \"night\", \"name\": \"Night\", \"kind\": \"dark\",\n  \"tokens\": {\n    \"--bg-app\": \"#011627\", // app\n    \
             \"--bg-island\": \"var(--bg-app)\",\n    \"--accent\": \"#7e57c2\",\n    \"--fg\": \"rgba(214, 222, 235, 0.5)\",\n    \"--danger\": \"#f00\",\n  }\n}",
        )
        .unwrap();
        assert_eq!((ui.id.as_str(), ui.name.as_str(), ui.dark), ("night", "Night", true));
        let scheme =
            parse_theme("{\"name\":\"N\",\"tokens\":{\"--syn-keyword\":\"#c792ea\",\"--fg-editor\":\"#d6deeb\"}}")
                .unwrap();
        let t = to_theme(&ui, Some(&scheme));
        assert_eq!(t.island, 0x011627ff);
        assert_eq!(t.accent, 0x7e57c2ff);
        assert_eq!(t.fg, 0xd6deeb80);
        assert_eq!(t.danger, 0xff0000ff);
        assert_eq!(t.syn[0], 0xc792eaff);
        assert_eq!(t.syn[15], 0xd6deebff, "variables fall back to the editor foreground");
        assert_eq!(t.frame, Theme::DARK.frame, "what the theme does not set stays");
        let light = parse_theme("{\"name\":\"L\",\"kind\":\"light\",\"tokens\":{}}").unwrap();
        assert!(!to_theme(&light, None).dark);
    }
}
