//! osmium's own: osu!(lazer)'s "Triangles" intro sequence ("Intro sequence" option), drawn over the menu's black cover in place of
//! stable's welcome text: "welcome to osu!" spelled out, glitching triangles, the ruleset icons zooming in, then lazer's logo drawing
//! itself and a white flash as the menu appears. Its files are ppy's osu-resources (CC BY-NC 4.0), fetched into `Data/lazer` by the
//! game; without them the Circles intro plays.
//!
//! "Triangles Reloaded" (osmium's own) is the same sequence, but the text is as big as the screen, tilted, in outlined Aller
//! Bold, and each word slides in on its own line; then, instead of the ruleset icons, close-ups of the logo drawing itself, and
//! instead of the flash, the menu splashes out from where the logo lands.
//!
//! Add-ons can replace its assets (`assets/triangles-*`, see addons/README.md) and its text (the string `Intro_Triangles`).
//!
//! Layout is in lazer's units: the screen scaled to fit 1024 x 768 (`min(w / 1024, h / 768)` px per unit), everything centred.
use crate::draw::{Canvas, Cmd};
use osm_assets::{Image, Resources};
use std::{cell::RefCell, collections::HashMap, path::Path, sync::Arc};

/// Where the files come from: osu-resources at a fixed commit (the last one with the logo lazer had until early 2024; the ruleset
/// icons were glyphs of its icon font then), by path under its `osu.Game.Resources/`.
pub const SOURCE: &str = "https://raw.githubusercontent.com/ppy/osu-resources/900a23eb70dbbe4516834f29ca51b4947b27eaa6/osu.Game.Resources/";
/// The text's font, Exo 2.0 Light (lazer's default typeface when the Triangles intro was made, until it moved to Torus in March
/// 2020): from the last commit that had it.
const FONT_SOURCE: &str = "https://raw.githubusercontent.com/ppy/osu-resources/b8fdc589377be1a3e6410196a4c60ba79c5be300/osu.Game.Resources/";
/// Where `file` (one of `FILES`) is fetched from.
pub fn url(file: &str) -> String { format!("{}{file}", if file.starts_with("Fonts/Exo2.0") { FONT_SOURCE } else { SOURCE }) }
/// The files the intro needs, kept under the same names in `Data/lazer` (`Tracks/triangles.osz` is unpacked into `triangles/`).
pub const FILES: &[&str] = &["Tracks/triangles.osz", "Textures/Intro/Triangles/logo-highlight.png", "Textures/Intro/Triangles/logo-background.png",
    "Fonts/osuFont.bin", "Fonts/osuFont_0.png",
    "Fonts/Exo2.0-Light.bin", "Fonts/Exo2.0-Light_0.png", "Samples/Intro/welcome.mp3", "Samples/Intro/seeya.mp3"];

/// The lazer logo's fade-out: the menu appears and the flash starts (`logo_2`).
pub const LIFT_MS: f64 = 3000.0;
/// The same for Triangles Reloaded: its logo lands on the track's first beat, which comes 3030 ms in.
/// shortcut: 30 ms more for the sound to start and come out, a guess (it differs by machine); follow the song's own clock when that isn't close enough.
const LAND_MS: f64 = 3060.0;
/// The game-wide flash: white, additive, fading out (ease out) over this long.
pub const FLASH_MS: f64 = 1000.0;

const TEXT_SIZE: f32 = 42.0;
/// Triangles Reloaded: how long a word slides.
const SLIDE_MS: f64 = 400.0;
/// Its text's size, times what just fits the screen.
const TEXT_ZOOM: f32 = 1.0;
/// The black bars over its text at the top and the bottom, in screen heights each.
const TEXT_BARS: f32 = 0.12;
/// How much bigger its glitching triangles are, and the box they come up in.
const TRIANGLES_ZOOM: f32 = 2.5;
/// How fast a word keeps moving the same way, in screen widths a second; less where that would put more than part of its end letter
/// off the screen or under the bars.
const DRIFT: f32 = 0.05;
/// Its close-ups of the logo, in the ruleset icons' first steps: from when (ms), and the point in the screen's centre (logo widths from its own).
const CLOSE_UPS: [(f64, (f32, f32)); 2] = [(1450.0, (-0.36, -0.21)), (1650.0, (0.36, 0.27))];
/// The logo's width in them, in the screen's longer side.
const CLOSE_UP_SIZE: f32 = 1.35;
/// How fast it moves in them, in screen widths a second: to the left in the first, to the right in the second, in place halfway (100 ms).
const CLOSE_UP_DRIFT: f32 = 0.2;
/// Then, in their last step (from when, ms), the logo's middle: coming down slowly from the first size to the second, in units.
const HUGE: (f64, [f32; 2]) = (1850.0, [1500.0, 1440.0]);
/// How much further its lines are at the cut from that to the whole logo.
const CUT_AHEAD: f32 = 0.06;
/// The whole logo in it, in units: still a bit taller than the screen, it comes down slowly from the first size to the second, then drops over the last
/// `DROP_MS` to less than the third (the menu's cookie, which `bounce`s back up to it).
const LOGO_SIZES: [f32; 3] = [950.0, 825.0, 525.0];
/// The logo's outline is drawn this much bigger than those, to lie on the edge of the menu's cookie (whose ring is a bit wider in its picture).
const OUTLINE_FIT: f32 = 1.012;
pub const DROP_MS: f64 = 120.0;
/// How much smaller than the cookie it gets.
const SQUASH: f32 = 0.15;
/// How long it takes to get back to its size.
const BOUNCE_MS: f64 = 400.0;
/// How far it leans to the right, in degrees, turning slowly from the first to the second: in `HUGE`, then the whole logo until it drops,
/// upright as it lands.
const LOGO_TILTS: [[f32; 2]; 2] = [[22.5, 20.0], [10.0, 4.0]];
/// Its text's tilt, in degrees clockwise.
const TILT: f32 = -30.0;
const TRIANGLE_EVERY: f64 = 22.0;
const LOGO_START: f64 = 2080.0;
const LOGO_SCALE_MS: f64 = 920.0;

/// The text's string, for add-ons to replace: its steps apart by `|`.
pub const TEXT_KEY: &str = "Intro_Triangles";
pub const TEXT: &str = "wel|come| to| osu!";

struct Glyph { src: [f32; 4], off: (f32, f32), adv: f32 }

