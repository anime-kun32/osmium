//! osu!taiko star rating, ported from stable's taiko difficulty calculator: per object a rhythm strain (how the gaps between notes
//! change, grouped into runs of the same rhythm and runs of the same pattern), a reading strain (scroll speed), a colour strain (how
//! the don / kat sequence repeats: mono streaks, alternating patterns, repeating patterns) and a stamina strain (tapping speed per
//! hand), each in 400 ms section peaks; the four combined per section, weighted 0.9ⁿ and rescaled.
use super::{objects, TaikoKind, TaikoObject};
use crate::stars::{logistic, logistic_exp, net_cmp, norm, reverse_lerp, smootherstep};
use crate::{difficulty::difficulty_range, Beatmap, TimingPoint};

/// .NET's Math.Max: NaN wins.
fn nmax(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

/// A difficulty object (every map object from the third on).
struct D {
    start: f64,
    delta: f64,
    note: bool,
    rim: bool,
    /// index in its colour's list (centre or rim; None for drumrolls / swells) and in the note list (0 for drumrolls / swells, as stable
    /// leaves it)
    mono: Option<(bool, usize)>,
    note_index: usize,
    ratio: f64,
    bpm: f64,
    streak: Option<usize>,
    alt: Option<usize>,
    rep: Option<usize>,
    same_rhythm: Option<usize>,
    same_pattern: Option<usize>,
}

struct Streak {
    objs: Vec<usize>,
    parent: usize,
    index: usize,
}
struct Alt {
    streaks: Vec<usize>,
    parent: usize,
    index: usize,
}
struct Rep {
    alts: Vec<usize>,
    prev: Option<usize>,
    interval: i32,
}
struct RhythmGroup {
    objs: Vec<usize>,
    prev: Option<usize>,
    hit_interval: Option<f64>,
    ratio: f64,
    interval: f64,
}
struct PatternGroup {
    groups: Vec<usize>,
    prev: Option<usize>,
}

struct Calc {
    d: Vec<D>,
    notes: Vec<usize>,
    centre: Vec<usize>,
    rim: Vec<usize>,
    streaks: Vec<Streak>,
    alts: Vec<Alt>,
    reps: Vec<Rep>,
    rhythm: Vec<RhythmGroup>,
    patterns: Vec<PatternGroup>,
}

const COMMON_RATIOS: [f64; 9] = [1.0, 2.0, 0.5, 3.0, 1.0 / 3.0, 1.5, 2.0 / 3.0, 1.25, 0.8];

fn point_at(tps: &[TimingPoint], t: f64) -> Option<&TimingPoint> {
    tps.iter().rev().find(|p| p.time <= t).or(tps.first())
}

/// stable's timing point at `t`: the last uninherited one at or before it, else the first uninherited one.
fn timing_at(tps: &[TimingPoint], t: f64) -> Option<&TimingPoint> {
    let mut found = None;
    for p in tps {
        if p.time > t {
            break;
        }
        if p.uninherited {
            found = Some(p)
        }
    }
    found.or_else(|| tps.iter().find(|p| p.uninherited))
}

/// .NET's interval grouping: runs of (almost, within 5 ms) equal intervals.
fn group_by_interval(n: usize, interval: impl Fn(usize) -> f64) -> Vec<Vec<usize>> {
    let near = |a: f64, b: f64| (a - b).abs() <= 5.0;
    let mut out = vec![];
    let mut i = 0;
    while i < n {
        let mut g = vec![i];
        i += 1;
        let mut done = false;
        while i + 1 < n {
            if !near(interval(i), interval(i + 1)) {
                if interval(i + 1) > interval(i) + 5.0 {
                    g.push(i);
                    i += 1
                }
                done = true;
                break;
            }
            g.push(i);
            i += 1;
        }
        if !done && n > 2 && i < n && near(interval(n - 1), interval(n - 2)) {
            g.push(i);
            i += 1
        }
        out.push(g);
    }
    out
}

impl Calc {
    fn previous_note(&self, i: usize, k: usize) -> Option<usize> {
        self.d[i]
            .note_index
            .checked_sub(k + 1)
            .and_then(|j| self.notes.get(j).copied())
    }
    fn next_note(&self, i: usize, k: usize) -> Option<usize> {
        self.notes.get(self.d[i].note_index + k + 1).copied()
    }
    fn previous_mono(&self, i: usize, k: usize) -> Option<usize> {
        let (rim, idx) = self.d[i].mono?;
        let list = if rim { &self.rim } else { &self.centre };
        idx.checked_sub(k + 1).and_then(|j| list.get(j).copied())
    }
    fn hit_type(&self, i: usize) -> Option<bool> {
        self.d[i].note.then_some(self.d[i].rim)
    }
    fn streak_type(&self, s: usize) -> Option<bool> {
        self.hit_type(self.streaks[s].objs[0])
    }

    /// stable's colour encoding: mono streaks (runs of one colour), alternating patterns (streaks of equal length), repeating patterns.
    fn colour(&mut self) {
        let mut cur: Option<usize> = None;
        for i in 0..self.d.len() {
            let prev = self.previous_note(i, 0);
            if cur.is_none()
                || prev.is_none()
                || self.hit_type(i) != prev.and_then(|p| self.hit_type(p))
            {
                self.streaks.push(Streak {
                    objs: vec![],
                    parent: 0,
                    index: 0,
                });
                cur = Some(self.streaks.len() - 1);
            }
            self.streaks[cur.unwrap()].objs.push(i);
        }
        let mut alt: Option<usize> = None;
        for s in 0..self.streaks.len() {
            if alt.is_none() || self.streaks[s].objs.len() != self.streaks[s - 1].objs.len() {
                self.alts.push(Alt {
                    streaks: vec![],
                    parent: 0,
                    index: 0,
                });
                alt = Some(self.alts.len() - 1);
            }
            self.alts[alt.unwrap()].streaks.push(s);
        }
        let same_len = |c: &Calc, a: usize, b: usize| {
            c.streaks[c.alts[a].streaks[0]].objs.len() == c.streaks[c.alts[b].streaks[0]].objs.len()
        };
        let repetition = |c: &Calc, a: usize, b: usize| {
            same_len(c, a, b)
                && c.alts[a].streaks.len() == c.alts[b].streaks.len()
                && c.streak_type(c.alts[a].streaks[0]) == c.streak_type(c.alts[b].streaks[0])
        };
        let n = self.alts.len();
        let mut i = 0;
        let mut prev: Option<usize> = None;
        while i < n {
            let mut rep = Rep {
                alts: vec![],
                prev,
                interval: 17,
            };
            let mut flag = i + 2 < n && repetition(self, i, i + 2);
            if !flag {
                rep.alts.push(i)
            } else {
                while flag {
                    rep.alts.push(i);
                    i += 1;
                    flag = i + 2 < n && repetition(self, i, i + 2);
                }
                rep.alts.push(i);
                rep.alts.push(i + 1);
                i += 1;
            }
            self.reps.push(rep);
            prev = Some(self.reps.len() - 1);
            i += 1;
        }
        for r in 0..self.reps.len() {
            let mut interval = 17;
            if let Some(mut p) = self.reps[r].prev {
                for k in 1..16 {
                    let (a, b) = (&self.reps[r].alts, &self.reps[p].alts);
                    if a.len() == b.len() && (0..a.len().min(2)).all(|j| same_len(self, a[j], b[j]))
                    {
                        interval = k.min(16);
                        break;
                    }
                    match self.reps[p].prev {
                        Some(q) => p = q,
                        None => break,
                    }
                }
            }
            self.reps[r].interval = interval;
        }
        for r in 0..self.reps.len() {
            for (ai, &a) in self.reps[r].alts.clone().iter().enumerate() {
                (self.alts[a].parent, self.alts[a].index) = (r, ai);
                for (si, &s) in self.alts[a].streaks.clone().iter().enumerate() {
                    (self.streaks[s].parent, self.streaks[s].index) = (a, si);
                    for &o in &self.streaks[s].objs.clone() {
                        (self.d[o].rep, self.d[o].alt, self.d[o].streak) =
                            (Some(r), Some(a), Some(s))
                    }
                }
            }
        }
    }

    /// stable's rhythm grouping (notes only): runs of the same rhythm, then runs of the same pattern of runs.
    fn rhythm(&mut self) {
        let notes = self.notes.clone();
        for g in group_by_interval(notes.len(), |k| self.d[notes[k]].delta) {
            let objs: Vec<usize> = g.iter().map(|&k| notes[k]).collect();
            let prev = self.rhythm.len().checked_sub(1);
            // deltas normalised: within 5 ms of the smallest of a cluster they take the cluster's median
            let mut distinct: Vec<f64> = vec![];
            for &o in &objs {
                let v = self.d[o].delta;
                if !distinct.iter().any(|&x| x == v) {
                    distinct.push(v)
                }
            }
            distinct.sort_by(|a, b| net_cmp(*a, *b));
            let mut clusters: Vec<Vec<f64>> = vec![];
            for v in distinct {
                match clusters.last_mut() {
                    Some(c) if (v - c[0]).abs() <= 5.0 => c.push(v),
                    _ => clusters.push(vec![v]),
                }
            }
            let median = |v: f64| {
                clusters.iter().find(|c| c.contains(&v)).map_or(v, |c| {
                    let m = c.len() / 2;
                    if c.len() % 2 == 1 {
                        c[m]
                    } else {
                        (c[m - 1] + c[m]) / 2.0
                    }
                })
            };
            let list: Vec<f64> = objs
                .iter()
                .skip(1)
                .map(|&o| median(self.d[o].delta))
                .collect();
            let num = list.first().map_or(0.0, |v| v.round_ties_even());
            let prev_hi = prev.and_then(|p| self.rhythm[p].hit_interval);
            let hit_interval = (!list.is_empty()).then(|| match prev_hi {
                Some(v) if (num - v).abs() <= 5.0 => v,
                _ => num,
            });
            let ratio = match (prev_hi, hit_interval) {
                (Some(a), Some(b)) => b / a,
                _ => 1.0,
            };
            let start = self.d[objs[0]].start;
            let interval = match prev {
                Some(p) => {
                    let ps = self.d[self.rhythm[p].objs[0]].start;
                    if (start - ps).abs() <= 5.0 {
                        0.0
                    } else {
                        start - ps
                    }
                }
                None => f64::INFINITY,
            };
            for &o in &objs {
                self.d[o].same_rhythm = Some(self.rhythm.len())
            }
            self.rhythm.push(RhythmGroup {
                objs,
                prev,
                hit_interval,
                ratio,
                interval,
            });
        }
        let n = self.rhythm.len();
        for g in group_by_interval(n, |k| self.rhythm[k].interval) {
            let prev = self.patterns.len().checked_sub(1);
            for &r in &g {
                for &o in &self.rhythm[r].objs.clone() {
                    self.d[o].same_pattern = Some(self.patterns.len())
                }
            }
            self.patterns.push(PatternGroup { groups: g, prev });
        }
    }

    fn group_duration(&self, g: usize) -> f64 {
        let o = &self.rhythm[g].objs;
        self.d[*o.last().unwrap()].start - self.d[o[0]].start
    }
    fn pattern_interval(&self, p: usize) -> f64 {
        let g = &self.patterns[p].groups;
        self.rhythm[if g.len() <= 1 { g[0] } else { g[1] }].interval
    }

    fn rhythm_value(&self, i: usize, window: f64) -> f64 {
        let (mut a, mut b, mut penalty, mut prev_factor) = (0.0, 0.0, 0.0, 0.0);
        if let Some(g) = self.d[i]
            .same_rhythm
            .filter(|&g| self.rhythm[g].objs[0] == i)
        {
            a += 10.0 * self.group_value(g, window);
            penalty = self.repeated_interval_penalty(g, window, 0.1);
            prev_factor = match self.rhythm[g].prev {
                None => 1.0,
                Some(p) => {
                    let first = self.d[self.rhythm[p].objs[0]].delta;
                    let iv = self.rhythm[p].hit_interval.unwrap_or(first);
                    1.0 - 0.75
                        * logistic(first / iv.max(1.0), 1.75, 20.0, 1.0)
                        * reverse_lerp(self.rhythm[p].objs.len() as f64, 8.0, 2.0)
                }
            };
        }
        if let Some(p) = self.d[i]
            .same_pattern
            .filter(|&p| self.rhythm[self.patterns[p].groups[0]].objs[0] == i)
        {
            let ratio = match self.patterns[p].prev {
                Some(q) => self.pattern_interval(p) / self.pattern_interval(q),
                None => 1.0,
            };
            b += 1.15 * ratio_difficulty(ratio, 8);
        }
        nmax(a, b) * penalty * prev_factor
    }

    fn group_value(&self, g: usize, window: f64) -> f64 {
        let grp = &self.rhythm[g];
        let mut v = ratio_difficulty(grp.ratio, 8);
        let prev = grp.prev.and_then(|p| self.rhythm[p].hit_interval);
        v *= self.repeated_interval_penalty(g, window, 0.1);
        let duration = self.group_duration(g);
        if let (Some(p), true) = (prev, grp.objs.len() > 1) {
            let extra = duration - p * grp.objs.len() as f64;
            if extra > 0.0 {
                v *= logistic(extra / window, 0.35, 2.0, 1.0)
            }
        }
        v *= logistic(duration / window, 0.3, 2.0, 1.0);
        v.powf(0.75)
    }

    fn repeated_interval_penalty(&self, g: usize, window: f64, threshold: f64) -> f64 {
        let similar = |n: usize| -> f64 {
            let mut list = vec![];
            let mut cur = Some(g);
            for _ in 0..n {
                let Some(c) = cur else { break };
                list.push(self.rhythm[c].hit_interval);
                cur = self.rhythm[c].prev
            }
            let list: Vec<f64> = list.into_iter().flatten().collect();
            if list.len() < n {
                return 1.0;
            }
            for a in 0..list.len() {
                for b in a + 1..list.len() {
                    if (1.0 - list[a] / list[b]).abs() <= threshold {
                        return 0.8;
                    }
                }
            }
            1.0
        };
        let v3 = similar(3);
        let v4 = if self.rhythm[g].objs.len() < 6 {
            similar(4)
        } else {
            1.0
        };
        let long = (1.0 - self.group_duration(g) * 2.0 / window).max(0.5);
        v3.min(v4) * long
    }

    fn stamina_value(&self, i: usize) -> f64 {
        let d = &self.d[i];
        if !d.note {
            return 0.0;
        }
        // (stable's "previous" here is two back)
        let prev = i.checked_sub(2);
        let fingers = {
            let s = d.streak.map(|s| &self.streaks[s]);
            let prev_change = s.and_then(|s| self.previous_note(s.objs[0], 0));
            let next_change = s.and_then(|s| self.next_note(*s.objs.last().unwrap(), 0));
            if prev_change.is_some_and(|p| d.start - self.d[p].start < 300.0)
                || next_change.is_some_and(|n| self.d[n].start - d.start < 300.0)
            {
                2
            } else {
                8
            }
        };
        let mono = self.previous_mono(i, fingers - 1);
        let mut v = 0.5;
        let Some(p) = prev else { return v };
        if let Some(m) = mono {
            v += speed_bonus(d.start - self.d[m].start)
                + 0.5 * speed_bonus(d.start - self.d[p].start)
        }
        v
    }

    fn colour_value(&self, i: usize) -> f64 {
        let d = &self.d[i];
        let mut v = 0.0;
        if let Some(s) = d.streak.filter(|&s| self.streaks[s].objs[0] == i) {
            let a = self.streaks[s].parent;
            v += logistic_exp(
                std::f64::consts::E * self.streaks[s].index as f64 - std::f64::consts::E * 2.0,
                1.0,
            ) * self.alt_value(a)
                * 0.5;
        }
        if let Some(a) = d
            .alt
            .filter(|&a| self.streaks[self.alts[a].streaks[0]].objs[0] == i)
        {
            v += self.alt_value(a)
        }
        if let Some(r) = d
            .rep
            .filter(|&r| self.streaks[self.alts[self.reps[r].alts[0]].streaks[0]].objs[0] == i)
        {
            v += self.rep_value(r)
        }
        v * self.consistent_ratio_penalty(i, 0.01, 64)
    }

    fn alt_value(&self, a: usize) -> f64 {
        logistic_exp(
            std::f64::consts::E * self.alts[a].index as f64 - std::f64::consts::E * 2.0,
            1.0,
        ) * self.rep_value(self.alts[a].parent)
    }
    fn rep_value(&self, r: usize) -> f64 {
        2.0 * (1.0
            - logistic_exp(
                std::f64::consts::E * self.reps[r].interval as f64 - std::f64::consts::E * 2.0,
                1.0,
            ))
    }

    /// stable compares each object's rhythm ratio with the object two before the evaluated one (its "previous" never moves).
    fn consistent_ratio_penalty(&self, i: usize, threshold: f64, max: usize) -> f64 {
        let (mut count, mut sum) = (0, 0.0);
        let mut ratios = vec![];
        let mut cur = i;
        let prev = i.checked_sub(2);
        for _ in 0..max {
            if cur <= 1 {
                break;
            }
            let (r, pr) = (self.d[cur].ratio, self.d[prev.unwrap()].ratio);
            ratios.push(r);
            if (1.0 - r / pr).abs() <= threshold {
                count += 1;
                sum += r;
                break;
            }
            cur = prev.unwrap();
        }
        if count > 0 {
            return 1.0 - sum / (count + 1) as f64 * 0.8;
        }
        if ratios.len() <= 1 {
            return 1.0;
        }
        let avg = ratios.iter().sum::<f64>() / ratios.len() as f64;
        let dev = ratios
            .iter()
            .map(|r| (r - avg).abs())
            .fold(
                f64::NEG_INFINITY,
                |a, b| if net_cmp(b, a).is_gt() { b } else { a },
            );
        0.7 + 0.3 * smootherstep(dev, 0.0, 1.0)
    }

    fn reading_value(&self, i: usize) -> f64 {
        let d = &self.d[i];
        let bpm = d.bpm.max(1.0);
        let (lo_min, lo_max, hi_min, hi_max) = (360.0, 480.0, 480.0, 640.0);
        let a = 0.5
            * logistic(
                bpm,
                (lo_max + lo_min) / 2.0,
                1.0 / ((lo_max - lo_min) / 10.0),
                1.0,
            );
        let dense = logistic(21000.0 / bpm / d.delta.max(1.0), 0.925, 15.0, 1.0);
        let b = (1.0 - 0.33 * dense)
            * logistic(
                bpm,
                (hi_max + hi_min) / 2.0 + 8.0 * dense,
                (1.0 + 0.5 * dense) / ((hi_max - hi_min) / 10.0),
                1.0,
            );
        a + b
    }

    fn streak_position(&self, i: usize) -> usize {
        self.d[i].streak.map_or(0, |s| {
            self.streaks[s]
                .objs
                .iter()
                .position(|&o| o == i)
                .unwrap_or(usize::MAX)
        })
    }
}

fn speed_bonus(interval: f64) -> f64 {
    20.0 / interval.max(1.0)
}

fn ratio_difficulty(ratio: f64, terms: i32) -> f64 {
    let ratio = if ratio.is_nan() || ratio.is_infinite() {
        0.0
    } else {
        ratio
    };
    let mut v = 0.0;
    for i in 1..=terms {
        v += -(i as f64 * std::f64::consts::PI * ratio).cos().powf(4.0)
    }
    v += terms as f64 / (1.0 + ratio);
    v += bell(ratio, 1.0, 0.5, 1.0);
    v -= bell(ratio, 1.0, 0.3, 1.0);
    v.max(0.0) / 8f64.sqrt()
}

fn bell(x: f64, mean: f64, width: f64, mult: f64) -> f64 {
    mult * (std::f64::consts::E * -((x - mean).powf(2.0) / width.powf(2.0))).exp()
}

/// One strain skill's 400 ms sections.
#[derive(Default)]
struct Sections {
    peaks: Vec<f64>,
    peak: f64,
    end: f64,
    values: Vec<f64>,
}

impl Sections {
    /// Closes the sections object `i` is past; a new section starts at the skill's `strain` decayed (`base` per second) to its start.
    fn advance(&mut self, d: &[D], i: usize, strain: f64, base: f64) {
        if i == 0 {
            self.end = (d[i].start / 400.0).ceil() * 400.0
        }
        while d[i].start > self.end {
            self.peaks.push(self.peak);
            self.peak = strain * base.powf((self.end - d[i - 1].start) / 1000.0);
            self.end += 400.0;
        }
    }
    fn push(&mut self, v: f64) {
        self.peak = nmax(v, self.peak);
        self.values.push(v)
    }
    fn all_peaks(&self) -> Vec<f64> {
        let mut v = self.peaks.clone();
        v.push(self.peak);
        v
    }
    fn difficulty(&self) -> f64 {
        weighted(self.all_peaks().into_iter().filter(|&p| p > 0.0).collect())
    }
    /// stable's count of the strains near the top ones
    fn top_weighted(&self, difficulty: f64) -> f64 {
        if self.values.is_empty() {
            return 0.0;
        }
        let k = difficulty * (1.0 - 0.9);
        if k == 0.0 {
            return self.values.len() as f64;
        }
        self.values
            .iter()
            .map(|&s| 1.1 / (1.0 + (-10.0 * (s / k - 0.88)).exp()))
            .sum()
    }
}

fn weighted(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| net_cmp(*b, *a));
    let (mut sum, mut w) = (0.0, 1.0);
    for p in v {
        sum += p * w;
        w *= 0.9
    }
    sum
}

