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
    /// two thirds of the preempt: when a snaking slider body is fully drawn (stable's fixed circle fade-in is 400 ms)
    pub preempt_slider_complete: i32,
    /// hit windows in ms (full width: |error| must be below)
    pub hit300: i32,
    pub hit100: i32,
    pub hit50: i32,
    /// rotations-per-second style ratio used for spinner clearing
    pub spinner_ratio: f64,
    /// circle radius in osu!px (512x384 playfield), at a 480 px tall window (`hit_object_radius`)
    pub circle_radius: f64,
    /// px between slider score points: 100 * SliderMultiplier / SliderTickRate
    pub scoring_distance: f64,
}

pub fn compute(cs: f64, od: f64, ar: f64, slider_multiplier: f64, tick_rate: f64, mods: i32) -> Difficulty {
    let preempt = difficulty_range(ar, 1800.0, 1200.0, 450.0, mods) as i32;
    let scale = cs_scale(cs, mods);
    Difficulty {
        preempt,
        preempt_slider_complete: (preempt as f32 * 2.0 / 3.0) as i32,
        hit300: difficulty_range(od, 80.0, 50.0, 20.0, mods) as i32,
        hit100: difficulty_range(od, 140.0, 100.0, 60.0, mods) as i32,
        hit50: difficulty_range(od, 200.0, 150.0, 100.0, mods) as i32,
        spinner_ratio: difficulty_range(od, 3.0, 5.0, 7.5, mods),
        circle_radius: hit_object_radius(scale, 480) as f64,
        scoring_distance: 100.0 * slider_multiplier / tick_rate,
    }
}

/// Circle size as stable's size factor: (CS after Easy / Hard Rock ×1.3 − 5) / 5.
pub fn cs_scale(cs: f64, mods: i32) -> f64 { (adjust(cs, 1.3, mods) - 5.0) / 5.0 }

/// Stable's hit-object radius (osu!px) for a window `window_height` px tall: the playfield's display width / 8 × (1 − 0.7·scale)
/// is the circle's display size, halved, back to playfield units and × 1.00041, in single precision (0.7 is the float 0.7
/// widened). ~54.4 − 4.48·CS; the window size only moves the last bits.
pub fn hit_object_radius(cs_scale: f64, window_height: u32) -> f32 {
    let ratio = window_height as f32 / 480.0;
    let (width, height) = (512.0f32 * ratio, 384.0f32 * ratio);
    let display = ((width / 8.0) as f64 * (1.0 - 0.699999988079071 * cs_scale)) as f32;
    display / 2.0 / (height / 384.0) * 1.00041
}

/// osu!mania hit windows in ms.
#[derive(Debug, Clone, PartialEq)]
pub struct ManiaWindows { pub w320: i32, pub w300: i32, pub w200: i32, pub w100: i32, pub w50: i32, pub miss: i32 }

/// `v2` = stable's branch taken when the player's score object has a flag set (ScoreV2-style windows, OD-ranged; semantics of that
/// field not fully traced). Otherwise the classic windows: 300 = 34+3*(10-OD) etc. Each is scaled by HR (/1.4) or EZ (*1.4), then DT (*1.5) / HT (*0.75), truncated.
pub fn mania_windows(od: f32, mods: i32, v2: bool) -> ManiaWindows {
    let adj = |w: f64| {
        let mut w = if mods & HARD_ROCK != 0 { w / 1.4 } else if mods & EASY != 0 { w * 1.4 } else { w };
        if mods & DOUBLE_TIME != 0 { w *= 1.5 } else if mods & HALF_TIME != 0 { w *= 0.75 }
        w as i32
    };
    let r = |a: f64, b: f64, c: f64| difficulty_range(od as f64, a, b, c, 0);
    if v2 {
        return ManiaWindows { w320: adj(r(22.4, 19.4, 13.9)), w300: adj(r(64.0, 49.0, 34.0)), w200: adj(r(97.0, 82.0, 67.0)), w100: adj(r(127.0, 112.0, 97.0)), w50: adj(r(151.0, 136.0, 121.0)), miss: r(188.0, 173.0, 158.0) as i32 };
    }
    #[allow(clippy::manual_clamp)] // `max`/`min` turn a NaN into the lower bound, `clamp` would keep it
    let n = (10.0f32 - od).max(0.0).min(10.0) as f64;
    ManiaWindows { w320: adj(16.0), w300: adj(34.0 + 3.0 * n), w200: adj(67.0 + 3.0 * n), w100: adj(97.0 + 3.0 * n), w50: adj(121.0 + 3.0 * n), miss: adj(158.0 + 3.0 * n) }
}

/// osu!taiko hit windows (ms): (300/great, 100/good, 50-window=miss edge).
/// shortcut: plain OD range, no mod adjust and no DT/HT scaling (taiko class may override the range fn; not traced).
pub fn taiko_windows(od: f64) -> (i32, i32, i32) {
    let r = |a, b, c| difficulty_range(od, a, b, c, 0) as i32;
    (r(50.0, 35.0, 20.0), r(120.0, 80.0, 50.0), r(135.0, 95.0, 70.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_values() {
        let d = compute(4.0, 8.0, 9.0, 1.4, 1.0, 0);
        assert_eq!((d.hit300, d.hit100, d.hit50), (32, 76, 120));
        assert_eq!((d.preempt, d.preempt_slider_complete), (600, 400));
        assert!((d.circle_radius - (54.4 - 4.48 * 4.0) * 1.00041).abs() < 1e-3);
        assert_eq!(d.scoring_distance, 140.0);
    }

    #[test]
    fn mods() {
        // HR: AR 8 -> 10 (capped), CS 4 -> 5.2, OD 5 -> 7
        let d = compute(4.0, 5.0, 8.0, 1.0, 1.0, HARD_ROCK);
        assert_eq!(d.preempt, 450);
        assert_eq!(d.hit300, (50.0 - 30.0 * 0.4) as i32);
        assert!((d.circle_radius - (54.4 - 4.48 * 5.2) * 1.00041).abs() < 1e-3);
        // EZ halves AR
        assert_eq!(compute(5.0, 5.0, 8.0, 1.0, 1.0, EASY).preempt, 1320);
    }

    #[test]
    fn mania() {
        let w = mania_windows(8.0, 0, false);
        assert_eq!((w.w320, w.w300, w.w200, w.w100, w.w50, w.miss), (16, 40, 73, 103, 127, 164));
        assert_eq!(mania_windows(8.0, DOUBLE_TIME, false).w300, 60);
        assert_eq!(mania_windows(8.0, HARD_ROCK, false).w300, (40.0f64 / 1.4) as i32);
        assert_eq!(mania_windows(5.0, 0, true).w300, 49);
    }

    #[test]
    fn taiko() {
        assert_eq!(taiko_windows(5.0), (35, 80, 95));
        assert_eq!(taiko_windows(10.0), (20, 50, 70));
        assert_eq!(taiko_windows(0.0), (50, 120, 135));
    }
}
