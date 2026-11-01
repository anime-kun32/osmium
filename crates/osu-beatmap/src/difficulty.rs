//! Derived difficulty values for osu!standard, ported from stable's HitObjectManager difficulty setup
//! (mod adjust,
//! range fn, CS scale).

pub const EASY: i32 = 2;
pub const HARD_ROCK: i32 = 0x10;
pub const DOUBLE_TIME: i32 = 0x40;
pub const HALF_TIME: i32 = 0x100;

/// stable's mod adjust: Easy halves, then HardRock multiplies by `ratio` (capped at 10).
pub fn adjust(v: f64, ratio: f64, mods: i32) -> f64 {
    let v = if mods & EASY != 0 { (v / 2.0).max(0.0) } else { v };
    if mods & HARD_ROCK != 0 { (v * ratio).min(10.0) } else { v }
}

/// Piecewise-linear map of a 0..10 difficulty onto (min at 0, mid at 5, max at 10). HR ratio 1.4 is applied first.
pub fn difficulty_range(d: f64, min: f64, mid: f64, max: f64, mods: i32) -> f64 {
    let d = adjust(d, 1.4, mods);
    if d > 5.0 { mid + (max - mid) * (d - 5.0) / 5.0 } else if d < 5.0 { mid - (mid - min) * (5.0 - d) / 5.0 } else { mid }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Difficulty {
    /// ms a circle is visible before its hit time (AR)
    pub preempt: i32,
    pub fade_in: i32,
    /// hit windows in ms (full width: |error| must be below)
    pub hit300: i32,
    pub hit100: i32,
    pub hit50: i32,
    /// rotations-per-second style ratio used for spinner clearing
    pub spinner_ratio: f64,
    /// circle radius in osu!px (512x384 playfield)
    pub circle_radius: f64,
    /// px between slider score points: 100 * SliderMultiplier / SliderTickRate
    pub scoring_distance: f64,
}

pub fn compute(cs: f64, od: f64, ar: f64, slider_multiplier: f64, tick_rate: f64, mods: i32) -> Difficulty {
    let preempt = difficulty_range(ar, 1800.0, 1200.0, 450.0, mods) as i32;
    // stable: (gamefield width 640 / 8) * (1 - 0.7*scale) is the 640-space diameter = 64 in 512-space;
    // radius = 32 * (1 - 0.7*scale) == 54.4 - 4.48*CS (the well-known formula). Width 640 is assumed, not read.
    let scale = (adjust(cs, 1.3, mods) - 5.0) / 5.0;
    Difficulty {
        preempt,
        fade_in: (preempt as f32 * 2.0 / 3.0) as i32,
        hit300: difficulty_range(od, 80.0, 50.0, 20.0, mods) as i32,
        hit100: difficulty_range(od, 140.0, 100.0, 60.0, mods) as i32,
        hit50: difficulty_range(od, 200.0, 150.0, 100.0, mods) as i32,
        spinner_ratio: difficulty_range(od, 3.0, 5.0, 7.5, mods),
        circle_radius: 32.0 * (1.0 - 0.7 * scale),
        scoring_distance: 100.0 * slider_multiplier / tick_rate,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_values() {
        let d = compute(4.0, 8.0, 9.0, 1.4, 1.0, 0);
        assert_eq!((d.hit300, d.hit100, d.hit50), (32, 76, 120));
        assert_eq!((d.preempt, d.fade_in), (600, 400));
        assert!((d.circle_radius - (54.4 - 4.48 * 4.0)).abs() < 1e-9);
        assert_eq!(d.scoring_distance, 140.0);
    }

    #[test]
    fn mods() {
        // HR: AR 8 -> 10 (capped), CS 4 -> 5.2, OD 5 -> 7
        let d = compute(4.0, 5.0, 8.0, 1.0, 1.0, HARD_ROCK);
        assert_eq!(d.preempt, 450);
        assert_eq!(d.hit300, (50.0 - 30.0 * 0.4) as i32);
        assert!((d.circle_radius - (54.4 - 4.48 * 5.2)).abs() < 1e-9);
        // EZ halves AR
        assert_eq!(compute(5.0, 5.0, 8.0, 1.0, 1.0, EASY).preempt, 1320);
    }
}
