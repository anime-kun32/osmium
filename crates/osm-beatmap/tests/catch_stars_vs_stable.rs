//! osu!catch star ratings against stable's own calculator for the install's maps and every mod combination it rates
//! (`data/stable_catch_stars_480.tsv`, window height 480; stable's run had no combo colours, see `stars::catch`).
use std::{collections::HashMap, fs, path::Path};

#[test]
#[ignore = "needs the osu!(stable) install; the reference data came from a 64-bit (SSE) run of stable, so float rounding differs from the real 32-bit (x87) client and some entries no longer match: regenerate from a 32-bit run"]
fn catch_stars_match_stable() {
    let songs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)/Songs");
    let files: HashMap<String, std::path::PathBuf> = fs::read_dir(&songs)
        .unwrap()
        .flatten()
        .flat_map(|d| fs::read_dir(d.path()).unwrap().flatten())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "osu"))
        .map(|p| (p.file_name().unwrap().to_string_lossy().to_string(), p))
        .collect();
    let mut cache: HashMap<String, Vec<(i32, f32)>> = HashMap::new();
    let (mut n, mut bad) = (0, vec![]);
    for line in include_str!("data/stable_catch_stars_480.tsv")
        .lines()
        .filter(|l| !l.starts_with('#'))
    {
        let f: Vec<&str> = line.split('\t').collect();
        let (mods, want): (i32, f32) = (f[1].parse().unwrap(), f[2].parse().unwrap());
        let all = cache.entry(f[0].to_string()).or_insert_with(|| {
            osm_beatmap::stars::catch_all(
                &osm_beatmap::decode(&fs::read(&files[f[0]]).unwrap()),
                480,
                0,
            )
        });
        let got = all.iter().find(|x| x.0 == mods).unwrap().1;
        n += 1;
        if got.to_bits() != want.to_bits() {
            bad.push(format!("{} mods {mods}: {got} vs {want}", f[0]))
        }
    }
    assert!(
        n > 700 && bad.is_empty(),
        "{n} ratings, {} differ:\n{}",
        bad.len(),
        bad.join("\n")
    );
}
