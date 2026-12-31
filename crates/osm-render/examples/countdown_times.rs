//! usage: countdown_times <map.osu>: the countdown stable would play for a map ("go" time, beat, skip end).
fn main() {
    let p = std::env::args().nth(1).expect("map");
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(p).unwrap()));
    match osm_render::countdown::Countdown::new(&bm) {
        Some(c) => println!(
            "go {} beat {} skip {} first {}",
            c.go,
            c.beat,
            c.skip_boundary(),
            bm.hit_objects[0].time
        ),
        None => println!(
            "no countdown (first {})",
            bm.hit_objects.first().map_or(0, |o| o.time)
        ),
    }
}
