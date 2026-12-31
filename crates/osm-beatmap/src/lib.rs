//! .osu parser. Format per stable's Beatmap writer.
pub mod catch;
pub mod curve;
pub mod difficulty;
pub mod edit;
pub mod judge;
pub mod lazer_curve;
mod loader;
pub mod mania;
pub mod net_sort;
pub mod pp;
pub mod taiko;
pub use loader::decode;
pub mod random;
pub mod score;
pub mod shared;
pub mod slider;
pub mod stacking;
pub mod stars;
pub mod storyboard;
pub mod target;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub struct TimingPoint {
    pub time: f64,
    /// ms per beat if `uninherited`, else negative inverse slider-velocity percentage.
    pub beat_length: f64,
    pub meter: i32,
    pub sample_set: i32,
    pub sample_index: i32,
    pub volume: i32,
    pub uninherited: bool,
    pub effects: i32,
}

/// "normalSet:additionSet:customIndex:volume:filename"
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sample {
    pub normal_set: i32,
    pub addition_set: i32,
    pub custom_index: i32,
    pub volume: i32,
    pub filename: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Circle,
    /// `curve_type` is B/C/L/P (stable defaults to C = Catmull when absent); shape evaluation is a later port.
    Slider {
        curve_type: char,
        points: Vec<(i32, i32)>,
        slides: i32,
        length: f64,
        edge_hitsounds: Vec<i32>,
        edge_sets: Vec<(i32, i32)>,
    },
    Spinner {
        end_time: i32,
    },
    Hold {
        end_time: i32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct HitObject {
    pub x: i32,
    pub y: i32,
    pub time: i32,
    /// Effective flag: the file's bit, forced on for the first object and for the object after a spinner (stable's loader).
    pub new_combo: bool,
    /// The file's own new-combo bit (catch forces new combos by its own rule: after its first fruit / a banana shower).
    pub file_new_combo: bool,
    pub combo_skip: i32,
    pub hitsound: i32,
    pub sample: Sample,
    pub kind: Kind,
}

#[derive(Debug, Default, Clone)]
pub struct Beatmap {
    pub format_version: i32,
    pub general: HashMap<String, String>,
    pub metadata: HashMap<String, String>,
    pub difficulty: HashMap<String, f64>,
    pub colours: HashMap<String, (u8, u8, u8)>,
    /// Song select's background: the last `0,` event line's file, else the first storyboard sprite's.
    pub background: Option<String>,
    pub timing_points: Vec<TimingPoint>,
    pub hit_objects: Vec<HitObject>,
    /// For each object in file order, its index in `hit_objects` (stable creates objects in file order, then sorts them in).
    pub file_order: Vec<usize>,
    /// `[Events]` break periods `2,start,end` of the .osu; stable drops breaks shorter than 650 ms at load time.
    pub breaks: Vec<(i32, i32)>,
    /// Seconds from the first object to the last object's start (a hold's end), minus every listed break, integer-divided like stable.
    pub drain_length: i32,
    /// The same up to the last object's end (a spinner's / hold's end): song select's `drain` search filter takes the larger.
    pub real_drain_length: i32,
    /// Start of the last object (a spinner's / hold's end), ms: stable's total length.
    pub total_length: i32,
    /// Lines in `[HitObjects]` the header pass read (stable's object count for the difficulty multiplier).
    pub object_count: i32,
    /// Circles, sliders (holds count here) and spinners the header pass counted (song select's numbers).
    pub header_counts: [i32; 3],
    /// The map has a `[Colours]` section: when beatmap skins are honoured its Combo1-8 replace the skin's (even if it lists none).
    pub has_colours: bool,
    /// A colour line could not be read: the load fails when beatmap skins are honoured.
    pub colour_error: bool,
    /// Background / video events in order (the gameplay background is the last image that loads).
    pub event_images: Vec<EventImage>,
    /// Why stable's loader would refuse the map ("can't load beatmap"); the objects are cleared then.
    pub load_error: Option<String>,
    /// Target Practice's circles (`target::generate`) replaced the objects; None for a normal map.
    pub target: Option<std::sync::Arc<target::Target>>,
    /// The editor's View > Stacking is off: nothing is stacked.
    pub stacking_off: bool,
}

/// A `Background` / `Video` event line.
#[derive(Debug, Clone, PartialEq)]
pub struct EventImage {
    pub file: String,
    pub video: bool,
    /// Offset of the sprite from the screen centre; `(1, 1)` = none. `None`: unreadable, which fails the load if the file loads.
    pub offset: Option<(i32, i32)>,
}

/// Reads a .osu (lenient like stable: what the loader cannot read is skipped, or recorded in `load_error`).
pub fn parse(text: &str) -> Beatmap {
    parse_with(text, &Load::default())
}

/// `parse` with Hard Rock, which mirrors the playfield vertically while the map is read (y -> 384 - y for objects and slider
/// points), as stable applies it.
pub fn parse_mods(text: &str, hard_rock: bool) -> Beatmap {
    parse_with(
        text,
        &Load {
            hard_rock,
            storyboard: None,
        },
    )
}

/// How a map is loaded for play.
#[derive(Default, Clone, Copy)]
pub struct Load<'a> {
    pub hard_rock: bool,
    /// the .osb next to the map: read after the .osu by the object pass (its events can fail the load too)
    pub storyboard: Option<&'a str>,
}

/// Only the header pass (what song select lists a map by: general, metadata, difficulty, timing points, background, header counts
/// and lengths), as stable reads a map's headers when it processes a folder; no objects, colours or storyboard.
pub fn parse_headers(text: &str) -> Beatmap {
    let mut bm = Beatmap {
        format_version: 14,
        ..Default::default()
    };
    loader::header_pass(&mut bm, text);
    bm
}

pub fn parse_with(text: &str, load: &Load) -> Beatmap {
    let mut bm = Beatmap {
        format_version: 14,
        ..Default::default()
    };
    loader::header_pass(&mut bm, text);
    loader::object_pass(&mut bm, text, load.storyboard, load.hard_rock);
    bm
}

/// Walk the timing points backwards; each uninherited span (and the first point) counts its beat length for
/// its duration up to `total` ms. Returns rounded (min, max, most common) BPM (stable's `BeatsPerMinuteRange`).
pub fn bpm_range(tps: &[TimingPoint], total: f64) -> (f64, f64, f64) {
    let (mut lo, mut hi, mut end, mut bl) = (f64::MAX, f64::MIN, total, 0.0);
    let mut dur: Vec<(f64, i64)> = vec![];
    for (i, tp) in tps.iter().enumerate().rev() {
        if tp.uninherited {
            bl = tp.beat_length
        }
        if bl != 0.0 && tp.time <= end && (tp.uninherited || i == 0) {
            lo = lo.min(bl);
            hi = hi.max(bl);
            let d = (end - if i == 0 { 0.0 } else { tp.time }) as i64;
            match dur.iter_mut().find(|e| e.0 == bl) {
                Some(e) => e.1 += d,
                None => dur.push((bl, d)),
            }
            end = tp.time;
        }
    }
    if dur.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let common = dur
        .iter()
        .fold((0.0, 0i64), |a, e| if e.1 > a.1 { *e } else { a })
        .0;
    (
        (60000.0 / hi).round_ties_even(),
        (60000.0 / lo).round_ties_even(),
        (60000.0 / common).round_ties_even(),
    )
}

impl Beatmap {
    /// Stable's play-mode loader ends every spinner at most 50 ms before the end of the track. Returns whether anything changed.
    pub fn clamp_spinner_ends(&mut self, audio_length_ms: i32) -> bool {
        let mut changed = false;
        for h in &mut self.hit_objects {
            if let Kind::Spinner { end_time } = &mut h.kind {
                if *end_time > audio_length_ms - 50 {
                    *end_time = audio_length_ms - 50;
                    changed = true
                }
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline() {
        let bm = parse("osu file format v14\n[Metadata]\nTitle:T\n[Difficulty]\nSliderMultiplier:1.4\n[TimingPoints]\n1000,500,4,1,0,60,1,0\n[HitObjects]\n256,192,1000,5,0,0:0:0:0:\n100,100,2000,2,0,B|200:100,1,100\n256,192,3000,8,0,4000\n");
        assert_eq!(bm.format_version, 14);
        assert_eq!(bm.metadata["Title"], "T");
        assert_eq!(bm.timing_points[0].beat_length, 500.0);
        assert_eq!(bm.hit_objects.len(), 3);
        assert!(bm.hit_objects[0].new_combo);
        assert_eq!(bm.hit_objects[2].kind, Kind::Spinner { end_time: 4000 });
    }

    #[test]
    fn quirks() {
        let bm = parse("osu file format v12\n[Difficulty]\nOverallDifficulty:7\nSliderMultiplier:9\n[TimingPoints]\n500,400\n[HitObjects]\n600,-5,0,21,0\n 1,1,1,1,0\n1,1,1,2,0,B|3:4,2,100,2|4,1:2|3:4\n");
        assert_eq!(bm.difficulty["OverallDifficulty"], 7.0);
        assert_eq!(bm.difficulty["ApproachRate"], 7.0); // AR falls back to OD
        assert_eq!(bm.difficulty["SliderMultiplier"], 3.6);
        assert_eq!(bm.timing_points[0].meter, 4);
        assert_eq!(bm.hit_objects.len(), 2); // the indented line is skipped
        let o = &bm.hit_objects[0];
        assert_eq!((o.x, o.y, o.combo_skip), (512, 0, 1));
        let Kind::Slider {
            edge_hitsounds,
            edge_sets,
            curve_type,
            ..
        } = &bm.hit_objects[1].kind
        else {
            panic!()
        };
        assert_eq!(
            (*curve_type, edge_hitsounds.clone(), edge_sets.len()),
            ('B', vec![2, 4, 0], 3)
        );
    }

    #[test]
    fn header_pass_stops_at_an_unreadable_value() {
        // before v13 difficulty values are whole bytes: "7.9" stops the header pass, so nothing after it is read
        let bm = parse("osu file format v12\n[Difficulty]\nHPDrainRate:6\nOverallDifficulty:7.9\nCircleSize:4\n[TimingPoints]\n500,400\n[HitObjects]\n1,1,1,1,0\n");
        assert_eq!(
            (
                bm.difficulty.get("HPDrainRate"),
                bm.difficulty.get("OverallDifficulty"),
                bm.difficulty.get("CircleSize")
            ),
            (Some(&6.0), None, None)
        );
        assert!(bm.timing_points.is_empty());
        assert_eq!(bm.hit_objects.len(), 1); // the object pass is separate
                                             // a three-field timing line indexes a missing field: same
        assert_eq!(
            parse("osu file format v14\n[TimingPoints]\n0,500,4,1\n100,500,4\n200,500,4,1\n")
                .timing_points
                .len(),
            1
        );
        // single precision difficulty, like stable's fields
        assert_eq!(
            parse("osu file format v14\n[Difficulty]\nOverallDifficulty:8.3\n").difficulty
                ["OverallDifficulty"],
            8.3f32 as f64
        );
    }

    #[test]
    fn object_pass_errors_fail_the_map() {
        for bad in [
            "1,1,1,2,0,L|3:4|5:6,10000,100",
            "1,1,1,1.0,0",
            "1,1,1,1,0,0",
            "1,1,1,2,0,L|3:4|,1,100",
            "1,1,1,8,0,2000,",
            "1,1,1,2,0,L|3:4,1,100,0|0,0:0|0:0,",
        ] {
            let bm = parse(&format!(
                "osu file format v14\n[HitObjects]\n0,0,0,1,0\n{bad}\n"
            ));
            assert!(
                bm.load_error.is_some() && bm.hit_objects.is_empty(),
                "{bad}"
            );
        }
        assert!(parse("osu file format v14\n[Events]\n2,100,abc\n")
            .load_error
            .is_some());
        assert!(parse("osu file format v14\n[Variables]\n$a=1\n$a=2\n")
            .load_error
            .is_some());
        // unknown event types and unknown object types are only skipped
        let ok =
            parse("osu file format v14\n[Events]\nFoo,1,2\n[HitObjects]\n0,0,0,16,0\n0,0,5,1,0\n");
        assert!(ok.load_error.is_none() && ok.hit_objects.len() == 1);
        // a colour it cannot read only matters when beatmap skins are used
        let c = parse("osu file format v14\n[Colours]\nCombo1 : 1,2\n[HitObjects]\n0,0,0,1,0\n");
        assert!(c.colour_error && c.load_error.is_none() && c.has_colours);
    }

    #[test]
    fn objects_are_sorted_and_combos_forced() {
        let bm = parse("osu file format v14\n[HitObjects]\n0,0,500,1,0\n0,0,100,1,0\n1,1,100,1,0\n0,0,200,12,0,300\n0,0,400,1,0\n0,0,600,128,0,700:0:0:0:0:\n");
        assert_eq!(
            bm.hit_objects
                .iter()
                .map(|h| (h.time, h.x))
                .collect::<Vec<_>>(),
            vec![(100, 0), (100, 1), (200, 256), (400, 0), (500, 0), (600, 0)]
        );
        // first object in the file and the one added after the spinner (file order) start new combos; the spinner keeps its bit
        assert_eq!(
            bm.hit_objects
                .iter()
                .map(|h| h.new_combo)
                .collect::<Vec<_>>(),
            vec![false, false, true, true, true, false]
        );
    }

    #[test]
    fn loader_rules() {
        let bm = parse("osu file format v14\n[General]\nSampleSet: Drum\nSampleVolume: 70\n[Events]\n0,0,\"a.jpg\"\n0,0,\"b.jpg\"\n2,100,700\n2,1000,2000\n[TimingPoints]\n1000,500\n2000,-50,0,0,0,0,2,0\n500,500,4,1,0,0,1,0\n[HitObjects]\n0,0,0,1,0\n0,0,1000,8,0,2000\n0,0,3000,1,0\n0,0,9000,128,0,9500:0:0:0:0:\n");
        // two-field point: beatmap sample set, volume 100; None -> Soft; meter 0 -> 4; inherited unless the flag starts with '1'
        assert_eq!(
            bm.timing_points
                .iter()
                .map(|t| (t.time, t.sample_set, t.volume, t.meter, t.uninherited))
                .collect::<Vec<_>>(),
            vec![
                (500.0, 1, 0, 4, true),
                (1000.0, 3, 100, 4, true),
                (2000.0, 2, 0, 4, false)
            ]
        );
        assert_eq!(bm.background.as_deref(), Some("b.jpg"));
        assert_eq!(bm.breaks, vec![(1000, 2000)]); // 600 ms break dropped, but counted for drain
        assert_eq!(bm.drain_length, (9500 - 1600) / 1000);
        assert!(bm.real_drain_length >= bm.drain_length);
        assert_eq!(
            bm.hit_objects
                .iter()
                .map(|h| h.new_combo)
                .collect::<Vec<_>>(),
            vec![true, false, true, false]
        );
        let hr = parse_mods(
            "osu file format v14\n[HitObjects]\n10,100,0,1,0\n10,100,0,2,0,L|20:150.5,1,50\n",
            true,
        );
        assert_eq!(hr.hit_objects[0].y, 284);
        let Kind::Slider { points, .. } = &hr.hit_objects[1].kind else {
            panic!()
        };
        assert_eq!(points[0], (20, 233)); // 384 - 150.5 truncated
    }

    #[test]
    fn spinners_end_before_the_track() {
        let mut bm = parse(
            "osu file format v14\n[HitObjects]\n256,192,1000,12,0,9000\n256,192,10000,12,0,10500\n",
        );
        assert!(bm.clamp_spinner_ends(10000));
        assert_eq!(
            bm.hit_objects
                .iter()
                .map(|h| h.kind.clone())
                .collect::<Vec<_>>(),
            vec![
                Kind::Spinner { end_time: 9000 },
                Kind::Spinner { end_time: 9950 }
            ]
        );
        assert!(!bm.clamp_spinner_ends(10000));
    }
}
