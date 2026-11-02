//! Replay-driven osu!standard judging: hit-test, results, combo, ScoreV1, HP (incl. drain calibration), ported from stable
//! (NOTES.md "Standard hit-test / judging" + "HP change per hit result" + "Standard-mode HP drain"):
//! click routing, gating, circle windows, result handler,
//! slider tracking, spinner, drain.
//! Stepping is 1 ms of song time. shortcuts: replay cursor is lerped between frames; spinners run on a 60 fps virtual frame
//! grid; Relax/Auto/Perfect/SuddenDeath/old (<v8) quirks, Hidden, and the 0.25 drain factor are not modelled.
use crate::{difficulty::{self, difficulty_range as range}, score, slider::SliderInfo, stacking, Beatmap, Kind};

pub const MISS: i32 = -131072;
pub const TICK_MISS: i32 = -262144;
pub const END_MISS: i32 = -524288;
pub const H50: i32 = 256;
pub const H100: i32 = 512;
pub const H300: i32 = 1024;
pub const TICK: i32 = 8;
/// slider head and repeats
pub const HEAD: i32 = 64;
pub const SLIDER_END: i32 = 128;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Input { pub t: i32, pub x: f32, pub y: f32, pub keys: i32 }

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Part { Circle, Head, Tick, Repeat, End, Final, Spin }

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Event {
    pub t: i32,
    pub obj: usize,
    pub part: Part,
    /// stable result code (with geki/katu bits for combo ends)
    pub code: i32,
    pub pos: (f32, f32),
    /// totals after this event
    pub score: i32,
    pub combo: i32,
    pub hp: f64,
    pub n300: i32, pub n100: i32, pub n50: i32, pub miss: i32,
}

#[derive(Debug, Clone)]
pub struct Judged {
    pub events: Vec<Event>,
    pub inputs: Vec<Input>,
    /// HP per ms while drain is active
    pub drain_rate: f64,
    drain: Vec<(i32, i32)>,
    pub fail: Option<i32>,
}

impl Judged {
    fn last(&self, t: i32) -> Option<&Event> { self.events.partition_point(|e| e.t <= t).checked_sub(1).map(|i| &self.events[i]) }
    pub fn score_at(&self, t: i32) -> i32 { self.last(t).map_or(0, |e| e.score) }
    /// (combo, time of the last event)
    pub fn combo_at(&self, t: i32) -> (i32, i32) { self.last(t).map_or((0, i32::MIN), |e| (e.combo, e.t)) }
    /// accuracy in percent (100 with nothing judged yet)
    pub fn accuracy_at(&self, t: i32) -> f64 {
        self.last(t).map_or(100.0, |e| {
            let total = e.n300 + e.n100 + e.n50 + e.miss;
            if total == 0 { 100.0 } else { score::accuracy(e.n300, e.n100, e.n50, e.miss) as f64 * 100.0 }
        })
    }
    /// real HP 0..200 at `t`: HP after the last event minus the drain since.
    pub fn hp_at(&self, t: i32) -> f64 {
        let (t0, hp) = self.last(t).map_or((i32::MIN, 200.0), |e| (e.t, e.hp));
        (hp - self.drain_rate * drain_ms(&self.drain, t0, t) as f64).max(0.0)
    }
    /// (left, right) button state from the replay at `t`
    pub fn keys_at(&self, t: i32) -> i32 { self.inputs.partition_point(|i| i.t <= t).checked_sub(1).map_or(0, |i| self.inputs[i].keys) }
}

fn drain_ms(iv: &[(i32, i32)], a: i32, b: i32) -> i32 {
    iv.iter().map(|&(s, e)| (e.min(b) - s.max(a)).max(0)).sum()
}

