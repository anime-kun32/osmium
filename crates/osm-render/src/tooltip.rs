//! The global tooltip (a pSpriteText created in and drawn after the cursor).
//! Every frame it gets the tooltip string of the hovered input sprite. Text: Aller, size 9 − (H − 1024)/256,
//! white, on a GDI rounded rectangle (radius 4·H/768) filled (10,10,10,230) with a (80,80,80) border round(H/768) px wide; wraps at 400 units
//! when wider. Placed TopLeft at cursor + 10 px, pushed back inside the window. Fades in (200 ms) once text has been set for 120 ms, out over 200.
//! Text via `select::gdi_text` (em/6 side padding included). shortcut: the
//! "cursor shown" condition is taken as always true.
use crate::draw::{Canvas, Cmd};
use crate::select::wrapped_text;
use osm_assets::{Image, Resources};
use std::sync::Arc;

pub struct Tooltip {
    font: Option<fontdue::Font>,
    text: String,
    /// there is text to show; it has faded in; clear the text once faded out
    show: bool,
    shown: bool,
    clear: bool,
    /// ms the text has been waiting to show, last update
    delay: f64,
    last: f64,
    /// alpha transform: (start, from, to)
    fade: (f64, f32, f32),
    /// (text, window height, image)
    img: Option<(String, usize, Arc<Image>)>,
}

impl Tooltip {
    pub fn new(res: &[&Resources]) -> Self {
        let font = res
            .iter()
            .find_map(|r| r.bytes("Aller"))
            .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
        Self {
            font,
            text: String::new(),
            show: false,
            shown: false,
            clear: false,
            delay: 0.0,
            last: f64::NAN,
            fade: (f64::MIN, 0.0, 0.0),
            img: None,
        }
    }

    fn alpha(&self, now: f64) -> f32 {
        let (t, a, b) = self.fade;
        a + (b - a) * ((now - t) / 200.0).clamp(0.0, 1.0) as f32
    }

    /// The hovered sprite's tooltip, every frame (the text setter).
    pub fn set(&mut self, s: Option<&str>, now: f64) {
        let s = s.unwrap_or("");
        self.show = !s.is_empty();
        if s.is_empty() && self.alpha(now) > 0.0 {
            self.clear = true
        } else if self.text != s {
            self.clear = false;
            self.text = s.to_string()
        }
    }

    /// The update and the sprite, on top of everything drawn so far.
    pub fn draw(&mut self, cv: &mut Canvas, now: f64, mouse: (f32, f32)) {
        let dt = if self.last.is_nan() {
            0.0
        } else {
            now - self.last
        };
        self.last = now;
        let a = self.alpha(now);
        if a <= 0.0 && !self.show {
            if self.clear {
                self.clear = false;
                self.text.clear()
            }
            self.delay = 0.0;
        }
        if self.show && !self.shown {
            self.delay += dt;
            if self.delay > 120.0 {
                self.fade = (now, a, 1.0);
                self.shown = true
            }
        } else if !self.show && self.shown {
            self.fade = (now, a, 0.0);
            self.shown = false
        }
        let a = self.alpha(now);
        if a <= 0.0 || self.text.is_empty() {
            return;
        }
        let (w, h) = (cv.w as f32, cv.h as f32);
        if self
            .img
            .as_ref()
            .is_none_or(|(t, ih, _)| *t != self.text || *ih != cv.h)
        {
            let Some(i) = self.font.as_ref().and_then(|f| render(f, &self.text, h)) else {
                return;
            };
            self.img = Some((self.text.clone(), cv.h, Arc::new(i)));
        }
        let img = self.img.as_ref().unwrap().2.clone();
        let (bw, bh, r) = (img.w as f32, img.h as f32, h / 480.0);
        // The right/bottom tests compare virtual x/y with the window size in pixels, as stable does
        let mut p = (mouse.0 + 10.0, mouse.1 + 10.0);
        let over = (mouse.0 + bw + 20.0 * r - w, mouse.1 + bh + 20.0 * r - h);
        if p.0 / r > w - 120.0 && bw < w - 120.0 {
            p.0 -= bw + 20.0
        } else if over.0 > 0.0 {
            p.0 -= over.0
        }
        if p.1 / r > h - 80.0 && bh < h - 80.0 {
            p.1 -= bh + 20.0
        } else if over.1 > 0.0 {
            p.1 -= over.1
        }
        let (x, y) = (p.0.round(), p.1.round());
        cv.cmds.push(Cmd::Sprite {
            img,
            cx: x + bw / 2.0,
            cy: y + bh / 2.0,
            w: bw,
            h: bh,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0; 3],
            alpha: a,
            additive: false,
        });
    }
}

