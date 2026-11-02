//! Skin-sprite renderer: draws the playfield with the real stable layout/sizes and the user's own skin art (or the
//! built-in defaults read from their install at runtime). Nothing from the game's assets is stored in this repo.
//! Layout: field = 512x384 * ratio, X centred, Y = (H - fieldH)/4*3 - 16*ratio (see NOTES "Playfield transform").
//! shortcuts: no snaking-in, no ticks/reverse arrows, no combo-burst/judgements, circles vanish at their time (no hit
//! fade-out), digit spacing/slider-ball frames/follow-circle scale unverified, per-pixel slider distance is O(path) slow.
use super::*;
use crate::{hitcircle, slider_body};
use osu_beatmap::judge;
use osu_assets::{Image, SkinLookup};

pub struct Sprites { circle: Sp, overlay: Sp, approach: Sp, ball: Sp, ball_spec: Option<Sp>, ball_nd: Option<Sp>, follow: Sp, tick: Sp, arrow: Sp, digits: Vec<Sp>, hits: Vec<(&'static str, Sp)>, entry: Vec<(char, Sp)>, label_font: Option<fontdue::Font>, font: Vec<(char, Sp)>, bar: Option<(Sp, Sp, Sp)>, pie: Option<Sp>, key: Option<Sp>, key_bg: Option<Sp>, mod_icons: Vec<(i32, Sp)> }
struct Sp { img: Image, scale: u32 }

impl Sprites {
    pub fn load(skin: &SkinLookup) -> Option<Self> {
        let get = |n: &str| skin.find(n).map(|f| Sp { img: f.img, scale: f.scale });
        Some(Self {
            circle: get("hitcircle")?, overlay: get("hitcircleoverlay")?, approach: get("approachcircle")?,
            ball: get("sliderb0")?, ball_spec: get("sliderb-spec"), ball_nd: get("sliderb-nd"), follow: get("sliderfollowcircle")?, tick: get("sliderscorepoint")?, arrow: get("reversearrow")?,
            hits: ["hit0", "hit50", "hit100", "hit100k", "hit300", "hit300k", "hit300g"].iter().filter_map(|&n| get(n).map(|s| (n, s))).collect(),
            entry: ('0'..='9').filter_map(|c| get(&format!("scoreentry-{c}")).map(|s| (c, s))).collect(),
            // key-overlay labels are drawn with the built-in Aller Light TTF (stable's default UI font; the exact font/size of text is a guess)
            label_font: skin.builtin.iter().find_map(|r| r.bytes("Aller_Lt")).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok()),
            pie: get("circularmetre"), key: get("inputoverlay-key"), key_bg: get("inputoverlay-background"),
            mod_icons: [(1, "nofail"), (2, "easy"), (8, "hidden"), (0x10, "hardrock"), (0x20, "suddendeath"), (0x40, "doubletime"), (0x80, "relax"), (0x100, "halftime"), (0x200, "nightcore"), (0x400, "flashlight"), (0x800, "autoplay"), (0x1000, "spunout"), (0x2000, "relax2"), (0x4000, "perfect")]
                .iter().filter_map(|&(b, n)| get(&format!("selection-mod-{n}")).map(|s| (b, s))).collect(),
            bar: get("scorebar-bg").zip(get("scorebar-colour")).zip(get("scorebar-marker")).map(|((a, b), c)| (a, b, c)),
            font: ('0'..='9').map(|c| (c, format!("score-{c}"))).chain([('.', "score-dot".into()), ('%', "score-percent".into()), (',', "score-comma".into()), ('x', "score-x".into())]).filter_map(|(c, n)| get(&n).map(|s| (c, s))).collect(),
            digits: (0..10).map(|d| get(&format!("default-{d}"))).collect::<Option<_>>()?,
        })
    }
}

/// Judgement popup for a non-miss single-texture result, `dt` ms after the hit: (alpha, scale).
/// Timings 120 / 500 / 600 ms: fade in over 120; scale 0.6->1.1 over 96, hold, 0.9->1.0 over [120,168]; fade out over [500,1100].
pub fn judgement_frame(dt: i32) -> (f32, f32) {
    let lerp = |a: f32, b: f32, t0: i32, t1: i32| a + (b - a) * ((dt - t0) as f32 / (t1 - t0) as f32).clamp(0.0, 1.0);
    let scale = if dt >= 120 { lerp(0.9, 1.0, 120, 168) } else if dt >= 96 { 1.1 } else { lerp(0.6, 1.1, 0, 96) };
    let alpha = if dt < 500 { lerp(0.0, 1.0, 0, 120) } else { lerp(1.0, 0.0, 500, 1100) };
    (alpha, scale)
}

/// Ease-out quad (stable easing type 1) and ease-in quad (type 2).
fn ease_out(x: f32) -> f32 { 1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(2) }

/// Miss popup (`hit0`, single frame) `dt` ms after the miss: (alpha, scale, rotation): fade in 120, scale 2->1 over 120,
/// rotation 0->r over 120 then r->2r (ease-in) until 1100, fade out [500,1100]. `r` is rand(-0.15, 0.15) in stable; here a deterministic hash of the miss time.
pub fn miss_frame(dt: i32, r: f32) -> (f32, f32, f32) {
    let lerp = |a: f32, b: f32, t0: i32, t1: i32| a + (b - a) * ((dt - t0) as f32 / (t1 - t0) as f32).clamp(0.0, 1.0);
    let alpha = if dt < 500 { lerp(0.0, 1.0, 0, 120) } else { lerp(1.0, 0.0, 500, 1100) };
    let rot = if dt < 120 { lerp(0.0, r, 0, 120) } else { r + r * ((dt - 120) as f32 / 980.0).clamp(0.0, 1.0).powi(2) };
    (alpha, lerp(2.0, 1.0, 0, 120), rot)
}

/// Pseudo-random in [-0.15, 0.15] from an event time.
fn miss_rot(t: i32) -> f32 { ((t as u32).wrapping_mul(2654435761) >> 8) as f32 / (1u32 << 24) as f32 * 0.3 - 0.15 }

/// Follow circle at `t` for one tracked span: appear (fade 0->1 over 60, scale 0.5->1 over 180 ease-out), a 1.1->k pulse at every
/// score point, and when tracking stops: fade 1->0 + scale 1->2 over the 100 ms before the next score point; at the end: fade 1->0, scale 1->0.8 over 200 ms.
/// Returns (alpha, scale) or None when not visible.
pub fn follow_frame(sl: &osu_beatmap::slider::SliderInfo, from: i32, to: i32, t: i32) -> Option<(f32, f32)> {
    let lerp = |a: f32, b: f32, t0: i32, t1: i32| a + (b - a) * ((t - t0) as f32 / (t1 - t0).max(1) as f32).clamp(0.0, 1.0);
    let start = from.max(sl.start);
    if t < start { return None }
    let ended = to >= sl.end_time;
    let nxt = sl.score_points.iter().copied().find(|&p| p > to).unwrap_or(sl.end_time);
    let (alpha_a, mut scale) = (lerp(0.0, 1.0, start, (start + 60).min(sl.end_time)), 0.5 + 0.5 * ease_out((t - start) as f32 / (180.0f32).min((sl.end_time - start).max(1) as f32)));
    let mut alpha = alpha_a;
    if t >= start + 180 {
        let n = sl.score_points.len();
        let num3 = if n > 1 { 200.min(sl.score_points[1] - sl.score_points[0]) } else { 200 };
        let k = 1.1 - num3 as f32 / 200.0 * 0.1;
        scale = 1.0;
        if let Some(&p) = sl.score_points[..n.saturating_sub(1)].iter().rev().find(|&&p| p <= t && p + num3 > t) { scale = lerp(1.1, k, p, p + num3) }
    }
    if ended {
        if t > sl.end_time { alpha = lerp(1.0, 0.0, sl.end_time, sl.end_time + 200); scale = lerp(1.0, 0.8, sl.end_time, sl.end_time + 200); if t >= sl.end_time + 200 { return None } }
    } else if t >= nxt - 100 {
        alpha = lerp(1.0, 0.0, nxt - 100, nxt); scale = lerp(1.0, 2.0, nxt - 100, nxt);
        if t >= nxt { return None }
    }
    Some((alpha, scale))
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
    blit_mode(buf, w, h, sp, cx, cy, unit, mult, tint, alpha, false)
}

/// `additive`: dst += premultiplied src (stable's additive blend, used by `sliderb-spec`).
fn blit_mode(buf: &mut [u32], w: usize, h: usize, sp: &Sp, cx: f32, cy: f32, unit: f32, mult: f32, tint: (u8, u8, u8), alpha: f32, additive: bool) {
    if alpha <= 0.0 { return }
    let k = unit * mult / sp.scale as f32; // dest px per texel
    let (hw, hh) = (sp.img.w as f32 * k / 2.0, sp.img.h as f32 * k / 2.0);
    let t = [tint.0 as f32 / 255.0, tint.1 as f32 / 255.0, tint.2 as f32 / 255.0];
    for y in ((cy - hh).floor().max(0.0) as usize)..((cy + hh).ceil().min(h as f32) as usize) {
        for x in ((cx - hw).floor().max(0.0) as usize)..((cx + hw).ceil().min(w as f32) as usize) {
            let (u, v) = ((x as f32 + 0.5 - cx + hw) / k, (y as f32 + 0.5 - cy + hh) / k);
            let s = texel(&sp.img, u, v);
            if s[3] <= 0.0 { continue }
            let c = [s[0] * t[0], s[1] * t[1], s[2] * t[2]];
            buf[y * w + x] = if additive {
                let d = buf[y * w + x];
                let m = |sh: u32, v: f32| (((d >> sh) & 255) as f32 + v * alpha).round().clamp(0.0, 255.0) as u32;
                m(16, c[0]) << 16 | m(8, c[1]) << 8 | m(0, c[2])
            } else { over(buf[y * w + x], c, s[3] / 255.0, alpha) };
        }
    }
}

/// `blit` with a rotation (radians, clockwise on screen) about the sprite centre.
fn blit_rot(buf: &mut [u32], w: usize, h: usize, sp: &Sp, cx: f32, cy: f32, unit: f32, mult: f32, ang: f32, alpha: f32) {
    if alpha <= 0.0 { return }
    let k = unit * mult / sp.scale as f32;
    let (hw, hh) = (sp.img.w as f32 * k / 2.0, sp.img.h as f32 * k / 2.0);
    let r = hw.hypot(hh).ceil();
    let (sn, cs) = ang.sin_cos();
    for y in ((cy - r).floor().max(0.0) as usize)..((cy + r).ceil().min(h as f32) as usize) {
        for x in ((cx - r).floor().max(0.0) as usize)..((cx + r).ceil().min(w as f32) as usize) {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let (u, v) = ((dx * cs + dy * sn + hw) / k, (-dx * sn + dy * cs + hh) / k);
            if u < 0.0 || v < 0.0 || u >= sp.img.w as f32 || v >= sp.img.h as f32 { continue }
            let s = texel(&sp.img, u, v);
            if s[3] > 0.0 { buf[y * w + x] = over(buf[y * w + x], [s[0], s[1], s[2]], s[3] / 255.0, alpha) }
        }
    }
}

/// Slider tick animation: (alpha, scale) at `t` for a tick at `tick`.
/// First pass appears halfway to the tick minus 2/3 preempt; later passes halfway from the pass start, 200 ms fade.
pub fn tick_anim(first_pass: bool, start: i32, pass_start: i32, tick: i32, preempt: i32, t: i32) -> (f32, f32) {
    let lerp = |a: f32, b: f32, t0: i32, t1: i32| a + (b - a) * ((t - t0) as f32 / (t1 - t0) as f32).clamp(0.0, 1.0);
    if first_pass {
        let a = (tick - start) / 2 + start - preempt * 2 / 3;
        (lerp(0.0, 1.0, a, a + 150), if t < a + 150 { lerp(0.5, 1.2, a, a + 150) } else { lerp(1.2, 1.0, a + 150, a + 300) })
    } else {
        let m = pass_start + (tick - pass_start) / 2;
        (lerp(0.0, 1.0, m - 200, m), if t < m - 50 { lerp(0.5, 1.2, m - 200, m - 50) } else { lerp(1.2, 1.0, m - 50, m + 150) })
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
        let hidden = self.mods & 8 != 0;
        for (oi, o) in self.objs.iter().enumerate().rev() {
            let plain = o.slider.is_none() && o.end == o.start;
            // stable hit anim: 240 ms, circle+overlay scale 1->1.4 (ease out), number 0.8->1.12, all fade 1->0. Assumes every circle is hit on time.
            let fade_out = if plain { 240 } else { 200 };
            // result known at `t` (replay-driven): hit -> hit anim from the hit time; unhit -> scheduled fade over [start+w100, start+w50]
            let hit_t = self.results[oi].filter(|r| r.0 <= t && r.1 > 0).map(|r| r.0);
            if t < o.start - self.preempt { continue; }
            // a slider's head circle plays the circle hit animation from the time it was hit
            let head_t = self.head_hit[oi].filter(|&h| h <= t);
            if plain { if hit_t.map_or(t > o.start + self.windows.2 + 60, |rt| t > rt + fade_out) { continue; } } else if t > o.end + fade_out { continue; }
            let fb = hitcircle::circle_frame(o.start, self.preempt, false, t);
            let f = hitcircle::circle_frame(o.start, self.preempt, hidden, t);
            let hp = match (plain, hit_t) { (true, Some(rt)) => (t - rt).max(0) as f32 / fade_out as f32, (true, None) => 0.0, _ => if t > o.end { (t - o.end) as f32 / fade_out as f32 } else { 0.0 } };
            let unhit = if plain && hit_t.is_none() { 1.0 - ((t - (o.start + self.windows.1)) as f32 / (self.windows.2 - self.windows.1).max(1) as f32).clamp(0.0, 1.0) } else { 1.0 };
            let out = 1.0 - hp;
            let (cs, ns) = if plain { let e = 1.0 - (1.0 - hp) * (1.0 - hp); (1.0 + 0.4 * e, 0.8 + 0.32 * e) } else { (1.0, 0.8) };
            let alpha = f.body_alpha * out.max(0.0) * unhit;
            // slider body/tail: own fade (fade-in 400 ms from approach start; Hidden: then fades out linearly to the end, ease-out) --
            let body_a = if o.slider.is_some() && hidden {
                let t1 = o.start - self.preempt + 400;
                fb.body_alpha * (1.0 - ease_out((t - t1) as f32 / (o.end - t1).max(1) as f32)) * out.max(0.0)
            } else { fb.body_alpha * out.max(0.0) };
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
                            buf[y * w + x] = over(buf[y * w + x], [c[0], c[1], c[2]], c[3] / 255.0, body_a);
                        }
                    }
                }
                let e = path.last().unwrap();
                blit(&mut buf, w, h, &sp.circle, e.0, e.1, unit, 1.0, o.colour, body_a);
                blit(&mut buf, w, h, &sp.overlay, e.0, e.1, unit, 1.0, (255, 255, 255), body_a);
                let span = (sl.end_time - sl.start) as f32 / sl.slides as f32;
                let pass_of = |p: i32| (((p - sl.start) as f32 / span) as i32).min(sl.slides - 1);
                for (i, &p) in sl.score_points.iter().enumerate() {
                    // the last score point of each pass is the repeat / end, not a tick
                    if sl.score_points.get(i + 1).map_or(true, |&n| pass_of(n) != pass_of(p)) || t >= p { continue }
                    let k = pass_of(p);
                    let (a, sc) = tick_anim(k == 0, sl.start, sl.start + (span * k as f32) as i32, p, self.preempt, t);
                    let q = sl.position_at(p);
                    let (tx, ty) = at(q.0 + off, q.1 + off);
                    // Hidden: ticks fade out over the last second before the tick
                    let hd = if hidden { 1.0 - ((t - (p - 1000).max(0)) as f32 / 1000.0).clamp(0.0, 1.0) } else { 1.0 };
                    blit(&mut buf, w, h, &sp.tick, tx, ty, unit, sc, (255, 255, 255), a * out * hd);
                }
                // reverse arrows: one at each end that still has a repeat ahead; pulse 1.3 -> 1 every 300 ms
                let k = if t <= sl.start { 0 } else { pass_of(t) };
                for r in k..(sl.slides - 1).min(k + 2) {
                    let (end_pt, prev_pt) = if r % 2 == 0 { (sl.path[sl.path.len() - 1], sl.path[sl.path.len().saturating_sub(2)]) } else { (sl.path[0], sl.path[1.min(sl.path.len() - 1)]) };
                    let (ax, ay) = at(end_pt.0 + off, end_pt.1 + off);
                    let ang = (prev_pt.1 - end_pt.1).atan2(prev_pt.0 - end_pt.0);
                    let pulse = 1.3 - 0.3 * (((t - sl.start).max(0) % 300) as f32 / 300.0);
                    blit_rot(&mut buf, w, h, &sp.arrow, ax, ay, unit, pulse, ang, body_a);
                }
            }
            // head: plain circles use the result-driven values above; a slider head is visible until `start`, or plays the hit animation from its hit time
            let (hh, show_head) = match (o.slider.is_some(), head_t) { (true, Some(ht)) => (((t - ht) as f32 / 240.0).clamp(0.0, 1.0), t < ht + 240), (true, None) => (0.0, t < o.start), _ => (hp, true) };
            if show_head {
                let (hcs, hns) = if o.slider.is_some() { let e = ease_out(hh); (1.0 + 0.4 * e, 0.8 + 0.32 * e) } else { (cs, ns) };
                let ha = if o.slider.is_some() { f.body_alpha * (1.0 - hh) * unhit } else { alpha };
                blit(&mut buf, w, h, &sp.circle, cx, cy, unit, hcs, o.colour, ha);
                blit(&mut buf, w, h, &sp.overlay, cx, cy, unit, hcs, (255, 255, 255), ha);
                if o.end == o.start || o.slider.is_some() { number(&mut buf, w, h, sp, cx, cy, unit, o.combo_no, ha, hns) }
            }
            if let Some(sl) = &o.slider {
                if t >= o.start && t <= o.end {
                    let off = o.x - sl.path[0].0;
                    let p = sl.position_at(t);
                    let (bx, by) = at(p.0 + off, p.1 + off);
                    // nd (near-black, behind) + ball tinted with the SliderBall default (2,170,255) + additive spec; frame 0 only
                    if let Some(nd) = &sp.ball_nd { blit(&mut buf, w, h, nd, bx, by, unit, 1.0, (5, 5, 5), 1.0) }
                    blit(&mut buf, w, h, &sp.ball, bx, by, unit, 1.0, (2, 170, 255), 1.0);
                    if let Some(spec) = &sp.ball_spec { blit_mode(&mut buf, w, h, spec, bx, by, unit, 1.0, (255, 255, 255), 1.0, true) }
                }
            }
            if let Some(sl) = &o.slider {
                let off = o.x - sl.path[0].0;
                for &(_, from, to) in self.judged.follow.iter().filter(|f| f.0 == oi) {
                    if let Some((a, sc)) = follow_frame(sl, from, to, t) {
                        let p = sl.position_at(t.min(sl.end_time));
                        let (fx, fy) = at(p.0 + off, p.1 + off);
                        blit(&mut buf, w, h, &sp.follow, fx, fy, unit, sc, (255, 255, 255), a);
                    }
                }
            }
            if t < o.start && hit_t.is_none() && (o.end == o.start || o.slider.is_some()) && (!hidden || oi == 0) { approaches.push((cx, cy, o.colour, f)) }
        }
        // judgement popups, one per circle / slider-final / spinner result and per missed slider head
        for e in self.judged.events.iter().filter(|e| matches!(e.part, judge::Part::Circle | judge::Part::Final | judge::Part::Spin) || (e.part == judge::Part::Head && e.code == judge::MISS)) {
            let dt = t - e.t;
            if !(0..1100).contains(&dt) { continue; }
            let name = match e.code { c if c < 0 => "hit0", 256 | 257 => "hit50", 512 | 513 => "hit100", 514 => "hit100k", 1024 | 1025 => "hit300", 1026 => "hit300k", 1028 => "hit300g", _ => continue };
            let Some(j) = sp.hits.iter().find(|(n, _)| *n == name).or_else(|| sp.hits.iter().find(|(n, _)| name.starts_with(*n))).map(|(_, s)| s) else { continue };
            let (jx, jy) = at(e.pos.0, e.pos.1);
            if e.code < 0 {
                let (a, sc, rot) = miss_frame(dt, miss_rot(e.t));
                blit_rot(&mut buf, w, h, j, jx, jy, ratio, sc, rot, a);
            } else {
                let (a, sc) = judgement_frame(dt);
                blit(&mut buf, w, h, j, jx, jy, ratio, sc, (255, 255, 255), a);
            }
        }
        // health bar: ctor, marker-skin path: bg at (0,0), colour at (7.5,7.8) cropped to HP/200 of its width, marker centred at x=(7.5+cropW/1.6), y=10.625; sprites at 1/1.6
        if let Some((bg, col, mk)) = &sp.bar {
            let k = 0.625 * ratio;
            // low-HP tint of colour bar + marker (std only): HP<40 Black->Red by (40-hp)/40, HP<100 White->Black by (100-hp)/100; pulse not ported
            let hp = self.judged.hp_display_at(t);
            let lerp = |a: [f64; 3], b: [f64; 3], f: f64| [0, 1, 2].map(|i| ((a[i] + (b[i] - a[i]) * f) * 255.0).round() as u8);
            let tc = if hp < 40.0 { lerp([0.0; 3], [1.0, 0.0, 0.0], (40.0 - hp) / 40.0) } else if hp < 100.0 { lerp([1.0; 3], [0.0; 3], (100.0 - hp) / 100.0) } else { [255; 3] };
            let tc = (tc[0], tc[1], tc[2]);
            let tl = |s: &Sp, x: f32, y: f32, tint: (u8, u8, u8), buf: &mut [u32]| blit(buf, w, h, s, x * ratio + s.img.w as f32 / s.scale as f32 * k / 2.0, y * ratio + s.img.h as f32 / s.scale as f32 * k / 2.0, ratio, 0.625, tint, 1.0);
            tl(bg, 0.0, 0.0, (255, 255, 255), &mut buf);
            // crop the colour bar to HP/200 of its width (integer texel width)
            let nw = ((col.img.w as f64 * hp / 200.0) as u32).min(col.img.w);
            let cropped = Sp { img: Image { w: nw, h: col.img.h, rgba: (0..col.img.h as usize).flat_map(|r| col.img.rgba[r * col.img.w as usize * 4..][..nw as usize * 4].to_vec()).collect() }, scale: col.scale };
            if nw > 0 { tl(&cropped, 7.5, 7.8, tc, &mut buf) }
            let cw = nw as f32 / col.scale as f32 * 0.625;
            blit(&mut buf, w, h, mk, (7.5 + cw) * ratio, 10.625 * ratio, ratio, 0.625, tc, 1.0);
        }
        // song-progress pie: `circularmetre` ring centred at accuracy pos + (width*0.625*scale + 24, height/2), wedge radius 10 virtual from 12 o'clock, white alpha 0.6
        if let Some(pie) = &sp.pie {
            let vw = w as f32 / ratio;
            let acc_mult = 0.96 * 0.6 * 0.625;
            let aw = hud_width(sp, &format!("{:05.2}%", self.accuracy_at(t)), acc_mult);
            let ah = sp.font.iter().find(|(c, _)| *c == '0').map_or(0.0, |(_, g)| g.img.h as f32 / g.scale as f32) * acc_mult;
            let (pcx, pcy) = ((vw - 6.0 - aw - 24.0) * ratio, (46.0 * 0.96 * 0.625 + ah / 2.0) * ratio);
            blit(&mut buf, w, h, pie, pcx, pcy, ratio, 0.625, (255, 255, 255), 0.6);
            let p = ((t - self.span.0) as f32 / (self.span.1 - self.span.0).max(1) as f32).clamp(0.0, 1.0);
            if p > 0.0 {
                let r = 10.0 * ratio;
                let a0 = -std::f32::consts::FRAC_PI_2;
                for y in ((pcy - r).floor().max(0.0) as usize)..=((pcy + r).ceil().min(h as f32 - 1.0) as usize) {
                    for x in ((pcx - r).floor().max(0.0) as usize)..=((pcx + r).ceil().min(w as f32 - 1.0) as usize) {
                        let (dx, dy) = (x as f32 + 0.5 - pcx, y as f32 + 0.5 - pcy);
                        if dx * dx + dy * dy > r * r { continue }
                        let ang = (dy.atan2(dx) - a0).rem_euclid(std::f32::consts::TAU);
                        if ang <= p * std::f32::consts::TAU { buf[y * w + x] = over(buf[y * w + x], [255.0, 255.0, 255.0], 1.0, 0.6) }
                    }
                }
            }
        }
        // key overlay: background rotated 90° at (W, H/2-40) scale (1.05,1); keys K1,K2,M1,M2 at x=W-15, y = H/2-40+19+29.5*i. Key labels/counters need a text font (not ported); keys drawn idle
        if let (Some(bg), Some(key)) = (&sp.key_bg, &sp.key) {
            let vw = w as f32 / ratio;
            let top = 240.0 - 40.0;
            let (bw, bh) = (bg.img.w as f32 / bg.scale as f32 * 0.625, bg.img.h as f32 / bg.scale as f32 * 0.625);
            blit_rot(&mut buf, w, h, bg, (vw - bh / 2.0) * ratio, (top + bw * 1.05 / 2.0) * ratio, ratio, 0.625 * 1.025, std::f32::consts::FRAC_PI_2, 1.0);
            // lamps K1, K2, M1, M2: press -> tint (255,222,0) keys / (248,0,158) mice instantly + scale 1->0.8 over 160 ms (ease-out);
            // release -> tint back to white over 100 ms + scale back to 1 over 160 ms. The label ("K1"…) fades out over 100 ms on the first press and the press counter
            // (scoreentry digits) fades in; shortcut: label font/size is a guess (Aller Light, 12 px)
            let spans = self.judged.key_spans();
            for (i, on) in [(255u8, 222u8, 0u8), (255, 222, 0), (248, 0, 158), (248, 0, 158)].into_iter().enumerate() {
                let last = spans[i].iter().rev().find(|s| s.0 <= t);
                let (tint, sc) = match last {
                    Some(&(d, u)) if t < u => (on, 1.0 - 0.2 * ease_out((t - d) as f32 / 160.0)),
                    Some(&(d, u)) => {
                        let k = ((t - u) as f32 / 100.0).clamp(0.0, 1.0);
                        let mix = |a: u8| (a as f32 + (255.0 - a as f32) * k) as u8;
                        let at_up = 1.0 - 0.2 * ease_out((u - d) as f32 / 160.0);
                        ((mix(on.0), mix(on.1), mix(on.2)), at_up + (1.0 - at_up) * ease_out((t - u) as f32 / 160.0))
                    }
                    None => ((255, 255, 255), 1.0),
                };
                let (kx, ky) = ((vw - 15.0) * ratio, (top + 19.0 + 29.5 * i as f32) * ratio);
                blit(&mut buf, w, h, key, kx, ky, ratio, 0.625 * sc, tint, 1.0);
                let first = spans[i].first().map(|s| s.0);
                let pressed_ago = first.map_or(-1, |f| t - f);
                let count = self.judged.key_count(i, t);
                if pressed_ago < 0 {
                    if let Some(font) = &sp.label_font {
                        let name = ["K1", "K2", "M1", "M2"][i];
                        let px = 12.0 * ratio * 0.625 * 1.6;
                        let width: f32 = name.chars().map(|c| font.metrics(c, px).advance_width).sum();
                        let mut x = kx - width / 2.0;
                        for c in name.chars() {
                            let (m, bmp) = font.rasterize(c, px);
                            for (j, v) in bmp.iter().enumerate() {
                                let (gx, gy) = (x as i32 + m.xmin + (j % m.width) as i32, (ky + px * 0.35) as i32 - m.ymin - m.height as i32 + (j / m.width) as i32);
                                if gx >= 0 && gy >= 0 && (gx as usize) < w && (gy as usize) < h { let p = &mut buf[gy as usize * w + gx as usize]; *p = over(*p, [0.0, 0.0, 0.0], *v as f32 / 255.0, 1.0) }
                            }
                            x += m.advance_width;
                        }
                    }
                } else {
                    let a = (pressed_ago as f32 / 100.0).clamp(0.0, 1.0);
                    let txt = count.to_string();
                    let gw = |c: char| sp.entry.iter().find(|(f, _)| *f == c).map_or(0.0, |(_, g)| g.img.w as f32 / g.scale as f32 * 0.625 * ratio);
                    let mut x = kx - txt.chars().map(gw).sum::<f32>() / 2.0;
                    for c in txt.chars() {
                        if let Some((_, g)) = sp.entry.iter().find(|(f, _)| *f == c) { blit(&mut buf, w, h, g, x + gw(c) / 2.0, ky, ratio, 0.625, (0, 0, 0), a) }
                        x += gw(c);
                    }
                }
            }
        }
        // mod icons (replay path): `selection-mod-<name>` centred at (30 + 10*i from the right edge, 94), depth-ordered; persistent in replays
        let mut mx = 30.0;
        for (bit, icon) in &sp.mod_icons {
            if self.mods & bit == 0 || (*bit == 0x40 && self.mods & 0x200 != 0) { continue }
            blit(&mut buf, w, h, icon, (w as f32 / ratio - mx) * ratio, 94.0 * ratio, ratio, 0.625, (255, 255, 255), 1.0);
            mx -= 50.0;
        }
        // HUD score + accuracy (perfect-play assumption): ctor — right-aligned at field right - 6, y 0, scale 0.96 * 0.625; accuracy below at 0.6x
        let score = self.score_at(t);
        let vw = w as f32 / ratio;
        hud_text(&mut buf, w, h, sp, &format!("{score:08}"), (vw - 6.0) * ratio, 0.0, ratio, 0.96 * 0.625, true);
        hud_text(&mut buf, w, h, sp, &format!("{:05.2}%", self.accuracy_at(t)), (vw - 6.0) * ratio, 46.0 * 0.96 * 0.625 * ratio, ratio, 0.96 * 0.6 * 0.625, true);
        // combo counter: "Nx" at (2,472) virtual, bottom 9 above the origin, scale 1.28 (pops 1.28->1.4->1.28 over 100 ms on +1);
        // a second additive copy shrinks 2->1.28 while fading 0.6->0 over 300 ms
        let (combo, since) = self.combo_at(t);
        if combo > 0 {
            let dt = (t - since) as f32;
            let txt = format!("{combo}x");
            let gh = sp.font.iter().find(|(c, _)| *c == '0').map_or(0.0, |(_, g)| g.img.h as f32 / g.scale as f32);
            let pop = if dt < 50.0 { 1.28 + 0.12 * dt / 50.0 } else if dt < 100.0 { 1.4 - 0.12 * (dt - 50.0) / 50.0 } else { 1.28 };
            let y = |sc: f32| (472.0 - 9.0 * sc - gh * 0.625 * sc) * ratio;
            hud_text(&mut buf, w, h, sp, &txt, 2.0 * ratio, y(pop), ratio, 0.625 * pop, false);
            if dt < 300.0 {
                let sc = 2.0 - 0.72 * dt / 300.0;
                hud_text_add(&mut buf, w, h, sp, &txt, 5.0 * ratio, y(sc), ratio, 0.625 * sc, 0.6 * (1.0 - dt / 300.0));
            }
        }
        for (cx, cy, c, f) in approaches { blit(&mut buf, w, h, &sp.approach, cx, cy, unit, f.approach_scale, c, f.approach_alpha) }
        buf
    }
}

