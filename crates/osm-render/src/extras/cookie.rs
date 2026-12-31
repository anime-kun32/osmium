//! osmium's own: the cookie (the osu! logo) with something moving inside it (`osmium.logo.animate` in add-ons; the built-in one is
//! osu!(lazer)'s floating triangles, or on osmium's own logo light moving over its facets). The logo is one flat image, so its face (what the white ring encloses) is told apart from what
//! lies on it (the ring, the text): the logo is drawn as ever, then the animation cut to the face, then the ring and text again.
use super::addons::{self, LogoDraw, LogoFrame};
use crate::{
    draw::{Canvas, Cmd},
    menu::Track,
    skinned::{sprite, Sp},
};
use osm_assets::Image;
use std::sync::Arc;

/// The width of the square animations draw in: the logo in osu!(lazer)'s units (its 960 px texture is shown 480 wide; the triangles' count,
/// size and speed follow from it).
pub const SIZE: f32 = 480.0;
/// That disc as a share of the image's width (stable's cookie: its edge is 0.471 from the centre).
const DISC: f32 = 0.942;
/// How far the animation reaches under the ring past the face's edge, as a share of the image's width.
const MARGIN: f32 = 0.006;
/// The animation runs at most this often (ms): at thousands of frames per second its steps are far below a pixel.
const STEP: f64 = 4.0;

type P = (f32, f32);

/// A logo taken apart.
pub struct Face {
    /// what lies on the face, and the shadow it casts there (apart: white and black in one image would mix to a grey edge when filtered)
    front: Sp,
    shade: Sp,
    /// the whole logo but for its face, see-through there, and the face alone
    shell: Sp,
    plain: Sp,
    /// the face's outline (convex), in shares of the image's width from its centre, and the largest circle inside it
    hull: Vec<P>,
    inner: f32,
    /// the base, light and dark colours of the triangles (0..255)
    colours: [[f32; 3]; 3],
    osmium: bool,
}

impl Face {
    /// None: the logo has no face a light ring closes in (an add-on's own drawing), so nothing can move inside it.
    pub(crate) fn of(logo: &Sp) -> Option<Face> {
        let img = &logo.img;
        let (w, h) = (img.w as usize, img.h as usize);
        let px: Vec<[u8; 4]> = img.rgba.as_chunks::<4>().0.to_vec();
        let light = |p: &[u8; 4]| p[0].min(p[1]).min(p[2]);
        // the areas that aren't white: (pixels, colour sums, reaches the outside)
        let mut label = vec![0u32; w * h];
        let mut areas: Vec<(usize, [u64; 3], bool)> = vec![];
        let mut stack = vec![];
        for start in 0..w * h {
            if label[start] != 0 || px[start][3] < 128 || light(&px[start]) >= 200 {
                continue;
            }
            let id = areas.len() as u32 + 1;
            let mut area = (0, [0; 3], false);
            label[start] = id;
            stack.push(start);
            while let Some(i) = stack.pop() {
                area.0 += 1;
                for k in 0..3 {
                    area.1[k] += px[i][k] as u64
                }
                let (x, y) = (i % w, i / w);
                if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
                    area.2 = true;
                    continue;
                }
                for j in [i - 1, i + 1, i - w, i + w] {
                    if px[j][3] < 128 {
                        area.2 = true
                    } else if label[j] == 0 && light(&px[j]) < 200 {
                        label[j] = id;
                        stack.push(j)
                    }
                }
            }
            areas.push(area);
        }
        // the face is the largest one, plus those in its colour (inside the letters)
        let mean = |a: &(usize, [u64; 3], bool)| a.1.map(|s| s as f32 / a.0 as f32);
        let face = areas
            .iter()
            .max_by_key(|a| a.0)
            .filter(|a| !a.2 && a.0 > w * h / 10)?;
        let base = mean(face);
        let is_face: Vec<bool> = std::iter::once(false)
            .chain(areas.iter().map(|a| {
                !a.2 && mean(a)
                    .iter()
                    .zip(base)
                    .map(|(m, b)| (m - b).powi(2))
                    .sum::<f32>()
                    < 60f32.powi(2)
            }))
            .collect();
        let on_face = |i: usize| is_face[label[i] as usize];

