//! Real-time output: a mixer thread streams 44.1 kHz stereo f32 to `pw-cat` (or `paplay` / `aplay`), paced by the wall clock.
//! The game clock is derived from the same wall clock minus the assumed output latency (`OSU_AUDIO_LATENCY` ms, default 100), so what is seen matches what is heard.
//! shortcut: no access to the device's real playback position (no cpal: alsa headers are not installed), so a constant latency is assumed.
use crate::{gain, Hit, LoopSpec, Sample, EFFECT, MUSIC, RATE};
use std::{collections::HashMap, io::{BufRead, Read, Write}, path::Path, process::{Child, Command, Stdio}, sync::{atomic::{AtomicBool, AtomicUsize, Ordering}, mpsc, Arc, RwLock, Weak}, thread, time::{Duration, Instant}};

const CHUNK: usize = 256;
const PRE_MS: f64 = 500.0;
const LEAD_MS: f64 = 25.0;

struct Voice { s: Arc<Sample>, pos: usize, gl: f32, gr: f32 }
struct LoopVoice { s: Arc<Sample>, vol: f32, rate: f32, phase: f64 }

/// Sums the music and the active hit sounds / loops into interleaved stereo.
pub struct Mixer {
    music: Option<Arc<Music>>,
    pub music_vol: f32,
    /// song time (ms) of the first output frame
    song_ms0: f64,
    frame: u64,
    voices: Vec<Voice>,
    loops: HashMap<(usize, u8), LoopVoice>,
}

impl Mixer {
    pub fn new(music: Option<Arc<Music>>, song_ms0: f64) -> Self { Self { music, music_vol: 1.0, song_ms0, frame: 0, voices: vec![], loops: HashMap::new() } }

    /// Starts at the next rendered frame.
    pub fn play(&mut self, h: &Hit) {
        let (gl, gr) = (h.vol * if h.pan > 0.0 { 1.0 - h.pan } else { 1.0 }, h.vol * if h.pan < 0.0 { 1.0 + h.pan } else { 1.0 });
        self.voices.push(Voice { s: h.s.clone(), pos: 0, gl, gr });
    }

    /// Replace the wanted loop set: new keys start from the beginning, missing keys stop, kept keys follow the new rate/volume.
    pub fn set_loops(&mut self, specs: Vec<LoopSpec>) {
        self.loops.retain(|k, _| specs.iter().any(|s| s.key == *k));
        for s in specs {
            let e = self.loops.entry(s.key).or_insert_with(|| LoopVoice { s: s.s.clone(), vol: s.vol, rate: s.rate, phase: 0.0 });
            e.vol = s.vol;
            e.rate = s.rate;
        }
    }

    pub fn render(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        let n = out.len() / 2;
        let (mg, eg) = (self.music_vol * gain(MUSIC), gain(EFFECT));
        if let Some(m) = &self.music {
            m.read((self.song_ms0 * RATE as f64 / 1000.0).floor() as i64 + self.frame as i64, out);
            out.iter_mut().for_each(|v| *v *= mg);
        }
        for v in &mut self.voices {
            let k = (v.s.l.len() - v.pos).min(n);
            for i in 0..k { out[i * 2] += v.s.l[v.pos + i] * v.gl * eg; out[i * 2 + 1] += v.s.r[v.pos + i] * v.gr * eg }
            v.pos += k;
        }
        self.voices.retain(|v| v.pos < v.s.l.len());
        for l in self.loops.values_mut() {
            let len = l.s.l.len();
            if len == 0 { continue }
            for i in 0..n {
                let (a, f) = (l.phase as usize % len, (l.phase - l.phase.floor()) as f32);
                let b = (a + 1) % len;
                out[i * 2] += (l.s.l[a] * (1.0 - f) + l.s.l[b] * f) * l.vol * eg;
                out[i * 2 + 1] += (l.s.r[a] * (1.0 - f) + l.s.r[b] * f) * l.vol * eg;
                l.phase += l.rate as f64;
            }
        }
        self.frame += n as u64;
    }
}

enum Cmd { Hits(Vec<Hit>), Loops(Vec<LoopSpec>), DropMusic, MusicVolume(f32), Stop }

pub struct Engine {
    tx: mpsc::Sender<Cmd>,
    t0: Instant,
    song_start: f64,
    latency_ms: f64,
}

fn spawn_sink() -> Option<Child> {
    let cands: [(&str, &[&str]); 3] = [
        ("pw-cat", &["-p", "-a", "--rate", "44100", "--channels", "2", "--format", "f32", "--latency", "30ms", "-"]),
        ("paplay", &["--raw", "--format=float32le", "--rate=44100", "--channels=2", "--latency-msec=30"]),
        ("aplay", &["-q", "-t", "raw", "-f", "FLOAT_LE", "-r", "44100", "-c", "2", "-B", "40000"]),
    ];
    cands.iter().find_map(|(c, a)| Command::new(c).args(*a).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok())
}

