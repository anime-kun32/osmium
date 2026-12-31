//! osu!taiko judging, ported from stable's taiko ruleset, note / drumroll / swell objects and the shared result handling: every update
//! the new key presses (stable's "instant" button flags) each look for the first object in range that takes them (a note in its 50
//! window with the right colour, a big note's second hit within 30 ms), the active drumroll or swell takes this update's presses,
//! then notes left unjudged past their window miss and drumrolls / swells that ended are closed. Score: ScoreV1 (combo bonus from the
//! map's star multiplier, big notes doubled, kiai ×1.2) or ScoreV2; HP: no drain, gains and losses × 0.06 from an empty bar, a pass
//! needs over half of it at the end.
use super::{TaikoKind, TaikoObject};
use crate::judge::{Event, Part};
use crate::{difficulty::difficulty_range as range, score, Beatmap};
use std::sync::Arc;

pub const MISS: i32 = -131072;
/// a swell that wasn't cleared
pub const SWELL_MISS: i32 = -524288;
pub const GOOD: i32 = 512;
pub const GREAT: i32 = 1024;
/// a drumroll tick (`| BIG` on a big drumroll)
pub const ROLL_TICK: i32 = 32768;
/// big note hit with both keys at once / big drumroll tick
pub const BIG: i32 = 0x10000;
/// a swell hit
pub const SWELL_HIT: i32 = 1048576;
/// a cleared swell
pub const SWELL_CLEAR: i32 = 2097152;
/// a big note's first hit (its second may follow)
pub const FIRST_HIT: i32 = 0x400000;
/// a big note's second hit
pub const SECOND_HIT: i32 = 0x800000;

/// Live / replay key bits (stable's replay button state): centre left / right, rim left / right.
pub const DON_L: i32 = 1;
pub const DON_R: i32 = 4;
pub const KAT_L: i32 = 2;
pub const KAT_R: i32 = 8;
/// Live input: the drum bits pressed anew this update, shifted up by this (a held half pressed again through another key counts too,
/// which the held bits alone can't show)
pub const PRESS_SHIFT: i32 = 24;

/// A press the ruleset reacted to (stable's per-press click handler): the drum lights and plays it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drum {
    pub t: i32,
    /// the keys newly pressed this update (`DON_L` …)
    pub keys: i32,
    /// the object the press went to (a note gets a flying copy when it scored)
    pub obj: Option<usize>,
    /// a flying note leaves the hit position
    pub fly: bool,
    pub update: u32,
}

/// The taiko side of a judged play: what the playfield draws.
#[derive(Clone, Debug, Default)]
pub struct TaikoPlay {
    pub objs: Arc<Vec<TaikoObject>>,
    pub drums: Arc<Vec<Drum>>,
    /// per object: the time it was hit / judged (a note vanishes then; None: still scrolling)
    pub hit_at: Arc<Vec<Option<i32>>>,
    /// per object its end now (a cleared swell ends when it was cleared)
    pub ends: Arc<Vec<i32>>,
    pub preempt: i32,
    pub v2: bool,
    pub final_score: Option<i32>,
    /// the results a perfect play has (stable's `TotalHitsPossible`: Perfect needs a max combo of at least this)
    pub hits_possible: i32,
}

#[derive(Clone, Default)]
struct State {
    is_hit: bool,
    scorable: bool,
    score_value: i32,
    end: i32,
    hit_at: Option<i32>,
    // a note's hit-test memory
    hit_once: bool,
    hit_once_time: i32,
    hit_once_value: i32,
    last_b1: bool,
    lastlast_b1: bool,
    both: bool,
    second_ok: bool,
    wrong: bool,
    value: i32,
    // drumroll
    hit_count: i32,
    last_hit: f64,
    consumed: Vec<bool>,
    last_ok: bool,
    // swell
    left: i32,
    finished: bool,
    last_button: u8,
    last_hit_time: i32,
    last_invalid: i32,
}

/// ScoreV2's taiko score processor.
#[derive(Clone, Default)]
struct V2 {
    combo: i32,
    portion: f64,
    bonus: f64,
    max_portion: f64,
    max_hits: i32,
    mult: f64,
}

impl V2 {
    fn add(&mut self, value: i32, combo_increase: bool) {
        if combo_increase {
            if value > 0 {
                self.combo += 1
            } else {
                self.combo = 0
            }
        }
        let v = value & !7;
        let base = if v & 0x600 != 0 {
            300.0
        } else if v & 0x8000 != 0 {
            200.0
        } else {
            0.0
        };
        let k = if value & 0x8000 != 0 { 3.0 } else { 7.0 };
        let num = if value & SECOND_HIT != 0 {
            base * k
        } else if value & BIG != 0 {
            base + base * k
        } else {
            base
        };
        if value & 0x8000 != 0 {
            self.bonus += num
        } else {
            self.portion += num * (self.combo as f64).log(4.0).max(0.5).min(400f64.log(4.0))
        }
    }
    fn total(&self, c: &[i32; 6]) -> i32 {
        if self.max_hits == 0 {
            return 0;
        }
        let hits = c[C300] + c[C100] + c[C50] + c[CMISS];
        let acc = accuracy_of(c[C300], c[C100], c[C50], c[CMISS]) as f64;
        ((250000.0 * self.portion / self.max_portion
            + 750000.0 * acc.powf(3.6) * (hits as f64 / self.max_hits as f64)
            + self.bonus)
            * self.mult)
            .round() as i32
    }
}

