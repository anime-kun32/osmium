// dev aid: a frame of the fail animation, headless. usage: fail_shot <install> <map.osu> <song ms> <ticks> <out.ppm> [w h] [menu]
// (perfect-play results; `ticks` 60 Hz fail ticks into the animation; `menu`: the fail menu 1 s after it opened, ↓ pressed)
use osu_assets::{Resources, SkinLookup};
use osu_render::{pause::Pause, Scene};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let inst = std::path::Path::new(&a[0]);
    let res: Vec<Resources> = ["osu!gameplay.dll", "osu!ui.dll"].iter().map(|d| Resources::open(inst.join(d)).unwrap()).collect();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &b, hires: true };
    let sprites = osu_render::skinned::Sprites::load(&skin).unwrap();
    let bm = osu_beatmap::parse(&String::from_utf8_lossy(&std::fs::read(&a[1]).unwrap()));
    let (t, ticks): (i32, u32) = (a[2].parse().unwrap(), a[3].parse().unwrap());
    let (w, h): (usize, usize) = (a.get(5).map_or(1280, |v| v.parse().unwrap()), a.get(6).map_or(720, |v| v.parse().unwrap()));
    let mut cv = Scene::new(&bm, 0).draw_skinned_failing(t, w, h, &sprites, ticks);
    if a.get(7).is_some() {
        let mut p = Pause::new(&skin);
        p.fail(0.0);
        p.update(100.0, (0.0, 0.0), false, &['d'], (w, h), true);
        if let Some(c) = cv.cursor { cv.cmds.truncate(c) }
        p.draw(&mut cv, 1000.0);
    }
    std::fs::write(&a[4], osu_render::to_ppm(&cv.raster(), w, h)).unwrap();
}
