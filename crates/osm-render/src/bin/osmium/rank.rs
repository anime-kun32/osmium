use super::*;

#[path = "extras/rank.rs"]
mod extras;

/// The ranking screen after a completed play (`replaying`: of a watched replay; `auto`: an Auto play). Returns how it was left.
/// `rec`: the play's recorder, `skip_boundary` its skip point (the saved replay).
#[allow(clippy::too_many_arguments)]
/// `player`: who played a watched replay (Auto: "osu!"). `auto_osr`: the watched replay's .osr (Auto's when rendered), for F2 / F3. `watched`: the watched score as saved, which stable's ranking shows (with the
/// playback's own result only for what the score doesn't keep).
pub(crate) fn run_ranking(
    win: &mut Window,
    ctx: &Ctx,
    bm: &osm_beatmap::Beatmap,
    map_path: &Path,
    j: &osm_beatmap::judge::Judged,
    replaying: bool,
    player: Option<&str>,
    watched: Option<&osm_db::Score>,
    auto_osr: Option<&[u8]>,
    music: &osm_audio::Engine,
    rec: &scores::Recorder,
    skip_boundary: i32,
    vs: Option<osm_render::ranking::VsResults>,
) -> osm_render::ranking::Action {
    // a match's results (stable's `RankingVs`): built as a watched score's (no Retry, Replay or ranking dialog), then turned into them
    let vs_on = vs.is_some();
    // (stable's mode change resets the window title)
    win.set_title("osu!");
    close_options(ctx);
    use osm_render::ranking::{self, Ranking, Score};
    // `/np` on the ranking screen: listening to the played map
    ctx.np_listening(map_path, || ctx.np_of(map_path, bm));
    let mods = ctx.mods.get();
    let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.as_str()).to_string();
    let (artist, title, version) = (m("Artist"), m("Title"), m("Version"));
    let (mania, catch, taiko) = (j.mania.is_some(), j.catch.is_some(), j.taiko.is_some());
    let mut s = match watched {
        Some(w) => Score::from_saved(w),
        None => Score::from_judged(j, if mania { 0 } else { ranking::max_combo(bm, j) }, mods),
    };
    // a mania score records the key mod of the key count played (none when it is the map's own)
    if mania && watched.is_none() {
        s.mods = osm_beatmap::mania::canonical_key_mods(bm, mods)
    }
    // (osmium's add-on mods the play ran with)
    if watched.is_none() {
        s.addon_mods = osm_render::extras::addons::played_mods()
            .iter()
            .map(|m| m.key())
            .collect()
    }
    // "Artist - Title [Version]"
    s.title = format!(
        "{}{}",
        if artist.is_empty() {
            title
        } else {
            format!("{artist} - {title}")
        },
        if version.is_empty() {
            String::new()
        } else {
            format!(" [{version}]")
        }
    );
    s.creator = m("Creator");
    s.pp = std::fs::read(map_path).ok().and_then(|b| s.performance(&b));
    let o = ctx.opts.borrow();
    // the cfg Username (the signed-in user's), else "Guest"; a watched replay's own player
    s.player = player
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            o.cfg
                .str("Username")
                .filter(|u| !u.trim().is_empty())
                .unwrap_or("Guest")
                .to_string()
        });
    if watched.is_none() {
        s.date = ranking::date_string(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64),
        )
    }
    // the background manager's darkness as the play left it
    let dark = osm_render::bg_darkness();
    drop(o);
    let bg = bm
        .background
        .as_ref()
        .and_then(|f| std::fs::read(osm_render::storyboard::find_ci(map_path.parent()?, f)?).ok())
        .and_then(|b| osm_assets::decode_png(&b).or_else(|| osm_assets::decode_jpeg(&b)))
        .map(Arc::new);
    // (taiko: no break results, and its pass result is the accuracy over 80 %)
    let applause = if taiko {
        s.accuracy() > 0.8
    } else {
        applause(
            bm,
            j.events.last().map_or(0, |e| e.t),
            |t| j.hp_at(t),
            mania,
        )
    };
    let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    let md5 = std::fs::read(map_path)
        .map(|b| osm_render::bancho::md5_hex(&b))
        .unwrap_or_default();
    // the play as a local score: a passed play that is not watched, not Relax / Autopilot (stable's `loadLocalUserScore`)
    // (a custom speed isn't kept: scores.db has no place for the rate, the score would read as stable's DT / HT)
    // (F2 still exports a Relax / Autopilot play: stable's ranking F2 takes the play's score whether or not it was kept)
    let play = (!replaying).then(|| local_play(&s, &md5, j, false, rec, skip_boundary));
    // (nor a play an add-on changed)
    // (nor a Lazer mod play: scores.db has no place for its rules, its score would read as stable's)
    let local = play.clone().filter(|_| {
        mods & (osm_render::modselect::RX
            | osm_render::modselect::AP
            | osm_render::modselect::LAZER)
            == 0
            && !osm_beatmap::score::custom_rate(mods)
            && !osm_render::extras::addons::altered()
    });
    // the map's local scores in this mode, before this play is added
    let mode = if mania {
        3
    } else if catch {
        2
    } else if taiko {
        1
    } else {
        0
    };
    let kept: Vec<osm_db::Score> = std::fs::read(ctx.inst.join("scores.db"))
        .ok()
        .and_then(|b| osm_db::parse_scores(&b).ok())
        .and_then(|(_, maps)| maps.into_iter().find(|m| m.0 == md5))
        .map(|(_, v)| v.into_iter().filter(|x| x.mode == mode).collect())
        .unwrap_or_default();
    // local rank (dry run): 1 + local scores scoring at least as much; −1 from 250 on
    let local_rank = {
        let better = kept.iter().filter(|x| x.score >= s.score).count();
        if better >= 250 {
            -1
        } else {
            better as i32 + 1
        }
    };
    // the map's grade in this mode (osu!.db, the song select panels): a first grade, a better one when no local scores are kept,
    // else this play's when no kept score is as good (stable's `loadLocalUserScore`)
    if let Some(p) = &local {
        let new = ["XH", "SH", "X", "S", "A", "B", "C", "D"]
            .iter()
            .position(|g| *g == p.grade)
            .unwrap_or(7) as u8;
        // (an online personal best decides first: a better score takes its grade)
        let pb = ctx
            .leaderboards
            .borrow()
            .boards
            .get(&(md5.clone(), mode))
            .and_then(|b| b.personal.as_ref().map(|e| e.score.score));
        if let Some(d) = ctx
            .sets
            .borrow_mut()
            .iter_mut()
            .flatten()
            .find(|d| d.path == map_path)
        {
            let slot = &mut d.grades[osm_render::select::db_grade_slot(mode as i32)];
            let take = match pb {
                Some(pb) => p.score > pb,
                None => {
                    *slot == 9
                        || (kept.is_empty() && new < *slot)
                        || (!kept.is_empty() && !kept.iter().any(|x| x.score >= p.score))
                }
            };
            if take {
                *slot = new;
                d.grade = new
            }
        }
    }
    let (name, loc) = {
        let o = ctx.opts.borrow();
        (
            o.cfg.str("Username").unwrap_or("").to_string(),
            o.strings().clone(),
        )
    };
    // the map's local + online offsets, for the back chevron's beat on stable's audio clock
    let local_online = ctx
        .sets
        .borrow()
        .iter()
        .flatten()
        .find(|d| d.path == map_path)
        .map_or(0, |d| d.offsets.0 + d.offsets.1);
    let s_title = s.title.clone();
    // signed in or submitted: the dialog's online part (rating, the submission's results)
    let logged_in = ctx.opts.borrow().has_login();
    let retrieval = !replaying && ctx.submitting.get();
    let diff = ctx
        .sets
        .borrow()
        .iter()
        .flatten()
        .find(|d| d.path == map_path)
        .cloned();
    let setup = (!replaying
        && mods & (osm_render::modselect::RX | osm_render::modselect::AP) == 0
        && (logged_in || retrieval))
        .then(|| ranking::OnlineSetup {
            logged_in,
            retrieval,
            done: retrieval
                .then(|| {
                    ctx.submission
                        .borrow_mut()
                        .take_if(|s| s.0 == (md5.clone(), mode))
                        .map(|s| s.1.unwrap_or_default())
                })
                .flatten(),
            favourite: (diff.as_ref().is_some_and(|d| d.ids[1] > 0) && !name.is_empty()).then(
                || {
                    diff.as_ref()
                        .is_some_and(|d| ctx.favourite_sets.borrow().contains(&d.ids[1]))
                },
            ),
            title: osm_render::replay_overlay::display_title(
                &artist,
                &m("Title"),
                &version,
                &map_path.file_name().unwrap_or_default().to_string_lossy(),
            ),
            creator: m("Creator"),
            title_full: diff
                .as_ref()
                .map_or_else(|| s_title.clone(), |d| d.display_title_full(false)),
            mode,
            own_mode: if mania {
                osm_beatmap::mania::is_native(bm)
            } else if catch {
                bm.general.get("Mode").is_some_and(|m| m.trim() == "2")
            } else if taiko {
                bm.general.get("Mode").is_some_and(|m| m.trim() == "1")
            } else {
                true
            },
            ranked: diff.as_ref().is_some_and(|d| d.status == 4),
        });
    let net = setup.as_ref().map(|st| RankNet {
        rate: st.logged_in.then(|| {
            let o = ctx.opts.borrow();
            format!(
                "{}/web/osu-rate.php?u={}&p={}&c={md5}",
                osm_render::bancho::web("osu"),
                o.cfg.str("Username").unwrap_or(""),
                o.password.clone().unwrap_or_default()
            )
        }),
        map: (md5.clone(), mode),
    });
    // (the match's own score: passed unless the bar ever emptied)
    let vs_pass = vs
        .as_ref()
        .and_then(|v| {
            v.board
                .vs_own()
                .and_then(|(slot, _)| v.scores.get(&slot))
                .map(|x| x.1)
        })
        .unwrap_or(true);
    // (the tag results neither log the place nor keep the score: stable's tag play isn't submitted)
    let vs_tag = vs.as_ref().is_some_and(|v| v.tag);
    let vs_log = vs
        .as_ref()
        .filter(|v| !v.tag)
        .map(|v| (v.board.vs_place(), v.board.vs_order().len()));
    let mut rk = Ranking::new(
        s,
        &ctx.skin(),
        ctx.builtin,
        now,
        replaying || vs_on,
        !j.inputs.is_empty() && !vs_on,
        bg,
        dark,
        ranking::DialogText {
            local_rank,
            name: &name,
            loc: &loc,
            online: setup.filter(|_| !vs_on),
        },
    );
    if let Some(v) = vs {
        rk = rk.into_versus(v, &ctx.skin(), ctx.builtin, now, {
            let (w, h) = win.get_size();
            (w, h)
        })
    }
    rk.shared_dark = true;
    // #userlog: "You placed #{0} of {1} players in multiplayer on {2} <{3}>."
    if let Some((place, n)) = vs_log {
        let full = diff
            .as_ref()
            .map_or_else(|| s_title.clone(), |d| d.display_title_full(false));
        let t = ctx
            .opts
            .borrow()
            .l("Userlog_Multiplayer")
            .replace("{0}", &place.to_string())
            .replace("{1}", &n.to_string())
            .replace("{2}", &full)
            .replace(
                "{3}",
                ["osu!", "osu!taiko", "osu!catch", "osu!mania"][mode as usize & 3],
            );
        let mut o = ctx.opts.borrow_mut();
        ctx.chat.borrow_mut().user_log(&t, &mut o.cfg, now);
    }
    // (a watched replay's or Auto's F2: its .osr, as stable's ranking exports the shown score's replay)
    let export = |h: f32| match (&play, auto_osr) {
        (Some(p), _) => ctx.export_replay(p, &s_title, h),
        (None, Some(b)) => ctx.export_osr(Ok(b.to_vec()), &s_title, h),
        _ => ctx.not_implemented(h),
    };
    // (osmium's F3: the play rendered to a video, a watched replay's and Auto's too)
    let render = |h: f32| {
        if let Some(p) = &play {
            ctx.start_render(&p.osr(), &s_title, &p.player, false, h)
        } else if let Some(b) = auto_osr {
            ctx.start_render(b, &s_title, "osu!", false, h)
        }
    };
    let (act, rk, _) = ranking_screen(
        win,
        ctx,
        bm,
        rk,
        replaying,
        applause,
        local_online,
        Some(music),
        &export,
        &render,
        false,
        None,
        net.filter(|_| !vs_on),
    );
    // a match's own score is kept at once (`loadLocalUserScore` without the dialog), unless the bar ever emptied
    if vs_on && vs_pass && !vs_tag && local_rank > -1 {
        if let Some(p) = &local {
            if let Err(e) = scores::save_local(ctx.inst, p) {
                eprintln!("osmium: couldn't save the score: {e}")
            }
        }
    }
    // leaving closes the ranking dialog (stable's `RankingDialog.Close`, which does nothing while a medal is still to be shown): the
    // online favourite is added when ticked, and the score kept under the name in its box, exported too when "Save replay" is ticked
    if rk.medals_seen() {
        if let (true, Some(true), Some(d)) = (
            retrieval,
            rk.favourite_choice(),
            diff.as_ref()
                .filter(|d| !ctx.favourite_sets.borrow().contains(&d.ids[1])),
        ) {
            ctx.favourite_sets.borrow_mut().insert(d.ids[1]);
            let (user, pw) = {
                let o = ctx.opts.borrow();
                (
                    o.cfg.str("Username").unwrap_or("").to_string(),
                    o.password.clone().unwrap_or_default(),
                )
            };
            let url = format!(
                "{}/web/osu-addfavourite.php?u={user}&h={pw}&a={}",
                osm_render::bancho::web("osu"),
                d.ids[1]
            );
            let added = ctx.opts.borrow().l("RankingDialog_OnlineFavouriteAdded");
            let reply = osu_get(&url)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            let (now, h) = (
                ctx.t0.elapsed().as_secs_f64() * 1000.0,
                win.get_size().1 as f32,
            );
            if reply.is_empty() {
                ctx.notice.borrow_mut().show(&added, 1000.0, now, h)
            } else {
                ctx.notice.borrow_mut().show(&reply, 2000.0, now, h)
            }
        }
        // (osmium's own: a play with add-on mods isn't kept as a local score, but its replay can be saved, the mods in it)
        let addon_play = osm_render::extras::enabled()
            && (osm_render::extras::addons::altered() || mods & osm_render::modselect::LAZER != 0);
        if let (Some(mut p), Some((name, save))) = (
            if addon_play {
                play.clone()
            } else {
                local.clone()
            },
            rk.dialog_choice(),
        ) {
            if !name.is_empty() && !logged_in {
                p.player = name
            }
            p.online_id = rk.online_score_id().unwrap_or(0);
            let h = win.get_size().1 as f32;
            if save {
                ctx.export_replay(&p, &s_title, h)
            }
            if local_rank > -1 && local.is_some() {
                if let Err(e) = scores::save_local(ctx.inst, &p) {
                    eprintln!("osmium: couldn't save the score: {e}")
                }
            }
        }
    }
    ctx.forget_boards(&md5);
    act
}

