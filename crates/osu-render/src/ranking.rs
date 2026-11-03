//! Ranking (results) screen, solo osu! mode: layout, timings, input, count items, HP graph and
//! grade. Positions are stable's 640x480 space: field 6 = from the left, field 8 = x from
//! the right edge; every texture at 0.625 / its skin scale. T0 = screen start + 300 ms.
//! - Background: the beatmap's, darkness easing to 0.4 (brightness 0.6 on every mode change) by Δ·0.04 a frame.
//! - `ranking-background-overlay` (built-in, field 8 Centre (180, 200), additive, depth 0.05) turning once per 20 s.
//! - `ranking-panel` TopLeft (0, 64) depth 0.2; `ranking-graph` (160, 380) 0.8; black bar (vw × 60, α 0.8, depth 0.99) with
//!   "Artist - Title [Version]" 22 at (0, 0), "Beatmap by X" 16 at (1, 20), "Played by X on <date>." 16 at (1, 34); `ranking-title` field 8
//!   TopRight (20, 0).
//! - Score: FontScore "{0:00000000}" Centre (220, 94), scale 1.3, spacing −2, fixed width (digit cells of `score-5`'s width); digit i
//!   shows the real value once (now − T0) / 500 > i, the others a random 0..8 each frame.
//! - Counts: hit300 (40,160), hit100 (40,220), hit50 (40,280), hit300g (240,160), hit100k (240,220), hit0 (240,280): sprite
//!   Centre, scale 1 → 0.5 + fade in over [T0 + 300 + 300k, +300] (ease in); "{n}x" (FontScore, scale 1.12, TopLeft (x + 40, y − 16))
//!   slides 40 in from the left + fades over [T0 + 500 + 300k, +300] (ease out). `ranking-maxcombo` TopLeft (5, 300) with "{combo}x" at
//!   (15, 330), `ranking-accuracy` (182, 300) with "{acc:0.00}%" at (194, 330), `ranking-perfect` (260, 430) scale 1.1 → 1 (+300 ms) when
//!   max combo ≥ the map's.
//! - Grade `ranking-<G>` field 8 Centre (120, 200): scale 2 → 1 + fade over [T0 + N, +1000] (ease in), N = 300 + 300·items; better than C:
//!   an additive copy scales 1 → 1.05 and fades out over [+1000, +3400] (ease out); a full-screen additive white flash 0.5 → 0 over the same
//!   start + 1400.
//! - HP graph: the samples (thinned to ≤ 100) in (165, 385, 186, 86), YellowGreen while HP > 50 %, else Red, drawn along its length over 4 s.
//! - Mods `selection-mod-*` field 8 Centre (40 + 20i, 260): scale 2 → 1 + fade over [start + 500i, +400] (ease out); one slot per `Mods`
//!   enum value the mods overlap, composites included (they have no texture and leave a gap), DT hidden under NC, SD under PF.
//! - Retry (`pause-retry`, the default skin's) field 8 CentreRight (0, 360), Replay (`pause-replay`) below it at +60: α 0.7, hover → 1 over 200.
//! - Input: a click, Enter or Space within 5 s of T0 jumps every animation to its end (the first Replay click only does that);
//!   Retry → "menuhit" + play again; Replay → "menuhit" + watch; Esc / back button → "menuback" + song select.
//! Not ported: online ranking panel, F2 save replay, the hit-error / unstable-rate tooltip on the graph, taiko / catch / mania layouts.
use crate::draw::{Canvas, Cmd};
use crate::skinned::{ease_out, Sp};
use osu_assets::{Image, Resources, SkinLookup};
use osu_beatmap::judge::Judged;
use std::{collections::HashMap, sync::Arc};

/// stable's score object, osu! mode.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Score {
    pub n300: i32, pub n100: i32, pub n50: i32, pub geki: i32, pub katu: i32, pub miss: i32,
    pub max_combo: i32, pub score: i32, pub mods: i32,
    /// max combo ≥ the map's (base ruleset)
    pub perfect: bool,
    /// HP graph samples (song ms, HP / 200), one per judgement in `0x1F000706` (hits and misses; Player)
    pub hp: Vec<(f32, f32)>,
    /// "Artist - Title [Version]", mapper, player, date shown
    pub title: String, pub creator: String, pub player: String, pub date: String,
}

