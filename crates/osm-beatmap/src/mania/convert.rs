//! Notes from a map: a mania map's objects map to columns by x; an osu! map goes through stable's converter, which picks a pattern
//! per object from its timing and position relative to the previous one (stacks, stairs, mirrors, chords of random size, ...),
//! drawing from a xorshift generator seeded by the map's difficulty settings.
use super::{converter_stars, Note, NoteKind, Sound, Stage};
use crate::{slider::beat_length_at_mode, Beatmap, HitObject, Kind, TimingPoint};

// pattern flags
const FORCE_STACK: u32 = 1;
const FORCE_NOT_STACK: u32 = 2;
const KEEP_SINGLE: u32 = 4;
const LOW_PROBABILITY: u32 = 8;
const GATHERED: u32 = 128;
const MIRROR: u32 = 256;
const REVERSE: u32 = 512;
const CYCLE: u32 = 1024;
const STAIR: u32 = 2048;
const REVERSE_STAIR: u32 = 4096;
/// a mania map's own object: no pattern, the column from x
const NATIVE: u32 = 8192;

const FINISH: i32 = 4;
const CLAP: i32 = 8;

/// The xorshift generator stable's converter uses (`FastRandom`).
#[derive(Clone)]
struct XorShift {
    x: u32,
    y: u32,
    z: u32,
    w: u32,
}

impl XorShift {
    fn new(seed: i32) -> Self {
        Self {
            x: seed as u32,
            y: 842502087,
            z: 3579807591,
            w: 273326509,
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
    /// `Next(lo, hi)`: lo .. hi (exclusive)
    fn next(&mut self, lo: usize, hi: usize) -> usize {
        let v = self.step();
        let range = hi as i32 - lo as i32;
        if range < 0 {
            return (lo as i64
                + (2.3283064365386963E-10 * v as f64 * (hi as i64 - lo as i64) as f64) as i64)
                as usize;
        }
        (lo as i32
            + (4.656612873077393E-10 * (0x7FFF_FFFF & v) as i32 as f64 * range as f64) as i32)
            as usize
    }
    /// How many notes a chord gets: 1 + the number of thresholds the draw reaches (thresholds ascending: 2, 3, 4, 5, 6 notes).
    fn chord(&mut self, need2: f32, need3: f32, need4: f32, need5: f32, need6: f32) -> usize {
        let d = self.next_double();
        if d >= need6 as f64 {
            6
        } else if d >= need5 as f64 {
            5
        } else if d >= need4 as f64 {
            4
        } else if d >= need3 as f64 {
            3
        } else if d >= need2 as f64 {
            2
        } else {
            1
        }
    }
}

fn point_at(tps: &[TimingPoint], t: f64) -> Option<&TimingPoint> {
    tps.iter().rev().find(|p| p.time <= t).or(tps.first())
}

/// Notes of `bm` on `stage` (sorted by start, ties in creation order), physical columns from `map` (`Stage::physical_map`).
/// Err: stable's converter throws (a slider with no repeats), failing the load.
pub fn notes(bm: &Beatmap, stage: &Stage, map: &[usize]) -> Result<Vec<Note>, String> {
    let n = stage.columns;
    let d = |k: &str, def: f32| bm.difficulty.get(k).map_or(def, |&v| v as f32);
    let seed = ((d("HPDrainRate", 5.0) + d("CircleSize", 5.0)) as f64).round_ties_even() as i32
        * 20
        + (d("OverallDifficulty", 5.0) as f64 * 41.2) as i32
        + (d("ApproachRate", 5.0) as f64).round_ties_even() as i32;
    let mut f = Factory {
        bm,
        stage,
        map,
        random: XorShift::new(seed),
        prev_pos: (0.0, 0.0),
        prev_time: 0,
        prev_row: vec![false; n],
        prev_notes: vec![],
        density: i32::MAX as f64,
        stair: STAIR,
        stars: converter_stars(bm),
        native: super::is_native(bm),
        out: vec![],
    };
    let order: Vec<usize> = if bm.file_order.len() == bm.hit_objects.len() {
        bm.file_order.clone()
    } else {
        (0..bm.hit_objects.len()).collect()
    };
    for i in order {
        let h = &bm.hit_objects[i];
        match &h.kind {
            Kind::Circle => f.circle(h),
            Kind::Slider { .. } => f.slider(h)?,
            Kind::Spinner { end_time } => f.spinner(h, *end_time),
            Kind::Hold { end_time } => {
                let col = stage.column_at(h.x as f32, false);
                let s = Sound {
                    hitsound: h.hitsound,
                    set: h.sample.normal_set,
                    addition: h.sample.addition_set,
                };
                f.out.push(f.note(
                    col,
                    h,
                    h.time,
                    *end_time,
                    NoteKind::Hold,
                    s,
                    s,
                    h.sample.volume,
                    1,
                ));
                f.record((h.x as f32, h.y as f32), *end_time);
                f.density_update(*end_time);
            }
        }
    }
    let mut out = f.out;
    out.sort_by_key(|n| n.start);
    Ok(out)
}

struct Factory<'a> {
    bm: &'a Beatmap,
    stage: &'a Stage,
    map: &'a [usize],
    random: XorShift,
    prev_pos: (f32, f32),
    prev_time: i32,
    /// the columns the previous object's notes ended in
    prev_row: Vec<bool>,
    /// the last 7 object times, and their average spacing
    prev_notes: Vec<i32>,
    density: f64,
    /// the stair direction a 80-95 ms stream continues in
    stair: u32,
    stars: f64,
    native: bool,
    out: Vec<Note>,
}

impl Factory<'_> {
    fn record(&mut self, pos: (f32, f32), t: i32) {
        (self.prev_time, self.prev_pos) = (t, pos)
    }
    fn density_update(&mut self, t: i32) {
        if self.prev_notes.len() == 7 {
            self.prev_notes.remove(0);
        }
        self.prev_notes.push(t);
        if self.prev_notes.len() >= 2 {
            self.density = (self.prev_notes[self.prev_notes.len() - 1] - self.prev_notes[0]) as f64
                / self.prev_notes.len() as f64
        }
    }
    fn tps(&self) -> &[TimingPoint] {
        &self.bm.timing_points
    }
    fn kiai_at(&self, t: i32) -> Option<bool> {
        point_at(self.tps(), t as f64).map(|p| p.effects & 1 != 0)
    }
    /// a note in logical column `col` (physical from the map)
    #[allow(clippy::too_many_arguments)]
    fn note(
        &self,
        col: usize,
        h: &HitObject,
        start: i32,
        end: i32,
        kind: NoteKind,
        head: Sound,
        tail: Sound,
        volume: i32,
        siblings: i32,
    ) -> Note {
        Note {
            column: self.map[col],
            logical: col,
            start,
            end,
            kind,
            head,
            tail,
            slide: Sound {
                hitsound: h.hitsound,
                set: h.sample.normal_set,
                addition: h.sample.addition_set,
            },
            custom: h.sample.custom_index,
            volume,
            file: h.sample.filename.clone(),
            siblings,
        }
    }
    /// stable spreads an object's volume over its notes: min(v, v·4/3 / notes), v = the object's volume or the timing point's
    fn spread_volume(&self, h: &HitObject, t: i32, count: i32) -> i32 {
        if h.sample.volume != 0 {
            h.sample.volume.min(h.sample.volume * 4 / 3 / count)
        } else {
            point_at(self.tps(), t as f64)
                .map_or(h.sample.volume, |p| p.volume.min(p.volume * 4 / 3 / count))
        }
    }

