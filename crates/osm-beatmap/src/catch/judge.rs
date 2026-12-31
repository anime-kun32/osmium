//! osu!catch judging, ported from stable's catch ruleset and hit-object manager: every update the catcher moves (live: the arrow
//! keys at walking or dash speed over the frame's real time, hyperdashes speeding it up; replays / Auto / Relax: to the cursor x),
//! then on a scoring update every object whose time has come is caught when it falls inside the catcher's plate (its width less a
//! 10 % margin each side) or missed. Score: ScoreV1 (300 / droplet 100 / tiny 10 / banana 1100, combo bonus on fruits) or ScoreV2;
//! HP: stable's calibrated gains and losses plus passive drain.
use super::{CatchKind, CatchObject};
use crate::judge::{Event, Part};
use crate::{difficulty::difficulty_range as range, score, Beatmap};
use std::sync::Arc;

pub const MISS: i32 = -131072;
pub const FRUIT: i32 = 1024;
/// a combo's last fruit with nothing missed since the last combo end
pub const FRUIT_PERFECT: i32 = 1028;
pub const DROPLET: i32 = 2048;
pub const TINY: i32 = 16;
pub const TINY_MISS: i32 = 32;
pub const BANANA: i32 = 16384;

/// One result as the plate sees it: the catcher's x at the time, and whether it ended a combo (the plate is thrown / dropped).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Catch {
    pub t: i32,
    pub obj: usize,
    pub caught: bool,
    pub catcher_x: f32,
    pub throw: bool,
    pub update: u32,
}

/// The catcher after an update.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Catcher {
    pub x: f32,
    /// facing left
    pub flip: bool,
    pub dashing: bool,
    /// moving at a hyperdash's speed (the catcher and background take their hyperdash tint)
    pub hyper: bool,
    /// the last result was a miss (the fail sprite shows until the next catch)
    pub failed: bool,
    /// stable's move flags the key overlay shows: live, the move keys held (not updated on a frame over 33 ms); in a replay, set on each
    /// new frame from the catcher's move to it
    pub left: bool,
    pub right: bool,
}

/// The catch side of a judged play: what the playfield draws.
#[derive(Clone, Debug, Default)]
pub struct CatchPlay {
    pub objs: Arc<Vec<CatchObject>>,
    /// results in order (shared between snapshots while nothing new came in)
    pub catches: Arc<Vec<Catch>>,
    pub catcher: Catcher,
    /// (time, x, flip) of each red afterglow (a hyperdash starting, or reaching its target early)
    pub glows: Arc<Vec<(i32, f32, bool)>>,
    pub catcher_width: f32,
    pub preempt: i32,
    pub v2: bool,
    pub final_score: Option<i32>,
}

#[derive(Clone, Copy, Default)]
struct State {
    is_hit: bool,
    valid: bool,
}

/// ScoreV2's catch score processor.
#[derive(Clone, Default)]
struct V2 {
    combo: i32,
    portion: f64,
    max_portion: f64,
    max_fruits: i32,
    bonus: f64,
    tiny: i32,
    tiny_max: i32,
    tiny_scale: f64,
    mult: f64,
}

impl V2 {
    fn add(&mut self, code: i32, combo_increase: bool) {
        if combo_increase {
            if code > 0 {
                self.combo += 1
            } else {
                self.combo = 0
            }
        }
        if code & 0x10 != 0 {
            self.tiny += 1;
            return;
        }
        let base = match code & !7 {
            1024 => 300.0,
            DROPLET => 100.0,
            BANANA => 200.0,
            256 => 50.0,
            512 => 100.0,
            _ => 0.0,
        };
        if code & 0x6000 != 0 {
            self.bonus += base
        } else {
            self.portion += base * (self.combo as f64).log(4.0).max(0.5).min(200f64.log(4.0))
        }
    }
    fn total(&self) -> i32 {
        if self.max_fruits == 0 {
            return 0;
        }
        let tiny = if self.tiny_max == 0 {
            0.0
        } else {
            self.tiny as f64 / self.tiny_max as f64
        };
        let s = self.tiny_scale;
        (((600000.0 + 400000.0 * (1.0 - s)) * self.portion / self.max_portion
            + 400000.0 * s * tiny
            + self.bonus)
            * self.mult)
            .round() as i32
    }
}

/// The catcher's input for one update.
#[derive(Clone, Copy, Debug)]
pub enum Move {
    /// keys held and the frame's real-time length (ms)
    Keys {
        left: bool,
        right: bool,
        dash: bool,
        elapsed: f64,
    },
    /// a replay's / Auto's / Relax's cursor x; `new_frame`: a replay frame was taken this update (it sets the facing)
    Cursor { x: f32, dash: bool, new_frame: bool },
}

