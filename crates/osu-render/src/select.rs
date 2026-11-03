//! Song select, ported from stable (see NOTES "Song select"): the carousel (rows 48 apart from y 200, +10 around the
//! expanded set; x = vw − 340 + min(200, |y/480 − 0.5|·75) − 50 expanded − 45 hovered; panels ease 0.95/0.875 per frame; scroll velocity
//! with per-ms decay, following the selection to 220 from the top), the panel (`menu-button-background`, thumbnail,
//! title/artist/version, 10 stars, rank and mode icons), and the screen (info text, `songselect-top`/`-bottom`, mode / mods /
//! random / options buttons, back button, osu! cookie). Sets come from Songs/ with star rating, set id and played flag
//! from osu!.db. Units: 640×480 virtual, ratio = h / 480.
//! shortcuts: no leaderboard, group/sort tabs, search, mode menu, mod select or beatmap options (the buttons only hover); Random picks a
//! set without stable's spin; panels for newly visible rows start at their target (stable stacks them off-screen from their neighbours);
//! no beat pulse on the back chevron / cookie; the background is the beatmap's own image, cover-scaled and undimmed (not traced).
use crate::draw::{Canvas, Cmd};
use crate::skinned::{draw_cursor_inputs, Sp, Sprites};
use osu_assets::{Image, Resources, SkinLookup};
use osu_beatmap::judge::Input;
use std::{collections::HashMap, path::{Path, PathBuf}, sync::Arc};

pub struct Diff {
    pub path: PathBuf, pub title: String, pub artist: String, pub creator: String, pub version: String,
    /// background image and `Data/bt/<set>l.jpg` thumbnail, if present
    pub bg: Option<PathBuf>, pub thumb: Option<PathBuf>,
    /// nomod star rating from osu!.db (None for maps the database doesn't know)
    pub stars: Option<f64>, pub played: bool, pub status: u8, pub grade: u8, pub mode: i32,
    pub circles: usize, pub sliders: usize, pub spinners: usize, pub length_ms: f64,
    /// BPM (min, max, most common)
    pub bpm: (f64, f64, f64),
    pub cs: f64, pub ar: f64, pub od: f64, pub hp: f64,
}

/// Walk the timing points backwards; each uninherited span (and the first point) counts its beat length for
/// its duration up to `total` ms. Returns rounded (min, max, most common) BPM.
fn bpm_range(tps: &[osu_beatmap::TimingPoint], total: f64) -> (f64, f64, f64) {
    let (mut lo, mut hi, mut end, mut bl) = (f64::MAX, f64::MIN, total, 0.0);
    let mut dur: Vec<(f64, i64)> = vec![];
    for (i, tp) in tps.iter().enumerate().rev() {
        if tp.uninherited { bl = tp.beat_length }
        if bl != 0.0 && tp.time <= end && (tp.uninherited || i == 0) {
            lo = lo.min(bl);
            hi = hi.max(bl);
            let d = (end - if i == 0 { 0.0 } else { tp.time }) as i64;
            match dur.iter_mut().find(|e| e.0 == bl) { Some(e) => e.1 += d, None => dur.push((bl, d)) }
            end = tp.time;
        }
    }
    if dur.is_empty() { return (0.0, 0.0, 0.0) }
    let common = dur.iter().fold((0.0, 0i64), |a, e| if e.1 > a.1 { *e } else { a }).0;
    ((60000.0 / hi).round(), (60000.0 / lo).round(), (60000.0 / common).round())
}

/// Every .osu in `<inst>/Songs`, with osu!.db's star ratings / played flag / ranked status when the map is in it. Sets sorted by `sort`
/// (the cfg's `TreeSortMode2`: Title, Artist or Creator), difficulties by mode then star rating (object count without one).
pub fn scan(inst: &Path, sort: &str) -> Vec<Vec<Diff>> {
    let db = std::fs::read(inst.join("osu!.db")).ok().and_then(|b| osu_db::parse_osu_db(&b).ok());
    let entries: HashMap<(String, String), &osu_db::BeatmapEntry> = db.iter().flat_map(|d| &d.beatmaps).map(|e| ((e.folder.to_lowercase(), e.osu_file.to_lowercase()), e)).collect();
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(inst.join("Songs")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    let mut sets: Vec<Vec<Diff>> = dirs.iter().filter_map(|d| {
        let folder = d.file_name()?.to_string_lossy().to_lowercase();
        let mut v: Vec<Diff> = std::fs::read_dir(d).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "osu")).filter_map(|path| {
            let bm = osu_beatmap::parse(&String::from_utf8_lossy(&std::fs::read(&path).ok()?));
            let e = entries.get(&(folder.clone(), path.file_name()?.to_string_lossy().to_lowercase())).copied();
            let m = |k: &str| bm.metadata.get(k).cloned().unwrap_or_default();
            let mode = bm.general.get("Mode").and_then(|s| s.parse().ok()).unwrap_or(0);
            let set_id = e.map(|e| e.set_id).filter(|&s| s > 0).or_else(|| m("BeatmapSetID").parse().ok()).unwrap_or(-1);
            let thumb = Some(inst.join("Data").join("bt").join(format!("{set_id}l.jpg"))).filter(|p| set_id > 0 && p.exists());
            let count = |f: fn(&osu_beatmap::Kind) -> bool| bm.hit_objects.iter().filter(|o| f(&o.kind)).count();
            let length_ms = e.map(|e| e.total_time as f64).unwrap_or_else(|| bm.hit_objects.last().map_or(0.0, |o| o.time as f64));
            let dif = |k: &str, d: f64| bm.difficulty.get(k).copied().unwrap_or(d);
            let od = dif("OverallDifficulty", 5.0);
            Some(Diff {
                title: m("Title"), artist: m("Artist"), creator: m("Creator"), version: m("Version"),
                bg: bm.background.as_ref().map(|b| d.join(b)), thumb,
                stars: e.and_then(|e| e.star_ratings.get(mode as usize)?.iter().find(|s| s.0 == 0).map(|s| s.1)),
                played: e.is_some_and(|e| !e.unplayed), status: e.map_or(0, |e| e.ranked_status), grade: e.map_or(9, |e| e.grades.get(mode as usize).copied().unwrap_or(9)), mode,
                circles: count(|k| matches!(k, osu_beatmap::Kind::Circle)), sliders: count(|k| matches!(k, osu_beatmap::Kind::Slider { .. })),
                spinners: count(|k| matches!(k, osu_beatmap::Kind::Spinner { .. })), length_ms, bpm: bpm_range(&bm.timing_points, length_ms),
                cs: dif("CircleSize", 5.0), ar: dif("ApproachRate", od), od, hp: dif("HPDrainRate", 5.0), path,
            })
        }).collect();
        v.sort_by(|a, b| a.mode.cmp(&b.mode).then(a.stars.unwrap_or(0.0).total_cmp(&b.stars.unwrap_or(0.0))).then((a.circles + a.sliders + a.spinners).cmp(&(b.circles + b.sliders + b.spinners))));
        (!v.is_empty()).then_some(v)
    }).collect();
    let key = |s: &Vec<Diff>| match sort { "Artist" => s[0].artist.to_lowercase(), "Creator" => s[0].creator.to_lowercase(), _ => s[0].title.to_lowercase() };
    sets.sort_by_key(key);
    sets
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action { None, Play, Back, /// the selected set changed: start its preview
    Preview }

