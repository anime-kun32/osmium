//! Video export (osmium's own; stable can't record): `osmium --render <replay.osr> <out.mp4> [options]` plays a replay back on a
//! simulated clock, the way the game shows a watched replay but with nothing to click (no replay overlay, no skip button), then shows its
//! results screen. Frames are drawn on the CPU (in parallel), optionally blended from several sub-frames, and encoded with the mixed
//! audio (music, hitsounds, the Player's sounds) by `ffmpeg`. Anything not given on the command line comes from the game's settings.
use super::*;
use osm_render::{draw::{Canvas, Cmd}, modselect};
use std::io::Write;

const USAGE: &str = "usage: osmium --render <replay.osr> <out.mp4> [options]
  --map <file.osu>             the beatmap (default: found in Songs/ by the replay's MD5)
  --size <w>x<h>               output size (default: Options > Video export, 1920x1080)
  --fps <n>                    output frame rate (default: Options > Video export, 60)
  --blend <n>                  frames blended into each output frame, for motion blur (default: Options > Video export, 1: off)
  --dim <0-100>                background dim (default: the map's / the game's setting)
  --storyboard on|off  --video on|off  --beatmap-skin on|off  --beatmap-hitsounds on|off   (default: the game's settings)
  --skin <name>                skin folder in Skins/ (default: the game's skin)
  --volume <0-100>  --music-volume <0-100>  --effects-volume <0-100>   (default: the game's volumes)
  --skip                       skip the intro, like pressing Skip (default: Options > Video export)
  --rate <x>                   the Double Time / Nightcore or Half Time speed the replay was played at (default 1.5 / 0.75)
  --results <seconds>          how long the results screen shows (default: Options > Video export, 5)
  --set <Key>=<Value>          any other game setting (osu!.<user>.cfg key) for this render, e.g. --set CursorSize=1.5";

/// ms of game time per 60 Hz frame (the rate stable's per-frame steps assume)
const FRAME_60: f64 = 1000.0 / 60.0;

fn arg_err(msg: &str) -> ! { fatal(&format!("{msg}\n{USAGE}")) }

/// "<w>x<h>", both even (H.264's 4:2:0) and at least 16.
fn parse_size(v: &str) -> Option<(usize, usize)> {
    v.split_once(['x', 'X']).and_then(|(w, h)| Some((w.trim().parse().ok()?, h.trim().parse().ok()?))).filter(|&(w, h): &(usize, usize)| w >= 16 && h >= 16 && w % 2 == 0 && h % 2 == 0)
}

pub fn run(a: &[String], inst: &Path) {
    if !osm_render::extras::enabled() { fatal("video export is an osmium feature, off with LEGACY set") }
    let (Some(osr), Some(out)) = (a.first().filter(|s| !s.starts_with("--")), a.get(1).filter(|s| !s.starts_with("--"))) else { arg_err("missing the replay or the output file") };
    // (the game starts exports in the background: they shouldn't take the CPU from it)
    #[cfg(unix)]
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
    let mut cfg = options::Cfg::load(inst);
    // the options panel's Video export settings, then the command line
    let (mut map, mut size, mut fps, mut blend, mut skip_intro, mut results) = (None::<PathBuf>, parse_size(cfg.str("RenderResolution").unwrap_or("")),
        cfg.num("RenderFps", 60.0).clamp(1.0, 1000.0) as u32, cfg.num("RenderBlend", 1.0).clamp(1.0, 64.0) as u32, cfg.bool("RenderSkipIntro", false), cfg.num("RenderResults", 5.0).clamp(0.0, 3600.0));
    // storyboard, video, beatmap skin, beatmap hitsounds; dim
    let (mut vis, mut dim): ([Option<bool>; 4], Option<f64>) = ([None; 4], None);
    // the replay's DT / NC / HT speed (osmium's custom speeds; an .osr has no place for it)
    let mut rate = None::<f64>;
    let mut i = 2;
    while i < a.len() {
        let (flag, v) = (a[i].as_str(), a.get(i + 1).map(String::as_str));
        let val = || v.unwrap_or_else(|| arg_err(&format!("{flag} needs a value")));
        let num = |lo: f64, hi: f64| val().parse::<f64>().ok().filter(|n| (lo..=hi).contains(n)).unwrap_or_else(|| arg_err(&format!("{flag}: a number from {lo} to {hi}")));
        let on = || match val() { "on" | "1" | "true" | "yes" => true, "off" | "0" | "false" | "no" => false, _ => arg_err(&format!("{flag}: on or off")) };
        match flag {
            "--skip" => { skip_intro = true; i += 1; continue }
            "--map" => map = Some(PathBuf::from(val())),
            "--size" => size = Some(parse_size(val()).unwrap_or_else(|| arg_err("--size: <w>x<h>, both even"))),
            "--fps" => fps = num(1.0, 1000.0) as u32,
            "--blend" => blend = num(1.0, 64.0) as u32,
            "--dim" => dim = Some(num(0.0, 100.0)),
            "--storyboard" => vis[0] = Some(on()),
            "--video" => vis[1] = Some(on()),
            "--beatmap-skin" => vis[2] = Some(on()),
            "--beatmap-hitsounds" => vis[3] = Some(on()),
            "--results" => results = num(0.0, 3600.0),
            "--rate" => rate = Some(num(0.5, 2.0)),
            "--skin" => cfg.set("Skin", val().to_string()),
            "--volume" => cfg.set("VolumeUniversal", (num(0.0, 100.0) as i32).to_string()),
            "--music-volume" => cfg.set("VolumeMusic", (num(0.0, 100.0) as i32).to_string()),
            "--effects-volume" => cfg.set("VolumeEffect", (num(0.0, 100.0) as i32).to_string()),
            "--set" => { let (k, x) = val().split_once('=').unwrap_or_else(|| arg_err("--set: <Key>=<Value>")); cfg.set(k.trim(), x.trim().to_string()) }
            _ => arg_err(&format!("unknown option {flag}")),
        }
        i += 2;
    }
    let (w, h) = size.unwrap_or((1920, 1080));
    load_volumes(&cfg);

    let r = std::fs::read(osr).ok().and_then(|b| osm_db::parse_osr(&b).ok()).unwrap_or_else(|| fatal(&format!("can't read the replay {osr}")));
    if r.frames.is_empty() { fatal("the replay has no frames") }
    eprintln!("osmium: looking up the beatmap");
    let sets = osm_render::select::scan(inst, "Title");
    let diff = match &map {
        Some(p) => sets.iter().flatten().find(|d| d.path == *p).cloned(),
        None => sets.iter().flatten().find(|d| map_md5(d) == r.score.beatmap_md5).cloned(),
    };
    let map_path = map.or_else(|| diff.as_ref().map(|d| d.path.clone())).unwrap_or_else(|| fatal("the replay's beatmap isn't in Songs/ (give it with --map)"));

    // a watched replay: its own mods (without Auto / Cinema), speed (stable's unless given) and seed
    let mods = r.score.mods & !(modselect::AUTO | modselect::CINEMA);
    let (dt, ht) = osm_beatmap::score::STABLE_RATES;
    let (dt, ht) = match rate { Some(x) if mods & modselect::HT != 0 => (dt, x), Some(x) => (x, ht), None => (dt, ht) };
    osm_beatmap::score::set_rates(dt, ht);
    PLAY_SEED.store(r.seed, Relaxed);
    let src = osm_beatmap::decode(&std::fs::read(&map_path).unwrap_or_else(|_| fatal("can't read the beatmap")));
    let folder = map_path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let osb = read_osb(&src, &folder).map(|b| osm_beatmap::decode(&b));
    let mut bm = osm_beatmap::parse_with(&src, &osm_beatmap::Load { hard_rock: mods & modselect::HR != 0, storyboard: osb.as_deref() });
    if bm.load_error.is_some() || bm.hit_objects.is_empty() || bm.timing_points.is_empty() { fatal("can't load the beatmap") }
    let map_mode = bm.general.get("Mode").and_then(|m| m.trim().parse::<i32>().ok()).unwrap_or(0);
    // an osu! map plays in the replay's mode (a convert)
    let mode = if map_mode == 0 { r.score.mode as i32 } else { map_mode };
    let (taiko, catch, mania) = (mode == 1, mode == 2, mode == 3);

    // the skin and its sprites (the map's own images too, unless beatmap skins are off)
    let res: &'static [Resources] = Box::leak(osm_assets::builtin().into_boxed_slice());
    let builtin: &'static [&'static Resources] = Box::leak(res.iter().collect::<Vec<_>>().into_boxed_slice());
    let skin_dir = skin_dir(inst, &cfg);
    if cfg.str("Skin").is_some_and(|s| s != "Default" && !s.is_empty()) && skin_dir.is_none() { eprintln!("osmium: skin {:?} not found, using the default skin", cfg.str("Skin").unwrap_or("")) }
    let skin = SkinLookup { beatmap_dir: None, skin_dir: skin_dir.clone(), builtin, hires: use_hires(h, &cfg, i32::MAX) };
    let skin_cursor = cfg.bool("UseSkinCursor", false);
    let base_sprites = osm_render::skinned::Sprites::load_with(&skin, skin_cursor).unwrap_or_else(|| fatal("can't load the skin"));
    let mut vs = match diff.as_ref().map(|d| d.db_visual) {
        Some([s, k, b, v, true]) => osm_render::visual::Settings::from_map(&cfg, [s, k, b, v], None),
        _ => osm_render::visual::Settings::from_cfg(&cfg),
    };
    if let Some(d) = dim { vs.dim = d }
    for (k, on) in vis.iter().enumerate() { if let Some(on) = on { *[&mut vs.storyboard_off, &mut vs.video_off, &mut vs.skin_off, &mut vs.hitsounds_off][k] = !on } }
    let map_skin = SkinLookup { beatmap_dir: (!vs.skin_off).then(|| folder.clone()), skin_dir: skin_dir.clone(), builtin, hires: skin.hires };
    let sprites = if vs.skin_off { base_sprites } else { osm_render::skinned::Sprites::load_with(&map_skin, skin_cursor).unwrap_or(base_sprites) };
    let binds = osm_render::bindings::Bindings::load(&cfg);
    let sample_dir = skin_dir.clone().filter(|_| cfg.bool("SkinSamples", true));
    let bank = osm_audio::Bank::new((!vs.hitsounds_off).then_some(folder.as_path()), sample_dir.as_deref(), builtin);
    bank.preload_map(&bm);
    // the Player's own sounds (skin, then built in)
    let ui = osm_audio::Bank::new(None, sample_dir.as_deref(), builtin);
    let named = |n: &str| bank.map_file(n).or_else(|| ui.named(n));

    // the music, decoded whole first (the render waits for nothing)
    let music = bm.general.get("AudioFilename").and_then(|f| osm_audio::Music::open(&folder.join(f))).unwrap_or_else(|| fatal("can't load the beatmap's audio"));
    while !music.decoded() { std::thread::sleep(Duration::from_millis(5)) }
    // stable's loader ends spinners 50 ms before the track's end
    bm.clamp_spinner_ends(music.len_ms() as i32);

    // the replay's frames (a mania frame's x is the key value: back to held columns)
    let stage_cfg = mania.then(|| osm_render::mania::StageConfig::new(&sprites.ini, osm_beatmap::mania::keys(&bm, mods)));
    let inputs: Vec<Input> = r.frames.iter().map(|f| match &stage_cfg {
        Some(c) => {
            let st = osm_beatmap::mania::Stage::new(osm_beatmap::mania::keys(&bm, mods), c.split(mods), c.special);
            Input { t: f.time, x: 0.0, y: f.y, keys: scores::mania_keys(f.x as i32, st.columns, st.special_right()) & ((1 << st.columns) - 1) }
        }
        None => Input { t: f.time, x: f.x, y: f.y, keys: f.buttons },
    }).collect();
    let bpm_scale = cfg.bool("ManiaSpeedBPMScale", false);
    let mut speed = { let v = cfg.num("ManiaSpeed", 12.0).clamp(1.0, 40.0) as i32; if v == 1 { 12 } else { v } };
    let mut relative_speed = osm_beatmap::mania::relative_speed(&bm, mods, speed, bpm_scale);
    let mania_opts = stage_cfg.as_ref().map(|c| osm_beatmap::judge::ManiaOpts { relative_speed, hit_position: c.hit_position, split: c.split(mods), special: c.special, seed: PLAY_SEED.load(Relaxed) });
    let catch_colours: Vec<(u8, u8, u8)> = if !vs.skin_off && bm.has_colours { (1..=8).filter_map(|i| bm.colours.get(&format!("Combo{i}")).copied()).collect() }
        else { Some(sprites.ini.combo_colours()).filter(|c| !c.is_empty()).unwrap_or_else(|| vec![(255, 192, 0), (0, 202, 0), (18, 124, 255), (242, 24, 57)]) };
    let catch_opts = catch.then_some(osm_beatmap::judge::CatchOpts { combo_colours: catch_colours.len() });
    let mut session = Session::new(&bm, mods, Opts { version: r.score.version, window_height: h as u32, mania: mania_opts, catch: catch_opts, taiko, ..Opts::default() });
    if let Some(e) = session.mania_load_error().or(session.catch_load_error()) { fatal(&format!("can't load the beatmap: {e}")) }
    session.replay = true;
    for &f in &inputs { session.push(f) }

    let first = bm.hit_objects.first().map_or(0, |o| o.time);
    let sb = osm_beatmap::storyboard::parse(&src, osb.as_deref());
    let preempt = first - session.t_start - 1;
    let song_start = osm_render::skip::song_start_in(&bm, preempt, sb.earliest, mania);
    let skip_to = osm_render::skip::target(&bm, song_start, preempt).filter(|_| skip_intro && song_start <= 0);

    // the scene, set up as the game's Player sets it up for a watched replay
    // shortcut: the in-game leaderboard the game shows when watching isn't drawn; port the game's `make_board` (local scores) here if wanted
    let mut scene = Scene::from_judged(&bm, mods, session.snapshot(&bm, true));
    let mut frames_sent = session.input_count();
    scene_options(&mut scene, &cfg);
    scene.beatmap_skin = !vs.skin_off;
    scene.lead_in = -song_start;
    (scene.key_overlay, scene.key_overlay_on_top, scene.mod_icons_stay, scene.mouse_lamps) = (true, true, true, true);
    scene.interface = cfg.bool("ShowInterface", true);
    scene.mod_icons_at = Some(0.0);
    let cs = osm_beatmap::difficulty::adjust(bm.difficulty.get("CircleSize").copied().unwrap_or(5.0), 1.3, mods);
    let auto_size = if cfg.bool("AutomaticCursorSizing", false) && mode == 0 { 1.0 - 0.7 * (cs - 4.0) as f32 / 5.0 } else { 1.0 };
    osm_render::skinned::set_cursor_size(cfg.num("CursorSize", 1.0).clamp(0.1, 2.0) as f32 * auto_size);
    let player = Some(r.score.player.clone()).filter(|p| !p.trim().is_empty()).unwrap_or_else(|| "Guest".into());
    if let Some(l) = sprites.layout.as_ref() {
        let stars_pp = if l.wants_difficulty() { std::fs::read(&map_path).ok().and_then(|b| osm_beatmap::pp::best(&b, mode, mods)) } else { None };
        scene.set_hud_info(&bm, show_unicode(&cfg), diff.as_ref().map_or(0, |d| d.status), stars_pp, player.clone(), None, None);
        if l.places(["osu", "taiko", "fruits", "mania"][mode.clamp(0, 3) as usize], osm_render::hud_layout::Kind::Pp).iter().any(|p| *p != osm_render::hud_layout::Place::Native) {
            scene.set_live_pp(std::fs::read(&map_path).ok().map(|b| osm_beatmap::pp::LiveFeed::spawn(b, mode, mods)));
        }
    }
    if let Some(c) = &stage_cfg {
        let split = c.split(mods);
        let lay = osm_render::mania::layout(c, split, w as f32 / (h as f32 / 480.0));
        let ms = osm_render::mania::ManiaSprites::load(&map_skin, c, &lay, osm_beatmap::mania::is_native(&bm));
        let mut m = osm_render::mania::ManiaScene::new(&bm, session.mania_notes(), c.clone(), ms, split, relative_speed);
        m.key_names = osm_render::mania::column_keys(&cfg, c, &lay, split).iter().map(|k| k.iter().map(|n| osm_render::bindings::display(n)).collect::<Vec<_>>().join("\n")).collect();
        m.labels_from = Some(0.0);
        m.no_barlines = cfg.bool("IgnoreBarline", false);
        (m.combo_burst, m.burst_random) = (cfg.bool("ComboBurst", false), sprites.ini.bool("ComboBurstRandom", false));
        scene.set_mania(Some(m));
    }
    let catcher_width = osm_beatmap::catch::catcher_width(&bm, mods, h as u32);
    if catch {
        let cs = osm_beatmap::difficulty::cs_scale(bm.difficulty.get("CircleSize").copied().unwrap_or(5.0), mods);
        scene.set_catch(Some(osm_render::catch::CatchScene::new(session.catch_objects(), osm_render::catch::CatchSprites::load(&map_skin, &sprites.ini), &catch_colours, cs, mods, catcher_width)));
    }
    if taiko {
        let windows = osm_beatmap::taiko::judge::Judge::new(&bm, mods, vec![]).windows();
        let mut ts = osm_render::taiko::TaikoScene::new(&bm, session.taiko_objects(), osm_render::taiko::TaikoSprites::load(&map_skin, &sprites.ini), mods, windows);
        ts.storyboard = sb.sprites.len() >= 10;
        ts.key_names = [TAIKO_INNER_LEFT, TAIKO_INNER_RIGHT, TAIKO_OUTER_LEFT, TAIKO_OUTER_RIGHT].map(|k| osm_render::bindings::display(binds.key(k)));
        scene.set_taiko(Some(ts));
    }

    // the background: the map's image, storyboard and video
    let (bg_path, bg_offset) = bm.event_images.iter().rev().filter(|e| !e.video).find_map(|e| Some((osm_render::storyboard::find_ci(&folder, &e.file)?, e.offset?)))
        .map_or((None, (0, 0)), |(p, o)| (Some(p), if o == (1, 1) { (0, 0) } else { o }));
    let no_fun = cfg.bool("IHateHavingFun", false);
    let img = bg_path.and_then(|p| std::fs::read(p).ok()).and_then(|b| osm_assets::decode_png(&b).or_else(|| osm_assets::decode_jpeg(&b))).map(Arc::new);
    let mut bg = osm_render::playbg::PlayBg::new(img, &scene, bm.breaks.clone(), vs.dim, no_fun);
    bg.offset = (bg_offset.0 as f32, bg_offset.1 as f32);
    bg.burst_k = if scene.combo_burst { 0.8 } else { 0.4 };
    bg.scale_mode = match cfg.str("ScaleMode") { Some("Letterbox" | "0") => 0, Some("WidescreenAlways" | "2") => 2, _ => 1 };
    bg.loaded = true;
    bg.title = (map_mode != 1 && bm.metadata.get("Title").map(String::as_str) != Some("osu! tutorial"))
        .then(|| diff.as_ref().map(|d| d.title_font.clone()).filter(|f| !f.is_empty())).flatten()
        .map(|font| osm_render::title::SongTitle::new(&font, builtin, h as f32));
    if sb.has_sprites() || !sb.videos.is_empty() {
        let sb_skin = osm_render::storyboard::SkinSprites { skin_dir: skin_dir.clone(), builtin, game_dir: inst.to_path_buf(), beatmap_skin_off: vs.skin_off };
        let mut b = osm_render::storyboard::Board::new(sb.clone(), &bm, &folder, Some(sb_skin), skin.find("masking-border"), true);
        b.enabled = !vs.storyboard_off;
        b.video_on = !vs.video_off && cfg.bool("Video", true);
        if let Some(v) = b.video.as_mut() { v.video.rate = osm_beatmap::score::to_rate(1.0, mods); v.video.wait = true }
        bg.sb = Some(b);
    }
    let mut epilepsy = bm.general.get("EpilepsyWarning").is_some_and(|v| v.starts_with('1')).then(|| skin.find_in("epilepsy", osm_assets::Source::Builtin)).flatten()
        .map(|f| Epilepsy { img: Arc::new(f.img), scale: f.scale, start: 0.0, out: None });

    // the clock: the music position `pos` runs at the mod's speed; song time = its rounded value minus the map's offsets (the
    // universal offset is the player's hardware latency, nothing to make up for in a file)
    let clock_offset = (if bm.format_version < 5 { 24.0 } else { 0.0 } + diff.as_ref().map_or(0, |d| d.offsets.0 + d.offsets.1) as f64).trunc();
    let (tempo, freq) = if mods & modselect::NC != 0 { (1.0, osm_beatmap::score::rate(mods)) } else { (osm_beatmap::score::rate(mods), 1.0) };
    // shortcut: the skip lands exactly on the skip point (the game adds stable's random −80..90 ms) so renders repeat exactly
    let start_at = skip_to.unwrap_or(song_start) as f64;
    if skip_to.is_some() { session.skip(song_start, start_at as i32); if let Some(e) = epilepsy.as_mut() { e.skip(0.0) } }
    let mut pos = start_at + clock_offset;
    let mut mix = osm_audio::Mixer::with_speed(Some(music.clone()), pos, tempo, freq);
    // the sound effect stream (plays on while the music is held)
    let mut sfx = osm_audio::Mixer::new(None, 0.0);
    let music_hz = music.native_hz() as f32;

    let mut sched = osm_audio::Scheduler::new(&bm);
    sched.sample_rate = osm_audio::samples_rate(&bm, mods);
    let mut nightcore = (mods & modselect::NC != 0).then(|| osm_audio::NightcoreBeat::new(&bm));
    let mut countdown: Vec<(i32, &str, Option<&str>)> = if skip_to.is_some() { vec![] } else { osm_render::countdown::Countdown::new(&bm).map_or(vec![], |c| c.sounds().to_vec()) };
    let countdown_fallback = bank.map_file("count3s").or_else(|| ui.named("count3s")).is_none();
    let sb_samples: std::collections::HashMap<String, Option<Arc<osm_audio::Sample>>> = sb.samples.iter().map(|x| (x.path.clone(),
        osm_render::storyboard::find_ci(&folder, &x.path).and_then(|p| std::fs::read(p).ok()).and_then(|b| osm_audio::decode(&b)).map(Arc::new))).collect();
    let mut sb_played = vec![false; sb.samples.len()];
    let spinner_spans = if catch || taiko { vec![] } else { osm_beatmap::judge::spinner_spans(&bm) };
    let custom_burst = sprites.ini.int_list("CustomComboBurstSounds");
    let taiko_native = map_mode == 1;
    let objects = scene.object_info();

    // ffmpeg: the frames to a video-only file, muxed with the audio at the end
    let tmp = std::env::temp_dir().join(format!("osmium-render-{}", std::process::id()));
    let (video_tmp, audio_tmp) = (tmp.with_extension("mkv"), tmp.with_extension("f32le"));
    let mut ff = osm_assets::command("ffmpeg").args(["-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{w}x{h}"), "-r", &fps.to_string(), "-i", "-"])
        .args(["-c:v", "libx264", "-preset", "medium", "-crf", "18", "-pix_fmt", "yuv420p"]).arg(&video_tmp)
        .stdin(std::process::Stdio::piped()).spawn().unwrap_or_else(|e| fatal(&format!("can't run ffmpeg ({e}); it must be installed for video export")));
    let mut video_out = ff.stdin.take().unwrap();
    let mut audio_out = std::io::BufWriter::new(std::fs::File::create(&audio_tmp).unwrap_or_else(|e| fatal(&format!("can't write {}: {e}", audio_tmp.display()))));
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut batch: Vec<Canvas> = vec![];
    let mut written = 0usize;
    // rasters a batch in parallel, blends each `blend` sub-frames into one and sends the frames to ffmpeg
    let mut flush = |batch: &mut Vec<Canvas>, written: &mut usize| {
        let bufs: Vec<Vec<u32>> = std::thread::scope(|sc| {
            let per = batch.len().div_ceil(threads).max(1);
            let hs: Vec<_> = batch.chunks(per).map(|c| sc.spawn(move || c.iter().map(Canvas::raster).collect::<Vec<_>>())).collect();
            hs.into_iter().flat_map(|j| j.join().unwrap()).collect()
        });
        batch.clear();
        for group in bufs.chunks(blend as usize) {
            if video_out.write_all(&blend_rgb(group, w * h)).is_err() { fatal("ffmpeg stopped taking frames") }
            *written += 1;
        }
    };

    // Player state (as in the game's play loop, replay mode)
    let (mut now, mut audio_frames) = (0.0f64, 0usize);
    let sub_ms = 1000.0 / (fps * blend) as f64;
    let mut subs = 0u64;
    let mut next_sub = 0.0f64;
    let mut sixty_clock = osm_beatmap::judge::SixtyClock::default();
    let mut gclock = osm_render::skinned::GameClock::default();
    let mut layers = (0.0f32, 0.0f32, 1.0f32);
    let (mut done, mut passed, mut passed_at) = (false, false, f64::INFINITY);
    let mut completed: Option<i32> = None;
    let mut fail: Option<Fail> = None;
    let mut fail_alpha_from = None;
    // Easy's recovery: (display HP, last step, knob pulse start), lives seen used
    let mut recovery: (Option<(f32, f64, f64)>, usize) = (None, 0);
    let mut fl_t = 0.0;
    let mut flashlight = (mods & modselect::FL != 0 && !mania).then(|| osm_render::flashlight::Flashlight::new((w as f32, h as f32)));
    let mut sparkles = osm_render::sparkles::Sparkles::new(0.0);
    let mut sparkle_seen = 0;
    let (mut mania_sounds, mut catch_sounds, mut taiko_drums, mut taiko_results) = (0usize, 0usize, 0usize, 0usize);
    // combo-burst sounds: events scanned, bursts played, next `comboburst-N`, combo the custom list last checked
    let (mut burst, mut custom_last) = ((0usize, 0usize, 0u32), -1);
    let (mut section, mut passing, mut sb_last) = ((0usize, None::<(i32, bool)>), true, i32::MIN);
    let (mut last_loops, mut catch_last) = (f64::NEG_INFINITY, None::<f64>);
    let bloom = cfg.bool("Shaders", false);
    let softening = bloom && cfg.bool("BloomSoftening", false);
    // the screen transition (level, state) as the game's: fading in from black now; music level (percent)
    let (mut fade_v, mut fade_st, mut music_k) = (140.0f64, Fade::In, 100.0f64);
    let mut ranking: Option<(osm_render::ranking::Ranking, f64)> = None;
    let mut fail_menu_at = None::<f64>;
    let mut t = start_at as i32;
    let knob = |r: &Option<(f32, f64, f64)>, now: f64| r.map(|(_, _, p)| 1.2 - 0.4 * ((now - p) / 150.0).clamp(0.0, 1.0) as f32);
    let r_px = h as f32 / 480.0;
    let field_px = |x: f32, y: f32| ((w as f32 - 512.0 * r_px) / 2.0 + x * r_px, (h as f32 - 384.0 * r_px) / 4.0 * 3.0 - 16.0 * r_px + y * r_px);
    let hit = |s: Arc<osm_audio::Sample>| osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan: 0.0 };
    eprintln!("osmium: rendering {}x{} at {fps} fps{} to {out}", w, h, if blend > 1 { format!(" ({blend} frames blended)") } else { String::new() });

    loop {
        // ---- one update at `now` (the play's, until the results screen) ----
        if ranking.is_none() {
            t = match &fail { Some(f) => f.song_at(now), None => pos.round_ties_even() - clock_offset }.floor() as i32;
            let sixty = sixty_clock.tick(now);
            let (span_from, span_to) = session.active_span();
            let in_break = bm.breaks.iter().any(|b| (b.0..=b.1).contains(&t));
            let break_mode = in_break || !(span_from..=span_to).contains(&t);
            // the countdown and Nightcore's beat (song-time sample queue: the music's stream)
            while let Some(&(at, name, fallback)) = countdown.first().filter(|c| c.0 <= t) {
                countdown.remove(0);
                if let Some(s) = named(if countdown_fallback { fallback.unwrap_or(name) } else { name }).filter(|_| t - at < 400) { mix.play(&hit(s)) }
            }
            if let Some(nc) = nightcore.as_mut() { for n in nc.update(&bm, t) { if let Some(s) = bank.named(n) { mix.play(&hit(s)) } } }
            // a watched mania replay's scroll speed (its frames' y)
            if mania {
                if let Some(f) = inputs.partition_point(|i| i.t <= t).checked_sub(1).map(|k| inputs[k]).filter(|f| f.y > 0.0) {
                    let bpm_k = osm_beatmap::mania::relative_speed(&bm, mods, 1, bpm_scale);
                    relative_speed = if (20141029..20151010).contains(&r.score.version) { speed = (f.y as f64).round().clamp(1.0, 40.0) as i32; speed as f64 * bpm_k } else { f.y as f64 };
                }
            }
            if !done && (t >= session.t_start || catch || taiko) {
                session.sixty_now = Some(sixty);
                session.elapsed_now = Some(now - catch_last.unwrap_or(now));
                catch_last = Some(now);
                session.advance_to(t + 1);
                let rate = osm_audio::samples_rate(&bm, mods);
                let hits: Vec<osm_audio::Hit> = if let Some(play) = session.mania_play() {
                    let cols = play.columns.max(1) as f32;
                    let v = play.sounds[mania_sounds.min(play.sounds.len())..].iter().flat_map(|&(_, i, which)| {
                        let n = &play.notes[i];
                        osm_audio::mania_hits(&bm, &bank, n, which == osm_beatmap::mania::judge::Sound::Head, ((n.column as f32 + 1.0) / cols - 0.5) * 0.8, rate)
                    }).collect();
                    mania_sounds = play.sounds.len();
                    v
                } else if catch {
                    let objs = session.catch_objects();
                    let v = session.catches()[catch_sounds.min(session.catch_count())..].iter().flat_map(|c| osm_audio::catch_hits(&bm, &bank, &objs[c.obj], c.caught, c.throw, rate)).collect();
                    catch_sounds = session.catch_count();
                    v
                } else if taiko {
                    let mut v: Vec<osm_audio::Hit> = session.taiko_drums()[taiko_drums..].iter().flat_map(|d| osm_audio::taiko_drum(&bm, &bank, d.t, d.keys, taiko_native, rate)).collect();
                    taiko_drums = session.taiko_drums().len();
                    let (objs, ev) = (session.taiko_objects(), session.events());
                    v.extend(ev[taiko_results.min(ev.len())..].iter().filter(|e| e.part == osm_beatmap::judge::Part::Circle).flat_map(|e| osm_audio::taiko_result(&bm, &bank, &objs[e.obj], e.code, taiko_native, rate)));
                    taiko_results = ev.len();
                    v
                } else { sched.poll(&bm, &bank, session.events()) };
                for x in &hits { mix.play(x) }
                // Easy spent a life: the music holds while the bar refills
                if session.recoveries() > recovery.1 {
                    recovery = (Some((session.snapshot(&bm, true).hp_display_at(t) as f32, now, now)), session.recoveries());
                    if let Some(s) = named("readys") { sfx.play(&hit(s)) }
                }
                // combo-burst and combo-break sounds
                if session.events().len() != burst.0 {
                    let ev = session.events();
                    for k in burst.0..ev.len() {
                        let (prev, combo) = (if k == 0 { 0 } else { ev[k - 1].combo }, ev[k].combo);
                        if combo <= prev || combo == custom_last { continue }
                        custom_last = combo;
                        if let Some(s) = net_binary_search(&custom_burst, combo).and_then(|i| named(&format!("comboburst-{i}"))) { sfx.play(&hit(s)) }
                    }
                    let breaks = ev[burst.0.saturating_sub(1)..].windows(2).filter(|w| w[0].combo > 20 && w[1].combo == 0).count();
                    if let Some(s) = named("combobreak").filter(|_| mods & (128 | 8192) == 0) { for _ in 0..breaks { sfx.play(&hit(s.clone())) } }
                    burst.0 = ev.len();
                    let rate = osm_beatmap::score::to_rate(1.0, mods);
                    let n = if mania { osm_beatmap::judge::combo_bursts_mania(osm_beatmap::judge::update_combos(session.events()), rate).len() }
                        else { osm_beatmap::judge::combo_bursts(osm_beatmap::judge::update_combos(session.events()), &spinner_spans, rate).len() };
                    for _ in burst.1..n {
                        if !custom_burst.is_empty() { continue }
                        let s = named(&format!("comboburst-{}", burst.2)).inspect(|_| burst.2 += 1)
                            .or_else(|| if burst.2 > 0 { burst.2 = 1; named("comboburst-0") } else { named("comboburst") });
                        if let Some(s) = s { sfx.play(&hit(s)) }
                    }
                    burst.1 = n;
                }
                // section pass / fail
                while let Some(&(s, e)) = bm.breaks.get(section.0).filter(|b| t >= b.0 && bm.metadata.get("Title").map(String::as_str) != Some("osu! tutorial")) {
                    section.0 += 1;
                    if s <= first || session.failed().is_some() { continue }
                    let pass = session.snapshot(&bm, true).hp_at(s) >= if mania { 160.0 } else { 100.0 };
                    passing = pass;
                    if let Some(at) = osm_render::skinned::section_time(s, e).filter(|_| !mania) { section.1 = Some((at + osm_render::skinned::section_sound(pass), pass)) }
                }
                // storyboard samples (Fail-layer ones only while failing, Pass-layer ones while passing)
                if t > sb_last {
                    for (k, x) in sb.samples.iter().enumerate() {
                        let layer_ok = match x.layer { osm_beatmap::storyboard::Layer::Fail => !passing, osm_beatmap::storyboard::Layer::Pass => passing, _ => true };
                        if sb_played[k] || x.time > t || x.time <= t - 400 || !layer_ok { continue }
                        sb_played[k] = true;
                        if let Some(Some(s)) = sb_samples.get(&x.path) { mix.play(&osm_audio::Hit { rate: osm_audio::samples_rate(&bm, mods), t: 0.0, s: s.clone(), vol: x.volume as f32 / 100.0, pan: 0.0 }) }
                    }
                }
                sb_last = t;
                if let Some((at, pass)) = section.1.filter(|d| t >= d.0) {
                    section.1 = None;
                    if let Some(s) = named(if pass { "sectionpass" } else { "sectionfail" }).filter(|_| t < at + 500) { mix.play(&hit(s)) }
                }
                if now - last_loops >= 8.0 {
                    if let Some(play) = session.mania_play() {
                        let slide = play.slides.last().filter(|&&(_, from)| !play.slide_stops.iter().any(|&s| s >= from));
                        mix.set_loops(slide.and_then(|&(i, from)| osm_audio::mania_slide(&bm, &bank, &play.notes[i], from)).into_iter().collect());
                    } else {
                        let follow: Vec<_> = session.open_follow().into_iter().map(|(oi, from)| (oi, from, session.ball(oi, t).map_or(256.0, |p| p.0))).collect();
                        mix.set_loops(osm_audio::live_loops(&bm, &bank, &follow, session.last_spin(), t));
                    }
                    last_loops = now;
                }
                // the fail: loops stop, `failsound`, the music slows down (Perfect restarts the map in the game: the video ends there)
                if session.failed().is_some() && fail.is_none() {
                    if mods & modselect::PF != 0 { fail_menu_at = Some(now) } else {
                        fail = Some(Fail { freq: music_hz as f64, initial: music_hz as f64, tempo, rate: tempo * freq, ticks: 0, last: now, song: t as f64, t0: now });
                        mix.set_loops(vec![]);
                        if let Some(s) = bank.map_named("failsound") { sfx.play(&hit(s)) }
                    }
                }
                if fail.is_some() || t > session.t_end { done = true }
            }
            if !passed && fail.is_none() && recovery.0.is_none() && t > session.t_end - 300 && (!taiko || session.completed()) {
                (passed, passed_at, completed) = (true, now, Some(t));
                sparkles.completed = Some(now);
            }
            if let Some(f) = fail.as_mut() { if fail_menu_at.is_none() && f.advance(now, |r| mix.set_rate(r)) { fail_menu_at = Some(now) } }
            // the results come once the play is over and the storyboard ended
            if done && fail.is_none() && fade_st == Fade::Idle && t >= session.t_end - 500 + 3000 && t >= sb.end - 500 { fade_st = Fade::Out }
            // the replay cursor (window px) and keys
            let cursor = if mode == 0 {
                let k = inputs.partition_point(|i| i.t <= t);
                let (x, y) = match (k.checked_sub(1).map(|i| inputs[i]), inputs.get(k)) {
                    (Some(p), Some(n)) if n.t > p.t => { let f = (t - p.t) as f32 / (n.t - p.t) as f32; (p.x + (n.x - p.x) * f, p.y + (n.y - p.y) * f) }
                    (Some(p), _) => (p.x, p.y),
                    (None, n) => n.map_or((256.0, 192.0), |n| (n.x, n.y)),
                };
                (field_px(x, y), k.checked_sub(1).map_or(0, |i| inputs[i].keys))
            } else { ((-1e4, -1e4), 0) };
            if let Some(fl) = flashlight.as_mut() {
                let combo = session.events().last().map_or(0, |e| e.combo);
                match session.catcher() {
                    Some(c) => fl.step_catch(now - fl_t, ((w as f32 - 512.0 * r_px) / 2.0 + c.x * r_px, (h as f32 - 384.0 * r_px) / 4.0 * 3.0 + osm_beatmap::catch::PLATE_Y * r_px), combo, in_break, false),
                    None if taiko => fl.step(now - fl_t, ((w as f32 - 512.0 * r_px) / 2.0 + 208.0 * r_px, (h as f32 - 384.0 * r_px) / 4.0 * 3.0 + 208.0 * r_px), combo, in_break, false, false),
                    None => fl.step(now - fl_t, cursor.0, combo, in_break, !session.open_follow().is_empty(), false),
                }
            }
            fl_t = now;
            // sparkles: Relax / Autopilot hits burst in their combo colour
            {
                let relax = mods & (modselect::RX | modselect::AP) != 0;
                let events = session.events();
                let hits: Vec<_> = events[sparkle_seen.min(events.len())..].iter()
                    .filter(|e| relax && e.code > 0 && matches!(e.part, osm_beatmap::judge::Part::Circle | osm_beatmap::judge::Part::Head))
                    .map(|e| (objects.colour(e.obj, !vs.skin_off, &sprites), e.part == osm_beatmap::judge::Part::Circle)).collect();
                sparkle_seen = events.len();
                let (sliding, spinning) = if fail.is_some() { (false, false) } else { objects.active(t) };
                let k = cursor.1;
                sparkles.update(&osm_render::sparkles::Frame { now, cursor: cursor.0, cursor_alpha: 1.0, ratio: r_px, can_burst: fail.is_none(), watching: true, relax,
                    kiai: osm_render::menu::kiai(&bm, t as f64), in_break: break_mode, buttons: (k & 1 != 0, k & 2 != 0), sliding, spinning, hits: &hits, my_pc_sucks: cfg.bool("MyPcSucks", false) });
            }
            gclock.step(t, now, mods);
            if let Some((d, last, pulse)) = recovery.0 {
                let d = (d as f64 + 0.08 * (now - last)).min(200.0) as f32;
                recovery.0 = Some((d, now, if now - pulse >= 150.0 { now } else { pulse }));
                if d as f64 > session.hp() - 5.0 {
                    recovery.0 = None;
                    if let Some(s) = named("gos") { sfx.play(&hit(s)) }
                }
            }
        }

        // ---- the frames due now ----
        while next_sub <= now {
            let mut cv = match ranking.as_mut() {
                Some((rk, _)) => { rk.update(now, (-1e4, -1e4), 0, 0.0, &[], (w, h), true); rk.draw(now, (w, h)) }
                None => {
                    let mut j = session.snapshot_after(&bm, true, frames_sent);
                    frames_sent = session.input_count();
                    if let Some((d, ..)) = recovery.0 { j.hold_display(t, d) }
                    scene.update(j);
                    if let Some(m) = scene.mania_mut() { m.relative_speed = relative_speed }
                    scene.completed = completed;
                    scene.layers = layers;
                    scene.clock = Some((gclock.clone(), now));
                    scene.flashlight = flashlight;
                    scene.knob_scale = knob(&recovery.0, now);
                    if let Some(b) = bg.sb.as_mut() { b.step(now, &bm, &scene.judged().events) }
                    bg.set_passing(scene.passing_at(t), t);
                    let fade = (bloom && fade_st != Fade::Out && (fade_st != Fade::Idle || fade_v > 0.0)).then(|| ((fade_v.clamp(0.0, 100.0) / 100.0) as f32, fade_st == Fade::Idle));
                    let fail_ticks = fail.as_ref().map_or(0.0, |f| f.anim(now));
                    let mut cv = play_frame(&scene, &mut bg, &sprites, t, now, (w, h), fail_ticks, bloom, fade, mods, vs.dim, music_hz, &mut fail_alpha_from);
                    // the cursor goes over the Player's own layers; mania / catch / taiko show no game cursor when watching
                    let cursor = cv.cursor.map(|c| cv.cmds.split_off(c.min(cv.cmds.len()))).unwrap_or_default();
                    let (cursor, bloom_pass): (Vec<Cmd>, Vec<Cmd>) = cursor.into_iter().partition(|c| !matches!(c, Cmd::Bloom { .. }));
                    sparkles.draw(&mut cv, &sprites, now, 1.0);
                    if let Some(e) = &epilepsy { e.draw(&mut cv, now, true) }
                    if mode == 0 { cv.cursor = Some(cv.cmds.len()); cv.cmds.extend(cursor) }
                    cv.cmds.extend(bloom_pass);
                    cv
                }
            };
            // the transition overlay (black at its level) and, with Shaders, its bloom while the play fades out / softening
            if softening { cv.cmds.push(Cmd::Bloom { mag: 0.004, alpha: 0.15, redtint: 0.0, additive: false }) }
            if bloom && fade_st == Fade::Out {
                cv.cmds.retain(|c| !matches!(c, Cmd::Bloom { .. }));
                let alpha = (fade_v.clamp(0.0, 100.0) / 100.0) as f32;
                BLOOM_ALPHA.store(alpha.to_bits(), Relaxed);
                cv.cmds.push(Cmd::Bloom { mag: 0.004, alpha, redtint: 0.0, additive: false });
            }
            if fade_v > 0.0 { cv.rect(0.0, 0.0, w as f32, h as f32, [0.0; 3], (fade_v.min(100.0) / 100.0) as f32, false) }
            batch.push(cv);
            subs += 1;
            next_sub = subs as f64 * sub_ms;
            if batch.len() >= threads * 2 * blend as usize { flush(&mut batch, &mut written); eprint!("\rosmium: {written} frames, song {:.1} s   ", t as f64 / 1000.0) }
        }

        let finished = ranking.as_ref().is_some_and(|(_, at)| now >= at + results * 1000.0) || fail_menu_at.is_some_and(|at| now >= at);
        if finished && batch.len().is_multiple_of(blend as usize) { break }

        // ---- time moves on to the next update (1 ms, or the next frame) ----
        let next = (now + 1.0).min(next_sub).max(now + 1e-3);
        let dt = next - now;
        let f = dt / FRAME_60;
        // the screen transition and the music level (the game's `present`); faded out: the results screen opens, the music plays on at 50 %
        match fade_st {
            Fade::In => { fade_v = (fade_v - 4.0 * f).max(-1.0); if fade_v <= 0.0 { fade_st = Fade::Idle } }
            Fade::Out => {
                fade_v = (fade_v + 10.0 * f).min(100.0);
                if music_k > 50.0 { music_k = (music_k - 8.0 * f).max(50.0) }
                if fade_v >= 100.0 {
                    let j = session.snapshot(&bm, false);
                    ranking = Some((results_screen(&bm, &map_path, &j, mods, &r.score, &player, &skin, builtin, &cfg, next), next));
                    (fade_v, fade_st) = (140.0, Fade::In);
                }
            }
            _ => {}
        }
        // the Player's layer fades (the playfield toward its target, the HUD with the interface toggle; once passed the HUD follows the playfield)
        if ranking.is_none() && fail.is_none() {
            let field = osm_render::skinned::step_layer(layers.0, osm_render::skinned::playfield_target(t, first, passed), dt);
            let iface = if scene.interface { 1.0 } else { 0.0 };
            layers = (field, if passed { field * iface } else { osm_render::skinned::step_layer(layers.1, iface, dt) }, 1.0 - ((next - passed_at) / 100.0).clamp(0.0, 1.0) as f32);
        }
        mix.music_vol = (music_k / 100.0) as f32;
        // the audio up to `next`: the music stream holds during Easy's recovery and once failed to the menu
        let held = recovery.0.is_some();
        if !held { pos += dt * fail.as_ref().map_or(tempo * freq, |f| f.rate) }
        let to = (next * osm_audio::RATE as f64 / 1000.0).round() as usize;
        if to > audio_frames {
            let n = to - audio_frames;
            let (mut a, mut b) = (vec![0.0f32; n * 2], vec![0.0f32; n * 2]);
            if !held { mix.render(&mut a) }
            sfx.render(&mut b);
            let bytes: Vec<u8> = a.iter().zip(&b).flat_map(|(x, y)| (x + y).to_le_bytes()).collect();
            if audio_out.write_all(&bytes).is_err() { fatal("can't write the audio") }
            audio_frames = to;
        }
        now = next;
    }
    if !batch.is_empty() { flush(&mut batch, &mut written) }
    drop(video_out);
    drop(audio_out);
    eprintln!("\rosmium: {written} frames rendered, encoding                ");
    let ok = ff.wait().is_ok_and(|s| s.success()) && osm_assets::command("ffmpeg").args(["-y", "-v", "error", "-i"]).arg(&video_tmp)
        .args(["-f", "f32le", "-ar", &osm_audio::RATE.to_string(), "-ac", "2", "-i"]).arg(&audio_tmp)
        .args(["-map", "0:v", "-map", "1:a", "-c:v", "copy", "-c:a", "aac", "-b:a", "192k", "-shortest"]).arg(out)
        .status().is_ok_and(|s| s.success());
    let _ = (std::fs::remove_file(&video_tmp), std::fs::remove_file(&audio_tmp));
    if !ok { fatal("ffmpeg failed to encode the video") }
    eprintln!("osmium: wrote {out}");
}

/// Frames (0x00RRGGBB pixels) averaged into one, as RGB bytes (rounded).
fn blend_rgb(group: &[Vec<u32>], pixels: usize) -> Vec<u8> {
    let n = group.len() as u32;
    (0..pixels).flat_map(|p| {
        let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
        for f in group { let px = f[p]; r += px >> 16 & 255; g += px >> 8 & 255; b += px & 255 }
        [((r + n / 2) / n) as u8, ((g + n / 2) / n) as u8, ((b + n / 2) / n) as u8]
    }).collect()
}

#[test]
fn blending_averages_each_channel() {
    assert_eq!(blend_rgb(&[vec![0xff0000, 0x000001]], 2), [255, 0, 0, 0, 0, 1]);
    assert_eq!(blend_rgb(&[vec![0xff0010], vec![0x0000ff]], 1), [128, 0, 136]);
}

/// The results screen of a watched replay, as the game opens it (animations done, no Retry / Replay / back button, no ranking dialog).
#[allow(clippy::too_many_arguments)]
fn results_screen(bm: &osm_beatmap::Beatmap, map_path: &Path, j: &osm_beatmap::judge::Judged, mods: i32, sc: &osm_db::Score, player: &str, skin: &SkinLookup,
    builtin: &[&Resources], cfg: &options::Cfg, now: f64) -> osm_render::ranking::Ranking {
    use osm_render::ranking::{self, Ranking, Score};
    let mania = j.mania.is_some();
    let mut s = Score::from_judged(j, if mania { 0 } else { ranking::max_combo(bm, j, mods) }, mods);
    if mania { s.mods = osm_beatmap::mania::canonical_key_mods(bm, mods) }
    let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.as_str()).to_string();
    let (artist, title, version) = (m("Artist"), m("Title"), m("Version"));
    s.title = format!("{}{}", if artist.is_empty() { title } else { format!("{artist} - {title}") }, if version.is_empty() { String::new() } else { format!(" [{version}]") });
    s.creator = m("Creator");
    s.pp = std::fs::read(map_path).ok().and_then(|b| s.performance(&b));
    s.player = player.to_string();
    // the replay's own date (Windows ticks → Unix seconds)
    s.date = ranking::date_string((sc.timestamp_ticks - 621_355_968_000_000_000) / 10_000_000);
    let level = cfg.num("DimLevel", 80.0).clamp(0.0, 100.0);
    let dark = (if cfg.bool("IHateHavingFun", false) { level } else { (level - 30.0).max(0.0) } / 100.0) as f32;
    let bg = bm.background.as_ref().and_then(|f| std::fs::read(osm_render::storyboard::find_ci(map_path.parent()?, f)?).ok()).and_then(|b| osm_assets::decode_png(&b).or_else(|| osm_assets::decode_jpeg(&b))).map(Arc::new);
    let loc = std::collections::HashMap::new();
    let mut rk = Ranking::new(s, skin, builtin, now, true, false, bg, dark, ranking::DialogText { local_rank: -1, name: "", loc: &loc, online: None });
    rk.no_back = true;
    rk.skip(now);
    rk
}
