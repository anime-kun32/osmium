//! Local scores (stable's `ScoreManager`): a passed play goes into scores.db with its replay in `Data/r/<map md5>-<date>.osr`, and
//! can be exported to `Replays/`.
use osm_db::{Frame, Inserted, Score, ScoreFrame};
use std::path::{Path, PathBuf};

/// .NET ticks (100 ns since 0001-01-01) of the Unix epoch, and of the Windows file time epoch (1601-01-01).
const UNIX_TICKS: i64 = 621_355_968_000_000_000;
const FILETIME_TICKS: i64 = 504_911_232_000_000_000;

/// Now as .NET ticks (UTC).
pub fn now_ticks() -> i64 {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    UNIX_TICKS + d.as_secs() as i64 * 10_000_000 + d.subsec_nanos() as i64 / 100
}

/// .NET ticks of 2051-01-01: a date from then on has a year past 2050.
const TICKS_2051: i64 = 646_917_408_000_000_000;
const TICKS_PER_DAY: i64 = 864_000_000_000;

/// stable's checks on an opened replay file (`ReadReplayFromFile`): unreadable, or dated 1825 days or more ahead: corrupt (None). A
/// missing date (or one past 2050) is taken from the path's `-<file time>` (the second '-'-separated piece of the whole path, ".osr"
/// removed); still past 2050: the file is deleted and it is corrupt.
pub fn read_replay_file(path: &Path) -> Option<Score> {
    let mut s = osm_db::parse_osr(&std::fs::read(path).ok()?).ok()?.score;
    if s.timestamp_ticks >= now_ticks() + 1825 * TICKS_PER_DAY {
        return None;
    }
    if s.timestamp_ticks >= TICKS_2051 || s.timestamp_ticks == 0 {
        if let Some(t) = name_date(&path.to_string_lossy()) {
            s.timestamp_ticks = t
        }
    }
    if s.timestamp_ticks >= TICKS_2051 {
        let _ = std::fs::remove_file(path);
        return None;
    }
    Some(s)
}

/// The date (ticks) in a replay path's second '-' piece, as stable reads it there.
fn name_date(path: &str) -> Option<i64> {
    let ft = path
        .split('-')
        .nth(1)?
        .replace(".osr", "")
        .trim()
        .parse::<i64>()
        .ok()?;
    // shortcut: a file time out of DateTime's range throws in stable (uncaught there); here the date is left as it was
    (0..=3_155_378_975_999_999_999 - FILETIME_TICKS)
        .contains(&ft)
        .then_some(ft + FILETIME_TICKS)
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
    (
        yoe + era * 400 + (m <= 2) as i64,
        m,
        d,
        secs / 3600,
        secs / 60 % 60,
        secs % 60,
    )
}

/// A finished play as stable's score keeps it.
#[derive(Clone)]
pub struct Play {
    /// 0 osu!, 3 mania
    pub mode: u8,
    pub map_md5: String,
    pub player: String,
    pub n300: i32,
    pub n100: i32,
    pub n50: i32,
    pub geki: i32,
    pub katu: i32,
    pub miss: i32,
    pub score: i32,
    pub max_combo: i32,
    pub perfect: bool,
    pub mods: i32,
    /// "XH", "X", "SH", "S", "A".."D"
    pub grade: &'static str,
    /// the play's end (UTC ticks)
    pub ticks: i64,
    /// HP samples (song ms, HP 0..1), the replay frames, the random seed and the score frames (the ghost)
    pub hp: Vec<(f32, f32)>,
    pub frames: Vec<Frame>,
    pub seed: i32,
    pub ghosts: Vec<ScoreFrame>,
    /// the server's id for it (0: none)
    pub online_id: i64,
    /// a Lazer mod play's statistics for its replay
    pub lazer_score: Option<osm_db::LazerScoreInfo>,
    /// osmium's custom DT / NC / HT speed it was played at (None: stable's)
    pub speed: Option<f64>,
    /// Target Practice: the hits' accuracies summed (kept with the score)
    pub target: Option<f32>,
    /// osmium's add-on mods it ran with, as lazer mod JSON (`addons::RecordedMod::json`): they make its .osr a lazer replay
    pub addon_mods: Vec<String>,
}

