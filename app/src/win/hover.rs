//! Mouse hover in the editor, as in OpenIDEA's `editor/lsp/hover.ts` and the debugger's value tooltip:
//! resting the pointer on a name shows its documentation from the language server, or while a debug
//! session is paused, the value of the expression under the pointer (`self.env.user`).

use std::path::PathBuf;

use super::app::{App, Hit};
use super::gfx::{Align, Font, R};

pub const TIMER_HOVER: usize = 3;
#[cfg_attr(test, allow(dead_code))]
const DELAY_MS: u32 = 450;

#[derive(Clone, Debug, PartialEq)]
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
    pub lines: Option<Vec<(bool, String)>>,
    /// The timer fired and a request went out.
    pub sent: bool,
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
            .map(|v| {
                let mut s: String = v.value.chars().take(60).collect();
                if v.value.chars().count() > 60 {
                    s.push('…');
                }
                (v.name.clone(), s)
            })
            .collect();
        Some((path, line, vals))
    }

    /// Pointer moved over the editor text: arm the hover timer for a new name, drop a stale popup.
    pub fn hover_track(&mut self, x: f32, y: f32, over_text: bool) -> bool {
        let over_popup = self.hit_at(x, y) == Some(Hit::HoverPopup);
        if over_popup {
            return false;
        }
        let found = if over_text && self.drag == super::app::Drag::None && self.menu.is_none() && self.popup.is_none() && self.ide.comp.is_none() {
            self.hover_target(x, y)
        } else {
            None
        };
        match found {
            Some((path, range, pos, expr)) => {
                if self.mouse_hover.as_ref().is_some_and(|h| h.path == path && h.range == range) {
                    return false;
                }
                self.mouse_hover = Some(MouseHover { path, range, pos, expr, at: (x, y), lines: None, sent: false });
                #[cfg(not(test))]
                unsafe {
                    windows::Win32::UI::WindowsAndMessaging::SetTimer(Some(self.hwnd), TIMER_HOVER, DELAY_MS, None);
                }
                true
            }
            None => {
                let shown = self.mouse_hover.as_ref().is_some_and(|h| h.sent);
                self.mouse_hover = None;
                shown
            }
        }
    }

    fn hover_target(&self, x: f32, y: f32) -> Option<(PathBuf, (usize, usize), usize, String)> {
        let d = &self.doc()?.doc;
        let path = d.path.clone()?;
        let pos = self.pos_at(x, y)?;
        let line = d.rope.char_to_line(pos);
        let start = d.rope.line_to_char(line);
        let chars: Vec<char> = d.rope.line(line).chars().take(2000).collect();
        // Past the end of a line pos_at clamps to it; only text under the pointer counts.
        let end_x = self.text_x + self.gfx.measure(&chars.iter().collect::<String>().trim_end_matches(['\r', '\n']).replace('\t', "    "), Font::Code) - d.scroll_x;
        if x > end_x + 2.0 {
            return None;
        }
        let ((a, b), expr) = name_at(&chars, pos - start)?;
        Some((path, (start + a, start + b), pos, expr))
    }

    /// The hover timer fired: ask the debugger (paused) or the language server.
    pub fn hover_fire(&mut self) {
        let Some(h) = self.mouse_hover.as_mut().filter(|h| !h.sent) else { return };
        h.sent = true;
        let (path, pos, expr) = (h.path.clone(), h.pos, h.expr.clone());
        if let Some(d) = self.ide.dap.as_mut().filter(|d| d.state == crate::model::dap::State::Stopped) {
            d.hover_eval(&expr);
            return;
        }
        self.lsp_sync();
        let Some(lang) = crate::model::lsp::language_id(&path) else { return };
        let Some(od) = self.docs.iter().find(|d| d.doc.path.as_ref() == Some(&path)) else { return };
        let rope = od.doc.rope.clone();
        if let Some(l) = self.ide.lsp.get_mut(lang) {
            l.hover(&path, &rope, pos);
        }
    }

    /// A hover answer from the language server: the mouse popup's if it asked, else Quick Documentation's.
    pub fn hover_answer(&mut self, path: &std::path::Path, pos: usize, lines: Vec<(bool, String)>) {
        if let Some(h) = self.mouse_hover.as_mut().filter(|h| h.sent && h.pos == pos && h.path == path) {
            h.lines = Some(lines);
            return;
        }
        self.ide.hover = (!lines.is_empty()).then_some(lines);
    }

    /// Lines of the mouse hover popup, if it has something to show.
    fn hover_lines(&self) -> Option<Vec<(bool, String)>> {
        let h = self.mouse_hover.as_ref().filter(|h| h.sent)?;
        if let Some(d) = self.ide.dap.as_ref().filter(|d| d.state == crate::model::dap::State::Stopped) {
            let (expr, v) = d.hover_value.as_ref()?;
            let v = v.as_ref().filter(|_| *expr == h.expr)?;
            let value: String = v.value.chars().take(400).collect();
            let head = if v.ty.is_empty() { format!("{expr} = {value}") } else { format!("{expr} = {{{}}} {value}", v.ty) };
            let mut out = vec![(true, head)];
            if v.reference > 0 {
                out.push((false, "Alt+F8 to inspect fields in Evaluate Expression".into()));
            }
            return Some(out);
        }
        h.lines.clone().filter(|l| !l.is_empty())
    }

    pub fn paint_mouse_hover(&mut self) {
        let Some(lines) = self.hover_lines() else { return };
        let Some((mx, my)) = self.mouse_hover.as_ref().map(|h| h.at) else { return };
        let t = self.theme;
        let lines: Vec<(bool, String)> = lines.into_iter().take(16).collect();
        let w = lines
            .iter()
            .map(|(c, s)| self.gfx.measure(s, if *c { Font::Code12 } else { Font::Ui12 }))
            .fold(120.0f32, f32::max)
            .min(620.0)
            + 20.0;
        let h = lines.len() as f32 * 20.0 + 12.0;
        let lh = self.gfx.line_h;
        let x = mx.min(self.width - w - 8.0).max(4.0);
        let below = my + lh;
        let y = if below + h < self.height - 30.0 { below } else { (my - lh - h).max(4.0) };
        let pr = R::new(x, y, w, h);
        self.gfx.fill_round(R::new(pr.x - 1.0, pr.y - 1.0, pr.w + 2.0, pr.h + 2.0), 6.0, t.border_popup);
        self.gfx.fill_round(pr, 6.0, t.tooltip);
        for (k, (code, s)) in lines.iter().enumerate() {
            let f = if *code { Font::Code12 } else { Font::Ui12 };
            self.gfx.text(s, R::new(x + 10.0, y + 6.0 + k as f32 * 20.0, w - 20.0, 18.0), f, if k == 0 { t.fg_strong } else { t.fg }, Align::Left);
        }
        self.hit(pr, Hit::HoverPopup);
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
        a.hover_answer(&file, pos, vec![(true, "(variable) user: res.users".into()), (false, "Người dùng hiện tại".into())]);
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
        a.hover_answer(&file, 0, vec![(false, "doc".into())]);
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
