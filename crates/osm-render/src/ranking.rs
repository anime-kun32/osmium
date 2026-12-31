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
//! - Scroll (rect (0, 0, vw, 480), top margin 60): with the ranking dialog the content is 480·1.875 − 60 = 840 high in a
//!   420 view, so it scrolls 0..420 (wheel 100 per notch from the projected rest point; options panel physics). Everything above scrolls except
//!   the background, the rotating overlay, the back button, the flash and the "▼ Online Ranking ▼" button (dialog-style, BlueViolet,
//!   (vw/2 − 100, 454) 200×30, FadeOut 50 once scrolled past 20, FadeIn 50 back; click → scroll to 420 with decay −0.99).
//! - Ranking dialog (only for a passed, non-Relax / Autopilot play that is not a watched replay), at y 480 of the content,
//!   drawn under it: `ranking-dialog-left` / stretched `-middle` (168.75, vw − 343.75 wide) / `-right` (field 8) α 220, "You achieved the #N
//!   score on local rankings!" 22 Centre (vw − 410, 20) (255,203,33) fading in 400, logged out: "Guest player name:" 12 (vw − 520, 40) + the
//!   name box (vw − 420, 40), "Save replay to Replays folder" checkbox (0.7) at (vw − 160, 10), "Checking map rating..." 16 Centre (vw/2, 355),
//!   10 `star3` Centre (vw/2 − 144 + 32i, 380) black α 50; the rest fades in 300 when shown (at once).
//! - Added (not stable): the play's pp (rosu-pp, `draw_pp`): the number in the skin's score font at the counts' size, "pp" in the text
//!   face at its height; right of the score bar on the score's line when it fits before the grade (widescreen), else left of the HP graph
//!   above the back button; fading in over 400 ms with the grade.
//!
//! Online part (rating, results, medals): `online.rs`. Not ported: the name box's editing, the hit-error / unstable-rate tooltip on the graph, taiko / catch / mania layouts.
use crate::draw::{Canvas, Cmd};
use crate::skinned::{ease_out, Sp};

#[path = "extras/ranking.rs"]
mod extras;
mod online;
mod team;
pub use online::{net_float, OnlineSetup, Out as OnlineOut};
use osm_assets::{Image, Resources, SkinLookup};
use osm_beatmap::judge::Judged;
use std::{collections::HashMap, sync::Arc};

/// stable's score object, osu! mode.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Score {
    pub n300: i32,
    pub n100: i32,
    pub n50: i32,
    pub geki: i32,
    pub katu: i32,
    pub miss: i32,
    pub max_combo: i32,
    pub score: i32,
    pub mods: i32,
    /// an osu!mania play (its accuracy / grade rules, sprites and 7-digit score), with ScoreV2's accuracy when `v2`
    pub mania: bool,
    pub v2: bool,
    /// an osu!catch play (its accuracy / grade rules and count sprites)
    pub catch: bool,
    /// an osu!taiko play (its accuracy rule and count sprites)
    pub taiko: bool,
    /// max combo ≥ the map's (base ruleset)
    pub perfect: bool,
    /// a Target Practice play: its hits' accuracies summed (its accuracy is that over the objects judged)
    pub target: Option<f32>,
    /// HP graph samples (song ms, HP / 200), one per judgement in `0x1F000706` (hits and misses; Player)
    pub hp: Vec<(f32, f32)>,
    /// "Artist - Title [Version]", mapper, player, date shown
    pub title: String,
    pub creator: String,
    pub player: String,
    pub date: String,
    /// osmium's add-on mods the play ran with (their cfg keys; `addons::played_mods`): their icons follow the mods'
    pub addon_mods: Vec<String>,
    /// local pp (rosu-pp; stable shows none offline)
    pub pp: Option<f64>,
    /// a play under the Lazer mod: its accuracy and (slider ticks / repeats, tails) hit, which its accuracy, rank and pp go by
    pub lazer: Option<(f32, (u32, u32))>,
    /// ...and its statistics as its replay's score info keeps them
    pub lazer_score: Option<osm_db::LazerScoreInfo>,
}

impl Score {
    /// `map_max`: the map's max combo (a perfect play's).
    pub fn from_judged(j: &Judged, map_max: i32, mods: i32) -> Self {
        let last = j.events.last();
        let mut s = Score {
            mods,
            score: last.map_or(0, |e| e.score),
            max_combo: j.events.iter().map(|e| e.combo).max().unwrap_or(0),
            ..Default::default()
        };
        if let Some(e) = last {
            (s.n300, s.n100, s.n50, s.miss) = (e.n300, e.n100, e.n50, e.miss)
        }
        if let Some(l) = &j.lazer {
            // lazer: its accuracy, a perfect play's combo, and the health after every result
            use osm_beatmap::judge::lazer::Res;
            s.lazer = Some((
                l.accuracy.last().copied().unwrap_or(1.0) as f32,
                (
                    (l.count(Res::LargeTickHit)) as u32,
                    l.count(Res::SliderTailHit) as u32,
                ),
            ));
            s.perfect = s.max_combo >= l.max_combo;
            let (stats, max) = l.statistics();
            let owned =
                |v: Vec<(&str, i32)>| v.into_iter().map(|(k, n)| (k.to_string(), n)).collect();
            s.lazer_score = Some(osm_db::LazerScoreInfo {
                statistics: owned(stats),
                maximum_statistics: owned(max),
                total_score_without_mods: l.score_without_mods,
            });
            s.hp = j
                .events
                .iter()
                .map(|e| (e.t as f32, (e.hp / 200.0) as f32))
                .collect();
            return s;
        }
        if let Some(m) = &j.mania {
            // mania: 320s count as gekis, 200s as katus; the score is the rounded final total; perfect = no 100 / 50 / miss and under 10 % 200s
            (s.mania, s.v2) = (true, m.v2);
            if let Some(e) = last {
                (s.geki, s.katu) = (e.geki, e.katu)
            }
            s.score = m.final_score.unwrap_or(s.score);
            let total = s.n300 + s.n100 + s.n50 + s.miss + s.geki + s.katu;
            s.perfect = s.miss + s.n50 + s.n100 == 0 && (s.katu as f32 / total as f32) < 0.1;
            s.hp = hp_graph(j);
            return s;
        }
        if let Some(tp) = &j.taiko {
            // taiko: gekis / katus are big notes hit with both keys (great / good); the score is the final total
            s.taiko = true;
            if let Some(e) = last {
                (s.geki, s.katu) = (e.geki, e.katu)
            }
            s.score = tp.final_score.unwrap_or(s.score);
            s.hp = hp_graph(j);
            s.perfect = map_max - s.max_combo <= 0;
            return s;
        }
        if j.catch.is_some() {
            // catch: 300s are fruits (gekis the clean combo ends), 100s droplets, 50s tiny droplets, katus missed tiny droplets
            s.catch = true;
            if let Some(e) = last {
                (s.geki, s.katu) = (e.geki, e.katu)
            }
            s.score = j
                .catch
                .as_ref()
                .and_then(|c| c.final_score)
                .unwrap_or(s.score);
            s.hp = hp_graph(j);
            s.perfect = map_max - s.max_combo <= 0;
            return s;
        }
        // (Target Practice's scoring counts neither)
        if let Some(hits) = &j.target {
            s.target = Some(hits.last().map_or(0.0, |h| h.total))
        }
        for e in j.events.iter().filter(|_| j.target.is_none()) {
            // base ruleset handler: 514 / 1026 count a katu, 1028 a geki
            match e.code {
                514 | 1026 => s.katu += 1,
                1028 => s.geki += 1,
                _ => {}
            }
        }
        s.hp = hp_graph(j);
        s.perfect = map_max - s.max_combo <= 0;
        s
    }

    /// A saved score (scores.db / .osr): its counts, mods and HP graph ("time|hp," samples), player and date.
    pub fn from_saved(s: &osm_db::Score) -> Self {
        let n = |v: i16| v as u16 as i32;
        let hp = s
            .hp_graph
            .split(',')
            .filter_map(|p| {
                let (t, v) = p.split_once('|')?;
                Some((t.parse().ok()?, v.parse().ok()?))
            })
            .collect();
        // .NET ticks → Unix seconds
        let unix = (s.timestamp_ticks - 621_355_968_000_000_000).div_euclid(10_000_000);
        Score {
            n300: n(s.n300),
            n100: n(s.n100),
            n50: n(s.n50),
            geki: n(s.geki),
            katu: n(s.katu),
            miss: n(s.miss),
            max_combo: n(s.max_combo),
            score: s.score,
            mods: s.mods,
            mania: s.mode == 3,
            catch: s.mode == 2,
            taiko: s.mode == 1,
            v2: s.mods & crate::modselect::SCORE_V2 != 0,
            perfect: s.perfect,
            hp,
            player: s.player.clone(),
            date: date_string(unix),
            target: s
                .target_practice_acc
                .filter(|_| s.mods & crate::modselect::TARGET != 0)
                .map(|v| v as f32),
            ..Default::default()
        }
    }

    /// (50·n50 + 100·n100 + 300·n300) / (300·total), f32 like stable
    pub fn accuracy(&self) -> f32 {
        if let Some(total) = self.target {
            return total / (self.n300 + self.n100 + self.n50 + self.miss) as f32;
        }
        if let Some((acc, _)) = self.lazer {
            return acc;
        }
        if self.catch {
            return osm_beatmap::catch::judge::accuracy(&self.event()) as f32;
        }
        if self.taiko {
            return osm_beatmap::taiko::judge::accuracy(&self.event()) as f32;
        }
        if self.mania {
            let e = osm_beatmap::judge::Event {
                t: 0,
                obj: 0,
                part: osm_beatmap::judge::Part::Circle,
                code: 0,
                pos: (0.0, 0.0),
                score: 0,
                combo: 0,
                hp: 0.0,
                n300: self.n300,
                n100: self.n100,
                n50: self.n50,
                miss: self.miss,
                geki: self.geki,
                katu: self.katu,
                update: 0,
                aim: None,
            };
            return (osm_beatmap::mania::judge::accuracy(&e, self.v2) / 100.0) as f32;
        }
        (50 * self.n50 + 100 * self.n100 + 300 * self.n300) as f32
            / (300 * (self.n300 + self.n100 + self.n50 + self.miss)) as f32
    }

    /// The counts as a judge event (for the rulesets' accuracy / grade rules).
    fn event(&self) -> osm_beatmap::judge::Event {
        osm_beatmap::judge::Event {
            t: 0,
            obj: 0,
            part: osm_beatmap::judge::Part::Circle,
            code: 0,
            pos: (0.0, 0.0),
            score: 0,
            combo: 0,
            hp: 0.0,
            n300: self.n300,
            n100: self.n100,
            n50: self.n50,
            miss: self.miss,
            geki: self.geki,
            katu: self.katu,
            update: 0,
            aim: None,
        }
    }

    /// The grade of a passed play.
    pub fn grade(&self) -> &'static str {
        use osm_beatmap::score::Grade::*;
        if self.catch {
            return match osm_beatmap::catch::judge::grade(&self.event(), self.mods) {
                XH => "XH",
                SH => "SH",
                X => "X",
                S => "S",
                A => "A",
                B => "B",
                C => "C",
                _ => "D",
            };
        }
        if self.mania {
            let e = osm_beatmap::judge::Event {
                t: 0,
                obj: 0,
                part: osm_beatmap::judge::Part::Circle,
                code: 0,
                pos: (0.0, 0.0),
                score: 0,
                combo: 0,
                hp: 0.0,
                n300: self.n300,
                n100: self.n100,
                n50: self.n50,
                miss: self.miss,
                geki: self.geki,
                katu: self.katu,
                update: 0,
                aim: None,
            };
            return match osm_beatmap::mania::judge::grade(&e, self.v2, self.mods) {
                XH => "XH",
                SH => "SH",
                X => "X",
                S => "S",
                A => "A",
                B => "B",
                C => "C",
                D => "D",
                _ => "D",
            };
        }
        if let Some((acc, _)) = self.lazer {
            return match osm_beatmap::judge::lazer::grade(acc as f64, self.miss, self.mods) {
                XH => "XH",
                SH => "SH",
                X => "X",
                S => "S",
                A => "A",
                B => "B",
                C => "C",
                _ => "D",
            };
        }
        if self.target.is_some() {
            return match osm_beatmap::score::target_grade(
                self.accuracy(),
                self.n50,
                self.n300 + self.n100 + self.n50 + self.miss,
                self.perfect,
                self.mods,
            ) {
                XH => "XH",
                SH => "SH",
                X => "X",
                S => "S",
                A => "A",
                B => "B",
                C => "C",
                _ => "D",
            };
        }
        let total = (self.n300 + self.n100 + self.n50 + self.miss) as f32;
        let (r300, r50) = (self.n300 as f32 / total, self.n50 as f32 / total);
        let hidden = self.mods & (8 | 1024) != 0;
        if r300 == 1.0 {
            return if hidden { "XH" } else { "X" };
        }
        if r300 as f64 > 0.9 && r50 as f64 <= 0.01 && self.miss == 0 {
            return if hidden { "SH" } else { "S" };
        }
        if (r300 as f64 > 0.8 && self.miss == 0) || r300 as f64 > 0.9 {
            return "A";
        }
        if (r300 as f64 > 0.7 && self.miss == 0) || r300 as f64 > 0.8 {
            return "B";
        }
        if r300 as f64 > 0.6 {
            "C"
        } else {
            "D"
        }
    }
}

/// The ranking graph's samples (Player's `HpGraph`): one per result the hit-object manager hands out (circles, slider ends, spinners;
/// every catch result; mania judgements) whose code is a hit or miss (`0x1F000706`), the HP then over the HP a perfect play has after that
/// object (`MaxHp`, from the HP calibration's last pass; objects without one, like a slider's head, add none), capped at 1. A clean play
/// stays at the top whatever the drain; catch's droplets, tiny droplets and bananas add none.
fn hp_graph(j: &Judged) -> Vec<(f32, f32)> {
    use osm_beatmap::judge::Part;
    j.events
        .iter()
        .filter(|e| {
            e.code & 0x1F00_0706 > 0
                && (j.mania.is_some()
                    || matches!(
                        e.part,
                        Part::Circle | Part::Final | Part::Spin | Part::Catch
                    ))
        })
        .filter_map(|e| {
            let m = *j.max_hp.get(e.obj)?;
            (m > 0.0).then(|| (e.t as f32, (e.hp / m).min(1.0) as f32))
        })
        .collect()
}

/// The play's max combo for its ruleset: catch counts its fruits and droplets, osu! its objects' (`map_max_combo`).
pub fn max_combo(bm: &osm_beatmap::Beatmap, j: &Judged) -> i32 {
    if let Some(t) = &j.taiko {
        return t.hits_possible;
    }
    match &j.catch {
        Some(c) => c
            .objs
            .iter()
            .filter(|o| {
                matches!(
                    o.kind,
                    osm_beatmap::catch::CatchKind::Fruit | osm_beatmap::catch::CatchKind::Droplet
                )
            })
            .count() as i32,
        None => map_max_combo(bm),
    }
}