/// Result code -> HP change, stable's switch (std cases). `mul`/`mulb` are the calibrated multipliers.
fn hp_delta(code: i32, hpdr: f64, mods: i32, mul: f64, mulb: f64) -> f64 {
    let r = |a, b, c| range(hpdr, a, b, c, mods);
    match code {
        MISS => r(-6.0, -25.0, -40.0),
        TICK_MISS | END_MISS => r(-4.0, -15.0, -28.0),
        TICK => mul * 3.0,
        HEAD | SLIDER_END => mul * 4.0,
        256 => mul * r(3.2, 0.4, 0.4),
        512 => mul * r(17.6, 2.2, 2.2),
        1024 => mul * 6.0,
        257 => mulb * 6.0 + mul * r(3.2, 0.4, 0.4),
        513 => mulb * 6.0 + mul * r(17.6, 2.2, 2.2),
        1025 => mulb * 6.0 + mul * 6.0,
        514 => mulb * 10.0 + mul * r(17.6, 2.2, 2.2),
        1026 => mulb * 10.0 + mul * 6.0,
        1028 => mulb * 14.0 + mul * 6.0,
        4096 | 8192 => mul * 1.7,
        16384 => mul * 2.0,
        16 => mul * 0.3,
        _ => 0.0,
    }
}

fn base_points(code: i32) -> i32 {
    match code { TICK | 16 => 10, HEAD | SLIDER_END => 30, 256 | 257 => 50, 512..=514 => 100, 1024..=1028 => 300, 8192 => 100, 16384 => 1100, _ => 0 }
}

struct Obj {
    start: i32, end: i32, pos: (f32, f32), stack: i32, last_of_combo: bool,
    slider: Option<SliderInfo>, spinner: bool,
    judged: bool,
    head_judged: bool, head_hit: bool, hit_pts: i32, miss_pts: i32, tracking: bool, track_since: i32,
    sp: Spin,
}

#[derive(Default, Clone)]
struct Spin { req: i32, count: i32, rot: f64, vel: f64, target: f64, prev_angle: Option<f64>, still: i32, floor: i32 }

struct Run {
    mods: i32, hpdr: f64, dm: i32, mm: f64, mul: f64, mulb: f64, rate: f64,
    objs: Vec<Obj>, drain: Vec<(i32, i32)>,
    hp: f64, hp_t: i32, score: i32, combo: i32, n: [i32; 4], c100: i32, c50miss: i32,
    events: Vec<Event>, fail: Option<i32>,
    w: [i32; 3], radius: f32, preempt: i32,
}

impl Run {
    fn drain_to(&mut self, t: i32) {
        self.hp = (self.hp - self.rate * drain_ms(&self.drain, self.hp_t, t) as f64).max(0.0);
        self.hp_t = t;
    }

    /// . `counts` = the object counts towards accuracy stats (false for a slider's head child).
    fn handler(&mut self, code: i32, oi: usize, part: Part, t: i32, counts: bool) {
        if code == 0 { return; }
        self.drain_to(t);
        let is_slider = self.objs[oi].slider.is_some();
        let hit_family = matches!(code, 256..=257 | 512..=514 | 1024..=1028);
        let flag3 = match code {
            END_MISS | 4096 | 8192 | 16384 | 16 => false,
            c if hit_family => { let _ = c; !is_slider }
            _ => true,
        };
        let mut pts = base_points(code);
        if hit_family { pts = score::hit_score(pts, self.combo, self.dm, self.mm); }
        self.score += pts;
        if flag3 {
            if code > 0 { self.combo += 1 } else { self.combo = 0 }
        }
        let d = hp_delta(code, self.hpdr, self.mods, self.mul, self.mulb);
        self.hp = if d > 0.0 { (self.hp + d).min(200.0) } else { (self.hp + d).max(0.0) };
        if self.hp <= 0.0 && self.fail.is_none() && self.mods & score::Mods::NO_FAIL == 0 { self.fail = Some(t); }
        if counts {
            match code {
                MISS => self.n[3] += 1,
                256 | 257 => self.n[2] += 1,
                512..=514 => self.n[1] += 1,
                1024..=1028 => self.n[0] += 1,
                _ => {}
            }
        }
        let o = &self.objs[oi];
        let pos = match part { Part::Circle | Part::Head | Part::Spin => o.pos, _ => o.slider.as_ref().map_or(o.pos, |s| self.slider_pos(oi, s.position_at(t.min(o.end)))) };
        self.events.push(Event { t, obj: oi, part, code, pos, score: self.score, combo: self.combo, hp: self.hp, n300: self.n[0], n100: self.n[1], n50: self.n[2], miss: self.n[3] });
    }

    fn slider_pos(&self, oi: usize, p: (f32, f32)) -> (f32, f32) {
        let off = self.objs[oi].stack as f32 * self.radius / 10.0;
        (p.0 - off, p.1 - off)
    }

