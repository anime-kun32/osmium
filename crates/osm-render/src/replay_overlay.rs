//! What stable adds to play while watching (a replay or Auto) and with unrankable mods.
//! - Marquee (replay mode only): "REPLAY MODE - Watching <player> play <Artist - Title [Version]>", text 13 white with its shadow, field 6
//!   (x from the left), TopLeft at y 60, moving from the right edge (x = virtual width) to −text width over text width × 52 ms, linear,
//!   looping; fades in over 4000 ms. Both start when the player is created. Not drawn with Cinema or after H.
//! - `play-unranked` (Autoplay / Target, as stable's ranking rule for std): field 7 (top centre) at (0, 45), Centre, fades in over 2000 ms
//!   from the player's creation, in the HUD layer (its alpha; gone with Cinema).
//!   Both draw from the load on (stable draws the player only once its skip is set up).
//! - Buttons (replay mode only), built-in textures, field 8 (from the right), Centre at x 40, y 85 + 20 per button: `overlay-collections`,
//!   `overlay-discussion` (logged in on a map with an online id), `overlay-1x` (speed), `overlay-endreplay`; FadeInFromZero 500 from the
//!   player's creation; hover tints White → (255,247,197) over 100 ms from the current colour (back the same way); a left or right press
//!   over one clicks it. Played with mods (the load completes), all move down 55 over 500 ms (quad out). Not drawn / clickable with
//!   Cinema or after H.
use crate::draw::{Canvas, Cmd};
use crate::skinned::Sp;
use osm_assets::{Image, Resources, SkinLookup};
use std::sync::Arc;

/// A replay-mode button.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Button { Collections, Discussion, Speed, End }

/// Replay speed (stable's FF cycle): normal → fast (× 1.5) → half (÷ 1.5) → normal.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Speed { #[default] Normal, Fast, Half }

impl Speed {
    pub fn next(self) -> Self { match self { Self::Normal => Self::Fast, Self::Fast => Self::Half, Self::Half => Self::Normal } }
    /// The playback rate's factor on top of the mods' own.
    pub fn factor(self) -> f64 { match self { Self::Normal => 1.0, Self::Fast => 1.5, Self::Half => 1.0 / 1.5 } }
    fn texture(self) -> &'static str { match self { Self::Normal => "overlay-1x", Self::Fast => "overlay-2x", Self::Half => "overlay-half" } }
}

struct OverlayButton { kind: Button, img: Option<Sp>, hovered: bool, /// hover tint: from, to, since
    tint: ([f32; 3], [f32; 3], f64) }

pub struct ReplayOverlay { marquee: Option<Marquee>, unranked: Option<Sp>, start: f64, hidden: bool,
    buttons: Vec<OverlayButton>, textures: std::collections::HashMap<&'static str, Sp>, speed: Speed, discussion_open: bool,
    /// when the buttons started moving down
    pushed: Option<f64> }

const WHITE: [f32; 3] = [1.0; 3];
const HOVER: [f32; 3] = [1.0, 247.0 / 255.0, 197.0 / 255.0];

fn tint_at((from, to, at): ([f32; 3], [f32; 3], f64), now: f64) -> [f32; 3] {
    let k = ((now - at) / 100.0).clamp(0.0, 1.0) as f32;
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * k)
}

/// The marquee's text, rendered for the window height it was made at.
struct Marquee { text: String, font: Option<fontdue::Font>, img: Option<(usize, Arc<Image>)> }

impl ReplayOverlay {
    /// `watching`: replay mode (`player` is the replay's name, "osu!" for Auto); `title`: the map's display title; `unranked`: the
    /// mods can't rank; `now`: the player's creation (wall ms).
    /// `discussion`: the discussion button shows (logged in, the map has an online id).
    pub fn new(skin: &SkinLookup, res: &[&Resources], watching: Option<&str>, title: &str, unranked: bool, discussion: bool, now: f64) -> Self {
        let font = || res.iter().find_map(|r| r.bytes("Aller")).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
        let marquee = watching.map(|p| Marquee { text: format!("REPLAY MODE - Watching {p} play {title}"), font: font(), img: None });
        let sp = |f: osm_assets::Found| Sp { img: Arc::new(f.img), scale: f.scale };
        let unranked = unranked.then(|| skin.find("play-unranked")).flatten().map(sp);
        let mut textures = std::collections::HashMap::new();
        let mut buttons = vec![];
        if watching.is_some() {
            for name in ["overlay-collections", "overlay-discussion", "overlay-discussion2", "overlay-1x", "overlay-2x", "overlay-half", "overlay-endreplay"] {
                if let Some(f) = skin.find_flags(name, 1) { textures.insert(name, sp(f)); }
            }
            let kinds = [Button::Collections, Button::Discussion, Button::Speed, Button::End];
            buttons = kinds.into_iter().filter(|&k| k != Button::Discussion || discussion)
                .map(|kind| OverlayButton { kind, img: None, hovered: false, tint: (WHITE, WHITE, f64::MIN) }).collect();
        }
        let mut o = Self { marquee, unranked, start: now, hidden: false, buttons, textures, speed: Speed::Normal, discussion_open: false, pushed: None };
        o.retexture();
        o
    }