/// The map's max combo, counted like stable: one per object, plus a slider's ticks, repeats and end. (Not by judging a perfect play: that
/// took over a second on long maps, at every exit, and came out short where Auto can't hit everything, as on 2B maps.)
pub fn map_max_combo(bm: &osm_beatmap::Beatmap) -> i32 {
    (0..bm.hit_objects.len())
        .map(|i| {
            1 + osm_beatmap::slider::SliderInfo::new(bm, i)
                .map_or(0, |s| s.score_points.len() as i32)
        })
        .sum()
}

/// Icons of the add-on mods with these cfg keys (those still loaded), made like the skin's `like` icon.
fn addon_icons(keys: &[String], like: Option<Sp>) -> Vec<Option<Sp>> {
    let (Some(like), false) = (like, keys.is_empty()) else {
        return vec![];
    };
    let all = crate::extras::addons::mods();
    keys.iter()
        .filter_map(|k| all.iter().find(|m| &m.key == k))
        .map(|m| Some(crate::modselect::addon_icon(m, &like)))
        .collect()
}

/// `Enum.GetValues(typeof(Mods))` order (by value, composites included), lowercased for `selection-mod-<name>`.
pub(crate) const MODS: [(i32, &str); 35] = [
    (1, "nofail"),
    (2, "easy"),
    (4, "touchdevice"),
    (8, "hidden"),
    (16, "hardrock"),
    (32, "suddendeath"),
    (64, "doubletime"),
    (128, "relax"),
    (256, "halftime"),
    (512, "nightcore"),
    (1024, "flashlight"),
    (2048, "autoplay"),
    (4096, "spunout"),
    (8192, "relax2"),
    (16384, "perfect"),
    (0x8000, "key4"),
    (0x10000, "key5"),
    (0x20000, "key6"),
    (0x40000, "key7"),
    (0x80000, "key8"),
    (0x100000, "fadein"),
    (0x100458, "scoreincreasemods"),
    (0x200000, "random"),
    (0x400000, "cinema"),
    (0x800000, "target"),
    (0x1000000, "key9"),
    (0x2000000, "keycoop"),
    (0x4000000, "key1"),
    (0x8000000, "key3"),
    (0x10000000, "key2"),
    (0x1F0F8000, "keymod"),
    (0x20000000, "scorev2"),
    (0x40000000, "mirror"),
    (0x5F1FB4BB, "freemodallowed"),
    // osmium's Lazer mod (no skin texture: `modselect::lazer_icon`)
    (crate::modselect::LAZER, "lazer"),
];

/// Mod icon names shown for `mods`, in slot order (a composite keeps its slot though no texture exists for it).
pub fn mod_slots(mods: i32) -> Vec<&'static str> {
    MODS.iter()
        .filter(|&&(v, _)| {
            mods & v != 0 && !(v == 64 && mods & 512 > 0) && !(v == 32 && mods & 16384 > 0)
        })
        .map(|m| m.1)
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    None,
    Retry,
    Replay,
    Back,
    /// the versus results: a player's row was clicked, their score is to show (`show_player`)
    ShowPlayer(u8),
    /// an online score's Replay: its replay is to be downloaded (`replay_loading`, then `replay_unavailable` or leaving with Replay)
    FetchReplay,
}

/// A count item: sprite (origin, scale from → to, depth, transform start) and its "{n}x" text (at, start).
struct Item {
    sp: Option<Sp>,
    pos: (f32, f32),
    origin: (f32, f32),
    scale: (f32, f32),
    depth: f32,
    at: f64,
    text: Option<(String, (f32, f32), f64)>,
    tint: [f32; 3],
    rot: f32,
}

pub struct Ranking {
    s: Score,
    /// showing a watched replay's result: no Retry
    replay_view: bool,
    /// an online score (its replay is downloaded); the download running; the Replay button gone (since); the scrolling sprites'
    /// blackness (now, target, last step)
    pub online_replay: bool,
    loading: bool,
    replay_gone: Option<f64>,
    black: (f32, f32, f64),
    /// the back button hidden (a video export: nothing to click)
    pub no_back: bool,
    /// the screen is fading out (stable's FadeState 0): hovers, the wheel, scrolling and releases go on; new presses, keys and drag
    /// movement are dropped
    pub leaving: bool,
    panel: Option<Sp>,
    graph: Option<Sp>,
    title_sp: Option<Sp>,
    overlay: Option<Sp>,
    grade: Option<Sp>,
    retry: Option<Sp>,
    replay: Option<Sp>,
    mods: Vec<Option<Sp>>,
    glyphs: Vec<(char, Sp)>,
    items: Vec<Item>,
    fonts: [Option<fontdue::Font>; 2],
    text: HashMap<(String, u32, bool), Arc<Image>>,
    /// Aller Bold (the name box's text)
    bold: Option<fontdue::Font>,
    /// screen start, T0, grade start (T0 + N); skipped and the score digits' clock (T0, or skip time − 7000)
    created: f64,
    t0: f64,
    grade_at: f64,
    skipped: bool,
    digits_t0: f64,
    /// Retry / Replay hover: (hovered, since, alpha then)
    hover: [(bool, f64, f32); 2],
    back: crate::back::BackButton,
    /// (beat index, beat length) of the music, set by the caller each frame (the back chevron's heartbeat)
    pub beat: Option<(i64, f64)>,
    prev_buttons: i32,
    bg: Option<Arc<Image>>,
    dark: (f32, f64),
    /// the darkness is the game's background manager's (`crate::bg_darkness`; off for video exports)
    pub shared_dark: bool,
    /// HP graph segments (virtual units), green
    segs: Vec<((f32, f32), (f32, f32), bool)>,
    /// the scroll container; last update (ms)
    scroll: crate::options::Scroll,
    last_t: f64,
    dialog: Option<RankDialog>,
    /// drag-scroll after a press nothing took
    pan: crate::options::DragPan,
    /// scrollbar thumb: (shown, since, alpha then), hovered; mouse inside the window last update
    bar: (bool, f64, f32),
    bar_hov: bool,
    bar_drawn: Option<[f32; 4]>,
    mouse_in: bool,
    /// Save replay checkbox press waiting for its release, virtual; the left button was down last update
    check_press: Option<(f32, f32)>,
    check_release: bool,
    /// the versus results (stable's `RankingVs`)
    vs: Option<VsView>,
}

/// What the versus results show: the match's board (moved from the play), each player's score (by slot; passed or not), the match's
/// mods, when the match was played ("yy/MM/dd hh:mm:ss"), team mode (no winner banner), tag team VS, a tag match (stable's tag results: only the
/// own score, the board at (515, 120) and not clickable, the solo grade, the mods along the bottom).
pub struct VsResults {
    pub board: crate::scoreboard::Scoreboard,
    pub scores: HashMap<u8, (Score, bool)>,
    pub match_mods: i32,
    pub played_at: String,
    pub team_mode: bool,
    pub tag_team: bool,
    pub tag: bool,
}

/// The versus results' own parts: the results, the shown player's slot and whether that score passed, the winner banner and avatar,
/// the mod icons of the shown score (from when), the hint line.
struct VsView {
    r: VsResults,
    shown: u8,
    pass: bool,
    winner: Option<(Option<Sp>, Option<Arc<Image>>)>,
    mods: Vec<Option<Sp>>,
    mods_at: f64,
    hint: Option<Arc<Image>>,
    team: Option<team::TeamView>,
    /// the left panel as last drawn, and the previous score's, fading out from when (`LoadScore`: 100 ms)
    left: Vec<(f32, Cmd)>,
    old_left: (Vec<(f32, Cmd)>, f64),
}

/// the guest name box's length limit
const NAME_LIMIT: usize = 20;

/// Scroll view height (480 − the 60 top margin) and the content height with the dialog.
const VIEW: f32 = 420.0;
const CONTENT: f32 = 480.0 * 1.875 - 60.0;
/// scrollbar thumb height: max(14, view / content · view − 4)
const THUMB: f32 = VIEW / CONTENT * VIEW - 4.0;
const YELLOW_GREEN: [f32; 3] = [154.0, 205.0, 50.0];

/// The ranking dialog below the results (offline / logged-out parts).
struct RankDialog {
    left: Option<Sp>,
    mid: Option<Sp>,
    right: Option<Sp>,
    star: Option<Sp>,
    check: [Option<Sp>; 2],
    caps: Option<(Sp, Sp, Sp)>,
    /// local rank line (empty: none), guest label, name, Save replay label, rating line, button text
    rank: String,
    guest: String,
    name: String,
    save_label: String,
    rating: String,
    online: String,
    save: bool,
    /// Online Ranking button: (hovered, since); (shown, since, alpha then)
    hov: (bool, f64),
    vis: (bool, f64, f32),
    /// signed in (no guest name box); the online part; the English table
    logged_in: bool,
    net: Option<online::Online>,
    loc: HashMap<String, String>,
    /// the guest name box (pTextBox 12, 130 wide, ≤ 20 characters): focused since, its caret, the box's press, red border (typing past the limit)
    name_focus: Option<f64>,
    name_edit: crate::text_edit::TextEdit,
    name_press: Option<(f32, f32)>,
    name_red: bool,
}

const BLUE_VIOLET: [f32; 3] = [138.0, 43.0, 226.0];
const SKIN_PINK: [f32; 3] = [236.0, 117.0, 140.0];

impl RankDialog {
    fn loc_get(&self, k: &str) -> String {
        self.loc.get(k).cloned().unwrap_or_else(|| k.to_string())
    }
    fn button_alpha(&self, now: f64) -> f32 {
        let (on, t, from) = self.vis;
        from + (if on { 1.0 } else { 0.0 } - from) * prog(now, t, 50.0)
    }
    /// (x, y, w, h) virtual: 200 × 30 at (vw/2 − 100, 454), widened to the text
    fn button_rect(&self, vw: f32, text_w: f32) -> (f32, f32, f32, f32) {
        (
            crate::half_width_scaled(vw) - 100.0,
            454.0,
            text_w.max(200.0),
            30.0,
        )
    }
}

/// What the ranking dialog shows: `local_rank` (−1: none), the cfg user name, the English `OsuString` table; signed in, the online part.
pub struct DialogText<'a> {
    pub local_rank: i32,
    pub name: &'a str,
    pub loc: &'a HashMap<String, String>,
    pub online: Option<OnlineSetup>,
}

/// The local time zone's offset from UTC at Unix time `t`, in seconds.
pub(crate) fn local_offset_secs(t: i64) -> i64 {
    #[cfg(unix)]
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        let tt = t as libc::time_t;
        libc::localtime_r(&tt, &mut tm);
        tm.tm_gmtoff as i64
    }
    #[cfg(not(unix))]
    {
        let _ = t;
        0
    }
}

fn prog(now: f64, t: f64, ms: f64) -> f32 {
    ((now - t) / ms).clamp(0.0, 1.0) as f32
}
fn ease_in(x: f32) -> f32 {
    x * x
}

const GREEN: [f32; 3] = [154.0, 205.0, 50.0];
const RED: [f32; 3] = [255.0, 0.0, 0.0];

