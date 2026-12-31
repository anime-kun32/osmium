//! Reads stable's built-in assets (default skin, samples, fonts, GLSL). They live as a .NET `.resources` blob embedded in `osu!ui.dll` /
//! `osu!gameplay.dll` / `osu!seasonal.dll`; the first two are copied from the user's install into the `assets` folder, see `local`.
pub mod ffmpeg;
pub mod loc;
pub mod local;
pub use local::{game_build, game_version};

/// The built-in resources from the `assets` folder: `[osu!gameplay, osu!ui]` (stable's lookup order). The files are read once per run.
/// A child process (ffmpeg, helpers) that never opens a console window of its own: osmium is a GUI program on Windows, so a console
/// child would get a new window.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut c = match ffmpeg::path(program.as_ref()) {
        Some(p) => std::process::Command::new(p),
        None => std::process::Command::new(program),
    };
    // CREATE_NO_WINDOW
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    c
}

/// An environment variable with surrounding whitespace and one pair of quotes removed (cmd's `set X="C:\a b" && osmium` keeps both the
/// quotes and the space before `&&` in the value); `None` when unset or empty.
pub fn env_var(name: &str) -> Option<String> {
    let v = std::env::var(name).ok()?;
    let t = v.trim();
    let t = t
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(t)
        .trim();
    (!t.is_empty()).then(|| t.to_owned())
}

#[test]
fn env_var_strips_cmd_quotes() {
    std::env::set_var("OSM_TEST_ENV", "\"C:\\Users\\a\\osu!\" ");
    assert_eq!(
        env_var("OSM_TEST_ENV").as_deref(),
        Some("C:\\Users\\a\\osu!")
    );
    std::env::set_var("OSM_TEST_ENV", " ");
    assert_eq!(env_var("OSM_TEST_ENV"), None);
}

/// The temp folder (`std::env::temp_dir`, which the browser build lacks: there it is the page storage's `/tmp`).
pub fn temp_dir() -> std::path::PathBuf {
    #[cfg(target_os = "wasi")]
    return "/tmp".into();
    #[cfg(not(target_os = "wasi"))]
    std::env::temp_dir()
}

/// A moment in local time: year, month 1-12, day 1-31, weekday 0-6 (Sunday = 0), hour, minute, second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub weekday: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
}

/// Unix seconds `secs` in the local time zone.
#[cfg(not(target_os = "cafe"))]
pub fn local_time(secs: i64) -> LocalTime {
    let secs = secs as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    #[cfg(any(unix, target_os = "wasi"))]
    unsafe {
        libc::localtime_r(&secs, &mut tm)
    };
    #[cfg(windows)]
    unsafe {
        libc::localtime_s(&mut tm, &secs)
    };
    LocalTime {
        year: tm.tm_year + 1900,
        month: tm.tm_mon + 1,
        day: tm.tm_mday,
        weekday: tm.tm_wday,
        hour: tm.tm_hour,
        minute: tm.tm_min,
        second: tm.tm_sec,
    }
}

/// Wii U: the console clock is already local time (no time zone), so the seconds are only split into a date.
#[cfg(target_os = "cafe")]
pub fn local_time(secs: i64) -> LocalTime {
    calendar(secs)
}

/// The current local time.
pub fn local_now() -> LocalTime {
    local_time(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64),
    )
}

/// Unix seconds split into a proleptic Gregorian date and time, no time zone.
#[cfg_attr(not(target_os = "cafe"), allow(dead_code))]
fn calendar(secs: i64) -> LocalTime {
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // days → civil date, counted from 0000-03-01 so the leap day ends each 400-year era
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    LocalTime {
        year: (yoe + era * 400 + i64::from(month <= 2)) as i32,
        month: month as i32,
        day: (doy - (153 * mp + 2) / 5 + 1) as i32,
        weekday: (days + 4).rem_euclid(7) as i32, // 1970-01-01 was a Thursday
        hour: (rem / 3600) as i32,
        minute: (rem / 60 % 60) as i32,
        second: (rem % 60) as i32,
    }
}

