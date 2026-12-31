use super::*;

/// Song select over the menu's music. `Some(map)` = play it; `None` = back (or the window closed).
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_select(
    win: &mut Window,
    ctx: &Ctx,
    sets: &mut Vec<Vec<osm_render::select::Diff>>,
    play: &dyn Fn(&[&str]),
    sfx: &osm_audio::Engine,
    bank: &osm_audio::Bank,
    t0: Instant,
    track: &mut Option<menu::Track>,
    engine: &mut Option<osm_audio::Engine>,
    paused: &mut bool,
    loader: &mut Loader,
    random: bool,
    // NXUI: the title screen's cookie extras as it draws them now (going back to it)
    live: &mut dyn FnMut(
        f64,
        (usize, usize),
        (f32, f32),
        &menu::Audio,
    ) -> Option<osm_render::extras::nxui::Handoff>,
) -> Option<PathBuf> {
    close_options(ctx);
    // (stable's mode change resets the window title)
    win.set_title("osu!");
    use osm_render::select::{Action, SongSelect};
    let cur = loader
        .want
        .clone()
        .or_else(|| track.as_ref().map(|t| t.path.clone()));
    // random: any set, any of its difficulties; its preview replaces the menu music
    // stable keeps the playing beatmap and picks at random only when it isn't a Songs/ map (circles! after the intro)
    // (osmium's intro track still playing: a random map too)
    let intro_track = ctx.intro_track.take();
    let playing = cur
        .as_ref()
        .filter(|c| intro_track.as_ref() != Some(*c))
        .and_then(|c| {
            sets.iter()
                .position(|s| s.first().is_some_and(|d| d.path.parent() == c.parent()))
        });
    // over every difficulty, like stable's beatmap list
    let pick = (random && playing.is_none() && !sets.is_empty()).then(|| {
        let mut k = random_song(sets.iter().map(Vec::len).sum(), |_| false);
        let s = sets
            .iter()
            .position(|d| {
                if k < d.len() {
                    true
                } else {
                    k -= d.len();
                    false
                }
            })
            .unwrap_or(0);
        (s, k.min(sets[s].len().saturating_sub(1)))
    });
    // a map the last import added takes over (stable's song select ctor, consumed there)
    let added = ctx
        .last_added
        .take()
        .filter(|p| sets.iter().flatten().any(|d| &d.path == p));
    let pick = if added.is_some() { None } else { pick };
    let start = pick.map(|p| p.0).or(playing).unwrap_or(0);
    let want = added
        .clone()
        .or_else(|| pick.map(|p| sets[p.0][p.1].path.clone()))
        .or(cur.clone());
    let empty = sets.iter().all(Vec::is_empty);
    let loaded = ctx
        .preloaded(|p| p.select.take())
        .or_else(|| SongSelect::load(&ctx.skin(), ctx.builtin))?;
    ctx.preload.take();
    let mut sel = SongSelect::with(std::mem::take(sets), loaded, start)?;
    *ctx.lent_set_ids.borrow_mut() =
        Some(sel.all.iter().flatten().map(|d| d.ids[1] as u32).collect());
    sel.inst = ctx.inst.to_path_buf();
    {
        let o = ctx.opts.borrow();
        sel.thumbs = o.cfg.bool("SongSelectThumbnails", true);
        (sel.group, sel.sort) = (
            o.cfg.str("TreeSortMode").unwrap_or("Show_All").to_string(),
            o.cfg.str("TreeSortMode2").unwrap_or("Title").to_string(),
        );
        sel.username = o.cfg.str("Username").unwrap_or("").to_string();
        sel.stars_range = (
            o.cfg.num("DisplayStarsMinimum", 0.0),
            o.cfg.num("DisplayStarsMaximum", 10.0),
        );
        sel.rank = o.cfg.str("RankType").unwrap_or("Top").to_string();
        // the play mode song select restores (`LastPlayMode`: enum name, or its number)
        let lpm = o.cfg.str("LastPlayMode").unwrap_or("Osu");
        sel.play_mode = osm_render::select::MODE_CFG
            .iter()
            .position(|m| m.eq_ignore_ascii_case(lpm.trim()))
            .map(|i| i as i32)
            .or_else(|| lpm.trim().parse().ok().filter(|m| (0..4).contains(m)))
            .unwrap_or(0);
        sel.loc = o.strings().clone();
    }
    // the track's local + online offsets (see `refresh_track_offset`)
    let mut track_offsets: Option<(PathBuf, i32)> = None;
    let coll_db = std::fs::read(ctx.inst.join("collection.db"))
        .ok()
        .and_then(|b| osm_db::parse_collections(&b).ok());
    let coll_version = coll_db.as_ref().map_or(osm_assets::game_build(), |c| c.0);
    sel.collections = coll_db.map(|c| c.1).unwrap_or_default();
    // the collection whose menu is open; the one the collections dialog asks to delete
    let (mut menu_collection, mut coll_delete): (Option<String>, Option<String>) = (None, None);
    // the leaderboard score whose management dialog is open
    let mut score_menu: Option<osm_db::Score> = None;
    sel.mods = ctx.mods.get();
    sel.enter(
        t0.elapsed().as_secs_f64() * 1000.0,
        want.as_deref(),
        added.is_some(),
    );
    // song select's ctor: no beatmaps = `SongSelection_NoBeatmaps` (centre, 5000 ms), the beatmap listing in the browser at
    // 2500 ms, the menu at 5000 ms; a supporter goes to osu!direct instead. (Stable also counts a library of only audio-only entries,
    // editor stubs the port never makes, as empty.)
    sel.no_maps = empty;
    // picking a match's map (stable's `SelectMulti`): the play mode stays put in the tag modes
    sel.multi = ctx
        .multi
        .borrow()
        .current
        .as_ref()
        .filter(|_| ctx.multi.borrow().status == osm_render::multi::Status::Setup)
        .map(|m| {
            !matches!(
                m.team_type,
                osm_render::multi::team_type::TAG_COOP | osm_render::multi::team_type::TAG_TEAM_VS
            )
        });
    // a star rating filter set: once per session (play song select), Beige for 10 s, clicking opens the options at it
    static FILTER_WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !ctx.edit_select.get()
        && !sel.no_maps
        && sel.stars_range != (0.0, 10.0)
        && !FILTER_WARNED.swap(true, Relaxed)
    {
        let t = ctx
            .opts
            .borrow()
            .l("SongSelection_DifficultyFilteredWarning");
        ctx.notes.borrow_mut().show(
            &t,
            [245, 245, 220],
            10000.0,
            Some("options-song-select".into()),
            ctx.t0.elapsed().as_secs_f64() * 1000.0,
            win.get_size().1 as f32,
        );
    }
    let to_direct = empty && osm_render::bancho::supporter();
    let mut no_maps = (empty && !to_direct).then(|| {
        let now = t0.elapsed().as_secs_f64() * 1000.0;
        ctx.notice.borrow_mut().show(
            &ctx.opts.borrow().l("SongSelection_NoBeatmaps"),
            5000.0,
            now,
            win.get_size().1 as f32,
        );
        (now, false)
    });
    let mut lang_gen = ctx.opts.borrow().lang_gen;
    // a new selection's music: the random pick, or an imported map from another folder than the playing one
    let other = added
        .as_ref()
        .is_some_and(|a| cur.as_ref().is_none_or(|c| c.parent() != a.parent()));
    if pick.is_some() || other {
        if let Some(mut e) = engine.take() {
            e.stop()
        }
        if let Some(d) = sel.selected() {
            loader.request(&d.path, true)
        }
        *paused = false;
    }
    // OSM_PROFILE=1 (or =<ms>): print the frames slower than 25 ms (or <ms>) with where the time went (stderr)
    let profile = std::env::var("OSM_PROFILE").ok().map(|v| {
        Duration::from_secs_f64(
            v.parse::<f64>().ok().filter(|&ms| ms > 1.0).unwrap_or(25.0) / 1000.0,
        )
    });
    // NXUI: straight from the title screen, song select animates in over what it showed; Back always animates out to it
    if osm_render::extras::nxui::on() {
        sel.nxui_intro = ctx.seamless.get();
        sel.nxui_from = ctx.nxui_hand.take();
        // the background the title screen loaded (kept for next time if it isn't done yet)
        if ctx
            .nxui_bg
            .borrow()
            .as_ref()
            .is_some_and(|l| l.1.is_finished())
        {
            if let Some((p, l)) = ctx.nxui_bg.take() {
                if let Ok(img) = l.join() {
                    sel.nxui_preloaded(p, img)
                }
            }
        }
    }
    ctx.fade_in(win);
    // Play / Back chosen: the screen runs on without input until faded out
    let mut leaving: Option<Option<PathBuf>> = None;
    if to_direct {
        ctx.direct_next.set(true);
        leaving = Some(None);
        ctx.fade_out(false)
    }
    // the library after a Maintenance deletion, taken over when the screen reloads; leaving for a skin preview / the offset wizard
    let (mut reloaded, mut previewing, mut wizard): (
        Option<Vec<Vec<osm_render::select::Diff>>>,
        bool,
        bool,
    ) = (None, false, false);
    // a leaderboard row clicked: its ranking once the screen faded out; `watched`: leaving to watch its replay
    let (mut score_view, mut watched): (Option<usize>, bool) = (None, false);
    // preview switch (state = 0): another set's map fades the music out by 8 per update
    // (120/s here) down to 10 before its preview loads; a loaded preview starts at level 0 and the engine's restore
    // (`present`) fades it in, held at 0 until the engine's clock reaches it (the output lag). `fade_in_at`: song time the loaded preview starts at.
    let (mut switch, mut fade_in_at, mut last_now, mut last_sel): (
        Option<PathBuf>,
        Option<f64>,
        f64,
        _,
    ) = (None, None, f64::NAN, sel.selected().map(|d| d.path.clone()));
    // the mods when the mod selection opened: with Selected Mods ranking, closing it with other mods asks for the leaderboard again
    let mut mods_before: Option<i32> = None;
    // map updates' results (the map, whether its new file downloaded)
    let (up_tx, up_rx) = std::sync::mpsc::channel::<(PathBuf, bool)>();
    sel.connected = ctx.online.borrow().connected;
    sel.lb = std::mem::take(&mut *ctx.leaderboards.borrow_mut());
    sel.clock_offset = t0.duration_since(ctx.t0).as_secs_f64() * 1000.0;
    let result = loop {
        // song select shows BPM / length / pp at the player's speeds (a score's ranking opened from here sets stable's)
        {
            let (dt, ht) = user_rates(&ctx.opts.borrow().cfg);
            osm_beatmap::score::set_rates(dt, ht)
        }
        let f0 = Instant::now();
        win.update();
        // closing the window runs the Exit transition over song select, then quits; a close during it goes through
        if !ctx.exiting.get() && win.take_close_request() {
            if ctx.exit_needs_confirm(false) {
                if !ctx.dialogs.borrow().active() {
                    ctx.exit_prompt()
                }
            } else {
                play(&["!seeya"]);
                ctx.start_exit()
            }
        }
        if !win.is_open() {
            break None;
        }
        let now = t0.elapsed().as_secs_f64() * 1000.0;
        let (w, h) = win.get_size();
        if w == 0 || h == 0 {
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }
        let mut lap = vec![("input", f0.elapsed())];
        refresh_track_offset(track, sets, &mut track_offsets, &ctx.opts.borrow().cfg);
        let beat = music_beat(track.as_ref(), engine.as_ref());
        (ctx.opts.borrow_mut().beat, sel.beat) = (beat, beat);
        sel.clock = track
            .as_ref()
            .zip(engine.as_ref())
            .and_then(|(t, e)| menu::audio_clock(&t.bm, t.offset, e.song_time()))
            .map(|c| (c.time, c.offset, c.beat_len));
        sel.animate_cookie(
            now,
            track
                .as_ref()
                .zip(engine.as_ref())
                .map(|(t, e)| (t, e.song_time())),
        );
        ctx.screen.set(Screen::Select);
        let taken = ctx.volume(win, volume::Mode::Select, sfx, bank);
        // Maintenance actions run on the list song select holds; a deletion on a copy that replaces it when the screen reloads (its panels
        // index the list); the reload is stable's re-entry of the mode
        for md5 in ctx.unsubmitted.take() {
            if let Some(v) = reloaded.as_mut() {
                unsubmit(v, &md5);
            }
            for _ in 0..unsubmit(&mut sel.all, &md5) {
                let t = ctx.opts.borrow().l("Score_ErrorBeatmap");
                ctx.notes.borrow_mut().show_default(&t, now, h as f32)
            }
        }
        match ctx.lib_op.take() {
            Some(LibOp::DeleteUnranked) => {
                let mut v = reloaded.take().unwrap_or_else(|| sel.all.clone());
                ctx.run_lib_op(LibOp::DeleteUnranked, &mut v, h as f32);
                reloaded = Some(v)
            }
            Some(op) => ctx.run_lib_op(op, reloaded.as_mut().unwrap_or(&mut sel.all), h as f32),
            None => {}
        }
        if ctx.reload.take() && leaving.is_none() {
            ctx.reimport.set(true);
            leaving = Some(None);
            ctx.fade_out(false)
        }
        // the offset wizard: out of song select, which comes back afterwards (stable's callback mode)
        // the beatmap dialog's "Go to map": song select again, on that set (stable forces the mode change)
        if ctx.goto_set.get().is_some() && leaving.is_none() {
            ctx.reimport.set(true);
            leaving = Some(None);
            ctx.fade_out(false)
        }
        // a match joined from here (an invite): out to match setup, by way of the menu
        if ctx.multi_join.get() && leaving.is_none() {
            leaving = Some(None);
            ctx.fade_out(false)
        }
        if ctx.offset_wizard.take()
            && leaving.is_none()
            && wizard_ready(ctx, track.as_ref(), h as f32)
        {
            wizard = true;
            leaving = Some(None);
            ctx.fade_out(false)
        }
        // a skin preview's play: a plain fade, not song select's play outro
        if leaving.is_none() {
            if let Some(p) = ctx.preview_play.take() {
                previewing = true;
                leaving = Some(Some(p));
                ctx.fade_out(false)
            }
        }
        if std::mem::replace(&mut lang_gen, ctx.opts.borrow().lang_gen) != lang_gen {
            sel.loc = ctx.opts.borrow().strings().clone()
        }
        sel.parallax = ctx.opts.borrow().cfg.bool("MenuParallax", true);
        sel.unicode = show_unicode(&ctx.opts.borrow().cfg);
        // changing the star range or thumbnails (options open over song select) rebuilds the list
        let (thumbs, stars) = {
            let c = &ctx.opts.borrow().cfg;
            (
                c.bool("SongSelectThumbnails", true),
                (
                    c.num("DisplayStarsMinimum", 0.0),
                    c.num("DisplayStarsMaximum", 10.0),
                ),
            )
        };
        if (thumbs, stars) != (sel.thumbs, sel.stars_range) {
            (sel.thumbs, sel.stars_range) = (thumbs, stars);
            sel.reload(now)
        }
        // key presses go to the search box (stable keeps it focused)
        let ctrl = win.is_key_down(Key::ControlLeft) || win.is_key_down(Key::ControlRight);
        if !ctx.opts_took.get() && leaving.is_none() {
            for s in sel.search_input(now, win.edits()) {
                play(&[s])
            }
        }
        ctx.watch_songs(win, true);
        // F5 and dropped beatmaps re-enter song select through the import; a dropped skin goes to the menu
        let dropped = win.take_dropped();
        let goto = if leaving.is_none() && !ctx.opts_took.get() && win.is_key_pressed(Key::F5) {
            ctx.import_pending.set(true);
            ctx.full_import.set(true);
            Goto::Select
        } else {
            ctx.open_files_in(win, &dropped, Screen::Select, Some(&sel.all))
        };
        if goto != Goto::Stay && leaving.is_none() {
            ctx.reimport.set(goto == Goto::Select);
            leaving = Some(None);
            ctx.fade_out(false)
        }
        let mut keys = vec![];
        for (k, c) in [
            (Key::ArrowLeft, 'l'),
            (Key::ArrowRight, 'r'),
            (Key::Enter, '\n'),
            (Key::NumpadEnter, '\n'),
            (Key::Escape, '\x1b'),
            (Key::F1, '\u{F001}'),
            (Key::F2, '\u{F002}'),
            (Key::F3, '\u{F003}'),
        ] {
            if win.is_key_pressed(k) {
                keys.push(c)
            }
        }
        // Ctrl+1..4: switch play mode (first press only)
        if ctrl {
            for (k, c) in [
                (Key::Digit1, '\u{F011}'),
                (Key::Digit2, '\u{F012}'),
                (Key::Digit3, '\u{F013}'),
                (Key::Digit4, '\u{F014}'),
            ] {
                if win.is_key_pressed(k) {
                    keys.push(c)
                }
            }
        }
        // stable's carousel moves on every OS key repeat of Up/Down and PageUp/PageDown (the other keys act on the first press only)
        for (k, c) in [
            (Key::ArrowUp, 'u'),
            (Key::ArrowDown, 'd'),
            (Key::PageUp, 'U'),
            (Key::PageDown, 'D'),
        ] {
            for _ in 0..win.is_key_pressed(k) as usize + win.key_repeats(k) {
                keys.push(c)
            }
        }
        // arrows the volume overlay used are not song-select navigation
        if taken.keys {
            keys.retain(|c| !"udlr".contains(*c))
        }
        if ctx.alt_enter(win) {
            keys.retain(|&c| c != '\n')
        }
        if ctx.opts_took.get() || leaving.is_some() {
            keys.clear()
        }
        sel.mods = ctx.mods.get();
        if mods_before.is_some()
            && !ctx.mod_select.borrow().active()
            && mods_before.take() != Some(sel.mods)
            && sel.rank == "SelectedMod"
        {
            sel.refresh_scores(now, true)
        }
        // a map played in mania: the scroll speed top right; Ctrl + Plus / Minus (or the speed bindings) change it
        let mania_map = sel
            .selected()
            .filter(|d| d.app_mode == 3)
            .map(|d| d.path.clone());
        sel.speed_label = mania_map.as_ref().map_or_else(String::new, |p| {
            let mut speed = map_mania_speed(ctx, sets, p);
            if ctrl && !taken.keys && !ctx.opts_took.get() && leaving.is_none() {
                let (inc, dec) = {
                    let b = &ctx.opts.borrow().binds;
                    (b.key(MANIA_FASTER), b.key(MANIA_SLOWER))
                };
                let d = if win.is_xna_pressed("OemPlus") || win.is_xna_pressed(inc) {
                    1
                } else if win.is_xna_pressed("OemMinus") || win.is_xna_pressed(dec) {
                    -1
                } else {
                    0
                };
                if d != 0 {
                    speed = (speed + d).clamp(1, 40);
                    ctx.opts
                        .borrow_mut()
                        .cfg
                        .set("ManiaSpeed", speed.to_string());
                    if ctx.opts.borrow().cfg.bool("UsePerBeatmapManiaSpeed", false) {
                        if let Some(d) = sets.iter_mut().flatten().find(|d| &d.path == p) {
                            d.mania_speed = speed as u8
                        }
                    }
                    let msg = ctx
                        .opts
                        .borrow()
                        .l("ConfigMania_OsuManiaSpeedSet")
                        .replace("{0}", &mania_speed_text(ctx, speed));
                    ctx.notice.borrow_mut().show(&msg, 1750.0, now, h as f32);
                }
            }
            mania_speed_text(ctx, speed)
        });
        sel.shift = win.is_key_down(Key::ShiftLeft) || win.is_key_down(Key::ShiftRight);
        // Shift+Delete: the delete prompt
        if sel.shift && win.is_key_pressed(Key::Delete) && !ctx.opts_took.get() && leaving.is_none()
        {
            if let Some(d) = delete_options(ctx, &sel) {
                ctx.dialogs.borrow_mut().show(d)
            }
        }
        sel.leaving = leaving.is_some();
        // no beatmaps: stable's screen never took input (its input flag is only set once it initialises, which it doesn't)
        if sel.no_maps {
            keys.clear()
        }
        // Ctrl+A toggles Autoplay (the play song select only), then the mods are checked against the play mode
        if ctrl
            && win.is_xna_pressed("A")
            && !ctx.opts_took.get()
            && leaving.is_none()
            && !sel.no_maps
            && !ctx.edit_select.get()
            && sel.multi.is_none()
        {
            ctx.mods.set(osm_render::modselect::normalize_in(
                ctx.mods.get() ^ osm_render::modselect::AUTO,
                0,
                sel.play_mode,
            ));
        }
        // online leaderboards: the connection, supporter status and friends; the replies and avatars that arrived
        // (connecting asks for the leaderboard again, like stable's connect handler)
        let was = std::mem::replace(&mut sel.connected, ctx.online.borrow().connected);
        if sel.connected && !was {
            sel.refresh_scores(now, false)
        }
        for map in ctx.submitted.take() {
            sel.score_submitted(now, &map)
        }
        sel.supporter = sel.connected && osm_render::bancho::supporter();
        if sel.friends != *ctx.chat.borrow().friends() {
            sel.friends = ctx.chat.borrow().friends().clone()
        }
        for got in ctx.lb_chan.1.try_iter() {
            match got {
                LbGot::Scores(token, body) => {
                    let (ok, msg) = sel.online_scores(now, token, body.as_deref());
                    ctx.leaderboard_messages(ok, msg, h as f32)
                }
                LbGot::Avatar(id, img) => sel.avatar(now, id, img),
            }
        }
        sel.outside = !win.mouse_inside();
        // NXUI: the bottom bar's buttons stay in use with the mods panel up; clicking one closes it (Back and Mods do only that)
        let panel_now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
        sel.nxui_drop = ctx.mod_select.borrow().nxui_up(panel_now);
        let on_bar =
            ctx.bar_free.get() && leaving.is_none() && sel.nxui_on_bar(win.get_mouse_pos(), (w, h));
        let dismiss = on_bar && sel.nxui_pressed(win.mouse_buttons());
        if dismiss {
            ctx.mod_select.borrow_mut().nxui_dismiss(panel_now)
        }
        let (sounds, action) = sel.update(
            now,
            win.get_mouse_pos(),
            win.mouse_buttons(),
            if taken.wheel || leaving.is_some() || sel.no_maps {
                0.0
            } else {
                win.wheel()
            },
            &keys,
            (w, h),
            taken.mouse && !on_bar || sel.no_maps,
        );
        let action = if dismiss && matches!(action, Action::Back | Action::Mods) {
            Action::None
        } else {
            action
        };
        if let Some((token, query)) = sel.score_request.take() {
            ctx.send_scores_request(token, &query)
        }
        for id in sel.avatar_requests.drain(..) {
            let (tx, url) = (
                ctx.lb_chan.0.clone(),
                format!("{}/{id}", osm_render::bancho::web("a")),
            );
            std::thread::spawn(move || {
                let _ = tx.send(LbGot::Avatar(
                    id,
                    http_get(&url).and_then(|b| osm_assets::decode_any(&b)),
                ));
            });
        }
        // a hovered leaderboard row's tooltip
        if let Some(t) = sel.score_tooltip() {
            ctx.tip
                .borrow_mut()
                .set(Some(&t), ctx.t0.elapsed().as_secs_f64() * 1000.0)
        }
        // the carousel's menuclicks (hover, keyboard cursor, roll) are stable's UI sound call: one shared 50 ms gate, none while inactive
        let sounds: Vec<&str> = sounds
            .into_iter()
            .filter(|s| *s != "menuclick" || ctx.ui_sound())
            .collect();
        // (NXUI: lazer's sound for the new mode in the click's place)
        let mode_sound = action == Action::ModeChanged
            && super::extras::ruleset_sounds::play(ctx, sel.play_mode);
        let sounds: Vec<&str> = sounds
            .into_iter()
            .filter(|s| !mode_sound || *s != "click-short-confirm")
            .collect();
        lap.push(("update", f0.elapsed()));
        let dt = if last_now.is_nan() {
            0.0
        } else {
            now - last_now
        };
        last_now = now;
        // grouping / sort picked in the screen: into the cfg
        for (k, v) in [
            ("TreeSortMode", &sel.group),
            ("TreeSortMode2", &sel.sort),
            ("RankType", &sel.rank),
        ] {
            if ctx.opts.borrow().cfg.str(k) != Some(v.as_str()) {
                ctx.opts.borrow_mut().cfg.set(k, v.clone())
            }
        }
        // (a right click selects a set and opens its options in one frame; sets are folders, a regroup moves them around)
        let now_sel = sel.selected().map(|d| d.path.clone());
        let same_set = now_sel
            .as_ref()
            .zip(last_sel.as_ref())
            .is_some_and(|(a, b)| a.parent() == b.parent());
        if action == Action::Preview || action == Action::Options && !same_set {
            switch = now_sel.clone()
        }
        // (not for the roll's silent selections: no preview call, is in the skipped change block)
        else if now_sel != last_sel && same_set && !sel.rolling() {
            // same set, other difficulty: stable keeps the track only when the AudioFilename matches too; another file loads at once
            // (no fade-out) and fades in from its preview point
            let audio = |bm: &osm_beatmap::Beatmap| bm.general.get("AudioFilename").cloned();
            // shortcut: parses the whole .osu on the game thread (a hitch on huge maps), move to the loader if it shows
            let new_bm = now_sel
                .as_deref()
                .and_then(|p| std::fs::read(p).ok())
                .map(|b| osm_beatmap::parse(&osm_beatmap::decode(&b)));
            let same_audio = track.as_ref().zip(new_bm.as_ref()).is_some_and(|(t, bm)| {
                t.path.parent() == now_sel.as_deref().and_then(Path::parent)
                    && audio(&t.bm) == audio(bm)
            });
            if let (Some(p), false) = (now_sel.as_ref(), same_audio) {
                if let Some(mut e) = engine.take() {
                    e.stop()
                }
                loader.request(p, true);
                (switch, *paused) = (None, false);
            }
            // the same audio continues (now timed by the new map) and cuts the level to a third (before 98 % of the track)
            else if let (Some(t), Some(p), Some(bm)) = (track.as_mut(), now_sel.as_ref(), new_bm)
            {
                t.set_map(p, bm)
            }
            if let (true, Some(e), Some(t)) = (same_audio, engine.as_ref(), track.as_ref()) {
                if !*paused && e.song_time() / t.music.len_ms() < 0.98 {
                    ctx.music_k.set((ctx.music_k.get() / 3.0).floor().max(10.0))
                }
            }
        }
        last_sel = now_sel;
        if let Some(p) = switch.clone() {
            let k = (ctx.music_k.get() - 8.0 * 0.12 * dt).max(10.0);
            ctx.music_k.set(k);
            // nothing audible to fade: load at once (stable loads when the music is stopped)
            if k <= 10.0 || engine.is_none() || *paused {
                if let Some(mut e) = engine.take() {
                    e.stop()
                }
                loader.request(&p, true);
                (switch, *paused) = (None, false);
            }
        }
        if let Some((t, at, resumed)) = loader.poll() {
            if let Some(mut e) = engine.take() {
                e.stop()
            }
            *track = t;
            *engine = track
                .as_ref()
                .map(|t| osm_audio::Engine::start(Some(t.music.clone()), at));
            *paused = false;
            // the play's music continuing: the level drops to a third and fades back in, else it fades in from silence
            if resumed {
                ctx.music_k.set((ctx.music_k.get() / 3.0).floor().max(10.0))
            } else {
                fade_in_at = Some(at);
                ctx.music_k.set(0.0)
            }
        }
        if let (Some(at), Some(e)) = (fade_in_at, engine.as_ref()) {
            if e.song_time() < at {
                ctx.music_k.set(0.0)
            } else {
                fade_in_at = None
            }
        }
        // starting the map ("menuhit") leaves this screen, whose `sfx` stops when dropped: play it on the engine that outlives screens
        if action == Action::Play {
            ctx.ui_sfx.hits(
                sounds
                    .iter()
                    .map(|s| ctx.ui_voice(s))
                    .filter_map(|(s, pan)| Some((bank.named(s)?, pan)))
                    .map(|(s, pan)| osm_audio::Hit {
                        rate: 1.0,
                        t: 0.0,
                        s,
                        vol: 1.0,
                        pan,
                    })
                    .collect(),
            )
        } else {
            play(&sounds)
        }
        if let Some(s) = sel.notice.take() {
            ctx.notice.borrow_mut().show(&s, 5000.0, now, h as f32)
        }
        for (s, colour, ms) in sel.notify.drain(..) {
            ctx.notes
                .borrow_mut()
                .show(&s, colour, ms, None, now, h as f32)
        }
        // a collection header's menu: "{name}\nWhat do you want to do with this collection?", Delete / Cancel
        if let Some(name) = sel.collection_menu.take() {
            let o = ctx.opts.borrow();
            use osm_render::dialog::{Dialog, GRAY, ORANGE_RED};
            ctx.dialogs.borrow_mut().show(
                Dialog::new(o.l("SongSelection_ThisCollection").replace("{0}", &name))
                    .opt(
                        o.l("SongSelection_Delete"),
                        ORANGE_RED,
                        Some("delete-collection"),
                    )
                    .opt(o.l("General_Cancel"), GRAY, None),
            );
            menu_collection = Some(name);
        }
        // an update's download ended: the new file replaces the map's (stable's ReplaceWithUpdate), which reads again; the leaderboard
        // is asked for again either way
        for (path, ok) in up_rx.try_iter() {
            let tmp = update_tmp(&path);
            let fresh = ok
                .then(|| {
                    std::fs::remove_file(&path)
                        .and_then(|_| std::fs::rename(&tmp, &path))
                        .ok()
                })
                .flatten()
                .and_then(|_| osm_render::select::read_diff(ctx.inst, &path, None));
            if sel.update_finished(now, &path, fresh) {
                save_collections(ctx, coll_version, &sel.collections, h as f32)
            }
            // the watcher comes back once the file events have passed
            let until = ctx.t0.elapsed().as_secs_f64() * 1000.0 + 2000.0;
            for m in ctx
                .watch_mute
                .borrow_mut()
                .iter_mut()
                .filter(|m| Some(m.0.as_path()) == path.parent())
            {
                m.1 = until
            }
        }
        match ctx.dialog_pick.take() {
            Some("exit") => {
                play(&["!seeya"]);
                ctx.start_exit()
            }
            Some("update-map") => start_map_update(ctx, &mut sel, &up_tx, now),
            Some("forum-listing") => {
                if let Some(d) = sel.selected() {
                    open_url(&format!(
                        "{}/beatmaps/{}",
                        osm_render::bancho::web("osu"),
                        d.ids[0]
                    ))
                }
            }
            Some("forum-topic") => {
                if let Some(d) = sel.selected() {
                    open_url(&format!(
                        "{}/beatmapsets/{}/discussion/{}",
                        osm_render::bancho::web("osu"),
                        d.ids[1],
                        d.ids[0]
                    ))
                }
            }
            // the score management dialog: Delete score drops it from scores.db (its replay file stays) and the list reloads; Export
            // replay writes its replay file to Replays/
            Some("score-delete") => {
                if let Some(sc) = score_menu.take() {
                    let path = ctx.inst.join("scores.db");
                    if let Some(out) = std::fs::read(&path).ok().and_then(|b| {
                        osm_db::remove_score(&b, &sc.beatmap_md5, &sc)
                            .ok()
                            .flatten()
                    }) {
                        let tmp = path.with_extension("db.tmp");
                        if let Err(e) =
                            std::fs::write(&tmp, out).and_then(|_| std::fs::rename(&tmp, &path))
                        {
                            eprintln!("osmium: couldn't delete the score: {e}")
                        }
                    }
                    sel.reload_scores(now);
                }
            }
            Some("score-export") => {
                if let Some(sc) = score_menu.take() {
                    let title = sel
                        .selected()
                        .map(|d| {
                            osm_render::replay_overlay::display_title(
                                &d.artist,
                                &d.title,
                                &d.version,
                                &d.path.file_name().unwrap_or_default().to_string_lossy(),
                            )
                        })
                        .unwrap_or_default();
                    ctx.export_osr(
                        std::fs::read(scores::replay_path(
                            ctx.inst,
                            &sc.beatmap_md5,
                            sc.timestamp_ticks,
                        )),
                        &title,
                        h as f32,
                    );
                }
            }
            Some("delete-collection") => {
                if let Some(name) = menu_collection.take() {
                    sel.delete_collection(now, &name);
                    save_collections(ctx, coll_version, &sel.collections, h as f32);
                }
            }
            // the collections dialog's delete prompt: either way a new dialog opens (Esc on the prompt opens none)
            Some(id @ ("coll-delete-yes" | "coll-delete-no")) => {
                let mut cd = ctx.collections.borrow_mut();
                if let Some(name) = coll_delete.take().filter(|_| id == "coll-delete-yes") {
                    cd.remove(&name)
                }
                cd.reopen(now);
            }
            // Edit: the editor on the selected map (stable's ChangeMode(Edit))
            Some("edit") if leaving.is_none() => {
                if let Some(p) = sel.selected().map(|d| d.path.clone()) {
                    ctx.edit_next.set(true);
                    leaving = Some(Some(p));
                    ctx.fade_out(false)
                }
            }
            Some(id)
                if beatmap_option(ctx, &mut sel, id, h as f32, &mut || {
                    if let Some(mut e) = engine.take() {
                        e.stop()
                    }
                    *track = None
                }) =>
            {
                switch = sel.selected().map(|d| d.path.clone());
            }
            _ => {}
        }
        let events = ctx.collections.borrow_mut().take_events();
        for e in events {
            use osm_render::collections::Event;
            match e {
                Event::Changed => {
                    sel.collections = ctx.collections.borrow().collections.clone();
                    save_collections(ctx, coll_version, &sel.collections, h as f32)
                }
                Event::Notice(t) => ctx.notice.borrow_mut().show(&t, 1500.0, now, h as f32),
                Event::AskDelete(name) => {
                    let o = ctx.opts.borrow();
                    use osm_render::dialog::{Dialog, ORANGE_RED, YELLOW_GREEN};
                    ctx.dialogs.borrow_mut().show(
                        Dialog::new(
                            o.l("CollectionDialog_ConfirmDeleteCollection")
                                .replace("{0}", &name),
                        )
                        .overlay()
                        .opt(
                            o.l("General_Confirm"),
                            YELLOW_GREEN,
                            Some("coll-delete-yes"),
                        )
                        .opt(
                            o.l("General_Cancel"),
                            ORANGE_RED,
                            Some("coll-delete-no"),
                        ),
                    );
                    coll_delete = Some(name);
                }
                Event::Closed => sel.reload_collections(now),
            }
        }
        match action {
            Action::Options => {
                if let Some(d) = sel.selected() {
                    ctx.dialogs.borrow_mut().show(beatmap_options(ctx, d))
                }
            }
            Action::NotImplemented => ctx.not_implemented(h as f32),
            Action::User => ctx.user_panel(false),
            // the new mode is kept for next time, and mods it doesn't allow are dropped (taiko / catch: SpunOut, Autopilot;
            // mania: also Relax)
            Action::ModeChanged => {
                ctx.opts.borrow_mut().cfg.set(
                    "LastPlayMode",
                    osm_render::select::MODE_CFG[sel.play_mode as usize].into(),
                );
                ctx.mods.set(osm_render::modselect::normalize_in(
                    ctx.mods.get(),
                    0,
                    sel.play_mode,
                ));
            }
            // the update icon (stable's update check): a map you made asks first, as the update replaces your local changes
            Action::UpdateMap => {
                if let Some(d) = sel.selected() {
                    let o = ctx.opts.borrow();
                    if o.cfg.str("Username").is_some_and(|u| u == d.creator) {
                        use osm_render::dialog::{Dialog, GRAY, ORANGE_RED};
                        ctx.dialogs.borrow_mut().show(
                            Dialog::new(o.l("SongSelection_WarningDestroyChanges"))
                                .opt(
                                    o.l("SongSelection_DiscardLocalChanges"),
                                    ORANGE_RED,
                                    Some("update-map"),
                                )
                                .opt(o.l("SongSelection_KeepLocalChanges"), GRAY, None),
                        );
                    } else {
                        drop(o);
                        start_map_update(ctx, &mut sel, &up_tx, now)
                    }
                }
            }
            // the forum button: the map's listing / scores page or its modding discussion, in the browser
            Action::Forum => {
                use osm_render::dialog::{Dialog, GRAY, ORANGE_RED, YELLOW_GREEN};
                let o = ctx.opts.borrow();
                ctx.dialogs.borrow_mut().show(
                    Dialog::new(o.l("SongSelection_OpenOptions"))
                        .opt(
                            o.l("SongSelection_ListingScores"),
                            ORANGE_RED,
                            Some("forum-listing"),
                        )
                        .opt(
                            o.l("SongSelection_Topic"),
                            YELLOW_GREEN,
                            Some("forum-topic"),
                        )
                        .opt(o.l("General_Cancel"), GRAY, None),
                );
            }
            Action::Mods => {
                let mut m = ctx.mods.get();
                // on the clock it is updated and drawn with (`ctx.t0`, not the menu's `t0`), or its fade-in is already over
                // mania's multiplier weighs the key count against the selected map's own
                let mania_map = sel.selected().map(|d| {
                    (
                        d.mode == 3,
                        if d.mode == 3 {
                            d.cs.round_ties_even() as usize
                        } else {
                            osm_beatmap::mania::convert_keys_from(
                                (d.sliders + d.spinners) as i32,
                                (d.circles + d.sliders + d.spinners) as i32,
                                d.cs as f32,
                                d.od as f32,
                            )
                        },
                    )
                });
                mods_before = Some(m);
                ctx.mod_select.borrow_mut().show_for(
                    ctx.t0.elapsed().as_secs_f64() * 1000.0,
                    &mut m,
                    win.mouse_buttons(),
                    ctx.opts.borrow().l("ModSelection_Title"),
                    sel.play_mode,
                    mania_map,
                );
                ctx.mods.set(m);
            }
            // no fade: the player starts at once over the song select's outro (`ChangeMode(Play, false, 1000)`)
            // the editor's song select fades out to the editor
            Action::Play if ctx.edit_select.get() => {
                if let Some(p) = sel
                    .selected()
                    .map(|d| d.path.clone())
                    .filter(|_| leaving.is_none())
                {
                    ctx.edit_next.set(true);
                    leaving = Some(Some(p));
                    ctx.fade_out(false)
                }
            }
            // picking a match's map: back to match setup with it
            Action::Play if sel.multi.is_some() => {
                if let Some(p) = sel
                    .selected()
                    .map(|d| d.path.clone())
                    .filter(|_| leaving.is_none())
                {
                    leaving = Some(Some(p));
                    ctx.fade_out(false)
                }
            }
            Action::Play => {
                if let Some(p) = sel.selected().map(|d| d.path.clone()) {
                    // starting with Ctrl held adds Autoplay (Ctrl+Shift: Cinema too); the Player checks the mods against the play mode
                    use osm_render::modselect::{normalize_in, AUTO, CINEMA};
                    if ctrl {
                        ctx.mods.set(normalize_in(
                            ctx.mods.get() | AUTO | if sel.shift { CINEMA } else { 0 },
                            0,
                            sel.play_mode,
                        ))
                    }
                    // an instant mode change marks the fade idle first, so a fade-in in progress goes on from its level in the player
                    let (v, _, ft) = ctx.fade.get();
                    ctx.fade.set((v, Fade::Idle, ft));
                    sel.start_play(now);
                    break Some(p);
                }
            }
            Action::Back => {
                ctx.edit_select.set(false);
                leaving = Some(None);
                if !sel.nxui_leave(now) {
                    ctx.fade_out(false)
                }
            }
            Action::Score(k) if leaving.is_none() => {
                score_view = Some(k);
                leaving = Some(None);
                ctx.fade_out(false)
            }
            Action::ScoreMenu(k) => {
                if let Some(sc) = sel.score(k).cloned() {
                    use osm_render::dialog::{Dialog, GRAY, YELLOW_GREEN};
                    let o = ctx.opts.borrow();
                    ctx.dialogs.borrow_mut().show(
                        Dialog::new(o.l("ScoreDialog_ScoreManagement"))
                            .opt(
                                o.l("ScoreDialog_DeleteScore"),
                                YELLOW_GREEN,
                                Some("score-delete"),
                            )
                            .opt(
                                o.l("ScoreDialog_ExportReplay"),
                                [173, 216, 230],
                                Some("score-export"),
                            )
                            .opt(o.l("General_Close"), GRAY, None),
                    );
                    score_menu = Some(sc);
                }
            }
            _ => {}
        }
        if let Some((t, opened)) = no_maps.as_mut() {
            if now - *t >= 2500.0 && !std::mem::replace(opened, true) {
                open_url(&format!(
                    "{}/?p=beatmaplist",
                    osm_render::bancho::web("osu")
                ))
            }
            if now - *t >= 5000.0 && leaving.is_none() {
                leaving = Some(None);
                ctx.fade_out(false)
            }
        }
        if sel.nxui_left(now) && !ctx.faded() {
            ctx.cut()
        }
        if ctx.faded() {
            // the score's ranking; back from it, song select starts over (the caller runs it again)
            if let Some(k) = score_view.take() {
                let (sc, path, offs) = (
                    sel.score(k).cloned(),
                    sel.selected().map(|d| d.path.clone()),
                    sel.selected().map_or(0, |d| d.offsets.0 + d.offsets.1),
                );
                if let (Some(sc), Some(path)) = (sc, path) {
                    if let Some(w) = saved_ranking(
                        win,
                        ctx,
                        &sc,
                        sel.score_online(k),
                        &path,
                        engine.as_ref(),
                        offs,
                    ) {
                        *ctx.watch_replay.borrow_mut() = Some(w);
                        watched = true;
                        break Some(path);
                    }
                }
                ctx.reimport.set(true);
                break None;
            }
            if std::mem::take(&mut wizard) {
                // the wizard shows the menu's background, not the map's
                let bg = SkinLookup {
                    builtin: &[],
                    ..ctx.skin()
                }
                .find("menu-background.jpg")
                .filter(|_| osm_render::extras::supporter_skin())
                .map(|f| Arc::new(f.img))
                .or_else(|| {
                    menu::MenuSprites::builtin_bg(ctx.builtin, ctx.menu_bg.get().max(1))
                        .map(Arc::new)
                });
                if let Some(t) = track.as_ref() {
                    run_offset_wizard(
                        win,
                        ctx,
                        t,
                        engine,
                        true,
                        track_offsets.as_ref().map_or(0, |c| c.1),
                        bg.map(|b| (b, 0.4)),
                    )
                }
                *paused = false;
                ctx.reimport.set(true);
            }
            if let Some(r) = leaving.take() {
                break r;
            }
            if ctx.exiting.get() {
                break None;
            }
        }
        // the preview loops from its preview point
        if let (Some(e), Some(t)) = (engine.as_mut(), track.as_ref()) {
            if e.song_time() > t.music.len_ms() - 200.0 {
                e.stop();
                *engine = Some(osm_audio::Engine::start(
                    Some(t.music.clone()),
                    t.preview_ms,
                ))
            }
        }
        if let Some(d) = sel.selected() {
            ctx.np_listening(&d.path, || {
                osm_render::chat::NowPlaying::listening(
                    &d.artist,
                    &d.title,
                    &d.path.file_name().unwrap_or_default().to_string_lossy(),
                    (d.ids[0], d.ids[1]),
                )
            });
        }
        // osmium's own: at the speed mods' speed (not for the editor's pick)
        if let Some(e) = engine.as_mut() {
            let (tempo, freq) = preview_speed(
                &ctx.opts.borrow().cfg,
                if ctx.edit_select.get() {
                    0
                } else {
                    ctx.mods.get()
                },
            );
            e.set_speed(tempo, freq)
        }
        ctx.music_level(engine.as_ref());
        ctx.preview_hold(engine.as_ref());
        lap.push(("audio", f0.elapsed()));
        {
            let b = ctx.builtin;
            if let Some(p) = ctx.reskin_bg(move |s| SongSelect::load_skin(s, b)) {
                sel.apply_skin(p)
            }
        }
        // ctx.t0 clock -> this screen's t0 clock (NaN stays NaN)
        sel.exit_at = ctx.exit_at.get() - t0.duration_since(ctx.t0).as_secs_f64() * 1000.0;
        if sel.nxui_going_back() {
            let audio = menu::Audio {
                track: track.as_ref(),
                song_ms: engine.as_ref().map_or(0.0, |e| e.song_time()),
                playing: engine.is_some() && !*paused,
                level: (ctx.music_k.get() / 100.0) as f32,
            };
            sel.nxui_live = live(now, (w, h), win.get_mouse_pos(), &audio);
        }
        let cv = sel.draw(now, (w, h), &ctx.sprites());
        // missing panel thumbnails (stable's web sprite: b.ppy.sh/thumb/<set>l.jpg into Data/bt); renamed into place so a partial file is never read
        // (osmium's beatmap source: from the source game first)
        for (set, path, bg) in sel.thumb_requests.drain(..) {
            std::thread::spawn(move || {
                if osm_render::extras::source_thumbs::fill(set, &path, bg.as_deref()) {
                    return Some(());
                }
                let b = http_get(&format!(
                    "{}/thumb/{set}l.jpg",
                    osm_render::bancho::web("b")
                ))?;
                let tmp = path.with_extension("part");
                std::fs::create_dir_all(path.parent()?)
                    .and_then(|_| std::fs::write(&tmp, b))
                    .and_then(|_| std::fs::rename(&tmp, &path))
                    .ok()
            });
        }
        // while the beatmap-change flash shows and no transition runs, song select forces the bloom renderer on, whatever the Shaders
        // option: mag 0.004, additive, alpha = flash / 1.18
        let flash = sel.flash(now);
        if flash > 0.0 && ctx.fade.get().1 == Fade::Idle {
            ctx.bloom.set(Some((0.004, flash / 1.18)))
        }
        lap.push(("draw", f0.elapsed()));
        ctx.present(win, cv);
        ctx.save_due(&sel.all);
        lap.push(("present", f0.elapsed()));
        if profile.is_some_and(|t| f0.elapsed() > t) {
            let mut prev = Duration::ZERO;
            eprintln!(
                "slow frame {:.1} ms ({action:?}): {}",
                f0.elapsed().as_secs_f64() * 1e3,
                lap.iter()
                    .map(|(n, t)| {
                        let d = *t - prev;
                        prev = *t;
                        format!("{n} {:.1}", d.as_secs_f64() * 1e3)
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        ctx.limit(win);
    };
    *ctx.leaderboards.borrow_mut() = std::mem::take(&mut sel.lb);
    *ctx.lent_set_ids.borrow_mut() = None;
    if result.is_some() && !previewing && !watched {
        *sets = reloaded.unwrap_or_else(|| sel.all.clone());
        *ctx.outro.borrow_mut() = Some((sel, t0));
    } else {
        *sets = reloaded.unwrap_or_else(|| std::mem::take(&mut sel.all))
    }
    result
}

/// The beatmapset's name: "Artist - Title", just the title without an artist, the .osu file
/// name without either. No difficulty: "… [Version]" is built separately.
/// cfg ShowUnicode; on by default when the language is Chinese, Japanese or Korean.
pub(crate) fn show_unicode(cfg: &options::Cfg) -> bool {
    cfg.bool(
        "ShowUnicode",
        matches!(cfg.str("Language"), Some("zh" | "ja" | "ko")),
    )
}

/// Beatmap options (the editor's song select has no Remove from Unplayed / Clear local scores / Edit).
pub(crate) fn beatmap_options(
    ctx: &Ctx,
    d: &osm_render::select::Diff,
) -> osm_render::dialog::Dialog {
    use osm_render::dialog::*;
    let o = ctx.opts.borrow();
    let lilac = [208, 125, 216];
    let dlg = Dialog::new(
        o.l("SongSelection_ThisBeatmap")
            .replace("{0}", &display_name(d)),
    )
    .opt(
        o.l("SongSelection_Collection"),
        YELLOW_GREEN,
        Some("collections"),
    )
    .opt(o.l("SongSelection_Delete"), ORANGE_RED, Some("delete"));
    let dlg = if ctx.edit_select.get() {
        dlg
    } else {
        dlg.opt(
            o.l("SongSelection_RemoveFromUnplayed"),
            lilac,
            Some("unplayed"),
        )
        .opt(
            o.l("SongSelection_ClearLocalScores"),
            lilac,
            Some("clear-scores"),
        )
        .opt(o.l("SongSelection_Edit"), ORANGE_RED, Some("edit"))
    };
    dlg.opt(o.l("General_Cancel"), GRAY, None)
}

/// The delete prompt (beatmap options' Delete..., Shift+Delete): a folder with several maps (not osz2) offers all difficulties, only
/// this one or every visible map; otherwise the whole beatmap.
pub(crate) fn delete_options(
    ctx: &Ctx,
    sel: &osm_render::select::SongSelect,
) -> Option<osm_render::dialog::Dialog> {
    use osm_render::dialog::*;
    let d = sel.selected()?;
    let o = ctx.opts.borrow();
    let dlg = Dialog::new(
        o.l("SongSelection_DeleteFromDisk")
            .replace("{0}", &display_title(d)),
    );
    let dlg = if sel
        .all
        .iter()
        .flatten()
        .filter(|x| x.path.parent() == d.path.parent())
        .count()
        > 1
        && !d.osz2
    {
        dlg.opt(
            o.l("SongSelection_DeleteAllDifficulties"),
            ORANGE_RED,
            Some("delete-set"),
        )
        .opt(
            o.l("SongSelection_DeleteOnlyThisDifficulty"),
            ORANGE_RED,
            Some("delete-map"),
        )
        .opt(
            o.l("SongSelection_DeleteAllVisible"),
            RED,
            Some("delete-visible"),
        )
    } else {
        dlg.opt(
            o.l("SongSelection_DeleteThisBeatmap"),
            ORANGE_RED,
            Some("delete-set"),
        )
    };
    Some(dlg.opt(o.l("SongSelection_NoCancel"), GRAY, None))
}

/// A beatmap options pick (and the prompts it opens). Remove from Unplayed: clears the flag and notifies in SkyBlue for 3000 ms.
/// Deleting stops the music first (`free_music`) and returns true: the selection moved, its preview starts anew.
pub(crate) fn beatmap_option(
    ctx: &Ctx,
    sel: &mut osm_render::select::SongSelect,
    id: &str,
    h: f32,
    free_music: &mut dyn FnMut(),
) -> bool {
    use osm_render::dialog::*;
    let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    let Some(d) = sel.selected().cloned() else {
        return false;
    };
    let confirm = |q: String, id: &'static str| {
        let o = ctx.opts.borrow();
        Dialog::new(q)
            .overlay()
            .opt(o.l("General_Confirm"), YELLOW_GREEN, Some(id))
            .opt(o.l("General_Cancel"), ORANGE_RED, None)
    };
    match id {
        "unplayed" => {
            sel.edit_selected(|d| d.played = true);
            let t = ctx
                .opts
                .borrow()
                .l("SongSelection_RemovedFromUnplayedSongs")
                .replace("{0}", &display_name(&d));
            ctx.notes
                .borrow_mut()
                .show(&t, [135, 206, 235], 3000.0, None, now, h);
        }
        "delete" => {
            if let Some(dlg) = delete_options(ctx, sel) {
                ctx.dialogs.borrow_mut().show(dlg)
            }
        }
        "collections" => {
            let set = sel
                .all
                .iter()
                .flatten()
                .filter(|x| x.path.parent() == d.path.parent())
                .map(map_md5)
                .collect();
            let library = sel
                .all
                .iter()
                .flatten()
                .map(|x| x.md5.clone())
                .filter(|m| !m.is_empty())
                .collect();
            let target = osm_render::collections::Target {
                md5: map_md5(&d),
                set,
                title: d.display_title_full(false),
                set_title: display_name(&d),
            };
            ctx.collections.borrow_mut().show(
                now,
                sel.collections.clone(),
                library,
                target,
                ctx.opts.borrow().strings(),
            );
        }
        "clear-scores" => ctx.dialogs.borrow_mut().show(confirm(
            "Are you sure you want to delete all local scores on this beatmap?".into(),
            "clear-scores-yes",
        )),
        "clear-scores-yes" => {
            if let Err(e) = clear_scores(ctx.inst, &d) {
                eprintln!("clearing scores: {e}")
            }
            let t = ctx
                .opts
                .borrow()
                .l("SongSelection_ClearedScores")
                .replace("{0}", &display_name(&d));
            ctx.notes
                .borrow_mut()
                .show(&t, [50, 205, 50], 3000.0, None, now, h);
        }
        "delete-visible" => {
            let n = sel.visible_maps();
            let o = ctx.opts.borrow();
            let mut notes = ctx.notes.borrow_mut();
            if n == 0 {
                notes.show_default(&o.l("SongSelection_NoMapsVisible"), now, h)
            } else if n == sel.all.iter().map(Vec::len).sum::<usize>() {
                notes.show_default(&o.l("SongSelection_CantDeleteAllMaps"), now, h)
            } else {
                let q = o
                    .l("SongSelection_ConfirmDeleteManyBeatmaps")
                    .replace("{0}", &n.to_string());
                drop((o, notes));
                ctx.dialogs
                    .borrow_mut()
                    .show(confirm(q, "delete-visible-yes"));
            }
        }
        "delete-set" | "delete-map" | "delete-visible-yes" => {
            free_music();
            ctx.watch.mute();
            // stable's "all visible" deletes the current difficulty once per counted map, each time the selection moves on to its
            // neighbour (the count can't change while the prompt is open: dialogs take all input)
            let n = if id == "delete-visible-yes" {
                sel.visible_maps()
            } else {
                1
            };
            for _ in 0..n {
                let Some(d) = sel.selected().cloned() else {
                    break;
                };
                let dir = d.path.parent().unwrap_or(Path::new("")).to_path_buf();
                let mut deleted = ctx.db_deleted.borrow_mut();
                let gone: Vec<PathBuf> = if id == "delete-set" {
                    let t = ctx
                        .opts
                        .borrow()
                        .l("SongSelection_DeletedFromDisk")
                        .replace("{0}", &display_title(&d));
                    ctx.notes.borrow_mut().show(&t, RED, 3000.0, None, now, h);
                    let maps: Vec<PathBuf> = sel
                        .all
                        .iter()
                        .flatten()
                        .filter(|x| x.path.parent() == Some(&dir))
                        .map(|x| x.path.clone())
                        .collect();
                    // a map right in the Songs folder: only its audio file goes
                    if dir == osm_assets::songs_dir(ctx.inst) {
                        let audio = std::fs::read(&d.path).ok().and_then(|b| {
                            osm_beatmap::parse(&osm_beatmap::decode(&b))
                                .general
                                .get("AudioFilename")
                                .map(|a| dir.join(a.trim()))
                        });
                        if let Some(a) = audio {
                            let _ = osm_assets::trash::send(&a);
                        }
                        deleted.extend(maps.iter().cloned());
                    } else if osm_assets::trash::send(&dir)
                        .inspect_err(|e| eprintln!("deleting {}: {e}", dir.display()))
                        .is_ok()
                    {
                        deleted.push(dir)
                    }
                    maps
                } else {
                    if osm_assets::trash::send(&d.path)
                        .inspect_err(|e| eprintln!("deleting {}: {e}", d.path.display()))
                        .is_ok()
                    {
                        deleted.push(d.path.clone())
                    }
                    vec![d.path.clone()]
                };
                drop(deleted);
                sel.remove_maps(now, &gone);
            }
            ctx.watch.unmute();
            ctx.save_db(&sel.all);
            ctx.library_gen.set(ctx.library_gen.get() + 1);
            return true;
        }
        _ => ctx.not_implemented(h),
    }
    false
}

/// collection.db: stable marks it dirty and saves it later; written at once here (via a temp file) so it can't be lost.
/// Where a map update downloads to: the .osu file's name + "_" (stable's).
pub(crate) fn update_tmp(path: &Path) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push("_");
    PathBuf::from(p)
}

/// Starts updating the selected map (stable's UpdateDifficulty): its icon fades, the watcher ignores its folder, and the server's
/// current .osu (`/web/maps/<file name>`) downloads beside it; the result comes back on `tx`.
/// shortcut: osz2 packages can't be updated (the library has none yet: stable reads them packed, the port doesn't load them)
pub(crate) fn start_map_update(
    ctx: &Ctx,
    sel: &mut osm_render::select::SongSelect,
    tx: &std::sync::mpsc::Sender<(PathBuf, bool)>,
    now: f64,
) {
    let Some(path) = sel.selected().map(|d| d.path.clone()) else {
        return;
    };
    sel.update_started(now);
    if let Some(dir) = path.parent() {
        ctx.watch_mute
            .borrow_mut()
            .push((dir.to_path_buf(), f64::INFINITY))
    }
    let name = path
        .file_name()
        .map_or(String::new(), |f| f.to_string_lossy().into_owned());
    let url = format!(
        "{}/web/maps/{}",
        osm_render::bancho::web("osu"),
        osm_render::leaderboard::url_encode(&name)
    );
    let tx = tx.clone();
    std::thread::spawn(move || {
        let tmp = update_tmp(&path);
        let ok = http_get(&url).is_some_and(|b| std::fs::write(&tmp, b).is_ok());
        if !ok {
            let _ = std::fs::remove_file(&tmp);
        }
        let _ = tx.send((path, ok));
    });
}

pub(crate) fn save_collections(ctx: &Ctx, version: i32, cs: &[(String, Vec<String>)], h: f32) {
    let tmp = ctx.inst.join("collection.db.tmp");
    if std::fs::write(&tmp, osm_db::write_collections(version, cs))
        .and_then(|_| std::fs::rename(&tmp, ctx.inst.join("collection.db")))
        .is_err()
    {
        ctx.notes.borrow_mut().show_default(
            "Couldn't save collection.db.",
            ctx.t0.elapsed().as_secs_f64() * 1000.0,
            h,
        )
    }
}