impl Score {
    /// `map_max`: the map's max combo (a perfect play's).
    pub fn from_judged(j: &Judged, map_max: i32, mods: i32) -> Self {
        let last = j.events.last();
        let mut s = Score { mods, score: last.map_or(0, |e| e.score), max_combo: j.events.iter().map(|e| e.combo).max().unwrap_or(0), ..Default::default() };
        if let Some(e) = last { (s.n300, s.n100, s.n50, s.miss) = (e.n300, e.n100, e.n50, e.miss) }
        for e in &j.events {
            // base ruleset handler: 514 / 1026 count a katu, 1028 a geki
            match e.code { 514 | 1026 => s.katu += 1, 1028 => s.geki += 1, _ => {} }
            if e.code & 0x1F00_0706 > 0 { s.hp.push((e.t as f32, (e.hp / 200.0).min(1.0) as f32)) }
        }
        s.perfect = map_max - s.max_combo <= 0;
        s
    }

    /// (50·n50 + 100·n100 + 300·n300) / (300·total), f32 like stable
    pub fn accuracy(&self) -> f32 {
        (50 * self.n50 + 100 * self.n100 + 300 * self.n300) as f32 / (300 * (self.n300 + self.n100 + self.n50 + self.miss)) as f32
    }

    /// The grade of a passed play.
    pub fn grade(&self) -> &'static str {
        let total = (self.n300 + self.n100 + self.n50 + self.miss) as f32;
        let (r300, r50) = (self.n300 as f32 / total, self.n50 as f32 / total);
        let hidden = self.mods & (8 | 1024) != 0;
        if r300 == 1.0 { return if hidden { "XH" } else { "X" } }
        if r300 as f64 > 0.9 && r50 as f64 <= 0.01 && self.miss == 0 { return if hidden { "SH" } else { "S" } }
        if (r300 as f64 > 0.8 && self.miss == 0) || r300 as f64 > 0.9 { return "A" }
        if (r300 as f64 > 0.7 && self.miss == 0) || r300 as f64 > 0.8 { return "B" }
        if r300 as f64 > 0.6 { "C" } else { "D" }
    }
}

/// The map's max combo: a perfect play's.
pub fn map_max_combo(bm: &osu_beatmap::Beatmap, mods: i32) -> i32 {
    osu_beatmap::judge::judge(bm, mods, &osu_beatmap::judge::auto_inputs(bm, mods)).events.iter().map(|e| e.combo).max().unwrap_or(0)
}

/// `Enum.GetValues(typeof(Mods))` order (by value, composites included), lowercased for `selection-mod-<name>`.
const MODS: [(i32, &str); 34] = [(1, "nofail"), (2, "easy"), (4, "touchdevice"), (8, "hidden"), (16, "hardrock"), (32, "suddendeath"), (64, "doubletime"),
    (128, "relax"), (256, "halftime"), (512, "nightcore"), (1024, "flashlight"), (2048, "autoplay"), (4096, "spunout"), (8192, "relax2"), (16384, "perfect"),
    (0x8000, "key4"), (0x10000, "key5"), (0x20000, "key6"), (0x40000, "key7"), (0x80000, "key8"), (0x100000, "fadein"), (0x100458, "scoreincreasemods"),
    (0x200000, "random"), (0x400000, "cinema"), (0x800000, "target"), (0x1000000, "key9"), (0x2000000, "keycoop"), (0x4000000, "key1"), (0x8000000, "key3"),
    (0x10000000, "key2"), (0x1F0F8000, "keymod"), (0x20000000, "scorev2"), (0x40000000, "mirror"), (0x5F1FB4BB, "freemodallowed")];

/// Mod icon names shown for `mods`, in slot order (a composite keeps its slot though no texture exists for it).
pub fn mod_slots(mods: i32) -> Vec<&'static str> {
    MODS.iter().filter(|&&(v, _)| mods & v > 0 && !(v == 64 && mods & 512 > 0) && !(v == 32 && mods & 16384 > 0)).map(|m| m.1).collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action { None, Retry, Replay, Back }

/// A count item: sprite (origin, scale from → to, depth, transform start) and its "{n}x" text (at, start).
struct Item { sp: Option<Sp>, pos: (f32, f32), origin: (f32, f32), scale: (f32, f32), depth: f32, at: f64, text: Option<(String, (f32, f32), f64)> }

