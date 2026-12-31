//! The .NET Framework `System.Random` generator (Knuth's subtractive method) that stable uses for all its randomness: one shared
//! instance (`shared`, seeded from the clock like `new Random()`), and seeded ones where a play must repeat (mania / Target Practice
//! use the play's seed). Same outputs as .NET for the same seed and calls.
use std::sync::{Mutex, MutexGuard, OnceLock};

const MBIG: i32 = i32::MAX;
const MSEED: i32 = 161_803_398;

#[derive(Clone, Debug)]
pub struct Random {
    seeds: [i32; 56],
    inext: usize,
    inextp: usize,
}

impl Random {
    pub fn new(seed: i32) -> Self {
        let mut seeds = [0i32; 56];
        let mut mj = MSEED
            - if seed == i32::MIN {
                i32::MAX
            } else {
                seed.abs()
            };
        seeds[55] = mj;
        let mut mk = 1;
        for i in 1..55 {
            let ii = 21 * i % 55;
            seeds[ii] = mk;
            mk = mj - mk;
            if mk < 0 {
                mk += MBIG
            }
            mj = seeds[ii];
        }
        for _ in 1..5 {
            for i in 1..56 {
                seeds[i] = seeds[i].wrapping_sub(seeds[1 + (i + 30) % 55]);
                if seeds[i] < 0 {
                    seeds[i] += MBIG
                }
            }
        }
        Self {
            seeds,
            inext: 0,
            inextp: 21,
        }
    }

    /// `new Random()`: seeded from the millisecond clock (.NET Framework: `Environment.TickCount`).
    pub fn from_clock() -> Self {
        Self::new(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as i32),
        )
    }

    fn sample_int(&mut self) -> i32 {
        self.inext = if self.inext + 1 >= 56 {
            1
        } else {
            self.inext + 1
        };
        self.inextp = if self.inextp + 1 >= 56 {
            1
        } else {
            self.inextp + 1
        };
        let mut v = self.seeds[self.inext].wrapping_sub(self.seeds[self.inextp]);
        if v == MBIG {
            v -= 1
        }
        if v < 0 {
            v += MBIG
        }
        self.seeds[self.inext] = v;
        v
    }

    fn sample(&mut self) -> f64 {
        self.sample_int() as f64 * (1.0 / MBIG as f64)
    }

    /// `Next()`: 0 ..= i32::MAX - 1
    pub fn next_int(&mut self) -> i32 {
        self.sample_int()
    }

    /// `Next(max)`: 0 .. max (max ≥ 0)
    pub fn next_max(&mut self, max: i32) -> i32 {
        assert!(max >= 0, "Random::next_max: negative maximum");
        (self.sample() * max as f64) as i32
    }

    /// `Next(min, max)`: min .. max, exclusive (max ≥ min; min when equal)
    pub fn next_range(&mut self, min: i32, max: i32) -> i32 {
        assert!(min <= max, "Random::next_range: min > max");
        let range = max as i64 - min as i64;
        if range <= i32::MAX as i64 {
            return (self.sample() * range as f64) as i32 + min;
        }
        // ranges past i32::MAX take two samples for more bits
        let mut r = self.sample_int();
        if self.sample_int() % 2 == 0 {
            r = -r
        }
        let d = (r as f64 + (i32::MAX - 1) as f64) / (2.0 * i32::MAX as u32 as f64 - 1.0);
        ((d * range as f64) as i64 + min as i64) as i32
    }

    /// `NextDouble()`: 0 ≤ x < 1
    pub fn next_double(&mut self) -> f64 {
        self.sample()
    }

    /// stable's `RNG.NextSingle(min, max)`: `min + (float)NextDouble() * (max - min)` in single precision
    pub fn next_single(&mut self, min: f32, max: f32) -> f32 {
        min + self.sample() as f32 * (max - min)
    }

    pub fn next_bytes(&mut self, buf: &mut [u8]) {
        for b in buf {
            *b = (self.sample_int() % 256) as u8
        }
    }
}

/// Stable's shared generator (its static `RNG` helper).
pub fn shared() -> MutexGuard<'static, Random> {
    static R: OnceLock<Mutex<Random>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(Random::from_clock()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::Random;

    // reference outputs from .NET's System.Random for the same seeds and calls
    #[test]
    fn matches_dotnet() {
        for (seed, first, rest, bytes) in [
            (
                0,
                [1559595546, 1755192844, 1649316166],
                (55, -45, -1200195959, 0.44217787331071584),
                [173, 103, 101, 213],
            ),
            (
                42,
                [1434747710, 302596119, 269548474],
                (52, -52, 563913475, 0.5129227915373271),
                [153, 134, 158, 86],
            ),
            (
                -7,
                [822959691, 1871007331, 1419354884],
                (5, -18, 1452062817, 0.9539686930151511),
                [255, 65, 153, 234],
            ),
            (
                i32::MIN,
                [1559595546, 1755192844, 1649316172],
                (55, -45, -1200195957, 0.44217787331071584),
                [173, 91, 101, 213],
            ),
            (
                123456789,
                [1091672793, 381850644, 1335622286],
                (40, 75, 1473299218, 0.9050903734309088),
                [99, 73, 131, 247],
            ),
        ] {
            let mut r = Random::new(seed);
            assert_eq!(
                first,
                [r.next_int(), r.next_int(), r.next_int()],
                "seed {seed}"
            );
            assert_eq!(
                rest,
                (
                    r.next_max(100),
                    r.next_range(-80, 90),
                    r.next_range(i32::MIN, i32::MAX),
                    r.next_double()
                ),
                "seed {seed}"
            );
            let mut b = [0; 4];
            r.next_bytes(&mut b);
            assert_eq!(b, bytes, "seed {seed}");
        }
    }
}
