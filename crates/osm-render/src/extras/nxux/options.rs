//! osmium's NXUX interface in Options: the screen behind swinging open over the panel, the reset buttons and closing the panel
//! with a click beside it. A child of `options` (only NXUX's own code lives here; `options.rs` keeps stable's and calls in where NXUX
//! changes it).
use super::*;

/// How long the panel takes to open / close (the screen's shrink; opening, its glide takes 1.5x and its turn 2.25x).
const OPEN_MS: f64 = 350.0;

impl Options {
    /// Opening / closing: OutQuint over 350 ms from where it was, so it ends cleanly (stable's 0.1-per-frame approach crawls on for
    /// half a second and then snaps shut).
    pub(super) fn nxux_open_step(&mut self, now: f64, tw: f32, ta: f32) {
        let (t0, w0, a0) = self.nxux_move;
        let k = crate::extras::nxux::out_quint((now - t0) / OPEN_MS);
        (self.w, self.a) = (w0 + (tw - w0) * k, a0 + (ta - a0) * k);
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

    /// Before the panel is drawn at `k` closed (0 open, 1 closed): the screen behind turned away, its left side going back, and the
    /// panel set to where it rests (it doesn't slide; the caller puts its width / alpha back after). The screen's commands' index.
    pub(super) fn nxux_behind(&mut self, cv: &mut Canvas, k: f32, r: f32, now: f64) -> Option<usize> {
        // (opening: the turn takes 1.5x as long as the shrink)
        let (t0, w0, _) = self.nxux_move;
        let from = w0 / (COL + 1.0);
        let turn = if self.open { from + (1.0 - from) * crate::extras::nxux::out_quint((now - t0) / (2.25 * OPEN_MS)) } else { 1.0 - k };
        // (and glides from the centre to the right over the turn, on the gentler OutCubic, so the shrink stays ahead of it)
        let x = ((now - t0) / (1.5 * OPEN_MS)).clamp(0.0, 1.0) as f32;
        let glide = if self.open { from + (1.0 - from) * (1.0 - (1.0 - x).powi(3)) } else { 1.0 - k };
        let at = crate::extras::nxux::turn_behind(cv, 1.0 - k, turn, glide, 314.0 * r);
        (self.w, self.a) = (COL + 1.0, 1.0);
        at
    }
}

/// After the panel (drawn from `panel`): the turned screen (and its shadow), from `screen`, moved over it, so the panel stays put as
/// the screen swings open; not open at all, the screen covers everything.
pub(super) fn nxux_over(cv: &mut Canvas, screen: Option<usize>, panel: usize) {
    match screen {
        Some(at) => {
            let tail: Vec<Cmd> = cv.cmds.drain(at..panel).collect();
            cv.cmds.push(Cmd::Clip(None));
            cv.cmds.extend(tail);
        }
        None => cv.cmds.truncate(panel),
    }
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

/// Black over `[x0, y0, x1, y1]` px, `a` at the left edge to 0 at the right (the sidebar's background at 0.5, the hover bar at 0.7).
pub(super) fn nxux_ramp(cv: &mut Canvas, [x0, y0, x1, y1]: [f32; 4], a: f32) {
    static RAMP: std::sync::OnceLock<Arc<osm_assets::Image>> = std::sync::OnceLock::new();
    let img = RAMP.get_or_init(|| Arc::new(osm_assets::Image { w: 64, h: 1, rgba: (0..64).flat_map(|x| [0, 0, 0, (255.0 * (1.0 - (x as f32 + 0.5) / 64.0)).round() as u8]).collect() }));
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
