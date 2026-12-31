//! .osr reader. Header in stable's layout; data is a
//! plain `.lzma` stream (5-byte props + u64 size).
use crate::{Reader, Score};
use std::io;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub dt: i64,
    pub x: f32,
    pub y: f32,
    pub keys: i32,
}

#[derive(Debug, Default)]
pub struct Replay {
    pub score: Score,
    pub frames: Vec<Frame>,
    pub seed: Option<i32>,
    /// stable's "time|hp," samples (hp 0..1)
    pub hp_graph: String,
}

fn bad(m: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, m.to_string())
}

pub fn parse_replay(b: &[u8]) -> io::Result<Replay> {
    let mut r = Reader::new(b);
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
    let hp_graph = r.string()?;
    s.timestamp_ticks = r.i64()?;
    let len = r.i32()?;
    let mut rep = Replay::default();
    if len > 0 {
        let raw = r.bytes(len as usize)?;
        let mut text = Vec::new();
        lzma_rs::lzma_decompress(&mut &raw[..], &mut text)
            .map_err(|e| bad(&format!("lzma: {e}")))?;
        (rep.frames, rep.seed) = parse_frames(&String::from_utf8_lossy(&text));
    }
    s.online_id = if s.version >= 20140721 {
        r.i64()?
    } else {
        r.i32()? as i64
    };
    if s.mods & (1 << 23) != 0 {
        s.target_practice_acc = Some(r.f64()?);
    }
    rep.score = s;
    rep.hp_graph = hp_graph;
    Ok(rep)
}

/// "dt|x|y|keys," entries; the `-12345|0|0|seed` entry carries the rng seed (and is not a frame). Bad entries are skipped.
fn parse_frames(t: &str) -> (Vec<Frame>, Option<i32>) {
    let (mut v, mut seed) = (vec![], None);
    for e in t.split(',').filter(|e| !e.is_empty()) {
        let f: Vec<&str> = e.split('|').collect();
        if f.len() < 4 {
            continue;
        }
        let Ok(dt) = f[0].parse::<i64>() else {
            continue;
        };
        if dt == -12345 {
            seed = f[3].parse().ok();
            continue;
        }
        if let (Ok(x), Ok(y), Ok(keys)) = (f[1].parse(), f[2].parse(), f[3].parse()) {
            v.push(Frame { dt, x, y, keys });
        }
    }
    (v, seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(x: &str) -> Vec<u8> {
        let mut v = vec![0x0b, x.len() as u8];
        v.extend(x.as_bytes());
        v
    }

    #[test]
    fn frames_and_seed() {
        let (f, seed) = parse_frames("0|256|-500|0,16|100.5|20|5,x|1|2|3,-12345|0|0|777,");
        assert_eq!(
            f,
            vec![
                Frame {
                    dt: 0,
                    x: 256.0,
                    y: -500.0,
                    keys: 0
                },
                Frame {
                    dt: 16,
                    x: 100.5,
                    y: 20.0,
                    keys: 5
                }
            ]
        );
        assert_eq!(seed, Some(777));
    }

    #[test]
    fn full_replay_roundtrip() {
        // The .lzma blob is made by lzma-rs; stable's decoder reads the same 13-byte header layout.
        let mut z = Vec::new();
        lzma_rs::lzma_compress(&mut &b"0|1|2|1,5|3|4|0,-12345|0|0|42,"[..], &mut z).unwrap();
        let mut b = vec![0u8];
        b.extend(99999999i32.to_le_bytes());
        b.extend(s("md5"));
        b.extend(s("me"));
        b.extend(s("rep"));
        for x in [10i16, 2, 1, 0, 0, 3] {
            b.extend(x.to_le_bytes());
        }
        b.extend(5000i32.to_le_bytes());
        b.extend(12i16.to_le_bytes());
        b.push(1);
        b.extend(0i32.to_le_bytes());
        b.push(0);
        b.extend(9i64.to_le_bytes());
        b.extend((z.len() as i32).to_le_bytes());
        b.extend(&z);
        b.extend(1234i64.to_le_bytes());
        let r = parse_replay(&b).unwrap();
        assert_eq!(
            (r.score.n300, r.score.online_id, r.frames.len(), r.seed),
            (10, 1234, 2, Some(42))
        );
        assert_eq!(
            r.frames[1],
            Frame {
                dt: 5,
                x: 3.0,
                y: 4.0,
                keys: 0
            }
        );
    }
}
