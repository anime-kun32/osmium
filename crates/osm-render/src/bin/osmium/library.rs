use super::*;

/// Options > Maintenance actions on the whole library (`Ctx::lib`)
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum LibOp {
    MarkPlayed,
    AskDeleteUnranked,
    DeleteUnranked,
    SkinPreview,
}

impl Ctx<'_> {
    /// `osm_assets::import` failures, as stable's default-overload notifications
    pub(crate) fn import_notices(&self, win: &Window, failures: Vec<osm_assets::import::Failure>) {
        use osm_assets::import::Failure;
        let (now, h) = (
            self.t0.elapsed().as_secs_f64() * 1000.0,
            win.get_size().1 as f32,
        );
        let o = self.opts.borrow();
        for f in failures {
            let text = match f {
                Failure::Corrupt(n) => o.l("BeatmapImport_FileCorrupt").replace("{0}", &n),
                Failure::InUse(n) => o.l("BeatmapImport_FileInUse").replace("{0}", &n),
                Failure::PathTooLong(n) => format!("File path is too long. Consider renaming the file or containing directory. \nFile: {n}"),
                Failure::Extract(names) => names.iter().fold("Error extracting files: \n".to_string(), |s, n| s + n + "\n"),
                Failure::Skin(n) => format!("Unable to import skin \"{n}\"."),
                Failure::MoveTooLong(n) => { self.notes.borrow_mut().show(&format!("Error moving {n}. Path is too long."), notification::RED, 1000.0, None, now, h); continue }
                Failure::Move(n) => format!("Error moving file {n}"),
            };
            self.notes.borrow_mut().show_default(&text, now, h);
        }
    }

    /// Songs/ watcher events: a change at the root sets the import flag unless already set;
    /// a change in a folder adds it to the changed list (folders are read whole: the one directly under Songs/) and sets the flag. Each
    /// shows `BeatmapManager_NewBeatmapDetected` for 2000 ms in song select.
    /// Per frame (from `volume`): the download queue; messages for what started / finished.
    pub(crate) fn poll_downloads(&self, win: &Window) {
        // a finished download: match-confirm on success (not while playing with popups off), the notifications on failure
        let login = {
            let o = self.opts.borrow();
            (
                o.cfg.str("Username").unwrap_or("").to_string(),
                o.password.clone().unwrap_or_default(),
            )
        };
        let (started, finished) = self.downloads.borrow_mut().update(self.inst, &login);
        let (now, h) = (
            self.t0.elapsed().as_secs_f64() * 1000.0,
            win.get_size().1 as f32,
        );
        // a row's download: "Downloading <title>" (centre, 1000 ms, not in play) when it starts, "Finished downloading <title>" (white, 3 s)
        for (set, title) in started {
            if self.row_dls.borrow().contains(&set) && self.mode.get() != volume::Mode::Play {
                self.notice
                    .borrow_mut()
                    .show(&format!("Downloading {title}"), 1000.0, now, h)
            }
        }
        for (set, title, d) in finished {
            let mut n = self.notes.borrow_mut();
            if self.row_dls.borrow_mut().remove(&set) {
                let ok = matches!(d, Some(downloads::Done::Ok));
                if ok {
                    n.show(
                        &format!("Finished downloading {title}"),
                        [255; 3],
                        3000.0,
                        None,
                        now,
                        h,
                    )
                }
                self.dl_events.borrow_mut().push((set, Some(ok)));
            }
            match d {
                Some(downloads::Done::Ok) => if !(self.playing.get() && !self.opts.borrow().cfg.bool("PopupDuringGameplay", true)) {
                    if let Some(s) = self.bank.named("match-confirm") { self.ui_sfx.hits(vec![osm_audio::Hit { rate: 1.0, t: 0.0, s, vol: 1.0, pan: 0.0 }]) }
                },
                // clicking it opens the set's download page
                Some(downloads::Done::NotAvailable(set)) => n.show(&self.opts.borrow().l("OsuDirect_DownloadNotAvailable"), [139, 0, 0], 4000.0, Some(format!("url:{}/d/{set}", osm_render::bancho::web("osu"))), now, h),
                Some(downloads::Done::Failed) => n.show_default("osu!direct download failed. Please check your connection and try again!", now, h),
                Some(downloads::Done::NotWriteable) => n.show_default("osu!Direct download failed because the file already exists in your songs folder and is not writeable.", now, h),
                None => {}
            }
        }
        // imports from osu!(stable) / osu!(lazer): each set to the open osu!direct; a finished batch: "Imported X maps from osu!" with
        // osu!direct's download sound (failures: a notification of their own)
        for m in self.import_chan.1.try_iter() {
            match m {
                CopyMsg::One(src, folder, ok) => {
                    if self.in_direct.get() {
                        self.import_events.borrow_mut().push((src, folder, ok))
                    }
                }
                CopyMsg::Progress(src, folder, p) => {
                    if self.in_direct.get() {
                        self.import_progress.borrow_mut().push((src, folder, p))
                    }
                }
                CopyMsg::Batch(ok, failed) => {
                    let mut n = self.notes.borrow_mut();
                    if !ok.is_empty() {
                        // "Imported Artist - Title" (one), "Imported 15 beatmaps" (more), white 3 s as osu!direct's "Finished downloading …"
                        let text = if let [one] = &ok[..] {
                            format!("Imported {one}")
                        } else {
                            format!("Imported {} beatmaps", ok.len())
                        };
                        n.show(&text, [255; 3], 3000.0, None, now, h);
                        if !(self.playing.get()
                            && !self.opts.borrow().cfg.bool("PopupDuringGameplay", true))
                        {
                            if let Some(s) = self.bank.named("match-confirm") {
                                self.ui_sfx.hits(vec![osm_audio::Hit {
                                    rate: 1.0,
                                    t: 0.0,
                                    s,
                                    vol: 1.0,
                                    pan: 0.0,
                                }])
                            }
                        }
                    }
                    if failed > 0 {
                        n.show_default(
                            &format!(
                                "Couldn't import {failed} {}",
                                if failed == 1 { "beatmap" } else { "beatmaps" }
                            ),
                            now,
                            h,
                        )
                    }
                }
            }
        }
    }

    /// A result row / the beatmap dialog's Download: an own download in progress asks to cancel it; a map you have asks first; else queued.
    pub(crate) fn start_row_download(
        &self,
        win: &Window,
        map: osm_render::direct::OnlineMap,
        no_video: bool,
        confirmed: bool,
    ) {
        use osm_render::dialog::*;
        let (now, h) = (
            self.t0.elapsed().as_secs_f64() * 1000.0,
            win.get_size().1 as f32,
        );
        let exists = self.have_set(map.set_id);
        if self.row_dls.borrow().contains(&map.set_id) {
            if let Some(id) = self.downloads.borrow().id_of(map.set_id) {
                self.ask_abort(id)
            }
        } else if map.server_file.is_empty() {
            self.notice.borrow_mut().show(
                "Can't download this file (please report this)",
                2000.0,
                now,
                h,
            )
        } else if exists && !confirmed {
            *self.redownload.borrow_mut() = Some((map, no_video));
            self.dialogs.borrow_mut().show(Dialog::new("You already have a copy of this beatmap!  Are you sure you want to download it again?")
                .opt("Yes, redownload this map!", YELLOW_GREEN, Some("dl-redownload")).opt("No, forget it.", ORANGE_RED, None));
        } else if !self.downloads.borrow_mut().add(
            map.set_id,
            &map.filename(),
            &map.title,
            no_video,
            if no_video {
                map.size_no_video
            } else {
                map.size
            },
        ) {
            self.notice.borrow_mut().show(
                "This beatmap is already being downloaded!",
                2000.0,
                now,
                h,
            )
        } else {
            self.row_dls.borrow_mut().insert(map.set_id);
            self.dl_events.borrow_mut().push((map.set_id, None));
            if self.dl_panel.borrow().responding() == Some(map.set_id) {
                self.dl_panel.borrow_mut().hide_response(now, true)
            }
        }
    }

    pub(crate) fn ask_abort(&self, id: u64) {
        use osm_render::dialog::*;
        self.dl_abort.set(Some(id));
        self.dialogs.borrow_mut().show(
            Dialog::new("Would you like to cancel the download?")
                .opt("Yes, cancel this download.", ORANGE_RED, Some("dl-abort"))
                .opt("No, keep downloading.", YELLOW_GREEN, None),
        );
    }

    pub(crate) fn watch_songs(&self, win: &Window, in_select: bool) {
        use osm_assets::import::Change;
        let songs = osm_assets::songs_dir(self.inst);
        for c in self.watch.poll() {
            let flagged = match c {
                Change::Root => !self.import_pending.replace(true),
                Change::Folder(d) => {
                    let Some(top) = d
                        .strip_prefix(&songs)
                        .ok()
                        .and_then(|r| r.components().next())
                        .map(|c| songs.join(c))
                    else {
                        continue;
                    };
                    let now = self.t0.elapsed().as_secs_f64() * 1000.0;
                    self.watch_mute.borrow_mut().retain(|m| m.1 > now);
                    if self.watch_mute.borrow().iter().any(|m| m.0 == top) {
                        continue;
                    }
                    let mut ch = self.changed.borrow_mut();
                    if ch.contains(&top) {
                        false
                    } else {
                        ch.push(top);
                        self.import_pending.set(true);
                        true
                    }
                }
            };
            if flagged && in_select {
                let s = self.opts.borrow().l("BeatmapManager_NewBeatmapDetected");
                self.notice.borrow_mut().show(
                    &s,
                    2000.0,
                    self.t0.elapsed().as_secs_f64() * 1000.0,
                    win.get_size().1 as f32,
                );
            }
        }
    }

    /// Files opened / dropped, all taken as the first one's type. Beatmap packages move into Songs/ and song
    /// select (re)opens to import them; the first skin that imports is selected and the options open at its section, in the menu.
    // shortcut: audio files (→ a new map in the editor) are ignored: no editor
    pub(crate) fn open_files(&self, win: &Window, files: &[PathBuf], screen: Screen) -> Goto {
        self.open_files_in(win, files, screen, None)
    }

    /// `open_files` with the library song select holds (`ctx.sets` is lent to it while it runs)
    pub(crate) fn open_files_in(
        &self,
        win: &Window,
        files: &[PathBuf],
        screen: Screen,
        lib: Option<&[Vec<osm_render::select::Diff>]>,
    ) -> Goto {
        use osm_assets::import::{self, Failure};
        let Some(first) = files.first() else {
            return Goto::Stay;
        };
        let (now, h) = (
            self.t0.elapsed().as_secs_f64() * 1000.0,
            win.get_size().1 as f32,
        );
        let ext = first
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let mut failures = vec![];
        let to = match ext.as_str() {
            "osz" | "osz2" | "zip" => {
                let mut to = Goto::Select;
                for f in files {
                    match import::take_package(&osm_assets::songs_dir(self.inst), f, ext == "osz2")
                    {
                        Ok(()) => self.import_pending.set(true),
                        // a failed move ends it (a message box in stable)
                        Err(e) => {
                            let stop = matches!(e, Failure::Move(_));
                            failures.push(e);
                            if stop {
                                to = Goto::Stay;
                                break;
                            }
                        }
                    }
                }
                // in Play (and Edit) only a centre box; song select is re-entered, any other screen goes to it
                if to == Goto::Select && screen == Screen::Play {
                    self.notice.borrow_mut().show(
                        "New beatmap available - visit song select to finish importing!",
                        1000.0,
                        now,
                        h,
                    );
                    to = Goto::Stay;
                }
                to
            }
            "osk" => {
                let mut to = Goto::Stay;
                for f in files {
                    match import::osk(&self.inst.join("Skins"), f) {
                        Ok(name) => {
                            let mut o = self.opts.borrow_mut();
                            o.refresh_skins();
                            o.cfg.set("Skin", name);
                            // (the screens' per-frame `reskin` loads it)
                            o.show_skin_section(now);
                            to = Goto::Menu;
                            break;
                        }
                        Err(e) => failures.push(e),
                    }
                }
                to
            }
            // stable's replay file: read and kept with the local scores, then its ranking (watched-replay view) over song select;
            // in Play only the centre notice (the score is kept all the same)
            "osr" => {
                let sc = scores::read_replay_file(first);
                let find = |l: &[Vec<osm_render::select::Diff>], md5: &str| {
                    l.iter()
                        .flatten()
                        .find(|d| d.md5 == md5)
                        .map(|d| (d.path.clone(), d.offsets.0 + d.offsets.1))
                };
                let map = sc.as_ref().and_then(|s| match lib {
                    Some(l) => find(l, &s.beatmap_md5),
                    None => find(&self.sets.borrow(), &s.beatmap_md5),
                });
                match (&sc, &map) {
                    (None, _) => {
                        let m = self.opts.borrow().l("ScoreManager_ReplayCorrupt");
                        self.notes.borrow_mut().show_default(&m, now, h)
                    }
                    // osu!direct is asked for the missing map
                    (Some(s), None) => self.pickup_lookup(&s.beatmap_md5, now, h),
                    (Some(s), Some(_)) => {
                        if let Err(e) = scores::save_score(self.inst, s, &[]) {
                            eprintln!("osmium: couldn't save the replay's score: {e}")
                        }
                    }
                }
                if screen == Screen::Play {
                    self.notice
                        .borrow_mut()
                        .show("Replay has been loaded.", 1000.0, now, h);
                    return Goto::Stay;
                }
                match (sc, map) {
                    (Some(s), Some((p, offs))) => {
                        *self.open_replay.borrow_mut() = Some((p, s, offs));
                        Goto::Select
                    }
                    _ => Goto::Stay,
                }
            }
            "mp3" | "ogg" => Goto::Stay,
            "png" | "jpg" | "jpeg" | "avi" | "flv" | "mp4" | "m4v" | "mpg" | "wmv" => {
                self.notes.borrow_mut().show_default(
                    &self.opts.borrow().l("General_File_EnterEditor"),
                    now,
                    h,
                );
                Goto::Stay
            }
            _ => {
                let p = first.to_string_lossy();
                if !p.starts_with('-') && p.contains('.') {
                    self.notes.borrow_mut().show_default(
                        &format!("{} ({p})", self.opts.borrow().l("General_File_UnknownType")),
                        now,
                        h,
                    )
                }
                Goto::Stay
            }
        };
        self.import_notices(win, failures);
        to
    }

    /// `SkinManager.CreateUserSkin`: on the default skin, the skin becomes "User" (Skins/User, made if missing). The screens'
    /// per-frame `reskin` loads it (stable reloads the screen).
    pub(crate) fn create_user_skin(&self) {
        if skin_dir(self.inst, &self.opts.borrow().cfg).is_some() {
            return;
        }
        if std::fs::create_dir_all(self.inst.join("Skins").join("User")).is_err() {
            return;
        }
        osm_assets::forget_listings();
        let mut o = self.opts.borrow_mut();
        o.cfg.set("Skin", "User".into());
        o.refresh_skins();
    }

    /// `SkinManager.ExportSkin`: the current skin zipped to Exports/<skin.ini Name>.osk, then that folder opens.
    pub(crate) fn export_skin(&self, now: f64, h: f32) {
        use osm_render::dialog::YELLOW_GREEN;
        let o = self.opts.borrow();
        let mut n = self.notes.borrow_mut();
        let Some(dir) = skin_dir(self.inst, &o.cfg) else {
            return n.show_default(&o.l("OptionsSkin_CannotExportDefault"), now, h);
        };
        let name = format!(
            "{}.osk",
            self.sprites()
                .ini
                .get("General", "Name")
                .unwrap_or("Unknown")
        );
        // Windows' invalid file name characters removed
        let file: String = name
            .chars()
            .filter(|c| !"\"<>|:*?\\/".contains(*c) && !c.is_control())
            .collect();
        let exports = self.inst.join("Exports");
        match std::fs::create_dir_all(&exports)
            .and_then(|_| osm_assets::import::zip_dir(&dir, &exports.join(&file)))
        {
            Ok(()) => {
                n.show(
                    &format!("{name} has been exported.  Opening the Exports folder..."),
                    YELLOW_GREEN,
                    6000.0,
                    None,
                    now,
                    h,
                );
                open_folder(&exports)
            }
            // port-only: stable's export has no error path of its own (the game's crash handler would catch it)
            Err(e) => n.show_default(&format!("Couldn't export the skin: {e}"), now, h),
        }
    }

    /// A Maintenance action on the library: run at once, or by song select when it holds the list.
    pub(crate) fn lib(&self, op: LibOp, h: f32) {
        let Ok(mut sets) = self.sets.try_borrow_mut() else {
            return self.lib_op.set(Some(op));
        };
        self.run_lib_op(op, &mut sets, h);
    }

    /// `maintenanceMarkMapsPlayed` / `maintenanceDeleteAllUnranked` on `sets`.
    pub(crate) fn run_lib_op(
        &self,
        op: LibOp,
        sets: &mut Vec<Vec<osm_render::select::Diff>>,
        h: f32,
    ) {
        use osm_render::dialog::{Dialog, ORANGE_RED, YELLOW_GREEN};
        let now = self.t0.elapsed().as_secs_f64() * 1000.0;
        let o = self.opts.borrow();
        let user = o.cfg.str("Username").unwrap_or("").to_string();
        // unsubmitted / pending maps not by you, in folders with no ranked map and none by you
        let unranked = |s: &Vec<osm_render::select::Diff>| {
            s.iter()
                .any(|d| matches!(d.status, 1 | 2) && d.creator != user)
                && !s.iter().any(|d| d.status == 4 || d.creator == user)
        };
        match op {
            LibOp::MarkPlayed => {
                for d in sets.iter_mut().flatten() {
                    d.played = true
                }
                self.notes.borrow_mut().show(
                    &o.l("Options_MarkMapsPlayed_Success"),
                    YELLOW_GREEN,
                    4000.0,
                    None,
                    now,
                    h,
                );
                drop(o);
                self.save_db(sets);
                if self.screen.get() != Screen::Menu {
                    self.reload.set(true)
                }
            }
            // `Player.StartAutoplay(true)`: not while playing (watching is fine) or during a transition; a random map of the play mode
            // (99 tries) that is there and has a length, played with Auto alone from its preview point, the options panel open
            LibOp::SkinPreview => {
                drop(o);
                let watching = self.ripple_play.get().1;
                if (self.screen.get() == Screen::Play && !watching)
                    || self.fade.get().1 != Fade::Idle
                {
                    return;
                }
                let mode = last_play_mode(self);
                let all: Vec<&osm_render::select::Diff> = sets.iter().flatten().collect();
                let fits = |d: &osm_render::select::Diff| {
                    (d.mode == mode || d.mode == 0) && d.path.exists() && d.length_ms > 0.0
                };
                let mut pick = None;
                for _ in 1..if all.is_empty() { 0 } else { 100 } {
                    if pick.is_some_and(fits) {
                        break;
                    }
                    pick = Some(all[rng().next_range(0, all.len() as i32) as usize]);
                }
                let Some(d) = pick.filter(|d| fits(d)) else {
                    return self.notes.borrow_mut().show_default(
                        "Failed to find a map to preview with! Please download more beatmaps!",
                        now,
                        h,
                    );
                };
                let preview = std::fs::read(&d.path)
                    .ok()
                    .map(|b| osm_beatmap::parse(&osm_beatmap::decode(&b)))
                    .and_then(|bm| {
                        bm.general
                            .get("PreviewTime")
                            .and_then(|v| v.trim().parse().ok())
                    })
                    .unwrap_or(-1);
                self.mods.set(osm_render::modselect::AUTO);
                self.replay_start.set(preview);
                *self.preview_play.borrow_mut() = Some(d.path.clone());
            }
            LibOp::AskDeleteUnranked => {
                let count: usize = sets
                    .iter()
                    .filter(|s| unranked(s))
                    .map(|s| {
                        s.iter()
                            .filter(|d| matches!(d.status, 1 | 2) && d.creator != user)
                            .count()
                    })
                    .sum();
                let d = Dialog::new(
                    o.l("Options_DeleteWarning")
                        .replace("{0}", &count.to_string()),
                )
                .overlay()
                .opt(
                    o.l("General_Confirm"),
                    YELLOW_GREEN,
                    Some("delete-unranked"),
                )
                .opt(o.l("General_Cancel"), ORANGE_RED, None);
                drop(o);
                self.dialogs.borrow_mut().show(d);
            }
            LibOp::DeleteUnranked => {
                drop(o);
                // (the running import has the watcher muted already)
                let importing = self.import_job.borrow().is_some();
                if !importing {
                    self.watch.mute()
                }
                let mut deleted = self.db_deleted.borrow_mut();
                sets.retain(|s| {
                    let Some(dir) = s
                        .first()
                        .and_then(|d| d.path.parent())
                        .filter(|_| unranked(s))
                    else {
                        return true;
                    };
                    // a folder the bin refuses stays (stable ignores the failure too)
                    let gone = osm_assets::trash::send(dir)
                        .inspect_err(|e| eprintln!("deleting {}: {e}", dir.display()))
                        .is_ok();
                    if gone {
                        deleted.push(dir.to_path_buf())
                    }
                    !gone
                });
                drop(deleted);
                if !importing {
                    self.watch.unmute()
                }
                self.save_db(sets);
                // the next song select processes the whole library again
                self.import_pending.set(true);
                self.full_import.set(true);
                self.library_gen.set(self.library_gen.get() + 1);
                if self.screen.get() != Screen::Menu {
                    self.reload.set(true)
                }
            }
        }
    }

    /// The music player's list as of the current library (read from osu!.db and Songs only after the library changed).
    pub(crate) fn menu_maps(&self) -> Vec<osm_render::menu::SongEntry> {
        let gen = self.library_gen.get();
        let mut m = self.menu_maps.borrow_mut();
        if m.as_ref().is_none_or(|m| m.0 != gen) {
            *m = Some((gen, osm_render::menu::scan_maps(self.inst)))
        }
        m.as_ref().map(|m| m.1.clone()).unwrap_or_default()
    }

    pub(crate) fn save_db(&self, sets: &[Vec<osm_render::select::Diff>]) {
        let mut deleted = self.db_deleted.borrow_mut();
        let player = self
            .opts
            .borrow()
            .cfg
            .str("Username")
            .unwrap_or("")
            .to_string();
        match save_db(self.inst, sets, &deleted, &player, self.folder_count.get()) {
            Ok(n) => {
                deleted.clear();
                self.folder_count.set(Some(n))
            }
            Err(e) => eprintln!("saving osu!.db: {e}"),
        }
    }
}

