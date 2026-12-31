//! Per-frame cost of a watched play (Auto, all frames known up front): snapshot, scene update and draw list at 10% steps of the map,
//! each averaged over 200 consecutive ms: `snap_prof <map.osu> [skin_dir] [mods]` (osu!mania maps play as mania, Auto, speed 12)
use osm_assets::{skin::SkinIni, Resources, SkinLookup};
use osm_beatmap::judge::{self, ManiaOpts, Opts, Session};
use osm_beatmap::mania;
use osm_render::mania::{layout, ManiaScene, ManiaSprites, StageConfig};
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: a.get(1).filter(|d| !d.is_empty()).map(Into::into),
        builtin: &b,
        hires: true,
    };
    let sp = osm_render::skinned::Sprites::load(&skin).unwrap();
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(&a[0]).unwrap()));
    let mods: i32 = a.get(2).map_or(0, |m| m.parse().unwrap());
    let native = mania::is_native(&bm);
    let cfg = StageConfig::new(
        &a.get(1)
            .filter(|d| !d.is_empty())
            .map_or_else(SkinIni::default, |d| SkinIni::load(Some(d.as_ref()))),
        mania::keys(&bm, mods),
    );
    let (split, rs) = (cfg.split(mods), mania::relative_speed(&bm, mods, 12, false));
    let mo = ManiaOpts {
        relative_speed: rs,
        hit_position: cfg.hit_position,
        split,
        special: cfg.special,
        seed: 0,
    };
    let mut session = Session::new(
        &bm,
        mods,
        Opts {
            mania: native.then_some(mo),
            ..Opts::default()
        },
    );
    let auto = if native {
        mania::judge::auto_inputs(session.mania_notes(), 0)
    } else {
        judge::auto_inputs(&bm, mods, 0)
    };
    (session.replay, session.generated) = (true, true);
    for &f in &auto {
        session.push(f)
    }
    let mut scene = osm_render::Scene::from_judged(&bm, mods, session.snapshot(&bm, true));
    if native {
        let ms = ManiaSprites::load(&skin, &cfg, &layout(&cfg, split, 2560.0 / 3.0), true);
        scene.set_mania(Some(ManiaScene::new(
            &bm,
            session.mania_notes(),
            cfg,
            ms,
            split,
            rs,
        )));
    }
    let (end, mut sent) = (auto.last().unwrap().t, session.input_count());
    let ms = |s: Instant| s.elapsed().as_secs_f64() * 1000.0;
    for step in 1..=10 {
        let (t0, mut cost, mut cmds) = (end / 10 * step - 200, [0.0; 3], 0);
        for t in t0..t0 + 200 {
            session.advance_to(t + 1);
            let s = Instant::now();
            let j = session.snapshot_after(&bm, true, sent);
            sent = session.input_count();
            cost[0] += ms(s);
            let s = Instant::now();
            scene.update(j);
            cost[1] += ms(s);
            let s = Instant::now();
            let cv = scene.draw_skinned(t, 2560, 1440, &sp);
            cost[2] += ms(s);
            cmds += cv.cmds.len();
        }
        let [s, u, d] = cost.map(|c| c / 200.0);
        println!(
            "t {:>7}: snapshot {s:.4} ms, update {u:.4} ms, draw {d:.4} ms, {} cmds",
            t0 + 200,
            cmds / 200
        );
    }
}
