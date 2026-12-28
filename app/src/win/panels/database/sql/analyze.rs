//! What SQL completion sees at the caret: the statement and query block around it, the tables
//! in reach (FROM / JOIN items with aliases, CTEs, derived tables, enclosing queries) and what
//! may follow. Purely lexical, so it works on half-typed statements.

use super::lex::{Kind, Lexed, Token, word_part};
use super::vocab::{clause_word, reserved};
use ide_db::DbDriver as D;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Table,
    Cte,
    Derived,
}

#[derive(Clone, PartialEq, Debug)]
pub struct TableRef {
    pub schema: Option<String>,
    pub name: String,
    pub alias: Option<String>,
    pub kind: Source,
    /// Columns known from the query text (CTEs, derived tables).
    pub columns: Option<Vec<String>>,
    pub from: usize,
    /// 0: the caret's query block; 1 and up: enclosing blocks.
    pub depth: usize,
    /// Introduced by JOIN, so ON may follow.
    pub join: bool,
}

impl TableRef {
    /// How its columns are qualified.
    pub fn owner(&self) -> &str {
        self.alias.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Clause {
    Select,
    From,
    Where,
    Group,
    Order,
    Having,
    Limit,
    Set,
    Values,
    On,
    Returning,
    Other,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Context {
    /// Inside a string or comment, or where a new name goes.
    None,
    Statement,
    Table { join: bool },
    /// Right after a FROM / JOIN item: an alias, JOIN, WHERE…
    AfterTable(TableRef),
    Column(Clause),
    JoinCondition(TableRef),
    InsertColumns(TableRef),
    AfterInsertColumns,
}

pub struct Analysis {
    pub context: Context,
    /// Names before the caret word: `s.t.na|` gives `[s, t]`.
    pub qualifier: Vec<String>,
    pub prefix: String,
    /// Tables in reach, innermost block first.
    pub refs: Vec<TableRef>,
    pub ctes: Vec<TableRef>,
    pub verb: String,
    /// Where `FROM t` goes for a SELECT without one.
    pub from_insert: Option<usize>,
    /// The statement's keywords are in lower case.
    pub lower: bool,
    /// The token before the caret word and its qualifier, upper-cased.
    pub previous: String,
}

const INTRO: &[&str] = &["FROM", "JOIN", "UPDATE", "INTO", "TABLE", "TRUNCATE", "DESCRIBE", "STRAIGHT_JOIN"];
const JOINS: &[&str] = &["JOIN", "STRAIGHT_JOIN"];
const SET_OPS: &[&str] = &["UNION", "INTERSECT", "EXCEPT"];

fn clause_of(t: &Token, d: D) -> Option<Clause> {
    if t.kind != Kind::Word {
        return None;
    }
    Some(match t.upper.as_str() {
        "SELECT" => Clause::Select,
        "FROM" | "JOIN" | "STRAIGHT_JOIN" => Clause::From,
        "WHERE" => Clause::Where,
        "GROUP" => Clause::Group,
        "ORDER" => Clause::Order,
        "HAVING" => Clause::Having,
        "QUALIFY" if d == D::Snowflake => Clause::Having,
        "LIMIT" | "OFFSET" => Clause::Limit,
        "SET" => Clause::Set,
        "VALUES" => Clause::Values,
        "ON" | "USING" => Clause::On,
        "RETURNING" => Clause::Returning,
        "WINDOW" => Clause::Other,
        _ => return None,
    })
}

pub fn same_name(d: D, a: &str, b: &str) -> bool {
    if d == D::Clickhouse { a == b } else { a.to_lowercase() == b.to_lowercase() }
}

/// A statement's tokens with their bracket structure.
struct St<'a> {
    t: &'a [Token],
    d: D,
    /// `(` to its `)`, or the token count when unclosed.
    close: HashMap<usize, usize>,
    /// The innermost `(` around each token, -1 at the top.
    parent: Vec<isize>,
}

impl St<'_> {
    fn is(&self, i: usize, w: &[&str]) -> bool {
        self.t.get(i).is_some_and(|t| t.any(w))
    }
    fn p(&self, i: usize, p: &str) -> bool {
        self.t.get(i).is_some_and(|t| t.p(p))
    }
    fn ident(&self, i: usize) -> bool {
        self.t.get(i).is_some_and(|t| t.kind == Kind::Quoted || t.kind == Kind::Word && !clause_word(&t.upper))
    }
    fn named(&self, i: usize) -> bool {
        self.t.get(i).is_some_and(|t| matches!(t.kind, Kind::Word | Kind::Quoted))
    }
    /// Indices in `a..b` directly inside group `g`.
    fn level(&self, g: isize, a: usize, b: usize) -> impl DoubleEndedIterator<Item = usize> + '_ {
        (a..b.min(self.t.len())).filter(move |&i| self.parent[i] == g)
    }
    fn end(&self, g: isize) -> usize {
        if g < 0 { self.t.len() } else { self.close.get(&(g as usize)).copied().unwrap_or(self.t.len()) }
    }

