//! The BeatmapImport mode's screen, shown while song select's import runs.
//! Built-in `beatmapimport-top` (field 7 = top centre, origin TopCentre; a second copy at alpha 0.9 and VectorScale (2, 1) when the virtual
//! width is over 860) and `beatmapimport-spinner` (field 10, Centre, at (0, 70), depth 1, colour (255, 96, 171)): FadeIn(2000) from 0,
//! rotation 0 → 2π per 1500 ms looping, scale 0.5 → 1.3 (0-200 ms, Out), → 0.9 (200-400, In), → 1 (400-500, Out).
//! Status lines: at most one per frame (later ones that frame are dropped). Each is a pSpriteText size 14, white, Centre, at
//! (vw/2, 240); on each new line every visible line (alpha > 0.01, the new one included) moves up 20 over 500 ms from the end of its previous
//! move and fades out from its current alpha over 10 s; lines above y = 0 are dropped.
use crate::draw::{Canvas, Cmd};
use crate::select::text_image;
use crate::skinned::{ease_out, sprite, Sp};
use osm_assets::{Image, Resources, SkinLookup, Source};
use std::sync::Arc;

struct Line {
    img: Arc<Image>,
    from: f32,
    to: f32,
    moved: f64,
    a0: f32,
    faded: f64,
}

impl Line {
    fn y(&self, now: f64) -> f32 {
        self.from + (self.to - self.from) * ((now - self.moved) / 500.0).clamp(0.0, 1.0) as f32
    }
    fn alpha(&self, now: f64) -> f32 {
        self.a0 * (1.0 - ((now - self.faded) / 10000.0).clamp(0.0, 1.0) as f32)
    }
}

pub struct ImportScreen {
    top: Option<Sp>,
    spinner: Option<Sp>,
    /// Aller, Aller Light
    fonts: [Option<fontdue::Font>; 2],
    lines: Vec<Line>,
    born: f64,
    open: bool,
}

