use super::*;
use crate::win::gfx::Gfx;
use std::path::PathBuf;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::core::w;

fn held(k: Option<VIRTUAL_KEY>, f: impl FnOnce()) {
    let mut keys = [0u8; 256];
    if let Some(k) = k {
        keys[k.0 as usize] = 0x80;
    }
    unsafe {
        let _ = SetKeyboardState(&keys);
        f();
        let _ = SetKeyboardState(&[0u8; 256]);
    }
}

/// A 24-bit BMP of one colour.
fn bmp(w: u32, h: u32) -> Vec<u8> {
    let row = (w * 3).div_ceil(4) * 4;
    let mut b = b"BM".to_vec();
    for v in [54 + row * h, 0, 54, 40, w, h, 1 | 24 << 16, 0, row * h, 2835, 2835, 0, 0] {
        b.extend(v.to_le_bytes());
    }
    b.resize((54 + row * h) as usize, 0x90);
    b
}

fn with_window(name: windows::core::PCWSTR, f: impl FnOnce(&mut App, &Path)) {
    let dir = tempfile::tempdir().unwrap();
    let root = PathBuf::from(dir.path().canonicalize().unwrap().to_string_lossy().trim_start_matches(r"\\?\"));
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), name, WS_POPUP, 0, 0, 1280, 800, None, None, None, None).unwrap();
        let mut a = App::new(h, Gfx::new(h, 96.0).unwrap(), true);
        (a.width, a.height, a.active_window) = (1280.0, 800.0, true);
        a.open_project(&root);
        f(&mut a, &root);
        drop(a);
        let _ = DestroyWindow(h);
    }
}

