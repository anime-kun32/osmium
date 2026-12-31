//! Performance points of a local play, from rosu-pp (osu!lazer's pp algorithm). Stable itself only shows pp the server sent.
//! DT / NC / HT play at `score::rate` (a custom speed included).
use rosu_pp::{
    any::ScoreState, model::mode::GameMode, Beatmap, Difficulty, GradualPerformance, Performance,
};

/// A play's judgement counts, as stable stores them (mania: geki = 320s, katu = 200s); a play under the Lazer mod also has its slider
/// ticks / repeats and tails hit.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hits {
    pub n300: u32,
    pub n100: u32,
    pub n50: u32,
    pub geki: u32,
    pub katu: u32,
    pub miss: u32,
    pub max_combo: u32,
    pub lazer_ticks: Option<(u32, u32)>,
}

/// rosu-pp's mods and scoring for `mods`: the Lazer mod (osmium's bit) plays by lazer's rules.
fn split(mods: i32) -> (u32, bool) {
    (
        (mods & !crate::score::Mods::LAZER) as u32,
        mods & crate::score::Mods::LAZER != 0,
    )
}

/// pp of a stable play on the `.osu` file `bytes` in play mode `mode` (0 osu!, 1 taiko, 2 catch, 3 mania) with `mods` and its classic
/// `score` (None when it isn't one, e.g. ScoreV2's); None for a map rosu-pp can't read, can't convert to `mode` or deems too suspicious to rate.
pub fn performance(bytes: &[u8], mode: i32, mods: i32, h: Hits, score: Option<i32>) -> Option<f64> {
    let map = Beatmap::from_bytes(bytes).ok()?;
    let mode = match mode {
        1 => GameMode::Taiko,
        2 => GameMode::Catch,
        3 => GameMode::Mania,
        _ => GameMode::Osu,
    };
    let (m, lazer) = split(mods);
    let mut p = Performance::new(&map)
        .try_mode(mode)
        .ok()?
        .mods(m)
        .clock_rate(crate::score::rate(mods))
        .lazer(lazer)
        .n300(h.n300)
        .n100(h.n100)
        .n50(h.n50)
        .n_geki(h.geki)
        .n_katu(h.katu)
        .misses(h.miss)
        .combo(h.max_combo);
    if let Some((ticks, ends)) = h.lazer_ticks {
        p = p.large_tick_hits(ticks).slider_end_hits(ends)
    }
    if let (Some(s), false) = (score, lazer) {
        p = p.legacy_total_score(s.max(0) as u32)
    }
    p.checked_calculate().ok().map(|a| a.pp())
}

/// The star rating and an SS's pp on `bytes` in play mode `mode` with `mods`, as lazer shows them (its calculator and scoring).
pub fn best(bytes: &[u8], mode: i32, mods: i32) -> Option<(f64, f64)> {
    let map = Beatmap::from_bytes(bytes).ok()?;
    let mode = match mode {
        1 => GameMode::Taiko,
        2 => GameMode::Catch,
        3 => GameMode::Mania,
        _ => GameMode::Osu,
    };
    let a = Performance::new(&map)
        .try_mode(mode)
        .ok()?
        .mods(split(mods).0)
        .clock_rate(crate::score::rate(mods))
        .lazer(true)
        .checked_calculate()
        .ok()?;
    Some((a.stars(), a.pp()))
}

/// A play's pp as it goes (lazer's pp counter): rosu-pp's gradual calculation, the map's difficulty up to each judged object.
pub struct Live {
    gradual: GradualPerformance,
    done: usize,
    last: f64,
}

impl Live {
    pub fn new(bytes: &[u8], mode: i32, mods: i32) -> Option<Live> {
        let map = Beatmap::from_bytes(bytes).ok()?;
        let mode = match mode {
            1 => GameMode::Taiko,
            2 => GameMode::Catch,
            3 => GameMode::Mania,
            _ => GameMode::Osu,
        };
        let (m, lazer) = split(mods);
        let gradual = GradualPerformance::new_with_mode(
            Difficulty::new()
                .mods(m)
                .clock_rate(crate::score::rate(mods))
                .lazer(lazer),
            &map,
            mode,
        )
        .ok()?;
        Some(Live {
            gradual,
            done: 0,
            last: 0.0,
        })
    }

