//! NXUI, osmium's interface refresh (Options > Special > Graphics > "NXUI", cfg Nxui, off by default; never with `LEGACY=1`).
//! So far: the chat and the Options header blur what's behind them (the Options column is see-through); Options' sliders and dropdowns get a reset button at their right end (`options.rs`). What's behind Options turns away a little as it opens.
use crate::draw::{Canvas, Cmd};
use osm_assets::Image;
use std::sync::{
    atomic::{AtomicBool, Ordering::Relaxed},
    Arc,
};

/// How long the title screen <-> song select switch takes (OutQuint, like the Options panel's moves).
pub const SWITCH_MS: f64 = 500.0;

/// What the title screen hands song select for the switch: its cookie (centre px, scale in the screens' shared units: the menu's logo
/// scale, song select's 0.45), and its background image.
/// `under` / `over`: what goes with the cookie as drawn then, under it (the shockwaves and visualiser) and over it (the ghost logo),
/// for song select to fade out (in) as the cookie flies. `parallax`: whether the title screen's cookie moves with the mouse.
#[derive(Clone)]
pub struct Handoff {
    pub cookie: (f32, f32, f32),
    pub bg: Option<Arc<Image>>,
    pub under: Vec<crate::draw::Cmd>,
    pub over: Vec<crate::draw::Cmd>,
    pub parallax: bool,
    /// going back: the title screen's interface as it draws it this frame (empty going in)
    pub items: Vec<crate::draw::Cmd>,
}

/// How much the title screen's and song select's backgrounds are enlarged, always (as lazer's: 1 + 2 x 50 / width, 50 of a 768-high
/// screen), so the switch's 50-unit slide never shows an edge and nothing changes size when it starts or ends. 1 without NXUI.
pub fn bg_zoom(w: f32, h: f32) -> f32 {
    if on() {
        1.0 + 2.0 * 50.0 * h / 768.0 / w
    } else {
        1.0
    }
}

/// `t` (0..1) on OutQuint.
pub fn out_quint(t: f64) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0) as f32).powi(5)
}

static ON: AtomicBool = AtomicBool::new(false);

/// Set by the game from the option each frame.
pub fn set(on: bool) {
    ON.store(on, Relaxed);
    // Double Time's / Half Time's score multiplier goes by the speed set
    osm_beatmap::score::set_speed_scoring(self::on())
}

pub fn on() -> bool {
    crate::extras::enabled() && ON.load(Relaxed)
}

/// What's drawn so far blurred inside `[x0, y0, x1, y1]` screen px, faded in by `alpha` (a panel's fade). Call before the panel's background.
pub fn blur_behind(cv: &mut Canvas, [x0, y0, x1, y1]: [f32; 4], alpha: f32) {
    if !on() || alpha <= 0.0 || x1 <= x0 || y1 <= y0 {
        return;
    }
    let sigma = 8.0 * cv.h as f32 / 480.0;
    let fade = alpha < 1.0;
    // shortcut: the Clip(None) after drops any clip already set; fine while the panels draw at the top level
    if fade {
        cv.cmds.push(Cmd::Hold { additive: false })
    }
    cv.cmds.extend([
        Cmd::Clip(Some([x0, y0, x1, y1])),
        Cmd::Blur(sigma, 1.0),
        Cmd::Clip(None),
    ]);
    if fade {
        cv.cmds.push(Cmd::Merge {
            alpha,
            additive: false,
        })
    }
}

/// A pill over `[x0, y0, x1, y1]` px, upright: the rectangle with half-circle ends (8 segments each), as triangles.
pub fn pill_pts([x0, y0, x1, y1]: [f32; 4]) -> Vec<(f32, f32)> {
    let rad = (x1 - x0) / 2.0;
    let (cx, top, bottom) = (x0 + rad, y0 + rad, (y1 - rad).max(y0 + rad));
    let mut pts = vec![
        (x0, top),
        (x1, top),
        (x1, bottom),
        (x0, top),
        (x1, bottom),
        (x0, bottom),
    ];
    for (cy, s) in [(top, -1.0f32), (bottom, 1.0)] {
        for i in 0..8 {
            let p = |i: f32| {
                let t = std::f32::consts::PI * i / 8.0;
                (cx - rad * t.cos(), cy + s * rad * t.sin())
            };
            pts.extend([(cx, cy), p(i as f32), p(i as f32 + 1.0)]);
        }
    }
    pts
}

