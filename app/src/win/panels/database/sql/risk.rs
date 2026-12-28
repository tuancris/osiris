//! The unsafe-query check: statements that wipe a whole table or more. A DELETE or UPDATE
//! without WHERE, or whose WHERE is always true, TRUNCATE, DROP TABLE / DATABASE / SCHEMA and
//! ALTER TABLE … DROP COLUMN / PARTITION, also inside WITH and EXPLAIN ANALYZE. Anything
//! uncertain (functions, collations, dialect differences) counts as not constant, so the check
//! never warns about a statement it cannot prove unsafe.

use super::lex::{Kind, Token, lex};
use ide_db::DbDriver;

#[derive(Clone, PartialEq, Debug)]
pub struct Unsafe {
    pub message: &'static str,
    /// What to mark, in chars of the statement.
    pub from: usize,
    pub to: usize,
}

pub fn check(text: &str, d: DbDriver) -> Option<Unsafe> {
    let mut t = lex(&text.chars().collect::<Vec<_>>(), d).tokens;
    t.retain(|t| t.text != ";");
    statement(&t)
}

type T<'a> = &'a [Token];

/// Depth of each token in parentheses; a parenthesis counts outside.
fn depths(t: T) -> Vec<usize> {
    let mut d = 0usize;
    t.iter()
        .map(|t| {
            if t.text == ")" {
                d = d.saturating_sub(1);
            }
            let at = d;
            if t.text == "(" {
                d += 1;
            }
            at
        })
        .collect()
}