/// One glitching triangle: when it appeared (ms), outline only, its size (units) and place (0..1 of the box).
struct Tri { t0: f64, outline: bool, size: f32, x: f32, y: f32 }

pub struct Triangles {
    font: Arc<Image>, glyphs: HashMap<char, Glyph>, kerning: HashMap<(char, char), f32>,
    icons: Vec<Arc<Image>>,
    /// the text at each step (200, 400, 700 and 900 ms)
    text: [String; 4],
    /// the logo's layers (progress in red, alpha in green), highlight then background
    logo: [Arc<Image>; 2],
    /// the glitching triangles showing, when the last one was due, and the random state
    tris: Vec<Tri>, last_gen: Option<f64>, rng: u64,
    /// no themed track (MenuMusic off): the menu plays its welcome voice instead
    pub voice: bool,
    /// "Triangles Reloaded": its text instead
    pub reloaded: Option<Reloaded>,
}

/// Triangles Reloaded's text: its font, and its words drawn for a screen size (with the lines' distance, px).
pub struct Reloaded { font: fontdue::Font, drawn: RefCell<Option<((usize, usize), f32, Vec<Arc<Image>>)>> }

impl Reloaded {
    /// In the add-ons' `triangles-font`, else Aller Bold.
    pub fn new(res: &[&Resources]) -> Option<Self> {
        let font = |b: &[u8]| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok();
        let font = osm_assets::overridden("triangles-font").and_then(font).or_else(|| font(res.iter().find_map(|r| r.bytes("Aller_Bd"))?))?;
        Some(Self { font, drawn: RefCell::new(None) })
    }

    fn draw(&self, cv: &mut Canvas, steps: &[String; 4], t: f64, (w, h): (usize, usize)) {
        let mut drawn = self.drawn.borrow_mut();
        if drawn.as_ref().is_none_or(|d| d.0 != (w, h)) {
            let (line, imgs) = outlined(&self.font, &steps[3].split_whitespace().collect::<Vec<_>>(), (w as f32, h as f32));
            *drawn = Some(((w, h), line, imgs));
        }
        let Some((_, line, imgs)) = &*drawn else { return };
        let (sn, cs) = TILT.to_radians().sin_cos();
        // (words slide along their line, from the screen's own left and right)
        let slide = w as f32 / cs;
        for (word, img) in words(steps, t).zip(imgs) {
            let down = word.line * line;
            let (lo, hi) = room((img.w as f32, img.h as f32), down, (w as f32, h as f32));
            // (half its end letter may go off the screen or under a bar, never the whole letter)
            let spare = img.w as f32 / word.letters / 2.0;
            let (lo, hi) = (lo - spare, hi + spare);
            // (one that doesn't fit stays in the middle of what room it has)
            let travel = (DRIFT * word.secs * slide).min(hi - lo).max(0.0);
            let place = if hi - lo > travel { 0.0f32.clamp(lo + travel / 2.0, hi - travel / 2.0) } else { (lo + hi) / 2.0 };
            let along = place + word.side * (travel * (word.gone - 0.5) - word.left * (1.0 + TEXT_ZOOM) / 2.0 * slide);
            let (cx, cy) = (w as f32 / 2.0 + along * cs - down * sn, h as f32 / 2.0 + along * sn + down * cs);
            cv.cmds.push(Cmd::Sprite { img: img.clone(), cx, cy, w: img.w as f32, h: img.h as f32, ang: TILT.to_radians(), uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: 1.0, additive: false });
        }
    }
}

/// How far along its line (px from the screen's middle, both ways) the centre of a word `iw` x `ih` px, its line `down` px below the middle
/// one, can be with the word whole between the bars of a `w` x `h` px screen.
fn room((iw, ih): (f32, f32), down: f32, (w, h): (f32, f32)) -> (f32, f32) {
    let (sn, cs) = TILT.to_radians().sin_cos();
    let x = w / 2.0 - (iw * cs + ih * sn.abs()) / 2.0;
    let y = h * (0.5 - TEXT_BARS) - (iw * sn.abs() + ih * cs) / 2.0;
    // (TILT < 0: further along is higher up)
    (((-x + down * sn) / cs).max((y - down * cs) / sn), ((x + down * sn) / cs).min((-y - down * cs) / sn))
}

/// The words' outlines, white, at `TEXT_ZOOM` times the size where the tilted lines just fit a `w` x `h` px screen, and the lines' distance (px).
fn outlined(font: &fontdue::Font, words: &[&str], (w, h): (f32, f32)) -> (f32, Vec<Arc<Image>>) {
    let words: Vec<Vec<char>> = words.iter().map(|s| s.chars().filter(|&c| font.has_glyph(c)).collect()).collect();
    // everything in ems: the words' widths, how far any letter goes above and below the baseline
    let bounds = |c: &char| font.metrics(*c, 1.0).bounds;
    let width = |s: &Vec<char>| s.iter().map(|&c| font.metrics(c, 1.0).advance_width).sum::<f32>();
    let (up, low) = words.iter().flatten().map(bounds).fold((0.0f32, 0.0f32), |(u, l), b| (u.max(b.ymin + b.height), l.min(b.ymin)));
    let (tall, line) = (up - low, (up - low) * 1.1);
    let (sn, cs) = TILT.to_radians().sin_cos();
    let (mut ex, mut ey) = (f32::EPSILON, f32::EPSILON);
    for (i, s) in words.iter().enumerate() {
        let (x, y) = (width(s) / 2.0, (i as f32 - (words.len() as f32 - 1.0) / 2.0).abs() * line + tall / 2.0);
        (ex, ey) = (ex.max(x * cs.abs() + y * sn.abs()), ey.max(x * sn.abs() + y * cs.abs()));
    }
    let px = (w / 2.0 / ex).min(h / 2.0 / ey) * TEXT_ZOOM;
    let stroke = (px * 0.02).max(1.5);
    let rim: Vec<(i32, i32)> = (0..32).map(|i| { let (s, c) = (i as f32 * std::f32::consts::TAU / 32.0).sin_cos(); ((c * stroke).round() as i32, (s * stroke).round() as i32) }).collect();
    let imgs = words.iter().map(|s| {
        // the word filled, then only what is within a stroke of its edge (2 px of margin for rounding and filtering)
        let (iw, ih) = ((width(s) * px).ceil() as i32 + 4, (tall * px).ceil() as i32 + 4);
        let (mut fill, mut pen) = (vec![0u8; (iw * ih) as usize], 2.0f32);
        let at = |x: i32, y: i32| if x >= 0 && y >= 0 && x < iw && y < ih { Some((y * iw + x) as usize) } else { None };
        for &c in s {
            let (m, cover) = font.rasterize(c, px);
            let (x0, y0) = (pen.round() as i32 + m.xmin, (up * px).round() as i32 + 2 - m.ymin - m.height as i32);
            for (i, a) in cover.into_iter().enumerate() { if let Some(p) = at(x0 + (i % m.width) as i32, y0 + (i / m.width) as i32) { fill[p] = fill[p].max(a) } }
            pen += m.advance_width;
        }
        let rgba = (0..iw * ih).flat_map(|i| {
            let a = fill[i as usize];
            let inside = if a == 0 { 0 } else { rim.iter().map(|&(dx, dy)| at(i % iw + dx, i / iw + dy).map_or(0, |p| fill[p])).min().unwrap_or(0) };
            [255, 255, 255, a.saturating_sub(inside)]
        }).collect();
        Arc::new(Image { w: iw as u32, h: ih as u32, rgba })
    }).collect();
    (line * px, imgs)
}

