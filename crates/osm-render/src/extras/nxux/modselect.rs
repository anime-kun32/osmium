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

    /// Reset All Mods and Close as FontAwesome icons (undo, times).
    pub(super) const NXUX_ICONS: [&str; 2] = ["\u{f0e2}", "\u{f00d}"];

    /// The centre of an icon's bright pixels (its shadow and line spacing left out), in its image's pixels.
    pub(super) fn nxux_ink_centre(t: &Image) -> (f32, f32) {
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for (i, p) in t.rgba.chunks_exact(4).enumerate() {
            if p[0] > 128 && p[3] > 128 { let (x, y) = (i as u32 % t.w, i as u32 / t.w); x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y) }
        }
        if x0 > x1 { return (t.w as f32 / 2.0, t.h as f32 / 2.0) }
        ((x0 + x1 + 1) as f32 / 2.0, (y0 + y1 + 1) as f32 / 2.0)
    }

    /// Option `k`'s button (x, y, width, height), with NXUX: a 32-unit square at the left of the score multiplier's line, the
    /// first lined up with the mod icons' left edge.
    pub(super) fn nxux_option(&self, k: usize, y0: f32) -> Option<(f32, f32, f32, f32)> {
        // the multiplier is centred at top − 20, top = y0 − 35
        crate::extras::nxux::on().then(|| (17.0 + 40.0 * k as f32, y0 - 55.0 - 16.0, 32.0, 32.0))
    }

    /// The panel's background, from `top` (virtual units) to the screen's bottom.
    pub(super) fn nxux_panel(cv: &mut Canvas, top: f32) {
        let (w, h) = (cv.w as f32, cv.h as f32);
        let y = top * h / 480.0;
        crate::extras::nxux::blur_behind(cv, [0.0, y, w, h], 1.0);
        cv.rect(0.0, y, w, h, [0.0; 3], 210.0 / 255.0, false);
    }
}
