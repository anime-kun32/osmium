//! The Flashlight mod's overlay (stable's ruleset flashlight layer): the built-in `flashlightv2` texture (black, a soft hole in the middle)
//! centred on the cursor, which it follows with a 120 ms ease-out step every frame, its scale (the hole's size) easing 0.1 per 60 Hz frame
//! toward 3.2 (combo < 100), 2.6 (< 200), 2 (200+) or 8 in breaks; while a slider is being held a black full-window quad at 0.8 dims the rest.
use crate::draw::{Canvas, Cmd};
use crate::skinned::{sprite, Sp};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flashlight {
    /// centre in window px
    pub pos: (f32, f32),
    pub scale: f32,
    /// the slider dimming quad's alpha (0 or 0.8)
    pub lights_out: f32,
    /// window size the position is in
    pub size: (f32, f32),
    /// the Lazer mod's flashlight instead of stable's (None: stable's)
    pub lazer: Option<LazerLight>,
}

/// osu!(lazer)'s flashlight: a hole of radius `size` osu!px whose edge fades out to 1.4× it (its shader's smoothstep), the size moving
/// at a fixed speed to 125 × 1 / 0.8125 / 0.625 (combo < 100 / < 200 / 200+) or × 2.5 in breaks (before gameplay too), its centre easing
/// out toward the cursor over 120 ms on each cursor move, and an 0.8 dim over all of it while a slider is held. Times are song ms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LazerLight {
    /// the size transform: from, to, start, duration
    from: f32,
    to: f32,
    start: f64,
    duration: f64,
    combo: i32,
    in_break: bool,
    last_mouse: Option<(f32, f32)>,
    /// a size update scheduled after leaving a break
    pending: Option<f64>,
    pub dim: f32,
}

impl LazerLight {
    fn new(t: f64) -> Self {
        let mut l = Self {
            from: 125.0,
            to: 125.0,
            start: t,
            duration: 0.0,
            combo: 0,
            in_break: true,
            last_mouse: None,
            pending: None,
            dim: 0.0,
        };
        // (loaded: the size it should have then, gameplay not yet started)
        l.resize(t);
        l
    }
    fn target(&self) -> f32 {
        125.0
            * if self.in_break {
                2.5
            } else if self.combo >= 200 {
                0.625
            } else if self.combo >= 100 {
                0.8125
            } else {
                1.0
            }
    }
    /// The size (osu!px) at `t`.
    pub fn size_at(&self, t: f64) -> f32 {
        if self.duration <= 0.0 || t >= self.start + self.duration {
            self.to
        } else {
            self.from + (self.to - self.from) * ((t - self.start) / self.duration).max(0.0) as f32
        }
    }
    fn resize(&mut self, t: f64) {
        let (now, to) = (self.size_at(t), self.target());
        (self.from, self.to, self.start, self.duration) = (
            now,
            to,
            t,
            ((now - to).abs() / 125.0) as f64 / (1.875 / 1000.0),
        );
    }
}

impl Flashlight {
    /// Created at the play's load: at the top-left corner, scale 1 (it opens up to its target over the first frames).
    pub fn new(size: (f32, f32)) -> Self {
        Self {
            pos: (0.0, 0.0),
            scale: 1.0,
            lights_out: 0.0,
            size,
            lazer: None,
        }
    }

    /// The Lazer mod's flashlight, loaded at song time `t`.
    pub fn new_lazer(size: (f32, f32), t: f64) -> Self {
        Self {
            lazer: Some(LazerLight::new(t)),
            ..Self::new(size)
        }
    }

    /// One lazer update at song time `t`, `elapsed` song ms after the last: `cursor` in window px, the combo, lazer's break time (a break of
    /// 650 ms or more until 325 ms before its end, or before gameplay starts) and a slider being held.
    pub fn step_lazer(
        &mut self,
        t: f64,
        elapsed: f64,
        cursor: (f32, f32),
        combo: i32,
        in_break: bool,
        sliding: bool,
    ) {
        let Some(l) = self.lazer.as_mut() else { return };
        if l.last_mouse != Some(cursor) {
            l.last_mouse = Some(cursor);
            let x = (elapsed.abs().min(120.0) as f32) / 120.0;
            if x != 0.0 {
                let k = (x as f64 * (2.0 - x as f64)) as f32;
                self.pos = (
                    self.pos.0 + k * (cursor.0 - self.pos.0),
                    self.pos.1 + k * (cursor.1 - self.pos.1),
                )
            }
        }
        if l.pending.is_some_and(|p| t >= p) {
            l.pending = None;
            l.resize(t)
        }
        if combo != l.combo {
            l.combo = combo;
            l.resize(t)
        }
        if in_break != l.in_break {
            l.in_break = in_break;
            // (entering a break it opens at once, leaving it closes after the break overlay's 325 ms fade)
            if in_break {
                l.resize(t)
            } else {
                l.pending = Some(t + 325.0)
            }
        }
        l.dim = if sliding { 0.8 } else { 0.0 };
        self.lights_out = l.dim;
        self.scale = l.size_at(t);
    }

