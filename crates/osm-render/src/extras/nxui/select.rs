//! osmium's NXUI interface in song select: the switch with the title screen without a fade (the cookie flies between them, the
//! bars slide, lazer's background move). A child of `select` (only NXUI's own code lives here;
//! `select.rs` keeps stable's and calls in where NXUI changes it).
use super::*;
use crate::extras::nxui::{out_quint, SWITCH_MS};

/// The background's move during the switch, as lazer's: (x offset of this screen's background, how much it's enlarged: always,
/// `nxui::bg_zoom`). This one comes in from 50 right (of a 768-high screen) as the title screen's slides 50 left.
impl SongSelect {
    /// A map background the title screen loaded ahead (its key: the map's folder joined with the name it gives).
    pub fn nxui_preloaded(&mut self, path: PathBuf, img: Option<Arc<Image>>) {
        self.images.entry(path).or_insert(img);
    }
}

pub(super) fn bg_move(nx: Option<f32>, w: f32, h: f32) -> (f32, f32) {
    (
        nx.map_or(0.0, |k| 50.0 * h / 768.0 * (1.0 - k)),
        crate::extras::nxui::bg_zoom(w, h),
    )
}

impl SongSelect {
    /// Back to the title screen, sliding out over `SWITCH_MS` (then `nxui_left`). False: no hand-over to go back to (the caller
    /// fades out as stable does).
    pub fn nxui_leave(&mut self, now: f64) -> bool {
        if self.nxui_from.is_none() || !crate::extras::nxui::on() {
            return false;
        }
        self.nxui_leave.get_or_insert(now);
        // (Esc leaves the mode menu open, and it's in none of the groups that slide out)
        self.picker.set_open(now, false);
        true
    }
    /// Going back to the title screen (the caller hands `nxui_live` over each frame).
    pub fn nxui_going_back(&self) -> bool {
        self.nxui_leave.is_some() && self.nxui_from.is_some() && crate::extras::nxui::on()
    }
    pub fn nxui_left(&self, now: f64) -> bool {
        self.nxui_leave.is_some_and(|t| now - t >= SWITCH_MS)
    }

    /// The mouse (window px) is on one of the bottom bar's buttons, the cookie, back button and user panel included: what stays in use
    /// with the mods panel up.
    pub fn nxui_on_bar(&self, mouse: (f32, f32), (w, h): (usize, usize)) -> bool {
        let r = h as f32 / 480.0;
        let m = (mouse.0 / r, mouse.1 / r);
        let vw = w as f32 / r;
        self.on_cookie(vw, m)
            || self.back.contains(m)
            || self
                .button_rects(vw)
                .iter()
                .any(|b| m.0 >= b[0] && m.0 < b[2] && m.1 >= b[1] && m.1 < b[3])
            || self
                .user
                .bounds()
                .is_some_and(|(x, y, bw, bh)| m.0 >= x && m.0 < x + bw && m.1 >= y && m.1 < y + bh)
    }
    /// `buttons` has one not held last frame.
    pub fn nxui_pressed(&self, buttons: i32) -> bool {
        buttons & !self.prev_buttons & 3 != 0
    }

    /// How far the switch with the title screen is (0: the title screen, 1: song select), while it runs.
    pub(super) fn nxui_progress(&self, now: f64) -> Option<f32> {
        if self.nxui_from.is_none() || !crate::extras::nxui::on() {
            return None;
        }
        match self.nxui_leave {
            Some(t) => Some(1.0 - out_quint((now - t) / SWITCH_MS)),
            None if self.nxui_intro => Some(if self.entered.is_nan() {
                0.0
            } else {
                out_quint((now - self.entered) / SWITCH_MS)
            }),
            None => None,
        }
        .filter(|&k| k < 1.0)
    }

    /// How much of this screen's background darkness is left: gone by the end of the switch back, as the title screen (idle then) has none.
    pub(super) fn nxui_lit(&self, nx: Option<f32>) -> f32 {
        nx.filter(|_| self.nxui_leave.is_some()).unwrap_or(1.0)
    }

