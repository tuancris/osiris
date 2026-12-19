//! One open file: a native NSTextView (input methods, undo, accessibility, find bar) styled as
//! the Islands editor — JetBrains Mono, 22px lines, the theme's syntax colours, current-line
//! highlight and a line-number gutter.

use std::{
    cell::{Cell, RefCell},
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, runtime::AnyObject};
use objc2_app_kit::*;
use objc2_foundation::{NSDictionary, NSNumber, NSPoint, NSRange, NSRect, NSSize, NSString};

use super::gfx::{self, color};
use crate::theme::Theme;

const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
pub(super) const MAX_HIGHLIGHT_UNITS: usize = 180_000;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum LineEnding {
    Lf,
    Crlf,
    Cr,
}

type Stamp = (SystemTime, u64);

#[derive(Default)]
pub(super) struct CodeViewState {
    /// Paints the current line; the console view has none.
    current_line: Cell<Option<u32>>,
    last_line_rect: Cell<Option<NSRect>>,
}

define_class!(
    #[unsafe(super(NSTextView, NSText, NSView, NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OsirisCodeView"]
    #[ivars = CodeViewState]
    pub(super) struct CodeView;

    impl CodeView {
        #[unsafe(method(drawViewBackgroundInRect:))]
        fn draw_background(&self, rect: NSRect) {
            let _: () = unsafe { msg_send![super(self), drawViewBackgroundInRect: rect] };
            if let Some(c) = self.ivars().current_line.get()
                && let Some(line) = self.caret_line_rect()
            {
                gfx::color((c << 8) | 0xff).setFill();
                NSBezierPath::fillRect(line);
            }
        }
    }
);

impl CodeView {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(CodeViewState::default());
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    /// The full-width rectangle of the caret's line, or `None` with a selection.
    fn caret_line_rect(&self) -> Option<NSRect> {
        let selection = self.selectedRange();
        if selection.length != 0 {
            return None;
        }
        let (layout, _) = unsafe { (self.layoutManager()?, self.textContainer()?) };
        let len = self.string().length();
        let origin = self.textContainerOrigin();
        let mut rect = if selection.location >= len && (len == 0 || self.string().characterAtIndex(len - 1) == b'\n' as u16) {
            layout.extraLineFragmentRect()
        } else {
            let glyph = layout.glyphIndexForCharacterAtIndex(selection.location.min(len.saturating_sub(1)));
            unsafe { layout.lineFragmentRectForGlyphAtIndex_effectiveRange(glyph, std::ptr::null_mut()) }
        };
        if rect.size.height <= 0.0 {
            return None;
        }
        rect.origin.x = 0.0;
        rect.origin.y += origin.y;
        rect.size.width = self.bounds().size.width;
        Some(rect)
    }

    /// Repaints the old and new current line after the caret moves.
    pub fn caret_moved(&self) {
        if self.ivars().current_line.get().is_none() {
            return;
        }
        let new = self.caret_line_rect();
        if let Some(old) = self.ivars().last_line_rect.replace(new) {
            self.setNeedsDisplayInRect(old);
        }
        if let Some(new) = new {
            self.setNeedsDisplayInRect(new);
        }
    }
}

pub(super) struct Editor {
    pub path: PathBuf,
    pub scroll: Retained<NSScrollView>,
    pub view: Retained<CodeView>,
    pub ruler: Retained<super::gutter::LineNumbers>,
    pub dirty: Cell<bool>,
    pub revision: Cell<u64>,
    pub highlighted_revision: Cell<u64>,
    pub language: RefCell<String>,
    bom: bool,
    pub endings: LineEnding,
    saved_stamp: Cell<Stamp>,
}