/// A carousel row: a collapsed set (`None`) or one difficulty of the expanded set.
type Key = (usize, Option<usize>);

/// Per-panel animation state (positions in virtual units, content coordinates).
struct Panel { x: f32, y: f32, born: f64, col: ([f32; 3], [f32; 3], f64, f64), stars_at: f64 }

const PINK: [f32; 3] = [235.0, 73.0, 153.0];
const ORANGE: [f32; 3] = [233.0, 104.0, 0.0];
const BLUE: [f32; 3] = [0.0, 150.0, 236.0];
const WHITE: [f32; 3] = [255.0; 3];

/// Lighten a colour by `f`.
fn lighten(c: [f32; 3], f: f32) -> [f32; 3] { let f = f * 0.5; c.map(|v| (v * (1.0 + 0.5 * f) + 255.0 * f).min(255.0)) }
/// easing 30 (OutBack) and 25 (OutElastic)
fn out_back(x: f32) -> f32 { let (s, x) = (1.70158, x.clamp(0.0, 1.0) - 1.0); x * x * ((s + 1.0) * x + s) + 1.0 }
fn out_elastic(x: f32) -> f32 { let x = x.clamp(0.0, 1.0); if x >= 1.0 { 1.0 } else { 2f32.powf(-10.0 * x) * ((x - 0.075) * std::f32::consts::TAU / 0.3).sin() + 1.0 } }

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Face { Light, Regular, Bold, Awesome }

struct Tex { panel: Sp, star: Option<Sp>, top: Option<Sp>, bottom: Option<Sp>, buttons: Vec<(Sp, Option<Sp>)>, back: Option<Sp>, cookie: Option<Sp>,
    status: [Option<Sp>; 4], ranks: HashMap<u8, Sp>, modes: [Option<Sp>; 4] }

pub struct SongSelect {
    pub sets: Vec<Vec<Diff>>,
    /// (set, difficulty)
    pub sel: (usize, usize),
    /// `SongSelectThumbnails`
    pub thumbs: bool,
    tex: Tex, menu_bg: Arc<Image>,
    fonts: HashMap<Face, fontdue::Font>,
    text: HashMap<(Face, String, u32), Arc<Image>>,
    images: HashMap<PathBuf, Option<Arc<Image>>>,
    panels: HashMap<Key, Panel>,
    /// scroll position (virtual units), velocity (units/ms), decay per ms; follow the selection (keyboard / click),
    scroll: f64, vel: f64, decay: f64, follow: bool,
    /// left-drag scrolling: (mouse y at the last move in px, ms since, moved > 80 px from the press point); press point
    drag: Option<(f32, f64, bool)>, press: (f32, f32),
    hovered: Option<Key>, hover_btn: [Option<f64>; 6],
    /// back button hover state since (hovered, t, click)
    back: (bool, f64, bool),
    prev_buttons: i32,
    entered: f64, prev_t: f64,
    inputs: Vec<Input>,
}

