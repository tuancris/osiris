//! CoreGraphics + CoreText painter with the API of the Direct2D one (`../gfx.rs`), so the
//! workbench paints the same frame on macOS. Everything is drawn in points into the CGContext
//! of the current `drawRect:` (AppKit scales it for Retina); without one (tests, snapshots)
//! frames go to an off-screen bitmap.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::DirectWrite::*;
use windows::mac::ffi::*;

#[path = "svg.rs"]
mod svg;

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
    fn cg(&self) -> CGRect {
        CGRect::new(self.x as f64, self.y as f64, self.w.max(0.0) as f64, self.h.max(0.0) as f64)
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
pub struct Snapshot {
    ctx: CGContextRef,
    saved: (CGContextRef, u32),
}

/// A reusable bitmap for frames painted outside `drawRect:`.
struct Scratch {
    ctx: CGContextRef,
    size: (usize, usize),
}

impl Drop for Scratch {
    fn drop(&mut self) {
        unsafe { CGContextRelease(self.ctx) };
    }
}

pub struct Gfx {
    #[allow(dead_code)]
    hwnd: HWND,
    pub dwrite: IDWriteFactory,
    formats: HashMap<Font, IDWriteTextFormat>,
    pub dpi: f32,
    pub code_size: f32,
    pub line_h: f32,
    pub char_w: f32,
    /// Cell of the terminal font.
    pub term_w: f32,
    pub term_h: f32,
    term_font: (String, f32),
    ui_family: String,
    code_family: String,
    ctx: Cell<CGContextRef>,
    depth: Cell<u32>,
    size: (u32, u32),
    scratch: RefCell<Option<Scratch>>,
    /// Pictures by caller key (see [`Gfx::picture`]), decoded once; `None` when unreadable.
    pictures: RefCell<HashMap<u64, Option<(Cf, (u32, u32))>>>,
    /// SVG previews by source and pixel size; `None` when AppKit cannot read them.
    drawings: RefCell<HashMap<(blake3::Hash, (u32, u32)), Option<Cf>>>,
}

/// Pictures kept decoded; older ones are dropped together when there are more.
const MAX_PICTURES: usize = 32;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// Inter and JetBrains Mono, the faces the Windows build bundles, under the SIL OFL 1.1.
const BUNDLED_FONTS: [&[u8]; 5] = [
    include_bytes!("../../../fonts/Inter-Regular.otf"),
    include_bytes!("../../../fonts/Inter-SemiBold.otf"),
    include_bytes!("../../../fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../../../fonts/JetBrainsMono-Bold.ttf"),
    include_bytes!("../../../fonts/JetBrainsMono-Italic.ttf"),
];

/// The system fonts plus the bundled ones (one collection for everything on macOS).
pub fn font_collection(_: &IDWriteFactory) -> Option<IDWriteFontCollection> {
    Some(IDWriteFontCollection)
}

fn family_installed(name: &str) -> bool {
    family_exists(name)
}

const FLIP: CGAffineTransform = CGAffineTransform { a: 1.0, b: 0.0, c: 0.0, d: -1.0, tx: 0.0, ty: 0.0 };

/// A premultiplied RGBA bitmap context of `w`×`h` pixels with a y-down CTM.
fn bitmap(w: usize, h: usize) -> CGContextRef {
    unsafe {
        let cs = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        // kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little: BGRA in memory.
        let ctx = CGBitmapContextCreate(std::ptr::null_mut(), w.max(1), h.max(1), 8, 0, cs, 2 | (2 << 12));
        CGColorSpaceRelease(cs);
        if !ctx.is_null() {
            CGContextTranslateCTM(ctx, 0.0, h as f64);
            CGContextScaleCTM(ctx, 1.0, -1.0);
        }
        ctx
    }
}

/// Settings › Editor › Font › Main font weight.
fn code_weight() -> DWRITE_FONT_WEIGHT {
    DWRITE_FONT_WEIGHT(crate::state::options().editor.font_weight.clamp(100, 900) as _)
}

impl Gfx {
    pub fn new(hwnd: HWND, dpi: f32) -> windows::core::Result<Self> {
        windows::mac::add_fonts(&BUNDLED_FONTS);
        let ui = ["Inter", "Inter Variable", "SF Pro Text", "Helvetica Neue"].into_iter().find(|f| family_installed(f)).unwrap_or("Helvetica Neue");
        let code = ["JetBrains Mono", "SF Mono", "Menlo"].into_iter().find(|f| family_installed(f)).unwrap_or("Menlo");
        let mut g = Self {
            hwnd,
            dwrite: IDWriteFactory,
            formats: HashMap::new(),
            dpi,
            code_size: 13.0,
            line_h: 22.0,
            char_w: 7.8,
            term_w: 7.8,
            term_h: 17.0,
            term_font: Default::default(),
            ui_family: ui.into(),
            code_family: code.into(),
            ctx: Cell::new(std::ptr::null_mut()),
            depth: Cell::new(0),
            size: (1280, 820),
            scratch: RefCell::new(None),
            pictures: RefCell::default(),
            drawings: RefCell::default(),
        };
        g.build_formats()?;
        Ok(g)
    }

    fn build_formats(&mut self) -> windows::core::Result<()> {
        unsafe {
            let mk = |fam: &str, size: f32, weight: DWRITE_FONT_WEIGHT| -> windows::core::Result<IDWriteTextFormat> {
                let f = IDWriteTextFormat::new(fam, size, weight.0, false);
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                f.SetTrimming(&trimming, ())?;
                Ok(f)
            };
            let a = &crate::state::options().appearance;
            let ui = if a.use_custom_font { a.ui_font_size.clamp(8., 32.) } else { 13. };
            let fam = self.ui_family.clone();
            self.formats.insert(Font::Ui13, mk(&fam, ui, DWRITE_FONT_WEIGHT_NORMAL)?);
            self.formats.insert(Font::Ui13Bold, mk(&fam, ui, DWRITE_FONT_WEIGHT_SEMI_BOLD)?);
            self.formats.insert(Font::Ui12, mk(&fam, ui - 1.0, DWRITE_FONT_WEIGHT_NORMAL)?);
            self.formats.insert(Font::Ui11, mk(&fam, ui - 2.0, DWRITE_FONT_WEIGHT_NORMAL)?);
            self.formats.insert(Font::Ui14, mk(&fam, ui + 1.0, DWRITE_FONT_WEIGHT_NORMAL)?);
            self.formats.insert(Font::Ui18Bold, mk(&fam, ui + 5., DWRITE_FONT_WEIGHT_SEMI_BOLD)?);
            self.formats.insert(Font::Ui15, mk(&fam, ui + 2.0, DWRITE_FONT_WEIGHT_NORMAL)?);
            let code_fam = self.code_family.clone();
            self.formats.insert(Font::Code12, mk(&code_fam, self.code_size - 1.0, code_weight())?);
            let code = IDWriteTextFormat::new(&code_fam, self.code_size, code_weight().0, false);
            code.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            code.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            // One monospace cell, for tab stops and horizontal scrolling.
            self.char_w = code.measure("MMMMMMMMMM") / 10.0;
            code.SetIncrementalTabStop(self.char_w * crate::state::options().editor.tab_size.clamp(1, 16) as f32)?;
            self.formats.insert(Font::Code, code);
            Ok(())
        }
    }

    /// Editor font (Settings > Editor > Font). Unknown families fall back to the current one.
    pub fn set_code_font(&mut self, family: &str, size: f32, spacing: f32) {
        if family_installed(family) {
            self.code_family = family.to_owned();
        }
        self.code_size = size.clamp(8.0, 36.0);
        self.line_h = (self.code_size * spacing).clamp(self.code_size, 120.0).round();
        let a = &crate::state::options().appearance;
        let family = [a.ui_font_family.as_str(), a.ui_font_fallback.as_str()]
            .into_iter()
            .filter(|f| a.use_custom_font && !f.is_empty())
            .chain(["Inter", "SF Pro Text", "Helvetica Neue"])
            .find(|f| family_installed(f))
            .unwrap_or("Helvetica Neue");
        self.ui_family = family.to_owned();
        let _ = self.build_formats();
    }

    fn c(&self) -> CGContextRef {
        self.ctx.get()
    }

    /// The terminal's font: `family` (`None` = the editor's) at `size`; sets `term_w` and `term_h`.
    pub fn set_term_font(&mut self, family: Option<&str>, size: f32) {
        let family = family.filter(|f| family_installed(f)).map_or_else(|| self.code_family.clone(), str::to_owned);
        if self.term_font == (family.clone(), size) {
            return;
        }
        for (f, weight, italic) in [(Font::Term, DWRITE_FONT_WEIGHT_NORMAL.0, false), (Font::TermBold, 700, false), (Font::TermItalic, DWRITE_FONT_WEIGHT_NORMAL.0, true)] {
            let format = IDWriteTextFormat::new(&family, size, weight, italic);
            unsafe {
                let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            }
            if f == Font::Term {
                self.term_w = format.measure("MMMMMMMMMM") / 10.0;
                self.term_h = format.line_height().ceil();
            }
            self.formats.insert(f, format);
        }
        self.term_font = (family, size);
    }

    /// Wrapped multi-line text in any installed (or bundled) family, with a fixed line height.
    pub fn text_block(&self, s: &str, r: R, family: &str, size: f32, line_h: f32, c: u32) {
        if s.is_empty() || r.w <= 0.0 {
            return;
        }
        let f = IDWriteTextFormat::new(family, size, 400, false);
        unsafe {
            let _ = f.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line_h, line_h * 0.8);
        }
        let l = IDWriteTextLayout::new(&wide(s), &f, r.w, r.h);
        self.clip(r);
        l.draw(self.c(), r.x, r.y, c);
        self.unclip();
    }

    /// Whether `name` resolves in the system or bundled fonts.
    pub fn has_family(&self, name: &str) -> bool {
        family_installed(name)
    }

    /// Settings › Appearance › Antialiasing. macOS draws greyscale; "none" turns it off.
    pub fn set_text_aa(&self, mode: &str) {
        let ctx = self.c();
        if !ctx.is_null() {
            unsafe { CGContextSetShouldAntialias(ctx, mode != "none") };
        }
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        self.size = (w.max(1), h.max(1));
    }

    pub fn set_dpi(&mut self, dpi: f32) {
        self.dpi = dpi;
    }

    fn scale(&self) -> f64 {
        (self.dpi / 96.0).max(0.25) as f64
    }

    /// Starts a frame: the view's context inside `drawRect:`, else an off-screen bitmap.
    pub fn begin(&mut self) -> bool {
        let mut ctx = windows::mac::current_context();
        if ctx.is_null() {
            let (w, h) = (self.size.0 as usize, self.size.1 as usize);
            let mut s = self.scratch.borrow_mut();
            if s.as_ref().is_none_or(|s| s.size != (w, h)) {
                let c = bitmap(w, h);
                if c.is_null() {
                    return false;
                }
                *s = Some(Scratch { ctx: c, size: (w, h) });
            }
            ctx = s.as_ref().map(|s| s.ctx).unwrap_or(std::ptr::null_mut());
        }
        if ctx.is_null() {
            return false;
        }
        self.ctx.set(ctx);
        self.depth.set(0);
        unsafe {
            CGContextSaveGState(ctx);
            let k = self.scale();
            CGContextScaleCTM(ctx, k, k);
            CGContextSetTextMatrix(ctx, FLIP);
            CGContextSetShouldAntialias(ctx, true);
            CGContextSetShouldSubpixelPositionFonts(ctx, true);
            CGContextSetShouldSubpixelQuantizeFonts(ctx, true);
            CGContextSetInterpolationQuality(ctx, 3);
        }
        true
    }

    pub fn end(&mut self) {
        let ctx = self.c();
        if ctx.is_null() {
            return;
        }
        unsafe {
            for _ in 0..self.depth.replace(0) {
                CGContextRestoreGState(ctx);
            }
            CGContextRestoreGState(ctx);
        }
        self.ctx.set(std::ptr::null_mut());
    }

    /// Starts drawing into an off-screen bitmap of `w`×`h` points (at 2× for Retina-sharp
    /// PNGs) instead of the window. Nothing touches the screen.
    pub fn begin_snapshot(&mut self, w: f32, h: f32) -> windows::core::Result<Snapshot> {
        let k = 2.0 * self.scale();
        let ctx = bitmap((w as f64 * k).round() as usize, (h as f64 * k).round() as usize);
        if ctx.is_null() {
            return Err(windows::core::Error::empty());
        }
        let saved = (self.ctx.replace(ctx), self.depth.replace(0));
        unsafe {
            CGContextSaveGState(ctx);
            CGContextScaleCTM(ctx, k, k);
            CGContextSetTextMatrix(ctx, FLIP);
            CGContextSetShouldSubpixelPositionFonts(ctx, true);
        }
        Ok(Snapshot { ctx, saved })
    }

    /// Finishes a [`Gfx::begin_snapshot`] frame, restores the window context and writes the PNG.
    pub fn end_snapshot(&mut self, snap: Snapshot, path: &std::path::Path) -> windows::core::Result<()> {
        let ctx = snap.ctx;
        unsafe {
            for _ in 0..self.depth.get() {
                CGContextRestoreGState(ctx);
            }
            CGContextRestoreGState(ctx);
        }
        self.ctx.set(snap.saved.0);
        self.depth.set(snap.saved.1);
        let ok = unsafe { write_png(ctx, path) };
        unsafe { CGContextRelease(ctx) };
        if ok { Ok(()) } else { Err(windows::core::Error::new(windows::core::E_FAIL, format!("cannot write {}", path.display()))) }
    }

    pub fn clear(&self, c: u32) {
        let ctx = self.c();
        if ctx.is_null() {
            return;
        }
        fill_color(ctx, c | 0xff);
        unsafe { CGContextFillRect(ctx, CGRect::new(-10.0, -10.0, 100_000.0, 100_000.0)) };
    }

    pub fn fill(&self, r: R, c: u32) {
        let ctx = self.c();
        if c & 0xff == 0 || ctx.is_null() || r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        fill_color(ctx, c);
        unsafe { CGContextFillRect(ctx, r.cg()) };
    }

    /// Fills `r` with an elliptical radial gradient from `c` at (`cx`, `cy`) to fully transparent
    /// at radii `rx`×`ry` (CSS `radial-gradient(rx ry at cx cy, c, transparent)`).
    pub fn radial(&self, r: R, cx: f32, cy: f32, rx: f32, ry: f32, c: u32) {
        let ctx = self.c();
        if c & 0xff == 0 || ctx.is_null() || rx <= 0.0 || ry <= 0.0 {
            return;
        }
        let f = |s: u32| ((c >> s) & 0xff) as f64 / 255.0;
        let comps = [f(24), f(16), f(8), f(0), f(24), f(16), f(8), 0.0];
        let locs = [0.0, 1.0];
        unsafe {
            let cs = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
            let g = CGGradientCreateWithColorComponents(cs, comps.as_ptr(), locs.as_ptr(), 2);
            CGColorSpaceRelease(cs);
            if g.is_null() {
                return;
            }
            CGContextSaveGState(ctx);
            CGContextClipToRect(ctx, r.cg());
            CGContextTranslateCTM(ctx, cx as f64, cy as f64);
            CGContextScaleCTM(ctx, 1.0, (ry / rx) as f64);
            let o = CGPoint { x: 0.0, y: 0.0 };
            CGContextDrawRadialGradient(ctx, g, o, 0.0, o, rx as f64, 0);
            CGContextRestoreGState(ctx);
            CFRelease(g);
        }
    }

    fn rounded(r: R, radius: f32) -> Option<Cf> {
        if r.w <= 0.0 || r.h <= 0.0 {
            return None;
        }
        let rad = radius.max(0.0).min(r.w / 2.0).min(r.h / 2.0) as f64;
        Cf::new(unsafe { CGPathCreateWithRoundedRect(r.cg(), rad, rad, std::ptr::null()) })
    }

    pub fn fill_round(&self, r: R, radius: f32, c: u32) {
        let ctx = self.c();
        if c & 0xff == 0 || ctx.is_null() {
            return;
        }
        if radius <= 0.0 {
            return self.fill(r, c);
        }
        let Some(p) = Self::rounded(r, radius) else { return };
        fill_color(ctx, c);
        unsafe {
            CGContextBeginPath(ctx);
            CGContextAddPath(ctx, p.get());
            CGContextFillPath(ctx);
        }
    }

    pub fn stroke_round(&self, r: R, radius: f32, c: u32, width: f32) {
        let ctx = self.c();
        if c & 0xff == 0 || ctx.is_null() {
            return;
        }
        let r = r.inset(width / 2.0, width / 2.0);
        let Some(p) = Self::rounded(r, radius) else { return };
        stroke_color(ctx, c);
        unsafe {
            CGContextSetLineWidth(ctx, width as f64);
            CGContextBeginPath(ctx);
            CGContextAddPath(ctx, p.get());
            CGContextStrokePath(ctx);
        }
    }

    pub fn segment(&self, x: f32, y: f32, x2: f32, y2: f32, color: u32) {
        let ctx = self.c();
        if ctx.is_null() {
            return;
        }
        stroke_color(ctx, color);
        unsafe {
            CGContextSetLineWidth(ctx, 1.5);
            CGContextSetLineCap(ctx, 0);
            CGContextBeginPath(ctx);
            CGContextMoveToPoint(ctx, x as f64, y as f64);
            CGContextAddLineToPoint(ctx, x2 as f64, y2 as f64);
            CGContextStrokePath(ctx);
        }
    }

    /// Everything drawn next is scaled by `z` and moved to (`x`, `y`), until [`Gfx::unzoom`].
    pub fn zoom(&self, x: f32, y: f32, z: f32) {
        let ctx = self.c();
        if ctx.is_null() {
            return;
        }
        unsafe {
            CGContextSaveGState(ctx);
            CGContextTranslateCTM(ctx, x as f64, y as f64);
            CGContextScaleCTM(ctx, z as f64, z as f64);
        }
        self.depth.set(self.depth.get() + 1);
    }
    pub fn unzoom(&self) {
        self.unclip();
    }
    /// A line through `points` (never dashed here).
    pub fn polyline(&self, points: &[(f32, f32)], c: u32, width: f32, _dashed: bool) {
        let ctx = self.c();
        if ctx.is_null() || points.is_empty() {
            return;
        }
        stroke_color(ctx, c);
        unsafe {
            CGContextSetLineWidth(ctx, width as f64);
            CGContextSetLineCap(ctx, 0);
            CGContextBeginPath(ctx);
            CGContextMoveToPoint(ctx, points[0].0 as f64, points[0].1 as f64);
            for p in &points[1..] {
                CGContextAddLineToPoint(ctx, p.0 as f64, p.1 as f64);
            }
            CGContextStrokePath(ctx);
        }
    }
    pub fn triangle(&self, p: [(f32, f32); 3], c: u32) {
        let ctx = self.c();
        if ctx.is_null() {
            return;
        }
        fill_color(ctx, c);
        unsafe {
            CGContextBeginPath(ctx);
            CGContextMoveToPoint(ctx, p[0].0 as f64, p[0].1 as f64);
            CGContextAddLineToPoint(ctx, p[1].0 as f64, p[1].1 as f64);
            CGContextAddLineToPoint(ctx, p[2].0 as f64, p[2].1 as f64);
            CGContextFillPath(ctx);
        }
    }

    pub fn ellipse(&self, cx: f32, cy: f32, r: f32, c: u32) {
        let ctx = self.c();
        if c & 0xff == 0 || ctx.is_null() {
            return;
        }
        fill_color(ctx, c);
        unsafe { CGContextFillEllipseInRect(ctx, CGRect::new((cx - r) as f64, (cy - r) as f64, (2.0 * r) as f64, (2.0 * r) as f64)) };
    }

    pub fn clip(&self, r: R) {
        let ctx = self.c();
        if ctx.is_null() {
            return;
        }
        unsafe {
            CGContextSaveGState(ctx);
            CGContextClipToRect(ctx, r.cg());
        }
        self.depth.set(self.depth.get() + 1);
    }

    pub fn unclip(&self) {
        let ctx = self.c();
        if ctx.is_null() || self.depth.get() == 0 {
            return;
        }
        unsafe { CGContextRestoreGState(ctx) };
        self.depth.set(self.depth.get() - 1);
    }

    pub fn format(&self, f: Font) -> &IDWriteTextFormat {
        &self.formats[&f]
    }

    pub fn text(&self, s: &str, r: R, f: Font, c: u32, align: Align) {
        let ctx = self.c();
        if s.is_empty() || ctx.is_null() || c & 0xff == 0 {
            return;
        }
        let fmt = self.format(f);
        unsafe {
            let _ = fmt.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
        }
        // Direct2D clips to the box; only a box shorter than the line needs it here.
        let tall = fmt.line_height() > r.h + 1.0;
        if tall {
            self.clip(r);
        }
        fmt.draw_text(ctx, s, r.x, r.y, r.w, r.h, c);
        if tall {
            self.unclip();
        }
        unsafe {
            let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        }
    }

    pub fn measure(&self, s: &str, f: Font) -> f32 {
        self.format(f).measure(s)
    }

    pub fn layout(&self, s: &[u16], f: Font, height: f32) -> Option<IDWriteTextLayout> {
        Some(IDWriteTextLayout::new(s, self.format(f), 100000.0, height))
    }

    pub fn color_range(&self, l: &IDWriteTextLayout, start: u32, len: u32, c: u32) {
        l.set_color(start, len, c);
    }

    pub const SPACING: bool = true;
    /// Free room before and after each character of a range.
    pub fn space_out(&self, l: &IDWriteTextLayout, start: u32, len: u32, before: f32, after: f32) {
        l.set_spacing(start, len, before, after);
    }

    pub fn draw_layout(&self, l: &IDWriteTextLayout, x: f32, y: f32, c: u32) {
        l.draw(self.c(), x, y, c);
    }

    /// Draws an expui icon scaled into a `size` square, picking (or deriving) the dark variant.
    pub fn icon(&self, ic: crate::icons::Icon, dark: bool, x: f32, y: f32, size: f32) {
        svg::draw(self.c(), ic, dark, x.round() as f64, y.round() as f64, size as f64);
    }

    /// [`Gfx::icon`] for pictures with hundreds of icons, at any zoom.
    pub fn icon_copy(&self, ic: crate::icons::Icon, dark: bool, x: f32, y: f32, size: f32, _zoom: f32) {
        self.icon(ic, dark, x, y, size);
    }

    pub fn catalog_svg(&self, svg: &str, x: f32, y: f32, size: f32) -> bool {
        let native = svg_size(svg.as_bytes());
        if !native.is_finite() || native <= 0. {
            return false;
        }
        self.clip(R::new(x, y, size, size));
        let ok = svg::draw_source(self.c(), svg, x.round() as f64, y.round() as f64, size as f64);
        self.unclip();
        ok
    }

    pub fn paragraph(&self, s: &str, r: R, font: Font, color: u32) -> f32 {
        let l = IDWriteTextLayout::new(&wide(s), self.format(font), r.w.max(1.), 100000.);
        unsafe {
            let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = l.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 20., 15.);
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            self.draw_layout(&l, r.x, r.y, color);
            m.height
        }
    }

    /// A BGRA bitmap (`w`×`h` pixels) stretched into `r`.
    pub fn plot(&self, r: R, w: u32, h: u32, bytes: &[u8]) {
        let ctx = self.c();
        if ctx.is_null() || !(1..=900).contains(&w) || !(1..=700).contains(&h) || bytes.len() != (w * h * 4) as usize {
            return;
        }
        unsafe {
            let data = CFDataCreate(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize);
            let provider = CGDataProviderCreateWithCFData(data);
            let cs = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
            // kCGImageAlphaNoneSkipFirst | kCGBitmapByteOrder32Little: BGRX.
            let img = CGImageCreate(w as usize, h as usize, 8, 32, (w * 4) as usize, cs, 6 | (2 << 12), provider, std::ptr::null(), true, 0);
            CGColorSpaceRelease(cs);
            CFRelease(provider);
            CFRelease(data);
            if img.is_null() {
                return;
            }
            CGContextSaveGState(ctx);
            CGContextTranslateCTM(ctx, r.x as f64, (r.y + r.h) as f64);
            CGContextScaleCTM(ctx, 1.0, -1.0);
            CGContextDrawImage(ctx, CGRect::new(0.0, 0.0, r.w as f64, r.h as f64), img);
            CGContextRestoreGState(ctx);
            CGImageRelease(img);
        }
    }
}

