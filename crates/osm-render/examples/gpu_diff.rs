//! usage: gpu_diff <install-dir> <map.osu> <t_ms> <out-prefix> [w h]   (needs `--features window` and a display)
//! OSM_DESKTOP_GL=1: a desktop GL context instead of GLES.
//! Renders one skinned frame with the GL backend and with `Canvas::raster`, writes <prefix>-gpu.ppm / -cpu.ppm and prints the per-channel difference.
use osm_assets::{Resources, SkinLookup};
use osm_render::{skinned::Sprites, to_ppm, window::Window, Scene};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h) = (
        a.get(4).and_then(|s| s.parse().ok()).unwrap_or(1280),
        a.get(5).and_then(|s| s.parse().ok()).unwrap_or(720),
    );
    let res: Vec<Resources> = osm_assets::builtin();
    let builtin: Vec<&Resources> = res.iter().collect();
    let sprites = Sprites::load(&SkinLookup {
        beatmap_dir: None,
        skin_dir: None,
        builtin: &builtin,
        hires: true,
    })
    .expect("sprites");
    let bm = osm_beatmap::parse(&osm_beatmap::decode(
        &std::fs::read(&a[1]).expect("read map"),
    ));
    let mut cv = Scene::new(&bm, 0).draw_skinned(a[2].parse().expect("t_ms"), w, h, &sprites);
    // OSM_BLOOM=<mag>,<redtint>: append the bloom pass
    if let Some((m, r)) = std::env::var("OSM_BLOOM").ok().and_then(|v| {
        let (m, r) = v.split_once(',')?;
        Some((m.parse().ok()?, r.parse().ok()?))
    }) {
        cv.cmds.push(osm_render::draw::Cmd::Bloom {
            mag: m,
            alpha: 1.0,
            redtint: r,
            additive: false,
        });
    }
    // OSM_BLUR=<sigma>: append a blur clipped to the frame's left third (NXUI's panel backdrop)
    if let Some(s) = std::env::var("OSM_BLUR")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
    {
        use osm_render::draw::Cmd;
        cv.cmds.extend([
            Cmd::Clip(Some([0.0, 0.0, w as f32 / 3.0, h as f32])),
            Cmd::Blur(s, 1.0),
            Cmd::Clip(None),
        ]);
    }
    // OSM_PUSH=<open 0..1>: NXUI's screen behind Options, pushed aside and darkened
    if let Some(o) = std::env::var("OSM_PUSH")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
    {
        osm_render::extras::nxui::set(true);
        osm_render::extras::nxui::push_behind(&mut cv, 20.0 * o, 0.5 * o);
    }
    let mut win = Window::new(
        "gpu_diff",
        w,
        h,
        false,
        std::env::var_os("OSM_DESKTOP_GL").is_none(),
        std::env::var_os("OSM_HDR").is_some(),
        &builtin,
    )
    .expect("window");
    let (gw, gh) = win.get_size();
    assert_eq!(
        (gw, gh),
        (w, h),
        "window size differs from the request (HiDPI scaling?)"
    );
    let (gpu, cpu) = (win.capture(&cv), cv.raster());
    // the same list again: slider bodies come from their kept textures from the third frame on, and images from the atlas from the
    // second (texture coordinates remapped into a page: last-bit rounding, at most 2/255 on a few pixels), which must not visibly change
    for n in 2..=4 {
        let f = win.capture(&cv);
        let worst = f
            .iter()
            .zip(&gpu)
            .map(|(a, b)| {
                (0..4)
                    .map(|k| {
                        ((a >> (k * 8) & 255) as i32 - (b >> (k * 8) & 255) as i32).unsigned_abs()
                    })
                    .max()
                    .unwrap()
            })
            .max()
            .unwrap_or(0);
        assert!(
            worst <= 2,
            "frame {n} of the same draw list differs from the first by {worst}"
        )
    }
    let d: Vec<u32> = gpu
        .iter()
        .zip(&cpu)
        .map(|(g, c)| {
            (0..3)
                .map(|k| ((g >> (k * 8) & 255) as i32 - (c >> (k * 8) & 255) as i32).unsigned_abs())
                .max()
                .unwrap()
        })
        .collect();
    let mean = d.iter().map(|&v| v as f64).sum::<f64>() / d.len() as f64;
    println!(
        "{} draw cmds | mean |diff| {mean:.3} | max {} | pixels >8: {} | >32: {}",
        cv.cmds.len(),
        d.iter().max().unwrap(),
        d.iter().filter(|&&v| v > 8).count(),
        d.iter().filter(|&&v| v > 32).count()
    );
    std::fs::write(format!("{}-gpu.ppm", a[3]), to_ppm(&gpu, w, h)).unwrap();
    std::fs::write(format!("{}-cpu.ppm", a[3]), to_ppm(&cpu, w, h)).unwrap();
}
