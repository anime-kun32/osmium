//! FPS / frame-time counter (Options > Graphics > "Show FPS counter", cfg `FpsCounter`), ported from stable's counter and its
//! frame-time monitor (see NOTES "FPS counter"). Field 14 (virtual offsets from the bottom-right corner), built-in `fps-*`
//! (large) / `fpss-*` (small) glyphs, constant spacing, overlap 1:
//! - top row: `fps-box` Centre (23, 25) behind the smoothed fps (Centre (35, 25)) and "/<target>fps" (TopLeft (29, 25), `hz` when the target
//!   is unlimited and the refresh rate is shown instead); box green when locked to the target, yellow within 5 % / 10 fps, else orange.
//!   Locked: the row fades out over 400 ms after 4 s and the ms box dims to 0.8 over 10 s; unlocked: back in over 1000 / 200 ms.
//! - bottom row: `fps-box` Centre (23, 10) behind the average frame time "<ms>ms" (green < 8 ms, yellow < 16, else orange).
//! - up to 10 `fps-dropped` dots at (49 + 7i, 6) light up one per slow frame (> 30 ms) and drain at 1 per 800 ms.
use crate::draw::Canvas;
use crate::skinned::{hud_text_l, sprite, text_layout, Sp};
use osm_assets::{SkinLookup, Source};
use std::sync::Arc;

const GREEN: (u8, u8, u8) = (172, 220, 25);
const YELLOW: (u8, u8, u8) = (255, 204, 34);
const ORANGE: (u8, u8, u8) = (255, 149, 24);
const RED: (u8, u8, u8) = (255, 36, 0);

/// Stable's update rate (the counter's target) for cfg `FrameSync` / `CustomFrameLimit`: VSync = unlimited;
/// outside play the rate is cut to max(min(960, rate) / 4, 2·refresh). The "can run slowly" caps are the caller's (`Ctx::frame_rate`).
pub fn update_rate(frame_sync: Option<&str>, custom: Option<f64>, play: bool, refresh: f64) -> f64 {
    let rate = match frame_sync {
        Some("VSync") => return f64::INFINITY,
        Some("Unlimited") => f64::INFINITY,
        Some("PowerSaving") => refresh * 2.0,
        Some("Custom") => custom.unwrap_or(240.0).clamp(60.0, 999.0),
        _ => (refresh * 8.0).min(960.0),
    };
    if play {
        rate
    } else {
        rate.min((rate.min(960.0) / 4.0).max(refresh * 2.0))
    }
}

/// Alpha transform from the current value (pSprite FadeIn / FadeOut / FadeTo with a delay).
#[derive(Clone, Copy)]
struct Fade {
    from: f32,
    to: f32,
    t0: f64,
    t1: f64,
}

impl Fade {
    fn new(a: f32) -> Self {
        Self {
            from: a,
            to: a,
            t0: 0.0,
            t1: 0.0,
        }
    }
    fn at(&self, t: f64) -> f32 {
        if t >= self.t1 {
            self.to
        } else if t <= self.t0 {
            self.from
        } else {
            self.from + (self.to - self.from) * ((t - self.t0) / (self.t1 - self.t0)) as f32
        }
    }
    fn go(&mut self, to: f32, dur: f64, delay: f64, now: f64) {
        *self = Self {
            from: self.at(now),
            to,
            t0: now + delay,
            t1: now + delay + dur,
        }
    }
}

/// , once per frame: fps sampled every 250 ms (capped at the update rate), frame time as an EMA
/// (weight 0.05^(dt/1000) on the old value), a slow-frame flag for frames over 30 ms (1000 ms while the game may run slowly).
struct Monitor {
    fps: f64,
    ms: f64,
    left: f64,
    n: u32,
    sum: f64,
    slow: bool,
}

impl Monitor {
    fn new() -> Self {
        Self {
            fps: 0.0,
            ms: 99.0,
            left: 250.0,
            n: 0,
            sum: 0.0,
            slow: false,
        }
    }
    fn frame(&mut self, dt: f64, rate: f64, can_run_slowly: bool) {
        let k = 0.05f64.powf(dt / 1000.0);
        self.n += 1;
        self.left -= dt;
        self.sum += dt;
        if self.left <= 0.0 {
            self.left += 250.0;
            self.fps = (self.n as f64 * 1000.0 / self.sum).min(rate).ceil();
            (self.n, self.sum) = (0, 0.0);
        }
        if dt > if can_run_slowly { 1000.0 } else { 30.0 } {
            self.slow = true
        }
        self.ms = k * self.ms + (1.0 - k) * dt;
    }
}

/// `{0:#,#}`: thousands separators, "" for 0.
fn grouped(n: i64) -> String {
    if n == 0 {
        return String::new();
    }
    let s = n.unsigned_abs().to_string();
    let mut out = if n < 0 {
        "-".to_string()
    } else {
        String::new()
    };
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',')
        }
        out.push(c);
    }
    out
}

struct Glyphs {
    big: Vec<(char, Sp)>,
    small: Vec<(char, Sp)>,
    bx: Sp,
    dot: Sp,
}