    fn retexture(&mut self) {
        for b in &mut self.buttons {
            let name = match b.kind {
                Button::Collections => "overlay-collections",
                Button::Discussion => if self.discussion_open { "overlay-discussion2" } else { "overlay-discussion" },
                Button::Speed => self.speed.texture(),
                Button::End => "overlay-endreplay",
            };
            b.img = self.textures.get(name).cloned();
        }
    }

    /// H while watching.
    pub fn toggle(&mut self) { if self.marquee.is_some() { self.hidden = !self.hidden } }

    /// The load completed on a play with mods: the buttons make room for the mod icons.
    pub fn push_down(&mut self, now: f64) { if self.pushed.is_none() { self.pushed = Some(now) } }

    /// The speed button's next step (its click or F); returns the new speed.
    pub fn next_speed(&mut self) -> Speed { self.speed = self.speed.next(); self.retexture(); self.speed }

    /// The discussion button: its comment box opens / closes (only the button's texture follows).
    // shortcut: the comment box (osu-comment.php: text box, target checkboxes, scrolling comments) isn't ported, port it with online comments
    pub fn toggle_discussion(&mut self) { self.discussion_open = !self.discussion_open; self.retexture() }

    /// Window px of each button's centre and its size.
    fn rects(&self, (w, h): (f32, f32), now: f64) -> Vec<(f32, f32, f32, f32)> {
        let r = h / 480.0;
        let push = self.pushed.map_or(0.0, |at| { let k = ((now - at) / 500.0).clamp(0.0, 1.0) as f32; 55.0 * (1.0 - (1.0 - k) * (1.0 - k)) });
        self.buttons.iter().enumerate().map(|(i, b)| {
            let (iw, ih) = b.img.as_ref().map_or((0.0, 0.0), |s| { let k = r * 0.625 / s.scale as f32; (s.img.w as f32 * k, s.img.h as f32 * k) });
            (w - 40.0 * r, (85.0 + 20.0 * i as f32 + push) * r, iw, ih)
        }).collect()
    }

    /// One frame of the buttons' input: `mouse` in window px (None: not over the game or taken by something above), `press` a left or
    /// right press this frame; returns the clicked button. `cinema`: they're gone.
    pub fn update(&mut self, now: f64, mouse: Option<(f32, f32)>, press: bool, size: (usize, usize), cinema: bool) -> Option<Button> {
        let mouse = mouse.filter(|_| !self.hidden && !cinema);
        let rects = self.rects((size.0 as f32, size.1 as f32), now);
        let mut clicked = None;
        for (b, &(cx, cy, bw, bh)) in self.buttons.iter_mut().zip(&rects) {
            let hov = b.img.is_some() && mouse.is_some_and(|(x, y)| (x - cx).abs() <= bw / 2.0 && (y - cy).abs() <= bh / 2.0);
            if hov != b.hovered {
                b.hovered = hov;
                b.tint = (tint_at(b.tint, now), if hov { HOVER } else { WHITE }, now);
            }
            if hov && press { clicked = Some(b.kind) }
        }
        clicked
    }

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
        if !self.hidden {
            let a = (el / 500.0).clamp(0.0, 1.0) as f32;
            for (b, (cx, cy, bw, bh)) in self.buttons.iter().zip(self.rects((w, h), now)) {
                let Some(s) = &b.img else { continue };
                cmds.push(Cmd::Sprite { img: s.img.clone(), cx, cy, w: bw, h: bh, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: tint_at(b.tint, now), alpha: a, additive: false });
            }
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
fn speed_cycles_like_stable() {
    let s = Speed::Normal.next();
    assert_eq!((s, s.next(), s.next().next()), (Speed::Fast, Speed::Half, Speed::Normal));
    // DT: 150 → 225 → 100 → 150, as stable's rate × 1.5, ÷ 1.5 ÷ 1.5, × 1.5
    assert!((1.5 * Speed::Half.factor() - 1.0).abs() < 1e-12);
}

#[test]
fn titles_like_stable() {
    assert_eq!(display_title("nekodex", "new beginnings", "Easy", "x.osu"), "nekodex - new beginnings [Easy]");
    assert_eq!(display_title("", "t", "", "x.osu"), "t");
    assert_eq!(display_title("", "", "Hard", "x.osu"), "x.osu");
}
