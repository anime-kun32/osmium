//! Readers for stable's osu!.db, collection.db and scores.db (all little-endian .NET BinaryWriter output).
//! Layout cross-checked by parsing the shipped osu!.db to the exact last byte (tests/real_db.rs).
use std::io;

pub struct Reader<'a> {
    b: &'a [u8],
    pub pos: usize,
}

type R<T> = io::Result<T>;
pub mod lazer;
pub mod realm;
pub mod replay;

impl<'a> Reader<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Self { b, pos: 0 }
    }
    pub fn remaining(&self) -> usize {
        self.b.len() - self.pos
    }

    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        let s = self.b.get(self.pos..self.pos + n).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("need {n} bytes at {}", self.pos),
            )
        })?;
        self.pos += n;
        Ok(s)
    }
    pub fn bytes(&mut self, n: usize) -> R<&'a [u8]> {
        self.take(n)
    }
    pub fn u8(&mut self) -> R<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn bool(&mut self) -> R<bool> {
        Ok(self.u8()? != 0)
    }
    pub fn i16(&mut self) -> R<i16> {
        Ok(i16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    pub fn i32(&mut self) -> R<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn i64(&mut self) -> R<i64> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    pub fn f32(&mut self) -> R<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn f64(&mut self) -> R<f64> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    /// 0x00 = null/empty, 0x0b = ULEB128 length + UTF-8.
    pub fn string(&mut self) -> R<String> {
        match self.u8()? {
            0 => Ok(String::new()),
            0x0b => {
                let (mut len, mut shift) = (0usize, 0);
                loop {
                    let b = self.u8()?;
                    len |= ((b & 0x7f) as usize) << shift;
                    if b & 0x80 == 0 {
                        break;
                    }
                    shift += 7;
                }
                Ok(String::from_utf8_lossy(self.take(len)?).into_owned())
            }
            t => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("bad string tag {t:#x} at {}", self.pos - 1),
            )),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct TimingPoint {
    pub bpm: f64,
    pub offset: f64,
    pub inherited: bool,
}

#[derive(Debug, Clone, Default)]
pub struct BeatmapEntry {
    pub artist: String,
    pub artist_unicode: String,
    pub title: String,
    pub title_unicode: String,
    pub creator: String,
    pub version: String,
    pub audio_file: String,
    pub md5: String,
    pub osu_file: String,
    pub ranked_status: u8,
    pub circles: i16,
    pub sliders: i16,
    pub spinners: i16,
    pub last_modified: i64,
    pub ar: f32,
    pub cs: f32,
    pub hp: f32,
    pub od: f32,
    pub slider_velocity: f64,
    /// per mode (std, taiko, catch, mania): (mods, stars)
    pub star_ratings: [Vec<(i32, f64)>; 4],
    pub drain_time: i32,
    pub total_time: i32,
    pub preview_time: i32,
    pub timing_points: Vec<TimingPoint>,
    pub beatmap_id: i32,
    pub set_id: i32,
    pub thread_id: i32,
    pub grades: [u8; 4],
    pub local_offset: i16,
    pub stack_leniency: f32,
    pub mode: u8,
    pub source: String,
    pub tags: String,
    pub online_offset: i16,
    pub title_font: String,
    pub unplayed: bool,
    pub last_played: i64,
    pub osz2: bool,
    pub folder: String,
    pub last_checked: i64,
    pub ignore_sound: bool,
    pub ignore_skin: bool,
    pub disable_storyboard: bool,
    pub disable_video: bool,
    pub visual_override: bool,
    pub last_modified2: i32,
    pub mania_scroll_speed: u8,
    /// where it sits in the file: the entry's byte span and the offsets of its unplayed flag and mania scroll speed (`patch_osu_db`)
    pub at: EntryAt,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct EntryAt {
    pub start: usize,
    pub end: usize,
    pub unplayed: usize,
    pub visual: usize,
    pub mania_scroll_speed: usize,
    pub grades: usize,
    pub stars: (usize, usize),
}

/// The osu!.db version stable writes (its build date).
pub const VERSION: i32 = 20260924;
/// Per mode (osu!, taiko, catch, mania): ratings from a database older than this are out of date; stable negates them on load so
/// they are calculated again.
const RATINGS_CURRENT_SINCE: [i32; 4] = [20260630, 20260630, 20260630, 20231214];

#[derive(Debug, Default)]
pub struct OsuDb {
    pub version: i32,
    pub folder_count: i32,
    pub account_unlocked: bool,
    pub unlock_date: i64,
    pub player: String,
    pub beatmaps: Vec<BeatmapEntry>,
    pub permissions: i32,
    /// offset of the entry count (the header ends there)
    pub count_at: usize,
}

/// Star-rating pairs are tagged: 0x08 int, then 0x0d double (older) or 0x0c float (>= 20250108).
fn stars(r: &mut Reader) -> R<Vec<(i32, f64)>> {
    (0..r.i32()?)
        .map(|_| {
            r.u8()?;
            let mods = r.i32()?;
            let v = match r.u8()? {
                0x0c => r.f32()? as f64,
                _ => r.f64()?,
            };
            Ok((mods, v))
        })
        .collect()
}

fn beatmap(r: &mut Reader, version: i32) -> R<BeatmapEntry> {
    let mut e = BeatmapEntry::default();
    e.at.start = r.pos;
    if version < 20191106 {
        r.i32()?;
    } // entry byte size, dropped in later versions
    e.artist = r.string()?;
    e.artist_unicode = r.string()?;
    e.title = r.string()?;
    e.title_unicode = r.string()?;
    e.creator = r.string()?;
    e.version = r.string()?;
    e.audio_file = r.string()?;
    e.md5 = r.string()?;
    e.osu_file = r.string()?;
    e.ranked_status = r.u8()?;
    e.circles = r.i16()?;
    e.sliders = r.i16()?;
    e.spinners = r.i16()?;
    e.last_modified = r.i64()?;
    if version < 20140609 {
        e.ar = r.u8()? as f32;
        e.cs = r.u8()? as f32;
        e.hp = r.u8()? as f32;
        e.od = r.u8()? as f32;
    } else {
        e.ar = r.f32()?;
        e.cs = r.f32()?;
        e.hp = r.f32()?;
        e.od = r.f32()?;
    }
    e.slider_velocity = r.f64()?;
    e.at.stars.0 = r.pos;
    if version >= 20140609 {
        for m in 0..4 {
            e.star_ratings[m] = stars(r)?;
            if version < RATINGS_CURRENT_SINCE[m] {
                for s in &mut e.star_ratings[m] {
                    s.1 = -s.1.abs()
                }
            }
        }
    }
    e.at.stars.1 = r.pos;
    e.drain_time = r.i32()?;
    e.total_time = r.i32()?;
    e.preview_time = r.i32()?;
    for _ in 0..r.i32()? {
        e.timing_points.push(TimingPoint {
            bpm: r.f64()?,
            offset: r.f64()?,
            inherited: !r.bool()?,
        });
    }
    e.beatmap_id = r.i32()?;
    e.set_id = r.i32()?;
    e.thread_id = r.i32()?;
    e.at.grades = r.pos;
    for g in &mut e.grades {
        *g = r.u8()?;
    }
    e.local_offset = r.i16()?;
    e.stack_leniency = r.f32()?;
    e.mode = r.u8()?;
    e.source = r.string()?;
    e.tags = r.string()?;
    e.online_offset = r.i16()?;
    e.title_font = r.string()?;
    e.at.unplayed = r.pos;
    e.unplayed = r.bool()?;
    e.last_played = r.i64()?;
    e.osz2 = r.bool()?;
    e.folder = r.string()?;
    e.last_checked = r.i64()?;
    e.at.visual = r.pos;
    e.ignore_sound = r.bool()?;
    e.ignore_skin = r.bool()?;
    e.disable_storyboard = r.bool()?;
    e.disable_video = r.bool()?;
    e.visual_override = r.bool()?;
    if version < 20140609 {
        r.i16()?;
    }
    e.last_modified2 = r.i32()?;
    e.at.mania_scroll_speed = r.pos;
    e.mania_scroll_speed = r.u8()?;
    e.at.end = r.pos;
    Ok(e)
}

/// The player name in osu!.db's header (the last signed-in user), without reading the maps.
pub fn osu_db_player(b: &[u8]) -> Option<String> {
    let mut r = Reader::new(b);
    r.i32().ok()?;
    r.i32().ok()?;
    r.bool().ok()?;
    r.i64().ok()?;
    r.string().ok()
}

pub fn parse_osu_db(b: &[u8]) -> R<OsuDb> {
    let mut r = Reader::new(b);
    let mut db = OsuDb {
        version: r.i32()?,
        folder_count: r.i32()?,
        account_unlocked: r.bool()?,
        unlock_date: r.i64()?,
        player: r.string()?,
        ..Default::default()
    };
    db.count_at = r.pos;
    for _ in 0..r.i32()? {
        db.beatmaps.push(beatmap(&mut r, db.version)?);
    }
    db.permissions = r.i32()?;
    if r.remaining() != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} trailing bytes", r.remaining()),
        ));
    }
    Ok(db)
}

