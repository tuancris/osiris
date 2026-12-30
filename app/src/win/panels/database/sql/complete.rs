//! SQL completion candidates: what fits the caret context, from the analysed statement and the
//! data source's model. Tables after FROM / JOIN (with whole join clauses from foreign keys),
//! columns of the tables in reach, join conditions after ON, functions and keywords.

use super::analyze::{Analysis, Clause, Context, Source, TableRef, same_name};
use super::vocab::{Function, functions, reserved, starters, types};
use ide_db::{CompletionModel, CompletionTable, DbDriver as D, ForeignKey};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Table,
    View,
    Column,
    PrimaryKey,
    ForeignKey,
    /// Several columns at once (`id, email, name`).
    Columns,
    Keyword,
    Function,
    Schema,
    Alias,
    Join,
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub label: String,
    pub kind: Kind,
    /// Grey text after the label: the owner, a signature.
    pub tail: String,
    /// At the right: the column type.
    pub ty: String,
    /// Inserted instead of `label`; `$0` marks the caret of a snippet.
    pub insert: Option<String>,
    pub snippet: bool,
    pub boost: i32,
    /// `FROM <this>` goes to the end of a SELECT without one.
    pub add_from: Option<String>,
    /// Completion opens again after inserting (`schema.`).
    pub again: bool,
    pub doc: String,
}

impl Candidate {
    fn new(label: impl Into<String>, kind: Kind, boost: i32) -> Self {
        Candidate { label: label.into(), kind, tail: String::new(), ty: String::new(), insert: None, snippet: false, boost, add_from: None, again: false, doc: String::new() }
    }
}

const MAX_ALL_COLUMNS: usize = 3000;

/// `name`, quoted when the dialect needs it (case, characters, reserved words).
pub fn quote(name: &str, d: D) -> String {
    let mut c = name.chars();
    let start = |c: char| match d {
        D::Postgres => c.is_ascii_lowercase() || c == '_',
        D::Oracle | D::Snowflake => c.is_ascii_uppercase() || c == '_',
        _ => c.is_ascii_alphabetic() || c == '_',
    };
    let part = |c: char| start(c) || c.is_ascii_digit() || c == '$' && d != D::Clickhouse;
    if c.next().is_some_and(start) && c.all(part) && !reserved(name, d) {
        return name.to_owned();
    }
    match d {
        D::Clickhouse => format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\"")),
        D::Mysql => format!("`{}`", name.replace('`', "``")),
        _ => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

/// A short alias for `table` not in `taken`: `order_items` gives `oi`, `users` gives `u`.
pub fn alias_for(table: &str, taken: &HashSet<String>, d: D) -> String {
    let mut base = String::new();
    let mut prev = '_';
    for c in table.chars() {
        let word = prev.is_whitespace() || "_.$-".contains(prev) || prev.is_ascii_lowercase() && c.is_ascii_uppercase();
        if word && c.is_ascii_alphanumeric() {
            base.push(c.to_ascii_lowercase());
        }
        prev = c;
    }
    if base.is_empty() || base.starts_with(|c: char| c.is_ascii_digit()) {
        base.insert(0, 't');
    }
    if reserved(&base, d) {
        base.push('1');
    }
    let mut a = base.clone();
    let mut n = 1;
    while taken.contains(&a) {
        a = format!("{base}{n}");
        n += 1;
    }
    a
}

/// What a column candidate needs to know about a column.
struct Col<'a> {
    name: &'a str,
    ty: &'a str,
    not_null: bool,
    pk: bool,
    default: bool,
    comment: &'a str,
}

struct Cx<'a> {
    m: &'a CompletionModel,
    /// The schema plain names are in.
    home: &'a str,
    a: &'a Analysis,
    d: D,
    lower: bool,
    lower_names: bool,
    out: Vec<Candidate>,
}

