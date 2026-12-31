//! "Timing and Control Points" (stable's window, F6): the list of timing points, the selected ones' settings on the left, and what else
//! moves with a timing change. Everything takes effect at once in the list; Cancel puts the points back.
use super::forms::*;
use super::*;
use crate::form::{self, Ev, Form, Id, Kind as Ctl, Row, Table};
use osm_beatmap::TimingPoint;

const LEFT: Id = 10;
const RIGHT: Id = 11;
const TABLE: Id = 12;
const INHERIT: Id = 13;
const ADD: Id = 14;
const REMOVE: Id = 15;
// the first left page is one of these three; then the Audio and Style pages
const RED_PAGE: Id = 16;
const GREEN_PAGE: Id = 17;
const BULK_PAGE: Id = 18;
const AUDIO_PAGE: Id = 19;
const STYLE_PAGE: Id = 20;
const BPM: Id = 30;
const OFFSET: Id = 31;
const USE_NOW: Id = 32;
const GREEN_OFFSET: Id = 33;
const GREEN_USE_NOW: Id = 34;
const MOVE_BY: Id = 35;
const MOVE: Id = 36;
// the controls of a time signature: 3/4, 4/4, other, its number; and of a slider velocity: 0.75, 1.0, 1.5, custom, its number
const METER: Id = 40;
const BULK_METER: Id = 44;
const VELOCITY: Id = 50;
const BULK_VELOCITY: Id = 55;
const BULK_METER_GROUP: Id = 60;
const BULK_VELOCITY_GROUP: Id = 61;
const SAMPLE_SET: Id = 70;
const CUSTOM: Id = 71; // + 0..3: default, custom 1, custom n
const CUSTOM_INDEX: Id = 74;
const SAMPLE_LINK: Id = 75;
const VOLUME: Id = 76;
const VOLUME_NUM: Id = 77;
const PLAY: Id = 78; // + 0..4: hit, whistle, finish, clap
const KIAI: Id = 82;
const OMIT_BAR: Id = 83;
const SCALE: Id = 90;
const SNAP: Id = 91;
const RESNAP: Id = 92;
const ADJUST: Id = 93;
const SNAP_DIVISOR: Id = 94;
// the list's menu
const M_ADD: u32 = 1;
const M_CUT: u32 = 2;
const M_COPY: u32 = 3;
const M_PASTE: u32 = 4;
const M_DELETE: u32 = 5;
const M_ALL: u32 = 6;

/// The omit-first-bar-line flag of a point's effects (kiai is 1).
const OMIT: i32 = 8;
/// The divisors of the snap list, and what its entries snap to (stable has the last one snap to 1/16).
const DIVISORS: [i32; 11] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 24];
/// The fixed slider velocities' beat lengths.
const VELOCITIES: [f64; 3] = [-133.333333333333, -100.0, -66.6666666666667];

/// What the window opens on: the list, the BPM, the offset or the samples.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Focus {
    List,
    Bpm,
    Offset,
    Samples,
}

#[derive(Clone)]
struct Point {
    p: TimingPoint,
    id: u32,
}

pub(super) struct Setup {
    /// the points the right tab lists, and the others
    points: Vec<Point>,
    hidden: Vec<Point>,
    next: u32,
    /// the selected points in order; the first one, the first timing point and the first inherited one of them
    sel: Vec<u32>,
    tp: Option<u32>,
    red: Option<u32>,
    green: Option<u32>,
    /// the user changed the selection since the window opened
    changed: bool,
    /// the first timing point's offset, the active one's beat length and offset, and the text on the clipboard, when last looked at
    first_offset: Option<f64>,
    active: (f64, f64),
    clip: String,
}

/// Stable's order: by offset, a timing point before the inherited ones.
fn sort(v: &mut [Point]) {
    v.sort_by(|a, b| {
        a.p.time
            .total_cmp(&b.p.time)
            .then(b.p.uninherited.cmp(&a.p.uninherited))
    })
}

/// Points as the lines of a .osu file, for the clipboard, and back (None: something else).
pub(super) fn to_lines(points: &[TimingPoint]) -> String {
    let n = |v| osm_beatmap::edit::dotnet_g(v, 15);
    points
        .iter()
        .filter(|p| p.beat_length != 0.0)
        .map(|p| {
            format!(
                "{},{},{},{},{},{},{},{}\r\n",
                n(p.time),
                n(p.beat_length),
                p.meter,
                p.sample_set,
                p.sample_index,
                p.volume,
                p.uninherited as i32,
                p.effects
            )
        })
        .collect()
}
fn from_lines(s: &str) -> Option<Vec<TimingPoint>> {
    if s.contains("NaN") || s.contains("Infinity") {
        return None;
    }
    s.split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| {
            let c: Vec<&str> = l.split(',').map(str::trim).collect();
            let (time, beat_length) = (c[0].parse().ok()?, c.get(1)?.parse().ok()?);
            let int = |k: usize, def: i32| c.get(k).map_or(Some(def), |v| v.parse().ok());
            Some(TimingPoint {
                time,
                beat_length,
                meter: match int(2, 4)? {
                    0 => 4,
                    m => m,
                },
                sample_set: int(3, 1)?,
                sample_index: int(4, 0)?,
                volume: int(5, 100)?,
                uninherited: c.get(6).is_none_or(|v| v.starts_with('1')),
                effects: int(7, 0)?,
            })
        })
        .collect()
}