impl Triangles {
    /// The intro from the files in `dir` (`Data/lazer`); `None` if any is missing or broken. `text`: the string `TEXT_KEY`.
    pub fn load(dir: &Path, seed: u64, voice: bool, text: &str) -> Option<Self> {
        let png = |p: &str| osm_assets::decode_png(&std::fs::read(dir.join(p)).ok()?);
        // an add-on's replacement (one that doesn't decode leaves lazer's)
        let replaced = |name: &str| osm_assets::decode_any(osm_assets::overridden(name)?);
        let text = steps(text);
        let (font, (glyphs, kerning)) = match osm_assets::overridden("triangles-font").and_then(|b| ttf_glyphs(b, &text[3])) {
            Some(f) => f,
            None => (png("Fonts/Exo2.0-Light_0.png")?, bmfont(&std::fs::read(dir.join("Fonts/Exo2.0-Light.bin")).ok()?)?),
        };
        // the ruleset icons, in ruleset order (osu!, taiko, catch, mania): the icon font's glyphs, cut out of its atlas
        let (atlas, icon_glyphs) = (png("Fonts/osuFont_0.png")?, bmfont(&std::fs::read(dir.join("Fonts/osuFont.bin")).ok()?)?.0);
        let icons = [('\u{e000}', "osu"), ('\u{e003}', "taiko"), ('\u{e002}', "fruits"), ('\u{e001}', "mania")].iter().map(|(c, name)| {
            if let Some(i) = replaced(&format!("triangles-icon-{name}")) { return Some(Arc::new(i)) }
            let [x, y, w, h] = icon_glyphs.get(c)?.src.map(|v| v as usize);
            if w == 0 || h == 0 || x + w > atlas.w as usize || y + h > atlas.h as usize { return None }
            let rgba = (y..y + h).flat_map(|row| atlas.rgba[(row * atlas.w as usize + x) * 4..][..w * 4].iter().copied()).collect();
            Some(Arc::new(Image { w: w as u32, h: h as u32, rgba }))
        }).collect::<Option<Vec<_>>>()?;
        // the logo's layers: grey = when a texel appears, alpha = its alpha; kept as red / green for `Cmd::Reveal`
        let layer = |name: &str| { let mut i = replaced(&format!("triangles-{name}")).or_else(|| png(&format!("Textures/Intro/Triangles/{name}.png")))?; for t in i.rgba.chunks_exact_mut(4) { (t[1], t[3]) = (t[3], 255) } Some(i) };
        let (hl, bg) = (layer("logo-highlight")?, layer("logo-background")?);
        Some(Self { font: Arc::new(font), glyphs, kerning, icons, text, logo: [Arc::new(hl), Arc::new(bg)], tris: vec![], last_gen: None, rng: seed, voice, reloaded: None })
    }

    /// Advance to `t` ms from the sequence's start. The glitching triangles (1060 until the rulesets come in at 1450): a new one on
    /// the first update, then on every update more than 22 ms past the last one's due time (which moves on 22 ms each time, so slow
    /// frames catch up one triangle per update); each fades out over 120 ms.
    pub fn update(&mut self, t: f64) {
        if !(1060.0..1450.0).contains(&t) { self.tris.clear(); return }
        self.tris.retain(|tri| t - tri.t0 < 120.0);
        if self.last_gen.is_none_or(|l| t - l > TRIANGLE_EVERY) {
            self.last_gen = Some(self.last_gen.unwrap_or(t) + TRIANGLE_EVERY);
            let mut next = || { self.rng = splitmix(self.rng); (self.rng >> 40) as f32 / (1u64 << 24) as f32 };
            let (outline, size) = (next() < 0.5, (next() + 0.2) * 80.0);
            self.tris.push(Tri { t0: t, outline, size, x: next(), y: next() });
        }
    }

    /// When the menu appears, ms from its start.
    pub fn lift_ms(&self) -> f64 { if self.reloaded.is_some() { LAND_MS } else { LIFT_MS } }

    /// When the menu's background starts to show: as the menu appears, or behind Triangles Reloaded's logo as it starts to drop.
    pub fn reveal_ms(&self) -> f64 { if self.reloaded.is_some() { LAND_MS - DROP_MS } else { LIFT_MS } }

