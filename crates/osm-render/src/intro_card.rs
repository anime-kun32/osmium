//! The video export's intro card (osmium's own): while a replay's beatmap sits in a long skippable intro, the HUD steps aside and the
//! title screen's osu! cookie shows in the middle, animated as the title screen animates it to the map's music (`Menu::draw_logo`),
//! "rendered with osmium!" above it and osmium's address below it.
use crate::draw::{Canvas, Cmd};
use crate::menu::{Audio, Menu, MenuSprites, Track};
use osm_assets::{Image, Resources, SkinLookup};
use std::sync::Arc;

pub struct IntroCard { menu: Menu, track: Track, above: Option<Arc<Image>>, below: Option<Arc<Image>>, logo_h: f32, /// when it was made (its entrance)
    start: f64 }

/// The entrance: the cookie rolls in from 320 units left over 1000 ms, the texts slide 40 units in over 700 ms from 300 ms on, all fading
/// in as they move (OutCubic)
const ROLL: (f64, f64, f32) = (0.0, 1000.0, 320.0);
const SLIDE: (f64, f64, f32) = (300.0, 700.0, 40.0);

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
        Some(Self { menu: Menu::new(sprites, now), track, above: text("Aller_Bd", above, 44.0), below: text("Aller", below, 32.0), logo_h, start: now })
    }

    /// One step of the title screen's logo at `now` (ms, the card's clock) with the music at `song_ms`.
    pub fn update(&mut self, now: f64, song_ms: f64, size: (usize, usize)) {
        // no mouse (no hover, no parallax: the card's logo stays centred)
        let audio = Audio { track: Some(&self.track), song_ms, playing: true, level: 1.0 };
        self.menu.update(now, (f32::NAN, f32::NAN), 0, &[], size, &audio, true);
    }

    /// The cookie (the title screen's, centred, rolling in from the left) and the texts (each centred in the space between the cookie and
    /// the frame's edge, sliding in from that edge), all at `alpha` times their entrance fades.
    pub fn draw(&self, cv: &mut Canvas, now: f64, alpha: f32, sprites: &crate::skinned::Sprites) {
        if alpha <= 0.0 { return }
        let r = cv.h as f32 / 480.0;
        let (cx, cy) = (cv.w as f32 / 2.0, cv.h as f32 / 2.0);
        let ease = |(from, ms, _): (f64, f64, f32)| { let x = ((now - self.start - from) / ms).clamp(0.0, 1.0) as f32; 1.0 - (1.0 - x).powi(3) };
        // rolling: moved dx, turned dx / radius (clockwise going right), the spectrum bars and shockwaves with it
        let (k, radius) = (ease(ROLL), (self.logo_h / 2.0).max(1.0));
        let dx = -ROLL.2 * (1.0 - k);
        let mut logo = self.menu.draw_logo(now, (cv.w, cv.h), sprites);
        roll(&mut logo.cmds, (cx, cy), dx / radius, dx * r);
        crate::draw::fade_from(&mut logo, 0, alpha * k);
        cv.cmds.extend(logo.cmds);
        let (k, edge) = (ease(SLIDE), self.logo_h / 2.0 * r);
        for (t, above) in [(&self.above, true), (&self.below, false)] {
            let Some(t) = t else { continue };
            let (w, h) = (t.w as f32, t.h as f32);
            // the middle of the gap between the frame's edge and the cookie, started further out
            let y = if above { (cy - edge) / 2.0 - SLIDE.2 * r * (1.0 - k) } else { (cy + edge + cv.h as f32) / 2.0 + SLIDE.2 * r * (1.0 - k) };
            cv.cmds.push(Cmd::Sprite { img: t.clone(), cx: cx.round(), cy: (y - h / 2.0).round() + h / 2.0, w, h, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: alpha * k, additive: false });
        }
    }
}

/// Turn the commands `ang` rad (clockwise on screen) about `centre`, then move them `dx` px across.
fn roll(cmds: &mut [Cmd], (cx, cy): (f32, f32), ang: f32, dx: f32) {
    let (sn, cs) = ang.sin_cos();
    let p = |x: &mut f32, y: &mut f32| { let (rx, ry) = (*x - cx, *y - cy); (*x, *y) = (cx + rx * cs - ry * sn + dx, cy + rx * sn + ry * cs) };
    for c in cmds {
        match c {
            Cmd::Sprite { cx: x, cy: y, ang: a, .. } => { p(x, y); *a += ang }
            Cmd::Tris { pts, .. } => for q in pts { p(&mut q.0, &mut q.1) },
            _ => {}
        }
    }
}

#[test]
fn rolling_turns_about_the_centre_and_moves() {
    let img = Arc::new(Image { w: 1, h: 1, rgba: vec![0; 4] });
    let mut c = [Cmd::Sprite { img, cx: 110.0, cy: 100.0, w: 1.0, h: 1.0, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: 1.0, additive: false }];
    roll(&mut c, (100.0, 100.0), std::f32::consts::FRAC_PI_2, -5.0);
    let Cmd::Sprite { cx, cy, ang, .. } = &c[0] else { panic!() };
    // a quarter turn clockwise (screen y down): right of the centre goes below it
    assert!((cx - 95.0).abs() < 1e-4 && (cy - 110.0).abs() < 1e-4 && (ang - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
}
