//! osmium's own: osu!(lazer)'s "Triangles" intro sequence ("Intro sequence" option), drawn over the menu's black cover in place of
//! stable's welcome text: "welcome to osu!" spelled out, glitching triangles, the ruleset icons zooming in, then lazer's logo drawing
//! itself and a white flash as the menu appears. Its files are ppy's osu-resources (CC BY-NC 4.0), fetched into `Data/lazer` by the
//! game; without them the Circles intro plays.
//!
//! Add-ons can replace its assets (`assets/triangles-*`, see addons/README.md) and its text (the string `Intro_Triangles`).
//!
//! Layout is in lazer's units: the screen scaled to fit 1024 x 768 (`min(w / 1024, h / 768)` px per unit), everything centred.
use crate::draw::{Canvas, Cmd};
use osm_assets::Image;
use std::{collections::HashMap, path::Path, sync::Arc};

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
/// The game-wide flash: white, additive, fading out (ease out) over this long.
pub const FLASH_MS: f64 = 1000.0;

const TEXT_SIZE: f32 = 42.0;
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
        Some(Self { font: Arc::new(font), glyphs, kerning, icons, text, logo: [Arc::new(hl), Arc::new(bg)], tris: vec![], last_gen: None, rng: seed, voice })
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

    /// Draw the sequence at `t` ms from its start (before `LIFT_MS`), over the black cover, on a `w` x `h` px screen.
    pub fn draw(&self, cv: &mut Canvas, t: f64, (w, h): (usize, usize)) {
        let u = (w as f32 / 1024.0).min(h as f32 / 768.0);
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        // glitching triangles: from 1060 until the rulesets come in (1450)
        self.draw_triangles(cv, t, (w as f32 / u, h as f32 / u), u, (cx, cy));
        // "welcome to osu!", typed in four steps; letter spacing 5 then widening to 50 over 5 s from 900
        if t < 1450.0 {
            let text = match t { t if t >= 900.0 => &self.text[3], t if t >= 700.0 => &self.text[2], t if t >= 400.0 => &self.text[1], t if t >= 200.0 => &self.text[0], _ => "" };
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
            // the background (grey 0.6) over the highlight (white)
            for (img, grey) in self.logo.iter().zip([1.0, 0.6]) {
                cv.cmds.push(Cmd::Reveal { img: img.clone(), cx, cy, w: size, h: size, progress: f, tint: [grey; 3], alpha: 1.0 });
            }
        }
    }

    /// The triangles `update` made: white, additive, their top-left corner at a random spot of the centred 40 % x 16 % box,
    /// (random + 0.2) x 80 units wide; half of them only an outline (the inner triangle 5 units smaller).
    fn draw_triangles(&self, cv: &mut Canvas, t: f64, (sw, sh): (f32, f32), u: f32, (cx, cy): (f32, f32)) {
        let (bw, bh) = (sw * 0.4, sh * 0.16);
        let (x0, y0) = (cx - bw / 2.0 * u, cy - bh / 2.0 * u);
        for tr in &self.tris {
            let a = 1.0 - ((t - tr.t0) / 120.0) as f32;
            if a <= 0.0 { continue }
            let (px, py, s) = (x0 + tr.x * bw * u, y0 + tr.y * bh * u, tr.size);
            let tri = |inset: f32| { let (l, r, tp, b) = (px + inset * u, px + (s - inset) * u, py + inset * u, py + (s - inset) * u); [((l + r) / 2.0, tp), (l, b), (r, b)] };
            let outer = tri(0.0);
            let pts = if tr.outline {
                let inner = tri(2.5);
                (0..3).flat_map(|i| { let j = (i + 1) % 3; [outer[i], outer[j], inner[j], outer[i], inner[j], inner[i]] }).collect()
            } else { outer.to_vec() };
            cv.cmds.push(Cmd::Tris { pts, rgb: [255.0; 3], alpha: a, additive: true });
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
    fn flash_fades_out() {
        assert_eq!(flash_alpha(0.0), 1.0);
        assert!((flash_alpha(500.0) - 0.25).abs() < 1e-6);
        assert_eq!(flash_alpha(FLASH_MS), 0.0);
    }
}
