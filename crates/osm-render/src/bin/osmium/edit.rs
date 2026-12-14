use super::*;

/// Keys the editor reads (XNA names): presses and auto-repeats go to it in order.
const EDIT_KEYS: &[&str] = &["Left", "Right", "Up", "Down", "Delete", "Escape", "Space", "F1", "F2", "F3", "F4", "F5", "F6", "OemComma", "OemPeriod", "Add", "Subtract",
    "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z",
    "D0", "D1", "D2", "D3", "D4", "D5", "D6", "D7", "D8", "D9"];

/// The editor on `map_path` (stable's Edit mode) until it is left; then song select comes back.
/// shortcut: no editor song select (stable's SelectEdit): it is entered from song select's beatmap options and goes back there.
pub(crate) fn run_editor(win: &mut Window, ctx: &Ctx, map_path: &Path) {
    // entering the editor resets the selected mods (stable's ModManager.Reset)
    ctx.mods.set(0);
    let mut at = 0.0;
    // the test play (F5) leaves the editor and comes back to it at the time it started from
    while let Some(t) = editor_session(win, ctx, map_path, at) {
        ctx.test_time.set(Some(t));
        while game(win, ctx, map_path, None) && win.is_open() {}
        ctx.test_time.set(None);
        if !win.is_open() { break }
        at = t as f64;
    }
}

