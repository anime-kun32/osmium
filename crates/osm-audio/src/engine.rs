//! Real-time output through cpal (WASAPI / CoreAudio / PipeWire, else ALSA): the device's callback pulls the mixer's 44.1 kHz stereo, resampled to the
//! device format when needed. The game clock is the wall clock minus the measured output lag (the callback's playback timestamp, smoothed),
//! so what is seen matches what is heard; `OSM_AUDIO_LATENCY` (ms) forces a fixed lag instead.
use crate::{gain, stretch::Stretch, Hit, LoopSpec, Sample, EFFECT, MUSIC, RATE};
#[cfg(target_has_atomic = "64")]
pub use std::sync::atomic::AtomicU64;
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, RwLock, Weak,
    },
    thread,
    time::Instant,
};

/// Targets without 64-bit atomics (the Wii U's 32-bit PowerPC): the `AtomicU64` calls the game uses, behind a lock.
#[cfg(not(target_has_atomic = "64"))]
#[derive(Default)]
pub struct AtomicU64(std::sync::Mutex<u64>);
#[cfg(not(target_has_atomic = "64"))]
impl AtomicU64 {
    pub const fn new(v: u64) -> Self {
        Self(std::sync::Mutex::new(v))
    }
    fn get(&self) -> std::sync::MutexGuard<'_, u64> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn load(&self, _: Ordering) -> u64 {
        *self.get()
    }
    pub fn store(&self, v: u64, _: Ordering) {
        *self.get() = v
    }
    pub fn fetch_add(&self, v: u64, _: Ordering) -> u64 {
        let mut g = self.get();
        let old = *g;
        *g = old.wrapping_add(v);
        old
    }
    pub fn compare_exchange(
        &self,
        current: u64,
        new: u64,
        _: Ordering,
        _: Ordering,
    ) -> Result<u64, u64> {
        let mut g = self.get();
        if *g == current {
            *g = new;
            Ok(current)
        } else {
            Err(*g)
        }
    }
}

/// mixer frames rendered at a time: a hit sound starts after what is already rendered, so this bounds its extra delay (1.5 ms)
const CHUNK: usize = 64;
/// a playing hit sound: read position (fractional when `rate` != 1), gains, playback rate
struct Voice {
    s: Arc<Sample>,
    pos: f64,
    gl: f32,
    gr: f32,
    rate: f64,
}
struct LoopVoice {
    s: Arc<Sample>,
    vol: f32,
    rate: f32,
    pan: f32,
    phase: f64,
}

/// Sums the music and the active hit sounds / loops into interleaved stereo.
pub struct Mixer {
    music: Option<Arc<Music>>,
    pub music_vol: f32,
    /// music frame (fractional) of the next output frame, and music frames per output frame (BASS's channel frequency / 44.1 kHz);
    /// with a tempo change the frames are the stretched stream's
    mpos: f64,
    rate: f64,
    /// the tempo stream (DT / HT) the music is read through
    stretch: Option<Stretch>,
    voices: Vec<Voice>,
    /// song-time sample events (storyboard samples, countdown, section pass / fail): unlike hit sounds they pause with the music
    events: Vec<Voice>,
    loops: HashMap<(usize, u8), LoopVoice>,
}

impl Mixer {
    pub fn new(music: Option<Arc<Music>>, song_ms0: f64) -> Self {
        Self::with_speed(music, song_ms0, 1.0, 1.0)
    }

    /// `tempo`: speed without pitch change (BASS_FX tempo: DT 1.5, HT 0.75); `freq`: speed with pitch (the channel frequency: NC 1.5).
    pub fn with_speed(music: Option<Arc<Music>>, song_ms0: f64, tempo: f64, freq: f64) -> Self {
        let mut m = Self {
            music,
            music_vol: 1.0,
            mpos: 0.0,
            rate: 1.0,
            stretch: None,
            voices: vec![],
            events: vec![],
            loops: HashMap::new(),
        };
        m.set_speed(song_ms0, tempo, freq);
        m
    }

    /// The music goes on from `song_ms` at another tempo / frequency (`with_speed`'s).
    fn set_speed(&mut self, song_ms: f64, tempo: f64, freq: f64) {
        let first = (song_ms * RATE as f64 / 1000.0).floor();
        self.stretch = (tempo != 1.0).then(|| Stretch::new(tempo, first as i64));
        (self.mpos, self.rate) = (if self.stretch.is_some() { 0.0 } else { first }, freq);
    }

    /// Starts at the next rendered frame.
    pub fn play(&mut self, h: &Hit) {
        let (gl, gr) = crate::pan_gains(h.vol, h.pan);
        self.voices.push(Voice {
            s: h.s.clone(),
            pos: 0.0,
            gl,
            gr,
            rate: h.rate as f64,
        });
    }

    /// Replace the wanted loop set: new keys start from the beginning, missing keys stop, kept keys follow the new rate/volume.
    pub fn set_loops(&mut self, specs: Vec<LoopSpec>) {
        self.loops.retain(|k, _| specs.iter().any(|s| s.key == *k));
        for s in specs {
            let e = self.loops.entry(s.key).or_insert_with(|| LoopVoice {
                s: s.s.clone(),
                vol: s.vol,
                rate: s.rate,
                pan: s.pan,
                phase: 0.0,
            });
            (e.vol, e.rate, e.pan) = (s.vol, s.rate, s.pan);
        }
    }

    /// The music's speed (and pitch) relative to the file's, like `Engine::music_rate`.
    pub fn set_rate(&mut self, r: f64) {
        self.rate = r
    }

    /// The music is decoded far enough to render the next `frames` frames (the browser and Wii U builds wait for it instead of mixing silence).
    #[cfg(any(test, target_os = "wasi", target_os = "cafe"))]
    pub(crate) fn music_ready(&self, frames: usize) -> bool {
        let Some(m) = &self.music else { return true };
        let end = match &self.stretch {
            Some(s) => s.source_needed(frames as f64 * self.rate + 2.0),
            None => (self.mpos + frames as f64 * self.rate).ceil() as i64 + 2,
        };
        m.decoded_to(end)
    }

    pub fn render(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        let n = out.len() / 2;
        let (mg, eg) = (self.music_vol * gain(MUSIC), gain(EFFECT));
        if let Some(m) = &self.music {
            let stretch = &mut self.stretch;
            let mut read = |first: i64, buf: &mut [f32]| match stretch {
                Some(s) => s.read(m, first, buf),
                None => m.read(first, buf),
            };
            if self.rate == 1.0 && self.mpos.fract() == 0.0 {
                read(self.mpos as i64, out)
            } else {
                // linear interpolation between the music frames around each output frame
                let i0 = self.mpos.floor();
                let mut src = vec![0.0; ((n as f64 * self.rate).ceil() as usize + 2) * 2];
                read(i0 as i64, &mut src);
                for i in 0..n {
                    let p = self.mpos - i0 + i as f64 * self.rate;
                    let (a, f) = (p as usize, p.fract() as f32);
                    for c in 0..2 {
                        out[i * 2 + c] = src[a * 2 + c] * (1.0 - f) + src[a * 2 + 2 + c] * f
                    }
                }
            }
            out.iter_mut().for_each(|v| *v *= mg);
        }
        mix_voices(&mut self.voices, out, eg);
        mix_voices(&mut self.events, out, eg);
        for l in self.loops.values_mut() {
            let len = l.s.l.len();
            if len == 0 {
                continue;
            }
            let (gl, gr) = crate::pan_gains(l.vol, l.pan);
            for i in 0..n {
                let (a, f) = (l.phase as usize % len, (l.phase - l.phase.floor()) as f32);
                let b = (a + 1) % len;
                out[i * 2] += (l.s.l[a] * (1.0 - f) + l.s.l[b] * f) * gl * eg;
                out[i * 2 + 1] += (l.s.r[a] * (1.0 - f) + l.s.r[b] * f) * gr * eg;
                l.phase += l.rate as f64;
            }
        }
        self.mpos += n as f64 * self.rate;
    }
}

/// Adds the playing hit sounds to `out` (interleaved stereo at the mixer's rate), moving them on; finished ones are dropped.
fn mix_voices(voices: &mut Vec<Voice>, out: &mut [f32], eg: f32) {
    let n = out.len() / 2;
    for v in voices.iter_mut() {
        let len = v.s.l.len();
        if v.rate == 1.0 {
            let p = v.pos as usize;
            let k = (len - p).min(n);
            for i in 0..k {
                out[i * 2] += v.s.l[p + i] * v.gl * eg;
                out[i * 2 + 1] += v.s.r[p + i] * v.gr * eg
            }
            v.pos += k as f64;
        } else {
            // linear interpolation at the sample's sped-up / slowed-down rate (pitch follows, like a BASS frequency change)
            for i in 0..n {
                if v.pos >= len as f64 {
                    break;
                }
                let (a, f) = (v.pos as usize, v.pos.fract() as f32);
                let b = (a + 1).min(len - 1);
                out[i * 2] += (v.s.l[a] * (1.0 - f) + v.s.l[b] * f) * v.gl * eg;
                out[i * 2 + 1] += (v.s.r[a] * (1.0 - f) + v.s.r[b] * f) * v.gr * eg;
                v.pos += v.rate;
            }
        }
    }
    voices.retain(|v| v.pos < v.s.l.len() as f64);
}

