//! Beatmap video decoding through FFmpeg when it is installed, else (and in the browser and Wii U builds) the built-in MP4 / H.264
//! decoder (`video_mp4`; other formats then play without their video). Stable decodes with its own ffmpeg wrapper and re-seeks when the decoder
//! drifts more than 250 ms × playback rate from the song. Here an `ffmpeg` child (one thread, so it never competes with the game for
//! cores) pipes raw YUV 4:2:0 frames from a seek point; the GPU converts them to RGB with stable's formula (`yuv_to_rgb`), so the pipe and the
//! upload carry 1.5 bytes per pixel instead of 4; a thread keeps a few decoded frames ahead and a seek respawns the child. Like stable's texture, the last frame
//! stays on screen until a seek's first frame arrives, and the first frame is decoded at load (stable's decoder runs from the start).
use osm_assets::Image;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{atomic::AtomicBool, mpsc, Arc};

/// A decoded frame as ffmpeg pipes it: 8-bit YUV 4:2:0, the Y plane then the U and V planes at half size (rounded up).
pub struct Frame {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

impl Frame {
    pub fn chroma_size(w: u32, h: u32) -> (u32, u32) {
        (w.div_ceil(2), h.div_ceil(2))
    }
    pub fn len(w: u32, h: u32) -> usize {
        let (cw, ch) = Self::chroma_size(w, h);
        (w * h + 2 * cw * ch) as usize
    }
    pub fn planes(&self) -> [&[u8]; 3] {
        let (y, c) = ((self.w * self.h) as usize, {
            let (cw, ch) = Self::chroma_size(self.w, self.h);
            (cw * ch) as usize
        });
        [
            &self.data[..y],
            &self.data[y..y + c],
            &self.data[y + c..y + 2 * c],
        ]
    }
    /// The frame as stable's texture holds it (CPU renderer; the GPU does the same conversion in a shader).
    pub fn to_rgba(&self) -> Image {
        let [py, pu, pv] = self.planes();
        let cw = Self::chroma_size(self.w, self.h).0 as usize;
        let (w, h) = (self.w as usize, self.h as usize);
        let rgba = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                let c = y / 2 * cw + x / 2;
                let [r, g, b] = yuv_to_rgb(py[y * w + x], pu[c], pv[c]);
                [r, g, b, 255]
            })
            .collect();
        Image {
            w: self.w,
            h: self.h,
            rgba,
        }
    }
}

/// 10-bit fixed-point factors of `yuv_to_rgb`: Y, Cr→R, Cb→G, Cr→G, Cb→B.
pub const YUV_FIX: [i32; 5] = {
    const fn fix(x: f64) -> i32 {
        (x * 1024.0 + 0.5) as i32
    }
    [
        fix(255.0 / 219.0),
        fix(1.402 * 255.0 / 224.0),
        fix(0.34414 * 255.0 / 224.0),
        fix(0.71414 * 255.0 / 224.0),
        fix(1.772 * 255.0 / 224.0),
    ]
};

/// Stable's YUV -> RGB: its decoder converts each frame to RGB32 with ffmpeg's old `img_convert`, BT.601 studio range (Y 16-235,
/// chroma 16-240) in 10-bit fixed point with one chroma sample per 2x2 block, whatever range or matrix the video declares.
pub fn yuv_to_rgb(y: u8, u: u8, v: u8) -> [u8; 3] {
    let [ky, kr, kgu, kgv, kb] = YUV_FIX;
    let (cb, cr, y) = (u as i32 - 128, v as i32 - 128, (y as i32 - 16) * ky);
    [kr * cr, -kgu * cb - kgv * cr, kb * cb].map(|a| ((y + a + 512) >> 10).clamp(0, 255) as u8)
}

/// What decodes: an `ffmpeg` child, or the built-in decoder's thread (told to stop through the flag). Dropping it stops it.
enum Decoder {
    Ffmpeg(Child),
    Builtin(Arc<AtomicBool>),
}