    fn circle(&mut self, h: &HitObject) {
        let pos = (h.x as f32, h.y as f32);
        if self.native {
            let cols = Row::new(self, h, NATIVE).generate(self);
            self.push_row(h, &cols, NATIVE);
            self.record(pos, h.time);
            return;
        }
        self.density_update(h.time);
        let gap = h.time - self.prev_time;
        let beat = beat_length_at_mode(self.tps(), h.time as f64, false, 0);
        let kind = if gap <= 80 {
            FORCE_NOT_STACK | KEEP_SINGLE
        } else if gap <= 95 {
            FORCE_NOT_STACK | KEEP_SINGLE | self.stair
        } else if gap <= 105 {
            FORCE_NOT_STACK | LOW_PROBABILITY
        } else if gap <= 125 {
            FORCE_NOT_STACK
        } else {
            let dist =
                ((pos.0 - self.prev_pos.0).powi(2) + (pos.1 - self.prev_pos.1).powi(2)).sqrt();
            if gap <= 135 && dist < 20.0 {
                CYCLE | KEEP_SINGLE
            } else if gap <= 150 && dist < 20.0 {
                FORCE_STACK | LOW_PROBABILITY
            } else if dist < 20.0 && self.density >= beat / 2.5 {
                REVERSE | LOW_PROBABILITY
            } else if self.density < beat / 2.5 || self.kiai_at(h.time) == Some(true) {
                0
            } else {
                LOW_PROBABILITY
            }
        };
        let cols = Row::new(self, h, kind).generate(self);
        self.prev_row = vec![false; self.stage.columns];
        for &c in &cols {
            self.prev_row[c] = true;
            if kind & STAIR != 0 && c == self.stage.columns - 1 {
                self.stair = REVERSE_STAIR
            } else if kind & REVERSE_STAIR != 0 && c == self.stage.random_start() {
                self.stair = STAIR
            }
        }
        self.push_row(h, &cols, kind);
        self.record(pos, h.time);
    }

