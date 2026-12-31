//! Note stacking for osu!standard, ported from stable's HitObjectManager
//! (new algorithm for format v>5, old algorithm for v<=5).
//! Returns each object's stack count; the drawn position is `pos - count * (offset, offset)`, offset = radius / 10.
use crate::{difficulty, slider::SliderInfo, Beatmap, Kind};

#[derive(Clone, Copy, PartialEq)]
enum T {
    Circle,
    Slider,
    Spinner,
}

/// `end_pos` is where the ball stops (the curve start after an even pass count); `path_end` the curve's last point,
/// which is what the old algorithm compares against.
struct O {
    t: T,
    pos: (f32, f32),
    end_pos: (f32, f32),
    path_end: (f32, f32),
    start: f64,
    end: f64,
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// `threshold` = preempt * StackLeniency (ms). `lazer`: osu!(lazer)'s variant (time gaps compared in double precision, and the old
/// algorithm going on from a stacked object's start rather than its end).
fn run(o: &[O], threshold: f32, version: i32, lazer: bool) -> Vec<i32> {
    // a time gap over the threshold: stable's in whole ms as a float, lazer's as it is
    let over = |gap: f64| {
        if lazer {
            gap > threshold as f64
        } else {
            gap as i32 as f32 > threshold
        }
    };
    let n = o.len();
    let mut st = vec![0i32; n];
    if n == 0 {
        return st;
    }
    if version <= 5 {
        for i in 0..n {
            let mut end = o[i].end;
            if st[i] == 0 || o[i].t == T::Slider {
                let mut k = 0;
                let mut j = i + 1;
                while j < n
                    && if lazer {
                        o[j].start - threshold as f64 <= end
                    } else {
                        (o[j].start as i32 as f32 - threshold) <= end as i32 as f32
                    }
                {
                    let next = if lazer { o[j].start } else { o[j].end };
                    if dist(o[j].pos, o[i].pos) < 3.0 {
                        st[i] += 1;
                        end = next;
                    } else if dist(o[j].pos, o[i].path_end) < 3.0 {
                        k += 1;
                        st[j] -= k;
                        end = next;
                    }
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
            if o[b].t == T::Spinner {
                break;
            }
            if o[j].t != T::Spinner {
                if over(o[j].start - o[b].end) {
                    break;
                }
                if dist(o[b].pos, o[j].pos) < 3.0
                    || (o[b].t == T::Slider && dist(o[b].end_pos, o[j].pos) < 3.0)
                {
                    b = j;
                    st[j] = 0;
                }
            }
        }
        if b > hi {
            hi = b;
            if hi == n - 1 {
                break;
            }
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
                        if o[p].t == T::Spinner {
                            continue;
                        }
                        if ((o[c].start as i32 - o[p].end as i32) as f32) > threshold {
                            break;
                        }
                        if cur < low {
                            st[p] = 0;
                            low = cur;
                        }
                        if o[p].t == T::Slider && dist(o[p].end_pos, o[c].pos) < 3.0 {
                            let d = st[c] - st[p] + 1;
                            for k in cur + 1..=i {
                                if dist(o[p].end_pos, o[k].pos) < 3.0 {
                                    st[k] -= d;
                                }
                            }
                            break;
                        }
                        if dist(o[p].pos, o[c].pos) < 3.0 {
                            st[p] = st[c] + 1;
                            c = p;
                        }
                    }
                }
                T::Slider => {
                    while cur > 0 {
                        cur -= 1;
                        let p = cur;
                        if o[p].t == T::Spinner {
                            continue;
                        }
                        if over(o[c].start - o[p].start) {
                            break;
                        }
                        if dist(o[p].end_pos, o[c].pos) < 3.0 {
                            st[p] = st[c] + 1;
                            c = p;
                        }
                    }
                }
                T::Spinner => {}
            }
        }
    }
    st
}

