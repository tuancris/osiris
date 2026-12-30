//! Direct2D + DirectWrite painter. Everything is drawn in DIPs; the render
//! target carries the window DPI. Brushes, text formats and SVG icon
//! documents are created once and cached.

use std::cell::RefCell;
use std::collections::HashMap;
use std::os::windows::ffi::OsStrExt;
use windows::Win32::Foundation::{GENERIC_WRITE, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{Interface, PCWSTR, w};
use windows_numerics::{Matrix3x2, Vector2};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl R {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn r(&self) -> f32 {
        self.x + self.w
    }
    pub fn b(&self) -> f32 {
        self.y + self.h
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.r() && y >= self.y && y < self.b()
    }
    pub fn inset(&self, dx: f32, dy: f32) -> R {
        R::new(self.x + dx, self.y + dy, (self.w - 2.0 * dx).max(0.0), (self.h - 2.0 * dy).max(0.0))
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.r(), bottom: self.b() }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Font {
    Ui13,
    Ui13Bold,
    Ui12,
    Ui11,
    Ui14,
    Ui15,
    Ui18Bold,
    Code,
    Code12,
    /// The Terminal's own font, see [`Gfx::set_term_font`].
    Term,
    TermBold,
    TermItalic,
}

pub enum Align {
    Left,
    Center,
    Right,
}

/// An off-screen frame in progress, see [`Gfx::begin_snapshot`].
#[allow(clippy::type_complexity)]
pub struct Snapshot {
    wic: windows::Win32::Graphics::Imaging::IWICImagingFactory,
    bmp: windows::Win32::Graphics::Imaging::IWICBitmap,
    size: (u32, u32),
    target_id: u64,
    saved: (Option<ID2D1RenderTarget>, Option<ID2D1HwndRenderTarget>, Option<ID2D1DeviceContext5>),
    caches: (HashMap<u32, ID2D1SolidColorBrush>, HashMap<usize, Option<(ID2D1SvgDocument, f32)>>, HashMap<blake3::Hash, ID2D1SvgDocument>, HashMap<u64, ID2D1Bitmap>),
}

/// A decoded picture (32bpp premultiplied BGRA, at most [`MAX_DECODED`] px a side), kept
/// independently of the render target so a new target only re-uploads it.
struct Decoded {
    wic: windows::Win32::Graphics::Imaging::IWICBitmap,
    size: (u32, u32),
}

/// Longest side kept for a decoded picture: enough for a full-window preview.
const MAX_DECODED: u32 = 2048;
/// Pictures kept decoded; older ones are dropped together when there are more.
const MAX_PICTURES: usize = 32;

pub struct Gfx {
    hwnd: HWND,
    /// Tells bitmaps of a lost or off-screen target from those of the current one.
    target_id: u64,
    factory: ID2D1Factory,
    pub dwrite: IDWriteFactory,
    target: Option<ID2D1RenderTarget>,
    hwnd_target: Option<ID2D1HwndRenderTarget>,
    dc5: Option<ID2D1DeviceContext5>,
    brushes: RefCell<HashMap<u32, ID2D1SolidColorBrush>>,
    dash: std::cell::OnceCell<Option<ID2D1StrokeStyle>>,
    formats: HashMap<Font, IDWriteTextFormat>,
    catalog_icons:RefCell<HashMap<blake3::Hash,ID2D1SvgDocument>>,
    svgs: RefCell<HashMap<usize, Option<(ID2D1SvgDocument, f32)>>>,
    /// Pictures by caller key (see [`Gfx::picture`]): decoded once (or `None` when they can't be).
    pictures: RefCell<HashMap<u64, Option<Decoded>>>,
    /// Their bitmaps on the current target.
    bitmaps: RefCell<HashMap<u64, ID2D1Bitmap>>,
    pub dpi: f32,
    pub code_size: f32,
    pub line_h: f32,
    pub char_w: f32,
    /// Cell of the terminal font.
    pub term_w: f32,
    pub term_h: f32,
    term_font: (String, f32),
    ui_family: Vec<u16>,
    code_family: Vec<u16>,
    /// `calt`/`liga` off for the code fonts unless Settings > Editor > Font asks for ligatures:
    /// JetBrains Mono otherwise draws `>-`, `->`, `==` as joined glyphs, which IDEA never does.
    code_typography: Option<IDWriteTypography>,
}

fn color(c: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((c >> 24) & 0xff) as f32 / 255.0,
        g: ((c >> 16) & 0xff) as f32 / 255.0,
        b: ((c >> 8) & 0xff) as f32 / 255.0,
        a: (c & 0xff) as f32 / 255.0,
    }
}

fn aa_mode(mode: &str) -> D2D1_TEXT_ANTIALIAS_MODE {
    match mode {
        "greyscale" | "grayscale" => D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
        "none" => D2D1_TEXT_ANTIALIAS_MODE_ALIASED,
        _ => D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE,
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// Inter and JetBrains Mono, the faces OpenIDEA bundles (`src/styles/fonts.css`), under the
/// SIL Open Font License 1.1. Without them a machine lacking both falls back to Segoe UI and
/// Cascadia/Consolas, whose smaller x-height makes 13px text look a size smaller.
const BUNDLED_FONTS: [&[u8]; 5] = [
    include_bytes!("../../fonts/Inter-Regular.otf"),
    include_bytes!("../../fonts/Inter-SemiBold.otf"),
    include_bytes!("../../fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../../fonts/JetBrainsMono-Bold.ttf"),
    include_bytes!("../../fonts/JetBrainsMono-Italic.ttf"),
];

thread_local! {
    static COLLECTION: RefCell<Option<Option<IDWriteFontCollection>>> = const { RefCell::new(None) };
}

/// The system fonts plus the bundled ones, built once per thread (Windows 10 1703+; older
/// systems keep the system collection).
pub fn font_collection(dw: &IDWriteFactory) -> Option<IDWriteFontCollection> {
    COLLECTION.with(|c| {
        c.borrow_mut()
            .get_or_insert_with(|| unsafe {
                let build = || -> windows::core::Result<IDWriteFontCollection> {
                    let f5: IDWriteFactory5 = dw.cast()?;
                    let loader = f5.CreateInMemoryFontFileLoader()?;
                    f5.RegisterFontFileLoader(&loader)?;
                    let builder = f5.CreateFontSetBuilder()?;
                    for bytes in BUNDLED_FONTS {
                        let file = loader.CreateInMemoryFontFileReference(&f5, bytes.as_ptr() as *const _, bytes.len() as u32, None)?;
                        builder.AddFontFile(&file)?;
                    }
                    builder.AddFontSet(&f5.GetSystemFontSet()?)?;
                    let set = builder.CreateFontSet()?;
                    f5.CreateFontCollectionFromFontSet(&set)?.cast()
                };
                build().ok()
            })
            .clone()
    })
}

fn family_installed(dw: &IDWriteFactory, name: &str) -> bool {
    unsafe {
        let mut coll = font_collection(dw);
        if coll.is_none() && dw.GetSystemFontCollection(&mut coll, false).is_err() {
            return false;
        }
        let Some(coll) = coll else { return false };
        let n: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let mut idx = 0u32;
        let mut exists = windows::core::BOOL(0);
        coll.FindFamilyName(PCWSTR(n.as_ptr()), &mut idx, &mut exists).is_ok() && exists.as_bool()
    }
}

/// Settings › Editor › Font › Main font weight.
fn code_weight() -> DWRITE_FONT_WEIGHT {
    DWRITE_FONT_WEIGHT(crate::state::options().editor.font_weight.clamp(100, 900) as _)
}

impl Gfx {
    pub fn new(hwnd: HWND, dpi: f32) -> windows::core::Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let ui = ["Inter", "Inter Variable", "Segoe UI Variable Text", "Segoe UI"].into_iter().find(|f| family_installed(&dwrite, f)).unwrap_or("Segoe UI");
            let code = ["JetBrains Mono", "Cascadia Mono", "Consolas"].into_iter().find(|f| family_installed(&dwrite, f)).unwrap_or("Consolas");
            let mut g = Self {
                hwnd,
                target_id: 0,
                factory,
                dwrite,
                target: None,
                hwnd_target: None,
                dc5: None,
                brushes: RefCell::default(),
                dash: Default::default(),
                formats: HashMap::new(),
                catalog_icons:Default::default(),
                svgs: RefCell::default(),
                pictures: RefCell::default(),
                bitmaps: RefCell::default(),
                dpi,
                code_size: 13.0,
                line_h: 22.0,
                char_w: 7.8,
            term_w: 7.8,
            term_h: 17.0,
            term_font: Default::default(),
                ui_family: wide(ui).into_iter().chain(Some(0)).collect(),
                code_family: wide(code).into_iter().chain(Some(0)).collect(),
                code_typography: None,
            };
            g.build_formats()?;
            Ok(g)
        }
    }

    fn build_formats(&mut self) -> windows::core::Result<()> {
        unsafe {
            let mk = |fam: &[u16], size: f32, weight: DWRITE_FONT_WEIGHT| -> windows::core::Result<IDWriteTextFormat> {
                let f = self.dwrite.CreateTextFormat(PCWSTR(fam.as_ptr()), font_collection(&self.dwrite).as_ref(), weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                let sign = self.dwrite.CreateEllipsisTrimmingSign(&f)?;
                f.SetTrimming(&trimming, &sign)?;
                Ok(f)
            };
            let a = &crate::state::options().appearance;
            let ui = if a.use_custom_font { a.ui_font_size.clamp(8.,32.) } else { 13. };
            self.formats.insert(Font::Ui13, mk(&self.ui_family, ui + 0.0, DWRITE_FONT_WEIGHT_NORMAL)?);
            self.formats.insert(Font::Ui13Bold, mk(&self.ui_family, ui + 0.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?);
            self.formats.insert(Font::Ui12, mk(&self.ui_family, ui + -1.0, DWRITE_FONT_WEIGHT_NORMAL)?);
            self.formats.insert(Font::Ui11, mk(&self.ui_family, ui + -2.0, DWRITE_FONT_WEIGHT_NORMAL)?);
            self.formats.insert(Font::Ui14, mk(&self.ui_family, ui + 1.0, DWRITE_FONT_WEIGHT_NORMAL)?);
            self.formats.insert(Font::Ui18Bold, mk(&self.ui_family,ui + 5.,DWRITE_FONT_WEIGHT_SEMI_BOLD)?);
            self.formats.insert(Font::Ui15, mk(&self.ui_family, ui + 2.0, DWRITE_FONT_WEIGHT_NORMAL)?);
            self.formats.insert(Font::Code12, mk(&self.code_family, self.code_size - 1.0, code_weight())?);
            let code = self.dwrite.CreateTextFormat(PCWSTR(self.code_family.as_ptr()), font_collection(&self.dwrite).as_ref(), code_weight(), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, self.code_size, w!("en-us"))?;
            code.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            code.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            // Measure one monospace cell for tab stops and horizontal scrolling.
            let probe = wide("MMMMMMMMMM");
            let l = self.dwrite.CreateTextLayout(&probe, &code, 10000.0, 100.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            l.GetMetrics(&mut m)?;
            self.char_w = m.widthIncludingTrailingWhitespace / 10.0;
            code.SetIncrementalTabStop(self.char_w * crate::state::options().editor.tab_size.clamp(1,16) as f32)?;
            self.formats.insert(Font::Code, code);
            self.code_typography = if crate::state::options().editor.ligatures { None } else { no_ligatures(&self.dwrite) };
            Ok(())
        }
    }

    /// Editor font (Settings > Editor > Font). Unknown families fall back to the current one.
    pub fn set_code_font(&mut self, family: &str, size: f32, spacing: f32) {
        if family_installed(&self.dwrite, family) {
            self.code_family = wide(family).into_iter().chain(Some(0)).collect();
        }
        self.code_size = size.clamp(8.0, 36.0);
        self.line_h = (self.code_size * spacing).clamp(self.code_size,120.0).round();
        let a = &crate::state::options().appearance;
        let family = [a.ui_font_family.as_str(), a.ui_font_fallback.as_str()].into_iter()
            .filter(|f| a.use_custom_font && !f.is_empty())
            .chain(["Inter", "Inter Variable", "Segoe UI Variable Text", "Segoe UI"])
            .find(|f| family_installed(&self.dwrite,f)).unwrap_or("Segoe UI");
        self.ui_family = wide(family).into_iter().chain(Some(0)).collect();
        let _ = self.build_formats();
    }

    /// The terminal's font: `family` (`None` = the editor's) at `size`; sets `term_w` and `term_h`.
    pub fn set_term_font(&mut self, family: Option<&str>, size: f32) {
        let family = family.filter(|f| family_installed(&self.dwrite, f)).map_or_else(|| self.code_family.clone(), |f| wide(f).into_iter().chain(Some(0)).collect());
        let key = (String::from_utf16_lossy(&family), size);
        if self.term_font == key {
            return;
        }
        for (f, weight, style) in [(Font::Term, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL), (Font::TermBold, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_STYLE_NORMAL), (Font::TermItalic, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_ITALIC)] {
            unsafe {
                let Ok(format) = self.dwrite.CreateTextFormat(PCWSTR(family.as_ptr()), font_collection(&self.dwrite).as_ref(), weight, style, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us")) else { return };
                let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                if f == Font::Term
                    && let Ok(l) = self.dwrite.CreateTextLayout(&wide("MMMMMMMMMM"), &format, 10000.0, 100.0)
                {
                    let mut m = DWRITE_TEXT_METRICS::default();
                    let _ = l.GetMetrics(&mut m);
                    self.term_w = m.widthIncludingTrailingWhitespace / 10.0;
                    self.term_h = m.height.ceil();
                }
                self.formats.insert(f, format);
            }
        }
        self.term_font = key;
    }

    fn ensure_target(&mut self) -> windows::core::Result<()> {
        if self.target.is_some() {
            return Ok(());
        }
        unsafe {
            let mut rc = RECT::default();
            GetClientRect(self.hwnd, &mut rc)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT { format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                dpiX: self.dpi,
                dpiY: self.dpi,
                ..Default::default()
            };
            let hprops = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd: self.hwnd,
                pixelSize: D2D_SIZE_U { width: (rc.right - rc.left).max(1) as u32, height: (rc.bottom - rc.top).max(1) as u32 },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            let t = self.factory.CreateHwndRenderTarget(&props, &hprops)?;
            // The window is opaque, so ClearType works (IDEA's Windows default, Subpixel).
            t.SetTextAntialiasMode(aa_mode(&crate::state::options().appearance.ide_antialiasing));
            self.dc5 = t.cast::<ID2D1DeviceContext5>().ok();
            self.target_id = next_target();
            self.target = Some(t.cast()?);
            self.hwnd_target = Some(t);
            self.brushes.borrow_mut().clear();
            self.svgs.borrow_mut().clear();
            self.catalog_icons.borrow_mut().clear();
            self.bitmaps.borrow_mut().clear();
        }
        Ok(())
    }

    /// Wrapped multi-line text in any installed (or bundled) family, with a fixed line height.
    pub fn text_block(&self, s: &str, r: R, family: &str, size: f32, line_h: f32, c: u32) {
        if s.is_empty() || r.w <= 0.0 {
            return;
        }
        let fam: Vec<u16> = family.encode_utf16().chain(Some(0)).collect();
        unsafe {
            let Ok(f) = self.dwrite.CreateTextFormat(PCWSTR(fam.as_ptr()), font_collection(&self.dwrite).as_ref(), DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us")) else { return };
            let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            let _ = f.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line_h, line_h * 0.8);
            self.t().DrawText(&wide(s), &f, &r.d2d(), &self.brush(c), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    /// Whether `name` resolves in the system or bundled fonts.
    pub fn has_family(&self, name: &str) -> bool {
        family_installed(&self.dwrite, name)
    }

    /// Settings › Appearance › Antialiasing ("subpixel", "greyscale" or "none") for what is drawn next.
    pub fn set_text_aa(&self, mode: &str) {
        if let Some(t) = &self.target {
            unsafe { t.SetTextAntialiasMode(aa_mode(mode)) };
        }
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if let Some(t) = &self.hwnd_target {
            unsafe {
                let _ = t.Resize(&D2D_SIZE_U { width: w.max(1), height: h.max(1) });
            }
        }
    }

    pub fn set_dpi(&mut self, dpi: f32) {
        self.dpi = dpi;
        if let Some(t) = &self.target {
            unsafe { t.SetDpi(dpi, dpi) };
        }
    }

    pub fn begin(&mut self) -> bool {
        if self.ensure_target().is_err() {
            return false;
        }
        unsafe {
            let t = self.target.as_ref().unwrap();
            t.BeginDraw();
            t.SetTransform(&Matrix3x2::identity());
            t.SetTextAntialiasMode(aa_mode(&crate::state::options().appearance.ide_antialiasing));
        }
        true
    }

    pub fn end(&mut self) {
        if let Some(t) = &self.target {
            let r = unsafe { t.EndDraw(None, None) };
            if r.is_err() {
                // D2DERR_RECREATE_TARGET and friends: rebuild on the next frame.
                self.target = None;
                self.hwnd_target = None;
                self.dc5 = None;
            }
        }
    }

    /// Starts drawing into an off-screen bitmap of `w`×`h` DIPs instead of the window.
    /// Nothing touches the window or the screen, so it is safe on any desktop.
    pub fn begin_snapshot(&mut self, w: f32, h: f32) -> windows::core::Result<Snapshot> {
        use windows::Win32::Graphics::Imaging::*;
        use windows::Win32::System::Com::*;
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let scale = self.dpi / 96.0;
            let (pw, ph) = ((w * scale).round().max(1.) as u32, (h * scale).round().max(1.) as u32);
            let bmp = wic.CreateBitmap(pw, ph, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT { format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: self.dpi,
                dpiY: self.dpi,
                ..Default::default()
            };
            let rt = self.factory.CreateWicBitmapRenderTarget(&bmp, &props)?;
            // Brushes and SVG documents belong to the target that made them.
            let snap = Snapshot {
                wic, bmp, size: (pw, ph), target_id: std::mem::replace(&mut self.target_id, next_target()),
                saved: (self.target.take(), self.hwnd_target.take(), self.dc5.take()),
                caches: (self.brushes.take(), self.svgs.take(), self.catalog_icons.take(), self.bitmaps.take()),
            };
            self.dc5 = rt.cast::<ID2D1DeviceContext5>().ok();
            rt.BeginDraw();
            rt.SetTransform(&Matrix3x2::identity());
            self.target = Some(rt);
            Ok(snap)
        }
    }

    /// Finishes a [`Gfx::begin_snapshot`] frame, restores the window target and writes the PNG.
    pub fn end_snapshot(&mut self, snap: Snapshot, path: &std::path::Path) -> windows::core::Result<()> {
        use windows::Win32::Graphics::Imaging::*;
        let Snapshot { wic, bmp, size: (pw, ph), target_id, saved, caches } = snap;
        self.target_id = target_id;
        unsafe {
            let drawn = match self.target.take() { Some(rt) => rt.EndDraw(None, None), None => Ok(()) };
            (self.target, self.hwnd_target, self.dc5) = saved;
            *self.brushes.borrow_mut() = caches.0;
            *self.svgs.borrow_mut() = caches.1;
            *self.catalog_icons.borrow_mut() = caches.2;
            *self.bitmaps.borrow_mut() = caches.3;
            drawn?;
            let stream = wic.CreateStream()?;
            let wide_path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            stream.InitializeFromFilename(PCWSTR(wide_path.as_ptr()), GENERIC_WRITE.0)?;
            let enc = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let mut frame = None;
            enc.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let frame = frame.unwrap();
            frame.Initialize(None)?;
            frame.SetSize(pw, ph)?;
            frame.WriteSource(&bmp, std::ptr::null())?;
            frame.Commit()?;
            enc.Commit()?;
        }
        Ok(())
    }

    fn t(&self) -> &ID2D1RenderTarget {
        self.target.as_ref().unwrap()
    }

    pub fn brush(&self, c: u32) -> ID2D1SolidColorBrush {
        if let Some(b) = self.brushes.borrow().get(&c) {
            return b.clone();
        }
        let b = unsafe { self.t().CreateSolidColorBrush(&color(c), None).unwrap() };
        self.brushes.borrow_mut().insert(c, b.clone());
        b
    }

    pub fn clear(&self, c: u32) {
        unsafe { self.t().Clear(Some(&color(c))) };
    }

    pub fn fill(&self, r: R, c: u32) {
        if c & 0xff == 0 {
            return;
        }
        unsafe { self.t().FillRectangle(&r.d2d(), &self.brush(c)) };
    }

    /// Fills `r` with an elliptical radial gradient from `c` at (`cx`, `cy`) to fully transparent
    /// at radii `rx`×`ry` (CSS `radial-gradient(rx ry at cx cy, c, transparent)`).
    pub fn radial(&self, r: R, cx: f32, cy: f32, rx: f32, ry: f32, c: u32) {
        if c & 0xff == 0 {
            return;
        }
        let stops = [
            D2D1_GRADIENT_STOP { position: 0.0, color: color(c) },
            D2D1_GRADIENT_STOP { position: 1.0, color: color(c & 0xffffff00) },
        ];
        unsafe {
            let Ok(coll) = self.t().CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else { return };
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 { X: cx, Y: cy },
                gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                radiusX: rx,
                radiusY: ry,
            };
            if let Ok(b) = self.t().CreateRadialGradientBrush(&props, None, &coll) {
                self.t().FillRectangle(&r.d2d(), &b);
            }
        }
    }

    pub fn fill_round(&self, r: R, radius: f32, c: u32) {
        if c & 0xff == 0 {
            return;
        }
        let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.t().FillRoundedRectangle(&rr, &self.brush(c)) };
    }

    pub fn stroke_round(&self, r: R, radius: f32, c: u32, width: f32) {
        let r = r.inset(width / 2.0, width / 2.0);
        let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.t().DrawRoundedRectangle(&rr, &self.brush(c), width, None) };
    }


    pub fn segment(&self,x:f32,y:f32,x2:f32,y2:f32,color:u32){
        unsafe{self.t().DrawLine(Vector2{X:x,Y:y},Vector2{X:x2,Y:y2},&self.brush(color),1.5,None)}
    }
    /// Everything drawn next is scaled by `z` and moved to (`x`, `y`), until [`Gfx::unzoom`].
    pub fn zoom(&self, x: f32, y: f32, z: f32) {
        unsafe { self.t().SetTransform(&Matrix3x2 { M11: z, M12: 0.0, M21: 0.0, M22: z, M31: x, M32: y }) };
    }
    pub fn unzoom(&self) {
        unsafe { self.t().SetTransform(&Matrix3x2::identity()) };
    }
    /// A line through `points`.
    pub fn polyline(&self, points: &[(f32, f32)], c: u32, width: f32, dashed: bool) {
        let b = self.brush(c);
        let style = dashed.then(|| self.dashes()).flatten();
        for p in points.windows(2) {
            unsafe { self.t().DrawLine(Vector2 { X: p[0].0, Y: p[0].1 }, Vector2 { X: p[1].0, Y: p[1].1 }, &b, width, style.as_ref()) };
        }
    }
    fn dashes(&self) -> Option<ID2D1StrokeStyle> {
        let props = D2D1_STROKE_STYLE_PROPERTIES { dashStyle: D2D1_DASH_STYLE_DASH, ..Default::default() };
        self.dash.get_or_init(|| unsafe { self.factory.CreateStrokeStyle(&props, None).ok() }).clone()
    }
    pub fn triangle(&self, p: [(f32, f32); 3], c: u32) {
        unsafe {
            let Ok(g) = self.factory.CreatePathGeometry() else { return };
            let Ok(s) = g.Open() else { return };
            let v = p.map(|p| Vector2 { X: p.0, Y: p.1 });
            s.BeginFigure(v[0], D2D1_FIGURE_BEGIN_FILLED);
            s.AddLines(&v[1..]);
            s.EndFigure(D2D1_FIGURE_END_CLOSED);
            if s.Close().is_ok() {
                self.t().FillGeometry(&g, &self.brush(c), None);
            }
        }
    }
    pub fn ellipse(&self, cx: f32, cy: f32, r: f32, c: u32) {
        let e = D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: r, radiusY: r };
        unsafe { self.t().FillEllipse(&e, &self.brush(c)) };
    }

    pub fn clip(&self, r: R) {
        unsafe { self.t().PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED) };
    }

    pub fn unclip(&self) {
        unsafe { self.t().PopAxisAlignedClip() };
    }

    pub fn format(&self, f: Font) -> &IDWriteTextFormat {
        &self.formats[&f]
    }

    pub fn text(&self, s: &str, r: R, f: Font, c: u32, align: Align) {
        if s.is_empty() {
            return;
        }
        if self.is_code(f) {
            // Through a layout, so the code font's ligatures can be switched off.
            let a = match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            };
            unsafe {
                let Ok(l) = self.dwrite.CreateTextLayout(&wide(s), self.format(f), r.w.max(0.0), r.h.max(0.0)) else { return };
                let _ = l.SetTextAlignment(a);
                self.plain_glyphs(&l, f);
                self.t().DrawTextLayout(Vector2 { X: r.x, Y: r.y }, &l, &self.brush(c), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            return;
        }
        let fmt = self.format(f);
        unsafe {
            let _ = fmt.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            self.t().DrawText(&wide(s), fmt, &r.d2d(), &self.brush(c), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        }
    }

    pub fn measure(&self, s: &str, f: Font) -> f32 {
        unsafe {
            let Ok(l) = self.dwrite.CreateTextLayout(&wide(s), self.format(f), 100000.0, 100.0) else { return 0.0 };
            self.plain_glyphs(&l, f);
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            m.widthIncludingTrailingWhitespace
        }
    }

    pub fn layout(&self, s: &[u16], f: Font, height: f32) -> Option<IDWriteTextLayout> {
        let l = unsafe { self.dwrite.CreateTextLayout(s, self.format(f), 100000.0, height).ok()? };
        self.plain_glyphs(&l, f);
        Some(l)
    }

    fn is_code(&self, f: Font) -> bool {
        matches!(f, Font::Code | Font::Code12 | Font::Term | Font::TermBold | Font::TermItalic)
    }

    /// One glyph per character in the code fonts (see [`Gfx::code_typography`]).
    fn plain_glyphs(&self, l: &IDWriteTextLayout, f: Font) {
        if self.is_code(f) {
            self.plain_range(l, 0, u32::MAX);
        }
    }

    /// The same for part of a layout made elsewhere, such as code in Markdown.
    pub fn plain_range(&self, l: &IDWriteTextLayout, start: u32, len: u32) {
        if let Some(t) = &self.code_typography {
            unsafe {
                let _ = l.SetTypography(t, DWRITE_TEXT_RANGE { startPosition: start, length: len });
            }
        }
    }

    pub fn color_range(&self, l: &IDWriteTextLayout, start: u32, len: u32, c: u32) {
        unsafe {
            let b = self.brush(c);
            let _ = l.SetDrawingEffect(&b, DWRITE_TEXT_RANGE { startPosition: start, length: len });
        }
    }

    pub const SPACING: bool = true;
    /// Free room before and after each character of a range.
    pub fn space_out(&self, l: &IDWriteTextLayout, start: u32, len: u32, before: f32, after: f32) {
        if let Ok(l) = l.cast::<IDWriteTextLayout1>() {
            unsafe {
                let _ = l.SetCharacterSpacing(before, after, 0.0, DWRITE_TEXT_RANGE { startPosition: start, length: len });
            }
        }
    }

    pub fn draw_layout(&self, l: &IDWriteTextLayout, x: f32, y: f32, c: u32) {
        unsafe { self.t().DrawTextLayout(Vector2 { X: x, Y: y }, l, &self.brush(c), D2D1_DRAW_TEXT_OPTIONS_NONE) };
    }

    /// Draws an expui icon scaled into a `size` square, picking (or deriving) the dark variant.
    pub fn icon(&self, ic: crate::icons::Icon, dark: bool, x: f32, y: f32, size: f32) {
        let Some(dc) = &self.dc5 else { return };
        let key = ic.light.as_ptr() as usize * 2 + dark as usize;
        let doc = {
            let mut cache = self.svgs.borrow_mut();
            cache
                .entry(key)
                .or_insert_with(|| unsafe {
                    let owned;
                    let bytes: &[u8] = match (dark, ic.dark) {
                        (true, Some(d)) => d,
                        (true, None) => {
                            owned = crate::icons::darken(ic.light);
                            &owned
                        }
                        _ => ic.light,
                    };
                    let native = svg_size(bytes);
                    let stream = SHCreateMemStream(Some(bytes))?;
                    dc.CreateSvgDocument(&stream, D2D_SIZE_F { width: native, height: native }).ok().map(|d| (d, native))
                })
                .clone()
        };
        let Some((doc, native)) = doc else { return };
        self.draw_svg(&doc,native,x,y,size);
    }
    /// [`Gfx::icon`] from a bitmap: for pictures with hundreds of icons, at any zoom.
    pub fn icon_copy(&self, ic: crate::icons::Icon, dark: bool, x: f32, y: f32, size: f32, zoom: f32) {
        // Enough pixels for the zoom, in a few steps only.
        let px = [16u32, 24, 32, 48].into_iter().find(|p| *p as f32 >= size * zoom * self.dpi / 96.0 * 0.95).unwrap_or(64);
        let key = (ic.light.as_ptr() as u64) << 8 | (dark as u64) << 7 | px as u64;
        let old = self.bitmaps.borrow().get(&key).cloned();
        let made = old.or_else(|| unsafe {
            let side = D2D_SIZE_F { width: size, height: size };
            let pixels = D2D_SIZE_U { width: px, height: px };
            let rt = self.t().CreateCompatibleRenderTarget(Some(&side), Some(&pixels), None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok()?;
            let dc = rt.cast::<ID2D1DeviceContext5>().ok()?;
            let bytes = if dark { ic.dark.map_or_else(|| crate::icons::darken(ic.light), <[u8]>::to_vec) } else { ic.light.to_vec() };
            let native = svg_size(&bytes);
            let doc = dc.CreateSvgDocument(&SHCreateMemStream(Some(&bytes))?, D2D_SIZE_F { width: native, height: native }).ok()?;
            rt.BeginDraw();
            rt.Clear(None);
            dc.SetTransform(&Matrix3x2 { M11: size / native, M12: 0.0, M21: 0.0, M22: size / native, M31: 0.0, M32: 0.0 });
            dc.DrawSvgDocument(&doc);
            rt.EndDraw(None, None).ok()?;
            let b = rt.GetBitmap().ok()?;
            self.bitmaps.borrow_mut().insert(key, b.clone());
            Some(b)
        });
        match made {
            Some(b) => unsafe { self.t().DrawBitmap(&b, Some(&R::new(x, y, size, size).d2d()), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) },
            None => self.icon(ic, dark, x, y, size),
        }
    }
    pub fn catalog_svg(&self,svg:&str,x:f32,y:f32,size:f32)->bool{
        let Some(dc)=&self.dc5 else{return false};
        let native=svg_size(svg.as_bytes());
        if !native.is_finite() || native<=0.{return false}
        let key=blake3::hash(svg.as_bytes());
        let mut cache=self.catalog_icons.borrow_mut();
        let doc=if let Some(doc)=cache.get(&key){doc}else{
            if cache.len()>=32{cache.clear();}
            let Some(stream)=(unsafe{SHCreateMemStream(Some(svg.as_bytes()))}) else{return false};
            let Ok(doc)=(unsafe{dc.CreateSvgDocument(&stream,D2D_SIZE_F{width:native,height:native})}) else{return false};
            cache.entry(key).or_insert(doc)
        };
        {
            self.clip(R::new(x,y,size,size));
            self.draw_svg(doc,native,x,y,size);
            self.unclip();
        }
        true
    }
    pub fn paragraph(&self,s:&str,r:R,font:Font,color:u32)->f32{
        unsafe{
            let Ok(l)=self.dwrite.CreateTextLayout(&wide(s),self.format(font),r.w.max(1.),100000.) else{return 0.};
            self.plain_glyphs(&l,font);
            let _=l.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            let _=l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _=l.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,20.,15.);
            let mut metrics=DWRITE_TEXT_METRICS::default();
            let _=l.GetMetrics(&mut metrics);
            self.draw_layout(&l,r.x,r.y,color);
            metrics.height
        }
    }
    fn draw_svg(&self,doc:&ID2D1SvgDocument,native:f32,x:f32,y:f32,size:f32){
        let Some(dc)=&self.dc5 else{return};
        unsafe {
            let mut old = Matrix3x2::default();
            dc.GetTransform(&mut old);
            let s = size / native;
            let m = Matrix3x2 { M11: s, M12: 0.0, M21: 0.0, M22: s, M31: x.round(), M32: y.round() };
            dc.SetTransform(&(m * old));
            dc.DrawSvgDocument(doc);
            dc.SetTransform(&old);
        }
    }
}

/// The `width` attribute of an icon's root element (16 or 20 for IntelliJ icons).
fn svg_size(svg: &[u8]) -> f32 {
    let head = std::str::from_utf8(&svg[..svg.len().min(400)]).unwrap_or("");
    head.split("width=\"").nth(1).and_then(|r| r.split('"').next()).and_then(|v| v.trim_end_matches("px").parse().ok()).unwrap_or(16.0)
}

impl Gfx {
    pub fn plot(&self, r:R, w:u32, h:u32, bytes:&[u8]){
        if !(1..=900).contains(&w)|| !(1..=700).contains(&h)|| bytes.len()!=(w*h*4) as usize {return}
        let props=D2D1_BITMAP_PROPERTIES{ pixelFormat:D2D1_PIXEL_FORMAT{format:windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode:D2D1_ALPHA_MODE_IGNORE},dpiX:96.,dpiY:96. };
        unsafe {
            if let Ok(bitmap)=self.t().CreateBitmap(D2D_SIZE_U{width:w,height:h},Some(bytes.as_ptr().cast()),w*4,&props){
                self.t().DrawBitmap(&bitmap,Some(&r.d2d()),1.,D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,None);
            }
        }
    }
}

fn next_target() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// An encoded image decoded for a viewer; made on any thread, drawn by [`Gfx::draw_picture`].
pub struct Picture {
    /// Premultiplied BGRA rows of the decoded size.
    pub pixels: Vec<u8>,
    decoded: (u32, u32),
    /// The image's own size (`pixels` may be scaled down).
    pub size: (u32, u32),
    /// Its bitmap on the target with this id; released with the picture.
    bitmap: RefCell<Option<(u64, ID2D1Bitmap)>>,
}

// Decoded on a worker; the bitmap is only made and used on the UI thread afterwards.
unsafe impl Send for Picture {}

impl Picture {
    /// The first frame (the largest one of an icon), scaled to `max` on its longest side.
    pub fn decode(bytes: &[u8], max: u32) -> Option<Self> {
        use windows::Win32::Graphics::Imaging::*;
        use windows::Win32::System::Com::*;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let stream = wic.CreateStream().ok()?;
            stream.InitializeFromMemory(bytes).ok()?;
            let decoder = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
            let dims = |f: &IWICBitmapFrameDecode| {
                let (mut w, mut h) = (0, 0);
                f.GetSize(&mut w, &mut h).ok().filter(|_| w > 0 && h > 0).map(|_| (w, h))
            };
            let mut frame = decoder.GetFrame(0).ok()?;
            if bytes.starts_with(&[0, 0, 1, 0]) {
                for i in 1..decoder.GetFrameCount().unwrap_or(1) {
                    if let Ok(f) = decoder.GetFrame(i) && dims(&f).map(|s| s.0) > dims(&frame).map(|s| s.0) { frame = f; }
                }
            }
            let size = dims(&frame)?;
            let (mut w, mut h) = size;
            let mut src: IWICBitmapSource = frame.cast().ok()?;
            if w.max(h) > max {
                let s = max as f32 / w.max(h) as f32;
                (w, h) = (((w as f32 * s).round() as u32).max(1), ((h as f32 * s).round() as u32).max(1));
                let scaler = wic.CreateBitmapScaler().ok()?;
                scaler.Initialize(&src, w, h, WICBitmapInterpolationModeFant).ok()?;
                src = scaler.cast().ok()?;
            }
            let conv = wic.CreateFormatConverter().ok()?;
            conv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
            let mut pixels = vec![0u8; w as usize * h as usize * 4];
            conv.CopyPixels(std::ptr::null(), w * 4, &mut pixels).ok()?;
            let p = Self { pixels, decoded: (w, h), size, bitmap: RefCell::default() };
            Some(p.turned(exif_orientation(bytes)))
        }
    }

    /// Applies a JPEG's EXIF orientation (1 = as stored), as browsers do.
    fn turned(self, o: u16) -> Self {
        if !(2..=8).contains(&o) { return self; }
        let (w, h) = (self.decoded.0 as usize, self.decoded.1 as usize);
        let swap = o >= 5;
        let (nw, nh) = if swap { (h, w) } else { (w, h) };
        let mut out = Vec::with_capacity(self.pixels.len());
        for y in 0..nh {
            for x in 0..nw {
                let (sx, sy) = match o {
                    2 => (w - 1 - x, y),
                    3 => (w - 1 - x, h - 1 - y),
                    4 => (x, h - 1 - y),
                    5 => (y, x),
                    6 => (y, h - 1 - x),
                    7 => (w - 1 - y, h - 1 - x),
                    _ => (w - 1 - y, x),
                };
                let i = (sy * w + sx) * 4;
                out.extend_from_slice(&self.pixels[i..i + 4]);
            }
        }
        let size = if swap { (self.size.1, self.size.0) } else { self.size };
        Self { pixels: out, decoded: (nw as u32, nh as u32), size, bitmap: RefCell::default() }
    }
}

/// The orientation tag of a JPEG's EXIF block, or 1.
fn exif_orientation(b: &[u8]) -> u16 {
    let find = || -> Option<u16> {
        if !b.starts_with(&[0xff, 0xd8]) { return None; }
        let mut i = 2;
        while b.get(i) == Some(&0xff) {
            let (kind, len) = (*b.get(i + 1)?, u16::from_be_bytes([*b.get(i + 2)?, *b.get(i + 3)?]) as usize);
            if kind == 0xda { return None; }
            if kind == 0xe1 && b.get(i + 4..i + 10)? == b"Exif\0\0" {
                let t = b.get(i + 10..i + 2 + len)?;
                let le = t.starts_with(b"II");
                let u16_at = |p: usize| t.get(p..p + 2).map(|v| if le { u16::from_le_bytes([v[0], v[1]]) } else { u16::from_be_bytes([v[0], v[1]]) });
                let lo = |p: usize| Some(if le { u16_at(p)? as usize | (u16_at(p + 2)? as usize) << 16 } else { (u16_at(p)? as usize) << 16 | u16_at(p + 2)? as usize });
                let ifd = lo(4)?;
                return (0..u16_at(ifd)? as usize).map(|n| ifd + 2 + n * 12).find(|&p| u16_at(p) == Some(0x112)).and_then(|p| u16_at(p + 8));
            }
            i += 2 + len;
        }
        None
    };
    find().unwrap_or(1)
}

impl Gfx {
    /// Draws `p` stretched into `dst`, uploading its bitmap the first time.
    pub fn draw_picture(&self, p: &Picture, dst: R) {
        let Some(dc) = &self.dc5 else { return };
        let mut cache = p.bitmap.borrow_mut();
        let bitmap = match cache.as_ref() {
            Some((id, b)) if *id == self.target_id => b.clone(),
            _ => {
                let (w, h) = p.decoded;
                let props = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96., dpiY: 96. };
                let Ok(b) = (unsafe { self.t().CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(p.pixels.as_ptr().cast()), w * 4, &props) }) else { return };
                *cache = Some((self.target_id, b.clone()));
                b
            }
        };
        // Pixels stay sharp when zoomed in; a shrunken image is filtered.
        let z = dst.w / p.decoded.0 as f32 * self.dpi / 96.0;
        let mode = if z >= 3.0 { D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR } else if z < 1.0 { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC } else { D2D1_INTERPOLATION_MODE_LINEAR };
        unsafe { dc.DrawBitmap(&bitmap, Some(&dst.d2d()), 1.0, mode, None, None) };
    }

    /// Draws an SVG document of `size` (its viewport) stretched into `dst`; false when it is not valid.
    pub fn svg(&self, src: &str, size: (f32, f32), dst: R) -> bool {
        let Some(dc) = &self.dc5 else { return false };
        let key = blake3::hash(src.as_bytes());
        let mut cache = self.catalog_icons.borrow_mut();
        if !cache.contains_key(&key) {
            if cache.len() >= 32 { cache.clear(); }
            let Some(stream) = (unsafe { SHCreateMemStream(Some(src.as_bytes())) }) else { return false };
            let Ok(doc) = (unsafe { dc.CreateSvgDocument(&stream, D2D_SIZE_F { width: size.0, height: size.1 }) }) else { return false };
            cache.insert(key, doc);
        }
        let doc = &cache[&key];
        self.clip(dst);
        unsafe {
            let mut old = Matrix3x2::default();
            dc.GetTransform(&mut old);
            let m = Matrix3x2 { M11: dst.w / size.0, M12: 0.0, M21: 0.0, M22: dst.h / size.1, M31: dst.x, M32: dst.y };
            dc.SetTransform(&(m * old));
            dc.DrawSvgDocument(doc);
            dc.SetTransform(&old);
        }
        self.unclip();
        true
    }

    /// The pixel size of picture `key`, decoding `bytes()` (PNG, JPEG, GIF, WebP, BMP…) the first
    /// time. `None` when the bytes are not a picture WIC can read.
    pub fn picture_size(&self, key: u64, bytes: &dyn Fn() -> Option<Vec<u8>>) -> Option<(u32, u32)> {
        let mut cache = self.pictures.borrow_mut();
        if !cache.contains_key(&key) {
            if cache.len() >= MAX_PICTURES {
                cache.clear();
                self.bitmaps.borrow_mut().clear();
            }
            cache.insert(key, bytes().and_then(|b| decode_picture(&b)));
        }
        cache.get(&key).and_then(|d| d.as_ref()).map(|d| d.size)
    }

    /// Draws picture `key` into `r`: scaled to cover it (cropped) or to fit inside it (`cover` false,
    /// centred). The decoded picture and its bitmap are cached, so a repaint only draws.
    pub fn picture(&self, key: u64, bytes: &dyn Fn() -> Option<Vec<u8>>, r: R, cover: bool) -> Option<(u32, u32)> {
        let (w, h) = self.picture_size(key, bytes)?;
        let target = self.target.as_ref()?;
        let bitmap = {
            let mut bitmaps = self.bitmaps.borrow_mut();
            match bitmaps.get(&key) {
                Some(b) => b.clone(),
                None => {
                    let cache = self.pictures.borrow();
                    let d = cache.get(&key)?.as_ref()?;
                    let b = unsafe { target.CreateBitmapFromWicBitmap(&d.wic, None) }.ok()?;
                    bitmaps.insert(key, b.clone());
                    b
                }
            }
        };
        let (dst, src) = picture_rects(w as f32, h as f32, r, cover);
        let src = D2D_RECT_F { left: src.x, top: src.y, right: src.r(), bottom: src.b() };
        unsafe { target.DrawBitmap(&bitmap, Some(&dst.d2d()), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, Some(&src)) };
        Some((w, h))
    }
}

/// Where a `w`×`h` picture lands in `r` and which part of it shows (both in its own pixels for the
/// source): `cover` crops the overflow, otherwise the whole picture fits, centred.
pub fn picture_rects(w: f32, h: f32, r: R, cover: bool) -> (R, R) {
    let scale = if cover { (r.w / w).max(r.h / h) } else { (r.w / w).min(r.h / h) };
    if cover {
        let (sw, sh) = (r.w / scale, r.h / scale);
        (r, R::new((w - sw) / 2.0, (h - sh) / 2.0, sw, sh))
    } else {
        let (dw, dh) = (w * scale, h * scale);
        (R::new(r.x + (r.w - dw) / 2.0, r.y + (r.h - dh) / 2.0, dw, dh), R::new(0.0, 0.0, w, h))
    }
}

/// Decodes the first frame of an encoded picture to premultiplied BGRA, scaled down to
/// [`MAX_DECODED`] on its longest side.
fn decode_picture(bytes: &[u8]) -> Option<Decoded> {
    use windows::Win32::Graphics::Imaging::*;
    unsafe {
        let wic = wic_factory()?;
        let stream = wic.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;
        let decoder = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 {
            return None;
        }
        let src: IWICBitmapSource = if w.max(h) > MAX_DECODED {
            let s = MAX_DECODED as f32 / w.max(h) as f32;
            (w, h) = (((w as f32 * s).round() as u32).max(1), ((h as f32 * s).round() as u32).max(1));
            let scaler = wic.CreateBitmapScaler().ok()?;
            scaler.Initialize(&frame, w, h, WICBitmapInterpolationModeFant).ok()?;
            scaler.cast().ok()?
        } else {
            frame.cast().ok()?
        };
        let conv = wic.CreateFormatConverter().ok()?;
        conv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
        // Copy the pixels now: the stream reads from `bytes`, which the caller drops.
        let bmp = wic.CreateBitmapFromSource(&conv, WICBitmapCacheOnLoad).ok()?;
        Some(Decoded { wic: bmp, size: (w, h) })
    }
}

thread_local! {
    static WIC: RefCell<Option<windows::Win32::Graphics::Imaging::IWICImagingFactory>> = const { RefCell::new(None) };
}

/// The WIC factory of this (UI) thread.
pub fn wic_factory() -> Option<windows::Win32::Graphics::Imaging::IWICImagingFactory> {
    use windows::Win32::System::Com::*;
    WIC.with(|f| {
        let mut f = f.borrow_mut();
        if f.is_none() {
            *f = unsafe { CoCreateInstance(&windows::Win32::Graphics::Imaging::CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.ok();
        }
        f.clone()
    })
}

/// Contextual alternates and standard ligatures off: the code font keeps one glyph per character.
fn no_ligatures(dwrite: &IDWriteFactory) -> Option<IDWriteTypography> {
    unsafe {
        let t = dwrite.CreateTypography().ok()?;
        for tag in [DWRITE_FONT_FEATURE_TAG_CONTEXTUAL_ALTERNATES, DWRITE_FONT_FEATURE_TAG_STANDARD_LIGATURES, DWRITE_FONT_FEATURE_TAG_CONTEXTUAL_LIGATURES] {
            t.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: tag, parameter: 0 }).ok()?;
        }
        Some(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders `draw` off-screen and returns the PNG bytes.
    fn shot(g: &mut Gfx, name: &str, draw: impl FnOnce(&Gfx)) -> Vec<u8> {
        let path = std::env::temp_dir().join(format!("osiris-liga-{}-{name}.png", std::process::id()));
        let snap = g.begin_snapshot(120.0, 24.0).unwrap();
        g.clear(0x000000ff);
        draw(g);
        g.end_snapshot(snap, &path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        bytes
    }

    /// `numbercall">-1<`: JetBrains Mono turns `>-` (and `->`, `==`, `>=`) into joined
    /// glyphs through contextual alternates unless the code layouts switch them off.
    /// Each line must look exactly like its characters drawn one by one.
    #[test]
    fn code_text_keeps_one_glyph_per_character() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        let mut g = Gfx::new(HWND::default(), 96.0).unwrap();
        let cw = g.char_w;
        for (n, s) in ["\">-1<", "a->b", "x==y", "a>=b"].into_iter().enumerate() {
            let r = R { x: 0.0, y: 0.0, w: 120.0, h: 24.0 };
            let one_by_one = shot(&mut g, &format!("{n}-chars"), |g| {
                for (i, ch) in s.chars().enumerate() {
                    g.text(&ch.to_string(), R { x: i as f32 * cw, ..r }, Font::Code, 0xffffffff, Align::Left);
                }
            });
            let line = shot(&mut g, &format!("{n}-text"), |g| g.text(s, r, Font::Code, 0xffffffff, Align::Left));
            let laid = shot(&mut g, &format!("{n}-layout"), |g| {
                let l = g.layout(&wide(s), Font::Code, 24.0).unwrap();
                g.draw_layout(&l, 0.0, 0.0, 0xffffffff);
            });
            let ligated = shot(&mut g, &format!("{n}-raw"), |g| unsafe {
                g.t().DrawText(&wide(s), g.format(Font::Code), &r.d2d(), &g.brush(0xffffffff), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            });
            assert_ne!(ligated, one_by_one, "{s}: the font should ligate by default, else this test proves nothing");
            assert!(line == one_by_one, "{s}: Gfx::text ligated");
            assert!(laid == one_by_one, "{s}: Gfx::layout ligated");
        }
    }
}
