// dev aid: render the pause menu headless over a grey field. usage: pause_shot <install> <w> <h> <out.ppm> [resume]
// (paused 1 s, ↓ pressed, mouse on Retry; `resume`: Continue picked, 500 ms into the resume-cursor wait)
use osm_assets::{Resources, SkinLookup};
use osm_render::{draw::Canvas, pause::Pause};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let inst = std::path::Path::new(&a[0]);
    let (w, h): (usize, usize) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let res: Vec<Resources> = ["osu!gameplay.dll", "osu!ui.dll"].iter().map(|d| Resources::open(inst.join(d)).unwrap()).collect();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &b, hires: true };
    let mut p = Pause::new(&skin);
    let retry = (w as f32 / 2.0, h as f32 / 2.0 + 10.0 * h as f32 / 480.0);
    p.pause(0.0, (w as f32 * 0.3, h as f32 * 0.6), (w, h));
    p.update(100.0, retry, false, &['d'], (w, h), true);
    let mut t = 100.0;
    while t < 1000.0 { p.update(t, retry, false, &[], (w, h), true); t += 16.0 }
    if a.get(4).is_some() { p.update(t, retry, false, &['\x1b'], (w, h), true); t += 500.0 }
    let mut cv = Canvas::new(w, h, 0x406080);
    cv.rect(0.0, 0.0, w as f32 / 2.0, h as f32, [200.0; 3], 1.0, false);
    p.draw(&mut cv, t);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() { out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8]) }
    std::fs::write(&a[3], out).unwrap();
}
