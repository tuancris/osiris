//! Recognises test commands, hands them the reporters, and narrows them to single tests.
use super::*;
use crate::model::runtypes::command_name;
use std::path::Path;

const FILES: [(&str, &str); 2] =
    [("osiris_pytest.py", include_str!("osiris_pytest.py")), ("osiris_unittest.py", include_str!("osiris_unittest.py"))];
/// More selected tests than this are run by whole files: Windows limits a command line to 32 K.
const MAX_SELECTED: usize = 150;

/// pytest options whose value is the next argument, which could look like a test path.
const VALUES: &str = " -c -k -m -o -p -r -W -n --config-file --override-ini --rootdir --confcutdir --ignore --ignore-glob --deselect \
    --pythonwarnings --lfnf --last-failed-no-failures --basetemp --junitxml --junit-xml --junitprefix --junit-prefix --log-file \
    --log-level --log-format --log-date-format --log-cli-level --log-cli-format --log-cli-date-format --log-file-level \
    --log-file-format --log-file-date-format --log-file-mode --log-auto-indent --log-disable --capture --maxfail --import-mode \
    --tb --show-capture --color --code-highlight --verbosity --durations --durations-min --assert --pdbcls --doctest-glob \
    --doctest-report --cov --cov-config --cov-report --cov-fail-under --dist --numprocesses ";

/// The test runner a command starts, and where its own arguments begin.
fn runner(program: &Path, args: &[String]) -> Option<(Kind, usize)> {
    let program = command_name(&program.to_string_lossy());
    let pytest = |s: &str| matches!(command_name(s).as_str(), "pytest" | "py.test");
    if pytest(&program) {
        return Some((Kind::Pytest, 0));
    }
    if args.iter().any(|a| a == "--test-enable" || a.starts_with("--test-tags"))
        && std::iter::once(&program).chain(args).any(|a| matches!(command_name(a).as_str(), "odoo-bin" | "odoo" | "odoo.py" | "openerp-server"))
    {
        return Some((Kind::Odoo, 0));
    }
    if let Some(i) = args.iter().position(|a| a == "-m") {
        // `script.py -m pytest` is the script's own option.
        if args[..i].iter().any(|a| a.ends_with(".py")) {
            return None;
        }
        return match args.get(i + 1)?.as_str() {
            "pytest" | "py.test" => Some((Kind::Pytest, i + 2)),
            "unittest" => Some((Kind::Unittest, i + 2)),
            _ => None,
        };
    }
    // `uv run pytest`, `poetry run pytest`.
    let run = args.iter().position(|a| a == "run")?;
    let at = run + 1 + args[run + 1..].iter().position(|a| !a.starts_with('-'))?;
    pytest(&args[at]).then_some((Kind::Pytest, at + 1))
}

/// Writes the reporters where Python can load them.
fn install() -> Option<PathBuf> {
    let dir = crate::state::data_dir().unwrap_or_else(std::env::temp_dir).join("testing");
    std::fs::create_dir_all(&dir).ok()?;
    for (name, text) in FILES {
        let path = dir.join(name);
        if std::fs::read_to_string(&path).ok().as_deref() != Some(text) {
            std::fs::write(&path, text).ok()?;
        }
    }
    Some(dir)
}

fn add_env(env: &mut Vec<(String, String)>, key: &str, sep: char, first: &str) {
    let old = env.iter().rev().find(|e| e.0.eq_ignore_ascii_case(key)).map(|e| e.1.clone()).or_else(|| std::env::var(key).ok());
    env.push((key.into(), match old.filter(|o| !o.is_empty()) {
        Some(o) => format!("{first}{sep}{o}"),
        None => first.into(),
    }));
}

