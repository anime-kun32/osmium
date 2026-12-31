// dev aid: render the skip button headless over a grey field, 1 s after the play started. usage: skip_shot <install (unused: assets are built in)> <w> <h> <out.ppm>
use osm_assets::{Resources, SkinLookup};
use osm_render::{draw::Canvas, skip::Skip};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: std::env::var_os("OSM_SKIN").map(Into::into),
        builtin: &b,
        hires: true,
    };
    let mut s = Skip::new(10000, 0.0);
    s.set_frames(osm_render::skip::load_frames(&skin), None);
    let mut cv = Canvas::new(w, h, 0x406080);
    cv.rect(0.0, 0.0, w as f32 / 2.0, h as f32, [200.0; 3], 1.0, false);
    s.draw(&mut cv, 1000.0);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() {
        out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8])
    }
    std::fs::write(&a[3], out).unwrap();
}
