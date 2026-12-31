//! The editor's Timing mode (stable's in-game timing panel): BPM and offset of the timing section in effect (with Shift ×5 / ×5 ms,
//! Ctrl ¼ / 1 ms), "move already placed notes" with them, slider velocity and tick rate, the tap-to-time window with its BPM fit, the
//! metronome (sounds on the beats while playing, a ball swinging over a slider-length bar), and BPM / SV markers on the timeline.
use super::*;
use crate::widgets::Checkbox;

/// Rows of the panel: BPM, offset, slider velocity, tick rate (their y; buttons at x 270 and 382, the value centred at 324).
const ROWS: [f32; 4] = [120.0, 186.0, 276.0, 306.0];

/// Stable's tap fit: from the taps (song ms), drop the outliers and find the BPM (rounded more finely the more taps there are) and the
/// offset that fits them best. Returns (beat length, offset of the best fit, offset from the last tap), or None while under 8 taps.
pub(crate) fn tap_fit(taps: &mut Vec<i32>) -> Option<(f64, f64, f64)> {
    if taps.len() < 8 {
        return None;
    }
    loop {
        if taps.len() < 2 {
            return None;
        }
        let n = taps.len();
        let avg = (taps[n - 1] - taps[1]) as f32 as f64 / (n as f32 - 2.0) as f64;
        // a gap over 1.4 beats: that tap (and the next) go, the later ones move back by the gap
        if let Some(k) = (0..n - 1).find(|&k| ((taps[k + 1] - taps[k]).abs() as f64) > avg * 1.4) {
            let mut gap = taps[k + 1] - taps[k];
            taps.remove(k + 1);
            if k < taps.len() - 1 {
                gap = taps[k + 1] - taps[k];
                taps.remove(k + 1);
            }
            for t in &mut taps[k + 1..] {
                *t -= gap
            }
            continue;
        }
        let mut spread = 0.0;
        for i in 1..n - 1 {
            spread += (taps[i + 1] as f64 - (taps[i] as f64 + avg)).abs() * (1.0 + i as f64 / 64.0)
        }
        spread /= (n as f32 - 1.0) as f64;
        let hi = ((taps[n - 1] - taps[1]) as f64 + spread) / (n as f32 - 2.0) as f64;
        let mut lo = ((taps[n - 1] - taps[1]) as f64 - spread) / (n as f32 - 2.0) as f64;
        let (mut bpm, mut best) = (0.0f64, 10000.0f64);
        let digits = if n >= 64 {
            2
        } else if n >= 32 {
            1
        } else {
            0
        };
        let step = if n >= 64 {
            0.05
        } else if n < 32 {
            0.1
        } else {
            0.5
        };
        while lo < hi {
            let p = 10f64.powi(digits);
            let cand = (60000.0 / lo * p).round_ties_even() / p;
            // (stable measures the next candidates against the previous pick: kept)
            if (60000.0 / cand - avg).abs() < best {
                best = (60000.0 / bpm - avg).abs();
                bpm = cand
            }
            lo += step;
        }
        let bl = 60000.0 / bpm;
        let (mut offset, mut worst_best) = (-1.0, 1000.0);
        let mut bad = None;
        for i in 0..n - 1 {
            let o = taps[i] as f64 - bl * i as f64;
            let (mut sum, mut worst, mut count) = (0.0, 0.0f64, 0);
            for j in 1..n - 1 {
                if i != j {
                    count += 1;
                    let d = o + bl * j as f64 - taps[j] as f64;
                    sum += d;
                    worst = worst.max(d.abs())
                }
            }
            if sum.abs() / count as f64 > 200.0 {
                bad = Some(i);
                break;
            }
            if worst < worst_best {
                (worst_best, offset) = (worst, o)
            }
        }
        match bad {
            Some(0) => {
                taps.remove(0);
                let a = avg.round() as i32;
                for t in taps.iter_mut() {
                    *t -= a
                }
            }
            Some(i) => {
                let i = i - 1;
                let mut gap = taps[i + 1] - taps[i];
                taps.remove(i + 1);
                if i < taps.len() - 1 {
                    gap = taps[i + 1] - taps[i];
                    taps.remove(i + 1);
                }
                for t in &mut taps[i + 1..] {
                    *t -= gap
                }
            }
            None => {
                return Some((
                    bl,
                    offset,
                    taps[taps.len() - 1] as f64 - (taps.len() - 1) as f64 * bl,
                ))
            }
        }
    }
}

