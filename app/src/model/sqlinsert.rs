//! INSERT statements of a SQL file: which value or SELECT output goes into which column.
//! Bodies between `$$` are read too, so functions get their hints like plain scripts.

use std::ops::Range;

type Span = Range<usize>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Word,
    Quoted,
    Str,
    Num,
    Punct,
}

#[derive(Clone, Copy, Debug)]
struct Token {
    kind: Kind,
    from: usize,
    to: usize,
}

/// One target column and what is written into it; spans are byte ranges.
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub name: String,
    pub field: Span,
    pub values: Vec<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Value {
    pub span: Span,
    /// Shown before the value; `None` where the SELECT already names the output so.
    pub hint: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Insert {
    pub span: Span,
    pub columns: Vec<Column>,
}

struct Src<'a> {
    text: &'a str,
    t: Vec<Token>,
}

fn lex(text: &str, base: usize, end: usize, out: &mut Vec<Token>) {
    let b = text.as_bytes();
    let mut i = base;
    let find = |pat: &str, from: usize| text.get(from..end).and_then(|s| s.find(pat)).map_or(end, |p| from + p + pat.len());
    while i < end {
        let from = i;
        let c = b[i];
        let kind = match c {
            _ if c.is_ascii_whitespace() => {
                i += 1;
                continue;
            }
            b'-' if b.get(i + 1) == Some(&b'-') => {
                i = find("\n", i);
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i = find("*/", i + 2);
                continue;
            }
            b'\'' | b'"' | b'`' => {
                let escapes = c == b'\'' && from > base && matches!(b[from - 1], b'e' | b'E') && out.last().is_some_and(|t| t.to == from && t.to - t.from == 1);
                i += 1;
                while i < end {
                    if escapes && b[i] == b'\\' {
                        i += 2;
                    } else if b[i] == c {
                        i += 1;
                        if b.get(i) != Some(&c) {
                            break;
                        }
                        i += 1;
                    } else {
                        i += 1;
                    }
                }
                i = i.min(end);
                if c == b'\'' { Kind::Str } else { Kind::Quoted }
            }
            b'$' => {
                let tag = b[i + 1..end].iter().take(64).position(|c| *c == b'$').map(|n| i + n + 2);
                let named = |z: usize| b[i + 1..z - 1].iter().enumerate().all(|(n, c)| *c == b'_' || *c >= 0x80 || c.is_ascii_alphabetic() || n > 0 && c.is_ascii_digit());
                match tag.filter(|&z| named(z)) {
                    // The closing tag comes around as an opening one: tags read as separators.
                    Some(z) => i = z,
                    None => i += 1,
                }
                out.push(Token { kind: Kind::Punct, from, to: i });
                continue;
            }
            b'0'..=b'9' => {
                while i < end && (b[i].is_ascii_alphanumeric() || b[i] == b'.') {
                    i += 1;
                }
                Kind::Num
            }
            _ if c == b'_' || c >= 0x80 || c.is_ascii_alphabetic() => {
                while i < end && (b[i] == b'_' || b[i] == b'$' || b[i] >= 0x80 || b[i].is_ascii_alphanumeric()) {
                    i += 1;
                }
                Kind::Word
            }
            b':' if b.get(i + 1) == Some(&b':') => {
                i += 2;
                Kind::Punct
            }
            _ => {
                i += 1;
                Kind::Punct
            }
        };
        out.push(Token { kind, from, to: i });
    }
}

const ENDS: [&str; 11] = ["FROM", "WHERE", "HAVING", "WINDOW", "QUALIFY", "LIMIT", "OFFSET", "FETCH", "FOR", "INTO", "RETURNING"];
const SETS: [&str; 4] = ["UNION", "INTERSECT", "EXCEPT", "MINUS"];

