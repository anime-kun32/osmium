//! osmium's NXUI interface on the title screen: the buttons turning in from behind the cookie, the cookie's slide and lean, the
//! gradient bars and what song select takes over from it. A child of `menu` (only NXUI's own code lives here; `menu.rs` keeps
//! stable's and calls in where NXUI changes it).
use super::*;

/// NXUI: buttons appear by turning in 3D about the cookie's edge, from edge-on (90°) to flat, on OutElastic (the hover move's curve) over
/// this long: it swings past flat and wobbles back.
pub(super) const NXUI_MOVE_MS: f64 = 800.0;

/// NXUI: the share of the turn done `t` ms after a button starts turning in (0 edge-on, 1 flat, above 1 past flat).
/// OutElastic until the bottom of its swing back (`NXUI_TROUGH`), then a smooth rise to flat (InOutSine, ending by
/// `NXUI_REST`) instead of its last bounce past flat (~4°) and the wobbles after it.
pub(super) fn nxui_turn_progress(t: f64) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    let x = (t / NXUI_MOVE_MS) as f32;
    // edge-on to flat as OutElastic has it (it first reaches flat 7.5% in); the swings after that scaled by `NXUI_BOUNCE`
    if x < 0.075 {
        return out_elastic(x);
    }
    let p = if x < NXUI_TROUGH {
        out_elastic(x)
    } else {
        let (low, k) = (
            out_elastic(NXUI_TROUGH),
            ((x - NXUI_TROUGH) / (NXUI_REST - NXUI_TROUGH)).min(1.0),
        );
        low + (1.0 - low) * (1.0 - (k * std::f32::consts::PI).cos()) / 2.0
    };
    1.0 + (p - 1.0) * NXUI_BOUNCE
}
/// How much of OutElastic's swing past flat and back the turn keeps: 0.35, ~12° past flat at most instead of ~34°.
const NXUI_BOUNCE: f32 = 0.35;
/// Where OutElastic's swing back bottoms out (~12° short of flat), as a share of the turn.
const NXUI_TROUGH: f32 = 0.2847;
/// Where the rise from there reaches flat.
const NXUI_REST: f32 = 0.45;
const NXUI_STAGGER_MS: f64 = 60.0;
/// NXUI: the logo's lean (rad) per unit/ms of its slide (fastest ~1.33 units/ms on the slide out, so ~0.1 rad, ~6°).
const NXUI_LEAN: f32 = 0.075;

impl Menu {
    /// NXUI: the cookie, background, and the shockwaves, visualiser and ghost logo as drawn now, for song select to animate from.
    pub fn handoff(
        &self,
        now: f64,
        (w, h): (usize, usize),
        sprites: &Sprites,
    ) -> crate::extras::nxui::Handoff {
        let ratio = h as f32 / 480.0;
        let par = self.parallax(now, self.prev_mouse, (w, h));
        let lx = self.logo_x_at(now);
        let (x, y) = (w as f32 / 2.0 - par.0 + lx * ratio, h as f32 / 2.0 - par.1);
        let mut cv = Canvas::new(w, h, 0);
        // (as `draw_logo` draws them, around the cookie where it is)
        for &(t0, a, s, slx) in &self.shocks {
            let f = ((now - t0) / 1000.0) as f32;
            blit_mode(
                &mut cv,
                &self.sp.shock,
                x + (slx - lx) * ratio,
                y,
                ratio,
                0.625 * s * (1.0 + 0.4 * ease_out(f)),
                (255, 255, 255),
                a * (1.0 - f),
                true,
            );
        }
        let glow = if sprites.default_skin || !crate::extras::supporter_skin() {
            None
        } else {
            sprites.ini.colour("MenuGlow")
        }
        .unwrap_or((128, 128, 160));
        self.draw_bars(&mut cv, x, y, ratio, lx, self.pop, None, now, glow);
        let under = std::mem::take(&mut cv.cmds);
        let e = ease_out(self.v);
        let (ga, gs) = (
            if self.kiai { 0.1 } else { 0.4 } * (1.0 - e) * self.ghost_level,
            1.05 + self.pop + 0.03 * e,
        );
        if !self.my_pc_sucks
            && !self.floating.draw_copy(
                &mut cv,
                &self.sp.face,
                x,
                y,
                ratio,
                0.625 * gs,
                self.rot,
                ga,
                self.kiai,
            )
        {
            crate::skinned::sprite(
                &mut cv,
                &self.sp.logo,
                x,
                y,
                ratio,
                0.625 * gs,
                self.rot,
                (255, 255, 255),
                ga,
                self.kiai,
            )
        }
        crate::extras::nxui::Handoff {
            cookie: (x, y, 1.05 + self.pop - 0.05 * e),
            bg: Some(self.sp.bg.clone()),
            under,
            over: cv.cmds,
            parallax: self.parallax_on,
            items: vec![],
        }
    }

