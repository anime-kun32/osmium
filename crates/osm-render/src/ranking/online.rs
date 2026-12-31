//! The ranking dialog's online part (stable's `RankingDialog` when signed in): the map rating stars, the user panel, "Loading
//! results...", the score submission's ranking charts and the medals it unlocked (`AchievementDialog`).
//! Dialog units: the dialog's own origin (content y 480 of the ranking screen), x from the left of the widescreen view (vw wide).
//! - Rating: `osu-rate.php?u&p&c` at creation. "ok" (and the play's mode is the map's): RankingDialog_RatingSuggestion, the stars fade in
//!   (star i: [T + 50i, T + 200i], ease out) blue (66,173,255), grow to 1.5 on hover (300 ms); hovered and lower stars white, others their
//!   picked colour or (35,162,255). A click picks a rating: stars above it black, the rest YellowGreen, and "Vote (N star[s])" (pButton
//!   140×24 YellowGreen at (vw/2 + 176, 369), flashing white 500 ms) sends `&v=N`: "Sending rating...", stars fade to their colours
//!   (500), the button hides (50); the answer's second line → RankingDialog_RatingResult + the stars. Otherwise "Rating is not available
//!   " + why, or with an average "This map has an average rating of X" and the stars: full ones (253,222,48), the partial one
//!   (253,183,43) at its fraction, fading in [T + 50i, T + 200i] while shrinking 1.5 → 1. The text is OrangeRed throughout.
//! - The submission (when the play went to the server): the user panel at (vw − 510, 60) and, until the results, "Loading results..." 22
//!   Centre (vw/2, 180), pulsing 1 → 1.1 → 1 every 2.4 s after an intro (scale 0 → 1.2 → 1), from the dialog's display.
//! - Results (`displayOnlineRanking`, the answer must start with "beatmapId"): the loading text fades out (500); the mode icon field 8
//!   Centre (100, 230) ×0.8 additive fading to 0.1 (2000) turning 0.1 rad (5000, out); headers 9 pt bold at y 170 from x = 3 + (vw − 640)/2 +
//!   100; the map line "{title} by {creator}\n{plays} plays since {MMM, yyyy} | {rate}% pass rate" 14 at (170, 301), centred lines,
//!   white α200; one row per chart line from y 180, 24 apart: name 11 bold Orange on (20,20,20) / (40,40,40), then rank, accuracy, max
//!   combo, ranked score, total score, pp. Cells fade to 0.9 over [T + 200 + (x + y − 150)/4, T + 200 + 2(x + y − 150)]; hovering a cell
//!   brings its row to 1 (100 ms, out) and borders the cell white, leaving fades it back to 0.9 (in).
//! - Medals ("achievements-new"): one dialog each (image `assets.<server>/medals/client/<name>[@2x].png`, cached as
//!   `Data/a/dynamic_sprite_<file>`): black α60 backdrop (fades in 300; opaque white back to it over 400 as the animation starts), "Loading a medal..." with the spinner until the image is
//!   there, then the medal animation with `medal-get`, particle bursts and the disc pulsing on the beat; a click once the name shows,
//!   Enter or Esc close it (180 ms fade).
use super::*;
use std::collections::VecDeque;

/// What the screen hands the dialog about the play and the map.
pub struct OnlineSetup {
    /// signed in (the rating check; no guest name box)
    pub logged_in: bool,
    /// the play went to the server (stable: its submission started); the server's answer when it is already in
    pub retrieval: bool,
    pub done: Option<String>,
    /// the add-favourite checkbox (a set id and a user name) and whether the map already is a favourite
    pub favourite: Option<bool>,
    /// for the charts: the map's display title, creator, full display title, play mode (0..3); the play's mode is the map's own;
    /// the map's status is ranked (4)
    pub title: String,
    pub creator: String,
    pub title_full: String,
    pub mode: u8,
    pub own_mode: bool,
    pub ranked: bool,
}

/// What the dialog asks of the screen.
#[derive(Debug, PartialEq)]
pub enum Out {
    /// send the vote (1..10)
    Vote(u8),
    OpenUrl(String),
    /// the user panel's stats (`User.Refresh`)
    RefreshStats,
    /// a #userlog line
    UserLog(String),
    /// the score's online id ("onlineScoreId")
    OnlineId(i64),
    /// a red notification for 5 s
    Notify(String),
    /// download this medal image file name (`<name>[@2x].png`)
    Medal(String),
    Sound(&'static str),
}

/// A pSprite transform of one value: from → to over [t0, t1] with stable's easing.
#[derive(Clone, Copy, Debug)]
pub(super) struct Tw {
    from: f32,
    to: f32,
    t0: f64,
    t1: f64,
    e: i32,
}

impl Tw {
    pub(super) fn new(from: f32, to: f32, t0: f64, t1: f64, e: i32) -> Self {
        Self {
            from,
            to,
            t0,
            t1,
            e,
        }
    }
    fn at(&self, now: f64) -> f32 {
        if now <= self.t0 {
            return self.from;
        }
        if now >= self.t1 {
            return self.to;
        }
        osm_beatmap::storyboard::ease(
            self.e,
            now - self.t0,
            self.from as f64,
            (self.to - self.from) as f64,
            self.t1 - self.t0,
        ) as f32
    }
}

/// A property's transforms: before the first, its start; then the last one started.
#[derive(Clone, Debug, Default)]
pub(super) struct Track {
    tws: Vec<Tw>,
    base: f32,
    looped: Option<f64>,
}

impl Track {
    fn of(base: f32) -> Self {
        Self {
            tws: vec![],
            base,
            looped: None,
        }
    }
    fn add(mut self, tw: Tw) -> Self {
        self.tws.push(tw);
        self
    }
    /// replaces the transforms by one from the current value (pSprite's FadeTo / ScaleTo / FadeColour)
    fn to(&mut self, now: f64, to: f32, ms: f64, e: i32) {
        let v = self.at(now);
        self.tws = vec![Tw::new(v, to, now, now + ms, e)];
        self.looped = None
    }
    fn at(&self, now: f64) -> f32 {
        let now = match self.looped {
            Some(period) if !self.tws.is_empty() && now > self.tws[0].t0 => {
                self.tws[0].t0 + (now - self.tws[0].t0) % period
            }
            _ => now,
        };
        match self.tws.iter().rev().find(|t| now >= t.t0) {
            Some(t) => t.at(now),
            None => self.tws.first().map_or(self.base, |t| t.from),
        }
    }
}

/// A colour fading between two values (FadeColour), 0..255.
#[derive(Clone, Copy, Debug)]
struct Col {
    from: [f32; 3],
    to: [f32; 3],
    t0: f64,
    ms: f64,
}

impl Col {
    fn fixed(c: [f32; 3]) -> Self {
        Self {
            from: c,
            to: c,
            t0: f64::MIN,
            ms: 0.0,
        }
    }
    fn at(&self, now: f64) -> [f32; 3] {
        let k = if self.ms <= 0.0 {
            1.0
        } else {
            ((now - self.t0) / self.ms).clamp(0.0, 1.0) as f32
        };
        std::array::from_fn(|i| self.from[i] + (self.to[i] - self.from[i]) * k)
    }
    fn go(&mut self, now: f64, to: [f32; 3], ms: f64) {
        if to != self.to {
            *self = Col {
                from: self.at(now),
                to,
                t0: now,
                ms,
            }
        }
    }
}

const STAR_BLUE: [f32; 3] = [66.0, 173.0, 255.0];
const STAR_IDLE: [f32; 3] = [35.0, 162.0, 255.0];
const ORANGE_RED: [f32; 3] = [255.0, 69.0, 0.0];
const WHITE: [f32; 3] = [255.0; 3];
const BLACK: [f32; 3] = [0.0; 3];

#[derive(Clone)]
struct Star {
    col: Col,
    alpha: Track,
    scale: Track,
    hidden: bool,
    input: bool,
    hover: bool,
    picked: Option<[f32; 3]>,
}

/// One chart cell (`pText` with bounds and a background): its row (the hover tag), text lines, size, bold, colours, place (dialog
/// units), width; hover handlers; the click URL and tooltip.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Cell {
    pub row: usize,
    pub text: String,
    pub size: f32,
    pub bold: bool,
    pub rgb: [f32; 3],
    pub bg: Option<[f32; 4]>,
    pub shadow: bool,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub depth: f32,
    pub hover: bool,
    pub url: Option<String>,
    pub tip: Option<String>,
    /// fade 0 → 0.9 window
    pub fade: (f64, f64),
}

/// The results once shown: the cells, the mode icon's start, the map line, row alphas after a hover (row → track).
struct Results {
    cells: Vec<Cell>,
    t0: f64,
    info: Option<String>,
    rows: HashMap<usize, Track>,
    hovered: Option<usize>,
}

pub(super) struct Online {
    pub(super) panel: Option<crate::menu::UserPanel>,
    /// "Loading results..." (display-relative transforms until the results, then faded out from then)
    loading: Option<f64>,
    stars: Vec<Star>,
    accept: bool,
    user_rating: Option<u8>,
    pub(super) rating_rgb: [f32; 3],
    /// Vote button: (shown, since), flash start, hover (on, since)
    vote: Option<((bool, f64), f64, (bool, f64))>,
    pub(super) fav: Option<bool>,
    fav_press: Option<(f32, f32)>,
    results: Option<Results>,
    pub(super) out: Vec<Out>,
    did_refresh: bool,
    /// "onlineScoreId" of the overall chart
    online_id: Option<i64>,
    setup: OnlineSetup,
    /// the answer that was in before the dialog (shown with the first update)
    pending: Option<String>,
    mode_icon: Option<Sp>,
    bold: Option<fontdue::Font>,
    pub(super) medals: Medals,
}