/// One editor (stable makes a new one each time it is entered): Some(time) when it left for a test play from there.
fn editor_session(win: &mut Window, ctx: &Ctx, map_path: &Path, at: f64) -> Option<i32> {
    close_options(ctx);
    *ctx.outro.borrow_mut() = None;
    // song select's preview stops: the editor plays the track itself
    if let Some(mut e) = ctx.preview.borrow_mut().take() { e.stop() }
    let Ok(bytes) = std::fs::read(map_path) else { ctx.notes.borrow_mut().show_default(&ctx.opts.borrow().l("Player_CantLoadBeatmap"), ctx.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32); return None };
    let src = osm_beatmap::decode(&bytes);
    let folder = map_path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let bm = osm_beatmap::parse(&src);
    // shortcut: only osu! maps open (stable's taiko / catch compose modes and its mania one are not ported yet)
    let mode = bm.general.get("Mode").and_then(|m| m.trim().parse::<i32>().ok()).unwrap_or(0);
    if mode != 0 { ctx.notice.borrow_mut().show(&format!("Editing {} maps is not implemented yet", ["osu!", "osu!taiko", "osu!catch", "osu!mania"][mode.clamp(0, 3) as usize]), 2000.0, ctx.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32); return None }
    let Some(music) = bm.general.get("AudioFilename").and_then(|a| osm_audio::Music::open(&folder.join(a.trim()))) else {
        ctx.notes.borrow_mut().show(&ctx.opts.borrow().l("Player_CantLoadAudio"), osm_render::notification::RED, 2000.0, None, ctx.t0.elapsed().as_secs_f64() * 1000.0, win.get_size().1 as f32);
        return None;
    };
    // the background: the last background event's image (the editor's dim is 30 %)
    let bg = bm.event_images.iter().rev().filter(|e| !e.video).find_map(|e| osm_render::storyboard::find_ci(&folder, &e.file))
        .and_then(|p| std::fs::read(p).ok()).and_then(|b| osm_assets::decode_png(&b).or_else(|| osm_assets::decode_jpeg(&b))).map(Arc::new);
    // the hit objects in the beatmap's skin (stable's editor honours beatmap skins)
    let load_sprites = || { let skin_dir = ctx.skin_dir.borrow().clone(); osm_render::skinned::Sprites::load_with(&SkinLookup { beatmap_dir: Some(folder.clone()), skin_dir, builtin: ctx.builtin, hires: ctx.hires_applied.get() }, ctx.opts.borrow().cfg.bool("UseSkinCursor", false)).map(Arc::new).unwrap_or_else(|| ctx.sprites()) };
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
    let mut ed = osm_render::editor::Editor::new(map_path.to_path_buf(), src, music.len_ms(), &ctx.skin(), ctx.builtin, &ctx.opts.borrow().cfg, bg.clone(), tip, now, ctx.opts.borrow().strings().clone());
    ed.set_time(at);
    // leaving for a test play (once faded out)
    let mut test: Option<i32> = None;
    let binds: Vec<(&'static str, &'static str)> = { let o = ctx.opts.borrow(); osm_render::bindings::LIST.iter().enumerate().filter(|(_, l)| !l.0.starts_with('_')).map(|(k, l)| (l.0, o.binds.key(k))).collect() };
    let sfx = osm_audio::Engine::start(None, 0.0);
    let mut engine: Option<osm_audio::Engine> = None;
    // the hit sounds of the map as it is (rebuilt when the map changed), and the song time the last ones were played up to
    let mut mix: Option<(u64, Vec<osm_audio::Hit>)> = None;
    let mut sounded = 0.0f64;
    let (mut prev_buttons, mut last_click) = (0, (f64::MIN, (0.0f32, 0.0f32)));
    let (mut leaving, mut asked) = (false, false);
    // stable's window in the editor: the .osu file's name in the title, no maximize button, the WinForms menu strip on top (the
    // platform's own menu bar where it has one, else drawn in the window's top 24 px)
    let title = |ed: &osm_render::editor::Editor| format!("osu!  - {}", ed.path.file_name().unwrap_or_default().to_string_lossy());
    win.set_title(&title(&ed));
    win.set_maximizable(false);
    let native = win.native_menu();
    let mut bar = (!native).then(|| osm_render::menubar::MenuBar::new(ctx.builtin));
    let mut bar_buttons = 0;
    // a question of the editor's (stable's MessageBox) waiting for its answer, and one answered yes
    let (mut asking, mut answer): (Option<u32>, Option<u32>) = (None, None);
    ctx.fade_in(win);
    while win.is_open() {
        win.update();
        let (w, h) = win.get_size();
        if w == 0 || h == 0 { std::thread::sleep(Duration::from_millis(16)); continue }
        let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
        ctx.screen.set(Screen::Select);
        let taken = ctx.volume(win, volume::Mode::Edit, &sfx, &ctx.bank);
        ctx.alt_enter(win);
        ed.audio_len = music.len_ms();
        // a dialog's answer: the save prompt on the way out
        match ctx.dialog_pick.take() {
            Some("edit-save") => { save(ctx, &mut ed, h as f32); leaving = true; ctx.fade_out(false) }
            Some("edit-discard") => { leaving = true; ctx.fade_out(false) }
            Some("edit-bm-reset") => ed.reset_bookmarks(),
            Some("edit-test") => { save(ctx, &mut ed, h as f32); if !ed.dirty { test = Some(test_time(&ed)); leaving = true; ctx.fade_out(false) } }
            Some("edit-ask") => answer = asking.take(),
            _ => if asked && !ctx.dialogs.borrow().active() { asked = false }
        }
        let close = win.take_close_request();
        let dialog = ctx.dialogs.borrow().active();
        // the menu bar first (a menu open takes the input, like WinForms' menu loop; a message box blocks it)
        let items = ed.menu();
        let mut picks = vec![];
        let mut bar_takes = false;
        if let Some(b) = bar.as_mut() {
            let scale = win.scale_factor();
            win.set_bar(osm_render::menubar::MenuBar::height(scale));
            let px = osm_render::menubar::MenuBar::height(scale) as f32;
            let buttons = if dialog || leaving || taken.mouse { 0 } else { win.mouse_buttons() & 1 };
            let m = win.get_mouse_pos();
            let mut keys = vec![];
            if b.active() && !dialog { for k in ["Escape", "Up", "Down", "Left", "Right", "Enter"] { let (p, n) = win.xna_hits(k); for _ in 0..p as usize + n { keys.push(k) } } }
            let o = b.update(&items, now, &osm_render::menubar::In { mouse: (m.0, m.1 + px), press: buttons & !bar_buttons != 0, release: bar_buttons & !buttons != 0, keys }, scale);
            bar_buttons = buttons;
            bar_takes = o.takes && !dialog;
            picks.extend(o.pick);
        } else {
            win.set_menu(Some(items.clone()));
            picks = win.take_menu_clicks();
        }
        let blocked = taken.keys || taken.mouse || dialog || leaving || ctx.opts_took.get() || bar_takes;
        let buttons = if blocked { 0 } else { win.mouse_buttons() };
        let pressed = buttons & !prev_buttons;
        prev_buttons = buttons;
        let mouse = win.get_mouse_pos();
        let double = pressed & 1 != 0 && now - last_click.0 < 500.0 && (mouse.0 - last_click.1 .0).hypot(mouse.1 - last_click.1 .1) < 8.0;
        if pressed & 1 != 0 { last_click = if double { (f64::MIN, mouse) } else { (now, mouse) } }
        let mut keys = vec![];
        if !blocked { for &k in EDIT_KEYS { let (p, n) = win.xna_hits(k); if p { keys.push((k, true)) } for _ in 0..n { keys.push((k, false)) } } }
        let ctrl = win.is_key_down(Key::ControlLeft) || win.is_key_down(Key::ControlRight);
        let i = osm_render::editor::In { mouse, left: pressed & 1 != 0, left_down: buttons & 1 != 0, left_up: prev_buttons & 1 == 0 && buttons & 1 == 0 && false, right: pressed & 2 != 0, double,
            wheel: if blocked || taken.wheel { 0.0 } else { win.wheel() }, ctrl, shift: win.is_key_down(Key::ShiftLeft) || win.is_key_down(Key::ShiftRight), alt: alt_held(win), keys,
            song: engine.as_ref().map(|e| e.song_time()), binds: binds.clone() };
        let i = osm_render::editor::In { left_up: buttons & 1 == 0, ..i };
        let mut out = ed.update(now, &i, (w, h));
        if let Some(id) = answer.take() { ed.answered(id, &mut out) }
        for id in picks { if !leaving && !dialog { ed.menu_pick(id, &mut out) } }
        // the music follows the editor: seeks restart it where asked, pause stops it, the rate is its tempo
        let restart = |ed: &osm_render::editor::Editor, engine: &mut Option<osm_audio::Engine>| {
            if let Some(mut e) = engine.take() { e.stop() }
            if ed.playing { *engine = Some(osm_audio::Engine::start_with_speed(Some(music.clone()), ed.time, ed.rate / 100.0, 1.0)) }
        };
        if let Some(t) = out.seek { ed.set_time(t); sounded = ed.time; if ed.playing { restart(&ed, &mut engine) } }
        if let Some(p) = out.play { ed.playing = p; sounded = ed.time; restart(&ed, &mut engine) }
        if out.rate.is_some() && ed.playing { restart(&ed, &mut engine) }
        // hit sounds as the playback passes objects (stable's editor plays each object's sound when its time is crossed)
        if ed.playing {
            if mix.as_ref().is_none_or(|m| m.0 != ed.version) {
                let j = osm_beatmap::judge::judge_with(&ed.bm, 0, &osm_beatmap::judge::auto_inputs(&ed.bm, 0, 0), osm_beatmap::judge::Opts::default());
                mix = Some((ed.version, osm_audio::schedule(&ed.bm, &j, &bank).hits));
            }
            let hits: Vec<osm_audio::Hit> = mix.as_ref().unwrap().1.iter().filter(|x| x.t > sounded && x.t <= ed.time).map(|x| osm_audio::Hit { t: 0.0, s: x.s.clone(), vol: x.vol, pan: x.pan, rate: x.rate }).collect();
            if let Some(e) = &engine { e.hits(hits) }
            sounded = ed.time;
        }
        if out.save { save(ctx, &mut ed, h as f32); win.set_title(&title(&ed)) }
        // Revert to Saved: the map as its file has it, from the start, in the mode it was in (the settings kept as they are now)
        if let Some(full) = out.revert.take() {
            if let Ok(bytes) = std::fs::read(map_path) {
                save_settings(ctx, &ed);
                if full { sprites = load_sprites() }
                let mode = ed.mode;
                ed = osm_render::editor::Editor::new(map_path.to_path_buf(), osm_beatmap::decode(&bytes), music.len_ms(), &ctx.skin(), ctx.builtin, &ctx.opts.borrow().cfg, bg.clone(), String::new(), now, ctx.opts.borrow().strings().clone());
                ed.enter_mode(mode);
                if let Some(mut e) = engine.take() { e.stop() }
                (mix, sounded) = (None, 0.0);
                win.set_title(&title(&ed));
            }
        }
        if let Some(a) = out.ask.take() {
            use osm_render::dialog::{Dialog, GRAY, YELLOW_GREEN};
            let (yes, no) = if a.ok_cancel { ("OK", "Cancel") } else { ("Yes", "No") };
            let d = Dialog::new(a.text).overlay().opt(yes, YELLOW_GREEN, Some("edit-ask"));
            ctx.dialogs.borrow_mut().show(if a.cancel { d.opt(no, osm_render::dialog::ORANGE_RED, None).opt("Cancel", GRAY, None) } else { d.opt(no, GRAY, None) });
            asking = Some(a.id);
        }
        // the song folder / a web page in the system's handler; the .osu / .osb in Notepad on Windows (stable's), else the system's text editor
        match out.open.take() {
            Some((p, true)) => open_text(&p),
            Some((p, _)) => open_url(&p),
            None => {}
        }
        if std::mem::take(&mut ed.ask_reset_bookmarks) {
            use osm_render::dialog::{Dialog, GRAY, YELLOW_GREEN};
            ctx.dialogs.borrow_mut().show(Dialog::new("Remove all bookmarks?").overlay().opt("OK", YELLOW_GREEN, Some("edit-bm-reset")).opt("Cancel", GRAY, None));
        }
        if let Some(n) = &out.notice { ctx.notice.borrow_mut().show(n, 1000.0, now, h as f32) }
        if let Some((n, ms)) = &out.big { ctx.notice.borrow_mut().show(n, *ms, now, h as f32) }
        // stable's MessageBox (OK)
        if let Some(m) = out.message { ctx.dialogs.borrow_mut().show(osm_render::dialog::Dialog::new(m).overlay().opt("OK", osm_render::dialog::GRAY, None)) }
        // the metronome's ticks and the UI's clicks
        let ticks: Vec<osm_audio::Hit> = out.ticks.iter().filter_map(|&(n, v)| Some(osm_audio::Hit { t: 0.0, s: ctx.bank.named(n)?, vol: v, pan: 0.0, rate: 1.0 })).chain(out.sounds.iter().filter_map(|n| Some(osm_audio::Hit { t: 0.0, s: ctx.bank.named(n)?, vol: 1.0, pan: 0.0, rate: 1.0 }))).collect();
        sfx.hits(ticks);
        if let Some(what) = out.not_ported { ctx.notice.borrow_mut().show(&format!("{what}: not implemented yet"), 1000.0, now, h as f32) }
        // the test play (stable's TestMode): not without objects; the map must be saved first (asked); not without a timing point
        if out.test && !leaving && !ed.bm.hit_objects.is_empty() {
            if ed.playing { ed.playing = false; if let Some(mut e) = engine.take() { e.stop() } }
            ed.finish_placement();
            let o = ctx.opts.borrow();
            if !ed.bm.timing_points.iter().any(|p| p.uninherited && p.beat_length > 0.0) {
                ctx.notice.borrow_mut().show(&o.l("EditorControl_OneSectionRequiredWarning"), 2000.0, now, h as f32);
            } else if ed.dirty {
                use osm_render::dialog::{Dialog, GRAY, YELLOW_GREEN};
                ctx.dialogs.borrow_mut().show(Dialog::new(o.l("HitObjectManager_LoadSave_TestModeDirtyDialog")).overlay().opt("OK", YELLOW_GREEN, Some("edit-test")).opt("Cancel", GRAY, None));
            } else { test = Some(test_time(&ed)); leaving = true; ctx.fade_out(false) }
        }
        // leaving: unsaved changes ask first (stable's Yes / No / Cancel)
        if (out.exit || close) && !leaving && !asked {
            if ed.dirty {
                use osm_render::dialog::{Dialog, GRAY, ORANGE_RED, YELLOW_GREEN};
                let o = ctx.opts.borrow();
                ctx.dialogs.borrow_mut().show(Dialog::new(o.l("HitObjectManager_LoadSave_SaveChangesDialog")).overlay().opt("Yes", YELLOW_GREEN, Some("edit-save"))
                    .opt("No", ORANGE_RED, Some("edit-discard")).opt("Cancel", GRAY, None));
                asked = true;
            } else { leaving = true; ctx.fade_out(false) }
        }
        if leaving && ctx.faded() { break }
        let cv = ed.draw(now, (w, h), &sprites, mouse);
        if let Some(b) = bar.as_mut() { win.set_chrome(b.draw(&items, win.frame_size())) }
        ctx.present(win, cv);
        ctx.limit(win);
    }
    if let Some(mut e) = engine.take() { e.stop() }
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
    if ed.end_times().all(|e| e <= t) { 0 } else { t }
}