/// A number padded with zeros, the sign before them.
fn pad(v: i32, w: usize) -> String {
    format!("{}{:0w$}", if v < 0 { "-" } else { "" }, v.unsigned_abs())
}

fn row(p: &TimingPoint) -> Row {
    let t = p.time as i32;
    let set = match p.sample_set {
        1 => "N",
        2 => "S",
        3 => "D",
        _ => "?",
    };
    Row {
        bullet: !p.uninherited as usize,
        cells: vec![
            format!(
                "{}:{}:{}",
                pad(t / 60000, 2),
                pad(t % 60000 / 1000, 2),
                pad(t % 1000, 3)
            ),
            if p.uninherited {
                format!("{:.3}", 60000.0 / p.beat_length)
            } else {
                format!("x{:.2}", -100.0 / p.beat_length)
            },
            if p.uninherited {
                format!("{}/4", p.meter)
            } else {
                String::new()
            },
            if p.sample_index > 0 {
                format!("{set}:C{}", p.sample_index)
            } else {
                set.into()
            },
            format!("{}%", p.volume),
            if p.effects & 1 != 0 {
                "☆".into()
            } else {
                String::new()
            },
        ],
    }
}

impl Setup {
    fn at(&self, id: u32) -> Option<&TimingPoint> {
        self.points.iter().find(|p| p.id == id).map(|p| &p.p)
    }
    fn tp(&self) -> Option<TimingPoint> {
        self.tp.and_then(|id| self.at(id)).cloned()
    }
    fn selected(&self) -> Vec<TimingPoint> {
        self.sel
            .iter()
            .filter_map(|&id| self.at(id))
            .cloned()
            .collect()
    }
    fn edit(&mut self, ids: &[u32], mut f: impl FnMut(&mut TimingPoint)) {
        for p in &mut self.points {
            if ids.contains(&p.id) {
                f(&mut p.p)
            }
        }
    }
    /// Change every selected point `only` takes.
    fn edit_selected(&mut self, only: fn(&TimingPoint) -> bool, f: impl Fn(&mut TimingPoint)) {
        let ids = self.sel.clone();
        self.edit(&ids, |p| {
            if only(p) {
                f(p)
            }
        })
    }
    /// Every point, in order.
    fn all(&self) -> Vec<Point> {
        let mut v = self.points.clone();
        v.extend(self.hidden.iter().cloned());
        sort(&mut v);
        v
    }

    /// The list's selection becomes the selected points.
    fn take_selection(&mut self, f: &mut Form) {
        self.sel = f
            .table(TABLE)
            .selected()
            .into_iter()
            .filter_map(|k| self.points.get(k))
            .map(|p| p.id)
            .collect();
        let first = |red: bool| {
            self.sel
                .iter()
                .copied()
                .find(|&id| self.at(id).is_some_and(|p| p.uninherited == red))
        };
        (self.tp, self.red, self.green) = (self.sel.first().copied(), first(true), first(false));
    }

    /// The list shows the points as they are now, the selected ones selected.
    fn fill(&self, f: &mut Form) {
        let t = f.table(TABLE);
        t.rows = self.points.iter().map(|p| row(&p.p)).collect();
        t.sel = self
            .points
            .iter()
            .map(|p| self.sel.contains(&p.id))
            .collect();
    }

    fn select_row(&mut self, f: &mut Form, k: usize) {
        self.fill(f);
        if !self.points.is_empty() {
            let k = k.min(self.points.len() - 1);
            f.table(TABLE).select(&[k]);
            f.ensure_visible(TABLE, k)
        }
        self.take_selection(f);
    }

    /// A changed offset: the points are put in order again.
    fn resort(&mut self, f: &mut Form) {
        sort(&mut self.points);
        self.sel = self
            .points
            .iter()
            .map(|p| p.id)
            .filter(|id| self.sel.contains(id))
            .collect();
        self.fill(f);
    }

    /// The beat length of the last timing point up to `id`.
    fn last_beat_length(&self, id: u32) -> f64 {
        let at = self.points.iter().position(|p| p.id == id).unwrap_or(0);
        self.points[..=at.min(self.points.len() - 1)]
            .iter()
            .rfind(|p| p.p.uninherited)
            .map_or(500.0, |p| p.p.beat_length)
    }

    fn is_first(&self, id: u32) -> bool {
        let first = match (self.points.first(), self.hidden.first()) {
            (Some(a), Some(b)) => {
                if a.p.time < b.p.time {
                    a
                } else {
                    b
                }
            }
            (a, b) => match a.or(b) {
                Some(p) => p,
                None => return false,
            },
        };
        first.id == id
    }

    /// The time signature of the timing points from the first selected one, with the inherited ones under them, up to the next timing
    /// point after the selection.
    fn set_meter(&mut self, m: i32) {
        let Some(&last) = self.sel.last() else { return };
        let from = self.red.unwrap_or(last);
        let end = self.at(last).map_or(0.0, |p| p.time);
        let stop = self
            .points
            .iter()
            .find(|p| p.p.uninherited && p.p.time > end)
            .map(|p| p.id);
        let ids: Vec<u32> = self
            .points
            .iter()
            .map(|p| p.id)
            .skip_while(|&id| id != from)
            .take_while(|&id| Some(id) != stop)
            .collect();
        self.edit(&ids, |p| p.meter = m);
    }