impl Online {
    /// The skin changed: its sprites, keeping the state.
    pub(super) fn reskin(&mut self, skin: &SkinLookup, res: &[&Resources]) {
        let get = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        self.mode_icon = get(["mode-osu", "mode-taiko", "mode-fruits", "mode-mania"]
            [self.setup.mode.min(3) as usize]);
        if let Some(p) = &mut self.panel {
            *p = crate::menu::UserPanel::new(skin, res, p.pos)
        }
        (
            self.medals.disc,
            self.medals.spin,
            self.medals.masked,
            self.medals.particle,
        ) = (
            get("medal-disc"),
            get("medal-disc-spin"),
            get("medal-disc-spin-masked"),
            get("particle300"),
        );
    }
    pub(super) fn new(
        setup: OnlineSetup,
        skin: &SkinLookup,
        res: &[&Resources],
        panel_pos: (f32, f32),
    ) -> Self {
        let get = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let icon = get(
            ["mode-osu", "mode-taiko", "mode-fruits", "mode-mania"][setup.mode.min(3) as usize]
        );
        let bold = res
            .iter()
            .find_map(|r| r.bytes("Aller_Bd"))
            .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
        let star = Star {
            col: Col::fixed(WHITE),
            alpha: Track::of(0.0),
            scale: Track::of(1.0),
            hidden: false,
            input: false,
            hover: false,
            picked: None,
        };
        Self {
            panel: setup
                .retrieval
                .then(|| crate::menu::UserPanel::new(skin, res, panel_pos)),
            loading: None,
            stars: vec![star; 10],
            accept: false,
            user_rating: None,
            rating_rgb: ORANGE_RED,
            vote: None,
            fav: setup.favourite,
            fav_press: None,
            results: None,
            out: vec![],
            did_refresh: false,
            online_id: None,
            mode_icon: icon,
            bold,
            medals: Medals::new(skin, res),
            pending: setup.done.clone(),
            setup,
        }
    }
}

/// .NET's float custom formatting ("#,0" / "0.00"): the value to 7 significant digits first, then rounded half away from zero.
pub fn net_float(v: f32, decimals: usize, group: bool) -> String {
    let v7: f64 = format!("{:.6e}", v as f64).parse().unwrap_or(0.0);
    let scaled = (v7.abs() * 10f64.powi(decimals as i32) + 0.5 + 1e-9).floor();
    let int = (scaled / 10f64.powi(decimals as i32)).trunc() as u64;
    let frac = scaled as u64 - int * 10u64.pow(decimals as u32);
    let mut digits = int.to_string();
    if group {
        let b: Vec<char> = digits.chars().collect();
        digits = b.iter().enumerate().fold(String::new(), |mut s, (i, c)| {
            if i > 0 && (b.len() - i).is_multiple_of(3) {
                s.push(',')
            }
            s.push(*c);
            s
        })
    }
    let sign = if v7 < 0.0 && scaled > 0.0 { "-" } else { "" };
    if decimals > 0 {
        format!("{sign}{digits}.{frac:0>decimals$}")
    } else {
        format!("{sign}{digits}")
    }
}

/// A chart value's format: prefix, decimals, suffix.
#[derive(Clone, Copy)]
struct Fmt {
    pre: &'static str,
    dec: usize,
    suf: &'static str,
}

impl Fmt {
    fn show(&self, v: f32) -> String {
        format!(
            "{}{}{}",
            self.pre,
            net_float(v, self.dec, self.dec == 0),
            self.suf
        )
    }
}

/// .NET float.TryParse (Float | AllowThousands, invariant): None when it fails.
fn parse_float(s: Option<&String>) -> Option<f32> {
    s.and_then(|s| s.trim().replace(',', "").parse::<f32>().ok())
}

/// One chart line's "key:value|key:value" pairs (the first ':' splits; trimmed; empty pieces skipped).
pub fn chart_pairs(line: &str) -> HashMap<String, String> {
    line.split('|')
        .filter(|p| !p.is_empty())
        .filter_map(|p| {
            let i = p.find(':')?;
            Some((p[..i].trim().to_string(), p[i + 1..].trim().to_string()))
        })
        .collect()
}

const ROW_BG: [[f32; 3]; 2] = [[20.0; 3], [40.0; 3]];
const NEW_BG: [f32; 3] = [31.0, 175.0, 231.0];
const UP_BG: [f32; 3] = [103.0, 157.0, 17.0];
const DOWN_BG: [f32; 3] = [203.0, 35.0, 18.0];
const ORANGE: [f32; 3] = [255.0, 165.0, 0.0];
const GRAY: [f32; 3] = [128.0; 3];

/// The fade window of a cell at (x, y) for display time `t`.
fn fade(t: f64, x: f32, y: f32) -> (f64, f64) {
    let k = (x + y - 150.0) as f64;
    (t + 200.0 + (k / 4.0).trunc(), t + 200.0 + k * 2.0)
}

/// stable's `displayOnlineRanking` cells for the answer `body` at display time `t` (dialog units; `vw` the view width). Returns the cells,
/// the map line, the outputs (achievements, user log, online id) and whether reading it failed part way (stable's error message).
pub(super) fn build_results(
    body: &str,
    t: f64,
    vw: f32,
    s: &OnlineSetup,
    loc: &dyn Fn(&str) -> String,
) -> (Vec<Cell>, Option<String>, Vec<Out>, bool) {
    let mut cells = vec![];
    let mut outs = vec![];
    let x0 = 3.0 + ((vw - 640.0) / 2.0).trunc();
    // headers
    let mut x = x0 + 100.0;
    for (text, w) in [
        (loc("RankingDialog_Overall"), 69.0),
        (loc("RankingDialog_Accuracy"), 69.0),
        ("Max Combo".into(), 69.0),
        (loc("RankingDialog_RankedScore"), 109.0),
        (loc("RankingDialog_TotalScore"), 109.0),
        ("Performance".into(), 69.0),
    ] {
        cells.push(Cell {
            row: 0,
            text,
            size: 9.0,
            bold: true,
            rgb: WHITE,
            bg: None,
            shadow: false,
            x,
            y: 170.0,
            w,
            depth: 0.95,
            hover: false,
            url: None,
            tip: None,
            fade: fade(t, x, 170.0),
        });
        x += w + 1.0;
    }
    let lines: Vec<&str> = body.split('\n').collect();
    let info_pairs: HashMap<String, String> = lines[0]
        .split('|')
        .filter(|p| !p.is_empty() && !p.contains("error:"))
        .filter_map(|p| {
            let i = p.find(':')?;
            Some((p[..i].trim().to_string(), p[i + 1..].trim().to_string()))
        })
        .collect();
    let mut info = None;
    if !info_pairs.is_empty() {
        let read = || -> Option<String> {
            let date = info_pairs.get("approvedDate")?;
            let since = parse_date(date).map_or("unknown".to_string(), |(y, m)| {
                format!(
                    "{}, {y}",
                    [
                        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct",
                        "Nov", "Dec"
                    ][m - 1]
                )
            });
            let (passes, plays): (i32, i32) = (
                info_pairs.get("beatmapPasscount")?.trim().parse().ok()?,
                info_pairs.get("beatmapPlaycount")?.trim().parse().ok()?,
            );
            let rate = passes as f32 / plays as f32 * 100.0;
            // (int) of NaN / ∞ is int.MinValue on x86
            let rate = if rate.is_finite() {
                rate as i32
            } else {
                i32::MIN
            };
            Some(format!(
                "{} by {}\n{} | {}",
                s.title,
                s.creator,
                loc("RankingDialog_PlaysSince")
                    .replace("{0:#,0}", &net_float(plays as f32, 0, true))
                    .replace("{1}", &since),
                loc("RankingDialog_PassRate").replace("{0}", &rate.to_string())
            ))
        };
        match read() {
            Some(i) => info = Some(i),
            None => return (cells, None, outs, true),
        }
    }
    let mut y = 180.0;
    for (i, line) in lines.iter().enumerate().skip(1) {
        if line.is_empty() {
            continue;
        }
        let d = chart_pairs(line);
        if d.is_empty() {
            continue;
        }
        if let Some(a) = d.get("achievements-new").filter(|a| !a.is_empty()) {
            for m in a.split('/') {
                let p: Vec<&str> = m.split('+').collect();
                if p.len() < 3 {
                    return (cells, info, outs, true);
                }
                outs.push(Out::Medal(format!("{}+{}+{}", p[0], p[1], p[2])));
            }
        }
        let bg = ROW_BG[(i % 2 != 0) as usize];
        let Some(chart_id) = d.get("chartId") else {
            return (cells, info, outs, true);
        };
        let beatmap = chart_id == "beatmap";
        let mut x = x0;
        let Some(name) = d.get("chartName") else {
            return (cells, info, outs, true);
        };
        if let Some(end) = d.get("chartEndDate").filter(|e| !e.is_empty()) {
            let days = parse_day(end).map_or(0, |e| e - today());
            let n = name.split('\n').count() as f32;
            let tx = x + 2.0;
            cells.push(Cell {
                row: i,
                text: format!(
                    "({days}{})",
                    if days != 1 { " days left" } else { " day left" }
                ),
                size: 8.0,
                bold: false,
                rgb: WHITE,
                bg: None,
                shadow: false,
                x: tx,
                y: y + (n + 1.0) * 12.0,
                w: 95.0,
                depth: 0.951,
                hover: false,
                url: None,
                tip: None,
                fade: fade(t, x, y),
            });
        }
        let url = d.get("chartUrl").cloned();
        cells.push(Cell {
            row: i,
            text: format!("{name}\n "),
            size: 11.0,
            bold: true,
            rgb: ORANGE,
            bg: Some([bg[0], bg[1], bg[2], 255.0]),
            shadow: false,
            x,
            y,
            w: 99.0,
            depth: 0.95,
            hover: true,
            tip: url
                .as_ref()
                .map(|_| "Click to view this ranking on the site.".to_string()),
            url,
            fade: fade(t, x, y),
        });
        if chart_id == "overall" {
            if let Some(id) = d.get("onlineScoreId").and_then(|v| v.trim().parse().ok()) {
                outs.push(Out::OnlineId(id))
            }
        }
        x += 100.0;
        for (id, f, w, lower_better) in [
            (
                "rank",
                Fmt {
                    pre: "#",
                    dec: 0,
                    suf: "",
                },
                70.0,
                true,
            ),
            (
                "accuracy",
                Fmt {
                    pre: "",
                    dec: 2,
                    suf: "%",
                },
                70.0,
                false,
            ),
            (
                "maxCombo",
                Fmt {
                    pre: "",
                    dec: 0,
                    suf: "x",
                },
                70.0,
                false,
            ),
            (
                "rankedScore",
                Fmt {
                    pre: "",
                    dec: 0,
                    suf: "",
                },
                110.0,
                false,
            ),
            (
                "totalScore",
                Fmt {
                    pre: "",
                    dec: 0,
                    suf: "",
                },
                110.0,
                false,
            ),
            (
                "pp",
                Fmt {
                    pre: "",
                    dec: 0,
                    suf: "pp",
                },
                70.0,
                false,
            ),
        ] {
            let after = cell(
                &mut cells,
                &d,
                id,
                f,
                w,
                lower_better,
                beatmap,
                i,
                bg,
                x,
                y,
                t,
                s,
            );
            if id == "rank" && beatmap {
                if let Some((a, b)) = after {
                    if a <= 100.0 && (b == 0.0 || a <= b) {
                        outs.push(Out::UserLog(
                            loc("Userlog_TopRank")
                                .replace("{0}", &a.to_string())
                                .replace("{1}", &s.title_full)
                                .replace("{2}", crate::select::MODE_NAMES[s.mode.min(3) as usize]),
                        ));
                    }
                }
            }
            x += w;
        }
        y += 24.0;
    }
    (cells, info, outs, false)
}