/// What `patch_osu_db` writes into a kept entry: its unplayed flag, last played date, mania scroll speed, grades (osu!, catch, taiko,
/// mania) and star ratings (osu!, taiko, catch, mania).
/// `visual`: the visual-settings flags (ignore hitsounds, ignore skin, no storyboard, no video, the map has its own settings).
pub struct EntryPatch {
    pub unplayed: bool,
    pub last_played: i64,
    pub visual: [bool; 5],
    pub mania_scroll_speed: u8,
    pub grades: [u8; 4],
    pub star_ratings: [Vec<(i32, f64)>; 4],
    pub online: Option<OnlineInfo>,
}

/// What an online leaderboard reply changes in an entry: ranked status, beatmap and set ids, local offset (reset when the online one
/// changes), online offset and display title string. A changed entry is written whole.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OnlineInfo {
    pub ranked_status: u8,
    pub beatmap_id: i32,
    pub set_id: i32,
    pub local_offset: i16,
    pub online_offset: i16,
    pub title_font: String,
}

/// One entry of the database `patch_osu_db` writes, in order.
pub enum Entry<'a> {
    /// an entry of the file, patched
    Kept(&'a BeatmapEntry, EntryPatch),
    /// a map the file doesn't have yet, written whole
    New(Box<BeatmapEntry>),
}

/// osu!.db as stable saves it: `db`'s header (the bytes of `b`, empty for a new file) with `folder_count`, then `entries`. Kept entries
/// stay byte for byte apart from the patched fields. Files from 20191106 on are written at `VERSION` (ratings as floats), like stable
/// rewrites them; older layouts keep their version and their ratings.
// shortcut: databases older than 20191106 aren't upgraded (and get no ratings or new entries saved); upgrade with a full entry writer for their layout
pub fn patch_osu_db(b: &[u8], db: &OsuDb, entries: &[Entry], folder_count: i32) -> Vec<u8> {
    let current = b.is_empty() || db.version >= 20191106;
    let version = if current { VERSION } else { db.version };
    let float = version >= 20250107;
    let mut out = if b.is_empty() {
        let mut h = vec![];
        h.extend(VERSION.to_le_bytes());
        h.extend(0i32.to_le_bytes());
        h.push(db.account_unlocked as u8);
        h.extend(db.unlock_date.to_le_bytes());
        put_str(&mut h, &db.player);
        h
    } else {
        b[..db.count_at].to_vec()
    };
    out[0..4].copy_from_slice(&version.to_le_bytes());
    out[4..8].copy_from_slice(&folder_count.max(0).to_le_bytes());
    let count_at = out.len();
    out.extend(0i32.to_le_bytes());
    let mut n = 0i32;
    for entry in entries {
        match entry {
            Entry::Kept(e, p)
                if current
                    && p.online.as_ref().is_some_and(|o| {
                        *o != OnlineInfo {
                            ranked_status: e.ranked_status,
                            beatmap_id: e.beatmap_id,
                            set_id: e.set_id,
                            local_offset: e.local_offset,
                            online_offset: e.online_offset,
                            title_font: e.title_font.clone(),
                        }
                    }) =>
            {
                let o = p.online.clone().unwrap_or_default();
                let mut e = (*e).clone();
                (
                    e.unplayed,
                    e.last_played,
                    e.mania_scroll_speed,
                    e.grades,
                    e.star_ratings,
                ) = (
                    p.unplayed,
                    p.last_played,
                    p.mania_scroll_speed,
                    p.grades,
                    p.star_ratings.clone(),
                );
                [
                    e.ignore_sound,
                    e.ignore_skin,
                    e.disable_storyboard,
                    e.disable_video,
                    e.visual_override,
                ] = p.visual;
                (
                    e.ranked_status,
                    e.beatmap_id,
                    e.set_id,
                    e.local_offset,
                    e.online_offset,
                    e.title_font,
                ) = (
                    o.ranked_status,
                    o.beatmap_id,
                    o.set_id,
                    o.local_offset,
                    o.online_offset,
                    o.title_font,
                );
                write_entry(&mut out, &e);
            }
            Entry::Kept(e, p) => {
                if current {
                    out.extend(&b[e.at.start..e.at.stars.0]);
                    for r in &p.star_ratings {
                        put_stars(&mut out, r, float)
                    }
                    out.extend(&b[e.at.stars.1..e.at.end]);
                } else {
                    out.extend(&b[e.at.start..e.at.end])
                }
                // the patched fields all follow the ratings: placed from the entry's end
                let end = out.len();
                let at = |off: usize| end - (e.at.end - off);
                out[at(e.at.unplayed)] = p.unplayed as u8;
                // (the date follows the flag)
                out[at(e.at.unplayed) + 1..][..8].copy_from_slice(&p.last_played.to_le_bytes());
                out[at(e.at.visual)..][..5].copy_from_slice(&p.visual.map(u8::from));
                out[at(e.at.mania_scroll_speed)] = p.mania_scroll_speed;
                out[at(e.at.grades)..][..4].copy_from_slice(&p.grades);
            }
            Entry::New(e) if current => write_entry(&mut out, e),
            Entry::New(_) => continue,
        }
        n += 1;
    }
    out[count_at..count_at + 4].copy_from_slice(&n.to_le_bytes());
    match db.beatmaps.last() {
        Some(l) if !b.is_empty() => out.extend(&b[l.at.end..]),
        _ if !b.is_empty() => out.extend(&b[db.count_at + 4..]),
        _ => out.extend(db.permissions.to_le_bytes()),
    }
    out
}

/// A rating list as stable's dictionary writer puts it: count, then (0x08 int mods, 0x0c float | 0x0d double stars) pairs.
fn put_stars(out: &mut Vec<u8>, ratings: &[(i32, f64)], float: bool) {
    out.extend((ratings.len() as i32).to_le_bytes());
    for &(mods, v) in ratings {
        out.push(0x08);
        out.extend(mods.to_le_bytes());
        if float {
            out.push(0x0c);
            out.extend((v as f32).to_le_bytes())
        } else {
            out.push(0x0d);
            out.extend(v.to_le_bytes())
        }
    }
}

