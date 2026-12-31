//! Target Practice (osu!): the map's objects are replaced by one circle on every beat from the first object's start to the last
//! object's end, walking around the playfield at random (seeded by the play's seed, so a replay gets the same circles).
//! Ported from stable's target-practice hit-object manager:
//! - every 8th beat starts a combo and sets the walk's distance: radius + (progress through the map, in 40 steps) × 333, × 1.5 on those
//!   beats and × 1.2 in kiai; the angle drifts by ±1 rad per beat (re-rolled when the point leaves the playfield or lands within
//!   2.5 radii (shrinking with each retry) of one of the circles before the last; after 10 retries the distance shrinks by 10 % a try);
//! - a circle sits 10 above its walk point; none during a break; each takes the sounds of the map's object at or before it, after the
//!   one used last (the map's first object never lends its sounds);
//! - stack leniency 0.
use crate::random::Random;
use crate::slider::{beat_length_at, SliderInfo};
use crate::{difficulty, Beatmap, HitObject, Kind, Sample};
use std::f64::consts::PI;

/// The generated circles' exact positions (the map's `x` / `y` are rounded) and the generator's random state, which the hit
/// pieces keep drawing from.
#[derive(Debug, Clone)]
pub struct Target {
    pub pos: Vec<(f32, f32)>,
    pub rng: Random,
}

/// Target Practice's approach time, whatever the approach rate.
pub const PREEMPT: i32 = 1500;

/// `bm` with its objects replaced by Target Practice's circles (`window_height` sets the circle radius, as in stable).
pub fn generate(bm: &Beatmap, mods: i32, seed: i32, window_height: u32) -> Beatmap {
    let mut rng = Random::new(seed);
    let radius = difficulty::hit_object_radius(
        difficulty::cs_scale(
            bm.difficulty.get("CircleSize").copied().unwrap_or(5.0),
            mods,
        ),
        window_height,
    );
    // the map's objects in the order the loader handed them over (file order)
    // (end time, object); `bm`'s spinners are expected clamped to the track already (stable's loader does that first; the game makes
    // the circles again once the audio length is known)
    let intended: Vec<(i32, &HitObject)> = bm
        .file_order
        .iter()
        .map(|&i| {
            let h = &bm.hit_objects[i];
            let end = match &h.kind {
                Kind::Slider { .. } => SliderInfo::new(bm, i).map_or(h.time, |s| s.end_time),
                Kind::Spinner { end_time } | Kind::Hold { end_time } => *end_time,
                Kind::Circle => h.time,
            };
            (end, h)
        })
        .collect();
    let (Some(first), Some(last)) = (
        bm.file_order.first().map(|&i| bm.hit_objects[i].time),
        intended.last().map(|o| o.0),
    ) else {
        return bm.clone();
    };
    // kiai: the control point in effect at `t` (the first one before any)
    let kiai = |t: f64| {
        bm.timing_points
            .iter()
            .rev()
            .find(|p| p.time <= t)
            .or(bm.timing_points.first())
            .is_some_and(|p| p.effects & 1 != 0)
    };
    let (mut objects, mut pos) = (vec![], vec![]);
    let (mut t, mut beat, mut walk, mut dist, mut last_used) =
        (first as f64, 0, (256.0f32, 197.0f32), 0.0f64, 0usize);
    let mut angle = rng.next_double() * PI * 2.0;
    while t < last as f64 {
        let progress = (t - first as f64) / (last - first) as f64;
        let new_combo = beat & 7 == 0;
        if new_combo {
            dist = radius as f64 + (progress * 40.0) as i32 as f64 / 40.0 * 333.0
        }
        let mut scale = if kiai(t) { 1.2 } else { 1.0 };
        if new_combo {
            scale *= 1.5
        }
        angle += (rng.next_double() - 0.5) * 2.0;
        let at = |angle: f64, scale: f64| {
            (
                walk.0 + (dist * scale * angle.cos()) as f32,
                walk.1 + (dist * scale * angle.sin()) as f32,
            )
        };
        let mut p = at(angle, scale);
        let mut tries = 0;
        while p.0 < 0.0
            || p.1 < 0.0
            || p.0 > 512.0
            || p.1 > 384.0
            || (dist > radius as f64 && close_to_recent(&pos, p, tries, radius))
        {
            angle = rng.next_double() * PI * 2.0;
            p = at(angle, scale);
            tries += 1;
            if tries > 10 {
                scale *= 0.9
            }
        }
        walk = p;
        let (time, centre) = (t as i32, (p.0, p.1 - 10.0));
        if !bm
            .breaks
            .iter()
            .any(|&(s, e)| s as f64 <= t && e as f64 >= t)
        {
            let mut h = HitObject {
                x: centre.0.round() as i32,
                y: centre.1.round() as i32,
                time,
                new_combo,
                file_new_combo: new_combo,
                combo_skip: 0,
                hitsound: 0,
                sample: Sample::default(),
                kind: Kind::Circle,
            };
            let k = match binary_search(&intended, time, new_combo) {
                Ok(k) => k as isize,
                Err(k) => k as isize - 1,
            };
            if k >= 0 && k as usize > last_used && (k as usize) < intended.len() {
                last_used = k as usize;
                let o = intended[last_used].1;
                (
                    h.hitsound,
                    h.sample.normal_set,
                    h.sample.addition_set,
                    h.sample.custom_index,
                ) = (
                    o.hitsound,
                    o.sample.normal_set,
                    o.sample.addition_set,
                    o.sample.custom_index,
                );
            }
            objects.push(h);
            pos.push(centre);
        }
        beat += 1;
        let step = beat_length_at(&bm.timing_points, t, false);
        // shortcut: stable never leaves this loop on a map whose beat length here is 0 or less; such a map ends its circles here
        if step.is_nan() || step <= 0.0 {
            break;
        }
        t += step;
    }
    let mut out = bm.clone();
    out.file_order = (0..objects.len()).collect();
    out.hit_objects = objects;
    out.general.insert("StackLeniency".into(), "0".into());
    out.target = Some(std::sync::Arc::new(Target { pos, rng }));
    out
}

