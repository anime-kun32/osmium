//! usage: osu-view <map.osu> <time_ms> <out.ppm> [w h]      (headless frame dump)
//!        osu-view --window <map.osu>                        (needs `--features window`; plays in real time from the first object)
use osu_render::{to_ppm, Scene};

fn load(p: &str) -> osu_beatmap::Beatmap { osu_beatmap::parse(&String::from_utf8_lossy(&std::fs::read(p).expect("read map"))) }

#[cfg(feature = "window")]
fn window(path: &str) {
    use minifb::{Key, Window, WindowOptions};
    let bm = load(path);
    let scene = Scene::new(&bm, 0);
    let (w, h) = (1024, 768);
    let mut win = Window::new("osu-view", w, h, WindowOptions::default()).expect("window");
    win.set_target_fps(60);
    let t0 = std::time::Instant::now();
    let start = bm.hit_objects.first().map_or(0, |o| o.time) - 2000;
    while win.is_open() && !win.is_key_down(Key::Escape) {
        let t = start + t0.elapsed().as_millis() as i32;
        win.update_with_buffer(&scene.render(t, w, h), w, h).expect("present");
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.first().map(String::as_str) == Some("--window") {
        #[cfg(feature = "window")]
        return window(&a[1]);
        #[cfg(not(feature = "window"))]
        return eprintln!("rebuild with --features window");
    }
    let (w, h) = (a.get(3).and_then(|s| s.parse().ok()).unwrap_or(640), a.get(4).and_then(|s| s.parse().ok()).unwrap_or(480));
    let buf = Scene::new(&load(&a[0]), 0).render(a[1].parse().expect("time_ms"), w, h);
    std::fs::write(&a[2], to_ppm(&buf, w, h)).expect("write");
}
