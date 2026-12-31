//! osu!mania judging, ported from stable's mania hit-object manager and ruleset: every update each column's key state (pressed now /
//! pressed last update) is matched against the notes in range — a press hits the column's first unjudged note (a normal note is
//! judged on the press, a long note starts holding: score ticks every 100 ms, the result on release), a release ends a hold, notes
//! not hit by end + the 100 window (×1.5 for ScoreV2 long notes) are missed. Score: ScoreV1 (500,000 spread over the notes, plus a
//! combo bonus that drops on bad hits) or ScoreV2; HP changes only on judgements (mania has no drain).
use super::{Note, NoteKind, Windows};
use crate::judge::{Event, Input, Part};
use crate::Beatmap;
use std::sync::Arc;

pub const H320: i32 = 0x1000_0000;
pub const H300: i32 = 0x800_0000;
pub const H200: i32 = 0x400_0000;
pub const H100: i32 = 0x200_0000;
pub const H50: i32 = 0x100_0000;
pub const MISS: i32 = -65536;
/// a long note let go early: breaks the combo, no HP change, not a miss
pub const HOLD_BREAK: i32 = -1048576;
/// a held long note's 100 ms score tick
pub const TICK: i32 = 7;
const COMBO_INTERVAL: i32 = 100;

/// Which sound a note plays: its head (a normal note's only one), its tail, or the start of a long note's slider loop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sound {
    Head,
    Tail,
}

/// What the stage draws for a note beyond its scroll position.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NoteVis {
    /// held: the head stops at the hit position from here (until it is let go or judged)
    pub freeze: Option<i32>,
    /// let go / missed while frozen: the head scrolls on from the hit position from this time
    pub unfreeze: Option<i32>,
    /// judged good: every sprite hidden from here
    pub finished: Option<i32>,
    /// grey (missing) on / off, in order (60 ms colour fades)
    pub grey: Vec<(i32, bool)>,
    /// spans the long note's body animation runs (held)
    pub anim: Vec<(i32, i32)>,
}

/// The mania side of a judged play (the stage's drawing state and the sounds to play).
#[derive(Clone, Debug, Default)]
pub struct ManiaPlay {
    /// (shared: a live play takes a copy of this state for every drawn frame; the growing lists are shared until the judge adds to them)
    pub notes: Arc<Vec<Note>>,
    pub columns: usize,
    pub windows: Windows,
    pub v2: bool,
    pub preempt: i32,
    pub vis: Arc<Vec<NoteVis>>,
    /// (note, from) of the body animations still running (`NoteVis::anim` has the ended spans)
    pub open_anims: Vec<(usize, i32)>,
    /// per column: ended spans its long-note lighting was on, and since when it is on now
    pub long_lights: Arc<Vec<Vec<(i32, i32)>>>,
    pub open_lights: Vec<Option<i32>>,
    /// ended spans a long note was held (the combo counter takes the hold colour), and since when one is held now
    pub sliding: Arc<Vec<(i32, i32)>>,
    pub open_sliding: Option<i32>,
    /// (time, hit error ms) for the hit-error meter
    pub errors: Arc<Vec<(i32, i32)>>,
    /// (time, note, which end) hit sounds in play order; `slides`: (note, from) slider loops started (stopped by `slide_stops`)
    pub sounds: Arc<Vec<(i32, usize, Sound)>>,
    pub slides: Arc<Vec<(usize, i32)>>,
    pub slide_stops: Arc<Vec<i32>>,
    /// the final score once the play completed (stable rounds the double total; 999,999 shows as 1,000,000)
    pub final_score: Option<i32>,
}

#[derive(Clone, Default)]
struct NoteState {
    is_hit: bool,
    pressed: bool,
    time_press: i32,
    time_release: i32,
    hit_value: i32,
    missing: bool,
    // long notes
    last_score: i32,
    frozen: bool,
    unfrozen: bool,
    unfreeze_time: i32,
    times_pressed: i32,
    times_released: i32,
    start_was_hit: bool,
    hold_break: bool,
    /// a mania-map hold note plays no tail sound once its head played
    no_tail_sound: bool,
    anim_from: Option<i32>,
}

/// stable's mania difficulty range (no mod adjustment).
fn range(d: f64, min: f64, mid: f64, max: f64) -> f64 {
    if d > 5.0 {
        mid + (max - mid) * (d - 5.0) / 5.0
    } else if d < 5.0 {
        mid - (mid - min) * (5.0 - d) / 5.0
    } else {
        mid
    }
}

/// ScoreV2's mania score processor.
#[derive(Clone, Default)]
struct V2 {
    combo: i32,
    portion: f64,
    max_portion: f64,
    max_hits: i32,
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
        let base = match code & !7 {
            H50 => 50.0,
            H100 => 100.0,
            H200 => 200.0,
            H300 | H320 => 300.0,
            _ => 0.0,
        };
        if self.combo > 0 {
            self.portion += base * (self.combo as f64).log(4.0).max(0.5).min(400f64.log(4.0))
        }
    }
}

#[derive(Clone)]
pub struct Judge {
    notes: Vec<Note>,
    st: Vec<NoteState>,
    w: Windows,
    v2: Option<V2>,
    preempt: i32,
    n: usize,
    mods: i32,
    hpdr: f32,
    mul: f64,
    score_mult: f64,
    keys: Vec<bool>,
    keys_last: Vec<bool>,
    next_sound: Vec<Option<usize>>,
    // score
    score: i32,
    score_d: f64,
    combo: i32,
    combo_add: f64,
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
    pub play: ManiaPlay,
    update: u32,
    /// each note's HP after the calibration's last pass reached it (stable's `MaxHp`)
    pub max_hp: Arc<Vec<f64>>,
    perfect: bool,
}

impl Judge {
    /// ScoreV2's combo portion so far (None with classic scoring).
    pub fn v2_portion(&self) -> Option<f64> {
        self.v2.as_ref().map(|v| v.portion)
    }