/// One value cell (stable's chart entry); returns (after, before) when the chart has the value.
#[allow(clippy::too_many_arguments)]
fn cell(
    cells: &mut Vec<Cell>,
    d: &HashMap<String, String>,
    id: &str,
    f: Fmt,
    w: f32,
    lower_better: bool,
    beatmap: bool,
    row: usize,
    bg: [f32; 3],
    x: f32,
    y: f32,
    t: f64,
    s: &OnlineSetup,
) -> Option<(f32, f32)> {
    let plain = |text: String, rgb, bg: [f32; 3], shadow| Cell {
        row,
        text,
        size: 11.0,
        bold: false,
        rgb,
        bg: Some([bg[0], bg[1], bg[2], 255.0]),
        shadow,
        x,
        y,
        w: w - 1.0,
        depth: 0.95,
        hover: true,
        url: None,
        tip: None,
        fade: fade(t, x, y),
    };
    let mut res = None;
    if d.contains_key(&format!("{id}After")) {
        let (a, b) = (
            parse_float(d.get(&format!("{id}After"))),
            parse_float(d.get(&format!("{id}Before"))),
        );
        let (after, before) = (a.unwrap_or(0.0), b.unwrap_or(0.0));
        let has_before = (id == "pp" && b.is_some()) || before > 0.0;
        let has_after = (id == "pp" && a.is_some()) || after > 0.0;
        let better = (after > before) == !lower_better;
        let change = ((after - before) as f64 * 100.0).round() as f32 / 100.0;
        if !has_before && has_after {
            cells.push(plain(
                format!("{}\nnew!", f.show(after)),
                WHITE,
                if change == 0.0 { bg } else { NEW_BG },
                change != 0.0,
            ));
        } else if better || !beatmap {
            let second = if change != 0.0 {
                format!(
                    "({}{})",
                    if better { "+" } else { "-" },
                    f.show(change.abs())
                )
            } else {
                "-".into()
            };
            cells.push(plain(
                format!("{}\n{second}", f.show(after)),
                WHITE,
                if change == 0.0 {
                    bg
                } else if better {
                    UP_BG
                } else {
                    DOWN_BG
                },
                false,
            ));
        } else {
            cells.push(Cell {
                row,
                text: format!(
                    "your best: {}",
                    if has_before {
                        f.show(before)
                    } else {
                        "-".into()
                    }
                ),
                size: 8.0,
                bold: false,
                rgb: WHITE,
                bg: None,
                shadow: false,
                x: x + 2.0,
                y: y + 12.0,
                w: w - 5.0,
                depth: 0.951,
                hover: false,
                url: None,
                tip: None,
                fade: fade(t, x, y),
            });
            cells.push(plain(
                format!("{}\n ", if has_after { f.show(after) } else { "-".into() }),
                GRAY,
                bg,
                false,
            ));
        }
        res = Some((after, before));
    } else {
        cells.push(plain("-\n ".into(), GRAY, bg, false));
    }
    // a beatmap chart's empty pp: why
    if id == "pp" && beatmap && d.get("ppAfter").is_some_and(|v| v.is_empty()) {
        let last = cells.last_mut().unwrap();
        if !s.ranked {
            last.tip = Some("pp is only awarded for playing ranked beatmaps.".into())
        } else {
            match (d.get("rankBefore"), d.get("rankAfter")) {
                (Some(b), _) if b == "0" => {
                    last.text = "...\n ".into();
                    last.tip = Some("The pp value for this score is still calculating, check your profile later!".into())
                }
                (Some(b), Some(a)) => {
                    if let (Ok(b), Ok(a)) = (b.trim().parse::<i32>(), a.trim().parse::<i32>()) {
                        if b > a {
                            last.text = "...\n ".into();
                            last.tip = Some("The pp value for this score is still calculating, check your profile later!".into())
                        } else {
                            last.tip =
                                Some("Your previous score was higher, so no pp was awarded.".into())
                        }
                    }
                }
                _ => {}
            }
        }
    }
    res
}

/// (year, month) of a date as .NET's DateTime.TryParse reads the server's ("2021-01-31 12:00:00", "2021-01-31").
fn parse_date(s: &str) -> Option<(i32, usize)> {
    let d = s.trim().split([' ', 'T']).next()?;
    let p: Vec<&str> = d.split(['-', '/']).collect();
    let (y, m): (i32, usize) = (p.first()?.parse().ok()?, p.get(1)?.parse().ok()?);
    (1..=12).contains(&m).then_some((y, m))
}

/// Days since 1970 of a date (for "(N days left)").
fn parse_day(s: &str) -> Option<i64> {
    let d = s.trim().split([' ', 'T']).next()?;
    let p: Vec<i64> = d
        .split(['-', '/'])
        .map(|v| v.parse().ok())
        .collect::<Option<_>>()?;
    let (y, m, d) = (*p.first()?, *p.get(1)?, *p.get(2)?);
    // days from civil (Howard Hinnant)
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    Some(era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468)
}

/// Today (local date) in days since 1970.
fn today() -> i64 {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    (t + super::local_offset_secs(t)).div_euclid(86400)
}

impl Ranking {
    fn on(&mut self) -> Option<&mut Online> {
        self.dialog.as_mut().and_then(|d| d.net.as_mut())
    }

    /// The dialog's outputs since the last call.
    pub fn take_online(&mut self) -> Vec<Out> {
        self.on().map_or(vec![], |o| std::mem::take(&mut o.out))
    }

    /// The rating check's answer (`osu-rate.php` without a vote; None: it failed).
    pub fn rating_reply(&mut self, now: f64, body: Option<&str>) {
        let t = now;
        let Some(body) = body else { return };
        let Some(d) = self.dialog.as_mut() else {
            return;
        };
        let suggestion = d.loc_get("RankingDialog_RatingSuggestion");
        let RankDialog {
            net: online,
            rating,
            ..
        } = d;
        let Some(o) = online.as_mut() else { return };
        let lines: Vec<&str> = body.split('\n').collect();
        o.accept = lines[0] == "ok";
        if o.accept && o.setup.own_mode {
            *rating = suggestion;
            for (i, s) in o.stars.iter_mut().enumerate() {
                s.col.go(t, STAR_BLUE, 100.0);
                s.alpha = Track::of(0.0).add(Tw::new(
                    0.0,
                    1.0,
                    t + 50.0 * i as f64,
                    t + 200.0 * i as f64,
                    1,
                ));
                s.input = true;
            }
            return;
        }
        *rating = "Rating is not available ".into();
        match lines[0] {
            "auth fail" => *rating += "because you are not logged in.",
            "no exist" => *rating += "because this beatmap has not been submitted yet.",
            "not ranked" => *rating += "because this beatmap is not a ranked map.",
            _ => {}
        }
        if lines.len() > 1 {
            if let Ok(v) = lines[1].trim().parse::<f32>() {
                show_rating(&mut o.stars, v, t);
                *rating = format!("This map has an average rating of {}", net_round2(v as f64));
            }
        }
        o.rating_rgb = ORANGE_RED;
    }

    /// The vote's answer: the text after its first line break is the new average.
    pub fn vote_reply(&mut self, now: f64, body: Option<&str>) {
        let Some(body) = body else { return };
        let text = match body.find('\n') {
            Some(i) if i > 0 => &body[i + 1..],
            _ => body,
        };
        let Some(d) = self.dialog.as_mut() else {
            return;
        };
        d.rating = d.loc_get("RankingDialog_RatingResult").replace("{0}", text);
        let Some(o) = d.net.as_mut() else { return };
        if let Ok(v) = text.trim().parse::<f32>() {
            show_rating(&mut o.stars, v, now)
        }
    }

