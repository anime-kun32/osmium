// dev aid: render the osu!direct screen headless after `ms` of frames, with `typed` typed at 100 ms and the status list opened at 300 ms
// when `open` is 1. usage: direct_shot <w> <h> <ms> <typed> <open> <out.ppm>
use osm_assets::{Resources, SkinLookup};
use osm_render::direct::{Direct, In};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[0].parse().unwrap(), a[1].parse().unwrap());
    let (end, open): (f64, bool) = (a[2].parse().unwrap(), a[4] == "1");
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &b, hires: true };
    let loc: std::collections::HashMap<String, String> = osm_assets::loc::english().into_iter().collect();
    let bg = b.iter().find_map(|r| r.image_any("menu-background-4")).map(|i| (std::sync::Arc::new(i), 0.0));
    let mut d = Direct::new(&skin, &b, |k| loc.get(k).cloned().unwrap_or_else(|| k.into()), bg, 0.0);
    let sprites = osm_render::skinned::Sprites::load(&skin).unwrap();
    let r = h as f32 / 480.0;
    let mut t = 0.0;
    while t < end {
        let typed = if (100.0..116.6).contains(&t) { a[3].as_str() } else { "" };
        let buttons = if open && (300.0..316.6).contains(&t) { 1 } else { 0 };
        let mouse = if open { (60.0 * r, 60.0 * r + 30.0 * r * (t > 400.0) as i32 as f32) } else { (w as f32 * 0.7, h as f32 * 0.6) };
        d.update(t, &In { mouse, buttons, typed, backspace: 0, enter: false, escape: false, taken: false }, (w, h));
        t += 16.6;
    }
    let cv = d.draw(t, (w, h), &sprites);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() { out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8]) }
    std::fs::write(&a[5], out).unwrap();
}
