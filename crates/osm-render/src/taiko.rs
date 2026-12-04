//! osu!taiko's playfield, ported from stable's taiko ruleset and hit-object manager: the bar (its left drum panel with the four drum
//! halves lighting on presses, the right lane, the kiai glow), notes, drumrolls and swells scrolling from the right to the hit position
//! at their own speed, barlines, judgements over the hit position, notes flying up to the health bar when hit, the scrolling banner
//! (pass / fail) and the mascot above the bar. Positions are stable's: the "TopLeft" field (640 × 480 virtual units, × H/480 px) and the
//! wide gamefield (the same, 72 units lower).
use crate::draw::Canvas;
use crate::skinned::{blit, sprite, text_layout, Fx, Sp, Sprites};
use osm_assets::SkinLookup;
use osm_beatmap::judge::{Event, Part};
use osm_beatmap::taiko::judge::{self as tj, TaikoPlay};
use osm_beatmap::taiko::{TaikoKind, TaikoObject, HIT_X, HIT_Y};
use std::sync::Arc;

type Rgb = (u8, u8, u8);

/// stable's taiko note colours
const DON: Rgb = (235, 69, 44);
const KAT: Rgb = (67, 142, 172);
const ROLL: Rgb = (252, 184, 6);
/// the wide gamefield's 1x texel in virtual units (its sprite ratio: 512 / 8 × 1.42 / 128)
const FIELD_UNIT: f32 = 0.71;
/// the wide gamefield sits 72 virtual units down (centred 384-tall playfield, ¾ of the spare height above it)
const FIELD_Y: f32 = 72.0;