/// A running import (on its thread): status lines, the full-process question, failures, the new library.
pub(crate) enum ImportMsg {
    Line(String),
    Ask,
    Failures(Vec<osm_assets::import::Failure>),
    /// the new library and its last-added map
    Done(Vec<Vec<osm_render::select::Diff>>, Option<PathBuf>, i32),
    /// Songs/' folder + file count differs from osu!.db's
    Changed,
}

pub(crate) struct ImportJob {
    rx: mpsc::Receiver<ImportMsg>,
    ans: Option<mpsc::Sender<bool>>,
    asked: bool,
    worker: std::thread::JoinHandle<()>,
}

impl Ctx<'_> {
    /// Start the import thread unless one runs (stable calls it at the end of start-up, with no screen
    /// attached, and when the BeatmapImport screen opens). The worker: wait for the library (the start-up scan), import the loose files in
    /// Songs/; anything imported or changed cancels a full process; a full process over 1000 maps asks first
    /// (`BeatmapImport_FullProcess`; no = done, unprocessed); then: changed folders are read again ("Loading new files
    /// only..."), a full process (or an empty library) reads every folder ("Reloading database...", "Removed {0} beatmaps...", "Loaded {0}
    /// maps."). The watcher is off meanwhile (`EnableRaisingEvents = false`).
    /// With nothing imported, no changed folders and no full process asked for, Songs/' folder + file count is checked against the one
    /// osu!.db keeps: osu!.db's was 0: "Time to populate an empty database!" and a full process without asking; else the "A change was
    /// detected in your beatmaps folder while osu! was closed" notification (it doesn't process anything). The count then becomes the
    /// stored one; deletions take theirs off (`save_db`). (osmium also stores the real count after a pass that imported or changed anything.)
    pub(crate) fn start_import(&self) {
        use osm_assets::import;
        use osm_render::select::rescan;
        if self.import_job.borrow().is_some() {
            return;
        }
        self.watch.mute();
        let scan = self.scan.take();
        let old = std::mem::take(&mut *self.sets.borrow_mut());
        // a full process reads the played flags back from osu!.db
        if !old.is_empty() {
            self.save_db(&old)
        }
        let (full, mut changed) = (
            self.full_import.take(),
            std::mem::take(&mut *self.changed.borrow_mut()),
        );
        let stored = self.folder_count.get();
        let sort = self
            .opts
            .borrow()
            .cfg
            .str("TreeSortMode2")
            .unwrap_or("Title")
            .to_string();
        let loc = self.opts.borrow().strings().clone();
        let l = move |k: &str| loc.get(k).cloned().unwrap_or_else(|| k.to_string());
        let (tx, rx) = mpsc::channel();
        let (ans_tx, ans_rx) = mpsc::channel::<bool>();
        let inst = self.inst.to_path_buf();
        let worker = std::thread::spawn(move || {
            let old = scan.map_or(old, |h| h.join().unwrap_or_default());
            let songs = osm_assets::songs_dir(&inst);
            let line = |s: String| {
                let _ = tx.send(ImportMsg::Line(s));
            };
            let stored = stored.unwrap_or_else(|| {
                std::fs::read(inst.join("osu!.db"))
                    .ok()
                    .filter(|b| b.len() >= 8)
                    .map_or(0, |b| i32::from_le_bytes([b[4], b[5], b[6], b[7]]))
            });
            let listing = || {
                std::fs::read_dir(&songs)
                    .map(|r| {
                        r.flatten()
                            .map(|e| e.file_name())
                            .collect::<std::collections::HashSet<_>>()
                    })
                    .unwrap_or_default()
            };
            let before_import = listing();
            let mut failures = vec![];
            // "Importing {0}", names over 50 characters cut with "..."
            let imported = import::songs(&songs, &mut failures, &mut |n| {
                let u: Vec<u16> = n.encode_utf16().collect();
                line(l("BeatmapImport_Importing").replace(
                    "{0}",
                    &if u.len() > 50 {
                        String::from_utf16_lossy(&u[..50]) + "..."
                    } else {
                        n.to_string()
                    },
                ))
            });
            if !failures.is_empty() {
                let _ = tx.send(ImportMsg::Failures(failures));
            }
            let (mut count, mut populate) = (None, false);
            if imported.is_none() && changed.is_empty() && !full {
                let n = before_import.len() as i32;
                if n != stored {
                    if stored == 0 {
                        line(l("BeatmapImport_TimeToPopulateAnEmptyDatabase"));
                        populate = true
                    } else {
                        let _ = tx.send(ImportMsg::Changed);
                    }
                }
                count = Some(n);
            }
            // stable keeps its stored count when anything was imported or changed, so the next launch reports a change: osmium stores the real one
            let after = if osm_render::extras::enabled() {
                listing().len() as i32
            } else {
                stored
            };
            let full = (full || populate) && imported.is_none() && changed.is_empty();
            for d in imported.into_iter().flatten() {
                if !changed.contains(&d) {
                    changed.push(d)
                }
            }
            if full && !populate && old.iter().map(Vec::len).sum::<usize>() > 1000 {
                let _ = tx.send(ImportMsg::Ask);
                if !ans_rx.recv().unwrap_or(false) {
                    let _ = tx.send(ImportMsg::Done(old, None, after));
                    return;
                }
            }
            let before: std::collections::HashSet<PathBuf> =
                old.iter().flatten().map(|d| d.path.clone()).collect();
            let mut sets = old;
            if !changed.is_empty() {
                line(l("BeatmapManager_LoadingNewFilesOnly"));
                sets = rescan(&inst, &sort, sets, Some(&changed), &mut |f| {
                    line(f.to_string())
                });
            }
            if (changed.is_empty() && full) || sets.is_empty() {
                line(l("BeatmapManager_ReloadingDatabase"));
                let removed = sets.iter().flatten().filter(|d| !d.path.exists()).count();
                sets = rescan(&inst, &sort, vec![], None, &mut |f| line(f.to_string()));
                if removed > 0 {
                    line(l("BeatmapManager_RemoveMissingMaps").replace("{0}", &removed.to_string()))
                }
                line(
                    l("BeatmapManager_LoadedMaps")
                        .replace("{0}", &sets.iter().map(Vec::len).sum::<usize>().to_string()),
                );
            }
            let last = osm_render::select::last_added(&before, &sets, &changed);
            let _ = tx.send(ImportMsg::Done(sets, last, count.unwrap_or(after)));
        });
        *self.import_job.borrow_mut() = Some(ImportJob {
            rx,
            ans: Some(ans_tx),
            asked: false,
            worker,
        });
    }

    /// Every frame, on any screen: the running import's messages (lines go to the import screen when one is open, else nowhere). True when it
    /// finished: the library is replaced and the import flag cleared.
    pub(crate) fn poll_import(
        &self,
        win: &Window,
        mut screen: Option<&mut osm_render::beatmap_import::ImportScreen>,
    ) -> bool {
        let mut job = self.import_job.borrow_mut();
        let Some(j) = job.as_mut() else { return false };
        let (now, h) = (
            self.t0.elapsed().as_secs_f64() * 1000.0,
            win.get_size().1 as f32,
        );
        let mut done = None;
        for m in j.rx.try_iter() {
            match m {
                ImportMsg::Line(s) => {
                    if let Some(sc) = screen.as_deref_mut() {
                        sc.post(&s, now, h)
                    }
                }
                ImportMsg::Failures(f) => self.import_notices(win, f),
                ImportMsg::Ask => {
                    use osm_render::dialog::{Dialog, ORANGE_RED, YELLOW_GREEN};
                    let o = self.opts.borrow();
                    self.dialogs.borrow_mut().show(
                        Dialog::new(o.l("BeatmapImport_FullProcess"))
                            .overlay()
                            .opt(o.l("General_Confirm"), YELLOW_GREEN, Some("full-process"))
                            .opt(o.l("General_Cancel"), ORANGE_RED, None),
                    );
                    j.asked = true;
                }
                ImportMsg::Done(sets, last, folders) => {
                    if last.is_some() {
                        *self.last_added.borrow_mut() = last
                    }
                    self.folder_count.set(Some(folders));
                    done = Some(sets)
                }
                ImportMsg::Changed => {
                    let s = self.opts.borrow().l("BeatmapImport_ChangeDetected");
                    self.notes
                        .borrow_mut()
                        .show(&s, [255, 69, 0], 10000.0, None, now, h)
                }
            }
        }
        // the dialog closing any other way than Confirm is a no
        if j.asked
            && (self.dialog_pick.get() == Some("full-process") || !self.dialogs.borrow().active())
        {
            j.asked = false;
            if let Some(t) = j.ans.take() {
                let _ = t.send(self.dialog_pick.take() == Some("full-process"));
            }
        }
        let Some(sets) = done else { return false };
        if let Some(j) = job.take() {
            let _ = j.worker.join();
        }
        self.watch.unmute();
        *self.sets.borrow_mut() = sets;
        self.library_gen.set(self.library_gen.get() + 1);
        self.import_pending.set(false);
        true
    }

    /// Before quitting: a running import still has to finish its moves (a pending question is a no).
    pub(crate) fn finish_import(&self) {
        if let Some(mut j) = self.import_job.borrow_mut().take() {
            j.ans.take();
            let _ = j.worker.join();
        }
    }
}