    /// The left side shows the selected points' settings.
    fn show(&self, f: &mut Form) {
        let tp = self.tp();
        for id in [
            RED_PAGE, GREEN_PAGE, BULK_PAGE, AUDIO_PAGE, STYLE_PAGE, INHERIT, REMOVE,
        ] {
            f.enable(id, tp.is_some())
        }
        let Some(tp) = tp else { return };
        let sel = self.selected();
        let bulk = sel.len() > 1;
        for (id, on) in [
            (BULK_PAGE, bulk),
            (RED_PAGE, !bulk && tp.uninherited),
            (GREEN_PAGE, !bulk && !tp.uninherited),
        ] {
            f.show(id, on)
        }
        if bulk {
            f.set_val(MOVE_BY, 0.0);
            f.enable(BULK_METER_GROUP, self.red.is_some());
            f.enable(BULK_VELOCITY_GROUP, self.green.is_some());
            show_meter(
                f,
                BULK_METER,
                sel.iter()
                    .all(|p| !p.uninherited || p.meter == tp.meter)
                    .then_some(tp.meter),
            );
            if let Some(g) = self.green.and_then(|id| self.at(id)) {
                show_velocity(
                    f,
                    BULK_VELOCITY,
                    sel.iter()
                        .all(|p| p.uninherited || p.beat_length == g.beat_length)
                        .then_some(g.beat_length),
                )
            }
        } else if tp.uninherited {
            f.set_val(OFFSET, tp.time);
            f.set_val(BPM, 60000.0 / tp.beat_length);
            show_meter(f, METER, Some(tp.meter));
        } else {
            f.set_val(GREEN_OFFSET, tp.time);
            show_velocity(f, VELOCITY, Some(tp.beat_length));
        }
        if sel.iter().all(|p| p.sample_set == tp.sample_set) {
            if (1..=3).contains(&tp.sample_set) {
                f.set_sel(SAMPLE_SET, Some(tp.sample_set as usize - 1))
            }
        } else {
            f.set_sel(SAMPLE_SET, None)
        }
        let custom = sel
            .iter()
            .all(|p| p.sample_index == tp.sample_index)
            .then_some(tp.sample_index);
        for k in 0..3 {
            f.set_on(
                CUSTOM + k,
                custom.is_some_and(|c| c.clamp(0, 2) == k as i32),
            )
        }
        f.enable(CUSTOM_INDEX, custom.is_some_and(|c| c >= 2));
        if let Some(c) = custom {
            f.set_val(CUSTOM_INDEX, c.clamp(2, 100) as f64)
        }
        f.set_val(VOLUME, tp.volume as f64);
        f.set_val(VOLUME_NUM, tp.volume as f64);
        let shared = |flag: i32| {
            sel.iter()
                .all(|p| p.effects & flag == tp.effects & flag)
                .then_some(tp.effects & flag != 0)
        };
        for (id, v) in [
            (KIAI, shared(1)),
            (OMIT_BAR, shared(OMIT)),
            (
                INHERIT,
                sel.iter()
                    .all(|p| p.uninherited == tp.uninherited)
                    .then_some(!tp.uninherited),
            ),
        ] {
            if let Ctl::Check(c) = &mut f.get_mut(id).kind {
                *c = v
            }
        }
        f.enable(
            KIAI,
            shared(1) != Some(false) || bulk || !self.is_first(self.sel[0]),
        );
        f.enable(OMIT_BAR, sel.iter().any(|p| p.uninherited));
    }
}

/// A time signature's controls (None: the points differ).
fn show_meter(f: &mut Form, id: Id, m: Option<i32>) {
    for (k, on) in [
        m == Some(3),
        m == Some(4),
        m.is_some_and(|m| m != 3 && m != 4),
    ]
    .into_iter()
    .enumerate()
    {
        f.set_on(id + k as Id, on);
        if k == 2 {
            f.enable(id + 3, on)
        }
    }
    let n = m.filter(|m| *m != 3 && *m != 4).unwrap_or(5);
    f.set_range(id + 3, n.min(5) as f64, n.max(7) as f64);
    f.set_val(id + 3, n as f64);
}

/// A slider velocity's controls.
fn show_velocity(f: &mut Form, id: Id, bl: Option<f64>) {
    let fixed = bl.and_then(|b| VELOCITIES.iter().position(|v| *v == b));
    for k in 0..3 {
        f.set_on(id + k, fixed == Some(k as usize))
    }
    let custom = bl.is_some() && fixed.is_none();
    f.set_on(id + 3, custom);
    f.enable(id + 4, custom);
    let v = bl
        .map(|b| ((-100.0 / b) * 1e12).round() / 1e12)
        .filter(|v| v.is_finite())
        .unwrap_or(1.0);
    f.set_range(id + 4, v.min(0.1), v.max(10.0));
    f.set_val(id + 4, v);
}

fn meter_controls(f: &mut Form, id: Id, x: f32, ys: [f32; 3], num: [f32; 2], slash: [f32; 2]) {
    for (k, t) in ["3 / 4 (waltz)", "4 / 4 (common)", "Other:"]
        .into_iter()
        .enumerate()
    {
        f.radio(id + k as Id, x, ys[k], false, t)
    }
    f.num(id + 3, num[0], num[1], 44.0, 5.0, (5.0, 7.0), 1.0, 0);
    f.label(slash[0], slash[1], "/ 4");
}

