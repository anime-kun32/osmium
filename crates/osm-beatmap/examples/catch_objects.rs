//! Prints a map's catch objects like the dump of stable's own converter: file, kind, start, x, hyperdash, distance to hyperdash, new combo, last in combo.
//! `cargo run --release -p osm-beatmap --example catch_objects -- <mods> <window height> <.osu...>`
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (mods, h): (i32, u32) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    for p in &a[3..] {
        let bm = osm_beatmap::parse_mods(
            &osm_beatmap::decode(&std::fs::read(p).unwrap()),
            mods & 0x10 != 0,
        );
        let name = std::path::Path::new(p)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();
        match osm_beatmap::catch::objects(
            &bm,
            mods,
            osm_beatmap::catch::catcher_width(&bm, mods, h),
            std::env::var("COLOURS").map_or(4, |v| v.parse().unwrap()),
        ) {
            Ok(list) => {
                for o in list {
                    let k = match o.kind {
                        osm_beatmap::catch::CatchKind::Fruit => 'F',
                        osm_beatmap::catch::CatchKind::Droplet => 'D',
                        osm_beatmap::catch::CatchKind::TinyDroplet => 'T',
                        osm_beatmap::catch::CatchKind::Banana => 'B',
                    };
                    println!(
                        "{name}\t{k}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                        o.start,
                        o.x,
                        o.hyperdash() as u8,
                        o.hyper_distance,
                        o.new_combo as u8,
                        o.last_in_combo as u8,
                        o.colour % 4,
                        o.sound.hitsound,
                        o.sound.set,
                        o.sound.addition
                    );
                }
            }
            Err(e) => eprintln!("{name}: {e}"),
        }
    }
}