impl Ranking {
    /// `replay_view`: the result of a watched replay; `has_replay`: the score has replay frames (shows Replay); `dark`: the background's darkness
    /// when the screen opens.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        s: Score,
        skin: &SkinLookup,
        res: &[&Resources],
        now: f64,
        replay_view: bool,
        has_replay: bool,
        bg: Option<Arc<Image>>,
        dark: f32,
        dt: DialogText,
    ) -> Self {
        let get = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let ini = osm_assets::skin::SkinIni::load(skin.skin_dir.as_deref());
        let new_style = ini.new_style();
        let font = |n: &str| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        };
        let t0 = now + 300.0;
        let mut items = vec![];
        let mut k = 0.0;
        // each count's judgement sprite (its first frame)
        let first = |n: &str| {
            skin.frames(n, true).into_iter().next().map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let counts: Vec<(&str, (f32, f32), i32)> = if s.mania {
            vec![
                ("mania-hit300", (40.0, 160.0), s.n300),
                ("mania-hit200", (40.0, 220.0), s.katu),
                ("mania-hit50", (40.0, 280.0), s.n50),
                ("mania-hit300g", (240.0, 160.0), s.geki),
                ("mania-hit100", (240.0, 220.0), s.n100),
                ("mania-hit0", (240.0, 280.0), s.miss),
            ]
        } else if s.taiko {
            // taiko: greats and goods without the big ones, misses, then the big greats and goods
            vec![
                ("taiko-hit300", (40.0, 160.0), s.n300 - s.geki),
                ("taiko-hit100", (40.0, 220.0), s.n100 - s.katu),
                ("taiko-hit0", (40.0, 280.0), s.miss),
                ("taiko-hit300g", (240.0, 160.0), s.geki),
                ("taiko-hit100k", (240.0, 220.0), s.katu),
            ]
        } else {
            vec![
                ("hit300", (40.0, 160.0), s.n300),
                ("hit100", (40.0, 220.0), s.n100),
                ("hit50", (40.0, 280.0), s.n50),
                ("hit300g", (240.0, 160.0), s.geki),
                ("hit100k", (240.0, 220.0), s.katu),
                ("hit0", (240.0, 280.0), s.miss),
            ]
        };
        let text_at = |pos: (f32, f32)| (pos.0 + 40.0, pos.1 - if new_style { 16.0 } else { 25.0 });
        if s.catch {
            // catch: fruit sprites (orange for 300s and misses, droplets for 100s / 50s) in colours; overlays and the miss cross take no
            // slot of their own (they appear with the next element)
            let n = |v: i32| Some((format!("{v}x"), (0.0, 0.0)));
            // (sprite, pos, scale end, rotation, tint, count, overlay depth)
            let el: [(
                &str,
                (f32, f32),
                f32,
                f32,
                [f32; 3],
                Option<(String, (f32, f32))>,
                bool,
                f32,
            ); 6] = [
                (
                    "fruit-orange-overlay",
                    (40.0, 160.0),
                    0.5,
                    0.0,
                    [255.0; 3],
                    None,
                    true,
                    1.0,
                ),
                (
                    "fruit-orange",
                    (40.0, 160.0),
                    0.5,
                    0.0,
                    [255.0, 165.0, 0.0],
                    n(s.n300),
                    false,
                    1.0,
                ),
                (
                    "fruit-drop",
                    (40.0, 220.0),
                    0.6,
                    0.0,
                    [154.0, 205.0, 50.0],
                    n(s.n100),
                    false,
                    1.0,
                ),
                (
                    "fruit-drop",
                    (40.0, 280.0),
                    0.4,
                    4.0,
                    [173.0, 216.0, 230.0],
                    n(s.n50),
                    false,
                    1.0,
                ),
                (
                    "fruit-orange-overlay",
                    (240.0, 160.0),
                    0.4,
                    0.8,
                    [255.0; 3],
                    None,
                    true,
                    1.0,
                ),
                (
                    "hit0",
                    (220.0, 140.0),
                    0.2,
                    0.0,
                    [255.0; 3],
                    None,
                    true,
                    0.7,
                ),
            ];
            for (name, pos, end, rot, tint, text, overlay, start) in el.into_iter().chain([(
                "fruit-orange",
                (240.0, 160.0),
                0.4,
                0.8,
                [211.0, 211.0, 211.0],
                n(s.miss),
                false,
                1.0,
            )]) {
                let at = t0 + 300.0 + 300.0 * k;
                items.push(Item {
                    sp: first(name),
                    pos,
                    origin: (0.5, 0.5),
                    scale: (start, end),
                    depth: if overlay { 0.91 } else { 0.9 },
                    at,
                    text: text.map(|(v, _)| (v, text_at(pos), at + 200.0)),
                    tint,
                    rot,
                });
                if !overlay {
                    k += 1.0
                }
            }
        }
        let mut add = |sp: Option<Sp>,
                       pos: (f32, f32),
                       origin,
                       scale,
                       depth,
                       delay: f64,
                       text: Option<(String, (f32, f32))>| {
            let num = 300.0 + 300.0 * k;
            items.push(Item {
                sp,
                pos,
                origin,
                scale,
                depth,
                at: t0 + num + delay,
                text: text.map(|(s, p)| (s, p, t0 + num + 200.0)),
                tint: [255.0; 3],
                rot: 0.0,
            });
            k += 1.0;
        };
        for (n, pos, v) in counts.into_iter().filter(|_| !s.catch) {
            // new-style skins put the text 16 up (25 for old ones)
            add(
                first(n),
                pos,
                (0.5, 0.5),
                (1.0, 0.5),
                0.9,
                0.0,
                Some((format!("{v}x"), text_at(pos))),
            );
        }
        add(
            get("ranking-maxcombo"),
            (5.0, 300.0),
            (0.0, 0.0),
            (1.0, 1.0),
            0.81,
            0.0,
            Some((format!("{}x", s.max_combo), (15.0, 330.0))),
        );
        add(
            get("ranking-accuracy"),
            (182.0, 300.0),
            (0.0, 0.0),
            (1.0, 1.0),
            0.81,
            0.0,
            Some((format!("{:.2}%", s.accuracy() * 100.0), (194.0, 330.0))),
        );
        if s.perfect {
            add(
                get("ranking-perfect"),
                (260.0, 430.0),
                (0.5, 0.5),
                (1.1, 1.0),
                0.99,
                300.0,
                None,
            )
        }
        let grade_at = t0 + 300.0 + 300.0 * k;
        let f = ini.font("ScorePrefix");
        let glyphs = ('0'..='9')
            .map(|c| (c, format!("{f}-{c}")))
            .chain([
                ('.', format!("{f}-dot")),
                ('%', format!("{f}-percent")),
                ('x', format!("{f}-x")),
            ])
            .filter_map(|(c, n)| get(&n).map(|g| (c, g)))
            .collect();
        let segs = graph_segments(&s.hp, (165.0, 385.0, 186.0, 86.0));
        // No dialog for a watched replay or Relax / Autopilot
        let l = |k: &str| dt.loc.get(k).cloned().unwrap_or_else(|| k.to_string());
        let dialog = (!replay_view && s.mods & (128 | 8192) == 0).then(|| RankDialog {
            left: get("ranking-dialog-left"),
            mid: get("ranking-dialog-middle"),
            right: get("ranking-dialog-right"),
            star: get("star3"),
            check: [get("circle-full"), get("circle-empty")],
            caps: (|| {
                Some((
                    get("button-left")?,
                    get("button-middle")?,
                    get("button-right")?,
                ))
            })(),
            rank: if dt.local_rank > -1 {
                l("RankingDialog_LocalRanking").replace("{0}", &dt.local_rank.to_string())
            } else {
                String::new()
            },
            guest: l("RankingDialog_GuestPlayerName"),
            name: dt.name.to_string(),
            save_label: l("RankingDialog_SaveReplay"),
            rating: l("RankingDialog_CheckingMapRating"),
            online: "Online Ranking".into(),
            save: false,
            hov: (false, f64::MIN),
            vis: (true, f64::MIN, 1.0),
            logged_in: dt.online.as_ref().is_some_and(|o| o.logged_in),
            net: None,
            loc: dt.loc.clone(),
            name_focus: None,
            name_edit: Default::default(),
            name_press: None,
            name_red: false,
        });
        let mut dialog = dialog;
        if let (Some(d), Some(setup)) = (dialog.as_mut(), dt.online) {
            d.net = Some(online::Online::new(setup, skin, res, (0.0, 0.0)))
        }
        Self {
            replay_view,
            no_back: false,
            leaving: false,
            online_replay: false,
            loading: false,
            replay_gone: None,
            black: (0.0, -1.0, f64::NAN),
            panel: get("ranking-panel"),
            graph: get("ranking-graph"),
            title_sp: get("ranking-title"),
            overlay: get("ranking-background-overlay"),
            grade: get(&format!("ranking-{}", s.grade())),
            // Old skins take `ranking-retry` / `ranking-replay` from anywhere; new-style ones only a skin-folder
            // `ranking-retry` (no replay one), else the pause buttons stand in
            retry: (if new_style {
                skin.skin_dir
                    .clone()
                    .and_then(|d| {
                        SkinLookup {
                            beatmap_dir: None,
                            skin_dir: Some(d),
                            builtin: &[],
                            hires: skin.hires,
                        }
                        .find("ranking-retry")
                    })
                    .map(|f| Sp {
                        img: Arc::new(f.img),
                        scale: f.scale,
                    })
            } else {
                get("ranking-retry")
            })
            .or_else(|| get("pause-retry")),
            replay: if has_replay {
                (if new_style {
                    None
                } else {
                    get("ranking-replay")
                })
                .or_else(|| get("pause-replay"))
            } else {
                None
            },
            mods: mod_slots(s.mods)
                .iter()
                .map(|n| {
                    if *n == "lazer" {
                        crate::modselect::lazer_icon(skin)
                    } else {
                        get(&format!("selection-mod-{n}"))
                    }
                })
                .chain(addon_icons(&s.addon_mods, get("selection-mod-hardrock")))
                .collect(),
            glyphs,
            items,
            fonts: [font("Aller"), font("Aller_Lt")],
            bold: font("Aller_Bd"),
            text: HashMap::new(),
            created: now,
            t0,
            grade_at,
            skipped: false,
            digits_t0: t0,
            hover: [(false, f64::MIN, 0.7); 2],
            back: crate::back::BackButton::new(skin, res, true),
            beat: None,
            prev_buttons: !0,
            bg,
            dark: (dark, f64::NAN),
            shared_dark: false,
            segs,
            s,
            scroll: crate::options::Scroll {
                pos: 0.0,
                vel: 0.0,
                decay: -0.98,
                max: if dialog.is_some() {
                    CONTENT - VIEW
                } else {
                    0.0
                },
            },
            last_t: now,
            dialog,
            pan: Default::default(),
            bar: (false, f64::MIN, 0.0),
            bar_hov: false,
            bar_drawn: None,
            mouse_in: false,
            check_press: None,
            check_release: false,
            vs: None,
        }
    }

    /// The versus results (stable's `RankingVs`), from a screen built with the own score as a watched one's (no Retry, Replay or
    /// ranking dialog): the board moves to the right, the own row is clicked, the winner (head-to-head, a clear first place) drops in.
    pub fn into_versus(
        mut self,
        mut r: VsResults,
        skin: &SkinLookup,
        res: &[&Resources],
        now: f64,
        (w, h): (usize, usize),
    ) -> Self {
        let vw = w as f32 / (h as f32 / 480.0);
        // team VS: the play hid the rows and the team displays (`TeamplayOverlay.Hide`); its own results (`RankingTeamVs`)
        let team = r.team_mode.then(|| {
            r.board.team_hide(now);
            let (failed, winner) = (
                [r.board.team_failed(1), r.board.team_failed(2)],
                r.board.team_winner(),
            );
            team::TeamView::new(
                &r.board.vs_rows(),
                &r.scores,
                failed,
                winner,
                r.tag_team,
                skin,
                self.bold.as_ref(),
                now,
                h as f32,
            )
        });
        if r.tag {
            r.board.to_tag_results(vw, now, h as f32)
        } else {
            r.board.to_results(vw, now, h as f32)
        }
        let get = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let order = r.board.vs_order();
        let winner = (!r.team_mode && !r.tag && order.len() > 1 && order[0].1 != order[1].1)
            .then(|| (get("ranking-winner"), r.board.vs_avatar_of(order[0].0)));
        let own = r.board.vs_own().map_or(0, |o| o.0);
        let hint = self
            .bold
            .as_ref()
            .filter(|_| !r.tag)
            .and_then(|f| {
                crate::select::text_image(
                    f,
                    "Click a player tab to view their score! Hit F2 to export your replay.",
                    14.0 * h as f32 / 768.0 * 4.0 / 3.0,
                )
            })
            .map(Arc::new);
        self.vs = Some(VsView {
            r,
            shown: own,
            pass: true,
            winner,
            mods: vec![],
            mods_at: now,
            hint,
            team,
            left: vec![],
            old_left: (vec![], f64::MIN),
        });
        self.show_player(own, skin, res, now, h as f32);
        self
    }

    /// `LoadScore` for a player's row: their score (the match's mods added) takes the panel; the rows snap back, theirs slides out.
    pub fn show_player(
        &mut self,
        slot: u8,
        skin: &SkinLookup,
        res: &[&Resources],
        now: f64,
        h: f32,
    ) {
        let Some(v) = self.vs.as_mut() else { return };
        // (the tag results' rows don't move: the own score shows)
        if !v.r.tag {
            v.r.board.select_row(slot, now, h)
        }
        // (team VS's results load no score for a row)
        if v.team.is_some() {
            return;
        }
        let Some((mut sc, pass)) = v.r.scores.get(&slot).cloned() else {
            return;
        };
        sc.mods |= v.r.match_mods;
        (sc.title, sc.creator) = (self.s.title.clone(), self.s.creator.clone());
        let get = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        // (the tag results list the mods in their bit order)
        let mut names = mod_slots(sc.mods);
        if v.r.tag {
            names.sort_by_key(|n| MODS.iter().find(|m| m.1 == *n).map_or(0, |m| m.0))
        }
        v.mods = names
            .iter()
            .map(|n| get(&format!("selection-mod-{n}")))
            .collect();
        (v.shown, v.pass, v.mods_at) = (slot, pass, now);
        v.old_left = (std::mem::take(&mut v.left), now);
        let loc = HashMap::new();
        let f = Self::new(
            sc,
            skin,
            res,
            self.t0 - 300.0,
            true,
            false,
            None,
            0.0,
            DialogText {
                local_rank: -1,
                name: "",
                loc: &loc,
                online: None,
            },
        );
        (self.s, self.items, self.grade, self.grade_at, self.segs) =
            (f.s, f.items, f.grade, f.grade_at, f.segs);
    }

    /// The versus results' board, drawn over the screen (with the skin's `scoreentry` font).
    pub fn draw_vs_board(&self, cv: &mut Canvas, sp: &crate::skinned::Sprites, now: f64) {
        if let Some(v) = &self.vs {
            v.r.board.draw(cv, sp, now)
        }
    }

    /// The skin changed: its sprites (and the layout its style decides), keeping the screen's state. The same screen built again
    /// for the same moment gives them.
    pub fn reskin(&mut self, skin: &SkinLookup, res: &[&Resources]) {
        let loc = HashMap::new();
        let f = Self::new(
            self.s.clone(),
            skin,
            res,
            self.t0 - 300.0,
            self.dialog.is_none(),
            self.replay.is_some(),
            None,
            0.0,
            DialogText {
                local_rank: -1,
                name: "",
                loc: &loc,
                online: None,
            },
        );
        (
            self.panel,
            self.graph,
            self.title_sp,
            self.overlay,
            self.grade,
            self.retry,
            self.mods,
            self.glyphs,
            self.items,
            self.back,
        ) = (
            f.panel, f.graph, f.title_sp, f.overlay, f.grade, f.retry, f.mods, f.glyphs, f.items,
            f.back,
        );
        if self.replay.is_some() {
            self.replay = f.replay
        }
        // a watched replay has no dialog; Relax / Autopilot neither, and `f` (not a replay view then) has none for the same reason
        if let (Some(d), Some(n)) = (self.dialog.as_mut(), f.dialog) {
            (d.left, d.mid, d.right, d.star, d.check, d.caps) =
                (n.left, n.mid, n.right, n.star, n.check, n.caps);
            if let Some(o) = &mut d.net {
                o.reskin(skin, res)
            }
        }
    }

    /// Within 5 s of T0 the first call jumps every animation to its end and returns false.
    fn try_skip(&mut self, now: f64) -> bool {
        if now - self.t0 < 5000.0 && !self.skipped {
            self.skipped = true;
            self.digits_t0 = now - 7000.0;
            return false;
        }
        true
    }

    /// The ranking dialog's choices when it is shown: the name in its box and the Save replay checkbox.
    pub fn dialog_choice(&self) -> Option<(String, bool)> {
        self.dialog.as_ref().map(|d| (d.name.clone(), d.save))
    }

    /// The guest name box has the keyboard (Esc / Enter only end its editing then, Space types).
    pub fn name_focused(&self) -> bool {
        self.dialog.as_ref().is_some_and(|d| d.name_focus.is_some())
    }

    /// Typing into the focused guest name box; returns its typing sounds. Past 20 characters a change is undone and the border turns red
    /// (until the next accepted change).
    pub fn type_name(&mut self, edits: &[crate::text_edit::Edit]) -> Vec<&'static str> {
        let Some(d) = self
            .dialog
            .as_mut()
            .filter(|d| d.name_focus.is_some() && !self.leaving)
        else {
            return vec![];
        };
        let before = d.name.clone();
        let sounds = d.name_edit.apply(&mut d.name, edits, true, NAME_LIMIT);
        if d.name != before {
            d.name_red = false
        } else if edits.iter().any(|e| !e.text.is_empty()) && d.name.chars().count() >= NAME_LIMIT {
            d.name_red = true
        }
        sounds
    }

    /// The guest name box in virtual units at scroll `sy`: (x, y, w, h).
    fn name_rect(&mut self, vw: f32, sy: f32, h: f32) -> [f32; 4] {
        let bh = self
            .bold_img("Ag", 12.0, h)
            .map_or(12.0, |i| i.h as f32 * 480.0 / h);
        [vw - 420.0, 480.0 - sy + 40.0, 130.0, bh]
    }

    fn bold_img(&mut self, s: &str, size: f32, h: f32) -> Option<Arc<Image>> {
        let pt = size * h / 768.0;
        let key = (format!("\u{1}{s}"), (pt * 4.0) as u32, false);
        if let Some(i) = self.text.get(&key) {
            return Some(i.clone());
        }
        let img = Arc::new(crate::select::text_image(
            self.bold.as_ref().or(self.fonts[0].as_ref())?,
            s,
            pt * 4.0 / 3.0,
        )?);
        self.text.insert(key, img.clone());
        Some(img)
    }

    /// The watched-replay result opens with the animations done.
    pub fn skip(&mut self, now: f64) {
        self.try_skip(now);
    }

    /// Retry (if any) then Replay (if any): (button, y)
    fn buttons(&self) -> Vec<(usize, f32)> {
        let mut v = vec![];
        let mut y = 360.0;
        if !self.replay_view {
            v.push((0, y));
            y += 60.0
        }
        if self.replay.is_some() {
            v.push((1, y))
        }
        v
    }

    fn button_sp(&self, i: usize) -> Option<&Sp> {
        if i == 0 {
            self.retry.as_ref()
        } else {
            self.replay.as_ref()
        }
    }

    fn button_alpha(&self, i: usize, now: f64) -> f32 {
        let (h, t, from) = self.hover[i];
        let a = if h {
            from + (1.0 - from) * prog(now, t, 200.0)
        } else {
            from + (0.7 - from) * prog(now, t, 200.0)
        };
        // the Replay button of a score without replay data fades out over 100 ms
        a * self
            .replay_gone
            .filter(|_| i == 1)
            .map_or(1.0, |g| 1.0 - prog(now, g, 100.0))
    }

    /// An online replay download starts (the scrolling sprites go half black, stable's 0.018 a frame) or ends.
    pub fn replay_loading(&mut self, on: bool) {
        self.loading = on;
        self.black.1 = if on { 0.5 } else { 0.0 }
    }

    /// The download brought no replay data: the Replay button fades out and takes no more clicks; the sprites brighten again.
    pub fn replay_unavailable(&mut self, now: f64) {
        self.replay_loading(false);
        self.replay_gone = Some(now)
    }

    /// One frame. `mouse` in window px, `buttons` held mouse buttons, `wheel` notches (+ = up), `keys`: '\n' (Enter / Space), '\x1b' (Esc).
    /// `taken`: another layer has the mouse; `wheel_taken`: the wheel. Sounds to play, and what to do next.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        now: f64,
        mouse: (f32, f32),
        buttons: i32,
        wheel: f32,
        keys: &[char],
        (w, h): (usize, usize),
        taken: bool,
    ) -> (Vec<&'static str>, Action) {
        let r = h as f32 / 480.0;
        let vw = w as f32 / r;
        let m = (mouse.0 / r, mouse.1 / r);
        let raw = buttons;
        let buttons = if taken { 0 } else { buttons };
        let press = buttons & !self.prev_buttons != 0 && !self.leaving;
        let keys = if self.leaving { &[][..] } else { keys };
        // raw: a press an overlay took is not a new press here once the overlay lets go
        self.prev_buttons = raw;
        let mut sounds = vec![];
        if let Some(v) = self.vs.as_mut() {
            let row = (!taken && !self.leaving)
                .then(|| v.r.board.row_at(m, vw, now))
                .flatten();
            v.r.board.hover_row(row, now);
            if let (true, Some(slot)) = (press && buttons & 1 != 0 && !v.r.tag, row) {
                return (vec!["click-short-confirm"], Action::ShowPlayer(slot));
            }
            if let Some(t) = v.team.as_mut() {
                if t.update(
                    (m.0, m.1 + self.scroll.pos),
                    press && buttons & 1 != 0,
                    !taken && !self.leaving,
                    vw,
                    now,
                    &mut sounds,
                ) {
                    crate::click::landed();
                    return (sounds, Action::None);
                }
            }
        }
        // wheel (input types 0 / 1): ±100 from where the scroll would come to rest, dropping velocity the other way
        // (also with nothing to scroll (no dialog): it overscrolls and springs back, as stable's)
        if wheel != 0.0 && !crate::click::held() {
            // (not while a press on a clickable is held, as stable's scroll areas)
            if (wheel < 0.0 && self.scroll.vel < 0.0) || (wheel > 0.0 && self.scroll.vel > 0.0) {
                self.scroll.vel = 0.0
            }
            let to = self.scroll.target() - 100.0 * wheel;
            self.scroll.go(to, 0.0);
        }
        let dt = (now - self.last_t).clamp(0.0, 100.0) as f32;
        self.last_t = now;
        let left = buttons & 3 != 0;
        // drag-scroll (`DragPan`)
        // (fading out: no drag events, so the drag holds where it last was, its idle time running, until the release)
        // (the thumb's hover is last frame's, as the dragger sprite's is when the drag event runs)
        if self.leaving && left {
            self.pan.stall(dt)
        } else {
            let contained = !taken && m.0 >= 0.0 && m.0 < vw && m.1 >= 0.0 && m.1 < 480.0;
            self.pan.update(
                &mut self.scroll,
                m,
                left,
                contained,
                self.bar_hov,
                dt,
                (CONTENT - VIEW) / (VIEW - THUMB - 4.0),
            );
        }
        let panning = self.pan.dragging();
        // the container's update doesn't move it while dragging (returns 0)
        if !panning {
            self.scroll.step(dt)
        }
        let sy = self.scroll.pos;
        // scrollbar thumb: 6 × THUMB at (vw − 8, 62 + pos / range · (view − THUMB − 4)), not scrolled with the content;
        // shown (FadeIn / FadeOut 50) while the mouse is over the container or it is scrolling, YellowGreen while hovered
        let range = self.scroll.max;
        self.mouse_in = !taken && m.0 >= 0.0 && m.0 < vw && m.1 >= 0.0 && m.1 < 480.0;
        let show = range > 0.0 && (self.mouse_in || self.scroll.vel.abs() > 0.01 || panning);
        if show != self.bar.0 {
            self.bar = (show, now, self.bar_alpha(now))
        }
        // hovered as last drawn; it's in the content's manager at depth 1.1, so it takes the hover from the buttons and the dialog's
        // parts under it (the dialog's manager is older); the newer back / online ranking buttons can't reach the right edge
        self.bar_hov = self.mouse_in && crate::options::thumb_hit(self.bar_drawn, m);
        let mc = if self.bar_hov { (-1e4, -1e4) } else { m };
        // what this press lands on: a clickable sprite takes it, so it cannot start a drag
        let mut took = false;
        // the dialog's online part (a medal dialog takes everything)
        let release = !left && self.check_release;
        self.check_release = left;
        self.online_pending(now, vw);
        if self.medal_open() {
            self.online_update(
                now,
                mc,
                480.0 - sy,
                press && !taken,
                release,
                keys,
                vw,
                &mut sounds,
            );
            return (sounds, Action::None);
        }
        if self.dialog.as_ref().is_some_and(|d| d.net.is_some()) && !taken {
            took |= self.online_update(now, mc, 480.0 - sy, press, release, keys, vw, &mut sounds)
        }
        let (back_hov, back) = self.back.update(
            now,
            if taken { (-1e4, -1e4) } else { m },
            press,
            self.beat,
            &mut sounds,
        );
        if back {
            return (sounds, Action::Back);
        }
        took |= back_hov;
        if let Some(d) = self.dialog.as_mut() {
            // the button hides once scrolled past 20 and only takes input while shown
            let show = sy <= 20.0;
            if show != d.vis.0 {
                d.vis = (show, now, d.button_alpha(now))
            }
            let tw = self
                .face_img(&d_online(&self.dialog), 14.0 * 30.0 / 18.0, h as f32, false)
                .map_or(0.0, |i| i.w as f32 * 480.0 / h as f32)
                + 1.7 * 14.0 * 30.0 / 18.0 * 4.0 / 3.0 * 480.0 / 768.0;
            let d = self.dialog.as_mut().unwrap();
            let (bx, by, bw, bh) = d.button_rect(vw, tw);
            let hov = show && !taken && m.0 >= bx && m.0 < bx + bw && m.1 >= by && m.1 < by + bh;
            if hov != d.hov.0 {
                d.hov = (hov, now);
                if hov {
                    sounds.push("click-short")
                }
            }
            if hov && press {
                took = true;
                sounds.push("!click-short-confirm");
                self.scroll.go(480.0 * 0.875, -0.99)
            }
            // Save replay checkbox (circle at (vw − 152, 18) in the dialog, label to its right): clicks on release, when the
            // release is within 10 units of the press and still on it; the press does not block a drag
            let cy = 480.0 - sy + 18.0;
            let lw = self.text_w(
                &self.dialog.as_ref().unwrap().save_label.clone(),
                15.0 * 0.7,
                h as f32,
            );
            let d = self.dialog.as_mut().unwrap();
            let on_check = !taken
                && mc.0 >= vw - 160.0
                && mc.0 < vw - 160.0 + 14.0 + lw
                && (mc.1 - cy).abs() < 8.0;
            if press && on_check {
                self.check_press = Some(m)
            }
            if !left {
                if let Some(p) = self.check_press.take() {
                    if on_check && (m.0 - p.0).hypot(m.1 - p.1) < 10.0 {
                        d.save = !d.save;
                        sounds.push(if d.save { "!check-on" } else { "!check-off" })
                    }
                }
            }
        }
        // the guest name box (signed out): a click on it (released still on it) focuses it; a press anywhere else ends the editing
        if self.dialog.as_ref().is_some_and(|d| !d.logged_in) {
            let [bx, by, bw, bh] = self.name_rect(vw, sy, h as f32);
            let on = !taken && mc.0 >= bx && mc.0 < bx + bw && mc.1 >= by && mc.1 < by + bh;
            let d = self.dialog.as_mut().unwrap();
            if press && !on {
                d.name_focus = None
            }
            if press && on {
                (d.name_press, took) = (Some(m), true)
            }
            if !left && d.name_press.take().is_some() && on && d.name_focus.is_none() {
                (d.name_focus, d.name_edit) = (Some(now), Default::default())
            }
        }
        let mut hit = None;
        for (i, y) in self.buttons() {
            let Some(sp) = self.button_sp(i) else {
                continue;
            };
            let (bw, bh) = (
                sp.img.w as f32 / sp.scale as f32 * 0.625,
                sp.img.h as f32 / sp.scale as f32 * 0.625,
            );
            let hov = !taken
                && !(i == 1 && self.replay_gone.is_some())
                && mc.0 >= vw - bw
                && mc.0 < vw
                && (mc.1 + sy - y).abs() < bh / 2.0;
            if hov != self.hover[i].0 {
                self.hover[i] = (hov, now, self.button_alpha(i, now))
            }
            if hov {
                hit = Some(i)
            }
        }
        took |= hit.is_some();
        if press && (took || self.check_press.is_some()) {
            crate::click::landed()
        }
        // a free press over the container may become a drag (on the thumb, if it's hovered when the drag starts)
        if press && left {
            self.pan.arm(m, !took && self.mouse_in)
        }
        if press {
            match hit {
                // (neither while a replay downloads)
                Some(0) => {
                    self.try_skip(now);
                    if !self.loading {
                        sounds.push("menuhit");
                        return (sounds, Action::Retry);
                    }
                }
                Some(_) if self.online_replay => {
                    if !self.loading && self.try_skip(now) {
                        return (sounds, Action::FetchReplay);
                    }
                }
                Some(_) => {
                    if self.try_skip(now) {
                        sounds.push("menuhit");
                        return (sounds, Action::Replay);
                    }
                }
                None => {
                    self.try_skip(now);
                }
            }
        }
        // the focused name box has the keys: Esc / Enter only end its editing
        if let Some(d) = self.dialog.as_mut().filter(|d| d.name_focus.is_some()) {
            if keys.iter().any(|&k| k == '\x1b' || k == '\n') {
                d.name_focus = None
            }
            return (sounds, Action::None);
        }
        for &k in keys {
            match k {
                '\x1b' => {
                    sounds.push("menuback");
                    return (sounds, Action::Back);
                }
                '\n' => {
                    self.try_skip(now);
                }
                _ => {}
            }
        }
        (sounds, Action::None)
    }

    fn bar_alpha(&self, now: f64) -> f32 {
        let (on, t, from) = self.bar;
        from + (if on { 1.0 } else { 0.0 } - from) * prog(now, t, 50.0)
    }

    /// width (virtual) of `s` at stable size `size`
    fn text_w(&mut self, s: &str, size: f32, h: f32) -> f32 {
        self.text_img(s, size, h)
            .map_or(0.0, |i| i.w as f32 * 480.0 / h)
    }

    /// pSpriteText `s` at virtual (x, y) with origin (ax, ay) of its box
    #[allow(clippy::too_many_arguments)]
    fn text_at(
        &mut self,
        out: &mut Vec<(f32, Cmd)>,
        depth: f32,
        s: &str,
        size: f32,
        (x, y): (f32, f32),
        (ax, ay): (f32, f32),
        rgb: [f32; 3],
        alpha: f32,
        h: f32,
    ) {
        if s.is_empty() || alpha <= 0.0 {
            return;
        }
        let Some(img) = self.text_img(s, size, h) else {
            return;
        };
        let (iw, ih, r) = (img.w as f32, img.h as f32, h / 480.0);
        out.push((
            depth,
            Cmd::Sprite {
                img,
                cx: (x * r - iw * ax).round() + iw / 2.0,
                cy: (y * r - ih * ay).round() + ih / 2.0,
                w: iw,
                h: ih,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: rgb.map(|v| v / 255.0),
                alpha,
                additive: false,
            },
        ));
    }

    /// Transform progress in [start, start + ms] (every transform is at its end once skipped).
    fn tf(&self, now: f64, start: f64, ms: f64) -> f32 {
        if self.skipped {
            1.0
        } else {
            prog(now, start, ms)
        }
    }

    fn text_img(&mut self, s: &str, size: f32, h: f32) -> Option<Arc<Image>> {
        // pSpriteText's default face: Aller Light from 20 pt, Aller below
        self.face_img(s, size, h, size * h / 768.0 >= 20.0)
    }

    /// `text_img` in Aller Light (`light`) or Aller (face 1, e.g. pButton labels).
    fn face_img(&mut self, s: &str, size: f32, h: f32, light: bool) -> Option<Arc<Image>> {
        let pt = size * h / 768.0;
        let key = (s.to_string(), (pt * 4.0) as u32, light);
        if let Some(i) = self.text.get(&key) {
            return Some(i.clone());
        }
        let font = self.fonts[light as usize]
            .as_ref()
            .or(self.fonts[0].as_ref())?;
        let img = Arc::new(crate::select::text_image(font, s, pt * 4.0 / 3.0)?);
        self.text.insert(key, img.clone());
        Some(img)
    }

    /// (width, height) in virtual units of FontScore text `s` at `mult` with `spacing` (not fixed width); `None` without its glyphs.
    fn score_text_size(&self, s: &str, mult: f32, spacing: f32) -> Option<(f32, f32)> {
        let gs: Vec<&Sp> = s
            .chars()
            .map(|c| self.glyphs.iter().find(|g| g.0 == c).map(|g| &g.1))
            .collect::<Option<_>>()?;
        let first = gs.first()?;
        let w: f32 = gs
            .iter()
            .map(|g| g.img.w as f32 / g.scale as f32)
            .sum::<f32>()
            - spacing * (gs.len() - 1) as f32;
        Some((w * mult, first.img.h as f32 / first.scale as f32 * mult))
    }

    /// FontScore text at virtual (x, y): `mult` = 0.625 · scale; `spacing` = the overlap (negative spreads); `fixed`: digits in cells of
    /// `score-5`'s width. Origin (ax, ay) of the text's box.
    #[allow(clippy::too_many_arguments)]
    fn score_text(
        &self,
        out: &mut Vec<(f32, Cmd)>,
        depth: f32,
        s: &str,
        (x, y): (f32, f32),
        (ax, ay): (f32, f32),
        mult: f32,
        spacing: f32,
        fixed: bool,
        alpha: f32,
        r: f32,
    ) {
        if alpha <= 0.0 {
            return;
        }
        let lw = |g: &Sp| g.img.w as f32 / g.scale as f32;
        let gs: Vec<&Sp> = s
            .chars()
            .filter_map(|c| self.glyphs.iter().find(|g| g.0 == c).map(|g| &g.1))
            .collect();
        let Some(first) = gs.first() else { return };
        let cell = self
            .glyphs
            .iter()
            .find(|g| g.0 == '5')
            .map_or(40.0, |g| lw(&g.1));
        let mut xs = vec![];
        let mut cur = 0.0;
        for (i, g) in gs.iter().enumerate() {
            if fixed {
                xs.push(cur + ((cell - lw(g)) / 2.0).max(0.0));
                cur += cell - spacing
            } else {
                if i > 0 {
                    cur -= spacing
                }
                xs.push(cur);
                cur += lw(g);
            }
        }
        let (tw, th) = (cur * mult, first.img.h as f32 / first.scale as f32 * mult);
        let (ox, oy) = (x - tw * ax, y - th * ay);
        for (g, gx) in gs.iter().zip(xs) {
            let (gw, gh) = (lw(g) * mult * r, g.img.h as f32 / g.scale as f32 * mult * r);
            out.push((
                depth,
                Cmd::Sprite {
                    img: g.img.clone(),
                    cx: (ox + gx * mult) * r + gw / 2.0,
                    cy: oy * r + gh / 2.0,
                    w: gw,
                    h: gh,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha,
                    additive: false,
                },
            ));
        }
    }

    pub fn draw(&mut self, now: f64, (w, h): (usize, usize)) -> Canvas {
        let mut cv = Canvas::new(w, h, 0);
        let r = h as f32 / 480.0;
        let vw = w as f32 / r;
        // background manager: darkness → 0.4 by Δ·min(1, frame ratio)·0.04 a frame, snapping within 0.001; not drawn from 0.99
        let (d, last) = &mut self.dark;
        let diff = 0.4 - *d;
        *d = if diff.abs() > 0.001 {
            *d + diff
                * if last.is_nan() {
                    0.0
                } else {
                    ((now - *last) / (1000.0 / 60.0)).clamp(0.0, 1.0) as f32 * 0.04
                }
        } else {
            0.4
        };
        *last = now;
        if self.shared_dark {
            crate::set_bg_darkness(*d)
        }
        if let Some(img) = self.bg.clone().filter(|_| *d < 0.99) {
            let s = (w as f32 / img.w as f32).max(h as f32 / img.h as f32);
            cv.cmds.push(Cmd::Sprite {
                cx: w as f32 / 2.0,
                cy: h as f32 / 2.0,
                w: img.w as f32 * s,
                h: img.h as f32 * s,
                img,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0 - *d; 3],
                alpha: 1.0,
                additive: false,
            });
        }
        // a sprite at virtual (x, y) (`right`: x from the right edge), origin (ax, ay)
        let sprite = |sp: &Sp,
                      (x, y): (f32, f32),
                      right: bool,
                      (ax, ay): (f32, f32),
                      scale: f32,
                      ang: f32,
                      rgb: [f32; 3],
                      alpha: f32,
                      additive: bool| {
            let k = 0.625 * scale / sp.scale as f32 * r;
            let (sw, sh) = (sp.img.w as f32 * k, sp.img.h as f32 * k);
            let x = if right { vw - x } else { x };
            Cmd::Sprite {
                img: sp.img.clone(),
                cx: x * r - sw * ax + sw / 2.0,
                cy: y * r - sh * ay + sh / 2.0,
                w: sw,
                h: sh,
                ang,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: rgb.map(|v| v / 255.0),
                alpha,
                additive,
            }
        };
        // its own sprite manager, drawn first
        if let Some(o) = &self.overlay {
            let ang = (((now - self.created) % 20000.0) / 20000.0) as f32 * std::f32::consts::TAU;
            cv.cmds.push(sprite(
                o,
                (180.0, 200.0),
                true,
                (0.5, 0.5),
                1.0,
                ang,
                [255.0; 3],
                1.0,
                true,
            ));
        }
        let sy = self.scroll.pos;
        // the dialog's manager (inside the scroll container at y 480, drawn before the main one), by depth
        if self.dialog.is_some() {
            let mut dl: Vec<(f32, Cmd)> = vec![];
            let fade = prog(now, self.created, 300.0);
            let y0 = 480.0 - sy;
            let d = self.dialog.as_ref().unwrap();
            let (left, mid, right, star, check) = (
                d.left.clone(),
                d.mid.clone(),
                d.right.clone(),
                d.star.clone(),
                d.check[!d.save as usize].clone(),
            );
            let (rank, guest, name, save_label, rating) = (
                d.rank.clone(),
                d.guest.clone(),
                d.name.clone(),
                d.save_label.clone(),
                d.rating.clone(),
            );
            let bg_a = 220.0 / 255.0 * fade;
            if let Some(l) = &left {
                dl.push((
                    0.5,
                    sprite(
                        l,
                        (0.0, y0),
                        false,
                        (0.0, 0.0),
                        1.0,
                        0.0,
                        [255.0; 3],
                        bg_a,
                        false,
                    ),
                ))
            }
            if let Some(m) = &mid {
                // VectorScale ((vw − 343.75)·1.6, 1): exactly the gap between the caps
                let k = 0.625 / m.scale as f32 * r;
                let (mw, mh) = (vw - 343.75, m.img.h as f32 * k / r);
                dl.push((
                    0.5,
                    Cmd::Sprite {
                        img: m.img.clone(),
                        cx: (168.75 + mw / 2.0) * r,
                        cy: (y0 + mh / 2.0) * r,
                        w: mw * r,
                        h: mh * r,
                        ang: 0.0,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint: [1.0; 3],
                        alpha: bg_a,
                        additive: false,
                    },
                ));
            }
            if let Some(rt) = &right {
                dl.push((
                    0.5,
                    sprite(
                        rt,
                        (0.0, y0),
                        true,
                        (1.0, 0.0),
                        1.0,
                        0.0,
                        [255.0; 3],
                        bg_a,
                        false,
                    ),
                ))
            }
            let num2 = vw - 410.0;
            let hh = h as f32;
            self.text_at(
                &mut dl,
                0.95,
                &rank,
                22.0,
                (num2, y0 + 20.0),
                (0.5, 0.5),
                [255.0, 203.0, 33.0],
                prog(now, self.created, 400.0),
                hh,
            );
            // the guest name box: only when signed out
            if !self.dialog.as_ref().unwrap().logged_in {
                self.text_at(
                    &mut dl,
                    0.95,
                    &guest,
                    12.0,
                    (num2 - 110.0, y0 + 40.0),
                    (0.0, 0.0),
                    [255.0; 3],
                    fade,
                    hh,
                );
                // the box: (50,50,50) at 80/255 with a 2 px (180,180,180) border, focused 200/255 with a white one (red past the limit),
                // bold white text, the caret blinking after the text before it (hidden at the limit)
                let [bx, by, bw, bh] = self.name_rect(vw, sy, hh);
                let d = self.dialog.as_ref().unwrap();
                let focus = d.name_focus;
                let (bg_a, border) = match focus {
                    Some(_) => (200.0, if d.name_red { [255, 0, 0] } else { [255; 3] }),
                    None => (80.0, if d.name_red { [255, 0, 0] } else { [180; 3] }),
                };
                let caret = focus
                    .filter(|_| name.chars().count() != NAME_LIMIT)
                    .map(|f| (d.name_edit.before_caret(&name).to_string(), f));
                let mut bc = Canvas::new(w, h, 0);
                crate::collections::boxed(
                    &mut bc,
                    [bx, by, bw, bh],
                    [50; 3],
                    bg_a / 255.0 * fade,
                    border,
                    2.0,
                    fade,
                    r,
                );
                if let Some(img) = self.bold_img(&name, 12.0, hh).filter(|_| !name.is_empty()) {
                    let (iw, ih) = (img.w as f32, img.h as f32);
                    bc.cmds.push(Cmd::Sprite {
                        img,
                        cx: (bx * r).round() + iw / 2.0,
                        cy: (by * r).round() + ih / 2.0,
                        w: iw,
                        h: ih,
                        ang: 0.0,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint: [1.0; 3],
                        alpha: fade,
                        additive: false,
                    });
                }
                if let Some((pre, f)) = caret {
                    let tw = self
                        .bold_img(&pre, 12.0, hh)
                        .filter(|_| !pre.is_empty())
                        .map_or(0.0, |i| i.w as f32 * 480.0 / hh);
                    let cx = bx + (tw - 3.0).max(0.0);
                    bc.rect(
                        cx * r,
                        (by + 2.0) * r,
                        (cx + 1.25) * r,
                        (by + 2.0 + 12.0 * 0.9375) * r,
                        [255.0; 3],
                        crate::collections::cursor_blink(f, now) * fade,
                        false,
                    );
                }
                if focus.is_some() {
                    crate::text_edit::text_box([bx, by, bx + bw, by + bh], r, &name, false)
                }
                dl.extend(bc.cmds.into_iter().map(|c| (0.95, c)));
            }
            if let Some(c) = &check {
                dl.push((
                    0.95,
                    sprite(
                        c,
                        (vw - 152.0, y0 + 18.0),
                        false,
                        (0.5, 0.5),
                        0.7,
                        0.0,
                        SKIN_PINK,
                        fade,
                        false,
                    ),
                ))
            }
            self.text_at(
                &mut dl,
                0.95,
                &save_label,
                15.0 * 0.7,
                (vw - 160.0 + 14.0, y0 + 18.0),
                (0.0, 0.5),
                [255.0; 3],
                fade,
                hh,
            );
            // (OrangeRed from the start: stable's constructor sets it); offline there's no map rating to check
            if !crate::bancho::offline() {
                self.text_at(
                    &mut dl,
                    0.98,
                    &rating,
                    16.0,
                    (vw / 2.0, y0 + 355.0),
                    (0.5, 0.5),
                    [255.0, 69.0, 0.0],
                    fade,
                    hh,
                )
            }
            if let Some(st) = star.as_ref().filter(|_| !crate::bancho::offline()) {
                for i in 0..10 {
                    dl.push((
                        0.98,
                        sprite(
                            st,
                            (vw / 2.0 - 144.0 + 32.0 * i as f32, y0 + 380.0),
                            false,
                            (0.5, 0.5),
                            1.0,
                            0.0,
                            [0.0; 3],
                            50.0 / 255.0 * fade,
                            false,
                        ),
                    ))
                }
            }
            if self.dialog.as_ref().unwrap().net.is_some() {
                if let Some(p) = self
                    .dialog
                    .as_mut()
                    .unwrap()
                    .net
                    .as_mut()
                    .and_then(|o| o.panel.as_mut())
                {
                    p.pos.0 = num2 - 100.0
                }
                self.online_draw(&mut dl, now, y0, vw, hh);
            }
            dl.sort_by(|a, b| a.0.total_cmp(&b.0));
            cv.cmds.extend(dl.into_iter().map(|c| c.1));
        }
        // the scroll container's manager, by depth (ties in creation order)
        let mut out: Vec<(f32, Cmd)> = vec![];
        // team VS's results have no panel, counts, score, grade or graph of the own score, but the teams' (`draw_team`)
        let team = self.vs.as_ref().is_some_and(|v| v.team.is_some());
        if let Some(v) = &self.vs {
            if let Some(t) = &v.team {
                self.draw_team(t, &mut out, now, vw, r)
            }
        }
        if let Some(p) = self.panel.as_ref().filter(|_| !team) {
            out.push((
                0.2,
                sprite(
                    p,
                    (0.0, 64.0),
                    false,
                    (0.0, 0.0),
                    1.0,
                    0.0,
                    [255.0; 3],
                    1.0,
                    false,
                ),
            ))
        }
        if let Some(g) = self.graph.as_ref().filter(|_| !team) {
            out.push((
                0.8,
                sprite(
                    g,
                    (160.0, 380.0),
                    false,
                    (0.0, 0.0),
                    1.0,
                    0.0,
                    [255.0; 3],
                    1.0,
                    false,
                ),
            ))
        }
        let left0 = out.len();
        for it in self.items.iter().filter(|_| !team) {
            if let Some(sp) = &it.sp {
                let p = ease_in(self.tf(now, it.at, 300.0));
                out.push((
                    it.depth,
                    sprite(
                        sp,
                        it.pos,
                        false,
                        it.origin,
                        it.scale.0 + (it.scale.1 - it.scale.0) * p,
                        it.rot,
                        it.tint,
                        p,
                        false,
                    ),
                ));
            }
            if let Some((s, pos, at)) = &it.text {
                let p = ease_out(self.tf(now, *at, 300.0));
                self.score_text(
                    &mut out,
                    0.8,
                    s,
                    (pos.0 - 40.0 * (1.0 - p), pos.1),
                    (0.0, 0.0),
                    0.625 * 1.12,
                    2.0,
                    false,
                    p,
                    r,
                );
            }
        }
        // score: digits revealed one per 500 ms, the rest random 0..8 every frame
        let shown = ((now - self.digits_t0) / 500.0).trunc() as i64;
        // ScoreV2 scores show 7 digits (the classic 8)
        // seven digits for ScoreV2 and mania
        let real = if self.s.mods & crate::modselect::SCORE_V2 != 0 || self.s.mania {
            format!("{:07}", self.s.score)
        } else {
            format!("{:08}", self.s.score)
        };
        let digits: String = real
            .chars()
            .enumerate()
            .map(|(i, c)| {
                if (i as i64) < shown {
                    c
                } else {
                    char::from(b'0' + osm_beatmap::random::shared().next_range(0, 9) as u8)
                }
            })
            .collect();
        if !team {
            self.score_text(
                &mut out,
                0.8,
                &digits,
                (220.0, 94.0),
                (0.5, 0.5),
                0.625 * 1.3,
                -2.0,
                true,
                1.0,
                r,
            )
        }
        let mut left: Vec<(f32, Cmd)> = out[left0..].to_vec();
        // the versus results' grade (`RankingVs.LoadRanking`): on the left at (180, 250), 1.4 → 1 and to 0.4 alpha over 1000 ms (ease in);
        // better than B also a copy at (180, 270) growing 1 → 2 and fading 0.4 → 0 over the next 400 (ease out); none for a fail
        if let Some(v) = self.vs.as_ref().filter(|v| v.r.tag) {
            // the tag results' mods (`LoadMods`): from (360, 440) leftwards 20 apart, 2 → 1 and fading in over 400 ms (ease out), 500 apart
            for (i, m) in v.mods.iter().enumerate() {
                let Some(m) = m else { continue };
                let p =
                    ease_out(((now - v.mods_at - 500.0 * i as f64) / 400.0).clamp(0.0, 1.0) as f32);
                out.push((
                    0.92 + 1e-5 * i as f32,
                    sprite(
                        m,
                        (360.0 - 20.0 * i as f32, 440.0),
                        false,
                        (0.5, 0.5),
                        2.0 - p,
                        0.0,
                        [255.0; 3],
                        p,
                        false,
                    ),
                ));
            }
        }
        if let Some(v) = self.vs.as_ref().filter(|v| !team && !v.r.tag) {
            if let (Some(g), true) = (&self.grade, v.pass && self.s.grade() != "F") {
                let g0 = out.len();
                let p = ease_in(self.tf(now, self.grade_at, 1000.0));
                out.push((
                    0.3,
                    sprite(
                        g,
                        (180.0, 250.0),
                        false,
                        (0.5, 0.5),
                        1.4 - 0.4 * p,
                        0.0,
                        [255.0; 3],
                        0.4 * p,
                        false,
                    ),
                ));
                if matches!(self.s.grade(), "XH" | "SH" | "X" | "S" | "A")
                    && (self.skipped || now >= self.grade_at + 1000.0)
                {
                    let q = ease_out(self.tf(now, self.grade_at + 1000.0, 400.0));
                    out.push((
                        0.9,
                        sprite(
                            g,
                            (180.0, 270.0),
                            false,
                            (0.5, 0.5),
                            1.0 + q,
                            0.0,
                            [255.0; 3],
                            0.4 * (1.0 - q),
                            false,
                        ),
                    ));
                }
                left.extend(out[g0..].iter().cloned());
            }
            // the shown score's mods with the match's (`ShowModSprites` at (W − 335, 380))
            for (i, m) in v.mods.iter().enumerate() {
                let Some(m) = m else { continue };
                let p =
                    ease_out(((now - v.mods_at - 200.0 * i as f64) / 400.0).clamp(0.0, 1.0) as f32);
                out.push((
                    0.92,
                    sprite(
                        m,
                        (crate::width_scaled(vw) - 335.0 + 20.0 * i as f32, 380.0),
                        false,
                        (0.5, 0.5),
                        2.0 - p,
                        0.0,
                        [255.0; 3],
                        p,
                        false,
                    ),
                ));
            }
            // the winner: `ranking-winner` at (395, 10) and their avatar (185 texels) at (457.5, 89), dropping 200 over 2 s, fading in over 1.5
            if let Some((banner, avatar)) = &v.winner {
                let (dy, a) = (
                    200.0 * ease_out(prog(now, self.created, 2000.0)),
                    prog(now, self.created, 1500.0),
                );
                if let Some(b) = banner {
                    out.push((
                        0.4,
                        sprite(
                            b,
                            (395.0, 10.0 + dy),
                            false,
                            (0.0, 0.0),
                            1.0,
                            0.0,
                            [255.0; 3],
                            a,
                            false,
                        ),
                    ))
                }
                if let Some(img) = avatar {
                    let k = 185.0 * 0.625 / img.w.max(img.h).max(1) as f32 * r;
                    out.push((
                        0.41,
                        Cmd::Sprite {
                            img: img.clone(),
                            cx: 457.5 * r,
                            cy: (89.0 + dy) * r,
                            w: img.w as f32 * k,
                            h: img.h as f32 * k,
                            ang: 0.0,
                            uv: [0.0, 0.0, 1.0, 1.0],
                            tint: [1.0; 3],
                            alpha: a,
                            additive: false,
                        },
                    ));
                }
            }
        } else if let Some(g) = self.grade.as_ref().filter(|_| !team) {
            let p = ease_in(self.tf(now, self.grade_at, 1000.0));
            out.push((
                0.9,
                sprite(
                    g,
                    (120.0, 200.0),
                    true,
                    (0.5, 0.5),
                    2.0 - p,
                    0.0,
                    [255.0; 3],
                    p,
                    false,
                ),
            ));
            if matches!(self.s.grade(), "XH" | "SH" | "X" | "S" | "A" | "B") {
                let q = ease_out(self.tf(now, self.grade_at + 1000.0, 2400.0));
                // TransparentWhite until its transforms start
                let a = if self.skipped || now >= self.grade_at + 1000.0 {
                    1.0 - q
                } else {
                    0.0
                };
                out.push((
                    0.91,
                    sprite(
                        g,
                        (120.0, 200.0),
                        true,
                        (0.5, 0.5),
                        1.0 + 0.05 * q,
                        0.0,
                        [255.0; 3],
                        a,
                        true,
                    ),
                ));
            }
        }
        if let Some(v) = self.vs.as_mut() {
            // the previous score's left panel fades out over 100 ms under the new one
            let fade = 1.0 - ((now - v.old_left.1) / 100.0).clamp(0.0, 1.0) as f32;
            if fade > 0.0 {
                out.extend(v.old_left.0.iter().cloned().map(|(d, mut c)| {
                    if let Cmd::Sprite { alpha, .. } | Cmd::Tris { alpha, .. } = &mut c {
                        *alpha *= fade
                    }
                    (d - 1e-6, c)
                }));
            }
            v.left = left;
        }
        // local pp (not in stable) under the grade, fading in with it
        if let (Some(pp), None) = (self.s.pp, &self.vs) {
            self.draw_pp(
                &mut out,
                pp,
                self.tf(now, self.grade_at, 400.0),
                vw,
                h as f32,
            )
        }
        for (i, m) in self.mods.iter().enumerate().filter(|_| self.vs.is_none()) {
            let Some(m) = m else { continue };
            let p = ease_out(self.tf(now, self.created + 500.0 * i as f64, 400.0));
            out.push((
                0.92 + 1e-5 * i as f32,
                sprite(
                    m,
                    (40.0 + 20.0 * i as f32, 260.0),
                    true,
                    (0.5, 0.5),
                    2.0 - p,
                    0.0,
                    [255.0; 3],
                    p,
                    false,
                ),
            ));
        }
        for (i, y) in self.buttons() {
            if let Some(b) = self.button_sp(i) {
                out.push((
                    0.94,
                    sprite(
                        b,
                        (0.0, y),
                        true,
                        (1.0, 0.5),
                        1.0,
                        0.0,
                        [255.0; 3],
                        self.button_alpha(i, now),
                        false,
                    ),
                ))
            }
        }
        // HP graph (depth 0.85), drawn along its length over 4 s from T0; before T0 the negative length draws a short stub backwards, like stable
        let total: f32 = self.segs.iter().map(|s| seg_len(s.0, s.1)).sum();
        let mut left = total * ((now - self.t0) / 4000.0).min(1.0) as f32;
        let mut drawn = vec![];
        for &(a, b, green) in self.segs.iter().filter(|_| !team) {
            let l = seg_len(a, b);
            let end = if l < left {
                b
            } else {
                let k = left / l.max(1e-6);
                (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k)
            };
            drawn.push((a, end, if green { GREEN } else { RED }));
            if l >= left {
                break;
            }
            left -= l;
        }
        out.extend(graph_lines(&drawn, r).into_iter().map(|c| (0.85, c)));
        // everything so far scrolls; the header below (and the scrollbar) is flagged, which skips the container's offset
        for c in &mut out {
            shift(&mut c.1, -sy * r)
        }
        let bw = crate::width_scaled(vw) * r;
        out.push((
            0.99,
            Cmd::Tris {
                pts: vec![
                    (0.0, 0.0),
                    (bw, 0.0),
                    (bw, 60.0 * r),
                    (0.0, 0.0),
                    (bw, 60.0 * r),
                    (0.0, 60.0 * r),
                ],
                rgb: [0.0; 3],
                alpha: 0.8,
                additive: false,
            },
        ));
        let third = match &self.vs {
            Some(v) => format!("Match played at {}", v.r.played_at),
            None => format!("Played by {} on {}.", self.s.player, self.s.date),
        };
        let tag = self.vs.as_ref().is_some_and(|v| v.r.tag);
        let (first, second) = if tag {
            (
                "Multiplayer Results".to_string(),
                format!("Beatmap: {}", self.s.title),
            )
        } else {
            (
                self.s.title.clone(),
                format!("Beatmap by {}", self.s.creator),
            )
        };
        for (s, size, pos) in [
            (first, 22.0, (0.0, 0.0)),
            (second, 16.0, (1.0, 20.0)),
            (third, 16.0, (1.0, 34.0)),
        ] {
            if let Some(img) = self.text_img(&s, size, h as f32) {
                let (iw, ih) = (img.w as f32, img.h as f32);
                out.push((
                    0.991,
                    Cmd::Sprite {
                        img,
                        cx: (pos.0 * r).round() + iw / 2.0,
                        cy: (pos.1 * r).round() + ih / 2.0,
                        w: iw,
                        h: ih,
                        ang: 0.0,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint: [1.0; 3],
                        alpha: 1.0,
                        additive: false,
                    },
                ));
            }
        }
        if let Some(t) = &self.title_sp {
            out.push((
                0.991,
                sprite(
                    t,
                    (20.0, 0.0),
                    true,
                    (1.0, 0.0),
                    1.0,
                    0.0,
                    [255.0; 3],
                    1.0,
                    false,
                ),
            ))
        }
        // "Click a player tab..." 14 pt bold, TopRight at (W, 60)
        if let Some(img) = self.vs.as_ref().and_then(|v| v.hint.clone()) {
            let (iw, ih) = (img.w as f32, img.h as f32);
            out.push((
                1.0,
                Cmd::Sprite {
                    img,
                    cx: (crate::width_scaled(vw) * r).round() - iw / 2.0,
                    cy: (60.0 * r).round() + ih / 2.0,
                    w: iw,
                    h: ih,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: 1.0,
                    additive: false,
                },
            ));
        }
        let ba = self.bar_alpha(now);
        self.bar_drawn = None;
        if ba > 0.0 && self.scroll.max > 0.0 {
            let by = 62.0 + sy / self.scroll.max * (VIEW - THUMB - 4.0);
            if ba > 0.001 {
                self.bar_drawn = Some([vw - 8.0, by, 6.0, THUMB])
            }
            let rgb = if self.bar_hov {
                YELLOW_GREEN
            } else {
                [255.0; 3]
            };
            out.push((
                1.1,
                crate::extras::nxui::thumb(
                    [(vw - 8.0) * r, by * r, (vw - 2.0) * r, (by + THUMB) * r],
                    r,
                    rgb,
                    ba,
                ),
            ));
        }
        // the manager's blackness: every colour towards black, 0.018 a 60 Hz frame towards its target
        let (b, target, last) = &mut self.black;
        let step = if last.is_nan() {
            0.0
        } else {
            0.018 * ((now - *last) / (1000.0 / 60.0)) as f32
        };
        *last = now;
        if *target >= 0.0 {
            *b = if *target > *b {
                (*b + step).min(*target)
            } else {
                (*b - step).max(*target)
            }
        }
        let k = 1.0 - *b;
        if k < 1.0 {
            for c in &mut out[..] {
                darken(&mut c.1, k)
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        cv.cmds.extend(out.into_iter().map(|c| c.1));
        // the last manager: back button, Online Ranking button, then the white flash (removed by a skip)
        if !self.no_back {
            self.back.draw(&mut cv, now, 1.0)
        }
        if self.dialog.is_some() {
            self.draw_online_button(&mut cv, now, vw, r)
        }
        if !self.skipped && now >= self.grade_at + 1000.0 && !team {
            cv.rect(
                0.0,
                0.0,
                w as f32,
                h as f32,
                [255.0; 3],
                0.5 * (1.0 - prog(now, self.grade_at + 1000.0, 1400.0)),
                true,
            );
        }
        self.medals_draw(&mut cv, now, vw);
        cv
    }
}

