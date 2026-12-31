//! osu!mania, ported from stable: key count, the stage's column layout, notes (a mania map's own, or stable's seeded conversion of an
//! osu! map), hit windows, judging per column (presses, holds, releases), ScoreV1 / ScoreV2 score, HP and the Auto replay.
mod convert;
pub mod judge;

use crate::Beatmap;
pub use convert::notes;

/// Mania-only mod bits (osu_common Mods).
pub mod mods {
    pub const KEY4: i32 = 0x8000;
    pub const KEY5: i32 = 0x10000;
    pub const KEY6: i32 = 0x20000;
    pub const KEY7: i32 = 0x40000;
    pub const KEY8: i32 = 0x80000;
    pub const FADE_IN: i32 = 0x100000;
    pub const RANDOM: i32 = 0x200000;
    pub const KEY9: i32 = 0x1000000;
    pub const KEY_COOP: i32 = 0x2000000;
    pub const KEY1: i32 = 0x4000000;
    pub const KEY3: i32 = 0x8000000;
    pub const KEY2: i32 = 0x10000000;
    pub const MIRROR: i32 = 0x40000000;
    pub const KEY_MOD: i32 =
        KEY1 | KEY2 | KEY3 | KEY4 | KEY5 | KEY6 | KEY7 | KEY8 | KEY9 | KEY_COOP;
    /// Hidden, Hard Rock, Double Time, Flashlight, Fade In
    pub const SCORE_INCREASE: i32 = 8 | 0x10 | 0x40 | 0x400 | FADE_IN;
    /// (bit, keys) of the single-key mods
    pub const KEYS: [(i32, usize); 9] = [
        (KEY1, 1),
        (KEY2, 2),
        (KEY3, 3),
        (KEY4, 4),
        (KEY5, 5),
        (KEY6, 6),
        (KEY7, 7),
        (KEY8, 8),
        (KEY9, 9),
    ];
}

/// A mania map (`Mode: 3`) rather than an osu! map played converted.
pub fn is_native(bm: &Beatmap) -> bool {
    bm.general
        .get("Mode")
        .and_then(|m| m.trim().parse::<i32>().ok())
        == Some(3)
}

fn diff(bm: &Beatmap, k: &str, def: f32) -> f32 {
    bm.difficulty.get(k).map_or(def, |&v| v as f32)
}

/// The key count a converted osu! map gets: from its share of sliders + spinners and its rounded CS / OD.
fn convert_keys(bm: &Beatmap) -> usize {
    convert_keys_from(
        bm.header_counts[1] + bm.header_counts[2],
        bm.object_count,
        diff(bm, "CircleSize", 5.0),
        diff(bm, "OverallDifficulty", 5.0),
    )
}

/// `convert_keys` from the map's slider + spinner count, object count, CS and OD.
pub fn convert_keys_from(long_objects: i32, objects: i32, cs: f32, od: f32) -> usize {
    let long = long_objects as f32 / objects as f32;
    let round = |v: f32| (v as f64).round_ties_even();
    let (cs, od) = (round(cs), round(od));
    if (long as f64) < 0.2 {
        return 7;
    }
    if (long as f64) < 0.3 || cs >= 5.0 {
        return if od > 5.0 { 7 } else { 6 };
    }
    if long as f64 > 0.6 {
        return if od > 4.0 { 5 } else { 4 };
    }
    (od as i32 + 1).clamp(4, 7) as usize
}

/// Key count without key mods: a mania map's rounded CS, else the converter's choice.
pub fn keys_unmodded(bm: &Beatmap) -> usize {
    if is_native(bm) {
        (diff(bm, "CircleSize", 5.0) as f64).round_ties_even() as usize
    } else {
        convert_keys(bm)
    }
}

/// Key count with `mods`: a mania map always plays its own; a convert takes the one key mod picked (else its own), doubled with Co-op.
pub fn keys(bm: &Beatmap, mods: i32) -> usize {
    keys_with(is_native(bm), keys_unmodded(bm), mods)
}

/// `keys` from a map's kind and own key count.
pub fn keys_with(native: bool, own: usize, mods: i32) -> usize {
    if native {
        return own;
    }
    let k = mods & mods::KEY_MOD & !mods::KEY_COOP;
    let n = if k > 0 && k & (k - 1) == 0 {
        mods::KEYS.iter().find(|m| m.0 == k).map_or(own, |m| m.1)
    } else {
        own
    };
    if mods & mods::KEY_COOP != 0 {
        n * 2
    } else {
        n
    }
}

/// The key mods a score records: the key mod naming the played key count (Co-op + half above 9), none when it equals the map's own.
pub fn canonical_key_mods(bm: &Beatmap, mods: i32) -> i32 {
    canonical_key_mods_with(is_native(bm), keys_unmodded(bm), mods)
}