/// BeatmapImport mode, entered instead of song select while the import flag is set or an import runs:
/// normally only when song select opens before the start-up import finished, after F5, or after Songs/ changed. It shows at once
/// (no fade-in), attaches to the running import or starts one, and fades out to song select once it finished.
pub(crate) fn run_import(win: &mut Window, ctx: &Ctx, sfx: &osm_audio::Engine) {
    // (stable's mode change resets the window title)
    win.set_title("osu!");
    close_options(ctx);
    let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
    let mut screen = osm_render::beatmap_import::ImportScreen::new(&ctx.skin(), ctx.builtin, now);
    screen.post(
        &ctx.opts.borrow().l("BeatmapImport_CheckingForNewFiles"),
        now,
        win.get_size().1 as f32,
    );
    let (_, _, ft) = ctx.fade.get();
    ctx.fade.set((0.0, Fade::Idle, ft));
    ctx.start_import();
    let (mut done, mut hist): (bool, Vec<Input>) = (false, vec![]);
    while win.is_open() {
        win.update();
        let (w, h) = win.get_size();
        if w == 0 || h == 0 {
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }
        let now = ctx.t0.elapsed().as_secs_f64() * 1000.0;
        ctx.screen.set(Screen::Import);
        let taken = ctx.volume(win, volume::Mode::Select, sfx, &ctx.bank);
        if ctx.poll_import(win, Some(&mut screen)) {
            done = true;
            ctx.fade_out(false)
        }
        if done && ctx.faded() {
            break;
        }
        let mut cv = osm_render::draw::Canvas::new(w, h, 0);
        screen.draw(&mut cv, now);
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
    }
}

