//! Draw list: the renderers record what stable would submit to GL (textured quads, flat triangles, slider bodies) and a backend executes it:
//! `Canvas::raster` on the CPU (headless frames, video, tests) or `gpu::Gpu` on OpenGL ES 2.0 (feature `window`).
//! Blending follows stable's two modes: normal = SrcAlpha/OneMinusSrcAlpha, additive = SrcAlpha/One, straight-alpha textures.
use crate::skinned::{over, texel};
use crate::slider_body::{self, Rgba, TEX_W};
use osm_assets::Image;
use std::sync::Arc;

#[derive(Clone)]
pub enum Cmd {
    /// `img` as a `w` x `h` px quad centred at (cx, cy), rotated `ang` rad (clockwise on screen), showing the image region `uv` = [u0, v0, u1, v1] (0..1; u1 < u0 mirrors).
    Sprite {
        img: Arc<Image>,
        cx: f32,
        cy: f32,
        w: f32,
        h: f32,
        ang: f32,
        uv: [f32; 4],
        tint: [f32; 3],
        alpha: f32,
        additive: bool,
    },
    /// A beatmap video frame as a `w` x `h` px quad centred at (cx, cy), drawn like an unrotated, non-additive sprite of the frame in RGB.
    Video {
        frame: Arc<crate::video::Frame>,
        cx: f32,
        cy: f32,
        w: f32,
        h: f32,
        tint: [f32; 3],
        alpha: f32,
    },
    /// Flat-colour triangles in screen px (3 points each), colour 0..255.
    Tris {
        pts: Vec<(f32, f32)>,
        rgb: [f32; 3],
        alpha: f32,
        additive: bool,
    },
    /// Slider body: path + radius in screen px, the 128x1 gradient, composited at `alpha` with colour `tint` (0..1); `additive` for the kiai flash copy.
    Body {
        path: Vec<(f32, f32)>,
        radius: f32,
        tex: Box<[Rgba; TEX_W]>,
        alpha: f32,
        tint: [f32; 3],
        additive: bool,
    },
    /// Everything drawn so far, re-drawn through stable's `sh_Bloom_fs`: 13 taps `mag` (texture units) apart averaged in
    /// squared space, alpha `alpha` (SrcAlpha / OneMinusSrcAlpha over the original, SrcAlpha / One when `additive`), red channel + `redtint`.
    Bloom {
        mag: f32,
        alpha: f32,
        redtint: f32,
        additive: bool,
    },
    /// Scissor the commands that follow to [x0, y0, x1, y1] screen px (`None`: no clip), like stable's 4:3 storyboard managers.
    Clip(Option<[f32; 4]>),
    /// Everything drawn so far colour-dodged by the flat colour `rgb` (0..255) scaled by `alpha` (as an image editor's layer fill):
    /// each channel divided by 1 − that, so lights get brighter and more saturated and black stays black (osmium's Triangles Reloaded flash).
    Dodge { rgb: [f32; 3], alpha: f32 },
    /// Starts a group that fades as one piece: what follows, up to its `Merge`, is drawn at full strength and then faded as a whole
    /// (an animated logo's fading copy: its layers one by one would show through each other). `additive`: the group is light added
    /// to the frame, drawn over black meanwhile. Groups don't nest.
    Hold { additive: bool },
    /// Ends `Hold`'s group: the frame is what it was before the group, with the group over it at `alpha` (`additive`: plus the
    /// group's light x `alpha`).
    Merge { alpha: f32, additive: bool },
    /// Everything drawn so far blurred in place, within the clip: a Gaussian of standard deviation σ px (osmium's video export intro card, NXUI's panels; 0: none).
    /// `.1`: its light × this (1: as it is; NXUI's darkened backdrop, at no extra cost on the GPU).
    Blur(f32, f32),
    /// Everything drawn so far set aside for `Warp` (`clear`: and the frame cleared to black) (NXUI's turned screen behind Options).
    Keep { clear: bool },
    /// The frame `Keep` set aside, redrawn in perspective onto `quad`'s screen corners (top-left, top-right, bottom-right,
    /// bottom-left of the frame), over what's drawn since. `fade`: (alpha at the frame's bottom, share of its height it fades out over
    /// going up; NXUI's reflection), else opaque.
    Warp {
        quad: [(f32, f32); 4],
        fade: Option<(f32, f32)>,
    },
    /// osmium's hit object brightness past 100 %: sprites from here on give out `k` times their light (`gpu`'s boost shader, into its
    /// half-float target); `Boost(1.0)` ends it. The CPU raster ignores it.
    Boost(f32),
    /// `img` as a `w` x `h` px quad centred at (cx, cy), shown where its (filtered) red channel is below `progress`, in colour `tint`
    /// at its green channel's alpha x `alpha` (osu!(lazer)'s logo animation shader; osmium's Triangles intro). `soft`: fading in over
    /// this much progress (0: at once). `quad`: drawn in perspective onto these screen corners instead (top-left, top-right,
    /// bottom-right, bottom-left of the image), whatever the centre, size and angle say.
    Reveal {
        img: Arc<Image>,
        cx: f32,
        cy: f32,
        w: f32,
        h: f32,
        /// rad, clockwise on screen
        ang: f32,
        progress: f32,
        soft: f32,
        tint: [f32; 3],
        alpha: f32,
        quad: Option<[(f32, f32); 4]>,
    },
}

