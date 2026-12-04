//! The video export's intro card (osmium's own): while a replay's beatmap sits in a long skippable intro, the HUD steps aside and the
//! title screen's osu! cookie shows in the middle, animated as the title screen animates it to the map's music (`Menu::draw_logo`),
//! "rendered with osmium!" above it and osmium's address below it.
use crate::draw::{Canvas, Cmd};
use crate::menu::{Audio, Menu, MenuSprites, Track};
use osm_assets::{Image, Resources, SkinLookup};
use std::sync::Arc;

pub struct IntroCard { menu: Menu, track: Track, above: Option<Arc<Image>>, below: Option<Arc<Image>>, logo_h: f32 }

impl IntroCard {
    /// `track`: the map's music (its beat, levels and spectrum drive the cookie); the texts `above` (Aller Bold, a 44 pt stable text's size)
    /// and `below` (Aller, 32 pt) the cookie, rendered for a `h` px tall frame with their shadows. None: the title screen's sprites aren't
    /// there.
    #[allow(clippy::too_many_arguments)]
    pub fn new(skin: &SkinLookup, res: &[&Resources], track: Track, above: &str, below: &str, h: usize, now: f64) -> Option<Self> {
        let sprites = MenuSprites::load(skin, res, 4)?;
        let logo_h = skin.find_in("menu-osu", osm_assets::Source::Builtin).map_or(0.0, |f| f.img.h as f32 / f.scale as f32 * 0.625 * 1.05);
        let font = |n: &str| res.iter().find_map(|r| r.bytes(n)).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
        let text = |face: &str, s: &str, pt: f32| font(face).and_then(|f| crate::select::gdi_text(&f, s, pt * h as f32 / 768.0 * 4.0 / 3.0, true)).map(Arc::new);
        Some(Self { menu: Menu::new(sprites, now), track, above: text("Aller_Bd", above, 44.0), below: text("Aller", below, 32.0), logo_h })
    }

    /// One step of the title screen's logo at `now` (ms, the card's clock) with the music at `song_ms`.
    pub fn update(&mut self, now: f64, song_ms: f64, size: (usize, usize)) {
        // no mouse (no hover, no parallax: the card's logo stays centred)
        let audio = Audio { track: Some(&self.track), song_ms, playing: true, level: 1.0 };
        self.menu.update(now, (f32::NAN, f32::NAN), 0, &[], size, &audio, true);
    }

    /// The cookie (the title screen's, centred) and the texts above and below it, all at `alpha`.
    pub fn draw(&self, cv: &mut Canvas, now: f64, alpha: f32, sprites: &crate::skinned::Sprites) {
        if alpha <= 0.0 { return }
        let mut logo = self.menu.draw_logo(now, (cv.w, cv.h), sprites);
        crate::draw::fade_from(&mut logo, 0, alpha);
        cv.cmds.extend(logo.cmds);
        let r = cv.h as f32 / 480.0;
        // 14 units clear of the cookie's edge, each side
        let (edge, gap) = (self.logo_h / 2.0 * r, 14.0 * r);
        for (t, above) in [(&self.above, true), (&self.below, false)] {
            let Some(t) = t else { continue };
            let (w, h) = (t.w as f32, t.h as f32);
            let cy = cv.h as f32 / 2.0 + if above { -(edge + gap + h / 2.0) } else { edge + gap + h / 2.0 };
            cv.cmds.push(Cmd::Sprite { img: t.clone(), cx: (cv.w as f32 / 2.0).round(), cy: (cy - h / 2.0).round() + h / 2.0, w, h, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha, additive: false });
        }
    }
}
