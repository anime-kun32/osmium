//! `cargo run --example mania_notes -- <mods> <.osu...>`: the mania notes of each map (file, start, end, logical column, long, volume),
//! for comparing against a dump of stable's own note list.
use osm_beatmap::mania::{self, SpecialStyle, Stage};

fn main() {
    let mut args = std::env::args().skip(1);
    let mods: i32 = args.next().expect("mods").parse().unwrap();
    for p in args {
        let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(&p).unwrap()));
        let n = mania::keys(&bm, mods);
        let stage = Stage::new(
            n,
            n >= 10 || mods & mania::mods::KEY_COOP != 0,
            SpecialStyle::None,
        );
        let name = std::path::Path::new(&p)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_string();
        match mania::notes(&bm, &stage, &stage.physical_map(0, 0)) {
            Ok(notes) => {
                for x in notes {
                    println!(
                        "{name}\t{}\t{}\t{}\t{}\t{}",
                        x.start,
                        x.end,
                        x.logical,
                        x.is_long() as u8,
                        x.volume
                    )
                }
            }
            Err(e) => eprintln!("{name}: {e}"),
        }
    }
}