    /// stable manager: a circle / slider-final / spinner / head result goes through the combo-end
    /// geki/katu logic, then the handler.
    fn manager(&mut self, oi: usize, mut code: i32, t: i32, head: bool) {
        if !head { self.objs[oi].judged = true }
        match code { 512 => self.c100 += 1, MISS | 256 => self.c50miss += 1, _ => {} }
        if !head && self.objs[oi].last_of_combo {
            if code > 0 {
                code |= if self.c100 == 0 && self.c50miss == 0 { 4 } else if self.c50miss == 0 { 2 } else { 1 };
            }
            self.c100 = 0; self.c50miss = 0;
        }
        let part = if head { Part::Head } else if self.objs[oi].slider.is_some() { Part::Final } else if self.objs[oi].spinner { Part::Spin } else { Part::Circle };
        self.handler(code, oi, part, t, !head);
    }

    fn window(&self, d: i32) -> i32 {
        if d < self.w[0] { H300 } else if d < self.w[1] { H100 } else if d < self.w[2] { H50 } else { MISS }
    }

    fn click(&mut self, t: i32, p: (f32, f32)) {
        let r2 = self.radius * self.radius;
        let hi = self.objs.partition_point(|o| o.start - self.preempt <= t);
        let Some(i) = (0..hi).find(|&i| {
            let o = &self.objs[i];
            !o.spinner && !o.judged && t <= o.start + self.w[2] && (p.0 - o.pos.0).powi(2) + (p.1 - o.pos.1).powi(2) <= r2
        }) else { return };
        // gating
        if self.objs[i].slider.is_none() && i > 0 {
            let p = &self.objs[i - 1];
            if p.stack > 0 && !p.judged && t >= p.start - self.preempt && t <= p.end + 240 { return; }
        }
        if (0..i).any(|j| !self.objs[j].judged && self.objs[j].end + 3 < self.objs[i].start) { return; }
        if (self.objs[i].start - t).abs() >= 400 { return; }
        let code = self.window((t - self.objs[i].start).abs());
        if self.objs[i].slider.is_some() {
            if self.objs[i].head_judged { return; }
            self.objs[i].head_judged = true;
            if code > 0 { self.objs[i].head_hit = true; self.objs[i].hit_pts += 1; self.handler(HEAD, i, Part::Head, t, false) } else { self.handler(TICK_MISS, i, Part::Head, t, false) }
        } else {
            self.manager(i, code, t, false);
        }
    }

    fn step_objects(&mut self, t: i32, cur: (f32, f32), held: bool) {
        let hi = self.objs.partition_point(|o| o.start - self.preempt <= t);
        for i in 0..hi {
            if self.objs[i].judged { continue; }
            let (start, end) = (self.objs[i].start, self.objs[i].end);
            if self.objs[i].spinner { self.spinner(i, t, cur, held); continue; }
            if self.objs[i].slider.is_none() {
                if end + self.w[2] < t { self.manager(i, MISS, t, false) }
                continue;
            }
            if start + self.w[2] < t && !self.objs[i].head_judged {
                self.objs[i].head_judged = true;
                self.manager(i, MISS, t, true);
            }
            if t >= start { self.track(i, t, cur, held) }
            if end <= t && !self.objs[i].judged {
                let o = &self.objs[i];
                let ratio = o.hit_pts as f64 / (o.slider.as_ref().unwrap().score_points.len() + 1) as f64;
                let code = if ratio == 1.0 { H300 } else if ratio >= 0.5 { H100 } else if ratio > 0.0 { H50 } else { MISS };
                self.manager(i, code, t, false);
            }
        }
    }

