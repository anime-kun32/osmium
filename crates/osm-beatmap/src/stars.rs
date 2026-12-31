//! Star rating, ported from stable's osu! difficulty calculator: per-object aim, speed (with rhythm), reading and
//! flashlight strains, each summed into a skill value, combined into the star rating.
//!
//! Stable builds the objects the way its play loader does (Hard Rock flips the map while it is read, Easy / Hard Rock
//! change CS, AR and OD), computes each slider's ticks / repeats / tail before stacking (so they stay unstacked), then
//! stacks, and only then derives the per-object distances. That order is kept here.
use crate::{curve::V, difficulty, slider::SliderInfo, stacking, Beatmap, Kind};
use std::cmp::Ordering;
use std::collections::VecDeque;

pub const EASY: i32 = 2;
pub const HIDDEN: i32 = 8;
pub const HARD_ROCK: i32 = 16;
pub const DOUBLE_TIME: i32 = 64;
pub const HALF_TIME: i32 = 256;
pub const FLASHLIGHT: i32 = 1024;

/// The mods that change an osu! star rating (stable masks the rest away before it looks a rating up).
pub const OSU_MODS: i32 = EASY | HIDDEN | HARD_ROCK | DOUBLE_TIME | HALF_TIME | FLASHLIGHT;

/// The mod combinations stable rates every osu! map for: every subset of HT DT EZ HR FL HD except DT+HT and EZ+HR.
pub fn osu_mod_combinations() -> Vec<i32> {
    let mods = [HALF_TIME, DOUBLE_TIME, EASY, HARD_ROCK, FLASHLIGHT, HIDDEN];
    (0..1 << mods.len())
        .map(|bits: i32| {
            mods.iter()
                .enumerate()
                .filter(|(i, _)| bits >> i & 1 != 0)
                .fold(0, |m, (_, &b)| m | b)
        })
        .filter(|m| {
            m & (DOUBLE_TIME | HALF_TIME) != DOUBLE_TIME | HALF_TIME
                && m & (EASY | HARD_ROCK) != EASY | HARD_ROCK
        })
        .collect()
}

/// osu! star rating of `.osu` text for `mods` (only `OSU_MODS` matter). `window_height` is the game window's height:
/// stable derives the circle radius from the playfield's pixel size, which moves its last bits.
pub fn osu_from_text(text: &str, mods: i32, window_height: u32) -> f64 {
    osu(
        &crate::parse_mods(text, mods & HARD_ROCK != 0),
        mods,
        window_height,
    )
}

/// Every rating stable stores for the map (`osu_mod_combinations`), as (mods, stars) in stable's single precision.
pub fn osu_all(text: &str, window_height: u32) -> Vec<(i32, f32)> {
    let (plain, flipped) = (crate::parse(text), crate::parse_mods(text, true));
    osu_mod_combinations()
        .into_iter()
        .map(|m| {
            (
                m,
                osu(
                    if m & HARD_ROCK != 0 { &flipped } else { &plain },
                    m,
                    window_height,
                ) as f32,
            )
        })
        .collect()
}

/// osu! star rating of a map read with Hard Rock's flip exactly when `mods` has Hard Rock.
pub fn osu(bm: &Beatmap, mods: i32, window_height: u32) -> f64 {
    // (osu!.db's ratings: stable's rates whatever the custom speed)
    osu_at(bm, mods, window_height, crate::score::stable_rate(mods))
}

/// Star rating of `.osu` text in play mode `mode` (0 osu!, 1 taiko, 2 catch, 3 mania) with `mods`, played at `rate` instead of stable's
/// 1.5 / 0.75 (osmium's custom speeds).
pub fn at_rate(
    text: &str,
    mode: i32,
    mods: i32,
    rate: f64,
    window_height: u32,
    combo_colours: usize,
) -> f64 {
    let bm = crate::parse_mods(text, mode != 1 && mods & HARD_ROCK != 0);
    match mode {
        1 => crate::taiko::stars::stars_at(&bm, mods, rate),
        2 => catch_at(&bm, mods, window_height, combo_colours, rate),
        3 => mania_at(&bm, mods, rate),
        _ => osu_at(&bm, mods, window_height, rate),
    }
}

fn osu_at(bm: &Beatmap, mods: i32, window_height: u32, clock: f64) -> f64 {
    let map = prepare(bm, mods, window_height);
    if map.objects.is_empty() {
        return 0.0;
    }
    let mut d: Vec<DiffObject> = Vec::with_capacity(map.objects.len());
    for i in 1..map.objects.len() {
        let o = DiffObject::new(
            &map.objects,
            i,
            &d,
            clock,
            map.hit_window,
            map.radius,
            map.preempt,
        );
        d.push(o);
    }
    let hidden = mods & HIDDEN != 0;
    let (mut aim, mut speed, mut reading) = (
        AimSkill::default(),
        SpeedSkill::default(),
        ReadingSkill::default(),
    );
    let mut fl = (mods & FLASHLIGHT != 0).then(StrainPeaks::default);
    for i in 0..d.len() {
        let a = At {
            d: &d,
            objs: &map.objects,
            i,
        };
        aim.process(&a);
        speed.process(&a);
        reading.process(&a, hidden);
        if let Some(f) = &mut fl {
            f.process_flashlight(&a, hidden)
        }
    }
    let aim = aim.difficulty_value().powf(0.63) * 0.02275;
    let speed = weighted_sum(speed.values, 20.0).sqrt() * 0.0675;
    let reading = reading.difficulty_value().sqrt() * 0.0675;
    let fl = fl.map_or(0.0, |f| {
        flashlight_value(f, map.objects.len()).sqrt() * 0.0675
    });
    let (aim, speed, reading, fl) = (
        4.0 * cube(aim),
        4.0 * cube(speed),
        4.0 * cube(reading),
        25.0 * pow_i(fl, 2),
    );
    let mechanical = if reading <= 0.0 {
        fl
    } else if fl <= 0.0 {
        reading
    } else {
        norm(1.1, &[reading, fl * clamp(fl / reading, 0.25, 1.0)])
    };
    (norm(1.1, &[aim, speed, mechanical]) * 1.12).powf(1.0 / 3.0)
}

// ---- objects as the calculator's hit-object manager holds them -------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Circle,
    Slider,
    Spinner,
}

#[derive(Clone, Copy, PartialEq)]
enum Nested {
    Head,
    Tick,
    Repeat,
    Tail,
}

struct SliderParts {
    /// the curve after stacking moved it (its cumulative lengths are the unstacked ones, as in stable)
    path: SliderInfo,
    /// unstacked head position
    base: V,
    /// pixel length (the file's, or the curve's when the file says 0)
    length: f64,
    /// end time − start time
    duration: i32,
    slides: i32,
    /// head, ticks / repeats per pass, tail: kind, time, unstacked position
    nested: Vec<(Nested, f64, V)>,
    repeats: usize,
}

struct Object {
    shape: Shape,
    start: i32,
    end: i32,
    pos: V,
    end_pos: V,
    slider: Option<SliderParts>,
}

struct Prepared {
    objects: Vec<Object>,
    radius: f32,
    preempt: i32,
    hit_window: f64,
}

impl SliderParts {
    /// stable's `RelativePositionAtProgression`: a point of the (stacked) curve minus the UNSTACKED head
    fn relative_at(&self, progress: f64) -> V {
        let (x, y) = self
            .path
            .at_distance((clamp(progress, 0.0, 1.0) * self.length) as f32);
        V(x, y) - self.base
    }
}

