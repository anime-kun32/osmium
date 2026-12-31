//! osu!catch, ported from stable: the objects a map turns into (fruits, droplets, tiny droplets, bananas; an osu! map converts the
//! same way), Hard Rock's spacing warp, hyperdashes, the catcher's width, judging, score, HP and the Auto replay.
pub mod judge;

use crate::{difficulty, slider::SliderInfo, Beatmap, Kind};

/// The playfield is 512 osu!px wide; the catcher's plate sits at y 340.
pub const WIDTH: f32 = 512.0;
pub const PLATE_Y: f32 = 340.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatchKind {
    Fruit,
    Droplet,
    TinyDroplet,
    Banana,
}

/// A sound as the object keeps it: hit-sound flags, sample set and addition set (0 = the timing point's).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sound {
    pub hitsound: i32,
    pub set: i32,
    pub addition: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CatchObject {
    pub kind: CatchKind,
    pub start: i32,
    /// osu!px, 0..512
    pub x: f32,
    /// starts a combo for scoring (the object before it ends one); set after breaks too
    pub new_combo: bool,
    /// ends a combo for the catcher's plate (a throw / drop of the caught fruit)
    pub last_in_combo: bool,
    /// the object a hyperdash from this one leads to (index in the object list)
    pub hyper: Option<usize>,
    /// how far short of needing a hyperdash the jump to the next object is (osu!px)
    pub hyper_distance: f32,
    /// fruit texture: 0 pear, 1 grapes, 2 apple, 3 orange (droplets and bananas have their own)
    pub fruit: u8,
    /// combo colour index (`ComboColours[colour % count]`; bananas take a random yellow instead)
    pub colour: usize,
    /// a banana's starting scale (it shrinks to 0.6 as it falls) and its count within the shower (its sound's pitch)
    pub banana_scale: f32,
    pub banana_index: i32,
    /// a droplet's starting rotation (radians)
    pub rotation: f32,
    /// the beatmap object it came from; `own_sample`: a plain circle's fruit, which keeps its custom set, volume and file
    pub source: usize,
    pub own_sample: bool,
    pub sound: Sound,
}

impl CatchObject {
    fn new(
        kind: CatchKind,
        start: i32,
        x: f32,
        new_combo: bool,
        source: usize,
        sound: Sound,
        fruit: u8,
    ) -> Self {
        Self {
            kind,
            start,
            x: x.clamp(0.0, WIDTH),
            new_combo,
            last_in_combo: false,
            hyper: None,
            hyper_distance: 0.0,
            fruit,
            colour: 0,
            banana_scale: 1.0,
            banana_index: 0,
            rotation: 0.0,
            source,
            own_sample: false,
            sound,
        }
    }
    pub fn hyperdash(&self) -> bool {
        self.hyper.is_some()
    }
}

/// The xorshift generator stable's catch converter uses (`FastRandom`, seeded 1337).
#[derive(Clone)]
struct XorShift {
    x: u32,
    y: u32,
    z: u32,
    w: u32,
    bits: u32,
    bit: u32,
}

impl XorShift {
    fn new(seed: i32) -> Self {
        Self {
            x: seed as u32,
            y: 842502087,
            z: 3579807591,
            w: 273326509,
            bits: 0,
            bit: 32,
        }
    }
    fn step(&mut self) -> u32 {
        let t = self.x ^ (self.x << 11);
        (self.x, self.y, self.z) = (self.y, self.z, self.w);
        self.w = self.w ^ (self.w >> 19) ^ (t ^ (t >> 8));
        self.w
    }
    fn next_double(&mut self) -> f64 {
        4.656612873077393E-10 * (0x7FFF_FFFF & self.step()) as i32 as f64
    }
    fn next(&mut self, lo: i32, hi: i32) -> i32 {
        let v = self.step();
        let range = hi - lo;
        if range < 0 {
            return lo
                + (2.3283064365386963E-10 * v as f64 * (hi as i64 - lo as i64) as f64) as i32;
        }
        lo + (4.656612873077393E-10 * (0x7FFF_FFFF & v) as i32 as f64 * range as f64) as i32
    }
    fn next_bool(&mut self) -> bool {
        if self.bit == 32 {
            self.bits = self.step();
            self.bit = 1;
            return self.bits & 1 == 1;
        }
        self.bit += 1;
        self.bits >>= 1;
        self.bits & 1 == 1
    }
}