/// The perspective map taking the unit square's (s, t) to `q`'s corners (top-left, top-right, bottom-right, bottom-left):
/// x = (a s + b t + c) / (g s + h t + 1), y = (d s + e t + f) / (same), as [a, b, c, d, e, f, g, h].
pub fn quad_map(q: [(f32, f32); 4]) -> [f32; 8] {
    let [(x0, y0), (x1, y1), (x2, y2), (x3, y3)] = q;
    let (dx1, dy1, dx2, dy2, sx, sy) = (
        x1 - x2,
        y1 - y2,
        x3 - x2,
        y3 - y2,
        x0 - x1 + x2 - x3,
        y0 - y1 + y2 - y3,
    );
    let den = dx1 * dy2 - dx2 * dy1;
    let (g, h) = if den == 0.0 {
        (0.0, 0.0)
    } else {
        ((sx * dy2 - dx2 * sy) / den, (dx1 * sy - sx * dy1) / den)
    };
    [
        x1 - x0 + g * x1,
        x3 - x0 + h * x3,
        x0,
        y1 - y0 + g * y1,
        y3 - y0 + h * y3,
        y0,
        g,
        h,
    ]
}

/// `quad_map`'s map backwards: the screen point (x, y) to the unit square's (s, t) (its adjugate).
pub fn quad_unmap(q: [(f32, f32); 4]) -> impl Fn(f32, f32) -> (f32, f32) {
    let [a, b, c, d, e, f, g, hh] = quad_map(q);
    let inv = [
        e - f * hh,
        c * hh - b,
        b * f - c * e,
        f * g - d,
        a - c * g,
        c * d - a * f,
        d * hh - e * g,
        b * g - a * hh,
        a * e - b * d,
    ];
    move |x, y| {
        let den = inv[6] * x + inv[7] * y + inv[8];
        (
            (inv[0] * x + inv[1] * y + inv[2]) / den,
            (inv[3] * x + inv[4] * y + inv[5]) / den,
        )
    }
}

/// A `w` x `h` 0xRRGGBB frame read between pixels at (x, y) px, edges clamped.
fn bilinear(buf: &[u32], (w, h): (usize, usize), x: f32, y: f32) -> u32 {
    let (x, y) = (x - 0.5, y - 0.5);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let at = |i: f32, j: f32| {
        buf[(j.clamp(0.0, h as f32 - 1.0) as usize) * w + i.clamp(0.0, w as f32 - 1.0) as usize]
    };
    let (p, q, r, s) = (
        at(x0, y0),
        at(x0 + 1.0, y0),
        at(x0, y0 + 1.0),
        at(x0 + 1.0, y0 + 1.0),
    );
    let ch = |sh: u32| {
        let c = |v: u32| (v >> sh & 255) as f32;
        let v = (c(p) * (1.0 - fx) + c(q) * fx) * (1.0 - fy) + (c(r) * (1.0 - fx) + c(s) * fx) * fy;
        (v.round() as u32) << sh
    };
    ch(16) | ch(8) | ch(0)
}

/// Where `quad_map`'s map puts (s, t).
pub fn quad_at(m: &[f32; 8], s: f32, t: f32) -> (f32, f32) {
    let d = m[6] * s + m[7] * t + 1.0;
    (
        (m[0] * s + m[1] * t + m[2]) / d,
        (m[3] * s + m[4] * t + m[5]) / d,
    )
}

/// A fade's step over a group (`Cmd::Hold` .. `Cmd::Merge`): the group fades as a whole, through its `Merge`. True: `c` is in a
/// group, its own alpha stays.
fn group_fade(c: &mut Cmd, held: &mut bool, a: f32) -> bool {
    match c {
        Cmd::Hold { .. } => *held = true,
        Cmd::Merge { alpha, .. } => {
            *held = false;
            *alpha *= a
        }
        _ => {}
    }
    *held
}

/// Multiply the alpha of everything drawn since command `from` (a sprite layer's alpha).
pub fn fade_from(cv: &mut Canvas, from: usize, a: f32) {
    let mut held = false;
    for c in &mut cv.cmds[from..] {
        if !group_fade(c, &mut held, a) {
            if let Cmd::Sprite { alpha, .. }
            | Cmd::Video { alpha, .. }
            | Cmd::Tris { alpha, .. }
            | Cmd::Body { alpha, .. }
            | Cmd::Reveal { alpha, .. }
            | Cmd::Dodge { alpha, .. } = c
            {
                *alpha *= a
            }
        }
    }
}

/// Sample `i` of `n` of a motion blur (each drawn over the earlier ones, from command `from`): the alphas that make the `n` samples
/// weigh the same and leave as much of what is under them as one would. Opaque: 1/(i + 1); a see-through layer needs less than its
/// alpha/(i + 1), or the samples add up to more than its alpha.
pub fn blur_sample_from(cv: &mut Canvas, from: usize, i: usize, n: usize) {
    let weigh = |a: f32| a / (n as f32 - a.clamp(0.0, 1.0) * (n - 1 - i) as f32);
    for c in &mut cv.cmds[from..] {
        match c {
            Cmd::Sprite {
                alpha,
                additive: false,
                ..
            }
            | Cmd::Tris {
                alpha,
                additive: false,
                ..
            }
            | Cmd::Reveal { alpha, .. } => *alpha = weigh(*alpha),
            Cmd::Sprite { alpha, .. }
            | Cmd::Video { alpha, .. }
            | Cmd::Tris { alpha, .. }
            | Cmd::Body { alpha, .. }
            | Cmd::Dodge { alpha, .. } => *alpha /= (i + 1) as f32,
            _ => {}
        }
    }
}

/// Move everything drawn since command `from` by (dx, dy) screen px (a sprite layer's position).
pub fn shift_from(cv: &mut Canvas, from: usize, (dx, dy): (f32, f32)) {
    for c in &mut cv.cmds[from..] {
        match c {
            Cmd::Reveal { cx, cy, quad, .. } => {
                *cx += dx;
                *cy += dy;
                for p in quad.iter_mut().flatten() {
                    p.0 += dx;
                    p.1 += dy
                }
            }
            Cmd::Sprite { cx, cy, .. } | Cmd::Video { cx, cy, .. } => {
                *cx += dx;
                *cy += dy
            }
            Cmd::Tris { pts, .. } | Cmd::Body { path: pts, .. } => {
                for p in pts {
                    p.0 += dx;
                    p.1 += dy
                }
            }
            Cmd::Clip(Some(r)) => {
                r[0] += dx;
                r[2] += dx;
                r[1] += dy;
                r[3] += dy
            }
            Cmd::Clip(None)
            | Cmd::Bloom { .. }
            | Cmd::Boost(_)
            | Cmd::Blur(..)
            | Cmd::Keep { .. }
            | Cmd::Warp { .. }
            | Cmd::Dodge { .. }
            | Cmd::Hold { .. }
            | Cmd::Merge { .. } => {}
        }
    }
}