/// An encoded image decoded for a viewer; made on any thread, drawn by [`Gfx::draw_picture`].
pub struct Picture {
    image: Cf,
    pub size: (u32, u32),
}

// CGImage is immutable and its reference count is atomic.
unsafe impl Send for Picture {}

impl Picture {
    /// The first image (the largest one of an icon), turned as its EXIF tag asks and scaled to
    /// `max` on its longest side. ImageIO decodes straight to that size, so a huge photo never
    /// takes its full size in memory.
    pub fn decode(bytes: &[u8], max: u32) -> Option<Self> {
        unsafe {
            let data = Cf::new(CFDataCreate(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize))?;
            let src = Cf::new(CGImageSourceCreateWithData(data.get(), std::ptr::null()))?;
            let dims = |i: usize| -> Option<(u32, u32)> {
                let props = Cf::new(CGImageSourceCopyPropertiesAtIndex(src.get(), i, std::ptr::null()))?;
                let number = |key: CFTypeRef| {
                    let (mut v, n) = (0i32, CFDictionaryGetValue(props.get(), key));
                    // 3 is kCFNumberSInt32Type.
                    (!n.is_null() && CFNumberGetValue(n, 3, &mut v as *mut i32 as *mut _)).then_some(v as u32)
                };
                let (w, h) = (number(kCGImagePropertyPixelWidth)?, number(kCGImagePropertyPixelHeight)?);
                // Orientations 5 to 8 lie on their side.
                let turned = number(kCGImagePropertyOrientation).is_some_and(|o| (5..=8).contains(&o));
                (w > 0 && h > 0).then_some(if turned { (h, w) } else { (w, h) })
            };
            let best = if bytes.starts_with(&[0, 0, 1, 0]) {
                (0..CGImageSourceGetCount(src.get())).max_by_key(|&i| (dims(i).map(|s| s.0), std::cmp::Reverse(i))).unwrap_or(0)
            } else {
                0
            };
            let size = dims(best)?;
            let limit = max.min(size.0.max(size.1)).max(1) as i32;
            let limit = Cf::new(CFNumberCreate(std::ptr::null(), 3, &limit as *const i32 as *const _))?;
            let keys = [kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceThumbnailMaxPixelSize];
            let values = [kCFBooleanTrue, kCFBooleanTrue, limit.get()];
            let options = Cf::new(CFDictionaryCreate(std::ptr::null(), keys.as_ptr(), values.as_ptr(), 3, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks))?;
            let image = Cf::new(CGImageSourceCreateThumbnailAtIndex(src.get(), best, options.get()))?;
            Some(Self { image, size })
        }
    }
}

