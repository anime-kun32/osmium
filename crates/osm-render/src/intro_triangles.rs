//! osmium's own: osu!(lazer)'s "Triangles" intro sequence ("Intro sequence" option), drawn over the menu's black cover in place of
//! stable's welcome text: "welcome to osu!" spelled out, glitching triangles, the ruleset icons zooming in, then lazer's logo drawing
//! itself and a white flash as the menu appears. Its files are ppy's osu-resources (CC BY-NC 4.0), fetched into `Data/lazer` by the
//! game; without them the Circles intro plays.
//!
//! Layout is in lazer's units: the screen scaled to fit 1024 x 768 (`min(w / 1024, h / 768)` px per unit), everything centred.
use crate::draw::{Canvas, Cmd};
use osm_assets::Image;
use std::{collections::HashMap, path::Path, sync::{Arc, Mutex}};

/// Where the files come from: osu-resources at a fixed commit, by path under its `osu.Game.Resources/`.
pub const SOURCE: &str = "https://raw.githubusercontent.com/ppy/osu-resources/d59e825576c8458869f6d936f488916006f4cce8/osu.Game.Resources/";
/// The files the intro needs, kept under the same names in `Data/lazer` (`Tracks/triangles.osz` is unpacked into `triangles/`).
pub const FILES: &[&str] = &["Tracks/triangles.osz", "Textures/Intro/Triangles/logo-highlight.png", "Textures/Intro/Triangles/logo-background.png",
    "Textures/Icons/RulesetOsu.png", "Textures/Icons/RulesetTaiko.png", "Textures/Icons/RulesetCatch.png", "Textures/Icons/RulesetMania.png",
    "Fonts/Torus/Torus-Light.bin", "Fonts/Torus/Torus-Light_0.png"];

/// The lazer logo's fade-out: the menu appears and the flash starts (`logo_2`).
pub const LIFT_MS: f64 = 3000.0;
/// The game-wide flash: white, additive, fading out (ease out) over this long.
pub const FLASH_MS: f64 = 1000.0;

const TEXT_SIZE: f32 = 42.0;
const TRIANGLE_EVERY: f64 = 22.0;
const LOGO_START: f64 = 2080.0;
const LOGO_SCALE_MS: f64 = 920.0;

struct Glyph { src: [f32; 4], off: (f32, f32), adv: f32 }

pub struct Triangles {
    font: Arc<Image>, glyphs: HashMap<char, Glyph>, kerning: HashMap<(char, char), f32>,
    icons: Vec<Arc<Image>>,
    /// both logo layers' (progress, alpha) bytes, highlight then background
    logo: [Vec<[u8; 2]>; 2], logo_size: (u32, u32),
    /// the logo as last drawn: (progress step, image)
    logo_frame: Mutex<Option<(u32, Arc<Image>)>>,
    seed: u64,
    /// no themed track (MenuMusic off): the menu plays its welcome voice instead
    pub voice: bool,
}

impl Triangles {
    /// The intro from the files in `dir` (`Data/lazer`); `None` if any is missing or broken.
    pub fn load(dir: &Path, seed: u64, voice: bool) -> Option<Self> {
        let png = |p: &str| osm_assets::decode_png(&std::fs::read(dir.join(p)).ok()?);
        let font = png("Fonts/Torus/Torus-Light_0.png")?;
        let (glyphs, kerning) = bmfont(&std::fs::read(dir.join("Fonts/Torus/Torus-Light.bin")).ok()?)?;
        let icons = ["Osu", "Taiko", "Catch", "Mania"].iter().map(|r| png(&format!("Textures/Icons/Ruleset{r}.png")).map(Arc::new)).collect::<Option<Vec<_>>>()?;
        let (hl, bg) = (png("Textures/Intro/Triangles/logo-highlight.png")?, png("Textures/Intro/Triangles/logo-background.png")?);
        if (hl.w, hl.h) != (bg.w, bg.h) { return None }
        // progress in red, alpha in green
        let rg = |i: &Image| i.rgba.chunks_exact(4).map(|p| [p[0], p[1]]).collect();
        Some(Self { font: Arc::new(font), glyphs, kerning, icons, logo: [rg(&hl), rg(&bg)], logo_size: (hl.w, hl.h), logo_frame: Mutex::new(None), seed, voice })
    }

