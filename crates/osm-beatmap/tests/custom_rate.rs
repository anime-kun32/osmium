//! Custom DT / NC / HT speeds (osmium's own): the rate every timing calculation uses, and whether a play counts as stable's.
//! (its own test binary: the rates are process-wide)
use osm_beatmap::score::{self, Mods};

#[test]
fn custom_rates_scale_timing_and_mark_the_play() {
    assert!(!score::custom_rate(Mods::DOUBLE_TIME) && score::rate(Mods::HALF_TIME) == 0.75);
    score::set_rates(1.2, 0.6);
    assert_eq!(
        (
            score::rate(Mods::DOUBLE_TIME),
            score::rate(Mods::DOUBLE_TIME | 512),
            score::rate(Mods::HALF_TIME),
            score::rate(0)
        ),
        (1.2, 1.2, 0.6, 1.0)
    );
    assert!(
        score::custom_rate(Mods::DOUBLE_TIME)
            && score::custom_rate(Mods::HALF_TIME)
            && !score::custom_rate(0)
    );
    assert!(
        (score::to_rate(100.0, Mods::DOUBLE_TIME) - 120.0).abs() < 1e-9
            && (score::from_rate(60.0, Mods::HALF_TIME) - 100.0).abs() < 1e-9
    );
    // star ratings stay osu!.db's (stable's rates)
    assert_eq!(score::stable_rate(Mods::DOUBLE_TIME), 1.5);
    // mania hit windows scale by the play's rate (DT ×rate, truncated)
    assert_eq!(
        osm_beatmap::difficulty::mania_windows(8.0, Mods::DOUBLE_TIME, false).w300,
        (40.0f64 * 1.2) as i32
    );
    // the score multiplier is stable's fixed one, unless it's set to follow the speed
    let mult = |m| score::mod_multiplier(m, false);
    assert_eq!(
        (mult(Mods::DOUBLE_TIME), mult(Mods::HALF_TIME)),
        (1.12, 0.3)
    );
    score::set_speed_scoring(true);
    assert!((1.04..1.05).contains(&mult(Mods::DOUBLE_TIME)) && mult(Mods::HALF_TIME) < 0.2);
    let catch = osm_beatmap::catch::judge::mod_multiplier(Mods::HALF_TIME);
    assert_eq!(catch, mult(Mods::HALF_TIME));
    assert_eq!(mult(Mods::HIDDEN), 1.06);
    score::set_rates(2.0, 0.99);
    assert!((mult(Mods::DOUBLE_TIME) - 1.12 * 1.12).abs() < 1e-9);
    assert!((0.94..1.0).contains(&mult(Mods::HALF_TIME)));
    score::set_rates(score::STABLE_RATES.0, score::STABLE_RATES.1);
    assert!(!score::custom_rate(Mods::DOUBLE_TIME));
    assert_eq!(
        (mult(Mods::DOUBLE_TIME), mult(Mods::HALF_TIME)),
        (1.12, 0.3)
    );
    score::set_speed_scoring(false);
}

/// A map rated at a custom speed: stable's own rating at 1.5x, and harder the faster it plays, in every play mode.
#[test]
fn star_ratings_follow_the_speed() {
    use osm_beatmap::stars;
    let objs: String = (0..200)
        .map(|i| {
            format!(
                "{},192,{},1,{}\n",
                64 + i * 97 % 384,
                1000 + i * 170,
                i % 3 * 2
            )
        })
        .collect();
    let text = format!("osu file format v14\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\nSliderMultiplier:1.4\n[TimingPoints]\n0,340,4,1,0,100,1,0\n[HitObjects]\n{objs}");
    for (mode, all) in [
        stars::osu_all(&text, 768),
        stars::taiko_all(&text),
        stars::catch_all(&text, 768, 4),
        stars::mania_all(&text),
    ]
    .iter()
    .enumerate()
    {
        let at = |mods: i32, r: f64| stars::at_rate(&text, mode as i32, mods, r, 768, 4);
        for (mods, r) in [
            (Mods::DOUBLE_TIME, 1.5),
            (Mods::DOUBLE_TIME | Mods::HARD_ROCK, 1.5),
            (Mods::HALF_TIME, 0.75),
        ] {
            assert_eq!(
                at(mods, r) as f32,
                all.iter().find(|s| s.0 == mods).unwrap().1,
                "mode {mode} mods {mods}"
            );
        }
        let v = [
            at(Mods::HALF_TIME, 0.6),
            at(Mods::HALF_TIME, 0.75),
            at(Mods::DOUBLE_TIME, 1.2),
            at(Mods::DOUBLE_TIME, 1.5),
            at(Mods::DOUBLE_TIME, 1.8),
        ];
        assert!(
            v[0] > 0.0 && v.windows(2).all(|w| w[0] < w[1]),
            "mode {mode}: {v:?}"
        );
    }
}
