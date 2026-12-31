//! Per-object taiko strains for a map: `cargo run --example taiko_strains -- <file.osu> [mods]`.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(&a[1]).unwrap()));
    let mods = a.get(2).map_or(0, |m| m.parse().unwrap());
    for (i, s) in osm_beatmap::taiko::stars::strains(&bm, mods)
        .iter()
        .enumerate()
    {
        println!("{i}\t{:?}\t{:?}\t{:?}\t{:?}", s[0], s[1], s[2], s[3])
    }
    println!("stars {}", osm_beatmap::taiko::stars::stars(&bm, mods));
}
