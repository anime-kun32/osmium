//! The built-in decoder for beatmap videos, used when FFmpeg isn't there (the browser and Wii U builds, a desktop without it): H.264 in
//! MP4 only (what nearly every map's video is), decoded in pure Rust. It behaves like the `ffmpeg -ss` child it stands in for: from a seek
//! point it decodes from the keyframe before it, drops the frames shown before it and sends the rest in display order as 8-bit YUV 4:2:0.
//! The Wii U decodes with the system's H.264 decoder (much faster there), and in Rust only what that refuses.
use crate::video::Frame;
use std::collections::BinaryHeap;
use std::{
    cmp::Reverse,
    fs::File,
    io::BufReader,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::SyncSender,
        Arc,
    },
};

/// Frames a picture may wait for the ones shown before it (B-frame reordering; x264's default needs 2).
const REORDER: usize = 8;

/// The H.264 track of an MP4 file: its samples' timing and keyframes.
struct Index {
    reader: mp4::Mp4Reader<BufReader<File>>,
    track: u32,
    timescale: f64,
    /// per sample (decode order): presentation time in track units, from the first frame shown
    pts: Vec<i64>,
    sync: Vec<bool>,
    /// NAL length size, and the parameter sets as Annex B
    length_size: usize,
    params: Vec<u8>,
    w: u32,
    h: u32,
    /// the stream's profile and level (avcC; the Wii U's decoder is set up for them)
    #[cfg_attr(not(target_os = "cafe"), allow(dead_code))]
    profile: u8,
    #[cfg_attr(not(target_os = "cafe"), allow(dead_code))]
    level: u8,
}

impl Index {
    fn open(path: &Path) -> Option<Self> {
        let f = File::open(path).ok()?;
        let size = f.metadata().ok()?.len();
        let reader = mp4::Mp4Reader::read_header(BufReader::new(f), size).ok()?;
        if reader.is_fragmented() {
            return None;
        }
        let (&track, t) = reader
            .tracks()
            .iter()
            .find(|(_, t)| t.media_type().ok() == Some(mp4::MediaType::H264))?;
        let stbl = &t.trak.mdia.minf.stbl;
        let avcc = &stbl.stsd.avc1.as_ref()?.avcc;
        let mut params = vec![];
        for p in avcc
            .sequence_parameter_sets
            .iter()
            .chain(&avcc.picture_parameter_sets)
        {
            params.extend([0, 0, 0, 1]);
            params.extend_from_slice(&p.bytes)
        }
        let mut dts = Vec::with_capacity(t.sample_count() as usize);
        let mut at = 0i64;
        for e in &stbl.stts.entries {
            for _ in 0..e.sample_count {
                dts.push(at);
                at += e.sample_delta as i64
            }
        }
        let mut offsets = stbl
            .ctts
            .iter()
            .flat_map(|c| &c.entries)
            .flat_map(|e| std::iter::repeat_n(e.sample_offset as i64, e.sample_count as usize));
        let mut pts: Vec<i64> = dts
            .iter()
            .map(|d| d + offsets.next().unwrap_or(0))
            .collect();
        let first = *pts.iter().min()?;
        for p in &mut pts {
            *p -= first
        }
        let mut sync = vec![stbl.stss.is_none(); pts.len()];
        for &s in stbl.stss.iter().flat_map(|s| &s.entries) {
            if let Some(x) = sync.get_mut(s as usize - 1) {
                *x = true
            }
        }
        Some(Self {
            track,
            timescale: t.timescale() as f64,
            pts,
            sync,
            length_size: (avcc.length_size_minus_one & 3) as usize + 1,
            params,
            w: t.width() as u32,
            h: t.height() as u32,
            profile: avcc.avc_profile_indication,
            level: avcc.avc_level_indication,
            reader,
        })
    }

    fn ms(&self, t: i64) -> f64 {
        t as f64 * 1000.0 / self.timescale
    }
}

/// Width / height / frame rate / duration (ms) of an MP4's H.264 track; None for anything else.
pub fn probe(path: &Path) -> Option<(u32, u32, f64, f64)> {
    let ix = Index::open(path)?;
    let n = ix.pts.len();
    // the last frame shows for one more frame's time
    let end = ix.ms(*ix.pts.iter().max()?) * n as f64 / (n - 1).max(1) as f64;
    Some((ix.w, ix.h, n as f64 * 1000.0 / end.max(1.0), end))
}