#[cfg(test)]
#[test]
fn calendar_splits_unix_seconds() {
    let t = |year, month, day, weekday, hour, minute, second| LocalTime {
        year,
        month,
        day,
        weekday,
        hour,
        minute,
        second,
    };
    assert_eq!(calendar(0), t(1970, 1, 1, 4, 0, 0, 0));
    assert_eq!(calendar(951_782_400 + 3_723), t(2000, 2, 29, 2, 1, 2, 3));
    assert_eq!(calendar(1_767_225_599), t(2025, 12, 31, 3, 23, 59, 59));
}

pub fn builtin() -> Vec<Resources> {
    static DLLS: std::sync::OnceLock<[&'static [u8]; 2]> = std::sync::OnceLock::new();
    DLLS.get_or_init(|| {
        ["osu!gameplay.dll", "osu!ui.dll"].map(|f| &*Box::leak(local::read(f).into_boxed_slice()))
    })
    .iter()
    .map(|d| Resources::embedded(d))
    .collect()
}

pub mod import;
pub mod osz2;
pub mod skin;
pub mod trash;
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

const MAGIC: [u8; 4] = [0xCE, 0xCA, 0xEF, 0xBE];
const PNG_SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

pub struct Resources {
    data: std::borrow::Cow<'static, [u8]>,
    /// name -> (start, end) byte range of the entry payload (type code already skipped)
    entries: HashMap<String, (usize, usize)>,
}

pub struct Image {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

struct Cur<'a> {
    b: &'a [u8],
    p: usize,
}
impl Cur<'_> {
    fn u8(&mut self) -> Option<u8> {
        let v = *self.b.get(self.p)?;
        self.p += 1;
        Some(v)
    }
    fn i32(&mut self) -> Option<i32> {
        let v = i32::from_le_bytes(self.b.get(self.p..self.p + 4)?.try_into().ok()?);
        self.p += 4;
        Some(v)
    }
    fn v7(&mut self) -> Option<usize> {
        let (mut v, mut s) = (0usize, 0);
        loop {
            let b = self.u8()?;
            v |= ((b & 0x7f) as usize) << s;
            if b & 0x80 == 0 {
                return Some(v);
            }
            s += 7;
            if s > 28 {
                return None;
            }
        }
    }
    fn skip_str(&mut self) -> Option<()> {
        let n = self.v7()?;
        self.p = self.p.checked_add(n)?;
        Some(())
    }
}