/// A whole entry in the current layout (stable's beatmap writer).
fn write_entry(out: &mut Vec<u8>, e: &BeatmapEntry) {
    // stable's maps hold "" (never null) for these, and fail to load from a null one
    let put_str = put_text;
    for x in [
        &e.artist,
        &e.artist_unicode,
        &e.title,
        &e.title_unicode,
        &e.creator,
        &e.version,
        &e.audio_file,
        &e.md5,
        &e.osu_file,
    ] {
        put_str(out, x)
    }
    out.push(e.ranked_status);
    for x in [e.circles, e.sliders, e.spinners] {
        out.extend(x.to_le_bytes())
    }
    out.extend(e.last_modified.to_le_bytes());
    for x in [e.ar, e.cs, e.hp, e.od] {
        out.extend(x.to_le_bytes())
    }
    out.extend(e.slider_velocity.to_le_bytes());
    for r in &e.star_ratings {
        put_stars(out, r, true)
    }
    for x in [e.drain_time, e.total_time, e.preview_time] {
        out.extend(x.to_le_bytes())
    }
    out.extend((e.timing_points.len() as i32).to_le_bytes());
    for t in &e.timing_points {
        out.extend(t.bpm.to_le_bytes());
        out.extend(t.offset.to_le_bytes());
        out.push(!t.inherited as u8)
    }
    for x in [e.beatmap_id, e.set_id, e.thread_id] {
        out.extend(x.to_le_bytes())
    }
    out.extend(e.grades);
    out.extend(e.local_offset.to_le_bytes());
    out.extend(e.stack_leniency.to_le_bytes());
    out.push(e.mode);
    put_str(out, &e.source);
    put_str(out, &e.tags);
    out.extend(e.online_offset.to_le_bytes());
    put_str(out, &e.title_font);
    out.push(e.unplayed as u8);
    out.extend(e.last_played.to_le_bytes());
    out.push(e.osz2 as u8);
    put_str(out, &e.folder);
    out.extend(e.last_checked.to_le_bytes());
    out.extend(
        [
            e.ignore_sound,
            e.ignore_skin,
            e.disable_storyboard,
            e.disable_video,
            e.visual_override,
        ]
        .map(u8::from),
    );
    out.extend(e.last_modified2.to_le_bytes());
    out.push(e.mania_scroll_speed);
}

/// (name, beatmap md5s)
pub fn parse_collections(b: &[u8]) -> R<(i32, Vec<(String, Vec<String>)>)> {
    let mut r = Reader::new(b);
    let version = r.i32()?;
    let mut out = vec![];
    for _ in 0..r.i32()? {
        let name = r.string()?;
        out.push((name, (0..r.i32()?).map(|_| r.string()).collect::<R<_>>()?));
    }
    Ok((version, out))
}

/// A .NET string as stable writes it: 0x0b + ULEB128 byte length + UTF-8, a single 0 for null (written for empty strings).
fn put_str(b: &mut Vec<u8>, x: &str) {
    if x.is_empty() {
        return b.push(0);
    }
    put_text(b, x)
}

/// A non-null .NET string ("" is 0x0b 0x00).
fn put_text(b: &mut Vec<u8>, x: &str) {
    b.push(0x0b);
    let mut n = x.len();
    loop {
        let byte = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            b.push(byte);
            break;
        }
        b.push(byte | 0x80)
    }
    b.extend(x.as_bytes());
}

/// One score as stable writes it, both a scores.db entry and a whole .osr file: mode, version, map MD5, player, the score's
/// checksum (`replay_md5`), counts, score, max combo, perfect, mods, HP graph (null when empty), date ticks, the replay bytes
/// (−1 = null when empty), online id (i64 since 20140721), Target Practice's position total.
/// A score with its own rate mod `speed`, `extra_mods` or osmium's Lazer mod (`LAZER_MOD`) is written as an osu!(lazer) replay
/// (version `LAZER_VERSION`, its score info appended), so lazer plays it at that speed / by its own rules; osmium reads it back the
/// same. The Lazer mod's bit is never written into the mods stable reads.
pub fn write_score(s: &Score) -> Vec<u8> {
    let lazer = s.speed.is_some() || !s.extra_mods.is_empty() || s.mods & LAZER_MOD != 0;
    let version = if lazer { LAZER_VERSION } else { s.version };
    let mut b = vec![s.mode];
    b.extend(version.to_le_bytes());
    for x in [&s.beatmap_md5, &s.player, &s.replay_md5] {
        put_str(&mut b, x)
    }
    for x in [s.n300, s.n100, s.n50, s.geki, s.katu, s.miss] {
        b.extend(x.to_le_bytes())
    }
    b.extend(s.score.to_le_bytes());
    b.extend(s.max_combo.to_le_bytes());
    b.push(s.perfect as u8);
    b.extend((s.mods & !LAZER_MOD).to_le_bytes());
    put_str(&mut b, &s.hp_graph);
    b.extend(s.timestamp_ticks.to_le_bytes());
    b.extend(
        if s.replay_data.is_empty() {
            -1
        } else {
            s.replay_data.len() as i32
        }
        .to_le_bytes(),
    );
    b.extend(&s.replay_data);
    // the online id's size follows the score's version, as the reader expects (stable writes current versions only: i64)
    if version >= 20140721 {
        b.extend(s.online_id.to_le_bytes())
    } else if version >= 20121008 {
        b.extend((s.online_id as i32).to_le_bytes())
    }
    if lazer {
        // lazer's score info (no mod-specific data before it)
        let info = lzma(&lazer_score_info(s));
        b.extend((info.len() as i32).to_le_bytes());
        b.extend(info);
    } else if let Some(t) = s.target_practice_acc {
        b.extend(t.to_le_bytes())
    }
    b
}

/// The first osu!(lazer) replay version: lazer reads a file at or past it as its own (no Classic mod added, the score info's mods
/// and counts taken).
pub const FIRST_LAZER_VERSION: i32 = 30000000;
/// The version osmium writes lazer-format replays with: lazer's latest (`LegacyScoreEncoder.LATEST_VERSION`), so it reads the score
/// info and doesn't reconvert the total score.
pub const LAZER_VERSION: i32 = 30000019;
/// osmium's Lazer mod bit (`osm_beatmap::score::Mods::LAZER`): a lazer replay without Classic.
pub const LAZER_MOD: i32 = i32::MIN;

