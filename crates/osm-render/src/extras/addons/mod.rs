//! Add-ons (osmium's own; off with `LEGACY=1`): Lua 5.4 scripts in the data folder's `Add-ons/<name>/` that can draw on any screen,
//! read input, replace the game's default images / sounds / fonts / shaders and its strings, add settings and buttons to the options
//! panel, change beatmaps before a play, follow and fail plays (mods), and run whole game modes of their own (rulesets).
//! The API is documented in `addons/README.md` at the repository root; example add-ons sit next to it.
//!
//! Safety: each add-on runs in its own Lua state with no `io`, `debug`, `package`, binary chunks, process or network access; its
//! files are read from its own folder only and written to its `data` folder only (`sandbox`), within size quotas; each state has a
//! memory cap and every call a time limit; an add-on that keeps failing is switched off for the session. New add-ons start disabled
//! until the player turns them on (Options > Add-ons). Plays changed by an add-on (its mods, a changed beatmap, a forced fail) are
//! never submitted or saved as scores.
#[cfg(not(any(target_os = "wasi", target_os = "cafe")))]
mod runtime;
pub mod sandbox;
#[cfg(not(any(target_os = "wasi", target_os = "cafe")))]
pub use runtime::*;
#[cfg(any(target_os = "wasi", target_os = "cafe"))]
mod stub;
#[cfg(any(target_os = "wasi", target_os = "cafe"))]
pub use stub::*;

/// The built-in "osmium! branding" add-on is running: the game's text says "osmium!" where it says "osu!" (`brand`).
static BRANDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn branding() -> bool {
    BRANDING.load(std::sync::atomic::Ordering::Relaxed)
}
#[cfg_attr(any(target_os = "wasi", target_os = "cafe"), allow(dead_code))]
fn set_branding(on: bool) {
    BRANDING.store(on, std::sync::atomic::Ordering::Relaxed)
}

/// `s` with each "osu!" naming the game as "osmium!" while `branding` is on. Names that only start with it stay: the rulesets
/// (osu!mania, osu!taiko), osu!direct, osu!stable / osu!lazer / osu!(lazer), osu!Bancho, file names (osu!.exe, osu!.cfg); so does
/// "the osu! website" (ppy's site, not this game's).
pub fn brand(s: &str) -> String {
    if branding() {
        rebrand(s)
    } else {
        s.to_string()
    }
}

fn rebrand(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("osu!") {
        let (before, after) = (&rest[..i], &rest[i + 4..]);
        let next = after.chars().next();
        let name = next.is_some_and(|c| c.is_alphanumeric() || c == '(' || c == '_' || c == '-')
            || (next == Some('.') && after[1..].starts_with(|c: char| c.is_alphanumeric()))
            || after.starts_with(" website")
            || after.starts_with(" web site");
        out += before;
        out += if name { "osu!" } else { "osmium!" };
        rest = after;
    }
    out + rest
}

#[test]
fn rebrand_keeps_names() {
    assert_eq!(
        rebrand("Change the way osu! behaves"),
        "Change the way osmium! behaves"
    );
    assert_eq!(
        rebrand("niceties of osu!.\nThis"),
        "niceties of osmium!.\nThis"
    );
    assert_eq!(rebrand("osu!  - A - B [C]"), "osmium!  - A - B [C]");
    // the table's line breaks are a literal backslash-n
    assert_eq!(
        rebrand("available!\\nosu! has been running"),
        "available!\\nosmium! has been running"
    );
    assert_eq!(
        rebrand("osu!mania layout, osu!direct, osu!(lazer), osu!stable, osu!Bancho, osu!.exe"),
        "osu!mania layout, osu!direct, osu!(lazer), osu!stable, osu!Bancho, osu!.exe"
    );
    assert_eq!(
        rebrand("the osu! website; the osu! web site; osu!'s"),
        "the osu! website; the osu! web site; osmium!'s"
    );
}