        // its outline: the farthest pixel in each direction, a little further out
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        let outline: Vec<P> = (0..128)
            .map(|i| {
                let (s, c) = (std::f32::consts::TAU * i as f32 / 128.0).sin_cos();
                let far = (0..w.min(h) / 2)
                    .rev()
                    .find(|&r| {
                        on_face((cy + s * r as f32) as usize * w + (cx + c * r as f32) as usize)
                    })
                    .unwrap_or(0);
                let r = (far as f32 + 1.0) / w as f32 + MARGIN;
                (c * r, s * r)
            })
            .collect();
        let hull = convex_hull(outline);
        let inner = edges(&hull)
            .map(|(a, b)| cross(a, b, (0.0, 0.0)) / (b.0 - a.0).hypot(b.1 - a.1))
            .fold(f32::MAX, f32::min);

        // how much of each pixel lies on the face: white over its colours, 1 for anything else (the ring, a decoration)
        let near = {
            let m: Vec<f32> = (0..w * h).map(|i| on_face(i) as u8 as f32).collect();
            box_blur(&m, w, h, 3)
        };
        // (a pixel of an edge, next to white: as far as it is from the darkest one around it, the face there, to white)
        let around = |i: usize, r: usize| {
            let (x, y) = (i % w, i / w);
            (y.saturating_sub(r)..(y + r + 1).min(h)).flat_map(move |y| {
                (x.saturating_sub(r)..(x + r + 1).min(w)).map(move |x| y * w + x)
            })
        };
        let cover: Vec<f32> = (0..w * h)
            .map(|i| {
                if near[i] <= 1e-4 {
                    return (px[i][3] >= 128) as u8 as f32;
                }
                let l = light(&px[i]);
                if l >= 250 {
                    return 1.0;
                }
                if !around(i, 1).any(|j| light(&px[j]) >= 235) {
                    return 0.0;
                }
                let face = around(i, 2).map(|j| light(&px[j])).min().unwrap_or(l) as f32;
                (l as f32 - face) / (255.0 - face)
            })
            .collect();
        // the shadow it casts on the face, as the logo's has it (at 1080 px: 4 px down, blurred by 4)
        let k = w as f32 / 1080.0;
        let shade = (0..3).fold(cover.clone(), |m, _| {
            box_blur(&m, w, h, (4.0 * k).round().max(1.0) as usize)
        });
        let down = (4.0 * k).round() as usize;
        // (see-through pixels keep the logo's colour: the texture filter blends it into the edge)
        let (mut rgba, mut shell, mut dark) =
            (img.rgba.clone(), img.rgba.clone(), vec![0u8; w * h * 4]);
        for p in rgba.as_chunks_mut::<4>().0 {
            p[3] = 0
        }
        let mut plain = rgba.clone();
        for y in 0..h {
            // only over the face (and 2 px more): the rest of the logo is there already
            let at = (y as f32 + 0.5 - cy) / w as f32;
            let Some((x0, x1)) = [-2.0, 0.0, 2.0]
                .iter()
                .filter_map(|d| span(&hull, at + d / w as f32))
                .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
            else {
                continue;
            };
            for x in ((x0 * w as f32 + cx) as usize).saturating_sub(2)
                ..((x1 * w as f32 + cx) as usize + 3).min(w)
            {
                let i = y * w + x;
                rgba[i * 4..][..4].copy_from_slice(&if near[i] > 1e-4 {
                    plain[i * 4 + 3] = ((1.0 - cover[i]) * px[i][3] as f32).round() as u8;
                    dark[i * 4 + 3] =
                        (0.266 * shade[i.saturating_sub(down * w)] * 255.0).round() as u8;
                    [255, 255, 255, (cover[i] * 255.0).round() as u8]
                } else {
                    px[i]
                });
                shell[i * 4..][..4].copy_from_slice(&rgba[i * 4..][..4]);
            }
        }
        // lazer's own pink on the osu! cookie; another logo keeps its colour, the triangles as much lighter / darker as lazer's
        let replaced = ["menu-osu", "menu-osu@2x"]
            .into_iter()
            .any(osm_assets::has_override);
        let colours = if replaced {
            [
                base,
                base.map(|c| (c + 22.0).min(255.0)),
                base.map(|c| (c - 12.0).max(0.0)),
            ]
        } else {
            [
                [233.0, 103.0, 161.0],
                [255.0, 125.0, 183.0],
                [222.0, 91.0, 149.0],
            ]
        };
        let part = |rgba| Sp {
            img: Arc::new(Image {
                w: img.w,
                h: img.h,
                rgba,
            }),
            scale: logo.scale,
        };
        Some(Face {
            front: part(rgba),
            shade: part(dark),
            shell: part(shell),
            plain: part(plain),
            hull,
            inner,
            colours,
            osmium: addons::osmium_logo(),
        })
    }

    /// What an animation drew (`SIZE` units), in shares of the image's width from its centre, its shapes cut to the face.
    fn cut(&self, cmds: Vec<Cmd>) -> Vec<Cmd> {
        let k = DISC / SIZE;
        let to = |(x, y): P| ((x - SIZE / 2.0) * k, (y - SIZE / 2.0) * k);
        cmds.into_iter()
            .filter_map(|c| match c {
                Cmd::Tris {
                    pts,
                    rgb,
                    alpha,
                    additive,
                } => {
                    let pts: Vec<P> = pts
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .flat_map(|t| self.cut_triangle(t.map(to)))
                        .collect();
                    (!pts.is_empty()).then_some(Cmd::Tris {
                        pts,
                        rgb,
                        alpha,
                        additive,
                    })
                }
                Cmd::Sprite {
                    img,
                    cx,
                    cy,
                    w,
                    h,
                    ang,
                    uv,
                    tint,
                    alpha,
                    additive,
                } => {
                    let (cx, cy) = to((cx, cy));
                    Some(Cmd::Sprite {
                        img,
                        cx,
                        cy,
                        w: w * k,
                        h: h * k,
                        ang,
                        uv,
                        tint,
                        alpha,
                        additive,
                    })
                }
                _ => None,
            })
            .collect()
    }

    fn cut_triangle(&self, t: [P; 3]) -> Vec<P> {
        if t.iter().all(|p| p.0.hypot(p.1) <= self.inner) {
            return t.to_vec();
        }
        let mut poly = t.to_vec();
        for (a, b) in edges(&self.hull) {
            if poly.iter().all(|&p| cross(a, b, p) >= 0.0) {
                continue;
            }
            poly = clip(&poly, a, b, true);
            if poly.is_empty() {
                return poly;
            }
        }
        (1..poly.len() - 1)
            .flat_map(|i| [poly[0], poly[i], poly[i + 1]])
            .collect()
    }
}