impl Gfx {
    /// Draws `p` stretched into `dst`.
    pub fn draw_picture(&self, p: &Picture, dst: R) {
        let ctx = self.c();
        if ctx.is_null() {
            return;
        }
        unsafe {
            CGContextSaveGState(ctx);
            CGContextSetInterpolationQuality(ctx, if dst.w >= 3.0 * p.size.0 as f32 { 1 } else { 3 });
            CGContextTranslateCTM(ctx, dst.x as f64, (dst.y + dst.h) as f64);
            CGContextScaleCTM(ctx, 1.0, -1.0);
            CGContextDrawImage(ctx, CGRect::new(0.0, 0.0, dst.w as f64, dst.h as f64), p.image.get());
            CGContextRestoreGState(ctx);
        }
    }

    /// Draws an SVG document stretched into `dst`; false when it is not valid.
    pub fn svg(&self, src: &str, _size: (f32, f32), dst: R) -> bool {
        let ctx = self.c();
        if ctx.is_null() || dst.w <= 0.0 || dst.h <= 0.0 {
            return false;
        }
        // AppKit renders text, gradients and masks that the icon painter leaves out. Drawn once
        // per size; a very large zoom is stretched from this many pixels.
        const MAX_SIDE: f32 = 2048.0;
        let k = (2.0 * self.scale() as f32).min(MAX_SIDE / dst.w.max(dst.h));
        let px = ((dst.w * k).round().max(1.0) as u32, (dst.h * k).round().max(1.0) as u32);
        let key = (blake3::hash(src.as_bytes()), px);
        let mut cache = self.drawings.borrow_mut();
        if !cache.contains_key(&key) {
            if cache.len() >= 16 {
                cache.clear();
            }
            cache.insert(key, windows::mac::svg_image(src, px.0, px.1));
        }
        let Some(image) = cache[&key].as_ref() else { return false };
        unsafe {
            CGContextSaveGState(ctx);
            CGContextTranslateCTM(ctx, dst.x as f64, (dst.y + dst.h) as f64);
            CGContextScaleCTM(ctx, 1.0, -1.0);
            CGContextDrawImage(ctx, CGRect::new(0.0, 0.0, dst.w as f64, dst.h as f64), image.get());
            CGContextRestoreGState(ctx);
        }
        true
    }