#[derive(Clone)]
pub struct Judge {
    objs: Vec<CatchObject>,
    st: Vec<State>,
    preempt: i32,
    w50: i32,
    mods: i32,
    half: f32,
    margin: f32,
    base_speed: f32,
    // catcher
    catcher: Catcher,
    modifier: f32,
    direction: i32,
    target: Option<usize>,
    // the manager
    combo_bad: i32,
    last_scoring: Option<i32>,
    // score / HP
    hpdr: f64,
    mul: f64,
    mulb: f64,
    pub rate: f64,
    dm: i32,
    mm: f64,
    v2: Option<V2>,
    score: i32,
    combo: i32,
    counts: [i32; 6],
    pub hp: f64,
    hp_t: i32,
    pub drain: Vec<(i32, i32, f64)>,
    pub fail: Option<i32>,
    recoveries: i32,
    pub recovered: std::sync::Arc<Vec<i32>>,
    pub replay: bool,
    pub replay_to_end: bool,
    pub continuous: bool,
    pub emptied: Option<i32>,
    pub events: Vec<Event>,
    catches: Vec<Catch>,
    glows: Vec<(i32, f32, bool)>,
    update: u32,
    final_score: Option<i32>,
    /// the key overlay's lamps (left, right, dash, an unused fourth): press spans (down, up; up = i32::MAX while held)
    pub overlay: std::sync::Arc<[Vec<(i32, i32)>; 4]>,
    /// each object's HP after the calibration's last (perfect) pass reached it (stable's `MaxHp`)
    pub max_hp: std::sync::Arc<Vec<f64>>,
}

const C300: usize = 0;
const C100: usize = 1;
const C50: usize = 2;
const CMISS: usize = 3;
const CGEKI: usize = 4;
const CKATU: usize = 5;

impl Judge {
    /// `objs` from `super::objects`, the catcher as wide as `catcher_width` (`super::catcher_width`).
    pub fn new(bm: &Beatmap, mods: i32, objs: Vec<CatchObject>, catcher_width: f32) -> Self {
        let d = |k: &str, def: f64| bm.difficulty.get(k).copied().unwrap_or(def);
        let df = crate::difficulty::compute(
            d("CircleSize", 5.0),
            d("OverallDifficulty", 5.0),
            d("ApproachRate", d("OverallDifficulty", 5.0)),
            1.4,
            1.0,
            mods,
        );
        let base_speed = score::rate(mods) as _;
        let spans: Vec<(i32, i32, bool)> = objs.iter().map(|o| (o.start, o.start, false)).collect();
        let n = objs.len();
        let mut j = Self {
            st: vec![State::default(); n],
            preempt: df.preempt,
            w50: df.hit50,
            mods,
            half: catcher_width / 2.0,
            margin: catcher_width * 0.1,
            base_speed,
            catcher: Catcher {
                x: 256.0,
                ..Default::default()
            },
            modifier: 1.0,
            direction: 0,
            target: None,
            combo_bad: 0,
            last_scoring: None,
            hpdr: d("HPDrainRate", 5.0),
            mul: 1.0,
            mulb: 1.0,
            rate: 0.05,
            dm: score::difficulty_multiplier(
                d("HPDrainRate", 5.0) as f32,
                d("OverallDifficulty", 5.0) as f32,
                d("CircleSize", 5.0) as f32,
                bm.object_count,
                score::drain_seconds(bm),
            ),
            mm: mod_multiplier(mods),
            v2: None,
            score: 0,
            combo: 0,
            counts: [0; 6],
            hp: 200.0,
            hp_t: i32::MIN,
            drain: crate::judge::drain_intervals(bm, &spans),
            fail: None,
            recoveries: if mods & 0x20 == 0 && mods & score::Mods::EASY != 0 {
                2
            } else {
                0
            },
            recovered: Default::default(),
            replay: false,
            replay_to_end: false,
            continuous: false,
            emptied: None,
            events: vec![],
            catches: vec![],
            glows: vec![],
            update: 0,
            final_score: None,
            overlay: Default::default(),
            max_hp: Default::default(),
            objs,
        };
        j.calibrate(bm);
        if mods & score::Mods::HALF_TIME != 0 {
            j.rate *= score::rate(mods)
        }
        j.hp_t = j.drain.first().map_or(0, |d| d.0);
        j
    }

    pub fn objects(&self) -> &[CatchObject] {
        &self.objs
    }
    pub fn preempt(&self) -> i32 {
        self.preempt
    }
    pub fn catcher(&self) -> Catcher {
        self.catcher
    }
    pub fn catches(&self) -> &[Catch] {
        &self.catches
    }
    pub fn v2_portion(&self) -> Option<f64> {
        self.v2.as_ref().map(|v| v.portion)
    }
    /// Objects before `t` count as judged without a result (Auto started later).
    pub fn skip_before(&mut self, t: i32) {
        for (s, o) in self.st.iter_mut().zip(&self.objs) {
            if o.start < t {
                s.is_hit = true
            }
        }
    }