impl ImportScreen {
    pub fn new(skin: &SkinLookup, res: &[&Resources], now: f64) -> Self {
        let get = |n: &str| {
            skin.find_in(n, Source::Builtin).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        Self {
            top: get("beatmapimport-top"),
            spinner: get("beatmapimport-spinner"),
            fonts: [font("Aller"), font("Aller_Lt")],
            lines: vec![],
            born: now,
            open: true,
        }
    }

    /// A status line; `h`: window height px, for the text size.
    pub fn post(&mut self, text: &str, now: f64, h: f32) {
        if !std::mem::take(&mut self.open) {
            return;
        }
        // pSpriteText 14 -> 14·H/768 pt -> px at 96/72; Aller Light from 20 pt, plain Aller below
        let pt = 14.0 * h / 768.0;
        let f = self.fonts[(pt >= 20.0) as usize]
            .as_ref()
            .or(self.fonts[0].as_ref());
        if let Some(img) = f.and_then(|f| text_image(f, text, pt * 4.0 / 3.0)) {
            self.add(Arc::new(img), now)
        }
    }

    fn add(&mut self, img: Arc<Image>, now: f64) {
        self.lines.push(Line {
            img,
            from: 240.0,
            to: 240.0,
            moved: now,
            a0: 1.0,
            faded: now,
        });
        self.lines.retain(|l| l.y(now) >= 0.0);
        for l in &mut self.lines {
            let a = l.alpha(now);
            if a > 0.01 {
                (l.from, l.to, l.moved, l.a0, l.faded) = (l.to, l.to - 20.0, now, a, now)
            }
        }
    }

    pub fn draw(&mut self, cv: &mut Canvas, now: f64) {
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        let vw = crate::width_scaled(w / r);
        self.open = true;
        self.lines.retain(|l| l.alpha(now) > 0.0);
        for l in &self.lines {
            let (iw, ih) = (l.img.w as f32, l.img.h as f32);
            cv.cmds.push(Cmd::Sprite {
                img: l.img.clone(),
                cx: (vw / 2.0 * r - iw / 2.0).round() + iw / 2.0,
                cy: (l.y(now) * r - ih / 2.0).round() + ih / 2.0,
                w: iw,
                h: ih,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: l.alpha(now),
                additive: false,
            });
        }
        let unit = r * 0.625;
        if let Some(t) = &self.top {
            let k = unit / t.scale as f32;
            let (tw, th) = (t.img.w as f32 * k, t.img.h as f32 * k);
            cv.cmds.push(Cmd::Sprite {
                img: t.img.clone(),
                cx: w / 2.0,
                cy: th / 2.0,
                w: tw,
                h: th,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: 1.0,
                additive: false,
            });
            if vw > 860.0 {
                cv.cmds.push(Cmd::Sprite {
                    img: t.img.clone(),
                    cx: w / 2.0,
                    cy: th / 2.0,
                    w: tw * 2.0,
                    h: th,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: 0.9,
                    additive: false,
                })
            }
        }
        if let Some(s) = &self.spinner {
            let t = (now - self.born) as f32;
            status_spinner(
                cv,
                s,
                w / 2.0,
                h / 2.0 + 70.0 * r,
                unit,
                t,
                (255, 96, 171),
                (t / 2000.0).clamp(0.0, 1.0),
            );
        }
    }
}

/// The status dialog's spinner, `t` ms after it was made: a turn per 1500 ms, popping 0.5 → 1.3 (0-200 ms, Out) → 0.9 (200-400, In)
/// → 1 (400-500, Out).
fn status_spinner(
    cv: &mut Canvas,
    s: &Sp,
    cx: f32,
    cy: f32,
    unit: f32,
    t: f32,
    rgb: (u8, u8, u8),
    alpha: f32,
) {
    let lerp = |a: f32, b: f32, x: f32| a + (b - a) * x;
    let scale = if t < 200.0 {
        lerp(0.5, 1.3, ease_out(t / 200.0))
    } else if t < 400.0 {
        lerp(1.3, 0.9, ((t - 200.0) / 200.0).powi(2))
    } else {
        lerp(0.9, 1.0, ease_out(((t - 400.0) / 100.0).min(1.0)))
    };
    let ang = (t.max(0.0) % 1500.0) / 1500.0 * std::f32::consts::TAU;
    sprite(cv, s, cx, cy, unit, scale, ang, rgb, alpha, false);
}

/// The Player's loading spinner: the status dialog's spinner centred on the screen in a random default combo colour. It fades in
/// over [1000, 1400] ms after the Player starts; when the map's load completes it fades out over 500 ms from where it is (gone at once
/// if it hadn't shown yet), and the song waits for that. Drawn only until the Player counts as loaded.
pub struct LoadSpinner {
    sp: Option<Sp>,
    born: f64,
    rgb: (u8, u8, u8),
    /// (load-complete time, alpha then)
    out: Option<(f64, f32)>,
}

impl LoadSpinner {
    /// `colour`: which of the 4 default combo colours (stable picks one at random).
    pub fn new(skin: &SkinLookup, now: f64, colour: usize) -> Self {
        let sp = skin
            .find_in("beatmapimport-spinner", Source::Builtin)
            .map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            });
        let (r, g, b) = crate::DEFAULT_COLOURS[colour % 4];
        Self {
            sp,
            born: now,
            rgb: (r, g, b),
            out: None,
        }
    }

    pub fn alpha(&self, now: f64) -> f32 {
        match self.out {
            Some((at, a)) => a * (1.0 - ((now - at) / 500.0).clamp(0.0, 1.0) as f32),
            None => ((now - self.born - 1000.0) / 400.0).clamp(0.0, 1.0) as f32,
        }
    }

    /// The map's load completed (once).
    pub fn load_complete(&mut self, now: f64) {
        if self.out.is_none() {
            self.out = Some((now, self.alpha(now)))
        }
    }

    /// Faded out after the load: the song may start.
    pub fn gone(&self, now: f64) -> bool {
        self.out.is_some() && self.alpha(now) <= 0.0
    }

    pub fn draw(&self, cv: &mut Canvas, now: f64) {
        let a = self.alpha(now);
        if let (Some(s), true) = (&self.sp, a > 0.0) {
            let r = cv.h as f32 / 480.0;
            status_spinner(
                cv,
                s,
                cv.w as f32 / 2.0,
                cv.h as f32 / 2.0,
                r * 0.625,
                (now - self.born) as f32,
                self.rgb,
                a,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_scroll_up_and_fade() {
        let mut s = ImportScreen {
            top: None,
            spinner: None,
            fonts: [None, None],
            lines: vec![],
            born: 0.0,
            open: true,
        };
        let img = Arc::new(Image {
            w: 1,
            h: 1,
            rgba: vec![255; 4],
        });
        s.add(img.clone(), 0.0);
        assert_eq!(s.lines[0].y(500.0), 220.0);
        s.add(img.clone(), 5000.0);
        // the first line: half faded at 5 s, then a fresh 10 s fade from 0.5; both one step further up
        assert!((s.lines[0].alpha(10000.0) - 0.25).abs() < 1e-6);
        assert_eq!((s.lines[0].y(5500.0), s.lines[1].y(5500.0)), (200.0, 220.0));
        // one line per frame: `draw` reopens
        s.post("x", 6000.0, 480.0);
        assert!(!s.open);
    }

    #[test]
    fn load_spinner_fades() {
        let mut s = LoadSpinner {
            sp: None,
            born: 0.0,
            rgb: (0, 0, 0),
            out: None,
        };
        assert_eq!(
            (s.alpha(999.0), s.alpha(1200.0), s.alpha(1400.0)),
            (0.0, 0.5, 1.0)
        );
        // loaded half-way in: 0.5 → 0 over 500 ms, then the song may start
        s.load_complete(1200.0);
        assert!(!s.gone(1600.0) && (s.alpha(1450.0) - 0.25).abs() < 1e-6 && s.gone(1700.0));
        // loaded before it showed: gone at once
        let mut s = LoadSpinner {
            sp: None,
            born: 0.0,
            rgb: (0, 0, 0),
            out: None,
        };
        assert!(!s.gone(500.0));
        s.load_complete(500.0);
        assert!(s.gone(500.0) && s.alpha(1300.0) == 0.0);
    }
}
