//! The online overlays: stable's bancho status box (`BanchoStatusOverlay`: a black `notification` half-showing at the bottom centre
//! with `loading-small` spinning and the connection's state in 8 pt aliased text, screen pixels, all unscaled) and the `menu-connection` icon that
//! pulses while the connection fails (virtual (vw − 80, 450), Centre).
//! - Showing: every sprite fades in over 500 ms and moves up to its place over 500 (ease out); hiding: fades out over 3000 and drops
//!   25 px over 1500 (ease in). The whole box fades by 0.01 per 60 Hz frame: in while input is handled outside play, else out (so it
//!   stays hidden through the welcome sequence).
//! - The box widens with the text: x scale max(1, (text width + 40) / (texture width / 1.6)); the text and spinner move left with it.
//! - Failing: the icon goes to 0.6 over 500 ms, then 0.6 → 0.4 over 1600 and back over 500, repeating; recovered: out over 500. It is
//!   hidden while playing.
use crate::draw::{Canvas, Cmd};
use crate::skinned::{ease_out, Sp};
use osm_assets::{Image, Resources, SkinLookup};
use std::sync::Arc;

pub struct OnlineOverlay {
    bg: Option<Sp>, spinner: Option<Sp>, conn: Option<Sp>, font: Option<fontdue::Font>,
    text: String, img: Option<(String, usize, Arc<Image>)>,
    /// shown, since, (alpha, drop) when it changed
    visible: bool, since: f64, from: (f32, f32),
    /// the sprite manager's alpha, last frame
    mgr: f32, last: f64,
    /// failing since; the icon's alpha when the state changed
    failing: Option<f64>, conn_from: (f32, f64),
}

