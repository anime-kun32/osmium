//! In-process audio decoding of the formats BASS (stable's audio library) reads: mp3 / mp2 / mp1, ogg vorbis, wav (PCM, ADPCM) and
//! aiff, to the engine's 44.1 kHz interleaved stereo f32. Encoder delay and padding (LAME / ogg granule info) are trimmed.
use symphonia::core::{
    audio::GenericAudioBufferRef,
    codecs::{
        audio::{AudioDecoder, AudioDecoderOptions},
        CodecParameters,
    },
    errors::Error,
    formats::{probe::Hint, FormatOptions, FormatReader, TrackType},
    io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions},
    meta::MetadataOptions,
    packet::Packet,
};

use crate::RATE;

/// A decoder over one file's first audio track.
pub struct Decoder {
    reader: Box<dyn FormatReader>,
    dec: Box<dyn AudioDecoder>,
    track: u32,
    /// the file's own sample rate
    pub native_hz: u32,
    /// length from the container (frame count / duration), if it states one
    pub len_ms: Option<f64>,
    resampler: Resampler,
    scratch: Vec<f32>,
    /// the packet read ahead (to know which one is the last)
    ahead: Option<Packet>,
    /// the file states its end padding (LAME tag, ogg granule position)
    padded: bool,
}

impl Decoder {
    pub fn new(src: Box<dyn MediaSource>) -> Option<Self> {
        let mss = MediaSourceStream::new(src, MediaSourceStreamOptions::default());
        let reader = symphonia::default::get_probe()
            .probe(
                &Hint::new(),
                mss,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .ok()?;
        let t = reader.default_track(TrackType::Audio)?;
        let Some(CodecParameters::Audio(p)) = &t.codec_params else {
            return None;
        };
        let native_hz = p.sample_rate?;
        let frames = t.num_frames.map(|n| n as f64 * 1000.0 / native_hz as f64);
        let len_ms = frames
            .or_else(|| Some(t.time_base?.calc_duration(t.duration?)?.as_nanos() as f64 / 1e6));
        let dec = symphonia::default::get_codecs()
            .make_audio_decoder(p, &AudioDecoderOptions::default())
            .ok()?;
        let (track, padded) = (t.id, t.padding.is_some());
        Some(Self {
            reader,
            dec,
            track,
            native_hz,
            len_ms,
            resampler: Resampler::new(native_hz),
            scratch: vec![],
            ahead: None,
            padded,
        })
    }

    /// The next decoded stretch appended to `out` (interleaved stereo at 44.1 kHz); `false` at the end of the stream. Corrupt
    /// packets are skipped.
    pub fn next(&mut self, out: &mut Vec<f32>) -> bool {
        loop {
            let Some(mut packet) = self.ahead.take().or_else(|| self.packet()) else {
                return false;
            };
            // an end trim is the file's stated padding on its last packet only, as BASS does: the ogg reader also trims packets whose
            // page's granule position falls short of their decoded length (cutting audio out mid-song, ~100 ms by the end), and the mp3
            // reader trims the last frame to a length guessed from the file size when there is no Xing / LAME header
            self.ahead = self.packet();
            if self.ahead.is_some() || !self.padded {
                packet.trim_end = Default::default()
            }
            match self.dec.decode(&packet) {
                Ok(buf) => {
                    stereo(&buf, &mut self.scratch);
                    self.resampler.push(&self.scratch, out);
                    return true;
                }
                Err(Error::DecodeError(_)) => continue,
                Err(_) => return false,
            }
        }
    }

    /// The next packet of the track; `None` at the end of the stream.
    fn packet(&mut self) -> Option<Packet> {
        loop {
            match self.reader.next_packet() {
                Ok(Some(p)) if p.track_id == self.track => return Some(p),
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => return None,
            }
        }
    }

    /// The whole rest of the stream.
    pub fn decode_all(mut self) -> Vec<f32> {
        let mut out = vec![];
        while self.next(&mut out) {}
        out
    }
}

/// Interleaved stereo of a decoded buffer: mono is doubled, past two channels only the front pair is kept.
fn stereo(buf: &GenericAudioBufferRef<'_>, out: &mut Vec<f32>) {
    let ch = buf.spec().channels().count().max(1);
    let mut all = vec![];
    buf.copy_to_vec_interleaved::<f32>(&mut all);
    out.clear();
    match ch {
        2 => out.extend_from_slice(&all),
        1 => out.extend(all.iter().flat_map(|&s| [s, s])),
        // shortcut: no downmix of surround files (osu! songs are mono/stereo); mix the other channels in if one turns up
        _ => out.extend(all.chunks_exact(ch).flat_map(|f| [f[0], f[1]])),
    }
}

/// Streaming linear-interpolation resampler to 44.1 kHz (a pass-through at 44.1 kHz).
/// shortcut: linear, no low-pass; BASS resamples at output time with its own filter, match it if a 48 kHz song sounds off.
struct Resampler {
    step: f64,
    /// position (in source frames) of the next output frame, relative to `last`
    pos: f64,
    last: Option<[f32; 2]>,
}

impl Resampler {
    fn new(hz: u32) -> Self {
        Self {
            step: hz as f64 / RATE as f64,
            pos: 0.0,
            last: None,
        }
    }

    fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if self.step == 1.0 {
            return out.extend_from_slice(input);
        }
        // the previous chunk's last frame is index 0, so interpolation runs across chunk edges
        let frame = |i: usize| -> [f32; 2] {
            match (self.last, i) {
                (Some(l), 0) => l,
                (l, i) => {
                    let j = (i - l.is_some() as usize) * 2;
                    [input[j], input[j + 1]]
                }
            }
        };
        let n = input.len() / 2 + self.last.is_some() as usize;
        if n == 0 {
            return;
        }
        while self.pos <= (n - 1) as f64 {
            let i = self.pos as usize;
            let (a, b, k) = (
                frame(i),
                frame((i + 1).min(n - 1)),
                (self.pos - i as f64) as f32,
            );
            out.extend([a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k]);
            self.pos += self.step;
        }
        self.pos -= (n - 1) as f64;
        self.last = Some(frame(n - 1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_keeps_phase_across_chunks() {
        // 88.2 kHz ramp -> every other frame at 44.1 kHz, however the input is split
        let ramp: Vec<f32> = (0..40).flat_map(|i| [i as f32, -(i as f32)]).collect();
        let (mut one, mut split) = (vec![], vec![]);
        Resampler::new(88200).push(&ramp, &mut one);
        let mut r = Resampler::new(88200);
        for c in ramp.chunks(6) {
            r.push(c, &mut split)
        }
        assert_eq!(one, split);
        assert_eq!(
            one.iter().step_by(2).copied().collect::<Vec<_>>(),
            (0..20).map(|i| (i * 2) as f32).collect::<Vec<_>>()
        );
        // 44.1 kHz passes through
        let mut same = vec![];
        Resampler::new(44100).push(&ramp, &mut same);
        assert_eq!(same, ramp);
    }
}

/// Every audio file under `OSU_PATH`'s Songs folder decoded here and by ffmpeg (the decoder osmium used before). 44.1 kHz files must
/// match sample for sample (same delay trimming, same length); resampled ones must keep the alignment and length (the resamplers
/// differ: linear here, ffmpeg's sinc filter). ffmpeg mixes mono to stereo 3 dB down, so it keeps the file's channels here.
/// `OSU_PATH=<install> cargo test --release -p osm-audio -- --ignored matches_ffmpeg --nocapture`
#[cfg(test)]
mod ffmpeg_compare {
    #[test]
    #[ignore]
    fn matches_ffmpeg() {
        let songs =
            std::path::PathBuf::from(std::env::var("OSU_PATH").expect("OSU_PATH")).join("Songs");
        let mut files = vec![];
        let mut dirs = vec![songs];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p)
                } else if p.extension().and_then(|x| x.to_str()).is_some_and(|x| {
                    ["mp3", "ogg", "wav"].contains(&x.to_ascii_lowercase().as_str())
                }) {
                    files.push(p)
                }
            }
        }
        let (mut bad, mut unsupported) = (vec![], vec![]);
        for f in &files {
            let Some(d) = super::Decoder::new(Box::new(std::fs::File::open(f).unwrap())) else {
                unsupported.push(f.clone());
                continue;
            };
            let resampled = d.native_hz != 44100;
            let ours = d.decode_all();
            let ff = std::process::Command::new("ffmpeg")
                .args(["-v", "quiet", "-i"])
                .arg(f)
                .args(["-f", "f32le", "-ar", "44100", "pipe:1"])
                .output()
                .unwrap()
                .stdout;
            let ff: Vec<f32> = ff
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&c| f32::from_le_bytes(c))
                .collect();
            // ffmpeg keeps the file's channels; for a mono file compare one of ours (they are doubled)
            let mono = ff.len().abs_diff(ours.len() / 2) < ff.len().abs_diff(ours.len());
            let ours: Vec<f32> = if mono {
                ours.iter().step_by(2).copied().collect()
            } else {
                ours
            };
            if ours.is_empty() {
                unsupported.push(f.clone());
                continue;
            }
            let k = if mono { 1 } else { 2 };
            let err = |lag: i64| -> f64 {
                (0..ff.len().min(44100 * 3))
                    .step_by(k)
                    .map(|i| {
                        let j = i as i64 + lag * k as i64;
                        if j < 0 || j as usize >= ours.len() {
                            1.0
                        } else {
                            (ff[i] - ours[j as usize]).abs() as f64
                        }
                    })
                    .sum()
            };
            let lag = (-3000..=3000)
                .min_by(|&a, &b| err(a).total_cmp(&err(b)))
                .unwrap();
            let max = ff
                .iter()
                .zip(&ours)
                .map(|(a, b)| (a - b).abs())
                .fold(0f32, f32::max);
            let dlen = (ours.len() as i64 - ff.len() as i64) / k as i64;
            let silent = ff.iter().all(|v| v.abs() < 1e-4);
            let ok = dlen.abs() <= 1 && (silent || lag == 0) && (resampled || max < 1e-3);
            let name = f
                .strip_prefix(f.ancestors().nth(2).unwrap())
                .unwrap()
                .display()
                .to_string();
            println!(
                "{} {} lag {lag} len {dlen:+} max {max:.5} {name}",
                if ok { "ok " } else { "BAD" },
                if resampled { "resampled" } else { "44.1 kHz " }
            );
            if !ok {
                bad.push(name)
            }
        }
        println!(
            "{} files, {} unsupported {unsupported:?}",
            files.len(),
            unsupported.len()
        );
        assert!(bad.is_empty(), "differ from ffmpeg: {bad:?}");
    }
}