    /// Draw the sequence at `t` ms from its start (before `lift_ms`), over the black cover, on a `w` x `h` px screen.
    pub fn draw(&self, cv: &mut Canvas, t: f64, (w, h): (usize, usize)) {
        let u = (w as f32 / 1024.0).min(h as f32 / 768.0);
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        // glitching triangles: from 1060 until the rulesets come in (1450)
        let triangles = |cv: &mut Canvas| self.draw_triangles(cv, t, (w as f32 / u, h as f32 / u), u, (cx, cy));
        if self.reloaded.is_none() { triangles(cv) }
        // "welcome to osu!", typed in four steps; letter spacing 5 then widening to 50 over 5 s from 900
        if t < 1450.0 {
            if let Some(r) = &self.reloaded {
                r.draw(cv, &self.text, t, (w, h));
                triangles(cv);
                let (w, h) = (w as f32, h as f32);
                for y in [0.0, h * (1.0 - TEXT_BARS)] { cv.rect(0.0, y, w, y + h * TEXT_BARS, [0.0; 3], 1.0, false) }
            } else {
                let text = match t { t if t >= 900.0 => &self.text[3], t if t >= 700.0 => &self.text[2], t if t >= 400.0 => &self.text[1], t if t >= 200.0 => &self.text[0], _ => "" };
                let spacing = if t < 900.0 { 5.0 } else { 5.0 + 45.0 * ((t - 900.0) / 5000.0).min(1.0) as f32 };
                self.draw_text(cv, text, spacing, u, (cx, cy));
            }
        }
        // the ruleset icons: in at 1450, scale 1 / 2 / 4 with spacing 200 / 30 / 10 at 1450 / 1650 / 1850; their container scales
        // 1 -> 0.8 over 1000 ms, then from wherever that is at 1850 to 1.3 over 1000 ms; gone at 2080
        if self.reloaded.is_some() && t < LOGO_START {
            // (Triangles Reloaded: the logo's close-ups instead, already drawing itself)
            if t >= HUGE.0 { let (size, tilt) = reloaded_size(t); self.draw_logo(cv, (cx, cy), size * OUTLINE_FIT * u, tilt.to_radians(), reloaded_progress(t)) }
            else if let Some((from, (x, y))) = CLOSE_UPS.iter().rfind(|c| t >= c.0) {
                let size = CLOSE_UP_SIZE * w.max(h) as f32;
                let drift = x.signum() * CLOSE_UP_DRIFT * ((t - from - 100.0) / 1000.0) as f32 * w as f32;
                self.draw_logo(cv, (cx - x * size + drift, cy - y * size), size, 0.0, reloaded_progress(t));
            }
        } else if (1450.0..LOGO_START).contains(&t) {
            let (s, spacing) = if t >= 1850.0 { (4.0, 10.0) } else if t >= 1650.0 { (2.0, 30.0) } else { (1.0, 200.0) };
            let lin = |t: f64, t0: f64, d: f64, a: f32, b: f32| a + (b - a) * ((t - t0) / d).clamp(0.0, 1.0) as f32;
            let outer = if t < 1850.0 { lin(t, 1450.0, 1000.0, 1.0, 0.8) } else { lin(t, 1850.0, 1000.0, lin(1850.0, 1450.0, 1000.0, 1.0, 0.8), 1.3) };
            let k = s * outer * u;
            let n = self.icons.len() as f32;
            let width = 30.0 * n + spacing * (n - 1.0);
            for (i, icon) in self.icons.iter().enumerate() {
                let x = -width / 2.0 + i as f32 * (30.0 + spacing) + 15.0;
                // fit into 30 x 30
                let fit = 30.0 / icon.w.max(icon.h) as f32;
                sprite(cv, icon, cx + x * k, cy, icon.w as f32 * fit * k, icon.h as f32 * fit * k, [0.0, 0.0, 1.0, 1.0], [1.0; 3], 1.0, false);
            }
        }
        // lazer's logo: 960 units, drawn up to `progress` (0 -> 1 linear over 920 ms); its own scale 1.2, then (after 70 %) InQuint to 0.4
        // over the last 30 %; its container's 1.2 -> 1.0 InQuad over the whole 920 ms
        if (LOGO_START..self.lift_ms()).contains(&t) {
            let f = ((t - LOGO_START) / LOGO_SCALE_MS).clamp(0.0, 1.0) as f32;
            let late = ((f - 0.7) / 0.3).clamp(0.0, 1.0);
            let own = 1.2 - 0.8 * late.powi(5);
            let outer = 1.2 - 0.2 * f * f;
            let ((size, tilt), progress) = if self.reloaded.is_some() { ({ let (size, tilt) = reloaded_size(t); (size * OUTLINE_FIT, tilt) }, reloaded_progress(t)) } else { ((960.0 * own * outer, 0.0), f) };
            self.draw_logo(cv, (cx, cy), size * u, tilt.to_radians(), progress);
        }
    }

    /// The logo drawn up to `progress`: the background (grey 0.6) over the highlight (white).
    fn draw_logo(&self, cv: &mut Canvas, (cx, cy): (f32, f32), size: f32, ang: f32, progress: f32) {
        for (img, grey) in self.logo.iter().zip([1.0, 0.6]) {
            cv.cmds.push(Cmd::Reveal { img: img.clone(), cx, cy, w: size, h: size, ang, progress, soft: 0.0, tint: [grey; 3], alpha: 1.0 });
        }
    }

    /// The triangles `update` made: white, additive, their top-left corner at a random spot of the centred 40 % x 16 % box,
    /// (random + 0.2) x 80 units wide; half of them only an outline (the inner triangle 5 units smaller).
    /// Triangles Reloaded: `TRIANGLES_ZOOM` times all that, their middle at that spot, and opaque, to hide the text (white too) under them.
    fn draw_triangles(&self, cv: &mut Canvas, t: f64, (sw, sh): (f32, f32), u: f32, (cx, cy): (f32, f32)) {
        let (bw, bh) = (sw * 0.4, sh * 0.16);
        let (x0, y0) = (cx - bw / 2.0 * u, cy - bh / 2.0 * u);
        let over = self.reloaded.is_some();
        for tr in &self.tris {
            let a = 1.0 - ((t - tr.t0) / 120.0) as f32;
            if a <= 0.0 { continue }
            let (px, py, s) = (x0 + tr.x * bw * u, y0 + tr.y * bh * u, tr.size);
            let tri = |inset: f32| { let (l, r, tp, b) = (px + inset * u, px + (s - inset) * u, py + inset * u, py + (s - inset) * u); [((l + r) / 2.0, tp), (l, b), (r, b)] };
            let tri = |inset: f32| {
                let p = tri(inset);
                if over { p.map(|(x, y)| (cx + (x - s / 2.0 * u - cx) * TRIANGLES_ZOOM, cy + (y - s / 2.0 * u - cy) * TRIANGLES_ZOOM)) } else { p }
            };
            let outer = tri(0.0);
            let pts = if tr.outline {
                let inner = tri(2.5);
                (0..3).flat_map(|i| { let j = (i + 1) % 3; [outer[i], outer[j], inner[j], outer[i], inner[j], inner[i]] }).collect()
            } else { outer.to_vec() };
            cv.cmds.push(if over { Cmd::Tris { pts, rgb: [255.0 * a; 3], alpha: 1.0, additive: false } } else { Cmd::Tris { pts, rgb: [255.0; 3], alpha: a, additive: true } });
        }
    }