const C300: usize = 0;
const C100: usize = 1;
const C50: usize = 2;
const CMISS: usize = 3;
const CGEKI: usize = 4;
const CKATU: usize = 5;

/// One update's keys: held now, and newly pressed (stable's instant flags; a replay only presses on its new frames).
#[derive(Clone, Copy, Debug, Default)]
pub struct Keys {
    pub held: i32,
    pub new: i32,
}

impl Keys {
    fn l(&self) -> bool {
        self.new & (DON_L | DON_R) != 0
    }
    fn r(&self) -> bool {
        self.new & (KAT_L | KAT_R) != 0
    }
}

#[derive(Clone)]
pub struct Judge {
    objs: Vec<TaikoObject>,
    st: Vec<State>,
    mods: i32,
    preempt: i32,
    w300: i32,
    w100: i32,
    w50: i32,
    /// the in-range objects as of the last update (stable's list, which a press uses before the update recomputes it)
    range: (usize, usize),
    first_note: Option<usize>,
    last_scoring: Option<i32>,
    // score / HP
    hpdr: f64,
    od: f64,
    mul: f64,
    peppy: i32,
    mm: f64,
    v2: Option<V2>,
    score: i32,
    combo: i32,
    max_combo: i32,
    counts: [i32; 6],
    pub hp: f64,
    pub fail: Option<i32>,
    recoveries: i32,
    pub recovered: std::sync::Arc<Vec<i32>>,
    pub replay: bool,
    pub replay_to_end: bool,
    pub continuous: bool,
    pub emptied: Option<i32>,
    pub events: Vec<Event>,
    drums: Vec<Drum>,
    update: u32,
    final_score: Option<i32>,
    completed: bool,
    /// total hits a perfect play has (stable's `TotalHitsPossible`)
    pub hits_possible: i32,
    /// the control points' kiai spans (song ms), for a swell cleared in kiai
    kiai: Vec<(i32, i32)>,
}

impl Judge {
    pub fn new(bm: &Beatmap, mods: i32, objs: Vec<TaikoObject>) -> Self {
        let d = |k: &str, def: f64| bm.difficulty.get(k).copied().unwrap_or(def);
        let od = d("OverallDifficulty", 5.0);
        let hpdr = d("HPDrainRate", 5.0);
        let n = objs.len();
        let st: Vec<State> = objs
            .iter()
            .map(|o| State {
                scorable: true,
                end: o.end,
                left: o.hits,
                consumed: vec![false; o.ticks.len()],
                ..Default::default()
            })
            .collect();
        let circles = objs.iter().filter(|o| o.kind == TaikoKind::Circle).count();
        let mul =
            200.0 / (0.36 * circles as f64 * range(hpdr, 0.5, 0.75, 0.9800000190734863, mods));
        let v2_on = mods & score::Mods::SCORE_V2 != 0;
        // the star multiplier as stable has it in a taiko play: the circle size field is set to 2 for taiko
        let peppy = score::difficulty_multiplier(
            hpdr as f32,
            od as f32,
            2.0,
            bm.object_count,
            score::drain_seconds(bm),
        );
        let mut kiai = vec![];
        let mut on: Option<i32> = None;
        for p in &bm.timing_points {
            let k = p.effects & 1 != 0;
            match (on, k) {
                (None, true) => on = Some(p.time as i32),
                (Some(s), false) => {
                    kiai.push((s, p.time as i32));
                    on = None
                }
                _ => {}
            }
        }
        if let Some(s) = on {
            kiai.push((s, i32::MAX))
        }
        let mut j = Self {
            preempt: super::Scroll::new(bm).preempt(bm),
            w300: range(od, 50.0, 35.0, 20.0, mods) as i32,
            w100: range(od, 120.0, 80.0, 50.0, mods) as i32,
            w50: range(od, 135.0, 95.0, 70.0, mods) as i32,
            range: (0, 0),
            first_note: objs.iter().position(|o| o.kind == TaikoKind::Circle),
            last_scoring: None,
            hpdr,
            od,
            mul,
            peppy,
            mm: score::mod_multiplier(mods, false),
            v2: None,
            score: 0,
            combo: 0,
            max_combo: 0,
            counts: [0; 6],
            hp: 0.0,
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
            drums: vec![],
            update: 0,
            final_score: None,
            completed: false,
            hits_possible: if v2_on {
                n as i32
            } else {
                objs.iter().filter(|o| o.kind != TaikoKind::Roll).count() as i32
            },
            kiai,
            st,
            mods,
            objs,
        };
        if v2_on {
            j.v2 = Some(j.v2_maxima())
        }
        j
    }

    pub fn objects(&self) -> &[TaikoObject] {
        &self.objs
    }
    pub fn is_completed(&self) -> bool {
        self.completed
    }
    pub fn preempt(&self) -> i32 {
        self.preempt
    }
    pub fn windows(&self) -> (i32, i32, i32) {
        (self.w300, self.w100, self.w50)
    }
    pub fn drums(&self) -> &[Drum] {
        &self.drums
    }
    pub fn v2_portions(&self) -> Option<(f64, f64)> {
        self.v2.as_ref().map(|v| (v.portion, v.bonus))
    }
    fn relax(&self) -> bool {
        self.mods & score::Mods::RELAX != 0
    }
    fn is_v2(&self) -> bool {
        self.v2.is_some()
    }
    /// Objects ending before `t` count as judged without a result (Auto started later).
    /// Stable's `Player.IsSpinning` at `t`: the active object (the first long one started and not over, or not hit yet) is a swell.
    pub fn spinning(&self, t: i32) -> bool {
        self.objs
            .iter()
            .zip(&self.st)
            .find(|(o, s)| o.start != o.end && o.start <= t && (s.end >= t || !s.is_hit))
            .is_some_and(|(o, _)| o.kind == TaikoKind::Swell)
    }
    pub fn skip_before(&mut self, t: i32) {
        for (s, o) in self.st.iter_mut().zip(&self.objs) {
            if o.end < t {
                s.is_hit = true
            }
        }
    }

