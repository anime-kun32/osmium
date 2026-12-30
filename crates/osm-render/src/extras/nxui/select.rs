//! osmium's NXUI interface in song select: the switch with the title screen without a fade (the cookie flies between them, the
//! bars slide, lazer's background move). A child of `select` (only NXUI's own code lives here;
//! `select.rs` keeps stable's and calls in where NXUI changes it).
use super::*;
use crate::extras::nxui::{out_quint, SWITCH_MS};

/// The background's move during the switch, as lazer's: (x offset of this screen's background, how much it's enlarged: always,
/// `nxui::bg_zoom`). This one comes in from 50 right (of a 768-high screen) as the title screen's slides 50 left.
impl SongSelect {
    /// A map background the title screen loaded ahead (its key: the map's folder joined with the name it gives).
    pub fn nxui_preloaded(&mut self, path: PathBuf, img: Option<Arc<Image>>) { self.images.entry(path).or_insert(img); }
}

pub(super) fn bg_move(nx: Option<f32>, w: f32, h: f32) -> (f32, f32) {
    (nx.map_or(0.0, |k| 50.0 * h / 768.0 * (1.0 - k)), crate::extras::nxui::bg_zoom(w, h))
}

impl SongSelect {
    /// Back to the title screen, sliding out over `SWITCH_MS` (then `nxui_left`). False: no hand-over to go back to (the caller
    /// fades out as stable does).
    pub fn nxui_leave(&mut self, now: f64) -> bool {
        if self.nxui_from.is_none() || !crate::extras::nxui::on() { return false }
        self.nxui_leave.get_or_insert(now);
        // (Esc leaves the mode menu open, and it's in none of the groups that slide out)
        self.picker.set_open(now, false);
        true
    }
    /// Going back to the title screen (the caller hands `nxui_live` over each frame).
    pub fn nxui_going_back(&self) -> bool { self.nxui_leave.is_some() && self.nxui_from.is_some() && crate::extras::nxui::on() }
    pub fn nxui_left(&self, now: f64) -> bool { self.nxui_leave.is_some_and(|t| now - t >= SWITCH_MS) }

    /// The mouse (window px) is on one of the bottom bar's buttons, the cookie, back button and user panel included: what stays in use
    /// with the mods panel up.
    pub fn nxui_on_bar(&self, mouse: (f32, f32), (w, h): (usize, usize)) -> bool {
        let r = h as f32 / 480.0;
        let m = (mouse.0 / r, mouse.1 / r);
        let vw = w as f32 / r;
        self.on_cookie(vw, m) || self.back.contains(m)
            || self.button_rects(vw).iter().any(|b| m.0 >= b[0] && m.0 < b[2] && m.1 >= b[1] && m.1 < b[3])
            || self.user.bounds().is_some_and(|(x, y, bw, bh)| m.0 >= x && m.0 < x + bw && m.1 >= y && m.1 < y + bh)
    }
    /// `buttons` has one not held last frame.
    pub fn nxui_pressed(&self, buttons: i32) -> bool { buttons & !self.prev_buttons & 3 != 0 }

    /// How far the switch with the title screen is (0: the title screen, 1: song select), while it runs.
    pub(super) fn nxui_progress(&self, now: f64) -> Option<f32> {
        if self.nxui_from.is_none() || !crate::extras::nxui::on() { return None }
        match self.nxui_leave {
            Some(t) => Some(1.0 - out_quint((now - t) / SWITCH_MS)),
            None if self.nxui_intro => Some(if self.entered.is_nan() { 0.0 } else { out_quint((now - self.entered) / SWITCH_MS) }),
            None => None,
        }.filter(|&k| k < 1.0)
    }

    /// How much of this screen's background darkness is left: gone by the end of the switch back, as the title screen (idle then) has none.
    pub(super) fn nxui_lit(&self, nx: Option<f32>) -> f32 { nx.filter(|_| self.nxui_leave.is_some()).unwrap_or(1.0) }

    /// During the switch, the title screen's background (as it handed it over) under this one's, then a layer for this one to fade in on. True: the caller merges that layer at the progress.
    /// `(px, py, ps)`: the background's parallax (offset, zoom), as on both screens in stable; `tint`: its darkness, which both share (stable's background manager).
    pub(super) fn nxui_under(&self, cv: &mut Canvas, nx: Option<f32>, w: f32, h: f32, (px, py, ps): (f32, f32, f32), tint: [f32; 3]) -> bool {
        let (Some(k), Some(from)) = (nx, self.nxui_from.as_ref()) else { return false };
        // (going back: the one it picked as the switch started)
        let live = self.nxui_live.as_ref().filter(|_| self.nxui_leave.is_some());
        let Some(img) = live.unwrap_or(from).bg.clone() else { return false };
        let d = 50.0 * h / 768.0 * k;
        let s = (w / img.w as f32).max(h / img.h as f32) * ps * crate::extras::nxui::bg_zoom(w, h);
        cv.cmds.push(Cmd::Sprite { img: img.clone(), cx: w / 2.0 - px - d, cy: h / 2.0 - py, w: img.w as f32 * s, h: img.h as f32 * s, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint, alpha: 1.0, additive: false });
        cv.cmds.push(Cmd::Hold { additive: false });
        true
    }

