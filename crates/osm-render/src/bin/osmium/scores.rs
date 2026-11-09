//! Local scores (stable's `ScoreManager`): a passed play goes into scores.db with its replay in `Data/r/<map md5>-<date>.osr`, and
//! can be exported to `Replays/`.
use osm_db::{Frame, Inserted, Score};
use std::path::{Path, PathBuf};

/// .NET ticks (100 ns since 0001-01-01) of the Unix epoch, and of the Windows file time epoch (1601-01-01).
const UNIX_TICKS: i64 = 621_355_968_000_000_000;
const FILETIME_TICKS: i64 = 504_911_232_000_000_000;

/// Now as .NET ticks (UTC).
pub fn now_ticks() -> i64 {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    UNIX_TICKS + d.as_secs() as i64 * 10_000_000 + d.subsec_nanos() as i64 / 100
}

/// (year, month, day, hour, minute, second) of UTC ticks.
fn civil(ticks: i64) -> (i64, i64, i64, i64, i64, i64) {
    let t = (ticks - UNIX_TICKS).div_euclid(10_000_000);
    let (days, secs) = (t.div_euclid(86400), t.rem_euclid(86400));
    // civil-from-days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m, d, secs / 3600, secs / 60 % 60, secs % 60)
}

/// A finished play as stable's score keeps it.
#[derive(Clone)]
pub struct Play {
    /// 0 osu!, 3 mania
    pub mode: u8, pub map_md5: String, pub player: String,
    pub n300: i32, pub n100: i32, pub n50: i32, pub geki: i32, pub katu: i32, pub miss: i32,
    pub score: i32, pub max_combo: i32, pub perfect: bool, pub mods: i32,
    /// "XH", "X", "SH", "S", "A".."D"
    pub grade: &'static str,
    /// the play's end (UTC ticks)
    pub ticks: i64,
    /// HP samples (song ms, HP 0..1), the replay frames and the random seed
    pub hp: Vec<(f32, f32)>, pub frames: Vec<Frame>, pub seed: i32,
}

impl Play {
    /// stable's `LocalScoreChecksum`: MD5 of max combo, "osu", player, map MD5, score, grade and the date as en-US prints it.
    fn checksum(&self) -> String {
        let (y, mo, d, h, mi, s) = civil(self.ticks);
        let date = format!("{mo}/{d}/{y} {}:{mi:02}:{s:02} {}", (h + 11) % 12 + 1, if h < 12 { "AM" } else { "PM" });
        osm_render::bancho::md5_hex(format!("{}osu{}{}{}{}{date}", self.max_combo, self.player, self.map_md5, self.score, self.grade).as_bytes())
    }

    /// stable's HP graph string: the first and last samples and one every 2 s between, "time|hp," rounded to 2 decimals.
    fn graph(&self) -> String {
        let mut out = String::new();
        let mut last = 0.0;
        for (i, &(t, hp)) in self.hp.iter().enumerate() {
            if t - last > 2000.0 || i == 0 || i + 1 == self.hp.len() {
                last = t;
                let r = |v: f32| { let s = format!("{:.2}", (v as f64 * 100.0).round() / 100.0); s.trim_end_matches('0').trim_end_matches('.').to_string() };
                out += &format!("{}|{},", r(t), r(hp));
            }
        }
        out
    }

    /// The whole score: the .osr file's contents (scores.db keeps it without replay data and graph).
    fn score(&self) -> Score {
        let n = |v: i32| v.clamp(0, u16::MAX as i32) as u16 as i16;
        Score { mode: self.mode, version: osm_assets::local::game_build(), beatmap_md5: self.map_md5.clone(), player: self.player.clone(), replay_md5: self.checksum(),
            n300: n(self.n300), n100: n(self.n100), n50: n(self.n50), geki: n(self.geki), katu: n(self.katu), miss: n(self.miss),
            score: self.score, max_combo: n(self.max_combo), perfect: self.perfect, mods: self.mods, timestamp_ticks: self.ticks,
            replay_data: osm_db::compress_replay(&self.frames, self.seed), hp_graph: self.graph(), ..Default::default() }
    }
}

/// Where a local score's replay lives: `Data/r/<map md5>-<date as a Windows file time>.osr`.
pub fn replay_path(inst: &Path, map_md5: &str, ticks: i64) -> PathBuf { inst.join("Data").join("r").join(format!("{map_md5}-{}.osr", ticks - FILETIME_TICKS)) }