/// Decode from video time `at_ms` on, sending frames until the receiver goes away, `stop` is set or the video ends. Runs on its own thread.
pub fn run(path: &Path, at_ms: f64, tx: SyncSender<Arc<Frame>>, stop: Arc<AtomicBool>) {
    // shortcut: each seek reads the file's header again (a few ms); keep the index if seeks get frequent
    let Some(mut ix) = Index::open(path) else {
        return;
    };
    #[cfg(target_os = "cafe")]
    if wiiu::run(&mut ix, at_ms, &tx, &stop) {
        return;
    }
    let target = (at_ms.max(0.0) * ix.timescale / 1000.0) as i64;
    // the last keyframe shown at or before the target
    let start = (0..ix.pts.len())
        .rev()
        .find(|&i| ix.sync[i] && ix.pts[i] <= target)
        .unwrap_or(0);
    let mut dec = rust_h264::decoder::Decoder::new();
    for nal in rust_h264::nal::parse_annex_b(&ix.params) {
        let _ = dec.decode_nal(&nal);
    }
    // decoded pictures by (picture group, picture order count) and the fed samples' presentation times: the k-th picture shown is the
    // k-th earliest sample (one picture per sample)
    let (mut waiting, mut times, mut gop) = (
        Vec::<(u32, rust_h264::decoder::Frame)>::new(),
        BinaryHeap::new(),
        0u32,
    );
    let show = |waiting: &mut Vec<(u32, rust_h264::decoder::Frame)>,
                times: &mut BinaryHeap<Reverse<i64>>,
                keep: usize|
     -> bool {
        while waiting.len() > keep {
            let i = (0..waiting.len())
                .min_by_key(|&i| (waiting[i].0, waiting[i].1.pic_order_cnt))
                .unwrap();
            let pic = waiting.remove(i).1;
            let Some(Reverse(t)) = times.pop() else {
                continue;
            };
            if t < target {
                continue;
            }
            let Some(f) = yuv420(&pic) else { continue };
            if stop.load(Relaxed) || tx.send(Arc::new(f)).is_err() {
                return false;
            }
        }
        true
    };
    for s in start..ix.pts.len() {
        if stop.load(Relaxed) {
            return;
        }
        let Ok(Some(sample)) = ix.reader.read_sample(ix.track, s as u32 + 1) else {
            break;
        };
        times.push(Reverse(ix.pts[s]));
        for nal in rust_h264::nal::parse_avcc(&sample.bytes, ix.length_size) {
            if let Ok(Some(pic)) = dec.decode_nal(&nal) {
                waiting.push((gop, pic))
            }
        }
        // the pictures a keyframe flushes out are the previous group's: the count moves on after it
        if ix.sync[s] {
            gop += 1
        }
        if !show(&mut waiting, &mut times, REORDER) {
            return;
        }
    }
    if let Some(pic) = dec.flush() {
        waiting.push((gop, pic))
    }
    show(&mut waiting, &mut times, 0);
}

/// A decoded picture as `Frame`'s 8-bit 4:2:0. shortcut: 4:2:2 keeps every other chroma row and 10-bit drops the low bits (FFmpeg's
/// scaler filters both); map videos are 8-bit 4:2:0.
fn yuv420(p: &rust_h264::decoder::Frame) -> Option<Frame> {
    let (w, h) = (p.width, p.height);
    let (cw, ch) = Frame::chroma_size(w, h);
    let bytes = p.bytes_per_sample();
    let (pcw, pch) = (p.chroma_width() as usize, p.chroma_height() as usize);
    let step = if pch >= 2 * ch as usize { 2 } else { 1 };
    let sample = |plane: &[u8], i: usize| {
        if bytes == 2 {
            (u16::from_le_bytes([plane[2 * i], plane[2 * i + 1]]) >> 2) as u8
        } else {
            plane[i]
        }
    };
    let mut data = Vec::with_capacity(Frame::len(w, h));
    data.extend((0..(w * h) as usize).map(|i| sample(&p.y, i)));
    for plane in [&p.u, &p.v] {
        if plane.len() < pcw * pch * bytes {
            return None;
        }
        for y in 0..ch as usize {
            for x in 0..cw as usize {
                data.push(sample(
                    plane,
                    (y * step).min(pch - 1) * pcw + x.min(pcw - 1),
                ))
            }
        }
    }
    Some(Frame { w, h, data })
}