    /// slider ball tracking + score points
    fn track(&mut self, i: usize, t: i32, cur: (f32, f32), held: bool) {
        let o = &self.objs[i];
        let sl = o.slider.as_ref().unwrap();
        let ball = self.slider_pos(i, sl.position_at(t));
        let r = self.radius * if o.tracking { 2.4 } else { 1.0 };
        let flag = held && (cur.0 - ball.0).powi(2) + (cur.1 - ball.1).powi(2) <= r * r;
        let count = sl.score_points.len() as i32;
        let passed = sl.score_points.iter().take_while(|&&p| p <= t).count() as i32;
        let per_pass = (count / sl.slides.max(1)).max(1);
        let idx = o.hit_pts - o.head_hit as i32 + o.miss_pts;
        let point_t = sl.score_points.get(idx as usize).copied();
        let (since, tracking) = (o.track_since, o.tracking);
        let o = &mut self.objs[i];
        if flag && !tracking { o.tracking = true; o.track_since = t }
        else if !flag && tracking && idx < count { o.tracking = false }
        let since = if flag && !tracking { t } else { since };
        if idx < passed {
            if flag && since <= point_t.unwrap_or(i32::MAX) {
                o.hit_pts += 1;
                let (code, part) = if passed == count { (SLIDER_END, Part::End) } else if passed % per_pass != 0 { (TICK, Part::Tick) } else { (HEAD, Part::Repeat) };
                self.handler(code, i, part, t, false);
            } else {
                o.miss_pts += 1;
                let code = if idx + 1 == count { END_MISS } else { TICK_MISS };
                self.handler(code, i, if code == END_MISS { Part::End } else { Part::Tick }, t, false);
            }
        }
    }

    fn spinner(&mut self, i: usize, t: i32, cur: (f32, f32), held: bool) {
        let (start, end) = (self.objs[i].start, self.objs[i].end);
        if t >= end {
            let s = &self.objs[i].sp;
            let (req, c) = (s.req, s.count);
            let code = if req == 0 { H300 } else if c < (req / 4).max(0) { MISS } else if c > req { H300 } else if c > req - 2 { H100 } else { H50 };
            self.manager(i, code, t, false);
            return;
        }
        if t < start { return; }
        const DT: f64 = 1000.0 / 60.0;
        if (t - start) as f64 % DT >= 1.0 { return; }
        let dur = (end - start) as f64;
        let accel = 8e-5 + ((5000.0 - dur) / 1000.0 / 2000.0).max(0.0);
        let s = &mut self.objs[i].sp;
        let ang = ((cur.1 - 192.0) as f64).atan2((cur.0 - 256.0) as f64);
        let prev = *s.prev_angle.get_or_insert(ang);
        let mut d = ang - prev;
        if d < -std::f64::consts::PI { d += 2.0 * std::f64::consts::PI } else if -d < -std::f64::consts::PI { d -= 2.0 * std::f64::consts::PI }
        if d == 0.0 {
            s.target = if s.still < 1 { s.target / 3.0 } else { 0.0 };
            s.still += 1;
        } else {
            s.still = 0;
            if !held { d = 0.0 }
            s.target = if d.abs() < std::f64::consts::PI { d / DT } else { 0.0 };
        }
        s.prev_angle = Some(ang);
        // rotation count change -> spin result (checked against the rotation of the previous frame, like stable)
        let f = s.rot as i32;
        let mut code = 0;
        if f != s.floor {
            s.count += 1;
            code = if s.count > s.req + 3 && (s.count - (s.req + 3)) % 2 == 0 { 16384 } else if s.count > 1 && s.count % 2 == 0 { 8192 } else if s.count > 1 { 4096 } else { 0 };
        }
        s.floor = f;
        let a = accel * DT;
        s.vel += if s.target > s.vel { (s.target - s.vel).min(a) } else { (s.target - s.vel).max(-a) };
        s.vel = s.vel.clamp(-0.05, 0.05);
        s.rot += (s.vel * DT / std::f64::consts::PI).abs().min(1.0);
        if code != 0 { self.handler(code, i, Part::Spin, t, false) }
    }
}

/// Everything derived from the map + mods that does not depend on the replay.
struct Setup { objs: Vec<Obj>, radius: f32, preempt: i32, w: [i32; 3], dm: i32, mm: f64, hpdr: f64 }