/// A logo's face, taken apart on first use (None: it has none).
pub type FaceCell = std::sync::OnceLock<Option<Face>>;

/// The logo's animation as a screen runs it.
#[derive(Default)]
pub struct Floating {
    cmds: Option<Vec<Cmd>>,
    /// when it last ran, and the beat it was at
    last: Option<f64>,
    beat: i64,
    /// where the mouse is (`SIZE` units) while it is over the logo
    mouse: Option<P>,
    /// where the cursor was on screen, and whether it has moved since the animation last heard
    cursor: Option<P>,
    moved: bool,
}

impl Floating {
    /// The mouse is over the logo, `d` from its centre, which is drawn at scale `k` (unit x mult) and turn `ang`. None: it isn't.
    /// `cursor`: where it is on screen (the logo's own pulsing moves the mouse over it without the cursor moving).
    pub(crate) fn hover(&mut self, logo: &Sp, d: Option<P>, k: f32, ang: f32, cursor: P) {
        self.moved |= self.cursor.replace(cursor).is_some_and(|c| c != cursor);
        let (s, c) = ang.sin_cos();
        let k = SIZE / DISC / (k * logo.img.w as f32 / logo.scale as f32);
        self.mouse = d.map(|(x, y)| {
            (
                SIZE / 2.0 + (x * c + y * s) * k,
                SIZE / 2.0 + (y * c - x * s) * k,
            )
        });
    }

