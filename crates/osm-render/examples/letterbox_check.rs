// dev aid: a skinned frame through the letterbox path (rendered into its own target inside a bigger window) vs `Canvas::raster`.
// usage: letterbox_check <install> <map.osu> <t_ms>   (needs `--features window` and a display)
use osm_assets::{Resources, SkinLookup};
use osm_render::{skinned::Sprites, window::Window, Scene};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let res: Vec<Resources> = osm_assets::builtin();
    let builtin: Vec<&Resources> = res.iter().collect();
    let sprites = Sprites::load(&SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: &builtin,
        hires: false,
    })
    .expect("sprites");
    let bm = osm_beatmap::parse(&osm_beatmap::decode(
        &std::fs::read(&a[1]).expect("read map"),
    ));
    let mut win = Window::new(
        "letterbox_check",
        1280,
        720,
        false,
        std::env::var_os("OSM_DESKTOP_GL").is_none(),
        std::env::var_os("OSM_HDR").is_some(),
        &builtin,
    )
    .expect("window");
    // OSM_DRAW_THREAD=1: the same through the draw thread (multi-threaded mode's GL), which must give the same numbers
    if std::env::var_os("OSM_DRAW_THREAD").is_some() {
        win.start_draw_thread()
    }
    let (ww, wh) = win.window_size();
    let (w, h) = (ww * 2 / 3, wh * 2 / 3);
    win.set_letterbox(Some(((w, h), (ww as i32 / 6, wh as i32 / 6))));
    let cv = Scene::new(&bm, 0).draw_skinned(a[2].parse().expect("t_ms"), w, h, &sprites);
    let gpu = win.present_captured(&cv);
    // the same list again: slider bodies come from their kept textures from the third frame on, which must not change a pixel
    for n in 2..=4 {
        assert!(
            win.present_captured(&cv) == gpu,
            "frame {n} of the same draw list differs from the first"
        )
    }
    let cpu = cv.raster();
    let d: Vec<u32> = gpu
        .chunks(3)
        .zip(&cpu)
        .map(|(g, c)| {
            (0..3)
                .map(|k| (g[2 - k] as i32 - (c >> (k * 8) & 255) as i32).unsigned_abs())
                .max()
                .unwrap()
        })
        .collect();
    println!(
        "window {ww}x{wh}, game {w}x{h} | mean |diff| {:.3} | >32: {}",
        d.iter().map(|&v| v as f64).sum::<f64>() / d.len() as f64,
        d.iter().filter(|&&v| v > 32).count()
    );
}