/// The taiko textures.
pub struct TaikoSprites {
    circle: Option<Sp>, big: Option<Sp>, overlay: Vec<Sp>, big_overlay: Vec<Sp>,
    approach: Option<Sp>, glow: Option<Sp>, bar_left: Option<Sp>, bar_right: Option<Sp>, bar_right_glow: Option<Sp>,
    inner: Option<Sp>, outer: Option<Sp>, barline: Option<Sp>, roll_middle: Option<Sp>, roll_end: Option<Sp>, tick: Option<Sp>,
    warning: Option<Sp>, spinner_circle: Option<Sp>, spinner_approach: Option<Sp>, banner: Option<Sp>, banner_fail: Option<Sp>,
    /// judgements: hit0, hit100, hit100k, hit300, hit300k (each the taiko- version, else the plain one)
    judgements: Vec<(&'static str, Vec<Sp>)>,
    /// mascot animations: idle, kiai, fail, clear
    mascot: [Vec<Sp>; 4],
    /// skin.ini Version ≥ 2.1: the new bar layout
    new_bar: bool,
}

fn sp(f: osm_assets::Found) -> Sp { Sp { img: Arc::new(f.img), scale: f.scale } }

/// stable loads the taiko note and bar images as greyscale (its texture loader's luminance), tinting them in play.
fn grey(f: osm_assets::Found) -> Sp {
    let mut img = f.img;
    for p in img.rgba.chunks_exact_mut(4) {
        let l = (0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64) as u8;
        (p[0], p[1], p[2]) = (l, l, l);
    }
    Sp { img: Arc::new(img), scale: f.scale }
}

impl TaikoSprites {
    pub fn load(skin: &SkinLookup, ini: &osm_assets::skin::SkinIni) -> Self {
        // (the bar and its decorations come from the skin or the game, never the beatmap)
        let own = SkinLookup { beatmap_dir: None, skin_dir: skin.skin_dir.clone(), builtin: skin.builtin, hires: skin.hires };
        let all = |n: &str| skin.find(n).map(sp);
        let mine = |n: &str| own.find(n).map(sp);
        let frames = |l: &SkinLookup, n: &str| -> Vec<Sp> { l.frames(n, true).into_iter().map(sp).collect() };
        let grey_frames = |n: &str| -> Vec<Sp> { skin.frames(n, true).into_iter().map(|f| if f.scale > 0 { grey(f) } else { sp(f) }).collect() };
        let judgement = |n: &'static str| (n, { let f = frames(skin, &format!("taiko-{n}")); if f.is_empty() { frames(skin, n) } else { f } });
        Self { circle: skin.find("taikohitcircle").map(grey), big: skin.find("taikobigcircle").map(grey), overlay: grey_frames("taikohitcircleoverlay"), big_overlay: frames(skin, "taikobigcircleoverlay"),
            approach: mine("approachcircle"), glow: mine("taiko-glow"), bar_left: mine("taiko-bar-left"), bar_right: own.find("taiko-bar-right").map(grey), bar_right_glow: mine("taiko-bar-right-glow"),
            inner: mine("taiko-drum-inner"), outer: mine("taiko-drum-outer"), barline: mine("taiko-barline"), roll_middle: all("taiko-roll-middle"), roll_end: all("taiko-roll-end"), tick: all("sliderscorepoint"),
            warning: all("spinner-warning"), spinner_circle: mine("spinner-circle"), spinner_approach: mine("spinner-approachcircle"), banner: mine("taiko-slider"), banner_fail: mine("taiko-slider-fail"),
            judgements: ["hit0", "hit100", "hit100k", "hit300", "hit300k"].into_iter().map(judgement).collect(),
            mascot: ["pippidonidle", "pippidonkiai", "pippidonfail", "pippidonclear"].map(|n| skin.frames(n, false).into_iter().map(sp).collect()),
            new_bar: ini.version >= 2.1 }
    }
}

/// The big notes' decoration image: stable's own `taikobigcircle` lookup (greyscale) for the one at the hit position.
fn size(s: &Sp) -> (f32, f32) { ((s.img.w / s.scale) as f32, (s.img.h / s.scale) as f32) }

/// stable's linear / eased tween clamped to the span.
fn tween(a: f32, b: f32, t: f64, t0: f64, t1: f64, easing: i32) -> f32 {
    if t <= t0 { return a }
    if t >= t1 { return b }
    osm_beatmap::storyboard::ease(easing, t - t0, a as f64, (b - a) as f64, t1 - t0) as f32
}

/// A taiko play's playfield.
pub struct TaikoScene {
    pub sprites: TaikoSprites,
    objs: Arc<Vec<TaikoObject>>,
    /// per object its scroll speed (osu!px per second, the speed mods applied) and the barlines' (time, speed)
    speed: Vec<f64>, bars: Vec<(i32, f64)>,
    /// the speed mods' factor (Hard Rock 1.4 × the window's width over 640, Easy 0.8), the manager's preempt
    speed_mod: f64, hr_width: bool, preempt: i32,
    mods: i32, hidden: bool, w100: i32, w50: i32,
    /// the map has a storyboard (stable then leaves out the scrolling banner)
    pub storyboard: bool,
    /// the beatmap's display title (the bar under the playfield)
    pub title: String,
    /// per beat of the play: (time, beat length) of each uninherited point
    beats: Vec<(i32, f64)>,
    /// the tick rate is 1.5, 3 or 6: every third drumroll tick is a big one (else every fourth)
    triple: bool,
    /// the drum keys' names (centre left / right, rim left / right), shown over the drum at the start; Cinema (no title strip)
    pub key_names: [String; 4], pub cinema: bool,
    /// rendered texts by (text, px bits)
    texts: std::sync::Mutex<std::collections::HashMap<(String, u32), Option<Arc<osm_assets::Image>>>>,
}

impl TaikoScene {
    pub fn new(bm: &osm_beatmap::Beatmap, objs: &[TaikoObject], sprites: TaikoSprites, mods: i32, windows: (i32, i32, i32)) -> Self {
        let sc = osm_beatmap::taiko::Scroll::new(bm);
        let v2 = mods & osm_beatmap::score::Mods::SCORE_V2 != 0;
        let (hr, ez, hd) = (mods & 0x10 != 0, mods & 2 != 0, mods & 8 != 0);
        let speed_mod = if hr { 1.399999976158142 } else if ez { 0.800000011920929 } else { 1.0 };
        // barlines: one per measure of each uninherited point (the first of a point can be left out), up to the last object's end
        let tps: Vec<&osm_beatmap::TimingPoint> = bm.timing_points.iter().filter(|p| p.uninherited).collect();
        let mut bars = vec![];
        if let (Some(first), Some(last)) = (tps.first(), objs.iter().map(|o| o.end).max()) {
            let end = last + 1;
            let mut idx = 0;
            let mut offset = first.time;
            let measure = first.beat_length * first.meter as f64;
            if measure > 0.0 { offset -= measure * (offset / measure) as i32 as f64; if offset < 0.0 { offset += measure } }
            while offset <= end as f64 {
                let cp = tps[idx];
                if offset > cp.time || cp.effects & 8 == 0 { bars.push((offset as i32, sc.velocity(bm, offset as i32))) }
                let m = cp.beat_length * cp.meter as f64;
                if m < 0.001 {
                    if idx + 1 >= tps.len() { break }
                    idx += 1;
                    offset = tps[idx].time;
                }
                offset += m;
                if idx + 1 < tps.len() && offset >= tps[idx + 1].time { idx += 1; offset = tps[idx].time }
            }
        }
        let title = { let m = &bm.metadata; let a = m.get("Artist").cloned().unwrap_or_default(); let t = m.get("Title").cloned().unwrap_or_default(); if a.is_empty() { t } else { format!("{a} - {t}") } };
        Self { speed: objs.iter().map(|o| sc.velocity(bm, o.start)).collect(), bars, speed_mod, hr_width: hr && !(v2 && hd), preempt: sc.preempt(bm),
            hidden: hd && (v2 || !hr), mods, w100: windows.1, w50: windows.2, storyboard: false, title,
            beats: tps.iter().map(|p| (p.time as i32, p.beat_length)).collect(), triple: matches!(bm.difficulty.get("SliderTickRate").copied().unwrap_or(1.0), 1.5 | 3.0 | 6.0),
            key_names: Default::default(), cinema: mods & crate::modselect::CINEMA != 0, texts: Default::default(), objs: Arc::new(objs.to_vec()), sprites }
    }

    pub fn objects(&self) -> &[TaikoObject] { &self.objs }

    /// The objects as the loader changed them (spinners ending with the track).
    pub fn reloaded(self, bm: &osm_beatmap::Beatmap) -> Self {
        let objs = osm_beatmap::taiko::objects(bm, self.mods, self.mods & osm_beatmap::score::Mods::SCORE_V2 != 0);
        let (storyboard, w, keys) = (self.storyboard, (0, self.w100, self.w50), self.key_names.clone());
        let mut s = Self::new(bm, &objs, self.sprites, self.mods, w);
        (s.storyboard, s.key_names) = (storyboard, keys);
        s
    }

    /// The speed factor for a `vw` wide window (Hard Rock widens with the window).
    fn factor(&self, vw: f32) -> f64 { if self.hr_width { self.speed_mod * (vw / 640.0) as f64 } else { self.speed_mod } }

    /// How far right of the hit position objects come in (Hidden: a 640 wide field).
    fn reach(&self, vw: f32) -> i32 { if self.hidden { 600 } else { vw as i32 - 40 } }

