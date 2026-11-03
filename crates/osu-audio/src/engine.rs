//! Real-time output: a mixer thread streams 44.1 kHz stereo f32 to `pw-cat` (or `paplay` / `aplay`), paced by the wall clock.
//! The game clock is derived from the same wall clock minus the assumed output latency (`OSU_AUDIO_LATENCY` ms, default 100), so what is seen matches what is heard.
//! shortcut: no access to the device's real playback position (no cpal: alsa headers are not installed), so a constant latency is assumed.
use crate::{gain, Hit, LoopSpec, Sample, EFFECT, MUSIC, RATE};
use std::{collections::HashMap, io::Write, process::{Child, Command, Stdio}, sync::{mpsc, Arc}, thread, time::{Duration, Instant}};

const CHUNK: usize = 256;
const PRE_MS: f64 = 500.0;
const LEAD_MS: f64 = 25.0;

struct Voice { s: Arc<Sample>, pos: usize, gl: f32, gr: f32 }
struct LoopVoice { s: Arc<Sample>, vol: f32, rate: f32, phase: f64 }

/// Sums the music and the active hit sounds / loops into interleaved stereo.
pub struct Mixer {
    music: Option<Arc<Vec<f32>>>,
    pub music_vol: f32,
    /// song time (ms) of the first output frame
    song_ms0: f64,
    frame: u64,
    voices: Vec<Voice>,
    loops: HashMap<(usize, u8), LoopVoice>,
}

impl Mixer {
    pub fn new(music: Option<Arc<Vec<f32>>>, song_ms0: f64) -> Self { Self { music, music_vol: 1.0, song_ms0, frame: 0, voices: vec![], loops: HashMap::new() } }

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
            for i in 0..n {
                let idx = ((self.song_ms0 + (self.frame + i as u64) as f64 * 1000.0 / RATE as f64) * RATE as f64 / 1000.0).floor();
                if idx >= 0.0 && (idx as usize) * 2 + 1 < m.len() { out[i * 2] = m[idx as usize * 2] * mg; out[i * 2 + 1] = m[idx as usize * 2 + 1] * mg }
            }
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
    join: Option<thread::JoinHandle<()>>,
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
    pub fn start(music: Option<Arc<Vec<f32>>>, song_start: f64) -> Self {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let t0 = Instant::now();
        let latency_ms = std::env::var("OSU_AUDIO_LATENCY").ok().and_then(|v| v.parse().ok()).unwrap_or(100.0);
        let join = thread::spawn(move || {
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
        Self { tx, t0, song_start, latency_ms, join: Some(join) }
    }

    /// Song time (ms) matching what is audible right now (can be below the start time during the initial silence).
    pub fn song_time(&self) -> f64 { self.song_start + self.t0.elapsed().as_secs_f64() * 1000.0 - PRE_MS - self.latency_ms }

    pub fn hits(&self, h: Vec<Hit>) { if !h.is_empty() { let _ = self.tx.send(Cmd::Hits(h)); } }
    pub fn loops(&self, l: Vec<LoopSpec>) { let _ = self.tx.send(Cmd::Loops(l)); }
    /// Music gain 0..1 (hit sounds keep theirs).
    pub fn music_volume(&self, v: f32) { let _ = self.tx.send(Cmd::MusicVolume(v)); }
    /// Silence the music (failing).
    pub fn drop_music(&self) { let _ = self.tx.send(Cmd::DropMusic); }
    pub fn stop(&mut self) { let _ = self.tx.send(Cmd::Stop); if let Some(j) = self.join.take() { let _ = j.join(); } }
}

impl Drop for Engine { fn drop(&mut self) { self.stop() } }

/// Whole file as 44.1 kHz stereo f32 via ffmpeg.
pub fn decode_music(path: &std::path::Path) -> Option<Arc<Vec<f32>>> {
    let out = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path).args(["-f", "f32le", "-ar", "44100", "-ac", "2", "pipe:1"]).stderr(Stdio::null()).output().ok()?;
    let v: Vec<f32> = out.stdout.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    (!v.is_empty()).then(|| Arc::new(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixer_plays_music_at_song_time_and_hits_from_next_frame() {
        let music = Arc::new((0..44100 * 2).map(|i| if i % 2 == 0 { 0.5 } else { -0.5 }).collect::<Vec<f32>>());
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
