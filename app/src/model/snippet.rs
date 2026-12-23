//! LSP snippets: `$1`, `${1:default}`, `${1|a,b|}`, `$0`, `${VAR:default}` and `\$` escapes,
//! expanded into plain text plus the tab stops the caret walks through.

use std::collections::BTreeMap;

#[derive(Debug, Default, PartialEq)]
pub struct Expanded {
    pub text: String,
    /// Tab stops in visiting order (`$0` last); each holds its mirrored char ranges in `text`.
    pub stops: Vec<Vec<(usize, usize)>>,
}

struct Parser<'a> {
    s: Vec<char>,
    i: usize,
    out: String,
    len: usize,
    stops: BTreeMap<u32, Vec<(usize, usize)>>,
    defaults: BTreeMap<u32, String>,
    vars: &'a dyn Fn(&str) -> Option<String>,
    indent: &'a str,
}

impl Parser<'_> {
    fn push(&mut self, c: char) {
        self.out.push(c);
        self.len += 1;
        if c == '\n' {
            for c in self.indent.chars() {
                self.out.push(c);
                self.len += 1;
            }
        }
    }
    fn push_str(&mut self, s: &str) {
        for c in s.chars() {
            self.push(c);
        }
    }
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }
    fn take_while(&mut self, f: impl Fn(char) -> bool) -> String {
        let a = self.i;
        while self.peek().is_some_and(&f) {
            self.i += 1;
        }
        self.s[a..self.i].iter().collect()
    }
    fn stop(&mut self, n: u32, a: usize) {
        self.stops.entry(n).or_default().push((a, self.len));
    }

    fn seq(&mut self, inside: bool) {
        while let Some(c) = self.peek() {
            if inside && c == '}' {
                return;
            }
            self.i += 1;
            match c {
                '\\' if self.peek().is_some_and(|n| matches!(n, '$' | '}' | '\\')) => {
                    let n = self.s[self.i];
                    self.i += 1;
                    self.push(n);
                }
                '\r' => {}
                '$' => {
                    let back = self.i;
                    if !self.dollar() {
                        self.i = back;
                        self.push('$');
                    }
                }
                c => self.push(c),
            }
        }
    }

    /// After `$`. `false` when it is just a dollar sign.
    fn dollar(&mut self) -> bool {
        let braces = self.peek() == Some('{');
        self.i += braces as usize;
        let digits = self.take_while(|c| c.is_ascii_digit());
        let name = if digits.is_empty() { self.take_while(|c| c == '_' || c.is_ascii_alphanumeric()) } else { String::new() };
        if digits.is_empty() && name.is_empty() {
            return false;
        }
        let n = digits.parse::<u32>().ok();
        let a = self.len;
        let value = if n.is_none() { (self.vars)(&name) } else { None };
        if !braces {
            match n {
                Some(n) => {
                    let mirror = self.defaults.get(&n).cloned().unwrap_or_default();
                    self.push_str(&mirror);
                    self.stop(n, a);
                }
                None => self.push_str(&value.unwrap_or_default()),
            }
            return true;
        }
        match self.peek() {
            Some(':') => {
                self.i += 1;
                let mark = self.out.len();
                self.seq(true);
                if let Some(v) = value {
                    self.out.truncate(mark);
                    self.len = a;
                    self.push_str(&v);
                }
                if let Some(n) = n {
                    self.defaults.entry(n).or_insert_with(|| self.out[mark..].to_owned());
                }
            }
            Some('|') => {
                self.i += 1;
                let first = self.take_while(|c| c != ',' && c != '|');
                self.take_while(|c| c != '|');
                self.i += 1;
                self.push_str(&first);
                if let Some(n) = n {
                    self.defaults.entry(n).or_insert(first);
                }
            }
            Some('/') => {
                // A transform: keep the plain value.
                let mut depth = 0;
                while let Some(c) = self.peek() {
                    match c {
                        '\\' => self.i += 1,
                        '{' => depth += 1,
                        '}' if depth == 0 => break,
                        '}' => depth -= 1,
                        _ => {}
                    }
                    self.i += 1;
                }
                self.push_str(&value.unwrap_or_default());
            }
            _ => match (n, value) {
                (Some(n), _) => {
                    let mirror = self.defaults.get(&n).cloned().unwrap_or_default();
                    self.push_str(&mirror);
                }
                (None, v) => self.push_str(&v.unwrap_or_default()),
            },
        }
        if self.peek() == Some('}') {
            self.i += 1;
        }
        if let Some(n) = n {
            self.stop(n, a);
        }
        true
    }
}

/// Expands `src`; every new line gets `indent` (the indentation of the line it goes into).
pub fn expand(src: &str, indent: &str, vars: &dyn Fn(&str) -> Option<String>) -> Expanded {
    let mut p = Parser { s: src.chars().collect(), i: 0, out: String::new(), len: 0, stops: BTreeMap::new(), defaults: BTreeMap::new(), vars, indent };
    p.seq(false);
    let end = p.stops.remove(&0).unwrap_or_else(|| vec![(p.len, p.len)]);
    let mut stops: Vec<_> = p.stops.into_values().collect();
    stops.push(end);
    Expanded { text: p.out, stops }
}

