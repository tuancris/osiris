//! Files that Settings › Editor › File Types leaves out of the Project view and the file index.

use ide_core::ignored::IgnoredNames;
use regex::Regex;
use std::path::Path;
use std::sync::{Arc, LazyLock, RwLock};

#[derive(Default)]
struct Rules {
    source: (Vec<String>, Vec<String>),
    names: IgnoredNames,
    globs: Vec<Regex>,
    changed: bool,
}

static RULES: LazyLock<RwLock<Arc<Rules>>> = LazyLock::new(Default::default);

/// Takes over "Ignore files and folders" and "Exclude patterns".
pub fn set(names: &[String], exclude: &[String]) {
    let source = (names.to_vec(), exclude.to_vec());
    let old = RULES.read().unwrap().clone();
    if old.source == source { return; }
    let globs = exclude.iter().filter_map(|g| {
        let g = g.trim().trim_start_matches("./").trim_matches('/').trim_start_matches("**/");
        let re = glob(g).filter(|_| !g.is_empty())?;
        // A pattern counts from any folder.
        regex::RegexBuilder::new(&format!("(?:^|/){}", re.as_str().trim_start_matches('^'))).case_insensitive(cfg!(windows)).build().ok()
    }).collect();
    let first = old.source.0.is_empty() && old.source.1.is_empty();
    *RULES.write().unwrap() = Arc::new(Rules { names: IgnoredNames::new(names), globs, source, changed: !first });
}

/// Whether the rules changed since the last call: the tree has to be read again.
pub fn changed() -> bool {
    let old = RULES.read().unwrap().clone();
    if !old.changed { return false; }
    *RULES.write().unwrap() = Arc::new(Rules { source: old.source.clone(), names: old.names.clone(), globs: old.globs.clone(), changed: false });
    true
}

pub fn is(path: &Path) -> bool {
    let r = RULES.read().unwrap().clone();
    if path.file_name().is_some_and(|n| r.names.is_ignored_name(&n.to_string_lossy())) { return true; }
    if r.globs.is_empty() { return false; }
    let p = path.to_string_lossy().replace('\\', "/");
    r.globs.iter().any(|g| g.is_match(&p))
}

/// `*` and `?` within one name, `**` over folders.
pub fn glob(g: &str) -> Option<Regex> {
    let mut re = String::from("^");
    let c: Vec<char> = g.chars().collect();
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '*' if c.get(i + 1) == Some(&'*') => {
                re.push_str(".*");
                i += 1 + usize::from(c.get(i + 2) == Some(&'/'));
            }
            '*' => re.push_str("[^/]*"),
            '?' => re.push_str("[^/]"),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
        i += 1;
    }
    re.push('$');
    regex::RegexBuilder::new(&re).case_insensitive(cfg!(windows)).build().ok()
}