impl<'a> Cx<'a> {
    fn eq(&self, a: &str, b: &str) -> bool {
        same_name(self.d, a, b)
    }
    fn kw(&self, k: &str) -> String {
        if self.lower { k.to_lowercase() } else { k.to_owned() }
    }
    /// A name as it is written here. Snowflake folds plain names to upper case, so one may
    /// stay in the lower case it is typed in.
    fn q(&self, n: &str) -> String {
        let t = quote(n, self.d);
        if self.lower_names && t == n { n.to_lowercase() } else { t }
    }
    fn local(&self, schema: &str) -> bool {
        self.d == D::Sqlite || self.eq(schema, self.home)
    }
    fn table_text(&self, schema: &str, name: &str) -> String {
        if self.local(schema) { self.q(name) } else { format!("{}.{}", self.q(schema), self.q(name)) }
    }
    fn find(&self, schema: Option<&str>, name: &str) -> Option<&'a CompletionTable> {
        let named = || self.m.tables.iter().filter(|t| self.eq(&t.name, name));
        match schema {
            Some(s) => named().find(|t| self.eq(&t.schema, s)),
            None => named().find(|t| self.eq(&t.schema, self.home)).or_else(|| named().next()),
        }
    }
    fn table_of(&self, r: &TableRef) -> Option<&'a CompletionTable> {
        (r.kind == Source::Table).then(|| self.find(r.schema.as_deref(), &r.name)).flatten()
    }
    fn columns<'b>(&self, r: &'b TableRef) -> Vec<Col<'b>>
    where
        'a: 'b,
    {
        match &r.columns {
            Some(c) => c.iter().map(|n| Col { name: n, ty: "", not_null: false, pk: false, default: false, comment: "" }).collect(),
            None => self.table_of(r).map(cols).unwrap_or_default(),
        }
    }
    /// Shown after a column: the alias, else the table with its schema.
    fn owner(&self, r: &TableRef) -> String {
        match self.table_of(r).filter(|t| r.alias.is_none() && !t.schema.is_empty()) {
            Some(t) => format!("{}.{}", t.schema, t.name),
            None => r.owner().to_owned(),
        }
    }
    fn keywords<'k>(&mut self, list: impl IntoIterator<Item = &'k str>, boost: i32) {
        for k in list {
            let label = self.kw(k);
            self.out.push(Candidate::new(label, Kind::Keyword, boost));
        }
    }
    fn is_fk(&self, t: &CompletionTable, c: &str) -> bool {
        self.m.foreign_keys.iter().any(|k| k.schema == t.schema && k.table == t.name && k.columns.iter().any(|x| x == c))
    }
    fn column(&self, c: &Col, owner: &str, t: Option<&CompletionTable>, boost: i32, insert: Option<String>) -> Candidate {
        let kind = if c.pk {
            Kind::PrimaryKey
        } else if t.is_some_and(|t| self.is_fk(t, c.name)) {
            Kind::ForeignKey
        } else {
            Kind::Column
        };
        let mut doc = String::new();
        if !c.ty.is_empty() {
            doc = format!("{owner}.{} {}{}{}", c.name, c.ty, if c.not_null { " NOT NULL" } else { "" }, if c.pk { " PRIMARY KEY" } else { "" });
            if !c.comment.is_empty() {
                doc = format!("{doc}\n{}", c.comment);
            }
        }
        Candidate { tail: format!("({owner})"), ty: c.ty.to_uppercase(), insert: insert.or_else(|| Some(self.q(c.name))), doc, ..Candidate::new(c.name, kind, boost) }
    }
    fn all_columns(&self, r: &TableRef, names: &[&str], boost: i32, qualify: bool) -> Candidate {
        let own = self.q(r.owner());
        let text: Vec<String> = names.iter().map(|n| if qualify { format!("{own}.{}", self.q(n)) } else { self.q(n) }).collect();
        Candidate { tail: format!("({})", self.owner(r)), insert: Some(text.join(", ")), ..Candidate::new(names.join(", "), Kind::Columns, boost) }
    }
    fn table(&self, t: &CompletionTable, boost: i32, insert: String) -> Candidate {
        let kind = if t.kind == ide_db::DbTableKind::Table { Kind::Table } else { Kind::View };
        let tail = if t.schema.is_empty() { String::new() } else { format!("({})", t.schema) };
        Candidate { tail, insert: Some(insert), doc: table_doc(t), ..Candidate::new(t.name.as_str(), kind, boost) }
    }
    fn function(&mut self, f: &Function, boost: i32) {
        let name = if self.lower || self.d == D::Clickhouse { f.name.to_owned() } else { f.name.to_uppercase() };
        let insert = if f.params.is_empty() { format!("{name}()$0") } else { format!("{name}($0)") };
        self.out.push(Candidate { tail: format!("({})", f.params), ty: f.returns.to_uppercase(), insert: Some(insert), snippet: true, ..Candidate::new(name, Kind::Function, boost) });
    }

    fn qualified(&mut self, in_table: bool) {
        let a = self.a;
        let q = &a.qualifier;
        if let [first] = q.as_slice() {
            if !in_table && let Some(r) = a.refs.iter().find(|r| self.eq(r.owner(), first)) {
                let t = self.table_of(r);
                self.out = self.columns(r).iter().map(|c| self.column(c, r.owner(), t, 50, None)).collect();
                return;
            }
            self.out = self.m.tables.iter().filter(|t| self.eq(&t.schema, first)).map(|t| self.table(t, 30, self.q(&t.name))).collect();
            if !self.out.is_empty() || in_table {
                return;
            }
        }
        let t = match q.as_slice() {
            [t] => self.find(None, t),
            _ if in_table => None,
            [s, t] => self.find(Some(s), t),
            [.., s, t] if self.d == D::Snowflake => self.find(Some(s), t),
            _ => None,
        };
        if let Some(t) = t {
            self.out = cols(t).iter().map(|c| self.column(c, &t.name, Some(t), 50, None)).collect();
        }
    }

    fn tables(&mut self, join: bool) {
        let (a, m) = (self.a, self.m);
        if join {
            self.joins();
        }
        for c in &a.ctes {
            self.out.push(Candidate { tail: "(CTE)".into(), ..Candidate::new(c.name.as_str(), Kind::Table, 40) });
        }
        let mut schemas: Vec<&str> = Vec::new();
        for t in &m.tables {
            if !schemas.contains(&t.schema.as_str()) {
                schemas.push(&t.schema);
            }
            let boost = match (self.local(&t.schema), t.kind == ide_db::DbTableKind::Table) {
                (false, _) => 0,
                (_, true) => 30,
                _ => 28,
            };
            let c = self.table(t, boost, self.table_text(&t.schema, &t.name));
            self.out.push(c);
        }
        for s in &schemas {
            if !s.is_empty() && (schemas.len() > 1 || !self.eq(s, self.home)) {
                let insert = Some(format!("{}.", self.q(s)));
                self.out.push(Candidate { insert, again: true, ..Candidate::new(*s, Kind::Schema, 5) });
            }
        }
        if join {
            self.keywords(["LATERAL"], -10);
        }
    }

    fn after_table(&mut self, r: &TableRef) {
        let a = self.a;
        let insert = matches!(a.verb.as_str(), "INSERT" | "REPLACE");
        if r.alias.is_none() && r.kind == Source::Table && !insert {
            let taken = taken(a.refs.iter().filter(|x| *x != r));
            self.out.push(Candidate::new(alias_for(&r.name, &taken, self.d), Kind::Alias, 45));
        }
        match a.verb.as_str() {
            "UPDATE" => self.keywords(["SET", "AS"], 20),
            _ if insert => self.keywords(["VALUES", "SELECT", "DEFAULT VALUES"], 20),
            "DELETE" => {
                self.keywords(["WHERE", "AS"], 20);
                if self.d == D::Postgres {
                    self.keywords(["USING"], 20);
                }
            }
            _ => {
                if r.join {
                    let on = self.kw("ON");
                    for mut c in self.conditions(r) {
                        c.label = format!("{on} {}", c.label);
                        self.out.push(c);
                    }
                    self.keywords(["ON", "USING"], 25);
                }
                self.keywords(["AS", "WHERE", "JOIN", "LEFT JOIN", "INNER JOIN", "CROSS JOIN", "RIGHT JOIN"], 10);
                let more: &[&str] = match self.d {
                    D::Mysql => &[],
                    D::Postgres => &["FULL JOIN", "JOIN LATERAL", "LEFT JOIN LATERAL"],
                    D::Snowflake => &["FULL JOIN", "NATURAL JOIN", "ASOF JOIN", "LATERAL FLATTEN", "QUALIFY", "SAMPLE", "PIVOT", "UNPIVOT", "MATCH_RECOGNIZE"],
                    _ => &["FULL JOIN"],
                };
                self.keywords(more.iter().copied(), 10);
                self.keywords(["GROUP BY", "ORDER BY", "LIMIT", "UNION", "UNION ALL"], 10);
            }
        }
    }

    fn insert_columns(&mut self, r: &TableRef) {
        let all = self.columns(r);
        // What an INSERT must give, then everything.
        let required: Vec<&str> = all.iter().filter(|c| !c.default).map(|c| c.name).collect();
        if required.len() > 1 {
            self.out.push(self.all_columns(r, &required, 60, false));
        }
        if all.len() > 1 && all.len() != required.len() {
            let names: Vec<&str> = all.iter().map(|c| c.name).collect();
            self.out.push(self.all_columns(r, &names, 55, false));
        }
        let (owner, t) = (self.owner(r), self.table_of(r));
        for c in &all {
            self.out.push(self.column(c, &owner, t, 50, None));
        }
        self.keywords(["SELECT", "VALUES"], 5);
    }

    fn expression(&mut self, clause: Clause) {
        let (a, m) = (self.a, self.m);
        // `SET |` and `SET a = 1, |`: only the columns being assigned.
        let assigning = clause == Clause::Set && matches!(a.previous.as_str(), "SET" | ",");
        let inner = a.refs.iter().filter(|r| r.depth == 0).count();
        let mut count: HashMap<String, usize> = HashMap::new();
        for r in a.refs.iter().filter(|r| r.depth == 0) {
            for c in self.columns(r) {
                *count.entry(c.name.to_lowercase()).or_default() += 1;
            }
        }
        let mut seen = HashSet::new();
        for r in &a.refs {
            let (t, owner, all) = (self.table_of(r), self.owner(r), self.columns(r));
            for c in &all {
                if !seen.insert((owner.clone(), c.name.to_owned())) {
                    continue;
                }
                let ambiguous = r.depth > 0 || count.get(&c.name.to_lowercase()).is_some_and(|n| *n > 1);
                let insert = ambiguous.then(|| format!("{}.{}", self.q(r.owner()), self.q(c.name)));
                self.out.push(self.column(c, &owner, t, if r.depth == 0 { 40 } else { 20 }, insert));
            }
            if assigning {
                continue;
            }
            self.out.push(Candidate::new(r.owner(), Kind::Alias, 35));
            if clause == Clause::Select && r.depth == 0 && all.len() > 1 {
                let names: Vec<&str> = all.iter().map(|c| c.name).collect();
                self.out.push(self.all_columns(r, &names, 30, inner > 1));
            }
        }
        if assigning {
            return;
        }
        if inner == 0 && a.from_insert.is_some() && clause == Clause::Select {
            // No FROM yet: any column; taking it adds the FROM.
            let columns = m.tables.iter().filter(|t| self.local(&t.schema)).flat_map(|t| cols(t).into_iter().map(move |c| (t, c)));
            let found: Vec<Candidate> = columns
                .take(MAX_ALL_COLUMNS)
                .map(|(t, c)| Candidate { add_from: Some(self.table_text(&t.schema, &t.name)), ..self.column(&c, &t.name, Some(t), 0, None) })
                .collect();
            self.out.extend(found);
        }
        for c in &a.ctes {
            if !a.refs.iter().any(|r| self.eq(&r.name, &c.name)) {
                self.out.push(Candidate { tail: "(CTE)".into(), ..Candidate::new(c.name.as_str(), Kind::Table, 0) });
            }
        }
        let select = matches!(clause, Clause::Select | Clause::Having);
        for f in functions(self.d) {
            self.function(&f, if select { 15 } else if f.aggregate { 4 } else { 8 });
        }
        for k in clause_keywords(clause, self.d, a) {
            self.keywords([k], 5);
        }
    }

    /// `JOIN |`: whole clauses to tables related by a foreign key either way, else by equal
    /// column names.
    fn joins(&mut self) {
        let (a, m) = (self.a, self.m);
        let taken = taken(a.refs.iter());
        let mut seen = HashSet::new();
        for r in a.refs.iter().filter(|r| r.depth == 0) {
            let Some(rt) = self.table_of(r) else { continue };
            let mut found: Vec<(&str, &str, Vec<(&str, &str)>, i32)> = Vec::new();
            for k in &m.foreign_keys {
                if self.on(k, rt) {
                    found.push((&k.ref_schema, &k.ref_table, pairs(&k.columns, &k.ref_columns), 60));
                }
                if self.to(k, rt) {
                    found.push((&k.schema, &k.table, pairs(&k.ref_columns, &k.columns), 60));
                }
            }
            for t in m.tables.iter().filter(|t| !std::ptr::eq(*t, rt) && self.local(&t.schema)) {
                for c in self.keyish(rt) {
                    if t.columns.iter().any(|x| self.eq(&x.name, c)) {
                        found.push((&t.schema, &t.name, vec![(c, c)], 45));
                    }
                }
            }
            for (schema, name, pairs, boost) in found {
                if !seen.insert((schema, name, pairs.clone())) {
                    continue;
                }
                let alias = alias_for(name, &taken, self.d);
                let on: Vec<String> = pairs.iter().map(|(mine, theirs)| format!("{}.{} = {alias}.{}", self.q(r.owner()), self.q(mine), self.q(theirs))).collect();
                let text = format!("{} {alias} {} {}", self.table_text(schema, name), self.kw("ON"), on.join(&format!(" {} ", self.kw("AND"))));
                self.out.push(Candidate::new(text, Kind::Join, boost));
            }
        }
    }

    /// `JOIN t x ON |`: conditions relating `r` to the tables before it.
    fn conditions(&self, r: &TableRef) -> Vec<Candidate> {
        let Some(mine) = self.table_of(r) else { return Vec::new() };
        let mut out: Vec<Candidate> = Vec::new();
        for o in self.a.refs.iter().filter(|o| *o != r && o.depth == 0 && o.from < r.from) {
            let mut add = |pairs: Vec<(&str, &str)>, boost: i32| {
                let on: Vec<String> = pairs.iter().map(|(m, t)| format!("{}.{} = {}.{}", self.q(o.owner()), self.q(t), self.q(r.owner()), self.q(m))).collect();
                let text = on.join(&format!(" {} ", self.kw("AND")));
                if !out.iter().any(|c| c.label == text) {
                    out.push(Candidate::new(text, Kind::Join, boost));
                }
            };
            if let Some(t) = self.table_of(o) {
                for k in &self.m.foreign_keys {
                    if self.on(k, mine) && self.to(k, t) {
                        add(pairs(&k.columns, &k.ref_columns), 60);
                    }
                    if self.on(k, t) && self.to(k, mine) {
                        add(pairs(&k.ref_columns, &k.columns), 60);
                    }
                }
            }
            let theirs = self.columns(o);
            for c in self.keyish(mine) {
                if theirs.iter().any(|x| self.eq(x.name, c)) {
                    add(vec![(c, c)], 45);
                }
            }
        }
        out
    }

    fn on(&self, k: &ForeignKey, t: &CompletionTable) -> bool {
        self.eq(&k.schema, &t.schema) && self.eq(&k.table, &t.name)
    }
    fn to(&self, k: &ForeignKey, t: &CompletionTable) -> bool {
        self.eq(&k.ref_schema, &t.schema) && self.eq(&k.ref_table, &t.name)
    }
    /// Columns that look like keys: `user_id` relates tables without a declared key.
    fn keyish(&self, t: &'a CompletionTable) -> Vec<&'a str> {
        t.columns.iter().filter(|c| if c.primary_key { !self.eq(&c.name, "id") } else { c.name.to_lowercase().ends_with("_id") }).map(|c| c.name.as_str()).collect()
    }
}