    fn push_row(&mut self, h: &HitObject, cols: &[usize], kind: u32) {
        let count = cols.len() as i32;
        let volume = if kind & NATIVE == 0 && count > 0 {
            self.spread_volume(h, h.time, count)
        } else {
            h.sample.volume
        };
        let s = Sound {
            hitsound: h.hitsound,
            set: h.sample.normal_set,
            addition: h.sample.addition_set,
        };
        for &c in cols {
            let n = self.note(c, h, h.time, h.time, NoteKind::Normal, s, s, volume, count);
            self.out.push(n)
        }
    }

    fn slider(&mut self, h: &HitObject) -> Result<(), String> {
        let Kind::Slider {
            slides,
            length,
            edge_hitsounds,
            edge_sets,
            ..
        } = &h.kind
        else {
            return Ok(());
        };
        if *slides == 0 {
            return Err("mania: a slider with no repeats".into());
        }
        let kind = if self.native {
            NATIVE
        } else if self.kiai_at(h.time) == Some(false) {
            LOW_PROBABILITY
        } else {
            0
        };
        let segments = (*slides).max(1);
        let sm = self
            .bm
            .difficulty
            .get("SliderMultiplier")
            .copied()
            .unwrap_or(1.4);
        let end = (length
            * beat_length_at_mode(self.tps(), h.time as f64, true, 0)
            * segments as f64
            * 0.01
            / sm
            + h.time as f64)
            .floor() as i32;
        let mut s = Slide {
            h,
            kind,
            end,
            delta: (end - h.time) / slides,
            segments,
            edge_hitsounds,
            edge_sets,
            last_row: self.prev_row.clone(),
            notes: vec![],
        };
        s.generate(self);
        let notes = std::mem::take(&mut s.notes);
        if !self.native {
            self.prev_row = vec![false; self.stage.columns];
            if notes.len() > 1 {
                for n in notes.iter().filter(|n| n.end == end) {
                    self.prev_row[n.logical] = true
                }
            } else if let Some(n) = notes.first() {
                self.prev_row[n.logical] = true
            }
        }
        self.out.extend(notes);
        if self.native {
            self.record((h.x as f32, h.y as f32), end);
            return Ok(());
        }
        let step = (end - h.time) / slides;
        let mut t = h.time;
        for _ in 0..=*slides.max(&-1) {
            self.record((h.x as f32, h.y as f32), t);
            self.density_update(t);
            t += step;
        }
        Ok(())
    }

    fn spinner(&mut self, h: &HitObject, end: i32) {
        let n = self.stage.columns;
        let last_count = self.prev_row.iter().filter(|&&b| b).count();
        let mut kind = if self.native { NATIVE } else { FORCE_NOT_STACK };
        if last_count == n {
            kind &= !FORCE_NOT_STACK
        }
        let next = |f: &mut Self, from: usize| {
            let mut c = f.random.next(from, n);
            if kind & FORCE_NOT_STACK != 0 {
                while f.prev_row[c] {
                    c = f.random.next(from, n)
                }
            }
            c
        };
        let finish = h.hitsound & FINISH != 0;
        let (col, e) = if kind & NATIVE != 0 {
            (0, end)
        } else {
            let col = if n == 8 {
                if finish && end - h.time < 1000 {
                    0
                } else {
                    next(self, self.stage.random_start())
                }
            } else {
                next(self, 0)
            };
            (col, if end - h.time < 100 { h.time } else { end })
        };
        let s = Sound {
            hitsound: h.hitsound,
            set: h.sample.normal_set,
            addition: h.sample.addition_set,
        };
        let note = if e == h.time {
            self.note(
                col,
                h,
                h.time,
                h.time,
                NoteKind::Normal,
                s,
                s,
                h.sample.volume,
                1,
            )
        } else {
            self.note(
                col,
                h,
                h.time,
                e,
                NoteKind::Long,
                Sound { hitsound: 1, ..s },
                s,
                h.sample.volume,
                1,
            )
        };
        // stable's spinner hold note is made with the plain Normal sound and no slide sample sets
        self.out.push(Note {
            slide: Sound {
                hitsound: 1,
                set: 0,
                addition: 0,
            },
            ..note
        });
        self.record((256.0, 192.0), end);
        self.density_update(end);
    }
}

