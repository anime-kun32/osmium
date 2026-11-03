// dev aid: render the mod selection headless with some mods on (OSU_MODS-style bitmask, default HD|HR|DT), 1.5 s after it opened.
// usage: modselect_shot <install> <w> <h> <out.ppm> [mods]
use osu_assets::{Resources, SkinLookup};
use osu_render::{draw::Canvas, modselect::*, options::Options};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let inst = std::path::Path::new(&a[0]);
    let (w, h): (usize, usize) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let res: Vec<Resources> = ["osu!gameplay.dll", "osu!ui.dll"].iter().map(|d| Resources::open(inst.join(d)).unwrap()).collect();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &b, hires: true };
    let o = Options::new(inst, &skin, &b);
    let mut ms = ModSelect::new(&skin, &b);
    let mut mods = a.get(4).and_then(|m| m.parse().ok()).unwrap_or(HD | HR | DT);
    ms.show(0.0, &mut mods, 0, o.l("ModSelection_Title"));
    let mut t = 0.0;
    while t <= 1500.0 {
        ms.update(t, &In { mouse: (0.0, 0.0), buttons: 0, key: None, shift: false }, (w, h), &o.binds, &mut mods);
        t += 16.0;
    }
    let mut cv = Canvas::new(w, h, 0x406080);
    ms.draw(&mut cv, t, o.strings(), mods);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() { out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8]) }
    std::fs::write(&a[3], out).unwrap();
}
