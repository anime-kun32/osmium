//! osmium's own: osu!(lazer)'s "Welcome" intro sequence ("Intro sequence" option), its take on the classic intro: on black, the
//! welcome text over a black disc with dark blue spectrum bars around it (fed by a piano sample), fading in and growing until the menu
//! appears and the looping theme starts. Its files are ppy's osu-resources (CC BY-NC 4.0), fetched into `Data/lazer` by the game.
//!
//! Layout is in lazer's units, as `intro_triangles`.
use crate::draw::{Canvas, Cmd};
use osm_assets::Image;
use std::{path::Path, sync::Arc};

/// The files the intro needs (from `intro_triangles::SOURCE`; `Tracks/welcome.osz` is unpacked into `welcome/`).
pub const FILES: &[&str] = &["Tracks/welcome.osz", "Textures/Intro/Welcome/welcome_text.png", "Samples/Intro/Welcome/welcome.mp3",
    "Samples/Intro/Welcome/welcome_piano.mp3", "Samples/Intro/Welcome/seeya.mp3"];

/// The sequence ends: the menu appears (fading in over `FADE_MS`) and the theme starts.
pub const LIFT_MS: f64 = 2142.0;
pub const FADE_MS: f64 = 200.0;

const BARS: usize = 200;
const ROUNDS: usize = 5;
const BAR_LENGTH: f32 = 600.0;
/// the black disc's diameter; the bars start at 0.94 of it
const DISC: f32 = 480.0;

pub struct Welcome {
    /// the welcome text and its scale (2: a hi-res image); the game swaps in the skin's own for supporters
    pub text: (Arc<Image>, f32),
    /// the piano sample (mono, 44.1 kHz) the bars follow
    piano: Vec<f32>,
    /// the bars' levels, where the next refresh reads the spectrum from (it turns 5 bars each time), and when it is due (every 50 ms)
    levels: [f32; BARS], offset: usize, next_refresh: f64, prev_t: f64,
}

impl Welcome {
    /// The intro from the files in `dir` (`Data/lazer`); `None` if any is missing or broken.
    pub fn load(dir: &Path) -> Option<Self> {
        let text = osm_assets::decode_png(&std::fs::read(dir.join("Textures/Intro/Welcome/welcome_text.png")).ok()?)?;
        let s = osm_audio::decode_compressed(&std::fs::read(dir.join("Samples/Intro/Welcome/welcome_piano.mp3")).ok()?)?;
        Some(Self { text: (Arc::new(text), 2.0), piano: s.l.iter().zip(&s.r).map(|(l, r)| (l + r) * 0.5).collect(), levels: [0.0; BARS], offset: 0, next_refresh: 50.0, prev_t: 0.0 })
    }