    /// Block `g` cut to the UNION / INTERSECT / EXCEPT branch around token `caret`.
    fn block(&self, g: isize, caret: usize) -> (usize, usize) {
        let (mut a, end) = ((g + 1) as usize, self.end(g));
        for i in self.level(g, a, end).filter(|&i| self.is(i, SET_OPS)) {
            if i >= caret {
                return (a, i);
            }
            a = i + 1;
        }
        (a, end)
    }

    /// The last clause keyword of the block before the caret.
    fn clause(&self, block: isize, innermost: isize, caret: usize) -> Clause {
        // Inside a function call or an IN list, the clause around it.
        let limit = if innermost > block { innermost as usize } else { caret };
        let mut c = Clause::Other;
        for i in self.level(block, (block + 1) as usize, limit) {
            if self.is(i, SET_OPS) {
                c = Clause::Other;
            }
            c = clause_of(&self.t[i], self.d).unwrap_or(c);
        }
        c
    }

    fn alias(&self, k: usize, b: usize) -> Option<(String, usize)> {
        let named = self.is(k, &["AS"]);
        let j = k + usize::from(named);
        let t = self.t.get(j).filter(|_| j < b)?;
        (t.kind == Kind::Quoted || t.kind == Kind::Word && !clause_word(&t.upper) && (named || !reserved(&t.text, self.d))).then(|| (t.name(), j))
    }

    /// Output column names of the query in group `g`: aliases and plain columns.
    fn outputs(&self, g: usize, b: usize) -> Vec<String> {
        let level: Vec<usize> = self.level(g as isize, g + 1, b).collect();
        let Some(select) = level.iter().position(|&i| self.is(i, &["SELECT"])) else { return Vec::new() };
        let mut out = Vec::new();
        let mut item: Vec<usize> = Vec::new();
        let flush = |item: &mut Vec<usize>, out: &mut Vec<String>| {
            if let Some(&l) = item.last()
                && self.named(l)
                && !self.is(l, &["DISTINCT", "END"])
            {
                let prev = item.len().checked_sub(2).map(|k| item[k]);
                if prev.is_none_or(|p| self.p(p, ".") || self.p(p, ")") || self.named(p)) {
                    out.push(self.t[l].name());
                }
            }
            item.clear();
        };
        for &i in &level[select + 1..] {
            if self.is(i, &["FROM", "WHERE", "GROUP", "ORDER", "LIMIT"]) || self.is(i, SET_OPS) {
                break;
            }
            if item.is_empty() && self.is(i, &["DISTINCT", "ALL"]) {
                continue;
            }
            if self.p(i, ",") { flush(&mut item, &mut out) } else { item.push(i) }
        }
        flush(&mut item, &mut out);
        out
    }

    fn ctes(&self) -> (Vec<TableRef>, usize) {
        let (mut out, mut body) = (Vec::new(), 0);
        if !self.is(0, &["WITH"]) {
            return (out, body);
        }
        let mut i = 1 + usize::from(self.is(1, &["RECURSIVE"]));
        while self.ident(i) {
            let name = &self.t[i];
            i += 1;
            let mut columns = None;
            if self.p(i, "(") {
                let c = self.end(i as isize);
                columns = Some(self.level(i as isize, i + 1, c).filter(|&j| self.ident(j)).map(|j| self.t[j].name()).collect());
                i = c + 1;
            }
            if !self.is(i, &["AS"]) {
                break;
            }
            i += 1;
            while self.is(i, &["NOT", "MATERIALIZED"]) {
                i += 1;
            }
            if !self.p(i, "(") {
                break;
            }
            let c = self.end(i as isize);
            let columns = columns.or_else(|| Some(self.outputs(i, c)));
            out.push(TableRef { schema: None, name: name.name(), alias: None, kind: Source::Cte, columns, from: name.from, depth: 0, join: false });
            i = c + 1;
            body = i;
            if !self.p(i, ",") {
                break;
            }
            i += 1;
        }
        (out, body)
    }