/// The tab stops of an inserted snippet, in document chars, while the user fills them in.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub stops: Vec<Vec<(usize, usize)>>,
    pub current: usize,
    /// Document length the ranges are valid for.
    pub len: usize,
}

impl Session {
    pub fn new(e: &Expanded, at: usize, len: usize) -> Option<Session> {
        (e.stops.len() > 1).then(|| Session { stops: e.stops.iter().map(|s| s.iter().map(|(a, b)| (a + at, b + at)).collect()).collect(), current: 0, len })
    }

    /// Follows an edit made at the current stop. `false` when the caret left it: the snippet is over.
    pub fn follow(&mut self, caret: usize, len: usize) -> bool {
        let copies = self.stops[self.current].len() as isize;
        let delta = len as isize - self.len as isize;
        if delta % copies != 0 {
            return false;
        }
        let each = delta / copies;
        let active = self.stops[self.current].clone();
        let grown = |k: usize| -> (usize, usize) {
            let (a, b) = active[k];
            let shift = each * active.iter().filter(|r| r.0 < a).count() as isize;
            ((a as isize + shift) as usize, (b as isize + shift + each).max(a as isize + shift) as usize)
        };
        if !(0..active.len()).map(grown).any(|(a, b)| caret >= a && caret <= b) {
            return false;
        }
        for (i, stop) in self.stops.iter_mut().enumerate() {
            for (k, r) in stop.iter_mut().enumerate() {
                if i == self.current {
                    *r = grown(k);
                    continue;
                }
                let shift = |p: usize| p as isize + each * active.iter().filter(|e| e.1 <= p && (e.0 < p || i > self.current)).count() as isize;
                *r = (shift(r.0).max(0) as usize, shift(r.1).max(0) as usize);
            }
        }
        self.len = len;
        true
    }

    /// Moves to the next (or previous) stop and returns its ranges and whether the snippet is done.
    pub fn step(&mut self, back: bool) -> (Vec<(usize, usize)>, bool) {
        self.current = if back { self.current.saturating_sub(1) } else { (self.current + 1).min(self.stops.len() - 1) };
        (self.stops[self.current].clone(), self.current + 1 == self.stops.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(s: &str) -> Expanded {
        expand(s, "", &|v| (v == "TM_FILENAME").then(|| "a.py".into()))
    }

    #[test]
    fn stops_defaults_and_escapes() {
        assert_eq!(ex("print(${1:value})$0"), Expanded { text: "print(value)".into(), stops: vec![vec![(6, 11)], vec![(12, 12)]] });
        assert_eq!(ex("foo($1, ${2})").stops, vec![vec![(4, 4)], vec![(6, 6)], vec![(7, 7)]]);
        assert_eq!(ex("a\\$b $5x").text, "a$b x");
        assert_eq!(ex("${1|on,off|}").text, "on");
        assert_eq!(ex("$TM_FILENAME ${X:none} ${TM_FILENAME:z}").text, "a.py none a.py");
        assert_eq!(ex("${1:a${2:b}c}").stops, vec![vec![(0, 3)], vec![(1, 2)], vec![(3, 3)]]);
        assert_eq!(ex("cost $").text, "cost $");
    }

    #[test]
    fn mirrors_and_indentation() {
        let e = expand("for ${1:i} in $2:\n\t$1$0", "    ", &|_| None);
        assert_eq!(e.text, "for i in :\n    \ti");
        assert_eq!(e.stops[0], vec![(4, 5), (16, 17)]);
    }

    #[test]
    fn a_session_follows_typing() {
        // f(|a|, |b|)
        let e = ex("f(${1:a}, ${2:b})");
        let mut s = Session::new(&e, 10, 100).unwrap();
        assert_eq!(s.stops[0], vec![(12, 13)]);
        // "a" replaced by "xyz".
        assert!(s.follow(15, 102));
        assert_eq!(s.stops[0], vec![(12, 15)]);
        assert_eq!(s.step(false), (vec![(17, 18)], false));
        assert_eq!(s.step(false), (vec![(19, 19)], true));
        assert_eq!(s.step(true).0, vec![(17, 18)]);
        // An edit elsewhere ends it.
        assert!(!s.follow(3, 103));
        assert!(Session::new(&ex("plain"), 0, 5).is_none());
    }

    #[test]
    fn an_empty_stop_next_to_another_moves_right() {
        let mut s = Session::new(&ex("${1}${2}"), 0, 0).unwrap();
        assert!(s.follow(2, 2));
        assert_eq!(s.stops, vec![vec![(0, 2)], vec![(2, 2)], vec![(2, 2)]]);
    }
}
