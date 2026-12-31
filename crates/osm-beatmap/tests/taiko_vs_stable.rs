//! osu!taiko objects against stable's own load for the install's maps (`data/stable_taiko_objects.tsv`: object count and a hash of
//! kind, start, end, hit sound, kiai and swell hits per map and mods).
use std::{collections::HashMap, fs, path::Path};

fn fnv(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf29ce484222325u64, |h, &x| {
        (h ^ x as u64).wrapping_mul(0x100000001b3)
    })
}

#[test]
#[ignore = "needs the osu!(stable) install; the reference data came from a 64-bit (SSE) run of stable, so float rounding differs from the real 32-bit (x87) client and some entries no longer match: regenerate from a 32-bit run"]
fn taiko_objects_match_stable() {
    use osm_beatmap::taiko::{self, TaikoKind};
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
    for line in include_str!("data/stable_taiko_objects.tsv")
        .lines()
        .filter(|l| !l.starts_with('#'))
    {
        let f: Vec<&str> = line.split('\t').collect();
        let mods: i32 = f[1].parse().unwrap();
        let bm = osm_beatmap::parse(&osm_beatmap::decode(&fs::read(&files[f[0]]).unwrap()));
        let list = taiko::objects(&bm, mods, false);
        let s: String = list
            .iter()
            .map(|o| {
                let k = match o.kind {
                    TaikoKind::Circle => 'C',
                    TaikoKind::Roll => 'R',
                    TaikoKind::Swell => 'S',
                };
                format!(
                    "{k},{},{},{},{},{};",
                    o.start, o.end, o.hitsound, o.kiai as u8, o.hits
                )
            })
            .collect();
        n += 1;
        let got = format!("{}\t{:016x}", list.len(), fnv(s.as_bytes()));
        if got != format!("{}\t{}", f[2], f[3]) {
            bad.push(format!("{} mods {mods}: {got} vs {}\t{}", f[0], f[2], f[3]))
        }
    }
    assert!(
        n > 300 && bad.is_empty(),
        "{n} cases, {} differ:\n{}",
        bad.len(),
        bad.join("\n")
    );
}