/// Skin-font text (`score-*` sprites, stable's FontScore). `mult` is the sprite scale (0.625 * element scale); advance = glyph width - overlap (2, measured from gameplay1.png; the skin default is unconfirmed). `right`: x is the text's right edge, else left.
fn hud_text(buf: &mut [u32], w: usize, h: usize, sp: &Sprites, text: &str, x: f32, y: f32, ratio: f32, mult: f32, right: bool) {
    const OVERLAP: f32 = 2.0;
    let glyphs: Vec<&Sp> = text.chars().filter_map(|c| sp.font.iter().find(|(f, _)| *f == c).map(|(_, g)| g)).collect();
    let gw = |g: &Sp| g.img.w as f32 / g.scale as f32;
    let total: f32 = glyphs.iter().map(|g| (gw(g) - OVERLAP) * mult * ratio).sum::<f32>() + OVERLAP * mult * ratio;
    let mut cx = if right { x - total } else { x };
    for g in glyphs {
        let (gwp, ghp) = (gw(g) * mult * ratio, g.img.h as f32 / g.scale as f32 * mult * ratio);
        blit(buf, w, h, g, cx + gwp / 2.0, y + ghp / 2.0, ratio, mult, (255, 255, 255), 1.0);
        cx += (gw(g) - OVERLAP) * mult * ratio;
    }
}

