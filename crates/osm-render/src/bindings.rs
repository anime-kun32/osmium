//! Key bindings (BindingManager): one XNA `Keys` per `osu.Input.Bindings` value, stored in the cfg as
//! `key<Binding> = <Keys name>` (e.g. `keyOsuLeft = Z`). Keys are kept by their XNA name ("" = `Keys.None`); `window::key_code` maps them
//! to physical keys.
use crate::options::Cfg;

/// `Bindings` enum name, the dialog label (`_` = section header), stable's default key.
pub const LIST: [(&str, &str, &str); 70] = [
    ("None", "None", ""),
    ("_Standard", "_osu!", ""),
    ("OsuLeft", "Left Click", "Z"),
    ("OsuRight", "Right Click", "X"),
    ("OsuSmoke", "Smoke", "C"),
    ("_TaikoMod", "_osu!taiko", ""),
    ("TaikoInnerLeft", "Drum Centre (Left)", "X"),
    ("TaikoInnerRight", "Drum Centre (Right)", "C"),
    ("TaikoOuterLeft", "Drum Rim (Left)", "Z"),
    ("TaikoOuterRight", "Drum Rim (Right)", "V"),
    ("_CatchTheBeatMod", "_osu!catch", ""),
    ("FruitsLeft", "Move Left", "Left"),
    ("FruitsRight", "Move Right", "Right"),
    ("FruitsDash", "Dash! (2x movement speed)", "LeftShift"),
    ("_ManiaMod", "_osu!mania", ""),
    ("IncreaseSpeed", "Increase Speed", "F4"),
    ("DecreaseSpeed", "Decrease Speed", "F3"),
    ("_InGame", "_In-Game", ""),
    ("Pause", "Game Pause", "Escape"),
    ("Skip", "Skip Cutscene", "Space"),
    ("ToggleScoreboard", "Toggle Scoreboard", "Tab"),
    (
        "IncreaseAudioOffset",
        "Increase Local Song Offset",
        "OemPlus",
    ),
    (
        "DecreaseAudioOffset",
        "Decrease Local Song Offset",
        "OemMinus",
    ),
    ("QuickRetry", "Quick Retry (hold briefly)", "OemTilde"),
    ("_General", "_Universal", ""),
    ("ToggleFrameLimiter", "Toggle Framerate Limit", "F7"),
    ("ToggleChat", "Toggle Chat", "F8"),
    ("ToggleExtendedChat", "Toggle Extended Chat", "F9"),
    ("Screenshot", "Save Screenshot", "F12"),
    ("VolumeIncrease", "Increase Volume", "Up"),
    ("VolumeDecrease", "Decrease Volume", "Down"),
    ("DisableMouseButtons", "Disable mouse buttons", "F10"),
    ("BossKey", "Boss key", "Insert"),
    ("_Editor", "_Editor", ""),
    ("SelectTool", "Select Tool", "D1"),
    ("NormalTool", "Normal Tool", "D2"),
    ("SliderTool", "Slider Tool", "D3"),
    ("SpinnerTool", "Spinner Tool", "D4"),
    ("NewComboToggle", "New Combo Toggle", "Q"),
    ("WhistleToggle", "Whistle Toggle", "W"),
    ("FinishToggle", "Finish Toggle", "E"),
    ("ClapToggle", "Clap Toggle", "R"),
    ("GridSnapToggle", "Grid Snap Toggle", "T"),
    ("DistSnapToggle", "Distance Snap Toggle", "Y"),
    ("NoteLockToggle", "Note Lock Toggle", "L"),
    ("NudgeLeft", "Nudge Left", "J"),
    ("NudgeRight", "Nudge Right", "K"),
    ("HelpToggle", "Help Toggle", "H"),
    ("JumpToBegin", "Jump To First Note", "Z"),
    ("PlayFromBegin", "Play From Beginning", "X"),
    ("AudioPause", "Audio Pause", "C"),
    ("JumpToEnd", "Jump To End", "V"),
    ("GridChange", "Grid Size Change", "G"),
    ("TimingSection", "Add Timing Section", ""),
    ("InheritingSection", "Add Inheriting Section", ""),
    ("RemoveSection", "Remove Section", ""),
    ("_ModSelect", "_Mod Select", ""),
    ("Easy", "Easy", "Q"),
    ("NoFail", "No Fail", "W"),
    ("HalfTime", "Half Time", "E"),
    ("HardRock", "Hard Rock", "A"),
    ("SuddenDeath", "Sudden Death", "S"),
    ("DoubleTime", "Double Time", "D"),
    ("Hidden", "Hidden", "F"),
    ("Flashlight", "Flashlight", "G"),
    ("Relax", "Relax", "Z"),
    ("Autopilot", "Autopilot", "X"),
    ("SpunOut", "Spun Out", "C"),
    ("Auto", "Auto", "V"),
    ("ScoreV2", "Score v2", "B"),
];