enum Cmd {
    Hits(Vec<Hit>),
    Events(Vec<Hit>),
    StopEvents,
    Loops(Vec<LoopSpec>),
    DropMusic,
    MusicVolume(f32),
    MusicRate(f64),
    /// song ms at the mixer's frame 0 (as if it had always run at this speed), tempo, frequency
    Speed(f64, f64, f64),
    Pause(bool),
    Stop,
}

pub struct Engine {
    tx: mpsc::Sender<Cmd>,
    /// dropping it ends the thread that owns the output stream
    keep: Option<mpsc::Sender<()>>,
    t0: Instant,
    song_start: f64,
    /// tempo and frequency: their product is the song ms per output ms
    speed: (f64, f64),
    /// f64 bits: ms the audible output trails the wall clock (set by the device callback; NaN until its first measurement)
    lag_ms: Arc<AtomicU64>,
    /// f64 bits: the last `song_time` handed out (it never goes back)
    last: AtomicU64,
    /// the music's length, as it is known so far
    music: Option<Arc<Music>>,
}

/// The device side of the mixer: pulls 44.1 kHz frames and resamples them linearly to the device's rate and channel count.
struct Feed {
    mixer: Mixer,
    rx: mpsc::Receiver<Cmd>,
    stopped: bool,
    paused: bool,
    /// rendered stereo frames not yet consumed
    src: Vec<f32>,
    /// mixer frame of `src[0]`
    base: u64,
    /// read position in `src` (frames)
    pos: f64,
    /// mixer frames per device frame
    step: f64,
    channels: usize,
    /// `SILENCE_EPOCH` when it was made: a later `silence_all` mutes it
    epoch: u64,
}

/// bumped by `silence_all`
static SILENCE_EPOCH: AtomicU64 = AtomicU64::new(0);

/// Mutes every engine started so far, for good (the game crashed: in the browser its threads live on behind the crash window);
/// engines started afterwards play.
pub fn silence_all() {
    SILENCE_EPOCH.fetch_add(1, Ordering::Relaxed);
}

impl Feed {
    fn new(mixer: Mixer, rx: mpsc::Receiver<Cmd>) -> Self {
        Self {
            mixer,
            rx,
            stopped: false,
            paused: false,
            src: vec![],
            base: 0,
            pos: 0.0,
            step: 1.0,
            channels: 2,
            epoch: SILENCE_EPOCH.load(Ordering::Relaxed),
        }
    }

    fn silenced(&self) -> bool {
        self.epoch != SILENCE_EPOCH.load(Ordering::Relaxed)
    }

    /// The device's format (a new stream on another device keeps the mixer where it was).
    fn set_format(&mut self, rate: u32, channels: usize) {
        (self.step, self.channels) = (RATE as f64 / rate as f64, channels)
    }

    /// Mixer frame (fractional) of the next device frame.
    fn at(&self) -> f64 {
        self.base as f64 + self.pos
    }

    /// Applies the commands sent since the last callback.
    fn commands(&mut self) {
        while let Ok(c) = self.rx.try_recv() {
            self.apply(c)
        }
    }

    fn apply(&mut self, c: Cmd) {
        let m = &mut self.mixer;
        match c {
            Cmd::Hits(h) => h.iter().for_each(|h| m.play(h)),
            Cmd::Events(h) => h.iter().for_each(|h| {
                m.play(h);
                m.events.extend(m.voices.pop())
            }),
            Cmd::StopEvents => m.events.clear(),
            Cmd::Loops(l) => m.set_loops(l),
            Cmd::DropMusic => m.music = None,
            Cmd::MusicVolume(v) => m.music_vol = v,
            Cmd::MusicRate(r) => m.rate = r,
            Cmd::Speed(start, tempo, freq) => m.set_speed(
                start
                    + (self.base as f64 + (self.src.len() / 2) as f64) * 1000.0 / RATE as f64
                        * tempo
                        * freq,
                tempo,
                freq,
            ),
            Cmd::Pause(p) => self.paused = p,
            Cmd::Stop => self.stopped = true,
        }
    }

    /// The browser build's hit sounds: started inside audio already queued for the player instead of after it. The ring's frames
    /// `from..to` (`from` just past what the player may be reading) get the sound's first frames added, then the frames rendered here
    /// but not handed over yet, and the mixer carries the sound on after them, so it plays on unbroken. Only at the mixer's own rate;
    /// false: not possible (paused, stopped, resampling), play it the usual way.
    #[cfg(any(test, target_os = "wasi", target_os = "cafe"))]
    fn play_late(&mut self, h: &Hit, ring: &mut [f32], from: u32, to: u32) -> bool {
        if self.step != 1.0
            || self.channels != 2
            || self.pos.fract() != 0.0
            || self.paused
            || self.stopped
            || self.silenced()
        {
            return false;
        }
        let (gl, gr) = crate::pan_gains(h.vol, h.pan);
        let (eg, rate, s) = (gain(EFFECT), h.rate as f64, &h.s);
        let len = s.l.len();
        // the sound's k-th frame, as `Mixer::render` makes it
        let frame = |k: usize| {
            let p = k as f64 * rate;
            (p < len as f64).then(|| {
                let (a, f) = (p as usize, p.fract() as f32);
                let b = (a + 1).min(len - 1);
                (
                    (s.l[a] * (1.0 - f) + s.l[b] * f) * gl * eg,
                    (s.r[a] * (1.0 - f) + s.r[b] * f) * gr * eg,
                )
            })
        };
        let frames = (ring.len() / 2) as u32;
        let mut k = 0;
        // `from` past `to`: the queue is shorter than the margin, the sound starts in the frames rendered here
        let queued = to.wrapping_sub(from);
        if queued <= frames {
            for i in 0..queued {
                let Some((l, r)) = frame(k) else { return true };
                let x = (from.wrapping_add(i) % frames) as usize * 2;
                ring[x] += l;
                ring[x + 1] += r;
                k += 1;
            }
        }
        for j in self.pos as usize..self.src.len() / 2 {
            let Some((l, r)) = frame(k) else { return true };
            self.src[j * 2] += l;
            self.src[j * 2 + 1] += r;
            k += 1;
        }
        self.mixer.voices.push(Voice {
            s: h.s.clone(),
            pos: k as f64 * rate,
            gl,
            gr,
            rate,
        });
        true
    }

    fn fill(&mut self, out: &mut [f32]) {
        if self.stopped || self.silenced() {
            out.fill(0.0);
            return;
        }
        // paused: the music, loops and sample events hold where they are; hit sounds already playing play out (stable's hit samples
        // are channels of their own; its pause pauses the music channel and the sample events)
        if self.paused {
            out.fill(0.0);
            if self.mixer.voices.is_empty() {
                return;
            }
            let frames = out.len() / self.channels;
            let mut mix = vec![0.0; ((frames as f64 * self.step).ceil() as usize + 2) * 2];
            mix_voices(&mut self.mixer.voices, &mut mix, gain(EFFECT));
            for (j, o) in out.chunks_exact_mut(self.channels).enumerate() {
                let p = j as f64 * self.step;
                let (i, f) = (p as usize, (p - p.floor()) as f32);
                let (l, r) = (
                    mix[i * 2] * (1.0 - f) + mix[i * 2 + 2] * f,
                    mix[i * 2 + 1] * (1.0 - f) + mix[i * 2 + 3] * f,
                );
                if self.channels == 1 {
                    o[0] = (l + r) / 2.0
                } else {
                    o[0] = l;
                    o[1] = r;
                    o[2..].fill(0.0)
                }
            }
            return;
        }
        for o in out.chunks_exact_mut(self.channels) {
            let i = self.pos as usize;
            while self.src.len() < (i + 2) * 2 {
                let n = self.src.len();
                self.src.resize(n + CHUNK * 2, 0.0);
                self.mixer.render(&mut self.src[n..])
            }
            let (f, s) = ((self.pos - i as f64) as f32, &self.src[i * 2..i * 2 + 4]);
            // not clipped: like BASS's float output, a loud mix (> 1) goes to the system mixer as is, clipped only after its volume
            let (l, r) = (s[0] * (1.0 - f) + s[2] * f, s[1] * (1.0 - f) + s[3] * f);
            if self.channels == 1 {
                o[0] = (l + r) / 2.0
            } else {
                o[0] = l;
                o[1] = r;
                o[2..].fill(0.0)
            }
            self.pos += self.step;
        }
        let k = self.pos as usize;
        self.src.drain(..k * 2);
        (self.base, self.pos) = (self.base + k as u64, self.pos - k as f64);
    }
}

/// The output options (stable's AudioDevice / AudioCompatibility): the device by name ("" = the system default), compatibility mode,
/// and a generation bumped on every change (running engines move to the new output).
static DEVICE: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
static COMPAT: AtomicBool = AtomicBool::new(false);
static OUTPUT_GEN: AtomicUsize = AtomicUsize::new(0);