/// osu!(lazer)'s score info (its `LegacyReplaySoloScoreInfo` JSON) for `s`: the legacy mods as lazer converts them, plus Classic (lazer
/// adds it to every stable score, for stable's mechanics; not under osmium's Lazer mod, which plays by lazer's own rules), the rate mod with its `speed_change` setting (when `speed`), `extra_mods`,
/// and the counts as lazer's statistics (its legacy count mapping per ruleset).
fn lazer_score_info(s: &Score) -> String {
    let m = s.mods;
    let speed_mod = |a: &str| match s.speed {
        Some(x) => format!("{{\"acronym\":\"{a}\",\"settings\":{{\"speed_change\":{x}}}}}"),
        None => format!("{{\"acronym\":\"{a}\"}}"),
    };
    let mut mods = if m & LAZER_MOD != 0 {
        vec![]
    } else {
        vec![r#"{"acronym":"CL"}"#.to_string()]
    };
    if m & 512 != 0 {
        mods.push(speed_mod("NC"))
    } else if m & 64 != 0 {
        mods.push(speed_mod("DT"))
    }
    if m & 256 != 0 {
        mods.push(speed_mod("HT"))
    }
    if m & 16384 != 0 {
        mods.push(r#"{"acronym":"PF"}"#.into())
    } else if m & 32 != 0 {
        mods.push(r#"{"acronym":"SD"}"#.into())
    }
    if m & (1 << 22) != 0 {
        mods.push(r#"{"acronym":"CN"}"#.into())
    } else if m & 2048 != 0 {
        mods.push(r#"{"acronym":"AT"}"#.into())
    }
    let plain = [
        (1, "NF"),
        (2, "EZ"),
        (8, "HD"),
        (16, "HR"),
        (128, "RX"),
        (1024, "FL"),
        (4096, "SO"),
        (8192, "AP"),
        (1 << 23, "TP"),
        (1 << 20, "FI"),
        (1 << 21, "RD"),
        (1 << 30, "MR"),
        (1 << 25, "DS"),
        (1 << 26, "1K"),
        (1 << 28, "2K"),
        (1 << 27, "3K"),
        (1 << 15, "4K"),
        (1 << 16, "5K"),
        (1 << 17, "6K"),
        (1 << 18, "7K"),
        (1 << 19, "8K"),
        (1 << 24, "9K"),
        (1 << 29, "SV2"),
    ];
    // (Touch Device is an osu! mod only)
    mods.extend(
        plain
            .iter()
            .chain(if s.mode == 0 { &[(4, "TD")][..] } else { &[] })
            .filter(|(bit, _)| m & bit != 0)
            .map(|(_, a)| format!("{{\"acronym\":\"{a}\"}}")),
    );
    mods.extend(s.extra_mods.iter().cloned());
    let n = |v: i16| v.max(0) as i32;
    let stats: Vec<(&str, i32)> = match s.mode {
        1 => vec![
            ("great", n(s.n300)),
            ("ok", n(s.n100)),
            ("large_bonus", n(s.geki) + n(s.katu)),
            ("miss", n(s.miss)),
        ],
        2 => vec![
            ("great", n(s.n300)),
            ("large_tick_hit", n(s.n100)),
            ("small_tick_hit", n(s.n50)),
            ("small_tick_miss", n(s.katu)),
            ("miss", n(s.miss)),
        ],
        3 => vec![
            ("perfect", n(s.geki)),
            ("great", n(s.n300)),
            ("good", n(s.katu)),
            ("ok", n(s.n100)),
            ("meh", n(s.n50)),
            ("miss", n(s.miss)),
        ],
        _ => vec![
            ("great", n(s.n300)),
            ("ok", n(s.n100)),
            ("meh", n(s.n50)),
            ("miss", n(s.miss)),
        ],
    };
    let stats: Vec<String> = stats
        .into_iter()
        .filter(|x| x.1 != 0)
        .map(|(k, v)| format!("\"{k}\":{v}"))
        .collect();
    if let Some(l) = &s.lazer_score {
        let list = |v: &[(String, i32)]| {
            v.iter()
                .filter(|x| x.1 != 0)
                .map(|(k, v)| format!("\"{k}\":{v}"))
                .collect::<Vec<_>>()
                .join(",")
        };
        return format!("{{\"online_id\":-1,\"mods\":[{}],\"statistics\":{{{}}},\"maximum_statistics\":{{{}}},\"client_version\":\"\",\"user_id\":-1,\"total_score_without_mods\":{},\"pauses\":[]}}",
            mods.join(","), list(&l.statistics), list(&l.maximum_statistics), l.total_score_without_mods);
    }
    format!("{{\"online_id\":-1,\"mods\":[{}],\"statistics\":{{{}}},\"maximum_statistics\":{{}},\"client_version\":\"\",\"user_id\":-1,\"pauses\":[]}}", mods.join(","), stats.join(","))
}

/// `text` LZMA-compressed as stable and lazer store it: the 13-byte header with the unpacked size, no end marker.
fn lzma(text: &str) -> Vec<u8> {
    let mut out = vec![];
    let opts = lzma_rs::compress::Options {
        unpacked_size: lzma_rs::compress::UnpackedSize::WriteToHeader(Some(text.len() as u64)),
    };
    lzma_rs::lzma_compress_with_options(&mut text.as_bytes(), &mut out, &opts)
        .expect("writing to memory");
    out
}

/// The score info JSON osu!(lazer) appends to an .osr (None: absent or unreadable).
fn lazer_info(r: &mut Reader) -> Option<String> {
    let n = usize::try_from(r.i32().ok()?).ok().filter(|&n| n > 0)?;
    let mut raw = vec![];
    lzma_rs::lzma_decompress(&mut io::Cursor::new(r.take(n).ok()?), &mut raw).ok()?;
    Some(String::from_utf8_lossy(&raw).into_owned())
}

/// The rate mod's "speed_change" setting in lazer's score info.
fn lazer_speed(text: &str) -> Option<f64> {
    let v = text[text.find("\"speed_change\"")? + 14..]
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    v[..v
        .find(|c: char| !(c.is_ascii_digit() || "+-.eE".contains(c)))
        .unwrap_or(v.len())]
        .parse()
        .ok()
        .filter(|x: &f64| x.is_finite() && *x > 0.0)
}

/// What `insert_score` did.
#[derive(Debug, PartialEq)]
pub enum Inserted {
    /// the new scores.db, the score's local rank (1 = best), and the date (ticks) of a score pushed out of the 250 kept per map and
    /// mode (its replay goes too)
    Added {
        db: Vec<u8>,
        rank: i32,
        purged: Option<i64>,
    },
    /// already there (same player, score, combo, date): its position
    Exists(i32),
    /// 250 scores of the map and mode are at least as good: not kept
    TooLow,
}

/// stable's local score insert into `db` (empty = no file yet): `s` (written without replay data or HP graph, which live in the .osr)
/// goes into its map's list ordered by score (higher first, then older first) unless 250 scores of the same mode are at least as
/// good; with 250 of that mode already kept, the lowest worse one makes room. The header gets `version`; everything else stays byte
/// for byte.
pub fn insert_score(db: &[u8], version: i32, s: &Score) -> R<Inserted> {
    let entry = write_score(&Score {
        replay_data: vec![],
        hp_graph: String::new(),
        speed: None,
        extra_mods: vec![],
        lazer_score: None,
        ..s.clone()
    });
    let mut r = Reader::new(db);
    let maps = if db.is_empty() {
        0
    } else {
        r.i32()?;
        r.i32()?
    };
    let mut out = version.to_le_bytes().to_vec();
    out.extend((maps + 1).to_le_bytes());
    let mut result = None;
    for _ in 0..maps {
        let block = r.pos;
        let key = r.string()?;
        let n = r.i32()?;
        let at = r.pos;
        let mut list = vec![];
        for _ in 0..n {
            let st = r.pos;
            let sc = read_score(&mut r)?;
            list.push((sc, st..r.pos));
        }
        if key != s.beatmap_md5 {
            out.extend(&db[block..r.pos]);
            continue;
        }
        // same-mode scores: how many are at least as good, the lowest worse one
        let (mut better, mut seen, mut worst): (i32, i32, Option<usize>) = (0, 0, None);
        for (k, (o, _)) in list
            .iter()
            .enumerate()
            .filter(|(_, (o, _))| o.mode == s.mode)
        {
            seen += 1;
            if o.score >= s.score {
                better += 1;
                if better >= 250 {
                    return Ok(Inserted::TooLow);
                }
            } else if worst.is_none_or(|w| o.score < list[w].0.score) {
                worst = Some(k)
            }
            if o.player == s.player
                && o.score == s.score
                && o.max_combo == s.max_combo
                && o.timestamp_ticks == s.timestamp_ticks
            {
                return Ok(Inserted::Exists(seen));
            }
        }
        let purge = worst.filter(|_| seen >= 250);
        let kept: Vec<_> = list
            .iter()
            .enumerate()
            .filter(|(k, _)| Some(*k) != purge)
            .map(|(_, e)| e)
            .collect();
        let pos = kept.partition_point(|(o, _)| {
            o.score > s.score || (o.score == s.score && o.timestamp_ticks < s.timestamp_ticks)
        });
        out.extend(&db[block..at - 4]);
        out.extend((kept.len() as i32 + 1).to_le_bytes());
        for (k, (_, span)) in kept.iter().enumerate() {
            if k == pos {
                out.extend(&entry)
            }
            out.extend(&db[span.clone()]);
        }
        if pos == kept.len() {
            out.extend(&entry)
        }
        result = Some((better + 1, purge.map(|w| list[w].0.timestamp_ticks)));
    }
    let (rank, purged) = match result {
        Some(x) => {
            out[4..8].copy_from_slice(&maps.to_le_bytes());
            x
        }
        None => {
            put_str(&mut out, &s.beatmap_md5);
            out.extend(1i32.to_le_bytes());
            out.extend(&entry);
            (1, None)
        }
    };
    Ok(Inserted::Added {
        db: out,
        rank,
        purged,
    })
}

/// scores.db without one score of the map `md5` (stable's "Delete score": the one with this player, score, max combo and date), the
/// rest byte for byte; `None` when it isn't there.
pub fn remove_score(b: &[u8], md5: &str, s: &Score) -> R<Option<Vec<u8>>> {
    let mut r = Reader::new(b);
    r.i32()?;
    for _ in 0..r.i32()? {
        let key = r.string()?;
        let count_at = r.pos;
        let n = r.i32()?;
        for _ in 0..n {
            let st = r.pos;
            let o = read_score(&mut r)?;
            if key == md5
                && o.player == s.player
                && o.score == s.score
                && o.max_combo == s.max_combo
                && o.timestamp_ticks == s.timestamp_ticks
            {
                let mut out = [&b[..st], &b[r.pos..]].concat();
                out[count_at..count_at + 4].copy_from_slice(&(n - 1).to_le_bytes());
                return Ok(Some(out));
            }
        }
    }
    Ok(None)
}

/// A score frame (stable's `bScoreFrame`): the play's counts, score, combos and HP (254 = failed) at a time; a ghost file (.osg) keeps
/// one per score change.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScoreFrame {
    pub time: i32,
    pub n300: u16,
    pub n100: u16,
    pub n50: u16,
    pub geki: u16,
    pub katu: u16,
    pub miss: u16,
    pub score: i32,
    pub max_combo: u16,
    pub combo: u16,
    pub perfect: bool,
    pub hp: u8,
    pub pass: bool,
    /// ScoreV2's (combo portion, bonus portion); None with classic scoring
    pub v2: Option<(f64, f64)>,
    /// a match play's frame: the type bits of the object whose result changed the score (1 a circle, 2 a slider, 8 a spinner)
    pub tag: u8,
}

/// A ghost file: `version`, the frame count, each frame (time, id 0, counts, score, max combo, combo, perfect, HP or 254 when failed,
/// tag 0, ScoreV2 or not, then with ScoreV2 its combo and bonus portions).
pub fn write_ghosts(version: i32, frames: &[ScoreFrame]) -> Vec<u8> {
    let mut b = version.to_le_bytes().to_vec();
    b.extend((frames.len() as i32).to_le_bytes());
    for f in frames {
        b.extend(f.time.to_le_bytes());
        b.push(0);
        for v in [f.n300, f.n100, f.n50, f.geki, f.katu, f.miss] {
            b.extend(v.to_le_bytes())
        }
        b.extend(f.score.to_le_bytes());
        b.extend(f.max_combo.to_le_bytes());
        b.extend(f.combo.to_le_bytes());
        b.push(f.perfect as u8);
        b.push(if f.pass { f.hp } else { 254 });
        b.push(f.tag);
        b.push(f.v2.is_some() as u8);
        if let Some((c, bonus)) = f.v2 {
            b.extend(c.to_le_bytes());
            b.extend(bonus.to_le_bytes())
        }
    }
    b
}

/// stable's replay data: "dt|x|y|buttons," per frame (dt from the previous frame, x / y as .NET prints a float), then
/// "-12345|0|0|seed,", LZMA-compressed with its 13-byte header (the unpacked size written, no end marker).
pub fn compress_replay(frames: &[Frame], seed: i32) -> Vec<u8> {
    use std::fmt::Write;
    let mut t = String::new();
    let mut prev = 0;
    for f in frames {
        let _ = write!(
            t,
            "{}|{}|{}|{},",
            f.time - prev,
            net_float(f.x),
            net_float(f.y),
            f.buttons
        );
        prev = f.time;
    }
    let _ = write!(t, "-12345|0|0|{seed},");
    lzma(&t)
}

/// A float as .NET Framework's `float.ToString()` prints it: 7 significant digits, no trailing zeros.
/// shortcut: .NET switches to exponent notation below 1E-05; such tiny coordinates print as plain decimals here.
fn net_float(v: f32) -> String {
    if v == 0.0 || !v.is_finite() {
        return "0".into();
    }
    let digits = v.abs().log10().floor() as i32 + 1;
    let s = format!("{:.*}", (7 - digits).max(0) as usize, v);
    let s = if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    };
    if s == "-0" {
        "0".into()
    } else {
        s
    }
}

/// collection.db as stable writes it: version, count, then per collection its name,
/// map count and MD5s (strings as 0x0b + ULEB128 length + UTF-8).
pub fn write_collections(version: i32, cs: &[(String, Vec<String>)]) -> Vec<u8> {
    fn s(b: &mut Vec<u8>, x: &str) {
        b.push(0x0b);
        let mut n = x.len();
        loop {
            let byte = (n & 0x7f) as u8;
            n >>= 7;
            if n == 0 {
                b.push(byte);
                break;
            }
            b.push(byte | 0x80)
        }
        b.extend(x.as_bytes());
    }
    let mut b = version.to_le_bytes().to_vec();
    b.extend((cs.len() as i32).to_le_bytes());
    for (name, maps) in cs {
        s(&mut b, name);
        b.extend((maps.len() as i32).to_le_bytes());
        for m in maps {
            s(&mut b, m)
        }
    }
    b
}

#[derive(Debug, Clone, Default)]
pub struct Score {
    pub mode: u8,
    pub version: i32,
    pub beatmap_md5: String,
    pub player: String,
    pub replay_md5: String,
    pub n300: i16,
    pub n100: i16,
    pub n50: i16,
    pub geki: i16,
    pub katu: i16,
    pub miss: i16,
    pub score: i32,
    pub max_combo: i16,
    pub perfect: bool,
    pub mods: i32,
    pub timestamp_ticks: i64,
    pub online_id: i64,
    pub replay_data: Vec<u8>,
    pub target_practice_acc: Option<f64>,
    /// "time|hp," samples (hp 0..1); empty in scores.db
    pub hp_graph: String,
    /// a rate mod's own speed (osmium's custom DT / NC / HT speed, lazer's "speed_change" mod setting): .osr files only, in the score
    /// info osu!(lazer) appends to them (`write_score`, `parse_osr`); None: stable's
    pub speed: Option<f64>,
    /// the score info JSON osu!(lazer) appends to an .osr (its mods with their settings, statistics...), as read (`parse_osr`; never
    /// written back: `write_score` makes its own from `speed` and `extra_mods`)
    pub lazer_info: Option<String>,
    /// more mods for that score info, each a lazer mod JSON object (`{"acronym":..,"settings":{..}}`; osmium's add-on mods): .osr only
    pub extra_mods: Vec<String>,
    /// a play under osmium's Lazer mod: the statistics its score info gets instead of the four stable counts
    pub lazer_score: Option<LazerScoreInfo>,
}

/// A lazer play's results for its score info: its result counts and a perfect play's (by lazer's names), its total before mods.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LazerScoreInfo {
    pub statistics: Vec<(String, i32)>,
    pub maximum_statistics: Vec<(String, i32)>,
    pub total_score_without_mods: i64,
}

fn read_score(r: &mut Reader) -> R<Score> {
    let mut s = Score {
        mode: r.u8()?,
        version: r.i32()?,
        beatmap_md5: r.string()?,
        player: r.string()?,
        replay_md5: r.string()?,
        ..Default::default()
    };
    s.n300 = r.i16()?;
    s.n100 = r.i16()?;
    s.n50 = r.i16()?;
    s.geki = r.i16()?;
    s.katu = r.i16()?;
    s.miss = r.i16()?;
    s.score = r.i32()?;
    s.max_combo = r.i16()?;
    s.perfect = r.bool()?;
    s.mods = r.i32()?;
    s.hp_graph = r.string()?;
    s.timestamp_ticks = r.i64()?;
    let n = r.i32()?; // replay byte array: len>0 => bytes follow, <0 => null
    if n > 0 {
        s.replay_data = r.take(n as usize)?.to_vec();
    }
    if s.version >= 20140721 {
        s.online_id = r.i64()?;
    } else if s.version >= 20121008 {
        s.online_id = r.i32()? as i64;
    }
    // (osu!(lazer)'s files carry no Target Practice total)
    if s.mods & (1 << 23) != 0 && s.version < FIRST_LAZER_VERSION {
        s.target_practice_acc = Some(r.f64()?);
    }
    Ok(s)
}

/// (version, (beatmap md5, scores)); online id is i64 since 20140721, i32 from 20121008, absent before.
/// Layout verified against stable's reader.
pub fn parse_scores(b: &[u8]) -> R<(i32, Vec<(String, Vec<Score>)>)> {
    let mut r = Reader::new(b);
    let version = r.i32()?;
    let mut out = vec![];
    for _ in 0..r.i32()? {
        let md5 = r.string()?;
        let mut v = vec![];
        for _ in 0..r.i32()? {
            let s = read_score(&mut r)?;
            v.push(s);
        }
        out.push((md5, v));
    }
    Ok((version, out))
}

/// scores.db without the scores of the map `md5` (stable's "Clear local scores"), the rest byte for byte; `None` when it has none.
pub fn remove_scores(b: &[u8], md5: &str) -> R<Option<Vec<u8>>> {
    let mut r = Reader::new(b);
    r.i32()?;
    let count = r.i32()?;
    for _ in 0..count {
        let start = r.pos;
        let key = r.string()?;
        for _ in 0..r.i32()? {
            read_score(&mut r)?;
        }
        if key == md5 {
            let mut out = [&b[..start], &b[r.pos..]].concat();
            out[4..8].copy_from_slice(&(count - 1).to_le_bytes());
            return Ok(Some(out));
        }
    }
    Ok(None)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub time: i32,
    pub x: f32,
    pub y: f32,
    pub buttons: i32,
}

#[derive(Debug)]
pub struct Replay {
    pub score: Score,
    pub frames: Vec<Frame>,
    pub seed: i32,
}

/// Decode the LZMA(.lzma header) replay text: `dt|x|y|buttons,` frames, time accumulates; `-12345|0|0|seed` sets the RNG seed.
/// Mirrors stable's reader.
pub fn parse_replay_data(compressed: &[u8]) -> io::Result<(Vec<Frame>, i32)> {
    let mut raw = vec![];
    lzma_rs::lzma_decompress(&mut io::Cursor::new(compressed), &mut raw)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("lzma: {e:?}")))?;
    let text = String::from_utf8_lossy(&raw);
    let (mut frames, mut seed, mut t) = (vec![], 0, 0i32);
    let bad = |what: &str, f: &str| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("bad {what} in frame {f:?}"),
        )
    };
    for f in text.split(',').filter(|f| !f.is_empty()) {
        let p: Vec<&str> = f.split('|').collect();
        if p.len() < 4 {
            continue;
        }
        if p[0] == "-12345" {
            seed = p[3].parse().map_err(|_| bad("seed", f))?;
            continue;
        }
        t += p[0].parse::<i32>().map_err(|_| bad("time", f))?;
        frames.push(Frame {
            time: t,
            x: p[1].parse().map_err(|_| bad("x", f))?,
            y: p[2].parse().map_err(|_| bad("y", f))?,
            buttons: p[3].parse().map_err(|_| bad("buttons", f))?,
        });
    }
    Ok((frames, seed))
}

