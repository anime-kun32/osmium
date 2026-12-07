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
pub mod sandbox;
#[cfg(not(any(target_os = "wasi", target_os = "cafe")))]
mod runtime;
#[cfg(not(any(target_os = "wasi", target_os = "cafe")))]
pub use runtime::*;
#[cfg(any(target_os = "wasi", target_os = "cafe"))]
mod stub;
#[cfg(any(target_os = "wasi", target_os = "cafe"))]
pub use stub::*;

/// The add-on host is global: tests that load add-ons take turns.
#[cfg(test)]
pub(crate) static TEST_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// An installed add-on as the options panel lists it.
#[derive(Clone, Debug, Default)]
pub struct Listing { pub id: String, pub name: String, pub version: String, pub author: String, pub description: String, pub enabled: bool,
    /// why it isn't running (a load error, switched off after errors)
    pub error: Option<String> }

/// A control an add-on put in the options panel (Options > Add-ons, under its name).
#[derive(Clone, Debug)]
pub enum OptKind { Check { def: bool }, Slider { def: f64, min: f64, max: f64, int: bool }, Drop { def: String, opts: Vec<(String, String)> }, Button, Label }

#[derive(Clone, Debug)]
pub struct OptionDecl {
    /// the add-on's name (the sub-header it goes under)
    pub addon: String,
    /// the cfg key (`Addon.<id>.<key>`), or for a button the id its click is reported with (`addon:<id>:<n>`)
    pub key: String, pub label: String, pub tip: String, pub kind: OptKind }

/// A mod an add-on registered; switched on in Options > Add-ons or the mod selection (cfg `key`).
#[derive(Clone)]
pub struct ModDecl { pub addon: String, pub key: String, pub acronym: String, pub name: String, pub description: String,
    /// its icon (the add-on's `icon` image), else the game draws a badge with the acronym
    pub icon: Option<std::sync::Arc<osm_assets::Image>>,
    /// switched on now
    pub on: bool }

/// What the game hands the add-ons each frame.
pub struct FrameInput<'a> {
    /// "menu", "select", "play", "rank", "edit", "import", "direct", "wizard", "ruleset"
    pub screen: &'static str,
    /// ms since start
    pub now: f64,
    pub size: (usize, usize),
    pub mouse: (f32, f32),
    /// held buttons (1 left, 2 right) and those pressed this frame
    pub buttons: i32, pub clicked: i32,
    pub wheel: f32,
    /// XNA key names held / pressed this frame ("A", "D1", "Space", "Enter", "Escape", "F1", "Left", ...)
    pub keys_down: Vec<&'static str>, pub keys_pressed: Vec<&'static str>,
    pub typed: &'a str,
    /// the game's settings (add-ons see their own `Addon.<id>.*` keys only)
    pub cfg: &'a dyn Fn(&str) -> Option<String>,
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
    pub score: i64, pub combo: i32, pub max_combo: i32,
    /// 0..1
    pub accuracy: f64,
    /// 0..1
    pub hp: f64,
    pub n300: i32, pub n100: i32, pub n50: i32, pub miss: i32, pub geki: i32, pub katu: i32,
    pub mods: i32,
    /// 0 osu!, 1 taiko, 2 catch, 3 mania
    pub mode: i32,
    pub paused: bool, pub failed: bool, pub replay: bool,
    pub artist: String, pub title: String, pub version: String, pub creator: String,
}

/// A ruleset's frame result.
#[derive(Clone, Debug, Default)]
pub struct RulesetStep { pub done: bool }

/// The Lua name of a game screen.
pub fn screen_name(n: &str) -> &'static str {
    match n { "Menu" => "menu", "Select" => "select", "Play" => "play", "Rank" => "rank", "Import" => "import", "Direct" => "direct", "Wizard" => "wizard", "Edit" => "edit", _ => "other" }
}

impl std::fmt::Debug for Out {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Out::Notify(t, c) => write!(f, "Notify({t:?}, {c:?})"), Out::Notice(t) => write!(f, "Notice({t:?})"), Out::Sound(n, v) => write!(f, "Sound({n:?}, {v})"),
            Out::Sample(_, v) => write!(f, "Sample({v})"), Out::Config(k, v) => write!(f, "Config({k:?}, {v:?})"), Out::Reloaded => write!(f, "Reloaded"), Out::OpenFolder(p) => write!(f, "OpenFolder({p:?})"),
        }
    }
}