/// Sets the output device by name ("" = the default) and compatibility mode; running engines reopen their streams on a change.
pub fn set_output(device: &str, compat: bool) {
    let mut d = DEVICE.lock().unwrap();
    if *d == device && COMPAT.load(Ordering::Relaxed) == compat {
        return;
    }
    (*d, _) = (device.to_string(), COMPAT.store(compat, Ordering::Relaxed));
    OUTPUT_GEN.fetch_add(1, Ordering::Relaxed);
}

/// The audio API: compatibility mode takes the platform's default one (Linux: ALSA's default device, higher latency, works everywhere);
/// otherwise Linux uses the sound server's own API, the lowest latency there: PipeWire's when it runs (its ALSA plugin adds ~25 ms of
/// buffering; needs libpipewire 0.3.50+), else PulseAudio's (PulseAudio, or pipewire-pulse beside an older libpipewire), else ALSA,
/// which then plays straight to the card (`open_cpal`).
#[cfg(not(target_os = "android"))]
fn host() -> cpal::Host {
    #[cfg(target_os = "linux")]
    {
        let compat = COMPAT.load(Ordering::Relaxed);
        if !compat && pipewire_sys::available() {
            if let Ok(h) = cpal::host_from_id(cpal::HostId::PipeWire) {
                return h;
            }
        }
        if !compat {
            pulse_cookie();
            if let Ok(h) = cpal::host_from_id(cpal::HostId::PulseAudio) {
                return h;
            }
        }
        if let Ok(h) = cpal::host_from_id(cpal::HostId::Alsa) {
            return h;
        }
    }
    cpal::default_host()
}

/// With no sound server, ALSA's default device mixes through dmix, whose fixed buffer is ~85 ms (4096 frames): the default card is
/// opened directly instead (`plughw`, converting the format), with the game's own small buffer. It holds the card while the game plays
/// (other programs get no sound; busy -> the default device). A user's own ALSA setup (`~/.asoundrc`, `/etc/asound.conf`) may route the
/// default elsewhere, so it is kept then. The card is ALSA's default: `ALSA_CARD` / `ALSA_PCM_CARD`, else 0 (as alsa.conf does).
/// PulseAudio's client cookie, made like libpulse makes it when there is none (256 random bytes, `~/.config/pulse/cookie`): the Rust
/// client sends none without one, which the server refuses.
#[cfg(target_os = "linux")]
fn pulse_cookie() {
    use std::io::Read;
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else {
        return;
    };
    let path = home.join(".config/pulse/cookie");
    if std::env::var_os("PULSE_COOKIE").is_some()
        || path.exists()
        || home.join(".pulse-cookie").exists()
    {
        return;
    }
    let mut key = [0u8; 256];
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut key))
        .is_err()
    {
        return;
    }
    use std::os::unix::fs::OpenOptionsExt;
    let _ = std::fs::create_dir_all(home.join(".config/pulse"))
        .and_then(|_| {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
        })
        .and_then(|mut f| std::io::Write::write_all(&mut f, &key));
}

/// The ALSA buffer (frames per period), doubled at each underrun for the rest of the run.
#[cfg(target_os = "linux")]
static ALSA_FRAMES: AtomicUsize = AtomicUsize::new(128);

#[cfg(target_os = "linux")]
fn alsa_card(host: &cpal::Host) -> Option<cpal::Device> {
    use cpal::traits::HostTrait;
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    // (Fedora ships an /etc/asound.conf of comments only)
    let configured = |p: &Path| {
        std::fs::read_to_string(p).is_ok_and(|s| {
            s.lines()
                .any(|l| !l.trim().is_empty() && !l.trim().starts_with('#'))
        })
    };
    if configured(&home.join(".asoundrc")) || configured(Path::new("/etc/asound.conf")) {
        return None;
    }
    let card = std::env::var("ALSA_PCM_CARD")
        .or_else(|_| std::env::var("ALSA_CARD"))
        .unwrap_or_else(|_| "0".into());
    let dev = std::env::var("ALSA_PCM_DEVICE").unwrap_or_else(|_| "0".into());
    host.device_by_id(&format!("alsa:plughw:CARD={card},DEV={dev}").parse().ok()?)
}

/// The output devices' names, like stable's list of BASS devices with a driver (aliases such as PipeWire's default nodes have none);
/// shortcut: one entry per name (ALSA lists a card once per plugin), and a name picks its first device
/// (Android: one, the system's output)
#[cfg(target_os = "android")]
pub fn output_devices() -> Vec<String> {
    vec![]
}
#[cfg(not(target_os = "android"))]
pub fn output_devices() -> Vec<String> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let mut out: Vec<String> = vec![];
    let host = host();
    // PulseAudio's sinks are all real outputs and name no driver
    #[cfg(target_os = "linux")]
    let any = host.id() == cpal::HostId::PulseAudio;
    #[cfg(not(target_os = "linux"))]
    let any = false;
    for d in host.output_devices().into_iter().flatten() {
        if (any || d.description().is_ok_and(|x| x.driver().is_some()))
            && !out.contains(&d.to_string())
        {
            out.push(d.to_string())
        }
    }
    out
}

/// The song clock's side of a device that pulls buffers: publishes the lag as each buffer is filled.
#[cfg(not(any(target_os = "wasi", target_os = "cafe")))]
struct Clock {
    t0: Instant,
    lag: Arc<AtomicU64>,
    measure: bool,
    smooth: Option<f64>,
    rate: f64,
    channels: usize,
}

#[cfg(not(any(target_os = "wasi", target_os = "cafe")))]
impl Clock {
    /// One device buffer: applies the commands sent since the last one, publishes the lag (`data`'s first frame is heard `delay` ms from
    /// now) and fills `data`.
    fn fill(&mut self, feed: &mut Feed, data: &mut [f32], delay: f64) {
        feed.commands();
        // a paused buffer plays silence without moving the mixer: the lag grows by its length (so the song time stands still), applied to
        // the smoothed value at once
        if feed.paused {
            let ms = (data.len() / self.channels) as f64 * 1000.0 / self.rate;
            if let Some(s) = self.smooth.as_mut() {
                *s += ms
            }
            if !self.measure {
                self.lag.store(
                    (f64::from_bits(self.lag.load(Ordering::Relaxed)) + ms).to_bits(),
                    Ordering::Relaxed,
                )
            }
        }
        if self.measure {
            // lag = now + delay - the mixer time of `data`'s first frame, smoothed against jitter
            let m =
                self.t0.elapsed().as_secs_f64() * 1000.0 + delay - feed.at() * 1000.0 / RATE as f64;
            let v = self.smooth.map_or(m, |l| l + (m - l) * 0.02);
            self.smooth = Some(v);
            self.lag.store(v.to_bits(), Ordering::Relaxed);
        }
        feed.fill(data);
    }
}

#[cfg(not(any(target_os = "wasi", target_os = "cafe", target_os = "android")))]
use open_cpal as open_stream;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
use android::open_stream;

#[cfg(target_os = "wasi")]
use web::open_stream;

/// The browser build's output: the page's AudioWorklet plays a ring of stereo frames in this module's (shared) memory, which a thread of
/// ours keeps filled like a device callback would; the lag is measured from the ring's fill level plus the page's output latency.
#[cfg(target_os = "wasi")]
mod web {
    use super::{Cmd, Feed, RATE};
    use std::sync::{
        atomic::{
            AtomicBool, AtomicU32, AtomicU64,
            Ordering::{Acquire, Relaxed, Release},
        },
        Arc, Mutex,
    };
    use std::time::{Duration, Instant};

    #[link(wasm_import_module = "osm")]
    extern "C" {
        /// Hand the ring (`frames` stereo f32 frames, and its [read, write, closed] frame counters) to the page's player: its id, 0 = no audio
        fn audio_open(ring: *const f32, frames: u32, counters: *const AtomicU32) -> u32;
        /// The player lets go of the ring, then sets its `closed` counter
        fn audio_close(id: u32);
        /// The page's output rate (Hz) and latency (ms: the context's base + output latency)
        fn audio_info(out: *mut f64);
    }

    /// frames kept queued ahead of the player (46 ms at 44.1 kHz), refilled every millisecond: a web worker isn't a real-time thread and
    /// can stall for 10+ ms on a busy machine (11.6 ms here made the music choppy there); hit sounds don't wait for them
    /// (`Feed::play_late`), loops and pauses do
    const AHEAD: u32 = 2048;
    /// frames past the player's read position a hit sound may start at: the 128 it may be reading right now
    const MARGIN: u32 = 128;
    const FRAMES: u32 = 4096;

    pub(super) struct Stream {
        stop: Arc<AtomicBool>,
    }
    impl Drop for Stream {
        fn drop(&mut self) {
            self.stop.store(true, Relaxed)
        }
    }

    struct Ring {
        buf: Box<[f32]>,
        at: [AtomicU32; 3],
    }

