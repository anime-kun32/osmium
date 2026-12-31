//! Per-frame cost of `draw_skinned` over a whole map with live-play-like input (1 ms samples): `frame_prof <install (unused: assets are built in)> <map.osu> [skin_dir]`
use osm_assets::{Resources, SkinLookup};
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let sp = osm_render::skinned::Sprites::load(&SkinLookup {
        beatmap_dir: None,
        skin_dir: a.get(2).map(Into::into),
        builtin: &b,
        hires: true,
    })
    .unwrap();
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(&a[1]).unwrap()));
    let auto = osm_beatmap::judge::auto_inputs(&bm, 0, 0);
    // resample to 1 ms like the live poller
    let mut inp = vec![];
    for w in auto.windows(2) {
        for t in w[0].t..w[1].t {
            inp.push(osm_beatmap::judge::Input { t, ..w[0] })
        }
    }
    let scene = osm_render::Scene::with_inputs(&bm, 0, &inp);
    let (end, mut worst, mut sum, mut n) = (inp.last().unwrap().t, (0.0f64, 0), 0.0, 0);
    let mut t = 0;
    while t < end {
        let s = Instant::now();
        let cv = scene.draw_skinned(t, 1920, 1080, &sp);
        let ms = s.elapsed().as_secs_f64() * 1000.0;
        std::hint::black_box(cv);
        if ms > worst.0 {
            worst = (ms, t)
        }
        sum += ms;
        n += 1;
        t += 4;
    }
    println!(
        "frames {n} avg {:.3} ms worst {:.3} ms at {}",
        sum / n as f64,
        worst.0,
        worst.1
    );
}
