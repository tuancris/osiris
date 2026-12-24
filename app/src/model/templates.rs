//! Live templates (`$NAME$` variables, `$END$`, `$SELECTION$`), postfix templates (`expr.if`) and
//! the Surround With wrappers: the built-in sets, the user's changes to them, and their expansion.

use super::snippet::Expanded;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

fn no(b: &bool) -> bool {
    !*b
}
fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Variable {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub expression: String,
    /// Used when the expression is empty or yields nothing.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub default_value: String,
    /// No stop at the variable when the expression produced a value.
    #[serde(skip_serializing_if = "no")]
    pub skip_if_defined: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveTemplate {
    pub id: String,
    pub group: String,
    pub abbrev: String,
    #[serde(default)]
    pub description: String,
    pub body: String,
    /// Language ids, or `any`.
    pub contexts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<Variable>,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// `any` also expands in comments and strings.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub scope: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Postfix {
    pub id: String,
    pub key: String,
    pub description: String,
    pub langs: Vec<String>,
    pub body: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<Variable>,
    /// Only where the expression starts its line.
    #[serde(skip_serializing_if = "no")]
    pub statement: bool,
    /// `a + b` goes in parentheses.
    #[serde(skip_serializing_if = "no")]
    pub wrap_compound: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Group {
    pub id: String,
    pub title: String,
    pub langs: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Surrounder {
    pub id: String,
    pub description: String,
    pub body: String,
    pub variables: Vec<Variable>,
    /// `statement` wraps whole lines, `expression` a selection within a line.
    pub kind: String,
}

#[derive(Deserialize)]
pub struct Builtins {
    pub live: Vec<LiveTemplate>,
    pub postfix: Vec<Postfix>,
    pub groups: Vec<Group>,
    pub surround: HashMap<String, Vec<Surrounder>>,
}

pub fn builtins() -> &'static Builtins {
    static B: OnceLock<Builtins> = OnceLock::new();
    B.get_or_init(|| serde_json::from_str(include_str!("templates.json")).expect("built-in templates"))
}

// ------------------------------------------------------------------ the user's changes

/// Edited built-ins and own templates by id, and the built-ins that were removed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Custom {
    pub templates: BTreeMap<String, LiveTemplate>,
    pub deleted: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LiveOptions {
    pub expand_with_tab: bool,
    pub show_in_completion: bool,
}
impl Default for LiveOptions {
    fn default() -> Self {
        Self { expand_with_tab: true, show_in_completion: true }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PostfixOptions {
    pub enabled: bool,
    pub expand_with_tab: bool,
    pub show_in_completion: bool,
    pub disabled: Vec<String>,
    pub custom: Vec<Postfix>,
}
impl Default for PostfixOptions {
    fn default() -> Self {
        Self { enabled: true, expand_with_tab: true, show_in_completion: true, disabled: Vec::new(), custom: Vec::new() }
    }
}

/// Everything the editor needs, read from the state file once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Store {
    pub custom: Custom,
    pub live: LiveOptions,
    pub postfix: PostfixOptions,
}

const LIVE: &str = "templates.live";
const LIVE_OPTIONS: &str = "templates.live.options";
const POSTFIX: &str = "templates.postfix";

fn cell() -> &'static Mutex<Option<Arc<Store>>> {
    static S: Mutex<Option<Arc<Store>>> = Mutex::new(None);
    &S
}

fn read<T: serde::de::DeserializeOwned + Default>(key: &str) -> T {
    crate::state::get(key).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn store() -> Arc<Store> {
    let mut c = cell().lock().unwrap();
    c.get_or_insert_with(|| {
        let mut custom: Custom = read(LIVE);
        // Templates saved by versions that only knew "abbreviation = text".
        if crate::state::get(LIVE).is_none() {
            for (abbrev, body) in read::<BTreeMap<String, String>>("editor.live") {
                let id = format!("user.{abbrev}");
                custom.templates.insert(id.clone(), LiveTemplate { id, group: "User".into(), abbrev, description: String::new(), body, contexts: vec!["any".into()], variables: Vec::new(), enabled: true, scope: "any".into() });
            }
        }
        Arc::new(Store { custom, live: read(LIVE_OPTIONS), postfix: read(POSTFIX) })
    })
    .clone()
}

pub fn save(s: Store) {
    let old = store();
    let put = |key: &str, v: serde_json::Result<String>| {
        if let Ok(v) = v {
            crate::state::set(key, &v);
        }
    };
    if old.custom != s.custom {
        put(LIVE, serde_json::to_string(&s.custom));
    }
    if old.live != s.live {
        put(LIVE_OPTIONS, serde_json::to_string(&s.live));
    }
    if old.postfix != s.postfix {
        put(POSTFIX, serde_json::to_string(&s.postfix));
    }
    *cell().lock().unwrap() = Some(Arc::new(s));
}

pub fn is_builtin(id: &str) -> bool {
    builtins().live.iter().any(|t| t.id == id)
}

pub fn new_id(prefix: &str) -> String {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros()).unwrap_or(0);
    format!("{prefix}.{t:x}{}", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

impl Store {
    /// Built-ins with the user's edits, then the user's own.
    pub fn templates(&self) -> Vec<LiveTemplate> {
        let c = &self.custom;
        let mut out: Vec<_> = builtins().live.iter().filter(|t| !c.deleted.contains(&t.id)).map(|t| c.templates.get(&t.id).unwrap_or(t).clone()).collect();
        out.extend(c.templates.values().filter(|t| !is_builtin(&t.id)).cloned());
        out
    }
    pub fn put(&mut self, t: LiveTemplate) {
        self.custom.deleted.retain(|d| *d != t.id);
        self.custom.templates.insert(t.id.clone(), t);
    }
    pub fn remove(&mut self, id: &str) {
        self.custom.templates.remove(id);
        if is_builtin(id) && !self.custom.deleted.iter().any(|d| d == id) {
            self.custom.deleted.push(id.into());
        }
    }
    /// Drops the edits of a built-in.
    pub fn reset(&mut self, id: &str) {
        self.custom.templates.remove(id);
        self.custom.deleted.retain(|d| d != id);
    }
    /// Postfix templates of a language; the user's first, so theirs win a shared key.
    pub fn postfix_for(&self, lang: &str) -> Vec<Postfix> {
        if !self.postfix.enabled {
            return Vec::new();
        }
        self.postfix.custom.iter().chain(&builtins().postfix).filter(|t| t.langs.iter().any(|l| l == lang) && !self.postfix.disabled.contains(&t.id) && is_key(&t.key)).cloned().collect()
    }
    /// Live templates for a language, `literal` when the caret is in a comment or string.
    pub fn live_for(&self, lang: &str, contexts: &[String], literal: bool) -> Vec<LiveTemplate> {
        self.templates().into_iter().filter(|t| t.enabled && !t.abbrev.is_empty() && t.contexts.iter().any(|c| c == "any" || c == lang || contexts.contains(c)) && (!literal || t.scope == "any")).collect()
    }
}

pub fn is_key(k: &str) -> bool {
    k.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') && k.chars().all(|c| c.is_alphanumeric() || c == '_')
}

// ------------------------------------------------------------------ bodies

#[derive(Debug, PartialEq)]
pub enum Seg {
    Text(String),
    Var(String),
    End,
    Selection,
}

pub fn parse(body: &str) -> Vec<Seg> {
    let s: Vec<char> = body.chars().collect();
    let (mut out, mut text, mut i) = (Vec::new(), String::new(), 0);
    while i < s.len() {
        if s[i] != '$' {
            text.push(s[i]);
            i += 1;
            continue;
        }
        if s.get(i + 1) == Some(&'$') {
            text.push('$');
            i += 2;
            continue;
        }
        let name: Option<String> = s[i + 1..].iter().position(|c| *c == '$').map(|n| s[i + 1..i + 1 + n].iter().collect());
        let Some(name) = name.filter(|n: &String| is_key(n) && n.is_ascii()) else {
            text.push('$');
            i += 1;
            continue;
        };
        if !text.is_empty() {
            out.push(Seg::Text(std::mem::take(&mut text)));
        }
        i += name.len() + 2;
        out.push(match name.as_str() {
            "END" => Seg::End,
            "SELECTION" => Seg::Selection,
            _ => Seg::Var(name),
        });
    }
    if !text.is_empty() {
        out.push(Seg::Text(text));
    }
    out
}

/// The variables of a body, in order of appearance.
pub fn variables(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in parse(body) {
        if let Seg::Var(n) = s && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

pub fn uses_selection(body: &str) -> bool {
    parse(body).contains(&Seg::Selection)
}

// ------------------------------------------------------------------ expressions

enum Expr {
    Str(String),
    Ref(String),
    Call(String, Vec<Expr>),
}

fn expression(s: &[char], i: &mut usize) -> Option<Expr> {
    let ws = |i: &mut usize| {
        while s.get(*i).is_some_and(|c| c.is_whitespace()) {
            *i += 1;
        }
    };
    ws(i);
    let c = *s.get(*i)?;
    if c == '"' || c == '\'' {
        *i += 1;
        let mut v = String::new();
        while *s.get(*i)? != c {
            if s[*i] == '\\' && *i + 1 < s.len() {
                *i += 1;
            }
            v.push(s[*i]);
            *i += 1;
        }
        *i += 1;
        ws(i);
        return Some(Expr::Str(v));
    }
    let a = *i;
    while s.get(*i).is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_') {
        *i += 1;
    }
    if a == *i || s[a].is_ascii_digit() {
        return None;
    }
    let name: String = s[a..*i].iter().collect();
    ws(i);
    if s.get(*i) != Some(&'(') {
        return Some(Expr::Ref(name));
    }
    *i += 1;
    let mut args = Vec::new();
    ws(i);
    while s.get(*i) != Some(&')') {
        args.push(expression(s, i)?);
        match s.get(*i) {
            Some(',') => *i += 1,
            Some(')') => {}
            _ => return None,
        }
    }
    *i += 1;
    ws(i);
    Some(Expr::Call(name, args))
}

/// Words of a name in any style: `getUserName`, `user_name`, `user-name`.
fn words(s: &str) -> Vec<String> {
    let c: Vec<char> = s.chars().collect();
    let mut out = vec![String::new()];
    for i in 0..c.len() {
        if !c[i].is_alphanumeric() {
            out.push(String::new());
            continue;
        }
        let after_lower = i > 0 && c[i].is_uppercase() && c[i - 1].is_alphanumeric() && !c[i - 1].is_uppercase();
        let last_of_acronym = i > 0 && c[i].is_uppercase() && c[i - 1].is_uppercase() && c.get(i + 1).is_some_and(|n| n.is_lowercase());
        if after_lower || last_of_acronym {
            out.push(String::new());
        }
        out.last_mut().unwrap().push(c[i]);
    }
    out.retain(|w| !w.is_empty());
    out
}

pub fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}
fn decapitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_lowercase().chain(c).collect()).unwrap_or_default()
}
fn joined(s: &str, sep: &str) -> String {
    words(s).iter().map(|w| w.to_lowercase()).collect::<Vec<_>>().join(sep)
}
fn camel(s: &str) -> String {
    words(s).iter().enumerate().map(|(i, w)| if i == 0 { w.to_lowercase() } else { capitalize(&w.to_lowercase()) }).collect()
}

/// `SimpleDateFormat` fields: y M d H h m s E a and quoted text.
pub fn date(t: &windows::Win32::Foundation::SYSTEMTIME, format: &str) -> String {
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    let f: Vec<char> = format.chars().collect();
    let (mut out, mut i) = (String::new(), 0);
    while i < f.len() {
        let c = f[i];
        if c == '\'' {
            if f.get(i + 1) == Some(&'\'') {
                out.push('\'');
                i += 2;
                continue;
            }
            i += 1;
            while i < f.len() && f[i] != '\'' {
                out.push(f[i]);
                i += 1;
            }
            i += 1;
            continue;
        }
        let n = f[i..].iter().take_while(|x| **x == c).count();
        i += n;
        let num = |v: u16| format!("{v:0n$}");
        let long = |s: &str, from: usize| if n >= from { s.to_owned() } else { s[..3].to_owned() };
        out.push_str(&match c {
            'y' if n == 2 => format!("{:02}", t.wYear % 100),
            'y' => num(t.wYear),
            'M' | 'L' if n >= 3 => long(MONTHS[(t.wMonth.clamp(1, 12) - 1) as usize], 4),
            'M' | 'L' => num(t.wMonth),
            'd' => num(t.wDay),
            'E' => long(DAYS[(t.wDayOfWeek % 7) as usize], 4),
            'a' => if t.wHour < 12 { "AM" } else { "PM" }.into(),
            'H' => num(t.wHour),
            'h' => num(if t.wHour % 12 == 0 { 12 } else { t.wHour % 12 }),
            'm' => num(t.wMinute),
            's' => num(t.wSecond),
            'S' => num(t.wMilliseconds),
            _ => c.to_string().repeat(n),
        });
    }
    out
}

fn pure(name: &str, a: &[String]) -> String {
    let s = a.first().map(String::as_str).unwrap_or_default();
    let at = |i: usize| a.get(i).map(String::as_str).unwrap_or_default();
    match name {
        "capitalize" => capitalize(s),
        "decapitalize" => decapitalize(s),
        "camelCase" => camel(s),
        "pascalCase" => capitalize(&camel(s)),
        "componentName" => {
            let pascal = s.chars().next().is_some_and(char::is_uppercase) && s.chars().all(char::is_alphanumeric);
            let n = if pascal { s.to_owned() } else { capitalize(&camel(s)) };
            if n.starts_with(|c: char| c.is_ascii_digit()) { format!("Component{n}") } else { n }
        }
        "snakeCase" => joined(s, "_"),
        "lowercaseAndDash" | "kebabCase" => joined(s, "-"),
        "capitalizeAndUnderscore" => joined(s, "_").to_uppercase(),
        "upperCase" => s.to_uppercase(),
        "lowerCase" => s.to_lowercase(),
        "concat" => a.concat(),
        "substringBefore" => s.split_once(at(1)).filter(|_| !at(1).is_empty()).map_or(s, |x| x.0).to_owned(),
        "regularExpression" if a.len() == 3 => regex::Regex::new(at(1)).map(|r| r.replace_all(s, at(2)).into_owned()).unwrap_or_default(),
        "underscoresToCamelCase" => s.split('_').enumerate().map(|(i, w)| if i == 0 { w.to_lowercase() } else { capitalize(&w.to_lowercase()) }).collect(),
        "spaceSeparated" => words(s).join(" "),
        "spacesToUnderscores" => s.replace(' ', "_"),
        "underscoresToSpaces" => s.replace('_', " "),
        "firstWord" => s.split(' ').next().unwrap_or_default().to_owned(),
        "escapeString" => s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\t', "\\t"),
        "date" | "time" => {
            let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
            date(&now, if !s.is_empty() { s } else if name == "date" { "yyyy-MM-dd" } else { "HH:mm" })
        }
        "enum" => s.to_owned(),
        _ => String::new(),
    }
}

/// Functions of the editor: `className`, `fileName`, `clipboard`...; `None` when not one of them.
pub type Functions<'a> = &'a dyn Fn(&str) -> Option<String>;

pub fn evaluate(src: &str, f: Functions, values: &HashMap<String, String>) -> String {
    fn ev(e: &Expr, f: Functions, values: &HashMap<String, String>) -> String {
        match e {
            Expr::Str(s) => s.clone(),
            Expr::Ref(n) => values.get(n).cloned().unwrap_or_default(),
            Expr::Call(n, args) => f(n).unwrap_or_else(|| pure(n, &args.iter().map(|a| ev(a, f, values)).collect::<Vec<_>>())),
        }
    }
    let s: Vec<char> = src.chars().collect();
    let mut i = 0;
    match expression(&s, &mut i) {
        Some(e) if i == s.len() => ev(&e, f, values),
        _ => String::new(),
    }
}

// ------------------------------------------------------------------ expansion

pub struct Env<'a> {
    pub functions: Functions<'a>,
    /// Text for `$SELECTION$`; its first line starts at its indentation, `selection_indent`.
    pub selection: &'a str,
    pub selection_indent: &'a str,
    /// Fixed values (`$EXPR$` of a postfix template).
    pub fixed: &'a [(&'a str, String)],
    /// Indentation of the line the template goes into, and one level of it.
    pub indent: &'a str,
    pub unit: &'a str,
}