/// Width in virtual px of `hud_text` output (same advance rule).
fn hud_width(sp: &Sprites, text: &str, mult: f32) -> f32 {
    let g: Vec<f32> = text.chars().filter_map(|c| sp.font.iter().find(|(f, _)| *f == c).map(|(_, g)| g.img.w as f32 / g.scale as f32)).collect();
    g.iter().map(|w| (w - 2.0) * mult).sum::<f32>() + 2.0 * mult
}

/// Combo number: `default-N` sprites at 0.8 text scale, advance = width - overlap (overlap -2 default per SkinOsu; unverified).
/// `hud_text` variant: additive, fixed alpha, left aligned.
fn hud_text_add(buf: &mut [u32], w: usize, h: usize, sp: &Sprites, text: &str, x: f32, y: f32, ratio: f32, mult: f32, alpha: f32) {
    let mut cx = x;
    for g in text.chars().filter_map(|c| sp.font.iter().find(|(f, _)| *f == c).map(|(_, g)| g)) {
        let (gw, gh) = (g.img.w as f32 / g.scale as f32 * mult * ratio, g.img.h as f32 / g.scale as f32 * mult * ratio);
        blit_mode(buf, w, h, g, cx + gw / 2.0, y + gh / 2.0, ratio, mult, (255, 255, 255), alpha, true);
        cx += gw - 2.0 * mult * ratio;
    }
}