    /// During the switch, the title screen's background (as it handed it over) under this one's, then a layer for this one to fade in on. True: the caller merges that layer at the progress.
    /// `(px, py, ps)`: the background's parallax (offset, zoom), as on both screens in stable; `tint`: its darkness, which both share (stable's background manager).
    pub(super) fn nxui_under(
        &self,
        cv: &mut Canvas,
        nx: Option<f32>,
        w: f32,
        h: f32,
        (px, py, ps): (f32, f32, f32),
        tint: [f32; 3],
    ) -> bool {
        let (Some(k), Some(from)) = (nx, self.nxui_from.as_ref()) else {
            return false;
        };
        // (going back: the one it picked as the switch started)
        let live = self
            .nxui_live
            .as_ref()
            .filter(|_| self.nxui_leave.is_some());
        let Some(img) = live.unwrap_or(from).bg.clone() else {
            return false;
        };
        let d = 50.0 * h / 768.0 * k;
        let s = (w / img.w as f32).max(h / img.h as f32) * ps * crate::extras::nxui::bg_zoom(w, h);
        cv.cmds.push(Cmd::Sprite {
            img: img.clone(),
            cx: w / 2.0 - px - d,
            cy: h / 2.0 - py,
            w: img.w as f32 * s,
            h: img.h as f32 * s,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint,
            alpha: 1.0,
            additive: false,
        });
        cv.cmds.push(Cmd::Hold { additive: false });
        true
    }

    /// Going back: the title screen's interface (running on behind), under everything here, fading in with the switch.
    pub(super) fn nxui_items(&self, cv: &mut Canvas, nx: Option<f32>) {
        let (Some(k), Some(live)) = (
            nx,
            self.nxui_live
                .as_ref()
                .filter(|_| self.nxui_leave.is_some()),
        ) else {
            return;
        };
        cv.cmds.extend(live.items.iter().cloned().map(|mut c| {
            if let Cmd::Sprite { alpha, .. } | Cmd::Tris { alpha, .. } = &mut c {
                *alpha *= 1.0 - k
            }
            c
        }));
    }

    /// The switch at progress `k`: the bars and everything on them slide in (out) as at play's outro, and the cookie (`cookie`, its
    /// commands) flies between its spot here and the title screen's.
    pub(super) fn nxui_slide(
        &self,
        cv: &mut Canvas,
        sides: &mut Vec<(usize, f32)>,
        cookie: std::ops::Range<usize>,
        k: f32,
        (w, h): (f32, f32),
        vw: f32,
        r: f32,
    ) {
        let Some(from) = self.nxui_from.as_ref() else {
            return;
        };
        let d = 110.0 * (1.0 - k) * r;
        sides.push((cv.cmds.len(), UP));
        for i in 0..sides.len() - 1 {
            let ((a, side), b) = (sides[i], sides[i + 1].0);
            slide(&mut cv.cmds[a..b], d, side * r);
            // (they fade as they go, all but the cookie: a skin's bar art can be far taller than the 110 units it slides, and what
            // was left of it stayed on screen until the switch ended)
            if side.is_nan() {
                continue;
            }
            for (j, c) in cv.cmds[a..b].iter_mut().enumerate() {
                if cookie.contains(&(a + j)) {
                    continue;
                }
                if let Cmd::Sprite { alpha, .. } | Cmd::Tris { alpha, .. } = c {
                    *alpha *= k
                }
            }
        }
        sides.pop();
        // (the cookie, in a sliding group, back where it was; then moved: in from the title screen's, out to its middle)
        slide(&mut cv.cmds[cookie.clone()], -d, DOWN);
        // going back: to where the title screen (running on behind) draws its cookie this frame, with its live extras; without it, its
        // middle less its parallax, (mouse - centre) / 60
        let live = self
            .nxui_live
            .as_ref()
            .filter(|_| self.nxui_leave.is_some());
        let par = self
            .inputs
            .last()
            .filter(|_| from.parallax)
            .map_or((0.0, 0.0), |i| {
                ((i.x - w / 2.0) / 60.0, (i.y - h / 2.0) / 60.0)
            });
        let (tx, ty, ts) = match live {
            Some(l) => l.cookie,
            None if self.nxui_leave.is_some() => (w / 2.0 - par.0, h / 2.0 - par.1, 1.05),
            None => from.cookie,
        };
        let from = live.unwrap_or(from);
        let (sx, sy) = ((vw - 40.0) * r, self.cookie_y() * r);
        let s = ts / 0.45 + (1.0 - ts / 0.45) * k;
        // (coming in, it drops faster than it goes right: a curve into the corner)
        let ky = if self.nxui_leave.is_none() {
            1.0 - (1.0 - k).powf(1.6)
        } else {
            k
        };
        let to = (tx + (sx - tx) * k, ty + (sy - ty) * ky);
        zoom(&mut cv.cmds[cookie.clone()], (sx, sy), to, s);
        // the title screen's shockwaves and visualiser (under the cookie) and ghost logo (over it), flying with it and fading out
        // (in, going back)
        let (hx, hy, hs) = from.cookie;
        let extras = |list: &[Cmd]| {
            let mut v = list.to_vec();
            zoom(&mut v, (hx, hy), to, 0.45 * s / hs);
            for c in &mut v {
                if let Cmd::Sprite { alpha, .. } | Cmd::Tris { alpha, .. } = c {
                    *alpha *= 1.0 - k
                }
            }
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
            Cmd::Sprite { cx, cy, w, h, .. } => {
                (*cx, *cy) = pt((*cx, *cy));
                (*w, *h) = (*w * s, *h * s)
            }
            Cmd::Tris { pts, .. } => pts.iter_mut().for_each(|p| *p = pt(*p)),
            _ => {}
        }
    }
}

