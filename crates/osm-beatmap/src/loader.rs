//! Reading a .osu the way stable does. Two passes over the file:
//! - the header pass (general, metadata, difficulty, timing points, the background name, break and drain totals) reads trimmed
//!   lines and simply stops at the first value it cannot read, keeping what it had;
//! - the object pass (colours, variables, events, hit objects) reads raw lines, skips indented ones, and any value it cannot
//!   read in a place without its own error handling fails the whole map (`Beatmap::load_error`).
//!
//! Numbers follow .NET's invariant parsing (surrounding whitespace, sign, exponent, `NaN`/`Infinity`) and its float to int
//! conversion (truncation, out-of-range values become `i32::MIN`).
use crate::{Beatmap, EventImage, HitObject, Kind, Sample, TimingPoint};

pub(crate) const GENERAL: i32 = 1;
pub(crate) const COLOURS: i32 = 2;
pub(crate) const EDITOR: i32 = 4;
pub(crate) const METADATA: i32 = 8;
pub(crate) const TIMING_POINTS: i32 = 16;
pub(crate) const EVENTS: i32 = 32;
pub(crate) const HIT_OBJECTS: i32 = 64;
pub(crate) const DIFFICULTY: i32 = 128;
pub(crate) const VARIABLES: i32 = 256;

/// Why a number could not be read: .NET throws a different exception for each, and some readers only catch the first.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum NumError {
    Format,
    Overflow,
}

/// The whitespace .NET's number parser skips around a number.
fn num_trim(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, '\t'..='\r' | ' '))
}

pub(crate) fn int(s: &str) -> Result<i32, NumError> {
    num_trim(s).parse::<i32>().map_err(|e| match e.kind() {
        std::num::IntErrorKind::PosOverflow | std::num::IntErrorKind::NegOverflow => {
            NumError::Overflow
        }
        _ => NumError::Format,
    })
}

pub(crate) fn double(s: &str) -> Result<f64, NumError> {
    let t = num_trim(s);
    // Rust also reads "inf", "nan" and friends; .NET only knows these exact symbols
    if t.bytes()
        .any(|b| b.is_ascii_alphabetic() && b != b'e' && b != b'E')
    {
        return match t {
            "NaN" => Ok(f64::NAN),
            "Infinity" | "+Infinity" => Ok(f64::INFINITY),
            "-Infinity" => Ok(f64::NEG_INFINITY),
            _ => Err(NumError::Format),
        };
    }
    let v: f64 = t.parse().map_err(|_| NumError::Format)?;
    if v.is_infinite() {
        Err(NumError::Overflow)
    } else {
        Ok(v)
    }
}

/// Parsed as a double and narrowed, like .NET Framework's single-precision parser.
pub(crate) fn float(s: &str) -> Result<f32, NumError> {
    let d = double(s)?;
    let f = d as f32;
    if f.is_infinite() && !d.is_infinite() {
        Err(NumError::Overflow)
    } else {
        Ok(f)
    }
}

fn byte(s: &str) -> Result<u8, NumError> {
    u8::try_from(int(s)?).map_err(|_| NumError::Overflow)
}

/// C#'s `(int)` of a floating value on x86: truncation, with NaN and out-of-range values giving `int.MinValue`.
pub(crate) fn trunc(x: f64) -> i32 {
    if x.is_nan() || x >= 2147483648.0 || x <= -2147483649.0 {
        i32::MIN
    } else {
        x as i32
    }
}

/// `Math.Max(lo, Math.Min(hi, v))` as .NET evaluates it (a NaN passes through).
fn clamp_net(v: f32, lo: f32, hi: f32) -> f32 {
    let m = if hi < v { hi } else { v };
    if lo > m {
        lo
    } else {
        m
    }
}