/// osu!taiko star rating of `bm` with `mods` (EZ / HR / DT / HT matter).
pub fn stars(bm: &Beatmap, mods: i32) -> f64 {
    stars_at(bm, mods, crate::score::stable_rate(mods))
}

/// `stars` at another speed than stable's.
pub(crate) fn stars_at(bm: &Beatmap, mods: i32, rate: f64) -> f64 {
    rating(bm, mods, rate, &objects(bm, mods, false), &mut None)
}

/// The skills' strains per difficulty object (rhythm, reading, colour, stamina), for checking against stable's.
#[doc(hidden)]
pub fn strains(bm: &Beatmap, mods: i32) -> Vec<[f64; 4]> {
    let mut out = Some(vec![]);
    rating(
        bm,
        mods,
        crate::score::stable_rate(mods),
        &objects(bm, mods, false),
        &mut out,
    );
    out.unwrap()
}

fn rating(
    bm: &Beatmap,
    mods: i32,
    rate: f64,
    objs: &[TaikoObject],
    dump: &mut Option<Vec<[f64; 4]>>,
) -> f64 {
    if objs.is_empty() {
        return 0.0;
    }
    let tps = &bm.timing_points;
    let convert = bm
        .general
        .get("Mode")
        .and_then(|m| m.trim().parse::<i32>().ok())
        .unwrap_or(0)
        == 0;
    let relax = mods & crate::score::Mods::RELAX != 0;
    let od = bm
        .difficulty
        .get("OverallDifficulty")
        .copied()
        .unwrap_or(5.0);
    let window = 2.0 * (difficulty_range(od, 50.0, 35.0, 20.0, mods).floor() - 0.5) / rate;
    let sm_play = bm
        .difficulty
        .get("SliderMultiplier")
        .copied()
        .unwrap_or(1.4)
        * 1.399999976158142;
    let modf = if mods & crate::difficulty::EASY != 0 {
        0.800000011920929
    } else if mods & crate::difficulty::HARD_ROCK != 0 {
        1.399999976158142
    } else {
        1.0
    };
    let global_sv = sm_play / 1.399999976158142 * modf;
    let mut c = Calc {
        d: vec![],
        notes: vec![],
        centre: vec![],
        rim: vec![],
        streaks: vec![],
        alts: vec![],
        reps: vec![],
        rhythm: vec![],
        patterns: vec![],
    };
    for i in 2..objs.len() {
        let (o, last) = (&objs[i], &objs[i - 1]);
        let idx = c.d.len();
        let note = o.kind == TaikoKind::Circle;
        let rim = note && !o.don;
        let mono = note.then(|| {
            let list = if rim { &mut c.rim } else { &mut c.centre };
            list.push(idx);
            (rim, list.len() - 1)
        });
        let note_index = if note {
            c.notes.push(idx);
            c.notes.len() - 1
        } else {
            0
        };
        let start = o.start as f64 / rate;
        let delta = (o.start - last.start) as f64 / rate;
        let ratio = match c.d.last() {
            None => 1.0,
            Some(p) => {
                let x = delta / p.delta;
                *COMMON_RATIOS
                    .iter()
                    .min_by(|a, b| net_cmp((*a - x).abs(), (*b - x).abs()))
                    .unwrap()
            }
        };
        let at = start * rate;
        let bpm = timing_at(tps, at).map_or(0.0, |p| {
            if p.beat_length != 0.0 {
                60000.0 / p.beat_length
            } else {
                0.0
            }
        });
        let sv = point_at(tps, at).map_or(1.0, |p| {
            if p.beat_length >= 0.0 {
                1.0
            } else {
                100.0 / -p.beat_length
            }
        });
        c.d.push(D {
            start,
            delta,
            note,
            rim,
            mono,
            note_index,
            ratio,
            bpm: bpm * (global_sv * (sv * modf) * rate),
            streak: None,
            alt: None,
            rep: None,
            same_rhythm: None,
            same_pattern: None,
        });
    }
    c.colour();
    c.rhythm();
    let decay = |base: f64, ms: f64| base.powf(ms / 1000.0);
    let (mut rhythm, mut reading, mut colour, mut stamina) = (
        Sections::default(),
        Sections::default(),
        Sections::default(),
        Sections::default(),
    );
    let (mut rhythm_s, mut reading_s, mut reading_own, mut colour_s, mut stamina_s) =
        (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for i in 0..c.d.len() {
        let dt = c.d[i].delta;
        rhythm.advance(&c.d, i, rhythm_s, 0.4);
        rhythm_s *= decay(0.4, dt);
        rhythm_s +=
            c.rhythm_value(i, window) * logistic(c.stamina_value(i) - 0.5, 1.0 / 15.0, 50.0, 1.0);
        rhythm.push(rhythm_s);
        reading.advance(&c.d, i, reading_s, 0.4);
        reading_s *= decay(0.4, dt);
        if c.d[i].note {
            let pos = c.streak_position(i) as f64;
            reading_own *= logistic(pos, 4.0, -0.04, 0.5) + 0.5;
            reading_own *= 0.4;
            reading_own += c.reading_value(i);
            reading_s += reading_own;
        }
        reading.push(reading_s);
        colour.advance(&c.d, i, colour_s, 0.8);
        colour_s *= decay(0.8, dt);
        colour_s += c.colour_value(i) * 0.12;
        colour.push(colour_s);
        stamina.advance(&c.d, i, stamina_s, 0.4);
        stamina_s *= decay(0.4, dt);
        let pos = c.streak_position(i) as f64;
        let bonus = if convert {
            1.0
        } else {
            1.0 + 0.5 * reverse_lerp(pos, 5.0, 20.0)
        };
        stamina_s += c.stamina_value(i) * 1.1 * bonus;
        stamina.push(stamina_s);
        if let Some(d) = dump.as_mut() {
            d.push([rhythm_s, reading_s, colour_s, stamina_s])
        }
    }
    let stamina_value = stamina.difficulty();
    let colour_rating = colour.difficulty() * 0.031640625000000006;
    let stamina_rating = stamina_value * 0.037546875;
    let pattern = (stamina_rating * colour_rating).powf(0.1);
    let length_bonus =
        1.0 + 0.15 * reverse_lerp(stamina.top_weighted(stamina_value), 1000.0, 1555.0);
    let (r, rd, co, st) = (
        rhythm.all_peaks(),
        reading.all_peaks(),
        colour.all_peaks(),
        stamina.all_peaks(),
    );
    let mut combined = vec![];
    for i in 0..co.len() {
        let rv = r[i] * 0.06496875 * pattern;
        let rdv = rd[i] * 0.0084375;
        let cv = if relax {
            0.0
        } else {
            co[i] * 0.031640625000000006
        };
        let sv = st[i] * 0.037546875 * length_bonus / if convert || relax { 1.5 } else { 1.0 };
        let v = norm(2.0, &[norm(1.5, &[cv, sv]), rv, rdv]);
        if v > 0.0 {
            combined.push(v)
        }
    }
    let sr = weighted(combined) * 1.4;
    if sr < 0.0 {
        sr
    } else {
        10.43 * (sr / 8.0 + 1.0).ln()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouping_matches_stables_rule() {
        // 100 100 100 200 200: the first run takes the step up into it
        let iv = [100.0, 100.0, 100.0, 200.0, 200.0];
        assert_eq!(
            group_by_interval(5, |k| iv[k]),
            vec![vec![0, 1, 2], vec![3, 4]]
        );
    }

    #[test]
    fn a_stream_rates_above_zero() {
        let notes: String = (0..200)
            .map(|i| {
                format!(
                    "256,192,{},1,{}\n",
                    1000 + i * 125,
                    if i % 3 == 0 { 2 } else { 0 }
                )
            })
            .collect();
        let bm = crate::parse(&format!("osu file format v14\n[General]\nMode: 1\n[Difficulty]\nOverallDifficulty:5\nSliderMultiplier:1.4\n[TimingPoints]\n0,500,4,1,0,100,1,0\n[HitObjects]\n{notes}"));
        let (a, dt) = (stars(&bm, 0), stars(&bm, crate::difficulty::DOUBLE_TIME));
        assert!(a > 1.0 && dt > a, "{a} {dt}");
    }
}