impl Resources {
    /// Open a DLL/EXE and parse the first embedded `.resources` blob (ResourceReader v2 layout).
    /// shortcut: finds the blob by scanning for its 0xBEEFCACE magic instead of walking the CLI manifest-resource table; fine for stable's DLLs (one blob each).
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::all(std::fs::read(path)?)
            .into_iter()
            .next()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no valid .resources blob"))
    }

    /// Every valid `.resources` blob in a PE image (found by their magic).
    pub fn all(data: Vec<u8>) -> Vec<Self> {
        let mut found = vec![];
        let mut from = 0;
        while let Some(i) = data[from..].windows(4).position(|w| w == MAGIC) {
            let base = from + i;
            if let Some(entries) = Self::parse(&data, base) {
                found.push(entries)
            }
            from = base + 1;
        }
        found
            .into_iter()
            .map(|entries| Self {
                data: data.clone().into(),
                entries,
            })
            .collect()
    }

    /// The first `.resources` blob of a PE image kept for the whole run (no copy).
    pub fn embedded(data: &'static [u8]) -> Self {
        let base = data
            .windows(4)
            .position(|w| w == MAGIC)
            .expect("no .resources blob");
        Self {
            data: data.into(),
            entries: Self::parse(data, base).expect("bad .resources blob"),
        }
    }

    /// A string entry (type code 1: 7-bit length + UTF-8).
    pub fn string(&self, name: &str) -> Option<String> {
        let &(s, _) = self.entries.get(name)?;
        let mut c = Cur {
            b: &self.data,
            p: s,
        };
        let n = c.v7()?;
        String::from_utf8(self.data.get(c.p..c.p + n)?.to_vec()).ok()
    }

    fn parse(d: &[u8], base: usize) -> Option<HashMap<String, (usize, usize)>> {
        let mut c = Cur { b: d, p: base + 4 };
        if c.i32()? != 1 {
            return None;
        } // header version
        let skip = c.i32()? as usize;
        c.p = c.p.checked_add(skip)?;
        if c.i32()? != 2 {
            return None;
        } // resource set version
        let (count, ntypes) = (c.i32()? as usize, c.i32()? as usize);
        if count > 1_000_000 || ntypes > 10_000 {
            return None;
        }
        for _ in 0..ntypes {
            c.skip_str()?
        }
        c.p = base + ((c.p - base + 7) & !7); // 8-byte align relative to the stream start
        c.p += count * 4; // name hashes
        let name_pos = c.p;
        c.p += count * 4;
        let data_start = base + c.i32()? as usize;
        let names = c.p;
        let mut raw: Vec<(String, usize)> = Vec::with_capacity(count);
        for i in 0..count {
            let off = i32::from_le_bytes(
                d.get(name_pos + i * 4..name_pos + i * 4 + 4)?
                    .try_into()
                    .ok()?,
            ) as usize;
            let mut n = Cur {
                b: d,
                p: names + off,
            };
            let len = n.v7()?;
            let s = d.get(n.p..n.p + len)?;
            let name = String::from_utf16(
                &s.as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&x| u16::from_le_bytes(x))
                    .collect::<Vec<_>>(),
            )
            .ok()?;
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
                0x20 | 0x21 => {
                    let n = e.i32()? as usize;
                    (e.p, e.p + n)
                } // byte[] / stream: i32 length prefix
                _ => (
                    e.p,
                    starts.iter().find(|&&x| x > at).copied().unwrap_or(d.len()),
                ), // serialized object: runs to the next entry
            };
            if end > d.len() || s > end {
                return None;
            }
            out.insert(name, (s, end));
        }
        Some(out)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// Raw payload (byte[] / stream bytes, or the serialized object for bitmaps); an add-on's replacement (`set_override`) comes first.
    pub fn bytes(&self, name: &str) -> Option<&[u8]> {
        overridden(name).or_else(|| self.entries.get(name).map(|&(s, e)| &self.data[s..e]))
    }

    /// PNG file bytes of a `System.Drawing.Bitmap` entry (stable stores them as BinaryFormatter blobs wrapping a PNG).
    /// shortcut: scans for the PNG signature/IEND; the 16 non-PNG bitmaps (BMP etc.) return None.
    pub fn png(&self, name: &str) -> Option<&[u8]> {
        let b = self.bytes(name)?;
        let i = b.windows(8).position(|w| w == PNG_SIG)?;
        let j = b[i..].windows(4).rposition(|w| w == b"IEND")?;
        b.get(i..i + j + 8)
    }

    pub fn image(&self, name: &str) -> Option<Image> {
        decode_png(self.png(name)?)
    }

    /// JPEG bytes of a `System.Drawing.Bitmap` entry stored as a JPEG (the `menu-background*` blobs).
    pub fn jpeg(&self, name: &str) -> Option<&[u8]> {
        let b = self.bytes(name)?;
        let i = b.windows(3).position(|w| w == [0xFF, 0xD8, 0xFF])?;
        let j = b
            .iter()
            .rposition(|&x| x == 0xD9)
            .filter(|&j| b[j - 1] == 0xFF)?;
        b.get(i..=j)
    }

    /// PNG- or JPEG-backed bitmap entry.
    pub fn image_any(&self, name: &str) -> Option<Image> {
        self.image(name).or_else(|| decode_jpeg(self.jpeg(name)?))
    }
}

/// Add-on replacements of built-in entries (name -> file bytes: PNG / JPEG for images, WAV / OGG / MP3 for samples, TTF for fonts,
/// GLSL text for shaders). Kept for the whole run: a replaced entry's bytes are borrowed like the DLL's own (`bytes`).
static OVERRIDES: std::sync::RwLock<Option<HashMap<String, &'static [u8]>>> =
    std::sync::RwLock::new(None);

/// What replaces the entry `name` now, if anything.
pub fn overridden(name: &str) -> Option<&'static [u8]> {
    let o = OVERRIDES.read().unwrap();
    let m = o.as_ref()?;
    m.get(name).or_else(|| m.get(&name.to_lowercase())).copied()
}