    /// stable's `CalculateHpDropRate`: replays a perfect play, tuning the drain rate and the gain multipliers until the HP stays
    /// healthy without topping out; the last pass also sets ScoreV2's maxima.
    fn calibrate(&mut self, bm: &Beatmap) {
        let mods = self.mods;
        let r = |a, b, c| range(self.hpdr, a, b, c, mods);
        let (t1, t2, t3, t4) = (
            r(195.0, 160.0, 60.0),
            r(198.0, 170.0, 80.0),
            r(198.0, 180.0, 80.0),
            r(8.0, 4.0, 0.0),
        );
        let (mut rate, mut mul, mut mulb) = (0.05f64, 1.0f64, 1.0f64);
        let n = self.objs.len();
        if n == 0 {
            return;
        }
        let v2_on = mods & score::Mods::SCORE_V2 != 0;
        loop {
            let (mut hp, mut unc) = (200.0f64, 200.0f64);
            let mut v2 = V2::default();
            let (mut t, mut bi, mut cnt, mut restart) =
                (self.objs[0].start - self.preempt, 0usize, 0, false);
            let reduce = |hp: &mut f64, unc: &mut f64, x: f64| {
                *hp = (*hp - x).max(0.0);
                *unc = (*unc - x).max(0.0)
            };
            let gain = |hp: &mut f64, unc: &mut f64, x: f64| {
                if x > 0.0 {
                    *unc += x;
                    *hp = (*hp + x).min(200.0)
                } else {
                    *hp = (*hp + x).max(0.0);
                    *unc = (*unc + x).max(0.0)
                }
            };
            let (mut fruits, mut tiny) = (0, 0);
            let mut max_hp = vec![0.0; n];
            for (i, o) in self.objs.iter().enumerate() {
                let mut blen = 0;
                if let Some(&(bs, be)) = bm.breaks.get(bi) {
                    if bs >= t && be <= o.start {
                        blen = be - bs;
                        bi += 1
                    }
                }
                reduce(&mut hp, &mut unc, rate * (o.start - t - blen) as f64);
                t = o.start;
                if hp <= t1 {
                    restart = true;
                    rate *= 0.96;
                    break;
                }
                match o.kind {
                    CatchKind::Droplet => {
                        gain(&mut hp, &mut unc, mul * 3.0);
                        v2.add(DROPLET, true)
                    }
                    CatchKind::TinyDroplet => {
                        gain(&mut hp, &mut unc, mul * 3.0 * 0.10000000149011612);
                        v2.add(TINY, false);
                        tiny += 1
                    }
                    CatchKind::Banana => gain(&mut hp, &mut unc, mul / 2.0),
                    CatchKind::Fruit if i == n - 1 || self.objs[i + 1].new_combo => {
                        gain(&mut hp, &mut unc, mulb * 14.0 + mul * 6.0);
                        v2.add(FRUIT_PERFECT, true);
                        fruits += 1;
                        if hp < t2 {
                            cnt += 1;
                            if cnt > 2 {
                                mulb *= 1.07;
                                mul *= 1.03;
                                restart = true;
                                break;
                            }
                        }
                    }
                    CatchKind::Fruit => {
                        gain(&mut hp, &mut unc, mul * 6.0);
                        v2.add(FRUIT, true);
                        fruits += 1
                    }
                }
                max_hp[i] = hp;
            }
            if !restart && hp < t3 {
                restart = true;
                rate *= 0.94;
                mulb *= 1.01;
                mul *= 1.01
            }
            if !restart && (unc - 200.0) / (n as f64) < t4 {
                restart = true;
                rate *= 0.96;
                mulb *= 1.02;
                mul *= 1.01
            }
            if !restart {
                (self.rate, self.mul, self.mulb, self.max_hp) =
                    (rate, mul, mulb, std::sync::Arc::new(max_hp));
                if v2_on {
                    let mult = mod_multiplier_v2(mods);
                    self.v2 = Some(V2 {
                        max_portion: v2.portion,
                        max_fruits: fruits,
                        tiny_max: tiny,
                        tiny_scale: if tiny + fruits == 0 {
                            0.0
                        } else {
                            tiny as f64 / (tiny + fruits) as f64
                        },
                        mult,
                        ..Default::default()
                    });
                }
                return;
            }
        }
    }

