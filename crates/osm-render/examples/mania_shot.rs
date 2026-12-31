// dev aid: an osu!mania frame (Auto), headless. usage: mania_shot <map.osu> <song ms> <out.ppm> [w h] [mods] [speed]
use osm_assets::{skin::SkinIni, Resources, SkinLookup};
use osm_beatmap::judge::{ManiaOpts, Opts, Session};
use osm_beatmap::mania::{self, SpecialStyle};
use osm_render::{
    mania::{layout, ManiaScene, ManiaSprites, StageConfig},
    Scene,
};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    // OSM_SKIN: a skin folder (its skin.ini too)
    let skin_dir: Option<std::path::PathBuf> = std::env::var_os("OSM_SKIN").map(Into::into);
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: skin_dir.clone(),
        builtin: &b,
        hires: true,
    };
    let sprites = osm_render::skinned::Sprites::load(&skin).unwrap();
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(&a[0]).unwrap()));
    let t: i32 = a[1].parse().unwrap();
    let (w, h): (usize, usize) = (
        a.get(3).map_or(1280, |v| v.parse().unwrap()),
        a.get(4).map_or(720, |v| v.parse().unwrap()),
    );
    let mods: i32 = a.get(5).map_or(0x800, |v| v.parse().unwrap());
    let speed: i32 = a.get(6).map_or(12, |v| v.parse().unwrap());
    let cfg = StageConfig::new(
        &skin_dir
            .as_deref()
            .map_or_else(SkinIni::default, |d| SkinIni::load(Some(d))),
        mania::keys(&bm, mods),
    );
    let split = cfg.split(mods);
    let rs = mania::relative_speed(&bm, mods, speed, false);
    let mo = ManiaOpts {
        relative_speed: rs,
        hit_position: cfg.hit_position,
        split,
        special: cfg.special,
        seed: 0,
    };
    let mut s = Session::new(
        &bm,
        mods,
        Opts {
            mania: Some(mo),
            ..Opts::default()
        },
    );
    s.replay = true;
    for i in mania::judge::auto_inputs(s.mania_notes(), 0) {
        s.push(i)
    }
    s.advance_to(t + 1);
    let mut scene = Scene::from_judged(&bm, mods, s.snapshot(&bm, true));
    let lay = layout(&cfg, split, w as f32 / (h as f32 / 480.0));
    let ms = ManiaSprites::load(&skin, &cfg, &lay, mania::is_native(&bm));
    let _ = SpecialStyle::None;
    scene.set_mania(Some(ManiaScene::new(
        &bm,
        s.mania_notes(),
        cfg,
        ms,
        split,
        rs,
    )));
    let cv = scene.draw_skinned(t, w, h, &sprites);
    std::fs::write(&a[2], osm_render::to_ppm(&cv.raster(), w, h)).unwrap();
}