impl Editor {
    pub fn open(path: PathBuf, theme: &Theme, mtm: MainThreadMarker) -> io::Result<Self> {
        let file = File::open(&path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Choose a regular file."));
        }
        let stamp = (metadata.modified()?, metadata.len());
        if metadata.len() > MAX_FILE_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "Osiris opens files up to 20 MiB."));
        }
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
        let text = String::from_utf8(bytes)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Choose a UTF-8 text file."))?;
        if text.contains('\0') {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "This looks like a binary file."));
        }
        let bom = text.starts_with('\u{feff}');
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let endings = if text.contains("\r\n") {
            LineEnding::Crlf
        } else if text.contains('\r') {
            LineEnding::Cr
        } else {
            LineEnding::Lf
        };
        let normalized = match endings {
            LineEnding::Lf => std::borrow::Cow::Borrowed(text),
            LineEnding::Crlf => text.replace("\r\n", "\n").into(),
            LineEnding::Cr => text.replace('\r', "\n").into(),
        };
        let (scroll, view) = code_view(mtm, true, theme);
        view.setString(&NSString::from_str(&normalized));
        style_text(&view, theme, true);
        let ruler = super::gutter::LineNumbers::attach(&scroll, &view, theme);
        view.setSelectedRange(NSRange::new(0, 0));
        Ok(Self {
            path,
            scroll,
            view,
            ruler,
            dirty: Cell::new(false),
            revision: Cell::new(1),
            highlighted_revision: Cell::new(0),
            language: RefCell::new(String::new()),
            bom,
            endings,
            saved_stamp: Cell::new(stamp),
        })
    }

    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or(self.path.as_os_str()).to_string_lossy().into_owned()
    }

    pub fn has_external_change(&self) -> bool {
        stamp(&self.path).ok() != Some(self.saved_stamp.get())
    }

    pub fn save(&self, overwrite: bool) -> io::Result<()> {
        let parent = self.path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let text = self.view.string().to_string();
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let encoded = match self.endings {
            LineEnding::Lf => normalized,
            LineEnding::Crlf => normalized.replace('\n', "\r\n"),
            LineEnding::Cr => normalized.replace('\n', "\r"),
        };
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        if self.bom {
            file.write_all(b"\xEF\xBB\xBF")?;
        }
        file.write_all(encoded.as_bytes())?;
        if let Ok(metadata) = fs::metadata(&self.path) {
            file.as_file().set_permissions(metadata.permissions())?;
        }
        file.as_file().sync_all()?;
        if !overwrite && self.has_external_change() {
            return Err(io::Error::other("The file changed on disk. Review the update before saving."));
        }
        // Rename only after writing the complete document. The source file survives a failed save.
        let saved = file.persist(&self.path)?;
        let metadata = saved.metadata()?;
        self.saved_stamp.set((metadata.modified()?, metadata.len()));
        self.dirty.set(false);
        Ok(())
    }

    pub fn encoding(&self) -> &'static str {
        if self.bom { "UTF-8 BOM" } else { "UTF-8" }
    }

    pub fn line_separator(&self) -> &'static str {
        match self.endings {
            LineEnding::Lf => "LF",
            LineEnding::Crlf => "CRLF",
            LineEnding::Cr => "CR",
        }
    }

    /// 1-based line and column of the caret, and the selection length in characters.
    pub fn caret(&self) -> (usize, usize, usize) {
        let text = self.view.string();
        let selection = self.view.selectedRange();
        let caret = selection.location.min(text.length());
        let line_range = text.lineRangeForRange(NSRange::new(caret, 0));
        let line = self.ruler.line_of(caret) + 1;
        (line, caret - line_range.location + 1, selection.length)
    }

    pub fn apply_theme(&self, theme: &Theme) {
        style_view(&self.view, &self.scroll, theme, true);
        style_text(&self.view, theme, true);
        self.ruler.set_theme(theme);
        self.highlighted_revision.set(0);
    }
}

fn stamp(path: &Path) -> io::Result<Stamp> {
    let metadata = fs::metadata(path)?;
    Ok((metadata.modified()?, metadata.len()))
}

/// A scrolling code view; `editable` false makes the read-only console.
pub(super) fn code_view(mtm: MainThreadMarker, editable: bool, theme: &Theme) -> (Retained<NSScrollView>, Retained<CodeView>) {
    let frame = NSRect::new(NSPoint::ZERO, NSSize::new(700.0, 450.0));
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame);
    scroll.setHasVerticalScroller(true);
    scroll.setHasHorizontalScroller(true);
    scroll.setAutohidesScrollers(true);
    scroll.setBorderType(NSBorderType::NoBorder);
    scroll.setScrollerStyle(NSScrollerStyle::Overlay);

    let view = CodeView::new(mtm, frame);
    view.setMinSize(NSSize::new(0.0, 0.0));
    view.setMaxSize(NSSize::new(10_000_000.0, 10_000_000.0));
    view.setVerticallyResizable(true);
    view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    view.setTextContainerInset(NSSize::new(4.0, 6.0));
    // Code scrolls horizontally like the Windows editor; console output wraps.
    let wrap = !editable;
    view.setHorizontallyResizable(!wrap);
    if let Some(container) = unsafe { view.textContainer() } {
        container.setWidthTracksTextView(wrap);
        if !wrap {
            container.setContainerSize(NSSize::new(10_000_000.0, 10_000_000.0));
        }
        container.setLineFragmentPadding(4.0);
    }
    if let Some(layout) = unsafe { view.layoutManager() } {
        layout.setAllowsNonContiguousLayout(true);
    }
    view.setRichText(false);
    view.setImportsGraphics(false);
    view.setEditable(editable);
    view.setSelectable(true);
    view.setAllowsUndo(editable);
    view.setUsesFontPanel(false);
    view.setUsesFindBar(true);
    view.setIncrementalSearchingEnabled(true);
    view.setSmartInsertDeleteEnabled(false);
    view.setAutomaticQuoteSubstitutionEnabled(false);
    view.setAutomaticDashSubstitutionEnabled(false);
    view.setAutomaticTextReplacementEnabled(false);
    view.setAutomaticSpellingCorrectionEnabled(false);
    view.setAutomaticLinkDetectionEnabled(false);
    view.setAutomaticDataDetectionEnabled(false);
    view.setContinuousSpellCheckingEnabled(false);
    view.setGrammarCheckingEnabled(false);
    style_view(&view, &scroll, theme, editable);
    scroll.setDocumentView(Some(&view));
    (scroll, view)
}

