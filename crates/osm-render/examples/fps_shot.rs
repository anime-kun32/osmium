// dev aid: render the FPS counter headless after `secs` s of `dt` ms frames (the last 3 before 0.5 s from the end slow) at target `rate`.
// usage: fps_shot <install> <w> <h> <dt> <rate> <secs> <out.ppm>
use osm_assets::{Resources, SkinLookup};
use osm_render::{draw::Canvas, fps::Fps};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let (dt, rate): (f64, f64) = (a[3].parse().unwrap(), a[4].parse().unwrap());
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let mut f = Fps::new(&SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: &b,
        hires: true,
    });
    let end = a[5].parse::<f64>().unwrap() * 1000.0;
    let (mut t, mut slow) = (0.0, 0);
    while t < end {
        t += if t >= end - 500.0 && slow < 3 {
            slow += 1;
            40.0
        } else {
            dt
        };
        f.frame(t, rate, 60.0, false, true)
    }
    let mut cv = Canvas::new(w, h, 0x406080);
    f.draw(&mut cv, t);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() {
        out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8])
    }
    std::fs::write(&a[6], out).unwrap();
}
