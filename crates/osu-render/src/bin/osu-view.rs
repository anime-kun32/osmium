//! usage: osu-view <map.osu> <time_ms> <out.ppm> [w h]      (headless frame dump)
//!        osu-view --skinned <install-dir> <map.osu> <time_ms> <out.ppm> [w h]   (real sprites from the install; out.ppm is gitignored)
//!        osu-view --video <install-dir> <map.osu> <out.mp4> [w h fps]   (perfect play + map audio via ffmpeg; no hitsounds)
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

fn video(a: &[String]) {
    use osu_assets::{Resources, SkinLookup};
    use std::io::Write;
    let inst = std::path::Path::new(&a[1]);
    let res: Vec<Resources> = ["osu!gameplay.dll", "osu!ui.dll"].iter().map(|d| Resources::open(inst.join(d)).expect("open dll")).collect();
    let builtin: Vec<&Resources> = res.iter().collect();
    let skin = SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &builtin, hires: true };
    let sprites = osu_render::skinned::Sprites::load(&skin).expect("default sprites");
    let n = |i: usize, d: usize| a.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    let (w, h, fps) = (n(4, 1280), n(5, 720), n(6, 60));
    let bm = load(&a[2]);
    let scene = Scene::new(&bm, 0);
    let first = bm.hit_objects.first().map_or(0, |o| o.time);
    let last = bm.hit_objects.iter().map(|o| match o.kind { osu_beatmap::Kind::Spinner { end_time } => end_time.max(o.time), _ => o.time }).max().unwrap_or(0);
    // shortcut: end of a trailing slider is not included, +4 s tail covers typical maps
    let (start, end) = ((first - 2000).max(0), last + 4000);
    let audio = std::path::Path::new(&a[2]).parent().unwrap().join(bm.general.get("AudioFilename").expect("AudioFilename"));
    let mut ff = std::process::Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{w}x{h}"), "-r", &fps.to_string(), "-i", "-"])
        .args(["-ss", &format!("{:.3}", start as f64 / 1000.0), "-i"]).arg(audio)
        .args(["-map", "0:v", "-map", "1:a", "-c:v", "libx264", "-preset", "fast", "-crf", "18", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"]).arg(&a[3])
        .stdin(std::process::Stdio::piped()).spawn().expect("spawn ffmpeg");
    let mut sink = ff.stdin.take().unwrap();
    let total = ((end - start) as usize * fps / 1000).max(1);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    for chunk in (0..total).collect::<Vec<_>>().chunks(threads * 2) {
        let frames: Vec<Vec<u8>> = std::thread::scope(|sc| {
            let hs: Vec<_> = chunk.chunks(2).map(|c| { let (scene, sprites) = (&scene, &sprites); sc.spawn(move || c.iter().map(|&i| {
                let buf = scene.render_skinned(start + (i * 1000 / fps) as i32, w, h, sprites);
                buf.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect::<Vec<u8>>()
            }).collect::<Vec<_>>()) }).collect();
            hs.into_iter().flat_map(|j| j.join().unwrap()).collect()
        });
        for f in frames { sink.write_all(&f).expect("ffmpeg pipe") }
        eprint!("\r{}/{total}", chunk.last().unwrap() + 1);
    }
    drop(sink);
    assert!(ff.wait().unwrap().success(), "ffmpeg failed");
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.first().map(String::as_str) == Some("--video") { return video(&a) }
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