    /// The pixel size of picture `key`, decoding `bytes()` (PNG, JPEG, GIF, WebP, TIFF…) the first
    /// time. `None` when ImageIO can't read them.
    pub fn picture_size(&self, key: u64, bytes: &dyn Fn() -> Option<Vec<u8>>) -> Option<(u32, u32)> {
        let mut cache = self.pictures.borrow_mut();
        if !cache.contains_key(&key) {
            if cache.len() >= MAX_PICTURES {
                cache.clear();
            }
            cache.insert(key, bytes().and_then(|b| decode_picture(&b)));
        }
        cache.get(&key).and_then(|d| d.as_ref()).map(|d| d.1)
    }

    /// Draws picture `key` into `r`, covering it (cropped) or fitting inside it (`cover` false).
    pub fn picture(&self, key: u64, bytes: &dyn Fn() -> Option<Vec<u8>>, r: R, cover: bool) -> Option<(u32, u32)> {
        let (w, h) = self.picture_size(key, bytes)?;
        let ctx = self.c();
        if ctx.is_null() {
            return Some((w, h));
        }
        let cache = self.pictures.borrow();
        let img = cache.get(&key)?.as_ref()?.0.get();
        let scale = if cover { (r.w / w as f32).max(r.h / h as f32) } else { (r.w / w as f32).min(r.h / h as f32) };
        let (dw, dh) = (w as f32 * scale, h as f32 * scale);
        let dst = R::new(r.x + (r.w - dw) / 2.0, r.y + (r.h - dh) / 2.0, dw, dh);
        unsafe {
            CGContextSaveGState(ctx);
            CGContextClipToRect(ctx, CGRect::new(r.x as f64, r.y as f64, r.w as f64, r.h as f64));
            CGContextSetInterpolationQuality(ctx, 3);
            CGContextTranslateCTM(ctx, dst.x as f64, (dst.y + dst.h) as f64);
            CGContextScaleCTM(ctx, 1.0, -1.0);
            CGContextDrawImage(ctx, CGRect::new(0.0, 0.0, dst.w as f64, dst.h as f64), img);
            CGContextRestoreGState(ctx);
        }
        Some((w, h))
    }
}