/// stable's play recorder: replay frames (`Player.UpdateReplay`: one on every 60 Hz tick of the game clock and on every update with
/// new buttons, a combo change or a score change) and score frames (`OnScoreChanged`: one per update whose score, miss count or
/// failed state changed, later than the last).
#[derive(Default)]
pub struct Recorder {
    pub frames: Vec<Frame>,
    pub ghosts: Vec<ScoreFrame>,
    /// buttons and combo of the last update, (score, misses, failed) last update, the best combo
    buttons: i32,
    combo: i32,
    state: (i32, i32, bool),
    max_combo: i32,
}

impl Recorder {
    /// One update at audio time `t` (`sixty`: the update's 60 Hz flag, `SixtyClock`): the frame's position (osu!) or (key value, scroll speed) (mania) and
    /// buttons, the latest judgement and whether the play failed.
    /// `v2`: ScoreV2's portions so far. Returns whether the update's frame carries important data (stable's
    /// `frameContainsImportantData`).
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        sixty: bool,
        t: i32,
        (x, y): (f32, f32),
        buttons: i32,
        last: Option<&osm_beatmap::judge::Event>,
        failed: bool,
        v2: Option<(f64, f64)>,
    ) -> bool {
        // after the fail nothing more is recorded
        if self.state.2 {
            return false;
        }
        let (score, combo, miss) = last.map_or((0, 0, 0), |e| (e.score, e.combo, e.miss));
        self.max_combo = self.max_combo.max(combo);
        let changed = (score, miss, failed) != self.state;
        if changed {
            self.state = (score, miss, failed);
            if self.ghosts.last().is_none_or(|g| t > g.time) {
                let n = |v: i32| v.clamp(0, u16::MAX as i32) as u16;
                self.ghosts.push(last.map_or(
                    ScoreFrame {
                        time: t,
                        pass: !failed,
                        v2,
                        ..Default::default()
                    },
                    |e| ScoreFrame {
                        time: t,
                        n300: n(e.n300),
                        n100: n(e.n100),
                        n50: n(e.n50),
                        geki: n(e.geki),
                        katu: n(e.katu),
                        miss: n(e.miss),
                        score: e.score,
                        max_combo: n(self.max_combo),
                        combo: n(e.combo),
                        perfect: false,
                        hp: e.hp.clamp(0.0, 255.0) as u8,
                        pass: !failed,
                        v2,
                        tag: 0,
                    },
                ));
            }
        }
        if failed {
            return changed;
        }
        let important = changed || buttons != self.buttons || combo != self.combo;
        (self.buttons, self.combo) = (buttons, combo);
        if sixty || important {
            self.frames.push(Frame {
                time: t,
                x,
                y,
                buttons,
            })
        }
        important
    }

    /// Taiko's instant-release frame (stable's replay writer with instantly released buttons): when the held buttons are the last update's
    /// but some were pressed anew (through another input), a frame 1 ms earlier without those (stable's check of the first left button
    /// also takes Right1 off). Call before `update`.
    pub fn instant(&mut self, t: i32, (x, y): (f32, f32), buttons: i32, new: i32) {
        if self.state.2 || buttons != self.buttons || new == 0 {
            return;
        }
        let mut b = buttons;
        if new & 1 != 0 {
            b &= !1
        }
        if new & 4 != 0 {
            b &= !4
        }
        if new & 1 != 0 {
            b &= !2
        }
        if new & 8 != 0 {
            b &= !8
        }
        if b != buttons {
            self.frames.push(Frame {
                time: t - 1,
                x,
                y,
                buttons: b,
            })
        }
    }

    /// A frame the ruleset found important outside `update`'s rules (catch: the move keys changed); not after the fail.
    pub fn force(&mut self, t: i32, (x, y): (f32, f32), buttons: i32) {
        if !self.state.2 {
            self.frames.push(Frame {
                time: t,
                x,
                y,
                buttons,
            })
        }
    }

    /// The failing frame (osu!): no buttons, 5 ms on.
    pub fn fail(&mut self, t: i32, (x, y): (f32, f32)) {
        self.frames.push(Frame {
            time: t + 5,
            x,
            y,
            buttons: 0,
        })
    }

    /// The replay as saved: stable's two leading frames at (256, −500) (time 0 and the skip point − 1, or −1 without a skip), then
    /// the recorded ones.
    pub fn replay(&self, skip_boundary: i32) -> Vec<Frame> {
        [
            Frame {
                time: 0,
                x: 256.0,
                y: -500.0,
                buttons: 0,
            },
            Frame {
                time: skip_boundary - 1,
                x: 256.0,
                y: -500.0,
                buttons: 0,
            },
        ]
        .into_iter()
        .chain(self.frames.iter().cloned())
        .collect()
    }
}