    pub(super) fn open_stream(
        feed: Arc<Mutex<Feed>>,
        t0: Instant,
        (lag, measure): (Arc<AtomicU64>, bool),
    ) -> Option<Stream> {
        let ring = Box::new(Ring {
            buf: vec![0.0; FRAMES as usize * 2].into_boxed_slice(),
            at: Default::default(),
        });
        let id = unsafe { audio_open(ring.buf.as_ptr(), FRAMES, ring.at.as_ptr()) };
        if id == 0 {
            return None;
        }
        let info = || {
            let mut i = [0f64; 2];
            unsafe { audio_info(i.as_mut_ptr()) };
            i
        };
        let rate = info()[0];
        feed.lock().unwrap().set_format(rate as u32, 2);
        let stop = Arc::new(AtomicBool::new(false));
        let quit = stop.clone();
        std::thread::spawn(move || {
            let mut ring = ring;
            let (mut smooth, mut data) = (None::<f64>, vec![0f32; AHEAD as usize * 2]);
            while !quit.load(Relaxed) {
                let (r, w) = (ring.at[0].load(Acquire), ring.at[1].load(Relaxed));
                let queued = w.wrapping_sub(r);
                // commands every millisecond, not only when the queue needs topping up: hit sounds go into the queued audio at once
                {
                    let mut feed = feed.lock().unwrap();
                    while let Ok(c) = feed.rx.try_recv() {
                        match c {
                            Cmd::Hits(hits) => {
                                for h in &hits {
                                    if !feed.play_late(h, &mut ring.buf, r.wrapping_add(MARGIN), w)
                                    {
                                        feed.mixer.play(h)
                                    }
                                }
                            }
                            c => feed.apply(c),
                        }
                    }
                }
                if queued < AHEAD {
                    let data = &mut data[..(AHEAD - queued) as usize * 2];
                    let mut feed = feed.lock().unwrap();
                    feed.commands();
                    // the song isn't decoded that far yet (its decoder starts late here: a new thread is a new worker, and file reads queue
                    // behind the Player's other loading): the mixer waits, like a BASS stream that has no data yet, instead of playing silence
                    // through the start of the song; its clock holds with it (the lag grows with the wait, at once, unsmoothed)
                    // shortcut: with a fixed OSM_AUDIO_LATENCY the clock doesn't hold during the wait
                    if !feed.paused && !feed.stopped && !feed.mixer.music_ready(data.len() / 2) {
                        if measure {
                            let m = t0.elapsed().as_secs_f64() * 1000.0
                                + queued as f64 * 1000.0 / rate
                                + info()[1]
                                - feed.at() * 1000.0 / RATE as f64;
                            smooth = Some(m);
                            lag.store(m.to_bits(), Relaxed);
                        }
                        drop(feed);
                        std::thread::sleep(Duration::from_millis(1));
                        continue;
                    }
                    // a paused fill queues silence without moving the mixer: the lag grows by its length (so the song time stands still)
                    if feed.paused {
                        let ms = (data.len() / 2) as f64 * 1000.0 / rate;
                        if let Some(s) = smooth.as_mut() {
                            *s += ms
                        }
                        if !measure {
                            lag.store((f64::from_bits(lag.load(Relaxed)) + ms).to_bits(), Relaxed)
                        }
                    }
                    if measure {
                        // the first frame of `data` is heard after everything queued before it and the page's output latency
                        let delay = queued as f64 * 1000.0 / rate + info()[1];
                        let m = t0.elapsed().as_secs_f64() * 1000.0 + delay
                            - feed.at() * 1000.0 / RATE as f64;
                        let v = smooth.map_or(m, |l| l + (m - l) * 0.02);
                        smooth = Some(v);
                        lag.store(v.to_bits(), Relaxed);
                    }
                    feed.fill(data);
                    drop(feed);
                    // only frames the player is done with (behind its read counter) are written
                    for (i, f) in data.chunks_exact(2).enumerate() {
                        let at = (w.wrapping_add(i as u32) % FRAMES) as usize * 2;
                        ring.buf[at..at + 2].copy_from_slice(f);
                    }
                    ring.at[1].store(w.wrapping_add((data.len() / 2) as u32), Release);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            // the player may still read the ring until it has let go of it
            unsafe { audio_close(id) }
            let t = Instant::now();
            while ring.at[2].load(Acquire) == 0 && t.elapsed() < Duration::from_secs(1) {
                std::thread::sleep(Duration::from_millis(5))
            }
            if ring.at[2].load(Acquire) == 0 {
                Box::leak(ring);
            }
        });
        Some(Stream { stop })
    }
}

#[cfg(target_os = "cafe")]
use wiiu::open_stream;

/// The Wii U's output: AX (the console's mixer, to the TV and the GamePad) plays two looping 16-bit voices, left and right, over rings
/// in memory that a thread of ours keeps filled, like the browser build's player; AX converts the mixer's 44.1 kHz to its 48. The lag is
/// measured from the rings' fill level plus AX's own delay.
#[cfg(target_os = "cafe")]
mod wiiu {
    use super::{AtomicU64, Cmd, Feed, RATE};
    use cafe_sys::{
        coreinit::cache,
        sndcore2::{self as ax, device::DeviceType, voice},
    };
    use std::sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc, Mutex,
    };
    use std::time::{Duration, Instant};

    /// frames kept queued ahead of AX (23 ms), refilled every millisecond; hit sounds go into the queued audio (`Feed::play_late`)
    const AHEAD: u32 = 1024;
    /// frames past AX's read position a hit sound may start at: one 3 ms AX frame (144 samples at 48 kHz) and some
    const MARGIN: u32 = 192;
    const FRAMES: u32 = 4096;
    /// AX's delay from a voice's read position to the speakers: its 3 ms frame, run one frame ahead
    // shortcut: an estimate, not measured on a console; the game's offset options correct the rest
    const AX_DELAY_MS: f64 = 6.0;

    pub(super) struct Stream {
        stop: Arc<AtomicBool>,
    }
    impl Drop for Stream {
        fn drop(&mut self) {
            self.stop.store(true, Relaxed)
        }
    }

    /// One channel's voice and its ring (16-bit samples, big-endian as AX reads them).
    struct Channel {
        v: *mut voice::Voice,
        ring: Box<[i16]>,
    }
    unsafe impl Send for Channel {}

    fn init() -> bool {
        static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *OK.get_or_init(|| unsafe {
            if ax::is_init() != 0 {
                return true;
            }
            let p = ax::InitParams {
                renderer: ax::InitRenderer::KHZ_48,
                frame_size: 0,
                pipeline: ax::InitPipeline::SINGLE,
            };
            // (its result isn't one: wut declares the call void, and emulators return nothing)
            ax::init_with_params(&p);
            ax::is_init() != 0
        })
    }

    /// A voice playing `ring` in a loop, mixed into output channel `side` (0 left, 1 right) of the TV and the GamePad.
    unsafe fn channel(side: usize) -> Option<Channel> {
        let ring = vec![0i16; FRAMES as usize].into_boxed_slice();
        let v = voice::acquire(voice::Priority(31), None, std::ptr::null_mut());
        if v.is_null() {
            return None;
        }
        voice::begin(v);
        voice::set_type(v, voice::Type::Normal);
        voice::set_ve(
            v,
            &voice::VeData {
                volume: 0x8000,
                delta: 0,
            },
        );
        for (dev, n) in [(DeviceType::Tv, 6), (DeviceType::Drc, 4)] {
            let mut mix: Vec<voice::DeviceMixData> = vec![std::mem::zeroed(); n];
            mix[side].bus[0].volume = 0x8000;
            voice::set_device_mix(v, dev, 0, mix.as_mut_ptr());
        }
        voice::set_offsets(
            v,
            &voice::Offsets {
                format: voice::Format::PCM16,
                loop_flag: voice::Loop::ENABLED,
                loop_offset: 0,
                end_offset: FRAMES - 1,
                current_offset: 0,
                data: ring.as_ptr().cast(),
            },
        );
        voice::set_src_type(v, voice::SrcType::Linear);
        voice::set_src_ratio(v, RATE as f32 / ax::get_input_samples_per_sec() as f32);
        voice::end(v);
        Some(Channel { v, ring })
    }

    pub(super) fn open_stream(
        feed: Arc<Mutex<Feed>>,
        t0: Instant,
        (lag, measure): (Arc<AtomicU64>, bool),
    ) -> Option<Stream> {
        if !init() {
            return None;
        }
        let mut chans = unsafe { [channel(0)?, channel(1)?] };
        feed.lock().unwrap().set_format(RATE as u32, 2);
        let rate = RATE as f64;
        unsafe {
            for c in &chans {
                voice::begin(c.v);
                voice::set_state(c.v, voice::State::PLAYING)
            }
            for c in &chans {
                voice::end(c.v);
            }
        }
        let stop = Arc::new(AtomicBool::new(false));
        let quit = stop.clone();
        std::thread::spawn(move || {
            // above the game's thread: Cafe OS doesn't share a core between threads of one priority, so a busy game thread (loading)
            // starved this one and AX looped its stale ring (a loud buzz on a console; Cemu time-slices them)
            unsafe {
                use cafe_sys::coreinit::thread;
                let me = thread::get_current();
                thread::set_priority(
                    me,
                    thread::Priority((thread::get_priority(me).0 - 4).max(1)),
                );
            }
            // what was handed to AX, as f32 stereo frames: late hit sounds are mixed into it, then written out again
            let mut shadow = vec![0f32; FRAMES as usize * 2];
            let (mut smooth, mut data) = (None::<f64>, vec![0f32; AHEAD as usize * 2]);
            let (mut read, mut last, mut w) = (0u32, 0u32, 0u32);
            let write = |chans: &mut [Channel; 2], shadow: &[f32], from: u32, to: u32| {
                for i in 0..to.wrapping_sub(from) {
                    let at = (from.wrapping_add(i) % FRAMES) as usize;
                    for (c, ch) in chans.iter_mut().enumerate() {
                        ch.ring[at] = (shadow[at * 2 + c].clamp(-1.0, 1.0) * 32767.0) as i16
                    }
                }
                for ch in chans.iter() {
                    unsafe { cache::dc_flush_range(ch.ring.as_ptr().cast(), FRAMES * 2) }
                }
            };
            while !quit.load(Relaxed) {
                // AX's read position, counted on past the ring's wraps
                let mut o: voice::Offsets = unsafe { std::mem::zeroed() };
                unsafe { voice::get_offsets(chans[0].v, &mut o) };
                let cur = o.current_offset % FRAMES;
                read = read.wrapping_add(cur.wrapping_sub(last).wrapping_add(FRAMES) % FRAMES);
                last = cur;
                // AX ran past what was written (a stall): carry on from where it is
                if read.wrapping_sub(w) < FRAMES / 2 && read != w {
                    w = read
                }
                let queued = w.wrapping_sub(read);
                {
                    let mut feed = feed.lock().unwrap();
                    let mut late = false;
                    while let Ok(c) = feed.rx.try_recv() {
                        match c {
                            Cmd::Hits(hits) => {
                                for h in &hits {
                                    if feed.play_late(h, &mut shadow, read.wrapping_add(MARGIN), w)
                                    {
                                        late = true
                                    } else {
                                        feed.mixer.play(h)
                                    }
                                }
                            }
                            c => feed.apply(c),
                        }
                    }
                    if late {
                        drop(feed);
                        write(&mut chans, &shadow, read.wrapping_add(MARGIN), w)
                    }
                }
                if queued < AHEAD {
                    let data = &mut data[..(AHEAD - queued) as usize * 2];
                    let mut feed = feed.lock().unwrap();
                    feed.commands();
                    // the song isn't decoded that far yet: the mixer waits (silence queued) and its clock holds with it
                    if !feed.paused && !feed.stopped && !feed.mixer.music_ready(data.len() / 2) {
                        if measure {
                            let m = t0.elapsed().as_secs_f64() * 1000.0
                                + queued as f64 * 1000.0 / rate
                                + AX_DELAY_MS
                                - feed.at() * 1000.0 / RATE as f64;
                            smooth = Some(m);
                            lag.store(m.to_bits(), Relaxed);
                        }
                        drop(feed);
                        data.fill(0.0);
                    } else {
                        if feed.paused {
                            let ms = (data.len() / 2) as f64 * 1000.0 / rate;
                            if let Some(s) = smooth.as_mut() {
                                *s += ms
                            }
                            if !measure {
                                lag.store(
                                    (f64::from_bits(lag.load(Relaxed)) + ms).to_bits(),
                                    Relaxed,
                                )
                            }
                        }
                        if measure {
                            let delay = queued as f64 * 1000.0 / rate + AX_DELAY_MS;
                            let m = t0.elapsed().as_secs_f64() * 1000.0 + delay
                                - feed.at() * 1000.0 / RATE as f64;
                            let v = smooth.map_or(m, |l| l + (m - l) * 0.02);
                            smooth = Some(v);
                            lag.store(v.to_bits(), Relaxed);
                        }
                        feed.fill(data);
                    }
                    let n = (data.len() / 2) as u32;
                    for (i, f) in data.chunks_exact(2).enumerate() {
                        let at = (w.wrapping_add(i as u32) % FRAMES) as usize * 2;
                        shadow[at..at + 2].copy_from_slice(f);
                    }
                    // what AX already played is cleared, so a stall plays silence instead of the ring's last lap again
                    let end = w.wrapping_add(n);
                    for i in 0..read.wrapping_add(FRAMES).wrapping_sub(end) {
                        shadow[(end.wrapping_add(i) % FRAMES) as usize * 2..][..2].fill(0.0)
                    }
                    write(&mut chans, &shadow, w, read.wrapping_add(FRAMES));
                    w = w.wrapping_add(n);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            unsafe {
                for c in &chans {
                    voice::free(c.v)
                }
            }
        });
        Some(Stream { stop })
    }
}

/// Opens the chosen output device (missing: the default one; on ALSA without a sound server the card itself, see `alsa_card`): 44.1 kHz
/// stereo f32 when it takes it, else its default f32 format (resampled); 128-frame buffers on Linux (ALSA: growing on underruns), ~10 ms
/// elsewhere (compatibility mode: the device's default buffering).
/// shortcut: f32 devices only (every WASAPI shared / CoreAudio / PipeWire one); add i16 when one shows up.
/// `lag`: where to publish the lag, and whether to measure it (else it stays fixed, moved on only by paused time).
#[cfg(not(any(target_os = "wasi", target_os = "cafe", target_os = "android")))]
fn open_cpal(
    feed: Arc<std::sync::Mutex<Feed>>,
    t0: Instant,
    (lag, measure): (Arc<AtomicU64>, bool),
) -> Option<cpal::Stream> {
    use cpal::traits::HostTrait;
    let host = host();
    let name = DEVICE.lock().unwrap().clone();
    let chosen = (!name.is_empty())
        .then(|| host.output_devices().ok()?.find(|d| d.to_string() == name))
        .flatten();
    #[cfg(target_os = "linux")]
    if chosen.is_none() && !COMPAT.load(Ordering::Relaxed) && host.id() == cpal::HostId::Alsa {
        if let Some(s) = alsa_card(&host)
            .and_then(|d| open_device(&host, d, feed.clone(), t0, (lag.clone(), measure)))
        {
            return Some(s);
        }
    }
    open_device(
        &host,
        chosen.or_else(|| host.default_output_device())?,
        feed,
        t0,
        (lag, measure),
    )
}

#[cfg(not(any(target_os = "wasi", target_os = "cafe", target_os = "android")))]
fn open_device(
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))] host: &cpal::Host,
    dev: cpal::Device,
    feed: Arc<std::sync::Mutex<Feed>>,
    t0: Instant,
    (lag, measure): (Arc<AtomicU64>, bool),
) -> Option<cpal::Stream> {
    use cpal::traits::{DeviceTrait, StreamTrait};
    let f32_ = cpal::SampleFormat::F32;
    let sup = dev
        .supported_output_configs()
        .ok()?
        .find(|c| {
            c.sample_format() == f32_
                && c.channels() == 2
                && (c.min_sample_rate()..=c.max_sample_rate()).contains(&(RATE as u32))
        })
        .map(|c| c.with_sample_rate(RATE as u32))
        .or_else(|| {
            dev.default_output_config()
                .ok()
                .filter(|c| c.sample_format() == f32_)
        })?;
    let mut cfg = sup.config();
    // PipeWire runs its whole graph at the smallest buffer a client asks for and plays a buffer two of them (+ ~2.7 ms) after handing
    // it out, so the buffer sets how long after a press its hit sound is heard: 128 frames (2.7 ms; ~9 ms press to sound, 256 gave ~16).
    // PulseAudio (latency target = 2 buffers) gets the same; the server raises it itself when it underruns. ALSA (2 periods of it,
    // ~6.5 ms from callback to sound on the card here) starts at 128 too and doubles at each underrun (`ALSA_FRAMES`, up to 1024; the
    // stream reopens), since its callback thread isn't real-time like PipeWire's. `OSM_AUDIO_BUF=<frames>` fixes it (less for lower
    // latency, more if the sound crackles).
    #[cfg(target_os = "linux")]
    let realtime = host.id() != cpal::HostId::PipeWire;
    #[cfg(target_os = "linux")]
    let fixed = std::env::var("OSM_AUDIO_BUF")
        .ok()
        .and_then(|v| v.parse().ok());
    #[cfg(target_os = "linux")]
    let alsa = host.id() == cpal::HostId::Alsa;
    #[cfg(target_os = "linux")]
    let frames = Some(fixed.unwrap_or(if alsa {
        ALSA_FRAMES.load(Ordering::Relaxed) as u32
    } else {
        128
    }));
    #[cfg(not(target_os = "linux"))]
    let frames = None;
    if let (cpal::SupportedBufferSize::Range { min, max }, false) =
        (sup.buffer_size(), COMPAT.load(Ordering::Relaxed))
    {
        cfg.buffer_size =
            cpal::BufferSize::Fixed(frames.unwrap_or(cfg.sample_rate / 100).clamp(*min, *max))
    }
    feed.lock()
        .unwrap()
        .set_format(cfg.sample_rate, cfg.channels as usize);
    let mut clock = Clock {
        t0,
        lag,
        measure,
        smooth: None,
        rate: cfg.sample_rate as f64,
        channels: cfg.channels as usize,
    };
    #[cfg(target_os = "linux")]
    let mut first = true;
    let stream = dev
        .build_output_stream(
            cfg,
            move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
                // shortcut: SCHED_FIFO works only where the user may (rtprio limit, e.g. the audio group); asking RealtimeKit over D-Bus would
                // reach more systems, add it if crackles show up there
                #[cfg(target_os = "linux")]
                if std::mem::take(&mut first) && realtime {
                    unsafe {
                        libc::sched_setscheduler(
                            0,
                            libc::SCHED_FIFO,
                            &libc::sched_param { sched_priority: 10 },
                        );
                    }
                }
                let ts = info.timestamp();
                clock.fill(
                    &mut feed.lock().unwrap(),
                    data,
                    ts.playback.duration_since(ts.callback).as_secs_f64() * 1000.0,
                );
            },
            move |e| {
                eprintln!("audio: {e}");
                #[cfg(target_os = "linux")]
                if alsa && fixed.is_none() && e.kind() == cpal::ErrorKind::Xrun {
                    let f = ALSA_FRAMES.load(Ordering::Relaxed);
                    if f < 1024
                        && ALSA_FRAMES
                            .compare_exchange(f, f * 2, Ordering::Relaxed, Ordering::Relaxed)
                            .is_ok()
                    {
                        eprintln!("audio: underrun, ALSA buffer {f} -> {} frames", f * 2);
                        OUTPUT_GEN.fetch_add(1, Ordering::Relaxed);
                    }
                }
            },
            None,
        )
        .ok()?;
    stream.play().ok()?;
    Some(stream)
}