fn cols(t: &CompletionTable) -> Vec<Col<'_>> {
    t.columns
        .iter()
        .map(|c| Col { name: &c.name, ty: &c.data_type, not_null: !c.nullable, pk: c.primary_key, default: c.has_default, comment: c.comment.as_deref().unwrap_or_default() })
        .collect()
}

fn pairs<'a>(a: &'a [String], b: &'a [String]) -> Vec<(&'a str, &'a str)> {
    a.iter().map(String::as_str).zip(b.iter().map(String::as_str)).collect()
}

fn taken<'a>(refs: impl Iterator<Item = &'a TableRef>) -> HashSet<String> {
    refs.flat_map(|r| [r.owner().to_lowercase(), r.name.to_lowercase()]).collect()
}

fn table_doc(t: &CompletionTable) -> String {
    let kind = match t.kind {
        ide_db::DbTableKind::Table => "TABLE",
        ide_db::DbTableKind::View => "VIEW",
        _ => "MATERIALIZED VIEW",
    };
    let width = t.columns.iter().map(|c| c.name.chars().count()).max().unwrap_or(0).max(4);
    let mut s = format!("{kind} {}.{}", t.schema, t.name);
    for c in t.columns.iter().take(60) {
        s += &format!("\n  {:width$}  {}{}{}", c.name, c.data_type, if c.nullable { "" } else { " NOT NULL" }, if c.primary_key { " PK" } else { "" });
    }
    s
}

