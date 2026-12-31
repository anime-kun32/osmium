// dev aid: song select with the mode menu open and the second row (osu!taiko) hovered, 600 ms after the click.
// usage: modepicker_shot <install> <w> <h> <out.ppm> [pick]   (pick: click the hovered row instead, and render 400 ms later)
use osm_assets::Resources;
use osm_render::select::{scan, SongSelect};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let inst = std::path::PathBuf::from(&a[0]);
    let (w, h): (usize, usize) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = osm_assets::SkinLookup {
        beatmap_dir: None,
        skin_dir: std::env::var_os("OSM_SKIN").map(Into::into),
        builtin: &b,
        hires: true,
    };
    let sprites = osm_render::skinned::Sprites::load(&skin).unwrap();
    let mut s = SongSelect::new(scan(&inst, "Title"), &skin, &b, 0).unwrap();
    s.enter(0.0, None, false);
    let r = h as f32 / 480.0;
    let vx = if w as f32 / r > 640.0 { 140.0 } else { 120.0 };
    let (btn, row) = (((vx + 20.0) * r, 465.0 * r), ((vx + 140.0) * r, 304.0 * r));
    let mut t = 0.0;
    let step = |s: &mut SongSelect, m: (f32, f32), b: i32, t: &mut f64| {
        *t += 16.6;
        s.update(*t, m, b, 0.0, &[], (w, h), false)
    };
    for _ in 0..30 {
        step(&mut s, btn, 0, &mut t);
    }
    step(&mut s, btn, 1, &mut t);
    step(&mut s, btn, 0, &mut t);
    let pick = a.get(4).is_some_and(|x| x == "pick");
    for _ in 0..36 {
        step(&mut s, row, 0, &mut t);
    }
    if pick {
        println!("{:?}", step(&mut s, row, 1, &mut t).1);
        for _ in 0..24 {
            step(&mut s, row, 0, &mut t);
        }
        println!("mode {}", s.play_mode);
    }
    let cv = s.draw(t, (w, h), &sprites);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() {
        out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8])
    }
    std::fs::write(&a[3], out).unwrap();
}