/// A mania frame's x: one bit per held column (`InputManager.ManiaKeyValue`); with the special column on the right each column takes
/// its right neighbour's bit and the last one bit 0.
pub fn mania_key_value(keys: i32, columns: usize, special_right: bool) -> i32 {
    if !special_right {
        return keys;
    }
    (0..columns)
        .filter(|&c| keys & 1 << c != 0)
        .fold(0, |v, c| {
            v | if c + 1 == columns { 1 } else { 1 << (c + 1) }
        })
}

/// `mania_key_value` undone: the held columns of a frame's x.
pub fn mania_keys(value: i32, columns: usize, special_right: bool) -> i32 {
    if !special_right {
        return value;
    }
    (0..columns)
        .filter(|&c| value & if c + 1 == columns { 1 } else { 1 << (c + 1) } != 0)
        .fold(0, |v, c| v | 1 << c)
}

impl Play {
    /// stable's `LocalScoreChecksum`: MD5 of max combo, "osu", player, map MD5, score, grade and the date as en-US prints it.
    fn checksum(&self) -> String {
        let (y, mo, d, h, mi, s) = civil(self.ticks);
        let date = format!(
            "{mo}/{d}/{y} {}:{mi:02}:{s:02} {}",
            (h + 11) % 12 + 1,
            if h < 12 { "AM" } else { "PM" }
        );
        osm_render::bancho::md5_hex(
            format!(
                "{}osu{}{}{}{}{date}",
                self.max_combo, self.player, self.map_md5, self.score, self.grade
            )
            .as_bytes(),
        )
    }

    /// stable's HP graph string: the first and last samples and one every 2 s between, "time|hp," rounded to 2 decimals.
    fn graph(&self) -> String {
        let mut out = String::new();
        let mut last = 0.0;
        for (i, &(t, hp)) in self.hp.iter().enumerate() {
            if t - last > 2000.0 || i == 0 || i + 1 == self.hp.len() {
                last = t;
                let r = |v: f32| {
                    let s = format!("{:.2}", (v as f64 * 100.0).round() / 100.0);
                    s.trim_end_matches('0').trim_end_matches('.').to_string()
                };
                out += &format!("{}|{},", r(t), r(hp));
            }
        }
        out
    }

    /// The play as an online submission: passed or not, `exited` when the player quit, the fail time (song ms), the play's length
    /// (wall ms), the visual settings line and the .osb's MD5. Only a pass sends its replay.
    pub fn submission(
        &self,
        passed: bool,
        exited: bool,
        fail_time: i32,
        play_time: i32,
        visual: String,
        storyboard_md5: String,
    ) -> osm_render::submit::Submission {
        let (y, mo, d, h, mi, s) = civil(self.ticks);
        let score = osm_render::submit::Score {
            map_md5: self.map_md5.clone(),
            player: self.player.clone(),
            n300: self.n300,
            n100: self.n100,
            n50: self.n50,
            geki: self.geki,
            katu: self.katu,
            miss: self.miss,
            score: self.score,
            max_combo: self.max_combo,
            perfect: self.perfect,
            grade: self.grade.to_string(),
            mods: self.mods,
            passed,
            mode: self.mode,
            date: format!("{:02}{mo:02}{d:02}{h:02}{mi:02}{s:02}", y % 100),
        };
        let replay = if passed {
            osm_db::compress_replay(&self.frames, self.seed)
        } else {
            vec![]
        };
        osm_render::submit::Submission {
            score,
            replay,
            exited,
            fail_time,
            play_time,
            visual,
            storyboard_md5,
        }
    }

