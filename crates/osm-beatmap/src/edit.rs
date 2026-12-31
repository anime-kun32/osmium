//! What the beatmap editor needs from the map: beat snapping on the timing points, the editor's own settings, and stable's .osu writer
//! (the save that rewrites the whole file from the map in memory).
use crate::{slider::beat_length_at, Beatmap, HitObject, Kind, TimingPoint};

/// The offset of the uninherited point in effect at `time`; for the first one, moved back by whole beats to at or below 0.
pub fn beat_offset_near_zero(tps: &[TimingPoint], time: f64) -> f64 {
    let Some(i) = tps
        .iter()
        .rposition(|t| t.uninherited && t.time <= time)
        .or((!tps.is_empty()).then_some(0))
    else {
        return 0.0;
    };
    let (bl, mut off) = (tps[i].beat_length, tps[i].time);
    if i == 0 && bl > 0.0 {
        while off > 0.0 {
            off -= bl
        }
    }
    off
}

/// `time` snapped to the 1/`divisor` beat grid of the timing point in effect at `original` (stable's beat snap): the nearer grid line
/// (ties go up), or, when `time` moved away from `original` and `original` sits on one of the two lines around `time`, the other one.
/// No timing: `time` as is.
pub fn beat_snap(tps: &[TimingPoint], time: f64, divisor: i32, original: f64) -> i32 {
    if tps.is_empty() {
        return time as i32;
    }
    let off = beat_offset_near_zero(tps, original);
    let step = beat_length_at(tps, original, false) / divisor as f64;
    let n = if time - off < 0.0 {
        ((time - off) / step) as i32 - 1
    } else {
        ((time - off) / step) as i32
    };
    let (lo, hi) = (
        (n as f64 * step + off) as i32,
        ((n + 1) as f64 * step + off) as i32,
    );
    if original != time {
        if lo as f64 == original {
            return hi;
        }
        if hi as f64 == original {
            return lo;
        }
    }
    if time - (lo as f64) < hi as f64 - time {
        lo
    } else {
        hi
    }
}

/// .NET's general number format ("G", `digits` significant digits: 15 for a double, 7 for a float), as stable writes numbers.
pub fn dotnet_g(v: f64, digits: usize) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    if v == 0.0 {
        return "0".into();
    }
    let s = format!("{:.*e}", digits - 1, v);
    let (mant, exp) = s.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let neg = mant.starts_with('-');
    let ds: String = mant.chars().filter(char::is_ascii_digit).collect();
    let ds = ds.trim_end_matches('0');
    let ds = if ds.is_empty() { "0" } else { ds };
    let mut out = String::from(if neg { "-" } else { "" });
    if exp <= -5 || exp >= digits as i32 {
        out.push_str(&ds[..1]);
        if ds.len() > 1 {
            out.push('.');
            out.push_str(&ds[1..])
        }
        out.push_str(&format!(
            "E{}{:02}",
            if exp < 0 { '-' } else { '+' },
            exp.abs()
        ));
    } else if exp < 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-exp - 1) as usize));
        out.push_str(ds);
    } else {
        let int_len = exp as usize + 1;
        if ds.len() <= int_len {
            out.push_str(ds);
            out.extend(std::iter::repeat_n('0', int_len - ds.len()))
        } else {
            out.push_str(&ds[..int_len]);
            out.push('.');
            out.push_str(&ds[int_len..])
        }
    }
    out
}

fn g7(v: f64) -> String {
    dotnet_g(v as f32 as f64, 7)
}
fn g15(v: f64) -> String {
    dotnet_g(v, 15)
}

/// The editor's settings a map carries (`[Editor]`, older maps `EditorBookmarks` / `EditorDistanceSpacing` in `[General]`); a key the
/// map doesn't have stays None (the editor then keeps the game's setting).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EditorSettings {
    pub bookmarks: Vec<i32>,
    pub distance_spacing: Option<f64>,
    pub beat_divisor: Option<i32>,
    pub grid_size: Option<i32>,
    pub timeline_zoom: Option<f32>,
}

