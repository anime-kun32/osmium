//! Beatmap video decoding, the one thing that needs FFmpeg installed (without it maps play without their video). Stable decodes with its own ffmpeg wrapper and re-seeks when the decoder
//! drifts more than 250 ms × playback rate from the song. Here an `ffmpeg` child pipes raw RGBA frames
//! from a seek point; a thread keeps a few decoded frames ahead and a seek respawns the child. Like stable's texture, the last frame
//! stays on screen until a seek's first frame arrives, and the first frame is decoded at load (stable's decoder runs from the start).
use osm_assets::Image;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{mpsc, Arc};

pub struct Video {
    path: PathBuf, pub w: u32, pub h: u32, fps: f64, /// ms
    pub duration: f64,
    /// song playback rate (1.5 DT, 0.75 HT): the drift allowed before a re-seek scales with it
    pub rate: f64,
    /// decoder, its frames, ms of its first frame, frames taken
    dec: Option<(Child, mpsc::Receiver<Arc<Image>>, f64, u64)>,
    /// the decoder's current frame and its video time
    cur: Option<(f64, Arc<Image>)>,
    /// the frame on screen: the last one decoded, kept across seeks
    shown: Option<Arc<Image>>,
}

/// Width / height / frame rate / duration (ms) of the first video stream, via `ffprobe`.
fn probe(path: &Path) -> Option<(u32, u32, f64, f64)> {
    let out = osm_assets::command("ffprobe").args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height,avg_frame_rate:format=duration", "-of", "default=nw=1"])
        .arg(path).stderr(Stdio::null()).output();
    static WARNED: std::sync::Once = std::sync::Once::new();
    if out.is_err() { WARNED.call_once(|| eprintln!("osmium: FFmpeg not found, so beatmap videos are off (install it to see them)")) }
    let out = out.ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    let get = |k: &str| s.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('='));
    let rate = |v: &str| match v.split_once('/') { Some((a, b)) => a.parse::<f64>().ok()? / b.parse::<f64>().ok().filter(|b| *b > 0.0)?, None => v.parse().ok()? }.into();
    let fps: Option<f64> = rate(get("avg_frame_rate")?);
    Some((get("width")?.parse().ok()?, get("height")?.parse().ok()?, fps.filter(|f| *f > 0.0)?, get("duration")?.parse::<f64>().ok()? * 1000.0))
}

impl Video {
    pub fn open(path: &Path) -> Option<Self> {
        let (w, h, fps, duration) = probe(path)?;
        Some(Self { path: path.to_path_buf(), w, h, fps, duration, rate: 1.0, dec: None, cur: None, shown: None })
    }

    fn spawn(&mut self, at_ms: f64) {
        if let Some((mut c, ..)) = self.dec.take() { let _ = c.kill(); let _ = c.wait(); }
        let Ok(mut child) = osm_assets::command("ffmpeg").args(["-v", "error", "-nostdin", "-ss", &format!("{:.3}", at_ms.max(0.0) / 1000.0), "-i"]).arg(&self.path)
            .args(["-an", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { return };
        let mut out = child.stdout.take().unwrap();
        let (w, h) = (self.w, self.h);
        // a few frames ahead; the reader blocks (and so does ffmpeg) until they are shown
        let (tx, rx) = mpsc::sync_channel(3);
        std::thread::spawn(move || loop {
            let mut buf = vec![0u8; (w * h * 4) as usize];
            if out.read_exact(&mut buf).is_err() || tx.send(Arc::new(Image { w, h, rgba: buf })).is_err() { break }
        });
        self.dec = Some((child, rx, at_ms.max(0.0), 0));
        self.cur = None;
    }

    /// The frame for video time `ms` (song time − the event's start), `None` until the first one is decoded. Seeks (respawns the
    /// decoder) when it is more than 250 ms × rate behind, or the shown frame is more than that ahead (the song went back).
    pub fn frame(&mut self, ms: f64) -> Option<Arc<Image>> {
        let ms = ms.clamp(0.0, self.duration);
        let step = 1000.0 / self.fps;
        let next = |d: &(Child, mpsc::Receiver<Arc<Image>>, f64, u64)| d.2 + d.3 as f64 * step;
        let drift = 250.0 * self.rate;
        if self.dec.as_ref().map_or(true, |d| next(d) < ms - drift) || self.cur.as_ref().is_some_and(|c| c.0 > ms + drift) { self.spawn(ms) }
        let d = self.dec.as_mut()?;
        while self.cur.is_none() || next(d) <= ms {
            let Ok(img) = d.1.try_recv() else { break };
            self.cur = Some((next(d), img));
            d.3 += 1;
        }
        if let Some(c) = &self.cur { self.shown = Some(c.1.clone()) }
        self.shown.clone()
    }

    /// Decodes the first frame now (waiting up to `wait_ms`), so a jump into the video (an intro skip) has a frame to show while the
    /// decoder seeks.
    pub fn prime(&mut self, wait_ms: u64) {
        self.spawn(0.0);
        let Some(d) = self.dec.as_mut() else { return };
        if let Ok(img) = d.1.recv_timeout(std::time::Duration::from_millis(wait_ms)) {
            self.cur = Some((d.2, img.clone()));
            d.3 += 1;
            self.shown = Some(img);
        }
    }
}

impl Drop for Video {
    fn drop(&mut self) { if let Some((mut c, ..)) = self.dec.take() { let _ = c.kill(); let _ = c.wait(); } }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_jump_keeps_a_frame_on_screen_while_seeking() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)/Songs/1388906 Raphlesia & BilliumMoto - My Love");
        let Some(p) = std::fs::read_dir(&dir).ok().and_then(|r| r.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "mp4"))) else { return eprintln!("skip: no video") };
        let Some(mut v) = super::Video::open(&p) else { return eprintln!("skip: no ffprobe") };
        v.prime(5000);
        // a skip 60 s in: the decoder respawns there, the first frame stays up meanwhile
        assert!(v.frame(60000.0).is_some());
    }
}