impl Engine {
    /// `song_start`: song time (ms) the game begins at (may be negative: silence until the music's 0). Returns once the stream is running.
    pub fn start(music: Option<Arc<Music>>, song_start: f64) -> Self {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let t0 = Instant::now();
        let latency_ms = std::env::var("OSU_AUDIO_LATENCY").ok().and_then(|v| v.parse().ok()).unwrap_or(100.0);
        thread::spawn(move || {
            let mut child = spawn_sink();
            let mut sink = child.as_mut().and_then(|c| c.stdin.take());
            let mut mixer = Mixer::new(music, song_start - PRE_MS);
            let (mut produced, mut buf) = (0u64, vec![0f32; CHUNK * 2]);
            'run: loop {
                let target = ((t0.elapsed().as_secs_f64() * 1000.0 + LEAD_MS) * RATE as f64 / 1000.0) as u64;
                while produced + CHUNK as u64 <= target {
                    while let Ok(c) = rx.try_recv() {
                        match c { Cmd::Hits(h) => h.iter().for_each(|h| mixer.play(h)), Cmd::Loops(l) => mixer.set_loops(l), Cmd::DropMusic => mixer.music = None, Cmd::MusicVolume(v) => mixer.music_vol = v, Cmd::Stop => break 'run }
                    }
                    mixer.render(&mut buf);
                    produced += CHUNK as u64;
                    if let Some(w) = sink.as_mut() {
                        let bytes: Vec<u8> = buf.iter().flat_map(|v| v.clamp(-1.0, 1.0).to_le_bytes()).collect();
                        if w.write_all(&bytes).is_err() { sink = None }
                    }
                }
                thread::sleep(Duration::from_millis(1));
                while let Ok(c) = rx.try_recv() {
                    match c { Cmd::Hits(h) => h.iter().for_each(|h| mixer.play(h)), Cmd::Loops(l) => mixer.set_loops(l), Cmd::DropMusic => mixer.music = None, Cmd::MusicVolume(v) => mixer.music_vol = v, Cmd::Stop => break 'run }
                }
            }
            drop(sink);
            if let Some(mut c) = child { let _ = c.wait(); }
        });
        Self { tx, t0, song_start, latency_ms }
    }

    /// Song time (ms) matching what is audible right now (can be below the start time during the initial silence).
    pub fn song_time(&self) -> f64 { self.song_start + self.t0.elapsed().as_secs_f64() * 1000.0 - PRE_MS - self.latency_ms }

    pub fn hits(&self, h: Vec<Hit>) { if !h.is_empty() { let _ = self.tx.send(Cmd::Hits(h)); } }
    pub fn loops(&self, l: Vec<LoopSpec>) { let _ = self.tx.send(Cmd::Loops(l)); }
    /// Music gain 0..1 (hit sounds keep theirs).
    pub fn music_volume(&self, v: f32) { let _ = self.tx.send(Cmd::MusicVolume(v)); }
    /// Silence the music (failing).
    pub fn drop_music(&self) { let _ = self.tx.send(Cmd::DropMusic); }
    /// Silences the engine at once. Does not wait for the mixer thread: it then waits for the output process to drain and exit (~50 ms),
    /// which stalled song select on every preview change.
    pub fn stop(&mut self) { let _ = self.tx.send(Cmd::Stop); }
}

impl Drop for Engine { fn drop(&mut self) { self.stop() } }

/// floats per `Music` block (~0.74 s)
const BLOCK: usize = 1 << 16;

/// A song decoded while it plays, like stable's BASS stream (`BASS_StreamCreateFileUser`, DECODE | PRESCAN): ffmpeg's
/// 44.1 kHz stereo f32 output is appended in fixed blocks by a reader thread (pushing a block never copies the decoded audio, so the
/// mixer never waits on a long lock). Decoding runs far faster than playback, so the 500 ms pre-roll covers a start at PreviewTime.
pub struct Music { blocks: RwLock<Vec<Box<[f32]>>>, /// stereo frames decoded so far
    frames: AtomicUsize, done: AtomicBool, /// length from ffmpeg's `Duration:` header, used until the decode is done
    header_ms: f64 }

impl Music {
    pub fn from_pcm(pcm: Vec<f32>) -> Self {
        let frames = pcm.len() / 2;
        Self { blocks: RwLock::new(pcm.chunks(BLOCK).map(Box::from).collect()), frames: frames.into(), done: true.into(), header_ms: 0.0 }
    }

