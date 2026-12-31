//! Per-frame cost of the live play loop late in a map (1 ms input samples): snapshot, scene update and draw list, at 10% steps of the
//! map: `live_prof <map.osu> [skin_dir]` (`LIVE_PROF_N`: frames timed per step, 50)
use osm_assets::{Resources, SkinLookup};
use osm_beatmap::judge::{self, Input, Opts, Session};
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let sp = osm_render::skinned::Sprites::load(&SkinLookup {
        beatmap_dir: None,
        skin_dir: a.get(1).map(Into::into),
        builtin: &b,
        hires: true,
    })
    .unwrap();
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(&a[0]).unwrap()));
    let auto = judge::auto_inputs(&bm, 0, 0);
    let mut session = Session::new(&bm, 0, Opts::default());
    let mut scene = osm_render::Scene::from_judged(&bm, 0, session.snapshot(&bm, true));
    let mut sent = session.input_count();
    let ms = |s: Instant| s.elapsed().as_secs_f64() * 1000.0;
    let (end, mut next, mut sum) = (auto.last().unwrap().t, 0, 0u64);
    for w in auto.windows(2) {
        for t in w[0].t..w[1].t {
            session.push(Input { t, ..w[0] });
            session.advance_to(t + 1);
            if t < next {
                continue;
            }
            next += end / 10;
            let (n, mut cost) = (
                std::env::var("LIVE_PROF_N")
                    .ok()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(50),
                [0.0; 3],
            );
            for _ in 0..n {
                let s = Instant::now();
                let j = session.snapshot_after(&bm, true, sent);
                sent = session.input_count();
                cost[0] += ms(s);
                let s = Instant::now();
                scene.update(j);
                cost[1] += ms(s);
                let s = Instant::now();
                std::hint::black_box(scene.draw_skinned(t, 1920, 1080, &sp));
                cost[2] += ms(s);
            }
            let [s, u, d] = cost.map(|c| c / n as f64);
            // the frame's pixels (CPU raster, small), so a change in what is drawn shows up as a different sum
            sum = scene
                .draw_skinned(t, 640, 360, &sp)
                .raster()
                .iter()
                .fold(sum, |h, &p| h.wrapping_mul(31).wrapping_add(p as u64));
            println!("t {t:>7}: snapshot {s:.3} ms, update {u:.3} ms, draw {d:.3} ms");
        }
    }
    println!("frames checksum {sum:016x}");
}
