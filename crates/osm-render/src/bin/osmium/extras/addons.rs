//! osmium's add-ons in the game (`osm_render::extras::addons`; off with LEGACY=1): each frame's hand-off, what they ask for, and the screen that
//! plays a map with an add-on's ruleset.
use super::super::*;
use osm_render::extras::addons::{self as ad, FrameInput, Out};

/// The `Add-ons` folder in the data folder.
pub(crate) fn addons_dir(inst: &Path) -> PathBuf {
    inst.join("Add-ons")
}

impl Ctx<'_> {
    fn addon_input<'a>(
        &self,
        win: &'a Window,
        size: (usize, usize),
        screen: &'static str,
        cfg: &'a dyn Fn(&str) -> Option<String>,
    ) -> FrameInput<'a> {
        let (keys_down, keys_pressed) = win.xna_keys();
        let clicked = win.is_mouse_pressed(MouseButton::Left) as i32
            | (win.is_mouse_pressed(MouseButton::Right) as i32) << 1;
        FrameInput {
            screen,
            now: self.t0.elapsed().as_secs_f64() * 1000.0,
            size,
            mouse: win.get_mouse_pos(),
            buttons: win.mouse_buttons(),
            clicked,
            wheel: win.wheel(),
            keys_down,
            keys_pressed,
            typed: win.typed(),
            cfg,
        }
    }

    /// Each frame (`present`, before the overlays): add-ons switched on / off in the options are (un)loaded, then they get the frame
    /// to draw on (over the screen, under the overlays and the cursor).
    pub(crate) fn addons_frame(&self, win: &Window, cv: &mut osm_render::draw::Canvas) {
        if !ad::supported() {
            return;
        }
        let cfg = |k: &str| self.opts.borrow().cfg.str(k).map(str::to_string);
        let mut out = std::mem::take(&mut *self.addons_out.borrow_mut());
        out.extend(ad::sync(&cfg));
        if !self.in_ruleset.get() {
            let screen = if self.mode.get() == volume::Mode::Edit {
                "edit"
            } else {
                ad::screen_name(&format!("{:?}", self.screen.get()))
            };
            let input = self.addon_input(win, (cv.w, cv.h), screen, &cfg);
            out.extend(ad::frame(cv, &input));
        }
        self.apply_addon_out(out, cv.h as f32);
    }

    /// Carry out what add-ons asked for.
    pub(crate) fn apply_addon_out(&self, out: Vec<Out>, h: f32) {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        for o in out {
            match o {
                Out::Notify(t, c) => self.notes.borrow_mut().show(&t, c, 5000.0, None, now, h),
                Out::Notice(t) => self.notice.borrow_mut().show(&t, 2000.0, now, h),
                Out::Sound(n, vol) => {
                    if let Some(s) = self.bank.named(&n) {
                        self.ui_sfx.hits(vec![osm_audio::Hit {
                            rate: 1.0,
                            t: 0.0,
                            s,
                            vol,
                            pan: 0.0,
                        }])
                    }
                }
                Out::Sample(s, vol) => self.ui_sfx.hits(vec![osm_audio::Hit {
                    rate: 1.0,
                    t: 0.0,
                    s,
                    vol,
                    pan: 0.0,
                }]),
                Out::Config(k, v) => self.opts.borrow_mut().cfg.set(&k, v),
                // their strings and controls in the options, their replaced images and sounds in the skin
                Out::Reloaded => {
                    self.opts.borrow_mut().rebuild();
                    self.skin_edited()
                }
                Out::OpenFolder(p) => open_folder(&p),
            }
        }
    }

    /// An options panel button of the Add-ons section (`addons:…` / `addon:…`).
    pub(crate) fn addon_button(&self, key: &str, h: f32) {
        let cfg = |k: &str| self.opts.borrow().cfg.str(k).map(str::to_string);
        let out = ad::button(key, &cfg);
        self.apply_addon_out(out, h)
    }

    /// The ruleset chosen in Options > Add-ons, when it is there.
    pub(crate) fn addon_ruleset(&self) -> Option<String> {
        let k = self
            .opts
            .borrow()
            .cfg
            .str("AddonRuleset")
            .filter(|k| !k.is_empty())?
            .to_string();
        ad::rulesets().iter().any(|r| r.0 == k).then_some(k)
    }
}

