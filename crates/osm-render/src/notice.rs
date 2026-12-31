//! Centre message box (shown with a text, a duration and a type), e.g.
//! "Mouse buttons are enabled.": 18 pt white text centred on virtual y = 240 over a full-width (0,0,0,180) bar 1.5× the text height that opens
//! from the centre line (VectorScale + Movement over 300 ms, easing 30 = OutBack); the text fades in over 100 ms, the bar shows at once; both
//! fade out over [ms, ms + 150]. The black bar's alpha counts twice (sprite alpha 180/255 × its colour's alpha 180), ≈ 127/255; the coloured
//! ones are 180/255. A new message replaces a still-visible one: every sprite fades out from its alpha over 300 ms and drops 15 px (InQuad,
//! 600 ms); that drop replaces the bar's opening move (its height still opens) and freezes the stripes' drift.
//! Types: 0 black bar; 1 warning (orange bar (255,186,0), text border (146,82,0), two `test-build-overlay` stripes along the bar's edges
//! drifting 100 units over the message's time); 2 red bar. Lines are centred.
//! The text wraps at the window's width (stable lays it out in a window-wide box).
use crate::draw::{Canvas, Cmd};
use osm_assets::{Image, Resources};
use std::sync::Arc;

/// The kind of centre message (stable's notification type).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Normal,
    Warning,
    Error,
}

/// (`progress`: osmium's own progress message, updated in place, shown until `end_progress`; `src` / `img_h`: the string and the window
/// height `text` was rendered at, re-rendered when the height changes, as stable's text does)
struct Msg {
    text: Arc<Image>,
    src: String,
    img_h: f32,
    start: f64,
    dur: f64,
    kind: Kind,
    gone: Option<Gone>,
    progress: bool,
}

/// A cleared message: when, and its sprites' state then (text / bar / stripe alpha, bar opening, stripe drift)
#[derive(Clone, Copy)]
struct Gone {
    t: f64,
    text: f32,
    bar: f32,
    stripe: f32,
    open: f32,
    drift: f32,
}

/// Aller Light and Aller (stable drops " Light" below 20 pt)
pub struct Notice {
    light: Option<fontdue::Font>,
    regular: Option<fontdue::Font>,
    msgs: Vec<Msg>,
    /// built-in `test-build-overlay` (image, texture scale) for warnings
    stripe: Option<(Arc<Image>, f32)>,
    /// the window's width (px) at the last draw, the text's wrap width
    width: f32,
    /// the progress message's text as last drawn
    progress_text: String,
}

/// Text effect 2 for text of `pt` points (stable's size × H/768): the string at (±d, ±d) px, d = clamp(pt / 14, 0.5, 1), in (20,20,20)
/// alpha 160, then the white text over it.
pub(crate) fn bordered(t: &Image, pt: f32) -> Image {
    bordered_with(t, (20, 20, 20, 160), pt)
}