/// Zoom the commands in `range` by `k` about `centre`, then move them by (dx, dy) screen px (a background layer's parallax).
pub fn zoom_shift(
    cv: &mut Canvas,
    range: impl std::slice::SliceIndex<[Cmd], Output = [Cmd]>,
    k: f32,
    centre: (f32, f32),
    (dx, dy): (f32, f32),
) {
    let p = |x: &mut f32, y: &mut f32| {
        *x = centre.0 + (*x - centre.0) * k + dx;
        *y = centre.1 + (*y - centre.1) * k + dy
    };
    for c in &mut cv.cmds[range] {
        match c {
            Cmd::Reveal {
                cx, cy, w, h, quad, ..
            } => {
                p(cx, cy);
                *w *= k;
                *h *= k;
                for q in quad.iter_mut().flatten() {
                    p(&mut q.0, &mut q.1)
                }
            }
            Cmd::Sprite { cx, cy, w, h, .. } | Cmd::Video { cx, cy, w, h, .. } => {
                p(cx, cy);
                *w *= k;
                *h *= k
            }
            Cmd::Tris { pts, .. } => {
                for q in pts {
                    p(&mut q.0, &mut q.1)
                }
            }
            Cmd::Body { path, radius, .. } => {
                for q in path.iter_mut() {
                    p(&mut q.0, &mut q.1)
                }
                *radius *= k
            }
            Cmd::Clip(Some(r)) => {
                let [x0, y0, x1, y1] = r;
                p(x0, y0);
                p(x1, y1)
            }
            Cmd::Clip(None)
            | Cmd::Bloom { .. }
            | Cmd::Boost(_)
            | Cmd::Blur(..)
            | Cmd::Keep { .. }
            | Cmd::Warp { .. }
            | Cmd::Dodge { .. }
            | Cmd::Hold { .. }
            | Cmd::Merge { .. } => {}
        }
    }
}

/// Multiply the alpha of the commands `from .. to`.
pub fn fade_from_range(cv: &mut Canvas, from: usize, to: usize, a: f32) {
    let mut held = false;
    for c in &mut cv.cmds[from..to] {
        if !group_fade(c, &mut held, a) {
            if let Cmd::Sprite { alpha, .. }
            | Cmd::Video { alpha, .. }
            | Cmd::Tris { alpha, .. }
            | Cmd::Body { alpha, .. }
            | Cmd::Reveal { alpha, .. }
            | Cmd::Dodge { alpha, .. } = c
            {
                *alpha *= a
            }
        }
    }
}

/// `sh_Bloom_fs`'s tap offsets (the centre tap comes first).
pub const BLOOM_TAPS: [(f32, f32); 13] = [
    (0.0, 0.0),
    (-0.326212, -0.405805),
    (-0.840144, -0.073580),
    (-0.695914, 0.457137),
    (-0.203345, 0.620716),
    (0.962340, -0.194983),
    (0.473434, -0.480026),
    (0.519456, 0.767022),
    (0.185461, -0.893124),
    (0.507431, 0.064425),
    (0.896420, 0.412458),
    (-0.321940, -0.932615),
    (-0.791559, -0.597705),
];

#[derive(Clone)]
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    /// 0x00RRGGBB
    pub clear: u32,
    pub cmds: Vec<Cmd>,
    /// end of the playfield's commands: the storyboard Overlay layer goes here (above the hit objects, under the HUD)
    pub overlay: usize,
    /// index of the first cursor command, so overlays drawn later can go underneath it
    pub cursor: Option<usize>,
    /// where the Player's own layers start (after the ruleset, before the HUD): the in-game leaderboard goes here
    pub hud: Option<usize>,
    /// commands below this index are the background layer (`playbg`); a screen fading out on top of it goes right after
    pub under: usize,
    /// the background layer's song title (`playbg`) runs from here to `under`; before it, the background itself
    pub title: usize,
    /// the Player's combo-burst layer (kiai stars, cursor smoke, bursts): `playbg` moves it between the storyboard layers
    pub bursts: std::ops::Range<usize>,
    /// the title screen's cookie (with its buttons), for what goes between it and the rest of the menu
    pub cookie: std::ops::Range<usize>,
    /// the title screen's interface (its bars and what's on them, the music controls, user panel, tip), for NXUI's switch back to it
    pub ui: std::ops::Range<usize>,
    /// song select's bottom bar (first, if the skin has one) and all that's on it, for NXUI's mod selection to come from behind
    pub bar: Vec<std::ops::Range<usize>>,
    /// the screen's background image (menu, song select; None: not known), for NXUI's backdrop behind Options
    pub backdrop: Option<Arc<Image>>,
    /// the Player's metadata layer darkness (title, epilepsy warning): the storyboard dim, max the spinner cover
    pub metadata_dark: f32,
    /// the drawn cursor's history clock and its new button presses (press time, window px), for the game loop's cursor ripples
    pub presses: Option<(i32, Vec<(i32, (f32, f32))>)>,
    /// images to put on the GPU before this frame is drawn (a load's textures, so their first use does not upload mid-play)
    pub upload: Vec<Arc<Image>>,
    /// the sprites and flat shapes already turned into vertices (`gpu::prepare`, on the thread that presents the frame, so the GL thread
    /// only issues GL calls); None: the GL side does it
    pub prepared: Option<Prepared>,
    /// with HDR output: light past SDR white is cut off for this frame, each channel on its own, as without HDR (a white flash turns
    /// everything white instead of making bright colours brighter)
    pub sdr: bool,
}