pub const OSM_LEFT: usize = 2;
pub const OSM_RIGHT: usize = 3;
pub const OSM_SMOKE: usize = 4;
const TAIKO: [usize; 4] = [6, 7, 8, 9];
pub const TAIKO_INNER_LEFT: usize = 6;
pub const TAIKO_INNER_RIGHT: usize = 7;
pub const TAIKO_OUTER_LEFT: usize = 8;
pub const TAIKO_OUTER_RIGHT: usize = 9;
pub const FRUITS_LEFT: usize = 11;
pub const FRUITS_RIGHT: usize = 12;
pub const FRUITS_DASH: usize = 13;
pub const MANIA_FASTER: usize = 15;
pub const MANIA_SLOWER: usize = 16;
pub const PAUSE: usize = 18;
pub const SKIP: usize = 19;
pub const TOGGLE_SCOREBOARD: usize = 20;
pub const INCREASE_OFFSET: usize = 21;
pub const DECREASE_OFFSET: usize = 22;
pub const QUICK_RETRY: usize = 23;
pub const FRAME_LIMITER: usize = 25;
pub const TOGGLE_CHAT: usize = 26;
pub const TOGGLE_EXTENDED_CHAT: usize = 27;
pub const SCREENSHOT: usize = 28;
pub const VOLUME_UP: usize = 29;
pub const VOLUME_DOWN: usize = 30;
pub const DISABLE_MOUSE: usize = 31;
pub const BOSS_KEY: usize = 32;

/// XNA `Keys` names a binding can hold (keyboard keys `window::key_code` knows; stable's joystick codes ≥ 300 are not ported).
pub const KEYS: &[&str] = &[
    "A",
    "B",
    "C",
    "D",
    "E",
    "F",
    "G",
    "H",
    "I",
    "J",
    "K",
    "L",
    "M",
    "N",
    "O",
    "P",
    "Q",
    "R",
    "S",
    "T",
    "U",
    "V",
    "W",
    "X",
    "Y",
    "Z",
    "D0",
    "D1",
    "D2",
    "D3",
    "D4",
    "D5",
    "D6",
    "D7",
    "D8",
    "D9",
    "NumPad0",
    "NumPad1",
    "NumPad2",
    "NumPad3",
    "NumPad4",
    "NumPad5",
    "NumPad6",
    "NumPad7",
    "NumPad8",
    "NumPad9",
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "F10",
    "F11",
    "F12",
    "F13",
    "F14",
    "F15",
    "F16",
    "F17",
    "F18",
    "F19",
    "F20",
    "F21",
    "F22",
    "F23",
    "F24",
    "Escape",
    "Space",
    "Enter",
    "Tab",
    "Back",
    "Left",
    "Right",
    "Up",
    "Down",
    "Insert",
    "Delete",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "CapsLock",
    "NumLock",
    "Scroll",
    "PrintScreen",
    "Pause",
    "LeftShift",
    "RightShift",
    "LeftControl",
    "RightControl",
    "LeftAlt",
    "RightAlt",
    "LeftWindows",
    "RightWindows",
    "Apps",
    "OemTilde",
    "OemMinus",
    "OemPlus",
    "OemOpenBrackets",
    "OemCloseBrackets",
    "OemPipe",
    "OemSemicolon",
    "OemQuotes",
    "OemComma",
    "OemPeriod",
    "OemQuestion",
    "OemBackslash",
    "Multiply",
    "Add",
    "Subtract",
    "Decimal",
    "Divide",
];

