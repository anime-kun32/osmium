//! GSM 06.10 full-rate speech decoding (ETSI EN 300 961, RPE-LTP) in Microsoft's WAV packing (format tag 0x31, "WAV49": 65-byte
//! blocks of two 160-sample frames, bits LSB first). Windows decodes these .wav files through its ACM codec, so BASS (and stable) plays
//! them; the arithmetic is the standard's bit-exact 16-bit fixed point.

/// Saturating 16-bit add / subtract and the rounded Q15 multiply of the standard.
fn add(a: i16, b: i16) -> i16 {
    a.saturating_add(b)
}
fn sub(a: i16, b: i16) -> i16 {
    a.saturating_sub(b)
}
fn mult_r(a: i16, b: i16) -> i16 {
    if a == i16::MIN && b == i16::MIN {
        i16::MAX
    } else {
        ((a as i32 * b as i32 + 16384) >> 15) as i16
    }
}
/// Arithmetic shifts with the standard's handling of large / negative counts.
fn asr(a: i16, n: i32) -> i16 {
    if n >= 16 {
        -((a < 0) as i16)
    } else if n <= -16 {
        0
    } else if n < 0 {
        a << -n
    } else {
        a >> n
    }
}
fn asl(a: i16, n: i32) -> i16 {
    if n >= 16 {
        0
    } else if n <= -16 {
        -((a < 0) as i16)
    } else if n < 0 {
        asr(a, -n)
    } else {
        a << n
    }
}

/// One frame's parameters: log-area ratios, then per 40-sample sub-frame the long-term lag / gain and the RPE grid, max and pulses.
#[derive(Default)]
struct Frame {
    lar: [i16; 8],
    lag: [i16; 4],
    gain: [i16; 4],
    grid: [i16; 4],
    xmax: [i16; 4],
    pulses: [[i16; 13]; 4],
}

/// Decoder state carried from frame to frame.
pub struct Gsm {
    history: [i16; 280],
    last_lag: i16,
    lar_pp: [[i16; 8]; 2],
    j: usize,
    v: [i16; 9],
    msr: i16,
}

impl Gsm {
    pub fn new() -> Self {
        Self {
            history: [0; 280],
            last_lag: 40,
            lar_pp: [[0; 8]; 2],
            j: 0,
            v: [0; 9],
            msr: 0,
        }
    }

    fn frame(&mut self, f: &Frame, out: &mut [i16; 160]) {
        let mut wt = [0i16; 160];
        for j in 0..4 {
            let e = rpe_decode(f.xmax[j], f.grid[j], &f.pulses[j]);
            // long-term synthesis: the residual plus the gained excitation `lag` samples back
            let lag = if (40..=120).contains(&f.lag[j]) {
                f.lag[j]
            } else {
                self.last_lag
            };
            self.last_lag = lag;
            let b = [3277, 11469, 21299, 32767][f.gain[j] as usize];
            for k in 0..40 {
                let d = 120 + k;
                self.history[d] = add(e[k], mult_r(b, self.history[d - lag as usize]));
                wt[j * 40 + k] = self.history[d];
            }
            self.history.copy_within(40..160, 0);
        }
        self.short_term(&f.lar, &wt, out);
        // de-emphasis, upscaling, truncation to 13 bits
        for s in out.iter_mut() {
            self.msr = add(*s, mult_r(self.msr, 28180));
            *s = add(self.msr, self.msr) & !7;
        }
    }

