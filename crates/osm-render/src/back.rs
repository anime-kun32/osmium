//! The "back" button without a skin `menu-back`, shared by song select and the options panel: two `back-button-layer`s
//! (field 12, BottomRight, (238,51,153); the upper one turns (187,17,119) on hover), FontAwesome chevron_circle_left 18 and "back" 15 (Aller Light from 20 pt, i.e. H ≥ 1024).
//! Hover slides them out over 600 ms (OutElastic), leaving slides back over 600, a click over 400 (InOutBack); every slide and colour
//! fade starts from where the sprites are at that moment, one frame in the past (stable's MoveTo/FadeColour).
//! Hover sound `back-button-hover` else "menuclick", click `back-button-click` else "menuback": the user skin's first of the two, else
//! the first built-in one.
//! With a skin `menu-back` (animation frames `menu-back-N`, skin or built-in; not for the options panel / key bindings) it is that animation
//! instead: BottomLeft at (0, 480) of the 640 field, plus an additive copy on top (alpha 0.01 at first) that fades from its current
//! alpha to 0.4 over 250 ms on hover (to 1/255 on leave); both loop one pass per second (or skin.ini AnimationFramerate) from the button's creation.
use crate::draw::{Canvas, Cmd};
use crate::skinned::Sp;
use osm_assets::{Image, Resources, SkinLookup};
use std::{cell::RefCell, sync::Arc};

const PINK: [f32; 3] = [238.0, 51.0, 153.0];
const DARK_PINK: [f32; 3] = [187.0, 17.0, 119.0];

pub struct BackButton {
    layer: Option<Sp>,
    /// skin `menu-back` frames, ms per frame, animation start (first update)
    anim: Vec<Sp>,
    delay: f64,
    born: f64,
    font: Option<fontdue::Font>,
    /// Aller Light: pSpriteText's face from 20 pt up
    light: Option<fontdue::Font>,
    awesome: Option<fontdue::Font>,
    /// rendered "back" and chevron for a window height
    text: RefCell<Option<(usize, Option<Arc<Image>>, Option<Arc<Image>>)>>,
    pub(crate) hovered: bool,
    /// hover-expanded (a click contracts it while still hovered)
    expanded: bool,
    /// slide: 0 = contracted, 1 = expanded (overshoots with the easing); every sprite's x is linear in it
    slide: Tween<f32>,
    /// upper layer colour
    colour: Tween<[f32; 3]>,
    /// additive copy's alpha (skin `menu-back`)
    glow: Tween<f32>,
    /// last update time, for stable's "one frame ago" tween starts
    prev_t: f64,
    /// heartbeat: last beat index seen; running pulse (start, from scale, duration)
    beat: Option<i64>,
    pulse: Option<(f64, f32, f64)>,
}

#[derive(Clone, Copy)]
enum Ease {
    Linear,
    OutElastic,
    InOutBack,
}

#[derive(Clone, Copy)]
struct Tween<T> {
    from: T,
    to: T,
    t0: f64,
    dur: f64,
    ease: Ease,
}

impl<T: Copy + Lerp> Tween<T> {
    fn at(v: T) -> Self {
        Self {
            from: v,
            to: v,
            t0: 0.0,
            dur: 0.0,
            ease: Ease::Linear,
        }
    }
    fn value(&self, now: f64) -> T {
        if self.dur <= 0.0 || now >= self.t0 + self.dur {
            return self.to;
        }
        let x = ((now - self.t0) / self.dur).max(0.0) as f32;
        self.from.lerp(
            self.to,
            match self.ease {
                Ease::Linear => x,
                Ease::OutElastic => out_elastic(x),
                Ease::InOutBack => in_out_back(x),
            },
        )
    }
    /// a new tween from the value at `now`, started at `t0`
    fn retarget(&mut self, now: f64, to: T, t0: f64, end: f64, ease: Ease) {
        *self = Self {
            from: self.value(now),
            to,
            t0,
            dur: end - t0,
            ease,
        }
    }
}

trait Lerp {
    fn lerp(self, to: Self, k: f32) -> Self;
}
impl Lerp for f32 {
    fn lerp(self, to: f32, k: f32) -> f32 {
        self + (to - self) * k
    }
}
// colours are bytes: clamped and truncated like stable's colour tween
impl Lerp for [f32; 3] {
    fn lerp(self, to: Self, k: f32) -> Self {
        std::array::from_fn(|i| (self[i] + (to[i] - self[i]) * k).clamp(0.0, 255.0).trunc())
    }
}

