//! osmium's NXUX interface in Options: lazer's slide-in with the screen pushed aside, the reset buttons and closing the panel
//! with a click beside it. A child of `options` (only NXUX's own code lives here; `options.rs` keeps stable's and calls in where NXUX
//! changes it).
use super::*;

/// lazer's settings transition: the panel slides over 600 ms and fades over half that (OutQuint).
const OPEN_MS: f64 = 600.0;

impl Options {
    /// Opening / closing, as lazer's: `w` (how far it has slid in) OutQuint over 600 ms, `a` over 300 ms, from where they were.
    pub(super) fn nxux_open_step(&mut self, now: f64, tw: f32, ta: f32) {
        let (t0, w0, a0) = self.nxux_move;
        let q = crate::extras::nxux::out_quint;
        (self.w, self.a) = (w0 + (tw - w0) * q((now - t0) / OPEN_MS), a0 + (ta - a0) * q((now - t0) / (OPEN_MS / 2.0)));
    }

    /// NXUX's reset button: on sliders and dropdowns that can be reset (not checkboxes, which have only the two values)
    pub(super) fn has_reset(&self, j: usize) -> bool { crate::extras::nxux::on() && matches!(&self.items[j].kind, Kind::Slider { .. } | Kind::Drop { reset: true, .. }) && !matches!(&self.items[j].kind, Kind::Drop { key: "", .. }) }
    pub(super) fn reset_w(&self, j: usize) -> f32 { if self.has_reset(j) { RESET_W } else { 0.0 } }
    pub(super) fn on_reset(&self, j: usize, mx: f32) -> bool { self.has_reset(j) && mx >= 40.0 + self.items[j].x + ELEM - RESET_W }

    /// The reset button: an undo arrow at the row's right end (row `j` at `x`, `y`, `ih` high), dim while the value is the default,
    /// pink while hovered.
    pub(super) fn nxux_reset_button(&mut self, cv: &mut Canvas, j: usize, now: f64, (x, y, ih): (f32, f32, f32), a: f32, h: f32) {
        if !self.has_reset(j) { return }
        let r = h / 480.0;
        let changed = !self.is_default(j);
        let lit = changed && self.hover == Some(j) && self.on_reset(j, self.prev_mouse.0 / r);
        let cy = if matches!(self.items[j].kind, Kind::Drop { .. }) { y + 7.5 } else { y + ih / 2.0 };
        if let Some(img) = self.text(Face::Awesome, "\u{f0e2}", 12.0, h, None) {
            let (iw, gh) = (img.w as f32 / r, img.h as f32 / r);
            let fl = ((now - self.items[j].t_click) / 400.0).clamp(0.0, 1.0) as f32;
            let col = if lit { PINK } else { WHITE };
            self.put(cv, img, x + ELEM - RESET_W / 2.0 - iw / 2.0, cy - gh / 2.0, 0.0, col, if changed { a } else { (0.25 + 0.75 * (1.0 - fl)) * a }, r)
        }
    }

    /// A press on the darkened screen right of the open panel closes it (an open dropdown's list closes first, as anywhere else).
    /// True: the press was taken.
    pub(super) fn nxux_click_outside(&mut self, press: bool, inside: bool, now: f64) -> bool {
        if !(crate::extras::nxux::on() && self.open && press && !inside && self.view.is_none() && self.drop.is_none()) { return false }
        crate::click::landed();
        self.set_open(false, now);
        true
    }

    /// Before the panel is drawn: the screen behind pushed right as lazer's (by 5% of its settings' 600 width, damped with a 100 ms
    /// half-life) and darkened to half (OutQuint 500 ms).
    pub(super) fn nxux_behind(&self, cv: &mut Canvas, r: f32, now: f64) {
        let (t0, w0, _) = self.nxux_move;
        let (from, to) = (w0 / (COL + 1.0), if self.open { 1.0 } else { 0.0 });
        let push = from + (to - from) * (1.0 - 0.5f64.powf((now - t0) / 100.0)) as f32;
        let dim = from + (to - from) * crate::extras::nxux::out_quint((now - t0) / 500.0);
        crate::extras::nxux::push_behind(cv, 30.0 * 480.0 / 768.0 * r * push, 0.5 * dim);
    }
}