/// The mode menu as a fan out of the Mode button, like a stack in the Mac's Dock: discs with the mode's icon along an arc bending
/// right, each more tilted than the one under it, the name in a pill left of it. All in units.
const FAN_DISC: f32 = 27.0;
/// how long the picked mode's icon takes to zoom out
const BURST_MS: f64 = 500.0;
/// and its row to turn into the Mode button's icon
const FLY_MS: f64 = 200.0;
/// the Mode button's reel of modes: how far apart they are (units), how far off its place one has faded out, and its spring (a little
/// past the mode and back: ~10 %, there in about 0.2 s)
const REEL_GAP: f32 = 32.0;
const REEL_FADE: f32 = 22.0;
const REEL_FREQ: f32 = 16.0;
const REEL_DAMP: f32 = 0.6;

/// The reel's place and speed `t` s after it was let go at `(x, v)` towards mode `to`. Letting it go again from there, however soon,
/// carries both on, so fast switches are one movement.
fn reel_at((x, v): (f32, f32), to: f32, t: f32) -> (f32, f32) {
    let (k, w) = (
        REEL_FREQ * REEL_DAMP,
        REEL_FREQ * (1.0 - REEL_DAMP * REEL_DAMP).sqrt(),
    );
    let a = x - to;
    let b = (v + k * a) / w;
    let ((s, c), e) = ((w * t).sin_cos(), (-k * t).exp());
    (
        to + e * (a * c + b * s),
        e * ((b * w - k * a) * c - (a * w + k * b) * s),
    )
}

/// How far each mode's big icon has faded in, `ms` after mode `cur` was switched to from there (300 ms all the way).
fn big_at(from: [f32; 4], cur: usize, ms: f64) -> [f32; 4] {
    let d = (ms / 300.0) as f32;
    std::array::from_fn(|i| (from[i] + if i == cur { d } else { -d }).clamp(0.0, 1.0))
}

/// An icon's alpha that far off its place: gone at the button's sides.
pub(super) fn side_alpha(x: f32) -> f32 {
    (1.0 - x.abs() / REEL_FADE).clamp(0.0, 1.0)
}

/// an icon's longer side on its disc
const FAN_ICON: f32 = FAN_DISC * 1.3;
const FAN_PILL: f32 = 11.0;
/// the arc's radius, and how far along it the first disc and each one after are
const BEND: f32 = 620.0;
const FAN_FIRST: f32 = 45.0;
const FAN_STEP: f32 = 61.0;
/// from a disc's centre to its pill's right end, and to the longest pill's left end
const FAN_GAP: f32 = FAN_DISC + 5.0;
const FAN_LEFT: f32 = FAN_GAP + 78.0;

/// Mode `i`'s disc centre and tilt, `u` of the way out (0: behind the button, over 1: overshooting), for a button at `x0`.
fn fan_at(i: usize, x0: f32, u: f32) -> (f32, f32, f32) {
    let ang = (FAN_FIRST + FAN_STEP * i as f32) * u / BEND;
    (
        x0 + 28.8 + BEND * (1.0 - ang.cos()),
        430.0 - BEND * ang.sin(),
        ang,
    )
}

