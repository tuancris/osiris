//! Mouse hover in the editor, as in OpenIDEA's `editor/lsp/hover.ts` and the debugger's value tooltip:
//! resting the pointer on a name shows its documentation from the language server, or while a debug
//! session is paused, the value of the expression under the pointer (`self.env.user`).

use std::path::PathBuf;

use super::app::{App, Hit};
use super::gfx::{Font, R};
use crate::model::lsp::{self, CodeAction, Diag};

pub const TIMER_HOVER: usize = 3;

#[derive(Clone, Debug)]
pub struct MouseHover {
    pub path: PathBuf,
    /// Char range of the hovered name in the document.
    pub range: (usize, usize),
    /// Char position sent to the language server.
    pub pos: usize,
    /// Dotted expression ending at the hovered name, evaluated by the debugger.
    pub expr: String,
    /// Pointer position when the hover started; the popup opens below it.
    pub at: (f32, f32),
    /// Documentation from the language server, once it answered.
    pub md: Option<String>,
    /// Problems under the pointer and their quick fixes.
    pub diags: Vec<Diag>,
    pub fixes: Vec<CodeAction>,
    /// The timer fired and a request went out.
    pub sent: bool,
    /// The painted card, and how near the pointer has come to it.
    pub card: Option<(R, f32)>,
}