pub struct Fps {
    sp: Option<Glyphs>,
    mon: Monitor,
    on: bool,
    last: f64,
    /// smoothed fps shown and the three texts
    shown: f64,
    fps: String,
    target: String,
    ms: String,
    locked: bool,
    row_a: Fade,
    ms_box_a: Fade,
    row_col: (u8, u8, u8),
    ms_col: (u8, u8, u8),
    /// lit drop dots (fractional, drains), their fades
    drops: f64,
    dots: [Fade; 10],
    /// the offsets other overlays ask for (left, up; virtual units), each moving there over 300 ms (ease out) from where it was
    offset: [Slide; 2],
}

/// One axis of the counter's offset: from → to since `at`.
#[derive(Clone, Copy, Default)]
struct Slide {
    from: f32,
    to: f32,
    at: f64,
}

impl Slide {
    fn at(&self, now: f64) -> f32 {
        self.from
            + (self.to - self.from)
                * crate::skinned::ease_out(((now - self.at) / 300.0).clamp(0.0, 1.0) as f32)
    }
    fn go(&mut self, to: f32, now: f64) {
        if to != self.to {
            *self = Slide {
                from: self.at(now),
                to,
                at: now,
            }
        }
    }
}

impl Fps {
    pub fn new(skin: &SkinLookup) -> Self {
        // built-in only (source flag 1); `pSpriteText` glyph names
        let get = |n: &str| {
            skin.find_in(n, Source::Builtin).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let font = |p: &str| {
            let names = [
                (',', "comma"),
                ('.', "dot"),
                ('%', "percent"),
                ('/', "slash"),
                ('\\', "fps"),
                ('=', "ms"),
                ('+', "hz"),
            ];
            ('0'..='9')
                .map(|c| (c, c.to_string()))
                .chain(names.map(|(c, n)| (c, n.to_string())))
                .filter_map(|(c, n)| Some((c, get(&format!("{p}-{n}"))?)))
                .collect()
        };
        let sp = (|| {
            Some(Glyphs {
                big: font("fps"),
                small: font("fpss"),
                bx: get("fps-box")?,
                dot: get("fps-dropped")?,
            })
        })();
        Self {
            sp,
            mon: Monitor::new(),
            on: false,
            last: f64::NAN,
            shown: 0.0,
            fps: "0".into(),
            target: String::new(),
            ms: String::new(),
            locked: false,
            row_a: Fade::new(1.0),
            ms_box_a: Fade::new(1.0),
            row_col: (0, 0, 0),
            ms_col: (0, 0, 0),
            drops: 0.0,
            dots: [Fade::new(0.0); 10],
            offset: Default::default(),
        }
    }

    /// Once per frame at `now` (ms): `rate` = `update_rate`, `refresh` = display Hz, `can_run_slowly` = unfocused / minimized and not
    /// playing (stable's capped background rate), `on` = cfg `FpsCounter`.
    pub fn frame(&mut self, now: f64, rate: f64, refresh: f64, can_run_slowly: bool, on: bool) {
        let dt = if self.last.is_nan() {
            0.0
        } else {
            now - self.last
        };
        self.last = now;
        // the setting's change event resets both
        if on != self.on {
            self.on = on;
            self.mon = Monitor::new();
            self.fps = "0".into();
            self.shown = 0.0
        }
        self.mon.frame(dt, rate, can_run_slowly);
        if !on {
            return;
        }
        let k = 0.05f64.powf(dt / 1000.0);
        let (target, unit) = if rate > 1000.0 {
            (refresh, '+')
        } else {
            (rate, '\\')
        };
        if (self.mon.fps - self.shown).abs() > 0.5 {
            self.shown = self.shown * k + target.min(self.mon.fps) * (1.0 - k);
            self.fps = format!("{}\\", grouped(self.shown.round() as i64));
            self.target = format!("/{target}{unit}");
        }
        let locked = (self.shown - target).abs() < 0.5;
        if locked != self.locked {
            self.locked = locked;
            if locked {
                self.ms_box_a.go(0.8, 10000.0, 0.0, now);
                self.row_a.go(0.0, 400.0, 4000.0, now)
            } else {
                self.ms_box_a.go(1.0, 200.0, 0.0, now);
                self.row_a.go(1.0, 1000.0, 0.0, now)
            }
        }
        let ms = self.mon.ms;
        self.ms = if ms >= 10.0 {
            format!("{ms:.0}=")
        } else if ms >= 1.0 {
            format!("{ms:.1}=")
        } else {
            format!("{ms:.2}=")
        };
        self.row_col = if locked {
            GREEN
        } else if self.shown > target - 10.0 && self.shown > target * 0.95 {
            YELLOW
        } else {
            ORANGE
        };
        self.ms_col = if ms < 8.0 {
            GREEN
        } else if ms < 16.0 {
            YELLOW
        } else {
            ORANGE
        };
        // drop dots
        let n = if std::mem::take(&mut self.mon.slow) {
            (self.drops + 1.0).ceil().min(10.0)
        } else {
            (self.drops - dt / 800.0).max(0.0)
        };
        let (was, is) = (self.drops.ceil() as usize, n.ceil() as usize);
        // stable loops `for i in is..10` but always fades dot `is`
        if is < was {
            self.dots[is].go(0.0, 200.0, is as f64 * 320.0, now)
        } else if is > was {
            self.dots[is - 1].go(1.0, 40.0, 0.0, now)
        }
        self.drops = n;
    }

    /// Move out of the way of other overlays: `(left, up)` in virtual units, the largest asked for on each axis (stable's
    /// `AdjustHorizontalOffset` / `AdjustVerticalOffset`; the sprites MoveTo the new place over 300 ms, ease out).
    pub fn set_offsets(&mut self, (x, y): (f32, f32), now: f64) {
        self.offset[0].go(x, now);
        self.offset[1].go(y, now)
    }

    /// Draw over `cv` (window px), under the cursor.
    pub fn draw(&self, cv: &mut Canvas, now: f64) {
        let Some(sp) = self.sp.as_ref().filter(|_| self.on) else {
            return;
        };
        let cursor = cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len()));
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        let (ox, oy) = (self.offset[0].at(now), self.offset[1].at(now));
        let at = |x: f32, y: f32| (w - (x + ox) * r, h - (y + oy) * r);
        let (row_a, ms_box_a) = (self.row_a.at(now), self.ms_box_a.at(now));
        // depth 0.8: boxes, then the dots; texts at depth 1 above them
        let (x, y) = at(23.0, 25.0);
        sprite(cv, &sp.bx, x, y, r, 0.625, 0.0, self.row_col, row_a, false);
        let (x, y) = at(23.0, 10.0);
        sprite(
            cv,
            &sp.bx,
            x,
            y,
            r,
            0.625,
            0.0,
            self.ms_col,
            ms_box_a,
            false,
        );
        for (i, d) in self.dots.iter().enumerate() {
            let (x, y) = at(49.0 + 7.0 * i as f32, 6.0);
            sprite(
                cv,
                &sp.dot,
                x,
                y,
                r,
                0.625,
                0.0,
                if i == 0 {
                    YELLOW
                } else if i < 3 {
                    ORANGE
                } else {
                    RED
                },
                d.at(now),
                false,
            );
        }
        // origin (ox, oy) of the text box; positions snapped to pixels
        let text = |cv: &mut Canvas,
                    font: &[(char, Sp)],
                    s: &str,
                    (x, y): (f32, f32),
                    (ox, oy): (f32, f32),
                    a: f32| {
            let l = text_layout(font, s, true, 1.0);
            let Some((g, _)) = l.0.first() else { return };
            let (tw, th) = (l.1 * 0.625 * r, g.img.h as f32 / g.scale as f32 * 0.625 * r);
            hud_text_l(
                cv,
                &l,
                (x - tw * ox).round(),
                (y - th * oy).round(),
                r,
                0.625,
                false,
                (255, 255, 255),
                a,
            );
        };
        text(cv, &sp.big, &self.fps, at(35.0, 25.0), (0.5, 0.5), row_a);
        text(
            cv,
            &sp.small,
            &self.target,
            at(29.0, 25.0),
            (0.0, 0.0),
            row_a,
        );
        text(cv, &sp.big, &self.ms, at(23.0, 10.0), (0.5, 0.5), 1.0);
        cv.cursor = Some(cv.cmds.len());
        cv.cmds.extend(cursor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates() {
        assert_eq!(update_rate(Some("Optimal"), None, true, 60.0), 480.0);
        assert_eq!(update_rate(None, None, false, 60.0), 120.0);
        assert_eq!(update_rate(Some("Unlimited"), None, false, 60.0), 240.0);
        assert_eq!(update_rate(Some("VSync"), None, false, 60.0), f64::INFINITY);
        assert_eq!(update_rate(Some("Custom"), Some(1000.0), true, 60.0), 999.0);
    }

    #[test]
    fn offsets_slide_like_move_to() {
        let mut o = [Slide::default(); 2];
        o[1].go(12.0, 1000.0);
        assert_eq!((o[1].at(1000.0), o[1].at(1300.0)), (0.0, 12.0));
        // a change mid-way starts from where it is
        o[1].go(0.0, 1150.0);
        let mid = o[1].at(1150.0);
        assert!(mid > 6.0 && mid < 12.0 && o[1].at(1450.0) == 0.0);
    }

    #[test]
    fn grouping() {
        assert_eq!(grouped(0), "");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1234567), "1,234,567");
    }

    #[test]
    fn monitor() {
        let mut m = Monitor::new();
        for _ in 0..30 {
            m.frame(10.0, 120.0, false)
        }
        assert_eq!(m.fps, 100.0);
        for _ in 0..40 {
            m.frame(5.0, 120.0, false)
        }
        assert_eq!(m.fps, 120.0); // capped at the rate
        assert!(!m.slow);
        m.frame(31.0, 120.0, false);
        assert!(m.slow);
        // unfocused at the 30 fps background cap: 33 ms frames aren't drops, only stalls over a second
        let mut m = Monitor::new();
        m.frame(34.0, 30.0, true);
        assert!(!m.slow);
        m.frame(1001.0, 30.0, true);
        assert!(m.slow);
    }
}
