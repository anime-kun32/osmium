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
pub fn url(file: &str) -> String {
    format!(
        "{}{file}",
        if file.starts_with("Fonts/Exo2.0") {
            FONT_SOURCE
        } else {
            SOURCE
        }
    )
}
/// The files the intro needs, kept under the same names in `Data/lazer` (`Tracks/triangles.osz` is unpacked into `triangles/`).
pub const FILES: &[&str] = &[
    "Tracks/triangles.osz",
    "Textures/Intro/Triangles/logo-highlight.png",
    "Textures/Intro/Triangles/logo-background.png",
    "Fonts/osuFont.bin",
    "Fonts/osuFont_0.png",
    "Fonts/Exo2.0-Light.bin",
    "Fonts/Exo2.0-Light_0.png",
    "Samples/Intro/welcome.mp3",
    "Samples/Intro/seeya.mp3",
];

/// The lazer logo's fade-out: the menu appears and the flash starts (`logo_2`).
pub const LIFT_MS: f64 = 3000.0;
/// The same for Triangles Reloaded: its logo lands on the track's first beat, which comes 3030 ms in.
/// shortcut: 30 ms more for the sound to start and come out, a guess (it differs by machine); follow the song's own clock when that isn't close enough.
pub const LAND_MS: f64 = 3060.0;
/// The game-wide flash: white, additive, fading out (ease out) over this long.
pub const FLASH_MS: f64 = 1000.0;

const TEXT_SIZE: f32 = 42.0;
/// Triangles Reloaded: how long a word slides.
const SLIDE_MS: f64 = 400.0;
/// Its text's size, times what just fits the screen.
const TEXT_ZOOM: f32 = 1.0;
/// The room its words keep from the top and the bottom of the screen as they drift, in screen heights each.
const TEXT_BARS: f32 = 0.12;
/// The black bars at the top and the bottom once it has cut in closer (`OSU_ALONE`), in screen heights each.
const CUT_BARS: f32 = 0.12;
/// How much closer that cut is, on the screen's middle.
const TEXT_CUT_ZOOM: f32 = 1.6;
/// How bright its other words are left once the last one ("osu!") has slid in over them.
const TEXT_DIM: f32 = 0.3;
/// How much bigger its glitching triangles are, and the box they come up in.
const TRIANGLES_ZOOM: f32 = 2.5;
/// How fast a word keeps moving the same way, in screen widths a second; less where that would put more than part of its end letter
/// off the screen or under the bars.
const DRIFT: f32 = 0.05;
/// Its close-ups of the logo, in the ruleset icons' first steps: from when (ms), and the point in the screen's centre (logo widths from its own).
const CLOSE_UPS: [(f64, (f32, f32)); 2] = [(1450.0, (-0.22, -0.13)), (1650.0, (0.22, 0.16))];
/// The logo's width in them, in the screen's longer side.
const CLOSE_UP_SIZE: f32 = 1.0;
/// Triangles Reloaded's logo as a solid in the close-ups: how deep its back outline sits behind its face (of its size), in how many
/// stacked copies its sides are drawn, and how far the eye is (in sizes).
const SLAB_DEPTH: f32 = 0.06;
const SLAB_LAYERS: usize = 24;
/// How far behind its face its back outline is drawn, in ms (it catches up once the face is done).
const BACK_LAG_MS: f64 = 32.0;

/// Triangles Reloaded's logo drawn up to where it is at `t` ms: its face, and its back outline `BACK_LAG_MS` behind.
fn reloaded_progresses(t: f64) -> (f32, f32) {
    (reloaded_progress(t), reloaded_progress(t - BACK_LAG_MS))
}
const SLAB_EYE: f32 = 0.8;
/// The close-ups' turns, degrees: (yaw, pitch) as each starts and as it ends (swinging round at a steady rate).
const CLOSE_UP_TURNS: [[(f32, f32); 2]; 2] = [
    [(-30.0, 32.0), (-28.5, 22.0)],
    [(30.0, -32.0), (28.5, -22.0)],
];

/// Close-up `i`'s yaw and pitch (radians) at `t` ms.
fn close_up_turn(i: usize, t: f64) -> (f32, f32) {
    let until = CLOSE_UPS.get(i + 1).map_or(HUGE.0, |c| c.0);
    let f = (((t - CLOSE_UPS[i].0) / (until - CLOSE_UPS[i].0)) as f32).clamp(0.0, 1.0);
    let [(y0, p0), (y1, p1)] = CLOSE_UP_TURNS[i];
    (
        (y0 + (y1 - y0) * f).to_radians(),
        (p0 + (p1 - p0) * f).to_radians(),
    )
}

/// Then, in their last step (from when, ms), the logo's middle: coming down slowly from the first size to the second, in units.
const HUGE: (f64, [f32; 2]) = (1850.0, [1500.0, 1440.0]);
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
/// How far it tips back (its face turned up, its top further away), in degrees, turning slowly from the first to the second: in `HUGE`,
/// then the whole logo until it drops, facing the screen as it lands.
const LOGO_PITCHES: [[f32; 2]; 2] = [[22.5, 20.0], [10.0, 4.0]];
/// Its text's tilt, in degrees clockwise.
const TILT: f32 = -30.0;
const TRIANGLE_EVERY: f64 = 22.0;
/// When the glitching triangles start.
const TRIANGLES_START: f64 = 1060.0;
/// When Triangles Reloaded's text becomes only "osu!", still in the middle.
const OSU_ALONE: f64 = TRIANGLES_START + 150.0;
const LOGO_START: f64 = 2080.0;
const LOGO_SCALE_MS: f64 = 920.0;

/// The text's string, for add-ons to replace: its steps apart by `|`.
pub const TEXT_KEY: &str = "Intro_Triangles";
pub const TEXT: &str = "wel|come| to| osu!";

struct Glyph {
    src: [f32; 4],
    off: (f32, f32),
    adv: f32,
}

/// One glitching triangle: when it appeared (ms), outline only, its size (units) and place (0..1 of the box).
struct Tri {
    t0: f64,
    outline: bool,
    size: f32,
    x: f32,
    y: f32,
}

pub struct Triangles {
    font: Arc<Image>,
    glyphs: HashMap<char, Glyph>,
    kerning: HashMap<(char, char), f32>,
    icons: Vec<Arc<Image>>,
    /// the text at each step (200, 400, 700 and 900 ms)
    text: [String; 4],
    /// the logo's layers (progress in red, alpha in green), highlight then background
    logo: [Arc<Image>; 2],
    /// Triangles Reloaded's close-ups: the ring and the letters filled in (`solid_mask`), for their black faces and sides
    solid: Arc<Image>,
    /// the corners of those shapes (`depth_edges`), where an edge runs from the face to the back
    edges: Vec<DepthEdge>,
    /// and the white glow round its ring's outer edge (`ring_glow`), `GLOW_SPAN` times its size
    glow: Arc<Image>,
    /// the glitching triangles showing, when the last one was due, and the random state
    tris: Vec<Tri>,
    last_gen: Option<f64>,
    rng: u64,
    /// no themed track (MenuMusic off): the menu plays its welcome voice instead
    pub voice: bool,
    /// "Triangles Reloaded": its text instead
    pub reloaded: Option<Reloaded>,
    /// With an intro track: (wall ms, intro ms) knots putting each scene change on the song's beat (empty: the intro's own timing).
    pub beats: Vec<(f64, f64)>,
    /// How long after the intro's clock the song is heard, ms (measured while it plays; the knots assume 30).
    pub late: f64,
    /// With an intro track: a quarter-beat line (ms on the intro's clock, for `late` = 30) and the gap between lines; the glitching
    /// triangles come in bursts on them.
    grid: Option<(f64, f64)>,
    last_burst: Option<i64>,
}

/// Triangles Reloaded's text: its font, and its words drawn for a screen size (with the lines' distance, px).
pub struct Reloaded {
    font: fontdue::Font,
    drawn: RefCell<Option<((usize, usize), f32, Vec<Arc<Image>>)>>,
}

impl Reloaded {
    /// In the add-ons' `triangles-font`, else Aller Bold.
    pub fn new(res: &[&Resources]) -> Option<Self> {
        let font = |b: &[u8]| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok();
        let font = osm_assets::overridden("triangles-font")
            .and_then(font)
            .or_else(|| font(res.iter().find_map(|r| r.bytes("Aller_Bd"))?))?;
        Some(Self {
            font,
            drawn: RefCell::new(None),
        })
    }

