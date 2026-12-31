//! A tag match's play (stable's tag ruleset, Tag Co-op and Tag Team VS): the players of a team take turns, one combo each in slot
//! order; spinners are everyone's. The local player's own objects are judged from their input; the others' are played by an Autoplay
//! stream (dimmed to grey, worth no score) while the cursor turns grey, and the HUD shows the team's combined score.

use osm_beatmap::judge::{Input, TAG_AUTO};

/// How a tag play looks (shared with the render thread): per object its colour in place of the combo colour (grey for another
/// player's, the match's tag colour for the own ones when one was picked), and what the play loop changes as it goes.
pub struct Look {
    pub colours: Vec<Option<(u8, u8, u8)>>,
    pub live: std::sync::Mutex<Live>,
}

/// The cursor's grey (from, to, since game ms: it fades over 50 ms), the HUD's score / accuracy (the team's combined score:
/// (song ms, score, accuracy in percent) per change) and the cursor's own frames: it stays with the mouse while the Autoplay stream
/// plays (stable's `ReplayCursorFollow` off), its buttons (the expand) only counting while the player has the input.
#[derive(Default)]
pub struct Live {
    pub grey: (f32, f32, f64),
    pub score: Vec<(i32, f64, f64)>,
    pub cursor: Vec<Input>,
}

impl Live {
    /// The mouse at song time `t` (the last 3 s are kept: the trail and the expand look back 1.5 s).
    pub fn mouse(&mut self, i: Input) {
        if self
            .cursor
            .last()
            .is_some_and(|l| (l.x, l.y, l.keys) == (i.x, i.y, i.keys) && i.t - l.t < 8)
        {
            return;
        }
        let keep = self.cursor.partition_point(|c| c.t < i.t - 3000);
        self.cursor.drain(..keep);
        self.cursor.push(i);
    }
}

impl Look {
    /// The cursor's colour factor at game ms `now` (1 white, 0.5 grey).
    pub fn cursor(&self, now: f64) -> f32 {
        let (a, b, t0) = self.live.lock().unwrap().grey;
        let k = ((now - t0) / 50.0).clamp(0.0, 1.0) as f32;
        1.0 - (a + (b - a) * k) * (1.0 - 128.0 / 255.0)
    }
    /// The shown score and accuracy at song time `t`, eased like the HUD's own (`Judged::score_display_at`).
    pub fn score(&self, t: i32) -> (f64, f64) {
        let l = self.live.lock().unwrap();
        let n = l.score.partition_point(|e| e.0 <= t);
        let eased = |r: f64, snap: f64, v: fn(&(i32, f64, f64)) -> f64, none: f64| {
            let val = |k: Option<usize>| k.map_or(none, |k| v(&l.score[k]));
            let target = val(n.checked_sub(1));
            let mut shown = target;
            for k in (0..n).rev() {
                let w = r.powf((t - l.score[k].0) as f64 / (1000.0 / 60.0));
                if w < 1e-9 {
                    break;
                }
                shown -= (val(Some(k)) - val(k.checked_sub(1))) * w;
            }
            if (shown - target).abs() < snap {
                target
            } else {
                shown
            }
        };
        (
            eased(0.75, 0.5, |e| e.1, 0.0),
            eased(0.5, 0.005, |e| (e.2 * 100.0).round() / 100.0, 100.0),
        )
    }
}

/// Who plays what and when the local player is up.
pub struct Tag {
    /// per object: the slot playing it, −2 for a spinner (everyone)
    pub owner: Vec<i32>,
    /// the local player's turns (from, to): from half a 50 window before their first object (after the previous object's end) to
    /// half a 50 window past their last
    pub turns: Vec<(i32, i32)>,
    /// the playing slots of the local player's team, in slot order (the turn order)
    pub team: Vec<u8>,
    pub me: i32,
    /// per object (start, end)
    spans: Vec<(i32, i32)>,
    hit50: i32,
    /// the slot the board marks as playing now (−1: nobody, −2: everyone; −3 before the first update)
    pub active: i32,
    /// the Autoplay stream has the input
    pub auto: bool,
    /// song ms the Autoplay stream last took over (no switching back for a 50 window after it)
    rewound: i32,
}

