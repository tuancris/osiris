//! The text caret: blinking and movement, smooth when Settings › Editor › General › Appearance asks
//! for it. Frames are only painted while something moves.

use super::app::App;
use super::gfx::R;
use std::cell::RefCell;
use std::time::Instant;

const FADE: f32 = 160.0;

struct Motion {
    from: (f32, f32),
    to: (f32, f32),
    since: Instant,
    /// Document and scroll position: another view is not a movement.
    view: (usize, f32, f32),
    on: bool,
    blink: Instant,
}

thread_local! { static MOTION: RefCell<Option<Motion>> = const { RefCell::new(None) }; }

/// 0..1 with a soft landing.
fn ease(since: Instant, ms: f32) -> f32 {
    let p = (since.elapsed().as_secs_f32() * 1000.0 / ms).min(1.0);
    1.0 - (1.0 - p).powi(3)
}

pub(super) fn paint(a: &App, x: f32, y: f32, block: bool) {
    let opt = crate::state::options();
    let o = &opt.editor.appearance;
    let still = opt.appearance.reduce_motion;
    let (glide, fade) = (o.smooth_caret_movement && !still, o.smooth_caret_blinking && !still);
    let (mut at, mut alpha) = ((x, y), if a.caret_on { 1.0 } else { 0.0 });
    if glide || fade {
        let ms = if o.caret_movement_style == "gliding" { 170.0 } else { 80.0 };
        let view = a.doc().map_or((a.active, 0.0, 0.0), |d| (a.active, d.doc.scroll_line, d.doc.scroll_x));
        let moving = MOTION.with(|m| {
            let mut m = m.borrow_mut();
            let now = Instant::now();
            let s = m.get_or_insert_with(|| Motion { from: at, to: at, since: now, view, on: a.caret_on, blink: now });
            let place = |s: &Motion| {
                let p = ease(s.since, ms);
                (s.from.0 + (s.to.0 - s.from.0) * p, s.from.1 + (s.to.1 - s.from.1) * p)
            };
            if s.view != view || !glide {
                (s.from, s.to, s.view) = (at, at, view);
            } else if s.to != at {
                (s.from, s.to, s.since) = (place(s), at, now);
            }
            if s.on != a.caret_on { (s.on, s.blink) = (a.caret_on, now); }
            at = place(s);
            let mut moving = at != s.to;
            if fade {
                let p = ease(s.blink, FADE);
                alpha = if s.on { p } else { 1.0 - p };
                moving |= p < 1.0;
            }
            moving
        });
        if moving { a.later(super::later::CARET, 15); }
    }
    if alpha <= 0.0 { return; }
    let c = a.theme.caret;
    let full = if block { 110.0 } else { (c & 0xff) as f32 };
    let r = R::new(at.0.round(), at.1 + 2.0, if block { a.gfx.char_w } else { 2.0 }, a.gfx.line_h - 4.0);
    a.gfx.fill(r, (c & 0xffff_ff00) | (full * alpha) as u32);
}

/// Where the caret is painted right now, for tests.
#[cfg(test)]
pub(super) fn shown() -> Option<((f32, f32), (f32, f32))> {
    MOTION.with(|m| m.borrow().as_ref().map(|m| (m.from, m.to)))
}