/// Moves a draw command `dy` px down.
/// A command's colour × `k` (a sprite manager's blackness, its shade black).
pub(crate) fn darken(c: &mut Cmd, k: f32) {
    match c {
        Cmd::Sprite { tint, .. }
        | Cmd::Video { tint, .. }
        | Cmd::Body { tint, .. }
        | Cmd::Reveal { tint, .. } => {
            for v in tint {
                *v *= k
            }
        }
        Cmd::Tris { rgb, .. } => {
            for v in rgb {
                *v *= k
            }
        }
        Cmd::Bloom { .. }
        | Cmd::Clip(_)
        | Cmd::Boost(_)
        | Cmd::Blur(..)
        | Cmd::Keep { .. }
        | Cmd::Warp { .. }
        | Cmd::Dodge { .. }
        | Cmd::Hold { .. }
        | Cmd::Merge { .. } => {}
    }
}

fn shift(c: &mut Cmd, dy: f32) {
    match c {
        Cmd::Sprite { cy, .. } | Cmd::Video { cy, .. } | Cmd::Reveal { cy, .. } => *cy += dy,
        Cmd::Tris { pts, .. } => {
            for p in pts {
                p.1 += dy
            }
        }
        Cmd::Body { path, .. } => {
            for p in path {
                p.1 += dy
            }
        }
        Cmd::Bloom { .. }
        | Cmd::Clip(_)
        | Cmd::Boost(_)
        | Cmd::Blur(..)
        | Cmd::Keep { .. }
        | Cmd::Warp { .. }
        | Cmd::Dodge { .. }
        | Cmd::Hold { .. }
        | Cmd::Merge { .. } => {}
    }
}