impl OnlineOverlay {
    pub fn new(skin: &SkinLookup, res: &[&Resources]) -> Self {
        let get = |n: &str| skin.find_in(n, osm_assets::Source::Builtin).map(|f| Sp { img: Arc::new(f.img), scale: f.scale });
        Self { bg: get("notification"), spinner: get("loading-small"), conn: get("menu-connection"),
            font: res.iter().find_map(|r| r.bytes("Aller")).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok()),
            text: String::new(), img: None, visible: false, since: f64::MIN, from: (0.0, 25.0), mgr: 0.0, last: f64::NAN, failing: None, conn_from: (0.0, f64::MIN) }
    }

    /// The status text; a new non-empty one shows the box.
    pub fn set_text(&mut self, t: &str, now: f64) {
        if self.text == t { return }
        self.text = t.to_string();
        if !t.is_empty() { self.set_visible(true, now) }
    }

    pub fn set_visible(&mut self, v: bool, now: f64) {
        if self.visible == v { return }
        self.from = self.state(now);
        (self.visible, self.since) = (v, now);
    }

    pub fn set_failing(&mut self, on: bool, now: f64) {
        if self.failing.is_some() == on { return }
        self.conn_from = (self.conn_alpha(now), now);
        self.failing = on.then_some(now);
    }

    /// (alpha, drop in px) of the box's sprites
    fn state(&self, now: f64) -> (f32, f32) {
        let t = (now - self.since) as f32;
        if self.visible {
            let k = (t / 500.0).clamp(0.0, 1.0);
            (self.from.0 + (1.0 - self.from.0) * k, self.from.1 * (1.0 - ease_out(k)))
        } else {
            let k = (t / 1500.0).clamp(0.0, 1.0);
            (self.from.0 * (1.0 - (t / 3000.0).clamp(0.0, 1.0)), self.from.1 + (25.0 - self.from.1) * k * k)
        }
    }

    fn conn_alpha(&self, now: f64) -> f32 {
        let (a0, t0) = self.conn_from;
        match self.failing {
            None => a0 * (1.0 - ((now - t0) / 500.0).clamp(0.0, 1.0) as f32),
            Some(f) => {
                let t = now - f;
                if t < 500.0 { return a0 + (0.6 - a0) * (t / 500.0) as f32 }
                let p = (t - 500.0) % 2100.0;
                if p < 1600.0 { 0.6 - 0.2 * (p / 1600.0) as f32 } else { 0.4 + 0.2 * ((p - 1600.0) / 500.0) as f32 }
            }
        }
    }

    /// Drawn under the game cursor (stable draws the cursor after the bancho status).
    /// `playing`: a play runs (the icon hides too); `no_input`: input isn't handled (the welcome sequence, the exit). Either fades the
    /// box's layer out instead of in.
    pub fn draw(&mut self, cv: &mut Canvas, now: f64, playing: bool, no_input: bool) {
        let cursor = cv.cmds.split_off(cv.cursor.unwrap_or(cv.cmds.len()));
        self.draw_sprites(cv, now, playing, no_input);
        if cv.cursor.is_some() { cv.cursor = Some(cv.cmds.len()) }
        cv.cmds.extend(cursor);
    }

    fn draw_sprites(&mut self, cv: &mut Canvas, now: f64, playing: bool, no_input: bool) {
        let frames = if self.last.is_nan() { 0.0 } else { ((now - self.last) / (1000.0 / 60.0)).clamp(0.0, 10.0) as f32 };
        self.last = now;
        self.mgr = (self.mgr + (if playing || no_input { -0.01 } else { 0.01 }) * frames).clamp(0.0, 1.0);
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        if let Some(c) = self.conn.as_ref().filter(|_| !playing) {
            let a = self.conn_alpha(now);
            let k = 0.625 * r / c.scale as f32;
            if a > 0.0 { cv.cmds.push(Cmd::Sprite { img: c.img.clone(), cx: w - 80.0 * r, cy: h - 30.0 * r, w: c.img.w as f32 * k, h: c.img.h as f32 * k, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: a, additive: false }) }
        }
        let (a, drop) = self.state(now);
        let a = a * self.mgr;
        if a <= 0.0 { return }
        let Some(font) = &self.font else { return };
        let hh = cv.h;
        if self.img.as_ref().is_none_or(|(t, ih, _)| *t != self.text || *ih != hh) {
            // 8 pt at any window size (the text isn't scaled with the window: TextRenderSpecific off), not anti-aliased (TextAa off)
            self.img = crate::select::text_image(font, &self.text, 8.0 * 4.0 / 3.0).map(|mut i| {
                for px in i.rgba.as_chunks_mut::<4>().0 { px[3] = if px[3] >= 128 { 255 } else { 0 } }
                (self.text.clone(), hh, Arc::new(i))
            });
        }
        // its measured width: px × 0.625 (pText.MeasureText without TextRenderSpecific)
        let tw = self.img.as_ref().map_or(0.0, |i| i.2.w as f32 * 0.625);
        let (cx, base) = (w / 2.0, h + drop);
        let mut sx = 1.0;
        if let Some(b) = &self.bg {
            let bw = b.img.w as f32 / b.scale as f32;
            sx = ((tw + 40.0) / (bw / 1.6)).max(1.0);
            let bh = b.img.h as f32 / b.scale as f32;
            cv.cmds.push(Cmd::Sprite { img: b.img.clone(), cx, cy: base, w: bw * sx, h: bh, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [0.0; 3], alpha: 128.0 / 255.0 * a, additive: false });
        }
        let left = -88.0 * sx - 30.0 * (sx - 1.0).max(0.0);
        if let Some(s) = &self.spinner {
            let (sw, sh) = (s.img.w as f32 / s.scale as f32, s.img.h as f32 / s.scale as f32);
            let ang = ((now % 1500.0) / 1500.0) as f32 * std::f32::consts::TAU;
            cv.cmds.push(Cmd::Sprite { img: s.img.clone(), cx: cx + left - 12.0, cy: base - 11.0, w: sw, h: sh, ang, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: a, additive: false });
        }
        if let Some((_, _, img)) = &self.img {
            let (iw, ih) = (img.w as f32, img.h as f32);
            cv.cmds.push(Cmd::Sprite { img: img.clone(), cx: (cx + left).round() + iw / 2.0, cy: (base - 18.0).round() + ih / 2.0, w: iw, h: ih, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: a, additive: false });
        }
    }
}

#[cfg(test)]
mod tests {
    /// While input isn't handled (the welcome sequence) the box stays hidden, and fades in once it is.
    #[test]
    fn hidden_until_input_is_handled() {
        let skin = osm_assets::SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &[], hires: false };
        let mut o = super::OnlineOverlay::new(&skin, &[]);
        o.set_text("Connecting to Bancho...", 0.0);
        let mut cv = crate::draw::Canvas::new(640, 480, 0);
        for t in 0..150 { o.draw(&mut cv, t as f64 * 16.7, false, true) }
        assert_eq!(o.mgr, 0.0);
        for t in 150..170 { o.draw(&mut cv, t as f64 * 16.7, false, false) }
        assert!(o.mgr > 0.15 && o.mgr < 0.25);
    }
}