/// `bordered` with another border brush (r, g, b, alpha).
pub(crate) fn bordered_with(t: &Image, (br, bg, bb, ba): (u8, u8, u8, u8), pt: f32) -> Image {
    let d = (pt / 14.0).clamp(0.5, 1.0);
    let (w, h) = (t.w as usize + 2, t.h as usize + 2);
    // premultiplied accumulation, 0..1
    let mut acc = vec![[0f32; 4]; w * h];
    let cov = |x: i64, y: i64| {
        if x < 0 || y < 0 || x >= t.w as i64 || y >= t.h as i64 {
            0.0
        } else {
            t.rgba[(y as usize * t.w as usize + x as usize) * 4 + 3] as f32 / 255.0
        }
    };
    // the coverage shifted by a fraction of a pixel (bilinear)
    let shifted = |x: i64, y: i64, (sx, sy): (f32, f32)| {
        let (fx, fy) = (x as f32 - sx, y as f32 - sy);
        let (x0, y0) = (fx.floor() as i64, fy.floor() as i64);
        let (kx, ky) = (fx - fx.floor(), fy - fy.floor());
        cov(x0, y0) * (1.0 - kx) * (1.0 - ky)
            + cov(x0 + 1, y0) * kx * (1.0 - ky)
            + cov(x0, y0 + 1) * (1.0 - kx) * ky
            + cov(x0 + 1, y0 + 1) * kx * ky
    };
    let border = [br, bg, bb].map(|v| v as f32 / 255.0);
    let mut over = |x: usize, y: usize, rgb: [f32; 3], a: f32| {
        let p = &mut acc[y * w + x];
        for c in 0..3 {
            p[c] = rgb[c] * a + p[c] * (1.0 - a)
        }
        p[3] = a + p[3] * (1.0 - a)
    };
    for s in [
        (1.0 + d, 1.0 + d),
        (1.0 - d, 1.0 + d),
        (1.0 + d, 1.0 - d),
        (1.0 - d, 1.0 - d),
    ] {
        for y in 0..h {
            for x in 0..w {
                let c = shifted(x as i64, y as i64, s);
                if c > 0.0 {
                    over(x, y, border, c * ba as f32 / 255.0)
                }
            }
        }
    }
    for y in 0..t.h as usize {
        for x in 0..t.w as usize {
            over(x + 1, y + 1, [1.0; 3], cov(x as i64, y as i64))
        }
    }
    let rgba = acc
        .iter()
        .flat_map(|p| {
            let a = p[3];
            let c = |v: f32| {
                if a > 0.0 {
                    (v / a * 255.0).round() as u8
                } else {
                    0
                }
            };
            [c(p[0]), c(p[1]), c(p[2]), (a * 255.0).round() as u8]
        })
        .collect();
    Image {
        w: w as u32,
        h: h as u32,
        rgba,
    }
}

/// Easing 30: OutBack, s = 1.70158.
pub(crate) fn out_back(x: f64) -> f64 {
    let (s, x) = (1.70158, x.clamp(0.0, 1.0) - 1.0);
    x * x * ((s + 1.0) * x + s) + 1.0
}

impl Notice {
    pub fn new(res: &[&Resources]) -> Self {
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        let stripe = res
            .iter()
            .find_map(|r| r.image("test-build-overlay@2x"))
            .map(|i| (Arc::new(i), 2.0))
            .or_else(|| {
                res.iter()
                    .find_map(|r| r.image("test-build-overlay"))
                    .map(|i| (Arc::new(i), 1.0))
            });
        Self {
            light: font("Aller_Lt"),
            regular: font("Aller"),
            msgs: vec![],
            stripe,
            width: f32::INFINITY,
            progress_text: String::new(),
        }
    }

    /// A sprite's alpha before any clear: fades in over `fade_in` ms (that fade wins while it runs), out over [dur, dur + 150], times `top`.
    fn alpha(m: &Msg, now: f64, fade_in: f64, top: f32) -> f32 {
        let t = now - m.start;
        top * (if t < fade_in {
            t / fade_in
        } else if t < m.dur {
            1.0
        } else {
            1.0 - (t - m.dur) / 150.0
        })
        .clamp(0.0, 1.0) as f32
    }
    fn text_alpha(m: &Msg, now: f64) -> f32 {
        Self::alpha(m, now, 100.0, 1.0)
    }
    fn bar_alpha(m: &Msg, now: f64) -> f32 {
        Self::alpha(m, now, 0.0, 180.0 / 255.0)
    }
    fn stripe_alpha(m: &Msg, now: f64) -> f32 {
        if m.kind == Kind::Warning {
            Self::alpha(m, now, 300.0, 1.0)
        } else {
            0.0
        }
    }
    fn open(m: &Msg, now: f64) -> f32 {
        out_back((now - m.start) / 300.0) as f32
    }
    fn drift(m: &Msg, now: f64) -> f32 {
        ((now - m.start) / m.dur).clamp(0.0, 1.0) as f32
    }
    fn visible(m: &Msg, now: f64) -> bool {
        [
            Self::text_alpha(m, now),
            Self::bar_alpha(m, now),
            Self::stripe_alpha(m, now),
        ]
        .iter()
        .any(|&a| a > 0.01)
    }
    fn gone_at(m: &Msg, now: f64) -> Gone {
        Gone {
            t: now,
            text: Self::text_alpha(m, now),
            bar: Self::bar_alpha(m, now),
            stripe: Self::stripe_alpha(m, now),
            open: Self::open(m, now),
            drift: Self::drift(m, now),
        }
    }

