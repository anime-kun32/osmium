//! osmium's NXUI interface in osu!direct: a panel that slides in from the right over the title screen, which runs on behind it,
//! blurred and darkened, in place of a background of its own. A child of `direct` (only NXUI's own code lives here; `direct.rs`
//! keeps stable's and calls in where NXUI changes it).
use super::*;
use crate::extras::nxui::{out_quint, SWITCH_MS};

impl Direct {
    /// Back to the title screen, the panel sliding out over `SWITCH_MS` (then `nxui_left`). False: it isn't a panel (the caller
    /// fades out as stable does).
    pub fn nxui_leave(&mut self, now: f64) -> bool {
        if self.nxui_behind.is_none() {
            return false;
        }
        self.nxui_out.get_or_insert(now);
        true
    }
    pub fn nxui_left(&self, now: f64) -> bool {
        self.nxui_out.is_some_and(|t| now - t >= SWITCH_MS)
    }

    /// How far the panel is in (0: off the right edge, 1: in place).
    fn nxui_in(&self, now: f64) -> f32 {
        match self.nxui_out {
            Some(t) => 1.0 - out_quint((now - t) / SWITCH_MS),
            None => out_quint((now - self.nxui_at) / SWITCH_MS),
        }
    }

    /// The width of the screen's left side the panel leaves free: what Options' panel covers (so the two cover the screen between
    /// them), less on a narrow screen, where the panel keeps the 510 units its layout needs. 0: not a panel.
    pub(super) fn nxui_off(&self, w: f32, h: f32) -> f32 {
        if self.nxui_behind.is_some() {
            (314.0f32.min(w / h * 480.0 - 510.0)).max(0.0) * h / 480.0
        } else {
            0.0
        }
    }

    /// In place of the background image: the title screen as it draws itself this frame, darkened to half as the panel comes in,
    /// then the panel's backing with the osu!direct tab on its edge, `width` wide and still at the screen's left (what's behind it blurred, under black at 0.4). The
    /// panel's first command; None: not a panel.
    pub(super) fn nxui_backing(&self, cv: &mut Canvas, width: f32, now: f64) -> Option<usize> {
        let behind = self.nxui_behind.as_ref()?;
        let (w, h) = (cv.w as f32, cv.h as f32);
        cv.cmds.extend(behind.iter().cloned());
        cv.rect(0.0, 0.0, w, h, [0.0; 3], 0.5 * self.nxui_in(now), false);
        let from = cv.cmds.len();
        crate::extras::nxui::blur_behind(cv, [0.0, 0.0, width, h], 1.0);
        cv.rect(0.0, 0.0, width, h, [0.0; 3], 0.4, false);
        // a soft shadow off its left edge, as Options' has off its right; not behind the title screen's osu!direct tab, which comes
        // out with the panel on that edge (where that screen has it when the panel is in). It fades with the slide: with the panel off
        // the screen it would still show at the edge
        let r = h / 480.0;
        let tab = self.nxui_tab.as_ref().map(|t| {
            (
                t,
                t.img.w as f32 / t.scale as f32 * 0.625 * r,
                t.img.h as f32 / t.scale as f32 * 0.625 * r,
            )
        });
        let gap = tab.as_ref().map_or(0.0, |t| t.2 / 2.0);
        for (y0, y1) in [(0.0, h / 2.0 - gap), (h / 2.0 + gap, h)] {
            crate::extras::nxui::ramp(cv, [-20.0 * r, y0, 0.0, y1], 0.4 * self.nxui_in(now), true)
        }
        if let Some((t, tw, _)) = tab {
            Self::sprite(cv, t, (-tw / 2.0, h / 2.0), 1.0, WHITE, 1.0)
        }
        Some(from)
    }

    /// The back button drawn in the panel's corner (a long sprite hanging off the left: cut at the panel's edge), then the panel
    /// (drawn at the screen's left from command `from`) moved `off` right and to where its slide has it.
    pub(super) fn nxui_place(&self, cv: &mut Canvas, from: usize, off: f32, now: f64) {
        let (w, h) = (cv.w as f32, cv.h as f32);
        cv.cmds.push(Cmd::Clip(Some([0.0, 0.0, w - off, h])));
        self.back.draw(cv, now, 1.0);
        cv.cmds.push(Cmd::Clip(None));
        crate::draw::shift_from(cv, from, (off + (1.0 - self.nxui_in(now)) * (w - off), 0.0));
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
        if b.is_empty() {
            return eprintln!("skip: no assets");
        }
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: false,
        };
        let mut d = Direct::new(&skin, &b, |k| k.into(), None, 0.0);
        assert!(!d.nxui_leave(100.0));
        d.nxui_behind = Some(vec![]);
        assert_eq!((d.nxui_in(0.0), d.nxui_in(SWITCH_MS)), (0.0, 1.0));
        // the search box getting its focus back (the chat closing) doesn't slide it in again
        d.since = 900.0;
        assert_eq!(d.nxui_in(950.0), 1.0);
        assert!(d.nxui_leave(1000.0) && !d.nxui_left(1000.0 + SWITCH_MS / 2.0));
        assert!(d.nxui_in(1100.0) < 1.0 && d.nxui_left(1000.0 + SWITCH_MS));
        // it leaves Options' width free at the left, and a click there goes back
        assert_eq!(
            (d.nxui_off(854.0, 480.0), d.nxui_off(640.0, 480.0)),
            (314.0, 130.0)
        );
        let click = In {
            mouse: (100.0, 100.0),
            buttons: 1,
            wheel: 0.0,
            edits: &[],
            enter: false,
            escape: false,
            taken: false,
            leaving: false,
            chat: false,
        };
        assert_eq!(d.update(2000.0, &click, (854, 480)).1, Action::Back);
    }
}
