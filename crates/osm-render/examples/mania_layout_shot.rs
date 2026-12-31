// dev aid: the osu!mania layout dialog headless after binding `n` keys (pressed as A, B, C...). usage: mania_layout_shot <install> <w> <h> <out.ppm> [n]
// (works on a copy of the install's cfg in memory; the skin is the default one, so nothing is written)
use osm_assets::{Resources, SkinLookup};
use osm_render::{
    draw::Canvas,
    mania_layout::{In, ManiaLayout},
    options::Options,
};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let inst = std::path::Path::new(&a[0]);
    let (w, h): (usize, usize) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: &b,
        hires: h >= 800,
    };
    let mut o = Options::new(inst, &skin, &b);
    let mut ml = ManiaLayout::new(&skin, &b);
    ml.show(0.0, &mut o, None, (w, h));
    let n: usize = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(2);
    const KEYS: [&str; 6] = ["A", "B", "C", "D", "E", "F"];
    let mut t = 0.0;
    for k in 0..n {
        t += 400.0;
        ml.update(
            t,
            &In {
                mouse: (0.0, 0.0),
                left: false,
                key: Some(KEYS[k % 6]),
            },
            (w, h),
            &mut o,
        );
    }
    while t < 3000.0 {
        t += 16.0;
        ml.update(
            t,
            &In {
                mouse: (0.0, 0.0),
                left: false,
                key: None,
            },
            (w, h),
            &mut o,
        );
    }
    let mut cv = Canvas::new(w, h, 0x406080);
    ml.draw(&mut cv, t);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() {
        out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8])
    }
    std::fs::write(&a[3], out).unwrap();
}
