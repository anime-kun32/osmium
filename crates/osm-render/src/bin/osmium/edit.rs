use super::*;

/// Keys the editor reads (XNA names): presses and auto-repeats go to it in order.
const EDIT_KEYS: &[&str] = &[
    "Left",
    "Right",
    "Up",
    "Down",
    "Delete",
    "Escape",
    "Space",
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "OemComma",
    "OemPeriod",
    "Add",
    "Subtract",
    "A",
    "B",
    "C",
    "D",
    "E",
    "F",
    "G",
    "H",
    "I",
    "J",
    "K",
    "L",
    "M",
    "N",
    "O",
    "P",
    "Q",
    "R",
    "S",
    "T",
    "U",
    "V",
    "W",
    "X",
    "Y",
    "Z",
    "D0",
    "D1",
    "D2",
    "D3",
    "D4",
    "D5",
    "D6",
    "D7",
    "D8",
    "D9",
];

/// The editor on `map_path` (stable's Edit mode) until it is left; then song select comes back.
/// shortcut: no editor song select (stable's SelectEdit): it is entered from song select's beatmap options and goes back there.
pub(crate) fn run_editor(win: &mut Window, ctx: &Ctx, map_path: &Path) {
    // entering the editor resets the selected mods (stable's ModManager.Reset)
    ctx.mods.set(0);
    let (mut at, mut map) = (0.0, map_path.to_path_buf());
    // the test play (F5) leaves the editor and comes back to it at the time it started from (saving can have renamed the file)
    while let Some((path, t)) = editor_session(win, ctx, &map, at) {
        map = path;
        ctx.test_time.set(Some(t));
        while game(win, ctx, &map, None) && win.is_open() {}
        ctx.test_time.set(None);
        if !win.is_open() {
            break;
        }
        at = t as f64;
    }
}

/// Only osu! maps open: anything else says so.
/// shortcut: stable's taiko / catch compose modes and its mania one are not ported yet
fn editable(ctx: &Ctx, bm: &osm_beatmap::Beatmap, h: f32) -> bool {
    let mode = bm
        .general
        .get("Mode")
        .and_then(|m| m.trim().parse::<i32>().ok())
        .unwrap_or(0);
    if mode != 0 {
        ctx.notice.borrow_mut().show(
            &format!(
                "Editing {} beatmaps isn't available yet.",
                ["osu!", "osu!taiko", "osu!catch", "osu!mania"][mode.clamp(0, 3) as usize]
            ),
            2000.0,
            ctx.t0.elapsed().as_secs_f64() * 1000.0,
            h,
        )
    }
    mode == 0
}

/// The last background event's image.
fn background(bm: &osm_beatmap::Beatmap, folder: &Path) -> Option<Arc<osm_assets::Image>> {
    bm.event_images
        .iter()
        .rev()
        .filter(|e| !e.video)
        .find_map(|e| osm_render::storyboard::find_ci(folder, &e.file))
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| osm_assets::decode_png(&b).or_else(|| osm_assets::decode_jpeg(&b)))
        .map(Arc::new)
}

/// An editor on the map `src` at `path`.
fn open_editor(
    ctx: &Ctx,
    path: &Path,
    src: String,
    len: f64,
    bg: Option<Arc<osm_assets::Image>>,
    tip: String,
    now: f64,
) -> osm_render::editor::Editor {
    let o = ctx.opts.borrow();
    let mut ed = osm_render::editor::Editor::new(
        path.to_path_buf(),
        src,
        len,
        &ctx.skin(),
        ctx.builtin,
        &o.cfg,
        bg,
        tip,
        now,
        o.strings().clone(),
    );
    ed.set_env(osm_render::editor::Env {
        user: o.cfg.str("Username").unwrap_or("").trim().to_string(),
        skins: o.skins(),
        combo: ctx.sprites().combo.clone(),
        volumes: volumes(&o.cfg),
    });
    ed
}

