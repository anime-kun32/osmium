// dev aid: render the main menu's Jump To window headless with a fake library. usage: jump_shot <w> <h> <out.ppm> [mouse x y]
use osm_assets::Resources;
use osm_render::{draw::Canvas, jump_to::*};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[0].parse().unwrap(), a[1].parse().unwrap());
    let mouse = (
        a.get(3).and_then(|s| s.parse().ok()).unwrap_or(-1e4),
        a.get(4).and_then(|s| s.parse().ok()).unwrap_or(-1e4),
    );
    let res: Vec<Resources> = osm_assets::builtin();
    let b: Vec<&Resources> = res.iter().collect();
    let titles = [
        "nekodex - new beginnings",
        "Thaehan - Insert Coin",
        "Raphlesia & BilliumMoto - My Love",
        "Hige Driver - Miracle Sugite Yabai (feat shully)",
        "IAHN - Snowdrop",
        "Cranky - Hanaarashi",
        "Thaehan - Bwa !",
        "Nakanojojo - Bittersweet",
        "Cranky - Time Alter",
        "IAHN - Transform (Original Mix)",
        "HyuN & Ritoru - Apocalypse in Love",
        "HyuN feat Yu-A - My life is for you",
        "LukHash - Ghosts",
        "Ben Briggs - Yes (Maybe)",
        "onumi - FAKE",
        "Fractal Dreamers - Module_410",
    ];
    let maps = titles
        .iter()
        .enumerate()
        .map(|(i, t)| Map {
            sort_title: t.to_string(),
            title: t.to_string(),
            folder: format!("f{i}").into(),
            file: format!("{t}.osu"),
            md5: String::new(),
            last_played: 0,
        })
        .collect();
    let loc = [
        ("JumpToDialog_Title", "Jump To..."),
        ("SongSelection_TypeToBegin", "Type to search!"),
        ("SongSelection_Collections", "Collections"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let mut j = JumpTo::new(&b);
    j.show(
        0.0,
        maps,
        vec![],
        Some(4),
        w as f32 / (h as f32 / 480.0),
        &loc,
    );
    let mut t = 0.0;
    while t <= 1000.0 {
        j.update(
            t,
            &In {
                mouse,
                buttons: 0,
                wheel: 0.0,
                edits: &[],
                up: false,
                down: false,
                enter: false,
                escape: false,
            },
            Some(4),
            (w, h),
        );
        t += 16.0
    }
    let mut cv = Canvas::new(w, h, 0x406080);
    j.draw(&mut cv, t);
    let mut out = format!("P6 {w} {h} 255\n").into_bytes();
    for px in cv.raster() {
        out.extend([(px >> 16) as u8, (px >> 8) as u8, px as u8])
    }
    std::fs::write(&a[2], out).unwrap();
}