/// A draw list's sprites and flat shapes as vertices (x, y, r, g, b, a, u, v each) in batches, and in their place the commands the GL
/// side handles itself (slider bodies, video, bloom, clipping, boost). Made for exactly `cmds` commands.
/// Also what the GL side must do first: copy newly placed images into their atlas pages (page, x, y, image), make own textures for a
/// load's images, and free the textures of images no longer in use (by `Arc` address).
#[derive(Clone, Default)]
pub struct Prepared {
    pub verts: Vec<f32>,
    pub ops: Vec<PrepOp>,
    pub cmds: usize,
    pub place: Vec<(usize, u32, u32, Arc<Image>)>,
    pub preload: Vec<Arc<Image>>,
    pub freed: Vec<usize>,
}

impl Prepared {
    /// A frame replaced before it was drawn: its GL work (placements, preloads, frees) goes ahead of this frame's.
    pub fn take_work_of(&mut self, old: &mut Prepared) {
        old.freed.append(&mut self.freed);
        std::mem::swap(&mut self.freed, &mut old.freed);
        old.place.append(&mut self.place);
        std::mem::swap(&mut self.place, &mut old.place);
        old.preload.append(&mut self.preload);
        std::mem::swap(&mut self.preload, &mut old.preload);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PrepOp {
    Quads {
        tex: TexRef,
        additive: bool,
        first: i32,
        count: i32,
    },
    Cmd(usize),
}

/// The texture a batch is drawn from: the 1x1 white one (flat shapes), an atlas page, or an image's own (its `Arc` address, and a
/// command drawing it).
#[derive(Clone, Copy, Debug)]
pub enum TexRef {
    White,
    Page(usize),
    Own { key: usize, cmd: usize },
}

impl PartialEq for TexRef {
    /// the same texture (an own one by its image, whichever command)
    fn eq(&self, o: &Self) -> bool {
        match (self, o) {
            (TexRef::White, TexRef::White) => true,
            (TexRef::Page(a), TexRef::Page(b)) => a == b,
            (TexRef::Own { key: a, .. }, TexRef::Own { key: b, .. }) => a == b,
            _ => false,
        }
    }
}

impl Canvas {
    pub fn new(w: usize, h: usize, clear: u32) -> Self {
        Self {
            w,
            h,
            clear,
            cmds: vec![],
            overlay: 0,
            cursor: None,
            hud: None,
            under: 0,
            title: 0,
            bursts: 0..0,
            cookie: 0..0,
            ui: 0..0,
            bar: vec![],
            backdrop: None,
            metadata_dark: 0.0,
            presses: None,
            upload: vec![],
            prepared: None,
            sdr: false,
        }
    }

    /// Axis-aligned rectangle (top-left x0, y0) of flat colour.
    pub fn rect(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        rgb: [f32; 3],
        alpha: f32,
        additive: bool,
    ) {
        self.cmds.push(Cmd::Tris {
            pts: vec![(x0, y0), (x1, y0), (x1, y1), (x0, y0), (x1, y1), (x0, y1)],
            rgb,
            alpha,
            additive,
        })
    }

    /// Execute the draw list on the CPU.
    pub fn raster(&self) -> Vec<u32> {
        let (w, h) = (self.w, self.h);
        let mut buf = vec![self.clear; w * h];
        // clip rect (sprites / triangles only: storyboards clip nothing else)
        let mut clip = [0.0, 0.0, w as f32, h as f32];
        // back-to-back bloom passes read the same frame
        let (mut prev_bloom, mut bloom_src) = (false, vec![]);
        // the frame as a group (`Cmd::Hold`) found it
        let mut held = vec![];
        // the frame `Cmd::Keep` set aside
        let mut kept = vec![0; w * h];
        for c in &self.cmds {
            let capture = !std::mem::replace(&mut prev_bloom, matches!(c, Cmd::Bloom { .. }));
            match c {
                Cmd::Clip(r) => clip = r.unwrap_or([0.0, 0.0, w as f32, h as f32]),
                Cmd::Boost(_) => {}
                // only inside the clip (a panel's blurred backdrop), reading the frame around it
                Cmd::Blur(s, light) => {
                    let mut b = buf.clone();
                    blur(&mut b, (w, h), *s);
                    if *light < 1.0 {
                        for p in &mut b {
                            let ch =
                                |sh: u32| (((*p >> sh & 255) as f32 * light).round() as u32) << sh;
                            *p = ch(16) | ch(8) | ch(0)
                        }
                    }
                    let [x0, y0, x1, y1] = clip.map(|v| v.round().max(0.0) as usize);
                    for y in y0..y1.min(h) {
                        let (a, z) = (y * w + x0.min(w), y * w + x1.min(w));
                        if a < z {
                            buf[a..z].copy_from_slice(&b[a..z])
                        }
                    }
                }
                Cmd::Keep { clear } => {
                    kept = buf.clone();
                    if *clear {
                        buf.fill(0)
                    }
                }
                Cmd::Warp { quad: q, fade } => {
                    let src = &kept;
                    let inv = quad_unmap(*q);
                    for y in 0..h {
                        for x in 0..w {
                            let (s, t) = inv(x as f32 + 0.5, y as f32 + 0.5);
                            if !(0.0..1.0).contains(&s) || !(0.0..1.0).contains(&t) {
                                continue;
                            }
                            let p = bilinear(src, (w, h), s * w as f32, t * h as f32);
                            let a = warp_alpha(*fade, t);
                            let d = &mut buf[y * w + x];
                            if a >= 1.0 {
                                *d = p
                            } else if a > 0.0 {
                                *d = over(
                                    *d,
                                    [
                                        (p >> 16 & 255) as f32,
                                        (p >> 8 & 255) as f32,
                                        (p & 255) as f32,
                                    ],
                                    1.0,
                                    a,
                                )
                            }
                        }
                    }
                }
                Cmd::Hold { additive } => {
                    held = buf.clone();
                    if *additive {
                        buf.fill(0)
                    }
                }
                Cmd::Merge { alpha, additive } => {
                    for (d, s) in buf.iter_mut().zip(&held) {
                        let ch = |sh: u32| {
                            let (g, s) = ((*d >> sh & 255) as f32, (*s >> sh & 255) as f32);
                            ((if *additive {
                                s + g * alpha
                            } else {
                                s + (g - s) * alpha
                            })
                            .round()
                            .clamp(0.0, 255.0) as u32)
                                << sh
                        };
                        *d = ch(16) | ch(8) | ch(0);
                    }
                }
                Cmd::Dodge { rgb, alpha } => {
                    for d in &mut buf {
                        *d = dodge(*d, *rgb, *alpha)
                    }
                }
                Cmd::Reveal {
                    img,
                    progress,
                    soft,
                    tint,
                    alpha,
                    quad: Some(q),
                    ..
                } => {
                    // the map back from the screen to the image: the adjugate of `quad_map`'s matrix
                    let [a, b, c, d, e, f, g, hh] = quad_map(*q);
                    let inv = [
                        e - f * hh,
                        c * hh - b,
                        b * f - c * e,
                        f * g - d,
                        a - c * g,
                        c * d - a * f,
                        d * hh - e * g,
                        b * g - a * hh,
                        a * e - b * d,
                    ];
                    let (x0, x1) = q.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
                        (lo.min(p.0), hi.max(p.0))
                    });
                    let (y0, y1) = q.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
                        (lo.min(p.1), hi.max(p.1))
                    });
                    for y in (y0.floor().max(clip[1].max(0.0)) as usize)
                        ..(y1.ceil().min(clip[3].min(h as f32)) as usize)
                    {
                        for x in (x0.floor().max(clip[0].max(0.0)) as usize)
                            ..(x1.ceil().min(clip[2].min(w as f32)) as usize)
                        {
                            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                            let den = inv[6] * px + inv[7] * py + inv[8];
                            let (s, t) = (
                                (inv[0] * px + inv[1] * py + inv[2]) / den,
                                (inv[3] * px + inv[4] * py + inv[5]) / den,
                            );
                            if !(0.0..1.0).contains(&s) || !(0.0..1.0).contains(&t) {
                                continue;
                            }
                            let p = texel(img, s * img.w as f32, t * img.h as f32);
                            let k = ((progress - p[0] / 255.0) / soft.max(1e-5)).clamp(0.0, 1.0);
                            if k > 0.0 && p[1] > 0.0 {
                                buf[y * w + x] = over(
                                    buf[y * w + x],
                                    tint.map(|c| c * p[1]),
                                    p[1] / 255.0,
                                    *alpha * k * k * (3.0 - 2.0 * k),
                                )
                            }
                        }
                    }
                }
                Cmd::Reveal {
                    img,
                    cx,
                    cy,
                    w: qw,
                    h: qh,
                    ang,
                    progress,
                    soft,
                    tint,
                    alpha,
                    quad: None,
                } => {
                    let (sin, cos) = ang.sin_cos();
                    let (bw, bh) = (
                        qw * cos.abs() + qh * sin.abs(),
                        qw * sin.abs() + qh * cos.abs(),
                    );
                    for y in ((cy - bh / 2.0).floor().max(clip[1].max(0.0)) as usize)
                        ..((cy + bh / 2.0).ceil().min(clip[3].min(h as f32)) as usize)
                    {
                        for x in ((cx - bw / 2.0).floor().max(clip[0].max(0.0)) as usize)
                            ..((cx + bw / 2.0).ceil().min(clip[2].min(w as f32)) as usize)
                        {
                            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                            let (s, t) = (
                                (dx * cos + dy * sin) / qw + 0.5,
                                (dy * cos - dx * sin) / qh + 0.5,
                            );
                            if !(0.0..1.0).contains(&s) || !(0.0..1.0).contains(&t) {
                                continue;
                            }
                            let p = texel(img, s * img.w as f32, t * img.h as f32);
                            let k = ((progress - p[0] / 255.0) / soft.max(1e-5)).clamp(0.0, 1.0);
                            if k > 0.0 && p[1] > 0.0 {
                                buf[y * w + x] = over(
                                    buf[y * w + x],
                                    tint.map(|c| c * p[1]),
                                    p[1] / 255.0,
                                    *alpha * k * k * (3.0 - 2.0 * k),
                                )
                            }
                        }
                    }
                }
                Cmd::Sprite {
                    img,
                    cx,
                    cy,
                    w: qw,
                    h: qh,
                    ang,
                    uv,
                    tint,
                    alpha,
                    additive,
                } => sprite(
                    &mut buf,
                    (w, h),
                    clip,
                    img,
                    (*cx, *cy, *qw, *qh, *ang),
                    *uv,
                    *tint,
                    *alpha,
                    *additive,
                ),
                Cmd::Video {
                    frame,
                    cx,
                    cy,
                    w: qw,
                    h: qh,
                    tint,
                    alpha,
                } => sprite(
                    &mut buf,
                    (w, h),
                    clip,
                    &frame.to_rgba(),
                    (*cx, *cy, *qw, *qh, 0.0),
                    [0.0, 0.0, 1.0, 1.0],
                    *tint,
                    *alpha,
                    false,
                ),
                Cmd::Tris {
                    pts,
                    rgb,
                    alpha,
                    additive,
                } => {
                    for t in pts.as_chunks::<3>().0 {
                        let (a, b, cc) = (t[0], t[1], t[2]);
                        let e = |p: (f32, f32), q: (f32, f32), x: f32, y: f32| {
                            (q.0 - p.0) * (y - p.1) - (q.1 - p.1) * (x - p.0)
                        };
                        let area = e(a, b, cc.0, cc.1);
                        if area == 0.0 {
                            continue;
                        }
                        let (x0, x1) = (
                            a.0.min(b.0).min(cc.0).floor().max(clip[0].max(0.0)) as usize,
                            a.0.max(b.0).max(cc.0).ceil().min(clip[2].min(w as f32)) as usize,
                        );
                        let (y0, y1) = (
                            a.1.min(b.1).min(cc.1).floor().max(clip[1].max(0.0)) as usize,
                            a.1.max(b.1).max(cc.1).ceil().min(clip[3].min(h as f32)) as usize,
                        );
                        for y in y0..y1 {
                            for x in x0..x1 {
                                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                                let ws = [e(b, cc, px, py), e(cc, a, px, py), e(a, b, px, py)];
                                if !ws.iter().all(|&v| v * area >= 0.0) {
                                    continue;
                                }
                                let d = &mut buf[y * w + x];
                                *d = if *additive {
                                    add(*d, *rgb, *alpha)
                                } else {
                                    over(*d, *rgb, 1.0, *alpha)
                                };
                            }
                        }
                    }
                }
                Cmd::Bloom {
                    mag,
                    alpha,
                    redtint,
                    additive,
                } => {
                    // shortcut: nearest-texel taps (GL filters linearly); CPU only renders dev shots
                    if capture {
                        bloom_src = buf.clone()
                    }
                    let src = &bloom_src;
                    let ch = |p: u32, sh: u32| ((p >> sh) & 255) as f32 / 255.0;
                    for y in 0..h {
                        for x in 0..w {
                            let mut sum = [0f32; 3];
                            for (dx, dy) in BLOOM_TAPS {
                                let sx = (x as f32 + dx * mag * w as f32)
                                    .round()
                                    .clamp(0.0, w as f32 - 1.0)
                                    as usize;
                                let sy = (y as f32 + dy * mag * h as f32)
                                    .round()
                                    .clamp(0.0, h as f32 - 1.0)
                                    as usize;
                                let p = src[sy * w + sx];
                                for (c, sh) in [16, 8, 0].into_iter().enumerate() {
                                    sum[c] += ch(p, sh).powi(2)
                                }
                            }
                            let mut rgb = sum.map(|v| (v / 13.0).sqrt() * 255.0);
                            rgb[0] += redtint * 255.0;
                            let rgb = rgb.map(|v| v.min(255.0));
                            buf[y * w + x] = if *additive {
                                add(src[y * w + x], rgb, *alpha)
                            } else {
                                over(src[y * w + x], rgb, 1.0, *alpha)
                            };
                        }
                    }
                }
                Cmd::Body {
                    path,
                    radius: rad,
                    tex,
                    alpha,
                    tint,
                    additive,
                } => {
                    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                    for p in path {
                        x0 = x0.min(p.0);
                        y0 = y0.min(p.1);
                        x1 = x1.max(p.0);
                        y1 = y1.max(p.1)
                    }
                    for y in ((y0 - rad).floor().max(0.0) as usize)
                        ..((y1 + rad).ceil().min(h as f32) as usize)
                    {
                        for x in ((x0 - rad).floor().max(0.0) as usize)
                            ..((x1 + rad).ceil().min(w as f32) as usize)
                        {
                            if let Some(c) = slider_body::body_pixel(
                                tex,
                                path,
                                *rad,
                                (x as f32 + 0.5, y as f32 + 0.5),
                            ) {
                                // body texels are straight alpha (the target is drawn with SrcAlpha/OneMinusSrcAlpha), `over` wants premultiplied colour
                                let k = c[3] / 255.0;
                                let rgb =
                                    [c[0] * k * tint[0], c[1] * k * tint[1], c[2] * k * tint[2]];
                                buf[y * w + x] = if *additive {
                                    add(buf[y * w + x], rgb, *alpha)
                                } else {
                                    over(buf[y * w + x], rgb, k, *alpha)
                                };
                            }
                        }
                    }
                }
            }
        }
        buf
    }
}

