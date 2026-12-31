//! Multiplayer's screens (stable's `Lobby` and `MatchSetup` modes) and the match packets' effects on the game.
use super::*;
use osm_render::multi::{Effect, Status, Text};

/// Where multiplayer goes next (stable's `ChangeMode` from its screens).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MultiGoto {
    Lobby,
    Setup,
    Play,
    Menu,
}

impl Ctx<'_> {
    fn multi_text(&self, t: &Text) -> String {
        match t {
            Text::Key(k) => self.opts.borrow().l(k),
            Text::Lit(s) => s.clone(),
        }
    }

    /// Carry out what the multiplayer session asks for (any screen: packets arrive anywhere).
    pub(crate) fn multi_apply(&self, fx: Vec<Effect>, h: f32) {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        for e in fx {
            match e {
                Effect::Send(id, p) => self.online.borrow().net.send(online::Cmd::Packet(id, p)),
                Effect::Sound(n) => {
                    let (n, pan) = self.ui_voice(n);
                    if let Some(s) = self.bank.named(n) {
                        self.ui_sfx.hits(vec![osm_audio::Hit {
                            rate: 1.0,
                            t: 0.0,
                            s,
                            vol: 1.0,
                            pan,
                        }])
                    }
                }
                Effect::Massive(t, ms) => {
                    let t = self.multi_text(&t);
                    self.notice.borrow_mut().show(&t, ms, now, h)
                }
                Effect::ClearMassive => self.notice.borrow_mut().clear(now),
                Effect::Notify(t, c, ms) => {
                    let t = self.multi_text(&t);
                    match c {
                        Some(c) => self.notes.borrow_mut().show(&t, c, ms, None, now, h),
                        None => self.notes.borrow_mut().show_default(&t, now, h),
                    }
                }
                Effect::Joined(id) | Effect::Left(id) => {
                    let name = self
                        .chat
                        .borrow()
                        .user_info(id)
                        .map_or_else(|| format!("#{id}"), |u| u.name);
                    let (t, c) = if matches!(e, Effect::Joined(_)) {
                        (format!("{name} joined the game."), [154, 205, 50])
                    } else {
                        (format!("{name} left the game."), [255, 69, 0])
                    };
                    self.notes.borrow_mut().show(&t, c, 3000.0, None, now, h);
                }
                Effect::SyncMods => self.multi_sync_mods(),
                Effect::ClearMods => self.mods.set(0),
                Effect::AskPassword(m) => *self.multi_ask.borrow_mut() = Some(m),
                // (joined from elsewhere: stable's forced mode change to match setup)
                Effect::ToSetup => {
                    if self.screen.get() == Screen::Multi {
                        self.multi_goto.set(Some(MultiGoto::Setup))
                    } else {
                        self.multi_join.set(true)
                    }
                }
                Effect::ToLobby => self.multi_goto.set(Some(MultiGoto::Lobby)),
                Effect::ToMenu => self.multi_goto.set(Some(MultiGoto::Menu)),
                Effect::StartPlay => self.multi_goto.set(Some(MultiGoto::Play)),
            }
        }
    }

    /// stable's `MatchSetup.syncMods`: the match's mods, plus the own slot's free mods.
    pub(crate) fn multi_sync_mods(&self) {
        let s = self.multi.borrow();
        let Some(m) = &s.current else { return };
        let me = osm_render::bancho::ME
            .read()
            .unwrap()
            .as_ref()
            .map_or(0, |m| m.id);
        let own = m.slot_of(me).map_or(0, |k| {
            m.slot_mods[k] as i32 & osm_render::multi::FREE_MOD_ALLOWED
        });
        self.mods.set(m.mods as i32 | own);
    }

    /// The map multiplayer starts from (stable's `BeatmapManager.Current`): display title, MD5, beatmap id, file.
    pub(crate) fn multi_current_map(&self) -> Option<(String, String, i32, PathBuf)> {
        let want = self.multi_map.borrow().clone();
        let sets = self.sets.borrow();
        let d = sets
            .iter()
            .flatten()
            .find(|d| Some(&d.path) == want.as_ref())
            .or_else(|| sets.iter().flatten().next())?;
        Some((
            super::library::display_title(d),
            super::library::map_md5(d),
            d.ids[0],
            d.path.clone(),
        ))
    }

    /// stable's `ChatEngine.JoinGame`: an invite / osu://mp link / Discord join asks for the match by id.
    pub(crate) fn join_game(&self, id: &str, password: &str, h: f32) {
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        if self.multi.borrow().current.is_some() {
            let t = self.opts.borrow().l("ChatEngine_AlreadyInMatch");
            return self.notes.borrow_mut().show_default(&t, now, h);
        }
        if self.mode.get() == volume::Mode::Edit {
            return self.notes.borrow_mut().show_default(
                "Please exit the editor before trying to join a multiplayer game",
                now,
                h,
            );
        }
        let Ok(id) = id.parse::<i32>() else { return };
        let fx = self.multi.borrow_mut().join_id(id, password);
        self.multi_apply(fx, h);
    }

    /// A user for the multiplayer screens; unknown ones are asked for (their presence and avatar).
    pub(crate) fn multi_user(&self, id: i32) -> Option<osm_render::lobby::UserInfo> {
        let u = self.chat.borrow().user_info(id);
        let mut asked = self.multi_asked.borrow_mut();
        if !asked.contains(&id) {
            asked.push(id);
            let net = &self.online.borrow().net;
            if u.is_none() {
                net.send(online::Cmd::Presence(vec![id]))
            }
            net.send(online::Cmd::Avatar(id));
        }
        u
    }
}