fn volumes(cfg: &options::Cfg) -> (i32, i32) {
    (
        cfg.num("VolumeMusic", 80.0) as i32,
        cfg.num("VolumeEffect", 80.0) as i32,
    )
}

/// One editor (stable makes a new one each time it is entered): Some(its file, time) when it left for a test play from there.
fn editor_session(win: &mut Window, ctx: &Ctx, map_path: &Path, at: f64) -> Option<(PathBuf, i32)> {
    close_options(ctx);
    *ctx.outro.borrow_mut() = None;
    // song select's preview stops: the editor plays the track itself
    if let Some(mut e) = ctx.preview.borrow_mut().take() {
        e.stop()
    }
    let Ok(bytes) = std::fs::read(map_path) else {
        ctx.notes.borrow_mut().show_default(
            &ctx.opts.borrow().l("Player_CantLoadBeatmap"),
            ctx.t0.elapsed().as_secs_f64() * 1000.0,
            win.get_size().1 as f32,
        );
        return None;
    };
    let src = osm_beatmap::decode(&bytes);
    let folder = map_path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let bm = osm_beatmap::parse(&src);
    if !editable(ctx, &bm, win.get_size().1 as f32) {
        return None;
    }
    let open_music = |bm: &osm_beatmap::Beatmap| {
        bm.general
            .get("AudioFilename")
            .and_then(|a| osm_audio::Music::open(&folder.join(a.trim())))
    };
    let no_audio = |h: f32| {
        ctx.notes.borrow_mut().show(
            &ctx.opts.borrow().l("Player_CantLoadAudio"),
            osm_render::notification::RED,
            2000.0,
            None,
            ctx.t0.elapsed().as_secs_f64() * 1000.0,
            h,
        )
    };
    let Some(mut music) = open_music(&bm) else {
        no_audio(win.get_size().1 as f32);
        return None;
    };
    // the hit objects in the beatmap's skin (stable's editor honours beatmap skins)
    let load_sprites = || {
        let skin_dir = ctx.skin_dir.borrow().clone();
        osm_render::skinned::Sprites::load_with(
            &SkinLookup {
                beatmap_dir: Some(folder.clone()),
                skin_dir,
                builtin: ctx.builtin,
                hires: ctx.hires_applied.get(),
            },
            ctx.opts.borrow().cfg.bool("UseSkinCursor", false),
        )
        .map(Arc::new)
        .unwrap_or_else(|| ctx.sprites())
    };
    let mut sprites = load_sprites();
    let bank = osm_audio::Bank::new(Some(&folder), ctx.skin_dir.borrow().as_deref(), ctx.builtin);
    // one of stable's 34 editor tips, in turn
    let tip = {
        let mut o = ctx.opts.borrow_mut();
        let n = (o.cfg.num("EditorTip", 0.0) as i64).rem_euclid(34);
        o.cfg.set("EditorTip", ((n + 1) % 34).to_string());
        o.l(&format!("EditorTip_{}", n + 1)).replace("\\n", "\n")
    };
    let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    let mut ed = open_editor(
        ctx,
        map_path,
        src,
        music.len_ms(),
        background(&bm, &folder),
        tip,
        now,
    );
    ed.set_time(at);
    // leaving for a test play (once faded out)
    let mut test: Option<(PathBuf, i32)> = None;
    let binds: Vec<(&'static str, &'static str)> = {
        let o = ctx.opts.borrow();
        osm_render::bindings::LIST
            .iter()
            .enumerate()
            .filter(|(_, l)| !l.0.starts_with('_'))
            .map(|(k, l)| (l.0, o.binds.key(k)))
            .collect()
    };
    let sfx = osm_audio::Engine::start(None, 0.0);
    let mut engine: Option<osm_audio::Engine> = None;
    // the hit sounds of the map as it is (rebuilt when the map changed), and the song time the last ones were played up to
    let mut mix: Option<(u64, Vec<osm_audio::Hit>)> = None;
    let mut sounded = 0.0f64;
    let (mut prev_buttons, mut last_click) = (0, (f64::MIN, (0.0f32, 0.0f32)));
    let mut leaving = false;
    // stable's window in the editor: the .osu file's name in the title, no maximize button, the WinForms menu strip on top (the
    // platform's own menu bar where it has one, else drawn in the window's top 24 px)
    let title = |ed: &osm_render::editor::Editor| {
        format!(
            "osu!  - {}",
            ed.path.file_name().unwrap_or_default().to_string_lossy()
        )
    };
    let mut titled = ed.path.clone();
    win.set_title(&title(&ed));
    win.set_maximizable(false);
    let native = win.native_menu();
    let mut bar = (!native).then(|| osm_render::menubar::MenuBar::new(ctx.builtin));
    let mut bar_buttons = 0;
    let mut form_right = 0;
    ctx.fade_in(win);
    while win.is_open() {
        win.update();
        let (w, h) = win.get_size();
        if w == 0 || h == 0 {
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }
        let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
        ctx.screen.set(Screen::Select);
        let taken = ctx.volume(win, volume::Mode::Edit, &sfx, &ctx.bank);
        ctx.alt_enter(win);
        ed.audio_len = music.len_ms();
        ed.env.volumes = volumes(&ctx.opts.borrow().cfg);
        let close = win.take_close_request();
        let dialog = ctx.dialogs.borrow().active();
        // the editor's own windows first (over the menu bar too): an open dialog takes all input
        let scale = win.scale_factor();
        let bar_px = if native {
            0
        } else {
            osm_render::menubar::MenuBar::height(scale)
        };
        let hits = |win: &Window, names: &[&'static str]| {
            let mut v = vec![];
            for &k in names {
                let (p, n) = win.xna_hits(k);
                if p {
                    v.push((k, true))
                }
                for _ in 0..n {
                    v.push((k, false))
                }
            }
            v
        };
        let ctrl = win.is_key_down(Key::ControlLeft) || win.is_key_down(Key::ControlRight);
        let shift = win.is_key_down(Key::ShiftLeft) || win.is_key_down(Key::ShiftRight);
        let free = !(dialog || leaving || taken.mouse || taken.keys || ctx.opts_took.get());
        let mut form_out = osm_render::editor::Out::default();
        let (form_mouse, form_keys) = {
            let (m, f) = (win.get_mouse_pos(), win.frame_size());
            let buttons = if free { win.mouse_buttons() } else { 0 };
            let keys = if free {
                hits(win, osm_render::form::KEYS)
            } else {
                vec![]
            };
            let clip = (ed.modal()
                && (buttons & 2 != 0 && form_right == 0
                    || ctrl && keys.iter().any(|k| k.0 == "V")))
            .then(|| win.clipboard_text())
            .flatten();
            form_right = buttons & 2;
            ed.update_forms(
                &osm_render::form::In {
                    mouse: (m.0, m.1 + bar_px as f32),
                    down: buttons & 1 != 0,
                    right: buttons & 2 != 0,
                    wheel: if free && !taken.wheel {
                        win.wheel()
                    } else {
                        0.0
                    },
                    keys,
                    edits: if free { win.edits().to_vec() } else { vec![] },
                    shift,
                    ctrl,
                    now,
                    frame: (f.0 as f32, f.1 as f32),
                    scale,
                    clip,
                },
                &mut form_out,
            )
        };
        // the menu bar first (a menu open takes the input, like WinForms' menu loop; a message box blocks it)
        let items = ed.menu();
        let mut picks = vec![];
        let mut bar_takes = false;
        if let Some(b) = bar.as_mut() {
            win.set_bar(bar_px);
            let px = bar_px as f32;
            let buttons = if dialog || leaving || taken.mouse || form_mouse {
                0
            } else {
                win.mouse_buttons() & 1
            };
            let m = win.get_mouse_pos();
            let mut keys = vec![];
            if b.active() && !dialog && !form_keys {
                for k in ["Escape", "Up", "Down", "Left", "Right", "Enter"] {
                    let (p, n) = win.xna_hits(k);
                    for _ in 0..p as usize + n {
                        keys.push(k)
                    }
                }
            }
            let o = b.update(
                &items,
                now,
                &osm_render::menubar::In {
                    mouse: (m.0, m.1 + px),
                    press: buttons & !bar_buttons != 0,
                    release: bar_buttons & !buttons != 0,
                    keys,
                },
                scale,
            );
            bar_buttons = buttons;
            bar_takes = o.takes && !dialog;
            picks.extend(o.pick);
        } else {
            win.set_menu(Some(items.clone()));
            picks = win.take_menu_clicks();
        }
        let blocked =
            taken.keys || taken.mouse || dialog || leaving || ctx.opts_took.get() || bar_takes;
        let modal = ed.modal();
        let buttons = if blocked || form_mouse || modal {
            0
        } else {
            win.mouse_buttons()
        };
        let pressed = buttons & !prev_buttons;
        // (a button held as a window closes isn't a click on the map)
        prev_buttons = win.mouse_buttons();
        let mouse = win.get_mouse_pos();
        let double = pressed & 1 != 0
            && now - last_click.0 < 500.0
            && (mouse.0 - last_click.1 .0).hypot(mouse.1 - last_click.1 .1) < 8.0;
        if pressed & 1 != 0 {
            last_click = if double {
                (f64::MIN, mouse)
            } else {
                (now, mouse)
            }
        }
        let keys = if blocked || form_keys || modal {
            vec![]
        } else {
            hits(win, EDIT_KEYS)
        };
        let i = osm_render::editor::In {
            mouse,
            left: pressed & 1 != 0,
            left_down: buttons & 1 != 0,
            left_up: buttons & 1 == 0,
            right: pressed & 2 != 0,
            double,
            wheel: if blocked || taken.wheel || form_mouse || modal {
                0.0
            } else {
                win.wheel()
            },
            ctrl,
            shift,
            alt: alt_held(win),
            keys,
            song: engine.as_ref().map(|e| e.song_time()),
            binds: binds.clone(),
        };
        let mut out = ed.update(now, &i, (w, h));
        for id in picks {
            if !leaving && !dialog && !ed.modal() {
                ed.menu_pick(id, &mut out)
            }
        }
        if close && !leaving {
            ed.leave(&mut out)
        }
        for mut out in [form_out, out] {
            // the music follows the editor: seeks restart it where asked, pause stops it, the rate is its tempo
            let restart = |music: &Arc<osm_audio::Music>,
                           ed: &osm_render::editor::Editor,
                           engine: &mut Option<osm_audio::Engine>| {
                if let Some(mut e) = engine.take() {
                    e.stop()
                }
                if ed.playing {
                    *engine = Some(osm_audio::Engine::start_with_speed(
                        Some(music.clone()),
                        ed.time,
                        ed.rate / 100.0,
                        1.0,
                    ))
                }
            };
            if let Some(t) = out.seek {
                ed.set_time(t);
                sounded = ed.time;
                if ed.playing {
                    restart(&music, &ed, &mut engine)
                }
            }
            if let Some(p) = out.play {
                ed.playing = p;
                sounded = ed.time;
                restart(&music, &ed, &mut engine)
            }
            if out.rate.is_some() && ed.playing {
                restart(&music, &ed, &mut engine)
            }
            // hit sounds as the playback passes objects (stable's editor plays each object's sound when its time is crossed)
            if ed.playing {
                if mix.as_ref().is_none_or(|m| m.0 != ed.version) {
                    let j = osm_beatmap::judge::judge_with(
                        &ed.bm,
                        0,
                        &osm_beatmap::judge::auto_inputs(&ed.bm, 0, 0),
                        osm_beatmap::judge::Opts::default(),
                    );
                    mix = Some((ed.version, osm_audio::schedule(&ed.bm, &j, &bank).hits));
                }
                let hits: Vec<osm_audio::Hit> = mix
                    .as_ref()
                    .unwrap()
                    .1
                    .iter()
                    .filter(|x| x.t > sounded && x.t <= ed.time)
                    .map(|x| osm_audio::Hit {
                        t: 0.0,
                        s: x.s.clone(),
                        vol: x.vol,
                        pan: x.pan,
                        rate: x.rate,
                    })
                    .collect();
                if let Some(e) = &engine {
                    e.hits(hits)
                }
                sounded = ed.time;
            }
            if out.saved {
                ctx.notice.borrow_mut().show(
                    &ctx.opts.borrow().l("Editor_FileOperations_SavedBeatmap"),
                    1000.0,
                    now,
                    h as f32,
                )
            }
            if let Some(e) = &out.failed {
                ctx.notes.borrow_mut().show_default(e, now, h as f32)
            }
            // another file, or the map as its file has it (Revert to Saved): in the same mode at the same time, at normal speed
            if let Some((path, new_copy)) = out
                .load
                .take()
                .or_else(|| out.revert.map(|_| (ed.path.clone(), false)))
            {
                let next = std::fs::read(&path)
                    .map(|b| osm_beatmap::decode(&b))
                    .ok()
                    .map(|src| (osm_beatmap::parse(&src), src));
                match next {
                    None => ed.load_failed(),
                    Some((bm, _)) if !editable(ctx, &bm, h as f32) => {
                        leaving = true;
                        ctx.fade_out(false)
                    }
                    Some((bm, src)) => {
                        save_settings(ctx, &ed);
                        if out.revert == Some(true) {
                            osm_assets::forget_listings();
                            sprites = load_sprites()
                        }
                        // (the same track goes on)
                        let audio = |b: &osm_beatmap::Beatmap| {
                            b.general.get("AudioFilename").map(|a| a.trim().to_string())
                        };
                        let same = audio(&bm) == audio(&ed.bm);
                        if !same {
                            if let Some(m) = open_music(&bm) {
                                music = m
                            } else {
                                no_audio(h as f32);
                                leaving = true;
                                ctx.fade_out(false)
                            }
                        }
                        let old = std::mem::replace(
                            &mut ed,
                            open_editor(
                                ctx,
                                &path,
                                src,
                                music.len_ms(),
                                background(&bm, &folder),
                                String::new(),
                                now,
                            ),
                        );
                        if same {
                            ed.set_time(old.time);
                            ed.playing = old.playing
                        }
                        ed.take_over(old, new_copy);
                        (mix, sounded) = (None, ed.time);
                        restart(&music, &ed, &mut engine);
                    }
                }
            }
            if ed.path != titled {
                titled = ed.path.clone();
                win.set_title(&title(&ed))
            }
            if let Some(t) = out.clip.take() {
                osm_render::text_edit::copy_text(t)
            }
            if let Some((m, e)) = out.volume {
                let mut o = ctx.opts.borrow_mut();
                o.cfg.set("VolumeMusic", m.to_string());
                o.cfg.set("VolumeEffect", e.to_string())
            }
            // the song folder / a web page in the system's handler; the .osu / .osb in Notepad on Windows (stable's), else the system's text editor
            match out.open.take() {
                Some((p, true)) => open_text(&p),
                Some((p, _)) => open_url(&p),
                None => {}
            }
            if let Some(n) = &out.notice {
                ctx.notice.borrow_mut().show(n, 1000.0, now, h as f32)
            }
            if let Some((n, ms)) = &out.big {
                ctx.notice.borrow_mut().show(n, *ms, now, h as f32)
            }
            // the metronome's ticks and the UI's clicks
            let ticks: Vec<osm_audio::Hit> = out
                .ticks
                .iter()
                .filter_map(|&(n, v)| {
                    Some(osm_audio::Hit {
                        t: 0.0,
                        s: ctx.bank.named(n)?,
                        vol: v,
                        pan: 0.0,
                        rate: 1.0,
                    })
                })
                .chain(out.sounds.iter().filter_map(|n| {
                    Some(osm_audio::Hit {
                        t: 0.0,
                        s: ctx.bank.named(n)?,
                        vol: 1.0,
                        pan: 0.0,
                        rate: 1.0,
                    })
                }))
                .collect();
            sfx.hits(ticks);
            // a setup window's sample button: that one sound (the plain hit is played at 80 %, whistle and clap at 85 %)
            if let Some(p) = out.hit {
                let (base, k) = match p.sound {
                    0 => ("hitnormal", 0.8),
                    2 => ("hitwhistle", 0.85),
                    4 => ("hitfinish", 1.0),
                    _ => ("hitclap", 0.85),
                };
                if let Some(s) = bank.find(p.set, base, p.index) {
                    sfx.hits(vec![osm_audio::Hit {
                        t: 0.0,
                        s,
                        vol: (p.volume as f64 * k) as i32 as f32 / 100.0,
                        pan: 0.0,
                        rate: 1.0,
                    }])
                }
            }
            if let Some(what) = out.not_ported {
                ctx.notice.borrow_mut().show(
                    &format!("{what} isn't available yet."),
                    1000.0,
                    now,
                    h as f32,
                )
            }
            if (out.left || out.test) && !leaving {
                if out.test {
                    test = Some((ed.path.clone(), test_time(&ed)))
                }
                leaving = true;
                ctx.fade_out(false);
            }
        }
        if leaving && ctx.faded() {
            break;
        }
        let mut cv = ed.draw(now, (w, h), &sprites, mouse);
        match bar.as_mut() {
            Some(b) => {
                let mut c = b.draw(&items, win.frame_size());
                ed.draw_forms(&mut c);
                win.set_chrome(c)
            }
            None => ed.draw_forms(&mut cv),
        }
        ctx.present(win, cv);
        ctx.limit(win);
    }
    if let Some(mut e) = engine.take() {
        e.stop()
    }
    save_settings(ctx, &ed);
    // the window as the other screens have it (stable's mode change resets the title)
    win.set_menu(None);
    win.set_bar(0);
    win.set_title("osu!");
    win.set_maximizable(true);
    test
}