    /// The text centred (its 10-unit bottom padding lifts it 5 units), Exo 2.0 Light 42 with a 20 % black shadow 0.06 x size below.
    fn draw_text(&self, cv: &mut Canvas, text: &str, spacing: f32, u: f32, (cx, cy): (f32, f32)) {
        let k = TEXT_SIZE / 100.0;
        let mut quads = vec![];
        let (mut x, mut prev) = (0.0f32, None);
        for c in text.chars() {
            let Some(g) = self.glyphs.get(&c) else { continue };
            // kerning is in the font's pixels / 100, not scaled by the text size (as lazer's text builder has it)
            if let Some(p) = prev { x += spacing + self.kerning.get(&(p, c)).copied().unwrap_or(0.0) / 100.0 }
            quads.push((x + g.off.0 * k, g.off.1 * k, g));
            x += g.adv * k;
            prev = Some(c);
        }
        let (left, top) = (cx - x / 2.0 * u, cy - (TEXT_SIZE + 10.0) / 2.0 * u);
        for (dy, rgb, a) in [(0.06 * TEXT_SIZE, [0.0; 3], 0.2), (0.0, [1.0; 3], 1.0)] {
            for (gx, gy, g) in &quads {
                let (gw, gh) = (g.src[2] * k, g.src[3] * k);
                let (fw, fh) = (self.font.w as f32, self.font.h as f32);
                let uv = [g.src[0] / fw, g.src[1] / fh, (g.src[0] + g.src[2]) / fw, (g.src[1] + g.src[3]) / fh];
                sprite(cv, &self.font, left + (gx + gw / 2.0) * u, top + (gy + dy + gh / 2.0) * u, gw * u, gh * u, uv, rgb, a, false);
            }
        }
    }
}

/// The game-wide flash's alpha `t` ms after the menu appeared (1 -> 0, ease out, over 1000 ms).
pub fn flash_alpha(t: f64) -> f32 { let f = (t / FLASH_MS).clamp(0.0, 1.0) as f32; 1.0 - f * (2.0 - f) }

/// Triangles Reloaded's splash opens the whole screen during the drop (the flash comes as it lands). Its edge: how long before it has cleared a place it starts to fade in there (0..1 of the whole).
const SPLASH_SOFT: f32 = 0.35;
/// How far along it is as it starts: already showing around the cookie (from `1 + SPLASH_SOFT` it would come out only a bit later).
const SPLASH_FROM: f32 = 1.05;

/// The splash as a picture for `Cmd::Reveal`, from the centre to the screen's corners: in red, when it gets to each place (255 at once,
/// 0 last), growing from the border of the cookie as it lands on a `w` x `h` px screen, further in some directions than in others (`seed`)
/// with no edges or corners to it.
pub fn splash(seed: u64, (w, h): (usize, usize)) -> Image {
    const N: usize = 256;
    // the cookie's radius, in half the picture (the screen's diagonal); the menu sizes it by the height
    let border = LOGO_SIZES[2] / 768.0 * bounce(0.0) * h.max(1) as f32 / (w as f32).hypot(h.max(1) as f32);
    let mut s = seed;
    // (waves around it, how far they reach, turned by)
    let waves = [(2.0f32, 0.3f32), (3.0, 0.22), (5.0, 0.1)].map(|(n, far)| { s = splitmix(s); (n, far, (s >> 40) as f32 / (1u64 << 24) as f32 * std::f32::consts::TAU) });
    let rgba = (0..N * N).flat_map(|i| {
        let at = |v: usize| (v as f32 + 0.5) / N as f32 * 2.0 - 1.0;
        let (x, y) = (at(i % N), at(i / N));
        let reach = 1.35 + waves.iter().map(|&(n, far, by)| far * (n * y.atan2(x) + by).sin()).sum::<f32>();
        let arrival = ((x.hypot(y) - border) / (reach - border)).clamp(0.0, 1.0);
        [((1.0 - arrival) * 255.0).round() as u8, 255, 0, 255]
    }).collect();
    Image { w: N as u32, h: N as u32, rgba }
}

/// The splash `t` ms after it started, over everything but the cookie: black where it hasn't got to yet, with a soft edge.
pub fn draw_splash(cv: &mut Canvas, img: &Arc<Image>, t: f64) {
    if !(0.0..DROP_MS).contains(&t) { return }
    // (faster and faster, like the drop)
    let progress = (1.0 - ((t / DROP_MS) as f32).powi(2)) * SPLASH_FROM;
    let (w, h) = (cv.w as f32, cv.h as f32);
    let size = w.hypot(h);
    cv.cmds.push(Cmd::Reveal { img: img.clone(), cx: w / 2.0, cy: h / 2.0, w: size, h: size, ang: 0.0, progress, soft: SPLASH_SOFT, tint: [0.0; 3], alpha: 1.0 });
    cookie_on_top(cv);
}

/// The cookie from where it was drawn to over everything so far.
pub fn cookie_on_top(cv: &mut Canvas) {
    let r = cv.cookie.clone();
    let cookie = cv.cmds[r.clone()].to_vec();
    crate::draw::fade_from_range(cv, r.start, r.end, 0.0);
    cv.cookie = cv.cmds.len()..cv.cmds.len() + cookie.len();
    cv.cmds.extend(cookie);
}

#[allow(clippy::too_many_arguments)]
fn sprite(cv: &mut Canvas, img: &Arc<Image>, cx: f32, cy: f32, w: f32, h: f32, uv: [f32; 4], tint: [f32; 3], alpha: f32, additive: bool) {
    cv.cmds.push(Cmd::Sprite { img: img.clone(), cx, cy, w, h, ang: 0.0, uv, tint, alpha, additive });
}

