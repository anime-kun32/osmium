//! Tempo change without pitch change for the music (DT / HT), the time-domain overlap-add algorithm of the SoundTouch library that
//! stable's BASS_FX tempo stream runs, with BASS_FX's default settings: 82 ms sequences, a 14 ms seek window, 12 ms overlaps.
//! Each step copies one sequence of the source, starting where it best lines up (normalised cross-correlation over the seek window) with
//! the tail of the previous one, cross-fades the two over the overlap, then moves the source on by `tempo` × the sequence advance.
use crate::{engine::Music, RATE};

const SEQUENCE: usize = RATE * 82 / 1000;
const SEEK: usize = RATE * 14 / 1000;
const OVERLAP: usize = {
    let n = RATE * 12 / 1000;
    n - n % 8
};

/// The stretched stream: frame `j` of its output, read in order (`read`), from music frame `start` on.
pub struct Stretch {
    tempo: f64,
    /// next music frame to append to `input`
    src: i64,
    /// stereo source frames not consumed yet
    input: Vec<f32>,
    /// the previous sequence's tail, cross-faded into the next one
    mid: Vec<f32>,
    skip_fract: f64,
    beginning: bool,
    /// stretched stereo frames from `base` on
    out: Vec<f32>,
    base: i64,
}

impl Stretch {
    pub fn new(tempo: f64, start: i64) -> Self {
        Self {
            tempo,
            src: start,
            input: vec![],
            mid: vec![0.0; OVERLAP * 2],
            skip_fract: 0.0,
            beginning: true,
            out: vec![],
            base: 0,
        }
    }

    fn nominal_skip(&self) -> f64 {
        self.tempo * (SEQUENCE - OVERLAP) as f64
    }

    /// The music frame up to which `read` may pull source to produce `frames` more stretched frames (an upper bound).
    #[cfg(any(test, target_os = "wasi", target_os = "cafe"))]
    pub(crate) fn source_needed(&self, frames: f64) -> i64 {
        let buffered = (self.out.len() / 2) as f64;
        let sequences = ((frames - buffered).max(0.0) / (SEQUENCE - OVERLAP) as f64).ceil() + 1.0;
        self.src
            + (sequences * ((self.nominal_skip() as usize + OVERLAP).max(SEQUENCE) + SEEK) as f64)
                as i64
    }

    /// Interleaved stereo of stretched frames `first..` into `buf`; `first` never goes back (earlier frames are dropped).
    pub fn read(&mut self, music: &Music, first: i64, buf: &mut [f32]) {
        let end = first + (buf.len() / 2) as i64;
        while self.base + ((self.out.len() / 2) as i64) < end {
            self.process(music)
        }
        let drop = ((first - self.base).max(0) as usize * 2).min(self.out.len());
        self.out.drain(..drop);
        self.base += drop as i64 / 2;
        let off = (first - self.base) as usize * 2;
        buf.copy_from_slice(&self.out[off..off + buf.len()]);
    }

    /// One sequence (SoundTouch's `processSamples` loop body), pulling source frames as needed.
    fn process(&mut self, music: &Music) {
        let skip = self.nominal_skip();
        let need = (skip as usize + OVERLAP).max(SEQUENCE) + SEEK;
        if self.input.len() / 2 < need {
            let n = self.input.len();
            self.input.resize(need * 2, 0.0);
            music.read(self.src, &mut self.input[n..]);
            self.src += ((need * 2 - n) / 2) as i64;
        }
        let mut offset = 0;
        if !self.beginning {
            offset = self.best_offset();
            for i in 0..OVERLAP {
                let k = i as f32 / OVERLAP as f32;
                for c in 0..2 {
                    self.out.push(
                        self.input[(offset + i) * 2 + c] * k + self.mid[i * 2 + c] * (1.0 - k),
                    )
                }
            }
            offset += OVERLAP;
        } else {
            // the first sequence starts at the source's start (no cross-fade) and the skip is shortened to keep the stream aligned
            self.beginning = false;
            self.skip_fract -= (self.tempo * OVERLAP as f64 + 0.5 * SEEK as f64 + 0.5).trunc();
            if self.skip_fract <= -skip {
                self.skip_fract = -skip
            }
        }
        let body = SEQUENCE - 2 * OVERLAP;
        self.out
            .extend_from_slice(&self.input[offset * 2..(offset + body) * 2]);
        self.mid
            .copy_from_slice(&self.input[(offset + body) * 2..(offset + body + OVERLAP) * 2]);
        self.skip_fract += skip;
        let ovl_skip = self.skip_fract.trunc();
        self.skip_fract -= ovl_skip;
        self.input
            .drain(..(ovl_skip.max(0.0) as usize * 2).min(self.input.len()));
    }

    /// Seek-window offset whose overlap correlates best with `mid`, slightly favouring the middle of the window.
    fn best_offset(&self) -> usize {
        let n = OVERLAP * 2;
        let (inp, mid) = (&self.input, &self.mid);
        let mut norm: f64 = inp[..n].iter().map(|&v| (v * v) as f64).sum();
        let (mut best, mut best_corr) = (0, f64::MIN);
        for i in 0..SEEK {
            if i > 0 {
                // the window moved one frame: drop the frame that left, add the one that entered
                for c in 0..2 {
                    norm += (inp[(i + OVERLAP - 1) * 2 + c] as f64).powi(2)
                        - (inp[(i - 1) * 2 + c] as f64).powi(2)
                }
            }
            let w = &inp[i * 2..i * 2 + n];
            let corr: f64 = w
                .iter()
                .zip(mid)
                .map(|(&a, &b)| (a * b) as f64)
                .sum::<f64>()
                / if norm < 1e-9 { 1.0 } else { norm.sqrt() };
            let tmp = (2.0 * i as f64 - SEEK as f64) / SEEK as f64;
            let corr = (corr + 0.1) * (1.0 - 0.25 * tmp * tmp);
            if corr > best_corr {
                (best, best_corr) = (i, corr)
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_runs_at_tempo_and_keeps_the_pitch() {
        // a 441 Hz sine for 4 s: stretched at 1.5x, 1 s of output covers ~1.5 s of source and the period stays 100 frames
        let pcm: Vec<f32> = (0..RATE * 4)
            .flat_map(|i| {
                let v = (i as f32 * std::f32::consts::TAU / 100.0).sin() * 0.5;
                [v, v]
            })
            .collect();
        let music = Music::from_pcm(pcm);
        let mut s = Stretch::new(1.5, 0);
        let mut out = vec![0f32; RATE * 2];
        s.read(&music, 0, &mut out);
        let consumed = s.src as f64 - (s.input.len() / 2) as f64;
        assert!(
            (consumed / RATE as f64 - 1.5).abs() < 0.1,
            "consumed {consumed}"
        );
        // zero crossings (rising) over the last half second: ~220 of them at 441 Hz
        let l: Vec<f32> = out.chunks(2).map(|f| f[0]).skip(RATE / 2).collect();
        let rising = l.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!((rising as i32 - 220).abs() <= 3, "{rising}");
        // reading on continues the same stream
        let mut more = vec![0f32; 200];
        s.read(&music, RATE as i64, &mut more);
        assert!(more.iter().any(|&v| v != 0.0));
    }
}
