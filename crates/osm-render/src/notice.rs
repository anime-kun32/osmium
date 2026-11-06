//! Centre message box (shown with a text, a duration and a type), e.g.
//! "Mouse buttons are enabled.": 18 pt white text centred on virtual y = 240 over a full-width (0,0,0,180) bar 1.5× the text height that opens
//! from the centre line (VectorScale + Movement over 300 ms, easing 30 = OutBack); both fade out over [ms, ms + 150]. A new message replaces a
//! still-visible one, which fades out over 300 ms and drops 15 px (InQuad, 600 ms).
//! Types: 0 black bar; 1 warning (orange bar (255,186,0), text border (146,82,0), two `test-build-overlay` stripes along the bar's edges
//! drifting 100 units over the message's time); 2 red bar. Lines are centred.
//! shortcut: no word wrap at the screen width (stable lays the text out in a window-wide box; every message here fits).
use crate::draw::{Canvas, Cmd};
use crate::select::gdi_text_aligned;
use osm_assets::{Image, Resources};
use std::sync::Arc;

/// The kind of centre message (stable's notification type).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Normal, Warning, Error }

struct Msg { text: Arc<Image>, start: f64, dur: f64, kind: Kind,
    /// (time it was replaced, alpha factor then)
    gone: Option<(f64, f32)> }

/// Aller Light and Aller (stable drops " Light" below 20 pt)
pub struct Notice { light: Option<fontdue::Font>, regular: Option<fontdue::Font>, msgs: Vec<Msg>,
    /// built-in `test-build-overlay` (image, texture scale) for warnings
    stripe: Option<(Arc<Image>, f32)> }

/// Text effect 2: the string at (±d, ±d) in (20,20,20) alpha 160, then the white text over it.
/// shortcut: d = 1 px; stable uses clamp(pt / 14, 0.5, 1), which is below 1 only for windows under ~600 px tall.
pub(crate) fn bordered(t: &Image) -> Image { bordered_with(t, (20, 20, 20, 160)) }

/// `bordered` with another border brush (r, g, b, alpha).
pub(crate) fn bordered_with(t: &Image, (br, bg, bb, ba): (u8, u8, u8, u8)) -> Image {
    let (w, h) = (t.w as usize + 2, t.h as usize + 2);
    // premultiplied accumulation, 0..1
    let mut acc = vec![[0f32; 4]; w * h];
    let cov = |x: usize, y: usize| t.rgba[(y * t.w as usize + x) * 4 + 3] as f32 / 255.0;
    let border = [br, bg, bb].map(|v| v as f32 / 255.0);
    let mut over = |x: usize, y: usize, rgb: [f32; 3], a: f32| { let p = &mut acc[y * w + x]; for c in 0..3 { p[c] = rgb[c] * a + p[c] * (1.0 - a) } p[3] = a + p[3] * (1.0 - a) };
    for (ox, oy) in [(2, 2), (0, 2), (2, 0), (0, 0)] { for y in 0..t.h as usize { for x in 0..t.w as usize { over(x + ox, y + oy, border, cov(x, y) * ba as f32 / 255.0) } } }
    for y in 0..t.h as usize { for x in 0..t.w as usize { over(x + 1, y + 1, [1.0; 3], cov(x, y)) } }
    let rgba = acc.iter().flat_map(|p| { let a = p[3]; let c = |v: f32| if a > 0.0 { (v / a * 255.0).round() as u8 } else { 0 }; [c(p[0]), c(p[1]), c(p[2]), (a * 255.0).round() as u8] }).collect();
    Image { w: w as u32, h: h as u32, rgba }
}

/// Easing 30: OutBack, s = 1.70158.
pub(crate) fn out_back(x: f64) -> f64 { let (s, x) = (1.70158, x.clamp(0.0, 1.0) - 1.0); x * x * ((s + 1.0) * x + s) + 1.0 }

impl Notice {
    pub fn new(res: &[&Resources]) -> Self {
        let font = |n: &str| res.iter().find_map(|r| r.bytes(n)).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
        let stripe = res.iter().find_map(|r| r.image("test-build-overlay@2x")).map(|i| (Arc::new(i), 2.0))
            .or_else(|| res.iter().find_map(|r| r.image("test-build-overlay")).map(|i| (Arc::new(i), 1.0)));
        Self { light: font("Aller_Lt"), regular: font("Aller"), msgs: vec![], stripe }
    }