/// The lines of a selection without their common indentation.
pub fn dedent(text: &str, indent: &str) -> Vec<String> {
    let text = text.replace("\r\n", "\n");
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.len() > 1 && lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    let lead = |l: &str| l.len() - l.trim_start_matches([' ', '\t']).len();
    let strip = lines[1..].iter().filter(|l| !l.trim().is_empty()).map(|l| lead(l)).min().unwrap_or(0).min(indent.len());
    lines.iter().enumerate().map(|(i, l)| if i == 0 { l.trim_start() } else { &l[strip.min(lead(l))..] }.to_owned()).collect()
}

/// A body that inserts `text` as it is.
pub fn body_from(text: &str, indent: &str) -> String {
    dedent(text, indent).join("\n").replace('$', "$$")
}

struct Out<'a> {
    text: String,
    len: usize,
    /// A new line whose indentation is still to be written: blank lines stay blank.
    pending: bool,
    line_start: bool,
    env: &'a Env<'a>,
}

impl Out<'_> {
    fn raw(&mut self, s: &str) {
        self.text.push_str(s);
        self.len += s.chars().count();
    }
    fn flush(&mut self) {
        if std::mem::take(&mut self.pending) {
            self.raw(self.env.indent);
        }
    }
    fn push(&mut self, s: &str, template: bool) {
        for c in s.chars() {
            match c {
                '\r' => {}
                '\n' => {
                    self.raw("\n");
                    (self.pending, self.line_start) = (true, true);
                }
                // Leading tabs of a template are indentation levels.
                '\t' if template && self.line_start => {
                    self.flush();
                    self.raw(self.env.unit);
                }
                c => {
                    self.flush();
                    self.line_start = false;
                    self.text.push(c);
                    self.len += 1;
                }
            }
        }
    }
    /// Text already on the current line, in indentation levels of the template.
    fn levels(&self) -> String {
        let line = self.text.rsplit('\n').next().unwrap_or_default();
        let line = if self.text.contains('\n') { line.strip_prefix(self.env.indent).unwrap_or(line) } else { line };
        line.chars().take_while(|c| matches!(c, ' ' | '\t')).collect()
    }
}