/// The online side of a play's ranking screen: the rating URL (signed in) and the play's map (MD5, mode) for its submission results.
pub(crate) struct RankNet {
    rate: Option<String>,
    map: (String, u8),
}

impl Ctx<'_> {
    /// Leaving a ranking screen empties the map's online leaderboards (stable's `Beatmap.Scores.Clear()`): asked for again when shown.
    pub(crate) fn forget_boards(&self, md5: &str) {
        self.leaderboards
            .borrow_mut()
            .boards
            .retain(|k, _| k.0 != md5);
        self.submitted
            .borrow_mut()
            .extend((0..4).map(|m| (md5.to_string(), m)));
    }
}

/// A leaderboard score's ranking (stable: the score as the replay to show, then Rank): its result, Replay when its replay file is
/// there (then the replay's frames, mods and seed to watch are returned), F2 exports that file.
/// `online`: an online leaderboard score's (online id, the server has its replay): its replay is downloaded when asked for.
#[allow(clippy::too_many_arguments)]
pub(crate) fn saved_ranking(
    win: &mut Window,
    ctx: &Ctx,
    sc: &osm_db::Score,
    online: Option<(i64, bool)>,
    map_path: &Path,
    music: Option<&osm_audio::Engine>,
    local_online: i32,
) -> Option<(Vec<Input>, i32, i32, String, i32, (i64, bool))> {
    use osm_render::ranking::{self, Action, Ranking, Score};
    close_options(ctx);
    let bytes = std::fs::read(map_path).ok()?;
    let bm = osm_beatmap::parse(&osm_beatmap::decode(&bytes));
    let rp = scores::replay_path(ctx.inst, &sc.beatmap_md5, sc.timestamp_ticks);
    let osr = std::fs::read(&rp)
        .ok()
        .filter(|_| online.is_none())
        .and_then(|b| osm_db::parse_osr(&b).ok());
    let mut s = Score::from_saved(osr.as_ref().map_or(sc, |r| &r.score));
    // (osmium's add-on mods the replay recorded)
    s.addon_mods = osm_render::extras::addons::RecordedMod::from_lazer_info(
        osr.as_ref().and_then(|r| r.score.lazer_info.as_deref()),
    )
    .iter()
    .map(|m| m.key())
    .collect();
    let m = |k: &str| bm.metadata.get(k).map_or("", |s| s.as_str()).to_string();
    s.title = osm_render::replay_overlay::display_title(
        &m("Artist"),
        &m("Title"),
        &m("Version"),
        &map_path.file_name().unwrap_or_default().to_string_lossy(),
    );
    s.creator = m("Creator");
    s.pp = s.performance(&bytes);
    let title = s.title.clone();
    // the background manager's darkness as the screen before left it
    let dark = osm_render::bg_darkness();
    let bg = bm
        .background
        .as_ref()
        .and_then(|f| std::fs::read(osm_render::storyboard::find_ci(map_path.parent()?, f)?).ok())
        .and_then(|b| osm_assets::decode_png(&b).or_else(|| osm_assets::decode_jpeg(&b)))
        .map(Arc::new);
    let loc = ctx.opts.borrow().strings().clone();
    let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    let has_replay = online.map_or(osr.as_ref().is_some_and(|r| !r.frames.is_empty()), |o| o.1);
    let mut rk = Ranking::new(
        s,
        &ctx.skin(),
        ctx.builtin,
        now,
        true,
        has_replay,
        bg,
        dark,
        ranking::DialogText {
            local_rank: -1,
            name: "",
            loc: &loc,
            online: None,
        },
    );
    rk.shared_dark = true;
    rk.online_replay = online.is_some();
    let export = |h: f32| ctx.export_osr(std::fs::read(&rp), &title, h);
    // (an online score's replay isn't kept locally; a saved one's player is looked up on osu.ppy.sh first)
    let render = |h: f32| {
        if let (None, Ok(b)) = (online, std::fs::read(&rp)) {
            ctx.start_render(&b, &title, &sc.player, true, h)
        }
    };
    let (act, _, fetched) = ranking_screen(
        win,
        ctx,
        &bm,
        rk,
        true,
        false,
        local_online,
        music,
        &export,
        &render,
        true,
        online.map(|o| (o.0, sc.mode)),
        None,
    );
    ctx.forget_boards(&sc.beatmap_md5);
    // an online score's replay: the downloaded frames with the score (stable's online scores carry the game's version)
    let r = match fetched {
        Some((frames, seed)) => osm_db::Replay {
            score: osm_db::Score {
                version: osm_assets::game_build(),
                ..sc.clone()
            },
            frames,
            seed,
        },
        None => osr?,
    };
    if act != Action::Replay {
        return None;
    }
    // (osmium's own: the port lacks them, so it says so before the replay goes wrong)
    let missing = osm_render::modselect::unsupported_mods(r.score.lazer_info.as_deref());
    if !missing.is_empty() {
        let (now, h) = (
            ctx.t0.elapsed().as_secs_f64() * 1000.0,
            win.get_size().1 as f32,
        );
        ctx.notes.borrow_mut().show(
            &unsupported_text(&missing),
            [255, 140, 0],
            8000.0,
            None,
            now,
            h,
        );
    }
    // osmium's own: a replay made at a custom speed (its .osr says so) plays at it
    if let Some(x) = r.score.speed.filter(|_| osm_render::extras::enabled()) {
        let (dt, ht) = osm_beatmap::score::rates_with(r.score.mods, x);
        osm_beatmap::score::set_rates(dt, ht);
        ctx.keep_rates.set(true)
    }
    // (osmium's add-on mods stay in it: the replay runs them)
    let extra_mods =
        osm_render::extras::addons::RecordedMod::from_lazer_info(r.score.lazer_info.as_deref())
            .iter()
            .map(|m| m.json())
            .collect();
    *ctx.watch_osr.borrow_mut() = Some(osm_db::write_score(&osm_db::Score {
        replay_data: osm_db::compress_replay(&r.frames, r.seed),
        extra_mods,
        ..r.score.clone()
    }));
    // a mania frame's x is the key value: back to held columns (the skin's special column on the right shifts them)
    let stage = (r.score.mode == 3).then(|| {
        let keys = osm_beatmap::mania::keys(&bm, r.score.mods);
        let c = osm_render::mania::StageConfig::new(&ctx.sprites().ini, keys);
        osm_beatmap::mania::Stage::new(keys, c.split(r.score.mods), c.special)
    });
    let inputs = r
        .frames
        .iter()
        .map(|f| match &stage {
            // y: the frame's scroll speed
            Some(st) => Input {
                t: f.time,
                x: 0.0,
                y: f.y,
                keys: scores::mania_keys(f.x as i32, st.columns, st.special_right())
                    & ((1 << st.columns) - 1),
            },
            None => Input {
                t: f.time,
                x: f.x,
                y: f.y,
                keys: f.buttons,
            },
        })
        .collect();
    // its date: the in-game leaderboard leaves the watched score's own row out
    ctx.watch_date.set(Some(sc.timestamp_ticks));
    Some((
        inputs,
        r.score.mods,
        r.seed,
        r.score.player.clone(),
        r.score.version,
        online.map_or((sc.online_id, false), |o| (o.0, true)),
    ))
}

