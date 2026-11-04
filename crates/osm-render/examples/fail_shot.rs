// dev aid: a frame of the fail animation, headless. usage: fail_shot <install> <map.osu> <song ms> <ticks> <out.ppm> [w h] [menu]
// (perfect-play results; `ticks` 60 Hz fail ticks into the animation (0: no fail); `menu`: the fail menu 1 s after it opened, ↓ pressed;
// OSM_BLOOM=<display hp>: the Shaders low-HP pass as at that shown HP; OSM_COMBO_BURST: the ComboBurst option on, burst times printed)
use osm_assets::{Resources, SkinLookup};
use osm_render::{pause::Pause, Scene};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let inst = std::path::Path::new(&a[0]);
    let res: Vec<Resources> = ["osu!gameplay.dll", "osu!ui.dll"].iter().map(|d| Resources::open(inst.join(d)).unwrap()).collect();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &b, hires: true };
    let sprites = osm_render::skinned::Sprites::load(&skin).unwrap();
    let bm = osm_beatmap::parse(&String::from_utf8_lossy(&std::fs::read(&a[1]).unwrap()));
    let (t, ticks): (i32, f32) = (a[2].parse().unwrap(), a[3].parse().unwrap());
    let (w, h): (usize, usize) = (a.get(5).map_or(1280, |v| v.parse().unwrap()), a.get(6).map_or(720, |v| v.parse().unwrap()));
    let mut scene = Scene::new(&bm, 0);
    scene.combo_burst = std::env::var_os("OSM_COMBO_BURST").is_some();
    if scene.combo_burst { eprintln!("combo bursts: {:?} (max combo {:?}, last {:?})", scene.combo_bursts(), scene.judged().events.iter().map(|e| e.combo).max(), scene.judged().events.last()) }
    let mut cv = scene.draw_skinned_failing(t, w, h, &sprites, ticks);
    if let Some(hp) = std::env::var("OSM_BLOOM").ok().and_then(|v| v.parse::<f32>().ok()) {
        let mag = if ticks > 0.0 { 0.006 * 300.0 * ticks / 44100.0 } else { 0.0001 };
        cv.cmds.push(osm_render::draw::Cmd::Bloom { mag, alpha: 1.0, redtint: ((40.0 - hp) / 160.0).max(0.0), additive: false });
    }
    if a.get(7).is_some() {
        let mut p = Pause::new(&skin);
        p.fail(0.0);
        p.update(100.0, (0.0, 0.0), false, &['d'], (w, h), true);
        if let Some(c) = cv.cursor { cv.cmds.truncate(c) }
        p.draw(&mut cv, 1000.0);
    }
    std::fs::write(&a[4], osm_render::to_ppm(&cv.raster(), w, h)).unwrap();
}