/// The mouse `m` is on mode `i`'s row of the open fan: its slice of the arc, halfway to the next ones (no gaps between them), from a
/// little left of the names to a little right of the discs.
pub(super) fn on_fan(i: usize, x0: f32, m: (f32, f32)) -> bool {
    // from the arc's centre
    let (dx, dy) = (x0 + 28.8 + BEND - m.0, 430.0 - m.1);
    let along = dy.atan2(dx) * BEND - FAN_FIRST - FAN_STEP * i as f32;
    (-FAN_STEP / 2.0..FAN_STEP / 2.0).contains(&along)
        && (-FAN_DISC - 16.0..=FAN_LEFT + 14.0).contains(&(dx.hypot(dy) - BEND))
}

/// A white pill (a disc when square) `w` x `h` px, with soft edges.
fn pill_img(w: u32, h: u32) -> Image {
    let (hw, hh) = (w as f32 / 2.0, h as f32 / 2.0);
    let rad = hw.min(hh) - 1.0;
    Image {
        w,
        h,
        rgba: (0..w * h)
            .flat_map(|i| {
                let (x, y) = (
                    ((i % w) as f32 + 0.5 - hw).abs(),
                    ((i / w) as f32 + 0.5 - hh).abs(),
                );
                let d = (x - (hw - 1.0 - rad))
                    .max(0.0)
                    .hypot((y - (hh - 1.0 - rad)).max(0.0))
                    - rad;
                [255, 255, 255, ((0.5 - d).clamp(0.0, 1.0) * 255.0) as u8]
            })
            .collect(),
    }
}

impl Picker {
    /// How far out mode `i` is in the fan (0: behind the button, 1: in place), each a little after the one under it, overshooting;
    /// closing pulls them all in at once. Turns back from where it is.
    pub(super) fn fan_out(&self, i: usize, now: f64) -> f32 {
        let (from, t) = (self.fan[i], (now - self.at) as f32);
        if self.open {
            from + (1.0 - from) * out_back((t - 35.0 * i as f32) / 300.0)
        } else {
            from * (1.0 - crate::skinned::ease_out(t / 180.0))
        }
    }
}

impl SongSelect {
    /// How far each mode's big background icon has faded in (stable's current one is there at once).
    pub(super) fn nxui_big(&self, now: f64) -> [f32; 4] {
        let cur = self.play_mode.clamp(0, 3) as usize;
        if !crate::extras::nxui::on() || self.mode_at.is_nan() {
            return std::array::from_fn(|i| (i == cur || !crate::extras::nxui::on()) as i32 as f32);
        }
        big_at(self.picker.big, cur, now - self.mode_at)
    }

    /// The big icons of the modes switched away from, still fading out.
    pub(super) fn nxui_big_old(&self, cv: &mut Canvas, now: f64, vw: f32) {
        let r = cv.h as f32 / 480.0;
        for (i, a) in self
            .nxui_big(now)
            .into_iter()
            .enumerate()
            .filter(|&(i, a)| i as i32 != self.play_mode && a > 0.0)
        {
            if let Some(m) = &self.tex.mode_big[i] {
                put_add(
                    cv,
                    m,
                    vw / 2.0,
                    240.0,
                    (0.5, 0.5),
                    1.0,
                    WHITE,
                    self.mode_alpha(now) * 70.0 / 255.0 * a,
                    r,
                )
            }
        }
    }

    /// The mode menu's fan (in `draw_picker`'s place): the modes come out from behind the bar one after another.
    pub(super) fn nxui_fan(&mut self, cv: &mut Canvas, now: f64, vw: f32) {
        let out: [f32; 4] = std::array::from_fn(|i| self.picker.fan_out(i, now));
        let burst = self.picker.burst.filter(|b| now - b.1 < BURST_MS);
        let x0 = self.button_rects(vw).first().map_or(140.0, |b| b[0]);
        // (the furthest first, so they come out from under the nearer ones; the picked one is on its way to the button instead)
        for i in (0..4).rev() {
            let u = out[i];
            if u <= 0.0 || !self.picker.open && burst.is_some_and(|b| b.0 == i) {
                continue;
            }
            let a = (u * 2.0).min(1.0);
            self.nxui_row(cv, i, fan_at(i, x0, u), 0.4 + 0.6 * u, (a, a), now)
        }
    }