/// Replace the built-in entry `name` (also matched lowercased) with `bytes`, or put it back (`None`). The bytes are leaked: every
/// replacement stays in memory for the run, so add-ons (re)loading the same file many times grow it.
/// shortcut: leaked rather than reference-counted, because `bytes` hands out `&[u8]` tied to the `Resources`; fine for one load per start / reload.
pub fn set_override(name: &str, bytes: Option<Vec<u8>>) {
    let mut o = OVERRIDES.write().unwrap();
    let m = o.get_or_insert_default();
    match bytes {
        Some(b) => {
            m.insert(name.to_string(), Box::leak(b.into_boxed_slice()));
        }
        None => {
            m.remove(name);
        }
    }
}

/// Whether the built-in entry `name` is replaced now (`set_override`).
pub fn has_override(name: &str) -> bool {
    overridden(name).is_some()
}

/// Whether `bytes` is what replaces the built-in entry `name` now.
pub fn override_is(name: &str, bytes: &[u8]) -> bool {
    overridden(name).is_some_and(|b| b[..] == *bytes)
}

/// Drop every replacement (`set_override`).
pub fn clear_overrides() {
    *OVERRIDES.write().unwrap() = None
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
        png::ColorType::Rgb => buf
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    Some(Image {
        w: info.width,
        h: info.height,
        rgba,
    })
}

static MAX_TEXTURE_SIZE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);
/// GL_MAX_TEXTURE_SIZE: decoded images are cut down to it.
pub fn set_max_texture_size(n: u32) {
    MAX_TEXTURE_SIZE.store(n.max(1), std::sync::atomic::Ordering::Relaxed)
}

/// PNG or JPEG data; like stable's textures, only the top-left GL_MAX_TEXTURE_SIZE square is kept (a 40000 px tall hold body is cut).
pub fn decode_any(b: &[u8]) -> Option<Image> {
    decode_png(b).or_else(|| decode_jpeg(b)).map(|i| {
        crop_to(
            i,
            MAX_TEXTURE_SIZE.load(std::sync::atomic::Ordering::Relaxed),
        )
    })
}

fn crop_to(i: Image, m: u32) -> Image {
    if i.w <= m && i.h <= m {
        return i;
    }
    let (w, h) = (i.w.min(m), i.h.min(m));
    let rgba = i
        .rgba
        .chunks_exact(i.w as usize * 4)
        .take(h as usize)
        .flat_map(|r| &r[..w as usize * 4])
        .copied()
        .collect();
    Image { w, h, rgba }
}

pub fn decode_jpeg(bytes: &[u8]) -> Option<Image> {
    let mut d = jpeg_decoder::Decoder::new(bytes);
    let px = d.decode().ok()?;
    let i = d.info()?;
    let rgba = match i.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => px
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        jpeg_decoder::PixelFormat::L8 => px.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        _ => return None,
    };
    Some(Image {
        w: i.width as u32,
        h: i.height as u32,
        rgba,
    })
}

/// Result of a skin lookup: the image plus its scale (2 = an `@2x` file, sprites are drawn at half size).
pub struct Found {
    pub img: Image,
    pub scale: u32,
    pub source: Source,
}
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Source {
    Beatmap,
    Skin,
    Builtin,
}

/// Texture lookup like stable's: beatmap folder (flag 4) -> user skin folder (flag 2)
/// -> built-in resources (flag 1). On disk each source tries `<name>@2x.png` first when `hires` (skin folder only, as in
/// stable), then `<name>.png`; names that already contain a '.' are used as-is (on disk PNG or JPEG data, e.g. a skin's `menu-background.jpg`).
/// shortcut: no .jpg fallback for extensionless names (stable also tries .jpg), built-in `@2x` preference assumed, no caching; add both when needed.
pub struct SkinLookup<'a> {
    pub beatmap_dir: Option<PathBuf>,
    pub skin_dir: Option<PathBuf>,
    pub builtin: &'a [&'a Resources],
    pub hires: bool,
}