impl SongSelect {
    pub fn new(sets: Vec<Vec<Diff>>, skin: &SkinLookup, res: &[&Resources], start: usize) -> Option<Self> {
        let get = |n: &str| skin.find(n).map(|f| Sp { img: Arc::new(f.img), scale: f.scale });
        let fonts = [(Face::Light, "Aller_Lt"), (Face::Regular, "Aller"), (Face::Bold, "Aller_Bd"), (Face::Awesome, "FontAwesome")].into_iter()
            .filter_map(|(f, n)| res.iter().find_map(|r| r.bytes(n)).and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok()).map(|x| (f, x))).collect();
        let menu_bg = Arc::new(res.iter().find_map(|r| r.image_any("menu-background"))?);
        let tex = Tex {
            panel: get("menu-button-background")?, star: get("star"), top: get("songselect-top"), bottom: get("songselect-bottom"),
            buttons: ["mode", "mods", "random", "options"].iter().filter_map(|n| Some((get(&format!("selection-{n}"))?, get(&format!("selection-{n}-over"))))).collect(),
            back: get("back-button-layer"), cookie: get("menu-osu"),
            status: ["selection-ranked", "selection-approved", "selection-loved", "selection-question"].map(get),
            ranks: [(0, "XH"), (1, "SH"), (2, "X"), (3, "S"), (4, "A"), (5, "B"), (6, "C"), (7, "D")].iter().filter_map(|&(g, n)| Some((g, get(&format!("ranking-{n}-small"))?))).collect(),
            modes: ["osu", "taiko", "fruits", "mania"].map(|m| get(&format!("mode-{m}-small"))),
        };
        let sel = (start.min(sets.len().saturating_sub(1)), 0);
        Some(Self { sets, sel, thumbs: true, tex, menu_bg, fonts, text: HashMap::new(), images: HashMap::new(), panels: HashMap::new(),
            scroll: 0.0, vel: 0.0, decay: 0.996, follow: true, drag: None, press: (0.0, 0.0), hovered: None, hover_btn: [None; 6],
            back: (false, f64::MIN, false), prev_buttons: 0, entered: f64::NAN, prev_t: f64::NAN, inputs: vec![] })
    }

    pub fn selected(&self) -> Option<&Diff> { self.sets.get(self.sel.0)?.get(self.sel.1) }

    /// Rows top to bottom: a collapsed set is one row, the selected set one row per difficulty.
    fn rows(&self) -> Vec<Key> {
        self.sets.iter().enumerate().flat_map(|(i, s)| if i == self.sel.0 { (0..s.len()).map(|d| (i, Some(d))).collect() } else { vec![(i, None)] }).collect()
    }

    /// Row y (content units) and the scroll range. +10 before, between and after the expanded difficulties.
    fn row_ys(rows: &[Key]) -> (Vec<f64>, f64) {
        let (mut gap, mut prev_exp, mut ys) = (0.0, None::<bool>, vec![]);
        for (k, r) in rows.iter().enumerate() {
            let exp = r.1.is_some();
            if let Some(p) = prev_exp { if p || exp { gap += 10.0 } }
            prev_exp = Some(exp);
            ys.push(200.0 + gap + k as f64 * 48.0);
        }
        let range = gap + (rows.len().max(1) - 1) as f64 * 48.0;
        (ys, range)
    }

    fn colour(&self, k: Key) -> [f32; 3] {
        match k.1 { Some(d) if (k.0, d) == self.sel => WHITE, Some(_) => BLUE, None => if self.sets[k.0][0].played { ORANGE } else { PINK } }
    }

    /// panel background size (virtual)
    fn panel_size(&self) -> (f32, f32) { let p = &self.tex.panel; (p.img.w as f32 / p.scale as f32 * 0.625, p.img.h as f32 / p.scale as f32 * 0.625) }

    fn select(&mut self, to: (usize, usize), sounds: &mut Vec<&'static str>, action: &mut Action) {
        if to == self.sel { return }
        if to.0 != self.sel.0 { sounds.push("select-expand"); *action = Action::Preview } else { sounds.push("select-difficulty") }
        // stable: a panel that becomes visible starts where the selected panel is
        let from = self.panels.get(&(self.sel.0, Some(self.sel.1))).or_else(|| self.panels.get(&(to.0, None))).map(|p| (p.x, p.y));
        self.sel = to;
        if let Some((x, y)) = from { for d in 0..self.sets[to.0].len() { self.panels.entry((to.0, Some(d))).or_insert(Panel { x, y, born: f64::NAN, col: ([0.0; 3], [0.0; 3], f64::MIN, 0.0), stars_at: f64::NAN }); } }
        self.follow = true;
    }

    /// Bottom buttons (virtual rect, BottomLeft at (x, 480)): mode, mods, random, options (widescreen x 140).
    fn button_rects(&self, vw: f32) -> Vec<[f32; 4]> {
        let mut x = if vw > 640.0 { 140.0 } else { 120.0 };
        self.tex.buttons.iter().enumerate().map(|(i, (b, _))| {
            let (w, h) = (b.img.w as f32 / b.scale as f32 * 0.625, b.img.h as f32 / b.scale as f32 * 0.625);
            let r = [x, 480.0 - h, x + w, 480.0];
            x += if i == 0 { 57.6 } else { 48.0 };
            r
        }).collect()
    }

    fn cookie_rect(&self, vw: f32, scale: f32) -> [f32; 4] {
        let d = self.tex.cookie.as_ref().map_or(0.0, |c| c.img.w as f32 / c.scale as f32 * 0.625 * scale) / 2.0;
        [vw - 40.0 - d, 450.0 - d, vw - 40.0 + d, 450.0 + d]
    }

    /// back button: hit area = the lower layer (BottomRight at x 60, 86 hovered)
    fn back_rect(&self) -> [f32; 4] {
        let (w, h) = self.tex.back.as_ref().map_or((100.0, 36.25), |b| (b.img.w as f32 / b.scale as f32 * 0.625, b.img.h as f32 / b.scale as f32 * 0.625));
        let x = if self.back.0 { 86.0 } else { 60.0 };
        [x - w, 480.0 - h, x, 480.0]
    }

    /// `keys`: ↑ ↓ (difficulty, crossing sets), ← → (set), `\n` play, `\x1b` back. `buttons`: raw held mouse buttons (the cursor expands on any;
    /// bit 0 left, bit 1 right); `taken`: an overlay took the mouse, so no clicks here; `wheel` in notches (+ = up).
    #[allow(clippy::too_many_arguments)]
    pub fn update(&mut self, now: f64, mouse: (f32, f32), buttons: i32, wheel: f32, keys: &[char], (w, h): (usize, usize), taken: bool) -> (Vec<&'static str>, Action) {
        let raw = buttons;
        let buttons = if taken { 0 } else { buttons };
        let r = h as f32 / 480.0;
        let vw = w as f32 / r;
        let m = (mouse.0 / r, mouse.1 / r);
        if self.prev_t.is_nan() { self.prev_t = now; self.entered = now }
        let dt = (now - self.prev_t).clamp(0.0, 100.0);
        self.prev_t = now;
        let frames = (dt / (1000.0 / 60.0)) as f32;
        let (mut sounds, mut action) = (vec![], Action::None);
        self.inputs.push(Input { t: now as i32, x: mouse.0, y: mouse.1, keys: raw });
        let cut = self.inputs.partition_point(|i| (i.t as f64) < now - 700.0);
        self.inputs.drain(..cut.saturating_sub(1));
        if self.sets.is_empty() { return (sounds, if keys.contains(&'\x1b') { Action::Back } else { Action::None }) }
        let (pressed, released) = (buttons & !self.prev_buttons, self.prev_buttons & !buttons);
        self.prev_buttons = buttons;
        let n = self.sets.len();
        for &k in keys {
            let (s, d) = self.sel;
            let to = match k {
                'd' => Some(if d + 1 < self.sets[s].len() { (s, d + 1) } else { ((s + 1) % n, 0) }),
                'u' => Some(if d > 0 { (s, d - 1) } else { let p = (s + n - 1) % n; (p, self.sets[p].len() - 1) }),
                'r' => Some(((s + 1) % n, 0)),
                'l' => Some(((s + n - 1) % n, 0)),
                '\n' => { sounds.push("menuhit"); action = Action::Play; None }
                '\x1b' => { sounds.push("menuback"); action = Action::Back; None }
                _ => None,
            };
            if let Some(to) = to { self.select(to, &mut sounds, &mut action) }
        }
        // wheel: ±0.4·(1 + min(|v|/2, 5)) per notch, decay 0.994, stops following
        if wheel != 0.0 && !taken {
            for _ in 0..wheel.abs().round().max(1.0) as i32 { self.vel -= wheel.signum() as f64 * 0.4 * (1.0 + (self.vel.abs() / 2.0).min(5.0)) }
            self.decay = 0.994;
            self.follow = false;
        }
        let rows = self.rows();
        let (ys, range) = Self::row_ys(&rows);
        let (pw, ph) = self.panel_size();
        // chrome: back button, bottom buttons, cookie (hover sounds / fades; clicks)
        let inside = |r: [f32; 4]| m.0 >= r[0] && m.0 < r[2] && m.1 >= r[1] && m.1 < r[3];
        let back_hov = inside(self.back_rect());
        if back_hov != self.back.0 { self.back = (back_hov, now, false); if back_hov { sounds.push("menuclick") } }
        let mut chrome = back_hov;
        let rects = self.button_rects(vw);
        for (i, rc) in rects.iter().enumerate() {
            let hov = inside(*rc);
            chrome |= hov;
            if hov != self.hover_btn[i].is_some() { self.hover_btn[i] = hov.then_some(now); if hov { sounds.push("click-short") } }
        }
        let cookie_hov = inside(self.cookie_rect(vw, 0.55));
        if cookie_hov != self.hover_btn[5].is_some() { self.hover_btn[5] = cookie_hov.then_some(now) }
        chrome |= cookie_hov;
        if pressed & 1 != 0 {
            if back_hov { sounds.push("menuback"); action = Action::Back; self.back = (true, now, true) }
            else if cookie_hov { sounds.push("menuhit"); action = Action::Play }
            else if rects.get(2).is_some_and(|r| inside(*r)) {
                let mut seed = now.to_bits() ^ 0x9E37_79B9_7F4A_7C15;
                seed ^= seed >> 33;
                let to = (seed.wrapping_mul(0xff51afd7ed558ccd) >> 33) as usize % n;
                self.select((to, 0), &mut sounds, &mut action);
            }
        }
        // left drag scrolls: the content follows the mouse; on release the velocity is damped if the mouse rested > 66 ms
        if pressed & 1 != 0 && !chrome { self.drag = Some((mouse.1, 0.0, false)); self.press = mouse; self.follow = false }
        if let Some((py, acc, moved)) = &mut self.drag {
            if buttons & 1 != 0 {
                *acc += dt;
                *moved |= (mouse.0 - self.press.0).hypot(mouse.1 - self.press.1) > 80.0;
                let d = ((*py - mouse.1) / r) as f64;
                if dt > 0.0 && d != 0.0 {
                    let v = d / *acc;
                    let k = if v.signum() == -self.vel.signum() || v.abs() > self.vel.abs() { 0.9f64 } else { 0.95 }.powf(*acc);
                    self.vel = self.vel * k + (1.0 - k) * v;
                    self.decay = if self.vel == 0.0 { 0.5 } else { (0.996 - 0.002 / self.vel.abs()).max(0.5) };
                    self.scroll += d;
                    *acc = 0.0;
                }
                *py = mouse.1;
            } else {
                self.vel *= 0.95f64.powf((*acc - 66.0).max(0.0));
                let moved = *moved;
                self.drag = None;
                // a click (no drag) on a panel: select it, or play the selected difficulty
                if released & 1 != 0 && !moved {
                    if let Some(k) = self.hovered {
                        let to = (k.0, k.1.unwrap_or(0));
                        if k.1.is_some() && to == self.sel { sounds.push("menuhit"); action = Action::Play } else { self.select(to, &mut sounds, &mut action) }
                    }
                }
            }
        }
        // right button: absolute scroll to the mouse height
        let right = buttons & 2 != 0 && !chrome;
        let aim = |s: &mut Self, frac: f64, d: f64| { s.decay = d; s.vel = -((frac * range) - s.scroll) * d.ln() };
        if right {
            let f = ((mouse.1 - 70.0 * r) / (h as f32 - 150.0 * r)).clamp(0.0, 1.0) as f64;
            aim(self, f, 0.992);
        } else if self.drag.is_none() && (self.follow || m.0 < 200.0) {
            // follow the selection to 220 from the top
            if let Some(i) = rows.iter().position(|&k| k == (self.sel.0, Some(self.sel.1))) {
                let target = if range > 0.0 { (ys[i] - 220.0).max(0.0) / range } else { 0.0 };
                // on entry the scroll is placed directly
                if now - self.entered < 1.0 { self.scroll = target * range; self.vel = 0.0 } else { aim(self, target, 0.992) }
            }
        }
        if self.drag.is_none() {
            let v0 = self.vel;
            self.vel *= self.decay.powf(dt);
            if v0 != self.vel { self.scroll += (self.vel - v0) / self.decay.ln() }
            if self.vel.abs() < 0.01 { self.vel = 0.0; self.decay = 0.996 }
        }
        self.scroll = self.scroll.clamp(0.0, range);
        let rest = if self.vel != 0.0 { -self.vel / self.decay.ln() } else { 0.0 };
        // hover: the top-most panel under the mouse; not while scrolling by drag
        let over = if self.drag.is_some_and(|d| d.2) || right || chrome { None } else {
            rows.iter().rev().copied().find(|k| self.panels.get(k).is_some_and(|p| m.0 >= p.x && m.0 < p.x + pw && (m.1 - (p.y - self.scroll as f32)).abs() < ph / 2.0))
        };
        if over != self.hovered {
            if let Some(k) = over {
                sounds.push("menuclick");
                let c = self.colour(k);
                if let Some(p) = self.panels.get_mut(&k) { p.col = (lighten(c, 0.3), c, now, 1000.0) }
            }
            self.hovered = over;
        }
        let hov_i = over.and_then(|k| rows.iter().position(|&r| r == k));
        // panel targets and easing: x 0.95^frames, y 0.875^frames
        let entering = now - self.entered < 1.0;
        for (i, &k) in rows.iter().enumerate() {
            let ty = ys[i] as f32 + match hov_i { Some(hi) if hi < i => 10.0, Some(hi) if hi > i => -10.0, _ => 0.0 };
            let c = self.colour(k);
            let p = self.panels.entry(k).or_insert_with(|| Panel { x: f32::NAN, y: ty, born: f64::NAN, col: (c, c, f64::MIN, 0.0), stars_at: f64::NAN });
            if p.born.is_nan() { p.born = now; p.col = (c, c, f64::MIN, 0.0); if k.1.is_some() { p.stars_at = now } }
            let sy = p.y - self.scroll as f32 + rest as f32;
            let tx = vw - 340.0 + ((sy / 480.0 - 0.5).abs() * 75.0).min(200.0) - if k.1.is_some() { 50.0 } else { 0.0 } - if Some(i) == hov_i { 45.0 } else { 0.0 };
            // entering song select: panels start 500 to the right on the screen's centre line
            if p.x.is_nan() { if entering { p.x = tx + 500.0; p.y = 240.0 + self.scroll as f32 } else { p.x = tx; p.y = ty } }
            p.x = tx - (tx - p.x) * 0.95f32.powf(frames);
            p.y = ty - (ty - p.y) * 0.875f32.powf(frames);
            // colour changes fade over 300 ms
            if p.col.1 != c { let cur = col_at(&p.col, now); p.col = (cur, c, now, 300.0) }
        }
        // panels whose row disappeared (collapsed set) are dropped; they start from scratch when shown again
        self.panels.retain(|k, _| rows.contains(k));
        (sounds, action)
    }

    /// `s` rendered once at `px`, cached.
    fn text_img(&mut self, face: Face, s: &str, px: f32) -> Option<Arc<Image>> {
        let key = (face, s.to_string(), (px * 4.0) as u32);
        if let Some(i) = self.text.get(&key) { return Some(i.clone()) }
        let img = Arc::new(text_image(self.fonts.get(&face)?, s, px)?);
        self.text.insert(key, img.clone());
        Some(img)
    }

    /// pSpriteText of stable `size` at virtual (x, y), origin (ax, ay) of its box; Aller Light from 20 pt, Aller below.
    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, cv: &mut Canvas, s: &str, size: f32, bold: bool, x: f32, y: f32, (ax, ay): (f32, f32), rgb: [f32; 3], alpha: f32) {
        if s.is_empty() || alpha <= 0.0 { return }
        let h = cv.h as f32;
        let pt = size * h / 768.0;
        let face = if bold { Face::Bold } else if pt >= 20.0 { Face::Light } else { Face::Regular };
        let Some(img) = self.text_img(face, s, pt * 4.0 / 3.0) else { return };
        let (iw, ih, r) = (img.w as f32, img.h as f32, h / 480.0);
        cv.cmds.push(Cmd::Sprite { img, cx: (x * r - iw * ax).round() + iw / 2.0, cy: (y * r - ih * ay).round() + ih / 2.0, w: iw, h: ih, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: rgb.map(|v| v / 255.0), alpha, additive: false });
    }

    fn icon(&mut self, cv: &mut Canvas, c: char, size: f32, x: f32, y: f32, scale: f32, alpha: f32) {
        let h = cv.h as f32;
        let Some(img) = self.text_img(Face::Awesome, &c.to_string(), size * h / 576.0 * scale) else { return };
        let (iw, ih, r) = (img.w as f32, img.h as f32, h / 480.0);
        cv.cmds.push(Cmd::Sprite { img, cx: x * r, cy: y * r, w: iw, h: ih, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha, additive: false });
    }

    fn image(&mut self, p: &Path) -> Option<Arc<Image>> {
        self.images.entry(p.to_path_buf()).or_insert_with(|| {
            let b = std::fs::read(p).ok()?;
            osu_assets::decode_png(&b).or_else(|| osu_assets::decode_jpeg(&b)).map(Arc::new)
        }).clone()
    }

    pub fn draw(&mut self, now: f64, (w, h): (usize, usize), sprites: &Sprites) -> Canvas {
        let r = h as f32 / 480.0;
        let vw = w as f32 / r;
        let mut cv = Canvas::new(w, h, 0);
        let bg = self.selected().and_then(|d| d.bg.clone()).and_then(|p| self.image(&p)).unwrap_or_else(|| self.menu_bg.clone());
        let s = (w as f32 / bg.w as f32).max(h as f32 / bg.h as f32);
        cv.cmds.push(Cmd::Sprite { img: bg.clone(), cx: w as f32 / 2.0, cy: h as f32 / 2.0, w: bg.w as f32 * s, h: bg.h as f32 * s, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: 1.0, additive: false });
        let scroll = self.scroll as f32;
        let rows = self.rows();
        for k in rows {
            let Some(p) = self.panels.get(&k) else { continue };
            let (x, y) = (p.x, p.y - scroll);
            if !(-40.0..520.0).contains(&y) || x > vw { continue }
            let (fade, col, stars_at) = (((now - p.born) / 200.0).clamp(0.0, 1.0) as f32, col_at(&p.col, now), p.stars_at);
            let selected = k.1.is_some_and(|d| (k.0, d) == self.sel);
            let a = if selected { 220.0 } else { 240.0 } / 255.0;
            put(&mut cv, &self.tex.panel, x, y, (0.0, 0.5), 1.0, col, a * fade, r);
            let d = &self.sets[k.0][k.1.unwrap_or(0)];
            let (thumb, title, by, version, stars, grade, mode) = (d.thumb.clone(), d.title.clone(), format!("{} // {}", d.artist, d.creator), d.version.clone(), d.stars, d.grade, d.mode);
            let num2 = if self.thumbs && thumb.is_some() { 75.0 } else { 5.0 };
            if self.thumbs { if let Some(img) = thumb.and_then(|t| self.image(&t)) {
                // thumbnail: CentreLeft (5.2, 0.25), 1.425 × 0.5 for the large one; (50,50,50) until its set is expanded (300 ms)
                let lit = if k.1.is_some() { ((now - p_born(&self.panels, k)) / 300.0).clamp(0.0, 1.0) as f32 } else { 0.0 };
                let g = 50.0 + 205.0 * lit;
                let sz = 0.625 * 1.425 * 0.5;
                let (tw, th) = (img.w as f32 * sz * r, img.h as f32 * sz * r);
                cv.cmds.push(Cmd::Sprite { img, cx: (x + 5.2) * r + tw / 2.0, cy: (y + 0.25) * r, w: tw, h: th, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [g / 255.0; 3], alpha: fade * ((now - p_born(&self.panels, k)) / 400.0).clamp(0.0, 1.0) as f32, additive: false });
            } }
            // icons: rank (grade) and mode (non-osu! maps) on expanded difficulties; they push the text right
            let mode_icon = k.1.is_some() && mode != 0;
            let rank = if k.1.is_some() { self.tex.ranks.get(&grade).cloned() } else { None };
            let shift = 5.0 + if mode_icon || rank.is_some() { 20.0 } else { 3.0 };
            if mode_icon { if let Some(sp) = self.tex.modes.get(mode as usize).cloned().flatten() { put(&mut cv, &sp, x + 5.0 + num2 + 1.0, y - 13.0, (0.0, 0.5), 0.8, WHITE, fade, r) } }
            if let Some(sp) = rank { put(&mut cv, &sp, x + 5.0 + num2 - 1.0, y + if mode_icon { 14.0 } else { 0.0 }, (0.0, 0.5), 1.0, WHITE, fade, r) }
            // text: inactive white; on expanded, unselected difficulties title and artist are at alpha 50; the selected panel is black
            let (tc, faded) = if selected { ([0.0; 3], 1.0) } else if k.1.is_some() { (WHITE, 50.0 / 255.0) } else { (WHITE, 1.0) };
            self.text(&mut cv, &title, 16.0, false, x + num2 + shift, y - 16.0, (0.0, 0.5), tc, fade * faded);
            self.text(&mut cv, &by, 12.0, false, x + num2 + 1.0 + shift, y - 4.0, (0.0, 0.5), tc, fade * faded);
            if k.1.is_some() {
                self.text(&mut cv, &version, 12.0, true, x + num2 + 1.0 + shift, y + 7.0, (0.0, 0.5), tc, fade);
                if let Some(star) = self.tex.star.clone() { draw_stars(&mut cv, &star, x + shift + num2, y + 18.0, stars.unwrap_or(0.0), now - stars_at, tc, fade, r) }
            }
        }
        // top / bottom bars: top TopLeft at (0,0) (its right part stretched past 1365 px wide), bottom stretched to the width
        if let Some(t) = self.tex.top.clone() { put(&mut cv, &t, 0.0, 0.0, (0.0, 0.0), 1.0, WHITE, 1.0, r) }
        if let Some(b) = self.tex.bottom.clone() {
            let bh = b.img.h as f32 / b.scale as f32 * 0.625;
            cv.cmds.push(Cmd::Sprite { img: b.img.clone(), cx: w as f32 / 2.0, cy: (480.0 - bh / 2.0) * r, w: w as f32, h: bh * r, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: [1.0; 3], alpha: 1.0, additive: false });
        }
        self.draw_info(&mut cv, now);
        // bottom buttons with their hover sprites (fade 0.01 → 1 over 100 ms)
        let rects = self.button_rects(vw);
        for (i, rc) in rects.iter().enumerate() {
            let (b, over) = self.tex.buttons[i].clone();
            put(&mut cv, &b, rc[0], 480.0, (0.0, 1.0), 1.0, WHITE, 1.0, r);
            if let (Some(o), Some(t)) = (over, self.hover_btn[i]) { put(&mut cv, &o, rc[0], 480.0, (0.0, 1.0), 1.0, WHITE, ((now - t) / 100.0).clamp(0.01, 1.0) as f32, r) }
        }
        self.draw_back(&mut cv, now);
        // osu! cookie: two at scale 0.4, the hover one at 0.55 (fade 0.01 → 1, 100 ms), field 8 (40, 450) from the right
        if let Some(c) = self.tex.cookie.clone() {
            put(&mut cv, &c, vw - 40.0, 450.0, (0.5, 0.5), 0.4, WHITE, 1.0, r);
            if let Some(t) = self.hover_btn[5] { put(&mut cv, &c, vw - 40.0, 450.0, (0.5, 0.5), 0.55, WHITE, ((now - t) / 100.0).clamp(0.01, 1.0) as f32, r) }
        }
        draw_cursor_inputs(&mut cv, sprites, &self.inputs, now as i32, r, |x, y| (x, y));
        cv
    }

    /// Top-left beatmap info and the ranked-status icon (12,12).
    fn draw_info(&mut self, cv: &mut Canvas, _now: f64) {
        let r = cv.h as f32 / 480.0;
        let Some(d) = self.selected() else { return self.text(cv, "No beatmaps in Songs/", 18.0, false, 21.0, -3.0, (0.0, 0.0), WHITE, 1.0) };
        let head = format!("{} - {}{}", d.artist, d.title, if d.version.is_empty() { String::new() } else { format!(" [{}]", d.version) });
        let by = format!("Mapped by {}", d.creator);
        let (min, sec) = ((d.length_ms / 60000.0) as i64, ((d.length_ms % 60000.0) / 1000.0) as i64);
        let bpm = if d.bpm.0 == d.bpm.1 { format!("{}", d.bpm.0) } else { format!("{}-{} ({})", d.bpm.0, d.bpm.1, d.bpm.2) };
        let l3 = format!("Length: {min:02}:{sec:02} BPM: {bpm} Objects: {}", d.circles + d.sliders + d.spinners);
        let l4 = format!("Circles: {} Sliders: {} Spinners: {}", d.circles, d.sliders, d.spinners);
        let f = |v: f64| { let s = format!("{:.2}", (v * 100.0).round() / 100.0); s.trim_end_matches('0').trim_end_matches('.').to_string() };
        let mut l5 = if d.mode == 3 { format!("Keys:{} ", d.cs.round()) } else if d.mode == 1 { String::new() } else { format!("CS:{} AR:{} ", f(d.cs), f(d.ar)) };
        l5 += &format!("OD:{} HP:{} ", f(d.od), f(d.hp));
        if let Some(s) = d.stars { l5 += &format!("Star Rating: {}★", f(s)) }
        let status = match d.status { 4 => 0, 5 | 6 => 1, 7 => 2, _ => 3 };
        if let Some(sp) = self.tex.status[status].clone() { put(cv, &sp, 12.0, 12.0, (0.5, 0.5), 1.0, WHITE, 1.0, r) }
        self.text(cv, &head, 18.0, false, 21.0, -3.0, (0.0, 0.0), WHITE, 1.0);
        self.text(cv, &by, 12.0, false, 23.0, 12.0, (0.0, 0.0), WHITE, 1.0);
        self.text(cv, &l3, 12.0, true, 1.0, 24.0, (0.0, 0.0), WHITE, 1.0);
        self.text(cv, &l4, 12.0, false, 1.0, 36.0, (0.0, 0.0), WHITE, 1.0);
        self.text(cv, &l5, 8.0, false, 1.0, 48.0, (0.0, 0.0), WHITE, 1.0);
    }

    /// Back button without a skin `menu-back`: two `back-button-layer`s (BottomRight, (238,51,153); the upper one turns
    /// (187,17,119) on hover), FontAwesome chevron_circle_left 18 and "back" 15; hover slides them out over 600 ms (OutElastic), a click
    /// slides back over 400 (InOutBack, approximated by the same curve).
    fn draw_back(&mut self, cv: &mut Canvas, now: f64) {
        let r = cv.h as f32 / 480.0;
        let Some(b) = self.tex.back.clone() else { return };
        let (hov, t, click) = self.back;
        let k = out_elastic(((now - t) / if click { 400.0 } else { 600.0 }) as f32);
        let lerp = |a: f32, bb: f32| { let (from, to) = if hov && !click { (a, bb) } else { (bb, a) }; if t == f64::MIN { to } else { from + (to - from) * k } };
        let pink = [238.0, 51.0, 153.0];
        let top_col = if hov && !click { lerp_c(pink, [187.0, 17.0, 119.0], k) } else if t == f64::MIN { pink } else { lerp_c([187.0, 17.0, 119.0], pink, k) };
        let text_w = self.fonts.get(&Face::Regular).map_or(0.0, |f| "back".chars().map(|c| f.metrics(c, 15.0 * cv.h as f32 / 576.0).advance_width).sum::<f32>() / r);
        let extra = (text_w - 38.0).max(0.0);
        put(cv, &b, lerp(60.0, 86.0) + extra, 480.0, (1.0, 1.0), 1.0, pink, 1.0, r);
        put(cv, &b, lerp(22.0, 40.0), 480.0, (1.0, 1.0), 1.0, top_col, 1.0, r);
        let lx = lerp(60.0, 86.0) + extra;
        let l0 = lerp(22.0, 40.0);
        self.icon(cv, '\u{f137}', 18.0, lerp(9.166_666, 16.666_666), 480.0 - 21.0, 1.0, 1.0);
        self.text(cv, "back", 15.0, false, (lx - l0) / 2.4 + l0, 480.0 - 21.0, (0.5, 0.5), WHITE, 1.0);
    }
}