fn d_online(d: &Option<RankDialog>) -> String {
    d.as_ref().map_or_else(String::new, |d| d.online.clone())
}

impl Ranking {
    /// button: caps scaled to its height, middle stretched; tint colour − 20, hover → colour over 50 ms; text 14·h/18 in Aller (face 1), shadowed.
    fn draw_online_button(&mut self, cv: &mut Canvas, now: f64, vw: f32, r: f32) {
        let h = cv.h as f32;
        let text = d_online(&self.dialog);
        let size = 14.0 * 30.0 / 18.0;
        let img = self.face_img(&text, size, h, false);
        let tw = img.as_ref().map_or(0.0, |i| i.w as f32 * 480.0 / h)
            + 1.7 * size * 4.0 / 3.0 * 480.0 / 768.0;
        let img = img.map(|i| Arc::new(crate::dialog::shadowed(&i, size * h / 768.0)));
        let Some(d) = self.dialog.as_ref() else {
            return;
        };
        let a = d.button_alpha(now);
        if a <= 0.0 {
            return;
        }
        let (x, y, bw, bh) = d.button_rect(vw, tw);
        let k = prog(now, d.hov.1, 50.0);
        let k = if d.hov.1 == f64::MIN {
            0.0
        } else if d.hov.0 {
            k
        } else {
            1.0 - k
        };
        let tint: [f32; 3] = std::array::from_fn(|j| {
            ((BLUE_VIOLET[j] - 20.0).max(0.0) + 20.0f32.min(BLUE_VIOLET[j]) * k) / 255.0
        });
        let quad = |cv: &mut Canvas,
                    img: &Arc<Image>,
                    qx: f32,
                    qy: f32,
                    qw: f32,
                    qh: f32,
                    tint: [f32; 3]| {
            cv.cmds.push(Cmd::Sprite {
                img: img.clone(),
                cx: (qx + qw / 2.0) * r,
                cy: (qy + qh / 2.0) * r,
                w: qw * r,
                h: qh * r,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint,
                alpha: a,
                additive: false,
            });
        };
        if let Some((l, m, rt)) = &d.caps {
            let cw = |s: &Sp| s.img.w as f32 / s.img.h as f32 * bh;
            quad(cv, &l.img, x, y, cw(l), bh, tint);
            quad(cv, &m.img, x + cw(l), y, bw - cw(l) - cw(rt), bh, tint);
            quad(cv, &rt.img, x + bw - cw(rt), y, cw(rt), bh, tint);
        }
        if let Some(t) = img {
            let (iw, ih) = (t.w as f32, t.h as f32);
            let (cx, cy) = ((x + bw / 2.0) * r, (y + bh / 2.0) * r);
            // shortcut: 1 unit higher than the Centre origin gives, fitted to the 1440p screenshot (like the back button's text; cause unknown)
            let ty = cy - r;
            cv.cmds.push(Cmd::Sprite {
                img: t,
                cx: (cx - iw / 2.0).round() + iw / 2.0,
                cy: (ty - ih / 2.0).round() + ih / 2.0,
                w: iw,
                h: ih,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: a,
                additive: false,
            });
            // "▼ Online Ranking ▼": Aller has no ▼ (stable's GDI text falls back to another font), so the arrows are triangles a space away.
            // Measured on a stable (osu-wine) screenshot at 1440p: 0.92 em square, 0.17 em from the text bitmap, bottom 0.33 em below the button's centre.
            let em = size * h / 768.0 * 4.0 / 3.0;
            let (sw, gap, bot) = (0.92 * em, 0.17 * em, cy + 0.33 * em);
            for x0 in [cx - iw / 2.0 - gap - sw, cx + iw / 2.0 + gap] {
                cv.cmds.push(Cmd::Tris {
                    pts: vec![(x0, bot - sw), (x0 + sw, bot - sw), (x0 + sw / 2.0, bot)],
                    rgb: [255.0; 3],
                    alpha: a,
                    additive: false,
                });
            }
        }
    }
}

