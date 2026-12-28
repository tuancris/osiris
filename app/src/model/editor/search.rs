//! Find/replace in one document: plain, whole-word or regex queries with optional case
//! sensitivity, mapped to char ranges of the rope. Matches are cached per document version
//! so the find bar can paint highlights and counters every frame without rescanning.

use ropey::Rope;

/// Matches past this count are not collected (the counter shows "10000+").
pub const MAX_MATCHES: usize = 10_000;
/// Documents larger than this are searched on demand only (no live counter).
pub const MAX_LIVE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

impl Query {
    pub fn plain(text: &str) -> Self {
        Self { text: text.into(), ..Default::default() }
    }

    /// The compiled pattern; `Err` carries the regex error for the find bar.
    pub fn compile(&self) -> Result<regex::Regex, String> {
        let body = if self.regex { self.text.clone() } else { regex::escape(&self.text) };
        let body = if self.word { format!(r"\b(?:{body})\b") } else { body };
        regex::RegexBuilder::new(&body)
            .case_insensitive(!self.case)
            .multi_line(true)
            .size_limit(1 << 22)
            .build()
            .map_err(|e| e.to_string().lines().last().unwrap_or("invalid pattern").trim().to_string())
    }
}

/// All matches of `q` in `rope` as char ranges (empty matches skipped), capped at [`MAX_MATCHES`].
pub fn find_all(rope: &Rope, q: &Query) -> Result<Vec<(usize, usize)>, String> {
    if q.text.is_empty() {
        return Ok(Vec::new());
    }
    let re = q.compile()?;
    let text = rope.to_string();
    let mut out = Vec::new();
    // Byte→char conversion walks forward incrementally, so the whole scan stays linear.
    let (mut last_b, mut last_c) = (0usize, 0usize);
    let mut to_char = |b: usize| {
        last_c += text[last_b..b].chars().count();
        last_b = b;
        last_c
    };
    for m in re.find_iter(&text) {
        if m.start() == m.end() {
            continue;
        }
        let s = to_char(m.start());
        let e = to_char(m.end());
        out.push((s, e));
        if out.len() >= MAX_MATCHES {
            break;
        }
    }
    Ok(out)
}

/// The replacement text for the match at `range`: `$1`/`${name}` expand in regex mode,
/// everything else is literal.
pub fn replacement(rope: &Rope, q: &Query, range: (usize, usize), with: &str) -> String {
    if !q.regex {
        return with.to_string();
    }
    let Ok(re) = q.compile() else { return with.to_string() };
    let found = rope.slice(range.0..range.1).to_string();
    match re.captures(&found) {
        Some(c) if c.get(0).is_some_and(|m| m.start() == 0 && m.end() == found.len()) => {
            let mut s = String::new();
            c.expand(with, &mut s);
            s
        }
        _ => with.to_string(),
    }
}

/// Cached match list for the find bar.
#[derive(Default)]
pub struct Cache {
    key: Option<(u64, usize, Query)>,
    pub matches: Vec<(usize, usize)>,
    pub error: Option<String>,
}

impl Cache {
    /// Refreshes the cache for (document identity, version, query); cheap when unchanged.
    pub fn update(&mut self, doc_id: usize, version: u64, rope: &Rope, q: &Query) {
        let key = (version, doc_id, q.clone());
        if self.key.as_ref() == Some(&key) {
            return;
        }
        self.key = Some(key);
        self.error = None;
        self.matches.clear();
        if rope.len_bytes() > MAX_LIVE_BYTES {
            return;
        }
        match find_all(rope, q) {
            Ok(m) => self.matches = m,
            Err(e) => self.error = Some(e),
        }
    }

    pub fn invalidate(&mut self) {
        self.key = None;
    }

    /// 1-based index of the match equal to the selection, for "3/12".
    pub fn current(&self, sel: (usize, usize)) -> Option<usize> {
        self.matches.binary_search(&sel).ok().map(|i| i + 1)
    }

    /// The next (or previous) match from `pos`, wrapping around.
    pub fn next(&self, pos: usize, forward: bool) -> Option<(usize, usize)> {
        if self.matches.is_empty() {
            return None;
        }
        if forward {
            let i = self.matches.partition_point(|m| m.0 < pos);
            Some(*self.matches.get(i).unwrap_or(&self.matches[0]))
        } else {
            let i = self.matches.partition_point(|m| m.0 < pos);
            Some(if i == 0 { *self.matches.last().unwrap() } else { self.matches[i - 1] })
        }
    }

    /// Matches overlapping the char range `[a, b)`, for painting only visible ones.
    pub fn visible(&self, a: usize, b: usize) -> &[(usize, usize)] {
        let i = self.matches.partition_point(|m| m.1 <= a);
        let j = self.matches.partition_point(|m| m.0 < b);
        &self.matches[i..j.max(i)]
    }
}

/// Identifier chars for "highlight usages of the word at caret".
pub fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The identifier around `pos` as a char range, if any.
pub fn word_at(rope: &Rope, pos: usize) -> Option<(usize, usize)> {
    let n = rope.len_chars();
    let mut s = pos.min(n);
    while s > 0 && is_ident(rope.char(s - 1)) {
        s -= 1;
    }
    let mut e = pos.min(n);
    while e < n && is_ident(rope.char(e)) {
        e += 1;
    }
    (e > s && e - s <= 128 && !rope.char(s).is_ascii_digit()).then_some((s, e))
}

/// Places of `text` among the chars `[a, b)`.
pub fn same_text(rope: &Rope, text: &str, a: usize, b: usize) -> Vec<(usize, usize)> {
    let b = b.min(rope.len_chars());
    let a = a.min(b);
    let view = rope.slice(a..b).to_string();
    let n = text.chars().count();
    let (mut at, mut byte) = (a, 0);
    view.match_indices(text).take(2000).map(|(i, _)| {
        at += view[byte..i].chars().count();
        byte = i;
        (at, at + n)
    }).collect()
}

