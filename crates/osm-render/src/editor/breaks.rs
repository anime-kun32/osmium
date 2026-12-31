//! Break periods in the editor: stable keeps them fitted to the gap between the objects around them as the map changes (200 ms after
//! the object before, a preempt before the one after, unless an end was dragged to a place of its own), drops the ones whose gap got
//! too small, and puts one into every gap of 5 s or more.
use super::*;

/// A break; `custom_*`: that end was set by hand (kept where it is while it stays valid).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Break {
    pub start: i32,
    pub end: i32,
    pub custom_start: bool,
    pub custom_end: bool,
}

/// A break's end (`end`; else its start) being dragged on the timeline: which break, and how far into it the end can go (it may be at
/// most 5 s from its object).
#[derive(Clone, Copy)]
pub(super) struct Drag {
    n: usize,
    end: bool,
    limit: i32,
}

/// The shortest break, the lead after the object before it, and the longest an end may sit from its object.
const MIN_LENGTH: i32 = 650;
const LEAD: i32 = 200;
const MAX_END_LENGTH: i32 = 5000;

impl Break {
    fn len(&self) -> i32 {
        self.end - self.start
    }

    fn fit_start(&mut self, gap_start: i32) {
        let lead = self.start - gap_start;
        if self.custom_start && lead > LEAD {
            if lead > MAX_END_LENGTH {
                self.start = gap_start + MAX_END_LENGTH
            }
        } else {
            self.custom_start = false;
            self.start = gap_start + LEAD
        }
    }

    fn fit_end(&mut self, gap_end: i32, preempt: i32) {
        let tail = gap_end - self.end;
        if self.custom_end && tail > preempt {
            if tail > MAX_END_LENGTH {
                self.end = gap_end - MAX_END_LENGTH
            }
        } else {
            self.custom_end = false;
            self.end = gap_end - preempt
        }
    }

    /// Both ends fitted to the gap; a break left under 50 ms takes the room its custom ends hold back (`start_first`: from the start
    /// side first). False: it doesn't fit.
    fn fit(&mut self, gap: (i32, i32), start_first: bool, preempt: i32) -> bool {
        self.fit_start(gap.0);
        self.fit_end(gap.1, preempt);
        if self.len() >= 50 {
            return true;
        }
        let (lead, tail) = (self.start - gap.0, gap.1 - self.end);
        let mut need = 50 - self.len();
        if start_first {
            if lead > LEAD {
                let room = lead - LEAD;
                if room >= need {
                    self.custom_start = room != need;
                    self.start -= need;
                    return true;
                }
                self.custom_start = false;
                self.start = gap.0 + LEAD;
                need -= room;
            }
            if tail <= 0 {
                return false;
            }
            let room = tail - preempt;
            if room >= need {
                self.custom_end = room != need;
                self.end += need;
                return true;
            }
        } else {
            if tail > preempt {
                let room = tail - preempt;
                if room >= need {
                    self.custom_end = room != need;
                    self.end += need;
                    return true;
                }
                self.custom_end = false;
                self.end = gap.1 - preempt;
                need -= room;
            }
            let room = lead - LEAD;
            if room >= need {
                self.custom_start = room != need;
                self.start -= need;
                return true;
            }
        }
        self.fit_start(gap.0);
        self.fit_end(gap.1, preempt);
        self.start <= gap.1 && self.end >= gap.0
    }
}

impl Editor {
    fn preempt(&self) -> i32 {
        self.scene.preempt
    }

    /// How many objects start before `t`, and whether one starts at it.
    fn object_near(&self, t: i32) -> (usize, bool) {
        let k = self.objs.partition_point(|o| o.h.time < t);
        (k, self.objs.get(k).is_some_and(|o| o.h.time == t))
    }

    /// Of the objects before index `before` that run over `t`, the one ending last (after `t`).
    fn longest_over(&self, t: i32, before: usize) -> Option<usize> {
        let (mut end, mut best) = (t, None);
        for k in (0..before.min(self.objs.len())).rev() {
            let e = self.end_time(k);
            if self.objs[k].h.time <= t && t <= e && e > end {
                (end, best) = (e, Some(k))
            }
        }
        best
    }

