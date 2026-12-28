//! Inlay hints and sticky lines in a real editor.

use super::app::{App, Focus, Hit};
use super::gfx::{Font, wide};
use super::*;
use std::path::PathBuf;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const SQL: &str = "CREATE OR REPLACE FUNCTION dong_bo(ids integer[]) RETURNS void AS $$\nBEGIN\n    INSERT INTO ke_hoach_vat_tu (\n        step_code,\n        source_model,\n        source_id,\n        so_luong,\n        ghi_chu\n    )\n    SELECT\n        'KH',\n        'ke.hoach.san.xuat',\n        k.id,\n        SUM(l.qty) + 1,\n        k.ghi_chu\n    FROM ke_hoach k\n    JOIN line l ON l.ke_hoach_id = k.id\n    WHERE k.id = ANY(ids);\n\n    INSERT INTO users (id, name) VALUES (42, 'Đỗ Lan'), (43, 'Minh');\nEND;\n$$ LANGUAGE plpgsql;\n";

fn app(file: &std::path::Path, height: f32, project: Option<PathBuf>) -> App {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Osiris inlay test"), WS_POPUP, 0, 0, 1280, 900, None, None, None, None).unwrap();
        let mut a = App::new(h, gfx::Gfx::new(h, 96.0).unwrap(), true);
        (a.width, a.height, a.active_window) = (1280.0, height, true);
        a.project = project;
        a.open_file(file);
        a.focus = Focus::Editor;
        a.paint();
        a
    }
}

fn until(a: &mut App, what: &str, f: impl Fn(&App) -> bool) {
    for _ in 0..1500 {
        a.poll_ide();
        a.poll_panels();
        a.paint();
        if f(a) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("no {what}");
}

fn labels(a: &App, line: usize) -> Vec<String> {
    inlays::line(&a.doc().unwrap().doc, line, 0, usize::MAX).into_iter().map(|h| h.1).collect()
}

fn shot(a: &mut App, name: &str) {
    if let Some(d) = std::env::var_os("OSIRIS_SNAPSHOT_DIR").map(PathBuf::from) {
        std::fs::create_dir_all(&d).unwrap();
        a.paint();
        a.snapshot(&d.join(name)).unwrap();
    }
}

fn line_of(a: &App, text: &str) -> usize {
    a.doc().unwrap().doc.rope.to_string().lines().position(|l| l.contains(text)).unwrap()
}

#[test]
fn insert_columns_beside_their_values() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("dong_bo.sql");
    std::fs::write(&file, SQL).unwrap();
    let mut a = app(&file, 860.0, None);
    let model = line_of(&a, "'ke.hoach");
    until(&mut a, "hints", |a| !labels(a, model).is_empty());
    assert_eq!(labels(&a, model), ["source_model"]);
    assert_eq!(labels(&a, line_of(&a, "SUM(")), ["so_luong"]);
    assert!(labels(&a, line_of(&a, "k.ghi_chu")).is_empty(), "the output already has the column's name");
    let values = line_of(&a, "VALUES");
    assert_eq!(labels(&a, values), ["id:", "name:", "id:", "name:"]);

    // A click behind two hints lands on the character it points at.
    let d = &a.doc().unwrap().doc;
    let text = d.line_text(values);
    let col = text.chars().position(|c| c == 'Đ').unwrap();
    let layout = a.gfx.layout(&wide(&text), Font::Code, a.gfx.line_h).unwrap();
    let plain = paint::hit_x(&layout, col as u32).0;
    let hints = inlays::line(d, values, 0, usize::MAX);
    inlays::space(&a.gfx, &layout, &text, &hints);
    let spaced = paint::hit_x(&layout, col as u32).0;
    assert!((spaced - plain - hints[0].2 - hints[1].2).abs() < 0.5, "{plain} {spaced} {hints:?}");
    let y = a.editor_rect.y + (d.line_to_row(values) as f32 - d.scroll_line + 0.5) * a.gfx.line_h;
    assert_eq!(a.pos_at(a.text_x + spaced + 1.0, y), Some(d.pos(values, col)));

    // The caret on a value marks its column; typing before a hint moves it along at once.
    let p = a.pos_at(a.text_x + spaced + 1.0, y).unwrap();
    let d = &mut a.doc_mut().unwrap().doc;
    (d.caret, d.anchor) = (p, p);
    let pair: Vec<String> = inlays::insert_pair(d).into_iter().map(|(x, z)| d.rope.slice(x..z).to_string()).collect();
    assert_eq!(pair, ["name", "'Đỗ Lan'"]);
    shot(&mut a, "sql-dark.png");
    let d = &mut a.doc_mut().unwrap().doc;
    d.doc_start(false);
    d.insert("-- x\n", crate::model::editor::EditKind::Other);
    a.paint();
    assert_eq!(labels(&a, model + 1), ["source_model"]);
    a.theme = crate::theme::Theme::LIGHT;
    shot(&mut a, "sql-light.png");
}

