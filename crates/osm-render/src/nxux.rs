//! NXUX, osmium's interface refresh (Options > Special > Graphics > "NXUX", cfg Nxux, off by default; never with `LEGACY=1`).
//! So far: panels (Options, chat) blur what's behind them; Options' sliders and dropdowns get a reset button at their right end (`options.rs`). What's behind Options turns away a little as it opens.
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

/// What's drawn so far turned about the screen's right edge by `open` x 25°, its left side going away, and pushed back until it's
/// `open` x 15% smaller (the screen behind Options as the panel comes in), seen from 2 screen heights in front of the screen's centre,
/// then moved to the right with an even gap around its right edge, over black.
pub fn turn_behind(cv: &mut Canvas, open: f32) {
    if !on() || open <= 0.0 { return }
    let (w, h) = (cv.w as f32, cv.h as f32);
    let (sin, cos) = (open * 25f32.to_radians()).sin_cos();
    let eye = 2.0 * h;
    // a point `dx` from the hinge (negative: left of it) ends `-dx sin` deeper
    let back = eye * (1.0 / (1.0 - 0.15 * open) - 1.0);
    let at = |x: f32, y: f32| { let dx = x - w; let k = eye / (eye + back - dx * sin); (w / 2.0 + (w / 2.0 + dx * cos) * k, h / 2.0 + (y - h / 2.0) * k) };
    // then moved right until its right edge is as far from the screen's as its top and bottom there
    let (tr, br) = (at(w, 0.0), at(w, h));
    let dx = w - tr.1 - tr.0;
    let at = |x: f32, y: f32| { let (px, py) = at(x, y); (px + dx, py) };
    cv.cmds.push(Cmd::Warp([at(0.0, 0.0), (tr.0 + dx, tr.1), (br.0 + dx, br.1), at(0.0, h)]));
}