/// A scroll area's thumb over `[x0, y0, x1, y1]` px (`r` px a unit, `rgb` 0..255): stable's rectangle, or with NXUI on a pill like
/// Options': 4 units wide at most, about its centre line, and 4 units in at each end where it's long enough for that.
pub fn thumb([x0, y0, x1, y1]: [f32; 4], r: f32, rgb: [f32; 3], alpha: f32) -> Cmd {
    if !on() {
        return Cmd::Tris {
            pts: vec![(x0, y0), (x1, y0), (x1, y1), (x0, y0), (x1, y1), (x0, y1)],
            rgb,
            alpha,
            additive: false,
        };
    }
    let dx = ((x1 - x0 - 4.0 * r) / 2.0).max(0.0);
    let dy = if y1 - y0 - 8.0 * r >= x1 - x0 - 2.0 * dx {
        4.0 * r
    } else {
        0.0
    };
    Cmd::Tris {
        pts: pill_pts([x0 + dx, y0 + dy, x1 - dx, y1 - dy]),
        rgb,
        alpha,
        additive: false,
    }
}

/// Black over `[x0, y0, x1, y1]` px, `a` at the left edge to 0 at the right (`rev`: 0 at the left to `a` at the right): a panel's
/// gradient background.
pub fn ramp(cv: &mut Canvas, [x0, y0, x1, y1]: [f32; 4], a: f32, rev: bool) {
    static RAMPS: [std::sync::OnceLock<std::sync::Arc<osm_assets::Image>>; 2] =
        [std::sync::OnceLock::new(), std::sync::OnceLock::new()];
    let img = RAMPS[rev as usize].get_or_init(|| {
        std::sync::Arc::new(osm_assets::Image {
            w: 64,
            h: 1,
            rgba: (0..64)
                .flat_map(|x| {
                    let t = (x as f32 + 0.5) / 64.0;
                    [
                        0,
                        0,
                        0,
                        (255.0 * if rev { t } else { 1.0 - t }).round() as u8,
                    ]
                })
                .collect(),
        })
    });
    cv.cmds.push(Cmd::Sprite {
        img: img.clone(),
        cx: (x0 + x1) / 2.0,
        cy: (y0 + y1) / 2.0,
        w: x1 - x0,
        h: y1 - y0,
        ang: 0.0,
        uv: [0.0, 0.0, 1.0, 1.0],
        tint: [1.0; 3],
        alpha: a,
        additive: false,
    });
}

/// What's drawn so far moved `dx` px right and darkened by `dim` (0..0.5): the screen behind Options, pushed aside as lazer's
/// is while its settings are open.
pub fn push_behind(cv: &mut Canvas, dx: f32, dim: f32) {
    if !on() {
        return;
    }
    let (w, h) = (cv.w as f32, cv.h as f32);
    if dx.abs() >= 0.2 {
        cv.cmds.extend([
            Cmd::Keep { clear: true },
            Cmd::Warp {
                quad: [(dx, 0.0), (w + dx, 0.0), (w + dx, h), (dx, h)],
                fade: None,
            },
        ])
    }
    if dim > 0.0 {
        cv.rect(0.0, 0.0, w, h, [0.0; 3], dim, false)
    }
}

#[cfg(test)]
mod pill_tests {
    /// The pill's triangles never leave the box they round off, and reach all four of its sides.
    #[test]
    fn pill_stays_inside_its_box() {
        let b = [10.0, 20.0, 14.0, 60.0];
        let pts = super::pill_pts(b);
        assert!(
            pts.len() % 3 == 0
                && pts.iter().all(|p| p.0 >= b[0] - 1e-3
                    && p.0 <= b[2] + 1e-3
                    && p.1 >= b[1] - 1e-3
                    && p.1 <= b[3] + 1e-3)
        );
        let ext =
            |f: fn(f32, f32) -> f32, k: usize| pts.iter().map(|p| [p.0, p.1][k]).reduce(f).unwrap();
        assert!(
            (ext(f32::min, 1) - b[1]).abs() < 1e-3
                && (ext(f32::max, 1) - b[3]).abs() < 1e-3
                && ext(f32::min, 0) == b[0]
                && ext(f32::max, 0) == b[2]
        );
    }
}