fn velocity_controls(f: &mut Form, id: Id, y: f32, custom: f32, num: f32) {
    for (k, (t, x)) in [("0.75x", 9.0), ("1.0x", 72.0), ("1.5x", 135.0)]
        .into_iter()
        .enumerate()
    {
        f.radio(id + k as Id, x, y, false, t)
    }
    f.radio(id + 3, 9.0, custom, false, "Custom:");
    f.num(id + 4, 91.0, num, 61.0, 1.0, (0.1, 10.0), 0.1, 2);
}

impl Editor {
    pub(super) fn open_timing_setup(&mut self, focus: Focus, inherited: bool) {
        if self.mode == Mode::Timing {
            self.apply_timing_changes(true)
        } else if self.drag != DragKind::None {
            self.drag_end()
        }
        let mut f = Form::new("Timing and Control Points", 582.0, 422.0);
        let left = [4.0, 4.0, 238.0, 297.0];
        f.add(
            LEFT,
            Ctl::Tabs {
                names: ["Timing", "Audio", "Style"].map(String::from).into(),
                sel: (focus == Focus::Samples) as usize,
            },
            left,
            "",
        );
        let page = |f: &mut Form, id: Id, n: usize, fill: fn(&mut Form)| {
            let k = f.ctls.len();
            f.page(LEFT, n, left, fill);
            f.ctls[k].id = id
        };
        page(&mut f, RED_PAGE, 0, |f| {
            f.group(0, [6.0, 6.0, 218.0, 129.0], "General", |f| {
                f.bold(6.0, 19.0, "BPM");
                f.num(BPM, 65.0, 17.0, 147.0, 120.0, (15.0, 10000.0), 1.0, 3);
                f.bold(6.0, 49.0, "Offset");
                f.num(OFFSET, 65.0, 47.0, 147.0, 0.0, (-1e8, 1e8), 1.0, 0);
                f.button(USE_NOW, [6.0, 81.0, 206.0, 42.0], "Use Current Time");
            });
            f.group(
                0,
                [6.0, 141.0, 218.0, 124.0],
                "Time Signature (metronome)",
                |f| {
                    meter_controls(
                        f,
                        METER,
                        9.0,
                        [31.0, 52.0, 73.0],
                        [73.0, 73.0],
                        [123.0, 75.0],
                    )
                },
            );
        });
        page(&mut f, GREEN_PAGE, 0, |f| {
            f.group(0, [6.0, 6.0, 218.0, 129.0], "General", |f| {
                f.bold(6.0, 36.0, "Offset");
                f.num(GREEN_OFFSET, 65.0, 34.0, 147.0, 0.0, (-100.0, 1e8), 1.0, 0);
                f.button(GREEN_USE_NOW, [6.0, 81.0, 206.0, 42.0], "Use Current Time");
            });
            f.group(0, [6.0, 141.0, 218.0, 124.0], "Difficulty", |f| {
                f.bold(6.0, 19.0, "Slider velocity multiplier:");
                velocity_controls(f, VELOCITY, 37.0, 63.0, 62.0)
            });
        });
        page(&mut f, BULK_PAGE, 0, |f| {
            f.group(0, [6.0, 6.0, 218.0, 71.0], "General", |f| {
                f.bold(6.0, 19.0, "Move selected offsets by:");
                f.num(
                    MOVE_BY,
                    9.0,
                    39.0,
                    120.0,
                    0.0,
                    (-300000.0, 300000.0),
                    1.0,
                    0,
                );
                f.button(MOVE, [137.0, 37.0, 75.0, 23.0], "Move");
            });
            f.group(
                BULK_METER_GROUP,
                [6.0, 83.0, 218.0, 97.0],
                "Time Signature (metronome)",
                |f| {
                    meter_controls(
                        f,
                        BULK_METER,
                        9.0,
                        [22.0, 43.0, 64.0],
                        [73.0, 64.0],
                        [123.0, 66.0],
                    )
                },
            );
            f.group(
                BULK_VELOCITY_GROUP,
                [6.0, 186.0, 218.0, 77.0],
                "Slider velocity multiplier",
                |f| velocity_controls(f, BULK_VELOCITY, 22.0, 48.0, 47.0),
            );
        });
        page(&mut f, AUDIO_PAGE, 1, |f| {
            f.group(0, [6.0, 6.0, 218.0, 117.0], "Sampleset", |f| {
                f.add(
                    SAMPLE_SET,
                    Ctl::List {
                        items: ["Normal", "Soft", "Drum"].map(String::from).into(),
                        sel: None,
                        top: 0,
                    },
                    [8.0, 22.0, 103.0, 62.0],
                    "",
                );
                f.radio(CUSTOM, 117.0, 22.0, false, "Default");
                f.radio(CUSTOM + 1, 117.0, 43.0, false, "Custom 1");
                f.radio(CUSTOM + 2, 117.0, 64.0, false, "");
                f.num(CUSTOM_INDEX, 133.0, 64.0, 54.0, 2.0, (2.0, 100.0), 1.0, 0)
                    .tip = "Custom sample set number".into();
                f.link(SAMPLE_LINK, 6.0, 93.0, "How to add custom sample overrides");
            });
            f.group(0, [6.0, 143.0, 218.0, 123.0], "Volume", |f| {
                if let Ctl::Track { large, .. } = &mut f
                    .track(VOLUME, [2.0, 20.0, 147.0, 45.0], 100, (5, 100), 5)
                    .kind
                {
                    *large = 10
                }
                f.num(VOLUME_NUM, 156.0, 23.0, 43.0, 100.0, (0.0, 100.0), 1.0, 0);
                f.label(199.0, 27.0, "%");
                for (k, (t, x, y)) in [
                    ("Hit", 9.0, 58.0),
                    ("Whistle", 9.0, 89.0),
                    ("Finish", 114.0, 58.0),
                    ("Clap", 114.0, 89.0),
                ]
                .into_iter()
                .enumerate()
                {
                    f.button(PLAY + k as Id, [x, y, 96.0, 25.0], t)
                }
            });
        });
        page(&mut f, STYLE_PAGE, 2, |f| {
            f.group(0, [6.0, 6.0, 218.0, 222.0], "Effects", |f| {
            f.check(KIAI, 9.0, 22.0, false, "Kiai Mode");
            f.note([6.0, 48.0, 206.0, 83.0], "Fountains, flying stars, flashing beats. This is what you could call the \"epic chorus\" mode in osu!. It will emphasize a particular part of a song. Please don't overuse it.");
            f.check(OMIT_BAR, 9.0, 135.0, false, "Omit first bar line");
            f.note([6.0, 162.0, 206.0, 49.0], "Use this to remove the first bar line from this section in Taiko and Mania modes.");
        })
        });
        f.add(
            RIGHT,
            Ctl::Tabs {
                names: ["All", "Timing Points", "Inherited Points"]
                    .map(String::from)
                    .into(),
                sel: 0,
            },
            [248.0, 4.0, 330.0, 272.0],
            "",
        );
        f.add(
            TABLE,
            Ctl::Table(Table {
                cols: vec![
                    ("Offset", 81.0, true),
                    ("BPM", 58.0, false),
                    ("Meter", 44.0, false),
                    ("Sample", 51.0, false),
                    ("Vol.", 45.0, false),
                    ("Ki", 25.0, false),
                ],
                ..Default::default()
            }),
            [251.0, 28.0, 323.0, 245.0],
            "",
        );
        f.check(
            INHERIT,
            252.0,
            282.0,
            false,
            "Inherit previous timing settings",
        );
        f.add(
            ADD,
            Ctl::Tool(form::picture("add")),
            [509.0, 278.0, 24.0, 24.0],
            "+",
        )
        .tip = "Add Timing Section".into();
        f.add(
            REMOVE,
            Ctl::Tool(form::picture("sub")),
            [533.0, 278.0, 24.0, 24.0],
            "−",
        )
        .tip = "Remove Timing Section".into();
        f.group(
            0,
            [4.0, 303.0, 574.0, 74.0],
            "When applying timing changes...",
            |f| {
                f.check(SCALE, 8.0, 22.0, false, "Scale objects to new timing");
                f.check(SNAP, 8.0, 43.0, false, "Snap objects to new timing");
                f.check(RESNAP, 191.0, 22.0, false, "Resnap slider lengths");
                f.check(
                    ADJUST,
                    191.0,
                    43.0,
                    false,
                    "Adjust bookmarks and audio preview",
                )
                .tip =
                    "Will be adjusted based on the offset change of the first control point only."
                        .into();
                f.label(340.0, 24.0, "Use beat snap divisor of");
                f.add(
                    SNAP_DIVISOR,
                    Ctl::Domain {
                        items: DIVISORS.iter().map(|d| format!("1/{d}")).collect(),
                        sel: DIVISORS
                            .iter()
                            .position(|d| *d == self.divisor)
                            .unwrap_or(3),
                    },
                    [478.0, 22.0, 48.0, 23.0],
                    "",
                );
            },
        );
        f.button(OK, [4.0, 383.0, 397.0, 35.0], "OK");
        f.button(CANCEL, [407.0, 383.0, 171.0, 35.0], "Cancel");
        (f.accept, f.cancel) = (OK, CANCEL);

        let points: Vec<Point> = self
            .tps()
            .iter()
            .enumerate()
            .map(|(k, p)| Point {
                p: p.clone(),
                id: k as u32,
            })
            .collect();
        let active = self
            .active_point()
            .map_or((0.0, 0.0), |p| (p.beat_length, p.time));
        let mut s = Setup {
            next: points.len() as u32,
            first_offset: points.iter().find(|p| p.p.uninherited).map(|p| p.p.time),
            points,
            hidden: vec![],
            sel: vec![],
            tp: None,
            red: None,
            green: None,
            changed: false,
            active,
            clip: String::new(),
        };
        let at = if inherited {
            self.active_any_index()
        } else {
            self.active_index()
        };
        s.fill(&mut f);
        if let Some(k) = at {
            s.select_row(&mut f, k)
        }
        s.show(&mut f);
        // (with several selected there is no BPM or offset to type; a single one is selected here)
        let red = s.tp().is_none_or(|p| p.uninherited);
        f.focus(match focus {
            Focus::List => TABLE,
            Focus::Bpm if red => BPM,
            Focus::Offset if red => OFFSET,
            Focus::Samples => SAMPLE_SET,
            _ => GREEN_OFFSET,
        });
        self.open_editing(f, What::Timing(Box::new(s)));
    }