/// `buf` blurred in place: a separable Gaussian, standard deviation `sigma` px (taps to 3σ, clamped at the edges).
fn blur(buf: &mut [u32], (w, h): (usize, usize), sigma: f32) {
    if sigma < 0.3 {
        return;
    }
    let r = (3.0 * sigma).ceil() as i64;
    let k: Vec<f32> = (-r..=r)
        .map(|i| (-0.5 * (i as f32 / sigma).powi(2)).exp())
        .collect();
    let sum: f32 = k.iter().sum();
    let pass = |src: &[u32], dst: &mut [u32], horizontal: bool| {
        for y in 0..h {
            for x in 0..w {
                let mut c = [0f32; 3];
                for (j, kv) in k.iter().enumerate() {
                    let d = j as i64 - r;
                    let (sx, sy) = if horizontal {
                        ((x as i64 + d).clamp(0, w as i64 - 1) as usize, y)
                    } else {
                        (x, (y as i64 + d).clamp(0, h as i64 - 1) as usize)
                    };
                    let p = src[sy * w + sx];
                    for (ch, sh) in c.iter_mut().zip([16, 8, 0]) {
                        *ch += ((p >> sh) & 255) as f32 * kv
                    }
                }
                let v = c.map(|v| (v / sum).round().clamp(0.0, 255.0) as u32);
                dst[y * w + x] = v[0] << 16 | v[1] << 8 | v[2];
            }
        }
    };
    let mut tmp = vec![0u32; buf.len()];
    pass(buf, &mut tmp, true);
    pass(&tmp, buf, false);
}