/// The timing panel's state.
pub(crate) struct TimingPanel {
    pub move_notes: Checkbox,
    boxes: (Option<Sp>, Option<Sp>),
    window_bg: Option<Sp>,
    selector: Option<Sp>,
    left: Option<Sp>,
    right: Option<Sp>,
    manual: Option<Sp>,
    metro_bg: Option<Sp>,
    beat_light: Option<Sp>,
    timing_info: Option<Sp>,
    pub(super) caps: Option<(Sp, Sp, Sp)>,
    /// a BPM / offset change waiting for the mouse button's release: (timing point index, beat length and offset before it)
    pending: Option<(usize, f64, f64, bool, bool)>,
    /// a slider velocity (true) or tick rate change waiting for it
    slider_pending: Option<bool>,
    taps: Vec<i32>,
    /// the Timing menu's "Metronome Clicks"
    pub metronome: bool,
    last_beat: i64,
    last2x: i64,
    last3x: i64,
    disable_count: i32,
    /// the timeline was zoomed out for this mode (×0.4 on entering, undone on leaving)
    zoomed: bool,
}

impl TimingPanel {
    pub(crate) fn new(skin: &SkinLookup, loc: &dyn Fn(&str) -> String) -> Self {
        let b = |n: &str| sp(skin, n, true);
        Self {
            move_notes: Checkbox::new(
                (145.0, 216.0),
                loc("EditorModeTiming_MoveAlreadyPlacedNotes"),
                true,
            ),
            boxes: Checkbox::boxes(skin),
            window_bg: b("editor-timing-window-bg"),
            selector: b("editor-beat-selector-back"),
            left: b("editor-beat-selector-buttonleft"),
            right: b("editor-beat-selector-buttonright"),
            manual: b("editor-timing-manual"),
            metro_bg: b("editor-metronome-bg"),
            beat_light: b("editor-metronome-beat-lighting"),
            timing_info: sp(skin, "editor-timeline-timinginfo", false),
            caps: crate::dialog::button_caps(skin),
            pending: None,
            slider_pending: None,
            taps: vec![],
            metronome: true,
            last_beat: 0,
            last2x: 0,
            last3x: 0,
            disable_count: 0,
            zoomed: false,
        }
    }
}

impl Editor {
    /// Stable's active timing point: the last uninherited one before now + 5 ms, else the first point of any kind.
    pub(super) fn active_index(&self) -> Option<usize> {
        if self.tps().is_empty() {
            return None;
        }
        let t = self.time as i32 as f64 + 5.0;
        Some(
            self.tps()
                .iter()
                .rposition(|p| p.uninherited && p.time < t)
                .unwrap_or(0),
        )
    }

    /// Stable's active control point of any kind (index), the first one before any.
    pub(super) fn active_any_index(&self) -> Option<usize> {
        if self.tps().is_empty() {
            return None;
        }
        let t = self.time as i32 as f64 + 5.0;
        Some(self.tps().iter().rposition(|p| p.time < t).unwrap_or(0))
    }

    pub(super) fn syncing(&self) -> bool {
        self.active_index()
            .is_some_and(|i| self.tps()[i].beat_length > 0.0)
    }

    pub(super) fn enter_timing(&mut self) {
        self.select_none();
        if !self.timing.zoomed {
            self.zoom *= 0.4;
            self.timing.zoomed = true
        }
    }

    pub(super) fn leave_timing(&mut self) {
        self.apply_timing_changes(true);
        if self.timing.zoomed {
            self.zoom /= 0.4;
            self.timing.zoomed = false
        }
    }

    /// stable's mode change: refused without timing points; leaving / entering timing adjusts the timeline zoom.
    pub(super) fn change_mode(&mut self, m: Mode) {
        if self.tps().is_empty() && m != Mode::Timing {
            return self.say("Please time the song first!  This is imperative to creating a good beatmap.  Read the guide on the site if you don't understand timing, or ask in the Beatmap Help forum.");
        }
        if m == self.mode {
            return;
        }
        if self.mode == Mode::Timing {
            self.leave_timing()
        }
        if self.mode == Mode::Compose {
            self.finish_placement();
            self.select_none()
        }
        self.mode = m;
        self.mode_changed = self.clock;
        if m == Mode::Timing {
            self.enter_timing()
        }
    }

    /// The BPM / offset change once the mouse button is up: notes in the section move with it ("move already placed notes"), the
    /// slider velocity / tick rate change rebuilds the sliders.
    pub(super) fn apply_timing_changes(&mut self, force: bool) {
        if !force && self.mouse_held {
            return;
        }
        if let Some((_, bl0, off0, bpm, off)) = self.timing.pending.take() {
            if self.timing.move_notes.on {
                if off {
                    self.move_section(off0)
                }
                if bpm {
                    self.stretch_section(bl0, off0)
                }
            }
            self.rebuild();
        }
        if let Some(velocity) = self.timing.slider_pending.take() {
            if velocity {
                self.relength_sliders()
            }
            self.rebuild()
        }
    }

