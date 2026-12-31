//! Hitsounds: turns the judge's events into sample triggers following stable's rules and mixes them to PCM.
//! Ported parts: the audio engine (sample lookup, layered play, tick, sample table),
//! circle/spinner sets, sliders,
//! spinner. Shortcuts: all volumes are the timing point's (user volume settings = 100%), no DT/HT rate scaling, taiko/mania sets,
//! custom sample-file names, pre-v5 sample names and per-frame slider-loop re-selection are not handled.
use osm_assets::Resources;
use osm_beatmap::{
    judge::{self, Event, Judged, Part},
    slider::SliderInfo,
    Beatmap, Kind, TimingPoint,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

pub mod decode;
pub mod engine;
mod gsm;
mod stretch;
pub use engine::{output_devices, set_output, silence_all, AtomicU64, Engine, Mixer, Music};

pub const RATE: usize = 44100;

/// stable's VolumeUniversal / VolumeEffect / VolumeMusic (0..100, defaults 100 / 80 / 80); every `Mixer` applies them live.
pub static VOLUME: [std::sync::atomic::AtomicI32; 3] = [
    std::sync::atomic::AtomicI32::new(100),
    std::sync::atomic::AtomicI32::new(80),
    std::sync::atomic::AtomicI32::new(80),
];
pub const MASTER: usize = 0;
pub const EFFECT: usize = 1;
pub const MUSIC: usize = 2;

/// osmium's own: a factor over every channel (f32 bits), below 1 while the window is inactive (cfg VolumeInactive).
static FADE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1f32.to_bits());
pub fn set_fade(k: f32) {
    FADE.store(k.to_bits(), std::sync::atomic::Ordering::Relaxed)
}

/// Linear gain of channel `EFFECT` or `MUSIC`: channel × master / 100 as a 0..1 BASS volume (× osmium's `set_fade`).
pub fn gain(ch: usize) -> f32 {
    use std::sync::atomic::Ordering::Relaxed;
    (VOLUME[ch].load(Relaxed) * VOLUME[MASTER].load(Relaxed)) as f32 / 10000.0
        * f32::from_bits(FADE.load(Relaxed))
}

/// Stereo PCM at 44.1 kHz.
pub struct Sample {
    pub l: Vec<f32>,
    pub r: Vec<f32>,
    /// sample rate of the source file (spinner frequency modulation is relative to it)
    pub native_rate: u32,
}

impl Sample {
    /// Played back `k` times faster (BASS frequency × k; pitch and length change together).
    pub fn pitched(&self, k: f32) -> Sample {
        let (l, r) = resample(
            vec![self.l.clone(), self.r.clone()],
            (RATE as f32 * k) as u32,
        );
        Sample {
            l,
            r,
            native_rate: self.native_rate,
        }
    }
}

fn resample(ch: Vec<Vec<f32>>, rate: u32) -> (Vec<f32>, Vec<f32>) {
    let (l, r) = (ch[0].clone(), ch.get(1).unwrap_or(&ch[0]).clone());
    if rate as usize == RATE {
        return (l, r);
    }
    let n = (l.len() as f64 * RATE as f64 / rate as f64) as usize;
    let at = |v: &[f32], i: usize| {
        let p = i as f64 * rate as f64 / RATE as f64;
        let (a, f) = (p as usize, (p - p.floor()) as f32);
        v[a.min(v.len() - 1)] * (1.0 - f) + v[(a + 1).min(v.len() - 1)] * f
    };
    (
        (0..n).map(|i| at(&l, i)).collect(),
        (0..n).map(|i| at(&r, i)).collect(),
    )
}

/// RIFF/WAVE PCM (8/16/24/32-bit), float or GSM 6.10.
pub fn decode_wav(b: &[u8]) -> Option<Sample> {
    if b.len() < 12 || &b[..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let (mut i, mut fmt, mut data, mut fact) = (12, None, None, None);
    while i + 8 <= b.len() {
        let sz = u32::from_le_bytes(b[i + 4..i + 8].try_into().ok()?) as usize;
        let body = &b[i + 8..(i + 8 + sz).min(b.len())];
        match &b[i..i + 4] {
            b"fmt " if body.len() >= 16 => {
                fmt = Some((
                    u16::from_le_bytes([body[0], body[1]]),
                    u16::from_le_bytes([body[2], body[3]]) as usize,
                    u32::from_le_bytes(body[4..8].try_into().ok()?),
                    u16::from_le_bytes([body[14], body[15]]) as usize,
                ))
            }
            b"data" => data = Some(body),
            b"fact" if body.len() >= 4 => {
                fact = Some(u32::from_le_bytes(body[..4].try_into().ok()?) as usize)
            }
            _ => {}
        }
        i += 8 + sz + (sz & 1);
    }
    let ((tag, ch, rate, bits), data) = (fmt?, data?);
    // GSM (mono): the `fact` chunk's sample count, like Windows' codec
    if tag == 0x31 && ch == 1 && rate > 0 {
        let mut pcm = gsm::decode_wav49(data);
        pcm.truncate(fact.unwrap_or(usize::MAX));
        let (l, r) = resample(
            vec![pcm.iter().map(|&s| s as f32 / 32768.0).collect()],
            rate,
        );
        return Some(Sample {
            l,
            r,
            native_rate: rate,
        });
    }
    if ch == 0 || ch > 2 || rate == 0 || !(tag == 1 || tag == 3 || tag == 0xFFFE) {
        return None;
    }
    let bytes = bits / 8;
    let frame = ch * bytes;
    let n = data.len() / frame;
    let rd = |p: &[u8]| -> Option<f32> {
        Some(match (tag == 3, bits) {
            (_, 8) if tag != 3 => (p[0] as f32 - 128.0) / 128.0,
            (false, 16) => i16::from_le_bytes([p[0], p[1]]) as f32 / 32768.0,
            (false, 24) => (i32::from_le_bytes([0, p[0], p[1], p[2]]) >> 8) as f32 / 8388608.0,
            (false, 32) => i32::from_le_bytes(p[..4].try_into().ok()?) as f32 / 2147483648.0,
            (true, 32) => f32::from_le_bytes(p[..4].try_into().ok()?),
            _ => return None,
        })
    };
    let mut chans = vec![Vec::with_capacity(n); ch];
    for f in 0..n {
        for c in 0..ch {
            chans[c].push(rd(&data[f * frame + c * bytes..])?)
        }
    }
    let (l, r) = resample(chans, rate);
    Some(Sample {
        l,
        r,
        native_rate: rate,
    })
}

/// Anything else (mp3/ogg/ADPCM wav, see `decode`).
pub fn decode_compressed(b: &[u8]) -> Option<Sample> {
    let v = decode::Decoder::new(Box::new(std::io::Cursor::new(b.to_vec())))?.decode_all();
    if v.is_empty() {
        return None;
    }
    Some(Sample {
        l: v.iter().step_by(2).copied().collect(),
        r: v.iter().skip(1).step_by(2).copied().collect(),
        native_rate: RATE as u32,
    })
}

pub fn decode(b: &[u8]) -> Option<Sample> {
    decode_wav(b).or_else(|| decode_compressed(b))
}

/// Sample lookup: beatmap folder (custom index >= 1 only) -> skin folder -> built-in resources.
pub struct Bank<'a> {
    beatmap_dir: HashMap<String, PathBuf>,
    skin_dir: RefCell<HashMap<String, PathBuf>>,
    builtin: &'a [&'a Resources],
    cache: RefCell<HashMap<String, Option<Arc<Sample>>>>,
    /// the map is older than format v5 (set by `preload_map`): a sample missing from its folder is also looked for without its set
    /// prefix and index (`hitnormal.wav`)
    legacy: std::cell::Cell<bool>,
}

fn index(dir: Option<&Path>) -> HashMap<String, PathBuf> {
    dir.and_then(|d| std::fs::read_dir(d).ok())
        .map(|rd| {
            rd.flatten()
                .map(|e| (e.file_name().to_string_lossy().to_lowercase(), e.path()))
                .collect()
        })
        .unwrap_or_default()
}