fn p_born(panels: &HashMap<Key, Panel>, k: Key) -> f64 { panels.get(&k).map_or(f64::MIN, |p| p.born) }

fn col_at(c: &([f32; 3], [f32; 3], f64, f64), now: f64) -> [f32; 3] {
    let f = if c.3 <= 0.0 { 1.0 } else { ((now - c.2) / c.3).clamp(0.0, 1.0) as f32 };
    lerp_c(c.0, c.1, f)
}
fn lerp_c(a: [f32; 3], b: [f32; 3], f: f32) -> [f32; 3] { std::array::from_fn(|i| a[i] + (b[i] - a[i]) * f) }

/// Texture `sp` at virtual (x, y) with origin (ax, ay) of its size, `scale` × its 0.625-per-texel size.
#[allow(clippy::too_many_arguments)]
fn put(cv: &mut Canvas, sp: &Sp, x: f32, y: f32, (ax, ay): (f32, f32), scale: f32, rgb: [f32; 3], alpha: f32, r: f32) {
    if alpha <= 0.0 { return }
    let k = 0.625 * scale / sp.scale as f32 * r;
    let (w, h) = (sp.img.w as f32 * k, sp.img.h as f32 * k);
    cv.cmds.push(Cmd::Sprite { img: sp.img.clone(), cx: x * r - w * ax + w / 2.0, cy: y * r - h * ay + h / 2.0, w, h, ang: 0.0, uv: [0.0, 0.0, 1.0, 1.0], tint: rgb.map(|v| v / 255.0), alpha, additive: false });
}