    /// `notes` from `super::notes`; `relative_speed` and `hit_position` (skin) set the preempt (how early notes are in range).
    pub fn new(
        bm: &Beatmap,
        mods: i32,
        notes: Vec<Note>,
        columns: usize,
        relative_speed: f64,
        hit_position: i32,
    ) -> Self {
        let v2 = mods & crate::score::Mods::SCORE_V2 != 0;
        let w = super::windows(bm, mods, v2);
        let hpdr = bm.difficulty.get("HPDrainRate").map_or(5.0, |&v| v as f32);
        let bl0 =
            crate::slider::beat_length_at_mode(&bm.timing_points, 0.0, super::is_native(bm), 3);
        let longest = notes
            .iter()
            .map(|n| n.end - n.start)
            .max()
            .unwrap_or(i32::MIN);
        let preempt =
            (super::time_for(relative_speed, bl0, hit_position as f64) as i32).max(longest) + 200;
        let n_total = notes.len() as i32;
        let mut j = Self {
            st: vec![
                NoteState {
                    last_score: -1,
                    ..Default::default()
                };
                notes.len()
            ],
            w,
            v2: None,
            preempt,
            n: columns,
            mods,
            hpdr,
            mul: 1.0,
            score_mult: if n_total > 0 {
                500000.0 / n_total as f64 * super::mod_multiplier(bm, mods)
            } else {
                0.0
            },
            keys: vec![false; columns],
            keys_last: vec![false; columns],
            next_sound: vec![None; columns],
            score: 0,
            score_d: 0.0,
            combo: 0,
            combo_add: 100.0,
            counts: [0; 6],
            hp: 200.0,
            fail: None,
            recoveries: if mods & 0x20 == 0 && mods & 2 != 0 {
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
            play: ManiaPlay {
                columns,
                windows: w,
                v2,
                preempt,
                vis: Arc::new(vec![NoteVis::default(); notes.len()]),
                long_lights: Arc::new(vec![vec![]; columns]),
                open_lights: vec![None; columns],
                ..Default::default()
            },
            update: 0,
            max_hp: Default::default(),
            perfect: mods & 0x4000 != 0,
            notes,
        };
        let (mul, max_hp) = j.calibrate(bm);
        (j.mul, j.max_hp) = (mul, Arc::new(max_hp));
        if v2 {
            // the maxima come from the calibration's perfect play: a 320 per note, and one more per long note head
            let mut v = V2 {
                mult: super::mod_multiplier_v2(bm, mods),
                ..Default::default()
            };
            for n in &j.notes {
                if n.is_long() {
                    v.add(H320, true)
                }
                v.add(H320, true)
            }
            (v.max_portion, v.max_hits, v.portion, v.combo) = (
                v.portion,
                j.notes.iter().map(|n| 1 + n.is_long() as i32).sum(),
                0.0,
                0,
            );
            j.v2 = Some(v);
        }
        j.play.notes = Arc::new(j.notes.clone());
        j
    }

    pub fn preempt(&self) -> i32 {
        self.preempt
    }
    /// Notes ending before `t` count as judged without a result (Auto's replay starts at 0).
    pub fn skip_before(&mut self, t: i32) {
        for (s, n) in self.st.iter_mut().zip(&self.notes) {
            if n.end < t {
                s.is_hit = true
            }
        }
    }
    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    /// The HP multiplier stable tunes by replaying a perfect play (its drop rate is unused: mania has no drain).
    /// Also each note's HP after the last pass reached it (stable's `MaxHp`).
    fn calibrate(&self, bm: &Beatmap) -> (f64, Vec<f64>) {
        let hp_dr = self.hpdr as f64;
        let (t1, t3, t4) = (
            range(hp_dr, 195.0, 160.0, 60.0),
            range(hp_dr, 198.0, 180.0, 80.0),
            range(hp_dr, 8.0, 4.0, 0.0),
        );
        let (mut rate, mut mul) = (0.05f64, 1.0f64);
        let Some(first) = self.notes.first() else {
            return (mul, vec![]);
        };
        let mut max_hp = vec![0.0; self.notes.len()];
        loop {
            let (mut hp, mut unc) = (200.0f64, 200.0f64);
            let (mut t, mut bi, mut restart) = (first.start - self.preempt, 0usize, false);
            let reduce = |hp: &mut f64, unc: &mut f64, x: f64| {
                *unc = (*unc - x).max(0.0);
                *hp = (*hp - x).max(0.0)
            };
            let gain = |hp: &mut f64, unc: &mut f64, mul: f64| {
                let d = mul * (1.1 - hp_dr * 0.1);
                if d > 0.0 {
                    *unc += d;
                    *hp = (*hp + d).min(200.0)
                } else {
                    reduce(hp, unc, -d)
                }
            };
            for (k, note) in self.notes.iter().enumerate() {
                let mut blen = 0;
                if let Some(&(bs, be)) = bm.breaks.get(bi) {
                    if bs >= t && be <= note.start {
                        blen = be - bs;
                        bi += 1
                    }
                }
                reduce(&mut hp, &mut unc, rate * (note.start - t - blen) as f64);
                t = note.end;
                if hp <= t1 {
                    restart = true;
                    rate *= 0.96;
                    break;
                }
                let d = rate * (note.end - note.start) as f64;
                let over = (d - hp).max(0.0);
                reduce(&mut hp, &mut unc, d);
                if note.is_long() && self.mods & crate::score::Mods::SCORE_V2 != 0 {
                    gain(&mut hp, &mut unc, mul)
                }
                if over > 0.0 && hp - over <= t1 {
                    restart = true;
                    rate *= 0.96;
                    break;
                }
                gain(&mut hp, &mut unc, mul);
                max_hp[k] = hp;
            }
            if !restart && hp < t3 {
                restart = true;
                rate *= 0.94;
                mul *= 1.01
            }
            if !restart && (unc - 200.0) / (self.notes.len() as f64) < t4 {
                restart = true;
                rate *= 0.96;
                mul *= 1.01
            }
            if !restart {
                return (mul, max_hp);
            }
        }
    }

    /// Set the keys held now (physical column bits).
    fn set_keys(&mut self, bits: i32) {
        for c in 0..self.n {
            self.keys_last[c] = self.keys[c];
            self.keys[c] = bits & (1 << c) != 0;
        }
    }

    /// One game update at song time `t` with the columns held per `bits`.
    pub fn step(&mut self, t: i32, bits: i32) {
        if self.fail.is_some() {
            return;
        }
        self.update += 1;
        self.set_keys(bits);
        let n = self.n;
        let range = self.in_range(t);
        let mut sliding = false;
        let mut taken = vec![false; n];
        // ScoreV2: the note each column's press may hit (an earlier unjudged note keeps it while its 50 window, and the gap to the next, allow)
        let mut target: Vec<Option<usize>> = vec![None; n];
        if self.v2.is_some() {
            let mut done = vec![false; n];
            for i in range.clone().rev() {
                let c = self.notes[i].column;
                if done[c] {
                    continue;
                }
                if self.st[i].is_hit {
                    done[c] = true
                } else if target[c].is_none() || t < self.notes[i].start {
                    target[c] = Some(i)
                } else {
                    let next = &self.notes[target[c].unwrap()];
                    let mut until = (self.notes[i].start + self.w.w50).min(next.start - 1);
                    until += (next.start - self.notes[i].start - self.w.w50 - self.w.w50).max(0);
                    if t <= until {
                        target[c] = Some(i)
                    }
                    done[c] = true;
                }
            }
        }
        for i in range {
            let c = self.notes[i].column;
            if self.st[i].is_hit {
                if self.v2.is_none() && self.notes[i].start > t {
                    taken[c] = true
                }
                continue;
            }
            if taken[c] || t < self.notes[i].start - self.w.early || self.try_miss(i, t) {
                continue;
            }
            let (down, last) = (self.keys[c], self.keys_last[c]);
            if down && !last {
                if self.v2.is_some() && target[c] != Some(i) {
                    continue;
                }
                if !self.notes[i].is_long() {
                    (self.st[i].pressed, self.st[i].time_press) = (true, t);
                    taken[c] = true;
                    self.next_sound[c] = None;
                    Arc::make_mut(&mut self.play.errors).push((t, t - self.notes[i].start));
                    self.judge(i, t);
                } else if !self.st[i].pressed {
                    sliding = true;
                    self.st[i].time_press = t;
                    taken[c] = true;
                    self.next_sound[c] = None;
                    self.st[i].pressed = true;
                    self.st[i].times_pressed += 1;
                    if self.st[i].times_pressed <= 1 {
                        Arc::make_mut(&mut self.play.errors).push((t, t - self.notes[i].start))
                    }
                    self.hit_start(i, t);
                    self.set_long_light(c, true, t);
                }
            } else if down && last {
                if self.notes[i].is_long() && self.st[i].pressed {
                    taken[c] = true;
                    self.next_sound[c] = None;
                    self.holding(i, t);
                    sliding = true;
                    self.set_long_light(c, true, t);
                }
            } else {
                if self.notes[i].is_long() {
                    if self.st[i].pressed {
                        self.st[i].pressed = false;
                        self.st[i].time_release = t;
                        self.st[i].times_released += 1;
                        if self.st[i].times_released <= 1 {
                            Arc::make_mut(&mut self.play.errors).push((t, t - self.notes[i].end))
                        }
                        self.judge(i, t);
                    } else if !self.st[i].missing {
                        self.judge(i, t)
                    }
                }
                self.set_long_light(c, false, t);
            }
        }
        match (sliding, self.play.open_sliding) {
            (true, None) => self.play.open_sliding = Some(t),
            (false, Some(s)) => {
                Arc::make_mut(&mut self.play.sliding).push((s, t));
                self.play.open_sliding = None
            }
            _ => {}
        }
        // a press on a column with nothing to hit plays the column's next note's sound
        for c in 0..n {
            if taken[c] || !self.keys[c] || self.keys_last[c] {
                continue;
            }
            if self.next_sound[c].is_none() {
                self.next_sound[c] = self.notes.iter().position(|x| x.start > t && x.column == c)
            }
            if let Some(i) = self.next_sound[c] {
                self.note_sound(i, t)
            }
        }
    }

    /// stable's in-range list: from a .NET binary search on end times for t − preempt − 200, through the first note starting after t + 300.
    fn in_range(&self, t: i32) -> std::ops::Range<usize> {
        let from = net_lower_bound_end(&self.notes, t - self.preempt - 200);
        let mut to = from;
        while to + 1 < self.notes.len() && self.notes[to].start <= t + 300 {
            to += 1
        }
        if from >= self.notes.len() {
            0..0
        } else {
            from..to + 1
        }
    }

    /// A live update at `t` with the keys unchanged that a stable replay can't show: stable writes a frame on every update that changes
    /// the keys, combo, score or misses, so between two frames the live play may have had updates that changed none of them. The only
    /// lasting effect such an update can have is on a long note let go (or never held) with the combo already at 0: a hold break that
    /// changes nothing on screen, which marks the note missing once its head's 50 window has passed (a missing note isn't judged on
    /// later updates while its key is up). Does nothing when anything visible (a tick, a miss, a result, a combo break) would happen at
    /// `t`: then stable had no update there. ScoreV1 only, not with Sudden Death or Perfect (a hold break fails the play).
    pub fn idle(&mut self, t: i32) {
        if self.fail.is_some() || self.v2.is_some() || self.mods & 0x20 != 0 || self.perfect {
            return;
        }
        let (w, n) = (self.w, self.n);
        let mut taken = vec![false; n];
        let mut breaks = vec![];
        // (the keys are those of the last update: nothing went down or up since)
        let held = self.keys.clone();
        for i in self.in_range(t) {
            let (note, s) = (&self.notes[i], &self.st[i]);
            let c = note.column;
            if s.is_hit {
                if note.start > t {
                    taken[c] = true
                }
                continue;
            }
            if taken[c] || t < note.start - w.early {
                continue;
            }
            if t as f32 >= note.end as f32 + w.w100 as f32 {
                // the miss check judges it: nothing shows only for a long note still held before end + the 50 window
                if note.is_long() && s.pressed && t < note.end + w.w50 {
                    continue;
                }
                return;
            }
            if held[c] {
                if note.is_long() && s.pressed {
                    taken[c] = true;
                    if s.last_score != -1
                        && t <= note.end
                        && t >= note.start
                        && t - s.last_score >= COMBO_INTERVAL
                    {
                        return;
                    }
                }
            } else if note.is_long() {
                if s.pressed {
                    return;
                }
                if s.missing {
                    continue;
                }
                if t < note.start + w.w50 && s.time_press == 0 {
                    continue;
                }
                if t >= note.end - w.w50 || self.combo != 0 {
                    return;
                }
                breaks.push(i);
            }
        }
        self.keys_last.clone_from(&self.keys);
        for i in breaks {
            let missing = t > self.notes[i].start + w.w50;
            self.set_missing(i, missing, t);
            self.stop_anim(i, t);
            self.st[i].last_score = -1;
            if self.notes[i].kind == NoteKind::Long {
                Arc::make_mut(&mut self.play.slide_stops).push(t)
            }
            self.unfreeze(i, t);
            self.st[i].hold_break = true;
            self.set_long_light(self.notes[i].column, false, t);
            self.on_hit(HOLD_BREAK, i, Part::Circle, t);
        }
    }

    /// stable's note sound: a long note plays its tail sound (unless a mania-map hold note already played its head).
    fn note_sound(&mut self, i: usize, t: i32) {
        if !self.notes[i].is_long() {
            Arc::make_mut(&mut self.play.sounds).push((t, i, Sound::Head))
        } else if !self.st[i].no_tail_sound {
            Arc::make_mut(&mut self.play.sounds).push((t, i, Sound::Tail))
        }
    }

    fn set_long_light(&mut self, c: usize, on: bool, t: i32) {
        match (on, self.play.open_lights[c]) {
            (true, None) => self.play.open_lights[c] = Some(t),
            (false, Some(s)) => {
                Arc::make_mut(&mut self.play.long_lights)[c].push((s, t));
                self.play.open_lights[c] = None
            }
            _ => {}
        }
    }

    fn try_miss(&mut self, i: usize, t: i32) -> bool {
        let mut w = self.w.w100 as f32;
        if self.v2.is_some() && self.notes[i].is_long() {
            w *= 1.5;
            if t >= self.notes[i].start + self.w.w100 && !self.st[i].start_was_hit {
                self.hit_start(i, t)
            }
        }
        if t as f32 >= self.notes[i].end as f32 + w && !self.st[i].is_hit {
            self.judge(i, t);
            return true;
        }
        false
    }

    fn classify(&self, d: f32) -> i32 {
        let w = &self.w;
        if d <= w.w320 as f32 {
            H320
        } else if d <= w.w300 as f32 {
            H300
        } else if d <= w.w200 as f32 {
            H200
        } else if d <= w.w100 as f32 {
            H100
        } else if d <= w.w50 as f32 {
            H50
        } else {
            MISS
        }
    }

    fn set_missing(&mut self, i: usize, missing: bool, t: i32) {
        if missing && self.notes[i].is_long() {
            self.unfreeze(i, t)
        }
        if missing != self.st[i].missing {
            self.st[i].missing = missing;
            self.vis(i).grey.push((t, missing))
        }
    }

    /// A note's drawing state, to change (copied first while a frame still reads the old one).
    fn vis(&mut self, i: usize) -> &mut NoteVis {
        &mut Arc::make_mut(&mut self.play.vis)[i]
    }

    fn freeze(&mut self, i: usize, t: i32) {
        self.st[i].frozen = true;
        self.vis(i).freeze.get_or_insert(t);
    }

    fn unfreeze(&mut self, i: usize, t: i32) {
        if !self.st[i].frozen {
            return;
        }
        let at = if self.st[i].unfrozen {
            self.st[i].unfreeze_time
        } else {
            self.notes[i].start.max(t)
        };
        (
            self.st[i].frozen,
            self.st[i].unfrozen,
            self.st[i].unfreeze_time,
        ) = (false, true, at);
        self.vis(i).unfreeze = Some(at);
    }

    fn stop_anim(&mut self, i: usize, t: i32) {
        if let Some(s) = self.st[i].anim_from.take() {
            self.vis(i).anim.push((s, t));
            self.play.open_anims.retain(|o| o.0 != i)
        }
    }

    /// A long note's head press (`HitStart`): freezes the head, starts the sounds; ScoreV2 judges the head here.
    fn hit_start(&mut self, i: usize, t: i32) {
        let v2 = self.v2.is_some();
        if self.st[i].pressed {
            if self.st[i].anim_from.is_none() {
                self.st[i].anim_from = Some(t);
                self.play.open_anims.push((i, t))
            }
            self.st[i].last_score = t;
            // a converted long note starts its slider loop and plays its head; a mania-map hold note only its head
            if self.notes[i].kind == NoteKind::Long {
                Arc::make_mut(&mut self.play.slides).push((i, t))
            }
            Arc::make_mut(&mut self.play.sounds).push((t, i, Sound::Head));
            if self.notes[i].kind == NoteKind::Hold {
                self.st[i].no_tail_sound = true
            }
            if !self.st[i].hold_break {
                self.freeze(i, t)
            }
        }
        let value = if v2 && !self.st[i].hold_break && !self.st[i].start_was_hit {
            let mut v = MISS;
            if self.st[i].pressed {
                v = self.classify((self.st[i].time_press - self.notes[i].start).abs() as f32);
                self.note_sound(i, t)
            }
            v
        } else {
            0
        };
        self.st[i].hit_value = value;
        self.st[i].start_was_hit = true;
        if value == 0 {
            return;
        }
        self.on_hit(value, i, Part::Head, t);
    }

    fn holding(&mut self, i: usize, t: i32) {
        let (s, n) = (&mut self.st[i], &self.notes[i]);
        if s.last_score != -1 && t <= n.end && t >= n.start && t - s.last_score >= COMBO_INTERVAL {
            s.last_score += COMBO_INTERVAL;
            self.on_hit(TICK, i, Part::Tick, t);
        }
    }

    /// stable's result handler (the note's own judgement, then score / HP).
    fn judge(&mut self, i: usize, t: i32) {
        if self.st[i].is_hit {
            return;
        }
        let mut value = if self.notes[i].is_long() {
            self.judge_long(i, t)
        } else {
            self.judge_normal(i, t)
        };
        if value == 0 {
            return;
        }
        if self.perfect && value < H300 {
            value = MISS
        }
        self.set_long_light(self.notes[i].column, false, t);
        self.on_hit(value, i, Part::Circle, t);
    }

    fn judge_normal(&mut self, i: usize, t: i32) -> i32 {
        self.st[i].is_hit = true;
        let mut v = MISS;
        if self.st[i].pressed {
            v = self.classify((self.st[i].time_press - self.notes[i].start).abs() as f32);
            self.note_sound(i, t);
        }
        self.st[i].hit_value = v;
        if v > H50 {
            self.vis(i).finished = Some(t)
        } else {
            self.set_missing(i, true, t)
        }
        v
    }

    fn judge_long(&mut self, i: usize, t: i32) -> i32 {
        let (start, end, w50) = (self.notes[i].start, self.notes[i].end, self.w.w50);
        self.stop_anim(i, t);
        self.st[i].last_score = -1;
        // `UpdateMissing`
        let missing = self.st[i].hit_value == MISS
            || (!self.st[i].pressed && t > start + w50 && !self.st[i].is_hit);
        self.set_missing(i, missing, t);
        if self.st[i].is_hit {
            return self.st[i].hit_value;
        }
        if t < start + w50 && self.st[i].time_press == 0 {
            return 0;
        }
        let long = self.notes[i].kind == NoteKind::Long;
        if t < end - w50 {
            if self.st[i].pressed {
                return 0;
            }
            if long {
                Arc::make_mut(&mut self.play.slide_stops).push(t)
            }
            self.unfreeze(i, t);
            self.st[i].hold_break = true;
            return HOLD_BREAK;
        }
        if t < end + w50 && self.st[i].pressed {
            return 0;
        }
        if long {
            Arc::make_mut(&mut self.play.slide_stops).push(t)
        }
        self.st[i].is_hit = true;
        let s = &self.st[i];
        let v = if self.v2.is_some() {
            let v = self.classify((s.time_release - end).abs() as f32 / 1.5);
            if v > H50 && (s.hold_break || !s.start_was_hit) {
                H50
            } else {
                v
            }
        } else {
            let head = if s.time_press < start - w50 {
                end - 1
            } else if s.time_press >= start {
                s.time_press
            } else {
                start + (start - s.time_press)
            };
            let tail = if s.pressed {
                t
            } else if s.time_release <= end {
                s.time_release
            } else {
                end - (s.time_release - end)
            };
            let (dh, dt) = ((head - start).abs(), (tail - end).abs());
            let sum = dh + dt;
            let w = &self.w;
            let v = if tail < end - w50 {
                MISS
            } else if dh as f64 <= w.w320 as f64 * 1.2 && sum as f64 <= w.w320 as f64 * 2.4 {
                H320
            } else if dh as f64 <= w.w300 as f64 * 1.1 && sum as f64 <= w.w300 as f64 * 2.2 {
                H300
            } else if dh <= w.w200 && sum <= w.w200 * 2 {
                H200
            } else if dh <= w.w100 && sum <= w.w100 * 2 {
                H100
            } else {
                H50
            };
            if v > H200 && s.hold_break {
                H200
            } else {
                v
            }
        };
        self.st[i].hit_value = v;
        if v > 0 {
            self.note_sound(i, t)
        }
        if v < 0 || self.st[i].hold_break || t < end - w50 {
            self.set_missing(i, true, t)
        } else {
            self.vis(i).finished = Some(t)
        }
        v
    }

    /// stable's `IncreaseScoreHit` for mania results: combo, ScoreV1 / V2 score, HP, fail.
    fn on_hit(&mut self, code: i32, i: usize, part: Part, t: i32) {
        if self.fail.is_some() {
            return;
        }
        let hp = self.hpdr;
        let v2 = self.v2.is_some();
        let (mut base, mut add_bonus, mut combo_up, mut dhp) = (0i32, false, true, 0f64);
        match code {
            HOLD_BREAK => {}
            MISS => {
                dhp = (-(hp + 1.0)) as f64
                    * if v2 && self.notes[i].is_long() {
                        0.75
                    } else {
                        1.5
                    };
                self.counts[5] += 1
            }
            TICK => {
                dhp = 0.5 - hp as f64 * 0.05;
                if v2 {
                    combo_up = false
                }
            }
            H320 => {
                base = 320;
                add_bonus = true;
                dhp = self.mul * (1.1 - hp as f64 * 0.1);
                self.counts[0] += 1
            }
            H300 => {
                base = 300;
                add_bonus = true;
                dhp = self.mul * (1.0 - hp as f64 * 0.1);
                self.counts[1] += 1
            }
            H200 => {
                base = 200;
                add_bonus = true;
                dhp = self.mul * (0.8 - hp as f64 * 0.08);
                self.counts[2] += 1
            }
            H100 => {
                base = 100;
                add_bonus = true;
                self.counts[3] += 1
            }
            H50 => {
                base = 50;
                add_bonus = true;
                dhp = (-(hp + 1.0)) as f64 * 0.32;
                self.counts[4] += 1
            }
            _ => combo_up = false,
        }
        // ScoreV1: the combo bonus share (sqrt of a 0..100 bonus meter: +2 / +1 for 320 / 300, down for worse, to 0 on a miss; full every 384 combo)
        let bonus_value = match code {
            MISS => {
                self.combo_add = -56.0;
                0
            }
            H50 => {
                self.combo_add -= 44.0;
                4
            }
            H100 => {
                self.combo_add -= 24.0;
                8
            }
            H200 => {
                self.combo_add -= 8.0;
                16
            }
            H300 => {
                self.combo_add += 1.0;
                32
            }
            H320 => {
                self.combo_add += 2.0;
                32
            }
            _ => 0,
        };
        if self.combo != 0 && self.combo % 384 == 0 {
            self.combo_add = 100.0
        }
        self.combo_add = self.combo_add.clamp(0.0, 100.0);
        let mut points = self.combo_add.sqrt() * bonus_value as f64 * self.score_mult / 320.0;
        let mut whole = 0;
        if add_bonus {
            if !v2 {
                self.score = self.score_d as i32
            }
            points += base as f64 * self.score_mult / 320.0;
            whole = points as i32;
        }
        let mut sd_fail = false;
        if combo_up {
            if code > 0 {
                self.combo += 1
            } else {
                self.combo = 0;
                sd_fail = self.mods & 0x20 != 0
            }
        }
        if sd_fail {
            self.hp = 0.0
        }
        self.hp = if dhp > 0.0 {
            (self.hp + dhp).min(200.0)
        } else {
            (self.hp + dhp).max(0.0)
        };
        if let Some(v) = self.v2.as_mut() {
            v.add(code, combo_up)
        } else {
            self.score += whole;
            self.score_d += points
        }
        let can_fail = self.mods & (1 | 0x80 | 0x2000) == 0 && (!self.replay || self.replay_to_end);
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
        let score = self.current_score();
        let c = self.counts;
        let x = (self.notes[i].column as f32 + 0.5) / self.n as f32 * 512.0;
        self.events.push(Event {
            t,
            obj: i,
            part,
            code,
            pos: (x, 0.0),
            score,
            combo: self.combo,
            hp: self.hp,
            n300: c[1],
            n100: c[3],
            n50: c[4],
            miss: c[5],
            geki: c[0],
            katu: c[2],
            update: self.update,
            aim: None,
        });
    }

    fn current_score(&self) -> i32 {
        let Some(v) = &self.v2 else { return self.score };
        if v.max_hits == 0 {
            return 0;
        }
        let [geki, n300, katu, n100, n50, miss] = self.counts;
        let total = (geki + n300 + katu + n100 + n50 + miss) as f64;
        let acc = if total == 0.0 {
            1.0f32
        } else {
            (50 * n50 + 100 * n100 + 200 * katu + 300 * n300 + 305 * geki) as f32
                / (total * 305.0) as f32
        };
        let combo = if v.max_portion > 0.0 {
            200000.0 * v.portion / v.max_portion
        } else {
            0.0
        };
        ((combo
            + 800000.0
                * (acc as f64).powf((2.0f32 + 2.0f32 * acc) as f64)
                * (total / v.max_hits as f64))
            * v.mult)
            .round_ties_even() as i32
    }

    /// The play completed: stable rounds the ScoreV1 total (999,999 becomes 1,000,000).
    pub fn complete(&mut self) {
        if self.play.final_score.is_some() {
            return;
        }
        let s = if self.v2.is_some() {
            self.current_score()
        } else {
            let s = self.score_d.round_ties_even() as i32;
            if s == 999999 {
                1000000
            } else {
                s
            }
        };
        self.play.final_score = Some(s);
    }

    /// Spans still open (lights, holds, animations) closed at `t`, for a snapshot.
    pub fn snapshot_play(&self, t: i32) -> ManiaPlay {
        let _ = t;
        self.play.clone()
    }
}

/// .NET `List.BinarySearch` with a probe comparing end times (stable's in-range lookup): ~index when not found.
fn net_lower_bound_end(notes: &[Note], x: i32) -> usize {
    let (mut lo, mut hi) = (0i32, notes.len() as i32 - 1);
    while lo <= hi {
        let mid = lo + ((hi - lo) >> 1);
        match notes[mid as usize].end.cmp(&x) {
            std::cmp::Ordering::Equal => return mid as usize,
            std::cmp::Ordering::Less => lo = mid + 1,
            _ => hi = mid - 1,
        }
    }
    lo as usize
}

/// stable's mania Auto replay: per note (start order) the column's key goes down at the start and up 1 ms later (a long note: through
/// end − 1, toggling the column in every frame already inside the hold). Frames carry physical column bits in `keys`.
/// `start`: notes ending before it get no frames (stable's replay start time; 0 for a normal play).
pub fn auto_inputs(notes: &[Note], start: i32) -> Vec<Input> {
    let merge = |m: i32, v: i32| {
        if v > 0 {
            if m & v <= 0 {
                m | v
            } else {
                m & !v
            }
        } else if m & -v > 0 {
            m & !(-v)
        } else {
            m
        }
    };
    let mut frames: Vec<(i32, i32)> = vec![(0, 0)];
    let insert = |frames: &mut Vec<(i32, i32)>, t: i32, v: i32| match frames
        .iter()
        .rposition(|f| f.0 <= t)
    {
        None => frames.push((t, merge(0, v))),
        Some(k) if t == 0 => {
            let m = merge(frames[k].1, v);
            frames.insert(k + 1, (0, m))
        }
        Some(k) if frames[k].0 == t => frames[k].1 = merge(frames[k].1, v),
        Some(k) => {
            let m = merge(frames[k].1, v);
            frames.insert(k + 1, (t, m))
        }
    };
    for n in notes.iter().filter(|n| n.end >= start) {
        let v = 1 << n.column;
        insert(&mut frames, n.start, v);
        if n.is_long() {
            for f in frames.iter_mut().filter(|f| f.0 > n.start && f.0 < n.end) {
                f.1 = merge(f.1, v)
            }
            insert(&mut frames, n.end - 1, -v);
        } else {
            insert(&mut frames, n.start + 1, -v)
        }
    }
    frames
        .into_iter()
        .map(|(t, keys)| Input {
            t,
            x: 0.0,
            y: 0.0,
            keys,
        })
        .collect()
}

/// Mania accuracy in percent (classic: geki = 300; ScoreV2: geki 305 / 305).
pub fn accuracy(e: &Event, v2: bool) -> f64 {
    let total = e.geki + e.n300 + e.katu + e.n100 + e.n50 + e.miss;
    if total == 0 {
        return 100.0;
    }
    let max = if v2 { 305 } else { 300 };
    (((50 * e.n50 + 100 * e.n100 + 200 * e.katu + 300 * e.n300 + max * e.geki) as f32)
        / ((total * max) as f32)) as f64
        * 100.0
}

/// Mania grade from the counts (passed plays): X at 100 %, then S > 95 %, A > 90 %, B > 80 %, C > 70 %, D; HD / FL / FI silver.
pub fn grade(e: &Event, v2: bool, mods: i32) -> crate::score::Grade {
    use crate::score::Grade::*;
    let acc = (accuracy(e, v2) / 100.0) as f32;
    let silver = mods & (8 | 0x400 | super::mods::FADE_IN) != 0;
    if acc == 1.0 {
        if silver {
            XH
        } else {
            X
        }
    } else if acc as f64 > 0.95 {
        if silver {
            SH
        } else {
            S
        }
    } else if acc as f64 > 0.9 {
        A
    } else if acc as f64 > 0.8 {
        B
    } else if acc as f64 > 0.7 {
        C
    } else {
        D
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mania::{keys, notes, SpecialStyle, Stage};

    fn setup(objs: &str, mods: i32) -> (Beatmap, Vec<Note>, usize) {
        let bm = crate::parse(&format!("osu file format v14\n[General]\nMode: 3\n[Difficulty]\nHPDrainRate:8\nCircleSize:4\nOverallDifficulty:8\n[TimingPoints]\n0,500,4,2,0,80,1,0\n[HitObjects]\n{objs}"));
        let k = keys(&bm, mods);
        let stage = Stage::new(k, false, SpecialStyle::None);
        let n = notes(&bm, &stage, &stage.physical_map(mods, 0)).unwrap();
        (bm, n, k)
    }

    fn run(bm: &Beatmap, n: Vec<Note>, k: usize, mods: i32, inputs: &[Input], until: i32) -> Judge {
        let mut j = Judge::new(bm, mods, n, k, 12.0 * 100.0 / 120.0, 402);
        let mut cur = 0;
        let mut ix = 0;
        for t in -2000..until {
            while ix < inputs.len() && inputs[ix].t <= t {
                cur = inputs[ix].keys;
                ix += 1
            }
            j.step(t, cur);
        }
        j
    }

    #[test]
    fn auto_hits_everything_320() {
        let (bm, n, k) = setup("64,192,1000,1,0,0:0:0:0:\n192,192,1000,1,0,0:0:0:0:\n320,192,1200,128,0,2000:0:0:0:0:\n448,192,1500,1,0,0:0:0:0:\n", 0);
        let inputs = auto_inputs(&n, 0);
        let j = run(&bm, n, k, 0, &inputs, 4000);
        let finals: Vec<i32> = j
            .events
            .iter()
            .filter(|e| e.part == Part::Circle)
            .map(|e| e.code)
            .collect();
        assert_eq!(finals, vec![H320; 4]);
        // the hold ticks every 100 ms from its press while held: 1300..=1900 (Auto lets go at end − 1), each raising the combo
        assert_eq!(j.events.iter().filter(|e| e.code == TICK).count(), 7);
        assert_eq!(j.events.last().unwrap().combo, 11);
        let mut j = j;
        j.complete();
        // all 320: the ScoreV1 total is the full 1,000,000
        assert_eq!(j.play.final_score, Some(1000000));
        assert_eq!(accuracy(j.events.last().unwrap(), false), 100.0);
    }

    #[test]
    fn misses_and_windows() {
        let (bm, n, k) = setup(
            "64,192,1000,1,0,0:0:0:0:\n64,192,2000,1,0,0:0:0:0:\n64,192,3000,1,0,0:0:0:0:\n",
            0,
        );
        let w = super::super::windows(&bm, 0, false);
        // press 50 ms late (a 200), skip the second (missed at start + the 100 window), press the third 130 ms early (outside 50: a miss)
        let inputs = [
            Input {
                t: 1050,
                x: 0.0,
                y: 0.0,
                keys: 1,
            },
            Input {
                t: 1060,
                x: 0.0,
                y: 0.0,
                keys: 0,
            },
            Input {
                t: 2870,
                x: 0.0,
                y: 0.0,
                keys: 1,
            },
            Input {
                t: 2880,
                x: 0.0,
                y: 0.0,
                keys: 0,
            },
        ];
        let j = run(&bm, n, k, 0, &inputs, 4000);
        let r: Vec<(i32, i32)> = j.events.iter().map(|e| (e.t, e.code)).collect();
        assert_eq!(r, vec![(1050, H200), (2000 + w.w100, MISS), (2870, MISS)]);
        assert_eq!(j.events.last().unwrap().combo, 0);
    }

    #[test]
    fn hold_released_early_breaks_then_judges() {
        let (bm, n, k) = setup("64,192,1000,128,0,3000:0:0:0:0:\n", 0);
        let inputs = [
            Input {
                t: 1000,
                x: 0.0,
                y: 0.0,
                keys: 1,
            },
            Input {
                t: 1500,
                x: 0.0,
                y: 0.0,
                keys: 0,
            },
            Input {
                t: 2000,
                x: 0.0,
                y: 0.0,
                keys: 1,
            },
            Input {
                t: 3000,
                x: 0.0,
                y: 0.0,
                keys: 0,
            },
        ];
        let j = run(&bm, n, k, 0, &inputs, 4000);
        let r: Vec<i32> = j
            .events
            .iter()
            .filter(|e| e.code != TICK)
            .map(|e| e.code)
            .collect();
        // released at 1500: a hold break (combo 0); re-pressed at 2000 and released on time: the head error is the re-press (1000 ms), a 50
        assert_eq!(r, vec![HOLD_BREAK, H50]);
        assert_eq!(j.play.vis[0].freeze, Some(1000));
        assert_eq!(j.play.vis[0].unfreeze, Some(1500));
    }

    /// First press in the middle of a hold: the head is a hold break once its 50 window passes unheld; the late press then holds
    /// (ticks, head sound) without freezing the head, and an on-time release is a 50. A key already held when the note comes in does nothing
    /// until released (no break while held), then breaks.
    #[test]
    fn hold_pressed_mid_note() {
        let (bm, n, k) = setup("64,192,1000,128,0,3000:0:0:0:0:\n", 0);
        let w50 = super::super::windows(&bm, 0, false).w50;
        let inputs = [
            Input {
                t: 2000,
                x: 0.0,
                y: 0.0,
                keys: 1,
            },
            Input {
                t: 3000,
                x: 0.0,
                y: 0.0,
                keys: 0,
            },
        ];
        let j = run(&bm, n.clone(), k, 0, &inputs, 4000);
        let r: Vec<(i32, i32)> = j
            .events
            .iter()
            .filter(|e| e.code != TICK)
            .map(|e| (e.t, e.code))
            .collect();
        // stable's quirk: an update exactly at start + 50 window breaks without greying the note, so the next update breaks again
        assert_eq!(
            r,
            vec![
                (1000 + w50, HOLD_BREAK),
                (1000 + w50 + 1, HOLD_BREAK),
                (3000, H50)
            ]
        );
        assert_eq!(j.events.iter().filter(|e| e.code == TICK).count(), 9);
        assert_eq!(j.play.vis[0].freeze, None);
        assert!(j.play.sounds.contains(&(2000, 0, Sound::Head)));
        let inputs = [
            Input {
                t: 500,
                x: 0.0,
                y: 0.0,
                keys: 1,
            },
            Input {
                t: 2000,
                x: 0.0,
                y: 0.0,
                keys: 0,
            },
        ];
        let j = run(&bm, n, k, 0, &inputs, 4000);
        assert_eq!(
            j.events.iter().map(|e| (e.t, e.code)).collect::<Vec<_>>()[0],
            (2000, HOLD_BREAK)
        );
    }

    #[test]
    fn session_plays_mania() {
        use crate::judge::{ManiaOpts, Opts, Session};
        let (bm, n, _) = setup(
            "64,192,1000,1,0,0:0:0:0:\n192,192,1500,128,0,2500:0:0:0:0:\n",
            0,
        );
        let mo = ManiaOpts {
            relative_speed: 10.0,
            hit_position: 402,
            split: false,
            special: crate::mania::SpecialStyle::None,
            seed: 0,
        };
        let mut s = Session::new(
            &bm,
            0,
            Opts {
                mania: Some(mo),
                ..Opts::default()
            },
        );
        assert!(s.is_mania() && s.mania_notes().len() == 2);
        s.replay = true;
        for f in auto_inputs(&n, 0) {
            s.push(f)
        }
        s.advance_to(s.t_end);
        let j = s.snapshot(&bm, false);
        assert_eq!(
            j.events
                .iter()
                .filter(|e| e.part == Part::Circle)
                .map(|e| e.code)
                .collect::<Vec<_>>(),
            vec![H320, H320]
        );
        assert_eq!(j.mania.as_ref().unwrap().final_score, Some(1000000));
        assert_eq!(j.accuracy_at(5000), 100.0);
        // no drain: HP stays full; the display eases up from empty
        assert_eq!(j.hp_at(2700), 200.0);
        assert!(j.hp_display_at(-1800) < 1.0 && j.hp_display_at(0) > 199.0);
    }

    /// Live play judges once per frame: a hold held through frames 250 ms apart scores one 100 ms tick per frame (stable's per-update
    /// tick), not one per 100 ms.
    #[test]
    fn live_play_updates_per_frame() {
        use crate::judge::{ManiaOpts, Opts, Session};
        let (bm, _, _) = setup("64,192,1000,128,0,2000:0:0:0:0:\n", 0);
        let mo = ManiaOpts {
            relative_speed: 10.0,
            hit_position: 402,
            split: false,
            special: crate::mania::SpecialStyle::None,
            seed: 0,
        };
        let mut s = Session::new(
            &bm,
            0,
            Opts {
                mania: Some(mo),
                ..Opts::default()
            },
        );
        for t in (750..=2250).step_by(250) {
            s.push(Input {
                t,
                x: 0.0,
                y: 0.0,
                keys: (1000..2000).contains(&t) as i32,
            });
            if t >= s.t_start {
                s.advance_to(t + 1)
            }
        }
        let j = s.snapshot(&bm, false);
        assert_eq!(
            j.events
                .iter()
                .filter(|e| e.code == TICK)
                .map(|e| e.t)
                .collect::<Vec<_>>(),
            vec![1250, 1500, 1750]
        );
        assert_eq!(j.events.last().unwrap().code, H320);
    }

    /// The total is rounded once the last note's end + 200 ms has passed (stable's pass check), so a hold held past its end, judged at
    /// end + the 50 window, still counts.
    #[test]
    fn final_score_waits_for_late_judgements() {
        use crate::judge::{ManiaOpts, Opts, Session};
        let (bm, _, _) = setup(
            "64,192,1000,1,0,0:0:0:0:\n192,192,1500,128,0,2500:0:0:0:0:\n",
            0,
        );
        let mo = ManiaOpts {
            relative_speed: 10.0,
            hit_position: 402,
            split: false,
            special: crate::mania::SpecialStyle::None,
            seed: 0,
        };
        let mut s = Session::new(
            &bm,
            0,
            Opts {
                mania: Some(mo),
                ..Opts::default()
            },
        );
        for t in 900..=3000 {
            s.push(Input {
                t,
                x: 0.0,
                y: 0.0,
                keys: if t == 1000 {
                    1
                } else if (1500..2900).contains(&t) {
                    2
                } else {
                    0
                },
            });
            s.advance_to(t + 1);
        }
        let j = s.snapshot(&bm, false);
        let last = j.events.last().unwrap();
        assert!(last.t > 2500 && last.code == H200);
        assert!((j.mania.as_ref().unwrap().final_score.unwrap() - last.score).abs() <= 1);
    }

    /// A long note let go early with the combo at 0: an unrecorded live update after its head's 50 window marks it missing (an invisible
    /// hold break), so the update at the next frame doesn't judge it and a later re-press still scores; without one it's a miss there.
    #[test]
    fn idle_update_marks_a_let_go_long_note_missing() {
        let (bm, n, k) = setup("64,192,2000,128,0,2400:0:0:0:0:\n", 0);
        let frames = [
            (1990, 1),
            (2050, 0),
            (2300, 0),
            (2310, 1),
            (2400, 0),
            (2700, 0),
        ];
        let finals = |idle: bool| {
            let mut j = Judge::new(&bm, 0, n.clone(), k, 10.0, 402);
            let mut last = None;
            for &(t, keys) in &frames {
                if let (true, Some(l)) = (idle, last) {
                    for u in l + 1..t {
                        j.idle(u)
                    }
                }
                j.step(t, keys);
                last = Some(t);
            }
            j.events
                .iter()
                .filter(|e| e.code != HOLD_BREAK)
                .map(|e| e.code)
                .collect::<Vec<_>>()
        };
        assert_eq!(finals(false), vec![MISS]);
        assert_eq!(finals(true), vec![H50]);
    }

    /// A replay's press and release in the same ms are two updates: the tap hits.
    #[test]
    fn same_ms_replay_frames_each_get_an_update() {
        use crate::judge::{ManiaOpts, Opts, Session};
        let (bm, _, _) = setup("64,192,1000,1,0,0:0:0:0:\n", 0);
        let mo = ManiaOpts {
            relative_speed: 10.0,
            hit_position: 402,
            split: false,
            special: crate::mania::SpecialStyle::None,
            seed: 0,
        };
        let mut s = Session::new(
            &bm,
            0,
            Opts {
                mania: Some(mo),
                ..Opts::default()
            },
        );
        s.replay = true;
        for keys in [1, 0] {
            s.push(Input {
                t: 1000,
                x: 0.0,
                y: 0.0,
                keys,
            })
        }
        s.advance_to(s.t_end);
        let j = s.snapshot(&bm, false);
        assert_eq!(
            j.events.iter().map(|e| e.code).collect::<Vec<_>>(),
            vec![H320]
        );
    }

    /// Active play (stable's break mode off) starts when the first note scrolls in: the mania preempt, not the approach rate's.
    #[test]
    fn active_span_starts_with_the_mania_preempt() {
        use crate::judge::{ManiaOpts, Opts, Session};
        let (bm, _, _) = setup("64,192,5000,1,0,0:0:0:0:\n", 0);
        let mo = ManiaOpts {
            relative_speed: 10.0,
            hit_position: 402,
            split: false,
            special: crate::mania::SpecialStyle::None,
            seed: 0,
        };
        let s = Session::new(
            &bm,
            0,
            Opts {
                mania: Some(mo),
                ..Opts::default()
            },
        );
        assert_eq!(s.active_span().0, 5000 - s.mania_preempt() + 1);
    }

    #[test]
    fn auto_frames_merge_columns() {
        let (_, n, _) = setup("64,192,1000,1,0,0:0:0:0:\n192,192,1000,1,0,0:0:0:0:\n320,192,900,128,0,1500:0:0:0:0:\n", 0);
        let f: Vec<(i32, i32)> = auto_inputs(&n, 0).iter().map(|i| (i.t, i.keys)).collect();
        assert_eq!(f, vec![(0, 0), (900, 4), (1000, 7), (1001, 4), (1499, 0)]);
    }
}