    /// The gap a break sits in: the end of the object before it and the start of the one after (−1: none).
    fn gap_of(&self, b: &Break) -> (i32, i32) {
        let after = self
            .objs
            .partition_point(|o| o.h.time < b.len() / 2 + b.start);
        let before = after.checked_sub(1);
        let over = self.longest_over(
            before.map_or(b.start, |k| self.end_time(k).min(b.start)),
            after,
        );
        (
            over.or(before).map_or(-1, |k| self.end_time(k)),
            self.objs.get(after).map_or(-1, |o| o.h.time),
        )
    }

    /// The gap from index `k − 1`'s end to `k`'s start, the end moved to that of a longer object running over it.
    fn gap_before(&self, k: usize, over_before: usize) -> (i32, i32) {
        let end = self.end_time(k - 1);
        (
            self.longest_over(end, over_before)
                .map_or(end, |n| self.end_time(n)),
            self.objs[k].h.time,
        )
    }

    fn break_within(&self, start: i32, end: i32) -> bool {
        self.breaks
            .iter()
            .any(|b| (b.start <= start && b.end > start) || (b.end > start && b.end <= end))
    }

    fn new_break(&self, gap: (i32, i32)) -> Option<Break> {
        let b = Break {
            start: gap.0 + LEAD,
            end: gap.1 - self.preempt(),
            custom_start: false,
            custom_end: false,
        };
        (b.len() >= MIN_LENGTH).then_some(b)
    }

    /// One break against its gap: false when the gap is gone or shorter than `min_gap`.
    fn update_break(
        &self,
        b: &mut Break,
        find_custom: bool,
        min_gap: i32,
        start_first: bool,
    ) -> bool {
        let gap = self.gap_of(b);
        if gap.0 < 0 || gap.1 < 0 || gap.1 - gap.0 < min_gap {
            return false;
        }
        let (first, last) = (gap.0 + LEAD, gap.1 - self.preempt());
        if find_custom {
            (b.custom_start, b.custom_end) = (b.start != first, b.end != last)
        } else {
            if !b.custom_start {
                b.start = first
            }
            if !b.custom_end {
                b.end = last
            }
        }
        if b.start < first {
            (b.custom_start, b.start) = (false, first)
        }
        if b.len() >= 0 && (b.end > last || first > b.end) {
            (b.custom_end, b.end) = (false, last)
        }
        b.fit(gap, start_first, self.preempt())
    }

    /// Breaks that are too short, sit too close to their objects or overlap the one before go.
    fn remove_invalid_breaks(&mut self) {
        let mut bs = std::mem::take(&mut self.breaks);
        bs.retain(|b| {
            let gap = self.gap_of(b);
            b.len() >= MIN_LENGTH
                && gap.0 >= 0
                && gap.1 >= 0
                && b.start - gap.0 >= LEAD
                && gap.1 - b.end >= self.preempt()
                && gap.1 - gap.0 >= 1200
        });
        let mut j = 1;
        while j < bs.len() {
            let prev_end = bs[j - 1].end;
            let before = self
                .object_near(bs[j].start)
                .0
                .checked_sub(1)
                .map(|k| self.end_time(k));
            if bs[j].start <= prev_end || before.is_none_or(|e| e <= prev_end) {
                bs.remove(j);
            } else {
                j += 1
            }
        }
        self.breaks = bs;
    }

    /// A break into every gap of 5 s or more that has none.
    fn fill_large_gaps(&mut self) {
        for k in 1..self.objs.len() {
            let (end, start) = (self.end_time(k - 1), self.objs[k].h.time);
            if end < 0 || start < 0 || start - end < 5000 || self.break_within(end, start) {
                continue;
            }
            let gap = self.gap_before(k, k - 1);
            if gap.1 - gap.0 >= 5000 {
                if let Some(b) = self.new_break(gap) {
                    self.breaks.push(b)
                }
            }
        }
    }