impl Engine {
    /// `song_start`: song time (ms) the game begins at (may be negative: silence until the music's 0). Without an output device it runs silent.
    pub fn start(music: Option<Arc<Music>>, song_start: f64) -> Self {
        Self::start_with_speed(music, song_start, 1.0, 1.0)
    }

    /// `start` with the music sped up: `tempo` keeps the pitch (DT / HT), `freq` raises it (NC); `song_time` runs at tempo × freq.
    pub fn start_with_speed(
        music: Option<Arc<Music>>,
        song_start: f64,
        tempo: f64,
        freq: f64,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let (keep, keep_rx) = mpsc::channel::<()>();
        let t0 = Instant::now();
        let fixed: Option<f64> = std::env::var("OSM_AUDIO_LATENCY")
            .ok()
            .and_then(|v| v.parse().ok());
        let lag_ms = Arc::new(AtomicU64::new(fixed.unwrap_or(f64::NAN).to_bits()));
        let lag = (lag_ms.clone(), fixed.is_none());
        // the stream lives on its own thread (not every backend's stream is Send) until the engine is dropped; an output change
        // (`set_output`) reopens it on the new device, the mixer carrying on where it was
        let track = music.clone();
        let feed = Arc::new(std::sync::Mutex::new(Feed::new(
            Mixer::with_speed(music, song_start, tempo, freq),
            rx,
        )));
        thread::spawn(move || loop {
            let gen = OUTPUT_GEN.load(Ordering::Relaxed);
            let stream = open_stream(feed.clone(), t0, lag.clone());
            // no device: the wall clock alone
            if stream.is_none() {
                let _ = lag.0.compare_exchange(
                    f64::NAN.to_bits(),
                    0f64.to_bits(),
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                );
            }
            loop {
                match keep_rx.recv_timeout(std::time::Duration::from_millis(100)) {
                    Err(mpsc::RecvTimeoutError::Timeout)
                        if OUTPUT_GEN.load(Ordering::Relaxed) == gen => {}
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    _ => return,
                }
            }
        });
        Self {
            tx,
            keep: Some(keep),
            t0,
            song_start,
            speed: (tempo, freq),
            lag_ms,
            last: AtomicU64::new(f64::NEG_INFINITY.to_bits()),
            music: track,
        }
    }

