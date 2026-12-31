//! osmium's beatmap source (Options > Special > Maintenance, "Change beatmap source..."): song select lists the beatmaps of osmium's own
//! Songs folder, the osu!(stable) install's, osu!(lazer)'s library or any folder. Read at start-up, like stable's `BeatmapDirectory`;
//! a new pick restarts the game. A custom folder IS stable's `BeatmapDirectory` (stable reads it too, just has no option for it).
use super::super::options::Cfg;
use super::super::Ctx;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// The Songs folder for this run: cfg `BeatmapSource` "stable" (`stable_dir`) / "lazer" (`lazer_dir`) when osmium's features are on
/// and that source is there, else stable's `BeatmapDirectory`. A stable / lazer source's star ratings are read from its database, its
/// thumbnails from it too (`source_thumbs`).
pub fn songs_dir(inst: &Path, cfg: &mut Cfg) -> PathBuf {
    use osm_render::extras::source_ratings;
    if osm_render::extras::enabled() {
        let found = match cfg.str("BeatmapSource") {
            Some("stable") => stable_dir(),
            Some("lazer") => lazer_dir(inst),
            _ => None,
        };
        if let Some((d, ratings)) = found {
            source_ratings::set(ratings);
            // (stable's thumbnail cache: <install>/Data/bt)
            osm_render::extras::source_thumbs::set(match cfg.str("BeatmapSource") {
                Some("stable") => osm_render::extras::source_thumbs::Source::Stable(
                    osm_assets::local::find_install()
                        .map(|i| i.join("Data").join("bt"))
                        .unwrap_or_default(),
                ),
                _ => osm_render::extras::source_thumbs::Source::Lazer,
            });
            return d;
        }
    }
    cfg.songs_folder()
}

/// The stable install's Songs folder, with the star ratings of its osu!.db (none when it can't be read).
fn stable_dir() -> Option<(PathBuf, osm_render::extras::source_ratings::Ratings)> {
    let install = osm_assets::local::find_install().ok()?;
    let dir = Some(osm_render::direct::stable_songs(&install)).filter(|d| d.is_dir())?;
    let db = std::fs::read(install.join("osu!.db"))
        .map_err(|e| e.to_string())
        .and_then(|b| osm_db::parse_osu_db(&b).map_err(|e| e.to_string()));
    let ratings = db.as_ref().map_or_else(
        |e| {
            eprintln!("osmium: osu!(stable)'s osu!.db: {e}");
            Default::default()
        },
        osm_render::extras::source_ratings::from_osu_db,
    );
    Some((dir, ratings))
}

/// lazer's library as a Songs folder: `Data/lazer-songs`, each set a folder of links to lazer's own files (`mirror_lazer`; nothing of
/// lazer's is written), with the star ratings of lazer's database. None without a lazer install.
fn lazer_dir(inst: &Path) -> Option<(PathBuf, osm_render::extras::source_ratings::Ratings)> {
    let data = osm_db::lazer::find_data_dir()?;
    let dir = inst.join("Data").join("lazer-songs");
    match osm_render::direct::mirror_lazer(&data, &dir) {
        Ok((added, failed)) => {
            if added + failed > 0 {
                eprintln!("osmium: linked {added} osu!(lazer) beatmap sets ({failed} couldn't be)")
            }
        }
        Err(e) => {
            eprintln!("osmium: osu!(lazer)'s beatmaps: {e}");
            return None;
        }
    }
    let ratings = std::fs::read(data.join("client.realm"))
        .map_err(|e| e.to_string())
        .and_then(osm_db::lazer::read_difficulties);
    let ratings = ratings.map_or_else(
        |e| {
            eprintln!("osmium: osu!(lazer)'s star ratings: {e}");
            Default::default()
        },
        osm_render::extras::source_ratings::from_lazer,
    );
    Some((dir, ratings))
}