/// The catcher's width (osu!px) for the map's circle size: 305 × its sprite ratio × 0.7, in single precision like stable (which goes
/// through the window's playfield size, so its height moves the last bits).
pub fn catcher_width(bm: &Beatmap, mods: i32, window_height: u32) -> f32 {
    let cs = bm.difficulty.get("CircleSize").copied().unwrap_or(5.0);
    let ratio = window_height as f32 / 480.0;
    let width = 512.0f32 * ratio;
    let display =
        ((width / 8.0) as f64 * (1.0 - 0.699999988079071 * difficulty::cs_scale(cs, mods))) as f32;
    305.0 / (384.0 * ratio / 384.0) * (display / 128.0) * 0.7
}

/// The map's catch objects with `mods` (Hard Rock warps the spacing), in stable's order (by start time, ties in creation order), with
/// hyperdashes for a catcher `catcher_width` wide. `combo_colours`: how many combo colours the play has (bananas draw one at random).
/// Err: stable's loader throws (a slider over a minute long).
pub fn objects(
    bm: &Beatmap,
    mods: i32,
    catcher_width: f32,
    combo_colours: usize,
) -> Result<Vec<CatchObject>, String> {
    let mut f = Factory {
        rng: XorShift::new(1337),
        last_x: 0.0,
        last_time: 0,
        fruit: 0,
        hard_rock: mods & difficulty::HARD_ROCK != 0,
        colours: combo_colours,
    };
    let catch_native = bm
        .general
        .get("Mode")
        .and_then(|m| m.trim().parse::<i32>().ok())
        == Some(2);
    // per-end sample sets apply unless this is an old catch map
    let edge_sets = !catch_native || bm.format_version >= 14;
    let mut list: Vec<CatchObject> = vec![];
    let order: Vec<usize> = if bm.file_order.len() == bm.hit_objects.len() {
        bm.file_order.clone()
    } else {
        (0..bm.hit_objects.len()).collect()
    };
    // stable's loader forces a new combo while nothing was added yet or the last object added was a banana (a hold adds nothing, nor does
    // an empty shower)
    let mut forced = true;
    for i in order {
        let h = &bm.hit_objects[i];
        let nc = h.file_new_combo || forced;
        let made = match &h.kind {
            Kind::Circle => {
                let x = f.warp(h.x as f32, h.time);
                let mut o = CatchObject::new(
                    CatchKind::Fruit,
                    h.time,
                    x,
                    nc,
                    i,
                    Sound {
                        hitsound: h.hitsound,
                        set: h.sample.normal_set,
                        addition: h.sample.addition_set,
                    },
                    f.next_fruit(),
                );
                o.own_sample = true;
                vec![(o, true)]
            }
            Kind::Slider { points, .. } => {
                let fruit = f.next_fruit();
                let out = f.slider(bm, i, fruit, edge_sets, nc)?;
                // stable remembers the last control point (not the path's end) and the start time (its end isn't known yet)
                f.last_x = points.last().map_or(h.x, |p| p.0) as f32;
                f.last_time = h.time;
                out
            }
            Kind::Spinner { end_time } => f.spinner(h.time, *end_time, i),
            Kind::Hold { .. } => vec![],
        };
        if let Some(last) = made.last() {
            forced = last.0.kind == CatchKind::Banana
        }
        for (o, nc_type) in made {
            insert(&mut list, o, nc_type)
        }
    }
    // after a break the next object starts a combo; the colour index moves on at each object that was made as a combo start
    let (mut brk, mut colour) = (0usize, 0usize);
    let n = list.len();
    for o in list.iter_mut() {
        while brk < bm.breaks.len() && bm.breaks[brk].1 < o.start {
            brk += 1;
            o.new_combo = true
        }
        if o.colour == usize::MAX {
            colour += 1
        }
        if o.kind != CatchKind::Banana {
            o.colour = colour
        }
    }
    if n > 0 {
        list[n - 1].last_in_combo = true
    }
    hyperdash(&mut list, catcher_width);
    Ok(list)
}

/// stable's insert: after every object starting at the same time; a combo start marks the object before its binary-search slot as
/// the end of a combo. `nc_type`: made as a combo start (the colour advances; held in `colour` until the colour pass).
fn insert(list: &mut Vec<CatchObject>, mut o: CatchObject, nc_type: bool) {
    // .NET BinarySearch with stable's compare: start time, then combo starts first
    let key = |x: &CatchObject| (x.start, !x.new_combo);
    let (mut lo, mut hi) = (0i32, list.len() as i32 - 1);
    let mut at = None;
    while lo <= hi {
        let mid = lo + ((hi - lo) >> 1);
        match key(&list[mid as usize]).cmp(&key(&o)) {
            std::cmp::Ordering::Equal => {
                at = Some(mid as usize);
                break;
            }
            std::cmp::Ordering::Less => lo = mid + 1,
            _ => hi = mid - 1,
        }
    }
    let mut num = at.unwrap_or(lo as usize);
    if o.new_combo && num > 0 {
        list[num - 1].last_in_combo = true
    }
    while num < list.len() && list[num].start == o.start {
        num += 1
    }
    if nc_type {
        o.colour = usize::MAX
    }
    list.insert(num, o);
}