/// Multiplayer from the main menu: the lobby, match setup and match plays, until one of them goes back to the menu.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_multi(
    win: &mut Window,
    ctx: &Ctx,
    play: &dyn Fn(&[&str]),
    sfx: &osm_audio::Engine,
    bank: &osm_audio::Bank,
    bg: (Arc<osm_assets::Image>, f32),
    track: &mut Option<menu::Track>,
    engine: &mut Option<osm_audio::Engine>,
) {
    // (a match joined from elsewhere starts at its setup)
    ctx.multi_join.set(false);
    let mut next = if ctx.multi.borrow().status == Status::Setup {
        MultiGoto::Setup
    } else {
        MultiGoto::Lobby
    };
    while win.is_open() && !ctx.exiting.get() {
        next = match next {
            MultiGoto::Lobby => {
                if let Some(e) = engine.as_mut() {
                    e.set_speed(1.0, 1.0)
                }
                run_lobby(win, ctx, play, sfx, bank, bg.clone())
            }
            MultiGoto::Setup => run_setup(win, ctx, play, sfx, bank, bg.clone(), track, engine),
            MultiGoto::Play => run_match_play(win, ctx, engine),
            MultiGoto::Menu => break,
        };
    }
    // (leaving for the menu from match setup leaves the match)
    let mut fx = vec![];
    ctx.multi.borrow_mut().leave_game(false, &mut fx);
    ctx.multi_apply(fx, win.get_size().1 as f32);
    ctx.multi.borrow_mut().status = Status::None;
}

