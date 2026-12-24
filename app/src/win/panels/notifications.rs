//! Notifications tool window: the history of balloons, newest first, with
//! their actions (e.g. "Download and Install" for an update).

use super::super::app::{App, Hit};
use super::super::gfx::{Align, Font, R};
use super::super::panel::Panel;
use super::super::tools::Tool;
use crate::icons;
use std::any::Any;

#[derive(Default)]
pub struct NotificationsPanel {
    scroll: f32,
}

pub fn create(tool: Tool) -> Option<Box<dyn Panel>> {
    match tool {
        Tool::Notifications => Some(Box::new(NotificationsPanel::default())),
        _ => None,
    }
}

const CLEAR: u32 = 1;
/// Action button `k` of notice `i`: ACTION_BASE + i * 16 + k.
const ACTION_BASE: u32 = 1000;

impl Panel for NotificationsPanel {
    fn actions(&self, _app: &App) -> Vec<(u32, icons::Icon, &'static str)> {
        vec![(CLEAR, icons::DELETE, "Clear All")]
    }

    fn action(&mut self, app: &mut App, id: u32) {
        if id == CLEAR {
            app.notices.clear();
        }
    }

    fn opened(&mut self, app: &mut App) {
        for n in &mut app.notices {
            n.read = true;
        }
    }

    fn paint(&mut self, app: &mut App, tool: Tool, body: R) {
        let t = app.theme;
        if app.notices.is_empty() {
            app.ui_empty(body, "No notifications", &[]);
            return;
        }
        app.gfx.clip(body);
        let mut y = body.y + 6.0 - self.scroll;
        let n = app.notices.len();
        for i in (0..n).rev() {
            let notice = app.notices[i].clone();
            let lines: Vec<&str> = notice.body.lines().collect();
            let h = 28.0 + lines.len().min(6) as f32 * 18.0 + if notice.actions.is_empty() { 8.0 } else { 30.0 };
            let card = R::new(body.x + 8.0, y, body.w - 16.0, h);
            if card.b() > body.y && card.y < body.b() {
                app.gfx.fill_round(card, 8.0, t.elev);
                let color = match notice.kind {
                    2 => t.danger,
                    1 => t.warning,
                    _ => t.accent,
                };
                app.gfx.fill_round(R::new(card.x + 10.0, card.y + 11.0, 8.0, 8.0), 4.0, color);
                app.gfx.text(&notice.title, R::new(card.x + 26.0, card.y + 4.0, card.w - 100.0, 22.0), Font::Ui13Bold, t.fg_strong, Align::Left);
                app.gfx.text(&notice.time, R::new(card.r() - 80.0, card.y + 4.0, 70.0, 22.0), Font::Ui12, t.fg_muted, Align::Right);
                for (k, l) in lines.iter().take(6).enumerate() {
                    app.gfx.text(l, R::new(card.x + 26.0, card.y + 26.0 + k as f32 * 18.0, card.w - 36.0, 18.0), Font::Ui13, t.fg, Align::Left);
                }
                let mut ax = card.x + 26.0;
                let ay = card.y + 28.0 + lines.len().min(6) as f32 * 18.0;
                for (k, (label, _)) in notice.actions.iter().enumerate() {
                    let w = app.gfx.measure(label, Font::Ui13).ceil() + 2.0;
                    let h = Hit::Panel(tool, ACTION_BASE + i as u32 * 16 + k as u32);
                    let r = R::new(ax, ay, w, 20.0);
                    app.gfx.text(label, r, Font::Ui13, t.link, Align::Left);
                    if app.hover_is(h) {
                        app.gfx.fill(R::new(r.x, r.b() - 2.0, w, 1.0), t.link);
                    }
                    app.push_hit(r, h);
                    ax += w + 16.0;
                }
            }
            y += h + 8.0;
        }
        app.gfx.unclip();
        let content = y + self.scroll - body.y;
        self.scroll = self.scroll.clamp(0.0, (content - body.h).max(0.0));
        app.ui_vscroll(body, content, self.scroll, None);
    }

    fn click(&mut self, app: &mut App, id: u32, _x: f32, _y: f32, _clicks: u32) {
        if id >= ACTION_BASE {
            let i = ((id - ACTION_BASE) / 16) as usize;
            let k = ((id - ACTION_BASE) % 16) as usize;
            if let Some(a) = app.notices.get(i).and_then(|n| n.actions.get(k)).map(|(_, a)| a.clone()) {
                app.pending_action = Some(a);
            }
        }
    }

    fn wheel(&mut self, _app: &mut App, _x: f32, _y: f32, lines: f32) {
        self.scroll = (self.scroll + lines * 24.0).max(0.0);
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}
