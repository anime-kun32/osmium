// TEMP: live play with mashed keys and a sloppy cursor (lots of misses), render-thread cost over the map
use osm_assets::{Resources, SkinLookup};
use osm_beatmap::judge::{self, Input, Opts, Session};
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let sp = osm_render::skinned::Sprites::load(&SkinLookup { beatmap_dir: None, skin_dir: a.get(1).map(Into::into), builtin: &b, hires: true }).unwrap();
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(&a[0]).unwrap()));
    let auto = judge::auto_inputs(&bm, 1, 0);
    let mut session = Session::new(&bm, 1, Opts::default());
    let mut scene = osm_render::Scene::from_judged(&bm, 1, session.snapshot(&bm, true));
    let mut sent = session.input_count();
    let ms = |s: Instant| s.elapsed().as_secs_f64() * 1000.0;
    let end = auto.last().unwrap().t;
    let mut seed = 1u32;
    for t in 0..end {
        let n = auto.partition_point(|i| i.t <= t).max(1);
        let (p, q) = (auto[n - 1], *auto.get(n).unwrap_or(&auto[n - 1]));
        let k = if q.t > p.t { (t - p.t) as f32 / (q.t - p.t) as f32 } else { 0.0 };
        seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
        let jit = ((seed >> 16) % 80) as f32 - 40.0;
        // mash: K1 / K2 alternate, 30 ms down every 60 ms
        let keys = if t % 60 < 30 { if (t / 60) % 2 == 0 { 5 } else { 10 } } else { 0 };
        session.push(Input { t, x: p.x + (q.x - p.x) * k + jit, y: p.y + (q.y - p.y) * k, keys });
        session.advance_to(t + 1);
        if t % 5000 != 0 { continue }
        let mut cost = [0.0; 3];
        for _ in 0..5 {
            let s = Instant::now(); let j = session.snapshot_after(&bm, true, sent); sent = session.input_count(); cost[0] += ms(s);
            let s = Instant::now(); scene.update(j); cost[1] += ms(s);
            let s = Instant::now(); let cv = scene.draw_skinned(t, 1920, 1080, &sp); cost[2] += ms(s);
            std::hint::black_box(cv);
        }
        let ev = session.events();
        println!("t {t:>6} events {:>5} miss {:>5}: snapshot {:.3} update {:.3} draw {:.3} ms", ev.len(), ev.last().map_or(0, |e| e.miss), cost[0] / 5.0, cost[1] / 5.0, cost[2] / 5.0);
    }
}