/// What changed in an update (`Update`): the board's playing slot (the ranking text, the cursor colour and the board follow it) and
/// whether the Autoplay stream took over (`Some(true)`, rewound to this time) or gave the input back (`Some(false)`).
#[derive(Debug, PartialEq)]
pub struct Change {
    pub active: i32,
    pub local: bool,
    pub auto: Option<bool>,
}

/// An object's type bits for a score frame (stable's `HitObjectType`): 1 a circle, 2 a slider, 8 a spinner, 4 a new combo.
pub fn type_bits(o: &osm_beatmap::HitObject) -> u8 {
    let kind = match o.kind {
        osm_beatmap::Kind::Circle => 1,
        osm_beatmap::Kind::Slider { .. } => 2,
        osm_beatmap::Kind::Spinner { .. } => 8,
        osm_beatmap::Kind::Hold { .. } => 128,
    };
    kind | if o.new_combo { 4 } else { 0 } | ((o.combo_skip.clamp(0, 7) as u8) << 4)
}

impl Tag {
    /// `objs`: per object (start, end, new combo, spinner); `team`: the team's playing slots in order; `me`: the local slot; `hit50`:
    /// the 50 hit window. None when the local player isn't in the team (nothing to share).
    pub fn new(objs: &[(i32, i32, bool, bool)], team: Vec<u8>, me: u8, hit50: i32) -> Option<Self> {
        if !team.contains(&me) {
            return None;
        }
        let me = me as i32;
        let mut owner = Vec::with_capacity(objs.len());
        let mut turns: Vec<(i32, i32)> = vec![];
        // the turn being built (an index into `turns`); the next turn's player
        let (mut turn, mut next, mut first) = (None, -1i32, true);
        for (i, &(start, end, new_combo, spinner)) in objs.iter().enumerate() {
            if new_combo || first {
                if !spinner {
                    next = (next + 1) % team.len() as i32;
                    first = false
                }
                // (a spinner on the first object leaves the first turn to the next object)
                let mine = spinner || team[next.max(0) as usize] as i32 == me;
                turn = mine.then(|| {
                    let from = if i > 0 {
                        (start - hit50).max(objs[i - 1].1 + 1)
                    } else {
                        start - hit50
                    };
                    turns.push((from, end));
                    turns.len() - 1
                });
            }
            let player = if spinner {
                -2
            } else {
                team[next.max(0) as usize] as i32
            };
            if player == me || spinner {
                if let Some(k) = turn {
                    turns[k].1 = end + hit50
                }
            }
            owner.push(player);
        }
        Some(Self {
            owner,
            turns,
            team,
            me,
            spans: objs.iter().map(|o| (o.0, o.1)).collect(),
            hit50,
            active: -3,
            auto: false,
            rewound: i32::MIN,
        })
    }

    /// Per object: another player's (no score from it, a live click can't hit it).
    pub fn unscorable(&self) -> Vec<bool> {
        self.owner
            .iter()
            .map(|&o| o != self.me && o != -2)
            .collect()
    }

    /// The slot playing at `t`: the first object not over yet (−1 in a break or past the end).
    pub fn playing(&self, t: i32, break_mode: bool) -> i32 {
        if break_mode {
            return -1;
        }
        self.spans
            .iter()
            .position(|s| s.1 >= t)
            .map_or(-1, |i| self.owner[i])
    }

    /// The local player has the input at `at` (`isLocalUserActiveAt`): always outside play (`idle`: a break, passed, failed, not
    /// playing) and after the last object (at song time `now`); otherwise inside one of their turns that still has an own (or a
    /// spinner) object not judged, ending by the turn's end + a 50 window.
    pub fn local_at(&self, at: i32, now: i32, idle: bool, judged: impl Fn(usize) -> bool) -> bool {
        if idle || self.spans.last().is_none_or(|s| now > s.1) {
            return true;
        }
        let Some(&(_, to)) = self.turns.iter().find(|&&(a, b)| a <= at && b >= at) else {
            return false;
        };
        (0..self.spans.len()).any(|i| {
            (self.owner[i] == self.me || self.owner[i] == -2)
                && self.spans[i].1 <= to + self.hit50
                && !judged(i)
        })
    }