    /// The submission is through (stable's SubmissionComplete): the results show from the answer.
    pub fn submission_done(&mut self, now: f64, body: Option<&str>, vw: f32) {
        let Some(d) = self.dialog.as_mut() else {
            return;
        };
        let loc = d.loc.clone();
        let l = |k: &str| loc.get(k).cloned().unwrap_or_else(|| k.to_string());
        let Some(o) = d.net.as_mut() else { return };
        if o.results.is_some() {
            return;
        }
        let Some(body) = body.filter(|b| b.starts_with("beatmapId")) else {
            return;
        };
        if !o.did_refresh {
            o.out.push(Out::RefreshStats);
            o.did_refresh = true
        }
        o.loading = Some(now);
        let (cells, info, outs, failed) = build_results(body, now, vw, &o.setup, &l);
        for out in outs {
            match out {
                Out::Medal(m) => o.medals.queue(m, &mut o.out),
                Out::OnlineId(id) => o.online_id = Some(id),
                other => o.out.push(other),
            }
        }
        if failed {
            o.out.push(Out::Notify("An error occurred when displaying the new ranking screen!\nThis has been reported and will be fixed soon!".into()))
        }
        o.results = Some(Results {
            cells,
            t0: now,
            info,
            rows: HashMap::new(),
            hovered: None,
        });
    }

    /// A medal image (None: its download failed).
    pub fn medal_image(&mut self, now: f64, file: &str, img: Option<Image>) {
        if let Some(o) = self.on() {
            o.medals.image(now, file, img, &mut o.out)
        }
    }

    /// The answer that arrived before the dialog, shown now.
    pub(super) fn online_pending(&mut self, now: f64, vw: f32) {
        if let Some(b) = self.on().and_then(|o| o.pending.take()) {
            self.submission_done(now, Some(&b), vw)
        }
    }

    /// The hovered online element's tooltip.
    pub fn online_tooltip(&self) -> Option<String> {
        let o = self.dialog.as_ref()?.net.as_ref()?;
        let r = o.results.as_ref()?;
        r.cells.get(r.hovered?)?.tip.clone()
    }

    /// The score's online id from the results.
    pub fn online_score_id(&self) -> Option<i64> {
        self.dialog.as_ref()?.net.as_ref()?.online_id
    }

    /// The favourite checkbox's choice on leaving: (checked, it was already a favourite).
    pub fn favourite_choice(&self) -> Option<bool> {
        self.dialog.as_ref()?.net.as_ref()?.fav
    }

    /// A medal dialog is open (it takes all input).
    pub fn medal_open(&self) -> bool {
        self.dialog
            .as_ref()
            .and_then(|d| d.net.as_ref())
            .is_some_and(|o| o.medals.open())
    }

    /// A shown medal dialog's backdrop alpha (0..1): with Shaders stable's dialogs add a bloom pass at it.
    pub fn medal_bloom(&self, now: f64) -> Option<f32> {
        let m = self.dialog.as_ref()?.net.as_ref()?.medals.cur.as_ref()?;
        let a = ((now - m.shown) / 300.0).clamp(0.0, 1.0) as f32
            * m.closing
                .map_or(1.0, |c| 1.0 - ((now - c) / 180.0).clamp(0.0, 1.0) as f32);
        (a > 0.0).then_some(a)
    }

    /// stable's dialog closes only once every medal has been shown.
    pub fn medals_seen(&self) -> bool {
        self.dialog
            .as_ref()
            .and_then(|d| d.net.as_ref())
            .is_none_or(|o| o.medals.all_seen())
    }

    /// Online input (dialog units: `m` virtual mouse, `y0` the dialog's top on screen). Returns whether the press was taken.
    pub(super) fn online_update(
        &mut self,
        now: f64,
        m: (f32, f32),
        y0: f32,
        press: bool,
        release: bool,
        keys: &[char],
        vw: f32,
        sounds: &mut Vec<&'static str>,
    ) -> bool {
        let Some(d) = self.dialog.as_mut() else {
            return false;
        };
        let star_sp = d.star.clone();
        let fav_label = d.loc_get("RankingDialog_AddOnlineFavourite");
        let sending = d.loc_get("RankingDialog_SendingRating");
        let RankDialog {
            net: online,
            rating: rating_text,
            ..
        } = d;
        let Some(o) = online.as_mut() else {
            return false;
        };
        // a medal dialog eats everything
        if o.medals.open() {
            o.medals.update(now, press, keys, &mut o.out);
            return true;
        }
        let mut took = false;
        let dm = (m.0, m.1 - y0);
        // stars: hover (scale 1 → 1.5 over 300, back the same), click picks
        let (sw, sh) = star_sp.as_ref().map_or((32.0, 32.0), |s| {
            (
                s.img.w as f32 / s.scale as f32 * 0.625,
                s.img.h as f32 / s.scale as f32 * 0.625,
            )
        });
        let mut hovered = None;
        for i in 0..10 {
            let (cx, cy) = (vw / 2.0 - 144.0 + 32.0 * i as f32, 380.0);
            let s = &mut o.stars[i];
            let on = s.input && (dm.0 - cx).abs() < sw / 2.0 && (dm.1 - cy).abs() < sh / 2.0;
            if on != s.hover {
                s.hover = on;
                s.scale.to(now, if on { 1.5 } else { 1.0 }, 300.0, 1)
            }
            if on {
                hovered = Some(i)
            }
        }
        if let Some(i) = hovered.filter(|_| press) {
            took = true;
            let rating = i as u8 + 1;
            o.user_rating = Some(rating);
            for (j, s) in o.stars.iter_mut().enumerate() {
                s.picked = Some(if j as u8 + 1 > rating {
                    BLACK
                } else {
                    [154.0, 205.0, 50.0]
                });
                if s.scale.at(now) > 1.0 {
                    s.scale.to(now, 1.0, 500.0, 0)
                }
            }
            o.vote = Some((
                (true, o.vote.map_or(now, |v| v.0 .1)),
                now,
                o.vote.map_or((false, f64::MIN), |v| v.2),
            ));
        }
        if o.accept {
            let num = hovered.map_or(-1, |i| i as i32);
            for (j, s) in o.stars.iter_mut().enumerate() {
                let c = if j as i32 <= num {
                    WHITE
                } else {
                    s.picked.unwrap_or(STAR_IDLE)
                };
                s.col.go(now, c, 100.0);
            }
        }
        // the Vote button (140×24 at (vw/2 + 176, 369))
        if let Some(((shown, _), _, hov)) = o.vote.as_mut() {
            let (bx, by) = (vw / 2.0 + 176.0, 369.0);
            let on = *shown && dm.0 >= bx && dm.0 < bx + 140.0 && dm.1 >= by && dm.1 < by + 24.0;
            if on != hov.0 {
                *hov = (on, now);
                if on {
                    sounds.push("click-short")
                }
            }
            if on && press {
                took = true
            }
            let on = on && release;
            // pButton clicks on release
            if on {
                sounds.push("click-short-confirm");
                let rating = o.user_rating.unwrap_or(1);
                o.out.push(Out::Vote(rating));
                o.accept = false;
                for (j, s) in o.stars.iter_mut().enumerate() {
                    s.input = false;
                    s.col.go(
                        now,
                        if j as u8 + 1 > rating {
                            BLACK
                        } else {
                            [154.0, 205.0, 50.0]
                        },
                        500.0,
                    );
                    if s.scale.at(now) > 1.0 {
                        s.scale.to(now, 1.0, 500.0, 0)
                    }
                }
                o.vote.as_mut().unwrap().0 = (false, now);
                *rating_text = sending;
                took = true;
            }
        }
        // favourite checkbox (circle at (vw − 152, 38), label to its right), click on release
        if let Some(c) = o.fav.as_mut() {
            let lw = 7.0 * fav_label.len() as f32;
            let on =
                dm.0 >= vw - 160.0 && dm.0 < vw - 160.0 + 14.0 + lw && (dm.1 - 38.0).abs() < 8.0;
            if press && on {
                o.fav_press = Some(m)
            }
            if release {
                if let Some(p) = o.fav_press.take() {
                    if on && (m.0 - p.0).hypot(m.1 - p.1) < 10.0 {
                        *c = !*c;
                        sounds.push(if *c { "!check-on" } else { "!check-off" })
                    }
                }
            }
        }
        // chart cells: hover brings the row up and borders the cell; a click opens its URL
        if let Some(r) = o.results.as_mut() {
            let hov = r.cells.iter().position(|c| {
                c.hover && dm.0 >= c.x && dm.0 < c.x + c.w && dm.1 >= c.y && dm.1 < c.y + 26.0
            });
            if hov != r.hovered {
                if let Some(old) = r.hovered {
                    let row = r.cells[old].row;
                    let t = r.rows.entry(row).or_insert_with(|| Track::of(0.9));
                    t.to(now, 0.9, 100.0, 2)
                }
                if let Some(new) = hov {
                    let row = r.cells[new].row;
                    let base = r.cells[new].fade;
                    let t = r.rows.entry(row).or_insert_with(|| {
                        Track::of(0.0).add(Tw::new(0.0, 0.9, base.0, base.1, 0))
                    });
                    t.to(now, 1.0, 100.0, 1);
                }
                r.hovered = hov;
            }
            if let Some(url) = hov.filter(|_| press).and_then(|i| r.cells[i].url.clone()) {
                o.out.push(Out::OpenUrl(url));
                took = true
            }
        }
        took
    }