fn ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The identifier around char `pos` of `line` (a line's chars) and the dotted expression ending
/// with it: `self.env.user` for the pointer on `user`, `self.env` on `env`.
pub fn name_at(line: &[char], pos: usize) -> Option<((usize, usize), String)> {
    let at = if pos < line.len() && ident(line[pos]) {
        pos
    } else if pos > 0 && pos <= line.len() && ident(line[pos - 1]) {
        pos - 1
    } else {
        return None;
    };
    let mut a = at;
    while a > 0 && ident(line[a - 1]) {
        a -= 1;
    }
    let mut b = at + 1;
    while b < line.len() && ident(line[b]) {
        b += 1;
    }
    if line[a].is_ascii_digit() {
        return None;
    }
    // Walk back over `.name` links (no calls or subscripts: evaluating them could have side effects).
    let mut s = a;
    while s >= 2 && line[s - 1] == '.' && ident(line[s - 2]) {
        let mut k = s - 2;
        while k > 0 && ident(line[k - 1]) {
            k -= 1;
        }
        s = k;
    }
    Some(((a, b), line[s..b].iter().collect()))
}

/// A value for the end of a source line: arrays and data frames print several lines, which
/// would run over the code below.
fn short_value(v: &str) -> String {
    let head: String = v.chars().take(600).collect();
    let one = if head.contains(['\n', '\r']) { head.split_whitespace().collect::<Vec<_>>().join(" ") } else { head };
    let mut s: String = one.chars().take(60).collect();
    if s.len() < one.len() {
        s.push('…');
    }
    s
}

/// Inline debug values for one source line, as IDEA paints after the code: `name: value` for each
/// local the line mentions (not after a `.`, not in a `#` comment), first five, in order.
pub fn inline_values(text: &str, vals: &std::collections::HashMap<String, String>) -> String {
    let code = text.split('#').next().unwrap_or(text);
    let chars: Vec<char> = code.chars().collect();
    let mut seen: Vec<&str> = Vec::new();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() && out.len() < 5 {
        if ident(chars[i]) && !chars[i].is_ascii_digit() && (i == 0 || (!ident(chars[i - 1]) && chars[i - 1] != '.')) {
            let mut j = i;
            while j < chars.len() && ident(chars[j]) {
                j += 1;
            }
            let name: String = chars[i..j].iter().collect();
            if let Some((k, v)) = vals.get_key_value(&name)
                && !seen.contains(&k.as_str())
            {
                seen.push(k);
                out.push(format!("{name}: {v}"));
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out.join("   ")
}

impl App {
    /// Values for inline display while paused: (file, execution line, local name → short value).
    pub fn inline_debug_values(&self) -> Option<(PathBuf, usize, std::collections::HashMap<String, String>)> {
        if !crate::state::options().debugger.inline_values {
            return None;
        }
        let d = self.ide.dap.as_ref().filter(|d| d.state == crate::model::dap::State::Stopped)?;
        let (path, line) = self.ide.exec_line.clone()?;
        let vals = d
            .locals()
            .iter()
            .filter(|v| !v.name.starts_with("__") && !v.name.contains(' '))
            .map(|v| (v.name.clone(), short_value(&v.value)))
            .collect();
        Some((path, line, vals))
    }

    /// Pointer moved over the editor text: arm the hover timer for a new name, drop a stale popup.
    pub fn hover_track(&mut self, x: f32, y: f32, over_text: bool) -> bool {
        if matches!(self.hit_at(x, y), Some(Hit::HoverPopup | Hit::Assist(super::assist::FIX | super::assist::MORE))) {
            return false;
        }
        // On its way to the card the pointer may cross other names.
        if let Some((r, near)) = self.mouse_hover.as_mut().and_then(|h| h.card.as_mut()) {
            let dy = (r.y - y).max(y - r.b()).max(0.0);
            if x > r.x - 20.0 && x < r.r() + 20.0 && dy < *near {
                *near = dy;
                return false;
            }
        }
        let commit = if self.drag == super::app::Drag::None { super::vcs::blame::target(self, x, y) } else { None };
        let found = if let Some(h) = commit {
            // The card follows the pointer along the annotations.
            if self.mouse_hover.as_ref().is_some_and(|n| n.path == h.path && n.range == h.range) {
                return false;
            }
            self.mouse_hover = Some(h);
            self.hover_timer();
            return true;
        } else if over_text && self.drag == super::app::Drag::None && self.menu.is_none() && self.popup.is_none() && self.ide.comp.is_none() {
            self.hover_target(x, y)
        } else {
            None
        };
        match found {
            Some((path, range, pos, expr)) => {
                if self.mouse_hover.as_ref().is_some_and(|h| h.path == path && h.range == range) {
                    return false;
                }
                self.mouse_hover = Some(MouseHover { path, range, pos, expr, at: (x, y), md: None, diags: Vec::new(), fixes: Vec::new(), sent: false, card: None });
                self.hover_timer();
                true
            }
            None => {
                let shown = self.mouse_hover.as_ref().is_some_and(|h| h.sent);
                self.mouse_hover = None;
                shown
            }
        }
    }

    fn hover_timer(&self) {
        #[cfg(not(test))]
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(self.hwnd), TIMER_HOVER, self.hover_delay(crate::state::options().editor.code_editing.quick_doc_delay.max(1)), None);
        }
    }

    fn hover_target(&self, x: f32, y: f32) -> Option<(PathBuf, (usize, usize), usize, String)> {
        let d = &self.doc()?.doc;
        let path = d.path.clone()?;
        let pos = self.pos_at(x, y)?;
        if let Some(s) = self.selected_value(pos) {
            return Some(s);
        }
        let line = d.rope.char_to_line(pos);
        let start = d.rope.line_to_char(line);
        let chars: Vec<char> = d.rope.line(line).chars().take(2000).collect();
        // Past the end of a line pos_at clamps to it; only text under the pointer counts.
        let end_x = self.text_x + self.gfx.measure(&chars.iter().collect::<String>().trim_end_matches(['\r', '\n']).replace('\t', "    "), Font::Code) - d.scroll_x;
        if x > end_x + 2.0 {
            return None;
        }
        if let Some(((a, b), expr)) = name_at(&chars, pos - start) {
            return Some((path, (start + a, start + b), pos, expr));
        }
        // Not a name, but a problem may still be marked here.
        let under = self.problems_at(&path, pos);
        let d0 = under.first()?;
        let rope = &d.rope;
        let range = (lsp::from_lsp(rope, d0.line, d0.col), lsp::from_lsp(rope, d0.end_line, d0.end_col));
        Some((path, range, pos, String::new()))
    }

    /// Problems of the language server that cover char `pos`, worst first.
    fn problems_at(&self, path: &std::path::Path, pos: usize) -> Vec<Diag> {
        let Some(rope) = self.docs.iter().find(|d| d.doc.path.as_deref() == Some(path)).map(|d| &d.doc.rope) else { return Vec::new() };
        let mut v: Vec<Diag> = self.ide.diags.get(path).into_iter().flatten().filter(|d| lsp::from_lsp(rope, d.line, d.col) <= pos && pos <= lsp::from_lsp(rope, d.end_line, d.end_col)).cloned().collect();
        v.sort_by_key(|d| d.severity);
        v.dedup_by(|a, b| a.message == b.message);
        v.truncate(5);
        v
    }

    /// Quick fixes for the hovered problem.
    pub fn hover_fixes(&mut self, path: &std::path::Path, pos: usize, mut items: Vec<CodeAction>) {
        if let Some(h) = self.mouse_hover.as_mut().filter(|h| h.pos == pos && h.path == path) {
            items.sort_by_key(|a| !a.preferred);
            h.fixes = items;
        }
    }

    /// The hover timer fired: ask the debugger (paused) or the language server.
    pub fn hover_fire(&mut self) {
        let Some(h) = self.mouse_hover.as_mut().filter(|h| !h.sent) else { return };
        h.sent = true;
        if h.pos == super::vcs::blame::CARD {
            return super::vcs::blame::fire(self);
        }
        let (path, pos, expr, range) = (h.path.clone(), h.pos, h.expr.clone(), h.range);
        let value = self.shows_value(range);
        let diags = self.problems_at(&path, pos);
        if let Some(h) = self.mouse_hover.as_mut() {
            h.diags = diags.clone();
        }
        if let Some(d) = self.ide.dap.as_mut().filter(|d| value && d.state == crate::model::dap::State::Stopped && !expr.is_empty()) {
            d.hover_eval(&expr);
            return;
        }
        self.lsp_sync();
        let Some(lang) = crate::model::lsp::language_id(&path) else { return };
        let Some(od) = self.docs.iter().find(|d| d.doc.path.as_ref() == Some(&path)) else { return };
        let rope = od.doc.rope.clone();
        if let Some(l) = self.ide.lsp.get_mut(lang) {
            if crate::state::options().editor.code_editing.quick_doc_on_hover { l.hover(&path, &rope, pos); }
            l.hover_actions(&path, pos, &diags);
        }
    }

    /// A hover answer from the language server: the mouse popup's if it asked, else Quick Documentation's.
    pub fn hover_answer(&mut self, path: &std::path::Path, pos: usize, md: String) {
        if let Some(h) = self.mouse_hover.as_mut().filter(|h| h.sent && h.pos == pos && h.path == path) {
            // A type the server could not work out says nothing next to the problem itself.
            let unknown = !h.diags.is_empty() && md.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("```")).eq(["Unknown"]);
            h.md = Some(if unknown { String::new() } else { md });
            return;
        }
        if md.trim().is_empty() {
            self.flash("No documentation found");
        } else {
            self.ide.assist.card_scroll = 0.0;
            self.ide.signature = None;
            self.ide.hover = Some(md);
        }
    }

    /// Text of the mouse hover card: the paused debugger's value, or documentation.
    fn hover_text(&self) -> Option<String> {
        let h = self.mouse_hover.as_ref().filter(|h| h.sent)?;
        if h.pos == super::vcs::blame::CARD {
            return h.md.clone();
        }
        if let Some(d) = self.ide.dap.as_ref().filter(|d| d.state == crate::model::dap::State::Stopped && !h.expr.is_empty() && self.shows_value(h.range)) {
            let (expr, v) = d.hover_value.as_ref()?;
            let v = v.as_ref().filter(|_| *expr == h.expr)?;
            let value: String = v.value.chars().take(400).collect::<String>().replace("```", "'''");
            let ty = if v.ty.is_empty() { String::new() } else { format!("{{{}}} ", v.ty) };
            let more = if v.reference > 0 { "\n\nAlt+F8 to inspect fields in Evaluate Expression" } else { "" };
            return Some(format!("```\n{expr} = {ty}{value}\n```{}", super::settings::shortcut_text(more)));
        }
        h.md.clone().filter(|m| !m.trim().is_empty())
    }

    pub fn paint_mouse_hover(&mut self) {
        let text = self.hover_text().unwrap_or_default();
        let Some(h) = self.mouse_hover.as_ref().filter(|h| h.sent && !(text.is_empty() && h.diags.is_empty())) else { return };
        let ((mx, my), diags, fixes, near) = (h.at, h.diags.clone(), h.fixes.clone(), h.card.map(|c| c.1));
        // Under the hovered line, not under the pointer, so the name stays readable.
        let lh = self.gfx.line_h;
        let scroll = self.doc().map_or(0.0, |d| d.doc.scroll_line.fract());
        let top = self.editor_rect.y + ((my - self.editor_rect.y) / lh + scroll).floor() * lh - scroll * lh;
        let r = self.paint_card(mx, top, top + lh, &diags, &fixes, &text);
        if let Some(h) = self.mouse_hover.as_mut() {
            let dy = (r.y - my).max(my - r.b()).max(0.0) + 1.0;
            h.card = Some((r, near.unwrap_or(dy)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::name_at;

    fn at(s: &str, needle: &str, off: usize) -> Option<String> {
        let chars: Vec<char> = s.chars().collect();
        // `off` counts characters: the needle may start with a multi-byte letter (đ).
        let pos = s[..s.find(needle).unwrap()].chars().count() + off;
        name_at(&chars, pos).map(|(_, e)| e)
    }

    #[test]
    fn inline_values_stay_on_one_line() {
        assert_eq!(super::short_value("array([[0, 1],\n       [2, 3]])"), "array([[0, 1], [2, 3]])");
        assert_eq!(super::short_value("'a  b'"), "'a  b'");
        assert_eq!(super::short_value(&"đ".repeat(61)), "đ".repeat(60) + "…");
    }

    #[test]
    fn inline_values_pick_mentioned_locals() {
        let vals: std::collections::HashMap<String, String> =
            [("partner", "res.partner(7,)"), ("qty", "3"), ("self", "sale.order(12,)"), ("name", "'Đơn 1'")].into_iter().map(|(a, b)| (a.into(), b.into())).collect();
        let s = super::inline_values("        total = qty * self.price + qty  # partner ignored", &vals);
        assert_eq!(s, "qty: 3   self: sale.order(12,)");
        // `.name` is an attribute, not the local `name`.
        assert_eq!(super::inline_values("x = partner.name", &vals), "partner: res.partner(7,)");
        assert_eq!(super::inline_values("pass", &vals), "");
    }

    #[test]
    fn dotted_expressions() {
        let s = "        partner = self.env.user.partner_id  # đối tác";
        assert_eq!(at(s, "user", 1).as_deref(), Some("self.env.user"));
        assert_eq!(at(s, "env", 0).as_deref(), Some("self.env"));
        assert_eq!(at(s, "partner_id", 10).as_deref(), Some("self.env.user.partner_id"));
        assert_eq!(at(s, "partner =", 2).as_deref(), Some("partner"));
        assert_eq!(at(s, "đối", 1).as_deref(), Some("đối"));
        assert_eq!(at(s, " = ", 1), None);
        // Calls and subscripts end the chain: nothing with side effects is evaluated.
        assert_eq!(at("x = rec.read()[0].name", "name", 0).as_deref(), Some("name"));
        assert_eq!(at("x = 42", "42", 0), None);
    }
}

/// Hovering a name in a real editor arms the popup for that dotted expression; an answer paints it.
#[test]
fn mouse_hover_and_parameter_info_paint() {
    use super::gfx::Gfx;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::w;
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("đơn_hàng.py");
    std::fs::write(&file, "partner = self.env.user.partner_id\n").unwrap();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let h = CreateWindowExW(WINDOW_EX_STYLE::default(), w!("STATIC"), w!("hover"), WS_POPUP, 0, 0, 1440, 900, None, None, None, None).unwrap();
        let mut a = App::new(h, Gfx::new(h, 96.).unwrap(), true);
        a.width = 1440.;
        a.height = 900.;
        a.project = Some(tmp.path().into());
        a.open_file(&file);
        a.paint();
        let line = "partner = self.env.user.partner_id";
        let x = a.text_x + a.gfx.measure(&line[..line.find("user").unwrap() + 2], Font::Code);
        let y = a.editor_rect.y + a.gfx.line_h * 0.5;
        assert_eq!(a.hit_at(x, y), Some(Hit::EditorText));
        a.on_mouse_move(x, y);
        let hv = a.mouse_hover.clone().expect("hover armed");
        assert_eq!(hv.expr, "self.env.user");
        assert_eq!(hv.range, (19, 23));
        // Past the end of the text nothing is armed.
        a.on_mouse_move(a.text_x + a.gfx.measure(line, Font::Code) + 80., y);
        assert!(a.mouse_hover.is_none());
        a.on_mouse_move(x, y);
        let pos = a.mouse_hover.as_ref().unwrap().pos;
        a.mouse_hover.as_mut().unwrap().sent = true;
        a.hover_answer(&file, pos, "```python\n(variable) user: res.users\n```\nNgười dùng **hiện tại**".into());
        assert!(a.ide.hover.is_none());
        a.paint();
        let pr = a.hit_rect(Hit::HoverPopup);
        assert!(pr.w > 100. && pr.y > y, "{pr:?}");
        // Moving onto the popup keeps it; a click dismisses it.
        a.on_mouse_move(pr.x + 5., pr.y + 5.);
        assert!(a.mouse_hover.is_some());
        a.on_mouse_down(pr.x + 5., pr.y + 5.);
        assert!(a.mouse_hover.is_none());
        // An answer nobody hovered for goes to Quick Documentation.
        a.hover_answer(&file, 0, "doc".into());
        assert!(a.ide.hover.is_some());
        a.ide.hover = None;

        // Parameter Info paints with the active parameter.
        a.ide.signature = Some(crate::model::lsp::Signature {
            label: "write(self, vals: dict) -> bool".into(),
            params: vec![(6, 10), (12, 22)],
            active: Some(1),
            doc: "Cập nhật bản ghi.".into(),
            overloads: (1, 2),
        });
        a.focus = super::app::Focus::Editor;
        a.paint();
        a.on_key(windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE.0);
        assert!(a.ide.signature.is_none());
        drop(a);
        let _ = DestroyWindow(h);
    }
}
