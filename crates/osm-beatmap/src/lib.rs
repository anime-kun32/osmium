//! .osu parser. Format per stable's Beatmap writer.
pub mod curve;
pub mod difficulty;
pub mod judge;
pub mod score;
pub mod slider;
pub mod stacking;
pub mod storyboard;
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
    Spinner { end_time: i32 },
    Hold { end_time: i32 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct HitObject {
    pub x: i32,
    pub y: i32,
    pub time: i32,
    /// Effective flag: the file's bit, forced on for the first object and for the object after a spinner (stable's loader).
    pub new_combo: bool,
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
    pub background: Option<String>,
    pub timing_points: Vec<TimingPoint>,
    pub hit_objects: Vec<HitObject>,
    /// `[Events]` break periods `2,start,end`; stable drops breaks shorter than 650 ms at load time.
    pub breaks: Vec<(i32, i32)>,
    /// Seconds from the first object to the last object's start (a hold's end), minus every listed break, integer-divided like stable.
    pub drain_length: i32,
}

fn kv(line: &str) -> Option<(&str, &str)> {
    let (k, v) = line.split_once(':')?;
    Some((k.trim(), v.trim()))
}

/// Sample-set names of the `[General]` SampleSet key (None/Normal/Soft/Drum, or a number).
fn sample_set_value(s: &str) -> Option<i32> {
    match s {
        "None" => Some(0), "Normal" => Some(1), "Soft" => Some(2), "Drum" => Some(3), "All" => Some(-1),
        _ => s.parse().ok(),
    }
}

/// `default_set`, `custom` and `volume` are the beatmap-wide values in force when the line is read (two-field points
/// take the sample set and a volume of 100 from them, longer lines fall back to the sample volume only).
/// A sample set of None becomes Soft, as in stable's control point. Any unreadable number drops the whole point.
fn timing(line: &str, default_set: i32, custom: i32, sample_volume: i32) -> Option<TimingPoint> {
    let f: Vec<&str> = line.split(',').map(str::trim).collect();
    if f.len() < 2 {
        return None;
    }
    let soft = |s: i32| if s == 0 { 2 } else { s };
    let time = f[0].parse().ok()?;
    let beat_length = f[1].parse().ok()?;
    if f.len() == 2 {
        return Some(TimingPoint { time, beat_length, meter: 4, sample_set: soft(default_set), sample_index: custom, volume: 100, uninherited: true, effects: 0 });
    }
    let n = |i: usize, d: i32| -> Option<i32> { f.get(i).map_or(Some(d), |s| s.parse().ok()) };
    Some(TimingPoint {
        time,
        beat_length,
        meter: if f[2].starts_with('0') { 4 } else { f[2].parse().ok()? },
        sample_set: soft(f.get(3)?.parse().ok()?),
        sample_index: n(4, 0)?,
        volume: n(5, sample_volume)?.clamp(0, 100),
        uninherited: f.get(6).map_or(true, |s| s.starts_with('1')),
        effects: n(7, 0)?,
    })
}

fn sample(s: &str) -> Sample {
    let f: Vec<&str> = s.split(':').collect();
    let n = |i: usize| f.get(i).and_then(|x| x.trim().parse().ok()).unwrap_or(0);
    Sample {
        normal_set: n(0),
        addition_set: n(1),
        custom_index: n(2),
        volume: n(3).clamp(0, 100),
        filename: f.get(4).map(|x| x.to_string()).unwrap_or_default(),
    }
}

/// x/y are parsed as floats and clamped to 0..=512 like stable.
fn coord(s: &str) -> Option<i32> {
    Some(s.trim().parse::<f32>().ok()?.clamp(0.0, 512.0) as i32)
}

/// `flip` mirrors y (Hard Rock); `force_new_combo` is stable's rule for the first object and the one after a spinner.
fn hit_object(line: &str, flip: bool, force_new_combo: bool) -> Option<HitObject> {
    let f: Vec<&str> = line.trim().split(',').collect();
    if f.len() < 5 {
        return None;
    }
    let p = |i: usize| f.get(i).and_then(|s| s.trim().parse::<f64>().ok()).map(|v| v as i32);
    let int = |i: usize| f.get(i).and_then(|s| s.trim().parse::<i32>().ok());
    let ty = int(3)?;
    let new_combo = ty & 4 != 0;
    let y = coord(f[1])?;
    let mut o = HitObject {
        x: coord(f[0])?,
        y: if flip { 384 - y } else { y },
        time: p(2)?,
        new_combo: new_combo || (force_new_combo && ty & 8 == 0),
        combo_skip: if new_combo { (ty >> 4) & 7 } else { 0 },
        hitsound: int(4)?,
        sample: Sample::default(),
        kind: Kind::Circle,
    };
    let extras = |i: usize| f.get(i).filter(|s| !s.is_empty()).map(|s| sample(s));
    if ty & 1 != 0 {
        o.sample = extras(5).unwrap_or_default();
    } else if ty & 2 != 0 {
        let (mut curve_type, mut points) = ('C', vec![]);
        for t in f.get(5)?.split('|') {
            if t.len() == 1 {
                if "CBLP".contains(t) { curve_type = t.chars().next()?; }
            } else {
                let (x, y) = t.split_once(':')?;
                let y = y.trim().parse::<f64>().ok()?;
                points.push((x.trim().parse::<f64>().ok()? as i32, if flip { 384.0 - y } else { y } as i32));
            }
        }
        let slides = int(6)?;
        if slides > 9000 {
            return None; // shortcut: stable fails the whole map load with "too many repeats"; fix when the loader reports errors
        }
        let n = slides.max(0) as usize + 1;
        let mut edge_hitsounds: Vec<i32> = f.get(8).filter(|s| !s.is_empty()).map(|s| s.split('|').take(n).map(|v| v.parse().unwrap_or(0)).collect()).unwrap_or_default();
        if !edge_hitsounds.is_empty() { edge_hitsounds.resize(n, o.hitsound); }
        let mut edge_sets: Vec<(i32, i32)> = f.get(9).filter(|s| !s.is_empty()).map(|s| s.split('|').take(n).map(|v| { let (a, b) = v.split_once(':').unwrap_or((v, "0")); (a.parse().unwrap_or(0), b.parse().unwrap_or(0)) }).collect()).unwrap_or_default();
        if !edge_hitsounds.is_empty() { edge_sets.resize(n, (0, 0)); }
        o.sample = extras(10).unwrap_or_default();
        o.kind = Kind::Slider { curve_type, points, slides, length: f.get(7).and_then(|s| s.trim().parse().ok()).unwrap_or(0.0), edge_hitsounds, edge_sets };
    } else if ty & 8 != 0 {
        o.sample = extras(6).unwrap_or_default();
        o.kind = Kind::Spinner { end_time: p(5)? };
    } else if ty & 128 != 0 {
        // mania hold: "endTime:normalSet:additionSet:custom:volume:filename"
        let h = f.get(5).filter(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or_default();
        let (end, rest) = h.split_once(':').unwrap_or((&h, ""));
        o.sample = sample(rest);
        o.kind = Kind::Hold { end_time: end.trim().parse().unwrap_or(o.time) };
    } else {
        return None;
    }
    Some(o)
}

/// Lenient like stable: malformed lines are skipped, not fatal.
pub fn parse(text: &str) -> Beatmap { parse_mods(text, false) }

/// `hard_rock` mirrors the playfield vertically while reading (y -> 384 - y for objects and slider points), which is
/// how stable applies Hard Rock.
pub fn parse_mods(text: &str, hard_rock: bool) -> Beatmap {
    let mut bm = Beatmap { format_version: 14, ..Default::default() };
    let mut section = "";
    // beatmap-wide sample defaults seen so far, consumed by the timing points
    let (mut default_set, mut custom, mut sample_volume) = (1, 0, 100);
    // stable's drain length: first object time, last object time (a hold's end), sum of every listed break
    let (mut first, mut last, mut break_ms) = (-1i32, -1i32, 0i32);
    let mut lines = text.lines().map(|l| l.trim_start_matches('\u{feff}'));
    // only the very first line can carry the version; stable consumes it either way
    if let Some(v) = lines.next().and_then(|l| l.trim().strip_prefix("osu file format")) {
        bm.format_version = v.rsplit('v').next().and_then(|n| n.trim().parse().ok()).unwrap_or(14);
        if bm.format_version < 4 { custom = 1 }
    }
    for raw in lines {
        let line = raw.trim();
        // the object/event loader skips indented lines; the header reader only blank ones
        if line.is_empty() || (matches!(section, "HitObjects" | "Events" | "Colours") && raw.starts_with([' ', '_'])) || line.starts_with("//") {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let name = &line[1..line.len() - 1];
            // an unknown header leaves the current section in force
            if ["General", "Colours", "Editor", "Metadata", "TimingPoints", "Events", "HitObjects", "Difficulty", "Variables"].contains(&name) { section = name }
            continue;
        }
        match section {
            "General" => if let Some((k, v)) = kv(line) {
                match k {
                    "SampleSet" => if let Some(s) = sample_set_value(v) { default_set = s },
                    "CustomSamples" => custom = v.starts_with('1') as i32,
                    "SampleVolume" => if let Ok(n) = v.parse() { sample_volume = n },
                    _ => {}
                }
                bm.general.insert(k.into(), v.into());
            },
            "Metadata" => if let Some((k, v)) = kv(line) { bm.metadata.insert(k.into(), v.into()); },
            "Difficulty" => if let Some((k, v)) = kv(line) {
                if let Ok(v) = v.parse::<f64>() {
                    // stable: <v13 reads integers (byte.Parse); >=v13 floats; clamps per key
                    let v = match k {
                        "HPDrainRate" | "CircleSize" | "OverallDifficulty" | "ApproachRate" => {
                            let max = if k == "CircleSize" && bm.general.get("Mode").is_some_and(|m| m == "3") { 18.0 } else { 10.0 };
                            let v = if bm.format_version >= 13 { v } else { v.trunc() };
                            v.clamp(if max == 18.0 { 1.0 } else { 0.0 }, max)
                        }
                        "SliderMultiplier" => v.clamp(0.4, 3.6),
                        "SliderTickRate" => v.clamp(0.5, 8.0),
                        _ => v,
                    };
                    bm.difficulty.insert(k.into(), v);
                }
            },
            "Colours" => if let Some((k, v)) = kv(line) {
                // stable narrows each channel with a wrapping byte cast
                let c: Vec<u8> = v.split(',').filter_map(|x| x.trim().parse::<i32>().ok()).map(|x| x as u8).collect();
                if c.len() >= 3 { bm.colours.insert(k.into(), (c[0], c[1], c[2])); }
            },
            "Events" => {
                let f: Vec<&str> = line.split(',').collect();
                // the last background line wins; a storyboard sprite stands in when there is none
                if f.len() >= 3 && (f[0] == "0" || f[0] == "Background") {
                    bm.background = Some(f[2].trim_matches('"').to_string());
                } else if f.len() >= 4 && f[0].eq_ignore_ascii_case("Sprite") && bm.background.is_none() {
                    bm.background = Some(f[3].trim_matches('"').to_string());
                }
                if f.len() >= 3 && (f[0] == "2" || f[0] == "Break") {
                    if let (Ok(a), Ok(b)) = (f[1].trim().parse::<i32>(), f[2].trim().parse::<i32>()) {
                        break_ms += b - a;
                        if b - a >= 650 { bm.breaks.push((a, b)); }
                    }
                }
            }
            "TimingPoints" => bm.timing_points.extend(timing(line, default_set, custom, sample_volume)),
            "HitObjects" => {
                let f: Vec<&str> = line.split(',').collect();
                if let (Some(t), Some(ty)) = (f.get(2).and_then(|s| s.trim().parse::<f64>().ok()), f.get(3).and_then(|s| s.trim().parse::<i32>().ok())) {
                    if first == -1 { first = t as i32 }
                    match ty & 0x8B {
                        1 | 2 | 8 => last = t as i32,
                        128 => if let Some(e) = f.get(5).and_then(|s| s.split(':').next()).and_then(|s| s.trim().parse::<f64>().ok()) { last = e as i32 },
                        _ => {}
                    }
                }
                let force = bm.hit_objects.last().map_or(true, |h| matches!(h.kind, Kind::Spinner { .. }));
                bm.hit_objects.extend(hit_object(line, hard_rock, force));
            }
            _ => {}
        }
    }
    bm.breaks.sort();
    bm.drain_length = (last - first - break_ms) / 1000;
    // stable sorts control points by time, with the timing change first at equal times
    bm.timing_points.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal).then(b.uninherited.cmp(&a.uninherited)));
    if !bm.difficulty.contains_key("ApproachRate") {
        if let Some(&od) = bm.difficulty.get("OverallDifficulty") { bm.difficulty.insert("ApproachRate".into(), od); }
    }
    bm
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
        let bm = parse("osu file format v12\n[Difficulty]\nOverallDifficulty:7.9\nSliderMultiplier:9\n[TimingPoints]\n500,400\n[HitObjects]\n600,-5,0,21,0\n 1,1,1,1,0\n1,1,1,2,0,L|3:4|5:6,10000,100\n1,1,1,2,0,B|3:4,2,100,2|4,1:2|3:4\n");
        assert_eq!(bm.difficulty["OverallDifficulty"], 7.0); // <v13 truncates
        assert_eq!(bm.difficulty["ApproachRate"], 7.0); // AR falls back to OD
        assert_eq!(bm.difficulty["SliderMultiplier"], 3.6);
        assert_eq!(bm.timing_points[0].meter, 4);
        assert_eq!(bm.hit_objects.len(), 2); // indented line and >9000 repeats dropped
        let o = &bm.hit_objects[0];
        assert_eq!((o.x, o.y, o.combo_skip), (512, 0, 1));
        let Kind::Slider { edge_hitsounds, edge_sets, curve_type, .. } = &bm.hit_objects[1].kind else { panic!() };
        assert_eq!((*curve_type, edge_hitsounds.clone(), edge_sets.len()), ('B', vec![2, 4, 0], 3));
    }

    #[test]
    fn loader_rules() {
        let bm = parse("osu file format v14\n[General]\nSampleSet: Drum\nSampleVolume: 70\n[Events]\n0,0,\"a.jpg\"\n0,0,\"b.jpg\"\n2,100,700\n2,1000,2000\n[TimingPoints]\n1000,500\n2000,-50,0,0,0,0,2,0\n500,500,4,1,0,0,1,0\n[HitObjects]\n0,0,0,1,0\n0,0,1000,8,0,2000\n0,0,3000,1,0\n0,0,9000,128,0,9500:0:0:0:0:\n");
        // two-field point: beatmap sample set, volume 100; None -> Soft; meter 0 -> 4; inherited unless the flag starts with '1'
        assert_eq!(bm.timing_points.iter().map(|t| (t.time, t.sample_set, t.volume, t.meter, t.uninherited)).collect::<Vec<_>>(), vec![(500.0, 1, 0, 4, true), (1000.0, 3, 100, 4, true), (2000.0, 2, 0, 4, false)]);
        assert_eq!(bm.background.as_deref(), Some("b.jpg"));
        assert_eq!(bm.breaks, vec![(1000, 2000)]); // 600 ms break dropped, but counted for drain
        assert_eq!(bm.drain_length, (9500 - 0 - 1600) / 1000);
        assert_eq!(bm.hit_objects.iter().map(|h| h.new_combo).collect::<Vec<_>>(), vec![true, false, true, false]);
        let hr = parse_mods("osu file format v14\n[HitObjects]\n10,100,0,1,0\n10,100,0,2,0,L|20:150.5,1,50\n", true);
        assert_eq!(hr.hit_objects[0].y, 284);
        let Kind::Slider { points, .. } = &hr.hit_objects[1].kind else { panic!() };
        assert_eq!(points[0], (20, 233)); // 384 - 150.5 truncated
    }
}