    /// Fade (without the replacement factor) of message `m` at `now`: in over 100 ms, out over [dur, dur + 150].
    fn fade(m: &Msg, now: f64) -> f32 { let t = now - m.start; (if t < m.dur { t / 100.0 } else { 1.0 - (t - m.dur) / 150.0 }).clamp(0.0, 1.0) as f32 }

    /// Show `text` for `ms` at `now` (window height `h` px, for the text size).
    pub fn show(&mut self, text: &str, ms: f64, now: f64, h: f32) { self.show_kind(text, ms, now, h, Kind::Normal) }

    /// `show` as a warning / error message.
    pub fn show_kind(&mut self, text: &str, ms: f64, now: f64, h: f32, kind: Kind) {
        // the previous message fades from where it is, only if it is still visible (alpha > 0.01)
        self.msgs.retain(|m| m.gone.is_some_and(|(g, _)| now - g < 600.0) || (m.gone.is_none() && Self::fade(m, now) > 0.01));
        for m in self.msgs.iter_mut().filter(|m| m.gone.is_none()) { m.gone = Some((now, Self::fade(m, now))) }
        // pSpriteText size 18 -> 18·H/768 pt -> px at 96/72
        let pt = 18.0 * h / 768.0;
        let font = if pt < 20.0 { &self.regular } else { &self.light };
        // the warning's border colour only takes when the scaled border width rounds to 1 px (H < 1152); otherwise GDI's grey
        let border = if kind == Kind::Warning && (h / 768.0).round() == 1.0 { (146, 82, 0, 255) } else { (20, 20, 20, 160) };
        if let Some(img) = font.as_ref().and_then(|f| gdi_text_aligned(f, text, pt * 4.0 / 3.0, false, true)) { self.msgs.push(Msg { text: Arc::new(bordered_with(&img, border)), start: now, dur: ms, kind, gone: None }) }
    }

    /// Clears the shown message (stable on every screen change, and when a break ends in play): it fades out over 300 ms and drops
    /// 15 px. One shown at this same `now` stays (stable shows messages on the next scheduler pass, after the clear).
    pub fn clear(&mut self, now: f64) {
        for m in self.msgs.iter_mut().filter(|m| m.gone.is_none() && m.start < now) { m.gone = Some((now, Self::fade(m, now))) }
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
            let bar = match m.kind { Kind::Normal => [0.0; 3], Kind::Warning => [255.0, 186.0, 0.0], Kind::Error => [255.0, 0.0, 0.0] };
            cv.rect(0.0, top * r, w, (top + bh) * r, bar, a * 180.0 / 255.0, false);
            // warning stripes (×1.5): one sitting on the bar's top edge drifting 0 → −100, one flipped under its bottom edge drifting −100 → 0;
            // fade in over 300 ms, out with the message
            if let (Kind::Warning, Some((img, sc))) = (m.kind, &self.stripe) {
                let p = ((now - m.start) / m.dur).clamp(0.0, 1.0) as f32;
                let sa = a.min(((now - m.start) / 300.0).clamp(0.0, 1.0) as f32);
                let (sw, sh) = (img.w as f32 / sc * 1.5 * 0.625 * r, img.h as f32 / sc * 1.5 * 0.625 * r);
                for (x, y, flip) in [(-100.0 * p, (240.0 - 0.75 * y + dy) * r - sh, false), (-100.0 + 100.0 * p, (240.0 + 0.75 * y + dy) * r, true)] {
                    cv.cmds.push(Cmd::Sprite { img: img.clone(), cx: x * r + sw / 2.0, cy: y + sh / 2.0, w: sw, h: sh, ang: 0.0, uv: if flip { [0.0, 1.0, 1.0, 0.0] } else { [0.0, 0.0, 1.0, 1.0] }, tint: [1.0; 3], alpha: sa, additive: false });
                }
            }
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

    #[test]
    fn clear_fades_out_earlier_messages_only() {
        let mut n = super::Notice::new(&[]);
        let msg = |t: f64| super::Msg { text: std::sync::Arc::new(osm_assets::Image { w: 1, h: 1, rgba: vec![255; 4] }), start: t, dur: 5000.0, kind: super::Kind::Warning, gone: None };
        n.msgs = vec![msg(0.0), msg(1000.0)];
        n.clear(1000.0);
        assert!(n.msgs[0].gone.is_some_and(|g| g.0 == 1000.0 && g.1 == 1.0) && n.msgs[1].gone.is_none());
    }
}
