// dev aid: render the volume overlay headless. usage: volume_shot <w> <h> <out.ppm> <master %> [ms]
use osm_assets::{Resources, SkinLookup};
use osm_render::volume::{In, Mode, Volume};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[0].parse().unwrap(), a[1].parse().unwrap());
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: &b,
        hires: true,
    };
    osm_audio::VOLUME[osm_audio::MASTER]
        .store(a[3].parse().unwrap(), std::sync::atomic::Ordering::Relaxed);
    let mut v = Volume::new(&skin, &b);
    let ms: f64 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(800.0);
    // Alt + one wheel notch shows the overlay (no volume change: the first step only shows it)
    v.update(
        0.0,
        Mode::Menu,
        &In {
            wheel: 1.0,
            alt: true,
            size: (w, h),
            ..Default::default()
        },
    );
    let mut t = 16.0;
    while t < ms {
        v.update(
            t,
            Mode::Menu,
            &In {
                size: (w, h),
                ..Default::default()
            },
        );
        t += 16.0
    }
    let mut cv = osm_render::draw::Canvas::new(w, h, 0x00303030);
    v.draw(&mut cv, t);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for p in cv.raster() {
        out.extend([(p >> 16) as u8, (p >> 8) as u8, p as u8])
    }
    std::fs::write(&a[2], out).unwrap();
}
