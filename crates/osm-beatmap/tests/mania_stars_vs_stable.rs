//! osu!mania star ratings against stable's own calculator for every map of the install (converts included) and every mod combination
//! it rates (`data/stable_mania_stars.tsv`).
use std::{collections::HashMap, fs, path::Path};

#[test]
#[ignore = "needs the osu!(stable) install; the reference data came from a 64-bit (SSE) run of stable, so float rounding differs from the real 32-bit (x87) client and some entries no longer match: regenerate from a 32-bit run"]
fn mania_star_ratings_match_stable() {
    let songs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)/Songs");
    let files: HashMap<String, std::path::PathBuf> = fs::read_dir(&songs)
        .unwrap()
        .flatten()
        .flat_map(|d| fs::read_dir(d.path()).unwrap().flatten())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "osu"))
        .map(|p| (p.file_name().unwrap().to_string_lossy().to_string(), p))
        .collect();
    let (mut n, mut bad, mut combos) = (0, vec![], HashMap::<String, Vec<i32>>::new());
    for line in include_str!("data/stable_mania_stars.tsv")
        .lines()
        .filter(|l| !l.starts_with('#'))
    {
        let f: Vec<&str> = line.split('\t').collect();
        let (mods, want): (i32, f32) = (f[1].parse().unwrap(), f[2].parse().unwrap());
        let text = osm_beatmap::decode(&fs::read(&files[f[0]]).unwrap());
        let ours = osm_beatmap::stars::mania_from_text(&text, mods) as f32;
        combos.entry(f[0].to_string()).or_default().push(mods);
        n += 1;
        if ours != want {
            bad.push(format!("{} mods {mods}: {ours} vs {want}", f[0]))
        }
    }
    for (f, mut c) in combos {
        let native = osm_beatmap::mania::is_native(&osm_beatmap::parse(&osm_beatmap::decode(
            &fs::read(&files[&f]).unwrap(),
        )));
        let mut ours = osm_beatmap::stars::mania_mod_combinations(native);
        c.sort();
        ours.sort();
        if c != ours {
            bad.push(format!("{f}: combinations {c:?} vs {ours:?}"))
        }
    }
    assert!(
        n > 5000 && bad.is_empty(),
        "{n} ratings, {} differ:\n{}",
        bad.len(),
        bad.iter()
            .filter(|b| !b.contains("tutorial"))
            .take(30)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