/// `Cmd::Warp`'s opacity at `t` (0 top .. 1 bottom of the kept frame).
pub fn warp_alpha(fade: Option<(f32, f32)>, t: f32) -> f32 {
    fade.map_or(1.0, |(a, share)| {
        a * ((t - (1.0 - share)) / share).clamp(0.0, 1.0)
    })
}

/// A textured quad (`q` = centre x, y, size, angle) onto `buf`.
#[allow(clippy::too_many_arguments)]
fn sprite(
    buf: &mut [u32],
    (w, h): (usize, usize),
    clip: [f32; 4],
    img: &Image,
    (cx, cy, qw, qh, ang): (f32, f32, f32, f32, f32),
    uv: [f32; 4],
    tint: [f32; 3],
    alpha: f32,
    additive: bool,
) {
    if alpha <= 0.0 || qw == 0.0 || qh == 0.0 {
        return;
    }
    let (sn, cs) = ang.sin_cos();
    // the turned quad's bounding box (half extents)
    let (ex, ey) = (
        (qw * cs).abs() / 2.0 + (qh * sn).abs() / 2.0,
        (qw * sn).abs() / 2.0 + (qh * cs).abs() / 2.0,
    );
    for y in ((cy - ey).floor().max(clip[1].max(0.0)) as usize)
        ..((cy + ey).ceil().min(clip[3].min(h as f32)) as usize)
    {
        for x in ((cx - ex).floor().max(clip[0].max(0.0)) as usize)
            ..((cx + ex).ceil().min(clip[2].min(w as f32)) as usize)
        {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let (s, t) = (
                (dx * cs + dy * sn) / qw + 0.5,
                (-dx * sn + dy * cs) / qh + 0.5,
            );
            if !(0.0..1.0).contains(&s) || !(0.0..1.0).contains(&t) {
                continue;
            }
            let (u, v) = (
                (uv[0] + (uv[2] - uv[0]) * s) * img.w as f32,
                (uv[1] + (uv[3] - uv[1]) * t) * img.h as f32,
            );
            let p = texel(img, u, v);
            if p[3] <= 0.0 {
                continue;
            }
            let rgb = [p[0] * tint[0], p[1] * tint[1], p[2] * tint[2]];
            let d = &mut buf[y * w + x];
            // shortcut: CPU additive multiplies the (already premultiplied) texel by its alpha once more (kept from the old blitter; GL does SrcAlpha/One once)
            *d = if additive {
                add(*d, rgb, alpha * p[3] / 255.0)
            } else {
                over(*d, rgb, p[3] / 255.0, alpha)
            };
        }
    }
}

