// Perfect-play sanity check over every installed std / mania map: `cargo run --release -p osm-beatmap --example judge_all -- <Songs dir>`
use osm_beatmap::judge::{auto_inputs, judge, ManiaOpts, Opts, Session};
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
    for p in v {
        let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(&p).unwrap()));
        let mode = bm.general.get("Mode").map_or("0", |m| m.trim());
        if (mode != "0" && mode != "3") || bm.hit_objects.is_empty() {
            continue;
        }
        let j = if mode == "3" {
            let mo = ManiaOpts {
                relative_speed: 10.0,
                hit_position: 402,
                split: false,
                special: osm_beatmap::mania::SpecialStyle::None,
                seed: 0,
            };
            let mut s = Session::new(
                &bm,
                0,
                Opts {
                    mania: Some(mo),
                    ..Opts::default()
                },
            );
            s.replay = true;
            for f in osm_beatmap::mania::judge::auto_inputs(s.mania_notes(), 0) {
                s.push(f)
            }
            s.advance_to(s.t_end);
            s.snapshot(&bm, false)
        } else {
            judge(&bm, 0, &auto_inputs(&bm, 0, 0))
        };
        let l = j.events.last().unwrap();
        let end = bm.hit_objects.last().unwrap().time;
        println!("m{mode} {:<58} objs {:>4} 300/100/50/x {}/{}/{}/{} combo {:>4} score {:>9} acc {:>6.2} hp@end {:>6.1} fail {:?}", p.file_name().unwrap().to_string_lossy().chars().take(58).collect::<String>(), bm.hit_objects.len(), l.n300, l.n100, l.n50, l.miss, l.combo, l.score, j.accuracy_at(i32::MAX), j.hp_at(end), j.fail);
    }
}