impl Drop for Decoder {
    fn drop(&mut self) {
        match self {
            Decoder::Ffmpeg(c) => {
                let _ = c.kill();
                let _ = c.wait();
            }
            Decoder::Builtin(stop) => stop.store(true, std::sync::atomic::Ordering::Relaxed),
        }
    }
}

pub struct Video {
    path: PathBuf,
    pub w: u32,
    pub h: u32,
    fps: f64,
    /// ms
    pub duration: f64,
    /// FFmpeg isn't installed: the built-in decoder
    builtin: bool,
    /// song playback rate (1.5 DT, 0.75 HT): the drift allowed before a re-seek scales with it
    pub rate: f64,
    /// decoder, its frames, ms of its first frame, frames taken
    dec: Option<(Decoder, mpsc::Receiver<Arc<Frame>>, f64, u64)>,
    /// the decoder's current frame and its video time
    cur: Option<(f64, Arc<Frame>)>,
    /// the frame on screen: the last one decoded, kept across seeks
    shown: Option<Arc<Frame>>,
    /// wait for the decoder instead of showing the last frame it had ready (offline renders)
    pub wait: bool,
}

/// Width / height / frame rate / duration (ms) of the first video stream, via `ffprobe`; Err when it can't be run (no FFmpeg).
fn probe(path: &Path) -> Result<Option<(u32, u32, f64, f64)>, ()> {
    let out = osm_assets::command("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,avg_frame_rate:format=duration",
            "-of",
            "default=nw=1",
        ])
        .arg(path)
        .stderr(Stdio::null())
        .output();
    static WARNED: std::sync::Once = std::sync::Once::new();
    if out.is_err() {
        WARNED.call_once(|| eprintln!("osmium: FFmpeg not found: beatmap videos play through the built-in decoder, MP4 (H.264) only"))
    }
    let out = out.map_err(drop)?;
    Ok(probe_output(&out.stdout))
}

fn probe_output(stdout: &[u8]) -> Option<(u32, u32, f64, f64)> {
    let s = String::from_utf8_lossy(stdout);
    let get = |k: &str| s.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('='));
    let rate = |v: &str| {
        match v.split_once('/') {
            Some((a, b)) => a.parse::<f64>().ok()? / b.parse::<f64>().ok().filter(|b| *b > 0.0)?,
            None => v.parse().ok()?,
        }
        .into()
    };
    let fps: Option<f64> = rate(get("avg_frame_rate")?);
    Some((
        get("width")?.parse().ok()?,
        get("height")?.parse().ok()?,
        fps.filter(|f| *f > 0.0)?,
        get("duration")?.parse::<f64>().ok()? * 1000.0,
    ))
}

impl Video {
    pub fn open(path: &Path) -> Option<Self> {
        let (builtin, (w, h, fps, duration)) = match probe(path) {
            Ok(p) => (false, p?),
            Err(()) => (true, crate::video_mp4::probe(path)?),
        };
        Some(Self {
            path: path.to_path_buf(),
            w,
            h,
            fps,
            duration,
            builtin,
            rate: 1.0,
            dec: None,
            cur: None,
            shown: None,
            wait: false,
        })
    }