/// `canonical_key_mods` from a map's kind and own key count.
pub fn canonical_key_mods_with(native: bool, own: usize, mods: i32) -> i32 {
    let rest = mods & !mods::KEY_MOD;
    let n = keys_with(native, own, mods);
    if own == n {
        return rest;
    }
    let (n, coop) = if n > 9 {
        if !n.is_multiple_of(2) {
            return rest;
        }
        (n / 2, mods::KEY_COOP)
    } else {
        (n, 0)
    };
    rest | coop | mods::KEYS.iter().find(|m| m.1 == n).map_or(0, |m| m.0)
}

/// ScoreV1 mod multiplier in mania: the score-increase mods count for nothing, NF / EZ / HT halve, SO / Relax / Autopilot zero;
/// playing more keys than the map's ×0.9, fewer ×(0.9 − 0.04 per key).
pub fn mod_multiplier(bm: &Beatmap, mods: i32) -> f64 {
    mod_multiplier_with(is_native(bm), keys_unmodded(bm), mods)
}

/// `mod_multiplier` from a map's kind and own key count.
pub fn mod_multiplier_with(native: bool, own: usize, mods: i32) -> f64 {
    let mut n = 1.0f64;
    for (m, f) in [
        (1, 0.5),
        (2, 0.5),
        (0x100, 0.5),
        (0x1000, 0.0),
        (0x80, 0.0),
        (0x2000, 0.0),
    ] {
        if mods & m != 0 {
            n *= crate::score::at_speed(m, f)
        }
    }
    let played = keys_with(native, own, mods);
    if played > own {
        n *= 0.9
    } else if played < own {
        n *= 0.9 - 0.04 * (own - played) as f64
    }
    n.max(0.0)
}

/// ScoreV2 multiplier (mania drops NF from the V1 rule, nothing else).
pub fn mod_multiplier_v2(bm: &Beatmap, mods: i32) -> f64 {
    mod_multiplier(bm, mods & !1)
}

/// The skin's `SpecialStyle` (a scratch column at one side for even key counts above 4).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum SpecialStyle {
    #[default]
    None,
    Left,
    Right,
}

/// The play's columns as the stage lays them out (the parts of the stage that affect notes and judging).
#[derive(Clone, Debug, PartialEq)]
pub struct Stage {
    pub columns: usize,
    /// columns of the first stage (split stages put the rest in a second one)
    pub primary: usize,
    /// the first stage's special style (None unless the skin sets one and the key count allows it)
    pub special: SpecialStyle,
}

impl Stage {
    /// `split`: the stage is split in two (Co-op, 10+ keys, or the skin's SplitStages); `style`: the skin's SpecialStyle.
    pub fn new(columns: usize, split: bool, style: SpecialStyle) -> Self {
        let primary = if split { columns.div_ceil(2) } else { columns };
        let mut s = Self {
            columns,
            primary,
            special: SpecialStyle::None,
        };
        if s.allow_special() {
            s.special = style
        }
        s
    }
    /// Even key counts above 4 may have a special column.
    pub fn allow_special(&self) -> bool {
        self.primary > 4 && self.primary.is_multiple_of(2)
    }
    pub fn special_right(&self) -> bool {
        self.allow_special() && self.special == SpecialStyle::Right
    }
    /// Converters leave the first column alone in 8K (the scratch).
    pub fn random_start(&self) -> usize {
        (self.columns == 8) as usize
    }
    /// The column an osu!px x falls in; `special` (8K): only the seven non-scratch columns, 73.14 px each.
    pub fn column_at(&self, x: f32, special: bool) -> usize {
        if special && self.columns == 8 {
            return (((x.max(0.0) / 73.14286).floor() as i32).min(6) + 1) as usize;
        }
        let w = 512.0f32 / self.columns as f32;
        ((x / w).floor() as i32).min(self.columns as i32 - 1).max(0) as usize
    }

    /// Logical -> physical column with the Random / Mirror mods and a right-side special column. Random's permutation is drawn
    /// from .NET's `Random(seed)` (the play's seed) when the stage is made; a special column keeps its place.
    pub fn physical_map(&self, mods: i32, seed: i32) -> Vec<usize> {
        let n = self.columns;
        let mut rng = crate::random::Random::new(seed);
        let (mut random, mut used) = (vec![0usize; n], vec![false; n]);
        for i in 0..n {
            let c = if self.allow_special() && i == 0 {
                if self.special_right() {
                    n - 1
                } else {
                    0
                }
            } else {
                let mut c = rng.next_range(0, n as i32) as usize;
                while used[c] {
                    c = rng.next_range(0, n as i32) as usize
                }
                c
            };
            random[i] = c;
            used[c] = true;
        }
        (0..n)
            .map(|c| {
                let p = if mods & mods::RANDOM != 0 {
                    random[c]
                } else if self.special_right() {
                    if c == 0 {
                        n - 1
                    } else {
                        c - 1
                    }
                } else {
                    c
                };
                if mods & mods::MIRROR != 0 {
                    n - 1 - p
                } else {
                    p
                }
            })
            .collect()
    }
}