pub struct Ranking {
    s: Score,
    /// showing a watched replay's result: no Retry
    replay_view: bool,
    panel: Option<Sp>, graph: Option<Sp>, title_sp: Option<Sp>, overlay: Option<Sp>, grade: Option<Sp>, retry: Option<Sp>, replay: Option<Sp>,
    mods: Vec<Option<Sp>>, glyphs: Vec<(char, Sp)>,
    items: Vec<Item>,
    fonts: [Option<fontdue::Font>; 2], text: HashMap<(String, u32), Arc<Image>>,
    /// screen start, T0, grade start (T0 + N); skipped and the score digits' clock (T0, or skip time − 7000)
    created: f64, t0: f64, grade_at: f64, skipped: bool, digits_t0: f64,
    /// Retry / Replay hover: (hovered, since, alpha then)
    hover: [(bool, f64, f32); 2],
    back: crate::back::BackButton,
    /// (beat index, beat length) of the music, set by the caller each frame (the back chevron's heartbeat)
    pub beat: Option<(i64, f64)>,
    prev_buttons: i32, rng: u64,
    bg: Option<Arc<Image>>, dark: (f32, f64),
    /// HP graph segments (virtual units), green
    segs: Vec<((f32, f32), (f32, f32), bool)>,
}

fn prog(now: f64, t: f64, ms: f64) -> f32 { ((now - t) / ms).clamp(0.0, 1.0) as f32 }
fn ease_in(x: f32) -> f32 { x * x }

const GREEN: [f32; 3] = [154.0, 205.0, 50.0];
const RED: [f32; 3] = [255.0, 0.0, 0.0];

impl Ranking {
    /// `replay_view`: the result of a watched replay; `has_replay`: the score has replay frames (shows Replay); `dark`: the background's darkness
    /// when the screen opens.
    #[allow(clippy::too_many_arguments)]
    pub fn new(s: Score, skin: &SkinLookup, res: &[&Resources], now: f64, replay_view: bool, has_replay: bool, bg: Option<Arc<Image>>, dark: f32) -> Self {
        let get = |n: &str| skin.find(n).map(|f| Sp { img: Arc::new(f.img), scale: f.scale });
        let font = |n: &str| res.iter().find_map(|r| r.bytes(n)).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
        let t0 = now + 300.0;
        let mut items = vec![];
        let mut k = 0.0;
        let mut add = |sp: Option<Sp>, pos: (f32, f32), origin, scale, depth, delay: f64, text: Option<(String, (f32, f32))>| {
            let num = 300.0 + 300.0 * k;
            items.push(Item { sp, pos, origin, scale, depth, at: t0 + num + delay, text: text.map(|(s, p)| (s, p, t0 + num + 200.0)) });
            k += 1.0;
        };
        // shortcut: osu! mode only; taiko / catch / mania use their own judgement sprites and counts
        for (n, pos, v) in [("hit300", (40.0, 160.0), s.n300), ("hit100", (40.0, 220.0), s.n100), ("hit50", (40.0, 280.0), s.n50),
            ("hit300g", (240.0, 160.0), s.geki), ("hit100k", (240.0, 220.0), s.katu), ("hit0", (240.0, 280.0), s.miss)] {
            // new-style skins put the text 16 up (25 for old ones)
            add(get(n), pos, (0.5, 0.5), (1.0, 0.5), 0.9, 0.0, Some((format!("{v}x"), (pos.0 + 40.0, pos.1 - 16.0))));
        }
        add(get("ranking-maxcombo"), (5.0, 300.0), (0.0, 0.0), (1.0, 1.0), 0.81, 0.0, Some((format!("{}x", s.max_combo), (15.0, 330.0))));
        add(get("ranking-accuracy"), (182.0, 300.0), (0.0, 0.0), (1.0, 1.0), 0.81, 0.0, Some((format!("{:.2}%", s.accuracy() * 100.0), (194.0, 330.0))));
        if s.perfect { add(get("ranking-perfect"), (260.0, 430.0), (0.5, 0.5), (1.1, 1.0), 0.99, 300.0, None) }
        let grade_at = t0 + 300.0 + 300.0 * k;
        let glyphs = ('0'..='9').map(|c| (c, format!("score-{c}"))).chain([('.', "score-dot".into()), ('%', "score-percent".into()), ('x', "score-x".into())])
            .filter_map(|(c, n)| get(&n).map(|g| (c, g))).collect();
        let segs = graph_segments(&s.hp, (165.0, 385.0, 186.0, 86.0));
        Self { replay_view, panel: get("ranking-panel"), graph: get("ranking-graph"), title_sp: get("ranking-title"), overlay: get("ranking-background-overlay"),
            grade: get(&format!("ranking-{}", s.grade())),
            // `ranking-retry` / `ranking-replay` are skipped for the new-style default skin: the pause buttons stand in
            retry: get("pause-retry"), replay: if has_replay { get("pause-replay") } else { None },
            mods: mod_slots(s.mods).iter().map(|n| get(&format!("selection-mod-{n}"))).collect(), glyphs, items,
            fonts: [font("Aller"), font("Aller_Lt")], text: HashMap::new(), created: now, t0, grade_at, skipped: false, digits_t0: t0,
            hover: [(false, f64::MIN, 0.7); 2], back: crate::back::BackButton::new(skin, res), beat: None, prev_buttons: !0, rng: now.to_bits() | 1,
            bg, dark: (dark, f64::NAN), segs, s }
    }