#[test]
fn headers_stick_and_lead_back() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sale.py");
    let mut src = String::from("class Order:\n    _name = 'x'\n\n    def confirm(self):\n");
    for i in 0..80 {
        src += &format!("        a{i} = {i}\n");
    }
    src += "\n    def cancel(self):\n        pass\n";
    std::fs::write(&file, src).unwrap();
    let mut a = app(&file, 700.0, None);
    assert!(sticky::lines(&a.docs[a.active]).is_empty());
    assert!(!a.docs[a.active].doc.regions.is_empty(), "fold arrows need the regions of a file just opened");
    a.doc_mut().unwrap().doc.scroll_line = 30.0;
    a.paint();
    assert_eq!(sticky::lines(&a.docs[a.active]), [0, 3]);
    shot(&mut a, "sticky.png");

    // The caret never hides under the rows.
    let d = &mut a.doc_mut().unwrap().doc;
    let p = d.pos(31, 0);
    (d.caret, d.anchor) = (p, p);
    a.ensure_caret_visible();
    assert_eq!(a.doc().unwrap().doc.scroll_line, 29.0);

    // A click on `def confirm` goes there and keeps the line under the mouse.
    a.paint();
    let r = a.hit_rect(Hit::Sticky(3));
    assert_eq!((r.y - a.editor_rect.y).round(), a.gfx.line_h.round());
    let x = a.text_x + a.gfx.measure("    def con", Font::Code);
    a.on_mouse_down(x, r.y + 4.0);
    a.on_mouse_up(x, r.y + 4.0);
    let d = &a.doc().unwrap().doc;
    assert_eq!((d.line_col(d.caret), d.scroll_line), ((3, 11), 2.0));
}

/// Names and types from a real server: a folder with `ty.exe` in `OSIRIS_TEST_TY`.
#[test]
#[ignore = "needs ty in OSIRIS_TEST_TY"]
fn inlay_flow() {
    let bin = std::env::var("OSIRIS_TEST_TY").expect("OSIRIS_TEST_TY");
    unsafe { std::env::set_var("PATH", std::env::join_paths(std::iter::once(PathBuf::from(&bin)).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap()))).unwrap()) };
    let dir = tempfile::tempdir().unwrap();
    let root = PathBuf::from(dir.path().canonicalize().unwrap().to_string_lossy().trim_start_matches(r"\\?\"));
    let file = root.join("sale.py");
    std::fs::write(&file, "def confirm(date: str, force: bool = False) -> int:\n    return 1\n\n\ntotal = confirm('today', True)\nnames = [str(total)]\n").unwrap();
    let mut a = app(&file, 860.0, Some(root));
    until(&mut a, "hints of the call", |a| labels(a, 4).len() == 3);
    let l = labels(&a, 4);
    assert!(l[0].contains("int") && l[1].starts_with("date") && l[2].starts_with("force"), "{l:?}");
    shot(&mut a, "python.png");

    // Right click on a hint turns its kind off.
    let d = &a.doc().unwrap().doc;
    let hints = inlays::line(d, 4, 0, usize::MAX);
    let x = a.text_x + a.gfx.measure("total = confirm(", Font::Code) + hints[0].2 + hints[1].2 / 2.0;
    let y = a.editor_rect.y + (d.line_to_row(4) as f32 + 0.5) * a.gfx.line_h;
    assert!(inlays::context(&mut a, x, y));
    assert_eq!(a.menu.as_ref().unwrap().items[0].label, "Disable Parameter name hints");
    a.menu = None;
    inlays::action(&mut a, 0);
    assert_eq!(labels(&a, 4).len(), 1);
}