fn closing(t: T, open: usize) -> Option<usize> {
    let mut depth = 0;
    for (i, t) in t.iter().enumerate().skip(open) {
        if t.text == "(" {
            depth += 1;
        } else if t.text == ")" {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

/// Whether one pair of parentheses encloses all of `t`.
fn wrapped(t: T) -> bool {
    t.len() > 1 && t[0].text == "(" && closing(t, 0) == Some(t.len() - 1)
}

fn is(t: T, i: usize, w: &str) -> bool {
    t.get(i).is_some_and(|t| t.is(w))
}

/// The first token from `from` on, outside parentheses, that is one of `words`.
fn top(t: T, from: usize, words: &[&str]) -> Option<usize> {
    let d = depths(t);
    (from..t.len()).find(|&i| d[i] == 0 && t[i].any(words))
}

fn statement(t: T) -> Option<Unsafe> {
    if t.is_empty() {
        return None;
    }
    if wrapped(t) {
        return statement(&t[1..t.len() - 1]);
    }
    if t[0].is("EXPLAIN") {
        return explained(t).and_then(statement);
    }
    let mut verb = 0;
    if t[0].is("WITH") {
        let end = top(t, 1, &["DELETE", "UPDATE", "SELECT", "INSERT", "MERGE", "VALUES", "TABLE"]);
        let mut i = 1;
        while i < end.unwrap_or(t.len()) {
            if t[i].text == "(" {
                let close = closing(t, i)?;
                if t[i - 1].any(&["AS", "MATERIALIZED"])
                    && let Some(u) = statement(&t[i + 1..close])
                {
                    return Some(u);
                }
                i = close;
            }
            i += 1;
        }
        verb = end?;
    }
    let over = |message, part: T| Some(Unsafe { message, from: part[0].from, to: part[part.len() - 1].to });
    match t[verb].upper.as_str() {
        _ if t[verb].kind != Kind::Word => None,
        "TRUNCATE" => over("Unsafe query: 'Truncate' statement clears all data in the table", t),
        "DROP" => {
            let i = verb + 1 + usize::from(t.get(verb + 1).is_some_and(|t| t.any(&["TEMPORARY", "TEMP"])));
            match t.get(i).filter(|t| t.kind == Kind::Word)?.upper.as_str() {
                "TABLE" => over("Unsafe query: 'Drop' statement deletes the table with all its data", t),
                "DATABASE" => over("Unsafe query: 'Drop' statement deletes the database with all its data", t),
                "SCHEMA" => over("Unsafe query: 'Drop' statement deletes the schema with all its objects", t),
                _ => None,
            }
        }
        "ALTER" if is(t, verb + 1, "TABLE") => over(alter(t)?, t),
        "MERGE" => {
            let (message, a, b) = merge(t)?;
            over(message, &t[a..b])
        }
        v @ ("DELETE" | "UPDATE") => {
            let delete = v == "DELETE";
            let Some(w) = top(t, verb + 1, &["WHERE"]) else {
                return over(if delete { "Unsafe query: 'Delete' statement without 'where' clears all data in the table" } else { "Unsafe query: 'Update' statement without 'where' updates all rows in the table" }, t);
            };
            let end = top(t, w + 1, &["RETURNING", "ORDER", "LIMIT", "OFFSET", "OPTION", "SETTINGS"]).unwrap_or(t.len());
            let cond = &t[w + 1..end];
            if cond.is_empty() || evaluate(cond) != Some(true) {
                return None;
            }
            over(if delete { "Unsafe query: 'Delete' statement clears all data in the table because 'where' condition is always true" } else { "Unsafe query: 'Update' statement updates all rows in the table because 'where' condition is always true" }, cond)
        }
        _ => None,
    }
}

/// The statement an `EXPLAIN ANALYZE` runs; a plain EXPLAIN only plans it.
fn explained(t: T) -> Option<T> {
    let (mut i, mut analyze) = (1, false);
    if t.get(1)?.text == "(" {
        let close = closing(t, 1)?;
        for o in commas(&t[2..close]) {
            if o.first().is_some_and(|t| t.any(&["ANALYZE", "ANALYSE"])) {
                analyze = o.get(1).is_none_or(|s| !matches!(s.upper.as_str(), "FALSE" | "OFF" | "0"));
            }
        }
        i = close + 1;
    }
    while t.get(i).is_some_and(|t| t.any(&["ANALYZE", "ANALYSE", "VERBOSE"])) {
        analyze |= !t[i].is("VERBOSE");
        i += 1;
    }
    (analyze && i < t.len()).then(|| &t[i..])
}

/// A MERGE whose ON is always true and that deletes or updates what matches.
fn merge(t: T) -> Option<(&'static str, usize, usize)> {
    let d = depths(t);
    let on = top(t, 0, &["ON"])?;
    let whens: Vec<usize> = (0..t.len()).filter(|&i| d[i] == 0 && t[i].is("WHEN")).collect();
    let first = *whens.first().filter(|w| **w > on + 1)?;
    if evaluate(&t[on + 1..first]) != Some(true) {
        return None;
    }
    let mut update = false;
    for (n, w) in whens.iter().enumerate() {
        let c = &t[w + 1..whens.get(n + 1).copied().unwrap_or(t.len())];
        let Some(then) = c.iter().position(|t| t.is("THEN")).filter(|_| is(c, 0, "MATCHED")) else { continue };
        if then > 1 && !(c[1].is("AND") && evaluate(&c[2..then]) == Some(true)) {
            continue;
        }
        if is(c, then + 1, "DELETE") {
            return Some(("Unsafe query: 'Merge' statement deletes all rows in the table because 'on' condition is always true", on + 1, first));
        }
        update |= is(c, then + 1, "UPDATE");
    }
    update.then_some(("Unsafe query: 'Merge' statement updates all rows in the table because 'on' condition is always true", on + 1, first))
}

fn alter(t: T) -> Option<&'static str> {
    let d = depths(t);
    for i in (0..t.len().saturating_sub(1)).filter(|&i| d[i] == 0) {
        let partition = t[i + 1].any(&["PARTITION", "SUBPARTITION"]);
        if t[i].is("TRUNCATE") && partition {
            return Some("Unsafe query: 'Alter' statement clears all data in a partition");
        }
        if !t[i].is("DROP") {
            continue;
        }
        if partition {
            return Some("Unsafe query: 'Alter' statement drops a partition with all its data");
        }
        if t[i + 1].is("SYSTEM") {
            return Some("Unsafe query: 'Alter' statement deletes the history of all rows");
        }
        const OTHER: &[&str] = &["CONSTRAINT", "INDEX", "KEY", "PRIMARY", "FOREIGN", "UNIQUE", "CHECK", "DEFAULT", "NOT", "IDENTITY", "EXPRESSION", "STORED", "PERIOD", "TRIGGER", "RULE", "PROJECTION", "STATISTICS"];
        if !t[i + 1].any(OTHER) {
            return Some("Unsafe query: 'Alter' statement drops a column with all its data");
        }
    }
    None
}

// ------------------------------------------------------ constant conditions

/// A condition's constant truth; `None` when it depends on the rows.
type Truth = Option<bool>;

#[derive(Clone, PartialEq, Debug)]
enum Value {
    Null,
    Int(i64),
    /// A decimal, as written.
    Dec(f64),
    Text(String),
    Bool(bool),
}

fn split<'a>(t: T<'a>, word: &str) -> Vec<T<'a>> {
    let d = depths(t);
    let (mut out, mut start, mut between) = (Vec::new(), 0, false);
    for i in 0..t.len() {
        if d[i] != 0 {
            continue;
        }
        if t[i].is("BETWEEN") {
            between = true;
        } else if t[i].is(word) {
            // The AND of a BETWEEN stays inside its term.
            if word == "AND" && std::mem::take(&mut between) {
                continue;
            }
            out.push(&t[start..i]);
            start = i + 1;
        }
    }
    out.push(&t[start..]);
    out
}

