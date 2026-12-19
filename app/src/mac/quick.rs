//! Go to File / Recent Files: the Search Everywhere popup of the Windows workbench, painted in
//! the overlay view above the editors. The query is a borderless NSTextField so typing,
//! input methods and the field editor are native; the list is painted.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    sync::mpsc,
};

use objc2::{DefinedClass, MainThreadOnly, rc::Retained, runtime::ProtocolObject};
use objc2_app_kit::*;
use objc2_foundation::{NSAttributedString, NSDictionary, NSSize, NSString};

use super::{
    Controller,
    gfx::{self, Align, Font, R},
    paint::{Hit, RADIUS, ROW_H},
    view::TITLE_H,
};
use crate::{icons, model::fuzzy_score};

const ROWS_MAX: usize = 14;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Files,
    Recent,
}

const TABS: [(&str, Mode); 2] = [("Files", Mode::Files), ("Recent Files", Mode::Recent)];

pub(super) struct Entry {
    pub path: PathBuf,
    name: String,
    search_path: String,
}

/// The project's file list, indexed on a background thread.
#[derive(Default)]
pub(super) struct Index {
    root: RefCell<Option<PathBuf>>,
    files: RefCell<Vec<Entry>>,
    job: RefCell<Option<mpsc::Receiver<Vec<Entry>>>>,
}

impl Index {
    pub fn busy(&self) -> bool {
        self.job.borrow().is_some()
    }
}

pub(super) struct Popup {
    mode: Mode,
    field: Retained<NSTextField>,
    /// Paths of the visible results, best first.
    results: Vec<PathBuf>,
    selected: usize,
    scroll: usize,
    rect: Cell<R>,
}

impl Popup {
    pub fn field(&self) -> Retained<NSTextField> {
        self.field.clone()
    }
}

impl Controller {
    pub(super) fn show_quick_open(&self, mode: Mode) {
        let root = self.ivars().root.borrow().as_ref().map(|root| root.path.clone());
        if mode == Mode::Files {
            let Some(root) = root else {
                if let Some(path) = self.choose_path(false, true) {
                    self.open_path(path);
                }
                return;
            };
            self.index_project(root);
        }
        if let Some(popup) = self.ivars().quick.borrow_mut().as_mut() {
            popup.mode = mode;
            popup.selected = 0;
            popup.scroll = 0;
        }
        if self.ivars().quick.borrow().is_none() {
            let field = self.query_field();
            self.ivars().quick.replace(Some(Popup {
                mode,
                field,
                results: Vec::new(),
                selected: 0,
                scroll: 0,
                rect: Cell::new(R::default()),
            }));
        }
        let ui = self.ui();
        if !super::view::has_superview(&ui.overlay) {
            ui.overlay.setFrame(ui.chrome.bounds());
            ui.chrome.addSubview(&ui.overlay);
        }
        let field = self.ivars().quick.borrow().as_ref().map(|popup| popup.field.clone());
        if let Some(field) = field {
            if !super::view::has_superview(&field) {
                ui.overlay.addSubview(&field);
            }
            field.setStringValue(&NSString::from_str(""));
            self.set_placeholder(&field, mode);
            self.filter_quick_open();
            self.layout_quick_field();
            ui.window.makeFirstResponder(Some(&*field));
        }
        ui.overlay.setNeedsDisplay(true);
    }

