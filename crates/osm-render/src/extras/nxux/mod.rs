//! NXUX, osmium's interface refresh (Options > Special > Graphics > "NXUX", cfg Nxux, off by default; never with `LEGACY=1`).
//! So far: the chat and the Options header blur what's behind them (the Options column is see-through); Options' sliders and dropdowns get a reset button at their right end (`options.rs`). What's behind Options turns away a little as it opens.
use crate::draw::{Canvas, Cmd};
use osm_assets::Image;
use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, Arc};

/// How long the title screen <-> song select switch takes (OutQuint, like the Options panel's moves).
pub const SWITCH_MS: f64 = 500.0;

/// What the title screen hands song select for the switch: its cookie (centre px, scale in the screens' shared units: the menu's logo
/// scale, song select's 0.45), and its background image.
/// `under` / `over`: what goes with the cookie as drawn then, under it (the shockwaves and visualiser) and over it (the ghost logo),
/// for song select to fade out (in) as the cookie flies. `parallax`: whether the title screen's cookie moves with the mouse.
#[derive(Clone)]
pub struct Handoff { pub cookie: (f32, f32, f32), pub bg: Option<Arc<Image>>, pub under: Vec<crate::draw::Cmd>, pub over: Vec<crate::draw::Cmd>, pub parallax: bool,
    /// going back: the title screen's interface as it draws it this frame (empty going in)
    pub items: Vec<crate::draw::Cmd> }

/// How much the title screen's and song select's backgrounds are enlarged, always (as lazer's: 1 + 2 x 50 / width, 50 of a 768-high
/// screen), so the switch's 50-unit slide never shows an edge and nothing changes size when it starts or ends. 1 without NXUX.
pub fn bg_zoom(w: f32, h: f32) -> f32 { if on() { 1.0 + 2.0 * 50.0 * h / 768.0 / w } else { 1.0 } }

/// `t` (0..1) on OutQuint.
pub fn out_quint(t: f64) -> f32 { 1.0 - (1.0 - t.clamp(0.0, 1.0) as f32).powi(5) }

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
    cv.cmds.extend([Cmd::Clip(Some([x0, y0, x1, y1])), Cmd::Blur(sigma, 1.0), Cmd::Clip(None)]);
    if fade { cv.cmds.push(Cmd::Merge { alpha, additive: false }) }
}

/// What's drawn so far turned about its centre, its left side going away and its right side coming closer, so that its left edge lands at `left` px (the
/// screen behind Options, 30 units clear of the panel's right edge as it swings open), pushed back until its right edge is 85 units
/// short of the top and bottom and moved right to leave a 30-unit gap there (`open` of each), seen from 2 screen heights in front of the screen's centre. Around it: the same
/// screen flat, heavily blurred and darkened (`open` of each), and a soft shadow under it. `left` is the panel's width when open; the
/// turn is the one that meets it at `turn` open (the opening's yaw runs longer than its shrink).
/// `glide` (0..1): how far it has moved from the screen's centre to the right side (it shrinks to the centre first).
pub fn turn_behind(cv: &mut Canvas, open: f32, turn: f32, glide: f32, left: f32) -> Option<usize> {
    if !on() || open <= 0.0 { return None }
    let (w, h) = (cv.w as f32, cv.h as f32);
    let eye = 2.0 * h;
    let unit = h / 480.0;
    // pushed back until the right edge is `tall` short of the top and bottom
    let (side, tall) = (|op: f32| 30.0 * unit * op, |op: f32| 85.0 * unit * op);
    let back = |op: f32| eye * (h / (h - 2.0 * tall(op)) - 1.0);
    // turned about its centre: a point `dx` from it (negative: left of it) ends `-dx sin` deeper; then all moved right to leave `side` at the right
    // (`top`, `bottom`: the frame's top and bottom rows' heights in the screen's plane; the reflection is it flipped about the bottom)
    let place = |op: f32, ang: f32, top: f32, bottom: f32, glide: f32| {
        let (sin, cos) = ang.sin_cos();
        // (pushed back as it glides right, by as far as its right half came forward: it ends at the old height, its right edge
        // `tall` short of the top and bottom)
        let (side, back) = (side(op), back(op) + w / 2.0 * sin * glide);
        let at = |x: f32, y: f32| { let dx = x - w / 2.0; let k = eye / (eye + back - dx * sin); (w / 2.0 + dx * cos * k, h / 2.0 + (y - h / 2.0) * k) };
        let (right, centred) = (w - side - at(w, 0.0).0, w / 2.0 - (at(0.0, 0.0).0 + at(w, 0.0).0) / 2.0);
        let shift = centred + (right - centred) * glide;
        [at(0.0, top), at(w, top), at(w, bottom), at(0.0, bottom)].map(|(x, y)| (x + shift, y))
    };
    let corners = |op: f32, ang: f32, glide: f32| place(op, ang, 0.0, h, glide);
    let target = (left + 30.0 * unit) * turn;
    // the turn that puts the left edge at `left` (the further it turns, the further right that edge goes)
    let (mut lo, mut hi) = (0.0f32, 80f32.to_radians());
    for _ in 0..24 { let mid = (lo + hi) / 2.0; if corners(turn, mid, 1.0)[0].0 < target { lo = mid } else { hi = mid } }
    let quad = corners(open, lo, glide);
    // behind it, the screen's background image (all of the screen when the screen doesn't mark one) blurred a lot and darkened
    // (the image itself, cover-fit and centred at full brightness: no parallax, crossfade or darkening of the screen's own)
    let bg = cv.backdrop.clone();
    cv.cmds.push(Cmd::Keep { clear: bg.is_some() });
    if let Some(img) = bg {
        let s = (w / img.w as f32).max(h / img.h as f32);
        let (iw, ih) = (img.w as f32 * s, img.h as f32 * s);
        cv.cmds.push(Cmd::Sprite { img, cx: w / 2.0, cy: h / 2.0, w: iw, h: ih, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: 1.0, additive: false });
    }
    // a drop shadow: the screen's shape, a little lower, blurred with the backdrop so its edge is soft
    let drop = |(x, y): (f32, f32)| (x, y + 10.0 * unit * open);
    let [a, b, c, d] = quad.map(drop);
    cv.cmds.push(Cmd::Clip(None));
    cv.cmds.push(Cmd::Tris { pts: vec![a, b, c, a, c, d], rgb: [0.0; 3], alpha: 0.8 * open, additive: false });
    // darkened the whole time, not fading with the swing
    cv.cmds.push(Cmd::Blur(30.0 * unit * open, 0.2));
    let screen = cv.cmds.len();
    // a reflection under it, as on a glossy floor its bottom edge stands on, fading out downward
    cv.cmds.push(Cmd::Warp { quad: place(open, lo, 2.0 * h, h, glide), fade: Some((0.25 * open, 0.35)) });
    cv.cmds.push(Cmd::Warp { quad, fade: None });
    Some(screen)
}