fn commas(t: T) -> Vec<T> {
    let d = depths(t);
    let (mut out, mut start) = (Vec::new(), 0);
    for i in 0..t.len() {
        if d[i] == 0 && t[i].text == "," {
            out.push(&t[start..i]);
            start = i + 1;
        }
    }
    out.push(&t[start..]);
    out
}

fn evaluate(t: T) -> Truth {
    let branches = split(t, "OR");
    if covers_null(&branches) {
        return Some(true);
    }
    let ors: Vec<Truth> = branches
        .into_iter()
        .map(|b| {
            let ands: Vec<Truth> = split(b, "AND").into_iter().map(term).collect();
            if ands.contains(&Some(false)) {
                Some(false)
            } else {
                ands.iter().all(|a| *a == Some(true)).then_some(true)
            }
        })
        .collect();
    if ors.contains(&Some(true)) {
        Some(true)
    } else {
        ors.iter().all(|o| *o == Some(false)).then_some(false)
    }
}

fn key(t: T) -> String {
    t.iter().map(|t| t.upper.as_str()).collect::<Vec<_>>().join(" ")
}

/// `e IS NULL OR e IS NOT NULL`: true for every row.
fn covers_null(b: &[T]) -> bool {
    let nulls: Vec<_> = b.iter().filter(|b| b.len() > 2 && b[b.len() - 1].is("NULL")).collect();
    let yes: Vec<String> = nulls.iter().filter(|b| b[b.len() - 2].is("IS")).map(|b| key(&b[..b.len() - 2])).collect();
    nulls.iter().any(|b| b.len() > 3 && b[b.len() - 2].is("NOT") && b[b.len() - 3].is("IS") && yes.contains(&key(&b[..b.len() - 3])))
}

/// Both are the same column expression, so `a = b` holds on every row where it is not NULL.
fn same(a: T, b: T) -> bool {
    !a.is_empty() && key(a) == key(b) && value(a).is_none() && !a.iter().enumerate().any(|(i, t)| t.is("SELECT") || t.text == "(" && i > 0 && a[i - 1].kind == Kind::Word)
}

fn number(s: &str) -> Option<Value> {
    if !s.contains(['.', 'e', 'E']) {
        return s.parse().ok().map(Value::Int);
    }
    let digits = s.split(['e', 'E']).next()?.trim_start_matches(['0', '.']).chars().filter(char::is_ascii_digit).count();
    s.parse().ok().filter(|_| digits <= 15).map(Value::Dec)
}

