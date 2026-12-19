use super::*;
use crate::model::dap::{self, Dap};
use crate::win::{sys, with_app};
use std::{cell::RefCell, collections::HashSet, process::Command};
thread_local! {static TEMP:RefCell<HashSet<(PathBuf,usize)>>=RefCell::new(HashSet::new());}
pub fn on_stopped(a: &mut App, p: Option<&Path>, line: usize) {
    let Some(p) = p else { return };
    if TEMP.with(|s| s.borrow_mut().remove(&(p.into(), line))) {
        let set = a.ide.breakpoints.entry(p.into()).or_default();
        set.remove(&line);
        if let Some(d) = &mut a.ide.dap {
            d.set_breakpoints(p, set)
        }
        for (d, _) in &mut a.ide.background {
            d.set_breakpoints(p, set)
        }
    }
}
pub fn step_targets(a: &mut App, t: Vec<(i64, String)>) {
    if t.is_empty() {
        a.flash("No step targets");
        return;
    }
    let label = t.iter().enumerate().map(|(i, (_, s))| format!("{}: {}", i + 1, s)).collect::<Vec<_>>().join("   ");
    a.open_dialog(Box::new(InputDialog::new("Smart Step Into", &label, "1", move |a, v| {
        if let Some((id, _)) = v.trim().parse::<usize>().ok().and_then(|i| i.checked_sub(1)).and_then(|i| t.get(i))
            && let Some(d) = &mut a.ide.dap
        {
            d.step_into_target(*id)
        } else {
            a.flash("Invalid target")
        }
    })))
}
pub fn supports(c: &str) -> bool {
    matches!(
        c,
        "vim.toggle"
            | "debug.attachToProcess"
            | "debug.forceStepOver"
            | "debug.forceStepInto"
            | "debug.smartStepInto"
            | "debug.forceRunToCursor"
            | "debug.resetFrame"
            | "debug.reloadChangedClasses"
            | "debug.toggleTemporaryBreakpoint"
            | "debug.toggleMethodBreakpoint"
            | "debug.toggleFieldWatchpoint"
            | "run.updateApplication"
            | "help.showLog"
            | "toolwindow.closeContent"
            | "editor.openInOppositeGroup"
            | "window.mergeAllWindows"
            | "window.detachTab"
            | "profiler.openSnapshot"
            | "window.next"
            | "window.previous"
            | "window.nextTab"
            | "window.previousTab"
            | "svn.copyUrl"
            | "svn.configureBranches"
            | "app.installCli"
            | "app.uninstallCli"
    )
}
pub fn execute(h: HWND, c: &'static str) {
    if c == "profiler.openSnapshot" {
        if let Some(p) = sys::pick(h, false) {
            with_app(|a| crate::win::panels::open_snapshot(a,&p));
        }
        return;
    }
    with_app(|a| {
        let loc = a.doc().and_then(|d| Some((d.doc.path.clone()?, d.doc.line_col(d.doc.caret).0)));
        match c {
            "vim.toggle" => crate::win::vim::toggle(a),
            "run.updateApplication" => a.rerun_console(),
            "debug.attachToProcess" => a.open_dialog(Box::new(InputDialog::new(
                "Attach to Process",
                "Python debugpy address (host:port)",
                "127.0.0.1:5678",
                |a, v| {
                    let Some((host, port)) = v.trim().rsplit_once(':') else {
                        a.flash("Enter host:port");
                        return;
                    };
                    if host.is_empty() || port.parse::<u16>().unwrap_or(0) == 0 {
                        a.flash("Invalid address");
                        return;
                    }
                    let root = a.project.clone().unwrap_or_default();
                    let pp = [("host".into(), host.into()), ("port".into(), port.into())].into_iter().collect();
                    match Dap::attach(
                        "python-remote",
                        &pp,
                        &root,
                        &crate::model::run::python_for(&root),
                        true,
                        a.ide.breakpoints.clone(),
                        a.notify(),
                    ) {
                        Ok(d) => {
                            a.install_debug(d);
                            a.bottom_tool = Some(Tool::Debug)
                        }
                        Err(e) => a.flash(e.to_string()),
                    }
                },
            ))),
            "debug.toggleTemporaryBreakpoint" => {
                if let Some((p, l)) = loc {
                    if TEMP.with(|s| s.borrow_mut().remove(&(p.clone(), l))) {
                        a.toggle_breakpoint_at(l)
                    } else if a.ide.breakpoints.get(&p).is_some_and(|s| s.contains(&l)) {
                        a.flash("A permanent breakpoint already exists here")
                    } else {
                        a.toggle_breakpoint_at(l);
                        TEMP.with(|s| s.borrow_mut().insert((p, l)));
                    }
                }
            }
            "debug.toggleMethodBreakpoint" | "debug.toggleFieldWatchpoint" => {
                a.open_dialog(Box::new(InputDialog::new(
                    "Breakpoint",
                    if c == "debug.toggleMethodBreakpoint" { "Function name" } else { "Field expression" },
                    "",
                    move |a, v| {
                        if c == "debug.toggleMethodBreakpoint" {
                            let added = dap::toggle_function_breakpoint(v.trim());
                            if let Some(d) = &mut a.ide.dap {
                                d.send_function_breakpoints()
                            }
                            a.flash(if added { "Method breakpoint added" } else { "Method breakpoint removed" })
                        } else if let Some(d) = &mut a.ide.dap {
                            if let Err(e) = d.watch_field(v.trim()) {
                                a.flash(e)
                            }
                        } else {
                            a.flash("Pause the debugger first")
                        }
                    },
                )))
            }
            "toolwindow.closeContent" => {
                let t = match a.focus {
                    Focus::Panel(t) => Some(t),
                    _ => a.bottom_tool.or(a.right_tool).or(a.left_tool),
                };
                if t==Some(Tool::Terminal){
                    a.with_panel(Tool::Terminal,|p,a|p.action(a,crate::win::terminal::A_CLOSE));
                }else if t == Some(Tool::Run) {
                    a.close_run(a.run_tab, false)
                } else if let Some(t) = t {
                    a.hide_tool(t)
                }
            }
            "editor.openInOppositeGroup" => {
                if a.doc().is_none(){a.flash("Open a file first");return}
                if a.split.is_none() {
                    a.split_editor(false)
                } else {
                    let i = a.active;
                    let g = a.docs[i].secondary;
                    if let Some(other) = a.docs.iter().find(|d| d.secondary != g) {
                        a.docs[i].secondary = other.secondary;
                    }
                }
            }
            "window.detachTab" => {
                if let Some((p, _)) = loc {
                    if a.docs[a.active].doc.dirty() {
                        a.flash("Save changes before moving this tab")
                    } else {
                        match crate::win::open_workbench(p, a.project.clone()) {
                            Ok(_) => a.close_tab(a.active),
                            Err(e) => a.flash(e.to_string()),
                        }
                    }
                }
            }
            "help.showLog" => {
                if let Some(p) = crate::state::data_dir() {
                    let _ = Command::new(if cfg!(windows) { "explorer.exe" } else { "/usr/bin/open" }).arg(p).spawn();
                }
            }
            "window.mergeAllWindows" | "window.next" | "window.previous" | "window.nextTab" | "window.previousTab" => unsafe {
                #[cfg(target_os = "macos")]
                {
                    let result = if c == "window.mergeAllWindows" {
                        windows::mac::merge_workbench_windows(h)
                    } else {
                        windows::mac::switch_workbench_window(h, c.contains("previous"), c.ends_with("Tab"))
                    };
                    if !result {
                        a.flash("No other project window");
                    }
                }
                #[cfg(windows)]
                {
                use windows::Win32::UI::WindowsAndMessaging::*;
                let mut w = h;
                let dir = if c.contains("previous") { GW_HWNDPREV } else { GW_HWNDNEXT };
                let mut list = vec![];
                while let Ok(n) = GetWindow(w, GW_HWNDFIRST) {
                    w = n;
                    loop {
                        let mut b = [0u16; 80];
                        let len = GetClassNameW(w, &mut b);
                        if String::from_utf16_lossy(&b[..len as usize]) == "OsirisWorkbench"
                            && IsWindowVisible(w).as_bool()
                        {
                            list.push(w)
                        }
                        let Ok(n) = GetWindow(w, GW_HWNDNEXT) else { break };
                        w = n;
                    }
                    break;
                }
                let key = windows::core::w!("Osiris.ProjectGroup");
                list.sort_by_key(|w| w.0 as usize);
                if c == "window.mergeAllWindows" {
                    if list.len() < 2 {
                        a.flash("Open another project window first");
                        return;
                    }
                    let mut rect = windows::Win32::Foundation::RECT::default();
                    if GetWindowRect(h, &mut rect).is_err() {
                        return;
                    }
                    for &win in &list {
                        let _ = SetPropW(win, key, Some(windows::Win32::Foundation::HANDLE(h.0)));
                        if win != h {
                            let _ = ShowWindowAsync(win, SW_SHOWNOACTIVATE);
                            let _ = SetWindowPos(
                                win,
                                Some(h),
                                rect.left,
                                rect.top,
                                rect.right - rect.left,
                                rect.bottom - rect.top,
                                SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                            );
                        }
                    }
                    a.flash(format!("Grouped {} windows. Use Next Project Tab to switch", list.len()));
                    return;
                }
                if c.ends_with("Tab") {
                    let group = GetPropW(h, key);
                    if group.is_invalid() {
                        a.flash("Merge project windows first");
                        return;
                    }
                    list.retain(|w| GetPropW(*w, key) == group);
                }
                if let Some(i) = list.iter().position(|w| *w == h)
                    && list.len() > 1
                {
                    let n = list[(i + if dir == GW_HWNDPREV { list.len() - 1 } else { 1 }) % list.len()];
                    if IsIconic(n).as_bool() {
                        let _ = ShowWindowAsync(n, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(n);
                } else {
                    a.flash("No other project window")
                }
                }
            },
            "svn.copyUrl" | "svn.configureBranches" | "app.installCli" | "app.uninstallCli" => {
                utility(a, c, loc.map(|x| x.0))
            }
            _ => {
                let Some(d) = &mut a.ide.dap else {
                    a.flash("Start debugging first");
                    return;
                };
                if d.state != dap::State::Stopped && c != "debug.reloadChangedClasses" {
                    a.flash("Pause the debugger first");
                    return;
                }
                let result = match c {
                    "debug.resetFrame" => d.restart_frame(),
                    "debug.reloadChangedClasses" => d.redefine_classes(),
                    "debug.smartStepInto" => d.step_in_targets(),
                    "debug.forceRunToCursor" => {
                        if let Some((p, l)) = loc {
                            d.force_run_to_line(&p, l)
                        }
                        Ok(())
                    }
                    _ => {
                        d.force_step(c == "debug.forceStepInto");
                        Ok(())
                    }
                };
                if let Err(e) = result {
                    a.flash(e)
                }
            }
        }
    });
}
fn utility(a: &mut App, c: &str, p: Option<PathBuf>) {
    use crate::compat::CommandExt;
    if c == "svn.configureBranches" {
        let Some(root) = a.project.clone() else { return };
        let Some(dir) = crate::state::data_dir() else { return };
        let f = dir.join("svn-branches.json");
        let mut m: std::collections::BTreeMap<PathBuf, String> =
            std::fs::read(&f).ok().and_then(|v| serde_json::from_slice(&v).ok()).unwrap_or_default();
        let v = m.get(&root).cloned().unwrap_or_default();
        a.open_dialog(Box::new(InputDialog::new("Subversion", "Branches URL", &v, move |a, s| {
            m.insert(root.clone(), s);
            if let Err(e) = std::fs::write(&f, serde_json::to_vec(&m).unwrap()) {
                a.flash(e.to_string())
            } else {
                a.flash("Branches URL saved")
            }
        })));
        return;
    }
    #[cfg(target_os = "macos")]
    if matches!(c, "app.installCli" | "app.uninstallCli") {
        match cli_link(c == "app.installCli") {
            Ok(message) => a.flash(message),
            Err(error) => a.flash(error.to_string()),
        }
        return;
    }
    let mut cmd = if c == "svn.copyUrl" {
        let mut cmd = Command::new("svn");
        cmd.args(["info", "--non-interactive", "--show-item", "url", "--"])
            .arg(p.or(a.project.clone()).unwrap_or_default());
        cmd
    } else {
        let mut cmd = Command::new("reg.exe");
        let install = c == "app.installCli";
        cmd.args([
            if install { "add" } else { "delete" },
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\App Paths\osiris.exe",
            "/f",
        ]);
        if install {
            cmd.args(["/ve", "/d"]).arg(std::env::current_exe().unwrap_or_default());
        }
        cmd
    };
    match cmd.creation_flags(0x08000000).output() {
        Ok(o) if o.status.success() => {
            if c == "svn.copyUrl" {
                sys::clipboard_set(a.hwnd, String::from_utf8_lossy(&o.stdout).trim());
                a.flash("URL copied")
            } else {
                a.flash("Windows App Paths updated")
            }
        }
        Ok(o) => a.flash(String::from_utf8_lossy(&o.stderr).to_string()),
        Err(e) => a.flash(e.to_string()),
    }
}

#[cfg(target_os = "macos")]
fn cli_link(install: bool) -> std::io::Result<String> {
    use std::io::{Error, ErrorKind};

    let home = std::env::var_os("HOME").ok_or_else(|| Error::new(ErrorKind::NotFound, "Home directory is unavailable"))?;
    let link = PathBuf::from(home).join(".local/bin/osiris");
    let exe = std::env::current_exe()?;
    match std::fs::read_link(&link) {
        Ok(target) if target == exe => {
            if !install {
                std::fs::remove_file(&link)?;
                return Ok("Osiris CLI link removed".into());
            }
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {
            if !install {
                return Ok("Osiris CLI link is already absent".into());
            }
            std::fs::create_dir_all(link.parent().unwrap())?;
            std::os::unix::fs::symlink(&exe, &link)?;
        }
        _ => return Err(Error::new(ErrorKind::AlreadyExists, format!("{} belongs to another installation", link.display()))),
    }
    Ok(format!("Osiris CLI available at {}", link.display()))
}
