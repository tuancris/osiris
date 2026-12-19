//! Drawing primitives for the workbench chrome, in the top-left based coordinates of a flipped
//! view: rectangles, rounded islands, text in the bundled Inter / JetBrains Mono faces and the
//! expui icons. The same metrics as the Windows Direct2D painter (`win/gfx.rs`).

use std::{cell::RefCell, collections::HashMap, ffi::c_void};

use objc2::{AnyThread, rc::Retained, runtime::AnyObject};
use objc2_app_kit::*;
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(super) struct R {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl R {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }
    pub fn r(&self) -> f64 {
        self.x + self.w
    }
    pub fn b(&self) -> f64 {
        self.y + self.h
    }
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.r() && y >= self.y && y < self.b()
    }
    pub fn inset(&self, dx: f64, dy: f64) -> Self {
        Self::new(self.x + dx, self.y + dy, (self.w - 2.0 * dx).max(0.0), (self.h - 2.0 * dy).max(0.0))
    }
    pub fn ns(&self) -> NSRect {
        NSRect::new(NSPoint::new(self.x, self.y), NSSize::new(self.w.max(0.0), self.h.max(0.0)))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Font {
    Ui12,
    Ui13,
    Ui13Bold,
    Ui15,
    Code,
    Code12,
    Badge,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Align {
    Left,
    Center,
    Right,
}

pub(super) fn color(c: u32) -> Retained<NSColor> {
    let f = |shift: u32| ((c >> shift) & 0xff) as f64 / 255.0;
    NSColor::colorWithSRGBRed_green_blue_alpha(f(24), f(16), f(8), f(0))
}

// ------------------------------------------------------------------ fonts

static INTER_REGULAR: &[u8] = include_bytes!("../../fonts/Inter-Regular.otf");
static INTER_SEMIBOLD: &[u8] = include_bytes!("../../fonts/Inter-SemiBold.otf");
static MONO_REGULAR: &[u8] = include_bytes!("../../fonts/JetBrainsMono-Regular.ttf");
static MONO_BOLD: &[u8] = include_bytes!("../../fonts/JetBrainsMono-Bold.ttf");

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFAllocatorNull: *const c_void;
    fn CFDataCreateWithBytesNoCopy(alloc: *const c_void, bytes: *const u8, len: isize, dealloc: *const c_void) -> *const c_void;
    fn CFRelease(object: *const c_void);
}

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    fn CTFontManagerCreateFontDescriptorFromData(data: *const c_void) -> *mut c_void;
}

/// A font from bytes linked into the binary. Nothing is installed or written to disk.
fn embedded(bytes: &'static [u8], size: f64) -> Option<Retained<NSFont>> {
    // SAFETY: the bytes are 'static and kCFAllocatorNull tells CoreFoundation not to free them.
    // CTFontDescriptorRef is toll-free bridged to NSFontDescriptor and returned at +1.
    unsafe {
        let data = CFDataCreateWithBytesNoCopy(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize, kCFAllocatorNull);
        if data.is_null() {
            return None;
        }
        let descriptor = CTFontManagerCreateFontDescriptorFromData(data);
        CFRelease(data);
        let descriptor: Retained<NSFontDescriptor> = Retained::from_raw(descriptor.cast())?;
        NSFont::fontWithDescriptor_size(&descriptor, size)
    }
}

pub(super) struct Fonts {
    map: HashMap<Font, (Retained<NSFont>, f64)>,
    pub line_h: f64,
}

thread_local! {
    static FONTS: RefCell<Option<Fonts>> = const { RefCell::new(None) };
    static ATTRS: RefCell<HashMap<(Font, u32, u8), Retained<NSDictionary<NSString, AnyObject>>>> = RefCell::new(HashMap::new());
}

pub(super) fn code_font(size: f64, bold: bool) -> Retained<NSFont> {
    let font = embedded(if bold { MONO_BOLD } else { MONO_REGULAR }, size)
        .unwrap_or_else(|| NSFont::monospacedSystemFontOfSize_weight(size, if bold { 0.4 } else { 0.0 }));
    without_ligatures(&font).unwrap_or(font)
}