    /// One game update at song time `t`: the catcher moves, then (`scoring`) objects whose time has come are caught or missed.
    pub fn step(&mut self, t: i32, mv: Move, scoring: bool) {
        if self.fail.is_some() {
            return;
        }
        self.update += 1;
        self.move_catcher(t, mv);
        let c = self.catcher;
        for (k, on) in [c.left, c.right, c.dashing].into_iter().enumerate() {
            // (copied only when a lamp changes: snapshots share it)
            let held = self.overlay[k].last().is_some_and(|l| l.1 == i32::MAX);
            if held && !on {
                std::sync::Arc::make_mut(&mut self.overlay)[k]
                    .last_mut()
                    .unwrap()
                    .1 = t
            }
            if !held && on {
                std::sync::Arc::make_mut(&mut self.overlay)[k].push((t, i32::MAX))
            }
        }
        // stable's in-range list: from a binary search on end times for t − preempt through the first object starting after t + preempt
        let (from, to) = self.in_range(t);
        if scoring && self.last_scoring.is_none_or(|l| l <= t) {
            self.last_scoring = Some(t);
            for i in from..to {
                if self.fail.is_some() {
                    break;
                }
                if t < self.objs[i].start || self.st[i].is_hit {
                    continue;
                }
                let (cx, x) = (self.catcher.x, self.objs[i].x);
                let valid = cx - self.half + self.margin < x && cx + self.half - self.margin > x;
                self.st[i].valid = valid;
                let throw = self.manager(i, t);
                if valid {
                    self.catcher.failed = false;
                } else if self.objs[i].kind != CatchKind::Banana {
                    self.catcher.failed = true
                }
                self.catches.push(Catch {
                    t,
                    obj: i,
                    caught: valid,
                    catcher_x: cx,
                    throw,
                    update: self.update,
                });
            }
        }
        // the manager's own miss check (objects left unjudged past the 50 window), on scoring updates of a replay
        if scoring || !self.replay {
            for i in from..to {
                if self.fail.is_some() {
                    break;
                }
                if self.objs[i].start + self.w50 < t && !self.st[i].is_hit {
                    // (no plate throw here: only the scoring pass throws)
                    self.manager(i, t);
                    self.catches.push(Catch {
                        t,
                        obj: i,
                        caught: self.st[i].valid,
                        catcher_x: self.catcher.x,
                        throw: false,
                        update: self.update,
                    });
                }
            }
        }
    }

    fn in_range(&self, t: i32) -> (usize, usize) {
        let key = t - self.preempt;
        let (mut lo, mut hi) = (0i32, self.objs.len() as i32 - 1);
        let mut found = None;
        while lo <= hi {
            let mid = lo + ((hi - lo) >> 1);
            match self.objs[mid as usize].start.cmp(&key) {
                std::cmp::Ordering::Equal => {
                    found = Some(mid as usize);
                    break;
                }
                std::cmp::Ordering::Less => lo = mid + 1,
                _ => hi = mid - 1,
            }
        }
        let from = found.unwrap_or(lo as usize);
        if from >= self.objs.len() {
            return (0, 0);
        }
        let mut i = from;
        while i < self.objs.len() - 1 && self.objs[i].start <= t + self.preempt {
            i += 1
        }
        (from, i + 1)
    }

    fn move_catcher(&mut self, t: i32, mv: Move) {
        let mut speed = self.base_speed * self.modifier;
        match mv {
            Move::Cursor { x, dash, new_frame } => {
                self.catcher.dashing = dash;
                if !dash {
                    speed /= 2.0
                }
                let _ = speed;
                if new_frame {
                    (self.catcher.left, self.catcher.right) =
                        (self.catcher.x > x, self.catcher.x < x)
                }
                if self.catcher.x != x {
                    self.catcher.flip = self.catcher.x > x;
                    self.catcher.x = x;
                }
            }
            Move::Keys {
                left,
                right,
                dash,
                elapsed,
            } => {
                self.catcher.dashing = dash;
                if !dash {
                    speed /= 2.0
                }
                // a frame over 33 ms long moves nothing
                if elapsed > 33.0 {
                    return;
                }
                (self.catcher.left, self.catcher.right) = (left, right);
                if right {
                    self.catcher.x = (self.catcher.x as f64 + speed as f64 * elapsed) as f32;
                    self.catcher.flip = false
                }
                if left {
                    self.catcher.x = (self.catcher.x as f64 - speed as f64 * elapsed) as f32;
                    self.catcher.flip = true
                }
            }
        }
        // a hyperdash stops on its target's x
        self.catcher.hyper = self.modifier != 1.0;
        if let Some(g) = self.target.filter(|_| self.modifier != 1.0) {
            let gx = self.objs[g].x;
            if (self.direction > 0 && self.catcher.x >= gx)
                || (self.direction < 0 && self.catcher.x <= gx)
            {
                self.catcher.x = gx;
                self.reset_speed();
                self.glows.push((t, self.catcher.x, self.catcher.flip));
            }
        }
        self.catcher.x = self.catcher.x.clamp(0.0, super::WIDTH);
    }

    fn reset_speed(&mut self) {
        (self.modifier, self.direction) = (1.0, 0)
    }

