//! ScoreV1 maths for osu!standard, ported from stable:
//! difficulty multiplier,
//! mod multipliers (osmium/taiko, ScoreV2),
//! per-hit score (std default case).
use crate::Beatmap;

/// osu_common Mods bit values.
pub struct Mods;
impl Mods {
    pub const NO_FAIL: i32 = 1;
    pub const EASY: i32 = 2;
    pub const HIDDEN: i32 = 8;
    pub const HARD_ROCK: i32 = 0x10;
    pub const DOUBLE_TIME: i32 = 0x40;
    pub const RELAX: i32 = 0x80;
    pub const HALF_TIME: i32 = 0x100;
    pub const FLASHLIGHT: i32 = 0x400;
    pub const SPUN_OUT: i32 = 0x1000;
    pub const RELAX2: i32 = 0x2000;
    pub const SCORE_V2: i32 = 0x20000000;
    pub const SUDDEN_DEATH: i32 = 0x20;
    pub const PERFECT: i32 = 0x4000;
    /// osmium's Lazer mod (osu!(lazer)'s gameplay rules): the one bit stable's mods leave free; never written where stable reads mods
    pub const LAZER: i32 = i32::MIN;
}

/// Beatmap "star" multiplier: round((HP+OD+CS+clamp(objects/drainSeconds*8, 0, 16)) / 38 * 5), banker's rounding like .NET.
/// The float sum is never stored, so stable's x87 code keeps it at full precision: (5.5 + 9.3 + 3.4 + 16) / 38 · 5 is 4.50000004
/// there (→ 5), exactly 4.5 in single precision (→ 4).
pub fn difficulty_multiplier(hp: f32, od: f32, cs: f32, objects: i32, drain_secs: i32) -> i32 {
    let density = if drain_secs == 0 {
        f32::INFINITY
    } else {
        objects as f32 / drain_secs as f32 * 8.0
    };
    let v = (hp as f64 + od as f64 + cs as f64 + density.clamp(0.0, 16.0) as f64) / 38.0 * 5.0;
    v.round_ties_even() as i32
}

/// Stable's drain length: first object to last object minus the listed breaks, in whole seconds.
pub fn drain_seconds(bm: &Beatmap) -> i32 {
    bm.drain_length
}

/// osu!/taiko ScoreV1 mod multiplier (relax = 0). With `score_v2` stable instead uses HR 1.1 / DT 1.2 and drops NF.
pub fn mod_multiplier(mods: i32, score_v2: bool) -> f64 {
    let has = |m: i32| mods & m != 0;
    if score_v2 {
        let mut n = 1.0;
        let mut rest = mods;
        if has(Mods::HARD_ROCK) {
            rest &= !Mods::HARD_ROCK;
            n *= 1.1;
        }
        if has(Mods::DOUBLE_TIME) {
            rest &= !Mods::DOUBLE_TIME;
            n *= at_speed(Mods::DOUBLE_TIME, 1.2);
        }
        rest &= !Mods::NO_FAIL;
        return n * mod_multiplier(rest, false);
    }
    let mut n = 1.0;
    for (m, f) in [
        (Mods::NO_FAIL, 0.5),
        (Mods::EASY, 0.5),
        (Mods::HALF_TIME, 0.3),
        (Mods::HIDDEN, 1.06),
        (Mods::HARD_ROCK, 1.06),
        (Mods::DOUBLE_TIME, 1.12),
        (Mods::FLASHLIGHT, 1.12),
        (Mods::SPUN_OUT, 0.9),
    ] {
        if has(m) {
            n *= at_speed(m, f);
        }
    }
    if has(Mods::RELAX) || has(Mods::RELAX2) {
        n *= 0.0;
    }
    n
}

/// Score for one hit: `combo` is the combo BEFORE this hit. `base` = 300/100/50 (or 10/30 for slider parts).
pub fn hit_score(base: i32, combo: i32, difficulty_multiplier: i32, mod_multiplier: f64) -> i32 {
    base + ((combo - 1).max(0) as f64
        * ((base / 25) as f64 * (difficulty_multiplier as f64 * mod_multiplier))) as i32
}

/// The playback rates of Double Time (Nightcore always carries it) and Half Time: stable's 1.5 and 0.75, unless the player set their own
/// (osmium's custom speed; the game sets it for its own plays, replays play at stable's).
/// (a lock, not 64-bit atomics: 32-bit PowerPC, the Wii U's, has none)
static RATES: std::sync::RwLock<[f64; 2]> = std::sync::RwLock::new([1.5, 0.75]);
pub const STABLE_RATES: (f64, f64) = (1.5, 0.75);