/// Difficulty stars: 10 background stars (white α30, scale 0.35·0.6, fade in 300) and 10 foreground ones
/// (scale 0.6 · max(0.5, min(1, stars − j) + 0.04·j) · 0.6, 0 past the rating) popping in with OutBack over 500 ms, star j starting
/// (j + 1)·80 + 50 ms after the panel appeared; spaced by the star's width × 0.6, centred on y + 18.
#[allow(clippy::too_many_arguments)]
fn draw_stars(cv: &mut Canvas, star: &Sp, x0: f32, y: f32, stars: f64, age: f64, rgb: [f32; 3], fade: f32, r: f32) {
    let sw = star.img.w as f32 / star.scale as f32 * 0.625 * 0.6;
    let num = stars.min(10.0);
    for j in 0..10 {
        let x = x0 + (j as f32 + 0.5) * sw;
        put(cv, star, x, y, (0.5, 0.5), 0.35 * 0.6, WHITE, 30.0 / 255.0 * fade * (age / 300.0).clamp(0.0, 1.0) as f32, r);
        let rem = num - j as f64;
        if rem <= 0.0 { continue }
        let target = 0.6 * ((rem.min(1.0) + j as f64 * 0.04) as f32).max(0.5);
        let t0 = (j + 1) as f64 * 80.0 + 50.0;
        let s = target * out_back(((age - t0) / 500.0) as f32);
        put(cv, star, x, y, (0.5, 0.5), s * 0.6, rgb, fade * (age / 600.0).clamp(0.0, 1.0) as f32, r);
    }
}
pub(crate) fn text_image(font: &fontdue::Font, s: &str, px: f32) -> Option<Image> {
    let lm = font.horizontal_line_metrics(px)?;
    let (asc, ih) = (lm.ascent.ceil() as i32, (lm.ascent - lm.descent).ceil() as usize + 1);
    let iw = s.chars().map(|c| font.metrics(c, px).advance_width).sum::<f32>().ceil() as usize + 2;
    let mut rgba = vec![0u8; iw * ih * 4];
    for p in rgba.chunks_mut(4) { p[..3].fill(255) }
    let mut x = 0.0f32;
    for c in s.chars() {
        let (m, bmp) = font.rasterize(c, px);
        let (gx, gy) = (x as i32 + m.xmin, asc - m.ymin - m.height as i32);
        for yy in 0..m.height { for xx in 0..m.width {
            let (tx, ty) = (gx + xx as i32, gy + yy as i32);
            if tx >= 0 && ty >= 0 && (tx as usize) < iw && (ty as usize) < ih { let a = &mut rgba[(ty as usize * iw + tx as usize) * 4 + 3]; *a = (*a).max(bmp[yy * m.width + xx]) }
        } }
        x += m.advance_width;
    }
    Some(Image { w: iw as u32, h: ih as u32, rgba })
}