    /// stable's result handler: judges object `i` (caught if `valid`), turns a combo's clean last fruit into a 1028, scores
    /// it. Returns whether the object found by the binary search ends a combo (the plate is thrown).
    fn manager(&mut self, i: usize, t: i32) -> bool {
        self.st[i].is_hit = true;
        let o = &self.objs[i];
        let valid = self.st[i].valid;
        let mut code = match o.kind {
            CatchKind::Fruit => {
                if valid {
                    FRUIT
                } else {
                    MISS
                }
            }
            CatchKind::Droplet => {
                if valid {
                    DROPLET
                } else {
                    MISS
                }
            }
            CatchKind::TinyDroplet => {
                if valid {
                    TINY
                } else {
                    TINY_MISS
                }
            }
            CatchKind::Banana => {
                if valid {
                    BANANA
                } else {
                    0
                }
            }
        };
        if self.mods & 0x4000 != 0 && code & 0x20 != 0 {
            code = MISS
        }
        if code == MISS {
            self.combo_bad += 1
        }
        let k = self.search(i);
        if k == self.objs.len() - 1 || self.objs[k + 1].new_combo {
            if code == FRUIT && self.combo_bad == 0 {
                code |= 4
            }
            self.combo_bad = 0;
        }
        let throw = self.objs[k].last_in_combo;
        self.handler(code, i, t);
        throw
    }

    /// .NET BinarySearch for object `i` with stable's compare (start, then combo starts first): some object equal to it.
    fn search(&self, i: usize) -> usize {
        let key = |o: &CatchObject| (o.start, !o.new_combo);
        let target = key(&self.objs[i]);
        let (mut lo, mut hi) = (0i32, self.objs.len() as i32 - 1);
        while lo <= hi {
            let mid = lo + ((hi - lo) >> 1);
            match key(&self.objs[mid as usize]).cmp(&target) {
                std::cmp::Ordering::Equal => return mid as usize,
                std::cmp::Ordering::Less => lo = mid + 1,
                _ => hi = mid - 1,
            }
        }
        (lo as usize).min(self.objs.len() - 1)
    }

    fn drain_to(&mut self, t: i32) {
        if t <= self.hp_t {
            return;
        }
        let d: f64 = self
            .drain
            .iter()
            .map(|&(s, e, w)| (e.min(t) - s.max(self.hp_t)).max(0) as f64 * w)
            .sum();
        self.hp = (self.hp - self.rate * d).max(0.0);
        self.hp_t = t;
    }

    /// stable's `IncreaseScoreHit` for catch results.
    fn handler(&mut self, code: i32, i: usize, t: i32) {
        if code == 0 || self.fail.is_some() {
            return;
        }
        self.drain_to(t);
        if code == TINY_MISS {
            self.counts[CKATU] += 1;
            return self.push(code, i, t);
        }
        let r = |a, b, c| range(self.hpdr, a, b, c, self.mods);
        let (mut pts, combo_inc, bonus, hp) = match code {
            MISS => (0, true, false, r(-6.0, -25.0, -40.0)),
            FRUIT => (300, true, true, self.mul * 6.0),
            FRUIT_PERFECT => (300, true, true, self.mulb * 14.0 + self.mul * 6.0),
            DROPLET => (100, true, false, self.mul * 3.0),
            TINY => (10, false, false, self.mul * 3.0 * 0.10000000149011612),
            BANANA => (1100, false, false, self.mul * 2.0),
            _ => (0, false, false, 0.0),
        };
        match code {
            MISS => self.counts[CMISS] += 1,
            FRUIT => self.counts[C300] += 1,
            FRUIT_PERFECT => {
                self.counts[C300] += 1;
                self.counts[CGEKI] += 1
            }
            DROPLET => self.counts[C100] += 1,
            TINY => self.counts[C50] += 1,
            _ => {}
        }
        if bonus {
            pts += ((self.combo - 1).max(0) as f64
                * ((pts / 25) as f64 * (self.dm as f64 * self.mm))) as i32
        }
        let mut sd = false;
        if combo_inc {
            if code > 0 {
                self.combo += 1
            } else {
                self.combo = 0;
                sd = self.mods & 0x20 != 0
            }
        }
        // a catch (not a tiny droplet) ends a hyperdash and may start the next
        if self.target == Some(i) {
            self.reset_speed();
            self.target = None
        }
        if code != TINY && hp > 0.0 {
            self.reset_speed();
            if let Some(g) = self.objs[i].hyper {
                let dist = (self.objs[g].x - self.catcher.x).abs();
                let time = 1f32.max((self.objs[g].start - t) as f32 - 16.666666);
                self.glows.push((t, self.catcher.x, self.catcher.flip));
                self.modifier = dist / time;
                self.direction = if self.objs[g].x > self.catcher.x {
                    1
                } else {
                    -1
                };
                self.target = Some(g);
            }
        }
        self.hp = if sd {
            0.0
        } else if hp > 0.0 {
            (self.hp + hp).min(200.0)
        } else {
            (self.hp + hp).max(0.0)
        };
        if let Some(v) = self.v2.as_mut() {
            v.add(code, combo_inc)
        } else {
            self.score += pts
        }
        // Sudden Death: any miss empties the bar
        if self.mods & 0x20 != 0 && self.counts[CMISS] > 0 {
            self.hp = 0.0
        }
        let can_fail =
            self.mods & (score::Mods::NO_FAIL | score::Mods::RELAX | score::Mods::RELAX2) == 0
                && (!self.replay || self.replay_to_end);
        if self.hp <= 0.0 && can_fail {
            if self.recoveries > 0 {
                self.recoveries -= 1;
                if self.hp < 160.0 {
                    self.hp = (self.hp + 160.0).min(200.0)
                }
                std::sync::Arc::make_mut(&mut self.recovered).push(t);
            } else if self.continuous {
                self.emptied = Some(t)
            } else {
                self.fail = Some(t)
            }
        }
        self.push(code, i, t)
    }