    /// The notes of the active timing section, taken from its old offset on, up to the next timing point.
    fn section_notes(&self, from: f64) -> Vec<usize> {
        let Some(k) = self.active_index() else {
            return vec![];
        };
        let next = self
            .tps()
            .iter()
            .skip(k + 1)
            .find(|q| q.uninherited)
            .map_or(self.audio_len, |q| q.time);
        (0..self.objs.len())
            .filter(|&i| (self.objs[i].h.time as f64) < next && self.objs[i].h.time as f64 >= from)
            .collect()
    }

    /// The active section's offset was `off0`: its notes move along.
    fn move_section(&mut self, off0: f64) {
        let Some(p) = self.active_point() else { return };
        let diff = (p.time - off0) as i32;
        for i in self.section_notes(off0) {
            self.shift_time(i, diff)
        }
    }

    /// The active section's beat length was `bl0`: its notes stay on their beats.
    fn stretch_section(&mut self, bl0: f64, off0: f64) {
        let Some(p) = self.active_point().cloned().filter(|_| bl0 != 0.0) else {
            return;
        };
        for i in self.section_notes(off0) {
            let t = self.objs[i].h.time;
            self.shift_time(
                i,
                ((t as f64 - p.time) * (p.beat_length / bl0) + p.time) as i32 - t,
            )
        }
    }

    /// Timing Setup's "Scale objects to new timing": the notes follow the active section's offset and (when the panel moves notes at
    /// all) its BPM.
    pub(super) fn scale_section(&mut self, bl0: f64, off0: f64) {
        self.move_section(off0);
        if self.timing.move_notes.on {
            self.stretch_section(bl0, off0)
        }
    }

    /// The sliders from the active timing point to the control point after it get a new length, snapped to the beat snap divisor.
    pub(super) fn relength_sliders(&mut self) {
        let Some(a) = self.active_index() else { return };
        let (from, to) = (
            self.tps()[a].time as i32,
            self.tps().get(a + 1).map_or(self.audio_len, |p| p.time) as i32,
        );
        for k in 0..self.objs.len() {
            if self.objs[k].h.time < from || self.end_time(k) > to {
                continue;
            }
            if let Kind::Slider { length, .. } = &mut self.objs[k].h.kind {
                *length = 0.0;
                self.update_slider(k, None)
            }
        }
    }

    fn timing_change_start(&mut self) {
        if self.timing.pending.is_none() {
            if let Some(k) = self.active_index().filter(|_| self.syncing()) {
                self.checkpoint();
                let p = &self.tps()[k];
                self.timing.pending = Some((k, p.beat_length, p.time, false, false));
            }
        }
    }

    fn bpm_step(&mut self, up: bool, i: &In) {
        self.timing_change_start();
        let Some((k, _, _, bpm, _)) = self.timing.pending.as_mut() else {
            return;
        };
        *bpm = true;
        let k = *k;
        let d = if i.shift {
            5.0
        } else if i.ctrl {
            0.25
        } else {
            1.0
        };
        let p = &mut self.bm.timing_points[k];
        p.beat_length = 60000.0 / (60000.0 / p.beat_length + if up { d } else { -d });
    }

    fn offset_step(&mut self, up: bool, i: &In) {
        self.timing_change_start();
        let Some((k, _, _, _, off)) = self.timing.pending.as_mut() else {
            return;
        };
        *off = true;
        let k = *k;
        let d = if i.shift {
            10.0
        } else if i.ctrl {
            1.0
        } else {
            2.0
        };
        self.bm.timing_points[k].time += if up { d } else { -d };
        self.sort_timing();
    }

    fn sort_timing(&mut self) {
        // (the pending change follows its point)
        let key = self
            .timing
            .pending
            .map(|p| self.bm.timing_points[p.0].clone());
        self.bm.timing_points.sort_by(|a, b| {
            a.time
                .total_cmp(&b.time)
                .then(b.uninherited.cmp(&a.uninherited))
        });
        if let (Some(p), Some(k)) = (self.timing.pending.as_mut(), key) {
            if let Some(n) = self.bm.timing_points.iter().position(|q| *q == k) {
                p.0 = n
            }
        }
    }