    /// stable's ScoreV2 maxima: the perfect play's score changes (every note great, every drumroll tick and swell hit, each drumroll and
    /// swell finished).
    fn v2_maxima(&self) -> V2 {
        let mut v = V2::default();
        let mut hits = 0;
        let mut add = |v: &mut V2, value: i32, combo: bool| {
            v.add(value, combo);
            if value & 0x1F000700 != 0 && value & SECOND_HIT == 0 {
                hits += 1
            }
        };
        for o in &self.objs {
            let big = if o.big { BIG } else { 0 };
            match o.kind {
                TaikoKind::Circle => add(&mut v, GREAT | big, true),
                TaikoKind::Roll => {
                    for _ in 0..o.ticks.len() {
                        add(&mut v, ROLL_TICK | big, false)
                    }
                    add(&mut v, GREAT | big, true)
                }
                TaikoKind::Swell => {
                    for _ in 0..o.hits + 1 {
                        add(&mut v, SWELL_HIT, false)
                    }
                    add(&mut v, 2098176, true)
                }
            }
        }
        V2 {
            max_portion: v.portion,
            max_hits: hits,
            mult: score::mod_multiplier(self.mods & !score::Mods::NO_FAIL, false),
            ..Default::default()
        }
    }

    /// stable's in-range list for `t`: from a binary search on end times for t − preempt through the first object starting after t + preempt.
    fn in_range(&self, t: i32) -> (usize, usize) {
        let n = self.objs.len();
        if n == 0 {
            return (0, 0);
        }
        let key = t - self.preempt;
        let (mut lo, mut hi) = (0i32, n as i32 - 1);
        let mut found = None;
        while lo <= hi {
            let mid = lo + ((hi - lo) >> 1);
            match self.st[mid as usize].end.cmp(&key) {
                std::cmp::Ordering::Equal => {
                    found = Some(mid as usize);
                    break;
                }
                std::cmp::Ordering::Less => lo = mid + 1,
                _ => hi = mid - 1,
            }
        }
        let from = found.unwrap_or(lo as usize);
        if from >= n {
            return (0, 0);
        }
        let mut i = from;
        while i < n - 1 && self.objs[i].start <= t + self.preempt {
            i += 1
        }
        (from, i + 1)
    }

    /// One game update at song time `t`. `scorable`: a replay took a new frame (or ended); live play and Auto score every update.
    pub fn step(&mut self, t: i32, keys: Keys, scorable: bool, generated: bool) {
        if self.fail.is_some() {
            return;
        }
        self.update += 1;
        // the input: one click per side pressed
        let clicks = keys.l() as u8 + keys.r() as u8;
        for _ in 0..clicks {
            if self.fail.is_none() {
                self.press(t, keys)
            }
        }
        // the update: the active drumroll / swell (from the range as it was), the range, scoring, then the manager's closing pass
        let active = self.active(t);
        self.range = self.in_range(t);
        if (!self.replay || scorable || generated) && self.last_scoring.is_none_or(|l| l <= t) {
            self.last_scoring = Some(t);
            if let Some(a) = active {
                let code = match self.objs[a].kind {
                    TaikoKind::Roll => self.roll_hit(a, t, clicks > 0),
                    TaikoKind::Swell => self.swell_hit(a, t, keys),
                    TaikoKind::Circle => 0,
                };
                let part = if self.objs[a].kind == TaikoKind::Roll {
                    Part::Tick
                } else {
                    Part::Spin
                };
                self.increase(code, a, t, part);
            }
        }
        if !self.replay || scorable {
            for i in self.range.0..self.range.1 {
                if self.fail.is_some() {
                    break;
                }
                let (o, s) = (&self.objs[i], &self.st[i]);
                if s.is_hit {
                    continue;
                }
                let due = match o.kind {
                    TaikoKind::Roll => o.close() <= t,
                    TaikoKind::Swell => s.end < t,
                    TaikoKind::Circle => o.end + self.w50 < t,
                };
                if due {
                    self.result(i, t);
                }
            }
        }
        self.check_failed(t);
    }

    /// stable's active object: the first in range that has a length, has opened and hasn't closed (or isn't judged yet).
    fn active(&self, t: i32) -> Option<usize> {
        (self.range.0..self.range.1).find(|&i| {
            let (o, s) = (&self.objs[i], &self.st[i]);
            o.start != s.end && o.open() <= t && (self.close_of(i) >= t || !s.is_hit)
        })
    }

    fn close_of(&self, i: usize) -> i32 {
        if self.objs[i].kind == TaikoKind::Swell {
            self.st[i].end
        } else {
            self.objs[i].close()
        }
    }