/// Where a test play starts: the editor's time, or the start when nothing ends after it.
fn test_time(ed: &osm_render::editor::Editor) -> i32 {
    let t = ed.time as i32;
    if ed.end_times().all(|e| e <= t) {
        0
    } else {
        t
    }
}

/// The editor's settings go back to the game's.
fn save_settings(ctx: &Ctx, ed: &osm_render::editor::Editor) {
    let mut o = ctx.opts.borrow_mut();
    o.cfg.set("EditorBeatDivisor", ed.divisor.to_string());
    o.cfg
        .set("DistanceSpacing", ed.distance_spacing.to_string());
    o.cfg.set("EditorGridSize", ed.grid.to_string());
    o.cfg.set(
        "EditorGrid",
        if ed.toggles[osm_render::editor::GRID_SNAP] {
            "1"
        } else {
            "0"
        }
        .into(),
    );
    o.cfg.set(
        "DistanceSpacingEnabled",
        if ed.toggles[osm_render::editor::DIST_SNAP] {
            "1"
        } else {
            "0"
        }
        .into(),
    );
    // the View menu's switches
    let b = |v: bool| if v { "1" } else { "0" }.to_string();
    for (k, v) in [
        ("EditorVideo", ed.view.video),
        ("EditorDim", ed.view.dim),
        ("EditorSnakingSliders", ed.view.snaking),
        ("EditorHitAnimations", ed.hit_animations),
        ("EditorFollowPoints", ed.follow_points),
        ("EditorStacking", ed.view.stacking),
    ] {
        o.cfg.set(k, b(v))
    }
}