/// The GDI bitmap (with background, border width 1 and corner radii (4,4,4,4), all × H/768).
fn render(font: &fontdue::Font, s: &str, h: f32) -> Option<Image> {
    let k = h / 768.0;
    let px = (9.0 - (h - 1024.0) / 256.0) * k * 4.0 / 3.0;
    let mut t = wrapped_text(font, s, px, None)?;
    // wider than 400 units: wrap to a box exactly 400 wide (a (400,0) box; the width is kept because the background is opaque)
    let wrap = 400.0 * h / 480.0;
    let bw = if t.w as f32 > wrap {
        t = wrapped_text(font, s, px, Some(wrap))?;
        wrap as usize
    } else {
        t.w as usize
    };
    let bh = t.h as usize;
    let (rad, b) = (4.0 * k, k.round().max(0.0));
    let c = (b / 2.0).ceil();
    // signed distance to a rounded rectangle [0,x1]×[0,y1] (GDI: pixel centres on integer coordinates)
    let sd = |x: f32, y: f32, x1: f32, y1: f32| {
        let (qx, qy) = (
            (x - x1 / 2.0).abs() - (x1 / 2.0 - rad),
            (y - y1 / 2.0).abs() - (y1 / 2.0 - rad),
        );
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - rad
    };
    let mut rgba = vec![0u8; bw * bh * 4];
    for y in 0..bh {
        for x in 0..bw {
            let (fx, fy) = (x as f32, y as f32);
            let mut px_ = [0f32; 4];
            let mut over = |rgb: f32, al: f32| {
                for ch in 0..3 {
                    px_[ch] = rgb * al + px_[ch] * (1.0 - al)
                }
                px_[3] = al + px_[3] * (1.0 - al)
            };
            over(
                10.0 / 255.0,
                (0.5 - sd(fx, fy, bw as f32, bh as f32)).clamp(0.0, 1.0) * 230.0 / 255.0,
            );
            if b > 0.0 {
                over(
                    80.0 / 255.0,
                    (b / 2.0 + 0.5 - sd(fx, fy, bw as f32 - c, bh as f32 - c).abs())
                        .clamp(0.0, 1.0),
                )
            }
            let tx = x as i64;
            if (tx as u32) < t.w && (y as u32) < t.h {
                over(
                    1.0,
                    t.rgba[(y * t.w as usize + tx as usize) * 4 + 3] as f32 / 255.0,
                )
            }
            let o = (y * bw + x) * 4;
            let un = |v: f32| {
                if px_[3] > 0.0 {
                    (v / px_[3] * 255.0).round() as u8
                } else {
                    0
                }
            };
            rgba[o..o + 4].copy_from_slice(&[
                un(px_[0]),
                un(px_[1]),
                un(px_[2]),
                (px_[3] * 255.0).round() as u8,
            ]);
        }
    }
    Some(Image {
        w: bw as u32,
        h: bh as u32,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_fade_and_clear() {
        let mut t = Tooltip {
            font: None,
            ..Tooltip::new(&[])
        };
        let mut cv = Canvas::new(640, 480, 0);
        let mut step = |t: &mut Tooltip, s: Option<&str>, now: f64| {
            t.set(s, now);
            t.draw(&mut cv, now, (0.0, 0.0))
        };
        step(&mut t, Some("a"), 0.0);
        step(&mut t, Some("a"), 100.0);
        assert_eq!(t.alpha(100.0), 0.0);
        step(&mut t, Some("a"), 130.0); // > 120 ms: fade in starts
        assert!((t.alpha(230.0) - 0.5).abs() < 1e-6);
        step(&mut t, None, 330.0); // fade out; the text stays until it is gone
        assert_eq!(t.text, "a");
        step(&mut t, None, 600.0);
        assert_eq!(t.text, "");
        assert_eq!(t.delay, 0.0);
    }
}