    /// Show `text` for `ms` at `now` (window height `h` px, for the text size).
    pub fn show(&mut self, text: &str, ms: f64, now: f64, h: f32) {
        self.show_kind(text, ms, now, h, Kind::Normal)
    }

    /// `show` as a warning / error message.
    pub fn show_kind(&mut self, text: &str, ms: f64, now: f64, h: f32, kind: Kind) {
        // the previous message fades from where it is, only if it is still visible (alpha > 0.01)
        self.msgs.retain(|m| {
            m.gone.is_some_and(|g| now - g.t < 600.0) || (m.gone.is_none() && Self::visible(m, now))
        });
        for m in self.msgs.iter_mut().filter(|m| m.gone.is_none()) {
            m.gone = Some(Self::gone_at(m, now))
        }
        // (laid out in a window-wide box: wrapped at the window's width)
        if let Some(img) = self.text_image(text, h, Self::border(kind, h)) {
            self.msgs.push(Msg {
                text: img,
                src: text.into(),
                img_h: h,
                start: now,
                dur: ms,
                kind,
                gone: None,
                progress: false,
            })
        }
    }

    /// The warning's border colour only takes when the scaled border width rounds to 1 px (H < 1152); otherwise GDI's grey.
    fn border(kind: Kind, h: f32) -> (u8, u8, u8, u8) {
        if kind == Kind::Warning && (h / 768.0).round() == 1.0 {
            (146, 82, 0, 255)
        } else {
            (20, 20, 20, 160)
        }
    }

    /// The bordered, wrapped text image of a message at window height `h`.
    fn text_image(&self, text: &str, h: f32, border: (u8, u8, u8, u8)) -> Option<Arc<Image>> {
        // pSpriteText size 18 -> 18·H/768 pt -> px at 96/72
        let pt = 18.0 * h / 768.0;
        let font = if pt < 20.0 {
            &self.regular
        } else {
            &self.light
        };
        let wrap = self.width.is_finite().then_some(self.width);
        font.as_ref()
            .and_then(|f| crate::select::wrapped_text_aligned(f, text, pt * 4.0 / 3.0, wrap, true))
            .map(|img| Arc::new(bordered_with(&img, border, pt)))
    }

    /// osmium's progress message (e.g. a video export's), called every frame: its text changes in place while it shows, it stays until
    /// `end_progress`. Another message (or a clear) replaces it as usual; it comes back once nothing else shows (it never cuts another
    /// message short).
    pub fn progress(&mut self, text: &str, now: f64, h: f32) {
        if let Some(i) = self
            .msgs
            .iter()
            .position(|m| m.progress && m.gone.is_none())
        {
            if text == self.progress_text {
                return;
            }
            if let Some(t) = self.text_image(text, h, (20, 20, 20, 160)) {
                let m = &mut self.msgs[i];
                (m.text, m.src, m.img_h) = (t, text.into(), h);
                self.progress_text = text.to_string()
            }
            return;
        }
        if self
            .msgs
            .iter()
            .any(|m| m.gone.is_none() && Self::visible(m, now))
        {
            return;
        }
        self.show(text, f64::INFINITY, now, h);
        if let Some(m) = self.msgs.last_mut().filter(|m| m.start == now) {
            m.progress = true;
            self.progress_text = text.to_string()
        }
    }

    /// The progress message fades out (as a cleared one).
    pub fn end_progress(&mut self, now: f64) {
        for m in self
            .msgs
            .iter_mut()
            .filter(|m| m.progress && m.gone.is_none())
        {
            m.gone = Some(Self::gone_at(m, now))
        }
    }

