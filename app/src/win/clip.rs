//! Copy, cut and paste in the editor: whole lines without a selection, colours for other programs,
//! pictures into Markdown, and moving the selection with the mouse.

use super::app::App;
use super::sys::{self, Clip};
use crate::model::editor::{Document, EditKind, smart::Lang};
use crate::model::highlight::Highlights;
use crate::theme::Theme;
use std::cell::RefCell;
use std::path::{Path, PathBuf};

/// More than this is copied without colours.
const RICH_MAX: usize = 200_000;

thread_local! {
    /// The text last copied as whole lines, without a selection.
    static LINES: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The characters `a..b` as HTML in the colours of the editor.
pub(super) fn html(d: &Document, hl: &Highlights, a: usize, b: usize, t: &Theme, font: &str, size: f32) -> String {
    let rgb = |c: u32| format!("#{:06x}", c >> 8);
    let mut out = format!("<pre style=\"background:{};color:{};font-family:'{}',monospace;font-size:{size}px\">", rgb(t.island), rgb(t.fg_editor), font.replace(['\'', '"', '<'], ""));
    for line in d.rope.char_to_line(a)..=d.rope.char_to_line(b) {
        let start = d.rope.line_to_char(line);
        let chars: Vec<char> = d.rope.line(line).chars().filter(|c| *c != '\r').collect();
        let (from, to) = (a.saturating_sub(start).min(chars.len()), (b - start).min(chars.len()));
        let mut colors = vec![None; chars.len()];
        for s in hl.lines.get(line).into_iter().flatten() {
            for c in colors.iter_mut().take(s.end as usize).skip(s.start as usize) { *c = Some(t.syntax(s.kind)); }
        }
        let mut i = from;
        while i < to {
            let mut e = i + 1;
            while e < to && colors[e] == colors[i] { e += 1; }
            let text = escape(&chars[i..e].iter().collect::<String>());
            match colors[i] {
                Some(c) if !text.trim().is_empty() => out.push_str(&format!("<span style=\"color:{}\">{text}</span>", rgb(c))),
                _ => out.push_str(&text),
            }
            i = e;
        }
    }
    out + "</pre>"
}

/// The path of a picture as Markdown writes it.
fn link(from: &Path, to: &Path) -> String {
    let rel = to.strip_prefix(from).unwrap_or(to).to_string_lossy().replace('\\', "/");
    let alt = to.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if rel.contains([' ', '(', ')']) { format!("![{alt}](<{rel}>)") } else { format!("![{alt}]({rel})") }
}

fn picture(p: &Path) -> bool {
    p.extension().is_some_and(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "avif"))
}

/// A free name in `dir`.
fn free(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut p = dir.join(format!("{stem}.{ext}"));
    let mut n = 1;
    while p.exists() {
        p = dir.join(format!("{stem}-{n}.{ext}"));
        n += 1;
    }
    p
}

impl App {
    /// Text size of the editors until Osiris restarts or the size is reset.
    pub(super) fn font_by(&mut self, step: f32) {
        let family = crate::state::get("editor.font").unwrap_or_else(|| "JetBrains Mono".into());
        let old = self.gfx.code_size;
        self.gfx.set_code_font(&family, old + step, self.gfx.line_h / old);
        self.ensure_caret_visible();
    }

    /// Ctrl and the wheel.
    pub(super) fn wheel_zoom(&mut self, up: f32) {
        if up != 0.0 { self.font_by(up.signum()); }
    }

    fn clip_put(&mut self, text: String, lines: bool) {
        sys::clipboard_set(self.hwnd, &text);
        LINES.with(|l| *l.borrow_mut() = lines.then(|| text.clone()));
        if !text.is_empty() && text.len() <= 65536 {
            self.clip_history.retain(|s| s != &text);
            self.clip_history.push_front(text);
            self.clip_history.truncate(20);
        }
    }

    /// Ctrl+C and Ctrl+X in the editor.
    pub fn clip_copy(&mut self, cut: bool) {
        let opt = crate::state::options();
        let o = &opt.editor.smart_keys;
        let theme = self.theme;
        let Some(od) = self.docs.get(self.active).filter(|d| d.page.is_none()) else { return };
        let d = &od.doc;
        if d.all_carets().iter().any(|c| c.caret != c.anchor) {
            let text = if d.has_carets() { d.selections_text() } else { d.selected_text() };
            let (a, b) = d.selection();
            let rich = (opt.editor.general.rich_text_copy && !d.has_carets() && b - a <= RICH_MAX)
                .then(|| html(d, &od.hl, a, b, &theme, &opt.editor.font_family, opt.editor.font_size));
            self.clip_put(text, false);
            if let Some(h) = rich { sys::clipboard_add_html(self.hwnd, &h); }
            if cut && let Some(od) = self.doc_mut() {
                od.doc.for_each_caret(|d, _| if d.has_selection() { d.insert("", EditKind::Other) });
            }
            return;
        }
        if !o.copy_line_when_no_selection { return; }
        let mut lines: Vec<usize> = d.all_carets().iter().map(|c| d.line_col(c.caret).0).collect();
        lines.sort_unstable();
        lines.dedup();
        let text: String = lines.iter().map(|l| d.line_text(*l) + "\n").collect();
        let one = !d.has_carets();
        self.clip_put(text, true);
        let Some(od) = self.doc_mut() else { return };
        let d = &mut od.doc;
        if cut {
            d.delete_lines();
        } else if o.select_copied_line && one {
            d.select_line_at(lines[0]);
            // The caret stays on the line, which is where the next paste goes.
            if d.caret > d.anchor { std::mem::swap(&mut d.caret, &mut d.anchor); }
        }
    }