    /// Slider velocity: ±0.1 (Ctrl ±0.01) within 0.4 .. 3.6; tick rate: whole steps 1 .. 4.
    fn slider_step(&mut self, velocity: bool, up: bool, i: &In) {
        let (sm, tr) = (
            self.bm
                .difficulty
                .get("SliderMultiplier")
                .copied()
                .unwrap_or(1.4),
            self.bm
                .difficulty
                .get("SliderTickRate")
                .copied()
                .unwrap_or(1.0),
        );
        if velocity {
            let d = if i.ctrl { 0.01 } else { 0.1 };
            let v = if up {
                (sm + d).min(3.5999999046325684)
            } else {
                (sm - d).max(0.4000000059604645)
            };
            self.checkpoint();
            self.bm.difficulty.insert("SliderMultiplier".into(), v);
        } else {
            if (up && tr >= 4.0) || (!up && tr <= 1.0) {
                return;
            }
            self.checkpoint();
            self.bm.difficulty.insert(
                "SliderTickRate".into(),
                tr.trunc() + if up { 1.0 } else { -1.0 },
            );
        }
        self.timing.slider_pending = Some(velocity);
    }

    /// A tap (T, or the button): the music starts from the top if it isn't playing; from 8 taps on the active timing point takes the
    /// fitted BPM and an offset moved halfway towards the fit (or the fit, at offset 0), and the music jumps to the last tap.
    pub(super) fn tap(&mut self, out: &mut Out) {
        if !self.playing {
            self.playing = true;
            out.play = Some(true);
            out.seek = Some(0.0)
        }
        self.timing.disable_count = 3;
        let t = self.time as i32;
        let taps = &mut self.timing.taps;
        if taps.last() == Some(&t) {
            return;
        }
        if taps.last().is_some_and(|&l| l > t) {
            taps.clear()
        }
        if taps.len() == 1 && t - taps[0] > 1000 {
            taps.clear()
        }
        let msg = match taps.len() {
            0 => Some(self.l("EditorModeTiming_Tap_TapInTimeToTheBeat")),
            2 => Some(self.l("EditorModeTiming_Tap_KeepGoing")),
            n @ 4..=7 => Some(
                self.l("EditorModeTiming_Tap_TapMoreTimes")
                    .replace("{0}", &(7 - n).to_string()),
            ),
            8 => Some(self.l("EditorModeTiming_Tap_TapToIncreaseAccuracy")),
            16 => Some(
                self.l("EditorModeTiming_Tap_BPMSensitivity")
                    .replace("{0}", "0"),
            ),
            32 => Some(
                self.l("EditorModeTiming_Tap_BPMSensitivity")
                    .replace("{0}", "1"),
            ),
            64 => Some(
                self.l("EditorModeTiming_Tap_BPMSensitivity")
                    .replace("{0}", "2"),
            ),
            _ => None,
        };
        if let Some(m) = msg {
            out.big = Some((m, 5000.0))
        }
        self.timing.taps.push(t);
        let Some((bl, fit_offset, last_offset)) = tap_fit(&mut self.timing.taps) else {
            return;
        };
        // (perfectly even taps leave no BPM candidate: stable divides by zero there and resets the point)
        if !bl.is_finite() {
            return self.timing_reset(out);
        }
        self.checkpoint();
        match self.active_index() {
            None => self.bm.timing_points.push(osm_beatmap::TimingPoint {
                time: fit_offset,
                beat_length: bl,
                meter: 4,
                sample_set: 1,
                sample_index: 0,
                volume: 100,
                uninherited: true,
                effects: 0,
            }),
            Some(k) => {
                let p = &mut self.bm.timing_points[k];
                p.beat_length = bl;
                p.time = if p.time == 0.0 {
                    fit_offset
                } else {
                    p.time - (p.time - last_offset) / 2.0
                };
            }
        }
        self.sort_timing();
        self.rebuild();
        if let Some(&last) = self.timing.taps.last() {
            if last != t {
                out.seek = Some(last as f64)
            }
        }
    }

    /// R / Reset: the active timing point loses its BPM and goes to 0 (or 1 s after the one before), the music follows; without one the
    /// music starts from the top. The taps are forgotten.
    pub(super) fn timing_reset(&mut self, out: &mut Out) {
        if self.timing.pending.is_some() {
            return;
        }
        match self.active_index() {
            Some(k) => {
                self.checkpoint();
                let off = if k == 0 {
                    0.0
                } else {
                    self.tps()[k - 1].time + 1000.0
                };
                let p = &mut self.bm.timing_points[k];
                (p.beat_length, p.time, p.uninherited) = (0.0, off, true);
                out.seek = Some(off);
                self.sort_timing();
                self.rebuild();
            }
            None => {
                self.playing = true;
                out.play = Some(true);
                out.seek = Some(0.0)
            }
        }
        self.timing.taps.clear();
    }