/// Set the Double Time / Nightcore and Half Time rates (`STABLE_RATES` for stable's).
pub fn set_rates(dt: f64, ht: f64) {
    *RATES.write().unwrap_or_else(|e| e.into_inner()) = [dt, ht];
}

/// Playback rate of `mods`: the Double Time rate with DT (and NC), the Half Time rate with HT, else 1.
pub fn rate(mods: i32) -> f64 {
    let get = |i: usize| RATES.read().unwrap_or_else(|e| e.into_inner())[i];
    if mods & Mods::DOUBLE_TIME != 0 {
        get(0)
    } else if mods & Mods::HALF_TIME != 0 {
        get(1)
    } else {
        1.0
    }
}

/// Stable's playback rate of `mods` (1.5 / 0.75 / 1), whatever the custom rates (star ratings as osu!.db keeps them).
pub fn stable_rate(mods: i32) -> f64 {
    if mods & Mods::DOUBLE_TIME != 0 {
        STABLE_RATES.0
    } else if mods & Mods::HALF_TIME != 0 {
        STABLE_RATES.1
    } else {
        1.0
    }
}

/// The (Double Time / Nightcore, Half Time) rates of a play made at `speed` with `mods` (stable's for the other mod).
pub fn rates_with(mods: i32, speed: f64) -> (f64, f64) {
    if mods & Mods::HALF_TIME != 0 {
        (STABLE_RATES.0, speed)
    } else {
        (speed, STABLE_RATES.1)
    }
}