/// Paints until `done`, for what a thread is reading.
fn settle(a: &mut App, done: impl Fn(&mut App) -> bool) {
    for _ in 0..400 {
        a.paint();
        if done(a) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the file was not loaded");
}

fn press(a: &mut App, id: u32) {
    a.paint();
    let r = a.hit_rect(Hit::View(id));
    assert!(r.w > 0.0, "{id} is not on screen");
    at(a, r.x + r.w / 2.0, r.y + r.h / 2.0);
}
fn at(a: &mut App, x: f32, y: f32) {
    a.last_click.3 = 0;
    a.last_click.1 = -99.0;
    a.on_mouse_down(x, y);
    a.on_mouse_up(x, y);
    a.paint();
}

fn img<T>(a: &mut App, f: impl FnOnce(&mut image::Image) -> T) -> T {
    active(a, |v, _| f(v.image().expect("no image"))).expect("no view")
}
fn place(a: &mut App) -> image::Place {
    img(a, |i| i.place).expect("not placed")
}
fn hexed<T>(a: &mut App, f: impl FnOnce(&mut hex::Hex) -> T) -> T {
    active(a, |v, _| match v { View::Hex(h) => f(h), _ => panic!("not hex") }).expect("no view")
}

#[test]
fn zoom_and_sizes() {
    use image::*;
    assert_eq!(step_zoom(0.9, true), 1.0);
    assert_eq!(step_zoom(1.1, false), 1.0);
    assert_eq!(step_zoom(64.0, true), 64.0);
    let p = zoom_at(Place { z: 1.0, x: 10.0, y: 20.0 }, 2.0, 30.0, 40.0);
    assert_eq!(p, Place { z: 2.0, x: -10.0, y: 0.0 });
    assert_eq!(svg_size(r#"<svg viewBox="0 0 16 8" width="32">"#), Some((32.0, 16.0)));
    assert_eq!(svg_size("<svg stroke-width='3'>"), Some((300.0, 150.0)));
    assert_eq!(svg_size("<sv"), None);
    let css = inline_css(r#"<svg><style>.a{fill:red}</style><path class="a" d="M0 0"/></svg>"#);
    assert!(css.contains(r#"<path fill="red" class="a""#), "{css}");
    assert_eq!(size_text(1536), "1.5 KB");
}

/// Toolbar, wheel, dragging and keys on a picture, and that nothing can write to it.
#[test]
fn image_tab() {
    with_window(w!("Osiris image test"), |a, root| {
        let file = root.join("photo.bmp");
        let bytes = bmp(200, 100);
        std::fs::write(&file, &bytes).unwrap();
        a.open_file(&file);
        settle(a, |a| img(a, |i| i.place.is_some()));
        assert_eq!(place(a).z, 1.0, "a small picture opens at its actual size");
        press(a, IMAGE_BAR + 3);
        assert_eq!(place(a).z, 1.25);
        press(a, IMAGE_BAR + 4);
        press(a, IMAGE_BAR + 4);
        assert_eq!(place(a).z, 0.8);
        press(a, IMAGE_BAR + 6);
        assert!(place(a).z > 2.0, "fit enlarges");
        press(a, IMAGE_BAR + 5);
        let p = place(a);
        assert_eq!(p.z, 1.0);
        let (board, lines) = (image::chessboard(), image::grid());
        press(a, IMAGE_BAR);
        press(a, IMAGE_BAR + 1);
        assert_eq!((image::chessboard(), image::grid()), (!board, !lines));
        press(a, IMAGE_BAR);
        press(a, IMAGE_BAR + 1);
        // Ctrl+wheel keeps the point under the mouse; the wheel alone pans; so does a drag.
        let c = img(a, |i| i.canvas);
        let (mx, my) = (c.x + p.x + 20.0, c.y + p.y + 10.0);
        held(Some(VK_CONTROL), || a.on_wheel(mx, my, 120.0, false));
        let q = place(a);
        assert!(q.z > 1.1);
        assert!((q.x + 20.0 * q.z - (p.x + 20.0)).abs() < 0.01);
        held(None, || a.on_wheel(mx, my, -120.0, false));
        assert_eq!(place(a).y, q.y - 60.0);
        a.on_mouse_down(mx, my);
        a.on_mouse_move(mx + 30.0, my + 5.0);
        a.on_mouse_up(mx + 30.0, my + 5.0);
        assert_eq!((place(a).x, place(a).y), (q.x + 30.0, q.y - 55.0));
        held(Some(VK_CONTROL), || { a.on_key(VK_OEM_2.0); });
        assert_eq!(place(a), p, "Ctrl+/ is actual size");
        held(Some(VK_CONTROL), || { a.on_key(VK_OEM_PLUS.0); });
        assert_eq!(place(a).z, 1.25);
        held(Some(VK_CONTROL), || { a.on_key(VK_OEM_MINUS.0); });
        held(None, || { a.on_key(VK_RIGHT.0); });
        assert_eq!(place(a).x, p.x - 40.0);
        // The context menu runs the same commands.
        a.on_right_click(mx, my);
        let labels: Vec<_> = a.menu.as_ref().unwrap().items.iter().filter(|i| !i.separator).map(|i| i.label.clone()).collect();
        assert_eq!(labels, ["Show Chessboard", "Show Grid", "Reload from Disk", "Zoom In", "Zoom Out", "Actual Size", "Fit Zoom to Window"]);
        a.menu = None;
        // Neither typing nor saving nor reloading touches the file.
        held(None, || { a.on_char('x'); a.on_key(VK_RETURN.0); a.on_key(VK_BACK.0); });
        a.doc_mut().unwrap().doc.save().unwrap();
        a.reload_all();
        a.save_all();
        assert!(a.doc().unwrap().doc.locked && !a.doc().unwrap().doc.dirty());
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        // Reload shows the new content, also under a new name.
        let moved = root.join("other.bmp");
        std::fs::rename(&file, &moved).unwrap();
        std::fs::write(&moved, bmp(40, 30)).unwrap();
        a.doc_mut().unwrap().doc.path = Some(moved);
        settle(a, |a| img(a, |i| i.natural == Some((40.0, 30.0))));
        // A broken picture says so.
        std::fs::write(root.join("bad.png"), "nope").unwrap();
        a.open_file(&root.join("bad.png"));
        settle(a, |a| img(a, |i| i.error.is_some()));
    });
}

#[test]
fn picture_formats() {
    unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
    let size = |b: &[u8]| crate::win::gfx::Picture::decode(b, 8192).map(|p| p.size);
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets");
    assert_eq!(size(&std::fs::read(assets.join("osiris.png")).unwrap()), Some((512, 512)));
    assert_eq!(size(&std::fs::read(assets.join("osiris.ico")).unwrap()), Some((256, 256)), "the largest icon");
    assert_eq!(size(b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff!\xf9\x04\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;"), Some((1, 1)));
    assert_eq!(size(b"text"), None);
}

/// The layout buttons and the live preview of an SVG, whose text stays editable.
#[test]
fn svg_tab() {
    with_window(w!("Osiris SVG test"), |a, root| {
        let file = root.join("logo.svg");
        std::fs::write(&file, r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32"><rect width="64" height="32" fill="#f00"/></svg>"##).unwrap();
        a.open_file(&file);
        a.paint();
        press(a, EDITOR_PREVIEW);
        assert_eq!(img(a, |i| i.natural), Some((64.0, 32.0)));
        let full = a.editor_rect.w + img(a, |i| i.canvas.w);
        // The preview follows typing.
        a.doc_mut().unwrap().doc.caret = 0;
        a.doc_mut().unwrap().doc.anchor = 0;
        held(None, || assert!(a.on_char(' ')));
        assert!(a.doc().unwrap().doc.dirty());
        let text = a.doc().unwrap().doc.rope.to_string().replace("width=\"64\" height", "width=\"90\" height");
        let n = a.doc().unwrap().doc.rope.len_chars();
        a.doc_mut().unwrap().doc.replace_ranges(&[(0, n, text)]);
        a.paint();
        assert_eq!(img(a, |i| i.natural), Some((90.0, 32.0)));
        // Dragging the divider resizes both.
        let (r, w) = (a.hit_rect(Hit::View(DIVIDER)), a.editor_rect.w);
        a.on_mouse_down(r.x + 2.0, r.y + 99.0);
        a.on_mouse_move(r.x - 98.0, r.y + 99.0);
        a.on_mouse_up(r.x - 98.0, r.y + 99.0);
        a.paint();
        assert!((w - a.editor_rect.w - 98.0).abs() < 4.0, "{w} {}", a.editor_rect.w);
        // Preview Only hides the text, and typing does not reach it.
        press(a, PREVIEW_ONLY);
        assert!((img(a, |i| i.canvas.w) - full).abs() < 3.0);
        let before = a.doc().unwrap().doc.version;
        held(None, || { a.on_char('x'); a.on_key(VK_BACK.0); });
        assert_eq!(a.doc().unwrap().doc.version, before);
        press(a, IMAGE_BAR + 3);
        assert_eq!(place(a).z, 1.25);
        press(a, EDITOR_ONLY);
        assert_eq!(a.hit_rect(Hit::View(BODY)).w, 0.0);
        assert!((a.editor_rect.w - full).abs() < 3.0);
        press(a, EDITOR_PREVIEW);
    });
}

/// Selecting and scrolling, and a 256 MB (sparse) file: only the pages on screen are read.
#[test]
fn hex_tab() {
    with_window(w!("Osiris hex test"), |a, root| {
        use std::io::{Seek, SeekFrom, Write};
        let small = root.join("data.bin");
        std::fs::write(&small, (0..=255u8).cycle().take(1000).collect::<Vec<_>>()).unwrap();
        a.open_file(&small);
        settle(a, |a| hexed(a, |h| !h.pages.is_empty()));
        let text = a.hit_rect(Hit::View(BODY));
        assert!(text.w > 0.0);
        held(None, || { a.on_key(VK_DOWN.0); a.on_key(VK_RIGHT.0); });
        assert_eq!(hexed(a, |h| h.sel), Some(17));
        let x = hexed(a, |h| h.cell(3)) + 3.0;
        at(a, x, text.y + 45.0);
        assert_eq!(hexed(a, |h| h.sel), Some(35));
        held(Some(VK_CONTROL), || { a.on_key(VK_END.0); });
        assert_eq!(hexed(a, |h| h.sel), Some(999));
        assert!(hexed(a, |h| h.top) > 0.0);
        let big = root.join("huge.dat");
        let mut f = std::fs::File::create(&big).unwrap();
        // Without this the gap would be written out.
        let _ = std::process::Command::new("fsutil").args(["sparse", "setflag"]).arg(&big).output();
        let len = 1u64 << 28;
        f.seek(SeekFrom::Start(len - 4)).unwrap();
        f.write_all(b"tail").unwrap();
        drop(f);
        a.open_file(&big);
        settle(a, |a| hexed(a, |h| !h.pages.is_empty()));
        held(Some(VK_CONTROL), || { a.on_key(VK_END.0); });
        settle(a, |a| hexed(a, |h| h.pages.get(&((len - 1) / 65536)).is_some_and(|p| p.ends_with(b"tail"))));
        assert!(hexed(a, |h| h.pages.len()) <= 4);
        // The scroll bar, then the wheel.
        let bar = a.hit_rect(Hit::View(VBAR));
        at(a, bar.x + bar.w / 2.0, bar.y + 1.0);
        assert_eq!(hexed(a, |h| h.top), 0.0);
        held(None, || a.on_wheel(text.x + 50.0, text.y + 50.0, -120.0, false));
        assert_eq!(hexed(a, |h| h.top), 3.0);
    });
}