    /// A press (stable's game-press handler, once per side pressed): the first object in range that takes it is judged, then the drum.
    fn press(&mut self, t: i32, keys: Keys) {
        let mut hit = None;
        for i in self.range.0..self.range.1 {
            // (live play skips objects that can't score any more; a replay still asks them)
            if !self.replay && !self.st[i].scorable {
                continue;
            }
            if self.hit_test(i, t, keys) {
                hit = Some(i);
                break;
            }
        }
        let mut fly = false;
        if let Some(i) = hit {
            if self.objs[i].kind == TaikoKind::Circle {
                let code = self.result(i, t);
                fly = self.st[i].score_value > 0 && (!self.is_v2() || self.st[i].value > 0);
                let _ = code;
            } else if self.objs[i].kind == TaikoKind::Roll {
                fly = self.st[i].last_ok;
            }
        }
        // (Relax: the drum sounds and lights follow the note's colour)
        let mut k = keys.new;
        if let (true, Some(i)) = (
            self.relax(),
            hit.filter(|&i| self.objs[i].kind == TaikoKind::Circle),
        ) {
            let (first, second) = (k & (KAT_L | DON_L) != 0, k & (KAT_R | DON_R) != 0);
            k = if self.objs[i].don {
                (first as i32 * DON_L) | (second as i32 * DON_R)
            } else {
                (first as i32 * KAT_L) | (second as i32 * KAT_R)
            };
        }
        self.drums.push(Drum {
            t,
            keys: k,
            obj: hit,
            fly,
            update: self.update,
        });
    }

    /// stable's hit test of object `i` for a press (`FindCircleAt`'s per-object check; a note's also keeps its button memory).
    fn hit_test(&mut self, i: usize, t: i32, keys: Keys) -> bool {
        let relax = self.relax();
        let (w50, preempt) = (self.w50, self.preempt);
        let (o, s) = (&self.objs[i], &mut self.st[i]);
        match o.kind {
            TaikoKind::Roll => o.open() <= t && o.close() >= t && !s.is_hit,
            TaikoKind::Swell => o.start - preempt <= t && o.start + w50 >= t && !s.is_hit,
            TaikoKind::Circle => {
                s.lastlast_b1 = s.last_b1;
                s.last_b1 = false;
                s.both = false;
                s.wrong = false;
                let mut ok = false;
                if keys.new & (DON_L | DON_R) != 0 || relax {
                    if o.don || relax {
                        ok = true;
                        s.last_b1 = keys.new & DON_L != 0;
                        s.both = keys.new & (DON_L | DON_R) == DON_L | DON_R
                    } else {
                        s.wrong = true
                    }
                }
                if keys.new & (KAT_L | KAT_R) != 0 {
                    if !o.don || relax {
                        ok = true;
                        s.last_b1 = keys.new & KAT_L != 0;
                        s.both = keys.new & (KAT_L | KAT_R) == KAT_L | KAT_R
                    } else {
                        s.wrong = true
                    }
                }
                if s.wrong && !s.hit_once {
                    return (o.start - t).abs() <= w50 && !s.is_hit;
                }
                s.second_ok = s.hit_once && o.big;
                if s.second_ok {
                    let left = keys.new & (DON_L | DON_R) != 0;
                    let pair = if left { DON_L | DON_R } else { KAT_L | KAT_R };
                    if keys.held & pair != pair {
                        s.second_ok = false
                    }
                    s.second_ok &= t - s.hit_once_time < 30;
                }
                ((((o.start - t).abs() <= w50 && !s.hit_once) || s.second_ok) && ok) && !s.is_hit
            }
        }
    }

    /// stable's result handler: judges object `i` (its own judgement), Perfect turns 50s / 100s into misses, scores it.
    fn result(&mut self, i: usize, t: i32) -> i32 {
        if self.st[i].is_hit {
            return 0;
        }
        let mut code = match self.objs[i].kind {
            TaikoKind::Circle => self.judge_note(i, t),
            TaikoKind::Roll => self.judge_roll(i),
            TaikoKind::Swell => self.judge_swell(i, t),
        };
        if code == 0 {
            return 0;
        }
        if self.mods & 0x4000 != 0 && matches!(code & 0x1F000706, 256 | 257 | 512 | 513 | 514) {
            code = MISS
        }
        if self.st[i].hit_at.is_none() {
            self.st[i].hit_at = Some(t)
        }
        self.increase(code, i, t, Part::Circle);
        code
    }

    /// stable's note judgement (with a big note's first / second hit).
    fn judge_note(&mut self, i: usize, t: i32) -> i32 {
        let (w300, w100, v2) = (self.w300, self.w100, self.is_v2());
        let (o, s) = (&self.objs[i], &mut self.st[i]);
        let d = (t - o.start).abs();
        s.value = if d < w300 && !s.wrong {
            GREAT
        } else if d < w100 && !s.wrong {
            GOOD
        } else {
            MISS
        };
        let big = o.big;
        if !v2 {
            if !s.hit_once {
                if big && s.value != MISS {
                    if s.both {
                        s.is_hit = true;
                        s.value |= BIG
                    } else {
                        s.hit_once = true;
                        s.hit_once_value = s.value;
                        s.hit_once_time = t;
                        s.value |= FIRST_HIT
                    }
                } else {
                    s.is_hit = true
                }
                return s.value;
            }
            if big {
                s.is_hit = true;
                if s.second_ok {
                    s.scorable = false;
                    if t - s.hit_once_time < 30 && s.lastlast_b1 != s.last_b1 {
                        return s.hit_once_value | SECOND_HIT;
                    }
                }
            }
            return 0;
        }
        if !big || s.value == MISS {
            s.is_hit = true;
            if big && s.hit_once {
                return 0;
            }
            return s.value;
        }
        if s.both {
            s.is_hit = true;
            return s.value | BIG;
        }
        if !s.hit_once {
            s.hit_once = true;
            s.hit_once_value = s.value;
            s.hit_once_time = t;
            return s.value | FIRST_HIT;
        }
        if s.second_ok {
            s.scorable = false;
            if t - s.hit_once_time < 30 && s.lastlast_b1 != s.last_b1 {
                s.is_hit = true;
                return s.hit_once_value | SECOND_HIT;
            }
        }
        0
    }

