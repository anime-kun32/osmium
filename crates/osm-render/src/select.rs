//! Song select, ported from stable (see NOTES "Song select"): the carousel (rows 48 apart from y 200, +10 around the
//! expanded set; x = vw − 340 + min(200, |y/480 − 0.5|·75) − 50 expanded − 45 hovered; panels ease 0.95/0.875 per frame; scroll velocity
//! with per-ms decay, following the selection to 220 from the top), the panel (`menu-button-background`, thumbnail,
//! title/artist/version, 10 stars, rank and mode icons), and the screen (info text, `songselect-top`/`-bottom`, mode / mods /
//! random / options buttons, back button, osu! cookie). Sets come from Songs/ with star rating, set id and played flag
//! from osu!.db. Units: 640×480 virtual, ratio = h / 480.
//! Also the search box (type to filter), grouping / sorting (Group and Sort lists, grouping tabs, group headers; NOTES
//! "Song select grouping / sorting"), the ranking dropdown header, scrollbar,
//! mode icons, star bursts, the cookie's beat pulse, the forum button, the offline leaderboard ("no records") and the user panel.
//! shortcuts: the ranking type can't be changed (no list); no local score rows, mode
//! menu (that button only hovers; options / F3 / a right click on a panel open the beatmap options dialog, `dialog.rs`, mods / F1 the mod selection, `modselect.rs`); panels scrolled into view start at their target (stable stacks them off-screen from their neighbours); the
//! background is the beatmap's own image, cover-scaled and undimmed (not traced).
use crate::draw::{Canvas, Cmd};
use crate::skinned::{draw_cursor_fading, Sp, Sprites};
use osm_assets::{Image, Resources, SkinLookup};
use osm_beatmap::judge::Input;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
};

#[derive(Clone, Default)]
pub struct Diff {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub creator: String,
    pub version: String,
    /// the .osu's TitleUnicode / ArtistUnicode / Source (empty when missing)
    pub title_unicode: String,
    pub artist_unicode: String,
    pub source: String,
    /// background image and `Data/bt/<set>l.jpg` thumbnail (any map with a set id; downloaded when first shown if missing)
    pub bg: Option<PathBuf>,
    pub thumb: Option<PathBuf>,
    /// nomod star rating from osu!.db in `app_mode` (None for maps the database doesn't know)
    pub stars: Option<f64>,
    /// osu!.db's star ratings in `app_mode` by mods
    pub mod_stars: Vec<(i32, f64)>,
    pub played: bool,
    pub status: u8,
    /// grade in the selected play mode (9: none); the map's own mode
    pub grade: u8,
    pub mode: i32,
    /// the mode the map plays in: its own, or the selected play mode for osu! maps (converts)
    pub app_mode: i32,
    /// osu!.db's nomod stars, stars by mods for each play mode, and grades (osu!.db's order: `db_grade_slot`)
    pub stars_by: [Option<f64>; 4],
    pub mod_stars_by: [Vec<(i32, f64)>; 4],
    pub grades: [u8; 4],
    pub circles: usize,
    pub sliders: usize,
    pub spinners: usize,
    pub length_ms: f64,
    /// BPM (min, max, most common)
    pub bpm: (f64, f64, f64),
    pub cs: f64,
    pub ar: f64,
    pub od: f64,
    pub hp: f64,
    /// what a search term is matched against, lowercased: "Artist - Title [Version]", creator, tags, source, unicode
    /// artist and title, one per line
    pub search: String,
    /// beatmap, set and forum thread id (a numeric search term also matches these)
    pub ids: [i32; 3],
    /// drain seconds to the last object's start and to its end, from the file; osu!.db's drain seconds (stable keeps that until it
    /// reads the file's headers again, see the `drain` search filter)
    pub drain: [i32; 2],
    pub db_drain: Option<i32>,
    /// osu!.db's online title-font string (`crate::title`), empty if the server never sent one
    pub title_font: String,
    /// a featured artist's licence text from the online leaderboard (this session only); a leaderboard reply came for it (osu!.db takes
    /// its status, ids, offsets and title string)
    pub licence: String,
    pub replied: bool,
    /// its file was replaced (an update): osu!.db's entry is written again from it
    pub reread: bool,
    /// osu!.db's per-map local offset and online offset (ms), both part of the play clock's offset
    pub offsets: (i32, i32),
    /// osu!.db's per-map mania scroll speed (0 = none saved yet; used with UsePerBeatmapManiaSpeed)
    pub mania_speed: u8,
    /// osu!.db's MD5 (collections list maps by it), modification and last-played dates (.NET ticks, 0 = unknown) and osz2 flag
    pub md5: String,
    pub date: i64,
    pub last_played: i64,
    pub osz2: bool,
    /// 60000 / the shortest uninherited beat length (capped at 5000 ms), 0 without timing points; the BPM
    /// sort and group key
    pub top_bpm: f64,
    /// the per-map visual-settings flags (osu!.db's, then this session's): ignore the map's hitsounds, its skin, no storyboard, no
    /// video, and whether the map uses them (stable's override flag: else the global options apply)
    pub db_visual: [bool; 5],
}

use osm_beatmap::bpm_range;

// osmium's NXUI interface: its song select parts
#[path = "extras/nxui/select.rs"]
mod nxui;

/// Search terms: split at spaces; a quote right after '=' (or closing one) groups spaces, only while an even number
/// of quotes is left to pair up; other quotes are kept as text.
fn terms(s: &str) -> Vec<String> {
    let total = s.matches('"').count() & !1;
    let (mut out, mut cur, mut used, mut quoted, mut prev) = (vec![], String::new(), 0, false, ' ');
    for c in s.chars() {
        if c != ' ' || quoted {
            if c == '"' && used < total && (quoted || prev == '=') {
                quoted = !quoted;
                used += 1
            } else {
                cur.push(c)
            }
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur))
        }
        prev = c;
    }
    if !cur.is_empty() {
        out.push(cur)
    }
    out
}

/// What a search filter reads besides the map: the selected mods, and the maps whose headers stable has read again this session
/// (every map selected in song select; `drain` reads osu!.db's value until then).
pub(crate) struct SearchCtx<'a> {
    pub mods: i32,
    pub read: &'a std::collections::HashSet<PathBuf>,
}

type Filter = Box<dyn Fn(&Diff, &SearchCtx) -> bool>;

/// .NET's `double.CompareTo`: NaN below everything and equal to itself.
fn net_cmp(a: f64, b: f64) -> std::cmp::Ordering {
    a.partial_cmp(&b)
        .unwrap_or_else(|| b.is_nan().cmp(&a.is_nan()))
}

fn op_holds(o: std::cmp::Ordering, op: &str) -> bool {
    match op {
        "<" => o.is_lt(),
        ">" => o.is_gt(),
        "==" => o.is_eq(),
        ">=" => o.is_ge(),
        "<=" => o.is_le(),
        "!=" => o.is_ne(),
        _ => false,
    }
}

/// .NET's `Math.Round(x, 1)` (to even, on the scaled value)
fn round1(x: f64) -> f64 {
    if x.abs() < 1e16 {
        (x * 10.0).round_ties_even() / 10.0
    } else {
        x
    }
}

/// The zero of every run of ten decimal digits in the Basic Multilingual Plane (Unicode `Nd`; .NET's regex `\d` sees UTF-16 units,
/// so only these).
const DIGIT_ZEROS: [u32; 37] = [
    0x30, 0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66,
    0xde6, 0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90,
    0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0, 0xff10,
];
fn is_digit(c: char) -> bool {
    DIGIT_ZEROS
        .iter()
        .any(|&z| (z..z + 10).contains(&(c as u32)))
}

/// A filter value that is a number (stable's pattern): a sign, digits with an optional point (or a point and a digit), more digits, an
/// exponent. `Some(Err)`: it matches but .NET's parse throws (a non-ASCII digit, or out of double's range).
fn filter_number(s: &str) -> Option<Result<f64, ()>> {
    let b: Vec<char> = s.chars().collect();
    let digits = |i: &mut usize| {
        let s = *i;
        while b.get(*i).is_some_and(|&c| is_digit(c)) {
            *i += 1
        }
        *i - s
    };
    let mut i = usize::from(matches!(b.first(), Some('+' | '-')));
    if digits(&mut i) > 0 {
        if b.get(i) == Some(&'.') {
            i += 1
        }
    } else if b.get(i) == Some(&'.') && b.get(i + 1).is_some_and(|&c| is_digit(c)) {
        i += 1
    } else {
        return None;
    }
    digits(&mut i);
    if b.get(i) == Some(&'e') {
        let mut j = i + 1;
        if matches!(b.get(j), Some('+' | '-')) {
            j += 1
        };
        if digits(&mut j) > 0 {
            i = j
        }
    }
    (i == b.len()).then(|| s.parse::<f64>().ok().filter(|n| n.is_finite()).ok_or(()))
}

/// .NET ticks of `DateTime.UtcNow.AddDays(-days)`; out of range: the earliest date for a positive count, else the latest.
fn days_ago(now: i64, days: f64) -> i64 {
    const MAX_MS: i64 = 315_537_897_600_000;
    const MAX_TICKS: i64 = 3_155_378_975_999_999_999;
    let v = 0.0 - days;
    let ms = (v * 86_400_000.0 + if v >= 0.0 { 0.5 } else { -0.5 }) as i64;
    (ms > -MAX_MS && ms < MAX_MS)
        .then(|| now + ms * 10_000)
        .filter(|t| (0..=MAX_TICKS).contains(t))
        .unwrap_or(if days > 0.0 { 0 } else { MAX_TICKS })
}

/// The first listed name starting with `got` (NaN for none or an empty value)
fn descriptor(got: &str, names: &[(f64, &str)]) -> f64 {
    if got.is_empty() {
        return f64::NAN;
    }
    names
        .iter()
        .find(|n| n.1.starts_with(got))
        .map_or(f64::NAN, |n| n.0)
}
const SEARCH_MODES: [(f64, &str); 8] = [
    (0.0, "osu!"),
    (1.0, "taiko"),
    (2.0, "catchthebeat"),
    (2.0, "ctb"),
    (3.0, "osu!mania"),
    (3.0, "osumania"),
    (3.0, "mania"),
    (3.0, "o!m"),
];
const SEARCH_STATUSES: [(f64, &str); 7] = [
    (0.0, "unknown"),
    (1.0, "notsubmitted"),
    (2.0, "pending"),
    (4.0, "ranked"),
    (5.0, "approved"),
    (6.0, "qualified"),
    (7.0, "loved"),
];

/// the map's own mode (unknown values read as osu!)
fn own_mode(d: &Diff) -> i32 {
    if (0..=3).contains(&d.mode) {
        d.mode
    } else {
        0
    }
}

/// Drain seconds as the `drain` filter sees them: the larger of the two file values once stable has read the map's headers this
/// session (or the map is new to osu!.db), else osu!.db's.
/// shortcut: stable also reads the headers of maps it plays in the menu or rates in the background; only selections count here.
fn drain_secs(d: &Diff, c: &SearchCtx) -> i32 {
    match d.db_drain {
        Some(db) if !d.reread && !c.read.contains(&d.path) => db.max(0),
        _ => d.drain[0].max(d.drain[1]),
    }
}

/// A term contained in "Artist - Title [Version]" (with a featured artist's licence " (…)"), creator, tags, source, unicode artist or title.
/// Stable's invariant-culture ignore-case search: case-folded, and the zero-weight characters (zero-width, joiners, direction marks,
/// soft hyphen, variation selectors) skipped on both sides (`d.search` has none; a term of only those matches everything).
fn word_match(d: &Diff, w: &str) -> bool {
    let w: String = w.chars().filter(|&c| !invisible(c)).collect();
    d.search.contains(&w)
        || !d.licence.is_empty()
            && format!(
                "{} ({})",
                d.search.lines().next().unwrap_or(""),
                d.licence
                    .chars()
                    .filter(|&c| !invisible(c))
                    .collect::<String>()
                    .to_lowercase()
            )
            .contains(&w)
}

/// One search term's test (stable's filters, `now` = UTC .NET ticks): `key<op>value` with a number for stars, cs, hp, od, ar, keys, speed,
/// bpm, length, drain, played (days ago); mode / status names, unplayed (empty value), creator / artist / title / difficulty text
/// (contained for = and ==, else not); any other term: a whole number equal to the beatmap, set or thread id, or text (`word_match`).
fn search_filter(w: &str, now: i64) -> Result<Filter, ()> {
    // a comparison whose value is a number stable can't parse throws (its search stops there, see `filter`)
    let key_len = w
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(w.len());
    let rest = &w[key_len..];
    if let Some(op) = ["<=", ">=", "==", "!=", "<", ">", "="]
        .into_iter()
        .find(|o| rest.starts_with(o))
    {
        if let Some(Err(())) = filter_number(&rest[op.len()..].to_lowercase()) {
            return Err(());
        }
    }
    Ok(term_filter(w, now))
}

fn term_filter(w: &str, now: i64) -> Filter {
    let key_len = w
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(w.len());
    let (key, rest) = w.split_at(key_len);
    if let Some(op) = ["<=", ">=", "==", "!=", "<", ">", "="]
        .into_iter()
        .find(|o| rest.starts_with(o))
    {
        let val = rest[op.len()..].to_lowercase();
        let op = if op == "=" { "==" } else { op };
        let cmp = move |x: f64, n: f64| op_holds(net_cmp(x, n), op);
        if let Some(Ok(n)) = filter_number(&val) {
            let f: Option<Filter> = match key {
                "star" | "stars" => Some(Box::new(move |d, c| {
                    cmp((mod_stars(d, c.mods).abs() * 100.0).floor() / 100.0, n)
                })),
                "cs" => Some(Box::new(move |d, _| {
                    cmp(round1(d.cs as f32 as f64), n) && !matches!(own_mode(d), 1 | 3)
                })),
                "hp" => Some(Box::new(move |d, _| cmp(round1(d.hp as f32 as f64), n))),
                "od" => Some(Box::new(move |d, _| cmp(round1(d.od as f32 as f64), n))),
                "ar" => Some(Box::new(move |d, _| {
                    cmp(round1(d.ar as f32 as f64), n) && !matches!(own_mode(d), 1 | 3)
                })),
                "key" | "keys" => Some(Box::new(move |d, c| {
                    cmp(d.mania_keys_with(c.mods) as f64, n) && matches!(own_mode(d), 0 | 3)
                })),
                "speed" => Some(Box::new(move |d, _| {
                    cmp(d.mania_speed as f64, n) && matches!(own_mode(d), 0 | 3)
                })),
                "bpm" => Some(Box::new(move |d, _| cmp(d.bpm.2.round_ties_even(), n))),
                "length" => Some(Box::new(move |d, _| {
                    cmp((d.length_ms as i32 / 1000) as f64, n)
                })),
                "drain" => Some(Box::new(move |d, c| cmp(drain_secs(d, c) as f64, n))),
                "played" => {
                    let t = days_ago(now, n);
                    Some(Box::new(move |d, _| op_holds(t.cmp(&d.last_played), op)))
                }
                _ => None,
            };
            if let Some(f) = f {
                return f;
            }
        }
        let eq = op == "==";
        let has = |s: &str, v: &str| s.to_lowercase().contains(v);
        match key {
            // never played (no grade in the play mode, no last-played date)
            "unplayed" if val.is_empty() => {
                return Box::new(|d, _| d.grade == 9 && d.last_played < 864_000_000_000)
            }
            "mode" => {
                let n = descriptor(&val, &SEARCH_MODES);
                return Box::new(move |d, _| cmp(own_mode(d) as f64, n));
            }
            "status" => {
                let mut n = descriptor(&val, &SEARCH_STATUSES);
                // ranked takes approved along
                if n == 4.0 {
                    match op {
                        ">" | "<=" => n = 5.0,
                        "==" => {
                            return Box::new(move |d, _| {
                                cmp(d.status as f64, 4.0) || cmp(d.status as f64, 5.0)
                            })
                        }
                        "!=" => {
                            return Box::new(move |d, _| {
                                cmp(d.status as f64, 4.0) && cmp(d.status as f64, 5.0)
                            })
                        }
                        _ => {}
                    }
                }
                return Box::new(move |d, _| cmp(d.status as f64, n));
            }
            "creator" => return Box::new(move |d, _| has(&d.creator, &val) == eq),
            "artist" => {
                return Box::new(move |d, _| {
                    (has(&d.artist, &val) || has(&d.artist_unicode, &val)) == eq
                })
            }
            "title" => return Box::new(move |d, _| has(&d.title, &val) == eq),
            "difficulty" => return Box::new(move |d, _| has(&d.version, &val) == eq),
            _ => {}
        }
    }
    let w = w.to_string();
    match w.parse::<i32>() {
        Ok(id) => Box::new(move |d, _| d.ids.contains(&id) || word_match(d, &w)),
        Err(_) => Box::new(move |d, _| word_match(d, &w)),
    }
}

/// Every .osu in `<inst>/Songs`, with osu!.db's star ratings / played flag / ranked status when the map is in it. Sets sorted by `sort`
/// (the cfg's `TreeSortMode2`: Title, Artist or Creator), difficulties by mode then star rating (object count without one).
pub fn scan(inst: &Path, sort: &str) -> Vec<Vec<Diff>> {
    rescan(inst, sort, vec![], None, &mut |_| {})
}

/// One .osu file's map: its header and difficulty from the file, ids, offsets, grades, ratings, dates and flags from osu!.db's entry `e`.
pub fn read_diff(inst: &Path, path: &Path, e: Option<&osm_db::BeatmapEntry>) -> Option<Diff> {
    let bytes = std::fs::read(path).ok()?;
    // what song select lists a map by is all in the header pass (stable reads only that when it processes a folder)
    let bm = osm_beatmap::parse_headers(&osm_beatmap::decode(&bytes));
    let d = path.parent()?;
    let m = |k: &str| bm.metadata.get(k).cloned().unwrap_or_default();
    let mode = bm
        .general
        .get("Mode")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let set_id = e
        .map(|e| e.set_id)
        .filter(|&s| s > 0)
        .or_else(|| m("BeatmapSetID").parse().ok())
        .unwrap_or(-1);
    let thumb = (set_id > 0).then(|| inst.join("Data").join("bt").join(format!("{set_id}l.jpg")));
    // the header pass's counts (holds count as sliders) and length (the last object's start, a spinner's / hold's end)
    let count = |k: usize| bm.header_counts[k].max(0) as usize;
    let length_ms = e
        .map(|e| e.total_time as f64)
        .unwrap_or(bm.total_length.max(0) as f64);
    let dif = |k: &str, d: f64| bm.difficulty.get(k).copied().unwrap_or(d);
    let od = dif("OverallDifficulty", 5.0);
    // "Artist - Title [Version]" (just the title without an artist)
    // (the file name when it has neither)
    let name = if m("Artist").is_empty() && m("Title").is_empty() {
        path.file_name()?.to_string_lossy().into_owned()
    } else {
        format!(
            "{}{}",
            if m("Artist").is_empty() {
                m("Title")
            } else {
                format!("{} - {}", m("Artist"), m("Title"))
            },
            if m("Version").is_empty() {
                String::new()
            } else {
                format!(" [{}]", m("Version"))
            }
        )
    };
    let search = [
        name,
        m("Creator"),
        m("Tags"),
        m("Source"),
        m("ArtistUnicode"),
        m("TitleUnicode"),
    ]
    .join("\n")
    .to_lowercase()
    .chars()
    .filter(|&c| !invisible(c))
    .collect();
    // a map new to osu!.db: without a set id in the file, the folder name's leading number (stable's header pass)
    let folder_id = || {
        d.file_name()
            .and_then(|f| f.to_string_lossy().split(' ').next()?.parse().ok())
            .unwrap_or(-1)
    };
    let ids = [
        e.map_or_else(|| m("BeatmapID").parse().unwrap_or(0), |e| e.beatmap_id),
        e.map_or_else(
            || {
                m("BeatmapSetID")
                    .parse()
                    .ok()
                    .filter(|&s| s > 0)
                    .unwrap_or_else(folder_id)
            },
            |e| e.set_id,
        ),
        e.map_or(0, |e| e.thread_id),
    ];
    let top = bm
        .timing_points
        .iter()
        .filter(|t| t.uninherited)
        .map(|t| t.beat_length)
        .fold(5000.0, f64::min);
    // a map new to osu!.db gets its file's checksum at once (stable's header pass), so replays / scores find it before a restart
    let md5 = e.map_or_else(|| crate::bancho::md5_hex(&bytes), |e| e.md5.clone());
    // (osmium's beatmap source: the source game's own ratings)
    let source = crate::extras::source_ratings::get(&md5);
    let ratings = source.map(|s| &s.stars).or(e.map(|e| &e.star_ratings));
    // (and its beatmap id for a file that has none)
    let ids = if ids[0] == 0 {
        [source.map_or(0, |s| s.beatmap_id), ids[1], ids[2]]
    } else {
        ids
    };
    Some(Diff {
        search,
        ids,
        drain: [bm.drain_length, bm.real_drain_length],
        db_drain: e.map(|e| e.drain_time),
        title_font: e.map(|e| e.title_font.clone()).unwrap_or_default(),
        licence: String::new(),
        replied: false,
        reread: false,
        offsets: e.map_or((0, 0), |e| (e.local_offset as i32, e.online_offset as i32)),
        mania_speed: e.map_or(0, |e| e.mania_scroll_speed),
        db_visual: e.map_or([false; 5], |e| {
            [
                e.ignore_sound,
                e.ignore_skin,
                e.disable_storyboard,
                e.disable_video,
                e.visual_override,
            ]
        }),
        md5,
        date: e.map_or_else(|| file_ticks(path), |e| e.last_modified),
        last_played: e.map_or(0, |e| e.last_played),
        osz2: e.is_some_and(|e| e.osz2),
        top_bpm: if bm.timing_points.is_empty() || top == 0.0 {
            0.0
        } else {
            60000.0 / top
        },
        title: m("Title"),
        artist: m("Artist"),
        creator: m("Creator"),
        version: m("Version"),
        title_unicode: m("TitleUnicode"),
        artist_unicode: m("ArtistUnicode"),
        source: m("Source"),
        bg: bm.background.as_ref().map(|b| d.join(b)),
        thumb,
        stars: None,
        mod_stars: vec![],
        grade: 9,
        app_mode: 0,
        // (osmium's beatmap source: nothing is calculated, so a convert the source's database never rated shows the map's own osu! rating)
        stars_by: std::array::from_fn(|m| {
            ratings.and_then(|r| {
                [m, 0]
                    .iter()
                    .take(if source.is_some() && mode == 0 { 2 } else { 1 })
                    .find_map(|&m| r[m].iter().find(|s| s.0 == 0).map(|s| s.1))
            })
        }),
        mod_stars_by: std::array::from_fn(|m| ratings.map(|r| r[m].clone()).unwrap_or_default()),
        grades: e.map_or([9; 4], |e| e.grades),
        played: e.is_some_and(|e| !e.unplayed),
        status: e.map_or(0, |e| e.ranked_status),
        mode,
        circles: count(0),
        sliders: count(1),
        spinners: count(2),
        length_ms,
        bpm: bpm_range(&bm.timing_points, length_ms),
        cs: dif("CircleSize", 5.0),
        ar: dif("ApproachRate", od),
        od,
        hp: dif("HPDrainRate", 5.0),
        path: path.to_path_buf(),
    })
    .map(|mut d| {
        d.set_play_mode(0);
        d
    })
}

/// A map new to osu!.db: its .osu's last write time in UTC .NET ticks (stable's header pass), so By Date Added puts a fresh import last.
fn file_ticks(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as i64 / 100 + TICKS_UNIX)
}

/// `<inst>/osu!.db`, parsed once while the file stays the same (size and modified time): the menu's track list and song select's
/// scan both read it at launch, a whole read of a file that can be tens of MB, from an SD card on the Wii U.
pub fn osu_db(inst: &Path) -> Option<std::sync::Arc<osm_db::OsuDb>> {
    type Stamp = (PathBuf, u64, std::time::SystemTime);
    static LAST: std::sync::Mutex<Option<(Stamp, Option<std::sync::Arc<osm_db::OsuDb>>)>> =
        std::sync::Mutex::new(None);
    let path = inst.join("osu!.db");
    // without a modified time a rewrite of the same size isn't seen: read every time then
    let stamp = std::fs::metadata(&path)
        .ok()
        .and_then(|m| Some((path.clone(), m.len(), m.modified().ok()?)));
    let mut last = LAST.lock().unwrap();
    if let Some((_, db)) = last.as_ref().filter(|(s, _)| Some(s) == stamp.as_ref()) {
        return db.clone();
    }
    let db = std::fs::read(&path)
        .ok()
        .and_then(|b| osm_db::parse_osu_db(&b).ok())
        .map(std::sync::Arc::new);
    *last = stamp.map(|s| (s, db.clone()));
    db
}

/// `scan` keeping the sets of `old` whose folders are not in `changed` (`None`: every folder is read again). `progress` gets each folder
/// read, relative to Songs/ (stable's processing reports them to the import screen).
pub fn rescan(
    inst: &Path,
    sort: &str,
    old: Vec<Vec<Diff>>,
    changed: Option<&[PathBuf]>,
    progress: &mut dyn FnMut(&str),
) -> Vec<Vec<Diff>> {
    let db = osu_db(inst);
    let entries: HashMap<(String, String), &osm_db::BeatmapEntry> = db
        .iter()
        .flat_map(|d| &d.beatmaps)
        .map(|e| ((e.folder.to_lowercase(), e.osu_file.to_lowercase()), e))
        .collect();
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(osm_assets::songs_dir(&inst))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| osm_assets::entry_is_dir(e))
        .map(|e| e.path())
        .collect();
    dirs.sort();
    let mut old: HashMap<PathBuf, Vec<Diff>> = old
        .into_iter()
        .filter_map(|s| Some((s.first()?.path.parent()?.to_path_buf(), s)))
        .collect();
    let read_set = |d: &Path| -> Option<Vec<Diff>> {
        let folder = d.file_name()?.to_string_lossy().to_lowercase();
        let mut v: Vec<Diff> = std::fs::read_dir(d)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "osu"))
            .filter_map(|path| {
                let e = entries
                    .get(&(
                        folder.clone(),
                        path.file_name()?.to_string_lossy().to_lowercase(),
                    ))
                    .copied();
                read_diff(inst, &path, e)
            })
            .collect();
        v.sort_by(|a, b| {
            a.app_mode
                .cmp(&b.app_mode)
                .then(a.stars.unwrap_or(0.0).total_cmp(&b.stars.unwrap_or(0.0)))
                .then(
                    (a.circles + a.sliders + a.spinners).cmp(&(b.circles + b.sliders + b.spinners)),
                )
        });
        (!v.is_empty()).then_some(v)
    };
    let mut sets: Vec<Option<Vec<Diff>>> = dirs
        .iter()
        .map(|d| {
            changed
                .filter(|c| !c.contains(d))
                .and_then(|_| old.remove(d))
        })
        .collect();
    // the folders to read, spread over the cores; `progress` hears of each as it is done
    let todo: Vec<usize> = (0..dirs.len()).filter(|&i| sets[i].is_none()).collect();
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(todo.len().max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|sc| {
        for _ in 0..threads {
            let tx = tx.clone();
            sc.spawn(|| {
                let tx = tx;
                while let Some(&i) =
                    todo.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    if tx.send((i, read_set(&dirs[i]))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        for (i, set) in rx {
            if let Some(f) = dirs[i].file_name() {
                progress(&f.to_string_lossy())
            }
            sets[i] = set
        }
    });
    let mut sets: Vec<Vec<Diff>> = sets.into_iter().flatten().collect();
    let key = |s: &Vec<Diff>| match sort {
        "Artist" => s[0].artist.to_lowercase(),
        "Creator" => s[0].creator.to_lowercase(),
        _ => s[0].title.to_lowercase(),
    };
    sets.sort_by_key(key);
    sets
}

/// Group modes (cfg `TreeSortMode`) in the Group list's order (By Key Count, `MANIA_KEYS`, follows By Difficulty in osu!mania only).
/// Stable writes No Grouping (`Search`) as "Show_All".
const GROUPS: [(&str, &str); 15] = [
    ("Show_All", "SongSelection_NoGrouping"),
    ("Artist", "SongSelection_ByArtist"),
    ("BPM", "SongSelection_ByBPM"),
    ("Creator", "SongSelection_ByCreator"),
    ("Date", "SongSelection_ByDateAdded"),
    ("Difficulty", "SongSelection_ByDifficulty"),
    ("Length", "SongSelection_ByLength"),
    ("Mode", "SongSelection_ByMode"),
    ("Rank", "SongSelection_ByRankAchieved"),
    ("Title", "SongSelection_ByTitle"),
    ("Collection", "SongSelection_Collections"),
    ("Online_Favourites", "SongSelection_Favourites"),
    ("My_Maps", "SongSelection_MyMaps"),
    ("RankedStatus", "SongSelection_RankedStatus"),
    ("Last_Played", "SongSelection_RecentlyPlayed"),
];
const MANIA_KEYS: (&str, &str) = ("Mania_Keys", "SongSelection_ByKeyCount");
/// Sort modes (cfg `TreeSortMode2`), the Sort list.
/// Ranking types (cfg `RankType`) in the ranking list's order, and whether the option needs supporter
/// (Country, Selected Mods, Friends: (30,30,30) rows without a hover effect when not a supporter, which offline always holds)
const RANKS: [(&str, &str, bool); 5] = [
    ("Local", "SongSelection_Rank_Local", false),
    ("Country", "SongSelection_Rank_Country", true),
    ("Top", "SongSelection_Rank_Top", false),
    ("SelectedMod", "SongSelection_Rank_Mod", true),
    ("Friends", "SongSelection_Rank_Friends", true),
];
const SORTS: [(&str, &str); 8] = [
    ("Artist", "SongSelection_ByArtist"),
    ("BPM", "SongSelection_ByBPM"),
    ("Creator", "SongSelection_ByCreator"),
    ("Date", "SongSelection_ByDateAdded"),
    ("Difficulty", "SongSelection_ByDifficulty"),
    ("Length", "SongSelection_ByLength"),
    ("Rank", "SongSelection_ByRankAchieved"),
    ("Title", "SongSelection_ByTitle"),
];

/// `String.CompareTo` on .NET Framework: Windows' NLS `CompareString` for en-US, "word sort". Levels: primary (whitespace, then
/// punctuation / symbols in NLS order, then digits one by one, then letters with accents and case folded, other scripts by code
/// point), then accents, then case (lowercase first) / kana type / width; '-' and '\'' weigh nothing until everything else ties.
/// shortcut: accents folded for Latin-1 and Latin Extended-A only (other scripts compare by code point, kana types merged), no
/// contractions; extend `fold` if a title sorts differently from stable.
pub fn cmp_text(a: &str, b: &str) -> std::cmp::Ordering {
    // song select sorts thousands of maps by a few strings each: a string's key is made once, not at every comparison
    type Key = std::rc::Rc<(Vec<u32>, Vec<u32>, Vec<u8>, Vec<(usize, char)>)>;
    thread_local! { static KEYS: std::cell::RefCell<HashMap<String, Key>> = Default::default() }
    let key = |s: &str| {
        KEYS.with_borrow_mut(|m| {
            if let Some(k) = m.get(s) {
                return k.clone();
            }
            if m.len() >= 100_000 {
                m.clear()
            }
            m.entry(s.to_owned())
                .or_insert_with(|| std::rc::Rc::new(nls_key(s)))
                .clone()
        })
    };
    let (ka, kb) = (key(a), key(b));
    ka.0.cmp(&kb.0)
        .then_with(|| ka.1.cmp(&kb.1))
        .then_with(|| ka.2.cmp(&kb.2))
        .then_with(|| ka.3.cmp(&kb.3))
}

/// NLS sort order of the ASCII symbols (after whitespace, before digits); '-' and '\'' are the word-sort specials
const NLS_SYMBOLS: &str = "_,;:!?.\"()[]{}@*/\\&#%`^+<=>|~$";

/// Base letter(s) of a Latin-1 / Latin Extended-A letter (lowercase input), if it has an accent or is a ligature.
fn fold(c: char) -> Option<&'static str> {
    const FROM: &str =
        "àáâãäåçèéêëìíîïñòóôõöøùúûüýÿāăąćĉċčďđēĕėęěĝğġģĥħĩīĭįıĵķĺļľłńņňōŏőŕŗřśŝşšţťŧũūŭůűųŵŷźżž";
    const TO: &str =
        "aaaaaaceeeeiiiinoooooouuuuyyaaaccccddeeeeegggghhiiiiijkllllnnnooorrrsssstttuuuuuuwyzzz";
    match c {
        'ß' => Some("ss"),
        'æ' => Some("ae"),
        'œ' => Some("oe"),
        'þ' => Some("th"),
        _ => FROM.chars().position(|f| f == c).map(|i| &TO[i..i + 1]),
    }
}

/// (primary, accent, case/kana/width, word-sort specials) weights of `s`
fn nls_key(s: &str) -> (Vec<u32>, Vec<u32>, Vec<u8>, Vec<(usize, char)>) {
    let (mut p, mut sec, mut ter, mut sp) = (vec![], vec![], vec![], vec![]);
    for (i, c) in s.chars().enumerate() {
        if c == '-' || c == '\'' {
            sp.push((i, c));
            continue;
        }
        // fullwidth ASCII is its narrow form at the third level; katakana its hiragana
        let (c, mut t3) = match c as u32 {
            0xFF01..=0xFF5E => (char::from_u32(c as u32 - 0xFEE0).unwrap(), 2),
            0x30A1..=0x30F6 => (char::from_u32(c as u32 - 0x60).unwrap(), 1),
            _ => (c, 0),
        };
        let low = c.to_lowercase().next().unwrap_or(c);
        if low != c {
            t3 |= 4
        }
        let push = |p: &mut Vec<u32>, sec: &mut Vec<u32>, ter: &mut Vec<u8>, w: u32, acc: u32| {
            p.push(w);
            sec.push(acc);
            ter.push(t3)
        };
        if c.is_whitespace() {
            push(&mut p, &mut sec, &mut ter, 0x100 + c as u32, 0)
        } else if let Some(k) = NLS_SYMBOLS.find(c) {
            push(&mut p, &mut sec, &mut ter, 0x1000 + k as u32, 0)
        } else if c.is_ascii_digit() {
            push(&mut p, &mut sec, &mut ter, 0x10_0000 + c as u32, 0)
        } else if let Some(base) = fold(low) {
            for b in base.chars() {
                push(&mut p, &mut sec, &mut ter, 0x20_0000 + b as u32, low as u32)
            }
        } else if low.is_alphanumeric() {
            push(&mut p, &mut sec, &mut ter, 0x20_0000 + low as u32, 0)
        }
        // other symbols (★, ♪, CJK brackets …) sort with the punctuation
        else {
            push(&mut p, &mut sec, &mut ter, 0x2000 + c as u32, 0)
        }
    }
    (p, sec, ter, sp)
}
fn name_of(p: Option<&Path>) -> &str {
    p.and_then(|p| p.file_name())
        .and_then(|f| f.to_str())
        .unwrap_or("")
}
/// the map's folder: what makes adjacent maps one set
fn folder(d: &Diff) -> &str {
    name_of(d.path.parent())
}

/// The carousel's comparator: the sort key, then folder, mode, star rating, .osu file name.
fn cmp_maps(a: &Diff, b: &Diff, sort: &str, mods: i32) -> std::cmp::Ordering {
    let stars = |d: &Diff| mod_stars(d, mods);
    let key = match sort {
        "Artist" => cmp_text(&a.artist, &b.artist).then_with(|| cmp_text(&a.title, &b.title)),
        "BPM" => a.top_bpm.total_cmp(&b.top_bpm),
        "Creator" => cmp_text(&a.creator, &b.creator),
        // one folder's maps written within 10 s of each other tie (unless both are osz2)
        "Date" => {
            if folder(a) != folder(b) || (a.osz2 && b.osz2) || (a.date - b.date).abs() > 100_000_000
            {
                a.date.cmp(&b.date)
            } else {
                std::cmp::Ordering::Equal
            }
        }
        "Difficulty" => stars(a).total_cmp(&stars(b)),
        "Length" => (a.length_ms as i64 / 1000).cmp(&(b.length_ms as i64 / 1000)),
        // the grade enum runs XH, SH, X, S … D, F, N: unplayed first
        "Rank" => b.grade.cmp(&a.grade),
        _ => cmp_text(&a.title, &b.title),
    };
    key.then_with(|| cmp_text(folder(a), folder(b)))
        .then(a.app_mode.cmp(&b.app_mode))
        .then_with(|| stars(a).total_cmp(&stars(b)))
        .then_with(|| cmp_text(name_of(Some(&a.path)), name_of(Some(&b.path))))
}

/// stable's play modes: osu!, osu!taiko, osu!catch, osu!mania (`OsuCommon.PlayModeString`)
pub const MODE_NAMES: [&str; 4] = ["osu!", "osu!taiko", "osu!catch", "osu!mania"];
/// the carousel's resting scroll decay per ms (stable's single-precision 0.996)
const SCROLL_DECAY: f64 = 0.996f32 as f64;

/// `SongSelect::sel` with no panel selected (see `detached`)
const NO_SEL: (usize, usize) = (usize::MAX, 0);

/// the modes' skin element names (`mode-<name>`, `-small`, `-med`)
const MODE_FILES: [&str; 4] = ["osu", "taiko", "fruits", "mania"];
/// the cfg's `LastPlayMode` values (enum names)
pub const MODE_CFG: [&str; 4] = ["Osu", "Taiko", "CatchTheBeat", "OsuMania"];

/// osu!.db keeps the grades as osu!, catch, taiko, mania: play mode `m`'s slot.
pub fn db_grade_slot(m: i32) -> usize {
    [0, 2, 1, 3][m.clamp(0, 3) as usize]
}

impl Diff {
    /// stable's TitleAuto / ArtistAuto: the unicode metadata when ShowUnicode (`unicode`) is on and the map has it.
    pub fn title_auto(&self, unicode: bool) -> &str {
        if unicode && !self.title_unicode.is_empty() {
            &self.title_unicode
        } else {
            &self.title
        }
    }
    pub fn artist_auto(&self, unicode: bool) -> &str {
        if unicode && !self.artist_unicode.is_empty() {
            &self.artist_unicode
        } else {
            &self.artist
        }
    }
    /// DisplayTitleFull(Auto): "[Source (]Artist[)] - Title [Version]", just "Title [Version]" without an artist, the .osu file name without
    /// either; the unicode artist and title when ShowUnicode is on and the map has both; a featured artist's licence text after it.
    pub fn display_title_full(&self, unicode: bool) -> String {
        let version = if self.version.is_empty() {
            String::new()
        } else {
            format!(" [{}]", self.version)
        };
        let (artist, title) =
            if unicode && !self.artist_unicode.is_empty() && !self.title_unicode.is_empty() {
                (&self.artist_unicode, &self.title_unicode)
            } else {
                (&self.artist, &self.title)
            };
        let full = if !artist.is_empty() {
            let artist = if self.source.is_empty() {
                artist.clone()
            } else {
                format!("{} ({artist})", self.source)
            };
            format!("{artist} - {title}{version}")
        } else if !title.is_empty() {
            format!("{title}{version}")
        } else {
            self.path
                .file_name()
                .map_or(String::new(), |f| f.to_string_lossy().into_owned())
        };
        if self.licence.is_empty() {
            full
        } else {
            format!("{full} ({})", self.licence)
        }
    }
}

/// What a leaderboard reply says about its map (stable sets these on the beatmap as it reads the reply): the submission status, beatmap and
/// set ids, a featured artist's licence text, the online offset (a change while you have your own offset resets yours, and says so:
/// returned), the display title string and, for a map never played here, the personal best's date as its last played one.
pub fn apply_reply(d: &mut Diff, b: &crate::leaderboard::Board) -> Option<String> {
    d.replied = true;
    if b.has_status {
        d.status = b.status as u8
    }
    if let Some((id, set)) = b.ids {
        (d.ids[0], d.ids[1]) = (id, set)
    }
    if let Some(l) = &b.licence {
        d.licence = l.clone()
    }
    let mut msg = None;
    if let Some(o) = b.offset {
        if o != d.offsets.1 && d.offsets.0 != 0 {
            msg = Some(format!(
                "New online offset available.  Adjusting overall local offset from {} to {o}.",
                d.offsets.0
            ));
            d.offsets.0 = 0;
        }
        d.offsets.1 = o;
    }
    if let Some(t) = &b.title {
        d.title_font = t.clone()
    }
    // a map with no last played date takes the online personal best's
    if let Some(p) = b.personal.as_ref().filter(|_| d.last_played == 0) {
        d.last_played = p.score.timestamp_ticks
    }
    msg
}

impl Diff {
    /// Values for play mode `m`: stars in the mode the map plays in (its own, or `m` for osu! maps); the grade in `m`.
    pub fn set_play_mode(&mut self, m: i32) {
        self.app_mode = if self.mode != 0 { self.mode } else { m };
        let a = self.app_mode.clamp(0, 3) as usize;
        (self.stars, self.mod_stars, self.grade) = (
            self.stars_by[a],
            self.mod_stars_by[a].clone(),
            self.grades[db_grade_slot(m)],
        );
    }
}

/// Difficulty-affecting mods for a map of `mode`: osu! EZ HD HR DT HT FL; taiko, catch, mania EZ HR DT HT.
pub(crate) fn diff_mods(mods: i32, mode: i32) -> i32 {
    use crate::modselect::{DT, EZ, FL, HD, HR, HT};
    mods & if mode == 0 {
        EZ | HD | HR | DT | HT | FL
    } else {
        EZ | HR | DT | HT
    }
}

impl Diff {
    /// A mania map's own key count, or the converter's for an osu! map.
    pub fn mania_keys(&self) -> usize {
        if self.mode == 3 {
            self.cs.round_ties_even() as usize
        } else {
            osm_beatmap::mania::convert_keys_from(
                (self.sliders + self.spinners) as i32,
                (self.circles + self.sliders + self.spinners) as i32,
                self.cs as f32,
                self.od as f32,
            )
        }
    }
    /// The key count played with `mods`.
    pub fn mania_keys_with(&self, mods: i32) -> usize {
        osm_beatmap::mania::keys_with(self.mode == 3, self.mania_keys(), mods)
    }
    /// The mods its rating table is keyed by (stable's `MaskRelevantMods`): mania adds the key mod of the key count played (none at the map's
    /// own count; Co-op only shows as the doubled count's key mod, K1-K3 and Co-op are masked away).
    pub(crate) fn rating_mods(&self, mods: i32) -> i32 {
        if self.app_mode != 3 {
            return diff_mods(mods, self.app_mode);
        }
        use crate::modselect::{DT, EZ, HR, HT};
        use osm_beatmap::mania::mods::*;
        osm_beatmap::mania::canonical_key_mods_with(self.mode == 3, self.mania_keys(), mods)
            & (EZ | HR | DT | HT | KEY4 | KEY5 | KEY6 | KEY7 | KEY8 | KEY9)
    }
}

/// Stable's last-added map after an import (`BeatmapManager.LastAddedMap`): of the difficulties not in `before`, the last one processed —
/// the changed folders in `order`'s order (a full process: every folder by name), each folder's .osu files by name.
pub fn last_added(
    before: &std::collections::HashSet<PathBuf>,
    sets: &[Vec<Diff>],
    order: &[PathBuf],
) -> Option<PathBuf> {
    let up = |p: Option<&std::ffi::OsStr>| {
        p.map_or(String::new(), |s| s.to_string_lossy().to_uppercase())
    };
    sets.iter()
        .flatten()
        .filter(|d| !before.contains(&d.path))
        .max_by_key(|d| {
            let dir = d.path.parent();
            (
                dir.and_then(|f| order.iter().position(|o| o == f))
                    .unwrap_or(usize::MAX),
                up(dir.and_then(Path::file_name)),
                up(d.path.file_name()),
            )
        })
        .map(|d| d.path.clone())
}

/// |star rating| of the map with the current mods (its own mode's table in osu!.db); 0 for a combination it lacks (song select rates
/// the selected set's maps for it in the background).
fn mod_stars(d: &Diff, mods: i32) -> f64 {
    let m = d.rating_mods(mods);
    // (osmium's beatmap source: nothing is calculated, so a combination the source lacks shows the nomod rating)
    d.mod_stars
        .iter()
        .find(|s| s.0 == m)
        .map(|s| s.1.abs())
        .or(d
            .stars
            .filter(|_| m == 0 || crate::extras::source_ratings::active()))
        .unwrap_or(0.0)
}

/// The signed-in user's recommended star rating: pp^0.4 · 0.195 once their stats arrived with pp > 0, else 0 (guests: the easiest).
fn recommended_stars() -> f64 {
    stars_for_pp(
        crate::bancho::ME
            .read()
            .ok()
            .and_then(|m| m.as_ref().and_then(|m| m.stats.as_ref()).map(|s| s.pp))
            .unwrap_or(0),
    )
}
fn stars_for_pp(pp: i32) -> f64 {
    if pp > 0 {
        (pp as f64).powf(0.4) * 0.195
    } else {
        0.0
    }
}

/// `DateTime.Now.Ticks`: local wall-clock time (stable compares it with the UTC dates osu!.db holds, so groups shift by the UTC offset).
/// `DateTime.UtcNow.Ticks`
fn utc_ticks() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_micros() as i64 * 10)
        + TICKS_UNIX
}

pub(crate) fn now_ticks() -> i64 {
    let utc = utc_ticks() - TICKS_UNIX;
    #[cfg(unix)]
    #[allow(clippy::unnecessary_cast)] // `c_long` is i32 on 32-bit targets
    let off = unsafe {
        let (t, mut tm) = (
            libc::time(std::ptr::null_mut()),
            std::mem::zeroed::<libc::tm>(),
        );
        libc::localtime_r(&t, &mut tm);
        tm.tm_gmtoff as i64
    };
    #[cfg(windows)]
    let off = unsafe {
        let (t, mut l, mut u) = (
            libc::time(std::ptr::null_mut()),
            std::mem::zeroed::<libc::tm>(),
            std::mem::zeroed::<libc::tm>(),
        );
        libc::localtime_s(&mut l, &t);
        libc::gmtime_s(&mut u, &t);
        // the two dates are at most a day apart; a year change means New Year's Eve/Day
        let days = match l.tm_year.cmp(&u.tm_year) {
            std::cmp::Ordering::Equal => l.tm_yday - u.tm_yday,
            o => o as i32,
        };
        (((days * 24 + l.tm_hour - u.tm_hour) * 60 + l.tm_min - u.tm_min) * 60 + l.tm_sec
            - u.tm_sec) as i64
    };
    #[cfg(target_os = "wasi")]
    let off = unsafe {
        let (t, mut tm) = (
            libc::time(std::ptr::null_mut()),
            std::mem::zeroed::<libc::tm>(),
        );
        libc::localtime_r(&t, &mut tm);
        tm.__tm_gmtoff as i64
    };
    // shortcut: UTC on other platforms
    #[cfg(not(any(unix, windows, target_os = "wasi")))]
    let off = 0i64;
    utc + off * 10_000_000 + TICKS_UNIX
}

/// .NET ticks of 1999-01-01 and of the Unix epoch
const TICKS_1999: i64 = 630_507_456_000_000_000;
const TICKS_UNIX: i64 = 621_355_968_000_000_000;

/// What stable puts in the carousel for group `mode`: (header, maps); one `None` entry = no headers
/// (No Grouping, Favourites, My Maps). Empty groups are left out. `every`: all maps (collections look maps up by MD5 in
/// the whole library, `list` is star-filtered); `now`: .NET ticks.
/// `mods`: the current mods (star ratings; stable regroups only on a rebuild, not when the mods change).
/// Favourites is empty: online only (NOTES "Deferred").
#[allow(clippy::too_many_arguments)]
fn group_maps<'a>(
    mode: &str,
    list: Vec<&'a Diff>,
    every: &[&'a Diff],
    l: &dyn Fn(&str) -> String,
    collections: &[(String, Vec<String>)],
    user: &str,
    now: i64,
    mods: i32,
) -> Vec<(Option<String>, Vec<&'a Diff>)> {
    let pick =
        |f: &dyn Fn(&Diff) -> bool| list.iter().copied().filter(|d| f(d)).collect::<Vec<_>>();
    let stars = |d: &Diff| mod_stars(d, mods);
    let fmt = |k: &str, n: i64| l(k).replace("{0}", &n.to_string());
    let mut g: Vec<(String, Vec<&'a Diff>)> = vec![];
    match mode {
        // First character: a digit → "0-9", A-Z, anything else (or empty) → Other
        "Artist" | "Title" | "Creator" => {
            g = std::iter::once("0-9".to_string())
                .chain(('A'..='Z').map(String::from))
                .chain([l("BeatmapTreeManager_Other")])
                .map(|n| (n, vec![]))
                .collect();
            for &d in &list {
                let key = match mode {
                    "Artist" => &d.artist,
                    "Title" => &d.title,
                    _ => &d.creator,
                };
                let i = match key.chars().next() {
                    Some(c) if c.is_numeric() => 0,
                    Some(c) if c.to_ascii_uppercase().is_ascii_uppercase() => {
                        1 + (c.to_ascii_uppercase() as usize - 'A' as usize)
                    }
                    _ => 27,
                };
                g[i].1.push(d);
            }
        }
        "Rank" => {
            g.push((l("BeatmapTreeManager_SilverSS"), pick(&|d| d.grade == 0)));
            g.push((l("BeatmapTreeManager_SilverS"), pick(&|d| d.grade == 1)));
            for (n, k) in [("SS", 2), ("S", 3), ("A", 4), ("B", 5), ("C", 6), ("D", 7)] {
                g.push((n.into(), pick(&|d| d.grade == k)))
            }
            g.push((
                l("BeatmapTreeManager_NoRankAchieved"),
                pick(&|d| d.grade >= 8),
            ));
        }
        "Difficulty" => {
            g.push(("Below 1 star".into(), pick(&|d| stars(d) < 1.0)));
            for n in 1..=10 {
                g.push((
                    format!("{n} Star{}", if n != 1 { "s" } else { "" }),
                    pick(&|d| (n as f64..n as f64 + 1.0).contains(&stars(d))),
                ))
            }
            g.push(("Above 10 stars".into(), pick(&|d| stars(d) >= 11.0)));
        }
        "Length" => {
            let ms = |d: &Diff| d.length_ms as i64;
            for n in 1..6 {
                g.push((
                    fmt("BeatmapTreeManager_MinutesOrLess", n),
                    pick(&|d| ((n - 1) * 60000..n * 60000).contains(&ms(d))),
                ))
            }
            g.push((
                fmt("BeatmapTreeManager_MinutesOrLess", 10),
                pick(&|d| (300000..600000).contains(&ms(d))),
            ));
            g.push((
                fmt("BeatmapTreeManager_OverMinutes", 10),
                pick(&|d| ms(d) >= 600000),
            ));
        }
        "BPM" => {
            for n in 1..6 {
                g.push((
                    fmt("BeatmapTreeManager_UnderBPM", n * 60),
                    pick(&|d| ((n - 1) as f64 * 60.0..n as f64 * 60.0).contains(&d.top_bpm)),
                ))
            }
            g.push((
                fmt("BeatmapTreeManager_OverBPM", 300),
                pick(&|d| d.top_bpm > 300.0),
            ));
        }
        // Today (< 24 h), Yesterday (< 2 d), Last Week (< 7 d), 1 month(s) ago (< 30 d), 2-5 months ago (30-day steps),
        // Over 5 months ago, Never (before 1999)
        "Date" | "Last_Played" => {
            let day = 864_000_000_000i64;
            g = [
                l("BeatmapTreeManager_Today"),
                l("BeatmapTreeManager_Yesterday"),
                l("BeatmapTreeManager_LastWeek"),
            ]
            .into_iter()
            .chain((1..=5).map(|n| fmt("BeatmapTreeManager_MonthsAgo", n)))
            .chain([
                fmt("BeatmapTreeManager_OverMonthsAgo", 5),
                l("BeatmapTreeManager_Never"),
            ])
            .map(|n| (n, vec![]))
            .collect();
            for &d in &list {
                let t = if mode == "Date" {
                    d.date
                } else {
                    d.last_played
                };
                let age = now - t;
                let i = if t < TICKS_1999 {
                    9
                } else if age >= 150 * day {
                    8
                } else if let Some(m) = (2..=5).rev().find(|&m| age >= 30 * (m - 1) * day) {
                    2 + m as usize
                } else if age >= 7 * day {
                    3
                } else if age >= 2 * day {
                    2
                } else if age >= day {
                    1
                } else {
                    0
                };
                g[i].1.push(d);
            }
        }
        "RankedStatus" => {
            for (k, f) in [
                ("MapStatus_Ranked", &[4u8, 5][..]),
                ("MapStatus_Qualified", &[6]),
                ("MapStatus_Pending", &[2]),
                ("MapStatus_NotSubmitted", &[1]),
                ("MapStatus_Unknown", &[0]),
                ("MapStatus_Loved", &[7]),
            ] {
                g.push((l(k), pick(&|d| f.contains(&d.status))))
            }
        }
        // osu! and mania maps by the key count they play with the current mods, 1 to 18
        "Mania_Keys" => {
            for n in 1..=18 {
                g.push((
                    fmt("BeatmapTreeManager_Keys", n as i64),
                    pick(&|d| (d.mode == 0 || d.mode == 3) && d.mania_keys_with(mods) == n),
                ))
            }
        }
        "Mode" => {
            for (m, n) in ["osu!", "osu!taiko", "osu!catch", "osu!mania"]
                .into_iter()
                .enumerate()
            {
                g.push((n.into(), pick(&|d| d.mode == m as i32)))
            }
        }
        // collection.db order (stable keeps them in a SortedDictionary); a collection's maps in its own order, missing ones skipped
        "Collection" => {
            let by_md5: HashMap<&str, &'a Diff> =
                every.iter().rev().map(|d| (d.md5.as_str(), *d)).collect();
            let mut cs: Vec<&(String, Vec<String>)> = collections.iter().collect();
            cs.sort_by(|a, b| cmp_text(&a.0, &b.0));
            for (name, md5s) in cs {
                g.push((
                    name.clone(),
                    md5s.iter()
                        .filter_map(|m| by_md5.get(m.as_str()).copied())
                        .collect(),
                ))
            }
        }
        "Online_Favourites" => return vec![(None, vec![])],
        "My_Maps" => {
            return vec![(
                None,
                pick(&|d| d.creator.to_lowercase() == user.to_lowercase()),
            )]
        }
        _ => return vec![(None, list)],
    }
    g.into_iter()
        .filter(|e| !e.1.is_empty())
        .map(|(n, v)| (Some(n), v))
        .collect()
}

/// Random's roll: updates to wait before the next step, updates
/// counted since the last step, the 120/s update clock, its start, the difficulty it is on (stable's panel index: every visible
/// difficulty, also the hidden ones of collapsed sets), the map whose info stays up, whether the beatmap is still cleared (default
/// background) or a difficulty of the expanded set got selected on the way, and steps left
struct Roll {
    speed: f32,
    count: u32,
    clock: f64,
    t0: f64,
    at: (usize, usize),
    info: (usize, usize),
    cleared: bool,
    left: u32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    None,
    Play,
    Back,
    /// the selected set changed: start its preview
    Preview,
    /// beatmap options dialog: F3 or the options button
    Options,
    /// mod selection: F1 or the mods button
    Mods,
    /// a feature this port doesn't have yet: "Not implemented"
    NotImplemented,
    /// the user panel was clicked: sign in, or the profile
    User,
    /// the leaderboard's update icon was clicked: update the selected map (`update_started`)
    UpdateMap,
    /// the forum button was clicked: the selected map's web pages
    Forum,
    /// a leaderboard row was clicked: show that score's ranking (`score`)
    Score(usize),
    /// a leaderboard row was right-clicked: its score management dialog
    ScoreMenu(usize),
    /// the mode menu picked another play mode (`play_mode`)
    ModeChanged,
}

/// A carousel row: a collapsed set (`None`) or one difficulty of the expanded set; group header g is `(HEAD + g, None)` (its panel `(HEAD + g, 0)`).
type Key = (usize, Option<usize>);
const HEAD: usize = usize::MAX / 2;

/// Group header colours: closed, holding the selected map, open
const HEAD_BLUE: [f32; 3] = [35.0, 50.0, 143.0];
const HEAD_SEL: [f32; 3] = [35.0, 90.0, 193.0];
const HEAD_OPEN: [f32; 3] = [163.0, 240.0, 44.0];

/// The group left open when song select was left (stable's static): reopened on the next entry.
static LAST_OPEN: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Per-panel animation state (positions in virtual units, content coordinates).
/// One per difficulty, like stable: a collapsed set is drawn by its first visible difficulty's panel (the head), which stays
/// the same panel when the set expands. `exp`: since when it shows its extras (`SongSelect::extras`: stars), `open`: since when its set
/// is expanded (the thumbnail fades in again); NaN while not. `tint`: the thumbnail's grey fade (start, from, to; 300 ms).
/// `ext`: the extras' (difficulty name, mode and rank icons) 300 ms fade (start, from, to).
#[derive(Clone, Copy)]
struct Panel {
    x: f32,
    y: f32,
    /// the target `update` eases x / y to
    to: (f32, f32),
    born: f64,
    col: ([f32; 3], [f32; 3], f64, f64),
    exp: f64,
    open: f64,
    tint: (f64, f32, f32),
    ext: (f64, f32, f32),
    /// in the carousel's update window (see `SongSelect::update`)
    live: bool,
    /// its row was shown last frame (else it is hidden: a collapsed set's other difficulties, the search's)
    shown: bool,
    /// thumbnail: (last drawn, ms drawn in a row, loaded at)
    thumb: [f64; 3],
}

impl Panel {
    fn at(x: f32, y: f32) -> Self {
        Panel {
            x,
            y,
            to: (x, y),
            born: f64::NAN,
            col: ([0.0; 3], [0.0; 3], f64::MIN, 0.0),
            exp: f64::NAN,
            open: f64::NAN,
            tint: (f64::MIN, 50.0, 50.0),
            ext: (f64::MIN, 0.0, 0.0),
            live: false,
            shown: false,
            thumb: [f64::NAN, 0.0, f64::NAN],
        }
    }
    /// Hidden: stable unloads the panel (its sprites go, made again when it shows); it keeps its position.
    fn unload(&mut self) {
        *self = Panel {
            to: self.to,
            ..Panel::at(self.x, self.y)
        }
    }
}

/// a value in a linear 300 ms fade (start, from, to): the thumbnail's grey level, the extras' alpha
fn tint_at((t0, from, to): (f64, f32, f32), now: f64) -> f32 {
    from + (to - from) * ((now - t0) / 300.0).clamp(0.0, 1.0) as f32
}

const PINK: [f32; 3] = [235.0, 73.0, 153.0];
/// A leaderboard row's hover effects (stable's sprite hover: each tweens from where it is, over its whole time): the background
/// 0.3 ↔ 0.6 (200 ms), the rank number 0 ↔ 1 (`FadeIn` / `FadeOut` 100) and the avatar's tint white ↔ DarkGray (`FadeColour` 100).
#[derive(Clone, Copy, Debug)]
struct RowHover {
    on: bool,
    at: f64,
    from: [f32; 3],
}

impl RowHover {
    const IDLE: Self = Self {
        on: false,
        at: f64::MIN,
        from: [0.3, 0.0, 1.0],
    };
    /// (background alpha, rank alpha, avatar tint) at `now`
    fn at(&self, now: f64) -> [f32; 3] {
        let to = if self.on {
            [0.6, 1.0, 169.0 / 255.0]
        } else {
            [0.3, 0.0, 1.0]
        };
        let k = [200.0, 100.0, 100.0].map(|ms| ((now - self.at) / ms).clamp(0.0, 1.0) as f32);
        [0, 1, 2].map(|i| self.from[i] + (to[i] - self.from[i]) * k[i])
    }
    fn set(&mut self, on: bool, now: f64) {
        if on != self.on {
            self.from = self.at(now);
            (self.on, self.at) = (on, now)
        }
    }
}

/// The leaderboard's content x (virtual): the scroll container's −5 plus the 8 it keeps clear for its dragger on the left.
const SCORE_X: f32 = 3.0;
/// The leaderboard's status icons (built-in only): no records, unknown, not submitted, not ranked (pending), update available, lazer only
const LB_ICONS: [&str; 6] = [
    "selection-norecords",
    "selection-unknown",
    "selection-notsubmitted",
    "selection-notranked",
    "selection-update",
    "selection-lazeronly",
];
/// `Action::Score` / `score` index of the personal best
pub const PERSONAL_BEST: usize = usize::MAX;

const ORANGE: [f32; 3] = [233.0, 104.0, 0.0];
const BLUE: [f32; 3] = [0.0, 150.0, 236.0];
const WHITE: [f32; 3] = [255.0; 3];

fn bright(c: [f32; 3]) -> [f32; 3] {
    c.map(|v| (v * 1.4).min(255.0))
}

/// Lighten a colour by `f`.
fn lighten(c: [f32; 3], f: f32) -> [f32; 3] {
    let f = f * 0.5;
    c.map(|v| (v * (1.0 + 0.5 * f) + 255.0 * f).min(255.0))
}
/// easing 30 (OutBack) and 25 (OutElastic)
fn out_back(x: f32) -> f32 {
    let (s, x) = (1.70158, x.clamp(0.0, 1.0) - 1.0);
    x * x * ((s + 1.0) * x + s) + 1.0
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Face {
    Light,
    Regular,
    Bold,
    Awesome,
}

struct Tex {
    panel: Sp,
    star: Option<Sp>,
    top: Option<Sp>,
    bottom: Option<Sp>,
    buttons: Vec<(Sp, Option<Sp>)>,
    cookie: Option<Sp>,
    /// osmium's own: the cookie taken apart, for what moves inside it
    face: crate::extras::cookie::FaceCell,
    status: [Option<Sp>; 4],
    ranks: HashMap<u8, Sp>,
    modes: [Option<Sp>; 4],
    mode_btn: [Option<Sp>; 4],
    tab: Option<Sp>,
    mode_big: [Option<Sp>; 4],
    lb_icons: [Option<Sp>; 6],
    lb_spinner: Option<Sp>,
    /// the mode menu's icons (`mode-*-med`) and whether each is the built-in one
    mode_med: [Option<(Sp, bool)>; 4],
    forum: Option<Sp>,
    star2: Option<Sp>,
    /// `songselect-top` came from the built-in skin (then a black strip covers the top)
    top_builtin: bool,
    /// the search backdrop: always the built-in `menu-button-background` (a skin's one is only for the panels)
    search_bg: Option<Sp>,
    /// old-layout skin (skin.ini Version 1.0) with its own `selection-mods`: the buttons hang TopLeft from y 426 instead of
    /// sitting BottomLeft on the bottom edge
    old_buttons: bool,
    /// skin.ini `SongSelectActiveText` / `SongSelectInactiveText`: selected panel / the rest
    text: ([f32; 3], [f32; 3]),
}

/// Grouping tabs (the in-game branch), as `GROUPS` indices: No Grouping, By Difficulty, By Artist, Recently
/// Played, Collections (only when the virtual width is over 720).
const TABS: [usize; 5] = [0, 5, 1, 14, 10];
const GROUP_BLUE: [f32; 3] = [146.0, 195.0, 230.0];
const SORT_GREEN: [f32; 3] = [174.0, 210.0, 139.0];
const CRIMSON: [f32; 3] = [220.0, 20.0, 60.0];

pub struct SongSelect {
    /// the carousel: runs of adjacent difficulties of one folder (heads), built from `all` by `regroup`
    pub sets: Vec<Vec<Diff>>,
    /// every map as scanned, per folder
    pub all: Vec<Vec<Diff>>,
    /// group headers: name and their runs in `sets` (none without grouping); the last toggled one and
    /// whether it is open
    groups: Vec<(String, std::ops::Range<usize>)>,
    group_at: Option<usize>,
    group_open: bool,
    /// cfg `TreeSortMode` ("Show_All" = No Grouping); collection.db's (name, MD5s), cfg Username and DisplayStarsMinimum / Maximum:
    /// set by the caller, used by `regroup`
    pub group: String,
    pub collections: Vec<(String, Vec<String>)>,
    pub username: String,
    pub stars_range: (f64, f64),
    /// the Group / Sort / ranking list open (index, since); the one closing (index, closed at, open age then); hovered option; the
    /// option pressed (it clicks on release) and where
    drop: Option<(usize, f64)>,
    drop_close: Option<(usize, f64, f64)>,
    drop_hov: Option<usize>,
    drop_press: Option<(usize, (f32, f32))>,
    /// cfg `RankType` (forced to Local while not connected); the leaderboard reloaded by a ranking pick
    pub rank: String,
    /// online leaderboards: connected to bancho, a supporter, the user's friends (set by the caller every frame); every map's last
    /// reply this session by (MD5, mode); the request waiting for its delay or reply; the request to send for the caller (token, query
    /// without the credentials, see `leaderboard::query`); the shown rows' (user id, rank) and whether they're online; the personal
    /// best section (since) and the one fading out (since it went); the loading spinner (on, since, alpha then); the status icon
    /// (texture, since) and the one fading out (texture, since, alpha then)
    pub connected: bool,
    pub supporter: bool,
    /// no bancho server: the ranking list is hidden (Local only)
    pub offline: bool,
    pub friends: std::collections::HashSet<i32>,
    pub lb: crate::leaderboard::Session,
    pub score_request: Option<(u64, String)>,
    score_info: Vec<(i32, i32)>,
    score_replays: Vec<bool>,
    online_rows: bool,
    personal: Option<(Option<crate::leaderboard::Entry>, f64)>,
    personal_old: Option<(Option<crate::leaderboard::Entry>, f64, f64)>,
    pb_total: i32,
    pb_bg: RowHover,
    spinner: (bool, f64, f32),
    status_icon: Option<(usize, f64)>,
    status_old: Option<(usize, f64, f64, f32)>,
    top_icon: TopIcon,
    /// the avatars to download (`a.<server>/<id>`) for the caller, when each arrived (this screen's clock); when the rows were shown;
    /// the game clock minus this screen's (the session's requests are timed on it)
    pub avatar_requests: Vec<i32>,
    avatar_at: HashMap<i32, f64>,
    rows_at: f64,
    pub clock_offset: f64,
    /// the update icon hovered (on, since, LimeGreen amount then); clicked at (the update is running)
    icon_hover: (bool, f64, f32),
    update_at: Option<f64>,
    /// the forum button: shown (fading 300 ms: on, since, alpha then), hovered, clicked at (its scale pops 1.1 → 1 over 50 ms)
    forum_vis: (bool, f64, f32),
    forum_hov: bool,
    forum_click: f64,
    /// for the caller: a centre message to show (5000 ms), the collection whose menu a header right-click opened
    pub notice: Option<String>,
    pub collection_menu: Option<String>,
    /// last rebuild (the scroll is placed directly); `slide`: entry / grouping change, so the next layout starts its new panels off to the right
    built: f64,
    slide: bool,
    /// the carousel's update window starts over on the whole list (stable: after a sort or a search)
    win_reset: bool,
    /// that window: [first, end) in `items` order
    win: (usize, usize),
    /// place the scroll at once on this map's slot next frame (stable's search, before its selection)
    jump: Option<(usize, usize)>,
    /// the pointer is outside the window (set by the game each frame): nothing is hovered
    pub outside: bool,
    /// (set, difficulty)
    pub sel: (usize, usize),
    /// the current map while the carousel has no panel for it (`sel` = `NO_SEL`): stable keeps the beatmap, its music and info,
    /// with nothing selected in the list
    detached: Option<PathBuf>,
    /// a rebuild changed the selection: the next `update` reports it
    pending_preview: bool,
    /// `SongSelectThumbnails`; `MenuParallax` (set by the caller each frame, the cfg can change while open)
    pub thumbs: bool,
    pub parallax: bool,
    /// cfg ShowUnicode: panels and the info text use the unicode metadata
    pub unicode: bool,
    tex: Tex,
    menu_bg: Arc<Image>,
    fonts: HashMap<Face, fontdue::Font>,
    text: HashMap<(Face, String, u32), Arc<Image>>,
    images: HashMap<PathBuf, Option<Arc<Image>>>,
    /// for the caller: missing thumbnails to download as (set id, cache file); the ones already asked for
    pub thumb_requests: Vec<(i32, PathBuf, Option<PathBuf>)>,
    thumbs_asked: std::collections::HashSet<PathBuf>,
    /// background shown (kept until the next one is decoded); the one being decoded off the game thread
    bg: Arc<Image>,
    bg_load: Option<(PathBuf, mpsc::Receiver<Option<Arc<Image>>>)>,
    /// the background replaced at `.1` (fading out under the new one); NaN = no swap yet
    bg_old: Option<Arc<Image>>,
    bg_at: f64,
    /// background darkness and the last draw's time
    bg_dim: (f32, f64),
    panels: HashMap<(usize, usize), Panel>,
    /// scroll position (virtual units), velocity (units/ms), decay per ms; keep following the selection (keyboard navigation);
    /// scroll to the selection once with this decay (0 = place directly)
    scroll: f64,
    vel: f64,
    decay: f64,
    follow: bool,
    aim: Option<f64>,
    /// left-drag scrolling: (mouse y at the last move in px, ms since, moved > 80 px from the press point); press point
    drag: Option<(f32, f64, bool)>,
    press: (f32, f32),
    /// the panel the last carousel press landed on (stable's `mouseDownIndex`): a release over it clicks it; it is only cleared by such a
    /// click, so after a drag or a release elsewhere it stays for a later release (e.g. after a press the mode menu swallowed)
    down: Option<Key>,
    /// right button: pressed over a panel at this mouse position (clicks on release), or pressed elsewhere (scrolls while held)
    rpress: Option<(f32, f32)>,
    rscroll: bool,
    hovered: Option<Key>,
    /// the bottom buttons' and the cookie's `-over` sprites: (hovered, since, alpha then); they fade from the current alpha to
    /// 1 (hover) / 0.01 (leave) over 100 ms
    hover_btn: [(bool, f64, f32); 6],
    /// stable's `IsWidescreen` for the last window size: the 4:3 side margin, truncated to whole pixels, is above 0
    widescreen: bool,
    /// picking a match's map (stable's `SelectMulti`): Some(whether the play mode may change; not in the tag modes). No back button
    /// (Esc still goes back), no Mods button (F1 does nothing either), scores don't open
    pub multi: Option<bool>,
    /// keyboard cursor: a panel of another set that Up/Down moved to; Enter or ←/→ selects it; and its panel (stable's key-hover item,
    /// kept through a search that hides it)
    cursor: Option<Key>,
    cursor_pk: (usize, usize),
    back: crate::back::BackButton,
    /// (beat index, beat length) of the music, set by the caller each frame: drives the back chevron's heartbeat
    pub beat: Option<(i64, f64)>,
    prev_buttons: i32,
    entered: f64,
    prev_t: f64,
    inputs: Vec<Input>,
    /// wall ms the Exit transition started (NaN: not exiting): the cursor fades out over 300 ms
    pub exit_at: f64,
    /// fading out to another screen: clicks are refused but hovers go on (stable keeps checking hovers during the fade)
    pub leaving: bool,
    /// English `OsuString` table (the options panel's); a missing key shows the key
    pub loc: HashMap<String, String>,
    /// the cfg's sort (`TreeSortMode2`) `scan` sorted by
    pub sort: String,
    /// music clock, set by the caller each frame: (song ms, current timing point's offset, beat length); drives the big mode icon's and
    /// the cookie's beat pulse and the star bursts
    pub clock: Option<(f64, f64, f64)>,
    /// osmium's own: what moves inside the cookie
    floating: crate::extras::cookie::Floating,
    /// star bursts (born, screen y, distance, rotation from → to); song time at the last update
    stars: Vec<(f64, f32, f32, f32, f32)>,
    prev_song: f64,
    /// search text; when the filter runs (300 ms after the last change); search mode on/off since;
    /// matches of the last filter (None while "Searching...")
    /// maps selected this session (stable reads a selected map's headers again: the `drain` search filter)
    headers_read: std::collections::HashSet<PathBuf>,
    search: String,
    search_edit: crate::text_edit::TextEdit,
    search_due: Option<f64>,
    search_on: (bool, f64),
    found: Option<usize>,
    /// difficulties the search left visible, per set (empty: all)
    vis: Vec<Vec<bool>>,
    /// hover (on, since) of the tabs then the Group / Sort / ranking dropdown headers
    ui_hov: [(bool, f64); 8],
    /// leaderboard refresh: the selected difficulty changed at `lb_at`
    lb_at: f64,
    lb_for: (usize, usize),
    /// the leaderboard: the install (set by the caller; scores.db is read from it), the selected map's local scores in its play mode
    /// (best first), the list's scroll, the hovered row and since, the row pressed (rows click on release), the beat pulse's start
    /// (wall ms) and period
    pub inst: PathBuf,
    scores: Vec<osm_db::Score>,
    score_scroll: crate::options::Scroll,
    score_hov: (Option<usize>, f64),
    score_press: Option<(usize, (f32, f32), bool)>,
    pulse: (f64, f64),
    /// each row's background alpha (0.3, hovered 0.6, eased 0.3 per 200 ms) and the last draw's time
    score_bg: Vec<RowHover>,
    /// the list's drag, its scrollbar thumb (shown, since, alpha then) and the thumb hovered; bordered texts (pText's border effect)
    score_pan: crate::options::DragPan,
    score_bar: (bool, f64, f32),
    score_bar_hov: bool,
    score_bar_drawn: Option<[f32; 4]>,
    bordered: HashMap<(Face, String, u32), Arc<Image>>,
    /// Random's roll, while it runs; the maps selected before each roll (last 20); Shift held (set by
    /// the caller). The carousel's "menuclick"s (hover, keyboard cursor, roll) are stable's UI sound call: the caller plays them through
    /// its shared gate (dropped within 50 ms of the last UI sound, or while the window is inactive)
    roll: Option<Roll>,
    history: Vec<(usize, usize)>,
    pub shift: bool,
    /// stable's hover index: the panel the hover sound last played for, set to the
    /// selection by every selection too; its row's target is 45 to the left and the rows around it 10 apart (cleared once nothing is hovered)
    hover_ix: Option<(usize, usize)>,
    user: crate::menu::UserPanel,
    /// Play started: wall ms and the big mode icon's alpha then; the screen only draws its outro from here
    started: Option<(f64, f32)>,
    /// NXUI: what the title screen handed over (its background, for the switch back too); `nxui_intro`: this entry came straight
    /// from it (the screen animates in over it); `nxui_leave`: going back to it since (wall ms)
    pub nxui_from: Option<crate::extras::nxui::Handoff>,
    pub nxui_intro: bool,
    nxui_leave: Option<f64>,
    /// NXUI: going back, the title screen as it is this frame (running on behind this screen): where its cookie is and its extras
    pub nxui_live: Option<crate::extras::nxui::Handoff>,
    /// NXUI: how far up the mods panel is (0 to 1): the cookie sinks with it
    pub nxui_drop: f32,
    /// ModManager's mods, set by the caller each frame; the mods text image (text, window height)
    pub mods: i32,
    mods_img: Option<(String, usize, Option<Arc<Image>>)>,
    /// the play mode (0 osu!, 1 taiko, 2 catch, 3 mania; set by the caller before `enter`), when it last changed (NaN: on entry),
    /// the previous big mode icon fading out (mode, since, alpha then)
    pub play_mode: i32,
    mode_at: f64,
    big_old: Option<(usize, f64, f32)>,
    /// set by the caller each frame: the mania scroll speed ("12 (fixed)") while the selected map plays in mania, else empty
    pub speed_label: String,
    /// no playable beatmaps: stable's song select is exiting from its constructor and draws nothing (the global background, the
    /// notice and the cursor stay)
    pub no_maps: bool,
    picker: Picker,
    /// background star ratings: the worker, the next library map to check (one is scheduled per frame), the top-right status text
    /// (None: hidden), the "running in the background" notification shown; for the caller: notifications (text, colour, ms)
    calc: crate::starcalc::StarCalc,
    calc_next: usize,
    /// maps rated this session (every combination they have)
    rated: std::collections::HashSet<(PathBuf, i32)>,
    calc_text: Option<String>,
    calc_noted: bool,
    pub notify: Vec<(String, [u8; 3], f64)>,
}

/// The mode menu above the Mode button: four rows from the bottom (osu! first), each 280×80 at (button x, 344 − 80·i).
/// Row background: white pixel, colour (0,0,0,160) ((165,90,234,230) hovered: 10 ms in, 100 ms back); on open its alpha fades
/// 0 → 160/255 over 200 ms, row i 20·i ms later, and the colour alpha multiplies it; icon `mode-*-med` Centre (+40, +40) and the
/// name (24 pt bold, shadow) CentreLeft (+90, +40) fade in over 200 ms. Close: everything FadeOut 100. Hover: "click-short", the
/// built-in icon scales to 1.1 over 1000 ms (OutElastic), the name moves 10 right over 300 ms (Out); back the same way.
#[derive(Default)]
struct Picker {
    open: bool,
    at: f64,
    /// background / sprite alpha per row when it last opened or closed
    from: [(f32, f32); 4],
    /// NXUI's fan: how far out each was then
    fan: [f32; 4],
    /// NXUI: the mode picked from the fan and when, its icon zooming out
    burst: Option<(usize, f64)>,
    /// NXUI, as the mode last changed: where the Mode button's reel of modes was and its speed (modes, modes / s), and how far each big
    /// mode icon had faded in
    reel: (f32, f32),
    big: [f32; 4],
    /// per row: hovered, since, icon scale and name offset then; background colour hover (on, since)
    hov: [(bool, f64, f32, f32); 4],
    col: [(bool, f64); 4],
    labels: HashMap<(usize, u32), Arc<Image>>,
}

const ROW_BG: [f32; 4] = [0.0, 0.0, 0.0, 160.0];
const ROW_HI: [f32; 4] = [165.0, 90.0, 234.0, 230.0];

impl Picker {
    fn rect(x0: f32, i: usize) -> [f32; 4] {
        let y = 344.0 - 80.0 * i as f32;
        [x0, y, x0 + 280.0, y + 80.0]
    }
    /// (background fade alpha, icon / name alpha) of row `i`
    fn alpha(&self, i: usize, now: f64) -> (f32, f32) {
        let (b0, s0) = self.from[i];
        if self.open {
            let st = self.at + 20.0 * i as f64;
            (
                if now < st {
                    b0
                } else {
                    ((now - st) / 200.0).min(1.0) as f32 * 160.0 / 255.0
                },
                s0 + (1.0 - s0) * ((now - self.at) / 200.0).clamp(0.0, 1.0) as f32,
            )
        } else {
            let k = 1.0 - ((now - self.at) / 100.0).clamp(0.0, 1.0) as f32;
            (b0 * k, s0 * k)
        }
    }
    fn colour(&self, i: usize, now: f64) -> [f32; 4] {
        let (on, since) = self.col[i];
        let (a, b, ms) = if on {
            (ROW_BG, ROW_HI, 10.0)
        } else {
            (ROW_HI, ROW_BG, 100.0)
        };
        let f = if since == f64::MIN {
            1.0
        } else {
            ((now - since) / ms).clamp(0.0, 1.0) as f32
        };
        std::array::from_fn(|c| a[c] + (b[c] - a[c]) * f)
    }
    /// icon scale and name offset of row `i`
    fn hover_anim(&self, i: usize, now: f64) -> (f32, f32) {
        let (on, since, s0, d0) = self.hov[i];
        let t = (now - since) as f32;
        let (s1, d1) = if on { (1.1, 10.0) } else { (1.0, 0.0) };
        (
            s0 + (s1 - s0) * crate::back::out_elastic(t / 1000.0),
            d0 + (d1 - d0) * crate::skinned::ease_out(t / 300.0),
        )
    }
    fn set_open(&mut self, now: f64, open: bool) {
        if open == self.open {
            return;
        }
        self.from = std::array::from_fn(|i| self.alpha(i, now));
        self.fan = std::array::from_fn(|i| self.fan_out(i, now));
        (self.open, self.at) = (open, now);
        // showing resets the background colour
        if open {
            self.col = [(false, f64::MIN); 4]
        }
    }
    /// Hover of row `i` (only while open: hidden rows take no input).
    fn hover(&mut self, i: usize, on: bool, now: f64, sounds: &mut Vec<&'static str>) {
        if on == self.hov[i].0 {
            return;
        }
        let (s, d) = self.hover_anim(i, now);
        self.hov[i] = (on, now, s, d);
        self.col[i] = (on, now);
        if on {
            sounds.push("click-short")
        }
    }
}

/// Everything song select loads before it can open (`SongSelect::load`; it can be done on another thread).
pub struct Loaded {
    skin: SkinParts,
    menu_bg: Arc<Image>,
    fonts: HashMap<Face, fontdue::Font>,
}

/// What `SongSelect::load_skin` loaded.
pub struct SkinParts {
    tex: Option<Tex>,
    back: crate::back::BackButton,
    user: crate::menu::UserPanel,
}

impl SongSelect {
    pub fn new(
        sets: Vec<Vec<Diff>>,
        skin: &SkinLookup,
        res: &[&Resources],
        start: usize,
    ) -> Option<Self> {
        Self::with(sets, Self::load(skin, res)?, start)
    }
    pub fn load(skin: &SkinLookup, res: &[&Resources]) -> Option<Loaded> {
        let fonts: HashMap<Face, fontdue::Font> = [
            (Face::Light, "Aller_Lt"),
            (Face::Regular, "Aller"),
            (Face::Bold, "Aller_Bd"),
            (Face::Awesome, "FontAwesome"),
        ]
        .into_iter()
        .filter_map(|(f, n)| {
            res.iter()
                .find_map(|r| r.bytes(n))
                .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
                .map(|x| (f, x))
        })
        .collect();
        Some(Loaded {
            skin: Self::load_skin(skin, res),
            menu_bg: Arc::new(res.iter().find_map(|r| r.image_any("menu-background"))?),
            fonts,
        })
    }
    /// `load`, plus the fallback fonts the screen's texts first need (the ★, other scripts) warmed, so its first frames don't wait on
    /// them (for loading it ahead of time, off the game thread).
    pub fn preload(skin: &SkinLookup, res: &[&Resources]) -> Option<Loaded> {
        let l = Self::load(skin, res)?;
        if let Some(f) = l.fonts.get(&Face::Regular) {
            let _ = warm_fallback_fonts(f.clone(), vec![]).join();
        }
        Some(l)
    }
    pub fn with(
        sets: Vec<Vec<Diff>>,
        Loaded {
            skin:
                SkinParts {
                    tex,
                    back,
                    mut user,
                },
            menu_bg,
            fonts,
        }: Loaded,
        start: usize,
    ) -> Option<Self> {
        let tex = tex?;
        user.pos = (0.0, 433.0);
        // the fallback fonts the maps' non-Latin texts need, found off the game thread before panels scroll into view (each
        // character once: a font's first use, not every text, is what costs). Always run: it also warms every script's fonts for
        // leaderboard names, which an all-Latin library would otherwise load on the game thread
        let chars: std::collections::BTreeSet<char> = sets
            .iter()
            .flatten()
            .flat_map(|d| {
                [
                    &d.title,
                    &d.artist,
                    &d.creator,
                    &d.version,
                    &d.title_unicode,
                    &d.artist_unicode,
                    &d.source,
                ]
            })
            .flat_map(|s| s.chars())
            .filter(|c| !c.is_ascii())
            .collect();
        if let Some(f) = fonts.get(&Face::Regular) {
            warm_fallback_fonts(f.clone(), chars.into_iter().map(String::from).collect());
        }
        let start = sets
            .get(start)
            .and_then(|s| s.first())
            .map(|d| d.path.clone());
        let sel = (0, 0);
        let mut s = Self {
            sets: vec![],
            all: sets,
            groups: vec![],
            group_at: None,
            group_open: false,
            group: "Show_All".into(),
            collections: vec![],
            username: String::new(),
            stars_range: (0.0, 10.0),
            drop: None,
            drop_close: None,
            drop_hov: None,
            drop_press: None,
            rank: "Local".into(),
            connected: false,
            supporter: false,
            offline: crate::bancho::offline(),
            friends: Default::default(),
            lb: Default::default(),
            score_request: None,
            clock_offset: 0.0,
            avatar_at: HashMap::new(),
            score_info: vec![],
            score_replays: vec![],
            online_rows: false,
            personal: None,
            personal_old: None,
            pb_total: 0,
            pb_bg: RowHover::IDLE,
            spinner: (false, f64::MIN, 0.0),
            status_icon: None,
            status_old: None,
            top_icon: TopIcon::default(),
            avatar_requests: vec![],
            rows_at: f64::NAN,
            icon_hover: (false, f64::MIN, 0.0),
            update_at: None,
            forum_vis: (false, f64::MIN, 0.0),
            forum_hov: false,
            forum_click: f64::MIN,
            notice: None,
            collection_menu: None,
            built: f64::NAN,
            slide: true,
            win_reset: true,
            win: (0, 0),
            jump: None,
            outside: false,
            sel,
            thumbs: true,
            parallax: true,
            unicode: false,
            tex,
            bg: menu_bg.clone(),
            menu_bg,
            fonts,
            bg_load: None,
            bg_old: None,
            bg_at: f64::NAN,
            bg_dim: (0.6, f64::NAN),
            text: HashMap::new(),
            images: HashMap::new(),
            thumb_requests: vec![],
            thumbs_asked: Default::default(),
            panels: HashMap::new(),
            scroll: 0.0,
            vel: 0.0,
            decay: SCROLL_DECAY,
            follow: false,
            aim: None,
            drag: None,
            press: (0.0, 0.0),
            down: None,
            rpress: None,
            rscroll: false,
            hovered: None,
            hover_btn: [(false, f64::MIN, 0.01); 6],
            widescreen: true,
            cursor: None,
            cursor_pk: (0, 0),
            detached: None,
            pending_preview: false,
            back,
            multi: None,
            beat: None,
            prev_buttons: 0,
            entered: f64::NAN,
            prev_t: f64::NAN,
            inputs: vec![],
            exit_at: f64::NAN,
            leaving: false,
            loc: HashMap::new(),
            sort: "Title".into(),
            clock: None,
            floating: Default::default(),
            stars: vec![],
            prev_song: f64::NAN,
            headers_read: Default::default(),
            search: String::new(),
            search_edit: Default::default(),
            search_due: None,
            search_on: (false, f64::MIN),
            found: None,
            vis: vec![],
            ui_hov: [(false, f64::MIN); 8],
            lb_at: f64::NAN,
            lb_for: sel,
            inst: PathBuf::new(),
            scores: vec![],
            score_scroll: crate::options::Scroll {
                pos: 0.0,
                vel: 0.0,
                decay: -0.98,
                max: 0.0,
            },
            score_hov: (None, f64::MIN),
            score_press: None,
            pulse: (f64::NAN, 1050.0),
            score_bg: vec![],
            score_pan: Default::default(),
            score_bar: (false, f64::MIN, 0.0),
            score_bar_hov: false,
            score_bar_drawn: None,
            bordered: HashMap::new(),
            roll: None,
            history: vec![],
            shift: false,
            hover_ix: None,
            // the user panel sits right of the options button (x after the buttons + 96, y 429). The panel was built by the
            // title screen, and moving it puts `user-bg` (not the (−4, −4)-offset origin) at the new spot, so
            // everything sits 4 units right/down of a fresh panel: the box reaches the bottom edge
            user,
            started: None,
            nxui_from: None,
            nxui_intro: false,
            nxui_leave: None,
            nxui_live: None,
            nxui_drop: 0.0,
            mods: 0,
            mods_img: None,
            play_mode: 0,
            mode_at: f64::NAN,
            big_old: None,
            speed_label: String::new(),
            no_maps: false,
            picker: Picker {
                hov: [(false, f64::MIN, 1.0, 0.0); 4],
                col: [(false, f64::MIN); 4],
                ..Default::default()
            },
            calc: crate::starcalc::StarCalc::new(),
            calc_next: 0,
            rated: Default::default(),
            calc_text: None,
            calc_noted: false,
            notify: vec![],
        };
        s.rebuild(f64::NAN);
        if let Some(at) = start.and_then(|p| s.locate(&p, None)) {
            s.sel = at
        }
        s.lb_for = s.sel;
        Some(s)
    }

    /// Song select entered: the carousel is rebuilt with the
    /// caller's settings and `want` selected. If a group was open when the screen was last left, the selected map's group opens
    /// (that same group if the map is in it).
    /// `recommended`: `want` is a newly imported map — its set opens on the difficulty `SelectRecommendedDifficulty` picks (the one of
    /// the current play mode nearest the user's recommended stars, which is 0 when signed out; unrated ones count as 0; the first on a
    /// tie; the set's first when none is of that mode).
    pub fn enter(&mut self, now: f64, want: Option<&Path>, recommended: bool) {
        if self.group == "Search" {
            self.group = "Show_All".into()
        }
        let m = self.play_mode;
        self.all
            .iter_mut()
            .flatten()
            .for_each(|d| d.set_play_mode(m));
        // the library walk looks for maps to rate again, in the new mode
        self.calc_next = 0;
        // By Key Count is mania's only: back to No Grouping
        if m != 3 && self.group == MANIA_KEYS.0 {
            self.group = GROUPS[0].0.into();
            (self.panels, self.slide) = (HashMap::new(), true)
        }
        self.rebuild(now);
        if let Some(at) = want.and_then(|p| self.locate(p, None)) {
            self.sel = at;
            if recommended {
                self.sel = self.recommended(at.0);
                if let Some(g) = self.group_of(at.0) {
                    self.set_open(Some(g), true)
                }
            }
        }
        let last = LAST_OPEN.lock().unwrap().clone();
        if let (Some(name), Some(p)) = (last, self.selected().map(|d| d.path.clone())) {
            let g = self.groups.iter().position(|g| g.0 == name);
            if let Some(at) = g
                .and_then(|g| self.locate(&p, Some(g)))
                .or_else(|| self.locate(&p, None))
            {
                self.sel = at;
                if let Some(g) = self.group_of(at.0) {
                    self.set_open(Some(g), true)
                }
            }
        }
        (self.lb_for, self.slide, self.hover_ix) =
            (self.sel, true, (self.sel != NO_SEL).then_some(self.sel));
    }

    /// The carousel from `all` (then each group sorted): maps outside the star range
    /// (DisplayStarsMinimum / Maximum, uncalculated ones stay, over 10 stars stay when the maximum is 10) are left out, the
    /// rest grouped by `group`, sorted by `sort` within each group and cut into runs of one folder. The selected map stays selected
    /// (its first panel; with no panel for it, it stays current with nothing selected), groups start closed, a roll stops, the keyboard cursor goes and a search filters the new
    /// list. Panels of maps still in the same group keep their place and ease to their new rows.
    fn rebuild(&mut self, now: f64) {
        self.win_reset = true;
        let keep = self.selected().map(|d| d.path.clone());
        let hist: Vec<PathBuf> = self
            .history
            .iter()
            .filter_map(|&(s, d)| Some(self.sets.get(s)?.get(d)?.path.clone()))
            .collect();
        let gname = |s: &Self, i: usize| {
            s.group_of(i)
                .map_or(String::new(), |g| s.groups[g].0.clone())
        };
        let old: HashMap<(String, PathBuf), Panel> = self
            .panels
            .drain()
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|(k, p)| {
                if k.0 >= HEAD {
                    return Some(((self.groups.get(k.0 - HEAD)?.0.clone(), PathBuf::new()), p));
                }
                Some((
                    (gname(self, k.0), self.sets.get(k.0)?.get(k.1)?.path.clone()),
                    p,
                ))
            })
            .collect();
        let (sets, heads) = {
            let (min, max) = self.stars_range;
            let every: Vec<&Diff> = self.all.iter().flatten().collect();
            let list = every
                .iter()
                .copied()
                .filter(|d| {
                    d.stars
                        .is_none_or(|s| (s > 10.0 && max == 10.0) || (min..=max).contains(&s))
                })
                .collect();
            let l = |k: &str| self.l(k);
            let ticks = now_ticks();
            let (mut sets, mut heads): (Vec<Vec<Diff>>, Vec<(String, std::ops::Range<usize>)>) =
                (vec![], vec![]);
            for (name, mut maps) in group_maps(
                &self.group,
                list,
                &every,
                &l,
                &self.collections,
                &self.username,
                ticks,
                self.mods,
            ) {
                maps.sort_by(|a, b| cmp_maps(a, b, &self.sort, self.mods));
                let first = sets.len();
                for d in maps {
                    if sets.len() > first && folder(&sets[sets.len() - 1][0]) == folder(d) {
                        sets.last_mut().unwrap().push(d.clone())
                    } else {
                        sets.push(vec![d.clone()])
                    }
                }
                if let Some(n) = name {
                    heads.push((n, first..sets.len()))
                }
            }
            (sets, heads)
        };
        (self.sets, self.groups, self.group_at, self.group_open) = (sets, heads, None, false);
        (self.roll, self.cursor, self.hovered, self.hover_ix) = (None, None, None, None);
        // a map the new list has no panel for stays the current one, with nothing selected (while it still exists)
        self.sel = match keep.as_ref().map(|p| (p, self.locate(p, None))) {
            Some((_, Some(at))) => at,
            Some((p, None)) if self.all.iter().flatten().any(|d| &d.path == p) => {
                self.detached = keep.clone();
                NO_SEL
            }
            _ => (0, 0),
        };
        // (stable's list load selects the current map: the hover index goes to it)
        self.hover_ix = (self.sel != NO_SEL).then_some(self.sel);
        if keep.is_some() && keep == self.selected().map(|d| d.path.clone()) {
            self.lb_for = self.sel
        }
        self.history = hist.iter().filter_map(|p| self.locate(p, None)).collect();
        for i in 0..self.sets.len() {
            for d in 0..self.sets[i].len() {
                if let Some(p) = old.get(&(gname(self, i), self.sets[i][d].path.clone())) {
                    self.panels.insert((i, d), *p);
                }
            }
        }
        for g in 0..self.groups.len() {
            if let Some(p) = old.get(&(self.groups[g].0.clone(), PathBuf::new())) {
                self.panels.insert((HEAD + g, 0), *p);
            }
        }
        self.vis.clear();
        if !self.search.is_empty() && self.search_due.is_none() {
            // the search may move the selection to its only match: that map's music starts like any other selection's
            let mut a = Action::None;
            self.filter(&mut vec![], &mut a);
            self.pending_preview |= a == Action::Preview;
        }
        (self.aim, self.built) = (Some(0.0), now);
    }

    /// Group / tab picked: grouping by artist, creator, date, difficulty, length or title sorts by it too;
    /// the carousel is rebuilt with every group closed and its panels slide in anew.
    fn set_group(&mut self, now: f64, g: &str) {
        if self.group == g {
            return;
        }
        self.group = g.into();
        if matches!(
            g,
            "Artist" | "Creator" | "Date" | "Difficulty" | "Length" | "Title"
        ) {
            self.sort = g.into()
        }
        self.rebuild(now);
        self.set_open(None, false);
        (self.panels, self.slide) = (HashMap::new(), true);
    }

    /// Every frame stable re-sorts the selected set's run of shown panels when it is out of order (`List.Sort` with the carousel's
    /// comparer), so its difficulties reorder as their star ratings come in. Each panel keeps its map (and eases to its new row).
    /// Also during a random roll (its positions move along).
    fn sort_selected_set(&mut self) {
        let (s, d) = self.sel;
        if s >= self.sets.len() || d >= self.sets[s].len() || !self.shown(s, d) {
            return;
        }
        let (mut a, mut b) = (d, d + 1);
        while a > 0 && self.shown(s, a - 1) {
            a -= 1
        }
        while b < self.sets[s].len() && self.shown(s, b) {
            b += 1
        }
        let (sort, mods) = (self.sort.clone(), self.mods);
        let run = &self.sets[s][a..b];
        if run
            .windows(2)
            .all(|w| cmp_maps(&w[0], &w[1], &sort, mods) != std::cmp::Ordering::Greater)
        {
            return;
        }
        let mut order: Vec<usize> = (a..b).collect();
        osm_beatmap::net_sort::sort(
            &mut order,
            |&x, &y| cmp_maps(&self.sets[s][x], &self.sets[s][y], &sort, mods),
            osm_beatmap::net_sort::Kind::Comparer,
        );
        // old index -> new index, then move the maps and everything that points at them by index
        let mut to: Vec<usize> = (0..self.sets[s].len()).collect();
        for (k, &old) in order.iter().enumerate() {
            to[old] = a + k
        }
        let mut maps: Vec<Option<Diff>> = std::mem::take(&mut self.sets[s])
            .into_iter()
            .map(Some)
            .collect();
        let mut out: Vec<Option<Diff>> = vec![None; maps.len()];
        for (old, m) in maps.iter_mut().enumerate() {
            out[to[old]] = m.take()
        }
        self.sets[s] = out.into_iter().map(Option::unwrap).collect();
        if let Some(v) = self.vis.get_mut(s) {
            let old = v.clone();
            for (i, &x) in old.iter().enumerate() {
                v[to[i]] = x
            }
        }
        let mv = |p: (usize, usize)| if p.0 == s { (s, to[p.1]) } else { p };
        let mv_key = |k: Key| if k.0 == s { (s, k.1.map(|d| to[d])) } else { k };
        let panels: Vec<_> = self.panels.drain().collect();
        self.panels = panels
            .into_iter()
            .map(|(k, p)| (if k.0 < HEAD { mv(k) } else { k }, p))
            .collect();
        (self.sel, self.lb_for) = (mv(self.sel), mv(self.lb_for));
        for h in &mut self.history {
            *h = mv(*h)
        }
        if let Some(r) = self.roll.as_mut() {
            (r.at, r.info) = (mv(r.at), mv(r.info))
        }
        (self.down, self.hovered, self.cursor, self.hover_ix) = (
            self.down.map(mv_key),
            self.hovered.map(mv_key),
            self.cursor.map(mv_key),
            self.hover_ix.map(mv),
        );
        self.cursor_pk = mv(self.cursor_pk);
    }

    /// `SelectRecommendedDifficulty` in run `s`: its shown map of the play mode nearest the recommended stars (`recommended_stars`; the
    /// first on a tie), else the run's first shown map.
    fn recommended(&self, s: usize) -> (usize, usize) {
        let target = recommended_stars();
        let mut best = (f64::INFINITY, (s, self.first_shown(s)));
        for (d, x) in self.sets[s]
            .iter()
            .enumerate()
            .filter(|&(d, _)| self.shown(s, d))
        {
            let far = (mod_stars(x, self.mods) - target).abs();
            if x.app_mode == self.play_mode && far < best.0 {
                best = (far, (s, d))
            }
        }
        best.1
    }

    /// Maps deleted from disk leave the carousel, one panel at a time in list order. A removed selection moves to its closest
    /// neighbour: the next shown panel if it is of the same folder, else the previous shown one, else the next (hidden ones only when
    /// no shown panel is left). Landing in another folder than the old selection's picks that run's recommended difficulty. The open
    /// group stays open.
    pub fn remove_maps(&mut self, now: f64, gone: &[PathBuf]) {
        let mut list: Vec<(usize, usize)> = self
            .sets
            .iter()
            .enumerate()
            .flat_map(|(s, v)| (0..v.len()).map(move |d| (s, d)))
            .collect();
        let path = |k: (usize, usize)| &self.sets[k.0][k.1].path;
        let old = self.selected().map(|d| d.path.clone());
        let mut at = list.iter().position(|&k| k == self.sel);
        let mut i = 0;
        while i < list.len() {
            if !gone.contains(path(list[i])) {
                i += 1;
                continue;
            }
            if at == Some(i) {
                at = self.neighbour(&list, i, false)
            }
            list.remove(i);
            at = at.map(|a| if a > i { a - 1 } else { a });
        }
        let pick = at.map(|a| list[a]).map(|k| {
            if old.as_deref().and_then(Path::parent) == path(k).parent() {
                k
            } else {
                self.recommended(k.0)
            }
        });
        let want = pick.map(|k| path(k).clone());
        let open = self
            .group_at
            .map(|g| (self.groups[g].0.clone(), self.group_open));
        for set in &mut self.all {
            set.retain(|d| !gone.contains(&d.path))
        }
        self.all.retain(|s| !s.is_empty());
        self.rebuild(now);
        if let Some(at) = want.as_deref().and_then(|p| self.locate(p, None)) {
            (self.sel, self.hover_ix) = (at, Some(at))
        }
        if let Some((name, open)) = open {
            self.set_open(self.groups.iter().position(|g| g.0 == name), open)
        }
        // a new map: the beatmap-change effects run again
        if want != old {
            self.lb_at = f64::NAN
        }
    }

    fn neighbour(&self, list: &[(usize, usize)], i: usize, hidden: bool) -> Option<usize> {
        let ok = |j: &usize| hidden || self.shown(list[*j].0, list[*j].1);
        let next = (i + 1..list.len()).find(ok);
        let folder_of = |j: usize| self.sets[list[j].0][list[j].1].path.parent();
        if let Some(n) = next.filter(|&n| folder_of(n) == folder_of(i)) {
            return Some(n);
        }
        (0..i).rev().find(ok).or(next).or_else(|| {
            if hidden {
                None
            } else {
                self.neighbour(list, i, true)
            }
        })
    }

    /// "Delete ALL VISIBLE beatmaps": how many panels it counts (shown ones; grouped, only the open group's).
    pub fn visible_maps(&self) -> usize {
        self.order()
            .iter()
            .filter(|&&(s, _)| {
                self.groups.is_empty() || self.group_of(s).is_some_and(|g| self.is_open(g))
            })
            .count()
    }

    /// The collections dialog closed: a collection grouping is rebuilt from `collections`, the group open when it opened open again.
    pub fn reload_collections(&mut self, now: f64) {
        if self.group != "Collection" {
            return;
        }
        let open = LAST_OPEN.lock().unwrap().clone();
        self.rebuild(now);
        self.set_open(
            open.as_ref()
                .and_then(|n| self.groups.iter().position(|g| g.0 == *n)),
            open.is_some(),
        );
    }

    /// Sort picked: the same groups re-sorted, the open one stays open.
    fn set_sort(&mut self, now: f64, i: usize) {
        if self.sort == SORTS[i].0 {
            return;
        }
        self.sort = SORTS[i].0.into();
        let at = self
            .group_at
            .map(|g| (self.groups[g].0.clone(), self.group_open));
        self.rebuild(now);
        if let Some((name, open)) = at {
            self.set_open(self.groups.iter().position(|g| g.0 == name), open)
        }
    }

    /// the group holding run `i`
    fn group_of(&self, i: usize) -> Option<usize> {
        self.groups.iter().position(|g| g.1.contains(&i))
    }
    fn is_open(&self, g: usize) -> bool {
        self.group_open && self.group_at == Some(g)
    }
    fn set_open(&mut self, g: Option<usize>, open: bool) {
        (self.group_at, self.group_open) = (g, open && g.is_some());
        *LAST_OPEN.lock().unwrap() = g.filter(|_| open).map(|g| self.groups[g].0.clone());
    }
    /// maps of group `g` the search left (its header shows the count; none hides it)
    fn group_count(&self, g: usize) -> usize {
        self.groups[g]
            .1
            .clone()
            .map(|i| {
                (0..self.sets[i].len())
                    .filter(|&d| self.shown(i, d))
                    .count()
            })
            .sum()
    }

    /// A header clicked (on a header, then "select-expand"): it opens (closing the open one) or closes. Opening,
    /// its maps start at the header, each set 48 below the last.
    fn toggle_group(&mut self, g: usize, sounds: &mut Vec<&'static str>) {
        let open = !self.is_open(g);
        self.set_open(Some(g), open);
        self.hover_ix = Some((HEAD + g, 0));
        sounds.push("!select-expand");
        // (stable's `InitializeOpenGroupChildren`: every map of it goes to the header's position, 48 lower after each shown set's head;
        // the ones on screen there load, fading in over 200 ms)
        if let Some(h) = self.panels.get(&(HEAD + g, 0)).copied().filter(|_| open) {
            let mut y = h.y;
            for i in self.groups[g].1.clone() {
                let head = (0..self.sets[i].len()).find(|&d| self.shown(i, d));
                for d in 0..self.sets[i].len() {
                    let p = self
                        .panels
                        .entry((i, d))
                        .or_insert_with(|| Panel::at(f32::NAN, f32::NAN));
                    (p.x, p.y) = (h.x, y);
                    if (-20.0..=640.0).contains(&(y - self.scroll as f32)) {
                        p.born = self.prev_t
                    }
                    if head == Some(d) {
                        y += 48.0
                    }
                }
            }
        }
        self.aim = Some(0.99);
    }

    /// Shift+←/→ (`step` ±1) and Shift+Enter (0): from the last toggled group (else the selected map's),
    /// toggle the group `step` visible headers away, wrapping.
    fn step_group(&mut self, step: i32, sounds: &mut Vec<&'static str>) {
        let Some(start) = self.group_at.or_else(|| self.group_of(self.sel.0)) else {
            return;
        };
        let (n, mut g) = (self.groups.len() as i32, start);
        if step != 0 {
            loop {
                g = (g as i32 + step).rem_euclid(n) as usize;
                if g == start || self.group_count(g) > 0 {
                    break;
                }
            }
        }
        self.cursor = None;
        self.toggle_group(g, sounds);
    }

    /// The first panel of map `p` (in group `g` if given).
    fn locate(&self, p: &Path, g: Option<usize>) -> Option<(usize, usize)> {
        let runs = g.map_or(0..self.sets.len(), |g| self.groups[g].1.clone());
        runs.into_iter().find_map(|i| {
            self.sets[i]
                .iter()
                .position(|d| d.path == p)
                .map(|d| (i, d))
        })
    }

    /// Runs of the selected map's folder are expanded (every one: a sort can split a folder, state 3).
    fn expanded(&self, i: usize) -> bool {
        self.sets
            .get(self.sel.0)
            .is_some_and(|s| folder(&s[0]) == folder(&self.sets[i][0]))
    }

    /// `f` applied to the selected map, in the carousel and in `all`.
    pub fn edit_selected(&mut self, f: impl Fn(&mut Diff)) {
        let Some(p) = self.selected().map(|d| d.path.clone()) else {
            return;
        };
        self.sets
            .iter_mut()
            .chain(self.all.iter_mut())
            .flatten()
            .filter(|d| d.path == p)
            .for_each(f);
    }

    /// Picks play mode `m` (the mode menu): the big icon cross-fades (the old one FadeOut 300), the Mode button's icon pops in
    /// again, every map's stars / grade follow the new mode and the carousel is rebuilt (difficulties sort by their mode).
    fn change_mode(&mut self, now: f64, m: i32) {
        if m == self.play_mode {
            return;
        }
        self.big_old = Some((
            self.play_mode.clamp(0, 3) as usize,
            now,
            self.mode_alpha(now) * 70.0 / 255.0,
        ));
        (self.picker.reel, self.picker.big) = (self.nxui_reel(now), self.nxui_big(now));
        (self.play_mode, self.mode_at) = (m, now);
        self.all
            .iter_mut()
            .flatten()
            .for_each(|d| d.set_play_mode(m));
        self.rebuild(now);
        // an osu! map plays in the new mode: its leaderboard is asked for again
        if self.selected().is_some_and(|d| d.mode == 0) {
            self.refresh_scores(now, true)
        }
    }

    fn tex(skin: &SkinLookup) -> Option<Tex> {
        let get = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let builtin = |n: &str| {
            skin.find_in(n, osm_assets::Source::Builtin).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        Some(Tex {
            panel: get("menu-button-background")?,
            star: get("star"),
            top: get("songselect-top"),
            bottom: get("songselect-bottom"),
            buttons: ["mode", "mods", "random", "options"]
                .iter()
                .filter_map(|n| {
                    Some((
                        get(&format!("selection-{n}"))?,
                        get(&format!("selection-{n}-over")),
                    ))
                })
                .collect(),
            // built-in only (source flag 1), like the mode icons below
            cookie: builtin("menu-osu"),
            face: Default::default(),
            status: [
                "selection-ranked",
                "selection-approved",
                "selection-loved",
                "selection-question",
            ]
            .map(builtin),
            ranks: [
                (0, "XH"),
                (1, "SH"),
                (2, "X"),
                (3, "S"),
                (4, "A"),
                (5, "B"),
                (6, "C"),
                (7, "D"),
            ]
            .iter()
            .filter_map(|&(g, n)| Some((g, get(&format!("ranking-{n}-small"))?)))
            .collect(),
            // built-in only (source flag 1): a skin's mode-*-small is never used here
            modes: ["osu", "taiko", "fruits", "mania"].map(|m| builtin(&format!("mode-{m}-small"))),
            // the Mode button's icon is a normal lookup (source 7), so a skin can blank it
            mode_btn: MODE_FILES.map(|m| get(&format!("mode-{m}-small"))),
            mode_med: MODE_FILES.map(|m| {
                skin.find(&format!("mode-{m}-med")).map(|f| {
                    (
                        Sp {
                            img: Arc::new(f.img),
                            scale: f.scale,
                        },
                        matches!(f.source, osm_assets::Source::Builtin),
                    )
                })
            }),
            tab: get("selection-tab"),
            mode_big: MODE_FILES.map(|m| get(&format!("mode-{m}"))),
            star2: get("star2"),
            lb_icons: LB_ICONS.map(builtin),
            lb_spinner: builtin("beatmapimport-spinner"),
            forum: get("rank-forum"),
            old_buttons: !osm_assets::skin::SkinIni::load(skin.skin_dir.as_deref()).new_style()
                && skin
                    .find("selection-mods")
                    .is_some_and(|f| !matches!(f.source, osm_assets::Source::Builtin)),
            text: {
                let ini = osm_assets::skin::SkinIni::load(skin.skin_dir.as_deref());
                let c = |k: &str, d: [f32; 3]| {
                    ini.colour(k)
                        .map_or(d, |(r, g, b)| [r as f32, g as f32, b as f32])
                };
                (
                    c("SongSelectActiveText", [0.0; 3]),
                    c("SongSelectInactiveText", WHITE),
                )
            },
            search_bg: builtin("menu-button-background"),
            top_builtin: skin
                .find("songselect-top")
                .is_some_and(|f| matches!(f.source, osm_assets::Source::Builtin)),
        })
    }

    /// Another skin's sprites (Options > Skin), keeping the screen's state.
    pub fn reskin(&mut self, skin: &SkinLookup, res: &[&Resources]) {
        self.apply_skin(Self::load_skin(skin, res))
    }
    /// Another skin's sprites for this screen, loaded apart from it (it can be done on another thread), and putting them in.
    pub fn load_skin(skin: &SkinLookup, res: &[&Resources]) -> SkinParts {
        SkinParts {
            tex: Self::tex(skin),
            back: crate::back::BackButton::new(skin, res, true),
            user: crate::menu::UserPanel::new(skin, res, (0.0, 0.0)),
        }
    }
    pub fn apply_skin(&mut self, mut p: SkinParts) {
        if let Some(t) = p.tex {
            self.tex = t
        }
        self.back = p.back;
        p.user.pos = self.user.pos;
        self.user = p.user;
    }

    /// Starting the map: stable switches to Play at once (`ChangeMode(Play, false, 1000)`, no black
    /// fade) and keeps drawing this screen under the player for 1000 ms while its outro runs (`draw` after this call).
    pub fn start_play(&mut self, now: f64) {
        self.started = Some((now, self.mode_alpha(now)))
    }
    /// The outro is over (stable disposes the screen 1000 ms after the switch).
    pub fn outro_done(&self, now: f64) -> bool {
        self.started.is_some_and(|(s, _)| now - s >= 1000.0)
    }
    /// Beatmap-change flash: a full-screen additive white pixel, Fade 0.1 → 0 over
    /// 500 ms each time the selected difficulty changes (and on entry: starts true). Its alpha also drives the bloom pass.
    pub fn flash(&self, now: f64) -> f32 {
        if self.lb_at.is_nan() {
            0.0
        } else {
            0.1 * (1.0 - ((now - self.lb_at) / 500.0).clamp(0.0, 1.0) as f32)
        }
    }

    /// osmium's own, each frame: what moves inside the cookie, to the music playing (its map and song time).
    pub fn animate_cookie(&mut self, now: f64, music: Option<(&crate::menu::Track, f64)>) {
        if let Some(c) = &self.tex.cookie {
            self.floating.update(c, &self.tex.face, now, music, 1.0)
        }
    }

    /// beat phase 0..1 of the music clock (1000 ms cycles without one)
    fn beat_phase(&self, now: f64) -> f32 {
        let (num, len) = match self.clock {
            Some((t, off, bl)) if t - off > 0.0 && bl > 0.0 => ((t - off) % bl, bl),
            _ => (now.rem_euclid(1000.0), 1000.0),
        };
        (num / len) as f32
    }
    /// the big mode icon's alpha, set every frame until Play: (80 − 30·beat phase)/255
    fn mode_alpha(&self, now: f64) -> f32 {
        (80.0 - 30.0 * self.beat_phase(now)) / 255.0
    }

    pub fn selected(&self) -> Option<&Diff> {
        if self.sel == NO_SEL {
            let p = self.detached.as_ref()?;
            return self.all.iter().flatten().find(|d| &d.path == p);
        }
        self.sets.get(self.sel.0)?.get(self.sel.1)
    }

    /// Rows top to bottom: a collapsed set is one row, the selected set one row per difficulty; sets / difficulties the search hid are left
    /// out. Grouped, each group is a header (hidden when the search left none of its maps) followed by its sets only while open.
    fn rows(&self) -> Vec<Key> {
        let set = |i: usize| -> Vec<Key> {
            let ds: Vec<usize> = (0..self.sets[i].len())
                .filter(|&d| self.shown(i, d))
                .collect();
            if ds.is_empty() {
                vec![]
            } else if self.expanded(i) {
                ds.into_iter().map(|d| (i, Some(d))).collect()
            } else {
                vec![(i, None)]
            }
        };
        if self.groups.is_empty() {
            return (0..self.sets.len()).flat_map(set).collect();
        }
        let mut out = vec![];
        for (g, (_, runs)) in self.groups.iter().enumerate() {
            if self.group_count(g) == 0 {
                continue;
            }
            out.push((HEAD + g, None));
            if self.is_open(g) {
                out.extend(runs.clone().flat_map(set))
            }
        }
        out
    }

    /// stable's `ReturnToHoveredItem` target: the panel's slot y (a hidden one: the last shown panel's before it); a map in a closed
    /// group: the last toggled header's
    fn slot(&self, k: (usize, usize), keys: &[(usize, usize)], iys: &[f64]) -> Option<f64> {
        let k = if k.0 < HEAD && self.group_of(k.0).is_some_and(|g| !self.is_open(g)) {
            (HEAD + self.group_at?, 0)
        } else {
            k
        };
        keys.iter().position(|&x| x == k).map(|i| iys[i])
    }

    /// Every panel in stable's list order (each difficulty of each set, a group's header before its sets): its key, its row (None: hidden)
    /// and target y (a hidden one: the last shown one's, 152 before any, as stable counts it).
    fn items(
        &self,
        rows: &[Key],
        ys: &[f64],
    ) -> (Vec<(usize, usize)>, Vec<Option<usize>>, Vec<f64>) {
        let row_of: HashMap<(usize, usize), usize> = rows
            .iter()
            .enumerate()
            .map(|(i, &k)| (self.pk(k), i))
            .collect();
        let mut keys = vec![];
        let set = |keys: &mut Vec<(usize, usize)>, i: usize| {
            keys.extend((0..self.sets[i].len()).map(|d| (i, d)))
        };
        if self.groups.is_empty() {
            (0..self.sets.len()).for_each(|i| set(&mut keys, i))
        } else {
            for (g, (_, runs)) in self.groups.iter().enumerate() {
                keys.push((HEAD + g, 0));
                runs.clone().for_each(|i| set(&mut keys, i))
            }
        }
        let (mut y, mut row, mut iys) = (
            152.0,
            Vec::with_capacity(keys.len()),
            Vec::with_capacity(keys.len()),
        );
        for k in &keys {
            let r = row_of.get(k).copied();
            if let Some(r) = r {
                y = ys[r]
            }
            row.push(r);
            iys.push(y)
        }
        (keys, row, iys)
    }

    /// the panel showing row `k`: the difficulty, or the set's head when collapsed
    fn pk(&self, k: Key) -> (usize, usize) {
        (
            k.0,
            k.1.unwrap_or_else(|| {
                if k.0 >= HEAD {
                    0
                } else {
                    self.first_shown(k.0)
                }
            }),
        )
    }

    fn shown(&self, s: usize, d: usize) -> bool {
        self.vis.get(s).is_none_or(|v| v[d])
    }
    fn first_shown(&self, s: usize) -> usize {
        (0..self.sets[s].len())
            .find(|&d| self.shown(s, d))
            .unwrap_or(0)
    }
    /// A panel shows its difficulty name, icons and stars when expanded, or collapsed as the only shown map of its run (stable's single item)
    fn extras(&self, k: Key) -> bool {
        k.1.is_some()
            || k.0 < HEAD
                && (0..self.sets[k.0].len())
                    .filter(|&d| self.shown(k.0, d))
                    .count()
                    == 1
    }

    /// xorshift, 0..1 (not .NET's Random)
    /// stable's `Next(max)` on its shared generator
    fn rand(n: usize) -> usize {
        osm_beatmap::random::shared().next_max(n as i32) as usize
    }

    /// Random's roll is running (no beatmap-change effects meanwhile).
    pub fn rolling(&self) -> bool {
        self.roll.is_some()
    }

    /// Random / F2: with Shift, stop a roll and go back to the map before the last random;
    /// else stop a running roll, or start one (`roll`: the Random button) / select a random difficulty at once (F2, osmium's own; it rolls with `extras` off);
    /// then "click-short-confirm" (forced).
    fn random(
        &mut self,
        now: f64,
        sounds: &mut Vec<&'static str>,
        action: &mut Action,
        roll: bool,
    ) {
        if self.shift {
            self.stop_roll(now, sounds, action);
            if let Some(h) = self.history.pop() {
                self.select(h, sounds, action)
            }
        } else if self.roll.is_some() {
            self.stop_roll(now, sounds, action)
        } else if roll {
            self.start_roll(now, sounds)
        } else {
            let order = self.order();
            if order.len() >= 2 {
                if self.sel != NO_SEL {
                    self.history.push(self.sel)
                }
                if self.history.len() > 20 {
                    self.history.remove(0);
                }
                let to = order[Self::rand(order.len())];
                self.select(to, sounds, action);
            }
        }
        sounds.push("click-short-confirm");
    }

    /// Random roll start (needs 2+ difficulties and 2+ sets): the map is pushed to the history, the beatmap cleared (default
    /// background, leaderboard / forum button fade out, cookie unclickable; the info text stays) and the roll jumps to a random difficulty.
    fn start_roll(&mut self, now: f64, sounds: &mut Vec<&'static str>) {
        let order = self.order();
        if order.len() < 2 || order.iter().all(|o| o.0 == order[0].0) {
            return;
        }
        if self.sel != NO_SEL {
            self.history.push(self.sel)
        }
        if self.history.len() > 20 {
            self.history.remove(0);
        }
        // a random difficulty (stable picks beatmaps, so sets with more difficulties come up more often)
        let start = order[Self::rand(order.len())];
        // the stop rule (speed × 1.6 per step, stop once it passes rand(20, 50)), drawn up front
        let (mut sp, mut left) = (0.0001f32, 0u32);
        loop {
            sp *= 1.6;
            if sp > osm_beatmap::random::shared().next_range(20, 50) as f32 {
                break;
            }
            left += 1
        }
        self.roll = Some(Roll {
            speed: 0.0001,
            count: 0,
            clock: now,
            t0: now,
            at: self.sel,
            info: self.sel,
            cleared: true,
            left,
        });
        self.roll_to(start, sounds);
    }

    /// The roll reaches difficulty `to`. One of the expanded set is selected outright (silent while rolling, its background loads);
    /// any other gets the keyboard cursor with a "menuclick" (a collapsed set's hidden difficulties: nothing lights up and the list
    /// stays on that set). Nothing opens until the roll stops.
    fn roll_to(&mut self, to: (usize, usize), sounds: &mut Vec<&'static str>) {
        self.follow = true;
        let expanded = to.0 == self.sel.0;
        if let Some(r) = self.roll.as_mut() {
            r.at = to;
            r.cleared &= !expanded
        }
        if expanded {
            (self.cursor, self.sel, self.hover_ix) = (None, to, Some(to));
            return;
        }
        // a collapsed set's head row is (set, None); its hidden difficulties match no row
        (self.cursor, self.cursor_pk) = (
            Some((to.0, (to.1 != self.first_shown(to.0)).then_some(to.1))),
            to,
        );
        sounds.push("menuclick");
    }

    /// Every song-select update (120/s at 60 Hz, NOTES "Mode change"): once more updates than `speed` passed, a "menuclick",
    /// `speed` × 1.6 and the roll moves to the next difficulty (wrapping); it stops instead after the steps drawn in `start_roll`.
    fn roll_tick(&mut self, now: f64, sounds: &mut Vec<&'static str>, action: &mut Action) {
        const TICK: f64 = 1000.0 / 120.0;
        while let Some(r) = self.roll.as_mut().filter(|r| now - r.clock >= TICK) {
            r.clock += TICK;
            let c = r.count;
            r.count += 1;
            if c as f32 <= r.speed {
                continue;
            }
            r.count = 0;
            r.speed *= 1.6;
            let (stop, at) = (r.left == 0, r.at);
            r.left = r.left.saturating_sub(1);
            let order = self.order();
            if order.iter().all(|o| o.0 == order[0].0) {
                return self.stop_roll(now, sounds, action);
            }
            let next = order
                .iter()
                .position(|&o| o > at)
                .map_or(order[0], |i| order[i]);
            sounds.push("menuclick");
            if stop {
                return self.stop_roll(now, sounds, action);
            }
            self.roll_to(next, sounds);
        }
    }

    /// The roll stops (also Esc while rolling): the roll's difficulty is selected when it is in the expanded set, else the set's
    /// recommended difficulty (stable: state <= 1, a collapsed set's head or hidden difficulty). The beatmap was cleared, so this always counts as a change
    /// (select-expand, preview, flash, info fades).
    fn stop_roll(&mut self, _now: f64, sounds: &mut Vec<&'static str>, action: &mut Action) {
        let Some(r) = self.roll.take() else { return };
        self.cursor = None;
        let (s, d) = r.at;
        let to = if s == self.sel.0 {
            (s, d)
        } else {
            self.recommended(s)
        };
        self.lb_at = f64::NAN;
        if to.0 == self.sel.0 {
            (self.sel, self.hover_ix) = (to, Some(to));
            self.aim = Some(0.99);
            sounds.push("!select-expand");
            *action = Action::Preview
        } else {
            self.select(to, sounds, action)
        }
    }
    /// every visible (set, difficulty) in list order
    fn order(&self) -> Vec<(usize, usize)> {
        self.sets
            .iter()
            .enumerate()
            .flat_map(|(s, v)| (0..v.len()).map(move |d| (s, d)))
            .filter(|&(s, d)| self.shown(s, d))
            .collect()
    }

    /// Key presses for the search box (stable's always-focused text box, the caret kept at the end); returns its typing sounds. The
    /// filter runs 300 ms after the last change, meanwhile "Searching..."; emptying the box resets the search.
    pub fn search_input(
        &mut self,
        now: f64,
        edits: &[crate::text_edit::Edit],
    ) -> Vec<&'static str> {
        let old = self.search.clone();
        let sounds = self.search_edit.apply(&mut self.search, edits, false, 0);
        if self.search == old {
            return sounds;
        }
        if self.search.is_empty() {
            self.reset_search(now);
            return sounds;
        }
        self.search_due = Some(now + 300.0);
        self.found = None;
        // search mode on: the backdrop darkens and drops, the results line fades in
        if !self.search_on.0 {
            self.search_on = (true, now)
        }
        sounds
    }

    /// The search filter over the carousel.
    fn filter(&mut self, sounds: &mut Vec<&'static str>, action: &mut Action) {
        // every term must hold
        let now = utc_ticks();
        // a term stable can't parse throws out of its search (soft-handled: "An error occurred..."): the list stays as it was, the
        // results line keeps "Searching..." until the text changes
        let Ok(fs) = terms(&self.search.to_lowercase())
            .iter()
            .map(|t| search_filter(t, now))
            .collect::<Result<Vec<Filter>, ()>>()
        else {
            crate::notification::soft_error();
            return;
        };
        let c = SearchCtx {
            mods: self.mods,
            read: &self.headers_read,
        };
        self.vis = self
            .sets
            .iter()
            .map(|s| s.iter().map(|d| fs.iter().all(|f| f(d, &c))).collect())
            .collect();
        let order = self.order();
        self.found = Some(order.len());
        self.win_reset = true;
        // the list goes at once to the selection's slot (`ReturnToHoveredItem(0)`), then a new selection scrolls on from there
        // (the keyboard cursor's, while there is one: stable keeps it through a search)
        self.jump = Some(if self.cursor.is_some() {
            self.cursor_pk
        } else {
            self.sel
        });
        // all matches in one set: select its recommended match unless the selection is a visible difficulty of that set (`flag3`; never the
        // list's very first map, `num2 > 0`)
        if let Some(&f) = order.first().filter(|f| order.iter().all(|o| o.0 == f.0)) {
            if f != (0, 0) && (!self.shown(self.sel.0, self.sel.1) || self.sel.0 != f.0) {
                let to = self.recommended(f.0);
                self.select(to, sounds, action)
            }
        }
    }

    /// Everything visible again, the backdrop and results line go back.
    fn reset_search(&mut self, now: f64) {
        self.search.clear();
        self.vis.clear();
        self.search_due = None;
        self.win_reset = true;
        self.aim = Some(0.0);
        if self.search_on.0 {
            self.search_on = (false, now)
        }
    }

    /// English text of an `OsuString` key
    fn l(&self, k: &str) -> String {
        self.loc.get(k).cloned().unwrap_or_else(|| k.to_string())
    }

    /// Row y (content units) and the scroll range. +10 before, between and after the expanded difficulties and after an
    /// open header; a header gets +10 after a panel that is no header.
    fn row_ys(rows: &[Key], open: Option<usize>) -> (Vec<f64>, f64) {
        let (mut gap, mut prev, mut ys) = (0.0, None::<(bool, bool)>, vec![]);
        for (k, r) in rows.iter().enumerate() {
            let head = r.0 >= HEAD;
            let exp = if head {
                open == Some(r.0 - HEAD)
            } else {
                r.1.is_some()
            };
            if let Some((ph, pe)) = prev {
                if if head { !ph } else { pe || exp } {
                    gap += 10.0
                }
            }
            prev = Some((head, exp));
            ys.push(200.0 + gap + k as f64 * 48.0);
        }
        let range = gap + (rows.len().max(1) - 1) as f64 * 48.0;
        (ys, range)
    }

    fn base_colour(&self, k: Key) -> [f32; 3] {
        if k.0 >= HEAD {
            // Open, else holding the selected map, else plain
            let (g, cur) = (k.0 - HEAD, self.selected().map(|d| &d.path));
            let has = self.groups[g].1.clone().any(|i| {
                self.sets[i]
                    .iter()
                    .enumerate()
                    .any(|(d, m)| self.shown(i, d) && Some(&m.path) == cur)
            });
            return if self.is_open(g) {
                HEAD_OPEN
            } else if has {
                HEAD_SEL
            } else {
                HEAD_BLUE
            };
        }
        match k.1 {
            Some(d) if (k.0, d) == self.sel => WHITE,
            Some(_) => BLUE,
            None => {
                if self.sets[k.0].iter().any(|d| d.played) {
                    ORANGE
                } else {
                    PINK
                }
            }
        }
    }

    /// the keyboard cursor's panel is brightened ×1.4
    fn colour(&self, k: Key) -> [f32; 3] {
        let c = self.base_colour(k);
        if self.cursor == Some(k) {
            bright(c)
        } else {
            c
        }
    }

    /// panel background size (virtual)
    fn panel_size(&self) -> (f32, f32) {
        let p = &self.tex.panel;
        (
            p.img.w as f32 / p.scale as f32 * 0.625,
            p.img.h as f32 / p.scale as f32 * 0.625,
        )
    }

    fn select(&mut self, to: (usize, usize), sounds: &mut Vec<&'static str>, action: &mut Action) {
        self.cursor = None;
        // a map in a closed group opens it (on to the header)
        if let Some(g) = self.group_of(to.0).filter(|&g| !self.is_open(g)) {
            self.toggle_group(g, sounds)
        }
        self.hover_ix = Some(to);
        if to == self.sel {
            return;
        }
        if self
            .selected()
            .is_none_or(|d| folder(d) != folder(&self.sets[to.0][0]))
        {
            sounds.push("!select-expand");
            *action = Action::Preview
        } else {
            sounds.push("!select-difficulty")
        }
        // (its newly shown difficulties start at the set's head: `update`)
        self.sel = to;
        self.aim = Some(0.99);
    }

    /// Bottom buttons (virtual rect, BottomLeft at (x, 480), old layout TopLeft at (x, 426)): mode, mods, random, options (widescreen x 140).
    /// (a hidden button (`button_shown`) gets an empty rect and takes no room)
    fn button_rects(&self, _vw: f32) -> Vec<[f32; 4]> {
        let mut x = if self.widescreen { 140.0 } else { 120.0 };
        self.tex
            .buttons
            .iter()
            .enumerate()
            .map(|(i, (_, over))| {
                if !self.button_shown(i) {
                    return if self.tex.old_buttons {
                        [x, 426.0, x, 426.0]
                    } else {
                        [x, 480.0, x, 480.0]
                    };
                }
                // the `-over` sprite is the one that takes input: a skin's base sprite may be far bigger (art for the whole screen)
                let (w, h) = over.as_ref().map_or((0.0, 0.0), |o| {
                    (
                        o.img.w as f32 / o.scale as f32 * 0.625,
                        o.img.h as f32 / o.scale as f32 * 0.625,
                    )
                });
                let r = if self.tex.old_buttons {
                    [x, 426.0, x + w, 426.0 + h]
                } else {
                    [x, 480.0 - h, x + w, 480.0]
                };
                x += if i == 0 { 57.6 } else { 48.0 };
                r
            })
            .collect()
    }

    /// Bottom button `i` (mode, mods, random, options) exists: picking a match's map has no Mods button, and no Mode button in the tag modes.
    fn button_shown(&self, i: usize) -> bool {
        !matches!((self.multi, i), (Some(_), 1) | (Some(false), 0))
    }

    /// Tab sprites (index, rect): tab i at (vw − 55 − 74·i, 41) with its origin at texel (70, 12) of the 1× texture
    /// (right to left, built in the ctor).
    fn tab_rects(&self, vw: f32) -> Vec<(usize, [f32; 4])> {
        let Some(t) = &self.tex.tab else {
            return vec![];
        };
        let (tw, th) = crate::skinned::drawn_texels(t);
        let (tw, th) = (
            tw as f32 / t.scale as f32 * 0.625,
            th as f32 / t.scale as f32 * 0.625,
        );
        (0..if crate::width_scaled(vw) > 720.0 {
            5
        } else {
            4
        })
            .map(|i| {
                let x = crate::width_scaled(vw) - 55.0 - 74.0 * i as f32 - 70.0 * 0.625;
                (i, [x, 41.0 - 7.5, x + tw, 41.0 - 7.5 + th])
            })
            .collect()
    }

    /// Group, Sort and ranking dropdown headers (x, y, width); a header box is (width + 2) × 15. Group sits left of the
    /// "Sort" label: vw − 258 − its width; ranking at (5, 73.5), 190 wide.
    fn drop_boxes(&mut self, vw: f32, h: f32) -> [(f32, f32, f32); 3] {
        let sort_w = self.text_w(&self.l("SongSelection_Sort"), 22.0, false, h);
        let vw = crate::width_scaled(vw);
        [
            (vw - 258.0 - sort_w, 18.0, 118.0),
            (vw - 130.0, 18.0, 118.0),
            (5.0, 73.5, 190.0),
        ]
    }

    /// The cookie's centre (stable: 30 units over the bottom edge; NXUI: down to the edge itself while the mods panel is up).
    fn cookie_y(&self) -> f32 {
        450.0 + 30.0 * self.nxui_drop
    }

    /// The hover cookie's hit area: a circle of radius 0.55 · 250 / 2 units round its centre, whatever the texture's size.
    fn on_cookie(&self, vw: f32, m: (f32, f32)) -> bool {
        let (dx, dy, rad) = (m.0 - (vw - 40.0), m.1 - self.cookie_y(), 0.55 * 250.0 / 2.0);
        self.tex.cookie.is_some() && dx * dx + dy * dy < rad * rad
    }

    /// `keys`: ↑ ↓ (difficulty, crossing sets), ← → (set), `\n` play, `\x1b` back. `buttons`: raw held mouse buttons (the cursor expands on any;
    /// bit 0 left, bit 1 right); `taken`: an overlay took the mouse, so no clicks here; `wheel` in notches (+ = up).
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        now: f64,
        mouse: (f32, f32),
        buttons: i32,
        wheel: f32,
        keys: &[char],
        (w, h): (usize, usize),
        taken: bool,
    ) -> (Vec<&'static str>, Action) {
        let raw = buttons;
        if let Some(p) = self
            .selected()
            .map(|d| &d.path)
            .filter(|p| !self.headers_read.contains(*p))
        {
            self.headers_read.insert(p.clone());
        }
        let buttons = if taken || self.leaving { 0 } else { buttons };
        self.widescreen = is_widescreen(w, h);
        let r = h as f32 / 480.0;
        let vw = w as f32 / r;
        // `m` is for hover / hit tests: an overlay that has the mouse (volume knob, options panel, ...) leaves nothing here hovered
        // stable hovers nothing while the pointer is outside the window (its sprite hover test needs the mouse in the window rectangle);
        // a held button keeps a drag going
        let m = if taken || self.outside && buttons == 0 {
            (1e9, 1e9)
        } else {
            (mouse.0 / r, mouse.1 / r)
        };
        if self.prev_t.is_nan() {
            self.prev_t = now;
            self.entered = now
        }
        if self.built.is_nan() {
            self.built = now
        }
        let dt = (now - self.prev_t).clamp(0.0, 100.0);
        self.prev_t = now;
        let frames = (dt / (1000.0 / 60.0)) as f32;
        let (mut sounds, mut action) = (vec![], Action::None);
        // exiting (input handling off): the cursor follows the mouse, its buttons (expand) stay as they were
        let held = if self.exit_at.is_nan() {
            raw
        } else {
            self.inputs.last().map_or(0, |i| i.keys)
        };
        self.inputs.push(Input {
            t: now as i32,
            x: mouse.0,
            y: mouse.1,
            keys: held,
        });
        let cut = self.inputs.partition_point(|i| (i.t as f64) < now - 700.0);
        self.inputs.drain(..cut.saturating_sub(1));
        if self.all.is_empty() {
            return (
                sounds,
                if keys.contains(&'\x1b') {
                    Action::Back
                } else {
                    Action::None
                },
            );
        }
        self.sort_selected_set();
        self.rate_maps(h as u32);
        let (pressed, released) = (buttons & !self.prev_buttons, self.prev_buttons & !buttons);
        // raw: a press an overlay took (options back button) is not a new press here once the overlay lets go
        self.prev_buttons = raw;
        // the search filter, once typing paused for 300 ms
        if self.search_due.is_some_and(|t| now >= t) {
            self.search_due = None;
            self.filter(&mut sounds, &mut action)
        }
        let order = self.order();
        for &k in keys {
            let sel = self.sel;
            // with the cursor on a panel, Enter / ← / → select it (expanding its set) instead of playing / changing set; on a header they
            // toggle its group
            let head = self.cursor.filter(|c| c.0 >= HEAD).map(|c| c.0 - HEAD);
            // (stable's SelectRecommendedDifficulty on the cursor's set)
            let pick = self
                .cursor
                .filter(|_| head.is_none())
                .map(|c| self.recommended(c.0));
            let to = match k {
                'r' | 'l' if self.shift && !self.groups.is_empty() => {
                    self.step_group(if k == 'r' { 1 } else { -1 }, &mut sounds);
                    None
                }
                '\n' if self.shift && !self.groups.is_empty() => {
                    self.step_group(0, &mut sounds);
                    None
                }
                'r' | 'l' | '\n' if head.is_some() => {
                    self.toggle_group(head.unwrap(), &mut sounds);
                    None
                }
                'd' | 'u' | 'D' | 'U' | 'r' | 'l' if order.is_empty() => None,
                // Up / Down (PageUp / PageDown: 10): visible rows from the cursor (else the selection), wrapping, never past the start; a
                // difficulty of the selected set is selected, a panel of another set only gets the cursor ("menuclick")
                'd' | 'u' | 'D' | 'U' => {
                    // stable walks its whole list from the cursor's panel (else the selection's; a hidden one in an open group: from
                    // the group's header), counting shown panels, wrapping, and stops back at the start
                    let rows = self.rows();
                    let (ys, _) = Self::row_ys(&rows, self.group_at.filter(|_| self.group_open));
                    let (keys, row_of, _) = self.items(&rows, &ys);
                    let n = keys.len();
                    let step = if k.is_uppercase() { 10 } else { 1 };
                    let back = if k.eq_ignore_ascii_case(&'d') {
                        1
                    } else {
                        n - 1
                    };
                    let from = if self.cursor.is_some() {
                        self.cursor_pk
                    } else {
                        sel
                    };
                    let start = keys
                        .iter()
                        .position(|&x| x == from)
                        .map(|i| match self.group_at {
                            Some(g) if row_of[i].is_none() && self.group_open => {
                                keys.iter().position(|&x| x == (HEAD + g, 0)).unwrap_or(i)
                            }
                            _ => i,
                        });
                    start.and_then(|start| {
                        let (mut i, mut c) = (start, 0);
                        loop {
                            i = (i + back) % n;
                            if row_of[i].is_some() {
                                c += 1
                            }
                            if i == start || c >= step {
                                break;
                            }
                        }
                        match row_of[i].map(|r| rows[r]) {
                            Some((s, Some(d))) => {
                                self.follow = true;
                                Some((s, d))
                            }
                            r => {
                                (self.cursor, self.cursor_pk) =
                                    (Some(r.unwrap_or((keys[i].0, Some(keys[i].1)))), keys[i]);
                                self.follow = true;
                                sounds.push("menuclick");
                                None
                            }
                        }
                    })
                }
                'r' | 'l' if pick.is_some() => pick,
                // the next / previous set, on its recommended difficulty
                'r' => Some(
                    self.recommended(order.iter().find(|o| o.0 > sel.0).unwrap_or(&order[0]).0),
                ),
                'l' => order
                    .iter()
                    .rev()
                    .find(|o| o.0 < sel.0)
                    .or(order.last())
                    .map(|o| self.recommended(o.0)),
                '\n' if pick.is_some() => pick,
                '\n' => {
                    sounds.push("menuhit");
                    action = Action::Play;
                    None
                }
                // Esc ends a search first (`Keys.Escape`)
                '\x1b' if self.roll.is_some() => {
                    self.stop_roll(now, &mut sounds, &mut action);
                    None
                }
                '\x1b' if self.search_on.0 => {
                    self.reset_search(now);
                    None
                }
                '\x1b' => {
                    sounds.push("menuback");
                    action = Action::Back;
                    None
                }
                '\u{F003}' if self.roll.is_some() => None,
                '\u{F003}' => {
                    action = Action::Options;
                    None
                }
                '\u{F002}' => {
                    self.random(now, &mut sounds, &mut action, !crate::extras::enabled());
                    None
                }
                // Ctrl+1..4 (`ChangeMode`, no sound)
                '\u{F011}'..='\u{F014}' if self.multi == Some(false) => None,
                '\u{F011}'..='\u{F014}' => {
                    let m = k as i32 - 0xF011;
                    if m != self.play_mode {
                        self.change_mode(now, m);
                        action = Action::ModeChanged
                    }
                    None
                }
                '\u{F001}' if self.multi.is_some() => None,
                '\u{F001}' => {
                    sounds.push("click-short-confirm");
                    action = Action::Mods;
                    None
                }
                _ => None,
            };
            if let Some(to) = to {
                self.select(to, &mut sounds, &mut action)
            }
        }
        // wheel: ±0.4·(1 + min(|v|/2, 5)) per notch, decay 0.994, stops following; anywhere but the leaderboard, even over something
        // hovered (the layers that take the wheel already zeroed it)
        if wheel != 0.0 && !Self::over_scores(m) {
            for _ in 0..wheel.abs().round().max(1.0) as i32 {
                self.vel -= wheel.signum() as f64 * 0.4 * (1.0 + (self.vel.abs() / 2.0).min(5.0))
            }
            self.decay = 0.994;
            self.follow = false;
        }
        let (pw, ph) = self.panel_size();
        // chrome: back button, bottom buttons, cookie (hover sounds / fades; clicks)
        let inside = |r: [f32; 4]| m.0 >= r[0] && m.0 < r[2] && m.1 >= r[1] && m.1 < r[3];
        let (back_hov, back_click) = if self.multi.is_some() {
            (false, false)
        } else {
            self.back
                .update(now, m, pressed & 3 != 0, self.beat, &mut sounds)
        };
        let mut chrome = back_hov;
        let rects = self.button_rects(vw);
        for (i, rc) in rects.iter().enumerate() {
            let hov = inside(*rc);
            chrome |= hov;
            if hov != self.hover_btn[i].0 {
                self.hover_btn[i] = (hov, now, self.over_alpha(i, now));
                if hov {
                    sounds.push("click-short")
                }
            }
        }
        let cookie_hov = self.on_cookie(vw, m);
        if cookie_hov != self.hover_btn[5].0 {
            self.hover_btn[5] = (cookie_hov, now, self.over_alpha(5, now))
        }
        if let Some(c) = &self.tex.cookie {
            self.floating.hover(
                c,
                cookie_hov.then_some((m.0 - (vw - 40.0), m.1 - (450.0 + 30.0 * self.nxui_drop))),
                0.625 * 0.55,
                0.0,
                mouse,
            )
        }
        chrome |= cookie_hov;
        // the top / bottom bars take input, so panels under them are neither hovered nor clicked; the top one only where
        // it is drawn: panels stay reachable through its transparent part, behind the search box (its last column stretches past 1366 px)
        // shortcut: stable's sprite hit test is the bounding rect, so what lets the carousel through there is not traced, ported from observed behaviour
        chrome |= self.tex.top.as_ref().is_some_and(|t| {
            let (px, py) = (
                (m.0 * t.scale as f32 / 0.625) as i64,
                (m.1 * t.scale as f32 / 0.625) as i64,
            );
            m.0 >= 0.0
                && m.0 < vw
                && py >= 0
                && py < t.img.h as i64
                && t.img.rgba
                    [(py as usize * t.img.w as usize + px.min(t.img.w as i64 - 1) as usize) * 4 + 3]
                    > 0
        });
        chrome |= self.tex.bottom.as_ref().is_some_and(|b| {
            inside([
                0.0,
                480.0 - b.img.h as f32 / b.scale as f32 * 0.625,
                vw,
                480.0,
            ])
        });
        // an open Group / Sort list is on top: its hovered option takes the dropdown's colour with a "click-short"
        let opt = self
            .drop
            .and_then(|(j, _)| self.drop_option_at(j, m, now, vw, h as f32));
        if self.drop.is_some() && opt != self.drop_hov {
            if opt.is_some_and(|k| !self.drop_off(self.drop.unwrap().0, k)) {
                sounds.push("click-short")
            }
            self.drop_hov = opt
        }
        // tabs and dropdown headers: hover sound and colour
        let mut ui: Vec<(usize, [f32; 4])> = self.tab_rects(vw);
        ui.extend(
            self.drop_boxes(vw, h as f32)
                .iter()
                .enumerate()
                .filter(|&(j, _)| !(self.offline && j == 2))
                .map(|(j, &(x, y, bw))| (5 + j, [x, y, x + bw + 2.0, y + 15.0])),
        );
        let over_ui = ui
            .iter()
            .filter(|e| opt.is_none() && inside(e.1))
            .map(|e| e.0)
            .min();
        for k in 0..self.ui_hov.len() {
            let on = over_ui == Some(k);
            if on != self.ui_hov[k].0 {
                self.ui_hov[k] = (on, now);
                if on {
                    sounds.push("click-short")
                }
            }
        }
        chrome |= over_ui.is_some() || opt.is_some();
        // with a list open, a press on an option waits for its release over the same option within 10 units,
        // then picks it ("click-short-confirm"); a press anywhere else closes the list and is swallowed. A tab
        // sets the grouping, a dropdown header opens its list ("select-expand").
        let took = pressed & 3 != 0 && (self.drop.is_some() || over_ui.is_some());
        // the mode menu: rows hover while it is open. A press (either button) closes it, on a row after picking that mode
        // ("click-short-confirm"). Stable runs sprite clicks first and then the click handlers, newest first: the menu's, which
        // reports the press handled, comes before the carousel's, so the buttons, cookie, back button and tabs still take the press
        // and drag-scrolling (raw button state) still starts, but the carousel records no panel press (`down`) and no right-button
        // scroll. A press on the Mode button itself is the opening click's toggle.
        let mx0 = self.button_rects(vw).first().map_or(140.0, |r| r[0]);
        let on_mode_btn = self.button_rects(vw).first().is_some_and(|r| inside(*r));
        let row = (0..4).find(|&i| {
            self.picker.open
                && if crate::extras::nxui::on() {
                    nxui::on_fan(i, mx0, m)
                } else {
                    inside(Picker::rect(mx0, i))
                }
        });
        for i in 0..4 {
            self.picker.hover(i, row == Some(i), now, &mut sounds)
        }
        chrome |= row.is_some();
        let swallow = pressed & 3 != 0 && !took && self.picker.open && !on_mode_btn;
        if swallow {
            if let Some(i) = row {
                self.picker.burst = Some((i, now));
                sounds.push("click-short-confirm");
                if i as i32 != self.play_mode {
                    self.change_mode(now, i as i32);
                    action = Action::ModeChanged
                }
            }
            self.picker.set_open(now, false);
            for i in 0..4 {
                self.picker.hover(i, false, now, &mut sounds)
            }
        }
        if took {
            if self.drop.is_some() {
                if let Some(k) = opt {
                    self.drop_press = Some((k, m))
                } else {
                    self.close_drop(now)
                }
            } else if let Some(k) = over_ui {
                if k < 5 {
                    sounds.push("click-short-confirm");
                    self.set_group(now, GROUPS[TABS[k]].0)
                } else {
                    (self.drop, self.drop_close) = (Some((k - 5, now)), None);
                    sounds.push("select-expand")
                }
            }
        }
        if released & 3 != 0 {
            if let (Some((k, p)), Some((j, _))) = (self.drop_press.take(), self.drop) {
                if opt == Some(k) && (m.0 - p.0).hypot(m.1 - p.1) < 10.0 {
                    sounds.push("click-short-confirm");
                    self.close_drop(now);
                    match j {
                        0 => {
                            let g = self.drop_items(0)[k].0;
                            self.set_group(now, g)
                        }
                        1 => self.set_sort(now, k),
                        _ => self.set_rank(now, k, &mut sounds),
                    }
                }
            }
        }
        chrome |= took || self.drop_press.is_some();
        self.user.pos.0 = if self.widescreen { 140.0 } else { 120.0 } + 57.6 + 48.0 * 4.0 + 4.0
            - if self.button_shown(0) { 0.0 } else { 57.6 }
            - if self.button_shown(1) { 0.0 } else { 48.0 };
        // the update icon (while it shows and no update runs): LimeGreen while hovered (200 ms), a click updates the map
        let on_icon = self.status_icon.is_some_and(|(i, t)| {
            i == 4
                && self.update_at.is_none()
                && self.tex.lb_icons[4].as_ref().is_some_and(|sp| {
                    let (iw, ih) = (
                        sp.img.w as f32 / sp.scale as f32 * 0.625,
                        sp.img.h as f32 / sp.scale as f32 * 0.625,
                    );
                    (m.0 - 118.0).abs() < iw / 2.0 && (m.1 - Self::icon_y(t, now)).abs() < ih / 2.0
                })
        });
        if on_icon != self.icon_hover.0 {
            self.icon_hover = (on_icon, now, self.icon_green(now))
        }
        if on_icon && pressed & 1 != 0 && !took {
            action = Action::UpdateMap
        }
        chrome |= on_icon;
        // the forum button (centred at (214, 81), taking input while shown and not rolling)
        self.forum_hov = self.forum_vis.0
            && self.roll.is_none()
            && self.tex.forum.as_ref().is_some_and(|f| {
                let ([x0, y0], [w, h]) = forum_rect(f, 1.0);
                (x0..x0 + w).contains(&m.0) && (y0..y0 + h).contains(&m.1)
            });
        if self.forum_hov && pressed & 1 != 0 && !took {
            self.forum_click = now;
            action = Action::Forum
        }
        chrome |= self.forum_hov;
        let on_user = self.user.update(now, m, pressed & 3 != 0, &mut sounds);
        if on_user && pressed & 3 != 0 && !took {
            action = Action::User
        }
        chrome |= on_user;
        self.roll_tick(now, &mut sounds, &mut action);
        // (not while rolling: the beatmap is cleared, the info text and the change block are skipped)
        if self.roll.is_none() && (self.sel != self.lb_for || self.lb_at.is_nan()) {
            (self.lb_for, self.lb_at) = (self.sel, now);
            self.update_top_icon(now);
            self.show_scores(now, false)
        }
        // rolling clears the beatmap: no leaderboard
        if self.roll.is_some()
            && (!self.scores.is_empty()
                || self.personal.is_some()
                || self.status_icon.is_some()
                || self.spinner.0)
        {
            if let Some((i, t)) = self.status_icon.take() {
                self.status_old = Some((i, t, now, Self::icon_alpha(t, now)))
            }
            self.set_spinner(false, now);
            self.clear_scores(now);
        }
        if self.score_request.is_none() {
            self.score_request = self.lb.due(now + self.clock_offset)
        }
        // the ranking list opens over the leaderboard: rows under an option aren't hovered, and a press the lists took isn't the leaderboard's
        let lb_m = if opt.is_some() { (1e9, 1e9) } else { m };
        // an open mode menu's rows (a newer sprite manager, depth 0.99) take the hover from the score rows and the personal best
        self.score_input(
            now,
            dt as f32,
            lb_m,
            row.is_some(),
            buttons,
            pressed,
            released,
            wheel,
            taken || took,
            &mut sounds,
            &mut action,
        );
        // a press on a score row or the list's thumb is the list's, not the carousel's
        chrome |= self.score_hov.0.is_some() || self.score_bar_hov || self.score_pan.armed();
        if pressed & 3 != 0 && !took {
            if back_click {
                action = Action::Back
            }
            // (the cookie takes no input while rolling)
            else if cookie_hov && self.roll.is_none() {
                sounds.push("menuhit");
                action = Action::Play
            } else if rects.get(3).is_some_and(|r| inside(*r)) {
                sounds.push("click-short-confirm");
                action = Action::Options
            } else if rects.get(1).is_some_and(|r| inside(*r)) {
                sounds.push("click-short-confirm");
                action = Action::Mods
            } else if rects.get(2).is_some_and(|r| inside(*r)) && !order.is_empty() {
                self.random(now, &mut sounds, &mut action, true)
            }
            // the Mode button toggles the mode menu
            else if rects.first().is_some_and(|r| inside(*r)) {
                sounds.push("select-expand");
                let o = !self.picker.open;
                self.picker.set_open(now, o)
            }
        }
        // the carousel's press (recorded below, from this frame's hover like stable's `UpdateHovering` first)
        let press_down = pressed & 3 != 0 && !took && !swallow;
        if pressed & 3 != 0 && !taken && (chrome || self.hovered.is_some()) {
            crate::click::landed()
        }
        if press_down {
            self.follow = false
        }
        // left drag scrolls: the content follows the mouse; on release the velocity is damped if the mouse rested > 66 ms
        if pressed & 1 != 0 && !chrome {
            self.drag = Some((mouse.1, 0.0, false));
            self.press = mouse;
            self.follow = false
        }
        if let Some((py, acc, moved)) = &mut self.drag {
            if buttons & 1 != 0 && pressed & 1 == 0 {
                *acc += dt;
                *moved |= (mouse.0 - self.press.0).hypot(mouse.1 - self.press.1) > 80.0;
                let d = ((*py - mouse.1) / r) as f64;
                if dt > 0.0 && d != 0.0 {
                    let v = d / *acc;
                    let k = if v.signum() == -self.vel.signum() || v.abs() > self.vel.abs() {
                        0.9f64
                    } else {
                        0.95
                    }
                    .powf(*acc);
                    self.vel = self.vel * k + (1.0 - k) * v;
                    self.decay = if self.vel == 0.0 {
                        0.5
                    } else {
                        (SCROLL_DECAY - 0.002 / self.vel.abs()).max(0.5)
                    };
                    self.scroll += d;
                    *acc = 0.0;
                }
                *py = mouse.1;
            } else if buttons & 1 == 0 {
                self.vel *= 0.95f64.powf((*acc - 66.0).max(0.0));
                let moved = *moved;
                self.drag = None;
                // a click (no drag) released over the pressed panel: select it, or play the selected difficulty
                if released & 1 != 0 && !moved && self.down.is_some() && self.down == self.hovered {
                    self.down = None;
                    if let Some(k) = self.hovered.filter(|k| k.0 >= HEAD) {
                        self.toggle_group(k.0 - HEAD, &mut sounds)
                    } else if let Some(k) = self.hovered {
                        // a collapsed set's panel selects its recommended difficulty (stable: state <= 1 → SelectRecommendedDifficulty)
                        let to = k.1.map_or_else(|| self.recommended(k.0), |d| (k.0, d));
                        if k.1.is_some() && to == self.sel {
                            sounds.push("menuhit");
                            action = Action::Play
                        } else {
                            self.select(to, &mut sounds, &mut action)
                        }
                    }
                }
            }
        }
        // right button: pressed over a panel it clicks on release like the left one, except that it never
        // plays, and opens the beatmap options; pressed elsewhere it scrolls to the mouse until released
        if pressed & 2 != 0 && !chrome && !swallow {
            if self.hovered.is_some() {
                self.rpress = Some(mouse)
            } else {
                self.rscroll = true
            }
        }
        if buttons & 2 == 0 {
            self.rscroll = false
        }
        let rclick = if released & 2 != 0 {
            self.rpress
                .take()
                .filter(|p| (mouse.0 - p.0).hypot(mouse.1 - p.1) <= 80.0)
        } else {
            None
        };
        // (a header toggles; in Collections grouping its collection's menu opens too)
        if let (Some(_), Some(k)) = (rclick, self.hovered) {
            if k.0 >= HEAD {
                self.toggle_group(k.0 - HEAD, &mut sounds);
                if self.group == "Collection" {
                    self.collection_menu = Some(self.groups[k.0 - HEAD].0.clone())
                }
            } else {
                self.select(
                    k.1.map_or_else(|| self.recommended(k.0), |d| (k.0, d)),
                    &mut sounds,
                    &mut action,
                );
                action = Action::Options;
            }
        }
        // rows after this frame's clicks, so a set selected now expands this frame (its new panels survive the cleanup below and the scroll
        // follows it at once)
        let rows = self.rows();
        let (ys, range) = Self::row_ys(&rows, self.group_at.filter(|_| self.group_open));
        // a shrunken list clamps the scroll before anything aims from it (else a collapse near the end flings the list far up)
        self.scroll = self.scroll.clamp(0.0, range);
        let (keys, row_of, iys) = self.items(&rows, &ys);
        // right button: absolute scroll to the mouse height
        let aim = |s: &mut Self, frac: f64, d: f64| {
            s.decay = d;
            s.vel = -((frac * range) - s.scroll) * d.ln()
        };
        // after a search: straight to the old selection's slot (hidden: the slot of the last shown panel before it; in a closed group: the
        // last toggled header's)
        if let Some(y) = self
            .jump
            .take()
            .and_then(|k| self.slot(k, &keys, &iys))
            .filter(|_| range > 0.0)
        {
            self.scroll = (y - 220.0).max(0.0);
            self.vel = 0.0
        }
        // the selection to 220 from the top: once after a selection (clicks, ←/→, Enter, group toggles; placed directly after a
        // rebuild or search), and every frame while navigating by keyboard or with the mouse left of x 200 (not dragging)
        // a hidden difficulty of a collapsed set (the roll's cursor) is followed through its set's head
        // a map in a closed group: the last toggled header instead
        let want = if self.cursor.is_some() {
            self.cursor_pk
        } else {
            self.sel
        };
        let target = self.slot(want, &keys, &iys).map(|y| {
            if range > 0.0 {
                (y - 220.0).max(0.0) / range
            } else {
                0.0
            }
        });
        let keep_up = self.follow || (self.drag.is_none() && mouse.0 / r < 200.0);
        let once = self.aim.take();
        if let Some(t) = target {
            match once {
                Some(0.0) => {
                    self.scroll = t * range;
                    self.vel = 0.0
                }
                Some(d) => aim(self, t, d),
                None => {}
            }
            if keep_up {
                aim(self, t, 0.992)
            }
        }
        // right button (not while following): absolute scroll to the mouse height
        let right = self.rscroll && buttons & 1 == 0;
        if right && !keep_up {
            let f = ((mouse.1 - 70.0 * r) / (h as f32 - 150.0 * r)).clamp(0.0, 1.0) as f64;
            aim(self, f, 0.992);
        }
        if self.drag.is_none() {
            let v0 = self.vel;
            self.vel *= self.decay.powf(dt);
            if v0 != self.vel {
                self.scroll += (self.vel - v0) / self.decay.ln()
            }
            if self.vel.abs() < 0.01 {
                self.vel = 0.0;
                self.decay = SCROLL_DECAY
            }
        }
        self.scroll = self.scroll.clamp(0.0, range);
        let rest = if self.vel != 0.0 {
            -self.vel / self.decay.ln()
        } else {
            0.0
        };
        // hover: the top-most panel under the mouse; not while scrolling by drag
        let over = if self.drag.is_some_and(|d| d.2) || right || chrome {
            None
        } else {
            rows.iter().rev().copied().find(|k| {
                self.panels.get(&self.pk(*k)).is_some_and(|p| {
                    p.live
                        && m.0 >= p.x
                        && m.0 < p.x + pw
                        && (m.1 - (p.y - self.scroll as f32)).abs() < ph / 2.0
                })
            })
        };
        // stable's hover index (sound + flash) only moves to a panel that has fully faded in (a still-appearing one plays its sound
        // once it has); nothing hovered resets it, except while drag-scrolling
        let ready = over.filter(|k| {
            self.panels
                .get(&self.pk(*k))
                .is_some_and(|p| now - p.born >= 200.0)
        });
        // (the panels' targets this frame use the index from before; stable moves it while it places them: from the newly hovered
        // panel on, `hover_now`)
        let (hover_was, mut hover_now) = (self.hover_ix, None);
        if let Some(k) = ready.filter(|k| Some(self.pk(*k)) != self.hover_ix) {
            sounds.push("menuclick");
            let c = self.colour(k);
            let pk = self.pk(k);
            if let Some(p) = self.panels.get_mut(&pk) {
                p.col = (lighten(c, 0.3), c, now, 1000.0)
            }
            (self.hover_ix, hover_now) = (Some(pk), Some(pk));
        }
        if over.is_none() && !(self.drag.is_some_and(|d| d.2) || right) {
            self.hover_ix = None
        }
        self.hovered = over;
        if press_down {
            self.down = over
        }
        // panel targets and easing: x 0.95^frames, y 0.875^frames
        let entering = std::mem::take(&mut self.slide);
        // states (colours, extras, thumbnail) change for every panel, like stable's `UpdateStates`
        for (i, &k) in rows.iter().enumerate() {
            let (c, base) = (self.colour(k), self.base_colour(k));
            let pk = self.pk(k);
            let extras = self.extras(k);
            let head = if k.0 < HEAD {
                (k.0, self.first_shown(k.0))
            } else {
                pk
            };
            let head = self
                .panels
                .get(&head)
                .filter(|_| head != pk)
                .map(|h| (h.x, h.y));
            let p = self
                .panels
                .entry(pk)
                .or_insert_with(|| Panel::at(f32::NAN, ys[i] as f32));
            // shown (again): stable's state change from hidden. A difficulty starts at its set's head; its sprites are made new, fading in
            // over 200 ms in the selected set (or new to the list), else at once with its extras (loaded as it comes on screen)
            if !p.shown {
                p.shown = true;
                p.col = (c, c, f64::MIN, 0.0);
                let fade = p.x.is_nan() || k.1.is_some();
                if let Some(h) = head {
                    (p.x, p.y) = h
                }
                if p.born.is_nan() {
                    p.born = if fade { now } else { f64::NEG_INFINITY };
                    if !fade && extras {
                        (p.ext, p.exp) = ((f64::MIN, 1.0, 1.0), f64::NEG_INFINITY)
                    }
                }
            }
            if extras {
                if p.exp.is_nan() {
                    p.exp = now
                }
            } else {
                p.exp = f64::NAN
            }
            // the extras fade in (FadeIn 300, from wherever they are: 0 on a panel just shown) and out (FadeOut 300) with the state
            let to = if extras { 1.0 } else { 0.0 };
            if p.ext.2 != to {
                p.ext = (now, tint_at(p.ext, now), to)
            }
            // the thumbnail fades to white on expanding, back to (50,50,50) on collapsing, from where it is
            if k.1.is_some() != !p.open.is_nan() {
                p.open = if k.1.is_some() { now } else { f64::NAN };
                p.tint = (
                    now,
                    tint_at(p.tint, now),
                    if k.1.is_some() { 255.0 } else { 50.0 },
                );
            }
            // colour changes fade over 300 ms; the cursor's brightening comes and goes over 50 ms
            if p.col.1 != c {
                let d = if c != base || p.col.1 == bright(base) {
                    50.0
                } else {
                    300.0
                };
                let cur = col_at(&p.col, now);
                p.col = (cur, c, now, d)
            }
        }
        // positions: only a window of rows around the screen moves (stable's `ExtendVisibleIndices` / `UpdateItemPosition`)
        // (over every panel, hidden ones too: they keep and get positions like stable's list items)
        for &k in &keys {
            self.panels
                .entry(k)
                .or_insert_with(|| Panel::at(f32::NAN, f32::NAN));
        }
        let shown: Vec<bool> = row_of.iter().map(Option::is_some).collect();
        let wide = keys
            .iter()
            .zip(&row_of)
            .map(|(k, r)| k.0 >= HEAD || r.is_some_and(|r| rows[r].1.is_some()))
            .collect();
        let at = |h: Option<(usize, usize)>| h.and_then(|h| keys.iter().position(|&x| x == h));
        let (hover, switch) = (at(hover_was), at(hover_now));
        self.win = carousel_window(
            &mut self.panels,
            &keys,
            &iys,
            &shown,
            self.win,
            &CarouselFrame {
                hover,
                switch,
                wide,
                base: vw - 340.0,
                scroll: self.scroll as f32,
                rest: rest as f32,
                frames,
                reset: std::mem::take(&mut self.win_reset),
                entering,
            },
        );
        self.panels.values_mut().for_each(|p| p.live = false);
        for i in self.win.0..self.win.1 {
            if shown[i] {
                if let Some(p) = self.panels.get_mut(&keys[i]) {
                    p.live = true
                }
            }
        }
        // panels whose row disappeared (the other difficulties of a collapsed set, search) vanish at once: stable starts a FadeOut(200) on
        // them, but the carousel rebuilds its sprite list every frame from the visible panels only (cleared,
        // then refilled per visible panel), so it never shows; the panels below slide up into their place
        for (i, k) in keys.iter().enumerate() {
            if !shown[i] {
                if let Some(p) = self.panels.get_mut(k).filter(|p| p.shown) {
                    p.unload()
                }
            }
        }
        // star bursts: every frame the song time moved and sits within min(100, beat / 10) ms after a beat 300 ms
        // ahead (beats over 150 ms), 5 `star2` start at the selected panel's height ± 20 off the right edge
        if let Some((t, off, bl)) = self.clock {
            let y = self.panels.get(&self.sel).map(|p| p.y - self.scroll as f32);
            if let Some(y) = y.filter(|_| {
                self.roll.is_none()
                    && t != self.prev_song
                    && bl > 150.0
                    && (t + 300.0 - off).abs() % bl < (bl / 10.0).min(100.0)
            }) {
                for _ in 0..5 {
                    let mut rng = osm_beatmap::random::shared();
                    // stable's call order: rotation from / to, then y offset, then distance
                    let (r0, r1) = (rng.next_single(-2.0, 2.0), rng.next_single(-2.0, 2.0));
                    let (dy, dx) = (
                        rng.next_range(-20, 20) as f32,
                        rng.next_range(140, 900) as f32,
                    );
                    self.stars.push((now, y + dy, dx, r0, r1));
                }
            }
            self.prev_song = t;
        }
        self.stars.retain(|s| now - s.0 < 1000.0);
        if std::mem::take(&mut self.pending_preview) && action == Action::None {
            action = Action::Preview
        }
        (sounds, action)
    }

    /// `s` rendered once at `px`, cached.
    /// Stable's background difficulty calculation: ratings that came back go into the maps (and the info text); maps of the selected set
    /// without a rating are queued first, then one more of the library per frame. A map needs one when its mode's table has no nomod
    /// entry (or a negative one).
    fn rate_maps(&mut self, h: u32) {
        if crate::extras::source_ratings::active() {
            return;
        }
        let finished = self.calc.finished();
        for (path, mode, ratings) in &finished {
            let m = (*mode).clamp(0, 3) as usize;
            self.rated.insert((path.clone(), *mode));
            for d in self
                .all
                .iter_mut()
                .chain(self.sets.iter_mut())
                .flatten()
                .filter(|d| &d.path == path)
            {
                d.stars_by[m] = ratings.iter().find(|r| r.0 == 0).map(|r| r.1);
                d.mod_stars_by[m] = ratings.clone();
                d.set_play_mode(self.play_mode);
            }
        }
        if !finished.is_empty() {
            let n = self.calc.waiting.len();
            self.calc_text = (n > 0)
                .then(|| format!("Difficulty calculation in progress ({n} beatmaps remaining)"));
        }
        let needs = |d: &Diff| matches!(d.app_mode, 0..=3) && d.stars.is_none_or(|s| s < 0.0);
        // (the selected set's maps also when their table lacks the selected mods' combination, once a session)
        let (mods, rated) = (self.mods, &self.rated);
        let lacks = |d: &Diff| {
            matches!(d.app_mode, 0..=3)
                && !rated.contains(&(d.path.clone(), d.app_mode))
                && d.mod_stars.iter().all(|s| s.0 != d.rating_mods(mods))
        };
        let selected: Vec<(PathBuf, i32)> = self
            .sets
            .get(self.sel.0)
            .into_iter()
            .flatten()
            .filter(|d| needs(d) || lacks(d))
            .map(|d| (d.path.clone(), d.app_mode))
            .collect();
        for (p, m) in selected {
            self.schedule(p, crate::starcalc::HIGH, h, m)
        }
        let total: usize = self.all.iter().map(Vec::len).sum();
        while self.calc_next < total {
            let d = self.all.iter().flatten().nth(self.calc_next).unwrap();
            self.calc_next += 1;
            if needs(d) {
                let (p, m) = (d.path.clone(), d.app_mode);
                self.schedule(p, crate::starcalc::LOW, h, m);
                if self.calc.waiting.len() > 50 && !self.calc_noted {
                    // stable's one-argument notification: dark red, 100 ms per character
                    let t = "Beatmap difficulty calculation is running in the background. Performance at song select may be lower than usual.";
                    self.notify.push((
                        t.into(),
                        crate::notification::DARK_RED,
                        t.len() as f64 * 100.0,
                    ));
                    self.calc_noted = true;
                }
                return;
            }
        }
        if self.calc_noted && self.calc.waiting.is_empty() {
            self.notify.push((
                "Background difficulty calculation finished.".into(),
                [154, 205, 50],
                4000.0,
            ));
            self.calc_noted = false;
        }
    }

    fn schedule(&mut self, map: PathBuf, priority: u8, h: u32, mode: i32) {
        if self.calc.schedule(map, priority, h, mode) && self.calc_text.is_none() {
            self.calc_text = Some("Difficulty calculation in progress...".into())
        }
    }

    fn text_img(&mut self, face: Face, s: &str, px: f32) -> Option<Arc<Image>> {
        self.text_img_sh(face, s, px, false)
    }

    /// `text_img`, with pText's shadow (`gdi_text` effect 1) when `shadow`.
    fn text_img_sh(&mut self, face: Face, s: &str, px: f32, shadow: bool) -> Option<Arc<Image>> {
        let key = (
            face,
            s.to_string(),
            (px * 4.0) as u32 | (shadow as u32) << 31,
        );
        if let Some(i) = self.text.get(&key) {
            return Some(i.clone());
        }
        let img = Arc::new(gdi_text(self.fonts.get(&face)?, s, px, shadow)?);
        self.text.insert(key, img.clone());
        Some(img)
    }

    /// Aller Light from 20 pt, Aller below, Aller Bold when bold
    fn face(bold: bool, size: f32, h: f32) -> Face {
        if bold {
            Face::Bold
        } else if size * h / 768.0 >= 20.0 {
            Face::Light
        } else {
            Face::Regular
        }
    }

    /// width (virtual) of `s` drawn by `text`
    fn text_w(&mut self, s: &str, size: f32, bold: bool, h: f32) -> f32 {
        self.text_img(Self::face(bold, size, h), s, size * h / 768.0 * 4.0 / 3.0)
            .map_or(0.0, |i| i.w as f32 * 480.0 / h)
    }

    /// pSpriteText of stable `size` at virtual (x, y), origin (ax, ay) of its box.
    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        cv: &mut Canvas,
        s: &str,
        size: f32,
        bold: bool,
        x: f32,
        y: f32,
        anchor: (f32, f32),
        rgb: [f32; 3],
        alpha: f32,
    ) {
        self.text_in(
            cv,
            Self::face(bold, size, cv.h as f32),
            s,
            size,
            x,
            y,
            anchor,
            rgb,
            alpha,
        )
    }

    /// `text` with stable's default text shadow (texts made without `shadow: false`).
    #[allow(clippy::too_many_arguments)]
    fn text_sh(
        &mut self,
        cv: &mut Canvas,
        s: &str,
        size: f32,
        bold: bool,
        x: f32,
        y: f32,
        anchor: (f32, f32),
        rgb: [f32; 3],
        alpha: f32,
    ) {
        self.text_in_sh(
            cv,
            Self::face(bold, size, cv.h as f32),
            s,
            size,
            x,
            y,
            anchor,
            rgb,
            alpha,
            true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn text_in(
        &mut self,
        cv: &mut Canvas,
        face: Face,
        s: &str,
        size: f32,
        x: f32,
        y: f32,
        anchor: (f32, f32),
        rgb: [f32; 3],
        alpha: f32,
    ) {
        self.text_in_sh(cv, face, s, size, x, y, anchor, rgb, alpha, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn text_in_sh(
        &mut self,
        cv: &mut Canvas,
        face: Face,
        s: &str,
        size: f32,
        x: f32,
        y: f32,
        (ax, ay): (f32, f32),
        rgb: [f32; 3],
        alpha: f32,
        shadow: bool,
    ) {
        if s.is_empty() || alpha <= 0.0 {
            return;
        }
        let h = cv.h as f32;
        let pt = size * h / 768.0;
        let Some(img) = self.text_img_sh(face, s, pt * 4.0 / 3.0, shadow) else {
            return;
        };
        let (iw, ih, r) = (img.w as f32, img.h as f32, h / 480.0);
        cv.cmds.push(Cmd::Sprite {
            img,
            cx: (x * r - iw * ax).round() + iw / 2.0,
            cy: (y * r - ih * ay).round() + ih / 2.0,
            w: iw,
            h: ih,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: rgb.map(|v| v / 255.0),
            alpha,
            additive: false,
        });
    }

    fn image(&mut self, p: &Path) -> Option<Arc<Image>> {
        self.images
            .entry(p.to_path_buf())
            .or_insert_with(|| decode_file(p))
            .clone()
    }

    /// The selected map's background, decoded on a background thread like stable's loader (the load runs
    /// off the game thread, a newer request makes older results stale, the old background stays up until the new one is in).
    fn background(&mut self, now: f64) -> Arc<Image> {
        let old = self.bg.clone();
        let new = self.background_inner();
        if !Arc::ptr_eq(&old, &new) {
            (self.bg_old, self.bg_at) = (Some(old), now)
        }
        new
    }

    fn background_inner(&mut self) -> Arc<Image> {
        let Some(want) = self
            .selected()
            .filter(|_| !self.roll.as_ref().is_some_and(|r| r.cleared))
            .and_then(|d| d.bg.clone())
        else {
            self.bg = self.menu_bg.clone();
            return self.bg.clone();
        };
        if !self.images.contains_key(&want) {
            if self.bg_load.as_ref().is_none_or(|l| l.0 != want) {
                let (tx, rx) = mpsc::channel();
                let p = want.clone();
                // the name as the map wrote it may differ in case from the file (maps are made on Windows)
                let dir = self
                    .selected()
                    .and_then(|d| d.path.parent().map(|x| x.to_path_buf()));
                std::thread::spawn(move || {
                    let _ = tx.send(load_background(dir.as_deref(), &p));
                });
                self.bg_load = Some((want.clone(), rx));
            }
            let Some(img) = self.bg_load.as_ref().and_then(|l| l.1.try_recv().ok()) else {
                return self.bg.clone();
            };
            self.images.insert(want.clone(), img);
            self.bg_load = None;
        }
        self.bg = self.images[&want]
            .clone()
            .unwrap_or_else(|| self.menu_bg.clone());
        self.bg.clone()
    }

    pub fn draw(&mut self, now: f64, (w, h): (usize, usize), sprites: &Sprites) -> Canvas {
        self.widescreen = is_widescreen(w, h);
        let r = h as f32 / 480.0;
        let vw = w as f32 / r;
        let mut cv = Canvas::new(w, h, 0);
        // background swap: once the new one is loaded it fades in over 50 ms
        // *underneath* (depth 0.8 − time/1e7 shrinks with time), the old one fades out over 250 ms on top
        // and is then dropped
        let bg = self.background(now);
        let age = now - self.bg_at;
        if age >= 250.0 {
            self.bg_old = None
        }
        // darkness eases to 1 − brightness (0.6, reset on every mode change) by Δ·min(1, frame ratio)·0.04 a frame,
        // snapping within 0.001; sprites draw as colour·(1 − darkness)
        // (from the darkness the last screen left: the menu's, or the player's dim straight from gameplay)
        // NXUI: the switch with the title screen while it runs (0: the title screen, 1: song select), and what it does to the background
        let nx = self.nxui_progress(now);
        let lit = self.nxui_lit(nx);
        let (d, last) = &mut self.bg_dim;
        if last.is_nan() {
            *d = crate::bg_darkness()
        }
        let diff = 0.4 - *d;
        *d = if diff.abs() > 0.001 {
            *d + diff * ((now - *last) / (1000.0 / 60.0)).clamp(0.0, 1.0) as f32 * 0.04
        } else {
            0.4
        };
        *last = now;
        let dark = *d * lit;
        crate::set_bg_darkness(dark);
        let tint = [1.0 - dark; 3];
        // parallax of the global background manager (on again after every mode change, only the player
        // turns it off): offset (mouse − centre) / ratio / 180 field units, drawn at pos − offset, and VectorScale 1.01 to keep the edges covered
        let (px, py, ps) = match self.inputs.last() {
            Some(i) if self.parallax => (
                (i.x - w as f32 / 2.0) / 180.0,
                (i.y - h as f32 / 2.0) / 180.0,
                1.01,
            ),
            _ => (0.0, 0.0, 1.0),
        };
        let (dx, grow) = nxui::bg_move(nx, w as f32, h as f32);
        let cover = |cv: &mut Canvas, img: &Arc<Image>, alpha: f32| {
            let s = (w as f32 / img.w as f32).max(h as f32 / img.h as f32) * ps * grow;
            cv.cmds.push(Cmd::Sprite {
                img: img.clone(),
                cx: w as f32 / 2.0 - px + dx,
                cy: h as f32 / 2.0 - py,
                w: img.w as f32 * s,
                h: img.h as f32 * s,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint,
                alpha,
                additive: false,
            });
        };
        let merge = self.nxui_under(&mut cv, nx, w as f32, h as f32, (px, py, ps), tint);
        // the background is global in stable: during the outro the player's own one is underneath
        let out = self.started.map(|(s, a0)| ((now - s).max(0.0), a0));
        if out.is_none() {
            cover(
                &mut cv,
                &bg,
                if self.bg_old.is_some() {
                    (age / 50.0).clamp(0.0, 1.0) as f32
                } else {
                    1.0
                },
            );
            if let Some(o) = &self.bg_old {
                cover(&mut cv, o, 1.0 - (age / 250.0) as f32)
            }
        }
        if let Some(k) = nx.filter(|_| merge) {
            cv.cmds.push(Cmd::Merge {
                alpha: k,
                additive: false,
            })
        }
        self.nxui_items(&mut cv, nx);
        cv.backdrop = Some(bg.clone());
        if self.no_maps {
            self.draw_cursor(&mut cv, sprites, now, r);
            return cv;
        }
        // the play mode's big icon in the middle (depth 0.12, additive, colour (255,255,255,70)): alpha (80 − 30·beat phase)/255
        // every frame, × the colour's alpha 70/255 (pSprite multiplies it when 0 < A < 255).
        // On Play: FadeColour → SkyBlue over 1000 ms (A 70 → 255 too, so it brightens while fading), FadeOut 1000,
        // Scale 1 → 2 (out) and Rotation 0 → 1 rad (in) over 4000.
        let beat = self.beat_phase(now);
        if crate::extras::nxui::on() {
            self.nxui_big_old(&mut cv, now, vw)
        } else if let Some((i, at, a0)) = self.big_old {
            let k = 1.0 - ((now - at) / 300.0).clamp(0.0, 1.0) as f32;
            if k <= 0.0 {
                self.big_old = None
            } else if let Some(m) = self.tex.mode_big[i].clone() {
                put_add(
                    &mut cv,
                    &m,
                    vw / 2.0,
                    240.0,
                    (0.5, 0.5),
                    1.0,
                    WHITE,
                    a0 * k,
                    r,
                )
            }
        }
        if let Some(m) = self.tex.mode_big[self.play_mode.clamp(0, 3) as usize].clone() {
            let (rgb, alpha, scale, ang) = match out {
                None => (
                    WHITE,
                    self.mode_alpha(now) * 70.0 / 255.0
                        * self.nxui_big(now)[self.play_mode.clamp(0, 3) as usize],
                    1.0,
                    0.0,
                ),
                Some((dt, a0)) => {
                    let (p, q) = ((dt / 1000.0).min(1.0) as f32, (dt / 4000.0).min(1.0) as f32);
                    let a = 70.0 + 185.0 * p;
                    (
                        lerp_c(WHITE, [135.0, 206.0, 235.0], p),
                        a0 * (1.0 - p) * if a < 255.0 { a / 255.0 } else { 1.0 },
                        1.0 + crate::skinned::ease_out(q),
                        q * q,
                    )
                }
            };
            let n = cv.cmds.len();
            put_add(
                &mut cv,
                &m,
                vw / 2.0,
                240.0,
                (0.5, 0.5),
                scale,
                rgb,
                alpha,
                r,
            );
            if let Some(Cmd::Sprite { ang: a, .. }) = cv.cmds.get_mut(n) {
                *a = ang
            }
        }
        // stars (same layer, depth 0.111, additive): field 8 from x −100 to −100 + distance (so leftwards from off the right edge), scale 0.8 · 1 → 2,
        // alpha 1 → 0, rotation, all over 1000 ms easing out
        if let Some(st) = self.tex.star2.clone() {
            for &(born, y, dx, r0, r1) in &self.stars {
                let e = crate::skinned::ease_out(((now - born) / 1000.0) as f32);
                let k = 0.625 * 0.8 * (1.0 + e) / st.scale as f32 * r;
                let (sw, sh) = (st.img.w as f32 * k, st.img.h as f32 * k);
                cv.cmds.push(Cmd::Sprite {
                    img: st.img.clone(),
                    cx: (vw + 100.0 - dx * e) * r,
                    cy: y * r,
                    w: sw,
                    h: sh,
                    ang: r0 + (r1 - r0) * e,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: 1.0 - e,
                    additive: true,
                });
            }
        }
        // outro: leaderboard FadeOut(500); the carousel (own sprite manager, not faded) slides right: its x offset
        // jumps to 500 and stable keeps updating the old screen until it is disposed, so every panel goes on easing from where
        // it is to its last target + 500 (x 0.95^frames, y 0.875^frames). The port runs no `update` then: ease here.
        let nx_out = self
            .nxui_leave
            .filter(|_| nx.is_some())
            .map(|t| (now - t).max(0.0));
        // (NXUI's switch back to the title screen: no fade, the leaderboard slides out to the left instead, below)
        let fade500 = out.map_or(1.0, |(dt, _)| 1.0 - (dt / 500.0).min(1.0) as f32);
        if out.is_some() {
            let frames = ((now - self.prev_t).clamp(0.0, 100.0) / (1000.0 / 60.0)) as f32;
            self.prev_t = self.prev_t.max(now);
            for p in self.panels.values_mut().filter(|p| p.live) {
                let (tx, ty) = (p.to.0 + 500.0, p.to.1);
                p.x = tx - (tx - p.x) * 0.95f32.powf(frames);
                p.y = ty - (ty - p.y) * 0.875f32.powf(frames);
            }
        }
        let scroll = self.scroll as f32;
        let rows = self.rows();
        let range = Self::row_ys(&rows, self.group_at.filter(|_| self.group_open)).1;
        for k in rows {
            let pk = self.pk(k);
            // only the update window's panels are in the carousel's sprite list
            let Some(mut p) = self.panels.get(&pk).copied().filter(|p| p.live) else {
                continue;
            };
            // NXUI: going back, the list slides out to the right with the switch
            if nx_out.is_some() {
                p.x += vw * (1.0 - nx.unwrap_or(1.0))
            }
            let sel = k.1.is_some_and(|d| (k.0, d) == self.sel);
            self.draw_panel(&mut cv, now, k, &mut p, scroll, 1.0, sel, vw, true);
            if let Some(q) = self.panels.get_mut(&pk) {
                q.thumb = p.thumb
            }
        }
        // leaderboard (`draw_scores`); with no rows the status icon (`LB_ICONS`) at (118, 170), fading in and moving 30 down over 400 ms
        // (the one going fades out over 200); the loading spinner (`beatmapimport-spinner`, white, at (118, 200), a turn per 1500 ms)
        // rolling: the forum button fades out over 300 ms
        let forum_gone = self
            .roll
            .as_ref()
            .map_or(1.0, |o| 1.0 - ((now - o.t0) / 300.0).clamp(0.0, 1.0) as f32);
        // the update icon: White → LimeGreen while hovered, to 0.2 over 400 ms once clicked; its pulse (a copy at the final spot, depth
        // above) shows 400 ms in, then each second grows ×1 → ×2 (shrinks ×2 → ×1 once clicked) while fading 1 → 0
        let update_at = self.update_at;
        let pulse = |cv: &mut Canvas, n: &Sp, shown: f64, a: f32| {
            if now < shown + 400.0 || a <= 0.0 {
                return;
            }
            let p = crate::skinned::ease_out((((now - shown - 400.0) % 1000.0) / 1000.0) as f32);
            put(
                cv,
                n,
                118.0,
                200.0,
                (0.5, 0.5),
                if update_at.is_some() {
                    2.0 - p
                } else {
                    1.0 + p
                },
                WHITE,
                (1.0 - p) * a,
                r,
            );
        };
        let lb_from = cv.cmds.len();
        if let Some((i, t)) = self.status_icon {
            if let Some(n) = self.tex.lb_icons[i].clone() {
                let g = if i == 4 { self.icon_green(now) } else { 0.0 };
                let rgb = [
                    255.0 + (50.0 - 255.0) * g,
                    255.0 + (205.0 - 255.0) * g,
                    255.0 + (50.0 - 255.0) * g,
                ];
                let clicked = update_at.map_or(1.0, |c| {
                    1.0 - 0.8 * ((now - c) / 400.0).clamp(0.0, 1.0) as f32
                });
                put(
                    &mut cv,
                    &n,
                    118.0,
                    Self::icon_y(t, now),
                    (0.5, 0.5),
                    1.0,
                    rgb,
                    Self::icon_alpha(t, now) * clicked * fade500,
                    r,
                );
                if i == 4 {
                    pulse(&mut cv, &n, t, fade500)
                }
            }
        } else if let Some((i, shown, t, from)) = self.status_old {
            let k = 1.0 - ((now - t) / 200.0).clamp(0.0, 1.0) as f32;
            if let (Some(n), true) = (self.tex.lb_icons[i].clone(), k > 0.0) {
                put(
                    &mut cv,
                    &n,
                    118.0,
                    Self::icon_y(shown, now),
                    (0.5, 0.5),
                    1.0,
                    WHITE,
                    from * k * fade500,
                    r,
                );
                if i == 4 {
                    pulse(&mut cv, &n, shown, k * fade500)
                }
            }
        }
        self.draw_scores(&mut cv, now, fade500);
        let sa = self.spinner_alpha(now);
        if let (Some(sp), true) = (self.tex.lb_spinner.clone(), sa > 0.0) {
            let k = 0.625 / sp.scale as f32 * r;
            let (w, h) = (sp.img.w as f32 * k, sp.img.h as f32 * k);
            let ang =
                (((now - self.entered) / 1500.0).rem_euclid(1.0) * std::f64::consts::TAU) as f32;
            cv.cmds.push(Cmd::Sprite {
                img: sp.img.clone(),
                cx: 118.0 * r,
                cy: 200.0 * r,
                w,
                h,
                ang,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: sa * fade500,
                additive: false,
            });
        }
        // (NXUI's switch back: the leaderboard, its status icon and spinner slide out to the left with the switch)
        if let (Some(_), Some(k)) = (nx_out, nx) {
            crate::draw::shift_from(&mut cv, lb_from, (-(1.0 - k) * 340.0 * r, 0.0))
        }
        if crate::extras::nxui::on() {
            self.nxui_fan(&mut cv, now, vw)
        } else {
            self.draw_picker(&mut cv, now, vw)
        }
        let chrome = cv.cmds.len();
        // outro: (first command, side) per group of sprites, the side from where stable anchors them (see the slide below)
        let mut sides = vec![(chrome, DOWN)]; // the mods list at (60, 397)
        self.draw_mods(&mut cv);
        sides.push((cv.cmds.len(), UP));
        // the screen's sprites, by depth: black strip behind the top bar (built-in top only, depth 0), search backdrop (0.69), bars (0.7)
        // (WidthScaled + 1) wide at (0, −10), 97 texels × 0.625 high
        if self.tex.top_builtin {
            cv.rect(
                0.0,
                -10.0 * r,
                (crate::width_scaled(vw) + 1.0) * r,
                (60.625 - 10.0) * r,
                [0.0; 3],
                1.0,
                false,
            )
        }
        self.draw_search_bg(&mut cv, now, vw);
        // top / bottom bars: top TopLeft at (0,0) (its right part stretched past 1365 px wide), bottom stretched to the width
        if let Some(t) = self.tex.top.clone() {
            put(&mut cv, &t, 0.0, 0.0, (0.0, 0.0), 1.0, WHITE, 1.0, r);
            // windows wider than 1366 px: texel column 1365 (1x units) drawn from window x 1365, widened by (width − 1365)
            let s = t.scale as f32;
            let th = crate::skinned::drawn_texels(&t).1 as f32;
            if w > 1366 && t.img.w as f32 >= 1366.0 * s {
                let k = 0.625 * r / s;
                let cw = (w - 1365) as f32 * s * k;
                let (u0, u1) = (1365.0 * s / t.img.w as f32, 1366.0 * s / t.img.w as f32);
                cv.cmds.push(Cmd::Sprite {
                    img: t.img.clone(),
                    cx: 1365.0 + cw / 2.0,
                    cy: th * k / 2.0,
                    w: cw,
                    h: th * k,
                    ang: 0.0,
                    uv: [u0, 0.0, u1, th / t.img.h as f32],
                    tint: [1.0; 3],
                    alpha: 1.0,
                    additive: false,
                });
            }
        }
        sides.push((cv.cmds.len(), DOWN));
        let bar_from = cv.cmds.len();
        if let Some(b) = self.tex.bottom.clone() {
            let bh = b.img.h as f32 / b.scale as f32 * 0.625;
            cv.cmds.push(Cmd::Sprite {
                img: b.img.clone(),
                cx: w as f32 / 2.0,
                cy: (480.0 - bh / 2.0) * r,
                w: w as f32,
                h: bh * r,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: [1.0; 3],
                alpha: 1.0,
                additive: false,
            });
        }
        let mut bar = vec![bar_from..cv.cmds.len()];
        sides.push((cv.cmds.len(), UP)); // info, labels, search, tabs, scrollbar track
        self.draw_info(&mut cv, now);
        self.draw_search_text(&mut cv, now, vw);
        // the "Group" / "Sort" labels (depth 0.86) are under the tabs (0.87)
        self.draw_drop_labels(&mut cv, vw);
        self.draw_tabs(&mut cv, now, vw);
        // scrollbar (moved): 3 wide at the right edge, track y 73..403 black α128 (drawn at 64), thumb 20 high at 73 + 310·progress
        let f = if range > 0.0 {
            (self.scroll / range).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        // (outro: FadeOut(100))
        let fade100 = out.map_or(1.0, |(dt, _)| 1.0 - (dt / 100.0).min(1.0) as f32);
        // (NXUI: fading in / out with the switch to the title screen)
        let fade100 = fade100 * nx.unwrap_or(1.0);
        // stable applies a sprite colour's partial alpha twice: 128 draws at 64
        // (NXUI's switch: it stays put, only fading)
        if nx.is_some() {
            sides.push((cv.cmds.len(), STAY))
        }
        cv.rect(
            (vw - 3.0) * r,
            73.0 * r,
            w as f32,
            403.0 * r,
            [0.0; 3],
            64.0 / 255.0 * fade100,
            false,
        );
        sides.push((
            cv.cmds.len(),
            if nx.is_some() {
                STAY
            } else if 73.0 + 310.0 * f > 240.0 {
                DOWN
            } else {
                UP
            },
        ));
        cv.cmds.push(crate::extras::nxui::thumb(
            [
                (vw - 3.0) * r,
                (73.0 + 310.0 * f) * r,
                w as f32,
                (93.0 + 310.0 * f) * r,
            ],
            r,
            [255.0; 3],
            fade100,
        ));
        // osu! cookie, field 8 (40, 450) from the right, pulsing over each beat (OutQuad; 1000 ms cycles without a beat): one
        // shrinks 0.45 → 0.4, a copy grows 0.45 → 0.49 fading 0.7 → 0; the hover one at 0.55 (fade 0.01 → 1, 100 ms)
        sides.push((cv.cmds.len(), DOWN)); // cookie, back button, user panel, buttons
        let cookie_from = cv.cmds.len();
        if let Some(c) = self.tex.cookie.clone() {
            // (NXUI: no beat pulse at the title screen's end of the switch: it comes in (dies down) with it)
            let beat = beat * nx.unwrap_or(1.0);
            let q = |a: f32, b: f32| a + (b - a) * crate::skinned::ease_out(beat);
            put(
                &mut cv,
                &c,
                vw - 40.0,
                self.cookie_y(),
                (0.5, 0.5),
                q(0.45, 0.4),
                WHITE,
                1.0,
                r,
            );
            let (x, y) = ((vw - 40.0) * r, self.cookie_y() * r);
            self.floating.draw(
                &mut cv,
                &self.tex.face,
                x,
                y,
                r,
                0.625 * q(0.45, 0.4),
                0.0,
                1.0,
            );
            if !self.floating.draw_copy(
                &mut cv,
                &self.tex.face,
                x,
                y,
                r,
                0.625 * q(0.45, 0.49),
                0.0,
                q(0.7, 0.0),
                false,
            ) {
                put(
                    &mut cv,
                    &c,
                    vw - 40.0,
                    self.cookie_y(),
                    (0.5, 0.5),
                    q(0.45, 0.49),
                    WHITE,
                    q(0.7, 0.0),
                    r,
                );
            }
        }
        let cookie_to = cv.cmds.len();
        // the back button (0.9 / 0.91, added after the cookie) sits under the user panel and the buttons: a skin's whole-bar
        // `selection-mode` covers its right edge
        if self.multi.is_none() {
            self.back.draw(&mut cv, now, 1.0)
        }
        // the user panel (depth 0.92) between the pulsing cookie (0.9 / 0.91) and the buttons (0.95) / hover cookie (1.0): on a narrow
        // screen it runs over the cookie
        self.user.draw(&mut cv, now, r);
        bar.push(cookie_from..cv.cmds.len());
        sides.push((cv.cmds.len(), UP));
        // forum button (`rank-forum`, Centre (214, 81), depth 0.95 like the buttons): in play mode the screen adds the buttons first and
        // a sprite added later at the same depth goes under the earlier ones, so it draws UNDER the buttons (a skin's whole-screen
        // `selection-mode` hides it, e.g. WhiteCat draws its own icon there); fades in / out over 300 ms with each leaderboard showing, by the beatmap id;
        // a click pops its scale 1.1 → 1 over 50 ms
        if let Some(fb) = self.tex.forum.clone() {
            let pop = 1.0 + 0.1 * (1.0 - ((now - self.forum_click) / 50.0).clamp(0.0, 1.0) as f32);
            let a = self.forum_alpha(now) * forum_gone;
            let ([x0, y0], [fw, fh]) = forum_rect(&fb, pop);
            let k = fb.scale as f32 / pop / 0.625; // texels per unit
            if a > 0.0 {
                cv.cmds.push(Cmd::Sprite {
                    img: fb.img.clone(),
                    cx: (x0 + fw / 2.0) * r,
                    cy: (y0 + fh / 2.0) * r,
                    w: fw * r,
                    h: fh * r,
                    ang: 0.0,
                    uv: [0.0, 0.0, fw * k / fb.img.w as f32, fh * k / fb.img.h as f32],
                    tint: [1.0; 3],
                    alpha: a,
                    additive: false,
                });
            }
        }
        sides.push((cv.cmds.len(), DOWN)); // buttons, mode icon
        let buttons_from = cv.cmds.len();
        // bottom buttons with their hover sprites (fade 0.01 → 1 over 100 ms)
        let rects = self.button_rects(vw);
        for (i, rc) in rects
            .iter()
            .enumerate()
            .filter(|&(i, _)| self.button_shown(i))
        {
            let (b, over) = self.tex.buttons[i].clone();
            let (y, oy) = if self.tex.old_buttons {
                (426.0, 0.0)
            } else {
                (480.0, 1.0)
            };
            put(&mut cv, &b, rc[0], y, (0.0, oy), 1.0, WHITE, 1.0, r);
            if let Some(o) = over {
                put(
                    &mut cv,
                    &o,
                    rc[0],
                    y,
                    (0.0, oy),
                    1.0,
                    WHITE,
                    self.over_alpha(i, now).max(self.nxui_button_lit(i)),
                    r,
                )
            }
        }
        // the play mode's small icon on the Mode button (field 12, Centre (button x + 28.8, 35) from the bottom), ScaleTo 0 → 1 over 1000 ms OutElastic
        if let (Some(m), Some(b)) = (
            self.tex.mode_btn[self.play_mode.clamp(0, 3) as usize].clone(),
            rects.first().filter(|_| self.button_shown(0)),
        ) {
            let since = if self.mode_at.is_nan() {
                self.entered
            } else {
                self.mode_at
            };
            let pop = self
                .nxui_pop(now)
                .unwrap_or_else(|| crate::back::out_elastic(((now - since) / 1000.0) as f32));
            let x = self.nxui_reel_x(self.play_mode as usize, now);
            self.nxui_reel_others(&mut cv, now, b[0]);
            if !self.nxui_fly(&mut cv, now, b[0]) {
                put_add(
                    &mut cv,
                    &m,
                    b[0] + 28.8 + x,
                    445.0,
                    (0.5, 0.5),
                    pop,
                    WHITE,
                    nxui::side_alpha(x),
                    r,
                )
            }
        }
        if let Some(b) = rects.first() {
            self.nxui_burst(&mut cv, now, b[0])
        }
        bar.push(buttons_from..cv.cmds.len());
        sides.push((cv.cmds.len(), UP));
        self.draw_search_box(&mut cv, vw);
        sides.push((cv.cmds.len(), DOWN));
        let hover_from = cv.cmds.len();
        // the hover cookie (depth 1) is above the buttons (0.95, a skin's `selection-mode` can be a whole bottom bar) and the mode icon (0.97)
        // (NXUI: not while the cookie flies over from / back to the title screen)
        if let Some(c) = self.tex.cookie.clone().filter(|_| nx.is_none()) {
            put(
                &mut cv,
                &c,
                vw - 40.0,
                self.cookie_y(),
                (0.5, 0.5),
                0.55,
                WHITE,
                self.over_alpha(5, now),
                r,
            );
            self.floating.draw(
                &mut cv,
                &self.tex.face,
                (vw - 40.0) * r,
                (450.0 + 30.0 * self.nxui_drop) * r,
                r,
                0.625 * 0.55,
                0.0,
                self.over_alpha(5, now),
            );
        }
        bar.push(hover_from..cv.cmds.len());
        sides.push((cv.cmds.len(), UP));
        // (both at depth 1: over every skin element, a skin's whole-screen `selection-mode` included; only the dropdowns are above)
        // the mania scroll speed: 20 pt white α128 (drawn at 64: a colour's partial alpha applies twice), TopRight at (5, −1) from the top-right corner (under the calculation status)
        if !self.speed_label.is_empty() {
            let t = self.speed_label.clone();
            self.text_sh(
                &mut cv,
                &t,
                20.0,
                false,
                vw - 5.0,
                -1.0,
                (1.0, 0.0),
                WHITE,
                64.0 / 255.0,
            )
        }
        // the background calculation's status: 12 pt white, TopRight at (5, −1) from the top-right corner
        if let Some(t) = self.calc_text.clone() {
            self.text_sh(
                &mut cv,
                &t,
                12.0,
                false,
                vw - 5.0,
                -1.0,
                (1.0, 0.0),
                WHITE,
                1.0,
            )
        }
        self.draw_drops(&mut cv, now, vw);
        sides.push((cv.cmds.len(), 240.0)); // the open list's rows: small, each by its centre
        self.draw_drop_list(&mut cv, now, vw);
        sides.push((cv.cmds.len(), UP));
        // the flash is the main manager's top sprite (depth 1), and that manager draws after the carousel and leaderboard
        let a = self.flash(now);
        if a > 0.0 {
            cv.rect(0.0, 0.0, w as f32, h as f32, [255.0; 3], a, true)
        }
        // NXUI: the switch with the title screen
        let before = cv.cmds.len();
        if let Some(k) = nx.filter(|_| out.is_none()) {
            self.nxui_slide(
                &mut cv,
                &mut sides,
                cookie_from..cookie_to,
                k,
                (w as f32, h as f32),
                vw,
                r,
            )
        }
        // (the switch may have added commands around the cookie)
        let added = cv.cmds.len() - before;
        for b in &mut bar {
            if b.start > cookie_from {
                b.start += added
            }
            if b.end > cookie_from {
                b.end += added
            }
        }
        cv.bar = bar;
        if let Some((dt, _)) = out {
            // the main sprite manager's sprites: MoveToRelative (0, ±110) over 800 ms, easing out, up when
            // above y 240, down below. Those are the bars, buttons, texts, cookie, back button and user panel.
            // The side is the sprite's anchor (its position), not its middle: a skin's art can be far bigger than its spot
            // (WhiteCat's `selection-mode` is a whole-screen frame anchored to the bottom edge, so it goes down).
            let d = 110.0 * crate::skinned::ease_out((dt / 800.0) as f32) * r;
            sides.push((cv.cmds.len(), UP));
            for k in 0..sides.len() - 1 {
                let ((from, side), to) = (sides[k], sides[k + 1].0);
                slide(&mut cv.cmds[from..to], d, side * r);
            }
            return cv; // the player draws its own cursor
        }
        self.draw_cursor(&mut cv, sprites, now, r);
        cv
    }

    fn draw_cursor(&self, cv: &mut Canvas, sprites: &Sprites, now: f64, r: f32) {
        // linear FadeOut 300 from 1; invisible (no trail) from alpha 0.001
        let (a, until) = if self.exit_at.is_nan() {
            (1.0, f64::INFINITY)
        } else {
            (
                (1.0 - (now - self.exit_at) / 300.0).clamp(0.0, 1.0) as f32,
                self.exit_at + 300.0 * 0.999,
            )
        };
        draw_cursor_fading(
            cv,
            sprites,
            &self.inputs,
            now as i32,
            r,
            |x, y| (x, y),
            a,
            f64::NEG_INFINITY..until,
        );
    }

    /// One carousel panel for row `k` at `scroll`, alpha × `mul`; `live`: on screen (advances its thumbnail timer).
    #[allow(clippy::too_many_arguments)]
    fn draw_panel(
        &mut self,
        cv: &mut Canvas,
        now: f64,
        k: Key,
        p: &mut Panel,
        scroll: f32,
        mul: f32,
        selected: bool,
        vw: f32,
        live: bool,
    ) {
        let r = cv.h as f32 / 480.0;
        let (x, y) = (p.x, p.y - scroll);
        if !(-40.0..520.0).contains(&y) || x > vw || mul <= 0.0 {
            return;
        }
        let (fade, col, stars_at) = (
            ((now - p.born) / 200.0).clamp(0.0, 1.0) as f32 * mul,
            col_at(&p.col, now),
            p.exp,
        );
        // group header: the panel background (opaque colours) and "name (n maps)" 24 pt CentreLeft 15 in,
        // SongSelectActiveText while open
        if k.0 >= HEAD {
            let g = k.0 - HEAD;
            put(cv, &self.tex.panel, x, y, (0.0, 0.5), 1.0, col, fade, r);
            let n = self.group_count(g);
            let label = format!(
                "{} ({n} map{})",
                self.groups[g].0,
                if n != 1 { "s" } else { "" }
            );
            let tc = if self.is_open(g) {
                self.tex.text.0
            } else {
                self.tex.text.1
            };
            return self.text(cv, &label, 24.0, false, x + 15.0, y, (0.0, 0.5), tc, fade);
        }
        let a = if selected { 220.0 } else { 240.0 } / 255.0;
        put(cv, &self.tex.panel, x, y, (0.0, 0.5), 1.0, col, a * fade, r);
        let d = &self.sets[k.0][k.1.unwrap_or_else(|| self.first_shown(k.0))];
        // mania (a mania map, or an osu! map while playing mania) adds the key count with the mods, "↓" for OD 4 and below
        let version = if d.mode == 3 || d.mode == 0 && self.play_mode == 3 {
            format!(
                "{} ({}K{})",
                d.version,
                d.mania_keys_with(self.mods),
                if d.od.round_ties_even() <= 4.0 {
                    "↓"
                } else {
                    ""
                }
            )
        } else {
            d.version.clone()
        };
        let (thumb, title, by, stars, grade, mode, set_id) = (
            d.thumb.clone(),
            d.title_auto(self.unicode).to_string(),
            format!("{} // {}", d.artist_auto(self.unicode), d.creator),
            d.stars,
            d.grade,
            d.mode,
            d.ids[1],
        );
        let num2 = if self.thumbs && thumb.is_some() {
            75.0
        } else {
            5.0
        };
        // thumbnail = stable's web sprite (its texture getter): loaded only once drawn for 500 ms (100 while expanded) (draws < 200 ms apart add
        // up, a longer gap restarts), so scrolling past panels loads nothing; a missing file is downloaded first (once) and loaded when
        // it's there; it fades in over 400 ms (the panel's load callback)
        let loaded = if let (true, Some(file)) = (self.thumbs, &thumb) {
            let t = &mut p.thumb;
            if live {
                let gap = now - t[0];
                t[1] = if gap < 200.0 { t[1] + gap } else { 0.0 };
                t[0] = now;
                if t[1] >= if k.1.is_some() { 100.0 } else { 500.0 } && t[2].is_nan() {
                    if file.exists() {
                        t[2] = now
                    } else if self.thumbs_asked.insert(file.clone()) {
                        self.thumb_requests.push((
                            set_id,
                            file.clone(),
                            set_bg(&self.sets[k.0]).or(d.bg.clone()),
                        ))
                    }
                }
            }
            t[2]
        } else {
            f64::NAN
        };
        if !loaded.is_nan() {
            if let Some(img) = thumb.and_then(|t| self.image(&t)) {
                // thumbnail: CentreLeft (5.2, 0.25), 1.425 × 0.5 for the large one; additive (50,50,50) while collapsed; expanding switches
                // to normal blending and fades it in again from 0 over 1000 ms (the last fade-in wins over the load's) as it turns white
                let g = tint_at(p.tint, now);
                let since = if p.open > loaded {
                    (now - p.open) / 1000.0
                } else {
                    (now - loaded) / 400.0
                };
                let sz = 0.625 * 1.425 * 0.5;
                let (tw, th) = (img.w as f32 * sz * r, img.h as f32 * sz * r);
                cv.cmds.push(Cmd::Sprite {
                    img,
                    cx: (x + 5.2) * r + tw / 2.0,
                    cy: (y + 0.25) * r,
                    w: tw,
                    h: th,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [g / 255.0; 3],
                    alpha: fade * since.clamp(0.0, 1.0) as f32,
                    additive: k.1.is_none(),
                });
            }
        }
        // icons: rank (grade) and mode (non-osu! maps) with the extras; with the extras state they push the text right at once,
        // while they (and the difficulty name) fade in / out over 300 ms; that fade replaces the panel's 200 ms one
        let extras = self.extras(k);
        let ext_a = tint_at(p.ext, now) * mul;
        let mode_icon = mode != 0;
        let rank = self.tex.ranks.get(&grade).cloned();
        let shift = 5.0
            + if extras && (mode_icon || rank.is_some()) {
                20.0
            } else {
                3.0
            };
        // text: skin.ini colours, no contrast check; on expanded, unselected difficulties title and artist are at alpha 50
        let (active, inactive) = self.tex.text;
        let (tc, faded) = if selected {
            (active, 1.0)
        } else if k.1.is_some() {
            (inactive, 50.0 / 255.0)
        } else {
            (inactive, 1.0)
        };
        // the mode icon is tinted with the text colour like the difficulty name (never faded)
        if mode_icon {
            if let Some(sp) = self.tex.modes.get(mode as usize).cloned().flatten() {
                put(
                    cv,
                    &sp,
                    x + 5.0 + num2 + 1.0,
                    y - 13.0,
                    (0.0, 0.5),
                    0.8,
                    tc,
                    ext_a,
                    r,
                )
            }
        }
        if let Some(sp) = rank {
            put(
                cv,
                &sp,
                x + 5.0 + num2 - 1.0,
                y + if mode_icon { 14.0 } else { 0.0 },
                (0.0, 0.5),
                1.0,
                WHITE,
                ext_a,
                r,
            )
        }
        self.text(
            cv,
            &title,
            16.0,
            false,
            x + num2 + shift,
            y - 16.0,
            (0.0, 0.5),
            tc,
            fade * faded,
        );
        self.text(
            cv,
            &by,
            12.0,
            false,
            x + num2 + 1.0 + shift,
            y - 4.0,
            (0.0, 0.5),
            tc,
            fade * faded,
        );
        if ext_a > 0.0 {
            self.text(
                cv,
                &version,
                12.0,
                true,
                x + num2 + 1.0 + shift,
                y + 7.0,
                (0.0, 0.5),
                tc,
                ext_a,
            )
        }
        // the stars are made with the extras state and dropped with it (no fade out); being added after the panel's fade-in,
        // they only follow the carousel's own fades (`mul`)
        if extras {
            if let Some(star) = self.tex.star.clone() {
                draw_stars(
                    cv,
                    &star,
                    x + shift + num2,
                    y + 18.0,
                    stars.unwrap_or(0.0),
                    now - stars_at,
                    tc,
                    mul,
                    r,
                )
            }
        }
    }

    /// Search mode animation: (backdrop alpha, backdrop y, results line alpha). On: alpha 0.4 → 0.95 over 300 ms,
    /// y 46 → 54 over 200 ms (out), results fade in over 300; off: back over 200 ms.
    fn search_anim(&self, now: f64) -> (f32, f32, f32) {
        let (on, t) = self.search_on;
        let p = |d: f64| ((now - t) / d).clamp(0.0, 1.0) as f32;
        let e = crate::skinned::ease_out(p(200.0));
        if on {
            (0.4 + 0.55 * p(300.0), 46.0 + 8.0 * e, p(300.0))
        } else {
            (0.95 - 0.55 * p(200.0), 54.0 - 8.0 * e, 1.0 - p(200.0))
        }
    }

    /// Search backdrop: built-in `menu-button-background`, field 8 (top right) Centre at (14, y), colour (0, 0, 0, 102).
    /// The colour's alpha scales the sprite's alpha (0.4 idle, 0.95 searching), so it draws at 0.16 / 0.38.
    fn draw_search_bg(&mut self, cv: &mut Canvas, now: f64, vw: f32) {
        let (a, y, _) = self.search_anim(now);
        let Some(p) = self.tex.search_bg.clone() else {
            return;
        };
        put(
            cv,
            &p,
            vw - 14.0,
            y,
            (0.5, 0.5),
            1.0,
            [0.0; 3],
            a * 102.0 / 255.0,
            cv.h as f32 / 480.0,
        );
    }

    /// "Search:" GreenYellow 13 pt bold at field 8 (220, 54), the text box (bold 13, placeholder "Type to search!") right after it, the
    /// results line 11 pt bold at (220, 66).
    /// "Search:" label and the results line (depth 0.81: under the bars and buttons).
    fn draw_search_text(&mut self, cv: &mut Canvas, now: f64, vw: f32) {
        let lab = self.l("SongSelection_Search");
        self.text(
            cv,
            &lab,
            13.0,
            true,
            vw - 220.0,
            54.0,
            (0.0, 0.0),
            [173.0, 255.0, 47.0],
            1.0,
        );
        let res = match self.found {
            None => self.l("SongSelection_Searching"),
            Some(0) => self.l("SongSelection_Reset"),
            Some(1) => self.l("SongSelection_MatchFound").replace("{0}", "1"),
            Some(n) => self
                .l("SongSelection_MatchesFound")
                .replace("{0}", &n.to_string()),
        };
        let a = self.search_anim(now).2;
        self.text(cv, &res, 11.0, true, vw - 220.0, 66.0, (0.0, 0.0), WHITE, a);
    }

    /// The search text box (depth 0.98): above the buttons (0.95) and the Mode button's icon (0.97), which a skin can use
    /// as top-bar art, so the typed text is never covered.
    fn draw_search_box(&mut self, cv: &mut Canvas, vw: f32) {
        let lab = self.l("SongSelection_Search");
        crate::text_edit::text_box(
            [vw - 222.0, 50.0, vw, 80.0],
            cv.h as f32 / 480.0,
            &self.search,
            false,
        );
        let lw = self.text_w(&lab, 13.0, true, cv.h as f32);
        let txt = if self.search.is_empty() {
            self.l("SongSelection_TypeToBegin")
        } else {
            self.search.clone()
        };
        // the box sits at WidthScaled (the virtual width rounded up) − 220 + the label's width, the label itself at the exact width − 220
        // (snapped to a pixel like stable: a half rounds to even)
        let r = cv.h as f32 / 480.0;
        let x = ((crate::width_scaled(vw) - 220.0 + lw) * r).round_ties_even() / r;
        self.text(cv, &txt, 13.0, true, x, 54.0, (0.0, 0.0), WHITE, 1.0);
    }

    /// Tabs: `selection-tab` in Crimson (hover: +20/+50/+50 over 80 ms), the current grouping's one (if it has a tab)
    /// white with black text; labels 9.6 pt bold (12 × the control's 0.8) centred on the tab position, cut at 16 characters + "..". Tab 0 is on top (depth
    /// falls with the index), so they are drawn from the left.
    /// alpha of `-over` sprite `i` (linear fade, see `hover_btn`)
    /// The mode menu (its layer draws after the carousel and leaderboard, before the bars and buttons).
    fn draw_picker(&mut self, cv: &mut Canvas, now: f64, vw: f32) {
        let r = cv.h as f32 / 480.0;
        let x0 = self.button_rects(vw).first().map_or(140.0, |b| b[0]);
        let px = 24.0 * cv.h as f32 / 768.0 * 4.0 / 3.0;
        for i in 0..4 {
            let (bg, sa) = self.picker.alpha(i, now);
            if bg <= 0.0 && sa <= 0.0 {
                continue;
            }
            let [x, y, x1, y1] = Picker::rect(x0, i);
            let c = self.picker.colour(i, now);
            // the colour's alpha multiplies the sprite alpha when it is strictly between 0 and 255
            let ca = if c[3] > 0.0 && c[3] < 255.0 {
                c[3].floor() / 255.0
            } else {
                1.0
            };
            cv.rect(
                x * r,
                y * r,
                x1 * r,
                y1 * r,
                [c[0], c[1], c[2]],
                bg * ca,
                false,
            );
            let (sc, dx) = self.picker.hover_anim(i, now);
            if let Some((sp, builtin)) = self.tex.mode_med[i].clone() {
                put(
                    cv,
                    &sp,
                    x + 40.0,
                    y + 40.0,
                    (0.5, 0.5),
                    if builtin { sc } else { 1.0 },
                    WHITE,
                    sa,
                    r,
                )
            }
            let key = (i, px.to_bits());
            if !self.picker.labels.contains_key(&key) {
                if let Some(img) = self
                    .fonts
                    .get(&Face::Bold)
                    .and_then(|f| gdi_text(f, MODE_NAMES[i], px, true))
                {
                    self.picker.labels.insert(key, Arc::new(img));
                }
            }
            if let Some(img) = self.picker.labels.get(&key).cloned() {
                let (iw, ih) = (img.w as f32, img.h as f32);
                cv.cmds.push(Cmd::Sprite {
                    img,
                    cx: ((x + 90.0 + dx) * r).round() + iw / 2.0,
                    cy: ((y + 40.0) * r - ih / 2.0).round() + ih / 2.0,
                    w: iw,
                    h: ih,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: sa,
                    additive: false,
                });
            }
        }
    }

    fn over_alpha(&self, i: usize, now: f64) -> f32 {
        let (on, since, from) = self.hover_btn[i];
        let to = if on { 1.0 } else { 0.01 };
        from + (to - from) * ((now - since) / 100.0).clamp(0.0, 1.0) as f32
    }

    fn draw_tabs(&mut self, cv: &mut Canvas, now: f64, vw: f32) {
        let Some(t) = self.tex.tab.clone() else {
            return;
        };
        let r = cv.h as f32 / 480.0;
        // from the left (tab 0, the rightmost, is on top), the selected tab raised above them all
        let mut tabs: Vec<_> = self.tab_rects(vw).into_iter().rev().collect();
        tabs.sort_by_key(|&(i, _)| GROUPS[TABS[i]].0 == self.group);
        for (i, rc) in tabs {
            let (on, at) = self.ui_hov[i];
            let p = ((now - at) / 80.0).clamp(0.0, 1.0) as f32;
            let cur = GROUPS[TABS[i]].0 == self.group;
            let col = if cur {
                WHITE
            } else {
                lerp_c(CRIMSON, [240.0, 70.0, 110.0], if on { p } else { 1.0 - p })
            };
            put(cv, &t, rc[0], rc[1], (0.0, 0.0), 1.0, col, 1.0, r);
            let mut label = self.l(GROUPS[TABS[i]].1);
            if label.chars().count() > 16 {
                label = label.chars().take(16).collect::<String>() + ".."
            }
            // white labels keep pText's shadow; the selected tab's black one has none
            let h = cv.h as f32;
            let Some(img) = self.text_img_sh(Face::Bold, &label, 9.6 * h / 768.0 * 4.0 / 3.0, !cur)
            else {
                continue;
            };
            let (iw, ih) = (img.w as f32, img.h as f32);
            let (x, y) = (
                (crate::width_scaled(vw) - 55.0 - 74.0 * i as f32) * r,
                41.0 * r,
            );
            let rgb = if cur { [0.0; 3] } else { [1.0; 3] };
            // a shadowed bitmap's own colour is already white over the black shadow, so only the selected (unshadowed) one is tinted
            // stable's label bitmap is its 65.6 × 9.6 box in whole px, centred on the tab position, the text at its top and centred in the
            // box's exact width (this image has ~1.5 px more on its right than on its left)
            let (bw, bh) = (65.6 * r, 9.6 * r);
            let (left, top) = (
                x - bw.floor() / 2.0 + bw / 2.0 - (iw - 1.5) / 2.0,
                y - bh.floor() / 2.0,
            );
            cv.cmds.push(Cmd::Sprite {
                img,
                cx: left.round() + iw / 2.0,
                cy: top.round() + ih / 2.0,
                w: iw,
                h: ih,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: rgb,
                alpha: 1.0,
                additive: false,
            });
        }
    }

    /// Dropdown headers: (0,0,0,128) box with corners rounded 5 (× H/768 px) and a 1 px border (Group / Sort: their
    /// label colour / 1.2, ranking (31,184,255,180)), 13 pt text (ranking 14), FontAwesome chevron_down 14 centred
    /// at (width − 8, 8); hovered, the box takes the hover colour (Group / Sort: the label colour, ranking (187,17,119)).
    /// The ranking shows `rank` (Local again after every leaderboard load offline).
    fn draw_drops(&mut self, cv: &mut Canvas, _now: f64, vw: f32) {
        let r = cv.h as f32 / 480.0;
        let boxes = self.drop_boxes(vw, cv.h as f32);
        let name = |list: &[(&str, &'static str)], v: &str| {
            list.iter().find(|e| e.0 == v).map_or(list[0].1, |e| e.1)
        };
        let (group, sort, rank) = (
            name(&self.drop_items(0), &self.group),
            name(&SORTS, &self.sort),
            name(&RANKS.map(|r| (r.0, r.1)), &self.rank),
        );
        let items = [
            (
                "SongSelection_Group",
                GROUP_BLUE,
                group,
                13.0,
                GROUP_BLUE.map(|c| c / 1.2),
                1.0,
            ),
            (
                "SongSelection_Sort",
                SORT_GREEN,
                sort,
                13.0,
                SORT_GREEN.map(|c| c / 1.2),
                1.0,
            ),
            (
                "",
                [187.0, 17.0, 119.0],
                rank,
                14.0,
                [31.0, 184.0, 255.0],
                180.0 / 255.0,
            ),
        ];
        for (j, ((x, y, bw), (_, col, text, size, border, ba))) in
            boxes.into_iter().zip(items).enumerate()
        {
            if self.offline && j == 2 {
                continue;
            }
            let (bg, a) = if self.ui_hov[5 + j].0 {
                (col, 1.0)
            } else {
                ([0.0; 3], 128.0 / 255.0)
            };
            // the header is one bitmap: on whole pixels (position rounded half to even), whole-px size, the text at its top left
            let (x, y) = ((x * r).round_ties_even() / r, (y * r).round_ties_even() / r);
            let (pw, ph) = (((bw + 2.0) * r).floor() / r, (15.0 * r).floor() / r);
            crate::options::rrect(
                cv,
                x,
                y,
                x + pw,
                y + ph,
                [crate::options::RAD; 4],
                bg.map(|c| c as u8),
                a,
                r,
            );
            // border pen round(H/768) px wide (2 from 960 high, none below 384), centred on the outermost pixels: half of it past the first
            let pen = (cv.h as f32 / 768.0).round();
            if pen > 0.0 {
                crate::options::rrect_line(
                    cv,
                    x,
                    y,
                    x + pw,
                    y + ph,
                    [crate::options::RAD; 4],
                    pen / 2.0 + 0.5,
                    border.map(|c| c as u8),
                    ba,
                    r,
                )
            }
            self.text_sh(cv, &self.l(text), size, false, x, y, (0.0, 0.0), WHITE, 1.0);
            self.text_in(
                cv,
                Face::Awesome,
                "\u{f078}",
                14.0,
                x + bw - 8.0,
                y + 8.0,
                (0.5, 0.5),
                WHITE,
                1.0,
            );
        }
    }

    /// Labels "Group" / "Sort" 22 pt BottomRight at (their dropdown's x, 40).
    fn draw_drop_labels(&mut self, cv: &mut Canvas, vw: f32) {
        let boxes = self.drop_boxes(vw, cv.h as f32);
        for ((x, _, _), (label, col)) in boxes.into_iter().zip([
            ("SongSelection_Group", GROUP_BLUE),
            ("SongSelection_Sort", SORT_GREEN),
        ]) {
            // shortcut: drawn 5/3 higher: stable's text box is ~0.09 em taller than gdi_text's (as for the back button and ranking label), fix in gdi_text once the box height is known
            self.text_sh(
                cv,
                &self.l(label),
                22.0,
                false,
                x,
                40.0 - 5.0 / 3.0,
                (1.0, 1.0),
                col,
                1.0,
            )
        }
    }

    /// Option `k` of `n` of list `j` (0 Group, 1 Sort): (offset below the header top, alpha), as the options panel's dropdowns.
    fn drop_row(&self, j: usize, k: usize, n: usize, now: f64) -> Option<(f32, f32)> {
        match (self.drop, self.drop_close) {
            (Some((o, t)), _) if o == j => crate::options::drop_row_motion(k, n, now - t, None),
            (_, Some((o, t, age))) if o == j => {
                crate::options::drop_row_motion(k, n, age, Some(now - t))
            }
            _ => None,
        }
    }

    /// (value, label) of list `j`: 0 Group (By Key Count after By Difficulty in mania), 1 Sort, 2 ranking
    fn drop_items(&self, j: usize) -> Vec<(&'static str, &'static str)> {
        match j {
            0 => {
                let mut v = GROUPS.to_vec();
                if self.play_mode == 3 {
                    v.insert(6, MANIA_KEYS)
                }
                // offline: no online favourites
                if self.offline {
                    v.retain(|g| g.0 != "Online_Favourites")
                }
                v
            }
            1 => SORTS.to_vec(),
            _ => RANKS.iter().map(|r| (r.0, r.1)).collect(),
        }
    }
    /// a supporter-only ranking row: no hover effect (400)
    /// A supporter-only ranking without supporter: grey, no hover (still clickable: it says supporter is needed), like stable.
    fn drop_off(&self, j: usize, k: usize) -> bool {
        j == 2 && RANKS[k].2 && !self.supporter
    }

    /// pText's border effect (`TextBorder`): the text over itself in (20,20,20) α160 offset by a pixel each way; white.
    #[allow(clippy::too_many_arguments)]
    fn text_bordered(
        &mut self,
        cv: &mut Canvas,
        s: &str,
        size: f32,
        bold: bool,
        x: f32,
        y: f32,
        (ax, ay): (f32, f32),
        alpha: f32,
    ) {
        if s.is_empty() || alpha <= 0.0 {
            return;
        }
        let h = cv.h as f32;
        let face = Self::face(bold, size, h);
        let px = size * h / 768.0 * 4.0 / 3.0;
        let key = (face, s.to_string(), (px * 4.0) as u32);
        let img = match self.bordered.get(&key) {
            Some(i) => i.clone(),
            None => {
                let Some(t) = self.text_img(face, s, px) else {
                    return;
                };
                let b = Arc::new(crate::notice::bordered(&t, size * h / 768.0));
                self.bordered.insert(key, b.clone());
                b
            }
        };
        let (iw, ih, r) = (img.w as f32, img.h as f32, h / 480.0);
        // the border adds a pixel on each side
        cv.cmds.push(Cmd::Sprite {
            img,
            cx: (x * r - (iw - 2.0) * ax - 1.0).round() + iw / 2.0,
            cy: (y * r - (ih - 2.0) * ay - 1.0).round() + ih / 2.0,
            w: iw,
            h: ih,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0; 3],
            alpha,
            additive: false,
        });
    }

    /// The leaderboard's area (virtual): the scroll container at (−5, 92), 290 × 267.
    fn over_scores(m: (f32, f32)) -> bool {
        m.0 >= -5.0 && m.0 < 285.0 && m.1 >= 92.0 && m.1 < 359.0
    }

    /// A leaderboard avatar arrived (None: it couldn't be loaded; not asked for again).
    pub fn avatar(&mut self, now: f64, id: i32, img: Option<Image>) {
        if let Some(i) = img {
            self.lb.avatars.insert(id, Some(Arc::new(i)));
            self.avatar_at.insert(id, now);
        }
    }

    /// The selected map's leaderboard key: its MD5 (of the file) and the mode it plays in.
    fn lb_map(&self) -> Option<(String, u8)> {
        let d = self.selected()?;
        Some((
            std::fs::read(&d.path)
                .map(|b| crate::bancho::md5_hex(&b))
                .unwrap_or_default(),
            d.app_mode as u8,
        ))
    }

    /// Whether the leaderboard is an online one (stable's `OnlineScoreDisplay`): connected, a ranking other than Local.
    /// shortcut: stable also counts a guest that never failed to connect (it then shows nothing); here a guest always gets Local
    fn online_display(&self) -> bool {
        self.connected && self.rank != "Local"
    }

    /// stable's `RefreshScores`: online, the rows clear, the spinner fades in (200 ms) and the selected map's leaderboard is asked
    /// for after 400 ms (Friends / Country 1000, forced at once; a newer request drops a waiting one); offline the local one shows.
    /// Unforced, nothing new is asked while the map's last request is out.
    pub fn refresh_scores(&mut self, now: f64, force: bool) {
        if !self.online_display() {
            return self.show_scores(now, false);
        }
        let Some(map) = self.lb_map() else { return };
        if !force && self.lb.retrieving(&map) {
            return;
        }
        self.set_spinner(true, now);
        self.clear_scores(now);
        let at = now
            + self.clock_offset
            + if force {
                0.0
            } else if matches!(self.rank.as_str(), "Friends" | "Country") {
                1000.0
            } else {
                400.0
            };
        let Some(d) = self.selected() else { return };
        let (path, file, set) = (
            d.path.clone(),
            d.path
                .file_name()
                .map_or(String::new(), |f| f.to_string_lossy().into_owned()),
            d.ids[1],
        );
        let query = crate::leaderboard::query(&self.rank, &map.0, &file, map.1, set, self.mods);
        self.lb.request(map, path, &self.rank.clone(), query, at);
    }

    /// A score was submitted for `map`: its leaderboard is dropped, and asked for again at once if it's the one showing.
    pub fn score_submitted(&mut self, now: f64, map: &(String, u8)) {
        self.lb.boards.remove(map);
        if self.lb_map().as_ref() == Some(map) {
            self.refresh_scores(now, true)
        }
    }

    /// The server's reply to request `token` (None: it failed): kept for its map, whose beatmap takes what it says (`apply_reply`); shown
    /// if that's still the selected one. Returns (whether the reply read fully, the online-offset message to show).
    pub fn online_scores(
        &mut self,
        now: f64,
        token: u64,
        body: Option<&str>,
    ) -> (bool, Option<String>) {
        let unix_now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let Some((p, ok)) = self.lb.reply(token, body, unix_now) else {
            return (true, None);
        };
        let board = self.lb.boards[&p.map].clone();
        let mut msg = None;
        for d in self
            .sets
            .iter_mut()
            .chain(self.all.iter_mut())
            .flatten()
            .filter(|d| d.path == p.path)
        {
            msg = apply_reply(d, &board).or(msg)
        }
        if self.roll.is_none() && self.lb_map().is_some_and(|m| m == p.map) {
            self.show_scores(now, true)
        }
        (ok, msg)
    }

    /// stable's `ShowScores`: the status icon fades out (200 ms), the spinner too (50); the rows are replaced. Not connected, the
    /// ranking goes back to Local; a supporter-only one without supporter to Global. Online, the map's last reply for this ranking
    /// (none or empty: it's asked for, unless one is out or this is the reply) with the personal best below ("Personal Best" at
    /// (120, 362), its row at 382), Friends listing your own best among them; Local, scores.db's scores in the mode the map plays in.
    /// No rows: the status icon. With the player's own score 8th or lower the list scrolls to show it.
    fn show_scores(&mut self, now: f64, reply: bool) {
        if let Some((i, t)) = self.status_icon.take() {
            self.status_old = Some((i, t, now, Self::icon_alpha(t, now)))
        }
        self.set_spinner(false, now);
        // the forum button shows for maps with a beatmap id
        let forum = self.selected().is_some_and(|d| d.ids[0] != 0);
        if forum != self.forum_vis.0 {
            self.forum_vis = (forum, now, self.forum_alpha(now))
        }
        self.clear_scores(now);
        let Some(map) = self.lb_map() else { return };
        let online = self.online_display();
        if !online {
            self.rank = "Local".into()
        } else if RANKS.iter().any(|r| r.2 && r.0 == self.rank) && !self.supporter {
            self.rank = "Top".into()
        }
        self.rows_at = now;
        let mut personal = None;
        let (scores, info): (Vec<osm_db::Score>, Vec<(i32, i32)>) = if self.rank != "Local" {
            let board = self.lb.boards.get(&map);
            if board.is_none_or(|b| b.scores.is_empty() || b.rank != self.rank)
                && !self.lb.retrieving(&map)
                && !reply
            {
                return self.refresh_scores(now, false);
            }
            let Some(board) = board.cloned() else { return };
            let mut rows = board.scores.clone();
            if let Some(me) = board.personal.as_ref().filter(|_| self.rank == "Friends") {
                if !rows.iter().any(|s| s.score.player == me.score.player) {
                    let at = rows
                        .iter()
                        .position(|s| s.score.score < me.score.score)
                        .unwrap_or(rows.len());
                    rows.insert(at, me.clone());
                }
                for (k, e) in rows.iter_mut().enumerate() {
                    e.rank = k as i32 + 1
                }
            }
            (personal, self.pb_total) = (Some(board.personal), board.total);
            self.score_replays = rows.iter().map(|e| e.has_replay).collect();
            rows.into_iter()
                .map(|e| (e.score, (e.user_id, e.rank)))
                .unzip()
        } else {
            let db = (!self.inst.as_os_str().is_empty())
                .then(|| {
                    std::fs::read(self.inst.join("scores.db"))
                        .ok()
                        .and_then(|b| osm_db::parse_scores(&b).ok())
                })
                .flatten();
            let v: Vec<osm_db::Score> = db
                .and_then(|(_, maps)| maps.into_iter().find(|m| m.0 == map.0))
                .map(|(_, v)| v.into_iter().filter(|s| s.mode == map.1).collect())
                .unwrap_or_default();
            let info = (1..=v.len() as i32).map(|k| (0, k)).collect();
            (v, info)
        };
        (self.scores, self.score_info, self.online_rows) = (scores, info, self.rank != "Local");
        let n = self.scores.len();
        if n == 0 {
            (self.status_icon, self.update_at, self.icon_hover) = (
                Some((self.status_icon_for(&map), now)),
                None,
                (false, now, 0.0),
            );
            return self.update_top_icon(now);
        }
        if online {
            // the personal best's grade becomes the map's in this mode (not from a Selected Mods leaderboard)
            if let Some(Some(pb)) = personal.as_ref().filter(|_| self.rank != "SelectedMod") {
                let g = ["XH", "SH", "X", "S", "A", "B", "C", "D"]
                    .iter()
                    .position(|g| *g == crate::ranking::Score::from_saved(&pb.score).grade())
                    .unwrap_or(7) as u8;
                let slot = db_grade_slot(self.play_mode);
                if self.selected().is_some_and(|d| d.grade != g) {
                    self.edit_selected(|d| {
                        d.grades[slot] = g;
                        d.grade = g
                    })
                }
            }
            (self.personal, self.pb_bg) = (personal.map(|p| (p, now)), RowHover::IDLE)
        }
        self.score_bg = vec![RowHover::IDLE; n];
        self.score_scroll.max = (n as f32 * 33.0 - 267.0).max(0.0);
        if let Some(i) = self
            .scores
            .iter()
            .position(|s| s.player == self.username)
            .filter(|&i| i >= 8 && n > 8)
        {
            self.score_scroll.pos = self.score_scroll.max * (i - 7) as f32 / (n - 8) as f32
        }
        // the rows' background pulse: from 150 ms before the next beat, over a whole number of 2-beat steps ≥ 1050 ms
        let beat = self.clock.map_or(1000.0, |c| c.2).max(1.0);
        let progress = self
            .clock
            .map_or(0.0, |(song, off, b)| ((song - off) / b).rem_euclid(1.0));
        let step = (2.0 * beat).clamp(100.0, 5250.0);
        self.pulse = (
            now + beat * (1.0 - progress) - 150.0,
            (1050.0 / step).ceil() * step,
        );
        self.update_top_icon(now);
    }

    /// stable's `UpdateStatusIcon` (on a beatmap change and after the leaderboard is shown): the top-left icon by the map's status.
    fn update_top_icon(&mut self, now: f64) {
        let status = self
            .lb_map()
            .and_then(|m| self.lb.boards.get(&m).map(|b| b.status))
            .unwrap_or_else(|| self.selected().map_or(0, |d| d.status as i32));
        self.top_icon.retarget(status, now);
    }

    /// stable's `ClearScores`: the rows go at once, the personal best section fades out over 500 ms.
    fn clear_scores(&mut self, now: f64) {
        (self.scores, self.score_info, self.score_replays) = (vec![], vec![], vec![]);
        self.score_scroll = crate::options::Scroll {
            pos: 0.0,
            vel: 0.0,
            decay: -0.98,
            max: 0.0,
        };
        (self.score_hov, self.score_press) = ((None, f64::MIN), None);
        if let Some((p, t)) = self.personal.take() {
            self.personal_old = Some((p, t, now))
        }
    }

    /// The status icon with no rows (stable's `ShowStatusIcon`): no records, except online: an update available, else by the map's
    /// status (unknown / not submitted / not ranked; ranked ones keep no records), lazer-only over all.
    fn status_icon_for(&self, map: &(String, u8)) -> usize {
        if !self.online_display() {
            return 0;
        }
        let board = self.lb.boards.get(map);
        if board.is_some_and(|b| b.update) {
            return 4;
        }
        let status = board.map_or_else(
            || self.selected().map_or(0, |d| d.status as i32),
            |b| b.status,
        );
        let icon = match status {
            0 => 1,
            1 => 2,
            2 => 3,
            _ => 0,
        };
        if board.is_some_and(|b| b.lazer_only) {
            5
        } else {
            icon
        }
    }

    /// The update was started (its icon was clicked and confirmed): the icon fades to 0.2 over 400 ms and takes no more clicks, its pulse
    /// shrinks instead of growing.
    pub fn update_started(&mut self, now: f64) {
        self.update_at = Some(now);
        self.icon_hover = (false, now, self.icon_green(now))
    }

    /// An update's download ended; when it replaced the map at `path` (`fresh`: the file read again), that map takes the new file's
    /// header, MD5 and no star ratings (they're calculated again), keeping what osu!.db knows of it, and collections follow the new
    /// MD5 (returned: whether any changed). The selected map's leaderboard is asked for again.
    pub fn update_finished(&mut self, now: f64, path: &Path, fresh: Option<Diff>) -> bool {
        let mut moved = false;
        let old = self.all.iter().flatten().find(|d| d.path == path).cloned();
        if let (Some(mut n), Some(old)) = (fresh, old) {
            n.md5 = std::fs::read(&n.path)
                .map(|b| crate::bancho::md5_hex(&b))
                .unwrap_or_default();
            (
                n.ids,
                n.offsets,
                n.grades,
                n.played,
                n.status,
                n.title_font,
                n.licence,
                n.mania_speed,
                n.last_played,
                n.replied,
                n.reread,
            ) = (
                old.ids,
                old.offsets,
                old.grades,
                old.played,
                old.status,
                old.title_font.clone(),
                old.licence.clone(),
                old.mania_speed,
                old.last_played,
                old.replied,
                true,
            );
            (n.stars_by, n.mod_stars_by) = Default::default();
            n.db_visual = old.db_visual;
            n.set_play_mode(self.play_mode);
            for (_, list) in self.collections.iter_mut() {
                if let Some(i) = list.iter().position(|m| *m == old.md5) {
                    list.remove(i);
                    list.push(n.md5.clone());
                    moved = true
                }
            }
            self.sets
                .iter_mut()
                .chain(self.all.iter_mut())
                .flatten()
                .filter(|d| d.path == path)
                .for_each(|d| *d = n.clone());
        }
        self.update_at = None;
        self.refresh_scores(now, true);
        moved
    }

    /// the forum button's alpha (fades 300 ms)
    fn forum_alpha(&self, now: f64) -> f32 {
        let (on, t, from) = self.forum_vis;
        from + (if on { 1.0 } else { 0.0 } - from) * ((now - t) / 300.0).clamp(0.0, 1.0) as f32
    }

    /// the update icon's LimeGreen amount (hover over 200 ms)
    fn icon_green(&self, now: f64) -> f32 {
        let (on, t, from) = self.icon_hover;
        from + (if on { 1.0 } else { 0.0 } - from) * ((now - t) / 200.0).clamp(0.0, 1.0) as f32
    }

    /// a status icon's y `since` it showed: 170, moving 30 down over 400 ms
    fn icon_y(since: f64, now: f64) -> f32 {
        170.0 + 30.0 * crate::skinned::ease_out(Self::icon_alpha(since, now))
    }

    /// a status icon's alpha `since` it showed: FadeIn 400
    fn icon_alpha(since: f64, now: f64) -> f32 {
        ((now - since) / 400.0).clamp(0.0, 1.0) as f32
    }

    /// The loading spinner fades in over 200 ms or out over 50.
    fn set_spinner(&mut self, on: bool, now: f64) {
        if on != self.spinner.0 {
            self.spinner = (on, now, self.spinner_alpha(now))
        }
    }
    fn spinner_alpha(&self, now: f64) -> f32 {
        let (on, t, from) = self.spinner;
        let to = if on { 1.0 } else { 0.0 };
        from + (to - from) * ((now - t) / if on { 200.0 } else { 50.0 }).clamp(0.0, 1.0) as f32
    }

    /// The score row k's top in content units, its entry delay (stable's `num2`).
    fn row_t0(&self, k: usize) -> f64 {
        self.rows_at + (k as f64 * 50.0).min(2500.0)
    }

    /// The list's content height and scrollbar thumb: (content, thumb height, thumb top) in virtual units. stable's dragger: 6 wide at
    /// x −3, max(14, view / content · view − 4) high, from y 94 down the view as the list scrolls.
    fn score_thumb(&self) -> (f32, f32, f32) {
        let content = self.scores.len() as f32 * 33.0;
        let th = (267.0 / content.max(1.0) * 267.0 - 4.0).max(14.0);
        let range = self.score_scroll.max;
        (
            content,
            th,
            94.0 + if range > 0.0 {
                self.score_scroll.pos / range * (267.0 - th - 4.0)
            } else {
                0.0
            },
        )
    }

    /// The list's input (stable's scroll container, rows needing a press on them to drag): the wheel over it scrolls 100 per notch;
    /// a press on a row arms a content drag, one on the scrollbar thumb a thumb drag; hover (rank number, "click-short"); a release
    /// within 10 units of its press on the same row clicks it ("menuhit"; left: `Action::Score`, right: `Action::ScoreMenu`).
    #[allow(clippy::too_many_arguments)]
    fn score_input(
        &mut self,
        now: f64,
        dt: f32,
        m: (f32, f32),
        covered: bool,
        buttons: i32,
        pressed: i32,
        released: i32,
        wheel: f32,
        taken: bool,
        sounds: &mut Vec<&'static str>,
        action: &mut Action,
    ) {
        let inside = Self::over_scores(m);
        let (content, th, _) = self.score_thumb();
        let range = self.score_scroll.max;
        // dragging
        // (the thumb's hover is last frame's, as the dragger sprite's is when the drag event runs)
        self.score_pan.update(
            &mut self.score_scroll,
            m,
            buttons & 1 != 0,
            inside,
            self.score_bar_hov,
            dt,
            (content - 267.0) / (267.0 - th - 4.0),
        );
        let panning = self.score_pan.dragging();
        if !panning {
            self.score_scroll.step(dt)
        }
        // the thumb: shown (fade 50) with more scores than fit while the mouse is over the list or it scrolls; YellowGreen hovered
        let show = range > 0.0 && (inside || self.score_scroll.vel.abs() > 0.01 || panning);
        if show != self.score_bar.0 {
            self.score_bar = (show, now, self.score_bar_alpha(now))
        }
        // hovered as last drawn, unless a newer manager has the hover (an open mode menu's row over the list); it beats the rows (1.1)
        self.score_bar_hov =
            !covered && inside && crate::options::thumb_hit(self.score_bar_drawn, m);
        // the wheel (not while a press is held on something)
        if inside && wheel != 0.0 && !taken && !crate::click::held() {
            let sc = &mut self.score_scroll;
            if sc.vel * wheel > 0.0 {
                sc.vel = 0.0
            }
            let to = sc.target() - 100.0 * wheel;
            sc.go(to, 0.0);
        }
        // rows: the background (menu-button-background, CentreLeft at (8, 15 + 33k) × 0.55: 240 × 35 virtual, the container's 8 of
        // dragger padding included); later rows on top
        let (bw, bh) = (
            self.tex.panel.img.w as f32 / self.tex.panel.scale as f32 * 0.625 * 0.55,
            self.tex.panel.img.h as f32 / self.tex.panel.scale as f32 * 0.625 * 0.55,
        );
        let sy = self.score_scroll.pos;
        let hov = if inside && !covered && !self.leaving && !self.score_bar_hov {
            (0..self.scores.len()).rev().find(|&k| {
                let cy = 92.0 + 4.0 + 33.0 * k as f32 + 15.0 - sy;
                now >= self.row_t0(k)
                    && m.0 >= SCORE_X
                    && m.0 < SCORE_X + bw
                    && (m.1 - cy).abs() < bh / 2.0
            })
        } else {
            None
        };
        // the personal best's row (at 382, shown 400 ms after the rows; only with a score)
        let pb = self
            .personal
            .as_ref()
            .is_some_and(|(p, t)| p.is_some() && now >= t + 400.0)
            && !covered
            && !self.leaving
            && m.0 >= 3.0
            && m.0 < 3.0 + bw
            && (m.1 - 397.0).abs() < bh / 2.0;
        let hov = hov.or(pb.then_some(PERSONAL_BEST));
        if hov != self.score_hov.0 {
            if hov.is_some() {
                sounds.push("click-short")
            }
            self.score_hov = (hov, now)
        }
        if pressed & 3 != 0 && !taken {
            self.score_press = hov.map(|k| (k, m, pressed & 1 == 0));
            if pressed & 1 != 0 {
                self.score_pan.arm(
                    m,
                    self.score_bar_hov || hov.is_some_and(|k| k != PERSONAL_BEST),
                )
            }
        }
        if released & 3 != 0 {
            if let Some((k, p0, right)) = self.score_press.take() {
                // (picking a match's map: a score click does nothing)
                if hov == Some(k)
                    && (m.0 - p0.0).hypot(m.1 - p0.1) < 10.0
                    && (released & 2 != 0) == right
                    && self.multi.is_none()
                {
                    sounds.push("menuhit");
                    // online scores have no management dialog: a right-click shows them too
                    *action = if right && !self.online_rows {
                        Action::ScoreMenu(k)
                    } else {
                        Action::Score(k)
                    };
                }
            }
        }
    }

    fn score_bar_alpha(&self, now: f64) -> f32 {
        let (on, t, from) = self.score_bar;
        from + (if on { 1.0 } else { 0.0 } - from) * ((now - t) / 50.0).clamp(0.0, 1.0) as f32
    }

    /// The scores again (stable's `ShowScores` after a deletion).
    pub fn reload_scores(&mut self, now: f64) {
        self.show_scores(now, false)
    }

    /// The score shown in leaderboard row `k`.
    pub fn score(&self, k: usize) -> Option<&osm_db::Score> {
        if k == PERSONAL_BEST {
            self.personal
                .as_ref()
                .and_then(|p| p.0.as_ref())
                .map(|e| &e.score)
        } else {
            self.scores.get(k)
        }
    }

    /// An online score's (online id, whether the server has its replay); None for a local one.
    pub fn score_online(&self, k: usize) -> Option<(i64, bool)> {
        if k == PERSONAL_BEST {
            return self
                .personal
                .as_ref()?
                .0
                .as_ref()
                .map(|e| (e.score.online_id, e.has_replay));
        }
        self.online_rows
            .then(|| Some((self.scores.get(k)?.online_id, *self.score_replays.get(k)?)))
            .flatten()
    }

    /// The hovered row's tooltip (stable's `SongSelection_TooltipScore` / `_TooltipScoreMania`): date, counts, accuracy, mods.
    pub fn score_tooltip(&self) -> Option<String> {
        if self.forum_hov {
            return Some(self.l("SongSelection_WebAccess"));
        }
        let s = self.score(self.score_hov.0?)?;
        let rs = crate::ranking::Score::from_saved(s);
        let mods =
            crate::modselect::format_mods(s.mods, self.selected().map_or(0, |d| d.mode), false);
        let acc = format!("{:.2}", rs.accuracy() * 100.0);
        let date = crate::ranking::date_string(
            (s.timestamp_ticks - 621_355_968_000_000_000).div_euclid(10_000_000),
        );
        let n = |v: i16| (v as u16).to_string();
        Some(if s.mode == 3 {
            self.l("SongSelection_TooltipScoreMania")
                .replace("{0}", &date)
                .replace("{1}", &n(s.geki))
                .replace("{2}", &n(s.n300))
                .replace("{3}", &n(s.katu))
                .replace(
                    "{4}",
                    &((s.n100 as u16 + s.n50 as u16 + s.miss as u16) as u32).to_string(),
                )
                .replace("{5:0.00}", &acc)
                .replace("{6}", &mods)
        } else {
            self.l("SongSelection_TooltipScore")
                .replace("{0}", &date)
                .replace("{1}", &n(s.n300))
                .replace("{2}", &n(s.n100))
                .replace("{3}", &n(s.n50))
                .replace("{4}", &n(s.miss))
                .replace("{5:0.00}", &acc)
                .replace("{6}", &mods)
        })
    }

    /// The leaderboard (stable's `DisplayScorePanel` per score), rows 33 apart from 4 in a list clipped to y 92..359 (see `draw_row`),
    /// its scrollbar, and online the personal best section below it.
    fn draw_scores(&mut self, cv: &mut Canvas, now: f64, alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        let r = cv.h as f32 / 480.0;
        let from = cv.cmds.len();
        let sy = self.score_scroll.pos;
        for k in 0..self.scores.len() {
            let y = 92.0 + 4.0 + 33.0 * k as f32 - sy;
            if y > 359.0 || y + 33.0 < 92.0 {
                continue;
            }
            let t0 = self.row_t0(k);
            if now < t0 {
                continue;
            }
            self.score_bg[k].set(self.score_hov.0 == Some(k), now);
            let hv = self.score_bg[k].at(now);
            let sc = self.scores[k].clone();
            let (user, rank) = self.score_info.get(k).copied().unwrap_or((0, k as i32 + 1));
            let lead = self.scores.get(k + 1).map_or(0, |n| sc.score - n.score);
            let me = crate::bancho::ME
                .read()
                .ok()
                .and_then(|m| m.as_ref().map(|m| m.id));
            let rgb = if self.friends.contains(&user) && self.rank != "Friends" {
                [255.0, 235.0, 115.0]
            } else if user > 0 && Some(user) == me {
                [115.0, 235.0, 255.0]
            } else {
                WHITE
            };
            self.draw_row(
                cv,
                now,
                alpha,
                Some(&sc),
                SCORE_X,
                y,
                t0,
                rank,
                lead,
                hv,
                &sc.player.clone(),
                rgb,
                user,
            );
        }
        // the scrollbar thumb (depth 1.1, over the rows)
        let ba = self.score_bar_alpha(now) * alpha;
        self.score_bar_drawn = None;
        if ba > 0.0 && self.score_scroll.max > 0.0 {
            let (_, th, ty) = self.score_thumb();
            if ba > 0.001 {
                self.score_bar_drawn = Some([-3.0, ty, 6.0, th])
            }
            cv.rect(
                -3.0 * r,
                ty * r,
                3.0 * r,
                (ty + th) * r,
                if self.score_bar_hov {
                    [154.0, 205.0, 50.0]
                } else {
                    WHITE
                },
                ba,
                false,
            );
        }
        crate::keybinds::clip_y(&mut cv.cmds[from..], 92.0 * r, 359.0 * r);
        // the personal best: the old one fading out (500 ms), then the current one
        if let Some((p, start, t)) = self.personal_old.clone() {
            let a = 1.0 - ((now - t) / 500.0).clamp(0.0, 1.0) as f32;
            if a > 0.0 {
                self.draw_personal(cv, now, alpha * a, p.as_ref(), start, false)
            } else {
                self.personal_old = None
            }
        }
        if let Some((p, start)) = self.personal.clone() {
            self.draw_personal(cv, now, alpha, p.as_ref(), start, true)
        }
    }

    /// The personal best section: "Personal Best" 14 pt bold with a shadow, centred at (120, 362), fading in over 600 ms, and the row at
    /// 382 (9th: 400 ms late) naming the place ("#n of total", or "#n name" when that's all the scores), or "No personal record set"
    /// (6 lower, no score, no hover).
    #[allow(clippy::too_many_arguments)]
    fn draw_personal(
        &mut self,
        cv: &mut Canvas,
        now: f64,
        alpha: f32,
        p: Option<&crate::leaderboard::Entry>,
        start: f64,
        current: bool,
    ) {
        let r = cv.h as f32 / 480.0;
        let ha = ((now - start) / 600.0).clamp(0.0, 1.0) as f32 * alpha;
        if let Some(img) = self.text_img_sh(
            Face::Bold,
            &self.l("SongSelection_OnlineRecord"),
            14.0 * cv.h as f32 / 768.0 * 4.0 / 3.0,
            true,
        ) {
            let (iw, ih) = (img.w as f32, img.h as f32);
            if ha > 0.0 {
                cv.cmds.push(Cmd::Sprite {
                    img,
                    cx: (120.0 * r - iw / 2.0).round() + iw / 2.0,
                    cy: (362.0 * r).round() + ih / 2.0,
                    w: iw,
                    h: ih,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: ha,
                    additive: false,
                })
            }
        }
        let t0 = start + 400.0;
        if now < t0 {
            return;
        }
        let hovered = current && p.is_some() && self.score_hov.0 == Some(PERSONAL_BEST);
        if current {
            self.pb_bg.set(hovered, now)
        }
        let total = self.pb_total;
        let (name, rank, user) = match p {
            None => (self.l("SongSelection_NoPersonalRecordSet"), 0, 0),
            Some(e) if total > 0 && total > e.rank => (
                format!(
                    "#{} of {}",
                    crate::bancho::grouped(e.rank as i64),
                    crate::bancho::grouped(total as i64)
                ),
                e.rank,
                e.user_id,
            ),
            Some(e) => (
                format!(
                    "#{} {}",
                    crate::bancho::grouped(e.rank as i64),
                    e.score.player
                ),
                e.rank,
                e.user_id,
            ),
        };
        let hv = self.pb_bg.at(now);
        self.draw_row(
            cv,
            now,
            alpha,
            p.map(|e| &e.score),
            3.0,
            382.0,
            t0,
            rank,
            0,
            hv,
            &name,
            WHITE,
            user,
        );
    }

    /// One leaderboard row with its top at `y` (screen units), `x` its left (the list's 3, the personal best's 3), appearing at `t0`
    /// (stable's `DisplayScorePanel`): it slides 200 in from the left (OutBack, 400 ms) and fades in (200 ms): `menu-button-background`
    /// ×0.55 black α 0.3·120/255 (hovered 0.6, 200 ms) pulsing to (100,100,100) on the beat, the grade (`ranking-<G>-small`, (46, 14.6)),
    /// the name 16 pt at (58, 0) (6 lower without a score), "Score: n (combo x)" 12 pt at (58, 15), mods / accuracy / `lead` 10 pt
    /// right-aligned at 236, a FontAwesome arrow and "<n>h / d / m / s" for scores under 96 hours old at (248 / 258, 15), the user's
    /// avatar (46 px at most, centred at (18, 15.4), not sliding; it loads 500 ms after the row shows, at once for your own, and fades
    /// in over 200) and the rank 18 pt bold centred at (18, 15), shown while hovered (100 ms).
    #[allow(clippy::too_many_arguments)]
    fn draw_row(
        &mut self,
        cv: &mut Canvas,
        now: f64,
        alpha: f32,
        sc: Option<&osm_db::Score>,
        x0: f32,
        y: f32,
        t0: f64,
        rank: i32,
        lead: i32,
        [bg, rank_a, avatar]: [f32; 3],
        name: &str,
        rgb: [f32; 3],
        user: i32,
    ) {
        let r = cv.h as f32 / 480.0;
        let fade = ((now - t0) / 200.0).clamp(0.0, 1.0) as f32 * alpha;
        let x = x0 - 200.0 * (1.0 - out_back(((now - t0) / 400.0) as f32));
        let fin = ((now - t0) / 200.0).clamp(0.0, 1.0) as f32;
        let bg_a = if fin < 1.0 { 0.3 * fin } else { bg } * 120.0 / 255.0 * alpha;
        let (start, period) = self.pulse;
        let u = (now - start - (t0 - self.rows_at)).rem_euclid(period);
        let grey = if now < start + (t0 - self.rows_at) {
            0.0
        } else if u < 150.0 {
            100.0 * ((u / 150.0) as f32).powi(2)
        } else if u < 1050.0 {
            100.0 * (1.0 - crate::skinned::ease_out(((u - 150.0) / 900.0) as f32))
        } else {
            0.0
        };
        let p = self.tex.panel.clone();
        put(cv, &p, x, y + 15.0, (0.0, 0.5), 0.55, [grey; 3], bg_a, r);
        if user > 0 {
            let me = crate::bancho::ME
                .read()
                .ok()
                .and_then(|m| m.as_ref().map(|m| m.id))
                == Some(user);
            let due = self.rows_at + if me { 0.0 } else { 500.0 };
            if now >= due && !self.lb.avatars.contains_key(&user) {
                self.lb.avatars.insert(user, None);
                self.avatar_requests.push(user)
            }
            if let Some(Some(img)) = self.lb.avatars.get(&user).cloned() {
                let at = self.avatar_at.get(&user).copied().unwrap_or(f64::MIN);
                let a = ((now - at.max(due)) / 200.0).clamp(0.0, 1.0) as f32 * alpha;
                let k = 46.0 * 0.625 / img.w.max(img.h).max(1) as f32 * r;
                let (w, h) = (img.w as f32 * k, img.h as f32 * k);
                if a > 0.0 {
                    cv.cmds.push(Cmd::Sprite {
                        img,
                        cx: (x0 + 18.0) * r,
                        cy: (y + 15.4) * r,
                        w,
                        h,
                        ang: 0.0,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint: [avatar; 3],
                        alpha: a,
                        additive: false,
                    })
                }
            }
        }
        let map_mode = self.selected().map_or(0, |d| d.mode);
        if let Some(sc) = sc {
            let rs = crate::ranking::Score::from_saved(sc);
            let names = ["XH", "SH", "X", "S", "A", "B", "C", "D"];
            let g = rs.grade();
            if let Some(gs) = names
                .iter()
                .position(|n| *n == g)
                .and_then(|i| self.tex.ranks.get(&(i as u8)).cloned())
            {
                put(cv, &gs, x + 46.0, y + 14.6, (0.5, 0.5), 1.0, WHITE, fade, r)
            }
            self.text_sh(cv, name, 16.0, false, x + 58.0, y, (0.0, 0.0), rgb, fade);
            let line = self
                .l("SongSelection_ScoreList")
                .replace("{0:#,0}", &crate::bancho::grouped(sc.score as i64))
                .replace(
                    "{1:#,0}",
                    &crate::bancho::grouped(sc.max_combo as u16 as i64),
                );
            self.text_sh(
                cv,
                &line,
                12.0,
                false,
                x + 58.0,
                y + 15.0,
                (0.0, 0.0),
                WHITE,
                fade,
            );
            let right = [
                crate::modselect::format_mods(sc.mods, map_mode, true),
                format!("{:.2}%", rs.accuracy() * 100.0),
                if lead > 0 {
                    format!("+{}", crate::bancho::grouped(lead as i64))
                } else {
                    "-".into()
                },
            ];
            // one 10 pt text of three lines in stable: they're the font's line spacing apart
            let px = 10.0 * cv.h as f32 / 768.0 * 4.0 / 3.0;
            let lh = self
                .fonts
                .get(&Self::face(false, 10.0, cv.h as f32))
                .and_then(|f| f.horizontal_line_metrics(px))
                .map_or(10.1, |m| m.new_line_size / r);
            for (i, t) in right.iter().enumerate() {
                self.text_bordered(
                    cv,
                    t,
                    10.0,
                    false,
                    x + 236.0,
                    y + lh * i as f32,
                    (1.0, 0.0),
                    fade,
                )
            }
            let unix_now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64());
            let hours =
                (unix_now - (sc.timestamp_ticks - 621_355_968_000_000_000) as f64 / 1e7) / 3600.0;
            if hours < 96.0 {
                self.text_in(
                    cv,
                    Face::Awesome,
                    "\u{f01b}",
                    18.0,
                    x + 248.0,
                    y + 15.0,
                    (0.5, 0.5),
                    WHITE,
                    fade,
                );
                let age = if hours > 47.0 {
                    format!("{}d", (hours / 24.0) as i32)
                } else if hours >= 1.0 {
                    format!("{}h", hours as i32)
                } else if hours > 1.0 / 60.0 {
                    format!("{}m", (hours * 60.0) as i32)
                } else {
                    format!("{}s", (hours * 3600.0) as i32)
                };
                self.text_bordered(cv, &age, 10.0, false, x + 258.0, y + 15.0, (0.0, 0.5), fade);
            }
        } else {
            self.text_sh(
                cv,
                name,
                16.0,
                false,
                x + 58.0,
                y + 6.0,
                (0.0, 0.0),
                rgb,
                fade,
            );
        }
        // the rank number, only while hovered (FadeIn / FadeOut 100)
        if rank > 0 {
            self.text_bordered(
                cv,
                &rank.to_string(),
                18.0,
                true,
                x0 + 18.0,
                y + 15.0,
                (0.5, 0.5),
                rank_a * alpha,
            )
        }
    }

    /// Ranking picked (stable's ranking dropdown): a supporter-only one without supporter says so and picks Global instead (a second
    /// "click-short-confirm"); Global while not connected says you need to log in and goes back to Local; otherwise the leaderboard is
    /// asked for again at once.
    fn set_rank(&mut self, now: f64, k: usize, sounds: &mut Vec<&'static str>) {
        self.rank = RANKS[k].0.into();
        if RANKS[k].2 && !self.supporter {
            self.notice = Some(self.l("SongSelection_NeedSupporter"));
            self.rank = "Top".into();
            sounds.push("click-short-confirm");
        }
        if self.rank == "Top" && !self.connected {
            self.notice = Some(self.l("SongSelection_NoNetworkConnection"));
            self.rank = "Local".into();
            return;
        }
        self.refresh_scores(now, true)
    }

    /// Collection `name` deleted (its menu's Delete): the carousel is rebuilt as on a grouping change. The caller
    /// saves `collections`.
    pub fn delete_collection(&mut self, now: f64, name: &str) {
        self.collections.retain(|c| c.0 != name);
        self.reload(now);
    }

    /// The carousel rebuilt as on a grouping change, no group open (stable's `LoadTree` on the current grouping).
    pub fn reload(&mut self, now: f64) {
        self.rebuild(now);
        self.set_open(None, false);
        (self.panels, self.slide) = (HashMap::new(), true);
    }

    /// the option of list `j` under virtual `m` (the later row wins the 0.5 overlap)
    fn drop_option_at(
        &mut self,
        j: usize,
        m: (f32, f32),
        now: f64,
        vw: f32,
        h: f32,
    ) -> Option<usize> {
        let (x0, y0, bw) = self.drop_boxes(vw, h)[j];
        let n = self.drop_items(j).len();
        if m.0 < x0 || m.0 > x0 + bw + 2.0 {
            return None;
        }
        (0..n).rev().find(|&k| {
            self.drop_row(j, k, n, now)
                .is_some_and(|(oy, _)| m.1 >= y0 + oy && m.1 < y0 + oy + 17.0)
        })
    }

    fn close_drop(&mut self, now: f64) {
        if let Some((j, t)) = self.drop.take() {
            self.drop_close = Some((j, now, now - t))
        }
        self.drop_hov = None;
    }

    /// The open Group / Sort list (like the options panel's): rows (width + 2) × 17 under the header, (0,0,0,240),
    /// the dropdown's colour while hovered, 12 pt text padded (12, 3) × H/768 px, bold for the current value, a
    /// black FontAwesome chevron_right (10 pt at (6, 9)); the first row has its top corners rounded, the last its bottom ones.
    fn draw_drop_list(&mut self, cv: &mut Canvas, now: f64, vw: f32) {
        let Some(j) = self.drop.map(|d| d.0).or(self.drop_close.map(|c| c.0)) else {
            return;
        };
        let r = cv.h as f32 / 480.0;
        let (x0, y0, bw) = self.drop_boxes(vw, cv.h as f32)[j];
        let items = self.drop_items(j);
        let col = [GROUP_BLUE, SORT_GREEN, [187.0, 17.0, 119.0]][j];
        let cur = [&self.group, &self.sort, &self.rank][j].clone();
        let hov = if self.drop.is_some() {
            self.drop_hov
        } else {
            None
        };
        let (n, pad) = (items.len(), (12.0 * 480.0 / 768.0, 3.0 * 480.0 / 768.0));
        for (k, (val, key)) in items.iter().enumerate() {
            let Some((oy, fa)) = self.drop_row(j, k, n, now) else {
                continue;
            };
            let ry = y0 + oy;
            let (bg, ba) = if self.drop_off(j, k) {
                ([30.0; 3], 1.0)
            } else if hov == Some(k) {
                (col, 1.0)
            } else {
                ([0.0; 3], 240.0 / 255.0)
            };
            let (top, bottom) = (
                if k == 0 { crate::options::RAD } else { 0.0 },
                if k + 1 == n { crate::options::RAD } else { 0.0 },
            );
            crate::options::rrect(
                cv,
                x0,
                ry,
                x0 + bw + 2.0,
                ry + 17.0,
                [top, top, bottom, bottom],
                bg.map(|c| c as u8),
                ba * fa,
                r,
            );
            let text = self.l(key);
            // (one point under the header's text: 12, ranking 13)
            let size = if j == 2 { 13.0 } else { 12.0 };
            self.text_in_sh(
                cv,
                Self::face(*val == cur, size, cv.h as f32),
                &text,
                size,
                x0 + pad.0,
                ry + pad.1,
                (0.0, 0.0),
                WHITE,
                fa,
                true,
            );
            self.text_in(
                cv,
                Face::Awesome,
                "\u{f054}",
                10.0,
                x0 + 6.0,
                ry + 9.0,
                (0.5, 0.5),
                [0.0; 3],
                fa,
            );
        }
    }

    /// The mods text: ModManager's long mod names, size 30 at (60, 397), white α128 (drawn at 64), border effect 2,
    /// depth 0.3 (under the bars). osmium's add-on mods that are on follow them, by name.
    fn draw_mods(&mut self, cv: &mut Canvas) {
        let addon: Vec<String> = if crate::extras::addons::supported() {
            crate::extras::addons::mods()
                .into_iter()
                .filter(|m| m.on)
                .map(|m| m.name)
                .collect()
        } else {
            vec![]
        };
        let s = std::iter::once(crate::modselect::mod_string(self.mods))
            .chain(addon)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(",");
        if self
            .mods_img
            .as_ref()
            .is_none_or(|m| m.0 != s || m.1 != cv.h)
        {
            let px = 30.0 * cv.h as f32 / 768.0 * 4.0 / 3.0;
            let img = if s.is_empty() {
                None
            } else {
                self.fonts
                    .get(&Face::Light)
                    .and_then(|f| text_image(f, &s, px))
                    .map(|i| Arc::new(crate::notice::bordered(&i, 30.0 * cv.h as f32 / 768.0)))
            };
            self.mods_img = Some((s, cv.h, img));
        }
        let Some(Some(img)) = self.mods_img.as_ref().map(|m| m.2.clone()) else {
            return;
        };
        let r = cv.h as f32 / 480.0;
        let (iw, ih) = (img.w as f32, img.h as f32);
        cv.cmds.push(Cmd::Sprite {
            img,
            cx: (60.0 * r).round() + iw / 2.0,
            cy: (397.0 * r).round() + ih / 2.0,
            w: iw,
            h: ih,
            ang: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            tint: [1.0; 3],
            alpha: 64.0 / 255.0,
            additive: false,
        });
    }

    /// Top-left beatmap info and the ranked-status icon (12,12). Mods:
    /// DT / HT scale the BPM ×1.5 / ×0.75 and the length ÷ the same and colour that line (246,154,161) / LightBlue; EZ / HR adjust CS
    /// (ratio 1.3) and AR / OD / HP (1.4), colour the last line the same way, and DT / HT mark AR, OD and HP with ▴ / ▾. The star rating is
    /// osu!.db's for the map's difficulty mods.
    /// (A combination osu!.db has no rating for shows none until the background rating has it.)
    /// On every beatmap change the lines fade in staggered: title [0, 400], creator [100, 500], length/BPM [200, 600],
    /// object counts [200, 700], difficulty line(s) [300, 800] ms after `lb_at`.
    fn draw_info(&mut self, cv: &mut Canvas, now: f64) {
        use crate::modselect::{DT, EZ, HR, HT};
        let fade = |a: f64, b: f64| ((now - self.lb_at - a) / (b - a)).clamp(0.0, 1.0) as f32;
        let mods = self.mods;
        let rate = osm_beatmap::score::rate(mods);
        let pink = [246.0, 154.0, 161.0];
        let blue = [173.0, 216.0, 230.0];
        let speed_col = if mods & DT != 0 {
            pink
        } else if mods & HT != 0 {
            blue
        } else {
            WHITE
        };
        let diff_col = if mods & HR != 0 {
            pink
        } else if mods & EZ != 0 {
            blue
        } else {
            WHITE
        };
        let r = cv.h as f32 / 480.0;
        // while rolling the text isn't updated (returns): the map from before the roll
        let shown = self
            .roll
            .as_ref()
            .map(|r| r.info)
            .and_then(|(s, d)| self.sets.get(s)?.get(d));
        let Some(d) = shown.or(self.selected()) else {
            return self.text(
                cv,
                "No beatmaps available!",
                18.0,
                false,
                21.0,
                -3.0,
                (0.0, 0.0),
                WHITE,
                1.0,
            );
        };
        let head = d.display_title_full(self.unicode);
        // (no creator: no line)
        let by = if d.creator.is_empty() {
            String::new()
        } else {
            self.l("SongSelection_BeatmapInfoCreator")
                .replace("{0}", &d.creator)
        };
        let len = d.length_ms / rate;
        let (min, sec) = ((len / 60000.0) as i64, ((len % 60000.0) / 1000.0) as i64);
        let bpm = bpm_text(d, rate);
        let l3 = self
            .l("SongSelection_BeatmapInfo")
            .replace("{0:00}", &format!("{min:02}"))
            .replace("{1:00}", &format!("{sec:02}"))
            .replace("{2:0}", &bpm)
            .replace("{3}", &(d.circles + d.sliders + d.spinners).to_string());
        let l4 = self
            .l("SongSelection_BeatmapInfo2")
            .replace("{0}", &d.circles.to_string())
            .replace("{1}", &d.sliders.to_string())
            .replace("{2}", &d.spinners.to_string());
        let l5 = info_text(d, mods);
        let sign = |v: i32| if v > 0 { "+" } else { "" };
        let l6 = (d.offsets != (0, 0)).then(|| {
            self.l("SongSelection_CustomOffset")
                .replace("{0}", sign(d.offsets.0))
                .replace("{1}", &d.offsets.0.to_string())
                .replace("{2}", sign(d.offsets.1))
                .replace("{3}", &d.offsets.1.to_string())
        });
        let (tex, alpha, scale, ang) = self.top_icon.at(now);
        if let Some(sp) = self.tex.status[tex].clone().filter(|_| alpha > 0.0) {
            let n = cv.cmds.len();
            put(cv, &sp, 12.0, 12.0, (0.5, 0.5), scale, WHITE, alpha, r);
            if let Some(Cmd::Sprite { ang: a, .. }) = cv.cmds.get_mut(n) {
                *a = ang
            }
        }
        let a = [
            fade(0.0, 400.0),
            fade(100.0, 500.0),
            fade(200.0, 600.0),
            fade(200.0, 700.0),
            fade(300.0, 800.0),
        ];
        self.text(cv, &head, 18.0, false, 21.0, -3.0, (0.0, 0.0), WHITE, a[0]);
        self.text(cv, &by, 12.0, false, 23.0, 12.0, (0.0, 0.0), WHITE, a[1]);
        self.text(cv, &l3, 12.0, true, 1.0, 24.0, (0.0, 0.0), speed_col, a[2]);
        self.text(cv, &l4, 12.0, false, 1.0, 36.0, (0.0, 0.0), WHITE, a[3]);
        self.text(cv, &l5, 8.0, false, 1.0, 48.0, (0.0, 0.0), diff_col, a[4]);
        // with an offset of your own or an online one, the info's second line under it (white)
        if let Some(l6) = l6 {
            self.text(cv, &l6, 8.0, false, 1.0, 56.0, (0.0, 0.0), WHITE, a[4])
        }
    }
}

/// A set's background for a thumbnail made from it (osmium's beatmap source, `source_thumbs`): its first-uploaded difficulty's (the
/// lowest beatmap id), the one the website's thumbnail is made from.
fn set_bg(set: &[Diff]) -> Option<PathBuf> {
    set.iter()
        .filter(|d| d.ids[0] > 0)
        .min_by_key(|d| d.ids[0])
        .and_then(|d| d.bg.clone())
}

/// A map's background `p` in its folder `dir`, decoded.
pub fn load_background(dir: Option<&Path>, p: &Path) -> Option<Arc<Image>> {
    // the name as the map wrote it may differ in case from the file (maps are made on Windows)
    let p = dir
        .and_then(|d| crate::storyboard::find_ci(d, p.strip_prefix(d).ok()?.to_str()?))
        .unwrap_or_else(|| p.to_path_buf());
    decode_file(&p)
}

pub(crate) fn decode_file(p: &Path) -> Option<Arc<Image>> {
    let b = std::fs::read(p).ok()?;
    osm_assets::decode_png(&b)
        .or_else(|| osm_assets::decode_jpeg(&b))
        .map(Arc::new)
}

/// The forum button's drawn rect (virtual top-left, size) at `scale`: stable crops `rank-forum` to its first 25 × 25 units
/// (`DrawWidth` / `DrawHeight`, 1x texels) but keeps the Centre origin of the whole texture, so a bigger skin image shows only
/// its top-left corner, up and left of (214, 81). The default image is 25 × 25 (no crop).
fn forum_rect(f: &Sp, scale: f32) -> ([f32; 2], [f32; 2]) {
    let (w, h) = (
        f.img.w as f32 / f.scale as f32,
        f.img.h as f32 / f.scale as f32,
    );
    let k = 0.625 * scale;
    (
        [214.0 - w / 2.0 * k, 81.0 - h / 2.0 * k],
        [w.min(25.0) * k, h.min(25.0) * k],
    )
}

#[test]
fn forum_button_is_cropped_to_25_units() {
    let sp = |w, h, scale| Sp {
        img: Arc::new(Image {
            w,
            h,
            rgba: vec![0; (w * h * 4) as usize],
        }),
        scale,
    };
    // default @2x: whole, centred
    assert_eq!(
        forum_rect(&sp(50, 50, 2), 1.0),
        ([214.0 - 7.8125, 81.0 - 7.8125], [15.625, 15.625])
    );
    // a 100 × 60 skin image: the top-left 25 × 25, the origin still at the whole image's centre
    assert_eq!(
        forum_rect(&sp(100, 60, 1), 1.0),
        ([214.0 - 31.25, 81.0 - 18.75], [15.625, 15.625])
    );
}

/// What `carousel_window` needs of a frame: the hovered row, rows shifted 50 left (difficulties of the open set, group headers),
/// the panels' base x (`vw − 340`), scroll and its projected rest, 60 fps frames passed, a window reset, entering song select.
struct CarouselFrame {
    hover: Option<usize>,
    switch: Option<usize>,
    wide: Vec<bool>,
    base: f32,
    scroll: f32,
    rest: f32,
    frames: f32,
    reset: bool,
    entering: bool,
}

/// Moves the panels like stable's carousel and returns its update window [b, e) of row indices. Only rows in the window move:
/// the window (the rows whose panel is `live`, or all after a reset) first grows by rows whose target comes on screen
/// (y −20..640 at the projected scroll), each placed at its neighbour's position plus the row difference, x at most 200 right
/// of its own offset (so it joins the neighbour, then eases); then every row in it eases (x 0.95^frames to its curve x,
/// y 0.875^frames) and one now off-screen with an off-screen target ends the window, its side snapped to their targets.
/// Over every item (`keys`, target `ys`, `shown`): hidden ones are skipped but join the window and get its placings and snaps.
fn carousel_window(
    panels: &mut HashMap<(usize, usize), Panel>,
    keys: &[(usize, usize)],
    ys: &[f64],
    shown: &[bool],
    win: (usize, usize),
    f: &CarouselFrame,
) -> (usize, usize) {
    let n = keys.len();
    // the hover index, moved to the newly hovered panel once it is placed (`switch`)
    let hov = std::cell::Cell::new(f.hover);
    let ty = |i: usize| {
        ys[i] as f32
            + match hov.get() {
                Some(h) if h < i => 10.0,
                Some(h) if h > i => -10.0,
                _ => 0.0,
            }
    };
    let off = |i: usize| {
        -(if f.wide[i] { 50.0 } else { 0.0 }) - if hov.get() == Some(i) { 45.0 } else { 0.0 }
    };
    // the x curve reads the panel's current y (screen y with the projected scroll, as stable adds it)
    let tx = |i: usize, y: f32| {
        f.base + off(i) + (((y - f.scroll + f.rest) / 480.0 - 0.5).abs() * 75.0).min(200.0)
    };
    let (mut b, mut e) = if f.reset {
        (0, n)
    } else {
        (win.0.min(n), win.1.min(n))
    };
    b = b.min(e);
    // new panels: entering song select they start 500 right on the screen's centre line, else on their targets
    for i in b..e {
        let p = panels.get_mut(&keys[i]).unwrap();
        if p.x.is_nan() {
            if p.y.is_nan() {
                p.y = ty(i)
            }
            if f.entering {
                p.x = tx(i, p.y) + 500.0;
                p.y = 240.0 + f.scroll
            } else {
                p.y = ty(i);
                p.x = tx(i, p.y)
            }
        }
    }
    let oy = -f.scroll - f.rest;
    // an entering shown panel: its neighbour's position plus the row difference (none yet: 200 right, at the top); a hidden one takes
    // the running position as it is
    let place = |panels: &mut HashMap<(usize, usize), Panel>,
                 i: usize,
                 from: &mut Option<usize>,
                 at: &mut (f32, f32)| {
        if shown[i] {
            match *from {
                Some(m) => {
                    at.1 += (ys[i] - ys[m]) as f32;
                    at.0 = (at.0 - off(m) + off(i)).min(off(i) + f.base + 200.0)
                }
                None => {
                    let y = panels[&keys[i]].y;
                    *at = (tx(i, if y.is_nan() { 0.0 } else { y }) + 200.0, -oy)
                }
            }
            *from = Some(i);
        }
        let p = panels.get_mut(&keys[i]).unwrap();
        (p.x, p.y) = *at;
    };
    // stable's default spot (500 right, mid-height) until a shown panel anchors it
    let start = |panels: &HashMap<(usize, usize), Panel>, from: Option<usize>| {
        from.map_or((f.base + 500.0, 240.0), |i| {
            (panels[&keys[i]].x, panels[&keys[i]].y)
        })
    };
    let mut from = (b..e).find(|&i| shown[i]);
    let mut at = start(panels, from);
    while b > 0 && ty(b - 1) + oy >= -20.0 {
        b -= 1;
        place(panels, b, &mut from, &mut at)
    }
    let mut from = (b..e).rev().find(|&i| shown[i]);
    let mut at = start(panels, from);
    while e < n && ty(e) + oy <= 640.0 {
        e += 1;
        place(panels, e - 1, &mut from, &mut at)
    }
    let snap = |panels: &mut HashMap<(usize, usize), Panel>, j: usize| {
        let p = panels.get_mut(&keys[j]).unwrap();
        p.x = tx(j, p.y);
        p.y = ty(j);
        p.to = (p.x, p.y)
    };
    let mut i = b;
    while i < e {
        if !shown[i] {
            i += 1;
            continue;
        }
        let (x, y) = {
            let p = &panels[&keys[i]];
            (tx(i, p.y), ty(i))
        };
        let p = panels.get_mut(&keys[i]).unwrap();
        p.to = (x, y);
        p.x = x - (x - p.x) * 0.95f32.powf(f.frames);
        p.y = y - (y - p.y) * 0.875f32.powf(f.frames);
        // visibility uses the scroll without its projection
        let (above, below) = (p.y - f.scroll < -20.0, p.y - f.scroll > 640.0);
        if below && y - f.scroll > 640.0 {
            for j in (i..e).rev() {
                snap(panels, j)
            }
            e = i;
            break;
        }
        if above && y - f.scroll < -20.0 {
            for j in b..=i {
                snap(panels, j)
            }
            b = i + 1
        }
        if f.switch == Some(i) {
            hov.set(Some(i))
        }
        i += 1;
    }
    (b, e)
}

#[test]
fn carousel_window_joins_entering_panels_to_their_neighbour() {
    let n = 30;
    let keys: Vec<(usize, usize)> = (0..n).map(|i| (i, 0)).collect();
    let ys: Vec<f64> = (0..n).map(|i| 200.0 + 48.0 * i as f64).collect();
    let f = |reset| CarouselFrame {
        hover: None,
        switch: None,
        wide: vec![false; n],
        base: 500.0,
        scroll: 0.0,
        rest: 0.0,
        frames: 1.0,
        reset,
        entering: false,
    };
    let mut panels: HashMap<(usize, usize), Panel> = keys
        .iter()
        .map(|&k| (k, Panel::at(f32::NAN, 0.0)))
        .collect();
    let shown = vec![true; n];
    // a reset starts on the whole list: rows past y 640 snap to their targets and leave the window
    let (b, e) = carousel_window(&mut panels, &keys, &ys, &shown, (0, 0), &f(true));
    assert_eq!(b, 0);
    assert_eq!(e, 10); // row 9 at 632 is the last on screen, row 10 (680) ends the window
                       // row 10 has a stale position; scrolling 100 down brings its target on screen: it joins row 9 (one row below it), not its old spot
    panels.get_mut(&(10, 0)).unwrap().y = 5000.0;
    let row9 = panels[&(9, 0)];
    let g = CarouselFrame {
        scroll: 100.0,
        frames: 0.0,
        ..f(false)
    };
    let (_, e) = carousel_window(&mut panels, &keys, &ys, &shown, (b, e), &g);
    assert_eq!(e, 12);
    let p = panels[&(10, 0)];
    assert_eq!((p.x, p.y), (row9.x, row9.y + 48.0));
    // hidden items join the window too: one past the screen is snapped to its slot (the shown one before it), one on screen keeps its spot
    let mut shown = vec![true; n];
    (shown[3], shown[20]) = (false, false);
    let ys: Vec<f64> = (0..n)
        .map(|i| 200.0 + 48.0 * (i - usize::from(i > 3) - usize::from(i > 20)) as f64)
        .collect();
    let mut panels: HashMap<(usize, usize), Panel> = keys
        .iter()
        .map(|&k| (k, Panel::at(1000.0, 3000.0)))
        .collect();
    carousel_window(&mut panels, &keys, &ys, &shown, (0, 0), &f(true));
    assert_eq!(
        (panels[&(3, 0)].y, panels[&(20, 0)].y),
        (3000.0, ys[20] as f32)
    );
}

/// `slide` sides: every command up / down, whatever its centre.
const UP: f32 = f32::INFINITY;
const DOWN: f32 = f32::NEG_INFINITY;
/// (a group `slide` leaves where it is)
const STAY: f32 = f32::NAN;

/// Moves draw commands centred above `mid` up by `d` px, the others down.
fn slide(cmds: &mut [Cmd], d: f32, mid: f32) {
    if mid.is_nan() {
        return;
    }
    for c in cmds {
        match c {
            Cmd::Sprite { cy, .. } => *cy += if *cy > mid { d } else { -d },
            Cmd::Tris { pts, .. } if !pts.is_empty() => {
                let dy = if pts.iter().map(|p| p.1).sum::<f32>() / pts.len() as f32 > mid {
                    d
                } else {
                    -d
                };
                pts.iter_mut().for_each(|p| p.1 += dy);
            }
            _ => {}
        }
    }
}

fn col_at(c: &([f32; 3], [f32; 3], f64, f64), now: f64) -> [f32; 3] {
    let f = if c.3 <= 0.0 {
        1.0
    } else {
        ((now - c.2) / c.3).clamp(0.0, 1.0) as f32
    };
    lerp_c(c.0, c.1, f)
}
fn lerp_c(a: [f32; 3], b: [f32; 3], f: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * f)
}

/// Stable's `IsWidescreen`: the side margin a 4:3 area leaves, `(int)((w − h·4/3) / 2)`, is above 0.
fn is_widescreen(w: usize, h: usize) -> bool {
    ((w as f32 - h as f32 * 4.0 / 3.0) / 2.0) as i32 > 0
}

#[test]
fn widescreen_needs_a_whole_pixel_of_margin() {
    assert!(
        !is_widescreen(1025, 768)
            && is_widescreen(1026, 768)
            && is_widescreen(1366, 768)
            && !is_widescreen(1024, 768)
    );
}

/// Texture `sp` at virtual (x, y) with origin (ax, ay) of its size, `scale` × its 0.625-per-texel size.
#[allow(clippy::too_many_arguments)]
pub(crate) fn put(
    cv: &mut Canvas,
    sp: &Sp,
    x: f32,
    y: f32,
    (ax, ay): (f32, f32),
    scale: f32,
    rgb: [f32; 3],
    alpha: f32,
    r: f32,
) {
    if alpha <= 0.0 {
        return;
    }
    let k = 0.625 * scale / sp.scale as f32 * r;
    let (tw, th) = crate::skinned::drawn_texels(sp);
    let (w, h) = (tw as f32 * k, th as f32 * k);
    cv.cmds.push(Cmd::Sprite {
        img: sp.img.clone(),
        cx: x * r - w * ax + w / 2.0,
        cy: y * r - h * ay + h / 2.0,
        w,
        h,
        ang: 0.0,
        uv: [
            0.0,
            0.0,
            tw as f32 / sp.img.w as f32,
            th as f32 / sp.img.h as f32,
        ],
        tint: rgb.map(|v| v / 255.0),
        alpha,
        additive: false,
    });
}

/// `put` blended additively (pSprite: the sprite manager switches to blend mode 2).
#[allow(clippy::too_many_arguments)]
fn put_add(
    cv: &mut Canvas,
    sp: &Sp,
    x: f32,
    y: f32,
    anchor: (f32, f32),
    scale: f32,
    rgb: [f32; 3],
    alpha: f32,
    r: f32,
) {
    let n = cv.cmds.len();
    put(cv, sp, x, y, anchor, scale, rgb, alpha, r);
    if let Some(Cmd::Sprite { additive, .. }) = cv.cmds.get_mut(n) {
        *additive = true
    }
}

/// Difficulty stars: 10 background stars (white α30, additive, scale 0.35·0.6, FadeIn 600 from 0) and 10 foreground ones
/// (full alpha at once, scale 0.6 · max(0.5, min(1, stars − j) + 0.04·j) · 0.6, 0 past the rating) popping in from 0 with OutBack
/// over 500 ms, star j starting (j + 1)·80 + 50 ms after the extras appeared; spaced by the star's width × 0.6, centred on y + 18.
#[allow(clippy::too_many_arguments)]
/// A map's BPM as `Beatmap.RangeToString` shows it at `rate`: "min-max (common)", one number when constant.
pub(crate) fn bpm_text(d: &Diff, rate: f64) -> String {
    let b = |v: f64| (v * rate).round();
    if d.bpm.0 == d.bpm.1 {
        format!("{}", b(d.bpm.0))
    } else {
        format!("{}-{} ({})", b(d.bpm.0), b(d.bpm.1), b(d.bpm.2))
    }
}

/// `Beatmap.InfoText`'s first line with `mods`: "CS:{} AR:{} OD:{} HP:{} Star Rating: {}★" (mania "Keys:{}", taiko no CS / AR; "▴" / "▾" after
/// the values under DT / HT).
pub(crate) fn info_text(d: &Diff, mods: i32) -> String {
    use crate::modselect::{DT, HT};
    let arrow = if mods & DT != 0 {
        "▴"
    } else if mods & HT != 0 {
        "▾"
    } else {
        ""
    };
    let adj = |v: f64, ratio: f64| osm_beatmap::difficulty::adjust(v, ratio, mods);
    let f = |v: f64| {
        let s = format!("{:.2}", (v * 100.0).round() / 100.0);
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    let mut l5 = if d.app_mode == 3 {
        format!("Keys:{} ", d.mania_keys_with(mods))
    } else if d.app_mode == 1 {
        String::new()
    } else {
        format!("CS:{} AR:{}{arrow} ", f(adj(d.cs, 1.3)), f(adj(d.ar, 1.4)))
    };
    l5 += &format!(
        "OD:{}{arrow} HP:{}{arrow} ",
        f(adj(d.od, 1.4)),
        f(adj(d.hp, 1.4))
    );
    // the rating (its absolute value, 0 without one: always shown) floored to 2 decimals (stable's FloorToDecimalPlaces), then "0.##"
    // (osmium's custom speeds: rated at that speed)
    let s = crate::extras::speed_stars::get(d, mods).unwrap_or_else(|| mod_stars(d, mods));
    l5 + &format!("Star Rating: {}★", f((s * 100.0).floor() / 100.0))
}

pub(crate) fn draw_stars(
    cv: &mut Canvas,
    star: &Sp,
    x0: f32,
    y: f32,
    stars: f64,
    age: f64,
    rgb: [f32; 3],
    fade: f32,
    r: f32,
) {
    let sw = star.img.w as f32 / star.scale as f32 * 0.625 * 0.6;
    let num = stars.min(10.0);
    for j in 0..10 {
        let x = x0 + (j as f32 + 0.5) * sw;
        put_add(
            cv,
            star,
            x,
            y,
            (0.5, 0.5),
            0.35 * 0.6,
            WHITE,
            30.0 / 255.0 * fade * (age / 600.0).clamp(0.0, 1.0) as f32,
            r,
        );
        let rem = num - j as f64;
        if rem <= 0.0 {
            continue;
        }
        let target = 0.6 * ((rem.min(1.0) + j as f64 * 0.04) as f32).max(0.5);
        let t0 = (j + 1) as f64 * 80.0 + 50.0;
        let s = target * out_back(((age - t0) / 500.0) as f32);
        put(cv, star, x, y, (0.5, 0.5), s * 0.6, rgb, fade, r);
    }
}
/// One line of GUI text (no shadow), GDI+ layout: see `gdi_text`.
pub(crate) fn text_image(font: &fontdue::Font, s: &str, px: f32) -> Option<Image> {
    gdi_text(font, s, px, false)
}

/// Width of `s` as `gdi_text` lays it out, without the em/6 side padding.
pub(crate) fn gdi_width(font: &fontdue::Font, s: &str, px: f32) -> f32 {
    width(script_font(s).unwrap_or(font), s, px)
}
pub(crate) fn width(font: &fontdue::Font, s: &str, px: f32) -> f32 {
    s.chars()
        .filter(|&c| !invisible(c))
        .map(|c| glyph_font(font, c).metrics(c, px).advance_width * GDI_ADVANCE)
        .sum()
}

/// UI language (set by `Options`): picks the font for CJK ideographs like stable.
pub(crate) static LANGUAGE: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

/// Stable's font switch for non-Latin text (it applies to the Aller faces, i.e. all GUI text):
/// the first kana → Meiryo, Hangul → Malgun Gothic, Cyrillic → Tahoma; else any CJK ideograph → Microsoft Yahei / JhengHei / Meiryo /
/// Malgun Gothic for zh-CHS / zh-CHT / ja / ko, Segoe UI otherwise. Those are Windows fonts, so fontconfig picks the closest installed one
/// that has the character. shortcut: always the regular weight (stable keeps bold), add `:weight=bold` if bold CJK labels matter.
fn script_font(s: &str) -> Option<&'static fontdue::Font> {
    let c = |c: char, r: &[(char, char)]| r.iter().any(|&(a, b)| (a..=b).contains(&c));
    let (mut han, mut q) = (None, None);
    for ch in s.chars() {
        // ranges as in stable's helpers (UTF-16 code units, so nothing past U+FFFF)
        if c(ch, &[('\u{3040}', '\u{309f}'), ('\u{30a0}', '\u{30ff}')]) {
            q = Some(("Meiryo:lang=ja", ch));
            break;
        }
        if c(
            ch,
            &[
                ('\u{ac00}', '\u{d7af}'),
                ('\u{1100}', '\u{11ff}'),
                ('\u{3130}', '\u{318f}'),
                ('\u{3200}', '\u{32ff}'),
                ('\u{a960}', '\u{a97f}'),
                ('\u{d7b0}', '\u{d7ff}'),
            ],
        ) {
            q = Some(("Malgun Gothic:lang=ko", ch));
            break;
        }
        if c(
            ch,
            &[
                ('\u{400}', '\u{4ff}'),
                ('\u{500}', '\u{52f}'),
                ('\u{2de0}', '\u{2dff}'),
                ('\u{a640}', '\u{a69f}'),
            ],
        ) {
            q = Some(("Tahoma", ch));
            break;
        }
        if han.is_none()
            && c(
                ch,
                &[
                    ('\u{4e00}', '\u{9fff}'),
                    ('\u{3400}', '\u{4dff}'),
                    ('\u{f900}', '\u{faff}'),
                ],
            )
        {
            han = Some(ch)
        }
    }
    let (family, ch) = q.or_else(|| {
        han.map(|ch| {
            (
                match LANGUAGE.read().unwrap().as_str() {
                    "zh-CHS" => "Microsoft Yahei:lang=zh-cn",
                    "zh-CHT" => "Microsoft JhengHei:lang=zh-tw",
                    "ja" => "Meiryo:lang=ja",
                    "ko" => "Malgun Gothic:lang=ko",
                    _ => "Segoe UI",
                },
                ch,
            )
        })
    })?;
    system_font(family, ch)
}

/// `font`, or for a character it lacks an installed font that has it (GDI+ falls back to other fonts on its own).
fn glyph_font(font: &fontdue::Font, ch: char) -> &fontdue::Font {
    if font.lookup_glyph_index(ch) != 0 || ch.is_control() {
        return font;
    }
    static MISSING: std::sync::Mutex<Option<HashMap<char, Option<&'static fontdue::Font>>>> =
        std::sync::Mutex::new(None);
    // (not locked during the lookup: a background warm-up finding other characters' fonts mustn't hold up a cached one)
    let cached = MISSING
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .get(&ch)
        .copied();
    let f = cached.unwrap_or_else(|| {
        let f = system_font("sans-serif", ch);
        MISSING
            .lock()
            .unwrap()
            .get_or_insert_with(HashMap::new)
            .insert(ch, f);
        f
    });
    f.unwrap_or(font)
}

/// The font file (font `index` of a collection) has the table `tag`.
fn has_table(b: &[u8], index: u32, tag: &[u8; 4]) -> bool {
    let u32_at = |o: usize| {
        b.get(o..o + 4)
            .map(|x| u32::from_be_bytes(x.try_into().unwrap()) as usize)
    };
    let font = if b.starts_with(b"ttcf") {
        u32_at(12 + 4 * index as usize)
    } else {
        Some(0)
    };
    let Some(font) = font else { return false };
    let tables = b
        .get(font + 4..font + 6)
        .map_or(0, |x| u16::from_be_bytes([x[0], x[1]]) as usize);
    (0..tables).any(|t| b.get(font + 12 + 16 * t..font + 16 + 16 * t) == Some(&tag[..]))
}

/// The first installed font in fontconfig's order for `family` (`fc-match -a`, untrimmed) that can draw `ch`: the font a `charset=ch`
/// query picks, bar rare ties (fontdue has no CFF2, so e.g. the Noto CJK variable fonts are skipped). One fontconfig call per family lists
/// every font with its coverage, so a new character costs no process spawn (~15 ms each); font files load once, when first picked.
pub(crate) fn system_font(family: &str, ch: char) -> Option<&'static fontdue::Font> {
    type List = Arc<Vec<(String, Vec<(u32, u32)>)>>;
    struct Cache {
        /// per family: fontconfig's order of (file, index, covered ranges)
        lists: HashMap<String, List>,
        files: HashMap<String, Option<&'static fontdue::Font>>,
        found: HashMap<(String, char), Option<&'static fontdue::Font>>,
    }
    // locked only to read and fill the maps, never during fontconfig or a font file read: a background warm-up loading one font
    // mustn't hold up a draw that needs another (two threads after the same thing may both do the work; the first result is kept)
    static CACHE: std::sync::Mutex<Option<Cache>> = std::sync::Mutex::new(None);
    fn with<T>(f: impl FnOnce(&mut Cache) -> T) -> T {
        f(CACHE.lock().unwrap().get_or_insert_with(|| Cache {
            lists: HashMap::new(),
            files: HashMap::new(),
            found: HashMap::new(),
        }))
    }
    let key = (family.to_string(), ch);
    let (found, list) = with(|c| (c.found.get(&key).copied(), c.lists.get(family).cloned()));
    if let Some(f) = found {
        return f;
    }
    let list = list.unwrap_or_else(|| {
        #[cfg(test)]
        SLOW_LOOKUPS.with(|n| n.set(n.get() + 1));
        let out = std::process::Command::new("fc-match")
            .args(["-a", "-f", "%{file}|%{index}|%{charset}\n", family])
            .output()
            .ok()
            .filter(|o| o.status.success());
        let text = out
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        let list: List = Arc::new(
            text.lines()
                .filter_map(|l| {
                    let (file, set) = l.rsplit_once('|')?;
                    let hex = |s: &str| u32::from_str_radix(s, 16).ok();
                    let ranges = set
                        .split_whitespace()
                        .filter_map(|r| match r.split_once('-') {
                            Some((a, b)) => Some((hex(a)?, hex(b)?)),
                            None => hex(r).map(|v| (v, v)),
                        })
                        .collect();
                    Some((file.to_string(), ranges))
                })
                .collect(),
        );
        with(|c| c.lists.entry(family.to_string()).or_insert(list).clone())
    });
    let load = |file: &str| {
        file.split_once('|').and_then(|(path, i)| {
            #[cfg(test)]
            SLOW_LOOKUPS.with(|n| n.set(n.get() + 1));
            // fontconfig puts the named instance of a variable font in the high 16 bits
            let index = i.parse::<u32>().ok()? & 0xffff;
            // CFF2 (variable CFF) outlines come out of fontdue with contours left open: glyphs drawn as solid blocks. The table
            // directory is in the first few KB: check it there, not after reading a 30-60 MB CJK variable font
            let mut head = vec![];
            std::io::Read::read_to_end(
                &mut std::io::Read::take(std::fs::File::open(path).ok()?, 64 << 10),
                &mut head,
            )
            .ok()?;
            if has_table(&head, index, b"CFF2") {
                return None;
            }
            let bytes = std::fs::read(path).ok()?;
            if has_table(&bytes, index, b"CFF2") {
                return None;
            }
            fontdue::Font::from_bytes(
                bytes,
                fontdue::FontSettings {
                    collection_index: index,
                    ..Default::default()
                },
            )
            .ok()
        })
    };
    let f = list
        .iter()
        .filter(|(_, r)| r.iter().any(|&(a, b)| (a..=b).contains(&(ch as u32))))
        .find_map(|(file, _)| {
            let f = match with(|c| c.files.get(file).copied()) {
                Some(f) => f,
                None => {
                    let loaded = load(file);
                    with(|c| {
                        *c.files
                            .entry(file.clone())
                            .or_insert_with(|| loaded.map(|f| &*Box::leak(Box::new(f))))
                    })
                }
            };
            // blanks (spaces, zero-width and format characters) have no ink anywhere: requiring it loaded every font claiming them (seconds)
            f.filter(|f| {
                f.lookup_glyph_index(ch) != 0 && (blank(ch) || f.metrics(ch, 32.0).width > 0)
            })
        });
    with(|c| *c.found.entry(key).or_insert(f))
}

// fontconfig queries and font file loads made by this thread (what makes a first draw slow)
#[cfg(test)]
thread_local! { static SLOW_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

/// Characters drawn without ink: whitespace and the invisible ones.
fn blank(ch: char) -> bool {
    ch.is_whitespace() || invisible(ch)
}

/// Zero-width and format characters (zero-width space / joiners, direction marks, variation selectors, soft hyphen): GDI+ draws nothing
/// for them, with no advance.
fn invisible(ch: char) -> bool {
    matches!(ch, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fe00}'..='\u{fe0f}')
}

/// Finds and loads the fallback fonts `texts` need (fontconfig queries + font files, ~0.5 s for the language list's scripts) on a
/// background thread, so the first draw of those texts doesn't stall a frame; the results stay cached for the whole run. Every fallback
/// family's font list (~40 ms each) is fetched first, so a script none of `texts` uses doesn't stall its first draw either.
pub(crate) fn warm_fallback_fonts(
    font: fontdue::Font,
    texts: Vec<String>,
) -> std::thread::JoinHandle<()> {
    // kana, Hangul, Cyrillic, an ideograph (the UI language's family), and a symbol Aller lacks (the plain fallback)
    let samples = ["ア", "가", "Ж", "中", "★"].map(String::from);
    std::thread::spawn(move || {
        for t in samples.iter().chain(&texts) {
            gdi_text(&font, t, 16.0, false);
        }
    })
}

/// Stable's GDI+ text runs ~2.9 % wider than the font's advance widths, at the same glyph height (fitted on two 1440p screenshots, 35 and 45 px:
/// the menu info text and the centre message; whole-px, hinted (FreeType v35) and whole-point-size advances all fit worse). Cause not found.
const GDI_ADVANCE: f32 = 1.029;

/// GDI+-like pSpriteText bitmap (TextRenderingHint.AntiAlias: unhinted, default StringFormat) for '\n'-separated lines: em/6 padding left
/// and right, line pitch = round(hhea ascent + descent + gap) px, glyph advances = the font's × `GDI_ADVANCE` at fractional pen positions (to a third of a px);
/// bitmap (int)(MeasureString + 1) with MeasureString = (advances + padding) × (lines × line spacing + 1) (fitted on stable's notification
/// and key-overlay text at 1080p). `shadow`: effect 1, the text
/// drawn first at (±d, +d), d = clamp(pt/14, 0.5, 1) px (here 1 px from 14 pt), in (0,0,0,100).
/// Checked against a stable 1440p screenshot of the menu info text. All GUI text goes through here (`text_image`, `wrapped_text`).
pub(crate) fn gdi_text(font: &fontdue::Font, s: &str, px: f32, shadow: bool) -> Option<Image> {
    gdi_text_aligned(font, s, px, shadow, false)
}

/// `gdi_text` with each line centred in the bitmap (StringFormat centre alignment) when `centre`.
pub(crate) fn gdi_text_aligned(
    font: &fontdue::Font,
    s: &str,
    px: f32,
    shadow: bool,
    centre: bool,
) -> Option<Image> {
    let font = script_font(s).unwrap_or(font);
    let lm = font.horizontal_line_metrics(px)?;
    let (asc, pitch) = (lm.ascent.round() as i32, lm.new_line_size.round() as i32);
    let pad = px / 6.0;
    let adv = |c: char| glyph_font(font, c).metrics(c, px).advance_width * GDI_ADVANCE;
    let lines: Vec<&str> = s.split('\n').collect();
    let widest = lines
        .iter()
        .map(|l| l.chars().filter(|&c| !invisible(c)).map(adv).sum::<f32>())
        .fold(0.0, f32::max);
    let iw = (widest + 2.0 * pad + 1.0) as usize;
    let ih = (lm.new_line_size * lines.len() as f32 + 2.0) as usize;
    // coverage of the text and of the shadow, composited at the end (white over black α100·shadow)
    let (mut text, mut sh) = (vec![0u8; iw * ih], vec![0u8; iw * ih]);
    let put = |buf: &mut Vec<u8>, x: i32, y: i32, v: u8| {
        if x >= 0 && y >= 0 && (x as usize) < iw && (y as usize) < ih {
            let a = &mut buf[y as usize * iw + x as usize];
            *a = (*a).max(v)
        }
    };
    for (i, l) in lines.iter().enumerate() {
        let mut x = pad
            + if centre {
                (widest - l.chars().filter(|&c| !invisible(c)).map(adv).sum::<f32>()) / 2.0
            } else {
                0.0
            };
        for c in l.chars().filter(|&c| !invisible(c)) {
            // coverage in thirds of a pixel across, so the glyph is drawn exactly at the pen's nearest third (no smearing)
            let (m, bmp) = glyph_font(font, c).rasterize_subpixel(c, px);
            // (the rasteriser puts the outline's left edge at its sub-px offset in thirds, not px: 2/3 of it short)
            let x3 = (x * 3.0 + 2.0 * m.bounds.xmin.rem_euclid(1.0)).round() as i32;
            let (gx, k) = (x3.div_euclid(3) + m.xmin, x3.rem_euclid(3));
            let gy = i as i32 * pitch + asc - m.ymin - m.height as i32;
            for yy in 0..m.height {
                for xx in 0..=m.width {
                    let row = &bmp[yy * m.width * 3..][..m.width * 3];
                    let v = ((0..3)
                        .map(|j| xx as i32 * 3 - k + j)
                        .filter(|&j| j >= 0)
                        .filter_map(|j| row.get(j as usize))
                        .map(|&v| v as u32)
                        .sum::<u32>() as f32
                        / 3.0)
                        .round() as u8;
                    if v == 0 {
                        continue;
                    }
                    let (tx, ty) = (gx + xx as i32, gy + yy as i32);
                    put(&mut text, tx, ty, v);
                }
            }
            x += adv(c);
        }
    }
    if shadow {
        // the copies at (−d, +d) and (+d, +d), d from the size in points
        let d = crate::dialog::shadow_offset(px * 0.75);
        for y in 0..ih {
            for x in 0..iw {
                let v = [-d, d]
                    .map(|ox| crate::dialog::shifted(&text, iw, ih, x, y, ox, d))
                    .into_iter()
                    .fold(0.0, f32::max);
                sh[y * iw + x] = (v * 255.0).round() as u8;
            }
        }
    }
    let mut rgba = vec![0u8; iw * ih * 4];
    for (i, p) in rgba.chunks_mut(4).enumerate() {
        let (t, s) = (text[i] as f32 / 255.0, sh[i] as f32 / 255.0 * 100.0 / 255.0);
        let a = t + s * (1.0 - t);
        if a > 0.0 {
            let c = (255.0 * t / a).round() as u8;
            p.copy_from_slice(&[c, c, c, (a * 255.0).round() as u8])
        }
    }
    Some(Image {
        w: iw as u32,
        h: ih as u32,
        rgba,
    })
}

/// `gdi_text` lines split at '\n' and word-wrapped like GDI+ in a `max` px wide layout box (the text inside its em/6 side padding).
pub(crate) fn wrapped_text(
    font: &fontdue::Font,
    s: &str,
    px: f32,
    max: Option<f32>,
) -> Option<Image> {
    wrapped_text_aligned(font, s, px, max, false)
}

/// `wrapped_text` with each line centred (`centre`).
pub(crate) fn wrapped_text_aligned(
    font: &fontdue::Font,
    s: &str,
    px: f32,
    max: Option<f32>,
    centre: bool,
) -> Option<Image> {
    let font = script_font(s).unwrap_or(font);
    gdi_text_aligned(
        font,
        &wrap_lines(font, s, px, max).join("\n"),
        px,
        false,
        centre,
    )
}

/// The lines `wrapped_text` breaks `s` into (`max`: the box width in px).
pub(crate) fn wrap_lines(font: &fontdue::Font, s: &str, px: f32, max: Option<f32>) -> Vec<String> {
    let font = script_font(s).unwrap_or(font);
    let room = max.map(|m| m - px / 3.0);
    let mut lines = vec![];
    for para in s.split('\n') {
        let mut cur = String::new();
        // breaks at spaces, and before / after each CJK character (they need no spaces)
        // shortcut: no kinsoku (GDI+ keeps e.g. 。 off a line start), add it if wrapped CJK text looks wrong
        let cjk = |c: char| {
            ('\u{2e80}'..='\u{9fff}').contains(&c)
                || ('\u{f900}'..='\u{faff}').contains(&c)
                || ('\u{ff00}'..='\u{ffef}').contains(&c)
        };
        for (k, word) in para.split(' ').enumerate() {
            let mut pieces: Vec<String> = vec![];
            for c in word.chars() {
                match pieces.last_mut() {
                    Some(p) if !cjk(c) && !p.ends_with(cjk) => p.push(c),
                    _ => pieces.push(c.into()),
                }
            }
            if pieces.is_empty() {
                pieces.push(String::new())
            }
            for (n, piece) in pieces.into_iter().enumerate() {
                let sep = if k > 0 && n == 0 { " " } else { "" };
                let cand = format!("{cur}{}{piece}", if cur.is_empty() { "" } else { sep });
                if room.is_some_and(|m| width(font, &cand, px) > m) && !cur.is_empty() {
                    lines.push(std::mem::replace(&mut cur, piece))
                } else {
                    cur = cand
                }
                // a word wider than the box on its own line: GDI+ breaks it between characters
                while let Some(m) =
                    room.filter(|&m| width(font, &cur, px) > m && cur.chars().count() > 1)
                {
                    let mut cut = cur
                        .char_indices()
                        .skip(1)
                        .take_while(|&(i, _)| width(font, &cur[..i], px) <= m)
                        .last()
                        .map_or(0, |(i, _)| i);
                    if cut == 0 {
                        cut = cur.char_indices().nth(1).unwrap().0
                    }
                    let rest = cur.split_off(cut);
                    lines.push(std::mem::replace(&mut cur, rest));
                }
            }
        }
        lines.push(cur);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_hover_tweens_from_where_it_is() {
        let mut h = RowHover::IDLE;
        assert_eq!(h.at(0.0), [0.3, 0.0, 1.0]);
        h.set(true, 1000.0);
        let [bg, rank, av] = h.at(1050.0);
        assert!(
            (bg - 0.375).abs() < 1e-6
                && (rank - 0.5).abs() < 1e-6
                && (av - (1.0 + (169.0 / 255.0 - 1.0) * 0.5)).abs() < 1e-6
        );
        // left after 50 ms: back from there over the whole 200 / 100 ms
        h.set(false, 1050.0);
        let [bg, rank, _] = h.at(1150.0);
        assert!(
            (bg - 0.3375).abs() < 1e-6 && rank.abs() < 1e-6,
            "{bg} {rank}"
        );
        assert_eq!(h.at(1250.0), [0.3, 0.0, 1.0]);
    }

    #[test]
    fn finds_tables_in_fonts_and_collections() {
        // an sfnt with the tables "glyf" and "CFF2", and a collection holding it as its second font
        let mut sfnt = vec![0, 1, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0];
        for t in [b"glyf", b"CFF2"] {
            sfnt.extend_from_slice(t);
            sfnt.extend([0; 12])
        }
        assert!(
            has_table(&sfnt, 0, b"CFF2")
                && has_table(&sfnt, 0, b"glyf")
                && !has_table(&sfnt, 0, b"CFF ")
        );
        let mut ttc = b"ttcf\0\x02\0\0\0\0\0\x02".to_vec();
        ttc.extend(0u32.to_be_bytes());
        ttc.extend(20u32.to_be_bytes());
        ttc.extend(&sfnt);
        assert!(
            has_table(&ttc, 1, b"CFF2")
                && !has_table(&ttc, 0, b"CFF2")
                && !has_table(&ttc, 5, b"CFF2")
        );
    }

    #[test]
    fn cjk_text_wraps_between_characters() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res = osm_assets::builtin().pop().unwrap();
        let font = fontdue::Font::from_bytes(
            res.bytes("Aller").unwrap(),
            fontdue::FontSettings::default(),
        )
        .unwrap();
        if script_font("あ").is_none() {
            return eprintln!("skip: no Japanese font installed");
        }
        let one = wrapped_text(&font, "あいうえお", 20.0, None).unwrap();
        let wrapped = wrapped_text(&font, "あいうえおあいうえお", 20.0, Some(70.0)).unwrap();
        assert!(
            one.w > 60 && one.rgba.chunks(4).any(|p| p[3] > 200),
            "kana drawn"
        );
        assert!(
            wrapped.h >= 2 * one.h - 2 && wrapped.w <= 72,
            "{}x{} vs {}x{}",
            wrapped.w,
            wrapped.h,
            one.w,
            one.h
        );
    }

    #[test]
    fn invisible_characters_draw_nothing_and_search_no_fonts() {
        let res = osm_assets::builtin();
        let Some(f) = res
            .iter()
            .find_map(|r| r.bytes("Aller"))
            .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        else {
            return;
        };
        // a leaderboard name: zero-width spaces and a variation selector used to load every installed font claiming them (seconds)
        let t = std::time::Instant::now();
        let with = super::gdi_text(&f, "[x\u{fe0f}\u{200b}y\u{200b}]", 18.0, false).unwrap();
        assert!(t.elapsed().as_millis() < 2000, "{:?}", t.elapsed());
        let without = super::gdi_text(&f, "[xy]", 18.0, false).unwrap();
        assert_eq!((with.w, with.rgba), (without.w, without.rgba));
    }

    #[test]
    fn fallback_fonts_warmed_off_thread_make_the_first_draw_cheap() {
        let res = osm_assets::builtin();
        let Some(f) = res
            .iter()
            .find_map(|r| r.bytes("Aller"))
            .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
        else {
            return;
        };
        let names: Vec<String> = ["中文(简体)", "한국어", "ภาษาไทย", "Ελληνικά", "עברית"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        super::warm_fallback_fonts(f.clone(), names.clone())
            .join()
            .unwrap();
        // the draws find every font cached: no fontconfig query or font file load on this thread (a timing bound failed under the full
        // parallel test run's load)
        let before = super::SLOW_LOOKUPS.with(|n| n.get());
        for n in &names {
            super::gdi_text(&f, n, 18.0, false);
        }
        assert_eq!(super::SLOW_LOOKUPS.with(|n| n.get()), before);
    }

    #[test]
    fn gdi_text_matches_stable_info_text_layout() {
        let inst = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res = osm_assets::builtin().pop().unwrap();
        let font = fontdue::Font::from_bytes(
            res.bytes("Aller_Lt").unwrap(),
            fontdue::FontSettings::default(),
        )
        .unwrap();
        // the 1440p menu info text: 14 pt -> 35 px; stable: line ink tops at 7, 49, 91, ink from x 7 to 555 in the bitmap (637..1185 on screen, bitmap at 630)
        let img = gdi_text(&font, "You have 139 beatmaps available!\nosu! has been running for 30 seconds.\nIt is currently 8:59 PM.", 35.0, false).unwrap();
        let ink = |x: u32, y0: u32, y1: u32| {
            (y0..y1).any(|y| img.rgba[((y * img.w + x) * 4 + 3) as usize] > 200)
        };
        let cols: Vec<u32> = (0..img.w).filter(|&x| ink(x, 0, 42)).collect();
        assert!(
            (cols[0] as i32 - 7).abs() <= 1 && (*cols.last().unwrap() as i32 - 555).abs() <= 1,
            "{:?}",
            (cols[0], cols.last())
        );
        // first ink row of each line (after a blank row)
        let row = |y: u32| (0..img.w).any(|x| img.rgba[((y * img.w + x) * 4 + 3) as usize] > 200);
        let tops: Vec<u32> = (0..img.h)
            .filter(|&y| row(y) && (y == 0 || !row(y - 1)))
            .collect();
        assert!(
            tops.len() == 3
                && tops
                    .iter()
                    .zip([7, 49, 91])
                    .all(|(&t, s)| (t as i32 - s).abs() <= 1),
            "{tops:?}"
        ); // stable's, on screen
    }

    #[test]
    fn outro_slides_top_up_bottom_down() {
        let img = Arc::new(Image {
            w: 1,
            h: 1,
            rgba: vec![255; 4],
        });
        let sp = |cy| Cmd::Sprite {
            img: img.clone(),
            cx: 0.0,
            cy,
            w: 1.0,
            h: 1.0,
            ang: 0.0,
            uv: [0.0; 4],
            tint: [1.0; 3],
            alpha: 1.0,
            additive: false,
        };
        let mut c = vec![
            sp(10.0),
            sp(400.0),
            Cmd::Tris {
                pts: vec![(0.0, 300.0), (1.0, 300.0), (0.0, 310.0)],
                rgb: [0.0; 3],
                alpha: 1.0,
                additive: false,
            },
        ];
        slide(&mut c, 110.0, 240.0);
        let ys: Vec<f32> = c
            .iter()
            .map(|c| match c {
                Cmd::Sprite { cy, .. } => *cy,
                Cmd::Tris { pts, .. } => pts[0].1,
                _ => 0.0,
            })
            .collect();
        assert_eq!(ys, [-100.0, 510.0, 410.0]);
        // a pinned side ignores the centre
        slide(&mut c[..1], 110.0, DOWN);
        slide(&mut c[1..2], 110.0, UP);
        assert!(
            matches!(c[0], Cmd::Sprite { cy, .. } if cy == 10.0)
                && matches!(c[1], Cmd::Sprite { cy, .. } if cy == 400.0)
        );
    }

    #[test]
    fn panel_text_uses_skin_ini_colours() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let d = std::env::temp_dir().join("osm_select_text_colours");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("skin.ini"),
            "[Colours]\nSongSelectActiveText: 255,255,255\n",
        )
        .unwrap();
        let tex = SongSelect::tex(&SkinLookup {
            beatmap_dir: None,
            skin_dir: Some(d.clone()),
            builtin: &b,
            hires: true,
        })
        .unwrap();
        assert_eq!(tex.text, (WHITE, WHITE));
        let tex = SongSelect::tex(&SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        })
        .unwrap();
        assert_eq!(tex.text, ([0.0; 3], WHITE));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn play_outro_slides_the_carousel_right() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let sp = crate::skinned::Sprites::load(&skin).unwrap();
        let mut s = SongSelect::new(scan(&inst, "Title"), &skin, &b, 0).unwrap();
        let mut t = 0.0;
        for _ in 0..300 {
            t += 16.0;
            s.update(t, (10.0, 10.0), 0, 0.0, &[], (1280, 720), false);
        }
        let p0 = s.panels[&s.sel];
        s.start_play(t);
        // 1 s of outro frames (no `update`): the panel moves x 0.95^60 of the way to its target + 500, y stays put
        for _ in 0..60 {
            t += 1000.0 / 60.0;
            s.draw(t, (1280, 720), &sp);
        }
        let p = s.panels[&s.sel];
        let want = p0.to.0 + 500.0 - (p0.to.0 + 500.0 - p0.x) * 0.95f32.powi(60);
        assert!(
            (p.x - want).abs() < 0.5 && (p.y - p0.y).abs() < 0.5,
            "{} vs {want}",
            p.x
        );
    }

    #[test]
    fn background_parallax_follows_the_mouse() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let sp = crate::skinned::Sprites::load(&skin).unwrap();
        let mut s = SongSelect::new(vec![], &skin, &b, 0).unwrap();
        let bg_at = |s: &mut SongSelect, m: (f32, f32), t: f64| {
            s.update(t, m, 0, 0.0, &[], (1280, 720), false);
            match &s.draw(t, (1280, 720), &sp).cmds[0] {
                Cmd::Sprite { cx, cy, .. } => (*cx, *cy),
                _ => panic!(),
            }
        };
        assert_eq!(bg_at(&mut s, (640.0, 360.0), 16.0), (640.0, 360.0));
        assert_eq!(bg_at(&mut s, (1000.0, 0.0), 32.0), (640.0 - 2.0, 362.0));
        s.parallax = false;
        assert_eq!(bg_at(&mut s, (1000.0, 0.0), 48.0), (640.0, 360.0));
    }

    /// Every beatmap change (and the entry) flashes the screen: 0.1 → 0 over 500 ms.
    #[test]
    fn beatmap_change_flashes() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut s = SongSelect::new(scan(&inst, "Title"), &skin, &b, 0).unwrap();
        s.update(16.0, (0.0, 0.0), 0, 0.0, &[], (1280, 720), false);
        assert!((s.flash(16.0) - 0.1).abs() < 1e-6);
        s.update(600.0, (0.0, 0.0), 0, 0.0, &[], (1280, 720), false);
        assert_eq!(s.flash(600.0), 0.0);
        let before = s.sel;
        s.update(616.0, (0.0, 0.0), 0, 0.0, &['r'], (1280, 720), false);
        assert_ne!(s.sel, before);
        assert!((s.flash(866.0) - 0.05).abs() < 1e-6);
    }

    /// Changing set (→ / ←) lands on the set's recommended difficulty, as stable's SelectRecommendedDifficulty.
    #[test]
    fn changing_set_picks_the_recommended_difficulty() {
        assert!((stars_for_pp(1000) - 3.0898).abs() < 1e-3 && stars_for_pp(0) == 0.0);
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut s = SongSelect::new(scan(&inst, "Title"), &skin, &b, 0).unwrap();
        let mut t = 0.0;
        for k in ['r', 'r', 'l', 'r', 'r', 'r'] {
            t += 16.0;
            s.update(t, (0.0, 0.0), 0, 0.0, &[k], (1280, 720), false);
            assert_eq!(s.sel, s.recommended(s.sel.0));
        }
    }

    /// The Random button rolls (F2 picks at once): the cursor steps through the panels with slowing menuclicks, no flash meanwhile; at the stop the cursor's map is
    /// selected as a change (select-expand, preview, flash).
    #[test]
    fn random_roll_steps_then_selects() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut s = SongSelect::new(scan(&inst, "Title"), &skin, &b, 0).unwrap();
        let mut t = 0.0;
        let mut step = |s: &mut SongSelect, k: &[char]| {
            t += 16.0;
            let r = s.update(t, (0.0, 0.0), 0, 0.0, k, (1280, 720), false);
            (t, r)
        };
        for _ in 0..40 {
            step(&mut s, &[]);
        }
        // F2: a random map at once, no roll
        let before = s.sel;
        step(&mut s, &['\u{F002}']);
        // (the pick may land on the same map: stable's range includes it)
        assert!(s.roll.is_none() && s.history.last() == Some(&before));
        // let its flash end, then the button rolls
        for _ in 0..40 {
            step(&mut s, &[]);
        }
        let (t1, _) = step(&mut s, &[]);
        let before = s.sel;
        // (maps are compared by file: a star rating finishing in the background re-sorts a set's difficulties, moving their indices)
        let path = |s: &SongSelect, p: (usize, usize)| s.sets[p.0][p.1].path.clone();
        let before_path = path(&s, before);
        s.random(t1, &mut vec![], &mut Action::None, true);
        assert!(s.roll.is_some());
        let (mut clicks, mut end, mut last_at) = (0, None, None);
        for _ in 0..400 {
            let (t, (snd, act)) = step(&mut s, &[]);
            clicks += snd.iter().filter(|n| **n == "menuclick").count();
            if let Some(r) = &s.roll {
                last_at = Some(r.at);
                // nothing opens while rolling: the expanded set stays the one from before
                assert_eq!(s.sel.0, before.0);
            }
            if s.roll.is_some() {
                assert_eq!(s.flash(t), 0.0)
            } else {
                end = Some((t, snd, act));
                break;
            }
        }
        let (t, snd, act) = end.expect("the roll stops");
        // the stop selects (and so expands) the set the roll was on: its difficulty in the expanded set, else the recommended one
        let (rs, rd) = last_at.unwrap();
        assert_eq!(
            s.sel,
            if rs == before.0 {
                (rs, rd)
            } else {
                s.recommended(rs)
            }
        );
        // ~110 updates of steps, one click each (the shared UI-sound gate drops those within 50 ms of the last when played)
        assert!((20..=200).contains(&clicks), "{clicks} clicks");
        assert!(snd.contains(&"!select-expand") && act == Action::Preview && s.cursor.is_none());
        assert!((s.flash(t) - 0.1).abs() < 1e-6);
        // Esc stops a roll instead of leaving
        let (rolled, before) = (path(&s, s.sel), before_path);
        s.random(t, &mut vec![], &mut Action::None, true);
        let (_, (_, act)) = step(&mut s, &['\x1b']);
        assert!(s.roll.is_none() && act == Action::Preview);
        // Shift+F2 goes back through the maps the rolls started from
        s.shift = true;
        step(&mut s, &['\u{F002}']);
        assert_eq!(path(&s, s.sel), rolled);
        step(&mut s, &['\u{F002}']);
        assert_eq!(path(&s, s.sel), before);
    }

    /// An overlay that has the mouse (volume knob, options panel) hides it from the screen: the cookie under it gets no hover.
    #[test]
    fn overlay_taking_the_mouse_blocks_hover() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut s = SongSelect::new(scan(&inst, "Title"), &skin, &b, 0).unwrap();
        let r = 720.0 / 480.0;
        let at = ((1280.0 / r - 40.0) * r, 450.0 * r);
        s.update(16.0, at, 0, 0.0, &[], (1280, 720), true);
        assert!(!s.hover_btn[5].0);
        s.update(32.0, at, 0, 0.0, &[], (1280, 720), false);
        assert!(s.hover_btn[5].0);
        // leaving fades back to 0.01 from where it was
        s.update(82.0, (0.0, 0.0), 0, 0.0, &[], (1280, 720), false);
        assert!(
            (s.over_alpha(5, 82.0) - 0.505).abs() < 1e-3
                && (s.over_alpha(5, 132.0) - 0.2575).abs() < 1e-3
                && (s.over_alpha(5, 182.0) - 0.01).abs() < 1e-6
        );
        // the hit circle is 68.75 units round the centre, not the texture's 92.8-unit half size
        let vw = 1280.0 / r;
        assert!(
            s.on_cookie(vw, (vw - 40.0 - 68.0, 450.0))
                && !s.on_cookie(vw, (vw - 40.0 - 70.0, 450.0))
                && !s.on_cookie(vw, (vw - 40.0 - 50.0, 400.0))
        );
        // NXUI: with the mods panel up the cookie is half under the screen's edge; the bar's buttons take the mouse, its empty parts don't
        s.nxui_drop = 1.0;
        assert!(s.on_cookie(vw, (vw - 40.0, 415.0)) && !s.on_cookie(vw, (vw - 40.0, 405.0)));
        let on = |x: f32, y: f32| s.nxui_on_bar((x * r, y * r), (1280, 720));
        let b = s.button_rects(vw);
        assert!(
            b.iter().all(|b| on((b[0] + b[2]) / 2.0, b[3] - 5.0))
                && on(5.0, 475.0)
                && on(vw - 40.0, 470.0)
        );
        assert!(!on(b[0][0] - 10.0, 470.0) && !on(vw - 120.0, 470.0) && !on(vw / 2.0, 300.0));
        s.nxui_drop = 0.0;
        // the pointer leaving the window (its last position still on the button) drops the hover
        s.update(200.0, at, 0, 0.0, &[], (1280, 720), false);
        assert!(s.hover_btn[5].0);
        s.outside = true;
        s.update(300.0, at, 0, 0.0, &[], (1280, 720), false);
        assert!(!s.hover_btn[5].0);
        s.outside = false;
        s.update(400.0, at, 0, 0.0, &[], (1280, 720), false);
        assert!(s.hover_btn[5].0);
    }

    #[test]
    fn row_layout_matches_stable() {
        // collapsed, expanded ×3, collapsed: 48 apart, +10 entering, between and leaving the expanded set
        let rows: Vec<Key> = vec![
            (0, None),
            (1, Some(0)),
            (1, Some(1)),
            (1, Some(2)),
            (2, None),
        ];
        let (ys, range) = SongSelect::row_ys(&rows, None);
        assert_eq!(ys, vec![200.0, 258.0, 316.0, 374.0, 432.0]);
        assert_eq!(range, 232.0);
    }

    #[test]
    fn old_layout_skin_hangs_its_buttons_from_426() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let rects = |ini: Option<&str>, own_mods: bool| {
            let dir = std::env::temp_dir().join(format!(
                "osm-oldlayout-{}-{}-{own_mods}",
                std::process::id(),
                ini.is_some()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            if let Some(t) = ini {
                std::fs::write(dir.join("skin.ini"), t).unwrap()
            }
            if own_mods {
                std::fs::write(
                    dir.join("selection-mods.png"),
                    crate::screenshot::encode(&vec![0; 64 * 80 * 3], 64, 80, false).unwrap(),
                )
                .unwrap()
            }
            let skin = SkinLookup {
                beatmap_dir: None,
                skin_dir: Some(dir.clone()),
                builtin: &b,
                hires: false,
            };
            let s = SongSelect::new(scan(&inst, "Title"), &skin, &b, 0).unwrap();
            std::fs::remove_dir_all(&dir).ok();
            s.button_rects(1280.0 / 1.5)[0]
        };
        // Version 1.0 (no Version line) with its own selection-mods: TopLeft at y 426
        assert_eq!(rects(Some("[General]\nName: x\n"), true)[1], 426.0);
        // the built-in selection-mods, a newer skin, or no skin.ini (2.7): BottomLeft on the bottom edge
        for (ini, own) in [
            (Some("[General]\nName: x\n"), false),
            (Some("Version: 2.0\n"), true),
            (None, true),
        ] {
            assert_eq!(rects(ini, own)[3], 480.0, "{ini:?} {own}");
        }
    }

    #[test]
    fn oversized_button_art_takes_no_input() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        // a skin whose `selection-mode` is art for the whole screen: only the `-over` sprite's area is the button
        let dir = std::env::temp_dir().join(format!("osm-bigmode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("selection-mode.png"),
            crate::screenshot::encode(&vec![0; 1142 * 800 * 3], 1142, 800, false).unwrap(),
        )
        .unwrap();
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: Some(dir.clone()),
            builtin: &b,
            hires: false,
        };
        let mut s = SongSelect::new(scan(&inst, "Title"), &skin, &b, 0).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        let r = s.button_rects(1280.0 / 1.5)[0];
        assert!(r[2] - r[0] < 100.0 && r[3] - r[1] < 100.0, "{r:?}");
        let mut t = 0.0;
        for btn in [0, 0, 1, 0, 0] {
            t += 16.0;
            s.update(t, (600.0, 300.0), btn, 0.0, &[], (1280, 720), false);
        }
        assert!(!s.picker.open && !s.hover_btn[0].0);
    }

    #[test]
    fn regrouping_without_the_current_map_keeps_it_current() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut s = SongSelect::new(scan(&inst, "Title"), &skin, &b, 1).unwrap();
        let cur = s.selected().unwrap().path.clone();
        // a collection holding one other map: the current one has no panel there
        s.all[0][0].md5 = "m".into();
        assert_ne!(s.all[0][0].path, cur);
        s.collections = vec![("c".into(), vec!["m".into()])];
        s.set_group(0.0, "Collection");
        assert_eq!(
            (s.sel, s.selected().map(|d| d.path.clone())),
            (NO_SEL, Some(cur.clone()))
        );
        let mut t = 0.0;
        t += 16.0;
        s.update(t, (900.0, 300.0), 0, 0.0, &[], (1280, 720), false);
        s.draw(
            t,
            (1280, 720),
            &crate::skinned::Sprites::load(&skin).unwrap(),
        );
        assert_eq!(s.selected().unwrap().path, cur);
        // → picks a map from the list: now the music changes
        assert_eq!(
            s.update(t + 16.0, (900.0, 300.0), 0, 0.0, &['r'], (1280, 720), false)
                .1,
            Action::Preview
        );
        assert_eq!(s.selected().unwrap().path, s.all[0][0].path);
        // detached again, then a list that has the map: its panel is selected
        s.sel = NO_SEL;
        s.detached = Some(cur.clone());
        for k in ['d', 'u', 'D'] {
            t += 16.0;
            s.update(t, (900.0, 300.0), 0, 0.0, &[k], (1280, 720), false);
        }
        assert_eq!(s.selected().unwrap().path, cur);
        s.set_group(t + 32.0, GROUPS[0].0);
        assert!(s.sel != NO_SEL && s.selected().unwrap().path == cur);
    }

    #[test]
    fn picking_a_match_map_hides_mods_and_in_tag_modes_the_mode_button() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut s = SongSelect::new(scan(&inst, "Title"), &skin, &b, 0).unwrap();
        let x0 = s.button_rects(1280.0 / 1.5)[2][0];
        s.multi = Some(true);
        let r = s.button_rects(1280.0 / 1.5);
        // no Mods button: Random takes its place; F1 does nothing
        assert_eq!(r[1][0], r[1][2]);
        assert_eq!(r[2][0], x0 - 48.0);
        assert_eq!(
            s.update(16.0, (0.0, 0.0), 0, 0.0, &['\u{F001}'], (1280, 720), false)
                .1,
            Action::None
        );
        // tag modes: no Mode button either, Ctrl+2 keeps the mode
        s.multi = Some(false);
        let r = s.button_rects(1280.0 / 1.5);
        assert_eq!(r[0][0], r[0][2]);
        assert_eq!(r[2][0], x0 - 48.0 - 57.6);
        let mode = s.play_mode;
        s.update(32.0, (0.0, 0.0), 0, 0.0, &['\u{F012}'], (1280, 720), false);
        assert_eq!(s.play_mode, mode);
    }

    #[test]
    fn press_outside_the_mode_menu() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let sets = scan(&inst, "Title");
        let start = sets.iter().position(|s| s.len() > 1).unwrap();
        let mut s = SongSelect::new(sets, &skin, &b, start).unwrap();
        let size = (1280, 720);
        let mut t = 0.0;
        let mut step = |s: &mut SongSelect, m: (f32, f32), btn: i32| {
            t += 16.0;
            s.update(t, m, btn, 0.0, &[], size, false)
        };
        for _ in 0..200 {
            step(&mut s, (900.0, 10.0), 0);
        }
        let mode_btn = (160.0 * 1.5, 465.0 * 1.5);
        let click = |s: &mut SongSelect,
                     at: (f32, f32),
                     step: &mut dyn FnMut(
            &mut SongSelect,
            (f32, f32),
            i32,
        ) -> (Vec<&'static str>, Action)| {
            step(s, at, 0);
            let a = step(s, at, 1).1;
            let b = step(s, at, 0).1;
            if a != Action::None {
                a
            } else {
                b
            }
        };
        let panel = |s: &SongSelect| {
            let p = &s.panels[&(start, 1)];
            ((p.x + 100.0) * 1.5, (p.y - s.scroll as f32) * 1.5)
        };
        // open, then press a panel: the menu closes, the panel is not selected
        click(&mut s, mode_btn, &mut step);
        assert!(s.picker.open);
        let at = panel(&s);
        click(&mut s, at, &mut step);
        assert!(!s.picker.open);
        assert_ne!(s.sel, (start, 1));
        // open, then press Mods: the button still takes the press
        click(&mut s, mode_btn, &mut step);
        let mods = (s.button_rects(1280.0 / 1.5)[1][0] * 1.5 + 20.0, 465.0 * 1.5);
        assert_eq!(click(&mut s, mods, &mut step), Action::Mods);
        assert!(!s.picker.open);
        // closed again: a panel click selects as usual
        for _ in 0..30 {
            step(&mut s, (900.0, 10.0), 0);
        }
        let at = panel(&s);
        click(&mut s, at, &mut step);
        assert_eq!(s.sel, (start, 1));
    }

    /// The local leaderboard: the selected map's scores in its mode from scores.db, best first; a hovered row has a tooltip, a click on
    /// it asks for that score's ranking.
    #[test]
    fn local_scores_are_listed_and_clickable() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let sets = scan(&inst, "Title");
        let start = sets
            .iter()
            .position(|s| s.first().is_some_and(|d| d.mode == 0))
            .unwrap();
        let mut s = SongSelect::new(sets, &skin, &b, start).unwrap();
        let md5 = crate::bancho::md5_hex(&std::fs::read(&s.selected().unwrap().path).unwrap());
        let dir = std::env::temp_dir().join(format!("osm-lb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut db = vec![];
        for (score, mode) in [(1000, 0u8), (5000, 0), (9000, 3)] {
            let sc = osm_db::Score {
                mode,
                beatmap_md5: md5.clone(),
                player: format!("p{score}"),
                score,
                n300: 10,
                timestamp_ticks: 638_000_000_000_000_000 + score as i64,
                ..Default::default()
            };
            if let osm_db::Inserted::Added { db: d, .. } =
                osm_db::insert_score(&db, 1, &sc).unwrap()
            {
                db = d
            }
        }
        std::fs::write(dir.join("scores.db"), db).unwrap();
        s.inst = dir.clone();
        let size = (1280, 720);
        let mut t = 0.0;
        let mut step = |s: &mut SongSelect, m: (f32, f32), btn: i32| {
            t += 16.0;
            s.update(t, m, btn, 0.0, &[], size, false)
        };
        for _ in 0..100 {
            step(&mut s, (900.0, 10.0), 0);
        }
        // the mania score isn't this mode's
        assert_eq!(
            s.scores.iter().map(|x| x.score).collect::<Vec<_>>(),
            [5000, 1000]
        );
        // row 0's background: x from −5, centre y 92 + 4 + 15 (window px = virtual × 1.5)
        let at = (50.0 * 1.5, 111.0 * 1.5);
        step(&mut s, at, 0);
        assert!(s.score_hov.0 == Some(0) && s.score_tooltip().is_some());
        step(&mut s, at, 1);
        assert_eq!(step(&mut s, at, 0).1, Action::Score(0));
        // right-click: the score's management dialog; a press dragged off by 10 or more clicks nothing
        step(&mut s, at, 2);
        assert_eq!(step(&mut s, at, 0).1, Action::ScoreMenu(0));
        step(&mut s, at, 1);
        step(&mut s, (at.0, at.1 + 20.0), 1);
        assert_eq!(step(&mut s, (at.0, at.1 + 20.0), 0).1, Action::None);
        // the ranking list's option over row 0 (Country) takes the click; the row under it isn't hovered or clicked
        step(&mut s, (50.0 * 1.5, 80.0 * 1.5), 1);
        step(&mut s, (50.0 * 1.5, 80.0 * 1.5), 0);
        for _ in 0..30 {
            step(&mut s, (900.0, 10.0), 0);
        }
        step(&mut s, at, 0);
        assert_eq!((s.drop_hov, s.score_hov.0), (Some(1), None));
        step(&mut s, at, 1);
        assert_eq!(step(&mut s, at, 0).1, Action::None);
        assert_eq!((s.rank.as_str(), s.drop.is_none()), ("Local", true));
        // the open mode menu's top row (x 140.., y 104..184) covers row 0's right part: hovered, the row isn't, and the press only closes the menu
        for m in [0, 1, 0] {
            step(&mut s, (160.0 * 1.5, 465.0 * 1.5), m);
        }
        assert!(s.picker.open);
        let under = (200.0 * 1.5, 111.0 * 1.5);
        for _ in 0..30 {
            step(&mut s, under, 0);
        }
        assert_eq!(s.score_hov.0, None);
        step(&mut s, under, 1);
        assert_eq!(step(&mut s, under, 0).1, Action::None);
        assert!(!s.picker.open);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn click_selects_and_wheel_scrolls() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let sets = scan(&inst, "Title");
        let start = sets.iter().position(|s| s.len() > 1).unwrap();
        let mut s = SongSelect::new(sets, &skin, &b, start).unwrap();
        let size = (1280, 720);
        let mut t = 0.0;
        let mut step = |s: &mut SongSelect, m: (f32, f32), btn: i32, wheel: f32| {
            t += 16.0;
            s.update(t, m, btn, wheel, &[], size, false)
        };
        for _ in 0..200 {
            step(&mut s, (900.0, 10.0), 0, 0.0);
        }
        // the panel of the second difficulty, clicked (press + release without moving): selected, then clicking it again plays
        let p = &s.panels[&(start, 1)];
        let at = ((p.x + 100.0) * 1.5, (p.y - s.scroll as f32) * 1.5);
        step(&mut s, at, 0, 0.0);
        step(&mut s, at, 1, 0.0);
        let (snd, _) = step(&mut s, at, 0, 0.0);
        assert_eq!(s.sel, (start, 1));
        assert!(snd.contains(&"!select-difficulty"));
        // a click aims at the selection once (stable keeps following only while navigating by keyboard)
        assert!(!s.follow);
        for _ in 0..60 {
            step(&mut s, at, 0, 0.0);
        }
        let p = &s.panels[&(start, 1)];
        let at = ((p.x + 100.0) * 1.5, (p.y - s.scroll as f32) * 1.5);
        step(&mut s, at, 1, 0.0);
        assert_eq!(step(&mut s, at, 0, 0.0).1, Action::Play);
        // wheel down scrolls further down the list
        let before = s.scroll;
        step(&mut s, at, 0, -3.0);
        for _ in 0..30 {
            step(&mut s, at, 0, 0.0);
        }
        assert!(s.scroll > before, "{} !> {before}", s.scroll);
        // clicking a collapsed set expands it on the click's frame: its difficulties start on its head (they used to be dropped that
        // frame and recreated at their final rows the next, which looked off while scrolling)
        let onscreen = |s: &SongSelect, k: usize| {
            s.panels
                .get(&(k, 0))
                .is_some_and(|p| (100.0..400.0).contains(&(p.y - s.scroll as f32)))
        };
        let k = (0..s.sets.len())
            .find(|&k| k != s.sel.0 && s.sets[k].len() > 1 && onscreen(&s, k))
            .expect("a collapsed set on screen");
        let p = &s.panels[&(k, 0)];
        let at = ((p.x + 100.0) * 1.5, (p.y - s.scroll as f32) * 1.5);
        step(&mut s, at, 0, 0.0);
        step(&mut s, at, 1, 0.0);
        step(&mut s, at, 0, 0.0);
        assert_eq!(s.sel, (k, 0));
        let head = s.panels[&(k, 0)].y;
        for d in 1..s.sets[k].len() {
            assert!(
                s.panels
                    .get(&(k, d))
                    .is_some_and(|p| (p.y - head).abs() < 40.0),
                "difficulty {d} not on the head"
            )
        }
        // Down keeps the list following the selection until the next click
        s.update(1e6, at, 0, 0.0, &['d'], size, false);
        assert!(s.follow);
        s.update(1e6 + 16.0, at, 1, 0.0, &[], size, false);
        assert!(!s.follow);
    }

    #[test]
    fn right_click_selects_and_opens_options() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let sets = scan(&inst, "Title");
        let start = sets.iter().position(|s| s.len() > 1).unwrap();
        let mut s = SongSelect::new(sets, &skin, &b, start).unwrap();
        let mut t = 0.0;
        let mut step = |s: &mut SongSelect, m: (f32, f32), btn: i32| {
            t += 16.0;
            s.update(t, m, btn, 0.0, &[], (1280, 720), false)
        };
        for _ in 0..200 {
            step(&mut s, (900.0, 10.0), 0);
        }
        let p = &s.panels[&(start, 1)];
        let at = ((p.x + 100.0) * 1.5, (p.y - s.scroll as f32) * 1.5);
        step(&mut s, at, 0);
        assert_eq!(step(&mut s, at, 2).1, Action::None);
        // the release selects the panel and opens the options; on the selected panel again: options, never play
        assert_eq!(step(&mut s, at, 0).1, Action::Options);
        assert_eq!(s.sel, (start, 1));
        assert!(!s.rscroll);
        step(&mut s, at, 2);
        assert_eq!(step(&mut s, at, 0).1, Action::Options);
    }

    #[test]
    fn selected_set_reorders_as_ratings_arrive() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let sets = scan(&inst, "Title");
        let start = sets.iter().position(|s| s.len() > 2).unwrap();
        let mut s = SongSelect::new(sets, &skin, &b, start).unwrap();
        s.update(16.0, (0.0, 0.0), 0, 0.0, &[], (1280, 720), false);
        let (set, d) = s.sel;
        let n = s.sets[set].len();
        let picked = s.sets[set][d].path.clone();
        // a new rating puts the selected map above every other one of its set
        let top = s.sets[set]
            .iter()
            .filter_map(|x| x.stars)
            .fold(0.0, f64::max)
            + 1.0;
        let m = s.sets[set][d].app_mode as usize;
        (s.sets[set][d].stars_by[m], s.sets[set][d].mod_stars_by[m]) = (Some(top), vec![(0, top)]);
        s.sets[set][d].set_play_mode(s.play_mode);
        s.update(32.0, (0.0, 0.0), 0, 0.0, &[], (1280, 720), false);
        assert_eq!((s.sel, &s.sets[set][n - 1].path), ((set, n - 1), &picked));
        assert!(s.sets[set]
            .windows(2)
            .all(|w| cmp_maps(&w[0], &w[1], &s.sort, s.mods) != std::cmp::Ordering::Greater));
    }

    #[test]
    fn no_beatmaps_draws_only_the_background_and_cursor() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let sprites = crate::skinned::Sprites::load(&skin).unwrap();
        let mut s = SongSelect::new(vec![], &skin, &b, 0).unwrap();
        s.update(16.0, (640.0, 360.0), 0, 0.0, &[], (1280, 720), false);
        let full = s.draw(32.0, (1280, 720), &sprites).cmds.len();
        s.no_maps = true;
        let bare = s.draw(48.0, (1280, 720), &sprites).cmds.len();
        // background + cursor only (the full screen adds bars, buttons, texts, the mode icon...)
        assert!(bare <= 4 && full > bare + 10, "{bare} vs {full}");
    }

    #[test]
    fn search_terms_and_matching() {
        // spaces split terms; quotes group only after '=' (stable's splitter), an unpaired quote stays text
        assert_eq!(terms("  freedom  dive "), ["freedom", "dive"]);
        assert_eq!(terms("artist=\"a b\" x"), ["artist=a b", "x"]);
        assert_eq!(terms("\"a b\""), ["\"a", "b\""]);
        let d = |search: &str, ids: [i32; 3]| Diff {
            path: PathBuf::new(),
            title: String::new(),
            artist: String::new(),
            creator: String::new(),
            version: String::new(),
            bg: None,
            thumb: None,
            stars: None,
            mod_stars: vec![],
            played: false,
            status: 0,
            grade: 9,
            mode: 0,
            circles: 0,
            sliders: 0,
            spinners: 0,
            length_ms: 0.0,
            bpm: (0.0, 0.0, 0.0),
            cs: 0.0,
            ar: 0.0,
            od: 0.0,
            hp: 0.0,
            search: search.into(),
            ids,
            ..Default::default()
        };
        let read = std::collections::HashSet::new();
        let c = SearchCtx {
            mods: 0,
            read: &read,
        };
        let hit = |m: &Diff, q: &str| terms(q).iter().all(|t| search_filter(t, 0).unwrap()(m, &c));
        let mut m = d(
            "xi - freedom dive [four dimensions]\nnakagawa-kanon\ntags\n\n\n",
            [39804, 39804, 0],
        );
        assert!(hit(&m, "freedom four"));
        assert!(!hit(&m, "freedom five"));
        assert!(hit(&m, "39804"));
        assert!(hit(&m, ""));
        // key<op>value filters
        (
            m.cs,
            m.ar,
            m.od,
            m.hp,
            m.stars,
            m.bpm,
            m.length_ms,
            m.status,
            m.creator,
            m.artist,
            m.version,
        ) = (
            4.0,
            9.25,
            8.45,
            5.0,
            Some(7.239),
            (100.0, 222.0, 222.0),
            259_999.0,
            5,
            "Nakagawa-Kanon".into(),
            "xi".into(),
            "FOUR Dimensions".into(),
        );
        (m.drain, m.db_drain, m.grade, m.last_played) = ([240, 250], Some(240), 9, 0);
        for q in [
            "cs=4",
            "ar=9.2",
            "ar<9.25",
            "od=8.4",
            "stars>=7.23",
            "stars<7.24",
            "bpm=222",
            "length=259",
            "drain=240",
            "status=ranked",
            "status>=r",
            "status=approved",
            "creator=kanon",
            "artist=xi",
            "difficulty=\"four dim\"",
            "title!=zzz",
            "mode=osu",
            "mode!=mania",
            "unplayed=",
            "played>=0",
            "keys>0",
        ] {
            assert!(hit(&m, q), "{q}");
        }
        for q in [
            "cs>4",
            "ar=9.3",
            "stars>7.23",
            "status>ranked",
            "status!=ranked",
            "creator!=kanon",
            "mode=taiko",
            "mode=x",
            "status=",
            "unplayed=x",
            "ar>abc",
        ] {
            assert!(!hit(&m, q), "{q}");
        }
        // a selected map's drain: the file's, up to its last object's end
        let read: std::collections::HashSet<_> = [m.path.clone()].into();
        assert!(search_filter("drain=250", 0).unwrap()(
            &m,
            &SearchCtx {
                mods: 0,
                read: &read
            }
        ));
        // taiko maps have no cs / ar; numbers and dates
        m.mode = 1;
        assert!(!hit(&m, "cs=4") && hit(&m, "hp=5") && !hit(&m, "keys>0"));
        assert_eq!(
            [
                filter_number("5."),
                filter_number(".5"),
                filter_number("+1e2"),
                filter_number("1e"),
                filter_number("."),
                filter_number("1.e5")
            ],
            [
                Some(Ok(5.0)),
                Some(Ok(0.5)),
                Some(Ok(100.0)),
                None,
                None,
                Some(Ok(1e5))
            ]
        );
        // full-width / Arabic-Indic digits match stable's pattern but its parse throws, as does a value past double's range; ² is no digit
        assert_eq!(
            [
                filter_number("\u{ff15}"),
                filter_number("\u{663}"),
                filter_number("1e400"),
                filter_number("\u{b2}")
            ],
            [Some(Err(())), Some(Err(())), Some(Err(())), None]
        );
        assert!(
            search_filter("ar>\u{ff15}", 0).is_err() && search_filter("foo\u{ff15}", 0).is_ok()
        );
        assert_eq!(
            (
                days_ago(1_000_000_000_000_000, 1.0),
                days_ago(0, 1.0),
                days_ago(0, -1e300)
            ),
            (
                1_000_000_000_000_000 - 864_000_000_000,
                0,
                3_155_378_975_999_999_999
            )
        );
        assert_eq!((round1(8.45f32 as f64), round1(0.25)), (8.4, 0.2));
    }

    #[test]
    fn search_filters_rows_and_esc_resets() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let sets = scan(&inst, "Title");
        let n = sets.len();
        let target = sets.iter().position(|s| s.len() > 1).unwrap();
        let word = sets[target][0].title.to_lowercase();
        let mut s = SongSelect::new(sets, &skin, &b, 0).unwrap();
        let size = (1280, 720);
        s.update(0.0, (0.0, 0.0), 0, 0.0, &[], size, false);
        s.search_input(10.0, &[crate::text_edit::Edit::typed(&word)]);
        // nothing filtered until 300 ms after the last keystroke
        s.update(200.0, (0.0, 0.0), 0, 0.0, &[], size, false);
        let all = n - 1 + s.sets[s.sel.0].len();
        assert_eq!(s.rows().len(), all);
        s.update(320.0, (0.0, 0.0), 0, 0.0, &[], size, false);
        let rows = s.rows();
        assert!(
            rows.len() < n && rows.iter().any(|r| r.0 == target),
            "{} rows",
            rows.len()
        );
        assert!(rows
            .iter()
            .all(|r| s.sets[r.0].iter().any(|d| d.search.contains(&word))));
        // Esc ends the search (all rows back) instead of leaving song select
        let (_, act) = s.update(340.0, (0.0, 0.0), 0, 0.0, &['\x1b'], size, false);
        assert_eq!(act, Action::None);
        assert_eq!(s.rows().len(), n - 1 + s.sets[s.sel.0].len());
        assert_eq!(
            s.update(360.0, (0.0, 0.0), 0, 0.0, &['\x1b'], size, false)
                .1,
            Action::Back
        );
    }

    #[test]
    fn back_button_stays_hovered_while_leaving() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut s = SongSelect::new(scan(&inst, "Title"), &skin, &b, 0).unwrap();
        let (size, on) = ((1280, 720), (15.0, 705.0));
        s.update(0.0, on, 0, 0.0, &[], size, false);
        s.update(16.0, on, 0, 0.0, &[], size, false);
        assert!(s.back.hovered);
        assert_eq!(s.update(32.0, on, 1, 0.0, &[], size, false).1, Action::Back);
        // the click's slower contraction runs on while the mouse stays on it, and further clicks are refused
        s.leaving = true;
        for i in 3..10 {
            assert_eq!(
                s.update(i as f64 * 16.0, on, i & 1, 0.0, &[], size, false)
                    .1,
                Action::None
            )
        }
        assert!(s.back.hovered && s.back.slide_ms() > 400.0);
    }

    #[test]
    fn hover_sound_waits_for_the_panel_to_appear_and_plays_once() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut s = SongSelect::new(scan(&inst, "Title"), &skin, &b, 0).unwrap();
        let size = (1280, 720);
        let mut t = 0.0;
        // settle the carousel away from the mouse, then find a panel's spot
        for _ in 0..120 {
            t += 16.0;
            s.update(t, (0.0, 0.0), 0, 0.0, &[], size, false);
        }
        let k = s.sel;
        let pk = s.pk((k.0, Some(k.1)));
        // panel coordinates are virtual (480 high): window px = × 720 / 480
        let (px, py) = {
            let p = &s.panels[&pk];
            ((p.x + 40.0) * 1.5, (p.y - s.scroll as f32) * 1.5)
        };
        let clicks = |snd: &[&str]| snd.iter().filter(|n| **n == "menuclick").count();
        // freshly (re)appeared: no sound yet
        s.panels.get_mut(&pk).unwrap().born = t;
        t += 16.0;
        assert_eq!(
            clicks(&s.update(t, (px, py), 0, 0.0, &[], size, false).0),
            0,
            "still fading in"
        );
        let mut n = 0;
        for _ in 0..30 {
            t += 16.0;
            n += clicks(&s.update(t, (px, py), 0, 0.0, &[], size, false).0)
        }
        assert_eq!(n, 1, "once it has appeared, once");
    }

    #[test]
    fn last_added_is_the_last_processed_new_map() {
        let d = |p: &str| Diff {
            path: PathBuf::from(p),
            ..Default::default()
        };
        let sets = vec![
            vec![d("/S/a/x.osu")],
            vec![d("/S/b/y.osu"), d("/S/b/z.osu")],
            vec![d("/S/c/w.osu")],
        ];
        let before: std::collections::HashSet<PathBuf> = [PathBuf::from("/S/a/x.osu")].into();
        // changed folders in their order (c then b): b's last file by name
        assert_eq!(
            last_added(
                &before,
                &sets,
                &[PathBuf::from("/S/c"), PathBuf::from("/S/b")]
            ),
            Some(PathBuf::from("/S/b/z.osu"))
        );
        // a full process: folders by name
        assert_eq!(
            last_added(&before, &sets, &[]),
            Some(PathBuf::from("/S/c/w.osu"))
        );
        assert_eq!(
            last_added(
                &sets.iter().flatten().map(|d| d.path.clone()).collect(),
                &sets,
                &[]
            ),
            None
        );
    }

    #[test]
    fn a_map_new_to_osu_db_is_dated_by_its_file() {
        let dir = std::env::temp_dir().join(format!("osm-date-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("1 a")).unwrap();
        let p = dir.join("1 a").join("x.osu");
        std::fs::write(&p, "osu file format v14\n[Metadata]\nTitle:t\n").unwrap();
        let now = utc_ticks();
        let d = read_diff(&dir, &p, None).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!((d.date - now).abs() < 600_000_000, "{} vs {now}", d.date);
    }

    #[test]
    fn an_imported_map_opens_on_its_recommended_difficulty() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut sets = scan(&inst, "Title");
        let (s, n) = sets
            .iter()
            .enumerate()
            .find(|(_, v)| v.len() > 2)
            .map(|(i, v)| (i, v.len()))
            .unwrap();
        // the easiest (by stars) is somewhere in the middle; the others are rated higher
        for (k, d) in sets[s].iter_mut().enumerate() {
            d.stars_by = [
                Some(if k == 1 { 1.0 } else { 5.0 + k as f64 }),
                None,
                None,
                None,
            ];
            d.mod_stars_by = Default::default()
        }
        let want = sets[s][n - 1].path.clone();
        let easiest = sets[s][1].path.clone();
        let mut sel = SongSelect::new(sets, &skin, &b, 0).unwrap();
        sel.enter(0.0, Some(&want), true);
        assert_eq!(
            sel.selected().map(|d| d.path.clone()),
            Some(easiest),
            "guest: nearest 0 stars"
        );
        sel.enter(0.0, Some(&want), false);
        assert_eq!(
            sel.selected().map(|d| d.path.clone()),
            Some(want),
            "otherwise the map itself"
        );
    }

    #[test]
    fn panels_slide_in_even_when_the_first_frame_comes_late() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut sel = SongSelect::new(scan(&inst, "Title"), &skin, &b, 0).unwrap();
        sel.enter(0.0, None, false);
        sel.update(50.0, (0.0, 0.0), 0, 0.0, &[], (1280, 720), false);
        assert!(
            sel.panels.values().any(|p| p.live)
                && sel
                    .panels
                    .values()
                    .filter(|p| p.live)
                    .all(|p| p.x > p.to.0 + 400.0),
            "panels start off to the right"
        );
    }

    #[test]
    fn unrated_maps_get_star_ratings_in_the_background() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut sets = scan(&inst, "Title");
        let s = sets.iter().position(|v| v[0].mode == 0).unwrap();
        for d in &mut sets[s] {
            d.stars_by = [None; 4];
            d.mod_stars_by = Default::default();
            d.set_play_mode(0)
        }
        let want = sets[s][0].path.clone();
        let mut sel = SongSelect::new(sets, &skin, &b, 0).unwrap();
        sel.enter(0.0, Some(&want), false);
        let mut t = 0.0;
        while sel.selected().is_some_and(|d| d.stars.is_none()) {
            sel.update(t, (0.0, 0.0), 0, 0.0, &[], (1280, 720), false);
            assert!(t < 60000.0, "no rating came back");
            assert!(sel.calc_text.is_some());
            std::thread::sleep(std::time::Duration::from_millis(2));
            t += 16.0;
        }
        let d = sel.selected().unwrap();
        let want = osm_beatmap::stars::osu_from_text(
            &osm_beatmap::decode(&std::fs::read(&d.path).unwrap()),
            0,
            720,
        ) as f32 as f64;
        assert_eq!((d.stars, d.mod_stars.len()), (Some(want), 36));
    }

    #[test]
    fn selections_move_the_hover_index_and_a_search_keeps_the_cursor() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let sets = scan(&inst, "Title");
        let start = (1..sets.len()).find(|&i| sets[i].len() > 1).unwrap();
        let mut s = SongSelect::new(sets, &skin, &b, start).unwrap();
        let size = (1280, 720);
        let mut t = 0.0;
        let mut step = |s: &mut SongSelect, keys: &[char]| {
            t += 16.0;
            s.update(t, (0.0, 0.0), 0, 0.0, keys, size, false);
            t
        };
        for _ in 0..60 {
            step(&mut s, &[]);
        }
        // a selection is the hover index for a frame: its row aims 45 left, then (nothing hovered) back
        step(&mut s, &['d']);
        assert_eq!(s.sel, (start, 1));
        let shifted = s.panels[&(start, 1)].to.0;
        step(&mut s, &[]);
        assert_eq!(s.hover_ix, None);
        assert!(
            (s.panels[&(start, 1)].to.0 - shifted - 45.0).abs() < 2.0,
            "{shifted} → {}",
            s.panels[&(start, 1)].to.0
        );
        // the cursor on the set above stays through a search that hides it; Down walks on from its place in the list
        step(&mut s, &['u']);
        step(&mut s, &['u']);
        assert_eq!(s.cursor, Some((start - 1, None)));
        let word = s.sets[start][0].search.lines().next().unwrap().to_string();
        if s.sets[start - 1].iter().any(|d| d.search.contains(&word)) {
            return;
        }
        let now = step(&mut s, &[]);
        s.search_input(now, &[crate::text_edit::Edit::typed(&word)]);
        for _ in 0..25 {
            step(&mut s, &[]);
        }
        assert!(!s.rows().contains(&(start - 1, None)));
        assert_eq!(s.cursor, Some((start - 1, None)));
        step(&mut s, &['d']);
        assert_eq!((s.sel.0, s.cursor), (start, None));
    }

    #[test]
    fn arrows_move_a_cursor_and_enter_expands() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let sets = scan(&inst, "Title");
        let start = (1..sets.len()).find(|&i| sets[i].len() > 1).unwrap();
        let mut s = SongSelect::new(sets, &skin, &b, start).unwrap();
        let size = (1280, 720);
        let mut t = 0.0;
        let mut step = |s: &mut SongSelect, keys: &[char]| {
            t += 16.0;
            s.update(t, (0.0, 0.0), 0, 0.0, keys, size, false)
        };
        step(&mut s, &[]);
        // Down within the expanded set selects the next difficulty
        step(&mut s, &['d']);
        assert_eq!(s.sel, (start, 1));
        step(&mut s, &['u']);
        assert_eq!(s.sel, (start, 0));
        // Up from the first difficulty only puts the cursor on the set above: nothing expands
        let (snd, act) = step(&mut s, &['u']);
        assert_eq!(
            (s.sel, s.cursor, act),
            ((start, 0), Some((start - 1, None)), Action::None)
        );
        assert!(snd.contains(&"menuclick"));
        for _ in 0..10 {
            step(&mut s, &[]);
        }
        assert_eq!(
            col_at(&s.panels[&(start - 1, 0)].col, s.prev_t),
            bright(s.base_colour((start - 1, None)))
        );
        // PageDown / PageUp: 10 rows each way
        step(&mut s, &['D']);
        assert_ne!(s.cursor, Some((start - 1, None)));
        step(&mut s, &['U']);
        assert_eq!(s.cursor, Some((start - 1, None)));
        // Enter selects (expands) it instead of playing
        let (_, act) = step(&mut s, &['\n']);
        assert_eq!(
            (s.sel, s.cursor, act),
            ((start - 1, 0), None, Action::Preview)
        );
        assert_eq!(step(&mut s, &['\n']).1, Action::Play);
        // Ctrl+3 / Ctrl+1: play mode switch, a repeat of the current mode does nothing
        assert_eq!(
            (step(&mut s, &['\u{F013}']).1, s.play_mode),
            (Action::ModeChanged, 2)
        );
        assert_eq!(
            (step(&mut s, &['\u{F013}']).1, s.play_mode),
            (Action::None, 2)
        );
        step(&mut s, &['\u{F011}']);
        assert_eq!(s.play_mode, 0);
    }

    #[test]
    fn changing_set_animates_panels() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let sets = scan(&inst, "Title");
        let start = (0..sets.len() - 1)
            .find(|&i| sets[i].len() > 1 && sets[i + 1].len() > 1)
            .unwrap();
        let mut s = SongSelect::new(sets, &skin, &b, start).unwrap();
        let size = (1280, 720);
        let mut t = 0.0;
        let mut step = |s: &mut SongSelect, keys: &[char]| {
            t += 16.0;
            s.update(t, (0.0, 0.0), 0, 0.0, keys, size, false)
        };
        for _ in 0..120 {
            step(&mut s, &[]);
        }
        let head = s.panels[&(start + 1, 0)];
        step(&mut s, &['r']);
        // the next set's head panel is the same panel (it keeps its position and age); its other difficulties start on it
        let (h2, d1) = (s.panels[&(start + 1, 0)], s.panels[&(start + 1, 1)]);
        assert_eq!(h2.born, head.born);
        assert!((h2.y - head.y).abs() < 40.0, "{} vs {}", h2.y, head.y);
        assert!((d1.y - h2.y).abs() < 40.0, "{} vs {}", d1.y, h2.y);
        // the old set's other difficulties are gone at once (stable rebuilds the sprite list from visible panels); its head stays
        let gone = s.panels[&(start, 1)];
        assert!(!gone.shown && !gone.live && gone.born.is_nan(), "unloaded");
        assert!(s.panels[&(start, 0)].shown);
        // extras (difficulty name, icons) fade over 300 ms: in on the new set's panels (from 0), out on the old head (from 1)
        let (h2, d1, old) = (
            s.panels[&(start + 1, 0)],
            s.panels[&(start + 1, 1)],
            s.panels[&(start, 0)],
        );
        assert_eq!(
            (h2.ext.1, h2.ext.2, d1.ext.1, d1.ext.2),
            (0.0, 1.0, 0.0, 1.0)
        );
        assert_eq!((old.ext.1, old.ext.2), (1.0, 0.0));
        assert_eq!(tint_at(old.ext, old.ext.0 + 150.0), 0.5);
    }

    #[test]
    fn search_hides_and_shows_panels_like_stable() {
        let inst = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../osu!(stable)");
        if !inst.exists() {
            return eprintln!("skip: no install");
        }
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let sets = scan(&inst, "Title");
        if sets.len() < 4 {
            return;
        }
        let mut s = SongSelect::new(sets, &skin, &b, 0).unwrap();
        let mut t = 0.0;
        let size = (1280, 720);
        let mut step = |s: &mut SongSelect, n: usize| {
            for _ in 0..n {
                t += 16.0;
                s.update(t, (0.0, 0.0), 0, 0.0, &[], size, false);
            }
            t
        };
        step(&mut s, 120);
        // a collapsed set on screen below the selection
        let other = (1..s.sets.len())
            .find(|&i| s.panels.get(&(i, 0)).is_some_and(|p| p.live))
            .unwrap();
        let word = s.sets[0][0].search.lines().next().unwrap().to_string();
        if s.sets[other].iter().any(|d| d.search.contains(&word)) {
            return;
        }
        let before = s.panels[&(other, 0)];
        let now = step(&mut s, 0);
        s.search_input(now, &[crate::text_edit::Edit::typed(&word)]);
        step(&mut s, 25);
        // hidden by the search: unloaded at once, its position kept
        let p = s.panels[&(other, 0)];
        assert!(
            !p.shown && !p.live && (p.x - before.x).abs() < 1.0 && (p.y - before.y).abs() < 1.0,
            "{} {} {} {} {}",
            p.shown,
            p.x,
            p.y,
            before.x,
            before.y
        );
        // Esc: shown again, at once (no fade: it loads instantly as stable's off-selection panels do), easing from where it was
        let now = step(&mut s, 0);
        s.update(now + 16.0, (0.0, 0.0), 0, 0.0, &['\x1b'], size, false);
        let p = s.panels[&(other, 0)];
        assert!(p.shown && p.born == f64::NEG_INFINITY, "{}", p.born);
        assert!((p.y - before.y).abs() < 48.0, "{} vs {}", p.y, before.y);
    }

    #[test]
    fn bpm_min_max_common() {
        let tp = |time: f64, bl: f64, un: bool| osm_beatmap::TimingPoint {
            time,
            beat_length: bl,
            meter: 4,
            sample_set: 0,
            sample_index: 0,
            volume: 100,
            uninherited: un,
            effects: 0,
        };
        // 120 BPM for 10 s, an inherited point, then 150 BPM for 30 s
        let tps = [
            tp(0.0, 500.0, true),
            tp(5000.0, -100.0, false),
            tp(10000.0, 400.0, true),
        ];
        assert_eq!(bpm_range(&tps, 40000.0), (120.0, 150.0, 150.0));
        assert_eq!(bpm_range(&tps[..1], 40000.0), (120.0, 120.0, 120.0));
    }

    #[test]
    fn star_pop_scale() {
        // 2.5 stars: two full stars and a half one (min 0.5 + 0.08), rest empty; star 0 pops 130 ms after the panel appears
        let s = |j: usize, stars: f64| {
            let rem = stars.min(10.0) - j as f64;
            if rem <= 0.0 {
                0.0
            } else {
                0.6 * ((rem.min(1.0) + j as f64 * 0.04) as f32).max(0.5)
            }
        };
        assert_eq!(s(0, 2.5), 0.6);
        assert!((s(2, 2.5) - 0.6 * 0.58).abs() < 1e-6);
        assert_eq!(s(3, 2.5), 0.0);
        assert_eq!(out_back(0.0), 0.0);
    }

    #[test]
    fn play_mode_picks_stars_and_grade() {
        let mut d = Diff {
            stars_by: [Some(5.0), Some(3.0), None, None],
            grades: [3, 9, 9, 9],
            ..Default::default()
        };
        // an osu! map plays in the selected mode (convert); its grade is the selected mode's
        d.set_play_mode(1);
        assert_eq!((d.app_mode, d.stars, d.grade), (1, Some(3.0), 9));
        d.set_play_mode(0);
        assert_eq!((d.app_mode, d.stars, d.grade), (0, Some(5.0), 3));
        // a taiko map stays taiko in osu! mode (stars from its own mode), the grade still follows the selected mode
        let mut t = Diff {
            mode: 1,
            stars_by: [None, Some(4.0), None, None],
            grades: [9, 2, 9, 9],
            ..Default::default()
        };
        t.set_play_mode(0);
        assert_eq!((t.app_mode, t.stars, t.grade), (1, Some(4.0), 9));
    }

    fn map(folder: &str, file: &str, artist: &str, title: &str, stars: f64) -> Diff {
        Diff {
            path: PathBuf::from(format!("/s/{folder}/{file}.osu")),
            artist: artist.into(),
            title: title.into(),
            stars: Some(stars),
            grade: 9,
            ..Default::default()
        }
    }

    /// Selecting the last set while scrolled to the end of a long expanded set: the list shrinks, and the scroll must be clamped to the
    /// new range before aiming, or the aim's distance (from past the end) flings the list far up.
    #[test]
    fn collapsing_a_long_set_scrolls_only_to_the_new_selection() {
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let long: Vec<Diff> = (0..30)
            .map(|d| map("a", &d.to_string(), "", "Long", d as f64))
            .collect();
        let sets = vec![
            vec![map("z", "0", "", "First", 1.0)],
            long,
            vec![map("b", "1", "", "Zulu", 1.0)],
        ];
        let mut s = SongSelect::new(sets, &skin, &b, 1).unwrap();
        let mut t = 0.0;
        let mut step = |s: &mut SongSelect| {
            t += 16.0;
            s.update(t, (900.0, 300.0), 0, 0.0, &[], (1280, 720), false);
        };
        for _ in 0..200 {
            step(&mut s)
        }
        s.scroll = 1e6;
        step(&mut s);
        s.select((2, 0), &mut vec![], &mut Action::None);
        for _ in 0..200 {
            step(&mut s)
        }
        // rows: First, Long, Last's difficulty (an expanded row after a closed one: +10) at 200 + 10 + 2·48
        assert!((s.scroll - (306.0 - 220.0)).abs() < 2.0, "got {}", s.scroll);
    }

    /// Online: Global asks for the map's leaderboard 400 ms after it's selected, the reply's rows and personal best show; not
    /// connected, the ranking falls back to Local.
    #[test]
    fn online_leaderboard_is_requested_and_shown() {
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut s =
            SongSelect::new(vec![vec![map("a", "1", "", "Alpha", 2.0)]], &skin, &b, 0).unwrap();
        (s.connected, s.rank) = (true, "Top".into());
        let mut t = 0.0;
        let mut step = |s: &mut SongSelect| {
            t += 100.0;
            s.update(t, (0.0, 0.0), 0, 0.0, &[], (1280, 720), false);
            t
        };
        for _ in 0..4 {
            step(&mut s);
            assert!(s.score_request.is_none())
        }
        step(&mut s);
        let (token, q) = s.score_request.take().expect("asked for after 400 ms");
        assert!(
            q.starts_with("/web/osu-osz2-getscores.php?s=0&vv=4&v=1&c=")
                && q.contains("&f=1.osu&m=0&"),
            "{q}"
        );
        let body = "2|false|1|2|50|0||false\n0\nA - B\n9.0\n9|me|10|1|0|0|1|0|0|0|0|0|3|20|0|1\n1|bob|90|5|0|0|5|0|0|0|1|0|5|1|0|1\n";
        let now = step(&mut s);
        assert_eq!(s.online_scores(now, token, Some(body)), (true, None));
        // the map takes the reply's status, ids and title string
        let d = s.selected().unwrap();
        assert_eq!(
            (d.status, d.ids[0], d.ids[1], d.title_font.as_str()),
            (4, 1, 2, "A - B")
        );
        assert_eq!(
            (s.scores.len(), s.score_info.clone(), s.spinner.0),
            (1, vec![(5, 1)], false)
        );
        assert_eq!(
            s.score(PERSONAL_BEST).map(|x| x.player.as_str()),
            Some("me")
        );
        // drawn: rows and the personal best with its "#20 of 50"
        let sp = crate::skinned::Sprites::load(&skin).unwrap();
        let cv = s.draw(now + 1000.0, (1280, 720), &sp);
        assert!(
            s.text.keys().any(|k| k.1 == "#20 of 50"),
            "{}",
            cv.cmds.len()
        );
        // hovering the personal best's row and clicking it shows that score
        let at = (100.0 * 1.5, 397.0 * 1.5);
        s.update(now + 1100.0, at, 0, 0.0, &[], (1280, 720), false);
        s.update(now + 1200.0, at, 1, 0.0, &[], (1280, 720), false);
        assert_eq!(
            s.update(now + 1300.0, at, 0, 0.0, &[], (1280, 720), false)
                .1,
            Action::Score(PERSONAL_BEST)
        );
        // a stale reply is ignored; Friends lists your own best among them
        assert_eq!(s.online_scores(now, token, Some("")), (true, None));
        s.rank = "Friends".into();
        s.supporter = true;
        s.show_scores(now, true);
        assert_eq!(s.score_info, vec![(5, 1), (3, 2)]);
        // disconnected: Local again
        s.connected = false;
        s.show_scores(now, false);
        assert_eq!(
            (
                s.rank.as_str(),
                s.scores.len(),
                s.personal.is_none(),
                s.status_icon.map(|i| i.0)
            ),
            ("Local", 0, true, Some(0))
        );
    }

    /// The update icon: hovering and clicking asks for the update; once it finished the map reads its new file again (no ratings,
    /// osu!.db's data kept) and collections follow its new MD5.
    #[test]
    fn update_icon_updates_the_map() {
        let dir = std::env::temp_dir().join(format!("osm-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.osu");
        std::fs::write(&path, "osu file format v14\n[Metadata]\nTitle:Old\n").unwrap();
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut d = read_diff(&dir, &path, None).unwrap();
        (d.md5, d.grades, d.stars_by[0]) = ("old".into(), [3, 9, 9, 9], Some(4.0));
        let mut s = SongSelect::new(vec![vec![d]], &skin, &b, 0).unwrap();
        s.collections = vec![("c".into(), vec!["x".into(), "old".into()])];
        let step = |s: &mut SongSelect, t: f64, btn: i32| {
            s.update(
                t,
                (118.0 * 1.5, 200.0 * 1.5),
                btn,
                0.0,
                &[],
                (1280, 720),
                false,
            )
            .1
        };
        step(&mut s, 100.0, 0);
        s.status_icon = Some((4, 100.0));
        step(&mut s, 600.0, 0);
        assert_eq!(step(&mut s, 616.0, 1), Action::UpdateMap);
        s.update_started(620.0);
        step(&mut s, 640.0, 0);
        assert_ne!(step(&mut s, 656.0, 1), Action::UpdateMap);
        std::fs::write(&path, "osu file format v14\n[Metadata]\nTitle:New\n").unwrap();
        assert!(s.update_finished(700.0, &path, read_diff(&dir, &path, None)));
        let d = s.selected().unwrap();
        assert_eq!(
            (d.title.as_str(), d.grades[0], d.stars_by[0], d.reread),
            ("New", 3, None, true)
        );
        assert_eq!(s.collections[0].1, vec!["x".to_string(), d.md5.clone()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A reply's online offset replaces the map's; when it changes while you have your own offset, yours is reset and that's said.
    #[test]
    fn reply_offsets_and_licence() {
        let mut d = map("a", "1", "Ar", "Ti", 1.0);
        d.offsets = (5, 0);
        let b = crate::leaderboard::Board {
            offset: Some(10),
            licence: Some("CC".into()),
            ..Default::default()
        };
        assert_eq!(
            apply_reply(&mut d, &b).as_deref(),
            Some("New online offset available.  Adjusting overall local offset from 5 to 10.")
        );
        assert_eq!(
            (d.offsets, d.display_title_full(false).as_str()),
            ((0, 10), "Ar - Ti (CC)")
        );
        assert_eq!(apply_reply(&mut d, &b), None);
    }

    /// The personal best's date fills an empty last played date, never replaces one.
    #[test]
    fn reply_dates_a_never_played_map() {
        let mut d = map("a", "1", "Ar", "Ti", 1.0);
        let mut b = crate::leaderboard::Board::default();
        apply_reply(&mut d, &b);
        assert_eq!(d.last_played, 0);
        for ticks in [TICKS_1999, TICKS_1999 + 1] {
            b.personal = Some(crate::leaderboard::Entry {
                score: osm_db::Score {
                    timestamp_ticks: ticks,
                    ..Default::default()
                },
                user_id: 1,
                rank: 1,
                has_replay: false,
            });
            apply_reply(&mut d, &b);
            assert_eq!(d.last_played, TICKS_1999);
        }
    }

    #[test]
    fn grouping_and_sorting_follow_stable() {
        let l = |k: &str| {
            if k == "BeatmapTreeManager_MonthsAgo" {
                "{0} month(s) ago".to_string()
            } else {
                k.to_string()
            }
        };
        let names = |g: Vec<(Option<String>, Vec<&Diff>)>| {
            g.into_iter()
                .map(|(n, v)| {
                    (
                        n.unwrap_or_default(),
                        v.iter().map(|d| d.title.clone()).collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let ms = [
            map("a", "1", "xi", "t1", 0.5),
            map("b", "1", "4", "t2", 1.0),
            map("c", "1", "ß", "t3", 2.5),
            map("d", "1", "", "t4", 10.5),
            map("e", "1", "Zed", "t5", 11.0),
        ];
        let all: Vec<&Diff> = ms.iter().collect();
        // first letter: digits → 0-9, A-Z, anything else (ß, empty) → Other; empty groups dropped
        assert_eq!(
            names(group_maps("Artist", all.clone(), &all, &l, &[], "", 0, 0)),
            [
                ("0-9".into(), vec!["t2".into()]),
                ("X".into(), vec!["t1".into()]),
                ("Z".into(), vec!["t5".into()]),
                (
                    "BeatmapTreeManager_Other".into(),
                    vec!["t3".into(), "t4".into()]
                )
            ]
        );
        // stars: [n, n + 1) per group, 10.5 is "10 Stars", 11+ above
        let g = names(group_maps(
            "Difficulty",
            all.clone(),
            &all,
            &l,
            &[],
            "",
            0,
            0,
        ));
        assert_eq!(
            g.iter().map(|e| e.0.as_str()).collect::<Vec<_>>(),
            [
                "Below 1 star",
                "1 Star",
                "2 Stars",
                "10 Stars",
                "Above 10 stars"
            ]
        );
        // dates: 3 days → Last Week, 40 days → 2 months, before 1999 → Never
        let now = TICKS_1999 + 1000 * 864_000_000_000;
        let mut dated = [
            map("a", "1", "", "recent", 1.0),
            map("b", "1", "", "old", 1.0),
            map("c", "1", "", "never", 1.0),
        ];
        (dated[0].date, dated[1].date) = (now - 3 * 864_000_000_000, now - 40 * 864_000_000_000);
        let d: Vec<&Diff> = dated.iter().collect();
        assert_eq!(
            names(group_maps("Date", d.clone(), &d, &l, &[], "", now, 0))
                .into_iter()
                .map(|e| e.0)
                .collect::<Vec<_>>(),
            [
                "BeatmapTreeManager_LastWeek",
                "2 month(s) ago",
                "BeatmapTreeManager_Never"
            ]
        );
        // collections look maps up by MD5 in their own order
        let mut c = [map("a", "1", "", "one", 1.0), map("b", "1", "", "two", 1.0)];
        (c[0].md5, c[1].md5) = ("m1".into(), "m2".into());
        let cv: Vec<&Diff> = c.iter().collect();
        let cols = [
            (
                "z".to_string(),
                vec!["m2".to_string(), "m1".into(), "gone".into()],
            ),
            ("a".into(), vec![]),
        ];
        assert_eq!(
            names(group_maps("Collection", vec![], &cv, &l, &cols, "", 0, 0)),
            [("z".into(), vec!["two".into(), "one".into()])]
        );
        // rank: unplayed (N) before XH; ties by folder then file name
        let (mut x, n) = (map("b", "1", "", "", 1.0), map("a", "1", "", "", 1.0));
        x.grade = 0;
        assert_eq!(cmp_maps(&n, &x, "Rank", 0), std::cmp::Ordering::Less);
        assert_eq!(
            cmp_maps(
                &map("a", "2", "", "t", 1.0),
                &map("a", "10", "", "t", 1.0),
                "Title",
                0
            ),
            std::cmp::Ordering::Greater
        );
    }

    #[test]
    fn culture_compare_follows_nls() {
        use std::cmp::Ordering::*;
        let lt = |a: &str, b: &str| assert_eq!(cmp_text(a, b), Less, "{a:?} < {b:?}");
        // symbols before digits before letters; digits are not numbers
        lt("~x", "0");
        lt("_a", "!a");
        lt("10", "9");
        lt("9", "a");
        lt("★", "a");
        // case and accents only break ties, lowercase and plain first
        lt("apple", "Zebra");
        lt("a", "A");
        lt("resume", "résumé");
        lt("résumé", "resumf");
        lt("École", "ecolf");
        // hyphen / apostrophe weigh nothing until the rest ties
        lt("coop", "co-op");
        lt("co-op", "copa");
        lt("dont", "don't");
        // ligatures expand, fullwidth is its narrow letter
        lt("strasse", "straße");
        lt("strasse", "strasz");
        lt("straße", "strasz");
        lt("Ａ", "b");
        assert_eq!(cmp_text("same", "same"), Equal);
    }

    #[test]
    fn dropdown_picks_on_release_and_ranking_rules() {
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let mut s =
            SongSelect::new(vec![vec![map("a", "1", "", "Alpha", 2.0)]], &skin, &b, 0).unwrap();
        let (w, h) = (1280usize, 720usize);
        let r = h as f32 / 480.0;
        let mut t = 0.0;
        let mut step = |s: &mut SongSelect, at: (f32, f32), btn: i32| {
            t += 16.0;
            s.update(t, (at.0 * r, at.1 * r), btn, 0.0, &[], (w, h), false)
        };
        step(&mut s, (0.0, 0.0), 0);
        assert_eq!(s.rank, "Local");
        // open the Sort list, wait for the rows, press "By Artist" (row 0): nothing until the release
        let (x, y, _) = s.drop_boxes(w as f32 / r, h as f32)[1];
        step(&mut s, (x + 5.0, y + 5.0), 1);
        step(&mut s, (x + 5.0, y + 5.0), 0);
        for _ in 0..30 {
            step(&mut s, (0.0, 0.0), 0);
        }
        let row = (x + 20.0, y + 16.5 + 8.0);
        step(&mut s, row, 1);
        assert_eq!((s.sort.as_str(), s.drop.is_some()), ("Title", true));
        let (snd, _) = step(&mut s, row, 0);
        assert_eq!((s.sort.as_str(), s.drop.is_some()), ("Artist", false));
        assert!(snd.contains(&"click-short-confirm"));
        // ranking offline: supporter-only → its message, then Global (picked again, a second confirm sound) → the log-in message, Local
        let mut snd = vec![];
        s.set_rank(0.0, 4, &mut snd);
        assert_eq!(
            (s.rank.as_str(), s.notice.take().as_deref(), snd.len()),
            ("Local", Some("SongSelection_NoNetworkConnection"), 1)
        );
        s.set_rank(0.0, 2, &mut snd);
        assert_eq!(
            (s.rank.as_str(), s.notice.take().as_deref()),
            ("Local", Some("SongSelection_NoNetworkConnection"))
        );
        // connected without supporter: supporter-only → Global, asked for at once
        s.connected = true;
        s.set_rank(s.prev_t, 4, &mut snd);
        assert_eq!(
            (
                s.rank.as_str(),
                s.notice.take().as_deref(),
                s.lb.retrieving(&s.lb_map().unwrap())
            ),
            ("Top", Some("SongSelection_NeedSupporter"), true)
        );
        assert!(s.spinner.0);
        s.connected = false;
        // a right click on a collection header asks for its menu
        s.collections = vec![("faves".into(), vec!["m".into()])];
        s.edit_selected(|d| d.md5 = "m".into());
        s.all[0][0].md5 = "m".into();
        s.set_group(s.prev_t, GROUPS[10].0);
        for _ in 0..60 {
            step(&mut s, (0.0, 0.0), 0);
        }
        let p = s.panels[&(HEAD, 0)];
        let at = (p.x + 30.0, p.y - s.scroll as f32);
        step(&mut s, at, 0);
        step(&mut s, at, 2);
        step(&mut s, at, 0);
        assert_eq!(s.collection_menu.take().as_deref(), Some("faves"));
        s.delete_collection(s.prev_t, "faves");
        assert!(s.groups.is_empty() && s.sets.is_empty());
    }

    #[test]
    fn deleted_maps_leave_and_the_selection_moves_to_a_neighbour() {
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let all = vec![
            vec![map("a", "1", "", "Alpha", 1.0)],
            vec![
                map("b", "easy", "", "Beta", 2.0),
                map("b", "hard", "", "Beta", 5.0),
                map("b", "insane", "", "Beta", 6.0),
            ],
            vec![map("c", "1", "", "Gamma", 3.0)],
        ];
        let mut s = SongSelect::new(all, &skin, &b, 0).unwrap();
        let p = |f: &str| PathBuf::from(format!("/s/{f}.osu"));
        let sel = |s: &SongSelect| s.selected().unwrap().path.clone();
        s.sel = s.locate(&p("b/hard"), None).unwrap();
        // one difficulty: the next panel of the same folder
        s.remove_maps(0.0, &[p("b/hard")]);
        assert_eq!(
            (sel(&s), s.all[1].len(), s.lb_at.is_nan()),
            (p("b/insane"), 2, true)
        );
        // the folder's last panel: the previous shown panel (same folder, so no recommended pick)
        s.remove_maps(0.0, &[p("b/insane")]);
        assert_eq!(sel(&s), p("b/easy"));
        // the whole set: walked panel by panel, landing on the previous set
        s.remove_maps(0.0, &[p("b/easy")]);
        assert_eq!((sel(&s), s.all.len()), (p("a/1"), 2));
        // the first panel: nothing before it, so the next
        s.remove_maps(0.0, &[p("a/1")]);
        assert_eq!(sel(&s), p("c/1"));
        assert_eq!(s.visible_maps(), 1);
    }

    /// Stable's single items: a collapsed panel that is its run's only map shows its difficulty name, icons and stars like an expanded one.
    #[test]
    fn single_map_panels_always_show_their_stars() {
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let all = vec![
            vec![
                map("a", "easy", "", "Alpha", 2.1),
                map("a", "hard", "", "Alpha", 5.3),
            ],
            vec![map("b", "x", "", "Beta", 2.7)],
            vec![
                map("c", "1", "", "Gamma", 3.0),
                map("c", "2", "", "Gamma", 4.0),
            ],
        ];
        let mut s = SongSelect::new(all, &skin, &b, 0).unwrap();
        // a expanded (selected); b a single map; c a collapsed set of two
        assert_eq!(s.rows(), [(0, Some(0)), (0, Some(1)), (1, None), (2, None)]);
        assert_eq!(
            s.rows()
                .into_iter()
                .map(|k| s.extras(k))
                .collect::<Vec<_>>(),
            [true, true, true, false]
        );
        s.update(16.0, (0.0, 0.0), 0, 0.0, &[], (1280, 720), false);
        assert!(
            !s.panels[&s.pk((1, None))].exp.is_nan() && s.panels[&s.pk((2, None))].exp.is_nan()
        );
    }

    /// A thumbnail turns white over 300 ms when its set expands and back to (50,50,50) when it collapses, from wherever it was.
    #[test]
    fn thumbnail_tint_fades_both_ways() {
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let all = vec![
            vec![
                map("a", "easy", "", "Alpha", 2.1),
                map("a", "hard", "", "Alpha", 5.3),
            ],
            vec![map("b", "x", "", "Beta", 2.7)],
        ];
        let mut s = SongSelect::new(all, &skin, &b, 0).unwrap();
        s.update(0.0, (0.0, 0.0), 0, 0.0, &[], (1280, 720), false);
        let head = s.pk((0, Some(0)));
        assert_eq!(
            (s.panels[&head].open, tint_at(s.panels[&head].tint, 150.0)),
            (0.0, 152.5)
        );
        // collapsed 150 ms in: from half-lit back down
        s.select((1, 0), &mut vec![], &mut Action::None);
        s.update(150.0, (0.0, 0.0), 0, 0.0, &[], (1280, 720), false);
        let p = s.panels[&head];
        assert!(p.open.is_nan());
        assert_eq!(
            (tint_at(p.tint, 150.0), tint_at(p.tint, 450.0)),
            (152.5, 50.0)
        );
    }

    #[test]
    fn groups_open_close_and_keep_the_selection() {
        let res: Vec<Resources> = osm_assets::builtin();
        let b: Vec<&Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: true,
        };
        let all = vec![
            vec![
                map("a", "easy", "", "Alpha", 2.1),
                map("a", "hard", "", "Alpha", 5.3),
            ],
            vec![map("b", "x", "", "Beta", 2.7)],
        ];
        let mut s = SongSelect::new(all, &skin, &b, 0).unwrap();
        let mut snd = vec![];
        // By Difficulty (also sorts by difficulty): "2 Stars" = [a/easy, b/x], "5 Stars" = [a/hard]; all closed, a/easy still selected
        s.set_group(0.0, GROUPS[5].0);
        assert_eq!(
            (s.sort.as_str(), s.groups.len(), s.rows()),
            ("Difficulty", 2, vec![(HEAD, None), (HEAD + 1, None)])
        );
        assert_eq!(s.selected().unwrap().path, PathBuf::from("/s/a/easy.osu"));
        assert_eq!(s.base_colour((HEAD, None)), HEAD_SEL);
        // a header toggles its group open; the selected map's set is expanded, the other collapsed
        s.toggle_group(0, &mut snd);
        assert_eq!(
            s.rows(),
            [(HEAD, None), (0, Some(0)), (1, None), (HEAD + 1, None)]
        );
        assert_eq!(
            (s.base_colour((HEAD, None)), s.group_count(0)),
            (HEAD_OPEN, 2)
        );
        // opening another closes it; that group's run of the same folder shows expanded too
        s.toggle_group(1, &mut snd);
        assert_eq!(s.rows(), [(HEAD, None), (HEAD + 1, None), (2, Some(0))]);
        assert_eq!(snd, ["!select-expand"; 2]);
        // selecting a map of a closed group opens it
        s.select((1, 0), &mut snd, &mut Action::None);
        assert!(s.is_open(0) && !s.is_open(1));
        // a sort change keeps the open group and the selection
        s.set_sort(0.0, 7);
        assert!(s.is_open(0) && s.selected().unwrap().path == Path::new("/s/b/x.osu"));
        // Enter on a header (keyboard cursor) toggles it
        s.cursor = Some((HEAD + 1, None));
        s.update(16.0, (0.0, 0.0), 0, 0.0, &['\n'], (1280, 720), false);
        assert!(s.is_open(1));
        // back to No Grouping (the sort stays Title): no headers
        s.set_group(32.0, GROUPS[0].0);
        assert_eq!(
            (s.groups.len(), s.rows()),
            (0, vec![(0, None), (1, Some(0))])
        );
        // by difficulty the folder splits into runs a/easy, b/x, a/hard
        s.set_sort(48.0, 4);
        assert_eq!(s.rows(), [(0, None), (1, Some(0)), (2, None)]);
    }
}

/// The top-left ranked-status icon (stable's `UpdateStatusIcon`): starts transparent on the ranked texture. Every update clears its
/// animations: ranked / qualified / loved pop (scale 0.92 → 1.4 → 1, 200 ms each, ease in), approved turns in (−0.4 rad → 0, scale
/// 1.4 → 1, 400 ms, ease out), not submitted fades out (500 ms) shrinking 1 → 0.8 (ease out); the rest keep their scale (0.8 stays
/// after a not-submitted map, as in stable). Not fading out: a new texture fades in from 0, the same one from its alpha, over 400 ms.
#[derive(Clone, Copy, Debug)]
struct TopIcon {
    tex: usize,
    at: f64,
    a0: f32,
    s0: f32,
    kind: u8,
}

// (kind 4: still, before the first update)
impl Default for TopIcon {
    fn default() -> Self {
        Self {
            tex: 0,
            at: f64::NEG_INFINITY,
            a0: 0.0,
            s0: 1.0,
            kind: 4,
        }
    }
}

impl TopIcon {
    /// (texture: ranked, approved, loved, unknown; alpha, scale, rotation) at `now`
    fn at(&self, now: f64) -> (usize, f32, f32, f32) {
        let t = |ms: f64| ((now - self.at) / ms).clamp(0.0, 1.0) as f32;
        let ease_in = |x: f32| x * x;
        let ease_out = |x: f32| x * (2.0 - x);
        let fade_in = self.a0 + (1.0 - self.a0) * t(400.0);
        match self.kind {
            1 => {
                let s = if now - self.at < 200.0 {
                    0.92 + 0.48 * ease_in(t(200.0))
                } else {
                    1.4 - 0.4 * ease_in(((now - self.at - 200.0) / 200.0).clamp(0.0, 1.0) as f32)
                };
                (self.tex, fade_in, s, 0.0)
            }
            2 => {
                let e = ease_out(t(400.0));
                (self.tex, fade_in, 1.4 - 0.4 * e, -0.4 * (1.0 - e))
            }
            3 => (
                self.tex,
                self.a0 * (1.0 - t(500.0)),
                1.0 - 0.2 * ease_out(t(500.0)),
                0.0,
            ),
            4 => (self.tex, self.a0, self.s0, 0.0),
            _ => (self.tex, fade_in, self.s0, 0.0),
        }
    }

    fn retarget(&mut self, status: i32, now: f64) {
        let (_, a, s, _) = self.at(now);
        let tex = match status {
            5 | 6 => 1,
            4 => 0,
            7 => 2,
            _ => 3,
        };
        let kind = match status {
            4 | 6 | 7 => 1,
            5 => 2,
            1 => 3,
            _ => 0,
        };
        *self = if kind == 3 {
            Self {
                tex: self.tex,
                at: now,
                a0: a,
                s0: s,
                kind,
            }
        } else {
            Self {
                tex,
                at: now,
                a0: if tex != self.tex { 0.0 } else { a },
                s0: s,
                kind,
            }
        };
    }
}

#[cfg(test)]
mod top_icon_tests {
    use super::TopIcon;
    #[test]
    fn status_icon_animates_like_stable() {
        let mut i = TopIcon::default();
        assert_eq!(i.at(0.0).1, 0.0, "starts transparent");
        i.retarget(4, 0.0);
        let (tex, a, s, _) = i.at(200.0);
        assert_eq!(tex, 0);
        assert!((a - 0.5).abs() < 1e-6 && (s - 1.4).abs() < 1e-6);
        assert_eq!(i.at(1000.0), (0, 1.0, 1.0, 0.0));
        // not submitted: same texture fades out, shrinking to 0.8, which the next unknown map keeps
        i.retarget(1, 1000.0);
        assert_eq!(i.at(1500.0), (0, 0.0, 0.8, 0.0));
        i.retarget(0, 1500.0);
        assert_eq!(i.at(1700.0), (3, 0.5, 0.8, 0.0));
        // approved turns in from −0.4 rad at 1.4
        i.retarget(5, 2000.0);
        assert_eq!(i.at(2000.0), (1, 0.0, 1.4, -0.4));
    }
}