    /// The online parts into the dialog's draw list (`y0`: the dialog's top on screen, virtual).
    pub(super) fn online_draw(
        &mut self,
        dl: &mut Vec<(f32, Cmd)>,
        now: f64,
        y0: f32,
        vw: f32,
        h: f32,
    ) {
        let r = h / 480.0;
        let created = self.created;
        let Some(d) = self.dialog.as_mut() else {
            return;
        };
        let star = d.star.clone();
        let caps = d.caps.clone();
        let loading_text = d.loc_get("RankingDialog_LoadingResults");
        let fav_label = d.loc_get("RankingDialog_AddOnlineFavourite");
        let check = [d.check[0].clone(), d.check[1].clone()];
        let Some(o) = d.net.as_mut() else { return };
        let loading_on = o.setup.retrieval && o.setup.done.is_none();
        // foreground stars (the black backgrounds are the offline part)
        if let Some(st) = &star {
            for (i, s) in o.stars.iter().enumerate() {
                if s.hidden {
                    continue;
                }
                let a = s.alpha.at(now);
                if a <= 0.0 {
                    continue;
                }
                let k = 0.625 * s.scale.at(now) / st.scale as f32 * r;
                let (w, hh) = (st.img.w as f32 * k, st.img.h as f32 * k);
                dl.push((
                    0.99,
                    Cmd::Sprite {
                        img: st.img.clone(),
                        cx: (vw / 2.0 - 144.0 + 32.0 * i as f32) * r,
                        cy: (y0 + 380.0) * r,
                        w,
                        h: hh,
                        ang: 0.0,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint: s.col.at(now).map(|v| v / 255.0),
                        alpha: a,
                        additive: false,
                    },
                ));
            }
        }
        let vote = o.vote;
        let rating = o.user_rating.unwrap_or(1);
        let fav = o.fav;
        let loading = o.loading;
        let res_t0 = o.results.as_ref().map(|r| r.t0);
        let icon = o.mode_icon.clone();
        let panel_drawn = o.panel.is_some();
        // the user panel (drawn into the canvas order later by the caller: here as its own commands)
        if panel_drawn {
            let mut cv = Canvas::new((vw * r) as usize, h as usize, 0);
            if let Some(p) = o.panel.as_mut() {
                p.pos.1 = y0 + 60.0;
                p.draw(&mut cv, now, r)
            }
            for c in cv.cmds {
                dl.push((0.0, c))
            }
        }
        // "Loading results...": display-relative intro + pulse, faded out once the results came
        if loading_on {
            let t = created;
            let (sc, a) = match loading {
                Some(out) => (1.0, 1.0 - ((now - out) / 500.0).clamp(0.0, 1.0) as f32),
                None => {
                    let rel = now - t;
                    let sc = if rel < 200.0 {
                        1.2 * Tw::new(0.0, 1.0, 0.0, 200.0, 1).at(rel)
                    } else if rel < 1200.0 {
                        Tw::new(1.2, 1.0, 200.0, 1200.0, 1).at(rel)
                    } else {
                        let p = (rel - 1200.0) % 2400.0;
                        if p < 1200.0 {
                            Tw::new(1.0, 1.1, 0.0, 1200.0, 1).at(p)
                        } else {
                            Tw::new(1.1, 1.0, 1200.0, 2400.0, 2).at(p)
                        }
                    };
                    (sc, Tw::new(0.0, 1.0, 0.0, 200.0, 1).at(rel))
                }
            };
            self.text_scaled(
                dl,
                1.0,
                &loading_text,
                22.0,
                (vw / 2.0, y0 + 180.0),
                (0.5, 0.5),
                WHITE,
                a,
                sc,
                h,
            );
        }
        // favourite checkbox
        if let Some(c) = fav {
            let fade = prog(now, created, 300.0);
            if let Some(cs) = &check[!c as usize] {
                let k = 0.625 * 0.7 / cs.scale as f32 * r;
                dl.push((
                    0.95,
                    Cmd::Sprite {
                        img: cs.img.clone(),
                        cx: (vw - 152.0) * r,
                        cy: (y0 + 38.0) * r,
                        w: cs.img.w as f32 * k,
                        h: cs.img.h as f32 * k,
                        ang: 0.0,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint: SKIN_PINK.map(|v| v / 255.0),
                        alpha: fade,
                        additive: false,
                    },
                ));
            }
            self.text_at(
                dl,
                0.95,
                &fav_label,
                15.0 * 0.7,
                (vw - 160.0 + 14.0, y0 + 38.0),
                (0.0, 0.5),
                WHITE,
                fade,
                h,
            );
        }
        // Vote button
        if let (Some(((shown, since), flash, hov)), Some((l, mm, rr))) = (vote, caps.as_ref()) {
            let a = if shown {
                1.0
            } else {
                1.0 - ((now - since) / 50.0).clamp(0.0, 1.0) as f32
            };
            if a > 0.0 {
                let text = format!("Vote ({rating} star{})", if rating > 1 { "s" } else { "" });
                let base = [154.0f32, 205.0, 50.0];
                let k = if hov.1 == f64::MIN {
                    0.0
                } else {
                    let p = prog(now, hov.1, 50.0);
                    if hov.0 {
                        p
                    } else {
                        1.0 - p
                    }
                };
                let mut tint: [f32; 3] =
                    std::array::from_fn(|j| (base[j] - 20.0).max(0.0) + 20.0f32.min(base[j]) * k);
                // FlashColour(White, 500)
                let f = prog(now, flash, 500.0);
                tint = std::array::from_fn(|j| 255.0 + (tint[j] - 255.0) * f);
                let (bx, by, bw, bh) = (vw / 2.0 + 176.0, y0 + 369.0, 140.0, 24.0);
                let cw = |s: &Sp| s.img.w as f32 / s.img.h as f32 * bh;
                for (img, qx, qw) in [
                    (l, bx, cw(l)),
                    (mm, bx + cw(l), bw - cw(l) - cw(rr)),
                    (rr, bx + bw - cw(rr), cw(rr)),
                ] {
                    dl.push((
                        0.98,
                        Cmd::Sprite {
                            img: img.img.clone(),
                            cx: (qx + qw / 2.0) * r,
                            cy: (by + bh / 2.0) * r,
                            w: qw * r,
                            h: bh * r,
                            ang: 0.0,
                            uv: [0.0, 0.0, 1.0, 1.0],
                            tint: tint.map(|v| v / 255.0),
                            alpha: a,
                            additive: false,
                        },
                    ));
                }
                if let Some(img) = self.face_img(&text, 14.0 * bh / 18.0, h, false) {
                    let img = Arc::new(crate::dialog::shadowed(&img, 14.0 * bh / 18.0 * h / 768.0));
                    let (iw, ih) = (img.w as f32, img.h as f32);
                    dl.push((
                        0.981,
                        Cmd::Sprite {
                            img,
                            cx: ((bx + bw / 2.0) * r - iw / 2.0).round() + iw / 2.0,
                            cy: ((by + bh / 2.0) * r - ih / 2.0).round() + ih / 2.0,
                            w: iw,
                            h: ih,
                            ang: 0.0,
                            uv: [0.0, 0.0, 1.0, 1.0],
                            tint: [1.0; 3],
                            alpha: a,
                            additive: false,
                        },
                    ));
                }
            }
        }
        // results
        let Some(t0) = res_t0 else { return };
        if let Some(ic) = &icon {
            let k = 0.625 * 0.8 / ic.scale as f32 * r;
            let a = Tw::new(0.0, 0.1, t0, t0 + 2000.0, 0).at(now);
            let ang = Tw::new(0.0, 0.1, t0, t0 + 5000.0, 1).at(now);
            dl.push((
                0.94,
                Cmd::Sprite {
                    img: ic.img.clone(),
                    cx: (vw - 100.0) * r,
                    cy: (y0 + 230.0) * r,
                    w: ic.img.w as f32 * k,
                    h: ic.img.h as f32 * k,
                    ang,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: [1.0; 3],
                    alpha: a,
                    additive: true,
                },
            ));
        }
        let (cells, info, rows, hovered) = {
            let o = self.dialog.as_ref().unwrap().net.as_ref().unwrap();
            let r = o.results.as_ref().unwrap();
            (r.cells.clone(), r.info.clone(), r.rows.clone(), r.hovered)
        };
        if let Some(info) = info {
            if let Some(img) = self.font_img(&info, 14.0, h, false, true, false) {
                let (iw, ih) = (img.w as f32, img.h as f32);
                dl.push((
                    0.951,
                    Cmd::Sprite {
                        img,
                        cx: (170.0 * r).round() + iw / 2.0,
                        cy: ((y0 + 301.0) * r).round() + ih / 2.0,
                        w: iw,
                        h: ih,
                        ang: 0.0,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint: [1.0; 3],
                        alpha: 200.0 / 255.0,
                        additive: false,
                    },
                ));
            }
        }
        for (i, c) in cells.iter().enumerate() {
            let a = rows.get(&c.row).filter(|_| c.row != 0).map_or_else(
                || Tw::new(0.0, 0.9, c.fade.0, c.fade.1, 0).at(now),
                |t| t.at(now),
            );
            if a <= 0.0 {
                continue;
            }
            let Some(img) = self.font_img(&c.text, c.size, h, c.bold, true, c.shadow) else {
                continue;
            };
            let (iw, ih) = (img.w as f32, img.h as f32);
            let (bx, by, bw) = (c.x * r, (y0 + c.y) * r, c.w * r);
            if let Some(bg) = c.bg {
                dl.push((
                    c.depth,
                    Cmd::Tris {
                        pts: vec![
                            (bx, by),
                            (bx + bw, by),
                            (bx + bw, by + ih),
                            (bx, by),
                            (bx + bw, by + ih),
                            (bx, by + ih),
                        ],
                        rgb: [bg[0], bg[1], bg[2]],
                        alpha: a * bg[3] / 255.0,
                        additive: false,
                    },
                ));
            }
            if hovered == Some(i) {
                for (x0, y0_, x1, y1) in [
                    (bx, by, bx + bw, by + 1.0),
                    (bx, by + ih - 1.0, bx + bw, by + ih),
                    (bx, by, bx + 1.0, by + ih),
                    (bx + bw - 1.0, by, bx + bw, by + ih),
                ] {
                    dl.push((
                        c.depth,
                        Cmd::Tris {
                            pts: vec![
                                (x0, y0_),
                                (x1, y0_),
                                (x1, y1),
                                (x0, y0_),
                                (x1, y1),
                                (x0, y1),
                            ],
                            rgb: WHITE,
                            alpha: a,
                            additive: false,
                        },
                    ));
                }
            }
            dl.push((
                c.depth,
                Cmd::Sprite {
                    img,
                    cx: (bx + bw / 2.0 - iw / 2.0).round() + iw / 2.0,
                    cy: by.round() + ih / 2.0,
                    w: iw,
                    h: ih,
                    ang: 0.0,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: c.rgb.map(|v| v / 255.0),
                    alpha: a,
                    additive: false,
                },
            ));
        }
    }

