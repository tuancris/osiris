//! `Win32::Graphics::DirectWrite` on CoreText: text formats, multi-run layouts with wrapping,
//! uniform line spacing, trimming, hit testing and drawing into a CGContext.
//!
//! Positions are UTF-16 offsets, as in DirectWrite; CoreText indexes CFStrings the same way.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::core::{BOOL, Error, Param, Result, WideArg, E_INVALIDARG};
use crate::mac::ffi::*;

macro_rules! enum_type {
    ($name:ident { $($c:ident = $v:expr),* $(,)? }) => {
        #[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
        #[repr(transparent)]
        pub struct $name(pub i32);
        $( pub const $c: $name = $name($v); )*
    };
}

enum_type!(DWRITE_FONT_WEIGHT {
    DWRITE_FONT_WEIGHT_THIN = 100, DWRITE_FONT_WEIGHT_LIGHT = 300, DWRITE_FONT_WEIGHT_NORMAL = 400, DWRITE_FONT_WEIGHT_REGULAR = 400,
    DWRITE_FONT_WEIGHT_MEDIUM = 500, DWRITE_FONT_WEIGHT_SEMI_BOLD = 600, DWRITE_FONT_WEIGHT_DEMI_BOLD = 600, DWRITE_FONT_WEIGHT_BOLD = 700,
    DWRITE_FONT_WEIGHT_EXTRA_BOLD = 800, DWRITE_FONT_WEIGHT_BLACK = 900,
});
enum_type!(DWRITE_FONT_STYLE { DWRITE_FONT_STYLE_NORMAL = 0, DWRITE_FONT_STYLE_OBLIQUE = 1, DWRITE_FONT_STYLE_ITALIC = 2 });
enum_type!(DWRITE_FONT_STRETCH { DWRITE_FONT_STRETCH_NORMAL = 5, DWRITE_FONT_STRETCH_CONDENSED = 3 });
enum_type!(DWRITE_TEXT_ALIGNMENT { DWRITE_TEXT_ALIGNMENT_LEADING = 0, DWRITE_TEXT_ALIGNMENT_TRAILING = 1, DWRITE_TEXT_ALIGNMENT_CENTER = 2, DWRITE_TEXT_ALIGNMENT_JUSTIFIED = 3 });
enum_type!(DWRITE_PARAGRAPH_ALIGNMENT { DWRITE_PARAGRAPH_ALIGNMENT_NEAR = 0, DWRITE_PARAGRAPH_ALIGNMENT_FAR = 1, DWRITE_PARAGRAPH_ALIGNMENT_CENTER = 2 });
enum_type!(DWRITE_WORD_WRAPPING {
    DWRITE_WORD_WRAPPING_WRAP = 0, DWRITE_WORD_WRAPPING_NO_WRAP = 1, DWRITE_WORD_WRAPPING_EMERGENCY_BREAK = 2,
    DWRITE_WORD_WRAPPING_WHOLE_WORD = 3, DWRITE_WORD_WRAPPING_CHARACTER = 4,
});
enum_type!(DWRITE_LINE_SPACING_METHOD { DWRITE_LINE_SPACING_METHOD_DEFAULT = 0, DWRITE_LINE_SPACING_METHOD_UNIFORM = 1, DWRITE_LINE_SPACING_METHOD_PROPORTIONAL = 2 });
enum_type!(DWRITE_TRIMMING_GRANULARITY { DWRITE_TRIMMING_GRANULARITY_NONE = 0, DWRITE_TRIMMING_GRANULARITY_CHARACTER = 1, DWRITE_TRIMMING_GRANULARITY_WORD = 2 });
enum_type!(DWRITE_FACTORY_TYPE { DWRITE_FACTORY_TYPE_SHARED = 0, DWRITE_FACTORY_TYPE_ISOLATED = 1 });
enum_type!(DWRITE_MEASURING_MODE { DWRITE_MEASURING_MODE_NATURAL = 0, DWRITE_MEASURING_MODE_GDI_CLASSIC = 1 });

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
#[repr(C)]
pub struct DWRITE_TEXT_RANGE {
    pub startPosition: u32,
    pub length: u32,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
#[repr(C)]
pub struct DWRITE_TRIMMING {
    pub granularity: DWRITE_TRIMMING_GRANULARITY,
    pub delimiter: u32,
    pub delimiterCount: u32,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
#[repr(C)]
pub struct DWRITE_TEXT_METRICS {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub widthIncludingTrailingWhitespace: f32,
    pub height: f32,
    pub layoutWidth: f32,
    pub layoutHeight: f32,
    pub maxBidiReorderingDepth: u32,
    pub lineCount: u32,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
#[repr(C)]
pub struct DWRITE_HIT_TEST_METRICS {
    pub textPosition: u32,
    pub length: u32,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub bidiLevel: u32,
    pub isText: BOOL,
    pub isTrimmed: BOOL,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
#[repr(C)]
pub struct DWRITE_LINE_METRICS {
    pub length: u32,
    pub trailingWhitespaceLength: u32,
    pub newlineLength: u32,
    pub height: f32,
    pub baseline: f32,
    pub isTrimmed: BOOL,
}

// ------------------------------------------------------------------------------------ fonts

struct Bundled {
    family: String,
    bold: bool,
    italic: bool,
    descriptor: Cf,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct FontKey {
    family: String,
    size: u32,
    bold: bool,
    italic: bool,
}

thread_local! {
    static BUNDLED: RefCell<Vec<Bundled>> = const { RefCell::new(Vec::new()) };
    static FONTS: RefCell<HashMap<FontKey, Cf>> = RefCell::new(HashMap::new());
    static FAMILIES: RefCell<Option<HashSet<String>>> = const { RefCell::new(None) };
}

unsafe extern "C" {
    fn CTFontCopyPostScriptName(f: CFTypeRef) -> CFTypeRef;
}

pub(crate) fn add_fonts(fonts: &[&'static [u8]]) {
    for bytes in fonts {
        unsafe {
            let Some(data) = Cf::new(CFDataCreateWithBytesNoCopy(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize, kCFAllocatorNull)) else { continue };
            let Some(desc) = Cf::new(CTFontManagerCreateFontDescriptorFromData(data.get())) else { continue };
            let Some(font) = Cf::new(CTFontCreateWithFontDescriptor(desc.get(), 12.0, std::ptr::null())) else { continue };
            let family = Cf::new(CTFontCopyFamilyName(font.get())).map(|s| cfstring_to_string(s.get())).unwrap_or_default();
            let ps = Cf::new(CTFontCopyPostScriptName(font.get())).map(|s| cfstring_to_string(s.get())).unwrap_or_default();
            let bold = ps.contains("Bold");
            let italic = ps.contains("Italic");
            BUNDLED.with(|b| {
                let mut b = b.borrow_mut();
                if !b.iter().any(|f| f.family.eq_ignore_ascii_case(&family) && f.bold == bold && f.italic == italic) {
                    b.push(Bundled { family: family.to_lowercase(), bold, italic, descriptor: desc });
                }
            });
        }
    }
    FONTS.with(|f| f.borrow_mut().clear());
}

/// Windows family names that have a bundled or system equivalent here.
fn alias(family: &str) -> String {
    let f = family.trim().to_lowercase();
    match f.as_str() {
        "" | "segoe ui" | "segoe ui variable" | "segoe ui variable text" | "segoe ui variable display" | "inter variable" | "system-ui" | "tahoma" | "arial" => "inter".into(),
        "consolas" | "cascadia mono" | "cascadia code" | "courier new" | "lucida console" => "jetbrains mono".into(),
        _ => f,
    }
}

fn available_families() -> HashSet<String> {
    FAMILIES.with(|fams| {
        fams.borrow_mut()
            .get_or_insert_with(|| {
                let mut set = HashSet::new();
                unsafe {
                    if let Some(arr) = Cf::new(CTFontManagerCopyAvailableFontFamilyNames()) {
                        for i in 0..CFArrayGetCount(arr.get()) {
                            set.insert(cfstring_to_string(CFArrayGetValueAtIndex(arr.get(), i)).to_lowercase());
                        }
                    }
                }
                set
            })
            .clone()
    })
}

/// Whether `name` resolves to a bundled or installed family.
pub fn family_exists(name: &str) -> bool {
    let f = alias(name);
    BUNDLED.with(|b| b.borrow().iter().any(|x| x.family == f)) || available_families().contains(&f)
}

/// JetBrains Mono's `->` and `==` ligatures come from contextual alternates; JetBrains IDEs and
/// the Windows editor leave them off.
fn without_ligatures(font: CFTypeRef, size: f64) -> Option<Cf> {
    unsafe {
        let mut settings = Vec::new();
        for (kind, selector) in [(36i32, 1i32), (1, 3)] {
            let k = Cf::new(CFNumberCreate(std::ptr::null(), 3, &kind as *const i32 as *const _))?;
            let s = Cf::new(CFNumberCreate(std::ptr::null(), 3, &selector as *const i32 as *const _))?;
            let keys = [kCTFontFeatureTypeIdentifierKey, kCTFontFeatureSelectorIdentifierKey];
            let vals = [k.get(), s.get()];
            settings.push(Cf::new(CFDictionaryCreate(std::ptr::null(), keys.as_ptr(), vals.as_ptr(), 2, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks))?);
        }
        let refs: Vec<CFTypeRef> = settings.iter().map(Cf::get).collect();
        let arr = Cf::new(CFArrayCreate(std::ptr::null(), refs.as_ptr(), refs.len() as isize, &kCFTypeArrayCallBacks))?;
        let keys = [kCTFontFeatureSettingsAttribute];
        let vals = [arr.get()];
        let attrs = Cf::new(CFDictionaryCreate(std::ptr::null(), keys.as_ptr(), vals.as_ptr(), 1, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks))?;
        let desc = Cf::new(CTFontDescriptorCreateWithAttributes(attrs.get()))?;
        Cf::new(CTFontCreateCopyWithAttributes(font, size, std::ptr::null(), desc.get()))
    }
}

/// A CTFont for the family, size and style; cached for the thread, borrowed by callers.
pub fn font(family: &str, size: f32, weight: i32, italic: bool) -> CFTypeRef {
    let key = FontKey { family: alias(family), size: (size.max(1.0) * 16.0).round() as u32, bold: weight >= 600, italic };
    if let Some(f) = FONTS.with(|f| f.borrow().get(&key).map(Cf::get)) {
        return f;
    }
    let size = key.size as f64 / 16.0;
    let made = unsafe {
        let bundled = BUNDLED.with(|b| {
            let b = b.borrow();
            let same = |x: &&Bundled| x.family == key.family;
            b.iter()
                .filter(same)
                .find(|x| x.bold == key.bold && x.italic == key.italic)
                .or_else(|| b.iter().filter(same).find(|x| x.bold == key.bold && !x.italic))
                .or_else(|| b.iter().filter(same).find(|x| !x.bold && !x.italic))
                .map(|x| x.descriptor.clone())
        });
        let font = match bundled {
            Some(desc) => Cf::new(CTFontCreateWithFontDescriptor(desc.get(), size, std::ptr::null())),
            None => {
                let name = Cf::new(cfstr(family.trim()));
                let base = name.and_then(|n| Cf::new(CTFontCreateWithName(n.get(), size, std::ptr::null())));
                match base {
                    Some(base) if key.bold || key.italic => {
                        let traits = (key.bold as u32) << 1 | key.italic as u32;
                        Cf::new(CTFontCreateCopyWithSymbolicTraits(base.get(), 0.0, std::ptr::null(), traits, traits)).or(Some(base))
                    }
                    other => other,
                }
            }
        };
        let font = font.or_else(|| Cf::new(CTFontCreateWithName(cfstr("Helvetica"), size, std::ptr::null())));
        match font {
            Some(f) if key.family.contains("mono") => without_ligatures(f.get(), size).or(Some(f)),
            other => other,
        }
    };
    let Some(made) = made else { return std::ptr::null() };
    let p = made.get();
    FONTS.with(|f| f.borrow_mut().insert(key, made));
    p
}

fn font_metrics(f: CFTypeRef) -> (f32, f32, f32) {
    if f.is_null() {
        return (10.0, 3.0, 0.0);
    }
    unsafe { (CTFontGetAscent(f) as f32, CTFontGetDescent(f) as f32, CTFontGetLeading(f) as f32) }
}

// ------------------------------------------------------------------------------------ factory

#[derive(Clone)]
pub struct IDWriteFactory;

#[derive(Clone)]
pub struct IDWriteFontCollection;

#[derive(Clone)]
pub struct IDWriteInlineObject;

pub type IDWriteFactory5 = IDWriteFactory;

impl crate::core::Interface for IDWriteFactory {}
impl crate::core::Interface for IDWriteTextFormat {}
impl crate::core::Interface for IDWriteTextLayout {}

pub unsafe fn DWriteCreateFactory(_: DWRITE_FACTORY_TYPE) -> Result<IDWriteFactory> {
    Ok(IDWriteFactory)
}

pub trait CollectionArg {
    fn _c(&self) {}
}
impl CollectionArg for Option<&IDWriteFontCollection> {}
impl CollectionArg for Option<IDWriteFontCollection> {}
impl CollectionArg for &IDWriteFontCollection {}

impl IDWriteFactory {
    pub unsafe fn CreateTextFormat(
        &self,
        family: impl Param<WideArg>,
        _collection: impl CollectionArg,
        weight: DWRITE_FONT_WEIGHT,
        style: DWRITE_FONT_STYLE,
        _stretch: DWRITE_FONT_STRETCH,
        size: f32,
        _locale: impl Param<WideArg>,
    ) -> Result<IDWriteTextFormat> {
        Ok(IDWriteTextFormat::new(&family.param().string(), size, weight.0, style.0 != 0))
    }

    pub unsafe fn CreateTextLayout(&self, text: &[u16], format: &IDWriteTextFormat, max_w: f32, max_h: f32) -> Result<IDWriteTextLayout> {
        Ok(IDWriteTextLayout::new(text, format, max_w, max_h))
    }

    pub unsafe fn CreateEllipsisTrimmingSign(&self, _: &IDWriteTextFormat) -> Result<IDWriteInlineObject> {
        Ok(IDWriteInlineObject)
    }

    pub unsafe fn GetSystemFontCollection(&self, c: *mut Option<IDWriteFontCollection>, _: bool) -> Result<()> {
        if let Some(c) = unsafe { c.as_mut() } {
            *c = Some(IDWriteFontCollection);
        }
        Ok(())
    }
}

impl IDWriteFontCollection {
    pub unsafe fn FindFamilyName(&self, name: impl Param<WideArg>, index: *mut u32, exists: *mut BOOL) -> Result<()> {
        let ok = family_exists(&name.param().string());
        unsafe {
            if !index.is_null() {
                *index = 0;
            }
            if !exists.is_null() {
                *exists = ok.into();
            }
        }
        Ok(())
    }
}

// ------------------------------------------------------------------------------------ formats

#[derive(Clone, Debug, PartialEq)]
struct Fmt {
    family: String,
    size: f32,
    weight: i32,
    italic: bool,
    wrap: bool,
    para: i32,
    align: i32,
    spacing: Option<(f32, f32)>,
    trim: bool,
    tab: f32,
}

#[derive(Clone)]
pub struct IDWriteTextFormat(Rc<RefCell<Fmt>>);

impl IDWriteTextFormat {
    pub fn new(family: &str, size: f32, weight: i32, italic: bool) -> Self {
        Self(Rc::new(RefCell::new(Fmt {
            family: family.to_owned(),
            size,
            weight,
            italic,
            wrap: true,
            para: 0,
            align: 0,
            spacing: None,
            trim: false,
            tab: 0.0,
        })))
    }
    pub unsafe fn SetWordWrapping(&self, w: DWRITE_WORD_WRAPPING) -> Result<()> {
        self.0.borrow_mut().wrap = w != DWRITE_WORD_WRAPPING_NO_WRAP;
        Ok(())
    }
    pub unsafe fn SetParagraphAlignment(&self, a: DWRITE_PARAGRAPH_ALIGNMENT) -> Result<()> {
        self.0.borrow_mut().para = a.0;
        Ok(())
    }
    pub unsafe fn SetTextAlignment(&self, a: DWRITE_TEXT_ALIGNMENT) -> Result<()> {
        self.0.borrow_mut().align = a.0;
        Ok(())
    }
    pub unsafe fn SetLineSpacing(&self, m: DWRITE_LINE_SPACING_METHOD, h: f32, baseline: f32) -> Result<()> {
        self.0.borrow_mut().spacing = (m == DWRITE_LINE_SPACING_METHOD_UNIFORM).then_some((h, baseline));
        Ok(())
    }
    pub unsafe fn SetTrimming<T>(&self, t: *const DWRITE_TRIMMING, _sign: T) -> Result<()> {
        self.0.borrow_mut().trim = unsafe { t.as_ref() }.is_some_and(|t| t.granularity != DWRITE_TRIMMING_GRANULARITY_NONE);
        Ok(())
    }
    pub unsafe fn SetIncrementalTabStop(&self, w: f32) -> Result<()> {
        self.0.borrow_mut().tab = w;
        Ok(())
    }
    pub unsafe fn GetFontSize(&self) -> f32 {
        self.0.borrow().size
    }
    pub unsafe fn GetFontWeight(&self) -> DWRITE_FONT_WEIGHT {
        DWRITE_FONT_WEIGHT(self.0.borrow().weight)
    }
    pub unsafe fn GetFontFamilyNameLength(&self) -> u32 {
        self.0.borrow().family.encode_utf16().count() as u32
    }
    pub unsafe fn GetFontFamilyName(&self, buf: &mut [u16]) -> Result<()> {
        let w: Vec<u16> = self.0.borrow().family.encode_utf16().collect();
        if buf.len() < w.len() {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        buf[..w.len()].copy_from_slice(&w);
        if let Some(z) = buf.get_mut(w.len()) {
            *z = 0;
        }
        Ok(())
    }

    /// The family name (shim helper).
    pub fn family(&self) -> String {
        self.0.borrow().family.clone()
    }

    fn base_font(&self) -> CFTypeRef {
        let f = self.0.borrow();
        font(&f.family, f.size, f.weight, f.italic)
    }

    /// One line of `s` in this format into `(x, y, w, h)`: aligned, vertically placed and
    /// trimmed as DirectWrite would for a no-wrap format. Lines are cached per font and text.
    pub fn draw_text(&self, ctx: CGContextRef, s: &str, x: f32, y: f32, w: f32, h: f32, color: u32) {
        if s.is_empty() || ctx.is_null() {
            return;
        }
        if s.contains(['\n', '\r']) {
            let w16: Vec<u16> = s.encode_utf16().collect();
            let l = IDWriteTextLayout::new(&w16, self, w, h);
            l.draw(ctx, x, y, color);
            return;
        }
        let f = self.0.borrow().clone();
        let Some(line) = cached_line(&f, s) else { return };
        let (mut ct, mut width) = (line.ct.clone(), line.width_ws);
        if f.trim && line.width > w + 0.5 && w > 0.0 {
            if let Some(t) = truncate(&f, &ct, w) {
                ct = t;
                width = w;
            }
        }
        let lx = match f.align {
            2 => (w - width) / 2.0,
            1 => w - width,
            _ => 0.0,
        };
        let (lh, base) = match f.spacing {
            Some((lh, b)) => (lh, b),
            None => (line.asc + line.desc + line.lead, line.asc + line.lead / 2.0),
        };
        let top = match f.para {
            2 => (h - lh) / 2.0,
            1 => h - lh,
            _ => 0.0,
        };
        unsafe {
            fill_color(ctx, color);
            CGContextSetTextMatrix(ctx, CGAffineTransform { a: 1.0, b: 0.0, c: 0.0, d: -1.0, tx: 0.0, ty: 0.0 });
            CGContextSetTextPosition(ctx, (x + lx) as f64, (y + top + base) as f64);
            CTLineDraw(ct.get(), ctx);
        }
    }

    /// Advance width of one line of `s`, trailing spaces included.
    pub fn measure(&self, s: &str) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        if s.contains(['\n', '\r']) {
            let w16: Vec<u16> = s.encode_utf16().collect();
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = unsafe { IDWriteTextLayout::new(&w16, self, 100_000.0, 100.0).GetMetrics(&mut m) };
            return m.widthIncludingTrailingWhitespace;
        }
        let f = self.0.borrow().clone();
        cached_line(&f, s).map(|l| l.width_ws).unwrap_or(0.0)
    }

    /// Ascent + descent + leading of the format's font.
    pub fn line_height(&self) -> f32 {
        let (a, d, l) = font_metrics(self.base_font());
        a + d + l
    }
}

#[derive(Clone)]
struct CachedLine {
    ct: Cf,
    width: f32,
    width_ws: f32,
    asc: f32,
    desc: f32,
    lead: f32,
}

thread_local! {
    static LINES: RefCell<[HashMap<(String, u32, i32, bool, u32), HashMap<String, CachedLine>>; 2]> =
        RefCell::new(Default::default());
    static LINE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn cached_line(f: &Fmt, s: &str) -> Option<CachedLine> {
    let key = (f.family.clone(), (f.size * 16.0) as u32, f.weight, f.italic, f.tab.to_bits());
    if let Some(l) = LINES.with(|c| c.borrow().iter().find_map(|gen_cache| gen_cache.get(&key)?.get(s).cloned())) {
        return Some(l);
    }
    let w16: Vec<u16> = s.encode_utf16().collect();
    let astr = attributed(&w16, f, &[]);
    let ct = Cf::new(unsafe { CTLineCreateWithAttributedString(astr.get()) })?;
    let (mut a, mut d, mut l) = (0.0, 0.0, 0.0);
    let width = unsafe { CTLineGetTypographicBounds(ct.get(), &mut a, &mut d, &mut l) } as f32;
    let ws = unsafe { CTLineGetTrailingWhitespaceWidth(ct.get()) } as f32;
    let line = CachedLine { ct, width: width - ws, width_ws: width, asc: a as f32, desc: d as f32, lead: l as f32 };
    LINES.with(|c| {
        let mut c = c.borrow_mut();
        // Rotate bounded generations so scrolling retains recently shaped labels.
        if s.len() > 512 { return; }
        if LINE_COUNT.get() >= 512 {
            c.swap(0, 1);
            c[0].clear();
            LINE_COUNT.set(0);
        }
        c[0].entry(key).or_default().insert(s.to_owned(), line.clone());
        LINE_COUNT.set(LINE_COUNT.get() + 1);
    });
    Some(line)
}

/// `line` cut to `w` with a trailing ellipsis in the line's first font.
fn truncate(f: &Fmt, line: &Cf, w: f32) -> Option<Cf> {
    let dots: Vec<u16> = "…".encode_utf16().collect();
    let token_str = attributed(&dots, f, &[]);
    let token = Cf::new(unsafe { CTLineCreateWithAttributedString(token_str.get()) })?;
    Cf::new(unsafe { CTLineCreateTruncatedLine(line.get(), w as f64, 1, token.get()) })
}

// ------------------------------------------------------------------------------------ layouts

#[derive(Clone, Debug, PartialEq)]
enum Attr {
    Weight(i32),
    Italic(bool),
    Size(f32),
    Family(String),
    Underline(bool),
    Color(u32),
}

/// An attributed string for `text` in `f` with `ranges` applied in order (later wins).
fn attributed(text: &[u16], f: &Fmt, ranges: &[(u32, u32, Attr)]) -> Cf {
    unsafe {
        let astr = Cf(CFAttributedStringCreateMutable(std::ptr::null(), 0));
        let s = Cf(CFStringCreateWithCharacters(std::ptr::null(), text.as_ptr(), text.len() as isize));
        CFAttributedStringBeginEditing(astr.get());
        CFAttributedStringReplaceString(astr.get(), CFRange::default(), s.get());
        let n = text.len();
        if n > 0 {
            // Source lines normally have one font and sorted, disjoint colour ranges.
            // Apply them in one pass without sorting or rescanning every token per span.
            if ranges.iter().all(|(_, _, attr)| matches!(attr, Attr::Color(_)))
                && ranges.windows(2).all(|r| r[0].0.saturating_add(r[0].1) <= r[1].0)
            {
                let ft = font(&f.family, f.size, f.weight, f.italic);
                if !ft.is_null() {
                    CFAttributedStringSetAttribute(astr.get(), CFRange::new(0, n), kCTFontAttributeName, ft);
                }
                let mut pos = 0;
                for &(start, len, ref attr) in ranges {
                    let Attr::Color(c) = attr else { continue };
                    let a = (start as usize).min(n);
                    let b = (start.saturating_add(len) as usize).min(n);
                    if b <= a { continue; }
                    if a > pos {
                        CFAttributedStringSetAttribute(astr.get(), CFRange::new(pos, a - pos), kCTForegroundColorFromContextAttributeName, kCFBooleanTrue);
                    }
                    let col = Cf(cgcolor(*c));
                    CFAttributedStringSetAttribute(astr.get(), CFRange::new(a, b - a), kCTForegroundColorAttributeName, col.get());
                    pos = b;
                }
                if pos < n {
                    CFAttributedStringSetAttribute(astr.get(), CFRange::new(pos, n - pos), kCTForegroundColorFromContextAttributeName, kCFBooleanTrue);
                }
            } else {
                let mut cuts: Vec<usize> = vec![0, n];
                for (a, len, _) in ranges {
                    cuts.push((*a as usize).min(n));
                    cuts.push((*a as usize).saturating_add(*len as usize).min(n));
                }
                cuts.sort_unstable();
                cuts.dedup();
                for pair in cuts.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    if a >= b {
                        continue;
                    }
                    let (mut family, mut size, mut weight, mut italic, mut color) = (f.family.as_str(), f.size, f.weight, f.italic, None);
                    for (s, len, attr) in ranges {
                        let (s, e) = (*s as usize, (*s as usize).saturating_add(*len as usize));
                        if s <= a && e >= b {
                            match attr {
                                Attr::Weight(w) => weight = *w,
                                Attr::Italic(i) => italic = *i,
                                Attr::Size(z) => size = *z,
                                Attr::Family(fam) => family = fam.as_str(),
                                Attr::Color(c) => color = Some(*c),
                                Attr::Underline(_) => {}
                            }
                        }
                    }
                    let r = CFRange::new(a, b - a);
                    let ft = font(family, size, weight, italic);
                    if !ft.is_null() {
                        CFAttributedStringSetAttribute(astr.get(), r, kCTFontAttributeName, ft);
                    }
                    match color {
                        Some(c) => {
                            let col = Cf(cgcolor(c));
                            CFAttributedStringSetAttribute(astr.get(), r, kCTForegroundColorAttributeName, col.get());
                        }
                        None => CFAttributedStringSetAttribute(astr.get(), r, kCTForegroundColorFromContextAttributeName, kCFBooleanTrue),
                    }
                }
            }
            if f.tab > 0.0 {
                let interval = f.tab as f64;
                let empty = Cf(CFArrayCreate(std::ptr::null(), std::ptr::null(), 0, &kCFTypeArrayCallBacks));
                let tabs = empty.get();
                let settings = [
                    CTParagraphStyleSetting { spec: 5, size: std::mem::size_of::<f64>(), value: &interval as *const f64 as *const _ },
                    CTParagraphStyleSetting { spec: 4, size: std::mem::size_of::<CFTypeRef>(), value: &tabs as *const CFTypeRef as *const _ },
                ];
                let style = Cf(CTParagraphStyleCreate(settings.as_ptr(), settings.len()));
                CFAttributedStringSetAttribute(astr.get(), CFRange::new(0, n), kCTParagraphStyleAttributeName, style.get());
            }
        }
        CFAttributedStringEndEditing(astr.get());
        astr
    }
}

struct Line {
    ct: Option<Cf>,
    start: usize,
    /// Units drawn on the line, without the line break.
    len: usize,
    top: f32,
    height: f32,
    baseline: f32,
    width: f32,
    width_ws: f32,
    x: f32,
    trimmed: bool,
    rooms: Vec<Room>,
}

/// Free room before the character at `at`. Core Text's kerning puts the caret in the middle of
/// it, so lines are laid out without the room and shifted when they are measured and drawn.
#[derive(Clone, Copy)]
struct Room {
    at: usize,
    w: f32,
    /// It belongs to the character before: position `at` is behind the room, not in front.
    trailing: bool,
}

struct Built {
    lines: Vec<Line>,
    top: f32,
    height: f32,
    width: f32,
    width_ws: f32,
    left: f32,
}

struct Lay {
    text: Vec<u16>,
    fmt: Fmt,
    max_w: f32,
    max_h: f32,
    ranges: Vec<(u32, u32, Attr)>,
    /// Free room in the text, in text order.
    rooms: Vec<Room>,
    built: Option<Rc<Built>>,
}

#[derive(Clone)]
pub struct IDWriteTextLayout(Rc<RefCell<Lay>>);

fn is_break(c: u16) -> bool {
    c == 0x0A || c == 0x0D || c == 0x2028 || c == 0x2029
}

impl IDWriteTextLayout {
    pub fn new(text: &[u16], format: &IDWriteTextFormat, max_w: f32, max_h: f32) -> Self {
        Self(Rc::new(RefCell::new(Lay { text: text.to_vec(), fmt: format.0.borrow().clone(), max_w, max_h, ranges: Vec::new(), rooms: Vec::new(), built: None })))
    }

    fn edit(&self, f: impl FnOnce(&mut Lay)) -> Result<()> {
        let mut l = self.0.borrow_mut();
        f(&mut l);
        l.built = None;
        Ok(())
    }

    fn range(&self, r: DWRITE_TEXT_RANGE, a: Attr) -> Result<()> {
        self.edit(|l| l.ranges.push((r.startPosition, r.length, a)))
    }

    pub unsafe fn SetWordWrapping(&self, w: DWRITE_WORD_WRAPPING) -> Result<()> {
        self.edit(|l| l.fmt.wrap = w != DWRITE_WORD_WRAPPING_NO_WRAP)
    }
    pub unsafe fn SetParagraphAlignment(&self, a: DWRITE_PARAGRAPH_ALIGNMENT) -> Result<()> {
        self.edit(|l| l.fmt.para = a.0)
    }
    pub unsafe fn SetTextAlignment(&self, a: DWRITE_TEXT_ALIGNMENT) -> Result<()> {
        self.edit(|l| l.fmt.align = a.0)
    }
    pub unsafe fn SetLineSpacing(&self, m: DWRITE_LINE_SPACING_METHOD, h: f32, baseline: f32) -> Result<()> {
        self.edit(|l| l.fmt.spacing = (m == DWRITE_LINE_SPACING_METHOD_UNIFORM).then_some((h, baseline)))
    }
    pub unsafe fn SetTrimming<T>(&self, t: *const DWRITE_TRIMMING, _sign: T) -> Result<()> {
        let on = unsafe { t.as_ref() }.is_some_and(|t| t.granularity != DWRITE_TRIMMING_GRANULARITY_NONE);
        self.edit(|l| l.fmt.trim = on)
    }
    pub unsafe fn SetMaxWidth(&self, w: f32) -> Result<()> {
        self.edit(|l| l.max_w = w)
    }
    pub unsafe fn SetMaxHeight(&self, h: f32) -> Result<()> {
        self.edit(|l| l.max_h = h)
    }
    pub unsafe fn SetIncrementalTabStop(&self, w: f32) -> Result<()> {
        self.edit(|l| l.fmt.tab = w)
    }
    pub unsafe fn SetFontSize(&self, size: f32, r: DWRITE_TEXT_RANGE) -> Result<()> {
        self.range(r, Attr::Size(size))
    }
    pub unsafe fn SetFontWeight(&self, w: DWRITE_FONT_WEIGHT, r: DWRITE_TEXT_RANGE) -> Result<()> {
        self.range(r, Attr::Weight(w.0))
    }
    pub unsafe fn SetFontStyle(&self, s: DWRITE_FONT_STYLE, r: DWRITE_TEXT_RANGE) -> Result<()> {
        self.range(r, Attr::Italic(s.0 != 0))
    }
    pub unsafe fn SetFontFamilyName(&self, name: impl Param<WideArg>, r: DWRITE_TEXT_RANGE) -> Result<()> {
        self.range(r, Attr::Family(name.param().string()))
    }
    pub unsafe fn SetUnderline(&self, on: impl Into<BOOL>, r: DWRITE_TEXT_RANGE) -> Result<()> {
        self.range(r, Attr::Underline(on.into().as_bool()))
    }
    pub unsafe fn SetStrikethrough(&self, _: impl Into<BOOL>, _: DWRITE_TEXT_RANGE) -> Result<()> {
        Ok(())
    }
    /// `IDWriteTextLayout1::SetCharacterSpacing` for one character: room before and after it.
    pub fn set_spacing(&self, start: u32, len: u32, before: f32, after: f32) {
        let _ = self.edit(|l| {
            if before != 0.0 {
                l.rooms.push(Room { at: start as usize, w: before, trailing: false });
            }
            if after != 0.0 && len > 0 {
                l.rooms.push(Room { at: (start + len) as usize, w: after, trailing: true });
            }
            l.rooms.sort_by_key(|r| (r.at, !r.trailing));
        });
    }
    /// `SetDrawingEffect` with a solid colour (`0xRRGGBBAA`).
    pub fn set_color(&self, start: u32, len: u32, c: u32) {
        let _ = self.range(DWRITE_TEXT_RANGE { startPosition: start, length: len }, Attr::Color(c));
    }
    pub unsafe fn GetFontSize(&self, _pos: u32, size: *mut f32, _r: Option<*mut DWRITE_TEXT_RANGE>) -> Result<()> {
        unsafe {
            if !size.is_null() {
                *size = self.0.borrow().fmt.size;
            }
        }
        Ok(())
    }

    fn built(&self) -> Rc<Built> {
        if let Some(b) = self.0.borrow().built.clone() {
            return b;
        }
        let b = Rc::new(self.build());
        self.0.borrow_mut().built = Some(b.clone());
        b
    }

    fn build(&self) -> Built {
        let l = self.0.borrow();
        let text = &l.text;
        let f = &l.fmt;
        let n = text.len();
        let astr = attributed(text, f, &l.ranges);
        let ts = Cf::new(unsafe { CTTypesetterCreateWithAttributedString(astr.get()) });
        let base = font_metrics(font(&f.family, f.size, f.weight, f.italic));
        let wrap_w = if f.wrap && l.max_w > 0.0 && l.max_w < 50_000.0 { Some(l.max_w as f64) } else { None };
        let mut spans: Vec<(usize, usize)> = Vec::new();
        let mut i = 0;
        let mut start = 0;
        while i < n {
            if is_break(text[i]) {
                spans.push((start, i));
                if text[i] == 0x0D && i + 1 < n && text[i + 1] == 0x0A {
                    i += 1;
                }
                start = i + 1;
            }
            i += 1;
        }
        spans.push((start, n));
        let mut lines = Vec::new();
        for (ps, pe) in spans {
            if ps >= pe {
                lines.push(Line { ct: None, start: ps, len: 0, top: 0.0, height: 0.0, baseline: 0.0, width: 0.0, width_ws: 0.0, x: 0.0, trimmed: false, rooms: Vec::new() });
                continue;
            }
            let Some(ts) = ts.as_ref() else { break };
            let mut pos = ps;
            while pos < pe {
                let count = match wrap_w {
                    Some(w) => (unsafe { CTTypesetterSuggestLineBreak(ts.get(), pos as isize, w) }.max(1) as usize).min(pe - pos),
                    None => pe - pos,
                };
                let ct = Cf::new(unsafe { CTTypesetterCreateLine(ts.get(), CFRange::new(pos, count)) });
                lines.push(Line { ct, start: pos, len: count, top: 0.0, height: 0.0, baseline: 0.0, width: 0.0, width_ws: 0.0, x: 0.0, trimmed: false, rooms: Vec::new() });
                pos += count;
            }
        }
        let mut y = 0.0f32;
        let (mut width, mut width_ws, mut left) = (0.0f32, 0.0f32, f32::MAX);
        for line in &mut lines {
            // A trailing room goes with the line of the character before it.
            line.rooms = l.rooms.iter().copied().filter(|r| (line.start..line.start + line.len).contains(&(r.at - r.trailing as usize))).collect();
            let room: f32 = line.rooms.iter().map(|r| r.w).sum();
            let (mut asc, mut desc, mut lead) = base;
            if let Some(ct) = &line.ct {
                let (mut a, mut d, mut ld) = (0.0, 0.0, 0.0);
                let w = unsafe { CTLineGetTypographicBounds(ct.get(), &mut a, &mut d, &mut ld) } as f32;
                let ws = unsafe { CTLineGetTrailingWhitespaceWidth(ct.get()) } as f32;
                (asc, desc, lead) = (a as f32, d as f32, ld as f32);
                line.width_ws = w + room;
                line.width = w - ws + room;
                if f.trim && !f.wrap && line.width > l.max_w + 0.5 && l.max_w > 0.0 {
                    if let Some(t) = truncate(f, ct, l.max_w) {
                        line.ct = Some(t);
                        line.width = l.max_w;
                        line.width_ws = l.max_w;
                        line.trimmed = true;
                    }
                }
            }
            match f.spacing {
                Some((h, b)) => {
                    line.height = h;
                    line.baseline = b;
                }
                None => {
                    line.height = asc + desc + lead;
                    line.baseline = asc + lead / 2.0;
                }
            }
            line.top = y;
            y += line.height;
            let room = if l.max_w < 50_000.0 { l.max_w } else { line.width };
            line.x = match f.align {
                2 => (room - line.width) / 2.0,
                1 => room - line.width,
                _ => 0.0,
            };
            width = width.max(line.width);
            width_ws = width_ws.max(line.width_ws);
            left = left.min(line.x);
        }
        let top = match f.para {
            2 => (l.max_h - y) / 2.0,
            1 => l.max_h - y,
            _ => 0.0,
        };
        Built { lines, top, height: y, width, width_ws, left: if left == f32::MAX { 0.0 } else { left } }
    }

    pub unsafe fn GetMetrics(&self, m: *mut DWRITE_TEXT_METRICS) -> Result<()> {
        let b = self.built();
        let l = self.0.borrow();
        if let Some(m) = unsafe { m.as_mut() } {
            *m = DWRITE_TEXT_METRICS {
                left: b.left,
                top: b.top,
                width: b.width,
                widthIncludingTrailingWhitespace: b.width_ws,
                height: b.height,
                layoutWidth: l.max_w,
                layoutHeight: l.max_h,
                maxBidiReorderingDepth: 1,
                lineCount: b.lines.len() as u32,
            };
        }
        Ok(())
    }

    pub unsafe fn GetLineMetrics(&self, out: Option<&mut [DWRITE_LINE_METRICS]>, count: *mut u32) -> Result<()> {
        let b = self.built();
        if !count.is_null() {
            unsafe { *count = b.lines.len() as u32 };
        }
        if let Some(out) = out {
            for (o, l) in out.iter_mut().zip(&b.lines) {
                *o = DWRITE_LINE_METRICS { length: l.len as u32, trailingWhitespaceLength: 0, newlineLength: 0, height: l.height, baseline: l.baseline, isTrimmed: l.trimmed.into() };
            }
        }
        Ok(())
    }

    /// Where unit `i` starts, as DirectWrite has it: in front of its own room, behind one that
    /// belongs to the character before.
    fn offset(line: &Line, i: usize) -> f32 {
        Self::plain_offset(line, i) + line.rooms.iter().take_while(|r| r.at < i || r.at == i && r.trailing).map(|r| r.w).sum::<f32>()
    }

    fn plain_offset(line: &Line, i: usize) -> f32 {
        match &line.ct {
            Some(ct) => unsafe { CTLineGetOffsetForStringIndex(ct.get(), i as isize, std::ptr::null_mut()) as f32 },
            None => 0.0,
        }
    }

    /// `x` of the line as Core Text laid it out.
    fn without_rooms(line: &Line, x: f32) -> f32 {
        let mut x = x;
        for r in &line.rooms {
            let start = Self::plain_offset(line, r.at);
            if x <= start {
                break;
            }
            x = (x - r.w).max(start);
        }
        x
    }

    fn cluster_len(&self, i: usize) -> usize {
        let l = self.0.borrow();
        match l.text.get(i) {
            Some(c) if (0xD800..0xDC00).contains(c) && l.text.get(i + 1).is_some_and(|d| (0xDC00..0xE000).contains(d)) => 2,
            Some(_) => 1,
            None => 0,
        }
    }

    fn prev_pos(&self, i: usize) -> usize {
        let l = self.0.borrow();
        if i >= 2 && (0xDC00..0xE000).contains(&l.text[i - 1]) && (0xD800..0xDC00).contains(&l.text[i - 2]) { i - 2 } else { i.saturating_sub(1) }
    }

    pub unsafe fn HitTestPoint(&self, x: f32, y: f32, trailing: *mut BOOL, inside: *mut BOOL, m: *mut DWRITE_HIT_TEST_METRICS) -> Result<()> {
        let b = self.built();
        let set = |pos: usize, len: usize, tr: bool, ins: bool, left: f32, width: f32, top: f32, h: f32| unsafe {
            if !trailing.is_null() {
                *trailing = tr.into();
            }
            if !inside.is_null() {
                *inside = ins.into();
            }
            if let Some(m) = m.as_mut() {
                *m = DWRITE_HIT_TEST_METRICS { textPosition: pos as u32, length: len as u32, left, top, width, height: h, bidiLevel: 0, isText: (len > 0).into(), isTrimmed: false.into() };
            }
        };
        let Some(first) = b.lines.first() else {
            set(0, 0, false, false, 0.0, 0.0, 0.0, 0.0);
            return Ok(());
        };
        let ly = y - b.top;
        let line = b.lines.iter().find(|l| ly < l.top + l.height).unwrap_or_else(|| b.lines.last().unwrap_or(first));
        let lx = x - line.x;
        let end = line.start + line.len;
        let top = b.top + line.top;
        if line.ct.is_none() || line.len == 0 {
            set(line.start, 0, false, false, line.x, 0.0, top, line.height);
            return Ok(());
        }
        let ct = line.ct.as_ref().unwrap();
        let mut idx = unsafe { CTLineGetStringIndexForPosition(ct.get(), CGPoint { x: Self::without_rooms(line, lx) as f64, y: 0.0 }) };
        if idx < 0 {
            idx = line.start as isize;
        }
        let idx = (idx as usize).clamp(line.start, end);
        let inside_x = lx >= 0.0 && lx <= line.width_ws;
        let inside_y = ly >= 0.0 && ly < b.height;
        if idx > line.start && (idx >= end || lx < Self::offset(line, idx)) {
            let p = self.prev_pos(idx).max(line.start);
            let x0 = Self::offset(line, p);
            set(p, idx - p, true, inside_x && inside_y, line.x + x0, Self::offset(line, idx) - x0, top, line.height);
        } else {
            let n = self.cluster_len(idx).min(end - idx);
            let x0 = Self::offset(line, idx);
            set(idx, n, false, inside_x && inside_y, line.x + x0, Self::offset(line, idx + n) - x0, top, line.height);
        }
        Ok(())
    }

    pub unsafe fn HitTestTextPosition(&self, pos: u32, trailing: impl Into<BOOL>, x: *mut f32, y: *mut f32, m: *mut DWRITE_HIT_TEST_METRICS) -> Result<()> {
        let b = self.built();
        let pos = pos as usize;
        let tr = trailing.into().as_bool();
        let line = b.lines.iter().find(|l| pos >= l.start && pos < l.start + l.len.max(1)).or_else(|| b.lines.iter().rev().find(|l| l.start <= pos)).or(b.lines.first());
        let (px, py, w, h, n) = match line {
            Some(line) => {
                let n = self.cluster_len(pos).min((line.start + line.len).saturating_sub(pos));
                let at = if tr { pos + n } else { pos }.min(line.start + line.len);
                let x0 = Self::offset(line, at);
                let x1 = Self::offset(line, (pos + n).min(line.start + line.len));
                (line.x + x0, b.top + line.top, (x1 - Self::offset(line, pos)).max(0.0), line.height, n)
            }
            None => (0.0, 0.0, 0.0, 0.0, 0),
        };
        unsafe {
            if !x.is_null() {
                *x = px;
            }
            if !y.is_null() {
                *y = py;
            }
            if let Some(m) = m.as_mut() {
                *m = DWRITE_HIT_TEST_METRICS { textPosition: pos as u32, length: n as u32, left: px, top: py, width: w, height: h, bidiLevel: 0, isText: (n > 0).into(), isTrimmed: false.into() };
            }
        }
        Ok(())
    }

    pub unsafe fn HitTestTextRange(&self, start: u32, len: u32, ox: f32, oy: f32, out: Option<&mut [DWRITE_HIT_TEST_METRICS]>, count: *mut u32) -> Result<()> {
        let b = self.built();
        let (s, e) = (start as usize, start as usize + len as usize);
        let mut rects = Vec::new();
        for line in &b.lines {
            let (ls, le) = (line.start, line.start + line.len);
            let (a, z) = (s.max(ls), e.min(le));
            if a >= z && !(len == 0 && a == ls) {
                continue;
            }
            let x0 = Self::offset(line, a);
            let x1 = Self::offset(line, z);
            rects.push(DWRITE_HIT_TEST_METRICS {
                textPosition: a as u32,
                length: (z - a) as u32,
                left: ox + line.x + x0,
                top: oy + b.top + line.top,
                width: (x1 - x0).max(0.0),
                height: line.height,
                bidiLevel: 0,
                isText: true.into(),
                isTrimmed: false.into(),
            });
        }
        if !count.is_null() {
            unsafe { *count = rects.len() as u32 };
        }
        match out {
            Some(out) if out.len() >= rects.len() => {
                out[..rects.len()].copy_from_slice(&rects);
                Ok(())
            }
            _ if rects.is_empty() => Ok(()),
            _ => Err(Error::from_hresult(crate::core::HRESULT(0x8007_007A_u32 as i32))),
        }
    }

    /// Draws the layout with its top-left at (`x`, `y`); runs without a colour use `color`.
    pub fn draw(&self, ctx: CGContextRef, x: f32, y: f32, color: u32) {
        if ctx.is_null() {
            return;
        }
        let b = self.built();
        let underlines: Vec<(usize, usize, Option<u32>)> = {
            let l = self.0.borrow();
            l.ranges
                .iter()
                .filter_map(|(s, n, a)| match a {
                    Attr::Underline(true) => {
                        let col = l.ranges.iter().rev().find_map(|(cs, cn, ca)| match ca {
                            Attr::Color(c) if cs <= s && cs + cn >= s + n => Some(*c),
                            _ => None,
                        });
                        Some((*s as usize, (*s + *n) as usize, col))
                    }
                    _ => None,
                })
                .collect()
        };
        unsafe {
            fill_color(ctx, color);
            CGContextSetTextMatrix(ctx, CGAffineTransform { a: 1.0, b: 0.0, c: 0.0, d: -1.0, tx: 0.0, ty: 0.0 });
            for line in &b.lines {
                let Some(ct) = &line.ct else { continue };
                let base = y + b.top + line.top + line.baseline;
                if line.rooms.is_empty() {
                    CGContextSetTextPosition(ctx, (x + line.x) as f64, base as f64);
                    CTLineDraw(ct.get(), ctx);
                } else {
                    // One pass per piece between the rooms, each showing only its own glyphs.
                    let (mut from, mut shift) = (f64::MIN, 0.0f32);
                    for i in 0..=line.rooms.len() {
                        let left = (x + line.x) as f64;
                        let to = line.rooms.get(i).map_or(1e6, |r| left + (Self::plain_offset(line, r.at) + shift) as f64);
                        let from_x = from.max(left - 1e3);
                        if to > from_x {
                            CGContextSaveGState(ctx);
                            CGContextClipToRect(ctx, CGRect::new(from_x, (base - line.baseline - line.height) as f64, to - from_x, line.height as f64 * 3.0));
                            CGContextSetTextPosition(ctx, left + shift as f64, base as f64);
                            CTLineDraw(ct.get(), ctx);
                            CGContextRestoreGState(ctx);
                        }
                        if let Some(r) = line.rooms.get(i) {
                            shift += r.w;
                            // Behind a tab or the line's start nothing is there to show twice, and
                            // a glyph may begin a little left of its origin.
                            from = to + r.w as f64 - if r.trailing { 0.0 } else { 1.5 };
                        }
                    }
                }
                for (s, e, col) in &underlines {
                    let (a, z) = ((*s).max(line.start), (*e).min(line.start + line.len));
                    if a >= z {
                        continue;
                    }
                    let x0 = Self::offset(line, a);
                    let x1 = Self::offset(line, z);
                    fill_color(ctx, col.unwrap_or(color));
                    CGContextFillRect(ctx, CGRect::new((x + line.x + x0) as f64, (base + 1.5) as f64, (x1 - x0) as f64, 1.0));
                    fill_color(ctx, color);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_cache_stays_bounded() {
        let fmt = IDWriteTextFormat::new("Menlo", 13., 400, false);
        let width = fmt.measure("Osiris");
        for i in 0..3000 {
            assert!(fmt.measure(&format!("item {i}")) > 0.);
        }
        assert_eq!(fmt.measure("Osiris"), width);
        let count = || LINES.with(|c| c.borrow().iter().flat_map(|g| g.values()).map(HashMap::len).sum::<usize>());
        let before = count();
        assert!((1..=1024).contains(&before));
        fmt.measure(&"a".repeat(4096));
        assert_eq!(count(), before);
    }

    #[test]
    fn colored_source_preserves_utf16_hit_positions() {
        let fmt = IDWriteTextFormat::new("Menlo", 13., 400, false);
        let text: Vec<_> = "let tên = \"🦀\";".encode_utf16().collect();
        let a = IDWriteTextLayout::new(&text, &fmt, 900., 40.);
        let b = IDWriteTextLayout::new(&text, &fmt, 900., 40.);
        b.set_color(0, 3, 0xff0000ff);
        b.set_color(10, 4, 0x00ff00ff);
        let (plain, colored) = (a.built(), b.built());
        for i in 0..=text.len() {
            assert_eq!(IDWriteTextLayout::offset(&plain.lines[0], i), IDWriteTextLayout::offset(&colored.lines[0], i));
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "Core Text microbenchmark, run with --release --ignored --nocapture"]
fn long_highlighted_line() {
    let fmt = IDWriteTextFormat::new("Menlo", 13., 400, false);
    for tokens in [64, 1024] {
        let text: Vec<_> = "foo ".repeat(tokens).encode_utf16().collect();
        for general in [true, false] {
            let mut times = Vec::new();
            for _ in 0..21 {
                let layout = IDWriteTextLayout::new(&text, &fmt, 100_000., 40.);
                for i in 0..tokens as u32 {
                    layout.set_color(i * 4, 3, 0xff0000ff);
                }
                // An inert underline keeps the same glyphs on the general path.
                if general {
                    layout.range(DWRITE_TEXT_RANGE { startPosition: 0, length: 0 }, Attr::Underline(false)).unwrap();
                }
                let start = std::time::Instant::now();
                std::hint::black_box(layout.built());
                times.push(start.elapsed());
            }
            times.sort_unstable();
            eprintln!("{tokens} tokens, general={general}, median {:?}", times[10]);
        }
    }
}

#[cfg(test)]
#[test]
fn spacing_opens_room_for_hints() {
    let fmt = IDWriteTextFormat::new("Menlo", 13., 400, false);
    let lay = |s: &str| IDWriteTextLayout::new(&s.encode_utf16().collect::<Vec<_>>(), &fmt, 900., 40.);
    let at = |l: &IDWriteTextLayout, i: usize| IDWriteTextLayout::offset(&l.built().lines[0], i);
    let near = |a: f32, b: f32| assert!((a - b).abs() < 0.1, "{a} != {b}");
    let hit = |l: &IDWriteTextLayout, x: f32| {
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        unsafe { l.HitTestPoint(x, 5., std::ptr::null_mut(), std::ptr::null_mut(), &mut m) }.unwrap();
        m.textPosition
    };
    let plain = lay("f(ab)");
    // After "(": everything behind it moves, nothing before it does.
    let l = lay("f(ab)");
    l.set_spacing(1, 1, 0., 40.);
    for i in 0..=5 {
        near(at(&l, i), at(&plain, i) + if i > 1 { 40. } else { 0. });
    }
    near(l.built().width_ws, plain.built().width_ws + 40.);
    assert_eq!(hit(&l, at(&l, 2) + 1.), 2);
    // At the start of the line, and behind a tab: the room belongs to the character after it.
    for (text, pos) in [("abc", 0usize), ("\tabc", 1)] {
        let (plain, l) = (lay(text), lay(text));
        l.set_spacing(pos as u32, 1, 30., 0.);
        for i in 0..=text.len() {
            near(at(&l, i), at(&plain, i) + if i > pos { 30. } else { 0. });
        }
        near(l.built().width_ws, plain.built().width_ws + 30.);
        assert_eq!(hit(&l, at(&l, pos) + 10.), pos as u32);
        assert_eq!(hit(&l, at(&l, pos + 1) + 1.), pos as u32 + 1);
    }
}
