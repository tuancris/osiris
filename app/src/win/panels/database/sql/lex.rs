//! SQL tokens for completion, parameters and the unsafe-statement check: words, quoted names,
//! strings, numbers and punctuation, without comments and blanks. Offsets are chars, as in the
//! editor. Literals end where `ide_db::split` ends them.

use ide_db::DbDriver as D;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Word,
    Quoted,
    Str,
    Number,
    Param,
    Punct,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Token {
    pub kind: Kind,
    /// Source text, with its quotes.
    pub text: String,
    /// Upper-cased `text` of words.
    pub upper: String,
    pub from: usize,
    pub to: usize,
}

impl Token {
    pub fn is(&self, word: &str) -> bool {
        self.kind == Kind::Word && self.upper == word
    }
    pub fn any(&self, words: &[&str]) -> bool {
        self.kind == Kind::Word && words.contains(&self.upper.as_str())
    }
    pub fn p(&self, p: &str) -> bool {
        self.kind == Kind::Punct && self.text == p
    }
    /// The name a word or quoted token stands for.
    pub fn name(&self) -> String {
        if self.kind != Kind::Quoted {
            return self.text.clone();
        }
        let open = self.text.chars().next().unwrap_or('"');
        let close = if open == '[' { ']' } else { open };
        let body = &self.text[open.len_utf8()..];
        let body = body.strip_suffix(close).unwrap_or(body);
        body.replace(&format!("{close}{close}"), &close.to_string())
    }
    fn closed(&self) -> bool {
        let t = &self.text;
        if t.starts_with('$') {
            let tag = t[1..].find('$').map_or("$", |i| &t[..i + 2]);
            return t.len() >= tag.len() * 2 && t.ends_with(tag);
        }
        let t = if t.starts_with(['e', 'E']) { &t[1..] } else { t };
        t.len() > 1 && t.chars().next().is_some_and(|q| t.ends_with(q))
    }
}

#[derive(Default)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    /// Comments; the caret at `to` is still inside when the last field is set.
    comments: Vec<(usize, usize, bool)>,
}

impl Lexed {
    /// Whether `pos` is inside a string, a quoted name or a comment. `[name]` does not count:
    /// names are completed there.
    pub fn in_literal(&self, pos: usize) -> bool {
        let c = self.comments.partition_point(|c| c.0 < pos).checked_sub(1).map(|i| self.comments[i]);
        if c.is_some_and(|c| pos < c.1 || c.2 && pos == c.1) {
            return true;
        }
        let t = self.tokens.partition_point(|t| t.from < pos).checked_sub(1).map(|i| &self.tokens[i]);
        t.is_some_and(|t| matches!(t.kind, Kind::Str | Kind::Quoted) && !t.text.starts_with('[') && (pos < t.to || !t.closed()))
    }
}

