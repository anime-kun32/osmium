//! Custom DT / NC / HT speeds (osmium's own): the rate every timing calculation uses, and whether a play counts as stable's.
//! (its own test binary: the rates are process-wide)
use osm_beatmap::score::{self, Mods};

#[test]
fn custom_rates_scale_timing_and_mark_the_play() {
    assert!(!score::custom_rate(Mods::DOUBLE_TIME) && score::rate(Mods::HALF_TIME) == 0.75);
    score::set_rates(1.2, 0.6);
    assert_eq!((score::rate(Mods::DOUBLE_TIME), score::rate(Mods::DOUBLE_TIME | 512), score::rate(Mods::HALF_TIME), score::rate(0)), (1.2, 1.2, 0.6, 1.0));
    assert!(score::custom_rate(Mods::DOUBLE_TIME) && score::custom_rate(Mods::HALF_TIME) && !score::custom_rate(0));
    assert!((score::to_rate(100.0, Mods::DOUBLE_TIME) - 120.0).abs() < 1e-9 && (score::from_rate(60.0, Mods::HALF_TIME) - 100.0).abs() < 1e-9);
    // star ratings stay osu!.db's (stable's rates)
    assert_eq!(score::stable_rate(Mods::DOUBLE_TIME), 1.5);
    // mania hit windows scale by the play's rate (DT ×rate, truncated)
    assert_eq!(osm_beatmap::difficulty::mania_windows(8.0, Mods::DOUBLE_TIME, false).w300, (40.0f64 * 1.2) as i32);
    score::set_rates(score::STABLE_RATES.0, score::STABLE_RATES.1);
    assert!(!score::custom_rate(Mods::DOUBLE_TIME));
}
