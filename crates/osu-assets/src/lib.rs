//! Reads stable's built-in assets (default skin, samples, fonts, GLSL) from the user's own install at runtime.
//! They live as a .NET `.resources` blob embedded in `osu!ui.dll` / `osu!gameplay.dll` / `osu!seasonal.dll`; nothing is copied or shipped.
use std::{collections::HashMap, io, path::Path};

const MAGIC: [u8; 4] = [0xCE, 0xCA, 0xEF, 0xBE];
const PNG_SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

pub struct Resources {
    data: Vec<u8>,
    /// name -> (start, end) byte range of the entry payload (type code already skipped)
    entries: HashMap<String, (usize, usize)>,
}

pub struct Image { pub w: u32, pub h: u32, pub rgba: Vec<u8> }

struct Cur<'a> { b: &'a [u8], p: usize }
impl Cur<'_> {
    fn u8(&mut self) -> Option<u8> { let v = *self.b.get(self.p)?; self.p += 1; Some(v) }
    fn i32(&mut self) -> Option<i32> { let v = i32::from_le_bytes(self.b.get(self.p..self.p + 4)?.try_into().ok()?); self.p += 4; Some(v) }
    fn v7(&mut self) -> Option<usize> {
        let (mut v, mut s) = (0usize, 0);
        loop { let b = self.u8()?; v |= ((b & 0x7f) as usize) << s; if b & 0x80 == 0 { return Some(v) } s += 7; if s > 28 { return None } }
    }
    fn skip_str(&mut self) -> Option<()> { let n = self.v7()?; self.p = self.p.checked_add(n)?; Some(()) }
}

impl Resources {
    /// Open a DLL/EXE and parse the first embedded `.resources` blob (ResourceReader v2 layout).
    /// shortcut: finds the blob by scanning for its 0xBEEFCACE magic instead of walking the CLI manifest-resource table; fine for stable's DLLs (one blob each).
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let data = std::fs::read(path)?;
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "no valid .resources blob");
        let mut from = 0;
        while let Some(i) = data[from..].windows(4).position(|w| w == MAGIC) {
            let base = from + i;
            if let Some(entries) = Self::parse(&data, base) { return Ok(Self { data, entries }) }
            from = base + 1;
        }
        Err(bad())
    }

    fn parse(d: &[u8], base: usize) -> Option<HashMap<String, (usize, usize)>> {
        let mut c = Cur { b: d, p: base + 4 };
        if c.i32()? != 1 { return None }                       // header version
        let skip = c.i32()? as usize; c.p = c.p.checked_add(skip)?;
        if c.i32()? != 2 { return None }                       // resource set version
        let (count, ntypes) = (c.i32()? as usize, c.i32()? as usize);
        if count > 1_000_000 || ntypes > 10_000 { return None }
        for _ in 0..ntypes { c.skip_str()? }
        c.p = base + ((c.p - base + 7) & !7);                  // 8-byte align relative to the stream start
        c.p += count * 4;                                      // name hashes
        let name_pos = c.p; c.p += count * 4;
        let data_start = base + c.i32()? as usize;
        let names = c.p;
        let mut raw: Vec<(String, usize)> = Vec::with_capacity(count);
        for i in 0..count {
            let off = i32::from_le_bytes(d.get(name_pos + i * 4..name_pos + i * 4 + 4)?.try_into().ok()?) as usize;
            let mut n = Cur { b: d, p: names + off };
            let len = n.v7()?;
            let s = d.get(n.p..n.p + len)?;
            let name = String::from_utf16(&s.chunks_exact(2).map(|x| u16::from_le_bytes([x[0], x[1]])).collect::<Vec<_>>()).ok()?;
            n.p += len;
            raw.push((name, data_start + n.i32()? as usize));
        }
        let mut starts: Vec<usize> = raw.iter().map(|r| r.1).collect();
        starts.sort_unstable();
        let mut out = HashMap::with_capacity(count);
        for (name, at) in raw {
            let mut e = Cur { b: d, p: at };
            let code = e.v7()?;
            let (s, end) = match code {
                0x20 | 0x21 => { let n = e.i32()? as usize; (e.p, e.p + n) }  // byte[] / stream: i32 length prefix
                _ => (e.p, starts.iter().find(|&&x| x > at).copied().unwrap_or(d.len())), // serialized object: runs to the next entry
            };
            if end > d.len() || s > end { return None }
            out.insert(name, (s, end));
        }
        Some(out)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> { self.entries.keys().map(String::as_str) }

    /// Raw payload (byte[] / stream bytes, or the serialized object for bitmaps).
    pub fn bytes(&self, name: &str) -> Option<&[u8]> { self.entries.get(name).map(|&(s, e)| &self.data[s..e]) }

    /// PNG file bytes of a `System.Drawing.Bitmap` entry (stable stores them as BinaryFormatter blobs wrapping a PNG).
    /// shortcut: scans for the PNG signature/IEND; the 16 non-PNG bitmaps (BMP etc.) return None.
    pub fn png(&self, name: &str) -> Option<&[u8]> {
        let b = self.bytes(name)?;
        let i = b.windows(8).position(|w| w == PNG_SIG)?;
        let j = b[i..].windows(4).rposition(|w| w == b"IEND")?;
        b.get(i..i + j + 8)
    }

    pub fn image(&self, name: &str) -> Option<Image> { decode_png(self.png(name)?) }
}

pub fn decode_png(bytes: &[u8]) -> Option<Image> {
    let mut dec = png::Decoder::new(bytes);
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    Some(Image { w: info.width, h: info.height, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dll(n: &str) -> Option<Resources> {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)").join(n);
        p.exists().then(|| Resources::open(p).expect("parse"))
    }

    #[test]
    fn real_install() {
        let Some(g) = dll("osu!gameplay.dll") else { return };
        assert_eq!(g.names().count(), 456);
        let hc = g.image("hitcircle").unwrap();
        assert_eq!((hc.w, hc.h), (128, 128));
        assert_eq!(g.image("hitcircle@2x").unwrap().w, 256);
        assert_eq!(g.image("sliderfollowcircle").unwrap().w, 259);
        assert!(g.bytes("normal-hitnormal").unwrap().len() > 100_000);
        let ui = dll("osu!ui.dll").unwrap();
        assert_eq!(ui.names().count(), 727);
        assert!(std::str::from_utf8(ui.bytes("sh_Texture_fs").unwrap()).unwrap().contains("texture2D(m_Sampler"));
        assert_eq!(dll("osu!seasonal.dll").unwrap().names().count(), 5);
    }

    #[test]
    fn bitmap_png_count() {
        let Some(g) = dll("osu!gameplay.dll") else { return };
        let (mut png, mut other) = (0, 0);
        for n in g.names().map(str::to_owned).collect::<Vec<_>>() {
            if g.bytes(&n).is_some_and(|b| b.windows(8).any(|w| w == PNG_SIG)) { assert!(g.image(&n).is_some(), "{n}"); png += 1 } else { other += 1 }
        }
        assert!(png > 250, "png={png} other={other}");
    }
}