/// JetBrains Mono draws `->`, `==` and friends as ligatures through contextual alternates;
/// JetBrains IDEs leave them off by default, and so does the Windows editor.
fn without_ligatures(font: &NSFont) -> Option<Retained<NSFont>> {
    use objc2_foundation::{NSArray, NSNumber};
    // kContextualAlternatesType / kContextualAlternatesOffSelector, kLigaturesType / kCommonLigaturesOffSelector.
    let settings: Vec<Retained<NSDictionary<NSString, AnyObject>>> = [(36, 1), (1, 3)]
        .into_iter()
        .map(|(kind, selector)| {
            let (kind, selector) = (NSNumber::new_i32(kind), NSNumber::new_i32(selector));
            let objects: [&AnyObject; 2] = [&kind, &selector];
            let keys = unsafe { [NSFontFeatureTypeIdentifierKey, NSFontFeatureSelectorIdentifierKey] };
            NSDictionary::from_slices(&keys, &objects)
        })
        .collect();
    let refs: Vec<&NSDictionary<NSString, AnyObject>> = settings.iter().map(|d| &**d).collect();
    let array = NSArray::from_slice(&refs);
    let objects: [&AnyObject; 1] = [&array];
    let keys = unsafe { [NSFontFeatureSettingsAttribute] };
    let attrs = NSDictionary::from_slices(&keys, &objects);
    // SAFETY: feature settings are an array of dictionaries of NSNumbers, as AppKit documents.
    let descriptor = unsafe { font.fontDescriptor().fontDescriptorByAddingAttributes(&attrs) };
    NSFont::fontWithDescriptor_size(&descriptor, font.pointSize())
}

pub(super) fn ui_font(size: f64, bold: bool) -> Retained<NSFont> {
    embedded(if bold { INTER_SEMIBOLD } else { INTER_REGULAR }, size)
        .unwrap_or_else(|| NSFont::systemFontOfSize_weight(size, if bold { 0.3 } else { 0.0 }))
}

/// Loads the UI and code faces at the configured sizes.
pub(super) fn install_fonts() {
    let options = crate::state::options();
    let code_size = (options.editor.font_size as f64).clamp(8.0, 36.0);
    let line_h = (options.editor.line_height as f64).clamp(code_size, 120.0).round();
    let entry = |font: NSFontRef| {
        let height = font.ascender() - font.descender() + font.leading();
        (font, height)
    };
    let mut map = HashMap::new();
    map.insert(Font::Ui12, entry(ui_font(12.0, false)));
    map.insert(Font::Ui13, entry(ui_font(13.0, false)));
    map.insert(Font::Ui13Bold, entry(ui_font(13.0, true)));
    map.insert(Font::Ui15, entry(ui_font(15.0, false)));
    map.insert(Font::Badge, entry(ui_font(11.0, true)));
    map.insert(Font::Code, entry(code_font(code_size, false)));
    map.insert(Font::Code12, entry(code_font(code_size - 1.0, false)));
    FONTS.with(|f| *f.borrow_mut() = Some(Fonts { map, line_h }));
    ATTRS.with(|a| a.borrow_mut().clear());
}

type NSFontRef = Retained<NSFont>;

pub(super) fn font(f: Font) -> Retained<NSFont> {
    if FONTS.with(|fonts| fonts.borrow().is_none()) {
        install_fonts();
    }
    FONTS.with(|fonts| fonts.borrow().as_ref().map(|all| all.map[&f].0.clone()).expect("fonts installed"))
}

fn font_height(f: Font) -> f64 {
    font(f);
    FONTS.with(|fonts| fonts.borrow().as_ref().map(|all| all.map[&f].1).unwrap_or(16.0))
}

pub(super) fn line_height() -> f64 {
    font(Font::Code);
    FONTS.with(|fonts| fonts.borrow().as_ref().map(|all| all.line_h).unwrap_or(22.0))
}

