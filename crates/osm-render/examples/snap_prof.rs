//! Per-frame cost of a watched play (Auto, all frames known up front): snapshot, scene update and draw list at 10% steps of the map,
//! each averaged over 200 consecutive ms: `snap_prof <map.osu> [skin_dir]`
use osm_assets::{Resources, SkinLookup};
use osm_beatmap::judge::{self, Opts, Session};
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let sp = osm_render::skinned::Sprites::load(&SkinLookup { beatmap_dir: None, skin_dir: a.get(1).map(Into::into), builtin: &b, hires: true }).unwrap();
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(&a[0]).unwrap()));
    let auto = judge::auto_inputs(&bm, 0, 0);
    let mut session = Session::new(&bm, 0, Opts::default());
    (session.replay, session.generated) = (true, true);
    for &f in &auto { session.push(f) }
    let mut scene = osm_render::Scene::from_judged(&bm, 0, session.snapshot(&bm, true));
    let (end, mut sent) = (auto.last().unwrap().t, session.input_count());
    let ms = |s: Instant| s.elapsed().as_secs_f64() * 1000.0;
    for step in 1..=10 {
        let (t0, mut cost, mut cmds) = (end / 10 * step - 200, [0.0; 3], 0);
        for t in t0..t0 + 200 {
            session.advance_to(t + 1);
            let s = Instant::now(); let j = session.snapshot_after(&bm, true, sent); sent = session.input_count(); cost[0] += ms(s);
            let s = Instant::now(); scene.update(j); cost[1] += ms(s);
            let s = Instant::now(); let cv = scene.draw_skinned(t, 2560, 1440, &sp); cost[2] += ms(s);
            cmds += cv.cmds.len();
        }
        let [s, u, d] = cost.map(|c| c / 200.0);
        println!("t {:>7}: snapshot {s:.4} ms, update {u:.4} ms, draw {d:.4} ms, {} cmds", t0 + 200, cmds / 200);
    }
}