fn seg_len(a: (f32, f32), b: (f32, f32)) -> f32 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

/// The graph's lines (virtual points, each its colour) as stable's line renderer draws them ("StandardNoGradient", round ends only):
/// quads 2 screen px either side (the radius isn't scaled with the window), a half circle (15 steps) at the first line's start and the
/// last one's end, and between two lines a 2-step fan on the outer side of the turn, in the first line's colour.
fn graph_lines(lines: &[((f32, f32), (f32, f32), [f32; 3])], r: f32) -> Vec<Cmd> {
    const RADIUS: f32 = 2.0;
    let fan = |c: (f32, f32), start: f32, arc: f32, res: usize, rgb: [f32; 3]| {
        let at = |k: usize| {
            let a = start + arc * k as f32 / res as f32;
            (c.0 + a.cos() * RADIUS, c.1 + a.sin() * RADIUS)
        };
        Cmd::Tris {
            pts: (1..=res).flat_map(|k| [c, at(k - 1), at(k)]).collect(),
            rgb,
            alpha: 1.0,
            additive: false,
        }
    };
    let px: Vec<_> = lines
        .iter()
        .map(|&(a, b, rgb)| ((a.0 * r, a.1 * r), (b.0 * r, b.1 * r), rgb))
        .collect();
    let theta = |(a, b, _): &((f32, f32), (f32, f32), [f32; 3])| (b.1 - a.1).atan2(b.0 - a.0);
    let mut out = vec![];
    for (i, l) in px.iter().enumerate() {
        let (a, b, rgb) = *l;
        let len = seg_len(a, b).max(1e-6);
        let (nx, ny) = (RADIUS * (b.1 - a.1) / len, -RADIUS * (b.0 - a.0) / len);
        out.push(Cmd::Tris {
            pts: vec![
                (a.0 + nx, a.1 + ny),
                (b.0 + nx, b.1 + ny),
                (b.0 - nx, b.1 - ny),
                (a.0 + nx, a.1 + ny),
                (b.0 - nx, b.1 - ny),
                (a.0 - nx, a.1 - ny),
            ],
            rgb,
            alpha: 1.0,
            additive: false,
        });
        let t = theta(l);
        if i == 0 {
            out.push(fan(
                a,
                t + 2.5 * std::f32::consts::PI,
                std::f32::consts::PI,
                15,
                rgb,
            ))
        }
        if i + 1 == px.len() {
            out.push(fan(
                b,
                t + 1.5 * std::f32::consts::PI,
                std::f32::consts::PI,
                15,
                rgb,
            ));
            continue;
        }
        let t2 = theta(&px[i + 1]);
        if t < t2 - 0.01 {
            out.push(fan(b, t + 1.5 * std::f32::consts::PI, t2 - t, 2, rgb))
        } else if t2 < t - 0.01 {
            out.push(fan(b, t2 + 2.5 * std::f32::consts::PI, t - t2, 2, rgb))
        }
    }
    out
}