static SPEED_SCORING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether Double Time's / Half Time's score multiplier follows a custom speed (off: stable's fixed ones at any speed).
pub fn set_speed_scoring(on: bool) {
    SPEED_SCORING.store(on, std::sync::atomic::Ordering::Relaxed)
}

/// Mod `m`'s score multiplier `f` at the speed it's set to: `f` at stable's 1.5x / 0.75x, nearing 1 towards normal speed and going
/// on past `f` beyond (1.12 at 1.5x: 1.05 at 1.2x, 1.25 at 2x). Never negative.
pub(crate) fn at_speed(m: i32, f: f64) -> f64 {
    let speeds = m & (Mods::DOUBLE_TIME | Mods::HALF_TIME) != 0;
    if speeds && custom_rate(m) && SPEED_SCORING.load(std::sync::atomic::Ordering::Relaxed) {
        f.powf((rate(m) - 1.0) / (stable_rate(m) - 1.0))
    } else {
        f
    }
}

/// The play's rate isn't stable's (a custom speed): such a play is neither submitted nor kept as a local score.
pub fn custom_rate(mods: i32) -> bool {
    rate(mods) != stable_rate(mods)
}

/// Scale by playback rate (`rate`: DT 1.5x, HT 0.75x unless set otherwise). Nightcore always carries DT.
pub fn to_rate(v: f64, mods: i32) -> f64 {
    v * rate(mods)
}

/// Inverse of `to_rate` (e.g. song-time ms -> real-time ms).
pub fn from_rate(v: f64, mods: i32) -> f64 {
    v / rate(mods)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grade {
    F,
    D,
    C,
    B,
    A,
    S,
    SH,
    X,
    XH,
}

/// std accuracy as stable computes it: (50*n50 + 100*n100 + 300*n300) / (300 * (n300+n100+n50+miss)), f32.
pub fn accuracy(n300: i32, n100: i32, n50: i32, miss: i32) -> f32 {
    let total = n300 + n100 + n50 + miss;
    if total <= 0 {
        return 1.0;
    }
    (n50 * 50 + n100 * 100 + n300 * 300) as f32 / (total * 300) as f32
}

/// std grade: based on the 300 ratio and 50 ratio; Hidden/Flashlight upgrade S/X to the silver variants.
pub fn grade(n300: i32, n100: i32, n50: i32, miss: i32, mods: i32) -> Grade {
    let total = (n300 + n100 + n50 + miss) as f32;
    let (r300, r50) = (n300 as f32 / total, n50 as f32 / total);
    let silver = mods & (Mods::HIDDEN | Mods::FLASHLIGHT) != 0;
    if r300 == 1.0 {
        return if silver { Grade::XH } else { Grade::X };
    }
    if r300 as f64 > 0.9 && r50 as f64 <= 0.01 && miss == 0 {
        return if silver { Grade::SH } else { Grade::S };
    }
    if (r300 as f64 > 0.8 && miss == 0) || r300 as f64 > 0.9 {
        return Grade::A;
    }
    if (r300 as f64 > 0.7 && miss == 0) || r300 as f64 > 0.8 {
        return Grade::B;
    }
    if r300 as f64 > 0.6 {
        Grade::C
    } else {
        Grade::D
    }
}

/// Target Practice's grade: from its accuracy (the hits' accuracies over the objects judged) and the 50 ratio; S and X need `perfect`
/// (the play completed at full combo), A and B take a lower accuracy with it. Never F.
pub fn target_grade(accuracy: f32, n50: i32, total: i32, perfect: bool, mods: i32) -> Grade {
    let r50 = n50 as f32 / total as f32;
    let silver = mods & (Mods::HIDDEN | Mods::FLASHLIGHT) != 0;
    let acc = accuracy as f64;
    if accuracy == 1.0 && perfect {
        return if silver { Grade::XH } else { Grade::X };
    }
    if acc > 0.9 && r50 as f64 <= 0.01 && perfect {
        return if silver { Grade::SH } else { Grade::S };
    }
    if (acc > 0.8 && perfect) || acc > 0.9 {
        return Grade::A;
    }
    if (acc > 0.7 && perfect) || acc > 0.8 {
        return Grade::B;
    }
    if acc > 0.6 {
        Grade::C
    } else {
        Grade::D
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_grades() {
        assert_eq!(target_grade(1.0, 0, 10, true, 8), Grade::XH);
        assert_eq!(target_grade(1.0, 0, 10, false, 0), Grade::A);
        assert_eq!(target_grade(0.85, 0, 10, true, 0), Grade::A);
        assert_eq!(target_grade(0.85, 0, 10, false, 0), Grade::B);
        assert_eq!(target_grade(0.5, 0, 10, true, 0), Grade::D);
    }

    #[test]
    fn multiplier_and_scores() {
        // HP5 OD5 CS5 with 1 object/s => density 8: (5+5+5+8)/38*5 = 3.03 -> 3
        assert_eq!(difficulty_multiplier(5.0, 5.0, 5.0, 100, 100), 3);
        // banker's rounding: 2.5 -> 2 (HP+OD+CS+density = 19 -> 19/38*5 = 2.5)
        assert_eq!(difficulty_multiplier(3.0, 3.0, 3.0, 10, 10), 2);
        // a sum that is exactly 4.5 in floats but not at x87 precision
        assert_eq!(difficulty_multiplier(5.5, 9.3, 3.4, 363, 80), 5);
        // first hit: no combo bonus; 11th: 300 + 10*(12*3) = 660
        assert_eq!(hit_score(300, 0, 3, 1.0), 300);
        assert_eq!(hit_score(300, 11, 3, 1.0), 300 + 360);
        assert_eq!(
            hit_score(100, 11, 3, 1.0),
            100 + (10.0 * (4.0 * 3.0)) as i32
        );
    }

    #[test]
    fn mods() {
        assert_eq!(mod_multiplier(0, false), 1.0);
        assert!(
            (mod_multiplier(Mods::HIDDEN | Mods::HARD_ROCK | Mods::DOUBLE_TIME, false)
                - 1.06 * 1.06 * 1.12)
                .abs()
                < 1e-12
        );
        assert_eq!(mod_multiplier(Mods::RELAX, false), 0.0);
        assert!((mod_multiplier(Mods::HARD_ROCK | Mods::NO_FAIL, true) - 1.1).abs() < 1e-12);
    }

    #[test]
    fn accuracy_grade_rate() {
        assert_eq!(accuracy(10, 0, 0, 0), 1.0);
        assert_eq!(accuracy(0, 0, 0, 0), 1.0);
        assert!((accuracy(8, 1, 0, 1) - 2500.0 / 3000.0).abs() < 1e-6);
        assert_eq!(grade(10, 0, 0, 0, 0), Grade::X);
        assert_eq!(grade(10, 0, 0, 0, Mods::HIDDEN), Grade::XH);
        assert_eq!(grade(95, 5, 0, 0, 0), Grade::S);
        assert_eq!(grade(95, 3, 2, 0, 0), Grade::A); // 2% fifties disqualify S
        assert_eq!(grade(85, 15, 0, 0, 0), Grade::A);
        assert_eq!(grade(85, 14, 0, 1, 0), Grade::B); // miss: needs >90% for A
        assert_eq!(grade(65, 35, 0, 0, 0), Grade::C);
        assert_eq!(grade(50, 50, 0, 0, 0), Grade::D);
        assert_eq!(
            (
                to_rate(100.0, Mods::DOUBLE_TIME),
                from_rate(150.0, Mods::DOUBLE_TIME),
                to_rate(100.0, Mods::HALF_TIME)
            ),
            (150.0, 100.0, 75.0)
        );
    }
}
