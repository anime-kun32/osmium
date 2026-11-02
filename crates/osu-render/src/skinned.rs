//! Skin-sprite renderer: draws the playfield with the real stable layout/sizes and the user's own skin art (or the
//! built-in defaults read from their install at runtime). Nothing from the game's assets is stored in this repo.
//! Layout: field = 512x384 * ratio, X centred, Y = (H - fieldH)/4*3 - 16*ratio (see NOTES "Playfield transform").
//! shortcuts: no snaking-in, no ticks/reverse arrows, no combo-burst/judgements, circles vanish at their time (no hit
//! fade-out), digit spacing/slider-ball frames/follow-circle scale unverified, per-pixel slider distance is O(path) slow.
use super::*;
use crate::{hitcircle, slider_body};
use osu_assets::{Image, SkinLookup};

pub struct Sprites { circle: Sp, overlay: Sp, approach: Sp, ball: Sp, follow: Sp, digits: Vec<Sp> }
struct Sp { img: Image, scale: u32 }

impl Sprites {
    pub fn load(skin: &SkinLookup) -> Option<Self> {
        let get = |n: &str| skin.find(n).map(|f| Sp { img: f.img, scale: f.scale });
        Some(Self {
            circle: get("hitcircle")?, overlay: get("hitcircleoverlay")?, approach: get("approachcircle")?,
            ball: get("sliderb0")?, follow: get("sliderfollowcircle")?,
            digits: (0..10).map(|d| get(&format!("default-{d}"))).collect::<Option<_>>()?,
        })
    }
}