    /// Within 5 s of T0 the first call jumps every animation to its end and returns false.
    fn try_skip(&mut self, now: f64) -> bool {
        if now - self.t0 < 5000.0 && !self.skipped { self.skipped = true; self.digits_t0 = now - 7000.0; return false }
        true
    }

    /// The watched-replay result opens with the animations done.
    pub fn skip(&mut self, now: f64) { self.try_skip(now); }

    /// Retry (if any) then Replay (if any): (button, y)
    fn buttons(&self) -> Vec<(usize, f32)> {
        let mut v = vec![];
        let mut y = 360.0;
        if !self.replay_view { v.push((0, y)); y += 60.0 }
        if self.replay.is_some() { v.push((1, y)) }
        v
    }

    fn button_sp(&self, i: usize) -> Option<&Sp> { if i == 0 { self.retry.as_ref() } else { self.replay.as_ref() } }

    fn button_alpha(&self, i: usize, now: f64) -> f32 {
        let (h, t, from) = self.hover[i];
        if h { from + (1.0 - from) * prog(now, t, 200.0) } else { from + (0.7 - from) * prog(now, t, 200.0) }
    }

    /// One frame. `mouse` in window px, `buttons` held mouse buttons, `keys`: '\n' (Enter / Space), '\x1b' (Esc). `taken`: another layer
    /// has the mouse. Sounds to play, and what to do next.
    pub fn update(&mut self, now: f64, mouse: (f32, f32), buttons: i32, keys: &[char], (w, h): (usize, usize), taken: bool) -> (Vec<&'static str>, Action) {
        let r = h as f32 / 480.0;
        let vw = w as f32 / r;
        let m = (mouse.0 / r, mouse.1 / r);
        let buttons = if taken { 0 } else { buttons };
        let press = buttons & !self.prev_buttons != 0;
        self.prev_buttons = buttons;
        let mut sounds = vec![];
        let (_, back) = self.back.update(now, if taken { (-1e4, -1e4) } else { m }, press, self.beat, &mut sounds);
        if back { return (sounds, Action::Back) }
        let mut hit = None;
        for (i, y) in self.buttons() {
            let Some(sp) = self.button_sp(i) else { continue };
            let (bw, bh) = (sp.img.w as f32 / sp.scale as f32 * 0.625, sp.img.h as f32 / sp.scale as f32 * 0.625);
            let hov = !taken && m.0 >= vw - bw && m.0 < vw && (m.1 - y).abs() < bh / 2.0;
            if hov != self.hover[i].0 { self.hover[i] = (hov, now, self.button_alpha(i, now)) }
            if hov { hit = Some(i) }
        }
        if press {
            match hit {
                Some(0) => { self.try_skip(now); sounds.push("menuhit"); return (sounds, Action::Retry) }
                Some(_) => if self.try_skip(now) { sounds.push("menuhit"); return (sounds, Action::Replay) }
                None => { self.try_skip(now); }
            }
        }
        for &k in keys {
            match k {
                '\x1b' => { sounds.push("menuback"); return (sounds, Action::Back) }
                '\n' => { self.try_skip(now); }
                _ => {}
            }
        }
        (sounds, Action::None)
    }

    /// Transform progress in [start, start + ms] (every transform is at its end once skipped).
    fn tf(&self, now: f64, start: f64, ms: f64) -> f32 { if self.skipped { 1.0 } else { prog(now, start, ms) } }

