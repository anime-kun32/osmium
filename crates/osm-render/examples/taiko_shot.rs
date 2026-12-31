// dev aid: an osu!taiko frame (Auto), headless.
// usage: taiko_shot <map.osu> <song ms> <out.ppm> [w h] [mods]
use osm_assets::{skin::SkinIni, Resources, SkinLookup};
use osm_beatmap::judge::{Opts, Session};
use osm_render::{
    skinned::GameClock,
    taiko::{TaikoScene, TaikoSprites},
    Scene,
};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin_dir: Option<std::path::PathBuf> = std::env::var_os("OSM_SKIN").map(Into::into);
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: skin_dir.clone(),
        builtin: &b,
        hires: true,
    };
    let sprites = osm_render::skinned::Sprites::load(&skin).unwrap();
    let t: i32 = a[1].parse().unwrap();
    let (w, h): (usize, usize) = (
        a.get(3).map_or(1280, |v| v.parse().unwrap()),
        a.get(4).map_or(720, |v| v.parse().unwrap()),
    );
    let mods: i32 = a.get(5).map_or(0x800, |v| v.parse().unwrap());
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(&a[0]).unwrap()));
    let ini = skin_dir
        .as_deref()
        .map_or_else(SkinIni::default, |d| SkinIni::load(Some(d)));
    let mut s = Session::new(
        &bm,
        mods,
        Opts {
            taiko: true,
            window_height: h as u32,
            replay_to_end: std::env::var_os("OSM_IDLE").is_some(),
            ..Opts::default()
        },
    );
    (s.replay, s.generated) = (true, true);
    // OSM_IDLE=1: no input (every note missed)
    if std::env::var_os("OSM_IDLE").is_some() {
        s.generated = false;
        s.push(osm_beatmap::judge::Input {
            t: -100000,
            x: 0.0,
            y: 0.0,
            keys: 0,
        })
    } else {
        for i in osm_beatmap::taiko::judge::auto_inputs(s.taiko_objects(), mods, 0) {
            s.push(i)
        }
    }
    let mut scene = Scene::from_judged(&bm, mods, s.snapshot(&bm, true));
    let windows = osm_beatmap::taiko::judge::Judge::new(&bm, mods, vec![]).windows();
    scene.set_taiko(Some(TaikoScene::new(
        &bm,
        s.taiko_objects(),
        TaikoSprites::load(&skin, &ini),
        mods,
        windows,
    )));
    let rate = osm_beatmap::score::to_rate(1.0, mods);
    s.advance_to(t + 1);
    scene.update(s.snapshot(&bm, true));
    scene.clock = Some((GameClock::song_rate(mods), t as f64 / rate));
    let cv = scene.draw_skinned_failing(t, w, h, &sprites, 0.0);
    let e = s.events().last();
    eprintln!("failed at {:?}; last event {:?}", s.failed(), e);
    std::fs::write(&a[2], osm_render::to_ppm(&cv.raster(), w, h)).unwrap();
}
