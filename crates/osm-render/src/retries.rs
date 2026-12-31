//! The retry counter (stable's Player metadata display): after more than one retry in a row, "{n} retries and counting..." (14 pt bold,
//! white, with pText's shadow) at the screen's top left (0, 30): it slides in from x −20 (easing out) while fading in, 1000–1500 ms
//! after it's shown, and fades out 3500–4500 ms.
use crate::draw::{Canvas, Cmd};
use osm_assets::{Image, Resources};
use std::sync::Arc;

pub struct RetryCounter {
    font: Option<fontdue::Font>,
    text: String,
    img: Option<(usize, Arc<Image>)>,
    at: Option<f64>,
}

impl RetryCounter {
    /// `text`: `Player_RetriesCounting` with the count in.
    pub fn new(res: &[&Resources], text: String) -> Self {
        let font = res
            .iter()
            .find_map(|r| r.bytes("Aller_Bd"))
            .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
        Self {
            font,
            text,
            img: None,
            at: None,
        }
    }

    /// Its transforms start from `now` (the leaderboard got its scores).
    pub fn show(&mut self, now: f64) {
        self.at = Some(now)
    }

    pub fn draw(&mut self, cv: &mut Canvas, now: f64) {
        let Some(t0) = self.at else { return };
        let t = now - t0;
        if !(1000.0..4500.0).contains(&t) {
            return;
        }
        let p = ((t - 1000.0) / 500.0).clamp(0.0, 1.0) as f32;
        let alpha = if t < 3500.0 {
            p
        } else {
            1.0 - ((t - 3500.0) / 1000.0) as f32
        };
        if self.img.as_ref().is_none_or(|i| i.0 != cv.h) {
            let px = 14.0 * cv.h as f32 / 768.0 * 4.0 / 3.0;
            self.img = self
                .font
                .as_ref()
                .and_then(|f| crate::select::gdi_text(f, &self.text, px, true))
                .map(|i| (cv.h, Arc::new(i)));
        }
        let Some((_, img)) = self.img.clone() else {
            return;
        };
        let r = cv.h as f32 / 480.0;
        let x = -20.0 * (1.0 - crate::skinned::ease_out(p));
        let (w, h) = (img.w as f32, img.h as f32);
        cv.cmds.push(Cmd::Sprite {
            img,
            cx: (x * r).round() + w / 2.0,
            cy: (30.0 * r).round() + h / 2.0,
            w,
            h,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0; 3],
            alpha,
            additive: false,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slides_in_then_fades_out() {
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let mut c = RetryCounter::new(&b, "2 retries and counting...".into());
        let at = |c: &mut RetryCounter, t: f64| {
            let mut cv = Canvas::new(1280, 720, 0);
            c.draw(&mut cv, t);
            cv.cmds.first().map(|x| match x {
                Cmd::Sprite { alpha, cx, w, .. } => (*alpha, cx - w / 2.0),
                _ => unreachable!(),
            })
        };
        assert_eq!(at(&mut c, 0.0), None);
        c.show(0.0);
        assert_eq!(at(&mut c, 999.0), None);
        let (a, x) = at(&mut c, 1250.0).unwrap();
        assert!(a > 0.4 && a < 0.6 && x < 0.0);
        assert_eq!(at(&mut c, 2000.0), Some((1.0, 0.0)));
        assert!(at(&mut c, 4000.0).unwrap().0 < 0.6);
        assert_eq!(at(&mut c, 4500.0), None);
    }
}