    /// Each frame at `now` (ms), with the music playing (its map and song time), if any, and the alpha the logo is drawn at.
    pub(crate) fn update(
        &mut self,
        logo: &Sp,
        face: &FaceCell,
        now: f64,
        music: Option<(&Track, f64)>,
        alpha: f32,
    ) {
        // (a screen's first step is long enough for an animation that doesn't draw every time to draw: it has nothing from before)
        let dt = self.last.map_or(16.0, |t| (now - t).clamp(0.0, 100.0));
        if self.cmds.is_some() && dt < STEP {
            return;
        }
        self.last = Some(now);
        let before = self.cmds.take();
        if !addons::logo_animated() {
            return;
        }
        let Some(face) = face.get_or_init(|| Face::of(logo)) else {
            return;
        };
        // without music (or its timing) a beat every second, at no level
        let clock = music.and_then(|(t, song)| crate::menu::audio_clock(&t.bm, t.offset, song));
        let beat = clock.map_or((now / 1000.0) as i64, |c| c.sync_beat);
        let new = std::mem::replace(&mut self.beat, beat) != beat && beat >= 0;
        let level = |ms: f64| {
            music.map_or(0.0, |(t, song)| {
                let (l, r) = crate::menu::levels(&t.music, song - ms);
                l.max(r)
            })
        };
        // (lazer reads the beat's level 60 ms ahead of it; beats, kiai and levels are the game's own, as for the logo's pulse)
        let frame = LogoFrame {
            size: SIZE,
            dt,
            beat: new,
            beat_level: if new { level(60.0) } else { 0.0 },
            level: level(0.0),
            playing: music.is_some(),
            kiai: music
                .zip(clock)
                .and_then(|((t, _), c)| {
                    crate::menu::active_points(&t.bm, c.time)
                        .map(|(_, k)| t.bm.timing_points[k].effects & 1 != 0)
                })
                .unwrap_or(false),
            alpha,
            mouse: self.mouse,
            mouse_moved: std::mem::take(&mut self.moved),
            osmium: face.osmium,
            colours: face.colours,
        };
        self.cmds = addons::logo_frame(&frame).map(|d| match d {
            LogoDraw::New(c) => face.cut(c),
            LogoDraw::Same => before.unwrap_or_default(),
        });
    }

    /// Over the logo just drawn with these values (`sprite`'s): the animation, then what lies on the face.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        cv: &mut Canvas,
        face: &FaceCell,
        cx: f32,
        cy: f32,
        unit: f32,
        mult: f32,
        ang: f32,
        alpha: f32,
    ) {
        let (Some(cmds), Some(Some(face)), true) = (&self.cmds, face.get(), alpha > 0.0) else {
            return;
        };
        place(cv, cmds, face, cx, cy, unit, mult, ang, alpha);
        for part in [&face.shade, &face.front] {
            sprite(
                cv,
                part,
                cx,
                cy,
                unit,
                mult,
                ang,
                (255, 255, 255),
                alpha,
                false,
            )
        }
    }

    /// A copy of the logo fading over it, with the animation in it. False: nothing is animated, the copy is the logo's.
    /// Faded as one piece, as stable fades its copy of the image (`Cmd::Hold`): its layers faded one by one would show through each other.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_copy(
        &self,
        cv: &mut Canvas,
        face: &FaceCell,
        cx: f32,
        cy: f32,
        unit: f32,
        mult: f32,
        ang: f32,
        alpha: f32,
        additive: bool,
    ) -> bool {
        let (Some(cmds), Some(Some(face))) = (&self.cmds, face.get()) else {
            return false;
        };
        if alpha <= 0.0 {
            return true;
        }
        let group = additive || alpha < 1.0;
        if group {
            cv.cmds.push(Cmd::Hold { additive })
        }
        sprite(
            cv,
            &face.plain,
            cx,
            cy,
            unit,
            mult,
            ang,
            (255, 255, 255),
            1.0,
            false,
        );
        place(cv, cmds, face, cx, cy, unit, mult, ang, 1.0);
        for part in [&face.shade, &face.shell] {
            sprite(
                cv,
                part,
                cx,
                cy,
                unit,
                mult,
                ang,
                (255, 255, 255),
                1.0,
                false,
            )
        }
        if group {
            cv.cmds.push(Cmd::Merge { alpha, additive })
        }
        true
    }
}