fn prepare(bm: &Beatmap, mods: i32, window_height: u32) -> Prepared {
    let d = |k: &str, def: f64| bm.difficulty.get(k).copied().unwrap_or(def);
    let (cs, od) = (d("CircleSize", 5.0), d("OverallDifficulty", 5.0));
    let df = difficulty::compute(
        cs,
        od,
        d("ApproachRate", od),
        d("SliderMultiplier", 1.4),
        d("SliderTickRate", 1.0),
        mods,
    );
    let radius = difficulty::hit_object_radius(difficulty::cs_scale(cs, mods), window_height);
    let offset = radius / 10.0;
    let stacks = stacking::stack_heights(bm, mods);
    let objects = bm
        .hit_objects
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let base = V(h.x as f32, h.y as f32);
            let pos = base - V(offset, offset) * stacks[i] as f32;
            let change = pos - base;
            match &h.kind {
                Kind::Slider { .. } => match SliderInfo::new(bm, i) {
                    Some(info) if info.path.len() > 1 => {
                        let tail = *if info.slides % 2 == 1 {
                            info.path.last().unwrap()
                        } else {
                            &info.path[0]
                        };
                        let tail = V(tail.0, tail.1);
                        let nested = nested_objects(&info, base, tail, h.time);
                        let per_pass = info.score_points.len() / info.slides as usize;
                        let repeats = if per_pass == 0 {
                            0
                        } else {
                            (0..info.score_points.len() - 1)
                                .filter(|k| (k + 1) % per_pass == 0)
                                .count()
                        };
                        let mut path = info.clone();
                        for p in &mut path.path {
                            *p = (p.0 + change.0, p.1 + change.1)
                        }
                        let parts = SliderParts {
                            length: info.length,
                            duration: info.end_time - h.time,
                            slides: info.slides,
                            path,
                            base,
                            nested,
                            repeats,
                        };
                        Object {
                            shape: Shape::Slider,
                            start: h.time,
                            end: info.end_time,
                            pos,
                            end_pos: tail + change,
                            slider: Some(parts),
                        }
                    }
                    // shortcut: a slider without a curve (stable keeps it with odd defaults) counts as a circle, fix if one is ever met
                    _ => Object {
                        shape: Shape::Circle,
                        start: h.time,
                        end: h.time,
                        pos,
                        end_pos: pos,
                        slider: None,
                    },
                },
                Kind::Spinner { end_time } => Object {
                    shape: Shape::Spinner,
                    start: h.time,
                    end: *end_time,
                    pos,
                    end_pos: pos,
                    slider: None,
                },
                Kind::Hold { end_time } => Object {
                    shape: Shape::Circle,
                    start: h.time,
                    end: *end_time,
                    pos,
                    end_pos: pos,
                    slider: None,
                },
                Kind::Circle => Object {
                    shape: Shape::Circle,
                    start: h.time,
                    end: h.time,
                    pos,
                    end_pos: pos,
                    slider: None,
                },
            }
        })
        .collect();
    Prepared {
        objects,
        radius,
        preempt: df.preempt,
        hit_window: difficulty::difficulty_range(od, 80.0, 50.0, 20.0, mods).floor() - 0.5,
    }
}

/// The slider's head, ticks, repeats and tail as stable's slider event generator lays them out (its legacy last tick
/// is generated but not kept), on the unstacked curve.
fn nested_objects(info: &SliderInfo, base: V, tail: V, start: i32) -> Vec<(Nested, f64, V)> {
    let at = |p: f64| {
        let (x, y) = info.at_distance((clamp(p, 0.0, 1.0) * info.length) as f32);
        base + (V(x, y) - base)
    };
    let velocity = info.velocity / 1000.0;
    let slides = info.slides;
    let span =
        (start as f64 + slides as f64 * info.length / velocity - start as f64) / slides as f64;
    let max_length = info.length.min(100000.0);
    let tick_distance = clamp(info.tick_distance, 0.0, max_length);
    let min_from_end = velocity * 10.0;
    let mut out = vec![(Nested::Head, start as f64, base)];
    if tick_distance != 0.0 {
        for s in 0..slides {
            let span_start = start as f64 + s as f64 * span;
            let reversed = s % 2 == 1;
            let mut ticks = vec![];
            let mut d = tick_distance;
            while d <= max_length && d < max_length - min_from_end {
                let p = d / max_length;
                ticks.push((
                    Nested::Tick,
                    span_start + if reversed { 1.0 - p } else { p } * span,
                    at(p),
                ));
                d += tick_distance;
            }
            if reversed {
                ticks.reverse()
            }
            out.extend(ticks);
            if s < slides - 1 {
                out.push((
                    Nested::Repeat,
                    start as f64 + (s + 1) as f64 * span,
                    at(((s + 1) % 2) as f64),
                ))
            }
        }
    }
    out.push((Nested::Tail, start as f64 + slides as f64 * span, tail));
    out
}

// ---- per-object difficulty values ---------------------------------------------------------------------------------

struct DiffObject {
    /// index into the map's objects
    obj: usize,
    last: usize,
    delta: f64,
    start: f64,
    end: f64,
    clock: f64,
    /// delta time, at least 25 ms
    strain_time: f64,
    /// time from the previous object's end, at least 25 ms
    gap_time: f64,
    preempt: f64,
    hit_window_great: f64,
    radius: f32,
    lazy_end: Option<V>,
    lazy_travel_distance: f64,
    lazy_travel_time: f64,
    /// scaled distance between the two objects' heads
    raw_jump: f64,
    /// scaled distance from where the cursor left the previous object
    lazy_jump: f64,
    min_jump_distance: f64,
    min_jump_time: f64,
    travel_distance: f64,
    travel_time: f64,
    angle: Option<f64>,
    /// direction of the jump, folded into 0..π/2
    direction: Option<f64>,
}

fn end_cursor(o: &DiffObject, objs: &[Object]) -> V {
    o.lazy_end.unwrap_or(objs[o.obj].pos)
}

/// angle at `b` between the directions to `a` and `c`
fn angle_between(a: V, b: V, c: V) -> f64 {
    let (v1, v2) = (c - b, a - b);
    let dot = v1.0 * v2.0 + v1.1 * v2.1;
    ((v1.0 * v2.1 - v1.1 * v2.0) as f64).atan2(dot as f64).abs()
}

impl DiffObject {
    fn new(
        objs: &[Object],
        i: usize,
        list: &[DiffObject],
        clock: f64,
        hit_window: f64,
        radius: f32,
        preempt: i32,
    ) -> Self {
        let (o, l) = (&objs[i], &objs[i - 1]);
        let delta = (o.start - l.start) as f64 / clock;
        let strain_time = delta.max(25.0);
        let (start, end) = (o.start as f64 / clock, o.end as f64 / clock);
        let gap_time = list
            .last()
            .map_or(strain_time, |p| (start - p.end).max(25.0));
        let hit_window = if o.shape == Shape::Spinner {
            0.0
        } else {
            hit_window
        };
        let mut d = DiffObject {
            obj: i,
            last: i - 1,
            delta,
            start,
            end,
            clock,
            strain_time,
            gap_time,
            preempt: preempt as f64,
            hit_window_great: 2.0 * (hit_window / clock),
            radius,
            lazy_end: None,
            lazy_travel_distance: 0.0,
            lazy_travel_time: 0.0,
            raw_jump: 0.0,
            lazy_jump: 0.0,
            min_jump_distance: 0.0,
            min_jump_time: 0.0,
            travel_distance: 0.0,
            travel_time: 0.0,
            angle: None,
            direction: None,
        };
        d.slider_cursor(o);
        d.distances(objs, list);
        d
    }

    /// Where a lazy cursor ends a slider and how far it travels: it follows the nested objects only once it is more than
    /// 90 px (50 at a repeat) behind, scaled to a 50 px radius; the end is 36 ms early (the last tick's time if later).
    fn slider_cursor(&mut self, o: &Object) {
        let Some(s) = &o.slider else { return };
        let mut end = (o.start as f64 + s.duration as f64 + -36.0)
            .max(o.start as f64 + s.duration as f64 / 2.0);
        let mut list: Vec<&(Nested, f64, V)> = s.nested.iter().collect();
        if let Some(k) = list.iter().rposition(|n| n.0 == Nested::Tick) {
            if list[k].1 > end {
                end = list[k].1;
                let tick = list.remove(k);
                list.push(tick);
            }
        }
        self.lazy_travel_time = end - o.start as f64;
        let span = (s.duration / s.slides) as f64;
        let mut p = self.lazy_travel_time / span;
        p = if p % 2.0 >= 1.0 {
            1.0 - p % 1.0
        } else {
            p % 1.0
        };
        let lazy_end = o.pos + s.relative_at(p);
        self.lazy_end = Some(lazy_end);
        let mut cursor = o.pos;
        let scale = (50.0f32 / self.radius) as f64;
        for i in 1..list.len() {
            let (kind, _, pos) = *list[i];
            let mut diff = pos - cursor;
            let mut dist = scale * diff.len() as f64;
            let mut range = 90.0;
            if i == list.len() - 1 {
                let to_end = lazy_end - cursor;
                if to_end.len() < diff.len() {
                    diff = to_end
                }
                dist = scale * diff.len() as f64;
            } else if kind == Nested::Repeat {
                range = 50.0;
            }
            if dist > range {
                cursor = cursor + diff * ((dist - range) / dist) as f32;
                dist *= (dist - range) / dist;
                self.lazy_travel_distance += dist as f32 as f64;
            }
            if i == list.len() - 1 {
                self.lazy_end = Some(cursor)
            }
        }
    }