    /// The breaks follow the objects. `find_custom`: (on load) ends not where the gap puts them are custom ones; `lenient`: (while
    /// something is being dragged or placed) a break only goes when its gap is under 50 ms, else under 1.2 s; `check`: drop invalid ones.
    pub(super) fn update_breaks(&mut self, find_custom: bool, lenient: bool, check: bool) {
        if self.objs.len() > 1 {
            let start_first = !std::mem::replace(&mut self.break_order, true);
            let mut bs = std::mem::take(&mut self.breaks);
            bs.retain_mut(|b| {
                self.update_break(b, find_custom, if lenient { 50 } else { 1200 }, start_first)
            });
            self.breaks = bs;
            if check {
                self.remove_invalid_breaks()
            }
            self.fill_large_gaps();
        } else {
            self.breaks.clear()
        }
        self.sync_breaks();
    }

    /// The breaks made anew: one in every large gap.
    pub(super) fn refill_breaks(&mut self) {
        self.breaks.clear();
        self.fill_large_gaps();
        self.sync_breaks();
    }

    /// The break that covers `t`.
    pub(super) fn break_at(&self, t: i32) -> Option<usize> {
        self.breaks.iter().position(|b| t > b.start && t < b.end)
    }

    /// The break end to drag from: the mouse (window px `x`) inside the break covering `t`, within 8 px of its start or end.
    pub(super) fn break_end_at(&self, t: i32, x: f32, w: usize, h: usize) -> Option<Drag> {
        let n = self.break_at(t)?;
        let b = self.breaks[n];
        let end = if self.x_to_time(x - 8.0, w, h) <= b.start {
            false
        } else if self.x_to_time(x + 8.0, w, h) >= b.end {
            true
        } else {
            return None;
        };
        let after = self
            .objs
            .partition_point(|o| o.h.time < b.len() / 2 + b.start);
        let limit = if end {
            b.end - (MAX_END_LENGTH - (self.objs.get(after)?.h.time - b.end))
        } else {
            b.start + (MAX_END_LENGTH - (b.start - self.end_time(after.checked_sub(1)?)))
        };
        Some(Drag { n, end, limit })
    }

    /// The dragged break end to `t`: into the break down to 50 ms of it, back out only when it was moved in before. True: it changed
    /// (or the break is gone, its gap too small).
    pub(super) fn drag_break_to(&mut self, t: i32) -> bool {
        let Some(Drag { n, end, limit }) = self.drag_break else {
            return false;
        };
        let Some(mut b) = self.breaks.get(n).copied() else {
            return false;
        };
        let (cur, custom) = if end {
            (b.end, b.custom_end)
        } else {
            (b.start, b.custom_start)
        };
        let out = (t > cur) == end;
        if t == cur || out && !custom {
            return false;
        }
        let gap = self.gap_of(&b);
        let mut keep = gap.0 >= 0 && gap.1 >= 0;
        if keep {
            let (first, last) = (gap.0 + LEAD, gap.1 - self.preempt());
            let t = match (end, out) {
                (true, false) => t.max(first + 50),
                (true, true) => t.min(last),
                (false, true) => t.max(first),
                (false, false) => t.min(last - 50),
            };
            if !out && if end { t < limit } else { t > limit } {
                return false;
            }
            if end {
                b.end = t
            } else {
                b.start = t
            }
            keep = self.update_break(&mut b, true, 50, end);
        }
        if keep {
            self.breaks[n] = b
        } else {
            self.breaks.remove(n);
            self.drag_break = Some(Drag {
                n: usize::MAX,
                end,
                limit,
            })
        }
        self.sync_breaks();
        true
    }

    /// After a break end was dragged: breaks that are no longer valid go.
    pub(super) fn drop_invalid_breaks(&mut self) {
        self.remove_invalid_breaks();
        self.sync_breaks()
    }

    /// A right click on a break: it goes, unless it is 5 s or longer.
    pub(super) fn delete_break(&mut self, n: usize) {
        if self.breaks[n].len() >= 5000 {
            return;
        }
        self.checkpoint();
        self.breaks.remove(n);
        self.sync_breaks();
    }