fn clause_keywords(clause: Clause, d: D, a: &Analysis) -> Vec<&'static str> {
    let mut pred = vec!["AND", "OR", "NOT", "IN", "IS NULL", "IS NOT NULL", "LIKE", "BETWEEN", "EXISTS", "NULL", "TRUE", "FALSE", "CASE"];
    pred.extend_from_slice(match d {
        D::Postgres => &["ILIKE", "IS DISTINCT FROM", "ANY", "SIMILAR TO"][..],
        D::Mysql => &["REGEXP"],
        D::Sqlite => &["GLOB", "REGEXP"],
        D::Oracle => &["CONNECT BY PRIOR", "START WITH", "NOT IN"],
        D::Snowflake => &["ILIKE", "RLIKE", "REGEXP", "IS DISTINCT FROM", "ANY"],
        _ => &[],
    });
    let snow = d == D::Snowflake;
    match clause {
        Clause::Select => {
            let mut v = vec!["FROM", "DISTINCT", "AS", "CASE", "WHEN", "THEN", "ELSE", "END", "NULL", "NOT", "EXISTS", "CAST"];
            if a.from_insert.is_none() {
                v.push("WHERE");
            }
            v
        }
        Clause::Where | Clause::On | Clause::Having => {
            pred.extend(["GROUP BY", "ORDER BY", "LIMIT"]);
            pred.extend(snow.then_some("QUALIFY"));
            pred
        }
        Clause::Group => ["HAVING", "ORDER BY", "LIMIT"].into_iter().chain(snow.then_some("QUALIFY")).collect(),
        Clause::Order if d == D::Mysql => vec!["ASC", "DESC", "LIMIT", "OFFSET"],
        Clause::Order => vec!["ASC", "DESC", "LIMIT", "OFFSET", "NULLS FIRST", "NULLS LAST"],
        Clause::Set => vec!["WHERE", "DEFAULT", "NULL"],
        Clause::Values => vec!["DEFAULT", "NULL", "TRUE", "FALSE"],
        Clause::Limit => ["OFFSET"].into_iter().chain(snow.then_some("FETCH")).collect(),
        Clause::Returning => vec!["AS"],
        Clause::From | Clause::Other => {
            pred.extend_from_slice(types(d));
            pred
        }
    }
}