/// How a note plays: tapped, or held (a converted slider / spinner, or a mania map's own hold note; they differ only in sounds).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoteKind {
    Normal,
    Long,
    Hold,
}

/// A note's sound at one end: hit-sound flags, sample set, addition set (0 = the timing point's).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sound {
    pub hitsound: i32,
    pub set: i32,
    pub addition: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    /// physical column (where it is drawn and which key hits it); `logical`: the column the generator chose
    pub column: usize,
    pub logical: usize,
    pub start: i32,
    pub end: i32,
    pub kind: NoteKind,
    /// head / tail sounds (a normal note uses `head`); `slide`: the sample sets of a long note's slider loop
    pub head: Sound,
    pub tail: Sound,
    pub slide: Sound,
    pub custom: i32,
    pub volume: i32,
    pub file: String,
    /// notes generated from the same object
    pub siblings: i32,
}

impl Note {
    pub fn is_long(&self) -> bool {
        self.kind != NoteKind::Normal
    }
}

/// Hit windows (ms).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Windows {
    pub w320: i32,
    pub w300: i32,
    pub w200: i32,
    pub w100: i32,
    pub w50: i32,
    /// presses earlier than this are ignored
    pub early: i32,
}

/// stable's mania windows: ScoreV2 ranges OD; a mania map widens its windows by 3 ms per OD below 10; a convert gets fixed
/// windows (wider 300 / 200 below OD 4.5). Each is scaled by HR (/1.4) or EZ (×1.4), then DT (×1.5) / HT (×0.75), truncated.
pub fn windows(bm: &Beatmap, mods: i32, v2: bool) -> Windows {
    let od = diff(bm, "OverallDifficulty", 5.0);
    let adj = |w: f64| {
        let mut w = if mods & 0x10 != 0 {
            w / 1.4
        } else if mods & 2 != 0 {
            w * 1.4
        } else {
            w
        };
        w *= crate::score::rate(mods);
        w as i32
    };
    let range = |a: f64, b: f64, c: f64| {
        let d = od as f64;
        if d > 5.0 {
            b + (c - b) * (d - 5.0) / 5.0
        } else if d < 5.0 {
            b - (b - a) * (5.0 - d) / 5.0
        } else {
            b
        }
    };
    if v2 {
        return Windows {
            w320: adj(range(22.4, 19.4, 13.9)),
            w300: adj(range(64.0, 49.0, 34.0)),
            w200: adj(range(97.0, 82.0, 67.0)),
            w100: adj(range(127.0, 112.0, 97.0)),
            w50: adj(range(151.0, 136.0, 121.0)),
            early: range(188.0, 173.0, 158.0) as i32,
        };
    }
    if is_native(bm) {
        #[allow(clippy::manual_clamp)]
        // `max`/`min` turn a NaN into the lower bound, `clamp` would keep it
        let n = (10.0f32 - od).max(0.0).min(10.0);
        let f = |base: f32| adj((base + 3.0 * n) as f64);
        return Windows {
            w320: adj(16.0),
            w300: f(34.0),
            w200: f(67.0),
            w100: f(97.0),
            w50: f(121.0),
            early: f(158.0),
        };
    }
    let wide = (od as f64).round_ties_even() <= 4.0;
    Windows {
        w320: adj(16.0),
        w300: adj(if wide { 47.0 } else { 34.0 }),
        w200: adj(if wide { 77.0 } else { 67.0 }),
        w100: adj(97.0),
        w50: adj(121.0),
        early: adj(158.0),
    }
}

/// stable's mania scroll: `speed` (1..40, cfg ManiaSpeed) is relative to the map's most common BPM (× the play rate) unless
/// `bpm_scale` (cfg ManiaSpeedBPMScale) is on. Returns the relative speed the distances use.
pub fn relative_speed(bm: &Beatmap, mods: i32, speed: i32, bpm_scale: bool) -> f64 {
    let bpm =
        crate::bpm_range(&bm.timing_points, bm.total_length as f64).2 * crate::score::rate(mods);
    speed.clamp(1, 40) as f64 * if bpm_scale { 1.0 } else { 100.0 / bpm.max(1.0) }
}

/// Scroll distance (stage px of the 480-high stage) covered in `ms` at beat length `beat_length`.
pub fn distance(relative_speed: f64, beat_length: f64, ms: f64) -> f64 {
    21.0 * relative_speed * ms / beat_length
}

/// Time to cover `px` at beat length `beat_length`.
pub fn time_for(relative_speed: f64, beat_length: f64, px: f64) -> f64 {
    px * beat_length / 21.0 / relative_speed
}

