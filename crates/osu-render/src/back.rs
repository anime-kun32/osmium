//! The "back" button without a skin `menu-back`, shared by song select and the options panel: two `back-button-layer`s
//! (field 12, BottomRight, (238,51,153); the upper one turns (187,17,119) on hover), FontAwesome chevron_circle_left 18 and "back" 15 (Aller Light from 20 pt, i.e. H ≥ 1024).
//! Hover slides them out over 600 ms (OutElastic), leaving slides back over 600, a click over 400 (InOutBack, approximated by the same curve).
//! Hover sound `back-button-hover` else "menuclick", click `back-button-click` else "menuback" (no skin samples here: the fallbacks).
use crate::draw::{Canvas, Cmd};
use crate::skinned::Sp;
use osu_assets::{Image, Resources, SkinLookup};
use std::{cell::RefCell, sync::Arc};

const PINK: [f32; 3] = [238.0, 51.0, 153.0];
const DARK_PINK: [f32; 3] = [187.0, 17.0, 119.0];

pub struct BackButton {
    layer: Option<Sp>,
    font: Option<fontdue::Font>,
    /// Aller Light: pSpriteText's face from 20 pt up
    light: Option<fontdue::Font>,
    awesome: Option<fontdue::Font>,
    /// rendered "back" and chevron for a window height
    text: RefCell<Option<(usize, Option<Arc<Image>>, Option<Arc<Image>>)>>,
    /// (hovered, since, the change was a click)
    state: (bool, f64, bool),
    /// heartbeat: last beat index seen; running pulse (start, from scale, beat length)
    beat: Option<i64>,
    pulse: Option<(f64, f32, f64)>,
}

impl BackButton {
    pub fn new(skin: &SkinLookup, res: &[&Resources]) -> Self {
        let font = |n: &str| res.iter().find_map(|r| r.bytes(n)).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
        Self { layer: skin.find("back-button-layer").map(|f| Sp { img: Arc::new(f.img), scale: f.scale }), font: font("Aller"), light: font("Aller_Lt"), awesome: font("FontAwesome"),
            text: RefCell::new(None), state: (false, f64::MIN, false), beat: None, pulse: None }
    }

    /// width of "back" past 38 units widens the lower layer
    fn extra(&self) -> f32 {
        let w = self.font.as_ref().map_or(0.0, |f| "back".chars().map(|c| f.metrics(c, 15.0 * 480.0 / 576.0).advance_width).sum::<f32>());
        (w - 38.0).max(0.0)
    }

    /// hit area = the lower layer (BottomRight at x 60, 86 hovered)
    fn rect(&self) -> [f32; 4] {
        let (w, h) = self.layer.as_ref().map_or((100.0, 36.25), |b| (b.img.w as f32 / b.scale as f32 * 0.625, b.img.h as f32 / b.scale as f32 * 0.625));
        let x = if self.state.0 { 86.0 } else { 60.0 } + self.extra();
        [x - w, 480.0 - h, x, 480.0]
    }

    /// Mouse at virtual (x, y), `pressed` = left press this frame, `beat` = (beat index, beat length) of the music (None: no beat).
    /// Returns (hovered, clicked).
    pub fn update(&mut self, now: f64, (x, y): (f32, f32), pressed: bool, beat: Option<(i64, f64)>, sounds: &mut Vec<&'static str>) -> (bool, bool) {
        let r = self.rect();
        let hov = x >= r[0] && x < r[2] && y >= r[1] && y < r[3];
        if hov != self.state.0 { self.state = (hov, now, false); if hov { sounds.push("menuclick") } }
        let clicked = hov && pressed;
        if clicked { sounds.push("menuback"); self.state = (true, now, true) }
        // heartbeat (the chevron's per-frame hook): when the beat index changes the chevron jumps
        // to 0.9 (1.5 while hovered) and ScaleTo(1, 3 beats, easing 25) starts a quarter beat early, on every beat: its
        // "same tween already running" skip never matches here (finished transforms stay on the sprite, and the tween spans 3 beats + a frame).
        if let Some((idx, len)) = beat.filter(|b| b.1 > 0.0) {
            if self.beat.is_some_and(|b| b != idx) { self.pulse = Some((now - len / 4.0, if self.state.0 && !self.state.2 { 1.5 } else { 0.9 }, len)) }
            self.beat = Some(idx);
        } else { self.beat = None }
        (hov, clicked)
    }

    /// chevron scale at `now`
    fn chevron_scale(&self, now: f64) -> f32 {
        self.pulse.map_or(1.0, |(t0, s0, len)| s0 + (1.0 - s0) * out_elastic(((now - t0) / (3.0 * len)) as f32))
    }