/// stable's hyperdash pass: from each fruit or droplet to the next one (bananas and tiny droplets skipped), a jump the catcher can't
/// make walking (half its width of reach, less what the last jump in the same direction used up) at dash speed is a hyperdash.
fn hyperdash(list: &mut [CatchObject], catcher_width: f32) {
    let n = list.len();
    let half = catcher_width / 2.0;
    let (mut last_dir, mut reach) = (0, half);
    let skip = |o: &CatchObject| matches!(o.kind, CatchKind::Banana | CatchKind::TinyDroplet);
    let mut i = 0usize;
    while n > 0 && i < n - 1 {
        if !skip(&list[i]) {
            let cur = i;
            let mut next = i + 1;
            while skip(&list[next]) {
                i += 1;
                if i == n - 1 {
                    break;
                }
                next = i + 1
            }
            let dir = if list[next].x > list[cur].x { 1 } else { -1 };
            // (the catcher's end time is its start: fruits have no length)
            let time = (list[next].start - list[cur].start) as f32 - 4.1666665;
            let dist =
                (list[next].x - list[cur].x).abs() - if last_dir == dir { reach } else { half };
            if time < dist {
                if list[cur].hyper.is_none() {
                    list[cur].hyper_distance = 0.0;
                    list[cur].hyper = Some(next)
                }
                reach = half;
            } else {
                list[cur].hyper_distance = time - dist;
                reach = (time - dist).clamp(0.0, half);
            }
            last_dir = dir;
        }
        i += 1;
    }
}

struct Factory {
    rng: XorShift,
    last_x: f32,
    last_time: i32,
    fruit: u8,
    hard_rock: bool,
    colours: usize,
}

impl Factory {
    fn next_fruit(&mut self) -> u8 {
        let f = self.fruit;
        self.fruit = (self.fruit + 1) % 4;
        f
    }

    /// Hard Rock's spacing warp of a circle's x: a stack (same x as the last object) is nudged up to 20 px, a short jump is doubled.
    fn warp(&mut self, x: f32, time: i32) -> f32 {
        if !self.hard_rock {
            return x;
        }
        if self.last_x == 0.0 {
            (self.last_x, self.last_time) = (x, time);
            return x;
        }
        let d = self.last_x - x;
        let dt = time - self.last_time;
        if dt > 1000 {
            (self.last_x, self.last_time) = (x, time);
            return x;
        }
        let mut x = x;
        if d == 0.0 {
            let right = self.rng.next_bool();
            let off = 20.min(self.rng.next(0, dt / 4)) as f32;
            if right {
                if x + off <= WIDTH {
                    x += off
                } else {
                    x -= off
                }
            } else if x - off >= 0.0 {
                x -= off
            } else {
                x += off
            }
            // (stable keeps the old reference here)
            return x;
        }
        if d.abs() < (dt / 3) as f32 {
            if d > 0.0 {
                if x - d > 0.0 {
                    x -= d
                }
            } else if x - d < WIDTH {
                x -= d
            }
        }
        (self.last_x, self.last_time) = (x, time);
        x
    }