    /// Draw the sequence at `t` ms from its start (before `LIFT_MS`), over the black cover, on a `w` x `h` px screen.
    pub fn draw(&self, cv: &mut Canvas, t: f64, (w, h): (usize, usize)) {
        let u = (w as f32 / 1024.0).min(h as f32 / 768.0);
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        // glitching triangles: from 1060 until the rulesets come in (1450)
        if (1060.0..1450.0).contains(&t) { self.draw_triangles(cv, t, (w as f32 / u, h as f32 / u), u, (cx, cy)) }
        // "welcome to osu!", typed in four steps; letter spacing 5 then widening to 50 over 5 s from 900
        if t < 1450.0 {
            let text = match t { t if t >= 900.0 => "welcome to osu!", t if t >= 700.0 => "welcome to", t if t >= 400.0 => "welcome", t if t >= 200.0 => "wel", _ => "" };
            let spacing = if t < 900.0 { 5.0 } else { 5.0 + 45.0 * ((t - 900.0) / 5000.0).min(1.0) as f32 };
            self.draw_text(cv, text, spacing, u, (cx, cy));
        }
        // the ruleset icons: in at 1450, scale 1 / 2 / 4 with spacing 200 / 30 / 10 at 1450 / 1650 / 1850; their container scales
        // 1 -> 0.8 over 1000 ms, then from wherever that is at 1850 to 1.3 over 1000 ms; gone at 2080
        if (1450.0..LOGO_START).contains(&t) {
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
        if (LOGO_START..LIFT_MS).contains(&t) {
            let f = ((t - LOGO_START) / LOGO_SCALE_MS).clamp(0.0, 1.0) as f32;
            let late = ((f - 0.7) / 0.3).clamp(0.0, 1.0);
            let own = 1.2 - 0.8 * late.powi(5);
            let outer = 1.2 - 0.2 * f * f;
            let size = 960.0 * own * outer * u;
            let img = self.logo_at(f);
            sprite(cv, &img, cx, cy, size, size, [0.0, 0.0, 1.0, 1.0], [1.0; 3], 1.0, false);
        }
    }

    /// One triangle every 22 ms from the start, each white, additive, at a random spot of the centred 40 % x 16 % box (its top-left
    /// corner), (random + 0.2) x 80 units wide, fading out over 120 ms; half of them only an outline (the inner triangle 5 units smaller).
    fn draw_triangles(&self, cv: &mut Canvas, t: f64, (sw, sh): (f32, f32), u: f32, (cx, cy): (f32, f32)) {
        let (bw, bh) = (sw * 0.4, sh * 0.16);
        let (x0, y0) = (cx - bw / 2.0 * u, cy - bh / 2.0 * u);
        let first = (((t - 120.0) / TRIANGLE_EVERY).floor() + 1.0).max(0.0) as u64;
        for k in first..=(t / TRIANGLE_EVERY).floor() as u64 {
            let a = 1.0 - ((t - k as f64 * TRIANGLE_EVERY) / 120.0) as f32;
            if a <= 0.0 { continue }
            let mut r = splitmix(self.seed ^ k.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let mut next = || { r = splitmix(r); (r >> 40) as f32 / (1u64 << 24) as f32 };
            let outline = next() < 0.5;
            let s = (next() + 0.2) * 80.0;
            let (px, py) = (x0 + next() * bw * u, y0 + next() * bh * u);
            let tri = |inset: f32| { let (l, r, tp, b) = (px + inset * u, px + (s - inset) * u, py + inset * u, py + (s - inset) * u); [((l + r) / 2.0, tp), (l, b), (r, b)] };
            let outer = tri(0.0);
            let pts = if outline {
                let inner = tri(2.5);
                (0..3).flat_map(|i| { let j = (i + 1) % 3; [outer[i], outer[j], inner[j], outer[i], inner[j], inner[i]] }).collect()
            } else { outer.to_vec() };
            cv.cmds.push(Cmd::Tris { pts, rgb: [255.0; 3], alpha: a, additive: true });
        }
    }

    /// The text centred (its 10-unit bottom padding lifts it 5 units), Torus Light 42 with a 20 % black shadow 0.06 x size below.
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

    /// The logo at `progress`: each layer shows where its red channel is below it, at its green channel's alpha; the background
    /// (grey 0.6) over the highlight (white). Rebuilt only when the 8-bit step changes.
    // shortcut: masked per texel on the CPU, then filtered; lazer thresholds the filtered texture in a shader (slightly softer
    // edges here), upgrade to a GPU pass if it shows
    fn logo_at(&self, progress: f32) -> Arc<Image> {
        let step = (progress * 255.0).ceil() as u32;
        let mut cache = self.logo_frame.lock().unwrap();
        if let Some((_, img)) = cache.as_ref().filter(|c| c.0 == step) { return img.clone() }
        let p = progress * 255.0;
        let on = |px: [u8; 2]| if (px[0] as f32) < p { px[1] as f32 / 255.0 } else { 0.0 };
        let mut rgba = Vec::with_capacity(self.logo[0].len() * 4);
        for (&hl, &bg) in self.logo[0].iter().zip(&self.logo[1]) {
            let (ah, ab) = (on(hl), on(bg));
            let a = ab + ah * (1.0 - ab);
            let c = if a > 0.0 { (0.6 * ab + ah * (1.0 - ab)) / a } else { 0.0 };
            let c = (c * 255.0).round() as u8;
            rgba.extend_from_slice(&[c, c, c, (a * 255.0).round() as u8]);
        }
        let img = Arc::new(Image { w: self.logo_size.0, h: self.logo_size.1, rgba });
        *cache = Some((step, img.clone()));
        img
    }
}

/// The game-wide flash's alpha `t` ms after the menu appeared (1 -> 0, ease out, over 1000 ms).
pub fn flash_alpha(t: f64) -> f32 { let f = (t / FLASH_MS).clamp(0.0, 1.0) as f32; 1.0 - f * (2.0 - f) }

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

/// A binary BMFont (version 3): glyphs (atlas rect, offset, advance; font px) and kerning pairs.
fn bmfont(b: &[u8]) -> Option<(HashMap<char, Glyph>, HashMap<(char, char), f32>)> {
    if b.get(..4)? != b"BMF\x03" { return None }
    let (u16_, i16_, u32_) = (|d: &[u8], o: usize| u16::from_le_bytes([d[o], d[o + 1]]) as f32, |d: &[u8], o: usize| i16::from_le_bytes([d[o], d[o + 1]]) as f32,
        |d: &[u8], o: usize| u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]));
    let (mut glyphs, mut kerning) = (HashMap::new(), HashMap::new());
    let mut p = 4;
    while p + 5 <= b.len() {
        let (kind, n) = (b[p], u32_(b, p + 1) as usize);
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
        // header, a chars block with 'w' and a kerning block (w, o, -3)
        let mut b = b"BMF\x03".to_vec();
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
    fn flash_fades_out() {
        assert_eq!(flash_alpha(0.0), 1.0);
        assert!((flash_alpha(500.0) - 0.25).abs() < 1e-6);
        assert_eq!(flash_alpha(FLASH_MS), 0.0);
    }
}