pub fn read_editor_settings(src: &str) -> EditorSettings {
    let mut e = EditorSettings::default();
    let mut section = "";
    for line in src.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            section = &line[1..line.len() - 1];
            continue;
        }
        if section != "General" && section != "Editor" {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let v = v.trim();
        match (section, k.trim()) {
            ("General", "EditorBookmarks") | ("Editor", "Bookmarks") => {
                for b in v.split(',').filter_map(|s| s.trim().parse().ok()) {
                    if !e.bookmarks.contains(&b) {
                        e.bookmarks.push(b)
                    }
                }
            }
            ("General", "EditorDistanceSpacing") | ("Editor", "DistanceSpacing") => {
                e.distance_spacing = v.parse().ok().or(e.distance_spacing)
            }
            ("Editor", "BeatDivisor") => e.beat_divisor = v.parse().ok().or(e.beat_divisor),
            ("Editor", "GridSize") => e.grid_size = v.parse().ok().or(e.grid_size),
            ("Editor", "TimelineZoom") | ("General", "TimelineZoom") => {
                e.timeline_zoom = v.parse().ok().or(e.timeline_zoom)
            }
            _ => {}
        }
    }
    e
}

/// The lines of section `name` in the .osu text as they are (blank lines dropped).
fn section_lines<'a>(src: &'a str, name: &str) -> Option<Vec<&'a str>> {
    let mut found = None::<Vec<&str>>;
    let mut inside = false;
    for line in src.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            inside = &t[1..t.len() - 1] == name;
            if inside && found.is_none() {
                found = Some(vec![])
            }
            continue;
        }
        if inside && !t.is_empty() {
            found.as_mut().unwrap().push(line.trim_end())
        }
    }
    found
}

const SAMPLE_SET_NAMES: [&str; 4] = ["None", "Normal", "Soft", "Drum"];

/// One `[HitObjects]` line as stable writes it (None: not written, a slider without length).
pub fn object_line(h: &HitObject) -> Option<String> {
    let s = &h.sample;
    let sample = format!(
        "{}:{}:{}:{}:{}",
        s.normal_set, s.addition_set, s.custom_index, s.volume, s.filename
    );
    let (kind, extra) = match &h.kind {
        Kind::Circle => (1, format!(",{sample}")),
        Kind::Spinner { end_time } => (8, format!(",{end_time},{sample}")),
        Kind::Hold { end_time } => (128, format!(",{end_time}:{sample}")),
        Kind::Slider {
            curve_type,
            points,
            slides,
            length,
            edge_hitsounds,
            edge_sets,
        } => {
            if *length == 0.0 {
                return None;
            }
            // stable's control points start at the head (added when the file's first point isn't it); it writes the ones after it
            let pts = if points.first() == Some(&(h.x, h.y)) {
                &points[1..]
            } else {
                &points[..]
            };
            let pts: Vec<String> = pts.iter().map(|p| format!("{}:{}", p.0, p.1)).collect();
            let mut e = format!(",{curve_type}|{},{slides},{}", pts.join("|"), g15(*length));
            if !edge_hitsounds.is_empty() {
                let sounds: Vec<String> = edge_hitsounds.iter().map(i32::to_string).collect();
                let sets: Vec<String> = edge_sets.iter().map(|(a, b)| format!("{a}:{b}")).collect();
                e += &format!(",{},{},{sample}", sounds.join("|"), sets.join("|"));
            }
            (2, e)
        }
    };
    let ty = kind | if h.new_combo { 4 } else { 0 } | (h.combo_skip & 7) << 4;
    Some(format!(
        "{},{},{},{ty},{}{extra}",
        h.x, h.y, h.time, h.hitsound
    ))
}

/// What a save writes besides the map: the editor settings, the preview point and the track length (objects starting outside
/// 0..=length are left out, as stable does; None: no limit).
pub struct SaveInfo<'a> {
    pub editor: &'a EditorSettings,
    pub distance_spacing: f64,
    pub beat_divisor: i32,
    pub grid_size: i32,
    pub timeline_zoom: f32,
    pub audio_length: Option<i32>,
}