    /// A slider's fruits: its head, droplets on its ticks, a fruit at each repeat and at its end, tiny droplets between.
    fn slider(
        &mut self,
        bm: &Beatmap,
        i: usize,
        fruit: u8,
        edge_sets: bool,
        new_combo: bool,
    ) -> Result<Vec<(CatchObject, bool)>, String> {
        let h = &bm.hit_objects[i];
        let Kind::Slider {
            slides,
            edge_hitsounds,
            edge_sets: sets,
            ..
        } = &h.kind
        else {
            return Ok(vec![]);
        };
        let Some(sl) = SliderInfo::new(bm, i) else {
            return Ok(vec![]);
        };
        let (start, end) = (h.time, sl.end_time);
        if end - start > 60000 {
            return Err("slider is too long (over 1 minute)".into());
        }
        let segments = (*slides).max(1);
        let unified = edge_hitsounds.is_empty();
        let edge_sound = |k: usize| {
            if unified {
                h.hitsound
            } else {
                edge_hitsounds.get(k).copied().unwrap_or(h.hitsound)
            }
        };
        let info = |k: i32| edge_info(bm, h, &sl, segments, k);
        let start_pos = (h.x as f32, h.y as f32);
        let path_end = *sl.path.last().unwrap_or(&start_pos);
        let end_pos = if segments % 2 == 1 {
            path_end
        } else {
            start_pos
        };
        let pts = &sl.score_points;
        // the repeat times: every (points / passes)-th point but the last
        let per = pts.len() as i32 / segments;
        let repeats: Vec<i32> = if per > 0 {
            (0..pts.len().saturating_sub(1))
                .filter(|&k| (k as i32 + 1) % per == 0)
                .map(|k| pts[k])
                .collect()
        } else {
            vec![]
        };
        let at = |t: i32| ball_at(&sl, segments, start_pos, t);
        let mut out = vec![];
        let mut head = CatchObject::new(
            CatchKind::Fruit,
            start,
            start_pos.0,
            new_combo,
            i,
            Sound {
                hitsound: edge_sound(0),
                ..Default::default()
            },
            fruit,
        );
        if edge_sets {
            (head.sound.set, head.sound.addition) = info(0)
        } else {
            head.sound.addition = sets
                .first()
                .map(|s| s.1)
                .filter(|&a| a != 0)
                .unwrap_or(h.sample.addition_set)
        }
        out.push((head, true));
        let (mut prev, mut edge) = (start, 1);
        for (k, &t) in pts.iter().enumerate() {
            if t - start > 60000 {
                break;
            }
            if t - prev > 80 {
                let mut step = (t - prev) as f32;
                while step > 100.0 {
                    step /= 2.0
                }
                let mut tt = prev as f32 + step;
                while tt < t as f32 {
                    let p = at(tt as i32);
                    let off = self.rng.next(-20, 20) as f32;
                    out.push((
                        CatchObject::new(
                            CatchKind::TinyDroplet,
                            tt as i32,
                            p.0 + off,
                            false,
                            i,
                            Sound {
                                hitsound: h.hitsound,
                                ..Default::default()
                            },
                            fruit,
                        ),
                        false,
                    ));
                    tt += step;
                }
            }
            prev = t;
            if k + 1 >= pts.len() {
                continue;
            }
            if let Ok(r) = repeats.binary_search(&t) {
                let mut o = CatchObject::new(
                    CatchKind::Fruit,
                    t,
                    if r % 2 == 1 { start_pos.0 } else { path_end.0 },
                    false,
                    i,
                    Sound {
                        hitsound: edge_sound(r + 1),
                        ..Default::default()
                    },
                    fruit,
                );
                if edge_sets {
                    (o.sound.set, o.sound.addition) = info(edge)
                }
                out.push((o, false));
                edge += 1;
            } else {
                let mut o = CatchObject::new(
                    CatchKind::Droplet,
                    t,
                    at(t).0,
                    false,
                    i,
                    Sound {
                        hitsound: h.hitsound,
                        ..Default::default()
                    },
                    fruit,
                );
                o.rotation = (self.rng.next_double() * 2.0) as f32;
                out.push((o, false));
            }
        }
        let last = if unified { 0 } else { edge_hitsounds.len() - 1 };
        let mut tail = CatchObject::new(
            CatchKind::Fruit,
            end,
            end_pos.0,
            false,
            i,
            Sound {
                hitsound: edge_sound(last),
                ..Default::default()
            },
            fruit,
        );
        if edge_sets {
            (tail.sound.set, tail.sound.addition) = info(sets.len() as i32 - 1)
        } else {
            // (stable reads the second entry: a list of one throws and the map can't load)
            if sets.len() == 1 {
                return Err("slider edge sample sets out of range".into());
            }
            tail.sound.addition = sets
                .get(1)
                .map(|s| s.1)
                .filter(|&a| a != 0)
                .unwrap_or(h.sample.addition_set)
        }
        out.push((tail, false));
        Ok(out)
    }

    /// A spinner's banana shower: one banana per (duration halved until ≤ 100 ms) from start through end, at random x.
    fn spinner(&mut self, start: i32, end: i32, i: usize) -> Vec<(CatchObject, bool)> {
        let mut step = (end - start) as f32;
        while step > 100.0 {
            step /= 2.0
        }
        if step <= 0.0 {
            return vec![];
        }
        let (mut out, mut t, mut n) = (vec![], start as f32, 0);
        while t <= end as f32 {
            let x = self.rng.next(0, 512) as f32;
            let _kind = self.rng.next(0, 1);
            let mut o = CatchObject::new(
                CatchKind::Banana,
                t as i32,
                x,
                false,
                i,
                Sound::default(),
                0,
            );
            o.banana_scale = (self.rng.next_double() as f32) * 1.6 + 0.6;
            // (a combo colour is drawn, then replaced by one of the banana yellows when the colours are assigned)
            if self.colours > 0 {
                self.rng.next(0, self.colours as i32);
            }
            o.banana_index = n;
            out.push((o, false));
            t += step;
            n += 1;
        }
        out
    }
}