    /// The table that token `j` starts, with the index of its last token.
    fn table(&self, mut j: usize, b: usize, join: bool, into: bool, ctes: &[TableRef], depth: usize) -> Option<(TableRef, usize)> {
        while self.is(j, &["LATERAL", "ONLY"]) {
            j += 1;
        }
        if j >= b {
            return None;
        }
        if self.p(j, "(") {
            let c = self.end(j as isize);
            let (name, end) = self.alias(c + 1, b)?;
            let from = self.t[end].from;
            return Some((TableRef { schema: None, name: name.clone(), alias: Some(name), kind: Source::Derived, columns: Some(self.outputs(j, c)), from, depth, join }, end));
        }
        if !self.ident(j) {
            return None;
        }
        let mut last = j;
        while self.p(last + 1, ".") && self.named(last + 2) {
            last += 2;
        }
        let mut end = last;
        if self.p(last + 1, "(") && !into {
            // A table function: `generate_series(1, 3) g`.
            end = self.end(last as isize + 1).min(self.t.len() - 1);
        }
        let name = self.t[last].name();
        let schema = (last > j).then(|| self.t[last - 2].name());
        let alias = self.alias(end + 1, b);
        let cte = ctes.iter().find(|c| schema.is_none() && same_name(self.d, &c.name, &name));
        let r = TableRef {
            schema,
            name,
            alias: alias.as_ref().map(|a| a.0.clone()),
            kind: if cte.is_some() { Source::Cte } else { Source::Table },
            columns: cte.and_then(|c| c.columns.clone()),
            from: self.t[last].from,
            depth,
            join,
        };
        Some((r, alias.map_or(end, |a| a.1)))
    }

    fn refs(&self, g: isize, (a, b): (usize, usize), ctes: &[TableRef], depth: usize) -> Vec<(TableRef, usize)> {
        let mut out = Vec::new();
        let mut clause = Clause::Other;
        for i in self.level(g, a, b) {
            if self.is(i, INTRO) && !self.is(i, &["TABLE"]) {
                clause = Clause::From;
                out.extend(self.table(i + 1, b, self.is(i, JOINS), self.is(i, &["INTO"]), ctes, depth));
            } else if self.p(i, ",") {
                if clause == Clause::From {
                    out.extend(self.table(i + 1, b, false, false, ctes, depth));
                }
            } else {
                clause = clause_of(&self.t[i], self.d).unwrap_or(clause);
            }
        }
        out
    }

    /// The target of an INSERT whose column list opens at `open`.
    fn insert(&self, open: isize, ends: &HashMap<usize, TableRef>) -> Option<TableRef> {
        let open = usize::try_from(open).ok().filter(|&o| o > 0)?;
        let r = ends.get(&(open - 1))?;
        for i in (0..open).rev() {
            if self.is(i, &["INTO"]) {
                return (self.parent[i] == self.parent[open]).then(|| r.clone());
            }
            if self.t[i].kind == Kind::Word && clause_word(&self.t[i].upper) {
                return None;
            }
        }
        None
    }

    fn from_insert(&self, block: isize, pos: usize) -> Option<usize> {
        let end = self.end(block);
        let level: Vec<usize> = self.level(block, (block + 1) as usize, end).collect();
        if !self.is(*level.first()?, &["SELECT"]) || level[1..].iter().any(|&i| self.is(i, SET_OPS) || self.is(i, &["INTO"]) || clause_of(&self.t[i], self.d).is_some()) {
            return None;
        }
        Some(pos.max(self.t[end - 1].to))
    }
}