    fn push(&mut self, code: i32, i: usize, t: i32) {
        let score = self.v2.as_ref().map_or(self.score, |v| v.total());
        let c = self.counts;
        self.events.push(Event {
            t,
            obj: i,
            part: Part::Catch,
            code,
            pos: (self.objs[i].x, super::PLATE_Y),
            score,
            combo: self.combo,
            hp: self.hp,
            n300: c[C300],
            n100: c[C100],
            n50: c[C50],
            miss: c[CMISS],
            geki: c[CGEKI],
            katu: c[CKATU],
            update: self.update,
            aim: None,
        });
    }

    /// The play reached its end: the final score.
    pub fn complete(&mut self) {
        if self.final_score.is_none() {
            self.final_score = Some(self.v2.as_ref().map_or(self.score, |v| v.total()))
        }
    }

    /// The playfield's state for a snapshot (`catches` / `glows` shared with the previous one while nothing was added).
    pub fn snapshot_play(
        &self,
        prev: Option<&CatchPlay>,
        objs: &Arc<Vec<CatchObject>>,
    ) -> CatchPlay {
        let share = |p: Option<&Arc<Vec<Catch>>>, v: &Vec<Catch>| {
            p.filter(|p| p.len() == v.len())
                .cloned()
                .unwrap_or_else(|| Arc::new(v.clone()))
        };
        let share_g = |p: Option<&Arc<Vec<(i32, f32, bool)>>>, v: &Vec<(i32, f32, bool)>| {
            p.filter(|p| p.len() == v.len())
                .cloned()
                .unwrap_or_else(|| Arc::new(v.clone()))
        };
        CatchPlay {
            objs: objs.clone(),
            catches: share(prev.map(|p| &p.catches), &self.catches),
            glows: share_g(prev.map(|p| &p.glows), &self.glows),
            catcher: self.catcher,
            catcher_width: self.half * 2.0,
            preempt: self.preempt,
            v2: self.v2.is_some(),
            final_score: self.final_score,
        }
    }
}

/// Catch's ScoreV1 mod multiplier.
pub fn mod_multiplier(mods: i32) -> f64 {
    let mut n = 1.0;
    for (m, f) in [
        (1, 0.5),
        (2, 0.5),
        (0x100, 0.3),
        (8, 1.06),
        (0x10, 1.12),
        (0x40, 1.06),
        (0x400, 1.12),
        (0x1000, 0.9),
    ] {
        if mods & m != 0 {
            n *= crate::score::at_speed(m, f)
        }
    }
    if mods & (0x80 | 0x2000) != 0 {
        n *= 0.0
    }
    n
}

/// ScoreV2's: Hard Rock, Hidden, Double Time / Nightcore and No Fail count for nothing.
pub fn mod_multiplier_v2(mods: i32) -> f64 {
    mod_multiplier(mods & !(0x10 | 8 | 0x40 | 0x200 | 1))
}

/// Accuracy (0..1): caught fruits, droplets and tiny droplets over those plus misses and missed tiny droplets.
pub fn accuracy(e: &Event) -> f64 {
    let total = e.n50 + e.n100 + e.n300 + e.miss + e.katu;
    if total == 0 {
        1.0
    } else {
        ((e.n50 + e.n100 + e.n300) as f32 / total as f32) as f64
    }
}

/// The grade of a passed play (stable's catch rule: SS at 100 %, S above 98 %, A 94 %, B 90 %, C 85 %; Hidden / Flashlight silver).
pub fn grade(e: &Event, mods: i32) -> score::Grade {
    use score::Grade::*;
    let acc = accuracy(e) as f32;
    let silver = mods & (8 | 0x400) != 0;
    if acc == 1.0 {
        if silver {
            XH
        } else {
            X
        }
    } else if acc as f64 > 0.98 {
        if silver {
            SH
        } else {
            S
        }
    } else if acc as f64 > 0.94 {
        A
    } else if acc as f64 > 0.9 {
        B
    } else if acc as f64 > 0.85 {
        C
    } else {
        D
    }
}