    fn spawn(&mut self, at_ms: f64) {
        self.dec = None;
        // a few frames ahead; the decoder blocks until they are shown
        let (tx, rx) = mpsc::sync_channel(3);
        if self.builtin {
            let (stop, path) = (Arc::new(AtomicBool::new(false)), self.path.clone());
            let flag = stop.clone();
            std::thread::spawn(move || crate::video_mp4::run(&path, at_ms, tx, flag));
            self.dec = Some((Decoder::Builtin(stop), rx, at_ms.max(0.0), 0));
            self.cur = None;
            return;
        }
        // shortcut: non-4:2:0 sources go through ffmpeg's scaler to 4:2:0 first (stable converts them straight to RGB), and full-range
        // ones are squeezed to studio range by it; real map videos are 4:2:0 studio range
        let Ok(mut child) = osm_assets::command("ffmpeg")
            .args([
                "-v",
                "error",
                "-nostdin",
                "-threads",
                "1",
                "-filter_threads",
                "1",
                "-ss",
                &format!("{:.3}", at_ms.max(0.0) / 1000.0),
                "-i",
            ])
            .arg(&self.path)
            .args(["-an", "-f", "rawvideo", "-pix_fmt", "yuv420p", "pipe:1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };
        let mut out = child.stdout.take().unwrap();
        let (w, h) = (self.w, self.h);
        std::thread::spawn(move || loop {
            let mut data = vec![0u8; Frame::len(w, h)];
            if out.read_exact(&mut data).is_err()
                || tx.send(Arc::new(Frame { w, h, data })).is_err()
            {
                break;
            }
        });
        self.dec = Some((Decoder::Ffmpeg(child), rx, at_ms.max(0.0), 0));
        self.cur = None;
    }

    /// The frame for video time `ms` (song time − the event's start), `None` until the first one is decoded. Seeks (respawns the
    /// decoder) when it is more than 250 ms × rate behind, or the shown frame is more than that ahead (the song went back).
    pub fn frame(&mut self, ms: f64) -> Option<Arc<Frame>> {
        let ms = ms.clamp(0.0, self.duration);
        let step = 1000.0 / self.fps;
        let next = |d: &(Decoder, mpsc::Receiver<Arc<Frame>>, f64, u64)| d.2 + d.3 as f64 * step;
        let drift = 250.0 * self.rate;
        if self.dec.as_ref().is_none_or(|d| next(d) < ms - drift)
            || self.cur.as_ref().is_some_and(|c| c.0 > ms + drift)
        {
            self.spawn(ms)
        }
        let d = self.dec.as_mut()?;
        while self.cur.is_none() || next(d) <= ms {
            let Ok(img) = (if self.wait {
                d.1.recv().map_err(drop)
            } else {
                d.1.try_recv().map_err(drop)
            }) else {
                break;
            };
            self.cur = Some((next(d), img));
            d.3 += 1;
        }
        if let Some(c) = &self.cur {
            self.shown = Some(c.1.clone())
        }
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

#[cfg(test)]
mod tests {
    #[test]
    fn stable_colour_conversion() {
        // studio-range black / white / mid grey, then the saturated primaries ffmpeg's old converter gives
        assert_eq!(super::yuv_to_rgb(16, 128, 128), [0, 0, 0]);
        assert_eq!(super::yuv_to_rgb(235, 128, 128), [255, 255, 255]);
        assert_eq!(super::yuv_to_rgb(126, 128, 128), [128, 128, 128]);
        assert_eq!(super::yuv_to_rgb(81, 90, 240), [254, 0, 0]);
        assert_eq!(super::YUV_FIX, [1192, 1634, 401, 832, 2066]);
        // one chroma sample per 2x2 block, odd sizes round the chroma planes up
        let f = super::Frame {
            w: 3,
            h: 1,
            data: vec![16, 16, 235, 128, 128, 128, 128],
        };
        assert_eq!(super::Frame::len(3, 1), 7);
        assert_eq!(
            f.to_rgba().rgba,
            [0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255]
        );
    }

    #[test]
    fn a_jump_keeps_a_frame_on_screen_while_seeking() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../osu!(stable)/Songs/1388906 Raphlesia & BilliumMoto - My Love");
        let Some(p) = std::fs::read_dir(&dir).ok().and_then(|r| {
            r.flatten()
                .map(|e| e.path())
                .find(|p| p.extension().is_some_and(|x| x == "mp4"))
        }) else {
            return eprintln!("skip: no video");
        };
        let Some(mut v) = super::Video::open(&p) else {
            return eprintln!("skip: no ffprobe");
        };
        v.prime(5000);
        // a skip 60 s in: the decoder respawns there, the first frame stays up meanwhile
        assert!(v.frame(60000.0).is_some());
    }
}