    fn distances(&mut self, objs: &[Object], list: &[DiffObject]) {
        let (o, l) = (&objs[self.obj], &objs[self.last]);
        if let Some(s) = &o.slider {
            self.travel_distance =
                self.lazy_travel_distance * (s.repeats as f64).powf(0.3).max(1.0);
            self.travel_time = (self.lazy_travel_time / self.clock).max(25.0);
        }
        self.min_jump_time = self.strain_time;
        if o.shape == Shape::Spinner || l.shape == Shape::Spinner {
            return;
        }
        let scale = 50.0f32 / self.radius;
        let (prev, prev2) = (list.last(), list.len().checked_sub(2).map(|k| &list[k]));
        let mut last_cursor = prev.map_or(l.pos, |p| end_cursor(p, objs));
        self.raw_jump = ((l.pos - o.pos).len() * scale) as f64;
        self.lazy_jump = ((o.pos - last_cursor).len() * scale) as f64;
        self.min_jump_distance = self.lazy_jump;
        if let (Some(ls), Some(p)) = (&l.slider, prev) {
            let travel_time = (p.lazy_travel_time / self.clock).max(25.0);
            self.min_jump_time = (self.strain_time - travel_time).max(25.0);
            let tail = ls.nested.iter().find(|n| n.0 == Nested::Tail).unwrap().2;
            let tail_jump = (tail - o.pos).len() * scale;
            self.min_jump_distance = 0f64
                .max((self.lazy_jump - 30.00000762939453).min((tail_jump - 120.00001f32) as f64));
        }
        let (Some(p), Some(p2)) = (prev, prev2) else {
            return;
        };
        if objs[p2.obj].shape == Shape::Spinner {
            return;
        }
        if objs[p.obj].shape == Shape::Slider && p.travel_distance > 0.0 {
            last_cursor = objs[p.obj].pos
        }
        let before = end_cursor(p2, objs);
        let angle = angle_between(o.pos, last_cursor, before);
        // the angle through the previous slider's last nested point, when it was followed
        let mut through = before;
        if let Some(ps) = &objs[p.obj].slider {
            if p.travel_distance > 0.0 {
                through = ps.nested[ps.nested.len() - 2].2
            }
        }
        let angle2 = angle_between(o.pos, end_cursor(p, objs), through);
        let v = o.pos - last_cursor;
        self.direction = Some((v.1.abs() as f64).atan2(v.0.abs() as f64));
        self.angle = Some(angle.min(angle2));
    }

    fn preempt_scaled(&self) -> f64 {
        self.preempt / self.clock
    }
    fn small_circle_bonus(&self) -> f64 {
        1f64.max(1.0 + ((30.0 - self.radius) / 70.0) as f64)
    }
    /// overall difficulty back from the (rate-adjusted) 300 window
    fn od(&self) -> f64 {
        (79.5 - self.hit_window_great / 2.0) / 6.0
    }

    /// How visible this object is at song time `time` (unscaled ms): fades in over 400 ms (less at very high AR) from
    /// its appearance; with Hidden it then fades out over 30% of the preempt.
    fn opacity_at(&self, objs: &[Object], time: f64, hidden: bool) -> f64 {
        let st = objs[self.obj].start as f64;
        if time > st {
            return 0.0;
        }
        let fade_in_start = st - self.preempt;
        let fade_in = 400.0 * 1f64.min(self.preempt / 450.0);
        let shown = clamp((time - fade_in_start) / fade_in, 0.0, 1.0);
        if !hidden {
            return shown;
        }
        let fade_out_start = st - self.preempt + fade_in;
        shown.min(1.0 - clamp((time - fade_out_start) / (self.preempt * 0.3), 0.0, 1.0))
    }

    /// How much `next` looks like the second hit of a double tap of this one.
    fn doubletapness(&self, next: Option<&DiffObject>) -> f64 {
        let Some(next) = next else { return 0.0 };
        let cur = 1f64.max(self.delta);
        let diff = (1f64.max(next.delta) - cur).abs();
        let ratio = cur / cur.max(diff);
        let window = pow_i(1f64.min(cur / self.hit_window_great), 5);
        let distance = pow_i(reverse_lerp(self.lazy_jump, 100.0, 50.0), 2);
        1.0 - ratio.powf(distance * (1.0 - window))
    }
}

/// The objects around `i` in the calculator's list.
struct At<'a> {
    d: &'a [DiffObject],
    objs: &'a [Object],
    i: usize,
}

impl<'a> At<'a> {
    fn cur(&self) -> &'a DiffObject {
        &self.d[self.i]
    }
    fn prev(&self, k: usize) -> Option<&'a DiffObject> {
        self.i.checked_sub(k + 1).map(|j| &self.d[j])
    }
    fn next(&self, k: usize) -> Option<&'a DiffObject> {
        self.d.get(self.i + k + 1)
    }
    fn shape(&self, o: &DiffObject) -> Shape {
        self.objs[o.obj].shape
    }
    fn pos(&self, o: &DiffObject) -> V {
        self.objs[o.obj].pos
    }
    fn base_start(&self, o: &DiffObject) -> f64 {
        self.objs[o.obj].start as f64
    }
    fn repeats(&self, o: &DiffObject) -> Option<usize> {
        self.objs[o.obj].slider.as_ref().map(|s| s.repeats)
    }
}

// ---- evaluators ----------------------------------------------------------------------------------------------------

fn acute_bonus(angle: f64) -> f64 {
    smoothstep(angle, 140f64.to_radians_net(), 40f64.to_radians_net())
}
fn wide_bonus(angle: f64) -> f64 {
    smoothstep(angle, 40f64.to_radians_net(), 140f64.to_radians_net())
}

/// Aim: cursor velocity, angle bonuses, velocity changes and slider travel.
fn aim(a: &At) -> f64 {
    let cur = a.cur();
    if a.shape(cur) == Shape::Spinner || a.i <= 1 {
        return 0.0;
    }
    let prev = a.prev(0).unwrap();
    if a.shape(prev) == Shape::Spinner {
        return 0.0;
    }
    let prev2 = a.prev(2);
    let dist = cur.lazy_jump;
    let mut vel = dist / cur.strain_time;
    let prev_slider = a.shape(prev) == Shape::Slider;
    if prev_slider {
        vel = vel.max((prev.lazy_travel_distance + cur.lazy_jump) / cur.strain_time)
    }
    let prev_dist = prev.lazy_jump;
    let prev_vel = prev_dist / prev.strain_time;
    let mut strain = vel * angle_repetition(a, cur, prev);
    if let (Some(angle), Some(prev_angle)) = (cur.angle, prev.angle) {
        let min_vel = vel.min(prev_vel);
        let mut acute = 0.0;
        if cur.strain_time.max(prev.strain_time) < 1.25 * cur.strain_time.min(prev.strain_time) {
            acute = acute_bonus(angle);
            acute *= 0.08 + 0.92 * (1.0 - acute.min(cube(acute_bonus(prev_angle))));
            acute *= min_vel
                * smootherstep(ms_to_bpm(cur.strain_time, 2), 300.0, 400.0)
                * smootherstep(dist, 0.0, 200.0);
        }
        let mut wide = wide_bonus(angle);
        wide *= 0.25 + 0.75 * (1.0 - wide.min(cube(wide_bonus(prev_angle))));
        let mut wide_vel = dist / cur.strain_time.powf(1.45);
        if prev_slider {
            wide_vel = wide_vel
                .max((prev.lazy_travel_distance + cur.lazy_jump) / cur.strain_time.powf(1.45))
        }
        wide *= wide_vel.min(prev_dist / prev.strain_time.powf(1.45));
        if let Some(p2) = prev2 {
            let overlap = (a.pos(p2) - a.pos(prev)).len();
            if overlap < 1.0 {
                wide *= 1.0 - 0.55 * (1.0 - overlap) as f64
            }
        }
        strain += (acute * 2.41).max(wide * 9.67);
        let wiggle = min_vel
            * smootherstep(dist, 50.0, 100.0)
            * reverse_lerp(dist, 300.0, 100.0).powf(1.8)
            * smootherstep(angle, 110f64.to_radians_net(), 60f64.to_radians_net())
            * smootherstep(prev_dist, 50.0, 100.0)
            * reverse_lerp(prev_dist, 300.0, 100.0).powf(1.8)
            * smootherstep(prev_angle, 110f64.to_radians_net(), 60f64.to_radians_net());
        strain += wiggle * 1.02;
    }
    if prev_vel.max(vel) != 0.0 {
        vel = dist / cur.strain_time;
        let change = smoothstep((prev_vel - vel).abs() / prev_vel.max(vel), 0.0, 1.0);
        let (lo, hi) = (
            cur.strain_time.min(prev.strain_time),
            cur.strain_time.max(prev.strain_time),
        );
        let bonus = (125.0 / lo).min((prev_vel - vel).abs()) * change * pow_i(lo / hi, 2);
        strain += bonus * 0.9;
    }
    if a.shape(cur) == Shape::Slider {
        let v = cur.travel_distance / cur.travel_time;
        strain += (if v < 1.0 { v } else { v.powf(0.75) }) * 1.5;
    }
    strain *= cur.small_circle_bonus();
    strain * (1.0 / (1.0 - 0.03f64.powf((cur.strain_time / 1000.0).powf(0.65))))
}

