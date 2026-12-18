//! osmium's beatmap source (game binary, `beatmap_source`): with osu!(stable)'s or osu!(lazer)'s beatmaps listed, their star ratings come
//! from that game's own database (stable's osu!.db: every mode and mod combination it rated; lazer's: the difficulty's own ruleset, no
//! mods) instead of song select's background calculation, which doesn't run then.
use std::{collections::HashMap, sync::OnceLock};

/// Ratings by the .osu file's MD5: per mode (osu!, taiko, catch, mania), (mods, stars) as osu!.db keeps them.
pub type Ratings = HashMap<String, [Vec<(i32, f64)>; 4]>;

static TABLE: OnceLock<Ratings> = OnceLock::new();

/// The source database's ratings for this run (set once at start-up, only for a stable / lazer source).
pub fn set(r: Ratings) { let _ = TABLE.set(r); }

/// Star ratings come from a source database: song select calculates none.
pub fn active() -> bool { crate::extras::enabled() && TABLE.get().is_some() }

/// The source database's ratings of the map with this MD5.
pub fn get(md5: &str) -> Option<&'static [Vec<(i32, f64)>; 4]> { TABLE.get().filter(|_| active())?.get(md5) }

/// lazer's ratings (`osm_db::lazer::read_ratings`) in osu!.db's shape: the nomod rating in the difficulty's own ruleset.
pub fn from_lazer(r: HashMap<String, (i64, f64)>) -> Ratings {
    r.into_iter().filter(|(_, (m, _))| (0..4).contains(m)).map(|(md5, (m, s))| {
        let mut t: [Vec<(i32, f64)>; 4] = Default::default();
        t[m as usize] = vec![(0, s)];
        (md5, t)
    }).collect()
}

/// stable's osu!.db ratings, by MD5.
pub fn from_osu_db(db: &osm_db::OsuDb) -> Ratings { db.beatmaps.iter().filter(|e| !e.md5.is_empty()).map(|e| (e.md5.clone(), e.star_ratings.clone())).collect() }
