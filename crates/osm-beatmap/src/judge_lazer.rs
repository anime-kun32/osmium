//! osu!(lazer)'s osu! ruleset as lazer plays it without its Classic mod (osmium's Lazer mod): its hit windows and circle size,
//! its notelock (a click on a circle is blocked only while the circle before it is unjudged and still ahead in time; hitting a
//! circle misses every unjudged one before it), slider heads judged like circles, slider ticks / repeats / tail judged by the
//! follow circle as each comes up (the tail 36 ms early), spinners counted in whole turns with bonus spins, standardised scoring
//! (accuracy and combo, 1,000,000 at most, times lazer's mod multipliers), accuracy over every judgement, health with its drain and
//! end-of-combo bonus, the extra-life Easy, Sudden Death / Perfect fails and Relax / Spun Out as lazer does them.
//! It runs inside the osu! judge (`Run`) in place of stable's rules, one update per millisecond (live: per frame).
//! shortcut: a replay updates every ms with the cursor lerped (lazer updates at its frames and its draw rate), so a miss / tick can
//! land a frame apart; upgrade by stepping at lazer's frame times if a lazer replay ever judges differently.
use super::{
    Event, Obj, Part, Run, SpinSample, END_MISS, H100, H300, H50, HEAD, MISS, SLIDER_END, TICK,
    TICK_MISS,
};
use crate::{score::Mods, Beatmap, Kind};

/// A slider's own result, which lazer never shows: something on it was hit (with / without its tail) or nothing was.
pub const IGNORE_HIT_TAIL: i32 = 2;
pub const IGNORE_HIT: i32 = 1;
pub const IGNORE_MISS: i32 = -1;
/// A spinner's bonus results: a spin counted (10 points) and a bonus spin (50 points, the bonus sound).
pub const SMALL_BONUS: i32 = 4096;
pub const LARGE_BONUS: i32 = 16384;

/// lazer's hit results (the osu! ruleset's).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Res {
    Miss,
    Meh,
    Ok,
    Great,
    LargeTickMiss,
    LargeTickHit,
    SliderTailHit,
    SmallBonus,
    LargeBonus,
    IgnoreMiss,
    IgnoreHit,
}

impl Res {
    pub const ALL: [Res; 11] = [
        Res::Miss,
        Res::Meh,
        Res::Ok,
        Res::Great,
        Res::LargeTickMiss,
        Res::LargeTickHit,
        Res::SliderTailHit,
        Res::SmallBonus,
        Res::LargeBonus,
        Res::IgnoreMiss,
        Res::IgnoreHit,
    ];
    fn affects_combo(self) -> bool {
        matches!(
            self,
            Res::Miss
                | Res::Meh
                | Res::Ok
                | Res::Great
                | Res::LargeTickHit
                | Res::LargeTickMiss
                | Res::SliderTailHit
        )
    }
    fn is_hit(self) -> bool {
        !matches!(self, Res::Miss | Res::LargeTickMiss | Res::IgnoreMiss)
    }
    fn is_bonus(self) -> bool {
        matches!(self, Res::SmallBonus | Res::LargeBonus)
    }
    fn scorable(self) -> bool {
        !matches!(self, Res::IgnoreMiss | Res::IgnoreHit)
    }
    fn affects_accuracy(self) -> bool {
        self.scorable() && !self.is_bonus()
    }
    fn base(self) -> f64 {
        match self {
            Res::LargeTickHit => 30.0,
            Res::SliderTailHit => 150.0,
            Res::Meh => 50.0,
            Res::Ok => 100.0,
            Res::Great => 300.0,
            Res::SmallBonus => 10.0,
            Res::LargeBonus => 50.0,
            _ => 0.0,
        }
    }
    /// The name lazer's score info uses for it.
    pub fn key(self) -> &'static str {
        match self {
            Res::Miss => "miss",
            Res::Meh => "meh",
            Res::Ok => "ok",
            Res::Great => "great",
            Res::LargeTickMiss => "large_tick_miss",
            Res::LargeTickHit => "large_tick_hit",
            Res::SliderTailHit => "slider_tail_hit",
            Res::SmallBonus => "small_bonus",
            Res::LargeBonus => "large_bonus",
            Res::IgnoreMiss => "ignore_miss",
            Res::IgnoreHit => "ignore_hit",
        }
    }
}

/// What a result belongs to (lazer's health gain depends on it).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Of {
    Circle,
    Head,
    Tick,
    Repeat,
    Tail,
    Slider,
    Spinner,
    SpinTick,
}

/// lazer's `DifficultyRange`: `d` (0..10) onto min at 0, mid at 5, max at 10.
pub fn range(d: f64, min: f64, mid: f64, max: f64) -> f64 {
    if d > 5.0 {
        mid + (max - mid) * (d - 5.0) / 5.0
    } else if d < 5.0 {
        mid + (mid - min) * (d - 5.0) / 5.0
    } else {
        mid
    }
}

/// A difficulty value with Easy / Hard Rock applied as lazer does (single precision): halved, or × `hr` capped at 10.
fn adjusted(v: f64, hr: f32, mods: i32) -> f64 {
    let v = v as f32;
    let v = if mods & Mods::EASY != 0 { v * 0.5 } else { v };
    (if mods & Mods::HARD_ROCK != 0 {
        (v * hr).min(10.0)
    } else {
        v
    }) as f64
}

/// The map's (CS, AR, OD, HP) with Easy / Hard Rock.
fn difficulty(bm: &Beatmap, mods: i32) -> (f64, f64, f64, f64) {
    // (lazer keeps the map's values within 0..10)
    let d = |k: &str, def: f64| {
        bm.difficulty
            .get(k)
            .copied()
            .unwrap_or(def)
            .clamp(0.0, 10.0)
    };
    let od = d("OverallDifficulty", 5.0);
    (
        adjusted(d("CircleSize", 5.0), 1.3, mods),
        adjusted(d("ApproachRate", od), 1.4, mods),
        adjusted(od, 1.4, mods),
        adjusted(d("HPDrainRate", 5.0), 1.4, mods),
    )
}

/// The approach time of `bm` with `mods`.
pub fn map_preempt(bm: &Beatmap, mods: i32) -> i32 {
    preempt(difficulty(bm, mods).1)
}

/// The circle radius (osu! px) of `bm` with `mods`.
pub fn map_radius(bm: &Beatmap, mods: i32) -> f32 {
    radius(difficulty(bm, mods).0)
}

/// The hit windows (great, ok, meh) in ms for overall difficulty `od`: |offset| at most this gives that result.
pub fn hit_windows(od: f64) -> [f64; 3] {
    [
        (80.0, 50.0, 20.0),
        (140.0, 100.0, 60.0),
        (200.0, 150.0, 100.0),
    ]
    .map(|(a, b, c)| range(od, a, b, c).floor() - 0.5)
}

/// The circle radius in osu! pixels for circle size `cs` (lazer keeps stable's tiny rounding allowance).
pub fn radius(cs: f64) -> f32 {
    let scale = ((1.0 - 0.7f32 as f64 * ((cs - 5.0) / 5.0)) as f32) / 2.0 * 1.00041f32;
    64.0 * scale
}

/// Approach time for approach rate `ar`.
pub fn preempt(ar: f64) -> i32 {
    range(ar, 1800.0, 1200.0, 450.0) as i32
}

/// lazer's score multiplier of `mods` (its current one for osu!), with the rate of a Double Time / Half Time.
pub fn mod_multiplier(mods: i32) -> f64 {
    let has = |m: i32| mods & m != 0;
    let mut m = 1.0;
    if has(Mods::EASY) {
        m *= 0.8
    }
    if has(Mods::NO_FAIL) {
        m *= 0.5
    }
    let rate = crate::score::rate(mods);
    if has(Mods::HALF_TIME) {
        m *= (rate * 20.0) as i32 as f64 / 20.0 * 1.4 - 0.5
    }
    if has(Mods::HARD_ROCK) {
        m *= 1.09
    }
    if has(Mods::DOUBLE_TIME) {
        let v = (rate * 10.0) as i32 as f64 / 10.0;
        m *= (v - 1.0) * 0.46 + 1.0 - if v != 1.5 && v != 1.0 { 0.01 } else { 0.0 };
    }
    if has(Mods::HIDDEN) {
        m *= 1.04
    }
    if has(Mods::FLASHLIGHT) {
        m *= 1.2
    }
    if has(Mods::RELAX) || has(Mods::RELAX2) {
        m *= 0.1
    }
    if has(Mods::SPUN_OUT) {
        m *= 0.95
    }
    m
}