/// The editor's settings go back to the game's.
fn save_settings(ctx: &Ctx, ed: &osm_render::editor::Editor) {
    let mut o = ctx.opts.borrow_mut();
    o.cfg.set("EditorBeatDivisor", ed.divisor.to_string());
    o.cfg.set("DistanceSpacing", ed.distance_spacing.to_string());
    o.cfg.set("EditorGridSize", ed.grid.to_string());
    o.cfg.set("EditorGrid", if ed.toggles[osm_render::editor::GRID_SNAP] { "1" } else { "0" }.into());
    o.cfg.set("DistanceSpacingEnabled", if ed.toggles[osm_render::editor::DIST_SNAP] { "1" } else { "0" }.into());
    // the View menu's switches
    let b = |v: bool| if v { "1" } else { "0" }.to_string();
    for (k, v) in [("EditorVideo", ed.view.video), ("EditorDim", ed.view.dim), ("EditorSnakingSliders", ed.view.snaking), ("EditorHitAnimations", ed.hit_animations), ("EditorFollowPoints", ed.follow_points), ("EditorStacking", ed.view.stacking)] { o.cfg.set(k, b(v)) }
}

/// Ctrl+S: the map written the way stable writes it (via a temp file, so a failed write leaves the old one), "Saved Beatmap" in the middle.
fn save(ctx: &Ctx, ed: &mut osm_render::editor::Editor, h: f32) {
    let text = ed.save_text();
    let tmp = ed.path.with_extension("osu.tmp");
    let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    // (the Songs watcher sees the change: song select re-reads the folder, as stable re-processes it when the editor closes)
    match std::fs::write(&tmp, &text).and_then(|_| std::fs::rename(&tmp, &ed.path)) {
        Ok(()) => {
            ed.saved(text);
            ctx.notice.borrow_mut().show(&ctx.opts.borrow().l("Editor_FileOperations_SavedBeatmap"), 1000.0, now, h);
        }
        Err(e) => { let _ = std::fs::remove_file(&tmp); ctx.notes.borrow_mut().show_default(&format!("Unable to write to file {} ({e})", ed.path.file_name().unwrap_or_default().to_string_lossy()), now, h) }
    }
}