impl SkinLookup<'_> {
    /// Animation frames: `<name>[-]0`, `<name>[-]1`, … while they exist, each frame looked up only in frame 0's
    /// source; used when frame 0's source ranks at least as high as plain `<name>`'s (beatmap > skin > built-in), else `[<name>]`.
    /// `hyphen`: frames are `name-N` (`hit300-0`) rather than `nameN` (`sliderb0`).
    pub fn frames(&self, name: &str, hyphen: bool) -> Vec<Found> {
        let dash = if hyphen { "-" } else { "" };
        let frame = |i: usize| match name.rfind('.') {
            Some(d) => format!("{}{dash}{i}{}", &name[..d], &name[d..]),
            None => format!("{name}{dash}{i}"),
        };
        let rank = |s: Source| match s {
            Source::Beatmap => 3,
            Source::Skin => 2,
            Source::Builtin => 1,
        };
        let first = self.find(&frame(0));
        let plain = self.find(name);
        match (first, plain) {
            (Some(f), p) if p.as_ref().is_none_or(|p| rank(f.source) >= rank(p.source)) => {
                let src = f.source;
                let mut out = vec![f];
                while let Some(n) = self.find_in(&frame(out.len()), src) {
                    out.push(n)
                }
                out
            }
            (_, Some(p)) => vec![p],
            _ => vec![],
        }
    }

    /// `find` among the sources in stable's flag mask (1 built-in, 2 skin, 4 beatmap).
    pub fn find_flags(&self, name: &str, flags: u8) -> Option<Found> {
        let only = SkinLookup {
            beatmap_dir: self.beatmap_dir.clone().filter(|_| flags & 4 != 0),
            skin_dir: self.skin_dir.clone().filter(|_| flags & 2 != 0),
            builtin: if flags & 1 != 0 { self.builtin } else { &[] },
            hires: self.hires,
        };
        only.find(name)
    }

    /// `find` restricted to one source.
    pub fn find_in(&self, name: &str, src: Source) -> Option<Found> {
        let only = SkinLookup {
            beatmap_dir: self.beatmap_dir.clone().filter(|_| src == Source::Beatmap),
            skin_dir: self.skin_dir.clone().filter(|_| src == Source::Skin),
            builtin: if src == Source::Builtin {
                self.builtin
            } else {
                &[]
            },
            hires: self.hires,
        };
        only.find(name)
    }

    pub fn find(&self, name: &str) -> Option<Found> {
        let file = |dir: &Path, hires: bool| {
            let f = if name.contains('.') {
                name.to_owned()
            } else {
                format!("{name}.png")
            };
            if hires {
                if let Some(i) = f.rfind('.') {
                    let p = dir.join(format!("{}@2x{}", &f[..i], &f[i..]));
                    if let Some(img) = read_ci(&p).and_then(|b| decode_any(&b)) {
                        return Some((img, 2));
                    }
                }
            }
            // a skin file named with `@2x` (e.g. skin.ini `KeyImage0: Receptor@2x`) is 2x too; beatmap files never are
            let p = dir.join(f);
            let scale =
                if self.skin_dir.as_deref() == Some(dir) && p.to_string_lossy().contains("@2x") {
                    2
                } else {
                    1
                };
            read_ci(&p).and_then(|b| decode_any(&b)).map(|i| (i, scale))
        };
        if let Some((img, scale)) = self.beatmap_dir.as_deref().and_then(|d| file(d, false)) {
            return Some(Found {
                img,
                scale,
                source: Source::Beatmap,
            });
        }
        if let Some((img, scale)) = self.skin_dir.as_deref().and_then(|d| file(d, self.hires)) {
            return Some(Found {
                img,
                scale,
                source: Source::Skin,
            });
        }
        for r in self.builtin {
            if self.hires {
                if let Some(img) = r.image_any(&format!("{name}@2x")) {
                    return Some(Found {
                        img,
                        scale: 2,
                        source: Source::Builtin,
                    });
                }
            }
            if let Some(img) = r.image_any(name) {
                return Some(Found {
                    img,
                    scale: 1,
                    source: Source::Builtin,
                });
            }
        }
        None
    }
}

/// A folder's file names: the exact ones, and the first of each lowercased (in listing order).
#[derive(Default)]
struct Listing {
    exact: std::collections::HashSet<String>,
    lower: HashMap<String, String>,
}

static LISTINGS: std::sync::Mutex<Option<HashMap<PathBuf, Arc<Listing>>>> =
    std::sync::Mutex::new(None);

