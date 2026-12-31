//! osmium's beatmap source (game binary, `beatmap_source`): with osu!(stable)'s or osu!(lazer)'s beatmaps listed, their star ratings come
//! from that game's own database (stable's osu!.db: every mode and mod combination it rated; lazer's: the difficulty's own ruleset, no
//! mods) instead of song select's background calculation, which doesn't run then. Its beatmap ids too, for maps whose .osu file has
//! none (files older than v10), so the set's first-uploaded difficulty is known (`source_thumbs`).
use std::{collections::HashMap, sync::OnceLock};

/// What the source's database knows of a difficulty: its ratings per mode (osu!, taiko, catch, mania), (mods, stars) as osu!.db keeps
/// them, and its online beatmap id (0: none).
#[derive(Default)]
pub struct Entry {
    pub stars: [Vec<(i32, f64)>; 4],
    pub beatmap_id: i32,
}

/// Entries by the .osu file's MD5.
pub type Ratings = HashMap<String, Entry>;

static TABLE: OnceLock<Ratings> = OnceLock::new();

/// The source database's ratings for this run (set once at start-up, only for a stable / lazer source).
pub fn set(r: Ratings) {
    let _ = TABLE.set(r);
}

/// Star ratings come from a source database: song select calculates none.
pub fn active() -> bool {
    crate::extras::enabled() && TABLE.get().is_some()
}

/// The source database's entry of the map with this MD5.
pub fn get(md5: &str) -> Option<&'static Entry> {
    TABLE.get().filter(|_| active())?.get(md5)
}

/// lazer's difficulties (`osm_db::lazer::read_difficulties`) in osu!.db's shape: the nomod rating in the difficulty's own ruleset.
pub fn from_lazer(r: HashMap<String, (i64, Option<f64>, i64)>) -> Ratings {
    r.into_iter()
        .map(|(md5, (mode, stars, id))| {
            let mut e = Entry {
                beatmap_id: i32::try_from(id).unwrap_or(0).max(0),
                ..Default::default()
            };
            if let (Some(s), Some(slot)) = (
                stars,
                usize::try_from(mode).ok().and_then(|m| e.stars.get_mut(m)),
            ) {
                *slot = vec![(0, s)]
            }
            (md5, e)
        })
        .collect()
}

/// stable's osu!.db entries, by MD5.
pub fn from_osu_db(db: &osm_db::OsuDb) -> Ratings {
    db.beatmaps
        .iter()
        .filter(|e| !e.md5.is_empty())
        .map(|e| {
            (
                e.md5.clone(),
                Entry {
                    stars: e.star_ratings.clone(),
                    beatmap_id: e.beatmap_id.max(0),
                },
            )
        })
        .collect()
}