/// A .osr file = one scores.db entry (same field layout) whose replay byte array is the LZMA frame stream.
pub fn parse_osr(b: &[u8]) -> io::Result<Replay> {
    let mut r = Reader::new(b);
    let mut score = read_score(&mut r)?;
    if r.remaining() >= 4 {
        score.lazer_info = lazer_info(&mut r);
        score.speed = score.lazer_info.as_deref().and_then(lazer_speed)
    }
    // an osu! play lazer recorded without Classic played by lazer's own rules: osmium's Lazer mod
    if score.version >= FIRST_LAZER_VERSION
        && score.mode == 0
        && score
            .lazer_info
            .as_deref()
            .is_some_and(|i| i.contains("\"mods\"") && !i.contains("\"CL\""))
    {
        score.mods |= LAZER_MOD
    }
    let (frames, seed) = parse_replay_data(&score.replay_data)?;
    Ok(Replay {
        score,
        frames,
        seed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A rate mod's own speed makes the file a lazer replay (its version, its score info with the mods as lazer names them, Classic and
    /// the speed setting, and the counts) that comes back the same; without one it stays stable's.
    #[test]
    fn osr_keeps_a_custom_speed() {
        let s = Score {
            version: 20260924,
            mods: 64 | 512 | 8 | (1 << 23),
            n300: 10,
            n100: 2,
            miss: 1,
            replay_data: compress_replay(
                &[Frame {
                    time: 5,
                    x: 1.0,
                    y: 2.0,
                    buttons: 1,
                }],
                3,
            ),
            target_practice_acc: Some(5.0),
            speed: Some(1.25),
            ..Default::default()
        };
        let b = write_score(&s);
        assert_eq!(b[1..5], LAZER_VERSION.to_le_bytes());
        let r = parse_osr(&b).unwrap();
        assert_eq!(
            (
                r.score.speed,
                r.score.version,
                r.score.target_practice_acc,
                r.frames.len(),
                r.seed
            ),
            (Some(1.25), LAZER_VERSION, None, 1, 3)
        );
        assert_eq!(
            lazer_score_info(&s),
            r#"{"online_id":-1,"mods":[{"acronym":"CL"},{"acronym":"NC","settings":{"speed_change":1.25}},{"acronym":"HD"},{"acronym":"TP"}],"statistics":{"great":10,"ok":2,"miss":1},"maximum_statistics":{},"client_version":"","user_id":-1,"pauses":[]}"#
        );
        let plain = write_score(&Score {
            speed: None,
            ..s.clone()
        });
        let p = parse_osr(&plain).unwrap();
        assert_eq!(
            (p.score.speed, p.score.version, p.score.target_practice_acc),
            (None, 20260924, Some(5.0))
        );
    }

    /// Extra (add-on) mods make a lazer replay too, after the game's own (a plain rate mod without its speed setting); scores.db
    /// entries never carry them.
    #[test]
    fn osr_keeps_extra_mods() {
        let s = Score {
            version: 20260924,
            mods: 64 | 16,
            n300: 3,
            replay_data: compress_replay(
                &[Frame {
                    time: 5,
                    x: 1.0,
                    y: 2.0,
                    buttons: 1,
                }],
                3,
            ),
            extra_mods: vec![r#"{"acronym":"MR","settings":{"osmium_addon":"x/mirror"}}"#.into()],
            ..Default::default()
        };
        let r = parse_osr(&write_score(&s)).unwrap();
        assert_eq!(
            (r.score.version, r.score.speed, r.score.mods),
            (LAZER_VERSION, None, 64 | 16)
        );
        assert_eq!(
            r.score.lazer_info.as_deref(),
            Some(
                r#"{"online_id":-1,"mods":[{"acronym":"CL"},{"acronym":"DT"},{"acronym":"HR"},{"acronym":"MR","settings":{"osmium_addon":"x/mirror"}}],"statistics":{"great":3},"maximum_statistics":{},"client_version":"","user_id":-1,"pauses":[]}"#
            )
        );
        let Ok(Inserted::Added { db, .. }) = insert_score(&[], 20260924, &s) else {
            panic!("not added")
        };
        assert_eq!(parse_scores(&db).unwrap().1[0].1[0].version, 20260924);
    }

    /// The Lazer mod makes a lazer replay without Classic, its bit kept out of the stable mods; a lazer osu! replay without Classic
    /// reads back with the Lazer mod (with Classic, or a stable replay: without).
    #[test]
    fn osr_lazer_mod_round_trip() {
        let s = Score {
            version: 20260924,
            mods: 8 | LAZER_MOD,
            n300: 3,
            replay_data: compress_replay(
                &[Frame {
                    time: 5,
                    x: 1.0,
                    y: 2.0,
                    buttons: 1,
                }],
                3,
            ),
            ..Default::default()
        };
        let b = write_score(&s);
        assert_eq!(b[1..5], LAZER_VERSION.to_le_bytes());
        let r = parse_osr(&b).unwrap();
        assert_eq!(r.score.mods, 8 | LAZER_MOD);
        assert!(!r.score.lazer_info.unwrap().contains("\"CL\""));
        assert_eq!(
            parse_osr(&write_score(&Score {
                mods: 8,
                speed: Some(1.2),
                ..s.clone()
            }))
            .unwrap()
            .score
            .mods,
            8
        );
        assert_eq!(
            parse_osr(&write_score(&Score { mods: 8, ..s }))
                .unwrap()
                .score
                .mods,
            8
        );
    }

    // test data uses version 29999999: past every stable format threshold, below osu!(lazer)'s versions, not a game build
    fn s(x: &str) -> Vec<u8> {
        let mut v = vec![0x0b, x.len() as u8];
        v.extend(x.as_bytes());
        v
    }

    /// A leaderboard reply's changes rewrite the entry whole; the next entry is untouched.
    #[test]
    fn online_info_rewrites_the_entry() {
        let entry = |f: &str| BeatmapEntry {
            osu_file: f.into(),
            title_font: "old".into(),
            set_id: 5,
            ..Default::default()
        };
        let db0 = OsuDb {
            account_unlocked: true,
            player: "p".into(),
            ..Default::default()
        };
        let b = patch_osu_db(
            &[],
            &db0,
            &[
                Entry::New(Box::new(entry("a.osu"))),
                Entry::New(Box::new(entry("b.osu"))),
            ],
            1,
        );
        let db = parse_osu_db(&b).unwrap();
        let keep = |e: &BeatmapEntry, online| EntryPatch {
            unplayed: e.unplayed,
            last_played: 1234,
            visual: [false, true, false, false, true],
            mania_scroll_speed: 7,
            grades: e.grades,
            star_ratings: e.star_ratings.clone(),
            online,
        };
        let info = OnlineInfo {
            ranked_status: 4,
            beatmap_id: 9,
            set_id: 5,
            local_offset: 0,
            online_offset: -10,
            title_font: "new\ntitle".into(),
        };
        let out = patch_osu_db(
            &b,
            &db,
            &[
                Entry::Kept(&db.beatmaps[0], keep(&db.beatmaps[0], Some(info))),
                Entry::Kept(&db.beatmaps[1], keep(&db.beatmaps[1], None)),
            ],
            1,
        );
        let again = parse_osu_db(&out).unwrap();
        let (a, c) = (&again.beatmaps[0], &again.beatmaps[1]);
        assert_eq!(
            (
                a.ranked_status,
                a.beatmap_id,
                a.online_offset,
                a.title_font.as_str(),
                a.mania_scroll_speed
            ),
            (4, 9, -10, "new\ntitle", 7)
        );
        assert_eq!(
            (
                c.title_font.as_str(),
                c.mania_scroll_speed,
                c.osu_file.as_str()
            ),
            ("old", 7, "b.osu")
        );
        // the visual-settings flags, in both the rewritten and the patched entry
        for e in [a, c] {
            assert_eq!(e.last_played, 1234);
            assert_eq!(
                [
                    e.ignore_sound,
                    e.ignore_skin,
                    e.disable_storyboard,
                    e.disable_video,
                    e.visual_override
                ],
                [false, true, false, false, true]
            )
        }
    }

    #[test]
    fn strings() {
        let mut b = vec![0u8];
        b.extend(s("héy")); // len byte counts UTF-8 bytes
        b[2] = "héy".len() as u8;
        let mut r = Reader::new(&b);
        assert_eq!(r.string().unwrap(), "");
        assert_eq!(r.string().unwrap(), "héy");
        // osu!.db entries write "" as an empty string, not null (stable can't load a map with a null Source / Tags)
        let mut out = vec![];
        write_entry(&mut out, &BeatmapEntry::default());
        assert_eq!(out[..18], [0x0b, 0].repeat(9)[..]);
    }

    #[test]
    fn collections_roundtrip() {
        let mut b = 29999999i32.to_le_bytes().to_vec();
        b.extend(1i32.to_le_bytes());
        b.extend(s("fav"));
        b.extend(2i32.to_le_bytes());
        b.extend(s("aa"));
        b.extend(s("bb"));
        assert_eq!(
            parse_collections(&b).unwrap().1,
            vec![("fav".into(), vec!["aa".into(), "bb".into()])]
        );
        assert_eq!(
            write_collections(29999999, &parse_collections(&b).unwrap().1),
            b
        );
        // a 200-byte name needs a two-byte length
        let long = vec![("x".repeat(200), vec![])];
        assert_eq!(
            parse_collections(&write_collections(1, &long)).unwrap(),
            (1, long)
        );
    }

    #[test]
    fn scores_roundtrip() {
        let mut b = 29999999i32.to_le_bytes().to_vec();
        b.extend(1i32.to_le_bytes());
        b.extend(s("md5"));
        b.extend(1i32.to_le_bytes());
        b.push(0);
        b.extend(29999999i32.to_le_bytes());
        b.extend(s("md5"));
        b.extend(s("me"));
        b.extend(s("rep"));
        for x in [300i16, 10, 5, 20, 8, 1] {
            b.extend(x.to_le_bytes());
        }
        b.extend(123456i32.to_le_bytes());
        b.extend(400i16.to_le_bytes());
        b.push(0);
        b.extend((1i32 << 23).to_le_bytes());
        b.push(0);
        b.extend(7i64.to_le_bytes());
        b.extend((-1i32).to_le_bytes());
        b.extend(99i64.to_le_bytes());
        b.extend(0.5f64.to_le_bytes());
        let (_, v) = parse_scores(&b).unwrap();
        let sc = &v[0].1[0];
        assert_eq!(
            (sc.n300, sc.score, sc.online_id, sc.target_practice_acc),
            (300, 123456, 99, Some(0.5))
        );
        // clearing: a map without scores changes nothing; removing the only block leaves the header with a count of 0
        let mut two = b[..4].to_vec();
        two.extend(2i32.to_le_bytes());
        two.extend(s("other"));
        two.extend(0i32.to_le_bytes());
        two.extend(&b[8..]);
        assert_eq!(remove_scores(&two, "nope").unwrap(), None);
        let mut left = b[..4].to_vec();
        left.extend(1i32.to_le_bytes());
        left.extend(s("other"));
        left.extend(0i32.to_le_bytes());
        assert_eq!(remove_scores(&two, "md5").unwrap(), Some(left));
    }

    #[test]
    fn osr_roundtrip() {
        let text = "0|256|-500|0,16|100.5|200|1,17|101|201|0,-12345|0|0|31337,";
        let mut lz = vec![];
        lzma_rs::lzma_compress(&mut io::Cursor::new(text.as_bytes()), &mut lz).unwrap();
        let mut b = vec![0u8]; // osu!standard
        b.extend(20240101i32.to_le_bytes());
        b.extend(s("md5"));
        b.extend(s("me"));
        b.extend(s("rep"));
        for x in [10i16, 2, 1, 0, 0, 0] {
            b.extend(x.to_le_bytes());
        }
        b.extend(5000i32.to_le_bytes());
        b.extend(12i16.to_le_bytes());
        b.push(0);
        b.extend(72i32.to_le_bytes());
        b.push(0);
        b.extend(1i64.to_le_bytes());
        b.extend((lz.len() as i32).to_le_bytes());
        b.extend(&lz);
        b.extend(77i64.to_le_bytes());
        let r = parse_osr(&b).unwrap();
        assert_eq!(
            (r.seed, r.score.mods, r.score.online_id, r.frames.len()),
            (31337, 72, 77, 3)
        );
        assert_eq!(
            r.frames[2],
            Frame {
                time: 33,
                x: 101.0,
                y: 201.0,
                buttons: 0
            }
        );
        assert_eq!(r.frames[0].y, -500.0);
    }

    fn sc(mode: u8, score: i32, ticks: i64) -> Score {
        Score {
            mode,
            version: 29999999,
            beatmap_md5: "md5".into(),
            player: "me".into(),
            replay_md5: "chk".into(),
            score,
            timestamp_ticks: ticks,
            n300: 3,
            ..Default::default()
        }
    }

    #[test]
    fn written_scores_read_back() {
        let s = Score {
            hp_graph: "0|1,".into(),
            replay_data: vec![9, 8],
            online_id: 5,
            mods: 1 << 23,
            target_practice_acc: Some(2.5),
            ..sc(0, 1000, 77)
        };
        let mut db = 29999999i32.to_le_bytes().to_vec();
        db.extend(1i32.to_le_bytes());
        db.extend(s_("md5"));
        db.extend(1i32.to_le_bytes());
        db.extend(write_score(&s));
        let back = &parse_scores(&db).unwrap().1[0].1[0];
        assert_eq!(
            (
                back.score,
                back.hp_graph.as_str(),
                back.replay_data.clone(),
                back.online_id,
                back.target_practice_acc
            ),
            (1000, "0|1,", vec![9, 8], 5, Some(2.5))
        );
    }

    fn s_(x: &str) -> Vec<u8> {
        s(x)
    }

    #[test]
    fn inserts_in_score_order() {
        let add = |db: &[u8], x: &Score| match insert_score(db, 1, x).unwrap() {
            Inserted::Added { db, rank, .. } => (db, rank),
            o => panic!("{o:?}"),
        };
        let (db, r1) = add(&[], &sc(0, 500, 10));
        let (db, r2) = add(&db, &sc(0, 900, 20));
        // another mode doesn't count for the rank but shares the list
        let (db, r3) = add(&db, &sc(3, 700, 30));
        let (db, r4) = add(&db, &sc(0, 500, 40));
        assert_eq!((r1, r2, r3, r4), (1, 1, 1, 3));
        let (v, maps) = parse_scores(&db).unwrap();
        assert_eq!(v, 1);
        assert_eq!(
            maps[0]
                .1
                .iter()
                .map(|x| (x.score, x.timestamp_ticks))
                .collect::<Vec<_>>(),
            [(900, 20), (700, 30), (500, 10), (500, 40)]
        );
        assert_eq!(
            insert_score(&db, 1, &sc(0, 500, 40)).unwrap(),
            Inserted::Exists(3)
        );
        // a second map gets its own block; the first stays byte for byte
        let other = Score {
            beatmap_md5: "zzz".into(),
            ..sc(0, 1, 1)
        };
        let (db2, _) = add(&db, &other);
        assert_eq!(&db2[8..db.len()], &db[8..]);
        assert_eq!(parse_scores(&db2).unwrap().1.len(), 2);
    }

    #[test]
    fn keeps_250_per_mode() {
        let mut db = vec![];
        for i in 0..250 {
            if let Inserted::Added { db: d, .. } =
                insert_score(&db, 1, &sc(0, 1000 + i, i as i64)).unwrap()
            {
                db = d
            }
        }
        assert_eq!(
            insert_score(&db, 1, &sc(0, 1000, 999)).unwrap(),
            Inserted::TooLow
        );
        let Inserted::Added { db, rank, purged } = insert_score(&db, 1, &sc(0, 5000, 999)).unwrap()
        else {
            panic!()
        };
        // the lowest (1000, date 0) made room
        assert_eq!((rank, purged), (1, Some(0)));
        let maps = parse_scores(&db).unwrap().1;
        assert_eq!(
            (maps[0].1.len(), maps[0].1.last().unwrap().score),
            (250, 1001)
        );
    }

    #[test]
    fn removes_one_score() {
        let mut db = vec![];
        for x in [sc(0, 500, 1), sc(0, 900, 2)] {
            if let Inserted::Added { db: d, .. } = insert_score(&db, 1, &x).unwrap() {
                db = d
            }
        }
        let out = remove_score(&db, "md5", &sc(0, 900, 2)).unwrap().unwrap();
        assert_eq!(
            parse_scores(&out).unwrap().1[0]
                .1
                .iter()
                .map(|x| x.score)
                .collect::<Vec<_>>(),
            [500]
        );
        assert_eq!(remove_score(&db, "md5", &sc(0, 900, 3)).unwrap(), None);
    }

    #[test]
    fn ghost_layout() {
        let g = write_ghosts(
            7,
            &[
                ScoreFrame {
                    time: 10,
                    n300: 1,
                    score: 300,
                    max_combo: 1,
                    combo: 1,
                    hp: 200,
                    pass: true,
                    ..Default::default()
                },
                ScoreFrame {
                    pass: false,
                    hp: 50,
                    ..Default::default()
                },
            ],
        );
        // version, count, then 4 + 1 + 12 + 4 + 2 + 2 + 1 + 1 + 1 + 1 = 29 bytes a frame
        assert_eq!(g.len(), 8 + 2 * 29);
        // ScoreV2 adds the two portions
        let g2 = write_ghosts(
            7,
            &[ScoreFrame {
                v2: Some((1.5, 2.0)),
                ..Default::default()
            }],
        );
        assert_eq!(
            (g2.len(), g2[8 + 28], &g2[8 + 29..8 + 37]),
            (8 + 45, 1, &1.5f64.to_le_bytes()[..])
        );
        assert_eq!((g[8 + 26], g[8 + 29 + 26]), (200, 254));
    }

    #[test]
    fn replay_data_round_trips() {
        let frames = [
            Frame {
                time: 0,
                x: 256.0,
                y: -500.0,
                buttons: 0,
            },
            Frame {
                time: 16,
                x: 100.25,
                y: 1.0 / 3.0,
                buttons: 5,
            },
            Frame {
                time: 30,
                x: -3.5,
                y: 0.0,
                buttons: 16,
            },
        ];
        let (back, seed) = parse_replay_data(&compress_replay(&frames, 4242)).unwrap();
        assert_eq!(seed, 4242);
        assert_eq!(
            back[1],
            Frame {
                time: 16,
                x: 100.25,
                y: 0.333_333_3,
                buttons: 5
            }
        );
        assert_eq!(back[2].time, 30);
        assert_eq!(
            (
                net_float(1.0 / 3.0),
                net_float(256.0),
                net_float(-0.0),
                net_float(12345.678)
            ),
            (
                "0.3333333".into(),
                "256".into(),
                "0".into(),
                "12345.68".into()
            )
        );
    }

    #[test]
    fn scores_with_replay_bytes_and_old_version() {
        let mk = |ver: i32, replay: &[u8], id: &[u8]| {
            let mut b = ver.to_le_bytes().to_vec();
            b.extend(1i32.to_le_bytes());
            b.extend(s("md5"));
            b.extend(1i32.to_le_bytes());
            b.push(0);
            b.extend(ver.to_le_bytes());
            b.extend(s("md5"));
            b.extend(s("me"));
            b.extend(s("rep"));
            for x in [1i16, 2, 3, 4, 5, 6] {
                b.extend(x.to_le_bytes());
            }
            b.extend(7i32.to_le_bytes());
            b.extend(8i16.to_le_bytes());
            b.push(1);
            b.extend(0i32.to_le_bytes());
            b.push(0);
            b.extend(9i64.to_le_bytes());
            b.extend(
                (if replay.is_empty() {
                    -1
                } else {
                    replay.len() as i32
                })
                .to_le_bytes(),
            );
            b.extend(replay);
            b.extend(id);
            b
        };
        let (_, v) = parse_scores(&mk(20140721, &[1, 2, 3], &42i64.to_le_bytes())).unwrap();
        assert_eq!(v[0].1[0].online_id, 42);
        let (_, v) = parse_scores(&mk(20121008, &[], &7i32.to_le_bytes())).unwrap();
        assert_eq!(v[0].1[0].online_id, 7);
        let (_, v) = parse_scores(&mk(20100101, &[], &[])).unwrap();
        assert_eq!(
            (v[0].1[0].online_id, v[0].1[0].miss, v[0].1[0].perfect),
            (0, 6, true)
        );
    }
}
