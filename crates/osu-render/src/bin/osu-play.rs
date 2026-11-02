//! usage: osu-play <install-dir> [map.osu] [w h]      (needs `--features window`)
//! Without a map: title screen + menu (Play > Solo plays the track that is playing). With a map: straight into that map.
//! The window is resizable (frames are re-rendered at the new size). Z / X (or the mouse buttons) hit, Esc leaves. OSU_MODS=<bitmask> sets mods,
//! OSU_AUDIO_LATENCY=<ms> the assumed output latency (default 100).
//! Gameplay: input is polled every ~1 ms and judged live (`judge::Session`); a render thread records the draw list of the latest snapshot, the main thread submits it to the GPU (`osu_render::window`, GLES2); audio goes through `osu_audio::Engine`.
use osu_render::window::{KeyCode as Key, MouseButton, Window};
use osu_assets::{Resources, SkinLookup};
use osu_beatmap::judge::{Input, Opts, Session};
use osu_render::{menu, Scene};
use std::{path::{Path, PathBuf}, sync::{atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed}, mpsc, Arc, Mutex}, time::{Duration, Instant}};

struct Ctx<'a> { inst: &'a Path, builtin: &'a [&'a Resources], sprites: Arc<osu_render::skinned::Sprites>, mods: i32 }

impl Ctx<'_> {
    fn skin(&self) -> SkinLookup<'_> { SkinLookup { beatmap_dir: None, skin_dir: None, builtin: self.builtin, hires: true } }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.is_empty() { return eprintln!("usage: osu-play <install-dir> [map.osu] [w h]") }
    let map = a.get(1).filter(|s| s.ends_with(".osu")).cloned();
    let nums: Vec<usize> = a.iter().skip(1).filter_map(|s| s.parse().ok()).collect();
    let (w, h) = (nums.first().copied().unwrap_or(1280), nums.get(1).copied().unwrap_or(720));
    let inst = Path::new(&a[0]);
    let res: Vec<Resources> = ["osu!gameplay.dll", "osu!ui.dll"].iter().map(|d| Resources::open(inst.join(d)).expect("open dll")).collect();
    let builtin: Vec<&Resources> = res.iter().collect();
    let mods: i32 = std::env::var("OSU_MODS").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let ctx = Ctx { inst, builtin: &builtin, sprites: Arc::new(osu_render::skinned::Sprites::load(&SkinLookup { beatmap_dir: None, skin_dir: None, builtin: &builtin, hires: true }).expect("default sprites")), mods };
    let mut win = Window::new("osu!", w, h, &builtin).expect("window");
    if let Some(m) = map { game(&mut win, &ctx, Path::new(&m)); return }
    while let Some(m) = run_menu(&mut win, &ctx) {
        game(&mut win, &ctx, &m);
        while win.is_open() && win.is_key_down(Key::Escape) { win.update(); std::thread::sleep(Duration::from_millis(5)) }
    }
}

fn rng() -> usize { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() as usize ^ d.as_secs() as usize * 2654435761) }