/// Each folder is listed once, then every lookup in it (misses too) is answered without touching the disk: skins miss most of their
/// ~600 elements, and on the Wii U's SD card each listed entry is its own file-system call.
fn listing(dir: &Path) -> Arc<Listing> {
    if let Some(l) = LISTINGS.lock().unwrap().get_or_insert_default().get(dir) {
        return l.clone();
    }
    let mut l = Listing::default();
    for n in fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
    {
        l.lower.entry(n.to_lowercase()).or_insert_with(|| n.clone());
        l.exact.insert(n);
    }
    let l = Arc::new(l);
    LISTINGS
        .lock()
        .unwrap()
        .get_or_insert_default()
        .insert(dir.to_path_buf(), l.clone());
    l
}

/// Drop the remembered folder listings (call after the game adds, removes or renames files in a skin or beatmap folder).
pub fn forget_listings() {
    *LISTINGS.lock().unwrap() = None
}

/// The Songs folder in use, when it isn't the data folder's own (stable's `BeatmapManager.SongsDirectory`); set once at start-up.
static SONGS_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
/// Uses `dir` as the Songs folder for this run (only the first call counts).
pub fn set_songs_dir(dir: PathBuf) {
    let _ = SONGS_DIR.set(dir);
}
/// The Songs folder of the data folder `inst`: the one set at start-up, else `inst/Songs`.
pub fn songs_dir(inst: &Path) -> PathBuf {
    SONGS_DIR
        .get()
        .cloned()
        .unwrap_or_else(|| inst.join("Songs"))
}

/// A listed entry is a folder (a symlink: what it points at). Reads the type the listing already has; `path().is_dir()` asks the disk
/// again (an SD card round trip per entry on the Wii U).
pub fn entry_is_dir(e: &fs::DirEntry) -> bool {
    e.file_type()
        .is_ok_and(|t| t.is_dir() || t.is_symlink() && e.path().is_dir())
}

/// `forget_listings` when it goes out of scope (at every return of a function that changes folders).
pub(crate) struct ForgetListings;
impl Drop for ForgetListings {
    fn drop(&mut self) {
        forget_listings()
    }
}

/// `name` in `dir`: the exact name, else one matching it case-insensitively (skins and maps are made on Windows, e.g. `HitCircle.png`).
pub fn find_ci_name(dir: &Path, name: &str) -> Option<PathBuf> {
    let l = listing(dir);
    if l.exact.contains(name) {
        return Some(dir.join(name));
    }
    l.lower.get(&name.to_lowercase()).map(|n| dir.join(n))
}

/// The names in `dir` (unordered), from the remembered listing.
pub fn file_names(dir: &Path) -> Vec<String> {
    listing(dir).exact.iter().cloned().collect()
}

/// `p` with every component matched case-insensitively where the exact one is missing (Windows paths are case-insensitive: a skin's
/// `ScorePrefix: assets/score/score` finds its `Assets/score` folder).
pub fn resolve_ci(p: &Path) -> Option<PathBuf> {
    let (parent, name) = (p.parent()?, p.file_name()?.to_str()?);
    // (from the remembered listings: a missing folder lists empty, so only then is its own name matched)
    find_ci_name(parent, name)
        .or_else(|| find_ci_name(&resolve_ci(parent).filter(|q| q != parent)?, name))
}