/// `Enum.Parse`: a name, a number or a comma-separated list of either (OR-ed), surrounding whitespace ignored.
fn parse_enum(names: &[(&str, i32)], s: &str) -> Option<i32> {
    let mut v = 0;
    for part in s.split(',') {
        let p = part.trim();
        v |= names
            .iter()
            .find(|n| n.0 == p)
            .map(|n| n.1)
            .or_else(|| p.parse().ok())?;
    }
    Some(v)
}

const SECTIONS: [(&str, i32); 10] = [
    ("Unknown", 0),
    ("General", GENERAL),
    ("Colours", COLOURS),
    ("Editor", EDITOR),
    ("Metadata", METADATA),
    ("TimingPoints", TIMING_POINTS),
    ("Events", EVENTS),
    ("HitObjects", HIT_OBJECTS),
    ("Difficulty", DIFFICULTY),
    ("Variables", VARIABLES),
];
const SAMPLE_SETS: [(&str, i32); 5] = [
    ("All", -1),
    ("None", 0),
    ("Normal", 1),
    ("Soft", 2),
    ("Drum", 3),
];
const EVENT_TYPES: [(&str, i32); 7] = [
    ("Background", 0),
    ("Video", 1),
    ("Break", 2),
    ("Colour", 3),
    ("Sprite", 4),
    ("Sample", 5),
    ("Animation", 6),
];
const STORY_LAYERS: [(&str, i32); 5] = [
    ("Background", 0),
    ("Fail", 1),
    ("Pass", 2),
    ("Foreground", 3),
    ("Overlay", 4),
];

/// Lines as .NET's `ReadLine` splits them (`\r\n`, `\n` or a lone `\r`).
fn lines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let s = rest?;
        match s.find(['\r', '\n']) {
            Some(i) => {
                let skip = if s[i..].starts_with("\r\n") { 2 } else { 1 };
                rest = Some(&s[i + skip..]);
                Some(&s[..i])
            }
            None => {
                rest = None;
                (!s.is_empty()).then_some(s)
            }
        }
    })
}

/// Text of a .osu/.osb file as stable's reader decodes it: a byte-order mark picks UTF-8, UTF-16 or UTF-32, anything else is UTF-8.
pub fn decode(bytes: &[u8]) -> String {
    let utf16 = |b: &[u8], le: bool| {
        String::from_utf16_lossy(
            &b.as_chunks::<2>()
                .0
                .iter()
                .map(|c| {
                    if le {
                        u16::from_le_bytes([c[0], c[1]])
                    } else {
                        u16::from_be_bytes([c[0], c[1]])
                    }
                })
                .collect::<Vec<_>>(),
        )
    };
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, 0, 0, rest @ ..] => rest
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| {
                char::from_u32(u32::from_le_bytes([c[0], c[1], c[2], c[3]])).unwrap_or('\u{fffd}')
            })
            .collect(),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// The header pass. Returns nothing: on the first unreadable value it stops and keeps what it read.