impl Src<'_> {
    fn s(&self, i: usize) -> &str {
        self.t.get(i).map_or("", |t| &self.text[t.from..t.to])
    }
    fn w(&self, i: usize, words: &[&str]) -> bool {
        self.t.get(i).is_some_and(|t| t.kind == Kind::Word) && words.iter().any(|w| self.s(i).eq_ignore_ascii_case(w))
    }
    fn p(&self, i: usize, s: &str) -> bool {
        self.t.get(i).is_some_and(|t| t.kind == Kind::Punct) && self.s(i) == s
    }
    fn ident(&self, i: usize) -> bool {
        self.t.get(i).is_some_and(|t| matches!(t.kind, Kind::Word | Kind::Quoted))
    }
    fn name(&self, i: usize) -> String {
        let s = self.s(i);
        if self.t[i].kind == Kind::Quoted {
            let q = &s[..1];
            return s[1..].strip_suffix(q).unwrap_or(&s[1..]).replace(&q.repeat(2), q);
        }
        s.into()
    }
    /// The token after the bracket closing the one at `i`.
    fn skip(&self, i: usize, end: usize) -> Option<usize> {
        let mut depth = 0usize;
        for k in i..end {
            if self.p(k, "(") || self.p(k, "[") || self.p(k, "{") {
                depth += 1;
            } else if self.p(k, ")") || self.p(k, "]") || self.p(k, "}") {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(k + 1);
                }
            }
        }
        None
    }
    /// Token ranges between the commas of `a..b`, brackets skipped; `None` when brackets do not match.
    fn split(&self, a: usize, b: usize, stop: impl Fn(usize) -> bool) -> Option<Vec<Range<usize>>> {
        let (mut out, mut first, mut i) = (vec![], a, a);
        while i < b && !stop(i) {
            if self.p(i, "(") || self.p(i, "[") || self.p(i, "{") {
                i = self.skip(i, b)?;
                continue;
            }
            if self.p(i, ",") {
                out.push(first..i);
                first = i + 1;
            }
            i += 1;
        }
        out.push(first..i);
        Some(out)
    }

    fn insert(&self, at: usize) -> Option<Insert> {
        let mut i = at + 1;
        while self.w(i, &["OVERWRITE", "IGNORE", "OR", "REPLACE", "LOW_PRIORITY", "DELAYED", "HIGH_PRIORITY"]) {
            i += 1;
        }
        if !self.w(i, &["INTO"]) || !self.ident(i + 1) {
            return None;
        }
        i += 2;
        while self.p(i, ".") && self.ident(i + 1) {
            i += 2;
        }
        if self.w(i, &["AS"]) {
            i += 2;
        }
        if !self.p(i, "(") {
            return None;
        }
        let mut fields = vec![];
        i += 1;
        while self.ident(i) {
            fields.push(i);
            i += 1;
            if !self.p(i, ",") {
                break;
            }
            i += 1;
        }
        if fields.is_empty() || self.w(fields[0], &["SELECT", "WITH"]) || !self.p(i, ")") {
            return None;
        }
        i += 1;
        if self.w(i, &["OVERRIDING"]) {
            i += 3;
        }
        // The statement ends at its semicolon, the end of the body, or the bracket it stands in.
        let mut end = i;
        while end < self.t.len() && !self.p(end, ";") && !self.p(end, ")") && !self.s(end).starts_with('$') {
            if self.p(end, "(") {
                match self.skip(end, self.t.len()) {
                    Some(z) => {
                        end = z;
                        continue;
                    }
                    // Being typed.
                    None => return None,
                }
            }
            end += 1;
        }
        let mut columns: Vec<Column> = fields.iter().map(|&f| Column { name: self.name(f), field: self.t[f].from..self.t[f].to, values: vec![] }).collect();
        let span = |r: &Range<usize>| self.t[r.start].from..self.t[r.end - 1].to;
        if self.w(i, &["VALUES", "VALUE"]) {
            i += 1;
            loop {
                if self.w(i, &["ROW"]) {
                    i += 1;
                }
                let Some(z) = self.p(i, "(").then(|| self.skip(i, end)).flatten() else { break };
                for (c, r) in columns.iter_mut().zip(self.split(i + 1, z - 1, |_| false)?) {
                    if !r.is_empty() {
                        c.values.push(Value { span: span(&r), hint: Some(format!("{}:", c.name)) });
                    }
                }
                i = z;
                if !self.p(i, ",") {
                    break;
                }
                i += 1;
            }
        } else {
            let branches = self.query(i, end)?;
            if branches.iter().any(|b| b.len() != columns.len()) {
                return None;
            }
            for branch in branches {
                for (c, r) in columns.iter_mut().zip(branch) {
                    let (own, aliased) = self.output(&r);
                    let same = own.is_some_and(|n| n.eq_ignore_ascii_case(&c.name));
                    c.values.push(Value { span: span(&r), hint: (!aliased && !same).then(|| c.name.clone()) });
                }
            }
        }
        let last = self.t[(end - 1).max(at)].to;
        Some(Insert { span: self.t[at].from..last, columns })
    }

    /// The column an output reads, if it is nothing but that, and whether it has an alias.
    fn output(&self, r: &Range<usize>) -> (Option<String>, bool) {
        let last = r.end - 1;
        let aliased = r.len() > 1 && self.ident(last) && {
            let p = last - 1;
            self.w(p, &["AS"])
                || self.t[p].to < self.t[last].from
                    && (self.p(p, ")")
                        || self.p(p, "]")
                        || self.w(p, &["END"])
                        || matches!(self.t[p].kind, Kind::Num | Kind::Str)
                        || self.ident(p) && !self.w(p, &["COLLATE", "AT", "ZONE", "INTERVAL", "OR", "AND", "NOT", "IS", "THEN", "ELSE"]))
        };
        let mut i = r.start;
        while i + 2 < r.end && self.ident(i) && self.p(i + 1, ".") {
            i += 2;
        }
        ((i == last && self.ident(last)).then(|| self.name(last)), aliased)
    }

    /// The outputs of each SELECT of a set operation; `None` when a `*` hides them.
    fn query(&self, mut a: usize, mut b: usize) -> Option<Vec<Vec<Range<usize>>>> {
        while self.p(a, "(") && self.skip(a, b) == Some(b) {
            (a, b) = (a + 1, b - 1);
        }
        if self.w(a, &["WITH"]) {
            a += 1;
            // The main SELECT is the first one outside brackets.
            while a < b && !self.w(a, &["SELECT"]) {
                a = if self.p(a, "(") { self.skip(a, b)? } else { a + 1 };
            }
        }
        let mut out = vec![];
        let (mut i, mut start) = (a, a);
        while i < b {
            if self.p(i, "(") {
                i = self.skip(i, b)?;
                continue;
            }
            if self.w(i, &["ON"]) && self.w(i + 1, &["CONFLICT", "DUPLICATE"]) || self.w(i, &["RETURNING"]) {
                b = i;
                break;
            }
            if self.w(i, &SETS) {
                out.extend(self.query(start, i)?);
                i += self.w(i + 1, &["ALL", "DISTINCT"]) as usize;
                start = i + 1;
            }
            i += 1;
        }
        if self.p(start, "(") {
            let z = self.skip(start, b)?;
            out.extend(self.query(start + 1, z - 1)?);
            return Some(out);
        }
        if !self.w(start, &["SELECT"]) {
            return None;
        }
        let mut i = start + 1;
        if self.w(i, &["DISTINCT", "ALL"]) {
            i += 1;
            if self.w(i, &["ON"]) && self.p(i + 1, "(") {
                i = self.skip(i + 1, b)?;
            }
        }
        let from = i;
        let fields = self.split(i, b, |k| {
            !(k > 0 && self.p(k - 1, "."))
                && (self.w(k, &ENDS) && !(self.w(k, &["FROM"]) && self.w(k - 1, &["DISTINCT"])) || self.w(k, &["GROUP", "ORDER"]) && self.w(k + 1, &["BY"]))
                && k >= from
        })?;
        let star = |r: &Range<usize>| self.p(r.end - 1, "*") && (r.len() == 1 || self.p(r.end - 2, "."));
        if fields.iter().any(|r| r.is_empty() || star(r)) {
            return None;
        }
        out.push(fields);
        Some(out)
    }
}

