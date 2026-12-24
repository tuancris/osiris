use super::*;
use crate::win::settings::SettingsDialog;
use crate::win::panel::Dialog;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

fn window(w: f32, h: f32) -> App {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris servers test"), WS_POPUP, 0, 0, w as i32, h as i32, None, None, None, None).unwrap();
        let mut a = App::new(hwnd, crate::win::gfx::Gfx::new(hwnd, 96.0).unwrap(), true);
        (a.width, a.height, a.active_window) = (w, h, true);
        a
    }
}

fn info(display: &str, status: Status) -> Info {
    Info { display: display.into(), status, can_install: true, can_uninstall: status == Status::Installed, ..Info::default() }
}

#[test]
fn choosing_a_server_is_staged_and_keeps_other_fields() {
    let mut a = window(1200.0, 800.0);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("settings.toml"), "[languageServers.ty]\nargs = [\"server\"]\n").unwrap();
    let mut form = Form::with_dir(dir.path(), None);
    let g = SettingsScope::Global;
    let mut p = Page { loaded: true, seen: model::changes(), ..Page::default() };
    for (tool, s) in [("basedpyright", Status::Missing), ("pyright", Status::Missing), ("ty", Status::Installed), ("pylsp", Status::OnPath), ("debugpy", Status::Missing)] {
        p.infos.insert(tool, info(tool, s));
    }
    // jedi can neither be installed nor was it found: no row.
    let names = p.servers(p.lang);
    assert_eq!(names, ["basedpyright", "pyright", "ty", "pylsp"]);
    assert_eq!(p.runs(&form, g, &names), Some("ty"));
    assert!(!p.ready(&form, g, p.lang), "no debugger yet");

    p.click(&mut a, &mut form, g, ONLY + 3);
    assert_eq!(p.runs(&form, g, &names), Some("pylsp"));
    assert_eq!(model::choice(&names, |n| on(&form, g, n)), Choice::Only("pylsp"));
    p.click(&mut a, &mut form, g, OFF);
    assert_eq!(p.runs(&form, g, &names), None);
    assert!(form.dirty());
    assert!(form.apply().is_empty());
    let text = std::fs::read_to_string(dir.path().join("settings.toml")).unwrap();
    assert!(text.contains("enabled = false") && text.contains("args = [\"server\"]"), "{text}");
    p.click(&mut a, &mut form, g, AUTO);
    assert_eq!(p.runs(&form, g, &names), Some("ty"));
    assert!(form.apply().is_empty());
    crate::state::install_options(Default::default());
}