fn setup(bm: &Beatmap, mods: i32) -> Setup {
    let d = |k: &str, def: f64| bm.difficulty.get(k).copied().unwrap_or(def);
    let ar = d("ApproachRate", d("OverallDifficulty", 5.0));
    let df = difficulty::compute(d("CircleSize", 5.0), d("OverallDifficulty", 5.0), ar, d("SliderMultiplier", 1.4), d("SliderTickRate", 1.0), mods);
    let stacks = stacking::stack_heights(bm, mods);
    let radius = df.circle_radius as f32;
    let n = bm.hit_objects.len();
    let objs = bm.hit_objects.iter().enumerate().map(|(i, h)| {
        let slider = SliderInfo::new(bm, i);
        let (end, spinner) = match &h.kind { Kind::Slider { .. } => (slider.as_ref().map_or(h.time, |s| s.end_time), false), Kind::Spinner { end_time } | Kind::Hold { end_time } => (*end_time, matches!(h.kind, Kind::Spinner { .. })), Kind::Circle => (h.time, false) };
        let off = stacks[i] as f32 * radius / 10.0;
        let req = if spinner { ((end - h.time) as f32 / 1000.0) as f64 * df.spinner_ratio } else { 0.0 } as i32;
        Obj { start: h.time, end, pos: (h.x as f32 - off, h.y as f32 - off), stack: stacks[i], last_of_combo: i + 1 == n || bm.hit_objects[i + 1].new_combo, slider, spinner, judged: false, head_judged: false, head_hit: false, hit_pts: 0, miss_pts: 0, tracking: false, track_since: 0, sp: Spin { req, ..Default::default() } }
    }).collect();
    Setup { objs, radius, preempt: df.preempt, w: [df.hit300, df.hit100, df.hit50],
        dm: score::difficulty_multiplier(d("HPDrainRate", 5.0) as f32, d("OverallDifficulty", 5.0) as f32, d("CircleSize", 5.0) as f32, n as i32, score::drain_seconds(bm)),
        mm: score::mod_multiplier(mods, false), hpdr: d("HPDrainRate", 5.0) }
}

/// Drain-active intervals, as in the calibration walk: from the first object's approach start, minus the span from the previous
/// object's end up to the end of a break lying fully between two objects.
fn drain_intervals(bm: &Beatmap, objs: &[Obj], preempt: i32) -> Vec<(i32, i32)> {
    let mut out = vec![];
    let Some(first) = objs.first() else { return out };
    let (mut t, mut bi) = (first.start - preempt, 0);
    for o in objs {
        let mut blen = 0;
        if let Some(&(bs, be)) = bm.breaks.get(bi) {
            if bs >= t && be <= o.start { blen = if bm.format_version < 8 { be - bs } else { be - t }; bi += 1 }
        }
        out.push((t + blen, o.start));
        out.push((o.start, o.end));
        t = o.end;
    }
    out
}

/// HP drain rate per ms and the HP gain multipliers (mul, mulB).
fn calibrate(bm: &Beatmap, s: &Setup, mods: i32) -> (f64, f64, f64) {
    let r = |a, b, c| range(s.hpdr, a, b, c, mods);
    let (t1, t2, t3, t4) = (r(195.0, 160.0, 60.0), r(198.0, 170.0, 80.0), r(198.0, 180.0, 80.0), r(8.0, 4.0, 0.0));
    let (mut rate, mut mul, mut mulb) = (0.05f64, 1.0f64, 1.0f64);
    let n = s.objs.len();
    if n == 0 { return (rate, mul, mulb); }
    loop {
        let (mut hp, mut unc) = (200.0f64, 200.0f64);
        let (mut t, mut bi, mut cnt) = (s.objs[0].start - s.preempt, 0, 0);
        let mut restart = false;
        let drain = |hp: &mut f64, unc: &mut f64, x: f64| { *hp = (*hp - x).max(0.0); *unc = (*unc - x).max(0.0) };
        let apply = |hp: &mut f64, unc: &mut f64, mul: f64, mulb: f64, code: i32| {
            let d = hp_delta(code, s.hpdr, mods, mul, mulb);
            if d > 0.0 { *unc += d; *hp = (*hp + d).min(200.0) } else { drain(hp, unc, -d) }
        };
        for (i, o) in s.objs.iter().enumerate() {
            let mut blen = 0;
            if let Some(&(bs, be)) = bm.breaks.get(bi) {
                if bs >= t && be <= o.start { blen = if bm.format_version < 8 { be - bs } else { be - t }; bi += 1 }
            }
            drain(&mut hp, &mut unc, rate * (o.start - t - blen) as f64);
            t = o.end;
            if hp <= t1 { restart = true; rate *= 0.96; break; }
            let obj_drain = rate * (o.end - o.start) as f64;
            let over = (obj_drain - hp).max(0.0);
            drain(&mut hp, &mut unc, obj_drain);
            if let Some(sl) = &o.slider {
                let slides = sl.slides as usize;
                for _ in 0..slides + 1 { apply(&mut hp, &mut unc, mul, mulb, HEAD) }
                for _ in 0..sl.score_points.len().saturating_sub(slides) { apply(&mut hp, &mut unc, mul, mulb, TICK) }
            } else if o.spinner {
                for _ in 0..o.sp.req { apply(&mut hp, &mut unc, mul, mulb, 8192) }
            }
            if over > 0.0 && hp - over <= t1 { restart = true; rate *= 0.96; break; }
            if o.last_of_combo {
                apply(&mut hp, &mut unc, mul, mulb, 1028);
                if hp < t2 { cnt += 1; if cnt > 2 { mulb *= 1.07; mul *= 1.03; restart = true; break; } }
            } else {
                apply(&mut hp, &mut unc, mul, mulb, H300);
            }
            let _ = i;
        }
        if !restart && hp < t3 { restart = true; rate *= 0.94; mulb *= 1.01; mul *= 1.01; }
        if !restart && (unc - 200.0) / (n as f64) < t4 { restart = true; rate *= 0.96; mulb *= 1.02; mul *= 1.01; }
        if !restart { return (rate, mul, mulb); }
    }
}