/// osu!.db's player name, from its header only.
pub(crate) fn osu_db_player(inst: &Path) -> String {
    use std::io::Read;
    let mut b = vec![];
    let _ = std::fs::File::open(inst.join("osu!.db")).map(|f| f.take(4096).read_to_end(&mut b));
    osm_db::osu_db_player(&b).unwrap_or_default()
}

/// osu!.db with the session's library changes, saved whole like stable's: each map's played flag, last played date, mania scroll speed,
/// grades and star ratings, maps the file doesn't list added in file-name order (a new file when there is none, `player` its user), entries in
/// `deleted` folders (and deleted .osu files) left out, the folder count lowered by the folders.
/// `folders`: Songs/' folder + file count to store (`None`: osu!.db's, or the folder's own for a new file); returns the count written.
pub(crate) fn save_db(
    inst: &Path,
    sets: &[Vec<osm_render::select::Diff>],
    deleted: &[PathBuf],
    player: &str,
    folders: Option<i32>,
) -> std::io::Result<i32> {
    let path = inst.join("osu!.db");
    let b = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(e) => return Err(e),
    };
    let db = if b.is_empty() {
        osm_db::OsuDb {
            account_unlocked: true,
            player: player.to_string(),
            ..Default::default()
        }
    } else {
        osm_db::parse_osu_db(&b)?
    };
    let name = |p: &Path| p.file_name().map(|f| f.to_string_lossy().to_lowercase());
    let key = |d: &osm_render::select::Diff| Some((name(d.path.parent()?)?, name(&d.path)?));
    let by: std::collections::HashMap<(String, String), &osm_render::select::Diff> = sets
        .iter()
        .flatten()
        .filter_map(|d| Some((key(d)?, d)))
        .collect();
    let is_map = |p: &&PathBuf| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("osu"));
    let gone: std::collections::HashSet<String> = deleted
        .iter()
        .filter(|p| !is_map(p))
        .filter_map(|p| name(p))
        .collect();
    let gone_maps: std::collections::HashSet<(String, String)> = deleted
        .iter()
        .filter(is_map)
        .filter_map(|p| Some((name(p.parent()?)?, name(p)?)))
        .collect();
    let removed = gone
        .iter()
        .filter(|g| db.beatmaps.iter().any(|e| e.folder.to_lowercase() == **g))
        .count() as i32;
    let is_gone = |k: &(String, String)| gone.contains(&k.0) || gone_maps.contains(k);
    let mut list: Vec<osm_db::Entry> = db
        .beatmaps
        .iter()
        .filter_map(|e| {
            let k = (e.folder.to_lowercase(), e.osu_file.to_lowercase());
            if is_gone(&k) {
                return None;
            }
            // an updated map: its entry is made again from the new file, keeping the per-map settings stable keeps
            if let Some(mut n) = by
                .get(&k)
                .filter(|d| d.reread)
                .and_then(|d| new_db_entry(d))
            {
                (n.osz2, n.last_checked, n.folder, n.osu_file) =
                    (e.osz2, e.last_checked, e.folder.clone(), e.osu_file.clone());
                return Some(osm_db::Entry::New(Box::new(n)));
            }
            Some(osm_db::Entry::Kept(
                e,
                match by.get(&k) {
                    None => osm_db::EntryPatch {
                        unplayed: e.unplayed,
                        last_played: e.last_played,
                        visual: [
                            e.ignore_sound,
                            e.ignore_skin,
                            e.disable_storyboard,
                            e.disable_video,
                            e.visual_override,
                        ],
                        mania_scroll_speed: e.mania_scroll_speed,
                        grades: e.grades,
                        star_ratings: e.star_ratings.clone(),
                        online: None,
                    },
                    // ratings calculated this session replace the file's
                    Some(d) => osm_db::EntryPatch {
                        unplayed: !d.played,
                        last_played: d.last_played,
                        visual: d.db_visual,
                        mania_scroll_speed: d.mania_speed,
                        grades: d.grades,
                        star_ratings: std::array::from_fn(|m| {
                            if d.mod_stars_by[m].is_empty() {
                                e.star_ratings[m].clone()
                            } else {
                                d.mod_stars_by[m].clone()
                            }
                        }),
                        // what a leaderboard reply told the map this session
                        online: d.replied.then(|| osm_db::OnlineInfo {
                            ranked_status: d.status,
                            beatmap_id: d.ids[0],
                            set_id: d.ids[1],
                            local_offset: d.offsets.0 as i16,
                            online_offset: d.offsets.1 as i16,
                            title_font: d.title_font.clone(),
                        }),
                    },
                },
            ))
        })
        .collect();
    let known: std::collections::HashSet<(String, String)> = db
        .beatmaps
        .iter()
        .map(|e| (e.folder.to_lowercase(), e.osu_file.to_lowercase()))
        .collect();
    for d in sets.iter().flatten() {
        let Some(k) = key(d) else { continue };
        if known.contains(&k) || is_gone(&k) {
            continue;
        }
        let Some(e) = new_db_entry(d) else { continue };
        // stable's list stays sorted by .osu file name (binary-search insert)
        let file = |x: &osm_db::Entry| match x {
            osm_db::Entry::Kept(e, _) => e.osu_file.clone(),
            osm_db::Entry::New(e) => e.osu_file.clone(),
        };
        let at =
            list.partition_point(|x| osm_render::select::cmp_text(&file(x), &e.osu_file).is_le());
        list.insert(at, osm_db::Entry::New(Box::new(e)));
    }
    // a new database: Songs' folder + file count, as stable stores it after its first import
    let folders = folders.unwrap_or_else(|| {
        if b.is_empty() {
            std::fs::read_dir(osm_assets::songs_dir(&inst)).map_or(0, |r| r.count() as i32)
        } else {
            db.folder_count
        }
    }) - removed;
    let out = osm_db::patch_osu_db(&b, &db, &list, folders);
    if out == b {
        return Ok(folders);
    }
    let tmp = inst.join("osu!.db.tmp");
    std::fs::write(&tmp, out)
        .and_then(|_| std::fs::rename(&tmp, &path))
        .map(|_| folders)
}