    /// The pp once `judged` objects have results `h` (the calculation only goes forward: fewer than before keeps the last value).
    pub fn at(&mut self, judged: usize, h: Hits) -> f64 {
        if judged > self.done {
            let (osu_large_tick_hits, slider_end_hits) = h.lazer_ticks.unwrap_or_default();
            let state = ScoreState {
                max_combo: h.max_combo,
                n_geki: h.geki,
                n_katu: h.katu,
                n300: h.n300,
                n100: h.n100,
                n50: h.n50,
                misses: h.miss,
                osu_large_tick_hits,
                slider_end_hits,
                ..ScoreState::new()
            };
            if let Some(a) = self.gradual.nth(state, judged - self.done - 1) {
                self.last = a.pp()
            }
            self.done = judged;
        }
        self.last
    }
}

/// `Live` on a thread of its own (rosu-pp's gradual state can't cross threads): send each judged object's running counts, read the (time,
/// rounded pp) changes back as they are worked out. The thread ends with the feed.
pub struct LiveFeed {
    tx: std::sync::Mutex<std::sync::mpsc::Sender<(i32, usize, Hits)>>,
    pub changes: std::sync::Arc<std::sync::Mutex<Vec<(i32, f64)>>>,
}

impl LiveFeed {
    pub fn spawn(bytes: Vec<u8>, mode: i32, mods: i32) -> LiveFeed {
        let (tx, rx) = std::sync::mpsc::channel::<(i32, usize, Hits)>();
        let changes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let out = changes.clone();
        std::thread::spawn(move || {
            let Some(mut live) = Live::new(&bytes, mode, mods) else {
                return;
            };
            for (t, n, h) in rx {
                let pp = live.at(n, h).round();
                let mut c = out.lock().unwrap();
                if c.last().is_none_or(|l: &(i32, f64)| l.1 != pp) {
                    c.push((t, pp))
                }
            }
        });
        LiveFeed {
            tx: std::sync::Mutex::new(tx),
            changes,
        }
    }

    /// `judged` objects have results `h` at time `t` (sent in order).
    pub fn send(&self, t: i32, judged: usize, h: Hits) {
        let _ = self.tx.lock().unwrap().send((t, judged, h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_combo_beats_misses() {
        let jumps: String = (0..64)
            .map(|i| {
                format!(
                    "{},192,{},1,0\n",
                    if i % 2 == 0 { 64 } else { 448 },
                    1000 + i * 150
                )
            })
            .collect();
        let text = format!("osu file format v14\n[General]\nMode: 0\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\nSliderMultiplier:1.4\nSliderTickRate:1\n[TimingPoints]\n0,300,4,1,0,100,1,0\n[HitObjects]\n{jumps}");
        let fc = performance(
            text.as_bytes(),
            0,
            0,
            Hits {
                n300: 64,
                max_combo: 64,
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let missed = performance(
            text.as_bytes(),
            0,
            0,
            Hits {
                n300: 60,
                miss: 4,
                max_combo: 30,
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert!(fc > missed && missed > 0.0, "{fc} {missed}");
        assert!(
            performance(
                text.as_bytes(),
                0,
                64,
                Hits {
                    n300: 64,
                    max_combo: 64,
                    ..Default::default()
                },
                None
            )
            .unwrap()
                > fc
        );
        let mut live = Live::new(text.as_bytes(), 0, 0).unwrap();
        let half = live.at(
            32,
            Hits {
                n300: 32,
                max_combo: 32,
                ..Default::default()
            },
        );
        let all = live.at(
            64,
            Hits {
                n300: 64,
                max_combo: 64,
                ..Default::default()
            },
        );
        assert!(
            half > 0.0 && half < all && (all - fc).abs() < 1e-6,
            "{half} {all} {fc}"
        );
        assert!(
            performance(
                text.as_bytes(),
                3,
                0,
                Hits {
                    geki: 64,
                    max_combo: 64,
                    ..Default::default()
                },
                None
            )
            .unwrap()
                > 0.0
        );
    }
}