fn attrs(f: Font, c: u32, align: Align) -> Retained<NSDictionary<NSString, AnyObject>> {
    let key = (f, c, align as u8);
    if let Some(found) = ATTRS.with(|a| a.borrow().get(&key).cloned()) {
        return found;
    }
    let style = NSMutableParagraphStyle::new();
    style.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    style.setAlignment(match align {
        Align::Left => NSTextAlignment::Left,
        Align::Center => NSTextAlignment::Center,
        Align::Right => NSTextAlignment::Right,
    });
    let font = font(f);
    let color = color(c);
    let objects: [&AnyObject; 3] = [&font, &color, &style];
    // SAFETY: AppKit's attribute-name constants are immutable NSStrings.
    let keys = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName, NSParagraphStyleAttributeName] };
    let dict = NSDictionary::from_slices(&keys, &objects);
    ATTRS.with(|a| {
        let mut a = a.borrow_mut();
        if a.len() > 512 {
            a.clear();
        }
        a.insert(key, dict.clone());
    });
    dict
}

// ---------------------------------------------------------------- drawing

pub(super) fn fill(r: R, c: u32) {
    if c & 0xff == 0 {
        return;
    }
    color(c).setFill();
    NSBezierPath::fillRect(r.ns());
}

pub(super) fn fill_round(r: R, radius: f64, c: u32) {
    if c & 0xff == 0 || r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    color(c).setFill();
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r.ns(), radius, radius).fill();
}

pub(super) fn stroke_round(r: R, radius: f64, c: u32, width: f64) {
    let inset = r.inset(width / 2.0, width / 2.0);
    color(c).setStroke();
    let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(inset.ns(), radius, radius);
    path.setLineWidth(width);
    path.stroke();
}

pub(super) fn ellipse(cx: f64, cy: f64, radius: f64, c: u32) {
    color(c).setFill();
    NSBezierPath::bezierPathWithOvalInRect(R::new(cx - radius, cy - radius, radius * 2.0, radius * 2.0).ns()).fill();
}

pub(super) fn clip(r: R) {
    NSGraphicsContext::saveGraphicsState_class();
    NSBezierPath::clipRect(r.ns());
}

pub(super) fn unclip() {
    NSGraphicsContext::restoreGraphicsState_class();
}

/// One line of text, vertically centred in `r` and truncated with an ellipsis.
pub(super) fn text(s: &str, r: R, f: Font, c: u32, align: Align) {
    if s.is_empty() || r.w <= 1.0 {
        return;
    }
    let h = font_height(f);
    let y = r.y + ((r.h - h) / 2.0).round();
    let ns = NSString::from_str(s);
    let attrs = attrs(f, c, align);
    // SAFETY: drawing happens inside drawRect: with a current graphics context.
    unsafe { ns.drawInRect_withAttributes(R::new(r.x, y, r.w, h + 2.0).ns(), Some(&attrs)) };
}

pub(super) fn measure(s: &str, f: Font) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    let attrs = attrs(f, 0xffffffff, Align::Left);
    unsafe { NSString::from_str(s).sizeWithAttributes(Some(&attrs)) }.width.ceil()
}

pub(super) fn icon(ic: crate::icons::Icon, dark: bool, x: f64, y: f64, size: f64) {
    super::svg::draw(ic, dark, x, y, size);
}

/// The project colour glow (`radial-gradient(600px 300px at <badge> 0, colour, transparent)`).
pub(super) fn radial(r: R, cx: f64, cy: f64, rx: f64, ry: f64, c: u32) {
    let Some(gradient) =
        NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &color(c), &color(c & 0xffffff00))
    else {
        return;
    };
    clip(r);
    use objc2_app_kit::NSAffineTransformNSAppKitAdditions;
    let transform = objc2_foundation::NSAffineTransform::transform();
    transform.translateXBy_yBy(cx, cy);
    transform.scaleXBy_yBy(1.0, ry / rx);
    transform.concat();
    gradient.drawFromCenter_radius_toCenter_radius_options(
        NSPoint::new(0.0, 0.0),
        0.0,
        NSPoint::new(0.0, 0.0),
        rx,
        NSGradientDrawingOptions::empty(),
    );
    unclip();
}