/// Whole-word occurrences of `word` among the chars `[a, b)`; used for the visible lines only.
pub fn occurrences(rope: &Rope, word: &str, a: usize, b: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let wl = word.chars().count();
    if wl == 0 {
        return out;
    }
    let a = a.min(rope.len_chars());
    let b = b.min(rope.len_chars());
    let text: Vec<char> = rope.slice(a..b).chars().collect();
    let w: Vec<char> = word.chars().collect();
    let mut i = 0;
    while i + wl <= text.len() {
        if text[i..i + wl] == w[..]
            && (i == 0 || !is_ident(text[i - 1]))
            && (i + wl == text.len() || !is_ident(text[i + wl]))
            && !(i == 0 && a > 0 && is_ident(rope.char(a - 1)))
            && !(i + wl == text.len() && b < rope.len_chars() && is_ident(rope.char(b)))
        {
            out.push((a + i, a + i + wl));
            i += wl;
        } else {
            i += 1;
        }
        if out.len() > 2000 {
            break;
        }
    }
    out
}

/// Parses "line[:col]" (1-based) for Go to Line.
pub fn parse_line_col(s: &str) -> Option<(usize, usize)> {
    let s = s.trim();
    let mut it = s.splitn(2, [':', ',']);
    let line: usize = it.next()?.trim().parse().ok()?;
    let col: usize = match it.next() {
        Some(c) if !c.trim().is_empty() => c.trim().parse().ok()?,
        _ => 1,
    };
    (line >= 1).then(|| (line - 1, col.max(1) - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(s: &str) -> Rope {
        Rope::from_str(s)
    }

    #[test]
    fn plain_is_case_insensitive_by_default() {
        let m = find_all(&r("Foo foo FOO"), &Query::plain("foo")).unwrap();
        assert_eq!(m, vec![(0, 3), (4, 7), (8, 11)]);
        let q = Query { case: true, ..Query::plain("foo") };
        assert_eq!(find_all(&r("Foo foo FOO"), &q).unwrap(), vec![(4, 7)]);
    }

    #[test]
    fn char_offsets_survive_multibyte_text() {
        // Lowercasing 'İ' changes its byte length; regex works on the original text.
        let m = find_all(&r("İx tiếng Việt x"), &Query::plain("x")).unwrap();
        assert_eq!(m, vec![(1, 2), (14, 15)]);
        let m = find_all(&r("tiếng Việt"), &Query::plain("việt")).unwrap();
        assert_eq!(m, vec![(6, 10)]);
    }

    #[test]
    fn whole_words_and_regex_metachars() {
        let q = Query { word: true, ..Query::plain("id") };
        assert_eq!(find_all(&r("id ids _id id."), &q).unwrap(), vec![(0, 2), (11, 13)]);
        assert_eq!(find_all(&r("a.b axb"), &Query::plain("a.b")).unwrap(), vec![(0, 3)]);
    }

    #[test]
    fn regex_mode_and_errors() {
        let q = Query { regex: true, ..Query::plain(r"def (\w+)") };
        let rope = r("def foo():\n    pass\ndef bar(): pass");
        let m = find_all(&rope, &q).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(replacement(&rope, &q, m[1], "fn $1"), "fn bar");
        let bad = Query { regex: true, ..Query::plain("(") };
        assert!(find_all(&rope, &bad).is_err());
        // Literal mode keeps "$1" as typed.
        assert_eq!(replacement(&rope, &Query::plain("def"), (0, 3), "$1"), "$1");
    }

    #[test]
    fn empty_regex_matches_are_skipped() {
        let q = Query { regex: true, ..Query::plain("x*") };
        assert_eq!(find_all(&r("abxxc"), &q).unwrap(), vec![(2, 4)]);
    }

    #[test]
    fn cache_navigation_wraps() {
        let mut c = Cache::default();
        let rope = r("a b a b a");
        c.update(1, 1, &rope, &Query::plain("a"));
        assert_eq!(c.matches.len(), 3);
        assert_eq!(c.next(1, true), Some((4, 5)));
        assert_eq!(c.next(9, true), Some((0, 1)));
        assert_eq!(c.next(0, false), Some((8, 9)));
        assert_eq!(c.next(4, false), Some((0, 1)));
        assert_eq!(c.current((4, 5)), Some(2));
        assert_eq!(c.visible(3, 6), &[(4, 5)]);
        // Same key: no rescan even if a different rope is passed.
        c.update(1, 1, &r(""), &Query::plain("a"));
        assert_eq!(c.matches.len(), 3);
        c.update(1, 2, &r(""), &Query::plain("a"));
        assert!(c.matches.is_empty());
    }

    #[test]
    fn word_at_and_occurrences() {
        let rope = r("self.name = name_x + name");
        assert_eq!(word_at(&rope, 7), Some((5, 9)));
        assert_eq!(word_at(&rope, 10), None);
        assert_eq!(occurrences(&rope, "name", 0, rope.len_chars()), vec![(5, 9), (21, 25)]);
        // A window boundary inside an identifier does not count as a word edge.
        assert_eq!(occurrences(&rope, "name", 13, 17), vec![]);
    }

    #[test]
    fn line_col_parsing() {
        assert_eq!(parse_line_col("12"), Some((11, 0)));
        assert_eq!(parse_line_col(" 3:7 "), Some((2, 6)));
        assert_eq!(parse_line_col("3,"), Some((2, 0)));
        assert_eq!(parse_line_col("0"), None);
        assert_eq!(parse_line_col("x"), None);
    }
}
