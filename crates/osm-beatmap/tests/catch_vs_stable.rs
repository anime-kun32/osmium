//! osu!catch objects against stable's own load for the install's maps (`data/stable_catch_objects.tsv`: object count and a hash
//! of kind, start, x, hyperdash, distance to a hyperdash, new combo, combo end, colour index and sounds, per map, mods and window
//! height). Stable's converter ran without combo colours while parsing, so bananas draw one random number less each; its colour pass
//! then had 4 (taiko maps get none).
use std::{collections::HashMap, fs, path::Path};

fn fnv(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf29ce484222325u64, |h, &x| {
        (h ^ x as u64).wrapping_mul(0x100000001b3)
    })
}

#[test]
#[ignore = "needs the osu!(stable) install; the reference data came from a 64-bit (SSE) run of stable, so float rounding differs from the real 32-bit (x87) client and some entries no longer match: regenerate from a 32-bit run"]
fn catch_objects_match_stable() {
    use osm_beatmap::catch::{self, CatchKind};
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
    for line in include_str!("data/stable_catch_objects.tsv")
        .lines()
        .filter(|l| !l.starts_with('#'))
    {
        let f: Vec<&str> = line.split('\t').collect();
        let (mods, h): (i32, u32) = (f[1].parse().unwrap(), f[2].parse().unwrap());
        let taiko_map = fs::read_to_string(&files[f[0]])
            .is_ok_and(|t| t.lines().any(|l| l.trim().replace(' ', "") == "Mode:1"));
        let bm = osm_beatmap::parse_mods(
            &osm_beatmap::decode(&fs::read(&files[f[0]]).unwrap()),
            mods & 0x10 != 0,
        );
        let list = catch::objects(&bm, mods, catch::catcher_width(&bm, mods, h), 0).unwrap();
        let s: String = list
            .iter()
            .map(|o| {
                let k = match o.kind {
                    CatchKind::Fruit => 'F',
                    CatchKind::Droplet => 'D',
                    CatchKind::TinyDroplet => 'T',
                    CatchKind::Banana => 'B',
                };
                let snd = if o.kind == CatchKind::Banana {
                    "0,0,0".to_string()
                } else {
                    format!("{},{},{}", o.sound.hitsound, o.sound.set, o.sound.addition)
                };
                let col = if o.kind == CatchKind::Banana || taiko_map {
                    "-".to_string()
                } else {
                    (o.colour % 4).to_string()
                };
                format!(
                    "{k},{},{:08x},{},{:08x},{},{},{col},{snd};",
                    o.start,
                    o.x.to_bits(),
                    o.hyperdash() as u8,
                    o.hyper_distance.to_bits(),
                    o.new_combo as u8,
                    o.last_in_combo as u8
                )
            })
            .collect();
        n += 1;
        let got = format!("{}\t{:016x}", list.len(), fnv(s.as_bytes()));
        if got != format!("{}\t{}", f[3], f[4]) {
            bad.push(format!(
                "{} mods {mods} h {h}: {got} vs {}\t{}",
                f[0], f[3], f[4]
            ))
        }
    }
    assert!(
        n > 400 && bad.is_empty(),
        "{n} cases, {} differ:\n{}",
        bad.len(),
        bad.join("\n")
    );
}