/// The osu!.db entry stable makes for a map it finds in Songs (its header pass), with the session's grades, ratings and flags.
pub(crate) fn new_db_entry(d: &osm_render::select::Diff) -> Option<osm_db::BeatmapEntry> {
    let bytes = std::fs::read(&d.path).ok()?;
    // (everything the entry holds is in the header pass)
    let bm = osm_beatmap::parse_headers(&osm_beatmap::decode(&bytes));
    let general = |k: &str| bm.general.get(k).map(|v| v.trim().to_string());
    let modified = std::fs::metadata(&d.path)
        .and_then(|m| m.modified())
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    let count = |k: usize| bm.header_counts[k].clamp(0, u16::MAX as i32) as u16 as i16;
    Some(osm_db::BeatmapEntry {
        artist: d.artist.clone(),
        artist_unicode: d.artist_unicode.clone(),
        title: d.title.clone(),
        title_unicode: d.title_unicode.clone(),
        creator: d.creator.clone(),
        version: d.version.clone(),
        audio_file: general("AudioFilename").unwrap_or_default(),
        md5: osm_render::bancho::md5_hex(&bytes),
        osu_file: d.path.file_name()?.to_string_lossy().into_owned(),
        ranked_status: d.status,
        circles: count(0),
        sliders: count(1),
        spinners: count(2),
        // UTC .NET ticks
        last_modified: 621_355_968_000_000_000 + modified.as_nanos() as i64 / 100,
        ar: d.ar as f32,
        cs: d.cs as f32,
        hp: d.hp as f32,
        od: d.od as f32,
        slider_velocity: bm
            .difficulty
            .get("SliderMultiplier")
            .copied()
            .unwrap_or(1.4),
        star_ratings: d.mod_stars_by.clone(),
        drain_time: bm.drain_length,
        total_time: bm.total_length,
        preview_time: general("PreviewTime")
            .and_then(|v| v.parse().ok())
            .unwrap_or(-1),
        // only the uninherited points (stable's `TimingPoints`)
        timing_points: bm
            .timing_points
            .iter()
            .filter(|t| t.uninherited)
            .map(|t| osm_db::TimingPoint {
                bpm: t.beat_length,
                offset: t.time,
                inherited: false,
            })
            .collect(),
        beatmap_id: d.ids[0],
        set_id: d.ids[1],
        thread_id: d.ids[2],
        grades: d.grades,
        local_offset: d.offsets.0 as i16,
        stack_leniency: general("StackLeniency")
            .and_then(|v| v.parse::<f32>().ok())
            .map_or(0.7, |v| v.clamp(0.0, 1.0)),
        mode: d.mode.clamp(0, 3) as u8,
        source: d.source.clone(),
        tags: bm.metadata.get("Tags").cloned().unwrap_or_default(),
        online_offset: d.offsets.1 as i16,
        title_font: d.title_font.clone(),
        unplayed: !d.played,
        last_played: d.last_played,
        folder: d.path.parent()?.file_name()?.to_string_lossy().into_owned(),
        mania_scroll_speed: d.mania_speed,
        ignore_sound: d.db_visual[0],
        ignore_skin: d.db_visual[1],
        disable_storyboard: d.db_visual[2],
        disable_video: d.db_visual[3],
        visual_override: d.db_visual[4],
        ..Default::default()
    })
}

