//! SQL colours. No SQL grammar is bundled: a lexer with the generic dialect's words is enough to
//! colour a script, and unlike a grammar it is not thrown off by vendor syntax. Bodies between
//! `$$` are code, so functions and procedures are coloured inside too.

use super::highlight::fill;
use super::SyntaxHighlightKind as K;

/// Sorted, lower case. `true`, `null` and the like are coloured as keywords.
#[rustfmt::skip]
const KEYWORDS: &[&str] = &[
    "absolute", "action", "add", "after", "all", "allocate", "alter", "and", "any", "are", "as", "asc", "assertion",
    "at", "authorization", "before", "begin", "between", "both", "breadth", "by", "call", "cascade", "cascaded",
    "case", "cast", "catalog", "check", "close", "collate", "collation", "column", "commit", "condition", "connect",
    "connection", "constraint", "constraints", "constructor", "continue", "corresponding", "count", "create",
    "cross", "cube", "current", "current_date", "current_default_transform_group", "current_path", "current_role",
    "current_time", "current_timestamp", "current_transform_group_for_type", "current_user", "cursor", "cycle",
    "data", "day", "deallocate", "declare", "default", "deferrable", "deferred", "delete", "depth", "deref", "desc",
    "describe", "descriptor", "deterministic", "diagnostics", "disconnect", "distinct", "do", "domain", "drop",
    "dynamic", "each", "else", "elseif", "end", "equals", "escape", "except", "exception", "exec", "execute",
    "exists", "exit", "external", "false", "fetch", "first", "for", "foreign", "found", "free", "from", "full",
    "function", "general", "get", "global", "go", "goto", "grant", "group", "grouping", "handle", "having", "hold",
    "hour", "identity", "if", "immediate", "in", "indicator", "initially", "inner", "inout", "input", "insert",
    "intersect", "into", "is", "isolation", "join", "key", "language", "last", "lateral", "leading", "leave",
    "left", "level", "like", "limit", "local", "localtime", "localtimestamp", "locator", "loop", "map", "match",
    "method", "minute", "modifies", "module", "month", "names", "natural", "nesting", "new", "next", "no", "none",
    "not", "null", "of", "old", "on", "only", "open", "option", "or", "order", "ordinality", "out", "outer",
    "output", "overlaps", "pad", "parameter", "partial", "path", "prepare", "preserve", "primary", "prior",
    "privileges", "procedure", "public", "read", "reads", "recursive", "redo", "ref", "references", "referencing",
    "relative", "release", "repeat", "resignal", "restrict", "result", "return", "returns", "revoke", "right",
    "role", "rollback", "rollup", "routine", "row", "rows", "savepoint", "schema", "scroll", "search", "second",
    "section", "select", "session", "session_user", "set", "sets", "signal", "similar", "size", "some", "space",
    "specific", "specifictype", "sql", "sqlexception", "sqlstate", "sqlwarning", "start", "state", "static",
    "system_user", "table", "temporary", "then", "timezone_hour", "timezone_minute", "to", "trailing",
    "transaction", "translation", "treat", "trigger", "true", "under", "undo", "union", "unique", "unknown",
    "unnest", "until", "update", "usage", "user", "using", "value", "values", "view", "when", "whenever", "where",
    "while", "with", "without", "work", "write", "year", "zone",
];

/// Sorted, lower case.
#[rustfmt::skip]
const TYPES: &[&str] = &[
    "array", "binary", "bit", "boolean", "char", "character", "clob", "date", "decimal", "double", "float", "int",
    "integer", "interval", "large", "national", "nchar", "nclob", "numeric", "object", "precision", "real",
    "smallint", "time", "timestamp", "varchar", "varying",
];

const OPERATORS: &[u8] = b"*+-%<>!=&|~^/";

/// Whether `b` can continue a word. Non-ASCII letters do, so `tháng` is one name.
fn word(b: u8) -> bool {
    b == b'_' || b.is_ascii_alphanumeric() || b >= 0x80
}

fn word_kind(w: &str) -> Option<K> {
    let w = w.to_ascii_lowercase();
    let has = |list: &[&str]| list.binary_search(&w.as_str()).is_ok();
    // A few words are in both lists: the type wins.
    if has(TYPES) { Some(K::Type) } else if has(KEYWORDS) { Some(K::Keyword) } else { None }
}