    fn text_img(&mut self, s: &str, size: f32, h: f32) -> Option<Arc<Image>> {
        // pSpriteText: Aller Light from 20 px, Aller below
        let pt = size * h / 768.0;
        let key = (s.to_string(), (pt * 4.0) as u32);
        if let Some(i) = self.text.get(&key) { return Some(i.clone()) }
        let font = self.fonts[(pt >= 20.0) as usize].as_ref().or(self.fonts[0].as_ref())?;
        let img = Arc::new(crate::select::text_image(font, s, pt * 4.0 / 3.0)?);
        self.text.insert(key, img.clone());
        Some(img)
    }

    /// FontScore text at virtual (x, y): `mult` = 0.625 · scale; `spacing` = the overlap (negative spreads); `fixed`: digits in cells of
    /// `score-5`'s width. Origin (ax, ay) of the text's box.
    #[allow(clippy::too_many_arguments)]
    fn score_text(&self, out: &mut Vec<(f32, Cmd)>, depth: f32, s: &str, (x, y): (f32, f32), (ax, ay): (f32, f32), mult: f32, spacing: f32, fixed: bool, alpha: f32, r: f32) {
        if alpha <= 0.0 { return }
        let lw = |g: &Sp| g.img.w as f32 / g.scale as f32;
        let gs: Vec<&Sp> = s.chars().filter_map(|c| self.glyphs.iter().find(|g| g.0 == c).map(|g| &g.1)).collect();
        let Some(first) = gs.first() else { return };
        let cell = self.glyphs.iter().find(|g| g.0 == '5').map_or(40.0, |g| lw(&g.1));
        let mut xs = vec![];
        let mut cur = 0.0;
        for (i, g) in gs.iter().enumerate() {
            if fixed { xs.push(cur + ((cell - lw(g)) / 2.0).max(0.0)); cur += cell - spacing } else {
                if i > 0 { cur -= spacing }
                xs.push(cur);
                cur += lw(g);
            }
        }
        let (tw, th) = (cur * mult, first.img.h as f32 / first.scale as f32 * mult);
        let (ox, oy) = (x - tw * ax, y - th * ay);
        for (g, gx) in gs.iter().zip(xs) {
            let (gw, gh) = (lw(g) * mult * r, g.img.h as f32 / g.scale as f32 * mult * r);
            out.push((depth, Cmd::Sprite { img: g.img.clone(), cx: (ox + gx * mult) * r + gw / 2.0, cy: oy * r + gh / 2.0, w: gw, h: gh, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha, additive: false }));
        }
    }