/// What the animation drew (`Face::cut`), where the logo is drawn with these values (`sprite`'s).
#[allow(clippy::too_many_arguments)]
fn place(
    cv: &mut Canvas,
    cmds: &[Cmd],
    face: &Face,
    cx: f32,
    cy: f32,
    unit: f32,
    mult: f32,
    ang: f32,
    alpha: f32,
) {
    let k = unit * mult / face.front.scale as f32 * face.front.img.w as f32;
    let (s, c) = ang.sin_cos();
    let to = |(x, y): P| (cx + (x * c - y * s) * k, cy + (x * s + y * c) * k);
    cv.cmds.extend(cmds.iter().filter_map(|cmd| {
        Some(match cmd {
            Cmd::Tris {
                pts,
                rgb,
                alpha: a,
                additive: add,
            } => Cmd::Tris {
                pts: pts.iter().map(|&p| to(p)).collect(),
                rgb: *rgb,
                alpha: a * alpha,
                additive: *add,
            },
            Cmd::Sprite {
                img,
                cx,
                cy,
                w,
                h,
                ang: turn,
                uv,
                tint,
                alpha: a,
                additive: add,
            } => {
                let (cx, cy) = to((*cx, *cy));
                Cmd::Sprite {
                    img: img.clone(),
                    cx,
                    cy,
                    w: w * k,
                    h: h * k,
                    ang: turn + ang,
                    uv: *uv,
                    tint: *tint,
                    alpha: a * alpha,
                    additive: *add,
                }
            }
            _ => return None,
        })
    }));
}

/// > 0: `p` is on the inner side of the edge a -> b of a hull that runs clockwise on screen.
fn cross(a: P, b: P, p: P) -> f32 {
    (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
}

fn edges(hull: &[P]) -> impl Iterator<Item = (P, P)> + '_ {
    hull.iter()
        .copied()
        .zip(hull.iter().copied().cycle().skip(1))
}

/// The part of the convex `poly` on the inner side of a -> b (`cross` > 0), or on its outer side.
fn clip(poly: &[P], a: P, b: P, inner: bool) -> Vec<P> {
    let side = |p: P| {
        if inner {
            cross(a, b, p)
        } else {
            -cross(a, b, p)
        }
    };
    let mut out = vec![];
    for (&p, &q) in poly.iter().zip(poly.iter().cycle().skip(1)) {
        let (dp, dq) = (side(p), side(q));
        if dp >= 0.0 {
            out.push(p)
        }
        if (dp >= 0.0) != (dq >= 0.0) {
            let f = dp / (dp - dq);
            out.push((p.0 + (q.0 - p.0) * f, p.1 + (q.1 - p.1) * f))
        }
    }
    out
}

fn convex_hull(mut pts: Vec<P>) -> Vec<P> {
    pts.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let half = |it: &mut dyn Iterator<Item = P>| {
        let mut h: Vec<P> = vec![];
        for p in it {
            while h.len() >= 2 && cross(h[h.len() - 2], h[h.len() - 1], p) <= 0.0 {
                h.pop();
            }
            h.push(p);
        }
        h.pop();
        h
    };
    let mut hull = half(&mut pts.iter().copied());
    hull.extend(half(&mut pts.iter().rev().copied()));
    hull
}