    /// Text in a face: `bold` → Aller Bold, else the default (Aller Light from 20 pt, Aller below); lines centred; with shadow.
    fn font_img(
        &mut self,
        s: &str,
        size: f32,
        h: f32,
        bold: bool,
        centre: bool,
        shadow: bool,
    ) -> Option<Arc<Image>> {
        let pt = size * h / 768.0;
        let key = (
            format!("{}{}{}{s}", bold as u8, centre as u8, shadow as u8),
            (pt * 4.0) as u32,
            true,
        );
        if let Some(i) = self.text.get(&key) {
            return Some(i.clone());
        }
        let light = pt >= 20.0;
        let bf = self
            .dialog
            .as_ref()
            .and_then(|d| d.net.as_ref())
            .and_then(|o| o.bold.clone());
        let font = if bold { bf.as_ref() } else { None }
            .or(self.fonts[light as usize].as_ref())
            .or(self.fonts[0].as_ref())?;
        let img = Arc::new(crate::select::gdi_text_aligned(
            font,
            s,
            pt * 4.0 / 3.0,
            shadow,
            centre,
        )?);
        self.text.insert(key, img.clone());
        Some(img)
    }

    /// `text_at` with a scale about the origin.
    #[allow(clippy::too_many_arguments)]
    fn text_scaled(
        &mut self,
        out: &mut Vec<(f32, Cmd)>,
        depth: f32,
        s: &str,
        size: f32,
        (x, y): (f32, f32),
        (ax, ay): (f32, f32),
        rgb: [f32; 3],
        alpha: f32,
        scale: f32,
        h: f32,
    ) {
        if s.is_empty() || alpha <= 0.0 || scale <= 0.0 {
            return;
        }
        let Some(img) = self.text_img(s, size, h) else {
            return;
        };
        let (iw, ih, r) = (img.w as f32 * scale, img.h as f32 * scale, h / 480.0);
        out.push((
            depth,
            Cmd::Sprite {
                img,
                cx: x * r - iw * ax + iw / 2.0,
                cy: y * r - ih * ay + ih / 2.0,
                w: iw,
                h: ih,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: rgb.map(|v| v / 255.0),
                alpha,
                additive: false,
            },
        ));
    }

    /// The medal dialog over everything.
    pub(super) fn medals_draw(&mut self, cv: &mut Canvas, now: f64, vw: f32) {
        let h = cv.h as f32;
        let beat = self.beat;
        let Some(d) = self.dialog.as_mut() else {
            return;
        };
        let l = |k: &str| d.loc.get(k).cloned().unwrap_or_else(|| k.to_string());
        let (loading, unlocked) = (
            l("AchievementDialog_Loading"),
            l("AchievementDialog_Unlocked"),
        );
        let Some(o) = d.net.as_mut() else { return };
        let texts = o.medals.texts(loading, unlocked);
        let mut imgs = vec![];
        for (s, size, bold, centre, rgb, bounds) in texts {
            let pt = size * h / 768.0;
            let font = if bold { o.bold.as_ref() } else { None }
                .or(self.fonts[(pt >= 20.0) as usize].as_ref())
                .or(self.fonts[0].as_ref());
            let img = font
                .and_then(|f| match bounds {
                    Some(b) => crate::select::wrapped_text_aligned(
                        f,
                        &s,
                        pt * 4.0 / 3.0,
                        Some(b * h / 480.0),
                        centre,
                    ),
                    None => crate::select::gdi_text_aligned(f, &s, pt * 4.0 / 3.0, false, centre),
                })
                .map(Arc::new);
            imgs.push((img, rgb));
        }
        let o = self.dialog.as_mut().unwrap().net.as_mut().unwrap();
        o.medals.draw(cv, now, vw, beat, &imgs);
    }
}

/// stable's `ShowRating`: stars below the rating fade in yellow (the partial one darker, at its fraction) shrinking from 1.5.
fn show_rating(stars: &mut [Star], rating: f32, t: f64) {
    for (i, s) in stars.iter_mut().enumerate() {
        let fi = i as f32;
        if rating > fi {
            let partial = rating < fi + 1.0;
            let c = if partial {
                [253.0, 183.0, 43.0]
            } else {
                [253.0, 222.0, 48.0]
            };
            let visible = !s.hidden && s.alpha.at(t) > 0.0;
            s.alpha = Track::of(0.0).add(Tw::new(
                0.0,
                if partial {
                    rating - rating.trunc()
                } else {
                    1.0
                },
                t + 50.0 * fi as f64,
                t + 200.0 * fi as f64,
                1,
            ));
            s.scale = Track::of(1.5).add(Tw::new(
                1.5,
                1.0,
                t + 50.0 * fi as f64,
                t + 200.0 * fi as f64,
                1,
            ));
            if visible {
                s.col.go(t, c, 100.0)
            } else {
                s.col = Col::fixed(c)
            }
            s.hidden = false;
        } else if !s.hidden && s.alpha.at(t) > 0.0 {
            s.alpha.to(t, 0.0, 100.0, 0);
        } else {
            s.hidden = true;
        }
    }
}

/// Math.Round(x, 2) printed like .NET's double ToString().
fn net_round2(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    let s = format!("{r}");
    s
}

/// A medal: its id, name and description (`file+name+description`).
struct Medal {
    file: String,
    name: String,
    desc: String,
    /// image once it's here; shown since; animation start; closing since; the particle bursts (start, particles (life ms, direction px)),
    /// the last burst; the disc's beat pulse start
    img: Option<Arc<Image>>,
    shown: f64,
    anim: Option<f64>,
    closing: Option<f64>,
    bursts: Vec<(f64, Vec<(f32, (f32, f32))>)>,
    last_burst: f64,
    pulse: f64,
    last_beat: Option<i64>,
    spinner_rgb: [f32; 3],
    failed: bool,
}

pub(super) struct Medals {
    queue: VecDeque<Medal>,
    cur: Option<Medal>,
    seen: usize,
    queued: usize,
    disc: Option<Sp>,
    spin: Option<Sp>,
    masked: Option<Sp>,
    particle: Option<Sp>,
    spinner: Option<Sp>,
    /// the image files asked for, and those that arrived (name → image, None = failed)
    images: HashMap<String, Option<Arc<Image>>>,
    last_frame: f64,
    /// the images are the @2x ones (half size)
    hires: bool,
}