    /// The picked mode's icon zooms out of its place while the fan folds, over all of it and the row on its way to the button (at `x0`),
    /// as the big one in the middle does on Play (additive, turning sky blue, scale 1 -> 2, a slight turn), but quicker and from full
    /// brightness.
    pub(super) fn nxui_burst(&self, cv: &mut Canvas, now: f64, x0: f32) {
        let burst = self
            .picker
            .burst
            .filter(|b| crate::extras::nxui::on() && now - b.1 < BURST_MS);
        let Some((at, i, (sp, _))) =
            burst.and_then(|(i, at)| Some((at, i, self.tex.mode_med[i].as_ref()?)))
        else {
            return;
        };
        let r = cv.h as f32 / 480.0;
        let p = ((now - at) / BURST_MS) as f32;
        let (cx, cy, ang) = fan_at(i, x0, 1.0);
        let (w, h) = (sp.img.w as f32, sp.img.h as f32);
        let k = FAN_ICON * r / w.max(h) * (1.0 + crate::skinned::ease_out(p));
        let tint = lerp_c(WHITE, [135.0, 206.0, 235.0], p).map(|c| c / 255.0);
        cv.cmds.push(Cmd::Sprite {
            img: sp.img.clone(),
            cx: cx * r,
            cy: cy * r,
            w: w * k,
            h: h * k,
            ang: ang + 0.06 * p * p,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint,
            alpha: 1.0 - p,
            additive: true,
        })
    }

    /// Mode `i`'s row at its disc's centre and tilt (units), scaled by `size`: the disc, its icon, the name in its pill. Alphas: the
    /// icon's, the rest's.
    fn nxui_row(
        &mut self,
        cv: &mut Canvas,
        i: usize,
        (cx, cy, ang): (f32, f32, f32),
        size: f32,
        (icon_a, a): (f32, f32),
        now: f64,
    ) {
        let r = cv.h as f32 / 480.0;
        let px = 13.0 * r;
        let mut img = |key: usize, make: &dyn Fn() -> Option<Image>| {
            let key = (key, px.to_bits());
            if !self.picker.labels.contains_key(&key) {
                self.picker.labels.insert(key, Arc::new(make()?));
            }
            self.picker.labels.get(&key).cloned()
        };
        let font = self.fonts.get(&Face::Bold);
        let disc = img(8, &|| {
            let d = (FAN_DISC * 2.0 * r) as u32 + 2;
            Some(pill_img(d, d))
        });
        let name = img(i, &|| gdi_text(font?, MODE_NAMES[i], px, true));
        let pill = name.as_ref().and_then(|n| {
            img(4 + i, &|| {
                Some(pill_img(
                    n.w + (14.0 * r) as u32,
                    (FAN_PILL * 2.0 * r) as u32,
                ))
            })
        });
        let c = self.picker.colour(i, now);
        let (sc, dx) = self.picker.hover_anim(i, now);
        let (sn, cs) = ang.sin_cos();
        // `x`: along the row from the disc's centre, in units
        let mut put = |img: Arc<Image>, x: f32, w: f32, h: f32, tint: [f32; 3], alpha: f32| {
            cv.cmds.push(Cmd::Sprite {
                img,
                cx: (cx + x * size * cs) * r,
                cy: (cy + x * size * sn) * r,
                w: w * size,
                h: h * size,
                ang,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint,
                alpha,
                additive: false,
            })
        };
        let (back, ba) = (
            [c[0] / 255.0, c[1] / 255.0, c[2] / 255.0],
            a * (c[3] / 255.0).max(0.75),
        );
        if let Some(d) = disc {
            let w = d.w as f32;
            put(d, 0.0, w, w, back, ba)
        }
        if let Some((sp, _)) = &self.tex.mode_med[i] {
            // (fitted to the disc: a skin's can be any size)
            let (w, h) = (sp.img.w as f32, sp.img.h as f32);
            let k = FAN_ICON * r / w.max(h) * sc;
            put(sp.img.clone(), 0.0, w * k, h * k, [1.0; 3], icon_a)
        }
        if let (Some(name), Some(pill)) = (name, pill) {
            let (pw, ph) = (pill.w as f32, pill.h as f32);
            let x = -FAN_GAP - dx * 0.4 - pw / 2.0 / r;
            put(pill, x, pw, ph, back, ba);
            let (nw, nh) = (name.w as f32, name.h as f32);
            put(name, x, nw, nh, [1.0; 3], a)
        }
    }