/// The add-on host is global: tests that load add-ons take turns.
#[cfg(test)]
pub(crate) static TEST_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// An installed add-on as the options panel lists it.
#[derive(Clone, Debug, Default)]
pub struct Listing {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub enabled: bool,
    /// built into the game and on until switched off (its `Addon.<id>` flag defaults to on)
    pub builtin: bool,
    /// why it isn't running (a load error, switched off after errors)
    pub error: Option<String>,
}

/// A control an add-on put in the options panel (Options > Add-ons, under its name).
#[derive(Clone, Debug)]
pub enum OptKind {
    Check {
        def: bool,
    },
    Slider {
        def: f64,
        min: f64,
        max: f64,
        int: bool,
    },
    Drop {
        def: String,
        opts: Vec<(String, String)>,
    },
    Button,
    Label,
}

#[derive(Clone, Debug)]
pub struct OptionDecl {
    /// the add-on's name (the sub-header it goes under)
    pub addon: String,
    /// the cfg key (`Addon.<id>.<key>`), or for a button the id its click is reported with (`addon:<id>:<n>`)
    pub key: String,
    pub label: String,
    pub tip: String,
    pub kind: OptKind,
}

/// A mod an add-on registered; switched on in Options > Add-ons or the mod selection (cfg `key`).
#[derive(Clone)]
pub struct ModDecl {
    pub addon: String,
    pub key: String,
    pub acronym: String,
    pub name: String,
    pub description: String,
    /// its icon (the add-on's `icon` image), else the game draws a badge with the acronym
    pub icon: Option<std::sync::Arc<osm_assets::Image>>,
    /// switched on now
    pub on: bool,
}

/// What the game hands the add-ons each frame.
pub struct FrameInput<'a> {
    /// "menu", "select", "play", "rank", "edit", "import", "direct", "wizard", "ruleset"
    pub screen: &'static str,
    /// ms since start
    pub now: f64,
    pub size: (usize, usize),
    pub mouse: (f32, f32),
    /// held buttons (1 left, 2 right) and those pressed this frame
    pub buttons: i32,
    pub clicked: i32,
    pub wheel: f32,
    /// XNA key names held / pressed this frame ("A", "D1", "Space", "Enter", "Escape", "F1", "Left", ...)
    pub keys_down: Vec<&'static str>,
    pub keys_pressed: Vec<&'static str>,
    pub typed: &'a str,
    /// the game's settings (add-ons see their own `Addon.<id>.*` keys only)
    pub cfg: &'a dyn Fn(&str) -> Option<String>,
}

/// What the logo's animation (`osmium.logo.animate`) gets each frame.
pub struct LogoFrame {
    /// the width of the square it draws in
    pub size: f32,
    /// ms since the last one
    pub dt: f64,
    /// a beat came, and the music's level just before it (0..1)
    pub beat: bool,
    pub beat_level: f32,
    /// the music's level now (0..1)
    pub level: f32,
    pub kiai: bool,
    pub playing: bool,
    /// the logo's own alpha (applied to what is drawn)
    pub alpha: f32,
    /// where the mouse is in the square while it is over the logo
    pub mouse: Option<(f32, f32)>,
    /// the cursor moved on screen since the last one
    pub mouse_moved: bool,
    /// it is osmium's own logo
    pub osmium: bool,
    /// the logo's colour, and a lighter and a darker shade of it (0..255)
    pub colours: [[f32; 3]; 3],
}

/// What the logo's animation drew: something new, or (it returned false) the same as last time.
pub enum LogoDraw {
    New(Vec<crate::draw::Cmd>),
    Same,
}

/// Something an add-on asked the game to do; the game binary carries them out (`frame` returns them).
pub enum Out {
    /// a notification (bottom right) in a colour
    Notify(String, [u8; 3]),
    /// a centre message
    Notice(String),
    /// a skin / built-in sample by name, at a volume
    Sound(String, f32),
    /// a decoded sample from the add-on's folder
    Sample(std::sync::Arc<osm_audio::Sample>, f32),
    /// set a cfg value (`Addon.<id>.<key>`)
    Config(String, String),
    /// add-ons were reloaded: the options tree, strings and skin need rebuilding
    Reloaded,
    /// open a folder in the system's file browser (the Add-ons folder only)
    OpenFolder(std::path::PathBuf),
}

