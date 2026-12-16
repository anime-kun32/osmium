//! NXUX, osmium's interface refresh (Options > Special > Graphics > "NXUX", cfg Nxux, off by default; never with `LEGACY=1`).
//! So far: panels (Options, chat) blur what's behind them; Options' sliders and dropdowns get a reset button at their right end (`options.rs`).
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