/// The .osu text stable's editor saves for `bm` (`src`: the text it was loaded from, for what the port keeps verbatim).
/// shortcut: [Events] and [Colours] are copied from `src` (stable writes them back from its own event / colour lists, the same
/// content in a normalised form); the .osb is left alone (stable rewrites it, or deletes it when nothing needs it), until the editor
/// edits storyboards.
pub fn write_osu(bm: &Beatmap, src: &str, info: &SaveInfo) -> String {
    let g = |k: &str| bm.general.get(k).map(|v| v.trim());
    let gi = |k: &str, d: i32| g(k).and_then(|v| v.parse::<i32>().ok()).unwrap_or(d);
    let gb = |k: &str, d: bool| g(k).and_then(|v| v.chars().next()).map_or(d, |c| c == '1');
    let m = |k: &str| bm.metadata.get(k).map_or("", |v| v.as_str());
    let d = |k: &str, def: f64| bm.difficulty.get(k).copied().unwrap_or(def);
    let mut o: Vec<String> = vec![];
    o.push("osu file format v14".into());
    o.push(String::new());
    o.push("[General]".into());
    o.push(format!(
        "AudioFilename: {}",
        g("AudioFilename").map_or("", |a| a.rsplit(['/', '\\']).next().unwrap_or(a))
    ));
    o.push(format!("AudioLeadIn: {}", gi("AudioLeadIn", 0)));
    o.push(format!("PreviewTime: {}", gi("PreviewTime", -1)));
    o.push(format!("Countdown: {}", gi("Countdown", 1)));
    let set = g("SampleSet").map_or(1, |v| {
        SAMPLE_SET_NAMES
            .iter()
            .position(|n| n.eq_ignore_ascii_case(v))
            .map(|i| i as i32)
            .or_else(|| v.parse().ok())
            .unwrap_or(1)
    });
    o.push(format!(
        "SampleSet: {}",
        SAMPLE_SET_NAMES.get(set as usize).unwrap_or(&"None")
    ));
    o.push(format!(
        "StackLeniency: {}",
        g7(g("StackLeniency")
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(0.7)
            .clamp(0.0, 1.0) as f64)
    ));
    let mode = gi("Mode", 0);
    o.push(format!("Mode: {mode}"));
    o.push(format!(
        "LetterboxInBreaks: {}",
        gb("LetterboxInBreaks", false) as i32
    ));
    if !gb("StoryFireInFront", true) {
        o.push("StoryFireInFront: 0".into())
    }
    if gb("UseSkinSprites", false) {
        o.push("UseSkinSprites: 1".into())
    }
    if gb("AlwaysShowPlayfield", false) {
        o.push("AlwaysShowPlayfield: 1".into())
    }
    match g("OverlayPosition").map(str::to_ascii_lowercase).as_deref() {
        Some("below" | "1") => o.push("OverlayPosition: Below".into()),
        Some("above" | "2") => o.push("OverlayPosition: Above".into()),
        _ => {}
    }
    if let Some(s) = g("SkinPreference").filter(|s| !s.is_empty()) {
        o.push(format!("SkinPreference:{s}"))
    }
    if gb("EpilepsyWarning", false) {
        o.push("EpilepsyWarning: 1".into())
    }
    let co = gi("CountdownOffset", 0).clamp(0, 3);
    if co > 0 {
        o.push(format!("CountdownOffset: {co}"))
    }
    if mode == 3 {
        o.push(format!(
            "SpecialStyle: {}",
            gb("SpecialStyle", false) as i32
        ))
    }
    o.push(format!(
        "WidescreenStoryboard: {}",
        gb("WidescreenStoryboard", false) as i32
    ));
    if gb("SamplesMatchPlaybackRate", false) {
        o.push("SamplesMatchPlaybackRate: 1".into())
    }
    o.push(String::new());
    o.push("[Editor]".into());
    if !info.editor.bookmarks.is_empty() {
        o.push(format!(
            "Bookmarks: {}",
            info.editor
                .bookmarks
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ))
    }
    o.push(format!("DistanceSpacing: {}", g15(info.distance_spacing)));
    o.push(format!("BeatDivisor: {}", info.beat_divisor));
    o.push(format!("GridSize: {}", info.grid_size));
    o.push(format!("TimelineZoom: {}", g7(info.timeline_zoom as f64)));
    o.push(String::new());
    o.push("[Metadata]".into());
    for k in [
        "Title",
        "TitleUnicode",
        "Artist",
        "ArtistUnicode",
        "Creator",
        "Version",
        "Source",
        "Tags",
    ] {
        o.push(format!("{k}:{}", m(k)))
    }
    o.push(format!(
        "BeatmapID:{}",
        m("BeatmapID").trim().parse::<i32>().unwrap_or(0)
    ));
    o.push(format!(
        "BeatmapSetID:{}",
        m("BeatmapSetID").trim().parse::<i32>().unwrap_or(-1)
    ));
    o.push(String::new());
    o.push("[Difficulty]".into());
    o.push(format!("HPDrainRate:{}", g7(d("HPDrainRate", 5.0))));
    o.push(format!("CircleSize:{}", g7(d("CircleSize", 5.0))));
    let od = d("OverallDifficulty", 5.0);
    o.push(format!("OverallDifficulty:{}", g7(od)));
    o.push(format!("ApproachRate:{}", g7(d("ApproachRate", od))));
    o.push(format!(
        "SliderMultiplier:{}",
        g15(d("SliderMultiplier", 1.4))
    ));
    o.push(format!("SliderTickRate:{}", g15(d("SliderTickRate", 1.0))));
    o.push(String::new());
    o.push("[Events]".into());
    match section_lines(src, "Events") {
        // (the break periods are the map's: written under their header, or at the end of a section without one)
        Some(ls) => {
            let is_break = |l: &str| {
                l.split(',')
                    .next()
                    .is_some_and(|t| t == "2" || t.eq_ignore_ascii_case("Break"))
            };
            let breaks = bm.breaks.iter().map(|b| format!("2,{},{}", b.0, b.1));
            let header = ls.iter().any(|l| *l == "//Break Periods");
            for l in ls.into_iter().filter(|l| !is_break(l)) {
                o.push(l.into());
                if l == "//Break Periods" {
                    o.extend(breaks.clone())
                }
            }
            if !header {
                o.extend(breaks)
            }
        }
        None => {
            o.push("//Background and Video events".into());
            o.push("//Break Periods".into());
            for b in &bm.breaks {
                o.push(format!("2,{},{}", b.0, b.1))
            }
            for (i, n) in ["Background", "Fail", "Pass", "Foreground"]
                .iter()
                .enumerate()
            {
                o.push(format!("//Storyboard Layer {i} ({n})"))
            }
            o.push("//Storyboard Sound Samples".into());
        }
    }
    o.push(String::new());
    if !bm.timing_points.is_empty() {
        o.push("[TimingPoints]".into());
        for t in bm.timing_points.iter().filter(|t| t.beat_length != 0.0) {
            o.push(format!(
                "{},{},{},{},{},{},{},{}",
                g15(t.time),
                g15(t.beat_length),
                t.meter,
                t.sample_set,
                t.sample_index,
                t.volume,
                t.uninherited as i32,
                t.effects
            ));
        }
        // (the timing list ends in its own line break before WriteLine's)
        o.push(String::new());
    }
    if bm.has_colours {
        o.push(String::new());
        o.push("[Colours]".into());
        // the eight combo colours first (stable keeps them in that order), then the others in file order
        let lines = section_lines(src, "Colours").unwrap_or_default();
        let key = |l: &str| l.split_once(':').map(|(k, _)| k.trim().to_string());
        let mut keys: Vec<String> = (1..=8)
            .map(|i| format!("Combo{i}"))
            .filter(|k| bm.colours.contains_key(k))
            .collect();
        for l in &lines {
            if let Some(k) = key(l) {
                if !keys.contains(&k) && bm.colours.contains_key(&k) {
                    keys.push(k)
                }
            }
        }
        for k in keys {
            let c = bm.colours[&k];
            o.push(format!("{k} : {},{},{}", c.0, c.1, c.2))
        }
    }
    o.push(String::new());
    o.push("[HitObjects]".into());
    for h in &bm.hit_objects {
        if h.time < 0 || info.audio_length.is_some_and(|l| h.time > l) {
            continue;
        }
        if let Some(l) = object_line(h) {
            o.push(l)
        }
    }
    let mut s = o.join("\r\n");
    s.push_str("\r\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dotnet_numbers() {
        assert_eq!(dotnet_g(333.333333333333333, 15), "333.333333333333");
        assert_eq!(dotnet_g(1.4, 15), "1.4");
        assert_eq!(dotnet_g(-100.0, 15), "-100");
        assert_eq!(dotnet_g(0.7f32 as f64, 7), "0.7");
        assert_eq!(dotnet_g(1e20, 15), "1E+20");
        assert_eq!(dotnet_g(0.00001, 15), "1E-05");
        assert_eq!(dotnet_g(0.0001, 15), "0.0001");
        assert_eq!(dotnet_g(140.0, 15), "140");
    }

    #[test]
    fn snapping() {
        let tps = crate::parse("osu file format v14\n[TimingPoints]\n1000,500,4,1,0,100,1,0\n")
            .timing_points;
        // the first point's grid reaches back below zero: 0, 500, 1000 ...
        assert_eq!(beat_snap(&tps, 1240.0, 1, 1240.0), 1000);
        assert_eq!(beat_snap(&tps, 1250.0, 1, 1250.0), 1500);
        assert_eq!(beat_snap(&tps, 1130.0, 4, 1130.0), 1125);
        // moving away from a grid line steps to the next one
        assert_eq!(beat_snap(&tps, 1010.0, 1, 1000.0), 1500);
        assert_eq!(beat_snap(&tps, 990.0, 1, 1000.0), 500);
    }

    #[test]
    fn writes_what_it_reads() {
        let src = "osu file format v14\r\n\r\n[General]\r\nAudioFilename: audio.mp3\r\nPreviewTime: 1234\r\nSampleSet: Soft\r\n\r\n[Editor]\r\nBookmarks: 100,200\r\n\r\n[Metadata]\r\nTitle:T\r\nCreator:me\r\nVersion:Hard\r\n\r\n[Difficulty]\r\nHPDrainRate:6\r\nCircleSize:4.2\r\nOverallDifficulty:8\r\nApproachRate:9\r\nSliderMultiplier:1.8\r\nSliderTickRate:1\r\n\r\n[Events]\r\n//Background and Video events\r\n0,0,\"bg.jpg\",0,0\r\n//Break Periods\r\n\r\n[TimingPoints]\r\n1000,333.333333333333,4,2,0,70,1,0\r\n2000,-50,4,2,0,70,0,1\r\n\r\n[Colours]\r\nSliderBorder : 1,2,3\r\nCombo2 : 4,5,6\r\nCombo1 : 7,8,9\r\n\r\n[HitObjects]\r\n256,192,1000,5,2,0:0:0:0:\r\n100,100,1500,6,0,B|200:100|200:100|300:50,2,250\r\n100,100,2500,2,0,L|200:100,1,100,2|0,1:2|0:0,0:0:0:0:\r\n256,192,3000,12,0,4000,0:0:0:0:\r\n";
        let bm = crate::parse(src);
        let ed = read_editor_settings(src);
        assert_eq!(ed.bookmarks, [100, 200]);
        let out = write_osu(
            &bm,
            src,
            &SaveInfo {
                editor: &ed,
                distance_spacing: 0.8,
                beat_divisor: 4,
                grid_size: 32,
                timeline_zoom: 1.0,
                audio_length: None,
            },
        );
        let back = crate::parse(&out);
        assert_eq!(back.hit_objects, bm.hit_objects);
        assert_eq!(back.timing_points, bm.timing_points);
        assert_eq!(back.colours, bm.colours);
        assert!(out.contains("SampleSet: Soft\r\n"));
        assert!(out
            .contains("[Colours]\r\nCombo1 : 7,8,9\r\nCombo2 : 4,5,6\r\nSliderBorder : 1,2,3\r\n"));
        assert!(out.contains("2000,-50,4,2,0,70,0,1\r\n\r\n\r\n[Colours]"));
        assert!(out.contains("100,100,1500,6,0,B|200:100|200:100|300:50,2,250\r\n"));
        assert!(out.contains("0,0,\"bg.jpg\",0,0\r\n//Break Periods\r\n"));
    }
}