/// The running play, for add-ons' HUDs and rules.
#[derive(Clone, Debug, Default)]
pub struct PlayInfo {
    /// song time (ms)
    pub time: f64,
    pub score: i64,
    pub combo: i32,
    pub max_combo: i32,
    /// 0..1
    pub accuracy: f64,
    /// 0..1
    pub hp: f64,
    pub n300: i32,
    pub n100: i32,
    pub n50: i32,
    pub miss: i32,
    pub geki: i32,
    pub katu: i32,
    pub mods: i32,
    /// 0 osu!, 1 taiko, 2 catch, 3 mania
    pub mode: i32,
    pub paused: bool,
    pub failed: bool,
    pub replay: bool,
    pub artist: String,
    pub title: String,
    pub version: String,
    pub creator: String,
}

/// An add-on mod as a replay keeps it: in the osu!(lazer) score info its .osr carries, as a lazer mod whose settings hold
/// `osmium_addon` (`<add-on id>/<mod id>`) and the add-on's settings the play ran with (as text). osu!(lazer) ignores settings it
/// doesn't know.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordedMod {
    pub addon: String,
    pub id: String,
    pub acronym: String,
    pub settings: Vec<(String, String)>,
}

impl RecordedMod {
    /// Its cfg key (`Addon.<add-on>.mod.<mod>`, as `ModDecl::key`).
    pub fn key(&self) -> String {
        format!("Addon.{}.mod.{}", self.addon, self.id)
    }

    /// The lazer mod JSON object.
    pub fn json(&self) -> String {
        let q = |s: &str| {
            let mut o = String::from("\"");
            for c in s.chars() {
                match c {
                    '"' => o += "\\\"",
                    '\\' => o += "\\\\",
                    c if (c as u32) < 0x20 => o += &format!("\\u{:04x}", c as u32),
                    c => o.push(c),
                }
            }
            o + "\""
        };
        let settings = std::iter::once((
            "osmium_addon".to_string(),
            format!("{}/{}", self.addon, self.id),
        ))
        .chain(self.settings.iter().cloned())
        .map(|(k, v)| format!("{}:{}", q(&k), q(&v)))
        .collect::<Vec<_>>()
        .join(",");
        format!(
            "{{\"acronym\":{},\"settings\":{{{settings}}}}}",
            q(&self.acronym)
        )
    }

    /// The add-on mods in a score info JSON (`osm_db::Score::lazer_info`).
    pub fn from_lazer_info(info: Option<&str>) -> Vec<RecordedMod> {
        use crate::account::Json;
        let Some(Json::Obj(info)) = info.and_then(Json::parse) else {
            return vec![];
        };
        let Some(Json::Arr(list)) = info.iter().find(|e| e.0 == "mods").map(|e| &e.1) else {
            return vec![];
        };
        list.iter()
            .filter_map(|m| {
                let Json::Obj(m) = m else { return None };
                let acronym = match m.iter().find(|e| e.0 == "acronym").map(|e| &e.1) {
                    Some(Json::Str(a)) => a.clone(),
                    _ => return None,
                };
                let Some(Json::Obj(set)) = m.iter().find(|e| e.0 == "settings").map(|e| &e.1)
                else {
                    return None;
                };
                let Some(Json::Str(who)) = set.iter().find(|e| e.0 == "osmium_addon").map(|e| &e.1)
                else {
                    return None;
                };
                let (addon, id) = who.split_once('/')?;
                let settings = set
                    .iter()
                    .filter(|e| e.0 != "osmium_addon")
                    .map(|(k, v)| {
                        (
                            k.clone(),
                            match v {
                                Json::Str(s) => s.clone(),
                                Json::Num(n) => n.to_string(),
                                Json::Bool(b) => if *b { "1" } else { "0" }.into(),
                                _ => String::new(),
                            },
                        )
                    })
                    .collect();
                Some(RecordedMod {
                    addon: addon.into(),
                    id: id.into(),
                    acronym,
                    settings,
                })
            })
            .collect()
    }
}