    /// The points as the window has them now (what is behind it follows).
    fn show_points(&mut self, s: &Setup) {
        self.bm.timing_points = s.all().into_iter().map(|p| p.p).collect()
    }

    /// True: the window closes.
    pub(super) fn timing_setup_event(
        &mut self,
        o: &mut Open,
        ev: Ev,
        i: &form::In,
        out: &mut Out,
    ) -> bool {
        let What::Timing(s) = &mut o.what else {
            return true;
        };
        let f = &mut o.form;
        let now = self.time as i32 as f64;
        match ev {
            Ev::Cancel => {
                if let Some(snap) = o.snap.take() {
                    self.restore(snap)
                }
                return true;
            }
            // (Enter in the box is its button's)
            Ev::Click(OK) if f.focused() == Some(MOVE_BY) && f.get(BULK_PAGE).visible => {
                self.move_points(s, f)
            }
            Ev::Click(OK) => return self.timing_setup_done(o),
            Ev::Click(MOVE) => self.move_points(s, f),
            Ev::Click(id @ (USE_NOW | GREEN_USE_NOW)) => {
                if let Some(tp) = s.tp {
                    let t = if id == USE_NOW { now.max(0.0) } else { now };
                    s.edit(&[tp], |p| p.time = t);
                    f.set_val(if id == USE_NOW { OFFSET } else { GREEN_OFFSET }, t);
                    s.resort(f);
                }
            }
            Ev::Click(id @ 78..=81) => {
                if let Some(p) = s.tp() {
                    out.hit = Some(song_setup::HitPreview {
                        set: p.sample_set,
                        index: p.sample_index,
                        volume: p.volume,
                        sound: if id == PLAY { 0 } else { 1 << (id - PLAY) },
                    })
                }
            }
            Ev::Click(SAMPLE_LINK) => {
                out.open = Some((
                    format!(
                        "{}/help/wiki/Guides/Custom_Sample_Overrides",
                        crate::bancho::web("osu")
                    ),
                    false,
                ))
            }
            Ev::Click(ADD) | Ev::Menu(M_ADD) => self.add_point(s, f),
            Ev::Click(REMOVE) | Ev::Menu(M_DELETE) | Ev::Key(TABLE, "Delete", _) => {
                remove_points(s, f)
            }
            Ev::Menu(M_CUT) | Ev::Key(TABLE, "X", true) => {
                self.copy_points(s, out);
                remove_points(s, f)
            }
            Ev::Menu(M_COPY) | Ev::Key(TABLE, "C", true) => self.copy_points(s, out),
            Ev::Menu(M_PASTE) => {
                let t = std::mem::take(&mut s.clip);
                paste_points(s, f, &t)
            }
            Ev::Key(TABLE, "V", true) => {
                if let Some(t) = &i.clip {
                    paste_points(s, f, t)
                }
            }
            Ev::Menu(M_ALL) | Ev::Key(TABLE, "A", true) => {
                f.table(TABLE).sel.fill(true);
                s.take_selection(f);
                s.changed = true;
                s.show(f)
            }
            Ev::Context(TABLE) => {
                s.clip = i.clip.clone().unwrap_or_default();
                let (any, paste) = (
                    !s.sel.is_empty(),
                    !s.clip.is_empty() && from_lines(&s.clip).is_some(),
                );
                let it = |id, t: &str, sc, on| Some((id, t.to_string(), sc, on));
                f.open_menu(vec![
                    it(M_ADD, "Add Control Point", "", true),
                    None,
                    it(M_CUT, "Cut", "Ctrl+X", any),
                    it(M_COPY, "Copy", "Ctrl+C", any),
                    it(M_PASTE, "Paste", "Ctrl+V", paste),
                    it(M_DELETE, "Delete", "Del", any),
                    None,
                    it(M_ALL, "Select All", "Ctrl+A", !s.points.is_empty()),
                ]);
            }
            Ev::Activate(TABLE) => {
                if let Some(p) = s.tp() {
                    out.seek = Some((p.time as i32 as f64).clamp(0.0, self.audio_len))
                }
            }
            Ev::Change(id) => self.timing_setup_change(s, f, id),
            _ => {}
        }
        self.show_points(s);
        false
    }

