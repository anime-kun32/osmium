//! NXUI, osmium's interface refresh (Options > Special > Graphics > "NXUI", cfg Nxui, off by default; never with `LEGACY=1`).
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
/// screen), so the switch's 50-unit slide never shows an edge and nothing changes size when it starts or ends. 1 without NXUI.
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

/// Black over `[x0, y0, x1, y1]` px, `a` at the left edge to 0 at the right (`rev`: 0 at the left to `a` at the right): a panel's
/// gradient background.
pub fn ramp(cv: &mut Canvas, [x0, y0, x1, y1]: [f32; 4], a: f32, rev: bool) {
    static RAMPS: [std::sync::OnceLock<std::sync::Arc<osm_assets::Image>>; 2] = [std::sync::OnceLock::new(), std::sync::OnceLock::new()];
    let img = RAMPS[rev as usize].get_or_init(|| std::sync::Arc::new(osm_assets::Image { w: 64, h: 1, rgba: (0..64).flat_map(|x| {
        let t = (x as f32 + 0.5) / 64.0;
        [0, 0, 0, (255.0 * if rev { t } else { 1.0 - t }).round() as u8]
    }).collect() }));
    cv.cmds.push(Cmd::Sprite { img: img.clone(), cx: (x0 + x1) / 2.0, cy: (y0 + y1) / 2.0, w: x1 - x0, h: y1 - y0, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: a, additive: false });
}

/// What's drawn so far moved `dx` px right and darkened by `dim` (0..0.5): the screen behind Options, pushed aside as lazer's
/// is while its settings are open.
pub fn push_behind(cv: &mut Canvas, dx: f32, dim: f32) {
    if !on() { return }
    let (w, h) = (cv.w as f32, cv.h as f32);
    if dx.abs() >= 0.2 { cv.cmds.extend([Cmd::Keep { clear: true }, Cmd::Warp { quad: [(dx, 0.0), (w + dx, 0.0), (w + dx, h), (dx, h)], fade: None }]) }
    if dim > 0.0 { cv.rect(0.0, 0.0, w, h, [0.0; 3], dim, false) }
}
