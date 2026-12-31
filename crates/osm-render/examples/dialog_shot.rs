// dev aid: render a beatmap-options style dialog headless. usage: dialog_shot <install (unused: assets are built in)> <w> <h> <out.ppm> [ms since shown, default 2000]
use osm_assets::{Resources, SkinLookup};
use osm_render::{dialog::*, draw::Canvas};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let ms: f64 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(2000.0);
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: &b,
        hires: true,
    };
    let mut d = Dialogs::new(&skin, &b);
    let lilac = [208, 125, 216];
    d.show(
        Dialog::new("Artist - Title [Insane]\nWhat do you want to do with this beatmap?")
            .opt("Manage Collections", YELLOW_GREEN, Some("c"))
            .opt("Delete...", ORANGE_RED, Some("d"))
            .opt("Remove from Unplayed", lilac, Some("u"))
            .opt("Clear local scores", lilac, Some("s"))
            .opt("Edit", ORANGE_RED, Some("e"))
            .opt("Cancel", GRAY, None),
    );
    // mouse over option 2
    let hover = (w as f32 / 2.0, 0.0);
    let mut t = 0.0;
    while t <= ms {
        d.update(t, hover, (false, false), &[], (w, h), false);
        t += 16.0
    }
    let mut cv = Canvas::new(w, h, 0x406080);
    cv.rect(0.0, 0.0, w as f32 / 2.0, h as f32, [200.0; 3], 1.0, false);
    d.draw(&mut cv, t, &mut |_, _, _| {});
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() {
        out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8])
    }
    std::fs::write(&a[3], out).unwrap();
}