/// stable's `InsertScore` (with the replay saved): the replay file, then scores.db. The local rank, or None when 250 better scores
/// of the map and mode are kept already.
pub fn save_local(inst: &Path, play: &Play) -> std::io::Result<Option<i32>> {
    let score = play.score();
    let db_path = inst.join("scores.db");
    let db = std::fs::read(&db_path).unwrap_or_default();
    let (db, rank, purged) = match osm_db::insert_score(&db, osm_assets::local::game_build(), &score)? {
        Inserted::Added { db, rank, purged } => (db, rank, purged),
        Inserted::Exists(rank) => return Ok(Some(rank)),
        Inserted::TooLow => return Ok(None),
    };
    let rp = replay_path(inst, &play.map_md5, play.ticks);
    if let Some(dir) = rp.parent() { std::fs::create_dir_all(dir)? }
    std::fs::write(&rp, osm_db::write_score(&score))?;
    // the score pushed out takes its replay (and ghost) along
    if let Some(t) = purged { let p = replay_path(inst, &play.map_md5, t); let _ = std::fs::remove_file(&p); let _ = std::fs::remove_file(p.with_extension("osg")); }
    let tmp = db_path.with_extension("db.tmp");
    std::fs::write(&tmp, db)?;
    std::fs::rename(&tmp, &db_path)?;
    Ok(Some(rank))
}

/// stable's user export: `Replays/<player> - <map title> (<UTC date>) <mode>.osr` (", -1", "-2"... when taken), characters Windows
/// file names can't hold removed.
pub fn export(inst: &Path, play: &Play, display_title: &str) -> std::io::Result<PathBuf> {
    export_bytes(inst, &osm_db::write_score(&play.score()), &play.player, display_title, play.ticks, play.mode)
}

/// `export` of a replay file's bytes.
pub fn export_bytes(inst: &Path, osr: &[u8], player: &str, display_title: &str, ticks: i64, mode: u8) -> std::io::Result<PathBuf> {
    let dir = inst.join("Replays");
    std::fs::create_dir_all(&dir)?;
    let (y, mo, d, ..) = civil(ticks);
    let mode = ["Osu", "Taiko", "CatchTheBeat", "OsuMania"][mode.min(3) as usize];
    let strip = |s: String| s.chars().filter(|c| !matches!(c, '"' | '<' | '>' | '|' | ':' | '*' | '?' | '\\' | '/') && (*c as u32) >= 32).collect::<String>();
    let mut n = 0;
    let path = loop {
        let mut name = format!("{player} - {display_title} ({y:04}-{mo:02}-{d:02}) {mode}");
        if n > 0 { name += &format!("-{n}") }
        let p = dir.join(strip(name + ".osr"));
        if !p.exists() { break p }
        n += 1;
    };
    std::fs::write(&path, osr)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play() -> Play {
        Play { mode: 0, map_md5: "abc".into(), player: "me".into(), n300: 10, n100: 1, n50: 0, geki: 2, katu: 1, miss: 0, score: 12345, max_combo: 20, perfect: false, mods: 8,
            grade: "A", ticks: UNIX_TICKS + 1_700_000_000 * 10_000_000, hp: vec![(0.0, 1.0), (500.0, 0.954), (3000.0, 0.5), (3100.0, 0.25)],
            frames: vec![Frame { time: 0, x: 1.0, y: 2.0, buttons: 0 }, Frame { time: 16, x: 3.5, y: 4.0, buttons: 5 }], seed: 7 }
    }

    #[test]
    fn dates_and_graph() {
        // 2023-11-14 22:13:20 UTC
        assert_eq!(civil(play().ticks), (2023, 11, 14, 22, 13, 20));
        assert_eq!(play().graph(), "0|1,3000|0.5,3100|0.25,");
        assert_eq!(replay_path(Path::new("i"), "abc", FILETIME_TICKS + 5), Path::new("i/Data/r/abc-5.osr"));
    }

    #[test]
    fn saves_score_and_replay() {
        let dir = std::env::temp_dir().join(format!("osm-scores-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = play();
        assert_eq!(save_local(&dir, &p).unwrap(), Some(1));
        let better = Play { score: 20000, ticks: p.ticks + 1, ..play() };
        assert_eq!(save_local(&dir, &better).unwrap(), Some(1));
        let (_, maps) = osm_db::parse_scores(&std::fs::read(dir.join("scores.db")).unwrap()).unwrap();
        assert_eq!(maps[0].1.iter().map(|s| s.score).collect::<Vec<_>>(), [20000, 12345]);
        // the db keeps no replay; the .osr has it and the graph
        assert!(maps[0].1[1].replay_data.is_empty() && maps[0].1[1].hp_graph.is_empty());
        let r = osm_db::parse_osr(&std::fs::read(replay_path(&dir, "abc", p.ticks)).unwrap()).unwrap();
        assert_eq!((r.seed, r.frames.len(), r.score.score, r.score.hp_graph.as_str()), (7, 2, 12345, "0|1,3000|0.5,3100|0.25,"));
        let a = export(&dir, &p, "A - B [C]").unwrap();
        let b = export(&dir, &p, "A - B [C]").unwrap();
        assert_eq!((a.file_name().unwrap().to_str().unwrap(), b.file_name().unwrap().to_str().unwrap()), ("me - A - B [C] (2023-11-14) Osu.osr", "me - A - B [C] (2023-11-14) Osu-1.osr"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