/// Nerf for jumps that keep the same direction (by the last six objects at a similar rhythm) and for repeated angles.
fn angle_repetition(a: &At, cur: &DiffObject, prev: &DiffObject) -> f64 {
    let (Some(angle), Some(prev_angle)) = (cur.angle, prev.angle) else {
        return 1.0;
    };
    let mut same_direction = 0.0;
    for k in 0..6 {
        let Some(o) = a.prev(k) else { break };
        if cur.strain_time.max(o.strain_time) > 1.1 * cur.strain_time.min(o.strain_time) {
            break;
        }
        if let (Some(od), Some(cd)) = (o.direction, cur.direction) {
            same_direction += (8.0 * 11.25f64.to_radians_net().min((cd - od).abs())).cos();
        }
    }
    let spread = pow_i((0.5 / same_direction).min(1.0), 2);
    let moving = smootherstep(cur.lazy_jump, 0.0, 100.0);
    let similar = (2.0
        * 45f64
            .to_radians_net()
            .min((angle - prev_angle).abs() * moving))
    .cos();
    let nerf = 1.0 - 0.15 * acute_bonus(prev_angle) * similar;
    pow_i(nerf + (1.0 - nerf) * spread * 0.5 * moving, 2)
}

/// Aim from slider travel and short jumps: capped distance per time.
fn travel(a: &At) -> f64 {
    let cur = a.cur();
    if a.shape(cur) == Shape::Spinner {
        return 0.0;
    }
    let prev_travel = if a.i > 0 {
        a.prev(0).map_or(0.0, |p| p.lazy_travel_distance)
    } else {
        0.0
    };
    (prev_travel + cur.lazy_jump).min(120.0) / 120.0 * 1000.0 / cur.strain_time
        * cur.small_circle_bonus().powf(1.5)
        * (1.0 / (1.0 - 0.2f64.powf(cur.strain_time / 1000.0)))
}

/// Aim from flow: velocity with rhythm changes, angle and overlap terms.
fn flow(a: &At) -> f64 {
    let cur = a.cur();
    if a.shape(cur) == Shape::Spinner || a.i <= 1 {
        return 0.0;
    }
    let prev = a.prev(0).unwrap();
    if a.shape(prev) == Shape::Spinner {
        return 0.0;
    }
    let prev2 = a.prev(1).unwrap();
    let (dist, prev_dist) = (cur.lazy_jump, prev.lazy_jump);
    let mut vel = dist / cur.strain_time;
    if a.shape(prev) == Shape::Slider {
        vel = vel.max((prev.lazy_travel_distance + cur.lazy_jump) / cur.strain_time)
    }
    let prev_vel = prev_dist / prev.strain_time;
    let mut strain = vel;
    strain *= cur.small_circle_bonus().sqrt();
    let (lo, hi) = (
        cur.strain_time.min(prev.strain_time),
        cur.strain_time.max(prev.strain_time),
    );
    strain *= 1.0 + 0.25f64.min(pow_i((hi - lo) / 50.0, 4));
    if let (Some(angle), Some(prev_angle)) = (cur.angle, prev.angle) {
        let turn = ((angle - prev_angle).abs() / 2.0).sin() * 180.0 / (cur.strain_time * 0.1);
        strain *= 0.8 + (turn / 270.0).sqrt();
    }
    let mut not_overlapping = 1.0;
    if a.i > 2 {
        let overlap = |x: &DiffObject, y: &DiffObject| {
            let d = a.pos(x).dist(a.pos(y)) as f64;
            let r = x.radius as f64;
            clamp(1.0 - pow_i((d - r).max(0.0) / r, 2), 0.0, 1.0)
        };
        not_overlapping = 1.0 - overlap(cur, prev) * overlap(cur, prev2) * overlap(prev, prev2);
    }
    if let Some(angle) = cur.angle {
        strain += vel * acute_bonus(angle) * not_overlapping
    }
    if prev_vel.max(vel) != 0.0 {
        vel = dist / cur.strain_time;
        let change = smoothstep((prev_vel - vel).abs() / prev_vel.max(vel), 0.0, 1.0);
        strain += (125.0 / lo).min((prev_vel - vel).abs()) * change * not_overlapping * 0.52;
    }
    if a.shape(cur) == Shape::Slider {
        strain += cur.travel_distance / cur.travel_time
    }
    strain.powf(1.45) * smootherstep(dist, 0.0, 50.0)
}

/// Speed: tapping rate with a bonus above 200 BPM 1/4 and the double-tap nerf.
fn speed(a: &At) -> f64 {
    let cur = a.cur();
    if a.shape(cur) == Shape::Spinner {
        return 0.0;
    }
    let doubletap = 1.0 - cur.doubletapness(a.next(0));
    let mut t = cur.strain_time;
    t /= clamp(t / cur.hit_window_great / 0.93, 0.92, 1.0);
    let bonus = if ms_to_bpm(t, 4) > 200.0 {
        0.75 * pow_i((bpm_to_ms(200.0, 4) - t) / 40.0, 2)
    } else {
        0.0
    };
    (1.0 + bonus) * 1000.0 / t * (1.0 / (1.0 - 0.3f64.powf(cur.strain_time / 1000.0))) * doubletap
}

/// A run of objects at the same rhythm.
#[derive(Clone)]
struct Island {
    delta: i32,
    count: i32,
    occurrences: i32,
}

impl Island {
    fn new(delta: i32) -> Self {
        Island {
            delta,
            count: 1,
            occurrences: 1,
        }
    }
    fn add(&mut self, delta: i32) {
        if self.delta == i32::MAX {
            self.delta = delta.max(25)
        }
        self.count += 1;
    }
    fn similar_polarity(&self, o: &Island, eps: f64) -> bool {
        self.count > 1
            && o.count > 1
            && (self.delta.wrapping_sub(o.delta) as f64).abs() < eps
            && self.count % 2 == o.count % 2
    }
    fn almost_equals(&self, o: &Island, eps: f64) -> bool {
        (self.delta.wrapping_sub(o.delta) as f64).abs() < eps && self.count == o.count
    }
}

fn ratio_bonus(ratio: f64) -> f64 {
    1.0 + 26.0 * 0.5f64.min(smoothstep_bell(ratio - ratio.trunc()))
}

/// Rhythm complexity over the last 5 s (at most 32 objects), multiplying the speed strain.
fn rhythm(a: &At) -> f64 {
    let cur = a.cur();
    if a.shape(cur) == Shape::Spinner {
        return 0.0;
    }
    let mut sum = 0.0;
    let eps = cur.hit_window_great * 0.3;
    // islands live in an arena: the list of seen islands and `island` / `prev_island` can be the same one
    let mut arena = vec![Island::new(i32::MAX), Island::new(i32::MAX)];
    let (mut island, mut prev_island) = (0usize, 1usize);
    let mut seen: Vec<usize> = vec![];
    let mut start_ratio = 0.0;
    let mut first_switch = false;
    let count = a.i.min(32);
    let mut start = 0;
    while start + 2 < count && cur.start - a.prev(start).unwrap().start < 5000.0 {
        start += 1
    }
    let mut prev_obj = a.prev(start);
    let mut last_obj = a.prev(start + 1);
    for k in (1..=start).rev() {
        let o = a.prev(k - 1).unwrap();
        if a.shape(o) == Shape::Spinner {
            continue;
        }
        let (p, l) = (prev_obj.unwrap(), last_obj.unwrap());
        let decay = (5000.0 - (cur.start - o.start)) / 5000.0;
        let weight = ((count - k) as f64 / count as f64).min(decay);
        let cur_delta = o.delta.max(1e-7);
        let prev_delta = p.delta.max(1e-7);
        let diff = (prev_delta - cur_delta).abs();
        if arena[island].delta == i32::MAX {
            arena.push(Island::new(cur_delta as i32));
            island = arena.len() - 1
        }
        let ratio = prev_delta.max(cur_delta) / prev_delta.min(cur_delta);
        let difference = clamp(2.0 - ratio / 8.0, 0.0, 1.0);
        let window_penalty = clamp((diff - eps) / eps, 0.0, 1.0);
        let mut effective = ratio_bonus(ratio) * window_penalty * difference;
        if a.shape(p) == Shape::Slider {
            let r = |t: f64| ratio_bonus(t.max(cur_delta) / t.min(cur_delta));
            effective = r(o.min_jump_time).min(r(o.gap_time)).min(effective);
        }
        if diff < eps {
            arena[island].add(cur_delta as i32)
        }
        if first_switch {
            if diff > eps {
                if a.shape(o) == Shape::Slider {
                    effective *= 0.5
                }
                if arena[island].similar_polarity(&arena[prev_island], eps) {
                    effective *= 0.5
                }
                if l.delta.max(1e-7) > prev_delta + eps && prev_delta > cur_delta + eps {
                    effective *= 0.125
                }
                if arena[prev_island].count == arena[island].count {
                    effective *= 0.5
                }
                if prev_delta > cur_delta + eps {
                    effective *= 0.65
                }
                let mut found = false;
                for &s in &seen {
                    if arena[s].almost_equals(&arena[island], eps) {
                        if arena[prev_island].almost_equals(&arena[island], eps) {
                            arena[s].occurrences += 1
                        }
                        let exponent = logistic(arena[island].delta as f64, 58.33, 0.24, 2.75);
                        let n = arena[s].occurrences as f64;
                        effective *= (3.0 / n).min((1.0 / n).powf(exponent));
                        found = true;
                        break;
                    }
                }
                if !found && arena[island].count > 0 {
                    seen.push(island)
                }
                effective *= 1.0 - p.doubletapness(Some(o)) * 0.75;
                sum += if arena[island].count <= 1 {
                    0.7 * weight
                } else {
                    (effective * start_ratio).sqrt() * weight
                };
                start_ratio = effective;
                if prev_delta + eps < cur_delta {
                    first_switch = false
                }
                prev_island = island;
                arena.push(Island::new(cur_delta as i32));
                island = arena.len() - 1;
            }
        } else if prev_delta > cur_delta + eps {
            first_switch = true;
            if a.shape(o) == Shape::Slider {
                effective *= 0.6
            }
            if a.shape(p) == Shape::Slider {
                effective *= 0.6
            }
            start_ratio = effective;
            arena.push(Island::new(cur_delta as i32));
            island = arena.len() - 1;
        }
        last_obj = prev_obj;
        prev_obj = Some(o);
    }
    sum *= reverse_lerp(arena[island].count as f64, 22.0, 3.0);
    (4.0 + sum * 0.95).sqrt() / 2.0
}