/// The page itself, on real tools: `OSIRIS_TEST_TOOLS` is an Osiris data folder holding
/// `tools/ty`, copied before use. Runs the server, uninstalls it from the page, installs it
/// again and checks what an Odoo module reports. `OSIRIS_SNAPSHOT_DIR` keeps pictures.
#[test]
#[ignore = "needs ty in OSIRIS_TEST_TOOLS and the network"]
fn servers_flow() {
    let from = PathBuf::from(std::env::var("OSIRIS_TEST_TOOLS").expect("OSIRIS_TEST_TOOLS")).join("tools");
    let dir = tempfile::tempdir().unwrap();
    let base = PathBuf::from(dir.path().canonicalize().unwrap().to_string_lossy().trim_start_matches(r"\\?\"));
    let data = base.join("data");
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().flatten() {
            let to = to.join(e.file_name());
            if e.file_type().unwrap().is_dir() { copy(&e.path(), &to) } else { std::fs::copy(e.path(), to).map(drop).unwrap() }
        }
    }
    copy(&from.join("ty"), &data.join("tools/ty"));
    unsafe { std::env::set_var("OSIRIS_DATA", &data) };
    let shots = std::env::var_os("OSIRIS_SNAPSHOT_DIR").map(PathBuf::from);
    if let Some(d) = &shots {
        std::fs::create_dir_all(d).unwrap();
    }

    let project = base.join("addons");
    std::fs::create_dir_all(project.join("sale_x")).unwrap();
    std::fs::write(project.join("sale_x/__manifest__.py"), "{'name': 'x'}\n").unwrap();
    let file = project.join("sale_x/order.py");
    std::fs::write(&file, "class Order:\n    def cron(self):\n        self.with_delay().run()\n        return missing_name\n").unwrap();

    let mut a = window(1280.0, 860.0);
    a.project = Some(project.clone());
    a.open_file(&file);
    let until = |a: &mut App, d: &mut Option<SettingsDialog>, what: &str, secs: u64, f: &dyn Fn(&App, &Option<SettingsDialog>) -> bool| {
        let t0 = std::time::Instant::now();
        while !f(a, d) {
            assert!(t0.elapsed().as_secs() < secs, "{what}: {:?}", a.notices.iter().map(|n| (&n.title, &n.body)).collect::<Vec<_>>());
            a.poll_ide();
            a.poll_servers();
            a.hits.clear();
            assert!(a.gfx.begin());
            if let Some(d) = d {
                d.paint(a, R::new(20.0, 20.0, 1100.0, 760.0));
            }
            a.gfx.end();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    let mut none = None;
    // The real problem is there; the method Odoo adds at run time is not called one.
    until(&mut a, &mut none, "diagnostics", 30, &|a, _| a.ide.diags.values().any(|d| !d.is_empty()));
    let found: Vec<String> = a.ide.diags.values().flatten().map(|d| d.message.clone()).collect();
    assert!(found.iter().any(|m| m.contains("missing_name")) && !found.iter().any(|m| m.contains("with_delay")), "{found:?}");

    let shot = |a: &mut App, name: &str| {
        if let Some(d) = &shots {
            a.open_dialog(Box::new(SettingsDialog::new(Some("Language Servers".into()), a.project.clone())));
            for _ in 0..400 {
                a.paint();
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            a.snapshot(&d.join(name)).unwrap();
            a.dialog = None;
        }
    };
    shot(&mut a, "servers-installed.png");

    let mut d = Some(SettingsDialog::new(Some("Language Servers".into()), Some(project.clone())));
    let at = |a: &App, id: u32| a.hits.iter().any(|(r, h)| *h == Hit::Dialog(id) && r.h > 0.0);
    until(&mut a, &mut d, "list", 40, &|a, d| d.as_ref().unwrap().servers.loaded && at(a, UNINSTALL));
    assert_eq!(d.as_ref().unwrap().servers.tool, Some("ty"));
    let exe = data.join("tools/ty/venv");
    assert!(exe.exists() && a.ide.lsp.contains_key("python"));
    d.as_mut().unwrap().click(&mut a, UNINSTALL, 0.0, 0.0, 1);
    until(&mut a, &mut d, "uninstalled", 20, &|a, _| a.notices.iter().any(|n| n.title.contains("uninstalled")));
    assert!(!data.join("tools/ty").exists() && !a.ide.lsp.contains_key("python") && a.ide.diags.values().all(|d| d.is_empty()));
    until(&mut a, &mut d, "install offered", 20, &|a, d| d.as_ref().unwrap().servers.info("ty").status == Status::Missing && at(a, INSTALL));
    a.restart_servers();
    assert!(!a.notices.iter().any(|n| n.title.contains("not installed")), "a removed server is not offered again");
    shot(&mut a, "servers-missing.png");

    d.as_mut().unwrap().click(&mut a, INSTALL, 0.0, 0.0, 1);
    until(&mut a, &mut d, "progress", 20, &|a, _| at(a, CANCEL));
    shot(&mut a, "servers-installing.png");
    until(&mut a, &mut d, "installed", 120, &|a, _| a.notices.iter().any(|n| n.title.contains("is ready")));
    until(&mut a, &mut d, "running again", 30, &|a, _| a.ide.lsp.contains_key("python") && a.ide.diags.values().any(|d| !d.is_empty()));
}