pub(crate) fn header_pass(bm: &mut Beatmap, text: &str) {
    let mut tps = vec![];
    // beatmap-wide sample defaults in force for the timing points read so far
    let (mut default_set, mut custom, mut sample_volume, mut mode, mut ar_read) =
        (1, 0, 100, 0, false);
    // first object time, the last object's start and end texts, total break length
    let (mut first, mut last_start, mut last_end, mut break_ms) = (-1i32, "", "", 0i32);
    let mut lines = lines(text.strip_prefix('\u{feff}').unwrap_or(text));
    let _ = (|| -> Option<()> {
        // the first line is the version line (consumed either way)
        let head = lines.next()?;
        if head.starts_with("osu file format") {
            bm.format_version = int(&head[head.rfind('v').map_or(0, |i| i + 1)..]).ok()?;
            if bm.format_version < 4 {
                custom = 1
            }
        }
        let mut section = 0;
        for raw in lines.by_ref() {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            let (mut key, mut val) = ("", "");
            if section != HIT_OBJECTS {
                if let Some(i) = line.find(':') {
                    (key, val) = (line[..i].trim(), line[i + 1..].trim());
                } else if line.starts_with('[') {
                    if let Some(s) = parse_enum(&SECTIONS, line.trim_matches(['[', ']'])) {
                        section = s
                    }
                    continue;
                }
            }
            let first_char = || val.chars().next();
            match section {
                TIMING_POINTS => match timing_point(line, default_set, custom, sample_volume) {
                    Ok(tp) => tps.push(tp),
                    Err(NumError::Format) => {}
                    Err(NumError::Overflow) => return None,
                },
                GENERAL => {
                    match key {
                        "SampleSet" => default_set = parse_enum(&SAMPLE_SETS, val)?,
                        "CustomSamples" => custom = (first_char()? == '1') as i32,
                        "OverlayPosition" => {
                            parse_enum(
                                &[("nochange", 0), ("below", 1), ("above", 2)],
                                &val.to_ascii_lowercase(),
                            )?;
                        }
                        "Countdown" | "AudioLeadIn" | "PreviewTime" => {
                            int(val).ok()?;
                        }
                        "SampleVolume" => sample_volume = int(val).ok()?,
                        "StackLeniency" => {
                            float(val).ok()?;
                        }
                        "Mode" => mode = int(val).ok()?,
                        "CountdownOffset" => {
                            int(val).ok()?;
                        }
                        "TimelineZoom" => {
                            float(val).ok()?;
                        }
                        "LetterboxInBreaks"
                        | "WidescreenStoryboard"
                        | "AlwaysShowPlayfield"
                        | "EpilepsyWarning"
                        | "SpecialStyle"
                        | "SamplesMatchPlaybackRate" => {
                            first_char()?;
                        }
                        // an empty audio file name keeps the previous one
                        "AudioFilename" if val.is_empty() => continue,
                        _ => {}
                    }
                    bm.general.insert(key.into(), val.into());
                }
                METADATA => {
                    if matches!(key, "BeatmapID" | "BeatmapSetID") {
                        int(val).ok()?;
                    }
                    bm.metadata.insert(key.into(), val.into());
                }
                DIFFICULTY => {
                    // single precision like stable's fields; before v13 whole numbers 0..255 only
                    let ranged = |max: f32, min: f32| -> Option<f64> {
                        Some(if bm.format_version >= 13 {
                            clamp_net(float(val).ok()?, min, max) as f64
                        } else {
                            (byte(val).ok()? as f32).clamp(min, max).trunc() as f64
                        })
                    };
                    let v = match key {
                        "HPDrainRate" | "OverallDifficulty" => ranged(10.0, 0.0)?,
                        "CircleSize" => {
                            if mode == 3 && bm.format_version >= 13 {
                                ranged(18.0, 1.0)?
                            } else {
                                ranged(10.0, 0.0)?
                            }
                        }
                        "ApproachRate" => {
                            ar_read = true;
                            ranged(10.0, 0.0)?
                        }
                        "SliderMultiplier" => double(val).ok()?.clamp(0.4, 3.6),
                        "SliderTickRate" => double(val).ok()?.clamp(0.5, 8.0),
                        _ => continue,
                    };
                    bm.difficulty.insert(key.into(), v);
                    if key == "OverallDifficulty" && !ar_read {
                        bm.difficulty.insert("ApproachRate".into(), v);
                    }
                }
                EVENTS => {
                    let f: Vec<&str> = line.split(',').collect();
                    match line.chars().next()?.to_ascii_uppercase() {
                        '0' => bm.background = Some(f.get(2)?.trim_matches('"').to_string()),
                        '2' => break_ms += int(f.get(2)?).ok()? - int(f.get(1)?).ok()?,
                        '3' => {
                            for i in 2..5 {
                                byte(f.get(i)?).ok()?;
                            }
                        }
                        'S' if bm.background.is_none()
                            && line.chars().nth(1)?.eq_ignore_ascii_case(&'P') =>
                        {
                            bm.background = Some(f.get(3)?.trim_matches('"').to_string())
                        }
                        _ => {}
                    }
                }
                HIT_OBJECTS => {
                    let f: Vec<&str> = line.splitn(7, ',').collect();
                    if first == -1 {
                        first = trunc(double(f.get(2)?).ok()?)
                    }
                    match int(f.get(3)?).ok()? & 0x8B {
                        1 => {
                            bm.header_counts[0] += 1;
                            (last_start, last_end) = (f[2], f[2])
                        }
                        2 => {
                            bm.header_counts[1] += 1;
                            (last_start, last_end) = (f[2], f[2])
                        }
                        8 => {
                            bm.header_counts[2] += 1;
                            (last_start, last_end) = (f[2], f.get(5)?)
                        }
                        128 => {
                            bm.header_counts[1] += 1;
                            let e = f.get(5)?.split(':').next()?;
                            (last_start, last_end) = (e, e)
                        }
                        _ => {}
                    }
                    bm.object_count += 1;
                }
                COLOURS => bm.has_colours = true,
                _ => {}
            }
        }
        Some(())
    })();
    let time = |s: &str| {
        if s.is_empty() {
            -1
        } else {
            double(s).map_or(-1, trunc)
        }
    };
    bm.drain_length = (time(last_start) - first - break_ms) / 1000;
    bm.real_drain_length = (time(last_end) - first - break_ms) / 1000;
    bm.total_length = time(last_end);
    sort_control_points(&mut tps);
    bm.timing_points = tps;
}

