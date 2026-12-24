//! Odoo's own test runner, read from the server log.
use super::*;
use regex::Regex;
use std::sync::LazyLock;

/// The test that runs now, and the failure whose traceback lines follow.
#[derive(Default)]
pub struct Odoo {
    now: Option<(Vec<String>, Option<f64>)>,
    section: Option<(usize, String, bool)>,
}

static HEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\S+\s+\|\s)?\d{4}-\d\d-(\d\d) (\d\d):(\d\d):(\d\d)[,.](\d{3}) \d+ ([A-Z]+) (\S+) ([\w.]+): ?(.*)$").unwrap()
});
static FRAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"File "([^"]+)", line (\d+), in (\S+)"#).unwrap());
/// The lines that close a module's tests: the summary, or its time.
static DONE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\d+ failed, \d+ error|\d+ (?:post-)?tests? in [\d.]+s|^\S+: \d+ tests [\d.]+s \d+ queries|^Ran \d+ tests?|^\d+ post-tests").unwrap()
});
static IN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\w+) \(([\w.]+)\)").unwrap());

/// `odoo.addons.sale.tests.test_sale` → `sale.tests.test_sale`.
fn module(logger: &str) -> String {
    let m = logger.strip_prefix("odoo.addons.").or_else(|| logger.strip_prefix("openerp.addons.")).unwrap_or(logger);
    // Log lines of a test case itself: `….test_sale.TestSale`, `….TestSale.browser`.
    m.split('.').take_while(|p| !p.starts_with(char::is_uppercase)).collect::<Vec<_>>().join(".")
}

/// Module, class and method of `TestSale.test_a`, `Subtest TestSale.test_a (i=1)`, `setUpClass (….TestSale)`.
fn path_of(desc: &str, logger: &str) -> Vec<String> {
    let desc = desc.trim();
    if let Some(m) = IN.captures(desc) {
        let full = module(&m[2]);
        let class = m[2].split('.').skip_while(|p| !p.starts_with(char::is_uppercase)).collect::<Vec<_>>();
        let mut path = vec![full];
        let class = if class.last() == Some(&&m[1]) { &class[..class.len() - 1] } else { &class[..] };
        if !class.is_empty() {
            path.push(class.join("."));
        }
        if !matches!(&m[1], "setUpClass" | "tearDownClass" | "setUpModule" | "tearDownModule") {
            path.push(m[1].into());
        }
        return path;
    }
    let (desc, sub) = match desc.strip_prefix("Subtest ") {
        Some(d) => d.split_once(' ').map_or((d, None), |(d, s)| (d, Some(s))),
        None => (desc.split_whitespace().next().unwrap_or(desc), None),
    };
    let mut path = vec![module(logger)];
    match desc.rsplit_once('.') {
        Some((c, t)) => path.extend([c.to_owned(), t.to_owned()]),
        None => path.push(desc.into()),
    }
    path.extend(sub.map(str::to_owned));
    path
}

impl Odoo {
    fn close(&mut self, t: &mut Tree, at: Option<f64>) {
        if let Some((path, from)) = self.now.take() {
            let ms = from.zip(at).map(|(a, b)| if b < a { b + 86_400_000.0 - a } else { b - a });
            t.end(&path, Status::Passed, ms);
        }
    }
    fn locate(t: &mut Tree, n: usize, path: &[String]) {
        t.nodes[n].loc.get_or_insert(Loc { path: format!("odoo.addons.{}", path[0]), module: true, line: None });
    }
}

impl Odoo {
    pub fn feed(&mut self, t: &mut Tree, s: Stream, line: &str) {
        let Some(m) = HEAD.captures(line) else {
            let line = line.split_once(" | ").filter(|(a, _)| !a.is_empty() && !a.trim_end().contains(' ')).map_or(line, |p| p.1);
            if let Some((n, name, own)) = &mut self.section {
                t.push(*n, Stream::Err, line);
                if let Some(f) = FRAME.captures(line) {
                    // The innermost line of the test method, else of its file, else anything outside Odoo's core.
                    let is = &f[3] == name.as_str();
                    if is || !*own && f[1].contains("tests") && !f[1].replace('\\', "/").contains("/odoo/tests/") {
                        *own = is;
                        t.nodes[*n].loc = Some(Loc::at(&f[1], f[2].parse().unwrap_or(1)));
                    }
                }
            } else if let Some((path, _)) = &self.now {
                let n = t.node(path);
                t.push(n, s, line);
            }
            return;
        };
        self.section = None;
        let num = |i: usize| m[i].parse::<f64>().unwrap_or(0.0);
        let at = Some(((num(2) * 60.0 + num(3)) * 60.0 + num(4)) * 1000.0 + num(5));
        let (logger, msg) = (&m[8], m[9].trim_end());
        let test_logger = logger.contains(".tests.") || logger.contains(".test_");
        if test_logger && let Some(d) = msg.strip_prefix("Starting ").and_then(|d| d.trim_end_matches('.').strip_suffix(' ')) {
            self.close(t, at);
            let path = path_of(d, logger);
            let n = t.start(&path);
            Self::locate(t, n, &path);
            t.push(n, Stream::Out, line);
            self.now = Some((path, at));
        } else if let Some((flavour, d)) = msg.split_once(": ").filter(|(f, _)| matches!(*f, "FAIL" | "ERROR") && &m[6] == "ERROR") {
            let path = path_of(d, logger);
            // A subtest fails its test; the test goes on.
            let ms = None;
            let n = t.end(&path, Status::Failed, ms);
            Self::locate(t, n, &path);
            t.push(n, Stream::Err, &format!("{flavour}: {d}"));
            if path.len() == 4 {
                t.end(&path[..3], Status::Failed, None);
            }
            self.section = Some((n, path.get(2).cloned().unwrap_or_else(|| "setUpClass".into()), false));
        } else if let Some((d, why)) = msg.strip_prefix("skipped ").and_then(|d| d.split_once(" : ")).filter(|_| test_logger) {
            let path = path_of(d, logger);
            let n = t.end(&path, Status::Skipped, None);
            Self::locate(t, n, &path);
            t.push(n, Stream::System, &format!("Skipped: {why}"));
            if self.now.as_ref().is_some_and(|x| x.0 == path) {
                self.now = None;
            }
        } else if DONE.is_match(msg) && !test_logger || msg.starts_with("Ran ") {
            self.close(t, at);
        } else if let Some((path, _)) = &self.now {
            if msg.trim_matches('=').is_empty() && !msg.is_empty() {
                return;
            }
            let n = t.node(path);
            t.push(n, s, line);
        }
    }
    /// The process ended.
    pub fn end(&mut self) {
        // Stopped in the middle of a test: `finish` marks it.
        self.now = None;
    }
}
