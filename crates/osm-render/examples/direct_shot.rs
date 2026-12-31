// dev aid: render the osu!direct screen headless after `ms` of frames, with `typed` typed at 100 ms and the status list opened at 300 ms
// (OSM_TITLE=<text>: the second sample row's title) when `open` is 1; typed "@tabs": the osu!direct / Import tabs, "@stable": the Import tab (opened at 100 ms over two osu!direct rows) on ./osu!(stable) with rows 1 and 3 ticked (`open` 1: its "Import from:" dropdown opened at 1300 ms, 2: its "Mode:" one, 3: the second set importing, 60 % copied). usage: direct_shot <w> <h> <ms> <typed> <open> <out.ppm>
use osm_assets::{Resources, SkinLookup};
use osm_render::direct::{Direct, In};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[0].parse().unwrap(), a[1].parse().unwrap());
    let (end, open): (f64, bool) = (a[2].parse().unwrap(), a[4] == "1");
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: &b,
        hires: true,
    };
    let loc: std::collections::HashMap<String, String> =
        osm_assets::loc::english().into_iter().collect();
    let bg = b
        .iter()
        .find_map(|r| r.image_any("menu-background-4"))
        .map(|i| (std::sync::Arc::new(i), 0.0));
    let mut d = Direct::new(
        &skin,
        &b,
        |k| loc.get(k).cloned().unwrap_or_else(|| k.into()),
        bg,
        0.0,
    );
    let sprites = osm_render::skinned::Sprites::load(&skin).unwrap();
    let r = h as f32 / 480.0;
    let mut t = 0.0;
    let stable = a[3] == "@stable";
    // `open` 3: the second set imported from 1000 ms, 60 % copied
    let mut second: Option<String> = None;
    d.set_import_sources(if stable || a[3] == "@tabs" {
        vec![
            osm_render::direct::Source::Stable,
            osm_render::direct::Source::Lazer,
        ]
    } else {
        vec![]
    });
    if std::env::var_os("OSM_NXUI").is_some() {
        osm_render::extras::nxui::set(true);
        d.nxui_behind = Some(vec![])
    }
    while t < end {
        let typed = if (100.0..116.6).contains(&t) && !a[3].starts_with('@') {
            a[3].as_str()
        } else {
            ""
        };
        let buttons = if open && (300.0..316.6).contains(&t) {
            1
        } else {
            0
        };
        let (mouse, buttons) = if stable {
            let icon = (
                w as f32 - 37.0 * r,
                if w as f32 / r - 128.0 >= 648.0 {
                    30.0
                } else {
                    10.0
                } * r,
            );
            if (150.0..170.0).contains(&t) {
                let sets = osm_render::direct::scan_stable(
                    std::path::Path::new("osu!(stable)"),
                    std::path::Path::new("/nonexistent"),
                    &Default::default(),
                );
                second = sets.get(1).map(|s| s.folder.clone());
                d.import_list(t, osm_render::direct::Source::Stable, Ok(sets));
                d.import_list(
                    t,
                    osm_render::direct::Source::Lazer,
                    Err("not read in this example".into()),
                );
            }
            let row = |k: f32| (20.0 * r, (96.0 + 30.0 * k) * r);
            match t as i32 {
                0..=130 => (icon, (50.0..100.0).contains(&t) as i32),
                // `open` 1: the "Import from:" dropdown opened at 1300 ms
                1250..=1400 if open => {
                    ((100.0 * r, 60.0 * r), (1300.0..1340.0).contains(&t) as i32)
                }
                // `open` 2: the "Mode:" dropdown instead
                1250..=1400 if a[4] == "2" => {
                    ((240.0 * r, 60.0 * r), (1300.0..1340.0).contains(&t) as i32)
                }
                300..=399 => (row(0.0), (330.0..370.0).contains(&t) as i32),
                400..=499 => (row(2.0), (430.0..470.0).contains(&t) as i32),
                _ => (row(4.0), 0),
            }
        } else {
            (
                if open {
                    (60.0 * r, 60.0 * r + 30.0 * r * (t > 400.0) as i32 as f32)
                } else {
                    (w as f32 * 0.7, h as f32 * 0.6)
                },
                buttons,
            )
        };
        // "@rows": a sample response at 200 ms
        if (a[3] == "@rows" && (200.0..216.6).contains(&t)) || (stable && t < 16.0) {
            let l = |set: u32, st: u8, r: f32, art: &str, ti: &str| {
                format!("{set} x.osz|{art}|{ti}|mapper{set}|{st}|{r}|2024-05-0{} 13:04:05|{set}|1|0|0|1000||Easy@0,Normal@0,Hard@1,Insane@3", set % 9 + 1)
            };
            d.response(
                t,
                Some(&format!(
                    "3\n{}\n{}\n{}",
                    l(1011011, 1, 9.4, "nekodex", "new beginnings"),
                    l(
                        1388906,
                        4,
                        8.5,
                        "Raphlesia & BilliumMoto",
                        &std::env::var("OSM_TITLE").unwrap_or("My Love".into())
                    ),
                    l(5, 0, 0.0, "", "Pending map")
                )),
            );
        }
        if a[4] == "3" && (1000.0..1016.6).contains(&t) {
            if let Some(f) = &second {
                d.import_pick(t, f);
                d.import_progress(osm_render::direct::Source::Stable, f, 0.6)
            }
        }
        d.update(
            t,
            &In {
                mouse,
                buttons,
                wheel: 0.0,
                edits: &[osm_render::text_edit::Edit::typed(typed)],
                enter: false,
                escape: false,
                taken: false,
                leaving: false,
                chat: false,
            },
            (w, h),
        );
        t += 16.6;
    }
    // OSM_NXUI=1: NXUI on, as a panel over stripes standing in for the title screen; OSM_LEAVE=<ms>: Back pressed then
    if std::env::var_os("OSM_NXUI").is_some() {
        osm_render::extras::nxui::set(true);
        let mut under = osm_render::draw::Canvas::new(w, h, 0);
        for k in 0..w / 40 {
            under.rect(
                k as f32 * 40.0,
                0.0,
                k as f32 * 40.0 + 20.0,
                h as f32,
                [255.0, 200.0, 60.0],
                1.0,
                false,
            )
        }
        // OSM_BG=1: the menu's background image instead of the stripes
        if let Some(i) = b
            .iter()
            .find_map(|r| r.image_any("menu-background-4"))
            .filter(|_| std::env::var_os("OSM_BG").is_some())
        {
            under.cmds = vec![osm_render::draw::Cmd::Sprite {
                img: std::sync::Arc::new(i),
                cx: w as f32 / 2.0,
                cy: h as f32 / 2.0,
                w: w as f32,
                h: h as f32,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: 1.0,
                additive: false,
            }];
        }
        d.nxui_behind = Some(under.cmds);
        if let Some(at) = std::env::var("OSM_LEAVE").ok().and_then(|v| v.parse().ok()) {
            d.nxui_leave(at);
        }
    }
    let cv = d.draw(t, (w, h), &sprites);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    // OSM_GPU=1: drawn by the GL backend (needs `--features window` and a display) instead of the software rasteriser
    #[cfg(feature = "window")]
    let px = if std::env::var_os("OSM_GPU").is_some() {
        osm_render::window::Window::new("direct_shot", w, h, false, true, false, &b)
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
    std::fs::write(&a[5], out).unwrap();
}