#[test]
fn recorded_mods_round_trip() {
    let m = RecordedMod {
        addon: "lazer-mods".into(),
        id: "mirror".into(),
        acronym: "MR".into(),
        settings: vec![("mirror_axis".into(), "h\"v\\".into())],
    };
    let info = format!(
        r#"{{"mods":[{{"acronym":"CL"}},{{"acronym":"DT","settings":{{"speed_change":1.2}}}},{}]}}"#,
        m.json()
    );
    assert_eq!(RecordedMod::from_lazer_info(Some(&info)), [m.clone()]);
    assert_eq!(m.key(), "Addon.lazer-mods.mod.mirror");
    assert!(RecordedMod::from_lazer_info(None).is_empty());
    // through a whole .osr
    let osr = osm_db::write_score(&osm_db::Score {
        replay_data: osm_db::compress_replay(
            &[osm_db::Frame {
                time: 0,
                x: 1.0,
                y: 1.0,
                buttons: 0,
            }],
            1,
        ),
        extra_mods: vec![m.json()],
        ..Default::default()
    });
    assert_eq!(
        RecordedMod::from_lazer_info(osm_db::parse_osr(&osr).unwrap().score.lazer_info.as_deref()),
        [m]
    );
}

impl PlayInfo {
    /// The play's state at song time `t` from its last judgement `e` (None: nothing judged yet): its counts, score, combo, HP and the
    /// mode's accuracy from the counts.
    pub fn at(
        &self,
        t: f64,
        e: Option<&osm_beatmap::judge::Event>,
        max_combo: i32,
        paused: bool,
        failed: bool,
    ) -> PlayInfo {
        let Some(e) = e else {
            return PlayInfo {
                time: t,
                accuracy: 1.0,
                hp: 1.0,
                paused,
                failed,
                max_combo,
                ..self.clone()
            };
        };
        let (n300, n100, n50, miss, geki, katu) = (
            e.n300 as f64,
            e.n100 as f64,
            e.n50 as f64,
            e.miss as f64,
            e.geki as f64,
            e.katu as f64,
        );
        let ratio = |num: f64, n: f64| if n > 0.0 { num / n } else { 1.0 };
        let accuracy = match self.mode {
            1 => ratio(n300 + n100 / 2.0, n300 + n100 + miss),
            2 => ratio(n300 + n100 + n50, n300 + n100 + n50 + miss + katu),
            3 => ratio(
                300.0 * (n300 + geki) + 200.0 * katu + 100.0 * n100 + 50.0 * n50,
                300.0 * (n300 + geki + katu + n100 + n50 + miss),
            ),
            _ => ratio(
                300.0 * n300 + 100.0 * n100 + 50.0 * n50,
                300.0 * (n300 + n100 + n50 + miss),
            ),
        };
        PlayInfo {
            time: t,
            score: e.score as i64,
            combo: e.combo,
            max_combo,
            accuracy,
            hp: e.hp / 200.0,
            n300: e.n300,
            n100: e.n100,
            n50: e.n50,
            miss: e.miss,
            geki: e.geki,
            katu: e.katu,
            paused,
            failed,
            ..self.clone()
        }
    }
}

/// A ruleset's frame result.
#[derive(Clone, Debug, Default)]
pub struct RulesetStep {
    pub done: bool,
}

/// The Lua name of a game screen.
pub fn screen_name(n: &str) -> &'static str {
    match n {
        "Menu" => "menu",
        "Select" => "select",
        "Play" => "play",
        "Rank" => "rank",
        "Import" => "import",
        "Direct" => "direct",
        "Wizard" => "wizard",
        "Edit" => "edit",
        _ => "other",
    }
}

impl std::fmt::Debug for Out {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Out::Notify(t, c) => write!(f, "Notify({t:?}, {c:?})"),
            Out::Notice(t) => write!(f, "Notice({t:?})"),
            Out::Sound(n, v) => write!(f, "Sound({n:?}, {v})"),
            Out::Sample(_, v) => write!(f, "Sample({v})"),
            Out::Config(k, v) => write!(f, "Config({k:?}, {v:?})"),
            Out::Reloaded => write!(f, "Reloaded"),
            Out::OpenFolder(p) => write!(f, "OpenFolder({p:?})"),
        }
    }
}
