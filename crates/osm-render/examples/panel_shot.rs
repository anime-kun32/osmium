// dev aid: the osu!direct downloads panel with three downloads (one at 45 %), shown, after 500 ms. usage: panel_shot <w> <h> <out.ppm>
use osm_assets::Resources;
use osm_render::downloads::{In, Item, Panel, Status};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[0].parse().unwrap(), a[1].parse().unwrap());
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let mut p = Panel::new(&b);
    let items = [Item { id: 1, title: "- new beginnings".into(), status: Status::Downloading, progress: Some(0.453) },
        Item { id: 2, title: "- My Love".into(), status: Status::Starting, progress: None }, Item { id: 3, title: "- Emerald Galaxy".into(), status: Status::Waiting, progress: None }];
    let mut t = 0.0;
    while t < 500.0 { p.update(t, &In { items: &items, mouse: (w as f32 * 0.5, h as f32 * 0.5), pressed: false, wheel: 0.0, size: (w, h), in_direct: false, responding: false, playing: false, quiet: false }); t += 16.6 }
    let mut cv = osm_render::draw::Canvas::new(w, h, 0x406080);
    p.draw(&mut cv, t, false, false);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() { out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8]) }
    std::fs::write(&a[2], out).unwrap();
}