    fn short_term(&mut self, larc: &[i16; 8], wt: &[i16; 160], out: &mut [i16; 160]) {
        let cur = self.j;
        self.j ^= 1;
        // decode the log-area ratios: (B, MIC, 1/A) per coefficient
        const T: [(i16, i16, i16); 8] = [
            (0, -32, 13107),
            (0, -32, 13107),
            (2048, -16, 13107),
            (-2560, -16, 13107),
            (94, -8, 19223),
            (-1792, -8, 17476),
            (-341, -4, 31454),
            (-1144, -4, 29708),
        ];
        for (i, &(b, mic, inva)) in T.iter().enumerate() {
            let t = mult_r(inva, sub(add(larc[i], mic) << 10, b << 1));
            self.lar_pp[cur][i] = add(t, t);
        }
        let (now, prev) = (self.lar_pp[cur], self.lar_pp[cur ^ 1]);
        // the coefficients are interpolated from the previous frame's over the first 40 samples
        let segments: [(usize, usize, fn(i16, i16) -> i16); 4] = [
            (0, 13, |p, n| add(add(p >> 2, n >> 2), p >> 1)),
            (13, 27, |p, n| add(p >> 1, n >> 1)),
            (27, 40, |p, n| add(add(p >> 2, n >> 2), n >> 1)),
            (40, 160, |_, n| n),
        ];
        for (from, to, mix) in segments {
            let mut rp = [0i16; 8];
            for i in 0..8 {
                rp[i] = lar_to_rp(mix(prev[i], now[i]))
            }
            for k in from..to {
                let mut sri = wt[k];
                for i in (0..8).rev() {
                    sri = sub(sri, mult_r(rp[i], self.v[i]));
                    self.v[i + 1] = add(self.v[i], mult_r(rp[i], sri));
                }
                self.v[0] = sri;
                out[k] = sri;
            }
        }
    }
}

/// Log-area ratio to reflection coefficient (the standard's piecewise-linear approximation).
fn lar_to_rp(lar: i16) -> i16 {
    let m = if lar == i16::MIN { i16::MAX } else { lar.abs() };
    let r = if m < 11059 {
        m << 1
    } else if m < 20070 {
        m + 11059
    } else {
        add(m >> 2, 26112)
    };
    if lar < 0 {
        -r
    } else {
        r
    }
}

/// The 40 excitation samples of a sub-frame: 13 de-quantised pulses on every third sample from `grid`.
fn rpe_decode(xmaxc: i16, grid: i16, pulses: &[i16; 13]) -> [i16; 40] {
    let mut exp = if xmaxc > 15 { (xmaxc >> 3) - 1 } else { 0 };
    let mut mant = xmaxc - (exp << 3);
    if mant == 0 {
        (exp, mant) = (-4, 7)
    } else {
        while mant <= 7 {
            mant = mant << 1 | 1;
            exp -= 1
        }
        mant -= 8
    }
    let fac = [18431, 20479, 22527, 24575, 26623, 28671, 30719, 32767][mant as usize];
    let shift = 6 - exp as i32;
    let round = asl(1, shift - 1);
    let mut e = [0i16; 40];
    for (i, &p) in pulses.iter().enumerate() {
        e[grid as usize + 3 * i] = asr(add(mult_r(fac, ((p << 1) - 7) << 12), round), shift)
    }
    e
}

/// LSB-first bit reader over a block.
struct Bits<'a> {
    b: &'a [u8],
    pos: usize,
}
impl Bits<'_> {
    fn take(&mut self, n: usize) -> i16 {
        let mut v = 0;
        for k in 0..n {
            v |= (((self.b[(self.pos + k) / 8] >> ((self.pos + k) % 8)) & 1) as i16) << k
        }
        self.pos += n;
        v
    }
    fn frame(&mut self) -> Frame {
        let mut f = Frame::default();
        for (i, n) in [6, 6, 5, 5, 4, 4, 3, 3].into_iter().enumerate() {
            f.lar[i] = self.take(n)
        }
        for j in 0..4 {
            (f.lag[j], f.gain[j], f.grid[j], f.xmax[j]) =
                (self.take(7), self.take(2), self.take(2), self.take(6));
            for p in &mut f.pulses[j] {
                *p = self.take(3)
            }
        }
        f
    }
}

/// The samples of a WAV49 `data` chunk (whole 65-byte blocks; a trailing partial block is dropped).
pub fn decode_wav49(data: &[u8]) -> Vec<i16> {
    let mut g = Gsm::new();
    let mut out = Vec::with_capacity(data.len() / 65 * 320);
    let mut pcm = [0i16; 160];
    for block in data.chunks_exact(65) {
        let mut bits = Bits { b: block, pos: 0 };
        for _ in 0..2 {
            let f = bits.frame();
            g.frame(&f, &mut pcm);
            out.extend_from_slice(&pcm)
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn two_frames_per_block() {
        // a partial block is dropped; the samples themselves are checked against BASS (`bass_compare`)
        assert_eq!(super::decode_wav49(&[0; 130 + 64]).len(), 640);
    }
}