/// `text_image` lines split at '\n' and word-wrapped to `max` px, stacked top to bottom.
pub(crate) fn wrapped_text(font: &fontdue::Font, s: &str, px: f32, max: Option<f32>) -> Option<Image> {
    let mut lines = vec![];
    for para in s.split('\n') {
        let mut cur = String::new();
        for word in para.split(' ') {
            let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            let wpx: f32 = cand.chars().map(|c| font.metrics(c, px).advance_width).sum();
            if max.is_some_and(|m| wpx > m) && !cur.is_empty() { lines.push(std::mem::replace(&mut cur, word.to_string())) } else { cur = cand }
        }
        lines.push(cur);
    }
    let imgs: Vec<Image> = lines.iter().filter_map(|l| text_image(font, if l.is_empty() { " " } else { l }, px)).collect();
    let (w, hh) = (imgs.iter().map(|i| i.w).max()?, imgs.iter().map(|i| i.h).sum::<u32>());
    let mut rgba = vec![255u8; (w * hh * 4) as usize];
    for p in rgba.chunks_mut(4) { p[3] = 0 }
    let mut y0 = 0;
    for im in &imgs {
        for y in 0..im.h { let d = ((y0 + y) * w * 4) as usize; let s = (y * im.w * 4) as usize; rgba[d..d + (im.w * 4) as usize].copy_from_slice(&im.rgba[s..s + (im.w * 4) as usize]) }
        y0 += im.h;
    }
    Some(Image { w, h: hh, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_layout_matches_stable() {
        // collapsed, expanded ×3, collapsed: 48 apart, +10 entering, between and leaving the expanded set
        let rows: Vec<Key> = vec![(0, None), (1, Some(0)), (1, Some(1)), (1, Some(2)), (2, None)];
        let (ys, range) = SongSelect::row_ys(&rows);
        assert_eq!(ys, vec![200.0, 258.0, 316.0, 374.0, 432.0]);
        assert_eq!(range, 232.0);
    }

    #[test]
    fn click_selects_and_wheel_scrolls() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() { return eprintln!("skip: no install") }
        let res: Vec<Resources> = ["osu!gameplay.dll", "osu!ui.dll"].iter().map(|d| Resources::open(inst.join(d)).unwrap()).collect();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &b, hires: true };
        let sets = scan(&inst, "Title");
        let start = sets.iter().position(|s| s.len() > 1).unwrap();
        let mut s = SongSelect::new(sets, &skin, &b, start).unwrap();
        let size = (1280, 720);
        let mut t = 0.0;
        let mut step = |s: &mut SongSelect, m: (f32, f32), btn: i32, wheel: f32| { t += 16.0; s.update(t, m, btn, wheel, &[], size, false) };
        for _ in 0..200 { step(&mut s, (900.0, 10.0), 0, 0.0); }
        // the panel of the second difficulty, clicked (press + release without moving): selected, then clicking it again plays
        let p = &s.panels[&(start, Some(1))];
        let at = ((p.x + 100.0) * 1.5, (p.y - s.scroll as f32) * 1.5);
        step(&mut s, at, 0, 0.0);
        step(&mut s, at, 1, 0.0);
        let (snd, _) = step(&mut s, at, 0, 0.0);
        assert_eq!(s.sel, (start, 1));
        assert!(snd.contains(&"select-difficulty"));
        for _ in 0..60 { step(&mut s, at, 0, 0.0); }
        let p = &s.panels[&(start, Some(1))];
        let at = ((p.x + 100.0) * 1.5, (p.y - s.scroll as f32) * 1.5);
        step(&mut s, at, 1, 0.0);
        assert_eq!(step(&mut s, at, 0, 0.0).1, Action::Play);
        // wheel down scrolls further down the list
        let before = s.scroll;
        step(&mut s, at, 0, -3.0);
        for _ in 0..30 { step(&mut s, at, 0, 0.0); }
        assert!(s.scroll > before, "{} !> {before}", s.scroll);
    }

    #[test]
    fn bpm_min_max_common() {
        let tp = |time: f64, bl: f64, un: bool| osu_beatmap::TimingPoint { time, beat_length: bl, meter: 4, sample_set: 0, sample_index: 0, volume: 100, uninherited: un, effects: 0 };
        // 120 BPM for 10 s, an inherited point, then 150 BPM for 30 s
        let tps = [tp(0.0, 500.0, true), tp(5000.0, -100.0, false), tp(10000.0, 400.0, true)];
        assert_eq!(bpm_range(&tps, 40000.0), (120.0, 150.0, 150.0));
        assert_eq!(bpm_range(&tps[..1], 40000.0), (120.0, 120.0, 120.0));
    }

    #[test]
    fn star_pop_scale() {
        // 2.5 stars: two full stars and a half one (min 0.5 + 0.08), rest empty; star 0 pops 130 ms after the panel appears
        let s = |j: usize, stars: f64| { let rem = stars.min(10.0) - j as f64; if rem <= 0.0 { 0.0 } else { 0.6 * ((rem.min(1.0) + j as f64 * 0.04) as f32).max(0.5) } };
        assert_eq!(s(0, 2.5), 0.6);
        assert!((s(2, 2.5) - 0.6 * 0.58).abs() < 1e-6);
        assert_eq!(s(3, 2.5), 0.0);
        assert_eq!(out_back(0.0), 0.0);
    }
}
