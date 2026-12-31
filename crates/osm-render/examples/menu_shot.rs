// dev aid: render the main menu headless. usage: menu_shot <install (unused: assets are built in)> <w> <h> <out.ppm> [ms] (OSM_CLICK_AT below)
use osm_assets::{Resources, SkinLookup};
use osm_render::{
    menu::{Audio, Menu, MenuSprites},
    skinned::Sprites,
};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    // OSM_ADDONS=<dir>: the add-ons in it and the built-in ones (OSM_ADDONS_OFF=<id,...>: without these)
    if let Some(d) = std::env::var_os("OSM_ADDONS") {
        let off = std::env::var("OSM_ADDONS_OFF").unwrap_or_default();
        osm_render::extras::addons::load(d.as_ref(), &|k| {
            k.strip_prefix("Addon.")
                .filter(|k| !k.contains('.'))
                .map(|k| {
                    if off.split(',').any(|o| o == k) {
                        "0"
                    } else {
                        "1"
                    }
                    .into()
                })
        });
    }
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: std::env::var_os("OSM_SKIN").map(Into::into),
        builtin: &b,
        hires: h >= 800,
    };
    let sprites = Sprites::load(&skin).unwrap();
    // OSM_NXUI=1: NXUI on
    if std::env::var_os("OSM_NXUI").is_some() {
        osm_render::extras::nxui::set(true)
    }
    let ms: f64 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(1000.0);
    // OSM_ME=name,pp,acc,rank,total score: a signed-in user for the panel (OSM_PRIVILEGES=<bits>: 2 the bat, 4 the supporter heart)
    if let Ok(v) = std::env::var("OSM_ME") {
        let f: Vec<&str> = v.split(',').collect();
        let stats = osm_render::bancho::Stats {
            pp: f[1].parse().unwrap(),
            accuracy: f[2].parse().unwrap(),
            rank: f[3].parse().unwrap(),
            total_score: f[4].parse().unwrap(),
            ranked_score: 1,
            ..Default::default()
        };
        osm_render::bancho::update_me(|m| {
            *m = Some(osm_render::bancho::Me {
                name: f[0].into(),
                stats: Some(stats),
                privileges: std::env::var("OSM_PRIVILEGES")
                    .ok()
                    .and_then(|p| p.parse().ok())
                    .unwrap_or(0),
                ..Default::default()
            })
        });
    }
    let mut m = Menu::new(MenuSprites::load(&skin, &b, 1).unwrap(), 0.0);
    // OSM_WELCOME=<Data/lazer dir>: with OSM_INTRO, lazer's Welcome intro
    m.welcome_intro = std::env::var_os("OSM_WELCOME")
        .and_then(|d| osm_render::extras::intro_welcome::Welcome::load(d.as_ref()));
    // OSM_INTRO=1: the startup welcome sequence from 0 ms
    // OSM_TRIANGLES=<Data/lazer dir>: with OSM_INTRO, lazer's Triangles intro (OSM_RELOADED=1: Triangles Reloaded)
    let mut text = [(
        osm_render::extras::intro_triangles::TEXT_KEY.to_string(),
        osm_render::extras::intro_triangles::TEXT.to_string(),
    )];
    osm_render::extras::addons::strings("en", &mut text);
    m.triangles = std::env::var_os("OSM_TRIANGLES").and_then(|d| {
        osm_render::extras::intro_triangles::Triangles::load(d.as_ref(), 1, false, &text[0].1)
    });
    if let Some(tr) = &mut m.triangles {
        tr.reloaded = std::env::var_os("OSM_RELOADED")
            .and_then(|_| osm_render::extras::intro_triangles::Reloaded::new(&b))
    }
    if std::env::var_os("OSM_INTRO").is_some() {
        m.start_intro(0.0)
    }
    // OSM_SNOW=1: MenuSnow on
    m.snow_on = std::env::var_os("OSM_SNOW").is_some();
    let audio = Audio {
        track: None,
        song_ms: 0.0,
        playing: false,
        level: 1.0,
    };
    // OSM_BANNER=<file.png>: an online menu image (a hi-res `@2x` one at half scale), loaded at 0 ms
    if let Some(img) =
        std::env::var_os("OSM_BANNER").and_then(|f| osm_assets::decode_any(&std::fs::read(f).ok()?))
    {
        m.banner_in(
            std::sync::Arc::new(img),
            if h >= 800 { 0.5 } else { 1.0 },
            None,
            0.0,
        )
    }
    let mut t = 0.0;
    // OSM_CLICK_AT=<ms>: the cookie clicked (a frame's press at the screen's centre) then
    let click: f64 = std::env::var("OSM_CLICK_AT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(f64::INFINITY);
    while t < ms {
        let press = t >= click && t < click + 16.0;
        let at = if t >= click {
            (w as f32 / 2.0, h as f32 / 2.0)
        } else {
            (40.0, 40.0)
        };
        m.update(t, at, press as i32, &[], (w, h), &audio, false);
        t += 16.0
    }
    let mut cv = m.draw(t, (w, h), &sprites);
    // (the game draws this over its overlays)
    if let (Some(_), Some(ms)) = (std::env::var_os("OSM_RELOADED"), m.reveal_since(t)) {
        use osm_render::extras::intro_triangles::{draw_splash, splash};
        draw_splash(&mut cv, &std::sync::Arc::new(splash((w, h))), ms);
    }
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for p in cv.raster() {
        out.extend([(p >> 16) as u8, (p >> 8) as u8, p as u8])
    }
    std::fs::write(&a[3], out).unwrap();
}
