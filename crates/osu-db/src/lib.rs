//! Readers for stable's osu!.db, collection.db and scores.db (all little-endian .NET BinaryWriter output).
//! Layout cross-checked by parsing the shipped osu!.db to the exact last byte (tests/real_db.rs).
use std::io;

pub struct Reader<'a> {
    b: &'a [u8],
    pub pos: usize,
}

type R<T> = io::Result<T>;
pub mod replay;

impl<'a> Reader<'a> {
    pub fn new(b: &'a [u8]) -> Self { Self { b, pos: 0 } }
    pub fn remaining(&self) -> usize { self.b.len() - self.pos }

    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        let s = self.b.get(self.pos..self.pos + n).ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, format!("need {n} bytes at {}", self.pos)))?;
        self.pos += n;
        Ok(s)
    }
    pub fn bytes(&mut self, n: usize) -> R<&'a [u8]> { self.take(n) }
    pub fn u8(&mut self) -> R<u8> { Ok(self.take(1)?[0]) }
    pub fn bool(&mut self) -> R<bool> { Ok(self.u8()? != 0) }
    pub fn i16(&mut self) -> R<i16> { Ok(i16::from_le_bytes(self.take(2)?.try_into().unwrap())) }
    pub fn i32(&mut self) -> R<i32> { Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap())) }
    pub fn i64(&mut self) -> R<i64> { Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap())) }
    pub fn f32(&mut self) -> R<f32> { Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap())) }
    pub fn f64(&mut self) -> R<f64> { Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap())) }

    /// 0x00 = null/empty, 0x0b = ULEB128 length + UTF-8.
    pub fn string(&mut self) -> R<String> {
        match self.u8()? {
            0 => Ok(String::new()),
            0x0b => {
                let (mut len, mut shift) = (0usize, 0);
                loop {
                    let b = self.u8()?;
                    len |= ((b & 0x7f) as usize) << shift;
                    if b & 0x80 == 0 { break; }
                    shift += 7;
                }
                Ok(String::from_utf8_lossy(self.take(len)?).into_owned())
            }
            t => Err(io::Error::new(io::ErrorKind::InvalidData, format!("bad string tag {t:#x} at {}", self.pos - 1))),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct TimingPoint { pub bpm: f64, pub offset: f64, pub inherited: bool }

#[derive(Debug, Clone, Default)]
pub struct BeatmapEntry {
    pub artist: String, pub artist_unicode: String, pub title: String, pub title_unicode: String,
    pub creator: String, pub version: String, pub audio_file: String, pub md5: String, pub osu_file: String,
    pub ranked_status: u8, pub circles: i16, pub sliders: i16, pub spinners: i16, pub last_modified: i64,
    pub ar: f32, pub cs: f32, pub hp: f32, pub od: f32, pub slider_velocity: f64,
    /// per mode (std, taiko, catch, mania): (mods, stars)
    pub star_ratings: [Vec<(i32, f64)>; 4],
    pub drain_time: i32, pub total_time: i32, pub preview_time: i32,
    pub timing_points: Vec<TimingPoint>,
    pub beatmap_id: i32, pub set_id: i32, pub thread_id: i32, pub grades: [u8; 4],
    pub local_offset: i16, pub stack_leniency: f32, pub mode: u8,
    pub source: String, pub tags: String, pub online_offset: i16, pub title_font: String,
    pub unplayed: bool, pub last_played: i64, pub osz2: bool, pub folder: String, pub last_checked: i64,
    pub ignore_sound: bool, pub ignore_skin: bool, pub disable_storyboard: bool, pub disable_video: bool,
    pub visual_override: bool, pub last_modified2: i32, pub mania_scroll_speed: u8,
}

#[derive(Debug, Default)]
pub struct OsuDb {
    pub version: i32,
    pub folder_count: i32,
    pub account_unlocked: bool,
    pub unlock_date: i64,
    pub player: String,
    pub beatmaps: Vec<BeatmapEntry>,
    pub permissions: i32,
}

/// Star-rating pairs are tagged: 0x08 int, then 0x0d double (older) or 0x0c float (>= 20250108).
fn stars(r: &mut Reader) -> R<Vec<(i32, f64)>> {
    (0..r.i32()?).map(|_| {
        r.u8()?; let mods = r.i32()?;
        let v = match r.u8()? { 0x0c => r.f32()? as f64, _ => r.f64()? };
        Ok((mods, v))
    }).collect()
}

fn beatmap(r: &mut Reader, version: i32) -> R<BeatmapEntry> {
    let mut e = BeatmapEntry::default();
    if version < 20191106 { r.i32()?; } // entry byte size, dropped in later versions
    e.artist = r.string()?; e.artist_unicode = r.string()?; e.title = r.string()?; e.title_unicode = r.string()?;
    e.creator = r.string()?; e.version = r.string()?; e.audio_file = r.string()?; e.md5 = r.string()?; e.osu_file = r.string()?;
    e.ranked_status = r.u8()?; e.circles = r.i16()?; e.sliders = r.i16()?; e.spinners = r.i16()?; e.last_modified = r.i64()?;
    if version < 20140609 { e.ar = r.u8()? as f32; e.cs = r.u8()? as f32; e.hp = r.u8()? as f32; e.od = r.u8()? as f32; }
    else { e.ar = r.f32()?; e.cs = r.f32()?; e.hp = r.f32()?; e.od = r.f32()?; }
    e.slider_velocity = r.f64()?;
    if version >= 20140609 { for m in 0..4 { e.star_ratings[m] = stars(r)?; } }
    e.drain_time = r.i32()?; e.total_time = r.i32()?; e.preview_time = r.i32()?;
    for _ in 0..r.i32()? { e.timing_points.push(TimingPoint { bpm: r.f64()?, offset: r.f64()?, inherited: !r.bool()? }); }
    e.beatmap_id = r.i32()?; e.set_id = r.i32()?; e.thread_id = r.i32()?;
    for g in &mut e.grades { *g = r.u8()?; }
    e.local_offset = r.i16()?; e.stack_leniency = r.f32()?; e.mode = r.u8()?;
    e.source = r.string()?; e.tags = r.string()?; e.online_offset = r.i16()?; e.title_font = r.string()?;
    e.unplayed = r.bool()?; e.last_played = r.i64()?; e.osz2 = r.bool()?; e.folder = r.string()?; e.last_checked = r.i64()?;
    e.ignore_sound = r.bool()?; e.ignore_skin = r.bool()?; e.disable_storyboard = r.bool()?; e.disable_video = r.bool()?; e.visual_override = r.bool()?;
    if version < 20140609 { r.i16()?; }
    e.last_modified2 = r.i32()?; e.mania_scroll_speed = r.u8()?;
    Ok(e)
}

pub fn parse_osu_db(b: &[u8]) -> R<OsuDb> {
    let mut r = Reader::new(b);
    let mut db = OsuDb { version: r.i32()?, folder_count: r.i32()?, account_unlocked: r.bool()?, unlock_date: r.i64()?, player: r.string()?, ..Default::default() };
    for _ in 0..r.i32()? { db.beatmaps.push(beatmap(&mut r, db.version)?); }
    db.permissions = r.i32()?;
    if r.remaining() != 0 { return Err(io::Error::new(io::ErrorKind::InvalidData, format!("{} trailing bytes", r.remaining()))); }
    Ok(db)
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

#[derive(Debug, Clone, Default)]
pub struct Score {
    pub mode: u8, pub version: i32, pub beatmap_md5: String, pub player: String, pub replay_md5: String,
    pub n300: i16, pub n100: i16, pub n50: i16, pub geki: i16, pub katu: i16, pub miss: i16,
    pub score: i32, pub max_combo: i16, pub perfect: bool, pub mods: i32,
    pub timestamp_ticks: i64, pub online_id: i64, pub target_practice_acc: Option<f64>,
}

/// (version, (beatmap md5, scores)); online id is i64 since 20140721, i32 from 20121008.
pub fn parse_scores(b: &[u8]) -> R<(i32, Vec<(String, Vec<Score>)>)> {
    let mut r = Reader::new(b);
    let version = r.i32()?;
    let mut out = vec![];
    for _ in 0..r.i32()? {
        let md5 = r.string()?;
        let mut v = vec![];
        for _ in 0..r.i32()? {
            let mut s = Score { mode: r.u8()?, version: r.i32()?, beatmap_md5: r.string()?, player: r.string()?, replay_md5: r.string()?, ..Default::default() };
            s.n300 = r.i16()?; s.n100 = r.i16()?; s.n50 = r.i16()?; s.geki = r.i16()?; s.katu = r.i16()?; s.miss = r.i16()?;
            s.score = r.i32()?; s.max_combo = r.i16()?; s.perfect = r.bool()?; s.mods = r.i32()?;
            r.string()?; // hp graph (always empty in practice)
            s.timestamp_ticks = r.i64()?;
            r.i32()?; // always -1
            s.online_id = if s.version >= 20140721 { r.i64()? } else { r.i32()? as i64 };
            if s.mods & (1 << 23) != 0 { s.target_practice_acc = Some(r.f64()?); }
            v.push(s);
        }
        out.push((md5, v));
    }
    Ok((version, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(x: &str) -> Vec<u8> { let mut v = vec![0x0b, x.len() as u8]; v.extend(x.as_bytes()); v }

    #[test]
    fn strings() {
        let mut b = vec![0u8]; b.extend(s("héy")); // len byte counts UTF-8 bytes
        b[2] = "héy".len() as u8;
        let mut r = Reader::new(&b);
        assert_eq!(r.string().unwrap(), "");
        assert_eq!(r.string().unwrap(), "héy");
    }

    #[test]
    fn collections_roundtrip() {
        let mut b = 20260924i32.to_le_bytes().to_vec();
        b.extend(1i32.to_le_bytes()); b.extend(s("fav")); b.extend(2i32.to_le_bytes()); b.extend(s("aa")); b.extend(s("bb"));
        assert_eq!(parse_collections(&b).unwrap().1, vec![("fav".into(), vec!["aa".into(), "bb".into()])]);
    }

    #[test]
    fn scores_roundtrip() {
        let mut b = 20260924i32.to_le_bytes().to_vec();
        b.extend(1i32.to_le_bytes()); b.extend(s("md5")); b.extend(1i32.to_le_bytes());
        b.push(0); b.extend(20260924i32.to_le_bytes()); b.extend(s("md5")); b.extend(s("me")); b.extend(s("rep"));
        for x in [300i16, 10, 5, 20, 8, 1] { b.extend(x.to_le_bytes()); }
        b.extend(123456i32.to_le_bytes()); b.extend(400i16.to_le_bytes()); b.push(0);
        b.extend((1i32 << 23).to_le_bytes()); b.push(0);
        b.extend(7i64.to_le_bytes()); b.extend((-1i32).to_le_bytes()); b.extend(99i64.to_le_bytes()); b.extend(0.5f64.to_le_bytes());
        let (_, v) = parse_scores(&b).unwrap();
        let sc = &v[0].1[0];
        assert_eq!((sc.n300, sc.score, sc.online_id, sc.target_practice_acc), (300, 123456, 99, Some(0.5)));
    }
}
