// dev aid: render the main menu headless. usage: menu_shot <install (unused: assets are built in)> <w> <h> <out.ppm> [ms]
use osm_assets::{Resources, SkinLookup};
use osm_render::{menu::{Audio, Menu, MenuSprites}, skinned::Sprites};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup { beatmap_dir: None, skin_dir: std::env::var_os("OSM_SKIN").map(Into::into), builtin: &b, hires: h >= 800 };
    let sprites = Sprites::load(&skin).unwrap();
    let ms: f64 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(1000.0);
    let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
    // OSM_INTRO=1: the startup welcome sequence from 0 ms
    if std::env::var_os("OSM_INTRO").is_some() { m.start_intro(0.0) }
    // OSM_SNOW=1: MenuSnow on
    m.snow_on = std::env::var_os("OSM_SNOW").is_some();
    let audio = Audio { track: None, song_ms: 0.0, playing: false, level: 1.0 };
    let mut t = 0.0;
    while t < ms { m.update(t, (40.0, 40.0), 0, &[], (w, h), &audio, false); t += 16.0 }
    let cv = m.draw(t, (w, h), &sprites);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for p in cv.raster() { out.extend([(p >> 16) as u8, (p >> 8) as u8, p as u8]) }
    std::fs::write(&a[3], out).unwrap();
}