/// The hull's extent at height `y`.
fn span(hull: &[P], y: f32) -> Option<(f32, f32)> {
    edges(hull)
        .filter(|(a, b)| (a.1 <= y) != (b.1 <= y))
        .map(|(a, b)| a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1))
        .fold(None, |s, x| {
            Some(s.map_or((x, x), |(l, r): (f32, f32)| (l.min(x), r.max(x))))
        })
}

/// Averaged over (2r + 1)² pixels, the edges repeated.
fn box_blur(m: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let n = (2 * r + 1) as f32;
    let mut across = vec![0f32; m.len()];
    for (o, row) in across.chunks_exact_mut(w).zip(m.chunks_exact(w)) {
        let mut sum: f32 = row[0] * r as f32 + row[..=r].iter().sum::<f32>();
        for x in 0..w {
            o[x] = sum / n;
            sum += row[(x + r + 1).min(w - 1)] - row[x.saturating_sub(r)]
        }
    }
    let row = |y: usize| &across[y * w..][..w];
    let mut sum: Vec<f32> = row(0).iter().map(|v| v * r as f32).collect();
    for y in 0..=r {
        for (s, v) in sum.iter_mut().zip(row(y)) {
            *s += v
        }
    }
    let mut out = vec![0f32; m.len()];
    for y in 0..h {
        for (x, o) in out[y * w..][..w].iter_mut().enumerate() {
            *o = sum[x] / n
        }
        let (add, sub) = (row((y + r + 1).min(h - 1)), row(y.saturating_sub(r)));
        for ((s, a), b) in sum.iter_mut().zip(add).zip(sub) {
            *s += a - b
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// osmium's own logo comes apart into a face and the ring and text; light moves over its facets; on any other logo the built-in
    /// triangles move, cut to the face, and an add-on's
    /// `osmium.logo.animate` replaces them; a logo without a ring has nothing to move in.
    #[test]
    fn triangles_float_inside_the_logo() {
        let _turn = addons::TEST_TURN.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join("osm_addons_logo");
        let _ = std::fs::remove_dir_all(&root);
        addons::load(&root, &|_| None);
        let logo = Sp {
            img: Arc::new(
                osm_assets::decode_png(include_bytes!("../../assets/osmium-logo/menu-osu.png"))
                    .unwrap(),
            ),
            scale: 1,
        };
        let corners = |f: &Floating| {
            f.cmds
                .as_ref()
                .unwrap()
                .iter()
                .flat_map(|c| match c {
                    Cmd::Tris { pts, .. } => pts.clone(),
                    _ => vec![],
                })
                .collect::<Vec<_>>()
        };
        let cell = FaceCell::new();
        let mut f = Floating::default();
        f.update(&logo, &cell, 0.0, None, 1.0);
        assert!(cell.get().unwrap().as_ref().unwrap().osmium);
        let lit = corners(&f);
        assert!(!lit.is_empty(), "the facets draw at once");
        f.update(&logo, &cell, 8.0, None, 1.0);
        assert_eq!(corners(&f), lit, "what returned false stays on");
        f.update(&logo, &cell, 1000.0, None, 1.0);
        assert_ne!(corners(&f), lit);

        // where add-ons see the mouse, on a logo drawn at twice its size and a quarter turned
        let mut f = Floating::default();
        let mouse = (0.0, -0.3 * 540.0 * 2.0);
        f.hover(&logo, Some(mouse), 2.0, std::f32::consts::FRAC_PI_2, mouse);
        assert!(
            f.mouse
                .is_some_and(|m| (m.0 - SIZE / 2.0 + 0.3 / DISC * SIZE).abs() < 0.1
                    && (m.1 - SIZE / 2.0).abs() < 0.1),
            "{:?}",
            f.mouse
        );

        // the same logo as another add-on's: the triangles
        let cell = FaceCell::new();
        let _ = cell.set(Face::of(&logo).map(|f| Face { osmium: false, ..f }));
        let mut f = Floating::default();
        f.update(&logo, &cell, 0.0, None, 1.0);
        let face = cell.get().unwrap().as_ref().expect("a face");
        let front = |x: f32, y: f32| {
            face.front.img.rgba[((y * 540.0) as usize * 540 + (x * 540.0) as usize) * 4 + 3]
        };
        let top = face.hull.iter().map(|p| p.1).fold(0.0, f32::min);
        assert_eq!(
            (front(0.5, 0.25), front(0.5, 0.502 + top), front(0.01, 0.01)),
            (0, 255, 0),
            "the face, the ring at its edge, outside"
        );
        let start = corners(&f);
        assert!(start.len() > 200, "{}", start.len());
        assert!(
            start
                .iter()
                .all(|&p| edges(&face.hull).all(|(a, b)| cross(a, b, p) > -1e-4)),
            "cut to the face"
        );
        f.update(&logo, &cell, 2.0, None, 1.0);
        assert_eq!(corners(&f), start, "not again within 4 ms");
        f.update(&logo, &cell, 50.0, None, 1.0);
        assert_ne!(corners(&f), start);

        // where the ring's copy ends its colour doesn't: no dark line through the filter
        let y = ((0.5 + top) * 540.0) as usize - 4;
        assert_eq!(
            face.front.img.rgba[(y * 540 + 270) * 4..][..4],
            [255, 255, 255, 0]
        );

        // the face under the text's edges: see-through white, its shadow in an image of its own, or the filter makes a grey line there
        assert!(
            face.front
                .img
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[3] == 0 || p[0] > 200),
            "dark in the ring and text"
        );

        // another logo under the same triangles: all of them change colour
        let tint = |f: &Floating| {
            f.cmds
                .as_ref()
                .unwrap()
                .iter()
                .filter_map(|c| match c {
                    Cmd::Tris { rgb, .. } => Some(rgb[0]),
                    _ => None,
                })
                .fold((255f32, 0f32), |(a, b), r| (a.min(r), b.max(r)))
        };
        assert!(tint(&f).1 < 150.0);
        let pink = FaceCell::new();
        let _ = pink.set(Face::of(&logo).map(|f| Face {
            colours: [
                [233.0, 103.0, 161.0],
                [255.0, 125.0, 183.0],
                [222.0, 91.0, 149.0],
            ],
            osmium: false,
            ..f
        }));
        f.update(&logo, &pink, 60.0, None, 1.0);
        assert!(tint(&f).0 > 215.0, "{:?}", tint(&f));

        // an add-on's own, over the built-in one
        std::fs::create_dir_all(root.join("mine")).unwrap();
        std::fs::write(root.join("mine/main.lua"), "osmium.logo.animate(function(l) osmium.draw.triangle(l.size / 2, 200, 200, 260, 260, 260, l.light) end)").unwrap();
        addons::load(&root, &|k| (k == "Addon.mine").then(|| "1".into()));
        f.update(&logo, &cell, 100.0, None, 1.0);
        assert_eq!(corners(&f).len(), 3);
        // the option off: an add-on's own still runs, without one the logo is still
        addons::set_logo_animation(false);
        f.update(&logo, &cell, 150.0, None, 1.0);
        assert_eq!(corners(&f).len(), 3);
        addons::load(&root, &|_| Some("0".into()));
        f.update(&logo, &cell, 200.0, None, 1.0);
        assert!(f.cmds.is_none());
        addons::set_logo_animation(true);
        f.update(&logo, &cell, 250.0, None, 1.0);
        assert!(
            f.cmds.is_some()
                && addons::listing()
                    .iter()
                    .all(|l| l.name != "Animated cookie")
        );
        // the copy that fades over the logo has the animation too, between the face and the ring
        let mut cv = Canvas::new(64, 64, 0);
        addons::set_logo_animation(true);
        f.update(&logo, &cell, 300.0, None, 1.0);
        assert!(f.draw_copy(&mut cv, &cell, 32.0, 32.0, 1.0, 0.1, 0.0, 0.5, false));
        let kinds: String = cv
            .cmds
            .iter()
            .map(|c| match c {
                Cmd::Sprite { .. } => 's',
                Cmd::Tris { .. } => 't',
                Cmd::Hold { .. } => 'h',
                Cmd::Merge { .. } => 'm',
                _ => '?',
            })
            .collect();
        // (as one group: the still face, the animation, the text's shadow and the ring with the text)
        assert!(
            kinds.starts_with("hst") && kinds.ends_with("tssm"),
            "{kinds}"
        );
        // drawing in the logo leaves a play ranked
        addons::reset_altered();
        addons::play_start(addons::PlayInfo::default(), true);
        f.update(&logo, &cell, 400.0, None, 1.0);
        assert!(!addons::altered());
        let plain = Sp {
            img: Arc::new(Image {
                w: 64,
                h: 64,
                rgba: [200, 40, 90, 255].repeat(64 * 64),
            }),
            scale: 1,
        };
        assert!(Face::of(&plain).is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The logo's fading copy with an animation in it fades as one piece, as stable's copy of the image does: over white at half
    /// strength each pixel is halfway between the copy at full strength and white, its text included (layer over layer, lazer's
    /// triangles and the colour behind them stacked up, and osmium's see-through lights let the face through); as light (kiai),
    /// half the copy's light is added.
    #[test]
    fn fading_copy_fades_as_one() {
        let _turn = addons::TEST_TURN.lock().unwrap_or_else(|e| e.into_inner());
        addons::load(&std::env::temp_dir().join("osm_addons_copy"), &|_| None);
        let logo = Sp {
            img: Arc::new(
                osm_assets::decode_png(include_bytes!("../../assets/osmium-logo/menu-osu.png"))
                    .unwrap(),
            ),
            scale: 1,
        };
        let channels = |p: u32| [p >> 16 & 255, p >> 8 & 255, p & 255].map(|c| c as f32);
        for osmium in [false, true] {
            let cell = FaceCell::new();
            let _ = cell.set(Face::of(&logo).map(|f| Face {
                colours: [
                    [233.0, 103.0, 161.0],
                    [255.0, 125.0, 183.0],
                    [222.0, 91.0, 149.0],
                ],
                osmium,
                ..f
            }));
            let mut f = Floating::default();
            f.update(&logo, &cell, 0.0, None, 1.0);
            let shot = |alpha: f32, additive: bool, clear: u32| {
                let mut cv = Canvas::new(200, 200, clear);
                assert!(f.draw_copy(&mut cv, &cell, 100.0, 100.0, 1.0, 0.37, 0.0, alpha, additive));
                cv.raster()
            };
            let (full, faded, alone, light) = (
                shot(1.0, false, 0xffffff),
                shot(0.5, false, 0xffffff),
                shot(1.0, false, 0),
                shot(0.5, true, 0x404040),
            );
            assert!(alone.iter().filter(|&&p| p != 0).count() > 10000);
            for i in 0..200 * 200 {
                let (a, b, c, d) = (
                    channels(full[i]),
                    channels(faded[i]),
                    channels(alone[i]),
                    channels(light[i]),
                );
                for k in 0..3 {
                    assert!(
                        (b[k] - (a[k] + 255.0) / 2.0).abs() <= 1.0,
                        "osmium {osmium}, pixel {i}: {b:?} is not halfway from {a:?} to white"
                    );
                    assert!(
                        (d[k] - (64.0 + c[k] / 2.0).min(255.0)).abs() <= 1.0,
                        "osmium {osmium}, pixel {i}: {d:?} is not half of {c:?} over grey"
                    );
                }
            }
        }
    }
}