/// Fade-in falloff for objects up to 3 s apart.
fn time_falloff(dt: f64) -> f64 {
    clamp(2.0 - dt / 1500.0, 0.0, 1.0)
}

/// Reading: how many objects are on screen, how predictable the pattern is, and (with Hidden) what is hidden.
fn reading(a: &At, hidden: bool) -> f64 {
    let cur = a.cur();
    if a.shape(cur) == Shape::Spinner || a.i == 0 {
        return 0.0;
    }
    let next = a.next(0);
    let velocity = 1f64.max(cur.lazy_jump / cur.strain_time);
    // the objects already visible when this one is hit
    let mut future = 0.0;
    let mut k = 0;
    while let Some(o) = a.next(k) {
        if o.start - cur.start > 3000.0 || cur.start < o.start - o.preempt_scaled() {
            break;
        }
        future +=
            o.opacity_at(a.objs, a.base_start(cur), false) * time_falloff(o.start - cur.start);
        k += 1;
    }
    // the earlier objects still visible
    let mut past = 0.0;
    for k in 0..a.i {
        let Some(p) = a.prev(k) else { break };
        if cur.start - p.start > 3000.0 || p.start < cur.start - cur.preempt_scaled() {
            break;
        }
        past += cur.opacity_at(a.objs, a.base_start(p), false)
            * smootherstep(p.lazy_jump, 15.0, 150.0)
            * time_falloff(cur.start - p.start);
    }
    let pattern = reading_pattern(a);
    let mut density = future.sqrt();
    if let Some(n) = next {
        density *= smootherstep(n.lazy_jump, 15.0, 150.0)
    }
    let density = (pow_f(past + density, 1.7) * 0.4 * pattern * velocity - 2.5)
        .max(0.0)
        .powf(0.45)
        * 2.4;
    let hidden = if hidden {
        let mut x = ((cur.preempt_scaled().powf(2.2) * 0.01 + pow_f(future + past, 3.3) * 3.0)
            * pattern
            * velocity
            * 0.01)
            .powf(0.4)
            * 0.28;
        let p = a.prev(0).unwrap();
        if cur.lazy_jump == 0.0
            && cur.opacity_at(a.objs, a.base_start(p), true) == 0.0
            && p.start > cur.start - cur.preempt_scaled()
        {
            x += 700.0000000000001 / cur.strain_time.powf(1.5);
        }
        x
    } else {
        0.0
    };
    let p = cur.preempt_scaled();
    let high_ar =
        ((500.0 - p + (p - 500.0).abs()) / 2.0).powf(2.5) / 140000.0 * (pattern * velocity);
    norm(1.5, &[high_ar, hidden, density]) * (1.0 / (1.0 - 0.8f64.powf(cur.strain_time / 1000.0)))
}

/// 0.2..1: low when the angles of the last 2 s repeat.
fn reading_pattern(a: &At) -> f64 {
    let cur = a.cur();
    let (mut sum, mut k, mut elapsed) = (0.0, 0, 0.0);
    let (mut o1, mut o2, mut o3): (&DiffObject, Option<&DiffObject>, Option<&DiffObject>) =
        (cur, None, None);
    while elapsed < 2000.0 {
        let Some(o) = a.prev(k) else { break };
        let weight = 1.0 - reverse_lerp(o.strain_time, 200.0, 2000.0);
        if let (Some(oa), Some(ca)) = (o.angle, cur.angle) {
            let diff = (ca - oa).abs();
            let mut alt = std::f64::consts::PI;
            if let (Some(a1), Some(a2), Some(a3)) =
                (o1.angle, o2.and_then(|x| x.angle), o3.and_then(|x| x.angle))
            {
                alt = (a2 - oa).abs() + (a3 - a1).abs();
                let mut sharp = 1.0;
                sharp *= reverse_lerp(oa.min(a1) * 180.0 / std::f64::consts::PI, 20.0, 5.0);
                sharp *= reverse_lerp(oa.max(a1) * 180.0 / std::f64::consts::PI, 60.0, 120.0);
                alt = lerp(std::f64::consts::PI, 0.1 * alt, sharp);
            }
            let moving = smootherstep(o.lazy_jump, 0.0, 50.0);
            sum += (3.0 * 30f64.to_radians_net().min(diff.min(alt) * moving)).cos() * weight;
        }
        elapsed = cur.start - o.start;
        k += 1;
        o3 = o2;
        o2 = Some(o1);
        o1 = o;
    }
    clamp(2.0 / sum, 0.2, 1.0)
}

/// Flashlight: distance to the previous ten objects weighted by their age, plus slider travel.
fn flashlight(a: &At, hidden: bool) -> f64 {
    let cur = a.cur();
    if a.shape(cur) == Shape::Spinner {
        return 0.0;
    }
    let scale = 52.0 / cur.radius as f64;
    let (mut small_nerf, mut time, mut result, mut repeats) = (1.0, 0.0, 0.0, 0.0);
    let mut last = cur;
    for k in 0..a.i.min(10) {
        let o = a.prev(k).unwrap();
        time += last.strain_time;
        if a.shape(o) != Shape::Spinner {
            let dist = (a.pos(cur) - a.objs[o.obj].end_pos).len() as f64;
            if k == 0 {
                small_nerf = 1f64.min(dist / 75.0)
            }
            let stack_nerf = 1f64.min(o.lazy_jump / scale / 25.0);
            let opacity = 1.0 + 0.4 * (1.0 - cur.opacity_at(a.objs, a.base_start(o), hidden));
            result += stack_nerf * opacity * scale * dist / time;
            if let (Some(oa), Some(ca)) = (o.angle, cur.angle) {
                if (oa - ca).abs() < 0.02 {
                    repeats += (1.0 - 0.1 * k as f64).max(0.0)
                }
            }
        }
        last = o;
    }
    result = pow_f(small_nerf * result, 2.0);
    if hidden {
        result *= 1.2
    }
    result *= 0.2 + 0.8 / (repeats + 1.0);
    let mut slider = 0.0;
    if let Some(r) = a.repeats(cur) {
        let px = cur.lazy_travel_distance / scale;
        slider = (px / cur.travel_time - 0.5).max(0.0).powf(0.5) * px;
        if r > 0 {
            slider /= (r + 1) as f64
        }
    }
    result + slider * 1.3
}

// ---- skills --------------------------------------------------------------------------------------------------------

/// .NET's double ordering: NaN below everything.
pub(crate) fn net_cmp(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or_else(|| {
        if a.is_nan() {
            if b.is_nan() {
                Ordering::Equal
            } else {
                Ordering::Less
            }
        } else {
            Ordering::Greater
        }
    })
}

fn weighted_sum(mut v: Vec<f64>, reduced: f64) -> f64 {
    v.retain(|&x| x > 0.0);
    v.sort_by(|a, b| net_cmp(*b, *a));
    let mut sum = 0.0;
    for (n, &x) in v.iter().enumerate() {
        sum += x
            * ((1.0 + reduced / (1 + n) as f64)
                / ((n as f64).powf(0.9) + 1.0 + reduced / (1 + n) as f64));
    }
    sum
}

/// Speed: every object's strain times its rhythm complexity.
#[derive(Default)]
struct SpeedSkill {
    strain: f64,
    values: Vec<f64>,
}