impl BackButton {
    /// `use_skin`: a skin `menu-back` replaces the layers (stable's argument).
    pub fn new(skin: &SkinLookup, res: &[&Resources], use_skin: bool) -> Self {
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        let anim: Vec<Sp> = if use_skin {
            skin.frames("menu-back", true)
                .into_iter()
                .map(|f| Sp {
                    img: Arc::new(f.img),
                    scale: f.scale,
                })
                .collect()
        } else {
            vec![]
        };
        let fps = osm_assets::skin::SkinIni::load(skin.skin_dir.as_deref())
            .get("General", "AnimationFramerate")
            .and_then(|v| v.parse::<i32>().ok())
            .filter(|&f| f > 0);
        let delay = 1000.0 / fps.map_or(anim.len().max(1) as f64, |f| f as f64);
        Self {
            anim,
            delay,
            born: f64::NAN,
            layer: skin
                .find_in("back-button-layer", osm_assets::Source::Builtin)
                .map(|f| Sp {
                    img: Arc::new(f.img),
                    scale: f.scale,
                }),
            font: font("Aller"),
            light: font("Aller_Lt"),
            awesome: font("FontAwesome"),
            text: RefCell::new(None),
            hovered: false,
            expanded: false,
            slide: Tween::at(0.0),
            colour: Tween::at(PINK),
            glow: Tween::at(0.01),
            prev_t: f64::NAN,
            beat: None,
            pulse: None,
        }
    }

    /// Slide out (hover) or back, from the current state: moves start one frame (≥ 1 ms) back, the colour fade one frame back.
    fn set_expanded(&mut self, on: bool, now: f64, dur: f64, ease: Ease) {
        self.expanded = on;
        let frame = if self.prev_t.is_nan() {
            0.0
        } else {
            (now - self.prev_t).floor()
        };
        self.slide.retarget(
            now,
            if on { 1.0 } else { 0.0 },
            now - frame.max(1.0),
            now + dur,
            ease,
        );
        self.colour.retarget(
            now,
            if on { DARK_PINK } else { PINK },
            now - frame,
            now + dur,
            ease,
        );
    }

    #[cfg(test)]
    pub(crate) fn slide_ms(&self) -> f64 {
        self.slide.dur
    }

    /// width of "back" past 38 units widens the lower layer
    fn extra(&self) -> f32 {
        let w = self.font.as_ref().map_or(0.0, |f| {
            crate::select::gdi_width(f, "back", 15.0 * 480.0 / 576.0)
        });
        (w - 38.0).max(0.0)
    }

    /// hit area = the lower layer (BottomRight at x 60, 86 hovered)
    fn rect(&self) -> [f32; 4] {
        if let Some(f) = self.anim.first() {
            return [
                0.0,
                480.0 - f.img.h as f32 / f.scale as f32 * 0.625,
                f.img.w as f32 / f.scale as f32 * 0.625,
                480.0,
            ];
        }
        let (w, h) = self.layer.as_ref().map_or((100.0, 36.25), |b| {
            (
                b.img.w as f32 / b.scale as f32 * 0.625,
                b.img.h as f32 / b.scale as f32 * 0.625,
            )
        });
        // the layer's position as it slides
        let x = 60.0 + 26.0 * self.slide.value(self.prev_t) + self.extra();
        [x - w, 480.0 - h, x, 480.0]
    }

    /// The mouse, at virtual (x, y), is on it.
    pub(crate) fn contains(&self, (x, y): (f32, f32)) -> bool {
        let r = self.rect();
        x >= r[0] && x < r[2] && y >= r[1] && y < r[3]
    }

    /// virtual y of the button's top edge
    pub(crate) fn top(&self) -> f32 {
        self.rect()[1]
    }