    /// Ctrl+V; `plain` puts the text in exactly as it is.
    pub fn clip_paste(&mut self, plain: bool) {
        if !plain && self.paste_picture() { return; }
        let Some(text) = sys::clipboard_get(self.hwnd).filter(|t| !t.is_empty()) else { return };
        let line = LINES.with(|l| l.borrow().as_deref() == Some(&text));
        let Some(od) = self.docs.get_mut(self.active).filter(|d| d.page.is_none()) else { return };
        if plain {
            let text = text.replace("\r\n", "\n");
            od.doc.for_each_caret(|d, _| d.insert(&text, EditKind::Other));
        } else {
            let lang = Lang::new(&od.lang);
            od.doc.paste_text(&text, line, &lang);
            self.imports_pasted(&text);
        }
        self.ensure_caret_visible();
    }

    /// A picture on the clipboard goes into a file beside the Markdown file, and its link into the text.
    fn paste_picture(&mut self) -> bool {
        let Some(path) = self.doc().filter(|d| d.lang.0 == "markdown" && !d.doc.locked).and_then(|d| d.doc.path.clone()) else { return false };
        let Some(dir) = path.parent().map(Path::to_path_buf) else { return false };
        let opt = crate::state::options();
        let o = &opt.editor.general;
        let folder = dir.join(o.markdown_image_folder.trim());
        let name = || {
            let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
            let stamp = format!("{:04}{:02}{:02}-{:02}{:02}{:02}", st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond);
            let n = o.markdown_image_name_pattern.replace("{timestamp}", &stamp);
            let n: String = n.chars().map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') { '-' } else { c }).collect();
            if n.trim().is_empty() { format!("image-{stamp}") } else { n.trim().to_owned() }
        };
        let made = match sys::clipboard_media(self.hwnd) {
            Some(Clip::Png(data)) => std::fs::create_dir_all(&folder).and_then(|_| {
                let to = free(&folder, &name(), "png");
                std::fs::write(&to, data).map(|_| vec![to])
            }),
            Some(Clip::Files(files)) if !files.is_empty() && files.iter().all(|f| picture(f)) => files.iter().map(|f| {
                if f.starts_with(&dir) { return Ok(f.clone()); }
                std::fs::create_dir_all(&folder)?;
                let stem = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let to = free(&folder, &stem, &f.extension().unwrap_or_default().to_string_lossy());
                std::fs::copy(f, &to).map(|_| to)
            }).collect(),
            _ => return false,
        };
        match made {
            Ok(files) => {
                let text = files.iter().map(|f| link(&dir, f)).collect::<Vec<_>>().join("\n");
                if let Some(od) = self.doc_mut() { od.doc.insert(&text, EditKind::Other); }
                self.ensure_caret_visible();
            }
            Err(e) => self.flash(format!("Could not save the picture: {e}")),
        }
        true
    }

    /// Whether a press at `p` takes hold of the selected text.
    pub(super) fn text_grab(&self, p: usize) -> bool {
        let opt = crate::state::options();
        opt.editor.general.drag_and_drop && self.doc().is_some_and(|d| {
            let (a, b) = d.doc.selection();
            !d.doc.locked && !d.doc.has_carets() && a < b && (a..b).contains(&p)
        })
    }

    /// Drops the selected text at `to`, or only puts the caret there after a plain click.
    pub(super) fn text_drop(&mut self, to: usize, moved: bool, copy: bool) {
        let Some(od) = self.doc_mut() else { return };
        let d = &mut od.doc;
        let (a, b) = d.selection();
        if !moved {
            (d.caret, d.anchor, d.goal_col) = (to, to, None);
            return;
        }
        if (a..=b).contains(&to) { return; }
        let text = d.selected_text();
        let n = b - a;
        let put = (to, to, text);
        let gone = (a, b, String::new());
        if copy { d.replace_ranges(&[put]) } else if to < a { d.replace_ranges(&[put, gone]) } else { d.replace_ranges(&[gone, put]) }
        let at = if !copy && to > b { to - n } else { to };
        (d.anchor, d.caret, d.goal_col) = (at, at + n, None);
        self.after_edit();
        self.rehighlight();
        self.mark_edit();
        self.ensure_caret_visible();
    }
}

#[cfg(test)]
#[path = "clip_tests.rs"]
mod tests;