    /// The user changed the control `id`.
    fn timing_setup_change(&mut self, s: &mut Setup, f: &mut Form, id: Id) {
        let one = s.tp.into_iter().collect::<Vec<_>>();
        match id {
            TABLE => {
                s.take_selection(f);
                s.changed = true;
                s.show(f)
            }
            RIGHT => {
                let tab = f.sel(RIGHT).unwrap_or(0);
                (s.points, s.hidden) = s
                    .all()
                    .into_iter()
                    .partition(|p| tab == 0 || p.p.uninherited == (tab == 1));
                s.sel.clear();
                s.select_row(f, 0);
                s.changed = true;
                s.show(f);
            }
            BPM => {
                let v = f.val(BPM);
                s.edit(&one, |p| p.beat_length = 60000.0 / v)
            }
            OFFSET | GREEN_OFFSET => {
                let v = f.val(id);
                s.edit(&one, |p| p.time = v);
                s.resort(f)
            }
            40..=47 => {
                let base = if id < BULK_METER { METER } else { BULK_METER };
                let m = match id - base {
                    0 => 3,
                    1 => 4,
                    _ => f.val(base + 3) as i32,
                };
                f.enable(base + 3, id - base >= 2);
                if id - base < 2 {
                    f.set_val(base + 3, 5.0)
                }
                s.set_meter(m);
            }
            50..=59 => {
                let base = if id < BULK_VELOCITY {
                    VELOCITY
                } else {
                    BULK_VELOCITY
                };
                let k = (id - base) as usize;
                f.enable(base + 4, k >= 3);
                let bl = match k {
                    3 => None,
                    4 => Some(-100.0 / f.val(id)),
                    k => {
                        f.set_val(base + 4, [0.75, 1.0, 1.5][k]);
                        Some(VELOCITIES[k])
                    }
                };
                if let Some(bl) = bl {
                    if base == VELOCITY {
                        s.edit(&one, |p| p.beat_length = bl)
                    } else {
                        s.edit_selected(|p| !p.uninherited, |p| p.beat_length = bl)
                    }
                }
            }
            SAMPLE_SET => {
                if let Some(k) = f.sel(SAMPLE_SET) {
                    s.edit_selected(|_| true, |p| p.sample_set = k as i32 + 1)
                }
            }
            71..=74 => {
                let k = if id == CUSTOM_INDEX { 2 } else { id - CUSTOM };
                f.enable(CUSTOM_INDEX, k == 2);
                let v = if k == 2 {
                    f.val(CUSTOM_INDEX) as i32
                } else {
                    k as i32
                };
                s.edit_selected(|_| true, |p| p.sample_index = v);
            }
            VOLUME | VOLUME_NUM => {
                let v = f.val(id).max(5.0);
                f.set_val(VOLUME, v);
                f.set_val(VOLUME_NUM, v);
                s.edit_selected(|_| true, |p| p.volume = v as i32)
            }
            KIAI => {
                let on = f.on(KIAI);
                s.edit_selected(|_| true, |p| p.effects = p.effects & !1 | on as i32);
                // (never on the map's first point)
                if s.sel.first().is_some_and(|&id| s.is_first(id)) {
                    let id = s.sel[0];
                    s.edit(&[id], |p| p.effects &= !1)
                }
            }
            OMIT_BAR => {
                let on = f.on(OMIT_BAR);
                s.edit_selected(
                    |p| p.uninherited,
                    |p| p.effects = p.effects & !OMIT | if on { OMIT } else { 0 },
                )
            }
            INHERIT => {
                // (one by one: a point made a timing point counts for the next)
                for id in s.sel.clone() {
                    if f.on(INHERIT) {
                        s.edit(&[id], |p| p.uninherited = false)
                    } else {
                        let bl = s.last_beat_length(id);
                        s.edit(&[id], |p| (p.beat_length, p.uninherited) = (bl, true))
                    }
                }
                s.show(f);
            }
            _ => {}
        }
        s.fill(f);
    }