pub fn candidates(m: &CompletionModel, schema: Option<&str>, a: &Analysis, d: D) -> Vec<Candidate> {
    let lower_case = |s: &str| s.chars().any(char::is_lowercase) && !s.chars().any(char::is_uppercase);
    let upper_case = |s: &str| s.chars().any(char::is_uppercase) && !s.chars().any(char::is_lowercase);
    let (typed_lower, typed_upper) = (lower_case(&a.prefix), upper_case(&a.prefix));
    let qualifier = |f: &dyn Fn(&str) -> bool| !a.qualifier.is_empty() && a.qualifier.iter().all(|q| f(q));
    let lower = typed_lower || !typed_upper && a.lower;
    let lower_names = d == D::Snowflake && (typed_lower || !typed_upper && (qualifier(&lower_case) || !qualifier(&upper_case) && a.lower));
    let mut cx = Cx { m, home: schema.unwrap_or(&m.default_schema), a, d, lower, lower_names, out: Vec::new() };
    match &a.context {
        Context::None => {}
        c if !a.qualifier.is_empty() => cx.qualified(matches!(c, Context::Table { .. })),
        Context::Statement => cx.keywords(starters(d), -10),
        Context::Table { join } => cx.tables(*join),
        Context::AfterTable(r) => cx.after_table(r),
        Context::JoinCondition(r) => {
            cx.out = cx.conditions(r);
            cx.expression(Clause::On);
        }
        Context::InsertColumns(r) => cx.insert_columns(r),
        Context::AfterInsertColumns => cx.keywords(["VALUES", "SELECT"], 20),
        Context::Column(c) => cx.expression(*c),
    }
    cx.out
}