    /// Ctrl+P: a timing point (uninherited) at now with the active beat length; Ctrl+Shift+P an inherited one with the active point's
    /// (not before the first point). Both copy the volume, meter and kiai in effect.
    pub(super) fn timing_add(&mut self, uninherited: bool) {
        if self.syncing() {
            if !uninherited && self.time < self.tps()[0].time {
                return;
            }
            let (ai, ak) = (
                self.active_index().unwrap(),
                self.active_any_index().unwrap(),
            );
            let (a, any) = (self.tps()[ai].clone(), self.tps()[ak].clone());
            self.checkpoint();
            self.bm.timing_points.push(osm_beatmap::TimingPoint {
                time: self.time as i32 as f64,
                beat_length: if uninherited {
                    a.beat_length
                } else {
                    any.beat_length
                },
                uninherited,
                effects: any.effects & 1,
                ..any
            });
            self.sort_timing();
            self.rebuild();
        }
        // (outside the timing mode, and for an inherited one, the Timing Setup window opens on the new point)
        if !uninherited || self.mode != Mode::Timing {
            self.open_timing_setup(Focus::Samples, true)
        }
    }

    /// Ctrl+V with timing points copied: they go in at the current time.
    pub(super) fn paste_points(&mut self) {
        if self.copied_points.is_empty() || !self.syncing() {
            return;
        }
        self.checkpoint();
        let by = self.time as i32 as f64 - self.copied_points[0].time;
        for mut p in self.copied_points.clone() {
            p.time += by;
            if p.uninherited || self.time >= self.tps()[0].time {
                self.bm.timing_points.push(p);
                self.sort_timing()
            }
        }
        self.rebuild();
    }

    /// Ctrl+I: the control point in effect goes (not the only timing point, nor without timing).
    pub(super) fn timing_delete(&mut self) {
        if !self.syncing() {
            return;
        }
        let Some(k) = self.active_any_index() else {
            return;
        };
        let reds = self.tps().iter().filter(|p| p.uninherited).count();
        if reds == 1 && Some(k) == self.active_index() {
            return;
        }
        self.checkpoint();
        self.bm.timing_points.remove(k);
        self.rebuild();
    }

    /// The timing mode's update: pending changes land on release, the metronome ticks while playing.
    pub(super) fn timing_update(&mut self, i: &In, out: &mut Out) {
        self.apply_timing_changes(false);
        let Some(k) = self.active_index().filter(|_| self.syncing()) else {
            return;
        };
        let p = self.tps()[k].clone();
        let beats = (self.time as i32 as f64 - p.time) / p.beat_length;
        let sig = p.meter.max(1) as i64;
        let total = beats.floor() as i64;
        let mut beat = (beats as i64) % sig;
        if self.time - p.time < 0.0 {
            beat += 3
        }
        let (n2, n3) = ((2.0 * beats) as i64, (3.0 * beats) as i64);
        let half = if self.divisor % 3 == 0 {
            n3 > self.timing.last3x
        } else {
            n2 > self.timing.last2x
        };
        if self.playing && self.timing.metronome {
            if self.timing.last_beat == total - 1 || self.timing.last_beat > total {
                if self.timing.disable_count == 0 {
                    let s = if sig == 4 {
                        match beat {
                            0 => ("metronomehigh", 1.0),
                            2 => ("metronomelow", 0.6),
                            _ => ("metronomelow", 0.8),
                        }
                    } else if beat == 0 {
                        ("metronomehigh", 1.0)
                    } else {
                        ("metronomelow", 0.8)
                    };
                    out.ticks.push(s);
                } else {
                    self.timing.disable_count -= 1
                }
            } else if half && i.ctrl {
                out.ticks.push(("metronomelow", 0.8))
            }
        }
        (
            self.timing.last_beat,
            self.timing.last2x,
            self.timing.last3x,
        ) = (total, n2, n3);
    }