pub fn word_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}
pub fn word_part(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

pub fn lex(s: &[char], d: D) -> Lexed {
    let n = s.len();
    let at = |i: usize| s.get(i).copied().unwrap_or('\0');
    let find = |from: usize, p: &[char]| (from..(n + 1).saturating_sub(p.len())).find(|&i| s[i..].starts_with(p));
    let mut out = Lexed::default();
    let mut i = 0;
    // The end of a quoted run that opens at `start`.
    let quoted = |start: usize, close: char, backslash: bool| {
        let mut j = start + 1;
        while j < n {
            if backslash && s[j] == '\\' {
                j += 2;
            } else if s[j] == close {
                if at(j + 1) != close {
                    return j + 1;
                }
                j += 2;
            } else {
                j += 1;
            }
        }
        n
    };
    while i < n {
        let (c, next) = (s[i], at(i + 1));
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let dashes = c == '-' && next == '-' && (d != D::Mysql || i + 2 >= n || at(i + 2) <= ' ' || at(i + 2) == '\x7f');
        if dashes || c == '#' && d == D::Mysql || c == '/' && next == '/' && d == D::Snowflake {
            let to = find(i, &['\n']).unwrap_or(n);
            out.comments.push((i, to, true));
            i = to;
            continue;
        }
        if c == '/' && next == '*' {
            let nested = matches!(d, D::Postgres | D::SqlServer);
            let (mut j, mut depth) = (i + 2, 1);
            while j < n && depth > 0 {
                if s[j] == '*' && at(j + 1) == '/' {
                    depth -= 1;
                    j += 2;
                } else if nested && s[j] == '/' && at(j + 1) == '*' {
                    depth += 1;
                    j += 2;
                } else {
                    j += 1;
                }
            }
            let to = j.min(n);
            out.comments.push((i, to, depth > 0));
            i = to;
            continue;
        }
        let (kind, to) = if d == D::Postgres && matches!(c, 'e' | 'E') && next == '\'' {
            (Kind::Str, quoted(i + 1, '\'', true))
        } else if c == '\'' {
            (Kind::Str, quoted(i, '\'', matches!(d, D::Mysql | D::Clickhouse | D::Snowflake)))
        } else if c == '"' {
            (if d == D::Mysql { Kind::Str } else { Kind::Quoted }, quoted(i, '"', matches!(d, D::Mysql | D::Clickhouse)))
        } else if c == '`' && matches!(d, D::Mysql | D::Clickhouse | D::Sqlite) {
            (Kind::Quoted, quoted(i, '`', d == D::Clickhouse))
        } else if c == '[' && matches!(d, D::Sqlite | D::SqlServer) && find(i, &[']']).is_some() {
            // An unclosed bracket (a name being typed) must not swallow the rest of the text.
            (Kind::Quoted, if d == D::SqlServer { quoted(i, ']', false) } else { find(i, &[']']).unwrap_or(n - 1) + 1 })
        } else if c == '$' && matches!(d, D::Postgres | D::Snowflake) {
            let mut j = i + 1;
            if d == D::Postgres && word_start(next) {
                while j < n && at(j).is_alphanumeric() || at(j) == '_' {
                    j += 1;
                }
            }
            if at(j) == '$' {
                let tag = &s[i..=j];
                (Kind::Str, find(j + 1, tag).map_or(n, |e| e + tag.len()))
            } else {
                j = i + 1;
                while j < n && if d == D::Postgres { s[j].is_ascii_digit() } else { word_part(s[j]) } {
                    j += 1;
                }
                (if j > i + 1 { Kind::Param } else { Kind::Punct }, j)
            }
        } else if c.is_ascii_digit() || c == '.' && next.is_ascii_digit() {
            let mut j = i + 1;
            while j < n && (s[j].is_ascii_hexdigit() || matches!(s[j], '.' | '_' | 'x' | 'X')) {
                j += 1;
            }
            (Kind::Number, j)
        } else if word_start(c) {
            let mut j = i + 1;
            while j < n && word_part(s[j]) {
                j += 1;
            }
            let word: String = s[i..j].iter().collect::<String>().to_ascii_lowercase();
            let delim = at(j + 1);
            if d == D::Oracle && at(j) == '\'' && matches!(word.as_str(), "q" | "nq") && !delim.is_whitespace() && delim != '\0' {
                let close = match delim {
                    '[' => ']',
                    '(' => ')',
                    '{' => '}',
                    '<' => '>',
                    c => c,
                };
                (Kind::Str, find(j + 2, &[close, '\'']).map_or(n, |e| e + 2))
            } else {
                (Kind::Word, j)
            }
        } else if matches!(c, '?' | ':' | '@') && word_start(next) && !(c == ':' && i > 0 && s[i - 1] == ':') && !(d == D::Snowflake && c == ':' && i > 0 && (word_part(s[i - 1]) || matches!(s[i - 1], ')' | ']' | '"' | '\''))) {
            let mut j = i + 1;
            while j < n && word_part(s[j]) {
                j += 1;
            }
            (Kind::Param, j)
        } else {
            let two: String = [c, next].iter().collect();
            let pair = matches!(two.as_str(), "::" | "<=" | ">=" | "<>" | "!=" | "||" | "->" | "=>" | ":=") || d == D::Postgres && matches!(two.as_str(), "&&" | "@>" | "<@" | "?|" | "?&");
            (Kind::Punct, i + if two == "->" && at(i + 2) == '>' { 3 } else if pair { 2 } else { 1 })
        };
        let to = to.min(n);
        let text: String = s[i..to].iter().collect();
        let upper = if kind == Kind::Word { text.to_uppercase() } else { text.clone() };
        out.tokens.push(Token { kind, text, upper, from: i, to });
        i = to;
    }
    out
}

/// A query parameter (`:id`, `?`, `?1`, `@name`, `$1`), filled in before the statement runs.
#[derive(Clone, PartialEq, Debug)]
pub struct Param {
    /// Shown in the dialog; the key of its value.
    pub name: String,
    pub from: usize,
    pub to: usize,
    /// A bare `?`, numbered in order.
    pub positional: bool,
}

/// The parameters of `text`; bare `?` are numbered from `numbered + 1`.
pub fn params(text: &str, d: D, numbered: usize) -> Vec<Param> {
    let s: Vec<char> = text.chars().collect();
    let toks = lex(&s, d).tokens;
    let mut out = Vec::new();
    let (mut count, mut end) = (numbered, 0);
    for (i, t) in toks.iter().enumerate() {
        if t.from < end {
            continue;
        }
        if d == D::Clickhouse && t.p("{") && toks.get(i + 1).is_some_and(|t| t.kind == Kind::Word) {
            // `{name:Type}`, where `:Type` lexes as a parameter.
            let typed = toks.get(i + 2).is_some_and(|t| t.p(":") || t.kind == Kind::Param && t.text.starts_with(':'));
            if let Some(close) = toks[i..].iter().find(|t| t.p("}")).filter(|_| typed) {
                end = close.to;
                out.push(Param { name: s[t.from..end].iter().collect(), from: t.from, to: end, positional: false });
                continue;
            }
        }
        if t.kind == Kind::Param {
            // Session variables, stages and columns, not parameters.
            let own = d == D::Mysql && t.text.starts_with('@') || d == D::Snowflake && t.text.starts_with(['@', '$']);
            if !own && !(i > 0 && toks[i - 1].text == "@") {
                out.push(Param { name: t.text.clone(), from: t.from, to: t.to, positional: false });
            }
        } else if t.p("?") && d != D::Postgres {
            if let Some(n) = toks.get(i + 1).filter(|n| n.kind == Kind::Number && n.from == t.to) {
                out.push(Param { name: format!("?{}", n.text), from: t.from, to: n.to, positional: false });
            } else {
                count += 1;
                out.push(Param { name: format!("?{count}"), from: t.from, to: t.to, positional: true });
            }
        }
    }
    out
}

type Values = std::collections::HashMap<String, String>;

fn bound<'a>(p: &Param, v: &'a Values) -> &'a str {
    v.get(&p.name).map(|s| s.trim()).filter(|s| !s.is_empty()).unwrap_or("NULL")
}

