//! osmium's NXUI interface in osu!direct: a panel that slides in from the right over the title screen, which runs on behind it,
//! blurred and darkened, in place of a background of its own. A child of `direct` (only NXUI's own code lives here; `direct.rs`
//! keeps stable's and calls in where NXUI changes it).
use super::*;
use crate::extras::nxui::{out_quint, SWITCH_MS};

impl Direct {
    /// Back to the title screen, the panel sliding out over `SWITCH_MS` (then `nxui_left`). False: it isn't a panel (the caller
    /// fades out as stable does).
    pub fn nxui_leave(&mut self, now: f64) -> bool {
        if self.nxui_behind.is_none() { return false }
        self.nxui_out.get_or_insert(now);
        true
    }
    pub fn nxui_left(&self, now: f64) -> bool { self.nxui_out.is_some_and(|t| now - t >= SWITCH_MS) }

    /// How far the panel is in (0: off the right edge, 1: in place).
    pub(super) fn nxui_shown(&self, now: f64) -> f32 { self.nxui_in(now) }
    fn nxui_in(&self, now: f64) -> f32 {
        match self.nxui_out { Some(t) => 1.0 - out_quint((now - t) / SWITCH_MS), None => out_quint((now - self.since) / SWITCH_MS) }
    }

    /// In place of the background image: the title screen as it draws itself this frame, darkened to half as the panel comes in,
    /// then the panel's backing (what's behind it blurred, under black at 0.4). The panel's first command; None: not a panel.
    pub(super) fn nxui_backing(&self, cv: &mut Canvas, now: f64) -> Option<usize> {
        let behind = self.nxui_behind.as_ref()?;
        let (w, h) = (cv.w as f32, cv.h as f32);
        cv.cmds.extend(behind.iter().cloned());
        cv.rect(0.0, 0.0, w, h, [0.0; 3], 0.5 * self.nxui_in(now), false);
        let from = cv.cmds.len();
        crate::extras::nxui::blur_behind(cv, [0.0, 0.0, w, h], 1.0);
        cv.rect(0.0, 0.0, w, h, [0.0; 3], 0.4, false);
        Some(from)
    }

    /// The panel (drawn in place from command `from`) moved to where its slide has it.
    pub(super) fn nxui_slide(&self, cv: &mut Canvas, from: usize, now: f64) {
        crate::draw::shift_from(cv, from, ((1.0 - self.nxui_in(now)) * cv.w as f32, 0.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The panel starts off the right edge, comes to rest, and slides back out on Back; without a screen behind it isn't a panel.
    #[test]
    fn panel_slides_in_and_out() {
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        if b.is_empty() { return eprintln!("skip: no assets") }
        let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &b, hires: false };
        let mut d = Direct::new(&skin, &b, |k| k.into(), None, 0.0);
        assert!(!d.nxui_leave(100.0));
        d.nxui_behind = Some(vec![]);
        assert_eq!((d.nxui_in(0.0), d.nxui_in(SWITCH_MS)), (0.0, 1.0));
        assert!(d.nxui_leave(1000.0) && !d.nxui_left(1000.0 + SWITCH_MS / 2.0));
        assert!(d.nxui_in(1100.0) < 1.0 && d.nxui_left(1000.0 + SWITCH_MS));
    }
}
