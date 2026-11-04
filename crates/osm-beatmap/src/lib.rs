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
    /// `[Events]` break periods `2,start,end` (raw file values)
    pub breaks: Vec<(i32, i32)>,
}

fn kv(line: &str) -> Option<(&str, &str)> {
    let (k, v) = line.split_once(':')?;
    Some((k.trim(), v.trim()))
}

fn timing(line: &str) -> Option<TimingPoint> {
    let f: Vec<&str> = line.split(',').map(str::trim).collect();
    if f.len() < 2 {
        return None;
    }
    // stable: 2 fields = time,beatLength only; 3+ reads the rest with defaults
    let n = |i: usize, d: i32| f.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    Some(TimingPoint {
        time: f[0].parse().ok()?,
        beat_length: f[1].parse().ok()?,
        meter: n(2, 4),
        sample_set: n(3, 0),
        sample_index: n(4, 0),
        volume: n(5, 100),
        uninherited: n(6, 1) != 0,
        effects: n(7, 0),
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

fn hit_object(line: &str) -> Option<HitObject> {
    let f: Vec<&str> = line.trim().split(',').collect();
    if f.len() < 5 {
        return None;
    }
    let p = |i: usize| f.get(i).and_then(|s| s.trim().parse::<f64>().ok()).map(|v| v as i32);
    let ty = p(3)?;
    let new_combo = ty & 4 != 0;
    let mut o = HitObject {
        x: coord(f[0])?,
        y: coord(f[1])?,
        time: p(2)?,
        new_combo,
        combo_skip: if new_combo { (ty >> 4) & 7 } else { 0 },
        hitsound: p(4)?,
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
                points.push((x.trim().parse::<f64>().ok()? as i32, y.trim().parse::<f64>().ok()? as i32));
            }
        }
        let slides = p(6)?;
        if slides > 9000 {
            return None; // stable throws "too many repeats"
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
pub fn parse(text: &str) -> Beatmap {
    let mut bm = Beatmap { format_version: 14, ..Default::default() };
    let mut section = "";
    for (i, raw) in text.lines().enumerate() {
        let raw = raw.trim_start_matches('\u{feff}');
        let line = raw.trim();
        if line.is_empty() || (section == "HitObjects" && raw.starts_with([' ', '_'])) || line.starts_with("//") {
            continue;
        }
        if i < 3 {
            if let Some(v) = line.strip_prefix("osu file format v") {
                bm.format_version = v.trim().parse().unwrap_or(14);
                continue;
            }
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = &line[1..line.len() - 1];
            continue;
        }
        match section {
            "General" => if let Some((k, v)) = kv(line) { bm.general.insert(k.into(), v.into()); },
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
                let c: Vec<u8> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                if c.len() >= 3 { bm.colours.insert(k.into(), (c[0], c[1], c[2])); }
            },
            "Events" => {
                let f: Vec<&str> = line.split(',').collect();
                if f.len() >= 3 && f[0] == "0" && f[1] == "0" && bm.background.is_none() {
                    bm.background = Some(f[2].trim_matches('"').to_string());
                }
                if f.len() >= 3 && (f[0] == "2" || f[0] == "Break") {
                    if let (Ok(a), Ok(b)) = (f[1].trim().parse(), f[2].trim().parse()) { bm.breaks.push((a, b)); }
                }
            }
            "TimingPoints" => bm.timing_points.extend(timing(line)),
            "HitObjects" => bm.hit_objects.extend(hit_object(line)),
            _ => {}
        }
    }
    bm.breaks.sort();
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
}
