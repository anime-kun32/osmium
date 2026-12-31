// dev aid: render song select headless. usage: sel_shot <install> <w> <h> <out.ppm> [set index] [ms] [search] [next at] (OSM_MODS: mods shown;
// OSM_GROUP: cfg TreeSortMode; OSM_SEL_KEY: F2 = Random, SE = Shift+Enter (toggle the selected map's group), click = press at OSM_MOUSE=x,y)
use osm_assets::{Resources, SkinLookup};
use osm_render::{
    select::{scan, SongSelect},
    skinned::Sprites,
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
    }; // OSM_SKIN: a skin folder
    let sprites = Sprites::load(&skin).unwrap();
    let start = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(0);
    let ms: f64 = a.get(5).and_then(|s| s.parse().ok()).unwrap_or(3000.0);
    let mut s = SongSelect::new(scan(inst, "Title"), &skin, &b, start).unwrap();
    s.mods = std::env::var("OSM_MODS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    s.loc = osm_assets::loc::english().into_iter().collect();
    if let Ok(g) = std::env::var("OSM_GROUP") {
        s.group = g;
        s.enter(0.0, None, false)
    }
    let mouse = std::env::var("OSM_MOUSE")
        .ok()
        .and_then(|m| {
            let (x, y) = m.split_once(',')?;
            Some((x.parse().ok()?, y.parse().ok()?))
        })
        .unwrap_or((w as f32 / 2.0, h as f32 / 2.0));
    // OSM_THEN=x,y,ms: the mouse then moves there and presses again at ms (a multiple of 16)
    let then = std::env::var("OSM_THEN").ok().and_then(|v| {
        let v: Vec<f64> = v.split(',').filter_map(|n| n.parse().ok()).collect();
        Some(((*v.first()? as f32, *v.get(1)? as f32), *v.get(2)?))
    });
    let click = std::env::var("OSM_SEL_KEY").as_deref() == Ok("click");
    // optional search text typed at 500 ms
    let search = a.get(6).cloned().unwrap_or_default();
    // optional: press → (next set) at this ms (OSM_SEL_KEY=F2: Random instead)
    let next_at: f64 = a.get(7).and_then(|s| s.parse().ok()).unwrap_or(-1.0);
    let key = match std::env::var("OSM_SEL_KEY").as_deref() {
        Ok("F2") => '\u{F002}',
        Ok("SE") => {
            s.shift = true;
            '\n'
        }
        _ => 'r',
    };
    // OSM_MODES=3,1,2: Ctrl+3, 1, 2 from then on instead, 48 ms apart
    let modes: Vec<char> = std::env::var("OSM_MODES")
        .unwrap_or_default()
        .split(',')
        .filter_map(|m| char::from_u32(0xF010 + m.parse::<u32>().ok()?))
        .collect();
    // OSM_NXUI=1: NXUI, entered straight from the title screen (a striped background, the cookie in the middle); OSM_NXUI_LEAVE=<ms>:
    // shot that long into the switch back
    if std::env::var_os("OSM_NXUI").is_some() {
        osm_render::extras::nxui::set(true);
        let px: Vec<u8> = (0..640 * 360)
            .flat_map(|i| {
                if (i % 640 / 40 + i / 640 / 40) % 2 == 0 {
                    [200, 60, 120, 255]
                } else {
                    [40, 40, 90, 255]
                }
            })
            .collect();
        let img = std::sync::Arc::new(osm_assets::Image {
            w: 640,
            h: 360,
            rgba: px,
        });
        s.nxui_from = Some(osm_render::extras::nxui::Handoff {
            cookie: (w as f32 / 2.0, h as f32 / 2.0, 1.05),
            bg: Some(img),
            under: vec![],
            over: vec![],
            parallax: true,
            items: vec![],
        });
        // (OSM_NXUI=play: song select opened after a play, not from the title screen)
        s.nxui_intro = std::env::var("OSM_NXUI").is_ok_and(|v| v != "play");
    }
    let mut t = 0.0;
    // draw every frame: thumbnails load after 500 ms on screen; the background decodes on a thread, so give it time before the shot
    while t < ms {
        if t == 496.0 {
            s.search_input(t, &[osm_render::text_edit::Edit::typed(&search)]);
        }
        let (mouse, second) = match then {
            Some((m, at)) if t > next_at + 100.0 => (m, t == at),
            _ => (mouse, false),
        };
        s.update(
            t,
            mouse,
            if click && t == next_at || second {
                1
            } else {
                0
            },
            0.0,
            if !modes.is_empty() {
                modes
                    .iter()
                    .enumerate()
                    .find(|(k, _)| t == next_at + 48.0 * *k as f64)
                    .map_or(&[], |m| std::slice::from_ref(m.1))
            } else if t == next_at && !click {
                std::slice::from_ref(&key)
            } else {
                &[]
            },
            (w, h),
            false,
        );
        s.draw(t, (w, h), &sprites);
        t += 16.0
    }
    std::thread::sleep(std::time::Duration::from_millis(500));
    s.draw(t, (w, h), &sprites);
    // OSM_OUTRO=<ms>: Play pressed, shot that long into the outro
    if let Some(d) = std::env::var("OSM_OUTRO")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
    {
        s.start_play(t);
        t += d
    }
    if let Some(d) = std::env::var("OSM_NXUI_LEAVE")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
    {
        s.nxui_leave(t);
        t += d;
        // a stand-in for the title screen's interface: a white band across the middle (should sit under song select's panels)
        let mut items = osm_render::draw::Canvas::new(w, h, 0);
        items.rect(
            0.0,
            h as f32 * 0.45,
            w as f32,
            h as f32 * 0.55,
            [255.0; 3],
            1.0,
            false,
        );
        s.nxui_live = s
            .nxui_from
            .clone()
            .map(|f| osm_render::extras::nxui::Handoff {
                items: items.cmds,
                ..f
            });
    }
    if std::env::var_os("OSM_MODSEL").is_some() {
        s.nxui_drop = 1.0
    }
    let mut cv = s.draw(t, (w, h), &sprites);
    // OSM_MODSEL=<ms>: mod selection over it, that long after it opened
    if let Some(d) = std::env::var("OSM_MODSEL")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
    {
        let o = osm_render::options::Options::new(inst, &skin, &b);
        let mut m = osm_render::modselect::ModSelect::new(&skin, &b);
        let mut mods = osm_render::modselect::DT;
        m.rates = Some((1.3, 0.75));
        m.show(0.0, &mut mods, 0, o.l("ModSelection_Title"));
        m.draw(&mut cv, d, o.strings(), mods);
    }
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for p in cv.raster() {
        out.extend([(p >> 16) as u8, (p >> 8) as u8, p as u8])
    }
    std::fs::write(&a[3], out).unwrap();
}