impl SpeedSkill {
    fn process(&mut self, a: &At) {
        let decay = 0.3f64.powf(a.cur().strain_time / 1000.0);
        self.strain *= decay;
        self.strain += speed(a) * (1.0 - decay) * 1.16;
        self.values.push(self.strain * rhythm(a));
    }
}

#[derive(Default)]
struct ReadingSkill {
    strain: f64,
    values: Vec<f64>,
    times: Vec<f64>,
}

impl ReadingSkill {
    fn process(&mut self, a: &At, hidden: bool) {
        let cur = a.cur();
        self.times.push(cur.start);
        let decay = 0.8f64.powf(cur.delta / 1000.0);
        self.strain *= decay;
        self.strain += reading(a, hidden)
            * (0.825 + cur.od().max(0.0).powf(2.2) / 1125.0)
            * (1.0 - decay)
            * 2.5;
        self.values.push(self.strain);
    }

    fn difficulty_value(&self) -> f64 {
        let mut v: Vec<f64> = self.values.iter().copied().filter(|&x| x > 0.0).collect();
        // the first minute's objects count less, rising to full weight at its end
        let n = match self.times.first() {
            Some(&t) => self.times.iter().take_while(|&&x| x <= t + 60000.0).count(),
            None => 0,
        };
        for k in 0..v.len().min(n) {
            v[k] *= lerp(
                0.0,
                1.0,
                lerp(1.0, 10.0, clamp(k as f64 / n as f64, 0.0, 1.0)).log10(),
            );
        }
        weighted_sum(v, 1.0)
    }
}

/// A strain peak and the length of the section it covers.
#[derive(Clone, Copy)]
struct Peak {
    value: f64,
    length: f64,
}

impl Peak {
    fn new(value: f64, length: f64) -> Self {
        Peak {
            value,
            length: length.round_ties_even(),
        }
    }
}

/// Aim's strain sections: a section runs 400 ms from the object that set its peak (or from where the previous one ended);
/// peaks are kept sorted, up to 110 sections' worth of time.
#[derive(Default)]
struct AimSkill {
    strain: f64,
    peaks: Vec<Peak>,
    total: f64,
    section_start: f64,
    section_end: f64,
    peak: f64,
    queue: VecDeque<(f64, f64)>,
}

const AIM_SECTION: f64 = 400.0;
const AIM_DECAY: f64 = 0.9;

impl AimSkill {
    fn save_peak(&mut self, length: f64) {
        let p = Peak::new(self.peak, length);
        // .NET's List.BinarySearch with the peaks' descending comparer, then insert
        let (mut lo, mut hi) = (0isize, self.peaks.len() as isize - 1);
        let at = loop {
            if lo > hi {
                break lo as usize;
            }
            let m = lo + ((hi - lo) >> 1);
            match net_cmp(p.value, self.peaks[m as usize].value) {
                Ordering::Equal => break m as usize,
                Ordering::Less => lo = m + 1,
                Ordering::Greater => hi = m - 1,
            }
        };
        self.peaks.insert(at, p);
        self.total += length;
        while self.total > 11.0 / (1.0 - AIM_DECAY) * AIM_SECTION {
            self.total -= self.peaks.last().unwrap().length;
            self.peaks.pop();
        }
    }

    fn strain_at(&mut self, a: &At) -> f64 {
        let cur = a.cur();
        let decay = 0.2f64.powf(cur.strain_time / 1000.0);
        self.strain *= decay;
        let (snap, travel, flow) = (aim(a) * 70.9, travel(a) * 2.35, flow(a) * 242.0);
        let snap = norm(1.2, &[snap, travel]);
        let ratio = flow / snap;
        let snap_weight = if ratio == 0.0 {
            0.0
        } else if ratio.is_nan() {
            1.0
        } else {
            logistic_exp(-7.27 * ratio.ln(), 1.0)
        };
        let combined = (snap * snap_weight + flow * (1.0 - snap_weight)) * 1.12;
        self.strain += combined * (0.985 + pow_i(cur.od().max(0.0), 2) / 4000.0) * (1.0 - decay);
        self.strain
    }

    fn process(&mut self, a: &At) {
        let start = a.cur().start;
        if a.i == 0 {
            self.section_start = start;
            self.section_end = start + AIM_SECTION;
            self.peak = self.strain_at(a);
            return;
        }
        while start > self.section_end {
            self.save_peak(self.section_end - self.section_start);
            self.section_start = self.section_end;
            let initial =
                self.strain * 0.2f64.powf((self.section_start - a.prev(0).unwrap().start) / 1000.0);
            match self.queue.pop_front() {
                Some((value, time)) => {
                    self.section_end = time + AIM_SECTION;
                    self.peak = initial.max(value)
                }
                None => {
                    self.section_end = self.section_start + AIM_SECTION;
                    self.peak = initial
                }
            }
        }
        let strain = self.strain_at(a);
        if strain > self.peak {
            self.queue.clear();
            self.save_peak(start - self.section_start);
            self.section_start = start;
            self.section_end = start + AIM_SECTION;
            self.peak = strain;
        } else {
            while self.queue.back().is_some_and(|b| b.0 < strain) {
                self.queue.pop_back();
            }
            self.queue.push_back((strain, start));
        }
    }

    /// The peaks weighted by how far down the (time-sorted-by-difficulty) list they are; the hardest 4 s are
    /// first split into 20 ms pieces faded in from ×0.727.
    fn difficulty_value(mut self) -> f64 {
        self.save_peak(self.section_end - self.section_start);
        let mut list: Vec<Peak> = self.peaks.into_iter().filter(|p| p.value > 0.0).collect();
        let (mut time, mut k) = (0.0, 0);
        while k < list.len() && time < 4000.0 {
            let p = list[k];
            let mut t = 0.0;
            while t < p.length {
                let amount = lerp(1.0, 10.0, clamp((time + t) / 4000.0, 0.0, 1.0)).log10();
                list.push(Peak::new(
                    p.value * lerp(0.727, 1.0, amount),
                    20f64.min(p.length - t),
                ));
                t += 20.0;
            }
            time += p.length;
            k += 1;
        }
        let mut rest = list.split_off(k);
        rest.sort_by(|a, b| net_cmp(b.value, a.value));
        let (mut sum, mut at) = (0.0, 0.0);
        for p in rest {
            let next = at + p.length / AIM_SECTION;
            sum += p.value * (AIM_DECAY.powf(at) - AIM_DECAY.powf(next));
            at = next;
        }
        sum / (1.0 - AIM_DECAY)
    }
}

/// Fixed 400 ms sections from the song's start, each keeping its highest strain (flashlight).
#[derive(Default)]
struct StrainPeaks {
    strain: f64,
    peaks: Vec<f64>,
    peak: f64,
    section_end: f64,
}

impl StrainPeaks {
    fn process_flashlight(&mut self, a: &At, hidden: bool) {
        let cur = a.cur();
        if a.i == 0 {
            self.section_end = (cur.start / 400.0).ceil() * 400.0
        }
        while cur.start > self.section_end {
            self.peaks.push(self.peak);
            self.peak =
                self.strain * 0.15f64.powf((self.section_end - a.prev(0).unwrap().start) / 1000.0);
            self.section_end += 400.0;
        }
        self.strain *= 0.15f64.powf(cur.delta / 1000.0);
        self.strain +=
            flashlight(a, hidden) * (0.985 + pow_i(cur.od().max(0.0), 2) / 4000.0) * 0.058;
        self.peak = self.strain.max(self.peak);
    }
}

fn flashlight_value(f: StrainPeaks, objects: usize) -> f64 {
    let n = objects as f64;
    let sum: f64 = f.peaks.iter().chain([&f.peak]).fold(0.0, |s, p| s + p);
    sum * (0.7
        + 0.1 * (n / 200.0).min(1.0)
        + if objects > 200 {
            0.2 * ((n - 200.0) / 200.0).min(1.0)
        } else {
            0.0
        })
}

// ---- osu!mania ---------------------------------------------------------------------------------------------------------

/// The mods osu!mania ratings depend on: EZ HR DT HT and (converts) the key mods.
pub const MANIA_MODS: i32 =
    EASY | HARD_ROCK | DOUBLE_TIME | HALF_TIME | crate::mania::mods::KEY_MOD;

/// osu!mania star rating of `bm` (read with Hard Rock's flip when `mods` has it) for `mods`: one strain per note (each column's own,
/// decaying 0.125 per second, and an overall one, 0.3 per second, both raised by holds overlapping the note), 400 ms section peaks
/// weighted 0.9ⁿ, × 0.018. Notes come from the converter on the plain stage (no split, no special column).
pub fn mania(bm: &Beatmap, mods: i32) -> f64 {
    mania_at(bm, mods, crate::score::stable_rate(mods))
}