    /// Clears the shown message (stable on every screen change, and when a break ends in play): it fades out over 300 ms and drops
    /// 15 px. One shown at this same `now` stays (stable shows messages on the next scheduler pass, after the clear).
    pub fn clear(&mut self, now: f64) {
        for m in self
            .msgs
            .iter_mut()
            .filter(|m| m.gone.is_none() && m.start < now)
        {
            m.gone = Some(Self::gone_at(m, now))
        }
    }

    pub fn draw(&mut self, cv: &mut Canvas, now: f64) {
        let (w, h) = (cv.w as f32, cv.h as f32);
        self.width = w;
        let r = h / 480.0;
        for i in 0..self.msgs.len() {
            let m = &self.msgs[i];
            if m.img_h != h {
                if let Some(t) = self.text_image(&m.src, h, Self::border(m.kind, h)) {
                    self.msgs[i].text = t
                }
                self.msgs[i].img_h = h
            }
        }
        self.msgs.retain(|m| match m.gone {
            Some(g) => now - g.t < 600.0,
            None => now - m.start < m.dur + 150.0,
        });
        // under the cursor, like the volume overlay
        let cursor = cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len()));
        for m in &self.msgs {
            // (text, bar, stripe) alpha, drop, bar opening for its position, stripe drift
            let ((a, bar_a, sa), dy, open, p) = match m.gone {
                Some(g) => {
                    let k = (1.0 - ((now - g.t) / 300.0) as f32).max(0.0);
                    (
                        (g.text * k, g.bar * k, g.stripe * k),
                        15.0 * (((now - g.t) / 600.0).min(1.0) as f32).powi(2),
                        g.open,
                        g.drift,
                    )
                }
                None => (
                    (
                        Self::text_alpha(m, now),
                        Self::bar_alpha(m, now),
                        Self::stripe_alpha(m, now),
                    ),
                    0.0,
                    Self::open(m, now),
                    Self::drift(m, now),
                ),
            };
            if a <= 0.0 && bar_a <= 0.0 && sa <= 0.0 {
                continue;
            }
            // text height in virtual units; the bar is 1.5× that, opening from y = 240
            let y = m.text.h as f32 / r;
            let (top, bh) = (240.0 - 0.75 * y * open + dy, 1.5 * y * Self::open(m, now));
            let bar = match m.kind {
                Kind::Normal => [0.0; 3],
                Kind::Warning => [255.0, 186.0, 0.0],
                Kind::Error => [255.0, 0.0, 0.0],
            };
            // drawn alpha byte: sprite alpha × 255, then × the colour's alpha when that is partial (the black bar's 180)
            let byte = (bar_a * 255.0).trunc();
            let bar_draw = if m.kind == Kind::Normal {
                (byte * 180.0 / 255.0).trunc()
            } else {
                byte
            } / 255.0;
            cv.rect(
                0.0,
                top * r,
                crate::width_scaled(w / r) * r,
                (top + bh) * r,
                bar,
                bar_draw,
                false,
            );
            // warning stripes (×1.5): one sitting on the bar's top edge drifting 0 → −100, one flipped under its bottom edge drifting −100 → 0;
            // fade in over 300 ms, out with the message
            if let (Kind::Warning, Some((img, sc))) = (m.kind, &self.stripe) {
                let (sw, sh) = (
                    img.w as f32 / sc * 1.5 * 0.625 * r,
                    img.h as f32 / sc * 1.5 * 0.625 * r,
                );
                for (x, y, flip) in [
                    (-100.0 * p, (240.0 - 0.75 * y + dy) * r - sh, false),
                    (-100.0 + 100.0 * p, (240.0 + 0.75 * y + dy) * r, true),
                ] {
                    cv.cmds.push(Cmd::Sprite {
                        img: img.clone(),
                        cx: x * r + sw / 2.0,
                        cy: y + sh / 2.0,
                        w: sw,
                        h: sh,
                        ang: 0.0,
                        uv: if flip {
                            [0.0, 1.0, 1.0, 0.0]
                        } else {
                            [0.0, 0.0, 1.0, 1.0]
                        },
                        tint: [1.0; 3],
                        alpha: sa,
                        additive: false,
                    });
                }
            }
            let (iw, ih) = (m.text.w as f32, m.text.h as f32);
            cv.cmds.push(Cmd::Sprite {
                img: m.text.clone(),
                cx: (crate::half_width_scaled(w / r) * r - iw / 2.0).round() + iw / 2.0,
                cy: ((240.0 - y / 2.0 + dy) * r).round() + ih / 2.0,
                w: iw,
                h: ih,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: a,
                additive: false,
            });
        }
        cv.cursor = Some(cv.cmds.len());
        cv.cmds.extend(cursor);
    }
}