    /// Mouse at virtual (x, y), `pressed` = left press this frame, `beat` = (beat index, beat length) of the music (None: no beat).
    /// Returns (hovered, clicked).
    pub fn update(
        &mut self,
        now: f64,
        (x, y): (f32, f32),
        pressed: bool,
        beat: Option<(i64, f64)>,
        sounds: &mut Vec<&'static str>,
    ) -> (bool, bool) {
        if self.born.is_nan() {
            self.born = now
        }
        if self.prev_t.is_nan() {
            self.prev_t = now
        }
        let r = self.rect();
        let hov = x >= r[0] && x < r[2] && y >= r[1] && y < r[3];
        if hov != self.hovered {
            self.hovered = hov;
            // (only while the window has the focus)
            if hov && crate::window_active() {
                sounds.push("back-button-hover|menuclick")
            }
            self.set_expanded(hov, now, 600.0, Ease::OutElastic);
            self.glow.retarget(
                now,
                if hov { 0.4 } else { 1.0 / 255.0 },
                now,
                now + 250.0,
                Ease::Linear,
            );
        }
        let clicked = hov && pressed;
        if clicked {
            crate::click::landed();
            sounds.push("back-button-click|menuback");
            if self.anim.is_empty() {
                self.set_expanded(false, now, 400.0, Ease::InOutBack)
            }
        }
        // heartbeat (the chevron's per-frame hook): when the beat index changes the chevron jumps
        // to 0.9 (1.5 while expanded) and ScaleTo(1, 3 beats, easing 25) starts a quarter beat (and a frame) early, on every beat: its
        // "same tween already running" skip never matches here (the tween spans 3 beats + a frame). Beat lengths are whole ms.
        if let Some((idx, len)) = beat.filter(|b| b.1 > 0.0) {
            if self.beat.is_some_and(|b| b != idx) {
                let (bl, frame) = (len.trunc(), (now - self.prev_t).floor());
                self.pulse = Some((
                    now - frame - (bl / 4.0).floor(),
                    if self.expanded { 1.5 } else { 0.9 },
                    3.0 * bl + frame,
                ));
            }
            self.beat = Some(idx);
        } else {
            self.beat = None
        }
        self.prev_t = now;
        (hov, clicked)
    }

    /// chevron scale at `now`
    fn chevron_scale(&self, now: f64) -> f32 {
        self.pulse.map_or(1.0, |(t0, s0, dur)| {
            s0 + (1.0 - s0) * out_elastic(((now - t0) / dur) as f32)
        })
    }

    pub fn draw(&self, cv: &mut Canvas, now: f64, alpha: f32) {
        let r = cv.h as f32 / 480.0;
        if !self.anim.is_empty() {
            let f = &self.anim[((now - if self.born.is_nan() { now } else { self.born }).max(0.0)
                / self.delay) as usize
                % self.anim.len()];
            let (w, h) = (
                f.img.w as f32 / f.scale as f32 * 0.625 * r,
                f.img.h as f32 / f.scale as f32 * 0.625 * r,
            );
            let glow = self.glow.value(now);
            for (a, add) in [(1.0, false), (glow, true)] {
                cv.cmds.push(Cmd::Sprite {
                    img: f.img.clone(),
                    cx: w / 2.0,
                    cy: 480.0 * r - h / 2.0,
                    w,
                    h,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: a * alpha,
                    additive: add,
                });
            }
            return;
        }
        let Some(b) = &self.layer else { return };
        let k = self.slide.value(now);
        let lerp = |a: f32, bb: f32| a + (bb - a) * k;
        let top_col = self.colour.value(now);
        let extra = self.extra();
        let (lx, l0) = (lerp(60.0, 86.0) + extra, lerp(22.0, 40.0));
        let bottom_right = |cv: &mut Canvas, x: f32, rgb: [f32; 3]| {
            let kk = 0.625 / b.scale as f32 * r;
            let (w, h) = (b.img.w as f32 * kk, b.img.h as f32 * kk);
            cv.cmds.push(Cmd::Sprite {
                img: b.img.clone(),
                cx: x * r - w / 2.0,
                cy: 480.0 * r - h / 2.0,
                w,
                h,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: rgb.map(|v| v / 255.0),
                alpha,
                additive: false,
            });
        };
        bottom_right(cv, lx, PINK);
        bottom_right(cv, l0, top_col);
        let h = cv.h;
        let mut cache = self.text.borrow_mut();
        if cache.as_ref().is_none_or(|c| c.0 != h) {
            // pSpriteText: pt = size · H/768, px = pt · 4/3; white text, so with stable's default text shadow
            let img = |f: &Option<fontdue::Font>, s: &str, size: f32| {
                f.as_ref()
                    .and_then(|f| crate::select::gdi_text(f, s, size * h as f32 / 576.0, true))
                    .map(Arc::new)
            };
            *cache = Some((
                h,
                img(
                    if 15.0 * h as f32 / 768.0 < 20.0 {
                        &self.font
                    } else {
                        &self.light
                    },
                    "back",
                    15.0,
                ),
                img(&self.awesome, "\u{f137}", 18.0),
            ));
        }
        let (_, text, chevron) = cache.as_ref().unwrap();
        // stable: (0, 21) Centre for both; shortcut: drawn 1 unit higher, measured vs stable at 1440p and ~1800p (cause not found, GDI+ box
        // derivation gives the same bitmap), revisit if other pSpriteTexts show the same offset
        let y = (480.0 - 22.0) * r;
        if let Some(c) = chevron {
            let s = self.chevron_scale(now);
            let (w, hh) = (c.w as f32 * s, c.h as f32 * s);
            cv.cmds.push(Cmd::Sprite {
                img: c.clone(),
                cx: lerp(9.166_666, 16.666_666) * r,
                cy: y,
                w,
                h: hh,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha,
                additive: false,
            });
        }
        if let Some(t) = text {
            let (w, hh) = (t.w as f32, t.h as f32);
            cv.cmds.push(Cmd::Sprite {
                img: t.clone(),
                cx: (((lx - l0) / 2.4 + l0) * r - w / 2.0).round() + w / 2.0,
                cy: (y - hh / 2.0).round() + hh / 2.0,
                w,
                h: hh,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha,
                additive: false,
            });
        }
    }
}