/// A map played with an add-on's ruleset: the song from a 1.5 s lead-in, the map's background dimmed, the ruleset's update and
/// draw each frame. Esc (or closing the window) quits; the ruleset ending, or the song's end, finishes. Its result shows as a
/// notification. Nothing is submitted or saved.
pub(crate) fn run_ruleset(win: &mut Window, ctx: &Ctx, map_path: &Path, key: &str) {
    close_options(ctx);
    let (now, h) = (
        ctx.t0.elapsed().as_secs_f64() * 1000.0,
        win.get_size().1 as f32,
    );
    let Ok(raw) = std::fs::read(map_path) else {
        return;
    };
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&raw));
    let folder = map_path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let mode = bm
        .general
        .get("Mode")
        .and_then(|m| m.trim().parse::<i32>().ok())
        .unwrap_or(0);
    if bm.hit_objects.is_empty() || !ad::ruleset_start(key, &bm, mode, ctx.mods.get()) {
        ctx.notes
            .borrow_mut()
            .show_default(&ctx.opts.borrow().l("Player_CantLoadBeatmap"), now, h);
        let (_, out) = ad::ruleset_end(true);
        return ctx.apply_addon_out(out, h);
    }
    let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.as_str());
    win.set_title(&format!(
        "osu!  - {} - {} [{}]",
        m("Artist"),
        m("Title"),
        m("Version")
    ));
    let music = bm
        .general
        .get("AudioFilename")
        .and_then(|f| osm_render::storyboard::find_ci(&folder, f.trim()))
        .and_then(|p| osm_audio::Music::open(&p));
    let mut engine = osm_audio::Engine::start(music, -1500.0);
    let sfx = osm_audio::Engine::start(None, 0.0);
    let bg = bm
        .background
        .as_ref()
        .and_then(|f| std::fs::read(osm_render::storyboard::find_ci(&folder, f)?).ok())
        .and_then(|b| osm_assets::decode_any(&b))
        .map(Arc::new);
    ctx.in_ruleset.set(true);
    ctx.fade_in(win);
    let (mut leaving, mut quit) = (false, false);
    let mut trail: Vec<Input> = vec![];
    while win.is_open() {
        win.update();
        let (w, h) = win.get_size();
        if w == 0 || h == 0 {
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }
        if win.take_close_request() && !leaving {
            (leaving, quit) = (true, true);
            ctx.fade_out(false)
        }
        ctx.screen.set(Screen::Play);
        let taken = ctx.volume(win, volume::Mode::Play, &sfx, &ctx.bank);
        ctx.alt_enter(win);
        let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
        if !leaving && !taken.keys && win.is_key_pressed(Key::Escape) {
            (leaving, quit) = (true, true);
            ctx.fade_out(false)
        }
        let mut cv = osm_render::draw::Canvas::new(w, h, 0);
        if let Some(i) = &bg {
            // cover the screen, at a quarter of its brightness
            let k = (w as f32 / i.w as f32).max(h as f32 / i.h as f32);
            cv.cmds.push(osm_render::draw::Cmd::Sprite {
                img: i.clone(),
                cx: w as f32 / 2.0,
                cy: h as f32 / 2.0,
                w: i.w as f32 * k,
                h: i.h as f32 * k,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [0.25; 3],
                alpha: 1.0,
                additive: false,
            });
        }
        if !leaving {
            let cfg = |k: &str| ctx.opts.borrow().cfg.str(k).map(str::to_string);
            let input = ctx.addon_input(win, (w, h), "ruleset", &cfg);
            let step = ad::ruleset_frame(&mut cv, &input, engine.song_time());
            if step.done || engine.music_ended() {
                leaving = true;
                ctx.fade_out(false)
            }
        }
        // the skin's cursor and its trail
        let mouse = win.get_mouse_pos();
        trail.push(Input {
            t: now as i32,
            x: mouse.0,
            y: mouse.1,
            keys: win.mouse_buttons(),
        });
        trail.retain(|p| p.t >= now as i32 - 1000);
        osm_render::skinned::draw_cursor_inputs(
            &mut cv,
            &ctx.sprites(),
            &trail,
            now as i32,
            h as f32 / 480.0,
            |x, y| (x, y),
        );
        ctx.music_level(Some(&engine));
        ctx.present(win, cv);
        if leaving && ctx.faded() {
            break;
        }
        ctx.limit(win);
    }
    engine.stop();
    ctx.in_ruleset.set(false);
    let (result, out) = ad::ruleset_end(quit);
    let (now, h) = (
        ctx.t0.elapsed().as_secs_f64() * 1000.0,
        win.get_size().1 as f32,
    );
    ctx.apply_addon_out(out, h);
    if let Some(r) = result.filter(|r| !r.is_empty()) {
        ctx.notes
            .borrow_mut()
            .show(&r, [120, 200, 255], 8000.0, None, now, h)
    }
}