fn cast(v: Value, ty: T) -> Option<Value> {
    if v == Value::Null {
        return Some(v);
    }
    let [ty] = ty else { return None };
    let ok = match &v {
        Value::Int(_) => ty.any(&["INT", "INTEGER", "INT2", "INT4", "INT8", "SMALLINT", "BIGINT", "TINYINT", "MEDIUMINT", "SIGNED", "NUMERIC", "DECIMAL", "DEC"]),
        Value::Text(_) => ty.any(&["TEXT", "VARCHAR", "NVARCHAR", "STRING"]),
        Value::Bool(_) => ty.any(&["BOOLEAN", "BOOL"]),
        _ => false,
    };
    ok.then_some(v)
}

/// The value of a constant expression.
fn value(t: T) -> Option<Value> {
    if wrapped(t) {
        return value(&t[1..t.len() - 1]);
    }
    if let [t] = t {
        return match t.kind {
            Kind::Number => number(&t.text),
            Kind::Str if !t.text.contains('\\') => {
                let s = t.text.strip_prefix(['e', 'E']).unwrap_or(&t.text);
                Some(Value::Text(s.strip_prefix('\'')?.strip_suffix('\'')?.replace("''", "'")))
            }
            Kind::Word => match t.upper.as_str() {
                "NULL" => Some(Value::Null),
                "TRUE" => Some(Value::Bool(true)),
                "FALSE" => Some(Value::Bool(false)),
                _ => None,
            },
            _ => None,
        };
    }
    if let [n, s] = t
        && n.is("N")
        && s.kind == Kind::Str
        && n.to == s.from
    {
        return value(&t[1..]);
    }
    let first = t.first()?;
    let d = depths(t);
    for ops in [&["+", "-"][..], &["*", "/", "%"]] {
        // The rightmost operator splits first: left-associative.
        for i in (1..t.len()).rev() {
            let operand = t[i - 1].text == ")" || !matches!(t[i - 1].kind, Kind::Punct | Kind::Param);
            if d[i] != 0 || t[i].kind != Kind::Punct || !ops.contains(&t[i].text.as_str()) || !operand {
                continue;
            }
            return match (value(&t[..i])?, value(&t[i + 1..])?) {
                (Value::Null, _) | (_, Value::Null) => Some(Value::Null),
                (Value::Int(a), Value::Int(b)) => match t[i].text.as_str() {
                    "+" => a.checked_add(b),
                    "-" => a.checked_sub(b),
                    "*" => a.checked_mul(b),
                    // Integer division truncates in some dialects: only exact quotients are certain.
                    "/" => (b != 0 && a.checked_rem(b) == Some(0)).then(|| a / b),
                    _ => a.checked_rem(b),
                }
                .map(Value::Int),
                _ => None,
            };
        }
    }
    if first.is("CAST") && wrapped(&t[1..]) {
        let inner = &t[2..t.len() - 1];
        let at = top(inner, 1, &["AS"])?;
        return cast(value(&inner[..at])?, &inner[at + 1..]);
    }
    if let Some(i) = (1..t.len()).rev().find(|&i| d[i] == 0 && t[i].text == "::") {
        return cast(value(&t[..i])?, &t[i + 1..]);
    }
    if matches!(first.text.as_str(), "-" | "+") {
        let neg = first.text == "-";
        return Some(match value(&t[1..])? {
            Value::Int(n) if neg => Value::Int(n.checked_neg()?),
            Value::Dec(n) if neg => Value::Dec(-n),
            v @ (Value::Int(_) | Value::Dec(_) | Value::Null) => v,
            _ => return None,
        });
    }
    None
}

/// The order of two constants; `None` when a server may see it differently.
fn compare(a: &Value, b: &Value, equality: bool) -> Option<std::cmp::Ordering> {
    use std::cmp::Ordering;
    match (a, b) {
        (Value::Int(a), Value::Int(b)) => Some(a.cmp(b)),
        (Value::Dec(a), Value::Dec(b)) => a.partial_cmp(b),
        (Value::Int(a), Value::Dec(b)) => (*a as f64).partial_cmp(b),
        (Value::Dec(a), Value::Int(b)) => a.partial_cmp(&(*b as f64)),
        (Value::Bool(a), Value::Bool(b)) => Some(a.cmp(b)),
        (Value::Text(a), Value::Text(b)) if a == b => Some(Ordering::Equal),
        // Collations order and equate the others differently.
        (Value::Text(a), Value::Text(b)) => (equality && a.to_lowercase() != b.to_lowercase()).then_some(Ordering::Greater),
        _ => None,
    }
}