    /// An object's x at `t`: it slides in from `reach` right of the hit position, reaching it at its time, then on left (300 units plus
    /// a drumroll's length) until it has passed. shortcut: before its slide starts stable's code leaves it at the hit position (the fade-in
    /// runs first); drawn at the slide's start here (off the right edge) until checked in stable.
    fn x_at(&self, start: i32, end: i32, speed: f64, extra: f64, t: f64, vw: f32) -> f32 {
        let v = speed * self.factor(vw);
        let reach = self.reach(vw);
        let (into, out) = ((reach as f64 / v * 1000.0) as i32, (300.0 / v * 1000.0) as i32);
        if t < start as f64 { tween(HIT_X + reach as f32, HIT_X, t, (start - into) as f64, start as f64, 0) }
        else { tween(HIT_X, HIT_X - (300.0 + extra) as f32, t, start as f64, (end + out) as f64, 0) }
    }

    /// The beat length in effect at `t`.
    fn beat_at(&self, t: i32) -> f64 { self.beats.iter().rev().find(|b| b.0 <= t).or(self.beats.first()).map_or(500.0, |b| b.1) }
}

/// The judgement name of a result code (stable's handler; None: no sprite).
fn judgement_name(code: i32) -> Option<&'static str> {
    if code == tj::SWELL_MISS { return None }
    if code < 0 { return Some("hit0") }
    let big = code & tj::BIG != 0;
    match code & 0x1F000706 { 512 => Some(if big { "hit100k" } else { "hit100" }), 1024 => Some(if big { "hit300k" } else { "hit300" }), _ => None }
}