/// The notice for a replay with mods osmium doesn't have (`modselect::unsupported_mods`).
pub(crate) fn unsupported_text(missing: &[String]) -> String {
    format!(
        "This replay uses {} osmium! doesn't have: {}. It may not play back as it was recorded.",
        if missing.len() == 1 { "a mod" } else { "mods" },
        missing.join(", ")
    )
}

/// The ranking screen's loop for `rk` until it is left: the applause (or the animations skipped for a watched replay), the music's
/// beat for the back button (`music`: the track playing on, if any), F2 = `export`, F3 = `render` (osmium's video export). Returns how it was left, and the screen.
#[allow(clippy::too_many_arguments)]
/// `from_select`: opened over song select (which holds the library), so imports and dropped files wait until it is back. `online`: an
/// online score's (online id, mode): its Replay downloads the replay (`osu-getreplay.php`), returned with the seed when it has frames.
pub(crate) fn ranking_screen(
    win: &mut Window,
    ctx: &Ctx,
    bm: &osm_beatmap::Beatmap,
    mut rk: osm_render::ranking::Ranking,
    replaying: bool,
    applause: bool,
    local_online: i32,
    music: Option<&osm_audio::Engine>,
    export: &dyn Fn(f32),
    render: &dyn Fn(f32),
    from_select: bool,
    online: Option<(i64, u8)>,
    net: Option<RankNet>,
) -> (
    osm_render::ranking::Action,
    osm_render::ranking::Ranking,
    Option<(Vec<osm_db::Frame>, i32)>,
) {
    use osm_render::ranking::Action;
    // a score opened from song select was played at stable's speeds
    if from_select {
        osm_beatmap::score::set_rates(
            osm_beatmap::score::STABLE_RATES.0,
            osm_beatmap::score::STABLE_RATES.1,
        )
    }
    let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    // its sounds stop when the screen goes (applause + every sample)
    let sfx = osm_audio::Engine::start(None, 0.0);
    let play = |n: &str| {
        let (n, pan) = ctx.ui_voice(n);
        if let Some(s) = ctx.bank.named(n) {
            sfx.hits(vec![osm_audio::Hit {
                rate: 1.0,
                t: 0.0,
                s,
                vol: 1.0,
                pan,
            }])
        }
    };
    if replaying {
        rk.skip(now)
    } else if applause {
        play("!applause")
    }
    ctx.fade_in(win);
    ctx.music_cap.set(50.0);
    let (mut hist, mut leaving): (Vec<Input>, Option<Action>) = (vec![], None);
    let mut retry_last = f64::NAN;
    // an online replay: its download (the result comes back on the channel) and the frames once they arrived
    let (dl_tx, dl_rx) = std::sync::mpsc::channel::<Option<Vec<u8>>>();
    let mut fetched: Option<(Vec<osm_db::Frame>, i32)> = None;
    // the dialog's requests: rating check / vote answers (vote?, body), medal images (file, image)
    let (rate_tx, rate_rx) = std::sync::mpsc::channel::<(bool, Option<String>)>();
    let (medal_tx, medal_rx) = std::sync::mpsc::channel::<(String, Option<osm_assets::Image>)>();
    let fetch = |url: String, tx: std::sync::mpsc::Sender<(bool, Option<String>)>, vote: bool| {
        std::thread::spawn(move || {
            let _ = tx.send((
                vote,
                osu_get(&url).map(|b| String::from_utf8_lossy(&b).into_owned()),
            ));
        });
    };
    if let Some(url) = net.as_ref().and_then(|n| n.rate.clone()) {
        fetch(url, rate_tx.clone(), false)
    }
    let act = loop {
        win.update();
        // closing the window leaves to song select (Rank case), whatever the screen was leaving to
        if win.take_close_request() {
            leaving = Some(Action::Back);
            ctx.fade_out(false)
        }
        if !win.is_open() {
            break Action::Back;
        }
        ctx.watch_songs(win, false);
        if !from_select {
            ctx.poll_import(win, None);
        }
        let dropped = if from_select {
            vec![]
        } else {
            win.take_dropped()
        };
        if leaving.is_none() && ctx.preview_play.borrow().is_some() {
            leaving = Some(Action::Back);
            ctx.fade_out(false)
        }
        // the beatmap dialog's "Go to map": on to song select
        if leaving.is_none() && ctx.goto_set.get().is_some() {
            ctx.to_menu.set(false);
            leaving = Some(Action::Back);
            ctx.fade_out(false)
        }
        if leaving.is_none() && ctx.multi_join.get() {
            leaving = Some(Action::Back);
            ctx.fade_out(false)
        }
        match ctx.open_files(win, &dropped, Screen::Rank) {
            Goto::Stay => {}
            g => {
                ctx.to_menu.set(g == Goto::Menu);
                if leaving.is_none() {
                    leaving = Some(Action::Back);
                    ctx.fade_out(false)
                }
            }
        }
        let (w, h) = win.get_size();
        if w == 0 || h == 0 {
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }
        // stable's Rank mode: the wheel only changes the volume with Alt or the overlay shown, so it scrolls
        ctx.screen.set(Screen::Rank);
        let taken = ctx.volume(win, volume::Mode::Select, &sfx, &ctx.bank);
        // the beatmap dialog's preview pauses the music here too (stable: every mode but osu!direct and Play)
        ctx.preview_hold(music);
        let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
        let mut keys = vec![];
        // (the focused guest name box types a space)
        let typing = rk.name_focused();
        for (k, c) in [
            (Key::Enter, '\n'),
            (Key::NumpadEnter, '\n'),
            (Key::Space, '\n'),
            (Key::Escape, '\x1b'),
        ] {
            if win.is_key_pressed(k) && !(typing && k == Key::Space) {
                keys.push(c)
            }
        }
        // F2 exports the replay to Replays/
        // (no key presses reach the screen while it fades out)
        if !taken.keys && leaving.is_none() && win.is_key_pressed(Key::F2) {
            export(h as f32)
        }
        // F3 renders it to a video (osmium's own)
        if osm_render::extras::enabled()
            && !taken.keys
            && leaving.is_none()
            && win.is_key_pressed(Key::F3)
        {
            render(h as f32)
        }
        // holding Quick Retry restarts the map, as in play (osmium's own)
        if osm_render::extras::enabled()
            && leaving.is_none()
            && extras::quick_retry(win, ctx, &rk, !taken.keys && !typing, now, &mut retry_last)
        {
            leaving = Some(Action::Retry)
        }
        if ctx.opts_took.get() {
            keys.clear()
        }
        if !taken.keys && !ctx.opts_took.get() {
            let ts = rk.type_name(win.edits());
            for n in ts {
                play(n)
            }
        }
        // no beats once the track has ended (stable's audio clock stops there)
        rk.beat = music
            .filter(|m| !m.music_ended())
            .and_then(|m| {
                osm_render::menu::audio_clock(
                    bm,
                    clock_offset(bm.format_version, local_online, &ctx.opts.borrow().cfg),
                    m.song_time(),
                )
            })
            .map(|c| (c.sync_beat, c.beat_len));
        // fading out, the screen still updates (hovers, wheel, releases); new presses and keys stop (`Ranking::leaving`)
        rk.leaving = leaving.is_some();
        {
            let (sounds, a) = rk.update(
                now,
                win.get_mouse_pos(),
                win.mouse_buttons(),
                if taken.wheel { 0.0 } else { win.wheel() },
                &keys,
                (w, h),
                taken.mouse,
            );
            // the hover sound goes through stable's 50 ms UI throttle
            // the leaving sound ("menuback"/"menuhit") goes on the engine that outlives screens: `sfx` stops when this screen goes
            for n in sounds {
                if a != Action::None {
                    let (n, pan) = ctx.ui_voice(n);
                    if let Some(s) = ctx.bank.named(n) {
                        ctx.ui_sfx.hits(vec![osm_audio::Hit {
                            rate: 1.0,
                            t: 0.0,
                            s,
                            vol: 1.0,
                            pan,
                        }])
                    }
                } else if n != "click-short" || ctx.ui_sound() {
                    play(n)
                }
            }
            if let Action::ShowPlayer(slot) = a {
                rk.show_player(slot, &ctx.skin(), ctx.builtin, now, h as f32);
            } else if a == Action::FetchReplay {
                // stable's online replay load: "Downloading replay data..." (centre, 10 s), the screen half black until it's back
                if let Some((id, mode)) = online {
                    ctx.notice.borrow_mut().show(
                        "Downloading replay data...",
                        10000.0,
                        now,
                        h as f32,
                    );
                    rk.replay_loading(true);
                    let (user, pw) = {
                        let o = ctx.opts.borrow();
                        (
                            o.cfg.str("Username").unwrap_or("").to_string(),
                            o.password.clone().unwrap_or_default(),
                        )
                    };
                    let url = format!(
                        "{}/web/osu-getreplay.php?c={id}&m={mode}&u={user}&h={pw}",
                        osm_render::bancho::web("osu")
                    );
                    let tx = dl_tx.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(http_get(&url));
                    });
                }
            } else if a != Action::None && leaving.is_none() {
                leaving = Some(a);
                ctx.fade_out(false)
            }
        }
        // the download's result: frames → watched ("menuhit"); none → "Replay data is not available for this play!" (2 s), the button goes
        if let Ok(body) = dl_rx.try_recv() {
            match body
                .and_then(|b| osm_db::parse_replay_data(&b).ok())
                .filter(|f| !f.0.is_empty())
            {
                // (even after Back was pressed: stable's callback changes mode all the same)
                Some(f) => {
                    ctx.notice.borrow_mut().clear(now);
                    let (n, pan) = ctx.ui_voice("menuhit");
                    if let Some(s) = ctx.bank.named(n) {
                        ctx.ui_sfx.hits(vec![osm_audio::Hit {
                            rate: 1.0,
                            t: 0.0,
                            s,
                            vol: 1.0,
                            pan,
                        }])
                    }
                    fetched = Some(f);
                    if leaving.replace(Action::Replay).is_none() {
                        ctx.fade_out(false)
                    }
                }
                None => {
                    ctx.notice.borrow_mut().show(
                        "Replay data is not available for this play!",
                        2000.0,
                        now,
                        h as f32,
                    );
                    rk.replay_unavailable(now)
                }
            }
        }
        // the dialog's online side
        if let Some(n) = &net {
            for (vote, body) in rate_rx.try_iter() {
                if vote {
                    rk.vote_reply(now, body.as_deref())
                } else {
                    rk.rating_reply(now, body.as_deref())
                }
            }
            let done = ctx.submission.borrow_mut().take_if(|s| s.0 == n.map);
            if let Some((_, body)) = done {
                rk.submission_done(now, body.as_deref(), w as f32 / (h as f32 / 480.0))
            }
            for (file, img) in medal_rx.try_iter() {
                rk.medal_image(now, &file, img)
            }
            for out in rk.take_online() {
                use osm_render::ranking::OnlineOut as O;
                match out {
                    O::Vote(v) => {
                        if let Some(url) = &n.rate {
                            fetch(format!("{url}&v={v}"), rate_tx.clone(), true)
                        }
                    }
                    O::OpenUrl(u) => open_url(&u),
                    O::RefreshStats => {
                        osm_render::bancho::update_me(|m| {
                            if let Some(m) = m {
                                m.flash = Some(Instant::now())
                            }
                        });
                        ctx.online.borrow().net.send(online::Cmd::RequestStats)
                    }
                    O::UserLog(t) => {
                        let mut o = ctx.opts.borrow_mut();
                        ctx.chat.borrow_mut().user_log(&t, &mut o.cfg, now)
                    }
                    O::OnlineId(_) => {}
                    O::Notify(t) => {
                        ctx.notes
                            .borrow_mut()
                            .show(&t, [255, 0, 0], 5000.0, None, now, h as f32)
                    }
                    O::Medal(name) => {
                        // `Data/a/dynamic_sprite_<name>[@2x].png`, downloaded from the asset server when missing
                        let file =
                            format!("{name}{}.png", if ctx.skin().hires { "@2x" } else { "" });
                        let path = ctx
                            .inst
                            .join("Data")
                            .join("a")
                            .join(format!("dynamic_sprite_{file}"));
                        let url =
                            format!("{}/medals/client/{file}", osm_render::bancho::web("assets"));
                        let tx = medal_tx.clone();
                        std::thread::spawn(move || {
                            let bytes = std::fs::read(&path).ok().or_else(|| {
                                let b = osu_get(&url)?;
                                let _ = std::fs::create_dir_all(path.parent()?);
                                std::fs::write(&path, &b).ok()?;
                                Some(b)
                            });
                            let _ = tx.send((name, bytes.and_then(|b| osm_assets::decode_any(&b))));
                        });
                    }
                    O::Sound(n) => play(n),
                }
            }
            if let Some(t) = rk.online_tooltip() {
                ctx.tip.borrow_mut().set(Some(&t), now)
            }
        }
        if !from_select && leaving == Some(Action::Back) {
            ctx.preload_select()
        }
        if ctx.faded() {
            break leaving.unwrap_or(Action::Back);
        }
        ctx.music_level(music);
        if ctx.reskin() {
            rk.reskin(&ctx.skin(), ctx.builtin)
        }
        let mut cv = rk.draw(now, (w, h));
        rk.draw_vs_board(&mut cv, &ctx.sprites(), now);
        // a medal dialog (a pDialog): with Shaders, the bloom renderer's extra pass at 0.004 and the backdrop's alpha
        if let Some(a) = rk
            .medal_bloom(now)
            .filter(|_| ctx.opts.borrow().cfg.bool("Shaders", false))
        {
            cv.cmds.push(osm_render::draw::Cmd::Bloom {
                mag: 0.004,
                alpha: a,
                redtint: 0.0,
                additive: false,
            })
        }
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
            h as f32 / 480.0,
            |x, y| (x, y),
        );
        ctx.present(win, cv);
        ctx.limit(win);
    };
    ctx.music_cap.set(100.0);
    (act, rk, fetched)
}