/// Title screen + menu. `Some(map)` = Solo with the track that was playing; `None` = exit.
fn run_menu(win: &mut Window, ctx: &Ctx) -> Option<PathBuf> {
    win.set_title("osu!");
    let maps = menu::scan_maps(&ctx.inst.join("Songs"));
    let skin = ctx.skin();
    let sprites = menu::MenuSprites::load(&skin, ctx.builtin, 1 + (rng() % 7) as u32).expect("menu sprites");
    let bank = osu_audio::Bank::new(None, None, ctx.builtin);
    let t0 = Instant::now();
    let mut m = menu::Menu::new(sprites, 0.0);
    // random track, started at its preview point
    let mut idx = if maps.is_empty() { 0 } else { rng() % maps.len() };
    let pick = |idx: usize| (!maps.is_empty()).then(|| menu::load_track(&maps[idx % maps.len()])).flatten();
    let mut track = pick(idx);
    let mut engine = track.as_ref().map(|t| osu_audio::Engine::start(Some(t.pcm.clone()), t.preview_ms));
    let (mut paused, mut resume_at) = (false, 0.0f64);
    let mut last_click = 0.0;
    let _ = &mut last_click;
    loop {
        win.update();
        if !win.is_open() { return None }
        let now = t0.elapsed().as_secs_f64() * 1000.0;
        let (w, h) = win.get_size();
        if w == 0 || h == 0 { std::thread::sleep(Duration::from_millis(16)); continue }
        let mouse = win.get_mouse_pos();
        let down = win.get_mouse_down(MouseButton::Left);
        let mut keys = vec![];
        for (k, c) in [(Key::KeyP, 'p'), (Key::KeyE, 'e'), (Key::KeyO, 'o'), (Key::KeyQ, 'q'), (Key::Escape, '\x1b')] { if win.is_key_pressed(k) { keys.push(c) } }
        let song_ms = engine.as_ref().map_or(resume_at, |e| e.song_time());
        let len_ms = track.as_ref().map_or(0.0, |t| t.pcm.len() as f64 / 2.0 / 44.1);
        let audio = menu::Audio { track: track.as_ref(), song_ms, playing: engine.is_some() && !paused };
        let (sounds, action) = m.update(now, mouse, down, &keys, (w, h), &audio);
        if let Some(e) = &engine { e.hits(sounds.iter().filter_map(|s| bank.named(s)).map(|s| osu_audio::Hit { t: 0.0, s, vol: 1.0, pan: 0.0 }).collect()) }
        let mut next_track = None;
        match action {
            menu::Action::Solo => { if let Some(t) = &track { return Some(t.path.clone()) } }
            menu::Action::Exit => {}
            menu::Action::Next => next_track = Some(idx + 1),
            menu::Action::Prev => next_track = Some(idx + maps.len().max(1) - 1),
            menu::Action::TogglePause | menu::Action::Stop => {
                if let (Some(e), Some(t)) = (engine.as_mut(), &track) {
                    if action == menu::Action::Stop { e.stop(); engine = None; resume_at = t.preview_ms; paused = true }
                    else { resume_at = song_ms; e.stop(); engine = None; paused = true }
                } else if let Some(t) = &track {
                    engine = Some(osu_audio::Engine::start(Some(t.pcm.clone()), resume_at));
                    paused = false;
                }
            }
            menu::Action::None => {}
        }
        // the track ended: next one
        if engine.is_some() && len_ms > 0.0 && song_ms > len_ms - 200.0 { next_track = Some(idx + 1) }
        if let Some(n) = next_track {
            idx = n % maps.len().max(1);
            if let Some(mut e) = engine.take() { e.stop() }
            track = pick(idx);
            engine = track.as_ref().map(|t| osu_audio::Engine::start(Some(t.pcm.clone()), t.preview_ms));
            paused = false;
        }
        if m.exit_progress(now) == Some(1.0) { return None }
        win.present(&m.draw(now, (w, h), &ctx.sprites));
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn game(win: &mut Window, ctx: &Ctx, map_path: &Path) {
    let (mut w, mut h) = win.get_size();
    let mods = ctx.mods;
    let bm = osu_beatmap::parse(&String::from_utf8_lossy(&std::fs::read(map_path).expect("read map")));
    win.set_title(&format!("osu-play - {} - {}", bm.metadata.get("Title").map_or("", |s| s.as_str()), bm.metadata.get("Version").map_or("", |s| s.as_str())));
    let bank = osu_audio::Bank::new(map_path.parent(), None, ctx.builtin);

    let mut session = Session::new(&bm, mods, Opts::default());
    let first = bm.hit_objects.first().map_or(0, |o| o.time);
    let song_start = (first - 2000) as f64;
    let music = bm.general.get("AudioFilename").and_then(|f| osu_audio::decode_music(&map_path.parent().unwrap().join(f)));
    if music.is_none() { eprintln!("warning: no music decoded (ffmpeg / AudioFilename)") }
    let scene = Scene::from_judged(&bm, mods, session.snapshot(&bm, true));

    // render thread: always draws the latest snapshot it was handed
    let slot: Arc<Mutex<Option<(osu_beatmap::judge::Judged, i32)>>> = Arc::default();
    let (tx, rx) = mpsc::channel::<osu_render::draw::Canvas>();
    // current window size, read by the render thread (resizing re-renders at the new size instead of stretching)
    let size = Arc::new((AtomicUsize::new(w), AtomicUsize::new(h)));
    let size_r = size.clone();
    let (slot_r, quit) = (slot.clone(), Arc::new(AtomicBool::new(false)));
    let quit_r = quit.clone();
    let sprites = ctx.sprites.clone();
    let renderer = std::thread::spawn(move || {
        let mut scene = scene;
        while !quit_r.load(Relaxed) {
            let Some((j, t)) = slot_r.lock().unwrap().take() else { std::thread::sleep(Duration::from_millis(1)); continue };
            scene.update(j);
            let (w, h) = (size_r.0.load(Relaxed), size_r.1.load(Relaxed));
            if w == 0 || h == 0 { continue }
            // the draw list is recorded here; the main thread (which owns the GL context) only submits it
            if tx.send(scene.draw_skinned(t, w, h, &sprites)).is_err() { break }
        }
    });

    let engine = osu_audio::Engine::start(music, song_start);
    let mut sched = osu_audio::Scheduler::new(&bm);
    // OSU_PLAY_AUTO=1: perfect-play inputs instead of the mouse (smoke test / demo)
    let auto = std::env::var_os("OSU_PLAY_AUTO").map(|_| osu_beatmap::judge::auto_inputs(&bm, mods));
    let (mut last_in, mut last_snap, mut last_loops) = ((f32::NAN, f32::NAN, 0, i32::MIN), Instant::now(), Instant::now());
    let (mut done, mut failed, mut shown) = (false, false, false);
    let (mut frames, mut iters, mut stat) = (0u32, 0u32, Instant::now());
    let verbose = std::env::var_os("OSU_PLAY_STATS").is_some();
    let quit_at: i32 = std::env::var("OSU_PLAY_QUIT_AT").ok().and_then(|v| v.parse().ok()).unwrap_or(i32::MAX); // test hook: leave at this song time
    while win.is_open() && !win.is_key_down(Key::Escape) && engine.song_time() < quit_at as f64 {
        win.update();
        iters += 1;
        let t = engine.song_time().floor() as i32;
        let (nw, nh) = win.get_size();
        if (nw, nh) != (w, h) {
            (w, h) = (nw, nh);
            size.0.store(w, Relaxed);
            size.1.store(h, Relaxed);
        }
        let (mx, my) = win.get_mouse_pos();
        let (x, y) = Scene::screen_to_field(mx, my, w, h);
        let keys = (win.get_mouse_down(MouseButton::Left) as i32) | (win.get_mouse_down(MouseButton::Right) as i32) << 1 | (win.is_key_down(Key::KeyZ) as i32) * 5 | (win.is_key_down(Key::KeyX) as i32) * 10;
        let (x, y, keys) = if let Some(au) = &auto {
            let i = au.partition_point(|f| f.t <= t);
            let r = if i == 0 { (au[0].x, au[0].y, 0) } else if i == au.len() { (au[i - 1].x, au[i - 1].y, au[i - 1].keys) } else {
                let (p, q) = (au[i - 1], au[i]);
                let f = (t - p.t) as f32 / (q.t - p.t).max(1) as f32;
                (p.x + (q.x - p.x) * f, p.y + (q.y - p.y) * f, p.keys)
            };
            // the generated taps last 1 ms: hold any key that was down in the last 25 ms so the ~5 ms input poll cannot miss it
            let held = au[au.partition_point(|f| f.t < t - 25)..i].iter().fold(0, |k, f| k | f.keys);
            (r.0, r.1, r.2 | held)
        } else { (x, y, keys) };
        if !done && t >= session.t_start {
            // an input frame whenever the mouse / keys changed, plus a heartbeat so the cursor lerp never runs far ahead of a stale frame
            if (x, y, keys) != (last_in.0, last_in.1, last_in.2) || t - last_in.3 >= 8 {
                session.push(Input { t: t.max(last_in.3), x, y, keys });
                last_in = (x, y, keys, t.max(last_in.3));
            }
            session.advance_to(t + 1);
            engine.hits(sched.poll(&bm, &bank, session.events()));
            if last_loops.elapsed() >= Duration::from_millis(8) {
                engine.loops(osu_audio::live_loops(&bm, &bank, &session.open_follow(), session.last_spin(), t));
                last_loops = Instant::now();
            }
            if session.failed().is_some() && !failed {
                failed = true;
                engine.drop_music();
                engine.loops(vec![]);
                if let Some(s) = bank.named("failsound") { engine.hits(vec![osu_audio::Hit { t: 0.0, s, vol: 1.0, pan: 0.0 }]) }
            }
            if failed || t > session.t_end { done = true }
        }
        if (last_snap.elapsed() >= Duration::from_millis(14) && !(done && shown)) || (done && !shown) {
            *slot.lock().unwrap() = Some((session.snapshot(&bm, true), t.max(session.t_start)));
            last_snap = Instant::now();
            shown = done;
        }
        if let Some(cv) = rx.try_iter().last() { win.present(&cv); frames += 1 }
        if verbose && stat.elapsed() >= Duration::from_secs(2) {
            eprintln!("song {:>7} ms | {:.1} fps | {:.0} input polls/s | judged to {} | events {}", t, frames as f32 / stat.elapsed().as_secs_f32(), iters as f32 / stat.elapsed().as_secs_f32(), session.now(), session.events().len());
            (frames, iters, stat) = (0, 0, Instant::now());
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    quit.store(true, Relaxed);
    let _ = renderer.join();
    let j = session.snapshot(&bm, false);
    if let Some(e) = j.events.last() {
        println!("{} score {} | combo {} | accuracy {:.2}% | 300:{} 100:{} 50:{} miss:{}", if failed { "FAILED" } else { "finished" }, e.score, e.combo, j.accuracy_at(i32::MAX), e.n300, e.n100, e.n50, e.miss);
    }
}