pub fn parse(text: &str) -> Vec<Insert> {
    let mut s = Src { text, t: vec![] };
    lex(text, 0, text.len(), &mut s.t);
    (0..s.t.len()).filter(|&i| s.w(i, &["INSERT", "REPLACE"]) && !s.p(i + 1, "(")).filter_map(|i| s.insert(i)).collect()
}

/// The column and values that belong together at byte `at`: from a column all its values, from a value its column.
pub fn pair(list: &[Insert], at: usize) -> Vec<Span> {
    let on = |s: &Span| s.start <= at && at <= s.end;
    for c in list.iter().filter(|i| on(&i.span)).flat_map(|i| &i.columns) {
        if on(&c.field) {
            return std::iter::once(c.field.clone()).chain(c.values.iter().map(|v| v.span.clone())).collect();
        }
        if let Some(v) = c.values.iter().find(|v| on(&v.span)) {
            return vec![c.field.clone(), v.span.clone()];
        }
    }
    vec![]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hints(text: &str) -> Vec<String> {
        let mut v: Vec<_> = parse(text).into_iter().flat_map(|i| i.columns).flat_map(|c| c.values).filter_map(|v| Some((v.span.start, format!("{} {}", v.hint?, &text[v.span])))).collect();
        v.sort();
        v.into_iter().map(|x| x.1).collect()
    }

    #[test]
    fn values_and_rows() {
        assert_eq!(hints("INSERT INTO users (id, \"Tên\")\nVALUES (42, 'A;,(') , (43, f(1, 2)) ON CONFLICT DO NOTHING;"), ["id: 42", "Tên: 'A;,('", "id: 43", "Tên: f(1, 2)"]);
        assert!(hints("insert into a values (1, 2); insert into a(b, ) values (").is_empty());
    }

    #[test]
    fn select_in_a_function_body() {
        let sql = "CREATE FUNCTION f() RETURNS void AS $body$\nBEGIN\n  -- don't\n  INSERT INTO t (step, model, qty, code, note)\n  SELECT 'A' /* , */, 'ke.hoach', SUM(l.qty) OVER (ORDER BY 1, 2), l.code, x AS n\n  FROM l WHERE a = ANY(ids);\nEND;\n$body$ LANGUAGE plpgsql;\nINSERT INTO b(c) SELECT d FROM e UNION ALL SELECT 0;";
        assert_eq!(hints(sql), ["step 'A'", "model 'ke.hoach'", "qty SUM(l.qty) OVER (ORDER BY 1, 2)", "c d", "c 0"]);
        let list = parse(sql);
        let words = |at: usize| pair(&list, at).into_iter().map(|s| &sql[s]).collect::<Vec<_>>();
        assert_eq!(words(sql.find("model").unwrap() + 1), ["model", "'ke.hoach'"]);
        assert_eq!(words(sql.find("l.code").unwrap() + 3), ["code", "l.code"]);
        assert_eq!(words(sql.find("(c)").unwrap() + 1), ["c", "d", "0"]);
        assert!(words(sql.find("WHERE").unwrap()).is_empty());
    }

    #[test]
    fn unclear_outputs_get_none() {
        assert!(hints("INSERT INTO a(b, c) SELECT * FROM d; INSERT INTO a(b, c) SELECT 1; INSERT INTO a(b) SELECT x.* FROM x").is_empty());
        assert_eq!(hints("WITH q AS (SELECT 1) INSERT INTO a(b) WITH z AS (SELECT 2, 3) SELECT z.k * 2 FROM z RETURNING b"), ["b z.k * 2"]);
        for n in 0.."INSERT INTO a(b, c) VALUES ('đ', $$x$$) $".len() {
            if let Some(s) = "INSERT INTO a(b, c) VALUES ('đ', $$x$$) $".get(..n) {
                parse(s);
            }
        }
    }
}
