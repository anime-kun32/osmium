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
/// screen behind Options, 30 units clear of the panel's right edge as it swings open), pushed back until its right edge is 85 units
/// short of the top and bottom and moved right to leave a 30-unit gap there (`open` of each), seen from 2 screen heights in front of the screen's centre. Around it: the same
/// screen flat, heavily blurred and darkened (`open` of each), and a soft shadow under it.
pub fn turn_behind(cv: &mut Canvas, open: f32, left: f32) -> Option<usize> {
    if !on() || open <= 0.0 { return None }
    let (w, h) = (cv.w as f32, cv.h as f32);
    let eye = 2.0 * h;
    let unit = h / 480.0;
    let (side, tall, left) = (30.0 * unit * open, 85.0 * unit * open, left + 30.0 * unit * open);
    // pushed back until the right edge is `tall` short of the top and bottom
    let back = eye * (h / (h - 2.0 * tall) - 1.0);
    // a point `dx` from the hinge (negative: left of it) ends `-dx sin` deeper; then all moved right to leave `side` at the right
    // (`top`, `bottom`: the frame's top and bottom rows' heights in the screen's plane; the reflection is it flipped about the bottom)
    let place = |ang: f32, top: f32, bottom: f32| {
        let (sin, cos) = ang.sin_cos();
        let at = |x: f32, y: f32| { let dx = x - w; let k = eye / (eye + back - dx * sin); (w / 2.0 + (w / 2.0 + dx * cos) * k, h / 2.0 + (y - h / 2.0) * k) };
        let shift = w - side - at(w, 0.0).0;
        [at(0.0, top), at(w, top), at(w, bottom), at(0.0, bottom)].map(|(x, y)| (x + shift, y))
    };
    let corners = |ang: f32| place(ang, 0.0, h);
    // the turn that puts the left edge at `left` (the further it turns, the further right that edge goes)
    let (mut lo, mut hi) = (0.0f32, 80f32.to_radians());
    for _ in 0..24 { let mid = (lo + hi) / 2.0; if corners(mid)[0].0 < left { lo = mid } else { hi = mid } }
    let quad = corners(lo);
    // behind it, the screen's background image (all of the screen when the screen doesn't mark one) blurred a lot and darkened
    let bg = cv.backdrop;
    cv.cmds.push(Cmd::Keep { clear: bg > 0 });
    // at full brightness: the screen's own darkening (the title screen's, deeper while its menu is open) left out, so it doesn't change
    let mut under = cv.cmds[..bg].to_vec();
    for c in &mut under { if let Cmd::Sprite { tint, .. } = c { *tint = [1.0; 3] } }
    cv.cmds.extend(under);
    // a drop shadow: the screen's shape, a little lower, blurred with the backdrop so its edge is soft
    let drop = |(x, y): (f32, f32)| (x, y + 10.0 * unit * open);
    let [a, b, c, d] = quad.map(drop);
    cv.cmds.push(Cmd::Clip(None));
    cv.cmds.push(Cmd::Tris { pts: vec![a, b, c, a, c, d], rgb: [0.0; 3], alpha: 0.8 * open, additive: false });
    cv.cmds.push(Cmd::Blur(30.0 * unit * open));
    // darkened the whole time, not fading with the swing
    cv.rect(0.0, 0.0, w, h, [0.0; 3], 0.8, false);
    let screen = cv.cmds.len();
    // a reflection under it, as on a glossy floor its bottom edge stands on, fading out downward
    cv.cmds.push(Cmd::Warp { quad: place(lo, 2.0 * h, h), fade: Some((0.25 * open, 0.35)) });
    cv.cmds.push(Cmd::Warp { quad, fade: None });
    Some(screen)
}