/// Changes a test command so that it reports to the test tree; `None` for any other command.
pub fn prepare(launch: &mut Launch) -> Option<TestRun> {
    let (kind, at) = runner(&launch.0, &launch.1)?;
    let info = ["--help", "-h", "--version", "-V", "--collect-only", "--co", "--fixtures", "--markers"];
    if launch.1[at..].iter().any(|a| info.contains(&a.as_str())) {
        return None;
    }
    let base = launch.clone();
    if kind != Kind::Odoo {
        let dir = install()?;
        if kind == Kind::Pytest {
            add_env(&mut launch.3, "PYTHONPATH", if cfg!(windows) { ';' } else { ':' }, &dir.to_string_lossy());
            add_env(&mut launch.3, "PYTEST_PLUGINS", ',', "osiris_pytest");
        } else {
            launch.1.splice(at - 2..at, [dir.join("osiris_unittest.py").to_string_lossy().into_owned()]);
        }
    }
    Some(TestRun::new(kind, base, kind != Kind::Odoo))
}

/// The command of `run` for only the tests (or suites) `nodes`.
pub fn select(run: &TestRun, nodes: &[usize]) -> Option<Launch> {
    let (program, args, cwd, env) = &run.base;
    let (kind, at) = runner(program, args)?;
    let (mut own, mut rest) = (args[..at].to_vec(), args[at..].iter());
    let mut env = env.clone();
    let mut ids: Vec<String> = Vec::new();
    for &n in nodes {
        let mut path = run.tree.path(n);
        if nodes.len() > MAX_SELECTED {
            path.truncate(1);
        }
        let id = match kind {
            Kind::Pytest => {
                let case = if path.len() > 1 && path[path.len() - 1].starts_with('[') { path.pop() } else { None };
                let file = run.root.join(path.first()?).to_string_lossy().into_owned();
                path[0] = &file;
                path.join("::") + case.unwrap_or_default()
            }
            // Without the subtest, which cannot run alone.
            Kind::Unittest => path[..path.len().min(3)].join("."),
            Kind::Odoo => return None,
        };
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return None;
    }
    if kind == Kind::Pytest {
        while let Some(a) = rest.next() {
            if a == "-k" {
                rest.next();
            } else if a.starts_with('-') && !a.starts_with("-k") {
                own.push(a.clone());
                if VALUES.contains(&format!(" {a} ")) {
                    own.extend(rest.next().cloned());
                }
            }
        }
    } else {
        while let Some(a) = rest.next() {
            match a.as_str() {
                "-k" | "-s" | "-p" | "-t" | "--start-directory" | "--pattern" | "--top-level-directory" => {
                    rest.next();
                }
                "--durations" => own.extend([a.clone()].into_iter().chain(rest.next().cloned())),
                a if ["-k", "-s", "-p", "-t", "--start-", "--pattern", "--top-"].iter().any(|p| a.starts_with(p)) => {}
                a if a.starts_with('-') => own.push(a.into()),
                _ => {}
            }
        }
        env.extend(run.top.iter().map(|t| ("OSIRIS_TEST_TOP".to_owned(), t.clone())));
    }
    own.extend(ids);
    Some((program.clone(), own, cwd.clone(), env))
}

/// Arguments that run `name` (`Class::test`) of the module `file` with the project's test runner
/// (Settings › Python › Testing); Autodetect takes unittest for a module of unittest tests.
pub fn python_target(project: &Path, file: &Path, text: &str, name: &str) -> Vec<String> {
    let imports = |m: &str| {
        text.lines().map(str::trim_start).any(|l| {
            l.strip_prefix("import ").or_else(|| l.strip_prefix("from ")).is_some_and(|l| l.split([' ', '.', ',']).next() == Some(m))
        })
    };
    let unittest = match crate::state::options().languages.python.test_runner.as_str() {
        "unittest" => true,
        "pytest" => false,
        _ => imports("unittest") && !imports("pytest"),
    };
    let module = file.strip_prefix(project).ok().map(|p| p.with_extension("")).map(|p| {
        p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>()
    });
    // A folder such as `my-addons` cannot be in a dotted name.
    let dotted = module.filter(|m| m.iter().all(|p| !p.starts_with(|c: char| c.is_ascii_digit()) && p.chars().all(|c| c.is_alphanumeric() || c == '_')));
    match dotted.filter(|_| unittest) {
        Some(m) => vec!["-m".into(), "unittest".into(), format!("{}.{}", m.join("."), name.replace("::", "."))],
        None => vec!["-m".into(), "pytest".into(), format!("{}::{name}", file.display())],
    }
}
