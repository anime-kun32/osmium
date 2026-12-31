//! usage: video_diff <video> [at_ms] [out-prefix]   (needs `--features window` and a display)
//! Draws one video frame at 1:1 with the GL backend (YUV converted in its shader) and with `Canvas::raster` (converted on the CPU) and
//! prints how far apart they are: both run stable's integer conversion, so they must match exactly.
use osm_render::{
    draw::{Canvas, Cmd},
    video::Video,
    window::Window,
};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut v = Video::open(std::path::Path::new(&a[0])).expect("video (needs ffprobe)");
    v.prime(5000);
    let at: f64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let mut frame = v.frame(at).expect("a frame");
    if at > 0.0 {
        for _ in 0..200 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            frame = v.frame(at).unwrap()
        }
    }
    let (w, h) = (frame.w as usize, frame.h as usize);
    let mut cv = Canvas::new(w, h, 0);
    cv.cmds.push(Cmd::Video {
        frame,
        cx: w as f32 / 2.0,
        cy: h as f32 / 2.0,
        w: w as f32,
        h: h as f32,
        tint: [1.0; 3],
        alpha: 1.0,
    });
    let res = osm_assets::builtin();
    let builtin: Vec<_> = res.iter().collect();
    let mut win = Window::new(
        "video_diff",
        w,
        h,
        false,
        std::env::var_os("OSM_DESKTOP_GL").is_none(),
        std::env::var_os("OSM_HDR").is_some(),
        &builtin,
    )
    .expect("window");
    assert_eq!(
        win.get_size(),
        (w, h),
        "window size differs from the request (HiDPI scaling?)"
    );
    let (gpu, cpu) = (win.capture(&cv), cv.raster());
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
    if let Some(out) = a.get(2) {
        for (n, px) in [("gpu", &gpu), ("cpu", &cpu)] {
            std::fs::write(format!("{out}-{n}.ppm"), osm_render::to_ppm(px, w, h)).unwrap()
        }
    }
    println!(
        "{w}x{h} frame at {at} ms | max |diff| {} | pixels differing: {}",
        d.iter().max().unwrap(),
        d.iter().filter(|&&v| v > 0).count()
    );
}