impl crate::Scene {
    /// The taiko playfield at song time `t` into `cv` (a `w` × `h` frame). `fall`: object command ranges for the fail animation.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_taiko(&self, cv: &mut Canvas, ts: &TaikoScene, sp: &Sprites, t: i32, w: usize, h: usize, fall: &mut Vec<(std::ops::Range<usize>, Option<u32>, f32)>) {
        let Some(play) = self.judged.taiko.clone() else { return };
        let r = h as f32 / 480.0;
        let vw = w as f32 / r;
        let tf = t as f64;
        let now = self.clock.as_ref().map_or(tf, |c| c.1);
        let s = &ts.sprites;
        let kiai = self.kiai_at(t);
        // field positions to screen px
        let wide = |x: f32, y: f32| (x * r, (y + FIELD_Y) * r);
        let put = |cv: &mut Canvas, img: &Option<Sp>, p: (f32, f32), mult: f32, tint: Rgb, a: f32| if let Some(i) = img { blit(cv, i, p.0, p.1, r, mult, tint, a) };
        // top-left anchored sprite: centre from its size
        let put_tl = |cv: &mut Canvas, img: &Option<Sp>, x: f32, y: f32, mult: (f32, f32), tint: Rgb, a: f32, flip: bool| {
            let Some(i) = img else { return };
            let (iw, ih) = size(i);
            let (dw, dh) = (iw * mult.0, ih * mult.1);
            let (cx, cy) = ((x + dw / 2.0) * r, (y + dh / 2.0) * r);
            let k = r / i.scale as f32;
            let (tw, th) = crate::skinned::drawn_texels(i);
            let uv = [0.0, 0.0, tw as f32 / i.img.w as f32, th as f32 / i.img.h as f32];
            if a > 0.0 { cv.cmds.push(crate::draw::Cmd::Sprite { img: i.img.clone(), cx, cy, w: tw as f32 * k * mult.0, h: th as f32 * k * mult.1, ang: 0.0, uv: if flip { [uv[2], uv[1], uv[0], uv[3]] } else { uv }, tint: [tint.0, tint.1, tint.2].map(|v| v as f32 / 255.0), alpha: a.min(1.0), additive: false }) }
        };
        // the lane: black under it, the right bar (stretched across a wide window), its kiai glow
        let stretch = if vw > 640.0 { s.bar_right.as_ref().map_or(1.0, |b| 2.0 + (vw - 640.0) / 0.625 / size(b).0) } else { 1.0 };
        rect(cv, 0.0, 143.0 * r, 1024.0 * stretch * r, 109.0 * r, 1.0);
        let bar_x = if s.new_bar { 0.0 } else { 113.0 };
        put_tl(cv, &s.bar_right, bar_x, 135.0, (0.625 * stretch, 0.625), (255, 255, 255), 1.0, false);
        let kiai_t = self.kiai.iter().filter(|k| k.0 <= t).last().copied();
        let glow_a = match kiai_t { Some((k0, k1)) if t < k1 => tween(0.0, 1.0, tf, k0 as f64, (k0 + 150) as f64, 0), Some((_, k1)) => tween(1.0, 0.0, tf, k1 as f64, (k1 + 150) as f64, 0), None => 0.0 };
        put_tl(cv, &s.bar_right_glow, bar_x, 135.0, (0.625 * stretch, 0.625), (255, 255, 255), glow_a, false);
        // barlines
        if let Some(b) = &s.barline {
            for &(bt, v) in &ts.bars {
                let vv = v * ts.factor(vw);
                let into = (ts.reach(vw) as f64 / vv * 1000.0) as i32;
                let out = (300.0 / vv * 1000.0) as i32;
                if t < bt - into || t > bt + out { continue }
                let x = if t < bt { tween(HIT_X + ts.reach(vw) as f32, HIT_X, tf, (bt - into) as f64, bt as f64, 0) } else { tween(HIT_X, HIT_X - 300.0, tf, bt as f64, (bt + out) as f64, 0) };
                let p = wide(x, HIT_Y);
                blit(cv, b, p.0, p.1, r, FIELD_UNIT * 0.88, (255, 255, 255), 1.0);
            }
        }
        // the hit position: the kiai glow, the approach ring and a faint big note
        let glow_now = match kiai_t { Some((k0, k1)) if t < k1 => (tween(0.0, 1.0, now.min(tf), k0 as f64, (k0 + 100) as f64, 0), tween(0.1, 0.7, tf, k0 as f64, (k0 + 120) as f64, 1)), Some((_, k1)) => (tween(1.0, 0.0, tf, k1 as f64, (k1 + 600) as f64, 0), 0.7), None => (0.0, 0.7) };
        let bump = play.drums.iter().rev().find(|d| d.fly && kiai && tf - (d.t as f64) < 80.0).map(|d| tween(0.85, 0.7, tf, d.t as f64, (d.t + 80) as f64, 1));
        let hp = wide(HIT_X, HIT_Y);
        put(cv, &s.glow, hp, FIELD_UNIT * bump.unwrap_or(glow_now.1), (255, 228, 0), glow_now.0);
        put(cv, &s.approach, hp, FIELD_UNIT * 0.73, (255, 255, 255), 180.0 / 255.0);
        put(cv, &s.big, hp, FIELD_UNIT * 0.7, (255, 255, 255), 120.0 / 255.0);
        // objects, later ones under earlier ones
        let pre = |i: usize| (1000.0 / ts.speed[i] * 1000.0) as i32;
        let n = ts.objs.len();
        let last = ts.objs.partition_point(|o| o.start - 10000 <= t);
        let fail_at = self.judged.fail;
        let mut ev_by_obj: Vec<Vec<&Event>> = vec![vec![]; n];
        for e in self.judged.events.iter().filter(|e| e.t <= t && e.obj < n) { ev_by_obj[e.obj].push(e) }
        for i in (0..last).rev() {
            let o = &ts.objs[i];
            let v = ts.speed[i] * ts.factor(vw);
            if tf > (o.end + (300.0 / v * 1000.0) as i32) as f64 + 500.0 && o.kind != TaikoKind::Swell { continue }
            let from = cv.cmds.len();
            let extra = if o.kind == TaikoKind::Roll { o.length * ts.factor(vw) } else { 0.0 };
            let x = ts.x_at(o.start, o.end, ts.speed[i], extra, tf, vw);
            let scale = if o.big { 1.0 } else { 0.65 };
            let hit_at = play.hit_at.get(i).copied().flatten().filter(|&h| h <= t);
            match o.kind {
                TaikoKind::Circle => {
                    // hit: gone at once; else fading in and (unhit) out over the 100 → 50 windows; Hidden: gone before the hit position
                    let first = ev_by_obj[i].first();
                    if first.is_some_and(|e| e.code > 0) { continue }
                    let p = pre(i);
                    let a = if ts.hidden { if tf < (o.start - (p as f64 * 0.6) as i32) as f64 { tween(0.0, 1.0, tf, (o.start - p) as f64, (o.start - (p as f64 * 0.6) as i32) as f64, 0) } else { tween(1.0, 0.0, tf, (o.start - (p as f64 * 0.6) as i32) as f64, (o.start - (p as f64 * 0.3) as i32) as f64, 0) } }
                        else if tf < (o.start + ts.w100) as f64 { tween(0.0, 1.0, tf, (o.start - p) as f64, (o.start - p + 400) as f64, 0) } else { tween(1.0, 0.0, tf, (o.start + ts.w100) as f64, (o.start + ts.w50) as f64, 0) };
                    if a <= 0.0 { continue }
                    let pos = wide(x, HIT_Y);
                    let (body, over) = if o.big { (&s.big, &s.big_overlay) } else { (&s.circle, &s.overlay) };
                    if let Some(b) = body { sprite(cv, b, pos.0, pos.1, r, FIELD_UNIT * scale, 0.0, if o.don { DON } else { KAT }, a, false) }
                    if let Some(ov) = self.taiko_overlay_frame(over, t) { sprite(cv, ov, pos.0, pos.1, r, FIELD_UNIT * scale, 0.0, (255, 255, 255), a, false) }
                }
                TaikoKind::Roll => {
                    let p0 = (o.start - ts.preempt) as f64;
                    let fade_out = |a: f32| if tf > o.end as f64 { tween(1.0, 0.0, tf, o.end as f64, (o.end + (ts.preempt as f32 * 2.0 / 3.0) as i32) as f64, 0) * a } else { a };
                    let a = fade_out(tween(0.0, 1.0, tf, p0, o.start as f64, 0));
                    let colour = roll_colour(o, &ev_by_obj[i], tf);
                    let radius = 45.44 * scale;
                    // body: from the head's centre `length` units right; the end cap past it
                    let pos = wide(x, HIT_Y);
                    if let Some(m) = &s.roll_middle {
                        let (_, mh) = size(m);
                        let len = extra as f32;
                        if len > 0.0 && a > 0.0 {
                            cv.cmds.push(crate::draw::Cmd::Sprite { img: m.img.clone(), cx: pos.0 + len * r / 2.0, cy: pos.1, w: len * r, h: mh * FIELD_UNIT * scale * r, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [colour.0, colour.1, colour.2].map(|v| v as f32 / 255.0), alpha: a, additive: false });
                        }
                        let _ = radius;
                    }
                    if let Some(e) = &s.roll_end {
                        let (ew, _) = size(e);
                        let cx = pos.0 + extra as f32 * r + ew * FIELD_UNIT * scale * r / 2.0;
                        blit(cv, e, cx, pos.1, r, FIELD_UNIT * scale, colour, a);
                    }
                    // ticks (a yellow one every fourth, third with triple tick rates), each gone 40 ms after it was hit
                    if let Some(tk) = &s.tick {
                        let hits: Vec<i32> = ev_by_obj[i].iter().filter(|e| e.part == Part::Tick).map(|e| e.t).collect();
                        let len_ms = (o.end - o.start).max(1) as f64;
                        for (k, &tt) in o.ticks.iter().enumerate().skip(1) {
                            let consumed = tick_consumed(o, k, &hits);
                            let ta = consumed.map_or(a, |c| a * tween(1.0, 0.0, tf, c as f64, (c + 40) as f64, 0));
                            if ta <= 0.0 { continue }
                            let major = if ts.triple { k % 3 == 0 } else { k & 3 == 0 };
                            let off = (extra * (tt - o.start) as f64 / len_ms) as f32;
                            blit(cv, tk, pos.0 + off * r, pos.1, r, FIELD_UNIT * scale * if major { 1.0 } else { 0.8 }, if major { (255, 255, 0) } else { (255, 255, 255) }, ta);
                        }
                    }
                    // the head: visible until the drumroll ends
                    if tf <= o.end as f64 {
                        let ha = tween(0.0, 1.0, tf, (o.start - pre(i)) as f64, (o.start - pre(i) + 400) as f64, 0);
                        let (body, over) = if o.big { (&s.big, &s.big_overlay) } else { (&s.circle, &s.overlay) };
                        if let Some(b) = body { sprite(cv, b, pos.0, pos.1, r, FIELD_UNIT * scale, 0.0, colour, ha, false) }
                        if let Some(ov) = self.taiko_overlay_frame(over, t) { sprite(cv, ov, pos.0, pos.1, r, FIELD_UNIT * scale, 0.0, (255, 255, 255), ha, false) }
                    }
                }
                TaikoKind::Swell => {
                    let end = play.ends.get(i).copied().unwrap_or(o.end);
                    // the warning sign slides in like a note, then at the swell's start flies to the middle, growing and fading
                    if let Some(wn) = &s.warning {
                        let into = (ts.reach(vw) as f64 / v * 1000.0) as i32;
                        let a = tween(0.0, 1.0, tf, (o.start - ts.preempt) as f64, (o.start - (ts.preempt as f64 * 0.6) as i32) as f64, 0);
                        if tf < o.start as f64 {
                            let wx = tween(HIT_X + ts.reach(vw) as f32, HIT_X, tf, (o.start - into) as f64, o.start as f64, 0);
                            let p = wide(wx, HIT_Y);
                            blit(cv, wn, p.0, p.1, r, FIELD_UNIT, (255, 255, 255), a);
                        } else if tf < (o.start + 200) as f64 {
                            let k = ((tf - o.start as f64) / 200.0) as f32;
                            let p = wide(HIT_X + (256.0 - HIT_X) * k, HIT_Y + (196.0 - HIT_Y) * k);
                            blit(cv, wn, p.0, p.1, r, FIELD_UNIT * tween(1.0, 3.0, tf, o.start as f64, (o.start + 200) as f64, 1), (255, 255, 255), tween(1.0, 0.0, tf, o.start as f64, (o.start + 200) as f64, 0));
                        }
                    }
                    self.draw_swell(cv, ts, sp, &play, i, end, &ev_by_obj[i], tf, r, vw);
                }
            }
            if fail_at.is_some() { fall.push((from..cv.cmds.len(), Some(i as u32), 0.0)) }
            let _ = hit_at;
        }
        // drumroll counters (the score font at the hit position)
        for (i, o) in ts.objs[..last].iter().enumerate().filter(|(_, o)| o.kind == TaikoKind::Roll && o.start <= t && t <= o.end + 300) {
            let hits: Vec<i32> = ev_by_obj[i].iter().filter(|e| e.part == Part::Tick).map(|e| e.t).collect();
            if hits.is_empty() { continue }
            let last_hit = *hits.last().unwrap();
            let a = if tf > o.end as f64 { tween(0.6, 0.0, tf, o.end as f64, (o.end + 300) as f64, 0) } else { tween(1.0, 0.6, tf, last_hit as f64, (last_hit + 300) as f64, 0) };
            let (glyphs, gw) = text_layout(&sp.font, &hits.len().to_string(), false, sp.ini.overlap("ScoreOverlap") as f32);
            let k = FIELD_UNIT * 0.8;
            let gh = glyphs.first().map_or(0.0, |g| size(g.0).1);
            let (x0, y0) = (HIT_X - gw * k / 2.0, HIT_Y + FIELD_Y - gh * k / 2.0);
            for (g, gx) in glyphs { let (w1, h1) = size(g); blit(cv, g, (x0 + gx * k + w1 * k / 2.0) * r, (y0 + h1 * k / 2.0) * r, r, k, (255, 255, 255), a) }
        }
        // judgements over the hit position
        for e in self.judged.events.iter().filter(|e| e.part == Part::Circle && e.t <= t && t - e.t < 1100) {
            let Some(name) = judgement_name(e.code) else { continue };
            let Some((_, frames)) = s.judgements.iter().find(|j| j.0 == name) else { continue };
            let Some(img) = frames.first() else { continue };
            let dt = (t - e.t) as f64;
            let p = wide(HIT_X, HIT_Y);
            if e.code < 0 {
                if self.mods & osm_beatmap::score::Mods::RELAX != 0 { continue }
                let rot = self.draws.get(Fx::Miss, (e.t as u32 as u64) << 32 | e.obj as u64, |rr| vec![rr.next_single(-0.15, 0.15)])[0];
                let (a, sc, rot) = crate::skinned::miss_frame(dt as i32, rot);
                let sc = if frames.len() == 1 { if self.mods & 0x20 != 0 { tween(2.0, 6.0, dt, 0.0, 600.0, 0) } else { sc } } else { 1.0 };
                sprite(cv, img, p.0, p.1, r, FIELD_UNIT * sc, rot, (255, 255, 255), a, false);
            } else {
                if dt > 300.0 { continue }
                let a = if dt < 120.0 { tween(0.0, 1.0, dt, 0.0, 120.0, 0) } else { tween(1.0, 0.0, dt, 120.0, 300.0, 0) };
                // the pop: 0.6 → 1.1 by 96 ms, held, 1.1 → 0.9 (120..144), 0.9 → 1 (144..168)
                let sc = if frames.len() > 1 { 1.0 } else if dt < 96.0 { tween(0.6, 1.1, dt, 0.0, 96.0, 0) } else if dt < 120.0 { 1.1 } else if dt < 144.0 { tween(1.1, 0.9, dt, 120.0, 144.0, 0) } else { tween(0.9, 1.0, dt, 120.0, 168.0, 0) };
                let frame = if frames.len() > 1 { &frames[((dt / (1000.0 / 60.0)) as usize).min(frames.len() - 1)] } else { img };
                sprite(cv, frame, p.0, p.1, r, FIELD_UNIT * sc, 0.0, (255, 255, 255), a, false);
            }
        }
        // the drum panel over the lane's left end, its halves lighting on presses, the key names fading out at the start
        put_tl(cv, &s.bar_left, 0.0, 135.0, (0.625, 0.625), (255, 255, 255), 1.0, false);
        let (inner, outer): ([(f32, f32); 2], [(f32, f32); 2]) = if s.new_bar { ([(0.0, 135.0), (56.0, 135.0)], [(0.0, 135.0), (56.0, 135.0)]) } else { ([(18.0, 166.0), (54.0, 166.0)], [(8.0, 158.0), (53.0, 158.0)]) };
        for (k, bit, img, pos, flip) in [(0, tj::DON_L, &s.inner, inner[0], false), (1, tj::DON_R, &s.inner, inner[1], true), (2, tj::KAT_L, &s.outer, outer[0], true), (3, tj::KAT_R, &s.outer, outer[1], false)] {
            let _ = k;
            let Some(d) = play.drums.iter().rev().find(|d| d.keys & bit != 0 && d.t <= t) else { continue };
            let dt = tf - d.t as f64;
            let a = if dt < 80.0 { tween(0.0, 1.0, dt, 0.0, 80.0, 1) } else if dt < 100.0 { 1.0 } else { tween(1.0, 0.0, dt, 100.0, 150.0, 0) };
            put_tl(cv, img, pos.0, pos.1, (0.625, 0.625), (255, 255, 255), a, flip);
        }
        let _ = now;
    }

    /// The overlay frame for a note at `t`: two frames alternate with the beat (stable switches them from 50 combo on).
    fn taiko_overlay_frame<'a>(&self, frames: &'a [Sp], t: i32) -> Option<&'a Sp> {
        if frames.len() < 2 { return frames.first() }
        let combo = self.judged.combo_at(t).0;
        if combo < 50 { return frames.first() }
        let bl = self.taiko.as_ref().map_or(500.0, |ts| ts.beat_at(t));
        let m = if combo >= 150 { 2.0 } else { 1.0 };
        let open = (t as f64).rem_euclid(bl * 2.0 / m) >= bl / m;
        frames.get(if open { 0 } else { 1 })
    }

    /// A swell: the big circle in the middle under the lane with its shrinking ring and the hits left.
    #[allow(clippy::too_many_arguments)]
    fn draw_swell(&self, cv: &mut Canvas, ts: &TaikoScene, sp: &Sprites, play: &TaikoPlay, i: usize, end: i32, ev: &[&Event], tf: f64, r: f32, vw: f32) {
        let o = &ts.objs[i];
        let s = &ts.sprites;
        let cleared = ev.iter().find(|e| e.part == Part::Circle && e.code > 0).map(|e| e.t);
        let fade = |a: f32| {
            let a = a * tween(0.0, 1.0, tf, (o.start - 1) as f64, (o.start + 200) as f64, 0);
            match cleared { Some(c) => a * tween(1.0, 0.0, tf, c as f64, (c + 300) as f64, 0), None => a * tween(1.0, 0.0, tf, o.end as f64, (o.end + 240) as f64, 0) }
        };
        if tf < (o.start - 1) as f64 || fade(1.0) <= 0.0 { return }
        let centre = (320.0 * r, 264.0 * r);
        let hits: Vec<i32> = ev.iter().filter(|e| e.part == Part::Spin).map(|e| e.t).collect();
        let left = o.hits - hits.len() as i32;
        let last_hit = hits.last().copied();
        // the circle pops on each hit (to 0.94 at most, back to 0.8 over 400 ms), and on clearing grows by 0.05
        let mut sc = last_hit.map_or(0.8, |h| tween((0.8f32 + 0.02).min(0.94), 0.8, tf, h as f64, (h + 400) as f64, 1));
        if let Some(c) = cleared { sc = tween(sc, sc + 0.05, tf, c as f64, (c + 300) as f64, 1) }
        if let Some(c) = &s.spinner_circle { blit(cv, c, centre.0, centre.1, r, 0.625 * sc, (255, 255, 255), fade(1.0)) }
        if ts.mods & 8 == 0 && cleared.is_none() {
            if let Some(a) = &s.spinner_approach { blit(cv, a, centre.0, centre.1, r, 0.625 * tween(1.86 * 0.8, 0.1 * 0.8, tf, o.start as f64, end.max(o.start + 1) as f64, 0), (255, 255, 255), fade(1.0)) }
        }
        // the hits left (one more than needed), popping on each hit
        let text = (left + 1).max(0).to_string();
        let pop = last_hit.map_or(1.0, |h| tween(1.0, 1.6 - 0.6 * left as f32 / o.hits.max(1) as f32, tf, h as f64, (h + 60) as f64, 1));
        let (glyphs, gw) = text_layout(&sp.font, &text, false, sp.ini.overlap("ScoreOverlap") as f32);
        let k = 0.625 * pop;
        let gh = glyphs.first().map_or(0.0, |g| size(g.0).1);
        let (x0, y0) = (320.0 - gw * k / 2.0, 344.0 - gh * k / 2.0);
        for (g, gx) in glyphs { let (w1, h1) = size(g); blit(cv, g, (x0 + gx * k + w1 * k / 2.0) * r, (y0 + h1 * k / 2.0) * r, r, k, (255, 255, 255), fade(1.0)) }
        let _ = (play, vw);
    }

    /// The taiko layers drawn before the playfield: the scrolling banner above the lane (only without a storyboard), pass or fail.
    pub(crate) fn draw_taiko_banner(&self, cv: &mut Canvas, ts: &TaikoScene, t: i32, w: usize, h: usize) {
        if ts.storyboard { return }
        let r = h as f32 / 480.0;
        let vw = w as f32 / r;
        let passing = self.judged.events.iter().rev().find(|e| e.t <= t && e.code != 0).is_none_or(|e| e.code != tj::MISS);
        let Some(img) = (if passing { &ts.sprites.banner } else { &ts.sprites.banner_fail }) else { return };
        let (iw, ih) = size(img);
        let tw = iw * 0.625 * 1.4;
        // 1400 units every 34.4 s, from the lead-in's start
        let x0 = -((t + self.lead_in) as f64 * 1400.0 / 34400.0) as f32;
        let mut x = x0.rem_euclid(tw) - tw;
        while x < vw {
            blit(cv, img, (x + tw / 2.0) * r, ih * 0.625 * 1.4 / 2.0 * r, r, 0.625 * 1.4, (255, 255, 255), 1.0);
            x += tw;
        }
    }

    /// The taiko HUD pieces: notes flying from the hit position to the health bar, the mascot, the title bar under the lane.
    pub(crate) fn draw_taiko_hud(&self, cv: &mut Canvas, ts: &TaikoScene, sp: &Sprites, t: i32, w: usize, h: usize, layer_a: f32, bar_x: f32) {
        let Some(play) = self.judged.taiko.clone() else { return };
        let r = h as f32 / 480.0;
        let tf = t as f64;
        let s = &ts.sprites;
        // flying notes: per 60 Hz frame x eases 6.5 % toward the bar's end, the scale shrinks 3.5 %, y rises (169 − 7k) / 11.5; fading
        // out over 300 ms from the 15th frame, gone after the 29th
        for d in play.drums.iter().filter(|d| d.fly && d.t <= t && tf - (d.t as f64) < 600.0) {
            let Some(i) = d.obj else { continue };
            let o = &ts.objs[i];
            let n = ((tf - d.t as f64) / (1000.0 / 60.0)) as i32;
            if n > 28 { continue }
            let target = bar_x / r + 2.0;
            let x = target + (HIT_X - target) * 0.935f32.powi(n);
            let y = HIT_Y + FIELD_Y - (0..n).map(|k| (169 - 7 * k) as f32 / 11.5).sum::<f32>();
            let scale = if o.big { 1.0 } else { 0.65 } * 0.965f32.powi(n);
            let fade_from = d.t as f64 + 15.0 * 1000.0 / 60.0;
            let a = tween(1.0, 0.0, tf, fade_from, fade_from + 300.0, 0) * layer_a;
            let colour = if o.kind == TaikoKind::Roll { ROLL } else if o.don { DON } else { KAT };
            let (body, over) = if o.big { (&s.big, s.big_overlay.first()) } else { (&s.circle, s.overlay.first()) };
            if let Some(b) = body { sprite(cv, b, x * r, y * r, r, FIELD_UNIT * scale, 0.0, colour, a, false) }
            if let Some(ov) = over { sprite(cv, ov, x * r, y * r, r, FIELD_UNIT * scale, 0.0, (255, 255, 255), a, false) }
        }
        // a bold text (`px` tall) with its right edge / left edge at `x` px, vertically centred / top at `y` px
        let text = |cv: &mut Canvas, s: &str, px: f32, x: f32, y: f32, right: bool, a: f32| {
            let Some(font) = sp.label_font[2].as_ref() else { return };
            let img = ts.texts.lock().unwrap().entry((s.to_string(), px.to_bits())).or_insert_with(|| crate::select::text_image(font, s, px).map(Arc::new)).clone();
            let Some(img) = img else { return };
            let (iw, ih) = (img.w as f32, img.h as f32);
            let (cx, cy) = if right { (x - iw / 2.0, y) } else { (x + iw / 2.0, y + ih / 2.0) };
            if a > 0.0 { cv.cmds.push(crate::draw::Cmd::Sprite { img, cx: cx.round(), cy: cy.round(), w: iw, h: ih, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: a, additive: false }) }
        };
        // (shortcut: these start with the song's lead-in, stable's with the load finishing on the game clock)
        let from_load = (t + self.lead_in) as f64;
        // the title strip under the lane: black at 90 %, the title (bold 19) sliding in from the right edge to 5 units in (stable's skin-taiko
        // face; shortcut: Aller Bold here)
        if !ts.cinema {
            rect(cv, 0.0, 253.0 * r, w as f32, 36.0 * r, 0.9 * layer_a);
            let x = tween(-20.0, 5.0, from_load, 0.0, 500.0, 1);
            text(cv, &ts.title, 19.0 * h as f32 / 576.0, w as f32 - x * r, 271.0 * r, true, tween(0.0, 1.0, from_load, 0.0, 200.0, 0) * layer_a);
        }
        // the drum keys' names (bold 18), fading out over the first 5 s
        let ka = tween(1.0, 0.0, from_load, 0.0, 5000.0, 0) * layer_a;
        if ka > 0.0 {
            let n = if s.new_bar { 5.0 } else { 0.0 };
            for (k, (x, y)) in [(25.0, 185.0), (64.0, 185.0), (8.0, 158.0), (75.0, 158.0)].into_iter().enumerate() {
                text(cv, &ts.key_names[k], 18.0 * h as f32 / 576.0, (x + n) * r, y * r, false, ka);
            }
        }
        // the mascot above the drum: its idle / kiai / fail loop one frame per beat, the clear animation once
        let state = self.mascot_state(ts, t);
        let frames = &s.mascot[state.0];
        if !frames.is_empty() {
            let f = &frames[state.1 % frames.len()];
            let (fw, fh) = size(f);
            let k = 0.625 * 0.6;
            blit(cv, f, fw * k / 2.0 * r, (160.0 - fh * k / 2.0) * r, r, k, (255, 255, 255), layer_a);
        }
        let _ = (w, play.preempt);
    }

    /// The mascot's (animation, frame) at `t`: clear (once, 100 ms a frame) after a cleared swell, a combo milestone or the end; else
    /// fail after a miss, kiai in kiai time, idle; the loops advance a frame per beat.
    fn mascot_state(&self, ts: &TaikoScene, t: i32) -> (usize, usize) {
        const CLEAR: [usize; 15] = [0, 1, 2, 3, 4, 5, 6, 5, 6, 5, 4, 3, 2, 1, 0];
        let ev = &self.judged.events;
        let upto = ev.partition_point(|e| e.t <= t);
        let mut clear_at = None;
        for e in &ev[..upto] {
            let milestone = e.combo == 50 || (e.combo > 99 && e.combo % 100 == 0);
            if (e.code == tj::SWELL_CLEAR || (milestone && e.code > 0 && matches!(e.part, Part::Circle))) && clear_at.is_none_or(|c: i32| e.t >= c + 1500) { clear_at = Some(e.t) }
        }
        if let Some(c) = self.completed.filter(|&c| c <= t) { if clear_at.is_none_or(|x| c >= x + 1500) { clear_at = Some(c) } }
        if let Some(c) = clear_at { let k = ((t - c) / 100) as usize; if k < CLEAR.len() { return (3, CLEAR[k]) } }
        let failing = ev[..upto].iter().rev().find(|e| e.code != 0).is_some_and(|e| e.code == tj::MISS);
        let bl = ts.beat_at(t).max(1.0);
        let frame = ((t as f64) / bl).floor().max(0.0) as usize;
        (if failing { 2 } else if self.kiai_at(t) { 1 } else { 0 }, frame)
    }

    /// Makes this a taiko play's scene (or not): no warning arrows, countdown or spinner covers.
    pub fn set_taiko(&mut self, t: Option<TaikoScene>) {
        if t.is_some() { self.spinner_spans.clear(); self.warnings.clear(); self.countdown = None }
        self.taiko = t;
        self.ev = self.event_cache();
    }
    pub fn taiko(&self) -> Option<&TaikoScene> { self.taiko.as_ref() }
}