/// dst += rgb * k
/// `d` colour-dodged by `rgb` (0..255) × `k`: each channel / (1 − that), white at most.
fn dodge(d: u32, rgb: [f32; 3], k: f32) -> u32 {
    let m = |sh: u32, c: f32| {
        let (b, g) = (((d >> sh) & 255) as f32, c / 255.0 * k);
        if g >= 1.0 {
            if b > 0.0 {
                255
            } else {
                0
            }
        } else {
            (b / (1.0 - g)).round().min(255.0) as u32
        }
    };
    m(16, rgb[0]) << 16 | m(8, rgb[1]) << 8 | m(0, rgb[2])
}

fn add(d: u32, rgb: [f32; 3], k: f32) -> u32 {
    let m = |sh: u32, v: f32| (((d >> sh) & 255) as f32 + v * k).round().clamp(0.0, 255.0) as u32;
    m(16, rgb[0]) << 16 | m(8, rgb[1]) << 8 | m(0, rgb[2])
}

#[cfg(test)]
mod tests {
    /// A see-through layer drawn as 8 blur samples leaves as much of the frame under it as drawn once.
    #[test]
    fn blur_samples_keep_a_layers_alpha() {
        let mut cv = Canvas::new(1, 1, 0);
        let mut under = 1.0;
        for i in 0..8 {
            let from = cv.cmds.len();
            cv.rect(0.0, 0.0, 1.0, 1.0, [1.0; 3], 0.5, false);
            blur_sample_from(&mut cv, from, i, 8);
            let Cmd::Tris { alpha, .. } = &cv.cmds[from] else {
                panic!()
            };
            under *= 1.0 - alpha;
        }
        assert!((under - 0.5f32).abs() < 1e-5, "{under}");
    }

    use super::*;

    #[test]
    fn tris_fill_either_winding_and_blend() {
        let mut c = Canvas::new(4, 4, 0);
        c.rect(1.0, 1.0, 3.0, 3.0, [255.0, 0.0, 0.0], 1.0, false);
        c.cmds.push(Cmd::Tris {
            pts: vec![(0.0, 0.0), (0.0, 1.0), (1.0, 0.0)],
            rgb: [0.0, 0.0, 255.0],
            alpha: 0.5,
            additive: true,
        });
        let b = c.raster();
        assert_eq!(b[5], 0xFF0000);
        assert_eq!(b[10], 0xFF0000);
        assert_eq!(b[0], 0x000080);
        assert_eq!(b[15], 0);
    }

    #[test]
    fn blur_spreads_and_keeps_the_light() {
        let mut c = Canvas::new(21, 21, 0);
        c.rect(10.0, 10.0, 11.0, 11.0, [255.0; 3], 1.0, false);
        let sharp = c.raster();
        c.cmds.push(Cmd::Blur(2.0, 1.0));
        let b = c.raster();
        let total = |v: &[u32]| v.iter().map(|p| p & 255).sum::<u32>();
        assert!(b[10 * 21 + 10] & 255 < 255 && b[10 * 21 + 12] & 255 > 0);
        // (rounding: within a few levels of the one bright pixel's light)
        assert!((total(&b) as i32 - total(&sharp) as i32).abs() < 40);
        // σ 0: nothing
        c.cmds.pop();
        c.cmds.push(Cmd::Blur(0.0, 1.0));
        assert_eq!(c.raster(), sharp);
    }