    fn move_points(&mut self, s: &mut Setup, f: &mut Form) {
        let by = f.val(MOVE_BY).trunc();
        s.edit_selected(|_| true, |p| p.time += by);
        f.set_val(MOVE_BY, 0.0);
        s.resort(f);
    }

    fn add_point(&mut self, s: &mut Setup, f: &mut Form) {
        let tab = f.sel(RIGHT).unwrap_or(0);
        let timing = tab == 1 || (tab == 0 && s.sel.is_empty());
        let p = match (s.tp, s.tp()) {
            (Some(id), Some(tp)) => TimingPoint {
                time: if s.changed {
                    tp.time
                } else {
                    self.time as i32 as f64
                },
                beat_length: if timing {
                    s.last_beat_length(id)
                } else {
                    tp.beat_length
                },
                uninherited: timing,
                ..tp
            },
            _ => TimingPoint {
                time: 0.0,
                beat_length: if timing { 500.0 } else { -100.0 },
                meter: 4,
                sample_set: 1,
                sample_index: 0,
                volume: 100,
                uninherited: timing,
                effects: 0,
            },
        };
        let id = s.next;
        s.next += 1;
        s.points.push(Point { p, id });
        sort(&mut s.points);
        let k = s.points.iter().position(|p| p.id == id).unwrap_or(0);
        s.select_row(f, k);
        f.focus(TABLE);
        s.show(f);
        s.changed = true;
    }

    fn copy_points(&mut self, s: &Setup, out: &mut Out) {
        if s.sel.is_empty() {
            return;
        }
        self.copied.clear();
        self.copied_points = s.selected();
        out.clip = Some(to_lines(&self.copied_points));
    }

    /// OK: what is asked for moves with the new timing. False: the window stays (a map needs a timing point).
    fn timing_setup_done(&mut self, o: &mut Open) -> bool {
        let What::Timing(s) = &o.what else {
            return true;
        };
        let f = &o.form;
        self.show_points(s);
        let Some(first) = self.tps().iter().find(|p| p.uninherited).map(|p| p.time) else {
            self.say("At least one timing point is required.");
            return false;
        };
        self.fix_meters(None);
        if f.on(ADJUST) {
            let by = s.first_offset.map_or(0, |r| -((r - first) as i32));
            if by != 0 {
                for b in &mut self.settings.bookmarks {
                    *b += by
                }
                let pv = self.preview_time() + by;
                self.bm.general.insert("PreviewTime".into(), pv.to_string());
            }
        }
        let divisor = match DIVISORS[f.sel(SNAP_DIVISOR).unwrap_or(3)] {
            24 => 16,
            d => d,
        };
        if f.on(SCALE) {
            self.scale_section(s.active.0, s.active.1)
        } else if f.on(SNAP) {
            self.snap_objects(false, divisor)
        }
        if f.on(RESNAP) && !f.on(SNAP) {
            let old = std::mem::replace(&mut self.divisor, divisor);
            self.relength_sliders();
            self.divisor = old;
        }
        self.rebuild();
        self.keep(o.snap.take());
        true
    }
}