/// Perfect play (every circle on time, sliders followed, spinners spun) as replay input frames.
pub fn auto_inputs(bm: &Beatmap, mods: i32) -> Vec<Input> {
    let s = setup(bm, mods);
    let mut v: Vec<Input> = vec![];
    for o in &s.objs {
        let at = |t: i32| o.slider.as_ref().map_or(o.pos, |sl| { let p = sl.position_at(t); let off = o.stack as f32 * s.radius / 10.0; (p.0 - off, p.1 - off) });
        v.push(Input { t: o.start - 12, x: o.pos.0, y: o.pos.1, keys: 0 });
        if o.spinner {
            let (mut t, mut a) = (o.start, 0.0f32);
            while t < o.end + 20 { v.push(Input { t, x: 256.0 + 100.0 * a.cos(), y: 192.0 + 100.0 * a.sin(), keys: 1 }); a += 0.8; t += 16 }
            v.push(Input { t: o.end + 40, x: 256.0, y: 192.0, keys: 0 });
            continue;
        }
        v.push(Input { t: o.start, x: o.pos.0, y: o.pos.1, keys: 1 });
        let mut t = o.start;
        while t < o.end { t = (t + 8).min(o.end); let p = at(t); v.push(Input { t, x: p.0, y: p.1, keys: 1 }); }
        let p = at(o.end);
        v.push(Input { t: o.end + 1, x: p.0, y: p.1, keys: 0 });
    }
    v.sort_by_key(|i| i.t);
    v.dedup_by(|b, a| a.t == b.t && { *a = *b; true });
    v
}