    /// A warp onto the frame's own corners leaves it as it was; onto its right half, squeezes it there over the frame as it was.
    #[test]
    fn warp_redraws_the_frame() {
        let mut c = Canvas::new(8, 4, 0);
        c.rect(0.0, 0.0, 4.0, 4.0, [255.0, 0.0, 0.0], 1.0, false);
        let flat = c.raster();
        c.cmds.extend([
            Cmd::Keep { clear: true },
            Cmd::Warp {
                quad: [(0.0, 0.0), (8.0, 0.0), (8.0, 4.0), (0.0, 4.0)],
                fade: None,
            },
        ]);
        assert_eq!(c.raster(), flat);
        c.cmds.truncate(1);
        c.cmds.push(Cmd::Keep { clear: false });
        c.rect(0.0, 0.0, 8.0, 4.0, [0.0; 3], 0.5, false);
        c.cmds.push(Cmd::Warp {
            quad: [(4.0, 0.0), (8.0, 0.0), (8.0, 4.0), (4.0, 4.0)],
            fade: None,
        });
        let b = c.raster();
        // left of the quad: what's drawn since the keep (the frame at half its light); the quad: the kept frame, not darkened
        assert_eq!(b[0] >> 16 & 255, 128);
        assert_eq!(b[4] >> 16 & 255, 255);
        assert_eq!(b[7], 0);
        // cleared: only what's drawn since shows outside the quad
        c.cmds[1] = Cmd::Keep { clear: true };
        assert_eq!(c.raster()[0], 0);
    }

    /// A clipped blur (NXUI's panels) leaves the frame outside the clip as it was.
    #[test]
    fn blur_stays_inside_the_clip() {
        let mut c = Canvas::new(21, 21, 0);
        c.rect(10.0, 10.0, 11.0, 11.0, [255.0; 3], 1.0, false);
        c.cmds.extend([
            Cmd::Clip(Some([0.0, 0.0, 11.0, 21.0])),
            Cmd::Blur(2.0, 1.0),
            Cmd::Clip(None),
        ]);
        let b = c.raster();
        assert!(b[10 * 21 + 9] & 255 > 0);
        assert_eq!(b[10 * 21 + 12], 0);
    }

    #[test]
    fn quad_map_hits_its_corners() {
        let q = [(10.0, 20.0), (110.0, 5.0), (140.0, 90.0), (0.0, 70.0)];
        let m = quad_map(q);
        for (p, (s, t)) in q
            .iter()
            .zip([(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)])
        {
            let (x, y) = quad_at(&m, s, t);
            assert!(
                (x - p.0).abs() < 1e-3 && (y - p.1).abs() < 1e-3,
                "{x} {y} {p:?}"
            );
        }
        // a 2 x 2 white picture on a lopsided quad fills it and nothing outside
        let img = Arc::new(Image {
            w: 2,
            h: 2,
            rgba: [0, 255, 0, 255].repeat(4),
        });
        let mut c = Canvas::new(150, 100, 0);
        c.cmds.push(Cmd::Reveal {
            img,
            cx: 0.0,
            cy: 0.0,
            w: 0.0,
            h: 0.0,
            ang: 0.0,
            progress: 1.0,
            soft: 0.0,
            tint: [1.0; 3],
            alpha: 1.0,
            quad: Some(q),
        });
        let px = c.raster();
        assert!(px[50 * 150 + 60] == 0xFFFFFF && px[5 * 150 + 20] == 0 && px[95 * 150 + 145] == 0);
    }

    #[test]
    fn dodge_brightens_by_its_strength() {
        // white at half strength doubles every channel (up to white); black stays black; none: unchanged
        assert_eq!(dodge(0x00_40_C0, [255.0; 3], 0.5), 0x00_80_FF);
        assert_eq!(dodge(0x00_40_C0, [255.0; 3], 1.0), 0x00_FF_FF);
        assert_eq!(dodge(0x00_40_C0, [255.0; 3], 0.0), 0x00_40_C0);
    }

    #[test]
    fn zoom_shift_moves_only_the_given_layer() {
        let img = Arc::new(Image {
            w: 1,
            h: 1,
            rgba: vec![0; 4],
        });
        let mut c = Canvas::new(200, 100, 0);
        c.cmds.push(Cmd::Sprite {
            img: img.clone(),
            cx: 150.0,
            cy: 50.0,
            w: 10.0,
            h: 10.0,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0; 3],
            alpha: 1.0,
            additive: false,
        });
        c.rect(0.0, 0.0, 10.0, 10.0, [0.0; 3], 1.0, false);
        zoom_shift(&mut c, ..1, 2.0, (100.0, 50.0), (-3.0, 1.0));
        let Cmd::Sprite { cx, cy, w, .. } = &c.cmds[0] else {
            panic!()
        };
        assert_eq!((*cx, *cy, *w), (197.0, 51.0, 20.0));
        let Cmd::Tris { pts, .. } = &c.cmds[1] else {
            panic!()
        };
        assert_eq!(pts[0], (0.0, 0.0));
    }

    #[test]
    fn sprite_uv_mirror() {
        let img = Arc::new(Image {
            w: 2,
            h: 1,
            rgba: vec![255, 0, 0, 255, 0, 255, 0, 255],
        });
        let mut c = Canvas::new(2, 1, 0);
        c.cmds.push(Cmd::Sprite {
            img,
            cx: 1.0,
            cy: 0.5,
            w: 2.0,
            h: 1.0,
            ang: 0.0,
            uv: [1.0, 0.0, 0.0, 1.0],
            tint: [1.0; 3],
            alpha: 1.0,
            additive: false,
        });
        assert_eq!(c.raster(), vec![0x00FF00, 0xFF0000]);
    }
}