/// stable's catch Auto replay: per object, stay if the catcher already covers it, else walk (Right1 held) or dash (Left1) over,
/// half walking then dashing when walking alone is too slow; bananas are dashed to at their time. Frames are added in order
/// (stable appends them), x in osu!px, y 490. `start`: objects before it get no frames (marked hit by the judge).
pub fn auto_inputs(
    objs: &[CatchObject],
    mods: i32,
    catcher_width: f32,
    start: i32,
) -> Vec<crate::judge::Input> {
    let frame = |t: i32, x: f32, keys: i32| crate::judge::Input {
        t,
        x,
        y: 490.0,
        keys,
    };
    let base = score::rate(mods) as f32;
    let (half, margin) = (catcher_width / 2.0, catcher_width * 0.1);
    let (walk, dash) = (base * 0.5, base);
    let (mut x, mut last_end) = (256.0f32, 0i32);
    let mut l = vec![frame(-100000, 256.0, 0)];
    for o in objs {
        if o.start < start {
            continue;
        }
        let dist = (x - o.x).abs();
        let dt = o.start - last_end;
        let v = dist / dt as f32;
        let need_walk = v > walk && o.start != 0;
        let need_dash = v > dash && o.start != 0;
        if x - half + margin < o.x && x + half - margin > o.x {
            last_end = o.start;
            l.push(frame(o.start, x, 0));
            continue;
        }
        if o.kind == CatchKind::Banana {
            l.push(frame(o.start, o.x, 1));
        } else if need_dash {
            l.push(frame(o.start - dt + 1, x, 1));
            l.push(frame(o.start, o.x, 0));
        } else if need_walk {
            let k = ((dist / walk) as i32 - dt) / 2;
            let px = x + (o.x - x) * (k as f32 / dt as f32);
            l.push(frame(o.start - dt + 1, x, 1));
            l.push(frame(o.start - dt + k, px, 0));
            l.push(frame(o.start, o.x, 0));
        } else {
            let k = (dist / walk) as i32;
            l.push(frame(o.start - k, x, 2));
            l.push(frame(o.start, o.x, 0));
        }
        last_end = o.start;
        x = o.x;
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> Beatmap {
        crate::parse("osu file format v14\n[General]\nMode: 2\n[Difficulty]\nHPDrainRate:5\nCircleSize:4\nOverallDifficulty:5\nApproachRate:8\nSliderMultiplier:1.4\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n64,192,1000,5,0\n448,192,1600,1,0\n256,192,2000,2,0,L|400:192,2,140\n256,192,4000,12,0,6000\n")
    }

    /// Auto's frames, stepped at 1 ms like a watched replay (a new frame each time one is due, Auto scores every update).
    fn play(bm: &Beatmap, mods: i32) -> Judge {
        let w = super::super::catcher_width(bm, mods, 480);
        let objs = super::super::objects(bm, mods, w, 4).unwrap();
        let inputs = auto_inputs(&objs, mods, w, 0);
        let mut j = Judge::new(bm, mods, objs, w);
        j.replay = true;
        let (mut k, mut dash) = (0usize, false);
        let mut cur = inputs[0];
        for t in 0..7000 {
            let mut new = false;
            if k + 1 < inputs.len() && inputs[k + 1].t <= t {
                k += 1;
                new = true;
                cur = inputs[k];
                dash = cur.keys & 1 != 0
            }
            let x = if new || k + 1 >= inputs.len() || inputs[k + 1].t == cur.t {
                cur.x
            } else {
                let n = inputs[k + 1];
                cur.x + (n.x - cur.x) * (1.0 - (n.t - t) as f32 / (n.t - cur.t) as f32).max(0.0)
            };
            j.step(
                t,
                Move::Cursor {
                    x,
                    dash,
                    new_frame: new,
                },
                true,
            );
        }
        j
    }

    #[test]
    fn auto_catches_everything() {
        let bm = map();
        let j = play(&bm, 0);
        let last = j.events.last().unwrap();
        assert_eq!(
            last.miss + last.katu,
            0,
            "{:?}",
            j.events
                .iter()
                .filter(|e| e.code < 0 || e.code == TINY_MISS)
                .collect::<Vec<_>>()
        );
        assert_eq!(accuracy(last), 1.0);
        assert_eq!(
            j.events.iter().filter(|e| e.code == BANANA).count(),
            j.objects()
                .iter()
                .filter(|o| o.kind == CatchKind::Banana)
                .count()
        );
        assert!(last.combo > 0 && j.fail.is_none());
    }

    #[test]
    fn v2_perfect_play_is_a_million() {
        let bm = map();
        let mut j = play(&bm, score::Mods::SCORE_V2);
        j.complete();
        let bananas = j.events.iter().filter(|e| e.code == BANANA).count() as i32;
        assert_eq!(j.final_score, Some(1_000_000 + bananas * 200));
    }

    #[test]
    fn standing_still_misses() {
        let bm = map();
        let w = super::super::catcher_width(&bm, 0, 480);
        let objs = super::super::objects(&bm, 0, w, 4).unwrap();
        let mut j = Judge::new(&bm, 0, objs, w);
        for t in 0..1500 {
            j.step(
                t,
                Move::Keys {
                    left: false,
                    right: false,
                    dash: false,
                    elapsed: 1.0,
                },
                true,
            )
        }
        assert_eq!(j.events.first().map(|e| e.code), Some(MISS));
        // walking right for 300 ms covers 150 px
        let mut k = Judge::new(&bm, 0, super::super::objects(&bm, 0, w, 4).unwrap(), w);
        for t in 0..300 {
            k.step(
                t,
                Move::Keys {
                    left: false,
                    right: true,
                    dash: false,
                    elapsed: 1.0,
                },
                false,
            )
        }
        assert!((k.catcher().x - 406.0).abs() < 0.01, "{}", k.catcher().x);
    }

    #[test]
    fn live_session_moves_and_catches() {
        use crate::judge::{CatchOpts, Input, Opts, Session, CATCH_RIGHT};
        // one fruit at the left edge, one 200 px right of it 1 s later: walking (0.5 px/ms) gets there
        let bm = crate::parse("osu file format v14\n[General]\nMode: 2\n[Difficulty]\nCircleSize:4\nApproachRate:8\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,1000,5,0\n456,192,2000,1,0\n");
        let mut s = Session::new(
            &bm,
            0,
            Opts {
                catch: Some(CatchOpts { combo_colours: 4 }),
                ..Opts::default()
            },
        );
        for t in (0..2600).step_by(16) {
            s.push(Input {
                t,
                x: 0.0,
                y: 0.0,
                keys: if (1100..1550).contains(&t) {
                    CATCH_RIGHT
                } else {
                    0
                },
            });
            s.elapsed_now = Some(16.0);
            s.advance_to(t + 1);
        }
        let c = s.catches();
        assert_eq!(c.len(), 2);
        assert!(
            c.iter().all(|c| c.caught),
            "{c:?} catcher {:?}",
            s.catcher()
        );
        assert!(
            (s.catcher().unwrap().x - (256.0 + 0.5 * 16.0 * 28.0)).abs() < 0.5,
            "{:?}",
            s.catcher()
        );
    }

    #[test]
    fn live_catcher_moves_in_the_lead_in_and_lights_the_overlay() {
        use crate::judge::{CatchOpts, Input, Opts, Session, CATCH_LEFT};
        let bm = crate::parse("osu file format v14\n[General]\nMode: 2\n[Difficulty]\nApproachRate:8\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,5000,5,0\n");
        let mut s = Session::new(
            &bm,
            0,
            Opts {
                catch: Some(CatchOpts { combo_colours: 4 }),
                ..Opts::default()
            },
        );
        // left, then dash (M1 / K1) held with it, all long before the object approaches
        for t in (-1000..-200).step_by(16) {
            s.push(Input {
                t,
                x: 0.0,
                y: 0.0,
                keys: CATCH_LEFT | if t >= -600 { 4 } else { 0 },
            });
            s.elapsed_now = Some(16.0);
            s.advance_to(t + 1);
        }
        s.push(Input {
            t: -200,
            x: 0.0,
            y: 0.0,
            keys: 0,
        });
        s.elapsed_now = Some(16.0);
        s.advance_to(-199);
        assert!(s.catcher().unwrap().x < 100.0, "{:?}", s.catcher());
        let j = s.snapshot(&bm, true);
        let k = j.key_spans();
        assert_eq!(
            (k[0].len(), k[1].len(), k[2].len(), k[3].len()),
            (1, 0, 1, 0),
            "{k:?}"
        );
        assert_eq!((k[0][0].1, k[2][0].0, k[2][0].1), (-200, -600, -200));
    }

    #[test]
    fn grades() {
        let e = |n300, miss| Event {
            t: 0,
            obj: 0,
            part: Part::Catch,
            code: 0,
            pos: (0.0, 0.0),
            score: 0,
            combo: 0,
            hp: 0.0,
            n300,
            n100: 0,
            n50: 0,
            miss,
            geki: 0,
            katu: 0,
            update: 0,
            aim: None,
        };
        use score::Grade::*;
        assert_eq!(
            (
                grade(&e(10, 0), 0),
                grade(&e(10, 0), 8),
                grade(&e(99, 1), 0),
                grade(&e(95, 5), 0),
                grade(&e(80, 20), 0)
            ),
            (X, XH, S, A, D)
        );
    }
}