    /// Going back: the title screen's interface (running on behind), under everything here, fading in with the switch.
    pub(super) fn nxui_items(&self, cv: &mut Canvas, nx: Option<f32>) {
        let (Some(k), Some(live)) = (nx, self.nxui_live.as_ref().filter(|_| self.nxui_leave.is_some())) else { return };
        cv.cmds.extend(live.items.iter().cloned().map(|mut c| {
            if let Cmd::Sprite { alpha, .. } | Cmd::Tris { alpha, .. } = &mut c { *alpha *= 1.0 - k }
            c
        }));
    }

    /// The switch at progress `k`: the bars and everything on them slide in (out) as at play's outro, and the cookie (`cookie`, its
    /// commands) flies between its spot here and the title screen's.
    pub(super) fn nxui_slide(&self, cv: &mut Canvas, sides: &mut Vec<(usize, f32)>, cookie: std::ops::Range<usize>, k: f32, (w, h): (f32, f32), vw: f32, r: f32) {
        let Some(from) = self.nxui_from.as_ref() else { return };
        let d = 110.0 * (1.0 - k) * r;
        sides.push((cv.cmds.len(), UP));
        for i in 0..sides.len() - 1 {
            let ((a, side), b) = (sides[i], sides[i + 1].0);
            slide(&mut cv.cmds[a..b], d, side * r);
            // (they fade as they go, all but the cookie: a skin's bar art can be far taller than the 110 units it slides, and what
            // was left of it stayed on screen until the switch ended)
            if side.is_nan() { continue }
            for (j, c) in cv.cmds[a..b].iter_mut().enumerate() {
                if cookie.contains(&(a + j)) { continue }
                if let Cmd::Sprite { alpha, .. } | Cmd::Tris { alpha, .. } = c { *alpha *= k }
            }
        }
        sides.pop();
        // (the cookie, in a sliding group, back where it was; then moved: in from the title screen's, out to its middle)
        slide(&mut cv.cmds[cookie.clone()], -d, DOWN);
        // going back: to where the title screen (running on behind) draws its cookie this frame, with its live extras; without it, its
        // middle less its parallax, (mouse - centre) / 60
        let live = self.nxui_live.as_ref().filter(|_| self.nxui_leave.is_some());
        let par = self.inputs.last().filter(|_| from.parallax).map_or((0.0, 0.0), |i| ((i.x - w / 2.0) / 60.0, (i.y - h / 2.0) / 60.0));
        let (tx, ty, ts) = match live { Some(l) => l.cookie, None if self.nxui_leave.is_some() => (w / 2.0 - par.0, h / 2.0 - par.1, 1.05), None => from.cookie };
        let from = live.unwrap_or(from);
        let (sx, sy) = ((vw - 40.0) * r, self.cookie_y() * r);
        let s = ts / 0.45 + (1.0 - ts / 0.45) * k;
        let to = (tx + (sx - tx) * k, ty + (sy - ty) * k);
        zoom(&mut cv.cmds[cookie.clone()], (sx, sy), to, s);
        // the title screen's shockwaves and visualiser (under the cookie) and ghost logo (over it), flying with it and fading out
        // (in, going back)
        let (hx, hy, hs) = from.cookie;
        let extras = |list: &[Cmd]| {
            let mut v = list.to_vec();
            zoom(&mut v, (hx, hy), to, 0.45 * s / hs);
            for c in &mut v { if let Cmd::Sprite { alpha, .. } | Cmd::Tris { alpha, .. } = c { *alpha *= 1.0 - k } }
            v
        };
        let (under, over) = (extras(&from.under), extras(&from.over));
        let end = cookie.end + under.len();
        cv.cmds.splice(cookie.start..cookie.start, under);
        cv.cmds.splice(end..end, over);
    }
}

/// `cmds` scaled by `s` about `from`, then moved there to `to` (the cookie between screens).
fn zoom(cmds: &mut [Cmd], from: (f32, f32), to: (f32, f32), s: f32) {
    let pt = |(x, y): (f32, f32)| (to.0 + (x - from.0) * s, to.1 + (y - from.1) * s);
    for c in cmds {
        match c {
            Cmd::Sprite { cx, cy, w, h, .. } => { (*cx, *cy) = pt((*cx, *cy)); (*w, *h) = (*w * s, *h * s) }
            Cmd::Tris { pts, .. } => pts.iter_mut().for_each(|p| *p = pt(*p)),
            _ => {}
        }
    }
}
