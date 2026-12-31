// dev aid: render the options panel headless in a language (downloads `Localisation/<lang>.txt` into the install if missing), 1 s after it opened.
// usage: options_shot <install> <w> <h> <out.ppm> [lang]  (OSM_LOGIN_ONLY=1: the sign-in panel shown after the intro;
// OSM_SEARCH=<text>: typed into the search box; OSM_NXUI=1: NXUI on, over stripes to show its blur; OSM_AT, OSM_WHEEL below)
use osm_assets::{Resources, SkinLookup};
use osm_render::{
    draw::Canvas,
    options::{In, Options},
};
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
    let mut o = Options::new(inst, &skin, &b);
    if std::env::var_os("OSM_NXUI").is_some() {
        osm_render::extras::nxui::set(true)
    }
    o.cfg
        .set("Language", a.get(4).cloned().unwrap_or("en".into()));
    let i = In {
        mouse: (-1e4, -1e4),
        left: false,
        wheel: 0.0,
        edits: &[],
        escape: false,
        left_key: false,
        right_key: false,
    };
    // wait for a download
    let gen = o.lang_gen;
    for _ in 0..300 {
        o.update(0.0, &i, (w, h));
        if o.lang_gen != gen {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100))
    }
    if std::env::var_os("OSM_LOGIN_ONLY").is_some() {
        o.open_login(0.0)
    } else {
        o.set_open(true, 0.0)
    }
    let mut t = 0.0;
    let typed = std::env::var("OSM_SEARCH")
        .ok()
        .map(|s| vec![osm_render::text_edit::Edit::typed(&s)])
        .unwrap_or_default();
    // OSM_AT=<ms>: the moment shown (1000 by default); OSM_WHEEL=<notches>: scrolled over the column at 400 ms
    let at: f64 = std::env::var("OSM_AT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1000.0);
    let wheel: f32 = std::env::var("OSM_WHEEL")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);
    let mouse = if wheel != 0.0 {
        (h as f32 * 0.5, h as f32 * 0.5)
    } else {
        i.mouse
    };
    // OSM_COLLAPSE=<ms>: the mouse leaves the (widened) sidebar for the screen's right side then
    let collapse: f64 = std::env::var("OSM_COLLAPSE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(f64::MAX);
    // OSM_CLOSE=<ms>: closed again then
    let mut close: f64 = std::env::var("OSM_CLOSE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(f64::MAX);
    while t <= at {
        if t >= close {
            o.set_open(false, t);
            close = f64::MAX
        }
        let mouse = if t >= collapse {
            (w as f32 * 0.9, h as f32 * 0.5)
        } else {
            mouse
        };
        o.update(
            t,
            &In {
                edits: if t == 0.0 { &typed } else { &[] },
                mouse,
                wheel: if t == 400.0 { wheel } else { 0.0 },
                ..i
            },
            (w, h),
        );
        t += 16.0
    }
    let mut cv = Canvas::new(w, h, 0x406080);
    if std::env::var_os("OSM_NXUI").is_some() {
        o.cfg.set("VolumeMusic", "50".into());
        // the screen's background image: stripes; a white box is what the screen draws over it
        let rgba = (0..w * h)
            .flat_map(|i| {
                if i % w % 40 < 20 {
                    [255, 200, 60, 255]
                } else {
                    [64, 96, 128, 255]
                }
            })
            .collect();
        let img = std::sync::Arc::new(osm_assets::Image {
            w: w as u32,
            h: h as u32,
            rgba,
        });
        cv.cmds.push(osm_render::draw::Cmd::Sprite {
            img: img.clone(),
            cx: w as f32 / 2.0,
            cy: h as f32 / 2.0,
            w: w as f32,
            h: h as f32,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0; 3],
            alpha: 1.0,
            additive: false,
        });
        cv.backdrop = Some(img);
        cv.rect(
            w as f32 * 0.45,
            h as f32 * 0.35,
            w as f32 * 0.2,
            h as f32 * 0.3,
            [255.0; 3],
            1.0,
            false,
        );
    }
    o.draw(&mut cv, t);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    // OSM_GPU=1: drawn by the GL backend (needs `--features window` and a display) instead of the software rasteriser
    #[cfg(feature = "window")]
    let px = if std::env::var_os("OSM_GPU").is_some() {
        osm_render::window::Window::new("options_shot", w, h, false, true, false, &b)
            .expect("window")
            .capture(&cv)
    } else {
        cv.raster()
    };
    #[cfg(not(feature = "window"))]
    let px = cv.raster();
    for px in px {
        out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8])
    }
    std::fs::write(&a[3], out).unwrap();
}
