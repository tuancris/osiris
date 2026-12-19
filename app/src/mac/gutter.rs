//! The editor gutter: right-aligned line numbers on the island background, the caret's line
//! brighter, as in the Islands editor.

use std::cell::{Cell, RefCell};

use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, rc::Retained};
use objc2_app_kit::*;
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};

use super::gfx::{self, color};
use crate::theme::Theme;

/// Above this many UTF-16 units the gutter stays blank instead of indexing on every keystroke.
const MAX_INDEXED_UNITS: usize = 4_000_000;

pub(super) struct GutterState {
    starts: RefCell<Option<Vec<usize>>>,
    colors: Cell<(u32, u32, u32)>,
    digits: Cell<usize>,
}

define_class!(
    #[unsafe(super(NSRulerView, NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OsirisLineNumberRuler"]
    #[ivars = GutterState]
    pub(super) struct LineNumbers;

    impl LineNumbers {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _dirty: NSRect) {
            let (bg, _, _) = self.ivars().colors.get();
            color(bg).setFill();
            // Only ever paint inside the ruler: off-screen caching does not clip to it.
            let bounds = self.bounds();
            NSBezierPath::fillRect(bounds);
            NSGraphicsContext::saveGraphicsState_class();
            NSBezierPath::clipRect(bounds);
            self.draw_visible_lines();
            NSGraphicsContext::restoreGraphicsState_class();
        }

        #[unsafe(method(isOpaque))]
        fn opaque(&self) -> bool {
            true
        }
    }
);

impl LineNumbers {
    pub fn attach(scroll: &NSScrollView, text: &NSTextView, theme: &Theme) -> Retained<Self> {
        let state = GutterState { starts: RefCell::new(None), colors: Cell::new((0, 0, 0)), digits: Cell::new(0) };
        // NSRulerView's designated initializer associates the ruler with its scroll view.
        let ruler: Retained<Self> = unsafe {
            msg_send![
                super(Self::alloc(scroll.mtm()).set_ivars(state)),
                initWithScrollView: scroll, orientation: NSRulerOrientation::VerticalRuler
            ]
        };
        ruler.setClientView(Some(text));
        ruler.set_theme(theme);
        scroll.setHasVerticalRuler(true);
        scroll.setVerticalRulerView(Some(&ruler));
        scroll.setRulersVisible(true);
        ruler.update_thickness();
        ruler
    }

    pub fn set_theme(&self, theme: &Theme) {
        self.ivars().colors.set((theme.island, theme.line_number, theme.line_number_current));
        self.setNeedsDisplay(true);
    }

    pub fn invalidate(&self) {
        self.ivars().starts.take();
        self.update_thickness();
        self.setNeedsDisplay(true);
    }

    fn text(&self) -> Option<Retained<NSTextView>> {
        self.clientView().and_then(|view| view.downcast::<NSTextView>().ok())
    }

    fn with_starts<T>(&self, f: impl FnOnce(&[usize]) -> T) -> Option<T> {
        let text = self.text()?;
        let mut index = self.ivars().starts.borrow_mut();
        if index.is_none() {
            let source = text.string();
            if source.length() > MAX_INDEXED_UNITS {
                return None;
            }
            let mut starts = vec![0];
            for (offset, unit) in source.to_string().encode_utf16().enumerate() {
                if unit == b'\n' as u16 {
                    starts.push(offset + 1);
                }
            }
            *index = Some(starts);
        }
        index.as_deref().map(f)
    }

    /// 0-based line of a UTF-16 offset.
    pub fn line_of(&self, offset: usize) -> usize {
        self.with_starts(|starts| starts.partition_point(|&start| start <= offset).saturating_sub(1)).unwrap_or(0)
    }

    fn update_thickness(&self) {
        let lines = self.with_starts(|starts| starts.len()).unwrap_or(1);
        let digits = lines.to_string().len().max(2);
        if self.ivars().digits.replace(digits) != digits {
            let char_w = gfx::measure("0", gfx::Font::Code12).max(6.0);
            self.setRuleThickness((digits as f64 * char_w + 30.0).ceil());
        }
    }

    fn draw_visible_lines(&self) {
        let Some(text) = self.text() else { return };
        // Both objects are owned by the attached NSTextView and confined to the main thread.
        let (Some(layout), Some(container)) = (unsafe { (text.layoutManager(), text.textContainer()) }) else { return };
        let len = text.string().length();
        let caret = text.selectedRange().location.min(len);
        let (_, normal, current) = self.ivars().colors.get();
        let font = gfx::font(gfx::Font::Code12);
        let thickness = self.ruleThickness();
        let index = self.ivars().starts.borrow().is_some() || len <= MAX_INDEXED_UNITS;
        if !index {
            return;
        }
        self.with_starts(|starts| {
            let caret_line = starts.partition_point(|&start| start <= caret).saturating_sub(1);
            let origin = text.textContainerOrigin();
            let viewport = text.visibleRect();
            let bounds = NSRect::new(
                NSPoint::new(0.0, (viewport.origin.y - origin.y).max(0.0)),
                NSSize::new(text.bounds().size.width.max(1.0), viewport.size.height),
            );
            let glyphs = layout.glyphRangeForBoundingRect_inTextContainer(bounds, &container);
            let first_char = if glyphs.length == 0 { len } else { layout.characterIndexForGlyphAtIndex(glyphs.location) };
            let first_line = starts.partition_point(|&start| start <= first_char).saturating_sub(1);
            let keys = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName] };
            let normal_color = color(normal);
            let current_color = color(current);
            for (line, &start) in starts.iter().enumerate().skip(first_line) {
                let fragment = if start >= len {
                    layout.extraLineFragmentRect()
                } else {
                    let glyph = layout.glyphIndexForCharacterAtIndex(start);
                    // A null effective-range pointer requests just the rectangle.
                    unsafe { layout.lineFragmentRectForGlyphAtIndex_effectiveRange(glyph, std::ptr::null_mut()) }
                };
                let y = fragment.origin.y + origin.y;
                if y > viewport.origin.y + viewport.size.height {
                    break;
                }
                if fragment.size.height <= 0.0 {
                    continue;
                }
                let objects: [&objc2::runtime::AnyObject; 2] =
                    [&font, if line == caret_line { &current_color } else { &normal_color }];
                let attrs = NSDictionary::from_slices(&keys, &objects);
                let number = NSString::from_str(&(line + 1).to_string());
                let size = unsafe { number.sizeWithAttributes(Some(&attrs)) };
                // The first visual row of the line: wrapped lines keep a single number.
                let row_h = gfx::line_height().min(fragment.size.height);
                let mid = self.convertPoint_fromView(NSPoint::new(0.0, y + row_h / 2.0), Some(&text)).y;
                let point = NSPoint::new(thickness - 20.0 - size.width, (mid - size.height / 2.0).round());
                unsafe { number.drawAtPoint_withAttributes(point, Some(&attrs)) };
            }
        });
    }
}