/// lazer's rank from its accuracy: X at 100 %, S from 95 %, A 90, B 80, C 70, else D; any miss turns S / X into A; Hidden and
/// Flashlight make S / X silver.
pub fn grade(accuracy: f64, misses: i32, mods: i32) -> crate::score::Grade {
    use crate::score::Grade::*;
    let silver = mods & (Mods::HIDDEN | Mods::FLASHLIGHT) != 0;
    let g = if accuracy == 1.0 {
        X
    } else if accuracy >= 0.95 {
        S
    } else if accuracy >= 0.9 {
        A
    } else if accuracy >= 0.8 {
        B
    } else if accuracy >= 0.7 {
        C
    } else {
        D
    };
    match g {
        X | S if misses > 0 => A,
        X if silver => XH,
        S if silver => SH,
        g => g,
    }
}

/// A play's lazer side as a snapshot hands it out: the accuracy after each event, the result counts and a perfect play's combo.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LazerPlay {
    pub accuracy: Vec<f64>,
    /// counts per `Res::ALL`, a perfect play's
    pub counts: [i32; 11],
    pub max_counts: [i32; 11],
    pub max_combo: i32,
    /// the total before lazer's mod multiplier, last result's
    pub score_without_mods: i64,
}

impl LazerPlay {
    pub fn count(&self, r: Res) -> i32 {
        self.counts[Res::ALL.iter().position(|&x| x == r).unwrap()]
    }
    /// (lazer's name, count) of every result, and a perfect play's
    #[allow(clippy::type_complexity)]
    pub fn statistics(&self) -> (Vec<(&'static str, i32)>, Vec<(&'static str, i32)>) {
        (
            Res::ALL
                .iter()
                .zip(self.counts)
                .map(|(r, n)| (r.key(), n))
                .collect(),
            Res::ALL
                .iter()
                .zip(self.max_counts)
                .map(|(r, n)| (r.key(), n))
                .collect(),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum NKind {
    Head,
    Tick,
    Repeat,
    Tail,
}

#[derive(Debug, Clone, Copy)]
struct Nested {
    t: f64,
    kind: NKind,
    progress: f64,
    judged: Option<bool>,
}

#[derive(Debug, Clone, Default)]
struct Spin {
    required: i32,
    ticks: i32,
    small_ticks: i32,
    ticks_done: i32,
    completed: i32,
    tracking: bool,
    mouse: bool,
    last_angle: Option<f32>,
    rotation: f32,
    // spin history: whole turns, the rotation summed, at the last whole turn, the current turn's furthest
    turns: i32,
    summed: f32,
    at_turn: f32,
    turn_max: f32,
    spm: Vec<(f64, f32)>,
    rpm: f64,
    last_t: Option<i32>,
    sampled: Option<i32>,
}

impl Spin {
    fn total(&self) -> f32 {
        360.0 * self.turns as f32 + self.turn_max
    }
    fn progress(&self) -> f32 {
        if self.required == 0 {
            1.0
        } else {
            (self.total() / 360.0 / self.required as f32).clamp(0.0, 1.0)
        }
    }
    fn report(&mut self, delta: f32) {
        if delta == 0.0 {
            return;
        }
        self.summed += delta;
        let cur = self.summed - self.at_turn;
        self.turn_max = self.turn_max.max(cur.abs());
        while self.turn_max >= 360.0 {
            let dir = (self.summed - self.at_turn).signum();
            self.turns += 1;
            self.at_turn += dir * 360.0;
            self.turn_max = (self.summed - self.at_turn).abs();
        }
    }
}

#[derive(Debug, Clone, Default)]
struct LObj {
    new_combo: bool,
    last_in_combo: bool,
    /// its own result was a hit (circle, slider, spinner)
    hit: bool,
    /// when its drawable expires once judged: 800 ms after a circle's hit, 100 ms after its miss (the fade), 240 ms after a slider's end
    expires: Option<f64>,
    /// when a missed slider head has faded out (100 ms after the miss): nothing hovers it from then
    head_gone: Option<f64>,
    // slider
    nested: Vec<Nested>,
    end: f64,
    duration: f64,
    slides: i32,
    length: f64,
    action: Option<i32>,
    accept_after: Option<i32>,
    last_pressed: i32,
    tracking: bool,
    mouse: bool,
    spin: Option<Spin>,
}

/// How long a missed circle / slider head takes to fade out (ms).
const GONE: f64 = 100.0;

/// Relax's own button state (lazer presses for you, alternating buttons): `pressed` is its button, `set` every button down (a
/// legacy replay's own and Relax's share it), `replay` the replay's buttons at the last update.
#[derive(Debug, Clone, Copy, Default)]
struct Relax {
    down: bool,
    was_left: bool,
    changed: f64,
    pressed: i32,
    set: i32,
    replay: i32,
}

/// The lazer rules' state inside a play.
#[derive(Debug, Clone)]
pub(super) struct Lazer {
    windows: [f64; 3],
    hp: f64,
    preempt: i32,
    objs: Vec<LObj>,
    base: f64,
    base_max: f64,
    judged_acc: i32,
    combo_portion: f64,
    bonus: f64,
    max_base: f64,
    max_combo_portion: f64,
    max_judged_acc: i32,
    max_combo: i32,
    multiplier: f64,
    combo_result: u8,
    retries: i32,
    pub(super) play: LazerPlay,
    relax: Relax,
    prev_t: Option<i32>,
    /// how many objects were on screen by the last update
    seen: usize,
    /// a replay recorded by lazer (or as lazer records them): Relax's presses are in its frames
    lazer_format: bool,
}

/// A slider's head, ticks, repeats and tail in time order (lazer's slider event generator; its legacy last tick isn't judged).
/// (`whole`: the slider's duration, end − start, which progress along it is measured over)
fn slider_nested(
    start: f64,
    span: f64,
    velocity: f64,
    tick: f64,
    length: f64,
    slides: i32,
    whole: f64,
) -> Vec<Nested> {
    let length = length.min(100000.0);
    let tick = tick.clamp(0.0, length);
    let min_from_end = velocity * 10.0;
    let duration = span * slides as f64;
    let progress = |t: f64| {
        if whole > 0.0 {
            ((t - start) / whole).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let mut out = vec![Nested {
        t: start,
        kind: NKind::Head,
        progress: 0.0,
        judged: None,
    }];
    for s in 0..slides {
        let span_start = start + s as f64 * span;
        let reversed = s % 2 == 1;
        let mut ticks = vec![];
        if tick != 0.0 {
            let mut d = tick;
            while d <= length {
                if d >= length - min_from_end {
                    break;
                }
                let p = d / length;
                let t = span_start + if reversed { 1.0 - p } else { p } * span;
                ticks.push(Nested {
                    t,
                    kind: NKind::Tick,
                    progress: progress(t),
                    judged: None,
                });
                d += tick;
            }
        }
        if reversed {
            ticks.reverse()
        }
        out.extend(ticks);
        if s < slides - 1 {
            let t = start + (s + 1) as f64 * span;
            out.push(Nested {
                t,
                kind: NKind::Repeat,
                progress: progress(t),
                judged: None,
            })
        }
    }
    out.push(Nested {
        t: start + duration,
        kind: NKind::Tail,
        progress: 1.0,
        judged: None,
    });
    out.sort_by(|a, b| a.t.total_cmp(&b.t));
    out
}

/// The times of a slider's ticks, repeats and tail (lazer's nested objects after its head).
pub fn nested_times(
    start: f64,
    span: f64,
    velocity: f64,
    tick: f64,
    length: f64,
    slides: i32,
) -> Vec<f64> {
    slider_nested(
        start,
        span,
        velocity,
        tick,
        length,
        slides,
        span * slides as f64,
    )
    .iter()
    .skip(1)
    .map(|n| n.t)
    .collect()
}

/// The judgements a perfect play gets, in lazer's order (each object's nested results before its own).
fn perfect_results(objs: &[LObj], spinner: impl Fn(usize) -> bool) -> Vec<(usize, Of, Res, f64)> {
    let mut out = vec![];
    for (i, o) in objs.iter().enumerate() {
        if let Some(s) = &o.spin {
            for k in 0..s.ticks {
                out.push((
                    i,
                    Of::SpinTick,
                    if k < s.small_ticks {
                        Res::SmallBonus
                    } else {
                        Res::LargeBonus
                    },
                    o.end,
                ))
            }
            out.push((i, Of::Spinner, Res::Great, o.end));
        } else if !o.nested.is_empty() {
            for n in &o.nested {
                let (of, r) = match n.kind {
                    NKind::Head => (Of::Head, Res::Great),
                    NKind::Tick => (Of::Tick, Res::LargeTickHit),
                    NKind::Repeat => (Of::Repeat, Res::LargeTickHit),
                    NKind::Tail => (Of::Tail, Res::SliderTailHit),
                };
                out.push((i, of, r, n.t));
            }
            out.push((i, Of::Slider, Res::IgnoreHit, o.end));
        } else if !spinner(i) {
            out.push((i, Of::Circle, Res::Great, o.end))
        }
    }
    out
}

impl Lazer {
    /// The lazer rules for `bm` with `mods`, re-placing `objs` (stacked with lazer's circle size). Returns it with its drain rate
    /// (health 0..200 per ms), drain spans, approach time, circle radius and (great, ok, meh) windows rounded down to whole ms.
    #[allow(clippy::type_complexity)]
    pub(super) fn new(
        bm: &Beatmap,
        mods: i32,
        objs: &mut [Obj],
        stable_radius: f32,
        version: i32,
    ) -> (Self, f64, Vec<(i32, i32, f64)>, i32, f32, [i32; 3]) {
        let (cs, ar, od, hp) = difficulty(bm, mods);
        let (windows, r, preempt) = (hit_windows(od), radius(cs), preempt(ar));
        let n = objs.len();
        let spinner = |i: usize| matches!(bm.hit_objects[i].kind, Kind::Spinner { .. });
        // lazer starts a combo with the first object after a break
        let mut after_break = vec![false; n];
        let mut b = 0;
        for (i, h) in bm.hit_objects.iter().enumerate() {
            while b < bm.breaks.len() && bm.breaks[b].0.max(bm.breaks[b].1) < h.time {
                after_break[i] = true;
                b += 1
            }
        }
        let new_combo = |i: usize| {
            after_break[i]
                || if spinner(i) {
                    bm.hit_objects[i].file_new_combo
                } else {
                    bm.hit_objects[i].new_combo
                }
        };
        let mut lo: Vec<LObj> = (0..n)
            .map(|i| {
                let h = &bm.hit_objects[i];
                let mut o = LObj {
                    new_combo: new_combo(i),
                    last_in_combo: i + 1 < n && !spinner(i + 1) && new_combo(i + 1),
                    end: objs[i].end as f64,
                    ..Default::default()
                };
                if let (Some(sl), Some(lt)) = (
                    &objs[i].slider,
                    objs[i].slider.as_ref().and_then(|s| s.lazer.as_ref()),
                ) {
                    (o.slides, o.length, o.duration) =
                        (sl.slides, sl.length, lt.duration(sl.slides));
                    o.end = lt.end;
                    o.nested = slider_nested(
                        h.time as f64,
                        lt.span,
                        lt.velocity,
                        lt.tick_distance,
                        sl.length,
                        sl.slides,
                        o.duration,
                    );
                }
                if let Kind::Spinner { end_time } = h.kind {
                    let secs = (end_time - h.time) as f64 / 1000.0;
                    let required = (range(od, 90.0, 150.0, 225.0) / 60.0 * secs + 0.0001) as i32;
                    let bonus = ((range(od, 250.0, 380.0, 430.0) / 60.0 * secs + 0.0001) as i32
                        - required
                        - 2)
                    .max(0);
                    o.spin = Some(Spin {
                        required,
                        small_ticks: required + 2,
                        ticks: bonus + required + 2,
                        ..Default::default()
                    });
                }
                // lazer stacks by its own circle size (spinners never stack)
                let shift = objs[i].stack as f32 * (stable_radius - r) / 10.0;
                if !spinner(i) {
                    objs[i].pos = (objs[i].pos.0 + shift, objs[i].pos.1 + shift)
                }
                o
            })
            .collect();
        // objects the play starts past are done
        for (o, l) in objs.iter().zip(lo.iter_mut()) {
            if o.judged {
                for x in &mut l.nested {
                    x.judged = Some(true)
                }
                if let Some(s) = &mut l.spin {
                    s.ticks_done = s.ticks
                }
            }
        }
        let mut lz = Self {
            windows,
            hp,
            preempt,
            objs: vec![],
            base: 0.0,
            base_max: 0.0,
            judged_acc: 0,
            combo_portion: 0.0,
            bonus: 0.0,
            max_base: 0.0,
            max_combo_portion: 0.0,
            max_judged_acc: 0,
            max_combo: 0,
            multiplier: mod_multiplier(mods),
            combo_result: 2,
            retries: if mods & Mods::EASY != 0 { 2 } else { 0 },
            play: LazerPlay::default(),
            relax: Relax::default(),
            prev_t: None,
            seen: 0,
            lazer_format: version >= 30000000,
        };
        // a perfect play: the score maxima and the health gains the drain rate is fitted to
        let perfect = perfect_results(&lo, spinner);
        let mut combo = 0;
        let mut gains = vec![];
        for &(i, of, res, t) in &perfect {
            if res.affects_combo() {
                combo += 1
            }
            lz.max_combo = lz.max_combo.max(combo);
            if res.affects_accuracy() {
                lz.max_base += res.base();
                lz.max_judged_acc += 1
            }
            if !res.is_bonus() && res.scorable() {
                lz.max_combo_portion += res.base() * (combo as f64).sqrt()
            }
            if !res.is_bonus() {
                gains.push((t, lz.health_gain(res, of)))
            }
            lz.play.max_counts[Res::ALL.iter().position(|&x| x == res).unwrap()] += 1;
            let _ = i;
        }
        lz.play.max_combo = lz.max_combo;
        // drain: from the first object to the last one's end, not from the last end before a break to the first start after it
        let first = bm.hit_objects.first().map_or(0.0, |h| h.time as f64);
        let last_end = lo.last().map_or(0.0, |o| o.end);
        let ends: Vec<f64> = lo.iter().map(|o| o.end).collect();
        let mut drain = vec![(first as i32, last_end as i32, 1.0)];
        for &(bs, be) in &bm.breaks {
            let from = ends
                .iter()
                .copied()
                .filter(|&e| e <= bs as f64)
                .last()
                .unwrap_or(f64::MIN);
            let to = bm
                .hit_objects
                .iter()
                .map(|h| h.time as f64)
                .find(|&s| s >= be as f64)
                .unwrap_or(f64::MAX);
            let (from, to) = (
                from.max(i32::MIN as f64) as i32,
                to.min(i32::MAX as f64) as i32,
            );
            drain = drain
                .into_iter()
                .flat_map(|(s, e, w)| {
                    if to <= s || from >= e {
                        return vec![(s, e, w)];
                    }
                    let mut v = vec![];
                    if from > s {
                        v.push((s, from, w))
                    }
                    if to < e {
                        v.push((to, e, w))
                    }
                    v
                })
                .collect();
        }
        let rate = drain_rate(&gains, first, &bm.breaks, range(hp, 0.99, 0.9, 0.4));
        lz.objs = lo;
        let w = windows.map(|x| x.ceil() as i32);
        (lz, rate * 200.0, drain, preempt, r, w)
    }

    /// lazer's health change for `res` on a part `of` an object (without the end-of-combo bonus), on its 0..1 scale.
    fn health_gain(&self, res: Res, of: Of) -> f64 {
        match res {
            Res::LargeTickMiss => range(self.hp, -0.02, -0.075, -0.14),
            Res::Miss => range(self.hp, -0.03, -0.125, -0.2),
            Res::SliderTailHit => 0.02,
            Res::LargeTickHit => {
                if of == Of::Tick {
                    0.015
                } else {
                    0.02
                }
            }
            Res::Meh => 0.002,
            Res::Ok => 0.011,
            Res::Great => 0.03,
            Res::SmallBonus => 0.0085,
            Res::LargeBonus => 0.01,
            Res::IgnoreHit | Res::IgnoreMiss => 0.0,
        }
    }

    fn result_for(&self, offset: f64) -> Option<Res> {
        let o = offset.abs();
        let [g, k, m] = self.windows;
        if o <= g {
            Some(Res::Great)
        } else if o <= k {
            Some(Res::Ok)
        } else if o <= m {
            Some(Res::Meh)
        } else if o <= 400.0 {
            Some(Res::Miss)
        } else {
            None
        }
    }
}

/// lazer's drain rate (health per ms): the fastest drain under which a perfect play's lowest health (no drain across breaks, which
/// `gains` don't fall in) lands within 0.01 of `target`, found by halving steps.
fn drain_rate(gains: &[(f64, f64)], start: f64, breaks: &[(i32, i32)], target: f64) -> f64 {
    if gains.len() <= 1 {
        return 0.0;
    }
    // (a 32-bit step count: when it overflows, its last step goes the other way and the search ends)
    let (mut adjustment, mut result) = (1i32, 1.0f64);
    while adjustment > 0 {
        let (mut health, mut lowest, mut b) = (1.0f64, 1.0f64, 0);
        for (i, &(t, amount)) in gains.iter().enumerate() {
            let mut last = if i > 0 { gains[i - 1].0 } else { start };
            while b < breaks.len() && breaks[b].1 as f64 <= t {
                last = t;
                b += 1
            }
            health -= (t - last) * result;
            lowest = lowest.min(health);
            health = (health + amount).min(1.0);
            if lowest < 0.0 {
                break;
            }
        }
        if (lowest - target).abs() <= 0.01 {
            break;
        }
        adjustment = adjustment.wrapping_mul(2);
        result += 1.0 / adjustment as f64 * (lowest - target).signum();
    }
    result
}

impl Run {
    /// Relax's buttons now (1 left, 2 right), under the Lazer mod and Relax.
    pub(super) fn lazer_relax_keys(&self) -> Option<i32> {
        self.lazer
            .as_ref()
            .filter(|_| self.mods & Mods::RELAX != 0)
            .map(|l| l.relax.pressed)
    }

    fn lz_alive(&self, lz: &Lazer, t: i32) -> usize {
        self.objs.partition_point(|o| o.start - lz.preempt <= t)
    }

    fn lz_hovered(&self, i: usize, p: (f32, f32)) -> bool {
        let o = &self.objs[i];
        (p.0 - o.pos.0).powi(2) + (p.1 - o.pos.1).powi(2) <= self.radius * self.radius
    }

    /// A slider's follow position at whole-slider `progress` (0..1), stacked.
    fn lz_curve(&self, lz: &Lazer, i: usize, progress: f64) -> (f32, f32) {
        let _ = lz;
        let o = &self.objs[i];
        let Some((sl, lt)) = o.slider.as_ref().and_then(|s| Some((s, s.lazer.as_ref()?))) else {
            return o.pos;
        };
        self.slider_pos(i, lt.curve_at(sl.slides, progress))
    }

    fn lz_in_follow(&self, lz: &Lazer, i: usize, t: i32, cur: (f32, f32), expanded: bool) -> bool {
        let l = &lz.objs[i];
        if !l.mouse {
            return false;
        }
        let progress = if l.duration > 0.0 {
            (t as f64 - self.objs[i].start as f64) / l.duration
        } else {
            1.0
        };
        let c = self.lz_curve(lz, i, progress);
        let r = self.radius * if expanded { 2.4 } else { 1.0 };
        (cur.0 - c.0).powi(2) + (cur.1 - c.1).powi(2) <= r * r
    }

    /// One lazer update at `t`: the buttons that went down (left first), then the objects (latest first), with the cursor at `cur`
    /// and `held` buttons (1 left, 2 right).
    pub(super) fn lazer_step(
        &mut self,
        t: i32,
        cur: (f32, f32),
        held: i32,
        lnew: bool,
        rnew: bool,
    ) {
        let mut lz = self.lazer.take().expect("lazer rules");
        let elapsed = lz.prev_t.map_or(0, |p| t - p).max(0);
        lz.prev_t = Some(t);
        let hi = self.lz_alive(&lz, t);
        // the cursor's place reaches the sliders and spinners that were on screen by the update before, moving or not (they forget it
        // when they appear, and hear of it from the next update on)
        for l in &mut lz.objs[..lz.seen.min(hi)] {
            if !l.mouse {
                l.mouse = true;
                if let Some(s) = &mut l.spin {
                    s.mouse = true
                }
            }
        }
        lz.seen = hi;
        // Relax presses for the player (whose own buttons don't count live); a lazer-format replay already holds its presses, a legacy
        // one gets them on top of its own
        let relax = self.mods & Mods::RELAX != 0 && !(self.replay && lz.lazer_format);
        let held = if relax {
            // a legacy replay's buttons go into the set Relax presses into: one let go leaves it (whoever pressed it), one that
            // goes down is a press only when the set didn't hold it
            if self.replay {
                let was = std::mem::replace(&mut lz.relax.replay, held);
                lz.relax.set &= !(was & !held);
                for side in [1, 2] {
                    if held & !was & side != 0 {
                        self.lz_set_press(&mut lz, t, cur, side)
                    }
                }
            }
            self.lz_relax(&mut lz, t, cur)
        } else {
            if lnew {
                self.lz_press(&mut lz, t, cur, 1)
            }
            if rnew && self.fail.is_none() {
                self.lz_press(&mut lz, t, cur, 2)
            }
            held
        };
        for i in (0..hi).rev() {
            if self.fail.is_some() {
                break;
            }
            if lz.objs[i].spin.is_some() {
                self.lz_spinner(&mut lz, i, t, cur, held, elapsed)
            } else if self.objs[i].slider.is_some() {
                self.lz_slider(&mut lz, i, t, cur, held)
            } else if !self.objs[i].judged && (t - self.objs[i].start) as f64 > lz.windows[2] {
                self.objs[i].judged = true;
                self.lz_unblock(&mut lz, i, t);
                self.lz_apply(&mut lz, i, Of::Circle, Res::Miss, Res::Great, t);
            }
        }
        self.lazer = Some(lz);
    }

    /// A button press at `t`: the earliest unjudged circle / slider head under the cursor takes it (shaking when blocked or too early).
    fn lz_press(&mut self, lz: &mut Lazer, t: i32, cur: (f32, f32), side: i32) {
        let hi = self.lz_alive(lz, t);
        let Some(i) = (0..hi).find(|&i| {
            let o = &self.objs[i];
            lz.objs[i].spin.is_none()
                && !(if o.slider.is_some() {
                    o.head_judged
                } else {
                    o.judged
                })
                && self.lz_hovered(i, cur)
        }) else {
            return;
        };
        let start = self.objs[i].start;
        let res = lz.result_for((t - start) as f64);
        // blocked while the last circle or slider head before it is unjudged and still ahead in time
        // (among the objects still on screen)
        let before = (0..i).rev().find(|&j| {
            self.objs[j].start < start
                && lz.objs[j].spin.is_none()
                && lz.objs[j].expires.is_none_or(|e| (t as f64) < e)
        });
        let blocked = before.is_some_and(|j| {
            let o = &self.objs[j];
            !(if o.slider.is_some() {
                o.head_judged
            } else {
                o.judged
            }) && t < o.start
        });
        let is_slider = self.objs[i].slider.is_some();
        match res.filter(|_| !blocked) {
            None => std::sync::Arc::make_mut(&mut self.shakes).push((i, t)),
            Some(res) => {
                if is_slider {
                    self.lz_head(lz, i, res, t, Some(cur))
                } else {
                    self.objs[i].judged = true;
                    self.lz_unblock(lz, i, t);
                    self.aim = Some(cur);
                    self.lz_apply(lz, i, Of::Circle, res, Res::Great, t);
                    self.aim = None;
                }
            }
        }
        // the head remembers the button that first pressed it, whatever came of the press
        if is_slider && lz.objs[i].action.is_none() {
            lz.objs[i].action = Some(side)
        }
    }

    /// A slider head's result; `cur` when the player hit it (the follow circle then takes the ticks already passed).
    fn lz_head(&mut self, lz: &mut Lazer, i: usize, res: Res, t: i32, cur: Option<(f32, f32)>) {
        self.objs[i].head_judged = true;
        self.objs[i].head_hit = res.is_hit();
        self.objs[i].head_code = code_of(Of::Head, res);
        lz.objs[i].nested[0].judged = Some(res.is_hit());
        if !res.is_hit() {
            lz.objs[i].head_gone = Some(t as f64 + GONE)
        }
        self.lz_unblock(lz, i, t);
        self.aim = cur;
        self.lz_apply(lz, i, Of::Head, res, Res::Great, t);
        self.aim = None;
        let Some(cur) = cur.filter(|_| res.is_hit()) else {
            return;
        };
        if !self.lz_in_follow(lz, i, t, cur, true) {
            return;
        }
        let due: Vec<usize> = (0..lz.objs[i].nested.len())
            .take_while(|&k| lz.objs[i].nested[k].t <= t as f64)
            .filter(|&k| lz.objs[i].nested[k].judged.is_none())
            .collect();
        let r = self.radius * 2.4;
        let all = due.iter().all(|&k| {
            let c = self.lz_curve(lz, i, lz.objs[i].nested[k].progress);
            (c.0 - cur.0).powi(2) + (c.1 - cur.1).powi(2) <= r * r
        });
        for k in due {
            self.lz_nested(lz, i, k, all, t)
        }
        let inner = self.lz_in_follow(lz, i, t, cur, false);
        let held = if self.mods & Mods::RELAX != 0 && !(self.replay && lz.lazer_format) {
            lz.relax.set
        } else {
            self.prev_btn
        };
        self.lz_track(lz, i, t, all || inner, held);
    }

    /// Hitting (or missing) a circle / slider head misses every unjudged one before it.
    fn lz_unblock(&mut self, lz: &mut Lazer, i: usize, t: i32) {
        let start = self.objs[i].start;
        for j in 0..i {
            if self.objs[j].start >= start || lz.objs[j].spin.is_some() {
                continue;
            }
            if self.objs[j].slider.is_some() {
                if !self.objs[j].head_judged {
                    self.lz_head(lz, j, Res::Miss, t, None)
                }
            } else if !self.objs[j].judged {
                self.objs[j].judged = true;
                self.lz_apply(lz, j, Of::Circle, Res::Miss, Res::Great, t);
            }
        }
    }

    /// Nested object `k` of slider `i` hit / missed.
    fn lz_nested(&mut self, lz: &mut Lazer, i: usize, k: usize, hit: bool, t: i32) {
        lz.objs[i].nested[k].judged = Some(hit);
        let n = lz.objs[i].nested[k];
        let (of, max, miss) = match n.kind {
            NKind::Tail => (Of::Tail, Res::SliderTailHit, Res::IgnoreMiss),
            NKind::Repeat => (Of::Repeat, Res::LargeTickHit, Res::LargeTickMiss),
            _ => (Of::Tick, Res::LargeTickHit, Res::LargeTickMiss),
        };
        let pos = self.lz_curve(lz, i, n.progress);
        self.lz_apply_at(lz, i, of, if hit { max } else { miss }, max, t, pos);
    }

    /// The follow circle's tracking update: a valid position (`valid`) with a valid button held. Until the other button is let go
    /// after the head was hit, only the button that hit it counts.
    fn lz_track(&mut self, lz: &mut Lazer, i: usize, t: i32, valid: bool, held: i32) {
        let l = &mut lz.objs[i];
        if l.action.is_none() {
            l.accept_after = None
        }
        if let (Some(a), None) = (l.action, l.accept_after) {
            if l.last_pressed & (3 - a) == 0 {
                l.accept_after = Some(t)
            }
        }
        l.last_pressed = held;
        let allowed = match (l.action, l.accept_after) {
            (Some(a), None) => a,
            (Some(a), Some(after)) if t <= after => a,
            _ => 3,
        };
        let tracking = (!self.objs[i].judged || t as f64 <= l.end) && valid && held & allowed != 0;
        l.tracking = tracking;
        if tracking != self.objs[i].tracking {
            if tracking {
                (self.objs[i].tracking, self.objs[i].track_since) = (true, t);
                self.tracking.push(i)
            } else {
                self.close_follow(i, t)
            }
        }
    }

    fn lz_slider(&mut self, lz: &mut Lazer, i: usize, t: i32, cur: (f32, f32), held: i32) {
        let valid = self.lz_in_follow(lz, i, t, cur, lz.objs[i].tracking);
        self.lz_track(lz, i, t, valid, held);
        if self.objs[i].judged {
            return;
        }
        // ticks, then repeats, then the tail, once the head is judged
        let n = lz.objs[i].nested.len();
        let last_tick = (0..n)
            .rev()
            .find(|&k| matches!(lz.objs[i].nested[k].kind, NKind::Tick | NKind::Repeat));
        for kind in [NKind::Tick, NKind::Repeat, NKind::Tail] {
            for k in 0..n {
                let x = lz.objs[i].nested[k];
                if x.kind != kind || x.judged.is_some() || !self.objs[i].head_judged {
                    continue;
                }
                let offset = t as f64 - x.t;
                if kind == NKind::Tail {
                    if offset < -36.0
                        || last_tick.is_some_and(|l| lz.objs[i].nested[l].judged.is_none())
                    {
                        continue;
                    }
                } else if offset < 0.0 {
                    continue;
                }
                if lz.objs[i].tracking {
                    self.lz_nested(lz, i, k, true, t)
                } else if offset >= 0.0 {
                    self.lz_nested(lz, i, k, false, t)
                }
                if self.fail.is_some() {
                    return;
                }
            }
        }
        if !self.objs[i].head_judged && (t - self.objs[i].start) as f64 > lz.windows[2] {
            self.lz_head(lz, i, Res::Miss, t, None)
        }
        if self.fail.is_some() {
            return;
        }
        let tail_done = lz.objs[i].nested.last().is_some_and(|x| x.judged.is_some());
        if tail_done && t as f64 >= lz.objs[i].end {
            let any = lz.objs[i].nested.iter().any(|x| x.judged == Some(true));
            self.objs[i].judged = true;
            let pos = self.lz_curve(lz, i, 1.0);
            self.lz_apply_at(
                lz,
                i,
                Of::Slider,
                if any { Res::IgnoreHit } else { Res::IgnoreMiss },
                Res::IgnoreHit,
                t,
                pos,
            );
        }
    }

    fn lz_spinner(
        &mut self,
        lz: &mut Lazer,
        i: usize,
        t: i32,
        cur: (f32, f32),
        held: i32,
        elapsed: i32,
    ) {
        let (start, end) = (self.objs[i].start, self.objs[i].end);
        let rate = crate::score::rate(self.mods) as f32;
        let spun_out = self.mods & Mods::SPUN_OUT != 0;
        let judged = self.objs[i].judged;
        // (lazer puts every spinner at the playfield's centre)
        let centre = (256.0f32, 192.0f32);
        let s = lz.objs[i].spin.as_mut().unwrap();
        let spinnable = start <= t && t < end;
        let add = |s: &mut Spin, delta: f32| {
            if spinnable {
                let d = delta * rate.abs();
                s.rotation += d;
                s.report(d)
            }
        };
        if spun_out {
            s.tracking = spinnable;
            let speed = 1.01 * s.required as f32 / (end - start) as f32;
            add(
                s,
                (elapsed as f32 / rate * speed * std::f32::consts::PI * 2.0).to_degrees(),
            );
        } else {
            s.tracking = spinnable && !judged && held != 0
        }
        // (Spun Out's spinner takes no input: the cursor adds nothing)
        if s.mouse && !spun_out {
            let angle = -(cur.0 - centre.0).atan2(cur.1 - centre.1).to_degrees();
            let mut delta = s.last_angle.map_or(0.0, |l| angle - l);
            if delta > 180.0 {
                delta -= 360.0
            }
            if delta < -180.0 {
                delta += 360.0
            }
            if s.tracking {
                add(s, delta)
            }
            s.last_angle = Some(angle);
        }
        if judged {
            return;
        }
        let progress = s.progress();
        if t >= start && t >= end {
            // the end: unearned bonus spins lapse, then the spinner's own result
            lz.play.counts[Res::ALL.iter().position(|&x| x == Res::IgnoreMiss).unwrap()] +=
                s.ticks - s.ticks_done;
            s.ticks_done = s.ticks;
            let res = if progress >= 1.0 {
                Res::Great
            } else if progress > 0.9 {
                Res::Ok
            } else if progress > 0.75 {
                Res::Meh
            } else {
                Res::Miss
            };
            self.objs[i].judged = true;
            self.lz_apply(lz, i, Of::Spinner, res, Res::Great, t);
            return;
        }
        // spins per minute over the last 595 ms
        if t <= end && s.last_t != Some(t) {
            let total = s.total();
            // (against the newest record that dropped out of the 595 ms, else the oldest one)
            if let Some(&first) = s.spm.first() {
                let kept = s
                    .spm
                    .iter()
                    .position(|&(st, _)| t as f64 - st <= 595.0)
                    .unwrap_or(s.spm.len());
                let (st, rot) = if kept > 0 { s.spm[kept - 1] } else { first };
                s.spm.drain(..kept);
                s.rpm = (total - rot) as f64 / (t as f64 - st) * 1000.0 * 60.0 / 360.0;
            }
            s.spm.push((t as f64, total));
            s.last_t = Some(t);
        }
        // a whole turn earns the next bonus spin
        let spins = (s.total() / 360.0) as i32;
        let mut earned = vec![];
        let turned = s.completed != spins;
        while s.completed < spins {
            if s.ticks_done < s.ticks {
                earned.push(s.ticks_done < s.small_ticks);
                s.ticks_done += 1
            }
            s.completed += 1;
        }
        // (and on every whole spin: the bonus counter changes then)
        if t >= start && (turned || s.sampled.is_none_or(|p| t - p >= 16)) {
            s.sampled = Some(t);
            let state = if progress >= 1.0 {
                2
            } else if s.completed >= s.required / 4 {
                1
            } else {
                0
            };
            let sample = SpinSample {
                obj: i,
                t,
                angle: (s.rotation as f64).to_radians(),
                rot: s.total() as f64 / 360.0,
                count: s.completed,
                req: s.required.max(1),
                rpm: s.rpm,
                vel: 0.0,
                state,
                bonus_from: s.small_ticks,
                bonus_max: s.ticks - s.small_ticks,
            };
            self.spins.push(sample);
        }
        for small in earned {
            self.lz_apply(
                lz,
                i,
                Of::SpinTick,
                if small {
                    Res::SmallBonus
                } else {
                    Res::LargeBonus
                },
                if small {
                    Res::SmallBonus
                } else {
                    Res::LargeBonus
                },
                t,
            )
        }
    }

    /// Relax: lazer presses (alternating buttons) for a circle or slider head under the cursor within its window, holds on a slider
    /// the cursor follows and on a spinner, and lets go 50 ms after nothing needs it. Returns the buttons held (with a legacy
    /// replay's own).
    fn lz_relax(&mut self, lz: &mut Lazer, t: i32, cur: (f32, f32)) -> i32 {
        let (mut hold, mut hit) = (false, false);
        for i in 0..self.objs.len() {
            let o = &self.objs[i];
            if (t as f64) < o.start as f64 - 12.0 {
                break;
            }
            if o.start - lz.preempt > t {
                break;
            }
            if lz.objs[i].expires.is_some_and(|e| t as f64 >= e) {
                continue;
            }
            if lz.objs[i].hit || (o.end != o.start && (t as f64) > lz.objs[i].end) {
                continue;
            }
            let circle =
                |r: &Self| r.lz_hovered(i, cur) && (t - r.objs[i].start) as f64 <= lz.windows[2];
            if lz.objs[i].spin.is_some() {
                hold |= lz.objs[i].spin.as_ref().unwrap().required > 0
            } else if o.slider.is_some() {
                if !self.objs[i].head_hit && lz.objs[i].head_gone.is_none_or(|g| (t as f64) < g) {
                    hit |= circle(self)
                }
                hold |= self.lz_in_follow(lz, i, t, cur, lz.objs[i].tracking);
            } else {
                hit |= circle(self)
            }
        }
        let change = |r: &mut Self, lz: &mut Lazer, down: bool| {
            if lz.relax.down == down {
                return;
            }
            (lz.relax.down, lz.relax.changed) = (down, t as f64);
            if down {
                let side = if lz.relax.was_left { 1 } else { 2 };
                lz.relax.pressed = side;
                lz.relax.was_left = !lz.relax.was_left;
                r.lz_set_press(lz, t, cur, side);
            } else {
                lz.relax.set &= !lz.relax.pressed;
                lz.relax.pressed = 0
            }
        };
        if hit {
            change(self, lz, false);
            change(self, lz, true)
        }
        if hold {
            change(self, lz, true)
        } else if lz.relax.down && t as f64 - lz.relax.changed > 50.0 {
            change(self, lz, false)
        }
        lz.relax.set
    }

    /// `side` goes down under Relax: a press unless that button is down already (lazer's pressed actions hold each button once).
    fn lz_set_press(&mut self, lz: &mut Lazer, t: i32, cur: (f32, f32), side: i32) {
        if lz.relax.set & side != 0 {
            return;
        }
        lz.relax.set |= side;
        self.lz_press(lz, t, cur, side);
    }

    fn lz_apply(&mut self, lz: &mut Lazer, i: usize, of: Of, res: Res, max: Res, t: i32) {
        let pos = match of {
            Of::Head => self.lz_curve(lz, i, 0.0),
            _ => self.objs[i].pos,
        };
        self.lz_apply_at(lz, i, of, res, max, t, pos)
    }

    /// A result into lazer's health and score processors, the fail rules and the event list.
    #[allow(clippy::too_many_arguments)]
    fn lz_apply_at(
        &mut self,
        lz: &mut Lazer,
        i: usize,
        of: Of,
        res: Res,
        max: Res,
        t: i32,
        pos: (f32, f32),
    ) {
        if self.fail.is_some() {
            return;
        }
        self.drain_to(t);
        // health: the combo's worst result so far decides the bonus its last object's hit adds
        let top = matches!(of, Of::Circle | Of::Slider | Of::Spinner);
        let (new_combo, last_in_combo) = (lz.objs[i].new_combo, lz.objs[i].last_in_combo);
        if top {
            lz.objs[i].hit = res.is_hit();
            lz.objs[i].expires = match of {
                Of::Circle => Some(t as f64 + if res.is_hit() { 800.0 } else { GONE }),
                Of::Slider => Some(lz.objs[i].end + 240.0),
                _ => None,
            };
        }
        if top && new_combo {
            lz.combo_result = 2
        }
        match res {
            Res::LargeTickMiss | Res::Ok => lz.combo_result = lz.combo_result.min(1),
            Res::Meh | Res::Miss => lz.combo_result = 0,
            _ => {}
        }
        if of == Of::Tail && !res.is_hit() {
            lz.combo_result = lz.combo_result.min(1)
        }
        let mut gain = lz.health_gain(res, of);
        if top && last_in_combo && res.is_hit() {
            gain += [0.03, 0.05, 0.07][lz.combo_result as usize]
        }
        self.hp = ((self.hp / 200.0 + gain).clamp(0.0, 1.0)) * 200.0;
        // a fail: no health left (not on bonus results), or Sudden Death / Perfect's rule; Easy spends a life (full health) instead
        let low = !max.is_bonus() && res != Res::IgnoreHit && self.hp / 200.0 < 1e-7;
        let sd = self.mods & 0x20 != 0 && res.affects_combo() && !res.is_hit();
        let relevant = |r: Res| r.affects_accuracy() || r.affects_combo();
        let min = match max {
            Res::Great => Res::Miss,
            Res::IgnoreHit | Res::SmallBonus | Res::LargeBonus | Res::SliderTailHit => {
                Res::IgnoreMiss
            }
            _ => Res::LargeTickMiss,
        };
        let pf = self.mods & Mods::PERFECT != 0
            && (relevant(min) || relevant(max) || relevant(res))
            && res != max;
        let can_fail =
            self.mods & Mods::NO_FAIL == 0 && (!self.replay || self.replay_to_end) && !self.test;
        if (low || sd || pf) && can_fail {
            if lz.retries > 0 {
                lz.retries -= 1;
                self.hp = 200.0;
                std::sync::Arc::make_mut(&mut self.recovered).push(t)
            } else if self.continuous {
                self.emptied = Some(t)
            } else {
                self.fail = Some(t)
            }
        }
        // score
        if res.affects_combo() {
            if res.is_hit() {
                self.combo += 1
            } else {
                self.combo = 0
            }
        }
        if max.affects_accuracy() {
            lz.base_max += max.base();
            lz.judged_acc += 1
        }
        if res.affects_accuracy() {
            lz.base += res.base()
        }
        if res.is_bonus() {
            lz.bonus += res.base()
        } else if res.scorable() {
            lz.combo_portion += max.base() * (self.combo as f64).sqrt()
        }
        let accuracy = if lz.base_max > 0.0 {
            lz.base / lz.base_max
        } else {
            1.0
        };
        let combo_progress = if lz.max_combo_portion > 0.0 {
            lz.combo_portion / lz.max_combo_portion
        } else {
            1.0
        };
        let acc_progress = if lz.max_judged_acc > 0 {
            lz.judged_acc as f64 / lz.max_judged_acc as f64
        } else {
            1.0
        };
        let raw = (500000.0 * accuracy * combo_progress
            + 500000.0 * accuracy.powi(5) * acc_progress
            + lz.bonus)
            .round_ties_even();
        self.score = (raw * lz.multiplier).round_ties_even() as i32;
        lz.play.score_without_mods = raw as i64;
        match res {
            Res::Great => self.n[0] += 1,
            Res::Ok => self.n[1] += 1,
            Res::Meh => self.n[2] += 1,
            Res::Miss => self.n[3] += 1,
            _ => {}
        }
        lz.play.counts[Res::ALL.iter().position(|&x| x == res).unwrap()] += 1;
        lz.play.accuracy.push(accuracy);
        let part = match of {
            Of::Circle => Part::Circle,
            Of::Head => Part::Head,
            Of::Tick => Part::Tick,
            Of::Repeat => Part::Repeat,
            Of::Tail => Part::End,
            Of::Slider => Part::Final,
            Of::Spinner | Of::SpinTick => Part::Spin,
        };
        let mut code = code_of(of, res);
        if of == Of::Slider
            && res == Res::IgnoreHit
            && lz.objs[i]
                .nested
                .last()
                .is_some_and(|x| x.judged == Some(true))
        {
            code = IGNORE_HIT_TAIL
        }
        self.events.push(Event {
            t,
            obj: i,
            part,
            code,
            pos,
            score: self.score,
            combo: self.combo,
            hp: self.hp,
            n300: self.n[0],
            n100: self.n[1],
            n50: self.n[2],
            miss: self.n[3],
            geki: 0,
            katu: 0,
            update: self.update,
            aim: self.aim,
        });
    }
}

/// A legacy replay's frames as lazer reads them: stable's two leading frames put in order, its (256, −500) placeholder frames
/// dropped, then any frame earlier than the one before it.
pub fn clean_frames(f: &mut Vec<super::Input>) {
    if f.len() >= 2 && f[1].t < f[0].t {
        (f[1].t, f[0].t) = (f[0].t, 0)
    }
    if f.len() >= 3 && f[0].t > f[2].t {
        (f[0].t, f[1].t) = (f[2].t, f[2].t)
    }
    let placeholder = |i: &super::Input| i.x == 256.0 && i.y == -500.0;
    if f.len() >= 2 && placeholder(&f[1]) {
        f.remove(1);
    }
    if !f.is_empty() && placeholder(&f[0]) {
        f.remove(0);
    }
    let mut last = i32::MIN;
    f.retain(|i| {
        let keep = i.t >= last;
        if keep {
            last = i.t
        }
        keep
    });
}

/// The event code a result shows as (stable's codes, so sounds and drawing follow).
fn code_of(of: Of, res: Res) -> i32 {
    match res {
        Res::Great => H300,
        Res::Ok => H100,
        Res::Meh => H50,
        Res::Miss => MISS,
        Res::LargeTickHit => {
            if of == Of::Repeat {
                HEAD
            } else {
                TICK
            }
        }
        Res::LargeTickMiss => {
            if of == Of::Tail {
                END_MISS
            } else {
                TICK_MISS
            }
        }
        Res::SliderTailHit => SLIDER_END,
        Res::SmallBonus => SMALL_BONUS,
        Res::LargeBonus => LARGE_BONUS,
        Res::IgnoreHit => IGNORE_HIT,
        Res::IgnoreMiss => {
            if of == Of::Tail {
                END_MISS
            } else {
                IGNORE_MISS
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_radius_multiplier_grade() {
        assert_eq!(hit_windows(8.0), [31.5, 75.5, 119.5]);
        assert_eq!(hit_windows(5.0), [49.5, 99.5, 149.5]);
        assert!((radius(4.0) as f64 - 36.48 * 1.00041).abs() < 1e-3);
        assert_eq!(preempt(9.0), 600);
        assert!(
            (mod_multiplier(Mods::HIDDEN | Mods::HARD_ROCK | Mods::DOUBLE_TIME)
                - 1.04 * 1.09 * 1.23)
                .abs()
                < 1e-9
        );
        assert!((mod_multiplier(Mods::HALF_TIME) - 0.55).abs() < 1e-9);
        use crate::score::Grade::*;
        assert_eq!(grade(1.0, 0, 8), XH);
        assert_eq!(grade(0.97, 1, 0), A);
        assert_eq!(grade(0.95, 0, 0), S);
        assert_eq!(grade(0.69, 0, 0), D);
    }

    #[test]
    fn slider_parts() {
        // 2 passes of 100 px at 0.1 px/ms, ticks every 25 px: 3 ticks a pass, a repeat, the tail
        let n = slider_nested(0.0, 1000.0, 0.1, 25.0, 100.0, 2, 2000.0);
        let kinds: Vec<_> = n.iter().map(|x| x.kind).collect();
        use NKind::*;
        assert_eq!(
            kinds,
            vec![Head, Tick, Tick, Tick, Repeat, Tick, Tick, Tick, Tail]
        );
        assert_eq!(
            n.iter().map(|x| x.t).collect::<Vec<_>>(),
            vec![0.0, 250.0, 500.0, 750.0, 1000.0, 1250.0, 1500.0, 1750.0, 2000.0]
        );
        // a tick within 10 ms of travel of the end is dropped
        assert_eq!(
            slider_nested(0.0, 1000.0, 0.1, 99.5, 100.0, 1, 1000.0).len(),
            2
        );
    }

    #[test]
    fn spin_history_counts_turns_either_way() {
        let mut s = Spin {
            required: 2,
            ..Default::default()
        };
        for _ in 0..8 {
            s.report(90.0)
        }
        assert_eq!(s.total(), 720.0);
        // (turning back counts too: the turn's furthest point either way)
        s.report(-90.0);
        assert_eq!(s.total(), 810.0);
        assert_eq!(s.progress(), 1.0);
    }

    fn lazer_map(objs: &str) -> Beatmap {
        crate::parse(&format!("osu file format v14\n[General]\nStackLeniency:0\n[Difficulty]\nHPDrainRate:5\nCircleSize:4\nOverallDifficulty:5\nApproachRate:9\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n{objs}"))
    }

    /// Spun Out's spinner takes no input: a cursor turning the other way as fast doesn't hold it back.
    #[test]
    fn spun_out_ignores_the_cursor() {
        let bm = lazer_map("256,192,1000,12,0,3000\n");
        let inputs: Vec<_> = (0..=310)
            .map(|k| {
                let a = k as f32 * 10.0 / 1000.0 * 2.525 * std::f32::consts::TAU;
                crate::judge::Input {
                    t: k * 10,
                    x: 256.0 + 50.0 * a.sin(),
                    y: 192.0 + 50.0 * a.cos(),
                    keys: 0,
                }
            })
            .collect();
        let j = crate::judge::judge(&bm, Mods::LAZER | Mods::SPUN_OUT, &inputs);
        assert_eq!(j.events.last().map(|e| e.code), Some(H300));
    }

    /// Relax on a legacy replay: the replay's buttons and Relax's are one set of pressed buttons, and a missed circle fades out.
    #[test]
    fn relax_shares_the_replays_buttons() {
        // two circles on one spot, a replay that clicks 5 ms into the first (Relax already hit it, 12 ms early, with the right button)
        let bm = lazer_map("100,100,1000,1,0\n100,100,1380,1,0\n");
        let play = |keys: i32| {
            let f = |t: i32, keys: i32| crate::judge::Input {
                t,
                x: 100.0,
                y: 100.0,
                keys,
            };
            crate::judge::judge(
                &bm,
                Mods::LAZER | Mods::RELAX,
                &[f(0, 0), f(1005, keys), f(1300, 0), f(2000, 0)],
            )
        };
        // the same button: it is down already, no press; Relax hits the second circle in time
        let j = play(2);
        assert_eq!(
            j.events
                .iter()
                .map(|e| (e.obj, e.code, e.t))
                .collect::<Vec<_>>(),
            [(0, H300, 988), (1, H300, 1368)]
        );
        // the other button: a press, far too early for the second circle (a miss); Relax doesn't press on it once it faded
        let j = play(1);
        assert_eq!(
            j.events
                .iter()
                .map(|e| (e.obj, e.code, e.t))
                .collect::<Vec<_>>(),
            [(0, H300, 988), (1, MISS, 1005)]
        );
    }

    /// A slider is followed by a cursor that never moves: its place reaches the slider all the same.
    #[test]
    fn still_cursor_follows_a_slider() {
        let bm = lazer_map("100,100,1000,2,0,L|160:100,1,60\n");
        let f = |t: i32, keys: i32| crate::judge::Input {
            t,
            x: 130.0,
            y: 100.0,
            keys,
        };
        let j = crate::judge::judge(&bm, Mods::LAZER, &[f(0, 0), f(1000, 1), f(1500, 0)]);
        assert!(
            j.events.iter().any(|e| e.code == SLIDER_END),
            "{:?}",
            j.events.iter().map(|e| e.code).collect::<Vec<_>>()
        );
    }

    /// A replay fails from its last frame's time on, never before (whatever stable's "replay to end" flag says).
    #[test]
    fn replay_fails_only_past_its_last_frame() {
        let bm = lazer_map("100,100,1000,1,0\n100,300,2000,1,0\n");
        let f = |t: i32| crate::judge::Input {
            t,
            x: 0.0,
            y: 0.0,
            keys: 0,
        };
        let play = |last: i32| {
            crate::judge::judge_with(
                &bm,
                Mods::LAZER | Mods::SUDDEN_DEATH,
                &[f(0), f(last)],
                crate::judge::Opts {
                    replay_to_end: true,
                    ..Default::default()
                },
            )
            .fail
        };
        assert_eq!(play(5000), None);
        assert!(play(500).is_some());
    }

    #[test]
    fn drain_reaches_its_target() {
        let gains: Vec<(f64, f64)> = (1..=100).map(|i| (i as f64 * 500.0, 0.03)).collect();
        let r = drain_rate(&gains, 0.0, &[], 0.9);
        let (mut h, mut low) = (1.0f64, 1.0f64);
        for &(_, a) in &gains {
            h -= 500.0 * r;
            low = low.min(h);
            h = (h + a).min(1.0)
        }
        assert!((low - 0.9).abs() <= 0.01, "{low}");
    }
}

/// osu!(lazer)'s Autoplay for `bm` with `mods` (its `OsuAutoGenerator`): eased moves at 60 Hz (× rate) from 100 ms (× rate) after each
/// object shows, buttons alternating on streams under 266 ms apart, the ball followed, spinners spun on a 50 px circle. Frame times
/// are rounded down to whole ms. Its frames share button lists the way lazer's do (a later click rewrites them).
pub fn auto_inputs(bm: &Beatmap, mods: i32) -> Vec<super::Input> {
    let mut s = super::setup(bm, mods, super::Opts::default().window_height);
    if s.objs.is_empty() {
        return vec![];
    }
    let (lz, ..) = Lazer::new(bm, mods, &mut s.objs, s.radius, 0);
    let radius = map_radius(bm, mods);
    let rate = crate::score::rate(mods);
    let delay = 1000.0 / 60.0 * rate;
    let centre = (256.0f32, 192.0f32);
    // frames: (time, position, button list id, key-up frame); button lists: bits 1 left, 2 right
    let mut frames: Vec<(f64, (f32, f32), usize, bool)> = vec![];
    let mut lists: Vec<u8> = vec![];
    let new_list = |lists: &mut Vec<u8>, b: u8| {
        lists.push(b);
        lists.len() - 1
    };
    let insertion = |frames: &[(f64, (f32, f32), usize, bool)], t: f64| {
        // .NET's BinarySearch on time, then past the run of equal times
        let (mut lo, mut hi) = (0i64, frames.len() as i64 - 1);
        let mut found = None;
        while lo <= hi {
            let m = lo + ((hi - lo) >> 1);
            let x = frames[m as usize].0;
            if x == t {
                found = Some(m as usize);
                break;
            }
            if x < t {
                lo = m + 1
            } else {
                hi = m - 1
            }
        }
        match found {
            None => lo as usize,
            Some(mut i) => {
                while i < frames.len() && frames[i].0 == t {
                    i += 1
                }
                i
            }
        }
    };
    let ease = |e: u8, x: f64| match e {
        1 => x * (2.0 - x),
        2 => x * x,
        _ => x,
    };
    let value_at = |time: f64, a: (f32, f32), b: (f32, f32), t0: f64, t1: f64, e: u8| {
        let (cur, dur) = ((time - t0) as f32, (t1 - t0) as f32);
        if dur == 0.0 || cur == 0.0 {
            return a;
        }
        let k = ease(e, (cur / dur) as f64) as f32;
        (a.0 + k * (b.0 - a.0), a.1 + k * (b.1 - a.1))
    };
    let first = s.objs[0].start as f64;
    let l0 = new_list(&mut lists, 0);
    frames.push((first - 1500.0, (256.0, 500.0), l0, false));
    let mut button = 0usize;
    let offset = |i: usize| s.objs[i].stack as f32 * -radius / 10.0;
    for i in 0..s.objs.len() {
        let o = &s.objs[i];
        let spinner = lz.objs[i].spin.as_ref();
        let (start, end) = (o.start as f64, lz.objs[i].end);
        let mut target = o.pos;
        let (mut easing, mut direction) = (1u8, -1.0f32);
        if let Some(sp) = spinner {
            if sp.required == 0 {
                continue;
            }
            let prev = frames.last().unwrap().1;
            let off = (centre.0 - prev.0, centre.1 - prev.1);
            let dist = (off.0 * off.0 + off.1 * off.1).sqrt();
            if dist > 50.0 {
                let to_tangent = (dist * dist - 50.0 * 50.0).sqrt();
                let angle = (50.0 / dist).asin();
                direction = if angle > 0.0 { -1.0 } else { 1.0 };
                // (lazer turns y with the already turned x)
                let x = off.0 * angle.cos() - off.1 * angle.sin();
                let y = x * angle.sin() + off.1 * angle.cos();
                let scale = 1.0 / (x * x + y * y).sqrt();
                target = (
                    prev.0 + x * scale * to_tangent,
                    prev.1 + y * scale * to_tangent,
                );
                easing = 2;
            } else if dist > 0.0 {
                let k = 50.0 / dist;
                target = (centre.0 - off.0 * k, centre.1 - off.1 * k);
                direction = 1.0;
            } else {
                target = (centre.0, centre.1 - 50.0);
                direction = 1.0
            }
        }
        // move there
        {
            let preempt = lz.preempt as f64;
            let wait = start - (preempt - 100.0 * rate).max(0.0);
            let mut last = *frames.last().unwrap();
            let mut waited = false;
            if wait > last.0 {
                last = (wait, last.1, last.2, false);
                frames.push(last);
                waited = true
            }
            let diff = (start - last.0) / rate;
            if diff >= 0.0 {
                let n = frames.len();
                if n >= 2 && last.3 && !waited {
                    let ll = frames[n - 2].0;
                    let p = value_at(last.0, last.1, target, ll, start, easing);
                    frames[n - 1].1 = p;
                    last.1 = p;
                }
                let from = last.1;
                let mut t = last.0 + delay;
                while t < start {
                    let p = value_at(t, from, target, last.0, start, easing);
                    let at = insertion(&frames, (t as i64) as f64);
                    frames.insert(at, ((t as i64) as f64, p, last.2, false));
                    t += delay;
                }
            }
            if (0.0..266.0).contains(&diff) {
                button += 1
            } else {
                button = 0
            }
        }
        // the click
        let mut action: u8 = if button % 2 == 0 { 1 } else { 2 };
        let start_list = new_list(&mut lists, action);
        let mut start_frame = (start, target, start_list, false);
        let end_list = new_list(&mut lists, 0);
        let stacked_end = match spinner {
            Some(_) => centre,
            None => o
                .slider
                .as_ref()
                .and_then(|sl| {
                    sl.lazer.as_ref().map(|l| {
                        let e = l.curve_at(sl.slides, 1.0);
                        (e.0 + offset(i), e.1 + offset(i))
                    })
                })
                .unwrap_or(o.pos),
        };
        let mut end_frame = (
            end + 50.0 + if spinner.is_some() { 1.0 } else { 0.0 },
            stacked_end,
            end_list,
            true,
        );
        let index = insertion(&frames, start) as i64 - 1;
        if index >= 0 {
            let index = index as usize;
            let prev_list = frames[index].2;
            if lists[prev_list] != 0 {
                if lists[prev_list] & action != 0 {
                    action = 3 - action;
                    lists[start_list] = action;
                    start_frame.2 = start_list
                }
                let end_index = insertion(&frames, end_frame.0);
                if index < frames.len() - 1 {
                    let upto = end_index.max(index + 1).min(frames.len());
                    frames.drain(index + 1..upto);
                }
                // (compared with the previous frame's list as it is then: a shared one has just been rewritten)
                for j in index + 1..frames.len() {
                    let l = frames[j].2;
                    if j < frames.len() - 1 || lists[l] == lists[prev_list] {
                        lists[l] = action
                    }
                }
            }
        }
        let at = insertion(&frames, start);
        frames.insert(at, start_frame);
        if let Some(sp) = spinner {
            let _ = sp;
            let rads =
                (0.05f32 / (2.0 * std::f32::consts::PI) * 60000.0 * 360.0).to_radians() / 60000.0;
            let d = (target.0 - centre.0, target.1 - centre.1);
            let r = (d.0 * d.0 + d.1 * d.1).sqrt();
            let mut angle = if r == 0.0 { 0.0 } else { d.1.atan2(d.0) };
            let circle = |a: f32| {
                (
                    centre.0 + ((a as f64).cos() * 50.0) as f32,
                    centre.1 + ((a as f64).sin() * 50.0) as f32,
                )
            };
            let mut prev = start;
            let mut next = start + delay;
            while next < end {
                angle += (((next - prev) / rate) * direction as f64) as f32 * rads;
                let l = new_list(&mut lists, action);
                let t = (next as i64) as f64;
                let at = insertion(&frames, t);
                frames.insert(at, (t, circle(angle), l, false));
                prev = next;
                next += delay;
            }
            angle += (((end - prev) / rate) * direction as f64) as f32 * rads;
            let l = new_list(&mut lists, action);
            let p = circle(angle);
            let at = insertion(&frames, end);
            frames.insert(at, (end, p, l, false));
            end_frame.1 = p;
        } else if let Some((sl, lt)) = o.slider.as_ref().and_then(|s| Some((s, s.lazer.as_ref()?)))
        {
            let duration = lt.duration(sl.slides);
            let mut j = delay;
            while j < duration {
                let p = lt.curve_at(sl.slides, j / duration);
                let l = new_list(&mut lists, action);
                let at = insertion(&frames, start + j);
                frames.insert(
                    at,
                    (start + j, (p.0 + offset(i), p.1 + offset(i)), l, false),
                );
                j += delay;
            }
            let l = new_list(&mut lists, action);
            let at = insertion(&frames, end);
            frames.insert(at, (end, stacked_end, l, false));
        }
        if frames.last().unwrap().0 <= end_frame.0 {
            let at = insertion(&frames, end_frame.0);
            frames.insert(at, end_frame)
        }
    }
    frames
        .iter()
        .map(|f| super::Input {
            t: f.0.floor() as i32,
            x: f.1 .0,
            y: f.1 .1,
            keys: lists[f.2] as i32,
        })
        .collect()
}