    pub fn draw(&mut self, now: f64, (w, h): (usize, usize)) -> Canvas {
        let mut cv = Canvas::new(w, h, 0);
        let r = h as f32 / 480.0;
        let vw = w as f32 / r;
        // background manager: darkness → 0.4 by Δ·min(1, frame ratio)·0.04 a frame, snapping within 0.001; not drawn from 0.99
        let (d, last) = &mut self.dark;
        let diff = 0.4 - *d;
        *d = if diff.abs() > 0.001 { *d + diff * if last.is_nan() { 0.0 } else { ((now - *last) / (1000.0 / 60.0)).clamp(0.0, 1.0) as f32 * 0.04 } } else { 0.4 };
        *last = now;
        if let Some(img) = self.bg.clone().filter(|_| *d < 0.99) {
            let s = (w as f32 / img.w as f32).max(h as f32 / img.h as f32);
            cv.cmds.push(Cmd::Sprite { cx: w as f32 / 2.0, cy: h as f32 / 2.0, w: img.w as f32 * s, h: img.h as f32 * s, img, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0 - *d; 3], alpha: 1.0, additive: false });
        }
        // a sprite at virtual (x, y) (`right`: x from the right edge), origin (ax, ay)
        let sprite = |sp: &Sp, (x, y): (f32, f32), right: bool, (ax, ay): (f32, f32), scale: f32, ang: f32, rgb: [f32; 3], alpha: f32, additive: bool| {
            let k = 0.625 * scale / sp.scale as f32 * r;
            let (sw, sh) = (sp.img.w as f32 * k, sp.img.h as f32 * k);
            let x = if right { vw - x } else { x };
            Cmd::Sprite { img: sp.img.clone(), cx: x * r - sw * ax + sw / 2.0, cy: y * r - sh * ay + sh / 2.0, w: sw, h: sh, ang, uv: [0.0, 0.0, 1.0, 1.0], tint: rgb.map(|v| v / 255.0), alpha, additive }
        };
        // its own sprite manager, drawn first
        if let Some(o) = &self.overlay {
            let ang = (((now - self.created) % 20000.0) / 20000.0) as f32 * std::f32::consts::TAU;
            cv.cmds.push(sprite(o, (180.0, 200.0), true, (0.5, 0.5), 1.0, ang, [255.0; 3], 1.0, true));
        }
        // the scroll container's manager, by depth (ties in creation order)
        let mut out: Vec<(f32, Cmd)> = vec![];
        if let Some(p) = &self.panel { out.push((0.2, sprite(p, (0.0, 64.0), false, (0.0, 0.0), 1.0, 0.0, [255.0; 3], 1.0, false))) }
        if let Some(g) = &self.graph { out.push((0.8, sprite(g, (160.0, 380.0), false, (0.0, 0.0), 1.0, 0.0, [255.0; 3], 1.0, false))) }
        for it in &self.items {
            if let Some(sp) = &it.sp {
                let p = ease_in(self.tf(now, it.at, 300.0));
                out.push((it.depth, sprite(sp, it.pos, false, it.origin, it.scale.0 + (it.scale.1 - it.scale.0) * p, 0.0, [255.0; 3], p, false)));
            }
            if let Some((s, pos, at)) = &it.text {
                let p = ease_out(self.tf(now, *at, 300.0));
                self.score_text(&mut out, 0.8, s, (pos.0 - 40.0 * (1.0 - p), pos.1), (0.0, 0.0), 0.625 * 1.12, 2.0, false, p, r);
            }
        }
        // score: digits revealed one per 500 ms, the rest random 0..8 every frame
        let shown = ((now - self.digits_t0) / 500.0).trunc() as i64;
        let real = format!("{:08}", self.s.score);
        let digits: String = real.chars().enumerate().map(|(i, c)| if (i as i64) < shown { c } else {
            self.rng ^= self.rng << 13; self.rng ^= self.rng >> 7; self.rng ^= self.rng << 17;
            char::from(b'0' + (self.rng % 9) as u8)
        }).collect();
        self.score_text(&mut out, 0.8, &digits, (220.0, 94.0), (0.5, 0.5), 0.625 * 1.3, -2.0, true, 1.0, r);
        if let Some(g) = &self.grade {
            let p = ease_in(self.tf(now, self.grade_at, 1000.0));
            out.push((0.9, sprite(g, (120.0, 200.0), true, (0.5, 0.5), 2.0 - p, 0.0, [255.0; 3], p, false)));
            if matches!(self.s.grade(), "XH" | "SH" | "X" | "S" | "A" | "B") {
                let q = ease_out(self.tf(now, self.grade_at + 1000.0, 2400.0));
                // TransparentWhite until its transforms start
                let a = if self.skipped || now >= self.grade_at + 1000.0 { 1.0 - q } else { 0.0 };
                out.push((0.91, sprite(g, (120.0, 200.0), true, (0.5, 0.5), 1.0 + 0.05 * q, 0.0, [255.0; 3], a, true)));
            }
        }
        for (i, m) in self.mods.iter().enumerate() {
            let Some(m) = m else { continue };
            let p = ease_out(self.tf(now, self.created + 500.0 * i as f64, 400.0));
            out.push((0.92 + 1e-5 * i as f32, sprite(m, (40.0 + 20.0 * i as f32, 260.0), true, (0.5, 0.5), 2.0 - p, 0.0, [255.0; 3], p, false)));
        }
        for (i, y) in self.buttons() {
            if let Some(b) = self.button_sp(i) { out.push((0.94, sprite(b, (0.0, y), true, (1.0, 0.5), 1.0, 0.0, [255.0; 3], self.button_alpha(i, now), false))) }
        }
        out.push((0.99, Cmd::Tris { pts: vec![(0.0, 0.0), (vw * r, 0.0), (vw * r, 60.0 * r), (0.0, 0.0), (vw * r, 60.0 * r), (0.0, 60.0 * r)], rgb: [0.0; 3], alpha: 0.8, additive: false }));
        for (s, size, pos) in [(self.s.title.clone(), 22.0, (0.0, 0.0)), (format!("Beatmap by {}", self.s.creator), 16.0, (1.0, 20.0)),
            (format!("Played by {} on {}.", self.s.player, self.s.date), 16.0, (1.0, 34.0))] {
            if let Some(img) = self.text_img(&s, size, h as f32) {
                let (iw, ih) = (img.w as f32, img.h as f32);
                out.push((0.991, Cmd::Sprite { img, cx: (pos.0 * r).round() + iw / 2.0, cy: (pos.1 * r).round() + ih / 2.0, w: iw, h: ih, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: 1.0, additive: false }));
            }
        }
        if let Some(t) = &self.title_sp { out.push((0.991, sprite(t, (20.0, 0.0), true, (1.0, 0.0), 1.0, 0.0, [255.0; 3], 1.0, false))) }
        // HP graph (depth 0.85), drawn along its length over 4 s from T0; before T0 the negative length draws a short stub backwards, like stable
        let total: f32 = self.segs.iter().map(|s| seg_len(s.0, s.1)).sum();
        let mut left = total * ((now - self.t0) / 4000.0).min(1.0) as f32;
        for &(a, b, green) in &self.segs {
            let l = seg_len(a, b);
            let end = if l < left { b } else { let k = left / l.max(1e-6); (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k) };
            out.push((0.85, line(a, end, r, if green { GREEN } else { RED })));
            if l >= left { break }
            left -= l;
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        cv.cmds.extend(out.into_iter().map(|c| c.1));
        // the last manager: back button, then the white flash (removed by a skip)
        self.back.draw(&mut cv, now, 1.0);
        if !self.skipped && now >= self.grade_at + 1000.0 {
            cv.rect(0.0, 0.0, w as f32, h as f32, [255.0; 3], 0.5 * (1.0 - prog(now, self.grade_at + 1000.0, 1400.0)), true);
        }
        cv
    }
}