    /// The piano's 256 spectrum magnitudes at `t` ms into it (a 512-sample Hann-windowed FFT of what just played).
    fn spectrum(&self, t: f64) -> [f32; 256] {
        let end = (t * osm_audio::RATE as f64 / 1000.0) as i64;
        let mut x: Vec<(f32, f32)> = (0..512i64).map(|i| {
            let s = usize::try_from(end - 512 + i).ok().and_then(|p| self.piano.get(p)).copied().unwrap_or(0.0);
            (s * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / 512.0).cos()), 0.0)
        }).collect();
        crate::menu::fft(&mut x);
        std::array::from_fn(|i| (x[i].0 * x[i].0 + x[i].1 * x[i].1).sqrt() / 128.0)
    }

    /// Advance to `t` ms from the sequence's start: every 50 ms each bar rises to half the spectrum's value at its (turning) place if
    /// that is higher; every update each decays by elapsed x 0.0024 x (level + 0.03).
    // shortcut: only the piano feeds the bars; with menu music off lazer adds the fading-in song's spectrum too, port it if missed
    pub fn update(&mut self, t: f64) {
        if t >= self.next_refresh {
            // (a late refresh isn't repeated to catch up)
            self.next_refresh = t + 50.0;
            let amps = self.spectrum(t);
            for (i, l) in self.levels.iter_mut().enumerate() { *l = l.max(amps[(i + self.offset) % BARS] * 0.5) }
            self.offset = (self.offset + 5) % BARS;
        }
        let decay = ((t - self.prev_t).max(0.0) * 0.0024) as f32;
        self.prev_t = t;
        for l in &mut self.levels { *l = (*l - decay * (*l + 0.03)).max(0.0) }
    }

    /// Draw the sequence at `t` ms from its start (before `LIFT_MS`), over the black cover, on a `w` x `h` px screen: everything
    /// fades in over 1800 ms and grows from 0.9 to 1 over the whole sequence; the text unfolds vertically over 400 ms (ease out).
    pub fn draw(&self, cv: &mut Canvas, t: f64, (w, h): (usize, usize)) {
        let u = (w as f32 / 1024.0).min(h as f32 / 768.0);
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        let alpha = (t / 1800.0).clamp(0.0, 1.0) as f32;
        let k = (0.9 + 0.1 * (t / LIFT_MS).clamp(0.0, 1.0) as f32) * u;
        if alpha <= 0.0 { return }
        // the bars: 5 rounds of 200 around the disc, dark blue at 20 %, additive, each as wide as its share of the circle
        let r = DISC * 0.94 / 2.0;
        let half = r * (2.0 * (1.0 - (std::f32::consts::TAU / BARS as f32).cos())).sqrt() / 2.0;
        let mut pts = vec![];
        for j in 0..ROUNDS {
            for (i, &l) in self.levels.iter().enumerate().filter(|l| *l.1 >= 1.0 / BAR_LENGTH) {
                let (sn, cs) = (std::f32::consts::TAU * (i as f32 / BARS as f32 + j as f32 / ROUNDS as f32)).sin_cos();
                let p = |along: f32, side: f32| (cx + (cs * (r + along) - sn * side) * k, cy + (sn * (r + along) + cs * side) * k);
                let (a, b, c, d) = (p(0.0, -half), p(BAR_LENGTH * l, -half), p(BAR_LENGTH * l, half), p(0.0, half));
                pts.extend([a, b, c, a, c, d]);
            }
        }
        if !pts.is_empty() { cv.cmds.push(Cmd::Tris { pts, rgb: [0.0, 0.0, 139.0], alpha: 0.2 * alpha, additive: true }) }
        // the black disc
        let ring: Vec<(f32, f32)> = (0..=128).map(|i| { let (sn, cs) = (std::f32::consts::TAU * i as f32 / 128.0).sin_cos(); (cx + cs * DISC / 2.0 * k, cy + sn * DISC / 2.0 * k) }).collect();
        cv.cmds.push(Cmd::Tris { pts: ring.windows(2).flat_map(|e| [(cx, cy), e[0], e[1]]).collect(), rgb: [0.0; 3], alpha, additive: false });
        // the text
        let (img, scale) = &self.text;
        let unfold = 1.0 - (1.0 - (t / 400.0).clamp(0.0, 1.0) as f32).powi(2);
        if unfold > 0.0 {
            cv.cmds.push(Cmd::Sprite { img: img.clone(), cx, cy, w: img.w as f32 / scale * k, h: img.h as f32 / scale * k * unfold, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha, additive: false });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_follow_the_piano_and_decay() {
        // a full-scale tone in bin 16 of 256 (44100 / 512 x 16 Hz)
        let piano = (0..44100).map(|i| (std::f32::consts::TAU * 16.0 * i as f32 / 512.0).sin()).collect();
        let mut w = Welcome { text: (Arc::new(Image { w: 1, h: 1, rgba: vec![255; 4] }), 2.0), piano, levels: [0.0; BARS], offset: 0, next_refresh: 50.0, prev_t: 0.0 };
        w.update(40.0);
        assert!(w.levels.iter().all(|&l| l == 0.0));
        w.update(60.0);
        // half the bin's magnitude (1), less one update's decay
        assert!((w.levels[16] - 0.5).abs() < 0.05 && w.levels[100] < 0.01, "{} {}", w.levels[16], w.levels[100]);
        let before = w.levels[16];
        w.update(80.0);
        assert!((w.levels[16] - (before - 20.0 * 0.0024 * (before + 0.03))).abs() < 1e-5);
        let mut cv = Canvas::new(1024, 768, 0);
        w.draw(&mut cv, 900.0, (1024, 768));
        assert_eq!(cv.cmds.len(), 3);
    }
}
