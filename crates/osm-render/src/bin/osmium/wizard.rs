use super::*;

/// The offset wizard needs a timed map: the current one has timing points (stable: else `Options_OffsetWizard_NotTimed`, a big centre
/// message for 3 s).
pub(crate) fn wizard_ready(ctx: &Ctx, track: Option<&menu::Track>, h: f32) -> bool {
    let ok = track.is_some_and(|t| !t.bm.timing_points.is_empty());
    if !ok {
        let s = ctx.opts.borrow().l("Options_OffsetWizard_NotTimed");
        ctx.notice
            .borrow_mut()
            .show(&s, 3000.0, ctx.t0.elapsed().as_secs_f64() * 1000.0, h)
    }
    ok
}

/// The offset wizard (stable's OptionsOffsetWizard mode) with the current song: a song select preview starts over from 0 unlooped
/// (`restart`), the menu's track carries on. `local_online`: the map's own offsets. Back / Esc / closing the window returns.
pub(crate) fn run_offset_wizard(
    win: &mut Window,
    ctx: &Ctx,
    track: &menu::Track,
    engine: &mut Option<osm_audio::Engine>,
    restart: bool,
    local_online: i32,
    bg: Option<(Arc<osm_assets::Image>, f32)>,
) {
    close_options(ctx);
    // (stable's mode change resets the window title)
    win.set_title("osu!");
    if restart {
        if let Some(mut e) = engine.take() {
            e.stop()
        }
        *engine = Some(osm_audio::Engine::start(Some(track.music.clone()), 0.0))
    }
    let sfx = osm_audio::Engine::start(None, 0.0);
    let loc = ctx.opts.borrow().strings().clone();
    let mut wz = osm_render::offset_wizard::OffsetWizard::new(
        &ctx.skin(),
        ctx.builtin,
        move |k| loc.get(k).cloned().unwrap_or_else(|| k.to_string()),
        bg,
    );
    ctx.fade_in(win);
    let (mut leaving, mut prev) = (false, 0);
    while win.is_open() {
        win.update();
        let (w, h) = win.get_size();
        if w == 0 || h == 0 {
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }
        if win.take_close_request() && !leaving {
            leaving = true;
            ctx.fade_out(false)
        }
        ctx.screen.set(Screen::Wizard);
        let taken = ctx.volume(win, volume::Mode::Select, &sfx, &ctx.bank);
        ctx.alt_enter(win);
        let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
        let offset = clock_offset(
            track.bm.format_version,
            local_online,
            &ctx.opts.borrow().cfg,
        );
        let sync = engine
            .as_ref()
            .and_then(|e| menu::audio_clock(&track.bm, offset, e.song_time()))
            .map(|c| (c.time - c.offset, c.beat_len));
        let buttons = if taken.mouse || leaving {
            0
        } else {
            win.mouse_buttons() & 1
        };
        let keys = !taken.keys && !ctx.opts_took.get() && !leaving;
        let n = |k| {
            if keys {
                win.is_key_pressed(k) as usize + win.key_repeats(k)
            } else {
                0
            }
        };
        let i = osm_render::offset_wizard::In {
            mouse: win.get_mouse_pos(),
            held: win.mouse_buttons(),
            press: buttons & !prev != 0,
            release: prev & !buttons != 0,
            wheel: if taken.wheel || leaving {
                0.0
            } else {
                win.wheel()
            },
            up: n(Key::ArrowUp),
            down: n(Key::ArrowDown),
            shift: win.is_key_down(Key::ShiftLeft) || win.is_key_down(Key::ShiftRight),
            escape: keys && win.is_key_pressed(Key::Escape),
            sync,
        };
        prev = buttons;
        wz.offset_text = ctx.opts.borrow().cfg.num("Offset", 0.0).to_string();
        wz.parallax = ctx.opts.borrow().cfg.bool("MenuParallax", true);
        let out = wz.update(
            now,
            &i,
            (w, h),
            engine
                .as_ref()
                .and_then(|e| music_beat(Some(track), Some(e))),
        );
        if out.offset != 0 {
            let mut o = ctx.opts.borrow_mut();
            let v = (o.cfg.num("Offset", 0.0) as i32 + out.offset).clamp(-300, 300);
            o.cfg.set("Offset", v.to_string());
        }
        for s in out.sounds {
            let (s, pan) = ctx.ui_voice(s);
            if let Some(x) = ctx.bank.named(s) {
                sfx.hits(vec![osm_audio::Hit {
                    rate: 1.0,
                    t: 0.0,
                    s: x,
                    vol: 1.0,
                    pan,
                }])
            }
        }
        if out.back && !leaving {
            leaving = true;
            ctx.fade_out(false)
        }
        if leaving && ctx.faded() {
            break;
        }
        ctx.music_level(engine.as_ref());
        if ctx.reskin() {
            wz.reskin(&ctx.skin(), ctx.builtin)
        }
        let cv = wz.draw(now, (w, h), &ctx.sprites());
        ctx.present(win, cv);
        ctx.limit(win);
    }
}
