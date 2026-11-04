// Perfect-play sanity check over every installed std map: `cargo run --release -p osm-beatmap --example judge_all -- <Songs dir>`
use osm_beatmap::judge::{auto_inputs, judge};
fn walk(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() { walk(&p, out) } else if p.extension().is_some_and(|x| x == "osu") { out.push(p) }
    }
}
fn main() {
    let mut v = vec![];
    walk(std::path::Path::new(&std::env::args().nth(1).unwrap()), &mut v);
    for p in v {
        let bm = osm_beatmap::parse(&String::from_utf8_lossy(&std::fs::read(&p).unwrap()));
        if bm.general.get("Mode").is_some_and(|m| m.trim() != "0") || bm.hit_objects.is_empty() { continue; }
        let j = judge(&bm, 0, &auto_inputs(&bm, 0));
        let l = j.events.last().unwrap();
        let end = bm.hit_objects.last().unwrap().time;
        println!("{:<60} objs {:>4} 300/100/50/x {}/{}/{}/{} combo {:>4} score {:>9} hp@end {:>6.1} rate {:.4}/s fail {:?}", p.file_name().unwrap().to_string_lossy().chars().take(60).collect::<String>(), bm.hit_objects.len(), l.n300, l.n100, l.n50, l.miss, l.combo, l.score, j.hp_at(end), j.drain_rate * 1000.0, j.fail);
    }
}