/// Stack count per hit object (osu!standard only; other modes return zeros); with the Lazer mod as osu!(lazer) stacks.
pub fn stack_heights(bm: &Beatmap, mods: i32) -> Vec<i32> {
    if mods & crate::score::Mods::LAZER != 0 {
        return lazer_stack_heights(bm, mods);
    }
    // stable returns early unless PlayModes.Osu
    if bm.stacking_off || bm.general.get("Mode").is_some_and(|m| m.trim() != "0") {
        return vec![0; bm.hit_objects.len()];
    }
    let d = |k: &str, def: f64| bm.difficulty.get(k).copied().unwrap_or(def);
    let ar = bm
        .difficulty
        .get("ApproachRate")
        .copied()
        .unwrap_or(d("OverallDifficulty", 5.0));
    let df = difficulty::compute(
        d("CircleSize", 5.0),
        d("OverallDifficulty", 5.0),
        ar,
        d("SliderMultiplier", 1.4),
        d("SliderTickRate", 1.0),
        mods,
    );
    let leniency: f32 = bm
        .general
        .get("StackLeniency")
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(0.7)
        .clamp(0.0, 1.0);
    let threshold = df.preempt as f32 * leniency;
    let objs: Vec<O> = bm
        .hit_objects
        .iter()
        .enumerate()
        .filter_map(|(i, h)| {
            let pos = (h.x as f32, h.y as f32);
            Some(match &h.kind {
                Kind::Circle => O {
                    t: T::Circle,
                    pos,
                    end_pos: pos,
                    path_end: pos,
                    start: h.time as f64,
                    end: h.time as f64,
                },
                Kind::Slider { .. } => {
                    let s = SliderInfo::new(bm, i)?;
                    let path_end = *s.path.last()?;
                    let end_pos = if s.slides % 2 == 1 {
                        path_end
                    } else {
                        s.path[0]
                    };
                    O {
                        t: T::Slider,
                        pos,
                        end_pos,
                        path_end,
                        start: h.time as f64,
                        end: s.end_time as f64,
                    }
                }
                Kind::Spinner { end_time } => O {
                    t: T::Spinner,
                    pos,
                    end_pos: pos,
                    path_end: pos,
                    start: h.time as f64,
                    end: *end_time as f64,
                },
                // osu!'s hold circle stacks like a circle that ends at its end time
                Kind::Hold { end_time } => O {
                    t: T::Circle,
                    pos,
                    end_pos: pos,
                    path_end: pos,
                    start: h.time as f64,
                    end: *end_time as f64,
                },
            })
        })
        .collect();
    if objs.len() != bm.hit_objects.len() {
        return vec![0; bm.hit_objects.len()];
    }
    run(&objs, threshold, bm.format_version, false)
}

/// osu!(lazer)'s stacking: its sliders' ends and lengths, its approach time (whole ms) × the stack leniency.
fn lazer_stack_heights(bm: &Beatmap, mods: i32) -> Vec<i32> {
    if bm.general.get("Mode").is_some_and(|m| m.trim() != "0") {
        return vec![0; bm.hit_objects.len()];
    }
    let leniency: f32 = bm
        .general
        .get("StackLeniency")
        .and_then(|s| s.trim().parse::<f32>().ok())
        .unwrap_or(0.7);
    let threshold = crate::judge::lazer::map_preempt(bm, mods) as f32 * leniency;
    let (timing, sv) = crate::lazer_curve::control_points(bm);
    let objs: Vec<O> = bm
        .hit_objects
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let pos = (h.x as f32, h.y as f32);
            let start = h.time as f64;
            match &h.kind {
                Kind::Slider { .. } => match SliderInfo::lazer_with(bm, i, &timing, &sv) {
                    Some(s) => {
                        let l = s.lazer.as_ref().unwrap();
                        let (end_pos, path_end) = (l.curve_at(s.slides, 1.0), {
                            let p = l.path.position_at(1.0);
                            (pos.0 + p.0, pos.1 + p.1)
                        });
                        O {
                            t: T::Slider,
                            pos,
                            end_pos,
                            path_end,
                            start,
                            end: start + l.duration(s.slides),
                        }
                    }
                    None => O {
                        t: T::Circle,
                        pos,
                        end_pos: pos,
                        path_end: pos,
                        start,
                        end: start,
                    },
                },
                // (lazer's spinners sit at the centre)
                Kind::Spinner { end_time } => O {
                    t: T::Spinner,
                    pos: (256.0, 192.0),
                    end_pos: (256.0, 192.0),
                    path_end: (256.0, 192.0),
                    start,
                    end: *end_time as f64,
                },
                Kind::Hold { end_time } => O {
                    t: T::Circle,
                    pos,
                    end_pos: pos,
                    path_end: pos,
                    start,
                    end: *end_time as f64,
                },
                Kind::Circle => O {
                    t: T::Circle,
                    pos,
                    end_pos: pos,
                    path_end: pos,
                    start,
                    end: start,
                },
            }
        })
        .collect();
    run(&objs, threshold, bm.format_version, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circles(v: i32, pts: &[(f32, i32)]) -> Vec<i32> {
        let o: Vec<O> = pts
            .iter()
            .map(|&(x, t)| O {
                t: T::Circle,
                pos: (x, 0.0),
                end_pos: (x, 0.0),
                path_end: (x, 0.0),
                start: t as f64,
                end: t as f64,
            })
            .collect();
        run(&o, 400.0, v, false)
    }

    #[test]
    fn same_position_chain_new_and_old() {
        // later notes sit at the base; earlier ones are pushed up-left: stack counts descend toward the last note
        assert_eq!(
            circles(14, &[(10.0, 0), (10.0, 100), (10.0, 200)]),
            vec![2, 1, 0]
        );
        // old algorithm counts later overlapping notes against the first
        assert_eq!(
            circles(5, &[(10.0, 0), (10.0, 100), (10.0, 200)]),
            vec![2, 1, 0]
        );
    }

    #[test]
    fn far_in_time_or_space_not_stacked() {
        assert_eq!(circles(14, &[(10.0, 0), (10.0, 5000)]), vec![0, 0]);
        assert_eq!(circles(14, &[(10.0, 0), (300.0, 100)]), vec![0, 0]);
    }
}