/// Read a file, matching its path case-insensitively when the exact one is missing.
pub fn read_ci(p: &Path) -> Option<Vec<u8>> {
    fs::read(resolve_ci(p)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dll(n: &str) -> Option<Resources> {
        Some(builtin().swap_remove(if n == "osu!gameplay.dll" { 0 } else { 1 }))
    }

    #[test]
    fn real_install() {
        let Some(g) = dll("osu!gameplay.dll") else {
            return;
        };
        assert_eq!(g.names().count(), 456);
        let hc = g.image("hitcircle").unwrap();
        assert_eq!((hc.w, hc.h), (128, 128));
        assert_eq!(g.image("hitcircle@2x").unwrap().w, 256);
        assert_eq!(g.image("sliderfollowcircle").unwrap().w, 259);
        assert!(g.bytes("normal-hitnormal").unwrap().len() > 100_000);
        let ui = dll("osu!ui.dll").unwrap();
        assert_eq!(ui.names().count(), 727);
        assert!(std::str::from_utf8(ui.bytes("sh_Texture_fs").unwrap())
            .unwrap()
            .contains("texture2D(m_Sampler"));
    }

    #[test]
    fn skin_lookup_order() {
        let Some(g) = dll("osu!gameplay.dll") else {
            return;
        };
        let d = std::env::temp_dir().join("osm_skin_lookup_test");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let hc = g.png("hitcircle").unwrap();
        std::fs::write(d.join("hitcircle.png"), hc).unwrap();
        let r = [&g];
        let mut l = SkinLookup {
            beatmap_dir: None,
            skin_dir: Some(d.clone()),
            builtin: &r,
            hires: true,
        };
        let f = l.find("hitcircle").unwrap();
        assert_eq!((f.source, f.scale), (Source::Skin, 1));
        assert_eq!(l.find("hitcircleoverlay").unwrap().source, Source::Builtin);
        l.beatmap_dir = Some(d.clone());
        assert_eq!(l.find("hitcircle").unwrap().source, Source::Beatmap);
        assert!(l.find("no-such-sprite").is_none());
        // stable's source masks: 3 skips the beatmap folder, 1 is built-in only
        assert_eq!(l.find_flags("hitcircle", 3).unwrap().source, Source::Skin);
        assert_eq!(
            l.find_flags("hitcircle", 1).unwrap().source,
            Source::Builtin
        );
        assert_eq!(
            l.find_flags("hitcircle", 7).unwrap().source,
            Source::Beatmap
        );
        // frames stay in frame 0's source: a skin `sliderb0` alone does not pull built-in `sliderb1..9`
        l.beatmap_dir = None;
        std::fs::write(d.join("sliderb0.png"), hc).unwrap();
        // a file added to a folder that was already looked in is seen once the listings are dropped
        assert!(find_ci_name(&d, "SliderB0.png").is_none());
        forget_listings();
        assert!(find_ci_name(&d, "SliderB0.png").is_some_and(|p| p.ends_with("sliderb0.png")));
        let f = l.frames("sliderb", false);
        assert_eq!((f.len(), f[0].source), (1, Source::Skin));
        assert!(!l.frames("followpoint", true).is_empty());
        let c = crop_to(
            Image {
                w: 3,
                h: 3,
                rgba: (0..36).collect(),
            },
            2,
        );
        assert_eq!(
            (c.w, c.h, c.rgba),
            (
                2,
                2,
                vec![0, 1, 2, 3, 4, 5, 6, 7, 12, 13, 14, 15, 16, 17, 18, 19]
            )
        );
        // folder names match case-insensitively too
        std::fs::create_dir_all(d.join("Assets").join("Score")).unwrap();
        std::fs::write(d.join("Assets").join("Score").join("score-0.png"), hc).unwrap();
        forget_listings();
        assert!(l.find("assets/score/score-0").is_some());
        // a skin file named with @2x is 2x even when asked for by that name
        std::fs::write(d.join("key@2x.png"), hc).unwrap();
        forget_listings();
        assert_eq!(l.find("key@2x").unwrap().scale, 2);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn bitmap_png_count() {
        let Some(g) = dll("osu!gameplay.dll") else {
            return;
        };
        let (mut png, mut other) = (0, 0);
        for n in g.names().map(str::to_owned).collect::<Vec<_>>() {
            if g.bytes(&n)
                .is_some_and(|b| b.windows(8).any(|w| w == PNG_SIG))
            {
                assert!(g.image(&n).is_some(), "{n}");
                png += 1
            } else {
                other += 1
            }
        }
        assert!(png > 250, "png={png} other={other}");
    }

    #[test]
    fn menu_background_is_a_jpeg_blob() {
        let Some(u) = dll("osu!ui.dll") else { return };
        assert!(u.image("menu-background-4").is_none());
        let i = u.image_any("menu-background-4").expect("jpeg blob");
        assert_eq!((i.w, i.h), (1366, 768));
        assert_eq!(i.rgba.len(), 1366 * 768 * 4);
    }
}