fn style_view(view: &CodeView, scroll: &NSScrollView, theme: &Theme, editor: bool) {
    let bg = color(theme.island);
    view.setDrawsBackground(true);
    view.setBackgroundColor(&bg);
    scroll.setDrawsBackground(true);
    scroll.setBackgroundColor(&bg);
    view.setInsertionPointColor(Some(&color(theme.caret)));
    let selection = color(theme.selection);
    let objects: [&AnyObject; 1] = [&selection];
    let keys = unsafe { [NSBackgroundColorAttributeName] };
    // SAFETY: a dictionary of attribute names to AppKit objects, as the setter expects.
    unsafe { view.setSelectedTextAttributes(&NSDictionary::from_slices(&keys, &objects)) };
    view.ivars().current_line.set(editor.then_some(theme.current_line >> 8));
    view.setNeedsDisplay(true);
}

/// Font, line height and colour of the whole text and of what the user types next.
pub(super) fn style_text(view: &NSTextView, theme: &Theme, editor: bool) {
    let font = gfx::font(if editor { gfx::Font::Code } else { gfx::Font::Code12 });
    let line_h = if editor { gfx::line_height() } else { (gfx::line_height() * 0.85).round() };
    let natural = font.ascender() - font.descender();
    let paragraph = NSMutableParagraphStyle::new();
    paragraph.setMinimumLineHeight(line_h);
    paragraph.setMaximumLineHeight(line_h);
    let tab = font.advancementForGlyph(font.glyphWithName(&NSString::from_str("space"))).width
        * crate::state::options().editor.tab_size.clamp(1, 16) as f64;
    if tab > 0.0 {
        paragraph.setDefaultTabInterval(tab);
        paragraph.setTabStops(Some(&objc2_foundation::NSArray::new()));
    }
    let fg = color(if editor { theme.fg_editor } else { theme.fg });
    let offset = NSNumber::new_f64(((line_h - natural) / 2.0).max(0.0).floor());
    let objects: [&AnyObject; 4] = [&font, &fg, &paragraph, &offset];
    let keys = unsafe {
        [NSFontAttributeName, NSForegroundColorAttributeName, NSParagraphStyleAttributeName, NSBaselineOffsetAttributeName]
    };
    let attrs = NSDictionary::from_slices(&keys, &objects);
    view.setFont(Some(&font));
    view.setTextColor(Some(&fg));
    view.setDefaultParagraphStyle(Some(&paragraph));
    unsafe { view.setTypingAttributes(&attrs) };
    if let Some(storage) = unsafe { view.textStorage() } {
        let len = storage.length();
        if len > 0 {
            storage.beginEditing();
            unsafe { storage.setAttributes_range(Some(&attrs), NSRange::new(0, len)) };
            storage.endEditing();
        }
    }
}

pub(super) fn apply_highlights(view: &NSTextView, theme: &Theme, highlights: Option<&ide_language::SyntaxHighlights>) {
    let Some(layout) = (unsafe { view.layoutManager() }) else { return };
    let len = view.string().length();
    let attribute = unsafe { NSForegroundColorAttributeName };
    layout.removeTemporaryAttribute_forCharacterRange(attribute, NSRange::new(0, len));
    let Some(highlights) = highlights else { return };
    let mut colors: Vec<Option<Retained<NSColor>>> = vec![None; theme.syn.len()];
    for token in highlights.data.chunks_exact(3) {
        let (start, end, kind) = (token[0] as usize, token[1] as usize, token[2] as usize);
        if start >= end || end > len {
            continue;
        }
        let Some(kind) = highlights.kinds.get(kind) else { continue };
        let value = theme.syntax(*kind);
        if value == theme.fg_editor {
            continue;
        }
        let slot = *kind as usize;
        let color = colors[slot].get_or_insert_with(|| color(value));
        // Temporary attributes colour the view without touching the text or its undo stack.
        unsafe { layout.addTemporaryAttribute_value_forCharacterRange(attribute, color, NSRange::new(start, end - start)) };
    }
}

/// Colours console lines by stream (stderr red, IDE messages muted).
pub(super) fn apply_console_colors(view: &NSTextView, ranges: &[(usize, usize, u32)]) {
    let Some(layout) = (unsafe { view.layoutManager() }) else { return };
    let len = view.string().length();
    let attribute = unsafe { NSForegroundColorAttributeName };
    layout.removeTemporaryAttribute_forCharacterRange(attribute, NSRange::new(0, len));
    for &(start, end, c) in ranges {
        if start < end && end <= len {
            unsafe { layout.addTemporaryAttribute_value_forCharacterRange(attribute, &color(c), NSRange::new(start, end - start)) };
        }
    }
}

pub(super) fn restyle_console(view: &CodeView, scroll: &NSScrollView, theme: &Theme) {
    style_view(view, scroll, theme, false);
    style_text(view, theme, false);
}
