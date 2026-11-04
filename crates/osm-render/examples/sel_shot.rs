// dev aid: render song select headless. usage: sel_shot <install> <w> <h> <out.ppm> [set index] [ms] [search] [next at] (OSM_MODS: mods shown)
use osm_assets::{Resources, SkinLookup};
use osm_render::{select::{scan, SongSelect}, skinned::Sprites};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let inst = std::path::Path::new(&a[0]);
    let (w, h): (usize, usize) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let res: Vec<Resources> = ["osu!gameplay.dll", "osu!ui.dll"].iter().map(|d| Resources::open(inst.join(d)).unwrap()).collect();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &b, hires: true };
    let sprites = Sprites::load(&skin).unwrap();
    let start = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(0);
    let ms: f64 = a.get(5).and_then(|s| s.parse().ok()).unwrap_or(3000.0);
    let mut s = SongSelect::new(scan(inst, "Title"), &skin, &b, start).unwrap();
    s.mods = std::env::var("OSM_MODS").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    s.loc = osm_assets::loc::english(&inst.join("osu!.exe")).unwrap_or_default().into_iter().collect();
    // optional search text typed at 500 ms
    let search = a.get(6).cloned().unwrap_or_default();
    // optional: press → (next set) at this ms (OSM_SEL_KEY=F2: Random instead)
    let next_at: f64 = a.get(7).and_then(|s| s.parse().ok()).unwrap_or(-1.0);
    let key = if std::env::var("OSM_SEL_KEY").as_deref() == Ok("F2") { '\u{F002}' } else { 'r' };
    let mut t = 0.0;
    // draw every frame: thumbnails load after 500 ms on screen; the background decodes on a thread, so give it time before the shot
    while t < ms { if t == 496.0 { s.search_input(t, &search, false) } s.update(t, (w as f32 / 2.0, h as f32 / 2.0), 0, 0.0, if t == next_at { std::slice::from_ref(&key) } else { &[] }, (w, h), false); s.draw(t, (w, h), &sprites); t += 16.0 }
    std::thread::sleep(std::time::Duration::from_millis(500));
    s.draw(t, (w, h), &sprites);
    let cv = s.draw(t, (w, h), &sprites);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for p in cv.raster() { out.extend([(p >> 16) as u8, (p >> 8) as u8, p as u8]) }
    std::fs::write(&a[3], out).unwrap();
}