fn number(buf: &mut [u32], w: usize, h: usize, sp: &Sprites, cx: f32, cy: f32, unit: f32, n: i32, alpha: f32, ts: f32) {
    let ds: Vec<&Sp> = n.to_string().bytes().map(|b| &sp.digits[(b - b'0') as usize]).collect();
    let lw = |d: &Sp| d.img.w as f32 / d.scale as f32 * ts; // logical px at text scale
    let total: f32 = ds.iter().map(|d| lw(d)).sum::<f32>() + 2.0 * ts * (ds.len() as f32 - 1.0);
    let mut x = -total / 2.0;
    for d in ds {
        blit(buf, w, h, d, cx + (x + lw(d) / 2.0) * unit, cy, unit, ts, (255, 255, 255), alpha);
        x += lw(d) + 2.0 * ts;
    }
}

#[cfg(test)]
mod judgement_tests {
    use super::judgement_frame;
    #[test]
    fn judgement_timeline() {
        assert_eq!(judgement_frame(0), (0.0, 0.6));
        assert!((judgement_frame(60).0 - 0.5).abs() < 1e-6);
        assert_eq!(judgement_frame(100).1, 1.1);
        assert_eq!(judgement_frame(168), (1.0, 1.0));
        assert_eq!(judgement_frame(500), (1.0, 1.0));
        assert!((judgement_frame(800).0 - 0.5).abs() < 1e-6);
        assert_eq!(judgement_frame(1100).0, 0.0);
    }
}