    /// A drumroll ends: ScoreV1 gives nothing; ScoreV2 a great with enough of its ticks hit, a good with one, else a miss.
    fn judge_roll(&mut self, i: usize) -> i32 {
        self.st[i].is_hit = true;
        let Some(_) = &self.v2 else { return 0 };
        let o = &self.objs[i];
        let need = (0.1 + 1.0 / 30.0 * self.od).min(0.3);
        let big = if o.big { BIG } else { 0 };
        let n = self.st[i].hit_count;
        if n as f64 >= o.ticks.len() as f64 * need {
            GREAT | big
        } else if n >= 1 {
            GOOD | big
        } else {
            MISS
        }
    }

    /// A swell ends (cleared, or its time ran out).
    fn judge_swell(&mut self, i: usize, t: i32) -> i32 {
        let v2 = self.is_v2();
        let (o, s) = (&self.objs[i], &mut self.st[i]);
        s.is_hit = true;
        if s.left < 0 || (v2 && s.left < o.hits / 2) {
            s.end = t;
            return if v2 {
                if s.left < 0 {
                    2098176
                } else {
                    2097664
                }
            } else {
                SWELL_CLEAR
            };
        }
        if v2 {
            MISS
        } else {
            SWELL_MISS
        }
    }

    /// The active drumroll takes this update's press: in time with its rhythm (ScoreV1, not Relax), on a tick not yet taken.
    fn roll_hit(&mut self, i: usize, t: i32, clicked: bool) -> i32 {
        let (relax, v2) = (self.relax(), self.is_v2());
        let (o, s) = (&self.objs[i], &mut self.st[i]);
        if s.is_hit || !clicked {
            return 0;
        }
        let mhd = o.tick_spacing;
        if !v2 {
            let mut ok = true;
            if !relax {
                let tf = t as f64;
                if s.last_hit == 0.0 {
                    s.last_hit = o.start as f64
                } else if (tf - (s.last_hit + mhd)).abs() < mhd / 2.0 {
                    s.last_hit += mhd
                } else if (tf - (s.last_hit + mhd * 2.0)).abs() < mhd {
                    s.last_hit += mhd * 2.0
                } else if (tf - (s.last_hit + mhd * 4.0)).abs() < mhd {
                    s.last_hit += mhd * 4.0
                } else {
                    ok = false
                }
            }
            s.last_ok = ok;
            if !ok {
                let mut x = o.start as f64;
                while x < t as f64 {
                    if mhd <= 0.0 {
                        break;
                    }
                    x += mhd * 2.0
                }
                s.last_hit = x as i32 as f64;
                return 0;
            }
        } else {
            s.last_ok = true
        }
        let Some(k) = o
            .ticks
            .iter()
            .zip(&s.consumed)
            .position(|(&p, &c)| ((p - t).abs() as f64) < mhd / 2.0 && !c)
        else {
            return 0;
        };
        s.consumed[k] = true;
        s.hit_count += 1;
        if o.big {
            ROLL_TICK | BIG
        } else {
            ROLL_TICK
        }
    }

    /// The active swell takes this update's presses: centre and rim in turn (30 ms before the same side counts again).
    fn swell_hit(&mut self, i: usize, t: i32, keys: Keys) -> i32 {
        let (relax, v2) = (self.relax(), self.is_v2());
        let (o, s) = (&self.objs[i], &mut self.st[i]);
        if t < o.start || s.finished || t < s.last_invalid || t < s.last_hit_time {
            return 0;
        }
        let (l, r) = (keys.l(), keys.r());
        let mut ok = relax && (l || r);
        if (t - s.last_invalid >= 30 || v2) && !relax {
            if l {
                if s.last_button == 1 {
                    if !v2 {
                        s.last_invalid = t
                    }
                    return 0;
                }
                ok = true;
                s.last_button = 1;
            } else if r {
                if s.last_button == 2 {
                    if !v2 {
                        s.last_invalid = t
                    }
                    return 0;
                }
                ok = true;
                s.last_button = 2;
            }
        }
        if ok {
            s.last_hit_time = t;
            s.left -= 1
        }
        if s.left < 0 && !s.finished {
            s.end = t;
            s.finished = true
        }
        if ok {
            SWELL_HIT
        } else {
            0
        }
    }

    fn kiai_at(&self, t: i32) -> bool {
        self.kiai.iter().any(|k| (k.0..k.1).contains(&t))
    }

