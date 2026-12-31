// dev aid: a frame of the fail animation, headless. usage: fail_shot <install (unused: assets are built in)> <map.osu> <song ms> <ticks> <out.ppm> [w h] [menu]
// (perfect-play results; `ticks` 60 Hz fail ticks into the animation (0: no fail); `menu`: the fail menu 1 s after it opened, ↓ pressed;
// OSM_BLOOM=<display hp>: the Shaders low-HP pass as at that shown HP; OSM_COMBO_BURST: the ComboBurst option on, burst times printed; OSM_FLASHLIGHT=<combo>: the Flashlight overlay;
// OSM_TARGET=<seed>: Target Practice's circles)
use osm_assets::{Resources, SkinLookup};
use osm_render::{pause::Pause, Scene};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: std::env::var_os("OSM_SKIN").map(Into::into),
        builtin: &b,
        hires: true,
    };
    let sprites = osm_render::skinned::Sprites::load(&skin).unwrap();
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&std::fs::read(&a[1]).unwrap()));
    let (t, ticks): (i32, f32) = (a[2].parse().unwrap(), a[3].parse().unwrap());
    let (w, h): (usize, usize) = (
        a.get(5).map_or(1280, |v| v.parse().unwrap()),
        a.get(6).map_or(720, |v| v.parse().unwrap()),
    );
    let target = std::env::var("OSM_TARGET")
        .ok()
        .and_then(|v| v.parse().ok());
    let bm = match target {
        Some(seed) => {
            osm_beatmap::target::generate(&bm, osm_render::modselect::TARGET, seed, h as u32)
        }
        None => bm,
    };
    let mut scene = Scene::new(
        &bm,
        if target.is_some() {
            osm_render::modselect::TARGET
        } else {
            0
        },
    );
    scene.combo_burst = std::env::var_os("OSM_COMBO_BURST").is_some();
    if scene.combo_burst {
        eprintln!(
            "combo bursts: {:?} (max combo {:?}, last {:?})",
            scene.combo_bursts(),
            scene.judged().events.iter().map(|e| e.combo).max(),
            scene.judged().events.last()
        )
    }
    // OSM_FLASHLIGHT=<combo>: the Flashlight overlay settled at the screen centre
    if let Some(combo) = std::env::var("OSM_FLASHLIGHT")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        let mut f = osm_render::flashlight::Flashlight::new((w as f32, h as f32));
        for _ in 0..200 {
            f.step(
                1000.0 / 60.0,
                (w as f32 / 2.0, h as f32 / 2.0),
                combo,
                false,
                false,
                false,
            )
        }
        scene.flashlight = Some(f);
    }
    let mut cv = scene.draw_skinned_failing(t, w, h, &sprites, ticks);
    if let Some(hp) = std::env::var("OSM_BLOOM")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
    {
        let mag = if ticks > 0.0 {
            0.006 * 300.0 * ticks / 44100.0
        } else {
            0.0001
        };
        cv.cmds.push(osm_render::draw::Cmd::Bloom {
            mag,
            alpha: 1.0,
            redtint: ((40.0 - hp) / 160.0).max(0.0),
            additive: false,
        });
    }
    if a.get(7).is_some() {
        let mut p = Pause::new(&skin);
        p.fail(0.0, "Press F1 to view replay", &[]);
        p.update(100.0, (0.0, 0.0), false, &['d'], (w, h), true, false);
        if let Some(c) = cv.cursor {
            cv.cmds.truncate(c)
        }
        p.draw(&mut cv, 1000.0);
    }
    std::fs::write(&a[4], osm_render::to_ppm(&cv.raster(), w, h)).unwrap();
}