/// One circle's notes (`HitCircleManiaRow`): logical columns.
struct Row {
    x: f32,
    kind: u32,
    sound: i32,
    last_row: Vec<bool>,
    last_count: usize,
    last_column: i32,
    cols: Vec<usize>,
}

impl Row {
    fn new(f: &Factory, h: &HitObject, kind: u32) -> Self {
        let last_count = f.prev_row.iter().filter(|&&b| b).count();
        let last_column = f.prev_row.iter().rposition(|&b| b).map_or(0, |i| i as i32);
        Self {
            x: h.x as f32,
            kind,
            sound: h.hitsound,
            last_row: f.prev_row.clone(),
            last_count,
            last_column,
            cols: vec![],
        }
    }

    fn generate(mut self, f: &mut Factory) -> Vec<usize> {
        let (n, rs) = (f.stage.columns, f.stage.random_start());
        if self.kind & KEEP_SINGLE == 0 {
            if self.sound & FINISH != 0 && n != 8 {
                self.kind |= MIRROR
            } else if self.sound & CLAP != 0 {
                self.kind |= GATHERED
            }
        }
        if self.kind & NATIVE != 0 || n == 1 {
            self.cols.push(f.stage.column_at(self.x, false));
            return self.cols;
        }
        if self.kind & REVERSE != 0 && self.last_count > 0 {
            for i in rs..self.last_row.len() {
                if self.last_row[i] {
                    self.cols.push(n - i - 1 + rs)
                }
            }
            return self.cols;
        }
        let lc = self.last_column;
        if self.kind & CYCLE != 0
            && self.last_count == 1
            && (n != 8 || lc != 0)
            && (n % 2 == 0 || lc != (n / 2) as i32)
        {
            self.cols.push((n as i32 - lc - 1 + rs as i32) as usize);
            return self.cols;
        }
        if self.kind & FORCE_STACK != 0 && self.last_count > 0 {
            for j in rs..self.last_row.len() {
                if self.last_row[j] {
                    self.cols.push(j)
                }
            }
            return self.cols;
        }
        if self.kind & (STAIR | REVERSE_STAIR) != 0 && self.last_count == 1 {
            let mut c = lc;
            if self.kind & STAIR != 0 {
                c += 1;
                if c == n as i32 {
                    c = rs as i32
                }
            } else {
                c -= 1;
                if c == rs as i32 - 1 {
                    c = n as i32 - 1
                }
            }
            self.cols.push(c as usize);
            return self.cols;
        }
        if self.kind & KEEP_SINGLE != 0 {
            self.random_notes(f, 1);
            return self.cols;
        }
        let s = f.stars;
        let lp = self.kind & LOW_PROBABILITY != 0;
        if self.kind & MIRROR != 0 {
            if s > 6.5 {
                self.mirror_chord(f, 0.88, 0.88, 0.62)
            } else if s > 4.0 {
                self.mirror_chord(f, 0.88, 1.0, 0.83)
            } else {
                self.mirror_chord(f, 0.88, 1.0, 1.0)
            }
        } else if s > 6.5 {
            if lp {
                self.chord(f, 1.0, 1.0, 0.58, 0.22)
            } else {
                self.chord(f, 1.0, 1.0, 0.38, 0.0)
            }
        } else if s > 4.0 {
            if lp {
                self.chord(f, 1.0, 1.0, 0.92, 0.65)
            } else {
                self.chord(f, 1.0, 1.0, 0.85, 0.48)
            }
        } else if s > 2.0 {
            if lp {
                self.chord(f, 1.0, 1.0, 1.0, 0.82)
            } else {
                self.chord(f, 1.0, 1.0, 1.0, 0.55)
            }
        } else {
            self.chord(f, 1.0, 1.0, 1.0, 1.0)
        }
        // 8K: a finish / clap also hits the scratch column
        if rs > 0 && self.sound & (FINISH | CLAP) != 0 {
            self.cols.push(0)
        }
        self.cols
    }

    fn chord(
        &mut self,
        f: &mut Factory,
        mut need5: f32,
        mut need4: f32,
        mut need3: f32,
        mut need2: f32,
    ) {
        match f.stage.columns {
            2 => (need5, need4, need3, need2) = (1.0, 1.0, 1.0, 1.0),
            3 => (need5, need4, need3, need2) = (1.0, 1.0, 1.0, need2.max(0.9)),
            4 => (need5, need4, need3, need2) = (1.0, 1.0, need3.max(0.96), need2.max(0.77)),
            5 => (need5, need4, need3) = (1.0, need4.max(0.97), need3.max(0.85)),
            _ => {}
        }
        if self.sound & CLAP != 0 {
            need2 = 0.0
        }
        let count = f.random.chord(need2, need3, need4, need5, 1.0);
        self.random_notes(f, count);
    }