#[cfg(test)]
mod tests {
    use super::super::{analyze::analyze, lex::lex};
    use super::*;
    use ide_db::{CompletionColumn, DbTableKind as TableKind};

    fn model() -> CompletionModel {
        let table = |name: &str, columns: &[&str]| CompletionTable {
            schema: "public".into(),
            name: name.into(),
            kind: TableKind::Table,
            columns: columns
                .iter()
                .map(|c| CompletionColumn { name: (*c).into(), data_type: "int".into(), nullable: false, primary_key: *c == "id", has_default: *c == "id", comment: None })
                .collect(),
        };
        CompletionModel {
            default_schema: "public".into(),
            tables: vec![table("users", &["id", "email", "Name"]), table("orders", &["id", "user_id", "total"])],
            foreign_keys: vec![ForeignKey {
                schema: "public".into(),
                table: "orders".into(),
                columns: vec!["user_id".into()],
                ref_schema: "public".into(),
                ref_table: "users".into(),
                ref_columns: vec!["id".into()],
                name: None,
                on_delete: None,
                on_update: None,
            }],
        }
    }

    /// Candidates at `|`.
    fn at(sql: &str) -> Vec<Candidate> {
        let pos = sql.chars().position(|c| c == '|').unwrap();
        let text: Vec<char> = sql.chars().filter(|c| *c != '|').collect();
        let a = analyze(&text, pos, D::Postgres, &lex(&text, D::Postgres));
        candidates(&model(), None, &a, D::Postgres)
    }
    fn has(v: &[Candidate], label: &str) -> bool {
        v.iter().any(|c| c.label == label)
    }
    fn best(v: &[Candidate]) -> &str {
        v.iter().max_by_key(|c| c.boost).map_or("", |c| &c.label)
    }