/// The Wii U's system decoder (h264.rpl): fed one access unit per call, it hands pictures back in display order through a callback,
/// as NV12 (rows padded to 256 bytes, the chroma pairs after the luma) cropped by the stream's crop offsets.
#[cfg(target_os = "cafe")]
mod wiiu {
    use super::{Frame, Index};
    use cafe_sys::{coreinit::cache, h264};
    use std::ffi::c_void;
    use std::sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::SyncSender,
        Arc, Mutex,
    };

    /// Pictures and bitstreams in flight: a picture's buffer is the decoder's reference picture and output until it has gone well past
    /// it (16 references at most, 5 buffered frames), so buffers come back round only after this many more.
    const RING: usize = 24;

    /// What the output callback collects (its user memory): pictures with their presentation times (ms).
    #[derive(Default)]
    struct Out {
        frames: Vec<(f64, Frame)>,
    }

    unsafe extern "C" fn output(o: *mut h264::Output) -> i32 {
        let o = &*o;
        let out = &mut *(o.user_memory as *mut Out);
        for i in 0..o.frame_count.max(0) as usize {
            let r = &**o.results.add(i);
            if r.result.is_null() {
                continue;
            }
            let (w, h, pitch) = (
                r.width.max(0) as usize,
                r.height.max(0) as usize,
                r.next_line.max(0) as usize,
            );
            let crop = |v: i32| {
                if r.crop_enable_flag != 0 {
                    2 * v.max(0) as usize
                } else {
                    0
                }
            };
            let (x0, y0) = (crop(r.left_crop), crop(r.top_crop));
            let (fw, fh) = (
                w.saturating_sub(x0 + crop(r.right_crop)),
                h.saturating_sub(y0 + crop(r.bottom_crop)),
            );
            if fw == 0 || fh == 0 || pitch < w {
                continue;
            }
            let img = std::slice::from_raw_parts(r.result as *const u8, pitch * h * 3 / 2);
            let (cw, ch) = Frame::chroma_size(fw as u32, fh as u32);
            let mut data = Vec::with_capacity(Frame::len(fw as u32, fh as u32));
            for y in 0..fh {
                data.extend_from_slice(&img[(y0 + y) * pitch + x0..][..fw])
            }
            let uv = &img[pitch * h..];
            for k in 0..2 {
                for y in 0..ch as usize {
                    for x in 0..cw as usize {
                        data.push(
                            uv[(y0 / 2 + y).min(h / 2 - 1) * pitch
                                + (x0 / 2 + x).min(w / 2 - 1) * 2
                                + k],
                        )
                    }
                }
            }
            out.frames.push((
                r.timestamp,
                Frame {
                    w: fw as u32,
                    h: fh as u32,
                    data,
                },
            ));
        }
        0
    }

    /// GPU-style aligned buffer for the decoder.
    struct Buf(Vec<u8>, usize);
    impl Buf {
        fn new(size: usize) -> Self {
            let v = vec![0u8; size + h264::BUFFER_ALIGNMENT as usize];
            let off = v.as_ptr().align_offset(h264::BUFFER_ALIGNMENT as usize);
            Self(v, off)
        }
        fn ptr(&mut self) -> *mut u8 {
            unsafe { self.0.as_mut_ptr().add(self.1) }
        }
    }

    /// One session at a time: a seek's decoder waits for the previous one to wind down.
    static SESSION: Mutex<()> = Mutex::new(());

    /// Decodes like `super::run` with the system decoder; false: it refused the stream (profile, level or size), decode it in Rust.
    pub fn run(
        ix: &mut Index,
        at_ms: f64,
        tx: &SyncSender<Arc<Frame>>,
        stop: &Arc<AtomicBool>,
    ) -> bool {
        let profile = match ix.profile {
            66 => h264::Profile::Baseline,
            77 => h264::Profile::Main,
            100 => h264::Profile::High,
            _ => return false,
        };
        let (w, h) = (
            ix.w.next_multiple_of(16) as i32,
            ix.h.next_multiple_of(16) as i32,
        );
        if !(64..=2800).contains(&w) || !(64..=1408).contains(&h) {
            return false;
        }
        let _session = SESSION.lock().unwrap_or_else(|e| e.into_inner());
        if stop.load(Relaxed) {
            return true;
        }
        unsafe {
            let mut size = 0;
            if h264::memory_requirement(profile, (ix.level as i32).clamp(10, 51), w, h, &mut size)
                != h264::Error::NONE
            {
                return false;
            }
            let mut work = Buf::new(size as usize);
            let mem: *mut c_void = work.ptr().cast();
            let mut out = Box::new(Out::default());
            let mut user: *mut c_void = (&mut *out as *mut Out).cast();
            if h264::init_param(size, mem) != h264::Error::NONE
                || h264::set_param_output_callback(mem, Some(output)) != h264::Error::NONE
                || h264::set_param_user_memory(mem, &mut user) != h264::Error::NONE
                || h264::open(mem) != h264::Error::NONE
            {
                return false;
            }
            h264::begin(mem);
            let pic = (ix.w.next_multiple_of(256) * h as u32 * 3 / 2) as usize;
            let mut pictures: Vec<Buf> = (0..RING).map(|_| Buf::new(pic)).collect();
            let mut streams: Vec<Vec<u8>> = vec![vec![]; RING];
            let target = (at_ms.max(0.0) * ix.timescale / 1000.0) as i64;
            let start = (0..ix.pts.len())
                .rev()
                .find(|&i| ix.sync[i] && ix.pts[i] <= target)
                .unwrap_or(0);
            let send = |out: &mut Out| -> bool {
                for (t, f) in out.frames.drain(..) {
                    if t < at_ms - 0.5 {
                        continue;
                    }
                    if stop.load(Relaxed) || tx.send(Arc::new(f)).is_err() {
                        return false;
                    }
                }
                true
            };
            let mut ok = true;
            for (n, s) in (start..ix.pts.len()).enumerate() {
                if stop.load(Relaxed) {
                    ok = false;
                    break;
                }
                let Ok(Some(sample)) = ix.reader.read_sample(ix.track, s as u32 + 1) else {
                    break;
                };
                // the access unit as start-code NAL units, the parameter sets ahead of the first
                let b = &mut streams[n % RING];
                b.clear();
                if n == 0 || ix.sync[s] {
                    b.extend_from_slice(&ix.params)
                }
                let (mut at, l) = (0, ix.length_size);
                while at + l <= sample.bytes.len() {
                    let len = sample.bytes[at..at + l]
                        .iter()
                        .fold(0usize, |a, &x| a << 8 | x as usize);
                    let Some(nal) = sample.bytes.get(at + l..at + l + len) else {
                        break;
                    };
                    b.extend_from_slice(&[0, 0, 0, 1]);
                    b.extend_from_slice(nal);
                    at += l + len;
                }
                cache::dc_flush_range(b.as_ptr().cast(), b.len() as u32);
                h264::set_bitstream(mem, b.as_ptr(), b.len() as i32, ix.ms(ix.pts[s]));
                h264::execute(mem, pictures[n % RING].ptr().cast());
                if !send(&mut out) {
                    ok = false;
                    break;
                }
            }
            if ok {
                h264::flush(mem);
                send(&mut out);
            }
            h264::end(mem);
            h264::close(mem);
            drop(pictures);
            drop(work);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    /// From a seek point the built-in decoder gives the frames `ffmpeg -ss` gives, byte for byte.
    #[test]
    fn matches_ffmpeg_from_a_seek_point() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../osu!(stable)/Songs/1388906 Raphlesia & BilliumMoto - My Love");
        let Some(p) = std::fs::read_dir(&dir).ok().and_then(|r| {
            r.flatten()
                .map(|e| e.path())
                .find(|p| p.extension().is_some_and(|x| x == "mp4"))
        }) else {
            return eprintln!("skip: no video");
        };
        let (w, h, fps, duration) = super::probe(&p).unwrap();
        assert_eq!((w, h), (1280, 720));
        assert!(
            (fps - 29.97).abs() < 0.05 && duration > 200_000.0,
            "{fps} {duration}"
        );
        for at in [0.0, 60_000.0] {
            let (tx, rx) = std::sync::mpsc::sync_channel(3);
            let path = p.clone();
            std::thread::spawn(move || super::run(&path, at, tx, Default::default()));
            let ours: Vec<_> = rx.iter().take(40).collect();
            let Ok(mut ff) = std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-ss", &format!("{:.3}", at / 1000.0), "-i"])
                .arg(&p)
                .args([
                    "-frames:v",
                    "40",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "yuv420p",
                    "-",
                ])
                .stdout(std::process::Stdio::piped())
                .spawn()
            else {
                return eprintln!("skip: no ffmpeg");
            };
            let mut want = vec![];
            ff.stdout.take().unwrap().read_to_end(&mut want).unwrap();
            let n = super::Frame::len(w, h);
            assert_eq!(ours.len(), 40);
            for (i, f) in ours.iter().enumerate() {
                assert!(
                    f.data == want[i * n..(i + 1) * n],
                    "frame {i} after a seek to {at} ms"
                )
            }
        }
    }
}