    /// The Mode button's icon's scale after a pick from the fan (None: the mode was changed some other way since): stable's elastic pop,
    /// from where it first reaches full size, going from the pick on (the row on its way there bounces by it too).
    /// A mode picked by its key slides in at full size.
    pub(super) fn nxui_pop(&self, now: f64) -> Option<f32> {
        if !crate::extras::nxui::on() {
            return None;
        }
        match self.picker.burst.filter(|b| !(b.1 < self.mode_at)) {
            Some((_, at)) => Some(crate::back::out_elastic(
                0.075 + ((now - at) / 1000.0).max(0.0) as f32,
            )),
            None => (!self.mode_at.is_nan()).then_some(1.0),
        }
    }

    /// How lit bottom button `i` stays by itself: the Mods one while its panel is up, coming and going with it.
    pub(super) fn nxui_button_lit(&self, i: usize) -> f32 {
        if i == 1 {
            self.nxui_drop
        } else {
            0.0
        }
    }

    /// The Mode button's reel of modes: its place and speed.
    pub(super) fn nxui_reel(&self, now: f64) -> (f32, f32) {
        let to = self.play_mode as f32;
        if self.mode_at.is_nan() {
            (to, 0.0)
        } else {
            reel_at(self.picker.reel, to, ((now - self.mode_at) / 1000.0) as f32)
        }
    }

    /// How far right of its place on the button mode `i`'s icon is.
    pub(super) fn nxui_reel_x(&self, i: usize, now: f64) -> f32 {
        if crate::extras::nxui::on() {
            (i as f32 - self.nxui_reel(now).0) * REEL_GAP
        } else {
            0.0
        }
    }

    /// The other modes' icons passing by on the Mode button (its left end at `x0`).
    pub(super) fn nxui_reel_others(&self, cv: &mut Canvas, now: f64, x0: f32) {
        if !crate::extras::nxui::on() {
            return;
        }
        for i in (0..4).filter(|&i| i as i32 != self.play_mode) {
            let (x, r) = (self.nxui_reel_x(i, now), cv.h as f32 / 480.0);
            if side_alpha(x) <= 0.0 {
                continue;
            }
            if let Some(m) = &self.tex.mode_btn[i] {
                put_add(
                    cv,
                    m,
                    x0 + 28.8 + x,
                    445.0,
                    (0.5, 0.5),
                    1.0,
                    WHITE,
                    side_alpha(x),
                    r,
                )
            }
        }
    }