/// stable's `DifficultyBemaniStars` (the converter's density measure): (HP + clamp(AR, 4, 7)) / 1.5 + 9 objects per drain second,
/// over 38 × 5 / 1.15 (mania maps: CS instead of AR, / 1.5), capped at 12.
pub fn converter_stars(bm: &Beatmap) -> f64 {
    let secs = if bm.drain_length != 0 {
        bm.drain_length as f32
    } else {
        10000.0
    };
    let hp = diff(bm, "HPDrainRate", 5.0);
    let dens = (bm.object_count as f32 / secs * 9.0).max(0.0) as f64;
    let v = if is_native(bm) {
        ((hp + diff(bm, "CircleSize", 5.0)) as f64 / 1.5 + dens) / 38.0 * 5.0 / 1.5
    } else {
        ((hp + diff(bm, "ApproachRate", 5.0).clamp(4.0, 7.0)) as f64 / 1.5 + dens) / 38.0 * 5.0
            / 1.15
    };
    v.min(12.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(general: &str, diffs: &str, objects: &str) -> Beatmap {
        crate::parse(&format!("osu file format v14\n[General]\n{general}\n[Difficulty]\n{diffs}\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n{objects}"))
    }

    #[test]
    fn key_counts() {
        let native = map(
            "Mode: 3",
            "CircleSize:7\nOverallDifficulty:8",
            "64,192,1000,1,0,0:0:0:0:\n",
        );
        assert_eq!((keys(&native, 0), keys(&native, mods::KEY4)), (7, 7));
        // all circles -> 7 keys; a key mod picks the count, Co-op doubles it, two key mods are ignored
        let osu = map(
            "",
            "CircleSize:4\nOverallDifficulty:5",
            "64,192,1000,1,0\n100,100,2000,1,0\n",
        );
        assert_eq!(
            (
                keys(&osu, 0),
                keys(&osu, mods::KEY4),
                keys(&osu, mods::KEY4 | mods::KEY_COOP),
                keys(&osu, mods::KEY4 | mods::KEY5)
            ),
            (7, 4, 8, 7)
        );
        // half sliders: round(OD) + 1 within 4..7
        let half = map(
            "",
            "CircleSize:4\nOverallDifficulty:4",
            "64,192,1000,1,0\n100,100,2000,2,0,L|200:100,1,100\n",
        );
        assert_eq!(keys(&half, 0), 5);
        assert_eq!(canonical_key_mods(&osu, mods::KEY4 | 8), mods::KEY4 | 8);
        assert_eq!(canonical_key_mods(&osu, mods::KEY7 | 8), 8);
        assert_eq!(
            canonical_key_mods(&osu, mods::KEY6 | mods::KEY_COOP),
            mods::KEY6 | mods::KEY_COOP
        );
        assert!(
            (mod_multiplier(&osu, mods::KEY4) - 0.78).abs() < 1e-9
                && (mod_multiplier(&osu, mods::KEY9) - 0.9).abs() < 1e-9
        );
    }

    #[test]
    fn mania_windows() {
        let n = map("Mode: 3", "CircleSize:4\nOverallDifficulty:8", "");
        assert_eq!(
            windows(&n, 0, false),
            Windows {
                w320: 16,
                w300: 40,
                w200: 73,
                w100: 103,
                w50: 127,
                early: 164
            }
        );
        assert_eq!(windows(&n, 0x40, false).w300, 60);
        assert_eq!(windows(&n, 0x10, false).w300, (40.0f64 / 1.4) as i32);
        let c = map("", "OverallDifficulty:4", "");
        assert_eq!(
            (
                windows(&c, 0, false).w300,
                windows(&map("", "OverallDifficulty:5", ""), 0, false).w300
            ),
            (47, 34)
        );
        assert_eq!(
            windows(&map("", "OverallDifficulty:5", ""), 0, true).w300,
            49
        );
    }

    #[test]
    fn stage_columns() {
        let s = Stage::new(7, false, SpecialStyle::None);
        assert_eq!(
            (
                s.column_at(0.0, false),
                s.column_at(511.0, false),
                s.column_at(73.2, false)
            ),
            (0, 6, 1)
        );
        let s8 = Stage::new(8, false, SpecialStyle::Right);
        assert_eq!(
            (
                s8.random_start(),
                s8.column_at(0.0, true),
                s8.column_at(512.0, true),
                s8.special_right()
            ),
            (1, 1, 7, true)
        );
        assert_eq!(s8.physical_map(0, 0), vec![7, 0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(s.physical_map(mods::MIRROR, 0), vec![6, 5, 4, 3, 2, 1, 0]);
        let mut r = s.physical_map(mods::RANDOM, 1234);
        r.sort();
        assert_eq!(r, (0..7).collect::<Vec<_>>());
    }
}