fn seg_len(a: (f32, f32), b: (f32, f32)) -> f32 { (b.0 - a.0).hypot(b.1 - a.1) }

/// A graph line in screen px. shortcut: 2 px either side, square ends (stable's line renderer "StandardNoGradient", width 2, unverified units).
fn line(a: (f32, f32), b: (f32, f32), r: f32, rgb: [f32; 3]) -> Cmd {
    let (a, b) = ((a.0 * r, a.1 * r), (b.0 * r, b.1 * r));
    let l = seg_len(a, b).max(1e-6);
    let (nx, ny) = (-(b.1 - a.1) / l * 2.0, (b.0 - a.0) / l * 2.0);
    let p = [(a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny), (b.0 - nx, b.1 - ny), (a.0 - nx, a.1 - ny)];
    Cmd::Tris { pts: vec![p[0], p[1], p[2], p[0], p[2], p[3]], rgb, alpha: 1.0, additive: false }
}

/// ctor: the samples thinned to ≤ 100 (every other one removed from the end, repeatedly), mapped into `rect` (x, y, w, h);
/// a segment is green when its end sample is above half HP.
fn graph_segments(hp: &[(f32, f32)], (rx, ry, rw, rh): (f32, f32, f32, f32)) -> Vec<((f32, f32), (f32, f32), bool)> {
    let (Some(first), Some(last)) = (hp.first(), hp.last()) else { return vec![] };
    if last.0 <= first.0 { return vec![] }
    let k = rw / (last.0 - first.0);
    let mut pts = hp.to_vec();
    while pts.len() > 100 {
        let mut i = pts.len() as i64 - 1;
        while i >= 0 && (i as usize) < pts.len() { pts.remove(i as usize); i -= 2 }
    }
    let map = |p: (f32, f32)| ((p.0 - first.0) * k + rx, (1.0 - p.1) * rh + ry);
    pts.windows(2).map(|w| (map(w[0]), map(w[1]), w[1].1 > 0.5)).collect()
}