/// A flat black rectangle (screen px).
pub(crate) fn rect(cv: &mut Canvas, x: f32, y: f32, w: f32, h: f32, alpha: f32) {
    cv.cmds.push(crate::draw::Cmd::Tris { pts: vec![(x, y), (x + w, y), (x, y + h), (x + w, y), (x + w, y + h), (x, y + h)], rgb: [0.0; 3], alpha, additive: false });
}

/// When tick `k` of a drumroll was taken: the hits take, in order, the first untaken tick within half a spacing of their time.
fn tick_consumed(o: &TaikoObject, k: usize, hits: &[i32]) -> Option<i32> {
    let mut taken = vec![false; o.ticks.len()];
    for &h in hits {
        if let Some(j) = o.ticks.iter().zip(&taken).position(|(&p, &c)| (((p - h).abs()) as f64) < o.tick_spacing / 2.0 && !c) {
            taken[j] = true;
            if j == k { return Some(h) }
        }
    }
    None
}

/// A drumroll's colour at `t`: yellow, reddening while hit fast (stable's per-60 Hz smoothing of +2 per hit, −0.2 per frame).
fn roll_colour(o: &TaikoObject, ev: &[&Event], t: f64) -> Rgb {
    let hits: Vec<i32> = ev.iter().filter(|e| e.part == Part::Tick).map(|e| e.t).collect();
    if hits.is_empty() || t < o.start as f64 { return ROLL }
    let frame = 1000.0 / 60.0;
    let (mut prev, mut smooth) = (0f32, 0f32);
    let mut k = 0;
    let mut ft = hits[0] as f64;
    while ft <= t {
        while k < hits.len() && (hits[k] as f64) <= ft { prev += 2.0; k += 1 }
        if smooth < prev { smooth += 0.4 } else { smooth = prev }
        prev = (prev - 0.2).max(0.0);
        ft += frame;
    }
    let rate = (1.0 - smooth / 10.0).max(0.0);
    (252, (184.0 * rate) as u8, (6.0 * rate) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn judgement_names() {
        assert_eq!(judgement_name(tj::GREAT | tj::BIG), Some("hit300k"));
        assert_eq!(judgement_name(tj::GOOD | tj::FIRST_HIT), Some("hit100"));
        assert_eq!(judgement_name(tj::MISS), Some("hit0"));
        assert_eq!(judgement_name(tj::SWELL_MISS), None);
        assert_eq!(judgement_name(tj::SWELL_CLEAR), None);
    }
}
