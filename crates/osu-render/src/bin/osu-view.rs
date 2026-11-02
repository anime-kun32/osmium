//! usage: osu-view <map.osu> <time_ms> <out.ppm> [w h]      (headless frame dump)
//!        osu-view --skinned <install-dir> <map.osu> <time_ms> <out.ppm> [w h]   (real sprites from the install; out.ppm is gitignored)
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
    if a.first().map(String::as_str) == Some("--skinned") {
        use osu_assets::{Resources, SkinLookup};
        let inst = std::path::Path::new(&a[1]);
        let res: Vec<Resources> = ["osu!gameplay.dll", "osu!ui.dll"].iter().map(|d| Resources::open(inst.join(d)).expect("open dll")).collect();
        let builtin: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &builtin, hires: true };
        let sprites = osu_render::skinned::Sprites::load(&skin).expect("default sprites");
        let (w, h) = (a.get(5).and_then(|s| s.parse().ok()).unwrap_or(1280), a.get(6).and_then(|s| s.parse().ok()).unwrap_or(720));
        let mods: i32 = std::env::var("OSU_MODS").ok().and_then(|v| v.parse().ok()).unwrap_or(0); // mod bitmask, e.g. 2048 = Auto
        let bm = load(&a[2]);
        // OSU_REPLAY=<file.osr>: play that replay (its mods win unless OSU_MODS is set); otherwise perfect play
        let scene = match std::env::var("OSU_REPLAY") {
            Ok(p) => {
                let r = osu_db::replay::parse_replay(&std::fs::read(p).expect("read replay")).expect("parse replay");
                let mods = if std::env::var("OSU_MODS").is_ok() { mods } else { r.score.mods };
                let mut t = 0i64;
                let inputs: Vec<_> = r.frames.iter().map(|f| { t += f.dt; osu_beatmap::judge::Input { t: t as i32, x: f.x, y: f.y, keys: f.keys & 15 } }).collect();
                Scene::with_replay(&bm, mods, &inputs, osu_beatmap::judge::Opts { version: r.score.version })
            }
            Err(_) => Scene::new(&bm, mods),
        };
        let buf = scene.render_skinned(a[3].parse().expect("time_ms"), w, h, &sprites);
        std::fs::write(&a[4], to_ppm(&buf, w, h)).expect("write");
        return;
    }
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