/// ctor: the samples thinned to ≤ 100 (every other one removed from the end, repeatedly), mapped into `rect` (x, y, w, h);
/// a segment is green when its end sample is above half HP.
fn graph_segments(
    hp: &[(f32, f32)],
    (rx, ry, rw, rh): (f32, f32, f32, f32),
) -> Vec<((f32, f32), (f32, f32), bool)> {
    let (Some(first), Some(last)) = (hp.first(), hp.last()) else {
        return vec![];
    };
    if last.0 <= first.0 {
        return vec![];
    }
    let k = rw / (last.0 - first.0);
    let mut pts = hp.to_vec();
    while pts.len() > 100 {
        let mut i = pts.len() as i64 - 1;
        while i >= 0 && (i as usize) < pts.len() {
            pts.remove(i as usize);
            i -= 2
        }
    }
    let map = |p: (f32, f32)| ((p.0 - first.0) * k + rx, (1.0 - p.1) * rh + ry);
    pts.windows(2)
        .map(|w| (map(w[0]), map(w[1]), w[1].1 > 0.5))
        .collect()
}

/// The user's date / time formats (.NET's current culture): short date, long time, short time, AM and PM designators.
#[derive(Clone, Debug, PartialEq)]
pub struct DateFormats {
    pub short_date: String,
    pub long_time: String,
    pub short_time: String,
    pub am: String,
    pub pm: String,
}

/// Windows' own patterns for the user's locale (what .NET reads, user overrides included); elsewhere the culture named by `LC_ALL` /
/// `LC_TIME` / `LANG`, looked up in `CULTURES`.
pub fn date_formats() -> &'static DateFormats {
    static F: std::sync::OnceLock<DateFormats> = std::sync::OnceLock::new();
    F.get_or_init(|| {
        #[cfg(windows)]
        if let Some(f) = windows_formats() {
            return f;
        }
        let v = ["LC_ALL", "LC_TIME", "LANG"]
            .iter()
            .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
            .unwrap_or_default();
        culture_formats(&v.split(['.', '@']).next().unwrap_or("").replace('_', "-"))
    })
}

/// Windows 10's patterns (short date, long time, short time, AM, PM) for common cultures; others take en-US.
/// shortcut: off Windows, a table of common cultures without the user's own overrides; add a culture if a player's date looks wrong.
const CULTURES: &[(&str, [&str; 5])] = &[
    ("en-US", ["M/d/yyyy", "h:mm:ss tt", "h:mm tt", "AM", "PM"]),
    ("en-GB", ["dd/MM/yyyy", "HH:mm:ss", "HH:mm", "AM", "PM"]),
    ("en-AU", ["d/MM/yyyy", "h:mm:ss tt", "h:mm tt", "AM", "PM"]),
    (
        "en-CA",
        ["yyyy-MM-dd", "h:mm:ss tt", "h:mm tt", "a.m.", "p.m."],
    ),
    ("de", ["dd.MM.yyyy", "HH:mm:ss", "HH:mm", "", ""]),
    ("fr", ["dd/MM/yyyy", "HH:mm:ss", "HH:mm", "", ""]),
    ("es", ["dd/MM/yyyy", "H:mm:ss", "H:mm", "a. m.", "p. m."]),
    ("it", ["dd/MM/yyyy", "HH:mm:ss", "HH:mm", "", ""]),
    ("pt", ["dd/MM/yyyy", "HH:mm:ss", "HH:mm", "", ""]),
    ("nl", ["d-M-yyyy", "HH:mm:ss", "HH:mm", "", ""]),
    ("ru", ["dd.MM.yyyy", "H:mm:ss", "H:mm", "", ""]),
    ("uk", ["dd.MM.yyyy", "H:mm:ss", "H:mm", "", ""]),
    ("pl", ["dd.MM.yyyy", "HH:mm:ss", "HH:mm", "", ""]),
    ("cs", ["dd.MM.yyyy", "H:mm:ss", "H:mm", "dop.", "odp."]),
    ("tr", ["d.MM.yyyy", "HH:mm:ss", "HH:mm", "ÖÖ", "ÖS"]),
    ("sv", ["yyyy-MM-dd", "HH:mm:ss", "HH:mm", "", ""]),
    ("fi", ["d.M.yyyy", "H.mm.ss", "H.mm", "ap.", "ip."]),
    ("da", ["dd-MM-yyyy", "HH:mm:ss", "HH:mm", "", ""]),
    ("nb", ["dd.MM.yyyy", "HH:mm:ss", "HH:mm", "a.m.", "p.m."]),
    ("ro", ["dd.MM.yyyy", "HH:mm:ss", "HH:mm", "a.m.", "p.m."]),
    ("hu", ["yyyy. MM. dd.", "H:mm:ss", "H:mm", "de.", "du."]),
    ("el", ["d/M/yyyy", "h:mm:ss tt", "h:mm tt", "π.μ.", "μ.μ."]),
    ("ja", ["yyyy/MM/dd", "H:mm:ss", "H:mm", "午前", "午後"]),
    (
        "ko",
        ["yyyy-MM-dd", "tt h:mm:ss", "tt h:mm", "오전", "오후"],
    ),
    (
        "zh-TW",
        ["yyyy/M/d", "tt hh:mm:ss", "tt hh:mm", "上午", "下午"],
    ),
    ("zh", ["yyyy/M/d", "H:mm:ss", "H:mm", "上午", "下午"]),
    ("id", ["dd/MM/yyyy", "HH.mm.ss", "HH.mm", "", ""]),
    ("vi", ["dd/MM/yyyy", "h:mm:ss tt", "h:mm tt", "SA", "CH"]),
];

/// `name` ("pt-PT"): its own entry, else its language's, else en-US.
fn culture_formats(name: &str) -> DateFormats {
    let lang = name.split('-').next().unwrap_or("");
    let f = CULTURES
        .iter()
        .find(|c| c.0.eq_ignore_ascii_case(name))
        .or_else(|| CULTURES.iter().find(|c| c.0 == lang))
        .map_or(CULTURES[0].1, |c| c.1);
    DateFormats {
        short_date: f[0].into(),
        long_time: f[1].into(),
        short_time: f[2].into(),
        am: f[3].into(),
        pm: f[4].into(),
    }
}

#[cfg(windows)]
fn windows_formats() -> Option<DateFormats> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLocaleInfoEx(name: *const u16, kind: u32, data: *mut u16, len: i32) -> i32;
    }
    let get = |kind: u32| {
        let mut buf = [0u16; 128];
        let n =
            unsafe { GetLocaleInfoEx(std::ptr::null(), kind, buf.as_mut_ptr(), buf.len() as i32) };
        (n > 0).then(|| String::from_utf16_lossy(&buf[..n as usize - 1]))
    };
    // LOCALE_SSHORTDATE, LOCALE_STIMEFORMAT, LOCALE_SSHORTTIME, LOCALE_S1159, LOCALE_S2359
    Some(DateFormats {
        short_date: get(0x1F)?,
        long_time: get(0x1003)?,
        short_time: get(0x79).or_else(|| get(0x1003))?,
        am: get(0x28)?,
        pm: get(0x29)?,
    })
}

/// The versus results' "Match played at" time: "yy/MM/dd hh:mm:ss", local (12-hour, no AM / PM, as stable's).
pub fn match_date(t: i64) -> String {
    format_pattern("yy/MM/dd hh:mm:ss", local_fields(t), date_formats())
}

/// A .NET custom date / time pattern: d dd M MM yyyy (yy) h hh H HH m mm s ss tt (t), '…' quoted literals, anything else as is.
fn format_pattern(
    p: &str,
    (y, mo, d, hh, mi, ss): (i64, i64, i64, i64, i64, i64),
    f: &DateFormats,
) -> String {
    let c: Vec<char> = p.chars().collect();
    let (mut out, mut i) = (String::new(), 0);
    while i < c.len() {
        let ch = c[i];
        let mut n = 1;
        while i + n < c.len() && c[i + n] == ch {
            n += 1
        }
        let h12 = if hh % 12 == 0 { 12 } else { hh % 12 };
        let num = |v: i64, w: usize| format!("{v:0w$}");
        match ch {
            'd' => out += &num(d, n.min(2)),
            'M' => out += &num(mo, n.min(2)),
            'y' => out += &if n <= 2 { num(y % 100, n) } else { num(y, n) },
            'h' => out += &num(h12, n.min(2)),
            'H' => out += &num(hh, n.min(2)),
            'm' => out += &num(mi, n.min(2)),
            's' => out += &num(ss, n.min(2)),
            't' => {
                let d = if hh < 12 { &f.am } else { &f.pm };
                out += if n == 1 {
                    d.get(..d.chars().next().map_or(0, char::len_utf8))
                        .unwrap_or("")
                } else {
                    d
                }
            }
            '\'' | '"' => {
                let end = c[i + 1..]
                    .iter()
                    .position(|&x| x == ch)
                    .map_or(c.len(), |k| i + 1 + k);
                out.extend(&c[i + 1..end]);
                i = end + 1;
                continue;
            }
            '\\' => {
                if let Some(&x) = c.get(i + 1) {
                    out.push(x)
                }
                i += 2;
                continue;
            }
            _ => out.extend(std::iter::repeat_n(ch, n)),
        }
        i += n;
    }
    out
}

/// Local time fields (year, month, day, hour, minute, second) of unix seconds `t`.
fn local_fields(t: i64) -> (i64, i64, i64, i64, i64, i64) {
    #[cfg(any(unix, windows))]
    let (y, mo, d, hh, mi, ss) = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        let tt = t as libc::time_t;
        #[cfg(any(unix, target_os = "wasi"))]
        libc::localtime_r(&tt, &mut tm);
        #[cfg(windows)]
        libc::localtime_s(&mut tm, &tt);
        (
            tm.tm_year as i64 + 1900,
            tm.tm_mon as i64 + 1,
            tm.tm_mday as i64,
            tm.tm_hour as i64,
            tm.tm_min as i64,
            tm.tm_sec as i64,
        )
    };
    #[cfg(not(any(unix, windows)))]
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
        (
            yoe + era * 400 + (mo <= 2) as i64,
            mo,
            d,
            secs / 3600,
            secs / 60 % 60,
            secs % 60,
        )
    };
    (y, mo, d, hh, mi, ss)
}

