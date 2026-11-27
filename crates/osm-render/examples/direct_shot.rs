// dev aid: render the osu!direct screen headless after `ms` of frames, with `typed` typed at 100 ms and the status list opened at 300 ms
// when `open` is 1; typed "@icon": the import icon alone, "@stable": the import overlay (opened at 100 ms over two osu!direct rows) on ./osu!(stable) with rows 1 and 3 ticked (`open` 1: its "Import from:" dropdown opened at 1300 ms, 2: its "Mode:" one, 3: the second set importing, 60 % copied). usage: direct_shot <w> <h> <ms> <typed> <open> <out.ppm>
use osm_assets::{Resources, SkinLookup};
use osm_render::direct::{Direct, In};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[0].parse().unwrap(), a[1].parse().unwrap());
    let (end, open): (f64, bool) = (a[2].parse().unwrap(), a[4] == "1");
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &b, hires: true };
    let loc: std::collections::HashMap<String, String> = osm_assets::loc::english().into_iter().collect();
    let bg = b.iter().find_map(|r| r.image_any("menu-background-4")).map(|i| (std::sync::Arc::new(i), 0.0));
    let mut d = Direct::new(&skin, &b, |k| loc.get(k).cloned().unwrap_or_else(|| k.into()), bg, 0.0);
    let sprites = osm_render::skinned::Sprites::load(&skin).unwrap();
    let r = h as f32 / 480.0;
    let mut t = 0.0;
    let stable = a[3] == "@stable";
    // `open` 3: the second set imported from 1000 ms, 60 % copied
    let mut second: Option<String> = None;
    d.set_import_sources(if stable || a[3] == "@icon" { vec![osm_render::direct::Source::Stable, osm_render::direct::Source::Lazer] } else { vec![] });
    while t < end {
        let typed = if (100.0..116.6).contains(&t) && !a[3].starts_with('@') { a[3].as_str() } else { "" };
        let buttons = if open && (300.0..316.6).contains(&t) { 1 } else { 0 };
        let (mouse, buttons) = if stable {
            let icon = if w as f32 / r - 34.0 >= 645.0 { (w as f32 - 22.0 * r, 30.0 * r) } else { (w as f32 - 22.0 * r, 63.0 * r) };
            if (150.0..170.0).contains(&t) {
                let sets = osm_render::direct::scan_stable(std::path::Path::new("osu!(stable)"), std::path::Path::new("/nonexistent"), &Default::default());
                second = sets.get(1).map(|s| s.folder.clone());
                d.import_list(t, osm_render::direct::Source::Stable, Ok(sets));
                d.import_list(t, osm_render::direct::Source::Lazer, Err("not read in this example".into()));
            }
            let row = |k: f32| (20.0 * r, (96.0 + 30.0 * k) * r);
            match t as i32 { 0..=130 => (icon, (50.0..100.0).contains(&t) as i32),
                // `open` 1: the "Import from:" dropdown opened at 1300 ms
                1250..=1400 if open => ((100.0 * r, 60.0 * r), (1300.0..1340.0).contains(&t) as i32),
                // `open` 2: the "Mode:" dropdown instead
                1250..=1400 if a[4] == "2" => ((240.0 * r, 60.0 * r), (1300.0..1340.0).contains(&t) as i32), 300..=399 => (row(0.0), (330.0..370.0).contains(&t) as i32), 400..=499 => (row(2.0), (430.0..470.0).contains(&t) as i32), _ => (row(4.0), 0) }
        } else { (if open { (60.0 * r, 60.0 * r + 30.0 * r * (t > 400.0) as i32 as f32) } else { (w as f32 * 0.7, h as f32 * 0.6) }, buttons) };
        // "@rows": a sample response at 200 ms
        if (a[3] == "@rows" && (200.0..216.6).contains(&t)) || (stable && t < 16.0) {
            let l = |set: u32, st: u8, r: f32, art: &str, ti: &str| format!("{set} x.osz|{art}|{ti}|mapper{set}|{st}|{r}|2024-05-0{} 13:04:05|{set}|1|0|0|1000||Easy@0,Normal@0,Hard@1,Insane@3", set % 9 + 1);
            d.response(t, Some(&format!("3\n{}\n{}\n{}", l(1011011, 1, 9.4, "nekodex", "new beginnings"), l(1388906, 4, 8.5, "Raphlesia & BilliumMoto", "My Love"), l(5, 0, 0.0, "", "Pending map"))));
        }
        if a[4] == "3" && (1000.0..1016.6).contains(&t) { if let Some(f) = &second { d.import_pick(t, f); d.import_progress(osm_render::direct::Source::Stable, f, 0.6) } }
        d.update(t, &In { mouse, buttons, wheel: 0.0, edits: &[osm_render::text_edit::Edit::typed(typed)], enter: false, escape: false, taken: false, leaving: false, chat: false }, (w, h));
        t += 16.6;
    }
    let cv = d.draw(t, (w, h), &sprites);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() { out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8]) }
    std::fs::write(&a[5], out).unwrap();
}