/// stable's slider position by time for catch (`(t − start) / pass length`, ping-ponged, along the path); outside the span the start.
fn ball_at(sl: &SliderInfo, segments: i32, start: (f32, f32), t: i32) -> (f32, f32) {
    if t < sl.start || t > sl.end_time {
        return start;
    }
    let mut k = (t - sl.start) as f32 / ((sl.end_time - sl.start) as f32 / segments as f32);
    k = if k % 2.0 >= 1.0 {
        1.0 - k % 1.0
    } else {
        k % 1.0
    };
    sl.at_distance((sl.length * k as f64) as f32)
}

/// stable's slider edge sound sets (`GetHitSoundInfo`): the edge's own sets (a v14+ head keeps a None set), None resolved at the
/// timing point 5 ms after the edge; the addition set defaults to the set.
fn edge_info(
    bm: &Beatmap,
    h: &crate::HitObject,
    sl: &SliderInfo,
    segments: i32,
    k: i32,
) -> (i32, i32) {
    let Kind::Slider {
        edge_hitsounds,
        edge_sets,
        ..
    } = &h.kind
    else {
        return (0, 0);
    };
    let unified = edge_hitsounds.is_empty();
    let pts = &sl.score_points;
    let per = pts.len() as i32 / segments;
    let repeat_time = |r: i32| {
        if per > 0 {
            (0..pts.len().saturating_sub(1))
                .filter(|&j| (j as i32 + 1) % per == 0)
                .nth(r as usize)
                .map(|j| pts[j])
        } else {
            None
        }
    };
    let (at, mut set, mut add) = if k == 0 {
        let (s, a) = if unified {
            (h.sample.normal_set, h.sample.addition_set)
        } else {
            let e = edge_sets.first().copied();
            (
                e.map(|e| e.0)
                    .filter(|&s| bm.format_version >= 14 || s != 0)
                    .unwrap_or(h.sample.normal_set),
                e.map_or(h.sample.addition_set, |e| e.1),
            )
        };
        (h.time + 5, s, a)
    } else {
        let at = if k < segments && k != -1 {
            repeat_time(k - 1).unwrap_or(sl.end_time) + 5
        } else {
            sl.end_time + 5
        };
        let (s, a) = if unified {
            (h.sample.normal_set, h.sample.addition_set)
        } else {
            edge_sets
                .get(k as usize)
                .copied()
                .map_or((h.sample.normal_set, h.sample.addition_set), |e| e)
        };
        (at, s, a)
    };
    let tp = bm
        .timing_points
        .iter()
        .rev()
        .find(|p| p.time <= at as f64)
        .or(bm.timing_points.first());
    if set == 0 {
        set = tp.map_or(1, |p| p.sample_set)
    }
    if add == 0 {
        add = set
    }
    (set, add)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xorshift_bool_uses_bits_in_order() {
        let mut a = XorShift::new(1337);
        let w = XorShift::new(1337).step();
        let bits: Vec<bool> = (0..32).map(|_| a.next_bool()).collect();
        assert!(bits
            .iter()
            .enumerate()
            .all(|(k, &b)| b == ((w >> k) & 1 == 1)));
    }

    #[test]
    fn slider_makes_head_droplets_and_tail() {
        let bm = crate::parse("osu file format v14\n[General]\nMode: 2\n[Difficulty]\nSliderMultiplier:1\nSliderTickRate:2\n[TimingPoints]\n0,1000,4,1,0,100,1,0\n[HitObjects]\n0,192,0,2,0,L|200:192,1,200\n");
        let o = objects(&bm, 0, 100.0, 4).unwrap();
        let kinds: Vec<_> = o.iter().map(|o| o.kind).collect();
        assert_eq!(kinds.first(), Some(&CatchKind::Fruit));
        assert_eq!(kinds.last(), Some(&CatchKind::Fruit));
        assert!(kinds.contains(&CatchKind::Droplet) && kinds.contains(&CatchKind::TinyDroplet));
        assert!(o.windows(2).all(|w| w[0].start <= w[1].start));
    }
}
