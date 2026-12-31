//! The countdown before the first object (Player): `ready`, `count3`, `count2`, `count1` and `go` at the screen centre, under the hit
//! objects, with `readys` and `count3s` / `count2s` / `count1s` / `gos` (a skin without `count3s` plays `count` four times).
//! It runs when the map's Countdown setting is not 0 and four countdown beats fit before the first object; the intro skip then ends
//! 6 beats before "go", and the warning arrows before the first object are not shown.
//! The beat: the timing point's beat length at the first object (doubled when ≤ 333 ms, halved for Countdown 3 "double speed",
//! doubled for 2 "half speed"), walked from the timing point's offset − 5 to the last step before (first − beat × CountdownOffset),
//! stepping by half a beat in the bars' middle beats (2-3 of 4).
use crate::draw::Canvas;
use crate::skinned::{sprite, Sp};
use osm_beatmap::Beatmap;

/// Target Practice's beat counter (stable's sync beat at song time `t`): whole beats of the active timing point (the last uninherited one
/// up to 5 ms ahead, else the first point) since its offset, one less before it. Each change after the countdown's "3" plays `count`.
pub fn sync_beat(tps: &[osm_beatmap::TimingPoint], t: i32) -> i32 {
    let Some(p) = tps
        .iter()
        .rev()
        .find(|p| p.uninherited && p.time <= (t + 5) as f64)
        .or(tps.first())
    else {
        return 0;
    };
    ((t as f64 - p.time) / p.beat_length) as i32 - ((t as f64) < p.time) as i32
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Countdown {
    /// "go" time
    pub go: i32,
    /// countdown beat length (ms)
    pub beat: i32,
}

impl Countdown {
    pub fn new(bm: &Beatmap) -> Option<Self> {
        let setting: i32 = bm
            .general
            .get("Countdown")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(1);
        let offset_beats: i32 = bm
            .general
            .get("CountdownOffset")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0)
            .clamp(0, 3);
        let mode = bm
            .general
            .get("Mode")
            .and_then(|m| m.trim().parse().ok())
            .unwrap_or(0);
        let first = bm.hit_objects.first()?.time as f64;
        let tps = &bm.timing_points;
        // the last timing change at or before the first object (else the first control point)
        let origin = tps
            .iter()
            .rev()
            .find(|p| p.uninherited && p.time <= first)
            .or(tps.first())
            .map_or(0.0, |p| p.time);
        let mut bl = osm_beatmap::slider::beat_length_at_mode(tps, first, true, mode);
        if bl <= 0.0 {
            bl = osm_beatmap::slider::beat_length_at_mode(tps, 0.0, true, mode)
        }
        if bl <= 0.0 {
            return None;
        }
        let mut step = if bl <= 333.0 { bl * 2.0 } else { bl };
        match setting {
            3 => step /= 2.0,
            2 => step *= 2.0,
            _ => {}
        }
        let target = first - step * offset_beats as f64;
        let mut t = origin - 5.0;
        if t >= target {
            while t > target - step {
                t -= step
            }
        }
        let mut k = 1.0;
        while t < target - step / k {
            t += step;
            let pos = ((t - origin) as f32 as f64 / bl) % 4.0;
            k = if pos > 1.5 && pos < 3.5 { 2.0 } else { 1.0 };
        }
        t -= step;
        // (Target Practice always counts down, without the sounds: see `sync_beat`)
        ((t - 4.0 * step > 0.0 && setting != 0) || bm.target.is_some()).then_some(Self {
            go: t as i32,
            beat: step as i32,
        })
    }

    /// End of the intro skip.
    pub fn skip_boundary(&self) -> i32 {
        self.go - 6 * self.beat
    }

    /// The countdown sounds: (song time, sample, fallback when the skin has no `count3s`). Target Practice plays none.
    pub fn sounds(&self) -> [(i32, &'static str, Option<&'static str>); 5] {
        let (g, b) = (self.go, self.beat);
        [
            ((g as f64 - 5.9 * b as f64) as i32, "readys", None),
            (g - 3 * b, "count3s", Some("count")),
            (g - 2 * b, "count2s", Some("count")),
            (g - b, "count1s", Some("count")),
            (g, "gos", Some("count")),
        ]
    }

    /// Draws the five sprites (`ready`, `count3`, `count2`, `count1`, `go`; any may be missing) at song time `t`, in depth order.
    /// `new_layout`: skins of version 2 and later (no spin-in for `ready` / `go`, the numbers pop in at the centre instead of 3|2 sitting
    /// either side of 1).
    pub(crate) fn draw(
        &self,
        cv: &mut Canvas,
        sprites: &[Option<Sp>; 5],
        new_layout: bool,
        t: i32,
    ) {
        let (g, b) = (self.go, self.beat as f64);
        let at = |k: f64| g + (k * b) as i32;
        let ratio = cv.h as f32 / 480.0;
        let (cx, cy) = (cv.w as f32 / 2.0, cv.h as f32 / 2.0);
        // (from, to, start, end, ease out)
        type Seg = (f32, f32, i32, i32, bool);
        let value = |segs: &[Seg], default: f32| -> f32 {
            let Some(first) = segs.first() else {
                return default;
            };
            match segs.iter().rev().find(|s| s.2 <= t) {
                None => first.0,
                Some(&(a, z, t0, t1, ease)) => {
                    let p = if t1 <= t0 || t >= t1 {
                        1.0
                    } else {
                        (t - t0) as f32 / (t1 - t0) as f32
                    };
                    a + (z - a) * if ease { crate::skinned::ease_out(p) } else { p }
                }
            }
        };
        let w_of = |s: &Option<Sp>| s.as_ref().map_or(0.0, |s| s.img.w as f32 / s.scale as f32);
        // count3 / count2 sit either side of count1 in the old layout (right / left edge at ∓ count1's width / 6.8)
        let side = w_of(&sprites[3]) / 6.8;
        let fade_out_old = (at(-0.2), at(0.2));
        let layers: [(usize, Vec<Seg>, Vec<Seg>, Vec<Seg>, f32); 5] = [
            (
                0,
                vec![
                    (0.0, 1.0, at(-6.0), at(-5.0), false),
                    (1.0, 0.0, at(-4.0), at(-3.0), false),
                ],
                if new_layout {
                    vec![(1.0, 1.2, at(-4.0), at(-3.0), false)]
                } else {
                    vec![
                        (3.0, 1.0, at(-6.0), at(-5.0), false),
                        (1.0, 1.8, at(-4.0), at(-3.0), false),
                    ]
                },
                if new_layout {
                    vec![]
                } else {
                    vec![(-0.4, 0.0, at(-6.0), at(-5.0), false)]
                },
                0.0,
            ),
            (
                1,
                if new_layout {
                    vec![
                        (0.0, 1.0, at(-3.2), at(-3.0), false),
                        (1.0, 0.0, at(-2.2), at(-2.0), false),
                    ]
                } else {
                    vec![
                        (0.0, 1.0, at(-3.2), at(-3.0), false),
                        (1.0, 0.0, fade_out_old.0, fade_out_old.1, false),
                    ]
                },
                if new_layout {
                    vec![(1.4, 1.0, at(-3.2), at(-3.0), false)]
                } else {
                    vec![]
                },
                vec![],
                if new_layout { 0.0 } else { -side },
            ),
            (
                2,
                if new_layout {
                    vec![
                        (0.0, 1.0, at(-2.2), at(-2.0), false),
                        (1.0, 0.0, at(-1.2), at(-1.0), false),
                    ]
                } else {
                    vec![
                        (0.0, 1.0, at(-2.2), at(-2.0), false),
                        (1.0, 0.0, fade_out_old.0, fade_out_old.1, false),
                    ]
                },
                if new_layout {
                    vec![(1.4, 1.0, at(-2.2), at(-2.0), false)]
                } else {
                    vec![]
                },
                vec![],
                if new_layout { 0.0 } else { side },
            ),
            (
                3,
                if new_layout {
                    vec![
                        (0.0, 1.0, at(-1.2), at(-1.0), false),
                        (1.0, 0.0, at(-0.2), at(0.0), false),
                    ]
                } else {
                    vec![
                        (0.0, 1.0, at(-1.2), at(-1.0), false),
                        (1.0, 0.0, fade_out_old.0, fade_out_old.1, false),
                    ]
                },
                if new_layout {
                    vec![(1.4, 1.0, at(-1.2), at(-1.0), false)]
                } else {
                    vec![]
                },
                vec![],
                0.0,
            ),
            (
                4,
                if new_layout {
                    vec![
                        (0.0, 1.0, at(-0.2), g, false),
                        (1.0, 0.0, at(0.3), at(1.0), false),
                    ]
                } else {
                    vec![
                        (0.0, 1.0, at(-0.6), g, false),
                        (1.0, 0.0, at(0.3), at(1.0), false),
                    ]
                },
                if new_layout {
                    vec![(1.4, 1.0, at(-0.6), at(0.2), false)]
                } else {
                    vec![(0.2, 1.0, at(-0.6), at(0.2), true)]
                },
                if new_layout {
                    vec![]
                } else {
                    vec![(-4.0, 0.0, at(-0.6), at(0.2), true)]
                },
                0.0,
            ),
        ];
        // depth order: count1 0.88, count2 0.89, count3 0.9, ready and go 0.91 (in that order)
        for i in [3, 2, 1, 0, 4] {
            let (ix, fade, scale, rot, x) = &layers[i];
            let Some(s) = &sprites[*ix] else { continue };
            let a = value(fade, 1.0);
            if a <= 0.0 {
                continue;
            }
            let sc = value(scale, 1.0);
            // old layout: count3 is right-aligned and count2 left-aligned at their positions
            let half = w_of(&sprites[*ix]) * 0.625 * sc / 2.0;
            let dx = match (*ix, new_layout) {
                (1, false) => x - half,
                (2, false) => x + half,
                _ => *x,
            };
            sprite(
                cv,
                s,
                cx + dx * ratio,
                cy,
                ratio,
                0.625 * sc,
                value(rot, 0.0),
                (255, 255, 255),
                a.min(1.0),
                false,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(general: &str, bl: f64, first: i32) -> Beatmap {
        osm_beatmap::parse(&format!("osu file format v14\n[General]\n{general}\n[TimingPoints]\n0,{bl},4,1,0,100,1,0\n[HitObjects]\n256,192,{first},1,0\n"))
    }

    #[test]
    fn needs_four_beats_before_the_first_object() {
        // beat 500, first object at 5000: "go" on the beat before it, 4 beats of room
        assert_eq!(
            Countdown::new(&map("", 500.0, 5000)),
            Some(Countdown {
                go: 4495,
                beat: 500
            })
        );
        assert_eq!(
            Countdown::new(&map("", 500.0, 5000))
                .unwrap()
                .skip_boundary(),
            1495
        );
        // too short an intro, or Countdown 0: none
        assert_eq!(Countdown::new(&map("", 500.0, 2000)), None);
        assert_eq!(Countdown::new(&map("Countdown: 0", 500.0, 5000)), None);
        // fast beats are doubled; "half speed" doubles again
        assert_eq!(
            Countdown::new(&map("", 300.0, 9000)).map(|c| c.beat),
            Some(600)
        );
        assert_eq!(
            Countdown::new(&map("Countdown: 2", 500.0, 9000)).map(|c| c.beat),
            Some(1000)
        );
    }
}