    /// The row picked from the fan on its way to the Mode button (its left end at `x0`), over the bar: turning upright and shrinking to
    /// the button's icon as it goes, its disc and name fading, then its icon fading into the button's. True: the button's own icon is
    /// drawn here meanwhile.
    pub(super) fn nxui_fly(&mut self, cv: &mut Canvas, now: f64, x0: f32) -> bool {
        let Some((i, at)) = self
            .picker
            .burst
            .filter(|b| crate::extras::nxui::on() && now - b.1 < FLY_MS && !(b.1 < self.mode_at))
        else {
            return false;
        };
        let r = cv.h as f32 / 480.0;
        // off at once, then a long soft landing; the fades go by it too
        let p = crate::extras::nxui::out_quint((now - at) / FLY_MS);
        let units = |sp: &Sp| {
            (
                sp.img.w as f32 / sp.scale as f32 * 0.625,
                sp.img.h as f32 / sp.scale as f32 * 0.625,
            )
        };
        let btn = self.tex.mode_btn[i].clone();
        // (a skin can blank the button's icon: then it only shrinks away there)
        let end = btn
            .as_ref()
            .map(|b| {
                let (w, h) = units(b);
                w.max(h)
            })
            .filter(|&s| s > 4.0)
            .unwrap_or(20.0);
        let from = fan_at(i, x0, 1.0);
        // (coming in from the side the mode is on)
        let side = self.nxui_reel_x(i, now).clamp(-REEL_GAP, REEL_GAP);
        let pos = (
            from.0 + (x0 + 28.8 + side - from.0) * p,
            from.1 + (445.0 - from.1) * p,
            from.2 * (1.0 - p),
        );
        let size = (1.0 + (end / FAN_ICON - 1.0) * p) * self.nxui_pop(now).unwrap_or(1.0);
        let mix = ((p - 0.55) / 0.45).clamp(0.0, 1.0);
        let new = at == self.mode_at;
        self.nxui_row(cv, i, pos, size, (1.0 - mix, (1.0 - p * 1.3).max(0.0)), now);
        if let Some(b) = btn.filter(|_| new) {
            let ((w, h), k) = (units(&b), size * FAN_ICON / end * r);
            cv.cmds.push(Cmd::Sprite {
                img: b.img,
                cx: pos.0 * r,
                cy: pos.1 * r,
                w: w * k,
                h: h * k,
                ang: pos.2,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: mix,
                additive: true,
            })
        }
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fan_bends_right_and_takes_the_mouse_on_its_own_row() {
        let at: Vec<_> = (0..4).map(|i| fan_at(i, 140.0, 1.0)).collect();
        assert!(at
            .windows(2)
            .all(|w| w[1].0 > w[0].0 && w[1].1 < w[0].1 - FAN_DISC * 2.0 && w[1].2 > w[0].2));
        for (i, &(x, y, ang)) in at.iter().enumerate() {
            let label = (x - 60.0 * ang.cos(), y - 60.0 * ang.sin());
            for m in [(x, y), label] {
                for j in 0..4 {
                    assert_eq!(on_fan(j, 140.0, m), i == j)
                }
            }
        }
        assert!(!on_fan(0, 140.0, (168.8, 440.0)), "the Mode button");
        // no gaps: between two names, between two discs
        for back in [0.0, 80.0] {
            let p = |i: usize| {
                (
                    at[i].0 - back * at[i].2.cos(),
                    at[i].1 - back * at[i].2.sin(),
                )
            };
            for i in 0..3 {
                let (a, b) = (p(i), p(i + 1));
                for k in 0..=20 {
                    let k = k as f32 / 20.0;
                    assert_eq!(
                        (0..4)
                            .filter(|&j| on_fan(
                                j,
                                140.0,
                                (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k)
                            ))
                            .count(),
                        1
                    )
                }
            }
        }
    }

    #[test]
    fn the_reel_goes_a_little_past_and_back() {
        for (from, to) in [(0.0, 1.0f32), (3.0, 0.0)] {
            let d: f32 = to - from;
            let x = |t| (reel_at((from, 0.0), to, t).0 - to) / d;
            assert!(x(0.0) == -1.0 && x(0.25) > 0.05 && x(0.25) < 0.12 && x(0.8).abs() < 0.01);
        }
    }

    #[test]
    fn fast_switches_carry_the_reel_on() {
        // osu!, then three modes 40 ms apart: no jump in place or speed as each comes, at most two icons on the button, and it ends right
        let (mut st, mut to, mut last) = ((0.0, 0.0), 2.0, 0.0);
        for k in 0..600 {
            if let Some(m) = [(40, 1.0), (80, 3.0)]
                .iter()
                .find(|m| m.0 == k)
                .map(|m| m.1)
            {
                to = m
            }
            st = reel_at(st, to, 0.001);
            assert!((st.0 - last).abs() < 0.05, "{k} ms");
            last = st.0;
            assert!(
                (0..4)
                    .filter(|&i| side_alpha((i as f32 - st.0) * REEL_GAP) > 0.0)
                    .count()
                    <= 2
            );
        }
        assert!((st.0 - 3.0).abs() < 0.02);
        // and the big icons' fades too
        let w = big_at(big_at([1.0, 0.0, 0.0, 0.0], 2, 90.0), 1, 0.0);
        assert!((w[0] - 0.7).abs() < 1e-5 && (w[2] - 0.3).abs() < 1e-5 && w[1] == 0.0);
    }

    #[test]
    fn the_buttons_pop_starts_at_full_size_and_grows() {
        let e = crate::back::out_elastic;
        assert!((e(0.075) - 1.0).abs() < 0.02 && e(0.12) > 1.1 && (e(1.0) - 1.0).abs() < 0.01);
    }

    #[test]
    fn the_fan_turns_back_from_where_it_is() {
        let mut p = Picker::default();
        assert_eq!(p.fan_out(0, 1000.0), 0.0);
        p.set_open(1000.0, true);
        let half: Vec<_> = (0..4).map(|i| p.fan_out(i, 1080.0)).collect();
        assert!(half.windows(2).all(|w| w[0] >= w[1]) && half[0] > 0.3 && half[3] == 0.0);
        p.set_open(1080.0, false);
        for i in 0..4 {
            assert_eq!(p.fan_out(i, 1080.0), half[i])
        }
        assert_eq!(p.fan_out(0, 1300.0), 0.0);
        p.set_open(1300.0, true);
        for i in 0..4 {
            assert!((p.fan_out(i, 2000.0) - 1.0).abs() < 1e-6)
        }
    }
}
