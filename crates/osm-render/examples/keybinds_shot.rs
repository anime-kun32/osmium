// dev aid: render the key bindings dialog headless, a row hovered (and optionally waiting for a key).
// usage: keybinds_shot <install> <w> <h> <out.ppm> [wait]
use osm_assets::{Resources, SkinLookup};
use osm_render::{draw::Canvas, keybinds::*, options::Options};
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
        hires: true,
    };
    let mut o = Options::new(inst, &skin, &b);
    let mut k = KeyBindings::new(&skin, &b);
    k.show(0.0);
    let r = h as f32 / 480.0;
    // mouse on the "Right Click" row (row 3 at y 30 + 2·17)
    let m = ((w as f32 / r / 2.0 - 100.0) * r, (30.0 + 2.5 * 17.0) * r);
    let mut t = 0.0;
    let step = |k: &mut KeyBindings, o: &mut Options, t: f64, left: bool| {
        k.update(
            t,
            &In {
                mouse: m,
                left,
                wheel: 0.0,
                key: None,
            },
            (w, h),
            o,
        );
    };
    while t <= 1000.0 {
        step(&mut k, &mut o, t, false);
        t += 16.0
    }
    if a.get(4).is_some() {
        step(&mut k, &mut o, t, true);
        t += 16.0;
        step(&mut k, &mut o, t, false);
        t += 300.0;
        step(&mut k, &mut o, t, false)
    }
    let mut cv = Canvas::new(w, h, 0x406080);
    k.draw(&mut cv, t, &o);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() {
        out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8])
    }
    std::fs::write(&a[3], out).unwrap();
}