fn null_safe(a: Option<Value>, b: Option<Value>) -> Truth {
    let (a, b) = (a?, b?);
    if a == Value::Null || b == Value::Null {
        return Some(a == b);
    }
    compare(&a, &b, true).map(|o| o.is_eq())
}

fn like(s: &[char], p: &[char]) -> bool {
    match p.split_first() {
        None => s.is_empty(),
        Some(('%', rest)) => (0..=s.len()).any(|i| like(&s[i..], rest)),
        Some((c, rest)) => s.split_first().is_some_and(|(x, s)| (*c == '_' || c == x) && like(s, rest)),
    }
}

fn term(t: T) -> Truth {
    let first = t.first()?;
    if first.is("NOT") {
        return term(&t[1..]).map(|v| !v);
    }
    if wrapped(t) {
        return evaluate(&t[1..t.len() - 1]);
    }
    // A SELECT without a source always has a row.
    if first.is("EXISTS") && wrapped(&t[1..]) {
        let inner = &t[2..t.len() - 1];
        let data = top(inner, 0, &["FROM", "WHERE", "HAVING", "LIMIT", "OFFSET", "FETCH", "GROUP", "UNION", "INTERSECT", "EXCEPT"]);
        return (is(inner, 0, "SELECT") && data.is_none()).then_some(true);
    }
    let at = |w: &str| top(t, 1, &[w]);
    let negated = |i: usize| t[i - 1].is("NOT");
    if let Some(i) = at("IS") {
        let not = is(t, i + 1, "NOT");
        let (left, rest) = (&t[..i], &t[i + 1 + usize::from(not)..]);
        if is(rest, 0, "DISTINCT") && is(rest, 1, "FROM") {
            let right = &rest[2..];
            return if same(left, right) { Some(not) } else { null_safe(value(left), value(right)).map(|e| e == not) };
        }
        let [what] = rest else { return None };
        return match what.upper.as_str() {
            "NULL" => value(left).map(|v| (v == Value::Null) != not),
            w @ ("TRUE" | "FALSE" | "UNKNOWN") => term(left).map(|v| (w != "UNKNOWN" && v == (w == "TRUE")) != not),
            _ => None,
        };
    }
    if let Some(i) = at("BETWEEN") {
        let not = negated(i);
        let and = top(t, i + 1, &["AND"])?;
        let (v, lo, hi) = (&t[..i - usize::from(not)], &t[i + 1..and], &t[and + 1..]);
        if same(v, lo) && same(v, hi) {
            return Some(!not);
        }
        let v = value(v)?;
        let inside = compare(&v, &value(lo)?, false)?.is_ge() && compare(&v, &value(hi)?, false)?.is_le();
        return Some(inside != not);
    }
    if let Some(i) = at("IN") {
        let not = negated(i);
        let list = &t[i + 1..];
        if !wrapped(list) || list[1].is("SELECT") {
            return None;
        }
        let v = value(&t[..i - usize::from(not)]).filter(|v| *v != Value::Null)?;
        let items = commas(&list[1..list.len() - 1]).into_iter().map(value).collect::<Option<Vec<_>>>()?;
        let order: Vec<_> = items.iter().map(|x| compare(&v, x, true)).collect();
        if order.iter().flatten().any(|o| o.is_eq()) {
            return Some(!not);
        }
        // A NULL item leaves a miss unknown.
        return order.iter().all(Option::is_some).then_some(not);
    }
    if let Some(i) = at("LIKE").or_else(|| at("ILIKE")) {
        if at("ESCAPE").is_some() {
            return None;
        }
        let not = negated(i);
        let (Value::Text(v), Value::Text(p)) = (value(&t[..i - usize::from(not)])?, value(&t[i + 1..])?) else { return None };
        // More wildcards than any real pattern has could take forever to match.
        if p.matches('%').count() > 4 {
            return None;
        }
        let chars = |s: &str| s.chars().collect::<Vec<_>>();
        let any = like(&chars(&v.to_lowercase()), &chars(&p.to_lowercase()));
        // Case sensitivity is the collation's: only agreeing answers are certain.
        return (t[i].is("ILIKE") || like(&chars(&v), &chars(&p)) == any).then_some(any != not);
    }
    let d = depths(t);
    if let Some(i) = (1..t.len()).find(|&i| d[i] == 0 && t[i].kind == Kind::Punct && matches!(t[i].text.as_str(), "=" | "<>" | "!=" | "<" | ">" | "<=" | ">=")) {
        // MySQL's null-safe `<=>` lexes as `<=` `>`.
        if t[i].text == "<=" && t.get(i + 1).is_some_and(|n| n.text == ">" && n.from == t[i].to) {
            let (a, b) = (&t[..i], &t[i + 2..]);
            return if same(a, b) { Some(true) } else { null_safe(value(a), value(b)) };
        }
        let (a, b, op) = (&t[..i], &t[i + 1..], t[i].text.as_str());
        let holds = |o: std::cmp::Ordering| match op {
            "=" => o.is_eq(),
            "<>" | "!=" => o.is_ne(),
            "<" => o.is_lt(),
            ">" => o.is_gt(),
            "<=" => o.is_le(),
            _ => o.is_ge(),
        };
        if let (Some(a), Some(b)) = (value(a), value(b)) {
            return compare(&a, &b, matches!(op, "=" | "<>" | "!=")).map(holds);
        }
        return same(a, b).then(|| holds(std::cmp::Ordering::Equal));
    }
    match value(t)? {
        Value::Int(n) => Some(n != 0),
        Value::Dec(n) => Some(n != 0.0),
        Value::Bool(b) => Some(b),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_wipes_a_table() {
        for sql in [
            "DELETE FROM t",
            "update t set a = 1",
            "delete from t where 1=1",
            "delete from t where (2 > 1) and 'a' = 'a'",
            "delete from t where id = id",
            "delete from t where a is null or a is not null",
            "update t set a = 1 where 1 + 1 = 2 returning *",
            "with x as (delete from t returning *) select * from x",
            "with x as (select 1) delete from t",
            "explain analyze delete from t",
            "explain (analyze, buffers) delete from t",
            "(delete from t)",
            "truncate t",
            "drop table if exists t",
            "drop temporary table t",
            "alter table t drop column a",
            "alter table t drop a",
            "alter table t truncate partition p",
            "merge into t using s on 1=1 when matched then delete",
            "delete from t where 5 between 1 and 9",
            "delete from t where 1 in (3, 1)",
            "delete from t where 'abc' like 'a%'",
            "delete from t where not false",
            "delete from t where exists (select 1)",
            "delete from t where 1::int = 1",
        ] {
            assert!(check(sql, DbDriver::Postgres).is_some(), "{sql}");
        }
    }

    #[test]
    fn leaves_the_others_alone() {
        for sql in [
            "select * from t",
            "delete from t where id = 3",
            "delete from t where 1=1 and id = 3",
            "delete from t where 1=0",
            "delete from t where random() = random()",
            "delete from t where null = null",
            "delete from t where 0.1 + 0.2 = 0.3",
            "delete from t where",
            "explain delete from t",
            "explain (analyze false) delete from t",
            "alter table t drop constraint c",
            "drop index i",
            "select 'delete from t'",
            "insert into t values (1)",
            "with x as (select 1) update t set a = 1 where id = 2",
            "delete from t where 'a' = 'A'",
            "delete from t where id in (select id from s)",
        ] {
            assert_eq!(check(sql, DbDriver::Postgres), None, "{sql}");
        }
        let u = check("delete from t where 1=1 limit 3", DbDriver::Mysql).unwrap();
        assert_eq!((u.from, u.to), (20, 23));
    }
}