fn splitmix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The text at each of the four steps, from a string whose `|` part them (past the third one they're dropped; with fewer, the whole
/// text shows from its last step on).
fn steps(s: &str) -> [String; 4] {
    let mut parts = s.splitn(4, '|');
    let mut all = String::new();
    std::array::from_fn(|_| { all += &parts.next().unwrap_or("").replace('|', ""); all.clone() })
}

/// A word of Triangles Reloaded's text: the side it goes to (1 right, -1 left), how much of its slide is left (1 at first) and how far it is
/// through its time on the screen (0..1, `secs` s), its letters, and its line from the middle one.
#[derive(Debug, PartialEq)]
struct Word { side: f32, left: f32, gone: f32, secs: f32, letters: f32, line: f32 }

/// Triangles Reloaded's words at `t` ms. One starts at the step its first letters are typed in, from the left and the right side in turn
/// (ease out quint), and drifts on until the text goes at 1450.
fn words(steps: &[String; 4], t: f64) -> impl Iterator<Item = Word> + use<'_> {
    let n = steps[3].split_whitespace().count();
    steps[3].split_whitespace().enumerate().filter_map(move |(i, word)| {
        let start = [200.0, 400.0, 700.0, 900.0][steps.iter().position(|s| s.split_whitespace().count() > i)?];
        if t < start { return None }
        Some(Word {
            side: if i % 2 == 0 { 1.0 } else { -1.0 },
            left: (1.0 - ((t - start) / SLIDE_MS).min(1.0) as f32).powi(5),
            gone: ((t - start) / (1450.0 - start)) as f32,
            secs: ((1450.0 - start) / 1000.0) as f32,
            letters: word.chars().count() as f32,
            line: i as f32 - (n as f32 - 1.0) / 2.0,
        })
    })
}

/// Triangles Reloaded's whole logo's size and tilt (degrees) at `t` ms, from `HUGE` on: both slowly and evenly less (another size and tilt at
/// once at `LOGO_START`), then falling faster and faster (ease in).
fn reloaded_size(t: f64) -> (f32, f32) {
    let [from, near, cookie] = LOGO_SIZES;
    let drop = LAND_MS - DROP_MS;
    if t < drop {
        let (t0, t1, size, tilt) = if t < LOGO_START { (HUGE.0, LOGO_START, HUGE.1, LOGO_TILTS[0]) } else { (LOGO_START, drop, [from, near], LOGO_TILTS[1]) };
        let k = ((t - t0) / (t1 - t0)) as f32;
        return (size[0] + (size[1] - size[0]) * k, tilt[0] + (tilt[1] - tilt[0]) * k)
    }
    let k = (((t - drop) / DROP_MS) as f32).powi(2);
    (near - (near - cookie * bounce(0.0)) * k, LOGO_TILTS[1][1] * (1.0 - k))
}

/// The menu's cookie fading in over Triangles Reloaded's logo as it drops, at `t` ms: its scale (of the cookie), tilt (radians)
/// and alpha.
pub fn arrival(t: f64) -> (f32, f32, f32) {
    let (size, tilt) = reloaded_size(t);
    (size / LOGO_SIZES[2], tilt.to_radians(), (((t - LAND_MS + DROP_MS) / DROP_MS).clamp(0.0, 1.0) as f32).powi(2))
}

/// The menu's cookie's scale `t` ms after Triangles Reloaded's logo hit the background: from too small up to its size (ease out), never past it.
pub fn bounce(t: f64) -> f32 { 1.0 - SQUASH * (1.0 - (t / BOUNCE_MS).min(1.0) as f32).powi(3) }

/// How far Triangles Reloaded's logo is drawn at `t` ms: up to half in each close-up, from nothing again in the second, then evenly on from there
/// to all of it halfway from the cut to the whole logo (a bit ahead at it) to its drop.
fn reloaded_progress(t: f64) -> f32 {
    let k = |t0: f64, t1: f64| ((t - t0) / (t1 - t0)).clamp(0.0, 1.0) as f32;
    let ([(first, _), (second, _)], done) = (CLOSE_UPS, (LOGO_START + LAND_MS - DROP_MS) / 2.0);
    if t < second { return 0.5 * k(first, second) }
    if t < HUGE.0 { return 0.5 * k(second, HUGE.0) }
    0.5 + (0.5 - CUT_AHEAD) * k(HUGE.0, done) + if t < LOGO_START { 0.0 } else { CUT_AHEAD }
}

type Glyphs = (HashMap<char, Glyph>, HashMap<(char, char), f32>);

/// A TrueType / OpenType font's glyphs for `text` in a row in an image, in the same terms as `bmfont`: 100 px to a line.
fn ttf_glyphs(b: &[u8], text: &str) -> Option<(Image, Glyphs)> {
    let font = fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).map_err(|e| eprintln!("Triangles intro: the add-on's font: {e}")).ok()?;
    let line = font.horizontal_line_metrics(100.0)?;
    let px = 100.0 * 100.0 / (line.ascent - line.descent);
    let ascent = line.ascent * px / 100.0;
    let mut chars: Vec<char> = text.chars().filter(|&c| font.has_glyph(c)).collect();
    // a font for another script: lazer's rather than no text
    if chars.iter().all(|c| c.is_whitespace()) { return None }
    chars.sort_unstable();
    chars.dedup();
    let drawn: Vec<_> = chars.into_iter().map(|c| (c, font.rasterize(c, px))).collect();
    // (a texel between glyphs, for the filtering)
    let (w, h) = (drawn.iter().map(|g| g.1.0.width + 1).sum::<usize>().max(1), drawn.iter().map(|g| g.1.0.height).max()?.max(1));
    let (mut rgba, mut glyphs, mut x) = ([255, 255, 255, 0].repeat(w * h), HashMap::new(), 0);
    for (c, (m, cover)) in drawn {
        for (i, a) in cover.into_iter().enumerate() { rgba[(i / m.width * w + x + i % m.width) * 4 + 3] = a }
        let top = ascent - (m.ymin + m.height as i32) as f32;
        glyphs.insert(c, Glyph { src: [x as f32, 0.0, m.width as f32, m.height as f32], off: (m.xmin as f32, top), adv: m.advance_width });
        x += m.width + 1;
    }
    Some((Image { w: w as u32, h: h as u32, rgba }, (glyphs, HashMap::new())))
}

