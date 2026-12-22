//! "Before launch" tasks: they run in the Run console one after another, the first failure
//! stops the launch, and the configuration itself starts when the last one succeeded.

use super::app::{App, Tool};
use crate::model::run::{Console, Launch};
use crate::model::runconfig::{self, BeforeTask, RunConfig};
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub enum Step {
    Launch(String, Launch, Box<RunConfig>),
    Show(Tool),
}

pub struct Pending {
    project: PathBuf,
    /// The configuration to launch: its position in the saved list and its id.
    index: usize,
    id: String,
    debug: bool,
    steps: std::collections::VecDeque<Step>,
    /// The running step: its console, that console's title and the task's label.
    current: Option<(Arc<Mutex<Console>>, String)>,
    ready: bool,
}

/// The list's label for a task.
pub fn label(t: &BeforeTask, all: &[RunConfig]) -> String {
    match t.kind.as_str() {
        "run" => format!("Run '{}'", all.iter().find(|c| c.id == t.target).map_or(t.target.as_str(), |c| &c.name)),
        "command" => format!("Run '{}'", t.target),
        "build" => "Build Project".into(),
        "toolWindow" => format!("Activate '{}' tool window", t.target),
        k => k.into(),
    }
}

/// The project's build command; `None` when its build system is not known.
pub fn build_command(root: &Path) -> Option<(PathBuf, Vec<String>)> {
    let has = |n: &str| root.join(n).is_file();
    let ext = |e: &str| {
        std::fs::read_dir(root).is_ok_and(|d| d.flatten().any(|f| f.path().extension().is_some_and(|x| x.eq_ignore_ascii_case(e))))
    };
    let (exe, args): (&str, &[&str]) = if has("Cargo.toml") {
        ("cargo", &["build", "--workspace"])
    } else if has("pom.xml") {
        ("mvn", &["compile"])
    } else if has("build.gradle") || has("build.gradle.kts") {
        ("gradle", &["classes"])
    } else if has("go.mod") {
        ("go", &["build", "./..."])
    } else if ext("sln") || ext("csproj") {
        ("dotnet", &["build"])
    } else if std::fs::read_to_string(root.join("package.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .is_some_and(|v| v["scripts"]["build"].is_string())
    {
        ("npm", &["run", "build"])
    } else {
        return None;
    };
    Some((exe.into(), args.iter().map(|s| s.to_string()).collect()))
}

fn shell(line: &str) -> (PathBuf, Vec<String>) {
    #[cfg(windows)]
    return ("cmd.exe".into(), vec!["/D".into(), "/S".into(), "/C".into(), line.into()]);
    #[cfg(not(windows))]
    return ("/bin/sh".into(), vec!["-c".into(), line.into()]);
}

/// The steps before `c`, with those of the configurations it runs first.
fn expand(c: &RunConfig, all: &[RunConfig], project: &Path, chain: &mut Vec<String>, out: &mut std::collections::VecDeque<Step>) -> Result<(), String> {
    if chain.contains(&c.id) {
        return Err(format!("'{}' runs itself before launch", c.name));
    }
    chain.push(c.id.clone());
    for t in &c.before {
        let launch = |(exe, args): (PathBuf, Vec<String>)| {
            Step::Launch(label(t, all), (exe, args, project.to_path_buf(), vec![]), Box::default())
        };
        match t.kind.as_str() {
            "run" => {
                let other = all.iter().find(|o| o.id == t.target).ok_or("A configuration to run before launch was removed")?;
                expand(other, all, project, chain, out)?;
                out.push_back(Step::Launch(other.name.clone(), other.launch(project)?, Box::new(other.clone())));
            }
            "command" if t.target.trim().is_empty() => return Err("The shell command to run before launch is empty".into()),
            "command" => out.push_back(launch(shell(&t.target))),
            "build" => out.push_back(launch(build_command(project).ok_or("No build system found to build the project")?)),
            "toolWindow" => {
                let tool = Tool::ALL.into_iter().find(|x| x.title() == t.target).ok_or("Unknown tool window")?;
                out.push_back(Step::Show(tool));
            }
            k => return Err(format!("Unknown before launch task '{k}'")),
        }
    }
    chain.pop();
    Ok(())
}

impl App {
    /// `true` when `all[index]` has tasks to run first; it is launched once they are done.
    pub fn before_launch(&mut self, all: &[RunConfig], index: usize, debug: bool) -> bool {
        let c = &all[index];
        if c.before.is_empty() {
            return false;
        }
        if self.prelaunch.as_ref().is_some_and(|p| p.ready && p.id == c.id) {
            self.prelaunch = None;
            return false;
        }
        let Some(project) = self.project.clone() else { return false };
        let mut steps = Default::default();
        if let Err(e) = expand(c, all, &project, &mut vec![], &mut steps) {
            self.notice(format!("Cannot start '{}'", c.name), e, 2, vec![]);
            return true;
        }
        self.prelaunch = Some(Pending { project, index, id: c.id.clone(), debug, steps, current: None, ready: false });
        self.next_step();
        true
    }

    fn next_step(&mut self) {
        while let Some(p) = &mut self.prelaunch {
            match p.steps.pop_front() {
                Some(Step::Show(t)) => self.show_tool(t),
                Some(Step::Launch(name, launch, config)) => {
                    let project = p.project.clone();
                    self.archive_run();
                    self.runner.configured(name.clone(), vec![(config.name.clone(), launch)], true, self.notify(), std::slice::from_ref(&*config), &project);
                    let console = self.runner.console.clone();
                    self.prelaunch.as_mut().unwrap().current = Some((console, name));
                    self.bottom_tool = Some(Tool::Run);
                    self.console_follow = true;
                    return;
                }
                None => {
                    p.ready = true;
                    let (index, debug, id) = (p.index, p.debug, p.id.clone());
                    // The list may have been edited while the tasks ran.
                    let all = runconfig::load(self.project.as_deref());
                    let same = all.get(index).is_some_and(|c| c.id == id);
                    match if same { Some(index) } else { all.iter().position(|c| c.id == id) } {
                        Some(i) => self.run_config(i, debug),
                        None => self.prelaunch = None,
                    }
                    return;
                }
            }
        }
    }
}

/// Wake-up hook: the running step ended.
pub fn poll(app: &mut App) {
    let Some(p) = &app.prelaunch else { return };
    if app.project.as_ref() != Some(&p.project) {
        app.prelaunch = None;
        return;
    }
    let Some((console, name)) = &p.current else { return };
    let ok = {
        let c = console.lock();
        if c.running && c.title == *name {
            return;
        }
        // Another run took the console, or the user stopped the task: the launch is off.
        c.title == *name && c.lines.iter().rev().find(|l| !l.1.is_empty()).is_some_and(|l| l.1.ends_with("exit code 0"))
    };
    if ok {
        app.next_step();
    } else {
        let name = name.clone();
        app.prelaunch = None;
        app.notice(format!("Before launch: {name}"), "The task did not succeed, so the configuration was not started.", 2, vec![]);
    }
}