    #[test]
    fn statements_start_with_verbs() {
        let v = at("select 1; |");
        assert!(has(&v, "SELECT") && !has(&v, "users"), "{v:?}");
        assert!(has(&at("sel|"), "select"));
    }

    #[test]
    fn tables_follow_from_and_columns_an_alias() {
        let v = at("select * from |");
        assert!(has(&v, "users") && has(&v, "orders") && !has(&v, "email"));
        let v = at("select u.| from users u join orders o on o.user_id = u.id");
        assert_eq!(v.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["id", "email", "Name"]);
        assert_eq!(v[2].insert.as_deref(), Some("\"Name\""));
        assert_eq!(at("select * from public.|").len(), 2);
        // The other statement's alias is out of reach.
        assert!(at("select * from users u; select u.|").is_empty());
    }

    #[test]
    fn joins_and_conditions_come_from_foreign_keys() {
        assert_eq!(best(&at("select * from users u join |")), "orders o on u.id = o.user_id");
        assert_eq!(best(&at("select * from users u join orders o on |")), "u.id = o.user_id");
        let v = at("select * from users u join orders o |");
        assert!(has(&v, "on u.id = o.user_id") && has(&v, "on"));
        assert_eq!(best(&at("select * from users |")), "u");
    }

    #[test]
    fn expressions_know_their_scope() {
        let v = at("select * from users u where | ");
        assert!(has(&v, "email") && !has(&v, "total") && has(&v, "is null"));
        // `id` is in both tables: it goes in with its owner.
        let v = at("select | from users u join orders o on u.id = o.user_id");
        let ids: Vec<_> = v.iter().filter(|c| c.label == "id").filter_map(|c| c.insert.as_deref()).collect();
        assert_eq!(ids, ["u.id", "o.id"]);
        // An enclosing query's columns are reachable from a subquery.
        let v = at("select * from users u where exists (select 1 from orders o where |)");
        assert!(has(&v, "total") && v.iter().any(|c| c.label == "email" && c.boost == 20));
        // Without a FROM every column is offered and brings it along.
        let v = at("select tot|");
        assert_eq!(v.iter().find(|c| c.label == "total").unwrap().add_from.as_deref(), Some("orders"));
    }