    /// stable's score change for taiko results (`IncreaseScoreHit`).
    fn increase(&mut self, value: i32, i: usize, t: i32, part: Part) {
        if value == 0 || self.fail.is_some() {
            return;
        }
        let v2 = self.is_v2();
        let scorable = self.st[i].scorable;
        let mut ist = value;
        if ist > 0 {
            ist &= !0xC10000
        }
        if v2 && ist > 0 {
            ist &= !0xE10000
        }
        let r = |a, b, c| range(self.hpdr, a, b, c, self.mods);
        let roll = self.objs[i].kind == TaikoKind::Roll;
        let (mut num, hp, mut combo_flag, bonus): (i32, f64, bool, bool) = match ist {
            SWELL_MISS => (0, r(-4.0, -15.0, -28.0), false, false),
            MISS => {
                if scorable {
                    self.counts[CMISS] += 1
                }
                (0, r(-6.0, -25.0, -40.0), true, false)
            }
            GOOD => {
                if scorable {
                    self.counts[C100] += 1
                }
                (150, self.mul * r(17.6, 2.2, 2.2), !roll || v2, true)
            }
            GREAT => {
                if scorable {
                    self.counts[C300] += 1
                }
                (300, self.mul * 6.0, !roll || v2, true)
            }
            ROLL_TICK => (
                if self.objs[i].kiai {
                    (300f32 * 1.2) as i32
                } else {
                    300
                },
                0.0001,
                false,
                false,
            ),
            SWELL_HIT => (300, 0.0, false, false),
            SWELL_CLEAR => (300, 0.0, v2, true),
            _ => (0, 0.0, false, false),
        };
        let mut lag = 0;
        if value > 0 && value & 0xC10000 != 0 {
            if num > 0 {
                if !combo_flag {
                    num += num / 5
                }
            } else {
                num = self.st[i].score_value / 50 * 50
            }
            if value & SECOND_HIT != 0 {
                lag = -1
            }
        }
        self.st[i].score_value = num;
        if bonus {
            num += ((num / 35 * 2 * (self.peppy + 1)) as f64 * self.mm) as i32
                * ((self.combo + lag).min(100) / 10);
            if (ist == SWELL_CLEAR && self.kiai_at(t)) || self.objs[i].kiai {
                num = (num as f32 * 1.2) as i32
            }
        }
        if value > 0 {
            if value & 0xC00000 != 0 {
                if num > 0 {
                    if !combo_flag {
                        num += num / 5
                    }
                } else {
                    num = self.st[i].score_value / 50 * 50
                }
                if value & SECOND_HIT != 0 {
                    combo_flag = false
                }
            }
            if value & 0x210000 != 0 {
                if combo_flag {
                    if self.st[i].score_value == 300 {
                        self.counts[CGEKI] += 1
                    } else if self.st[i].score_value == 150 {
                        self.counts[CKATU] += 1
                    }
                }
                num *= 2;
            }
        }
        if combo_flag {
            if value > 0 {
                self.combo += 1;
                self.max_combo = self.max_combo.max(self.combo)
            } else {
                self.combo = 0;
                if self.mods & 0x20 != 0 {
                    self.hp = 0.0
                }
            }
        }
        // the taiko bar takes 6 % of every change
        self.hp = if hp > 0.0 {
            (self.hp + hp * 0.06).clamp(0.0, 200.0)
        } else {
            (self.hp + hp * 0.06).max(0.0)
        };
        if self.mods & 0x20 != 0 && self.counts[CMISS] > 0 {
            self.hp = 0.0
        }
        if scorable || value & SECOND_HIT != 0 {
            if let Some(v) = self.v2.as_mut() {
                v.add(value, combo_flag)
            } else {
                self.score += num
            }
        }
        let score = self.current_score();
        let c = self.counts;
        self.events.push(Event {
            t,
            obj: i,
            part,
            code: value,
            pos: (super::HIT_X, super::HIT_Y),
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
        self.check_failed(t);
    }

    fn current_score(&self) -> i32 {
        self.v2
            .as_ref()
            .map_or(self.score, |v| v.total(&self.counts))
    }

    /// stable's fail check (after every score change and every update): an empty bar fails only once the first note was judged and,
    /// without Sudden Death, the last object too (or a play with only misses); No Fail / Relax never fail.
    fn check_failed(&mut self, t: i32) {
        if self.fail.is_some() || self.hp > 0.0 {
            return;
        }
        let can = self.mods & (score::Mods::NO_FAIL | score::Mods::RELAX | score::Mods::RELAX2)
            == 0
            && (!self.replay || self.replay_to_end);
        // (and only once the first object has ended)
        if !can || self.st.first().is_none_or(|s| t <= s.end) {
            return;
        }
        if self.first_note.is_some_and(|f| !self.st[f].is_hit) {
            return;
        }
        if !self.st.last().is_some_and(|s| s.is_hit) && self.mods & 0x20 == 0 {
            return;
        }
        if self.recoveries > 0 {
            self.recoveries -= 1;
            // the bar takes its 6 % of the 160 a recovery gives
            self.hp = (self.hp + 160.0 * 0.06).min(200.0);
            std::sync::Arc::make_mut(&mut self.recovered).push(t);
            return;
        }
        if self.continuous {
            self.emptied = Some(t)
        } else {
            self.fail = Some(t)
        }
    }

    /// The play reached its end (200 ms past the last object): a pass needs the bar over half full, else (without No Fail / Relax)
    /// the bar empties and the play fails. Returns whether it passed.
    pub fn complete(&mut self, t: i32) -> bool {
        if self.completed {
            return true;
        }
        if self.fail.is_some() {
            return false;
        }
        if self.hp <= 100.0 && self.mods & (score::Mods::NO_FAIL | score::Mods::RELAX) == 0 {
            self.hp = 0.0;
            self.check_failed(t);
            return false;
        }
        self.completed = true;
        self.final_score = Some(self.current_score());
        true
    }

    /// The playfield's state for a snapshot.
    pub fn snapshot_play(
        &self,
        prev: Option<&TaikoPlay>,
        objs: &Arc<Vec<TaikoObject>>,
    ) -> TaikoPlay {
        let drums = prev
            .filter(|p| p.drums.len() == self.drums.len())
            .map(|p| p.drums.clone())
            .unwrap_or_else(|| Arc::new(self.drums.clone()));
        let hit_at: Vec<Option<i32>> = self.st.iter().map(|s| s.hit_at).collect();
        let hit_at = prev
            .filter(|p| *p.hit_at == hit_at)
            .map(|p| p.hit_at.clone())
            .unwrap_or_else(|| Arc::new(hit_at));
        let ends: Vec<i32> = self.st.iter().map(|s| s.end).collect();
        let ends = prev
            .filter(|p| *p.ends == ends)
            .map(|p| p.ends.clone())
            .unwrap_or_else(|| Arc::new(ends));
        TaikoPlay {
            objs: objs.clone(),
            drums,
            hit_at,
            ends,
            preempt: self.preempt,
            v2: self.is_v2(),
            final_score: self.final_score,
            hits_possible: self.hits_possible,
        }
    }
}

/// Taiko accuracy (0..1): goods count half; 0 with nothing judged yet.
pub fn accuracy_of(n300: i32, n100: i32, n50: i32, miss: i32) -> f32 {
    let total = n300 + n100 + n50 + miss;
    if total <= 0 {
        0.0
    } else {
        (n100 * 150 + n300 * 300) as f32 / (total * 300) as f32
    }
}

pub fn accuracy(e: &Event) -> f64 {
    accuracy_of(e.n300, e.n100, e.n50, e.miss) as f64
}

/// stable's taiko Auto replay: every note pressed on its time (alternating left and right, both for a big note, rim keys for kats),
/// every drumroll tick, a swell's hits spread over it (centre and rim in turn); a release after each and a rest frame a second before
/// the next object. Frames are added in order (stable appends them); the cursor sits at (−150, −150). `start`: objects ending before
/// it get no frames.
pub fn auto_inputs(objs: &[TaikoObject], mods: i32, start: i32) -> Vec<crate::judge::Input> {
    let frame = |t: i32, keys: i32| crate::judge::Input {
        t,
        x: -150.0,
        y: -150.0,
        keys,
    };
    let mut l = vec![frame(-100000, 0)];
    if let Some(f) = objs.first() {
        l.push(frame(f.start - 1000, 0))
    }
    let mut alt = true;
    let n = objs.len();
    for (i, o) in objs.iter().enumerate() {
        if o.end < start {
            continue;
        }
        match o.kind {
            TaikoKind::Swell => {
                let count = o.hits + 1;
                let step = (o.end - o.start) / count;
                let (mut k, mut pressed) = (0, 0);
                let mut t = o.start;
                while t < o.end {
                    l.push(frame(t, [DON_L, KAT_L, DON_R, KAT_R][k]));
                    k = (k + 1) % 4;
                    pressed += 1;
                    if pressed > count {
                        break;
                    }
                    t += step;
                }
            }
            TaikoKind::Roll => {
                let mut t = o.start as f64;
                for _ in 0..o.ticks.len() {
                    l.push(frame(t as i32, if alt { DON_L } else { DON_R }));
                    t += o.tick_spacing;
                    alt = !alt;
                }
            }
            TaikoKind::Circle => {
                let keys = if !o.don {
                    if o.big {
                        KAT_L | KAT_R
                    } else if alt {
                        KAT_L
                    } else {
                        KAT_R
                    }
                } else if o.big {
                    DON_L | DON_R
                } else if alt {
                    DON_L
                } else {
                    DON_R
                };
                l.push(frame(o.start, keys));
            }
        }
        l.push(frame(o.close() + 1, 0));
        if i + 1 < n {
            let rest = objs[i + 1].start - 1000;
            if rest > o.end {
                l.push(frame(rest, 0))
            }
        }
        if mods & score::Mods::SCORE_V2 != 0 && i == n - 1 {
            l.push(frame(o.end + 1000, 0))
        }
        alt = !alt;
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::judge::{Input, Opts, Session};

    fn map() -> Beatmap {
        crate::parse("osu file format v14\n[General]\nMode: 1\n[Difficulty]\nHPDrainRate:5\nCircleSize:5\nOverallDifficulty:5\nSliderMultiplier:1.4\nSliderTickRate:1\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n256,192,1000,1,0\n256,192,1500,1,2\n256,192,2000,1,4\n256,192,2500,1,6\n256,192,3000,2,0,L|400:192,1,280\n256,192,5000,12,0,7000\n256,192,7500,1,0\n")
    }

    fn play(bm: &Beatmap, mods: i32, inputs: Vec<Input>, generated: bool) -> Session {
        let mut s = Session::new(
            bm,
            mods,
            Opts {
                taiko: true,
                ..Opts::default()
            },
        );
        for i in inputs {
            s.push(i)
        }
        (s.replay, s.generated) = (true, generated);
        let end = s.t_end;
        s.advance_to(end);
        s
    }

    #[test]
    fn auto_hits_everything() {
        let bm = map();
        let objs = super::super::objects(&bm, 0, false);
        let s = play(&bm, 0, auto_inputs(&objs, 0, 0), true);
        let e = s.events().last().unwrap();
        assert_eq!((e.n300, e.n100, e.miss), (5, 0, 0), "{:?}", s.events());
        // both big notes hit with both keys: gekis
        assert_eq!(e.geki, 2);
        // every drumroll tick and swell hit counted, the swell cleared
        assert_eq!(
            s.events()
                .iter()
                .filter(|e| e.code & !BIG == ROLL_TICK)
                .count(),
            objs[4].ticks.len()
        );
        assert!(s.events().iter().any(|e| e.code == SWELL_CLEAR));
        assert!(s.failed().is_none() && s.hp() > 100.0, "hp {}", s.hp());
        assert_eq!(accuracy(e), 1.0);
    }

    #[test]
    fn v2_perfect_play_is_a_million_plus_bonus() {
        let bm = map();
        let mods = score::Mods::SCORE_V2;
        let objs = super::super::objects(&bm, mods, true);
        let s = play(&bm, mods, auto_inputs(&objs, mods, 0), true);
        let (_, bonus) = s.v2_portions().unwrap();
        assert!(bonus > 0.0);
        assert_eq!(
            s.events().last().unwrap().score,
            1_000_000 + bonus.round() as i32
        );
    }

    #[test]
    fn nothing_pressed_misses_and_fails() {
        let bm = map();
        let s = play(
            &bm,
            0,
            vec![Input {
                t: 0,
                x: 0.0,
                y: 0.0,
                keys: 0,
            }],
            false,
        );
        let e = s.events().iter().filter(|e| e.code == MISS).count();
        assert_eq!(e, 5);
        assert!(s.failed().is_some());
    }

    #[test]
    fn wrong_colour_misses_and_big_note_takes_a_second_hit() {
        let bm = map();
        let k = |t, keys| Input {
            t,
            x: 0.0,
            y: 0.0,
            keys,
        };
        // kat on the first don: a miss; the big don at 2000: one key, then the other 10 ms later (a replay judges misses only on its
        // frames: one at 1700 for the kat at 1500)
        let s = play(
            &bm,
            0,
            vec![
                k(0, 0),
                k(1000, KAT_L),
                k(1001, 0),
                k(1700, 0),
                k(2000, DON_L),
                k(2010, DON_L | DON_R),
                k(2020, 0),
            ],
            false,
        );
        let ev = s.events();
        assert_eq!(ev[0].code, MISS);
        let big: Vec<i32> = ev.iter().filter(|e| e.obj == 2).map(|e| e.code).collect();
        assert_eq!(big, [GREAT | FIRST_HIT, GREAT | SECOND_HIT]);
        // the second hit adds score, not combo or a count
        let (a, b) = (
            ev.iter().find(|e| e.code == GREAT | FIRST_HIT).unwrap(),
            ev.iter().find(|e| e.code == GREAT | SECOND_HIT).unwrap(),
        );
        assert!(
            b.score > a.score && b.combo == a.combo && b.n300 == a.n300,
            "{a:?} {b:?}"
        );
    }

    #[test]
    fn live_play_hits_on_presses() {
        // 60 fps frames; a centre press on the frame nearest each don, nothing else: the dons hit, the kats and the rest miss
        let bm = map();
        let mut s = Session::new(
            &bm,
            0,
            Opts {
                taiko: true,
                ..Opts::default()
            },
        );
        let dons = [1000i32, 2000, 7500];
        for f in 0..(8200 / 16) {
            let t = f * 16;
            let keys = if dons.iter().any(|&d| t <= d && d < t + 16) {
                DON_L
            } else {
                0
            };
            s.push(Input {
                t,
                x: 0.0,
                y: 0.0,
                keys,
            });
            s.advance_to(t + 1);
        }
        let ev = s.events();
        let great = |o: usize| ev.iter().any(|e| e.obj == o && e.code & 0x7FF == GREAT);
        assert!(great(0) && great(2) && great(6), "{ev:?}");
        assert!(
            ev.iter().any(|e| e.obj == 1 && e.code == MISS)
                && ev.iter().any(|e| e.obj == 3 && e.code == MISS)
        );
        // the big don hit with one key: its first hit only
        assert!(ev.iter().any(|e| e.obj == 2 && e.code == GREAT | FIRST_HIT));
        assert_eq!(s.taiko_drums().len(), 3);
    }

    #[test]
    fn live_repress_of_a_held_half_counts() {
        // centre left held from before the first don; the don is hit by pressing it again through another input (the press bits)
        let bm = map();
        let mut s = Session::new(
            &bm,
            0,
            Opts {
                taiko: true,
                ..Opts::default()
            },
        );
        for f in 0..(1200 / 16) {
            let t = f * 16;
            let press = if t <= 1000 && 1000 < t + 16 {
                DON_L << PRESS_SHIFT
            } else {
                0
            };
            s.push(Input {
                t,
                x: 0.0,
                y: 0.0,
                keys: DON_L | press,
            });
            s.advance_to(t + 1);
        }
        assert!(
            s.events().iter().any(|e| e.obj == 0 && e.code == GREAT),
            "{:?}",
            s.events()
        );
    }

    #[test]
    fn swell_needs_alternating_keys() {
        let bm = map();
        let k = |t, keys| Input {
            t,
            x: 0.0,
            y: 0.0,
            keys,
        };
        // the same side twice in a row: the second doesn't count
        let s = play(
            &bm,
            0,
            vec![
                k(0, 0),
                k(5100, DON_L),
                k(5110, 0),
                k(5200, DON_L),
                k(5210, 0),
                k(5300, KAT_L),
                k(5310, 0),
            ],
            false,
        );
        assert_eq!(s.events().iter().filter(|e| e.code == SWELL_HIT).count(), 2);
        assert!(s.events().iter().any(|e| e.code == SWELL_MISS));
    }
}
