//! macOS-only additions the workbench calls under `cfg(target_os = "macos")`: the drawing
//! context, the title bar inset for the traffic lights, IME caret placement, the menu bar and
//! the raw CoreGraphics / CoreText bindings the painter uses.

pub use crate::rt::{
    SHOW_NOTES, CHECK_UPDATES, TERMINAL_FOCUSED,
    command_down, control_down, pasteboard_text, pasteboard_files, pasteboard_has_image, pasteboard_png, set_pasteboard_text, add_pasteboard_html, set_pasteboard_files, svg_image, move_to_trash, windows_key, physical_key, full_screen, menu_bar, open_with_finder, os_notify, pick_path, save_path, set_caret_rect, set_terminal_keys, toggle_full_screen,
    traffic_lights_width, defer, merge_workbench_windows, switch_workbench_window, MenuItem,
};

/// Raw CoreFoundation / CoreGraphics / CoreText. Every `*const c_void` is a CF object.
#[allow(improper_ctypes)]
pub mod ffi {
    use std::ffi::c_void;

    pub type CFTypeRef = *const c_void;
    pub type CGContextRef = *mut c_void;

    #[repr(C)]
    #[derive(Clone, Copy, Default, Debug, PartialEq)]
    pub struct CGPoint {
        pub x: f64,
        pub y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default, Debug, PartialEq)]
    pub struct CGSize {
        pub width: f64,
        pub height: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default, Debug, PartialEq)]
    pub struct CGRect {
        pub origin: CGPoint,
        pub size: CGSize,
    }
    impl CGRect {
        pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
            Self { origin: CGPoint { x, y }, size: CGSize { width: w, height: h } }
        }
    }
    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct CGAffineTransform {
        pub a: f64,
        pub b: f64,
        pub c: f64,
        pub d: f64,
        pub tx: f64,
        pub ty: f64,
    }
    impl CGAffineTransform {
        pub const IDENTITY: Self = Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 };
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default, Debug, PartialEq)]
    pub struct CFRange {
        pub location: isize,
        pub length: isize,
    }
    impl CFRange {
        pub fn new(location: usize, length: usize) -> Self {
            Self { location: location as isize, length: length as isize }
        }
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        pub static kCFAllocatorNull: CFTypeRef;
        pub static kCFBooleanTrue: CFTypeRef;
        pub static kCFBooleanFalse: CFTypeRef;
        pub static kCFTypeDictionaryKeyCallBacks: c_void;
        pub static kCFTypeDictionaryValueCallBacks: c_void;
        pub static kCFTypeArrayCallBacks: c_void;
        pub fn CFRelease(o: CFTypeRef);
        pub fn CFRetain(o: CFTypeRef) -> CFTypeRef;
        pub fn CFStringCreateWithCharacters(alloc: CFTypeRef, chars: *const u16, len: isize) -> CFTypeRef;
        pub fn CFStringGetLength(s: CFTypeRef) -> isize;
        pub fn CFStringGetCharacters(s: CFTypeRef, range: CFRange, buf: *mut u16);
        pub fn CFAttributedStringCreateMutable(alloc: CFTypeRef, max: isize) -> CFTypeRef;
        pub fn CFAttributedStringReplaceString(s: CFTypeRef, range: CFRange, text: CFTypeRef);
        pub fn CFAttributedStringSetAttribute(s: CFTypeRef, range: CFRange, key: CFTypeRef, value: CFTypeRef);
        pub fn CFAttributedStringBeginEditing(s: CFTypeRef);
        pub fn CFAttributedStringEndEditing(s: CFTypeRef);
        pub fn CFAttributedStringGetLength(s: CFTypeRef) -> isize;
        pub fn CFDictionaryCreate(alloc: CFTypeRef, keys: *const CFTypeRef, values: *const CFTypeRef, n: isize, kcb: *const c_void, vcb: *const c_void) -> CFTypeRef;
        pub fn CFArrayCreate(alloc: CFTypeRef, values: *const CFTypeRef, n: isize, cb: *const c_void) -> CFTypeRef;
        pub fn CFDictionaryGetValue(d: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
        pub fn CFNumberGetValue(n: CFTypeRef, kind: isize, out: *mut c_void) -> bool;
        pub fn CFArrayGetCount(a: CFTypeRef) -> isize;
        pub fn CFArrayGetValueAtIndex(a: CFTypeRef, i: isize) -> CFTypeRef;
        pub fn CFNumberCreate(alloc: CFTypeRef, kind: isize, value: *const c_void) -> CFTypeRef;
        pub fn CFDataCreateWithBytesNoCopy(alloc: CFTypeRef, bytes: *const u8, len: isize, dealloc: CFTypeRef) -> CFTypeRef;
        pub fn CFDataCreate(alloc: CFTypeRef, bytes: *const u8, len: isize) -> CFTypeRef;
        pub fn CFDataGetLength(d: CFTypeRef) -> isize;
        pub fn CFDataGetBytePtr(d: CFTypeRef) -> *const u8;
        pub fn CFDataCreateMutable(alloc: CFTypeRef, cap: isize) -> CFTypeRef;
        pub fn CFURLCreateFromFileSystemRepresentation(alloc: CFTypeRef, path: *const u8, len: isize, dir: bool) -> CFTypeRef;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        pub fn CGContextSaveGState(c: CGContextRef);
        pub fn CGContextRestoreGState(c: CGContextRef);
        pub fn CGContextTranslateCTM(c: CGContextRef, tx: f64, ty: f64);
        pub fn CGContextScaleCTM(c: CGContextRef, sx: f64, sy: f64);
        pub fn CGContextConcatCTM(c: CGContextRef, t: CGAffineTransform);
        pub fn CGContextGetCTM(c: CGContextRef) -> CGAffineTransform;
        pub fn CGContextSetRGBFillColor(c: CGContextRef, r: f64, g: f64, b: f64, a: f64);
        pub fn CGContextSetRGBStrokeColor(c: CGContextRef, r: f64, g: f64, b: f64, a: f64);
        pub fn CGContextSetFillColorWithColor(c: CGContextRef, color: CFTypeRef);
        pub fn CGContextFillRect(c: CGContextRef, r: CGRect);
        pub fn CGContextFillEllipseInRect(c: CGContextRef, r: CGRect);
        pub fn CGContextClipToRect(c: CGContextRef, r: CGRect);
        pub fn CGContextSetLineWidth(c: CGContextRef, w: f64);
        pub fn CGContextSetLineCap(c: CGContextRef, cap: i32);
        pub fn CGContextSetLineJoin(c: CGContextRef, join: i32);
        pub fn CGContextSetMiterLimit(c: CGContextRef, limit: f64);
        pub fn CGContextBeginPath(c: CGContextRef);
        pub fn CGContextMoveToPoint(c: CGContextRef, x: f64, y: f64);
        pub fn CGContextAddLineToPoint(c: CGContextRef, x: f64, y: f64);
        pub fn CGContextStrokePath(c: CGContextRef);
        pub fn CGContextAddPath(c: CGContextRef, p: CFTypeRef);
        pub fn CGContextFillPath(c: CGContextRef);
        pub fn CGContextEOFillPath(c: CGContextRef);
        pub fn CGContextSetTextMatrix(c: CGContextRef, t: CGAffineTransform);
        pub fn CGContextSetTextPosition(c: CGContextRef, x: f64, y: f64);
        pub fn CGContextSetShouldAntialias(c: CGContextRef, on: bool);
        pub fn CGContextSetShouldSmoothFonts(c: CGContextRef, on: bool);
        pub fn CGContextSetAllowsFontSmoothing(c: CGContextRef, on: bool);
        pub fn CGContextSetShouldSubpixelPositionFonts(c: CGContextRef, on: bool);
        pub fn CGContextSetShouldSubpixelQuantizeFonts(c: CGContextRef, on: bool);
        pub fn CGContextSetInterpolationQuality(c: CGContextRef, q: i32);
        pub fn CGContextDrawImage(c: CGContextRef, r: CGRect, img: CFTypeRef);
        pub fn CGContextDrawRadialGradient(c: CGContextRef, g: CFTypeRef, start: CGPoint, sr: f64, end: CGPoint, er: f64, opts: u32);
        pub fn CGContextClearRect(c: CGContextRef, r: CGRect);
        pub fn CGContextFlush(c: CGContextRef);
        pub fn CGPathCreateWithRoundedRect(r: CGRect, rx: f64, ry: f64, t: *const CGAffineTransform) -> CFTypeRef;
        pub fn CGPathCreateMutable() -> CFTypeRef;
        pub fn CGPathMoveToPoint(p: CFTypeRef, t: *const CGAffineTransform, x: f64, y: f64);
        pub fn CGPathAddLineToPoint(p: CFTypeRef, t: *const CGAffineTransform, x: f64, y: f64);
        pub fn CGPathAddCurveToPoint(p: CFTypeRef, t: *const CGAffineTransform, x1: f64, y1: f64, x2: f64, y2: f64, x: f64, y: f64);
        pub fn CGPathAddQuadCurveToPoint(p: CFTypeRef, t: *const CGAffineTransform, cx: f64, cy: f64, x: f64, y: f64);
        pub fn CGPathCloseSubpath(p: CFTypeRef);
        pub fn CGPathAddEllipseInRect(p: CFTypeRef, t: *const CGAffineTransform, r: CGRect);
        pub fn CGPathAddRect(p: CFTypeRef, t: *const CGAffineTransform, r: CGRect);
        pub fn CGPathIsEmpty(p: CFTypeRef) -> bool;
        pub fn CGColorCreateSRGB(r: f64, g: f64, b: f64, a: f64) -> CFTypeRef;
        pub fn CGColorSpaceCreateDeviceRGB() -> CFTypeRef;
        pub fn CGColorSpaceCreateWithName(name: CFTypeRef) -> CFTypeRef;
        pub static kCGColorSpaceSRGB: CFTypeRef;
        pub fn CGColorSpaceRelease(cs: CFTypeRef);
        pub fn CGGradientCreateWithColorComponents(cs: CFTypeRef, comps: *const f64, locs: *const f64, n: usize) -> CFTypeRef;
        pub fn CGBitmapContextCreate(data: *mut c_void, w: usize, h: usize, bpc: usize, bpr: usize, cs: CFTypeRef, info: u32) -> CGContextRef;
        pub fn CGBitmapContextCreateImage(c: CGContextRef) -> CFTypeRef;
        pub fn CGContextRelease(c: CGContextRef);
        pub fn CGDataProviderCreateWithData(info: *mut c_void, data: *const c_void, size: usize, release: *const c_void) -> CFTypeRef;
        pub fn CGDataProviderCreateWithCFData(d: CFTypeRef) -> CFTypeRef;
        pub fn CGImageCreate(w: usize, h: usize, bpc: usize, bpp: usize, bpr: usize, cs: CFTypeRef, info: u32, provider: CFTypeRef, decode: *const f64, interpolate: bool, intent: i32) -> CFTypeRef;
        pub fn CGImageRelease(i: CFTypeRef);
        pub fn CGImageGetWidth(i: CFTypeRef) -> usize;
        pub fn CGImageGetHeight(i: CFTypeRef) -> usize;
        pub fn CGImageCreateWithImageInRect(i: CFTypeRef, r: CGRect) -> CFTypeRef;
        pub fn CGMainDisplayID() -> u32;
        pub fn CGDisplayPixelsHigh(d: u32) -> usize;
    }

    #[link(name = "CoreText", kind = "framework")]
    unsafe extern "C" {
        pub static kCTFontAttributeName: CFTypeRef;
        pub static kCTForegroundColorAttributeName: CFTypeRef;
        pub static kCTForegroundColorFromContextAttributeName: CFTypeRef;
        pub static kCTParagraphStyleAttributeName: CFTypeRef;
        pub static kCTUnderlineStyleAttributeName: CFTypeRef;
        pub static kCTKernAttributeName: CFTypeRef;
        pub static kCTFontFeatureSettingsAttribute: CFTypeRef;
        pub static kCTFontFeatureTypeIdentifierKey: CFTypeRef;
        pub static kCTFontFeatureSelectorIdentifierKey: CFTypeRef;
        pub fn CTFontManagerCreateFontDescriptorFromData(data: CFTypeRef) -> CFTypeRef;
        pub fn CTFontManagerCopyAvailableFontFamilyNames() -> CFTypeRef;
        pub fn CTFontCreateWithFontDescriptor(d: CFTypeRef, size: f64, m: *const CGAffineTransform) -> CFTypeRef;
        pub fn CTFontCreateWithName(name: CFTypeRef, size: f64, m: *const CGAffineTransform) -> CFTypeRef;
        pub fn CTFontCreateCopyWithSymbolicTraits(f: CFTypeRef, size: f64, m: *const CGAffineTransform, value: u32, mask: u32) -> CFTypeRef;
        pub fn CTFontCreateCopyWithAttributes(f: CFTypeRef, size: f64, m: *const CGAffineTransform, d: CFTypeRef) -> CFTypeRef;
        pub fn CTFontDescriptorCreateWithAttributes(attrs: CFTypeRef) -> CFTypeRef;
        pub fn CTFontCopyFamilyName(f: CFTypeRef) -> CFTypeRef;
        pub fn CTFontGetAscent(f: CFTypeRef) -> f64;
        pub fn CTFontGetDescent(f: CFTypeRef) -> f64;
        pub fn CTFontGetLeading(f: CFTypeRef) -> f64;
        pub fn CTFontGetUnderlinePosition(f: CFTypeRef) -> f64;
        pub fn CTParagraphStyleCreate(settings: *const CTParagraphStyleSetting, n: usize) -> CFTypeRef;
        pub fn CTTypesetterCreateWithAttributedString(s: CFTypeRef) -> CFTypeRef;
        pub fn CTTypesetterSuggestLineBreak(t: CFTypeRef, start: isize, width: f64) -> isize;
        pub fn CTTypesetterSuggestClusterBreak(t: CFTypeRef, start: isize, width: f64) -> isize;
        pub fn CTTypesetterCreateLine(t: CFTypeRef, r: CFRange) -> CFTypeRef;
        pub fn CTLineCreateWithAttributedString(s: CFTypeRef) -> CFTypeRef;
        pub fn CTLineCreateTruncatedLine(l: CFTypeRef, width: f64, kind: u32, token: CFTypeRef) -> CFTypeRef;
        pub fn CTLineGetTypographicBounds(l: CFTypeRef, asc: *mut f64, desc: *mut f64, lead: *mut f64) -> f64;
        pub fn CTLineGetTrailingWhitespaceWidth(l: CFTypeRef) -> f64;
        pub fn CTLineGetStringIndexForPosition(l: CFTypeRef, p: CGPoint) -> isize;
        pub fn CTLineGetOffsetForStringIndex(l: CFTypeRef, i: isize, secondary: *mut f64) -> f64;
        pub fn CTLineGetStringRange(l: CFTypeRef) -> CFRange;
        pub fn CTLineDraw(l: CFTypeRef, c: CGContextRef);
    }

    #[repr(C)]
    pub struct CTParagraphStyleSetting {
        pub spec: u32,
        pub size: usize,
        pub value: *const c_void,
    }

    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        pub fn CGImageDestinationCreateWithURL(url: CFTypeRef, kind: CFTypeRef, n: usize, opts: CFTypeRef) -> CFTypeRef;
        pub fn CGImageDestinationAddImage(d: CFTypeRef, img: CFTypeRef, props: CFTypeRef);
        pub fn CGImageDestinationFinalize(d: CFTypeRef) -> bool;
        pub fn CGImageSourceCreateWithData(data: CFTypeRef, opts: CFTypeRef) -> CFTypeRef;
        pub static kCGImagePropertyPixelWidth: CFTypeRef;
        pub static kCGImagePropertyPixelHeight: CFTypeRef;
        pub static kCGImagePropertyOrientation: CFTypeRef;
        pub static kCGImageSourceCreateThumbnailFromImageAlways: CFTypeRef;
        pub static kCGImageSourceCreateThumbnailWithTransform: CFTypeRef;
        pub static kCGImageSourceThumbnailMaxPixelSize: CFTypeRef;
        pub fn CGImageSourceGetCount(s: CFTypeRef) -> usize;
        pub fn CGImageSourceCopyPropertiesAtIndex(s: CFTypeRef, i: usize, opts: CFTypeRef) -> CFTypeRef;
        pub fn CGImageSourceCreateThumbnailAtIndex(s: CFTypeRef, i: usize, opts: CFTypeRef) -> CFTypeRef;
        pub fn CGImageSourceCreateImageAtIndex(s: CFTypeRef, i: usize, opts: CFTypeRef) -> CFTypeRef;
    }

    /// A CFString for `s` (+1).
    pub fn cfstr(s: &str) -> CFTypeRef {
        let w: Vec<u16> = s.encode_utf16().collect();
        unsafe { CFStringCreateWithCharacters(std::ptr::null(), w.as_ptr(), w.len() as isize) }
    }

    pub fn cfstring_to_string(s: CFTypeRef) -> String {
        if s.is_null() {
            return String::new();
        }
        unsafe {
            let n = CFStringGetLength(s);
            let mut buf = vec![0u16; n as usize];
            CFStringGetCharacters(s, CFRange { location: 0, length: n }, buf.as_mut_ptr());
            String::from_utf16_lossy(&buf)
        }
    }

    /// `0xRRGGBBAA` as a CGColor (+1).
    pub fn cgcolor(c: u32) -> CFTypeRef {
        let f = |s: u32| ((c >> s) & 0xff) as f64 / 255.0;
        unsafe { CGColorCreateSRGB(f(24), f(16), f(8), f(0)) }
    }

    pub fn fill_color(ctx: CGContextRef, c: u32) {
        let f = |s: u32| ((c >> s) & 0xff) as f64 / 255.0;
        unsafe { CGContextSetRGBFillColor(ctx, f(24), f(16), f(8), f(0)) };
    }

    pub fn stroke_color(ctx: CGContextRef, c: u32) {
        let f = |s: u32| ((c >> s) & 0xff) as f64 / 255.0;
        unsafe { CGContextSetRGBStrokeColor(ctx, f(24), f(16), f(8), f(0)) };
    }

    /// An owned CF object, released on drop.
    pub struct Cf(pub CFTypeRef);
    impl Cf {
        pub fn new(p: CFTypeRef) -> Option<Self> {
            (!p.is_null()).then_some(Self(p))
        }
        pub fn get(&self) -> CFTypeRef {
            self.0
        }
    }
    impl Drop for Cf {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }
    impl Clone for Cf {
        fn clone(&self) -> Self {
            if !self.0.is_null() {
                unsafe { CFRetain(self.0) };
            }
            Self(self.0)
        }
    }
}

/// The CGContext a frame is being painted into (inside `WM_PAINT`), if any.
pub fn current_context() -> ffi::CGContextRef {
    crate::rt::current_cg_context()
}

/// Registers in-memory font files (the bundled Inter and JetBrains Mono) for `CreateTextFormat`.
pub fn add_fonts(fonts: &[&'static [u8]]) {
    crate::w::dwrite::add_fonts(fonts);
}