    pub fn draw(&self, cv: &mut Canvas, now: f64, alpha: f32) {
        let r = cv.h as f32 / 480.0;
        let Some(b) = &self.layer else { return };
        let (hov, t, click) = self.state;
        let k = out_elastic(((now - t) / if click { 400.0 } else { 600.0 }) as f32);
        let lerp = |a: f32, bb: f32| { let (from, to) = if hov && !click { (a, bb) } else { (bb, a) }; if t == f64::MIN { to } else { from + (to - from) * k } };
        let top_col = if hov && !click { lerp_c(PINK, DARK_PINK, k) } else if t == f64::MIN { PINK } else { lerp_c(DARK_PINK, PINK, k) };
        let extra = self.extra();
        let (lx, l0) = (lerp(60.0, 86.0) + extra, lerp(22.0, 40.0));
        let bottom_right = |cv: &mut Canvas, x: f32, rgb: [f32; 3]| {
            let kk = 0.625 / b.scale as f32 * r;
            let (w, h) = (b.img.w as f32 * kk, b.img.h as f32 * kk);
            cv.cmds.push(Cmd::Sprite { img: b.img.clone(), cx: x * r - w / 2.0, cy: 480.0 * r - h / 2.0, w, h, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: rgb.map(|v| v / 255.0), alpha, additive: false });
        };
        bottom_right(cv, lx, PINK);
        bottom_right(cv, l0, top_col);
        let h = cv.h;
        let mut cache = self.text.borrow_mut();
        if cache.as_ref().is_none_or(|c| c.0 != h) {
            // pSpriteText: pt = size · H/768, px = pt · 4/3
            let img = |f: &Option<fontdue::Font>, s: &str, size: f32| f.as_ref().and_then(|f| crate::select::text_image(f, s, size * h as f32 / 576.0)).map(Arc::new);
            *cache = Some((h, img(if 15.0 * h as f32 / 768.0 < 20.0 { &self.font } else { &self.light }, "back", 15.0), img(&self.awesome, "\u{f137}", 18.0)));
        }
        let (_, text, chevron) = cache.as_ref().unwrap();
        // stable: (0, 21) Centre for both; shortcut: drawn 1 unit higher, measured vs stable at 1440p and ~1800p (cause not found, GDI+ box
        // derivation gives the same bitmap), revisit if other pSpriteTexts show the same offset
        let y = (480.0 - 22.0) * r;
        if let Some(c) = chevron {
            let s = self.chevron_scale(now);
            let (w, hh) = (c.w as f32 * s, c.h as f32 * s);
            cv.cmds.push(Cmd::Sprite { img: c.clone(), cx: lerp(9.166_666, 16.666_666) * r, cy: y, w, h: hh, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha, additive: false });
        }
        if let Some(t) = text {
            let (w, hh) = (t.w as f32, t.h as f32);
            cv.cmds.push(Cmd::Sprite { img: t.clone(), cx: (((lx - l0) / 2.4 + l0) * r - w / 2.0).round() + w / 2.0, cy: (y - hh / 2.0).round() + hh / 2.0, w, h: hh, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha, additive: false });
        }
    }
}

fn lerp_c(a: [f32; 3], b: [f32; 3], f: f32) -> [f32; 3] { std::array::from_fn(|i| a[i] + (b[i] - a[i]) * f) }

/// easing 25 (OutElastic, period 0.3)
pub(crate) fn out_elastic(x: f32) -> f32 { let x = x.clamp(0.0, 1.0); if x >= 1.0 { 1.0 } else { 2f32.powf(-10.0 * x) * ((x - 0.075) * std::f32::consts::TAU / 0.3).sin() + 1.0 } }

#[cfg(test)]
mod tests {
    use super::*;

    fn button() -> BackButton { BackButton { layer: None, font: None, light: None, awesome: None, text: RefCell::new(None), state: (false, f64::MIN, false), beat: None, pulse: None } }

    #[test]
    fn heartbeat_on_every_beat() {
        let mut b = button();
        let mut s = vec![];
        let mut pulses = vec![];
        for f in 0..300 {
            let now = f as f64 * 10.0;
            let before = b.pulse;
            b.update(now, (500.0, 100.0), false, Some(((now / 300.0).floor() as i64, 300.0)), &mut s);
            if b.pulse != before { pulses.push(now) }
        }
        assert_eq!(pulses, (1..10).map(|k| k as f64 * 300.0).collect::<Vec<_>>());
        // a quarter beat in it is mid-pulse, and it settles at 1
        assert!(b.chevron_scale(2100.0) != 1.0 && (b.chevron_scale(5000.0) - 1.0).abs() < 1e-6);
    }
}