/// One `[TimingPoints]` line. `Format` = stable drops the line; `Overflow` (and a missing field it indexes) stops the header pass.
fn timing_point(
    line: &str,
    default_set: i32,
    custom: i32,
    sample_volume: i32,
) -> Result<TimingPoint, NumError> {
    let f: Vec<&str> = line.split(',').collect();
    let field = |i: usize| f.get(i).copied().ok_or(NumError::Overflow);
    if f.len() == 2 {
        return Ok(TimingPoint {
            time: double(f[0])?,
            beat_length: double(f[1])?,
            meter: 4,
            sample_set: if default_set == 0 { 2 } else { default_set },
            sample_index: custom,
            volume: 100,
            uninherited: true,
            effects: 0,
        });
    }
    if f.len() < 2 {
        return Err(NumError::Format);
    }
    // stable reads the effects first, then left to right
    let effects = if f.len() > 7 { int(f[7])? } else { 0 };
    let (time, mut beat_length) = (double(f[0])?, double(f[1])?);
    let meter = if field(2)?.starts_with('0') {
        4
    } else if field(2)?.is_empty() {
        return Err(NumError::Overflow);
    } else {
        int(f[2])?
    };
    let sample_set = int(field(3)?)?;
    let sample_index = if f.len() > 4 { int(f[4])? } else { 0 };
    let volume = if f.len() > 5 {
        int(f[5])?
    } else {
        sample_volume
    };
    let uninherited = if f.len() > 6 {
        f[6].chars().next().ok_or(NumError::Overflow)? == '1'
    } else {
        true
    };
    // an inherited point with a positive beat length is plain 1x
    if !uninherited && beat_length >= 0.0 {
        beat_length = -100.0
    }
    Ok(TimingPoint {
        time,
        beat_length,
        meter,
        sample_set: if sample_set == 0 { 2 } else { sample_set },
        sample_index,
        volume: volume.clamp(0, 100),
        uninherited,
        effects,
    })
}

/// Stable sorts its control points with .NET's `List.Sort`, which for an assembly built against .NET 4.0 is the depth-limited
/// quicksort (median of three, heapsort past depth 32). It is not stable: points sharing a time and kind can swap places, and
/// which one comes last decides the values in force there. Order: time, then timing changes first.
pub(crate) fn sort_control_points(v: &mut [TimingPoint]) {
    let cmp = |a: &TimingPoint, b: &TimingPoint| -> std::cmp::Ordering {
        if a.time == b.time {
            b.uninherited.cmp(&a.uninherited)
        } else {
            a.time
                .partial_cmp(&b.time)
                .unwrap_or(std::cmp::Ordering::Equal)
        }
    };
    crate::net_sort::sort(v, cmp, crate::net_sort::Kind::Comparable)
}