    /// A click in the timing panel: its buttons, the checkbox, the tap window.
    pub(super) fn timing_click(&mut self, m: (f32, f32), vw: f32, i: &In, out: &mut Out) -> bool {
        let hit_c = |s: &Option<Sp>, x: f32, y: f32| {
            s.as_ref().is_some_and(|s| {
                let (w, h) = size(s);
                (m.0 - x).abs() <= w / 2.0 && (m.1 - y).abs() <= h / 2.0
            })
        };
        for (row, y) in ROWS.iter().enumerate() {
            for (up, x) in [(false, 270.0), (true, 382.0)] {
                if hit_c(
                    if up {
                        &self.timing.right
                    } else {
                        &self.timing.left
                    },
                    x,
                    y + 10.0,
                ) {
                    match row {
                        0 => self.bpm_step(up, i),
                        1 => self.offset_step(up, i),
                        2 => self.slider_step(true, up, i),
                        _ => self.slider_step(false, up, i),
                    }
                    return true;
                }
            }
        }
        // the BPM / offset values and the manual button open the Timing Setup window
        if hit_c(&self.timing.manual, 455.0, 146.0) {
            self.open_timing_setup(Focus::List, true);
            return true;
        }
        for (y, focus) in [(130.0, Focus::Bpm), (196.0, Focus::Offset)] {
            if (m.0 - 324.0).abs() < 30.0 && (m.1 - y).abs() < 8.0 {
                self.open_timing_setup(focus, false);
                return true;
            }
        }
        let lw = self
            .texts
            .width(&self.timing.move_notes.label, 15.0, 0, 480.0);
        if self.timing.move_notes.hit(m, lw) {
            let now = self.clock;
            self.timing.move_notes.click(now, &mut out.sounds);
            return true;
        }
        // the tap window (top-right anchored): Tap (136 x 25 at 140, 34 from the right) and Reset (58 x 58 at 197, 4)
        let (tx, ty) = (vw - 140.0, 34.0);
        if m.0 >= tx && m.0 <= tx + 136.0 && m.1 >= ty && m.1 <= ty + 25.0 {
            self.tap(out);
            return true;
        }
        let (rx, ry) = (vw - 197.0, 4.0);
        if m.0 >= rx && m.0 <= rx + 58.0 && m.1 >= ry && m.1 <= ry + 58.0 {
            self.timing_reset(out);
            return true;
        }
        false
    }

    /// BPM / SV markers on the timeline (`editor-timeline-timinginfo` + its value), faded near the timeline's ends.
    pub(super) fn draw_timing_markers(&mut self, cv: &mut Canvas, w: usize, h: usize) {
        let r = Self::ratio(h);
        let (left, right) = (
            self.timeline_left(),
            self.timeline_left() + self.timeline_range(),
        );
        let tw = (w as f32 / r).ceil() - 220.0;
        // (a black border only takes while its width rounds to 1 px, else it is the grey one)
        let border = if (h as f32 / 768.0).round() == 1.0 {
            (0, 0, 0, 255)
        } else {
            (20, 20, 20, 160)
        };
        // (the earlier ones on top)
        for p in self.tps().iter().rev().cloned().collect::<Vec<_>>() {
            if p.time < left as f64 || p.time > right as f64 {
                continue;
            }
            let x = self.timeline_x(p.time, w, h) - 4.0;
            let a = ((x - 20.0).min(tw - (x - 20.0)).max(0.0) / 40.0).min(1.0);
            let text = if p.uninherited {
                if p.beat_length != 0.0 {
                    format!("{:.0}bpm", 1000.0 / p.beat_length * 60.0)
                } else {
                    "-".into()
                }
            } else {
                format!(
                    "{}x",
                    if p.beat_length < 0.0 {
                        (-100.0 / p.beat_length * 10.0).round() / 10.0
                    } else {
                        1.0
                    }
                )
            };
            let tint = if p.uninherited {
                [255, 255, 255]
            } else {
                [180, 210, 254]
            };
            if let Some(s) = &self.timing.timing_info {
                tl(cv, s, x, 25.0 + 35.0 - 37.0, r, 1.0, tint, a, false)
            }
            if let Some(img) = self.texts.img(&text, 14.0, 0, false, h as f32) {
                let img = Arc::new(crate::notice::bordered_with(
                    &img,
                    border,
                    14.0 * h as f32 / 768.0,
                ));
                put(
                    cv,
                    &img,
                    (x + 6.0 - 1.0 / r, 25.0 + 35.0 - 27.0 - 1.0 / r),
                    (0.0, 0.0),
                    [255; 3],
                    1.0,
                )
            }
        }
    }

