//! osu!mania notes against stable's own converter (and its native-map reader) for the install's maps and several key mods
//! (`data/stable_mania_notes.tsv`: note count and a hash of the note list in stable's order).
use osm_beatmap::mania::{self, SpecialStyle, Stage};
use std::{collections::HashMap, fs, path::Path};

fn fnv(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf29ce484222325u64, |h, &x| {
        (h ^ x as u64).wrapping_mul(0x100000001b3)
    })
}

#[test]
#[ignore = "needs the osu!(stable) install; the reference data came from a 64-bit (SSE) run of stable, so float rounding differs from the real 32-bit (x87) client and some entries no longer match: regenerate from a 32-bit run"]
fn mania_notes_match_stable() {
    let songs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)/Songs");
    let files: HashMap<String, std::path::PathBuf> = fs::read_dir(&songs)
        .unwrap()
        .flatten()
        .flat_map(|d| fs::read_dir(d.path()).unwrap().flatten())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "osu"))
        .map(|p| (p.file_name().unwrap().to_string_lossy().to_string(), p))
        .collect();
    let (mut n, mut bad) = (0, vec![]);
    for line in include_str!("data/stable_mania_notes.tsv")
        .lines()
        .filter(|l| !l.starts_with('#'))
    {
        let f: Vec<&str> = line.split('\t').collect();
        let mods: i32 = f[1].parse().unwrap();
        let bm = osm_beatmap::parse_mods(
            &osm_beatmap::decode(&fs::read(&files[f[0]]).unwrap()),
            mods & 0x10 != 0,
        );
        let stage = Stage::new(mania::keys(&bm, mods), false, SpecialStyle::None);
        let notes = mania::notes(&bm, &stage, &stage.physical_map(0, 0)).unwrap();
        let s: String = notes
            .iter()
            .map(|x| {
                format!(
                    "{},{},{},{},{};",
                    x.start,
                    x.end,
                    x.logical,
                    x.is_long() as u8,
                    x.volume
                )
            })
            .collect();
        n += 1;
        let got = format!("{}\t{:016x}", notes.len(), fnv(s.as_bytes()));
        if got != format!("{}\t{}", f[2], f[3]) {
            bad.push(format!("{} mods {mods}: {got} vs {}\t{}", f[0], f[2], f[3]))
        }
    }
    assert!(
        n > 400 && bad.is_empty(),
        "{n} maps, {} differ:\n{}",
        bad.len(),
        bad.join("\n")
    );
}
