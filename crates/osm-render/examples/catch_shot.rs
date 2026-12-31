// dev aid: an osu!catch frame (Auto), headless, every 16 ms frame before it drawn too (the plate and effects build up per frame).
// usage: catch_shot <map.osu> <song ms> <out.ppm> [w h] [mods]
use osm_assets::{skin::SkinIni, Resources, SkinLookup};
use osm_beatmap::judge::{CatchOpts, Opts, Session};
use osm_render::{
    catch::{CatchScene, CatchSprites},
    skinned::GameClock,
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
    let bm = osm_beatmap::parse_mods(
        &osm_beatmap::decode(&std::fs::read(&a[0]).unwrap()),
        mods & 0x10 != 0,
    );
    let ini = skin_dir
        .as_deref()
        .map_or_else(SkinIni::default, |d| SkinIni::load(Some(d)));
    let colours = {
        let c = ini.combo_colours();
        if c.is_empty() {
            vec![(255, 192, 0), (0, 202, 0), (18, 124, 255), (242, 24, 57)]
        } else {
            c
        }
    };
    let mut s = Session::new(
        &bm,
        mods,
        Opts {
            catch: Some(CatchOpts {
                combo_colours: colours.len(),
            }),
            window_height: h as u32,
            replay_to_end: std::env::var_os("OSM_IDLE").is_some(),
            ..Opts::default()
        },
    );
    (s.replay, s.generated) = (true, true);
    let width = osm_beatmap::catch::catcher_width(&bm, mods, h as u32);
    // OSM_IDLE=1: no input (the catcher stands still, the play fails; frames past the fail draw the fail animation)
    let idle = std::env::var_os("OSM_IDLE").is_some();
    if idle {
        s.generated = false;
        s.push(osm_beatmap::judge::Input {
            t: -100000,
            x: 256.0,
            y: 0.0,
            keys: 0,
        })
    } else {
        for i in osm_beatmap::catch::judge::auto_inputs(s.catch_objects(), mods, width, 0) {
            s.push(i)
        }
    }
    let cs = bm.difficulty.get("CircleSize").copied().unwrap_or(5.0);
    let mut scene = Scene::from_judged(&bm, mods, s.snapshot(&bm, true));
    scene.set_catch(Some(CatchScene::new(
        s.catch_objects(),
        CatchSprites::load(&skin, &ini),
        &colours,
        osm_beatmap::difficulty::cs_scale(cs, mods),
        mods,
        width,
    )));
    let rate = osm_beatmap::score::to_rate(1.0, mods);
    let mut f = (t - 4000).max(s.t_start);
    let mut cv = None;
    while f <= t {
        s.advance_to(f + 1);
        scene.update(s.snapshot(&bm, true));
        scene.clock = Some((GameClock::song_rate(mods), f as f64 / rate));
        let ticks = s.failed().map_or(0.0, |x| {
            ((f - x).max(0) as f32 / (1000.0 / 60.0)).min(143.0)
        });
        cv = Some(scene.draw_skinned_failing(f, w, h, &sprites, ticks));
        f += if f == t { 1 } else { 16.min(t - f).max(1) };
    }
    eprintln!("failed at {:?}", s.failed());
    std::fs::write(&a[2], osm_render::to_ppm(&cv.unwrap().raster(), w, h)).unwrap();
}