    /// One update, `elapsed` game ms after the previous one. `cursor` in window px. While paused only the position follows.
    pub fn step(
        &mut self,
        elapsed: f64,
        cursor: (f32, f32),
        combo: i32,
        in_break: bool,
        sliding: bool,
        paused: bool,
    ) {
        let (w, h) = self.size;
        let r = h / 480.0;
        let off = (w - 640.0 * r) / 2.0;
        // the target is clamped to the 4:3 area; the step is stable's tween at `elapsed` of 120 ms (unclamped: a long frame overshoots back)
        let target = (
            cursor.0.clamp(off, off + 640.0 * r),
            cursor.1.clamp(0.0, 480.0 * r),
        );
        let x = (elapsed / 120.0) as f32;
        if x != 0.0 {
            let k = if x == 1.0 { 1.0 } else { -x * (x - 2.0) };
            self.pos = (
                self.pos.0 + (target.0 - self.pos.0) * k,
                self.pos.1 + (target.1 - self.pos.1) * k,
            );
        }
        if paused {
            return;
        }
        self.lights_out = if sliding { 0.8 } else { 0.0 };
        let goal = if in_break {
            8.0
        } else if combo < 100 {
            3.2
        } else if combo < 200 {
            2.6
        } else {
            2.0
        };
        let d = (0.1 * elapsed / (1000.0 / 60.0)) as f32;
        self.scale = if self.scale > goal {
            (self.scale - d).max(goal)
        } else {
            (self.scale + d).min(goal)
        };
    }

    /// One catch update: the light sits on the catcher (window px), its scale easing toward 5.2 (combo < 100), 4.6 (< 200), 4 (200+) or 8 in
    /// breaks; nothing dims the rest.
    pub fn step_catch(
        &mut self,
        elapsed: f64,
        catcher: (f32, f32),
        combo: i32,
        in_break: bool,
        paused: bool,
    ) {
        self.pos = catcher;
        if paused {
            return;
        }
        self.lights_out = 0.0;
        let goal = if in_break {
            8.0
        } else if combo < 100 {
            5.2
        } else if combo < 200 {
            4.6
        } else {
            4.0
        };
        let d = (0.1 * elapsed / (1000.0 / 60.0)) as f32;
        self.scale = if self.scale > goal {
            (self.scale - d).max(goal)
        } else {
            (self.scale + d).min(goal)
        };
    }

    /// `bypassed`: its mod icon clicked off while watching: the light at 0.4 alpha, the slider dimming at 120/255 of its own.
    pub(crate) fn draw(&self, cv: &mut Canvas, img: &Sp, bypassed: bool) {
        if self.lazer.is_some() {
            return self.draw_lazer(cv, bypassed);
        }
        let r = self.size.1 / 480.0;
        if self.lights_out > 0.0 {
            let (w, h) = self.size;
            cv.cmds.push(Cmd::Tris {
                pts: vec![(0.0, 0.0), (w, 0.0), (w, h), (0.0, 0.0), (w, h), (0.0, h)],
                rgb: [0.0; 3],
                alpha: self.lights_out * if bypassed { 120.0 / 255.0 } else { 1.0 },
                additive: false,
            });
        }
        sprite(
            cv,
            img,
            self.pos.0,
            self.pos.1,
            r,
            self.scale,
            0.0,
            (0, 0, 0),
            if bypassed { 0.4 } else { 1.0 },
            false,
        );
    }
}

/// lazer's break time for its flashlight at song time `t`: in a break of 650 ms or more until 325 ms before its end, before gameplay
/// starts (2 s before the first object) or once the play is over (`end`: when the last judgement is in).
pub fn lazer_break(bm: &osm_beatmap::Beatmap, t: i32, end: i32) -> bool {
    bm.breaks
        .iter()
        .any(|b| b.1 - b.0 >= 650 && t >= b.0 && t as f64 <= b.1 as f64 - 325.0)
        || bm.hit_objects.first().is_none_or(|o| t < o.time - 2000)
        || t > end
}

/// A slider is held (and started) at `t` under the Lazer mod: its flashlight dims.
pub fn lazer_sliding(bm: &osm_beatmap::Beatmap, open: &[(usize, i32)], t: i32) -> bool {
    open.iter()
        .any(|&(i, _)| bm.hit_objects.get(i).is_some_and(|o| o.time <= t))
}