fn mania_at(bm: &Beatmap, mods: i32, rate: f64) -> f64 {
    use crate::mania::{keys, notes, SpecialStyle, Stage};
    let n = keys(bm, mods);
    let stage = Stage::new(n, false, SpecialStyle::None);
    let Ok(notes) = notes(bm, &stage, &(0..n).collect::<Vec<_>>()) else {
        return 0.0;
    };
    // per difficulty object: (start, end, column, delta, column strain time, previous object per column)
    struct D {
        start: f64,
        end: f64,
        col: usize,
        delta: f64,
        col_time: f64,
        prev: Vec<Option<usize>>,
    }
    let mut d: Vec<D> = Vec::with_capacity(notes.len());
    let mut last_in_col: Vec<Option<usize>> = vec![None; n];
    for j in 1..notes.len() {
        let (o, p) = (&notes[j], &notes[j - 1]);
        let start = o.start as f64 / rate;
        let col_time = last_in_col[o.column].map_or(start, |k| start - d[k].start);
        let prev = match d.last() {
            Some(l) => {
                let mut v = l.prev.clone();
                v[l.col] = Some(d.len() - 1);
                v
            }
            None => vec![None; n],
        };
        d.push(D {
            start,
            end: o.end as f64 / rate,
            col: o.column,
            delta: (o.start - p.start) as f64 / rate,
            col_time,
            prev,
        });
        last_in_col[o.column] = Some(d.len() - 1);
    }
    let bigger = |a: f64, b: f64| a - 1.0 > b;
    let decay = |v: f64, dt: f64, base: f64| v * base.powf(dt / 1000.0);
    let (mut individual, mut ind, mut overall, mut current) =
        (vec![0.0f64; n], 0.0f64, 1.0f64, 0.0f64);
    let (mut peaks, mut peak, mut section_end) = (vec![], 0.0f64, 0.0f64);
    for i in 0..d.len() {
        let c = &d[i];
        if i == 0 {
            section_end = (c.start / 400.0).ceil() * 400.0
        }
        while c.start > section_end {
            peaks.push(peak);
            let since = section_end - d[i - 1].start;
            peak = decay(ind, since, 0.125) + decay(overall, since, 0.3);
            section_end += 400.0;
        }
        // a hold in another column ending after this note (and started before it) makes it 1.25× harder
        let prevs = c.prev.iter().flatten().map(|&k| &d[k]);
        let held = prevs
            .clone()
            .any(|p| bigger(p.end, c.end) && bigger(c.start, p.start));
        individual[c.col] =
            decay(individual[c.col], c.col_time, 0.125) + 2.0 * if held { 1.25 } else { 1.0 };
        ind = if c.delta <= 1.0 {
            ind.max(individual[c.col])
        } else {
            individual[c.col]
        };
        let (mut overlap, mut hold_factor, mut closest) = (false, 1.0, (c.end - c.start).abs());
        for p in prevs {
            overlap |= bigger(p.end, c.start) && bigger(c.end, p.end) && bigger(c.start, p.start);
            if bigger(p.end, c.end) && bigger(c.start, p.start) {
                hold_factor = 1.25
            }
            closest = closest.min((c.end - p.end).abs());
        }
        let addition = if overlap {
            logistic(closest, 30.0, 0.27, 1.0)
        } else {
            0.0
        };
        overall = decay(overall, c.delta, 0.3) + (1.0 + addition) * hold_factor;
        // the decay base is 1: the skill's own strain is just this note's value
        current += ind + overall - current;
        peak = peak.max(current);
    }
    peaks.push(peak);
    let mut v: Vec<f64> = peaks.into_iter().filter(|&p| p > 0.0).collect();
    v.sort_by(|a, b| net_cmp(*b, *a));
    let (mut sum, mut w) = (0.0, 1.0);
    for p in v {
        sum += p * w;
        w *= 0.9
    }
    sum * 0.018
}

/// The mod combinations stable rates a mania map for: every subset of DT HT EZ HR (no DT+HT, no EZ+HR), and for a convert each with
/// one key mod K4-K9 alone or with Co-op.
pub fn mania_mod_combinations(native: bool) -> Vec<i32> {
    let base = [DOUBLE_TIME, HALF_TIME, EASY, HARD_ROCK];
    let subsets: Vec<i32> = (0..1 << base.len())
        .map(|bits: i32| {
            base.iter()
                .enumerate()
                .filter(|(i, _)| bits >> i & 1 != 0)
                .fold(0, |m, (_, &b)| m | b)
        })
        .filter(|m| {
            m & (DOUBLE_TIME | HALF_TIME) != DOUBLE_TIME | HALF_TIME
                && m & (EASY | HARD_ROCK) != EASY | HARD_ROCK
        })
        .collect();
    if native {
        return subsets;
    }
    use crate::mania::mods::*;
    let keys = [
        0,
        KEY4,
        KEY4 | KEY_COOP,
        KEY5,
        KEY5 | KEY_COOP,
        KEY6,
        KEY6 | KEY_COOP,
        KEY7,
        KEY7 | KEY_COOP,
        KEY8,
        KEY8 | KEY_COOP,
        KEY9,
        KEY9 | KEY_COOP,
    ];
    subsets
        .iter()
        .flat_map(|&m| keys.iter().map(move |&k| m | k))
        .collect()
}

/// Every mania rating stable stores for the map: (mods, stars) per `mania_mod_combinations`.
pub fn mania_all(text: &str) -> Vec<(i32, f32)> {
    let (plain, flipped) = (crate::parse(text), crate::parse_mods(text, true));
    mania_mod_combinations(crate::mania::is_native(&plain))
        .into_iter()
        .map(|m| {
            (
                m,
                mania(if m & HARD_ROCK != 0 { &flipped } else { &plain }, m) as f32,
            )
        })
        .collect()
}

/// `mania` of `.osu` text.
pub fn mania_from_text(text: &str, mods: i32) -> f64 {
    mania(&crate::parse_mods(text, mods & HARD_ROCK != 0), mods)
}

// ---- osu!catch ---------------------------------------------------------------------------------------------------------

/// The mods osu!catch ratings depend on.
pub const CATCH_MODS: i32 = EASY | HARD_ROCK | DOUBLE_TIME | HALF_TIME;

/// The mod combinations stable rates a catch map for: every subset of DT HT EZ HR (no DT+HT, no EZ+HR).
pub fn catch_mod_combinations() -> Vec<i32> {
    mania_mod_combinations(true)
}

/// osu!catch star rating of `bm` (read with Hard Rock's flip when `mods` has it) for `mods`: per fruit / droplet (bananas and tiny droplets
/// left out) a movement strain from how far a catcher a bit narrower than the real one must move, direction changes, repeated movement
/// and near-hyperdashes, decaying 0.2 per second, in 750 ms section peaks weighted 0.94ⁿ; √ × 4.59. `combo_colours`: how many the
/// calculator's load had (bananas draw one more random number with any).
pub fn catch(bm: &Beatmap, mods: i32, window_height: u32, combo_colours: usize) -> f64 {
    catch_at(
        bm,
        mods,
        window_height,
        combo_colours,
        crate::score::stable_rate(mods),
    )
}