/// The lobby (from the main menu's Multiplayer); returns where to go next.
pub(crate) fn run_lobby(
    win: &mut Window,
    ctx: &Ctx,
    play: &dyn Fn(&[&str]),
    sfx: &osm_audio::Engine,
    bank: &osm_audio::Bank,
    bg: (Arc<osm_assets::Image>, f32),
) -> MultiGoto {
    use osm_render::lobby::{Act, Filters, In, Lobby};
    win.set_title("osu!");
    close_options(ctx);
    let t0 = Instant::now();
    let filters = {
        let c = &ctx.opts.borrow().cfg;
        Filters {
            mode: c.num("LobbyPlayMode", -1.0) as i32,
            existing_only: c.bool("LobbyShowExistingOnly", false),
            friends_only: c.bool("LobbyShowFriendsOnly", false),
            in_progress: c.bool("LobbyShowInProgress", true),
            full: c.bool("LobbyShowFull", false),
            locked: c.bool("LobbyShowPassworded", true),
        }
    };
    let mut lobby = Lobby::new(
        &ctx.skin(),
        ctx.builtin,
        |k| ctx.opts.borrow().l(k),
        filters,
    );
    let h = win.get_size().1 as f32;
    // stable's `Initialize`: out of any match, into the lobby and its channel
    {
        let mut s = ctx.multi.borrow_mut();
        s.current = None;
        s.in_lobby_screen = true;
        s.status = if s.status == Status::None {
            Status::None
        } else {
            Status::Lobby
        };
        let fx = s.join_lobby();
        drop(s);
        ctx.multi_apply(fx, h);
        let mut chat = ctx.chat.borrow_mut();
        chat.want(osm_render::chat::Want::Open("#lobby".into()));
        chat.want(osm_render::chat::Want::Show);
    }
    ctx.multi_goto.set(None);
    let md5s: std::collections::HashSet<String> = ctx
        .sets
        .borrow()
        .iter()
        .flatten()
        .map(|d| d.md5.clone())
        .collect();
    let has_map = |md5: &str| md5s.contains(md5);
    let (mut dark, parallax) = (bg.1, ctx.opts.borrow().cfg.bool("MenuParallax", true));
    let mut leaving: Option<MultiGoto> = None;
    let mut hist: Vec<Input> = vec![];
    ctx.fade_in(win);
    while win.is_open() {
        win.update();
        let (w, hh) = win.get_size();
        if w == 0 || hh == 0 {
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }
        let now = t0.elapsed().as_secs_f64() * 1000.0;
        if win.take_close_request() && leaving.is_none() {
            leaving = Some(MultiGoto::Menu);
            ctx.fade_out(false)
        }
        ctx.screen.set(Screen::Multi);
        let taken = ctx.volume(win, volume::Mode::Select, sfx, bank);
        ctx.alt_enter(win);
        // stable's `Update`: without a connection, back to the menu with a notification
        if !ctx.online.borrow().connected && leaving.is_none() {
            let t = ctx.opts.borrow().l("Lobby_Bancho_Fail");
            ctx.notes.borrow_mut().show_default(
                &t,
                ctx.t0.elapsed().as_secs_f64() * 1000.0,
                hh as f32,
            );
            leaving = Some(MultiGoto::Menu);
            ctx.fade_out(false);
        }
        if let Some(g) = ctx.multi_goto.take() {
            if leaving.is_none() {
                leaving = Some(g);
                ctx.fade_out(false)
            }
        }
        if let Some(m) = ctx.multi_ask.borrow_mut().take() {
            lobby.password_dialog(now, m)
        }
        let keys = !taken.keys
            && !ctx.opts_took.get()
            && leaving.is_none()
            && !ctx.chat.borrow().visible()
            || lobby.form_open();
        let i = In {
            mouse: win.get_mouse_pos(),
            buttons: win.mouse_buttons(),
            wheel: if taken.wheel { 0.0 } else { win.wheel() },
            edits: if keys && lobby.form_open() {
                win.edits()
            } else {
                &[]
            },
            escape: keys && win.is_key_pressed(Key::Escape),
            enter: keys && (win.is_key_pressed(Key::Enter) || win.is_key_pressed(Key::NumpadEnter)),
            taken: taken.mouse,
            leaving: leaving.is_some(),
        };
        // the list re-lays out when it changed
        if std::mem::take(&mut ctx.multi.borrow_mut().lobby_dirty) {
            let matches = ctx.multi.borrow().matches.clone();
            lobby.relayout(
                now,
                &matches,
                &|id| ctx.multi_user(id),
                &has_map,
                ctx.online.borrow().connected,
            );
        }
        let matches = ctx.multi.borrow().matches.clone();
        let (sounds, act) = lobby.update(now, &i, (w, hh), &matches);
        play(&sounds);
        let h = hh as f32;
        match act {
            Act::None | Act::NewPassword(_) => {}
            Act::Back => {
                if leaving.is_none() {
                    play(&["menuback"]);
                    leaving = Some(MultiGoto::Menu);
                    ctx.fade_out(false)
                }
            }
            Act::Mode(m) => {
                ctx.opts
                    .borrow_mut()
                    .cfg
                    .set("LobbyPlayMode", m.to_string());
                ctx.multi.borrow_mut().lobby_dirty = true
            }
            Act::NewGame => {
                let status = ctx.multi.borrow().status;
                if !ctx.online.borrow().connected {
                    let t = ctx.opts.borrow().l("Lobby_LoginFirst");
                    ctx.notes.borrow_mut().show_default(
                        &t,
                        ctx.t0.elapsed().as_secs_f64() * 1000.0,
                        h,
                    )
                } else if status != Status::Creating {
                    if ctx.sets.borrow().iter().all(Vec::is_empty) {
                        let t = ctx.opts.borrow().l("Lobby_NoBeatmapsAvailable");
                        ctx.notes.borrow_mut().show_default(
                            &t,
                            ctx.t0.elapsed().as_secs_f64() * 1000.0,
                            h,
                        )
                    } else {
                        let name = osm_render::bancho::ME
                            .read()
                            .unwrap()
                            .as_ref()
                            .map_or_else(String::new, |m| m.name.clone());
                        lobby.create_dialog(now, &name)
                    }
                }
            }
            Act::Create {
                name,
                password,
                public_history,
                slots,
            } => {
                let Some((title, md5, id, _)) = ctx.multi_current_map() else {
                    continue;
                };
                let me = osm_render::bancho::ME
                    .read()
                    .unwrap()
                    .as_ref()
                    .map_or(0, |m| m.id);
                let m = osm_render::multi::Match::new(
                    &name,
                    password,
                    slots,
                    (&title, &md5, id),
                    0,
                    me,
                    0,
                );
                let fx = ctx.multi.borrow_mut().create(m, public_history);
                ctx.multi_apply(fx, h);
            }
            Act::Join(m) => {
                let fx = ctx.multi.borrow_mut().join_match(&m, None);
                ctx.multi_apply(fx, h)
            }
            Act::JoinWithPassword(m, pw) => {
                let fx = ctx.multi.borrow_mut().join_match(&m, Some(pw));
                ctx.multi_apply(fx, h)
            }
            Act::QuickJoin => {
                let mode = lobby.filters.mode;
                let (rank, country, pp) =
                    osm_render::bancho::ME
                        .read()
                        .unwrap()
                        .as_ref()
                        .map_or((0, 0, 0), |m| {
                            (
                                m.rank,
                                m.country.unwrap_or(0),
                                m.stats.as_ref().map_or(0, |s| s.pp),
                            )
                        });
                let recommended = if pp > 0 {
                    (pp as f64).powf(0.4) * 0.195
                } else {
                    0.0
                };
                // shortcut: osu!.db's star ratings stand in for the old "eyup" stars stable falls back to when none were computed
                let stars = |m: &osm_render::multi::Match| {
                    ctx.sets
                        .borrow()
                        .iter()
                        .flatten()
                        .find(|d| d.md5 == m.beatmap_md5)
                        .map(|d| {
                            let k = (m.mode as usize).min(3);
                            let s = d.mod_stars_by[k]
                                .iter()
                                .find(|e| {
                                    e.0 == (m.mods as i32
                                        & (osm_render::modselect::EZ
                                            | osm_render::modselect::HR
                                            | osm_render::modselect::DT
                                            | osm_render::modselect::HT))
                                })
                                .map(|e| e.1)
                                .or(d.stars_by[k])
                                .unwrap_or(-1.0);
                            (s, d.stars_by[k].unwrap_or(0.0))
                        })
                };
                let pick = ctx.multi.borrow_mut().quick_join(mode, |m| {
                    osm_render::multi::quick_join_score(
                        m,
                        |id| ctx.multi_user(id).map(|u| (u.rank, u.friend, u.country)),
                        (rank, country, recommended),
                        stars(m),
                    )
                });
                match pick {
                    Some(m) => {
                        let fx = ctx.multi.borrow_mut().join_match(&m, None);
                        ctx.multi_apply(fx, h)
                    }
                    None => {
                        let t = ctx.opts.borrow().l("Lobby_QuickJoin_Fail");
                        ctx.notes.borrow_mut().show(
                            &t,
                            [255, 0, 0],
                            1500.0,
                            None,
                            ctx.t0.elapsed().as_secs_f64() * 1000.0,
                            h,
                        )
                    }
                }
            }
            Act::Notify(t) => {
                ctx.notes
                    .borrow_mut()
                    .show_default(&t, ctx.t0.elapsed().as_secs_f64() * 1000.0, h)
            }
        }
        // the create dialog closes once the server answered
        if lobby.form_open() && matches!(leaving, Some(MultiGoto::Setup)) {
            lobby.close_form(now)
        }
        if leaving.is_some() && ctx.faded() {
            break;
        }
        // toward the mode's background dim (BackgroundAlpha 0.6)
        dark += (0.4 - dark) * 0.04;
        let mut cv = osm_render::draw::Canvas::new(w, hh, 0);
        draw_menu_bg(&mut cv, &bg.0, dark, parallax.then(|| win.get_mouse_pos()));
        let users = |id| ctx.multi_user(id);
        let blackness = if ctx.multi.borrow().status != Status::Lobby {
            0.6
        } else {
            0.0
        };
        lobby.draw(&mut cv, now, &matches, &users, blackness);
        let (mx, my) = win.get_mouse_pos();
        track_cursor(
            &mut hist,
            Input {
                t: now as i32,
                x: mx,
                y: my,
                keys: if taken.mouse { 0 } else { win.mouse_buttons() },
            },
        );
        osm_render::skinned::draw_cursor_inputs(
            &mut cv,
            &ctx.sprites(),
            &hist,
            now as i32,
            hh as f32 / 480.0,
            |x, y| (x, y),
        );
        ctx.present(win, cv);
        ctx.limit(win);
    }
    let goto = leaving.unwrap_or(MultiGoto::Menu);
    // stable's `Dispose` → `LeaveLobby`: the lobby is left; in the lobby proper its channel goes and the chat hides unless it was open
    ctx.multi.borrow_mut().in_lobby_screen = false;
    if goto != MultiGoto::Setup && goto != MultiGoto::Play {
        let (fx, in_lobby) = ctx.multi.borrow_mut().leave_lobby();
        ctx.multi_apply(fx, win.get_size().1 as f32);
        if in_lobby {
            let mut chat = ctx.chat.borrow_mut();
            chat.want(osm_render::chat::Want::Remove("#lobby".into()));
            if !ctx.multi_chat_open.get() {
                chat.want(osm_render::chat::Want::Hide)
            }
        }
    }
    goto
}

