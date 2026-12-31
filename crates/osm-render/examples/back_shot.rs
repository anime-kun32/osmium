// dev aid: render the back button headless. usage: back_shot <install (unused: assets are built in)> <h> <out.png-prefix>
use osm_assets::{Resources, SkinLookup};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let h: usize = a[1].parse().unwrap();
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: std::env::var_os("OSM_SKIN").map(Into::into),
        builtin: &b,
        hires: true,
    };
    for (name, m) in [("nohover", (300.0, 100.0)), ("hover", (20.0, 470.0))] {
        let mut btn = osm_render::back::BackButton::new(&skin, &b, false);
        btn.update(0.0, m, false, None, &mut vec![]);
        let mut cv = osm_render::draw::Canvas::new(h * 4 / 3, h, 0);
        btn.draw(&mut cv, 5000.0, 1.0);
        let (w, px) = (cv.w, cv.raster());
        let mut out = format!("P6 {w} {h} 255\n").into_bytes();
        for p in px {
            out.extend([(p >> 16) as u8, (p >> 8) as u8, p as u8])
        }
        std::fs::write(format!("{}-{name}.ppm", a[2]), out).unwrap();
    }
}
