// Auto under the Lazer mod over every installed osu! map: `cargo run --release -p osm-beatmap --example lazer_auto -- <Songs dir> [mods]`
use osm_beatmap::judge::{auto_inputs, judge};
fn walk(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out)
        } else if p.extension().is_some_and(|x| x == "osu") {
            out.push(p)
        }
    }
}
fn main() {
    let mut v = vec![];
    walk(
        std::path::Path::new(&std::env::args().nth(1).unwrap()),
        &mut v,
    );
    let extra: i32 = std::env::args().nth(2).map_or(0, |m| m.parse().unwrap());
    let mods = osm_beatmap::score::Mods::LAZER | extra;
    for p in v {
        let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(&p).unwrap()));
        if bm.general.get("Mode").map_or("0", |m| m.trim()) != "0" || bm.hit_objects.is_empty() {
            continue;
        }
        let j = judge(&bm, mods, &auto_inputs(&bm, mods, 0));
        let l = j.events.last().unwrap();
        let lz = j.lazer.as_ref().unwrap();
        let c = |r| lz.count(r);
        use osm_beatmap::judge::lazer::Res::*;
        println!("{:<50} {}/{}/{}/{} ticks {}/{} tails {} bonus {}/{} combo {}/{} score {:>8} acc {:>7.3} fail {:?}", p.file_name().unwrap().to_string_lossy().chars().take(50).collect::<String>(),
            l.n300, l.n100, l.n50, l.miss, c(LargeTickHit), c(LargeTickMiss), c(SliderTailHit), c(SmallBonus), c(LargeBonus), j.events.iter().map(|e| e.combo).max().unwrap_or(0), lz.max_combo, l.score, j.accuracy_at(i32::MAX), j.fail);
    }
}