fn catch_at(bm: &Beatmap, mods: i32, window_height: u32, combo_colours: usize, rate: f64) -> f64 {
    use crate::catch::{self as c, CatchKind};
    let width = c::catcher_width(bm, mods, window_height);
    let Ok(objs) = c::objects(bm, mods, width, combo_colours) else {
        return 0.0;
    };
    let cs = bm.difficulty.get("CircleSize").map_or(5.0, |&v| v as f32);
    let half = width * 0.5 * 0.8 * (1.0 - (cs - 5.5).max(0.0) * 0.0625);
    let scale = 41.0f32 / half;
    // per difficulty object: start (song ms / rate), delta, strain time, object, previous object, movement
    struct D {
        start: f64,
        delta: f64,
        strain_time: f64,
        last: usize,
        player: f32,
        moved: f32,
        exact: f32,
    }
    let mut d: Vec<D> = vec![];
    let mut last: Option<usize> = None;
    for (i, o) in objs.iter().enumerate() {
        if matches!(o.kind, CatchKind::Banana | CatchKind::TinyDroplet) {
            continue;
        }
        if let Some(l) = last {
            let delta = (o.start - objs[l].start) as f64 / rate;
            let (norm, last_norm) = (o.x * scale, objs[l].x * scale);
            let last_player = d.last().map_or(last_norm, |p| p.player);
            let mut player = last_player.clamp(norm - 25.0, norm + 25.0);
            let (moved, exact) = (player - last_player, norm - last_player);
            if objs[l].hyperdash() {
                player = norm
            }
            d.push(D {
                start: o.start as f64 / rate,
                delta,
                strain_time: delta.max(40.0),
                last: l,
                player,
                moved,
                exact,
            });
        }
        last = Some(i);
    }
    let sign = |v: f32| {
        if v > 0.0 {
            1
        } else if v < 0.0 {
            -1
        } else {
            0
        }
    };
    let value = |i: usize| -> f64 {
        let cur = &d[i];
        let prev = i.checked_sub(1).map(|k| &d[k]);
        let time = cur.strain_time + 13.0 + 3.0 / rate;
        let mut v = (cur.moved.abs() as f64).powf(1.3) / 510.0;
        let sqrt_time = time.sqrt();
        let mut edge = 0.0;
        if cur.moved.abs() as f64 > 0.1 {
            if let Some(p) =
                prev.filter(|p| p.moved.abs() as f64 > 0.1 && sign(cur.moved) != sign(p.moved))
            {
                let reversal = (50f32.min(cur.moved.abs()) / 50.0) as f64;
                let previous = ((70f32.min(p.moved.abs()) / 70.0) as f64).max(0.38);
                v += 21.0 / (p.strain_time + 16.0).sqrt()
                    * reversal
                    * previous
                    * (1.0 - pow_i(time / 1000.0, 3)).max(0.0);
            }
            v += 12.5 * cur.moved.abs().min(82.0) as f64 / 246.0 / sqrt_time;
        }
        let mut same = 0;
        for k in 0..i.min(10) {
            let p = &d[i - 1 - k];
            if sign(cur.moved) != sign(p.moved) || cur.moved == 0.0 || p.moved == 0.0 {
                break;
            }
            let (a, b) = (
                (cur.moved as f64 / cur.strain_time).abs(),
                (p.moved as f64 / p.strain_time).abs(),
            );
            if (a / b - 1.0).abs() > 0.05 {
                break;
            }
            same += 1;
        }
        v *= pow_i(0.7, same);
        let lo = &objs[cur.last];
        if lo.hyper_distance <= 20.0 {
            if !lo.hyperdash() {
                edge += 5.7
            }
            v *= 1.0
                + edge
                    * ((20.0 - lo.hyper_distance) / 20.0) as f64
                    * ((cur.strain_time * rate).min(265.0) / 265.0).powf(1.5);
        }
        if i >= 2 {
            let (p, q) = (&d[i - 1], &d[i - 2]);
            if cur.exact.abs() <= 82.0
                && cur.exact == -p.exact
                && p.exact == -q.exact
                && cur.strain_time == p.strain_time
                && p.strain_time == q.strain_time
            {
                v = 0.0
            }
        }
        v / time
    };
    let (mut strain, mut peaks, mut peak, mut section_end) = (0.0f64, vec![], 0.0f64, 0.0f64);
    for i in 0..d.len() {
        if i == 0 {
            section_end = (d[i].start / 750.0).ceil() * 750.0
        }
        while d[i].start > section_end {
            peaks.push(peak);
            peak = strain * 0.2f64.powf((section_end - d[i - 1].start) / 1000.0);
            section_end += 750.0;
        }
        strain *= 0.2f64.powf(d[i].delta / 1000.0);
        strain += value(i);
        peak = peak.max(strain);
    }
    if d.is_empty() {
        return 0.0;
    }
    peaks.push(peak);
    let mut v: Vec<f64> = peaks.into_iter().filter(|&p| p > 0.0).collect();
    v.sort_by(|a, b| net_cmp(*b, *a));
    let (mut sum, mut w) = (0.0, 1.0);
    for p in v {
        sum += p * w;
        w *= 0.94
    }
    sum.sqrt() * 4.59
}

/// Every catch rating stable stores for the map: (mods, stars) per `catch_mod_combinations`.
pub fn catch_all(text: &str, window_height: u32, combo_colours: usize) -> Vec<(i32, f32)> {
    let (plain, flipped) = (crate::parse(text), crate::parse_mods(text, true));
    catch_mod_combinations()
        .into_iter()
        .map(|m| {
            (
                m,
                catch(
                    if m & HARD_ROCK != 0 { &flipped } else { &plain },
                    m,
                    window_height,
                    combo_colours,
                ) as f32,
            )
        })
        .collect()
}

// ---- osu!taiko ---------------------------------------------------------------------------------------------------------

/// The mods osu!taiko ratings depend on.
pub const TAIKO_MODS: i32 = EASY | HARD_ROCK | DOUBLE_TIME | HALF_TIME;

/// osu!taiko star rating of `bm` for `mods` (stable's taiko calculator, `crate::taiko::stars`).
pub fn taiko(bm: &Beatmap, mods: i32) -> f64 {
    crate::taiko::stars::stars(bm, mods)
}

/// Every taiko rating stable stores for the map: (mods, stars) per every subset of DT HT EZ HR (no DT+HT, no EZ+HR).
pub fn taiko_all(text: &str) -> Vec<(i32, f32)> {
    let bm = crate::parse(text);
    mania_mod_combinations(true)
        .into_iter()
        .map(|m| (m, taiko(&bm, m) as f32))
        .collect()
}

// ---- math helpers (stable's) ---------------------------------------------------------------------------------------

trait Radians {
    fn to_radians_net(self) -> f64;
}
impl Radians for f64 {
    fn to_radians_net(self) -> f64 {
        self * std::f64::consts::PI / 180.0
    }
}

fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if lo.is_nan() || hi.is_nan() {
        f64::NAN
    } else if v > hi {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}
pub(crate) fn reverse_lerp(x: f64, start: f64, end: f64) -> f64 {
    clamp((x - start) / (end - start), 0.0, 1.0)
}
fn smoothstep(x: f64, start: f64, end: f64) -> f64 {
    let x = clamp((x - start) / (end - start), 0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}
pub(crate) fn smootherstep(x: f64, start: f64, end: f64) -> f64 {
    let x = clamp((x - start) / (end - start), 0.0, 1.0);
    x * x * x * (x * (6.0 * x - 15.0) + 10.0)
}
fn smoothstep_bell(x: f64) -> f64 {
    let x = clamp((0.5 - (x - 0.5).abs()) * 2.0, 0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}
pub(crate) fn logistic(x: f64, midpoint: f64, multiplier: f64, max: f64) -> f64 {
    max / (1.0 + (multiplier * (midpoint - x)).exp())
}
pub(crate) fn logistic_exp(exponent: f64, max: f64) -> f64 {
    max / (1.0 + exponent.exp())
}
fn ms_to_bpm(ms: f64, delimiter: i32) -> f64 {
    60000.0 / (ms * delimiter as f64)
}
fn bpm_to_ms(bpm: f64, delimiter: i32) -> f64 {
    60000.0 / delimiter as f64 / bpm
}
pub(crate) fn norm(p: f64, values: &[f64]) -> f64 {
    values.iter().map(|x| x.powf(p)).sum::<f64>().powf(1.0 / p)
}
/// stable's integer power: plain products up to 5
fn pow_i(x: f64, n: i32) -> f64 {
    match n {
        0 => 1.0,
        1 => x,
        2 => x * x,
        3 => x * x * x,
        4 => x * x * x * x,
        5 => x * x * x * x * x,
        _ => x.powf(n as f64),
    }
}
fn pow_f(x: f64, e: f64) -> f64 {
    x.powf(e)
}
fn cube(x: f64) -> f64 {
    pow_i(x, 3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mod_combinations_are_stables() {
        let c = osu_mod_combinations();
        assert_eq!(c.len(), 36);
        assert!(
            c.contains(&0)
                && c.contains(&(HIDDEN | HARD_ROCK | DOUBLE_TIME | FLASHLIGHT))
                && !c.contains(&(EASY | HARD_ROCK))
        );
    }

    #[test]
    fn small_maps() {
        let head = "osu file format v14\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\nApproachRate:9\nSliderMultiplier:1.4\nSliderTickRate:1\n[TimingPoints]\n0,300,4,1,0,100,1,0\n[HitObjects]\n";
        assert_eq!(osu_from_text(head, 0, 480), 0.0);
        assert_eq!(
            osu_from_text(&format!("{head}256,192,1000,1,0\n"), 0, 480),
            0.0
        );
        let jumps: String = (0..64)
            .map(|i| {
                format!(
                    "{},{},{},1,0\n",
                    if i % 2 == 0 { 64 } else { 448 },
                    192,
                    1000 + i * 150
                )
            })
            .collect();
        let sliders = "100,100,12000,2,0,B|200:100|300:200,2,210\n300,300,13000,1,0\n256,192,14000,12,0,16000\n";
        let text = format!("{head}{jumps}{sliders}");
        let (nomod, dt, fl) = (
            osu_from_text(&text, 0, 480),
            osu_from_text(&text, DOUBLE_TIME, 480),
            osu_from_text(&text, FLASHLIGHT, 480),
        );
        assert!(nomod > 1.0 && nomod.is_finite(), "{nomod}");
        assert!(dt > nomod && fl > nomod, "{nomod} {dt} {fl}");
    }
}
