//! Performance points of a local play, from rosu-pp (osu!lazer's pp algorithm). Stable itself only shows pp the server sent.
use rosu_pp::{model::mode::GameMode, Beatmap, Performance};

/// A play's judgement counts, as stable stores them (mania: geki = 320s, katu = 200s).
#[derive(Clone, Copy, Debug, Default)]
pub struct Hits { pub n300: u32, pub n100: u32, pub n50: u32, pub geki: u32, pub katu: u32, pub miss: u32, pub max_combo: u32 }

/// pp of a stable play on the `.osu` file `bytes` in play mode `mode` (0 osu!, 1 taiko, 2 catch, 3 mania) with `mods` and its classic
/// `score` (None when it isn't one, e.g. ScoreV2's); None for a map rosu-pp can't read, can't convert to `mode` or deems too suspicious to rate.
pub fn performance(bytes: &[u8], mode: i32, mods: i32, h: Hits, score: Option<i32>) -> Option<f64> {
    let map = Beatmap::from_bytes(bytes).ok()?;
    let mode = match mode { 1 => GameMode::Taiko, 2 => GameMode::Catch, 3 => GameMode::Mania, _ => GameMode::Osu };
    let mut p = Performance::new(&map).try_mode(mode).ok()?.mods(mods as u32).lazer(false)
        .n300(h.n300).n100(h.n100).n50(h.n50).n_geki(h.geki).n_katu(h.katu).misses(h.miss).combo(h.max_combo);
    if let Some(s) = score { p = p.legacy_total_score(s.max(0) as u32) }
    p.checked_calculate().ok().map(|a| a.pp())
}

/// The star rating and an SS's pp on `bytes` in play mode `mode` with `mods`, as lazer shows them (its calculator and scoring).
pub fn best(bytes: &[u8], mode: i32, mods: i32) -> Option<(f64, f64)> {
    let map = Beatmap::from_bytes(bytes).ok()?;
    let mode = match mode { 1 => GameMode::Taiko, 2 => GameMode::Catch, 3 => GameMode::Mania, _ => GameMode::Osu };
    let a = Performance::new(&map).try_mode(mode).ok()?.mods(mods as u32).lazer(true).checked_calculate().ok()?;
    Some((a.stars(), a.pp()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_combo_beats_misses() {
        let jumps: String = (0..64).map(|i| format!("{},192,{},1,0\n", if i % 2 == 0 { 64 } else { 448 }, 1000 + i * 150)).collect();
        let text = format!("osu file format v14\n[General]\nMode: 0\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\nSliderMultiplier:1.4\nSliderTickRate:1\n[TimingPoints]\n0,300,4,1,0,100,1,0\n[HitObjects]\n{jumps}");
        let fc = performance(text.as_bytes(), 0, 0, Hits { n300: 64, max_combo: 64, ..Default::default() }, None).unwrap();
        let missed = performance(text.as_bytes(), 0, 0, Hits { n300: 60, miss: 4, max_combo: 30, ..Default::default() }, None).unwrap();
        assert!(fc > missed && missed > 0.0, "{fc} {missed}");
        assert!(performance(text.as_bytes(), 0, 64, Hits { n300: 64, max_combo: 64, ..Default::default() }, None).unwrap() > fc);
        assert!(performance(text.as_bytes(), 3, 0, Hits { geki: 64, max_combo: 64, ..Default::default() }, None).unwrap() > 0.0);
    }
}
