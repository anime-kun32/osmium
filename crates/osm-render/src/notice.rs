//! Centre message box (shown with a text, a duration and a type), e.g.
//! "Mouse buttons are enabled.": 18 pt white text centred on virtual y = 240 over a full-width (0,0,0,180) bar 1.5× the text height that opens
//! from the centre line (VectorScale + Movement over 300 ms, easing 30 = OutBack); both fade out over [ms, ms + 150]. A new message replaces a
//! still-visible one, which fades out over 300 ms and drops 15 px (InQuad, 600 ms).
//! shortcut: type 0 only (type 2 = red bar and type 1 = test-build overlay are unused here); no word wrap at the screen width.
use crate::draw::{Canvas, Cmd};
use crate::select::text_image;
use osm_assets::{Image, Resources};
use std::sync::Arc;

struct Msg { text: Arc<Image>, start: f64, dur: f64,
    /// (time it was replaced, alpha factor then)
    gone: Option<(f64, f32)> }

/// Aller Light and Aller (stable drops " Light" below 20 pt)
pub struct Notice { light: Option<fontdue::Font>, regular: Option<fontdue::Font>, msgs: Vec<Msg> }

/// Text effect 2: the string at (±d, ±d) in (20,20,20) alpha 160, then the white text over it.
/// shortcut: d = 1 px; stable uses clamp(pt / 14, 0.5, 1), which is below 1 only for windows under ~600 px tall.
pub(crate) fn bordered(t: &Image) -> Image {
    let (w, h) = (t.w as usize + 2, t.h as usize + 2);
    // premultiplied accumulation, 0..1
    let mut acc = vec![[0f32; 4]; w * h];
    let cov = |x: usize, y: usize| t.rgba[(y * t.w as usize + x) * 4 + 3] as f32 / 255.0;
    let mut over = |x: usize, y: usize, rgb: f32, a: f32| { let p = &mut acc[y * w + x]; for c in 0..3 { p[c] = rgb * a + p[c] * (1.0 - a) } p[3] = a + p[3] * (1.0 - a) };
    for (ox, oy) in [(2, 2), (0, 2), (2, 0), (0, 0)] { for y in 0..t.h as usize { for x in 0..t.w as usize { over(x + ox, y + oy, 20.0 / 255.0, cov(x, y) * 160.0 / 255.0) } } }
    for y in 0..t.h as usize { for x in 0..t.w as usize { over(x + 1, y + 1, 1.0, cov(x, y)) } }
    let rgba = acc.iter().flat_map(|p| { let a = p[3]; let c = |v: f32| if a > 0.0 { (v / a * 255.0).round() as u8 } else { 0 }; [c(p[0]), c(p[1]), c(p[2]), (a * 255.0).round() as u8] }).collect();
    Image { w: w as u32, h: h as u32, rgba }
}

/// Easing 30: OutBack, s = 1.70158.
pub(crate) fn out_back(x: f64) -> f64 { let (s, x) = (1.70158, x.clamp(0.0, 1.0) - 1.0); x * x * ((s + 1.0) * x + s) + 1.0 }

impl Notice {
    pub fn new(res: &[&Resources]) -> Self {
        let font = |n: &str| res.iter().find_map(|r| r.bytes(n)).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
        Self { light: font("Aller_Lt"), regular: font("Aller"), msgs: vec![] }
    }

    /// Fade (without the replacement factor) of message `m` at `now`: in over 100 ms, out over [dur, dur + 150].
    fn fade(m: &Msg, now: f64) -> f32 { let t = now - m.start; (if t < m.dur { t / 100.0 } else { 1.0 - (t - m.dur) / 150.0 }).clamp(0.0, 1.0) as f32 }

    /// Show `text` for `ms` at `now` (window height `h` px, for the text size).
    pub fn show(&mut self, text: &str, ms: f64, now: f64, h: f32) {
        // the previous message fades from where it is, only if it is still visible (alpha > 0.01)
        self.msgs.retain(|m| m.gone.is_some_and(|(g, _)| now - g < 600.0) || (m.gone.is_none() && Self::fade(m, now) > 0.01));
        for m in self.msgs.iter_mut().filter(|m| m.gone.is_none()) { m.gone = Some((now, Self::fade(m, now))) }
        // pSpriteText size 18 -> 18·H/768 pt -> px at 96/72
        let pt = 18.0 * h / 768.0;
        let font = if pt < 20.0 { &self.regular } else { &self.light };
        if let Some(img) = font.as_ref().and_then(|f| text_image(f, text, pt * 4.0 / 3.0)) { self.msgs.push(Msg { text: Arc::new(bordered(&img)), start: now, dur: ms, gone: None }) }
    }

    pub fn draw(&mut self, cv: &mut Canvas, now: f64) {
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        self.msgs.retain(|m| match m.gone { Some((g, _)) => now - g < 600.0, None => now - m.start < m.dur + 150.0 });
        // under the cursor, like the volume overlay
        let cursor = cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len()));
        for m in &self.msgs {
            let (a, dy) = match m.gone { Some((g, a0)) => (a0 * (1.0 - ((now - g) / 300.0) as f32).max(0.0), 15.0 * (((now - g) / 600.0).min(1.0) as f32).powi(2)), None => (Self::fade(m, now), 0.0) };
            if a <= 0.0 { continue }
            // text height in virtual units; the bar is 1.5× that, opening from y = 240
            let y = m.text.h as f32 / r;
            let e = out_back((now - m.start) / 300.0) as f32;
            let (top, bh) = (240.0 - 0.75 * y * e + dy, 1.5 * y * e);
            cv.cmds.push(Cmd::Sprite { img: Arc::new(Image { w: 1, h: 1, rgba: vec![255; 4] }), cx: w / 2.0, cy: (top + bh / 2.0) * r, w, h: bh * r, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [0.0; 3], alpha: a * 180.0 / 255.0, additive: false });
            let (iw, ih) = (m.text.w as f32, m.text.h as f32);
            cv.cmds.push(Cmd::Sprite { img: m.text.clone(), cx: (w / 2.0 - iw / 2.0).round() + iw / 2.0, cy: ((240.0 - y / 2.0 + dy) * r).round() + ih / 2.0, w: iw, h: ih, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: a, additive: false });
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
}