/// Judge a play. `inputs` must be sorted by time (song ms). Key bits as in .osr: M1=1 M2=2 K1=4 K2=8.
pub fn judge(bm: &Beatmap, mods: i32, inputs: &[Input]) -> Judged {
    let s = setup(bm, mods);
    let (rate, mul, mulb) = calibrate(bm, &s, mods);
    let drain = drain_intervals(bm, &s.objs, s.preempt);
    let rate = if mods & score::Mods::HALF_TIME != 0 { rate * 0.75 } else { rate };
    let (t_end, t_start) = (s.objs.iter().map(|o| o.end).max().unwrap_or(0) + 500, s.objs.first().map_or(0, |o| o.start) - s.preempt - 1);
    let mut r = Run { mods, hpdr: s.hpdr, dm: s.dm, mm: s.mm, mul, mulb, rate, objs: s.objs, drain: drain.clone(), hp: 200.0, hp_t: t_start, score: 0, combo: 0, n: [0; 4], c100: 0, c50miss: 0, events: vec![], fail: None, w: s.w, radius: s.radius, preempt: s.preempt };
    let (mut k, mut prev_keys) = (0usize, 0);
    let held = |k: i32| k & 15 != 0;
    for t in t_start..t_end {
        let mut pressed = false;
        while k < inputs.len() && inputs[k].t <= t {
            let (l, rt) = (inputs[k].keys & 5 != 0, inputs[k].keys & 10 != 0);
            let (pl, pr) = (prev_keys & 5 != 0, prev_keys & 10 != 0);
            if (l && !pl) || (rt && !pr) { pressed = true }
            prev_keys = inputs[k].keys;
            k += 1;
        }
        let cur = if k == 0 { inputs.first().map_or((0.0, 0.0), |i| (i.x, i.y)) } else if k >= inputs.len() { let i = inputs[k - 1]; (i.x, i.y) } else {
            let (a, b) = (inputs[k - 1], inputs[k]);
            let f = if b.t == a.t { 0.0 } else { (t - a.t) as f32 / (b.t - a.t) as f32 };
            (a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f)
        };
        if pressed { r.click(t, cur) }
        r.step_objects(t, cur, held(prev_keys));
    }
    Judged { events: r.events, inputs: inputs.to_vec(), drain_rate: rate, drain, fail: r.fail }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(objs: &str, extra: &str) -> Beatmap {
        crate::parse(&format!("osu file format v14\n[General]\nStackLeniency: 0.7\n[Difficulty]\nHPDrainRate:5\nCircleSize:4\nOverallDifficulty:5\nApproachRate:9\nSliderMultiplier:1\nSliderTickRate:1\n[Events]\n{extra}\n[TimingPoints]\n0,1000,4,1,0,100,1,0\n[HitObjects]\n{objs}\n"))
    }

    #[test]
    fn perfect_play_is_all_300() {
        let bm = map("100,100,2000,5,0,0:0:0:0:\n300,100,2500,1,0,0:0:0:0:\n100,200,3500,6,0,L|200:200,1,100\n256,192,5000,12,0,6000", "");
        let j = judge(&bm, 0, &auto_inputs(&bm, 0));
        let last = j.events.last().unwrap();
        assert_eq!((last.miss, last.n50, last.n100), (0, 0, 0), "{:?}", j.events);
        assert_eq!(last.n300, 4);
        assert!(j.events.iter().all(|e| e.code >= 0), "{:?}", j.events);
        assert_eq!(j.combo_at(i32::MAX).0, 2 + 1 + 1 + 1); // circle, circle, slider head, slider end point, spinner (the slider's final 300 does not add combo)
        assert!(j.hp_at(7000) > 150.0);
    }

    #[test]
    fn click_outside_window_blocked_and_miss_breaks_combo() {
        let bm = map("100,100,2000,5,0,0:0:0:0:\n300,100,2400,1,0,0:0:0:0:", "");
        // clicking circle 2 (300 ms early, inside the 400 ms gate) while circle 1 is still unjudged is blocked
        let inputs = [Input { t: 2100, x: 300.0, y: 100.0, keys: 1 }, Input { t: 2110, x: 300.0, y: 100.0, keys: 0 }];
        let j = judge(&bm, 0, &inputs);
        assert_eq!(j.events.iter().map(|e| (e.obj, e.code)).collect::<Vec<_>>(), vec![(0, MISS), (1, MISS)]);
        assert_eq!(j.combo_at(i32::MAX).0, 0);
        assert!(j.hp_at(3000) < 200.0 - 20.0);
    }

    #[test]
    fn windows_pick_grade() {
        let bm = map("100,100,2000,5,0,0:0:0:0:\n450,300,9000,1,0,0:0:0:0:", ""); // 2nd object continues the combo
        let g = |dt: i32| judge(&bm, 0, &[Input { t: 2000 + dt, x: 100.0, y: 100.0, keys: 1 }]).events[0].code;
        assert_eq!((g(0), g(49), g(50), g(-119)), (H300, H300, H100, H50)); // OD5: 50 / 100 / 150ms windows (int, strict <)
        assert_eq!((g(99), g(100), g(149)), (H100, H50, H50));
        assert_eq!(g(-150), MISS);
    }

    #[test]
    fn break_pauses_drain() {
        let bm = map("100,100,1000,5,0,0:0:0:0:\n300,100,20000,1,0,0:0:0:0:", "2,3000,19000");
        let j = judge(&bm, 0, &auto_inputs(&bm, 0));
        // drain is paused from the first object's end through the break end (stable sim rule)
        assert!(j.hp_at(19000) > j.hp_at(1000) - 1.0, "{} {}", j.hp_at(19000), j.hp_at(1000));
    }
}