    #[test]
    fn ctes_and_derived_tables_have_their_columns() {
        let v = at("with big as (select user_id, sum(total) as amount from orders) select b.| from big b");
        assert_eq!(v.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["user_id", "amount"]);
        let v = at("select x.| from (select id as k from users) x");
        assert_eq!(v.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["k"]);
        assert!(has(&at("with big as (select 1) select * from |"), "big"));
    }

    #[test]
    fn inserts_and_updates_offer_columns() {
        let v = at("insert into orders (|");
        assert_eq!(best(&v), "user_id, total");
        assert!(has(&v, "id, user_id, total"));
        assert!(has(&at("insert into orders (total) |"), "values"));
        let v = at("update orders set |");
        assert_eq!(v.len(), 3, "{v:?}");
    }

    #[test]
    fn nothing_in_strings_comments_and_new_names() {
        for sql in ["select 'a|'", "select 1 -- no|", "select id as |", "/* | */"] {
            assert!(at(sql).is_empty(), "{sql}");
        }
    }

    #[test]
    fn aliases_are_free_and_not_reserved() {
        let none = HashSet::new();
        assert_eq!(alias_for("order_items", &none, D::Postgres), "oi");
        assert_eq!(alias_for("orderItems", &none, D::Postgres), "oi");
        assert_eq!(alias_for("access_stats", &none, D::Postgres), "as1");
        assert_eq!(alias_for("users", &["u".to_owned()].into(), D::Postgres), "u1");
    }
}