    /// The music played to its end (the song clock runs on past it, where stable's stops with the track).
    pub fn music_ended(&self) -> bool {
        self.music
            .as_ref()
            .is_some_and(|m| self.song_time() >= m.len_ms())
    }

    /// Song time (ms) matching what is audible right now (starts the output lag below `song_start`).
    /// Held at `song_start` until the first callback measured the lag (the stream opens ~10 ms after `start`, and its first measurement lands
    /// below the wall clock by the output delay), and never going back, so a (re)start holds the clock instead of rewinding it.
    pub fn song_time(&self) -> f64 {
        let lag = f64::from_bits(self.lag_ms.load(Ordering::Relaxed));
        let raw = if lag.is_nan() {
            self.song_start
        } else {
            self.song_start
                + (self.t0.elapsed().as_secs_f64() * 1000.0 - lag) * self.speed.0 * self.speed.1
        };
        let t = raw.max(f64::from_bits(self.last.load(Ordering::Relaxed)));
        self.last.store(t.to_bits(), Ordering::Relaxed);
        t
    }

    /// The measured output delay (ms): how long after the mixer renders audio it is heard. NaN before the first measurement.
    pub fn output_lag(&self) -> f64 {
        f64::from_bits(self.lag_ms.load(Ordering::Relaxed))
    }

    pub fn hits(&self, h: Vec<Hit>) {
        if !h.is_empty() {
            let _ = self.tx.send(Cmd::Hits(h));
        }
    }
    /// Song-time sample events (storyboard samples, countdown, section pass / fail): held by `pause` like the music.
    pub fn events(&self, h: Vec<Hit>) {
        if !h.is_empty() {
            let _ = self.tx.send(Cmd::Events(h));
        }
    }
    /// Stops every sample event still playing (stable's fail).
    pub fn stop_events(&self) {
        let _ = self.tx.send(Cmd::StopEvents);
    }
    pub fn loops(&self, l: Vec<LoopSpec>) {
        let _ = self.tx.send(Cmd::Loops(l));
    }
    /// Music gain 0..1 (hit sounds keep theirs).
    pub fn music_volume(&self, v: f32) {
        let _ = self.tx.send(Cmd::MusicVolume(v));
    }
    /// Silence the music.
    pub fn drop_music(&self) {
        let _ = self.tx.send(Cmd::DropMusic);
    }
    /// Music playback speed (and pitch) relative to the file's, like setting BASS's channel frequency (it replaces the start's `freq`, the
    /// tempo stays); `song_time` does not follow it (the caller keeps its own clock).
    pub fn music_rate(&self, r: f64) {
        let _ = self.tx.send(Cmd::MusicRate(r));
    }
    /// Changes the music's speed while it plays (`start_with_speed`'s `tempo` / `freq`), without a gap; `song_time` runs on from where it is.
    pub fn set_speed(&mut self, tempo: f64, freq: f64) {
        if self.speed == (tempo, freq) {
            return;
        }
        let lag = f64::from_bits(self.lag_ms.load(Ordering::Relaxed));
        let played = if lag.is_nan() {
            0.0
        } else {
            self.t0.elapsed().as_secs_f64() * 1000.0 - lag
        };
        self.song_start += played * (self.speed.0 * self.speed.1 - tempo * freq);
        self.speed = (tempo, freq);
        let _ = self.tx.send(Cmd::Speed(self.song_start, tempo, freq));
    }
    /// Pauses / resumes everything (music, sounds, loops) in place, like pausing the BASS channel: `song_time` stands still meanwhile.
    pub fn pause(&self, paused: bool) {
        let _ = self.tx.send(Cmd::Pause(paused));
    }
    /// Silences the engine at once and closes the stream on its own thread (closing can block for a while, which stalled song select).
    pub fn stop(&mut self) {
        let _ = self.tx.send(Cmd::Stop);
        self.keep = None
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop()
    }
}

/// floats per `Music` block (~0.74 s)
const BLOCK: usize = 1 << 16;

/// A song decoded while it plays, like stable's BASS stream (`BASS_StreamCreateFileUser`, DECODE | PRESCAN): the decoder's
/// 44.1 kHz stereo f32 output is appended in fixed blocks by a reader thread (pushing a block never copies the decoded audio, so the
/// mixer never waits on a long lock). Decoding runs far faster than playback (PreviewTime is reached < 50 ms after `open`; frames not decoded yet read as silence).
pub struct Music {
    blocks: RwLock<Vec<Box<[f32]>>>,
    /// stereo frames decoded so far
    frames: AtomicUsize,
    done: AtomicBool,
    /// length the container states, used until the decode is done
    header_ms: f64,
    /// the file's own sample rate (BASS's initial frequency), 44100 when unknown
    native_hz: u32,
}

impl Music {
    pub fn from_pcm(pcm: Vec<f32>) -> Self {
        let frames = pcm.len() / 2;
        Self {
            blocks: RwLock::new(pcm.chunks(BLOCK).map(Box::from).collect()),
            frames: frames.into(),
            done: true.into(),
            header_ms: 0.0,
            native_hz: RATE as u32,
        }
    }