/// A binary BMFont (version 3): glyphs (atlas rect, offset, advance; font px) and kerning pairs.
fn bmfont(b: &[u8]) -> Option<Glyphs> {
    if b.get(..4)? != b"BMF\x03" { return None }
    let (u16_, i16_, u32_) = (|d: &[u8], o: usize| u16::from_le_bytes([d[o], d[o + 1]]) as f32, |d: &[u8], o: usize| i16::from_le_bytes([d[o], d[o + 1]]) as f32,
        |d: &[u8], o: usize| u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]));
    let (mut glyphs, mut kerning) = (HashMap::new(), HashMap::new());
    let mut p = 4;
    while p + 5 <= b.len() {
        let (kind, mut n) = (b[p], u32_(b, p + 1) as usize);
        // (the info block ends with its font name; the icon font's states a byte too many)
        if kind == 1 { n = 14 + b.get(p + 19..)?.iter().position(|&c| c == 0)? + 1 }
        let d = b.get(p + 5..p + 5 + n)?;
        p += 5 + n;
        match kind {
            4 => for c in d.chunks_exact(20) {
                let Some(ch) = char::from_u32(u32_(c, 0)) else { continue };
                glyphs.insert(ch, Glyph { src: [u16_(c, 4), u16_(c, 6), u16_(c, 8), u16_(c, 10)], off: (i16_(c, 12), i16_(c, 14)), adv: i16_(c, 16) });
            },
            5 => for c in d.chunks_exact(10) {
                if let (Some(a), Some(z)) = (char::from_u32(u32_(c, 0)), char::from_u32(u32_(c, 4))) { kerning.insert((a, z), i16_(c, 8)); }
            },
            _ => {}
        }
    }
    (!glyphs.is_empty()).then_some((glyphs, kerning))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bmfont_reads_glyphs_and_kerning() {
        // header, an info block, a chars block with 'w' and a kerning block (w, o, -3)
        let mut b = b"BMF\x03".to_vec();
        // an info block stating one byte more than it has, as the icon font's does
        b.push(1); b.extend(18u32.to_le_bytes()); b.extend([0; 14]); b.extend(b"ab\0");
        let mut ch = vec![];
        for v in [119u32.to_le_bytes().to_vec(), [544u16, 674, 54, 43].iter().flat_map(|v| v.to_le_bytes()).collect(), [3i16, 41, 59].iter().flat_map(|v| v.to_le_bytes()).collect(), vec![0, 15]] { ch.extend(v) }
        b.push(4); b.extend((ch.len() as u32).to_le_bytes()); b.extend(&ch);
        b.push(5); b.extend(10u32.to_le_bytes()); b.extend(119u32.to_le_bytes()); b.extend(111u32.to_le_bytes()); b.extend((-3i16).to_le_bytes());
        let (g, k) = bmfont(&b).unwrap();
        let w = &g[&'w'];
        assert_eq!((w.src, w.off, w.adv), ([544.0, 674.0, 54.0, 43.0], (3.0, 41.0), 59.0));
        assert_eq!(k[&('w', 'o')], -3.0);
    }

    #[test]
    fn text_steps() {
        assert_eq!(steps(TEXT), ["wel", "welcome", "welcome to", "welcome to osu!"]);
        assert_eq!(steps("hi"), ["hi"; 4]);
        assert_eq!(steps("a|b|c|d|e"), ["a", "ab", "abc", "abcde"]);
    }

    #[test]
    fn reloaded_words_slide_in_from_alternating_sides() {
        let s = steps(TEXT);
        let at = |t: f64| words(&s, t).collect::<Vec<_>>();
        assert!(at(199.0).is_empty());
        assert_eq!(at(1300.0).iter().map(|w| (w.side, w.line)).collect::<Vec<_>>(), [(1.0, -1.0), (-1.0, 0.0), (1.0, 1.0)]);
        for (i, start) in [(0, 200.0), (1, 700.0), (2, 900.0)] {
            assert!((at(start)[i].left, at(start)[i].gone) == (1.0, 0.0) && (at(1450.0)[i].left, at(1450.0)[i].gone) == (0.0, 1.0));
        }
        assert_eq!(words(&steps(""), 1300.0).count(), 0);
    }

    /// Triangles Reloaded's words: hollow, from off screen, and once there on the screen between the bars but for part of a letter, still moving.
    #[test]
    fn reloaded_text_stays_on_the_screen() {
        let res = osm_assets::builtin();
        let Some(r) = Reloaded::new(&res.iter().collect::<Vec<_>>()) else { return eprintln!("skip: no assets") };
        for (w, h) in [(640, 480), (1366, 768), (860, 360), (600, 1200)] {
            let at = |t: f64| { let mut cv = Canvas::new(w, h, 0); r.draw(&mut cv, &steps(TEXT), t, (w, h)); cv };
            for (n, t) in [200.0, 700.0, 900.0].into_iter().enumerate() {
                let mut cv = at(t);
                cv.cmds.drain(..n);
                assert!(cv.cmds.len() == 1 && cv.raster().iter().all(|&p| p == 0), "{w}x{h}: {t}");
            }
            let bar = (h as f32 * TEXT_BARS) as usize;
            let places = |t: f64| at(t).cmds.iter().map(|c| { let Cmd::Sprite { img, cx, .. } = c else { panic!() };
                assert!(img.rgba.chunks_exact(4).filter(|p| p[3] > 0).count() * 4 < (img.w * img.h) as usize); *cx }).collect::<Vec<_>>();
            for t in [1300.0, 1375.0, 1449.0] {
                let px = at(t).raster();
                let (lit, out) = (0..w * h).filter(|&i| px[i] != 0).fold((0, 0), |(l, o), i| (l + 1, o + !(bar..h - bar).contains(&(i / w)) as usize));
                assert!(out * 26 < lit, "{w}x{h}: cut off at {t}");
            }
            let (a, b) = (places(1300.0), places(1449.0));
            // (the longest has no room to move on a 4:3 screen)
            assert!(b[0] >= a[0] && (b[0] > a[0] || w * 3 == h * 4) && b[1] < a[1] && b[2] > a[2], "{w}x{h}: {a:?} {b:?}");
        }
    }

    /// Triangles Reloaded after its text: the logo's top left, bottom right, its middle, then all of it.
    #[test]
    fn reloaded_logo_close_ups() {
        let res = osm_assets::builtin();
        let Some(r) = Reloaded::new(&res.iter().collect::<Vec<_>>()) else { return eprintln!("skip: no assets") };
        let img = || Arc::new(Image { w: 1, h: 1, rgba: vec![0; 4] });
        let tr = Triangles { font: img(), glyphs: HashMap::new(), kerning: HashMap::new(), icons: vec![], text: steps(TEXT), logo: [img(), img()], tris: vec![], last_gen: None, rng: 1, voice: false, reloaded: Some(r) };
        // the screen's centre from the logo's, and its progress
        let at = |t: f64| {
            let mut cv = Canvas::new(1366, 768, 0);
            tr.draw(&mut cv, t, (1366, 768));
            let Some(Cmd::Reveal { cx, cy, progress, .. }) = cv.cmds.first() else { panic!("{t}") };
            (683.0 - cx, 384.0 - cy, *progress)
        };
        let shots = [1450.0, 1650.0, 1850.0, LOGO_START].map(at);
        assert!(shots[0].0 < 0.0 && shots[0].1 < 0.0);
        assert!(shots[1].0 > 0.0 && shots[1].1 > 0.0);
        // moving to the left, then to the right (its centre, so the other way round for the screen's)
        assert!(at(1640.0).0 > shots[0].0 + 30.0 && at(1840.0).0 < shots[1].0 - 30.0);
        assert_eq!((shots[2].0, shots[2].1), (0.0, 0.0));
        assert_eq!((shots[3].0, shots[3].1), (0.0, 0.0));
        // it comes down slowly, then drops to a bit less than the cookie's size, upright
        assert_eq!(reloaded_size(HUGE.0), (HUGE.1[0], LOGO_TILTS[0][0]));
        assert!(reloaded_size(LOGO_START - 1.0).0 > HUGE.1[1] && reloaded_size(LOGO_START) == (LOGO_SIZES[0], LOGO_TILTS[1][0]));
        assert_eq!(reloaded_size(LAND_MS - DROP_MS), (LOGO_SIZES[1], LOGO_TILTS[1][1]));
        let (size, tilt) = reloaded_size(LAND_MS);
        assert!(tilt == 0.0 && (size - LOGO_SIZES[2] * bounce(0.0)).abs() < 0.01);
        assert!((1850..LAND_MS as i32).map(|t| (reloaded_size(t as f64), reloaded_size(t as f64 + 1.0))).all(|(a, b)| b.0 < a.0 && b.1 < a.1));
        // white as it drops, the cookie's size and all white as that takes over
        assert_eq!(arrival(LAND_MS - DROP_MS).2, 0.0);
        let (k, ang, a) = arrival(LAND_MS);
        assert!((k - bounce(0.0)).abs() < 1e-4 && ang == 0.0 && a == 1.0);
        assert!(bounce(0.0) < 0.9 && (0..400).all(|t| bounce(t as f64) <= bounce(t as f64 + 1.0)) && bounce(BOUNCE_MS) == 1.0 && bounce(FLASH_MS) == 1.0);
        assert_eq!((shots[0].2, shots[1].2, shots[2].2), (0.0, 0.0, 0.5));
        assert!([1649.0, 1849.0].iter().all(|&t| (at(t).2 - 0.5).abs() < 0.005));
        // (a bit further at the cut to the whole logo, all drawn halfway from there to the drop, 2510)
        assert!((shots[3].2 - at(LOGO_START - 1.0).2 - CUT_AHEAD).abs() < 0.001);
        assert!((0.99..0.9999).contains(&at(2505.0).2) && [2510.0, LAND_MS - 1.0].iter().all(|&t| (at(t).2 - 1.0).abs() < 0.0001));
    }

    /// An add-on's font: each glyph of the text placed within the 100 px line, its ink where it says.
    #[test]
    fn ttf_in_bmfont_terms() {
        let Some(ttf) = osm_assets::builtin().iter().find_map(|r| r.bytes("Aller").map(<[u8]>::to_vec)) else { return eprintln!("skip: no assets") };
        let (img, (g, _)) = ttf_glyphs(&ttf, "to osu!").unwrap();
        assert_eq!(g.len(), 6);
        for (c, g) in g.iter().filter(|g| *g.0 != ' ') {
            assert!(g.off.1 >= 0.0 && g.off.1 + g.src[3] <= 100.5 && g.adv > 0.0, "{c}");
            let alpha = |x: f32, y: f32| img.rgba[(y as usize * img.w as usize + x as usize) * 4 + 3];
            assert!((0..g.src[2] as usize * g.src[3] as usize).any(|i| alpha(g.src[0] + (i % g.src[2] as usize) as f32, (i / g.src[2] as usize) as f32) > 200), "{c}");
        }
        assert!(ttf_glyphs(b"not a font", "x").is_none());
        assert!(ttf_glyphs(&ttf, " \u{1200}").is_none(), "none of the text's letters");
    }

    #[test]
    fn splash_opens_the_screen() {
        let img = Arc::new(splash(7, (320, 180)));
        let open = |t: f64| {
            let mut cv = Canvas::new(320, 180, 0x123456);
            draw_splash(&mut cv, &img, t);
            cv.raster().iter().filter(|&&p| p & 0xFFFFFF == 0x123456).count() as f32 / (320.0 * 180.0)
        };
        let seen = [0.0, 0.25, 0.7, 0.9, 0.999, 1.0].map(|k| open(k * DROP_MS));
        assert!(seen[0] == 0.0 && seen.windows(2).all(|s| s[0] <= s[1]) && (0.05..0.9).contains(&seen[2]), "{seen:?}");
        assert_eq!(seen[5], 1.0);
        // the cookie is over it, drawn once
        let mut cv = Canvas::new(8, 8, 0);
        cv.rect(0.0, 0.0, 8.0, 8.0, [0.0, 255.0, 0.0], 1.0, false);
        cv.rect(0.0, 0.0, 2.0, 2.0, [255.0, 0.0, 0.0], 0.5, false);
        cv.cookie = 1..2;
        draw_splash(&mut cv, &img, 0.0);
        let px = cv.raster();
        assert_eq!((px[7], px[1] >> 16 & 0xF0, px[1] & 0xFFFF), (0, 0x80, 0));
        // it starts at the landing cookie's border, whatever the screen's shape
        for (w, h) in [(1366, 768), (1024, 768), (3440, 1440)] {
            let img = splash(7, (w, h));
            let at = |r: f32| img.rgba[(128 * 256 + 128 + (r / (w as f32).hypot(h as f32) * 256.0) as usize) * 4];
            let r = LOGO_SIZES[2] / 2.0 * bounce(0.0) * h as f32 / 768.0;
            assert!(at(r * 0.95) == 255 && at(r * 1.1) < 255, "{w}x{h}");
        }
        // it shows around the cookie at once
        let mut cv = Canvas::new(320, 180, 0xFFFFFF);
        draw_splash(&mut cv, &img, 0.0);
        let px = cv.raster();
        assert!(px[90 * 320 + 160 + 52] & 0xFF > 40 && px[0] & 0xFF == 0);
    }

    #[test]
    fn flash_fades_out() {
        assert_eq!(flash_alpha(0.0), 1.0);
        assert!((flash_alpha(500.0) - 0.25).abs() < 1e-6);
        assert_eq!(flash_alpha(FLASH_MS), 0.0);
    }
}