/// The text of a template with its tab stops (`$END$` last), and for each stop whether it asks
/// for completion.
pub fn expand(body: &str, vars: &[Variable], env: &Env) -> (Expanded, Vec<bool>) {
    let segs = parse(body);
    // Declared variables come first, then the others by appearance.
    let mut order: Vec<&str> = vars.iter().map(|v| v.name.as_str()).filter(|n| segs.iter().any(|s| matches!(s, Seg::Var(x) if x == n))).collect();
    for s in &segs {
        if let Seg::Var(n) = s && !order.contains(&n.as_str()) {
            order.push(n);
        }
    }
    let mut values: HashMap<String, String> = env.fixed.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    let mut stops: Vec<(&str, Vec<(usize, usize)>)> = Vec::new();
    let mut completing = Vec::new();
    for name in order {
        if values.contains_key(name) {
            continue;
        }
        let v = vars.iter().find(|v| v.name == name);
        let mut value = v.filter(|v| !v.expression.is_empty()).map(|v| evaluate(&v.expression, env.functions, &values)).unwrap_or_default();
        if value.is_empty() && let Some(v) = v.filter(|v| !v.default_value.is_empty()) {
            value = evaluate(&v.default_value, env.functions, &values);
            if value.is_empty() {
                value = v.default_value.trim_matches('"').to_owned();
            }
        }
        let skip = v.is_some_and(|v| v.skip_if_defined) && !value.is_empty();
        values.insert(name.to_owned(), value);
        if !skip {
            stops.push((name, Vec::new()));
            completing.push(v.is_some_and(|v| v.expression.contains("complete(") || v.expression.contains("completeSmart(")));
        }
    }
    let mut out = Out { text: String::new(), len: 0, pending: false, line_start: true, env };
    let mut end = None;
    for s in &segs {
        match s {
            Seg::Text(t) => out.push(t, true),
            Seg::End => {
                out.flush();
                end.get_or_insert(out.len);
            }
            Seg::Selection => {
                out.flush();
                let levels = out.levels();
                for (i, l) in dedent(env.selection, env.selection_indent).iter().enumerate() {
                    if i > 0 {
                        out.push("\n", false);
                        if !l.trim().is_empty() {
                            out.push(&levels, false);
                        }
                    }
                    out.push(l, false);
                }
            }
            Seg::Var(n) => {
                out.flush();
                let a = out.len;
                let value = values.get(n).cloned().unwrap_or_default();
                out.push(&value, false);
                out.line_start = false;
                if let Some(st) = stops.iter_mut().find(|s| s.0 == n) {
                    st.1.push((a, out.len));
                }
            }
        }
    }
    let end = end.unwrap_or(out.len);
    let mut stops: Vec<Vec<(usize, usize)>> = stops.into_iter().map(|s| s.1).collect();
    stops.push(vec![(end, end)]);
    completing.push(false);
    (Expanded { text: out.text, stops }, completing)
}