/// The object pass over the .osu and then its .osb. Hard Rock mirrors the playfield vertically while reading.
pub(crate) fn object_pass(bm: &mut Beatmap, osu: &str, osb: Option<&str>, hard_rock: bool) {
    let mode = bm
        .general
        .get("Mode")
        .and_then(|m| int(m).ok())
        .unwrap_or(0);
    let mut variables: Vec<(String, String)> = vec![];
    // the last object added: None before the first, Some(true) for a spinner (both force a new combo on the next one)
    let mut last_added: Option<bool> = None;
    for (file_ix, text) in std::iter::once(osu).chain(osb).enumerate() {
        let mut section = 0;
        for raw in lines(text.strip_prefix('\u{feff}').unwrap_or(text)) {
            if raw.is_empty() || raw.starts_with([' ', '_']) || raw.starts_with("//") {
                continue;
            }
            let replaced;
            let line = if section == EVENTS && raw.contains('$') && !variables.is_empty() {
                replaced = variables
                    .iter()
                    .fold(raw.to_string(), |l, (k, v)| l.replace(k.as_str(), v));
                replaced.as_str()
            } else {
                raw
            };
            if line.starts_with('[') {
                // the raw line: a header with trailing spaces keeps its ']' and is not recognised
                if let Some(s) = parse_enum(&SECTIONS, line.trim_matches(['[', ']'])) {
                    section = s
                }
                continue;
            }
            if section == 0 {
                continue;
            }
            let trimmed = line.trim();
            let kv: Vec<&str> = trimmed.split(':').collect();
            let (key, val) = if kv.len() > 1 {
                (kv[0].trim(), kv[1].trim())
            } else {
                ("", "")
            };
            let result: Result<(), String> = match section {
                GENERAL => general_line(key, val),
                COLOURS => {
                    bm.has_colours = true;
                    let c: Vec<&str> = val.split(',').collect();
                    match (0..3)
                        .map(|i| c.get(i).ok_or(NumError::Format).and_then(|s| int(s)))
                        .collect::<Result<Vec<i32>, _>>()
                    {
                        Ok(c) => {
                            bm.colours
                                .insert(key.into(), (c[0] as u8, c[1] as u8, c[2] as u8));
                        }
                        Err(_) => bm.colour_error = true,
                    }
                    Ok(())
                }
                VARIABLES => {
                    let p: Vec<&str> = line.split('=').collect();
                    if p.len() == 2 {
                        if variables.iter().any(|v| v.0 == p[0]) {
                            Err(format!("variable {} defined twice", p[0]))
                        } else {
                            variables.push((p[0].into(), p[1].into()));
                            Ok(())
                        }
                    } else {
                        Ok(())
                    }
                }
                EVENTS => event_line(bm, trimmed, file_ix == 0),
                HIT_OBJECTS if file_ix == 0 => {
                    match hit_object(trimmed, hard_rock, last_added.unwrap_or(true), mode) {
                        Ok(Some(h)) => {
                            last_added = Some(matches!(h.kind, Kind::Spinner { .. }));
                            bm.hit_objects.push(h);
                            Ok(())
                        }
                        Ok(None) => Ok(()),
                        Err(e) => Err(format!("hit object \"{trimmed}\": {e}")),
                    }
                }
                _ => Ok(()),
            };
            if let Err(e) = result {
                bm.load_error = Some(e);
                bm.hit_objects.clear();
                return;
            }
        }
    }
    // stable inserts each object after every object starting no later than it; the file order is kept for mania's converter
    let mut tagged: Vec<(usize, HitObject)> = std::mem::take(&mut bm.hit_objects)
        .into_iter()
        .enumerate()
        .collect();
    tagged.sort_by_key(|(_, h)| h.time);
    bm.file_order = vec![0; tagged.len()];
    for (k, (i, _)) in tagged.iter().enumerate() {
        bm.file_order[*i] = k
    }
    bm.hit_objects = tagged.into_iter().map(|(_, h)| h).collect();
    bm.breaks.sort();
}