    /// The switch back from song select is over: the title screen, which ran on behind it, goes on as it is (its animations aren't
    /// started again), from the background darkness song select ended on.
    pub fn nxui_resume(&mut self) {
        self.bg_dark = crate::bg_darkness()
    }

    /// The cookie's slide: smoother, OutQuint over at least 500 ms (`dur` 1 is a snap, handled by the caller). Opening (moving away
    /// from the centre) overshoots a little and settles back instead: OutBack, overshoot 1.0, ~4% of the slide, ~4 units, over as long
    /// as a button's turn takes to come to rest.
    pub(super) fn nxui_logo_x(&self, from: f32, to: f32, t0: f64, dur: f64, now: f64) -> f32 {
        let open = to.abs() > from.abs();
        let x = ((now - t0)
            / if open {
                NXUI_REST as f64 * NXUI_MOVE_MS
            } else {
                dur.max(500.0)
            }) as f32;
        let k = if open {
            let (s, x) = (1.0, x.clamp(0.0, 1.0) - 1.0);
            x * x * ((s + 1.0) * x + s) + 1.0
        } else {
            out_quint(x)
        };
        from + (to - from) * k
    }

    /// NXUI: when button `i` of the tier starts appearing, after the ones before it (`now` without NXUI).
    pub(super) fn appear_at(&self, i: usize, now: f64) -> f64 {
        if !crate::extras::nxui::on() {
            return now;
        }
        let tier = self.sp.buttons[i].1;
        now + NXUI_STAGGER_MS * self.sp.buttons[..i].iter().filter(|b| b.1 == tier).count() as f64
    }

    /// NXUI: how far button `i` is still turned away (rad about its left edge; 0 flat, π/2 edge-on; past 0 on the curve's overshoot).
    pub(super) fn turn(&self, i: usize, now: f64) -> f32 {
        let b = &self.btn[i];
        if !b.elastic || !b.vis {
            return 0.0;
        }
        std::f32::consts::FRAC_PI_2 * (1.0 - nxui_turn_progress(now - b.since))
    }

    /// The top / bottom bars as gradients: the bar's alpha at the screen's edge fading to nothing at its inner edge (the bottom one
    /// is the top one turned half a circle).
    pub(super) fn nxui_bars(&self, cv: &mut Canvas, bw: f32, h: f32, ratio: f32, bar_a: f32) {
        static FADE: std::sync::OnceLock<Arc<osm_assets::Image>> = std::sync::OnceLock::new();
        let img = FADE.get_or_init(|| {
            Arc::new(osm_assets::Image {
                w: 1,
                h: 64,
                rgba: (0..64)
                    .flat_map(|y| {
                        [
                            0,
                            0,
                            0,
                            (255.0 * (1.0 - (y as f32 + 0.5) / 64.0)).round() as u8,
                        ]
                    })
                    .collect(),
            })
        });
        let bar_h = 54.0 * ratio;
        for (cy, ang) in [
            (bar_h / 2.0, 0.0),
            (h as f32 - bar_h / 2.0, std::f32::consts::PI),
        ] {
            cv.cmds.push(Cmd::Sprite {
                img: img.clone(),
                cx: bw / 2.0,
                cy,
                w: bw,
                h: bar_h,
                ang,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: bar_a,
                additive: false,
            });
        }
    }