    /// Starts decoding `path`; returns once ffmpeg's header gave the length. Without one (unreadable file, odd format) it decodes the
    /// whole file first. `None`: nothing decodable. The decode stops when the `Music` is dropped.
    pub fn open(path: &Path) -> Option<Arc<Self>> {
        let mut child = Command::new("ffmpeg").args(["-hide_banner", "-nostats", "-i"]).arg(path).args(["-f", "f32le", "-ar", "44100", "-ac", "2", "pipe:1"])
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().ok()?;
        let (mut out, err) = (child.stdout.take()?, child.stderr.take()?);
        // stderr is drained to its end so ffmpeg never blocks on it
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || for line in std::io::BufReader::new(err).lines().map_while(Result::ok) {
            if let Some(ms) = line.trim().strip_prefix("Duration: ").and_then(parse_duration) { let _ = tx.send(ms); }
        });
        let Ok(header_ms) = rx.recv() else {
            let mut b = vec![];
            let _ = out.read_to_end(&mut b);
            let _ = child.wait();
            let v: Vec<f32> = b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            return (!v.is_empty()).then(|| Arc::new(Self::from_pcm(v)));
        };
        let m = Arc::new(Self { blocks: RwLock::default(), frames: 0.into(), done: false.into(), header_ms });
        let weak: Weak<Self> = Arc::downgrade(&m);
        thread::spawn(move || {
            let mut buf = vec![0u8; BLOCK * 4];
            loop {
                let mut n = 0;
                while n < buf.len() { match out.read(&mut buf[n..]) { Ok(0) | Err(_) => break, Ok(k) => n += k } }
                let Some(m) = weak.upgrade() else { let _ = child.kill(); break };
                let block: Box<[f32]> = buf[..n - n % 4].chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
                let k = block.len() / 2;
                if k > 0 { m.blocks.write().unwrap().push(block); m.frames.fetch_add(k, Ordering::Release); }
                if n < buf.len() { m.done.store(true, Ordering::Release); break }
            }
            let _ = child.wait();
        });
        Some(m)
    }

    /// Length (ms): exact once decoded, the header's until then.
    pub fn len_ms(&self) -> f64 {
        let f = self.frames.load(Ordering::Acquire) as f64 * 1000.0 / RATE as f64;
        if self.done.load(Ordering::Acquire) { f } else { self.header_ms.max(f) }
    }

    /// Interleaved stereo of the frames from `first` on into `out`: silence before 0 and past what is decoded.
    pub fn read(&self, first: i64, out: &mut [f32]) {
        let b = self.blocks.read().unwrap();
        for (i, o) in out.chunks_exact_mut(2).enumerate() {
            let f = first + i as i64;
            let at = (f >= 0).then(|| f as usize * 2).and_then(|x| b.get(x / BLOCK).and_then(|bl| bl.get(x % BLOCK..x % BLOCK + 2)));
            o.copy_from_slice(at.unwrap_or(&[0.0, 0.0]));
        }
    }
}

/// "00:02:31.12, start: …" → ms
fn parse_duration(s: &str) -> Option<f64> {
    let mut p = s.split(',').next()?.split(':');
    let (h, m, sec): (f64, f64, f64) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    Some(((h * 60.0 + m) * 60.0 + sec) * 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixer_plays_music_at_song_time_and_hits_from_next_frame() {
        let music = Arc::new(Music::from_pcm((0..44100 * 2).map(|i| if i % 2 == 0 { 0.5 } else { -0.5 }).collect()));
        // output starts 10 ms before song time 0: first 441 frames silent, then the music
        let mut m = Mixer::new(Some(music), -10.0);
        let hit = Hit { t: 0.0, s: Arc::new(Sample { l: vec![0.25; 4], r: vec![0.25; 4], native_rate: RATE as u32 }), vol: 1.0, pan: 0.0 };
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
    fn music_reads_across_blocks_and_parses_header() {
        let m = Music::from_pcm((0..BLOCK as i32 + 10).map(|i| i as f32).collect());
        let mut out = [9.0; 6];
        m.read(BLOCK as i64 / 2 - 1, &mut out); // last frame of block 0, first of block 1, then past the end
        assert_eq!(out, [(BLOCK - 2) as f32, (BLOCK - 1) as f32, BLOCK as f32, BLOCK as f32 + 1.0, BLOCK as f32 + 2.0, BLOCK as f32 + 3.0]);
        m.read(-1, &mut out);
        assert_eq!(&out[..4], &[0.0, 0.0, 0.0, 1.0]);
        m.read(BLOCK as i64 / 2 + 5, &mut out);
        assert_eq!(out, [0.0; 6]);
        assert_eq!(parse_duration("00:02:31.12, start: 0.025057, bitrate: 192 kb/s"), Some(151120.0));
    }

    #[test]
    fn loops_start_stop_with_keys() {
        let s = Arc::new(Sample { l: vec![1.0, 0.0], r: vec![1.0, 0.0], native_rate: RATE as u32 });
        let mut m = Mixer::new(None, 0.0);
        m.set_loops(vec![LoopSpec { key: (3, 0), s: s.clone(), vol: 0.5, rate: 1.0 }]);
        let mut out = vec![0f32; 4 * 2];
        m.render(&mut out);
        assert_eq!(&out[..4], &[0.5 * gain(EFFECT), 0.5 * gain(EFFECT), 0.0, 0.0]);
        m.set_loops(vec![]);
        m.render(&mut out);
        assert!(out.iter().all(|v| *v == 0.0));
    }
}
