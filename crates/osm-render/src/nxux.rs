//! NXUX, osmium's interface refresh (Options > Special > Graphics > "NXUX", cfg Nxux, off by default; never with `LEGACY=1`).
//! So far: the chat and the Options header blur what's behind them (the Options column is see-through); Options' sliders and dropdowns get a reset button at their right end (`options.rs`). What's behind Options turns away a little as it opens.
use crate::draw::{Canvas, Cmd};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static ON: AtomicBool = AtomicBool::new(false);

/// Set by the game from the option each frame.
pub fn set(on: bool) { ON.store(on, Relaxed) }

pub fn on() -> bool { crate::extras::enabled() && ON.load(Relaxed) }

/// What's drawn so far blurred inside `[x0, y0, x1, y1]` screen px, faded in by `alpha` (a panel's fade). Call before the panel's background.
pub fn blur_behind(cv: &mut Canvas, [x0, y0, x1, y1]: [f32; 4], alpha: f32) {
    if !on() || alpha <= 0.0 || x1 <= x0 || y1 <= y0 { return }
    let sigma = 8.0 * cv.h as f32 / 480.0;
    let fade = alpha < 1.0;
    // shortcut: the Clip(None) after drops any clip already set; fine while the panels draw at the top level
    if fade { cv.cmds.push(Cmd::Hold { additive: false }) }
    cv.cmds.extend([Cmd::Clip(Some([x0, y0, x1, y1])), Cmd::Blur(sigma), Cmd::Clip(None)]);
    if fade { cv.cmds.push(Cmd::Merge { alpha, additive: false }) }
}

/// What's drawn so far turned on a hinge at its right edge, its left side going away, so that its left edge lands at `left` px (the
/// screen behind Options, meeting the panel's right edge as it comes in), pushed back and moved right to leave a 60-unit gap around
/// its right edge (`open` of it), seen from 2 screen heights in front of the screen's centre. The gap shows the screen as it was;
/// left of the turned screen is black (under the panel).
pub fn turn_behind(cv: &mut Canvas, open: f32, left: f32) {
    if !on() || open <= 0.0 { return }
    let (w, h) = (cv.w as f32, cv.h as f32);
    let eye = 2.0 * h;
    let pad = 60.0 * h / 480.0 * open;
    // pushed back until the right edge is `pad` short of the top and bottom
    let back = eye * (h / (h - 2.0 * pad) - 1.0);
    // a point `dx` from the hinge (negative: left of it) ends `-dx sin` deeper; then all moved right to leave `pad` at the right
    let corners = |ang: f32| {
        let (sin, cos) = ang.sin_cos();
        let at = |x: f32, y: f32| { let dx = x - w; let k = eye / (eye + back - dx * sin); (w / 2.0 + (w / 2.0 + dx * cos) * k, h / 2.0 + (y - h / 2.0) * k) };
        let shift = w - pad - at(w, 0.0).0;
        [at(0.0, 0.0), at(w, 0.0), at(w, h), at(0.0, h)].map(|(x, y)| (x + shift, y))
    };
    // the turn that puts the left edge at `left` (the further it turns, the further right that edge goes)
    let (mut lo, mut hi) = (0.0f32, 80f32.to_radians());
    for _ in 0..24 { let mid = (lo + hi) / 2.0; if corners(mid)[0].0 < left { lo = mid } else { hi = mid } }
    cv.cmds.push(Cmd::Warp(corners(lo)));
    cv.rect(0.0, 0.0, left, h, [0.0; 3], 1.0, false);
}