/// "M/d/yyyy h:mm:ss tt" (.NET's en-US general format of `DateTime.ToLocalTime()`) for unix seconds `t`.
/// shortcut: local time via libc on unix only (UTC elsewhere), en-US format whatever the user's locale.
pub fn date_string(t: i64) -> String {
    #[cfg(unix)]
    let (y, mo, d, hh, mi, ss) = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        let tt = t as libc::time_t;
        libc::localtime_r(&tt, &mut tm);
        (tm.tm_year as i64 + 1900, tm.tm_mon as i64 + 1, tm.tm_mday as i64, tm.tm_hour as i64, tm.tm_min as i64, tm.tm_sec as i64)
    };
    #[cfg(not(unix))]
    let (y, mo, d, hh, mi, ss) = {
        // civil-from-days (Howard Hinnant)
        let (days, secs) = (t.div_euclid(86400), t.rem_euclid(86400));
        let z = days + 719468;
        let era = z.div_euclid(146097);
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let mo = if mp < 10 { mp + 3 } else { mp - 9 };
        (yoe + era * 400 + (mo <= 2) as i64, mo, d, secs / 3600, secs / 60 % 60, secs % 60)
    };
    format!("{mo}/{d}/{y} {}:{mi:02}:{ss:02} {}", if hh % 12 == 0 { 12 } else { hh % 12 }, if hh < 12 { "AM" } else { "PM" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(n300: i32, n100: i32, n50: i32, miss: i32, mods: i32) -> Score { Score { n300, n100, n50, miss, mods, ..Default::default() } }

    #[test]
    fn grades_follow_stable() {
        assert_eq!(score(100, 0, 0, 0, 0).grade(), "X");
        assert_eq!(score(100, 0, 0, 0, 8).grade(), "XH");
        assert_eq!(score(95, 5, 0, 0, 0).grade(), "S");
        assert_eq!(score(95, 3, 2, 0, 1024).grade(), "A"); // 2 % 50s: no S
        assert_eq!(score(95, 4, 0, 1, 0).grade(), "A"); // a miss: no S
        assert_eq!(score(85, 15, 0, 0, 0).grade(), "A");
        assert_eq!(score(85, 14, 0, 1, 0).grade(), "B");
        assert_eq!(score(65, 35, 0, 0, 0).grade(), "C");
        // f32 ratio widened to f64: exactly 60 % is 0.6000000238 > 0.6, a C in stable too
        assert_eq!(score(60, 40, 0, 0, 0).grade(), "C");
        assert_eq!(score(59, 41, 0, 0, 0).grade(), "D");
        assert!((score(1, 1, 1, 1, 0).accuracy() - 450.0 / 1200.0).abs() < 1e-6);
    }

    #[test]
    fn mod_slots_keep_composites_and_hide_implied() {
        assert_eq!(mod_slots(8 | 16), ["hidden", "hardrock", "scoreincreasemods", "freemodallowed"]);
        assert_eq!(mod_slots(64 | 512), ["nightcore", "scoreincreasemods"]);
        // PF carries the SD bit, so FreeModAllowed overlaps it
        assert_eq!(mod_slots(32 | 16384), ["perfect", "freemodallowed"]);
        assert!(mod_slots(0).is_empty());
    }

    #[test]
    fn graph_thins_and_colours() {
        let hp: Vec<(f32, f32)> = (0..250).map(|i| (i as f32, if i < 125 { 1.0 } else { 0.2 })).collect();
        let s = graph_segments(&hp, (0.0, 0.0, 100.0, 50.0));
        assert!(s.len() < 100 && s.len() > 50, "{}", s.len());
        // x is mapped from the unthinned range, so a removed first sample leaves the line starting a little right of the rect
        assert!(s.first().unwrap().0 .0 < 2.0);
        assert!(s.first().unwrap().2 && !s.last().unwrap().2);
        assert!((s.last().unwrap().1 .1 - 40.0).abs() < 1e-3);
    }

    #[test]
    fn date_is_us_general_format() {
        let s = date_string(0);
        assert!(s.contains('/') && (s.ends_with(" AM") || s.ends_with(" PM")), "{s}");
    }

    fn bare(now: f64) -> Ranking {
        let s = Score { n300: 10, score: 1234, ..Default::default() };
        Ranking { replay_view: false, panel: None, graph: None, title_sp: None, overlay: None, grade: None, retry: None, replay: None, mods: vec![], glyphs: vec![], items: vec![],
            fonts: [None, None], text: HashMap::new(), created: now, t0: now + 300.0, grade_at: now + 2700.0, skipped: false, digits_t0: now + 300.0, hover: [(false, f64::MIN, 0.7); 2],
            back: crate::back::BackButton::new(&SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &[], hires: true }, &[]), beat: None, prev_buttons: 0, rng: 1, bg: None, dark: (0.5, f64::NAN), segs: vec![], s }
    }

    #[test]
    fn early_click_skips_then_esc_leaves() {
        let mut rk = bare(0.0);
        let size = (640, 480);
        assert_eq!(rk.update(1000.0, (300.0, 200.0), 1, &[], size, false).1, Action::None);
        assert!(rk.skipped && rk.digits_t0 == 1000.0 - 7000.0);
        assert_eq!(rk.update(1100.0, (300.0, 200.0), 0, &['\x1b'], size, false), (vec!["menuback"], Action::Back));
        // after 5 s a click does not skip any more
        let mut rk = bare(0.0);
        rk.update(6000.0, (300.0, 200.0), 1, &[], size, false);
        assert!(!rk.skipped);
    }
}