/// easing 25 (OutElastic, period 0.3)
pub(crate) fn out_elastic(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x >= 1.0 {
        1.0
    } else {
        2f32.powf(-10.0 * x) * ((x - 0.075) * std::f32::consts::TAU / 0.3).sin() + 1.0
    }
}

/// easing 31 (InOutBack, overshoot 1.70158 · 1.525)
fn in_out_back(x: f32) -> f32 {
    let (s, t) = (1.70158 * 1.525, x.clamp(0.0, 1.0) * 2.0);
    if t < 1.0 {
        0.5 * t * t * ((s + 1.0) * t - s)
    } else {
        let t = t - 2.0;
        0.5 * (t * t * ((s + 1.0) * t + s) + 2.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button() -> BackButton {
        BackButton {
            anim: vec![],
            delay: 16.0,
            born: f64::NAN,
            layer: None,
            font: None,
            light: None,
            awesome: None,
            text: RefCell::new(None),
            hovered: false,
            expanded: false,
            slide: Tween::at(0.0),
            colour: Tween::at(PINK),
            glow: Tween::at(0.01),
            prev_t: f64::NAN,
            beat: None,
            pulse: None,
        }
    }

    #[test]
    fn heartbeat_on_every_beat() {
        let mut b = button();
        let mut s = vec![];
        let mut pulses = vec![];
        for f in 0..300 {
            let now = f as f64 * 10.0;
            let before = b.pulse;
            b.update(
                now,
                (500.0, 100.0),
                false,
                Some(((now / 300.0).floor() as i64, 300.0)),
                &mut s,
            );
            if b.pulse != before {
                pulses.push(now)
            }
        }
        assert_eq!(
            pulses,
            (1..10).map(|k| k as f64 * 300.0).collect::<Vec<_>>()
        );
        // a quarter beat in it is mid-pulse, and it settles at 1
        assert!(b.chevron_scale(2100.0) != 1.0 && (b.chevron_scale(5000.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn slides_reverse_from_where_they_are() {
        let mut b = button();
        let mut s = vec![];
        for f in 0..=10 {
            b.update(f as f64 * 10.0, (10.0, 470.0), false, None, &mut s);
        }
        let mid = b.slide.value(100.0);
        assert!(mid > 0.0 && b.expanded);
        // leaving: the new tween starts a frame back from the current value, so no jump
        b.update(110.0, (500.0, 100.0), false, None, &mut s);
        assert!((b.slide.from - b.slide.value(100.0)).abs() < 1e-6 && b.slide.to == 0.0);
        // a click contracts with InOutBack over 400 ms while still hovered
        b.update(1000.0, (10.0, 470.0), false, None, &mut s);
        b.update(1010.0, (10.0, 470.0), true, None, &mut s);
        assert!(!b.expanded && b.slide.to == 0.0 && b.slide.dur == 410.0 && b.hovered);
        assert_eq!((in_out_back(0.0), in_out_back(1.0)), (0.0, 1.0));
        assert!(in_out_back(0.1) < 0.0 && in_out_back(0.9) > 1.0);
    }
}