/// The menu background as osu!direct draws it: covering the window, darkened, following the mouse (parallax).
pub(crate) fn draw_menu_bg(
    cv: &mut osm_render::draw::Canvas,
    bg: &Arc<osm_assets::Image>,
    dark: f32,
    mouse: Option<(f32, f32)>,
) {
    let (wf, hf) = (cv.w as f32, cv.h as f32);
    let (par, zoom) = match mouse {
        Some(m) => (((m.0 - wf / 2.0) / 180.0, (m.1 - hf / 2.0) / 180.0), 1.01),
        None => ((0.0, 0.0), 1.0),
    };
    let s = (wf / bg.w as f32).max(hf / bg.h as f32) * zoom;
    cv.cmds.push(osm_render::draw::Cmd::Sprite {
        img: bg.clone(),
        cx: wf / 2.0 - par.0,
        cy: hf / 2.0 - par.1,
        w: bg.w as f32 * s,
        h: bg.h as f32 * s,
        ang: 0.0,
        uv: [0.0, 0.0, 1.0, 1.0],
        tint: [1.0 - dark; 3],
        alpha: 1.0,
        additive: false,
    });
}

/// Match setup (stable's `MatchSetup` mode); returns where to go next.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_setup(
    win: &mut Window,
    ctx: &Ctx,
    play: &dyn Fn(&[&str]),
    sfx: &osm_audio::Engine,
    bank: &osm_audio::Bank,
    bg: (Arc<osm_assets::Image>, f32),
    track: &mut Option<menu::Track>,
    engine: &mut Option<osm_audio::Engine>,
) -> MultiGoto {
    use osm_render::lobby::In;
    use osm_render::match_setup::{Act, MatchSetup};
    win.set_title("osu!");
    close_options(ctx);
    let t0 = Instant::now();
    let me = || {
        osm_render::bancho::ME
            .read()
            .unwrap()
            .as_ref()
            .map_or(0, |m| m.id)
    };
    let mut ms = MatchSetup::new(&ctx.skin(), ctx.builtin, |k| ctx.opts.borrow().l(k));
    ms.set_tag_colour(ctx.multi.borrow().tag_colour);
    {
        let mut s = ctx.multi.borrow_mut();
        if s.status == Status::Playing {
            s.status = Status::Setup
        }
        (s.setup_dirty, s.song_dirty, s.host_dirty) = (true, true, true);
    }
    ctx.multi_goto.set(None);
    let mut loader = Loader::new();
    let (mut dark, parallax) = (bg.1, ctx.opts.borrow().cfg.bool("MenuParallax", true));
    let mut leaving: Option<MultiGoto> = None;
    // Esc once warns, twice leaves; the slot the host's actions are for; the mods before the mod select opened
    let mut confirm_exit = false;
    let mut host_slot = None;
    let mut mods_before: Option<i32> = None;
    let mut lib_gen = ctx.library_gen.get();
    let mut music_paused = false;
    let mut hist: Vec<Input> = vec![];
    // an outdated copy of the match's map being updated (`DownloadMap`): the .osu downloads beside it
    let (up_tx, up_rx) = std::sync::mpsc::channel::<(PathBuf, bool)>();
    let mut updating = false;
    ctx.fade_in(win);
    while win.is_open() {
        win.update();
        let (w, hh) = win.get_size();
        if w == 0 || hh == 0 {
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }
        let now = t0.elapsed().as_secs_f64() * 1000.0;
        let h = hh as f32;
        if win.take_close_request() && leaving.is_none() {
            leaving = Some(MultiGoto::Menu);
            ctx.fade_out(false)
        }
        ctx.screen.set(Screen::Multi);
        let taken = ctx.volume(win, volume::Mode::Select, sfx, bank);
        ctx.alt_enter(win);
        if !ctx.online.borrow().connected && leaving.is_none() {
            let t = ctx.opts.borrow().l("MatchSetup_NeedsBancho");
            ctx.notes
                .borrow_mut()
                .show_default(&t, ctx.t0.elapsed().as_secs_f64() * 1000.0, h);
            leaving = Some(MultiGoto::Menu);
            ctx.fade_out(false);
        }
        if let Some(g) = ctx.multi_goto.take() {
            if leaving.is_none() {
                leaving = Some(g);
                ctx.fade_out(g != MultiGoto::Play)
            }
        }
        let Some(m) = ctx.multi.borrow().current.clone() else {
            if leaving.is_none() {
                leaving = Some(MultiGoto::Lobby);
                ctx.fade_out(false)
            }
            ctx.present(win, osm_render::draw::Canvas::new(w, hh, 0));
            continue;
        };
        let is_host = ctx.multi.borrow().is_host;
        // the match changed: out when we're no longer in it, else the screen follows
        if std::mem::take(&mut ctx.multi.borrow_mut().setup_dirty) {
            if m.slot_of(me()).is_none() {
                let mut fx = vec![];
                ctx.multi.borrow_mut().leave_game(true, &mut fx);
                ctx.multi_apply(fx, h);
            } else {
                play(&ms.refresh(now, &m, me(), is_host));
                ctx.multi_sync_mods();
                // the match's mode is the play mode (stable's `Player.Mode`)
                if last_play_mode(ctx) != m.mode as i32 {
                    ctx.opts.borrow_mut().cfg.set(
                        "LastPlayMode",
                        osm_render::select::MODE_CFG[m.mode as usize & 3].into(),
                    );
                    ctx.multi.borrow_mut().song_dirty = true
                }
            }
        }
        // the host's map goes to the match when it differs (`SetHost` → `ChangeBeatmap(false)`)
        if std::mem::take(&mut ctx.multi.borrow_mut().host_dirty) && is_host {
            let cur = ctx.multi_current_map();
            let fx = ctx.multi.borrow_mut().change_beatmap(
                false,
                cur.as_ref().map(|(t, md5, id, _)| {
                    (t.as_str(), md5.as_str(), *id, multi_map_mode(ctx, md5))
                }),
                ctx.t0.elapsed().as_millis() as i32,
            );
            ctx.multi_apply(fx, h);
        }
        for (path, ok) in up_rx.try_iter() {
            let tmp = super::select_screen::update_tmp(&path);
            let fresh = ok
                .then(|| {
                    std::fs::remove_file(&path)
                        .and_then(|_| std::fs::rename(&tmp, &path))
                        .ok()
                })
                .flatten()
                .and_then(|_| osm_render::select::read_diff(ctx.inst, &path, None));
            if let Some(d) = fresh {
                if let Some(old) = ctx
                    .sets
                    .borrow_mut()
                    .iter_mut()
                    .flatten()
                    .find(|d| d.path == path)
                {
                    *old = d
                }
            }
            let until = ctx.t0.elapsed().as_secs_f64() * 1000.0 + 2000.0;
            for w in ctx
                .watch_mute
                .borrow_mut()
                .iter_mut()
                .filter(|w| Some(w.0.as_path()) == path.parent())
            {
                w.1 = until
            }
            ctx.multi.borrow_mut().song_dirty = true;
        }
        // an import (a finished download, F5) may have brought the map
        if lib_gen != ctx.library_gen.get() {
            lib_gen = ctx.library_gen.get();
            ctx.multi.borrow_mut().song_dirty = true
        }
        // the map's panel and whether it's here (`UpdateSong`); its music plays from the start
        if std::mem::take(&mut ctx.multi.borrow_mut().song_dirty) {
            let m = ctx.multi.borrow().current.clone().unwrap_or(m.clone());
            let unicode = ctx.opts.borrow().cfg.bool("ShowUnicode", false);
            if m.beatmap_md5.is_empty() {
                ms.song(
                    now,
                    osm_render::match_setup::SongPanel::Changing,
                    m.mode,
                    unicode,
                )
            } else {
                let found = ctx
                    .sets
                    .borrow()
                    .iter()
                    .flatten()
                    .find(|d| d.md5 == m.beatmap_md5)
                    .cloned();
                let known = m.beatmap_id > 0
                    && ctx
                        .sets
                        .borrow()
                        .iter()
                        .flatten()
                        .any(|d| d.ids[0] == m.beatmap_id);
                use osm_render::match_setup::SongPanel;
                match &found {
                    Some(d) => {
                        ms.song(now, SongPanel::Found(d), m.mode, unicode);
                        let path = &d.path;
                        *ctx.multi_map.borrow_mut() = Some(path.clone());
                        if track.as_ref().is_none_or(|t| &t.path != path) {
                            loader.request(path, false)
                        }
                    }
                    None => {
                        ms.song(
                            now,
                            SongPanel::Missing {
                                name: &m.beatmap_name,
                                known,
                                has_id: m.beatmap_id > 0,
                            },
                            m.mode,
                            unicode,
                        );
                        if let Some(mut e) = engine.take() {
                            e.stop()
                        }
                        *track = None;
                    }
                }
                let fx = ctx.multi.borrow_mut().song_found(found.is_some(), me());
                ctx.multi_apply(fx, h);
            }
        }
        if let Some((t, at, _)) = loader.poll() {
            if let Some(mut e) = engine.take() {
                e.stop()
            }
            *track = t;
            *engine = track
                .as_ref()
                .map(|t| osm_audio::Engine::start(Some(t.music.clone()), at));
            music_paused = false;
        }
        // osmium's own: the map info and the song at the player's speeds
        {
            let (dt, ht) = user_rates(&ctx.opts.borrow().cfg);
            osm_beatmap::score::set_rates(dt, ht)
        }
        if let Some(e) = engine.as_mut() {
            let (tempo, freq) = preview_speed(&ctx.opts.borrow().cfg, ctx.mods.get());
            e.set_speed(tempo, freq)
        }
        // the own mods changed in the mod select: the server hears of it as it closes
        if mods_before.is_some()
            && !ctx.mod_select.borrow().active()
            && mods_before.take() != Some(ctx.mods.get())
        {
            let fx = ctx.multi.borrow().mods_changed(ctx.mods.get());
            ctx.multi_apply(fx, h);
        }
        // the host's actions on another player
        match ctx.dialog_pick.take() {
            Some("mp-host") => {
                if let Some(i) = host_slot {
                    let fx = ctx.multi.borrow().transfer_host(i);
                    ctx.multi_apply(fx, h)
                }
            }
            Some("mp-kick") => {
                if let Some(i) = host_slot {
                    use osm_render::dialog::*;
                    let name = ctx
                        .multi_user(m.user[i])
                        .map_or_else(String::new, |u| u.name);
                    let o = ctx.opts.borrow();
                    ctx.dialogs.borrow_mut().show(
                        Dialog::new(format!("Kick {name}?"))
                            .opt(o.l("General_Yes"), YELLOW_GREEN, Some("mp-kick-yes"))
                            .opt(o.l("General_No"), GRAY, None),
                    );
                }
            }
            Some("mp-kick-yes") => {
                if let Some(i) = host_slot {
                    let fx = ctx.multi.borrow().lock_slot(i);
                    ctx.multi_apply(fx, h)
                }
            }
            Some("mp-profile") => {
                if let Some(i) = host_slot {
                    ctx.profile_for(m.user[i], false, &mut ctx.opts.borrow_mut())
                }
            }
            Some(p) => ctx.dialog_pick.set(Some(p)),
            None => {}
        }
        let keys = !taken.keys
            && !ctx.opts_took.get()
            && leaving.is_none()
            && (!ctx.chat.borrow().visible() || ms.typing());
        let i = In {
            mouse: win.get_mouse_pos(),
            buttons: win.mouse_buttons(),
            wheel: if taken.wheel { 0.0 } else { win.wheel() },
            edits: if keys && ms.typing() {
                win.edits()
            } else {
                &[]
            },
            escape: keys && win.is_key_pressed(Key::Escape),
            enter: keys && (win.is_key_pressed(Key::Enter) || win.is_key_pressed(Key::NumpadEnter)),
            taken: taken.mouse || ctx.mod_select.borrow().active(),
            leaving: leaving.is_some(),
        };
        let (sounds, mut act) = ms.update(now, &i, (w, hh), &m, me());
        // the keys (`keyboardHandler_OnKeyPressed`): a mania map's scroll speed with Ctrl, F5 picks the map (host) or imports (no map)
        if keys && !ms.typing() {
            let ctrl = win.is_key_down(Key::ControlLeft) || win.is_key_down(Key::ControlRight);
            let mania = ctx.multi_map.borrow().clone().filter(|p| {
                ctx.sets
                    .borrow()
                    .iter()
                    .flatten()
                    .any(|d| &d.path == p && d.app_mode == 3)
            });
            if let Some(p) = mania.filter(|_| ctrl) {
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
                    let speed = (map_mania_speed(ctx, &ctx.sets.borrow(), &p) + d).clamp(1, 40);
                    ctx.opts
                        .borrow_mut()
                        .cfg
                        .set("ManiaSpeed", speed.to_string());
                    if ctx.opts.borrow().cfg.bool("UsePerBeatmapManiaSpeed", false) {
                        if let Some(d) = ctx
                            .sets
                            .borrow_mut()
                            .iter_mut()
                            .flatten()
                            .find(|d| d.path == p)
                        {
                            d.mania_speed = speed as u8
                        }
                    }
                    let msg = ctx
                        .opts
                        .borrow()
                        .l("ConfigMania_OsuManiaSpeedSet")
                        .replace("{0}", &mania_speed_text(ctx, speed));
                    ctx.notice.borrow_mut().show(&msg, 1750.0, now, h);
                }
            }
            if win.is_key_pressed(Key::F5) {
                if is_host {
                    act = Act::ChangeBeatmap
                } else if m
                    .slot_of(me())
                    .is_some_and(|k| m.status[k] == osm_render::multi::slot::NO_MAP)
                {
                    run_import(win, ctx, sfx)
                }
            }
        }
        play(&sounds);
        if let Some(t) = ms.tooltip(&m, me(), &|id| ctx.multi_user(id)) {
            ctx.tip
                .borrow_mut()
                .set(Some(&t), ctx.t0.elapsed().as_secs_f64() * 1000.0)
        }
        let fx = {
            let mut s = ctx.multi.borrow_mut();
            match act {
                Act::None => vec![],
                Act::Leave => {
                    let mut fx = vec![];
                    s.leave_game(true, &mut fx);
                    fx
                }
                Act::EscapeOnce => {
                    if std::mem::replace(&mut confirm_exit, true) {
                        let mut fx = vec![];
                        s.leave_game(true, &mut fx);
                        fx
                    } else {
                        vec![osm_render::multi::Effect::Massive(
                            Text::Key("MatchSetup_HitEscapeToLeave"),
                            1500.0,
                        )]
                    }
                }
                Act::Ready => {
                    let mode = ctx
                        .sets
                        .borrow()
                        .iter()
                        .flatten()
                        .find(|d| d.md5 == m.beatmap_md5)
                        .map_or(0, |d| d.mode);
                    s.ready_click(me(), mode == 1 || mode == 3)
                }
                Act::Slot(k) => {
                    let (fx, host_action) = s.slot_click(k, me());
                    if let Some(k) = host_action {
                        use osm_render::dialog::*;
                        host_slot = Some(k);
                        let name = ctx
                            .multi_user(m.user[k])
                            .map_or_else(String::new, |u| u.name);
                        let o = ctx.opts.borrow();
                        ctx.dialogs.borrow_mut().show(
                            Dialog::new(o.l("MatchSetup_UserActionsHeader").replace("{0}", &name))
                                .opt(
                                    o.l("MatchSetup_TransferHostPrivileges"),
                                    YELLOW_GREEN,
                                    Some("mp-host"),
                                )
                                .opt(o.l("MatchSetup_Kick"), RED, Some("mp-kick"))
                                .opt(
                                    o.l("MatchSetup_UserOptions"),
                                    [58, 110, 165],
                                    Some("mp-profile"),
                                )
                                .opt(o.l("General_Cancel"), GRAY, None),
                        );
                    } else if fx.is_empty()
                        && m.status[k] & osm_render::multi::slot::HAS_PLAYER != 0
                    {
                        // anyone else's click on a player (the host's on their own): the profile
                        drop(s);
                        ctx.profile_for(m.user[k], false, &mut ctx.opts.borrow_mut());
                        s = ctx.multi.borrow_mut();
                    }
                    fx
                }
                Act::Lock(k) => s.lock_slot(k),
                Act::Team => s.change_team(),
                Act::Name(n) => s.set_name(&n),
                Act::TeamType(t) => s.set_team_type(t),
                Act::Scoring(v) => s.set_scoring(v),
                Act::FreeMods(on) => s.set_free_mods(on, me()),
                Act::ChangeMods => match s.cant_change_mods(me()) {
                    Some(fx) => fx,
                    None => {
                        // (1, | 2 for the host, | 8 with free mods)
                        let kind = 1
                            | if s.is_host { 2 } else { 0 }
                            | if m.special & osm_render::multi::FREE_MOD != 0 {
                                8
                            } else {
                                0
                            };
                        let mut mm = ctx.mods.get();
                        mods_before = Some(mm);
                        ctx.mod_select.borrow_mut().show_limited(
                            ctx.t0.elapsed().as_secs_f64() * 1000.0,
                            &mut mm,
                            win.mouse_buttons(),
                            ctx.opts.borrow().l("ModSelection_Title"),
                            m.mode as i32,
                            kind,
                        );
                        ctx.mods.set(mm);
                        vec![]
                    }
                },
                Act::ChangeBeatmap => {
                    leaving = Some(MultiGoto::Setup);
                    s.change_beatmap(true, None, 0)
                }
                // (stable's osu!direct pickup by the match's beatmap id; the finished download is imported and the panel follows)
                // an older version of it here: its .osu is replaced by the server's (once per screen, as stable's panel stops taking clicks)
                Act::Download => {
                    let old = ctx
                        .sets
                        .borrow()
                        .iter()
                        .flatten()
                        .find(|d| m.beatmap_id > 0 && d.ids[0] == m.beatmap_id)
                        .map(|d| d.path.clone());
                    match old {
                        Some(path) => {
                            if !std::mem::replace(&mut updating, true) {
                                if let Some(dir) = path.parent() {
                                    ctx.watch_mute
                                        .borrow_mut()
                                        .push((dir.to_path_buf(), f64::INFINITY))
                                }
                                let url = format!(
                                    "{}/web/maps/{}",
                                    osm_render::bancho::web("osu"),
                                    osm_render::leaderboard::url_encode(
                                        &path.file_name().map_or(String::new(), |f| f
                                            .to_string_lossy()
                                            .into_owned())
                                    )
                                );
                                let tx = up_tx.clone();
                                std::thread::spawn(move || {
                                    let tmp = super::select_screen::update_tmp(&path);
                                    let ok = http_get(&url)
                                        .is_some_and(|b| std::fs::write(&tmp, b).is_ok());
                                    if !ok {
                                        let _ = std::fs::remove_file(&tmp);
                                    }
                                    let _ = tx.send((path, ok));
                                });
                                let t = ctx.opts.borrow().l("MatchSetup_DownloadingUpdate");
                                ctx.notes.borrow_mut().show(
                                    &t,
                                    osm_render::dialog::YELLOW_GREEN,
                                    2000.0,
                                    None,
                                    ctx.t0.elapsed().as_secs_f64() * 1000.0,
                                    h,
                                );
                            }
                        }
                        None => {
                            if m.beatmap_id > 0 {
                                ctx.pickup_beatmap(
                                    m.beatmap_id,
                                    ctx.t0.elapsed().as_secs_f64() * 1000.0,
                                    h,
                                )
                            }
                        }
                    }
                    vec![]
                }
                // (stable's `pause`: the message says what the click is about to do)
                Act::User => {
                    drop(s);
                    ctx.user_panel(false);
                    s = ctx.multi.borrow_mut();
                    vec![]
                }
                Act::TagColour(c) => {
                    s.tag_colour = c;
                    vec![]
                }
                Act::Pause => {
                    music_paused = !music_paused;
                    if let Some(e) = engine.as_ref() {
                        e.pause(music_paused)
                    }
                    let t = if music_paused {
                        ctx.opts.borrow().l("MatchSetup_Pause")
                    } else {
                        "Unpause".into()
                    };
                    vec![osm_render::multi::Effect::Massive(Text::Lit(t), 1000.0)]
                }
                Act::ChangePassword => {
                    ms.change_password(now, m.password.as_deref().unwrap_or(""));
                    vec![]
                }
                // (stable compares with the password less its `//private`, and sets the new one without it)
                Act::NewPassword(pw) => {
                    if pw != m.password.as_deref().unwrap_or("").replace("//private", "") {
                        s.set_password(&pw)
                    } else {
                        vec![]
                    }
                }
            }
        };
        ctx.multi_apply(fx, h);
        // the host picks a map in song select (stable's `SelectMulti`); what was selected there becomes the match's
        if leaving == Some(MultiGoto::Setup) {
            leaving = None;
            let mut paused = false;
            let before = ctx.multi_map.borrow().clone();
            let picked = run_select(
                win,
                ctx,
                &mut ctx.sets.borrow_mut(),
                play,
                sfx,
                bank,
                ctx.t0,
                track,
                engine,
                &mut paused,
                &mut loader,
                false,
                &mut |_, _, _, _| None,
            );
            if !win.is_open() {
                break;
            }
            // (backing out keeps the map the match had: stable's `initialBeatmap`)
            *ctx.multi_map.borrow_mut() = picked
                .or(before)
                .or_else(|| track.as_ref().map(|t| t.path.clone()));
            let cur = ctx.multi_current_map();
            let fx = ctx.multi.borrow_mut().change_beatmap(
                false,
                cur.as_ref().map(|(t, md5, id, _)| {
                    (t.as_str(), md5.as_str(), *id, multi_map_mode(ctx, md5))
                }),
                ctx.t0.elapsed().as_millis() as i32,
            );
            ctx.multi_apply(fx, h);
            ctx.multi.borrow_mut().setup_dirty = true;
            win.set_title("osu!");
            ctx.fade_in(win);
            continue;
        }
        if leaving.is_some() && (ctx.faded() || leaving == Some(MultiGoto::Play)) {
            break;
        }
        dark += (0.4 - dark) * 0.04;
        let mut cv = osm_render::draw::Canvas::new(w, hh, 0);
        draw_menu_bg(&mut cv, &bg.0, dark, parallax.then(|| win.get_mouse_pos()));
        ms.thumbs = ctx.opts.borrow().cfg.bool("SongSelectThumbnails", true);
        ms.draw(&mut cv, now, &m, me(), &|id| ctx.multi_user(id));
        let (mx, my) = win.get_mouse_pos();
        track_cursor(
            &mut hist,
            Input {
                t: now as i32,
                x: mx,
                y: my,
                keys: if taken.mouse { 0 } else { win.mouse_buttons() },
            },
        );
        osm_render::skinned::draw_cursor_inputs(
            &mut cv,
            &ctx.sprites(),
            &hist,
            now as i32,
            hh as f32 / 480.0,
            |x, y| (x, y),
        );
        // a missing panel thumbnail (stable's web sprite: b.ppy.sh/thumb/<set>l.jpg into Data/bt), renamed into place once whole
        if let Some((set, path)) = ms.thumb_request.take() {
            std::thread::spawn(move || {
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
        ctx.present(win, cv);
        ctx.limit(win);
    }
    let goto = leaving.unwrap_or(MultiGoto::Menu);
    // stable's `Dispose`: the chat hides unless it was open at the start, while in a match
    if goto == MultiGoto::Menu && !ctx.multi_chat_open.get() {
        ctx.chat.borrow_mut().want(osm_render::chat::Want::Hide)
    }
    goto
}

/// The match's play mode for a map: its own (converts play in osu!'s).
fn multi_map_mode(ctx: &Ctx, md5: &str) -> u8 {
    ctx.sets
        .borrow()
        .iter()
        .flatten()
        .find(|d| d.md5 == md5)
        .map_or(0, |d| d.mode.clamp(0, 3) as u8)
}

/// A match play (stable's versus Player): the match's map with its mods, then its results; back to match setup.
pub(crate) fn run_match_play(
    win: &mut Window,
    ctx: &Ctx,
    engine: &mut Option<osm_audio::Engine>,
) -> MultiGoto {
    let Some(m) = ctx.multi.borrow().current.clone() else {
        return MultiGoto::Lobby;
    };
    let path = ctx
        .sets
        .borrow()
        .iter()
        .flatten()
        .find(|d| d.md5 == m.beatmap_md5)
        .map(|d| d.path.clone());
    let Some(path) = path else {
        let mut fx = vec![];
        ctx.multi.borrow_mut().leave_game(true, &mut fx);
        ctx.multi_apply(fx, win.get_size().1 as f32);
        return MultiGoto::Lobby;
    };
    ctx.opts.borrow_mut().cfg.set(
        "LastPlayMode",
        osm_render::select::MODE_CFG[m.mode as usize & 3].into(),
    );
    ctx.multi_sync_mods();
    *ctx.preview.borrow_mut() = engine.take();
    ctx.multi_goto.set(None);
    // (no retries in a match: the results' Retry goes back to match setup too)
    game(win, ctx, &path, None);
    let mut s = ctx.multi.borrow_mut();
    if s.status == Status::Playing {
        s.status = Status::Setup
    }
    drop(s);
    ctx.multi_goto.take().unwrap_or(MultiGoto::Setup)
}