/// Premultiplied bilinear sample of a straight-alpha RGBA image at texel coords (u, v).
fn texel(img: &Image, u: f32, v: f32) -> [f32; 4] {
    let (x, y) = ((u - 0.5).clamp(0.0, img.w as f32 - 1.0), (v - 0.5).clamp(0.0, img.h as f32 - 1.0));
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(img.w as usize - 1), (y0 + 1).min(img.h as usize - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let px = |xx: usize, yy: usize| { let p = &img.rgba[(yy * img.w as usize + xx) * 4..][..4]; let a = p[3] as f32 / 255.0; [p[0] as f32 * a, p[1] as f32 * a, p[2] as f32 * a, a * 255.0] };
    let (a, b, c, d) = (px(x0, y0), px(x1, y0), px(x0, y1), px(x1, y1));
    let mut o = [0.0; 4];
    for k in 0..4 { o[k] = (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy }
    o
}

/// Straight-alpha source-over of premultiplied colour `s` (0..255 scale) with extra opacity `a`.
fn over(dst: u32, rgb: [f32; 3], src_a: f32, a: f32) -> u32 {
    let k = src_a * a; // coverage 0..1
    let m = |sh: u32, s: f32| { let d = ((dst >> sh) & 255) as f32; (s * a + d * (1.0 - k)).round().clamp(0.0, 255.0) as u32 };
    m(16, rgb[0]) << 16 | m(8, rgb[1]) << 8 | m(0, rgb[2])
}

/// Draw `sp` centred at (cx, cy); `unit` = px per 128 logical sprite px (D/128), `mult` extra scale.
fn blit(buf: &mut [u32], w: usize, h: usize, sp: &Sp, cx: f32, cy: f32, unit: f32, mult: f32, tint: (u8, u8, u8), alpha: f32) {
    if alpha <= 0.0 { return }
    let k = unit * mult / sp.scale as f32; // dest px per texel
    let (hw, hh) = (sp.img.w as f32 * k / 2.0, sp.img.h as f32 * k / 2.0);
    let t = [tint.0 as f32 / 255.0, tint.1 as f32 / 255.0, tint.2 as f32 / 255.0];
    for y in ((cy - hh).floor().max(0.0) as usize)..((cy + hh).ceil().min(h as f32) as usize) {
        for x in ((cx - hw).floor().max(0.0) as usize)..((cx + hw).ceil().min(w as f32) as usize) {
            let (u, v) = ((x as f32 + 0.5 - cx + hw) / k, (y as f32 + 0.5 - cy + hh) / k);
            let s = texel(&sp.img, u, v);
            if s[3] > 0.0 { buf[y * w + x] = over(buf[y * w + x], [s[0] * t[0], s[1] * t[1], s[2] * t[2]], s[3] / 255.0, alpha) }
        }
    }
}

impl Scene {
    pub fn render_skinned(&self, t: i32, w: usize, h: usize, sp: &Sprites) -> Vec<u32> {
        let mut buf = vec![BG; w * h];
        let ratio = h as f32 / 480.0;
        let (ox, oy) = ((w as f32 - 512.0 * ratio) / 2.0, (h as f32 - 384.0 * ratio) / 4.0 * 3.0 - 16.0 * ratio);
        let rad = self.radius * ratio; // logical radius * ratio = D/2 (incl. the 1.00041 factor)
        let unit = rad * 2.0 / 128.0;
        let at = |x: f32, y: f32| (ox + x * ratio, oy + y * ratio);
        let mut approaches = Vec::new();
        for o in self.objs.iter().rev() {
            let fade_out = if o.slider.is_some() || o.end > o.start { 200 } else { 150 };
            if t < o.start - self.preempt || t > o.end + fade_out { continue; }
            let f = hitcircle::circle_frame(o.start, self.preempt, false, t);
            let out = if t > o.end { 1.0 - (t - o.end) as f32 / fade_out as f32 } else { 1.0 };
            let alpha = f.body_alpha * out;
            let (cx, cy) = at(o.x, o.y);
            if let Some(sl) = &o.slider {
                let off = o.x - sl.path[0].0; // stack offset
                let path: Vec<(f32, f32)> = sl.path.iter().map(|&(x, y)| at(x + off, y + off)).collect();
                let tex = slider_body::gradient([o.colour.0, o.colour.1, o.colour.2], [255, 255, 255], rad);
                let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                for p in &path { x0 = x0.min(p.0); y0 = y0.min(p.1); x1 = x1.max(p.0); y1 = y1.max(p.1) }
                for y in ((y0 - rad).floor().max(0.0) as usize)..((y1 + rad).ceil().min(h as f32) as usize) {
                    for x in ((x0 - rad).floor().max(0.0) as usize)..((x1 + rad).ceil().min(w as f32) as usize) {
                        if let Some(c) = slider_body::body_pixel(&tex, &path, rad, (x as f32 + 0.5, y as f32 + 0.5)) {
                            buf[y * w + x] = over(buf[y * w + x], [c[0], c[1], c[2]], c[3] / 255.0, alpha);
                        }
                    }
                }
                let e = path.last().unwrap();
                blit(&mut buf, w, h, &sp.circle, e.0, e.1, unit, 1.0, o.colour, alpha);
                blit(&mut buf, w, h, &sp.overlay, e.0, e.1, unit, 1.0, (255, 255, 255), alpha);
            }
            if t < o.start || o.slider.is_none() {
                blit(&mut buf, w, h, &sp.circle, cx, cy, unit, 1.0, o.colour, alpha);
                blit(&mut buf, w, h, &sp.overlay, cx, cy, unit, 1.0, (255, 255, 255), alpha);
                if o.end == o.start || o.slider.is_some() { number(&mut buf, w, h, sp, cx, cy, unit, o.combo_no, alpha) }
            }
            if let Some(sl) = &o.slider {
                if t >= o.start && t <= o.end {
                    let off = o.x - sl.path[0].0;
                    let p = sl.position_at(t);
                    let (bx, by) = at(p.0 + off, p.1 + off);
                    blit(&mut buf, w, h, &sp.follow, bx, by, unit, 1.0, (255, 255, 255), 1.0);
                    blit(&mut buf, w, h, &sp.ball, bx, by, unit, 1.0, (255, 255, 255), 1.0);
                }
            }
            if t < o.start && (o.end == o.start || o.slider.is_some()) { approaches.push((cx, cy, o.colour, f)) }
        }
        for (cx, cy, c, f) in approaches { blit(&mut buf, w, h, &sp.approach, cx, cy, unit, f.approach_scale, c, f.approach_alpha) }
        buf
    }
}

/// Combo number: `default-N` sprites at 0.8 text scale, advance = width - overlap (overlap -2 default per SkinOsu; unverified).
fn number(buf: &mut [u32], w: usize, h: usize, sp: &Sprites, cx: f32, cy: f32, unit: f32, n: i32, alpha: f32) {
    let ds: Vec<&Sp> = n.to_string().bytes().map(|b| &sp.digits[(b - b'0') as usize]).collect();
    let lw = |d: &Sp| d.img.w as f32 / d.scale as f32 * 0.8; // logical px at text scale
    let total: f32 = ds.iter().map(|d| lw(d)).sum::<f32>() + 2.0 * 0.8 * (ds.len() as f32 - 1.0);
    let mut x = -total / 2.0;
    for d in ds {
        blit(buf, w, h, d, cx + (x + lw(d) / 2.0) * unit, cy, unit, 0.8, (255, 255, 255), alpha);
        x += lw(d) + 2.0 * 0.8;
    }
}