#[cfg(test)]
mod tests {
    use super::out_back;
    #[test]
    fn out_back_overshoots() {
        assert!(out_back(0.0).abs() < 1e-12);
        assert!((out_back(1.0) - 1.0).abs() < 1e-12);
        assert!(out_back(0.6) > 1.0);
    }

    #[test]
    fn clear_fades_out_earlier_messages_only() {
        let mut n = super::Notice::new(&[]);
        let msg = |t: f64| super::Msg {
            text: std::sync::Arc::new(osm_assets::Image {
                w: 1,
                h: 1,
                rgba: vec![255; 4],
            }),
            src: String::new(),
            img_h: 0.0,
            start: t,
            dur: 5000.0,
            kind: super::Kind::Warning,
            gone: None,
            progress: false,
        };
        n.msgs = vec![msg(0.0), msg(1000.0)];
        n.clear(1000.0);
        assert!(
            n.msgs[0]
                .gone
                .is_some_and(|g| g.t == 1000.0 && g.text == 1.0)
                && n.msgs[1].gone.is_none()
        );
    }

    #[test]
    fn progress_updates_in_place_and_waits_for_other_messages() {
        let mut n = super::Notice::new(&[]);
        let msg = |t: f64, progress: bool| super::Msg {
            text: std::sync::Arc::new(osm_assets::Image {
                w: 1,
                h: 1,
                rgba: vec![255; 4],
            }),
            src: String::new(),
            img_h: 0.0,
            start: t,
            dur: if progress { f64::INFINITY } else { 1000.0 },
            kind: super::Kind::Normal,
            gone: None,
            progress,
        };
        // another message showing: the progress waits
        n.msgs = vec![msg(0.0, false)];
        n.progress("x", 500.0, 768.0);
        assert!(n.msgs.len() == 1 && !n.msgs[0].progress);
        // a live progress message keeps its start (no new opening animation), and ends on end_progress
        n.msgs = vec![msg(0.0, true)];
        n.progress_text = "x".into();
        n.progress("x", 500.0, 768.0);
        assert!(
            n.msgs.len() == 1 && n.msgs[0].start == 0.0 && super::Notice::visible(&n.msgs[0], 1e9)
        );
        n.end_progress(600.0);
        assert!(n.msgs[0].gone.is_some());
    }

    #[test]
    fn bar_shows_at_once_and_counts_as_visible() {
        let m = super::Msg {
            text: std::sync::Arc::new(osm_assets::Image {
                w: 1,
                h: 1,
                rgba: vec![255; 4],
            }),
            src: String::new(),
            img_h: 0.0,
            start: 0.0,
            dur: 1000.0,
            kind: super::Kind::Normal,
            gone: None,
            progress: false,
        };
        // the text is still at 0, the bar is not: a message replaced in its first frame still fades out
        assert!(
            super::Notice::text_alpha(&m, 0.0) == 0.0
                && super::Notice::bar_alpha(&m, 0.0) == 180.0 / 255.0
                && super::Notice::visible(&m, 0.0)
        );
        assert!(!super::Notice::visible(&m, 1150.0));
    }
}