/// `[General]` keys only the object pass reads; an unreadable value fails the map.
fn general_line(key: &str, val: &str) -> Result<(), String> {
    let bad = |what: &str| Err(format!("{key}: unreadable {what} \"{val}\""));
    match key {
        "EditorBookmarks" => {
            if val
                .split(',')
                .filter(|s| !s.is_empty())
                .any(|s| int(s).is_err())
            {
                return bad("bookmark");
            }
        }
        "EditorDistanceSpacing" => {
            if double(val).is_err() {
                return bad("number");
            }
        }
        "StoryFireInFront" | "UseSkinSprites" if val.is_empty() => return bad("flag"),
        _ => {}
    }
    Ok(())
}

/// What the object pass does with an `[Events]` line besides building the storyboard: background images (with their offsets),
/// breaks of the .osu, and the checks that fail the map (a background/video/break/sample line it cannot read).
fn event_line(bm: &mut Beatmap, line: &str, in_osu: bool) -> Result<(), String> {
    let f: Vec<&str> = line.split(',').collect();
    // an unknown event type only shows a message box
    let Some(ty) = parse_enum(&EVENT_TYPES, f[0]) else {
        return Ok(());
    };
    let bad = || Err(format!("event line \"{line}\""));
    let field_int = |i: usize| f.get(i).map(|s| int(s));
    match ty {
        0 | 1 => {
            let (Some(file), Some(Ok(_))) = (f.get(2), field_int(1)) else {
                return bad();
            };
            // the offset is read only when the file loaded; (1, 1) means "no offset"
            let offset = if f.len() > 4 {
                match (int(f[3]), int(f[4])) {
                    (Ok(x), Ok(y)) => Some((x, y)),
                    _ => None,
                }
            } else {
                Some((1, 1))
            };
            bm.event_images.push(EventImage {
                file: file.trim_matches('"').to_string(),
                video: ty == 1,
                offset,
            });
        }
        2 => {
            if in_osu {
                let (Some(Ok(a)), Some(Ok(b))) = (field_int(1), field_int(2)) else {
                    return bad();
                };
                if b - a >= 650 {
                    bm.breaks.push((a, b))
                }
            }
        }
        5 => {
            // a sample line that fails leaves nothing to add, and adding nothing throws
            let ok = f.len() >= 4
                && matches!(field_int(1), Some(Ok(_)))
                && parse_enum(&STORY_LAYERS, f[2]).is_some()
                && (f.len() <= 4 || int(f[4]).is_ok());
            if !ok {
                return bad();
            }
        }
        _ => {}
    }
    Ok(())
}

