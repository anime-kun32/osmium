//! The taiko objects of a map (kind, start, end, hit sound, kiai, swell hits) like the stable check data: `taiko_objects <file.osu> [mods]`.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(&a[1]).unwrap()));
    let mods = a.get(2).map_or(0, |m| m.parse().unwrap());
    for o in osm_beatmap::taiko::objects(&bm, mods, false) {
        let k = match o.kind {
            osm_beatmap::taiko::TaikoKind::Circle => 'C',
            osm_beatmap::taiko::TaikoKind::Roll => 'R',
            osm_beatmap::taiko::TaikoKind::Swell => 'S',
        };
        println!(
            "{k}\t{}\t{}\t{}\t{}\t{}",
            o.start, o.end, o.hitsound, o.kiai as u8, o.hits
        );
    }
}