fn remove_points(s: &mut Setup, f: &mut Form) {
    let Some(&first) = f.table(TABLE).selected().first() else {
        return;
    };
    let gone = std::mem::take(&mut s.sel);
    s.points.retain(|p| !gone.contains(&p.id));
    s.select_row(f, first.saturating_sub(1));
    s.show(f);
    f.focus(TABLE);
    s.changed = true;
}

fn paste_points(s: &mut Setup, f: &mut Form, text: &str) {
    let Some(new) = from_lines(text) else { return };
    s.sel.clear();
    for p in new {
        s.points.push(Point { p, id: s.next });
        s.sel.push(s.next);
        s.next += 1
    }
    s.resort(f);
    s.take_selection(f);
    s.changed = true;
    s.show(f);
    f.focus(TABLE);
    if let Some(&k) = f.table(TABLE).selected().first() {
        f.ensure_visible(TABLE, k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::tests::{editor, MAP};

    /// Run one event through the open window.
    fn send(e: &mut Editor, evs: &[Ev]) -> Out {
        let mut out = Out::default();
        for ev in evs {
            let mut o = e.forms.pop().unwrap();
            if !e.timing_setup_event(&mut o, ev.clone(), &form::In::default(), &mut out) {
                e.forms.insert(0, o)
            }
        }
        out
    }
    fn form(e: &mut Editor) -> &mut Form {
        &mut e.forms[0].form
    }

    const THREE: &str = "0,500,4,1,0,100,1,0\n1000,-100,4,1,0,80,0,0\n4000,400,4,2,1,60,1,0";

    #[test]
    fn edits_the_selected_points() {
        let mut e = editor(&MAP.replace("0,500,4,1,0,100,1,0", THREE));
        e.set_time(1200.0);
        e.open_timing_setup(Focus::List, true);
        // the inherited point in effect is selected; a fixed velocity, then its first point can't be
        assert_eq!(form(&mut e).table(TABLE).selected(), [1]);
        form(&mut e).set_on(VELOCITY + 2, true);
        send(&mut e, &[Ev::Change(VELOCITY + 2)]);
        assert_eq!(e.tps()[1].beat_length, -66.6666666666667);
        // all three: 3/4 and kiai everywhere but on the first
        send(&mut e, &[Ev::Key(TABLE, "A", true), Ev::Change(BULK_METER)]);
        form(&mut e).set_on(KIAI, true);
        send(&mut e, &[Ev::Change(KIAI)]);
        assert_eq!(
            e.tps()
                .iter()
                .map(|p| (p.meter, p.effects))
                .collect::<Vec<_>>(),
            [(3, 0), (3, 1), (3, 1)]
        );
        // inherited points only, removed: the others are still there
        form(&mut e).set_sel(RIGHT, Some(2));
        send(
            &mut e,
            &[Ev::Change(RIGHT), Ev::Key(TABLE, "Delete", false)],
        );
        assert_eq!(e.tps().len(), 2);
        let undo = e.undo.len();
        send(&mut e, &[Ev::Click(OK)]);
        assert!(e.forms.is_empty() && e.undo.len() == undo + 1 && e.dirty);
        e.undo();
        assert_eq!(e.tps().len(), 3);
        // Cancel puts everything back; no timing point left: the window stays
        e.open_timing_setup(Focus::List, true);
        send(
            &mut e,
            &[Ev::Key(TABLE, "A", true), Ev::Click(REMOVE), Ev::Click(OK)],
        );
        assert!(e.tps().is_empty() && e.forms.len() == 2);
        e.forms.truncate(1);
        send(&mut e, &[Ev::Cancel]);
        assert_eq!(e.tps().len(), 3);
    }

    #[test]
    fn objects_scale_with_the_bpm() {
        let mut e = editor(&format!("{MAP}256,192,1000,1,0\n256,192,2000,1,0\n"));
        e.set_time(0.0);
        e.open_timing_setup(Focus::Bpm, false);
        form(&mut e).set_val(BPM, 60.0);
        form(&mut e).set_val(OFFSET, 100.0);
        form(&mut e).set_on(SCALE, true);
        send(
            &mut e,
            &[Ev::Change(BPM), Ev::Change(OFFSET), Ev::Click(OK)],
        );
        assert_eq!(
            e.objs.iter().map(|o| o.h.time).collect::<Vec<_>>(),
            [2100, 4100]
        );
    }

    #[test]
    fn points_go_through_the_clipboard() {
        let e = editor(&MAP.replace("0,500,4,1,0,100,1,0", THREE));
        assert_eq!(from_lines(&to_lines(e.tps())).unwrap(), e.tps());
        assert!(from_lines("00:01:000 (1) - ").is_none() && from_lines("1,NaN").is_none());
    }
}
