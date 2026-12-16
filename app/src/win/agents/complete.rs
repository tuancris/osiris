//! `@` file mentions and `/` commands in the agent composer.
//!
//! Matching is allocation-free per candidate (ASCII case folding on bytes), so a
//! keystroke over a 100k-file project index stays well under a frame.

use std::path::{Path, PathBuf};

/// The token the caret is in, when it starts a completion: its trigger and byte start.
pub fn token_at(text: &str, caret: usize) -> Option<(char, usize)> {
    let caret = caret.min(text.len());
    if !text.is_char_boundary(caret) {
        return None;
    }
    let before = &text[..caret];
    let start = before.rfind(char::is_whitespace).map(|i| i + before[i..].chars().next().map_or(1, char::len_utf8)).unwrap_or(0);
    let trig = before[start..].chars().next()?;
    match trig {
        '@' => Some(('@', start)),
        // Commands only at the start of the message (or of a line).
        '/' if start == 0 || text[..start].ends_with('\n') => Some(('/', start)),
        _ => None,
    }
}

fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    if n.is_empty() {
        return Some(0);
    }
    if n.len() > h.len() {
        return None;
    }
    (0..=h.len() - n.len()).find(|&i| h[i..i + n.len()].iter().zip(n).all(|(a, b)| a.eq_ignore_ascii_case(b)))
}

/// Project-relative path with `/` separators.
pub fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

/// The best `limit` files for `query`: file-name prefix, then file-name substring,
/// then path substring; shorter paths first within a rank.
pub fn match_files(files: &[PathBuf], root: &Path, query: &str, limit: usize) -> Vec<(String, PathBuf)> {
    let q = query.replace('\\', "/");
    let mut hits: Vec<(u8, usize, String, &PathBuf)> = Vec::new();
    for p in files {
        let r = rel(root, p);
        let name_at = r.rfind('/').map(|i| i + 1).unwrap_or(0);
        let rank = match find_ci(&r[name_at..], &q) {
            Some(0) => 0,
            Some(_) => 1,
            None if find_ci(&r, &q).is_some() => 2,
            None => continue,
        };
        hits.push((rank, r.len(), r, p));
    }
    hits.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then_with(|| a.2.cmp(&b.2)));
    hits.truncate(limit);
    hits.into_iter().map(|(_, _, r, p)| (r, p.clone())).collect()
}

/// Commands whose name starts with (then contains) `query`.
pub fn match_commands<'a>(cmds: &'a [ide_agent::AgentCommand], query: &str) -> Vec<&'a ide_agent::AgentCommand> {
    let mut v: Vec<(u8, &ide_agent::AgentCommand)> = cmds
        .iter()
        .filter_map(|c| match find_ci(&c.name, query) {
            Some(0) => Some((0, c)),
            Some(_) => Some((1, c)),
            None => None,
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
    v.dedup_by(|a, b| a.1.name == b.1.name);
    v.into_iter().map(|(_, c)| c).collect()
}

/// A mention is still part of the message: `@rel` followed by whitespace or the end.
pub fn mentioned(text: &str, rel: &str) -> bool {
    let tag = format!("@{rel}");
    text.match_indices(&tag).any(|(i, _)| {
        let end = i + tag.len();
        let before_ok = i == 0 || text[..i].ends_with(char::is_whitespace);
        before_ok && text[end..].chars().next().is_none_or(char::is_whitespace)
    })
}

/// Replaces the token at `start` (through its end, also past the caret) with `insert`
/// and one space; returns the caret after it.
pub fn apply(text: &mut String, caret: usize, start: usize, insert: &str) -> usize {
    let end = caret.max(start).min(text.len());
    let tail = text[end..].find(char::is_whitespace).map(|k| end + k).unwrap_or(text.len());
    text.replace_range(start..tail, insert);
    let at = start + insert.len();
    if !text[at..].starts_with(char::is_whitespace) {
        text.insert(at, ' ');
    }
    at + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens() {
        assert_eq!(token_at("fix @src/ma", 11), Some(('@', 4)));
        assert_eq!(token_at("@", 1), Some(('@', 0)));
        assert_eq!(token_at("/rev", 4), Some(('/', 0)));
        assert_eq!(token_at("hi\n/co", 6), Some(('/', 3)));
        // A path in the middle of a sentence is not a command.
        assert_eq!(token_at("open a/b", 8), None);
        assert_eq!(token_at("see /etc", 8), None);
        assert_eq!(token_at("plain", 5), None);
        assert_eq!(token_at("sửa @tệp", "sửa @tệp".len()), Some(('@', "sửa ".len())));
        // The caret left the token.
        assert_eq!(token_at("@a b", 4), None);
    }

    #[test]
    fn files_rank_name_prefix_first() {
        let root = PathBuf::from("C:/p");
        let files: Vec<PathBuf> =
            ["C:/p/addons/sale/models/sale_order.py", "C:/p/main.py", "C:/p/docs/domain.md", "C:/p/src/Main.rs"]
                .iter()
                .map(PathBuf::from)
                .collect();
        let m = match_files(&files, &root, "ma", 10);
        let names: Vec<&str> = m.iter().map(|(r, _)| r.as_str()).collect();
        assert_eq!(names, ["main.py", "src/Main.rs", "docs/domain.md"]);
        let m = match_files(&files, &root, "sale/mod", 10);
        assert_eq!(m[0].0, "addons/sale/models/sale_order.py");
        assert_eq!(match_files(&files, &root, "", 2).len(), 2);
        assert!(match_files(&files, &root, "zzz", 10).is_empty());
    }

    #[test]
    fn apply_replaces_the_whole_token() {
        let mut t = String::from("fix @mo please");
        let c = apply(&mut t, 7, 4, "@src/models.py");
        assert_eq!(t, "fix @src/models.py please");
        assert_eq!(&t[c..], "please");
        // Caret inside the token: the rest of it is replaced too.
        let mut t = String::from("@modxyz");
        let c = apply(&mut t, 4, 0, "@models.py");
        assert_eq!(t, "@models.py ");
        assert_eq!(c, t.len());
        let mut t = String::from("/rev");
        apply(&mut t, 4, 0, "/review");
        assert_eq!(t, "/review ");
        let mut t = String::from("sửa @tệ");
        let end = t.len();
        let c = apply(&mut t, end, "sửa ".len(), "@tệp.py");
        assert_eq!(t, "sửa @tệp.py ");
        assert_eq!(c, t.len());
    }

    #[test]
    fn commands_and_mentions() {
        let c = |n: &str| ide_agent::AgentCommand {
            name: n.into(),
            description: String::new(),
            hint: None,
            source: Default::default(),
            choices: vec![],
        };
        let cmds = vec![c("review"), c("compact"), c("pr-review"), c("init")];
        let m: Vec<&str> = match_commands(&cmds, "rev").iter().map(|c| c.name.as_str()).collect();
        assert_eq!(m, ["review", "pr-review"]);
        assert_eq!(match_commands(&cmds, "").len(), 4);
        assert!(mentioned("look at @a/b.py please", "a/b.py"));
        assert!(mentioned("@a/b.py", "a/b.py"));
        assert!(!mentioned("look at @a/b.pyc", "a/b.py"));
        assert!(!mentioned("x@a/b.py", "a/b.py"));
    }
}
