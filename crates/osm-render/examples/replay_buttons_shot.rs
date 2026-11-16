// dev aid: the replay buttons headless. usage: replay_buttons_shot <w> <h> <out.ppm> (OSM_MOUSE=x,y hovers)
use osm_assets::{Resources, SkinLookup};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[0].parse().unwrap(), a[1].parse().unwrap());
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &b, hires: true };
    let mut o = osm_render::replay_overlay::ReplayOverlay::new(&skin, &b, Some("osu!"), "xi - FREEDOM DiVE [Asteroid]", true, true, 0.0);
    o.push_down(0.0);
    let mouse = std::env::var("OSM_MOUSE").ok().and_then(|m| { let (x, y) = m.split_once(',')?; Some((x.parse().ok()?, y.parse().ok()?)) });
    o.update(5000.0, mouse, false, (w, h), false);
    let mut cv = osm_render::draw::Canvas::new(w, h, 0x404040);
    o.draw(&mut cv, 5200.0, 1.0, false);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for p in cv.raster() { out.extend([(p >> 16) as u8, (p >> 8) as u8, p as u8]) }
    std::fs::write(&a[2], out).unwrap();
}