/// One `[HitObjects]` line. `Ok(None)`: a type stable creates nothing for. `Err`: stable's loader throws, failing the map.
fn hit_object(
    line: &str,
    flip: bool,
    force_new_combo: bool,
    mode: i32,
) -> Result<Option<HitObject>, String> {
    let f: Vec<&str> = line.split(',').collect();
    let field = |i: usize| {
        f.get(i)
            .copied()
            .ok_or_else(|| format!("field {i} missing"))
    };
    let num = |e: NumError| format!("{e:?} number");
    let raw_type = int(field(3)?).map_err(num)?;
    let ty = raw_type & !0x70;
    let hitsound = int(field(4)?).map_err(num)?;
    let coord = |s: &str| -> Result<i32, String> {
        Ok(trunc(clamp_net(float(s).map_err(num)?, 0.0, 512.0) as f64))
    };
    let x = coord(field(0)?)?;
    let y = coord(field(1)?)?;
    let y = if flip { 384i32.wrapping_sub(y) } else { y };
    let time = trunc(double(field(2)?).map_err(num)?);
    let new_combo = ty & 4 != 0;
    let combo_skip = if new_combo { (raw_type >> 4) & 7 } else { 0 };
    // "set:addition[:custom[:volume[:file]]]", every number required where present
    let extras = |s: &str| -> Result<Sample, String> {
        let p: Vec<&str> = s.split(':').collect();
        let get = |i: usize| {
            p.get(i)
                .copied()
                .ok_or_else(|| "sample field missing".to_string())
        };
        Ok(Sample {
            normal_set: int(get(0)?).map_err(num)?,
            addition_set: int(get(1)?).map_err(num)?,
            custom_index: if p.len() > 2 {
                int(p[2]).map_err(num)?
            } else {
                0
            },
            volume: if p.len() > 3 {
                int(p[3]).map_err(num)?.clamp(0, 100)
            } else {
                0
            },
            filename: p.get(4).map_or(String::new(), |s| s.to_string()),
        })
    };
    let mut o = HitObject {
        x,
        y,
        time,
        new_combo: new_combo || force_new_combo,
        file_new_combo: new_combo,
        combo_skip,
        hitsound,
        sample: Sample::default(),
        kind: Kind::Circle,
    };
    if ty & 1 != 0 {
        if f.len() > 5 && !f[5].is_empty() {
            o.sample = extras(f[5])?
        }
    } else if ty & 2 != 0 {
        let (mut curve_type, mut points) = ('C', vec![]);
        for t in field(5)?.split('|') {
            if t.chars().count() == 1 {
                if "CBLP".contains(t) {
                    curve_type = t.chars().next().unwrap()
                }
            } else {
                let p: Vec<&str> = t.split(':').collect();
                let px = trunc(double(p[0]).map_err(num)?);
                let py = double(p.get(1).ok_or("curve point without y")?).map_err(num)?;
                points.push((px, trunc(if flip { 384.0 - py } else { py })));
            }
        }
        let slides = int(field(6)?).map_err(num)?;
        if slides > 9000 {
            return Err("too many repeats".into());
        }
        let length = if f.len() > 7 {
            double(f[7]).map_err(num)?
        } else {
            0.0
        };
        let edges = (slides + 1).max(0) as usize;
        let edge_hitsounds: Option<Vec<i32>> = (f.len() > 8 && !f[8].is_empty()).then(|| {
            let mut v: Vec<i32> = f[8]
                .split('|')
                .take(edges)
                .map(|s| int(s).unwrap_or(0))
                .collect();
            v.resize(edges, hitsound);
            v
        });
        let mut edge_sets: Vec<(i32, i32)> = vec![];
        if f.len() > 9 && !f[9].is_empty() {
            for part in f[9].split('|') {
                let p: Vec<&str> = part.split(':').collect();
                edge_sets.push((
                    int(p[0]).map_err(num)?,
                    int(p.get(1).ok_or("edge set without addition")?).map_err(num)?,
                ));
            }
        }
        if edge_hitsounds.is_some() {
            // trimming to a negative count throws
            if slides + 1 < 0 && !edge_sets.is_empty() {
                return Err("negative repeat count".into());
            }
            edge_sets.resize(edges, (0, 0));
        }
        if f.len() > 10 {
            o.sample = extras(f[10])?
        }
        // an empty per-edge list means "use the object's sounds", like no list
        let edge_hitsounds = edge_hitsounds.unwrap_or_default();
        if edge_hitsounds.is_empty() {
            edge_sets.clear()
        }
        o.kind = Kind::Slider {
            curve_type,
            points,
            slides,
            length,
            edge_hitsounds,
            edge_sets,
        };
    } else if ty & 8 != 0 {
        if f.len() > 6 {
            o.sample = extras(f[6])?
        }
        // spinners sit at the playfield centre, keep the file's new-combo bit and never carry a colour skip
        (o.x, o.y, o.new_combo, o.combo_skip) = (256, 192, new_combo, 0);
        o.kind = Kind::Spinner {
            end_time: trunc(double(field(5)?).map_err(num)?),
        };
    } else if ty & 128 != 0 {
        let mut end = time;
        if f.len() > 5 && !f[5].is_empty() {
            let p: Vec<&str> = f[5].split(':').collect();
            end = trunc(double(p[0]).map_err(num)?);
            if p.len() > 1 {
                o.sample.normal_set = int(p[1]).map_err(num)?;
                o.sample.addition_set =
                    int(p.get(2).ok_or("hold sample field missing")?).map_err(num)?;
            }
            if p.len() > 3 {
                o.sample.custom_index = int(p[3]).map_err(num)?
            }
            o.sample.volume = if p.len() > 4 {
                int(p[4]).map_err(num)?.clamp(0, 100)
            } else {
                0
            };
            o.sample.filename = p.get(5).map_or(String::new(), |s| s.to_string());
        }
        // taiko and catch create nothing for a hold; osu!'s hold circle drops the colour skip
        if mode == 1 || mode == 2 {
            return Ok(None);
        }
        if mode == 0 {
            o.combo_skip = 0
        }
        o.kind = Kind::Hold { end_time: end };
    } else {
        return Ok(None);
    }
    Ok(Some(o))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dotnet_numbers() {
        assert_eq!(
            (int(" 12 "), int("+3"), int("1.0"), int("99999999999")),
            (
                Ok(12),
                Ok(3),
                Err(NumError::Format),
                Err(NumError::Overflow)
            )
        );
        assert_eq!(
            (double("1e3"), double(".5"), double("inf"), double("1e400")),
            (
                Ok(1000.0),
                Ok(0.5),
                Err(NumError::Format),
                Err(NumError::Overflow)
            )
        );
        assert!(double("NaN").unwrap().is_nan());
        assert_eq!(
            (trunc(-1.9), trunc(f64::NAN), trunc(3e9)),
            (-1, i32::MIN, i32::MIN)
        );
    }

    #[test]
    fn line_breaks_like_readline() {
        assert_eq!(
            lines("a\r\nb\rc\n\nd").collect::<Vec<_>>(),
            vec!["a", "b", "c", "", "d"]
        );
        assert_eq!(decode(&[0xFF, 0xFE, b'o', 0, b'k', 0]), "ok");
    }

    #[test]
    fn control_point_sort_matches_dotnet_quicksort() {
        // equal (time, kind) pairs keep the order .NET's quicksort leaves them in, tagged by volume
        let tp = |time: f64, uninherited: bool, volume: i32| TimingPoint {
            time,
            beat_length: 500.0,
            meter: 4,
            sample_set: 1,
            sample_index: 0,
            volume,
            uninherited,
            effects: 0,
        };
        let mut v = vec![
            tp(0.0, true, 1),
            tp(100.0, false, 2),
            tp(100.0, false, 3),
            tp(100.0, false, 4),
        ];
        sort_control_points(&mut v);
        // median of three on [0, 1, 3] leaves 0 first; the partition around index 1 swaps 1 and 3
        assert_eq!(
            v.iter().map(|t| t.volume).collect::<Vec<_>>(),
            vec![1, 4, 3, 2]
        );
        let mut w = vec![
            tp(300.0, true, 1),
            tp(100.0, false, 2),
            tp(100.0, true, 3),
            tp(0.0, true, 4),
        ];
        sort_control_points(&mut w);
        assert_eq!(
            w.iter()
                .map(|t| (t.time, t.uninherited))
                .collect::<Vec<_>>(),
            vec![(0.0, true), (100.0, true), (100.0, false), (300.0, true)]
        );
    }
}