pub fn analyze(text: &[char], pos: usize, d: D, lexed: &Lexed) -> Analysis {
    let mut start = pos;
    while start > 0 && pos - start < 256 && word_part(text[start - 1]) {
        start -= 1;
    }
    let prefix: String = text[start..pos].iter().collect();
    // The statement around the caret.
    let all = &lexed.tokens;
    let (mut a, mut b) = (0, all.len());
    for (i, t) in all.iter().enumerate() {
        if t.p(";") {
            if t.to > start {
                b = i;
                break;
            }
            a = i + 1;
        }
    }
    let t = &all[a..b];
    let mut st = St { t, d, close: HashMap::new(), parent: Vec::with_capacity(t.len()) };
    let mut stack: Vec<usize> = Vec::new();
    for (i, tok) in t.iter().enumerate() {
        if tok.p(")")
            && let Some(o) = stack.pop()
        {
            st.close.insert(o, i);
        }
        st.parent.push(stack.last().map_or(-1, |&o| o as isize));
        if tok.p("(") {
            stack.push(i);
        }
    }
    // Tokens before the caret word.
    let nb = t.partition_point(|t| t.to <= start);
    let mut open: Vec<usize> = Vec::new();
    for i in 0..nb {
        if st.p(i, "(") {
            open.push(i);
        } else if st.p(i, ")") {
            open.pop();
        }
    }
    let innermost = open.last().map_or(-1, |&o| o as isize);
    let mut blocks: Vec<isize> = open.iter().rev().filter(|&&o| st.is(o + 1, &["SELECT", "WITH", "VALUES", "TABLE"])).map(|&o| o as isize).collect();
    blocks.push(-1);
    let block = blocks[0];
    let (ctes, _) = st.ctes();
    let mut refs = Vec::new();
    let mut ends = HashMap::new();
    for (depth, &g) in blocks.iter().enumerate() {
        let caret = if depth == 0 { nb } else { blocks[depth - 1] as usize };
        for (r, end) in st.refs(g, st.block(g, caret), &ctes, depth) {
            if depth == 0 {
                ends.insert(end, r.clone());
            }
            refs.push(r);
        }
    }
    let mut qualifier = Vec::new();
    let mut k = nb;
    while k >= 2 && st.p(k - 1, ".") && st.named(k - 2) && t[k - 1].to == if k < nb { t[k].from } else { start } {
        qualifier.insert(0, t[k - 2].name());
        k -= 2;
    }
    let clause = st.clause(block, innermost, nb);
    let context = if lexed.in_literal(pos) {
        Context::None
    } else if k == 0 {
        if qualifier.is_empty() { Context::Statement } else { Context::Column(Clause::Other) }
    } else {
        let (i, p) = (k - 1, &t[k - 1]);
        let before = |w: &[&str]| i > 0 && st.is(i - 1, w);
        let variant = d == D::Snowflake && p.p(":") && p.to == if k < nb { t[k].from } else { start };
        if p.any(INTRO) && !(p.is("TABLE") && st.t[0].upper != "TABLE" && !before(&["ALTER", "DROP", "TRUNCATE", "LOCK"])) {
            Context::Table { join: p.any(JOINS) }
        } else if p.any(&["LATERAL", "ONLY"]) && before(&["JOIN", "FROM"]) {
            Context::Table { join: before(&["JOIN"]) }
        } else if p.p(",") && clause == Clause::From && st.parent[i] == block {
            Context::Table { join: false }
        } else if p.is("AS") || p.p("::") || variant {
            Context::None
        } else if let Some(r) = ends.get(&i).filter(|_| qualifier.is_empty() && matches!(clause, Clause::From | Clause::Other)) {
            Context::AfterTable(r.clone())
        } else if p.is("ON") || clause == Clause::On && p.any(&["AND", "OR"]) {
            match refs.iter().rfind(|r| r.depth == 0 && r.from < p.from) {
                Some(r) => Context::JoinCondition(r.clone()),
                None => Context::Column(Clause::On),
            }
        } else if let Some(r) = st.insert(innermost, &ends).filter(|_| p.p("(") || p.p(",")) {
            Context::InsertColumns(r)
        } else if p.p(")") && st.close.iter().find(|(_, c)| **c == i).is_some_and(|(o, _)| st.insert(*o as isize, &ends).is_some()) {
            Context::AfterInsertColumns
        } else {
            Context::Column(clause)
        }
    };
    let keyword = t.iter().find(|t| t.kind == Kind::Word && clause_word(&t.upper));
    Analysis {
        context,
        prefix,
        verb: t.first().filter(|t| t.kind == Kind::Word).map(|t| t.upper.clone()).unwrap_or_default(),
        from_insert: st.from_insert(block, pos),
        lower: keyword.is_some_and(|t| t.text == t.text.to_lowercase()),
        previous: k.checked_sub(1).map(|i| t[i].upper.clone()).unwrap_or_default(),
        qualifier,
        refs,
        ctes,
    }
}
