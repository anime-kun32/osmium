// dev aid: the offset wizard headless, 120 BPM, after `ms` of music. usage: wizard_shot <w> <h> <out.ppm> [ms]
use osm_assets::{Resources, SkinLookup};
use osm_render::{
    offset_wizard::{In, OffsetWizard},
    skinned::Sprites,
};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[0].parse().unwrap(), a[1].parse().unwrap());
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: &b,
        hires: h >= 800,
    };
    let sprites = Sprites::load(&skin).unwrap();
    let loc: std::collections::HashMap<String, String> =
        osm_assets::loc::english().into_iter().collect();
    let bg =
        osm_render::menu::MenuSprites::builtin_bg(&b, 1).map(|i| (std::sync::Arc::new(i), 0.4));
    let mut wz = OffsetWizard::new(
        &skin,
        &b,
        move |k| loc.get(k).cloned().unwrap_or_else(|| k.to_string()),
        bg,
    );
    wz.offset_text = "-12".into();
    let ms: f64 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(5000.0);
    let mut t = 0.0;
    while t < ms {
        let i = In {
            mouse: (w as f32 / 2.0, h as f32 / 2.0),
            held: 0,
            press: false,
            release: false,
            wheel: 0.0,
            up: 0,
            down: 0,
            shift: false,
            escape: false,
            sync: Some((t, 500.0)),
        };
        wz.update(t, &i, (w, h), None);
        t += 16.0;
    }
    let cv = wz.draw(t, (w, h), &sprites);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for p in cv.raster() {
        out.extend([(p >> 16) as u8, (p >> 8) as u8, p as u8])
    }
    std::fs::write(&a[2], out).unwrap();
}
