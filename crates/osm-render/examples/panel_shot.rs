// dev aid: the osu!direct downloads panel with three downloads (one at 45 %), shown, after 500 ms; with a 4th arg "dialog" the beatmap
// dialog of a sample map instead (osu!direct mode); "picks": an import-overlay dialog with 8 earlier ticked sets stacked under it
// (osu!direct mode; with a 5th arg: scrolled that many wheel notches over it). usage: panel_shot <w> <h> <out.ppm> [dialog | picks [notches]]
use osm_assets::Resources;
use osm_render::downloads::{In, Item, Panel, Status};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[0].parse().unwrap(), a[1].parse().unwrap());
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = osm_assets::SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: &b,
        hires: true,
    };
    let mut p = Panel::new(&skin, &b);
    // OSM_NXUI=1: NXUI on (the panel's gradient background)
    if std::env::var_os("OSM_NXUI").is_some() {
        osm_render::extras::nxui::set(true)
    }
    let dialog = a.get(3).is_some_and(|x| x == "dialog");
    let items = [
        Item {
            id: 1,
            title: "- new beginnings".into(),
            status: Status::Downloading,
            progress: Some(0.453),
        },
        Item {
            id: 2,
            title: "- My Love".into(),
            status: Status::Starting,
            progress: None,
        },
        Item {
            id: 3,
            title: "- Emerald Galaxy".into(),
            status: Status::Waiting,
            progress: None,
        },
    ];
    let mut t = 0.0;
    let picks = a.get(3).is_some_and(|x| x == "picks");
    let items = if dialog || picks {
        vec![]
    } else {
        items.to_vec()
    };
    let notches: f32 = a.get(4).map_or(0.0, |v| v.parse().unwrap());
    // picks: with OSM_SWAP set, set 99 is ticked at 300 ms (the dialog collapses into the list's top)
    let m = |k: u32| {
        osm_render::direct::OnlineMap::parse(&format!(
            "x|Artist {k}|Title {k}|mapper{k}|1|0|d|{k}|1|0|0|0"
        ))
        .unwrap()
    };
    let swap = std::env::var_os("OSM_SWAP").is_some();
    // with OSM_UNSWAP too, 99 is unticked at 900 ms (set 1's dialog unfolds back out of the list's top)
    let unswap = swap && std::env::var_os("OSM_UNSWAP").is_some();
    // OSM_LATE=1: no other ticked sets (one ticked set: Import in the dialog until the second tick (OSM_SWAP) pins it)
    let late = std::env::var_os("OSM_LATE").is_some();
    let id = |k: u64| osm_render::direct::IMPORT_ROW | k;
    let map = osm_render::direct::OnlineMap::parse("1 x.osz|nekodex|new beginnings (extended version for the long name check)|pishifat|1|9.2|2024-05-01 13:04:05|1011011|1|1|0|1000|800|Easy@0").unwrap();
    // OSM_T=<ms>: the shot that far in (long names scroll from the dialog's opening at 50 ms)
    let end: f64 = std::env::var("OSM_T")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(500.0);
    while t < end {
        if dialog && t > 50.0 && p.responding().is_none() {
            p.respond(t, map.clone(), false, false)
        }
        if picks && t > 50.0 && p.responding().is_none() {
            p.respond_import(t, map.clone(), false, Some(id(1)), false);
            // a 160 × 120 stand-in for the set's large thumbnail
            p.response_thumb(
                t,
                1011011,
                Some(osm_assets::Image {
                    w: 160,
                    h: 120,
                    rgba: [200, 120, 60, 255].repeat(160 * 120),
                }),
                true,
            );
        }
        if picks && swap && (300.0..316.6).contains(&t) {
            p.respond_import(t, m(99), false, Some(id(99)), true)
        }
        if picks {
            let swapped = swap && t >= 300.0 && !(unswap && t >= 900.0);
            let first = swapped.then(|| (id(1), map.clone()));
            let rest = if late { 2..2 } else { 2..10 };
            p.set_stack(
                t,
                first
                    .into_iter()
                    .chain(rest.map(|k| (id(k as u64), m(k))))
                    .collect(),
            );
            if unswap && (900.0..916.6).contains(&t) {
                p.respond_import(t, map.clone(), false, Some(id(1)), false)
            }
        }
        let (mouse, wheel) = if picks {
            (
                (w as f32 - 40.0, h as f32 * 0.5),
                if (200.0..216.6).contains(&t) {
                    -notches
                } else {
                    0.0
                },
            )
        } else {
            ((w as f32 * 0.5, h as f32 * 0.5), 0.0)
        };
        p.update(
            t,
            &In {
                items: &items,
                mouse,
                pressed: false,
                released: false,
                wheel,
                size: (w, h),
                in_direct: dialog || picks,
                responding: p.responding().is_some(),
                playing: false,
                quiet: false,
            },
        );
        t += 16.6
    }
    let mut cv = osm_render::draw::Canvas::new(w, h, 0x406080);
    p.draw(&mut cv, t, false);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() {
        out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8])
    }
    std::fs::write(&a[2], out).unwrap();
}