impl<'a> Bank<'a> {
    pub fn new(
        beatmap_dir: Option<&Path>,
        skin_dir: Option<&Path>,
        builtin: &'a [&'a Resources],
    ) -> Self {
        Self {
            beatmap_dir: index(beatmap_dir),
            skin_dir: RefCell::new(index(skin_dir)),
            builtin,
            cache: Default::default(),
            legacy: Default::default(),
        }
    }
    /// Switch skins (Options > Skin): the skin folder changes and every cached sample is looked up again.
    pub fn set_skin_dir(&self, skin_dir: Option<&Path>) {
        *self.skin_dir.borrow_mut() = index(skin_dir);
        self.cache.borrow_mut().clear()
    }
    /// A beatmap folder's sample: a file that is there is the sample even when it can't be played (stable keeps the empty sound it
    /// gets), and one under 1 KiB is always silent; only a missing file falls through to the skin.
    fn file(dir: &HashMap<String, PathBuf>, stem: &str) -> Option<Arc<Sample>> {
        Self::found(dir, stem, None, 1024)
    }
    /// A skin's sample: likewise, so an empty or broken file (skins ship them to mute a sound) is silence, not the built-in sound.
    fn skin_file(dir: &HashMap<String, PathBuf>, stem: &str) -> Option<Arc<Sample>> {
        Self::found(dir, stem, None, 0)
    }
    /// An object's own sample file (`filename` in the map): that exact file when the name has an extension and it's there, else the
    /// name without its extension as .wav, .ogg, .mp3 (in that order, unlike the set samples' .wav, .mp3, .ogg).
    /// (A map older than v5 also tries the full name with each extension added.)
    fn object_file(&self, name: &str) -> Option<Arc<Sample>> {
        Self::load(
            Self::object_path(&self.beatmap_dir, name, self.legacy.get())?,
            1024,
        )
    }
    fn object_path<'d>(
        dir: &'d HashMap<String, PathBuf>,
        name: &str,
        legacy: bool,
    ) -> Option<&'d PathBuf> {
        let name = name.to_lowercase();
        let stem = match name.rfind('.') {
            Some(i) if i > 0 => &name[..i],
            _ => name.as_str(),
        };
        if let Some(p) = dir.get(&name).filter(|_| stem.len() < name.len()) {
            return Some(p);
        }
        ["wav", "ogg", "mp3"].iter().find_map(|e| {
            dir.get(&format!("{stem}.{e}"))
                .or_else(|| dir.get(&format!("{name}.{e}")).filter(|_| legacy))
        })
    }
    /// `stem` with .wav, .mp3, .ogg; with `alt`, each extension also tries `alt` before the next one.
    fn found(
        dir: &HashMap<String, PathBuf>,
        stem: &str,
        alt: Option<&str>,
        min_len: usize,
    ) -> Option<Arc<Sample>> {
        Self::load(
            ["wav", "mp3", "ogg"].iter().find_map(|e| {
                dir.get(&format!("{stem}.{e}"))
                    .or_else(|| dir.get(&format!("{}.{e}", alt?)))
            })?,
            min_len,
        )
    }
    fn load(p: &Path, min_len: usize) -> Option<Arc<Sample>> {
        let b = std::fs::read(p).unwrap_or_default();
        let silent = || Sample {
            l: vec![0.0],
            r: vec![0.0],
            native_rate: RATE as u32,
        };
        Some(Arc::new(if b.len() < min_len {
            silent()
        } else {
            decode(&b).unwrap_or_else(silent)
        }))
    }
    /// `{set}-{base}` with the custom-index suffix (>1) for the beatmap folder; e.g. `soft-hitnormal2`.
    pub fn find(&self, set: i32, base: &str, custom: i32) -> Option<Arc<Sample>> {
        let stem = format!("{}-{base}", set_name(set));
        let key = format!("{stem}#{custom}");
        if let Some(c) = self.cache.borrow().get(&key) {
            return c.clone();
        }
        let found = (custom >= 1)
            .then(|| {
                Self::found(
                    &self.beatmap_dir,
                    &format!(
                        "{stem}{}",
                        if custom > 1 {
                            custom.to_string()
                        } else {
                            String::new()
                        }
                    ),
                    self.legacy.get().then_some(base),
                    1024,
                )
            })
            .flatten()
            .or_else(|| self.named(&stem));
        self.cache.borrow_mut().insert(key, found.clone());
        found
    }
    /// A taiko play's hit sample `taiko-{set}-{base}`: the beatmap folder's (custom index ≥ 1, taiko maps only: a converted map's
    /// folder isn't asked), else the skin's, else the game's (whose drum set swaps normal and finish).
    pub fn taiko(&self, set: i32, base: &str, custom: i32, native: bool) -> Option<Arc<Sample>> {
        let stem = format!("taiko-{}-{base}", set_name(set));
        let key = format!("~{stem}#{custom}#{native}");
        if let Some(c) = self.cache.borrow().get(&key) {
            return c.clone();
        }
        let found = (native && custom >= 1)
            .then(|| {
                Self::found(
                    &self.beatmap_dir,
                    &format!(
                        "{stem}{}",
                        if custom > 1 {
                            custom.to_string()
                        } else {
                            String::new()
                        }
                    ),
                    self.legacy.get().then_some(base),
                    1024,
                )
            })
            .flatten()
            .or_else(|| Self::skin_file(&self.skin_dir.borrow(), &stem))
            .or_else(|| {
                let builtin = match stem.as_str() {
                    "taiko-drum-hitnormal" => "drum-hitfinish",
                    "taiko-drum-hitclap" => "drum-hitclap",
                    "taiko-drum-hitfinish" => "drum-hitnormal",
                    "taiko-drum-hitwhistle" => "drum-hitwhistle",
                    s => s,
                };
                self.builtin
                    .iter()
                    .find_map(|r| r.bytes(builtin))
                    .and_then(decode)
                    .map(Arc::new)
            });
        self.cache.borrow_mut().insert(key, found.clone());
        found
    }
    /// skin folder, then built-in (`spinnerspin`, `spinnerbonus`, ...). `a|b` = stable's `string[]` play: every name in the skin, then every name built in.
    pub fn named(&self, name: &str) -> Option<Arc<Sample>> {
        let key = format!("={name}");
        if let Some(c) = self.cache.borrow().get(&key) {
            return c.clone();
        }
        let found = Self::load_named(&self.skin_dir.borrow(), self.builtin, name);
        self.cache.borrow_mut().insert(key, found.clone());
        found
    }
    /// The beatmap folder's own copy of a universal sample (`.wav`/`.mp3`/`.ogg`), if any: play samples like `sectionpass`, `combobreak`
    /// or the countdown look there before the skin (a map can replace them, e.g. with silence). Empty when beatmap samples are ignored.
    pub fn map_file(&self, name: &str) -> Option<Arc<Sample>> {
        let key = format!("@{name}");
        if let Some(c) = self.cache.borrow().get(&key) {
            return c.clone();
        }
        let found = Self::file(&self.beatmap_dir, name);
        self.cache.borrow_mut().insert(key, found.clone());
        found
    }
    /// Beatmap folder, then skin, then built-in.
    pub fn map_named(&self, name: &str) -> Option<Arc<Sample>> {
        self.map_file(name).or_else(|| self.named(name))
    }
    /// The skin's own sample only, if it has one.
    pub fn skin_only(&self, name: &str) -> Option<Arc<Sample>> {
        Self::skin_file(&self.skin_dir.borrow(), name)
    }
    /// Built-in only (stable's source 1: the welcome / farewell voices for non-supporters).
    pub fn builtin(&self, name: &str) -> Option<Arc<Sample>> {
        let key = format!("!{name}");
        if let Some(c) = self.cache.borrow().get(&key) {
            return c.clone();
        }
        let found = Self::load_named(&HashMap::new(), self.builtin, name);
        self.cache.borrow_mut().insert(key, found.clone());
        found
    }
    fn load_named(
        skin_dir: &HashMap<String, PathBuf>,
        builtin: &[&Resources],
        name: &str,
    ) -> Option<Arc<Sample>> {
        name.split('|')
            .find_map(|n| Self::skin_file(skin_dir, n))
            // (a name can also be an image's, e.g. `menu-osu`: only an entry that decodes counts)
            .or_else(|| {
                name.split('|')
                    .find_map(|n| builtin.iter().find_map(|r| r.bytes(n).and_then(decode)))
                    .map(Arc::new)
            })
    }
    /// Decode `names` in parallel into the `named` cache: a first-use decode runs on the caller's thread.
    pub fn preload(&self, names: &[&str]) {
        let skin_dir = self.skin_dir.borrow();
        let (skin_dir, builtin) = (&*skin_dir, self.builtin);
        let names: Vec<&str> = names
            .iter()
            .copied()
            .filter(|n| !self.cache.borrow().contains_key(&format!("={n}")))
            .collect();
        let found: Vec<_> = std::thread::scope(|sc| {
            let hs: Vec<_> = names
                .iter()
                .map(|&n| sc.spawn(move || (n, Self::load_named(skin_dir, builtin, n))))
                .collect();
            hs.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        for (n, f) in found {
            self.cache.borrow_mut().insert(format!("={n}"), f);
        }
    }
    /// Decode everything `bm` can play, in parallel, before the play starts: the skin / built-in `{set}-{base}` samples, the spinner sounds, `failsound`,
    /// and the beatmap folder's custom-index files. A first use during play would decode on the game thread.
    pub fn preload_map(&self, bm: &Beatmap) {
        if self.legacy.replace(bm.format_version < 5) != self.legacy.get() {
            self.cache.borrow_mut().clear()
        }
        const BASES: [&str; 7] = [
            "hitnormal",
            "hitwhistle",
            "hitfinish",
            "hitclap",
            "slidertick",
            "sliderslide",
            "sliderwhistle",
        ];
        let stems: Vec<String> = ["normal", "soft", "drum"]
            .iter()
            .flat_map(|s| BASES.iter().map(move |b| format!("{s}-{b}")))
            .collect();
        let mut names: Vec<&str> = stems.iter().map(String::as_str).collect();
        names.extend(["spinnerspin", "spinnerbonus", "failsound"]);
        self.preload(&names);
        let mut customs: Vec<i32> = bm
            .timing_points
            .iter()
            .map(|p| p.sample_index)
            .chain(bm.hit_objects.iter().map(|h| h.sample.custom_index))
            .filter(|&c| c >= 1)
            .collect();
        customs.sort_unstable();
        customs.dedup();
        let (dir, legacy) = (&self.beatmap_dir, self.legacy.get());
        let found: Vec<_> = std::thread::scope(|sc| {
            let hs: Vec<_> = customs
                .iter()
                .flat_map(|&c| stems.iter().map(move |st| (c, st)))
                .map(|(c, st)| {
                    sc.spawn(move || {
                        (
                            format!("{st}#{c}"),
                            st,
                            Self::found(
                                dir,
                                &format!(
                                    "{st}{}",
                                    if c > 1 { c.to_string() } else { String::new() }
                                ),
                                st.split_once('-').map(|x| x.1).filter(|_| legacy),
                                1024,
                            ),
                        )
                    })
                })
                .collect();
            hs.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        for (key, st, f) in found {
            let f = f.or_else(|| self.named(st));
            self.cache.borrow_mut().insert(key, f);
        }
        // the map's own copies of the universal play samples (`map_file`)
        const UNIVERSAL: [&str; 15] = [
            "sectionpass",
            "sectionfail",
            "combobreak",
            "comboburst",
            "readys",
            "count3s",
            "count2s",
            "count1s",
            "count",
            "gos",
            "applause",
            "failsound",
            "pause-loop",
            "spinnerspin",
            "spinnerbonus",
        ];
        let found: Vec<_> = std::thread::scope(|sc| {
            let hs: Vec<_> = UNIVERSAL
                .iter()
                .map(|&n| sc.spawn(move || (n, Self::file(dir, n))))
                .collect();
            hs.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        for (n, f) in found {
            self.cache.borrow_mut().insert(format!("@{n}"), f);
        }
    }
}

/// Set None and Soft -> soft, Drum -> drum, everything else normal.
fn set_name(set: i32) -> &'static str {
    match set {
        0 | 2 => "soft",
        3 => "drum",
        _ => "normal",
    }
}

/// `rate`: playback speed and pitch (BASS frequency factor), 1 = as recorded.
pub struct Hit {
    pub t: f64,
    pub s: Arc<Sample>,
    pub vol: f32,
    pub pan: f32,
    pub rate: f32,
}
/// A looped sample played over `segs` (start ms, end ms, playback-rate factor); the read position carries over between segments.
pub struct Loop {
    pub s: Arc<Sample>,
    pub vol: f32,
    pub segs: Vec<(f64, f64, f32)>,
}
#[derive(Default)]
pub struct Mix {
    pub hits: Vec<Hit>,
    pub loops: Vec<Loop>,
    /// every layered hit sound played as (time, sound flags, set, addition set, custom index): what storyboard HitSound triggers match
    pub sounds: Vec<(f64, i32, i32, i32, i32)>,
}

/// stable (`Desc::create`): None or layered hit sounds force the Normal sample on (LayeredHitSounds defaults to on).
#[derive(Clone, Copy)]
struct Desc {
    sound: i32,
    set: i32,
    add: i32,
    custom: i32,
    vol: i32,
}
fn desc(sound: i32, set: i32, custom: i32, vol: i32, add: i32) -> Desc {
    Desc {
        sound: sound | 1,
        set,
        add,
        custom,
        vol,
    }
}

/// Last timing point at or before `t`, else the first (for the sample set / custom index / volume that apply there).
fn tp_at(bm: &Beatmap, t: f64) -> Option<&TimingPoint> {
    bm.timing_points
        .iter()
        .rev()
        .find(|p| p.time <= t)
        .or(bm.timing_points.first())
}

/// stable's hit-sound balance for an object at osu!px x
fn pan_of(x: f32) -> f32 {
    (x / 512.0 - 0.5) * 0.8
}

/// BASS's balance law: the far channel drops linearly, the near one stays
pub(crate) fn pan_gains(vol: f32, pan: f32) -> (f32, f32) {
    (
        vol * if pan > 0.0 { 1.0 - pan } else { 1.0 },
        vol * if pan < 0.0 { 1.0 + pan } else { 1.0 },
    )
}

/// Normal x0.8 (set), finish x1, whistle/clap x0.85 (addition set); volume at least 8 (`boost`).
fn play(bank: &Bank, mix: &mut Mix, d: Desc, t: f64, pan: f32, boost: bool) {
    mix.sounds.push((t, d.sound, d.set, d.add, d.custom));
    let num = if boost { d.vol.max(8) } else { d.vol };
    let add = if d.add == 0 { d.set } else { d.add };
    let mut push = |set: i32, base: &str, v: i32| {
        if let Some(s) = bank.find(set, base, d.custom) {
            mix.hits.push(Hit {
                rate: 1.0,
                t,
                s,
                vol: v as f32 / 100.0,
                pan,
            })
        }
    };
    if d.sound & 1 != 0 {
        push(d.set, "hitnormal", (num as f64 * 0.8) as i32)
    }
    if d.sound & 4 != 0 {
        push(add, "hitfinish", num)
    }
    if d.sound & 2 != 0 {
        push(add, "hitwhistle", (num as f64 * 0.85) as i32)
    }
    if d.sound & 8 != 0 {
        push(add, "hitclap", (num as f64 * 0.85) as i32)
    }
}

/// Circle / spinner result: timing point at start+5, object values win over the timing point's.
fn object_sound(bm: &Beatmap, bank: &Bank, mix: &mut Mix, oi: usize, t: f64, pan: f32) {
    let h = &bm.hit_objects[oi];
    let tp = tp_at(bm, h.time as f64 + 5.0);
    let set = if h.sample.normal_set == 0 {
        tp.map_or(0, |p| p.sample_set)
    } else {
        h.sample.normal_set
    };
    let custom = if h.sample.custom_index == 0 {
        tp.map_or(0, |p| p.sample_index)
    } else {
        h.sample.custom_index
    };
    let vol = if h.sample.volume != 0 {
        h.sample.volume
    } else {
        tp.map_or(100, |p| p.volume)
    };
    // an explicit sample file (beatmap folder) replaces the whole layered sound
    if !h.sample.filename.is_empty() {
        if let Some(s) = bank.object_file(&h.sample.filename) {
            return mix.hits.push(Hit {
                rate: 1.0,
                t,
                s,
                vol: vol as f32 / 100.0,
                pan,
            });
        }
    }
    play(
        bank,
        mix,
        desc(h.hitsound, set, custom, vol, h.sample.addition_set),
        t,
        pan,
        true,
    );
}

/// Slider edge `idx` (0 = head, `slides` = end) sound: per-edge sound/sets when the file lists them,
/// timing point values (sample volume of the object is NOT used).
fn edge_sound(bm: &Beatmap, bank: &Bank, mix: &mut Mix, oi: usize, idx: i32, t: f64, pan: f32) {
    let h = &bm.hit_objects[oi];
    let Kind::Slider {
        slides,
        edge_hitsounds,
        edge_sets,
        ..
    } = &h.kind
    else {
        return;
    };
    let per_edge = !edge_hitsounds.is_empty();
    let (sound, mut set, add) = if per_edge {
        let i = idx as usize;
        let sound = edge_hitsounds.get(i).copied().unwrap_or(h.hitsound);
        let (s, a) = edge_sets
            .get(i)
            .copied()
            .unwrap_or((h.sample.normal_set, h.sample.addition_set));
        (
            sound,
            if idx == 0 && s == 0 && bm.format_version < 14 {
                h.sample.normal_set
            } else {
                s
            },
            a,
        )
    } else {
        (h.hitsound, h.sample.normal_set, h.sample.addition_set)
    };
    let span = (SliderInfo::new(bm, oi).map_or(h.time, |s| s.end_time) - h.time) as f64
        / (*slides).max(1) as f64;
    let tp = tp_at(
        bm,
        if idx == 0 {
            h.time as f64
        } else {
            h.time as f64 + span * idx as f64
        } + 5.0,
    );
    if set == 0 {
        set = tp.map_or(1, |p| p.sample_set)
    }
    let add = if add == 0 { set } else { add };
    play(
        bank,
        mix,
        desc(
            sound,
            set,
            tp.map_or(0, |p| p.sample_index),
            tp.map_or(100, |p| p.volume),
            add,
        ),
        t,
        pan,
        true,
    );
}

/// An osu!mania note's sound (`head`: a normal note's or a long note's head, else a long note's tail): the timing point 2 ms after that
/// end, the note's sets / custom index / volume over the timing point's, panned by its column (`pan`), or the note's own sample file.
pub fn mania_hits(
    bm: &Beatmap,
    bank: &Bank,
    note: &osm_beatmap::mania::Note,
    head: bool,
    pan: f32,
    rate: f32,
) -> Vec<Hit> {
    let mut mix = Mix::default();
    let at = if head { note.start } else { note.end };
    let snd = if head { note.head } else { note.tail };
    let tp = tp_at(bm, at as f64 + 2.0);
    let set = if snd.set == 0 {
        tp.map_or(0, |p| p.sample_set)
    } else {
        snd.set
    };
    let custom = if note.custom == 0 {
        tp.map_or(0, |p| p.sample_index)
    } else {
        note.custom
    };
    let vol = if note.volume != 0 {
        note.volume
    } else {
        tp.map_or(100, |p| p.volume)
    };
    if !note.file.is_empty() {
        if let Some(s) = bank.object_file(&note.file) {
            return vec![Hit {
                rate,
                t: 0.0,
                s,
                vol: vol as f32 / 100.0,
                pan,
            }];
        }
    }
    play(
        bank,
        &mut mix,
        desc(
            snd.hitsound,
            set,
            custom,
            vol,
            if set == 0 { 0 } else { snd.addition },
        ),
        0.0,
        pan,
        true,
    );
    for h in &mut mix.hits {
        h.rate = rate
    }
    mix.hits
}

/// An osu!catch result's sounds (stable's catch objects): a caught fruit its hit sound (the timing point 5 ms after it, the object's own
/// sets and, for a plain circle's fruit, its custom set, volume and sample file), a droplet the set's slider tick, a tiny droplet the plain
/// `slidertick` at full volume, a banana `metronomelow` pitched up with its count in the shower; a banana ending a combo also plays its
/// hit sound. Panned by the object's x; `rate`: `samples_rate`.
pub fn catch_hits(
    bm: &Beatmap,
    bank: &Bank,
    o: &osm_beatmap::catch::CatchObject,
    caught: bool,
    throw: bool,
    rate: f32,
) -> Vec<Hit> {
    use osm_beatmap::catch::CatchKind;
    let mut mix = Mix::default();
    let pan = pan_of(o.x);
    let h = &bm.hit_objects[o.source];
    let fruit_sound = |mix: &mut Mix| {
        let tp = tp_at(bm, o.start as f64 + 5.0);
        let set = if o.sound.set == 0 {
            tp.map_or(0, |p| p.sample_set)
        } else {
            o.sound.set
        };
        let own = |v: i32| if o.own_sample { v } else { 0 };
        let custom = if own(h.sample.custom_index) == 0 {
            tp.map_or(0, |p| p.sample_index)
        } else {
            h.sample.custom_index
        };
        let vol = if own(h.sample.volume) != 0 {
            h.sample.volume
        } else {
            tp.map_or(100, |p| p.volume)
        };
        if o.own_sample && !h.sample.filename.is_empty() {
            if let Some(s) = bank.object_file(&h.sample.filename) {
                return mix.hits.push(Hit {
                    rate: 1.0,
                    t: 0.0,
                    s,
                    vol: vol as f32 / 100.0,
                    pan,
                });
            }
        }
        play(
            bank,
            mix,
            desc(
                o.sound.hitsound,
                set,
                custom,
                vol,
                if set == 0 { 0 } else { o.sound.addition },
            ),
            0.0,
            pan,
            true,
        );
    };
    if caught {
        match o.kind {
            CatchKind::Fruit => fruit_sound(&mut mix),
            CatchKind::Droplet => {
                let tp = tp_at(bm, o.start as f64 + 2.0);
                let set = if o.sound.set == 0 {
                    tp.map_or(1, |p| p.sample_set)
                } else {
                    o.sound.set
                };
                if let Some(s) = bank.find(set, "slidertick", tp.map_or(0, |p| p.sample_index)) {
                    mix.hits.push(Hit {
                        rate: 1.0,
                        t: 0.0,
                        s,
                        vol: tp.map_or(100, |p| p.volume) as f32 / 100.0,
                        pan,
                    })
                }
            }
            CatchKind::TinyDroplet => {
                if let Some(s) = bank.map_named("slidertick") {
                    mix.hits.push(Hit {
                        rate: 1.0,
                        t: 0.0,
                        s,
                        vol: 1.0,
                        pan: 0.0,
                    })
                }
            }
            CatchKind::Banana => {
                if let Some(s) = bank.named("metronomelow") {
                    mix.hits.push(Hit {
                        rate: 0.77 + o.banana_index as f32 * 0.006,
                        t: 0.0,
                        s,
                        vol: 1.0,
                        pan: 0.0,
                    })
                }
            }
        }
    }
    if throw && o.kind == CatchKind::Banana {
        fruit_sound(&mut mix)
    }
    for x in &mut mix.hits {
        if x.rate == 1.0 {
            x.rate = rate
        }
    }
    mix.hits
}

/// The drum sounds of a taiko press (stable's taiko click handler): a centre press plays the set's `hitnormal` (×0.8), a rim press its
/// `hitclap` (×0.85), in the sample set and custom index in effect at `t` at the volume 2 ms on (8 at least), panned 0.2 to the side of
/// the key pressed (left for a first button). `native`: a taiko map (its folder's samples count).
pub fn taiko_drum(
    bm: &Beatmap,
    bank: &Bank,
    t: i32,
    keys: i32,
    native: bool,
    rate: f32,
) -> Vec<Hit> {
    let (tp, tv) = (tp_at(bm, t as f64), tp_at(bm, t as f64 + 2.0));
    let (set, custom, vol) = (
        tp.map_or(1, |p| p.sample_set),
        tp.map_or(0, |p| p.sample_index),
        tv.map_or(100, |p| p.volume).max(8),
    );
    let mut out = vec![];
    for (side, first, base, k) in [(5, 1, "hitnormal", 0.8), (10, 2, "hitclap", 0.85)] {
        if keys & side == 0 {
            continue;
        }
        let pan = if keys & first != 0 { -0.2 } else { 0.2 };
        if let Some(s) = bank.taiko(set, base, custom, native) {
            out.push(Hit {
                rate,
                t: 0.0,
                s,
                vol: (vol as f64 * k) as i32 as f32 / 100.0,
                pan,
            })
        }
    }
    out
}

/// A taiko result's sounds: a big note hit (its first hit, or both keys at once) plays the finish (centre) or whistle (rim) of the
/// control point 5 ms after it at the note's volume (else the point's); a cleared swell `spinner-osu`.
pub fn taiko_result(
    bm: &Beatmap,
    bank: &Bank,
    o: &osm_beatmap::taiko::TaikoObject,
    code: i32,
    native: bool,
    rate: f32,
) -> Vec<Hit> {
    use osm_beatmap::taiko::{judge as tj, TaikoKind};
    let mut out = vec![];
    if o.kind == TaikoKind::Swell && code > 0 && code & 0x200000 != 0 {
        if let Some(s) = bank.map_named("spinner-osu") {
            out.push(Hit {
                rate: 1.0,
                t: 0.0,
                s,
                vol: 1.0,
                pan: 0.0,
            })
        }
    } else if o.kind == TaikoKind::Circle && o.big && code > 0 && code & tj::SECOND_HIT == 0 {
        let tp = tp_at(bm, o.start as f64 + 5.0);
        let (set, custom) = (
            tp.map_or(1, |p| p.sample_set),
            tp.map_or(0, |p| p.sample_index),
        );
        let vol = if o.volume != 0 {
            o.volume
        } else {
            tp.map_or(100, |p| p.volume)
        }
        .max(8);
        let (base, k) = if o.don {
            ("hitfinish", 1.0)
        } else {
            ("hitwhistle", 0.85)
        };
        if let Some(s) = bank.taiko(set, base, custom, native) {
            out.push(Hit {
                rate,
                t: 0.0,
                s,
                vol: (vol as f64 * k) as i32 as f32 / 100.0,
                pan: 0.0,
            })
        }
    }
    out
}

/// A held osu!mania long note's slider loop (a converted slider's or spinner's): `sliderwhistle` with a whistle, else `sliderslide`, in the
/// note's slide sample sets (format 14+, else the timing point's), at the timing point's volume.
pub fn mania_slide(
    bm: &Beatmap,
    bank: &Bank,
    note: &osm_beatmap::mania::Note,
    from: i32,
) -> Option<LoopSpec> {
    let tp = tp_at(bm, from as f64);
    let v14 = bm.format_version >= 14;
    let set = if v14 && note.slide.set != 0 {
        note.slide.set
    } else {
        tp.map_or(1, |p| p.sample_set)
    };
    let add = if v14 && note.slide.addition != 0 {
        note.slide.addition
    } else {
        set
    };
    let (custom, vol) = (
        tp.map_or(0, |p| p.sample_index),
        tp.map_or(100, |p| p.volume) as f32 / 100.0,
    );
    let whistle = note.slide.hitsound & 2 != 0;
    let s = if whistle {
        bank.find(add, "sliderwhistle", custom)
    } else {
        bank.find(set, "sliderslide", custom)
    }?;
    Some(LoopSpec {
        key: (usize::MAX - 1, whistle as u8),
        s,
        vol,
        rate: 1.0,
        pan: 0.0,
    })
}

/// Slider tick: the slider's own normal set (else the timing point's), timing point custom index and volume, no boost.
fn tick_sound(bm: &Beatmap, bank: &Bank, mix: &mut Mix, oi: usize, t: f64, pan: f32) {
    let h = &bm.hit_objects[oi];
    let tp = tp_at(bm, t + 2.0);
    let set = if h.sample.normal_set == 0 {
        tp.map_or(1, |p| p.sample_set)
    } else {
        h.sample.normal_set
    };
    let custom = tp.map_or(0, |p| p.sample_index);
    if let Some(s) = bank.find(set, "slidertick", custom) {
        mix.hits.push(Hit {
            rate: 1.0,
            t,
            s,
            vol: tp.map_or(100, |p| p.volume) as f32 / 100.0,
            pan,
        })
    }
}

/// Turns judge events into hit sounds, once each; keeps the per-slider score-point ordinals.
/// `cinema`: no `spinnerbonus`. `sample_rate`: playback rate of the hit sounds and ticks (`samples_rate`; not the spinner bonus).
/// (`lazer`: per object, its slider plays by the Lazer mod's rules, seen from its head's result: lazer judges the head like a circle)
pub struct Scheduler {
    infos: Vec<Option<SliderInfo>>,
    ord: Vec<i32>,
    lazer: Vec<bool>,
    next: usize,
    pub cinema: bool,
    pub sample_rate: f32,
}

/// Stable plays hit sounds, slider ticks, per-object sample files and storyboard samples at the music's playback rate (DT/NC 1.5,
/// HT 0.75, pitch included) only when the map sets `SamplesMatchPlaybackRate: 1`.
pub fn samples_rate(bm: &Beatmap, mods: i32) -> f32 {
    let on = bm
        .general
        .get("SamplesMatchPlaybackRate")
        .is_some_and(|v| v.trim_start().starts_with('1'));
    if !on {
        1.0
    } else {
        osm_beatmap::score::rate(mods) as f32
    }
}

impl Scheduler {
    pub fn new(bm: &Beatmap) -> Self {
        Self {
            infos: (0..bm.hit_objects.len())
                .map(|i| SliderInfo::new(bm, i))
                .collect(),
            ord: vec![0; bm.hit_objects.len()],
            lazer: vec![false; bm.hit_objects.len()],
            next: 0,
            cinema: false,
            sample_rate: 1.0,
        }
    }

    /// Hit sounds for the events not seen by an earlier call (`events` only ever grows).
    pub fn poll(&mut self, bm: &Beatmap, bank: &Bank, events: &[Event]) -> Vec<Hit> {
        self.poll_mix(bm, bank, events).hits
    }

    /// `poll` with the hit-sound descriptions (`Mix::sounds`) too.
    pub fn poll_mix(&mut self, bm: &Beatmap, bank: &Bank, events: &[Event]) -> Mix {
        let mut mix = Mix::default();
        for e in &events[self.next.min(events.len())..] {
            let n0 = mix.hits.len();
            let (h, t) = (&bm.hit_objects[e.obj], e.t as f64);
            let pan = pan_of(e.pos.0);
            match (e.part, &h.kind) {
                (Part::Circle, Kind::Circle) if e.code > 0 => {
                    object_sound(bm, bank, &mut mix, e.obj, t, pan)
                }
                (Part::Head, Kind::Slider { .. }) => {
                    if matches!(e.code, judge::H300 | judge::H100 | judge::H50 | judge::MISS) {
                        self.lazer[e.obj] = true
                    }
                    if e.code > 0 {
                        edge_sound(bm, bank, &mut mix, e.obj, 0, t, pan)
                    }
                }
                // lazer: a tick its tick sound, the n-th repeat its node's sound, the tail none (the slider's result plays it)
                (Part::Tick, Kind::Slider { .. }) if self.lazer[e.obj] => {
                    if e.code > 0 {
                        tick_sound(bm, bank, &mut mix, e.obj, t, pan)
                    }
                }
                (Part::Repeat, Kind::Slider { .. }) if self.lazer[e.obj] => {
                    self.ord[e.obj] += 1;
                    if e.code > 0 {
                        edge_sound(bm, bank, &mut mix, e.obj, self.ord[e.obj], t, pan)
                    }
                }
                (Part::End, Kind::Slider { .. }) if self.lazer[e.obj] => {}
                (Part::Tick | Part::Repeat | Part::End, Kind::Slider { slides, .. }) => {
                    // every score point yields exactly one event (hit or miss), in order; the last one is the end (no sound of its own)
                    let p = self.ord[e.obj];
                    self.ord[e.obj] += 1;
                    let n = self.infos[e.obj]
                        .as_ref()
                        .map_or(0, |s| s.score_points.len() as i32);
                    let per_pass = (n / (*slides).max(1)).max(1);
                    if e.code > 0 && e.part != Part::End {
                        if (p + 1) % per_pass > 0 {
                            tick_sound(bm, bank, &mut mix, e.obj, t, pan)
                        } else {
                            edge_sound(bm, bank, &mut mix, e.obj, (p + 1) / per_pass, t, pan)
                        }
                    }
                }
                // (lazer: only when its tail was hit)
                (Part::Final, Kind::Slider { slides, .. })
                    if e.code > 0 && e.code != judge::lazer::IGNORE_HIT =>
                {
                    let mid = h.time
                        + (self.infos[e.obj].as_ref().map_or(h.time, |s| s.end_time) - h.time) / 2;
                    edge_sound(
                        bm,
                        bank,
                        &mut mix,
                        e.obj,
                        if e.t > mid { *slides } else { 0 },
                        t,
                        pan,
                    )
                }
                (Part::Spin, Kind::Spinner { .. }) => {
                    if e.code == 16384 {
                        if self.cinema {
                            continue;
                        }
                        if let Some(s) = bank.map_named("spinnerbonus") {
                            mix.hits.push(Hit {
                                rate: 1.0,
                                t,
                                s,
                                vol: tp_at(bm, t).map_or(100, |p| p.volume).max(8) as f32 / 100.0,
                                pan: 0.0,
                            })
                        }
                    } else if e.code > 0 && e.code & (4096 | 8192 | 16384) == 0 {
                        object_sound(bm, bank, &mut mix, e.obj, t, 0.0)
                    }
                }
                _ => {}
            }
            if e.code != 16384 {
                for h in &mut mix.hits[n0..] {
                    h.rate = self.sample_rate
                }
            }
        }
        self.next = events.len();
        mix
    }
}

/// Slider loops while the ball is tracked: object-level whistle flag, set/custom/volume from the timing point.
/// Returns (sample, volume, is_whistle) for the tracking that started at `from`.
fn slider_loops(bm: &Beatmap, bank: &Bank, oi: usize, from: i32) -> Vec<(Arc<Sample>, f32, u8)> {
    let h = &bm.hit_objects[oi];
    let tp = tp_at(bm, from as f64);
    let set = if bm.format_version >= 14 && h.sample.normal_set != 0 {
        h.sample.normal_set
    } else {
        tp.map_or(1, |p| p.sample_set)
    };
    let add = if bm.format_version >= 14 && h.sample.addition_set != 0 {
        h.sample.addition_set
    } else {
        set
    };
    let (custom, vol) = (
        tp.map_or(0, |p| p.sample_index),
        tp.map_or(100, |p| p.volume).max(8) as f32 / 100.0,
    );
    let mut v = vec![];
    if let Some(s) = bank.find(set, "sliderslide", custom) {
        v.push((s, vol, 0))
    }
    if h.hitsound & 2 != 0 {
        if let Some(s) = bank.find(add, "sliderwhistle", custom) {
            v.push((s, vol, 1))
        }
    }
    v
}

/// BASS frequency of `spinnerspin` (20000 + 40000 * count / required Hz, only for samples over 8192 bytes) relative to the file's rate.
fn spin_rate(s: &Sample, f: &judge::SpinSample) -> f32 {
    if s.l.len() * 4 <= 8192 {
        return 1.0;
    }
    let hz = if f.req <= 0 {
        100000.0
    } else {
        (20000.0 + 40000.0 * f.count as f32 / f.req as f32).min(100000.0)
    };
    hz / s.native_rate as f32
}

pub fn schedule(bm: &Beatmap, j: &Judged, bank: &Bank) -> Mix {
    let mut mix = Scheduler::new(bm).poll_mix(bm, bank, &j.events);
    for &(oi, from, to) in j.follow_spans() {
        for (s, vol, _) in slider_loops(bm, bank, oi, from) {
            mix.loops.push(Loop {
                s,
                vol,
                segs: vec![(from as f64, to as f64, 1.0)],
            })
        }
    }
    // spinner loop while the spinner has angular velocity
    if let Some(s) = bank.map_named("spinnerspin") {
        let mut by_obj: HashMap<usize, Vec<&judge::SpinSample>> = HashMap::new();
        for f in j.spins.iter() {
            by_obj.entry(f.obj).or_default().push(f)
        }
        for (_, fr) in by_obj {
            let segs: Vec<_> = fr
                .windows(2)
                .filter(|w| w[0].vel != 0.0)
                .map(|w| (w[0].t as f64, w[1].t as f64, spin_rate(&s, w[0])))
                .collect();
            let vol = tp_at(bm, fr[0].t as f64).map_or(100, |p| p.volume).max(8) as f32 / 100.0;
            if !segs.is_empty() {
                mix.loops.push(Loop {
                    s: s.clone(),
                    vol,
                    segs,
                })
            }
        }
    }
    mix
}

/// A loop that should be playing right now (live play); `key` identifies it across polls.
pub struct LoopSpec {
    pub key: (usize, u8),
    pub s: Arc<Sample>,
    pub vol: f32,
    pub rate: f32,
    pub pan: f32,
}

/// The loops wanted at the current instant: tracked sliders (`open_follow`, with their ball's x now) and a spinning spinner (`spin`: its
/// latest frame). The slider loops pan with the ball, at 0.4 of a hit sound's pan (stable re-sets it every update while sliding); the
/// spinner's stays centred.
pub fn live_loops(
    bm: &Beatmap,
    bank: &Bank,
    open_follow: &[(usize, i32, f32)],
    spin: Option<judge::SpinSample>,
    now: i32,
) -> Vec<LoopSpec> {
    let mut v = vec![];
    for &(oi, from, x) in open_follow {
        for (s, vol, kind) in slider_loops(bm, bank, oi, from) {
            v.push(LoopSpec {
                key: (oi, kind),
                s,
                vol,
                rate: 1.0,
                pan: pan_of(x) * 0.4,
            })
        }
    }
    if let Some(f) = spin.filter(|f| f.vel != 0.0 && f.t >= now - 40) {
        if let Some(s) = bank.map_named("spinnerspin") {
            let (rate, vol) = (
                spin_rate(&s, &f),
                tp_at(bm, f.t as f64).map_or(100, |p| p.volume).max(8) as f32 / 100.0,
            );
            v.push(LoopSpec {
                key: (f.obj, 2),
                s,
                vol,
                rate,
                pan: 0.0,
            });
        }
    }
    v
}

/// Nightcore's drum track over the music: on every half beat of the active timing point a kick (every two beats, with a cymbal
/// `nightcore-finish` every four bars unless the first bar line is omitted), a clap between them and hats on the other half beats
/// (only when the slider tick rate is even).
pub struct NightcoreBeat {
    last: i32,
    hats: bool,
}

impl NightcoreBeat {
    pub fn new(bm: &Beatmap) -> Self {
        Self {
            last: -1,
            hats: bm.difficulty.get("SliderTickRate").copied().unwrap_or(1.0) % 2.0 == 0.0,
        }
    }

    /// The samples due at play time `t` (each frame; nothing while the half beat is unchanged).
    pub fn update(&mut self, bm: &Beatmap, t: i32) -> &'static [&'static str] {
        // the active timing point: the last uninherited one up to 5 ms ahead, else the first control point
        let Some(tp) = bm
            .timing_points
            .iter()
            .rev()
            .find(|p| p.uninherited && p.time <= (t + 5) as f64)
            .or(bm.timing_points.first())
        else {
            return &[];
        };
        if tp.beat_length <= 0.0 || (t as f64) < tp.time {
            return &[];
        }
        let half = ((t as f64 - tp.time) * 2.0 / tp.beat_length) as i32;
        if half == self.last {
            return &[];
        }
        self.last = half;
        let meter = tp.meter;
        if half % (8 * meter) == 0 {
            if half > 0 || tp.effects & 8 == 0 {
                &["nightcore-kick", "nightcore-finish"]
            } else {
                &["nightcore-kick"]
            }
        } else {
            match half % meter % 4 {
                0 => &["nightcore-kick"],
                2 => &["nightcore-clap"],
                _ if self.hats => &["nightcore-hat"],
                _ => &[],
            }
        }
    }
}

/// Interleaved stereo f32 at 44.1 kHz for song time [from_ms, to_ms).
pub fn render(mix: &Mix, from_ms: f64, to_ms: f64) -> Vec<f32> {
    let n = ((to_ms - from_ms).max(0.0) / 1000.0 * RATE as f64) as usize;
    let mut out = vec![0f32; n * 2];
    let gains = pan_gains;
    let frame = |ms: f64| ((ms - from_ms) / 1000.0 * RATE as f64).round() as i64;
    for h in &mix.hits {
        let (gl, gr) = gains(h.vol, h.pan);
        let s0 = frame(h.t);
        let len = h.s.l.len();
        for i in 0..((len as f64 / h.rate as f64) as usize) {
            let o = s0 + i as i64;
            if o < 0 {
                continue;
            }
            if o as usize >= n {
                break;
            }
            let p = i as f64 * h.rate as f64;
            let (a, f) = (p as usize, p.fract() as f32);
            let b = (a + 1).min(len - 1);
            out[o as usize * 2] += (h.s.l[a] * (1.0 - f) + h.s.l[b] * f) * gl;
            out[o as usize * 2 + 1] += (h.s.r[a] * (1.0 - f) + h.s.r[b] * f) * gr;
        }
    }
    for lp in &mix.loops {
        let len = lp.s.l.len();
        if len == 0 {
            continue;
        }
        let mut phase = 0f64;
        for &(t0, t1, rate) in &lp.segs {
            for o in frame(t0).max(0)..frame(t1).min(n as i64) {
                let (a, f) = (phase as usize % len, (phase - phase.floor()) as f32);
                let b = (a + 1) % len;
                out[o as usize * 2] += (lp.s.l[a] * (1.0 - f) + lp.s.l[b] * f) * lp.vol;
                out[o as usize * 2 + 1] += (lp.s.r[a] * (1.0 - f) + lp.s.r[b] * f) * lp.vol;
                phase += rate as f64;
            }
        }
    }
    out
}

/// Raw little-endian f32 (what `ffmpeg -f f32le -ar 44100 -ac 2` reads).
pub fn write_f32le(path: impl AsRef<Path>, pcm: &[f32]) -> std::io::Result<()> {
    std::fs::write(
        path,
        pcm.iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<u8>>(),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn samples_follow_the_music_rate_only_when_the_map_asks() {
        let on =
            osm_beatmap::parse("osu file format v14\n[General]\nSamplesMatchPlaybackRate: 1\n");
        let off = osm_beatmap::parse("osu file format v14\n[General]\nAudioFilename: a.mp3\n");
        assert_eq!(
            (
                samples_rate(&on, 0x40),
                samples_rate(&on, 0x240),
                samples_rate(&on, 0x100),
                samples_rate(&on, 0)
            ),
            (1.5, 1.5, 0.75, 1.0)
        );
        assert_eq!(samples_rate(&off, 0x40), 1.0);
        // a hit at rate 2 lasts half as long
        let s = Arc::new(Sample {
            l: vec![1.0; 100],
            r: vec![1.0; 100],
            native_rate: RATE as u32,
        });
        let mix = Mix {
            hits: vec![Hit {
                t: 0.0,
                s,
                vol: 1.0,
                pan: 0.0,
                rate: 2.0,
            }],
            ..Default::default()
        };
        let out = render(&mix, 0.0, 10.0);
        assert!(out[49 * 2] > 0.0 && out[51 * 2] == 0.0);
    }

    #[test]
    fn nightcore_beat_pattern() {
        let bm = osm_beatmap::parse("osu file format v14\n[Difficulty]\nSliderTickRate:2\n[TimingPoints]\n1000,500,4,1,0,100,1,0\n");
        let mut nc = NightcoreBeat::new(&bm);
        assert!(nc.update(&bm, 999).is_empty());
        let at = |nc: &mut NightcoreBeat, t| nc.update(&bm, t).to_vec();
        assert_eq!(at(&mut nc, 1000), ["nightcore-kick", "nightcore-finish"]);
        assert!(at(&mut nc, 1100).is_empty());
        assert_eq!(at(&mut nc, 1250), ["nightcore-hat"]);
        assert_eq!(at(&mut nc, 1500), ["nightcore-clap"]);
        assert_eq!(at(&mut nc, 2000), ["nightcore-kick"]);
        assert_eq!(
            at(&mut nc, 1000 + 16 * 500),
            ["nightcore-kick", "nightcore-finish"]
        );
    }

    use super::*;

    fn wav(rate: u32, ch: u16, samples: &[i16]) -> Vec<u8> {
        let mut b = b"RIFF".to_vec();
        b.extend((36 + samples.len() as u32 * 2).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(ch.to_le_bytes());
        b.extend(rate.to_le_bytes());
        b.extend((rate * ch as u32 * 2).to_le_bytes());
        b.extend((ch * 2).to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend((samples.len() as u32 * 2).to_le_bytes());
        for s in samples {
            b.extend(s.to_le_bytes())
        }
        b
    }

    #[test]
    fn decodes_mono_and_resamples() {
        let s = decode_wav(&wav(22050, 1, &[16384; 100])).unwrap();
        assert_eq!(s.l.len(), 200);
        assert!((s.l[10] - 0.5).abs() < 1e-3 && s.l[10] == s.r[10]);
    }

    #[test]
    fn hit_lands_at_its_time_with_pan() {
        let s = Arc::new(Sample {
            l: vec![1.0],
            r: vec![1.0],
            native_rate: RATE as u32,
        });
        let mix = Mix {
            hits: vec![Hit {
                rate: 1.0,
                t: 10.0,
                s,
                vol: 0.5,
                pan: 0.5,
            }],
            ..Default::default()
        };
        let out = render(&mix, 0.0, 20.0);
        let i = (0.010 * RATE as f64).round() as usize * 2;
        assert_eq!((out[i], out[i + 1]), (0.25, 0.5)); // pan right halves the left channel
        assert_eq!(out.iter().filter(|v| **v != 0.0).count(), 2);
    }

    #[test]
    fn set_names_follow_stable_table() {
        assert_eq!(
            (set_name(0), set_name(1), set_name(2), set_name(3)),
            ("soft", "normal", "soft", "drum")
        );
    }
}

#[cfg(test)]
mod preload_tests {
    use super::*;

    #[test]
    fn preload_fills_the_cache() {
        let ui = osm_assets::builtin().pop().unwrap();
        let res = [&ui];
        let bank = Bank::new(None, None, &res);
        let t = std::time::Instant::now();
        bank.preload(&["seeya", "menuhit", "menuclick", "heartbeat"]);
        eprintln!("preload: {:?}", t.elapsed());
        let t = std::time::Instant::now();
        assert!(bank.named("seeya").is_some() && bank.named("menuhit").is_some());
        assert!(
            t.elapsed().as_millis() < 5,
            "lookup after preload decoded again"
        );
        let t = std::time::Instant::now();
        bank.preload(&["seeya", "menuhit", "menuclick", "heartbeat"]);
        assert!(
            t.elapsed().as_millis() < 5,
            "preload decoded cached sounds again"
        );
    }

    #[test]
    fn alternatives_prefer_any_skin_sample_over_builtin() {
        let ui = osm_assets::builtin().pop().unwrap();
        let res = [&ui];
        // skin has only menuhit (a 3-frame 16-bit mono wav); built-ins have menu-play-click
        let d = std::env::temp_dir().join("osm_alt_test");
        std::fs::create_dir_all(&d).unwrap();
        let mut w = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x44\xac\0\0\x88\x58\x01\0\x02\0\x10\0data\x06\0\0\0".to_vec();
        w.extend([0, 0x40, 0, 0x40, 0, 0x40]);
        std::fs::write(d.join("menuhit.wav"), w).unwrap();
        let bank = Bank::new(None, Some(&d), &res);
        let s = bank.named("menu-play-click|menuhit").unwrap();
        assert!(s.l.len() < 10, "got the built-in mp3, not the skin wav"); // 3 frames
        bank.set_skin_dir(None);
        assert!(bank.named("menu-play-click|menuhit").is_some());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn an_empty_skin_sample_is_silence_not_the_built_in_one() {
        let g = osm_assets::builtin().swap_remove(0);
        let res = [&g];
        let d = std::env::temp_dir().join(format!("osm_empty_skin_sample_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("soft-hitwhistle.ogg"), b"").unwrap();
        let bank = Bank::new(None, Some(&d), &res);
        assert_eq!(bank.find(2, "hitwhistle", 0).unwrap().l.len(), 1, "silent");
        // a sound the skin doesn't have still comes from the built-ins
        assert!(bank.find(2, "hitclap", 0).unwrap().l.len() > 10);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn object_sample_files_take_the_exact_name_then_wav_ogg_mp3() {
        let d = std::env::temp_dir().join(format!("osm_object_sample_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for f in ["Kick.mp3", "kick.ogg", "snare.mp3", "snare.ogg"] {
            std::fs::write(d.join(f), b"x").unwrap()
        }
        let dir = index(Some(&d));
        let pick = |name: &str| {
            Bank::object_path(&dir, name, false)
                .map(|p| p.file_name().unwrap().to_string_lossy().to_lowercase())
        };
        assert_eq!(
            pick("kick.mp3").as_deref(),
            Some("kick.mp3"),
            "the exact file, case-insensitively"
        );
        assert_eq!(
            pick("snare.wav").as_deref(),
            Some("snare.ogg"),
            ".ogg before .mp3"
        );
        assert_eq!(pick("snare").as_deref(), Some("snare.ogg"));
        assert!(Bank::object_path(&dir, "hat.wav", false).is_none());
        // a map older than v5 also tries the whole name with an extension added
        std::fs::write(d.join("hat.wav.ogg"), b"x").unwrap();
        let dir = index(Some(&d));
        assert!(
            Bank::object_path(&dir, "hat.wav", false).is_none()
                && Bank::object_path(&dir, "hat.wav", true).is_some()
        );
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn old_maps_take_unprefixed_samples_from_their_folder() {
        let g = osm_assets::builtin().swap_remove(0);
        let res = [&g];
        let d = std::env::temp_dir().join(format!("osm_legacy_samples_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("hitnormal.wav"), b"x").unwrap();
        let bank = Bank::new(Some(&d), None, &res);
        // custom set 1: the map's `hitnormal.wav` (under 1 KiB: silent) only for a map older than v5, else the built-in sound
        assert!(bank.find(2, "hitnormal", 1).unwrap().l.len() > 10);
        let bank = Bank::new(Some(&d), None, &res);
        bank.legacy.set(true);
        assert_eq!(bank.find(2, "hitnormal", 1).unwrap().l.len(), 1);
        // the default custom set never reads the map folder
        assert!(bank.find(2, "hitnormal", 0).unwrap().l.len() > 10);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn map_folder_overrides_universal_play_samples() {
        let g = osm_assets::builtin().swap_remove(0);
        let res = [&g];
        // a map folder with a 3-frame `sectionpass.wav` (maps hide the section pass this way) and a stray `soft-hitnormal.wav`
        let d = std::env::temp_dir().join("osm_map_universal_test");
        std::fs::create_dir_all(&d).unwrap();
        let mut w = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x44\xac\0\0\x88\x58\x01\0\x02\0\x10\0data\x06\0\0\0".to_vec();
        w.extend([0; 6]);
        std::fs::write(d.join("sectionpass.wav"), &w).unwrap();
        std::fs::write(d.join("soft-hitnormal.wav"), &w).unwrap();
        let bank = Bank::new(Some(&d), None, &res);
        assert!(bank.map_named("sectionpass").unwrap().l.len() < 10);
        assert!(bank.map_file("sectionfail").is_none() && bank.map_named("sectionfail").is_some());
        // the default custom set (index 0) never reads the map folder
        assert!(bank.find(2, "hitnormal", 0).unwrap().l.len() > 10);
        // beatmap samples ignored: no map folder
        assert!(Bank::new(None, None, &res)
            .map_file("sectionpass")
            .is_none());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn preload_map_covers_every_hitsound() {
        let g = osm_assets::builtin().swap_remove(0);
        let res = [&g];
        // a skin folder with an .ogg sample and a map using custom index 2
        let d = std::env::temp_dir().join("osm_preload_map_test");
        std::fs::create_dir_all(&d).unwrap();
        let ok = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "quiet",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=d=0.1",
                d.join("soft-hitclap.ogg").to_str().unwrap(),
            ])
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            return eprintln!("skip: no ffmpeg");
        }
        let bm = osm_beatmap::parse("osu file format v14\n[TimingPoints]\n0,500,4,2,2,100,1,0\n[HitObjects]\n256,192,1000,1,8,0:0:0:0:\n");
        let bank = Bank::new(Some(&d), Some(&d), &res);
        bank.preload_map(&bm);
        let t = std::time::Instant::now();
        for set in 1..=3 {
            for b in [
                "hitnormal",
                "hitwhistle",
                "hitfinish",
                "hitclap",
                "slidertick",
                "sliderslide",
                "sliderwhistle",
            ] {
                bank.find(set, b, 0);
                bank.find(set, b, 2);
            }
        }
        bank.named("failsound");
        assert!(bank.find(2, "hitclap", 0).is_some());
        assert!(
            t.elapsed().as_millis() < 5,
            "a lookup decoded during play: {:?}",
            t.elapsed()
        );
        std::fs::remove_dir_all(d).unwrap();
    }
}

/// Every file of a reference set decoded here and by BASS (stable's audio library), the way stable loads it: as a music stream
/// (`decode::Decoder`) and as a sample (`decode`). The set is made by a helper running stable's bass.dll: `<dir>/index.txt` one source
/// path per line (file i), `<dir>/res.txt` lines `…\<i>.<music|sample>\tchans\tfreq\tframes` (frames -1: BASS could not load it),
/// `<dir>/out/<i>.<mode>` its f32le interleaved PCM at the file's own rate. Checks: loads where BASS loads, same length (in 44.1 kHz
/// frames), same alignment, and at 44.1 kHz the same samples (decoder rounding aside).
/// `OSM_BASS_REF=<dir> cargo test --release -p osm-audio -- --ignored matches_bass --nocapture`
#[cfg(test)]
mod bass_compare {
    fn compare(ours: &[f32], ours_ch: usize, bass: &[f32], ch: usize, hz: u32) -> (bool, String) {
        // ours as mono when BASS keeps the file mono (ours doubles it)
        let ours: Vec<f32> = if ch == 1 && ours_ch == 2 {
            ours.iter().step_by(2).copied().collect()
        } else {
            ours.to_vec()
        };
        let k = ch.min(ours_ch);
        let bass: Vec<f32> = if ch > k {
            bass.chunks(ch).flat_map(|f| f[..k].to_vec()).collect()
        } else {
            bass.to_vec()
        };
        let (n_ours, n_bass) = (ours.len() / k, bass.len() / k);
        let n_bass44 = (n_bass as f64 * 44100.0 / hz as f64).round() as i64;
        let dlen = n_ours as i64 - n_bass44;
        // BASS's frames at 44.1 kHz (linear), for the alignment check
        let at = |i: usize, c: usize| {
            let p = i as f64 * hz as f64 / 44100.0;
            let a = p as usize;
            let f = (p - a as f64) as f32;
            let g = |j: usize| bass.get(j * k + c).copied().unwrap_or(0.0);
            g(a) * (1.0 - f) + g(a + 1) * f
        };
        let max = (0..n_ours.min(n_bass44.max(0) as usize))
            .map(|i| {
                (0..k)
                    .map(|c| (ours[i * k + c] - at(i, c)).abs())
                    .fold(0f32, f32::max)
            })
            .fold(0f32, f32::max);
        // the lag search only when the decodes don't already line up: 0.1 s from the first audible frame, ±1500 frames
        let start = (0..n_ours).find(|&i| ours[i * k].abs() > 1e-3).unwrap_or(0);
        let span = (n_ours - start).min(4410);
        let err = |lag: i64| -> f64 {
            (start..start + span)
                .map(|i| {
                    let j = i as i64 + lag;
                    if j < 0 {
                        1.0
                    } else {
                        (0..k)
                            .map(|c| (ours[i * k + c] - at(j as usize, c)).abs() as f64)
                            .sum()
                    }
                })
                .sum()
        };
        let lag = if max < 2e-3 {
            0
        } else {
            (-1500..=1500)
                .min_by(|&a, &b| err(a).total_cmp(&err(b)))
                .unwrap_or(0)
        };
        let silent = bass.iter().all(|v| v.abs() < 1e-4);
        let ok = dlen.abs() <= 1 && (silent || lag == 0) && (hz != 44100 || max < 2e-3);
        (
            ok,
            format!("{hz} Hz {ch}ch lag {lag} len {dlen:+} max {max:.5}"),
        )
    }

    #[test]
    #[ignore]
    fn matches_bass() {
        let dir = std::path::PathBuf::from(std::env::var("OSM_BASS_REF").expect("OSM_BASS_REF"));
        let index: Vec<String> = std::fs::read_to_string(dir.join("index.txt"))
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        let mut bad = vec![];
        for line in std::fs::read_to_string(dir.join("res.txt"))
            .unwrap()
            .lines()
        {
            let f: Vec<&str> = line.split('\t').collect();
            let name = f[0].rsplit('\\').next().unwrap();
            let (i, mode) = name.split_once('.').unwrap();
            let src = &index[i.parse::<usize>().unwrap()];
            let (ch, hz, frames): (usize, u32, i64) = (
                f[1].parse().unwrap(),
                f[2].parse().unwrap(),
                f[3].parse().unwrap(),
            );
            let bytes = std::fs::read(src).unwrap();
            let interleave = |s: super::Sample| -> Vec<f32> {
                s.l.iter().zip(&s.r).flat_map(|(&l, &r)| [l, r]).collect()
            };
            // as `Music::open` and `decode` load them
            let ours: Option<Vec<f32>> = if mode == "music" {
                super::decode::Decoder::new(Box::new(std::io::Cursor::new(bytes.clone())))
                    .map(|d| d.decode_all())
                    .or_else(|| super::decode_wav(&bytes).map(interleave))
            } else {
                super::decode(&bytes).map(interleave)
            };
            // no audio either way (an empty .wav: a 0-frame stream / no sample for BASS) plays the same silence
            let ours = ours.filter(|v| !v.is_empty());
            let (ok, what) = match (ours, frames > 0) {
                (None, false) => (true, "both fail".into()),
                (Some(_), false) => (false, "BASS fails, ours loads".into()),
                (None, true) => (
                    false,
                    format!("ours fails, BASS loads ({frames} frames {hz} Hz)"),
                ),
                (Some(o), true) => {
                    let b: Vec<f32> = std::fs::read(dir.join("out").join(name))
                        .unwrap()
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|&c| f32::from_le_bytes(c))
                        .collect();
                    compare(&o, 2, &b, ch, hz)
                }
            };
            let short = src
                .rsplit('/')
                .take(2)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("/");
            println!("{} {mode:6} {what} {short}", if ok { "ok " } else { "BAD" });
            if !ok {
                bad.push(format!("{mode} {short}"))
            }
        }
        assert!(bad.is_empty(), "{} differ from BASS: {bad:?}", bad.len());
    }
}
