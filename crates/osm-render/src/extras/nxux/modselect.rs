//! osmium's NXUX interface in the mod selection: instead of darkening the whole screen, it sits in a panel like the chat's (what's
//! behind it blurred, black at 210/255) that slides up from the bottom, as tall as its contents. A child of `modselect`.
use super::*;

/// How long the panel takes to slide in / out (OutQuint).
const SLIDE_MS: f64 = 400.0;

impl ModSelect {
    /// How far down (virtual units) the contents are drawn: the panel's top on screen, sliding in from below as it opens and back
    /// down as it closes. `None` without NXUX.
    pub(super) fn nxux_dy(&mut self, now: f64, size: (usize, usize), mods: i32) -> Option<f32> {
        if !crate::extras::nxux::on() { return None }
        let at = self.open?;
        let (_, y0) = self.rows(size);
        // as tall as what's in it: the icons, or the speed slider and its warning under them
        let mut bottom = self.nxux_icons_bottom(y0);
        if let (Some(_), Some(_)) = (extras::speed_kind(mods), self.rates) {
            let vw = size.0 as f32 / (size.1 as f32 / 480.0);
            bottom = bottom.max(self.speed_bar(y0, vw, size.1, &Self::speed_label(mods, 1.0)).1 + 30.0)
        }
        let height = (bottom + 10.0).min(480.0);
        let q = crate::extras::nxux::out_quint;
        let shown = match self.closed { Some((t, _)) => 1.0 - q((now - t) / SLIDE_MS), None => q((now - at) / SLIDE_MS) };
        Some(480.0 - height * shown)
    }

    /// The bottom of the icon rows (virtual units): the Special row's, or the last add-on row's.
    pub(super) fn nxux_icons_bottom(&self, y0: f32) -> f32 {
        match self.addon.len().div_ceil(ADDON_COLS) { 0 => y0 + 150.0, n => y0 + ADDON_Y + ADDON_ROW * (n - 1) as f32 + 20.0 }
    }

    /// Option `k`'s button (x, y, width), with NXUX: 200 wide at the panel's right, beside the first two rows.
    pub(super) fn nxux_option(&self, k: usize, vw: f32, y0: f32) -> Option<(f32, f32, f32)> {
        crate::extras::nxux::on().then(|| (crate::width_scaled(vw) - 20.0 - 200.0, y0 - 20.0 + 50.0 * k as f32, 200.0))
    }

    /// The panel's background, from `top` (virtual units) to the screen's bottom.
    pub(super) fn nxux_panel(cv: &mut Canvas, top: f32) {
        let (w, h) = (cv.w as f32, cv.h as f32);
        let y = top * h / 480.0;
        crate::extras::nxux::blur_behind(cv, [0.0, y, w, h], 1.0);
        cv.rect(0.0, y, w, h, [0.0; 3], 210.0 / 255.0, false);
    }
}