impl Medals {
    fn new(skin: &SkinLookup, res: &[&Resources]) -> Self {
        let get = |n: &str| {
            skin.find(n).map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        let builtin = |n: &str| {
            SkinLookup {
                beatmap_dir: None,
                skin_dir: None,
                builtin: res,
                hires: skin.hires,
            }
            .find(n)
            .map(|f| Sp {
                img: Arc::new(f.img),
                scale: f.scale,
            })
        };
        Self {
            queue: VecDeque::new(),
            cur: None,
            seen: 0,
            queued: 0,
            disc: get("medal-disc"),
            spin: get("medal-disc-spin"),
            masked: get("medal-disc-spin-masked"),
            particle: get("particle300"),
            spinner: builtin("beatmapimport-spinner"),
            images: HashMap::new(),
            last_frame: f64::NAN,
            hires: skin.hires,
        }
    }

    fn queue(&mut self, m: String, out: &mut Vec<Out>) {
        let mut p = m.splitn(3, '+');
        let (file, name, desc) = (
            p.next().unwrap_or("").to_string(),
            p.next().unwrap_or("").to_string(),
            p.next().unwrap_or("").to_string(),
        );
        out.push(Out::Medal(file.clone()));
        let c = crate::DEFAULT_COLOURS[osm_beatmap::random::shared().next_range(0, 4) as usize];
        self.queue.push_back(Medal {
            file,
            name,
            desc,
            img: None,
            shown: f64::NAN,
            anim: None,
            closing: None,
            bursts: vec![],
            last_burst: f64::MIN,
            pulse: f64::MIN,
            last_beat: None,
            spinner_rgb: [c.0 as f32, c.1 as f32, c.2 as f32],
            failed: false,
        });
        self.queued += 1;
    }

    fn image(&mut self, now: f64, file: &str, img: Option<Image>, out: &mut Vec<Out>) {
        let img = img.map(Arc::new);
        self.images.insert(file.to_string(), img.clone());
        if let Some(m) = self
            .cur
            .as_mut()
            .filter(|m| m.file == file && m.anim.is_none())
        {
            match img {
                Some(i) => {
                    m.img = Some(i);
                    m.anim = Some(now);
                    out.push(Out::Sound("medal-get"))
                }
                None => {
                    m.failed = true;
                    m.closing = Some(now)
                }
            }
        }
    }

    fn open(&self) -> bool {
        self.cur.as_ref().is_some_and(|m| m.closing.is_none()) || !self.queue.is_empty()
    }
    fn all_seen(&self) -> bool {
        self.seen >= self.queued
    }

    fn update(&mut self, now: f64, press: bool, keys: &[char], out: &mut Vec<Out>) {
        if self
            .cur
            .as_ref()
            .is_none_or(|m| m.closing.is_some_and(|c| now - c > 180.0))
        {
            if self.cur.take().is_some() {
                self.seen += 1
            }
            if let Some(mut m) = self.queue.pop_front() {
                m.shown = now;
                if let Some(img) = self.images.get(&m.file) {
                    match img {
                        Some(i) => {
                            m.img = Some(i.clone());
                            m.anim = Some(now);
                            out.push(Out::Sound("medal-get"))
                        }
                        None => {
                            m.failed = true;
                            m.closing = Some(now)
                        }
                    }
                }
                self.cur = Some(m);
            }
        }
        let Some(m) = self.cur.as_mut() else { return };
        if m.closing.is_some() {
            return;
        }
        // the background takes the click once the name has fully shown; Enter / Esc close it
        let name_done = m.anim.is_some_and(|t| now >= t + 3400.0);
        if (press && name_done) || keys.iter().any(|&k| k == '\n' || k == '\x1b') {
            m.closing = Some(now)
        }
    }

    /// (text, size, bold, centred, colour, wrap width) for: loading, "MEDAL UNLOCKED", name, description.
    fn texts(
        &self,
        loading: String,
        unlocked: String,
    ) -> Vec<(String, f32, bool, bool, [f32; 3], Option<f32>)> {
        let Some(m) = &self.cur else { return vec![] };
        vec![
            (loading, 14.0, false, false, WHITE, None),
            (unlocked, 24.0, false, false, WHITE, None),
            (m.name.clone(), 12.0, true, false, WHITE, None),
            (
                m.desc.clone(),
                9.0,
                false,
                true,
                [153.0, 238.0, 255.0],
                Some(140.0),
            ),
        ]
    }

    fn draw(
        &mut self,
        cv: &mut Canvas,
        now: f64,
        vw: f32,
        beat: Option<(i64, f64)>,
        texts: &[(Option<Arc<Image>>, [f32; 3])],
    ) {
        let dt = if self.last_frame.is_nan() {
            0.0
        } else {
            now - self.last_frame
        };
        self.last_frame = now;
        let (disc, spin, masked, particle, spinner) = (
            self.disc.clone(),
            self.spin.clone(),
            self.masked.clone(),
            self.particle.clone(),
            self.spinner.clone(),
        );
        let Some(m) = self.cur.as_mut() else { return };
        let r = cv.h as f32 / 480.0;
        let (cx, cy) = (vw / 2.0 * r, 240.0 * r);
        // closing: everything fades out over 180 ms
        let k = m
            .closing
            .map_or(1.0, |c| 1.0 - ((now - c) / 180.0).clamp(0.0, 1.0) as f32);
        let mut l: Vec<(f32, Cmd)> = vec![];
        let sp =
            |s: &Sp, x: f32, y: f32, scale: f32, ang: f32, rgb: [f32; 3], a: f32, add: bool| {
                let kk = 0.625 * scale / s.scale as f32 * r;
                Cmd::Sprite {
                    img: s.img.clone(),
                    cx: cx + x * r,
                    cy: cy + y * r,
                    w: s.img.w as f32 * kk,
                    h: s.img.h as f32 * kk,
                    ang,
                    uv: [0.0, 0.0, 1.0, 1.0],
                    tint: rgb.map(|v| v / 255.0),
                    alpha: a * k,
                    additive: add,
                }
            };
        let txt = |i: usize, x: f32, y: f32, scale: f32, a: f32| -> Option<Cmd> {
            let (img, rgb) = texts.get(i)?;
            let img = img.clone()?;
            let (iw, ih) = (img.w as f32 * scale, img.h as f32 * scale);
            // TopCentre
            Some(Cmd::Sprite {
                img,
                cx: cx + x * r,
                cy: cy + y * r + ih / 2.0,
                w: iw,
                h: ih,
                ang: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
                tint: rgb.map(|v| v / 255.0),
                alpha: a * k,
                additive: false,
            })
        };
        // backdrop: black α60, fading in 300; when the animation starts it flashes from opaque white back to that over 400 (the colour
        // flash carries its alpha too)
        // shortcut: stable starts the flash one frame's time early, upgrade if a frame-exact match is needed
        let flash = m
            .anim
            .map_or(1.0, |t| ((now - t) / 400.0).clamp(0.0, 1.0) as f32);
        let bg_a =
            (255.0 - 195.0 * flash) / 255.0 * ((now - m.shown) / 300.0).clamp(0.0, 1.0) as f32;
        let bc = 255.0 * (1.0 - flash);
        l.push((
            0.1,
            Cmd::Tris {
                pts: vec![
                    (0.0, 0.0),
                    (cv.w as f32, 0.0),
                    (cv.w as f32, cv.h as f32),
                    (0.0, 0.0),
                    (cv.w as f32, cv.h as f32),
                    (0.0, cv.h as f32),
                ],
                rgb: [bc; 3],
                alpha: bg_a * k,
                additive: false,
            },
        ));
        // loading: the spinner and its text, fading out (100) once the image is in
        let load_a = Tw::new(0.0, 1.0, m.shown, m.shown + 500.0, 0).at(now)
            * m.anim
                .map_or(1.0, |t| 1.0 - ((now - t) / 100.0).clamp(0.0, 1.0) as f32);
        if load_a > 0.0 {
            if let Some(s) = &spinner {
                let t = now - m.shown;
                let sc = if t < 200.0 {
                    Tw::new(0.5, 1.3, 0.0, 200.0, 1).at(t)
                } else if t < 400.0 {
                    Tw::new(1.3, 0.9, 200.0, 400.0, 2).at(t)
                } else {
                    Tw::new(0.9, 1.0, 400.0, 500.0, 1).at(t)
                };
                let ang = ((t % 1500.0) / 1500.0) as f32 * std::f32::consts::TAU;
                l.push((1.0, sp(s, 0.0, 0.0, sc, ang, m.spinner_rgb, load_a, false)));
            }
            if let Some(c) = txt(0, 0.0, 40.0, 1.0, load_a) {
                l.push((0.9, c))
            }
        }
        if let Some(t) = m.anim {
            let ease = |a: f32, b: f32, t0: f64, t1: f64, e: i32| Tw::new(a, b, t0, t1, e).at(now);
            let disc_a = ease(0.0, 1.0, t + 200.0, t + 600.0, 0);
            let disc_s = ease(0.8, 1.0, t + 200.0, t + 1000.0, 25);
            // the large spinning disc pulses 2.55 → 2.5 on each new beat (half a beat, ease out)
            if let Some((b, len)) = beat {
                if m.last_beat.is_some_and(|l| l != b) {
                    m.pulse = now
                }
                m.last_beat = Some(b);
                let _ = len;
            }
            let pulse = beat.map_or(2.5, |(_, len)| {
                if now - m.pulse < len / 2.0 {
                    ease(2.55, 2.5, m.pulse, m.pulse + len / 2.0, 1)
                } else {
                    2.5
                }
            });
            if let Some(s) = &spin {
                let ang = (((now - t) % 40000.0) / 40000.0) as f32 * std::f32::consts::TAU;
                l.push((
                    0.05,
                    sp(
                        s,
                        0.0,
                        0.0,
                        pulse,
                        ang,
                        BLACK,
                        70.0 / 255.0 * ease(0.0, 1.0, t + 200.0, t + 1400.0, 0),
                        false,
                    ),
                ));
            }
            if let Some(s) = &disc {
                l.push((0.2, sp(s, 0.0, 0.0, disc_s, 0.0, WHITE, disc_a, false)))
            }
            if let Some(s) = &masked {
                let ang = (((now - t) % 20000.0) / 20000.0) as f32 * std::f32::consts::TAU;
                l.push((
                    0.3,
                    sp(
                        s,
                        0.0,
                        0.0,
                        disc_s,
                        ang,
                        WHITE,
                        disc_a * 128.0 / 255.0,
                        false,
                    ),
                ));
            }
            if let Some(img) = &m.img {
                // the medal image: in, settle, rise, shrink
                let sc = if now < t + 1400.0 {
                    ease(0.9, 1.0, t + 600.0, t + 1400.0, 25)
                } else if now < t + 2200.0 {
                    ease(1.0, 0.8, t + 1400.0, t + 1800.0, 17)
                } else {
                    ease(0.8, 0.5, t + 2200.0, t + 2700.0, 17)
                };
                let my = if now < t + 2200.0 {
                    ease(0.0, -20.0, t + 1400.0, t + 1800.0, 17)
                } else {
                    ease(-20.0, -30.0, t + 2200.0, t + 2700.0, 17)
                };
                let ang = ease(-0.4, 0.0, t + 600.0, t + 1400.0, 25);
                let a = ease(0.0, 1.0, t + 600.0, t + 1000.0, 0);
                let kk = 0.625 * sc * r / if self.hires { 2.0 } else { 1.0 };
                l.push((
                    0.9,
                    Cmd::Sprite {
                        img: img.clone(),
                        cx,
                        cy: cy + my * r,
                        w: img.w as f32 * kk,
                        h: img.h as f32 * kk,
                        ang,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        tint: [1.0; 3],
                        alpha: a * k,
                        additive: false,
                    },
                ));
            }
            // "MEDAL UNLOCKED": fades in while moving 70 → 40 and shrinking, then to 10 and 0.6
            let (us, uy) = if now < t + 2200.0 {
                (
                    ease(1.0, 0.8, t + 1400.0, t + 1800.0, 17),
                    ease(70.0, 40.0, t + 1400.0, t + 1800.0, 17),
                )
            } else {
                (
                    ease(0.8, 0.6, t + 2200.0, t + 2700.0, 17),
                    ease(40.0, 10.0, t + 2200.0, t + 2700.0, 17),
                )
            };
            if let Some(c) = txt(1, 0.0, uy, us, ease(0.0, 1.0, t + 1400.0, t + 1800.0, 0)) {
                l.push((0.9, c))
            }
            if let Some(c) = txt(2, 0.0, 34.0, 1.0, ease(0.0, 1.0, t + 2600.0, t + 3400.0, 0)) {
                l.push((0.9, c))
            }
            if let Some(c) = txt(3, 0.0, 47.0, 1.0, ease(0.0, 1.0, t + 2800.0, t + 3600.0, 0)) {
                l.push((0.9, c))
            }
            // particle bursts every 60 ms while the disc shows (and the game keeps up: frames under 16 ms): 200 particles flying up to 250
            // ·1.6 out over 400..1200 ms, fading
            if disc_a > 0.9 && now - m.last_burst > 60.0 && dt < 16.0 && m.closing.is_none() {
                m.last_burst = now;
                let mut rng = osm_beatmap::random::shared();
                let parts = (0..200)
                    .map(|_| {
                        let life = rng.next_range(400, 1200) as f32;
                        let ang = rng.next_double() * std::f64::consts::TAU;
                        let d = rng.next_double() as f32 * 250.0 * 1.6 * 0.625 * r;
                        (life, (ang.cos() as f32 * d, ang.sin() as f32 * d))
                    })
                    .collect();
                m.bursts.push((now, parts));
            }
            m.bursts
                .retain(|b| now - b.0 <= b.1.iter().map(|p| p.0 as f64).fold(0.0, f64::max));
            if let Some(p) = &particle {
                let kk = 0.625 * 1.6 / p.scale as f32 * r;
                let (pw, ph) = (p.img.w as f32 * kk, p.img.h as f32 * kk);
                for (t0, parts) in &m.bursts {
                    let fc = 1200.0 * 0.4 + (now - t0) as f32 * 0.6;
                    for &(life, (dx, dy)) in parts {
                        let a = 1.0 - (fc / life).clamp(0.0, 1.0);
                        if a <= 0.0 {
                            continue;
                        }
                        let f = ((fc + 100.0) / (life + 100.0)).clamp(0.0, 1.0);
                        // depth 0: under the backdrop; the particle shader takes only its own fade
                        l.push((
                            0.0,
                            Cmd::Sprite {
                                img: p.img.clone(),
                                cx: cx + dx * f,
                                cy: cy + dy * f,
                                w: pw,
                                h: ph,
                                ang: 0.0,
                                uv: [0.0, 0.0, 1.0, 1.0],
                                tint: [1.0; 3],
                                alpha: a,
                                additive: true,
                            },
                        ));
                    }
                }
            }
        }
        l.sort_by(|a, b| a.0.total_cmp(&b.0));
        cv.cmds.extend(l.into_iter().map(|c| c.1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> OnlineSetup {
        OnlineSetup {
            logged_in: true,
            retrieval: true,
            done: None,
            favourite: None,
            title: "A - T [D]".into(),
            creator: "C".into(),
            title_full: "A - T [D]".into(),
            mode: 0,
            own_mode: true,
            ranked: true,
        }
    }

    #[test]
    fn medal_sound_plays_when_its_image_arrives() {
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &[],
            hires: false,
        };
        let mut m = Medals::new(&skin, &[]);
        let mut out = vec![];
        m.queue("a+A+d".into(), &mut out);
        m.update(0.0, false, &[], &mut out);
        assert!(
            !out.iter().any(|o| matches!(o, Out::Sound(_))),
            "no sound while the image loads"
        );
        // the download lands after this frame's update, like the game loop does it
        m.image(
            5.0,
            "a",
            Some(Image {
                w: 1,
                h: 1,
                rgba: vec![255; 4],
            }),
            &mut out,
        );
        m.update(16.0, false, &[], &mut out);
        assert_eq!(
            out.iter()
                .filter(|o| matches!(o, Out::Sound("medal-get")))
                .count(),
            1
        );
    }

    #[test]
    fn net_float_rounds_like_dotnet() {
        assert_eq!(net_float(1234567.0, 0, true), "1,234,567");
        assert_eq!(net_float(98.765, 2, false), "98.77");
        assert_eq!(net_float(0.5, 0, true), "1");
        assert_eq!(net_float(12.0, 2, false), "12.00");
    }

    #[test]
    fn bancho_py_charts_build_rows() {
        let body = "beatmapId:1|beatmapSetId:2|beatmapPlaycount:10|beatmapPasscount:5|approvedDate:2021-03-04 00:00:00|\n|chartId:beatmap|chartUrl:https://x/s/2|chartName:Beatmap Ranking|rankBefore:|rankAfter:3|rankedScoreBefore:|rankedScoreAfter:1000|totalScoreBefore:|totalScoreAfter:1000|maxComboBefore:|maxComboAfter:50|accuracyBefore:|accuracyAfter:98.5|ppBefore:|ppAfter:12.3|onlineScoreId:77|\n|chartId:overall|chartUrl:https://x/u/1|chartName:Overall Ranking|rankBefore:10|rankAfter:8|rankedScoreBefore:100|rankedScoreAfter:1100|totalScoreBefore:100|totalScoreAfter:1100|maxComboBefore:40|maxComboAfter:50|accuracyBefore:90|accuracyAfter:91|ppBefore:5|ppAfter:17|achievements-new:osu-skill-pass-1+Rising Star+Can't go forward without the first steps.";
        let loc = |k: &str| match k {
            "RankingDialog_PlaysSince" => "{0:#,0} plays since {1}".into(),
            "RankingDialog_PassRate" => "{0}% pass rate".into(),
            "Userlog_TopRank" => "You achieved #{0} on {1} <{2}>.".into(),
            _ => k.to_string(),
        };
        let (cells, info, outs, failed) = build_results(body, 0.0, 640.0, &setup(), &loc);
        assert!(!failed);
        assert_eq!(
            info.as_deref(),
            Some("A - T [D] by C\n10 plays since Mar, 2021 | 50% pass rate")
        );
        // the beatmap chart's first-time values are "new!"
        assert!(cells.iter().any(
            |c| c.text == "#3\nnew!" && c.bg == Some([NEW_BG[0], NEW_BG[1], NEW_BG[2], 255.0])
        ));
        // the overall rank improved 10 → 8 (lower is better): green "(+#2)"
        assert!(cells
            .iter()
            .any(|c| c.text == "#8\n(+#2)" && c.bg == Some([UP_BG[0], UP_BG[1], UP_BG[2], 255.0])));
        assert!(
            !outs.contains(&Out::OnlineId(77)),
            "the id is read from the overall chart only"
        );
        assert!(outs
            .iter()
            .any(|o| matches!(o, Out::UserLog(s) if s == "You achieved #3 on A - T [D] <osu!>.")));
        assert!(outs
            .iter()
            .any(|o| matches!(o, Out::Medal(m) if m.starts_with("osu-skill-pass-1+Rising Star+"))));
        assert_eq!(
            chart_pairs("a:b|c: d:e |"),
            HashMap::from([("a".into(), "b".into()), ("c".into(), "d:e".into())])
        );
    }

    #[test]
    fn clicking_a_chart_name_opens_its_url() {
        let res = osm_assets::builtin();
        let b: Vec<&osm_assets::Resources> = res.iter().collect();
        let skin = SkinLookup {
            beatmap_dir: None,
            skin_dir: None,
            builtin: &b,
            hires: false,
        };
        let loc = HashMap::new();
        let dt = super::super::DialogText {
            local_rank: 1,
            name: "me",
            loc: &loc,
            online: Some(setup()),
        };
        let mut rk = super::super::Ranking::new(
            super::super::Score {
                n300: 10,
                score: 1234,
                ..Default::default()
            },
            &skin,
            &b,
            0.0,
            false,
            false,
            None,
            0.5,
            dt,
        );
        let body = "beatmapId:1|beatmapSetId:2|beatmapPlaycount:10|beatmapPasscount:5|approvedDate:2021-03-04 00:00:00|\n|chartId:beatmap|chartUrl:https://x/s/2|chartName:Beatmap Ranking|rankBefore:|rankAfter:3|onlineScoreId:77|\n|chartId:overall|chartUrl:https://x/u/1|chartName:Overall Ranking|rankBefore:10|rankAfter:8|achievements-new:";
        // 16:9, where the dialog's cells sit (vw − 640) / 2 further right
        let size = (2560, 1440);
        let (r, vw) = (1440.0 / 480.0, 2560.0 / 3.0);
        rk.submission_done(0.0, Some(body), vw);
        // scroll down to the dialog
        rk.update(10.0, (900.0, 600.0), 0, -10.0, &[], size, false);
        for t in 1..300 {
            rk.update(
                10.0 + 16.0 * t as f64,
                (900.0, 600.0),
                0,
                0.0,
                &[],
                size,
                false,
            );
        }
        let sy = rk.scroll.pos;
        let c = rk
            .dialog
            .as_ref()
            .unwrap()
            .net
            .as_ref()
            .unwrap()
            .results
            .as_ref()
            .unwrap()
            .cells
            .iter()
            .find(|c| c.text.starts_with("Beatmap Ranking"))
            .map(|c| (c.x, c.y))
            .unwrap();
        let at = ((c.0 + 20.0) * r, (c.1 + 6.0 + 480.0 - sy) * r);
        let mut t = 6000.0;
        for b in [0, 1, 0] {
            rk.update(t, at, b, 0.0, &[], size, false);
            t += 16.0
        }
        let outs = rk.take_online();
        assert!(
            outs.iter()
                .any(|o| matches!(o, Out::OpenUrl(u) if u == "https://x/s/2")),
            "scroll {sy}, cell {c:?}: {outs:?}"
        );
    }

    #[test]
    fn a_broken_header_stops_with_the_error() {
        let (_, _, _, failed) = build_results(
            "beatmapId:1|beatmapPlaycount:x|",
            0.0,
            640.0,
            &setup(),
            &|k: &str| k.to_string(),
        );
        assert!(failed);
    }
}
