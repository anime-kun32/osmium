//! osmium's own: osu!(lazer)'s "Welcome" intro sequence ("Intro sequence" option), its take on the classic intro: on black, the
//! welcome text fading in and growing until the menu appears and the looping theme starts, a piano sample playing meanwhile. The
//! menu's own visualiser shows over it as in the Circles intro, following the piano (lazer's dark blue bars around a black disc aren't
//! drawn). Its files are ppy's osu-resources (CC BY-NC 4.0), fetched into `Data/lazer` by the game.
//!
//! Layout is in lazer's units, as `intro_triangles`.
use crate::draw::{Canvas, Cmd};
use osm_assets::Image;
use std::{path::Path, sync::Arc};

/// The files the intro needs (from `intro_triangles::SOURCE`; `Tracks/welcome.osz` is unpacked into `welcome/`).
pub const FILES: &[&str] = &[
    "Tracks/welcome.osz",
    "Textures/Intro/Welcome/welcome_text.png",
    "Samples/Intro/Welcome/welcome.mp3",
    "Samples/Intro/Welcome/welcome_piano.mp3",
    "Samples/Intro/Welcome/seeya.mp3",
];

/// The sequence ends: the menu appears (fading in over `FADE_MS`) and the theme starts.
pub const LIFT_MS: f64 = 2142.0;
pub const FADE_MS: f64 = 200.0;

pub struct Welcome {
    /// the welcome text and its scale (2: a hi-res image); the game swaps in the skin's own for supporters
    pub text: (Arc<Image>, f32),
    /// the piano sample, for the menu's visualiser to follow while the sequence runs
    pub piano: Arc<osm_audio::Music>,
}

impl Welcome {
    /// The intro from the files in `dir` (`Data/lazer`); `None` if any is missing or broken.
    pub fn load(dir: &Path) -> Option<Self> {
        let text = osm_assets::decode_png(
            &std::fs::read(dir.join("Textures/Intro/Welcome/welcome_text.png")).ok()?,
        )?;
        let s = osm_audio::decode_compressed(
            &std::fs::read(dir.join("Samples/Intro/Welcome/welcome_piano.mp3")).ok()?,
        )?;
        let piano = Arc::new(osm_audio::Music::from_pcm(
            s.l.iter().zip(&s.r).flat_map(|(l, r)| [*l, *r]).collect(),
        ));
        Some(Self {
            text: (Arc::new(text), 2.0),
            piano,
        })
    }

    /// Draw the sequence at `t` ms from its start (before `LIFT_MS`), over the black cover, on a `w` x `h` px screen: the text fades
    /// in over 1800 ms, grows from 0.9 to 1 over the whole sequence and unfolds vertically over 400 ms (ease out).
    pub fn draw(&self, cv: &mut Canvas, t: f64, (w, h): (usize, usize)) {
        let u = (w as f32 / 1024.0).min(h as f32 / 768.0);
        let alpha = (t / 1800.0).clamp(0.0, 1.0) as f32;
        let k = (0.9 + 0.1 * (t / LIFT_MS).clamp(0.0, 1.0) as f32) * u;
        let (img, scale) = &self.text;
        let unfold = 1.0 - (1.0 - (t / 400.0).clamp(0.0, 1.0) as f32).powi(2);
        if unfold > 0.0 && alpha > 0.0 {
            cv.cmds.push(Cmd::Sprite {
                img: img.clone(),
                cx: w as f32 / 2.0,
                cy: h as f32 / 2.0,
                w: img.w as f32 / scale * k,
                h: img.h as f32 / scale * k * unfold,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha,
                additive: false,
            });
        }
    }
}