    fn query_field(&self) -> Retained<NSTextField> {
        let t = self.theme();
        let field = NSTextField::initWithFrame(NSTextField::alloc(self.mtm()), R::new(0.0, 0.0, 400.0, 22.0).ns());
        field.setBezeled(false);
        field.setBordered(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(NSFocusRingType::None);
        field.setFont(Some(&gfx::font(Font::Ui15)));
        field.setTextColor(Some(&gfx::color(t.fg_strong)));
        field.setUsesSingleLineMode(true);
        if let Some(cell) = field.cell() {
            cell.setScrollable(true);
            cell.setWraps(false);
        }
        unsafe { field.setDelegate(Some(ProtocolObject::from_ref(self))) };
        field
    }

    fn set_placeholder(&self, field: &NSTextField, mode: Mode) {
        let t = self.theme();
        let text = match mode {
            Mode::Files => "Search files · ↩ to open",
            Mode::Recent => "Search recent files",
        };
        let font = gfx::font(Font::Ui15);
        let color = gfx::color(t.fg_faint);
        let objects: [&objc2::runtime::AnyObject; 2] = [&font, &color];
        let keys = unsafe { [NSFontAttributeName, NSForegroundColorAttributeName] };
        let attrs = NSDictionary::from_slices(&keys, &objects);
        let placeholder = unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(text), &attrs) };
        field.setPlaceholderAttributedString(Some(&placeholder));
        field.setTextColor(Some(&gfx::color(t.fg_strong)));
    }

    fn popup_rect(&self) -> R {
        let size = self.ui().chrome.bounds().size;
        let (w, h) = (size.width, size.height);
        let pw = 670.0f64.min(w - 40.0);
        let n = self.ivars().quick.borrow().as_ref().map(|p| p.results.len().min(ROWS_MAX)).unwrap_or(0);
        let ph = 32.0 + 44.0 + 1.0 + n.max(1) as f64 * ROW_H + 8.0;
        R::new(((w - pw) / 2.0).round(), (TITLE_H + h * 0.1).round(), pw, ph)
    }

    pub(super) fn layout_quick_field(&self) {
        let field = self.ivars().quick.borrow().as_ref().map(|popup| popup.field.clone());
        let Some(field) = field else { return };
        let r = self.popup_rect();
        let input = R::new(r.x + 40.0, r.y + 32.0, r.w - 52.0, 44.0);
        let height = field.fittingSize().height.max(20.0);
        field.setFrame(R::new(input.x, input.y + ((input.h - height) / 2.0).round(), input.w, height).ns());
        let ui = self.ui();
        if super::view::has_superview(&ui.overlay) {
            ui.overlay.setFrame(ui.chrome.bounds());
            ui.overlay.setNeedsDisplay(true);
        }
    }

    fn index_project(&self, root: PathBuf) {
        let index = &self.ivars().quick_index;
        let changed = index.root.borrow().as_ref() != Some(&root);
        if changed {
            index.root.replace(Some(root.clone()));
            index.files.borrow_mut().clear();
        }
        // Re-scan on each open so new files show up; results stay visible meanwhile.
        if index.job.borrow().is_none() {
            let (sender, receiver) = mpsc::channel();
            index.job.replace(Some(receiver));
            let _ = std::thread::Builder::new().name("osiris-file-index".into()).spawn(move || {
                let _ = sender.send(index_files(root));
            });
            self.schedule_pump();
        }
    }

    pub(super) fn update_quick_open(&self) {
        let index = &self.ivars().quick_index;
        let result = index.job.borrow().as_ref().map(mpsc::Receiver::try_recv);
        match result {
            Some(Ok(files)) => {
                index.files.replace(files);
                index.job.take();
                self.filter_quick_open();
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                index.job.take();
                self.filter_quick_open();
            }
            _ => {}
        }
    }

    pub(super) fn filter_quick_open(&self) {
        let Some((mode, query)) = self
            .ivars()
            .quick
            .borrow()
            .as_ref()
            .map(|popup| (popup.mode, popup.field.stringValue().to_string().trim().to_lowercase()))
        else {
            return;
        };
        let query: Vec<char> = query.chars().collect();
        let results: Vec<PathBuf> = match mode {
            Mode::Files => {
                let files = self.ivars().quick_index.files.borrow();
                let mut ranked: Vec<_> = files
                    .iter()
                    .enumerate()
                    .filter_map(|(index, file)| {
                        if query.is_empty() {
                            return Some((0, index));
                        }
                        fuzzy_score(&file.name, &query)
                            .map(|score| score + 300)
                            .or_else(|| fuzzy_score(&file.search_path, &query))
                            .map(|score| (score, index))
                    })
                    .collect();
                if query.is_empty() {
                    // Recently opened first, as JetBrains does for an empty query.
                    let recent = self.ivars().recent_files.borrow();
                    ranked.sort_by_key(|&(_, index)| recent.iter().position(|p| *p == files[index].path).unwrap_or(usize::MAX));
                } else {
                    ranked.sort_unstable_by_key(|&(score, index)| (std::cmp::Reverse(score), index));
                }
                ranked.into_iter().take(200).map(|(_, index)| files[index].path.clone()).collect()
            }
            Mode::Recent => {
                let recent = self.ivars().recent_files.borrow();
                let active = self.active_editor().map(|editor| editor.path.clone());
                recent
                    .iter()
                    // The current file is listed last, so ↩ switches to the previous one.
                    .filter(|path| Some(*path) != active.as_ref() || recent.len() == 1)
                    .chain(active.iter().filter(|_| recent.len() > 1))
                    .filter(|path| {
                        let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                        query.is_empty() || fuzzy_score(&name, &query).is_some()
                    })
                    .cloned()
                    .collect()
            }
        };
        if let Some(popup) = self.ivars().quick.borrow_mut().as_mut() {
            popup.results = results;
            popup.selected = 0;
            popup.scroll = 0;
        }
        self.layout_quick_field();
    }

    pub(super) fn move_quick_selection(&self, delta: isize) -> bool {
        let mut quick = self.ivars().quick.borrow_mut();
        let Some(popup) = quick.as_mut() else { return false };
        let count = popup.results.len() as isize;
        if count > 0 {
            let selected = (popup.selected as isize + delta).rem_euclid(count) as usize;
            popup.selected = selected;
            if selected < popup.scroll {
                popup.scroll = selected;
            } else if selected >= popup.scroll + ROWS_MAX {
                popup.scroll = selected + 1 - ROWS_MAX;
            }
        }
        drop(quick);
        self.ui().overlay.setNeedsDisplay(true);
        true
    }

    pub(super) fn next_quick_tab(&self) {
        let mode = self.ivars().quick.borrow().as_ref().map(|popup| popup.mode);
        let next = if mode == Some(Mode::Files) { Mode::Recent } else { Mode::Files };
        self.show_quick_open(next);
    }

    pub(super) fn dismiss_quick_open(&self) {
        let Some(popup) = self.ivars().quick.take() else { return };
        popup.field.removeFromSuperview();
        let ui = self.ui();
        ui.overlay.removeFromSuperview();
        ui.overlay.setToolTip(None);
        self.ivars().overlay_hits.borrow_mut().clear();
        match self.active_editor() {
            Some(editor) => ui.window.makeFirstResponder(Some(&*editor.view)),
            None => ui.window.makeFirstResponder(Some(&*ui.chrome)),
        };
        self.repaint();
    }

    pub(super) fn open_quick_match(&self, index: Option<usize>) {
        let path = self.ivars().quick.borrow().as_ref().and_then(|popup| popup.results.get(index.unwrap_or(popup.selected)).cloned());
        if let Some(path) = path {
            self.dismiss_quick_open();
            self.open_path(path);
        }
    }

    pub(super) fn quick_mouse_down(&self, p: (f64, f64), clicks: isize) {
        let hit = self.ivars().overlay_hits.borrow().iter().rev().find(|(r, _)| r.contains(p.0, p.1)).map(|(_, h)| *h);
        match hit {
            Some(Hit::PopupRow(i)) => {
                if let Some(popup) = self.ivars().quick.borrow_mut().as_mut() {
                    popup.selected = i;
                }
                self.ui().overlay.setNeedsDisplay(true);
                if clicks >= 1 {
                    self.open_quick_match(Some(i));
                }
            }
            Some(Hit::PopupTab(i)) => self.show_quick_open(TABS[i].1),
            Some(Hit::Popup) => {
                let field = self.ivars().quick.borrow().as_ref().map(|popup| popup.field.clone());
                if let Some(field) = field {
                    self.ui().window.makeFirstResponder(Some(&*field));
                }
            }
            _ => self.dismiss_quick_open(),
        }
    }

    pub(super) fn quick_scroll(&self, dy: f64) {
        let mut quick = self.ivars().quick.borrow_mut();
        let Some(popup) = quick.as_mut() else { return };
        let max = popup.results.len().saturating_sub(ROWS_MAX);
        let steps = (dy / ROW_H).round() as isize;
        if steps != 0 {
            popup.scroll = (popup.scroll as isize - steps).clamp(0, max as isize) as usize;
            drop(quick);
            self.ui().overlay.setNeedsDisplay(true);
        }
    }

    pub(super) fn paint_overlay(&self, _: NSSize) {
        let t = self.theme();
        let mut hits = Vec::new();
        let r = self.popup_rect();
        let quick = self.ivars().quick.borrow();
        let Some(popup) = quick.as_ref() else { return };
        popup.rect.set(r);
        hits.push((R::new(0.0, 0.0, 1e6, 1e6), Hit::Backdrop));
        // Soft popup shadow.
        for i in 1..=6 {
            let s = i as f64 * 2.0;
            gfx::fill_round(R::new(r.x - s / 2.0, r.y - s / 4.0 + 3.0, r.w + s, r.h + s), RADIUS + s / 2.0, 0x0000000c);
        }
        gfx::fill_round(r, RADIUS, t.popup);
        gfx::stroke_round(r, RADIUS, t.border_popup, 1.0);
        hits.push((r, Hit::Popup));
        let mut left = r.x + 10.0;
        for (i, (label, mode)) in TABS.iter().enumerate() {
            let tw = gfx::measure(label, Font::Ui13) + 22.0;
            let tr = R::new(left, r.y, tw, 32.0);
            let selected = *mode == popup.mode;
            gfx::text(label, tr, Font::Ui13, if selected { t.fg_strong } else { t.fg_muted }, Align::Center);
            if selected {
                gfx::fill(R::new(left, r.y + 30.0, tw, 2.0), t.accent);
            }
            hits.push((tr, Hit::PopupTab(i)));
            left += tw;
        }
        let hint = "Tab to switch";
        let hw = gfx::measure(hint, Font::Ui12);
        gfx::text(hint, R::new(r.r() - hw - 14.0, r.y, hw + 2.0, 32.0), Font::Ui12, t.fg_faint, Align::Left);
        let y = r.y + 32.0;
        gfx::icon(icons::SEARCH, t.dark, r.x + 12.0, y + 12.0, 20.0);
        gfx::fill(R::new(r.x, y + 44.0, r.w, 1.0), t.border_popup);
        if popup.results.is_empty() {
            let message = match popup.mode {
                Mode::Files if self.ivars().quick_index.busy() => "Indexing…",
                Mode::Recent if self.ivars().recent_files.borrow().is_empty() => "No recent files",
                _ => "Nothing found",
            };
            gfx::text(message, R::new(r.x, y + 49.0, r.w, ROW_H), Font::Ui13, t.fg_muted, Align::Center);
        }
        let root = self.ivars().root.borrow().as_ref().map(|root| root.path.clone());
        for (i, path) in popup.results.iter().enumerate().skip(popup.scroll).take(ROWS_MAX) {
            let ry = y + 45.0 + 4.0 + (i - popup.scroll) as f64 * ROW_H;
            let rr = R::new(r.x + 6.0, ry, r.w - 12.0, ROW_H);
            if i == popup.selected {
                gfx::fill_round(rr, 4.0, t.tree_selected);
            } else if self.ivars().hover.get() == Some(Hit::PopupRow(i)) {
                gfx::fill_round(rr, 4.0, t.tree_hover);
            }
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            gfx::icon(icons::for_file(&name), t.dark, r.x + 14.0, ry + 4.0, 16.0);
            let nw = gfx::measure(&name, Font::Ui13);
            gfx::text(&name, R::new(r.x + 36.0, ry, nw + 2.0, ROW_H), Font::Ui13, t.fg_strong, Align::Left);
            let rel = root
                .as_ref()
                .and_then(|root| path.parent().and_then(|parent| parent.strip_prefix(root).ok()))
                .map(|rel| rel.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.parent().map(super::paint::tilde).unwrap_or_default());
            let px = r.x + 36.0 + nw + 8.0;
            gfx::text(&rel, R::new(px, ry, (r.r() - 12.0 - px).max(0.0), ROW_H), Font::Ui13, t.fg_muted, Align::Left);
            hits.push((rr, Hit::PopupRow(i)));
        }
        drop(quick);
        self.ivars().overlay_hits.replace(hits);
    }
}

fn index_files(root: PathBuf) -> Vec<Entry> {
    const MAX_FILES: usize = 50_000;
    let walker = ignore::WalkBuilder::new(&root)
        .hidden(false)
        .max_depth(Some(30))
        .filter_entry(|entry| {
            !entry.file_type().is_some_and(|kind| kind.is_dir())
                || entry.depth() == 0
                || !matches!(
                    entry.file_name().to_str(),
                    Some(".git" | ".hg" | ".svn" | ".osiris" | ".idea" | ".venv" | "node_modules" | "target" | "__pycache__")
                )
        })
        .build();
    let mut entries: Vec<_> = walker
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .take(MAX_FILES)
        .map(|entry| {
            let display = entry.path().strip_prefix(&root).unwrap_or(entry.path()).to_string_lossy().into_owned();
            Entry { name: entry.file_name().to_string_lossy().to_lowercase(), search_path: display.to_lowercase(), path: entry.into_path() }
        })
        .collect();
    entries.sort_unstable_by(|a, b| a.name.cmp(&b.name).then_with(|| a.search_path.cmp(&b.search_path)));
    entries
}
