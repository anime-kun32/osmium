//! Note stacking for osmium!standard, ported from stable's HitObjectManager
//! (new algorithm for format v>5, old algorithm for v<=5).
//! Returns each object's stack count; the drawn position is `pos - count * (offset, offset)`, offset = radius / 10.
use crate::{difficulty, slider::SliderInfo, Beatmap, Kind};

#[derive(Clone, Copy, PartialEq)]
enum T { Circle, Slider, Spinner }

struct O { t: T, pos: (f32, f32), end_pos: (f32, f32), start: i32, end: i32 }

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 { (((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)) as f32).sqrt() }

/// `threshold` = preempt * StackLeniency (ms).
fn run(o: &[O], threshold: f32, version: i32) -> Vec<i32> {
    let n = o.len();
    let mut st = vec![0i32; n];
    if n == 0 { return st; }
    if version <= 5 {
        for i in 0..n {
            let mut end = o[i].end;
            if st[i] == 0 || o[i].t == T::Slider {
                let mut k = 0;
                let mut j = i + 1;
                while j < n && (o[j].start as f32 - threshold) <= end as f32 {
                    if dist(o[j].pos, o[i].pos) < 3.0 { st[i] += 1; end = o[j].end; }
                    else if dist(o[j].pos, o[i].end_pos) < 3.0 { k += 1; st[j] -= k; end = o[j].end; }
                    j += 1;
                }
            }
        }
        return st;
    }

    let mut hi = n - 1;
    for i in (0..n).rev() {
        let mut b = i;
        for j in i + 1..n {
            if o[b].t == T::Spinner { break; }
            if o[j].t != T::Spinner {
                if (o[j].start - o[b].end) as f32 > threshold { break; }
                if dist(o[b].pos, o[j].pos) < 3.0 || (o[b].t == T::Slider && dist(o[b].end_pos, o[j].pos) < 3.0) {
                    b = j;
                    st[j] = 0;
                }
            }
        }
        if b > hi {
            hi = b;
            if hi == n - 1 { break; }
        }
    }

    let mut low = 0usize;
    for i in (1..=hi).rev() {
        let mut cur = i;
        let mut c = i; // the object being compared (stable reassigns obj3 as it walks down the stack)
        if st[c] == 0 && o[c].t != T::Spinner {
            match o[c].t {
                T::Circle => {
                    while cur > 0 {
                        cur -= 1;
                        let p = cur;
                        if o[p].t == T::Spinner { continue; }
                        if (o[c].start - o[p].end) as f32 > threshold { break; }
                        if cur < low { st[p] = 0; low = cur; }
                        if o[p].t == T::Slider && dist(o[p].end_pos, o[c].pos) < 3.0 {
                            let d = st[c] - st[p] + 1;
                            for k in cur + 1..=i {
                                if dist(o[p].end_pos, o[k].pos) < 3.0 { st[k] -= d; }
                            }
                            break;
                        }
                        if dist(o[p].pos, o[c].pos) < 3.0 { st[p] = st[c] + 1; c = p; }
                    }
                }
                T::Slider => {
                    while cur > 0 {
                        cur -= 1;
                        let p = cur;
                        if o[p].t == T::Spinner { continue; }
                        if (o[c].start - o[p].start) as f32 > threshold { break; }
                        if dist(o[p].end_pos, o[c].pos) < 3.0 { st[p] = st[c] + 1; c = p; }
                    }
                }
                T::Spinner => {}
            }
        }
    }
    st
}

/// Stack count per hit object (osmium!standard only; other modes return zeros).
pub fn stack_heights(bm: &Beatmap, mods: i32) -> Vec<i32> {
    // stable returns early unless PlayModes.Osu
    if bm.general.get("Mode").is_some_and(|m| m.trim() != "0") { return vec![0; bm.hit_objects.len()]; }
    let d = |k: &str, def: f64| bm.difficulty.get(k).copied().unwrap_or(def);
    let ar = bm.difficulty.get("ApproachRate").copied().unwrap_or(d("OverallDifficulty", 5.0));
    let df = difficulty::compute(d("CircleSize", 5.0), d("OverallDifficulty", 5.0), ar, d("SliderMultiplier", 1.4), d("SliderTickRate", 1.0), mods);
    let leniency: f32 = bm.general.get("StackLeniency").and_then(|s| s.parse().ok()).unwrap_or(0.7);
    let threshold = df.preempt as f32 * leniency;
    let objs: Vec<O> = bm.hit_objects.iter().enumerate().filter_map(|(i, h)| {
        let pos = (h.x as f32, h.y as f32);
        Some(match &h.kind {
            Kind::Circle => O { t: T::Circle, pos, end_pos: pos, start: h.time, end: h.time },
            Kind::Slider { slides, .. } => {
                let s = SliderInfo::new(bm, i)?;
                let end_pos = if slides % 2 == 1 { *s.path.last()? } else { s.path[0] };
                O { t: T::Slider, pos, end_pos, start: h.time, end: s.end_time }
            }
            Kind::Spinner { end_time } => O { t: T::Spinner, pos, end_pos: pos, start: h.time, end: *end_time },
            Kind::Hold { .. } => return None,
        })
    }).collect();
    if objs.len() != bm.hit_objects.len() { return vec![0; bm.hit_objects.len()]; }
    run(&objs, threshold, bm.format_version)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circles(v: i32, pts: &[(f32, i32)]) -> Vec<i32> {
        let o: Vec<O> = pts.iter().map(|&(x, t)| O { t: T::Circle, pos: (x, 0.0), end_pos: (x, 0.0), start: t, end: t }).collect();
        run(&o, 400.0, v)
    }

    #[test]
    fn same_position_chain_new_and_old() {
        // later notes sit at the base; earlier ones are pushed up-left: stack counts descend toward the last note
        assert_eq!(circles(14, &[(10.0, 0), (10.0, 100), (10.0, 200)]), vec![2, 1, 0]);
        // old algorithm counts later overlapping notes against the first
        assert_eq!(circles(5, &[(10.0, 0), (10.0, 100), (10.0, 200)]), vec![2, 1, 0]);
    }

    #[test]
    fn far_in_time_or_space_not_stacked() {
        assert_eq!(circles(14, &[(10.0, 0), (10.0, 5000)]), vec![0, 0]);
        assert_eq!(circles(14, &[(10.0, 0), (300.0, 100)]), vec![0, 0]);
    }
}