    /// `over`: the last word ("osu!"), which comes over the others (and the triangles between them); else the others.
    fn draw(
        &self,
        cv: &mut Canvas,
        steps: &[String; 4],
        t: f64,
        (w, h): (usize, usize),
        over: bool,
    ) {
        let mut drawn = self.drawn.borrow_mut();
        if drawn.as_ref().is_none_or(|d| d.0 != (w, h)) {
            let (line, imgs) = outlined(
                &self.font,
                &steps[3].split_whitespace().collect::<Vec<_>>(),
                (w as f32, h as f32),
            );
            *drawn = Some(((w, h), line, imgs));
        }
        let Some((_, line, imgs)) = &*drawn else {
            return;
        };
        let (sn, cs) = TILT.to_radians().sin_cos();
        // (words slide along their line, from the screen's own left and right)
        let slide = w as f32 / cs;
        let from = cv.cmds.len();
        // the others go dark as the last one slides in over them
        let dim = words(steps, t)
            .nth(imgs.len().max(2) - 1)
            .map_or(1.0, |last| 1.0 - (1.0 - TEXT_DIM) * (1.0 - last.left));
        for (i, (word, img)) in words(steps, t).zip(imgs).enumerate() {
            let last = i > 0 && i + 1 == imgs.len();
            if last != over {
                continue;
            }
            // the last word ("osu!"): upright, from the side of the screen to its middle
            if last {
                let cx = w as f32 / 2.0 + word.side * word.left * (w as f32 + img.w as f32) / 2.0;
                cv.cmds.push(Cmd::Sprite {
                    img: img.clone(),
                    cx,
                    cy: h as f32 / 2.0,
                    w: img.w as f32,
                    h: img.h as f32,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: 1.0,
                    additive: false,
                });
                continue;
            }
            let down = word.line * line;
            let (lo, hi) = room((img.w as f32, img.h as f32), down, (w as f32, h as f32));
            // (half its end letter may go off the screen or under a bar, never the whole letter)
            let spare = img.w as f32 / word.letters / 2.0;
            let (lo, hi) = (lo - spare, hi + spare);
            // (one that doesn't fit stays in the middle of what room it has)
            let travel = (DRIFT * word.secs * slide).min(hi - lo).max(0.0);
            let place = if hi - lo > travel {
                0.0f32.clamp(lo + travel / 2.0, hi - travel / 2.0)
            } else {
                (lo + hi) / 2.0
            };
            let along = place
                + word.side
                    * (travel * (word.gone - 0.5) - word.left * (1.0 + TEXT_ZOOM) / 2.0 * slide);
            let (cx, cy) = (
                w as f32 / 2.0 + along * cs - down * sn,
                h as f32 / 2.0 + along * sn + down * cs,
            );
            cv.cmds.push(Cmd::Sprite {
                img: img.clone(),
                cx,
                cy,
                w: img.w as f32,
                h: img.h as f32,
                ang: TILT.to_radians(),
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [dim; 3],
                alpha: 1.0,
                additive: false,
            });
        }
        // a little after the triangles start flashing: a cut in closer, on the screen's middle (where "osu!" is)
        if t >= OSU_ALONE {
            crate::draw::zoom_shift(
                cv,
                from..,
                TEXT_CUT_ZOOM,
                (w as f32 / 2.0, h as f32 / 2.0),
                (0.0, 0.0),
            )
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
    (
        ((-x + down * sn) / cs).max((y - down * cs) / sn),
        ((x + down * sn) / cs).min((-y - down * cs) / sn),
    )
}

/// The words' outlines, white, at `TEXT_ZOOM` times the size where the tilted lines just fit a `w` x `h` px screen, and the lines' distance (px).
fn outlined(font: &fontdue::Font, words: &[&str], (w, h): (f32, f32)) -> (f32, Vec<Arc<Image>>) {
    let words: Vec<Vec<char>> = words
        .iter()
        .map(|s| s.chars().filter(|&c| font.has_glyph(c)).collect())
        .collect();
    // everything in ems: the words' widths, how far any letter goes above and below the baseline
    let bounds = |c: &char| font.metrics(*c, 1.0).bounds;
    let width = |s: &Vec<char>| {
        s.iter()
            .map(|&c| font.metrics(c, 1.0).advance_width)
            .sum::<f32>()
    };
    let (up, low) = words
        .iter()
        .flatten()
        .map(bounds)
        .fold((0.0f32, 0.0f32), |(u, l), b| {
            (u.max(b.ymin + b.height), l.min(b.ymin))
        });
    let (tall, line) = (up - low, (up - low) * 1.1);
    let (sn, cs) = TILT.to_radians().sin_cos();
    let (mut ex, mut ey) = (f32::EPSILON, f32::EPSILON);
    for (i, s) in words.iter().enumerate() {
        let (x, y) = (
            width(s) / 2.0,
            (i as f32 - (words.len() as f32 - 1.0) / 2.0).abs() * line + tall / 2.0,
        );
        (ex, ey) = (
            ex.max(x * cs.abs() + y * sn.abs()),
            ey.max(x * sn.abs() + y * cs.abs()),
        );
    }
    let px = (w / 2.0 / ex).min(h / 2.0 / ey) * TEXT_ZOOM;
    let stroke = (px * 0.02).max(1.5);
    let rim: Vec<(i32, i32)> = (0..32)
        .map(|i| {
            let (s, c) = (i as f32 * std::f32::consts::TAU / 32.0).sin_cos();
            ((c * stroke).round() as i32, (s * stroke).round() as i32)
        })
        .collect();
    let imgs = words
        .iter()
        .map(|s| {
            // the word filled, then only what is within a stroke of its edge (2 px of margin for rounding and filtering)
            let (iw, ih) = (
                (width(s) * px).ceil() as i32 + 4,
                (tall * px).ceil() as i32 + 4,
            );
            let (mut fill, mut pen) = (vec![0u8; (iw * ih) as usize], 2.0f32);
            let at = |x: i32, y: i32| {
                if x >= 0 && y >= 0 && x < iw && y < ih {
                    Some((y * iw + x) as usize)
                } else {
                    None
                }
            };
            for &c in s {
                let (m, cover) = font.rasterize(c, px);
                let (x0, y0) = (
                    pen.round() as i32 + m.xmin,
                    (up * px).round() as i32 + 2 - m.ymin - m.height as i32,
                );
                for (i, a) in cover.into_iter().enumerate() {
                    if let Some(p) = at(x0 + (i % m.width) as i32, y0 + (i / m.width) as i32) {
                        fill[p] = fill[p].max(a)
                    }
                }
                pen += m.advance_width;
            }
            let rgba = (0..iw * ih)
                .flat_map(|i| {
                    let a = fill[i as usize];
                    let inside = if a == 0 {
                        0
                    } else {
                        rim.iter()
                            .map(|&(dx, dy)| at(i % iw + dx, i / iw + dy).map_or(0, |p| fill[p]))
                            .min()
                            .unwrap_or(0)
                    };
                    [255, 255, 255, a.saturating_sub(inside)]
                })
                .collect();
            Arc::new(Image {
                w: iw as u32,
                h: ih as u32,
                rgba,
            })
        })
        .collect();
    (line * px, imgs)
}

/// The logo's ring and letters filled in (for `Cmd::Reveal`: red 0, green the coverage), from its outline (`hl` and `bg` together): the
/// regions between the outline's strokes, from the outside in, alternate outside / inside (outside, the ring, the cookie, a letter, a
/// letter's hole), so the odd ones are filled.
fn solid_mask(hl: &Image, bg: &Image) -> Image {
    let (w, h) = (hl.w as usize, hl.h as usize);
    let stroke: Vec<bool> = (0..w * h)
        .map(|i| hl.rgba[i * 4 + 1].max(bg.rgba.get(i * 4 + 1).copied().unwrap_or(0)) > 32)
        .collect();
    // each region's nesting depth: flood the open pixels at one depth, and the strokes they touch lead to the next
    let mut depth = vec![u8::MAX; w * h];
    // the outside starts at every open texel on the picture's border (the ring can touch the border, cutting the outside in parts)
    let mut open: Vec<usize> = (0..w * h)
        .filter(|&i| (i % w == 0 || i % w == w - 1 || i / w == 0 || i / w == h - 1) && !stroke[i])
        .collect();
    let mut next = vec![];
    let mut d = 0u8;
    for &i in &open {
        depth[i] = 0
    }
    while !open.is_empty() {
        let mut lines = vec![];
        while let Some(i) = open.pop() {
            let (x, y) = (i % w, i / w);
            for j in [
                (x > 0).then(|| i - 1),
                (x + 1 < w).then(|| i + 1),
                (y > 0).then(|| i - w),
                (y + 1 < h).then(|| i + w),
            ]
            .into_iter()
            .flatten()
            {
                if depth[j] != u8::MAX {
                    continue;
                }
                if stroke[j] {
                    depth[j] = d;
                    lines.push(j)
                } else {
                    depth[j] = d;
                    open.push(j)
                }
            }
        }
        // across the strokes met: the open pixels behind them start the next depth
        while let Some(i) = lines.pop() {
            let (x, y) = (i % w, i / w);
            for j in [
                (x > 0).then(|| i - 1),
                (x + 1 < w).then(|| i + 1),
                (y > 0).then(|| i - w),
                (y + 1 < h).then(|| i + w),
            ]
            .into_iter()
            .flatten()
            {
                if depth[j] != u8::MAX {
                    continue;
                }
                if stroke[j] {
                    depth[j] = d;
                    lines.push(j)
                } else {
                    depth[j] = d + 1;
                    next.push(j)
                }
            }
        }
        d += 1;
        std::mem::swap(&mut open, &mut next);
    }
    // (blue: the whole shape, everything but the outside, for `ring_glow`)
    let rgba = depth
        .iter()
        .zip(&stroke)
        .flat_map(|(&d, &s)| {
            [
                0,
                if !s && d % 2 == 1 { 255 } else { 0 },
                if s || d > 0 { 255 } else { 0 },
                255,
            ]
        })
        .collect();
    Image {
        w: w as u32,
        h: h as u32,
        rgba,
    }
}

/// An edge along the logo's depth: where it is (-1..1 of the logo), and when its stroke is drawn (0..1, as the outline's own) in the
/// highlight and in the background (past 1: never).
struct DepthEdge {
    x: f32,
    y: f32,
    when: [f32; 2],
}

/// The corners of the logo's solid shapes (`solid` plus the strokes round it): the points of their edge with much less (or much more) of
/// the shape round them than a straight or gently curved edge has. A circle has none, a letter one at each end of its strokes.
fn depth_edges(hl: &Image, bg: &Image, solid: &Image) -> Vec<DepthEdge> {
    let (w, h) = (hl.w as usize, hl.h as usize);
    if solid.w as usize != w || solid.h as usize != h || bg.rgba.len() != hl.rgba.len() {
        return vec![];
    }
    let stroke = |i: usize| hl.rgba[i * 4 + 1].max(bg.rgba[i * 4 + 1]) > 32;
    let shape: Vec<bool> = (0..w * h)
        .map(|i| stroke(i) || solid.rgba[i * 4 + 1] > 0)
        .collect();
    let at = |x: i32, y: i32| {
        x >= 0
            && y >= 0
            && (x as usize) < w
            && (y as usize) < h
            && shape[y as usize * w + x as usize]
    };
    // (the radius looked at: about a stroke's width)
    let r = (w as f32 * 0.013).round().max(3.0) as i32;
    let disc: Vec<(i32, i32)> = (-r..=r)
        .flat_map(|dy| (-r..=r).map(move |dx| (dx, dy)))
        .filter(|(dx, dy)| dx * dx + dy * dy <= r * r)
        .collect();
    // each edge texel's share of the shape in the disc round it, as how far that is from a straight edge's half
    let mut found: Vec<(f32, i32, i32)> = (0..w * h)
        .filter(|&i| shape[i])
        .filter_map(|i| {
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            if at(x - 1, y) && at(x + 1, y) && at(x, y - 1) && at(x, y + 1) {
                return None;
            }
            let share = disc.iter().filter(|(dx, dy)| at(x + dx, y + dy)).count() as f32
                / disc.len() as f32;
            ((share - 0.5).abs() > CORNER_SHARE).then_some(((share - 0.5).abs(), x, y))
        })
        .collect();
    // the sharpest first, one for each corner
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut kept: Vec<(i32, i32)> = vec![];
    for (_, x, y) in found {
        if kept
            .iter()
            .all(|(kx, ky)| (kx - x).pow(2) + (ky - y).pow(2) > 4 * r * r)
        {
            kept.push((x, y))
        }
    }
    kept.into_iter()
        .map(|(x, y)| {
            // its stroke's time in each layer: read at the most solid texel of
            // the stroke near it, since the soft texels at a stroke's edge don't hold its time
            let near = disc
                .iter()
                .filter(|(dx, dy)| dx * dx + dy * dy <= r * r / 4)
                .map(|(dx, dy)| (x + dx, y + dy))
                .filter(|&(x, y)| x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h);
            let when = [hl, bg].map(|img| {
                near.clone()
                    .map(|(x, y)| {
                        let i = (y as usize * w + x as usize) * 4;
                        (img.rgba[i + 1], img.rgba[i])
                    })
                    .max_by_key(|t| t.0)
                    .filter(|t| t.0 > 32)
                    .map_or(2.0, |t| t.1 as f32 / 255.0)
            });
            DepthEdge {
                x: (x as f32 + 0.5) / w as f32 * 2.0 - 1.0,
                y: (y as f32 + 0.5) / h as f32 * 2.0 - 1.0,
                when,
            }
        })
        .collect()
}
/// How far from a straight edge's half the shape's share round a point is for it to be a corner (a right angle: 0.25).
const CORNER_SHARE: f32 = 0.14;
/// How much of the outline's drawing (0..1) a depth edge takes to grow from the back to the face.
const EDGE_GROW: f32 = 0.12;
/// Half the width of a depth edge's line, in the logo's sizes.
const EDGE_HALF: f32 = 0.0016;

/// The glow round Triangles Reloaded's ring: its picture spans this many times the logo's size, and fades out over this much of the
/// logo's size from the ring's outer edge.
const GLOW_SPAN: f32 = 1.7;
const GLOW_REACH: f32 = 0.32;
/// How far it reaches inside the edge instead (kept short, to stay under the ring).
const GLOW_INSIDE: f32 = 0.05;
/// How much of that reach it starts with (it grows to all of it as it fades in).
const GLOW_FROM: f32 = 0.05;
/// Its alpha once it has faded in.
const GLOW_ALPHA: f32 = 0.5;

/// That glow, from the logo's shape (`solid_mask`'s blue), whatever it is: white, strongest at the shape's outer edge, reaching up to
/// `GLOW_REACH` outside it and `GLOW_INSIDE` inside it (for `Cmd::Reveal`: red the distance from the edge, green where it can show).
fn ring_glow(solid: &Image) -> Image {
    let n = 512usize;
    // the shape in the glow's picture (the logo's in its middle, `GLOW_SPAN` times smaller)
    let inside: Vec<bool> = (0..n * n)
        .map(|i| {
            let at = |v: usize, len: u32| {
                (((v as f32 + 0.5) / n as f32 - 0.5) * GLOW_SPAN + 0.5) * len as f32
            };
            let (x, y) = (at(i % n, solid.w), at(i / n, solid.h));
            x >= 0.0
                && y >= 0.0
                && x < solid.w as f32
                && y < solid.h as f32
                && solid.rgba[(y as usize * solid.w as usize + x as usize) * 4 + 2] > 0
        })
        .collect();
    // each texel's distance to the edge, in texels: a two-pass chamfer from the other side's texels
    let far = |from_inside: bool| {
        let mut d: Vec<f32> = inside
            .iter()
            .map(|&v| if v == from_inside { 0.0 } else { f32::MAX })
            .collect();
        let diag = std::f32::consts::SQRT_2;
        for i in (0..n * n).chain((0..n * n).rev()) {
            let (x, y) = (i % n, i / n);
            for (ok, j, step) in [
                (x > 0, i.wrapping_sub(1), 1.0),
                (x + 1 < n, i + 1, 1.0),
                (y > 0, i.wrapping_sub(n), 1.0),
                (y + 1 < n, i + n, 1.0),
                (x > 0 && y > 0, i.wrapping_sub(n + 1), diag),
                (x + 1 < n && y > 0, i.wrapping_sub(n - 1), diag),
                (x > 0 && y + 1 < n, i + n - 1, diag),
                (x + 1 < n && y + 1 < n, i + n + 1, diag),
            ] {
                if ok && d[j] + step < d[i] {
                    d[i] = d[j] + step
                }
            }
        }
        d
    };
    let (out, into) = (far(true), far(false));
    let reach = GLOW_REACH / GLOW_SPAN * n as f32;
    let rgba = (0..n * n)
        .flat_map(|i| {
            // red: how far from the edge (1 = the glow's full reach), so drawing it up to a `progress` with that much `soft` gives a
            // glow of that radius
            let d = if inside[i] {
                into[i] / (reach * GLOW_INSIDE / GLOW_REACH)
            } else {
                out[i] / reach
            };
            // the square root of the distance: the glow drops off fast right at the shape and trails out, instead of staying bright near it
            [
                (d.min(1.0).sqrt() * 255.0) as u8,
                if d < 1.0 { 255 } else { 0 },
                0,
                255,
            ]
        })
        .collect();
    Image {
        w: n as u32,
        h: n as u32,
        rgba,
    }
}

impl Triangles {
    /// The intro from the files in `dir` (`Data/lazer`); `None` if any is missing or broken. `text`: the string `TEXT_KEY`.
    pub fn load(dir: &Path, seed: u64, voice: bool, text: &str) -> Option<Self> {
        let png = |p: &str| osm_assets::decode_png(&std::fs::read(dir.join(p)).ok()?);
        // an add-on's replacement (one that doesn't decode leaves lazer's)
        let replaced = |name: &str| osm_assets::decode_any(osm_assets::overridden(name)?);
        let text = steps(text);
        let (font, (glyphs, kerning)) =
            match osm_assets::overridden("triangles-font").and_then(|b| ttf_glyphs(b, &text[3])) {
                Some(f) => f,
                None => (
                    png("Fonts/Exo2.0-Light_0.png")?,
                    bmfont(&std::fs::read(dir.join("Fonts/Exo2.0-Light.bin")).ok()?)?,
                ),
            };
        // the ruleset icons, in ruleset order (osu!, taiko, catch, mania): the icon font's glyphs, cut out of its atlas
        let (atlas, icon_glyphs) = (
            png("Fonts/osuFont_0.png")?,
            bmfont(&std::fs::read(dir.join("Fonts/osuFont.bin")).ok()?)?.0,
        );
        let icons = [
            ('\u{e000}', "osu"),
            ('\u{e003}', "taiko"),
            ('\u{e002}', "fruits"),
            ('\u{e001}', "mania"),
        ]
        .iter()
        .map(|(c, name)| {
            if let Some(i) = replaced(&format!("triangles-icon-{name}")) {
                return Some(Arc::new(i));
            }
            let [x, y, w, h] = icon_glyphs.get(c)?.src.map(|v| v as usize);
            if w == 0 || h == 0 || x + w > atlas.w as usize || y + h > atlas.h as usize {
                return None;
            }
            let rgba = (y..y + h)
                .flat_map(|row| {
                    atlas.rgba[(row * atlas.w as usize + x) * 4..][..w * 4]
                        .iter()
                        .copied()
                })
                .collect();
            Some(Arc::new(Image {
                w: w as u32,
                h: h as u32,
                rgba,
            }))
        })
        .collect::<Option<Vec<_>>>()?;
        // the logo's layers: grey = when a texel appears, alpha = its alpha; kept as red / green for `Cmd::Reveal`
        let layer = |name: &str| {
            let mut i = replaced(&format!("triangles-{name}"))
                .or_else(|| png(&format!("Textures/Intro/Triangles/{name}.png")))?;
            for t in i.rgba.chunks_exact_mut(4) {
                (t[1], t[3]) = (t[3], 255)
            }
            Some(i)
        };
        let (hl, bg) = (layer("logo-highlight")?, layer("logo-background")?);
        Some(Self {
            font: Arc::new(font),
            glyphs,
            kerning,
            icons,
            text,
            glow: Arc::new(ring_glow(&solid_mask(&hl, &bg))),
            edges: depth_edges(&hl, &bg, &solid_mask(&hl, &bg)),
            solid: Arc::new(solid_mask(&hl, &bg)),
            logo: [Arc::new(hl), Arc::new(bg)],
            tris: vec![],
            last_gen: None,
            rng: seed,
            voice,
            reloaded: None,
            beats: vec![],
            late: 30.0,
            grid: None,
            last_burst: None,
        })
    }

    /// Advance to `t` ms from the sequence's start. The glitching triangles (1060 until the rulesets come in at 1450): a new one on
    /// the first update, then on every update more than 22 ms past the last one's due time (which moves on 22 ms each time, so slow
    /// frames catch up one triangle per update); each fades out over 120 ms.
    pub fn update(&mut self, t: f64) {
        let wall = t;
        let t = self.on_beat(t);
        if !(TRIANGLES_START..1450.0).contains(&t) {
            self.tris.clear();
            return;
        }
        // an intro track: a burst on every quarter beat (as many as the steady stream makes in that time), each fading over half a beat
        if let Some((line, step)) = self.grid {
            self.tris.retain(|tri| wall - tri.t0 < step * 2.0);
            let n = ((wall - line - (self.late - 30.0)) / step).floor() as i64;
            if self.last_burst != Some(n) {
                self.last_burst = Some(n);
                for _ in 0..(step / TRIANGLE_EVERY).round().max(1.0) as usize {
                    let mut next = || {
                        self.rng = splitmix(self.rng);
                        (self.rng >> 40) as f32 / (1u64 << 24) as f32
                    };
                    let (outline, size) = (next() < 0.5, (next() + 0.2) * 80.0);
                    self.tris.push(Tri {
                        t0: wall,
                        outline,
                        size,
                        x: next(),
                        y: next(),
                    });
                }
            }
            return;
        }
        self.tris.retain(|tri| t - tri.t0 < 120.0);
        if self.last_gen.is_none_or(|l| t - l > TRIANGLE_EVERY) {
            self.last_gen = Some(self.last_gen.unwrap_or(t) + TRIANGLE_EVERY);
            let mut next = || {
                self.rng = splitmix(self.rng);
                (self.rng >> 40) as f32 / (1u64 << 24) as f32
            };
            let (outline, size) = (next() < 0.5, (next() + 0.2) * 80.0);
            self.tris.push(Tri {
                t0: t,
                outline,
                size,
                x: next(),
                y: next(),
            });
        }
    }

    /// Move the scene changes onto the beats of an intro track started `from` ms into it (osmium's "Intro track"). The cuts, in order,
    /// each take a line of the song's quarter-beat grid: as near their own time as it goes, the hard cuts (the cut in closer, the
    /// close-ups, the big logo, the whole logo) on whole beats before the typed words, half beats before quarters. The drop stays.
    ///
    /// `objects`: a difficulty's hit object times (song ms). With enough of them in the intro's part of the song the cuts take
    /// their times instead, each the nearest to its own; the grid is then only for the triangles.
    pub fn sync_to_beats(
        &mut self,
        points: &[osm_beatmap::TimingPoint],
        from: f64,
        objects: &[f64],
    ) {
        let fixed = self.reveal_ms();
        self.beats.clear();
        self.grid = None;
        // the grid the drop is on; a beat is heard 30 ms after it's played (the drop is timed the same way)
        let song = from + fixed - 30.0;
        let bl = osm_beatmap::slider::beat_length_at(points, song, false);
        if bl < 40.0 {
            return;
        }
        let off = osm_beatmap::edit::beat_offset_near_zero(points, song);
        let wall = |q: i64| off + q as f64 * bl / 4.0 - from + 30.0;
        // (its time, how much a line off the beat costs it in ms per step off, and the time it wants)
        // Triangles Reloaded's three words (sliding in at 200, 700 and 900; 400 is nothing there) come one beat after another, the
        // last where it always was; on whole beats too. A beat too long for that: half a beat apart.
        let gap = if 900.0 - 2.0 * bl >= 60.0 {
            bl
        } else {
            bl / 2.0
        };
        // (a whole beat is worth being this far from its own time: a hard cut never takes a half beat while a whole one is free)
        const HARD: f64 = 1000.0;
        let (word, step, at) = if self.reloaded.is_some() {
            (
                HARD,
                0.0,
                [900.0 - 2.0 * gap, 900.0 - 1.5 * gap, 900.0 - gap],
            )
        } else {
            (60.0, 60.0, [200.0, 400.0, 700.0])
        };
        let mut cuts = vec![
            (200.0, word, at[0]),
            (400.0, step, at[1]),
            (700.0, word, at[2]),
            (900.0, word, 900.0),
            (TRIANGLES_START, 60.0, TRIANGLES_START),
            (OSU_ALONE, HARD, OSU_ALONE),
            (CLOSE_UPS[0].0, HARD, CLOSE_UPS[0].0),
            (CLOSE_UPS[1].0, HARD, CLOSE_UPS[1].0),
            (HUGE.0, HARD, HUGE.0),
            (LOGO_START, HARD, LOGO_START),
        ];
        let lines: Vec<i64> = ((((40.0 + from - 30.0 - off) / bl * 4.0).ceil() as i64)..)
            .take_while(|&q| wall(q) < fixed - 40.0)
            .collect();
        if lines.is_empty() {
            return;
        }
        self.grid = Some((wall(lines[0]), bl / 4.0));
        // where a cut can go: (when, steps off the beat). Objects (one per time): what one off the beat costs in ms instead, half a
        // beat (a quarter on a half beat), so a cut takes an object on the beat over a nearer one off it only when it's about as near
        let off_beat = |t: f64| {
            let f = ((t - off) / bl).rem_euclid(1.0);
            if f.min(1.0 - f) * bl < 3.0 {
                0.0
            } else if (f - 0.5).abs() * bl < 3.0 {
                bl / 4.0
            } else {
                bl / 2.0
            }
        };
        let mut hits: Vec<(f64, f64)> = objects
            .iter()
            .map(|&t| (t - from + 30.0, off_beat(t)))
            .filter(|h| h.0 > 40.0 && h.0 < fixed - 40.0)
            .collect();
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        hits.dedup_by(|b, a| b.0 - a.0 < 1.0);
        let on_objects = hits.len() >= cuts.len();
        // (Triangles Reloaded has nothing at 400: with objects, which can be few, it'd take the one the next word wants)
        if on_objects && self.reloaded.is_some() {
            cuts.remove(1);
        }
        // objects going on after the whole logo's own time would be left without a cut: the logo's scenes (from the cut in closer
        // on) move later together, the whole logo to the last object that still leaves it half its time before the drop
        if on_objects {
            let last = hits
                .iter()
                .map(|h| h.0)
                .filter(|&w| w <= fixed - (fixed - LOGO_START) / 2.0)
                .fold(LOGO_START, f64::max);
            for c in cuts.iter_mut().filter(|c| c.0 >= OSU_ALONE) {
                c.2 += last - LOGO_START
            }
        }
        let lines: Vec<(f64, f64)> = if on_objects {
            hits
        } else {
            lines
                .iter()
                .map(|&q| {
                    (
                        wall(q),
                        if q % 4 == 0 {
                            0.0
                        } else if q % 2 == 0 {
                            1.0
                        } else {
                            3.0
                        },
                    )
                })
                .collect()
        };
        if lines.len() < cuts.len() {
            return;
        }
        let cost = |(_, weight, want): (f64, f64, f64), q: (f64, f64)| {
            (q.0 - want).abs()
                + if !on_objects {
                    weight * q.1
                } else if weight > 0.0 {
                    q.1
                } else {
                    0.0
                }
        };
        // best[i][j]: the first i + 1 cuts placed, the last of them on line j (and the line the one before took)
        let mut best: Vec<Vec<(f64, usize)>> =
            vec![lines.iter().map(|&q| (cost(cuts[0], q), 0)).collect()];
        for i in 1..cuts.len() {
            let (cut, prev) = (cuts[i], best.last().unwrap());
            // a fast song, its beats quicker than a close-up lasts: the scenes from the cut in closer on change every second beat
            let two_beats = cuts[i - 1].1 == HARD
                && cut.1 == HARD
                && cuts[i - 1].0 >= OSU_ALONE
                && bl < CLOSE_UPS[1].0 - CLOSE_UPS[0].0
                && !on_objects;
            let (mut low, mut row) = ((f64::INFINITY, 0), vec![]);
            for (j, &q) in lines.iter().enumerate() {
                if two_beats {
                    low = if j >= 8 {
                        (prev[j - 8].0, j - 8)
                    } else {
                        (f64::INFINITY, 0)
                    }
                }
                row.push((low.0 + cost(cut, q), low.1));
                if !two_beats && prev[j].0 < low.0 {
                    low = (prev[j].0, j)
                }
            }
            best.push(row);
        }
        let mut j = (0..lines.len())
            .min_by(|&a, &b| {
                best[cuts.len() - 1][a]
                    .0
                    .total_cmp(&best[cuts.len() - 1][b].0)
            })
            .unwrap();
        let mut knots = vec![(fixed, fixed)];
        for i in (0..cuts.len()).rev() {
            knots.push((lines[j].0, cuts[i].0));
            j = best[i][j].1
        }
        knots.push((0.0, 0.0));
        knots.reverse();
        self.beats = knots;
    }

    /// Intro time at wall time `t` (the beat knots, straight lines between them).
    fn on_beat(&self, t: f64) -> f64 {
        // the cuts follow the song as it's really heard; the two ends stay
        let (n, d) = (self.beats.len(), self.late - 30.0);
        let wall = |j: usize| {
            if j == 0 || j + 1 == n {
                self.beats[j].0
            } else {
                (self.beats[j].0 + d).clamp(
                    self.beats[0].0 + j as f64,
                    self.beats[n - 1].0 - (n - j) as f64,
                )
            }
        };
        let i = (0..n).take_while(|&j| wall(j) <= t).count();
        if i == 0 || i == n {
            return t;
        }
        let ((w0, k0), (w1, k1)) = (
            (wall(i - 1), self.beats[i - 1].1),
            (wall(i), self.beats[i].1),
        );
        k0 + (t - w0) / (w1 - w0) * (k1 - k0)
    }

    /// When the menu appears, ms from its start.
    pub fn lift_ms(&self) -> f64 {
        if self.reloaded.is_some() {
            LAND_MS
        } else {
            LIFT_MS
        }
    }

    /// When the menu's background starts to show: as the menu appears, or behind Triangles Reloaded's logo as it starts to drop.
    pub fn reveal_ms(&self) -> f64 {
        if self.reloaded.is_some() {
            LAND_MS - DROP_MS
        } else {
            LIFT_MS
        }
    }

    /// Draw the sequence at `t` ms from its start (before `lift_ms`), over the black cover, on a `w` x `h` px screen.
    pub fn draw(&self, cv: &mut Canvas, t: f64, (w, h): (usize, usize)) {
        // (the song's bursts of triangles live on the clock, not on the intro's stretched time)
        let (wall, fade) = self
            .grid
            .map_or((self.on_beat(t), 120.0), |g| (t, g.1 * 2.0));
        let t = self.on_beat(t);
        let u = (w as f32 / 1024.0).min(h as f32 / 768.0);
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        // glitching triangles: from 1060 until the rulesets come in (1450)
        let triangles = |cv: &mut Canvas| {
            self.draw_triangles(cv, (wall, fade), (w as f32 / u, h as f32 / u), u, (cx, cy))
        };
        if self.reloaded.is_none() {
            triangles(cv)
        }
        // "welcome to osu!", typed in four steps; letter spacing 5 then widening to 50 over 5 s from 900
        if t < 1450.0 {
            if let Some(r) = &self.reloaded {
                r.draw(cv, &self.text, t, (w, h), false);
                triangles(cv);
                r.draw(cv, &self.text, t, (w, h), true);
                let (w, h) = (w as f32, h as f32);
                if t >= OSU_ALONE {
                    for y in [0.0, h * (1.0 - CUT_BARS)] {
                        cv.rect(0.0, y, w, y + h * CUT_BARS, [0.0; 3], 1.0, false)
                    }
                }
            } else {
                let text = match t {
                    t if t >= 900.0 => &self.text[3],
                    t if t >= 700.0 => &self.text[2],
                    t if t >= 400.0 => &self.text[1],
                    t if t >= 200.0 => &self.text[0],
                    _ => "",
                };
                let spacing = if t < 900.0 {
                    5.0
                } else {
                    5.0 + 45.0 * ((t - 900.0) / 5000.0).min(1.0) as f32
                };
                self.draw_text(cv, text, spacing, u, (cx, cy));
            }
        }
        // the ruleset icons: in at 1450, scale 1 / 2 / 4 with spacing 200 / 30 / 10 at 1450 / 1650 / 1850; their container scales
        // 1 -> 0.8 over 1000 ms, then from wherever that is at 1850 to 1.3 over 1000 ms; gone at 2080
        if self.reloaded.is_some() && t < LOGO_START {
            // (Triangles Reloaded: the logo's close-ups instead, already drawing itself)
            if t >= HUGE.0 {
                let (size, pitch) = reloaded_size(t);
                self.draw_logo(
                    cv,
                    (cx, cy),
                    size * OUTLINE_FIT * u,
                    0.0,
                    reloaded_progresses(t),
                    (0.0, -pitch.to_radians()),
                    0.0,
                )
            } else if let Some(i) = CLOSE_UPS.iter().rposition(|c| t >= c.0) {
                let (_, (x, y)) = CLOSE_UPS[i];
                let size = CLOSE_UP_SIZE * w.max(h) as f32;
                self.draw_logo(
                    cv,
                    (cx - x * size, cy - y * size),
                    size,
                    0.0,
                    reloaded_progresses(t),
                    close_up_turn(i, t),
                    0.0,
                );
            }
        } else if (1450.0..LOGO_START).contains(&t) {
            let (s, spacing) = if t >= 1850.0 {
                (4.0, 10.0)
            } else if t >= 1650.0 {
                (2.0, 30.0)
            } else {
                (1.0, 200.0)
            };
            let lin = |t: f64, t0: f64, d: f64, a: f32, b: f32| {
                a + (b - a) * ((t - t0) / d).clamp(0.0, 1.0) as f32
            };
            let outer = if t < 1850.0 {
                lin(t, 1450.0, 1000.0, 1.0, 0.8)
            } else {
                lin(
                    t,
                    1850.0,
                    1000.0,
                    lin(1850.0, 1450.0, 1000.0, 1.0, 0.8),
                    1.3,
                )
            };
            let k = s * outer * u;
            let n = self.icons.len() as f32;
            let width = 30.0 * n + spacing * (n - 1.0);
            for (i, icon) in self.icons.iter().enumerate() {
                let x = -width / 2.0 + i as f32 * (30.0 + spacing) + 15.0;
                // fit into 30 x 30
                let fit = 30.0 / icon.w.max(icon.h) as f32;
                sprite(
                    cv,
                    icon,
                    cx + x * k,
                    cy,
                    icon.w as f32 * fit * k,
                    icon.h as f32 * fit * k,
                    [0.0, 0.0, 1.0, 1.0],
                    [1.0; 3],
                    1.0,
                    false,
                );
            }
        }
        // lazer's logo: 960 units, drawn up to `progress` (0 -> 1 linear over 920 ms); its own scale 1.2, then (after 70 %) InQuint to 0.4
        // over the last 30 %; its container's 1.2 -> 1.0 InQuad over the whole 920 ms
        if (LOGO_START..self.lift_ms()).contains(&t) {
            let f = ((t - LOGO_START) / LOGO_SCALE_MS).clamp(0.0, 1.0) as f32;
            let late = ((f - 0.7) / 0.3).clamp(0.0, 1.0);
            let own = 1.2 - 0.8 * late.powi(5);
            let outer = 1.2 - 0.2 * f * f;
            let ((size, pitch), progress) = if self.reloaded.is_some() {
                (
                    {
                        let (size, pitch) = reloaded_size(t);
                        (size * OUTLINE_FIT, pitch)
                    },
                    reloaded_progresses(t),
                )
            } else {
                ((960.0 * own * outer, 0.0), (f, f))
            };
            // Triangles Reloaded: its ring's glow fading in, linearly, over the whole logo's scene (held as it drops)
            let glow = if self.reloaded.is_some() {
                ((t - LOGO_START) / (LAND_MS - DROP_MS - LOGO_START)).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            self.draw_logo(
                cv,
                (cx, cy),
                size * u,
                0.0,
                progress,
                (0.0, -pitch.to_radians()),
                glow,
            );
        }
    }

    /// The logo drawn up to `progress`: the background (grey 0.6) over the highlight (white). `turn`: its yaw and pitch (radians); turned,
    /// it is a slab seen in perspective (Triangles Reloaded), a solid: the ring and the letters black, framed by the outline at their back and at their face.
    fn draw_logo(
        &self,
        cv: &mut Canvas,
        (cx, cy): (f32, f32),
        size: f32,
        ang: f32,
        (progress, back): (f32, f32),
        turn: (f32, f32),
        glow: f32,
    ) {
        let flat = turn == (0.0, 0.0);
        let ((sa, ca), (sy, cyaw), (sp, cp)) = (ang.sin_cos(), turn.0.sin_cos(), turn.1.sin_cos());
        // a corner (in half sizes, `z` behind the face) on the screen: the tilt, the yaw, the pitch, then the eye `SLAB_EYE` sizes away
        let corner = |x: f32, y: f32, z: f32| {
            let (x, y) = (
                (x * ca - y * sa) * size / 2.0,
                (x * sa + y * ca) * size / 2.0,
            );
            let (x, z) = (x * cyaw + z * sy, z * cyaw - x * sy);
            let (y, z) = (y * cp - z * sp, z * cp + y * sp);
            let k = SLAB_EYE * size / (SLAB_EYE * size + z);
            (cx + x * k, cy + y * k)
        };
        let quad = |z: f32| {
            (!flat).then(|| {
                [
                    corner(-1.0, -1.0, z),
                    corner(1.0, -1.0, z),
                    corner(1.0, 1.0, z),
                    corner(-1.0, 1.0, z),
                ]
            })
        };
        let outline = |cv: &mut Canvas, z: f32, progress: f32| {
            for (img, grey) in self.logo.iter().zip([1.0, 0.6]) {
                cv.cmds.push(Cmd::Reveal {
                    img: img.clone(),
                    cx,
                    cy,
                    w: size,
                    h: size,
                    ang,
                    progress,
                    soft: 0.0,
                    tint: [grey; 3],
                    alpha: 1.0,
                    quad: quad(z),
                });
            }
        };
        if glow > 0.0 {
            let quad = (!flat).then(|| {
                [
                    corner(-GLOW_SPAN, -GLOW_SPAN, 0.0),
                    corner(GLOW_SPAN, -GLOW_SPAN, 0.0),
                    corner(GLOW_SPAN, GLOW_SPAN, 0.0),
                    corner(-GLOW_SPAN, GLOW_SPAN, 0.0),
                ]
            });
            let w = size * GLOW_SPAN;
            let reach = (GLOW_FROM + (1.0 - GLOW_FROM) * glow).sqrt(); // the picture holds the distance's square root
            cv.cmds.push(Cmd::Reveal {
                img: self.glow.clone(),
                cx,
                cy,
                w,
                h: w,
                ang,
                progress: reach,
                soft: reach,
                tint: [1.0; 3],
                alpha: GLOW_ALPHA * glow,
                quad,
            });
        }
        if !flat {
            // a solid with a frame: the back outline, the ring and the letters black from just in front of it to the face (their
            // sides, then their faces, hiding what of the back outline is behind them), the front outline on top
            outline(cv, SLAB_DEPTH * size, back);
            for layer in (0..SLAB_LAYERS).rev() {
                // the edges along the depth at the shapes' corners, drawn once the back outline has reached them: each a stretch at a
                // time, under the layer in front of it, so the solid hides the ones behind it
                let z = |l: usize| SLAB_DEPTH * size * l as f32 / SLAB_LAYERS as f32;
                // (each grows from the back to the face over `EDGE_GROW` of the outline's drawing, from when the back outline reaches it)
                let front = |e: &DepthEdge| {
                    SLAB_DEPTH
                        * size
                        * (1.0 - ((back - e.when[0].min(e.when[1])) / EDGE_GROW).clamp(0.0, 1.0))
                };
                // (as the outline: white where only the highlight is drawn yet, grey once the background is over it)
                for (grey, white) in [(0.6, false), (1.0, true)] {
                    let pts: Vec<(f32, f32)> = self
                        .edges
                        .iter()
                        .filter(|e| {
                            if white {
                                e.when[0] <= back && e.when[1] > back
                            } else {
                                e.when[1] <= back
                            }
                        })
                        .filter(|e| front(e) < z(layer + 1))
                        .flat_map(|e| {
                            // (the stretches meet end to end, none over another: where two overlapped they showed brighter when faded)
                            let (a, b) = (
                                corner(e.x, e.y, z(layer + 1)),
                                corner(e.x, e.y, z(layer).max(front(e))),
                            );
                            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                            let k = EDGE_HALF * size / dx.hypot(dy).max(1e-3);
                            let (nx, ny) = (-dy * k, dx * k);
                            [
                                (a.0 + nx, a.1 + ny),
                                (b.0 + nx, b.1 + ny),
                                (b.0 - nx, b.1 - ny),
                                (a.0 + nx, a.1 + ny),
                                (b.0 - nx, b.1 - ny),
                                (a.0 - nx, a.1 - ny),
                            ]
                        })
                        .collect();
                    if !pts.is_empty() {
                        cv.cmds.push(Cmd::Tris {
                            pts,
                            rgb: [grey * 255.0; 3],
                            alpha: 1.0,
                            additive: false,
                        })
                    }
                }
                let quad = quad(SLAB_DEPTH * size * layer as f32 / SLAB_LAYERS as f32);
                cv.cmds.push(Cmd::Reveal {
                    img: self.solid.clone(),
                    cx,
                    cy,
                    w: size,
                    h: size,
                    ang,
                    progress: 1.0,
                    soft: 0.0,
                    tint: [0.0; 3],
                    alpha: 1.0,
                    quad,
                });
            }
        }
        outline(cv, 0.0, progress);
    }

    /// The triangles `update` made: white, additive, their top-left corner at a random spot of the centred 40 % x 16 % box,
    /// (random + 0.2) x 80 units wide; half of them only an outline (the inner triangle 5 units smaller).
    /// Triangles Reloaded: `TRIANGLES_ZOOM` times all that, their middle at that spot, and opaque, to hide the text (white too) under them.
    fn draw_triangles(
        &self,
        cv: &mut Canvas,
        (t, fade): (f64, f64),
        (sw, sh): (f32, f32),
        u: f32,
        (cx, cy): (f32, f32),
    ) {
        let (bw, bh) = (sw * 0.4, sh * 0.16);
        let (x0, y0) = (cx - bw / 2.0 * u, cy - bh / 2.0 * u);
        let over = self.reloaded.is_some();
        for tr in &self.tris {
            let a = 1.0 - ((t - tr.t0) / fade) as f32;
            if a <= 0.0 {
                continue;
            }
            let (px, py, s) = (x0 + tr.x * bw * u, y0 + tr.y * bh * u, tr.size);
            let tri = |inset: f32| {
                let (l, r, tp, b) = (
                    px + inset * u,
                    px + (s - inset) * u,
                    py + inset * u,
                    py + (s - inset) * u,
                );
                [((l + r) / 2.0, tp), (l, b), (r, b)]
            };
            let tri = |inset: f32| {
                let p = tri(inset);
                if over {
                    p.map(|(x, y)| {
                        (
                            cx + (x - s / 2.0 * u - cx) * TRIANGLES_ZOOM,
                            cy + (y - s / 2.0 * u - cy) * TRIANGLES_ZOOM,
                        )
                    })
                } else {
                    p
                }
            };
            let outer = tri(0.0);
            let pts = if tr.outline {
                let inner = tri(2.5);
                (0..3)
                    .flat_map(|i| {
                        let j = (i + 1) % 3;
                        [outer[i], outer[j], inner[j], outer[i], inner[j], inner[i]]
                    })
                    .collect()
            } else {
                outer.to_vec()
            };
            cv.cmds.push(if over {
                Cmd::Tris {
                    pts,
                    rgb: [255.0 * a; 3],
                    alpha: 1.0,
                    additive: false,
                }
            } else {
                Cmd::Tris {
                    pts,
                    rgb: [255.0; 3],
                    alpha: a,
                    additive: true,
                }
            });
        }
    }

    /// The text centred (its 10-unit bottom padding lifts it 5 units), Exo 2.0 Light 42 with a 20 % black shadow 0.06 x size below.
    fn draw_text(&self, cv: &mut Canvas, text: &str, spacing: f32, u: f32, (cx, cy): (f32, f32)) {
        let k = TEXT_SIZE / 100.0;
        let mut quads = vec![];
        let (mut x, mut prev) = (0.0f32, None);
        for c in text.chars() {
            let Some(g) = self.glyphs.get(&c) else {
                continue;
            };
            // kerning is in the font's pixels / 100, not scaled by the text size (as lazer's text builder has it)
            if let Some(p) = prev {
                x += spacing + self.kerning.get(&(p, c)).copied().unwrap_or(0.0) / 100.0
            }
            quads.push((x + g.off.0 * k, g.off.1 * k, g));
            x += g.adv * k;
            prev = Some(c);
        }
        let (left, top) = (cx - x / 2.0 * u, cy - (TEXT_SIZE + 10.0) / 2.0 * u);
        for (dy, rgb, a) in [(0.06 * TEXT_SIZE, [0.0; 3], 0.2), (0.0, [1.0; 3], 1.0)] {
            for (gx, gy, g) in &quads {
                let (gw, gh) = (g.src[2] * k, g.src[3] * k);
                let (fw, fh) = (self.font.w as f32, self.font.h as f32);
                let uv = [
                    g.src[0] / fw,
                    g.src[1] / fh,
                    (g.src[0] + g.src[2]) / fw,
                    (g.src[1] + g.src[3]) / fh,
                ];
                sprite(
                    cv,
                    &self.font,
                    left + (gx + gw / 2.0) * u,
                    top + (gy + dy + gh / 2.0) * u,
                    gw * u,
                    gh * u,
                    uv,
                    rgb,
                    a,
                    false,
                );
            }
        }
    }
}

/// The game-wide flash's alpha `t` ms after the menu appeared (1 -> 0, ease out, over 1000 ms).
pub fn flash_alpha(t: f64) -> f32 {
    let f = (t / FLASH_MS).clamp(0.0, 1.0) as f32;
    1.0 - f * (2.0 - f)
}

/// How strong Triangles Reloaded's flash over the menu (behind the cookie) starts.
pub const BG_FLASH: f32 = 0.5;

/// Triangles Reloaded's splash opens the whole screen once the logo hits, over `REVEAL_MS` (the flash comes as it lands, behind it). Its edge: how long before it has cleared a place it starts to fade in there (0..1 of the whole).
const SPLASH_SOFT: f32 = 2.0;
/// How long it takes to open, from the hit (expo ease out).
pub const REVEAL_MS: f64 = 500.0;
/// ... and as it starts, a little smoothing already.
const SPLASH_SOFT_FROM: f32 = 0.06;

/// The splash as a picture for `Cmd::Reveal`, from the centre to the screen's corners: in red, when it gets to each place (255 at once,
/// 0 last), a circle like the logo's, growing from the border of the cookie as it lands on a `w` x `h` px screen.
pub fn splash((w, h): (usize, usize)) -> Image {
    // (fine enough for its edge to be sharp at first)
    const N: usize = 1024;
    // the cookie's radius, in half the picture (the screen's diagonal); the menu sizes it by the height
    let border =
        LOGO_SIZES[2] / 768.0 * bounce(0.0) * h.max(1) as f32 / (w as f32).hypot(h.max(1) as f32);
    let rgba = (0..N * N)
        .flat_map(|i| {
            let at = |v: usize| (v as f32 + 0.5) / N as f32 * 2.0 - 1.0;
            let (x, y) = (at(i % N), at(i / N));
            // (at the screen's corners last)
            let arrival = ((x.hypot(y) - border) / (1.0 - border)).clamp(0.0, 1.0);
            [((1.0 - arrival) * 255.0).round() as u8, 255, 0, 255]
        })
        .collect();
    Image {
        w: N as u32,
        h: N as u32,
        rgba,
    }
}

/// How far the reveal has opened `t` ms after the hit, 0..1 (easeOutExpo over `REVEAL_MS`).
fn reveal_ease(t: f64) -> f32 {
    let f = (t / REVEAL_MS).clamp(0.0, 1.0) as f32;
    if f >= 1.0 {
        1.0
    } else {
        1.0 - 2f32.powf(-10.0 * f)
    }
}

/// How strongly the menu background is pinched (a reverse fisheye) as the logo hits; it eases away on the reveal's ease,
/// stretched over `PINCH_MS`.
const PINCH: f32 = 0.4;
const PINCH_MS: f64 = 900.0;

/// The menu background's pinch `t` ms after the hit (0: none).
pub fn bg_pinch(t: f64) -> f32 {
    PINCH * (1.0 - reveal_ease(t * REVEAL_MS / PINCH_MS))
}

/// Draw `img`, placed as a `w` x `h` px sprite centred at (cx, cy), through a reverse fisheye of strength `k` about the screen's
/// centre: the middle shrinks, the edges and corners stretch, and the screen stays covered (the border only samples inwards).
/// Drawn as a grid of tiles (on whole pixels, so they meet without seams), each an axis-aligned piece of the image.
pub fn draw_pinched(
    cv: &mut Canvas,
    img: &Arc<Image>,
    (cx, cy, w, h): (f32, f32, f32, f32),
    tint: [f32; 3],
    alpha: f32,
    k: f32,
) {
    const NX: usize = 48;
    const NY: usize = 27;
    let (sw, sh) = (cv.w as f32, cv.h as f32);
    let (mx, my) = (sw / 2.0, sh / 2.0);
    let r = mx.hypot(my);
    // the border point nearest the centre samples itself; every other border point samples further in
    let norm = 1.0 - k * (mx.min(my) / r).powi(2);
    let uv = |x: f32, y: f32| {
        let (px, py) = ((x - mx) / r, (y - my) / r);
        let f = (1.0 - k * (px * px + py * py)) / norm;
        (
            (mx + px * f * r - (cx - w / 2.0)) / w,
            (my + py * f * r - (cy - h / 2.0)) / h,
        )
    };
    for j in 0..NY {
        let (y0, y1) = (
            (sh * j as f32 / NY as f32).round(),
            (sh * (j + 1) as f32 / NY as f32).round(),
        );
        for i in 0..NX {
            let (x0, x1) = (
                (sw * i as f32 / NX as f32).round(),
                (sw * (i + 1) as f32 / NX as f32).round(),
            );
            let (a, b, c, d) = (uv(x0, y0), uv(x1, y0), uv(x0, y1), uv(x1, y1));
            let rect = [
                (a.0 + c.0) / 2.0,
                (a.1 + b.1) / 2.0,
                (b.0 + d.0) / 2.0,
                (c.1 + d.1) / 2.0,
            ];
            cv.cmds.push(Cmd::Sprite {
                img: img.clone(),
                cx: (x0 + x1) / 2.0,
                cy: (y0 + y1) / 2.0,
                w: x1 - x0,
                h: y1 - y0,
                ang: 0.0,
                uv: rect,
                tint,
                alpha,
                additive: false,
            });
        }
    }
}

/// The splash `t` ms after it started, over everything but the cookie: black where it hasn't got to yet, with a soft edge.
pub fn draw_splash(cv: &mut Canvas, img: &Arc<Image>, t: f64) {
    if !(0.0..DROP_MS + REVEAL_MS).contains(&t) {
        return;
    }
    // all black around the logo while it drops; from where it hits, as it hits, fast then slower, its edge a little soft at first
    // and softening to `SPLASH_SOFT` on the same ease (its inner side gets to the corners as it ends, the soft outer side long before)
    let e = reveal_ease(t - DROP_MS);
    let (progress, soft) = if t < DROP_MS {
        (1.0 + SPLASH_SOFT, SPLASH_SOFT)
    } else {
        (
            1.0 - e,
            SPLASH_SOFT_FROM + (SPLASH_SOFT - SPLASH_SOFT_FROM) * e,
        )
    };
    let (w, h) = (cv.w as f32, cv.h as f32);
    let size = w.hypot(h);
    cv.cmds.push(Cmd::Reveal {
        img: img.clone(),
        cx: w / 2.0,
        cy: h / 2.0,
        w: size,
        h: size,
        ang: 0.0,
        progress,
        soft,
        tint: [0.0; 3],
        alpha: 1.0,
        quad: None,
    });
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
fn sprite(
    cv: &mut Canvas,
    img: &Arc<Image>,
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    uv: [f32; 4],
    tint: [f32; 3],
    alpha: f32,
    additive: bool,
) {
    cv.cmds.push(Cmd::Sprite {
        img: img.clone(),
        cx,
        cy,
        w,
        h,
        ang: 0.0,
        uv,
        tint,
        alpha,
        additive,
    });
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
    std::array::from_fn(|_| {
        all += &parts.next().unwrap_or("").replace('|', "");
        all.clone()
    })
}

/// A word of Triangles Reloaded's text: the side it goes to (1 right, -1 left), how much of its slide is left (1 at first) and how far it is
/// through its time on the screen (0..1, `secs` s), its letters, and its line from the middle one.
#[derive(Debug, PartialEq)]
struct Word {
    side: f32,
    left: f32,
    gone: f32,
    secs: f32,
    letters: f32,
    line: f32,
}

/// Triangles Reloaded's words at `t` ms. One starts at the step its first letters are typed in, from the left and the right side in turn
/// (ease out quint), and drifts on until the text goes at 1450.
fn words(steps: &[String; 4], t: f64) -> impl Iterator<Item = Word> + use<'_> {
    let n = steps[3].split_whitespace().count();
    steps[3]
        .split_whitespace()
        .enumerate()
        .filter_map(move |(i, word)| {
            let start = [200.0, 400.0, 700.0, 900.0][steps
                .iter()
                .position(|s| s.split_whitespace().count() > i)?];
            if t < start {
                return None;
            }
            Some(Word {
                side: if i % 2 == 0 { 1.0 } else { -1.0 },
                left: (1.0 - ((t - start) / SLIDE_MS).min(1.0) as f32).powi(5),
                gone: ((t - start) / (1450.0 - start)) as f32,
                secs: ((1450.0 - start) / 1000.0) as f32,
                letters: word.chars().count() as f32,
                // (the last word comes over the others' middle, which are centred without it)
                line: if i > 0 && i + 1 == n {
                    0.0
                } else {
                    i as f32 - (n.max(2) as f32 - 2.0) / 2.0
                },
            })
        })
}

/// Triangles Reloaded's whole logo's size and tilt (degrees) at `t` ms, from `HUGE` on: both slowly and evenly less (another size and tilt at
/// once at `LOGO_START`), then falling faster and faster (ease in).
fn reloaded_size(t: f64) -> (f32, f32) {
    let [from, near, cookie] = LOGO_SIZES;
    let drop = LAND_MS - DROP_MS;
    if t < drop {
        let (t0, t1, size, tilt) = if t < LOGO_START {
            (HUGE.0, LOGO_START, HUGE.1, LOGO_PITCHES[0])
        } else {
            (LOGO_START, drop, [from, near], LOGO_PITCHES[1])
        };
        let k = ((t - t0) / (t1 - t0)) as f32;
        return (
            size[0] + (size[1] - size[0]) * k,
            tilt[0] + (tilt[1] - tilt[0]) * k,
        );
    }
    let k = (((t - drop) / DROP_MS) as f32).powi(2);
    (
        near - (near - cookie * bounce(0.0)) * k,
        LOGO_PITCHES[1][1] * (1.0 - k),
    )
}

/// Motion blur on Triangles Reloaded's drop: how many moments of it each frame shows, spread over how long (one 60 Hz frame).
pub const DROP_BLUR_SAMPLES: usize = 8;
pub const DROP_SHUTTER_MS: f64 = 1000.0 / 60.0;

/// The menu's cookie fading in over Triangles Reloaded's logo as it drops, at `t` ms: its scale (of the cookie), tilt (radians; none:
/// the logo only tips back, which a flat sprite can't) and alpha.
pub fn arrival(t: f64) -> (f32, f32, f32) {
    let (size, _) = reloaded_size(t);
    (
        size / LOGO_SIZES[2],
        0.0,
        (((t - LAND_MS + DROP_MS) / DROP_MS).clamp(0.0, 1.0) as f32).powi(2),
    )
}

/// Triangles Reloaded's shockwave as the logo hits: the menu's beat shockwave (its scale from the cookie's to 1.7 times that (a beat's goes to 1.4), ease out,
/// fading out over 1000 ms), at full alpha (a beat's is 0.1 at most).
const WAVE_ALPHA: f32 = 1.0;

/// That shockwave `t` ms after the hit: its size (1 the cookie's) and alpha.
pub fn wave(t: f64) -> Option<(f32, f32)> {
    let f = (t / 1000.0) as f32;
    (0.0..1.0).contains(&f).then(|| {
        (
            1.0 + 0.7 * crate::skinned::ease_out(f),
            WAVE_ALPHA * (1.0 - f),
        )
    })
}

/// The menu's cookie's scale `t` ms after Triangles Reloaded's logo hit the background: from too small up to its size (ease out), never past it.
pub fn bounce(t: f64) -> f32 {
    1.0 - SQUASH * (1.0 - (t / BOUNCE_MS).min(1.0) as f32).powi(3)
}

/// How far Triangles Reloaded's logo is drawn at `t` ms: evenly from nothing at the first close-up to all of it as the whole logo's
/// scene ends (its drop), straight through the scene changes.
fn reloaded_progress(t: f64) -> f32 {
    ((t - CLOSE_UPS[0].0) / (LAND_MS - DROP_MS - CLOSE_UPS[0].0)).clamp(0.0, 1.0) as f32
}

type Glyphs = (HashMap<char, Glyph>, HashMap<(char, char), f32>);

/// A TrueType / OpenType font's glyphs for `text` in a row in an image, in the same terms as `bmfont`: 100 px to a line.
fn ttf_glyphs(b: &[u8], text: &str) -> Option<(Image, Glyphs)> {
    let font = fontdue::Font::from_bytes(b, fontdue::FontSettings::default())
        .map_err(|e| eprintln!("Triangles intro: the add-on's font: {e}"))
        .ok()?;
    let line = font.horizontal_line_metrics(100.0)?;
    let px = 100.0 * 100.0 / (line.ascent - line.descent);
    let ascent = line.ascent * px / 100.0;
    let mut chars: Vec<char> = text.chars().filter(|&c| font.has_glyph(c)).collect();
    // a font for another script: lazer's rather than no text
    if chars.iter().all(|c| c.is_whitespace()) {
        return None;
    }
    chars.sort_unstable();
    chars.dedup();
    let drawn: Vec<_> = chars
        .into_iter()
        .map(|c| (c, font.rasterize(c, px)))
        .collect();
    // (a texel between glyphs, for the filtering)
    let (w, h) = (
        drawn.iter().map(|g| g.1 .0.width + 1).sum::<usize>().max(1),
        drawn.iter().map(|g| g.1 .0.height).max()?.max(1),
    );
    let (mut rgba, mut glyphs, mut x) = ([255, 255, 255, 0].repeat(w * h), HashMap::new(), 0);
    for (c, (m, cover)) in drawn {
        for (i, a) in cover.into_iter().enumerate() {
            rgba[(i / m.width * w + x + i % m.width) * 4 + 3] = a
        }
        let top = ascent - (m.ymin + m.height as i32) as f32;
        glyphs.insert(
            c,
            Glyph {
                src: [x as f32, 0.0, m.width as f32, m.height as f32],
                off: (m.xmin as f32, top),
                adv: m.advance_width,
            },
        );
        x += m.width + 1;
    }
    Some((
        Image {
            w: w as u32,
            h: h as u32,
            rgba,
        },
        (glyphs, HashMap::new()),
    ))
}

/// A binary BMFont (version 3): glyphs (atlas rect, offset, advance; font px) and kerning pairs.
fn bmfont(b: &[u8]) -> Option<Glyphs> {
    if b.get(..4)? != b"BMF\x03" {
        return None;
    }
    let (u16_, i16_, u32_) = (
        |d: &[u8], o: usize| u16::from_le_bytes([d[o], d[o + 1]]) as f32,
        |d: &[u8], o: usize| i16::from_le_bytes([d[o], d[o + 1]]) as f32,
        |d: &[u8], o: usize| u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]),
    );
    let (mut glyphs, mut kerning) = (HashMap::new(), HashMap::new());
    let mut p = 4;
    while p + 5 <= b.len() {
        let (kind, mut n) = (b[p], u32_(b, p + 1) as usize);
        // (the info block ends with its font name; the icon font's states a byte too many)
        if kind == 1 {
            n = 14 + b.get(p + 19..)?.iter().position(|&c| c == 0)? + 1
        }
        let d = b.get(p + 5..p + 5 + n)?;
        p += 5 + n;
        match kind {
            4 => {
                for c in d.chunks_exact(20) {
                    let Some(ch) = char::from_u32(u32_(c, 0)) else {
                        continue;
                    };
                    glyphs.insert(
                        ch,
                        Glyph {
                            src: [u16_(c, 4), u16_(c, 6), u16_(c, 8), u16_(c, 10)],
                            off: (i16_(c, 12), i16_(c, 14)),
                            adv: i16_(c, 16),
                        },
                    );
                }
            }
            5 => {
                for c in d.chunks_exact(10) {
                    if let (Some(a), Some(z)) =
                        (char::from_u32(u32_(c, 0)), char::from_u32(u32_(c, 4)))
                    {
                        kerning.insert((a, z), i16_(c, 8));
                    }
                }
            }
            _ => {}
        }
    }
    (!glyphs.is_empty()).then_some((glyphs, kerning))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn bmfont_reads_glyphs_and_kerning() {
        // header, an info block, a chars block with 'w' and a kerning block (w, o, -3)
        let mut b = b"BMF\x03".to_vec();
        // an info block stating one byte more than it has, as the icon font's does
        b.push(1);
        b.extend(18u32.to_le_bytes());
        b.extend([0; 14]);
        b.extend(b"ab\0");
        let mut ch = vec![];
        for v in [
            119u32.to_le_bytes().to_vec(),
            [544u16, 674, 54, 43]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect(),
            [3i16, 41, 59]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect(),
            vec![0, 15],
        ] {
            ch.extend(v)
        }
        b.push(4);
        b.extend((ch.len() as u32).to_le_bytes());
        b.extend(&ch);
        b.push(5);
        b.extend(10u32.to_le_bytes());
        b.extend(119u32.to_le_bytes());
        b.extend(111u32.to_le_bytes());
        b.extend((-3i16).to_le_bytes());
        let (g, k) = bmfont(&b).unwrap();
        let w = &g[&'w'];
        assert_eq!(
            (w.src, w.off, w.adv),
            ([544.0, 674.0, 54.0, 43.0], (3.0, 41.0), 59.0)
        );
        assert_eq!(k[&('w', 'o')], -3.0);
    }

    #[test]
    fn text_steps() {
        assert_eq!(
            steps(TEXT),
            ["wel", "welcome", "welcome to", "welcome to osu!"]
        );
        assert_eq!(steps("hi"), ["hi"; 4]);
        assert_eq!(steps("a|b|c|d|e"), ["a", "ab", "abc", "abcde"]);
    }

    #[test]
    fn reloaded_words_slide_in_from_alternating_sides() {
        let s = steps(TEXT);
        let at = |t: f64| words(&s, t).collect::<Vec<_>>();
        assert!(at(199.0).is_empty());
        assert_eq!(
            at(1300.0)
                .iter()
                .map(|w| (w.side, w.line))
                .collect::<Vec<_>>(),
            [(1.0, -0.5), (-1.0, 0.5), (1.0, 0.0)]
        );
        for (i, start) in [(0, 200.0), (1, 700.0), (2, 900.0)] {
            assert!(
                (at(start)[i].left, at(start)[i].gone) == (1.0, 0.0)
                    && (at(1450.0)[i].left, at(1450.0)[i].gone) == (0.0, 1.0)
            );
        }
        assert_eq!(words(&steps(""), 1300.0).count(), 0);
    }

    /// Triangles Reloaded's words: hollow, from off screen, and once there on the screen between the bars but for part of a letter, still moving.
    #[test]
    fn reloaded_text_stays_on_the_screen() {
        let res = osm_assets::builtin();
        let Some(r) = Reloaded::new(&res.iter().collect::<Vec<_>>()) else {
            return eprintln!("skip: no assets");
        };
        for (w, h) in [(640, 480), (1366, 768), (860, 360), (600, 1200)] {
            let at = |t: f64| {
                let mut cv = Canvas::new(w, h, 0);
                for over in [false, true] {
                    r.draw(&mut cv, &steps(TEXT), t, (w, h), over)
                }
                cv
            };
            for (n, t) in [200.0, 700.0, 900.0].into_iter().enumerate() {
                let mut cv = at(t);
                cv.cmds.drain(..n);
                assert!(
                    cv.cmds.len() == 1 && cv.raster().iter().all(|&p| p == 0),
                    "{w}x{h}: {t}"
                );
            }
            let places = |t: f64| {
                at(t)
                    .cmds
                    .iter()
                    .map(|c| {
                        let Cmd::Sprite { img, cx, .. } = c else {
                            panic!()
                        };
                        assert!(
                            img.rgba
                                .chunks_exact(4)
                                .filter(|p| p[3] > 200 && p[0] > 200)
                                .count()
                                * 4
                                < (img.w * img.h) as usize
                        );
                        *cx
                    })
                    .collect::<Vec<_>>()
            };
            let (a, b) = (places(950.0), places(1050.0));
            // (the longest has no room to move on a 4:3 screen; "osu!" comes in from the right)
            assert!(
                b[0] >= a[0]
                    && (b[0] > a[0] || w * 3 == h * 4)
                    && b[1] < a[1]
                    && b[2] < a[2]
                    && a[2] > w as f32 / 2.0,
                "{w}x{h}: {a:?} {b:?}"
            );
            // "osu!" ends in the middle, upright, and stays there through the cut in closer
            // and the others go dark under it
            let tint = |t: f64| {
                let cv = at(t);
                let Cmd::Sprite { tint, .. } = &cv.cmds[0] else {
                    panic!()
                };
                tint[0]
            };
            assert!(
                tint(899.0) == 1.0 && tint(1000.0) < 1.0 && (tint(1400.0) - TEXT_DIM).abs() < 1e-3,
                "{w}x{h}"
            );
            let osu = |t: f64| {
                let cv = at(t);
                let Some(Cmd::Sprite { cx, cy, w, ang, .. }) = cv.cmds.last() else {
                    panic!()
                };
                (*cx, *cy, *w, *ang)
            };
            let (wide, close) = (osu(1205.0), osu(1449.0));
            assert!(
                (wide.0 - w as f32 / 2.0).abs() < 1.0
                    && close.0 == w as f32 / 2.0
                    && (wide.1, wide.3) == (close.1, 0.0)
                    && (close.2 / wide.2 - TEXT_CUT_ZOOM).abs() < 1e-3,
                "{w}x{h}: {wide:?} {close:?}"
            );
        }
    }

    /// Triangles Reloaded without lazer's files (1 x 1 px pictures).
    pub(crate) fn blank(r: Reloaded) -> Triangles {
        let img = || {
            Arc::new(Image {
                w: 1,
                h: 1,
                rgba: vec![0; 4],
            })
        };
        Triangles {
            font: img(),
            glyphs: HashMap::new(),
            kerning: HashMap::new(),
            icons: vec![],
            text: steps(TEXT),
            logo: [img(), img()],
            solid: img(),
            edges: vec![],
            glow: img(),
            tris: vec![],
            last_gen: None,
            rng: 1,
            voice: false,
            reloaded: Some(r),
            beats: vec![],
            late: 30.0,
            grid: None,
            last_burst: None,
        }
    }

    /// Two rings of strokes (r 40 and 30) and a dot's outline in the middle (r 10): the band between the rings and the dot are filled,
    /// the outside and the space between the inner ring and the dot are not.
    #[test]
    fn solid_mask_fills_every_other_region() {
        let n = 100;
        let rgba = (0..n * n)
            .flat_map(|i| {
                let r = (((i % n) as f32 - 50.0).powi(2) + ((i / n) as f32 - 50.0).powi(2)).sqrt();
                [
                    0,
                    if [40.0, 30.0, 10.0].iter().any(|&s| (r - s).abs() < 1.5) {
                        255
                    } else {
                        0
                    },
                    0,
                    255,
                ]
            })
            .collect();
        let img = Image {
            w: n as u32,
            h: n as u32,
            rgba,
        };
        let m = solid_mask(&img, &img);
        let filled = |x: usize, y: usize| m.rgba[(y * n + x) * 4 + 1] == 255;
        assert!(!filled(0, 0) && filled(50, 15) && !filled(50, 30) && filled(50, 50));
        // a ring touching the picture's sides cuts the outside in two: both halves stay unfilled
        let rgba = (0..n * n)
            .flat_map(|i| {
                let r = (((i % n) as f32 - 49.5).powi(2) + ((i / n) as f32 - 49.5).powi(2)).sqrt();
                [0, if (r - 49.0).abs() < 1.5 { 255 } else { 0 }, 0, 255]
            })
            .collect();
        let m = solid_mask(
            &Image {
                w: n as u32,
                h: n as u32,
                rgba,
            },
            &Image {
                w: 0,
                h: 0,
                rgba: vec![],
            },
        );
        assert!(
            m.rgba[1] == 0
                && m.rgba[((n - 1) * n + n - 1) * 4 + 1] == 0
                && m.rgba[(50 * n + 50) * 4 + 1] == 255
        );
    }

    /// The glow follows the logo's shape: round a square one it is bright just outside a side's middle and just outside a corner, and
    /// gone deep inside it.
    #[test]
    fn depth_edges_are_the_corners() {
        let n = 800usize;
        // a square outline and a round one
        let rgba: Vec<u8> = (0..n * n)
            .flat_map(|i| {
                let (x, y) = ((i % n) as i32 / 4, (i / n) as i32 / 4);
                let (fx, fy) = ((i % n) as f32 / 4.0, (i / n) as f32 / 4.0);
                let square = (20..80).contains(&x)
                    && (20..80).contains(&y)
                    && !((24..76).contains(&x) && (24..76).contains(&y));
                let d = (fx - 140.0).hypot(fy - 140.0);
                [
                    7,
                    if square || (36.0..40.0).contains(&d) {
                        255
                    } else {
                        0
                    },
                    0,
                    255,
                ]
            })
            .collect();
        let img = Image {
            w: n as u32,
            h: n as u32,
            rgba,
        };
        let e = depth_edges(&img, &img, &solid_mask(&img, &img));
        assert_eq!(
            e.len(),
            4,
            "{:?}",
            e.iter().map(|e| (e.x, e.y)).collect::<Vec<_>>()
        );
        assert!(e.iter().all(|e| e.x < 0.0
            && e.y < 0.0
            && e.when.iter().all(|w| (w - 7.0 / 255.0).abs() < 1e-6)));
    }

    #[test]
    fn ring_glow_follows_the_shape() {
        let n = 100usize;
        // a square outline, 20..80
        let rgba = (0..n * n)
            .flat_map(|i| {
                let (x, y) = (i % n, i / n);
                let on = (20..80).contains(&x)
                    && (20..80).contains(&y)
                    && !((22..78).contains(&x) && (22..78).contains(&y));
                [0, if on { 255 } else { 0 }, 0, 255]
            })
            .collect();
        let img = Image {
            w: n as u32,
            h: n as u32,
            rgba,
        };
        let g = ring_glow(&solid_mask(&img, &img));
        // a point of the logo's picture (0..1) in the glow's
        // (its distance from the edge, 255 = out of reach, and whether it can show)
        let at = |x: f32, y: f32| {
            let p = |v: f32| (((v - 0.5) / GLOW_SPAN + 0.5) * g.w as f32) as usize;
            let i = (p(y) * g.w as usize + p(x)) * 4;
            (g.rgba[i], g.rgba[i + 1])
        };
        assert!(
            at(0.82, 0.5).0 < 100 && at(0.815, 0.815).0 < 100 && at(0.82, 0.5).1 == 255,
            "{:?} {:?}",
            at(0.82, 0.5),
            at(0.815, 0.815)
        );
        assert!(at(0.84, 0.5).0 > at(0.82, 0.5).0);
        assert!(at(0.5, 0.5).1 == 0);
    }

    #[test]
    fn scene_changes_land_on_the_beat() {
        let res = osm_assets::builtin();
        let Some(r) = Reloaded::new(&res.iter().collect::<Vec<_>>()) else {
            return eprintln!("skip: no assets");
        };
        let mut tr = blank(r);
        // 500 ms beats from 0; the song started 1000 ms in
        let p = osm_beatmap::TimingPoint {
            time: 0.0,
            beat_length: 500.0,
            meter: 4,
            sample_set: 0,
            sample_index: 0,
            volume: 100,
            uninherited: true,
            effects: 0,
        };
        tr.sync_to_beats(&[p.clone()], 1000.0, &[]);
        assert!(tr
            .beats
            .windows(2)
            .all(|k| k[0].0 < k[1].0 && k[0].1 < k[1].1));
        // every cut sits where a beat (or half beat) is heard
        assert_eq!(tr.beats.len(), 12);
        for &(w, k) in &tr.beats[1..tr.beats.len() - 1] {
            assert!(
                ((1000.0 + w - 30.0) / 125.0).fract().abs() < 1e-6,
                "{k} -> {w}"
            );
            assert!((tr.on_beat(w) - k).abs() < 1e-6)
        }
        // with a difficulty's hit objects (every 110 ms from 7) every cut is on one of them, the nearest to its own time
        let objects: Vec<f64> = (0..60).map(|k| 1007.0 + k as f64 * 110.0).collect();
        tr.sync_to_beats(&[p.clone()], 1000.0, &objects);
        assert_eq!(tr.beats.len(), 11);
        for &(w, k) in &tr.beats[1..10] {
            assert!(
                objects.iter().any(|o| (o - 1000.0 + 30.0 - w).abs() < 1e-6),
                "{k} -> {w}"
            )
        }
        // (an object on the beat can win over a nearer one: up to half a beat further)
        // the whole logo on the last object that leaves it half its time (430 ms) before the drop, the scenes before it as much later
        let last = objects
            .iter()
            .map(|o| o - 1000.0 + 30.0)
            .filter(|&w| w <= 2510.0)
            .fold(0.0, f64::max);
        assert!(
            (tr.beats[9].0 - last).abs() <= 250.0 && tr.beats[9].0 > LOGO_START + 100.0,
            "{:?}",
            tr.beats
        );
        for &(w, k) in &tr.beats[5..10] {
            assert!(
                (w - (k + last - LOGO_START)).abs() <= 55.0 + 250.0,
                "{k} -> {w}"
            )
        }
        // too few of them: the beats again
        tr.sync_to_beats(&[p.clone()], 1000.0, &objects[..5]);
        assert!(
            tr.beats[1..11]
                .iter()
                .all(|k| ((1000.0 + k.0 - 30.0) / 125.0).fract().abs() < 1e-6),
            "{:?}",
            tr.beats
        );
        // a fast song (400 BPM): the scenes from the cut in closer on change every second beat
        tr.sync_to_beats(
            &[osm_beatmap::TimingPoint {
                beat_length: 150.0,
                ..p.clone()
            }],
            1000.0,
            &[],
        );
        assert!(
            tr.beats[6..11]
                .windows(2)
                .all(|k| (k[1].0 - k[0].0 - 300.0).abs() < 1e-6),
            "{:?}",
            tr.beats
        );
        // the hard cuts (the last five) and the three words are on whole beats when there are enough: 270 ms beats
        tr.sync_to_beats(
            &[osm_beatmap::TimingPoint {
                beat_length: 270.0,
                ..p.clone()
            }],
            1000.0,
            &[],
        );
        assert!(
            (tr.beats[3].0 - tr.beats[1].0 - 270.0).abs() < 1e-6
                && (tr.beats[4].0 - tr.beats[3].0 - 270.0).abs() < 1e-6,
            "{:?}",
            tr.beats
        );
        for &(w, k) in tr.beats[6..11]
            .iter()
            .chain([&tr.beats[1], &tr.beats[3], &tr.beats[4]])
        {
            assert!(
                ((1000.0 + w - 30.0) / 270.0 + 1e-9).fract().abs() < 1e-6,
                "{k} -> {w}"
            )
        }
        assert_eq!(tr.on_beat(tr.reveal_ms() + 5.0), tr.reveal_ms() + 5.0);
        // the song heard 50 ms later than assumed: the cuts come 50 ms later too
        let (w, k) = tr.beats[5];
        tr.late = 80.0;
        assert!((tr.on_beat(w + 50.0) - k).abs() < 1e-6);
        // the triangles: a burst when a quarter-beat line is crossed, none in between
        tr.late = 30.0;
        let (line, step) = tr.grid.unwrap();
        let at = (0..)
            .map(|n| line + n as f64 * step)
            .find(|&w| (TRIANGLES_START + 20.0..1400.0).contains(&tr.on_beat(w)))
            .unwrap();
        tr.update(at + 1.0);
        let n = tr.tris.len();
        tr.update(at + step / 2.0);
        assert!(n >= 1 && tr.tris.len() == n);
        tr.update(at + step + 1.0);
        assert_eq!(tr.tris.len(), 2 * n);
    }

    /// Triangles Reloaded after its text: the logo's top left, bottom right, its middle, then all of it.
    #[test]
    fn reloaded_logo_close_ups() {
        let res = osm_assets::builtin();
        let Some(r) = Reloaded::new(&res.iter().collect::<Vec<_>>()) else {
            return eprintln!("skip: no assets");
        };
        let tr = blank(r);
        // the screen's centre from the logo's, and its progress
        let at = |t: f64| {
            let mut cv = Canvas::new(1366, 768, 0);
            tr.draw(&mut cv, t, (1366, 768));
            // (the face's: drawn last, its back outline trails it)
            let Some(Cmd::Reveal {
                cx, cy, progress, ..
            }) = cv.cmds.last()
            else {
                panic!("{t}")
            };
            (683.0 - cx, 384.0 - cy, *progress)
        };
        let shots = [1450.0, 1650.0, 1850.0, LOGO_START].map(at);
        assert!(shots[0].0 < 0.0 && shots[0].1 < 0.0);
        assert!(shots[1].0 > 0.0 && shots[1].1 > 0.0);
        // it stays in place in each (only its turn moves)
        assert!(at(1640.0).0 == shots[0].0 && at(1840.0).0 == shots[1].0);
        assert_eq!((shots[2].0, shots[2].1), (0.0, 0.0));
        assert_eq!((shots[3].0, shots[3].1), (0.0, 0.0));
        // it comes down slowly, then drops to a bit less than the cookie's size, upright
        assert_eq!(reloaded_size(HUGE.0), (HUGE.1[0], LOGO_PITCHES[0][0]));
        assert!(
            reloaded_size(LOGO_START - 1.0).0 > HUGE.1[1]
                && reloaded_size(LOGO_START) == (LOGO_SIZES[0], LOGO_PITCHES[1][0])
        );
        assert_eq!(
            reloaded_size(LAND_MS - DROP_MS),
            (LOGO_SIZES[1], LOGO_PITCHES[1][1])
        );
        let (size, tilt) = reloaded_size(LAND_MS);
        assert!(tilt == 0.0 && (size - LOGO_SIZES[2] * bounce(0.0)).abs() < 0.01);
        assert!((1850..LAND_MS as i32)
            .map(|t| (reloaded_size(t as f64), reloaded_size(t as f64 + 1.0)))
            .all(|(a, b)| b.0 < a.0 && b.1 < a.1));
        // white as it drops, the cookie's size and all white as that takes over
        assert_eq!(arrival(LAND_MS - DROP_MS).2, 0.0);
        let (k, ang, a) = arrival(LAND_MS);
        assert!((k - bounce(0.0)).abs() < 1e-4 && ang == 0.0 && a == 1.0);
        assert!(
            bounce(0.0) < 0.9
                && (0..400).all(|t| bounce(t as f64) <= bounce(t as f64 + 1.0))
                && bounce(BOUNCE_MS) == 1.0
                && bounce(FLASH_MS) == 1.0
        );
        // the lines fill evenly from the first close-up on, through the cuts, all drawn only as the whole logo's scene ends (its drop, 2940)
        assert!(shots[0].2 == 0.0 && (1451..2940).all(|t| at(t as f64).2 > at(t as f64 - 1.0).2));
        assert!(
            (at(2195.0).2 - 0.5).abs() < 0.001
                && (at(LOGO_START).2 - at(LOGO_START - 1.0).2).abs() < 0.002
        );
        assert!(
            at(2939.0).2 < 1.0
                && [2940.0, LAND_MS - 1.0]
                    .iter()
                    .all(|&t| (at(t).2 - 1.0).abs() < 0.0001)
        );
    }

    /// An add-on's font: each glyph of the text placed within the 100 px line, its ink where it says.
    #[test]
    fn ttf_in_bmfont_terms() {
        let Some(ttf) = osm_assets::builtin()
            .iter()
            .find_map(|r| r.bytes("Aller").map(<[u8]>::to_vec))
        else {
            return eprintln!("skip: no assets");
        };
        let (img, (g, _)) = ttf_glyphs(&ttf, "to osu!").unwrap();
        assert_eq!(g.len(), 6);
        for (c, g) in g.iter().filter(|g| *g.0 != ' ') {
            assert!(
                g.off.1 >= 0.0 && g.off.1 + g.src[3] <= 100.5 && g.adv > 0.0,
                "{c}"
            );
            let alpha =
                |x: f32, y: f32| img.rgba[(y as usize * img.w as usize + x as usize) * 4 + 3];
            assert!(
                (0..g.src[2] as usize * g.src[3] as usize).any(|i| alpha(
                    g.src[0] + (i % g.src[2] as usize) as f32,
                    (i / g.src[2] as usize) as f32
                ) > 200),
                "{c}"
            );
        }
        assert!(ttf_glyphs(b"not a font", "x").is_none());
        assert!(
            ttf_glyphs(&ttf, " \u{1200}").is_none(),
            "none of the text's letters"
        );
    }

    #[test]
    fn background_pinch_eases_away_and_keeps_the_screen_covered() {
        assert_eq!(bg_pinch(0.0), PINCH);
        assert!(
            bg_pinch(0.1 * PINCH_MS) < bg_pinch(0.05 * PINCH_MS)
                && bg_pinch(REVEAL_MS) > 0.0
                && bg_pinch(PINCH_MS) == 0.0
        );
        let img = Arc::new(Image {
            w: 2,
            h: 2,
            rgba: vec![255; 16],
        });
        let mut cv = Canvas::new(160, 90, 0);
        draw_pinched(
            &mut cv,
            &img,
            (80.0, 45.0, 160.0, 90.0),
            [1.0; 3],
            1.0,
            PINCH,
        );
        for c in &cv.cmds {
            let Cmd::Sprite { uv, .. } = c else { panic!() };
            assert!(uv.iter().all(|u| (-1e-4..=1.0001).contains(u)), "{uv:?}");
        }
        // the middle tile shows more of the image than its share of the screen (shrunk), a corner tile less (stretched)
        let span = |i: usize| {
            let Cmd::Sprite { uv, w, .. } = &cv.cmds[i] else {
                panic!()
            };
            (uv[2] - uv[0]) / w
        };
        assert!(span(13 * 48 + 24) > 1.0 / 160.0 && span(0) < 1.0 / 160.0);
    }

    #[test]
    fn wave_is_a_bigger_brighter_beat_shockwave() {
        assert_eq!(wave(0.0), Some((1.0, WAVE_ALPHA)));
        assert!(wave(500.0)
            .is_some_and(|(k, a)| (k - 1.525).abs() < 1e-4 && (a - WAVE_ALPHA / 2.0).abs() < 1e-4));
        assert!(wave(1000.0).is_none() && WAVE_ALPHA > 0.1);
    }

    #[test]
    fn splash_opens_the_screen() {
        let img = Arc::new(splash((320, 180)));
        let open = |t: f64| {
            let mut cv = Canvas::new(320, 180, 0x123456);
            draw_splash(&mut cv, &img, t);
            cv.raster()
                .iter()
                .filter(|&&p| p & 0xFFFFFF == 0x123456)
                .count() as f32
                / (320.0 * 180.0)
        };
        // black around the logo all through its drop
        assert!([0.0, 60.0, DROP_MS - 0.01].iter().all(|&t| open(t) == 0.0));
        // then open from where it hits, to all of it
        let seen = [0.0, 0.25, 0.7, 0.9, 0.999, 1.0].map(|k| open(DROP_MS + k * REVEAL_MS));
        // (at first only about the cookie's disc, under the cookie: 61 px wide here)
        let disc = std::f32::consts::PI * 61.0f32.powi(2) / (320.0 * 180.0);
        assert!(
            seen.windows(2).all(|s| s[0] <= s[1])
                && seen[0] < disc * 1.1
                && (0.3..0.999).contains(&seen[1]),
            "{seen:?} {disc}"
        );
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
            let img = splash((w, h));
            let n = img.w as usize;
            let at = |r: f32| {
                img.rgba
                    [(n / 2 * n + n / 2 + (r / (w as f32).hypot(h as f32) * n as f32) as usize) * 4]
            };
            let r = LOGO_SIZES[2] / 2.0 * bounce(0.0) * h as f32 / 768.0;
            assert!(at(r * 0.95) == 255 && at(r * 1.1) < 255, "{w}x{h}");
        }
        // it opens from the cookie's edge as it hits (with the wave), not before
        let at = |t: f64| {
            let mut cv = Canvas::new(320, 180, 0xFFFFFF);
            draw_splash(&mut cv, &img, t);
            cv.raster()
        };
        // its edge a little soft as it starts, much softer later
        let edge = |t: f64| {
            let px = at(t);
            (0..160)
                .filter(|&x| (8..248).contains(&(px[90 * 320 + 160 + x] & 0xFF)))
                .count()
        };
        let after = |k: f64| edge(DROP_MS + k * REVEAL_MS);
        assert!(
            after(0.001) > 0 && after(0.001) * 2 < after(0.1),
            "{} {}",
            after(0.001),
            after(0.1)
        );
        assert!(at(DROP_MS)[90 * 320 + 160 + 70] & 0xFF < 8);
        let px = at(DROP_MS + 0.05 * REVEAL_MS);
        assert!(px[90 * 320 + 160 + 70] & 0xFF > 40 && px[0] & 0xFF == 0);
    }

    #[test]
    fn flash_fades_out() {
        assert_eq!(flash_alpha(0.0), 1.0);
        assert!((flash_alpha(500.0) - 0.25).abs() < 1e-6);
        assert_eq!(flash_alpha(FLASH_MS), 0.0);
    }
}