    /// Starts decoding `path` on a thread and returns at once when the container states the length; without one it decodes the whole
    /// file first. `None`: nothing decodable. The decode stops when the `Music` is dropped.
    pub fn open(path: &Path) -> Option<Arc<Self>> {
        // .wav formats only Windows' codecs read (GSM): decoded whole
        let Some(mut d) = crate::decode::Decoder::new(Box::new(std::fs::File::open(path).ok()?))
        else {
            return crate::decode_wav(&std::fs::read(path).ok()?)
                .filter(|s| !s.l.is_empty())
                .map(|s| {
                    Arc::new(Self::from_pcm(
                        s.l.iter().zip(&s.r).flat_map(|(&l, &r)| [l, r]).collect(),
                    ))
                });
        };
        let native_hz = d.native_hz;
        let Some(header_ms) = d.len_ms else {
            let v = d.decode_all();
            return (!v.is_empty()).then(|| {
                Arc::new(Self {
                    native_hz,
                    ..Self::from_pcm(v)
                })
            });
        };
        let m = Arc::new(Self {
            blocks: RwLock::default(),
            frames: 0.into(),
            done: false.into(),
            header_ms,
            native_hz,
        });
        let weak: Weak<Self> = Arc::downgrade(&m);
        thread::spawn(move || {
            let mut buf = Vec::with_capacity(BLOCK * 2);
            loop {
                let more = d.next(&mut buf);
                let Some(m) = weak.upgrade() else { break };
                // whole blocks only (`read` indexes by BLOCK), the remainder at the end
                while buf.len() >= BLOCK || (!more && !buf.is_empty()) {
                    let block: Box<[f32]> = buf.drain(..BLOCK.min(buf.len())).collect();
                    let k = block.len() / 2;
                    m.blocks.write().unwrap().push(block);
                    m.frames.fetch_add(k, Ordering::Release);
                }
                if !more {
                    m.done.store(true, Ordering::Release);
                    break;
                }
            }
        });
        Some(m)
    }

    /// The file's own sample rate (Hz).
    pub fn native_hz(&self) -> u32 {
        self.native_hz
    }

