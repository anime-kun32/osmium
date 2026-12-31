// dev aid: render the mod selection headless with some mods on (OSM_MODS-style bitmask, default HD|HR|DT), 1.5 s after it opened.
// usage: modselect_shot <install> <w> <h> <out.ppm> [mods]  (OSM_NXUI=1: NXUI on, over stripes; OSM_AT=<ms>: the moment shown)
use osm_assets::{Resources, SkinLookup};
use osm_render::{draw::Canvas, modselect::*, options::Options};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let inst = std::path::Path::new(&a[0]);
    let (w, h): (usize, usize) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: std::env::var_os("OSM_SKIN").map(Into::into),
        builtin: &b,
        hires: true,
    };
    let o = Options::new(inst, &skin, &b);
    let nxui = std::env::var_os("OSM_NXUI").is_some();
    if nxui {
        osm_render::extras::nxui::set(true)
    }
    let at: f64 = std::env::var("OSM_AT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1500.0);
    let mut ms = ModSelect::new(&skin, &b);
    // OSM_RATE=<speed>: the speed slider, at that speed
    ms.rates = std::env::var("OSM_RATE")
        .ok()
        .and_then(|v| v.parse().ok())
        .map(|v| (v, v));
    if let Some((dt, ht)) = ms.rates {
        osm_beatmap::score::set_rates(dt, ht)
    }
    let mut mods = a
        .get(4)
        .and_then(|m| m.parse().ok())
        .unwrap_or(HD | HR | DT);
    ms.show(0.0, &mut mods, 0, o.l("ModSelection_Title"));
    let mut t = 0.0;
    while t <= at {
        ms.update(
            t,
            &In {
                mouse: (0.0, 0.0),
                buttons: 0,
                key: None,
                shift: false,
            },
            (w, h),
            &o.binds,
            &mut mods,
        );
        t += 16.0;
    }
    let mut cv = Canvas::new(w, h, 0x406080);
    if nxui {
        for x in (0..w).step_by(40) {
            cv.rect(
                x as f32,
                0.0,
                x as f32 + 20.0,
                h as f32,
                [255.0, 200.0, 60.0],
                1.0,
                false,
            )
        }
    }
    ms.draw(&mut cv, t, o.strings(), mods);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() {
        out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8])
    }
    std::fs::write(&a[3], out).unwrap();
}