/// Paints `text` into `out` (one kind per byte).
pub(super) fn paint(text: &str, out: &mut [u8]) {
    let s = text.as_bytes();
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let run = |mut i: usize, ok: &dyn Fn(u8) -> bool| {
        while i < s.len() && ok(s[i]) {
            i += 1;
        }
        i
    };
    // The end of a quoted text whose first inner byte is `i`; a doubled quote just starts another one.
    let quoted = |mut i: usize, quote: u8, escapes: bool| {
        while i < s.len() {
            match s[i] {
                b'\\' if escapes => i += 2,
                b if b == quote => return i + 1,
                _ => i += 1,
            }
        }
        s.len()
    };
    let mut i = 0;
    while i < s.len() {
        let (c, next, start) = (s[i], at(i + 1), i);
        let kind = match c {
            b'-' if next == b'-' => {
                i = run(i, &|b| b != b'\n');
                Some(K::Comment)
            }
            b'/' if next == b'*' => {
                // Block comments nest.
                let mut depth = 1;
                i += 2;
                while i < s.len() && depth > 0 {
                    match (s[i], at(i + 1)) {
                        (b'*', b'/') => (depth, i) = (depth - 1, i + 2),
                        (b'/', b'*') => (depth, i) = (depth + 1, i + 2),
                        _ => i += 1,
                    }
                }
                Some(K::Comment)
            }
            b'\'' => {
                i = quoted(i + 1, b'\'', false);
                Some(K::String)
            }
            b'e' | b'E' if next == b'\'' => {
                i = quoted(i + 2, b'\'', true);
                Some(K::String)
            }
            b'b' | b'B' | b'x' | b'X' if next == b'\'' => {
                i = quoted(i + 2, b'\'', false);
                Some(K::Number)
            }
            // A quoted name is a name.
            b'"' => {
                i = quoted(i + 1, b'"', false);
                None
            }
            b'0' if matches!(next, b'x' | b'X') => {
                i = run(i + 2, &|b| b.is_ascii_hexdigit());
                Some(K::Number)
            }
            b'0'..=b'9' | b'.' if c != b'.' || next.is_ascii_digit() => {
                i = run(i, &|b| b.is_ascii_digit());
                if at(i) == b'.' {
                    i = run(i + 1, &|b| b.is_ascii_digit());
                }
                if matches!(at(i), b'e' | b'E') {
                    let digits = if matches!(at(i + 1), b'+' | b'-') { i + 2 } else { i + 1 };
                    if at(digits).is_ascii_digit() {
                        i = run(digits, &|b| b.is_ascii_digit());
                    }
                }
                Some(K::Number)
            }
            _ if word(c) => {
                i = run(i, &word);
                // `s.date`, `date.x`: parts of a qualified name are never keywords.
                let qualified = at(i) == b'.' || (start > 0 && s[start - 1] == b'.');
                if qualified { None } else { word_kind(&text[start..i]) }
            }
            b',' | b';' | b':' | b'.' | b'(' | b')' | b'[' | b']' | b'{' | b'}' => {
                i += 1;
                Some(K::Punctuation)
            }
            _ if OPERATORS.contains(&c) => {
                // One at a time, so that `*--` and `*/*` still start a comment.
                i += 1;
                Some(K::Operator)
            }
            _ => {
                i += 1;
                None
            }
        };
        i = i.min(s.len());
        if let Some(kind) = kind {
            fill(out, start, i, kind);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::highlight::NONE;

    /// The kind of the first byte of every `needle` in `text`.
    fn kinds(text: &str, needle: &str) -> Vec<Option<K>> {
        let mut out = vec![NONE; text.len()];
        paint(text, &mut out);
        text.match_indices(needle).map(|(i, _)| (out[i] != NONE).then(|| K::ALL[out[i] as usize - 1])).collect()
    }

    #[test]
    fn word_lists_are_sorted() {
        assert!(KEYWORDS.is_sorted() && TYPES.is_sorted());
    }

    #[test]
    fn function_bodies_are_coloured() {
        let sql = "-- đồng bộ SELECT\nCREATE OR REPLACE FUNCTION fn_a(p_ids INTEGER[] DEFAULT NULL)\nRETURNS void LANGUAGE sql AS $$\n  INSERT INTO bom (ma, year) SELECT s.date, TRIM(s.x), 1.0, NOW() AT TIME ZONE 'UTC'\n  FROM t s WHERE s.id = ANY(p_ids) AND tháng_and <> '';\n$$;\n";
        for w in ["CREATE", "OR", "FUNCTION", "DEFAULT", "NULL", "RETURNS", "LANGUAGE", "sql", "AS", "INSERT", "INTO", "AT", "ZONE", "FROM", "WHERE", "ANY", "AND"] {
            assert_eq!(kinds(sql, w)[0], Some(K::Keyword), "{w}");
        }
        assert_eq!(kinds(sql, "SELECT"), [Some(K::Comment), Some(K::Keyword)]);
        assert_eq!(kinds(sql, "INTEGER")[0], Some(K::Type));
        assert_eq!(kinds(sql, "'UTC'")[0], Some(K::String));
        assert_eq!(kinds(sql, "1.0")[0], Some(K::Number));
        for w in ["fn_a", "bom", "TRIM", "date", "tháng_and", "and <>", "$$"] {
            assert_eq!(kinds(sql, w)[0], None, "{w}");
        }
    }

    #[test]
    fn quotes_comments_and_broken_text() {
        assert_eq!(kinds("'it''s' from", "from"), [Some(K::Keyword)]);
        assert_eq!(kinds(r"E'a\'b' from", "from"), [Some(K::Keyword)]);
        assert_eq!(kinds(r"'a\' from", "from"), [Some(K::Keyword)]);
        assert_eq!(kinds("/* a /* b */ from */ from", "from"), [Some(K::Comment), Some(K::Keyword)]);
        assert_eq!(kinds("select *--x from\n\"from\"", "from"), [Some(K::Comment), None]);
        for s in ["'", "E'\\", "/*", "/*é", "\"", "$", "1e", "1.", ".", "é", "0x", "b'", "-", "\\"] {
            kinds(s, " ");
        }
    }
}