// ------------------------------------------------------------------ postfix targets

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    /// Char offset of the expression; it ends at the dot.
    pub from: usize,
    pub text: String,
    /// It starts its line.
    pub statement: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub dot: usize,
    pub key: String,
    /// Innermost first.
    pub candidates: Vec<Candidate>,
}

fn ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Start of the string literal whose closing quote is at `end - 1`.
fn string_back(s: &[char], end: usize) -> Option<usize> {
    let q = s[end - 1];
    let mut i = end - 1;
    while i > 0 {
        i -= 1;
        if s[i] == '\n' && q != '`' {
            return None;
        }
        if s[i] == q && s[..i].iter().rev().take_while(|c| **c == '\\').count() % 2 == 0 {
            while i > 0 && "rbfuRBFU#".contains(s[i - 1]) && !(i > 1 && ident(s[i - 2]) && !"rbfuRBFU".contains(s[i - 2])) {
                i -= 1;
            }
            return Some(i);
        }
    }
    None
}

/// Start of the bracket closed at `close - 1`.
fn open_of(s: &[char], close: usize) -> Option<usize> {
    let mut stack = Vec::new();
    let mut i = close;
    while i > 0 {
        i -= 1;
        match s[i] {
            '"' | '\'' | '`' => i = string_back(s, i + 1)?,
            ')' => stack.push('('),
            ']' => stack.push('['),
            '}' => stack.push('{'),
            c @ ('(' | '[' | '{') => {
                if stack.pop() != Some(c) {
                    return None;
                }
                if stack.is_empty() {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn generic_open(s: &[char], close: usize) -> Option<usize> {
    let mut depth = 0;
    for i in (close.saturating_sub(200)..close).rev() {
        match s[i] {
            '>' => depth += 1,
            '<' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            c if ident(c) || c.is_whitespace() || ",.?:&[]".contains(c) => {}
            _ => return None,
        }
    }
    None
}

/// Start of the call / member chain ending at the end of `s`.
fn chain_start(s: &[char], lang: &str) -> usize {
    let end = s.len();
    let ops = match lang {
        "rust" => "?",
        "kotlin" | "typescript" | "typescriptreact" => "!",
        "swift" => "!?",
        _ => "",
    };
    let generic = matches!(lang, "java" | "kotlin" | "rust" | "csharp" | "scala" | "swift" | "typescript" | "typescriptreact");
    let mut i = end;
    loop {
        let start = i;
        while i > 0 {
            let c = s[i - 1];
            if matches!(c, ')' | ']' | '}') {
                let Some(o) = open_of(s, i) else { return start };
                i = o;
            } else if matches!(c, '"' | '\'' | '`') {
                if let Some(q) = string_back(s, i) {
                    i = q;
                }
                break;
            } else if ops.contains(c) || c == '!' && lang == "rust" && i > 1 && ident(s[i - 2]) {
                i -= 1;
            } else if c == '>' && generic && i != end {
                match generic_open(s, i) {
                    Some(g) if g > 0 && ident(s[g - 1]) => i = g,
                    _ => break,
                }
            } else {
                while i > 0 && ident(s[i - 1]) {
                    i -= 1;
                }
                break;
            }
        }
        if i == start {
            break;
        }
        let two: String = s[i.saturating_sub(2)..i].iter().collect();
        if matches!(two.as_str(), "?." | "::" | "->") {
            i -= 2;
        } else if two.ends_with('.') && two != ".." {
            i -= 1;
        } else {
            break;
        }
    }
    while i < end && matches!(s[i], '.' | ':') {
        i += 1;
    }
    if !matches!(lang, "kotlin" | "rust" | "go" | "python") {
        let before: String = s[i.saturating_sub(12)..i].iter().collect();
        let t = before.trim_end();
        if t.len() < before.len() && t.ends_with("new") && !t[..t.len() - 3].ends_with(ident) {
            i -= before.chars().count() - t.chars().count() + 3;
        }
    }
    i
}

/// `a + b` needs parentheses in front of a prefix.
pub fn compound(e: &str) -> bool {
    let c: Vec<char> = e.chars().collect();
    let (mut depth, mut i) = (0, 0);
    while i < c.len() {
        match c[i] {
            q @ ('"' | '\'' | '`') => match c[i + 1..].iter().position(|x| *x == q) {
                Some(n) => i += n + 1,
                None => return true,
            },
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ':' if c.get(i + 1) == Some(&':') || i > 0 && c[i - 1] == ':' => {}
            '?' if c.get(i + 1) == Some(&'.') => {}
            x if depth == 0 && (x.is_whitespace() || "+-*/%<>=&|^?:,".contains(x)) => return true,
            _ => {}
        }
        i += 1;
    }
    false
}

/// A wider expression that is one: no assignment, list or statement keyword at its top level.
fn plain_expression(e: &str) -> bool {
    let first = e.split(|c: char| !ident(c)).next().unwrap_or_default();
    if matches!(first, "return" | "let" | "const" | "var" | "val" | "throw" | "yield" | "else" | "elif" | "case" | "if" | "for" | "while" | "in" | "of" | "import" | "from" | "with" | "assert" | "raise" | "del" | "def" | "class" | "print" if first != "print") {
        return false;
    }
    let c: Vec<char> = e.chars().collect();
    let mut depth = 0;
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            q @ ('"' | '\'' | '`') => match c[i + 1..].iter().position(|x| *x == q) {
                Some(n) => i += n + 1,
                None => return false,
            },
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '=' if depth == 0 => {
                if c.get(i + 1) == Some(&'=') {
                    i += 1;
                } else if !(i > 0 && matches!(c[i - 1], '<' | '>' | '!')) {
                    return false;
                }
            }
            ',' | ';' | ':' if depth == 0 => return false,
            _ => {}
        }
        if depth < 0 {
            return false;
        }
        i += 1;
    }
    depth == 0
}

/// `foo.bar().if|`: the key and the expressions before the dot. Wider ones (`a + b`) come from
/// the syntax tree of the caret's line.
pub fn target(rope: &ropey::Rope, pos: usize, lang: &str) -> Option<Target> {
    let line = rope.char_to_line(pos);
    let ls = rope.line_to_char(line);
    let mut k = pos;
    while k > ls && (rope.char(k - 1).is_alphanumeric() || rope.char(k - 1) == '_') {
        k -= 1;
    }
    if k <= ls + 1 || rope.char(k - 1) != '.' || rope.char(k - 2) == '.' {
        return None;
    }
    let dot = k - 1;
    let key = rope.slice(k..pos).to_string();
    let from = dot.saturating_sub(4000);
    let win: Vec<char> = rope.slice(from..dot).chars().collect();
    let start = from + chain_start(&win, lang);
    if start >= dot {
        return None;
    }
    let inner = rope.slice(start..dot).to_string();
    if inner.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let blank = |p: usize| rope.slice(rope.line_to_char(rope.char_to_line(p))..p).chars().all(char::is_whitespace);
    let mut candidates = vec![Candidate { from: start, text: inner, statement: blank(start) }];
    if start > ls && dot - ls < 2000 {
        let text = rope.slice(ls..dot).to_string();
        let lead = text.chars().take_while(|c| c.is_whitespace()).count();
        let body = &text[text.len() - text.trim_start().len()..];
        let id = ide_core::LanguageId::new(lang);
        let chars: Vec<char> = body.chars().collect();
        let end16 = body.encode_utf16().count() as u32;
        for r in super::highlight::languages().syntax.selection_ranges(&id, body, end16) {
            if r.start.line != 0 || r.end.col != end16 {
                continue;
            }
            let mut u = 0;
            let at = chars.iter().take_while(|c| { let before = u; u += c.len_utf16() as u32; before < r.start.col }).count();
            let p = ls + lead + at;
            if p >= start || candidates.iter().any(|c| c.from == p) {
                continue;
            }
            let t: String = chars[at..].iter().collect();
            if !plain_expression(&t) {
                break;
            }
            candidates.push(Candidate { from: p, text: t, statement: blank(p) });
        }
    }
    Some(Target { dot, key, candidates })
}

impl Target {
    pub fn candidates_for(&self, t: &Postfix) -> Vec<Candidate> {
        self.candidates.iter().filter(|c| c.statement || !t.statement).cloned().collect()
    }
}

/// A name for the value of `expr`: `get_user_name()` is `user_name`, `new ArrayList<>()` `arrayList`.
pub fn suggest_name(expr: &str, lang: &str) -> String {
    let snake = matches!(lang, "rust" | "python");
    let mut flat = String::new();
    let mut depth = 0;
    for c in expr.chars() {
        match c {
            '(' | '[' | '<' => depth += 1,
            ')' | ']' | '>' => depth -= 1,
            '?' | '!' | '&' | '*' => {}
            c if depth == 0 => flat.push(c),
            _ => {}
        }
    }
    let parts: Vec<&str> = flat.split(|c: char| !ident(c)).filter(|p| p.starts_with(|c: char| c.is_alphabetic() || c == '_')).collect();
    let nth = |n: usize| parts.len().checked_sub(n).map(|i| parts[i]).unwrap_or_default();
    let mut word = nth(1);
    if word == "new" {
        word = nth(2);
    }
    for p in ["get", "is", "has", "to", "as"] {
        if let Some(rest) = word.strip_prefix(p) && rest.starts_with(|c: char| c == '_' || c.is_uppercase()) {
            word = rest.trim_start_matches('_');
            break;
        }
    }
    const STOP: &[&str] = &["get", "new", "iter", "into_iter", "iter_mut", "clone", "unwrap", "expect", "to_string", "to_owned", "as_ref", "collect", "await", "toString", "valueOf", "build", "of"];
    if STOP.contains(&word) {
        word = nth(2);
    }
    if word.is_empty() {
        return String::new();
    }
    let name = if snake { joined(word, "_") } else if word.starts_with(char::is_uppercase) { decapitalize(word) } else { camel(word) };
    const KEYWORDS: &[&str] = &["if", "else", "for", "while", "do", "return", "class", "fn", "let", "const", "var", "val", "def", "func", "type", "match", "in", "is", "as", "new", "this", "self", "super", "import", "package", "struct", "enum", "impl", "trait", "loop", "break", "continue", "true", "false", "null", "nil", "None", "default", "switch", "case", "try", "catch"];
    // The variable must not shadow the expression it names.
    if KEYWORDS.contains(&name.as_str()) || name == expr { format!("{name}{}", if snake { "_value" } else { "Value" }) } else { name }
}

/// Surround With for a language: whole lines, or an expression within one.
pub fn surrounders(lang: &str, lines: bool, inline: bool) -> Vec<Surrounder> {
    let key = match lang {
        "java" | "kotlin" | "python" | "go" | "zig" | "rust" => lang,
        "typescript" | "typescriptreact" | "javascript" | "javascriptreact" | "vue" | "svelte" => "js",
        "c" | "cpp" | "csharp" | "swift" | "scala" | "dart" | "php" | "objective-c" => "cLike",
        _ => return Vec::new(),
    };
    let all = builtins().surround.get(key).map(Vec::as_slice).unwrap_or_default();
    let of = |kind: &str| all.iter().filter(|s| s.kind == kind).cloned().collect::<Vec<_>>();
    let mut out = if lines || !inline { of("statement") } else { Vec::new() };
    if inline {
        out.extend(of("expression"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(body: &str, vars: &[Variable], sel: &str, indent: &str) -> (Expanded, Vec<bool>) {
        let env = Env { functions: &|n| (n == "fileNameWithoutExtension").then(|| "sale-order".into()), selection: sel, selection_indent: indent, fixed: &[], indent, unit: "    " };
        expand(body, vars, &env)
    }
    fn var(name: &str, expression: &str, default: &str) -> Variable {
        Variable { name: name.into(), expression: expression.into(), default_value: default.into(), skip_if_defined: false }
    }
    fn at(line: &str) -> Option<Target> {
        let r = ropey::Rope::from_str(line);
        target(&r, r.len_chars(), "python")
    }

    #[test]
    fn builtin_sets_are_complete() {
        let b = builtins();
        assert!(b.live.len() > 240 && b.postfix.len() == 111 && b.groups.len() == 7);
        for t in &b.live {
            assert!(!t.abbrev.is_empty() && !t.body.is_empty() && !t.contexts.is_empty(), "{}", t.id);
        }
        let mut ids: Vec<_> = b.live.iter().map(|t| &t.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), b.live.len());
    }

    #[test]
    fn bodies_expand_with_indentation_and_linked_variables() {
        let (e, _) = ex("def main():\n\t$END$\n\n\nif x:\n\tmain()", &[], "", "  ");
        assert_eq!(e.text, "def main():\n      \n\n\n  if x:\n      main()");
        assert_eq!(e.stops, vec![vec![(18, 18)]]);
        let (e, _) = ex("for ($I$ = 0; $I$ < $N$;) { $$x }", &[var("N", "", ""), var("I", "", "\"i\"")], "", "");
        assert_eq!(e.text, "for (i = 0; i < ;) { $x }");
        assert_eq!(e.stops, vec![vec![(16, 16)], vec![(5, 6), (12, 13)], vec![(25, 25)]]);
        // A skipped variable is plain text.
        let v = Variable { skip_if_defined: true, ..var("N", "componentName(fileNameWithoutExtension())", "") };
        let (e, _) = ex("class $N$ {$END$}", &[v], "", "");
        assert_eq!((e.text.as_str(), e.stops.len()), ("class SaleOrder {}", 1));
    }

    #[test]
    fn a_selection_is_wrapped_at_its_own_depth() {
        let (e, _) = ex("try:\n\t$SELECTION$\nexcept $EXC$:\n\t$END$", &[var("EXC", "", "\"Exception\"")], "a = 1\n    if a:\n\n        b()", "    ");
        assert_eq!(e.text, "try:\n        a = 1\n        if a:\n\n            b()\n    except Exception:\n        ");
        assert_eq!(body_from("cost = $5\n        x", "    "), "cost = $$5\n    x");
    }

    #[test]
    fn expressions_and_names() {
        let e = |s: &str| evaluate(s, &|_| None, &HashMap::new());
        assert_eq!(e("capitalize(camelCase(\"sale_order line\"))"), "SaleOrderLine");
        assert_eq!(e("snakeCase('HTTPServerName')"), "http_server_name");
        assert_eq!(e("capitalizeAndUnderscore(\"a.h\")"), "A_H");
        assert_eq!(e("broken("), "");
        let t = windows::Win32::Foundation::SYSTEMTIME { wYear: 2026, wMonth: 3, wDayOfWeek: 1, wDay: 9, wHour: 14, wMinute: 5, wSecond: 0, wMilliseconds: 0 };
        assert_eq!(date(&t, "EEE d MMMM yy, hh:mm a 'o''clock'").as_str(), "Mon 9 March 26, 02:05 PM oclock");
        assert_eq!(suggest_name("self.get_user_name()", "python"), "user_name");
        assert_eq!(suggest_name("new ArrayList<String>()", "java"), "arrayList");
        assert_eq!(suggest_name("items", "python"), "items_value");
    }

    #[test]
    fn postfix_finds_the_expression() {
        let t = at("    self.env['res.partner'].search([(\"a\", \"=\", 1)]).for").unwrap();
        assert_eq!((t.key.as_str(), t.candidates[0].statement), ("for", true));
        assert_eq!(t.candidates[0].text, "self.env['res.partner'].search([(\"a\", \"=\", 1)])");
        let t = at("total > 10 and ready.if").unwrap();
        let v: Vec<_> = t.candidates.iter().map(|c| c.text.as_str()).collect();
        assert_eq!((v[0], *v.last().unwrap()), ("ready", "total > 10 and ready"));
        assert!(!t.candidates[0].statement && t.candidates.last().unwrap().statement);
        // The right side of an assignment, not the assignment.
        let t = at("x = a + b.not").unwrap();
        assert_eq!(t.candidates.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["b", "a + b"]);
        assert!(at("1.if").is_none() && at("a..b").is_none() && at(".if").is_none());
        assert!(compound("a + b") && !compound("f(a, b)[1].c"));
    }
}