/// `text` with each parameter replaced by its value (empty: `NULL`).
pub fn bind(text: &str, params: &[Param], v: &Values) -> String {
    let s: Vec<char> = text.chars().collect();
    let (mut out, mut at) = (String::new(), 0);
    for p in params {
        out.extend(&s[at..p.from]);
        out.push_str(bound(p, v));
        at = p.to;
    }
    out.extend(&s[at..]);
    out
}

/// Where the range `from..to` of the bound text is in the original; `None` when it touches a value.
pub fn unbind(params: &[Param], v: &Values, from: usize, to: usize) -> Option<(usize, usize)> {
    let mut shift = 0isize;
    let mut start = None;
    let back = |p: usize, shift: isize| (p as isize - shift) as usize;
    for p in params {
        let a = (p.from as isize + shift) as usize;
        let b = a + bound(p, v).chars().count();
        if from < b && to > a {
            return None;
        }
        if start.is_none() && from <= a {
            start = Some(back(from, shift));
        }
        if to <= a {
            return Some((start?, back(to, shift)));
        }
        shift = b as isize - p.to as isize;
    }
    Some((start.unwrap_or_else(|| back(from, shift)), back(to, shift)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(s: &str, d: D) -> Vec<String> {
        lex(&s.chars().collect::<Vec<_>>(), d).tokens.into_iter().map(|t| t.text).collect()
    }

    #[test]
    fn literals_and_comments() {
        assert_eq!(kinds("select $$a;b$$, $x$ c $$ d $x$ -- e\n, 'it''s'", D::Postgres), ["select", "$$a;b$$", ",", "$x$ c $$ d $x$", ",", "'it''s'"]);
        assert_eq!(kinds("a /* x /* y */ z */ b", D::Postgres), ["a", "b"]);
        assert_eq!(kinds("`a b` # c\n[d]", D::Mysql), ["`a b`", "[", "d", "]"]);
        assert_eq!(kinds("[a b].c::int->>'k'", D::SqlServer), ["[a b]", ".", "c", "::", "int", "->>", "'k'"]);
        let l = lex(&"select 'ab', x -- c".chars().collect::<Vec<_>>(), D::Sqlite);
        assert_eq!([8, 11, 13, 19].map(|p| l.in_literal(p)), [true, false, false, true]);
    }

    #[test]
    fn parameters() {
        let names = |s: &str, d| params(s, d, 0).into_iter().map(|p| p.name).collect::<Vec<_>>();
        assert_eq!(names("select :a, ?, ?2, ?, ':b', x::int", D::Sqlite), [":a", "?1", "?2", "?2"]);
        assert_eq!(names("select $1, a ? 'k', $$ :x $$", D::Postgres), ["$1"]);
        assert_eq!(names("select @v, :id", D::Mysql), [":id"]);
        assert_eq!(names("select {id:UInt64}", D::Clickhouse), ["{id:UInt64}"]);
        let text = "delete from t where a = :a and 1=1";
        let p = params(text, D::Sqlite, 0);
        let v = Values::from([(":a".to_owned(), "'long'".to_owned())]);
        let b = bind(text, &p, &v);
        assert_eq!(b, "delete from t where a = 'long' and 1=1");
        let at = b.find("1=1").unwrap();
        assert_eq!(unbind(&p, &v, at, at + 3), Some((31, 34)));
        assert_eq!(unbind(&p, &v, 20, 26), None);
        assert_eq!(bind("x = ?", &params("x = ?", D::Sqlite, 0), &Values::new()), "x = NULL");
    }
}