    /// The whole file is decoded.
    pub fn decoded(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    /// Frames before `end` are decoded (or the decode is done).
    #[cfg(any(test, target_os = "wasi", target_os = "cafe"))]
    pub(crate) fn decoded_to(&self, end: i64) -> bool {
        self.done.load(Ordering::Acquire) || end <= self.frames.load(Ordering::Acquire) as i64
    }

    /// Length (ms): exact once decoded, the header's until then.
    pub fn len_ms(&self) -> f64 {
        let f = self.frames.load(Ordering::Acquire) as f64 * 1000.0 / RATE as f64;
        if self.done.load(Ordering::Acquire) {
            f
        } else {
            self.header_ms.max(f)
        }
    }

    /// Interleaved stereo of the frames from `first` on into `out`: silence before 0 and past what is decoded.
    pub fn read(&self, first: i64, out: &mut [f32]) {
        let b = self.blocks.read().unwrap();
        for (i, o) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let f = first + i as i64;
            let at = (f >= 0).then(|| f as usize * 2).and_then(|x| {
                b.get(x / BLOCK)
                    .and_then(|bl| bl.get(x % BLOCK..x % BLOCK + 2))
            });
            o.copy_from_slice(at.unwrap_or(&[0.0, 0.0]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn song_time_starts_at_the_start_and_never_goes_back() {
        let e = Engine::start(None, 1000.0);
        let mut prev = e.song_time();
        assert_eq!(prev, 1000.0);
        let t0 = Instant::now();
        while t0.elapsed() < std::time::Duration::from_millis(150) {
            let t = e.song_time();
            assert!(t >= prev, "{t} < {prev}");
            prev = t;
        }
    }

    #[test]
    fn speed_changes_while_playing() {
        // the left channel holds its own frame number: what plays after the change is where the song clock puts it
        let music = Arc::new(Music::from_pcm(
            (0..RATE * 4).flat_map(|i| [i as f32, 0.0]).collect(),
        ));
        let (tx, rx) = mpsc::channel();
        let mut f = Feed::new(Mixer::new(Some(music), 0.0), rx);
        let mut out = vec![0.0f32; RATE * 2];
        f.fill(&mut out);
        // 1 s played: at 1.5x from there, the song would have started 500 ms earlier
        for (tempo, freq) in [(1.0, 1.5), (1.5, 1.0)] {
            tx.send(Cmd::Speed(-500.0, tempo, freq)).unwrap();
            f.commands();
            let rendered = f.base as usize + f.src.len() / 2;
            let mut next = vec![0.0f32; 2];
            f.mixer.music_vol = 1.0 / gain(MUSIC);
            f.mixer.render(&mut next);
            let want = rendered as f32 * 1.5 - RATE as f32 / 2.0;
            assert!((next[0] - want).abs() < 2.0, "{} {want}", next[0]);
        }
        let mut e = Engine::start(None, 1000.0);
        e.set_speed(1.5, 1.0);
        let t = e.song_time();
        assert!((1000.0..1100.0).contains(&t), "{t}");
        e.set_speed(1.0, 1.0);
        assert!((e.song_time() - t).abs() < 100.0);
    }

    #[test]
    fn paused_feed_is_silent_and_holds_its_place() {
        let music = Arc::new(Music::from_pcm(vec![0.5; 44100 * 2]));
        let (tx, rx) = mpsc::channel();
        let mut f = Feed::new(Mixer::new(Some(music), 0.0), rx);
        f.set_format(44100, 2);
        let mut out = vec![0.0f32; 882];
        f.commands();
        f.fill(&mut out);
        let at = f.at();
        assert!(out.iter().any(|&v| v != 0.0) && at > 0.0);
        tx.send(Cmd::Pause(true)).unwrap();
        f.commands();
        f.fill(&mut out);
        assert!(out.iter().all(|&v| v == 0.0) && f.at() == at);
        tx.send(Cmd::Pause(false)).unwrap();
        f.commands();
        f.fill(&mut out);
        assert!(f.at() > at);
    }

    #[test]
    fn paused_feed_plays_hit_sounds_out() {
        let (tx, rx) = mpsc::channel();
        let mut f = Feed::new(Mixer::new(None, 0.0), rx);
        f.set_format(44100, 2);
        tx.send(Cmd::Pause(true)).unwrap();
        f.commands();
        f.mixer.voices.push(Voice {
            s: Arc::new(Sample {
                l: vec![0.25; 1000],
                r: vec![0.25; 1000],
                native_rate: RATE as u32,
            }),
            pos: 0.0,
            gl: 1.0,
            gr: 1.0,
            rate: 1.0,
        });
        let mut out = vec![0.0f32; 882];
        f.fill(&mut out);
        assert!(out.iter().any(|&v| v != 0.0) && f.at() == 0.0);
        f.fill(&mut out);
        f.fill(&mut out);
        assert!(f.mixer.voices.is_empty());
    }

    #[test]
    fn paused_feed_holds_sample_events() {
        let (tx, rx) = mpsc::channel();
        let mut f = Feed::new(Mixer::new(None, 0.0), rx);
        f.set_format(44100, 2);
        let s = Arc::new(Sample {
            l: vec![0.25; 1000],
            r: vec![0.25; 1000],
            native_rate: RATE as u32,
        });
        tx.send(Cmd::Events(vec![Hit {
            rate: 1.0,
            t: 0.0,
            s,
            vol: 1.0,
            pan: 0.0,
        }]))
        .unwrap();
        tx.send(Cmd::Pause(true)).unwrap();
        f.commands();
        let mut out = vec![0.0f32; 882];
        f.fill(&mut out);
        assert!(
            out.iter().all(|&v| v == 0.0)
                && f.mixer.events.len() == 1
                && f.mixer.events[0].pos == 0.0
        );
        tx.send(Cmd::Pause(false)).unwrap();
        f.commands();
        f.fill(&mut out);
        assert!(out.iter().any(|&v| v != 0.0));
        tx.send(Cmd::StopEvents).unwrap();
        f.commands();
        assert!(f.mixer.events.is_empty());
    }

    #[test]
    fn mixer_plays_music_at_song_time_and_hits_from_next_frame() {
        let music = Arc::new(Music::from_pcm(
            (0..44100 * 2)
                .map(|i| if i % 2 == 0 { 0.5 } else { -0.5 })
                .collect(),
        ));
        // output starts 10 ms before song time 0: first 441 frames silent, then the music
        let mut m = Mixer::new(Some(music), -10.0);
        let hit = Hit {
            rate: 1.0,
            t: 0.0,
            s: Arc::new(Sample {
                l: vec![0.25; 4],
                r: vec![0.25; 4],
                native_rate: RATE as u32,
            }),
            vol: 1.0,
            pan: 0.0,
        };
        m.play(&hit);
        let mut out = vec![0f32; 1000 * 2];
        m.render(&mut out);
        // levels scaled by the default user volumes (effect / music 80 %)
        let (eg, mg) = (gain(EFFECT), gain(MUSIC));
        assert_eq!((out[0], out[1]), (0.25 * eg, 0.25 * eg)); // hit over silence
        assert_eq!(out[440 * 2], 0.0);
        assert_eq!((out[441 * 2], out[441 * 2 + 1]), (0.5 * mg, -0.5 * mg));
        assert_eq!(m.voices.len(), 0);
    }

    #[test]
    fn music_rate_interpolates_and_advances_slower() {
        // left channel ramps 0, 1, 2, ...: at half speed the output steps by 0.5
        let music = Arc::new(Music::from_pcm(
            (0..200).flat_map(|i| [i as f32, 0.0]).collect(),
        ));
        let mut m = Mixer::new(Some(music), 0.0);
        m.rate = 0.5;
        let mut out = vec![0f32; 8 * 2];
        m.render(&mut out);
        let mg = gain(MUSIC);
        assert!(out
            .chunks(2)
            .enumerate()
            .all(|(i, f)| (f[0] - i as f32 * 0.5 * mg).abs() < 1e-5));
        assert_eq!(m.mpos, 4.0);
    }

    #[test]
    fn late_hits_start_inside_the_queue_and_play_on_unbroken() {
        let (_tx, rx) = mpsc::channel();
        let mut f = Feed::new(Mixer::new(None, 0.0), rx);
        // 100 frames handed to the player already; the feed has rendered ahead of what it handed over
        let mut out = vec![0.0f32; 100 * 2];
        f.fill(&mut out);
        let unsent = f.src.len() / 2 - f.pos as usize;
        // a 1000-frame ramp, ring of 4096 frames with frames 30..100 queued and unplayed: the sound starts at frame 30
        let s = Arc::new(Sample {
            l: (0..1000).map(|i| i as f32 / 1000.0).collect(),
            r: vec![0.25; 1000],
            native_rate: RATE as u32,
        });
        let h = Hit {
            t: 0.0,
            s: s.clone(),
            vol: 1.0,
            pan: 0.0,
            rate: 1.0,
        };
        let mut ring = vec![0.0f32; 4096 * 2];
        assert!(f.play_late(&h, &mut ring, 30, 100));
        let eg = gain(EFFECT);
        assert_eq!(ring[29 * 2], 0.0, "before the margin: untouched");
        assert_eq!((ring[30 * 2], ring[31 * 2]), (0.0, 0.001 * eg));
        assert_eq!(ring[99 * 2], 0.069 * eg);
        // then the feed's unsent frames and the mixer: sound frame 70 on, no gap and no repeat
        f.fill(&mut out);
        for (i, o) in out.chunks(2).take(unsent + 10).enumerate() {
            assert!(
                (o[0] - (70 + i) as f32 / 1000.0 * eg).abs() < 1e-6,
                "frame {i}: {}",
                o[0]
            )
        }
        // a ring position past the queued end (the queue shorter than the margin): the sound starts in the feed's frames
        let (_tx2, rx2) = mpsc::channel();
        let mut g = Feed::new(Mixer::new(None, 0.0), rx2);
        assert!(g.play_late(&h, &mut ring, 200, 150));
        // paused: not here
        g.paused = true;
        assert!(!g.play_late(&h, &mut ring, 0, 10));
    }

    #[test]
    fn mixer_waits_for_the_decode() {
        // 1000 frames decoded of a longer song
        let m = Arc::new(Music {
            blocks: RwLock::new(vec![vec![0.5; 2000].into_boxed_slice()]),
            frames: 1000.into(),
            done: false.into(),
            header_ms: 60_000.0,
            native_hz: RATE as u32,
        });
        let mut mx = Mixer::new(Some(m.clone()), 0.0);
        assert!(mx.music_ready(64));
        mx.render(&mut vec![0.0; 900 * 2]);
        assert!(!mx.music_ready(200), "frames 900..1102 aren't decoded");
        m.done.store(true, Ordering::Release);
        assert!(mx.music_ready(200), "a finished decode never waits");
        // before the song's start nothing needs decoding
        let early = Mixer::new(
            Some(Arc::new(Music {
                blocks: RwLock::default(),
                frames: 0.into(),
                done: false.into(),
                header_ms: 1.0,
                native_hz: RATE as u32,
            })),
            -1000.0,
        );
        assert!(early.music_ready(441));
        // the tempo stream (DT) reads ahead of its output: it waits until that much is decoded
        let dt = Mixer::with_speed(Some(m), 0.0, 1.5, 1.0);
        let need = dt.stretch.as_ref().unwrap().source_needed(64.0);
        assert!(need > 64 && need < 20_000, "{need}");
    }

    #[test]
    fn music_reads_across_blocks() {
        let m = Music::from_pcm((0..BLOCK as i32 + 10).map(|i| i as f32).collect());
        let mut out = [9.0; 6];
        m.read(BLOCK as i64 / 2 - 1, &mut out); // last frame of block 0, first of block 1, then past the end
        assert_eq!(
            out,
            [
                (BLOCK - 2) as f32,
                (BLOCK - 1) as f32,
                BLOCK as f32,
                BLOCK as f32 + 1.0,
                BLOCK as f32 + 2.0,
                BLOCK as f32 + 3.0
            ]
        );
        m.read(-1, &mut out);
        assert_eq!(&out[..4], &[0.0, 0.0, 0.0, 1.0]);
        m.read(BLOCK as i64 / 2 + 5, &mut out);
        assert_eq!(out, [0.0; 6]);
    }

    #[test]
    fn loud_mix_is_not_clipped() {
        // music at 1.8 (two loud sounds' sum): BASS's float output passes it on, the system clips after its volume
        let mut m = Mixer::new(Some(Arc::new(Music::from_pcm(vec![1.8; 8]))), 0.0);
        m.music_vol = 1.0 / gain(MUSIC);
        let mut f = Feed::new(m, mpsc::channel().1);
        let mut out = vec![0.0f32; 4];
        f.fill(&mut out);
        assert!(out.iter().all(|v| (v - 1.8).abs() < 1e-5), "{out:?}");
    }

    #[test]
    fn feed_resamples_to_device_rate_and_channels() {
        // music ramp at 44.1 kHz: frame k has value k/8 (left) / -k/8 (right); gain undone so samples pass through unscaled
        let music = Arc::new(Music::from_pcm(
            (0..16)
                .map(|i| {
                    if i % 2 == 0 {
                        (i / 2) as f32 / 8.0
                    } else {
                        -((i / 2) as f32) / 8.0
                    }
                })
                .collect(),
        ));
        let mut m = Mixer::new(Some(music), 0.0);
        m.music_vol = 1.0 / gain(MUSIC);
        let (_tx, rx) = mpsc::channel();
        // 88.2 kHz, 3 channels: every other frame interpolated halfway, the extra channel silent
        let mut f = Feed::new(m, rx);
        f.set_format((RATE * 2) as u32, 3);
        let mut out = vec![9.0f32; 4 * 3];
        f.fill(&mut out);
        let got: Vec<f32> = out.iter().map(|v| (v * 16.0).round() + 0.0).collect();
        assert_eq!(
            got,
            [0.0, 0.0, 0.0, 1.0, -1.0, 0.0, 2.0, -2.0, 0.0, 3.0, -3.0, 0.0]
        );
        assert_eq!(f.at(), 2.0);
        // consumed frames are dropped and the position carries over
        f.fill(&mut out);
        assert_eq!((f.at(), (out[0] * 8.0).round()), (4.0, 2.0));
    }

    #[test]
    fn loops_start_stop_with_keys() {
        let s = Arc::new(Sample {
            l: vec![1.0, 0.0],
            r: vec![1.0, 0.0],
            native_rate: RATE as u32,
        });
        let mut m = Mixer::new(None, 0.0);
        m.set_loops(vec![LoopSpec {
            key: (3, 0),
            s: s.clone(),
            vol: 0.5,
            rate: 1.0,
            pan: 0.0,
        }]);
        let mut out = vec![0f32; 4 * 2];
        m.render(&mut out);
        assert_eq!(
            &out[..4],
            &[0.5 * gain(EFFECT), 0.5 * gain(EFFECT), 0.0, 0.0]
        );
        m.set_loops(vec![]);
        m.render(&mut out);
        assert!(out.iter().all(|v| *v == 0.0));
        // a loop panned right keeps the right channel and drops the left by the pan; the pan follows each new spec
        m.set_loops(vec![LoopSpec {
            key: (3, 0),
            s: s.clone(),
            vol: 1.0,
            rate: 1.0,
            pan: 0.25,
        }]);
        m.render(&mut out);
        assert_eq!(&out[..2], &[0.75 * gain(EFFECT), gain(EFFECT)]);
        m.set_loops(vec![LoopSpec {
            key: (3, 0),
            s,
            vol: 1.0,
            rate: 1.0,
            pan: -0.5,
        }]);
        m.render(&mut out);
        assert_eq!(&out[..2], &[gain(EFFECT), 0.5 * gain(EFFECT)]);
    }
}
