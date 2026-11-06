//! What stable adds to play while watching (a replay or Auto) and with unrankable mods.
//! - Marquee (replay mode only): "REPLAY MODE - Watching <player> play <Artist - Title [Version]>", text 13 white with its shadow, field 6
//!   (x from the left), TopLeft at y 60, moving from the right edge (x = virtual width) to −text width over text width × 52 ms, linear,
//!   looping; fades in over 4000 ms. Both start when the player is created. Not drawn with Cinema or after H.
//! - `play-unranked` (Autoplay / Target, as stable's ranking rule for std): field 7 (top centre) at (0, 45), Centre, fades in over 2000 ms
//!   from the player's creation, in the HUD layer (its alpha; gone with Cinema).
//!   Both draw from the load on (stable draws the player only once its skip is set up).
use crate::draw::{Canvas, Cmd};
use crate::skinned::Sp;
use osm_assets::{Image, Resources, SkinLookup};
use std::sync::Arc;

pub struct ReplayOverlay { marquee: Option<Marquee>, unranked: Option<Sp>, start: f64, hidden: bool }

/// The marquee's text, rendered for the window height it was made at.
struct Marquee { text: String, font: Option<fontdue::Font>, img: Option<(usize, Arc<Image>)> }

impl ReplayOverlay {
    /// `watching`: replay mode (`player` is the replay's name, "osu!" for Auto); `title`: the map's display title; `unranked`: the
    /// mods can't rank; `now`: the player's creation (wall ms).
    pub fn new(skin: &SkinLookup, res: &[&Resources], watching: Option<&str>, title: &str, unranked: bool, now: f64) -> Self {
        let font = || res.iter().find_map(|r| r.bytes("Aller")).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
        let marquee = watching.map(|p| Marquee { text: format!("REPLAY MODE - Watching {p} play {title}"), font: font(), img: None });
        let unranked = unranked.then(|| skin.find("play-unranked")).flatten().map(|f| Sp { img: Arc::new(f.img), scale: f.scale });
        Self { marquee, unranked, start: now, hidden: false }
    }

    /// H while watching.
    pub fn toggle(&mut self) { if self.marquee.is_some() { self.hidden = !self.hidden } }

    /// Under the cursor (`cv.cursor`), above everything else. `hud`: the HUD layer's alpha; `cinema`: everything here is hidden.
    pub fn draw(&mut self, cv: &mut Canvas, now: f64, hud: f32, cinema: bool) {
        if cinema { return }
        let (w, h) = (cv.w as f32, cv.h as f32);
        let r = h / 480.0;
        let el = now - self.start;
        let mut cmds = vec![];
        if let Some(m) = self.marquee.as_mut().filter(|_| !self.hidden) {
            if m.img.as_ref().is_none_or(|(at, _)| *at != cv.h) {
                // stable's text px for a size at this window height (as the other UI texts)
                let px = 13.0 * h / 768.0 * 4.0 / 3.0;
                m.img = m.font.as_ref().and_then(|f| crate::select::wrapped_text(f, &m.text, px, None)).map(|i| (cv.h, Arc::new(crate::dialog::shadowed(&i))));
            }
            if let Some((_, img)) = &m.img {
                let (iw, ih) = (img.w as f32, img.h as f32);
                let (vw, tw) = (w / r, iw / r);
                let dur = (tw * 52.0).trunc() as f64;
                let k = if dur > 0.0 { (el.max(0.0) % dur / dur) as f32 } else { 0.0 };
                let x = vw + (-tw - vw) * k;
                cmds.push(Cmd::Sprite { img: img.clone(), cx: (x * r).round() + iw / 2.0, cy: (60.0 * r).round() + ih / 2.0, w: iw, h: ih, ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: (el / 4000.0).clamp(0.0, 1.0) as f32, additive: false });
            }
        }
        if let Some(s) = &self.unranked {
            let k = r * 0.625 / s.scale as f32;
            let (sw, sh) = (s.img.w as f32 * k, s.img.h as f32 * k);
            cmds.push(Cmd::Sprite { img: s.img.clone(), cx: w / 2.0, cy: 45.0 * r, w: sw, h: sh, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3],
                alpha: (el / 2000.0).clamp(0.0, 1.0) as f32 * hud, additive: false });
        }
        let at = cv.cursor.unwrap_or(cv.cmds.len()).min(cv.cmds.len());
        if let Some(c) = cv.cursor.as_mut() { *c += cmds.len() }
        cv.cmds.splice(at..at, cmds);
    }
}

/// stable's display title: "Artist - Title [Version]" ("Title [Version]" without an artist; the map's file name without either).
pub fn display_title(artist: &str, title: &str, version: &str, file: &str) -> String {
    let v = if version.is_empty() { String::new() } else { format!(" [{version}]") };
    if !artist.is_empty() { format!("{artist} - {title}{v}") } else if !title.is_empty() { format!("{title}{v}") } else { file.to_string() }
}

#[test]
fn titles_like_stable() {
    assert_eq!(display_title("nekodex", "new beginnings", "Easy", "x.osu"), "nekodex - new beginnings [Easy]");
    assert_eq!(display_title("", "t", "", "x.osu"), "t");
    assert_eq!(display_title("", "", "Hard", "x.osu"), "x.osu");
}
