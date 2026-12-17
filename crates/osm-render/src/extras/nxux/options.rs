//! osmium's NXUX interface in Options: the screen behind swinging open over the panel, the reset buttons and closing the panel
//! with a click beside it. A child of `options` (only NXUX's own code lives here; `options.rs` keeps stable's and calls in where NXUX
//! changes it).
use super::*;

/// How long the panel takes to open / close (the screen's shrink; its turn while opening takes 1.5x).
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
        let turn = if self.open { from + (1.0 - from) * crate::extras::nxux::out_quint((now - t0) / (1.5 * OPEN_MS)) } else { 1.0 - k };
        let at = crate::extras::nxux::turn_behind(cv, 1.0 - k, turn, 314.0 * r);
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
