//! osu! star ratings against stable's own, for every mod combination it rates, on the install's maps
//! (`data/stable_osu_stars_480.tsv`, window height 480). osu!.db is no reference: it keeps ratings from older builds.
use std::{fs, path::Path};

#[test]
#[ignore = "needs the osu!(stable) install; the reference data came from a 64-bit (SSE) run of stable, so float rounding differs from the real 32-bit (x87) client and some entries no longer match: regenerate from a 32-bit run"]
fn osu_star_ratings_match_stable() {
    let songs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)/Songs");
    let data = include_str!("data/stable_osu_stars_480.tsv");
    let (mut n, mut bad) = (0, vec![]);
    let mut last: Option<(String, String)> = None;
    for line in data.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split('\t').collect();
        let (mods, want): (i32, f32) = (f[2].parse().unwrap(), f[3].parse().unwrap());
        if last.as_ref().is_none_or(|(p, _)| p != f[1]) {
            last = Some((
                f[1].to_string(),
                osm_beatmap::decode(&fs::read(songs.join(f[0]).join(f[1])).unwrap()),
            ));
        }
        let ours = osm_beatmap::stars::osu_from_text(&last.as_ref().unwrap().1, mods, 480) as f32;
        n += 1;
        if ours != want {
            bad.push(format!("{} mods {mods}: {ours} vs {want}", f[1]))
        }
    }
    assert!(
        n > 1000 && bad.is_empty(),
        "{n} ratings, {} differ:\n{}",
        bad.len(),
        bad.join("\n")
    );
}