/// Whether `p` lies within 2.5 radii (less 10 % per retry) of one of the 5 circles before the last one placed (stable skips the last).
fn close_to_recent(pos: &[(f32, f32)], p: (f32, f32), tries: i32, radius: f32) -> bool {
    let lim = 2.5f32 * (1.0 - tries as f32 / 10.0);
    (1..=5).take_while(|k| pos.len() > *k).any(|k| {
        let q = pos[pos.len() - k - 1];
        ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt() < radius * lim
    })
}

/// .NET's `List.BinarySearch` over the map's objects (by start time, new-combo objects first among equal times).
fn binary_search(list: &[(i32, &HitObject)], time: i32, new_combo: bool) -> Result<usize, usize> {
    let (mut lo, mut hi) = (0isize, list.len() as isize - 1);
    while lo <= hi {
        let mid = lo + ((hi - lo) >> 1);
        let o = list[mid as usize].1;
        let c = if o.time == time {
            new_combo.cmp(&o.new_combo)
        } else {
            o.time.cmp(&time)
        };
        match c {
            std::cmp::Ordering::Equal => return Ok(mid as usize),
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid - 1,
        }
    }
    Err(lo as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circles_on_every_beat_outside_breaks() {
        let bm = crate::parse("osu file format v14\n[Events]\n2,2900,3700\n[TimingPoints]\n1000,500,4,1,0,60,1,0\n[HitObjects]\n256,192,1000,1,0,0:0:0:0:\n256,192,2000,1,2,0:0:0:0:\n256,192,5000,1,8,0:0:0:0:\n");
        let tp = generate(&bm, 0, 1234, 768);
        let times: Vec<i32> = tp.hit_objects.iter().map(|h| h.time).collect();
        // beats 1000..4500, the break (2900..3700) takes 3000 and 3500
        assert_eq!(times, [1000, 1500, 2000, 2500, 4000, 4500]);
        let tg = tp.target.as_ref().unwrap();
        assert!(tg
            .pos
            .iter()
            .all(|p| (0.0..=512.0).contains(&p.0) && (-10.0..=374.0).contains(&p.1)));
        assert!(tp.hit_objects[0].new_combo && !tp.hit_objects[1].new_combo);
        // the first object never lends its sounds; 2000 takes the whistle of the object at 2000, 4000 / 4500 keep it (already used)
        assert_eq!(
            tp.hit_objects
                .iter()
                .map(|h| h.hitsound)
                .collect::<Vec<_>>(),
            [0, 0, 2, 0, 0, 0]
        );
        // the same seed gives the same circles
        assert_eq!(generate(&bm, 0, 1234, 768).target.unwrap().pos, tg.pos);
    }

    #[test]
    fn scoring_and_the_first_miss() {
        use crate::judge::{auto_inputs, judge, Opts, Session};
        let bm = crate::parse("osu file format v14\n[TimingPoints]\n1000,500,4,1,0,60,1,0\n[HitObjects]\n256,192,1000,1,0,0:0:0:0:\n256,192,5000,1,0,0:0:0:0:\n");
        let tp = generate(&bm, 0, 7, 480);
        let n = tp.hit_objects.len() as i32;
        // Auto aims dead centre: every hit is a 300 with accuracy 1, worth 300 × 120 BPM / 120
        let j = judge(&tp, 0, &auto_inputs(&tp, 0, 0));
        let last = j.events.last().unwrap();
        assert_eq!(
            (last.n300, last.combo, last.score, last.hp),
            (n, n, 300 * n, 200.0)
        );
        assert_eq!(j.accuracy_at(i32::MAX), 100.0);
        assert_eq!(j.target.as_ref().unwrap().len(), n as usize);
        // no input: the first miss ends the play (counted nowhere); with No Fail each miss is counted
        let mut s = Session::new(&tp, 0, Opts::default());
        s.replay = true;
        s.advance_to(s.t_end);
        assert_eq!((s.target_ended(), s.events().len()), (Some(1000 + 151), 0));
        let j = judge(&tp, 1, &[]);
        assert_eq!(j.events.last().unwrap().miss, n);
    }
}