    /// One update at song time `t` (`Update`). `passed`: the play passed (the switch-back wait no longer applies).
    pub fn update(
        &mut self,
        t: i32,
        break_mode: bool,
        idle: bool,
        passed: bool,
        judged: impl Fn(usize) -> bool,
    ) -> Option<Change> {
        if self.auto && !passed && t < self.rewound.saturating_add(self.hit50) {
            return None;
        }
        let active = self.playing(t, break_mode);
        let local = active == self.me || self.local_at(t, t, idle, judged);
        if self.active == active && self.auto != local {
            return None;
        }
        self.active = active;
        let switch = (self.auto == local).then(|| {
            self.auto = !local;
            if self.auto {
                self.rewound = t
            }
            self.auto
        });
        Some(Change {
            active,
            local,
            auto: switch,
        })
    }

    /// The Autoplay stream takes over at song time `t` (`Update`'s replay switch): its frame pointer `k` moves on to the first frame
    /// due at the rewind point (half a 50 window before the playing player's first object not judged yet that starts at most a 50
    /// window ago, else now), then back over a press or a release in progress there; an object starting at that frame that isn't the
    /// playing player's moves it one on. Two release frames 1 ms before it go in first.
    pub fn take_over(
        &self,
        frames: &mut Vec<Input>,
        k: &mut usize,
        t: i32,
        judged: impl Fn(usize) -> bool,
    ) {
        if frames.is_empty() {
            return;
        }
        let left = |f: &Input| f.keys & 5 != 0;
        let obj = (0..self.spans.len()).find(|&i| {
            self.spans[i].0 >= t - self.hit50 && self.owner[i] == self.active && !judged(i)
        });
        let rewind = obj.map_or(t, |i| self.spans[i].0 - self.hit50);
        let last = frames.len() - 1;
        while *k < last && frames[*k].t < rewind {
            *k += 1
        }
        *k = (*k).min(last);
        if left(&frames[*k]) {
            while *k > 0 && frames[*k].t > rewind && left(&frames[*k - 1]) {
                *k -= 1
            }
        } else {
            while *k > 0 && frames[*k].t > rewind && !left(&frames[*k]) {
                *k -= 1
            }
        }
        let at = frames[*k].t;
        if self
            .spans
            .iter()
            .position(|s| s.0 == at)
            .is_some_and(|i| self.owner[i] != self.active)
        {
            *k = (*k + 1).min(last)
        }
        let f = frames[*k];
        let release = Input {
            t: f.t - 1,
            x: f.x,
            y: f.y,
            keys: TAG_AUTO,
        };
        frames.insert(*k, release);
        frames.insert(*k, release);
    }

    /// A teammate's frame showed a 50 / 100 / miss on a circle (`AlterReplay`): the Autoplay stream's next lone press outside the local
    /// player's turns comes earlier by 1.1 times the 100 (for a 50) or the 300 window (for a 100), if the gap before it allows, or
    /// is dropped for a miss. `result`: 50, 100 or 0; `windows`: the 300 / 100 hit windows.
    pub fn alter(
        &self,
        frames: &mut [Input],
        k: usize,
        result: i32,
        windows: (i32, i32),
        now: i32,
        idle: bool,
        judged: impl Fn(usize) -> bool,
    ) {
        let left = |f: &Input| f.keys & 5 != 0;
        let mut i = k + 1;
        while i + 2 < frames.len() {
            let (prev, cur, next) = (frames[i - 1], frames[i], frames[i + 1]);
            if left(&cur)
                && !(left(&prev) || left(&next) || self.local_at(cur.t, now, idle, &judged))
            {
                match result {
                    0 => {
                        frames[i].keys = TAG_AUTO;
                        return;
                    }
                    50 | 100 => {
                        let by =
                            (if result == 50 { windows.1 } else { windows.0 } as f32 * 1.1) as i32;
                        if cur.t - prev.t > by {
                            frames[i].t -= by;
                            return;
                        }
                    }
                    _ => {}
                }
            }
            i += 1;
        }
    }