    /// The .osr file's bytes.
    pub fn osr(&self) -> Vec<u8> {
        osm_db::write_score(&self.score())
    }

    /// The whole score: the .osr file's contents (scores.db keeps it without replay data and graph).
    fn score(&self) -> Score {
        let n = |v: i32| v.clamp(0, u16::MAX as i32) as u16 as i16;
        Score {
            mode: self.mode,
            version: osm_assets::local::game_build(),
            beatmap_md5: self.map_md5.clone(),
            player: self.player.clone(),
            replay_md5: self.checksum(),
            n300: n(self.n300),
            n100: n(self.n100),
            n50: n(self.n50),
            geki: n(self.geki),
            katu: n(self.katu),
            miss: n(self.miss),
            score: self.score,
            max_combo: n(self.max_combo),
            perfect: self.perfect,
            mods: self.mods,
            timestamp_ticks: self.ticks,
            replay_data: osm_db::compress_replay(&self.frames, self.seed),
            hp_graph: self.graph(),
            online_id: self.online_id,
            speed: self.speed,
            target_practice_acc: self.target.map(f64::from),
            extra_mods: self.addon_mods.clone(),
            lazer_score: self.lazer_score.clone(),
            ..Default::default()
        }
    }
}

/// Where a local score's replay lives: `Data/r/<map md5>-<date as a Windows file time>.osr`.
pub fn replay_path(inst: &Path, map_md5: &str, ticks: i64) -> PathBuf {
    inst.join("Data")
        .join("r")
        .join(format!("{map_md5}-{}.osr", ticks - FILETIME_TICKS))
}

/// stable's `InsertScore` (with the replay saved): the replay file, then scores.db. The local rank, or None when 250 better scores
/// of the map and mode are kept already.
pub fn save_local(inst: &Path, play: &Play) -> std::io::Result<Option<i32>> {
    save_score(inst, &play.score(), &play.ghosts)
}

/// `save_local` for any score (an opened .osr: no ghost frames).
pub fn save_score(
    inst: &Path,
    score: &Score,
    ghosts: &[osm_db::ScoreFrame],
) -> std::io::Result<Option<i32>> {
    let db_path = inst.join("scores.db");
    let db = std::fs::read(&db_path).unwrap_or_default();
    let (db, rank, purged) =
        match osm_db::insert_score(&db, osm_assets::local::game_build(), score)? {
            Inserted::Added { db, rank, purged } => (db, rank, purged),
            Inserted::Exists(rank) => return Ok(Some(rank)),
            Inserted::TooLow => return Ok(None),
        };
    let rp = replay_path(inst, &score.beatmap_md5, score.timestamp_ticks);
    if let Some(dir) = rp.parent() {
        std::fs::create_dir_all(dir)?
    }
    std::fs::write(&rp, osm_db::write_score(score))?;
    // the score pushed out takes its replay (and ghost) along
    // the ghost (score frames) next to it
    if !ghosts.is_empty() {
        std::fs::write(
            rp.with_extension("osg"),
            osm_db::write_ghosts(osm_assets::local::game_build(), ghosts),
        )?
    }
    if let Some(t) = purged {
        let p = replay_path(inst, &score.beatmap_md5, t);
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(p.with_extension("osg"));
    }
    let tmp = db_path.with_extension("db.tmp");
    std::fs::write(&tmp, db)?;
    std::fs::rename(&tmp, &db_path)?;
    Ok(Some(rank))
}

/// stable's user export: `Replays/<player> - <map title> (<UTC date>) <mode>.osr` (", -1", "-2"... when taken), characters Windows
/// file names can't hold removed.
pub fn export(inst: &Path, play: &Play, display_title: &str) -> std::io::Result<PathBuf> {
    export_bytes(
        inst,
        &osm_db::write_score(&play.score()),
        &play.player,
        display_title,
        play.ticks,
        play.mode,
    )
}