    fn mirror_chord(&mut self, f: &mut Factory, mut centre: f32, mut need3: f32, mut need2: f32) {
        if self.kind & FORCE_NOT_STACK != 0 {
            return self.chord(f, need3, (need2 + need3) / 2.0, need2, need2 / 2.0);
        }
        let n = f.stage.columns;
        match n {
            2 => (need2, need3, centre) = (1.0, 1.0, 1.0),
            3 => (need2, need3, centre) = (1.0, 1.0, centre.max(0.97)),
            4 => (need2, need3, centre) = ((need2 * 2.0).max(0.8), 1.0, 1.0),
            5 => (need3, centre) = (1.0, centre.max(0.97)),
            6 => (need2, need3, centre) = ((need2 * 2.0).max(0.5), (need3 * 2.0).max(0.85), 1.0),
            _ => {}
        }
        let mut add_centre = f.random.next_double() > centre as f64;
        let d = f.random.next_double();
        if d >= need3 as f64 {
            self.mirror_notes(f, 3);
            add_centre = false
        } else if d >= need2 as f64 {
            self.mirror_notes(f, 2)
        } else {
            self.mirror_notes(f, 1)
        }
        if add_centre && !n.is_multiple_of(2) {
            self.cols.push(n / 2)
        }
    }

    fn random_notes(&mut self, f: &mut Factory, mut count: usize) {
        let (n, rs) = (f.stage.columns, f.stage.random_start());
        let not_stack = self.kind & FORCE_NOT_STACK != 0;
        if not_stack {
            let free =
                n as i32 - rs as i32 - self.last_row[..n].iter().filter(|&&b| b).count() as i32;
            if count as i32 > free {
                count = free.max(0) as usize
            }
        }
        let mut c = f.stage.column_at(self.x, true);
        let mut used = vec![false; n];
        while count > 0 {
            while used[c] || (self.last_row[c] && not_stack) {
                if self.kind & GATHERED != 0 {
                    c += 1;
                    if c == n {
                        c = rs
                    }
                } else {
                    c = f.random.next(rs, n)
                }
            }
            self.cols.push(c);
            used[c] = true;
            count -= 1;
        }
    }

    fn mirror_notes(&mut self, f: &mut Factory, count: usize) {
        let (n, rs) = (f.stage.columns, f.stage.random_start());
        let mut used = vec![false; n];
        let upper = if n % 2 == 0 { n / 2 } else { (n - 1) / 2 };
        let mut c = f.random.next(rs, upper);
        for _ in 0..count {
            while used[c] {
                c = f.random.next(rs, upper)
            }
            used[c] = true;
            used[n - c - 1 + rs] = true;
            self.cols.push(c);
            self.cols.push(n - c - 1 + rs);
        }
    }
}

/// One slider's notes (`SliderMania`).
struct Slide<'a> {
    h: &'a HitObject,
    kind: u32,
    end: i32,
    delta: i32,
    segments: i32,
    edge_hitsounds: &'a [i32],
    edge_sets: &'a [(i32, i32)],
    last_row: Vec<bool>,
    notes: Vec<Note>,
}