/// .NET's general format of `DateTime.ToLocalTime()` (short date + long time, "M/d/yyyy h:mm:ss tt" in en-US) for unix seconds `t`.
pub fn date_string(t: i64) -> String {
    let f = date_formats();
    let v = local_fields(t);
    format!(
        "{} {}",
        format_pattern(&f.short_date, v, f),
        format_pattern(&f.long_time, v, f)
    )
}

/// .NET's short time ("h:mm tt" in en-US) of unix seconds `t`, local.
pub fn short_time_string(t: i64) -> String {
    let f = date_formats();
    format_pattern(&f.short_time, local_fields(t), f)
}

#[cfg(test)]
mod tests {
    #[test]
    fn max_combo_is_a_perfect_plays() {
        // a circle, a slider with ticks and a repeat, a spinner
        let bm = osm_beatmap::parse("osu file format v14\n[Difficulty]\nOverallDifficulty:5\nSliderMultiplier:1.4\nSliderTickRate:2\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n100,100,1000,1,0\n100,200,2000,2,0,L|380:200,2,280\n256,192,6000,12,0,8000\n");
        let perfect =
            osm_beatmap::judge::judge(&bm, 0, &osm_beatmap::judge::auto_inputs(&bm, 0, 0))
                .events
                .iter()
                .map(|e| e.combo)
                .max()
                .unwrap();
        assert_eq!((super::map_max_combo(&bm), perfect), (11, 11));
    }

    #[test]
    fn catch_graph_is_hp_over_a_perfect_plays() {
        use osm_beatmap::{
            catch,
            judge::{CatchOpts, Opts, Session},
        };
        let objs: String = (0..40)
            .map(|i| {
                format!(
                    "{},192,{},1,0\n",
                    if i % 2 == 0 { 100 } else { 400 },
                    1000 + 300 * i
                )
            })
            .collect();
        let bm = osm_beatmap::parse(&format!("osu file format v14\n[General]\nMode: 2\n[Difficulty]\nHPDrainRate:6\nApproachRate:8\n[TimingPoints]\n0,600,4,1,0,100,1,0\n[HitObjects]\n{objs}"));
        let play = |drop: bool| {
            let mut s = Session::new(
                &bm,
                0x800,
                Opts {
                    catch: Some(CatchOpts { combo_colours: 4 }),
                    ..Opts::default()
                },
            );
            (s.replay, s.generated) = (true, true);
            let w = catch::catcher_width(&bm, 0, 480);
            // without the frames from 4 s on the catcher stays put: the fruit on the other side are missed
            for i in catch::judge::auto_inputs(s.catch_objects(), 0, w, 0)
                .into_iter()
                .filter(|i| !drop || i.t < 3800)
            {
                s.push(i)
            }
            s.advance_to(s.t_end);
            super::Score::from_judged(&s.snapshot(&bm, false), 40, 0x800).hp
        };
        let perfect = play(false);
        // a clean play sits at the top all along (the drain doesn't show), one point per fruit
        assert!(
            perfect.len() == 40 && perfect.iter().all(|p| p.1 == 1.0),
            "{perfect:?}"
        );
        let missed = play(true);
        assert!(missed.iter().any(|p| p.1 < 1.0), "{missed:?}");
    }

    use super::*;

    fn score(n300: i32, n100: i32, n50: i32, miss: i32, mods: i32) -> Score {
        Score {
            n300,
            n100,
            n50,
            miss,
            mods,
            ..Default::default()
        }
    }

    #[test]
    fn reskin_swaps_the_sprites_and_keeps_the_timing() {
        let res = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        if b.is_empty() {
            return eprintln!("skip: no assets");
        }
        let dir = std::env::temp_dir().join(format!("osm-skin-ranking-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("ranking-panel.png"),
            crate::screenshot::encode(&[255, 0, 0, 0, 255, 0], 2, 1, false).unwrap(),
        )
        .unwrap();
        let loc = HashMap::new();
        let mut r = Ranking::new(
            score(100, 0, 0, 0, 0),
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: &b,
                hires: true,
            },
            &b,
            1000.0,
            false,
            true,
            None,
            0.5,
            DialogText {
                local_rank: 1,
                name: "me",
                loc: &loc,
                online: None,
            },
        );
        let times: Vec<f64> = r.items.iter().map(|i| i.at).collect();
        r.reskin(
            &SkinLookup {
                beatmap_dir: None,
                skin_dir: Some(dir.clone()),
                builtin: &b,
                hires: true,
            },
            &b,
        );
        assert_eq!(
            r.panel.as_ref().map(|p| p.img.w),
            Some(2),
            "the skin's panel"
        );
        assert_eq!(r.items.iter().map(|i| i.at).collect::<Vec<_>>(), times);
        assert!(
            r.dialog.as_ref().is_some_and(|d| d.name == "me"),
            "the dialog's state stays"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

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
        assert_eq!(
            mod_slots(8 | 16),
            ["hidden", "hardrock", "scoreincreasemods", "freemodallowed"]
        );
        assert_eq!(mod_slots(64 | 512), ["nightcore", "scoreincreasemods"]);
        // PF carries the SD bit, so FreeModAllowed overlaps it
        assert_eq!(mod_slots(32 | 16384), ["perfect", "freemodallowed"]);
        assert!(mod_slots(0).is_empty());
    }

    #[test]
    fn graph_thins_and_colours() {
        let hp: Vec<(f32, f32)> = (0..250)
            .map(|i| (i as f32, if i < 125 { 1.0 } else { 0.2 }))
            .collect();
        let s = graph_segments(&hp, (0.0, 0.0, 100.0, 50.0));
        assert!(s.len() < 100 && s.len() > 50, "{}", s.len());
        // x is mapped from the unthinned range, so a removed first sample leaves the line starting a little right of the rect
        assert!(s.first().unwrap().0 .0 < 2.0);
        assert!(s.first().unwrap().2 && !s.last().unwrap().2);
        assert!((s.last().unwrap().1 .1 - 40.0).abs() < 1e-3);
    }

    #[test]
    fn dates_follow_the_culture() {
        let v = (2026, 3, 4, 13, 5, 9);
        let g = |c: &str| {
            let f = culture_formats(c);
            format!(
                "{} {}",
                format_pattern(&f.short_date, v, &f),
                format_pattern(&f.long_time, v, &f)
            )
        };
        assert_eq!(
            [
                g("en-US"),
                g("pt-PT"),
                g("de-DE"),
                g("ko-KR"),
                g("xx"),
                g("fi-FI")
            ],
            [
                "3/4/2026 1:05:09 PM",
                "04/03/2026 13:05:09",
                "04.03.2026 13:05:09",
                "2026-03-04 오후 1:05:09",
                "3/4/2026 1:05:09 PM",
                "4.3.2026 13.05.09"
            ]
        );
        let f = culture_formats("en-US");
        assert_eq!(
            format_pattern(&f.short_time, (2026, 1, 1, 0, 7, 0), &f),
            "12:07 AM"
        );
    }

    /// An online replay download: the sprites go half black (0.018 a frame); no data → the Replay button fades out over 100 ms and they
    /// brighten again.
    #[test]
    fn leaving_drops_keys_and_presses() {
        let mut r = bare(0.0);
        r.leaving = true;
        assert_eq!(
            r.update(100.0, (10.0, 10.0), 0, 0.0, &['\x1b'], (640, 480), false)
                .1,
            Action::None
        );
        r.update(120.0, (10.0, 10.0), 1, 0.0, &[], (640, 480), false);
        assert!(!r.pan.armed());
        r.leaving = false;
        assert_eq!(
            r.update(140.0, (10.0, 10.0), 0, 0.0, &['\x1b'], (640, 480), false)
                .1,
            Action::Back
        );
    }

    #[test]
    fn online_replay_loading_and_unavailable() {
        let mut r = bare(0.0);
        r.replay_loading(true);
        for i in 0..=40 {
            r.draw(i as f64 * 1000.0 / 60.0, (64, 48));
        }
        assert!((r.black.0 - 0.5).abs() < 1e-4, "{}", r.black.0);
        r.replay_unavailable(1000.0);
        assert!(!r.loading && r.button_alpha(1, 1050.0) > 0.0 && r.button_alpha(1, 1100.0) == 0.0);
        for i in 0..=40 {
            r.draw(1000.0 + i as f64 * 1000.0 / 60.0, (64, 48));
        }
        assert_eq!(r.black.0, 0.0);
    }

    #[test]
    fn quick_retry_only_with_the_retry_button() {
        let mut r = bare(0.0);
        assert!(r.can_retry());
        r.replay_view = true;
        assert!(!r.can_retry());
    }

    fn bare(now: f64) -> Ranking {
        let s = Score {
            n300: 10,
            score: 1234,
            ..Default::default()
        };
        Ranking {
            replay_view: false,
            no_back: false,
            leaving: false,
            online_replay: false,
            loading: false,
            replay_gone: None,
            black: (0.0, -1.0, f64::NAN),
            panel: None,
            graph: None,
            title_sp: None,
            overlay: None,
            grade: None,
            retry: None,
            replay: None,
            mods: vec![],
            glyphs: vec![],
            items: vec![],
            fonts: [None, None],
            bold: None,
            text: HashMap::new(),
            created: now,
            t0: now + 300.0,
            grade_at: now + 2700.0,
            skipped: false,
            digits_t0: now + 300.0,
            hover: [(false, f64::MIN, 0.7); 2],
            back: crate::back::BackButton::new(
                &SkinLookup {
                    beatmap_dir: None,
                    skin_dir: None,
                    builtin: &[],
                    hires: true,
                },
                &[],
                true,
            ),
            beat: None,
            prev_buttons: 0,
            bg: None,
            dark: (0.5, f64::NAN),
            shared_dark: false,
            segs: vec![],
            s,
            scroll: crate::options::Scroll {
                pos: 0.0,
                vel: 0.0,
                decay: -0.98,
                max: 420.0,
            },
            last_t: now,
            dialog: None,
            pan: Default::default(),
            bar: (false, f64::MIN, 0.0),
            bar_hov: false,
            bar_drawn: None,
            mouse_in: false,
            check_press: None,
            check_release: false,
            vs: None,
        }
    }

    #[test]
    fn early_click_skips_then_esc_leaves() {
        let mut rk = bare(0.0);
        let size = (640, 480);
        assert_eq!(
            rk.update(1000.0, (300.0, 200.0), 1, 0.0, &[], size, false)
                .1,
            Action::None
        );
        assert!(rk.skipped && rk.digits_t0 == 1000.0 - 7000.0);
        assert_eq!(
            rk.update(1100.0, (300.0, 200.0), 0, 0.0, &['\x1b'], size, false),
            (vec!["menuback"], Action::Back)
        );
        // after 5 s a click does not skip any more
        let mut rk = bare(0.0);
        rk.update(6000.0, (300.0, 200.0), 1, 0.0, &[], size, false);
        assert!(!rk.skipped);
    }

    #[test]
    fn drag_scrolls_content_and_thumb() {
        let size = (640, 480);
        // content: follows the mouse exactly from where the drag starts moving (the first move sets the origin, as in stable); overscroll past the top is halved; release coasts on
        let mut rk = bare(0.0);
        rk.update(5000.0, (300.0, 300.0), 0, 0.0, &[], size, false);
        rk.update(6000.0, (300.0, 300.0), 1, 0.0, &[], size, false);
        for i in 1..=10 {
            rk.update(
                6000.0 + 16.0 * i as f64,
                (300.0, 300.0 - 10.0 * i as f32),
                1,
                0.0,
                &[],
                size,
                false,
            );
        }
        assert!((rk.scroll.pos - 90.0).abs() < 1e-3, "{}", rk.scroll.pos);
        rk.update(6200.0, (300.0, 200.0), 0, 0.0, &[], size, false);
        for i in 1..100 {
            rk.update(
                6200.0 + 16.0 * i as f64,
                (300.0, 200.0),
                0,
                0.0,
                &[],
                size,
                false,
            );
        }
        assert!(
            rk.scroll.pos > 150.0 && rk.scroll.pos <= 420.0,
            "coasts on after the release: {}",
            rk.scroll.pos
        );
        let mut rk = bare(0.0);
        rk.update(6000.0, (300.0, 300.0), 1, 0.0, &[], size, false);
        rk.update(6016.0, (300.0, 301.0), 1, 0.0, &[], size, false);
        rk.update(6032.0, (300.0, 401.0), 1, 0.0, &[], size, false);
        assert!(
            (rk.scroll.pos + 50.0).abs() < 1e-3,
            "half-strength overscroll: {}",
            rk.scroll.pos
        );
        // thumb at (vw − 8, 62): dragging it the whole track scrolls the whole range
        let mut rk = bare(0.0);
        // (hovered as last drawn: shown, then drawn, then hovered)
        rk.update(5900.0, (636.0, 100.0), 0, 0.0, &[], size, false);
        let _ = rk.draw(5960.0, size);
        rk.update(6000.0, (636.0, 100.0), 0, 0.0, &[], size, false);
        assert!(rk.bar_hov);
        rk.update(6016.0, (636.0, 100.0), 1, 0.0, &[], size, false);
        rk.update(6024.0, (636.0, 101.0), 1, 0.0, &[], size, false);
        rk.update(
            6032.0,
            (636.0, 101.0 + VIEW - THUMB - 4.0),
            1,
            0.0,
            &[],
            size,
            false,
        );
        assert!((rk.scroll.pos - 420.0).abs() < 1e-2, "{}", rk.scroll.pos);
    }

    #[test]
    fn wheel_scrolls_down_to_the_dialog_and_back() {
        let mut rk = bare(0.0);
        let size = (640, 480);
        rk.update(10.0, (300.0, 200.0), 0, -3.0, &[], size, false);
        for t in 1..200 {
            rk.update(
                10.0 + 16.0 * t as f64,
                (300.0, 200.0),
                0,
                0.0,
                &[],
                size,
                false,
            );
        }
        assert!((rk.scroll.pos - 300.0).abs() < 1.0, "{}", rk.scroll.pos);
        rk.update(4000.0, (300.0, 200.0), 0, -5.0, &[], size, false);
        for t in 1..300 {
            rk.update(
                4000.0 + 16.0 * t as f64,
                (300.0, 200.0),
                0,
                0.0,
                &[],
                size,
                false,
            );
        }
        assert!(
            (rk.scroll.pos - 420.0).abs() < 1.0,
            "clamped to 420, got {}",
            rk.scroll.pos
        );
        rk.update(9000.0, (300.0, 200.0), 0, 10.0, &[], size, false);
        for t in 1..300 {
            rk.update(
                9000.0 + 16.0 * t as f64,
                (300.0, 200.0),
                0,
                0.0,
                &[],
                size,
                false,
            );
        }
        assert!(rk.scroll.pos.abs() < 1.0, "{}", rk.scroll.pos);
    }
}
