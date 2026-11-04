// dev aid: render the main menu headless. usage: menu_shot <install> <w> <h> <out.ppm> [ms]
use osm_assets::{Resources, SkinLookup};
use osm_render::{menu::{Audio, Menu, MenuSprites}, skinned::Sprites};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let inst = std::path::Path::new(&a[0]);
    let (w, h): (usize, usize) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let res: Vec<Resources> = ["osu!gameplay.dll", "osu!ui.dll"].iter().map(|d| Resources::open(inst.join(d)).unwrap()).collect();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &b, hires: true };
    let sprites = Sprites::load(&skin).unwrap();
    let ms: f64 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(1000.0);
    let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
    let audio = Audio { track: None, song_ms: 0.0, playing: false, level: 1.0 };
    let mut t = 0.0;
    while t < ms { m.update(t, (40.0, 40.0), 0, &[], (w, h), &audio, false); t += 16.0 }
    let cv = m.draw(t, (w, h), &sprites);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for p in cv.raster() { out.extend([(p >> 16) as u8, (p >> 8) as u8, p as u8]) }
    std::fs::write(&a[3], out).unwrap();
}