    /// The logo leans away from where it's sliding, by how fast it's going (~6° at the slide out's fastest); only as it's clicked
    /// out, not as it returns when the buttons collapse.
    pub(super) fn nxui_lean(&self, now: f64) -> f32 {
        if crate::extras::nxui::on() && self.logo_x.1 < 0.0 {
            -(self.logo_x_at(now) - self.logo_x_at(now - 1.0)) * NXUI_LEAN
        } else {
            0.0
        }
    }
}

/// NXUI: `sp` (a menu button, its left edge at `x0`, centred on `py`) turned `ang` rad away from the viewer about the upright line
/// at `hinge`, in perspective; only the part right of the hinge is drawn (the rest is hidden behind the logo). Drawn as thin upright
/// slices, each as tall as its depth makes it (close enough to a true perspective quad at this size).
pub(super) fn turned(
    cv: &mut Canvas,
    sp: &Sp,
    x0: f32,
    hinge: f32,
    py: f32,
    ratio: f32,
    ang: f32,
    alpha: f32,
) {
    const SLICES: usize = 32;
    if alpha <= 0.0 {
        return;
    }
    let (bw, bh) = (
        sp.img.w as f32 / sp.scale as f32 * 0.625 * ratio,
        sp.img.h as f32 / sp.scale as f32 * 0.625 * ratio,
    );
    // the eye 400 units in front of the screen: close, for a strong perspective
    let focal = 400.0 * ratio;
    let (sin, cos) = ang.sin_cos();
    let uh = ((hinge - x0) / bw).clamp(0.0, 1.0);
    let at = |u: f32| {
        let d = (u - uh) * bw;
        let k = focal / (focal + d * sin).max(1.0);
        (hinge.max(x0) + d * cos * k, k)
    };
    for j in 0..SLICES {
        let (u0, u1) = (
            uh + (1.0 - uh) * j as f32 / SLICES as f32,
            uh + (1.0 - uh) * (j + 1) as f32 / SLICES as f32,
        );
        let ((sx0, _), (sx1, _), (_, k)) = (at(u0), at(u1), at((u0 + u1) / 2.0));
        if sx1 - sx0 < 0.01 {
            continue;
        }
        cv.cmds.push(Cmd::Sprite {
            img: sp.img.clone(),
            cx: (sx0 + sx1) / 2.0,
            cy: py,
            w: sx1 - sx0,
            h: bh * k,
            ang: 0.0,
            uv: [u0, 0.0, u1, 1.0],
            tint: [1.0; 3],
            alpha,
            additive: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NXUI: the buttons' turn starts edge-on, swings past flat, swings back once, ends flat.
    #[test]
    fn nxui_turn_swings_past_flat_then_settles() {
        assert!(nxui_turn_progress(0.0).abs() < 1e-6);
        assert!(
            (0..=NXUI_MOVE_MS as u32)
                .map(|t| nxui_turn_progress(t as f64))
                .fold(0.0, f32::max)
                > 1.0
        );
        assert_eq!(nxui_turn_progress(NXUI_MOVE_MS), 1.0);
        // no jump at the trough, and nothing past flat after it
        let at = |x: f32| nxui_turn_progress((x * NXUI_MOVE_MS as f32) as f64);
        assert!((at(NXUI_TROUGH - 0.001) - at(NXUI_TROUGH + 0.001)).abs() < 1e-3);
        assert!((0..=100).all(|i| at(NXUI_TROUGH + (1.0 - NXUI_TROUGH) * i as f32 / 100.0) <= 1.0));
    }
}