/// `export` of a replay file's bytes.
pub fn export_bytes(
    inst: &Path,
    osr: &[u8],
    player: &str,
    display_title: &str,
    ticks: i64,
    mode: u8,
) -> std::io::Result<PathBuf> {
    let dir = inst.join("Replays");
    std::fs::create_dir_all(&dir)?;
    let (y, mo, d, ..) = civil(ticks);
    let mode = ["Osu", "Taiko", "CatchTheBeat", "OsuMania"][mode.min(3) as usize];
    let strip = |s: String| {
        s.chars()
            .filter(|c| {
                !matches!(c, '"' | '<' | '>' | '|' | ':' | '*' | '?' | '\\' | '/')
                    && (*c as u32) >= 32
            })
            .collect::<String>()
    };
    let mut n = 0;
    let path = loop {
        let mut name = format!("{player} - {display_title} ({y:04}-{mo:02}-{d:02}) {mode}");
        if n > 0 {
            name += &format!("-{n}")
        }
        let p = dir.join(strip(name + ".osr"));
        if !p.exists() {
            break p;
        }
        n += 1;
    };
    std::fs::write(&path, osr)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play() -> Play {
        Play {
            lazer_score: None,
            mode: 0,
            map_md5: "abc".into(),
            player: "me".into(),
            n300: 10,
            n100: 1,
            n50: 0,
            geki: 2,
            katu: 1,
            miss: 0,
            score: 12345,
            max_combo: 20,
            perfect: false,
            mods: 8,
            grade: "A",
            ticks: UNIX_TICKS + 1_700_000_000 * 10_000_000,
            hp: vec![(0.0, 1.0), (500.0, 0.954), (3000.0, 0.5), (3100.0, 0.25)],
            frames: vec![
                Frame {
                    time: 0,
                    x: 1.0,
                    y: 2.0,
                    buttons: 0,
                },
                Frame {
                    time: 16,
                    x: 3.5,
                    y: 4.0,
                    buttons: 5,
                },
            ],
            seed: 7,
            ghosts: vec![ScoreFrame {
                time: 5,
                score: 300,
                pass: true,
                ..Default::default()
            }],
            online_id: 0,
            speed: None,
            target: None,
            addon_mods: vec![],
        }
    }

    #[test]
    fn taiko_repress_writes_a_release_frame() {
        let mut r = Recorder::default();
        r.update(true, 100, (0.0, 9999.0), 1, None, false, None);
        // Left1 still held but pressed anew (another input): a frame 1 ms before without it (and without Right1, stable's slip)
        r.instant(117, (0.0, 9999.0), 3, 1);
        assert!(r.frames.is_empty() || r.frames.last().unwrap().time == 100);
        r.update(false, 116, (0.0, 9999.0), 3, None, false, None);
        r.instant(133, (0.0, 9999.0), 3, 1);
        let f = r.frames.last().unwrap();
        assert_eq!((f.time, f.buttons), (132, 0));
        // nothing new pressed, or the buttons changed: no extra frame
        let n = r.frames.len();
        r.instant(150, (0.0, 9999.0), 3, 0);
        r.instant(150, (0.0, 9999.0), 1, 1);
        assert_eq!(r.frames.len(), n);
    }

    #[test]
    fn recorder_like_stable() {
        let ev = |score, combo| osm_beatmap::judge::Event {
            t: 0,
            obj: 0,
            part: osm_beatmap::judge::Part::Circle,
            code: 0,
            pos: (0.0, 0.0),
            score,
            combo,
            hp: 180.0,
            n300: 1,
            n100: 0,
            n50: 0,
            miss: 0,
            geki: 0,
            katu: 0,
            update: 0,
            aim: None,
        };
        let mut r = Recorder::default();
        let mut clock = osm_beatmap::judge::SixtyClock::default();
        // updates 4 ms apart: a frame on the first and then every 60 Hz tick
        for i in 0..10 {
            r.update(
                clock.tick(i as f64 * 4.0),
                i * 4,
                (1.0, 2.0),
                0,
                None,
                false,
                None,
            );
        }
        assert_eq!(
            r.frames.iter().map(|f| f.time).collect::<Vec<_>>(),
            [0, 20, 36]
        );
        // a press and a hit (score + combo) each add a frame; the hit a score frame
        r.update(clock.tick(41.0), 41, (1.0, 2.0), 5, None, false, None);
        let e = ev(300, 1);
        r.update(clock.tick(43.0), 43, (1.0, 2.0), 5, Some(&e), false, None);
        assert_eq!(
            r.frames
                .iter()
                .rev()
                .take(2)
                .map(|f| f.time)
                .collect::<Vec<_>>(),
            [43, 41]
        );
        assert_eq!(
            (r.ghosts.len(), r.ghosts[0].hp, r.ghosts[0].max_combo),
            (1, 180, 1)
        );
        assert_eq!(
            r.replay(1000)[..2]
                .iter()
                .map(|f| f.time)
                .collect::<Vec<_>>(),
            [0, 999]
        );
        // special style right: column c → bit c + 1, the last → bit 0
        assert_eq!(mania_key_value(0b1001, 4, true), 0b0011);
        assert_eq!(mania_keys(0b0011, 4, true), 0b1001);
    }

    #[test]
    fn dates_and_graph() {
        // 2023-11-14 22:13:20 UTC
        assert_eq!(civil(play().ticks), (2023, 11, 14, 22, 13, 20));
        assert_eq!(play().graph(), "0|1,3000|0.5,3100|0.25,");
        assert_eq!(
            replay_path(Path::new("i"), "abc", FILETIME_TICKS + 5),
            Path::new("i/Data/r/abc-5.osr")
        );
        assert_eq!(civil(TICKS_2051).0, 2051);
        assert_eq!(civil(TICKS_2051 - 1).0, 2050);
        assert_eq!(name_date("/r/abc-5.osr"), Some(FILETIME_TICKS + 5));
        // the second piece of the whole path, whatever folder it is in
        assert_eq!(name_date("/my-replays/abc-5.osr"), None);
        assert_eq!(name_date("/r/abc.osr"), None);
    }

    #[test]
    fn saves_score_and_replay() {
        let dir = std::env::temp_dir().join(format!("osm-scores-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = play();
        assert_eq!(save_local(&dir, &p).unwrap(), Some(1));
        let better = Play {
            score: 20000,
            ticks: p.ticks + 1,
            ..play()
        };
        assert_eq!(save_local(&dir, &better).unwrap(), Some(1));
        let (_, maps) =
            osm_db::parse_scores(&std::fs::read(dir.join("scores.db")).unwrap()).unwrap();
        assert_eq!(
            maps[0].1.iter().map(|s| s.score).collect::<Vec<_>>(),
            [20000, 12345]
        );
        // the db keeps no replay; the .osr has it and the graph
        assert!(maps[0].1[1].replay_data.is_empty() && maps[0].1[1].hp_graph.is_empty());
        let r =
            osm_db::parse_osr(&std::fs::read(replay_path(&dir, "abc", p.ticks)).unwrap()).unwrap();
        assert!(replay_path(&dir, "abc", p.ticks)
            .with_extension("osg")
            .exists());
        assert_eq!(
            (
                r.seed,
                r.frames.len(),
                r.score.score,
                r.score.hp_graph.as_str()
            ),
            (7, 2, 12345, "0|1,3000|0.5,3100|0.25,")
        );
        let a = export(&dir, &p, "A - B [C]").unwrap();
        let b = export(&dir, &p, "A - B [C]").unwrap();
        assert_eq!(
            (
                a.file_name().unwrap().to_str().unwrap(),
                b.file_name().unwrap().to_str().unwrap()
            ),
            (
                "me - A - B [C] (2023-11-14) Osu.osr",
                "me - A - B [C] (2023-11-14) Osu-1.osr"
            )
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