/// The sources: (name, cfg `BeatmapSource`, dialog button id).
const SOURCES: [(&str, &str, &str); 3] = [
    ("osmium!", "", "source:osmium"),
    ("osu!(stable)", "stable", "source:stable"),
    ("osu!(lazer)", "lazer", "source:lazer"),
];

/// A folder picked in the system's picker, waiting to be applied (Err: there is no picker).
pub type FolderPick = Option<mpsc::Receiver<Result<Option<PathBuf>, ()>>>;

impl Ctx<'_> {
    /// The button's dialog: the current source, then a button per source, "Custom folder..." and "Cancel".
    /// (`o`: the Options panel, borrowed by the caller)
    pub(crate) fn beatmap_source_dialog(&self, o: &super::super::Options) {
        use osm_render::dialog::{Dialog, GRAY, YELLOW_GREEN};
        let custom = o
            .cfg
            .str("BeatmapDirectory")
            .filter(|d| !d.is_empty() && *d != "Songs");
        let now = match o.cfg.str("BeatmapSource").unwrap_or("") {
            "" => custom.map_or("osmium!'s Songs folder".to_string(), |d| format!("'{d}'")),
            s => SOURCES
                .iter()
                .find(|x| x.1 == s)
                .map_or(s, |x| x.0)
                .to_string(),
        };
        let mut d = Dialog::new(format!("Song select shows beatmaps from {now}.\nSelect where they should come from. osmium! will restart to load them."));
        for (name, _, id) in SOURCES {
            d = d.opt(name, YELLOW_GREEN, Some(id))
        }
        self.dialogs.borrow_mut().show(
            d.opt("Custom folder...", YELLOW_GREEN, Some("source:folder"))
                .opt(o.l("General_Cancel"), GRAY, None),
        );
    }

    /// A dialog pick ("source:..."): saves the source and restarts the game when it changed; "Custom folder..." opens the system's
    /// folder picker first (on its own thread; `poll_beatmap_source` takes its answer).
    pub(crate) fn beatmap_source_picked(&self, pick: &str) {
        if pick == "source:folder" {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(super::super::platform::pick_folder(
                    "Select a beatmap folder",
                ));
            });
            *self.source_pick.borrow_mut() = Some(rx);
            return;
        }
        if let Some(&(_, key, _)) = SOURCES.iter().find(|s| s.2 == pick) {
            self.set_beatmap_source(key, None)
        }
    }

    /// The folder picker's answer, once there is one.
    pub(crate) fn poll_beatmap_source(&self, now: f64, h: f32) {
        let got = self
            .source_pick
            .borrow()
            .as_ref()
            .and_then(|rx| rx.try_recv().ok());
        let Some(got) = got else { return };
        *self.source_pick.borrow_mut() = None;
        match got {
            Ok(Some(dir)) => self.set_beatmap_source("", Some(dir)),
            Ok(None) => {}
            Err(()) => self.notes.borrow_mut().show(
                "No folder picker found. Please install zenity or kdialog to select a folder.",
                [255, 0, 0],
                4000.0,
                None,
                now,
                h,
            ),
        }
    }

    /// `source` ("" / "stable" / "lazer") and, for "", the folder (None: osmium's own Songs). The game restarts when either changed.
    fn set_beatmap_source(&self, source: &str, folder: Option<PathBuf>) {
        let mut o = self.opts.borrow_mut();
        let dir = folder.map_or("Songs".to_string(), |d| d.to_string_lossy().into_owned());
        let dir = if source.is_empty() {
            dir
        } else {
            o.cfg.str("BeatmapDirectory").unwrap_or("Songs").to_string()
        };
        let changed = o.cfg.str("BeatmapSource").unwrap_or("") != source
            || o.cfg.str("BeatmapDirectory").unwrap_or("Songs") != dir;
        o.cfg.set("BeatmapSource", source.into());
        o.cfg.set("BeatmapDirectory", dir);
        drop(o);
        if changed && !self.restart.replace(true) && self.screen.get() != super::super::Screen::Menu
        {
            self.start_exit()
        }
    }
}