impl Flashlight {
    /// lazer's flashlight: its smoothstep ring (a texture spanning 1.4× the radius), black beyond it, then the slider dim over all.
    fn draw_lazer(&self, cv: &mut Canvas, bypassed: bool) {
        static RING: std::sync::OnceLock<std::sync::Arc<osm_assets::Image>> =
            std::sync::OnceLock::new();
        const N: u32 = 512;
        let img = RING.get_or_init(|| {
            let c = N as f32 / 2.0;
            let rgba = (0..N * N)
                .flat_map(|i| {
                    let (x, y) = ((i % N) as f32 + 0.5 - c, (i / N) as f32 + 0.5 - c);
                    // distance over the radius: the texture's half-width is 1.4 radii
                    let d = (x * x + y * y).sqrt() / c * 1.4;
                    let k = ((d - 1.0) / 0.4).clamp(0.0, 1.0);
                    [0, 0, 0, ((k * k * (3.0 - 2.0 * k)) * 255.0).round() as u8]
                })
                .collect();
            std::sync::Arc::new(osm_assets::Image { w: N, h: N, rgba })
        });
        let (w, h) = self.size;
        let half = self.scale * 1.4 * h / 480.0;
        let a = if bypassed { 0.4 } else { 1.0 };
        let (x0, x1, y0, y1) = (
            self.pos.0 - half,
            self.pos.0 + half,
            self.pos.1 - half,
            self.pos.1 + half,
        );
        let rect = |cv: &mut Canvas, l: f32, t: f32, r: f32, b: f32, alpha: f32| {
            if r > l && b > t {
                cv.cmds.push(Cmd::Tris {
                    pts: vec![(l, t), (r, t), (r, b), (l, t), (r, b), (l, b)],
                    rgb: [0.0; 3],
                    alpha,
                    additive: false,
                })
            }
        };
        rect(cv, 0.0, 0.0, w, y0.max(0.0), a);
        rect(cv, 0.0, y1.min(h), w, h, a);
        rect(cv, 0.0, y0.max(0.0), x0.max(0.0), y1.min(h), a);
        rect(cv, x1.min(w), y0.max(0.0), w, y1.min(h), a);
        cv.cmds.push(Cmd::Sprite {
            img: img.clone(),
            cx: self.pos.0,
            cy: self.pos.1,
            w: half * 2.0,
            h: half * 2.0,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0; 3],
            alpha: a,
            additive: false,
        });
        if self.lights_out > 0.0 {
            rect(
                cv,
                0.0,
                0.0,
                w,
                h,
                self.lights_out * if bypassed { 120.0 / 255.0 } else { 1.0 },
            )
        }
    }
}

#[cfg(test)]
mod tests {
    /// lazer's: it opens to 312.5 before gameplay, closes to 125 after the break, shrinks with combo at 0.234 px/ms
    #[test]
    fn lazer_sizes() {
        let mut f = super::Flashlight::new_lazer((640.0, 480.0), 0.0);
        f.step_lazer(800.0, 16.0, (320.0, 240.0), 0, true, false);
        assert_eq!(f.scale, 312.5);
        f.step_lazer(1000.0, 16.0, (320.0, 240.0), 0, false, false);
        f.step_lazer(1325.0, 16.0, (320.0, 240.0), 0, false, false);
        f.step_lazer(1325.0 + 800.0, 16.0, (320.0, 240.0), 0, false, true);
        assert_eq!((f.scale, f.lights_out), (125.0, 0.8));
        f.step_lazer(3000.0, 16.0, (320.0, 240.0), 100, false, false);
        f.step_lazer(3000.0 + 100.0, 16.0, (320.0, 240.0), 100, false, false);
        assert!(
            (f.scale - (125.0 - 0.234375 * 100.0)).abs() < 1e-3,
            "{}",
            f.scale
        );
    }

    use super::*;

    #[test]
    fn follows_the_cursor_and_sizes_by_combo() {
        let mut f = Flashlight::new((640.0, 480.0));
        f.step(60.0, (320.0, 240.0), 0, false, false, false);
        // half of 120 ms: ease-out 0.75 of the way
        assert_eq!(f.pos, (240.0, 180.0));
        assert!((f.scale - 1.36).abs() < 1e-4);
        for _ in 0..100 {
            f.step(1000.0 / 60.0, (320.0, 240.0), 150, false, true, false)
        }
        assert!((f.scale - 2.6).abs() < 1e-6 && f.lights_out == 0.8);
        for _ in 0..100 {
            f.step(1000.0 / 60.0, (900.0, 240.0), 150, true, false, false)
        }
        assert!((f.scale - 8.0).abs() < 1e-6 && (f.pos.0 - 640.0).abs() < 1e-3);
    }
}