pub(crate) fn display_name(d: &osm_render::select::Diff) -> String {
    if !d.artist.is_empty() {
        format!("{} - {}", d.artist, d.title)
    } else if !d.title.is_empty() {
        d.title.clone()
    } else {
        d.path
            .file_name()
            .map_or(String::new(), |f| f.to_string_lossy().into_owned())
    }
}

/// stable's `DisplayTitle`: the set name plus " [Version]" (the .osu file name alone without artist and title).
pub(crate) fn display_title(d: &osm_render::select::Diff) -> String {
    if d.artist.is_empty() && d.title.is_empty() || d.version.is_empty() {
        display_name(d)
    } else {
        format!("{} [{}]", display_name(d), d.version)
    }
}

/// A map's MD5 (osu!.db's, else the file's).
pub(crate) fn map_md5(d: &osm_render::select::Diff) -> String {
    if !d.md5.is_empty() {
        return d.md5.clone();
    }
    std::fs::read(&d.path)
        .map(|b| {
            osm_assets::osz2::md5(&b)
                .iter()
                .map(|x| format!("{x:02x}"))
                .collect()
        })
        .unwrap_or_default()
}

/// "Clear local scores": the map's entry leaves scores.db (by the .osu's MD5).
pub(crate) fn clear_scores(inst: &Path, d: &osm_render::select::Diff) -> std::io::Result<()> {
    let path = inst.join("scores.db");
    let Ok(b) = std::fs::read(&path) else {
        return Ok(());
    };
    let md5 = map_md5(d);
    let Some(out) = osm_db::remove_scores(&b, &md5)? else {
        return Ok(());
    };
    let tmp = inst.join("scores.db.tmp");
    std::fs::write(&tmp, out).and_then(|_| std::fs::rename(&tmp, &path))
}

/// Drops a server-refused map's ranked status (stable's beatmap submission error); returns how many diffs changed.
pub(crate) fn unsubmit(sets: &mut [Vec<osm_render::select::Diff>], md5: &str) -> usize {
    sets.iter_mut()
        .flatten()
        .filter(|d| d.md5 == md5 && d.status > 2)
        .map(|d| d.status = 0)
        .count()
}