    /// A teammate's frame showed a result on a slider (`AlterReplaySlider`): the stream's next press that starts a slider outside the
    /// local player's turns loses its presses up to the first tick (a 50 window in), then the hold across as many ticks as it takes
    /// for the result (a 50: half the slider's points, rounded up; a 100: one), less the ticks it hit so far. A miss drops the whole
    /// hold; a 300 changes nothing. `slider_at`: the first object at a time, if a slider: its tick / repeat / end times, ticks hit, end.
    #[allow(clippy::too_many_arguments)]
    pub fn alter_slider(
        &self,
        frames: &mut [Input],
        k: usize,
        result: i32,
        now: i32,
        idle: bool,
        judged: impl Fn(usize) -> bool,
        slider_at: impl Fn(i32) -> Option<(Vec<i32>, i32, i32)>,
    ) {
        let left = |f: &Input| f.keys & 5 != 0;
        let count = frames.len();
        let mut i = k + 1;
        while i + 2 < count {
            let (prev, cur, next) = (frames[i - 1], frames[i], frames[i + 1]);
            if !(left(&cur)
                && left(&next)
                && !left(&prev)
                && !self.local_at(cur.t, now, idle, &judged))
            {
                i += 1;
                continue;
            }
            let Some((points, ticks_hit, end)) = slider_at(cur.t) else {
                i += 1;
                continue;
            };
            let need = match result {
                0 => {
                    while left(&frames[i]) {
                        frames[i].keys = TAG_AUTO;
                        if i == count - 1 {
                            break;
                        }
                        i += 1
                    }
                    return;
                }
                50 => (points.len() as i32 + 2) / 2,
                100 => 1,
                _ => return,
            };
            let mut need = need - ticks_hit;
            if need <= 0 {
                i += 1;
                continue;
            }
            // (stable takes the smaller of the first point's time and the 50 window, so in practice the window)
            let first = cur.t + points.first().map_or(self.hit50, |&p| p.min(self.hit50));
            let mut early = true;
            while frames[i].t <= end && need > 0 {
                if early {
                    if frames[i].t < first {
                        frames[i].keys = TAG_AUTO
                    } else {
                        early = false;
                        need -= 1
                    }
                }
                // (stable reads one frame past the stream's end here and throws; the port stops)
                let Some(&nx) = frames.get(i + 1) else { break };
                if !early && points.iter().any(|&tp| frames[i].t <= tp && nx.t > tp) {
                    if need <= 0 {
                        break;
                    }
                    need -= 1;
                    frames[i].keys = TAG_AUTO;
                    frames[i + 1].keys = TAG_AUTO;
                }
                if i == count - 1 {
                    break;
                }
                i += 1;
            }
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_teammates_slider_result_bends_the_stream() {
        // two players, slot 1 plays everything (one combo); a slider at 1000 to 1600 with ticks at 1200 and 1400 and its end at 1564
        let objs = [(1000, 1600, true, false), (3000, 3000, true, false)];
        let tg = Tag::new(&objs, vec![1, 2], 2, 100).unwrap();
        let f = |t: i32, down: bool| Input {
            t,
            x: 0.0,
            y: 0.0,
            keys: TAG_AUTO | if down { 1 } else { 0 },
        };
        let stream = || {
            [
                f(0, false),
                f(500, false),
                f(1000, true),
                f(1050, true),
                f(1150, true),
                f(1250, true),
                f(1350, true),
                f(1450, true),
                f(1600, true),
                f(1700, false),
                f(1800, false),
                f(1900, false),
            ]
            .to_vec()
        };
        let at = |t: i32| (t == 1000).then(|| (vec![1200, 1400, 1564], 1, 1600));
        let down = |v: &[Input]| v.iter().map(|i| i.keys & 1 != 0).collect::<Vec<_>>();
        // a 100 with the head hit: 1 point less the 1 hit, nothing to drop
        let mut v = stream();
        tg.alter_slider(&mut v, 0, 100, 0, false, |_| false, at);
        assert_eq!(down(&v), down(&stream()));
        // a 50 with nothing hit yet: (3 + 2) / 2 = 2 points: the early press goes, the next counts, then the hold across 1200 drops
        let mut v = stream();
        tg.alter_slider(
            &mut v,
            0,
            50,
            0,
            false,
            |_| false,
            |t| (t == 1000).then(|| (vec![1200, 1400, 1564], 0, 1600)),
        );
        assert_eq!(
            down(&v),
            vec![false, false, false, false, false, false, true, true, true, false, false, false]
        );
        // a miss drops the whole hold
        let mut v = stream();
        tg.alter_slider(&mut v, 0, 0, 0, false, |_| false, at);
        assert!(v.iter().all(|i| i.keys == TAG_AUTO));
    }

    #[test]
    fn turns_follow_combos_and_spinners_are_everyones() {
        // combos: [0, 1] (slot 2), [2] (slot 5, me), spinner 3 (new combo, everyone), [4] (slot 2 again: the spinner didn't advance)
        let objs = [
            (1000, 1000, true, false),
            (1200, 1400, false, false),
            (2000, 2000, true, false),
            (3000, 4000, true, true),
            (5000, 5000, true, false),
        ];
        let tg = Tag::new(&objs, vec![2, 5], 5, 100).unwrap();
        assert_eq!(tg.owner, vec![2, 2, 5, -2, 2]);
        assert_eq!(tg.turns, vec![(1900, 2100), (2900, 4100)]);
        assert_eq!(tg.unscorable(), vec![true, true, false, false, true]);
        assert_eq!(
            (
                tg.playing(1100, false),
                tg.playing(1950, false),
                tg.playing(1950, true),
                tg.playing(9000, false)
            ),
            (2, 5, -1, -1)
        );
        // inside a turn with its object not judged; outside one; after the last object
        assert!(
            tg.local_at(1950, 1950, false, |_| false)
                && !tg.local_at(1500, 1500, false, |_| false)
                && tg.local_at(6000, 6000, false, |_| false)
        );
        assert!(Tag::new(&objs, vec![2, 5], 7, 100).is_none());
    }

    #[test]
    fn the_stream_takes_over_and_gives_back() {
        let objs = [(1000, 1000, true, false), (2000, 2000, true, false)];
        let mut tg = Tag::new(&objs, vec![1, 2], 2, 100).unwrap();
        // the first update: someone else plays, so the stream takes over; the next one changes nothing
        assert_eq!(
            tg.update(500, false, false, false, |_| false),
            Some(Change {
                active: 1,
                local: false,
                auto: Some(true)
            })
        );
        assert_eq!(tg.update(700, false, false, false, |_| false), None);
        // the local turn: the input comes back
        assert_eq!(
            tg.update(1950, false, false, false, |i| i == 0),
            Some(Change {
                active: 2,
                local: true,
                auto: Some(false)
            })
        );
        let mut frames = vec![
            Input {
                t: 990,
                x: 0.0,
                y: 0.0,
                keys: 1 | TAG_AUTO,
            },
            Input {
                t: 1000,
                x: 0.0,
                y: 0.0,
                keys: 1 | TAG_AUTO,
            },
            Input {
                t: 1100,
                x: 0.0,
                y: 0.0,
                keys: TAG_AUTO,
            },
        ];
        let mut k = 0;
        tg.active = 1;
        tg.take_over(&mut frames, &mut k, 950, |_| false);
        // rewound to 900: the press at 990 is the frame, two releases at 989 go before it
        assert_eq!(
            (k, frames.len(), frames[0].t, frames[0].keys, frames[2].t),
            (0, 5, 989, TAG_AUTO, 990)
        );
    }
}