/// After the panel (its background drawn from `bg`, the column's contents from `rows`, its sidebar from `side_from`) at `p` slid in:
/// the contents moved in from the left by the whole panel's width, as lazer's, the background and the sidebar by the sidebar's (`side` px).
pub(super) fn nxux_slide(cv: &mut Canvas, [bg, rows, side_from]: [usize; 3], p: f32, width: f32, side: f32) {
    let more = (1.0 - p) * (width - side);
    crate::draw::shift_from(cv, bg, (-(1.0 - p) * side, 0.0));
    crate::draw::shift_from(cv, rows, (-more, 0.0));
    crate::draw::shift_from(cv, side_from, (more, 0.0));
}

/// The column's rows fading out over the 25 units before `top` px (the header's bottom), by each one's centre.
pub(super) fn nxux_fade_top(cmds: &mut [Cmd], top: f32, r: f32) {
    let k = |y: f32| ((y - top) / (25.0 * r)).clamp(0.0, 1.0);
    for c in cmds {
        match c {
            Cmd::Sprite { cy, alpha, .. } => *alpha *= k(*cy),
            Cmd::Tris { pts, alpha, .. } if !pts.is_empty() => *alpha *= k(pts.iter().map(|p| p.1).sum::<f32>() / pts.len() as f32),
            _ => {}
        }
    }
}

/// Black over `[x0, y0, x1, y1]` px, `a` at the left edge to `to` at the right (`to` < 1), times `fade` (the panel's alpha).
pub(super) fn nxux_ramp2(cv: &mut Canvas, rect: [f32; 4], a: f32, to: f32, fade: f32) {
    // a solid `to` under a ramp of (a - to) / (1 - to) composes to exactly a -> to
    if to > 0.0 { cv.rect(rect[0], rect[1], rect[2], rect[3], [0.0; 3], to * fade, false) }
    nxux_ramp(cv, rect, (a - to) / (1.0 - to) * fade)
}

/// Black over `[x0, y0, x1, y1]` px, `a` at the left edge to 0 at the right (`rev`: 0 at the left to `a` at the right).
pub(super) fn nxux_ramp(cv: &mut Canvas, [x0, y0, x1, y1]: [f32; 4], a: f32) { ramp(cv, [x0, y0, x1, y1], a, false) }
pub(super) fn nxux_ramp_rev(cv: &mut Canvas, rect: [f32; 4], a: f32) { ramp(cv, rect, a, true) }
fn ramp(cv: &mut Canvas, [x0, y0, x1, y1]: [f32; 4], a: f32, rev: bool) {
    static RAMPS: [std::sync::OnceLock<Arc<osm_assets::Image>>; 2] = [std::sync::OnceLock::new(), std::sync::OnceLock::new()];
    let img = RAMPS[rev as usize].get_or_init(|| Arc::new(osm_assets::Image { w: 64, h: 1, rgba: (0..64).flat_map(|x| {
        let t = (x as f32 + 0.5) / 64.0;
        [0, 0, 0, (255.0 * if rev { t } else { 1.0 - t }).round() as u8]
    }).collect() }));
    cv.cmds.push(Cmd::Sprite { img: img.clone(), cx: (x0 + x1) / 2.0, cy: (y0 + y1) / 2.0, w: x1 - x0, h: y1 - y0, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: a, additive: false });
}

/// The scrollbar thumb as a pill: 4 wide, 6 in from the column's right edge `right` and 4 in at the ends (virtual units), white α0.5.
pub(super) fn nxux_pill(cv: &mut Canvas, right: f32, y: f32, len: f32, a: f32, r: f32) {
    let (x0, x1, y0, y1) = ((right - 10.0) * r, (right - 6.0) * r, (y + 4.0) * r, (y + len - 4.0) * r);
    let rad = (x1 - x0) / 2.0;
    let (cx, top, bottom) = (x0 + rad, y0 + rad, (y1 - rad).max(y0 + rad));
    let mut pts = vec![(x0, top), (x1, top), (x1, bottom), (x0, top), (x1, bottom), (x0, bottom)];
    // the ends: half circles of 8 segments
    for (cy, s) in [(top, -1.0f32), (bottom, 1.0)] {
        for i in 0..8 {
            let ang = |i: f32| std::f32::consts::PI * i / 8.0;
            let p = |t: f32| (cx - rad * t.cos(), cy + s * rad * t.sin());
            pts.extend([(cx, cy), p(ang(i as f32)), p(ang(i as f32 + 1.0))]);
        }
    }
    cv.cmds.push(Cmd::Tris { pts, rgb: WHITE.map(|v| v as f32), alpha: 0.5 * a, additive: false });
}