    /// Sorted, and as the map has them.
    fn sync_breaks(&mut self) {
        self.breaks.sort_by_key(|b| b.start);
        self.bm.breaks = self.breaks.iter().map(|b| (b.start, b.end)).collect();
    }

    /// The "Insert Break Time" button: a break into the gap the current time is in (1.2 s or more, none there yet).
    pub(super) fn insert_break(&mut self, out: &mut Out) {
        let t = self.time as i32;
        let (k, found) = self.object_near(t);
        if !found && k > 0 && k < self.objs.len() {
            let gap = self.gap_before(k, k);
            if gap.0 < t && gap.1 > t {
                let room = gap.0 >= 0 && gap.1 - gap.0 >= 1200;
                if room && self.break_within(gap.0, gap.1) {
                    return;
                }
                if let Some(b) = self.new_break(gap).filter(|_| room) {
                    self.checkpoint();
                    self.breaks.push(b);
                    self.sync_breaks();
                    return;
                }
            }
        }
        out.big = Some((self.l("EditorModeCompose_NotEnoughRoomMessage"), 3000.0));
    }

    /// Edit > Reset breaks: the hand-set ends stop being custom ones (they move back to where their gaps put them with the next
    /// change of the objects, as in stable, whose update only runs once the breaks are marked changed).
    pub(super) fn reset_breaks(&mut self) {
        if !self.breaks.iter().any(|b| b.custom_start || b.custom_end) {
            return;
        }
        self.checkpoint();
        for b in &mut self.breaks {
            (b.custom_start, b.custom_end) = (false, false)
        }
    }

    /// The breaks on the timeline: a grey bar over the break, lighter from the objects around it to its ends (blue-green where an
    /// end is a custom one; all red when it's under 50 ms); `labels`: instead, "Break" at each one's start (over the objects).
    pub(super) fn draw_breaks(&mut self, cv: &mut Canvas, w: usize, h: usize, labels: bool) {
        let r = Self::ratio(h);
        let (_, y0, _, th) = self.timeline_rect(w, h);
        let (left, right) = (
            self.timeline_left(),
            self.timeline_left() + self.timeline_range(),
        );
        let (rad, cy) = (128.0 / 8.0 * r - 1.0, y0 + 3.0 * r + (th / 2.0).trunc());
        for b in self.breaks.clone() {
            let after = self
                .objs
                .partition_point(|o| o.h.time < b.len() / 2 + b.start);
            if labels {
                if b.start >= left && b.start <= right {
                    if let Some(img) = self.texts.img("Break", 16.0, 0, true, h as f32) {
                        put(
                            cv,
                            &img,
                            (self.timeline_x(b.start as f64, w, h) + 5.0, 35.0),
                            (0.0, 0.0),
                            [255; 3],
                            1.0,
                        )
                    }
                }
                continue;
            }
            let (from, to) = match after.checked_sub(1) {
                Some(k) => (
                    self.end_time(k),
                    self.objs
                        .get(after)
                        .map_or(b.end + self.preempt(), |o| o.h.time),
                ),
                None => (b.start, b.end + self.preempt()),
            };
            if !((left <= from && right >= from)
                || (left <= to && right >= to)
                || (left >= from && right <= to))
            {
                continue;
            }
            let side = |custom: bool| {
                if b.len() < 50 {
                    [255, 0, 0, 150]
                } else if custom {
                    [40, 100, 100, 100]
                } else {
                    [100, 100, 100, 100]
                }
            };
            let x = |t: i32| self.time_to_x(t as f64, w, h);
            for (a, e, c) in [
                (b.start, b.end, [100, 100, 100, 150]),
                (b.end, to, side(b.custom_end)),
                (from, b.start, side(b.custom_start)),
            ] {
                if x(e) > x(a) {
                    Self::quad(cv, (x(a), cy - rad), (x(e), cy + rad), c)
                }
            }
        }
    }
}