    pub(super) fn draw_timing(&mut self, cv: &mut Canvas, w: usize, h: usize) {
        let r = Self::ratio(h);
        let vw = w as f32 / r;
        let now = self.clock;
        if let Some(s) = &self.timing.window_bg {
            tl(cv, s, 120.0, 85.0, r, 1.0, [255; 3], 1.0, false)
        }
        let active = self
            .active_index()
            .filter(|_| self.syncing())
            .map(|k| self.tps()[k].clone());
        let (sm, tr) = (
            self.bm
                .difficulty
                .get("SliderMultiplier")
                .copied()
                .unwrap_or(1.4),
            self.bm
                .difficulty
                .get("SliderTickRate")
                .copied()
                .unwrap_or(1.0),
        );
        let values = [
            active.as_ref().map_or("-".into(), |p| {
                crate::editor::fmt_bpm(60000.0 / p.beat_length)
            }),
            active.as_ref().map_or("-".into(), |p| {
                crate::editor::fmt_thousands(p.time.round() as i64)
            }),
            format!("{sm:.2}"),
            osm_beatmap::edit::dotnet_g(tr, 15),
        ];
        let labels = [
            "BPM:".to_string(),
            format!("{}:", self.l("General_Offset")),
            format!("{}:", self.l("Editor_Timing_SliderVelocity")),
            format!("{}:", self.l("Editor_Timing_SliderTickRate")),
        ];
        for (k, y) in ROWS.iter().enumerate() {
            if let Some(s) = &self.timing.selector {
                tl(cv, s, 258.0, *y, r, 1.0, [255; 3], 1.0, false)
            }
            if let Some(s) = &self.timing.left {
                centre(cv, s, 270.0, y + 10.0, r, 1.0, [255; 3], 1.0, false)
            }
            if let Some(s) = &self.timing.right {
                centre(cv, s, 382.0, y + 10.0, r, 1.0, [255; 3], 1.0, false)
            }
            // labels right-aligned in a 100-wide box from x 155
            if let Some(img) = self.texts.img(&labels[k], 14.0, 0, true, h as f32) {
                put(cv, &img, (255.0, y + 3.0), (1.0, 0.0), [255; 3], 1.0)
            }
            if let Some(img) = self.texts.img(&values[k], 14.0, 0, true, h as f32) {
                put(cv, &img, (324.0, y + 10.0), (0.5, 0.5), [255; 3], 1.0)
            }
        }
        let note = self.l("EditorModeTiming_TimingMenuNote");
        if let Some(img) = self.texts.img(&note, 14.0, 0, true, h as f32) {
            put(cv, &img, (145.0, 150.0), (0.0, 0.0), [255; 3], 1.0)
        }
        if let Some(s) = &self.timing.manual {
            centre(cv, s, 455.0, 146.0, r, 1.0, [255; 3], 1.0, false)
        }
        let mut texts = std::mem::replace(&mut self.texts, Texts::empty());
        self.timing.move_notes.draw(
            cv,
            now,
            (&self.timing.boxes.0, &self.timing.boxes.1),
            &mut texts,
            1.0,
        );
        self.texts = texts;
        // "stanza:beat" (13 pt, right edge 200 from the window's right)
        let beat_text = match active.as_ref() {
            Some(p) => {
                let b = (self.time as i32 as f64 - p.time) / p.beat_length;
                let sig = p.meter.max(1) as i64;
                let (mut beat, mut st) = ((b as i64) % sig, b.floor() as i64 / sig);
                if self.time < p.time {
                    beat += 3;
                    st -= 1
                }
                format!("{st}:{beat}")
            }
            None => self.l("EditorModeTiming_TimingSectionNotTimed"),
        };
        if let Some(img) = self.texts.img(&beat_text, 13.0, 0, true, h as f32) {
            put(cv, &img, (vw - 200.0, 20.0), (1.0, 0.0), [255; 3], 1.0)
        }
        // the tap window: its background, four beat lights (the measure's first beat green, the others white in turn), Tap and Reset
        if let Some(s) = &self.timing.metro_bg {
            tl(cv, s, vw - 200.0, 0.0, r, 1.0, [255; 3], 1.0, false)
        }
        let mut lights = [[0u8; 3]; 4];
        if let Some(p) = active
            .as_ref()
            .filter(|p| self.time as i32 as f64 >= p.time)
        {
            let k = ((self.time as i32 as f64 - p.time) % (p.beat_length * p.meter.max(1) as f64))
                / p.beat_length;
            if k < 1.0 {
                lights[0] = [
                    (187.0 * (1.0 - k)) as u8,
                    (255.0 * (1.0 - k)) as u8,
                    (51.0 * (1.0 - k)) as u8,
                ]
            } else {
                let k = k % 3.0;
                let (i, v) = if k < 1.0 {
                    (3, 1.0 - k)
                } else if k < 2.0 {
                    (1, 2.0 - k)
                } else {
                    (2, 3.0 - k)
                };
                lights[i] = [(255.0 * v) as u8; 3];
            }
        }
        if let Some(s) = &self.timing.beat_light {
            for (k, x) in [21.0 + 34.0 * 3.0, 21.0 + 34.0 * 2.0, 21.0 + 34.0, 21.0]
                .iter()
                .enumerate()
            {
                centre(cv, s, vw - x, 18.0, r, 1.0, lights[k], 1.0, false)
            }
        }
        if let Some(c) = &self.timing.caps {
            crate::dialog::draw_button_sized(
                cv,
                c,
                vw - 140.0,
                34.0,
                136.0,
                25.0,
                [135.0 / 255.0, 206.0 / 255.0, 235.0 / 255.0],
                1.0,
                r,
            );
            crate::dialog::draw_button_sized(
                cv,
                c,
                vw - 197.0,
                4.0,
                58.0,
                58.0,
                [1.0, 165.0 / 255.0, 0.0],
                1.0,
                r,
            );
        }
        let tap = self.l("EditorModeTiming_TapHere");
        if let Some(img) = self.texts.img(&tap, 12.0, 3, false, h as f32) {
            put(
                cv,
                &img,
                (vw - 140.0 + 68.0, 34.0 + 12.5),
                (0.5, 0.5),
                [255; 3],
                1.0,
            )
        }
        let reset = self.l("General_Reset");
        if let Some(img) = self.texts.img(&reset, 12.0, 3, false, h as f32) {
            put(
                cv,
                &img,
                (vw - 197.0 + 29.0, 4.0 + 29.0),
                (0.5, 0.5),
                [255; 3],
                1.0,
            )
        }
        // the metronome: a bar a whole number of beats of slider travel long (≥ 300 units) at (330, 360) with dots every tick distance,
        // and a ball swinging along it with the beat
        let mult = self.active_any_index().map_or(1.0, |k| {
            let p = &self.tps()[k];
            if p.beat_length >= 0.0 {
                1.0
            } else {
                (-p.beat_length as f32).clamp(10.0, 1000.0) / 100.0
            }
        });
        let per_beat = (100.0 * sm / mult as f64) as f32;
        let mut beats = (300.0 / per_beat).trunc();
        if beats == 0.0 {
            beats = 0.5
        }
        let len = beats * per_beat;
        // (positions in 640x480 units from the window's left, not widescreen-centred; the bar's radius is the object radius in px
        // divided by the window ratio, the dots' 0.2 of the radius times the sprite ratio)
        let (cx, cy) = (330.0, 360.0);
        let rad = self.radius() / r;
        let dot = self.radius() * 0.2 * (self.radius() * 2.0 * r / 128.0);
        round_line(
            cv,
            ((cx - len / 2.0) * r, cy * r),
            ((cx + len / 2.0) * r, cy * r),
            rad,
            [250, 250, 250, 140],
        );
        let tick = (100.0 * sm / tr) as f32 / mult;
        let mut x = cx - len / 2.0;
        while x <= cx + len / 2.0 + 1.0 {
            round_line(cv, (x * r, cy * r), (x * r, cy * r), dot, [255; 4]);
            x += tick.max(1.0)
        }
        if let Some(p) = active.as_ref() {
            let off = self
                .tps()
                .iter()
                .filter(|q| q.uninherited && q.time <= self.time)
                .last()
                .map_or(p.time, |q| q.time);
            let mut d = ((self.time - off) / beat_length_at(self.tps(), self.time, false)
                * per_beat as f64)
                % (len as f64 * 2.0);
            while d < 0.0 {
                d += len as f64
            }
            if d >= len as f64 {
                d = len as f64 * 2.0 - d
            }
            let bx = (cx - len / 2.0 + d as f32) * r;
            round_line(cv, (bx, cy * r), (bx, cy * r), rad, [50, 50, 50, 140]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taps_give_their_bpm() {
        // about 120 BPM from 1000 ms, a few ms off here and there
        let jitter = [0, 3, -2, 4, -3, 1, -4, 2, 0, -1, 3, -2];
        let mut taps: Vec<i32> = (0..12)
            .map(|k| 1000 + 500 * k + jitter[k as usize])
            .collect();
        let (bl, off, _) = tap_fit(&mut taps).unwrap();
        assert!((60000.0 / bl - 120.0).abs() < 0.5, "{bl}");
        assert!((off - 1000.0).abs() < 10.0, "{off}");
        assert!(tap_fit(&mut vec![0, 500, 1000]).is_none());
        // perfectly even taps: no candidate (stable's division by zero)
        assert!(tap_fit(&mut (0..12).map(|k| 500 * k).collect())
            .unwrap()
            .0
            .is_infinite());
    }
}