/// The first image of an encoded picture, through ImageIO.
fn decode_picture(bytes: &[u8]) -> Option<(Cf, (u32, u32))> {
    unsafe {
        let data = Cf::new(CFDataCreate(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize))?;
        let src = Cf::new(CGImageSourceCreateWithData(data.get(), std::ptr::null()))?;
        let img = Cf::new(CGImageSourceCreateImageAtIndex(src.get(), 0, std::ptr::null()))?;
        let size = (CGImageGetWidth(img.get()) as u32, CGImageGetHeight(img.get()) as u32);
        (size.0 > 0 && size.1 > 0).then_some((img, size))
    }
}

/// The `width` attribute of an icon's root element (16 or 20 for IntelliJ icons).
fn svg_size(svg: &[u8]) -> f32 {
    let head = std::str::from_utf8(&svg[..svg.len().min(400)]).unwrap_or("");
    head.split("width=\"").nth(1).and_then(|r| r.split('"').next()).and_then(|v| v.trim_end_matches("px").parse().ok()).unwrap_or(16.0)
}

/// Encodes the bitmap behind `ctx` as a PNG at `path`.
unsafe fn write_png(ctx: CGContextRef, path: &std::path::Path) -> bool {
    unsafe {
        let img = CGBitmapContextCreateImage(ctx);
        if img.is_null() {
            return false;
        }
        let bytes = path.to_string_lossy().into_owned();
        let url = CFURLCreateFromFileSystemRepresentation(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize, false);
        let kind = cfstr("public.png");
        let dest = CGImageDestinationCreateWithURL(url, kind, 1, std::ptr::null());
        let ok = !dest.is_null() && {
            CGImageDestinationAddImage(dest, img, std::ptr::null());
            CGImageDestinationFinalize(dest)
        };
        if !dest.is_null() {
            CFRelease(dest);
        }
        CFRelease(kind);
        if !url.is_null() {
            CFRelease(url);
        }
        CGImageRelease(img);
        ok
    }
}
