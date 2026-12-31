use super::*;

/// A message from an import thread: a set done (install, folder, ok), then the batch's
/// imported sets ("Artist - Title") and failure count; an import of skins (`extras::skin_import`): the skins' names and failure count.
pub(crate) enum CopyMsg {
    One(osm_render::direct::Source, String, bool),
    Progress(osm_render::direct::Source, String, f64),
    Batch(Vec<String>, usize),
    Skins(
        osm_render::direct::Source,
        Result<(Vec<String>, usize), String>,
    ),
}

/// osu!direct (stable's OnlineSelection mode) over the menu background; returns when Back / Esc / a window close faded it out.
/// The installs maps can be imported from: the osu!(stable) install (not when it is the data folder itself) and osu!(lazer)'s library
/// (only ever read).
pub(crate) fn import_installs(inst: &Path) -> (Option<PathBuf>, Option<PathBuf>) {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    (
        osm_assets::local::find_install()
            .ok()
            .filter(|p| canon(p) != canon(inst)),
        osm_db::lazer::find_data_dir(),
    )
}

pub(crate) fn run_direct(
    win: &mut Window,
    ctx: &Ctx,
    play: &dyn Fn(&[&str]),
    sfx: &osm_audio::Engine,
    bank: &osm_audio::Bank,
    bg: (Arc<osm_assets::Image>, f32),
    behind: &mut dyn FnMut((usize, usize), (f32, f32)) -> Vec<osm_render::draw::Cmd>,
) {
    // (stable's mode change resets the window title)
    win.set_title("osu!");
    use osm_render::direct::{Action, Direct, Event, In};
    close_options(ctx);
    let t0 = Instant::now();
    let mut d = Direct::new(
        &ctx.skin(),
        ctx.builtin,
        |k| ctx.opts.borrow().l(k),
        Some(bg),
        0.0,
    );
    let library = || {
        ctx.sets
            .borrow()
            .iter()
            .flatten()
            .map(|m| m.ids[1] as u32)
            .filter(|&s| s > 0)
            .collect()
    };
    d.set_library(0.0, library());
    let mut lib_gen = ctx.library_gen.get();
    let (stable, lazer) = import_installs(ctx.inst);
    // osu!(lazer)'s sets' file lists once scanned, by the folder they get
    let mut lazer_files: std::collections::HashMap<String, osm_render::direct::LazerFiles> =
        Default::default();
    // each listed set's "Artist - Title", for the import notification
    let mut import_titles: std::collections::HashMap<(osm_render::direct::Source, String), String> =
        Default::default();
    {
        use osm_render::direct::Source;
        d.set_import_sources(
            [
                (Source::Stable, stable.is_some()),
                (Source::Lazer, lazer.is_some()),
            ]
            .into_iter()
            .filter(|s| s.1 && osm_render::extras::enabled())
            .map(|s| s.0)
            .collect(),
        );
    }
    ctx.import_events.borrow_mut().clear();
    ctx.import_progress.borrow_mut().clear();
    // answers from the request threads: the search body, a row thumbnail, the stable install's sets, a finished stable import
    enum Got {
        Search(Option<String>),
        Thumb(u32, Option<osm_assets::Image>),
        BigThumb(u32, Option<osm_assets::Image>),
        Preview(u32, Option<PathBuf>, i32, bool),
        List(
            osm_render::direct::Source,
            Result<Vec<osm_render::direct::LocalSet>, String>,
            std::collections::HashMap<String, osm_render::direct::LazerFiles>,
        ),
    }
    let (tx, rx) = mpsc::channel::<Got>();
    ctx.fade_in(win);
    ctx.in_direct.set(true);
    let mut leaving = false;
    while win.is_open() {
        win.update();
        let (w, h) = win.get_size();
        if w == 0 || h == 0 {
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }
        let now = t0.elapsed().as_secs_f64() * 1000.0;
        // the library (empty while an import runs, e.g. the start-up one) is what hides maps you have
        ctx.poll_import(win, None);
        if lib_gen != ctx.library_gen.get() {
            lib_gen = ctx.library_gen.get();
            d.set_library(now, library())
        }
        // closing the window goes back to the menu
        if win.take_close_request() && !leaving {
            leaving = true;
            ctx.fade_out(false)
        }
        ctx.screen.set(Screen::Direct);
        let taken = ctx.volume(win, volume::Mode::Select, sfx, bank);
        ctx.alt_enter(win);
        let keys = !taken.keys && !ctx.opts_took.get() && !leaving;
        let i = In {
            mouse: win.get_mouse_pos(),
            buttons: win.mouse_buttons(),
            wheel: if taken.wheel || leaving {
                0.0
            } else {
                win.wheel()
            },
            edits: if keys { win.edits() } else { &[] },
            enter: keys && (win.is_key_pressed(Key::Enter) || win.is_key_pressed(Key::NumpadEnter)),
            escape: keys && win.is_key_pressed(Key::Escape),
            taken: taken.mouse,
            leaving,
            chat: ctx.chat.borrow().visible(),
        };
        d.parallax = ctx.opts.borrow().cfg.bool("MenuParallax", true);
        // NXUI: a panel over the title screen, which runs on behind it
        d.nxui_behind = osm_render::extras::nxui::on().then(|| behind((w, h), win.get_mouse_pos()));
        let (sounds, act) = d.update(now, &i, (w, h));
        play(&sounds);
        let cnow = ctx.t0.elapsed().as_secs_f64() * 1000.0;
        for g in rx.try_iter() {
            match g {
                Got::Search(b) => d.response(now, b.as_deref()),
                Got::Thumb(s, img) => d.thumb(now, s, img),
                Got::BigThumb(s, img) => {
                    let pv = ctx
                        .preview_audio
                        .borrow()
                        .as_ref()
                        .is_some_and(|p| p.0 == s);
                    ctx.dl_panel.borrow_mut().response_thumb(cnow, s, img, pv)
                }
                // the preview plays while its dialog is still up
                // (a stable set's own audio starts at its preview point, none: 40 % in, as song select's preview)
                // (an import's fades in and out like song select's preview; osu!direct's plays as stable's, at once)
                Got::Preview(s, Some(path), at, fade) => {
                    if ctx.dl_panel.borrow().responding() == Some(s) {
                        if let Some(m) = osm_audio::Music::open(&path) {
                            let len = m.len_ms();
                            let start = if at >= 0 { at as f64 } else { len * 0.4 };
                            ctx.start_preview(s, m, start, len, fade);
                            ctx.dl_panel.borrow_mut().preview_started(cnow, s);
                        }
                    }
                }
                Got::Preview(_, None, _, _) => {}
                Got::List(src, sets, files) => {
                    lazer_files.extend(files);
                    for s in sets.iter().flatten() {
                        import_titles.insert(
                            (src, s.folder.clone()),
                            if s.map.artist.is_empty() {
                                s.map.title.clone()
                            } else {
                                format!("{} - {}", s.map.artist, s.map.title)
                            },
                        );
                    }
                    d.import_list(now, src, sets)
                }
            }
        }
        {
            let dl = ctx.downloads.borrow();
            d.set_downloads(now, |set| dl.progress(set));
        }
        for (src, folder, p) in ctx.import_progress.borrow_mut().drain(..) {
            d.import_progress(src, &folder, p)
        }
        for (src, folder, ok) in ctx.import_events.borrow_mut().drain(..) {
            d.imported(now, src, &folder, ok)
        }
        for folder in ctx.import_picks.borrow_mut().drain(..) {
            d.import_pick(now, &folder)
        }
        for id in ctx.import_unpicks.borrow_mut().drain(..) {
            if d.import_unpick(now, id) {
                play(&["check-off"])
            }
        }
        *ctx.import_rows.borrow_mut() = d.import_panel_rows();
        ctx.dl_panel
            .borrow_mut()
            .set_stack(cnow, d.import_panel_stack());
        for (set, ev) in ctx.dl_events.borrow_mut().drain(..) {
            match ev {
                None => d.download_started(now, set),
                Some(ok) => d.download_done(now, set, ok),
            }
        }
        d.set_responding(ctx.dl_panel.borrow().responding());
        // "Go to map": song select with that map
        if (ctx.goto_set.get().is_some() || ctx.multi_join.get()) && !leaving {
            leaving = true;
            ctx.fade_out(false)
        }
        for e in d.take_events() {
            let tx = tx.clone();
            match e {
                Event::Search(query) => {
                    // stable's search: the bancho server's, with the login (empty when signed out)
                    let own = osm_render::bancho::server().map(|_| {
                        let o = ctx.opts.borrow();
                        format!(
                            "{}/web/osu-search.php?u={}&h={}&{query}",
                            osm_render::bancho::web("osu"),
                            osm_render::leaderboard::url_encode(
                                o.cfg.str("Username").unwrap_or("")
                            ),
                            o.password.clone().unwrap_or_default()
                        )
                    });
                    let Some(mirror) = osm_render::direct::mirror() else {
                        std::thread::spawn(move || {
                            let _ = tx.send(Got::Search(
                                own.and_then(|u| osu_get(&u))
                                    .and_then(|b| String::from_utf8(b).ok()),
                            ));
                        });
                        continue;
                    };
                    let url = format!("{}?{query}", mirror.search);
                    // "Ranked (Played)" with a mirror: the signed-in server's own search, when it filters by the user's plays (its answer
                    // differs from its plain Ranked one)
                    // shortcut: else the mirror's answer, which is the plain Ranked list; needs a search source that knows the user's plays
                    let own = own.filter(|_| {
                        query.starts_with("r=7&")
                            && osm_render::bancho::ME.read().unwrap().is_some()
                    });
                    std::thread::spawn(move || {
                        let text = |u: &str, own: bool| {
                            if own { osu_get(u) } else { http_get(u) }
                                .and_then(|b| String::from_utf8(b).ok())
                        };
                        let filtered = own.and_then(|u| {
                            let b = text(&u, true).filter(|b| osm_render::direct::is_result(b))?;
                            (text(&u.replacen("&r=7&", "&r=0&", 1), true)? != b).then_some(b)
                        });
                        let _ = tx.send(Got::Search(filtered.or_else(|| text(&url, false))));
                    });
                }
                // cached as Data/bt/<set>.jpg (stable's own cache read too)
                Event::Thumb(set) => {
                    let path = ctx.inst.join("Data").join("bt").join(format!("{set}.jpg"));
                    let stable_bt = stable
                        .as_ref()
                        .map(|s| s.join("Data").join("bt").join(format!("{set}.jpg")));
                    std::thread::spawn(move || {
                        let bytes = std::fs::read(&path)
                            .ok()
                            .or_else(|| std::fs::read(stable_bt?).ok())
                            .or_else(|| {
                                let b = http_get(&format!(
                                    "{}/thumb/{set}.jpg",
                                    osm_render::bancho::web("b")
                                ))?;
                                let _ = std::fs::create_dir_all(path.parent()?)
                                    .and_then(|_| std::fs::write(&path, &b));
                                Some(b)
                            });
                        let _ = tx.send(Got::Thumb(
                            set,
                            bytes.and_then(|b| osm_assets::decode_jpeg(&b)),
                        ));
                    });
                }
                // the beatmap dialog, its large thumbnail and preview
                Event::Respond(m) => ctx.respond_online(cnow, m),
                Event::Download(m) => ctx.start_row_download(win, m, false, false),
                Event::ImportScan(src) => {
                    use osm_render::direct::Source;
                    let (songs, have) = (osm_assets::songs_dir(ctx.inst), library());
                    let (stable, lazer) = (stable.clone(), lazer.clone());
                    std::thread::spawn(move || {
                        let got = match (src, stable, lazer) {
                            (Source::Stable, Some(st), _) => Got::List(
                                src,
                                Ok(osm_render::direct::scan_stable(&st, &songs, &have)),
                                Default::default(),
                            ),
                            (Source::Lazer, _, Some(lz)) => {
                                match osm_render::direct::scan_lazer(&lz, &songs, &have) {
                                    Ok((sets, files)) => Got::List(src, Ok(sets), files),
                                    Err(e) => {
                                        eprintln!("osu!(lazer) library at {}: {e}", lz.display());
                                        Got::List(src, Err(e), Default::default())
                                    }
                                }
                            }
                            _ => Got::List(src, Err("not found".into()), Default::default()),
                        };
                        let _ = tx.send(got);
                    });
                }
                // copied one by one into Songs/ (the watcher then flags them for the next import), going on after osu!direct closes
                Event::Import(src, folders) => {
                    use osm_render::direct::Source;
                    let (inst, tx) = (ctx.inst.to_path_buf(), ctx.import_chan.0.clone());
                    let jobs: Vec<(String, Option<osm_render::direct::LazerFiles>, String)> =
                        folders
                            .into_iter()
                            .map(|f| {
                                let (l, t) = (
                                    lazer_files.get(&f).cloned(),
                                    import_titles
                                        .get(&(src, f.clone()))
                                        .cloned()
                                        .unwrap_or_else(|| f.clone()),
                                );
                                (f, l, t)
                            })
                            .collect();
                    let (stable, lazer) = (stable.clone(), lazer.clone());
                    std::thread::spawn(move || {
                        let (mut ok, mut failed) = (vec![], 0);
                        for (f, files, title) in jobs {
                            let progress = &mut |p| {
                                let _ = tx.send(CopyMsg::Progress(src, f.clone(), p));
                            };
                            let r = match (src, &stable, &lazer, &files) {
                                (Source::Stable, Some(st), _, _) => {
                                    osm_render::direct::copy_stable_set(
                                        &osm_render::direct::stable_songs(st).join(&f),
                                        &inst,
                                        progress,
                                    )
                                }
                                (Source::Lazer, _, Some(lz), Some(files)) => {
                                    osm_render::direct::copy_lazer_set(
                                        lz, files, &f, &inst, progress,
                                    )
                                }
                                _ => Err(std::io::Error::other("install not found")),
                            };
                            if let Err(e) = &r {
                                eprintln!("importing {f} from {}: {e}", src.label())
                            }
                            if r.is_ok() {
                                ok.push(title)
                            } else {
                                failed += 1
                            }
                            let _ = tx.send(CopyMsg::One(src, f, r.is_ok()));
                        }
                        let _ = tx.send(CopyMsg::Batch(ok, failed));
                    });
                }
                // an install's set: the beatmap dialog, its large thumbnail (stable's cache, else the web), its own audio from the preview point
                Event::RespondLocal(src, set, collapse) => {
                    use osm_render::direct::Source;
                    let id = set.map.set_id;
                    ctx.stop_preview();
                    ctx.dl_panel.borrow_mut().respond_import(
                        cnow,
                        set.map.clone(),
                        set.exists,
                        Some(osm_render::direct::Direct::import_row_id(src, &set.folder)),
                        collapse,
                    );
                    // the row's small thumbnail stands in until the large one is read (osmium's Data/bt cache, stable's, else the web: then cached)
                    if let Some(t) = d.import_row_thumb(id) {
                        ctx.dl_panel.borrow_mut().response_placeholder(cnow, id, t)
                    }
                    let own = ctx.inst.join("Data").join("bt").join(format!("{id}l.jpg"));
                    let bt = stable
                        .as_ref()
                        .filter(|_| src == Source::Stable)
                        .map(|s| s.join("Data").join("bt").join(format!("{id}l.jpg")));
                    let tx2 = tx.clone();
                    std::thread::spawn(move || {
                        let b = std::fs::read(&own)
                            .ok()
                            .or_else(|| std::fs::read(bt?).ok())
                            .or_else(|| {
                                let b = (id > 0)
                                    .then(|| {
                                        http_get(&format!(
                                            "{}/thumb/{id}l.jpg",
                                            osm_render::bancho::web("b")
                                        ))
                                    })
                                    .flatten()?;
                                let _ = std::fs::create_dir_all(own.parent()?)
                                    .and_then(|_| std::fs::write(&own, &b));
                                Some(b)
                            });
                        let _ = tx2.send(Got::BigThumb(
                            id,
                            b.and_then(|b| osm_assets::decode_jpeg(&b)),
                        ));
                    });
                    let audio = match src {
                        Source::Stable => stable.as_ref().and_then(|st| {
                            osm_assets::find_ci_name(
                                &osm_render::direct::stable_songs(st).join(&set.folder),
                                &set.audio,
                            )
                        }),
                        Source::Lazer => lazer
                            .as_ref()
                            .zip(lazer_files.get(&set.folder))
                            .and_then(|(lz, f)| osm_render::direct::lazer_file(lz, f, &set.audio)),
                    };
                    let _ = tx.send(Got::Preview(id, audio, set.preview, true));
                }
                Event::ImportClosed => ctx.dl_panel.borrow_mut().hide_response(cnow, true),
            }
        }
        // (NXUI: the panel slides out, then the title screen is there at once)
        if act == Action::Back && !leaving {
            leaving = true;
            if !d.nxui_leave(now) {
                ctx.fade_out(false)
            }
        }
        if d.nxui_left(now) && !ctx.faded() {
            ctx.cut()
        }
        if leaving && ctx.faded() {
            break;
        }
        if ctx.reskin() {
            d.reskin(&ctx.skin(), ctx.builtin)
        }
        ctx.present(win, d.draw(now, (w, h), &ctx.sprites()));
        ctx.limit(win);
    }
    ctx.in_direct.set(false);
    ctx.import_rows.borrow_mut().clear();
    ctx.dl_panel.borrow_mut().set_stack(0.0, vec![]);
}