impl Slide<'_> {
    fn last_count(&self) -> usize {
        self.last_row.iter().filter(|&&b| b).count()
    }
    fn edge(&self, t: i32) -> usize {
        if self.delta != 0 {
            ((t - self.h.time) / self.delta) as usize
        } else {
            0
        }
    }
    fn sound_at(&self, t: i32) -> i32 {
        if self.edge_hitsounds.is_empty() {
            return self.h.hitsound;
        }
        let i = self.edge(t);
        *self
            .edge_hitsounds
            .get(i)
            .unwrap_or(self.edge_hitsounds.last().unwrap())
    }
    fn sets_at(&self, t: i32) -> (i32, i32) {
        if self.edge_hitsounds.is_empty() || self.kind & NATIVE != 0 || self.edge_sets.is_empty() {
            return (self.h.sample.normal_set, self.h.sample.addition_set);
        }
        let i = self.edge(t);
        *self
            .edge_sets
            .get(i)
            .unwrap_or(self.edge_sets.last().unwrap())
    }

    fn add(
        &mut self,
        f: &Factory,
        col: usize,
        start: i32,
        end: i32,
        siblings: i32,
        simultaneous: i32,
    ) {
        let simultaneous = if simultaneous == 0 {
            siblings
        } else {
            simultaneous
        };
        let volume = if self.kind & NATIVE == 0 {
            f.spread_volume(self.h, self.h.time, simultaneous)
        } else {
            self.h.sample.volume
        };
        let at = |t: i32| {
            let (set, addition) = self.sets_at(t);
            Sound {
                hitsound: self.sound_at(t),
                set,
                addition,
            }
        };
        let note = if start == end {
            f.note(
                col,
                self.h,
                start,
                start,
                NoteKind::Normal,
                at(start),
                at(start),
                volume,
                siblings,
            )
        } else {
            f.note(
                col,
                self.h,
                start,
                end,
                NoteKind::Long,
                at(start),
                at(end),
                volume,
                siblings,
            )
        };
        self.notes.push(note);
    }

    fn generate(&mut self, f: &mut Factory) {
        let (n, rs) = (f.stage.columns, f.stage.random_start());
        let (start, end, dt, segs) = (self.h.time, self.end, self.delta, self.segments);
        let column = f.stage.column_at(self.h.x as f32, false);
        let s = f.stars;
        let lp = self.kind & LOW_PROBABILITY != 0;
        if self.kind & NATIVE != 0 || n == 1 {
            self.add(f, column, start, end, 1, 0)
        } else if segs > 1 {
            if dt <= 90 {
                return self.random_notes(f, 1, start, end - start);
            }
            if dt <= 120 {
                self.kind |= FORCE_NOT_STACK;
                return self.normal(f, start, dt, segs);
            }
            if dt <= 160 {
                return self.stair(f, start, dt, segs);
            }
            if dt <= 200 && s > 3.0 {
                return self.multi_normal(f, start, dt, segs);
            }
            let len = end - start;
            if len >= 4000 {
                self.chord(f, start, len, 1.0, 1.0, 0.77)
            } else if dt > 400 && segs < n as i32 - 1 - rs as i32 {
                self.tiles(f, segs, start, dt)
            } else {
                self.long_and_normal(f, start, dt, segs)
            }
        } else if dt <= 110 {
            if self.last_count() < n {
                self.kind |= FORCE_NOT_STACK
            } else {
                self.kind &= !FORCE_NOT_STACK
            }
            self.normal(f, start, dt, (dt >= 80) as i32)
        } else if s > 6.5 {
            if lp {
                self.chord(f, start, end - start, 1.0, 0.7, 0.22)
            } else {
                self.chord(f, start, end - start, 0.97, 0.64, 0.15)
            }
        } else if s > 4.0 {
            if lp {
                self.chord(f, start, end - start, 1.0, 0.92, 0.57)
            } else {
                self.chord(f, start, end - start, 1.0, 0.82, 0.44)
            }
        } else if s > 2.5 {
            if lp {
                self.chord(f, start, end - start, 1.0, 1.0, 0.7)
            } else {
                self.chord(f, start, end - start, 1.0, 0.92, 0.63)
            }
        } else if lp {
            self.chord(f, start, end - start, 1.0, 1.0, 0.83)
        } else {
            self.chord(f, start, end - start, 1.0, 1.0, 0.73)
        }
    }

    fn chord(
        &mut self,
        f: &mut Factory,
        start: i32,
        dur: i32,
        mut need4: f32,
        mut need3: f32,
        mut need2: f32,
    ) {
        match f.stage.columns {
            2 => (need4, need3, need2) = (1.0, 1.0, 1.0),
            3 => (need4, need3, need2) = (1.0, 1.0, need2.max(0.9)),
            4 => (need4, need3, need2) = (1.0, need3.max(0.96), need2.max(0.7)),
            5 => (need4, need3, need2) = (need4.max(0.97), need3.max(0.9), need2.max(0.66)),
            _ => {}
        }
        if self.kind & LOW_PROBABILITY == 0
            && (self.h.hitsound & (FINISH | CLAP) != 0
                || self.sound_at(start) & (FINISH | CLAP) != 0)
        {
            need2 = 0.0
        }
        let count = f.random.chord(need2, need3, need4, 1.0, 1.0);
        self.random_notes(f, count, start, dur)
    }

    fn tiles(&mut self, f: &mut Factory, count: i32, start: i32, dt: i32) {
        let (n, rs) = (f.stage.columns, f.stage.random_start());
        let end = start + dt * count;
        let mut t = start;
        let mut left = (count as usize).min(n);
        let mut used = vec![false; n];
        let mut c = f.stage.column_at(self.h.x as f32, true);
        if self.kind & FORCE_NOT_STACK != 0 && self.last_count() < n {
            while self.last_row[c] {
                c = f.random.next(rs, n)
            }
        }
        while left > 0 {
            while used[c] {
                c = f.random.next(rs, n)
            }
            self.add(f, c, t, end, count, 0);
            used[c] = true;
            t += dt;
            left -= 1;
        }
    }

    fn random_notes(&mut self, f: &mut Factory, count: usize, start: i32, dur: i32) {
        let (n, rs) = (f.stage.columns, f.stage.random_start());
        let free = n as i32 - rs as i32 - self.last_count() as i32;
        let mut used = vec![false; n];
        let mut c = f.random.next(rs, n);
        if free >= count as i32 {
            for _ in 0..count {
                while used[c] || self.last_row[c] {
                    c = f.random.next(rs, n)
                }
                self.add(f, c, start, start + dur, count as i32, 0);
                used[c] = true;
            }
            return;
        }
        let mut rest = count as i32;
        for _ in 0..free.max(0) {
            while used[c] || self.last_row[c] {
                c = f.random.next(rs, n)
            }
            self.add(f, c, start, start + dur, count as i32, 0);
            used[c] = true;
            rest -= 1;
        }
        for _ in 0..rest.max(0) {
            while used[c] {
                c = f.random.next(rs, n)
            }
            self.add(f, c, start, start + dur, count as i32, 0);
            used[c] = true;
        }
    }

    fn stair(&mut self, f: &mut Factory, mut t: i32, dt: i32, mut repeats: i32) {
        let (n, rs) = (f.stage.columns, f.stage.random_start());
        let mut c = f.stage.column_at(self.h.x as f32, true);
        let mut up = f.random.next_double() > 0.5;
        while repeats >= 0 {
            repeats -= 1;
            self.add(f, c, t, t, 1, 0);
            t += dt;
            if up {
                if c >= n - 1 {
                    up = false;
                    c -= 1
                } else {
                    c += 1
                }
            } else if c <= rs {
                up = true;
                c += 1
            } else {
                c -= 1
            }
        }
    }

    fn normal(&mut self, f: &mut Factory, mut t: i32, dt: i32, mut repeats: i32) {
        let (n, rs) = (f.stage.columns, f.stage.random_start());
        let mut c = f.stage.column_at(self.h.x as f32, true);
        if self.kind & FORCE_NOT_STACK != 0 && self.last_count() < n {
            while self.last_row[c] {
                c = f.random.next(rs, n)
            }
        }
        let mut prev = c;
        while repeats >= 0 {
            self.add(f, c, t, t, 1, 0);
            while c == prev {
                c = f.random.next(rs, n)
            }
            prev = c;
            t += dt;
            repeats -= 1;
        }
    }

    fn multi_normal(&mut self, f: &mut Factory, mut t: i32, dt: i32, mut repeats: i32) {
        let (n, rs) = (f.stage.columns as i32, f.stage.random_start() as i32);
        let wrap = (4..=8).contains(&n) as i32;
        let gap = f.random.next(1, (n - wrap) as usize) as i32;
        let mut c = f.stage.column_at(self.h.x as f32, true) as i32;
        while repeats >= 0 {
            self.add(f, c as usize, t, t, 2, 0);
            c += gap;
            if c >= n - rs {
                c = c - n - rs + wrap
            }
            c += rs;
            if n > 2 {
                self.add(f, c as usize, t, t, 2, 0)
            }
            c = f.random.next(rs as usize, n as usize) as i32;
            t += dt;
            repeats -= 1;
        }
    }

    fn long_and_normal(&mut self, f: &mut Factory, mut t: i32, dt: i32, mut repeats: i32) {
        let (n, rs) = (f.stage.columns, f.stage.random_start());
        let mut c = f.stage.column_at(self.h.x as f32, true);
        if self.kind & FORCE_NOT_STACK != 0 && self.last_count() < n {
            while self.last_row[c] {
                c = f.random.next(rs, n)
            }
        }
        self.add(f, c, t, self.end, 1, 0);
        let mut used = vec![false; n];
        let mut other = f.random.next(rs, n);
        let s = f.stars;
        let extra = if s > 6.5 {
            f.random.chord(0.37, 1.0, 1.0, 1.0, 1.0)
        } else if s > 4.0 {
            f.random
                .chord(if n < 6 { 0.88 } else { 0.55 }, 1.0, 1.0, 1.0, 1.0)
        } else if s > 2.5 {
            f.random
                .chord(if n < 6 { 1.0 } else { 0.76 }, 1.0, 1.0, 1.0, 1.0)
        } else {
            0
        };
        let extra = extra.min(n - 1);
        let plain_head = self.sound_at(t) <= 1;
        let start = self.h.time;
        while repeats >= 0 {
            if !plain_head || t != start {
                for _ in 0..extra {
                    while used[other] || other == c {
                        other = f.random.next(rs, n)
                    }
                    let simultaneous =
                        extra as i32 + (repeats == self.segments || repeats == 0) as i32;
                    self.add(f, other, t, t, extra as i32 + 1, simultaneous);
                    used[other] = true;
                }
            }
            t += dt;
            used = vec![false; n];
            repeats -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mania::{keys, SpecialStyle};

    #[test]
    fn xorshift_matches_stable() {
        // FastRandom(1337): first NextUInt = w ^ (w >> 19) ^ (t ^ (t >> 8)) with t = 1337 ^ (1337 << 11)
        let mut r = XorShift::new(1337);
        let t = 1337u32 ^ (1337u32 << 11);
        assert_eq!(r.step(), 273326509 ^ (273326509 >> 19) ^ (t ^ (t >> 8)));
        let mut r = XorShift::new(5);
        for _ in 0..1000 {
            let v = r.next(1, 7);
            assert!((1..7).contains(&v))
        }
    }

    fn convert(objs: &str) -> Vec<Note> {
        let bm = crate::parse(&format!("osu file format v14\n[Difficulty]\nHPDrainRate:5\nCircleSize:4\nOverallDifficulty:7\nApproachRate:8\nSliderMultiplier:1.4\n[TimingPoints]\n0,500,4,2,0,80,1,0\n[HitObjects]\n{objs}"));
        let stage = Stage::new(keys(&bm, 0), false, SpecialStyle::None);
        notes(&bm, &stage, &stage.physical_map(0, 0)).unwrap()
    }

    #[test]
    fn native_columns_and_holds() {
        let bm = crate::parse("osu file format v14\n[General]\nMode: 3\n[Difficulty]\nCircleSize:4\n[TimingPoints]\n0,500,4,2,0,80,1,0\n[HitObjects]\n64,192,1000,1,0,0:0:0:0:\n448,192,1000,1,2,0:0:0:0:\n192,192,1500,128,0,2500:1:2:0:40:\n");
        let stage = Stage::new(4, false, SpecialStyle::None);
        let n = notes(&bm, &stage, &stage.physical_map(0, 0)).unwrap();
        assert_eq!(
            n.iter()
                .map(|n| (n.column, n.start, n.end, n.kind))
                .collect::<Vec<_>>(),
            vec![
                (0, 1000, 1000, NoteKind::Normal),
                (3, 1000, 1000, NoteKind::Normal),
                (1, 1500, 2500, NoteKind::Hold)
            ]
        );
        assert_eq!((n[2].head.set, n[2].head.addition, n[2].volume), (1, 2, 40));
        let mirrored = notes(
            &bm,
            &stage,
            &stage.physical_map(crate::mania::mods::MIRROR, 0),
        )
        .unwrap();
        assert_eq!(mirrored[0].column, 3);
    }

    #[test]
    fn converts_are_deterministic_and_in_range() {
        let objs: String = (0..200)
            .map(|i| {
                format!(
                    "{},{},{},{},{}\n",
                    (i * 97) % 512,
                    (i * 31) % 384,
                    1000 + i * 150,
                    if i % 7 == 0 { 2 } else { 1 },
                    (i % 3) * 4
                )
                .replace(
                    &format!(",{},{}\n", 2, (i % 3) * 4),
                    &format!(",2,{},L|300:200,{},120\n", (i % 3) * 4, 1 + i % 3),
                )
            })
            .collect();
        let a = convert(&objs);
        assert_eq!(a, convert(&objs));
        assert!(a.iter().all(|n| n.column < 7 && n.end >= n.start));
        assert!(a.windows(2).all(|w| w[0].start <= w[1].start));
        // two notes of one chord never share a column
        for (i, x) in a.iter().enumerate() {
            assert!(
                !a[i + 1..]
                    .iter()
                    .any(|y| y.start == x.start && y.column == x.column && y.end == x.end),
                "{x:?}"
            )
        }
    }

    #[test]
    fn close_circles_stack_or_stream() {
        // 100 ms apart, 0 distance: never the same column as the previous note (force not stack + low probability)
        let objs: String = (0..20)
            .map(|i| format!("256,192,{},1,0\n", 1000 + i * 100))
            .collect();
        let a = convert(&objs);
        assert!(a
            .windows(2)
            .all(|w| w[0].start != w[1].start || w[0].column != w[1].column));
        // a slider with no repeats fails the load
        let bm = crate::parse("osu file format v14\n[TimingPoints]\n0,500,4,2,0,80,1,0\n[HitObjects]\n0,0,0,2,0,L|100:0,0,100\n");
        let stage = Stage::new(7, false, SpecialStyle::None);
        assert!(notes(&bm, &stage, &stage.physical_map(0, 0)).is_err());
    }
}