#[derive(Clone)]
pub struct Bindings {
    keys: [&'static str; 70],
}

impl Bindings {
    /// Stable's defaults.
    pub fn defaults() -> Self {
        Self {
            keys: LIST.map(|l| l.2),
        }
    }

    /// Defaults, then every `key<Name>` in the cfg (`Enum.Parse`, case-insensitive; unknown values are skipped like stable's catch).
    pub fn load(cfg: &Cfg) -> Self {
        let mut b = Self::defaults();
        for (i, (name, ..)) in LIST.iter().enumerate().skip(1) {
            if name.starts_with('_') {
                continue;
            }
            let Some(v) = cfg.str(&format!("key{name}")) else {
                continue;
            };
            if v.eq_ignore_ascii_case("None") {
                b.keys[i] = ""
            } else if let Some(k) = KEYS.iter().find(|k| k.eq_ignore_ascii_case(v)) {
                b.keys[i] = k
            }
            b.dedupe();
        }
        b
    }

    /// The binding's key ("" = none).
    pub fn key(&self, b: usize) -> &'static str {
        self.keys[b]
    }

    /// Bind, then drop duplicate drum keys and a right click equal to the left one.
    pub fn set(&mut self, b: usize, key: &'static str) {
        self.keys[b] = key;
        self.dedupe()
    }

    fn dedupe(&mut self) {
        for (n, &b) in TAIKO.iter().enumerate().skip(1) {
            if TAIKO[..n].iter().any(|&a| self.keys[a] == self.keys[b]) {
                self.keys[b] = ""
            }
        }
        if self.keys[OSM_LEFT] == self.keys[OSM_RIGHT] {
            self.keys[OSM_RIGHT] = ""
        }
    }

    /// Every binding back into the cfg.
    pub fn save(&self, cfg: &mut Cfg) {
        for (i, (name, ..)) in LIST.iter().enumerate().skip(1) {
            if !name.starts_with('_') {
                cfg.set(
                    &format!("key{name}"),
                    if self.keys[i].is_empty() {
                        "None"
                    } else {
                        self.keys[i]
                    }
                    .into(),
                )
            }
        }
    }
}

/// The key as the dialog shows it.
pub fn display(key: &str) -> String {
    match key {
        "" => "None".into(),
        "Space" => "Spc".into(),
        "OemSemicolon" => ";".into(),
        "OemComma" => ",".into(),
        "OemPeriod" => ".".into(),
        "OemQuestion" => "/".into(),
        "OemQuotes" => "'".into(),
        "OemOpenBrackets" => "[".into(),
        "OemCloseBrackets" => "]".into(),
        "OemPipe" => "\\".into(),
        "LeftControl" => "LCon".into(),
        "LeftShift" => "LSft".into(),
        "LeftAlt" => "LAlt".into(),
        "RightControl" => "RCon".into(),
        "RightShift" => "RSft".into(),
        "RightAlt" => "RAlt".into(),
        "LeftWindows" | "RightWindows" if crate::extras::addons::branding() => {
            key.replace("Windows", "Super")
        }
        _ => {
            let t = key.replace("Oem", "");
            if t.len() == 2 && t.starts_with('D') {
                t[1..].into()
            } else {
                t
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cfg_overrides_and_dedupe() {
        let mut cfg = Cfg::default();
        for (k, v) in [
            ("keyOsuLeft", "a"),
            ("keyOsuRight", "A"),
            ("keyTaikoInnerRight", "X"),
            ("keyPause", "None"),
            ("keySkip", "Bogus"),
        ] {
            cfg.set(k, v.into())
        }
        let b = Bindings::load(&cfg);
        // right equal to left is cleared; a drum key already used is cleared
        assert_eq!(
            (
                b.key(OSM_LEFT),
                b.key(OSM_RIGHT),
                b.key(7),
                b.key(PAUSE),
                b.key(19)
            ),
            ("A", "", "", "", "Space")
        );
        b.save(&mut cfg);
        assert_eq!(
            (cfg.str("keyOsuRight"), cfg.str("keyOsuLeft")),
            (Some("None"), Some("A"))
        );
        assert_eq!(
            (
                display("D1"),
                display("OemTilde"),
                display("Space"),
                display("Escape")
            ),
            ("1".into(), "Tilde".into(), "Spc".into(), "Escape".into())
        );
    }
}
