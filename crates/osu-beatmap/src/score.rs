//! ScoreV1 maths for osu!standard, ported from stable:
//! difficulty multiplier,
//! mod multipliers (osu/taiko, ScoreV2),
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
}

/// Beatmap "star" multiplier: round((HP+OD+CS+clamp(objects/drainSeconds*8, 0, 16)) / 38 * 5), banker's rounding like .NET.
pub fn difficulty_multiplier(hp: f32, od: f32, cs: f32, objects: i32, drain_secs: i32) -> i32 {
    let density = if drain_secs == 0 { f32::INFINITY } else { objects as f32 / drain_secs as f32 * 8.0 };
    let v = (hp + od + cs + density.clamp(0.0, 16.0)) / 38.0 * 5.0;
    v.round_ties_even() as i32
}

/// shortcut: drain time here = last object start - first object start (stable subtracts breaks, not parsed yet).
pub fn drain_seconds(bm: &Beatmap) -> i32 {
    match (bm.hit_objects.first(), bm.hit_objects.last()) {
        (Some(a), Some(b)) => (b.time - a.time) / 1000,
        _ => 0,
    }
}

/// osu!/taiko ScoreV1 mod multiplier (relax = 0). With `score_v2` stable instead uses HR 1.1 / DT 1.2 and drops NF.
pub fn mod_multiplier(mods: i32, score_v2: bool) -> f64 {
    let has = |m: i32| mods & m != 0;
    if score_v2 {
        let mut n = 1.0;
        let mut rest = mods;
        if has(Mods::HARD_ROCK) { rest &= !Mods::HARD_ROCK; n *= 1.1; }
        if has(Mods::DOUBLE_TIME) { rest &= !Mods::DOUBLE_TIME; n *= 1.2; }
        rest &= !Mods::NO_FAIL;
        return n * mod_multiplier(rest, false);
    }
    let mut n = 1.0;
    for (m, f) in [(Mods::NO_FAIL, 0.5), (Mods::EASY, 0.5), (Mods::HALF_TIME, 0.3), (Mods::HIDDEN, 1.06), (Mods::HARD_ROCK, 1.06), (Mods::DOUBLE_TIME, 1.12), (Mods::FLASHLIGHT, 1.12), (Mods::SPUN_OUT, 0.9)] {
        if has(m) { n *= f; }
    }
    if has(Mods::RELAX) || has(Mods::RELAX2) { n *= 0.0; }
    n
}

/// Score for one hit: `combo` is the combo BEFORE this hit. `base` = 300/100/50 (or 10/30 for slider parts).
pub fn hit_score(base: i32, combo: i32, difficulty_multiplier: i32, mod_multiplier: f64) -> i32 {
    base + ((combo - 1).max(0) as f64 * ((base / 25) as f64 * (difficulty_multiplier as f64 * mod_multiplier))) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiplier_and_scores() {
        // HP5 OD5 CS5 with 1 object/s => density 8: (5+5+5+8)/38*5 = 3.03 -> 3
        assert_eq!(difficulty_multiplier(5.0, 5.0, 5.0, 100, 100), 3);
        // banker's rounding: 2.5 -> 2 (HP+OD+CS+density = 19 -> 19/38*5 = 2.5)
        assert_eq!(difficulty_multiplier(3.0, 3.0, 3.0, 10, 10), 2);
        // first hit: no combo bonus; 11th: 300 + 10*(12*3) = 660
        assert_eq!(hit_score(300, 0, 3, 1.0), 300);
        assert_eq!(hit_score(300, 11, 3, 1.0), 300 + 360);
        assert_eq!(hit_score(100, 11, 3, 1.0), 100 + (10.0 * (4.0 * 3.0)) as i32);
    }

    #[test]
    fn mods() {
        assert_eq!(mod_multiplier(0, false), 1.0);
        assert!((mod_multiplier(Mods::HIDDEN | Mods::HARD_ROCK | Mods::DOUBLE_TIME, false) - 1.06 * 1.06 * 1.12).abs() < 1e-12);
        assert_eq!(mod_multiplier(Mods::RELAX, false), 0.0);
        assert!((mod_multiplier(Mods::HARD_ROCK | Mods::NO_FAIL, true) - 1.1).abs() < 1e-12);
    }
}
