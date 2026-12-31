// dev aid: render the in-game leaderboard headless over grey. usage: scoreboard_shot <w> <h> <out.ppm> [player score]
use osm_assets::{Resources, SkinLookup};
use osm_render::{
    scoreboard::{Saved, Scoreboard},
    skinned::Sprites,
};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[0].parse().unwrap(), a[1].parse().unwrap());
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup {
        beatmap_dir: None,
        skin_dir: std::env::var_os("OSM_SKIN").map(Into::into),
        builtin: &b,
        hires: h >= 800,
    };
    let sprites = Sprites::load(&skin).unwrap();
    let names = [
        "peppy",
        "Cookiezi",
        "WubWoofWolf",
        "a very long player name indeed",
        "Rafis",
        "Vaxei",
        "mrekk",
        "Angelsim",
        "Whitecat",
        "Freddie Benson",
        "idke",
        "BTMC",
        "Aricin",
        "Dereban",
    ];
    let saved = (0..names.len())
        .map(|i| Saved {
            name: names[i].into(),
            score: 9_000_000 - i as i32 * 600_000,
            max_combo: 900 - i as i32 * 50,
            rank: i as i32 + 1,
            ..Default::default()
        })
        .collect();
    let mut sb = Scoreboard::new(
        &skin,
        &b,
        "Guest",
        saved,
        Default::default(),
        (0.0, 205.0),
        true,
        Some("Press Tab to toggle the scoreboard.".into()),
        0.0,
        h as f32,
    )
    .unwrap();
    let score: i32 = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(4_500_000);
    // a lazer layout's leaderboard box sizes the board
    sb.fit_layout(sprites.layout.as_ref(), "osu", 0.0, h as f32);
    let mut t = 0.0;
    while t < 3000.0 {
        sb.update(
            t,
            if t > 1000.0 { score } else { 0 },
            321,
            false,
            false,
            h as f32,
        );
        t += 16.0
    }
    let mut cv = osm_render::draw::Canvas::new(w, h, 0x404040);
    sb.draw_laid_out(&mut cv, &sprites, t, "osu", 205.0); // (a lazer layout in OSM_SKIN places it)
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for p in cv.raster() {
        out.extend([(p >> 16) as u8, (p >> 8) as u8, p as u8])
    }
    std::fs::write(&a[2], out).unwrap();
}
