//! Clickable `file:line` references in console output: Python tracebacks
//! (`File "x.py", line 12`) and compiler/test style `path:12[:3]`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A link: byte range in the console line, target file and 0-based line.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub start: usize,
    pub end: usize,
    pub path: PathBuf,
    pub line: usize,
}

/// Finds the first file reference in `text` that resolves to an existing file
/// (absolute, or relative to `root`).
pub fn find(text: &str, root: Option<&Path>) -> Option<Link> {
    if text.len() > 4096 {
        return None;
    }
    if let Some(l) = python(text, root) {
        return Some(l);
    }
    colon(text, root)
}

/// Every file reference in `text`, resolved against the first of `roots` that has the file:
/// Python's `File "x", line 3`, `x.ts:3:5` and `x.cs(3,5)`.
pub fn find_all(text: &str, roots: &[&Path]) -> Vec<Link> {
    use std::sync::LazyLock;
    static RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#"File "([^"]+)", line (\d+)|((?:[A-Za-z]:|~|\.{1,2})?[\\/]?[\p{L}\p{M}\w@+.\-]+(?:[\\/][\p{L}\p{M}\w@+.\-]+)*\.[A-Za-z]\w{0,9})(?::(\d+)(?::\d+)?|\((\d+)(?:[,:]\d+)?\))"#).unwrap()
    });
    if text.len() > 16_384 {
        return Vec::new();
    }
    RE.captures_iter(text)
        .filter_map(|c| {
            let whole = c.get(0)?;
            let name = c.get(1).or_else(|| c.get(3))?;
            // Not the tail of a URL or of a longer word.
            if c.get(3).is_some() && text[..name.start()].ends_with(|c: char| c.is_alphanumeric() || matches!(c, '/' | '\\' | ':' | '~')) {
                return None;
            }
            let line: usize = c.get(2).or_else(|| c.get(4)).or_else(|| c.get(5))?.as_str().parse().ok()?;
            let raw = name.as_str();
            let path = if roots.is_empty() { resolve(raw, None) } else { roots.iter().find_map(|r| resolve(raw, Some(r))) }?;
            let end = if c.get(1).is_some() { name.end() } else { whole.end() };
            Some(Link { start: name.start(), end, path, line: line.saturating_sub(1) })
        })
        .collect()
}

fn python(text: &str, root: Option<&Path>) -> Option<Link> {
    let i = text.find("File \"")?;
    let s = i + 6;
    let e = s + text[s..].find('"')?;
    let rest = &text[e + 1..];
    let rest = rest.trim_start().strip_prefix(',')?.trim_start().strip_prefix("line ")?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    let line: usize = digits.parse().ok()?;
    let path = resolve(&text[s..e], root)?;
    Some(Link { start: s, end: e, path, line: line.saturating_sub(1) })
}

fn colon(text: &str, root: Option<&Path>) -> Option<Link> {
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b':' && i + 1 < b.len() && b[i + 1].is_ascii_digit() {
            // Token before the colon: back to whitespace or an opening delimiter.
            let mut s = i;
            while s > 0 && !matches!(b[s - 1], b' ' | b'\t' | b'(' | b'[' | b'"' | b'\'' | b'<' | b'=') {
                s -= 1;
            }
            // Keep a Windows drive letter ("C:\x.py:3").
            let token = &text[s..i];
            let mut e = i + 1;
            while e < b.len() && b[e].is_ascii_digit() {
                e += 1;
            }
            if token.contains('.') && !token.contains("://") && !token.is_empty() {
                if let (Ok(line), Some(path)) = (text[i + 1..e].parse::<usize>(), resolve(token, root)) {
                    return Some(Link { start: s, end: e, path, line: line.saturating_sub(1) });
                }
            }
            i = e;
            continue;
        }
        i += 1;
    }
    None
}

thread_local! {
    static EXISTS: RefCell<HashMap<PathBuf, bool>> = RefCell::new(HashMap::new());
}

/// Resolves and checks the file exists, caching answers (console repaints often).
fn resolve(raw: &str, root: Option<&Path>) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > 1024 || raw.starts_with('<') {
        return None;
    }
    let p = Path::new(raw);
    let full = if p.is_absolute() { p.to_path_buf() } else { root?.join(p) };
    let ok = EXISTS.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(&v) = c.get(&full) {
            return v;
        }
        if c.len() > 1024 {
            c.clear();
        }
        let v = full.is_file();
        c.insert(full.clone(), v);
        v
    });
    ok.then_some(full)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_traceback_and_colon_refs() {
        let dir = std::env::temp_dir().join(format!("osiris-links-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("addons/sale")).unwrap();
        let f = dir.join("addons/sale/models.py");
        std::fs::write(&f, "x\n").unwrap();
        let abs = f.display().to_string();

        let line = format!("  File \"{abs}\", line 42, in action_confirm");
        let l = find(&line, None).unwrap();
        assert_eq!((l.path.clone(), l.line), (f.clone(), 41));
        assert_eq!(&line[l.start..l.end], abs);

        let l = find("ERROR at addons/sale/models.py:7:3 bad", Some(&dir)).unwrap();
        assert_eq!(l.line, 6);
        assert_eq!(l.path, dir.join("addons/sale/models.py"));

        let line = format!("{abs}:3: warning");
        assert_eq!(find(&line, None).unwrap().line, 2);

        let text = format!("addons/sale/models.py:3:1 then File \"{abs}\", line 9 and .\\addons\\sale\\models.py(5,2) http://h/models.py:3");
        let text = if cfg!(windows) { text } else { text.replace('\\', "/") };
        let all = find_all(&text, &[Path::new("/none"), &dir]);
        assert_eq!(all.iter().map(|l| l.line).collect::<Vec<_>>(), [2, 8, 4], "{text}");

        // Missing files, URLs and timestamps are not links.
        assert!(find("  File \"/nope/x.py\", line 3", None).is_none());
        assert!(find("see http://host:8069/web", Some(&dir)).is_none());
        assert!(find("2026-12-15 10:22:33,123 INFO", Some(&dir)).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
